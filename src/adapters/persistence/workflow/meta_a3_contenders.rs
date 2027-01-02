//! The protected manual and scheduled publication contenders use the same live peer and original entry.
use super::*;
use crate::application::workflow::polling::WorkflowPolling;
use crate::application::workflow::worker::{Processed, fixture_observation::Selection};
#[path = "meta_a3_contender_scheduler.rs"]
pub(in crate::adapters::persistence::workflow::tests) mod scheduler;
use crate::application::workflow::worker::fixture_observation::Verdict;
use std::collections::BTreeSet;
use tokio::time::Instant;

pub(super) const CHECKPOINT: Duration = Duration::from_secs(210);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PageOrder {
    TargetFirst,
    ReleasedFirst,
}

impl PageOrder {
    pub(super) fn from_peer(peer: &Value) -> Option<Self> {
        match peer["contender_order"].as_str() {
            None => None,
            Some("target-first") => Some(Self::TargetFirst),
            Some("released-first") => Some(Self::ReleasedFirst),
            Some(_) => panic!("unknown native contender page order"),
        }
    }

    fn stage(self) -> Duration {
        CHECKPOINT
            + Duration::from_secs(match self {
                Self::TargetFirst => 1320,
                Self::ReleasedFirst => 1815,
            })
    }
}

#[path = "meta_a3_contender_prefix.rs"]
mod prefix;
use prefix::{AdmittedPrefix, Demand, Graph};

struct EarlyProgress {
    cutoff: Instant,
    observed: Result<(Instant, AdmittedPrefix), String>,
    closed: Option<Result<AdmittedPrefix, String>>,
}

impl EarlyProgress {
    fn new(started: Instant) -> Self {
        Self {
            cutoff: started + CHECKPOINT,
            observed: Err("both exact branch frontiers are pending".into()),
            closed: None,
        }
    }

    fn observe(&mut self, received: Instant, observed: Result<AdmittedPrefix, String>) -> bool {
        if self.closed.is_some() || received > self.cutoff {
            return false;
        }
        self.observed = observed.map(|prefix| (received, prefix));
        true
    }

    fn ready(&mut self, now: Instant, both_terminal: bool) -> Result<(), String> {
        if self.closed.is_none() && (now >= self.cutoff || both_terminal) {
            let at = now.min(self.cutoff);
            let result = self.observed.clone().and_then(|(_, prefix)| {
                if prefix.valid_until.is_some_and(|until| at > until) {
                    Err("an exact branch frontier expired before the early checkpoint".into())
                } else {
                    Ok(prefix)
                }
            });
            self.closed = Some(result);
        }
        self.closed
            .as_ref()
            .map_or(Ok(()), |result| result.clone().map(|_| ()))
    }

    fn report(&self, origin: Instant) {
        let (received, prefix) = self.observed.as_ref().unwrap();
        eprintln!(
            "210s committed witness at +{:.3}s: verified prefixes manual={} scheduled={}; \
             remaining Marketing={}, audience={}, guarded frontiers={}",
            (*received - origin).as_secs_f64(),
            prefix.manual,
            prefix.scheduled,
            prefix.demand.starts,
            prefix.demand.audience(),
            prefix.demand.frontiers(),
        );
    }

    fn demand(&self) -> Demand {
        self.closed.as_ref().unwrap().as_ref().unwrap().demand
    }
}

#[tokio::test(start_paused = true)]
async fn meta_a3_contender_early_watchdog_rejects_lost_progress_at_210_seconds() {
    for expected in [
        Some("manual floor"),
        Some("scheduled floor"),
        Some("stale owner"),
        Some("remaining envelope"),
        Some("expired"),
        None,
    ] {
        let start = Instant::now();
        let mut early = EarlyProgress::new(start);
        let mut checkpoint_witnessed = None;
        let committed_terminal = std::cell::Cell::new(false);
        let work = async {
            tokio::time::sleep_until(start + CHECKPOINT + Duration::from_secs(1)).await;
            committed_terminal.set(true);
            "worker committed"
        };
        let (outcome, result) = Box::pin(a3_observe_while(work, async || {
            let at = Instant::now();
            let prefix = AdmittedPrefix {
                manual: 7,
                scheduled: 12,
                demand: Demand::default(),
                valid_until: Some(if expected == Some("expired") {
                    start + CHECKPOINT - Duration::from_secs(1)
                } else {
                    start + CHECKPOINT
                }),
            };
            let observed = match expected {
                Some(reason) if reason != "expired" => Err(format!("invalid {reason}")),
                _ => Ok(prefix),
            };
            early.observe(at, observed);
            let ready = early.ready(at, false);
            if early.closed.is_some() {
                checkpoint_witnessed.get_or_insert(at);
            }
            ready?;
            Ok(if early.closed.is_some() {
                start + CHECKPOINT + Duration::from_secs(2)
            } else {
                start + CHECKPOINT
            })
        }))
        .await;
        assert_eq!(outcome, "worker committed");
        assert_eq!(checkpoint_witnessed, Some(start + CHECKPOINT));
        assert!(committed_terminal.get());
        assert!(!early.observe(
            Instant::now(),
            Ok(AdmittedPrefix {
                manual: 15,
                scheduled: 32,
                demand: Demand::default(),
                valid_until: None,
            }),
        ));
        let terminal = early.ready(Instant::now(), true);
        if let Some(expected) = expected {
            assert!(result.unwrap_err().contains(expected));
            assert!(terminal.unwrap_err().contains(expected));
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(terminal, Ok(()));
        }
    }
}

#[derive(sqlx::FromRow)]
struct Stopped {
    root_id: Uuid,
    job_id: Uuid,
    execution_id: Uuid,
    ordinal: i32,
    code: Option<String>,
    failure_class: Option<String>,
    retry_safety: Option<String>,
    reservations: i64,
    retryable: bool,
}

#[derive(sqlx::FromRow)]
struct RootProgress {
    manual_terminal: Option<Uuid>,
    scheduled_terminal: Option<Uuid>,
}

struct ContenderCheck {
    index: usize,
    processed: Option<(Uuid, WorkDisposition)>,
    discovery: Option<DiscoveryWait>,
}

struct ContenderProgress {
    early: EarlyProgress,
    clocks: [A3FixtureProgress; 2],
    terminal: [Option<Uuid>; 2],
    both: bool,
    paid_at_checkpoint: LaneCharges,
    recovery: Option<RecoveryControl>,
}

