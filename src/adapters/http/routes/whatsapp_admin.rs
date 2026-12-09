//! Authenticated WhatsApp Business Account installation, disconnect, and phone-number desk binding
//! routes. Members link their WhatsApp number with a one-time code on the messaging page.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::IntoResponse,
    routing::post,
};
use secrecy::SecretString;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    adapters::{
        http::{app_state::AppState, auth::AuthenticatedUser},
        protocols::whatsapp::{
            ConnectWhatsAppInstallationRequest, WhatsAppBindingRequest, WhatsAppBindingTemplates,
        },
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
            "/api/companies/{company_id}/integrations/whatsapp/connect",
            post(connect_whatsapp_installation),
        )
        .route(
            "/api/companies/{company_id}/integrations/whatsapp/{installation_id}/disconnect",
            post(disconnect_whatsapp_installation),
        )
        .route(
            "/api/companies/{company_id}/integrations/whatsapp/{installation_id}/bindings",
            post(link_whatsapp_number),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectWhatsAppBody {
    waba_id: String,
    phone_number_id: String,
    #[serde(default)]
    display_phone_number: Option<String>,
    display_name: String,
    access_token: String,
    app_secret: String,
    verify_token: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkWhatsAppBindingBody {
    channel_id: Uuid,
    phone_number_id: String,
    #[serde(default)]
    display_label: String,
    access_policy: BindingAccessPolicy,
    delivery_policy: BindingDeliveryPolicy,
    #[serde(default)]
    templates: WhatsAppBindingTemplates,
    consent_confirmed: bool,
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

async fn connect_whatsapp_installation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(body): Json<ConnectWhatsAppBody>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let installation = state
        .whatsapp_service
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id,
            waba_id: body.waba_id,
            phone_number_id: body.phone_number_id,
            display_phone_number: body.display_phone_number,
            display_name: body.display_name,
            access_token: SecretString::from(body.access_token),
            app_secret: SecretString::from(body.app_secret),
            verify_token: SecretString::from(body.verify_token),
            actor: CreationProvenance::user(user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(installation)))
}

async fn disconnect_whatsapp_installation(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    require_company_admin(&state, company_id, user.id).await?;
    let revoked = state
        .whatsapp_service
        .disconnect_installation(
            company_id,
            InstallationId::new(installation_id),
            CreationProvenance::user(user.id),
        )
        .await?;
    Ok((StatusCode::OK, Json(revoked)))
}

async fn link_whatsapp_number(
    State(state): State<AppState>,
    user: AuthenticatedUser,
    Path((company_id, installation_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<LinkWhatsAppBindingBody>,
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
        .whatsapp_service
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: InstallationId::new(installation_id),
            target: AddressTarget::Desk(channel.id),
            phone_number_id: body.phone_number_id,
            display_label: body.display_label,
            access_policy: body.access_policy,
            delivery_policy: body.delivery_policy,
            templates: body.templates,
            consent_confirmed: body.consent_confirmed,
            granted_by_user_id: user.id,
            actor: CreationProvenance::user(user.id),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(binding)))
}
