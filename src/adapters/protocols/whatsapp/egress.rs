//! WhatsApp Business egress renderer ([`TransportRenderer`]) and 24-hour-window-guarded delivery
//! client ([`ChatEgressClient`]).
//!
//! Before calling the Meta Cloud API, [`WhatsAppEgressClient`] evaluates
//! [`CustomerCareWindowGuard`] against `external_threads.last_inbound_customer_message_at`:
//! - Within 24h: sends free-form chunked text or Interactive Reply Buttons (up to 3 buttons).
//! - Outside 24h: sends an explicitly configured company-approved Meta Message Template from
//!   `channel_bindings.metadata["templates"]`, or fails fast with
//!   [`FailureClass::WindowExpiredTemplateRequired`] making ZERO outbound HTTP calls.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    client::{WhatsAppCloudClient, WhatsAppReplyButton},
    config::normalize_e164_phone,
    window::{CustomerCareWindowDecision, CustomerCareWindowGuard, WhatsAppBindingTemplates},
};
use crate::{
    app_error::{AppError, AppResult},
    application::ports::{integration::ChannelBindingPersistence, thread::ProtocolExtension},
    entities::{
        transport::{
            CHAT_CARD_REFRESH_PAYLOAD_VERSION, ChannelBindingId, DeliveryId, ExternalMessageKey,
            ExternalThreadKey, FailureClass, IdentityNamespace, IdentitySubject, InstallationId,
            IntegrationCredentialKind, InteractiveCardRefreshPayload, InteractivePromptId,
            QualifiedIdentity, TransportKind,
        },
        value_objects::{ChannelSlug, CompanySlug},
    },
    transport::{
        ContentDigest, DeliveryEnvelope, DeliveryRecord, FailureDetail, MAX_DELIVERY_PARTS,
        PartIndex, PartKey, ProviderSendOutcome, RenderedPart, StandaloneDeliveryEnvelope,
        TransportPayload, TransportRenderer,
        chat_kit::{
            ChatChunkPolicy, ChatEgressClient, ChatReconcileOutcome, CustomerCareWindowStore,
            PacingScope, chunk_markdown_message,
        },
        ports::RenderedCorrelation,
    },
    use_cases::integration::{CredentialScope, InstallationCredentialStore},
};

pub const WHATSAPP_WIRE_PAYLOAD_VERSION: u16 = 1;

/// Encodes `(prompt_id, action_id)` compactly into WhatsApp's 256-char reply button `id`.
pub fn encode_whatsapp_button_id(prompt_id: InteractivePromptId, action_id: &str) -> String {
    format!("ob1:{}:{action_id}", prompt_id.as_uuid())
}

/// Decodes a compact WhatsApp reply button `id` back into `(prompt_id, action_id)`.
pub fn decode_whatsapp_button_id(raw: &str) -> Option<(InteractivePromptId, String)> {
    let rest = raw.strip_prefix("ob1:")?;
    let (uuid_str, action_id) = rest.split_once(':')?;
    let uuid = Uuid::parse_str(uuid_str).ok()?;
    let trimmed_action = action_id.trim();
    if trimmed_action.is_empty() {
        return None;
    }
    Some((InteractivePromptId::new(uuid), trimmed_action.to_string()))
}

/// Encodes non-secret `(delivery_id, part_index)` into Meta's `biz_opaque_callback_data` field
/// so asynchronous `statuses[]` webhooks reconcile `outcome_unknown` parts cleanly.
pub fn encode_whatsapp_opaque_data(delivery_id: DeliveryId, part_index: PartIndex) -> String {
    format!("obd1:{}:{}", delivery_id.as_uuid(), part_index.get())
}

