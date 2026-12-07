//! Slack OAuth v2 install lifecycle, explicit manager-consent conversation bindings, and
//! explicit member Slack identity linking.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    client::{SlackApiClient, SlackApiError, SlackConversationInfo},
    config::SlackAppConfig,
};
use crate::{
    app_error::{AppError, AppResult},
    application::ports::{
        integration::{BindingStatusChange, BindingWrite, ChannelBindingPersistence},
        participant::{ParticipantIdentityLinker, PrincipalAccessPersistence},
    },
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        participant::PrincipalIdentity,
        transport::{
            BindingAccessGrant, BindingAccessPolicy, BindingAccessSnapshot, BindingChangeReason,
            BindingDeliveryPolicy, BindingStatus, ChannelBinding, EndpointNamespace,
            ExternalConversationKind, ExternalEndpointKey, ExternalTenantKey, IdentityNamespace,
            IdentitySubject, InstallationId, InstallationStatus, IntegrationCredentialKind,
            IntegrationInstallation, QualifiedIdentity, TransportKind,
        },
    },
    use_cases::{
        integration::{
            CredentialScope, InstallationCredentialStore, InstallationPersistence,
            InstallationStatusChange, InstallationWrite, IntegrationUseCases,
        },
        participant::IdentityResolution,
    },
};

const OAUTH_STATE_PURPOSE: &str = "openbot-slack-oauth/v1";
const OAUTH_STATE_TTL_SECS: i64 = 600;

/// Signed CSRF state for a Slack OAuth v2 installation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlackOAuthState {
    pub company_id: Uuid,
    pub user_id: Uuid,
    pub nonce: Uuid,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SlackOAuthStateClaims {
    iss: String,
    aud: String,
    purpose: String,
    iat: i64,
    exp: i64,
    state: SlackOAuthState,
}

/// HS256 JWT codec matching the strict invariants of `src/adapters/integrations/oauth_state.rs`
/// (`leeway = 0`, `exp - iat <= 600`, exact claim consistency).
#[derive(Clone)]
pub struct SlackOAuthStateCodec {
    encoding: EncodingKey,
    decoding: DecodingKey,
}

impl SlackOAuthStateCodec {
    pub fn new(secret: &str) -> Self {
        Self {
            encoding: EncodingKey::from_secret(secret.as_bytes()),
            decoding: DecodingKey::from_secret(secret.as_bytes()),
        }
    }

    pub fn issue(&self, company_id: Uuid, user_id: Uuid, now: DateTime<Utc>) -> AppResult<String> {
        let state = SlackOAuthState {
            company_id,
            user_id,
            nonce: Uuid::new_v4(),
            issued_at: now,
            expires_at: now + Duration::seconds(OAUTH_STATE_TTL_SECS),
        };
        let claims = SlackOAuthStateClaims {
            iss: OAUTH_STATE_PURPOSE.into(),
            aud: OAUTH_STATE_PURPOSE.into(),
            purpose: OAUTH_STATE_PURPOSE.into(),
            iat: state.issued_at.timestamp(),
            exp: state.expires_at.timestamp(),
            state,
        };
        let token = jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .map_err(|_| AppError::Internal("Failed to sign Slack OAuth state".into()))?;
        if token.len() > 4096 {
            return Err(AppError::Internal(
                "Signed Slack OAuth state exceeded bound".into(),
            ));
        }
        Ok(token)
    }

