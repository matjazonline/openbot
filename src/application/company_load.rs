//! What each company is running, for a deployment operator. Split by cost: [`CompanyLoad`] is
//! read for a page of companies at a time, [`CompanyActivity`] only for the one being looked at.

use crate::app_error::AppResult;
use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Counting stops here; a larger count shows as "1000+".
pub const COUNT_CAP: i64 = 1000;
/// How many open runs a company's page lists.
pub const MAX_OPEN_RUNS: i64 = 50;

/// A count that stopped just past [`COUNT_CAP`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CappedCount(pub i64);

impl std::fmt::Display for CappedCount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 > COUNT_CAP {
            write!(f, "{COUNT_CAP}+")
        } else {
            write!(f, "{}", self.0)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyLoad {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    /// The limit an operator gave this company; `None` follows the default.
    pub own_limit: Option<u16>,
    /// Jobs running now, as the limits count them.
    pub running_jobs: i64,
    /// Jobs that are due and not yet started.
    pub ready_jobs: i64,
    /// Queued or running runs.
    pub active_runs: CappedCount,
    /// Runs waiting on a person, a timer, an event or another run. They use no job slot.
    pub waiting_runs: CappedCount,
    /// Top-level runs that failed in the last 24 hours.
    pub failed_runs: CappedCount,
}

#[derive(Debug, Clone)]
pub struct CompanyLoadQuery {
    /// Part of a company's name or slug.
    pub search: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

/// The workflow worker slots of the machines that reported in the last minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerSlots {
    pub machines: i64,
    pub slots: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeploymentLoad {
    pub running_jobs: i64,
    /// `None` when no machine has reported recently.
    pub workers: Option<WorkerSlots>,
}

/// The last 24 hours of one company, and what it holds now against its run limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompanyActivity {
    pub succeeded_runs: i64,
    pub failed_runs: i64,
    pub cancelled_runs: i64,
    pub model_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Active runs started by webhooks and watchers, as their limit counts them.
    pub trigger_runs: i64,
    /// Top-level runs no worker has started, as their limit counts them.
    pub waiting_to_start: i64,
}

/// One unfinished run: where it is, never what it was asked or said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRun {
    pub id: Uuid,
    pub workflow: String,
    pub place: RunPlace,
    pub step: Option<String>,
    pub status: OpenRunStatus,
    pub created_at: DateTime<Utc>,
    pub deadline: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPlace {
    Desk(String),
    Direct,
    CompanyWide,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenRunStatus {
    /// A worker is executing its current step.
    Running,
    /// Its next step has not been started.
    Queued,
    /// Parked, with the stored reason.
    Waiting(Option<String>),
}

#[async_trait::async_trait]
pub trait CompanyLoadReader: Send + Sync {
    async fn deployment_load(&self) -> AppResult<DeploymentLoad>;
    /// Busiest companies first.
    async fn company_loads(&self, query: CompanyLoadQuery) -> AppResult<Vec<CompanyLoad>>;
    async fn company_load(&self, company: Uuid) -> AppResult<Option<CompanyLoad>>;
    async fn company_activity(&self, company: Uuid) -> AppResult<CompanyActivity>;
    /// The company's open runs, parked ones last and the oldest first, at most
    /// [`MAX_OPEN_RUNS`].
    async fn open_runs(&self, company: Uuid) -> AppResult<Vec<OpenRun>>;
}
