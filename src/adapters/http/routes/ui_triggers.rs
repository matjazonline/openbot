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
use secrecy::ExposeSecret;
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
        TriggerConnectionSlug, TriggerOperationName, TriggerSlug, WebhookTriggerId,
        WebhookVerifierKind, WorkflowBindingId,
    },
    entities::{
        channel::ChannelKind,
        company::{Company, CompanyAccess},
        value_objects::EmailAddress,
    },
    infra::{config::AppConfig, workflow::WorkflowServices},
    use_cases::{channel::ChannelUseCases, company::CompanyUseCases, user::UserUseCases},
};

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
            if allow_company_wide
                || authz
                    .authorize(
                        company_id,
                        actor,
                        RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
                        WorkflowOperation::ManageBinding,
                    )
                    .await
                    .is_ok()
            {
                authorized_desk_ids.push(desk.id);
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

async fn new_webhook_form(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let bindings = ws
        .workflow
        .triggers_admin()
        .list_eligible_bindings(&scope)
        .await?;
    Ok(Html(pages::webhook_create_form_pane(
        &WebhookCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            error: None,
        },
    )))
}

async fn create_webhook(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<CreateWebhookForm>,
) -> AppResult<Response> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();

    let parsed = (|| -> AppResult<CreateWebhookTriggerInput> {
        let slug = TriggerSlug::parse(form.slug.trim())
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let verifier_kind: WebhookVerifierKind = form
            .verifier_kind
            .trim()
            .parse()
            .map_err(|_| AppError::BadRequest("Unknown verifier preset".into()))?;
        let filter_rules: Value = if form.filter_rules.trim().is_empty() {
            json!([])
        } else {
            serde_json::from_str(&form.filter_rules)
                .map_err(|err| AppError::BadRequest(format!("Invalid filter_rules JSON: {err}")))?
        };
        let input_projection: Value = if form.input_projection.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&form.input_projection).map_err(|err| {
                AppError::BadRequest(format!("Invalid input_projection JSON: {err}"))
            })?
        };
        let idempotency_key_path = form
            .idempotency_key_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        Ok(CreateWebhookTriggerInput {
            workflow_binding_id: WorkflowBindingId::new(form.workflow_binding_id),
            slug,
            verifier_kind,
            verifier_config: json!({}),
            filter_rules,
            input_projection,
            idempotency_key_path,
            max_runs_per_minute: form.max_runs_per_minute,
        })
    })();

    let input = match parsed {
        Ok(input) => input,
        Err(err) => {
            let bindings = admin.list_eligible_bindings(&scope).await?;
            return Ok(
                Html(pages::webhook_create_form_pane(&WebhookCreateFormProps {
                    company_id: access.company.id,
                    bindings: &bindings,
                    error: Some(&err.to_string()),
                }))
                .into_response(),
            );
        }
    };

    let created = admin.create_webhook(&scope, input).await?;
    let base = ws.public_base_url();
    let endpoint_url = format!(
        "{base}/hooks/{}/{}",
        access.company.slug, created.trigger.endpoint_key
    );
    let html = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &base,
        webhook: &created.trigger,
        deliveries: &[],
        reveal: Some(OneTimeSecretReveal {
            title: "Webhook created — save your signing secret",
            plaintext_secret: created.plaintext_secret.expose_secret(),
            webhook_url: &endpoint_url,
            grace_note: None,
        }),
        notice: None,
        error: None,
    });
    Ok(no_store_html(html))
}

async fn webhook_detail(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let Some(webhook) = admin.get_webhook(&scope, WebhookTriggerId::new(id)).await? else {
        return Err(AppError::NotFound("Webhook trigger not found".into()));
    };
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, webhook.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    Ok(Html(pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &ws.public_base_url(),
        webhook: &webhook,
        deliveries: &deliveries,
        reveal: None,
        notice: None,
        error: None,
    })))
}

async fn rotate_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<RotateWebhookForm>,
) -> AppResult<Response> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let grace_hours = form.grace_hours.min(168);
    let grace = Duration::from_secs(grace_hours * 3600);
    let admin = ws.workflow.triggers_admin();
    let rotated = admin
        .rotate_webhook_secret(&scope, WebhookTriggerId::new(id), grace)
        .await?;
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, rotated.trigger.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let base = ws.public_base_url();
    let endpoint_url = format!(
        "{base}/hooks/{}/{}",
        access.company.slug, rotated.trigger.endpoint_key
    );
    let grace_note = if grace_hours > 0 {
        format!(
            "Previous secret remains valid as secondary for {grace_hours}h while you update your provider."
        )
    } else {
        "Previous secret was revoked immediately (0h grace window).".to_owned()
    };
    let html = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &base,
        webhook: &rotated.trigger,
        deliveries: &deliveries,
        reveal: Some(OneTimeSecretReveal {
            title: "Signing secret rotated — save your new secret",
            plaintext_secret: rotated.plaintext_secret.expose_secret(),
            webhook_url: &endpoint_url,
            grace_note: Some(&grace_note),
        }),
        notice: None,
        error: None,
    });
    Ok(no_store_html(html))
}

