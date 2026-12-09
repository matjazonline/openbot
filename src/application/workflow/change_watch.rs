//! Application ports, lease fencing types, and backoff helpers for diff-gated Change-Watchers
//! (plan/.archive/07-external-event-triggers 03A–03B, `ET-P03-D3`..`ET-P03-D4`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::application::app_error::AppResult;
use crate::application::transport::WorkerId;
use crate::application::workflow::WorkflowActor;
use crate::application::workflow::change_diff::{SeenItemRecord, SeenItemUpsert};
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::workflow::change_watch::{ResolvedWatchQuery, WatchPollOutcome};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId, CompanyId, RunId,
    TriggerConnectionSlug, TriggerOperationName, TriggerSlug, WorkflowBindingId,
};

/// Default watcher lease duration (60s, renewed every 20s during slow upstream calls).
pub const CHANGE_WATCH_LEASE: Duration = Duration::from_secs(60);
/// Lease heartbeat renewal cadence during upstream fetch.
pub const CHANGE_WATCH_HEARTBEAT: Duration = Duration::from_secs(20);
/// Watchers claimed per worker tick. One: a worker holds a lease only on the watcher it is
/// fetching, and that lease is heartbeated, so a slow watcher can never let another watcher's
/// lease expire behind it (finding 03 #11).
pub const CHANGE_WATCH_BATCH: i64 = 1;
/// Expired leases the reaper settles per worker tick.
pub const CHANGE_WATCH_REAP_BATCH: i64 = 64;
/// Bounded prune batch size for expired poll records.
pub const CHANGE_WATCH_PRUNE_BATCH: i64 = 64;
/// Base exponential backoff duration on transient / 5xx / 429 failures (30s).
pub const CHANGE_WATCH_BACKOFF_BASE_SECONDS: u64 = 30;
/// Maximum exponential backoff ceiling (1 hour).
pub const CHANGE_WATCH_BACKOFF_CAP_SECONDS: u64 = 3_600;
/// Maximum `workflow_change_watch_polls.error_detail` / `workflow_change_watchers.last_error` length.
pub const MAX_WATCHER_ERROR_DETAIL_BYTES: usize = 512;

/// Active lease on one `workflow_change_watchers` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeWatcherLease {
    pub watcher_id: ChangeWatcherId,
    pub owner_worker_id: WorkerId,
    pub lease_generation: Uuid,
    pub expires_at: DateTime<Utc>,
}

/// Atomic state commit payload executed inside `PostgresPersistence::admit::settle_claim` for a
/// single-run (`Batched` / `WholeSnapshotHash` / `Heartbeat`) poll, or directly via
/// `ChangeWatchQueue::commit_no_change_or_seed` for zero-run (`BaselineSeeded` / `NoChange`) polls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchedWatchPollCommit {
    pub poll_id: Uuid,
    pub outcome: WatchPollOutcome,
    pub items_fetched: i32,
    pub added_count: i32,
    pub updated_count: i32,
    pub removed_count: i32,
    pub snapshot_digest: Option<[u8; 32]>,
    pub next_cursor: Option<String>,
    /// The time the poll's fetch started. A batched commit is applied only when the poll was
    /// recorded (admitted, no change or seeded), so it always advances the source watermark that
    /// `{{last_checked_iso}}` reads (finding 03 #5).
    pub source_watermark: DateTime<Utc>,
    pub upsert_items: Vec<SeenItemUpsert>,
    pub remove_keys: Vec<String>,
    pub mark_baseline_seeded: bool,
    pub next_check_after_secs: i64,
}

/// Summary commit issued after a `PerItem` poll loop completes to persist the poll telemetry row,
/// touch unchanged items, optionally advance cursor, prune LRU/TTL, advance `next_check_at`, and
/// release the watcher lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchPollSummaryCommit {
    pub poll_id: Uuid,
    pub outcome: WatchPollOutcome,
    pub items_fetched: i32,
    pub added_count: i32,
    pub updated_count: i32,
    pub removed_count: i32,
    pub runs_admitted: i32,
    pub first_admitted_run_id: Option<RunId>,
    pub refusal_code: Option<&'static str>,
    pub touch_items: Vec<SeenItemUpsert>,
    pub remove_skipped_keys: Vec<String>,
    pub next_cursor: Option<String>,
    /// The fetch start time, set exactly when every change of the poll was recorded (the rule
    /// that advances the cursor); otherwise the watermark holds (finding 03 #5).
    pub source_watermark: Option<DateTime<Utc>>,
    pub mark_baseline_seeded: bool,
    pub next_check_after_secs: i64,
}

