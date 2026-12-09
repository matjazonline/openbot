//! `/ui/triggers` — unified External Triggers authoring, secret-rotation, inspector, and
//! zero-mutation dry-run workspace (`ET-P04-D1`..`D3`).
//!
//! Enforces strict per-unit authorization (`TriggerAuthoringScope`), returning `404` for plain
//! members, outsiders, and unit managers attempting to access another unit's or company-wide
//! triggers. One-time secret reveal responses set `Cache-Control: no-store`.

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Form, Router,
    extract::{FromRef, FromRequestParts, Path, Query},
    http::{HeaderValue, header, request::Parts},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    adapters::http::{
        app_state::AppState,
        auth::{AuthError, AuthenticatedUser},
        pages::{
            self, OneTimeSecretReveal, TriggersPage, WatcherCreateFormProps, WatcherDetailProps,
            WebhookCreateFormProps, WebhookDetailProps,
        },
        routes::ui::{load_account, load_administered_company, workspace_user},
    },
    app_error::{AppError, AppResult},
    application::workflow::{
        RelatedAssociation, RelatedChannelId, WorkflowActor, WorkflowOperation,
        triggers_admin::{
            CreateChangeWatcherInput, CreateWebhookTriggerInput, MAX_DRY_RUN_HEADERS_BYTES,
            MAX_DRY_RUN_PAYLOAD_BYTES, MAX_TRIGGER_INSPECTOR_ROWS, TriggerAuthoringScope,
        },
    },
    domain::entities::schedule::ScheduleTimezone,
    domain::workflow::{
        ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId, CompanyId,
        ExternalTriggerStatus, TriggerConnectionSlug, TriggerOperationName, TriggerSlug,
        WebhookTriggerId, WebhookVerifierKind, WorkflowBindingId,
        webhook_signing::GenericVerifierConfig,
    },
    entities::{
        channel::ChannelKind,
        company::{Company, CompanyAccess},
        value_objects::EmailAddress,
    },
    infra::{config::AppConfig, workflow::WorkflowServices},
    use_cases::{channel::ChannelUseCases, company::CompanyUseCases, user::UserUseCases},
};

mod watchers;
mod webhooks;

use watchers::*;
use webhooks::*;

/// Every path this workspace serves, verified by `ui_triggers_authoring_pages_only_target_routed_paths`.
pub(crate) const TRIGGER_UI_PATHS: &[&str] = &[
    "/ui/triggers",
    "/ui/triggers/webhooks/new",
    "/ui/triggers/webhooks",
    "/ui/triggers/webhooks/{id}",
    "/ui/triggers/webhooks/{id}/rotate",
    "/ui/triggers/webhooks/{id}/toggle",
    "/ui/triggers/webhooks/{id}/dry-run",
    "/ui/triggers/watchers/new",
    "/ui/triggers/watchers",
    "/ui/triggers/watchers/{id}",
    "/ui/triggers/watchers/{id}/toggle",
    "/ui/triggers/watchers/{id}/dry-run",
    "/ui/triggers/watchers/{id}/items/reset-skipped",
    "/ui/triggers/webhooks/{id}/secret",
];

pub fn router() -> Router<AppState> {
    router_with_state::<AppState>()
}

