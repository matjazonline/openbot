//! Pure application contracts for self-service authoring, inspection, secret rotation, and
//! zero-mutation dry runs of external workflow triggers (`ET-P04-D1`, `ET-P04-D2`).
//!
//! Read DTOs intentionally exclude all persisted signing secret envelopes and plaintext secrets.
//! Plaintext secrets are returned exclusively inside [`CreatedWebhookTrigger`] and
//! [`RotatedWebhookSecret`] for one-time operator display (`Cache-Control: no-store`).

use std::collections::HashSet;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde_json::Value;
use uuid::Uuid;

use crate::app_error::AppResult;
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId, CompanyId,
    ExternalTriggerStatus, TriggerConnectionSlug, TriggerOperationName, TriggerSlug,
    WebhookTriggerId, WebhookVerifierKind, WorkflowBindingId,
};

/// Maximum number of deliveries, polls, or seen items returned in inspector lists.
pub const MAX_TRIGGER_INSPECTOR_ROWS: i64 = 50;

/// Maximum sample JSON payload accepted by webhook dry-run testing (`64 KiB`).
pub const MAX_DRY_RUN_PAYLOAD_BYTES: usize = 64 * 1024;

/// Maximum sample headers JSON accepted by webhook dry-run testing (`8 KiB`).
pub const MAX_DRY_RUN_HEADERS_BYTES: usize = 8 * 1024;

/// Actor-authorized scope for external trigger authoring within one company (`ET-P04-D1`).
#[derive(Debug, Clone)]
pub struct TriggerAuthoringScope {
    pub company_id: CompanyId,
    /// `true` iff the actor administers the whole company (owner/admin) and may manage
    /// company-wide (`channel_id IS NULL`) triggers.
    pub allow_company_wide: bool,
    /// Non-archived, non-room desks the actor is authorized to manage.
    pub authorized_desk_ids: Vec<Uuid>,
}

impl TriggerAuthoringScope {
    /// Returns `true` iff a trigger associated with `channel_id` lies inside this actor's scope.
    pub fn allows_channel(&self, channel_id: Option<Uuid>) -> bool {
        match channel_id {
            None => self.allow_company_wide,
            Some(desk) => self.authorized_desk_ids.contains(&desk),
        }
    }

    pub fn authorized_desk_set(&self) -> HashSet<Uuid> {
        self.authorized_desk_ids.iter().copied().collect()
    }
}

/// Eligible desk or company workflow binding selectable in trigger creation forms.
///
/// Excludes principal-scoped, thread-scoped, native-MCP-broker, room, and archived-desk bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EligibleTriggerBinding {
    pub binding_id: WorkflowBindingId,
    pub channel_id: Option<Uuid>,
    pub desk_name: Option<String>,
    pub workflow_title: String,
    pub active: bool,
}

/// Registered read-only HTTP or MCP operation eligible for change-watcher authoring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyOperationChoice {
    pub source_kind: ChangeWatchSourceKind,
    pub connection_slug: String,
    pub operation_name: String,
    pub is_integration_backed: bool,
    pub summary: String,
}

/// Secret-free summary/detail view of a webhook trigger.
///
/// Never contains `encrypted_primary_secret`, `encrypted_secondary_secret`, or plaintext secrets.
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookTriggerView {
    pub id: WebhookTriggerId,
    pub company_id: CompanyId,
    pub channel_id: Option<Uuid>,
    pub desk_name: Option<String>,
    pub workflow_binding_id: WorkflowBindingId,
    pub workflow_title: String,
    pub binding_active: bool,
    pub slug: TriggerSlug,
    pub endpoint_key: String,
    pub verifier_kind: WebhookVerifierKind,
    pub verifier_config: Value,
    pub filter_rules: Value,
    pub input_projection: Value,
    pub idempotency_key_path: Option<String>,
    pub max_payload_bytes: i32,
    pub max_runs_per_minute: i32,
    pub has_primary_secret: bool,
    pub has_secondary_secret: bool,
    pub secondary_expires_at: Option<DateTime<Utc>>,
    pub status: ExternalTriggerStatus,
    pub last_fired_at: Option<DateTime<Utc>>,
    pub last_refused_at: Option<DateTime<Utc>>,
    pub last_refusal_code: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One-time return payload on webhook creation (must be served with `Cache-Control: no-store`).
pub struct CreatedWebhookTrigger {
    pub trigger: WebhookTriggerView,
    /// The minted secret, or `None` for a scheme whose provider issues the secret: that trigger
    /// is created paused until the operator sets the provider's secret.
    pub plaintext_secret: Option<SecretString>,
}

/// One-time return payload on webhook secret rotation (must be served with `Cache-Control: no-store`).
pub struct RotatedWebhookSecret {
    pub trigger: WebhookTriggerView,
    pub plaintext_secret: SecretString,
}

/// Sanitized delivery inspector row (`<= 50` most recent receipts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookDeliveryInspectorRow {
    pub id: Uuid,
    pub received_at: DateTime<Utc>,
    pub status: String,
    pub ignore_reason: Option<String>,
    pub last_error_class: Option<String>,
    pub last_error_detail: Option<String>,
    pub admitted_run_id: Option<Uuid>,
    pub payload_preview: String,
}