/// Decodes Meta's echoed `biz_opaque_callback_data` back into `(delivery_id, part_index)`.
pub fn decode_whatsapp_opaque_data(raw: &str) -> Option<(DeliveryId, u16)> {
    let rest = raw.strip_prefix("obd1:")?;
    let (uuid_str, idx_str) = rest.split_once(':')?;
    let uuid = Uuid::parse_str(uuid_str).ok()?;
    let idx: u16 = idx_str.parse().ok()?;
    Some((DeliveryId::new(uuid), idx))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenWhatsAppButton {
    pub id: String,
    pub title: String,
}

/// Versioned frozen WhatsApp wire payload stored inside `message_delivery_parts.payload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WhatsAppWirePayload {
    SendText {
        installation_id: InstallationId,
        binding_id: ChannelBindingId,
        phone_number_id: String,
        recipient_e164: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to_wamid: Option<String>,
        body: String,
    },
    InteractiveButtons {
        installation_id: InstallationId,
        binding_id: ChannelBindingId,
        phone_number_id: String,
        recipient_e164: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to_wamid: Option<String>,
        prompt_id: InteractivePromptId,
        header: String,
        body: String,
        buttons: Vec<FrozenWhatsAppButton>,
    },
}

impl WhatsAppWirePayload {
    pub fn installation_id(&self) -> InstallationId {
        match self {
            Self::SendText {
                installation_id, ..
            }
            | Self::InteractiveButtons {
                installation_id, ..
            } => *installation_id,
        }
    }

    pub fn binding_id(&self) -> ChannelBindingId {
        match self {
            Self::SendText { binding_id, .. } | Self::InteractiveButtons { binding_id, .. } => {
                *binding_id
            }
        }
    }

    pub fn recipient_e164(&self) -> &str {
        match self {
            Self::SendText { recipient_e164, .. }
            | Self::InteractiveButtons { recipient_e164, .. } => recipient_e164,
        }
    }
}

/// Deterministic, I/O-free [`TransportRenderer`] for WhatsApp Business deliveries.
#[derive(Debug, Clone, Default)]
pub struct WhatsAppRenderer;

impl WhatsAppRenderer {
    pub const fn new() -> Self {
        Self
    }
}

impl TransportRenderer for WhatsAppRenderer {
    fn transport(&self) -> TransportKind {
        TransportKind::WhatsApp
    }

    fn render(&self, envelope: &DeliveryEnvelope) -> AppResult<Vec<RenderedPart>> {
        let Some(ctx) = envelope.context.chat() else {
            return Err(AppError::BadRequest(
                "WhatsApp renderer requires a ChatDeliveryContext".into(),
            ));
        };
        if ctx.transport != TransportKind::WhatsApp {
            return Err(AppError::BadRequest(format!(
                "WhatsApp renderer refused {} delivery context",
                ctx.transport
            )));
        }

        let phone_number_id = ctx.external_endpoint_key.as_str().to_string();
        let raw_recipient = ctx
            .external_thread_key
            .as_ref()
            .map(|k| k.as_str())
            .ok_or_else(|| {
                AppError::BadRequest(
                    "WhatsApp delivery requires external_thread_key carrying recipient E.164 wa_id"
                        .into(),
                )
            })?;
        let recipient_e164 = normalize_e164_phone(raw_recipient).map_err(AppError::BadRequest)?;
        let reply_to_wamid = ctx
            .reply_to_message_key
            .as_ref()
            .map(|k| k.as_str().to_string());

        // WhatsApp cannot edit already-sent messages in place; settled card refreshes send a
        // concise confirmation text within the thread.
        if let Some(refresh) = &ctx.card_refresh {
            let wire = WhatsAppWirePayload::SendText {
                installation_id: ctx.installation_id,
                binding_id: ctx.binding_id,
                phone_number_id,
                recipient_e164,
                reply_to_wamid: Some(refresh.external_message_key.as_str().to_string()),
                body: format!(
                    "Settled ({}): {}",
                    refresh.status.as_str(),
                    refresh.settled_summary
                ),
            };
            return Ok(vec![freeze_part(envelope.delivery_id, 0, &wire)?]);
        }

        if let Some(prompt) = &ctx.interactive_prompt {
            prompt
                .validate()
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
            // WhatsApp Interactive Reply Buttons allow at most 3 buttons (20-char titles).
            let buttons: Vec<FrozenWhatsAppButton> = prompt
                .actions
                .iter()
                .take(3)
                .map(|action| FrozenWhatsAppButton {
                    id: encode_whatsapp_button_id(prompt.prompt_id, &action.action_id),
                    title: action.label.trim().chars().take(20).collect(),
                })
                .collect();
            let wire = WhatsAppWirePayload::InteractiveButtons {
                installation_id: ctx.installation_id,
                binding_id: ctx.binding_id,
                phone_number_id,
                recipient_e164,
                reply_to_wamid,
                prompt_id: prompt.prompt_id,
                header: prompt.title.trim().chars().take(60).collect(),
                body: prompt.summary_markdown.clone(),
                buttons,
            };
            return Ok(vec![freeze_part(envelope.delivery_id, 0, &wire)?]);
        }

        let chunks = chunk_markdown_message(&envelope.content.body_text, ChatChunkPolicy::WHATSAPP)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        if chunks.len() > MAX_DELIVERY_PARTS {
            return Err(AppError::BadRequest(format!(
                "WhatsApp delivery exceeds {MAX_DELIVERY_PARTS} maximum parts"
            )));
        }
        let mut parts = Vec::with_capacity(chunks.len());
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let wire = WhatsAppWirePayload::SendText {
                installation_id: ctx.installation_id,
                binding_id: ctx.binding_id,
                phone_number_id: phone_number_id.clone(),
                recipient_e164: recipient_e164.clone(),
                reply_to_wamid: reply_to_wamid.clone(),
                body: chunk,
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
            "WhatsApp does not support unattached standalone email-style deliveries".into(),
        ))
    }

    fn rendered_correlation(&self, part: &RenderedPart) -> AppResult<RenderedCorrelation> {
        if part
            .payload
            .decode::<WhatsAppWirePayload>(TransportKind::WhatsApp, WHATSAPP_WIRE_PAYLOAD_VERSION)
            .is_err()
        {
            let _: InteractiveCardRefreshPayload = part
                .payload
                .decode(TransportKind::WhatsApp, CHAT_CARD_REFRESH_PAYLOAD_VERSION)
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
        nonce: Uuid,
    ) -> AppResult<ExternalMessageKey> {
        ExternalMessageKey::parse(format!("whatsapp-app:{}:{nonce}", company.as_str()))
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
            TransportKind::WhatsApp,
            namespace,
            subject,
        ))
    }
}

