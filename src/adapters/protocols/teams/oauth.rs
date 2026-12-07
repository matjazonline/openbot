//! Microsoft Teams Entra / Bot Framework installation lifecycle, explicit conversation bindings,
//! and verified AAD Object ID (`aadObjectId`) participant identity linking.

use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    client::TeamsBotConnectorClient,
    config::{TeamsAppConfig, canonical_teams_tenant_id},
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
        transport::{
            BindingAccessGrant, BindingAccessPolicy, BindingAccessSnapshot, BindingChangeReason,
            BindingDeliveryPolicy, BindingStatus, ChannelBinding, EndpointNamespace,
            ExternalConversationKind, ExternalEndpointKey, ExternalTenantKey, IdentityNamespace,
            IdentitySubject, InstallationId, InstallationStatus, IntegrationCredentialKind,
            IntegrationInstallation, QualifiedIdentity, TransportKind,
        },
    },
    use_cases::integration::{
        CredentialScope, InstallationCredentialStore, InstallationPersistence,
        InstallationStatusChange, InstallationWrite,
    },
};

const TEAMS_CONSENT_STATE_TTL_MINS: i64 = 15;
const TEAMS_CONSENT_STATE_PURPOSE: &str = "teams_admin_consent_state";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamsConsentStateClaims {
    pub purpose: String,
    pub company_id: Uuid,
    pub user_id: Uuid,
    pub exp: i64,
    pub iat: i64,
}

#[derive(Clone)]
pub struct TeamsConsentStateCodec {
    encoding: EncodingKey,
    decoding: DecodingKey,
}

impl TeamsConsentStateCodec {
    pub fn new(jwt_secret: &str) -> Self {
        let mut key_material = Vec::with_capacity(jwt_secret.len() + 24);
        key_material.extend_from_slice(b"openbot:teams_consent:");
        key_material.extend_from_slice(jwt_secret.as_bytes());
        Self {
            encoding: EncodingKey::from_secret(&key_material),
            decoding: DecodingKey::from_secret(&key_material),
        }
    }

    pub fn issue(&self, company_id: Uuid, user_id: Uuid, now: DateTime<Utc>) -> AppResult<String> {
        let claims = TeamsConsentStateClaims {
            purpose: TEAMS_CONSENT_STATE_PURPOSE.to_string(),
            company_id,
            user_id,
            iat: now.timestamp(),
            exp: (now + Duration::minutes(TEAMS_CONSENT_STATE_TTL_MINS)).timestamp(),
        };
        jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &self.encoding)
            .map_err(|_| AppError::Internal("Failed to sign Teams admin consent state".into()))
    }

    pub fn verify(&self, token: &str, now: DateTime<Utc>) -> AppResult<TeamsConsentStateClaims> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = false;
        let data =
            jsonwebtoken::decode::<TeamsConsentStateClaims>(token, &self.decoding, &validation)
                .map_err(|_| {
                    AppError::BadRequest("Invalid or tampered Teams consent state.".into())
                })?;
        if data.claims.purpose != TEAMS_CONSENT_STATE_PURPOSE {
            return Err(AppError::BadRequest(
                "Invalid Teams consent state purpose.".into(),
            ));
        }
        if data.claims.exp < now.timestamp() {
            return Err(AppError::BadRequest("Teams consent state expired.".into()));
        }
        Ok(data.claims)
    }
}

/// Verified Entra admin consent callback facts ready for final bot credential registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VerifiedTeamsConsentCallback {
    pub company_id: Uuid,
    pub tenant_id: String,
    pub admin_consent_granted: bool,
}
/// Request to connect / register a company's Microsoft 365 tenant and Azure Bot credentials.
#[derive(Debug, Clone)]
pub struct ConnectTeamsInstallationRequest {
    pub company_id: Uuid,
    pub tenant_id: String,
    pub app_id: String,
    pub client_secret: SecretString,
    pub service_url: String,
    pub display_name: String,
    pub bot_name: Option<String>,
    pub granted_scopes: Vec<String>,
    pub actor: CreationProvenance,
}