impl ContenderProgress {
    fn next_alarm(&self, stage_bound: Instant) -> Instant {
        self.clocks.iter().zip(self.terminal).enumerate().fold(
            if self.early.closed.is_none() {
                self.early.cutoff
            } else {
                stage_bound
            },
            |alarm, (index, (clock, terminal))| {
                if terminal.is_some() {
                    return alarm;
                }
                if index == 1 && self.recovery.as_ref().is_some_and(|r| r.alarm_missed) {
                    return alarm.min(clock.application_bound.unwrap());
                }
                alarm.min(clock.active_deadline())
            },
        )
    }
}

pub(super) struct Contenders {
    pub(super) company: CompanyId,
    pub(super) roots: [RunId; 2],
    pub(super) lost: PublicationLoss,
    pub(super) client: Arc<HttpMcpClient>,
    pub(super) first_started: Instant,
    pub(super) order: PageOrder,
    pub(super) released_variant: Uuid,
    pub(super) released_proposal: Uuid,
    pub(super) store: Uuid,
}

impl Contenders {
    pub(super) async fn prove(
        self,
        worker: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
        cancel: &CancellationToken,
    ) -> Arc<Verdict> {
        let p = worker.port;
        let roots = self.roots.map(|run| run.as_uuid());
        let runner = Arc::new(scheduler::Runner::new(self, worker));
        runner.run(worker, cancel).await;
        runner.verdict.assert_clear();
        let runner = Arc::into_inner(runner).expect("the fixture loop has joined");
        let self_ = runner.case;
        let scheduler::Stage {
            progress,
            mut charges,
            fault_pending,
            ..
        } = runner.stage.into_inner();
        assert!(
            progress.both,
            "both actual roots must settle under their bounded page-order proof"
        );
        assert!(
            fault_pending.is_none(),
            "the scheduled filer must reach its selected COMMIT fault"
        );
        if let Some(recovery) = progress.recovery.as_ref() {
            assert!(recovery.alarm_missed && recovery.floor_witnessed && recovery.recovered);
        }
        self_.assert_child_order(p).await;
        let mut read = a3_progress_read(p).await.unwrap();
        let end = stops(&mut read, self_.company, roots, self_.lost.variant_id)
            .await
            .unwrap();
        read.rollback().await.unwrap();
        assert_eq!(end.len(), 2);
        assert!(end.iter().all(|stop| !stop.retryable));
        for stopped in &end {
            assert_terminal(stopped);
            let pending: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM background_tasks WHERE id=$1 AND status IN ('pending','processing'))",
            ).bind(stopped.job_id).fetch_one(p.pool()).await.unwrap();
            assert!(!pending, "terminal losing job cannot be polled again");
        }
        charges.observe(p).await;
        charges.report();
        eprintln!(
            "Peak sampled charged plus held positions in the early and complete stages (audience, Marketing): {:?}, {:?}",
            progress.paid_at_checkpoint.peak_positions, charges.peak_positions,
        );
        if CommitFault::selected().is_none() {
            charges.assert_remaining(&progress.paid_at_checkpoint, progress.early.demand());
        }
        a3_assert_publication_state(p, self_.company, &self_.lost, "possible").await;
        eprintln!(
            "Both exact losing roots are terminal for the original possible entry after {:.2}s, with no losing marker or control retry.",
            self_.first_started.elapsed().as_secs_f64()
        );
        runner.verdict
    }

    async fn observe(
        &self,
        p: &PostgresPersistence,
        progress: &mut ContenderProgress,
        mut checked: Option<ContenderCheck>,
    ) -> Result<(), String> {
        let roots = self.roots.map(|run| run.as_uuid());
        let mut read = a3_progress_read(p).await?;
        let root = root_progress(&mut read, self.company, roots).await?;
        let terminal = [root.manual_terminal, root.scheduled_terminal];
        let stopped = stops(&mut read, self.company, roots, self.lost.variant_id).await?;
        for stop in &stopped {
            if stop.reservations != 0 || (stop.code.is_some() && !is_exact_stop(stop)) {
                return Err("a losing worker left a marker or another terminal outcome".into());
            }
        }
        let stop_for = |root| {
            stopped
                .iter()
                .find(|stop| stop.root_id == root && is_exact_stop(stop))
        };
        let both = terminal.iter().all(Option::is_some)
            && roots.into_iter().all(|root| stop_for(root).is_some());
        let mut clocks = progress.clocks.clone();
        let mut frontiers = [None, None];
        for (index, clock) in clocks.iter_mut().enumerate() {
            if progress.terminal[index].is_some() {
                if progress.terminal[index] != terminal[index] {
                    return Err("the witnessed terminal execution changed".into());
                }
                continue;
            }
            if index == 1
                && let Some(recovery) = progress.recovery.as_mut()
            {
                if !recovery.alarm_missed && clock.require_in_time(Instant::now()).is_err() {
                    recovery.hold.assert_original_alarm_miss(&mut read).await;
                    recovery.alarm_missed = true;
                }
                continue;
            }
            let (processed, discovery) =
                if checked.as_ref().is_some_and(|owner| owner.index == index) {
                    let owner = checked.take().unwrap();
                    (owner.processed, owner.discovery)
                } else {
                    (None, None)
                };
            let (frontier, _) = clock
                .observe_snapshot(
                    &mut read,
                    self.company,
                    self.roots[index],
                    processed,
                    discovery,
                    A3Read::Progress,
                )
                .await?;
            frontiers[index] = frontier;
        }
        let open = progress.early.closed.is_none();
        let (assessed, paid) = if open {
            let assessed = Graph {
                company: self.company,
                roots,
                withheld: self.lost.variant_id,
                released: self.released_variant,
                released_proposal: self.released_proposal,
                store: self.store,
                order: self.order,
                stops: &stopped,
            }
            .prefix(&mut read, frontiers)
            .await;
            let mut paid = LaneCharges::default();
            paid.observe_on(&mut read).await?;
            (assessed, Some(paid))
        } else {
            (Err("the checkpoint is already closed".into()), None)
        };
        read.rollback().await.map_err(|error| error.to_string())?;
        let received = Instant::now();
        for (index, clock) in progress.clocks.iter().enumerate() {
            if progress.terminal[index].is_none() {
                if index != 1 || progress.recovery.is_none() {
                    clock.require_in_time(received)?;
                }
                if clocks[index]
                    .application_bound
                    .is_some_and(|bound| received > bound)
                {
                    return Err(
                        "contender proof was first received after the application deadline".into(),
                    );
                }
            }
        }
        if progress.early.observe(received, assessed)
            && let Some(paid) = paid
        {
            progress.paid_at_checkpoint.audience.extend(paid.audience);
            progress.paid_at_checkpoint.data.extend(paid.data);
            for (recorded, observed) in progress
                .paid_at_checkpoint
                .peak_positions
                .iter_mut()
                .zip(paid.peak_positions)
            {
                *recorded = (*recorded).max(observed);
            }
        }
        progress.early.ready(received, both)?;
        if open && progress.early.closed.is_some() {
            progress.early.report(self.first_started);
        }
        progress.clocks = clocks;
        progress.terminal = terminal;
        progress.both = both;
        Ok(())
    }

    async fn assert_child_order(&self, p: &PostgresPersistence) {
        let children: Vec<(String, Uuid, String, Uuid)> = sqlx::query_as(
            "SELECT e.step_id,(r.input->>'variant_id')::uuid,r.state,r.id
               FROM workflow_runs r
               JOIN workflow_executions e ON (e.company_id,e.id)=(r.company_id,r.parent_execution_id)
              WHERE (r.company_id,r.lineage_root_run_id)=($1,$2) AND r.input ? 'variant_id'
                AND e.step_id IN ('run_0','run_1') ORDER BY e.step_id",
        ).bind(self.company.as_uuid()).bind(self.roots[1].as_uuid()).fetch_all(p.pool()).await.unwrap();
        let visited: Vec<(&str, Uuid, &str)> = children
            .iter()
            .map(|(step, variant, status, _)| (step.as_str(), *variant, status.as_str()))
            .collect();
        match self.order {
            PageOrder::TargetFirst => {
                assert_eq!(visited, vec![("run_0", self.lost.variant_id, "failed")])
            }
            PageOrder::ReleasedFirst => {
                assert_eq!(
                    visited,
                    vec![
                        ("run_0", self.released_variant, "succeeded"),
                        ("run_1", self.lost.variant_id, "failed")
                    ]
                );
                let first = a3_completed_output(p, self.company, RunId::new(children[0].3)).await;
                assert_eq!(first["proposal_id"], json!(self.released_proposal));
                assert_eq!(first["state"], "rejected");
            }
        }
    }
}

