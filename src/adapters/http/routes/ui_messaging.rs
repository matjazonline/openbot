//! Unified `/ui/integrations/messaging` management workspace routes.
//!
//! - `GET /ui/integrations/messaging` — renders installations, desk bindings (with explicit manager
//!   access-grant confirmation), member chat identity linking, and transport health / rate-limit
//!   diagnostics scoped strictly to a company the signed-in caller belongs to.
//! - `POST /ui/integrations/messaging/installations/{installation_id}/disconnect` — manager-only
//!   clean disconnect (revokes installation, disables bindings, deletes encrypted secrets).
//! - `POST /ui/integrations/messaging/whatsapp/connect` — manager-only WhatsApp Business connect.
//! - `POST /ui/integrations/messaging/bindings` — manager-only desk binding requiring explicit
//!   `consent_confirmed` acknowledgement.
//! - `POST /ui/integrations/messaging/identities/link` — active company member chat identity link
//!   (Slack user ID, Teams AAD Object ID, or WhatsApp E.164 phone).

use std::sync::Arc;

use axum::{
    Form, Router,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Query},
    http::{StatusCode, request::Parts},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::Utc;
use secrecy::SecretString;
use serde::Deserialize;
use sqlx::PgPool;
use tracing::instrument;
use uuid::Uuid;

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            auth::{AuthError, AuthenticatedUser},
            pages::{
                self, LinkCodeView, MessagingDiagnosticsSummary, MessagingIntegrationsPage,
                messaging_integrations_page,
            },
        },
        protocols::{
            slack::{SlackAppConfig, SlackBindingRequest, SlackInstallationService},
            teams::{TeamsAppConfig, TeamsBindingRequest, TeamsInstallationService},
            whatsapp::{
                ConnectWhatsAppInstallationRequest, WhatsAppAppConfig, WhatsAppBindingRequest,
                WhatsAppBindingTemplates, WhatsAppInstallationService,
            },
        },
    },
    app_error::{AppError, AppResult},
    application::{
        ports::{integration::ChannelBindingPersistence, participant::ParticipantIdentityLinker},
        transport::chat_kit::identity_link::issue_identity_link_code,
    },
    entities::{
        address::AddressTarget,
        channel::{ChannelAccessMode, ChannelKind},
        company::CompanyAccess,
        creation::CreationProvenance,
        participant::PrincipalIdentity,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, ExternalConversationKind, InstallationId,
            InstallationStatus, TransportKind,
        },
        value_objects::EmailAddress,
    },
    infra::config::AppConfig,
    transport::TransportRegistry,
    use_cases::{
        channel::ChannelUseCases, company::CompanyUseCases, integration::InstallationPersistence,
        user::UserUseCases,
    },
};

use super::ui::{load_account, load_managed_company, load_readable_company, workspace_user};

#[cfg(test)]
#[path = "ui_messaging_tests.rs"]
mod tests;

/// Every mutating browser route mounted by `/ui/integrations/messaging`, verified by the
/// router-level `browser_security` CSRF test.
#[cfg(test)]
pub(super) const WRITE_ROUTES: &[&str] = &[
    "/ui/integrations/messaging/slack/install",
    "/ui/integrations/messaging/teams/install",
    "/ui/integrations/messaging/installations/{installation_id}/disconnect",
    "/ui/integrations/messaging/whatsapp/connect",
    "/ui/integrations/messaging/bindings",
    "/ui/integrations/messaging/identities/link",
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/ui/integrations/messaging", get(messaging_page))
        .route(
            "/ui/integrations/messaging/slack/install",
            post(start_slack_install),
        )
        .route(
            "/ui/integrations/messaging/teams/install",
            post(start_teams_install),
        )
        .route(
            "/ui/integrations/messaging/installations/{installation_id}/disconnect",
            post(disconnect_installation),
        )
        .route(
            "/ui/integrations/messaging/whatsapp/connect",
            post(connect_whatsapp),
        )
        .route("/ui/integrations/messaging/bindings", post(create_binding))
        .route(
            "/ui/integrations/messaging/identities/link",
            post(link_identity),
        )
        .layer(DefaultBodyLimit::max(64 * 1024))
}