/// Request to bind one Teams standard channel, private channel, or 1:1 conversation to a Desk or
/// Room with explicit manager consent and a validated `serviceUrl`.
#[derive(Debug, Clone)]
pub struct TeamsBindingRequest {
    pub company_id: Uuid,
    pub installation_id: InstallationId,
    pub target: AddressTarget,
    pub conversation_id: String,
    pub team_id: Option<String>,
    pub service_url: Option<String>,
    pub display_label: String,
    pub conversation_kind: ExternalConversationKind,
    pub observed_member_count: u32,
    pub access_policy: BindingAccessPolicy,
    pub delivery_policy: BindingDeliveryPolicy,
    pub consent_confirmed: bool,
    pub granted_by_user_id: Uuid,
    pub actor: CreationProvenance,
}

#[derive(Clone)]
pub struct TeamsInstallationService {
    config: Arc<TeamsAppConfig>,
    client: TeamsBotConnectorClient,
    state_codec: TeamsConsentStateCodec,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    identities: Arc<dyn ParticipantIdentityLinker>,
    participant_access: Arc<dyn PrincipalAccessPersistence>,
}

impl TeamsInstallationService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        config: Arc<TeamsAppConfig>,
        client: TeamsBotConnectorClient,
        state_codec: TeamsConsentStateCodec,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        identities: Arc<dyn ParticipantIdentityLinker>,
        participant_access: Arc<dyn PrincipalAccessPersistence>,
    ) -> Self {
        Self {
            config,
            client,
            state_codec,
            installations,
            credentials,
            bindings,
            identities,
            participant_access,
        }
    }

    pub fn config(&self) -> &TeamsAppConfig {
        &self.config
    }

    pub fn client(&self) -> &TeamsBotConnectorClient {
        &self.client
    }

    /// Generates the Entra ID admin consent URL carrying a short-lived signed CSRF `state`.
    pub fn begin_admin_consent(
        &self,
        company_id: Uuid,
        user_id: Uuid,
        tenant_hint: Option<&str>,
        now: DateTime<Utc>,
    ) -> AppResult<(String, String)> {
        let app_id = self.config.app_id.as_deref().ok_or_else(|| {
            AppError::ServiceUnavailable("Microsoft Teams bot is not configured.".into())
        })?;
        let state = self.state_codec.issue(company_id, user_id, now)?;
        let tenant_segment = tenant_hint
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or("organizations");
        let mut params = vec![("client_id", app_id.to_string()), ("state", state.clone())];
        if let Some(redirect) = &self.config.redirect_uri {
            params.push(("redirect_uri", redirect.clone()));
        }
        let query = serde_urlencoded::to_string(&params)
            .map_err(|_| AppError::Internal("Failed to encode Teams admin consent URL".into()))?;
        let url = format!(
            "{}/{tenant_segment}/adminconsent?{query}",
            self.config.admin_consent_base_url.trim_end_matches('/')
        );
        Ok((url, state))
    }

    /// Verifies the signed Entra admin consent callback (`state`, `admin_consent`, `tenant`) for
    /// the authenticated user without mutating state until bot credentials are registered.
    pub fn verify_admin_consent_callback(
        &self,
        state_token: &str,
        tenant_id: &str,
        admin_consent: &str,
        acting_user_id: Uuid,
        now: DateTime<Utc>,
    ) -> AppResult<VerifiedTeamsConsentCallback> {
        let state = self.state_codec.verify(state_token, now)?;
        if state.user_id != acting_user_id {
            return Err(AppError::Forbidden(
                "Teams admin consent callback does not match the signed-in user.".into(),
            ));
        }
        if !admin_consent.eq_ignore_ascii_case("true") {
            return Err(AppError::BadRequest(
                "Microsoft 365 admin consent was not granted.".into(),
            ));
        }
        let canonical_tenant =
            canonical_teams_tenant_id(tenant_id).map_err(AppError::BadRequest)?;
        Ok(VerifiedTeamsConsentCallback {
            company_id: state.company_id,
            tenant_id: canonical_tenant,
            admin_consent_granted: true,
        })
    }

    /// Connects a company's Microsoft 365 tenant with tenant pinning, strict `serviceUrl`
    /// allowlist validation, and encrypted Bot Framework client secret storage.
    pub async fn connect_installation(
        &self,
        request: ConnectTeamsInstallationRequest,
    ) -> AppResult<IntegrationInstallation> {
        let canonical_tenant =
            canonical_teams_tenant_id(&request.tenant_id).map_err(AppError::BadRequest)?;
        let app_id = request.app_id.trim();
        let display_name = request.display_name.trim();
        if app_id.is_empty() {
            return Err(AppError::BadRequest("Teams Bot app_id is required.".into()));
        }
        if display_name.is_empty() {
            return Err(AppError::BadRequest(
                "Teams installation display_name is required.".into(),
            ));
        }
        let validated_service_url = self
            .config
            .validate_service_url(&request.service_url)
            .map_err(AppError::BadRequest)?;
        let tenant_key = ExternalTenantKey::parse(&canonical_tenant).map_err(|error| {
            AppError::BadRequest(format!("Invalid Microsoft 365 tenant_id: {error}"))
        })?;

        let mut metadata = json!({
            "app_id": app_id,
            "service_url": validated_service_url,
        });
        if let Some(bot_name) = request
            .bot_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            metadata["bot_name"] = json!(bot_name);
        }

        let installation = self
            .installations
            .install(InstallationWrite {
                company_id: request.company_id,
                transport: TransportKind::MicrosoftTeams,
                external_tenant_key: tenant_key,
                display_name: display_name.to_string(),
                granted_scopes: request.granted_scopes,
                metadata,
                actor: request.actor,
            })
            .await?;

        self.credentials
            .store_credential(
                &CredentialScope {
                    company_id: request.company_id,
                    installation_id: installation.id,
                    transport: TransportKind::MicrosoftTeams,
                    kind: IntegrationCredentialKind::OauthClientSecret,
                },
                request.client_secret,
            )
            .await?;

        Ok(installation)
    }

    /// Cleanly disconnects a Microsoft Teams installation: disables all active/paused Teams
    /// bindings, deletes stored Bot credentials, evicts cached OAuth tokens, and revokes the
    /// installation without deleting canonical threads or messages.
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
            return Err(AppError::NotFound("Teams installation not found.".into()));
        };
        if installation.transport != TransportKind::MicrosoftTeams {
            return Err(AppError::NotFound("Teams installation not found.".into()));
        }

        let bindings = self.bindings.list_bindings_for_company(company_id).await?;
        for binding in bindings {
            if binding.installation_id == Some(installation_id)
                && matches!(
                    binding.status,
                    BindingStatus::Active | BindingStatus::Paused
                )
            {
                self.bindings
                    .set_binding_status(BindingStatusChange {
                        company_id,
                        binding_id: binding.id,
                        status: BindingStatus::Disabled,
                        reason: Some(BindingChangeReason::InstallationRevoked),
                        actor: actor.clone(),
                    })
                    .await?;
            }
        }

        for kind in [
            IntegrationCredentialKind::OauthClientSecret,
            IntegrationCredentialKind::BotAccessToken,
        ] {
            let _ = self
                .credentials
                .delete_credential(&CredentialScope {
                    company_id,
                    installation_id,
                    transport: TransportKind::MicrosoftTeams,
                    kind,
                })
                .await?;
        }
        self.client.invalidate_token(installation_id).await;

        self.installations
            .set_installation_status(InstallationStatusChange {
                company_id,
                installation_id,
                status: InstallationStatus::Revoked,
                actor,
            })
            .await
    }

    /// Binds one Teams standard channel, private channel, or 1:1 conversation to a Desk or Room
    /// with explicit manager consent and validated `serviceUrl`.
    pub async fn bind_conversation(
        &self,
        request: TeamsBindingRequest,
    ) -> AppResult<ChannelBinding> {
        if !request.consent_confirmed {
            return Err(AppError::BadRequest(
                "Explicit manager consent confirmation is required before binding a Teams conversation."
                    .into(),
            ));
        }
        if !matches!(
            request.conversation_kind,
            ExternalConversationKind::PrivateChannel
                | ExternalConversationKind::StandardChannel
                | ExternalConversationKind::DirectMessage
        ) {
            return Err(AppError::BadRequest(format!(
                "Unsupported Teams conversation kind '{}'.",
                request.conversation_kind
            )));
        }

        let Some(installation) = self
            .installations
            .get_installation(request.company_id, request.installation_id)
            .await?
        else {
            return Err(AppError::NotFound("Teams installation not found.".into()));
        };
        if installation.transport != TransportKind::MicrosoftTeams || !installation.is_usable() {
            return Err(AppError::Conflict(
                "Teams installation is not active.".into(),
            ));
        }

        let raw_service_url = request
            .service_url
            .as_deref()
            .or_else(|| {
                installation
                    .metadata
                    .get("service_url")
                    .and_then(|v| v.as_str())
            })
            .ok_or_else(|| {
                AppError::BadRequest("Teams binding requires a validated serviceUrl.".into())
            })?;
        let validated_service_url = self
            .config
            .validate_service_url(raw_service_url)
            .map_err(AppError::BadRequest)?;

        let conversation_id = request.conversation_id.trim();
        let endpoint_key = ExternalEndpointKey::parse(conversation_id)
            .map_err(|err| AppError::BadRequest(format!("Invalid Teams conversation_id: {err}")))?;
        let namespace = EndpointNamespace::parse(installation.external_tenant_key.as_str())
            .map_err(|err| AppError::Internal(format!("Invalid Teams tenant namespace: {err}")))?;

        let is_private = matches!(
            request.conversation_kind,
            ExternalConversationKind::PrivateChannel | ExternalConversationKind::DirectMessage
        );
        let access_snapshot = BindingAccessSnapshot::provider_conversation(
            is_private,
            false,
            request.observed_member_count,
        );
        let access_grant = BindingAccessGrant {
            granted_by_user_id: request.granted_by_user_id,
            granted_at: Utc::now(),
            external_conversation_kind: request.conversation_kind,
            observed_member_count: request.observed_member_count,
        };

        let mut metadata = json!({
            "service_url": validated_service_url,
            "conversation_id": conversation_id,
            "tenant_id": installation.external_tenant_key.as_str(),
        });
        if let Some(team_id) = request
            .team_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            metadata["team_id"] = json!(team_id);
        }

        let display_label = if request.display_label.trim().is_empty() {
            format!("Teams {conversation_id}")
        } else {
            request.display_label.trim().to_string()
        };

        self.bindings
            .create_binding(BindingWrite {
                company_id: request.company_id,
                target: request.target,
                installation_id: Some(request.installation_id),
                transport: TransportKind::MicrosoftTeams,
                namespace,
                external_endpoint_key: endpoint_key,
                display_label,
                access_policy: request.access_policy,
                delivery_policy: request.delivery_policy,
                access_snapshot,
                access_grant: Some(access_grant),
                metadata,
                created_by: request.actor,
            })
            .await
    }

    /// Links a signed-in company member's verified Microsoft Entra AAD Object ID (`aadObjectId`)
    /// to their principal. Enforces active company membership FIRST before looking up the
    /// installation (WM-P02-B1-R1-F1 / 03WM-C002).
    pub async fn link_member_teams_identity(
        &self,
        company_id: Uuid,
        installation_id: InstallationId,
        user_id: Uuid,
        aad_object_id: &str,
    ) -> AppResult<QualifiedIdentity> {
        // 1. Enforce active company team membership BEFORE touching installation records.
        let Some(_access) = self
            .participant_access
            .access_context_for_user(company_id, user_id)
            .await?
            .filter(|ctx| ctx.membership.is_team())
        else {
            return Err(AppError::Forbidden(
                "Only active company members may link a Microsoft Teams identity.".into(),
            ));
        };

        // 2. Validate immutable Entra AAD Object ID (must be a UUID, never email/display name).
        let trimmed = aad_object_id.trim();
        let parsed_oid = Uuid::parse_str(trimmed).map_err(|_| {
            AppError::BadRequest(
                "Microsoft Teams identity must be an immutable Entra AAD Object ID (UUID).".into(),
            )
        })?;
        let canonical_oid = parsed_oid.to_string();

        // 3. Verify installation belongs to this company and is active.
        let Some(installation) = self
            .installations
            .get_installation(company_id, installation_id)
            .await?
        else {
            return Err(AppError::NotFound("Teams installation not found.".into()));
        };
        if installation.transport != TransportKind::MicrosoftTeams || !installation.is_usable() {
            return Err(AppError::Conflict(
                "Teams installation is not active.".into(),
            ));
        }

        let namespace = IdentityNamespace::parse(installation.external_tenant_key.as_str())
            .map_err(|err| AppError::Internal(format!("Invalid Teams tenant namespace: {err}")))?;
        let subject = IdentitySubject::parse(&canonical_oid)
            .map_err(|err| AppError::BadRequest(format!("Invalid Teams AAD object ID: {err}")))?;
        let identity = QualifiedIdentity::new(TransportKind::MicrosoftTeams, namespace, subject);
        let _verified = self
            .identities
            .link_verified_identity(company_id, user_id, &identity, None, None)
            .await?;
        Ok(identity)
    }
}
