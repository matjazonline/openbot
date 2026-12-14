//! Microsoft Teams Bot Framework activity decoder ([`InboundEventDecoder`]).
//!
//! - Strips Teams `<at>BotName</at>` mention tags cleanly into canonical `@slug` mentions.
//! - Extracts `conversation.id` + reply-chain ID into `ExternalThreadKey` and `activity.id` into
//!   `ExternalMessageKey`.
//! - Resolves immutable `from.aadObjectId` as the `QualifiedIdentity` subject (never falling back
//!   to mutable display names or email claims).
//! - Routes channel messages through `ThreadUseCases::preflight_binding_inbound`, 1:1 personal DMs
//!   to explicit bindings / `@agent_slug` / linked member, and `invoke` (`adaptiveCard/action`)
//!   activities to [`InboundEventDecodeOutcome::InteractiveCallback`].

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use super::{cards::TeamsActionData, config::canonical_teams_tenant_id};
use crate::application::transport::chat_kit::identity_link::{
    ChatConversation, burn_seen_link_codes, screen_link_codes,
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
            InboundEventIgnoreReason, InstallationId, InteractiveCallback, QualifiedIdentity,
            RecipientRole, TransportKind,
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
        integration::InstallationPersistence,
        thread::{InboundMessage, InboundPreflight, IngressOrigin, ThreadUseCases},
    },
};

pub struct TeamsInboundDecoder {
    installations: Arc<dyn InstallationPersistence>,
    bindings: Arc<dyn ChannelBindingPersistence>,
    identities: Arc<dyn ParticipantIdentityLinker>,
    companies: Arc<dyn CompanyPersistence>,
    thread_use_cases: Arc<ThreadUseCases>,
}

impl TeamsInboundDecoder {
    pub fn new(
        installations: Arc<dyn InstallationPersistence>,
        bindings: Arc<dyn ChannelBindingPersistence>,
        identities: Arc<dyn ParticipantIdentityLinker>,
        companies: Arc<dyn CompanyPersistence>,
        thread_use_cases: Arc<ThreadUseCases>,
    ) -> Self {
        Self {
            installations,
            bindings,
            identities,
            companies,
            thread_use_cases,
        }
    }

    async fn decode_invoke(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        expected_tenant_id: &str,
        activity: &Value,
    ) -> InboundEventDecodeOutcome {
        let name = activity
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if name != "adaptiveCard/action" {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::UnsupportedEvent);
        }

        let actor_identity = match extract_aad_identity(expected_tenant_id, activity) {
            Ok(id) => id,
            Err(detail) => return terminal_invalid(detail),
        };