struct MessagingWorkspace {
    db: PgPool,
    config: Arc<AppConfig>,
    user_use_cases: Arc<UserUseCases>,
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    installations: Arc<dyn InstallationPersistence>,
    channel_bindings: Arc<dyn ChannelBindingPersistence>,
    transports: Arc<TransportRegistry>,
    slack_config: Arc<SlackAppConfig>,
    slack_service: Arc<SlackInstallationService>,
    teams_config: Arc<TeamsAppConfig>,
    teams_service: Arc<TeamsInstallationService>,
    whatsapp_config: Arc<WhatsAppAppConfig>,
    whatsapp_service: Arc<WhatsAppInstallationService>,
    identities: Arc<dyn ParticipantIdentityLinker>,
    user_id: Uuid,
}

impl FromRequestParts<AppState> for MessagingWorkspace {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        Ok(Self {
            db: state.db.clone(),
            config: state.config.clone(),
            user_use_cases: state.user_use_cases.clone(),
            company_use_cases: state.company_use_cases.clone(),
            channel_use_cases: state.channel_use_cases.clone(),
            installations: state.integration_installations.clone(),
            channel_bindings: state.channel_bindings.clone(),
            transports: state.transports.clone(),
            slack_config: state.slack_config.clone(),
            slack_service: state.slack_service.clone(),
            teams_config: state.teams_config.clone(),
            teams_service: state.teams_service.clone(),
            whatsapp_config: state.whatsapp_config.clone(),
            whatsapp_service: state.whatsapp_service.clone(),
            identities: state.participant_identities.clone(),
            user_id: user.id,
        })
    }
}