fn freeze_part(
    delivery_id: DeliveryId,
    index: u16,
    wire: &WhatsAppWirePayload,
) -> AppResult<RenderedPart> {
    let payload =
        TransportPayload::encode(TransportKind::WhatsApp, WHATSAPP_WIRE_PAYLOAD_VERSION, wire)
            .map_err(|error| {
                AppError::Internal(format!("Failed encoding WhatsApp payload: {error}"))
            })?;
    let bytes = serde_json::to_vec(wire).map_err(|error| AppError::Internal(error.to_string()))?;
    let digest = ContentDigest::sha256_of(&bytes);
    let key = PartKey::parse(format!("whatsapp:{}:p{index}", delivery_id.as_uuid()))
        .map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(RenderedPart {
        index: PartIndex::new(index),
        key,
        payload,
        digest,
    })
}

/// [`ChatEgressClient`] for WhatsApp Business enforcing Meta's 24-hour customer-care window BEFORE
/// issuing any Cloud API call.
#[derive(Clone)]
pub struct WhatsAppEgressClient {
    client: WhatsAppCloudClient,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    window_store: Arc<dyn CustomerCareWindowStore>,
}

impl WhatsAppEgressClient {
    pub fn new(
        client: WhatsAppCloudClient,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        window_store: Arc<dyn CustomerCareWindowStore>,
    ) -> Self {
        Self {
            client,
            credentials,
            bindings,
            window_store,
        }
    }

