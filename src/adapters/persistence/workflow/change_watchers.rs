//! PostgreSQL adapter for diff-gated Change-Watchers: leased claiming, heartbeat renewal,
//! bounded `watch_seen_items` memory, atomic admission settlement, backoff/auto-pause, and poll
//! telemetry retention (plan/.archive/07-external-event-triggers 03A–03B, `ET-P03-D1`, `ET-P03-D4`).

use std::collections::HashMap;
use std::str::FromStr;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::*;
use crate::application::transport::WorkerId;
use crate::application::workflow::change_diff::{SeenItemRecord, SeenItemUpsert};
use crate::application::workflow::change_watch::{
    BatchedWatchPollCommit, CHANGE_WATCH_PRUNE_BATCH, ChangeWatchQueue, ChangeWatcherFence,
    ChangeWatcherLease, ChangeWatcherSettlement, ClaimedChangeWatcher, WatchPollFailureCommit,
    WatchPollSummaryCommit,
};
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId, CompanyId, RunId,
    TriggerConnectionSlug, TriggerOperationName, TriggerSlug, WorkflowBindingId,
};

#[derive(sqlx::FromRow)]
struct ClaimedWatcherRow {
    id: Uuid,
    company_id: Uuid,
    channel_id: Option<Uuid>,
    workflow_binding_id: Uuid,
    slug: String,
    source_kind: String,
    connection_slug: String,
    operation_name: String,
    query_template_json: Value,
    timezone: String,
    check_interval_seconds: i32,
    diff_mode: String,
    diff_config: Value,
    seed_without_firing: bool,
    emit_on_no_change: bool,
    baseline_seeded_at: Option<DateTime<Utc>>,
    last_snapshot_digest: Option<Vec<u8>>,
    cursor_value: Option<String>,
    max_runs_per_poll: i32,
    retention_days: i32,
    max_seen_items: i32,
    last_checked_at: Option<DateTime<Utc>>,
    source_watermark_at: Option<DateTime<Utc>>,
    consecutive_failures: i32,
    consecutive_auth_failures: i32,
    lease_owner_worker_id: Uuid,
    lease_generation: Uuid,
    lease_expires_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct SeenItemRow {
    item_key: String,
    content_digest: Vec<u8>,
    status: String,
    recheck_pending: bool,
}

fn parse_digest32(raw: Vec<u8>) -> AppResult<[u8; 32]> {
    raw.try_into()
        .map_err(|_| AppError::Database("Invalid 32-byte digest stored in database".into()))
}

fn parse_seen_row(row: SeenItemRow) -> AppResult<SeenItemRecord> {
    let status = WatchSeenItemStatus::from_str(&row.status)
        .map_err(|_| AppError::Database("Invalid watch_seen_items.status".into()))?;
    let content_digest = parse_digest32(row.content_digest)?;
    Ok(SeenItemRecord {
        item_key: row.item_key,
        content_digest,
        status,
        recheck_pending: row.recheck_pending,
    })
}

async fn upsert_seen_items_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: Uuid,
    items: &[SeenItemUpsert],
) -> AppResult<()> {
    if items.is_empty() {
        return Ok(());
    }
    let keys: Vec<&str> = items.iter().map(|item| item.item_key.as_str()).collect();
    let digests: Vec<&[u8]> = items
        .iter()
        .map(|item| item.content_digest.as_slice())
        .collect();
    let statuses: Vec<&str> = items.iter().map(|item| item.status.as_str()).collect();

    // Preserve a concurrent `watch.skip_item` on the exact same digest while clearing
    // `skipped_by_run_id` and `recheck_pending` whenever a newer digest arrives or a reset item
    // (`status = 'seen'`) is re-reported (`FXC-P03-D3`).
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest, status, skipped_by_run_id, recheck_pending, first_seen_at, last_seen_at) \
         SELECT $1, $2, incoming.item_key, incoming.content_digest, incoming.status, NULL, false, clock_timestamp(), clock_timestamp() \
         FROM UNNEST($3::text[], $4::bytea[], $5::text[]) AS incoming(item_key, content_digest, status) \
         ON CONFLICT (company_id, watcher_id, item_key) DO UPDATE \
         SET content_digest = EXCLUDED.content_digest, \
             status = CASE \
                 WHEN watch_seen_items.status = 'skipped' \
                  AND watch_seen_items.content_digest = EXCLUDED.content_digest \
                 THEN 'skipped' \
                 ELSE EXCLUDED.status \
             END, \
             skipped_by_run_id = CASE \
                 WHEN watch_seen_items.status = 'skipped' \
                  AND watch_seen_items.content_digest = EXCLUDED.content_digest \
                 THEN watch_seen_items.skipped_by_run_id \
                 ELSE NULL \
             END, \
             recheck_pending = false, \
             last_seen_at = clock_timestamp()",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .bind(&keys)
    .bind(&digests)
    .bind(&statuses)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Touch ONLY `last_seen_at` for unchanged items so an in-flight poll commit can never clobber a