fn assert_terminal(stop: &Stopped) {
    assert_eq!(stop.code.as_deref(), Some("mcp.publication_unavailable"));
    assert_eq!(stop.failure_class.as_deref(), Some("terminal"));
    assert_eq!(stop.retry_safety.as_deref(), Some("safe"));
    assert_eq!(stop.reservations, 0);
}

fn is_exact_stop(stop: &Stopped) -> bool {
    stop.code.as_deref() == Some("mcp.publication_unavailable")
        && stop.failure_class.as_deref() == Some("terminal")
        && stop.retry_safety.as_deref() == Some("safe")
        && stop.reservations == 0
        && !stop.retryable
}

async fn root_progress(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    roots: [Uuid; 2],
) -> Result<RootProgress, String> {
    sqlx::query_as(
        "SELECT manual.terminal_execution_id AS manual_terminal,
                scheduled.terminal_execution_id AS scheduled_terminal
           FROM workflow_runs manual JOIN workflow_runs scheduled ON scheduled.company_id=manual.company_id
          WHERE manual.company_id=$1 AND manual.id=$2 AND scheduled.id=$3",
    ).bind(company.as_uuid()).bind(roots[0]).bind(roots[1]).fetch_one(db)
        .await.map_err(|error| error.to_string())
}

async fn stops(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    roots: [Uuid; 2],
    variant: Uuid,
) -> Result<Vec<Stopped>, String> {
    sqlx::query_as(
        "SELECT r.lineage_root_run_id AS root_id,j.id AS job_id,i.execution_id,
                j.attempt_ordinal-1 AS ordinal,a.workflow_failure_code AS code,
                a.workflow_failure_class AS failure_class,a.workflow_retry_safety AS retry_safety,
                (SELECT count(*) FROM workflow_action_dispatches d WHERE (d.company_id,d.invocation_id)=(i.company_id,i.id)) AS reservations,
                workflow_control_retry_safe(i.company_id,r.id,j.id) AS retryable
           FROM workflow_action_intents i
           JOIN workflow_runs r ON (r.company_id,r.id)=(i.company_id,i.run_id)
           JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(i.company_id,i.execution_id)
           LEFT JOIN task_attempts a ON (a.task_id,a.attempt_number)=(j.id,j.attempt_ordinal-1)
          WHERE i.company_id=$1 AND r.lineage_root_run_id=ANY($2)
            AND i.operation_key='propose_publish_variant' AND i.operation->'arguments'->>'variant_id'=$3",
    ).bind(company.as_uuid()).bind(roots.as_slice()).bind(variant.to_string()).fetch_all(db).await.map_err(|error| error.to_string())
}

#[derive(Default)]
struct LaneCharges {
    audience: BTreeSet<Uuid>,
    data: BTreeSet<Uuid>,
    peak_positions: [i64; 2],
}

#[derive(sqlx::FromRow)]
struct LaneBalance {
    lane: String,
    charged: i64,
    held: i64,
    waiters: i64,
}

