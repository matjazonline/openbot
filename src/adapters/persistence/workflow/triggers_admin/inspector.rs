//! What the authoring page lists: eligible bindings and operations, and each trigger's recent
//! deliveries, polls and seen items.

use super::*;

/// A binding a trigger may target: id, desk id, desk name, workflow title, active.
type EligibleBindingRow = (Uuid, Option<Uuid>, Option<String>, String, bool);

pub(super) async fn list_eligible_bindings(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
) -> AppResult<Vec<EligibleTriggerBinding>> {
    let rows: Vec<EligibleBindingRow> = sqlx::query_as(
        "SELECT binding.id, binding.channel_id, desk.name, \
                COALESCE(version.title, 'Workflow binding'), binding.active \
         FROM workflow_bindings AS binding \
         LEFT JOIN workflow_binding_revisions AS revision \
           ON revision.company_id = binding.company_id AND revision.binding_id = binding.id \
          AND revision.revision = binding.configuration_revision \
         LEFT JOIN workflow_versions AS version \
           ON version.company_id = revision.company_id AND version.id = revision.version_id \
         LEFT JOIN channels AS desk \
           ON desk.company_id = binding.company_id AND desk.id = binding.channel_id \
         LEFT JOIN departments AS dept \
           ON dept.company_id = desk.company_id AND dept.id = desk.department_id \
         WHERE binding.company_id = $1 \
           AND binding.principal_id IS NULL \
           AND binding.thread_id IS NULL \
           AND NOT EXISTS ( \
               SELECT 1 FROM native_mcp_brokers AS broker \
               WHERE broker.company_id = binding.company_id \
                 AND broker.workflow_binding_id = binding.id \
           ) \
           AND ( \
               ($3 AND binding.channel_id IS NULL) \
               OR (binding.channel_id = ANY($2) AND desk.kind <> 'room' AND dept.archived_at IS NULL) \
           ) \
         ORDER BY desk.name NULLS FIRST, version.title ASC, binding.id ASC \
         LIMIT 200",
    )
    .bind(scope.company_id.as_uuid())
    .bind(&scope.authorized_desk_ids)
    .bind(scope.allow_company_wide)
    .fetch_all(&p.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |(id, channel_id, desk_name, workflow_title, active)| EligibleTriggerBinding {
                binding_id: WorkflowBindingId::new(id),
                channel_id,
                desk_name,
                workflow_title,
                active,
            },
        )
        .collect())
}