/// concurrent `reset_watcher_skipped_items` or `watch.skip_item` mutation (`FXC-P03-G1-F1`).
async fn touch_seen_items_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: Uuid,
    keys: &[String],
) -> AppResult<()> {
    if keys.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE watch_seen_items \
         SET last_seen_at = clock_timestamp() \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = ANY($3)",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .bind(keys)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Single shared transactional digest-fenced skip mutation used by `watch.skip_item`
/// (`FXC-P03-G1-F2`): never inserts synthetic rows and never overwrites a newer digest.
pub(super) async fn mark_item_skipped_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: ChangeWatcherId,
    item_key: &str,
    content_digest: [u8; 32],
    skipped_by_run_id: RunId,
) -> AppResult<crate::application::workflow::watch_skip::SkipItemOutcome> {
    use crate::application::workflow::watch_skip::SkipItemOutcome;

    let existing: Option<(Vec<u8>,)> = sqlx::query_as(
        "SELECT content_digest \
         FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = $3 \
         FOR UPDATE",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .bind(item_key)
    .fetch_optional(&mut **tx)
    .await?;

    let Some((stored_digest,)) = existing else {
        return Ok(SkipItemOutcome::ItemNotFound);
    };
    if stored_digest.as_slice() != content_digest.as_slice() {
        return Ok(SkipItemOutcome::DigestMismatch);
    }

    let updated = sqlx::query(
        "UPDATE watch_seen_items \
         SET status = 'skipped', \
             skipped_by_run_id = $4, \
             recheck_pending = false, \
             last_seen_at = clock_timestamp() \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = $3 \
           AND content_digest = $5",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .bind(item_key)
    .bind(skipped_by_run_id.as_uuid())
    .bind(content_digest.as_slice())
    .execute(&mut **tx)
    .await?
    .rows_affected();

    Ok(if updated == 1 {
        SkipItemOutcome::Skipped
    } else {
        SkipItemOutcome::DigestMismatch
    })
}

async fn delete_seen_items_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: Uuid,
    keys: &[String],
) -> AppResult<()> {
    if keys.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "DELETE FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 AND item_key = ANY($3)",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .bind(keys)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn prune_seen_items_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "WITH policy AS ( \
             SELECT retention_days, max_seen_items \
             FROM workflow_change_watchers \
             WHERE company_id = $1 AND id = $2 \
         ), \
         ranked AS ( \
             SELECT item.item_key, item.last_seen_at, \
                    ROW_NUMBER() OVER (ORDER BY item.last_seen_at DESC, item.item_key DESC) AS row_rank \
             FROM watch_seen_items AS item \
             WHERE item.company_id = $1 AND item.watcher_id = $2 \
         ), \
         victims AS ( \
             SELECT ranked_row.item_key \
             FROM ranked AS ranked_row CROSS JOIN policy AS policy_row \
             WHERE ranked_row.row_rank > policy_row.max_seen_items \
                OR ranked_row.last_seen_at < clock_timestamp() - make_interval(days => policy_row.retention_days) \
             ORDER BY ranked_row.last_seen_at ASC, ranked_row.item_key ASC \
             LIMIT 1024 \
         ) \
         DELETE FROM watch_seen_items AS item \
         USING victims AS victim \
         WHERE item.company_id = $1 AND item.watcher_id = $2 AND item.item_key = victim.item_key",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_poll_row_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    watcher_id: Uuid,
    poll_id: Uuid,
    outcome: WatchPollOutcome,
    items_fetched: i32,
    added_count: i32,
    updated_count: i32,
    removed_count: i32,
    runs_admitted: i32,
    admitted_run_id: Option<RunId>,
    refusal_code: Option<&str>,
    error_detail: Option<&str>,
    snapshot_digest: Option<[u8; 32]>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_change_watch_polls \
         (id, company_id, watcher_id, outcome, items_fetched, added_count, updated_count, \
          removed_count, runs_admitted, admitted_run_id, refusal_code, error_detail, \
          snapshot_digest, polled_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, clock_timestamp()) \
         ON CONFLICT (company_id, id) DO NOTHING",
    )
    .bind(poll_id)
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .bind(outcome.as_str())
    .bind(items_fetched.max(0))
    .bind(added_count.max(0))
    .bind(updated_count.max(0))
    .bind(removed_count.max(0))
    .bind(runs_admitted.max(0))
    .bind(admitted_run_id.map(|id| id.as_uuid()))
    .bind(refusal_code)
    .bind(error_detail)
    .bind(snapshot_digest.map(|d| d.to_vec()))
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "WITH policy AS ( \
             SELECT retention_days FROM workflow_change_watchers \
             WHERE company_id = $1 AND id = $2 \
         ), \
         victims AS ( \
             SELECT poll.id \
             FROM workflow_change_watch_polls AS poll CROSS JOIN policy AS policy_row \
             WHERE poll.company_id = $1 AND poll.watcher_id = $2 \
               AND poll.polled_at < clock_timestamp() - make_interval(days => policy_row.retention_days) \
             ORDER BY poll.polled_at ASC, poll.id ASC \
             LIMIT $3 \
         ) \
         DELETE FROM workflow_change_watch_polls AS poll \
         USING victims AS victim \
         WHERE poll.company_id = $1 AND poll.id = victim.id",
    )
    .bind(company_id.as_uuid())
    .bind(watcher_id)
    .bind(CHANGE_WATCH_PRUNE_BATCH)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Atomically settle a watcher's state inside `PostgresPersistence::admit::settle_claim`
