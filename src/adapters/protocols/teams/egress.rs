//! Microsoft Teams egress renderer ([`TransportRenderer`]) and delivery client
//! ([`ChatEgressClient`]).
//!
//! Renders canonical Markdown into chunked Teams messages (`ChatChunkPolicy::MICROSOFT_TEAMS`),
//! Adaptive Cards v1.5 (`Action.Execute`), and settled card updates (`PUT` activity update), and
//! reconciles `outcome_unknown` sends via bounded conversation activity lookups.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    cards::{
        ADAPTIVE_CARD_CONTENT_TYPE, matches_reconcile_activity, reconcile_channel_data,
        render_adaptive_card, render_settled_adaptive_card,
    },
    client::{TeamsApiError, TeamsBotConnectorClient},
};
use crate::{
    adapters::protocols::chat_kit::ChatHttpError,
    app_error::{AppError, AppResult},
    application::ports::{integration::ChannelBindingPersistence, thread::ProtocolExtension},
    entities::{
        transport::{
            CHAT_CARD_REFRESH_PAYLOAD_VERSION, ExternalMessageKey, FailureClass, IdentityNamespace,
            IdentitySubject, InstallationId, IntegrationCredentialKind,
            InteractiveCardRefreshPayload, InteractivePromptId, QualifiedIdentity, TransportKind,
        },
        value_objects::{ChannelSlug, CompanySlug},
    },
    transport::{
        ContentDigest, DeliveryEnvelope, DeliveryRecord, FailureDetail, MAX_DELIVERY_PARTS,
        PartIndex, PartKey, ProviderSendOutcome, RenderedPart, StandaloneDeliveryEnvelope,
        TransportPayload, TransportRenderer,
        chat_kit::{
            ChatChunkPolicy, ChatEgressClient, ChatReconcileOutcome, PacingScope,
            chunk_markdown_message,
        },
        ports::RenderedCorrelation,
    },
    use_cases::integration::{
        CredentialScope, InstallationCredentialStore, InstallationPersistence,
    },
};

pub const TEAMS_WIRE_PAYLOAD_VERSION: u16 = 1;
const RECONCILE_ACTIVITY_LIMIT: usize = 25;

/// Versioned frozen Microsoft Teams wire payload persisted inside `message_delivery_parts.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TeamsWirePayload {
    PostActivity {
        installation_id: InstallationId,
        conversation_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to_id: Option<String>,
        text: String,
    },
    InteractiveCard {
        installation_id: InstallationId,
        conversation_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to_id: Option<String>,
        prompt_id: InteractivePromptId,
        summary_text: String,
        card: Value,
    },
    UpdateActivity {
        installation_id: InstallationId,
        conversation_id: String,
        activity_id: String,
        summary_text: String,
        card: Value,
    },
}

impl TeamsWirePayload {
    pub fn installation_id(&self) -> InstallationId {
        match self {
            Self::PostActivity {
                installation_id, ..
            }
            | Self::InteractiveCard {
                installation_id, ..
            }
            | Self::UpdateActivity {
                installation_id, ..
            } => *installation_id,
        }
    }

    pub fn conversation_id(&self) -> &str {
        match self {
            Self::PostActivity {
                conversation_id, ..
            }
            | Self::InteractiveCard {
                conversation_id, ..
            }
            | Self::UpdateActivity {
                conversation_id, ..
            } => conversation_id,
        }
    }
}

/// Deterministic, I/O-free [`TransportRenderer`] for Microsoft Teams deliveries.
#[derive(Debug, Clone, Default)]
pub struct TeamsRenderer;

impl TeamsRenderer {
    pub const fn new() -> Self {
        Self
    }
}

impl TransportRenderer for TeamsRenderer {
    fn transport(&self) -> TransportKind {
        TransportKind::MicrosoftTeams
    }

