//! Leased zero-LLM background worker for diff-gated Change-Watchers
//! (plan/.archive/07-external-event-triggers 03B, `ET-P03-D4`).
//!
//! Claims due watchers under `FOR UPDATE SKIP LOCKED` lease fencing, verifies sandbox policy and
//! binding/`run_as` authority BEFORE any outbound HTTP/MCP call, heartbeats the lease during slow
//! fetches with lease-bound cancellation, runs deterministic `DiffEngine`, and commits state
//! atomically inside `TriggerAdmissionService` / `PostgresPersistence::admit`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::application::app_error::AppResult;
use crate::application::transport::WorkerId;
use crate::application::workflow::change_diff::{
    ItemCollectionDiffOutcome, SeenItemUpsert, SnapshotDiffOutcome, build_batched_collection_input,
    build_per_item_input, build_snapshot_workflow_input, diff_item_collection, diff_whole_snapshot,
    extract_collection_items, extract_cursor,
};
use crate::application::workflow::change_watch::{
    BatchedWatchPollCommit, CHANGE_WATCH_BATCH, CHANGE_WATCH_HEARTBEAT, CHANGE_WATCH_LEASE,
    CHANGE_WATCH_PRUNE_BATCH, CHANGE_WATCH_REAP_BATCH, ChangeWatchFetchError,
    ChangeWatchFetchRequest, ChangeWatchQueue, ChangeWatchSourceFetcher, ChangeWatcherFence,
    ChangeWatcherSettlement, ClaimedChangeWatcher, WatchPollFailureCommit, WatchPollSummaryCommit,
    truncate_watcher_error, watcher_backoff_seconds,
};
use crate::application::workflow::message_admission::WorkflowAdmitter;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest,
    ExternalTriggerAdmissionStore, ExternalTriggerPreflight, LiveCompanyExecutionPolicy,
    TriggerAdmissionService,
};
use crate::application::workflow::{DeliveryPolicy, IdempotencyKey};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::monitoring::MonitoringService;
use crate::domain::workflow::change_watch::{
    ChangeEmitMode, MAX_CONSECUTIVE_AUTH_FAILURES, MAX_TRACKED_REMOVAL_ITEMS, WatchDiffConfig,
    WatchPollOutcome, WatchSeenItemStatus, WatchTemplateContext, parse_watch_diff_config,
    resolve_watch_query, watcher_jitter_seconds,
};
use crate::domain::workflow::{TriggerRefusalReason, WorkflowTriggerKind};

const PRUNE_INTERVAL: Duration = Duration::from_secs(300);

/// Result of one bounded `ChangeWatchWorker::run_once` tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeWatchTick {
    Idle,
    Drained,
    /// Returned ONLY when a full batch was claimed AND at least one watcher made durable progress.
    MoreWaiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatcherOutcome {
    Progressed,
    DeferredOrLost,
}

/// Supervised worker polling due `workflow_change_watchers` at $0 LLM cost.
pub struct ChangeWatchWorker<Q, F, A, S, P = LiveCompanyExecutionPolicy> {
    pub queue: Arc<Q>,
    pub fetcher: Arc<F>,
    pub admission: TriggerAdmissionService<A, S, P>,
    pub store: S,
    pub policy: P,
    pub worker_id: WorkerId,
    pub poll: Duration,
    pub lease_duration: Duration,
    pub heartbeat_interval: Duration,
    pub batch_limit: i64,
    pub monitoring: Option<Arc<dyn MonitoringService>>,
}

impl<Q, F, A, S> ChangeWatchWorker<Q, F, A, S, LiveCompanyExecutionPolicy>
where
    Q: ChangeWatchQueue + 'static,
    F: ChangeWatchSourceFetcher,
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore + Clone,
{
    pub fn new(
        queue: Arc<Q>,
        fetcher: Arc<F>,
        admitter: A,
        store: S,
        worker_id: WorkerId,
        poll: Duration,
    ) -> Self {
        let admission = TriggerAdmissionService::new(admitter, store.clone());
        Self {
            queue,
            fetcher,
            admission,
            store,
            policy: LiveCompanyExecutionPolicy,
            worker_id,
            poll,
            lease_duration: CHANGE_WATCH_LEASE,
            heartbeat_interval: CHANGE_WATCH_HEARTBEAT,
            batch_limit: CHANGE_WATCH_BATCH,
            monitoring: None,
        }
    }
}