/// (in the exact same transaction as `workflow_runs` creation or replay).
pub(super) async fn settle_admitted_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    fence: &ChangeWatcherFence,
    run_id: RunId,
) -> AppResult<bool> {
    match &fence.settlement {
        ChangeWatcherSettlement::BatchedCommit(commit) => {
            let next_secs = commit.next_check_after_secs.max(1) as f64;
            let updated = sqlx::query(
                "UPDATE workflow_change_watchers \
                 SET baseline_seeded_at = COALESCE(baseline_seeded_at, CASE WHEN $5 THEN clock_timestamp() ELSE NULL END), \
                     last_snapshot_digest = COALESCE($6, last_snapshot_digest), \
                     cursor_value = COALESCE($7, cursor_value), \
                     source_watermark_at = $9, \
                     last_checked_at = clock_timestamp(), \
                     next_check_at = clock_timestamp() + make_interval(secs => $8), \
                     consecutive_failures = 0, \
                     consecutive_auth_failures = 0, \
                     last_error = NULL, \
                     lease_owner_worker_id = NULL, \
                     lease_generation = NULL, \
                     lease_expires_at = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp()",
            )
            .bind(company_id.as_uuid())
            .bind(fence.watcher_id)
            .bind(fence.owner_worker_id)
            .bind(fence.lease_generation)
            .bind(commit.mark_baseline_seeded)
            .bind(commit.snapshot_digest.map(|d| d.to_vec()))
            .bind(commit.next_cursor.as_deref())
            .bind(next_secs)
            .bind(commit.source_watermark)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if updated != 1 {
                return Ok(false);
            }

            upsert_seen_items_on(tx, company_id, fence.watcher_id, &commit.upsert_items).await?;
            touch_seen_items_on(tx, company_id, fence.watcher_id, &commit.touch_keys).await?;
            delete_seen_items_on(tx, company_id, fence.watcher_id, &commit.remove_keys).await?;
            prune_seen_items_on(tx, company_id, fence.watcher_id).await?;
            insert_poll_row_on(
                tx,
                company_id,
                fence.watcher_id,
                commit.poll_id,
                commit.outcome,
                commit.items_fetched,
                commit.added_count,
                commit.updated_count,
                commit.removed_count,
                1,
                Some(run_id),
                None,
                None,
                commit.snapshot_digest,
            )
            .await?;
            Ok(true)
        }
        ChangeWatcherSettlement::PerItemDelta {
            upsert_item,
            remove_key,
        } => {
            // Re-verify the watcher lease is still held (keeping lease active across the PerItem loop).
            let active = sqlx::query_scalar::<_, Uuid>(
                "SELECT id FROM workflow_change_watchers \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp() \
                 FOR UPDATE",
            )
            .bind(company_id.as_uuid())
            .bind(fence.watcher_id)
            .bind(fence.owner_worker_id)
            .bind(fence.lease_generation)
            .fetch_optional(&mut **tx)
            .await?;
            if active.is_none() {
                return Ok(false);
            }
            if let Some(item) = upsert_item {
                upsert_seen_items_on(tx, company_id, fence.watcher_id, std::slice::from_ref(item))
                    .await?;
            }
            if let Some(key) = remove_key {
                delete_seen_items_on(tx, company_id, fence.watcher_id, std::slice::from_ref(key))
                    .await?;
            }
            Ok(true)
        }
    }
}