async fn lane_balances(db: &mut PgConnection) -> Result<Vec<LaneBalance>, String> {
    sqlx::query_as(
        "SELECT CASE WHEN l.endpoint LIKE '%/workflow/audience' THEN 'audience'
                     WHEN l.endpoint LIKE '%/mcp/marketing' THEN 'data' ELSE 'unexpected' END AS lane,
           (SELECT count(*) FROM workflow_mcp_review_debits d
             WHERE (d.endpoint,d.credential)=(l.endpoint,l.credential)
               AND d.retain_until>transaction_timestamp()) AS charged,
           ((SELECT COALESCE(sum(t.authority_size-t.authority_used),0) FROM workflow_mcp_review_tickets t
              WHERE (t.endpoint,t.credential)=(l.endpoint,l.credential) AND t.turn_expires_at>transaction_timestamp())
            + (SELECT count(*) FROM workflow_mcp_protected_request_uses u
               JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(u.company_id,u.request_id)
               WHERE (u.endpoint,u.credential)=(l.endpoint,l.credential) AND u.charged_debit IS NULL
                 AND r.turn_expires_at>transaction_timestamp())) AS held,
           ((SELECT count(*) FROM workflow_mcp_review_tickets t
               WHERE (t.endpoint,t.credential)=(l.endpoint,l.credential))
            + (SELECT count(*) FROM workflow_mcp_protected_request_keys k
               JOIN workflow_mcp_protected_requests r ON (r.company_id,r.id)=(k.company_id,k.request_id)
               WHERE (k.endpoint,k.credential)=(l.endpoint,l.credential) AND r.deadline>transaction_timestamp()
                 AND (r.generation IS NULL OR r.turn_expires_at>transaction_timestamp()))) AS waiters
           FROM workflow_mcp_review_limits l ORDER BY l.endpoint",
    )
    .fetch_all(db)
    .await
    .map_err(|error| error.to_string())
}

impl LaneCharges {
    async fn observe(&mut self, p: &PostgresPersistence) {
        let mut db = p.pool().acquire().await.unwrap();
        self.observe_on(&mut db).await.unwrap();
    }

    async fn observe_on(&mut self, db: &mut sqlx::PgConnection) -> Result<(), String> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id,CASE WHEN endpoint LIKE '%/workflow/audience' THEN 'audience'
                          WHEN endpoint LIKE '%/mcp/marketing' THEN 'data' ELSE 'unexpected' END
               FROM workflow_mcp_review_debits WHERE retain_until>clock_timestamp()",
        )
        .fetch_all(&mut *db)
        .await
        .map_err(|error| error.to_string())?;
        for (id, lane) in rows {
            match lane.as_str() {
                "audience" => {
                    self.audience.insert(id);
                }
                "data" => {
                    self.data.insert(id);
                }
                _ => return Err("unexpected paid lane in this dedicated paired fixture".into()),
            }
        }
        for balance in lane_balances(db).await? {
            let positions = balance.charged + balance.held;
            if positions > 10 || balance.waiters > 64 {
                return Err(format!(
                    "{} exceeded its accounting bound: {positions} positions, {} waiters",
                    balance.lane, balance.waiters
                ));
            }
            let index = match balance.lane.as_str() {
                "audience" => 0,
                "data" => 1,
                _ => return Err("unexpected protected lane".into()),
            };
            self.peak_positions[index] = self.peak_positions[index].max(positions);
        }
        Ok(())
    }

    fn assert_remaining(&self, before: &Self, budget: Demand) {
        let max_audience = budget.audience();
        let max_data = budget.starts;
        let audience = self.audience.difference(&before.audience).count();
        let data = self.data.difference(&before.data).count();
        assert!(
            audience <= max_audience && data <= max_data,
            "observed {audience} audience and {data} Marketing debits after the early checkpoint; expected at most {max_audience} and {max_data}"
        );
        eprintln!(
            "The remaining contender work charged {audience}/{max_audience} audience and {data}/{max_data} Marketing positions under the graph bound."
        );
    }

    fn report(&self) {
        eprintln!(
            "Observed {} distinct audience and {} data debits during the two healthy contenders (including both before the 210s checkpoint).",
            self.audience.len(),
            self.data.len()
        );
    }
}

pub(super) async fn witnessed_balance(p: &PostgresPersistence, phase: &str) {
    let mut db = a3_progress_read(p).await.unwrap();
    let rows = lane_balances(&mut db).await.unwrap();
    db.rollback().await.unwrap();
    assert_eq!(
        rows.len(),
        2,
        "exactly the existing two different audience and data keys"
    );
    assert!(rows.iter().any(|row| row.lane == "audience"));
    assert!(rows.iter().any(|row| row.lane == "data"));
    for row in rows {
        assert!(row.charged + row.held <= 10 && row.waiters <= 64);
        eprintln!(
            "R28 {phase} native {} balance: charged {}, held {}, waiters {}",
            row.lane, row.charged, row.held, row.waiters
        );
    }
}
#[derive(Clone, Copy, Debug)]
enum CommitFault {
    Applied,
    Aborted,
    Unresolved,
    EventuallyApplied,
    Persistent,
    CrashUnknown,
    CrashRollback,
}

impl CommitFault {
    fn selected() -> Option<Self> {
        match std::env::var("A3_R28_TERMINAL_COMMIT").as_deref() {
            Err(std::env::VarError::NotPresent) => None,
            Ok("applied") => Some(Self::Applied),
            Ok("aborted") => Some(Self::Aborted),
            Ok("unresolved") => Some(Self::Unresolved),
            Ok("unknown-applied") => Some(Self::EventuallyApplied),
            Ok("persistent") => Some(Self::Persistent),
            Ok("crash-unknown") => Some(Self::CrashUnknown),
            Ok("crash-rollback") => Some(Self::CrashRollback),
            _ => panic!("unknown terminal COMMIT test mode"),
        }
    }

    fn outcome(self) -> &'static str {
        match self {
            Self::Applied => "resolved_applied",
            Self::Aborted | Self::CrashRollback => "resolved_not_applied",
            Self::Unresolved | Self::EventuallyApplied | Self::Persistent | Self::CrashUnknown => {
                "unknown"
            }
        }
    }
}

type CommitGate = crate::adapters::persistence::workflow::tests::admission_tests::lease_tests::resolution_gate::Gate;

struct FaultPool<'a>(&'a PostgresPersistence);

