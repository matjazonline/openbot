//! Whom a room message addresses (plan 09 p02, gate 09R-P02-D1): resolved here against the roster
//! routing reads; the commit rechecks the room's and each addressee's revision.
use super::policy::{IngestRejection, IngressOrigin};
use super::routing::ThreadSender;
use crate::app_error::{AppError, AppResult};
use crate::entities::channel::Channel;
use crate::entities::message::CanonicalMessageId;
use crate::entities::room_addressing::{
    ExplicitMentions, MentionBody, RoomAddressing, RosterHandle, address_human_message,
    authored_mention_tokens, resolve_mention_spans,
};
use crate::transport::{InboundDraft, ThreadTarget};
use crate::use_cases::thread::ThreadUseCases;

impl ThreadUseCases {
    /// Whom this message addresses in one room: structured mentions from the product composer,
    /// `@handle` tokens from an email's authored text, else the author of an explicitly answered
    /// message. Agent and system messages address nobody implicitly.
    pub(super) async fn address_room(
        &self,
        room: &Channel,
        draft: &InboundDraft,
        sender: ThreadSender<'_>,
        reply_to: Option<CanonicalMessageId>,
        target: &ThreadTarget,
        too_many: impl FnOnce() -> IngestRejection,
    ) -> AppResult<Result<RoomAddressing, IngestRejection>> {
        let product = match sender.origin {
            IngressOrigin::Internal { .. } => {
                refuse_structured(draft)?;
                return Ok(Ok(RoomAddressing::none()));
            }
            IngressOrigin::TrustedApplication | IngressOrigin::Sandbox(_) => true,
            IngressOrigin::ExternalTransport => false,
        };
        let roster = self
            .thread_persistence
            .room_roster_handles(room.company_id, room.id)
            .await?;
        let mentions = explicit_mentions(product, draft, &roster)?;
        // The answered message's author, when the sender may read it. A product write that names
        // a message it may not read is refused; an email simply has no implicit addressee. A
        // product write answers only the message its caller chose: canonical ingress threads every
        // product message onto the latest one, which is threading, not a reply (02B.1).
        let explicit = if product {
            reply_to.filter(|_| draft.directives.reply_to_message_id.is_some())
        } else {
            reply_to
        };
        let parent_author = match (explicit, target) {
            (Some(parent), ThreadTarget::Existing(thread_id)) => {
                match self
                    .thread_persistence
                    .get_thread_message(*thread_id, parent)
                    .await?
                {
                    Some(message)
                        if crate::entities::access_level::visible_to(
                            sender.context.access_level,
                            message.access_level,
                        ) =>
                    {
                        Some(message.author.principal_id)
                    }
                    Some(_) if product => return Ok(Err(IngestRejection::UnknownRecipient)),
                    _ => None,
                }
            }
            _ => None,
        };
        match address_human_message(
            sender.context.principal_id,
            mentions,
            parent_author,
            &roster,
        ) {
            Ok(addressing) => Ok(Ok(addressing)),
            Err(reason) if product => Err(AppError::BadRequest(reason)),
            Err(_) => Ok(Err(too_many())),
        }
    }
}

/// The explicit mentions of a person's message: the product's structured spans, or the `@handle`
/// tokens of an email's authored text. Structured spans from anything but the product are refused.
fn explicit_mentions(
    product: bool,
    draft: &InboundDraft,
    roster: &[RosterHandle],
) -> AppResult<ExplicitMentions> {
    let structured = &draft.directives.mentions;
    if !product {
        refuse_structured(draft)?;
        return Ok(ExplicitMentions::Text(authored_mention_tokens(
            &mention_body(draft),
        )));
    }
    if structured.is_empty() {
        return Ok(ExplicitMentions::None);
    }
    let handle_of = |principal| {
        roster
            .iter()
            .find(|entry| entry.principal == principal)
            .map(|entry| entry.handle.clone())
    };
    resolve_mention_spans(draft.content.body_text(), structured, handle_of)
        .map(ExplicitMentions::Structured)
        .map_err(AppError::BadRequest)
}

fn refuse_structured(draft: &InboundDraft) -> AppResult<()> {
    if draft.directives.mentions.is_empty() {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "Only a person's product message carries structured mentions.".into(),
        ))
    }
}

/// The authored text an external transport produced for room `@handle` mention resolution:
/// email adapters supply their separated `mention_body`; installed chat conversations supply
/// their normalized authored message body directly; anything else is not guessed at.
fn mention_body(draft: &InboundDraft) -> MentionBody {
    match (&draft.policy, &draft.extension) {
        (_, crate::application::ports::thread::ProtocolExtension::Email { metadata, .. }) => {
            metadata
                .mention_body
                .clone()
                .unwrap_or(MentionBody::Unseparable)
        }
        (crate::transport::IngressPolicyFacts::InstalledConversation, _) => {
            MentionBody::Authored(draft.content.body_text().to_string())
        }
        _ => MentionBody::Unseparable,
    }
}