/// Atomically settle a fenced watcher role-admission refusal inside `admission_refusal_claims::settle_on`.
pub(super) async fn settle_role_refusal_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: CompanyId,
    fence: &ChangeWatcherFence,
    refusal_code: &'static str,
) -> AppResult<bool> {
    match &fence.settlement {
        ChangeWatcherSettlement::BatchedCommit(commit) => {
            let next_secs = commit.next_check_after_secs.max(1) as f64;
            let updated = sqlx::query(
                "UPDATE workflow_change_watchers \
                 SET last_refused_at = clock_timestamp(), \
                     last_refusal_code = $5, \
                     last_checked_at = clock_timestamp(), \
                     next_check_at = clock_timestamp() + make_interval(secs => $6), \
                     lease_owner_worker_id = NULL, \
                     lease_generation = NULL, \
                     lease_expires_at = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp()",
            )
            .bind(company_id.as_uuid())
            .bind(fence.watcher_id)
            .bind(fence.owner_worker_id)
            .bind(fence.lease_generation)
            .bind(refusal_code)
            .bind(next_secs)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if updated != 1 {
                return Ok(false);
            }
            insert_poll_row_on(
                tx,
                company_id,
                fence.watcher_id,
                commit.poll_id,
                WatchPollOutcome::Refused,
                commit.items_fetched,
                commit.added_count,
                commit.updated_count,
                commit.removed_count,
                0,
                None,
                Some(refusal_code),
                None,
                commit.snapshot_digest,
            )
            .await?;
            Ok(true)
        }
        ChangeWatcherSettlement::PerItemDelta { .. } => {
            // Record refusal telemetry while keeping the lease held for the PerItem summary commit.
            let updated = sqlx::query(
                "UPDATE workflow_change_watchers \
                 SET last_refused_at = clock_timestamp(), \
                     last_refusal_code = $5, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp()",
            )
            .bind(company_id.as_uuid())
            .bind(fence.watcher_id)
            .bind(fence.owner_worker_id)
            .bind(fence.lease_generation)
            .bind(refusal_code)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            Ok(updated == 1)
        }
    }
}

#[async_trait]
impl ChangeWatchQueue for PostgresPersistence {
    async fn reap_expired_leases_and_recover_backoff(&self, batch_limit: i64) -> AppResult<u64> {
        let limit = batch_limit.clamp(1, 256);
        let mut tx = self.pool.begin().await?;

        // 1. Reap expired leases into `error_backoff` + `transient_error` poll row (F5: no crash-loop).
        let reaped_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "WITH expired AS ( \
                 SELECT company_id, id \
                 FROM workflow_change_watchers \
                 WHERE lease_owner_worker_id IS NOT NULL \
                   AND (lease_generation IS NULL OR lease_expires_at IS NULL \
                        OR lease_expires_at <= clock_timestamp()) \
                 ORDER BY lease_expires_at ASC NULLS FIRST, id ASC \
                 FOR UPDATE SKIP LOCKED \
                 LIMIT $1 \
             ) \
             UPDATE workflow_change_watchers AS watcher \
                SET status = CASE WHEN watcher.status = 'paused' THEN 'paused' ELSE 'error_backoff' END, \
                    consecutive_failures = watcher.consecutive_failures + 1, \
                    backoff_until = CASE WHEN watcher.status = 'paused' THEN NULL \
                                         ELSE clock_timestamp() + make_interval( \
                                             secs => GREATEST(watcher.check_interval_seconds, \
                                                 LEAST(3600, 30 * POWER(2, LEAST(GREATEST(watcher.consecutive_failures, 0), 10)))) \
                                         ) END, \
                    next_check_at = CASE WHEN watcher.status = 'paused' THEN watcher.next_check_at \
                                         ELSE clock_timestamp() + make_interval( \
                                             secs => GREATEST(watcher.check_interval_seconds, \
                                                 LEAST(3600, 30 * POWER(2, LEAST(GREATEST(watcher.consecutive_failures, 0), 10)))) \
                                         ) END, \
                    last_error = 'lease_expired', \
                    lease_owner_worker_id = NULL, \
                    lease_generation = NULL, \
                    lease_expires_at = NULL, \
                    updated_at = clock_timestamp() \
               FROM expired AS expired_row \
              WHERE watcher.company_id = expired_row.company_id \
                AND watcher.id = expired_row.id \
             RETURNING watcher.company_id, watcher.id",
        )
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?;

