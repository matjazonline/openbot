//! Slack Events API and Interactivity decoder ([`InboundEventDecoder`]).
//!
//! - Closed subtype allowlist for human messages and thread replies.
//! - Drops bot self-echoes (`bot_id` / matching `bot_user_id`) and unsupported subtypes with
//!   explicit [`InboundEventIgnoreReason`].
//! - Maps `thread_ts.unwrap_or(ts)` -> `ExternalThreadKey` and `ts` -> `ExternalMessageKey`
//!   (supporting reply-before-root).
//! - Translates Slack `<@U...>` mentions and `@slug` text into canonical room/desk addressing.
//! - Routes DMs (`channel_type == "im"`) to an explicit binding, an explicitly addressed
//!   `@agent_slug` principal, or the linked member's personal direct address.
//! - Decodes Block Kit `block_actions` and `view_submission` into
//!   [`InboundEventDecodeOutcome::InteractiveCallback`].

use std::sync::Arc;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;

use super::{
    blocks::{SlackActionValue, render_request_changes_modal},
    client::{SlackApiClient, SlackApiError},
};
use crate::adapters::protocols::chat_kit::ChatHttpError;
use crate::application::transport::chat_kit::identity_link::{
    ChatConversation, burn_seen_link_codes, is_verified_linked_person, screen_link_codes,
};
use crate::{
    application::ports::{
        integration::{ChannelBindingPersistence, InboundEndpoint},
        participant::ParticipantIdentityLinker,
        thread::ProtocolExtension,
    },
    entities::{
        room_addressing::{AuthoredMentions, MentionBody, authored_mention_tokens},
        transport::{
            AddressSelector, EndpointNamespace, ExternalEndpointKey, ExternalMessageKey,
            ExternalThreadKey, IdentityNamespace, IdentitySubject, InboundEventErrorClass,
            InboundEventIgnoreReason, InstallationId, IntegrationCredentialKind,
            InteractiveCallback, InteractivePromptId, QualifiedIdentity, RecipientRole,
            TransportKind,
        },
        value_objects::ChannelSlug,
    },
    transport::{
        AddressedRecipient, AddressedTarget, BoundedVec, CanonicalContent, InboundDraft,
        InboundEventDecodeOutcome, InboundEventDecoder, InboundEventRecord, InboundFailureDetail,
        InboundRouting, IngressDirectives, IngressPolicyFacts, MessageDisposition, ReplyDelivery,
    },
    use_cases::{
        company::CompanyPersistence,
        integration::{CredentialScope, InstallationCredentialStore, InstallationPersistence},
        thread::{InboundMessage, InboundPreflight, IngressOrigin, ThreadUseCases},
    },
};

/// Closed allowlist of Slack message subtypes normalized as human messages.
const ALLOWED_MESSAGE_SUBTYPES: &[&str] = &["file_share", "thread_broadcast"];

pub struct SlackInboundDecoder {
    api: SlackApiClient,
    credentials: Arc<dyn InstallationCredentialStore>,
    installations: Arc<dyn InstallationPersistence>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    identities: Arc<dyn ParticipantIdentityLinker>,
    companies: Arc<dyn CompanyPersistence>,
    thread_use_cases: Arc<ThreadUseCases>,
}

