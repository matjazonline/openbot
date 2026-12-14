//! Shared canonical message planning; provider sends belong to the delivery worker.
use super::*;
use crate::application::ports::thread::{
    MessageCorrelation, MessageParticipantWrite, qualified_email_identity,
};
use crate::application::transport::{
    ChatDeliveryContext, DeliveryComposer, DeliveryContext, DeliveryPurpose, DeliveryRequest,
    EmailDeliveryContext, EmailRelayTrace, EmailThreading, ExternalCorrelationStore,
    derive_outbound_thread_key,
};
use crate::domain::workflow::ActionInvocationId;
use crate::entities::channel::Channel;
use crate::entities::message::{MessageDirection, MessageParticipantKind, ThreadEntryKind};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct MessagePublicationIdentity {
    pub company: CompanyId,
    pub invocation: ActionInvocationId,
}

struct MessageDomain(String);

/// Explicit actions and channel finals use the same routing and rendering rules.
pub struct MessagePlanner {
    composer: DeliveryComposer,
    correlation: Arc<dyn ExternalCorrelationStore>,
    mail_domain: MessageDomain,
}

impl MessagePlanner {
    pub fn new(
        composer: DeliveryComposer,
        correlation: Arc<dyn ExternalCorrelationStore>,
        mail_domain: String,
    ) -> Self {
        Self {
            composer,
            correlation,
            mail_domain: MessageDomain(mail_domain),
        }
    }

    pub(crate) async fn plan(
        &self,
        identity: MessagePublicationIdentity,
        arguments: &MessageArguments,
        routes: &MessageRoutes,
    ) -> AppResult<MessagePlan> {
        let content = arguments.content();
        let source_key = format!("invocation:{}", identity.invocation.as_uuid());
        let mut destinations = Vec::with_capacity(routes.targets.len());
        let ids: Vec<(DestinationKind, Uuid)> = match arguments {
            MessageArguments::Send { destinations, .. } => destinations
                .iter()
                .map(|destination| (destination.kind, destination.id))
                .collect(),
            MessageArguments::Reply { source, .. } => {
                vec![(DestinationKind::Reply, source.as_uuid())]
            }
        };
        if ids.len() != routes.targets.len() {
            return Err(invalid_message());
        }
        for ((kind, destination_id), target) in ids.into_iter().zip(&routes.targets) {
            let planned = match target {
                RouteTarget::Channel { channel } => {
                    plan_channel(kind, destination_id, *channel, content, routes)
                }
                RouteTarget::ReplyInternal {
                    source,
                    thread,
                    target,
                    conversation,
                } => plan_internal_reply(*source, *thread, *target, *conversation, content, routes),
                RouteTarget::ReplyChat { .. } => {
                    self.plan_chat(
                        identity,
                        (kind, destination_id),
                        target,
                        content,
                        routes,
                        &source_key,
                    )
                    .await?
                }
                // Chosen only for a delivering run (09R-P05-D2 D2.3): never planned in-app.
                RouteTarget::RoomReplyEmail { .. }
                    if routes.delivery_policy
                        == crate::application::workflow::DeliveryPolicy::InAppOnly =>
                {
                    return Err(invalid_message());
                }
                RouteTarget::User { .. } | RouteTarget::ReplyEmail { .. }
                    if routes.delivery_policy
                        == crate::application::workflow::DeliveryPolicy::InAppOnly =>
                {
                    plan_in_app(kind, destination_id, target, content, routes)?
                }
                RouteTarget::User { .. }
                | RouteTarget::ReplyEmail { .. }
                | RouteTarget::RoomReplyEmail { .. } => {
                    self.plan_email(
                        identity,
                        (kind, destination_id),
                        target,
                        content,
                        routes,
                        &source_key,
                    )
                    .await?
                }
            };
            destinations.push(planned);
        }
        Ok(MessagePlan { destinations })
    }