    fn render(&self, envelope: &DeliveryEnvelope) -> AppResult<Vec<RenderedPart>> {
        let Some(ctx) = envelope.context.chat() else {
            return Err(AppError::BadRequest(
                "Teams renderer requires a ChatDeliveryContext".into(),
            ));
        };
        if ctx.transport != TransportKind::MicrosoftTeams {
            return Err(AppError::BadRequest(format!(
                "Teams renderer refused {} delivery context",
                ctx.transport
            )));
        }

        // If `external_thread_key` carries a Teams `;messageid=` reply chain, post to that
        // conversation thread; otherwise post to the channel endpoint conversation ID.
        let conversation_id = ctx
            .external_thread_key
            .as_ref()
            .map(|k| k.as_str().to_string())
            .unwrap_or_else(|| ctx.external_endpoint_key.as_str().to_string());
        let reply_to_id = ctx
            .reply_to_message_key
            .as_ref()
            .map(|k| k.as_str().to_string());

        if let Some(refresh) = &ctx.card_refresh {
            let card = render_settled_adaptive_card(refresh);
            let wire = TeamsWirePayload::UpdateActivity {
                installation_id: ctx.installation_id,
                conversation_id: refresh
                    .external_thread_key
                    .as_ref()
                    .map(|k| k.as_str().to_string())
                    .unwrap_or(conversation_id),
                activity_id: refresh.external_message_key.as_str().to_string(),
                summary_text: refresh.settled_summary.clone(),
                card,
            };
            let part = freeze_part(envelope.delivery_id, 0, &wire)?;
            return Ok(vec![part]);
        }

        if let Some(prompt) = &ctx.interactive_prompt {
            prompt
                .validate()
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
            let card = render_adaptive_card(prompt);
            let wire = TeamsWirePayload::InteractiveCard {
                installation_id: ctx.installation_id,
                conversation_id,
                reply_to_id,
                prompt_id: prompt.prompt_id,
                summary_text: format!("{}\n{}", prompt.title, prompt.summary_markdown),
                card,
            };
            let part = freeze_part(envelope.delivery_id, 0, &wire)?;
            return Ok(vec![part]);
        }

        let chunks = chunk_markdown_message(
            &envelope.content.body_text,
            ChatChunkPolicy::MICROSOFT_TEAMS,
        )
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
        if chunks.len() > MAX_DELIVERY_PARTS {
            return Err(AppError::BadRequest(format!(
                "Teams delivery exceeds {MAX_DELIVERY_PARTS} maximum parts"
            )));
        }
        let mut parts = Vec::with_capacity(chunks.len());
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let wire = TeamsWirePayload::PostActivity {
                installation_id: ctx.installation_id,
                conversation_id: conversation_id.clone(),
                reply_to_id: reply_to_id.clone(),
                text: chunk,
            };
            parts.push(freeze_part(envelope.delivery_id, idx as u16, &wire)?);
        }
        Ok(parts)
    }

    fn render_standalone(
        &self,
        _envelope: &StandaloneDeliveryEnvelope,
    ) -> AppResult<Vec<RenderedPart>> {
        Err(AppError::BadRequest(
            "Microsoft Teams does not support unattached standalone email-style deliveries".into(),
        ))
    }

    fn rendered_correlation(&self, part: &RenderedPart) -> AppResult<RenderedCorrelation> {
        if part
            .payload
            .decode::<TeamsWirePayload>(TransportKind::MicrosoftTeams, TEAMS_WIRE_PAYLOAD_VERSION)
            .is_err()
        {
            let _: InteractiveCardRefreshPayload = part
                .payload
                .decode(
                    TransportKind::MicrosoftTeams,
                    CHAT_CARD_REFRESH_PAYLOAD_VERSION,
                )
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
        }
        Ok(RenderedCorrelation {
            provider_key: None,
            extension: ProtocolExtension::none(),
        })
    }

    fn application_message_key(
        &self,
        company: &CompanySlug,
        nonce: uuid::Uuid,
    ) -> AppResult<ExternalMessageKey> {
        ExternalMessageKey::parse(format!("teams-app:{}:{nonce}", company.as_str()))
            .map_err(|error| AppError::Internal(error.to_string()))
    }

    fn application_address(
        &self,
        company: &CompanySlug,
        address: &ChannelSlug,
    ) -> AppResult<QualifiedIdentity> {
        let namespace = IdentityNamespace::parse(company.as_str())
            .map_err(|error| AppError::Internal(error.to_string()))?;
        let subject = IdentitySubject::parse(address.as_str())
            .map_err(|error| AppError::Internal(error.to_string()))?;
        Ok(QualifiedIdentity::new(
            TransportKind::MicrosoftTeams,
            namespace,
            subject,
        ))
    }
}