    async fn resolve_wire_payload(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> Result<WhatsAppWirePayload, ProviderSendOutcome> {
        if let Ok(wire) = part
            .payload
            .decode::<WhatsAppWirePayload>(TransportKind::WhatsApp, WHATSAPP_WIRE_PAYLOAD_VERSION)
        {
            return Ok(wire);
        }

        if delivery.binding_notification.is_some()
            && let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
                TransportKind::WhatsApp,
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
                    detail: safe_detail(&format!("Failed loading WhatsApp binding: {error}")),
                })?
                .ok_or_else(|| ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("WhatsApp binding for confirmation no longer exists"),
                })?;
            if !binding.is_active() {
                return Err(ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("WhatsApp binding is no longer active"),
                });
            }
            let Some(installation_id) = refresh.installation_id.or(binding.installation_id) else {
                return Err(terminal_payload("WhatsApp binding missing installation_id"));
            };
            let Some(recipient_raw) = refresh.external_thread_key.as_ref().map(|k| k.as_str())
            else {
                return Err(terminal_payload(
                    "WhatsApp card refresh missing external_thread_key recipient",
                ));
            };
            let recipient_e164 =
                normalize_e164_phone(recipient_raw).map_err(|err| terminal_payload(&err))?;
            return Ok(WhatsAppWirePayload::SendText {
                installation_id,
                binding_id: binding.id,
                phone_number_id: binding.external_endpoint_key.as_str().to_string(),
                recipient_e164,
                reply_to_wamid: Some(refresh.external_message_key.as_str().to_string()),
                body: format!(
                    "Settled ({}): {}",
                    refresh.status.as_str(),
                    refresh.settled_summary
                ),
            });
        }

        Err(terminal_payload("Malformed WhatsApp delivery wire payload"))
    }
}

#[async_trait]
impl ChatEgressClient for WhatsAppEgressClient {
    fn transport(&self) -> TransportKind {
        TransportKind::WhatsApp
    }

    fn chunk_policy(&self) -> ChatChunkPolicy {
        ChatChunkPolicy::WHATSAPP
    }

