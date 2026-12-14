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
        /// Someone else's words (a mirror): sent as plain text, so no Markdown link or
        /// formatting in them is rendered (finding 01 #4).
        #[serde(default)]
        plain_text: bool,
        /// The conversation is a personal chat, whose message keys carry the conversation.
        #[serde(default)]
        personal: bool,
    },
    InteractiveCard {
        installation_id: InstallationId,
        conversation_id: String,
        #[serde(default)]
        personal: bool,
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

    /// The key this deployment's ingress gives the activity `activity_id` once posted here.
    pub fn message_key(&self, activity_id: &str) -> Option<ExternalMessageKey> {
        let personal = match self {
            Self::PostActivity { personal, .. } | Self::InteractiveCard { personal, .. } => {
                *personal
            }
            Self::UpdateActivity { .. } => false,
        };
        super::ingress::teams_message_key(self.conversation_id(), personal, activity_id).ok()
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
/// `public_origin`: where a card's links point (this application's configured origin). Without
/// one, a card that carries a link is refused rather than rendered pointing nowhere or elsewhere.
pub struct TeamsRenderer {
    public_origin: Option<String>,
}

impl TeamsRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_public_origin(mut self, public_origin: impl Into<String>) -> Self {
        self.public_origin = Some(public_origin.into());
        self
    }

    fn card_origin(
        &self,
        prompt: &crate::entities::transport::InteractivePrompt,
    ) -> AppResult<&str> {
        match self.public_origin.as_deref() {
            Some(origin) => Ok(origin),
            None if prompt
                .actions
                .iter()
                .any(|action| action.action_url.is_some()) =>
            {
                Err(AppError::BadRequest(
                    "A card link needs the configured public origin".into(),
                ))
            }
            None => Ok(""),
        }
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
        let reply_to_id = ctx.reply_to_message_key.as_ref().map(|k| {
            crate::transport::strip_teams_personal_prefix(&conversation_id, k.as_str()).to_string()
        });
        let personal = ctx.conversation_kind
            == Some(crate::entities::transport::ExternalConversationKind::DirectMessage);

        if let Some(refresh) = &ctx.card_refresh {
            let card = render_settled_adaptive_card(refresh);
            let target_conversation_id = refresh
                .external_thread_key
                .as_ref()
                .map(|k| k.as_str().to_string())
                .unwrap_or(conversation_id);
            let activity_id = crate::transport::strip_teams_personal_prefix(
                &target_conversation_id,
                refresh.external_message_key.as_str(),
            )
            .to_string();
            let wire = TeamsWirePayload::UpdateActivity {
                installation_id: ctx.installation_id,
                conversation_id: target_conversation_id,
                activity_id,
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
            let card = render_adaptive_card(prompt, self.card_origin(prompt)?);
            let wire = TeamsWirePayload::InteractiveCard {
                installation_id: ctx.installation_id,
                conversation_id,
                personal,
                reply_to_id,
                prompt_id: prompt.prompt_id,
                summary_text: format!("{}\n{}", prompt.title, prompt.summary_markdown),
                card,
            };
            let part = freeze_part(envelope.delivery_id, 0, &wire)?;
            return Ok(vec![part]);
        }

        // A mirrored message is someone else's words: say whose, ahead of them, and send it as
        // plain text (finding 01 #4).
        let text = match &ctx.author_label {
            Some(label) => format!("{label}:\n{}", envelope.content.body_text),
            None => envelope.content.body_text.clone(),
        };
        let chunks = chunk_markdown_message(&text, ChatChunkPolicy::MICROSOFT_TEAMS)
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
                plain_text: ctx.author_label.is_some(),
                personal,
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
            let activity_id = crate::transport::strip_teams_personal_prefix(
                &conversation_id,
                refresh.external_message_key.as_str(),
            )
            .to_string();
            return Ok(TeamsWirePayload::UpdateActivity {
                installation_id,
                conversation_id,
                activity_id,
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
            // A storage or decryption failure says nothing about the credential: retry, bounded
            // by the delivery's attempts (finding 01 #7).
            Err(error) => {
                return Err(ProviderSendOutcome::Retryable {
                    class: FailureClass::Internal,
                    detail: safe_detail(&format!("Unable to read Teams secret: {error}")),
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
                    plain_text,
                    ..
                } => {
                    let mut activity = json!({
                        "type": "message",
                        "textFormat": if *plain_text { "plain" } else { "markdown" },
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
                    let provider_key = wire.message_key(&resp.id);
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
        sent_at: Option<chrono::DateTime<chrono::Utc>>,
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
                    for activity in &activities {
                        if matches_reconcile_activity(
                            activity,
                            delivery.id,
                            &part.key,
                            &part.digest,
                        ) {
                            let provider_key = activity
                                .get("id")
                                .and_then(Value::as_str)
                                .and_then(|id| wire.message_key(id));
                            return ChatReconcileOutcome::ConfirmedDelivered { provider_key };
                        }
                    }
                    return listing_absence(&activities, sent_at);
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

/// Whether a listing without a match proves the part never landed (finding 01 #6). Only when
/// the listing reaches back past the send — it holds an activity from more than a minute before
/// the request started — does absence mean anything; a shorter window, or an unknown send time,
/// is `StillUnknown`.
fn listing_absence(
    activities: &[Value],
    sent_at: Option<chrono::DateTime<chrono::Utc>>,
) -> ChatReconcileOutcome {
    let Some(sent_at) = sent_at else {
        return ChatReconcileOutcome::StillUnknown;
    };
    let opens = sent_at - chrono::Duration::seconds(60);
    let covers_send = activities.iter().any(|activity| {
        activity
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|stamp| chrono::DateTime::parse_from_rfc3339(stamp).ok())
            .is_some_and(|stamp| stamp.with_timezone(&chrono::Utc) < opens)
    });
    if covers_send {
        ChatReconcileOutcome::ConfirmedNotApplied
    } else {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 01 #6: a listing without a match proves absence only when it reaches back past
    /// the send; otherwise, or with no send time, the outcome stays unknown.
    #[test]
    fn teams_listing_proves_absence_only_over_a_window_covering_the_send() {
        let sent = chrono::Utc::now();
        let at = |offset: chrono::Duration| json!({ "timestamp": (sent + offset).to_rfc3339() });
        let covering = vec![
            at(chrono::Duration::seconds(5)),
            at(-chrono::Duration::minutes(10)),
        ];
        let recent_only = vec![
            at(chrono::Duration::seconds(5)),
            at(-chrono::Duration::seconds(30)),
        ];
        assert_eq!(
            listing_absence(&covering, Some(sent)),
            ChatReconcileOutcome::ConfirmedNotApplied
        );
        assert_eq!(
            listing_absence(&recent_only, Some(sent)),
            ChatReconcileOutcome::StillUnknown
        );
        assert_eq!(
            listing_absence(&covering, None),
            ChatReconcileOutcome::StillUnknown
        );
        assert_eq!(
            listing_absence(&[], Some(sent)),
            ChatReconcileOutcome::StillUnknown
        );
    }

    /// Finding 01 #4: a posted activity is reported in the key form Teams ingress gives a reply
    /// quoting it: qualified by the conversation in a personal chat, bare in a channel.
    #[test]
    fn teams_reports_delivered_keys_in_the_ingress_form() {
        let installation_id = InstallationId::random();
        let post = |personal: bool| TeamsWirePayload::PostActivity {
            installation_id,
            conversation_id: "a:personal-1".into(),
            reply_to_id: None,
            text: "hi".into(),
            plain_text: true,
            personal,
        };
        assert_eq!(
            post(true).message_key("1700000000001").unwrap().as_str(),
            "teams-personal:a:personal-1:1700000000001"
        );
        assert_eq!(
            post(false).message_key("1700000000001").unwrap().as_str(),
            "1700000000001"
        );
    }
}
