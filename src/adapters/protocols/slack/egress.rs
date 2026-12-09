//! Slack egress renderer ([`TransportRenderer`]) and delivery client ([`ChatEgressClient`]).
//!
//! Renders canonical Markdown into chunked Slack `mrkdwn`, Block Kit interactive cards, and
//! card-refresh updates (`chat.update`), and reconciles `outcome_unknown` sends via bounded
//! `conversations.replies` / `conversations.history` lookups using non-secret metadata markers.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    blocks::{
        escape_slack_text, markdown_to_slack_mrkdwn, matches_reconcile_metadata,
        reconcile_metadata, render_card_refresh_blocks, render_interactive_prompt_blocks,
    },
    client::{
        SlackApiClient, SlackApiError, SlackHistoryWindow, SlackPostMessageRequest,
        SlackUpdateMessageRequest,
    },
};
use crate::{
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
    use_cases::integration::{CredentialScope, InstallationCredentialStore},
};

pub const SLACK_WIRE_PAYLOAD_VERSION: u16 = 1;
const RECONCILE_HISTORY_LIMIT: usize = 200;
/// Pages a probe reads before calling the window unexhausted (`StillUnknown`).
const RECONCILE_MAX_PAGES: usize = 5;
/// How far before the request's start the probe window opens, for clock skew.
const RECONCILE_WINDOW_SKEW_SECS: i64 = 60;

/// Versioned frozen Slack wire payload persisted inside `message_delivery_parts.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SlackWirePayload {
    PostMessage {
        installation_id: InstallationId,
        channel_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_ts: Option<String>,
        text: String,
    },
    InteractivePrompt {
        installation_id: InstallationId,
        channel_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_ts: Option<String>,
        prompt_id: InteractivePromptId,
        text: String,
        blocks: Vec<Value>,
    },
    CardUpdate {
        installation_id: InstallationId,
        channel_id: String,
        message_ts: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_ts: Option<String>,
        text: String,
        blocks: Vec<Value>,
    },
}

impl SlackWirePayload {
    pub fn installation_id(&self) -> InstallationId {
        match self {
            Self::PostMessage {
                installation_id, ..
            }
            | Self::InteractivePrompt {
                installation_id, ..
            }
            | Self::CardUpdate {
                installation_id, ..
            } => *installation_id,
        }
    }

    pub fn channel_id(&self) -> &str {
        match self {
            Self::PostMessage { channel_id, .. }
            | Self::InteractivePrompt { channel_id, .. }
            | Self::CardUpdate { channel_id, .. } => channel_id,
        }
    }
}

/// Deterministic, I/O-free [`TransportRenderer`] for Slack deliveries.
#[derive(Debug, Clone, Default)]
/// `public_origin`: where a card's links point (this application's configured origin). Without
/// one, a card that carries a link is refused rather than rendered pointing nowhere or elsewhere.
pub struct SlackRenderer {
    public_origin: Option<String>,
}

impl SlackRenderer {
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

impl TransportRenderer for SlackRenderer {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    fn render(&self, envelope: &DeliveryEnvelope) -> AppResult<Vec<RenderedPart>> {
        let Some(ctx) = envelope.context.chat() else {
            return Err(AppError::BadRequest(
                "Slack renderer requires a ChatDeliveryContext".into(),
            ));
        };
        if ctx.transport != TransportKind::Slack {
            return Err(AppError::BadRequest(format!(
                "Slack renderer refused {} delivery context",
                ctx.transport
            )));
        }
        let channel_id = ctx.external_endpoint_key.as_str().to_string();
        let thread_ts = ctx
            .external_thread_key
            .as_ref()
            .map(|k| k.as_str().to_string());

        if let Some(refresh) = &ctx.card_refresh {
            let blocks = render_card_refresh_blocks(refresh);
            let wire = SlackWirePayload::CardUpdate {
                installation_id: ctx.installation_id,
                channel_id,
                message_ts: refresh.external_message_key.as_str().to_string(),
                thread_ts: refresh
                    .external_thread_key
                    .as_ref()
                    .map(|k| k.as_str().to_string())
                    .or(thread_ts),
                text: refresh.settled_summary.clone(),
                blocks,
            };
            let part = freeze_part(envelope.delivery_id, 0, &wire)?;
            return Ok(vec![part]);
        }

