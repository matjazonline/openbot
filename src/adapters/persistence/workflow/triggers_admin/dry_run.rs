//! Zero-mutation dry runs of a webhook payload and of a watcher poll.

use super::*;

pub(super) async fn dry_run_webhook(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
    sample_payload: &Value,
    sample_headers: &Value,
) -> AppResult<WebhookDryRunResult> {
    let payload_bytes = serde_json::to_vec(sample_payload)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if payload_bytes > MAX_DRY_RUN_PAYLOAD_BYTES {
        return Err(AppError::BadRequest(format!(
            "Sample payload exceeds maximum size of {MAX_DRY_RUN_PAYLOAD_BYTES} bytes"
        )));
    }
    let header_bytes = serde_json::to_vec(sample_headers)
        .map(|v| v.len())
        .unwrap_or(usize::MAX);
    if header_bytes > MAX_DRY_RUN_HEADERS_BYTES {
        return Err(AppError::BadRequest(format!(
            "Sample headers exceed maximum size of {MAX_DRY_RUN_HEADERS_BYTES} bytes"
        )));
    }

    let webhook = p.fetch_authorized_webhook(scope, trigger_id).await?;
    let rules = parse_filter_rules(&webhook.filter_rules)
        .map_err(|err| AppError::BadRequest(format!("Invalid stored filter rules: {err}")))?;

    let filter_matched = evaluate_filter_rules(&rules, sample_payload)
        .map_err(|err| AppError::BadRequest(format!("Filter evaluation failed: {err}")))?;
    let now = Utc::now();
    let meta = WebhookDeliveryMeta {
        trigger_slug: webhook.slug.as_str().to_owned(),
        received_at: now.to_rfc3339(),
        delivery_id: Uuid::nil().to_string(),
        idempotency_key: "dry-run".into(),
    };
    let projected = project_webhook_input(&webhook.input_projection, sample_payload, &meta)
        .map_err(|err| AppError::BadRequest(format!("Input projection failed: {err}")))?;
    let projected_input_preview = sanitize_json_preview(&projected, 4096);

    // Read-only transaction: load binding via `binding_rows::read_binding_at` and validate
    // through `bundle.compiled().validate_input(&projected)` (matching real admission!).
    let mut conn = p.pool.acquire().await?;
    let binding = super::binding_rows::read_binding_at(
        &mut conn,
        scope.company_id,
        webhook.workflow_binding_id,
        None,
    )
    .await?;
    let Some(binding) = binding else {
        return Ok(WebhookDryRunResult {
            binding_active: false,
            version_selectable: false,
            filter_matched,
            projected_input_preview,
            schema_valid: false,
            schema_error: Some("Target workflow binding no longer exists".into()),
        });
    };

    let version_id = binding
        .configuration
        .bundle()
        .compiled()
        .graph()
        .definition()
        .version_id;
    let version_selectable =
        super::definitions::selectable_version_on(&mut conn, scope.company_id, version_id)
            .await?
            .is_some();

    let (schema_valid, schema_error) = match binding
        .configuration
        .bundle()
        .compiled()
        .validate_input(&projected)
    {
        Ok(()) => (true, None),
        Err(diag) => (false, Some(diag.message.into_string())),
    };

    Ok(WebhookDryRunResult {
        binding_active: binding.active,
        version_selectable,
        filter_matched,
        projected_input_preview,
        schema_valid,
        schema_error,
    })
}

/// The author-facing outcome of a failed dry-run fetch (finding 03 #17). Every failure is logged
/// with the watcher id; the page shows the adapter's own explanation of a refusal and only a fixed
/// line for a transient failure.
fn dry_run_fetch_error(
    watcher_id: ChangeWatcherId,
    error: crate::application::workflow::change_watch::ChangeWatchFetchError,
) -> AppError {
    use crate::application::workflow::change_watch::ChangeWatchFetchError;
    tracing::warn!(watcher_id = %watcher_id.as_uuid(), %error, "watcher dry-run fetch failed");
    AppError::BadRequest(match error {
        // These carry only text the watcher adapters write themselves (a refused operation, a
        // sandbox company, an upstream status), which tells the author what to change.
        ChangeWatchFetchError::AuthExpired(_)
        | ChangeWatchFetchError::RateLimited { .. }
        | ChangeWatchFetchError::PermanentConfig(_) => format!("Dry-run fetch failed: {error}"),
        // A transient failure can carry transport or database text; the log keeps it.
        ChangeWatchFetchError::Transient(_) => "The upstream could not be reached".into(),
        ChangeWatchFetchError::Cancelled => "The dry run was cancelled".into(),
    })
}