impl SlackInboundDecoder {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        api: SlackApiClient,
        credentials: Arc<dyn InstallationCredentialStore>,
        installations: Arc<dyn InstallationPersistence>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        identities: Arc<dyn ParticipantIdentityLinker>,
        companies: Arc<dyn CompanyPersistence>,
        thread_use_cases: Arc<ThreadUseCases>,
    ) -> Self {
        Self {
            api,
            credentials,
            installations,
            bindings,
            identities,
            companies,
            thread_use_cases,
        }
    }

    async fn decode_interaction(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        expected_team_id: &str,
    ) -> InboundEventDecodeOutcome {
        let payload_json = match extract_interaction_json(event.payload.as_bytes()) {
            Ok(value) => value,
            Err(detail) => return terminal_invalid(detail),
        };

        let team_id = payload_json
            .pointer("/team/id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if team_id != expected_team_id {
            return terminal_invalid("Slack interaction team_id does not match installation");
        }
        let user_id = payload_json
            .pointer("/user/id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if user_id.is_empty() {
            return terminal_invalid("Slack interaction omitted user.id");
        }

        let parsed = match payload_json
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "block_actions" => match parse_block_action_interaction(&payload_json) {
                Ok(parsed) => parsed,
                Err(outcome) => return outcome,
            },
            "view_submission" => match self
                .parse_view_submission_interaction(event.company_id, &payload_json)
                .await
            {
                Ok(parsed) => parsed,
                Err(outcome) => return outcome,
            },
            _ => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::UnsupportedEvent,
                );
            }
        };

        if parsed.channel_id.is_empty() || parsed.message_ts.is_empty() {
            return terminal_invalid("Slack interaction omitted channel_id or message_ts");
        }

        let endpoint = match build_endpoint(installation_id, expected_team_id, &parsed.channel_id) {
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

        let actor_identity = match slack_identity(expected_team_id, user_id) {
            Ok(id) => id,
            Err(detail) => return terminal_invalid(detail),
        };
        let Ok(external_message_key) = ExternalMessageKey::parse(&parsed.message_ts) else {
            return terminal_invalid("Invalid Slack message_ts");
        };

        if let Some(modal) = parsed.modal_request
            && let Some(outcome) = self
                .maybe_open_request_changes_modal(
                    event.company_id,
                    installation_id,
                    &actor_identity,
                    parsed.prompt_id,
                    &parsed.channel_id,
                    &parsed.message_ts,
                    modal,
                )
                .await
        {
            return outcome;
        }

        let callback_correlation_id: String = event
            .external_event_key
            .as_str()
            .chars()
            .filter(|c| c.is_ascii() && (33..=126).contains(&(*c as u8)))
            .take(crate::entities::transport::MAX_INTERACTIVE_CORRELATION_ID_BYTES)
            .collect();

        let callback = InteractiveCallback {
            company_id: event.company_id,
            installation_id: Some(installation_id),
            actor_identity,
            binding_id: binding.id,
            external_message_key,
            prompt_id: parsed.prompt_id,
            action_id: parsed.action_id,
            note: parsed.note,
            callback_correlation_id,
        };
        if let Err(error) = callback.validate() {
            return terminal_invalid(&error.to_string());
        }
        InboundEventDecodeOutcome::InteractiveCallback(Box::new(callback))
    }

    async fn parse_view_submission_interaction(
        &self,
        company_id: uuid::Uuid,
        payload_json: &Value,
    ) -> Result<ParsedSlackInteraction, InboundEventDecodeOutcome> {
        let callback_id = payload_json
            .pointer("/view/callback_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if callback_id != "openbot_request_changes" {
            return Err(InboundEventDecodeOutcome::Ignore(
                InboundEventIgnoreReason::UnsupportedEvent,
            ));
        }
        let raw_meta = payload_json
            .pointer("/view/private_metadata")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let meta: Value = serde_json::from_str(raw_meta)
            .map_err(|_| terminal_invalid("Malformed Slack modal private_metadata"))?;
        let channel_id = meta
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let message_ts = meta
            .get("message_ts")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let action_id = meta
            .get("choice")
            .or_else(|| meta.get("action_id"))
            .and_then(Value::as_str)
            .unwrap_or("request_changes")
            .to_string();
        let prompt_uuid = meta
            .get("prompt_id")
            .and_then(Value::as_str)
            .and_then(|s| uuid::Uuid::parse_str(s).ok())
            .ok_or_else(|| terminal_invalid("Slack modal private_metadata omitted prompt_id"))?;
        let note = payload_json
            .pointer("/view/state/values/note_block/note_input/value")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(note_text) = note.as_deref()
            && let Err(error) =
                burn_seen_link_codes(self.identities.as_ref(), company_id, note_text).await
        {
            return Err(retry_storage(&error.to_string()));
        }
        Ok(ParsedSlackInteraction {
            channel_id,
            message_ts,
            action_id,
            prompt_id: InteractivePromptId::new(prompt_uuid),
            note,
            modal_request: None,
        })
    }

    /// Opens the request-changes modal for verified linked persons without settling; returns
    /// `None` for unlinked/non-person actors so the caller falls through to `InteractiveCallback`
    /// (`UnlinkedActor` audit + ephemeral `response_url` hint, FXC-P01 D5/D6).
    #[allow(clippy::too_many_arguments)]
    async fn maybe_open_request_changes_modal(
        &self,
        company_id: uuid::Uuid,
        installation_id: InstallationId,
        actor_identity: &QualifiedIdentity,
        prompt_id: InteractivePromptId,
        channel_id: &str,
        message_ts: &str,
        modal: SlackModalRequest,
    ) -> Option<InboundEventDecodeOutcome> {
        match is_verified_linked_person(self.identities.as_ref(), company_id, actor_identity).await
        {
            Ok(false) => return None,
            Err(error) => return Some(retry_storage(&error.to_string())),
            Ok(true) => {}
        }
        let Some(trigger_id) = modal.trigger_id else {
            return Some(terminal_invalid(
                "Slack opens_modal interaction omitted trigger_id",
            ));
        };
        let bot_token = match self
            .credentials
            .read_credential(&CredentialScope {
                company_id,
                installation_id,
                transport: TransportKind::Slack,
                kind: IntegrationCredentialKind::BotAccessToken,
            })
            .await
        {
            Ok(Some(token)) => token,
            Ok(None) => {
                return Some(terminal_invalid(
                    "Slack installation has no stored bot token for views.open",
                ));
            }
            Err(error) => return Some(retry_storage(&error.to_string())),
        };
        let view = render_request_changes_modal(
            prompt_id,
            channel_id,
            message_ts,
            &modal.action_id,
            modal.choice.as_deref(),
        );
        Some(
            match self.api.views_open(&bot_token, &trigger_id, &view).await {
                Ok(()) => InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::ModalOpened),
                Err(error) => map_views_open_error(error),
            },
        )
    }

    async fn decode_event_callback(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        expected_team_id: &str,
        bot_user_id: Option<&str>,
    ) -> InboundEventDecodeOutcome {
        #[derive(Deserialize)]
        struct Envelope {
            #[serde(rename = "type")]
            envelope_type: String,
            #[serde(default)]
            team_id: Option<String>,
            #[serde(default)]
            event: Option<SlackEventBody>,
        }
        #[derive(Deserialize)]
        struct SlackEventBody {
            #[serde(rename = "type")]
            event_type: String,
            #[serde(default)]
            subtype: Option<String>,
            #[serde(default)]
            bot_id: Option<String>,
            #[serde(default)]
            user: Option<String>,
            #[serde(default)]
            channel: Option<String>,
            #[serde(default)]
            channel_type: Option<String>,
            #[serde(default)]
            text: Option<String>,
            #[serde(default)]
            ts: Option<String>,
            #[serde(default)]
            thread_ts: Option<String>,
            /// The edited message, on a `message_changed` event.
            #[serde(default)]
            message: Option<SlackEditedMessage>,
        }
        #[derive(Deserialize)]
        struct SlackEditedMessage {
            #[serde(default)]
            text: Option<String>,
        }

        let parsed: Envelope = match serde_json::from_slice(event.payload.as_bytes()) {
            Ok(v) => v,
            Err(_) => return terminal_invalid("Malformed Slack Events API JSON"),
        };
        if parsed.envelope_type != "event_callback" {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        }
        if parsed.team_id.as_deref() != Some(expected_team_id) {
            return terminal_invalid("Slack event team_id does not match installation");
        }
        let Some(body) = parsed.event else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        };
        if !matches!(body.event_type.as_str(), "message" | "app_mention") {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        }

        // Drop bot self-echoes explicitly.
        if body.bot_id.is_some()
            || body.subtype.as_deref() == Some("bot_message")
            || (bot_user_id.is_some() && body.user.as_deref() == bot_user_id)
        {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::AutomatedSender);
        }

        // Closed subtype allowlist: drop edits, deletes, joins, leaves, etc.
        if let Some(subtype) = body.subtype.as_deref()
            && !ALLOWED_MESSAGE_SUBTYPES.contains(&subtype)
        {
            // An edit is not stored, but everyone in the conversation sees it: a link code
            // edited in is burned all the same (finding 01 #2).
            if let Some(edited) = body.message.as_ref().and_then(|m| m.text.as_deref())
                && let Err(error) =
                    burn_seen_link_codes(self.identities.as_ref(), event.company_id, edited).await
            {
                return retry_storage(&error.to_string());
            }
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedSubtype);
        }

        let Some(user_id) = body.user.as_deref().filter(|s| !s.trim().is_empty()) else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        };
        let Some(channel_id) = body.channel.as_deref().filter(|s| !s.trim().is_empty()) else {
            return terminal_invalid("Slack message event omitted channel");
        };
        let Some(ts) = body.ts.as_deref().filter(|s| !s.trim().is_empty()) else {
            return terminal_invalid("Slack message event omitted ts");
        };
        let raw_text = body.text.as_deref().unwrap_or_default();

        let normalized_text = self
            .translate_slack_mentions(event.company_id, expected_team_id, bot_user_id, raw_text)
            .await;

        let Ok(message_key) = ExternalMessageKey::parse(ts) else {
            return terminal_invalid("Invalid Slack message ts");
        };
        let thread_ts_str = body.thread_ts.as_deref().unwrap_or(ts);
        let Ok(thread_key) = ExternalThreadKey::parse(thread_ts_str) else {
            return terminal_invalid("Invalid Slack thread_ts");
        };
        let reply_thread_keys =
            match BoundedVec::parse("reply thread keys", vec![thread_key.clone()]) {
                Ok(keys) => keys,
                Err(error) => return terminal_invalid(&error.to_string()),
            };
        let mut reply_msg_vec = Vec::new();
        if let Some(parent_ts) = body.thread_ts.as_deref()
            && parent_ts != ts
            && let Ok(parent_key) = ExternalMessageKey::parse(parent_ts)
        {
            reply_msg_vec.push(parent_key);
        }
        let reply_message_keys = match BoundedVec::parse("reply message keys", reply_msg_vec) {
            Ok(keys) => keys,
            Err(error) => return terminal_invalid(&error.to_string()),
        };
        let direct_parent_message_key = reply_message_keys.first().cloned();
        let author = match slack_identity(expected_team_id, user_id) {
            Ok(id) => id,
            Err(detail) => return terminal_invalid(detail),
        };
        let subject = derive_subject(&normalized_text);
        let content = match CanonicalContent::parse(subject, normalized_text.clone()) {
            Ok(c) => c,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        // Link codes are screened before any routing, so a code is redeemed only from a DM and
        // never stored anywhere others can read it (finding 01 #2).
        let conversation = if body.channel_type.as_deref() == Some("im") {
            ChatConversation::OneToOne
        } else {
            ChatConversation::Shared
        };
        match screen_link_codes(
            self.identities.as_ref(),
            event.company_id,
            installation_id,
            &author,
            conversation,
            raw_text,
            None,
        )
        .await
        {
            Ok(Some(reason)) => return InboundEventDecodeOutcome::Ignore(reason),
            Ok(None) => {}
            Err(error) => return retry_storage(&error.to_string()),
        }

        let endpoint = match build_endpoint(installation_id, expected_team_id, channel_id) {
            Ok(ep) => ep,
            Err(detail) => return terminal_invalid(detail),
        };
        let active_binding = match self
            .bindings
            .find_active_binding_by_endpoint(&endpoint)
            .await
        {
            Ok(found) => found.filter(|b| b.company_id == event.company_id),
            Err(error) => return retry_storage(&error.to_string()),
        };

        if let Some(binding) = active_binding {
            let draft = InboundDraft {
                sent_at: None,
                author_display: None,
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
            return match self
                .thread_use_cases
                .preflight_binding_inbound(&binding, draft, ReplyDelivery::Send)
                .await
            {
                Ok(InboundPreflight::Accepted(prepared)) => {
                    InboundEventDecodeOutcome::Message(Box::new(prepared.into_commit_request()))
                }
                Ok(InboundPreflight::Rejected(result)) => InboundEventDecodeOutcome::Ignore(
                    map_rejection_to_ignore(result.rejection.as_ref()),
                ),
                Err(error) => retry_storage(&error.to_string()),
            };
        }

        // Direct message (`channel_type == "im"`) without an explicit channel binding:
        // resolve to an explicitly addressed `@agent_slug` principal or the linked team member's
        // personal address (honoring the organization-plan rule in `plan/.archive/slack-integration/README.md`).
        if body.channel_type.as_deref() == Some("im") {
            return self
                .decode_direct_message(
                    event,
                    &author,
                    channel_id,
                    ts,
                    thread_ts_str,
                    &normalized_text,
                    content,
                )
                .await;
        }

        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::InactiveBinding)
    }

    #[allow(clippy::too_many_arguments)]
    async fn decode_direct_message(
        &self,
        event: &InboundEventRecord,
        author: &QualifiedIdentity,
        channel_id: &str,
        ts: &str,
        thread_ts: &str,
        normalized_text: &str,
        content: CanonicalContent,
    ) -> InboundEventDecodeOutcome {
        let verified_sender = match self
            .identities
            .find_verified_principal_for_identity(event.company_id, author)
            .await
        {
            Ok(found) => found,
            Err(error) => return retry_storage(&error.to_string()),
        };
        let Some((_person_principal, own_slug)) = verified_sender else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage);
        };
        let company = match self.companies.get_by_id(event.company_id).await {
            Ok(Some(company)) => company,
            Ok(None) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::InactiveBinding,
                );
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        // Check if the DM explicitly addresses an agent/desk slug via `@slug`, else fall back to
        // the linked team member's own direct address.
        let target_slug = first_authored_mention_slug(normalized_text).or(own_slug);
        let Some(target_slug) = target_slug else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::InactiveBinding);
        };
        let selector = AddressSelector::Qualified {
            company: company.slug.clone(),
            channel: target_slug,
        };

        // Qualify DM external keys by Slack DM channel so they cannot collide with email keys.
        let Ok(message_key) = ExternalMessageKey::parse(format!("slack-im:{channel_id}:{ts}"))
        else {
            return terminal_invalid("Invalid Slack DM message key");
        };
        let Ok(thread_key) = ExternalThreadKey::parse(format!("slack-im:{channel_id}:{thread_ts}"))
        else {
            return terminal_invalid("Invalid Slack DM thread key");
        };
        let Ok(reply_thread_keys) =
            BoundedVec::parse("reply thread keys", vec![thread_key.clone()])
        else {
            return terminal_invalid("Invalid Slack DM reply thread keys");
        };
        let mut dm_reply_msgs = Vec::new();
        if thread_ts != ts
            && let Ok(parent_key) =
                ExternalMessageKey::parse(format!("slack-im:{channel_id}:{thread_ts}"))
        {
            dm_reply_msgs.push(parent_key);
        }
        let Ok(reply_message_keys) = BoundedVec::parse("reply message keys", dm_reply_msgs) else {
            return terminal_invalid("Invalid Slack DM reply message keys");
        };
        let direct_parent_message_key = reply_message_keys.first().cloned();

        let routing = match InboundRouting::parse(vec![AddressedRecipient {
            role: RecipientRole::To,
            handle: author.clone(),
            target: AddressedTarget::Platform(vec![selector]),
            disposition: MessageDisposition::Answer,
        }]) {
            Ok(routing) => routing,
            Err(error) => return terminal_invalid(&error.to_string()),
        };
        let draft = InboundDraft {
            sent_at: None,
            author_display: None,
            direct_parent_message_key,
            event_key: Some(event.external_event_key.clone()),
            message_key,
            thread_key,
            reply_message_keys,
            reply_thread_keys,
            author: author.clone(),
            addressed: BoundedVec::empty(),
            content,
            attachments: BoundedVec::empty(),
            directives: IngressDirectives::default(),
            policy: IngressPolicyFacts::InstalledConversation,
            correlation_id: event.correlation_id,
            extension: ProtocolExtension::none(),
        };
        let inbound = InboundMessage::arriving(draft, routing, IngressOrigin::ExternalTransport);
        match self.thread_use_cases.preflight_inbound(inbound).await {
            Ok(InboundPreflight::Accepted(prepared)) => {
                InboundEventDecodeOutcome::Message(Box::new(prepared.into_commit_request()))
            }
            Ok(InboundPreflight::Rejected(result)) => InboundEventDecodeOutcome::Ignore(
                map_rejection_to_ignore(result.rejection.as_ref()),
            ),
            Err(error) => retry_storage(&error.to_string()),
        }
    }

    /// Translates Slack `<@U12345>` / `<@U12345|display>` tokens into canonical `@handle` tokens
    /// for verified linked company members, stripping self-mentions of the Slack app bot user.
    async fn translate_slack_mentions(
        &self,
        company_id: uuid::Uuid,
        team_id: &str,
        bot_user_id: Option<&str>,
        raw: &str,
    ) -> String {
        let mut out = String::with_capacity(raw.len());
        let bytes = raw.as_bytes();
        let mut i = 0;

        while i < bytes.len() {
            if bytes[i] == b'<'
                && i + 2 < bytes.len()
                && bytes[i + 1] == b'@'
                && let Some(rel_end) = raw[i + 2..].find('>')
            {
                let inner = &raw[i + 2..i + 2 + rel_end];
                let (slack_uid, fallback_label) = match inner.split_once('|') {
                    Some((uid, label)) => (uid, Some(label)),
                    None => (inner, None),
                };
                if bot_user_id.is_some_and(|bot| bot == slack_uid) {
                    // Strip leading bot address ping without eating surrounding words.
                    i += 2 + rel_end + 1;
                    if i < bytes.len() && bytes[i] == b' ' && out.is_empty() {
                        i += 1;
                    }
                    continue;
                }
                if let Ok(identity) = slack_identity(team_id, slack_uid)
                    && let Ok(Some((_, Some(slug)))) = self
                        .identities
                        .find_verified_principal_for_identity(company_id, &identity)
                        .await
                {
                    out.push('@');
                    out.push_str(slug.as_str());
                } else if let Some(label) = fallback_label {
                    out.push('@');
                    out.push_str(label.trim());
                } else {
                    out.push_str(&raw[i..=i + 2 + rel_end]);
                }
                i += 2 + rel_end + 1;
                continue;
            }
            let ch = raw[i..].chars().next().expect("valid utf8");
            out.push(ch);
            i += ch.len_utf8();
        }
        out.trim().to_string()
    }
}