    fn pacing_scopes(&self, _delivery: &DeliveryRecord, part: &RenderedPart) -> Vec<PacingScope> {
        if let Ok(wire) = part
            .payload
            .decode::<WhatsAppWirePayload>(TransportKind::WhatsApp, WHATSAPP_WIRE_PAYLOAD_VERSION)
        {
            let installation_id = wire.installation_id();
            return vec![
                PacingScope::Installation(installation_id),
                PacingScope::Conversation {
                    installation_id,
                    conversation_key: wire.recipient_e164().to_string(),
                },
            ];
        }
        if let Ok(refresh) = part.payload.decode::<InteractiveCardRefreshPayload>(
            TransportKind::WhatsApp,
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
        let binding_id = wire.binding_id();
        let recipient_e164 = wire.recipient_e164().to_string();

        // 1. Load binding metadata (approved templates) and evaluate 24h customer-care window
        //    BEFORE decrypting credentials or issuing any Meta Cloud API HTTP request!
        let binding = match self
            .bindings
            .get_binding(delivery.company_id, binding_id)
            .await
        {
            Ok(Some(b)) if b.is_active() => b,
            Ok(_) => {
                return ProviderSendOutcome::Terminal {
                    class: FailureClass::DestinationUnavailable,
                    detail: safe_detail("WhatsApp binding is inactive or missing"),
                };
            }
            Err(error) => {
                return ProviderSendOutcome::Retryable {
                    class: FailureClass::Network,
                    detail: safe_detail(&format!("Failed loading WhatsApp binding: {error}")),
                };
            }
        };
        let templates = WhatsAppBindingTemplates::from_binding_metadata(&binding.metadata);
        let Ok(thread_key) = ExternalThreadKey::parse(&recipient_e164) else {
            return terminal_payload("Invalid WhatsApp recipient thread key");
        };
        let last_inbound = match self
            .window_store
            .last_inbound_customer_message_at(delivery.company_id, binding_id, &thread_key)
            .await
        {
            Ok(ts) => ts,
            Err(error) => {
                return ProviderSendOutcome::Retryable {
                    class: FailureClass::Network,
                    detail: safe_detail(&format!(
                        "Failed checking WhatsApp 24-hour customer-care window: {error}"
                    )),
                };
            }
        };
        let is_interactive = matches!(wire, WhatsAppWirePayload::InteractiveButtons { .. });
        let window_decision =
            CustomerCareWindowGuard::evaluate(last_inbound, Utc::now(), &templates, is_interactive);

        if window_decision == CustomerCareWindowDecision::WindowExpiredTemplateRequired {
            return ProviderSendOutcome::Terminal {
                class: FailureClass::WindowExpiredTemplateRequired,
                detail: safe_detail(
                    "WhatsApp 24-hour customer-care window expired and no approved Meta Message Template is configured on this binding",
                ),
            };
        }

        // 2. Decrypt permanent system-user access token.
        let access_token = match self
            .credentials
            .read_credential(&CredentialScope {
                company_id: delivery.company_id,
                installation_id,
                transport: TransportKind::WhatsApp,
                kind: IntegrationCredentialKind::BotAccessToken,
            })
            .await
        {
            Ok(Some(token)) => token,
            Ok(None) => {
                return ProviderSendOutcome::Terminal {
                    class: FailureClass::Authentication,
                    detail: safe_detail("WhatsApp installation has no stored BotAccessToken"),
                };
            }
            // A storage or decryption failure says nothing about the credential: retry, bounded
            // by the delivery's attempts (finding 01 #7).
            Err(error) => {
                return ProviderSendOutcome::Retryable {
                    class: FailureClass::Internal,
                    detail: safe_detail(&format!("Unable to read WhatsApp token: {error}")),
                };
            }
        };

        let opaque_correlation = encode_whatsapp_opaque_data(delivery.id, part.index);

        let result = match window_decision {
            CustomerCareWindowDecision::UseApprovedTemplate(template_spec) => {
                let (phone_number_id, body_summary) = match &wire {
                    WhatsAppWirePayload::SendText {
                        phone_number_id,
                        body,
                        ..
                    } => (phone_number_id.as_str(), body.as_str()),
                    WhatsAppWirePayload::InteractiveButtons {
                        phone_number_id,
                        body,
                        ..
                    } => (phone_number_id.as_str(), body.as_str()),
                };
                self.client
                    .send_template(
                        phone_number_id,
                        &access_token,
                        &recipient_e164,
                        &template_spec,
                        body_summary,
                        &opaque_correlation,
                    )
                    .await
            }
            CustomerCareWindowDecision::FreeFormAllowed => match &wire {
                WhatsAppWirePayload::SendText {
                    phone_number_id,
                    reply_to_wamid,
                    body,
                    ..
                } => {
                    self.client
                        .send_text(
                            phone_number_id,
                            &access_token,
                            &recipient_e164,
                            body,
                            reply_to_wamid.as_deref(),
                            &opaque_correlation,
                        )
                        .await
                }
                WhatsAppWirePayload::InteractiveButtons {
                    phone_number_id,
                    reply_to_wamid,
                    header,
                    body,
                    buttons,
                    ..
                } => {
                    let api_buttons: Vec<WhatsAppReplyButton> = buttons
                        .iter()
                        .map(|b| WhatsAppReplyButton {
                            id: b.id.clone(),
                            title: b.title.clone(),
                        })
                        .collect();
                    self.client
                        .send_interactive_buttons(
                            phone_number_id,
                            &access_token,
                            &recipient_e164,
                            Some(header.as_str()),
                            body,
                            &api_buttons,
                            reply_to_wamid.as_deref(),
                            &opaque_correlation,
                        )
                        .await
                }
            },
            CustomerCareWindowDecision::WindowExpiredTemplateRequired => unreachable!(),
        };

        match result {
            Ok(resp) => {
                let provider_key = ExternalMessageKey::parse(&resp.wamid).ok();
                ProviderSendOutcome::Delivered { provider_key }
            }
            Err(err) => err.into_provider_outcome(),
        }
    }

    async fn reconcile_part(
        &self,
        _delivery: &DeliveryRecord,
        _part: &RenderedPart,
        _sent_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> ChatReconcileOutcome {
        // Meta Cloud API does not expose a message-history GET endpoint; WhatsApp reconciles
        // `outcome_unknown` parts asynchronously via signed `statuses[]` webhook callbacks carrying
        // `biz_opaque_callback_data` / `wamid`.
        ChatReconcileOutcome::StillUnknown
    }

    /// No history API: the sweep never probes WhatsApp parts, and waits for their receipt.
    fn probes_history(&self) -> bool {
        false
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
    FailureDetail::parse(if trimmed.is_empty() {
        "WhatsApp delivery failed"
    } else {
        trimmed
    })
    .unwrap_or_else(|_| FailureDetail::parse("WhatsApp delivery failed").unwrap())
}