pub(super) async fn list_read_only_operations(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
) -> AppResult<Vec<ReadOnlyOperationChoice>> {
    // Compute reachable unit IDs for the actor's authorized desks (or root unit if company admin).
    let mut choices = Vec::new();
    let http_rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT DISTINCT conn.slug, op.name, (conn.integration_grant_id IS NOT NULL) AS is_intg \
         FROM workflow_http_connections AS conn \
         JOIN workflow_http_operations AS op \
           ON op.company_id = conn.company_id AND op.connection_id = conn.id \
         LEFT JOIN http_connection_operations AS spec \
           ON spec.company_id = conn.company_id \
          AND spec.http_connection_id = conn.id \
          AND spec.operation_slug = op.name \
          AND spec.revoked_at IS NULL \
         WHERE conn.company_id = $1 AND conn.enabled = true \
           AND op.revoked_at IS NULL \
           AND op.approval_required = false \
           AND op.snapshot->'policy'->>'effect' = 'read' \
           AND (spec.operation_slug IS NULL OR (spec.read_only = true AND spec.requires_approval = false)) \
           AND ( \
               ($3 AND unit_reaches($1, (SELECT id FROM departments WHERE company_id = $1 AND is_root), conn.unit_id)) \
               OR EXISTS ( \
                   SELECT 1 FROM channels AS desk \
                   WHERE desk.company_id = $1 AND desk.id = ANY($2) \
                     AND desk.department_id IS NOT NULL \
                     AND unit_reaches($1, desk.department_id, conn.unit_id) \
               ) \
           ) \
         ORDER BY conn.slug ASC, op.name ASC \
         LIMIT 200",
    )
    .bind(scope.company_id.as_uuid())
    .bind(&scope.authorized_desk_ids)
    .bind(scope.allow_company_wide)
    .fetch_all(&p.pool)
    .await?;

    for (connection_slug, operation_name, is_integration_backed) in http_rows {
        let summary = if is_integration_backed {
            format!("HTTP (connected app): {connection_slug} / {operation_name}")
        } else {
            format!("HTTP: {connection_slug} / {operation_name}")
        };
        choices.push(ReadOnlyOperationChoice {
            source_kind: if is_integration_backed {
                ChangeWatchSourceKind::ConnectedAppEvent
            } else {
                ChangeWatchSourceKind::HttpOperation
            },
            connection_slug,
            operation_name,
            is_integration_backed,
            summary,
        });
    }

    let mcp_rows: Vec<(String, String, bool)> = sqlx::query_as(
        "SELECT DISTINCT conn.slug, op.name, (conn.auth_type = 'integration') AS is_intg \
         FROM company_mcp_connections AS conn \
         JOIN workflow_mcp_operations AS op \
           ON op.company_id = conn.company_id AND op.connection_id = conn.id \
         WHERE conn.company_id = $1 AND conn.deleted_at IS NULL AND conn.enabled = true AND conn.google_app_id IS NULL \
           AND conn.unit_id IS NOT NULL \
           AND op.revoked_at IS NULL \
           AND op.approval_required = false \
           AND op.snapshot->'policy'->>'effect' = 'read' \
           AND ( \
               ($3 AND unit_reaches($1, (SELECT id FROM departments WHERE company_id = $1 AND is_root), conn.unit_id)) \
               OR EXISTS ( \
                   SELECT 1 FROM channels AS desk \
                   WHERE desk.company_id = $1 AND desk.id = ANY($2) \
                     AND desk.department_id IS NOT NULL \
                     AND unit_reaches($1, desk.department_id, conn.unit_id) \
               ) \
           ) \
         ORDER BY conn.slug ASC, op.name ASC \
         LIMIT 200",
    )
    .bind(scope.company_id.as_uuid())
    .bind(&scope.authorized_desk_ids)
    .bind(scope.allow_company_wide)
    .fetch_all(&p.pool)
    .await?;

    for (connection_slug, operation_name, is_integration_backed) in mcp_rows {
        let summary = if is_integration_backed {
            format!("MCP (connected app): {connection_slug} / {operation_name}")
        } else {
            format!("MCP: {connection_slug} / {operation_name}")
        };
        choices.push(ReadOnlyOperationChoice {
            source_kind: if is_integration_backed {
                ChangeWatchSourceKind::ConnectedAppEvent
            } else {
                ChangeWatchSourceKind::McpTool
            },
            connection_slug,
            operation_name,
            is_integration_backed,
            summary,
        });
    }

    Ok(choices)
}

pub(super) async fn list_recent_webhook_deliveries(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    trigger_id: WebhookTriggerId,
    limit: i64,
) -> AppResult<Vec<WebhookDeliveryInspectorRow>> {
    let _ = p.fetch_authorized_webhook(scope, trigger_id).await?;
    let capped = limit.clamp(1, MAX_TRIGGER_INSPECTOR_ROWS);
    #[derive(sqlx::FromRow)]
    struct DeliveryRow {
        id: Uuid,
        received_at: DateTime<Utc>,
        status: String,
        ignore_reason: Option<String>,
        last_error_class: Option<String>,
        last_error_detail: Option<String>,
        admitted_run_id: Option<Uuid>,
        payload_preview: String,
    }
    // Finding 03 #16: the list reads the preview stored at ingest, never the payloads.
    let rows: Vec<DeliveryRow> = sqlx::query_as(
        "SELECT id, received_at, status, ignore_reason, last_error_class, last_error_detail, \
                admitted_run_id, payload_preview \
         FROM workflow_webhook_deliveries \
         WHERE company_id = $1 AND trigger_id = $2 \
         ORDER BY received_at DESC, id DESC \
         LIMIT $3",
    )
    .bind(scope.company_id.as_uuid())
    .bind(trigger_id.as_uuid())
    .bind(capped)
    .fetch_all(&p.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| WebhookDeliveryInspectorRow {
            id: row.id,
            received_at: row.received_at,
            status: row.status,
            ignore_reason: row.ignore_reason,
            last_error_class: row.last_error_class,
            last_error_detail: row.last_error_detail,
            admitted_run_id: row.admitted_run_id,
            payload_preview: row.payload_preview,
        })
        .collect())
}

