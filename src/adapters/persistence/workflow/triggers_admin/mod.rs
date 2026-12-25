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
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;
use crate::adapters::persistence::credentials::{CredentialContext, WebhookSecretSlot};
use crate::adapters::persistence::workflow::webhook_deliveries::generate_webhook_secret;
use crate::adapters::redaction::sanitize_json_preview;
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::workflow::change_diff::{
    ItemCollectionDiffOutcome, SnapshotDiffOutcome, build_batched_collection_input,
    build_snapshot_workflow_input, diff_item_collection, diff_whole_snapshot,
    extract_collection_items, extract_cursor,
};
use crate::application::workflow::change_watch::ChangeWatchQueue;
use crate::application::workflow::trigger_specs::{
    DEFAULT_TRIGGER_BOUNDED_ROWS, DEFAULT_TRIGGER_RETENTION_DAYS,
    DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE, DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES, WatcherSpec,
    WebhookSpec, validate_watcher_spec, validate_webhook_spec,
};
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
    WatchTemplateContext, parse_watch_diff_config, resolve_watch_query,
};
use crate::domain::workflow::webhook_filter::{
    WebhookDeliveryMeta, evaluate_filter_rules, parse_filter_rules, project_webhook_input,
};
use crate::domain::workflow::{
    ChangeWatchSourceKind, ChangeWatcherId, CompanyId, TriggerConnectionSlug, TriggerOperationName,
    TriggerSlug, WebhookTriggerId, WorkflowBindingId,
};

mod dry_run;
mod inspector;
mod rows;
mod watchers;
mod webhooks;

pub use dry_run::dry_run_watcher_with_fetcher;
use rows::{SELECT_WATCHER_SQL, SELECT_WEBHOOK_SQL, WatcherRow, WebhookRow};

fn generate_endpoint_key() -> AppResult<String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| AppError::Internal("Failed to generate webhook endpoint key".into()))?;
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    Ok(format!("whk_{encoded}"))
}

fn encode_digest_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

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

    /// Whether a watcher's operation is an enabled, reachable, read-only operation that needs no
    /// approval. The UI checks it on create and resume, and Blueprint apply after its last step
    /// (finding 03 #10, D11 r2).
    pub(crate) async fn verify_read_only_operation_on(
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
                   AND conn.deleted_at IS NULL AND conn.enabled = true AND conn.google_app_id IS NULL \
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
        inspector::list_eligible_bindings(self, scope).await
    }

    async fn list_read_only_operations(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<ReadOnlyOperationChoice>> {
        inspector::list_read_only_operations(self, scope).await
    }

    async fn list_webhooks(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<WebhookTriggerView>> {
        webhooks::list_webhooks(self, scope).await
    }

    async fn get_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<Option<WebhookTriggerView>> {
        webhooks::get_webhook(self, scope, trigger_id).await
    }

    async fn create_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateWebhookTriggerInput,
    ) -> AppResult<CreatedWebhookTrigger> {
        webhooks::create_webhook(self, scope, input).await
    }

    async fn rotate_webhook_secret(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<RotatedWebhookSecret> {
        webhooks::rotate_webhook_secret(self, scope, trigger_id, grace_window).await
    }

    async fn import_webhook_secret(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        secret: SecretString,
        grace_window: Duration,
    ) -> AppResult<WebhookTriggerView> {
        webhooks::import_webhook_secret(self, scope, trigger_id, secret, grace_window).await
    }

    async fn resume_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<WebhookTriggerView> {
        webhooks::resume_webhook(self, scope, trigger_id).await
    }

    async fn pause_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<WebhookTriggerView> {
        webhooks::pause_webhook(self, scope, trigger_id).await
    }

    async fn delete_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()> {
        webhooks::delete_webhook(self, scope, trigger_id).await
    }

    async fn list_recent_webhook_deliveries(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        limit: i64,
    ) -> AppResult<Vec<WebhookDeliveryInspectorRow>> {
        inspector::list_recent_webhook_deliveries(self, scope, trigger_id, limit).await
    }

    async fn dry_run_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        sample_payload: &Value,
        sample_headers: &Value,
    ) -> AppResult<WebhookDryRunResult> {
        dry_run::dry_run_webhook(self, scope, trigger_id, sample_payload, sample_headers).await
    }

    async fn list_watchers(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<ChangeWatcherView>> {
        watchers::list_watchers(self, scope).await
    }

    async fn get_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<Option<ChangeWatcherView>> {
        watchers::get_watcher(self, scope, watcher_id).await
    }

    async fn create_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateChangeWatcherInput,
    ) -> AppResult<ChangeWatcherView> {
        watchers::create_watcher(self, scope, input).await
    }

    async fn resume_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<ChangeWatcherView> {
        watchers::resume_watcher(self, scope, watcher_id).await
    }

    async fn pause_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<ChangeWatcherView> {
        watchers::pause_watcher(self, scope, watcher_id).await
    }

    async fn delete_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<()> {
        watchers::delete_watcher(self, scope, watcher_id).await
    }

    async fn list_recent_watcher_polls(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<ChangeWatchPollInspectorRow>> {
        inspector::list_recent_watcher_polls(self, scope, watcher_id, limit).await
    }

    async fn list_watcher_seen_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<WatchSeenItemRow>> {
        inspector::list_watcher_seen_items(self, scope, watcher_id, limit).await
    }

    async fn reset_watcher_skipped_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        item_key: Option<&str>,
    ) -> AppResult<u64> {
        watchers::reset_watcher_skipped_items(self, scope, watcher_id, item_key).await
    }
}