        for (company_id, watcher_id) in &reaped_rows {
            insert_poll_row_on(
                &mut tx,
                CompanyId::new(*company_id),
                *watcher_id,
                Uuid::new_v4(),
                WatchPollOutcome::TransientError,
                0,
                0,
                0,
                0,
                0,
                None,
                None,
                Some("Watcher poll lease expired before completion"),
                None,
            )
            .await?;
        }

        // 2. Recover due `error_backoff` watchers back to `active`.
        let recovered = sqlx::query(
            "WITH ready AS ( \
                 SELECT company_id, id \
                 FROM workflow_change_watchers \
                 WHERE status = 'error_backoff' \
                   AND backoff_until <= clock_timestamp() \
                   AND lease_owner_worker_id IS NULL \
                 ORDER BY backoff_until ASC, id ASC \
                 FOR UPDATE SKIP LOCKED \
                 LIMIT $1 \
             ) \
             UPDATE workflow_change_watchers AS watcher \
                SET status = 'active', \
                    backoff_until = NULL, \
                    updated_at = clock_timestamp() \
               FROM ready AS ready_row \
              WHERE watcher.company_id = ready_row.company_id \
                AND watcher.id = ready_row.id",
        )
        .bind(limit)
        .execute(&mut *tx)
        .await?
        .rows_affected();