/// Atomic settlement carried inside `ChangeWatcherFence` into `PostgresPersistence::admit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeWatcherSettlement {
    BatchedCommit(Box<BatchedWatchPollCommit>),
    PerItemDelta {
        upsert_item: Option<SeenItemUpsert>,
        remove_key: Option<String>,
    },
}

/// Lease fence binding a `workflow_change_watchers` claim and its atomic state delta into
/// `PostgresPersistence::admit` (`ET-P03-D4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeWatcherFence {
    pub watcher_id: Uuid,
    pub owner_worker_id: Uuid,
    pub lease_generation: Uuid,
    pub settlement: ChangeWatcherSettlement,
}

/// Claimed due change-watcher loaded by `ChangeWatchQueue::claim_due`.
#[derive(Debug, Clone)]
pub struct ClaimedChangeWatcher {
    pub watcher_id: ChangeWatcherId,
    pub company_id: CompanyId,
    pub channel_id: Option<Uuid>,
    pub workflow_binding_id: WorkflowBindingId,
    pub slug: TriggerSlug,
    pub source_kind: ChangeWatchSourceKind,
    pub connection_slug: TriggerConnectionSlug,
    pub operation_name: TriggerOperationName,
    pub query_template_json: Value,
    pub timezone: ScheduleTimezone,
    pub check_interval_seconds: i32,
    pub diff_mode: ChangeWatchDiffModeKind,
    pub diff_config: Value,
    pub seed_without_firing: bool,
    pub emit_on_no_change: bool,
    pub baseline_seeded_at: Option<DateTime<Utc>>,
    pub last_snapshot_digest: Option<[u8; 32]>,
    pub cursor_value: Option<String>,
    pub max_runs_per_poll: i32,
    pub retention_days: i32,
    pub max_seen_items: i32,
    pub last_checked_at: Option<DateTime<Utc>>,
    /// Fetch start of the last poll whose changes were all recorded (finding 03 #5).
    pub source_watermark_at: Option<DateTime<Utc>>,
    pub consecutive_failures: i32,
    pub consecutive_auth_failures: i32,
    pub lease: ChangeWatcherLease,
}

/// Inputs passed to [`ChangeWatchSourceFetcher::fetch`].
#[derive(Debug, Clone)]
pub struct ChangeWatchFetchRequest {
    pub company_id: CompanyId,
    pub watcher_id: ChangeWatcherId,
    pub channel_id: Option<Uuid>,
    pub run_as: WorkflowActor,
    pub source_kind: ChangeWatchSourceKind,
    pub connection_slug: TriggerConnectionSlug,
    pub operation_name: TriggerOperationName,
    pub resolved_query: ResolvedWatchQuery,
    pub lease: ChangeWatcherLease,
}

/// Typed upstream fetch failure classes driving backoff and auth auto-pause circuit breaking.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChangeWatchFetchError {
    /// Upstream 401/403, revoked/expired integration token, or OAuth reconnect required.
    #[error("authentication expired: {0}")]
    AuthExpired(String),
    /// Upstream 429 Too Many Requests with optional parsed `Retry-After`.
    #[error("rate limited: {detail}")]
    RateLimited {
        retry_after: Option<Duration>,
        detail: String,
    },
    /// Upstream 5xx, network timeout, or transient infrastructure failure.
    #[error("transient upstream failure: {0}")]
    Transient(String),
    /// Missing/disabled/revoked connection, write/approval-required operation, or other 4xx.
    #[error("permanent configuration error: {0}")]
    PermanentConfig(String),
    /// Lease expired or worker shutting down while fetch was in flight.
    #[error("watcher fetch cancelled")]
    Cancelled,
}

/// Failure commit payload persisted on failed watcher polls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchPollFailureCommit {
    pub outcome: WatchPollOutcome,
    pub error_detail: String,
    pub auth_failure: bool,
    pub auto_pause: bool,
    pub backoff_secs: i64,
}