pub(crate) fn router_with_state<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<CompanyUseCases>: FromRef<S>,
    Arc<ChannelUseCases>: FromRef<S>,
    Arc<UserUseCases>: FromRef<S>,
    Arc<WorkflowServices>: FromRef<S>,
    Arc<AppConfig>: FromRef<S>,
{
    Router::new()
        .route(TRIGGER_UI_PATHS[0], get(triggers_page))
        .route(TRIGGER_UI_PATHS[1], get(new_webhook_form))
        .route(TRIGGER_UI_PATHS[2], post(create_webhook))
        .route(
            TRIGGER_UI_PATHS[3],
            get(webhook_detail).delete(delete_webhook),
        )
        .route(TRIGGER_UI_PATHS[4], post(rotate_webhook))
        .route(TRIGGER_UI_PATHS[5], post(toggle_webhook))
        .route(TRIGGER_UI_PATHS[6], post(dry_run_webhook))
        .route(TRIGGER_UI_PATHS[7], get(new_watcher_form))
        .route(TRIGGER_UI_PATHS[8], post(create_watcher))
        .route(
            TRIGGER_UI_PATHS[9],
            get(watcher_detail).delete(delete_watcher),
        )
        .route(TRIGGER_UI_PATHS[10], post(toggle_watcher))
        .route(TRIGGER_UI_PATHS[11], post(dry_run_watcher))
        .route(TRIGGER_UI_PATHS[12], post(reset_watcher_skipped_items))
        .route(TRIGGER_UI_PATHS[13], post(set_webhook_secret))
}

