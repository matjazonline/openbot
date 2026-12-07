//! Authenticated Slack OAuth installation, clean disconnect, manager-consent channel binding,
//! and explicit member Slack identity linking routes.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    adapters::{
        http::{app_state::AppState, auth::AuthenticatedUser},
        protocols::slack::SlackBindingRequest,
    },
    app_error::{AppError, AppResult},
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        transport::{BindingAccessPolicy, BindingDeliveryPolicy, InstallationId},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/companies/{company_id}/integrations/slack/install",
            get(begin_slack_install),
        )
        .route(
            "/api/integrations/slack/oauth/callback",
            get(complete_slack_install),
        )
        .route(
            "/api/companies/{company_id}/integrations/slack/{installation_id}/disconnect",
            post(disconnect_slack_installation),
        )
        .route(
            "/api/companies/{company_id}/integrations/slack/{installation_id}/bindings",
            post(link_slack_conversation),
        )
        .route(
            "/ui/profile/identities/slack",
            post(link_profile_slack_identity),
        )
}

#[derive(Serialize)]
struct BeginInstallResponse {
    authorize_url: String,
    state: String,
}

#[derive(Deserialize)]
struct OAuthCallbackQuery {
    code: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkSlackBindingBody {
    channel_id: Uuid,
    slack_channel_id: String,
    access_policy: BindingAccessPolicy,
    delivery_policy: BindingDeliveryPolicy,
    consent_confirmed: bool,
    #[serde(default)]
    explicit_public_opt_in: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkProfileSlackIdentityBody {
    company_id: Uuid,
    installation_id: Uuid,
    slack_user_id: String,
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

async fn begin_slack_install(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let (authorize_url, oauth_state) =
        state
            .slack_service
            .begin_install(company_id, user.id, Utc::now())?;
    Ok((
        StatusCode::OK,
        Json(BeginInstallResponse {
            authorize_url,
            state: oauth_state,
        }),
    ))
}

async fn complete_slack_install(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Query(query): Query<OAuthCallbackQuery>,
) -> AppResult<impl IntoResponse> {
    let now = Utc::now();
    // Verify state first so we can check the caller still administers the company in the state.
    let verified = state.slack_state_codec.verify(&query.state, now)?;
    if verified.user_id != user.id {
        return Err(AppError::Forbidden(
            "Slack OAuth callback does not match the signed-in user.".into(),
        ));
    }
    require_company_admin(&state, verified.company_id, user.id).await?;
    let installation = state
        .slack_service
        .complete_install(&query.code, &query.state, user.id, now)
        .await?;
    Ok((StatusCode::OK, Json(installation)))
}

async fn disconnect_slack_installation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let revoked = state
        .slack_service
        .disconnect_installation(
            company_id,
            InstallationId::new(installation_id),
            CreationProvenance::user(user.id),
        )
        .await?;
    Ok((StatusCode::OK, Json(revoked)))
}

async fn link_slack_conversation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<LinkSlackBindingBody>,
) -> AppResult<impl IntoResponse> {
    let context = state
        .participant_access
        .access_context_for_user(company_id, user.id)
        .await?;
    let Some(ctx) = context.filter(|c| c.membership.is_team()) else {
        return Err(AppError::NotFound("Company not found.".into()));
    };
    let channel = state
        .channel_use_cases
        .get_company_channel(user.id, company_id, body.channel_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Channel not found.".into()))?;
    let target_is_public_desk = channel.kind == crate::entities::channel::ChannelKind::Desk
        && channel.access_mode == crate::entities::channel::ChannelAccessMode::Public;

    let binding = state
        .slack_service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: InstallationId::new(installation_id),
            target: AddressTarget::Desk(channel.id),
            target_is_public_desk,
            caller_is_company_admin: ctx.membership.administers_company(),
            explicit_public_opt_in: body.explicit_public_opt_in,
            slack_channel_id: body.slack_channel_id,
            access_policy: body.access_policy,
            delivery_policy: body.delivery_policy,
            consent_confirmed: body.consent_confirmed,
            granted_by_user_id: user.id,
            actor: CreationProvenance::user(user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(binding)))
}

async fn link_profile_slack_identity(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Json(body): Json<LinkProfileSlackIdentityBody>,
) -> AppResult<impl IntoResponse> {
    // Enforce company membership before touching any installation or credential so non-members
    // receive an opaque 404 with zero installation-existence oracle (WM-P02-B1-R1-F1).
    let is_member = state
        .participant_access
        .access_context_for_user(body.company_id, user.id)
        .await?
        .is_some_and(|ctx| ctx.membership.is_team());
    if !is_member {
        return Err(AppError::NotFound("Company not found.".into()));
    }
    let linked = state
        .slack_service
        .link_member_slack_identity(
            body.company_id,
            InstallationId::new(body.installation_id),
            user.id,
            &body.slack_user_id,
        )
        .await?;
    Ok((StatusCode::OK, Json(linked)))
}
