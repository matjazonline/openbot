//! Reusable single-slot worker. Production handler wiring belongs to the owning
//! action/agent subsystems; notification delivery is never a prerequisite.
use super::{
    activation::*, batch::*, children::*, completion::*, decisions::*, guard::*, lease::*,
    polling::*, supervise::*, waits::*,
};
use crate::application::app_error::{AppError, AppResult};
use crate::application::services::runtime_metrics::ActiveWorkflowJobs;
use crate::domain::monitoring::MonitoringService;
use async_trait::async_trait;
use std::{future::Future, pin::Pin, time::Duration};
use tokio::{
    sync::Notify,
    time::{Instant, sleep_until},
};
use tokio_util::sync::CancellationToken;

#[cfg(test)]
#[path = "worker_fixture_observation.rs"]
pub(crate) mod fixture_observation;
#[cfg(test)]
use fixture_observation::{DispatchOrigin, Selection};

/// A complete entry prepared under a pending owner, or a request to use the
/// ordinary claim path. The continuation is owned by this exact worker.
pub enum PreparedIoStart<'a> {
    Ordinary,
    Deferred,
    Finished,
    Ready {
        claim: Box<ClaimedWorkflow>,
        run: Pin<Box<dyn Future<Output = WorkflowHandlerOutcome> + Send + 'a>>,
    },
}

#[async_trait]
pub trait WorkflowHandler: Send + Sync {
    /// Pure, nonblocking capability decision. Missing support spends no attempt.
    fn supports(&self, kind: &WorkflowStepKind) -> bool;
    async fn prepare_io_start<'a>(
        &'a self,
        _: ActivationRequest,
        _: &WorkflowStepKind,
        _: WorkflowWorkerId,
        _: &CancellationToken,
    ) -> AppResult<PreparedIoStart<'a>> {
        Ok(PreparedIoStart::Ordinary)
    }

    /// Effect permission, receipts and replay safety remain the handler's contract.
    /// A handler for an action-owned kind (`actions::marker_owned_effect_kind`) must
    /// perform effects only after a committed record of them: ActionService's marker-first
    /// dispatch, or the kind's documented equivalent there (`memory.save`'s intent committed
    /// with its park). Retirement treats "no marker" as "no effect" for those kinds.
    async fn execute(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome;
}

pub struct WorkflowWorker<'a, P, H> {
    pub port: &'a P,
    pub handler: &'a H,
    /// Renders `decision.human` notices inside the park transaction. Without it the worker
    /// leaves decision steps unsupported.
    pub notices: Option<&'a DecisionNotices>,
    pub worker: WorkflowWorkerId,
    pub lease: LeasePolicy,
    pub poll: PollPolicy,
    /// Counts this slot in the runtime panel's active jobs while it executes one. `None` where
    /// nothing samples the process, as in tests.
    pub active_jobs: Option<&'a ActiveWorkflowJobs>,
    /// Counts confirmed guard violations (`workflow_guard_violations_total`). `None` in tests
    /// that do not observe metrics.
    pub monitoring: Option<&'a dyn MonitoringService>,
}
// Candidate operations may be confirmed once. Errors after a handler has run must
// propagate without re-entering that candidate, including errors from compensation.
enum ProcessFailure {
    Candidate(AppError),
    AfterHandler(AppError),
}

impl From<AppError> for ProcessFailure {
    fn from(error: AppError) -> Self {
        Self::Candidate(error)
    }
}

impl ProcessFailure {
    fn into_error(self) -> AppError {
        match self {
            Self::Candidate(error) | Self::AfterHandler(error) => error,
        }
    }
}

// Keep the deployed loop free of test hooks. The observed entry expands the
// same loop and can await a local fixture observation without requiring Send.
macro_rules! scheduler_dispatch {
    ($worker:ident, $shutdown:ident, $candidate:ident) => {
        tokio::select! { biased;
            _ = $shutdown.cancelled() => return,
            result = Box::pin($worker.process_step($candidate, $shutdown)) => result,
        }
    };
    ($worker:ident, $shutdown:ident, $candidate:ident, $observer:ident, $selection:expr) => {{
        let observed = tokio::select! { biased;
            _ = $shutdown.cancelled() => return,
            result = $observer.dispatch($selection, Box::pin($worker.process_step($candidate, $shutdown)), $shutdown) => result,
        };
        let Some(processed) = observed else { return };
        processed
    }};
}