async fn toggle_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ToggleTriggerForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let activate = match form.action.as_str() {
        "activate" => true,
        "pause" => false,
        _ => return Err(AppError::BadRequest("Invalid toggle action".into())),
    };
    let admin = ws.workflow.triggers_admin();
    let webhook = admin
        .toggle_webhook(&scope, WebhookTriggerId::new(id), activate)
        .await?;
    let deliveries = admin
        .list_recent_webhook_deliveries(&scope, webhook.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = if activate {
        "Webhook trigger activated."
    } else {
        "Webhook trigger paused."
    };
    Ok(Html(pages::webhook_detail_pane(&WebhookDetailProps {
        company: &access.company,
        public_base_url: &ws.public_base_url(),
        webhook: &webhook,
        deliveries: &deliveries,
        reveal: None,
        notice: Some(notice),
        error: None,
    })))
}

async fn delete_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    ws.workflow
        .triggers_admin()
        .delete_webhook(&scope, WebhookTriggerId::new(id))
        .await?;
    Ok(Html(pages::triggers_empty_detail(access.company.id)))
}

async fn dry_run_webhook(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<WebhookDryRunForm>,
) -> AppResult<Html<String>> {
    let (_, _, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    if form.sample_payload.len() > MAX_DRY_RUN_PAYLOAD_BYTES {
        return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
            "Sample payload exceeds maximum size of {MAX_DRY_RUN_PAYLOAD_BYTES} bytes"
        ))));
    }
    let trimmed_headers = form
        .sample_headers
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(raw) = trimmed_headers
        && raw.len() > MAX_DRY_RUN_HEADERS_BYTES
    {
        return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
            "Sample headers exceed maximum size of {MAX_DRY_RUN_HEADERS_BYTES} bytes"
        ))));
    }
    let sample_payload: Value = match serde_json::from_str(&form.sample_payload) {
        Ok(val) => val,
        Err(err) => {
            return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
                "Invalid JSON payload: {err}"
            ))));
        }
    };
    let sample_headers: Value = match trimmed_headers {
        None => json!({}),
        Some(raw) => match serde_json::from_str(raw) {
            Ok(val) => val,
            Err(err) => {
                return Ok(Html(pages::trigger_dry_run_error_fragment(&format!(
                    "Invalid JSON headers: {err}"
                ))));
            }
        },
    };
    let result = ws
        .workflow
        .triggers_admin()
        .dry_run_webhook(
            &scope,
            WebhookTriggerId::new(id),
            &sample_payload,
            &sample_headers,
        )
        .await?;
    Ok(Html(pages::webhook_dry_run_fragment(&result)))
}

async fn new_watcher_form(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let bindings = admin.list_eligible_bindings(&scope).await?;
    let operations = admin.list_read_only_operations(&scope).await?;
    Ok(Html(pages::watcher_create_form_pane(
        &WatcherCreateFormProps {
            company_id: access.company.id,
            bindings: &bindings,
            operations: &operations,
            error: None,
        },
    )))
}