/// Summary/detail view of a diff-gated change-watcher.
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeWatcherView {
    pub id: ChangeWatcherId,
    pub company_id: CompanyId,
    pub channel_id: Option<Uuid>,
    pub desk_name: Option<String>,
    pub workflow_binding_id: WorkflowBindingId,
    pub workflow_title: String,
    pub binding_active: bool,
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
    pub watched_items_count: i64,
    pub skipped_items_count: i64,
    pub max_runs_per_poll: i32,
    pub max_seen_items: i32,
    pub retention_days: i32,
    pub status: ExternalTriggerStatus,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub next_check_at: DateTime<Utc>,
    pub last_changed_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
    pub consecutive_auth_failures: i32,
    pub last_refused_at: Option<DateTime<Utc>>,
    pub last_refusal_code: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Poll history inspector row (`<= 50` most recent polls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeWatchPollInspectorRow {
    pub id: Uuid,
    pub polled_at: DateTime<Utc>,
    pub outcome: WatchPollOutcome,
    pub items_fetched: i32,
    pub added_count: i32,
    pub updated_count: i32,
    pub removed_count: i32,
    pub runs_admitted: i32,
    pub admitted_run_id: Option<Uuid>,
    pub refusal_code: Option<String>,
    pub error_detail: Option<String>,
}

/// Seen item row displayed in watcher item-memory inspector (`<= 50` rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchSeenItemRow {
    pub item_key: String,
    pub status: WatchSeenItemStatus,
    pub skipped_by_run_id: Option<Uuid>,
    pub first_seen_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

/// Input to create a new signed inbound webhook trigger.
#[derive(Debug, Clone)]
pub struct CreateWebhookTriggerInput {
    pub workflow_binding_id: WorkflowBindingId,
    pub slug: TriggerSlug,
    pub verifier_kind: WebhookVerifierKind,
    pub verifier_config: Value,
    pub filter_rules: Value,
    pub input_projection: Value,
    pub idempotency_key_path: Option<String>,
    pub max_runs_per_minute: i32,
}

/// Input to create a new diff-gated change-watcher.
#[derive(Debug, Clone)]
pub struct CreateChangeWatcherInput {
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
    pub max_runs_per_poll: i32,
}

/// Zero-mutation webhook dry-run preview (`ET-P04-D2`).
#[derive(Debug, Clone, PartialEq)]
pub struct WebhookDryRunResult {
    pub binding_active: bool,
    pub version_selectable: bool,
    pub filter_matched: bool,
    pub projected_input_preview: String,
    pub schema_valid: bool,
    pub schema_error: Option<String>,
}

/// Zero-mutation change-watcher dry-run preview (`ET-P04-D2`).
#[derive(Debug, Clone, PartialEq)]
pub struct WatcherDryRunResult {
    pub binding_active: bool,
    pub outcome_label: String,
    pub items_fetched: usize,
    pub added_keys: Vec<String>,
    pub updated_keys: Vec<String>,
    pub removed_keys: Vec<String>,
    pub sample_input_preview: String,
    pub resolved_query_preview: String,
}

/// Persistence & dry-run port backing `/ui/triggers*`.
#[async_trait]
pub trait ExternalTriggersAdminStore: Send + Sync {
    async fn list_eligible_bindings(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<EligibleTriggerBinding>>;

    async fn list_read_only_operations(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<ReadOnlyOperationChoice>>;

    async fn list_webhooks(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<WebhookTriggerView>>;

    async fn get_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<Option<WebhookTriggerView>>;

    async fn create_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateWebhookTriggerInput,
    ) -> AppResult<CreatedWebhookTrigger>;

    async fn rotate_webhook_secret(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<RotatedWebhookSecret>;

    /// Sets a signing secret the provider issued (finding 03 #4), checked against the trigger's
    /// scheme; `grace_window` keeps the previous secret valid as in a rotation.
    async fn import_webhook_secret(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        secret: SecretString,
        grace_window: Duration,
    ) -> AppResult<WebhookTriggerView>;

    /// Stops a webhook trigger accepting deliveries.
    async fn pause_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<WebhookTriggerView>;

    /// Starts a webhook trigger accepting deliveries; refused until it has a signing secret.
    async fn resume_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<WebhookTriggerView>;

    async fn delete_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()>;

    async fn list_recent_webhook_deliveries(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        limit: i64,
    ) -> AppResult<Vec<WebhookDeliveryInspectorRow>>;

    async fn dry_run_webhook(
        &self,
        scope: &TriggerAuthoringScope,
        trigger_id: WebhookTriggerId,
        sample_payload: &Value,
        sample_headers: &Value,
    ) -> AppResult<WebhookDryRunResult>;

    async fn list_watchers(
        &self,
        scope: &TriggerAuthoringScope,
    ) -> AppResult<Vec<ChangeWatcherView>>;

    async fn get_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<Option<ChangeWatcherView>>;

    async fn create_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        input: CreateChangeWatcherInput,
    ) -> AppResult<ChangeWatcherView>;

    /// Stops a change-watcher polling.
    async fn pause_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<ChangeWatcherView>;

    /// Starts a change-watcher polling now; refused unless its operation is an enabled,
    /// reachable, read-only operation that needs no approval (finding 03 #10).
    async fn resume_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<ChangeWatcherView>;

    async fn delete_watcher(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
    ) -> AppResult<()>;

    async fn list_recent_watcher_polls(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<ChangeWatchPollInspectorRow>>;

    async fn list_watcher_seen_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        limit: i64,
    ) -> AppResult<Vec<WatchSeenItemRow>>;

    async fn reset_watcher_skipped_items(
        &self,
        scope: &TriggerAuthoringScope,
        watcher_id: ChangeWatcherId,
        item_key: Option<&str>,
    ) -> AppResult<u64>;
}
