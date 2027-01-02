//! Exact execution ownership. A successful handler result is not commit authorization:
//! the result transaction must recheck this fence and close the same attempt.
use super::activation::{ActivatedExecution, ActivationRequest};
use crate::app_error::{AppError, AppResult};
use crate::domain::workflow::{RetrySafety, StepFailure};
use async_trait::async_trait;
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowWorkerId(pub Uuid);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowGeneration(pub Uuid);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowAttempt(pub i32);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkflowFence {
    pub scope: ActivationRequest,
    pub worker: WorkflowWorkerId,
    pub generation: WorkflowGeneration,
    pub attempt: WorkflowAttempt,
}

#[derive(Debug, Clone, Copy)]
pub struct LeasePolicy {
    duration: Duration,
}
impl LeasePolicy {
    pub fn new(duration: Duration) -> AppResult<Self> {
        if !(Duration::from_secs(3)..=Duration::from_secs(60)).contains(&duration) {
            return Err(AppError::BadRequest(
                "Workflow lease must be 3–60 seconds".into(),
            ));
        }
        Ok(Self { duration })
    }
    pub fn duration(self) -> Duration {
        self.duration
    }
    pub fn heartbeat(self) -> Duration {
        self.duration / 3
    }
    /// Write operations, from start to the end of COMMIT. Persistence bounds detect a sick
    /// database and limit lock holding (renew holds the global capacity row); lease length
    /// expresses handler tolerance, not database latency, so they are capped.
    pub fn attempt_bound(self) -> Duration {
        (self.duration / 3).min(Duration::from_secs(2))
    }
    /// A read-only re-read that settles whether an ambiguous COMMIT applied.
    pub fn resolution_bound(self) -> Duration {
        (self.duration / 6).min(Duration::from_secs(1))
    }
    /// The whole client bound of one persistence operation: attempt plus resolution.
    pub fn persistence_deadline(self) -> Duration {
        self.attempt_bound() + self.resolution_bound()
    }
    /// Pool acquisition, counted inside the attempt. Its elapse is definitely not applied.
    pub fn acquire_bound(self) -> Duration {
        (self.attempt_bound() / 2).min(Duration::from_secs(1))
    }
    /// Application backstop around an adapter call; above the deadline, so the adapter
    /// always settles its own outcome first.
    pub fn supervision_guard(self) -> Duration {
        self.persistence_deadline() + (self.duration / 12).min(Duration::from_millis(500))
    }
    pub fn retry_delay(self) -> Duration {
        Duration::from_secs(2)
    }
}

/// Conservative monotonic deadlines derived from persistence time, measured from
/// BEFORE the persistence request. Network/commit latency never extends ownership.
#[derive(Debug, Clone, Copy)]
pub struct LeaseWindow {
    pub expires: Instant,
    pub run_deadline: Instant,
}
#[derive(Debug, Clone)]
pub struct ClaimedWorkflow {
    pub fence: WorkflowFence,
    pub activation: ActivatedExecution,
    pub window: LeaseWindow,
    pub max_result_bytes: usize,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowFailure {
    pub failure: StepFailure,
    pub safety: RetrySafety,
}
pub type WorkflowHandlerResult = Result<Value, WorkflowFailure>;

/// A handler that parked its step in the same commit as its effect (04.11 message steps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspendedWorkflow {
    pub wait: crate::domain::workflow::WaitId,
}

/// A handler either finishes its attempt (output or classified failure) or names the durable
/// wait its own committed transaction parked it in. Suspension is not a failure, and the
/// supervisor must confirm it rather than complete or release the attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectedAuthorityBoundary {
    ActionEntry,
    ActionResult,
    ModelPreparation,
    ModelReady,
    ModelEntry,
    ModelResult,
    Renewal,
    Completion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProtectedAuthorityDelay {
    pub(crate) scope: uuid::Uuid,
    pub(crate) boundary: ProtectedAuthorityBoundary,
    pub(crate) until: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug)]
pub enum WorkflowHandlerOutcome {
    Completed(WorkflowHandlerResult),
    Suspended(SuspendedWorkflow),
    AuthorityDeferred(ProtectedAuthorityDelay),
}
impl From<WorkflowHandlerResult> for WorkflowHandlerOutcome {
    fn from(result: WorkflowHandlerResult) -> Self {
        Self::Completed(result)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseReleaseCause {
    LocalInterruption,
    Deadline,
    LeaseLost,
    StorageFailure,
    InvalidResult,
    ActivationLimit,
    HandlerFailure,
    Classified(WorkflowFailure),
    AuthorityDeferred(ProtectedAuthorityDelay),
}

#[async_trait]
pub trait WorkflowLeases: Send + Sync {
    async fn claim_io(
        &self,
        scope: ActivationRequest,
        worker: WorkflowWorkerId,
        policy: LeasePolicy,
    ) -> AppResult<Option<ClaimedWorkflow>>;
    /// `Ok(None)`: the fence no longer holds. `Err(DatabaseTimeout)`: the renewal was not
    /// confirmed in time, applied or not, so the last confirmed window still bounds ownership.
    async fn renew_io(
        &self,
        fence: WorkflowFence,
        policy: LeasePolicy,
    ) -> AppResult<Option<LeaseWindow>>;
    async fn validate_io(&self, fence: WorkflowFence, policy: LeasePolicy) -> AppResult<bool>;
    async fn release_io(
        &self,
        fence: WorkflowFence,
        policy: LeasePolicy,
        cause: LeaseReleaseCause,
    ) -> AppResult<bool>;
    /// Read-only proof that this exact fence's attempt was closed by the effect park and that
    /// `wait` belongs to the execution's message action. No default: every port states it.
    async fn confirm_suspension(
        &self,
        fence: WorkflowFence,
        wait: crate::domain::workflow::WaitId,
    ) -> AppResult<bool>;
}

/// `Clone` so the worker can confirm a guard-refused completion by re-running it once.
#[derive(Debug, Clone)]
pub struct FencedWorkflowResult {
    pub fence: WorkflowFence,
    pub output: Value,
    /// Bounds the completion transaction like every other fenced persistence operation.
    pub policy: LeasePolicy,
}

/// Retire spent ownership without granting a new attempt. Discovery can be stale,
/// and a worker may no longer provide the handler that originally claimed it.
#[async_trait]
pub trait WorkflowLeaseRecovery: Send + Sync {
    /// Retire already-debited pending work without creating another attempt.
    async fn retire_exhausted_work(
        &self,
        scope: ActivationRequest,
        policy: LeasePolicy,
    ) -> AppResult<bool>;
    async fn retire_expired_io(
        &self,
        scope: ActivationRequest,
        policy: LeasePolicy,
    ) -> AppResult<bool>;
}

#[cfg(test)]
#[path = "lease_bounds_tests.rs"]
mod bounds_tests;