        let Some(action_obj) = activity.pointer("/value/action") else {
            return terminal_invalid("Teams adaptiveCard/action invoke omitted value.action");
        };
        let Some(data_val) = action_obj.get("data") else {
            return terminal_invalid("Teams adaptiveCard/action invoke omitted value.action.data");
        };
        let parsed: TeamsActionData = match serde_json::from_value(data_val.clone()) {
            Ok(data) => data,
            Err(_) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::UnsupportedEvent,
                );
            }
        };

        let Some(endpoint_conv_id) = extract_endpoint_conversation_id(activity) else {
            return terminal_invalid("Teams invoke omitted conversation.id");
        };
        let endpoint = match build_endpoint(installation_id, expected_tenant_id, &endpoint_conv_id)
        {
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

        // In Teams Adaptive Card invoke activities, `replyToId` identifies the card activity that
        // was clicked; fall back to `activity.id` if `replyToId` is omitted.
        let card_activity_id = activity
            .get("replyToId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                activity
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            });
        let Some(card_activity_id) = card_activity_id else {
            return terminal_invalid("Teams invoke omitted replyToId and id");
        };
        let Ok(external_message_key) = ExternalMessageKey::parse(card_activity_id) else {
            return terminal_invalid("Invalid Teams card activity id");
        };

        let action_id = parsed
            .choice
            .or_else(|| {
                action_obj
                    .get("verb")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
            })
            .unwrap_or(parsed.action_id);
        let note = parsed
            .openbot_note
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        if let Some(note_text) = note.as_deref()
            && let Err(error) =
                burn_seen_link_codes(self.identities.as_ref(), event.company_id, note_text).await
        {
            return retry_storage(&error.to_string());
        }

        InboundEventDecodeOutcome::InteractiveCallback(Box::new(InteractiveCallback {
            company_id: event.company_id,
            installation_id: Some(installation_id),
            actor_identity,
            binding_id: binding.id,
            external_message_key,
            prompt_id: parsed.prompt_id,
            action_id,
            note,
            callback_correlation_id: event.correlation_id.to_string(),
        }))
    }

    async fn decode_message(
        &self,
        event: &InboundEventRecord,
        installation_id: InstallationId,
        expected_tenant_id: &str,
        activity: &Value,
    ) -> InboundEventDecodeOutcome {
        // Ignore bot self-echoes.
        let from_id = activity.pointer("/from/id").and_then(Value::as_str);
        let recipient_id = activity.pointer("/recipient/id").and_then(Value::as_str);
        let from_role = activity.pointer("/from/role").and_then(Value::as_str);
        if from_role.is_some_and(|r| r.eq_ignore_ascii_case("bot"))
            || (from_id.is_some() && from_id == recipient_id)
        {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::AutomatedSender);
        }

        // Require immutable `from.aadObjectId`; never fall back to mutable display name or email.
        let author = match extract_aad_identity(expected_tenant_id, activity) {
            Ok(id) => id,
            Err(detail) => return terminal_invalid(detail),
        };

        let raw_text = activity
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let normalized_text = strip_teams_at_mentions(raw_text);
        if normalized_text.trim().is_empty() {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::EmptyContent);
        }

        // Link codes are screened before any routing, so a code is redeemed only from a personal
        // chat and never stored anywhere others can read it (finding 01 #2).
        let conversation = if activity
            .pointer("/conversation/conversationType")
            .and_then(Value::as_str)
            == Some("personal")
        {
            ChatConversation::OneToOne
        } else {
            ChatConversation::Shared
        };
        let sender_name = activity.pointer("/from/name").and_then(Value::as_str);
        match screen_link_codes(
            self.identities.as_ref(),
            event.company_id,
            installation_id,
            &author,
            conversation,
            raw_text,
            sender_name,
        )
        .await
        {
            Ok(Some(reason)) => return InboundEventDecodeOutcome::Ignore(reason),
            Ok(None) => {}
            Err(error) => return retry_storage(&error.to_string()),
        }

        let (endpoint_conv_id, thread_key, message_key, direct_parent_message_key) =
            match extract_teams_keys(activity) {
                Ok(keys) => keys,
                Err(detail) => return terminal_invalid(detail),
            };

        let reply_thread_keys =
            match BoundedVec::parse("reply thread keys", vec![thread_key.clone()]) {
                Ok(keys) => keys,
                Err(error) => return terminal_invalid(&error.to_string()),
            };
        let reply_msg_vec = direct_parent_message_key
            .clone()
            .into_iter()
            .collect::<Vec<_>>();
        let reply_message_keys = match BoundedVec::parse("reply message keys", reply_msg_vec) {
            Ok(keys) => keys,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let subject = derive_subject(&normalized_text);
        let content = match CanonicalContent::parse(subject, normalized_text.clone()) {
            Ok(c) => c,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let endpoint = match build_endpoint(installation_id, expected_tenant_id, &endpoint_conv_id)
        {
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
                author_display: activity
                    .pointer("/from/name")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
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

        // Personal 1:1 DM without an explicit channel binding: route to an explicitly addressed
        // `@agent_slug` or the linked company member's personal direct address.
        let conv_type = activity
            .pointer("/conversation/conversationType")
            .and_then(Value::as_str);
        if conv_type == Some("personal") {
            return self
                .decode_personal_dm(
                    event,
                    &author,
                    thread_key,
                    message_key,
                    direct_parent_message_key,
                    &normalized_text,
                    content,
                    activity
                        .pointer("/from/name")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                )
                .await;
        }

        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::InactiveBinding)
    }

    #[allow(clippy::too_many_arguments)]
    async fn decode_personal_dm(
        &self,
        event: &InboundEventRecord,
        author: &QualifiedIdentity,
        thread_key: ExternalThreadKey,
        message_key: ExternalMessageKey,
        direct_parent_message_key: Option<ExternalMessageKey>,
        normalized_text: &str,
        content: CanonicalContent,
        author_display: Option<String>,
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
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::InactiveBinding);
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

        let target_slug = first_authored_mention_slug(normalized_text).or(own_slug);
        let Some(target_slug) = target_slug else {
            return InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::InactiveBinding);
        };
        let selector = AddressSelector::Qualified {
            company: company.slug.clone(),
            channel: target_slug,
        };

        let routing = match InboundRouting::parse(vec![AddressedRecipient {
            role: RecipientRole::To,
            handle: author.clone(),
            target: AddressedTarget::Platform(vec![selector]),
            disposition: MessageDisposition::Answer,
        }]) {
            Ok(routing) => routing,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let reply_thread_keys =
            match BoundedVec::parse("reply thread keys", vec![thread_key.clone()]) {
                Ok(keys) => keys,
                Err(error) => return terminal_invalid(&error.to_string()),
            };
        let reply_msg_vec = direct_parent_message_key
            .clone()
            .into_iter()
            .collect::<Vec<_>>();
        let reply_message_keys = match BoundedVec::parse("reply message keys", reply_msg_vec) {
            Ok(keys) => keys,
            Err(error) => return terminal_invalid(&error.to_string()),
        };

        let draft = InboundDraft {
            sent_at: None,
            author_display,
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
}

#[async_trait]
impl InboundEventDecoder for TeamsInboundDecoder {
    fn transport(&self) -> TransportKind {
        TransportKind::MicrosoftTeams
    }

    async fn decode(&self, event: &InboundEventRecord) -> InboundEventDecodeOutcome {
        let Some(installation_id) = event.installation_id else {
            return terminal_invalid("Teams inbound event is missing installation_id");
        };
        let installation = match self
            .installations
            .get_installation(event.company_id, installation_id)
            .await
        {
            Ok(Some(inst))
                if inst.transport == TransportKind::MicrosoftTeams && inst.is_usable() =>
            {
                inst
            }
            Ok(_) => {
                return InboundEventDecodeOutcome::Ignore(
                    InboundEventIgnoreReason::InactiveBinding,
                );
            }
            Err(error) => return retry_storage(&error.to_string()),
        };

        let activity: Value = match serde_json::from_slice(event.payload.as_bytes()) {
            Ok(val) => val,
            Err(error) => {
                return terminal_invalid(&format!("Invalid Teams activity JSON: {error}"));
            }
        };

        let raw_tenant_id = activity
            .pointer("/channelData/tenant/id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Ok(tenant_id) = canonical_teams_tenant_id(raw_tenant_id) else {
            return terminal_invalid("Teams activity channelData.tenant.id is not a valid UUID");
        };
        if tenant_id != installation.external_tenant_key.as_str() {
            return terminal_invalid(
                "Teams activity channelData.tenant.id does not match pinned installation",
            );
        }

        let activity_type = activity
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();

        match activity_type {
            "message" => {
                self.decode_message(
                    event,
                    installation_id,
                    installation.external_tenant_key.as_str(),
                    &activity,
                )
                .await
            }
            "invoke" => {
                self.decode_invoke(
                    event,
                    installation_id,
                    installation.external_tenant_key.as_str(),
                    &activity,
                )
                .await
            }
            "messageUpdate" => {
                // An edit is not stored, but everyone in the chat sees it: a link code edited in
                // is burned all the same (finding 01 #2).
                let edited = activity
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match burn_seen_link_codes(self.identities.as_ref(), event.company_id, edited).await
                {
                    Ok(()) => {
                        InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage)
                    }
                    Err(error) => retry_storage(&error.to_string()),
                }
            }
            _ => InboundEventDecodeOutcome::Ignore(InboundEventIgnoreReason::NotMessage),
        }
    }
}