impl crate::adapters::persistence::workflow::tests::admission_tests::lease_tests::resolution_gate::GatePool for FaultPool<'_> {
    fn gate_pool(&self) -> &sqlx::PgPool {
        self.0.pool()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct LosingFacts {
    failed_attempts: i64,
    markers: i64,
    entries: i64,
    receipts: i64,
}

#[derive(sqlx::FromRow)]
struct GateCounts {
    failed_attempts: i64,
    markers: i64,
    entries: i64,
}

async fn losing_facts(p: &PostgresPersistence, scope: ActivationRequest) -> LosingFacts {
    let counts: GateCounts = sqlx::query_as(
        "SELECT (SELECT count(*) FROM task_attempts
                   WHERE task_id=$1 AND status='failed'
                     AND workflow_failure_code='mcp.publication_unavailable') AS failed_attempts,
                (SELECT count(*) FROM workflow_action_dispatches WHERE job_id=$1) AS markers,
                (SELECT count(*) FROM workflow_action_remote_entries AS entry
                   JOIN workflow_action_dispatches AS dispatch
                     ON (dispatch.company_id,dispatch.id)=(entry.company_id,entry.dispatch_id)
                  WHERE dispatch.job_id=$1) AS entries",
    )
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let receipts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_action_receipts
         WHERE (company_id,run_id,execution_id)=($1,$2,$3)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    LosingFacts {
        failed_attempts: counts.failed_attempts,
        markers: counts.markers,
        entries: counts.entries,
        receipts,
    }
}

async fn restart_terminal_preflight(
    p: &PostgresPersistence,
    scope: ActivationRequest,
    lease: crate::application::workflow::lease::LeasePolicy,
) -> AppResult<bool> {
    use super::publication_restart::{self, Restart};
    Ok(publication_restart::preflight(p, scope, lease).await? == Restart::Finished)
}

async fn contend_through_commit_fault(
    mode: CommitFault,
    gate: &mut Option<CommitGate>,
    runner: &scheduler::Runner,
    selection: Selection,
    position: (i32, Option<Uuid>),
    cancel: &CancellationToken,
) -> (bool, Option<AppResult<Processed>>, Option<RecoveryHold>) {
    use crate::adapters::persistence::workflow::{
        persistence_bound::recorder::Injected,
        tests::admission_tests::lease_tests::resolution_gate::{
            Abort, Stall, connect, gated_policy, resolution_behind, unknown,
        },
    };
    const BOUND: &str = "action.protected_pending_mcp";
    let p = &runner.port;
    let pool = FaultPool(p);
    let candidate = selection.candidate;
    let owner = selection.worker;
    let job = candidate.scope.job.0;
    let lease = gated_policy();
    let handler = ReviewHandlers {
        mcp: McpRuntime::new(p.clone(), runner.case.client.clone(), lease),
        agent: None,
    };
    let worker = WorkflowWorker {
        port: p,
        handler: &handler,
        notices: None,
        worker: owner,
        lease,
        poll: runner.poll,
        active_jobs: None,
        monitoring: None,
    };
    if gate.is_none() {
        let when = format!(
            "NEW.task_id='{job}' AND NEW.workflow_failure_code='mcp.publication_unavailable'"
        );
        *gate = Some(CommitGate::arm(&pool, "task_attempts", "UPDATE", &when, Stall::Commit).await);
    }
    let gate = gate.as_mut().unwrap();
    let mut observer = connect(&pool).await.0;
    let injected = Injected::mark();
    let (reached, resume) = super::action_dispatch::pending_mcp_handoff_gate(job);
    use crate::application::workflow::mcp::fixture_settlement;
    let events = Arc::default();
    let mut attempt = Box::pin(fixture_settlement::EVENTS.scope(
        Arc::clone(&events),
        worker.process_for_fixture(candidate, cancel),
    ));
    let backend = tokio::select! {
        biased;
        outcome = &mut attempt => {
            // A real capacity delay can precede this file's first local write.
            assert!(matches!(outcome, Ok(Processed { disposition: WorkDisposition::Deferred, successor: None })));
            return (false, Some(outcome), None);
        }
        backend = gate.stalled(&mut observer, &[&|| true]) => backend,
    };
    let detected = Instant::now();
    let persistent = matches!(mode, CommitFault::Persistent);
    let crash_unknown = matches!(mode, CommitFault::CrashUnknown);
    let crashed = matches!(mode, CommitFault::CrashUnknown | CommitFault::CrashRollback);
    let mut resume = Some(resume);
    let settlement = async {
        if !matches!(mode, CommitFault::Applied | CommitFault::EventuallyApplied) {
            gate.abort_on_release(Abort::Backend(backend)).await;
        }
        let resolver = resolution_behind(&mut observer, backend, lease, &[&|| true]).await;
        assert_ne!(resolver, backend);
        eprintln!(
            "R47 {mode:?} job {job} held COMMIT pid {backend}, first resolution pid {resolver}"
        );
        if mode.outcome() == "unknown" {
            tokio::time::timeout(lease.supervision_guard(), async {
                while !injected
                    .outcomes()
                    .iter()
                    .any(|entry| entry.op == BOUND && entry.outcome == mode.outcome())
                {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("the real resolution bound must expire while COMMIT is still held");
        }
        let mut reached = Some(reached);
        if mode.outcome() == "unknown" {
            tokio::time::timeout(Duration::from_secs(10), reached.take().unwrap())
                .await
                .expect("unknown first bound drops before gate release")
                .expect("the first handoff was reached");
            let provisional = losing_facts(p, candidate.scope).await;
            assert_eq!(
                provisional,
                LosingFacts {
                    failed_attempts: 0,
                    markers: 0,
                    entries: 0,
                    receipts: 0,
                },
                "the blocked COMMIT has no committed effect; this does not prove rollback"
            );
        }
        if persistent || crash_unknown {
            Box::pin(prove_live_publication_owner(&worker, candidate, cancel)).await;
            if persistent {
                resume.take().unwrap().send(()).unwrap();
                let fresh = resolution_behind(&mut observer, backend, lease, &[&|| true]).await;
                assert_ne!(fresh, backend);
                eprintln!(
                    "R47 {mode:?} job {job} held COMMIT pid {backend}, fresh read pid {fresh}"
                );
            }
            return;
        }
        drain_commit_fault(gate, p).await;
        if let Some(reached) = reached {
            tokio::time::timeout(Duration::from_secs(10), reached)
                .await
                .expect("first write bound drops before the next observation")
                .expect("the first handoff was reached");
        }
        let first = losing_facts(p, candidate.scope).await;
        let applied = matches!(mode, CommitFault::Applied | CommitFault::EventuallyApplied);
        assert_eq!(
            first,
            LosingFacts {
                failed_attempts: i64::from(applied),
                markers: 0,
                entries: 0,
                receipts: 0,
            }
        );
        assert_eq!(
            restart_terminal_preflight(p, candidate.scope, lease)
                .await
                .unwrap(),
            applied
        );
        if !applied {
            Box::pin(prove_live_publication_owner(&worker, candidate, cancel)).await;
        }
        eprintln!("R45 first settled losing facts: {first:?}");
        if !crashed {
            resume
                .take()
                .unwrap()
                .send(())
                .expect("the worker is awaiting handoff");
        }
    };
    let observed = if crashed {
        tokio::select! {
            result = &mut attempt => panic!("worker ended before simulated process loss: {result:?}"),
            () = settlement => {},
        }
        // Lose the checked owner and its transport while the handoff is paused.
        // A newly constructed worker below can use only durable state.
        drop(attempt);
        None
    } else {
        let (observation, ()) = tokio::join!(&mut attempt, settlement);
        Some(observation)
    };
    let paid_generation = assert_settlement_bounds(
        &events.lock().unwrap(),
        candidate.scope,
        owner,
        position,
        lease,
        crashed,
        persistent,
    );
    if persistent || crashed {
        const RECHECK: &str = "action.protected_pending_mcp.recheck";
        if persistent {
            let error = observed.as_ref().unwrap().as_ref().unwrap_err();
            assert!(unknown(error, RECHECK), "{error}");
        }
        let outcomes = injected.outcomes();
        let writes: Vec<_> = outcomes.iter().filter(|entry| entry.op == BOUND).collect();
        assert_eq!(writes.len(), 1, "no second local write while uncertain");
        assert_eq!(writes[0].outcome, mode.outcome());
        let reads: Vec<_> = outcomes
            .iter()
            .filter(|entry| entry.op == RECHECK)
            .collect();
        assert_eq!(reads.len(), usize::from(persistent));
        if persistent {
            assert_eq!(reads[0].outcome, "unknown");
        }
        assert!(detected.elapsed() <= lease.supervision_guard() * 3);
        let first = losing_facts(p, candidate.scope).await;
        assert_eq!(
            first,
            LosingFacts {
                failed_attempts: 0,
                markers: 0,
                entries: 0,
                receipts: 0
            }
        );
        let counters = protected_pending_balance(p, candidate.scope).await;
        assert_eq!(
            counters,
            (2, 3, 1),
            "original turn remains; all three retained debits and the unclosed data debit remain counted"
        );
        if crash_unknown {
            // Another worker must remain held even after the first owner's future is
            // gone and PostgreSQL has yet to confirm rollback.
            Box::pin(prove_live_publication_owner(&worker, candidate, cancel)).await;
        }
        if !matches!(mode, CommitFault::CrashRollback) {
            drain_commit_fault(gate, p).await;
        }
        assert_eq!(losing_facts(p, candidate.scope).await, first);
        Box::pin(prove_live_publication_owner(&worker, candidate, cancel)).await;
        let hold = RecoveryHold::observe(p, candidate.scope).await;
        assert_eq!((hold.turn, hold.ordinal), (paid_generation, position.0));
        eprintln!(
            "R45 {mode:?} after {:.3}s: first {}, fresh reads {}, live legs 2, retained debits 3, unclosed data debit 1. Old turn expires {}, restart floor {}, child deadline {}.",
            detected.elapsed().as_secs_f64(),
            writes[0].outcome,
            reads.len(),
            hold.expires,
            hold.floor,
            hold.deadline
        );
        return (true, observed, Some(hold));
    }
    assert!(
        injected
            .outcomes()
            .iter()
            .any(|entry| entry.op == BOUND && entry.outcome == mode.outcome())
    );
    let exact_attempt: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM task_attempts a JOIN background_tasks j ON j.id=a.task_id
          WHERE (j.company_id,a.task_id,a.attempt_number,a.worker_id,a.execution_generation)=($1,$2,$3,$4,$5)
            AND a.workflow_failure_code='mcp.publication_unavailable')",
    )
    .bind(candidate.scope.company.as_uuid())
    .bind(job)
    .bind(position.0)
    .bind(owner.0)
    .bind(paid_generation)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        exact_attempt,
        "the final stop belongs to the selected paid generation and ordinal"
    );
    let terminal = losing_facts(p, candidate.scope).await;
    assert_eq!(
        terminal,
        LosingFacts {
            failed_attempts: 1,
            markers: 0,
            entries: 0,
            receipts: 0,
        }
    );
    assert!(
        restart_terminal_preflight(p, candidate.scope, lease)
            .await
            .unwrap(),
        "restart observes the exact committed stop without another native check"
    );
    assert_eq!(
        observed.as_ref().unwrap().as_ref().unwrap(),
        &Processed {
            disposition: WorkDisposition::Done,
            successor: None
        }
    );
    assert_eq!(
        Box::pin(worker.process(candidate, cancel)).await.unwrap(),
        WorkDisposition::Done
    );
    assert_eq!(
        losing_facts(p, candidate.scope).await,
        terminal,
        "a stale selected production worker recognizes the terminal stop without a new attempt or effect"
    );
    eprintln!(
        "The real protected filing in scheduled pickup reported first {} then one confirmed terminal stop; final losing facts {terminal:?}.",
        mode.outcome()
    );
    (true, observed, None)
}

