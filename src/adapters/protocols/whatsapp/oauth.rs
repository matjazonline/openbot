//! WhatsApp Business (Meta Cloud API) installation lifecycle, phone-number desk bindings, and
//! verified E.164 phone identity linking.

use std::sync::Arc;

use chrono::Utc;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use uuid::Uuid;

use super::{
    client::{BusinessPhoneNumber, WhatsAppApiError, WhatsAppCloudClient},
    config::{WhatsAppAppConfig, normalize_e164_phone, validate_whatsapp_numeric_id},
    window::WhatsAppBindingTemplates,
};
use crate::adapters::protocols::chat_kit::ChatHttpError;
use crate::{
    app_error::{AppError, AppResult},
    application::ports::integration::{
        BindingStatusChange, BindingWrite, ChannelBindingPersistence,
    },
    entities::{
        address::AddressTarget,
        creation::CreationProvenance,
        transport::{
            BindingAccessGrant, BindingAccessPolicy, BindingAccessSnapshot, BindingChangeReason,
            BindingDeliveryPolicy, BindingStatus, ChannelBinding, EndpointNamespace,
            ExternalConversationKind, ExternalEndpointKey, ExternalTenantKey, InstallationId,
            InstallationStatus, IntegrationCredentialKind, IntegrationInstallation, TransportKind,
        },
    },
    use_cases::integration::{
        CredentialScope, InstallationCredentialStore, InstallationPersistence,
        InstallationStatusChange, InstallationWrite,
    },
};

/// Request to connect a company's Meta WhatsApp Business Account (WABA).
#[derive(Debug, Clone)]
pub struct ConnectWhatsAppInstallationRequest {
    pub company_id: Uuid,
    pub waba_id: String,
    pub phone_number_id: String,
    pub display_phone_number: Option<String>,
    pub display_name: String,
    pub access_token: SecretString,
    pub app_secret: SecretString,
    pub verify_token: SecretString,
    pub actor: CreationProvenance,
}

/// Request to bind one WhatsApp `phone_number_id` to a company Desk with explicit manager consent
/// and optional company-approved Meta Message Templates.
#[derive(Debug, Clone)]
pub struct WhatsAppBindingRequest {
    pub company_id: Uuid,
    pub installation_id: InstallationId,
    pub target: AddressTarget,
    pub phone_number_id: String,
    pub display_label: String,
    pub access_policy: BindingAccessPolicy,
    pub delivery_policy: BindingDeliveryPolicy,
    pub templates: WhatsAppBindingTemplates,
    pub consent_confirmed: bool,
    pub granted_by_user_id: Uuid,
    pub actor: CreationProvenance,
}

#[derive(Clone)]
pub struct WhatsAppInstallationService {
    config: Arc<WhatsAppAppConfig>,
    client: WhatsAppCloudClient,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
}

impl WhatsAppInstallationService {
    pub fn new(
        config: Arc<WhatsAppAppConfig>,
        client: WhatsAppCloudClient,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
    ) -> Self {
        Self {
            config,
            client,
            installations,
            credentials,
            bindings,
        }
    }

    pub fn config(&self) -> &WhatsAppAppConfig {
        &self.config
    }

    /// Proves the caller controls the business account before anything is stored: the submitted
    /// token must be able to list the account's phone numbers through Graph, and the number to
    /// bind must be among them. A typed `waba_id` alone proves nothing (finding 01 #3).
    async fn prove_business_account(
        &self,
        waba_id: &str,
        phone_number_id: &str,
        access_token: &SecretString,
    ) -> AppResult<BusinessPhoneNumber> {
        let refused = || {
            AppError::BadRequest(
                "Meta did not confirm that this access token manages that WhatsApp Business \
                 Account and phone number."
                    .into(),
            )
        };
        match self
            .client
            .find_business_phone_number(waba_id, phone_number_id, access_token)
            .await
        {
            Ok(Some(number)) => Ok(number),
            Ok(None) => Err(refused()),
            Err(WhatsAppApiError::Http(
                ChatHttpError::AuthRejected { .. }
                | ChatHttpError::ClientRejected { .. }
                | ChatHttpError::DestinationUnavailable { .. },
            )) => Err(refused()),
            Err(WhatsAppApiError::InvalidParameter(detail)) => Err(AppError::BadRequest(detail)),
            Err(error) => {
                tracing::warn!(
                    ?error,
                    "WhatsApp business account proof could not reach Graph"
                );
                Err(AppError::ServiceUnavailable(
                    "Meta could not be reached to verify the WhatsApp Business Account; try again."
                        .into(),
                ))
            }
        }
    }