    async fn plan_email(
        &self,
        identity: MessagePublicationIdentity,
        (kind, destination_id): (DestinationKind, Uuid),
        target: &RouteTarget,
        content: &CanonicalContent,
        routes: &MessageRoutes,
        source_key: &str,
    ) -> AppResult<PlannedDestination> {
        let email = EmailPlan::of(target, content)?;
        let from = Channel::address_for(
            &email.sender.slug,
            &routes.company_slug,
            &self.mail_domain.0,
        );
        let message_id = CanonicalMessageId::random();
        let composed = self
            .composer
            .compose(DeliveryRequest {
                company_id: identity.company.as_uuid(),
                target: email.sender.target,
                message_id,
                correlation_id: routes.correlation_id,
                purpose: email.purpose,
                source_key: source_key.to_string(),
                content,
                context: DeliveryContext::Email(EmailDeliveryContext {
                    from: from.clone(),
                    from_name: Some(email.sender.name.clone()),
                    recipient_to: email.recipient.clone(),
                    recipients_cc: Vec::new(),
                    threading: email.threading.clone(),
                    relay: Some(email.relay.clone()),
                }),
            })
            .await?;
        let message =
            email.message_write(routes, content, from, message_id, composed.correlation)?;
        Ok(PlannedDestination {
            kind,
            destination_id,
            new_thread: email.new_thread,
            target: email.sender.target,
            thread_id: email.thread_id,
            message,
            delivery: Some(composed.delivery),
            principal_id: email.principal,
            recipient: Some(email.recipient),
            check: email.check,
        })
    }

    async fn plan_chat(
        &self,
        identity: MessagePublicationIdentity,
        (kind, destination_id): (DestinationKind, Uuid),
        route_target: &RouteTarget,
        content: &CanonicalContent,
        routes: &MessageRoutes,
        source_key: &str,
    ) -> AppResult<PlannedDestination> {
        let RouteTarget::ReplyChat {
            source,
            thread,
            target,
            transport,
            binding_id,
            installation_id,
            external_endpoint_key,
            reply_to_message_key,
            conversation_kind,
        } = route_target
        else {
            return Err(invalid_message());
        };
        let check = RouteCheck::ChatSource {
            source: *source,
            thread: *thread,
            target: *target,
            binding_id: *binding_id,
            transport: *transport,
        };
        if routes.delivery_policy == crate::application::workflow::DeliveryPolicy::InAppOnly {
            let message = MessageWrite::internal(
                *thread,
                routes.author.message_author(),
                content.subject().to_string(),
                content.body_text().to_string(),
                MessageDirection::Outbound,
                routes.author.role(),
                routes.correlation_id,
            )
            .with_entry_kind(ThreadEntryKind::Conversation);
            return Ok(PlannedDestination {
                kind,
                destination_id,
                new_thread: None,
                target: *target,
                thread_id: *thread,
                message,
                delivery: None,
                principal_id: None,
                recipient: None,
                check,
            });
        }

        let (mapped_thread, first_message) = self
            .correlation
            .outbound_thread_placement(identity.company.as_uuid(), *binding_id, *thread)
            .await?;
        let external_thread_key = derive_outbound_thread_key(
            *transport,
            external_endpoint_key,
            *conversation_kind,
            mapped_thread.as_ref(),
            first_message.as_ref(),
        );
        let message_id = CanonicalMessageId::random();
        let composed = self
            .composer
            .compose(DeliveryRequest {
                company_id: identity.company.as_uuid(),
                target: *target,
                message_id,
                correlation_id: routes.correlation_id,
                purpose: DeliveryPurpose::WorkflowReply,
                source_key: source_key.to_string(),
                content,
                context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                    transport: *transport,
                    installation_id: *installation_id,
                    binding_id: *binding_id,
                    external_endpoint_key: external_endpoint_key.clone(),
                    external_thread_key,
                    reply_to_message_key: Some(reply_to_message_key.clone()),
                    interactive_prompt: None,
                    card_refresh: None,
                    author_label: None,
                    conversation_kind: *conversation_kind,
                })),
            })
            .await?;
        let message = MessageWrite {
            id: message_id,
            ..MessageWrite::internal(
                *thread,
                routes.author.message_author(),
                content.subject().to_string(),
                content.body_text().to_string(),
                MessageDirection::Outbound,
                routes.author.role(),
                routes.correlation_id,
            )
        }
        .external_conversation()
        .with_correlation(MessageCorrelation::Internal);
        Ok(PlannedDestination {
            kind,
            destination_id,
            new_thread: None,
            target: *target,
            thread_id: *thread,
            message,
            delivery: Some(composed.delivery),
            principal_id: None,
            recipient: None,
            check,
        })
    }
}