        tx.commit().await?;
        Ok(u64::try_from(reaped_rows.len()).unwrap_or(0) + recovered)
    }

    async fn claim_due(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedChangeWatcher>> {
        let limit = batch_limit.clamp(1, 64);
        let lease_secs = lease_duration.as_secs_f64().max(1.0);
        let rows = sqlx::query_as::<_, ClaimedWatcherRow>(
            "WITH ranked AS ( \
                 SELECT company_id, id, next_check_at, \
                        ROW_NUMBER() OVER (PARTITION BY company_id ORDER BY next_check_at ASC, id ASC) AS company_rank \
                 FROM workflow_change_watchers \
                 WHERE status = 'active' \
                   AND company_is_production(company_id) \
                   AND next_check_at <= clock_timestamp() \
                   AND lease_owner_worker_id IS NULL \
             ), \
             locked AS ( \
                 SELECT watcher.company_id, watcher.id \
                 FROM workflow_change_watchers AS watcher \
                 JOIN ranked AS ranked_row \
                   ON ranked_row.company_id = watcher.company_id \
                  AND ranked_row.id = watcher.id \
                 WHERE watcher.status = 'active' \
                   AND watcher.next_check_at <= clock_timestamp() \
                   AND watcher.lease_owner_worker_id IS NULL \
                 ORDER BY ranked_row.company_rank ASC, watcher.next_check_at ASC, watcher.id ASC \
                 FOR UPDATE OF watcher SKIP LOCKED \
                 LIMIT $3 \
             ) \
             UPDATE workflow_change_watchers AS watcher \
                SET lease_owner_worker_id = $1, \
                    lease_generation = gen_random_uuid(), \
                    lease_expires_at = clock_timestamp() + make_interval(secs => $2), \
                    updated_at = clock_timestamp() \
               FROM locked AS locked_row \
              WHERE watcher.company_id = locked_row.company_id \
                AND watcher.id = locked_row.id \
             RETURNING watcher.id, watcher.company_id, watcher.channel_id, \
                       watcher.workflow_binding_id, watcher.slug, watcher.source_kind, \
                       watcher.connection_slug, watcher.operation_name, \
                       watcher.query_template_json, watcher.timezone, \
                       watcher.check_interval_seconds, watcher.diff_mode, watcher.diff_config, \
                       watcher.seed_without_firing, watcher.emit_on_no_change, \
                       watcher.baseline_seeded_at, watcher.last_snapshot_digest, \
                       watcher.cursor_value, watcher.max_runs_per_poll, \
                       watcher.retention_days, watcher.max_seen_items, watcher.last_checked_at, \
                       watcher.source_watermark_at, \
                       watcher.consecutive_failures, watcher.consecutive_auth_failures, \
                       watcher.lease_owner_worker_id, watcher.lease_generation, \
                       watcher.lease_expires_at",
        )
        .bind(worker_id.as_uuid())
        .bind(lease_secs)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|row| {
                let watcher_id = ChangeWatcherId::new(row.id);
                let slug = TriggerSlug::parse(&row.slug).map_err(|_| {
                    AppError::Database("Invalid workflow_change_watchers.slug".into())
                })?;
                let source_kind =
                    ChangeWatchSourceKind::from_str(&row.source_kind).map_err(|_| {
                        AppError::Database("Invalid workflow_change_watchers.source_kind".into())
                    })?;
                let connection_slug =
                    TriggerConnectionSlug::parse(&row.connection_slug).map_err(|_| {
                        AppError::Database(
                            "Invalid workflow_change_watchers.connection_slug".into(),
                        )
                    })?;
                let operation_name =
                    TriggerOperationName::parse(&row.operation_name).map_err(|_| {
                        AppError::Database("Invalid workflow_change_watchers.operation_name".into())
                    })?;
                let timezone = ScheduleTimezone::from_str(&row.timezone).map_err(|_| {
                    AppError::Database("Invalid workflow_change_watchers.timezone".into())
                })?;
                let diff_mode =
                    ChangeWatchDiffModeKind::from_str(&row.diff_mode).map_err(|_| {
                        AppError::Database("Invalid workflow_change_watchers.diff_mode".into())
                    })?;
                let last_snapshot_digest =
                    row.last_snapshot_digest.map(parse_digest32).transpose()?;
                Ok(ClaimedChangeWatcher {
                    watcher_id,
                    company_id: CompanyId::new(row.company_id),
                    channel_id: row.channel_id,
                    workflow_binding_id: WorkflowBindingId::new(row.workflow_binding_id),
                    slug,
                    source_kind,
                    connection_slug,
                    operation_name,
                    query_template_json: row.query_template_json,
                    timezone,
                    check_interval_seconds: row.check_interval_seconds,
                    diff_mode,
                    diff_config: row.diff_config,
                    seed_without_firing: row.seed_without_firing,
                    emit_on_no_change: row.emit_on_no_change,
                    baseline_seeded_at: row.baseline_seeded_at,
                    last_snapshot_digest,
                    cursor_value: row.cursor_value,
                    max_runs_per_poll: row.max_runs_per_poll,
                    retention_days: row.retention_days,
                    max_seen_items: row.max_seen_items,
                    last_checked_at: row.last_checked_at,
                    source_watermark_at: row.source_watermark_at,
                    consecutive_failures: row.consecutive_failures,
                    consecutive_auth_failures: row.consecutive_auth_failures,
                    lease: ChangeWatcherLease {
                        watcher_id,
                        owner_worker_id: WorkerId::new(row.lease_owner_worker_id),
                        lease_generation: row.lease_generation,
                        expires_at: row.lease_expires_at,
                    },
                })
            })
            .collect()
    }

    async fn renew_lease(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        lease_duration: Duration,
    ) -> AppResult<bool> {
        let lease_secs = lease_duration.as_secs_f64().max(1.0);
        let updated = sqlx::query(
            "UPDATE workflow_change_watchers \
             SET lease_expires_at = clock_timestamp() + make_interval(secs => $5), \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'active' \
               AND lease_owner_worker_id = $3 \
               AND lease_generation = $4 \
               AND lease_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(lease.watcher_id.as_uuid())
        .bind(lease.owner_worker_id.as_uuid())
        .bind(lease.lease_generation)
        .bind(lease_secs)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn load_seen_items_for_keys(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        keys: &[String],
    ) -> AppResult<HashMap<String, SeenItemRecord>> {
        if keys.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query_as::<_, SeenItemRow>(
            "SELECT item_key, content_digest, status, recheck_pending \
             FROM watch_seen_items \
             WHERE company_id = $1 AND watcher_id = $2 AND item_key = ANY($3)",
        )
        .bind(company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .bind(keys)
        .fetch_all(&self.pool)
        .await?;
        let mut map = HashMap::with_capacity(rows.len());
        for row in rows {
            let record = parse_seen_row(row)?;
            map.insert(record.item_key.clone(), record);
        }
        Ok(map)
    }

    async fn load_all_seen_items_bounded(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        limit: usize,
    ) -> AppResult<HashMap<String, SeenItemRecord>> {
        let query_limit = i64::try_from(limit.saturating_add(1)).unwrap_or(5_001);
        let rows = sqlx::query_as::<_, SeenItemRow>(
            "SELECT item_key, content_digest, status, recheck_pending \
             FROM watch_seen_items \
             WHERE company_id = $1 AND watcher_id = $2 \
             ORDER BY item_key ASC \
             LIMIT $3",
        )
        .bind(company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .bind(query_limit)
        .fetch_all(&self.pool)
        .await?;
        if rows.len() > limit {
            return Err(AppError::BadRequest(format!(
                "Watcher exceeds maximum of {limit} tracked removal items"
            )));
        }
        let mut map = HashMap::with_capacity(rows.len());
        for row in rows {
            let record = parse_seen_row(row)?;
            map.insert(record.item_key.clone(), record);
        }
        Ok(map)
    }

    async fn commit_no_change_or_seed(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        commit: BatchedWatchPollCommit,
    ) -> AppResult<bool> {
        let next_secs = commit.next_check_after_secs.max(1) as f64;
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE workflow_change_watchers \
             SET baseline_seeded_at = COALESCE(baseline_seeded_at, CASE WHEN $5 THEN clock_timestamp() ELSE NULL END), \
                 last_snapshot_digest = COALESCE($6, last_snapshot_digest), \
                 cursor_value = COALESCE($7, cursor_value), \
                 source_watermark_at = $9, \
                 last_checked_at = clock_timestamp(), \
                 next_check_at = clock_timestamp() + make_interval(secs => $8), \
                 consecutive_failures = 0, \
                 consecutive_auth_failures = 0, \
                 last_error = NULL, \
                 lease_owner_worker_id = NULL, \
                 lease_generation = NULL, \
                 lease_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'active' \
               AND lease_owner_worker_id = $3 \
               AND lease_generation = $4 \
               AND lease_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(lease.watcher_id.as_uuid())
        .bind(lease.owner_worker_id.as_uuid())
        .bind(lease.lease_generation)
        .bind(commit.mark_baseline_seeded)
        .bind(commit.snapshot_digest.map(|d| d.to_vec()))
        .bind(commit.next_cursor.as_deref())
        .bind(next_secs)
        .bind(commit.source_watermark)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated != 1 {
            tx.rollback().await?;
            return Ok(false);
        }

        upsert_seen_items_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            &commit.upsert_items,
        )
        .await?;
        touch_seen_items_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            &commit.touch_keys,
        )
        .await?;
        delete_seen_items_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            &commit.remove_keys,
        )
        .await?;
        prune_seen_items_on(&mut tx, company_id, lease.watcher_id.as_uuid()).await?;
        insert_poll_row_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            commit.poll_id,
            commit.outcome,
            commit.items_fetched,
            commit.added_count,
            commit.updated_count,
            commit.removed_count,
            0,
            None,
            None,
            None,
            commit.snapshot_digest,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn commit_poll_summary(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        summary: WatchPollSummaryCommit,
    ) -> AppResult<bool> {
        let next_secs = summary.next_check_after_secs.max(1) as f64;
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE workflow_change_watchers \
             SET baseline_seeded_at = COALESCE(baseline_seeded_at, CASE WHEN $5 THEN clock_timestamp() ELSE NULL END), \
                 cursor_value = COALESCE($6, cursor_value), \
                 source_watermark_at = COALESCE($9, source_watermark_at), \
                 last_checked_at = clock_timestamp(), \
                 next_check_at = clock_timestamp() + make_interval(secs => $7), \
                 last_refused_at = CASE WHEN $8::text IS NOT NULL THEN clock_timestamp() ELSE last_refused_at END, \
                 last_refusal_code = COALESCE($8, last_refusal_code), \
                 consecutive_failures = 0, \
                 consecutive_auth_failures = 0, \
                 last_error = NULL, \
                 lease_owner_worker_id = NULL, \
                 lease_generation = NULL, \
                 lease_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'active' \
               AND lease_owner_worker_id = $3 \
               AND lease_generation = $4 \
               AND lease_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(lease.watcher_id.as_uuid())
        .bind(lease.owner_worker_id.as_uuid())
        .bind(lease.lease_generation)
        .bind(summary.mark_baseline_seeded)
        .bind(summary.next_cursor.as_deref())
        .bind(next_secs)
        .bind(summary.refusal_code)
        .bind(summary.source_watermark)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated != 1 {
            tx.rollback().await?;
            return Ok(false);
        }

        touch_seen_items_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            &summary.touch_keys,
        )
        .await?;
        delete_seen_items_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            &summary.remove_skipped_keys,
        )
        .await?;
        prune_seen_items_on(&mut tx, company_id, lease.watcher_id.as_uuid()).await?;
        let poll_refusal_code = if summary.outcome == WatchPollOutcome::Refused {
            summary.refusal_code
        } else {
            None
        };
        insert_poll_row_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            summary.poll_id,
            summary.outcome,
            summary.items_fetched,
            summary.added_count,
            summary.updated_count,
            summary.removed_count,
            summary.runs_admitted,
            summary.first_admitted_run_id,
            poll_refusal_code,
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn commit_poll_refusal(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        refusal_code: &'static str,
        next_check_after_secs: i64,
    ) -> AppResult<bool> {
        let next_secs = next_check_after_secs.max(1) as f64;
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE workflow_change_watchers \
             SET last_refused_at = clock_timestamp(), \
                 last_refusal_code = $5, \
                 last_checked_at = clock_timestamp(), \
                 next_check_at = clock_timestamp() + make_interval(secs => $6), \
                 lease_owner_worker_id = NULL, \
                 lease_generation = NULL, \
                 lease_expires_at = NULL, \
                 updated_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2 \
               AND status = 'active' \
               AND lease_owner_worker_id = $3 \
               AND lease_generation = $4 \
               AND lease_expires_at > clock_timestamp()",
        )
        .bind(company_id.as_uuid())
        .bind(lease.watcher_id.as_uuid())
        .bind(lease.owner_worker_id.as_uuid())
        .bind(lease.lease_generation)
        .bind(refusal_code)
        .bind(next_secs)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if updated != 1 {
            tx.rollback().await?;
            return Ok(false);
        }
        insert_poll_row_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            poll_id,
            WatchPollOutcome::Refused,
            0,
            0,
            0,
            0,
            0,
            None,
            Some(refusal_code),
            None,
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn commit_poll_failure(
        &self,
        company_id: CompanyId,
        lease: ChangeWatcherLease,
        poll_id: Uuid,
        failure: WatchPollFailureCommit,
    ) -> AppResult<bool> {
        let backoff_secs = failure.backoff_secs.max(1) as f64;
        let mut tx = self.pool.begin().await?;
        let updated = if failure.auto_pause {
            sqlx::query(
                "UPDATE workflow_change_watchers \
                 SET status = 'paused', \
                     backoff_until = NULL, \
                     last_checked_at = clock_timestamp(), \
                     last_error = $5, \
                     consecutive_failures = consecutive_failures + 1, \
                     consecutive_auth_failures = consecutive_auth_failures + 1, \
                     lease_owner_worker_id = NULL, \
                     lease_generation = NULL, \
                     lease_expires_at = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp()",
            )
            .bind(company_id.as_uuid())
            .bind(lease.watcher_id.as_uuid())
            .bind(lease.owner_worker_id.as_uuid())
            .bind(lease.lease_generation)
            .bind(&failure.error_detail)
            .execute(&mut *tx)
            .await?
            .rows_affected()
        } else {
            let auth_inc: i32 = if failure.auth_failure { 1 } else { 0 };
            sqlx::query(
                "UPDATE workflow_change_watchers \
                 SET status = 'error_backoff', \
                     backoff_until = clock_timestamp() + make_interval(secs => $6), \
                     next_check_at = clock_timestamp() + make_interval(secs => $6), \
                     last_checked_at = clock_timestamp(), \
                     last_error = $5, \
                     consecutive_failures = consecutive_failures + 1, \
                     consecutive_auth_failures = CASE WHEN $7 > 0 THEN consecutive_auth_failures + 1 ELSE consecutive_auth_failures END, \
                     lease_owner_worker_id = NULL, \
                     lease_generation = NULL, \
                     lease_expires_at = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND status = 'active' \
                   AND lease_owner_worker_id = $3 \
                   AND lease_generation = $4 \
                   AND lease_expires_at > clock_timestamp()",
            )
            .bind(company_id.as_uuid())
            .bind(lease.watcher_id.as_uuid())
            .bind(lease.owner_worker_id.as_uuid())
            .bind(lease.lease_generation)
            .bind(&failure.error_detail)
            .bind(backoff_secs)
            .bind(auth_inc)
            .execute(&mut *tx)
            .await?
            .rows_affected()
        };
        if updated != 1 {
            tx.rollback().await?;
            return Ok(false);
        }

        insert_poll_row_on(
            &mut tx,
            company_id,
            lease.watcher_id.as_uuid(),
            poll_id,
            failure.outcome,
            0,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(&failure.error_detail),
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn prune_expired_polls(&self, batch_limit: i64) -> AppResult<u64> {
        let limit = batch_limit.clamp(1, 512);
        let result = sqlx::query(
            "WITH victims AS ( \
                 SELECT poll.company_id, poll.id \
                 FROM workflow_change_watch_polls AS poll \
                 JOIN workflow_change_watchers AS watcher \
                   ON watcher.company_id = poll.company_id \
                  AND watcher.id = poll.watcher_id \
                 WHERE poll.polled_at < clock_timestamp() - make_interval(days => watcher.retention_days) \
                 ORDER BY poll.polled_at ASC, poll.id ASC \
                 FOR UPDATE OF poll SKIP LOCKED \
                 LIMIT $1 \
             ) \
             DELETE FROM workflow_change_watch_polls AS poll \
             USING victims AS victim \
             WHERE poll.company_id = victim.company_id AND poll.id = victim.id",
        )
        .bind(limit)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}