    /// Connects a company's WhatsApp Business Account (`waba_id`, `phone_number_id`), encrypting
    /// the permanent system-user access token, app secret, and webhook verify token via `enc:v2`.
    pub async fn connect_installation(
        &self,
        request: ConnectWhatsAppInstallationRequest,
    ) -> AppResult<IntegrationInstallation> {
        let waba_id = validate_whatsapp_numeric_id("waba_id", &request.waba_id)
            .map_err(AppError::BadRequest)?;
        let phone_number_id =
            validate_whatsapp_numeric_id("phone_number_id", &request.phone_number_id)
                .map_err(AppError::BadRequest)?;
        let display_name = request.display_name.trim();
        if display_name.is_empty() {
            return Err(AppError::BadRequest(
                "WhatsApp installation display_name is required.".into(),
            ));
        }
        if request.access_token.expose_secret().trim().is_empty()
            || request.app_secret.expose_secret().trim().is_empty()
            || request.verify_token.expose_secret().trim().is_empty()
        {
            return Err(AppError::BadRequest(
                "WhatsApp access_token, app_secret, and verify_token are required.".into(),
            ));
        }

        let tenant_key = ExternalTenantKey::parse(&waba_id)
            .map_err(|err| AppError::BadRequest(format!("Invalid WhatsApp waba_id: {err}")))?;

        let proven = self
            .prove_business_account(&waba_id, &phone_number_id, &request.access_token)
            .await?;

        let mut metadata = json!({
            "waba_id": waba_id,
            "phone_number_id": phone_number_id,
        });
        // Prefer the number as Meta reports it; fall back to what the admin typed.
        let reported = proven
            .display_phone_number
            .as_deref()
            .and_then(|raw| normalize_e164_phone(raw).ok());
        if let Some(display_phone) = reported.or_else(|| {
            request
                .display_phone_number
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
        }) {
            let normalized = normalize_e164_phone(&display_phone).map_err(AppError::BadRequest)?;
            metadata["display_phone_number"] = json!(normalized);
        }

        let installation = self
            .installations
            .install(InstallationWrite {
                company_id: request.company_id,
                transport: TransportKind::WhatsApp,
                external_tenant_key: tenant_key,
                display_name: display_name.to_string(),
                granted_scopes: vec!["whatsapp_business_messaging".into()],
                metadata,
                actor: request.actor,
            })
            .await?;

        for (kind, secret) in [
            (
                IntegrationCredentialKind::BotAccessToken,
                request.access_token,
            ),
            (
                IntegrationCredentialKind::WebhookSigningSecret,
                request.app_secret,
            ),
            (
                IntegrationCredentialKind::WebhookVerifyToken,
                request.verify_token,
            ),
        ] {
            self.credentials
                .store_credential(
                    &CredentialScope {
                        company_id: request.company_id,
                        installation_id: installation.id,
                        transport: TransportKind::WhatsApp,
                        kind,
                    },
                    secret,
                )
                .await?;
        }

        Ok(installation)
    }

    /// Cleanly disconnects a WhatsApp Business installation: disables active/paused bindings,
    /// deletes stored credentials, and revokes the installation while preserving canonical threads.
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
            return Err(AppError::NotFound(
                "WhatsApp installation not found.".into(),
            ));
        };
        if installation.transport != TransportKind::WhatsApp {
            return Err(AppError::NotFound(
                "WhatsApp installation not found.".into(),
            ));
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
            IntegrationCredentialKind::BotAccessToken,
            IntegrationCredentialKind::WebhookSigningSecret,
            IntegrationCredentialKind::WebhookVerifyToken,
        ] {
            let _ = self
                .credentials
                .delete_credential(&CredentialScope {
                    company_id,
                    installation_id,
                    transport: TransportKind::WhatsApp,
                    kind,
                })
                .await?;
        }

        self.installations
            .set_installation_status(InstallationStatusChange {
                company_id,
                installation_id,
                status: InstallationStatus::Revoked,
                actor,
            })
            .await
    }

    /// Binds one WhatsApp `phone_number_id` to a company Desk with explicit manager consent and
    /// validated company-approved Meta Message Templates.
    pub async fn bind_phone_number(
        &self,
        request: WhatsAppBindingRequest,
    ) -> AppResult<ChannelBinding> {
        if !request.consent_confirmed {
            return Err(AppError::BadRequest(
                "Explicit manager consent confirmation is required before binding a WhatsApp number."
                    .into(),
            ));
        }
        request.templates.validate().map_err(AppError::BadRequest)?;
        let phone_number_id =
            validate_whatsapp_numeric_id("phone_number_id", &request.phone_number_id)
                .map_err(AppError::BadRequest)?;

        let Some(installation) = self
            .installations
            .get_installation(request.company_id, request.installation_id)
            .await?
        else {
            return Err(AppError::NotFound(
                "WhatsApp installation not found.".into(),
            ));
        };
        if installation.transport != TransportKind::WhatsApp || !installation.is_usable() {
            return Err(AppError::Conflict(
                "WhatsApp installation is not active.".into(),
            ));
        }

        let namespace = EndpointNamespace::parse(installation.external_tenant_key.as_str())
            .map_err(|err| AppError::Internal(format!("Invalid WhatsApp namespace: {err}")))?;
        let endpoint_key = ExternalEndpointKey::parse(&phone_number_id)
            .map_err(|err| AppError::BadRequest(format!("Invalid phone_number_id: {err}")))?;

        let access_snapshot = BindingAccessSnapshot::provider_conversation(false, false, 0);
        let access_grant = BindingAccessGrant {
            granted_by_user_id: request.granted_by_user_id,
            granted_at: Utc::now(),
            external_conversation_kind: ExternalConversationKind::WhatsappNumber,
            observed_member_count: 0,
        };

        let metadata = json!({
            "waba_id": installation.external_tenant_key.as_str(),
            "phone_number_id": phone_number_id,
            "templates": request.templates,
        });
        let display_label = if request.display_label.trim().is_empty() {
            format!("WhatsApp {phone_number_id}")
        } else {
            request.display_label.trim().to_string()
        };

        self.bindings
            .create_binding(BindingWrite {
                company_id: request.company_id,
                target: request.target,
                installation_id: Some(request.installation_id),
                transport: TransportKind::WhatsApp,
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
}
