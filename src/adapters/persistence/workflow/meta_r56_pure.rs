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

pub(super) async fn observe<T>(
    first: ActivationRequest,
    isolate: bool,
    probe: bool,
    rollback: bool,
    work: impl Future<Output = T>,
) -> T {
    PROOF
        .scope(
            Proof {
                first,
                epoch: Instant::now(),
                isolate,
                rollback,
                serial: Arc::new(tokio::sync::Mutex::new(())),
                probe: probe.then(|| Arc::new(tokio::sync::Notify::new())),
                data: Mutex::new(Observations::default()),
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
    let serial = PROOF
        .try_with(|proof| proof.isolate.then(|| Arc::clone(&proof.serial)))
        .ok()
        .flatten();
    let _permit = if let Some(serial) = serial {
        Some(serial.lock_owned().await)
    } else {
        None
    };
    wake_probe();
    work.await
}

fn permit() -> Option<tokio::sync::OwnedMutexGuard<()>> {
    PROOF
        .try_with(|proof| proof.serial.clone().try_lock_owned().ok())
        .ok()
        .flatten()
}

pub(super) fn read_allowed() -> Option<Option<tokio::sync::OwnedMutexGuard<()>>> {
    if !PROOF.try_with(|proof| proof.isolate).unwrap_or(false) {
        return Some(None);
    }
    permit().map(Some)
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

pub(super) async fn committed_on(
    db: &mut sqlx::PgConnection,
    root: Uuid,
) -> Result<Option<Vec<CommittedStep>>, String> {
    let mut attempts = PROOF.with(|proof| {
        let mut data = proof.data.lock().unwrap();
        if std::mem::replace(&mut data.consumed, true) {
            return Vec::new();
        }
        data.attempts.clone()
    });
    let attempt = match attempts.len() {
        0 => return Ok(None),
        1 => attempts.pop().unwrap(),
        _ => return Err("multiple pure batch outcomes after one funded local".into()),
    };
    let Some(result) = attempt.result else {
        return Err(format!(
            "funded pure batch ended with {} {:?}",
            attempt.outcome, attempt.error
        ));
    };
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
    Ok(Some(rows))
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