/// Strips Microsoft Teams `<at>BotName</at>` and `<at id="0">BotName</at>` mention tags
/// case-insensitively into canonical `@slug` mentions.
pub fn strip_teams_at_mentions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some((open_start, open_end)) = find_at_open_tag(rest) {
        out.push_str(&rest[..open_start]);
        let after_open = &rest[open_end..];
        let Some((close_start, close_end)) = find_at_close_tag(after_open) else {
            out.push_str(&rest[open_start..]);
            return out.trim().to_string();
        };
        let raw_mention = after_open[..close_start].trim();
        let slug = normalize_mention_to_slug(raw_mention);
        if !slug.is_empty() {
            if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push('@');
            out.push_str(&slug);
        }
        rest = &after_open[close_end..];
    }
    out.push_str(rest);

    // Collapse repeated spaces introduced around stripped tags while preserving newlines.
    let mut lines = Vec::new();
    for line in out.lines() {
        let collapsed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
        lines.push(collapsed);
    }
    lines.join("\n").trim().to_string()
}

fn find_at_open_tag(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1].eq_ignore_ascii_case(&b'a')
            && bytes[i + 2].eq_ignore_ascii_case(&b't')
            && (bytes[i + 3] == b'>' || bytes[i + 3].is_ascii_whitespace())
            && let Some(rel_end) = s[i + 3..].find('>')
        {
            return Some((i, i + 3 + rel_end + 1));
        }
        i += 1;
    }
    None
}

