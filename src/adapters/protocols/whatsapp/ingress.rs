//! WhatsApp Business (Meta Cloud API) inbound decoder ([`InboundEventDecoder`]).
//!
//! - Maps normalized E.164 `wa_id` to `QualifiedIdentity(WhatsApp, installation_id, wa_id)`.
//! - Maps 1:1 customer threads by `(binding_id, wa_id)` preserving `context.id` reply correlation;
//!   atomic `external_threads.last_inbound_customer_message_at` tracking happens in `commit_inbound`.
//! - Decodes interactive reply button / list callbacks (`type = "interactive"`) into
//!   [`InboundEventDecodeOutcome::InteractiveCallback`].
//! - Bridges inbound media (`image`, `document`) through [`bridge_inbound_whatsapp_media`] ONLY
//!   after `preflight_binding_inbound` accepts the message (so rejected/spam messages never download
//!   or store media bytes).
//! - Applies Meta `statuses[]` delivery receipts (`sent`, `delivered`, `read`, `failed`) to
//!   [`DeliveryStatusReceiptStore`], resolving `outcome_unknown` parts by `biz_opaque_callback_data`
//!   or `wamid` and returning [`InboundEventIgnoreReason::DeliveryConfirmation`].

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use super::{
    client::WhatsAppCloudClient,
    config::normalize_e164_phone,
    egress::{decode_whatsapp_button_id, decode_whatsapp_opaque_data},
    media::{InboundWhatsAppMediaRef, WhatsAppMediaError, bridge_inbound_whatsapp_media},
};
use crate::application::meetings::dispatch::{MeetingChatCommand, join_command};
use crate::application::ports::participant::ParticipantIdentityLinker;
use crate::application::transport::chat_kit::identity_link::{ChatConversation, screen_link_codes};
use crate::{
    adapters::storage::FileStorage,
    application::ports::{
        integration::{ChannelBindingPersistence, InboundEndpoint},
        thread::ProtocolExtension,
    },
    entities::transport::{
        EndpointNamespace, ExternalEndpointKey, ExternalMessageKey, ExternalThreadKey,
        IdentityNamespace, IdentitySubject, InboundEventErrorClass, InboundEventIgnoreReason,
        InstallationId, IntegrationCredentialKind, InteractiveCallback, QualifiedIdentity,
        TransportKind,
    },
    transport::{
        BoundedVec, CanonicalContent, InboundDraft, InboundEventDecodeOutcome, InboundEventDecoder,
        InboundEventRecord, InboundFailureDetail, IngressDirectives, IngressPolicyFacts,
        ReplyDelivery,
        chat_kit::{
            CustomerCareWindowStore, DeliveryStatusReceiptStore, ProviderDeliveryStatus,
            ProviderStatusReceipt,
        },
    },
    use_cases::{
        integration::{CredentialScope, InstallationCredentialStore, InstallationPersistence},
        thread::{InboundPreflight, ThreadUseCases},
    },
};

pub struct WhatsAppInboundDecoder {
    client: WhatsAppCloudClient,
    identities: Arc<dyn ParticipantIdentityLinker>,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    status_receipts: Arc<dyn DeliveryStatusReceiptStore>,
    window_store: Option<Arc<dyn CustomerCareWindowStore>>,
    storage: Option<Arc<dyn FileStorage>>,
    thread_use_cases: Arc<ThreadUseCases>,
}