#[async_trait]
impl InboundEventDecoder for SlackInboundDecoder {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    async fn decode(&self, event: &InboundEventRecord) -> InboundEventDecodeOutcome {
        let Some(installation_id) = event.installation_id else {
            return terminal_invalid("Slack inbound event is missing installation_id");
        };
        let installation = match self
            .installations
            .get_installation(event.company_id, installation_id)
            .await
        {
            Ok(Some(inst)) if inst.transport == TransportKind::Slack && inst.is_usable() => inst,
            Ok(_) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::InactiveBinding,
                );
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        let endpoint_kind = event
            .safe_header_facts
            .iter()
            .find_map(|(k, v)| (k == "slack_endpoint").then_some(v))
            .unwrap_or("events");

        if endpoint_kind == "interactions" {
            self.decode_interaction(
                event,
                installation_id,
                installation.external_tenant_key.as_str(),
            )
            .await
        } else {
            let bot_user_id = installation
                .metadata
                .get("bot_user_id")
                .and_then(Value::as_str);
            self.decode_event_callback(
                event,
                installation_id,
                installation.external_tenant_key.as_str(),
                bot_user_id,
            )
            .await
        }
    }
}

/// Parses Slack interactivity payloads whether sent as `application/x-www-form-urlencoded`
/// (`payload=<url-encoded-json>`) or raw JSON.
pub(crate) fn extract_interaction_json(raw: &[u8]) -> Result<Value, &'static str> {
    let trimmed = raw.iter().copied().find(|b| !b.is_ascii_whitespace());
    if trimmed == Some(b'{') {
        return serde_json::from_slice(raw).map_err(|_| "Malformed Slack interaction JSON");
    }
    let pairs: Vec<(String, String)> =
        serde_urlencoded::from_bytes(raw).map_err(|_| "Malformed Slack interaction form body")?;
    let payload_str = pairs
        .into_iter()
        .find_map(|(k, v)| (k == "payload").then_some(v))
        .ok_or("Slack interaction form body omitted payload field")?;
    serde_json::from_str(&payload_str)
        .map_err(|_| "Malformed JSON inside Slack interaction payload")
}

