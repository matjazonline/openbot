//! Change-watchers: listing, creation, pause and resume, deletion, and resetting skipped items.

use super::*;

pub(super) async fn list_watchers(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
) -> AppResult<Vec<ChangeWatcherView>> {
    let sql = format!(
        "{SELECT_WATCHER_SQL} \
         WHERE watcher.company_id = $1 \
           AND (($3 AND watcher.channel_id IS NULL) OR watcher.channel_id = ANY($2)) \
         ORDER BY watcher.created_at DESC, watcher.id DESC \
         LIMIT 200"
    );
    let rows: Vec<WatcherRow> = sqlx::query_as(&sql)
        .bind(scope.company_id.as_uuid())
        .bind(&scope.authorized_desk_ids)
        .bind(scope.allow_company_wide)
        .fetch_all(&p.pool)
        .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub(super) async fn get_watcher(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
) -> AppResult<Option<ChangeWatcherView>> {
    match p.fetch_authorized_watcher(scope, watcher_id).await {
        Ok(view) => Ok(Some(view)),
        Err(AppError::NotFound(_)) => Ok(None),
        Err(err) => Err(err),
    }
}

pub(super) async fn create_watcher(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    input: CreateChangeWatcherInput,
) -> AppResult<ChangeWatcherView> {
    // Finding 03 #10: the checks Blueprint runs on the same fields, with the defaults the
    // UI does not ask for.
    validate_watcher_spec(
        WatcherSpec {
            timezone: input.timezone,
            check_interval_seconds: u32::try_from(input.check_interval_seconds).unwrap_or(0),
            query_template: &input.query_template_json,
            diff_mode: input.diff_mode,
            diff_config: &input.diff_config,
            max_runs_per_poll: u32::try_from(input.max_runs_per_poll).unwrap_or(0),
            max_runs_per_minute: DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE,
            retention_days: DEFAULT_TRIGGER_RETENTION_DAYS,
            max_seen_items: DEFAULT_TRIGGER_BOUNDED_ROWS,
        },
        Utc::now(),
    )
    .map_err(|err| AppError::BadRequest(format!("Invalid change-watcher: {err}")))?;

    let watcher_id = ChangeWatcherId::new(Uuid::new_v4());
    let mut tx = p.pool.begin().await?;
    let channel_id = PostgresPersistence::resolve_authorized_binding_channel_on(
        &mut tx,
        scope,
        input.workflow_binding_id,
    )
    .await?;
    PostgresPersistence::verify_read_only_operation_on(
        &mut tx,
        scope.company_id,
        channel_id,
        input.source_kind,
        input.connection_slug.as_str(),
        input.operation_name.as_str(),
    )
    .await?;

    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, \
          connection_slug, operation_name, query_template_json, timezone, \
          check_interval_seconds, diff_mode, diff_config, seed_without_firing, \
          emit_on_no_change, max_runs_per_poll, status, next_check_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, \
                 'active', clock_timestamp())",
    )
    .bind(watcher_id.as_uuid())
    .bind(scope.company_id.as_uuid())
    .bind(channel_id)
    .bind(input.workflow_binding_id.as_uuid())
    .bind(input.slug.as_str())
    .bind(input.source_kind.as_str())
    .bind(input.connection_slug.as_str())
    .bind(input.operation_name.as_str())
    .bind(&input.query_template_json)
    .bind(input.timezone.name())
    .bind(input.check_interval_seconds)
    .bind(input.diff_mode.as_str())
    .bind(&input.diff_config)
    .bind(input.seed_without_firing)
    .bind(input.emit_on_no_change)
    .bind(input.max_runs_per_poll)
    .execute(&mut *tx)
    .await
    .map_err(|err| match &err {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            AppError::Conflict("A change-watcher with that slug already exists".into())
        }
        _ => AppError::from(err),
    })?;
    tx.commit().await?;

    p.fetch_authorized_watcher(scope, watcher_id).await
}

pub(super) async fn resume_watcher(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
) -> AppResult<ChangeWatcherView> {
    let watcher = p.fetch_authorized_watcher(scope, watcher_id).await?;
    let mut tx = p.pool.begin().await?;
    // Finding 03 #10: resuming checks the operation as creating does. The operation row is not
    // locked: this is an early refusal for the author, and every poll checks the operation again
    // when it loads it (`change_watch_fetch`).
    PostgresPersistence::verify_read_only_operation_on(
        &mut tx,
        scope.company_id,
        watcher.channel_id,
        watcher.source_kind,
        watcher.connection_slug.as_str(),
        watcher.operation_name.as_str(),
    )
    .await?;
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'active', \
             consecutive_auth_failures = 0, \
             consecutive_failures = 0, \
             backoff_until = NULL, \
             last_error = NULL, \
             lease_owner_worker_id = NULL, \
             lease_generation = NULL, \
             lease_expires_at = NULL, \
             next_check_at = clock_timestamp(), \
             updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    p.fetch_authorized_watcher(scope, watcher_id).await
}

pub(super) async fn pause_watcher(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
) -> AppResult<ChangeWatcherView> {
    let _ = p.fetch_authorized_watcher(scope, watcher_id).await?;
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'paused', \
             backoff_until = NULL, \
             lease_owner_worker_id = NULL, \
             lease_generation = NULL, \
             lease_expires_at = NULL, \
             updated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .execute(&p.pool)
    .await?;
    p.fetch_authorized_watcher(scope, watcher_id).await
}

pub(super) async fn delete_watcher(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
) -> AppResult<()> {
    let _ = p.fetch_authorized_watcher(scope, watcher_id).await?;
    sqlx::query("DELETE FROM workflow_change_watchers WHERE company_id = $1 AND id = $2")
        .bind(scope.company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .execute(&p.pool)
        .await?;
    Ok(())
}

pub(super) async fn reset_watcher_skipped_items(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
    item_key: Option<&str>,
) -> AppResult<u64> {
    let _ = p.fetch_authorized_watcher(scope, watcher_id).await?;
    let affected = if let Some(key) = item_key.map(str::trim).filter(|k| !k.is_empty()) {
        sqlx::query(
            "UPDATE watch_seen_items \
             SET status = 'seen', \
                 skipped_by_run_id = NULL, \
                 recheck_pending = true \
             WHERE company_id = $1 AND watcher_id = $2 \
               AND item_key = $3 AND status = 'skipped'",
        )
        .bind(scope.company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .bind(key)
        .execute(&p.pool)
        .await?
        .rows_affected()
    } else {
        sqlx::query(
            "UPDATE watch_seen_items \
             SET status = 'seen', \
                 skipped_by_run_id = NULL, \
                 recheck_pending = true \
             WHERE company_id = $1 AND watcher_id = $2 AND status = 'skipped'",
        )
        .bind(scope.company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .execute(&p.pool)
        .await?
        .rows_affected()
    };
    Ok(affected)
}