/// Safe zero-mutation watcher dry-run evaluator (`ET-P04-D2`).
///
/// Authorizes the watcher within `scope`, fetches live read-only upstream data via
/// [`PostgresChangeWatchFetcher::fetch_dry_run`] (enforcing sandbox wall, post-DNS reload, MCP
/// `discover`+`close`, and vault custody without acquiring a lease), reads `watch_seen_items`
/// read-only, runs the exact [`crate::application::workflow::change_diff`] engine in memory, and
/// performs ZERO database writes.
pub async fn dry_run_watcher_with_fetcher(
    persistence: &PostgresPersistence,
    fetcher: &PostgresChangeWatchFetcher,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
    cancel: &CancellationToken,
) -> AppResult<WatcherDryRunResult> {
    let mut db = persistence.pool().acquire().await?;
    super::super::super::company::sandbox::require_live_credentials_on(
        &mut db,
        scope.company_id.as_uuid(),
    )
    .await?;
    drop(db);
    let watcher = persistence
        .fetch_authorized_watcher(scope, watcher_id)
        .await?;

    let (last_snapshot_digest, cursor_value, source_watermark): (
        Option<Vec<u8>>,
        Option<String>,
        Option<DateTime<Utc>>,
    ) = sqlx::query_as(
        "SELECT last_snapshot_digest, cursor_value, source_watermark_at \
         FROM workflow_change_watchers \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .fetch_one(persistence.pool())
    .await?;

    let diff_config = parse_watch_diff_config(
        watcher.diff_mode,
        &watcher.diff_config,
        &watcher.query_template_json,
    )
    .map_err(|err| AppError::BadRequest(format!("Invalid watcher diff_config: {err}")))?;

    let now = Utc::now();
    let template_ctx = WatchTemplateContext {
        now_utc: now,
        timezone: watcher.timezone,
        source_watermark,
        cursor: cursor_value.as_deref(),
    };
    let resolved_query = resolve_watch_query(&watcher.query_template_json, &template_ctx)
        .map_err(|err| AppError::BadRequest(format!("Invalid query template: {err}")))?;
    let resolved_query_preview = sanitize_json_preview(&resolved_query.values, 1024);

    let payload = fetcher
        .fetch_dry_run(scope.company_id, watcher_id, resolved_query, cancel)
        .await
        .map_err(|error| dry_run_fetch_error(watcher_id, error))?;

    let synthetic_poll_id = Uuid::nil();
    match diff_config {
        WatchDiffConfig::WholeSnapshotHash {
            ignore_paths,
            cursor_path,
        } => {
            let prev_digest: Option<[u8; 32]> = last_snapshot_digest
                .as_deref()
                .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok());
            let outcome = diff_whole_snapshot(
                &payload,
                &ignore_paths,
                cursor_path.as_deref(),
                prev_digest,
                watcher.baseline_seeded_at.is_some(),
                watcher.seed_without_firing,
                watcher.emit_on_no_change,
            )
            .map_err(|err| AppError::BadRequest(format!("Snapshot diff failed: {err}")))?;
            let (outcome_label, sample_input) = match outcome {
                SnapshotDiffOutcome::BaselineSeeded { digest, .. } => (
                    "baseline_seeded (0 runs)".to_owned(),
                    json!({
                        "note": "First poll would seed baseline without starting a workflow run",
                        "snapshot_digest": encode_digest_hex(&digest),
                    }),
                ),
                SnapshotDiffOutcome::NoChange { digest, .. } => (
                    "no_change (0 runs)".to_owned(),
                    json!({
                        "note": "Snapshot matches previous digest; 0 runs would be started",
                        "snapshot_digest": encode_digest_hex(&digest),
                    }),
                ),
                SnapshotDiffOutcome::Heartbeat { digest, .. } => (
                    "heartbeat (1 run)".to_owned(),
                    build_snapshot_workflow_input(
                        watcher.slug.as_str(),
                        synthetic_poll_id,
                        now,
                        digest,
                        false,
                        &payload,
                    ),
                ),
                SnapshotDiffOutcome::Changed { digest, .. } => (
                    "changed (1 run)".to_owned(),
                    build_snapshot_workflow_input(
                        watcher.slug.as_str(),
                        synthetic_poll_id,
                        now,
                        digest,
                        true,
                        &payload,
                    ),
                ),
            };
            Ok(WatcherDryRunResult {
                binding_active: watcher.binding_active,
                outcome_label,
                items_fetched: 1,
                added_keys: Vec::new(),
                updated_keys: Vec::new(),
                removed_keys: Vec::new(),
                sample_input_preview: sanitize_json_preview(&sample_input, 4096),
                resolved_query_preview,
            })
        }
        WatchDiffConfig::ItemCollection(cfg) => {
            let items = extract_collection_items(&payload, &cfg)
                .map_err(|err| AppError::BadRequest(format!("Item extraction failed: {err}")))?;
            let next_cursor = extract_cursor(&payload, cfg.cursor_path.as_deref())
                .map_err(|err| AppError::BadRequest(format!("Cursor extraction failed: {err}")))?;
            let existing = if cfg.track_removals {
                persistence
                    .load_all_seen_items_bounded(
                        scope.company_id,
                        watcher_id,
                        MAX_TRACKED_REMOVAL_ITEMS,
                    )
                    .await?
            } else {
                let keys: Vec<String> = items.iter().map(|i| i.item_key.clone()).collect();
                persistence
                    .load_seen_items_for_keys(scope.company_id, watcher_id, &keys)
                    .await?
            };

            let diff = diff_item_collection(
                items,
                &cfg,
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
                    ..
                } => Ok(WatcherDryRunResult {
                    binding_active: watcher.binding_active,
                    outcome_label: format!(
                        "baseline_seeded ({items_fetched} items would be seeded, 0 runs)"
                    ),
                    items_fetched,
                    added_keys: upsert_items
                        .iter()
                        .take(25)
                        .map(|i| i.item_key.clone())
                        .collect(),
                    updated_keys: Vec::new(),
                    removed_keys: Vec::new(),
                    sample_input_preview: sanitize_json_preview(
                        &json!({"note": "Baseline seed admits 0 runs", "items_fetched": items_fetched}),
                        2048,
                    ),
                    resolved_query_preview,
                }),
                ItemCollectionDiffOutcome::NoChange { items_fetched, .. } => {
                    Ok(WatcherDryRunResult {
                        binding_active: watcher.binding_active,
                        outcome_label: format!("no_change ({items_fetched} items checked, 0 runs)"),
                        items_fetched,
                        added_keys: Vec::new(),
                        updated_keys: Vec::new(),
                        removed_keys: Vec::new(),
                        sample_input_preview: sanitize_json_preview(
                            &json!({"note": "All fetched items match remembered digests; 0 runs"}),
                            2048,
                        ),
                        resolved_query_preview,
                    })
                }
                ItemCollectionDiffOutcome::Heartbeat { items_fetched, .. } => {
                    let sample = build_batched_collection_input(
                        watcher.slug.as_str(),
                        synthetic_poll_id,
                        now,
                        &[],
                        &[],
                        &[],
                    );
                    Ok(WatcherDryRunResult {
                        binding_active: watcher.binding_active,
                        outcome_label: format!("heartbeat ({items_fetched} items checked, 1 run)"),
                        items_fetched,
                        added_keys: Vec::new(),
                        updated_keys: Vec::new(),
                        removed_keys: Vec::new(),
                        sample_input_preview: sanitize_json_preview(&sample, 4096),
                        resolved_query_preview,
                    })
                }
                ItemCollectionDiffOutcome::Changed {
                    items_fetched,
                    added,
                    updated,
                    removed,
                    ..
                } => {
                    let sample = build_batched_collection_input(
                        watcher.slug.as_str(),
                        synthetic_poll_id,
                        now,
                        &added,
                        &updated,
                        &removed,
                    );
                    Ok(WatcherDryRunResult {
                        binding_active: watcher.binding_active,
                        outcome_label: format!(
                            "changed (+{} / ~{} / -{})",
                            added.len(),
                            updated.len(),
                            removed.len()
                        ),
                        items_fetched,
                        added_keys: added.iter().take(25).map(|i| i.item_key.clone()).collect(),
                        updated_keys: updated
                            .iter()
                            .take(25)
                            .map(|i| i.item_key.clone())
                            .collect(),
                        removed_keys: removed.iter().take(25).cloned().collect(),
                        sample_input_preview: sanitize_json_preview(&sample, 4096),
                        resolved_query_preview,
                    })
                }
            }
        }
    }
}
