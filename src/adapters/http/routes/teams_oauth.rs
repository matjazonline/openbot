//! Authenticated Microsoft Teams Entra / Bot Framework installation, clean disconnect,
//! manager-consent conversation binding, and verified AAD Object ID identity-linking routes.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use chrono::Utc;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    adapters::{
        http::{app_state::AppState, auth::AuthenticatedUser},
        protocols::teams::{ConnectTeamsInstallationRequest, TeamsBindingRequest},
    },
    app_error::{AppError, AppResult},
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, ExternalConversationKind, InstallationId,
        },
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/companies/{company_id}/integrations/teams/install",
            get(begin_teams_install),
        )
        .route(
            "/api/integrations/teams/callback",
            get(complete_teams_admin_consent),
        )
        .route(
            "/api/companies/{company_id}/integrations/teams/connect",
            post(connect_teams_installation),
        )
        .route(
            "/api/companies/{company_id}/integrations/teams/{installation_id}/disconnect",
            post(disconnect_teams_installation),
        )
        .route(
            "/api/companies/{company_id}/integrations/teams/{installation_id}/bindings",
            post(link_teams_conversation),
        )
        .route(
            "/ui/profile/identities/teams",
            post(link_profile_teams_identity),
        )
}

#[derive(Deserialize)]
struct BeginInstallQuery {
    #[serde(default)]
    tenant_id: Option<String>,
}

#[derive(Deserialize)]
struct AdminConsentCallbackQuery {
    tenant: String,
    state: String,
    admin_consent: String,
}

#[derive(Serialize)]
struct BeginInstallResponse {
    admin_consent_url: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectTeamsBody {
    tenant_id: String,
    app_id: String,
    client_secret: String,
    service_url: String,
    display_name: String,
    #[serde(default)]
    bot_name: Option<String>,
    #[serde(default)]
    granted_scopes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkTeamsBindingBody {
    channel_id: Uuid,
    conversation_id: String,
    #[serde(default)]
    team_id: Option<String>,
    #[serde(default)]
    service_url: Option<String>,
    #[serde(default)]
    display_label: String,
    conversation_kind: ExternalConversationKind,
    #[serde(default)]
    observed_member_count: u32,
    access_policy: BindingAccessPolicy,
    delivery_policy: BindingDeliveryPolicy,
    consent_confirmed: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkProfileTeamsIdentityBody {
    company_id: Uuid,
    installation_id: Uuid,
    aad_object_id: String,
}

async fn require_company_admin(state: &AppState, company_id: Uuid, user_id: Uuid) -> AppResult<()> {
    let context = state
        .participant_access
        .access_context_for_user(company_id, user_id)
        .await?;
    match context {
        Some(ctx) if ctx.membership.administers_company() => Ok(()),
        _ => Err(AppError::NotFound("Company not found.".into())),
    }
}

async fn begin_teams_install(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Query(query): Query<BeginInstallQuery>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let (admin_consent_url, consent_state) = state.teams_service.begin_admin_consent(
        company_id,
        user.id,
        query.tenant_id.as_deref(),
        Utc::now(),
    )?;
    Ok((
        StatusCode::OK,
        Json(BeginInstallResponse {
            admin_consent_url,
            state: consent_state,
        }),
    ))
}

async fn complete_teams_admin_consent(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(query): Query<AdminConsentCallbackQuery>,
) -> AppResult<impl IntoResponse> {
    let verified = state.teams_service.verify_admin_consent_callback(
        &query.state,
        &query.tenant,
        &query.admin_consent,
        user.id,
        Utc::now(),
    )?;
    require_company_admin(&state, verified.company_id, user.id).await?;
    Ok((StatusCode::OK, Json(verified)))
}

async fn connect_teams_installation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(body): Json<ConnectTeamsBody>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    if body.client_secret.trim().is_empty() {
        return Err(AppError::BadRequest(
            "Teams Bot client_secret is required.".into(),
        ));
    }
    let installation = state
        .teams_service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: body.tenant_id,
            app_id: body.app_id,
            client_secret: SecretString::from(body.client_secret),
            service_url: body.service_url,
            display_name: body.display_name,
            bot_name: body.bot_name,
            granted_scopes: body.granted_scopes,
            actor: CreationProvenance::user(user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(installation)))
}

async fn disconnect_teams_installation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let revoked = state
        .teams_service
        .disconnect_installation(
            company_id,
            InstallationId::new(installation_id),
            CreationProvenance::user(user.id),
        )
        .await?;
    Ok((StatusCode::OK, Json(revoked)))
}

async fn link_teams_conversation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<LinkTeamsBindingBody>,
) -> AppResult<impl IntoResponse> {
    let context = state
        .participant_access
        .access_context_for_user(company_id, user.id)
        .await?;
    let Some(_ctx) = context.filter(|c| c.membership.is_team()) else {
        return Err(AppError::NotFound("Company not found.".into()));
    };
    let channel = state
        .channel_use_cases
        .get_company_channel(user.id, company_id, body.channel_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Channel not found.".into()))?;

    let binding = state
        .teams_service
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: InstallationId::new(installation_id),
            target: AddressTarget::Desk(channel.id),
            conversation_id: body.conversation_id,
            team_id: body.team_id,
            service_url: body.service_url,
            display_label: body.display_label,
            conversation_kind: body.conversation_kind,
            observed_member_count: body.observed_member_count,
            access_policy: body.access_policy,
            delivery_policy: body.delivery_policy,
            consent_confirmed: body.consent_confirmed,
            granted_by_user_id: user.id,
            actor: CreationProvenance::user(user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(binding)))
}

async fn link_profile_teams_identity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<LinkProfileTeamsIdentityBody>,
) -> AppResult<impl IntoResponse> {
    // Enforce active company membership BEFORE touching installations (03WM-C002).
    let is_member = state
        .participant_access
        .access_context_for_user(body.company_id, user.id)
        .await?
        .is_some_and(|ctx| ctx.membership.is_team());
    if !is_member {
        return Err(AppError::NotFound("Company not found.".into()));
    }
    let linked = state
        .teams_service
        .link_member_teams_identity(
            body.company_id,
            InstallationId::new(body.installation_id),
            user.id,
            &body.aad_object_id,
        )
        .await?;
    Ok((StatusCode::OK, Json(linked)))
}