/// The email-specific facts of one destination, decided without I/O.
struct EmailPlan {
    sender: MessageSender,
    recipient: EmailAddress,
    threading: EmailThreading,
    relay: EmailRelayTrace,
    purpose: DeliveryPurpose,
    thread_id: Uuid,
    new_thread: Option<NewThread>,
    principal: Option<Uuid>,
    check: RouteCheck,
}
impl EmailPlan {
    fn message_write(
        &self,
        routes: &MessageRoutes,
        content: &CanonicalContent,
        from: EmailAddress,
        message_id: CanonicalMessageId,
        correlation: crate::transport::ports::RenderedCorrelation,
    ) -> AppResult<MessageWrite> {
        let provider_key = correlation.provider_key.ok_or_else(|| {
            AppError::BadRequest("Email delivery has no frozen Message-ID".into())
        })?;
        let crate::application::ports::thread::ProtocolExtension::Email {
            version: 1,
            metadata,
        } = correlation.extension
        else {
            return Err(AppError::Internal(
                "Email renderer returned non-email correlation".into(),
            ));
        };
        if metadata.rfc_message_id.as_str() != provider_key.as_str() {
            return Err(AppError::Internal(
                "Frozen email correlation disagrees with its provider key".into(),
            ));
        }
        Ok(MessageWrite {
            id: message_id,
            ..MessageWrite::internal(
                self.thread_id,
                routes.author.message_author(),
                content.subject().to_string(),
                content.body_text().to_string(),
                MessageDirection::Outbound,
                routes.author.role(),
                routes.correlation_id,
            )
        }
        .external_conversation()
        .with_participants(vec![
            MessageParticipantWrite::new(
                MessageParticipantKind::Sender,
                qualified_email_identity(from.as_str())?,
            ),
            MessageParticipantWrite::new(
                MessageParticipantKind::To,
                qualified_email_identity(self.recipient.as_str())?,
            ),
        ])
        .with_correlation(MessageCorrelation::Email(metadata)))
    }

    fn of(target: &RouteTarget, content: &CanonicalContent) -> AppResult<Self> {
        match target {
            RouteTarget::User {
                user,
                principal,
                email,
                sender,
            } => {
                // A user email always opens its own thread in the run channel: it never joins
                // (and so never answers or re-threads) a customer conversation.
                let thread_id = Uuid::new_v4();
                Ok(Self {
                    sender: sender.clone(),
                    recipient: email.clone(),
                    threading: EmailThreading::Standalone,
                    // The scheduled-delivery precedent: the sending channel starts the chain.
                    relay: EmailRelayTrace {
                        source_target: sender.target,
                        hop_count: 0,
                        trace_targets: vec![sender.target],
                    },
                    purpose: DeliveryPurpose::WorkflowSend,
                    thread_id,
                    new_thread: Some(NewThread {
                        goal_unit_id: None,
                        id: thread_id,
                        target: sender.target,
                        subject: content.subject().to_string(),
                    }),
                    principal: Some(*principal),
                    check: RouteCheck::Member {
                        user: *user,
                        principal: *principal,
                        email: email.clone(),
                        sender: sender.target,
                    },
                })
            }
            RouteTarget::ReplyEmail {
                source,
                thread,
                sender,
                recipient,
                in_reply_to,
                references,
                relay,
            }
            | RouteTarget::RoomReplyEmail {
                source,
                thread,
                sender,
                recipient,
                in_reply_to,
                references,
                relay,
            } => Ok(Self {
                sender: sender.clone(),
                recipient: recipient.clone(),
                threading: EmailThreading::Received {
                    in_reply_to: in_reply_to.clone(),
                    references: references.clone(),
                },
                // A reply continues the trace the source arrived with; with none recorded it
                // starts one, as direct mail does.
                relay: EmailRelayTrace {
                    source_target: sender.target,
                    hop_count: relay.as_ref().map_or(0, |relay| relay.hop_count),
                    trace_targets: relay
                        .as_ref()
                        .map(|relay| relay.trace_targets.clone())
                        .unwrap_or_default(),
                },
                purpose: DeliveryPurpose::WorkflowReply,
                thread_id: *thread,
                new_thread: None,
                principal: None,
                check: RouteCheck::Source {
                    source: *source,
                    thread: *thread,
                    target: sender.target,
                },
            }),
            RouteTarget::Channel { .. }
            | RouteTarget::ReplyInternal { .. }
            | RouteTarget::ReplyChat { .. } => Err(invalid_message()),
        }
    }
}