/// Read-only upstream fetch seam invoked by [`super::change_watch_worker::ChangeWatchWorker`].
#[async_trait]
pub trait ChangeWatchSourceFetcher: Send + Sync {
    async fn fetch(
        &self,
        request: &ChangeWatchFetchRequest,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError>;
}

#[async_trait]
impl<T: ChangeWatchSourceFetcher + ?Sized> ChangeWatchSourceFetcher for Arc<T> {
    async fn fetch(
        &self,
        request: &ChangeWatchFetchRequest,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        (**self).fetch(request, cancel).await
    }
}

/// Persistence queue port for leased change-watcher claiming, heartbeat renewal, seen-item memory,
/// fenced commits, and retention pruning.
#[async_trait]
pub trait ChangeWatchQueue: Send + Sync {
    /// Reap expired watcher leases (entering `error_backoff` + `transient_error` poll telemetry)
    /// and recover due `error_backoff` watchers whose `backoff_until <= clock_timestamp()`.
    async fn reap_expired_leases_and_recover_backoff(&self, batch_limit: i64) -> AppResult<u64>;

    /// Fair per-company round-robin claim of due `active` watchers (`FOR UPDATE SKIP LOCKED`).
    async fn claim_due(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedChangeWatcher>>;

    /// Fenced lease heartbeat renewal during slow upstream fetches.
    async fn renew_lease(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        lease_duration: Duration,
    ) -> AppResult<bool>;

    /// Load persisted seen items ONLY for the given `<= 500` fetched keys (`track_removals = false`).
    async fn load_seen_items_for_keys(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        keys: &[String],
    ) -> AppResult<HashMap<String, SeenItemRecord>>;

    /// Load all persisted seen items up to `limit` (`track_removals = true`); returns error if count
    /// exceeds `limit`.
    async fn load_all_seen_items_bounded(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        limit: usize,
    ) -> AppResult<HashMap<String, SeenItemRecord>>;

    /// Digest-guarded skip mutation: marks `(watcher_id, item_key)` as `'skipped'` ONLY if its
    /// stored `content_digest` still matches `content_digest` (or inserts it if absent).
    async fn mark_item_skipped(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        item_key: &str,
        content_digest: [u8; 32],
    ) -> AppResult<bool>;

    /// Fenced atomic commit for `BaselineSeeded` or `NoChange` polls (0 runs admitted).
    async fn commit_no_change_or_seed(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        commit: BatchedWatchPollCommit,
    ) -> AppResult<bool>;

    /// Fenced atomic summary commit after a `PerItem` poll loop finishes.
    async fn commit_poll_summary(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        summary: WatchPollSummaryCommit,
    ) -> AppResult<bool>;

    /// Fenced atomic refusal commit (records `last_refusal_code`, `workflow_change_watch_polls`,
    /// advances `next_check_at`, and releases the lease).
    async fn commit_poll_refusal(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        refusal_code: &'static str,
        next_check_after_secs: i64,
    ) -> AppResult<bool>;

    /// Fenced atomic failure/backoff/auto-pause commit.
    async fn commit_poll_failure(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        failure: WatchPollFailureCommit,
    ) -> AppResult<bool>;

    /// Bounded idle pruning of expired `workflow_change_watch_polls` rows.
    async fn prune_expired_polls(&self, batch_limit: i64) -> AppResult<u64>;
}

#[async_trait]
impl<T: ChangeWatchQueue + ?Sized> ChangeWatchQueue for Arc<T> {
    async fn reap_expired_leases_and_recover_backoff(&self, batch_limit: i64) -> AppResult<u64> {
        (**self)
            .reap_expired_leases_and_recover_backoff(batch_limit)
            .await
    }