pub(super) async fn list_recent_watcher_polls(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
    limit: i64,
) -> AppResult<Vec<ChangeWatchPollInspectorRow>> {
    let _ = p.fetch_authorized_watcher(scope, watcher_id).await?;
    let capped = limit.clamp(1, MAX_TRIGGER_INSPECTOR_ROWS);
    #[derive(sqlx::FromRow)]
    struct PollRow {
        id: Uuid,
        polled_at: DateTime<Utc>,
        outcome: String,
        items_fetched: i32,
        added_count: i32,
        updated_count: i32,
        removed_count: i32,
        runs_admitted: i32,
        admitted_run_id: Option<Uuid>,
        refusal_code: Option<String>,
        error_detail: Option<String>,
    }
    let rows: Vec<PollRow> = sqlx::query_as(
        "SELECT id, polled_at, outcome, items_fetched, added_count, updated_count, \
                removed_count, runs_admitted, admitted_run_id, refusal_code, error_detail \
         FROM workflow_change_watch_polls \
         WHERE company_id = $1 AND watcher_id = $2 \
         ORDER BY polled_at DESC, id DESC \
         LIMIT $3",
    )
    .bind(scope.company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .bind(capped)
    .fetch_all(&p.pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let outcome: WatchPollOutcome = row
                .outcome
                .parse()
                .map_err(|_| AppError::Database("Invalid watcher poll outcome".into()))?;
            Ok(ChangeWatchPollInspectorRow {
                id: row.id,
                polled_at: row.polled_at,
                outcome,
                items_fetched: row.items_fetched,
                added_count: row.added_count,
                updated_count: row.updated_count,
                removed_count: row.removed_count,
                runs_admitted: row.runs_admitted,
                admitted_run_id: row.admitted_run_id,
                refusal_code: row.refusal_code,
                error_detail: row.error_detail,
            })
        })
        .collect()
}

pub(super) async fn list_watcher_seen_items(
    p: &PostgresPersistence,
    scope: &TriggerAuthoringScope,
    watcher_id: ChangeWatcherId,
    limit: i64,
) -> AppResult<Vec<WatchSeenItemRow>> {
    let _ = p.fetch_authorized_watcher(scope, watcher_id).await?;
    let capped = limit.clamp(1, MAX_TRIGGER_INSPECTOR_ROWS);
    #[derive(sqlx::FromRow)]
    struct SeenItemDbRow {
        item_key: String,
        status: String,
        skipped_by_run_id: Option<Uuid>,
        first_seen_at: DateTime<Utc>,
        last_seen_at: DateTime<Utc>,
    }
    let rows: Vec<SeenItemDbRow> = sqlx::query_as(
        "SELECT item_key, status, skipped_by_run_id, first_seen_at, last_seen_at \
         FROM watch_seen_items \
         WHERE company_id = $1 AND watcher_id = $2 \
         ORDER BY (status = 'skipped') DESC, last_seen_at DESC, item_key ASC \
         LIMIT $3",
    )
    .bind(scope.company_id.as_uuid())
    .bind(watcher_id.as_uuid())
    .bind(capped)
    .fetch_all(&p.pool)
    .await?;

    rows.into_iter()
        .map(|row| {
            let status: WatchSeenItemStatus = row
                .status
                .parse()
                .map_err(|_| AppError::Database("Invalid watch_seen_items.status".into()))?;
            Ok(WatchSeenItemRow {
                item_key: row.item_key,
                status,
                skipped_by_run_id: row.skipped_by_run_id,
                first_seen_at: row.first_seen_at,
                last_seen_at: row.last_seen_at,
            })
        })
        .collect()
}