impl WhatsAppInboundDecoder {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        client: WhatsAppCloudClient,
        identities: Arc<dyn ParticipantIdentityLinker>,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        status_receipts: Arc<dyn DeliveryStatusReceiptStore>,
        storage: Option<Arc<dyn FileStorage>>,
        thread_use_cases: Arc<ThreadUseCases>,
    ) -> Self {
        Self {
            client,
            identities,
            installations,
            credentials,
            bindings,
            status_receipts,
            window_store: None,
            storage,
            thread_use_cases,
        }
    }

    pub fn with_window_store(mut self, window_store: Arc<dyn CustomerCareWindowStore>) -> Self {
        self.window_store = Some(window_store);
        self
    }

    async fn handle_statuses(
        &self,
        company_id: uuid::Uuid,
        binding_id: crate::entities::transport::ChannelBindingId,
        statuses: &[Value],
    ) -> InboundEventDecodeOutcome {
        for status_obj in statuses {
            let Some(wamid) = status_obj
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Ok(provider_message_key) = ExternalMessageKey::parse(wamid) else {
                continue;
            };
            let status_str = status_obj
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let parsed_status = match status_str {
                "sent" => ProviderDeliveryStatus::Sent,
                "delivered" => ProviderDeliveryStatus::Delivered,
                "read" => ProviderDeliveryStatus::Read,
                "failed" => ProviderDeliveryStatus::Failed,
                _ => continue,
            };
            let correlated_delivery = status_obj
                .get("biz_opaque_callback_data")
                .and_then(Value::as_str)
                .and_then(decode_whatsapp_opaque_data);
            let failure_detail = if parsed_status == ProviderDeliveryStatus::Failed {
                status_obj
                    .pointer("/errors/0/title")
                    .or_else(|| status_obj.pointer("/errors/0/message"))
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            } else {
                None
            };

            let receipt = ProviderStatusReceipt {
                provider_message_key,
                status: parsed_status,
                correlated_delivery,
                failure_detail,
            };
            if let Err(error) = self
                .status_receipts
                .apply_provider_status_receipt(company_id, binding_id, &receipt)
                .await
            {
                return retry_storage(&error.to_string());
            }
        }
        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::DeliveryConfirmation)
    }

    /// Redeems or burns a link code in a text message. Every WhatsApp conversation is 1:1 with
    /// the business number. `None` lets the message continue to routing.
    async fn screen_link_code(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        value: &Value,
        msg: &Value,
    ) -> Option<InboundEventDecodeOutcome> {
        if msg.get("type").and_then(Value::as_str) != Some("text") {
            return None;
        }
        let text = msg.pointer("/text/body").and_then(Value::as_str)?;
        let e164 = msg
            .get("from")
            .and_then(Value::as_str)
            .and_then(|raw| normalize_e164_phone(raw.trim()).ok())?;
        let namespace = IdentityNamespace::parse(installation_id.to_string()).ok()?;
        let subject = IdentitySubject::parse(&e164).ok()?;
        let author = QualifiedIdentity::new(TransportKind::WhatsApp, namespace, subject);
        let sender_name = value
            .pointer("/contacts/0/profile/name")
            .and_then(Value::as_str);
        match screen_link_codes(
            self.identities.as_ref(),
            event.company_id,
            installation_id,
            &author,
            ChatConversation::OneToOne,
            text,
            sender_name,
        )
        .await
        {
            Ok(Some(reason)) => Some(InboundEventDecodeOutcome::Ignore(reason)),
            Ok(None) => None,
            Err(error) => Some(retry_storage(&error.to_string())),
        }
    }

    async fn decode_message(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        binding: &crate::entities::transport::ChannelBinding,
        msg: &Value,
        sender_name: Option<&str>,
    ) -> InboundEventDecodeOutcome {
        let Some(wamid) = msg
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return terminal_invalid("WhatsApp message omitted id (wamid)");
        };
        let Some(raw_from) = msg
            .get("from")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return terminal_invalid("WhatsApp message omitted from (wa_id)");
        };
        let Ok(e164) = normalize_e164_phone(raw_from) else {
            return terminal_invalid("WhatsApp message from is not a valid E.164 phone number");
        };

        // Spec: QualifiedIdentity(WhatsApp, installation_id, wa_id).
        let Ok(namespace) = IdentityNamespace::parse(installation_id.to_string()) else {
            return terminal_invalid("Invalid WhatsApp installation namespace");
        };
        let Ok(subject) = IdentitySubject::parse(&e164) else {
            return terminal_invalid("Invalid WhatsApp E.164 subject");
        };
        let author = QualifiedIdentity::new(TransportKind::WhatsApp, namespace, subject);

        let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or_default();

        // Interactive reply buttons / list selections map directly into `InteractiveCallback`.
        if msg_type == "interactive" {
            return self
                .decode_interactive(event, installation_id, binding, &author, &e164, msg)
                .await;
        }

        let (body_text, media_ref) = match extract_message_body_and_media(msg_type, msg) {
            Ok(Some(extracted)) => extracted,
            Ok(None) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::UnsupportedSubtype,
                );
            }
            Err(detail) => return terminal_invalid(detail),
        };

        let Ok(message_key) = ExternalMessageKey::parse(wamid) else {
            return terminal_invalid("Invalid WhatsApp wamid");
        };
        // 1:1 customer thread key per `(binding_id, wa_id)`.
        let Ok(thread_key) = ExternalThreadKey::parse(&e164) else {
            return terminal_invalid("Invalid WhatsApp thread key");
        };
        let reply_thread_keys =
            match BoundedVec::parse("reply thread keys", vec![thread_key.clone()]) {
                Ok(keys) => keys,
                Err(error) => return terminal_invalid(&error.to_string()),
            };

        if msg_type == "text"
            && let Some(join) = join_command(&body_text)
        {
            return InboundEventDecodeOutcome::MeetingCommand(Box::new(MeetingChatCommand {
                binding: binding.clone(),
                author,
                thread: thread_key,
                message: message_key,
                join,
            }));
        }

        let direct_parent_message_key = msg
            .pointer("/context/id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != wamid)
            .and_then(|parent| ExternalMessageKey::parse(parent).ok());
        let reply_msg_vec = direct_parent_message_key
            .clone()
            .into_iter()
            .collect::<Vec<_>>();
        let reply_message_keys = match BoundedVec::parse("reply message keys", reply_msg_vec) {
            Ok(keys) => keys,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let effective_body = if body_text.trim().is_empty() {
            media_ref
                .as_ref()
                .and_then(|m| m.filename.as_deref())
                .map(|name| format!("[Attachment: {name}]"))
                .unwrap_or_else(|| "[Media attachment]".to_string())
        } else {
            body_text
        };

        let content_subject = derive_subject(&effective_body);
        let content = match CanonicalContent::parse(content_subject, effective_body) {
            Ok(c) => c,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let draft = InboundDraft {
            sent_at: whatsapp_sent_at(msg),
            author_display: sender_name.map(ToOwned::to_owned),
            direct_parent_message_key,
            event_key: Some(event.external_event_key.clone()),
            message_key,
            thread_key,
            reply_message_keys,
            reply_thread_keys,
            author,
            addressed: BoundedVec::empty(),
            content,
            attachments: BoundedVec::empty(),
            directives: IngressDirectives::default(),
            policy: IngressPolicyFacts::InstalledConversation,
            correlation_id: event.correlation_id,
            extension: ProtocolExtension::stored_event(
                binding.id,
                event.external_event_key.clone(),
            ),
        };

        // Run preflight BEFORE downloading any media bytes so rejected/unauthorized messages never
        // trigger outbound Meta media fetches or storage writes.
        let mut prepared = match self
            .thread_use_cases
            .preflight_binding_inbound(binding, draft, ReplyDelivery::Send)
            .await
        {
            Ok(InboundPreflight::Accepted(prepared)) => prepared,
            Ok(InboundPreflight::Rejected(result)) => {
                return InboundEventDecodeOutcome::Ignore(map_rejection_to_ignore(
                    result.rejection.as_ref(),
                ));
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        if let Some(media) = media_ref {
            let access_token = match self
                .credentials
                .read_credential(&CredentialScope {
                    company_id: event.company_id,
                    installation_id,
                    transport: TransportKind::WhatsApp,
                    kind: IntegrationCredentialKind::BotAccessToken,
                })
                .await
            {
                Ok(Some(token)) => token,
                Ok(None) => {
                    return terminal_invalid("WhatsApp installation has no stored BotAccessToken");
                }
                Err(error) => return retry_storage(&error.to_string()),
            };

            match bridge_inbound_whatsapp_media(
                &self.client,
                self.storage.as_deref(),
                &access_token,
                &media,
            )
            .await
            {
                Ok(attachment) => {
                    let stored_count = usize::from(attachment.storage_key.is_some());
                    let bounded = match BoundedVec::parse("attachments", vec![attachment]) {
                        Ok(list) => list,
                        Err(error) => return terminal_invalid(&error.to_string()),
                    };
                    prepared.replace_attachments(bounded, stored_count, 0);
                    return InboundEventDecodeOutcome::Message(Box::new(
                        prepared.into_commit_request(),
                    ));
                }
                Err(WhatsAppMediaError::TooLarge { limit }) => {
                    return terminal_invalid(&format!(
                        "WhatsApp media attachment exceeded {limit}-byte safety cap"
                    ));
                }
                Err(WhatsAppMediaError::UnsupportedMime(mime)) => {
                    return terminal_invalid(&format!(
                        "WhatsApp media MIME type '{mime}' is not permitted"
                    ));
                }
                Err(WhatsAppMediaError::Rejected(detail)) => {
                    return terminal_invalid(&format!(
                        "WhatsApp media download permanently refused: {detail}"
                    ));
                }
                Err(WhatsAppMediaError::DownloadFailed(detail))
                | Err(WhatsAppMediaError::StorageFailed(detail)) => {
                    return retry_storage(&detail);
                }
            }
        }

        InboundEventDecodeOutcome::Message(Box::new(prepared.into_commit_request()))
    }

    async fn decode_interactive(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        binding: &crate::entities::transport::ChannelBinding,
        actor_identity: &QualifiedIdentity,
        e164: &str,
        msg: &Value,
    ) -> InboundEventDecodeOutcome {
        let reply_id = msg
            .pointer("/interactive/button_reply/id")
            .or_else(|| msg.pointer("/interactive/list_reply/id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(reply_id) = reply_id else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        };
        let Some((prompt_id, action_id)) = decode_whatsapp_button_id(reply_id) else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        };

        // `context.id` identifies the original prompt message `wamid` that the user tapped.
        let target_wamid = msg
            .pointer("/context/id")
            .or_else(|| msg.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(target_wamid) = target_wamid else {
            return terminal_invalid("WhatsApp interactive reply omitted context.id and id");
        };
        let Ok(external_message_key) = ExternalMessageKey::parse(target_wamid) else {
            return terminal_invalid("Invalid WhatsApp interactive prompt wamid");
        };

        // A customer interactive tap is an inbound customer message for the 24h customer-care
        // window; advance the thread's monotonic timestamp when a valid timestamp is present.
        if let Some(window_store) = &self.window_store
            && let Some(observed_at) = whatsapp_sent_at(msg)
            && let Ok(thread_key) = ExternalThreadKey::parse(e164)
            && let Err(error) = window_store
                .record_inbound_customer_message_at(
                    event.company_id,
                    binding.id,
                    &thread_key,
                    observed_at,
                )
                .await
        {
            return retry_storage(&error.to_string());
        }

        InboundEventDecodeOutcome::InteractiveCallback(Box::new(InteractiveCallback {
            company_id: event.company_id,
            installation_id: Some(installation_id),
            actor_identity: actor_identity.clone(),
            binding_id: binding.id,
            external_message_key,
            prompt_id,
            action_id,
            note: None,
            callback_correlation_id: event.correlation_id.to_string(),
        }))
    }
}

#[async_trait]
impl InboundEventDecoder for WhatsAppInboundDecoder {
    fn transport(&self) -> TransportKind {
        TransportKind::WhatsApp
    }

    async fn decode(&self, event: &InboundEventRecord) -> InboundEventDecodeOutcome {
        let Some(installation_id) = event.installation_id else {
            return terminal_invalid("WhatsApp inbound event is missing installation_id");
        };
        let installation = match self
            .installations
            .get_installation(event.company_id, installation_id)
            .await
        {
            Ok(Some(inst)) if inst.transport == TransportKind::WhatsApp && inst.is_usable() => inst,
            Ok(_) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::InactiveBinding,
                );
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        let payload: Value = match serde_json::from_slice(event.payload.as_bytes()) {
            Ok(val) => val,
            Err(error) => {
                return terminal_invalid(&format!("Invalid WhatsApp webhook JSON: {error}"));
            }
        };

        let Some(entry) = payload.pointer("/entry/0") else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage);
        };
        let waba_id = entry.get("id").and_then(Value::as_str).unwrap_or_default();
        if waba_id != installation.external_tenant_key.as_str() {
            return terminal_invalid("WhatsApp webhook entry.id does not match pinned WABA");
        }
        let Some(value) = entry.pointer("/changes/0/value") else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage);
        };
        let Some(phone_number_id) = value
            .pointer("/metadata/phone_number_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return terminal_invalid("WhatsApp webhook omitted metadata.phone_number_id");
        };

        // Link codes are screened before binding routing, so a member can link from any number
        // of the business account and a code is never stored as a message (finding 01 #2).
        if let Some(msg) = value
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            && let Some(outcome) = self
                .screen_link_code(event, installation_id, value, msg)
                .await
        {
            return outcome;
        }

        let endpoint = match build_endpoint(
            installation_id,
            installation.external_tenant_key.as_str(),
            phone_number_id,
        ) {
            Ok(ep) => ep,
            Err(detail) => return terminal_invalid(detail),
        };
        let binding = match self
            .bindings
            .find_active_binding_by_endpoint(&endpoint)
            .await
        {
            Ok(Some(binding)) if binding.company_id == event.company_id => binding,
            Ok(_) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::InactiveBinding,
                );
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        if let Some(statuses) = value.get("statuses").and_then(Value::as_array)
            && !statuses.is_empty()
        {
            return self
                .handle_statuses(event.company_id, binding.id, statuses)
                .await;
        }

        if let Some(msg) = value
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
        {
            return self
                .decode_message(
                    event,
                    installation_id,
                    &binding,
                    msg,
                    value
                        .pointer("/contacts/0/profile/name")
                        .and_then(Value::as_str),
                )
                .await;
        }

        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage)
    }
}