macro_rules! scheduler_withdraw {
    ($worker:ident, $ticket:ident) => {
        $worker.port.withdraw_demand($worker.worker, $ticket).await
    };
    ($worker:ident, $ticket:ident, $observer:ident, $selection:ident) => {{
        let result = $worker.port.withdraw_demand($worker.worker, $ticket).await;
        $observer.withdrawal($selection, $ticket, &result);
        result
    }};
}

macro_rules! run_scheduler {
    ($worker:ident, $wakeup:ident, $shutdown:ident $(, $observer:ident)?) => {{
        $(let (mut page_number, _) = (0_u64, &$observer);)?
        loop {
            let page = tokio::select! { biased;
                _ = $shutdown.cancelled() => return,
                result = $worker.port.poll_fair($worker.worker, $worker.poll.page_size()) => result,
            };
            $(
                page_number += 1;
                $observer.poll($worker.worker, page_number, &page);
            )?
            match page {
                Ok(page) => {
                    let mut budget = ChainBudget::new($worker.poll);
                    for candidate in page.candidates {
                        $(
                            let (_, selection) = (&$observer, Selection {
                                worker: $worker.worker,
                                page: page_number,
                                candidate,
                                origin: DispatchOrigin::Page { demand: page.demand },
                                chain_left: budget.left,
                                chain_time: budget.time,
                                selected: Instant::now(),
                                selected_utc: chrono::Utc::now(),
                            });
                        )?
                        let processed = scheduler_dispatch!($worker, $shutdown, candidate $(, $observer, selection)?);
                        let mut successor = processed.as_ref().ok().and_then(|done| done.successor);
                        let result = processed.map(|done| done.disposition);
                        if matches!(result, Ok(WorkDisposition::Unsupported))
                            && let Some(ticket) = page.demand
                            && let Err(error) = scheduler_withdraw!($worker, ticket $(, $observer, selection)?)
                        {
                            tracing::warn!(error = %error, "Workflow demand withdrawal failed");
                        }
                        if matches!(result, Ok(WorkDisposition::Deferred)) {
                            break; // Outstanding supported demand must get the very next retry.
                        }
                        if let Err(error) = result {
                            tracing::warn!(company_id = %candidate.scope.company.as_uuid(),
                                run_id = %candidate.scope.run.as_uuid(), error = %error,
                                "Workflow poll candidate failed");
                        }
                        // The run's next step, taken now rather than at the next poll. Its result
                        // decides only the chain; the page reactions above stay the polled
                        // candidate's (B10-D1).
                        $(let (mut predecessor, _) = (candidate, &$observer);)?
                        while let Some(scope) = successor.take() {
                            if !budget.admits() {
                                // The successor waits for the next poll; tuning evidence (B10-F2).
                                $(
                                    $observer.spent(Selection {
                                        worker: $worker.worker,
                                        page: page_number,
                                        candidate: PollCandidate { scope, work: PollWork::Job },
                                        origin: DispatchOrigin::Successor { predecessor },
                                        chain_left: budget.left,
                                        chain_time: budget.time,
                                        selected: Instant::now(),
                                        selected_utc: chrono::Utc::now(),
                                    });
                                )?
                                tracing::debug!(company_id = %scope.company.as_uuid(),
                                    run_id = %scope.run.as_uuid(),
                                    "Workflow successor chain reached its page budget");
                                break;
                            }
                            let started = Instant::now();
                            let next = PollCandidate {
                                scope,
                                work: PollWork::Job,
                            };
                            let processed = scheduler_dispatch!($worker, $shutdown, next $(, $observer, Selection {
                                worker: $worker.worker,
                                page: page_number,
                                candidate: next,
                                origin: DispatchOrigin::Successor { predecessor },
                                chain_left: budget.left,
                                chain_time: budget.time,
                                selected: started,
                                selected_utc: chrono::Utc::now(),
                            })?);
                            budget.spend(started.elapsed());
                            $({ let _ = &$observer; predecessor = next; })?
                            match processed {
                                Ok(done) if done.disposition == WorkDisposition::Done => {
                                    successor = done.successor;
                                }
                                Ok(_) => {}
                                Err(error) => {
                                    tracing::warn!(company_id = %scope.company.as_uuid(),
                                        run_id = %scope.run.as_uuid(), error = %error,
                                        "Workflow successor failed");
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, "Workflow poll failed; periodic retry remains active");
                }
            }
            // Even a full unchanged page pays a positive delay. Hints coalesce,
            // and a storm cannot exceed one scan per 50ms. No detached listener.
            let next = Instant::now() + $worker.poll.interval();
            let earliest = Instant::now() + Duration::from_millis(50);
            tokio::select! { biased;
                _ = $shutdown.cancelled() => return,
                _ = sleep_until(next) => {},
                _ = $wakeup.notified() => {
                    tokio::select! { biased;
                        _ = $shutdown.cancelled() => return,
                        _ = sleep_until(earliest) => {},
                    }
                }
            }
        }
    }};
}

impl<P, H> WorkflowWorker<'_, P, H>
where
    P: WorkflowPolling
        + WorkflowFairPolling
        + WorkflowBatch
        + WorkflowWaits
        + WorkflowChildren
        + WorkflowDecisions
        + WorkflowLeases
        + WorkflowLeaseRecovery
        + WorkflowCompletion
        + super::channel_reply::WorkflowFinalizations
        + WorkflowGuardFailure,
    H: WorkflowHandler,
{
    /// Own one actual operation at a time. Dropping the loop drops its in-flight
    /// future; an interrupted committed claim expires through the existing ledger.
    pub async fn run(&self, wakeup: &Notify, shutdown: &CancellationToken) {
        run_scheduler!(self, wakeup, shutdown);
    }

    #[cfg(test)]
    pub(crate) async fn run_observed(
        &self,
        wakeup: &Notify,
        shutdown: &CancellationToken,
        observer: std::sync::Arc<dyn fixture_observation::Observer>,
    ) {
        fixture_observation::observe(observer.clone(), async {
            run_scheduler!(self, wakeup, shutdown, observer);
        })
        .await;
    }

    /// A guard violation from the worker's own write is acted on only if an immediate re-run
    /// trips a guard again: guards compare the clock at COMMIT, and a re-run that sees the moved
    /// clock takes its owned path (expiry, lease retirement, wait timeout) instead. A violation
    /// that repeats is a disagreement between Rust and SQL, and fails the run.
    pub async fn process(
        &self,
        candidate: PollCandidate,
        shutdown: &CancellationToken,
    ) -> AppResult<WorkDisposition> {
        Box::pin(self.process_step(candidate, shutdown))
            .await
            .map(|done| done.disposition)
    }

    #[cfg(test)]
    pub(crate) async fn process_for_fixture(
        &self,
        candidate: PollCandidate,
        shutdown: &CancellationToken,
    ) -> AppResult<Processed> {
        Box::pin(self.process_step(candidate, shutdown)).await
    }

    async fn process_step(
        &self,
        candidate: PollCandidate,
        shutdown: &CancellationToken,
    ) -> AppResult<Processed> {
        let first = Box::pin(self.process_once(candidate, shutdown)).await;
        if !matches!(
            first,
            Err(ProcessFailure::Candidate(AppError::WorkflowGuard(_)))
        ) {
            return first.map_err(ProcessFailure::into_error);
        }
        match Box::pin(self.process_once(candidate, shutdown)).await {
            Err(ProcessFailure::Candidate(AppError::WorkflowGuard(violation))) => {
                let site = match candidate.work {
                    PollWork::ExpiredRun => GuardSite::RunExpiry,
                    PollWork::ExpiredLease | PollWork::ExhaustedPending => GuardSite::LeaseExpiry,
                    PollWork::Job | PollWork::Wait | PollWork::MessageReceipt => GuardSite::Step,
                };
                Box::pin(self.fail_on_guard(GuardFailure {
                    scope: candidate.scope,
                    violation,
                    site,
                    fence: None,
                }))
                .await
                .map(Processed::from)
            }
            other => other.map_err(ProcessFailure::into_error),
        }
    }

    async fn process_once(
        &self,
        candidate: PollCandidate,
        shutdown: &CancellationToken,
    ) -> Result<Processed, ProcessFailure> {
        let scope = candidate.scope;
        match candidate.work {
            PollWork::ExpiredRun => {
                self.port.expire_run(scope).await?;
                return Ok(Processed::DONE);
            }
            PollWork::Wait => {
                let progress = self.port.resume_wait(scope).await?;
                return Ok(Processed::then(wait_successor(scope, &progress)));
            }
            PollWork::ExpiredLease => {
                self.port.retire_expired_io(scope, self.lease).await?;
                return Ok(Processed::DONE);
            }
            PollWork::ExhaustedPending => {
                self.port.retire_exhausted_work(scope, self.lease).await?;
                return Ok(Processed::DONE);
            }
            PollWork::MessageReceipt => {
                self.port
                    .consume_message_receipts(scope, self.lease)
                    .await?;
                return Ok(Processed::DONE);
            }
            PollWork::Job => {}
        }
        // Held across the job and dropped on every way out of it, cancellation included.
        let _active = self.active_jobs.map(ActiveWorkflowJobs::enter);
        if !matches!(
            self.port.resume_finalization(scope).await?,
            super::channel_reply::FinalizationProgress::Unstaged
        ) {
            return Ok(Processed::DONE);
        }
        let kind = self.port.step_kind(scope).await?;
        let parked = match kind.0.as_str() {
            kind if super::batch::is_pure_kind(kind) => {
                let batch = self
                    .port
                    .advance_pure(scope, BatchBudget::new(16, Duration::from_millis(100))?)
                    .await?;
                return Ok(Processed::then(batch_successor(&batch)));
            }
            "wait.event" | "wait.timer" => self.port.park_wait(scope).await?,
            // The parent parks on its child; no worker waits for the child (07-D1 §D1.2).
            "workflow.call" | "flow.repeat" => self.port.park_child(scope).await?,
            "decision.human" if self.notices.is_some() => {
                let notices = self.notices.ok_or_else(|| {
                    crate::app_error::AppError::Internal("Decision notices unavailable".into())
                })?;
                let parked = self.port.park_decision(scope, notices).await?;
                if parked.is_some() {
                    notices.notify_delivery_wakeup();
                }
                parked
            }
            "integration.request_connect" | "integration.request_secret"
                if self.notices.is_some() =>
            {
                let notices = self.notices.ok_or_else(|| {
                    crate::app_error::AppError::Internal("Decision notices unavailable".into())
                })?;
                let parked = self.port.park_integration_card(scope, notices).await?;
                if let Some(ref card) = parked
                    && card.external_deliveries_enqueued
                {
                    notices.notify_delivery_wakeup();
                }
                parked.map(|card| card.parked)
            }
            _ if is_io_kind(&kind.0) && self.handler.supports(&kind) => {
                return self.execute_io(scope, &kind, shutdown).await;
            }
            _ => return Ok(WorkDisposition::Unsupported.into()),
        };
        if parked.is_none() {
            return Ok(Processed::DONE);
        }
        let progress = self.port.resume_wait(scope).await?;
        Ok(Processed::then(wait_successor(scope, &progress)))
    }

    async fn execute_io(
        &self,
        scope: ActivationRequest,
        kind: &WorkflowStepKind,
        shutdown: &CancellationToken,
    ) -> Result<Processed, ProcessFailure> {
        match Box::pin(
            self.port
                .advance_protected_result(scope, self.worker, self.lease),
        )
        .await?
        {
            ProtectedResultProgress::NoResult => {}
            ProtectedResultProgress::Deferred => return Ok(WorkDisposition::Deferred.into()),
            ProtectedResultProgress::Finished(successor) => return Ok(Processed::then(successor)),
        }
        let started = Box::pin(
            self.handler
                .prepare_io_start(scope, kind, self.worker, shutdown),
        )
        .await?;
        let (claim, handler) = match started {
            PreparedIoStart::Deferred => return Ok(WorkDisposition::Deferred.into()),
            PreparedIoStart::Finished => return Ok(Processed::DONE),
            PreparedIoStart::Ready { claim, run } => (*claim, run),
            PreparedIoStart::Ordinary => {
                let Some(claim) = self.port.claim_io(scope, self.worker, self.lease).await? else {
                    return Ok(WorkDisposition::Deferred.into());
                };
                let for_handler = claim.clone();
                let handler: Pin<Box<dyn Future<Output = WorkflowHandlerOutcome> + Send>> =
                    Box::pin(async move { self.handler.execute(kind, &for_handler).await });
                (claim, handler)
            }
        };
        let result = supervise_io(
            self.port,
            claim,
            self.lease,
            Instant::now() + Duration::from_secs(60),
            handler,
            shutdown.cancelled(),
        )
        .await;
        if let SupervisedResult::Ready(result) = result {
            return self
                .complete_confirmed(result)
                .await
                .map_err(ProcessFailure::AfterHandler);
        }
        Ok(Processed::DONE)
    }

    /// The handler already ran, so a refused completion is confirmed here, under the claim's
    /// fence, and never re-raised: re-running the candidate would only find its own claim.
    async fn complete_confirmed(&self, result: FencedWorkflowResult) -> AppResult<Processed> {
        let fence = result.fence;
        let retry = result.clone();
        let policy = result.policy;
        let first = self.port.complete_io(result).await;
        if let Err(AppError::ProtectedAuthorityDeferred(delay)) = first {
            self.port
                .release_io(fence, policy, LeaseReleaseCause::AuthorityDeferred(delay))
                .await?;
            return Ok(WorkDisposition::Deferred.into());
        }
        if !matches!(first, Err(AppError::WorkflowGuard(_))) {
            // Any other outcome, error included, propagates exactly as before.
            return first.map(|step| Processed::then(step.as_ref().and_then(committed_successor)));
        }
        match self.port.complete_io(retry).await {
            Err(AppError::WorkflowGuard(violation)) => Box::pin(self.fail_on_guard(GuardFailure {
                scope: fence.scope,
                violation,
                site: GuardSite::Step,
                fence: Some(fence),
            }))
            .await
            .map(Processed::from),
            other => other.map(|step| Processed::then(step.as_ref().and_then(committed_successor))),
        }
    }

    async fn fail_on_guard(&self, failure: GuardFailure) -> AppResult<WorkDisposition> {
        let (scope, site) = (failure.scope, failure.site);
        let guard = failure.violation.guard().to_owned();
        let message = failure.violation.message().to_owned();
        let outcome = self.port.fail_run_on_guard(failure).await;
        let label = outcome.as_ref().map_or("error", |outcome| outcome.as_str());
        if let Some(monitoring) = self.monitoring {
            monitoring.increment_counter(
                "workflow_guard_violations_total",
                1,
                &[
                    ("guard", &guard),
                    ("site", site.as_str()),
                    ("outcome", label),
                ],
            );
        }
        match outcome {
            Ok(_) => {
                tracing::warn!(company_id = %scope.company.as_uuid(), run_id = %scope.run.as_uuid(),
                    guard = %guard, site = site.as_str(), outcome = label, error = %message,
                    "Workflow guard refused the worker's write twice");
                Ok(WorkDisposition::Done)
            }
            Err(error) => {
                tracing::error!(company_id = %scope.company.as_uuid(), run_id = %scope.run.as_uuid(),
                    guard = %guard, site = site.as_str(), error = %error, refused = %message,
                    "Workflow guard violation could not fail its run");
                Err(error)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkDisposition {
    Done,
    Deferred,
    Unsupported,
}

/// What processing one candidate did, and the run's next activation when this call committed a
/// step whose successor persistence named. The worker takes that successor at once instead of at
/// the next poll (B10-D1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Processed {
    pub(crate) disposition: WorkDisposition,
    pub(crate) successor: Option<ActivationRequest>,
}

impl Processed {
    const DONE: Self = Self::then(None);

    const fn then(successor: Option<ActivationRequest>) -> Self {
        Self {
            disposition: WorkDisposition::Done,
            successor,
        }
    }
}

impl From<WorkDisposition> for Processed {
    fn from(disposition: WorkDisposition) -> Self {
        Self {
            disposition,
            successor: None,
        }
    }
}

/// A replay names a successor that already existed and may already be done; only a step this
/// call committed makes new work.
fn committed_successor(step: &CommittedWorkflowStep) -> Option<ActivationRequest> {
    step.successor
        .filter(|_| step.disposition == CommitDisposition::Committed)
}

/// `completed` counts the pure steps this call committed. A replay, or a boundary at the
/// requested job itself, commits none and names nothing new.
fn batch_successor(batch: &BatchResult) -> Option<ActivationRequest> {
    batch.continuation.filter(|_| batch.completed > 0)
}

fn wait_successor(scope: ActivationRequest, progress: &WaitProgress) -> Option<ActivationRequest> {
    match progress {
        WaitProgress::Completed(step) => committed_successor(step),
        // The parked agent job itself was reopened, due now.
        WaitProgress::Continued => Some(scope),
        _ => None,
    }
}

/// Successors share one budget per polled page: at most a page's worth of them and one poll
/// interval of their time, so chaining holds a worker at most one interval longer than before
/// it scans again. Checked before each successor; a long step spends it all.
struct ChainBudget {
    left: u16,
    time: Duration,
}

impl ChainBudget {
    fn new(poll: PollPolicy) -> Self {
        Self {
            left: poll.page_size(),
            time: poll.interval(),
        }
    }

    fn admits(&self) -> bool {
        self.left > 0 && !self.time.is_zero()
    }

    fn spend(&mut self, elapsed: Duration) {
        self.left = self.left.saturating_sub(1);
        self.time = self.time.saturating_sub(elapsed);
    }
}

#[cfg(test)]
#[path = "worker_chain_tests.rs"]
mod chain_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::workflow::{
        ExecutionId, ResponseDisposition, RouteSelection, RunId, TransitionTarget,
    };
    use uuid::Uuid;

    fn activation() -> ActivationRequest {
        ActivationRequest {
            company: super::super::CompanyId::new(Uuid::new_v4()),
            run: RunId::new(Uuid::new_v4()),
            execution: ExecutionId::new(Uuid::new_v4()),
            job: WorkflowJobId(Uuid::new_v4()),
        }
    }

    fn step(
        disposition: CommitDisposition,
        successor: Option<ActivationRequest>,
    ) -> CommittedWorkflowStep {
        CommittedWorkflowStep {
            disposition,
            response_disposition: ResponseDisposition::Automatic,
            output: serde_json::json!({}),
            route: RouteSelection::Success,
            target: TransitionTarget::End,
            successor,
        }
    }

    fn batch(
        disposition: BatchDisposition,
        completed: u8,
        continuation: Option<ActivationRequest>,
    ) -> BatchResult {
        BatchResult {
            disposition,
            response_disposition: None,
            completed,
            last: activation(),
            continuation,
        }
    }

    #[test]
    fn worker_chain_only_a_committed_step_names_its_successor() {
        let next = activation();
        assert_eq!(
            committed_successor(&step(CommitDisposition::Committed, Some(next))),
            Some(next)
        );
        assert_eq!(
            committed_successor(&step(CommitDisposition::Replayed, Some(next))),
            None
        );
        assert_eq!(
            committed_successor(&step(CommitDisposition::Committed, None)),
            None
        );
    }

    #[test]
    fn worker_chain_a_pure_batch_continues_only_after_committing_a_step() {
        let next = activation();
        assert_eq!(
            batch_successor(&batch(BatchDisposition::Yielded, 16, Some(next))),
            Some(next)
        );
        assert_eq!(
            batch_successor(&batch(BatchDisposition::Boundary, 2, Some(next))),
            Some(next)
        );
        // A replay of a completed execution and a boundary at the requested job commit nothing.
        assert_eq!(
            batch_successor(&batch(BatchDisposition::Replay, 0, Some(next))),
            None
        );
        assert_eq!(
            batch_successor(&batch(BatchDisposition::Boundary, 0, Some(next))),
            None
        );
        assert_eq!(
            batch_successor(&batch(BatchDisposition::Completed, 3, None)),
            None
        );
    }

    #[test]
    fn worker_chain_waits_continue_on_a_committed_successor_or_a_reopened_job() {
        let (scope, next) = (activation(), activation());
        let completed =
            |disposition| WaitProgress::Completed(Box::new(step(disposition, Some(next))));
        assert_eq!(
            wait_successor(scope, &completed(CommitDisposition::Committed)),
            Some(next)
        );
        assert_eq!(
            wait_successor(scope, &completed(CommitDisposition::Replayed)),
            None
        );
        assert_eq!(wait_successor(scope, &WaitProgress::Continued), Some(scope));
        for progress in [
            WaitProgress::Pending,
            WaitProgress::Refused,
            WaitProgress::NextRound,
            WaitProgress::Expired(CommitDisposition::Committed),
            WaitProgress::Failed {
                disposition: CommitDisposition::Committed,
                reason: WaitFailureReason::InvalidOutput,
            },
        ] {
            assert_eq!(wait_successor(scope, &progress), None, "{progress:?}");
        }
    }

    #[test]
    fn worker_chain_budget_is_one_page_of_successors_and_one_interval() {
        let poll = PollPolicy::new(Duration::from_secs(1), 2).unwrap();
        let mut budget = ChainBudget::new(poll);
        assert!(budget.admits());
        budget.spend(Duration::from_millis(10));
        assert!(budget.admits());
        budget.spend(Duration::from_millis(10));
        assert!(!budget.admits(), "a page's worth of successors");

        let poll = PollPolicy::new(Duration::from_millis(300), 16).unwrap();
        let mut budget = ChainBudget::new(poll);
        budget.spend(Duration::from_millis(200));
        assert!(budget.admits());
        budget.spend(Duration::from_millis(200));
        assert!(!budget.admits(), "one poll interval of successor time");
    }
}