impl<Q, F, A, S, P> ChangeWatchWorker<Q, F, A, S, P>
where
    Q: ChangeWatchQueue + 'static,
    F: ChangeWatchSourceFetcher,
    A: WorkflowAdmitter,
    S: ExternalTriggerAdmissionStore + Clone,
    P: CompanyExecutionPolicy + Clone,
{
    pub fn with_policy<P2: CompanyExecutionPolicy + Clone>(
        self,
        policy: P2,
    ) -> ChangeWatchWorker<Q, F, A, S, P2> {
        let admission = self.admission.with_policy(policy.clone());
        ChangeWatchWorker {
            queue: self.queue,
            fetcher: self.fetcher,
            admission,
            store: self.store,
            policy,
            worker_id: self.worker_id,
            poll: self.poll,
            lease_duration: self.lease_duration,
            heartbeat_interval: self.heartbeat_interval,
            batch_limit: self.batch_limit,
            monitoring: self.monitoring,
        }
    }

    pub fn with_admitted(mut self, admitted: Arc<tokio::sync::Notify>) -> Self {
        self.admission = self.admission.with_admitted(admitted);
        self
    }

    pub fn with_monitoring(mut self, monitoring: Arc<dyn MonitoringService>) -> Self {
        self.admission = self.admission.with_monitoring(monitoring.clone());
        self.monitoring = Some(monitoring);
        self
    }

    pub fn with_batch_limit(mut self, batch_limit: i64) -> Self {
        self.batch_limit = batch_limit.max(1);
        self
    }

    pub fn with_lease_duration(mut self, lease_duration: Duration) -> Self {
        self.lease_duration = lease_duration;
        self
    }

    pub fn with_heartbeat_interval(mut self, heartbeat_interval: Duration) -> Self {
        self.heartbeat_interval = heartbeat_interval.max(Duration::from_millis(50));
        self
    }

    /// Run continuously until `shutdown` is cancelled.
    pub async fn run(&self, shutdown: &CancellationToken) {
        let mut last_prune = Instant::now()
            .checked_sub(PRUNE_INTERVAL)
            .unwrap_or_else(Instant::now);
        loop {
            let tick = tokio::select! { biased;
                _ = shutdown.cancelled() => return,
                tick = self.run_once(shutdown) => tick,
            };
            match tick {
                Ok(ChangeWatchTick::MoreWaiting) => continue,
                Ok(ChangeWatchTick::Idle) => {
                    if last_prune.elapsed() >= PRUNE_INTERVAL {
                        if let Err(error) = self
                            .queue
                            .prune_expired_polls(CHANGE_WATCH_PRUNE_BATCH)
                            .await
                        {
                            tracing::warn!(error = %error, "Change-watcher poll retention prune failed");
                        }
                        last_prune = Instant::now();
                    }
                }
                Ok(ChangeWatchTick::Drained) => {}
                Err(error) => {
                    tracing::warn!(error = %error, "Change-watcher worker tick failed");
                }
            }
            tokio::select! { biased;
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(self.poll) => {},
            }
        }
    }

    /// Reap expired leases / recover due backoffs, claim up to `batch_limit` due watchers,
    /// and process each watcher under its lease.
    pub async fn run_once(&self, shutdown: &CancellationToken) -> AppResult<ChangeWatchTick> {
        let _ = self
            .queue
            .reap_expired_leases_and_recover_backoff(CHANGE_WATCH_REAP_BATCH)
            .await?;

        let claimed = self
            .queue
            .claim_due(self.worker_id, self.lease_duration, self.batch_limit)
            .await?;
        if claimed.is_empty() {
            return Ok(ChangeWatchTick::Idle);
        }

        let full_batch = claimed.len() >= usize::try_from(self.batch_limit).unwrap_or(usize::MAX);
        let mut progressed: usize = 0;

        for watcher in claimed {
            if shutdown.is_cancelled() {
                break;
            }
            match self.process_watcher(watcher, shutdown).await {
                Ok(WatcherOutcome::Progressed) => progressed += 1,
                Ok(WatcherOutcome::DeferredOrLost) => {}
                Err(error) => {
                    tracing::warn!(
                        error = %error,
                        "Change-watcher poll processing failed unexpectedly; lease will reap to backoff"
                    );
                }
            }
        }

        if full_batch && progressed > 0 {
            Ok(ChangeWatchTick::MoreWaiting)
        } else {
            Ok(ChangeWatchTick::Drained)
        }
    }

    async fn process_watcher(
        &self,
        watcher: ClaimedChangeWatcher,
        shutdown: &CancellationToken,
    ) -> AppResult<WatcherOutcome> {
        let now = Utc::now();
        let poll_id = Uuid::new_v4();
        let jitter = watcher_jitter_seconds(
            watcher.company_id.as_uuid(),
            watcher.watcher_id.as_uuid(),
            poll_id,
            watcher.check_interval_seconds,
        );
        let next_check_after_secs = i64::from(watcher.check_interval_seconds) + jitter;

        // 1. Pre-fetch Sandbox wall (zero outbound HTTP/MCP calls for sandbox companies).
        if !self
            .policy
            .allows_external_triggers(watcher.company_id)
            .await?
        {
            let committed = self
                .queue
                .commit_poll_refusal(
                    watcher.company_id,
                    watcher.lease,
                    poll_id,
                    TriggerRefusalReason::SandboxBlocked.code(),
                    next_check_after_secs,
                )
                .await?;
            return Ok(if committed {
                WatcherOutcome::Progressed
            } else {
                WatcherOutcome::DeferredOrLost
            });
        }

        // 2. Pre-fetch binding / unit / `run_as` authorization (zero outbound calls if paused/archived/inactive).
        let run_as = match self
            .store
            .inspect_external_trigger(
                watcher.company_id,
                WorkflowTriggerKind::ChangeWatch,
                watcher.watcher_id.as_uuid(),
            )
            .await?
        {
            ExternalTriggerPreflight::Ready(ctx) => ctx.run_as,
            other => {
                let reason = preflight_reason(other);
                let committed = self
                    .queue
                    .commit_poll_refusal(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        reason.code(),
                        next_check_after_secs,
                    )
                    .await?;
                return Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                });
            }
        };

        // 3. Validate diff_config and resolve deterministic rolling date/cursor query templates.
        let diff_config = match parse_watch_diff_config(
            watcher.diff_mode,
            &watcher.diff_config,
            &watcher.query_template_json,
        ) {
            Ok(cfg) => cfg,
            Err(error) => {
                return self
                    .commit_config_error(&watcher, poll_id, &error.to_string())
                    .await;
            }
        };

        let resolved_query = match resolve_watch_query(
            &watcher.query_template_json,
            &WatchTemplateContext {
                now_utc: now,
                timezone: watcher.timezone,
                source_watermark: watcher.source_watermark_at,
                cursor: watcher.cursor_value.as_deref(),
            },
        ) {
            Ok(query) => query,
            Err(error) => {
                return self
                    .commit_config_error(&watcher, poll_id, &error.to_string())
                    .await;
            }
        };

        // 4. Lease-bound heartbeat task + read-only upstream fetch (F5: cancel + await JoinHandle).
        let fetch_cancel = shutdown.child_token();
        let heartbeat_stop = CancellationToken::new();
        let hb_queue = Arc::clone(&self.queue);
        let hb_company = watcher.company_id;
        let hb_lease = watcher.lease;
        let hb_duration = self.lease_duration;
        let hb_interval = self.heartbeat_interval;
        let hb_fetch_cancel = fetch_cancel.clone();
        let hb_stop = heartbeat_stop.clone();

        let heartbeat_handle = tokio::spawn(async move {
            loop {
                tokio::select! { biased;
                    _ = hb_stop.cancelled() => return,
                    _ = hb_fetch_cancel.cancelled() => return,
                    _ = tokio::time::sleep(hb_interval) => {
                        match hb_queue.renew_lease(hb_company, hb_lease, hb_duration).await {
                            Ok(true) => {}
                            Ok(false) | Err(_) => {
                                hb_fetch_cancel.cancel();
                                return;
                            }
                        }
                    }
                }
            }
        });

        let fetch_request = ChangeWatchFetchRequest {
            company_id: watcher.company_id,
            watcher_id: watcher.watcher_id,
            channel_id: watcher.channel_id,
            run_as,
            source_kind: watcher.source_kind,
            connection_slug: watcher.connection_slug.clone(),
            operation_name: watcher.operation_name.clone(),
            resolved_query,
            lease: watcher.lease,
        };
        let fetch_result = self.fetcher.fetch(&fetch_request, &fetch_cancel).await;

        heartbeat_stop.cancel();
        let _ = heartbeat_handle.await;

        let payload = match fetch_result {
            Ok(payload) => payload,
            Err(ChangeWatchFetchError::Cancelled) => return Ok(WatcherOutcome::DeferredOrLost),
            Err(ChangeWatchFetchError::AuthExpired(detail)) => {
                let next_auth = watcher.consecutive_auth_failures + 1;
                let auto_pause = next_auth >= MAX_CONSECUTIVE_AUTH_FAILURES;
                let backoff_secs = watcher_backoff_seconds(
                    watcher.consecutive_failures + 1,
                    None,
                    watcher.check_interval_seconds,
                );
                let outcome = if auto_pause {
                    WatchPollOutcome::AutoPaused
                } else {
                    WatchPollOutcome::AuthError
                };
                let committed = self
                    .queue
                    .commit_poll_failure(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        WatchPollFailureCommit {
                            outcome,
                            error_detail: truncate_watcher_error(&detail),
                            auth_failure: true,
                            auto_pause,
                            backoff_secs,
                        },
                    )
                    .await?;
                self.inc_counter(
                    "change_watch_polls_total",
                    1,
                    &[("outcome", outcome.as_str())],
                );
                return Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                });
            }
            Err(ChangeWatchFetchError::RateLimited {
                retry_after,
                detail,
            }) => {
                let backoff_secs = watcher_backoff_seconds(
                    watcher.consecutive_failures + 1,
                    retry_after,
                    watcher.check_interval_seconds,
                );
                let _ = self
                    .queue
                    .commit_poll_failure(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        WatchPollFailureCommit {
                            outcome: WatchPollOutcome::TransientError,
                            error_detail: truncate_watcher_error(&detail),
                            auth_failure: false,
                            auto_pause: false,
                            backoff_secs,
                        },
                    )
                    .await?;
                self.inc_counter(
                    "change_watch_polls_total",
                    1,
                    &[("outcome", "transient_error")],
                );
                return Ok(WatcherOutcome::DeferredOrLost);
            }
            Err(ChangeWatchFetchError::Transient(detail)) => {
                let backoff_secs = watcher_backoff_seconds(
                    watcher.consecutive_failures + 1,
                    None,
                    watcher.check_interval_seconds,
                );
                let _ = self
                    .queue
                    .commit_poll_failure(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        WatchPollFailureCommit {
                            outcome: WatchPollOutcome::TransientError,
                            error_detail: truncate_watcher_error(&detail),
                            auth_failure: false,
                            auto_pause: false,
                            backoff_secs,
                        },
                    )
                    .await?;
                self.inc_counter(
                    "change_watch_polls_total",
                    1,
                    &[("outcome", "transient_error")],
                );
                return Ok(WatcherOutcome::DeferredOrLost);
            }
            Err(ChangeWatchFetchError::PermanentConfig(detail)) => {
                return self.commit_config_error(&watcher, poll_id, &detail).await;
            }
        };

        // 5. Run deterministic DiffEngine & commit atomically.
        match diff_config {
            WatchDiffConfig::WholeSnapshotHash {
                ignore_paths,
                cursor_path,
            } => {
                self.handle_whole_snapshot(
                    &watcher,
                    poll_id,
                    now,
                    next_check_after_secs,
                    &payload,
                    &ignore_paths,
                    cursor_path.as_deref(),
                )
                .await
            }
            WatchDiffConfig::ItemCollection(cfg) => {
                self.handle_item_collection(
                    &watcher,
                    poll_id,
                    now,
                    next_check_after_secs,
                    &payload,
                    &cfg,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_whole_snapshot(
        &self,
        watcher: &ClaimedChangeWatcher,
        poll_id: Uuid,
        now: chrono::DateTime<Utc>,
        next_check_after_secs: i64,
        payload: &serde_json::Value,
        ignore_paths: &[crate::domain::workflow::change_watch::IgnorePath],
        cursor_path: Option<&str>,
    ) -> AppResult<WatcherOutcome> {
        let diff = match diff_whole_snapshot(
            payload,
            ignore_paths,
            cursor_path,
            watcher.last_snapshot_digest,
            watcher.baseline_seeded_at.is_some(),
            watcher.seed_without_firing,
            watcher.emit_on_no_change,
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                return self
                    .commit_config_error(watcher, poll_id, &error.to_string())
                    .await;
            }
        };

        match diff {
            SnapshotDiffOutcome::BaselineSeeded {
                digest,
                next_cursor,
            } => {
                let committed = self
                    .queue
                    .commit_no_change_or_seed(
                        watcher.company_id,
                        watcher.lease,
                        BatchedWatchPollCommit {
                            poll_id,
                            outcome: WatchPollOutcome::BaselineSeeded,
                            items_fetched: 1,
                            added_count: 0,
                            updated_count: 0,
                            removed_count: 0,
                            snapshot_digest: Some(digest),
                            next_cursor,
                            source_watermark: now,
                            upsert_items: Vec::new(),
                            remove_keys: Vec::new(),
                            mark_baseline_seeded: true,
                            next_check_after_secs,
                        },
                    )
                    .await?;
                self.inc_counter(
                    "change_watch_polls_total",
                    1,
                    &[("outcome", "baseline_seeded")],
                );
                Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                })
            }
            SnapshotDiffOutcome::NoChange {
                digest,
                next_cursor,
            } => {
                let committed = self
                    .queue
                    .commit_no_change_or_seed(
                        watcher.company_id,
                        watcher.lease,
                        BatchedWatchPollCommit {
                            poll_id,
                            outcome: WatchPollOutcome::NoChange,
                            items_fetched: 1,
                            added_count: 0,
                            updated_count: 0,
                            removed_count: 0,
                            snapshot_digest: Some(digest),
                            next_cursor,
                            source_watermark: now,
                            upsert_items: Vec::new(),
                            remove_keys: Vec::new(),
                            mark_baseline_seeded: false,
                            next_check_after_secs,
                        },
                    )
                    .await?;
                self.inc_counter("change_watch_polls_total", 1, &[("outcome", "no_change")]);
                Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                })
            }
            SnapshotDiffOutcome::Heartbeat {
                digest,
                next_cursor,
            } => {
                let input = build_snapshot_workflow_input(
                    watcher.slug.as_str(),
                    poll_id,
                    now,
                    digest,
                    false,
                    payload,
                );
                let commit = BatchedWatchPollCommit {
                    poll_id,
                    outcome: WatchPollOutcome::Heartbeat,
                    items_fetched: 1,
                    added_count: 0,
                    updated_count: 0,
                    removed_count: 0,
                    snapshot_digest: Some(digest),
                    next_cursor,
                    source_watermark: now,
                    upsert_items: Vec::new(),
                    remove_keys: Vec::new(),
                    mark_baseline_seeded: watcher.baseline_seeded_at.is_none(),
                    next_check_after_secs,
                };
                self.admit_batched(watcher, poll_id, input, commit).await
            }
            SnapshotDiffOutcome::Changed {
                digest,
                next_cursor,
                ..
            } => {
                let input = build_snapshot_workflow_input(
                    watcher.slug.as_str(),
                    poll_id,
                    now,
                    digest,
                    true,
                    payload,
                );
                let commit = BatchedWatchPollCommit {
                    poll_id,
                    outcome: WatchPollOutcome::Changed,
                    items_fetched: 1,
                    added_count: 1,
                    updated_count: 0,
                    removed_count: 0,
                    snapshot_digest: Some(digest),
                    next_cursor,
                    source_watermark: now,
                    upsert_items: Vec::new(),
                    remove_keys: Vec::new(),
                    mark_baseline_seeded: watcher.baseline_seeded_at.is_none(),
                    next_check_after_secs,
                };
                self.admit_batched(watcher, poll_id, input, commit).await
            }
        }
    }

    async fn handle_item_collection(
        &self,
        watcher: &ClaimedChangeWatcher,
        poll_id: Uuid,
        now: chrono::DateTime<Utc>,
        next_check_after_secs: i64,
        payload: &serde_json::Value,
        cfg: &crate::domain::workflow::change_watch::ItemCollectionConfig,
    ) -> AppResult<WatcherOutcome> {
        let items = match extract_collection_items(payload, cfg) {
            Ok(items) => items,
            Err(error) => {
                return self
                    .commit_config_error(watcher, poll_id, &error.to_string())
                    .await;
            }
        };
        let next_cursor = match extract_cursor(payload, cfg.cursor_path.as_deref()) {
            Ok(cursor) => cursor,
            Err(error) => {
                return self
                    .commit_config_error(watcher, poll_id, &error.to_string())
                    .await;
            }
        };

        let existing = if cfg.track_removals {
            match self
                .queue
                .load_all_seen_items_bounded(
                    watcher.company_id,
                    watcher.watcher_id,
                    MAX_TRACKED_REMOVAL_ITEMS,
                )
                .await
            {
                Ok(map) => map,
                Err(error) => {
                    return self
                        .commit_config_error(watcher, poll_id, &error.to_string())
                        .await;
                }
            }
        } else {
            let keys: Vec<String> = items.iter().map(|i| i.item_key.clone()).collect();
            self.queue
                .load_seen_items_for_keys(watcher.company_id, watcher.watcher_id, &keys)
                .await?
        };

        let diff = diff_item_collection(
            items,
            cfg,
            &existing,
            next_cursor,
            watcher.baseline_seeded_at.is_some(),
            watcher.seed_without_firing,
            watcher.emit_on_no_change,
        );

        match diff {
            ItemCollectionDiffOutcome::BaselineSeeded {
                items_fetched,
                upsert_items,
                next_cursor,
            } => {
                let committed = self
                    .queue
                    .commit_no_change_or_seed(
                        watcher.company_id,
                        watcher.lease,
                        BatchedWatchPollCommit {
                            poll_id,
                            outcome: WatchPollOutcome::BaselineSeeded,
                            items_fetched: i32::try_from(items_fetched).unwrap_or(i32::MAX),
                            added_count: 0,
                            updated_count: 0,
                            removed_count: 0,
                            snapshot_digest: None,
                            next_cursor,
                            source_watermark: now,
                            upsert_items,
                            remove_keys: Vec::new(),
                            mark_baseline_seeded: true,
                            next_check_after_secs,
                        },
                    )
                    .await?;
                self.inc_counter(
                    "change_watch_polls_total",
                    1,
                    &[("outcome", "baseline_seeded")],
                );
                Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                })
            }
            ItemCollectionDiffOutcome::NoChange {
                items_fetched,
                touch_items,
                remove_keys,
                next_cursor,
            } => {
                let committed = self
                    .queue
                    .commit_no_change_or_seed(
                        watcher.company_id,
                        watcher.lease,
                        BatchedWatchPollCommit {
                            poll_id,
                            outcome: WatchPollOutcome::NoChange,
                            items_fetched: i32::try_from(items_fetched).unwrap_or(i32::MAX),
                            added_count: 0,
                            updated_count: 0,
                            removed_count: 0,
                            snapshot_digest: None,
                            next_cursor,
                            source_watermark: now,
                            upsert_items: touch_items,
                            remove_keys,
                            mark_baseline_seeded: false,
                            next_check_after_secs,
                        },
                    )
                    .await?;
                self.inc_counter("change_watch_polls_total", 1, &[("outcome", "no_change")]);
                Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                })
            }
            ItemCollectionDiffOutcome::Heartbeat {
                items_fetched,
                touch_items,
                remove_keys,
                next_cursor,
            } => {
                let input = build_batched_collection_input(
                    watcher.slug.as_str(),
                    poll_id,
                    now,
                    &[],
                    &[],
                    &[],
                );
                let commit = BatchedWatchPollCommit {
                    poll_id,
                    outcome: WatchPollOutcome::Heartbeat,
                    items_fetched: i32::try_from(items_fetched).unwrap_or(i32::MAX),
                    added_count: 0,
                    updated_count: 0,
                    removed_count: 0,
                    snapshot_digest: None,
                    next_cursor,
                    source_watermark: now,
                    upsert_items: touch_items,
                    remove_keys,
                    mark_baseline_seeded: watcher.baseline_seeded_at.is_none(),
                    next_check_after_secs,
                };
                self.admit_batched(watcher, poll_id, input, commit).await
            }
            ItemCollectionDiffOutcome::Changed {
                items_fetched,
                added,
                updated,
                removed,
                touch_items,
                remove_keys,
                next_cursor,
            } => match cfg.emit_mode {
                ChangeEmitMode::Batched => {
                    let input = build_batched_collection_input(
                        watcher.slug.as_str(),
                        poll_id,
                        now,
                        &added,
                        &updated,
                        &removed,
                    );
                    let mut upsert_items = touch_items;
                    for item in &added {
                        upsert_items.push(SeenItemUpsert {
                            item_key: item.item_key.clone(),
                            content_digest: item.content_digest,
                            status: WatchSeenItemStatus::Reported,
                        });
                    }
                    for item in &updated {
                        upsert_items.push(SeenItemUpsert {
                            item_key: item.item_key.clone(),
                            content_digest: item.content_digest,
                            status: WatchSeenItemStatus::Reported,
                        });
                    }
                    let commit = BatchedWatchPollCommit {
                        poll_id,
                        outcome: WatchPollOutcome::Changed,
                        items_fetched: i32::try_from(items_fetched).unwrap_or(i32::MAX),
                        added_count: i32::try_from(added.len()).unwrap_or(i32::MAX),
                        updated_count: i32::try_from(updated.len()).unwrap_or(i32::MAX),
                        removed_count: i32::try_from(removed.len()).unwrap_or(i32::MAX),
                        snapshot_digest: None,
                        next_cursor,
                        source_watermark: now,
                        upsert_items,
                        remove_keys,
                        mark_baseline_seeded: watcher.baseline_seeded_at.is_none(),
                        next_check_after_secs,
                    };
                    self.admit_batched(watcher, poll_id, input, commit).await
                }
                ChangeEmitMode::PerItem => {
                    let removed_set: std::collections::HashSet<&str> =
                        removed.iter().map(String::as_str).collect();
                    let remove_skipped_keys: Vec<String> = remove_keys
                        .into_iter()
                        .filter(|k| !removed_set.contains(k.as_str()))
                        .collect();

                    enum PerItemAction<'a> {
                        Added(&'a crate::application::workflow::change_diff::DiffItemChange),
                        Updated(&'a crate::application::workflow::change_diff::DiffItemChange),
                        Removed(&'a str),
                    }
                    let mut actions =
                        Vec::with_capacity(added.len() + updated.len() + removed.len());
                    for item in &added {
                        actions.push(PerItemAction::Added(item));
                    }
                    for item in &updated {
                        actions.push(PerItemAction::Updated(item));
                    }
                    for key in &removed {
                        actions.push(PerItemAction::Removed(key.as_str()));
                    }

                    let cap = usize::try_from(watcher.max_runs_per_poll.max(1)).unwrap_or(10);
                    let overflow = actions.len() > cap;
                    let mut runs_admitted: i32 = 0;
                    let mut first_run_id = None;
                    let mut last_refusal_code: Option<&'static str> = None;
                    let mut had_transient = false;

                    for (run_idx, action) in actions.into_iter().take(cap).enumerate() {
                        let (input, delta) = match action {
                            PerItemAction::Added(item) => (
                                build_per_item_input(
                                    watcher.slug.as_str(),
                                    poll_id,
                                    now,
                                    "added",
                                    &item.item_key,
                                    Some(&item.payload),
                                ),
                                ChangeWatcherSettlement::PerItemDelta {
                                    upsert_item: Some(SeenItemUpsert {
                                        item_key: item.item_key.clone(),
                                        content_digest: item.content_digest,
                                        status: WatchSeenItemStatus::Reported,
                                    }),
                                    remove_key: None,
                                },
                            ),
                            PerItemAction::Updated(item) => (
                                build_per_item_input(
                                    watcher.slug.as_str(),
                                    poll_id,
                                    now,
                                    "updated",
                                    &item.item_key,
                                    Some(&item.payload),
                                ),
                                ChangeWatcherSettlement::PerItemDelta {
                                    upsert_item: Some(SeenItemUpsert {
                                        item_key: item.item_key.clone(),
                                        content_digest: item.content_digest,
                                        status: WatchSeenItemStatus::Reported,
                                    }),
                                    remove_key: None,
                                },
                            ),
                            PerItemAction::Removed(key) => (
                                build_per_item_input(
                                    watcher.slug.as_str(),
                                    poll_id,
                                    now,
                                    "removed",
                                    key,
                                    None,
                                ),
                                ChangeWatcherSettlement::PerItemDelta {
                                    upsert_item: None,
                                    remove_key: Some(key.to_owned()),
                                },
                            ),
                        };

                        // F1: distinct deterministic firing_id per run avoids SourceKey collisions!
                        let firing_id = derive_per_item_firing_id(poll_id, run_idx as u64);
                        let idempotency_key =
                            IdempotencyKey::parse(format!("cw:{}:{run_idx}", poll_id.simple()))
                                .expect("cw:<uuid>:<idx> is always a valid IdempotencyKey");
                        let fence = ChangeWatcherFence {
                            watcher_id: watcher.watcher_id.as_uuid(),
                            owner_worker_id: watcher.lease.owner_worker_id.as_uuid(),
                            lease_generation: watcher.lease.lease_generation,
                            settlement: delta,
                        };
                        let req = ExternalTriggerAdmissionRequest {
                            company_id: watcher.company_id,
                            trigger_kind: WorkflowTriggerKind::ChangeWatch,
                            trigger_row_id: watcher.watcher_id.as_uuid(),
                            firing_id,
                            idempotency_key,
                            correlation_id: CorrelationId::new(),
                            input,
                            delivery_policy: DeliveryPolicy::Deliver,
                            company_concurrency_limit: None,
                            delivery_lease: None,
                            watcher_lease: Some(Box::new(fence)),
                        };

                        match self.admission.admit_external(req).await {
                            Ok(ExternalAdmissionOutcome::Admitted(run_id)) => {
                                runs_admitted += 1;
                                if first_run_id.is_none() {
                                    first_run_id = Some(run_id);
                                }
                            }
                            Ok(ExternalAdmissionOutcome::RoleRefused(refusal)) => {
                                last_refusal_code = Some(refusal.kind.code());
                                break;
                            }
                            Ok(
                                ExternalAdmissionOutcome::Refused(reason)
                                | ExternalAdmissionOutcome::Deferred(reason),
                            ) => {
                                last_refusal_code = Some(reason.code());
                                break;
                            }
                            Ok(ExternalAdmissionOutcome::LeaseLost) => {
                                return Ok(WatcherOutcome::DeferredOrLost);
                            }
                            Ok(ExternalAdmissionOutcome::Transient) | Err(_) => {
                                had_transient = true;
                                break;
                            }
                        }
                    }

                    if runs_admitted == 0 && had_transient {
                        let backoff_secs = watcher_backoff_seconds(
                            watcher.consecutive_failures + 1,
                            None,
                            watcher.check_interval_seconds,
                        );
                        let _ = self
                            .queue
                            .commit_poll_failure(
                                watcher.company_id,
                                watcher.lease,
                                poll_id,
                                WatchPollFailureCommit {
                                    outcome: WatchPollOutcome::TransientError,
                                    error_detail: "Transient admission error during per-item poll"
                                        .into(),
                                    auth_failure: false,
                                    auto_pause: false,
                                    backoff_secs,
                                },
                            )
                            .await?;
                        return Ok(WatcherOutcome::DeferredOrLost);
                    }

                    let poll_outcome = if runs_admitted > 0 {
                        WatchPollOutcome::Changed
                    } else {
                        WatchPollOutcome::Refused
                    };
                    // The cursor and the source watermark advance only when every change of
                    // this poll was recorded (finding 03 #5).
                    let records_everything =
                        !overflow && last_refusal_code.is_none() && !had_transient;
                    let advance_cursor = if records_everything {
                        next_cursor
                    } else {
                        None
                    };
                    let committed = self
                        .queue
                        .commit_poll_summary(
                            watcher.company_id,
                            watcher.lease,
                            WatchPollSummaryCommit {
                                poll_id,
                                outcome: poll_outcome,
                                items_fetched: i32::try_from(items_fetched).unwrap_or(i32::MAX),
                                added_count: i32::try_from(added.len()).unwrap_or(i32::MAX),
                                updated_count: i32::try_from(updated.len()).unwrap_or(i32::MAX),
                                removed_count: i32::try_from(removed.len()).unwrap_or(i32::MAX),
                                runs_admitted,
                                first_admitted_run_id: first_run_id,
                                refusal_code: last_refusal_code,
                                touch_items,
                                remove_skipped_keys,
                                next_cursor: advance_cursor,
                                source_watermark: records_everything.then_some(now),
                                mark_baseline_seeded: runs_admitted > 0
                                    && watcher.baseline_seeded_at.is_none(),
                                next_check_after_secs,
                            },
                        )
                        .await?;
                    self.inc_counter(
                        "change_watch_polls_total",
                        1,
                        &[("outcome", poll_outcome.as_str())],
                    );
                    Ok(if committed {
                        WatcherOutcome::Progressed
                    } else {
                        WatcherOutcome::DeferredOrLost
                    })
                }
            },
        }
    }

    async fn admit_batched(
        &self,
        watcher: &ClaimedChangeWatcher,
        poll_id: Uuid,
        input: serde_json::Value,
        commit: BatchedWatchPollCommit,
    ) -> AppResult<WatcherOutcome> {
        let outcome_label = commit.outcome.as_str();
        let next_check_after_secs = commit.next_check_after_secs;
        let idempotency_key = IdempotencyKey::parse(format!("cw:{}:0", poll_id.simple()))
            .expect("cw:<uuid>:0 is always a valid IdempotencyKey");
        let fence = ChangeWatcherFence {
            watcher_id: watcher.watcher_id.as_uuid(),
            owner_worker_id: watcher.lease.owner_worker_id.as_uuid(),
            lease_generation: watcher.lease.lease_generation,
            settlement: ChangeWatcherSettlement::BatchedCommit(Box::new(commit)),
        };
        let req = ExternalTriggerAdmissionRequest {
            company_id: watcher.company_id,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher.watcher_id.as_uuid(),
            firing_id: poll_id,
            idempotency_key,
            correlation_id: CorrelationId::new(),
            input,
            delivery_policy: DeliveryPolicy::Deliver,
            company_concurrency_limit: None,
            delivery_lease: None,
            watcher_lease: Some(Box::new(fence)),
        };

        match self.admission.admit_external(req).await {
            Ok(ExternalAdmissionOutcome::Admitted(_)) => {
                // `PostgresPersistence::admit::settle_claim` atomically committed seen items,
                // snapshot digest, cursor, poll row, next_check_at, and released the lease!
                self.inc_counter("change_watch_polls_total", 1, &[("outcome", outcome_label)]);
                Ok(WatcherOutcome::Progressed)
            }
            Ok(ExternalAdmissionOutcome::RoleRefused(_)) => {
                // `admission_refusal_claims::settle_on` atomically committed refusal & released lease!
                self.inc_counter("change_watch_polls_total", 1, &[("outcome", "refused")]);
                Ok(WatcherOutcome::Progressed)
            }
            Ok(
                ExternalAdmissionOutcome::Refused(reason)
                | ExternalAdmissionOutcome::Deferred(reason),
            ) => {
                let committed = self
                    .queue
                    .commit_poll_refusal(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        reason.code(),
                        next_check_after_secs,
                    )
                    .await?;
                self.inc_counter("change_watch_polls_total", 1, &[("outcome", "refused")]);
                Ok(if committed {
                    WatcherOutcome::Progressed
                } else {
                    WatcherOutcome::DeferredOrLost
                })
            }
            Ok(ExternalAdmissionOutcome::LeaseLost) => Ok(WatcherOutcome::DeferredOrLost),
            Ok(ExternalAdmissionOutcome::Transient) => {
                let backoff_secs = watcher_backoff_seconds(
                    watcher.consecutive_failures + 1,
                    None,
                    watcher.check_interval_seconds,
                );
                let _ = self
                    .queue
                    .commit_poll_failure(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        WatchPollFailureCommit {
                            outcome: WatchPollOutcome::TransientError,
                            error_detail: "Transient workflow admission failure".into(),
                            auth_failure: false,
                            auto_pause: false,
                            backoff_secs,
                        },
                    )
                    .await?;
                Ok(WatcherOutcome::DeferredOrLost)
            }
            Err(error) => {
                let backoff_secs = watcher_backoff_seconds(
                    watcher.consecutive_failures + 1,
                    None,
                    watcher.check_interval_seconds,
                );
                let _ = self
                    .queue
                    .commit_poll_failure(
                        watcher.company_id,
                        watcher.lease,
                        poll_id,
                        WatchPollFailureCommit {
                            outcome: WatchPollOutcome::TransientError,
                            error_detail: truncate_watcher_error(&format!(
                                "Admission error: {error}"
                            )),
                            auth_failure: false,
                            auto_pause: false,
                            backoff_secs,
                        },
                    )
                    .await?;
                Ok(WatcherOutcome::DeferredOrLost)
            }
        }
    }

    async fn commit_config_error(
        &self,
        watcher: &ClaimedChangeWatcher,
        poll_id: Uuid,
        detail: &str,
    ) -> AppResult<WatcherOutcome> {
        let backoff_secs = watcher_backoff_seconds(
            watcher.consecutive_failures + 1,
            None,
            watcher.check_interval_seconds,
        );
        let committed = self
            .queue
            .commit_poll_failure(
                watcher.company_id,
                watcher.lease,
                poll_id,
                WatchPollFailureCommit {
                    outcome: WatchPollOutcome::ConfigError,
                    error_detail: truncate_watcher_error(detail),
                    auth_failure: false,
                    auto_pause: false,
                    backoff_secs,
                },
            )
            .await?;
        self.inc_counter(
            "change_watch_polls_total",
            1,
            &[("outcome", "config_error")],
        );
        Ok(if committed {
            WatcherOutcome::Progressed
        } else {
            WatcherOutcome::DeferredOrLost
        })
    }

    fn inc_counter(&self, name: &str, value: u64, labels: &[(&str, &str)]) {
        if let Some(monitoring) = &self.monitoring {
            monitoring.increment_counter(name, value, labels);
        }
    }
}

