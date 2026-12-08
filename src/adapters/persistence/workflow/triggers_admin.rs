//! PostgreSQL implementation of [`ExternalTriggersAdminStore`] (`ET-P04-D1`, `ET-P04-D2`).
//!
//! Enforces per-unit authorization scope (`TriggerAuthoringScope`), strict secret-free read DTOs,
//! DB CHECK-safe toggles, fail-closed sensitive-key scrubbing + `redact_json` on payload previews,
//! and zero-mutation webhook/watcher dry-run evaluation.

use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;
use crate::adapters::persistence::credentials::{CredentialContext, WebhookSecretSlot};
use crate::adapters::persistence::workflow::webhook_deliveries::generate_webhook_secret;
use crate::adapters::redaction::redact_json;
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::workflow::change_diff::{
    ItemCollectionDiffOutcome, SnapshotDiffOutcome, build_batched_collection_input,
    build_snapshot_workflow_input, diff_item_collection, diff_whole_snapshot,
    extract_collection_items, extract_cursor,
};
use crate::application::workflow::change_watch::ChangeWatchQueue;
use crate::application::workflow::triggers_admin::{
    ChangeWatchPollInspectorRow, ChangeWatcherView, CreateChangeWatcherInput,
    CreateWebhookTriggerInput, CreatedWebhookTrigger, EligibleTriggerBinding,
    ExternalTriggersAdminStore, MAX_DRY_RUN_HEADERS_BYTES, MAX_DRY_RUN_PAYLOAD_BYTES,
    MAX_TRIGGER_INSPECTOR_ROWS, ReadOnlyOperationChoice, RotatedWebhookSecret,
    TriggerAuthoringScope, WatchSeenItemRow, WatcherDryRunResult, WebhookDeliveryInspectorRow,
    WebhookDryRunResult, WebhookTriggerView,
};
use crate::application::workflow::webhook_trigger::WebhookSecretManager;
use crate::domain::workflow::change_watch::{
    MAX_TRACKED_REMOVAL_ITEMS, WatchDiffConfig, WatchPollOutcome, WatchSeenItemStatus,
    WatchTemplateContext, parse_watch_diff_config, resolve_query_template,
};
use crate::domain::workflow::webhook_filter::{
    WebhookDeliveryMeta, evaluate_filter_rules, parse_filter_rules, project_webhook_input,
};
use crate::domain::workflow::{
    ChangeWatchSourceKind, ChangeWatcherId, CompanyId, TriggerConnectionSlug, TriggerOperationName,
    TriggerSlug, WebhookTriggerId, WorkflowBindingId,
};

const MAX_PREVIEW_BYTES: usize = 512;
const MAX_SCRUB_DEPTH: usize = 32;

fn generate_endpoint_key() -> AppResult<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::Internal("Failed to generate webhook endpoint key".into()))?;
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    Ok(format!("whk_{encoded}"))
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "secret",
        "token",
        "password",
        "passwd",
        "authorization",
        "api_key",
        "apikey",
        "signature",
        "private_key",
        "access_token",
        "refresh_token",
        "client_secret",
        "webhook_secret",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn scrub_sensitive_keys(value: &mut Value, depth: usize) {
    if depth >= MAX_SCRUB_DEPTH {
        *value = Value::String("[redacted]".into());
        return;
    }
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key(k) {
                    *v = Value::String("[redacted]".into());
                } else {
                    scrub_sensitive_keys(v, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                scrub_sensitive_keys(item, depth + 1);
            }
        }
        _ => {}
    }
}

fn encode_digest_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let ellipsis = '…';
    let ellipsis_len = ellipsis.len_utf8();
    if max_bytes < ellipsis_len {
        let mut end = max_bytes;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        return input[..end].to_owned();
    }
    let mut end = max_bytes - ellipsis_len;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + ellipsis_len);
    out.push_str(&input[..end]);
    out.push(ellipsis);
    out
}

/// Run `#[must_use] redact_json` (fail-closed to `"[redacted payload]"` on failure), scrub
/// sensitive keys with bounded recursion depth (`MAX_SCRUB_DEPTH = 32`), and truncate on a UTF-8
/// char boundary so the serialized preview is strictly `<= max_bytes`.
pub(crate) fn sanitize_json_preview(value: &Value, max_bytes: usize) -> String {
    let mut scrubbed = value.clone();
    if !redact_json(&mut scrubbed, None) {
        return "[redacted payload]".into();
    }
    scrub_sensitive_keys(&mut scrubbed, 0);
    match serde_json::to_string(&scrubbed) {
        Ok(text) => truncate_utf8(&text, max_bytes),
        Err(_) => "[redacted payload]".into(),
    }
}