fn assert_settlement_bounds(
    events: &[crate::application::workflow::mcp::fixture_settlement::Event],
    scope: ActivationRequest,
    worker: crate::application::workflow::lease::WorkflowWorkerId,
    position: (i32, Option<Uuid>),
    policy: crate::application::workflow::lease::LeasePolicy,
    crashed: bool,
    persistent: bool,
) -> Uuid {
    use crate::application::workflow::mcp::fixture_settlement::Event;
    let [
        Event::Coordinator {
            scope: selected_scope,
            worker: selected_worker,
            ordinal,
            park,
            generation,
            started,
            owner_deadline,
            settlement_deadline,
            cleanup_deadline,
        },
        tail @ ..,
    ] = events
    else {
        panic!("missing original coordinator: {events:?}")
    };
    eprintln!("R47 exact {scope:?} settlement and cleanup endpoints: {events:?}");
    assert_eq!(
        (*selected_scope, *selected_worker, *ordinal, *park),
        (scope, worker, position.0, position.1)
    );
    let guard = policy.supervision_guard();
    assert_eq!(
        *cleanup_deadline,
        (*owner_deadline).min(*started + guard * 3)
    );
    assert_eq!(*settlement_deadline, *cleanup_deadline - guard);
    let mut latest_drop = *started;
    let mut writes = 0;
    let mut reads = 0;
    let mut settled = None;
    let mut debit_finished = None;
    let mut transport_finished = None;
    for event in tail {
        match event {
            Event::Bound {
                op,
                outcome,
                started,
                attempt_until,
                deadline,
                commit_sent,
                dropped,
            } => {
                assert!(*started >= latest_drop && *dropped <= *settlement_deadline);
                assert_eq!(*deadline, *started + policy.persistence_deadline());
                if *op == "action.protected_pending_mcp" {
                    writes += 1;
                    assert_eq!(*attempt_until, *started + policy.attempt_bound());
                    assert!(commit_sent.is_some_and(|sent| sent <= *attempt_until));
                } else {
                    reads += 1;
                    assert_eq!(*op, "action.protected_pending_mcp.recheck");
                    assert_eq!(*attempt_until, *deadline);
                    assert!(commit_sent.is_none());
                }
                eprintln!(
                    "R47 {op} {outcome} elapsed {:?}, A {:?}, T {:?}",
                    *dropped - *started,
                    *attempt_until - *started,
                    *deadline - *started
                );
                latest_drop = *dropped;
            }
            Event::Settled(at) => {
                assert!(*at >= latest_drop && *at <= *settlement_deadline);
                assert!(settled.replace(*at).is_none());
            }
            Event::Debit {
                started,
                until,
                finished,
                confirmed,
            } => {
                assert!(*started >= settled.expect("settlement precedes debit cleanup"));
                assert_eq!(*until, (*cleanup_deadline).min(*started + guard));
                if *confirmed {
                    assert!(*finished <= *until);
                }
                assert!(debit_finished.replace(*finished).is_none());
            }
            Event::Transport {
                started,
                until,
                finished,
                confirmed,
            } => {
                assert!(*started >= debit_finished.expect("debit cleanup precedes transport"));
                assert_eq!(*until, (*cleanup_deadline).min(*started + guard));
                assert!(*finished <= *cleanup_deadline || !confirmed);
                if *confirmed {
                    assert!(*finished <= *until);
                }
                assert!(transport_finished.replace(*finished).is_none());
            }
            Event::Coordinator { .. } => panic!("the tested paid owner starts one coordinator"),
        }
    }
    assert!((1..=2).contains(&writes) && reads <= 1);
    if crashed {
        assert!(settled.is_none() && debit_finished.is_none() && transport_finished.is_none());
        assert_eq!((writes, reads), (1, 0));
    } else {
        assert!(settled.is_some() && debit_finished.is_some());
        if persistent {
            assert_eq!((writes, reads), (1, 1));
        } else {
            assert!(
                transport_finished.is_some(),
                "the in-process fault retains cleanup capacity"
            );
        }
    }
    *generation
}