    pub fn verify(&self, token: &str, now: DateTime<Utc>) -> AppResult<SlackOAuthState> {
        if token.len() > 4096 {
            return Err(AppError::BadRequest("Invalid Slack OAuth state".into()));
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        validation.validate_exp = false;
        validation.set_audience(&[OAUTH_STATE_PURPOSE]);
        validation.set_issuer(&[OAUTH_STATE_PURPOSE]);
        let claims =
            jsonwebtoken::decode::<SlackOAuthStateClaims>(token, &self.decoding, &validation)
                .map_err(|_| AppError::Forbidden("Invalid or tampered Slack OAuth state".into()))?
                .claims;
        let now_ts = now.timestamp();
        if claims.purpose != OAUTH_STATE_PURPOSE
            || claims.iat > now_ts
            || claims.exp <= now_ts
            || claims.exp <= claims.iat
            || claims.exp - claims.iat > OAUTH_STATE_TTL_SECS
            || claims.state.issued_at.timestamp() != claims.iat
            || claims.state.expires_at.timestamp() != claims.exp
        {
            return Err(AppError::Forbidden(
                "Expired or invalid Slack OAuth state".into(),
            ));
        }
        Ok(claims.state)
    }
}

/// Request to bind one Slack conversation to a company Desk or Room after explicit consent.
#[derive(Debug, Clone)]
pub struct SlackBindingRequest {
    pub company_id: Uuid,
    pub installation_id: InstallationId,
    pub target: AddressTarget,
    pub target_is_public_desk: bool,
    pub caller_is_company_admin: bool,
    pub explicit_public_opt_in: bool,
    pub slack_channel_id: String,
    pub access_policy: BindingAccessPolicy,
    pub delivery_policy: BindingDeliveryPolicy,
    /// Must be `true` after showing member count & disclosure notice to the manager.
    pub consent_confirmed: bool,
    pub granted_by_user_id: Uuid,
    pub actor: CreationProvenance,
}

/// Validates whether a Slack conversation may be bound under v1 safety rules.
///
/// - Archived channels are always rejected.
/// - Private non-shared channels bind to a Desk or Room after explicit manager consent.
/// - Direct messages (`is_im`) bind as `DirectMessage`.
/// - Public channels and Slack Connect (`is_shared` / `is_ext_shared` / `is_org_shared`) stay
///   rejected unless a company admin explicitly opts a `@public` desk into them.
pub fn validate_slack_conversation_for_binding(
    info: &SlackConversationInfo,
    target_is_public_desk: bool,
    caller_is_company_admin: bool,
    explicit_public_opt_in: bool,
) -> AppResult<ExternalConversationKind> {
    if info.is_archived {
        return Err(AppError::BadRequest(
            "Archived Slack conversations cannot be bound.".into(),
        ));
    }
    let is_external_or_shared = info.is_shared || info.is_ext_shared || info.is_org_shared;
    if info.is_im {
        if is_external_or_shared {
            return Err(AppError::BadRequest(
                "Shared or Slack Connect direct messages are not supported.".into(),
            ));
        }
        return Ok(ExternalConversationKind::DirectMessage);
    }
    if info.is_mpim {
        return Err(AppError::BadRequest(
            "Group direct messages (mpim) cannot be bound; use a private Slack channel instead."
                .into(),
        ));
    }
    if info.is_private && !is_external_or_shared {
        return Ok(ExternalConversationKind::PrivateChannel);
    }
    if is_external_or_shared {
        if target_is_public_desk && caller_is_company_admin && explicit_public_opt_in {
            return Ok(ExternalConversationKind::PublicChannel);
        }
        return Err(AppError::BadRequest(
            "Shared and Slack Connect conversations are rejected unless a company admin explicitly opts a @public desk into them."
                .into(),
        ));
    }
    // Standard public channel (`!is_private && !is_shared`).
    if target_is_public_desk && caller_is_company_admin && explicit_public_opt_in {
        return Ok(ExternalConversationKind::PublicChannel);
    }
    Err(AppError::BadRequest(
        "Public Slack channels are rejected in v1 unless a company admin explicitly opts a @public desk into them."
            .into(),
    ))
}

#[derive(Clone)]
pub struct SlackInstallationService {
    config: Arc<SlackAppConfig>,
    api: SlackApiClient,
    state_codec: SlackOAuthStateCodec,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    identities: Arc<dyn ParticipantIdentityLinker>,
    participant_access: Arc<dyn PrincipalAccessPersistence>,
}

impl SlackInstallationService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: Arc<SlackAppConfig>,
        api: SlackApiClient,
        state_codec: SlackOAuthStateCodec,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        identities: Arc<dyn ParticipantIdentityLinker>,
        participant_access: Arc<dyn PrincipalAccessPersistence>,
    ) -> Self {
        Self {
            config,
            api,
            state_codec,
            installations,
            credentials,
            bindings,
            identities,
            participant_access,
        }
    }

    pub fn config(&self) -> &SlackAppConfig {
        &self.config
    }

    pub fn api(&self) -> &SlackApiClient {
        &self.api
    }

    /// Generates the Slack OAuth v2 authorize URL carrying a short-lived signed CSRF `state`.
    pub fn begin_install(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        now: DateTime<Utc>,
    ) -> AppResult<(String, String)> {
        let client_id = self.config.client_id.as_deref().ok_or_else(|| {
            AppError::ServiceUnavailable("Slack OAuth is not configured on this deployment.".into())
        })?;
        let state = self.state_codec.issue(company_id, user_id, now)?;
        let scope = self.config.bot_scopes.join(",");
        let mut params = vec![
            ("client_id", client_id.to_string()),
            ("scope", scope),
            ("state", state.clone()),
        ];
        if let Some(redirect) = &self.config.redirect_uri {
            params.push(("redirect_uri", redirect.clone()));
        }
        let query = serde_urlencoded::to_string(&params)
            .map_err(|_| AppError::Internal("Failed to encode Slack OAuth URL".into()))?;
        let url = format!("{}?{query}", self.config.oauth_authorize_url);
        Ok((url, state))
    }

    /// Verifies signed CSRF state, exchanges the Slack OAuth v2 code, persists the workspace
    /// installation and encrypted bot token (plus signing secret if configured), and rejects
    /// cross-company workspace hijacks with `Conflict`.
    pub async fn complete_install(
        &self,
        code: &str,
        state_token: &str,
        acting_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> AppResult<IntegrationInstallation> {
        let state = self.state_codec.verify(state_token, now)?;
        if state.user_id != acting_user_id {
            return Err(AppError::Forbidden(
                "Slack OAuth callback does not match the signed-in user.".into(),
            ));
        }
        let client_id = self.config.client_id.as_deref().ok_or_else(|| {
            AppError::ServiceUnavailable("Slack OAuth is not configured on this deployment.".into())
        })?;
        let client_secret = self.config.client_secret.as_ref().ok_or_else(|| {
            AppError::ServiceUnavailable("Slack OAuth is not configured on this deployment.".into())
        })?;

        let token_response = self
            .api
            .oauth_v2_access(
                client_id,
                client_secret,
                code,
                self.config.redirect_uri.as_deref(),
            )
            .await
            .map_err(map_slack_api_error)?;

        let tenant_key = ExternalTenantKey::parse(&token_response.team_id)
            .map_err(|error| AppError::BadRequest(format!("Invalid Slack team id: {error}")))?;

        let mut metadata = json!({
            "bot_user_id": token_response.bot_user_id,
        });
        if let Some(app_id) = &token_response.app_id {
            metadata["app_id"] = json!(app_id);
        }

        let installation = self
            .installations
            .install(InstallationWrite {
                company_id: state.company_id,
                transport: TransportKind::Slack,
                external_tenant_key: tenant_key,
                display_name: token_response.team_name,
                granted_scopes: token_response.granted_scopes,
                metadata,
                actor: CreationProvenance::user(acting_user_id),
            })
            .await?;

        self.credentials
            .store_credential(
                &CredentialScope {
                    company_id: state.company_id,
                    installation_id: installation.id,
                    transport: TransportKind::Slack,
                    kind: IntegrationCredentialKind::BotAccessToken,
                },
                token_response.bot_access_token,
            )
            .await?;

        if let Some(signing_secret) = &self.config.signing_secret {
            self.credentials
                .store_credential(
                    &CredentialScope {
                        company_id: state.company_id,
                        installation_id: installation.id,
                        transport: TransportKind::Slack,
                        kind: IntegrationCredentialKind::WebhookSigningSecret,
                    },
                    signing_secret.clone(),
                )
                .await?;
        }

        Ok(installation)
    }

    /// Cleanly disconnects a Slack installation: disables all active/paused bindings with
    /// `BindingChangeReason::InstallationRevoked`, revokes the bot token best-effort, deletes
    /// stored encrypted credentials, and marks the installation `Revoked` without touching any
    /// canonical threads or messages.
    pub async fn disconnect_installation(
        &self,
        company_id: Uuid,
        installation_id: InstallationId,
        actor: CreationProvenance,
    ) -> AppResult<IntegrationInstallation> {
        let Some(installation) = self
            .installations
            .get_installation(company_id, installation_id)
            .await?
        else {
            return Err(AppError::NotFound("Slack installation not found.".into()));
        };
        if installation.transport != TransportKind::Slack {
            return Err(AppError::BadRequest(
                "Installation is not a Slack workspace.".into(),
            ));
        }

        let bindings = self.bindings.list_bindings_for_company(company_id).await?;
        let use_cases = IntegrationUseCases::new(self.installations.clone(), self.bindings.clone());
        for binding in bindings {
            if binding.installation_id == Some(installation_id)
                && matches!(
                    binding.status,
                    BindingStatus::Active | BindingStatus::Paused
                )
            {
                use_cases
                    .change_binding_status(BindingStatusChange {
                        company_id,
                        binding_id: binding.id,
                        status: BindingStatus::Disabled,
                        reason: Some(BindingChangeReason::InstallationRevoked),
                        actor: actor.clone(),
                    })
                    .await?;
            }
        }

        let token_scope = CredentialScope {
            company_id,
            installation_id,
            transport: TransportKind::Slack,
            kind: IntegrationCredentialKind::BotAccessToken,
        };
        if let Ok(Some(token)) = self.credentials.read_credential(&token_scope).await {
            let _ = self.api.auth_revoke(&token).await;
        }
        let _ = self.credentials.delete_credential(&token_scope).await?;
        let _ = self
            .credentials
            .delete_credential(&CredentialScope {
                company_id,
                installation_id,
                transport: TransportKind::Slack,
                kind: IntegrationCredentialKind::WebhookSigningSecret,
            })
            .await?;

        self.installations
            .set_installation_status(InstallationStatusChange {
                company_id,
                installation_id,
                status: InstallationStatus::Revoked,
                actor,
            })
            .await
    }

    /// Queries Slack for conversation metadata, validates v1 privacy/shared/archived rules,
    /// enforces explicit manager confirmation, and creates the audited `channel_bindings` row.
    pub async fn link_conversation(
        &self,
        request: SlackBindingRequest,
    ) -> AppResult<ChannelBinding> {
        if !request.consent_confirmed {
            return Err(AppError::BadRequest(
                "Explicit manager confirmation of the member count and disclosure notice is required before linking a Slack conversation."
                    .into(),
            ));
        }
        let Some(installation) = self
            .installations
            .get_installation(request.company_id, request.installation_id)
            .await?
        else {
            return Err(AppError::NotFound("Slack installation not found.".into()));
        };
        if installation.transport != TransportKind::Slack || !installation.is_usable() {
            return Err(AppError::BadRequest(
                "Slack installation is not active and cannot take new channel links.".into(),
            ));
        }
        let token = self
            .credentials
            .read_credential(&CredentialScope {
                company_id: request.company_id,
                installation_id: request.installation_id,
                transport: TransportKind::Slack,
                kind: IntegrationCredentialKind::BotAccessToken,
            })
            .await?
            .ok_or_else(|| {
                AppError::BadRequest("Slack installation has no stored bot token.".into())
            })?;

        let info = self
            .api
            .conversations_info(&token, &request.slack_channel_id)
            .await
            .map_err(map_slack_api_error)?;

        self.link_verified_conversation_info(&installation, &info, request)
            .await
    }

    /// Validates pre-fetched `SlackConversationInfo` and writes the binding + explicit grant.
    pub async fn link_verified_conversation_info(
        &self,
        installation: &IntegrationInstallation,
        info: &SlackConversationInfo,
        request: SlackBindingRequest,
    ) -> AppResult<ChannelBinding> {
        if !request.consent_confirmed {
            return Err(AppError::BadRequest(
                "Explicit manager confirmation of the member count and disclosure notice is required before linking a Slack conversation."
                    .into(),
            ));
        }
        let conversation_kind = validate_slack_conversation_for_binding(
            info,
            request.target_is_public_desk,
            request.caller_is_company_admin,
            request.explicit_public_opt_in,
        )?;
        let namespace = EndpointNamespace::parse(installation.external_tenant_key.as_str())
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let endpoint_key = ExternalEndpointKey::parse(&info.id)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let display_label = if info.name.trim().is_empty() {
            info.id.clone()
        } else if info.is_im {
            format!("DM {}", info.name)
        } else {
            format!("#{}", info.name.trim_start_matches('#'))
        };
        let is_shared = info.is_shared || info.is_ext_shared || info.is_org_shared;
        let member_count = u32::try_from(info.num_members).unwrap_or(u32::MAX);
        let snapshot =
            BindingAccessSnapshot::provider_conversation(info.is_private, is_shared, member_count);
        let access_grant = BindingAccessGrant {
            granted_by_user_id: request.granted_by_user_id,
            granted_at: Utc::now(),
            external_conversation_kind: conversation_kind,
            observed_member_count: member_count,
        };
        let metadata = json!({
            "slack_channel_name": info.name,
            "is_private": info.is_private,
            "is_im": info.is_im,
            "explicit_public_opt_in": request.explicit_public_opt_in,
        });

        let use_cases = IntegrationUseCases::new(self.installations.clone(), self.bindings.clone());
        use_cases
            .link_binding(BindingWrite {
                company_id: request.company_id,
                target: request.target,
                installation_id: Some(installation.id),
                transport: TransportKind::Slack,
                namespace,
                external_endpoint_key: endpoint_key,
                display_label,
                access_policy: request.access_policy,
                delivery_policy: request.delivery_policy,
                access_snapshot: snapshot,
                access_grant: Some(access_grant),
                metadata,
                created_by: request.actor,
            })
            .await
    }

    /// Explicitly links an authenticated company member's Slack user ID to their `person`
    /// principal. Any Slack profile email is recorded strictly as diagnostic metadata, never as
    /// an auto-linking key.
    pub async fn link_member_slack_identity(
        &self,
        company_id: Uuid,
        installation_id: InstallationId,
        user_id: Uuid,
        slack_user_id: &str,
    ) -> AppResult<PrincipalIdentity> {
        // Check active company membership FIRST before looking up any installation,
        // decrypting credentials, or calling Slack's `users.info` API (WM-P02-B1-R1-F1).
        let is_member = self
            .participant_access
            .access_context_for_user(company_id, user_id)
            .await?
            .is_some_and(|ctx| ctx.membership.is_team());
        if !is_member {
            return Err(AppError::Forbidden(
                "Only active members of this company may link an external messaging identity."
                    .into(),
            ));
        }

        let Some(installation) = self
            .installations
            .get_installation(company_id, installation_id)
            .await?
        else {
            return Err(AppError::NotFound("Slack installation not found.".into()));
        };
        if installation.transport != TransportKind::Slack || !installation.is_usable() {
            return Err(AppError::BadRequest(
                "Slack installation is not active.".into(),
            ));
        }
        let trimmed = slack_user_id.trim();
        if trimmed.is_empty() || !trimmed.starts_with(['U', 'W']) {
            return Err(AppError::BadRequest(
                "Slack user ID must start with 'U' or 'W'.".into(),
            ));
        }
        let namespace = IdentityNamespace::parse(installation.external_tenant_key.as_str())
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let subject = IdentitySubject::parse(trimmed)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let identity = QualifiedIdentity::new(TransportKind::Slack, namespace, subject);

        let mut display_label: Option<String> = None;
        let mut claimed_email: Option<String> = None;
        if let Ok(Some(token)) = self
            .credentials
            .read_credential(&CredentialScope {
                company_id,
                installation_id,
                transport: TransportKind::Slack,
                kind: IntegrationCredentialKind::BotAccessToken,
            })
            .await
            && let Ok(profile) = self.api.users_info(&token, trimmed).await
        {
            display_label = Some(profile.display_name);
            claimed_email = profile.email;
        }

        self.identities
            .link_verified_identity(
                company_id,
                user_id,
                &identity,
                display_label.as_deref(),
                claimed_email.as_deref(),
            )
            .await
    }

    /// Records a Slack profile email claim strictly as `provider_profile_claim` (`observed`),
    /// never auto-merging into any `person` principal.
    pub async fn record_slack_profile_claim(
        &self,
        company_id: Uuid,
        team_id: &str,
        slack_user_id: &str,
        display_label: Option<&str>,
        claimed_email: Option<&str>,
    ) -> AppResult<IdentityResolution> {
        let namespace = IdentityNamespace::parse(team_id)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let subject = IdentitySubject::parse(slack_user_id)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let identity = QualifiedIdentity::new(TransportKind::Slack, namespace, subject);
        self.identities
            .record_provider_profile_claim(company_id, &identity, display_label, claimed_email)
            .await
    }
}

