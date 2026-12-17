//! What one company may hold at once besides its workflow jobs, set by deployment operators. Each
//! limit has a default for every company, and a company may have its own. Where a limit is applied
//! it is read again, so a change reaches the next run, event or call without a restart.
use crate::application::{
    app_error::{AppError, AppResult},
    memory::{MAX_BACKGROUND_IN_FLIGHT, MAX_INTERACTIVE_IN_FLIGHT},
    services::inbound_event_worker::WORKER_CONCURRENCY,
};
use async_trait::async_trait;
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkLimit {
    /// Active runs started by webhooks and change watchers.
    TriggerRuns,
    /// Top-level runs that no worker has started yet.
    QueuedRuns,
    /// Provider events handled at once by one process.
    InboundEvents,
    /// Memory calls made for runs (recall, tools, `memory.load`) at once by one process.
    MemoryCalls,
    /// Promised saves at once, and lifecycle calls at once by one process.
    BackgroundMemoryCalls,
}

impl WorkLimit {
    pub const ALL: [Self; 5] = [
        Self::TriggerRuns,
        Self::QueuedRuns,
        Self::InboundEvents,
        Self::MemoryCalls,
        Self::BackgroundMemoryCalls,
    ];

    /// The name of its field in [`WorkLimits`], which is also its field in a submitted form.
    pub const fn key(self) -> &'static str {
        match self {
            Self::TriggerRuns => "trigger_runs",
            Self::QueuedRuns => "queued_runs",
            Self::InboundEvents => "inbound_events",
            Self::MemoryCalls => "memory_calls",
            Self::BackgroundMemoryCalls => "background_memory_calls",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::TriggerRuns => "Webhook and watcher runs",
            Self::QueuedRuns => "Runs waiting to start",
            Self::InboundEvents => "Inbound events at once",
            Self::MemoryCalls => "Memory calls during runs",
            Self::BackgroundMemoryCalls => "Background memory calls",
        }
    }

    pub const fn default_value(self) -> u16 {
        match self {
            Self::TriggerRuns => 32,
            Self::QueuedRuns => 10_000,
            Self::InboundEvents | Self::MemoryCalls => 2,
            Self::BackgroundMemoryCalls => 1,
        }
    }

    /// Work that shares a fixed number of slots stops one short of them, so a company at its
    /// limit always leaves a slot for another.
    pub const fn max(self) -> u16 {
        match self {
            Self::TriggerRuns => 1024,
            Self::QueuedRuns => 10_000,
            Self::InboundEvents => WORKER_CONCURRENCY as u16 - 1,
            Self::MemoryCalls => MAX_INTERACTIVE_IN_FLIGHT as u16 - 1,
            Self::BackgroundMemoryCalls => MAX_BACKGROUND_IN_FLIGHT as u16 - 1,
        }
    }

    /// The one check every writer of a limit passes.
    pub fn accept(self, value: u16) -> AppResult<u16> {
        if (1..=self.max()).contains(&value) {
            return Ok(value);
        }
        Err(AppError::BadRequest(format!(
            "{} must be between 1 and {}",
            self.label(),
            self.max()
        )))
    }
}

/// One value per [`WorkLimit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct WorkLimits<T = u16> {
    pub trigger_runs: T,
    pub queued_runs: T,
    pub inbound_events: T,
    pub memory_calls: T,
    pub background_memory_calls: T,
}

/// A company's own limits; `None` follows the default.
pub type OwnWorkLimits = WorkLimits<Option<u16>>;

impl<T> WorkLimits<T> {
    pub fn get(&self, limit: WorkLimit) -> &T {
        match limit {
            WorkLimit::TriggerRuns => &self.trigger_runs,
            WorkLimit::QueuedRuns => &self.queued_runs,
            WorkLimit::InboundEvents => &self.inbound_events,
            WorkLimit::MemoryCalls => &self.memory_calls,
            WorkLimit::BackgroundMemoryCalls => &self.background_memory_calls,
        }
    }