    async fn claim_due(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedChangeWatcher>> {
        (**self)
            .claim_due(worker_id, lease_duration, batch_limit)
            .await
    }

    async fn renew_lease(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        lease_duration: Duration,
    ) -> AppResult<bool> {
        (**self)
            .renew_lease(company_id, lease, lease_duration)
            .await
    }

    async fn load_seen_items_for_keys(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        keys: &[String],
    ) -> AppResult<HashMap<String, SeenItemRecord>> {
        (**self)
            .load_seen_items_for_keys(company_id, watcher_id, keys)
            .await
    }

    async fn load_all_seen_items_bounded(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        limit: usize,
    ) -> AppResult<HashMap<String, SeenItemRecord>> {
        (**self)
            .load_all_seen_items_bounded(company_id, watcher_id, limit)
            .await
    }

    async fn mark_item_skipped(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        item_key: &str,
        content_digest: [u8; 32],
    ) -> AppResult<bool> {
        (**self)
            .mark_item_skipped(company_id, watcher_id, item_key, content_digest)
            .await
    }

    async fn commit_no_change_or_seed(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        commit: BatchedWatchPollCommit,
    ) -> AppResult<bool> {
        (**self)
            .commit_no_change_or_seed(company_id, lease, commit)
            .await
    }

    async fn commit_poll_summary(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        summary: WatchPollSummaryCommit,
    ) -> AppResult<bool> {
        (**self)
            .commit_poll_summary(company_id, lease, summary)
            .await
    }

    async fn commit_poll_refusal(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        refusal_code: &'static str,
        next_check_after_secs: i64,
    ) -> AppResult<bool> {
        (**self)
            .commit_poll_refusal(
                company_id,
                lease,
                poll_id,
                refusal_code,
                next_check_after_secs,
            )
            .await
    }

    async fn commit_poll_failure(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        failure: WatchPollFailureCommit,
    ) -> AppResult<bool> {
        (**self)
            .commit_poll_failure(company_id, lease, poll_id, failure)
            .await
    }

    async fn prune_expired_polls(&self, batch_limit: i64) -> AppResult<u64> {
        (**self).prune_expired_polls(batch_limit).await
    }
}

/// Deterministic backoff after a failed poll: the longest of the capped exponential backoff
/// (`30s * 2^(failures-1)`, at most 3600s), the upstream's `Retry-After` (clamped to `[1, 3600]`
/// seconds) and the watcher's own check interval.
pub fn watcher_backoff_seconds(
    next_failure_count: i32,
    retry_after: Option<Duration>,
    check_interval_seconds: i32,
) -> i64 {
    let shift = u32::try_from(next_failure_count.saturating_sub(1))
        .unwrap_or(0)
        .min(10);
    let exp_secs = CHANGE_WATCH_BACKOFF_BASE_SECONDS
        .saturating_mul(1u64 << shift)
        .min(CHANGE_WATCH_BACKOFF_CAP_SECONDS);
    let retry_after_secs = retry_after.map_or(0, |d| {
        d.as_secs().clamp(1, CHANGE_WATCH_BACKOFF_CAP_SECONDS)
    });
    // Finding 03 #12: a failing source is never polled faster than its own cadence.
    let interval = u64::try_from(check_interval_seconds).unwrap_or(0);
    i64::try_from(exp_secs.max(retry_after_secs).max(interval)).unwrap_or(i64::MAX)
}

/// Sanitize and truncate an error detail to valid UTF-8 within [`MAX_WATCHER_ERROR_DETAIL_BYTES`].
pub fn truncate_watcher_error(detail: &str) -> String {
    let sanitized: String = detail
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if sanitized.len() <= MAX_WATCHER_ERROR_DETAIL_BYTES {
        return sanitized;
    }
    let mut end = MAX_WATCHER_ERROR_DETAIL_BYTES;
    while end > 0 && !sanitized.is_char_boundary(end) {
        end -= 1;
    }
    sanitized[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_watcher_is_never_polled_faster_than_its_interval() {
        // Finding 03 #12: the first backoff (30 s) is raised to a 600 s interval.
        assert_eq!(watcher_backoff_seconds(1, None, 600), 600);
        // The exponential term wins once it is longer.
        assert_eq!(watcher_backoff_seconds(6, None, 600), 960);
        assert_eq!(watcher_backoff_seconds(20, None, 600), 3_600);
        // A longer upstream hint wins too, capped at an hour.
        assert_eq!(
            watcher_backoff_seconds(1, Some(Duration::from_secs(1_200)), 600),
            1_200
        );
        assert_eq!(
            watcher_backoff_seconds(1, Some(Duration::from_secs(90_000)), 60),
            3_600
        );
    }
}