        if let Some(prompt) = &ctx.interactive_prompt {
            prompt
                .validate()
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
            let blocks = render_interactive_prompt_blocks(prompt, self.card_origin(prompt)?);
            let fallback_text = format!("{}\n{}", prompt.title, prompt.summary_markdown);
            let wire = SlackWirePayload::InteractivePrompt {
                installation_id: ctx.installation_id,
                channel_id,
                thread_ts,
                prompt_id: prompt.prompt_id,
                text: fallback_text,
                blocks,
            };
            let part = freeze_part(envelope.delivery_id, 0, &wire)?;
            return Ok(vec![part]);
        }

        let body = markdown_to_slack_mrkdwn(&envelope.content.body_text);
        // A mirrored message is someone else's words: say whose, ahead of them (finding 01 #4).
        let mrkdwn = match &ctx.author_label {
            Some(label) => format!("*{}*\n{body}", escape_slack_text(label)),
            None => body,
        };
        let chunks = chunk_markdown_message(&mrkdwn, ChatChunkPolicy::SLACK)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        if chunks.len() > MAX_DELIVERY_PARTS {
            return Err(AppError::BadRequest(format!(
                "Slack delivery exceeds {MAX_DELIVERY_PARTS} maximum parts"
            )));
        }
        let mut parts = Vec::with_capacity(chunks.len());
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let wire = SlackWirePayload::PostMessage {
                installation_id: ctx.installation_id,
                channel_id: channel_id.clone(),
                thread_ts: thread_ts.clone(),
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
            "Slack does not support unattributed standalone external deliveries".into(),
        ))
    }

    fn rendered_correlation(&self, part: &RenderedPart) -> AppResult<RenderedCorrelation> {
        // Validate the payload shape explicitly (either wire v1 or card refresh payload).
        if part
            .payload
            .decode::<SlackWirePayload>(TransportKind::Slack, SLACK_WIRE_PAYLOAD_VERSION)
            .is_err()
        {
            let _: InteractiveCardRefreshPayload = part
                .payload
                .decode(TransportKind::Slack, CHAT_CARD_REFRESH_PAYLOAD_VERSION)
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
        }
        // Slack mints the message timestamp (`ts`) when `chat.postMessage` answers.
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
        ExternalMessageKey::parse(format!("slack-app:{}:{nonce}", company.as_str()))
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
            TransportKind::Slack,
            namespace,
            subject,
        ))
    }
}

fn freeze_part(
    delivery_id: crate::entities::transport::DeliveryId,
    index: u16,
    wire: &SlackWirePayload,
) -> AppResult<RenderedPart> {
    let payload = TransportPayload::encode(TransportKind::Slack, SLACK_WIRE_PAYLOAD_VERSION, wire)
        .map_err(|error| AppError::BadRequest(error.to_string()))?;
    let bytes = serde_json::to_vec(wire).map_err(|error| AppError::Internal(error.to_string()))?;
    let digest = ContentDigest::sha256_of(&bytes);
    let key = PartKey::parse(format!("slack:{}:{index}", delivery_id.as_uuid()))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(RenderedPart {
        index: PartIndex::new(index),
        key,
        payload,
        digest,
    })
}

/// Slack egress client wrapped by [`crate::transport::chat_kit::ChatDeliveryEngine`].
#[derive(Clone)]
pub struct SlackEgressClient {
    api: SlackApiClient,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
}

impl SlackEgressClient {
    pub fn new(
        api: SlackApiClient,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
    ) -> Self {
        Self {
            api,
            credentials,
            bindings,
        }
    }

