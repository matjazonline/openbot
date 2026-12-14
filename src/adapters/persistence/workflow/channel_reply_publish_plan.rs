//! Validate the shared planner's effect against the exact frozen final artifact.
use super::channel_reply_publish_read::PublicationArtifact;
use super::*;
use crate::application::ports::thread::MessageCorrelation;
use crate::application::workflow::DeliveryPolicy;
use crate::application::workflow::message::{
    DestinationKind, MessagePlan, RouteCheck, RouteTarget,
};
use crate::entities::message::{
    CanonicalMessageId, MessageAudience, MessageDirection, ThreadEntryKind,
};
use crate::entities::transport::{ChannelBindingId, TransportKind};
use crate::entities::value_objects::EmailAddress;

struct ChatFinalRoute {
    binding_id: ChannelBindingId,
    transport: TransportKind,
}

struct FinalRoute<'a> {
    source: CanonicalMessageId,
    thread: Uuid,
    target: AddressTarget,
    recipient: Option<&'a EmailAddress>,
    chat: Option<ChatFinalRoute>,
    conversation: bool,
}

pub(super) fn matches(artifact: &PublicationArtifact, plan: &MessagePlan) -> bool {
    let Some(route) = route(&artifact.draft.routes.targets) else {
        return false;
    };
    let [destination] = plan.destinations.as_slice() else {
        return false;
    };
    let message = &destination.message;
    let check_matches = match (&route.chat, &destination.check) {
        (
            Some(chat),
            RouteCheck::ChatSource {
                source,
                thread,
                target,
                binding_id,
                transport,
            },
        ) => {
            *source == route.source
                && *thread == route.thread
                && *target == route.target
                && *binding_id == chat.binding_id
                && *transport == chat.transport
        }
        (
            None,
            RouteCheck::Source {
                source,
                thread,
                target,
            },
        ) => *source == route.source && *thread == route.thread && *target == route.target,
        _ => false,
    };
    if destination.kind != DestinationKind::Reply
        || destination.destination_id != route.source.as_uuid()
        || route.source != artifact.draft.source
        || destination.target != route.target
        || destination.thread_id != route.thread
        || destination.new_thread.is_some()
        || destination.principal_id.is_some()
        || message.id.as_uuid().is_nil()
        || message.thread_id != route.thread
        || message.subject != artifact.draft.content.subject()
        || message.clean_text_body != artifact.draft.content.body_text()
        || message.correlation_id != artifact.draft.routes.correlation_id
        || message.direction != MessageDirection::Outbound
        || message.role != artifact.draft.routes.author.role()
        || !artifact.draft.routes.author.matches_write(&message.author)
        || message.structured.is_some()
        || !message.attachments.is_empty()
        || !check_matches
    {
        return false;
    }
    let entry = if route.recipient.is_some() || route.chat.is_some() || route.conversation {
        ThreadEntryKind::Conversation
    } else {
        ThreadEntryKind::Note
    };
    if message.entry_kind != entry {
        return false;
    }
    let external = (route.recipient.is_some() || route.chat.is_some())
        && artifact.draft.routes.delivery_policy == DeliveryPolicy::Deliver;
    if !external {
        return destination.delivery.is_none()
            && destination.recipient.is_none()
            && message.audience == MessageAudience::InternalOnly
            && matches!(&message.correlation, MessageCorrelation::Internal);
    }
    let Some(delivery) = &destination.delivery else {
        return false;
    };
    let common_delivery_ok = !delivery.id.as_uuid().is_nil()
        && delivery.company_id == artifact.draft.scope.company.as_uuid()
        && delivery.message_id == message.id
        && delivery.target == route.target
        && delivery.correlation_id == message.correlation_id
        && delivery.source_binding_id == delivery.destination_binding_id
        && delivery.depends_on_delivery_id.is_none()
        && message.audience == MessageAudience::ExternalConversation
        && delivery.message_audience == MessageAudience::ExternalConversation
        && delivery.purpose == crate::application::transport::DeliveryPurpose::WorkflowReply;
    if !common_delivery_ok {
        return false;
    }
    if let Some(chat) = &route.chat {
        return delivery.transport == chat.transport
            && delivery.source_binding_id == chat.binding_id
            && delivery.destination_binding_id == chat.binding_id
            && delivery.external_destination.is_none()
            && destination.recipient.is_none()
            && matches!(&message.correlation, MessageCorrelation::Internal);
    }
    destination.recipient.as_ref() == route.recipient
        && delivery
            .external_destination
            .as_ref()
            .map(|recipient| recipient.as_str())
            == route.recipient.map(|recipient| recipient.as_str())
        && delivery.transport == TransportKind::Email
        && matches!(&message.correlation, MessageCorrelation::Email(_))
}

fn route(targets: &[RouteTarget]) -> Option<FinalRoute<'_>> {
    match targets {
        [
            RouteTarget::ReplyEmail {
                source,
                thread,
                sender,
                recipient,
                ..
            },
        ] => Some(FinalRoute {
            source: *source,
            thread: *thread,
            target: sender.target,
            recipient: Some(recipient),
            chat: None,
            conversation: true,
        }),
        [
            RouteTarget::RoomReplyEmail {
                source,
                thread,
                sender,
                recipient,
                ..
            },
        ] => Some(FinalRoute {
            source: *source,
            thread: *thread,
            target: sender.target,
            recipient: Some(recipient),
            chat: None,
            conversation: true,
        }),
        [
            RouteTarget::ReplyChat {
                source,
                thread,
                target,
                transport,
                binding_id,
                ..
            },
        ] => Some(FinalRoute {
            source: *source,
            thread: *thread,
            target: *target,
            recipient: None,
            chat: Some(ChatFinalRoute {
                binding_id: *binding_id,
                transport: *transport,
            }),
            conversation: true,
        }),
        [
            RouteTarget::ReplyInternal {
                source,
                thread,
                target,
                conversation,
            },
        ] => Some(FinalRoute {
            source: *source,
            thread: *thread,
            target: *target,
            recipient: None,
            chat: None,
            conversation: *conversation,
        }),
        _ => None,
    }
}