fn derive_per_item_firing_id(poll_id: Uuid, run_idx: u64) -> Uuid {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"openbot:change_watch:per_item:v1:");
    hasher.update(poll_id.as_bytes());
    hasher.update(run_idx.to_be_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Set RFC 4122 version 5 & variant bits cleanly.
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

fn preflight_reason(preflight: ExternalTriggerPreflight) -> TriggerRefusalReason {
    match preflight {
        ExternalTriggerPreflight::Ready(_)
        | ExternalTriggerPreflight::TriggerNotFound
        | ExternalTriggerPreflight::BindingUnavailable => TriggerRefusalReason::Unavailable,
        ExternalTriggerPreflight::TriggerPaused | ExternalTriggerPreflight::BindingPaused => {
            TriggerRefusalReason::BindingPaused
        }
        ExternalTriggerPreflight::UnitArchived => TriggerRefusalReason::UnitArchived,
        ExternalTriggerPreflight::ActorInactive => TriggerRefusalReason::ActorInactive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::workflow::change_watch::ChangeWatcherLease;
    use crate::application::workflow::trigger_admission::{
        ExternalTriggerContext, WebhookDeliveryFence,
    };
    use crate::application::workflow::{AdmissionResult, AdmitWorkflowRequest, RelatedAssociation};
    use crate::domain::entities::schedule::ScheduleTimezone;
    use crate::domain::workflow::{
        BindingRevision, ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId,
        CompanyId, TriggerConnectionSlug, TriggerOperationName, TriggerSlug, WorkflowBindingId,
    };
    use async_trait::async_trait;
    use serde_json::json;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct PoisonWatchQueue {
        batch: Vec<ClaimedChangeWatcher>,
        failures: Mutex<Vec<WatchPollOutcome>>,
    }

    #[async_trait]
    impl ChangeWatchQueue for PoisonWatchQueue {
        async fn reap_expired_leases_and_recover_backoff(
            &self,
            _batch_limit: i64,
        ) -> AppResult<u64> {
            Ok(0)
        }
        async fn claim_due(
            &self,
            _worker_id: WorkerId,
            _lease_duration: Duration,
            _batch_limit: i64,
        ) -> AppResult<Vec<ClaimedChangeWatcher>> {
            Ok(self.batch.clone())
        }
        async fn renew_lease(
            &self,
            _company_id: CompanyId,
            _lease: ChangeWatcherLease,
            _lease_duration: Duration,
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn load_seen_items_for_keys(
            &self,
            _company_id: CompanyId,
            _watcher_id: ChangeWatcherId,
            _keys: &[String],
        ) -> AppResult<HashMap<String, crate::application::workflow::change_diff::SeenItemRecord>>
        {
            Ok(HashMap::new())
        }
        async fn load_all_seen_items_bounded(
            &self,
            _company_id: CompanyId,
            _watcher_id: ChangeWatcherId,
            _limit: usize,
        ) -> AppResult<HashMap<String, crate::application::workflow::change_diff::SeenItemRecord>>
        {
            Ok(HashMap::new())
        }
        async fn mark_item_skipped(
            &self,
            _company_id: CompanyId,
            _watcher_id: ChangeWatcherId,
            _item_key: &str,
            _content_digest: [u8; 32],
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn commit_no_change_or_seed(
            &self,
            _company_id: CompanyId,
            _lease: ChangeWatcherLease,
            _commit: BatchedWatchPollCommit,
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn commit_poll_summary(
            &self,
            _company_id: CompanyId,
            _lease: ChangeWatcherLease,
            _summary: WatchPollSummaryCommit,
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn commit_poll_refusal(
            &self,
            _company_id: CompanyId,
            _lease: ChangeWatcherLease,
            _poll_id: Uuid,
            _refusal_code: &'static str,
            _next_check_after_secs: i64,
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn commit_poll_failure(
            &self,
            _company_id: CompanyId,
            _lease: ChangeWatcherLease,
            _poll_id: Uuid,
            failure: WatchPollFailureCommit,
        ) -> AppResult<bool> {
            self.failures.lock().unwrap().push(failure.outcome);
            Ok(true)
        }
        async fn prune_expired_polls(&self, _batch_limit: i64) -> AppResult<u64> {
            Ok(0)
        }
    }

    struct AlwaysTransientFetcher;

    #[async_trait]
    impl ChangeWatchSourceFetcher for AlwaysTransientFetcher {
        async fn fetch(
            &self,
            _request: &ChangeWatchFetchRequest,
            _cancel: &CancellationToken,
        ) -> Result<serde_json::Value, ChangeWatchFetchError> {
            Err(ChangeWatchFetchError::Transient("upstream 503".into()))
        }
    }

    struct NoopAdmitter;

    #[async_trait]
    impl WorkflowAdmitter for NoopAdmitter {
        async fn admit(&self, _request: AdmitWorkflowRequest) -> AppResult<AdmissionResult> {
            unreachable!("transient fetch should not admit")
        }
    }

    #[derive(Clone)]
    struct ReadyStore;

    #[async_trait]
    impl ExternalTriggerAdmissionStore for ReadyStore {
        async fn inspect_external_trigger(
            &self,
            _company: CompanyId,
            _kind: WorkflowTriggerKind,
            _trigger_row_id: Uuid,
        ) -> AppResult<ExternalTriggerPreflight> {
            Ok(ExternalTriggerPreflight::Ready(ExternalTriggerContext {
                binding_id: WorkflowBindingId::new(Uuid::new_v4()),
                binding_revision: BindingRevision::new(1).unwrap(),
                run_as: crate::application::workflow::WorkflowActor::authenticated(Uuid::new_v4())
                    .unwrap(),
                association: RelatedAssociation::Company,
                max_runs_per_minute: 30,
            }))
        }
        async fn record_external_trigger_refusal(
            &self,
            _company: CompanyId,
            _kind: WorkflowTriggerKind,
            _trigger_row_id: Uuid,
            _refusal_code: &'static str,
        ) -> AppResult<()> {
            Ok(())
        }
        async fn delivery_lease_active(
            &self,
            _company: CompanyId,
            _trigger_row_id: Uuid,
            _lease: WebhookDeliveryFence,
        ) -> AppResult<bool> {
            Ok(true)
        }
        async fn watcher_lease_active(
            &self,
            _company: CompanyId,
            _watcher_id: Uuid,
            _owner_worker_id: Uuid,
            _lease_generation: Uuid,
        ) -> AppResult<bool> {
            Ok(true)
        }
    }

    #[tokio::test]
    async fn change_watch_worker_poison_full_batch_does_not_hot_spin() {
        let worker_id = WorkerId::random();
        let make_watcher = |idx: usize| {
            let watcher_id = ChangeWatcherId::new(Uuid::new_v4());
            ClaimedChangeWatcher {
                watcher_id,
                company_id: CompanyId::new(Uuid::new_v4()),
                channel_id: None,
                workflow_binding_id: WorkflowBindingId::new(Uuid::new_v4()),
                slug: TriggerSlug::parse(format!("watch-{idx}")).unwrap(),
                source_kind: ChangeWatchSourceKind::HttpOperation,
                connection_slug: TriggerConnectionSlug::parse("github").unwrap(),
                operation_name: TriggerOperationName::parse("list_issues").unwrap(),
                query_template_json: json!({}),
                timezone: ScheduleTimezone::utc(),
                check_interval_seconds: 300,
                diff_mode: ChangeWatchDiffModeKind::WholeSnapshotHash,
                diff_config: json!({}),
                seed_without_firing: true,
                emit_on_no_change: false,
                baseline_seeded_at: None,
                last_snapshot_digest: None,
                cursor_value: None,
                max_runs_per_poll: 10,
                retention_days: 30,
                max_seen_items: 10_000,
                last_checked_at: None,
                source_watermark_at: None,
                consecutive_failures: 0,
                consecutive_auth_failures: 0,
                lease: ChangeWatcherLease {
                    watcher_id,
                    owner_worker_id: worker_id,
                    lease_generation: Uuid::new_v4(),
                    expires_at: Utc::now() + chrono::Duration::seconds(60),
                },
            }
        };
        let queue = Arc::new(PoisonWatchQueue {
            batch: vec![make_watcher(1), make_watcher(2)],
            failures: Mutex::new(Vec::new()),
        });
        let worker = ChangeWatchWorker::new(
            queue.clone(),
            Arc::new(AlwaysTransientFetcher),
            NoopAdmitter,
            ReadyStore,
            worker_id,
            Duration::from_secs(1),
        )
        .with_batch_limit(2);

        let shutdown = CancellationToken::new();
        let tick = worker.run_once(&shutdown).await.expect("run_once");
        assert_eq!(tick, ChangeWatchTick::Drained);
        assert_eq!(queue.failures.lock().unwrap().len(), 2);
    }
}
