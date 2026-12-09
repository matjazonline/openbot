//! The rows a trigger is read from, and their conversion to the views the page shows.

use super::*;

#[derive(sqlx::FromRow)]
pub(super) struct WebhookRow {
    id: Uuid,
    company_id: Uuid,
    pub(super) channel_id: Option<Uuid>,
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
pub(super) struct WatcherRow {
    id: Uuid,
    company_id: Uuid,
    pub(super) channel_id: Option<Uuid>,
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

pub(super) const SELECT_WEBHOOK_SQL: &str = "\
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

pub(super) const SELECT_WATCHER_SQL: &str = "\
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