async fn drain_commit_fault(gate: &mut CommitGate, p: &PostgresPersistence) {
    gate.drain().await;
    // Later writes inherit neither the trigger nor a backend-specific abort row.
    sqlx::raw_sql(
        "DROP TRIGGER lease_gate_arm ON task_attempts;
         DROP TRIGGER aa_lease_gate ON task_attempts;
         DROP FUNCTION lease_gate_uncancellable(); DROP FUNCTION lease_gate();
         DROP TABLE lease_gate_abort;",
    )
    .execute(p.pool())
    .await
    .unwrap();
}

async fn protected_pending_balance(
    p: &PostgresPersistence,
    scope: ActivationRequest,
) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_mcp_review_tickets t
             WHERE (t.company_id,t.run_id,t.execution_id,t.authority_job_id,t.turn_id)
                  =(s.company_id,s.run_id,s.execution_id,s.job_id,s.turn_id)
               AND t.turn_expires_at>clock_timestamp()),
          (SELECT count(*) FROM workflow_mcp_review_debits d WHERE d.origin_turn=s.turn_id
             AND d.id IN(s.audience_first_debit,s.audience_second_debit,s.data_debit)
             AND d.retain_until>clock_timestamp()),
          (SELECT count(*) FROM workflow_mcp_review_debits d WHERE d.origin_turn=s.turn_id
             AND d.id=s.data_debit AND d.closed_at IS NULL)
         FROM workflow_mcp_publication_recovery s
         WHERE (s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap()
}

struct RecoveryControl {
    hold: RecoveryHold,
    worker: crate::application::workflow::lease::WorkflowWorkerId,
    alarm_missed: bool,
    floor_witnessed: bool,
    recovered: bool,
}

struct RecoveryHold {
    scope: ActivationRequest,
    turn: Uuid,
    ordinal: i32,
    expires: chrono::DateTime<chrono::Utc>,
    floor: chrono::DateTime<chrono::Utc>,
    deadline: chrono::DateTime<chrono::Utc>,
}

