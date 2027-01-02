use std::future::Future;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use crate::application::workflow::{
    activation::ActivationRequest,
    batch::{BatchDisposition, BatchResult},
};

tokio::task_local! {
    static PROOF: Proof;
}

struct Proof {
    first: ActivationRequest,
    epoch: Instant,
    isolate: bool,
    rollback: bool,
    serial: Arc<tokio::sync::Mutex<()>>,
    probe: Option<Arc<tokio::sync::Notify>>,
    data: Mutex<Observations>,
}

#[derive(Default)]
struct Observations {
    advanced: Vec<Advanced>,
    attempts: Vec<Attempt>,
    consumed: bool,
    capacity_deferred: bool,
    probe_started: bool,
    chronology: Vec<(&'static str, Instant)>,
}

#[derive(Clone)]
struct Advanced {
    scope: ActivationRequest,
    step: String,
    next: Option<ActivationRequest>,
}

#[derive(Clone)]
struct Attempt {
    outcome: &'static str,
    error: Option<&'static str>,
    result: Option<BatchResult>,
    advanced: Vec<Advanced>,
}

#[derive(Debug, Serialize)]
pub(super) struct CommittedStep {
    pub execution: Uuid,
    pub job: Uuid,
    pub step: String,
    pub route: String,
    pub next_execution: Option<Uuid>,
    pub next_job: Option<Uuid>,
    pub next_step: Option<String>,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct CapacityWait {
    #[serde(skip)]
    pub scope: ActivationRequest,
    pub ordinal: i32,
    pub park: Option<Uuid>,
    pub due: chrono::DateTime<chrono::Utc>,
}

pub(super) enum LocalProgress {
    CapacityDeferred(CapacityWait),
    Committed(Vec<CommittedStep>),
}

pub(super) fn note_capacity_deferral() {
    PROOF.with(|proof| proof.data.lock().unwrap().capacity_deferred = true);
}

pub(super) fn capacity_deferred() -> bool {
    PROOF.with(|proof| proof.data.lock().unwrap().capacity_deferred)
}

pub(super) async fn observe<T>(
    first: ActivationRequest,
    isolate: bool,
    probe: bool,
    rollback: bool,
    due_observation: Option<(Instant, Instant)>,
    work: impl Future<Output = T>,
) -> T {
    let (epoch, chronology) = due_observation.map_or_else(
        || (Instant::now(), Vec::new()),
        |(start, end)| {
            (
                start,
                vec![("candidate_due_enter", start), ("candidate_due_exit", end)],
            )
        },
    );
    PROOF
        .scope(
            Proof {
                first,
                epoch,
                isolate,
                rollback,
                serial: Arc::new(tokio::sync::Mutex::new(())),
                probe: probe.then(|| Arc::new(tokio::sync::Notify::new())),
                data: Mutex::new(Observations {
                    chronology,
                    ..Observations::default()
                }),
            },
            work,
        )
        .await
}

pub(super) fn scope() -> Option<ActivationRequest> {
    PROOF.try_with(|proof| proof.first).ok()
}

pub(super) fn inject_owned_rollback(scope: ActivationRequest) -> bool {
    PROOF
        .try_with(|proof| proof.rollback && proof.first == scope)
        .unwrap_or(false)
}

pub(super) fn observing(scope: ActivationRequest) -> bool {
    PROOF
        .try_with(|proof| proof.first == scope)
        .unwrap_or(false)
}

fn record(event: &'static str) {
    let _ = PROOF.try_with(|proof| {
        proof
            .data
            .lock()
            .unwrap()
            .chronology
            .push((event, Instant::now()));
    });
}

pub(super) struct Interval(&'static str);

impl Drop for Interval {
    fn drop(&mut self) {
        record(self.0);
    }
}

pub(super) fn event(name: &'static str) {
    record(name);
}

pub(super) fn interval(start: &'static str, end: &'static str) -> Interval {
    record(start);
    Interval(end)
}

pub(super) async fn first_probe(cutoff: Instant) -> Result<bool, String> {
    let probe = PROOF
        .try_with(|proof| {
            let probe = proof.probe.as_ref()?;
            let mut state = proof.data.lock().unwrap();
            if std::mem::replace(&mut state.probe_started, true) {
                None
            } else {
                Some(Arc::clone(probe))
            }
        })
        .ok()
        .flatten();
    let Some(probe) = probe else {
        return Ok(false);
    };
    tokio::time::timeout_at(cutoff, probe.notified())
        .await
        .map_err(|_| "scope-local progress comparison reached the existing watchdog".to_owned())?;
    Ok(true)
}

pub(super) fn wake_probe() {
    let _ = PROOF.try_with(|proof| {
        if let Some(probe) = &proof.probe {
            probe.notify_one();
        }
    });
}

pub(super) async fn transaction<T>(work: impl Future<Output = T>) -> T {
    let _permit = if let Some(serial) = scoped_gate() {
        Some(serial.lock_owned().await)
    } else {
        None
    };
    wake_probe();
    work.await
}

fn scoped_gate() -> Option<Arc<tokio::sync::Mutex<()>>> {
    PROOF
        .try_with(|proof| proof.isolate.then(|| Arc::clone(&proof.serial)))
        .ok()
        .flatten()
}

pub(super) fn read_allowed() -> Option<Option<tokio::sync::OwnedMutexGuard<()>>> {
    match scoped_gate() {
        Some(gate) => gate.try_lock_owned().ok().map(Some),
        None => Some(None),
    }
}

pub(super) async fn scheduled_probe(
    cutoff: Instant,
) -> Result<Option<tokio::sync::OwnedMutexGuard<()>>, String> {
    event("probe_requested");
    let Some(gate) = scoped_gate() else {
        return Ok(None);
    };
    tokio::time::timeout_at(cutoff, gate.lock_owned())
        .await
        .map(Some)
        .map_err(|_| "scheduled root-frontier query reached the original watchdog".into())
}

pub(super) fn reset_attempt() {
    let _ = PROOF.try_with(|proof| proof.data.lock().unwrap().advanced.clear());
}

pub(super) fn advanced(scope: ActivationRequest, step: &str, next: Option<ActivationRequest>) {
    let _ = PROOF.try_with(|proof| {
        if scope.company == proof.first.company && scope.run == proof.first.run {
            proof.data.lock().unwrap().advanced.push(Advanced {
                scope,
                step: step.to_owned(),
                next,
            });
        }
    });
}

pub(super) fn outcome(
    scope: ActivationRequest,
    state: &'static str,
    error: Option<&'static str>,
    result: Option<&BatchResult>,
) {
    let _ = PROOF.try_with(|proof| {
        if proof.first != scope {
            return;
        }
        let mut data = proof.data.lock().unwrap();
        let advanced = std::mem::take(&mut data.advanced);
        data.attempts.push(Attempt {
            outcome: state,
            error,
            result: result.cloned(),
            advanced,
        });
    });
    if observing(scope)
        && (state != "committed"
            || result.is_none_or(|value| {
                value.completed == 0
                    || !matches!(
                        value.disposition,
                        BatchDisposition::Boundary
                            | BatchDisposition::Yielded
                            | BatchDisposition::Completed
                    )
            }))
    {
        super::meta_r51_observation::pure_failure(
            scope,
            &format!("first adverse pure outcome: {state} {error:?}"),
        );
    }
}

pub(super) fn error_kind(error: &crate::app_error::AppError) -> &'static str {
    use crate::app_error::AppError;
    match error {
        AppError::WorkflowGuard(_) => "workflow_guard",
        AppError::Conflict(_) => "conflict",
        AppError::DatabaseTimeout(_) => "database_timeout",
        AppError::Database(_) => "database",
        AppError::McpPreparationDeferred(_) => "preparation_deferred",
        _ => "other",
    }
}

pub(super) fn transcript() -> Value {
    PROOF.with(|proof| {
        let data = proof.data.lock().unwrap();
        json!({
            "events": data.chronology.iter().map(|(event, at)|
                json!({"event":event,"ns":at.duration_since(proof.epoch).as_nanos()})
            ).collect::<Vec<_>>(),
            "attempts": data.attempts.iter().map(|attempt| json!({
                "outcome":attempt.outcome,
                "error":attempt.error,
                "batch":attempt.result.as_ref().map(|result| format!("{:?}", result.disposition)),
                "completed":attempt.advanced.iter().map(|step|
                    json!({"step":step.step,"execution":step.scope.execution.as_uuid(),
                        "job":step.scope.job.0,"next":step.next.map(|next| next.execution.as_uuid())})
                ).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    })
}

pub(super) async fn progress_on(
    db: &mut sqlx::PgConnection,
    root: Uuid,
    wait: Option<CapacityWait>,
) -> Result<LocalProgress, String> {
    let mut attempts = PROOF.with(|proof| {
        let mut data = proof.data.lock().unwrap();
        if std::mem::replace(&mut data.consumed, true) {
            return Vec::new();
        }
        data.attempts.clone()
    });
    let attempt = match attempts.len() {
        0 => return Err("scoped pure attempt has no actual batch outcome".into()),
        1 => attempts.pop().unwrap(),
        _ => return Err("multiple pure batch outcomes after one funded local".into()),
    };
    let Some(result) = attempt.result else {
        return Err(format!(
            "funded pure batch ended with {} {:?}",
            attempt.outcome, attempt.error
        ));
    };
    if let Some(wait) = wait
        && is_capacity_boundary(
            attempt.outcome,
            attempt.error,
            &result,
            &attempt.advanced,
            wait.scope,
        )
    {
        return Ok(LocalProgress::CapacityDeferred(wait));
    }
    if attempt.outcome != "committed"
        || !matches!(
            result.disposition,
            BatchDisposition::Boundary | BatchDisposition::Yielded | BatchDisposition::Completed
        )
        || attempt.advanced.is_empty()
        || usize::from(result.completed) != attempt.advanced.len()
    {
        return Err("paid local did not newly commit its pure progression".into());
    }
    let tail = attempt.advanced.last().unwrap();
    let expected_last = match result.disposition {
        BatchDisposition::Boundary => tail.next.ok_or("boundary without successor")?,
        _ => tail.scope,
    };
    if result.last != expected_last || result.continuation != tail.next {
        return Err("paid local has the wrong committed frontier".into());
    }
    let mut rows = Vec::new();
    for step in attempt.advanced {
        rows.push(read_step(db, root, step).await?);
    }
    Ok(LocalProgress::Committed(rows))
}

fn is_capacity_boundary(
    outcome: &str,
    error: Option<&str>,
    result: &BatchResult,
    advanced: &[Advanced],
    waiting: ActivationRequest,
) -> bool {
    outcome == "committed"
        && error.is_none()
        && result.disposition == BatchDisposition::Boundary
        && result.completed == 0
        && result.response_disposition.is_none()
        && result.last == waiting
        && result.continuation.is_none()
        && advanced.is_empty()
}

#[test]
fn meta_r56_local_wait_requires_the_exact_empty_committed_boundary() {
    use crate::application::workflow::activation::WorkflowJobId;
    let owner = test_scope();
    let result = BatchResult {
        disposition: BatchDisposition::Boundary,
        response_disposition: None,
        completed: 0,
        last: owner,
        continuation: None,
    };
    assert!(is_capacity_boundary("committed", None, &result, &[], owner));
    assert!(!is_capacity_boundary(
        "commit_unknown",
        None,
        &result,
        &[],
        owner
    ));
    assert!(!is_capacity_boundary(
        "rolled_back",
        Some("timeout"),
        &result,
        &[],
        owner
    ));
    let foreign = ActivationRequest {
        job: WorkflowJobId(Uuid::new_v4()),
        ..owner
    };
    assert!(!is_capacity_boundary(
        "committed",
        None,
        &result,
        &[],
        foreign
    ));
    for rejected in [
        BatchResult {
            disposition: BatchDisposition::Replay,
            ..result.clone()
        },
        BatchResult {
            completed: 1,
            ..result.clone()
        },
        BatchResult {
            continuation: Some(foreign),
            ..result.clone()
        },
    ] {
        assert!(!is_capacity_boundary(
            "committed",
            None,
            &rejected,
            &[],
            owner
        ));
    }
}

#[tokio::test]
async fn meta_r56_required_probe_obeys_the_original_watchdog_while_waiting() {
    observe(test_scope(), true, true, false, None, async {
        let gate = scoped_gate().unwrap();
        let held = gate.lock_owned().await;
        assert!(read_allowed().is_none());
        assert!(scheduled_probe(Instant::now()).await.is_err());
        drop(held);
        assert!(
            scheduled_probe(Instant::now() + std::time::Duration::from_secs(1))
                .await
                .unwrap()
                .is_some()
        );
    })
    .await;
}

fn test_scope() -> ActivationRequest {
    use crate::application::workflow::activation::WorkflowJobId;
    use crate::domain::workflow::{CompanyId, ExecutionId, RunId};

    ActivationRequest {
        company: CompanyId::new(Uuid::new_v4()),
        run: RunId::new(Uuid::new_v4()),
        execution: ExecutionId::new(Uuid::new_v4()),
        job: WorkflowJobId(Uuid::new_v4()),
    }
}

async fn read_step(
    db: &mut sqlx::PgConnection,
    root: Uuid,
    step: Advanced,
) -> Result<CommittedStep, String> {
    let (name, route, target, execution, job): (String, String, String, Option<Uuid>, Option<Uuid>) =
        sqlx::query_as(
            "SELECT e.step_id, e.committed_route, e.route_target, e.successor_execution_id, next_job.id
             FROM workflow_executions e
             JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
             JOIN background_tasks b ON (b.company_id,b.workflow_execution_id)=(e.company_id,e.id)
             LEFT JOIN background_tasks next_job
               ON (next_job.company_id,next_job.workflow_execution_id)=(e.company_id,e.successor_execution_id)
             WHERE (e.company_id,e.run_id,e.id,b.id,r.lineage_root_run_id)=($1,$2,$3,$4,$5)
               AND e.completed_at IS NOT NULL AND b.status='completed'",
        )
        .bind(step.scope.company.as_uuid())
        .bind(step.scope.run.as_uuid())
        .bind(step.scope.execution.as_uuid())
        .bind(step.scope.job.0)
        .bind(root)
        .fetch_one(db)
        .await
        .map_err(|error| error.to_string())?;
    if name != step.step
        || execution != step.next.map(|next| next.execution.as_uuid())
        || job != step.next.map(|next| next.job.0)
    {
        return Err("paid local persisted completion differs from the committed attempt".into());
    }
    Ok(CommittedStep {
        execution: step.scope.execution.as_uuid(),
        job: step.scope.job.0,
        step: name,
        route,
        next_execution: execution,
        next_job: job,
        next_step: execution.map(|_| target),
    })
}
