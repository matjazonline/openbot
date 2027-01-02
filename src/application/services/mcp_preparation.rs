//! Runtime preparation authority. These capabilities never enter a protocol payload.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::{
    Arc,
    atomic::{AtomicI64, AtomicU8, Ordering},
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum McpPreparationFailure {
    #[error("MCP preparation denied")]
    Denied,
    #[error("MCP credential changed")]
    Changed,
    #[error("MCP preparation cancelled")]
    Cancelled,
    #[error("MCP preparation deadline elapsed")]
    Deadline,
    #[error("MCP preparation unavailable")]
    Unavailable,
    #[error("MCP provider rejected the credential")]
    Authentication,
    #[error("MCP provider quota exceeded")]
    Quota,
}
pub type McpPreparationResult<T> = Result<T, McpPreparationFailure>;

/// Local use of one durable W4 session debit. Even failed sends consume attempts.
#[derive(Clone)]
pub(crate) struct McpSessionBudget {
    expires: DateTime<Utc>,
    remaining: Arc<AtomicU8>,
    retry_after: Arc<AtomicI64>,
    argument_bytes: usize,
}

impl McpSessionBudget {
    pub(crate) const MAX_ATTEMPTS: u8 = 6;
    pub(crate) const MAX_ARGUMENT_BYTES: usize = 48 * 1024;
    pub(crate) const MAX_RESULT_BYTES: usize = 32 * 1024;

    pub(crate) fn new(expires: DateTime<Utc>) -> Self {
        Self {
            expires,
            remaining: Arc::new(AtomicU8::new(Self::MAX_ATTEMPTS)),
            retry_after: Arc::new(AtomicI64::new(0)),
            argument_bytes: Self::MAX_ARGUMENT_BYTES,
        }
    }

    pub(crate) fn for_variant_reservation(expires: DateTime<Utc>) -> Self {
        Self {
            argument_bytes: 64 * 1024,
            ..Self::new(expires)
        }
    }

    pub(crate) fn argument_bytes(&self) -> usize {
        self.argument_bytes
    }

    pub(crate) fn take(&self) -> McpPreparationResult<()> {
        if Utc::now() >= self.expires {
            return Err(McpPreparationFailure::Deadline);
        }
        self.remaining
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                count.checked_sub(1)
            })
            .map_err(|_| McpPreparationFailure::Quota)?;
        Ok(())
    }

    pub(crate) fn record_retry_after(&self, at: DateTime<Utc>) {
        self.retry_after
            .fetch_max(at.timestamp_micros(), Ordering::AcqRel);
    }

    pub(crate) fn retry_after(&self) -> Option<DateTime<Utc>> {
        let micros = self.retry_after.load(Ordering::Acquire);
        (micros > 0)
            .then(|| DateTime::from_timestamp_micros(micros))
            .flatten()
    }
}

#[async_trait]
pub trait McpRequestAuthority: Send + Sync {
    async fn check(&self) -> McpPreparationResult<()>;
}

#[async_trait]
pub(crate) trait CalendarDriftReporter: Send + Sync {
    async fn record_drift(&self) -> McpPreparationResult<()>;
}

#[derive(Clone)]
pub struct McpPreparation {
    pub deadline: DateTime<Utc>,
    pub cancellation: CancellationToken,
    authority: Arc<dyn McpRequestAuthority>,
    calendar_drift: Option<Arc<dyn CalendarDriftReporter>>,
    session_budget: Option<McpSessionBudget>,
    failure: Arc<AtomicU8>,
}
impl McpPreparation {
    pub fn new(
        deadline: DateTime<Utc>,
        cancellation: CancellationToken,
        authority: Arc<dyn McpRequestAuthority>,
    ) -> Self {
        Self {
            deadline,
            cancellation,
            authority,
            calendar_drift: None,
            session_budget: None,
            failure: Arc::new(AtomicU8::new(0)),
        }
    }
    pub async fn check(&self) -> McpPreparationResult<()> {
        let remaining = (self.deadline - Utc::now())
            .to_std()
            .map_err(|_| self.remember(McpPreparationFailure::Deadline))?;
        let result = tokio::select! { biased;
            _ = self.cancellation.cancelled() => Err(McpPreparationFailure::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(McpPreparationFailure::Deadline),
            result = self.authority.check() => result,
        };
        result.map_err(|failure| self.remember(failure))?;
        if self.cancellation.is_cancelled() {
            return Err(self.remember(McpPreparationFailure::Cancelled));
        }
        if Utc::now() >= self.deadline {
            return Err(self.remember(McpPreparationFailure::Deadline));
        }
        Ok(())
    }
    pub(crate) fn with_calendar_drift(mut self, reporter: Arc<dyn CalendarDriftReporter>) -> Self {
        self.calendar_drift = Some(reporter);
        self
    }

    pub(crate) fn with_session_budget(mut self, budget: McpSessionBudget) -> Self {
        self.session_budget = Some(budget);
        self
    }

    pub(crate) fn session_budget(&self) -> Option<&McpSessionBudget> {
        self.session_budget.as_ref()
    }

    pub(crate) async fn calendar_owner_drift(&self) -> McpPreparationResult<()> {
        self.calendar_drift
            .as_ref()
            .ok_or(McpPreparationFailure::Denied)?
            .record_drift()
            .await
    }

    /// Returns a fresh preparation handle sharing the same deadline, cancellation token,
    /// and live authority check, with a zeroed failure latch (for a bounded read-only retry).
    pub fn fresh_latch(&self) -> Self {
        Self {
            deadline: self.deadline,
            cancellation: self.cancellation.clone(),
            authority: self.authority.clone(),
            calendar_drift: self.calendar_drift.clone(),
            session_budget: self.session_budget.clone(),
            failure: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn failure(&self) -> Option<McpPreparationFailure> {
        match self.failure.load(Ordering::Acquire) {
            1 => Some(McpPreparationFailure::Denied),
            2 => Some(McpPreparationFailure::Changed),
            3 => Some(McpPreparationFailure::Cancelled),
            4 => Some(McpPreparationFailure::Deadline),
            5 => Some(McpPreparationFailure::Unavailable),
            6 => Some(McpPreparationFailure::Authentication),
            7 => Some(McpPreparationFailure::Quota),
            _ => None,
        }
    }
    pub fn remember(&self, failure: McpPreparationFailure) -> McpPreparationFailure {
        let code = match failure {
            McpPreparationFailure::Denied => 1,
            McpPreparationFailure::Changed => 2,
            McpPreparationFailure::Cancelled => 3,
            McpPreparationFailure::Deadline => 4,
            McpPreparationFailure::Unavailable => 5,
            McpPreparationFailure::Authentication => 6,
            McpPreparationFailure::Quota => 7,
        };
        let _ = self
            .failure
            .compare_exchange(0, code, Ordering::AcqRel, Ordering::Acquire);
        failure
    }
}