    pub fn try_from_fn<E>(mut value: impl FnMut(WorkLimit) -> Result<T, E>) -> Result<Self, E> {
        Ok(Self {
            trigger_runs: value(WorkLimit::TriggerRuns)?,
            queued_runs: value(WorkLimit::QueuedRuns)?,
            inbound_events: value(WorkLimit::InboundEvents)?,
            memory_calls: value(WorkLimit::MemoryCalls)?,
            background_memory_calls: value(WorkLimit::BackgroundMemoryCalls)?,
        })
    }

    pub fn from_fn(mut value: impl FnMut(WorkLimit) -> T) -> Self {
        Self {
            trigger_runs: value(WorkLimit::TriggerRuns),
            queued_runs: value(WorkLimit::QueuedRuns),
            inbound_events: value(WorkLimit::InboundEvents),
            memory_calls: value(WorkLimit::MemoryCalls),
            background_memory_calls: value(WorkLimit::BackgroundMemoryCalls),
        }
    }
}

impl Default for WorkLimits {
    fn default() -> Self {
        Self::from_fn(WorkLimit::default_value)
    }
}

impl WorkLimits {
    pub fn accepted(self) -> AppResult<Self> {
        Self::try_from_fn(|limit| limit.accept(*self.get(limit)))
    }
}

impl OwnWorkLimits {
    pub const NONE: Self = Self {
        trigger_runs: None,
        queued_runs: None,
        inbound_events: None,
        memory_calls: None,
        background_memory_calls: None,
    };

    pub fn accepted(self) -> AppResult<Self> {
        Self::try_from_fn(|limit| self.get(limit).map(|own| limit.accept(own)).transpose())
    }

    /// What applies to a company: its own limit, or the default.
    pub fn over(self, default: WorkLimits) -> WorkLimits {
        WorkLimits::from_fn(|limit| self.get(limit).unwrap_or(*default.get(limit)))
    }
}

/// The limits that apply to companies now.
#[async_trait]
pub trait WorkLimitReader: Send + Sync {
    /// One entry per company asked about.
    async fn work_limits(&self, companies: &[Uuid]) -> AppResult<HashMap<Uuid, WorkLimits>>;
}

/// The same limits for every company.
#[async_trait]
impl WorkLimitReader for WorkLimits {
    async fn work_limits(&self, companies: &[Uuid]) -> AppResult<HashMap<Uuid, WorkLimits>> {
        Ok(companies.iter().map(|company| (*company, *self)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_limits_follow_the_default_until_a_company_has_its_own() {
        let own = OwnWorkLimits {
            trigger_runs: Some(5),
            ..OwnWorkLimits::NONE
        };
        let applied = own.over(WorkLimits::default());
        assert_eq!(applied.trigger_runs, 5);
        assert_eq!(applied.queued_runs, WorkLimits::default().queued_runs);
    }

    #[test]
    fn work_limits_are_read_back_under_the_keys_a_form_is_rendered_with() {
        let form: serde_json::Map<String, serde_json::Value> = WorkLimit::ALL
            .iter()
            .map(|limit| (limit.key().to_owned(), limit.key().into()))
            .collect();
        let read: WorkLimits<String> = serde_json::from_value(form.into()).unwrap();
        for limit in WorkLimit::ALL {
            assert_eq!(read.get(limit), limit.key());
        }
    }

    #[test]
    fn work_limits_are_bounded_and_the_defaults_are_within_them() {
        assert!(WorkLimits::default().accepted().is_ok());
        for limit in WorkLimit::ALL {
            assert!(limit.accept(0).is_err());
            assert!(limit.accept(limit.max()).is_ok());
            assert!(limit.accept(limit.max() + 1).is_err());
        }
        // A company at the most it may have still leaves one inbound slot for another.
        assert!(usize::from(WorkLimit::InboundEvents.max()) < WORKER_CONCURRENCY);
    }
}