fn extract_message_body_and_media(
    msg_type: &str,
    msg: &Value,
) -> Result<Option<(String, Option<InboundWhatsAppMediaRef>)>, &'static str> {
    match msg_type {
        "text" => {
            let body = msg
                .pointer("/text/body")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            if body.is_empty() {
                return Err("WhatsApp text message had empty body");
            }
            Ok(Some((body.to_string(), None)))
        }
        "image" => {
            let media_id = msg
                .pointer("/image/id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("WhatsApp image message omitted image.id")?;
            let mime = msg
                .pointer("/image/mime_type")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let caption = msg
                .pointer("/image/caption")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            Ok(Some((
                caption,
                Some(InboundWhatsAppMediaRef {
                    media_id: media_id.to_string(),
                    declared_mime: mime,
                    filename: None,
                }),
            )))
        }
        "document" => {
            let media_id = msg
                .pointer("/document/id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("WhatsApp document message omitted document.id")?;
            let mime = msg
                .pointer("/document/mime_type")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let filename = msg
                .pointer("/document/filename")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            let caption = msg
                .pointer("/document/caption")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            Ok(Some((
                caption,
                Some(InboundWhatsAppMediaRef {
                    media_id: media_id.to_string(),
                    declared_mime: mime,
                    filename,
                }),
            )))
        }
        _ => Ok(None),
    }
}

/// The message's own send time: Meta's `timestamp`, Unix seconds as a string. The customer-care
/// window runs from it, not from when this event was processed.
fn whatsapp_sent_at(msg: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    let seconds = msg
        .get("timestamp")
        .and_then(Value::as_str)?
        .trim()
        .parse::<i64>()
        .ok()?;
    chrono::DateTime::from_timestamp(seconds, 0)
}

fn build_endpoint(
    installation_id: InstallationId,
    waba_id: &str,
    phone_number_id: &str,
) -> Result<InboundEndpoint, &'static str> {
    let namespace =
        EndpointNamespace::parse(waba_id).map_err(|_| "Invalid WhatsApp WABA namespace")?;
    let key = ExternalEndpointKey::parse(phone_number_id)
        .map_err(|_| "Invalid WhatsApp phone_number_id endpoint key")?;
    Ok(InboundEndpoint {
        transport: TransportKind::WhatsApp,
        installation_id: Some(installation_id),
        namespace,
        external_endpoint_key: key,
    })
}