fn build_endpoint(
    installation_id: InstallationId,
    team_id: &str,
    channel_id: &str,
) -> Result<InboundEndpoint, &'static str> {
    let namespace = EndpointNamespace::parse(team_id).map_err(|_| "Invalid Slack team_id")?;
    let external_endpoint_key =
        ExternalEndpointKey::parse(channel_id).map_err(|_| "Invalid Slack channel_id")?;
    Ok(InboundEndpoint {
        transport: TransportKind::Slack,
        installation_id: Some(installation_id),
        namespace,
        external_endpoint_key,
    })
}

fn slack_identity(team_id: &str, user_id: &str) -> Result<QualifiedIdentity, &'static str> {
    let namespace = IdentityNamespace::parse(team_id).map_err(|_| "Invalid Slack team_id")?;
    let subject = IdentitySubject::parse(user_id).map_err(|_| "Invalid Slack user_id")?;
    Ok(QualifiedIdentity::new(
        TransportKind::Slack,
        namespace,
        subject,
    ))
}

fn first_authored_mention_slug(text: &str) -> Option<ChannelSlug> {
    match authored_mention_tokens(&MentionBody::Authored(text.to_string())) {
        AuthoredMentions::Tokens(tokens) => tokens.into_iter().next().map(ChannelSlug::from),
        AuthoredMentions::Unseparable => None,
    }
}