impl RecoveryHold {
    async fn observe(p: &PostgresPersistence, scope: ActivationRequest) -> Self {
        let (turn, ordinal, expires, floor, deadline) = sqlx::query_as(
            "SELECT s.turn_id,s.ordinal,s.turn_expires_at,
                    workflow_mcp_publication_restart_floor(s),r.deadline
               FROM workflow_mcp_publication_recovery s
               JOIN workflow_runs r ON (r.company_id,r.id)=(s.company_id,s.run_id)
              WHERE (s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)
                AND s.cleared_at IS NULL AND s.inspect_after IS NULL
                AND s.turn_expires_at>clock_timestamp()",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(expires <= floor && floor < deadline);
        Self {
            scope,
            turn,
            ordinal,
            expires,
            floor,
            deadline,
        }
    }

    async fn assert_original_alarm_miss(&self, db: &mut sqlx::PgConnection) {
        let still_held: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_publication_recovery s
               JOIN background_tasks j
                 ON (j.company_id,j.workflow_execution_id,j.id)=(s.company_id,s.execution_id,s.job_id)
               JOIN workflow_executions e
                 ON (e.company_id,e.run_id,e.id)=(s.company_id,s.run_id,s.execution_id)
              WHERE (s.company_id,s.run_id,s.execution_id,s.job_id,s.turn_id,s.ordinal)
                    =($1,$2,$3,$4,$5,$6)
                AND s.cleared_at IS NULL AND s.inspect_after IS NULL
                AND workflow_mcp_publication_restart_floor(s)>clock_timestamp()
                AND j.status='pending' AND j.attempt_ordinal=s.ordinal
                AND e.activated_at IS NULL AND e.completed_at IS NULL
                AND NOT EXISTS(SELECT FROM task_attempts a
                                WHERE a.task_id=s.job_id AND a.attempt_number>=s.ordinal)
                AND NOT EXISTS(SELECT FROM workflow_action_dispatches d WHERE d.job_id=s.job_id)
                AND NOT EXISTS(SELECT FROM workflow_action_receipts receipt
                                WHERE (receipt.company_id,receipt.run_id,receipt.execution_id)
                                     =(s.company_id,s.run_id,s.execution_id)))",
        )
        .bind(self.scope.company.as_uuid())
        .bind(self.scope.run.as_uuid())
        .bind(self.scope.execution.as_uuid())
        .bind(self.scope.job.0)
        .bind(self.turn)
        .bind(self.ordinal)
        .fetch_one(db)
        .await
        .unwrap();
        assert!(
            still_held,
            "the original active alarm must fail while the same job has no progress and is still held"
        );
        eprintln!(
            "R45 original eligible progress alarm failed as expected before restart floor {}",
            self.floor
        );
    }

    async fn assert_mature(&self, p: &PostgresPersistence) {
        let mature: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_publication_recovery s
               JOIN workflow_runs r ON (r.company_id,r.id)=(s.company_id,s.run_id)
              WHERE (s.company_id,s.run_id,s.execution_id,s.job_id,s.turn_id,s.ordinal)
                    =($1,$2,$3,$4,$5,$6)
                AND clock_timestamp()>=workflow_mcp_publication_restart_floor(s)
                AND clock_timestamp()>=s.turn_expires_at AND clock_timestamp()<r.deadline
                AND NOT EXISTS(SELECT FROM workflow_mcp_review_debits d
                                WHERE d.origin_turn=s.turn_id
                                  AND d.id IN (s.audience_first_debit,s.audience_second_debit,s.data_debit)
                                  AND d.retain_until>clock_timestamp()))",
        )
        .bind(self.scope.company.as_uuid())
        .bind(self.scope.run.as_uuid())
        .bind(self.scope.execution.as_uuid())
        .bind(self.scope.job.0)
        .bind(self.turn)
        .bind(self.ordinal)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(
            mature,
            "the ordinary poll may select the same job only after its exact floor and paid retention matured"
        );
    }

    async fn assert_recovered(
        &self,
        p: &PostgresPersistence,
        worker: crate::application::workflow::lease::WorkflowWorkerId,
    ) {
        let new_paid_turn: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_publication_recovery s
               JOIN task_attempts a ON (a.task_id,a.attempt_number,a.execution_generation,a.worker_id)
                                     =(s.job_id,s.ordinal,s.turn_id,s.worker_id)
              WHERE (s.company_id,s.run_id,s.execution_id,s.job_id,s.ordinal,s.worker_id)
                    =($1,$2,$3,$4,$5,$6)
                AND s.turn_id<>$7 AND a.finished_at<=$8
                AND (SELECT count(*) FROM workflow_mcp_review_debits d
                      WHERE d.origin_turn=s.turn_id
                        AND d.id IN (s.audience_first_debit,s.audience_second_debit,s.data_debit)
                        AND d.retain_until>clock_timestamp())=3)",
        )
        .bind(self.scope.company.as_uuid())
        .bind(self.scope.run.as_uuid())
        .bind(self.scope.execution.as_uuid())
        .bind(self.scope.job.0)
        .bind(self.ordinal)
        .bind(worker.0)
        .bind(self.turn)
        .bind(self.deadline)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(
            new_paid_turn,
            "a different worker must pay all three new checks in the original job before its deadline"
        );
        assert_eq!(
            losing_facts(p, self.scope).await,
            LosingFacts {
                failed_attempts: 1,
                markers: 0,
                entries: 0,
                receipts: 0
            }
        );
        eprintln!("R45 ordinary restart paid three new checks and retired the same ordinal once");
    }
}

async fn prove_live_publication_owner(
    original: &WorkflowWorker<'_, PostgresPersistence, ReviewHandlers>,
    candidate: PollCandidate,
    cancel: &CancellationToken,
) {
    type OriginalPosition = (
        i32,
        Option<Uuid>,
        Option<chrono::DateTime<chrono::Utc>>,
        Uuid,
        i64,
    );
    async fn observe(p: &PostgresPersistence, scope: ActivationRequest) -> OriginalPosition {
        sqlx::query_as(
            "SELECT j.attempt_ordinal,j.meta_financial_park_attempt,j.meta_financial_retry_at,s.turn_id,
                    (SELECT count(*) FROM workflow_mcp_review_debits d WHERE d.origin_turn=s.turn_id
                          AND d.id IN(s.audience_first_debit,s.audience_second_debit,s.data_debit))
             FROM background_tasks j JOIN workflow_mcp_publication_recovery s
               ON (j.company_id,j.workflow_execution_id,j.id)=(s.company_id,s.execution_id,s.job_id)
             WHERE (s.company_id,s.run_id,s.execution_id,s.job_id)=($1,$2,$3,$4)
               AND j.status='pending' AND s.turn_expires_at>clock_timestamp()",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
         .bind(scope.job.0).fetch_one(p.pool()).await.unwrap()
    }
    let before = observe(original.port, candidate.scope).await;
    assert_eq!(before.4, 3);
    let other = WorkflowWorker {
        port: original.port,
        handler: original.handler,
        notices: None,
        worker: crate::application::workflow::lease::WorkflowWorkerId(Uuid::new_v4()),
        lease: original.lease,
        poll: original.poll,
        active_jobs: None,
        monitoring: None,
    };
    let (one, two, selected) = tokio::join!(
        original.port.poll_work(None, 128),
        original.port.poll_work(None, 128),
        Box::pin(other.process(candidate, cancel)),
    );
    for page in [one.unwrap(), two.unwrap()] {
        assert!(
            !page
                .candidates
                .iter()
                .any(|work| work.scope == candidate.scope)
        );
    }
    assert_eq!(selected.unwrap(), WorkDisposition::Deferred);
    assert_eq!(
        observe(original.port, candidate.scope).await,
        before,
        "an already-selected competing worker leaves the live owner's ordinal, park, due, turn and debits intact"
    );
}