#[derive(Debug, Deserialize)]
struct MessagingQuery {
    company_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompanyActionForm {
    company_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisconnectForm {
    company_id: Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectWhatsAppForm {
    company_id: Uuid,
    display_name: String,
    waba_id: String,
    phone_number_id: String,
    #[serde(default)]
    display_phone_number: Option<String>,
    access_token: SecretString,
    app_secret: SecretString,
    verify_token: SecretString,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBindingForm {
    company_id: Uuid,
    installation_id: Uuid,
    channel_id: Uuid,
    external_endpoint_key: String,
    display_label: String,
    delivery_policy: String,
    #[serde(default)]
    service_url: Option<String>,
    #[serde(default)]
    consent_confirmed: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkIdentityForm {
    company_id: Uuid,
    installation_id: Uuid,
}

#[instrument(skip_all)]
async fn messaging_page(
    ws: MessagingWorkspace,
    Query(query): Query<MessagingQuery>,
) -> AppResult<Html<String>> {
    render_company_messaging_page(&ws, query.company_id, None, None).await
}

#[instrument(skip_all)]
async fn start_slack_install(
    ws: MessagingWorkspace,
    Form(form): Form<CompanyActionForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_managed_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    match ws
        .slack_service
        .begin_install(company.id, ws.user_id, Utc::now())
    {
        Ok((authorize_url, _state)) => Ok(Redirect::to(&authorize_url).into_response()),
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

#[instrument(skip_all)]
async fn start_teams_install(
    ws: MessagingWorkspace,
    Form(form): Form<CompanyActionForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_managed_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    match ws
        .teams_service
        .begin_admin_consent(company.id, ws.user_id, None, Utc::now())
    {
        Ok((admin_consent_url, _state)) => Ok(Redirect::to(&admin_consent_url).into_response()),
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

#[instrument(skip_all)]
async fn disconnect_installation(
    ws: MessagingWorkspace,
    Path(installation_id): Path<Uuid>,
    Form(form): Form<DisconnectForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_managed_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    let inst_id = InstallationId::new(installation_id);
    let installation = ws
        .installations
        .get_installation(company.id, inst_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Installation not found".into()))?;

    let actor = CreationProvenance::user(ws.user_id);
    let result = match installation.transport {
        TransportKind::Slack => {
            ws.slack_service
                .disconnect_installation(company.id, inst_id, actor)
                .await
        }
        TransportKind::MicrosoftTeams => {
            ws.teams_service
                .disconnect_installation(company.id, inst_id, actor)
                .await
        }
        TransportKind::WhatsApp => {
            ws.whatsapp_service
                .disconnect_installation(company.id, inst_id, actor)
                .await
        }
        TransportKind::Email => {
            return Err(AppError::BadRequest(
                "Email is a built-in transport and cannot be disconnected as an installation."
                    .into(),
            ));
        }
    };

    match result {
        Ok(revoked) => {
            let notice = format!(
                "Disconnected {} installation '{}' and cleared its stored credentials.",
                revoked.transport.as_str(),
                revoked.display_name
            );
            Ok(
                render_company_messaging_page(&ws, Some(company.id), Some(&notice), None)
                    .await?
                    .into_response(),
            )
        }
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

#[instrument(skip_all)]
async fn connect_whatsapp(
    ws: MessagingWorkspace,
    Form(form): Form<ConnectWhatsAppForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_managed_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    let display_phone_number = form
        .display_phone_number
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let res = ws
        .whatsapp_service
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company.id,
            waba_id: form.waba_id,
            phone_number_id: form.phone_number_id,
            display_phone_number,
            display_name: form.display_name,
            access_token: form.access_token,
            app_secret: form.app_secret,
            verify_token: form.verify_token,
            actor: CreationProvenance::user(ws.user_id),
        })
        .await;

    match res {
        Ok(inst) => {
            let notice = format!(
                "Connected WhatsApp Business installation '{}'.",
                inst.display_name
            );
            Ok(
                render_company_messaging_page(&ws, Some(company.id), Some(&notice), None)
                    .await?
                    .into_response(),
            )
        }
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

#[instrument(skip_all)]
async fn create_binding(
    ws: MessagingWorkspace,
    Form(form): Form<CreateBindingForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_managed_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    let consent_confirmed = matches!(
        form.consent_confirmed.as_deref(),
        Some("true" | "on" | "1" | "yes")
    );
    if !consent_confirmed {
        return Ok((
            StatusCode::BAD_REQUEST,
            render_company_messaging_page(
                &ws,
                Some(company.id),
                None,
                Some(
                    "Explicit manager access-grant confirmation is required before binding a desk.",
                ),
            )
            .await?,
        )
            .into_response());
    }

    let delivery_policy: BindingDeliveryPolicy = match form.delivery_policy.parse() {
        Ok(policy) => policy,
        Err(_) => {
            return Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(
                    &ws,
                    Some(company.id),
                    None,
                    Some("Invalid delivery policy selection."),
                )
                .await?,
            )
                .into_response());
        }
    };

    let channel = ws
        .channel_use_cases
        .get_company_channel(ws.user_id, company.id, form.channel_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Desk not found".into()))?;
    if channel.is_room() {
        return Ok((
            StatusCode::BAD_REQUEST,
            render_company_messaging_page(
                &ws,
                Some(company.id),
                None,
                Some("Rooms cannot be bound to external chat conversations from this form."),
            )
            .await?,
        )
            .into_response());
    }

    let inst_id = InstallationId::new(form.installation_id);
    let installation = ws
        .installations
        .get_installation(company.id, inst_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Installation not found".into()))?;

    let actor = CreationProvenance::user(ws.user_id);
    let result = match installation.transport {
        TransportKind::Slack => {
            let target_is_public_desk = channel.kind == ChannelKind::Desk
                && channel.access_mode == ChannelAccessMode::Public;
            ws.slack_service
                .link_conversation(SlackBindingRequest {
                    company_id: company.id,
                    installation_id: inst_id,
                    target: AddressTarget::Desk(channel.id),
                    target_is_public_desk,
                    caller_is_company_admin: true,
                    slack_channel_id: form.external_endpoint_key.trim().to_string(),
                    access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
                    delivery_policy,
                    consent_confirmed: true,
                    explicit_public_opt_in: false,
                    granted_by_user_id: ws.user_id,
                    actor,
                })
                .await
        }
        TransportKind::MicrosoftTeams => {
            let service_url = form
                .service_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            ws.teams_service
                .bind_conversation(TeamsBindingRequest {
                    company_id: company.id,
                    installation_id: inst_id,
                    target: AddressTarget::Desk(channel.id),
                    conversation_id: form.external_endpoint_key.trim().to_string(),
                    team_id: None,
                    display_label: form.display_label.trim().to_string(),
                    service_url,
                    conversation_kind: ExternalConversationKind::PrivateChannel,
                    observed_member_count: 1,
                    access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
                    delivery_policy,
                    consent_confirmed: true,
                    granted_by_user_id: ws.user_id,
                    actor,
                })
                .await
        }
        TransportKind::WhatsApp => {
            ws.whatsapp_service
                .bind_phone_number(WhatsAppBindingRequest {
                    company_id: company.id,
                    installation_id: inst_id,
                    target: AddressTarget::Desk(channel.id),
                    phone_number_id: form.external_endpoint_key.trim().to_string(),
                    display_label: form.display_label.trim().to_string(),
                    access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
                    delivery_policy,
                    templates: WhatsAppBindingTemplates::default(),
                    consent_confirmed: true,
                    granted_by_user_id: ws.user_id,
                    actor,
                })
                .await
        }
        TransportKind::Email => Err(AppError::BadRequest(
            "Email bindings are managed automatically per desk.".into(),
        )),
    };

    match result {
        Ok(binding) => {
            let notice = format!(
                "Bound {} endpoint '{}' to desk '{}' with recorded manager consent.",
                binding.transport.as_str(),
                binding.external_endpoint_key.as_str(),
                channel.name
            );
            Ok(
                render_company_messaging_page(&ws, Some(company.id), Some(&notice), None)
                    .await?
                    .into_response(),
            )
        }
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

/// Issues the member a one-time code to send from their chat account to the bot in a 1:1 chat.
/// The link is made when that message arrives, proving the member controls the account; nothing
/// typed here is ever trusted as an account ID (finding 01 #2).
#[instrument(skip_all)]
async fn link_identity(
    ws: MessagingWorkspace,
    Form(form): Form<LinkIdentityForm>,
) -> AppResult<Response> {
    let (_, access) =
        load_readable_company(&ws.company_use_cases, ws.user_id, Some(form.company_id)).await?;
    let Some(CompanyAccess { company, .. }) = access else {
        return Err(AppError::NotFound("Company not found".into()));
    };

    let inst_id = InstallationId::new(form.installation_id);
    let installation = ws
        .installations
        .get_installation(company.id, inst_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Installation not found".into()))?;

    let issued = issue_identity_link_code(
        ws.identities.as_ref(),
        company.id,
        ws.user_id,
        inst_id,
        Utc::now(),
    )
    .await;
    match issued {
        Ok(issued) => {
            let view = LinkCodeView {
                code: issued.code.as_str().to_string(),
                transport: installation.transport,
                installation_name: installation.display_name.clone(),
                whatsapp_number: installation
                    .metadata
                    .get("display_phone_number")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned),
            };
            let page = render_messaging_page(&ws, Some(company.id), None, None, Some(&view))
                .await?
                .into_response();
            Ok(no_store(page))
        }
        Err(error) => {
            let msg = safe_feedback(&error);
            Ok((
                StatusCode::BAD_REQUEST,
                render_company_messaging_page(&ws, Some(company.id), None, Some(&msg)).await?,
            )
                .into_response())
        }
    }
}

/// The link code is a secret for ten minutes: keep the page out of every cache.
fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

async fn render_company_messaging_page(
    ws: &MessagingWorkspace,
    company_id: Option<Uuid>,
    notice: Option<&str>,
    error: Option<&str>,
) -> AppResult<Html<String>> {
    render_messaging_page(ws, company_id, notice, error, None).await
}

async fn render_messaging_page(
    ws: &MessagingWorkspace,
    company_id: Option<Uuid>,
    notice: Option<&str>,
    error: Option<&str>,
    link_code: Option<&LinkCodeView>,
) -> AppResult<Html<String>> {
    let account = load_account(&ws.user_use_cases, ws.user_id).await?;
    let account_email = EmailAddress::from(account.email.as_str());
    let viewer = workspace_user(&account, &account_email, &ws.config);

    let (companies, access) =
        load_readable_company(&ws.company_use_cases, ws.user_id, company_id).await?;
    let Some(access) = access else {
        return Ok(Html(pages::mailbox_no_company_page(&viewer)));
    };
    let can_manage = access.membership.administers_company();
    let viewer = viewer.with_company_access(&access);
    let company = access.company;

    let mut installations = ws.installations.list_installations(company.id).await?;
    let (bindings, channels, diagnostics) = if can_manage {
        let bindings = ws
            .channel_bindings
            .list_bindings_for_company(company.id)
            .await?;
        let channels = ws
            .channel_use_cases
            .list_company_channels(ws.user_id, company.id)
            .await?;
        let diagnostics = Some(load_diagnostics(ws, company.id).await?);
        (bindings, channels, diagnostics)
    } else {
        // Non-managers only see active installations in the identity-linking picker;
        // private desk bindings and company-wide delivery diagnostics are never loaded.
        installations.retain(|inst| inst.status == InstallationStatus::Active);
        (Vec::new(), Vec::new(), None)
    };

    let linked_accounts: Vec<PrincipalIdentity> = ws
        .identities
        .list_verified_identities_for_user(company.id, ws.user_id)
        .await?
        .into_iter()
        .filter(|identity| identity.transport != TransportKind::Email)
        .collect();

    Ok(Html(messaging_integrations_page(
        &MessagingIntegrationsPage {
            user: &viewer,
            companies: &companies,
            company: &company,
            can_manage,
            installations: &installations,
            bindings: &bindings,
            channels: &channels,
            diagnostics: diagnostics.as_ref(),
            notice,
            error,
            link_code,
            linked_accounts: &linked_accounts,
        },
    )))
}

async fn load_diagnostics(
    ws: &MessagingWorkspace,
    company_id: Uuid,
) -> AppResult<MessagingDiagnosticsSummary> {
    let mut registered_transports: Vec<TransportKind> = ws.transports.registered().collect();
    registered_transports.sort_by_key(|t| t.as_str());

    let (
        delivered_count,
        pending_count,
        retryable_count,
        rate_limited_count,
        outcome_unknown_count,
        dead_letter_count,
    ): (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        r#"SELECT
               COUNT(*) FILTER (WHERE status = 'delivered'),
               COUNT(*) FILTER (WHERE status = 'pending'),
               COUNT(*) FILTER (WHERE status = 'retryable'),
               COUNT(*) FILTER (WHERE status = 'retryable' AND last_error_class = 'rate_limited'),
               COUNT(*) FILTER (WHERE status = 'outcome_unknown'),
               COUNT(*) FILTER (WHERE status = 'dead_letter')
           FROM message_deliveries
          WHERE company_id = $1
            AND transport IN ('slack', 'microsoft_teams', 'whatsapp')"#,
    )
    .bind(company_id)
    .fetch_one(&ws.db)
    .await
    .map_err(AppError::from)?;

    Ok(MessagingDiagnosticsSummary {
        registered_transports,
        slack_configured: ws.slack_config.oauth_configured(),
        teams_configured: ws.teams_config.is_configured(),
        whatsapp_configured: ws.whatsapp_config.app_secret.is_some()
            || ws.whatsapp_config.verify_token.is_some(),
        delivered_count,
        pending_count,
        retryable_count,
        rate_limited_count,
        outcome_unknown_count,
        dead_letter_count,
    })
}

fn safe_feedback(error: &AppError) -> String {
    match error {
        AppError::BadRequest(msg)
        | AppError::Conflict(msg)
        | AppError::Forbidden(msg)
        | AppError::NotFound(msg) => msg.clone(),
        _ => "Messaging integration request failed. Please try again.".into(),
    }
}