async fn create_watcher(
    ws: TriggersWorkspace,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<CreateWatcherForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();

    let parsed = (|| -> AppResult<CreateChangeWatcherInput> {
        let slug = TriggerSlug::parse(form.slug.trim())
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let mut parts = form.operation_ref.splitn(3, '|');
        let kind_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing operation source kind".into()))?;
        let conn_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing connection slug".into()))?;
        let op_raw = parts
            .next()
            .ok_or_else(|| AppError::BadRequest("Missing operation name".into()))?;
        let source_kind: ChangeWatchSourceKind = kind_raw
            .parse()
            .map_err(|_| AppError::BadRequest("Invalid source_kind".into()))?;
        let connection_slug = TriggerConnectionSlug::parse(conn_raw)
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let operation_name = TriggerOperationName::parse(op_raw)
            .map_err(|err| AppError::BadRequest(err.to_string()))?;
        let timezone: ScheduleTimezone = form
            .timezone
            .trim()
            .parse()
            .map_err(|err: String| AppError::BadRequest(err))?;
        let diff_mode: ChangeWatchDiffModeKind = form
            .diff_mode
            .trim()
            .parse()
            .map_err(|_| AppError::BadRequest("Invalid diff_mode".into()))?;
        let query_template_json: Value = serde_json::from_str(&form.query_template_json)
            .map_err(|err| AppError::BadRequest(format!("Invalid query_template JSON: {err}")))?;
        let diff_config: Value = serde_json::from_str(&form.diff_config)
            .map_err(|err| AppError::BadRequest(format!("Invalid diff_config JSON: {err}")))?;

        Ok(CreateChangeWatcherInput {
            workflow_binding_id: WorkflowBindingId::new(form.workflow_binding_id),
            slug,
            source_kind,
            connection_slug,
            operation_name,
            query_template_json,
            timezone,
            check_interval_seconds: form.check_interval_seconds,
            diff_mode,
            diff_config,
            seed_without_firing: form.seed_without_firing.is_some(),
            emit_on_no_change: form.emit_on_no_change.is_some(),
            max_runs_per_poll: form.max_runs_per_poll,
        })
    })();

    let input = match parsed {
        Ok(input) => input,
        Err(err) => {
            let bindings = admin.list_eligible_bindings(&scope).await?;
            let operations = admin.list_read_only_operations(&scope).await?;
            return Ok(Html(pages::watcher_create_form_pane(
                &WatcherCreateFormProps {
                    company_id: access.company.id,
                    bindings: &bindings,
                    operations: &operations,
                    error: Some(&err.to_string()),
                },
            )));
        }
    };

    let created = admin.create_watcher(&scope, input).await?;
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &created,
        polls: &[],
        seen_items: &[],
        notice: Some("Change-watcher created."),
        error: None,
    })))
}

async fn watcher_detail(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let Some(watcher) = admin.get_watcher(&scope, ChangeWatcherId::new(id)).await? else {
        return Err(AppError::NotFound("Change-watcher not found".into()));
    };
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: None,
        error: None,
    })))
}

async fn toggle_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ToggleTriggerForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let activate = match form.action.as_str() {
        "activate" => true,
        "pause" => false,
        _ => return Err(AppError::BadRequest("Invalid toggle action".into())),
    };
    let admin = ws.workflow.triggers_admin();
    let watcher = admin
        .toggle_watcher(&scope, ChangeWatcherId::new(id), activate)
        .await?;
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher.id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = if activate {
        "Change-watcher resumed."
    } else {
        "Change-watcher paused."
    };
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: Some(notice),
        error: None,
    })))
}

async fn delete_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    ws.workflow
        .triggers_admin()
        .delete_watcher(&scope, ChangeWatcherId::new(id))
        .await?;
    Ok(Html(pages::triggers_empty_detail(access.company.id)))
}

async fn dry_run_watcher(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (_, _, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let cancel = CancellationToken::new();
    match ws
        .workflow
        .dry_run_watcher(&scope, ChangeWatcherId::new(id), &cancel)
        .await
    {
        Ok(result) => Ok(Html(pages::watcher_dry_run_fragment(&result))),
        Err(AppError::NotFound(msg)) => Err(AppError::NotFound(msg)),
        Err(err) => Ok(Html(pages::trigger_dry_run_error_fragment(
            &err.to_string(),
        ))),
    }
}

async fn reset_watcher_skipped_items(
    ws: TriggersWorkspace,
    Path(id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ResetSkippedForm>,
) -> AppResult<Html<String>> {
    let (_, access, scope) = ws.resolve_scope(Some(query.company_id)).await?;
    let admin = ws.workflow.triggers_admin();
    let watcher_id = ChangeWatcherId::new(id);
    let reset_count = admin
        .reset_watcher_skipped_items(&scope, watcher_id, form.item_key.as_deref())
        .await?;
    let Some(watcher) = admin.get_watcher(&scope, watcher_id).await? else {
        return Err(AppError::NotFound("Change-watcher not found".into()));
    };
    let polls = admin
        .list_recent_watcher_polls(&scope, watcher_id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let seen_items = admin
        .list_watcher_seen_items(&scope, watcher_id, MAX_TRIGGER_INSPECTOR_ROWS)
        .await?;
    let notice = format!("Reset {reset_count} skipped item(s).");
    Ok(Html(pages::watcher_detail_pane(&WatcherDetailProps {
        company: &access.company,
        watcher: &watcher,
        polls: &polls,
        seen_items: &seen_items,
        notice: Some(&notice),
        error: None,
    })))
}

#[cfg(test)]
#[path = "ui_triggers_tests.rs"]
mod tests;