fn sanitize_raw_payload_preview(raw: &[u8]) -> String {
    let Ok(text) = std::str::from_utf8(raw) else {
        return "[redacted payload]".into();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(text) else {
        return "[redacted payload]".into();
    };
    sanitize_json_preview(&parsed, MAX_PREVIEW_BYTES)
}

#[derive(sqlx::FromRow)]
struct WebhookRow {
    id: Uuid,
    company_id: Uuid,
    channel_id: Option<Uuid>,
    desk_name: Option<String>,
    workflow_binding_id: Uuid,
    workflow_title: String,
    binding_active: bool,
    slug: String,
    endpoint_key: String,
    verifier_kind: String,
    verifier_config: Value,
    filter_rules: Value,
    input_mapping: Value,
    idempotency_key_path: Option<String>,
    max_payload_bytes: i32,
    max_runs_per_minute: i32,
    has_primary_secret: bool,
    has_secondary_secret: bool,
    secondary_expires_at: Option<DateTime<Utc>>,
    status: String,
    last_fired_at: Option<DateTime<Utc>>,
    last_refused_at: Option<DateTime<Utc>>,
    last_refusal_code: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<WebhookRow> for WebhookTriggerView {
    type Error = AppError;

    fn try_from(row: WebhookRow) -> AppResult<Self> {
        Ok(Self {
            id: WebhookTriggerId::new(row.id),
            company_id: CompanyId::new(row.company_id),
            channel_id: row.channel_id,
            desk_name: row.desk_name,
            workflow_binding_id: WorkflowBindingId::new(row.workflow_binding_id),
            workflow_title: row.workflow_title,
            binding_active: row.binding_active,
            slug: TriggerSlug::parse(row.slug)
                .map_err(|_| AppError::Database("Invalid webhook slug".into()))?,
            endpoint_key: row.endpoint_key,
            verifier_kind: row
                .verifier_kind
                .parse()
                .map_err(|_| AppError::Database("Invalid webhook verifier_kind".into()))?,
            verifier_config: row.verifier_config,
            filter_rules: row.filter_rules,
            input_projection: row.input_mapping,
            idempotency_key_path: row.idempotency_key_path,
            max_payload_bytes: row.max_payload_bytes,
            max_runs_per_minute: row.max_runs_per_minute,
            has_primary_secret: row.has_primary_secret,
            has_secondary_secret: row.has_secondary_secret,
            secondary_expires_at: row.secondary_expires_at,
            status: row
                .status
                .parse()
                .map_err(|_| AppError::Database("Invalid webhook status".into()))?,
            last_fired_at: row.last_fired_at,
            last_refused_at: row.last_refused_at,
            last_refusal_code: row.last_refusal_code,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct WatcherRow {
    id: Uuid,
    company_id: Uuid,
    channel_id: Option<Uuid>,
    desk_name: Option<String>,
    workflow_binding_id: Uuid,
    workflow_title: String,
    binding_active: bool,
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
    watched_items_count: i64,
    skipped_items_count: i64,
    max_runs_per_poll: i32,
    max_seen_items: i32,
    retention_days: i32,
    status: String,
    last_checked_at: Option<DateTime<Utc>>,
    next_check_at: DateTime<Utc>,
    last_fired_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    consecutive_failures: i32,
    consecutive_auth_failures: i32,
    last_refused_at: Option<DateTime<Utc>>,
    last_refusal_code: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<WatcherRow> for ChangeWatcherView {
    type Error = AppError;

    fn try_from(row: WatcherRow) -> AppResult<Self> {
        Ok(Self {
            id: ChangeWatcherId::new(row.id),
            company_id: CompanyId::new(row.company_id),
            channel_id: row.channel_id,
            desk_name: row.desk_name,
            workflow_binding_id: WorkflowBindingId::new(row.workflow_binding_id),
            workflow_title: row.workflow_title,
            binding_active: row.binding_active,
            slug: TriggerSlug::parse(row.slug)
                .map_err(|_| AppError::Database("Invalid watcher slug".into()))?,
            source_kind: row
                .source_kind
                .parse()
                .map_err(|_| AppError::Database("Invalid watcher source_kind".into()))?,
            connection_slug: TriggerConnectionSlug::parse(row.connection_slug)
                .map_err(|_| AppError::Database("Invalid watcher connection_slug".into()))?,
            operation_name: TriggerOperationName::parse(row.operation_name)
                .map_err(|_| AppError::Database("Invalid watcher operation_name".into()))?,
            query_template_json: row.query_template_json,
            timezone: row
                .timezone
                .parse()
                .map_err(|_| AppError::Database("Invalid watcher timezone".into()))?,
            check_interval_seconds: row.check_interval_seconds,
            diff_mode: row
                .diff_mode
                .parse()
                .map_err(|_| AppError::Database("Invalid watcher diff_mode".into()))?,
            diff_config: row.diff_config,
            seed_without_firing: row.seed_without_firing,
            emit_on_no_change: row.emit_on_no_change,
            baseline_seeded_at: row.baseline_seeded_at,
            watched_items_count: row.watched_items_count,
            skipped_items_count: row.skipped_items_count,
            max_runs_per_poll: row.max_runs_per_poll,
            max_seen_items: row.max_seen_items,
            retention_days: row.retention_days,
            status: row
                .status
                .parse()
                .map_err(|_| AppError::Database("Invalid watcher status".into()))?,
            last_checked_at: row.last_checked_at,
            next_check_at: row.next_check_at,
            last_changed_at: row.last_fired_at,
            last_error: row.last_error,
            consecutive_failures: row.consecutive_failures,
            consecutive_auth_failures: row.consecutive_auth_failures,
            last_refused_at: row.last_refused_at,
            last_refusal_code: row.last_refusal_code,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

const SELECT_WEBHOOK_SQL: &str = "\
SELECT webhook.id, webhook.company_id, webhook.channel_id, \
       desk.name AS desk_name, \
       webhook.workflow_binding_id, \
       COALESCE(version.title, 'Workflow binding') AS workflow_title, \
       binding.active AS binding_active, \
       webhook.slug, webhook.endpoint_key, webhook.verifier_kind, webhook.verifier_config, \
       webhook.filter_rules, webhook.input_mapping, webhook.idempotency_key_path, \
       webhook.max_payload_bytes, webhook.max_runs_per_minute, \
       (webhook.encrypted_primary_secret IS NOT NULL) AS has_primary_secret, \
       (webhook.encrypted_secondary_secret IS NOT NULL \
        AND webhook.secondary_expires_at > clock_timestamp()) AS has_secondary_secret, \
       CASE WHEN webhook.encrypted_secondary_secret IS NOT NULL \
             AND webhook.secondary_expires_at > clock_timestamp() \
            THEN webhook.secondary_expires_at ELSE NULL END AS secondary_expires_at, \
       webhook.status, webhook.last_fired_at, webhook.last_refused_at, webhook.last_refusal_code, \
       webhook.created_at, webhook.updated_at \
FROM workflow_webhook_triggers AS webhook \
JOIN workflow_bindings AS binding \
  ON binding.company_id = webhook.company_id AND binding.id = webhook.workflow_binding_id \
LEFT JOIN workflow_binding_revisions AS revision \
  ON revision.company_id = binding.company_id AND revision.binding_id = binding.id \
 AND revision.revision = binding.configuration_revision \
LEFT JOIN workflow_versions AS version \
  ON version.company_id = revision.company_id AND version.id = revision.version_id \
LEFT JOIN channels AS desk \
  ON desk.company_id = webhook.company_id AND desk.id = webhook.channel_id";

const SELECT_WATCHER_SQL: &str = "\
SELECT watcher.id, watcher.company_id, watcher.channel_id, \
       desk.name AS desk_name, \
       watcher.workflow_binding_id, \
       COALESCE(version.title, 'Workflow binding') AS workflow_title, \
       binding.active AS binding_active, \
       watcher.slug, watcher.source_kind, watcher.connection_slug, watcher.operation_name, \
       watcher.query_template_json, watcher.timezone, watcher.check_interval_seconds, \
       watcher.diff_mode, watcher.diff_config, watcher.seed_without_firing, \
       watcher.emit_on_no_change, watcher.baseline_seeded_at, \
       (SELECT COUNT(*) FROM watch_seen_items AS item \
        WHERE item.company_id = watcher.company_id AND item.watcher_id = watcher.id) AS watched_items_count, \
       (SELECT COUNT(*) FROM watch_seen_items AS item \
        WHERE item.company_id = watcher.company_id AND item.watcher_id = watcher.id \
          AND item.status = 'skipped') AS skipped_items_count, \
       watcher.max_runs_per_poll, watcher.max_seen_items, watcher.retention_days, \
       watcher.status, watcher.last_checked_at, watcher.next_check_at, watcher.last_fired_at, \
       watcher.last_error, watcher.consecutive_failures, watcher.consecutive_auth_failures, \
       watcher.last_refused_at, watcher.last_refusal_code, \
       watcher.created_at, watcher.updated_at \
FROM workflow_change_watchers AS watcher \
JOIN workflow_bindings AS binding \
  ON binding.company_id = watcher.company_id AND binding.id = watcher.workflow_binding_id \
LEFT JOIN workflow_binding_revisions AS revision \
  ON revision.company_id = binding.company_id AND revision.binding_id = binding.id \
 AND revision.revision = binding.configuration_revision \
LEFT JOIN workflow_versions AS version \
  ON version.company_id = revision.company_id AND version.id = revision.version_id \
LEFT JOIN channels AS desk \
  ON desk.company_id = watcher.company_id AND desk.id = watcher.channel_id";

impl PostgresPersistence {
    /// Verify the binding exists in `scope.company_id`, excludes principal/thread/broker/room/archived
    /// bindings, and belongs to the actor's authorized desk or company-wide scope (`F1`, `F2`).
    async fn resolve_authorized_binding_channel_on(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        scope: &TriggerAuthoringScope,
        binding_id: WorkflowBindingId,
    ) -> AppResult<Option<Uuid>> {
        let row: Option<(Option<Uuid>,)> = sqlx::query_as(
            "SELECT binding.channel_id \
             FROM workflow_bindings AS binding \
             LEFT JOIN channels AS desk \
               ON desk.company_id = binding.company_id AND desk.id = binding.channel_id \
             LEFT JOIN departments AS dept \
               ON dept.company_id = desk.company_id AND dept.id = desk.department_id \
             WHERE binding.company_id = $1 AND binding.id = $2 \
               AND binding.principal_id IS NULL \
               AND binding.thread_id IS NULL \
               AND NOT EXISTS ( \
                   SELECT 1 FROM native_mcp_brokers AS broker \
                   WHERE broker.company_id = binding.company_id \
                     AND broker.workflow_binding_id = binding.id \
               ) \
               AND (binding.channel_id IS NULL \
                    OR (desk.id IS NOT NULL AND desk.kind <> 'room' AND dept.archived_at IS NULL))",
        )
        .bind(scope.company_id.as_uuid())
        .bind(binding_id.as_uuid())
        .fetch_optional(&mut **tx)
        .await?;
        let Some((channel_id,)) = row else {
            return Err(AppError::NotFound(
                "Eligible workflow binding not found".into(),
            ));
        };
        if !scope.allows_channel(channel_id) {
            return Err(AppError::NotFound(
                "Eligible workflow binding not found".into(),
            ));
        }
        Ok(channel_id)
    }

    async fn fetch_authorized_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<WebhookTriggerView> {
        let sql = format!("{SELECT_WEBHOOK_SQL} WHERE webhook.company_id = $1 AND webhook.id = $2");
        let row: Option<WebhookRow> = sqlx::query_as(&sql)
            .bind(scope.company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Err(AppError::NotFound("Webhook trigger not found".into()));
        };
        if !scope.allows_channel(row.channel_id) {
            return Err(AppError::NotFound("Webhook trigger not found".into()));
        }
        row.try_into()
    }

    async fn fetch_authorized_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<ChangeWatcherView> {
        let sql = format!("{SELECT_WATCHER_SQL} WHERE watcher.company_id = $1 AND watcher.id = $2");
        let row: Option<WatcherRow> = sqlx::query_as(&sql)
            .bind(scope.company_id.as_uuid())
            .bind(watcher_id.as_uuid())
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else {
            return Err(AppError::NotFound("Change-watcher not found".into()));
        };
        if !scope.allows_channel(row.channel_id) {
            return Err(AppError::NotFound("Change-watcher not found".into()));
        }
        row.try_into()
    }

    async fn verify_read_only_operation_on(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        company_id: CompanyId,
        channel_id: Option<Uuid>,
        source_kind: ChangeWatchSourceKind,
        connection_slug: &str,
        operation_name: &str,
    ) -> AppResult<()> {
        let assoc = match channel_id {
            Some(desk) => RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            None => RelatedAssociation::Company,
        };
        let reach = super::resources::association_reach_on(tx, company_id, assoc).await?;
        let reach_id = reach.map(|d| d.as_uuid());

        let check_http = async |tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
                                require_integration: bool|
               -> AppResult<bool> {
            let found: Option<(bool,)> = sqlx::query_as(
                "SELECT (conn.integration_grant_id IS NOT NULL) AS is_intg \
                 FROM workflow_http_connections AS conn \
                 JOIN workflow_http_operations AS op \
                   ON op.company_id = conn.company_id AND op.connection_id = conn.id \
                 LEFT JOIN http_connection_operations AS spec \
                   ON spec.company_id = conn.company_id \
                  AND spec.http_connection_id = conn.id \
                  AND spec.operation_slug = op.name \
                  AND spec.revoked_at IS NULL \
                 WHERE conn.company_id = $1 AND conn.slug = $2 AND conn.enabled = true \
                   AND op.name = $3 AND op.revoked_at IS NULL \
                   AND op.approval_required = false \
                   AND op.snapshot->'policy'->>'effect' = 'read' \
                   AND (spec.operation_slug IS NULL OR (spec.read_only = true AND spec.requires_approval = false)) \
                   AND unit_reaches($1, COALESCE($4, (SELECT id FROM departments WHERE company_id = $1 AND is_root)), conn.unit_id)",
            )
            .bind(company_id.as_uuid())
            .bind(connection_slug)
            .bind(operation_name)
            .bind(reach_id)
            .fetch_optional(&mut **tx)
            .await?;
            Ok(match found {
                Some((is_intg,)) => !require_integration || is_intg,
                None => false,
            })
        };

        let check_mcp = async |tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
                               require_integration: bool|
               -> AppResult<bool> {
            let found: Option<(bool,)> = sqlx::query_as(
                "SELECT (conn.auth_type = 'integration') AS is_intg \
                 FROM company_mcp_connections AS conn \
                 JOIN workflow_mcp_operations AS op \
                   ON op.company_id = conn.company_id AND op.connection_id = conn.id \
                 WHERE conn.company_id = $1 AND conn.slug = $2 \
                   AND conn.deleted_at IS NULL AND conn.enabled = true \
                   AND conn.unit_id IS NOT NULL \
                   AND op.name = $3 AND op.revoked_at IS NULL \
                   AND op.approval_required = false \
                   AND op.snapshot->'policy'->>'effect' = 'read' \
                   AND unit_reaches($1, COALESCE($4, (SELECT id FROM departments WHERE company_id = $1 AND is_root)), conn.unit_id)",
            )
            .bind(company_id.as_uuid())
            .bind(connection_slug)
            .bind(operation_name)
            .bind(reach_id)
            .fetch_optional(&mut **tx)
            .await?;
            Ok(match found {
                Some((is_intg,)) => !require_integration || is_intg,
                None => false,
            })
        };

        let ok = match source_kind {
            ChangeWatchSourceKind::HttpOperation => check_http(tx, false).await?,
            ChangeWatchSourceKind::McpTool => check_mcp(tx, false).await?,
            ChangeWatchSourceKind::ConnectedAppEvent => {
                check_http(tx, true).await? || check_mcp(tx, true).await?
            }
        };
        if !ok {
            return Err(AppError::BadRequest(
                "Selected connection and operation must be an enabled, reachable, read-only non-approval operation"
                    .into(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl ExternalTriggersAdminStore for PostgresPersistence {
    async fn list_eligible_bindings(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<EligibleTriggerBinding>> {
        let rows: Vec<(Uuid, Option<Uuid>, Option<String>, String, bool)> = sqlx::query_as(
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
        .fetch_all(&self.pool)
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

    async fn list_read_only_operations(
        &self,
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
        .fetch_all(&self.pool)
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
             WHERE conn.company_id = $1 AND conn.deleted_at IS NULL AND conn.enabled = true \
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
        .fetch_all(&self.pool)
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

    async fn list_webhooks(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<WebhookTriggerView>> {
        let sql = format!(
            "{SELECT_WEBHOOK_SQL} \
             WHERE webhook.company_id = $1 \
               AND (($3 AND webhook.channel_id IS NULL) OR webhook.channel_id = ANY($2)) \
             ORDER BY webhook.created_at DESC, webhook.id DESC \
             LIMIT 200"
        );
        let rows: Vec<WebhookRow> = sqlx::query_as(&sql)
            .bind(scope.company_id.as_uuid())
            .bind(&scope.authorized_desk_ids)
            .bind(scope.allow_company_wide)
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn get_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<Option<WebhookTriggerView>> {
        match self.fetch_authorized_webhook(scope, trigger_id).await {
            Ok(view) => Ok(Some(view)),
            Err(AppError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    async fn create_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateWebhookTriggerInput,
    ) -> AppResult<CreatedWebhookTrigger> {
        if !(1..=600).contains(&input.max_runs_per_minute) {
            return Err(AppError::BadRequest(
                "Rate limit must be between 1 and 600 runs per minute".into(),
            ));
        }
        if !input.verifier_config.is_object() {
            return Err(AppError::BadRequest(
                "Verifier config must be a JSON object".into(),
            ));
        }
        parse_filter_rules(&input.filter_rules)
            .map_err(|err| AppError::BadRequest(format!("Invalid filter rules: {err}")))?;
        if !input.input_projection.is_object() {
            return Err(AppError::BadRequest(
                "Input mapping must be a JSON object".into(),
            ));
        }
        // Validate projection depth/paths against an empty sample object.
        let dummy_meta = WebhookDeliveryMeta {
            trigger_slug: input.slug.as_str().to_owned(),
            received_at: Utc::now().to_rfc3339(),
            delivery_id: Uuid::nil().to_string(),
            idempotency_key: "validate".into(),
        };
        project_webhook_input(&input.input_projection, &json!({}), &dummy_meta)
            .map_err(|err| AppError::BadRequest(format!("Invalid input mapping: {err}")))?;
        if let Some(path) = input.idempotency_key_path.as_deref()
            && (path.trim().is_empty() || path.len() > 256 || path.chars().any(char::is_control))
        {
            return Err(AppError::BadRequest("Invalid idempotency_key_path".into()));
        }

        let cipher = self.credential_cipher()?;
        let trigger_id = WebhookTriggerId::new(Uuid::new_v4());
        let endpoint_key = generate_endpoint_key()?;
        let plaintext_secret = generate_webhook_secret()?;
        let ctx = CredentialContext::workflow_webhook_trigger_secret(
            scope.company_id.as_uuid(),
            trigger_id.as_uuid(),
            WebhookSecretSlot::Primary,
        );
        let primary_envelope = cipher.seal_envelope(&ctx, &plaintext_secret)?;

        let mut tx = self.pool.begin().await?;
        let channel_id =
            Self::resolve_authorized_binding_channel_on(&mut tx, scope, input.workflow_binding_id)
                .await?;

        sqlx::query(
            "INSERT INTO workflow_webhook_triggers \
             (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
              verifier_config, encrypted_primary_secret, filter_rules, input_mapping, \
              idempotency_key_path, status, max_runs_per_minute) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'active', $13)",
        )
        .bind(trigger_id.as_uuid())
        .bind(scope.company_id.as_uuid())
        .bind(channel_id)
        .bind(input.workflow_binding_id.as_uuid())
        .bind(input.slug.as_str())
        .bind(&endpoint_key)
        .bind(input.verifier_kind.as_str())
        .bind(&input.verifier_config)
        .bind(&primary_envelope)
        .bind(&input.filter_rules)
        .bind(&input.input_projection)
        .bind(input.idempotency_key_path.as_deref())
        .bind(input.max_runs_per_minute)
        .execute(&mut *tx)
        .await
        .map_err(|err| match &err {
            sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
                AppError::Conflict("A webhook trigger with that slug already exists".into())
            }
            _ => AppError::from(err),
        })?;
        tx.commit().await?;

        let trigger = self.fetch_authorized_webhook(scope, trigger_id).await?;
        Ok(CreatedWebhookTrigger {
            trigger,
            plaintext_secret,
        })
    }

    async fn rotate_webhook_secret(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<RotatedWebhookSecret> {
        // Authorize per-unit scope BEFORE rotating secret!
        let _ = self.fetch_authorized_webhook(scope, trigger_id).await?;
        let plaintext_secret = self
            .mint_or_rotate_secret(scope.company_id, trigger_id, grace_window)
            .await?;
        let trigger = self.fetch_authorized_webhook(scope, trigger_id).await?;
        Ok(RotatedWebhookSecret {
            trigger,
            plaintext_secret,
        })
    }

    async fn toggle_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        activate: bool,
    ) -> AppResult<WebhookTriggerView> {
        let existing = self.fetch_authorized_webhook(scope, trigger_id).await?;
        if activate {
            if !existing.has_primary_secret {
                return Err(AppError::BadRequest(
                    "Generate or rotate a signing secret before activating this webhook".into(),
                ));
            }
            sqlx::query(
                "UPDATE workflow_webhook_triggers \
                 SET status = 'active', \
                     backoff_until = NULL, \
                     consecutive_failures = 0, \
                     last_error = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2 \
                   AND encrypted_primary_secret IS NOT NULL",
            )
            .bind(scope.company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .execute(&self.pool)
            .await?;
        } else {
            sqlx::query(
                "UPDATE workflow_webhook_triggers \
                 SET status = 'paused', \
                     backoff_until = NULL, \
                     updated_at = clock_timestamp() \
                 WHERE company_id = $1 AND id = $2",
            )
            .bind(scope.company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .execute(&self.pool)
            .await?;
        }
        self.fetch_authorized_webhook(scope, trigger_id).await
    }

    async fn delete_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()> {
        let _ = self.fetch_authorized_webhook(scope, trigger_id).await?;
        sqlx::query("DELETE FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2")
            .bind(scope.company_id.as_uuid())
            .bind(trigger_id.as_uuid())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list_recent_webhook_deliveries(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        limit: i64,
    ) -> AppResult<Vec<WebhookDeliveryInspectorRow>> {
        let _ = self.fetch_authorized_webhook(scope, trigger_id).await?;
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
            raw_payload: Vec<u8>,
        }
        let rows: Vec<DeliveryRow> = sqlx::query_as(
            "SELECT id, received_at, status, ignore_reason, last_error_class, last_error_detail, \
                    admitted_run_id, raw_payload \
             FROM workflow_webhook_deliveries \
             WHERE company_id = $1 AND trigger_id = $2 \
             ORDER BY received_at DESC, id DESC \
             LIMIT $3",
        )
        .bind(scope.company_id.as_uuid())
        .bind(trigger_id.as_uuid())
        .bind(capped)
        .fetch_all(&self.pool)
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
                payload_preview: sanitize_raw_payload_preview(&row.raw_payload),
            })
            .collect())
    }

    async fn dry_run_webhook(
        &self,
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

        let webhook = self.fetch_authorized_webhook(scope, trigger_id).await?;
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
        let mut conn = self.pool.acquire().await?;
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

    async fn list_watchers(
        &self,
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
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }

    async fn get_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<Option<ChangeWatcherView>> {
        match self.fetch_authorized_watcher(scope, watcher_id).await {
            Ok(view) => Ok(Some(view)),
            Err(AppError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    async fn create_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateChangeWatcherInput,
    ) -> AppResult<ChangeWatcherView> {
        if !(300..=86400).contains(&input.check_interval_seconds) {
            return Err(AppError::BadRequest(
                "Check interval must be between 300 seconds (5m) and 86400 seconds (24h)".into(),
            ));
        }
        if !(1..=100).contains(&input.max_runs_per_poll) {
            return Err(AppError::BadRequest(
                "max_runs_per_poll must be between 1 and 100".into(),
            ));
        }
        if !input.query_template_json.is_object() {
            return Err(AppError::BadRequest(
                "Query template must be a JSON object".into(),
            ));
        }
        parse_watch_diff_config(
            input.diff_mode,
            &input.diff_config,
            &input.query_template_json,
        )
        .map_err(|err| AppError::BadRequest(format!("Invalid diff configuration: {err}")))?;

        // Validate template tokens eagerly at save time using a synthetic context.
        let synthetic_ctx = WatchTemplateContext {
            now_utc: Utc::now(),
            timezone: input.timezone,
            last_checked_at: None,
            cursor: None,
        };
        resolve_query_template(&input.query_template_json, &synthetic_ctx)
            .map_err(|err| AppError::BadRequest(format!("Invalid query template: {err}")))?;

        let watcher_id = ChangeWatcherId::new(Uuid::new_v4());
        let mut tx = self.pool.begin().await?;
        let channel_id =
            Self::resolve_authorized_binding_channel_on(&mut tx, scope, input.workflow_binding_id)
                .await?;
        Self::verify_read_only_operation_on(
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

        self.fetch_authorized_watcher(scope, watcher_id).await
    }

    async fn toggle_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        activate: bool,
    ) -> AppResult<ChangeWatcherView> {
        let _ = self.fetch_authorized_watcher(scope, watcher_id).await?;
        if activate {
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
            .execute(&self.pool)
            .await?;
        } else {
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
            .execute(&self.pool)
            .await?;
        }
        self.fetch_authorized_watcher(scope, watcher_id).await
    }

    async fn delete_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<()> {
        let _ = self.fetch_authorized_watcher(scope, watcher_id).await?;
        sqlx::query("DELETE FROM workflow_change_watchers WHERE company_id = $1 AND id = $2")
            .bind(scope.company_id.as_uuid())
            .bind(watcher_id.as_uuid())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list_recent_watcher_polls(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<ChangeWatchPollInspectorRow>> {
        let _ = self.fetch_authorized_watcher(scope, watcher_id).await?;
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
        .fetch_all(&self.pool)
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

    async fn list_watcher_seen_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<WatchSeenItemRow>> {
        let _ = self.fetch_authorized_watcher(scope, watcher_id).await?;
        let capped = limit.clamp(1, MAX_TRIGGER_INSPECTOR_ROWS);
        let rows: Vec<(String, String, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
            "SELECT item_key, status, first_seen_at, last_seen_at \
             FROM watch_seen_items \
             WHERE company_id = $1 AND watcher_id = $2 \
             ORDER BY (status = 'skipped') DESC, last_seen_at DESC, item_key ASC \
             LIMIT $3",
        )
        .bind(scope.company_id.as_uuid())
        .bind(watcher_id.as_uuid())
        .bind(capped)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter()
            .map(|(item_key, status_raw, first_seen_at, last_seen_at)| {
                let status: WatchSeenItemStatus = status_raw
                    .parse()
                    .map_err(|_| AppError::Database("Invalid watch_seen_items.status".into()))?;
                Ok(WatchSeenItemRow {
                    item_key,
                    status,
                    first_seen_at,
                    last_seen_at,
                })
            })
            .collect()
    }

    async fn reset_watcher_skipped_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        item_key: Option<&str>,
    ) -> AppResult<u64> {
        let _ = self.fetch_authorized_watcher(scope, watcher_id).await?;
        let affected = if let Some(key) = item_key.map(str::trim).filter(|k| !k.is_empty()) {
            sqlx::query(
                "UPDATE watch_seen_items \
                 SET status = 'seen' \
                 WHERE company_id = $1 AND watcher_id = $2 \
                   AND item_key = $3 AND status = 'skipped'",
            )
            .bind(scope.company_id.as_uuid())
            .bind(watcher_id.as_uuid())
            .bind(key)
            .execute(&self.pool)
            .await?
            .rows_affected()
        } else {
            sqlx::query(
                "UPDATE watch_seen_items \
                 SET status = 'seen' \
                 WHERE company_id = $1 AND watcher_id = $2 AND status = 'skipped'",
            )
            .bind(scope.company_id.as_uuid())
            .bind(watcher_id.as_uuid())
            .execute(&self.pool)
            .await?
            .rows_affected()
        };
        Ok(affected)
    }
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
    let watcher = persistence
        .fetch_authorized_watcher(scope, watcher_id)
        .await?;

    let (last_snapshot_digest, cursor_value): (Option<Vec<u8>>, Option<String>) = sqlx::query_as(
        "SELECT last_snapshot_digest, cursor_value \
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
        last_checked_at: watcher.last_checked_at,
        cursor: cursor_value.as_deref(),
    };
    let resolved_query = resolve_query_template(&watcher.query_template_json, &template_ctx)
        .map_err(|err| AppError::BadRequest(format!("Invalid query template: {err}")))?;
    let resolved_query_preview = sanitize_json_preview(&resolved_query, 1024);

    let payload = fetcher
        .fetch_dry_run(scope.company_id, watcher_id, resolved_query, cancel)
        .await
        .map_err(|err| AppError::BadRequest(format!("Dry-run fetch failed: {err}")))?;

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

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn triggers_preview_truncate_utf8_and_depth_bound_strictly_enforced() {
        // Multi-byte UTF-8 (4-byte emoji + 3-byte euro) must never exceed exact max_bytes.
        let multibyte = "€😀".repeat(200);
        assert!(multibyte.len() > MAX_PREVIEW_BYTES);
        let truncated = truncate_utf8(&multibyte, MAX_PREVIEW_BYTES);
        assert!(
            truncated.len() <= MAX_PREVIEW_BYTES,
            "truncated byte length {} exceeded {}",
            truncated.len(),
            MAX_PREVIEW_BYTES
        );
        assert!(truncated.ends_with('…'));

        // Tiny bounds < ellipsis UTF-8 width also stay strictly <= max_bytes.
        let tiny = truncate_utf8("abcdef", 2);
        assert!(tiny.len() <= 2);

        // Deeply nested JSON (> MAX_SCRUB_DEPTH) fails closed cleanly without leaking deep leaf.
        let mut nested = json!({"leaf_secret": "deep-secret-value"});
        for _ in 0..40 {
            nested = json!({"n": nested});
        }
        let preview = sanitize_json_preview(&nested, MAX_PREVIEW_BYTES);
        assert!(preview.len() <= MAX_PREVIEW_BYTES);
        assert!(
            !preview.contains("deep-secret-value"),
            "deeply nested value must be redacted fail-closed"
        );
        assert!(preview.contains("[redacted"));
    }
}