fn freeze_part(
    delivery_id: crate::entities::transport::DeliveryId,
    index: u16,
    wire: &TeamsWirePayload,
) -> AppResult<RenderedPart> {
    let payload = TransportPayload::encode(
        TransportKind::MicrosoftTeams,
        TEAMS_WIRE_PAYLOAD_VERSION,
        wire,
    )
    .map_err(|error| AppError::Internal(format!("Failed encoding Teams payload: {error}")))?;
    let bytes = serde_json::to_vec(wire).map_err(|error| AppError::Internal(error.to_string()))?;
    let digest = ContentDigest::sha256_of(&bytes);
    let key = PartKey::parse(format!("teams:{}:p{index}", delivery_id.as_uuid()))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(RenderedPart {
        index: PartIndex::new(index),
        key,
        payload,
        digest,
    })
}

/// [`ChatEgressClient`] for Microsoft Teams, wrapped by [`crate::transport::chat_kit::ChatDeliveryEngine`].
#[derive(Clone)]
pub struct TeamsEgressClient {
    client: TeamsBotConnectorClient,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
}

impl TeamsEgressClient {
    pub fn new(
        client: TeamsBotConnectorClient,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
    ) -> Self {
        Self {
            client,
            installations,
            credentials,
            bindings,
        }
    }

    async fn resolve_wire_payload(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> Result<TeamsWirePayload, ProviderSendOutcome> {
        if let Ok(wire) = part
            .payload
            .decode::<TeamsWirePayload>(TransportKind::MicrosoftTeams, TEAMS_WIRE_PAYLOAD_VERSION)
        {
            return Ok(wire);
        }

        if delivery.binding_notification.is_some()
            && let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
                TransportKind::MicrosoftTeams,
                CHAT_CARD_REFRESH_PAYLOAD_VERSION,
            )
        {
            let binding_id = delivery
                .binding_notification
                .map(|b| b.destination_binding_id)
                .unwrap_or(refresh.binding_id);
            let binding = self
                .bindings
                .get_binding(delivery.company_id, binding_id)
                .await
                .map_err(|error| ProviderSendOutcome::Retryable {
                    class: FailureClass::Network,
                    detail: safe_detail(&format!("Failed loading Teams binding: {error}")),
                })?
                .ok_or_else(|| ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("Teams binding for card refresh no longer exists"),
                })?;
            if !binding.is_active() {
                return Err(ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("Teams binding for card refresh is no longer active"),
                });
            }
            let Some(installation_id) = refresh.installation_id.or(binding.installation_id) else {
                return Err(terminal_payload("Teams binding is missing installation_id"));
            };
            let conversation_id = refresh
                .external_thread_key
                .as_ref()
                .map(|k| k.as_str().to_string())
                .unwrap_or_else(|| binding.external_endpoint_key.as_str().to_string());
            let card = render_settled_adaptive_card(&refresh);
            return Ok(TeamsWirePayload::UpdateActivity {
                installation_id,
                conversation_id,
                activity_id: refresh.external_message_key.as_str().to_string(),
                summary_text: refresh.settled_summary,
                card,
            });
        }

        Err(terminal_payload("Malformed Teams delivery wire payload"))
    }

    async fn resolve_connection(
        &self,
        delivery: &DeliveryRecord,
        installation_id: InstallationId,
    ) -> Result<(String, secrecy::SecretString), ProviderSendOutcome> {
        let installation = self
            .installations
            .get_installation(delivery.company_id, installation_id)
            .await
            .map_err(|error| ProviderSendOutcome::Retryable {
                class: FailureClass::Network,
                detail: safe_detail(&format!("Failed loading Teams installation: {error}")),
            })?
            .ok_or_else(|| ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: safe_detail("Teams installation no longer exists"),
            })?;
        if installation.transport != TransportKind::MicrosoftTeams || !installation.is_usable() {
            return Err(ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: safe_detail("Teams installation is not active"),
            });
        }

        // Prefer binding-level `service_url` when present, falling back to installation metadata.
        let mut service_url = None;
        let binding_id = delivery
            .binding_notification
            .map(|b| b.destination_binding_id)
            .or_else(|| {
                delivery
                    .attribution
                    .as_ref()
                    .map(|a| a.destination_binding_id)
            });
        if let Some(binding_id) = binding_id
            && let Ok(Some(binding)) = self
                .bindings
                .get_binding(delivery.company_id, binding_id)
                .await
        {
            service_url = binding
                .metadata
                .get("service_url")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
        }
        let service_url = service_url
            .or_else(|| {
                installation
                    .metadata
                    .get("service_url")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            })
            .ok_or_else(|| ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: safe_detail("Teams installation has no validated serviceUrl"),
            })?;

        let app_id = installation
            .metadata
            .get("app_id")
            .and_then(Value::as_str)
            .or(self.client.config().app_id.as_deref())
            .ok_or_else(|| ProviderSendOutcome::Terminal {
                class: FailureClass::Authentication,
                detail: safe_detail("Teams installation is missing Bot app_id"),
            })?;

        let client_secret = match self
            .credentials
            .read_credential(&CredentialScope {
                company_id: delivery.company_id,
                installation_id,
                transport: TransportKind::MicrosoftTeams,
                kind: IntegrationCredentialKind::OauthClientSecret,
            })
            .await
        {
            Ok(Some(secret)) => secret,
            Ok(None) => {
                return Err(ProviderSendOutcome::Terminal {
                    class: FailureClass::Authentication,
                    detail: safe_detail("Teams installation has no stored OauthClientSecret"),
                });
            }
            Err(error) => {
                return Err(ProviderSendOutcome::Terminal {
                    class: FailureClass::Authentication,
                    detail: safe_detail(&format!("Unable to decrypt Teams secret: {error}")),
                });
            }
        };

        let token = self
            .client
            .acquire_token(
                installation_id,
                installation.external_tenant_key.as_str(),
                app_id,
                &client_secret,
            )
            .await
            .map_err(TeamsApiError::into_provider_outcome)?;

        Ok((service_url, token))
    }
}