    async fn resolve_wire_payload(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> Result<SlackWirePayload, ProviderSendOutcome> {
        if let Ok(wire) = part
            .payload
            .decode::<SlackWirePayload>(TransportKind::Slack, SLACK_WIRE_PAYLOAD_VERSION)
        {
            return Ok(wire);
        }

        if delivery.binding_notification.is_some()
            && let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
                TransportKind::Slack,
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
                    detail: safe_detail(&format!("Failed loading Slack binding: {error}")),
                })?
                .ok_or_else(|| ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("Slack binding for card refresh no longer exists"),
                })?;
            if !binding.is_active() {
                return Err(ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("Slack binding for card refresh is no longer active"),
                });
            }
            let Some(installation_id) = refresh.installation_id.or(binding.installation_id) else {
                return Err(terminal_payload(
                    "Slack binding is missing installation_id".into(),
                ));
            };
            let blocks = render_card_refresh_blocks(&refresh);
            return Ok(SlackWirePayload::CardUpdate {
                installation_id,
                channel_id: binding.external_endpoint_key.as_str().to_string(),
                message_ts: refresh.external_message_key.as_str().to_string(),
                thread_ts: refresh
                    .external_thread_key
                    .as_ref()
                    .map(|k| k.as_str().to_string()),
                text: refresh.settled_summary,
                blocks,
            });
        }

        Err(terminal_payload(
            "Malformed Slack delivery wire payload".into(),
        ))
    }

    async fn read_bot_token(
        &self,
        company_id: uuid::Uuid,
        installation_id: InstallationId,
    ) -> Result<secrecy::SecretString, ProviderSendOutcome> {
        match self
            .credentials
            .read_credential(&CredentialScope {
                company_id,
                installation_id,
                transport: TransportKind::Slack,
                kind: IntegrationCredentialKind::BotAccessToken,
            })
            .await
        {
            Ok(Some(token)) => Ok(token),
            Ok(None) => Err(ProviderSendOutcome::Terminal {
                class: FailureClass::Authentication,
                detail: safe_detail("Slack installation has no stored bot token"),
            }),
            // A storage or decryption failure says nothing about the credential: retry, bounded
            // by the delivery's attempts (finding 01 #7).
            Err(error) => Err(ProviderSendOutcome::Retryable {
                class: FailureClass::Internal,
                detail: safe_detail(&format!("Unable to read Slack bot token: {error}")),
            }),
        }
    }
}

#[async_trait]
impl ChatEgressClient for SlackEgressClient {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    fn chunk_policy(&self) -> ChatChunkPolicy {
        ChatChunkPolicy::SLACK
    }