fn derive_subject(text: &str) -> String {
    let first_line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Slack message");
    let clipped: String = first_line.chars().take(120).collect();
    if clipped.is_empty() {
        "Slack message".into()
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

struct SlackModalRequest {
    action_id: String,
    choice: Option<String>,
    trigger_id: Option<String>,
}

struct ParsedSlackInteraction {
    channel_id: String,
    message_ts: String,
    action_id: String,
    prompt_id: InteractivePromptId,
    note: Option<String>,
    modal_request: Option<SlackModalRequest>,
}

fn parse_block_action_interaction(
    payload_json: &Value,
) -> Result<ParsedSlackInteraction, InboundEventDecodeOutcome> {
    let channel_id = payload_json
        .pointer("/channel/id")
        .or_else(|| payload_json.pointer("/container/channel_id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let message_ts = payload_json
        .pointer("/message/ts")
        .or_else(|| payload_json.pointer("/container/message_ts"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(action) = payload_json
        .get("actions")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
    else {
        return Err(InboundEventDecodeOutcome::Ignore(
            InboundEventIgnoreReason::UnsupportedEvent,
        ));
    };
    let raw_value = action
        .get("value")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let parsed: SlackActionValue = serde_json::from_str(raw_value).map_err(|_| {
        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent)
    })?;
    let trigger_id = payload_json
        .get("trigger_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let modal_request = if parsed.opens_modal {
        Some(SlackModalRequest {
            action_id: parsed.action_id.clone(),
            choice: parsed.choice.clone(),
            trigger_id,
        })
    } else {
        None
    };
    Ok(ParsedSlackInteraction {
        channel_id,
        message_ts,
        action_id: parsed.choice.unwrap_or(parsed.action_id),
        prompt_id: parsed.prompt_id,
        note: None,
        modal_request,
    })
}

fn map_views_open_error(error: SlackApiError) -> InboundEventDecodeOutcome {
    match error {
        SlackApiError::InvalidPayload { detail, .. }
        | SlackApiError::AuthRejected { detail, .. }
        | SlackApiError::DestinationUnavailable { detail, .. }
        | SlackApiError::Http(
            ChatHttpError::PolicyRefused { detail }
            | ChatHttpError::AuthRejected { detail, .. }
            | ChatHttpError::DestinationUnavailable { detail, .. }
            | ChatHttpError::ClientRejected { detail, .. },
        ) => InboundEventDecodeOutcome::Terminal {
            class: InboundEventErrorClass::InvalidPayload,
            detail: InboundFailureDetail::parse(truncate_detail(&detail)).unwrap_or_else(|_| {
                InboundFailureDetail::parse("Slack views.open refused").unwrap()
            }),
        },
        SlackApiError::Http(ChatHttpError::BodyTooLarge { limit }) => {
            InboundEventDecodeOutcome::Terminal {
                class: InboundEventErrorClass::ProviderFault,
                detail: InboundFailureDetail::parse(format!(
                    "Slack views.open response exceeded {limit} bytes"
                ))
                .unwrap_or_else(|_| {
                    InboundFailureDetail::parse("Slack views.open response too large").unwrap()
                }),
            }
        }
        SlackApiError::Ambiguous { detail, .. }
        | SlackApiError::Http(ChatHttpError::Ambiguous { detail, .. }) => {
            // A 3-second single-use `trigger_id` cannot be safely retried after an ambiguous POST.
            InboundEventDecodeOutcome::Terminal {
                class: InboundEventErrorClass::ProviderFault,
                detail: InboundFailureDetail::parse(truncate_detail(&detail)).unwrap_or_else(
                    |_| InboundFailureDetail::parse("Slack views.open ambiguous").unwrap(),
                ),
            }
        }
        SlackApiError::RateLimited { detail, .. }
        | SlackApiError::Http(ChatHttpError::RateLimited { detail, .. }) => {
            InboundEventDecodeOutcome::Retry {
                class: InboundEventErrorClass::RateLimited,
                detail: InboundFailureDetail::parse(truncate_detail(&detail)).unwrap_or_else(
                    |_| InboundFailureDetail::parse("Slack views.open rate limited").unwrap(),
                ),
            }
        }
        SlackApiError::NotApplied { detail, .. }
        | SlackApiError::Http(ChatHttpError::Unsent { detail, .. }) => retry_storage(&detail),
    }
}

fn truncate_detail(detail: &str) -> String {
    let cleaned: String = detail
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "Slack views.open failed".into();
    }
    if trimmed.len() <= 500 {
        return trimmed.to_string();
    }
    let mut end = 500;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim().to_string()
}

fn terminal_invalid(detail: &str) -> InboundEventDecodeOutcome {
    InboundEventDecodeOutcome::Terminal {
        class: InboundEventErrorClass::InvalidPayload,
        detail: InboundFailureDetail::parse(detail.chars().take(400).collect::<String>())
            .unwrap_or_else(|_| {
                InboundFailureDetail::parse("Invalid Slack inbound payload").expect("static")
            }),
    }
}

fn retry_storage(detail: &str) -> InboundEventDecodeOutcome {
    let cleaned: String = detail
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(400)
        .collect();
    InboundEventDecodeOutcome::Retry {
        class: InboundEventErrorClass::Dependency,
        detail: InboundFailureDetail::parse(cleaned.trim()).unwrap_or_else(|_| {
            InboundFailureDetail::parse("Transient storage error decoding Slack event")
                .expect("static")
        }),
    }
}

#[cfg(test)]
mod modal_error_tests {
    use super::*;
    use crate::entities::transport::FailureClass;

    #[test]
    fn map_views_open_error_classifies_every_http_and_slack_variant() {
        for terminal_invalid in [
            SlackApiError::InvalidPayload {
                code: "expired_trigger_id".into(),
                detail: "trigger expired".into(),
            },
            SlackApiError::AuthRejected {
                code: "invalid_auth".into(),
                detail: "bad token".into(),
            },
            SlackApiError::DestinationUnavailable {
                code: "channel_not_found".into(),
                detail: "gone".into(),
            },
            SlackApiError::Http(ChatHttpError::PolicyRefused {
                detail: "policy refused".into(),
            }),
            SlackApiError::Http(ChatHttpError::AuthRejected {
                status: 401,
                detail: "unauthorized".into(),
            }),
            SlackApiError::Http(ChatHttpError::DestinationUnavailable {
                status: 404,
                detail: "not found".into(),
            }),
            SlackApiError::Http(ChatHttpError::ClientRejected {
                status: 400,
                detail: "bad request".into(),
            }),
        ] {
            assert!(
                matches!(
                    map_views_open_error(terminal_invalid),
                    InboundEventDecodeOutcome::Terminal {
                        class: InboundEventErrorClass::InvalidPayload,
                        ..
                    }
                ),
                "expected Terminal(InvalidPayload)"
            );
        }

        for terminal_fault in [
            SlackApiError::Ambiguous {
                class: FailureClass::ProviderFault,
                detail: "maybe opened".into(),
            },
            SlackApiError::Http(ChatHttpError::Ambiguous {
                class: FailureClass::Timeout,
                detail: "timed out after send".into(),
            }),
            SlackApiError::Http(ChatHttpError::BodyTooLarge { limit: 1024 }),
        ] {
            assert!(
                matches!(
                    map_views_open_error(terminal_fault),
                    InboundEventDecodeOutcome::Terminal {
                        class: InboundEventErrorClass::ProviderFault,
                        ..
                    }
                ),
                "expected Terminal(ProviderFault)"
            );
        }

        for rate_limited in [
            SlackApiError::RateLimited {
                retry_after: std::time::Duration::from_secs(5),
                detail: "slow down".into(),
            },
            SlackApiError::Http(ChatHttpError::RateLimited {
                retry_after: std::time::Duration::from_secs(5),
                detail: "429".into(),
            }),
        ] {
            assert!(
                matches!(
                    map_views_open_error(rate_limited),
                    InboundEventDecodeOutcome::Retry {
                        class: InboundEventErrorClass::RateLimited,
                        ..
                    }
                ),
                "expected Retry(RateLimited)"
            );
        }

        for retryable in [
            SlackApiError::NotApplied {
                code: "transient".into(),
                detail: "try again".into(),
            },
            SlackApiError::Http(ChatHttpError::Unsent {
                class: FailureClass::Network,
                detail: "connection refused".into(),
            }),
        ] {
            let outcome = map_views_open_error(retryable);
            match outcome {
                InboundEventDecodeOutcome::Retry {
                    class: InboundEventErrorClass::Dependency,
                    detail,
                } => assert!(
                    !detail.as_str().contains("Unsent {"),
                    "must store clean detail, not raw Debug text: {}",
                    detail.as_str()
                ),
                _ => panic!("expected Retry(Dependency)"),
            }
        }
    }
}