#[derive(Debug, Clone, Deserialize)]
pub struct TriggersQuery {
    pub company_id: Option<Uuid>,
    pub webhook_id: Option<Uuid>,
    pub watcher_id: Option<Uuid>,
    pub new: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompanyQuery {
    pub company_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWebhookForm {
    pub slug: String,
    pub workflow_binding_id: Uuid,
    pub verifier_kind: String,
    pub max_runs_per_minute: i32,
    #[serde(default)]
    pub idempotency_key_path: Option<String>,
    #[serde(default)]
    pub filter_rules: String,
    #[serde(default)]
    pub input_projection: String,
    #[serde(default)]
    pub generic_signature_header: Option<String>,
    #[serde(default)]
    pub generic_signature_prefix: Option<String>,
    #[serde(default)]
    pub generic_encoding: Option<String>,
    #[serde(default)]
    pub generic_timestamp_header: Option<String>,
    #[serde(default)]
    pub generic_delivery_id_header: Option<String>,
    #[serde(default)]
    pub generic_tolerance_seconds: Option<String>,
}

/// The stored configuration of a Generic HMAC trigger from the create form's Generic fields
/// (finding 03 #4): blank fields are left out, and the result is what the verifier accepts.
fn generic_verifier_config(form: &CreateWebhookForm) -> AppResult<Value> {
    let filled = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let mut config = serde_json::Map::new();
    for (key, value) in [
        ("signature_header", &form.generic_signature_header),
        ("signature_prefix", &form.generic_signature_prefix),
        ("encoding", &form.generic_encoding),
        ("timestamp_header", &form.generic_timestamp_header),
        ("delivery_id_header", &form.generic_delivery_id_header),
    ] {
        if let Some(value) = filled(value) {
            config.insert(key.into(), value.into());
        }
    }
    if let Some(tolerance) = filled(&form.generic_tolerance_seconds) {
        let seconds: i64 = tolerance.parse().map_err(|_| {
            AppError::BadRequest("Timestamp tolerance must be a whole number of seconds".into())
        })?;
        config.insert("tolerance_seconds".into(), seconds.into());
    }
    GenericVerifierConfig::parse(&Value::Object(config))
        .map(|config| config.to_json())
        .map_err(|err| AppError::BadRequest(format!("Invalid Generic HMAC settings: {err}")))
}

/// A signing secret the provider issued. Deliberately not `Debug`, so it is never logged.
#[derive(Deserialize)]
pub struct SetWebhookSecretForm {
    pub secret: String,
    #[serde(default = "default_grace_hours")]
    pub grace_hours: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RotateWebhookForm {
    #[serde(default = "default_grace_hours")]
    pub grace_hours: u64,
}

fn default_grace_hours() -> u64 {
    24
}

#[derive(Debug, Clone, Deserialize)]
pub struct ToggleTriggerForm {
    pub action: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookDryRunForm {
    pub sample_payload: String,
    #[serde(default)]
    pub sample_headers: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateWatcherForm {
    pub slug: String,
    pub workflow_binding_id: Uuid,
    /// Pipe-delimited `<source_kind>|<connection_slug>|<operation_name>` selected from the curated
    /// read-only operation picker.
    pub operation_ref: String,
    pub check_interval_seconds: i32,
    pub timezone: String,
    pub diff_mode: String,
    pub query_template_json: String,
    pub diff_config: String,
    #[serde(default)]
    pub seed_without_firing: Option<String>,
    #[serde(default)]
    pub emit_on_no_change: Option<String>,
    #[serde(default = "default_max_runs_per_poll")]
    pub max_runs_per_poll: i32,
}

fn default_max_runs_per_poll() -> i32 {
    10
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResetSkippedForm {
    #[serde(default)]
    pub item_key: Option<String>,
}

struct TriggersWorkspace {
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    user_use_cases: Arc<UserUseCases>,
    workflow: Arc<WorkflowServices>,
    config: Arc<AppConfig>,
    user_id: Uuid,
}

impl<S> FromRequestParts<S> for TriggersWorkspace
where
    S: Send + Sync,
    Arc<CompanyUseCases>: FromRef<S>,
    Arc<ChannelUseCases>: FromRef<S>,
    Arc<UserUseCases>: FromRef<S>,
    Arc<WorkflowServices>: FromRef<S>,
    Arc<AppConfig>: FromRef<S>,
{
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        Ok(Self {
            company_use_cases: Arc::<CompanyUseCases>::from_ref(state),
            channel_use_cases: Arc::<ChannelUseCases>::from_ref(state),
            user_use_cases: Arc::<UserUseCases>::from_ref(state),
            workflow: Arc::<WorkflowServices>::from_ref(state),
            config: Arc::<AppConfig>::from_ref(state),
            user_id: user.id,
        })
    }
}

impl TriggersWorkspace {
    /// Resolve company access and compute the actor's exact per-unit trigger authoring scope (`F1`).
    ///
    /// Plain members and outsiders receive `404`. Unit managers receive only the non-archived,
    /// non-room desks for which `WorkflowAuthorization::authorize(..., Configure)` succeeds, with
    /// `allow_company_wide = false`.
    async fn resolve_scope(
        &self,
        requested_company: Option<Uuid>,
    ) -> AppResult<(Vec<Company>, CompanyAccess, TriggerAuthoringScope)> {
        let (companies, selected) =
            load_administered_company(&self.company_use_cases, self.user_id, requested_company)
                .await?;
        let Some(access) = selected else {
            return Err(AppError::NotFound("Company not found".into()));
        };
        let company_id = CompanyId::new(access.company.id);
        let allow_company_wide = access.membership.administers_company();
        let actor = WorkflowActor::authenticated(self.user_id)?;
        let authz = self.workflow.authorization();

        let desks = self
            .channel_use_cases
            .list_managed_channels(self.user_id, access.company.id)
            .await?;
        let mut authorized_desk_ids = Vec::new();
        for desk in desks {
            if desk.kind == ChannelKind::Room {
                continue;
            }
            if allow_company_wide {
                authorized_desk_ids.push(desk.id);
                continue;
            }
            // Finding 03 #19: a denial leaves the desk out; any other failure is an error, not
            // a quietly narrower scope.
            match authz
                .authorize(
                    company_id,
                    actor,
                    RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
                    WorkflowOperation::ManageBinding,
                )
                .await
            {
                Ok(_) => authorized_desk_ids.push(desk.id),
                Err(AppError::Forbidden(_) | AppError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }

        let scope = TriggerAuthoringScope {
            company_id,
            allow_company_wide,
            authorized_desk_ids,
        };
        Ok((companies, access, scope))
    }

    fn public_base_url(&self) -> String {
        self.config
            .public_base_url()
            .trim_end_matches('/')
            .to_owned()
    }
}

fn no_store_html(html: String) -> Response {
    let mut response = Html(html).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn triggers_page(
    ws: TriggersWorkspace,
    Query(query): Query<TriggersQuery>,
) -> AppResult<Html<String>> {
    let (_companies, access, scope) = ws.resolve_scope(query.company_id).await?;
    let account = load_account(&ws.user_use_cases, ws.user_id).await?;
    let account_email = EmailAddress::from(account.email.as_str());
    let user = workspace_user(&account, &account_email, &ws.config).with_company_access(&access);
    let admin = ws.workflow.triggers_admin();

    let webhooks = admin.list_webhooks(&scope).await?;
    let watchers = admin.list_watchers(&scope).await?;

    let mut selected_webhook_id = None;
    let mut selected_watcher_id = None;
    let detail_html = if query.new.as_deref() == Some("webhook") {
        let bindings = admin.list_eligible_bindings(&scope).await?;
        pages::webhook_create_form_pane(&WebhookCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            error: None,
        })
    } else if query.new.as_deref() == Some("watcher") {
        let bindings = admin.list_eligible_bindings(&scope).await?;
        let operations = admin.list_read_only_operations(&scope).await?;
        pages::watcher_create_form_pane(&WatcherCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            operations: &operations,
            error: None,
        })
    } else if let Some(wh_id) = query.webhook_id {
        let Some(wh) = admin
            .get_webhook(&scope, WebhookTriggerId::new(wh_id))
            .await?
        else {
            return Err(AppError::NotFound("Webhook trigger not found".into()));
        };
        selected_webhook_id = Some(wh.id.as_uuid());
        let deliveries = admin
            .list_recent_webhook_deliveries(&scope, wh.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        pages::webhook_detail_pane(&WebhookDetailProps {
            company: &access.company,
            public_base_url: &ws.public_base_url(),
            webhook: &wh,
            deliveries: &deliveries,
            reveal: None,
            notice: None,
            error: None,
        })
    } else if let Some(w_id) = query.watcher_id {
        let Some(w) = admin
            .get_watcher(&scope, ChangeWatcherId::new(w_id))
            .await?
        else {
            return Err(AppError::NotFound("Change-watcher not found".into()));
        };
        selected_watcher_id = Some(w.id.as_uuid());
        let polls = admin
            .list_recent_watcher_polls(&scope, w.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        let seen_items = admin
            .list_watcher_seen_items(&scope, w.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        pages::watcher_detail_pane(&WatcherDetailProps {
            company: &access.company,
            watcher: &w,
            polls: &polls,
            seen_items: &seen_items,
            notice: None,
            error: None,
        })
    } else if let Some(first_wh) = webhooks.first() {
        selected_webhook_id = Some(first_wh.id.as_uuid());
        let deliveries = admin
            .list_recent_webhook_deliveries(&scope, first_wh.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        pages::webhook_detail_pane(&WebhookDetailProps {
            company: &access.company,
            public_base_url: &ws.public_base_url(),
            webhook: first_wh,
            deliveries: &deliveries,
            reveal: None,
            notice: None,
            error: None,
        })
    } else if let Some(first_w) = watchers.first() {
        selected_watcher_id = Some(first_w.id.as_uuid());
        let polls = admin
            .list_recent_watcher_polls(&scope, first_w.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        let seen_items = admin
            .list_watcher_seen_items(&scope, first_w.id, MAX_TRIGGER_INSPECTOR_ROWS)
            .await?;
        pages::watcher_detail_pane(&WatcherDetailProps {
            company: &access.company,
            watcher: first_w,
            polls: &polls,
            seen_items: &seen_items,
            notice: None,
            error: None,
        })
    } else {
        pages::triggers_empty_detail(access.company.id)
    };

    Ok(Html(pages::triggers_page(&TriggersPage {
        user: &user,
        company: &access.company,
        webhooks: &webhooks,
        watchers: &watchers,
        selected_webhook_id,
        selected_watcher_id,
        detail_html: &detail_html,
    })))
}

#[cfg(test)]
mod tests;