    fn pacing_scopes(&self, _delivery: &DeliveryRecord, part: &RenderedPart) -> Vec<PacingScope> {
        if let Ok(wire) = part
            .payload
            .decode::<SlackWirePayload>(TransportKind::Slack, SLACK_WIRE_PAYLOAD_VERSION)
        {
            let installation_id = wire.installation_id();
            return vec![
                PacingScope::Installation(installation_id),
                PacingScope::Conversation {
                    installation_id,
                    conversation_key: wire.channel_id().to_string(),
                },
            ];
        }
        if let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
            TransportKind::Slack,
            CHAT_CARD_REFRESH_PAYLOAD_VERSION,
        ) && let Some(installation_id) = refresh.installation_id
        {
            return vec![PacingScope::Installation(installation_id)];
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
        let bot_token = match self
            .read_bot_token(delivery.company_id, wire.installation_id())
            .await
        {
            Ok(token) => token,
            Err(outcome) => return outcome,
        };

        let result = match &wire {
            SlackWirePayload::PostMessage {
                channel_id,
                thread_ts,
                text,
                ..
            } => {
                let req = SlackPostMessageRequest {
                    channel: channel_id.clone(),
                    text: text.clone(),
                    thread_ts: thread_ts.clone(),
                    blocks: None,
                    metadata: Some(reconcile_metadata(delivery.id, part.index, &part.digest)),
                };
                self.api.chat_post_message(&bot_token, &req).await
            }
            SlackWirePayload::InteractivePrompt {
                channel_id,
                thread_ts,
                text,
                blocks,
                ..
            } => {
                let req = SlackPostMessageRequest {
                    channel: channel_id.clone(),
                    text: text.clone(),
                    thread_ts: thread_ts.clone(),
                    blocks: Some(blocks.clone()),
                    metadata: Some(reconcile_metadata(delivery.id, part.index, &part.digest)),
                };
                self.api.chat_post_message(&bot_token, &req).await
            }
            SlackWirePayload::CardUpdate {
                channel_id,
                message_ts,
                text,
                blocks,
                ..
            } => {
                let req = SlackUpdateMessageRequest {
                    channel: channel_id.clone(),
                    ts: message_ts.clone(),
                    text: text.clone(),
                    blocks: Some(blocks.clone()),
                };
                self.api.chat_update(&bot_token, &req).await
            }
        };

        match result {
            Ok(resp) => {
                let provider_key = ExternalMessageKey::parse(&resp.ts).ok();
                ProviderSendOutcome::Delivered { provider_key }
            }
            Err(error) => error.into_provider_outcome(),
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
        let (installation_id, channel_id, thread_ts) = match &wire {
            SlackWirePayload::PostMessage {
                installation_id,
                channel_id,
                thread_ts,
                ..
            }
            | SlackWirePayload::InteractivePrompt {
                installation_id,
                channel_id,
                thread_ts,
                ..
            } => (*installation_id, channel_id.as_str(), thread_ts.as_deref()),
            SlackWirePayload::CardUpdate { .. } => {
                // `chat.update` is idempotent on `(channel, ts)`; if ambiguous, probe cannot tell
                // without comparing blocks, so stay conservative or mark not applied only if known.
                return ChatReconcileOutcome::StillUnknown;
            }
        };

        let Ok(bot_token) = self
            .read_bot_token(delivery.company_id, installation_id)
            .await
        else {
            return ChatReconcileOutcome::StillUnknown;
        };

        // Absence is proven only over a window that covers the send: every message from a minute
        // before the request started, read to its end (finding 01 #6).
        let Some(sent_at) = sent_at else {
            return ChatReconcileOutcome::StillUnknown;
        };
        let opens = sent_at - chrono::Duration::seconds(RECONCILE_WINDOW_SKEW_SECS);
        let oldest = format!(
            "{}.{:06}",
            opens.timestamp(),
            opens.timestamp_subsec_micros()
        );
        let mut cursor: Option<String> = None;
        for _ in 0..RECONCILE_MAX_PAGES {
            let window = SlackHistoryWindow {
                oldest: Some(&oldest),
                cursor: cursor.as_deref(),
                limit: RECONCILE_HISTORY_LIMIT,
            };
            let page = match thread_ts {
                Some(ts) => {
                    self.api
                        .conversations_replies(&bot_token, channel_id, ts, &window)
                        .await
                }
                None => {
                    self.api
                        .conversations_history(&bot_token, channel_id, &window)
                        .await
                }
            };
            match page {
                Ok(page) => {
                    for message in page.messages {
                        if matches_reconcile_metadata(
                            message.metadata.as_ref(),
                            delivery.id,
                            part.index,
                            &part.digest,
                        ) {
                            let provider_key = ExternalMessageKey::parse(&message.ts).ok();
                            return ChatReconcileOutcome::ConfirmedDelivered { provider_key };
                        }
                    }
                    match page.next_cursor {
                        None => return ChatReconcileOutcome::ConfirmedNotApplied,
                        // More history, but no cursor to read it with: not proven absent.
                        Some(next) if next.is_empty() => {
                            return ChatReconcileOutcome::StillUnknown;
                        }
                        Some(next) => cursor = Some(next),
                    }
                }
                Err(SlackApiError::DestinationUnavailable { code, .. })
                    if code == "thread_not_found" =>
                {
                    return ChatReconcileOutcome::ConfirmedNotApplied;
                }
                Err(_) => return ChatReconcileOutcome::StillUnknown,
            }
        }
        // The window has more pages than a probe reads: not proven absent.
        ChatReconcileOutcome::StillUnknown
    }
}

fn terminal_payload(detail: String) -> ProviderSendOutcome {
    ProviderSendOutcome::Terminal {
        class: FailureClass::InvalidPayload,
        detail: safe_detail(&detail),
    }
}

fn safe_detail(raw: &str) -> FailureDetail {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(400)
        .collect();
    let trimmed = cleaned.trim();
    FailureDetail::parse(if trimmed.is_empty() {
        "Slack delivery error"
    } else {
        trimmed
    })
    .unwrap_or_else(|_| FailureDetail::parse("Slack delivery error").expect("static detail"))
}

#[cfg(test)]
mod card_origin_tests {
    use super::*;
    use crate::entities::transport::{ConnectAppCardSpec, InteractivePrompt, InteractivePromptId};

    /// Finding 02 #3: a card's link is a path joined with the configured public origin; a
    /// renderer without one refuses the card instead of emitting a relative or foreign link.
    #[test]
    fn slack_card_links_join_the_configured_origin_or_are_refused() {
        let card = InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
            prompt_id: InteractivePromptId::random(),
            company_id: uuid::Uuid::new_v4(),
            company_name: "Acme".into(),
            app_slug: "github-read_only".into(),
            app_display_name: "GitHub".into(),
            destination_origin: "https://api.github.com".into(),
            scopes: vec![],
            proposal_id: None,
            run_id: None,
            correlation: None,
        })
        .unwrap();
        assert!(SlackRenderer::new().card_origin(&card).is_err());
        let renderer = SlackRenderer::new().with_public_origin("https://app.example.test");
        let blocks = render_interactive_prompt_blocks(&card, renderer.card_origin(&card).unwrap());
        let url = blocks
            .iter()
            .find(|block| block["type"] == "actions")
            .and_then(|block| block["elements"][0]["url"].as_str())
            .unwrap()
            .to_string();
        assert!(
            url.starts_with("https://app.example.test/ui/profile/vault/connect?"),
            "{url}"
        );
    }
}