fn find_at_close_tag(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2].eq_ignore_ascii_case(&b'a')
            && bytes[i + 3].eq_ignore_ascii_case(&b't')
            && bytes[i + 4] == b'>'
        {
            return Some((i, i + 5));
        }
        i += 1;
    }
    None
}

fn normalize_mention_to_slug(raw: &str) -> String {
    let stripped = raw.trim().trim_start_matches('@');
    let mut slug = String::with_capacity(stripped.len());
    let mut prev_dash = false;
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if matches!(ch, '-' | '_' | ' ') && !slug.is_empty() && !prev_dash {
            slug.push(if ch == '_' { '_' } else { '-' });
            prev_dash = true;
        }
    }
    slug.trim_end_matches(['-', '_']).to_string()
}

/// Extracts immutable `from.aadObjectId` as the `QualifiedIdentity` subject, qualified by the
/// pinned Microsoft 365 tenant namespace. Never falls back to mutable display names (`from.name`),
/// email claims, or channel-scoped `from.id`.
pub(crate) fn extract_aad_identity(
    tenant_id: &str,
    activity: &Value,
) -> Result<QualifiedIdentity, &'static str> {
    let aad_oid = activity
        .pointer("/from/aadObjectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Teams activity omitted immutable from.aadObjectId")?;
    let parsed_uuid = uuid::Uuid::parse_str(aad_oid)
        .map_err(|_| "Teams from.aadObjectId is not a valid Entra UUID")?;
    let namespace =
        IdentityNamespace::parse(tenant_id).map_err(|_| "Invalid Teams tenant namespace")?;
    let subject = IdentitySubject::parse(parsed_uuid.to_string())
        .map_err(|_| "Invalid Teams aadObjectId subject")?;
    Ok(QualifiedIdentity::new(
        TransportKind::MicrosoftTeams,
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

fn extract_endpoint_conversation_id(activity: &Value) -> Option<String> {
    if let Some(chan_id) = activity
        .pointer("/channelData/channel/id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(chan_id.to_string());
    }
    let raw_conv = activity
        .pointer("/conversation/id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let base = raw_conv
        .split_once(";messageid=")
        .map(|(left, _)| left)
        .unwrap_or(raw_conv);
    Some(base.to_string())
}

/// The key a Teams message has in this deployment, for ingress and egress alike, so a stored
/// mapping for a posted message is exactly the key a reply quoting it carries (finding 01 #4).
/// Activity IDs are millisecond timestamps, unique only within one conversation: in a personal
/// chat, where members' chats can share a target, the key carries the conversation, as Slack's
/// `slack-im:` keys do (finding 01 #9). Channel activity IDs stay bare.
pub(crate) fn teams_message_key(
    conversation_id: &str,
    personal: bool,
    activity_id: &str,
) -> Result<ExternalMessageKey, crate::entities::transport::TransportValueError> {
    if personal {
        ExternalMessageKey::parse(format!("teams-personal:{conversation_id}:{activity_id}"))
    } else {
        ExternalMessageKey::parse(activity_id)
    }
}

fn extract_teams_keys(
    activity: &Value,
) -> Result<
    (
        String,
        ExternalThreadKey,
        ExternalMessageKey,
        Option<ExternalMessageKey>,
    ),
    &'static str,
> {
    let activity_id = activity
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Teams message omitted activity.id")?;
    let raw_conv_id = activity
        .pointer("/conversation/id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Teams message omitted conversation.id")?;
    let endpoint_conv_id =
        extract_endpoint_conversation_id(activity).ok_or("Teams message omitted conversation")?;

    let conv_type = activity
        .pointer("/conversation/conversationType")
        .and_then(Value::as_str);
    let reply_to_id = activity
        .get("replyToId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let messageid_from_conv = raw_conv_id
        .split_once(";messageid=")
        .map(|(_, right)| right.trim())
        .filter(|s| !s.is_empty());

    let personal = conv_type == Some("personal");
    let (thread_key_str, parent_key) = if personal {
        let parent = reply_to_id
            .filter(|p| *p != activity_id)
            .and_then(|p| teams_message_key(&endpoint_conv_id, true, p).ok());
        (endpoint_conv_id.clone(), parent)
    } else {
        let root_id = messageid_from_conv.or(reply_to_id).unwrap_or(activity_id);
        let parent = if root_id != activity_id {
            ExternalMessageKey::parse(root_id).ok()
        } else {
            None
        };
        (format!("{endpoint_conv_id};messageid={root_id}"), parent)
    };

    let thread_key =
        ExternalThreadKey::parse(&thread_key_str).map_err(|_| "Invalid Teams ExternalThreadKey")?;
    let message_key = teams_message_key(&endpoint_conv_id, personal, activity_id)
        .map_err(|_| "Invalid Teams ExternalMessageKey")?;
    Ok((endpoint_conv_id, thread_key, message_key, parent_key))
}

fn build_endpoint(
    installation_id: InstallationId,
    tenant_id: &str,
    conversation_id: &str,
) -> Result<InboundEndpoint, &'static str> {
    let namespace =
        EndpointNamespace::parse(tenant_id).map_err(|_| "Invalid Teams tenant namespace")?;
    let key = ExternalEndpointKey::parse(conversation_id)
        .map_err(|_| "Invalid Teams conversation endpoint key")?;
    Ok(InboundEndpoint {
        transport: TransportKind::MicrosoftTeams,
        installation_id: Some(installation_id),
        namespace,
        external_endpoint_key: key,
    })
}

fn derive_subject(text: &str) -> String {
    let first_line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("Teams message")
        .trim();
    let truncated: String = first_line.chars().take(120).collect();
    if truncated.is_empty() {
        "Teams message".to_string()
    } else {
        truncated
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
    let bounded = InboundFailureDetail::parse(detail.chars().take(500).collect::<String>())
        .unwrap_or_else(|_| InboundFailureDetail::parse("Invalid Teams inbound payload").unwrap());
    InboundEventDecodeOutcome::Terminal {
        class: InboundEventErrorClass::InvalidPayload,
        detail: bounded,
    }
}

fn retry_storage(detail: &str) -> InboundEventDecodeOutcome {
    let bounded = InboundFailureDetail::parse(detail.chars().take(500).collect::<String>())
        .unwrap_or_else(|_| InboundFailureDetail::parse("Temporary storage error").unwrap());
    InboundEventDecodeOutcome::Retry {
        class: InboundEventErrorClass::Dependency,
        detail: bounded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Finding 01 #9 / FC-P01-B1-F2: two personal chats that send the same activity ID keep
    /// distinct message keys; a channel message keeps the bare activity ID.
    #[test]
    fn teams_personal_chat_message_keys_carry_the_conversation() {
        let personal = |conversation: &str, id: &str, reply_to: Option<&str>| {
            let mut activity = serde_json::json!({
                "id": id,
                "conversation": { "id": conversation, "conversationType": "personal" },
            });
            if let Some(parent) = reply_to {
                activity["replyToId"] = parent.into();
            }
            extract_teams_keys(&activity).unwrap()
        };
        let (_, _, first, _) = personal("a:member-one", "1700000001000", None);
        let (_, _, second, _) = personal("a:member-two", "1700000001000", None);
        assert_ne!(first, second);
        assert_eq!(first.as_str(), "teams-personal:a:member-one:1700000001000");
        let (_, _, _, parent) = personal("a:member-one", "1700000002000", Some("1700000001000"));
        assert_eq!(parent, Some(first));

        let channel = serde_json::json!({
            "id": "1700000001000",
            "conversation": { "id": "19:room@thread.tacv2;messageid=1700000001000" },
        });
        let (_, _, key, _) = extract_teams_keys(&channel).unwrap();
        assert_eq!(key.as_str(), "1700000001000");
    }

    #[test]
    fn teams_strip_at_mentions_converts_tags_to_canonical_slugs() {
        assert_eq!(
            strip_teams_at_mentions("<at>Triage Bot</at> please inspect this"),
            "@triage-bot please inspect this"
        );
        assert_eq!(
            strip_teams_at_mentions("Hey <at>ops_agent</at>, check <at>@billing</at>"),
            "Hey @ops_agent, check @billing"
        );
        assert_eq!(
            strip_teams_at_mentions("<at>triage</at> investigate incident #42"),
            "@triage investigate incident #42"
        );
        assert_eq!(
            strip_teams_at_mentions("<AT id=\"0\">Triage</AT> check <at id='1'>ops</at>"),
            "@triage check @ops"
        );
    }
}