fn map_slack_api_error(error: SlackApiError) -> AppError {
    match error {
        SlackApiError::AuthRejected { detail, .. } => AppError::BadRequest(detail),
        SlackApiError::DestinationUnavailable { detail, .. } => AppError::NotFound(detail),
        SlackApiError::InvalidPayload { detail, .. } => AppError::BadRequest(detail),
        SlackApiError::RateLimited { detail, .. } => AppError::ServiceUnavailable(detail),
        SlackApiError::Ambiguous { detail, .. } => AppError::ServiceUnavailable(detail),
        SlackApiError::Http(err) => match err {
            crate::adapters::protocols::chat_kit::ChatHttpError::PolicyRefused { detail } => {
                AppError::BadRequest(detail)
            }
            crate::adapters::protocols::chat_kit::ChatHttpError::ClientRejected {
                detail, ..
            } => AppError::BadRequest(detail),
            crate::adapters::protocols::chat_kit::ChatHttpError::BodyTooLarge { limit } => {
                AppError::BadRequest(format!("Slack response exceeded {limit}-byte bound."))
            }
            crate::adapters::protocols::chat_kit::ChatHttpError::AuthRejected {
                detail, ..
            } => AppError::BadRequest(detail),
            crate::adapters::protocols::chat_kit::ChatHttpError::DestinationUnavailable {
                detail,
                ..
            } => AppError::NotFound(detail),
            crate::adapters::protocols::chat_kit::ChatHttpError::RateLimited { detail, .. }
            | crate::adapters::protocols::chat_kit::ChatHttpError::Ambiguous { detail, .. } => {
                AppError::ServiceUnavailable(detail)
            }
        },
    }
}