fn derive_subject(text: &str) -> String {
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("WhatsApp message");
    let clipped: String = first_line.chars().take(120).collect();
    if clipped.is_empty() {
        "WhatsApp message".into()
    } else {
        clipped
    }
}

fn map_rejection_to_ignore(
    rejection: Option<&crate::use_cases::thread::IngestRejection>,
) -> InboundEventIgnoreReason {
    use crate::use_cases::thread::IngestRejection;
    match rejection {
        Some(IngestRejection::AutoReply) => InboundEventIgnoreReason::AutomatedSender,
        Some(
            IngestRejection::UnknownRecipient
            | IngestRejection::Undeliverable(_)
            | IngestRejection::SystemAddressAnswered,
        ) => InboundEventIgnoreReason::InactiveBinding,
        _ => InboundEventIgnoreReason::NotMessage,
    }
}

fn terminal_invalid(detail: &str) -> InboundEventDecodeOutcome {
    let bounded = InboundFailureDetail::parse(detail.chars().take(480).collect::<String>())
        .unwrap_or_else(|_| InboundFailureDetail::parse("Invalid WhatsApp payload").unwrap());
    InboundEventDecodeOutcome::Terminal {
        class: InboundEventErrorClass::InvalidPayload,
        detail: bounded,
    }
}

fn retry_storage(detail: &str) -> InboundEventDecodeOutcome {
    let cleaned: String = detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(480)
        .collect();
    InboundEventDecodeOutcome::Retry {
        class: InboundEventErrorClass::Dependency,
        detail: InboundFailureDetail::parse(cleaned.trim())
            .unwrap_or_else(|_| InboundFailureDetail::parse("Temporary storage error").unwrap()),
    }
}