fn plan_channel(
    kind: DestinationKind,
    destination_id: Uuid,
    channel: Uuid,
    content: &CanonicalContent,
    routes: &MessageRoutes,
) -> PlannedDestination {
    let thread_id = Uuid::new_v4();
    let message = MessageWrite::internal(
        thread_id,
        routes.author.message_author(),
        content.subject().to_string(),
        content.body_text().to_string(),
        MessageDirection::Outbound,
        routes.author.role(),
        routes.correlation_id,
    )
    // It opens its own thread, so a conversation entry answers no earlier turn.
    .with_entry_kind(ThreadEntryKind::Conversation);
    PlannedDestination {
        kind,
        destination_id,
        new_thread: Some(NewThread {
            goal_unit_id: None,
            id: thread_id,
            target: crate::entities::address::AddressTarget::Desk(channel),
            subject: content.subject().to_string(),
        }),
        target: crate::entities::address::AddressTarget::Desk(channel),
        thread_id,
        message,
        delivery: None,
        principal_id: None,
        recipient: None,
        check: RouteCheck::Channel {
            channel,
            writer: routes.author.agent(),
        },
    }
}

/// An email target of an `in_app_only` run (channel simulation's test mode, p08 D1.7): the same
/// thread and the same route checks as the email plan, the message published in-app, and no
/// delivery. A member's send still opens its own thread, with the member as its participant.
fn plan_in_app(
    kind: DestinationKind,
    destination_id: Uuid,
    target: &RouteTarget,
    content: &CanonicalContent,
    routes: &MessageRoutes,
) -> AppResult<PlannedDestination> {
    let email = EmailPlan::of(target, content)?;
    let message = MessageWrite::internal(
        email.thread_id,
        routes.author.message_author(),
        content.subject().to_string(),
        content.body_text().to_string(),
        MessageDirection::Outbound,
        routes.author.role(),
        routes.correlation_id,
    )
    .with_entry_kind(ThreadEntryKind::Conversation);
    Ok(PlannedDestination {
        kind,
        destination_id,
        new_thread: email.new_thread,
        target: email.sender.target,
        thread_id: email.thread_id,
        message,
        delivery: None,
        principal_id: email.principal,
        recipient: None,
        check: email.check,
    })
}

fn plan_internal_reply(
    source: CanonicalMessageId,
    thread: Uuid,
    target: crate::entities::address::AddressTarget,
    conversation: bool,
    content: &CanonicalContent,
    routes: &MessageRoutes,
) -> PlannedDestination {
    // A note: it neither answers a customer turn nor carries email headers. In a room it is the
    // thread's conversation, still in-app only.
    let message = MessageWrite::internal(
        thread,
        routes.author.message_author(),
        content.subject().to_string(),
        content.body_text().to_string(),
        MessageDirection::Outbound,
        routes.author.role(),
        routes.correlation_id,
    )
    .with_entry_kind(if conversation {
        ThreadEntryKind::Conversation
    } else {
        ThreadEntryKind::Note
    });
    PlannedDestination {
        kind: DestinationKind::Reply,
        destination_id: source.as_uuid(),
        new_thread: None,
        target,
        thread_id: thread,
        message,
        delivery: None,
        principal_id: None,
        recipient: None,
        check: RouteCheck::Source {
            source,
            thread,
            target,
        },
    }
}