#[async_trait]
impl ChatEgressClient for TeamsEgressClient {
    fn transport(&self) -> TransportKind {
        TransportKind::MicrosoftTeams
    }

    fn chunk_policy(&self) -> ChatChunkPolicy {
        ChatChunkPolicy::MICROSOFT_TEAMS
    }

    fn pacing_scopes(&self, _delivery: &DeliveryRecord, part: &RenderedPart) -> Vec<PacingScope> {
        if let Ok(wire) = part
            .payload
            .decode::<TeamsWirePayload>(TransportKind::MicrosoftTeams, TEAMS_WIRE_PAYLOAD_VERSION)
        {
            let installation_id = wire.installation_id();
            return vec![
                PacingScope::Installation(installation_id),
                PacingScope::Conversation {
                    installation_id,
                    conversation_key: wire.conversation_id().to_string(),
                },
            ];
        }
        if let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
            TransportKind::MicrosoftTeams,
            CHAT_CARD_REFRESH_PAYLOAD_VERSION,
        ) && let Some(installation_id) = refresh.installation_id
        {
            let mut scopes = vec![PacingScope::Installation(installation_id)];
            if let Some(thread_key) = refresh.external_thread_key {
                scopes.push(PacingScope::Conversation {
                    installation_id,
                    conversation_key: thread_key.as_str().to_string(),
                });
            }
            return scopes;
        }
        Vec::new()
    }

    async fn send_part(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> ProviderSendOutcome {
        let wire = match self.resolve_wire_payload(delivery, part).await {
            Ok(wire) => wire,
            Err(outcome) => return outcome,
        };
        let installation_id = wire.installation_id();
        let channel_data = reconcile_channel_data(delivery.id, &part.key, &part.digest);

        // Allow at most one single-flight token refresh + retry on HTTP 401 so early token
        // expiry, revocation, or clock skew does not dead-letter a valid delivery (WM-P03-B1-R1-F3).
        for attempt in 0..2 {
            let (service_url, token) =
                match self.resolve_connection(delivery, installation_id).await {
                    Ok(conn) => conn,
                    Err(outcome) => return outcome,
                };

            let result = match &wire {
                TeamsWirePayload::PostActivity {
                    conversation_id,
                    reply_to_id,
                    text,
                    ..
                } => {
                    let mut activity = json!({
                        "type": "message",
                        "textFormat": "markdown",
                        "text": text,
                        "channelData": channel_data,
                    });
                    if let Some(reply_to) = reply_to_id {
                        activity["replyToId"] = json!(reply_to);
                    }
                    self.client
                        .post_activity(&service_url, conversation_id, &token, &activity)
                        .await
                }
                TeamsWirePayload::InteractiveCard {
                    conversation_id,
                    reply_to_id,
                    summary_text,
                    card,
                    ..
                } => {
                    let mut activity = json!({
                        "type": "message",
                        "summary": summary_text,
                        "attachments": [
                            {
                                "contentType": ADAPTIVE_CARD_CONTENT_TYPE,
                                "content": card,
                            }
                        ],
                        "channelData": channel_data,
                    });
                    if let Some(reply_to) = reply_to_id {
                        activity["replyToId"] = json!(reply_to);
                    }
                    self.client
                        .post_activity(&service_url, conversation_id, &token, &activity)
                        .await
                }
                TeamsWirePayload::UpdateActivity {
                    conversation_id,
                    activity_id,
                    summary_text,
                    card,
                    ..
                } => {
                    let activity = json!({
                        "type": "message",
                        "id": activity_id,
                        "summary": summary_text,
                        "attachments": [
                            {
                                "contentType": ADAPTIVE_CARD_CONTENT_TYPE,
                                "content": card,
                            }
                        ],
                        "channelData": channel_data,
                    });
                    self.client
                        .update_activity(
                            &service_url,
                            conversation_id,
                            activity_id,
                            &token,
                            &activity,
                        )
                        .await
                }
            };

            match result {
                Ok(resp) => {
                    let provider_key = ExternalMessageKey::parse(&resp.id).ok();
                    return ProviderSendOutcome::Delivered { provider_key };
                }
                Err(TeamsApiError::Http(ChatHttpError::AuthRejected {
                    status: 401,
                    detail,
                })) => {
                    self.client
                        .invalidate_token_if_matches(installation_id, &token)
                        .await;
                    if attempt == 0 {
                        continue;
                    }
                    return ProviderSendOutcome::Terminal {
                        class: FailureClass::Authentication,
                        detail: safe_detail(&detail),
                    };
                }
                Err(err) => return err.into_provider_outcome(),
            }
        }

        ProviderSendOutcome::Terminal {
            class: FailureClass::Authentication,
            detail: safe_detail("Teams delivery failed authentication after token refresh"),
        }
    }

    async fn reconcile_part(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> ChatReconcileOutcome {
        let Ok(wire) = self.resolve_wire_payload(delivery, part).await else {
            return ChatReconcileOutcome::StillUnknown;
        };
        if matches!(wire, TeamsWirePayload::UpdateActivity { .. }) {
            // Card updates are idempotent PUTs; stay conservative unless explicitly verified.
            return ChatReconcileOutcome::StillUnknown;
        }
        let installation_id = wire.installation_id();

        for attempt in 0..2 {
            let (service_url, token) =
                match self.resolve_connection(delivery, installation_id).await {
                    Ok(conn) => conn,
                    Err(_) => return ChatReconcileOutcome::StillUnknown,
                };

            match self
                .client
                .list_recent_activities(
                    &service_url,
                    wire.conversation_id(),
                    &token,
                    RECONCILE_ACTIVITY_LIMIT,
                )
                .await
            {
                Ok(activities) => {
                    for activity in activities {
                        if matches_reconcile_activity(
                            &activity,
                            delivery.id,
                            &part.key,
                            &part.digest,
                        ) {
                            let provider_key = activity
                                .get("id")
                                .and_then(Value::as_str)
                                .and_then(|id| ExternalMessageKey::parse(id).ok());
                            return ChatReconcileOutcome::ConfirmedDelivered { provider_key };
                        }
                    }
                    return ChatReconcileOutcome::ConfirmedNotApplied;
                }
                Err(TeamsApiError::Http(ChatHttpError::AuthRejected { status: 401, .. })) => {
                    self.client
                        .invalidate_token_if_matches(installation_id, &token)
                        .await;
                    if attempt == 0 {
                        continue;
                    }
                    return ChatReconcileOutcome::StillUnknown;
                }
                Err(_) => return ChatReconcileOutcome::StillUnknown,
            }
        }
        ChatReconcileOutcome::StillUnknown
    }
}

fn terminal_payload(msg: &str) -> ProviderSendOutcome {
    ProviderSendOutcome::Terminal {
        class: FailureClass::InvalidPayload,
        detail: safe_detail(msg),
    }
}

fn safe_detail(detail: &str) -> FailureDetail {
    let clean: String = detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES)
        .collect();
    let trimmed = clean.trim();
    let final_str = if trimmed.is_empty() {
        "Teams delivery failed"
    } else {
        trimmed
    };
    FailureDetail::parse(final_str)
        .unwrap_or_else(|_| FailureDetail::parse("Teams delivery failed").unwrap())
}
