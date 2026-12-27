//! Inbound ingest: one canonical message, one atomic commit.
//!
//! The pipeline is named phases, in this order:
//!
//! 1. [`policy::guard_ingress`] -- pure rejections: authentication, hops, loops, auto-replies.
//! 2. [`ThreadUseCases::resolve_addresses`] -- selectors to tenant-scoped channels and bindings,
//!    with the principal/ACL decision folded into the same walk over the addresses.
//! 3. [`ThreadUseCases::prepare_channels`] -- the thread each channel continues or opens, and the
//!    pure participant, third-party and turn-limit policy that goes with it.
//! 4. [`commit::CommitPlan`] -- one `InboundCommitRequest` naming every row that must agree,
//!    handed to the committer in a single call.
//! 5. [`ThreadUseCases::assemble_result`] -- read back what was committed, for the caller that is
//!    about to run the agent in-process.
//!
//! Nothing before the commit writes anything. An authorization or validation rejection therefore
//! leaves no message, no mapping, no thread and no task behind, which is the property the previous
//! shape -- a `create_thread` here, a `create_message` there, an `enqueue_task` at the end -- could
//! not state.
//!
//! The I/O phases stay `async` and the decisions do not: everything in [`policy`] is a free
//! function over already-loaded values, which is what lets those rules be unit-tested with no
//! database and no mocks, and what keeps this chain's stack frames shallow.

mod canonical;
pub(in crate::application::use_cases::thread) use canonical::canonical_subject;
pub(crate) mod commit;
pub(crate) mod policy;
mod relay;
mod room_addressing;
mod routing;

use std::{
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use tracing::{info, instrument, warn};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    entities::{
        correlation::CorrelationId,
        message::{AttachmentMetadata, CanonicalMessageId},
        transport::QualifiedIdentity,
        value_objects::ThreadIndexParseError,
    },
    transport::{
        BoundedVec, InboundCommitOutcome, InboundCommitRequest, InboundDraft, InboundRouting,
        MAX_ATTACHMENTS, MessageDisposition, ReplyDelivery,
    },
    use_cases::thread::{
        ChannelMatch, InboundIngestResult, ThreadUseCases, ingest::commit::CommitPlan,
        support::DirectoryCache,
    },
};

pub use policy::{IngestRejection, IngressOrigin};

/// A protocol-agnostic, canonical message ingress intent.
///
/// Direct application entry points (UI reply/compose, schedulers, internal tools,
/// non-email transports) construct this to submit a message to a channel without
/// synthesizing or parsing MIME/RFC email strings and headers.
#[derive(Debug, Clone)]
pub struct CanonicalMessageIngress {
    pub company_id: Uuid,
    pub target: crate::entities::address::AddressTarget,
    /// Explicit target thread, if continuing an existing conversation.
    pub target_thread_id: Option<Uuid>,
    /// Specific message turn being answered, if this is a direct reply.
    pub reply_to_message_id: Option<CanonicalMessageId>,
    /// The qualified identity of the author (e.g. email, user, or platform).
    pub author: QualifiedIdentity,
    /// Optional conversation/thread subject. If `None` on a reply, inherits from the thread.
    pub subject: Option<String>,
    /// The text body of the message.
    pub text_body: String,
    /// Canonical attachment metadata already stored or associated with the message.
    pub attachments: Vec<AttachmentMetadata>,
    /// Whether the response from an agent should be delivered externally or kept in-app.
    pub reply_delivery: ReplyDelivery,
    /// Whether to run an agent (`Answer`) or record context only (`FileOnly`).
    pub disposition: MessageDisposition,
    /// The authenticated origin of the request.
    pub origin: IngressOrigin,
    /// The nonce of the application Message-ID when the caller asked for an idempotent send: a
    /// retry derives the same key and is recognised as the same message (09R-P05-D2 D2.1).
    pub idempotency: Option<Uuid>,
    /// Optional correlation id, preserved if this is part of an existing chain.
    pub correlation_id: Option<CorrelationId>,
    /// Structured mentions from the product composer (plan 09 p02); only a room accepts them.
    pub mentions: Vec<crate::entities::room_addressing::MentionSpan>,
}

impl CanonicalMessageIngress {
    pub fn new(
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
        author: QualifiedIdentity,
        text_body: impl Into<String>,
        origin: IngressOrigin,
    ) -> Self {
        Self {
            company_id,
            target,
            target_thread_id: None,
            reply_to_message_id: None,
            author,
            subject: None,
            text_body: text_body.into(),
            attachments: Vec::new(),
            reply_delivery: ReplyDelivery::Send,
            disposition: MessageDisposition::Answer,
            origin,
            idempotency: None,
            correlation_id: None,
            mentions: Vec::new(),
        }
    }

    pub fn with_idempotency(mut self, nonce: Uuid) -> Self {
        self.idempotency = Some(nonce);
        self
    }

    pub fn with_mentions(
        mut self,
        mentions: Vec<crate::entities::room_addressing::MentionSpan>,
    ) -> Self {
        self.mentions = mentions;
        self
    }

    pub fn with_target_thread(mut self, thread_id: Uuid) -> Self {
        self.target_thread_id = Some(thread_id);
        self
    }

    pub fn with_reply_to_message(mut self, message_id: CanonicalMessageId) -> Self {
        self.reply_to_message_id = Some(message_id);
        self
    }

    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    pub fn with_attachments(mut self, attachments: Vec<AttachmentMetadata>) -> Self {
        self.attachments = attachments;
        self
    }

    pub fn with_reply_delivery(mut self, delivery: ReplyDelivery) -> Self {
        self.reply_delivery = delivery;
        self
    }

    pub fn with_disposition(mut self, disposition: MessageDisposition) -> Self {
        self.disposition = disposition;
        self
    }

    pub fn with_correlation_id(mut self, correlation_id: CorrelationId) -> Self {
        self.correlation_id = Some(correlation_id);
        self
    }
}

/// One inbound message offered to the application, whatever transport carried it.
///
/// The adapter states the first two fields; only the code path that actually authenticated the
/// message can state `origin`, which is what keeps a header from claiming to be a trusted internal
/// relay.
#[derive(Debug, Clone)]
pub struct InboundMessage {
    pub draft: InboundDraft,
    pub routing: InboundRouting,
    pub origin: IngressOrigin,
    pub reply_delivery: ReplyDelivery,
    /// Hints the adapter parsed but could not use, for the counters that watch them.
    pub unusable_hints: Vec<UnusableHint>,
}

/// The result of every read-only ingress decision. Only the accepted arm may proceed to uploads
/// and the atomic commit.
pub enum InboundPreflight {
    Rejected(Box<InboundIngestResult>),
    Accepted(Box<PreparedInbound>),
}

/// An accepted, still-uncommitted message. Attachment bytes remain outside this type; the email
/// adapter replaces their metadata after content-addressed storage succeeds or fails.
pub struct PreparedInbound {
    plan: CommitPlan,
    stored_attachment_count: usize,
    failed_attachment_count: usize,
}

impl PreparedInbound {
    /// This message as the commit request it will be written by, without writing it.
    ///
    /// The two ingress shapes need the same plan at different moments. A listener that must answer
    /// its own session commits inline through [`ThreadUseCases::commit_prepared_inbound`] and reads
    /// the result back. A transport whose events come off the durable inbox cannot: the worker owns
    /// the execution fence, and only it may put the live lease into `claimed_event` so the event's
    /// completion and the message become durable together. So a decoder hands the plan over and the
    /// worker commits it.
    ///
    /// `claimed_event` is deliberately left `None` here. Filling it is the worker's alone.
    pub fn into_commit_request(self) -> InboundCommitRequest {
        self.plan.request()
    }

    pub fn replace_attachments(
        &mut self,
        attachments: BoundedVec<crate::entities::message::AttachmentMetadata, MAX_ATTACHMENTS>,
        stored_count: usize,
        failed_count: usize,
    ) {
        self.plan.replace_attachments(attachments);
        self.stored_attachment_count = stored_count;
        self.failed_attachment_count = failed_count;
    }
}

impl InboundMessage {
    /// A message that arrived over a verifying transport and expects a real answer.
    pub fn arriving(draft: InboundDraft, routing: InboundRouting, origin: IngressOrigin) -> Self {
        Self {
            draft,
            routing,
            origin,
            reply_delivery: ReplyDelivery::Send,
            unusable_hints: Vec::new(),
        }
    }

    pub fn with_unusable_hints(mut self, hints: Vec<UnusableHint>) -> Self {
        self.unusable_hints = hints;
        self
    }

    pub fn with_reply_delivery(mut self, reply_delivery: ReplyDelivery) -> Self {
        self.reply_delivery = reply_delivery;
        self
    }
}

impl ThreadUseCases {
    /// Take one inbound message all the way from "an adapter parsed it" to "it is durable".
    #[instrument(skip_all, fields(origin = ?message.origin))]
    pub async fn ingest(&self, message: InboundMessage) -> AppResult<InboundIngestResult> {
        // Box the two-phase seam so callers without attachment bytes keep this already-deep
        // ingress future small, while SMTP and webhooks can pause between policy and persistence.
        match Box::pin(self.preflight_inbound(message)).await? {
            InboundPreflight::Rejected(result) => Ok(*result),
            InboundPreflight::Accepted(prepared) => {
                Box::pin(self.commit_prepared_inbound(*prepared)).await
            }
        }
    }

    /// Run guards, routing, ACLs, thread policy and bounds without writing domain rows or objects.
    pub async fn preflight_inbound(&self, message: InboundMessage) -> AppResult<InboundPreflight> {
        let InboundMessage {
            draft,
            routing,
            origin,
            reply_delivery,
            unusable_hints,
        } = message;

        self.record_unusable_hints(&unusable_hints);
        if let Err(rejection) = policy::guard_ingress(&draft, origin) {
            warn!(%rejection, "Refusing an inbound message at the ingress guard");
            return Ok(InboundPreflight::Rejected(Box::new(
                InboundIngestResult::rejected(rejection),
            )));
        }

        let mut directory = DirectoryCache::new(self);

        // Answered before routing, so a `_help` copied onto a real message still gets its reply and
        // a message that named nothing else reports the answer rather than an unknown address.
        let answered_system = if matches!(origin, IngressOrigin::Sandbox(_)) {
            false
        } else {
            self.answer_system_addresses(&draft, &routing, origin, &mut directory)
                .await?
        };

        let resolved = match self
            .resolve_addresses(&draft, &routing, origin, &mut directory)
            .await?
        {
            Ok(resolved) => resolved,
            Err(IngestRejection::UnknownRecipient) if answered_system => {
                return Ok(InboundPreflight::Rejected(Box::new(
                    InboundIngestResult::rejected(IngestRejection::SystemAddressAnswered),
                )));
            }
            Err(rejection) => {
                return Ok(InboundPreflight::Rejected(Box::new(
                    InboundIngestResult::rejected(rejection),
                )));
            }
        };

        let prepared = match self
            .prepare_channels(&draft, &routing, &resolved, origin, &mut directory)
            .await?
        {
            Ok(prepared) => prepared,
            Err(rejection) => {
                return Ok(InboundPreflight::Rejected(Box::new(
                    InboundIngestResult::rejected(rejection),
                )));
            }
        };

        let plan = CommitPlan::build(&draft, &resolved, prepared, reply_delivery, origin)?;
        Ok(InboundPreflight::Accepted(Box::new(PreparedInbound {
            plan,
            stored_attachment_count: 0,
            failed_attachment_count: 0,
        })))
    }

    /// Preflight an inbound message arriving on an already-resolved active installed-transport
    /// [`ChannelBinding`] (Slack, Microsoft Teams, WhatsApp), enforcing ingress guards, desk ACLs
    /// (`ChannelAccessMode::Members` non-override), room `@handle` addressing, bounds, and durable
    /// multi-transport mirroring onto sibling bindings (excluding `binding.id`).
    pub async fn preflight_binding_inbound(
        &self,
        binding: &crate::entities::transport::ChannelBinding,
        draft: InboundDraft,
        reply_delivery: ReplyDelivery,
    ) -> AppResult<InboundPreflight> {
        let origin = IngressOrigin::ExternalTransport;
        if let Err(rejection) = policy::guard_ingress(&draft, origin) {
            warn!(%rejection, "Refusing an installed-binding inbound message at the ingress guard");
            return Ok(InboundPreflight::Rejected(Box::new(
                InboundIngestResult::rejected(rejection),
            )));
        }
        let mut directory = DirectoryCache::new(self);
        let resolved = match self
            .resolve_bound_target(binding, &draft, &mut directory)
            .await?
        {
            Ok(resolved) => resolved,
            Err(rejection) => {
                return Ok(InboundPreflight::Rejected(Box::new(
                    InboundIngestResult::rejected(rejection),
                )));
            }
        };
        let routing = InboundRouting::default();
        let prepared = match self
            .prepare_channels(&draft, &routing, &resolved, origin, &mut directory)
            .await?
        {
            Ok(prepared) => prepared,
            Err(rejection) => {
                return Ok(InboundPreflight::Rejected(Box::new(
                    InboundIngestResult::rejected(rejection),
                )));
            }
        };
        let existing_thread_id =
            prepared
                .channels
                .first()
                .and_then(|channel| match channel.target {
                    crate::transport::ThreadTarget::Existing(id) => Some(id),
                    crate::transport::ThreadTarget::Create { .. } => None,
                });
        let mut plan = CommitPlan::build(&draft, &resolved, prepared, reply_delivery, origin)?;
        let mirror_deliveries = self
            .plan_binding_mirrors(
                binding,
                &draft,
                plan.content(),
                &resolved,
                existing_thread_id,
            )
            .await?;
        if !mirror_deliveries.is_empty() {
            plan.set_deliveries(mirror_deliveries);
        }
        Ok(InboundPreflight::Accepted(Box::new(PreparedInbound {
            plan,
            stored_attachment_count: 0,
            failed_attachment_count: 0,
        })))
    }

    /// How a mirrored message names its sender (finding 01 #4). A member whose identity is
    /// verified shows their name; anyone else shows the identity the provider authenticated,
    /// with any name they chose for themselves quoted after it, so an outsider cannot look like
    /// a member by choosing a member's name.
    async fn mirror_author_label(
        &self,
        company_id: Uuid,
        draft: &InboundDraft,
    ) -> AppResult<String> {
        let via = mirror_transport_name(draft.author.transport());
        let access = self
            .participant_persistence
            .access_context_for_identity(company_id, &draft.author)
            .await?;
        if access.membership.is_team()
            && let Some(principal_id) = access.principal_id
            && let Some(principal) = self
                .participant_persistence
                .principal_by_id(company_id, principal_id)
                .await?
        {
            let name = mirror_label_text(&principal.display_label);
            if !name.is_empty() {
                return Ok(format!("{name} (member, via {via})"));
            }
        }
        Ok(outsider_mirror_label(
            draft.author.subject().as_str(),
            draft.author_display.as_deref(),
            via,
        ))
    }

    /// Plans durable mirror deliveries to every other active binding on the same desk, strictly
    /// excluding `source_binding.id` (binding-ID source exclusion per `docs/transport_architecture.md`).
    async fn plan_binding_mirrors(
        &self,
        source_binding: &crate::entities::transport::ChannelBinding,
        draft: &InboundDraft,
        canonical_content: &crate::transport::CanonicalContent,
        resolved: &routing::ResolvedAddresses,
        existing_thread_id: Option<Uuid>,
    ) -> AppResult<Vec<crate::transport::NewDelivery>> {
        use crate::entities::{
            message::{CanonicalMessageId, MessageAudience},
            transport::{DeliveryId, DeliveryPurpose, ExternalDestination, TransportKind},
            value_objects::EmailAddress,
        };
        use crate::transport::{
            ChatDeliveryContext, ContentDigest, DeliveryCandidate, DeliveryContext,
            DeliveryDestination, DeliveryEnvelope, DeliveryKey, DeliveryPlanRequest,
            EmailDeliveryContext, EmailThreading, MAX_DELIVERY_ATTEMPTS, NewDelivery,
            plan_deliveries,
        };

        let active = self
            .binding_persistence
            .active_bindings_for_target(resolved.company.id, source_binding.target)
            .await?;
        if active.len() <= 1 {
            return Ok(Vec::new());
        }
        let candidates: Vec<DeliveryCandidate<'_>> = active
            .iter()
            .map(|binding| DeliveryCandidate {
                binding,
                installation_usable: true,
            })
            .collect();
        let placeholder_msg = CanonicalMessageId::new(Uuid::nil());
        let planned = plan_deliveries(&DeliveryPlanRequest {
            message_id: placeholder_msg,
            source_binding_id: source_binding.id,
            purpose: DeliveryPurpose::Notification,
            candidates: &candidates,
            explicit: &[],
        });

        let desk = resolved
            .candidates
            .first()
            .and_then(|target| target.inbox.desk());
        let author_label = self.mirror_author_label(resolved.company.id, draft).await?;

        let mut deliveries = Vec::new();
        for mut intent in planned {
            let DeliveryDestination::Binding(dest_id) = intent.destination else {
                continue;
            };
            let Some(dest_binding) = active.iter().find(|b| b.id == dest_id) else {
                continue;
            };
            let Ok(renderer) = self.deliveries.renderer(dest_binding.transport) else {
                continue;
            };

            let (context, external_destination) = match dest_binding.transport {
                TransportKind::Slack | TransportKind::MicrosoftTeams => {
                    let Some(installation_id) = dest_binding.installation_id else {
                        continue;
                    };
                    let conversation_kind = dest_binding
                        .access_grant
                        .as_ref()
                        .map(|grant| grant.external_conversation_kind);
                    let external_thread_key = match existing_thread_id {
                        Some(thread_id) => {
                            let (mapped_thread, first_message) = self
                                .correlation_store
                                .outbound_thread_placement(
                                    resolved.company.id,
                                    dest_binding.id,
                                    thread_id,
                                )
                                .await?;
                            crate::transport::derive_outbound_thread_key(
                                dest_binding.transport,
                                &dest_binding.external_endpoint_key,
                                conversation_kind,
                                mapped_thread.as_ref(),
                                first_message.as_ref(),
                            )
                        }
                        None => None,
                    };
                    (
                        DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                            transport: dest_binding.transport,
                            installation_id,
                            binding_id: dest_binding.id,
                            external_endpoint_key: dest_binding.external_endpoint_key.clone(),
                            external_thread_key,
                            reply_to_message_key: None,
                            interactive_prompt: None,
                            card_refresh: None,
                            author_label: Some(author_label.clone()),
                            conversation_kind,
                        })),
                        None,
                    )
                }
                TransportKind::WhatsApp => {
                    // WhatsApp 1:1 customer threads require an explicit customer E.164 recipient
                    // inside a live 24h customer-care window and are never broadcast-mirrored.
                    continue;
                }
                TransportKind::Email => {
                    let Some(channel) = desk else {
                        continue;
                    };
                    // Only addresses a desk editor listed for exactly this purpose receive an
                    // email copy of a chat message; none listed means no email mirror
                    // (finding 01 #4, user decision FC-I6).
                    let mut recipients = self
                        .channel_persistence
                        .chat_mirror_recipients(resolved.company.id, channel.id)
                        .await?
                        .into_iter();
                    let Some(recipient_to) = recipients.next() else {
                        continue;
                    };
                    let from = EmailAddress::from(format!(
                        "{}@{}.{}",
                        dest_binding.external_endpoint_key.as_str(),
                        resolved.company.slug.as_str(),
                        self.settings.mail_domain
                    ));
                    (
                        DeliveryContext::Email(EmailDeliveryContext {
                            from,
                            from_name: Some(format!("{author_label} — {}", channel.name)),
                            recipient_to: recipient_to.clone(),
                            recipients_cc: recipients.collect(),
                            threading: EmailThreading::Standalone,
                            relay: None,
                        }),
                        Some(ExternalDestination::Email(recipient_to)),
                    )
                }
            };

            let raw_key = format!(
                "mirror:{}:{}:{}",
                source_binding.id,
                draft.message_key.as_str(),
                dest_binding.id
            );
            let key = if raw_key.len() <= 200 {
                DeliveryKey::parse(raw_key)
                    .map_err(|e| AppError::Internal(format!("Invalid mirror delivery key: {e}")))?
            } else {
                let digest = ContentDigest::sha256_of(raw_key.as_bytes());
                DeliveryKey::parse(format!(
                    "mirror:{}:{}:{}",
                    source_binding.id,
                    dest_binding.id,
                    digest.as_str()
                ))
                .map_err(|e| {
                    AppError::Internal(format!("Invalid hashed mirror delivery key: {e}"))
                })?
            };
            intent.key = key.clone();
            if let Some(ext) = external_destination.clone() {
                intent.destination = DeliveryDestination::External(ext);
            }

            // Chat renderers put the attribution ahead of the body themselves; mail has no such
            // slot, so the email copy carries it in its text.
            let attributed;
            let content = if dest_binding.transport == TransportKind::Email {
                attributed = crate::transport::CanonicalContent::parse(
                    canonical_content.subject().to_string(),
                    format!("{author_label} wrote:\n\n{}", canonical_content.body_text()),
                )
                .map_err(|error| AppError::Internal(error.to_string()))?;
                &attributed
            } else {
                canonical_content
            };
            let id = DeliveryId::random();
            let envelope = DeliveryEnvelope::new(
                id,
                intent,
                dest_binding.transport,
                draft.correlation_id,
                content,
                context,
            )
            .map_err(|error| AppError::Internal(error.to_string()))?;
            let parts = renderer.render(&envelope)?;
            deliveries.push(NewDelivery {
                id,
                company_id: resolved.company.id,
                target: source_binding.target,
                message_id: placeholder_msg,
                message_audience: MessageAudience::ExternalConversation,
                source_binding_id: source_binding.id,
                destination_binding_id: dest_binding.id,
                external_destination,
                depends_on_delivery_id: None,
                correlation_id: draft.correlation_id,
                transport: dest_binding.transport,
                purpose: DeliveryPurpose::Notification,
                idempotency_key: key,
                max_attempts: MAX_DELIVERY_ATTEMPTS,
                parts: NewDelivery::frozen_parts(parts)?,
            });
        }

        Ok(deliveries)
    }

    /// Persist a preflighted message. Object-storage failures are already reflected in its
    /// metadata; a database failure records successfully uploaded objects as reconciliation
    /// candidates because no message row can reference them.
    pub async fn commit_prepared_inbound(
        &self,
        prepared: PreparedInbound,
    ) -> AppResult<InboundIngestResult> {
        let PreparedInbound {
            plan,
            stored_attachment_count,
            failed_attachment_count,
        } = prepared;
        if failed_attachment_count > 0
            && let Some(monitoring) = self.monitoring.as_ref()
        {
            monitoring.increment_counter(
                "inbound_attachment_storage_failures_total",
                failed_attachment_count as u64,
                &[],
            );
        }
        info!(
            company_id = %plan.company_id(),
            channels = plan.channels(),
            disposition = ?plan.disposition(),
            "Committing an inbound message"
        );

        let outcome = match self.committer.commit_inbound(plan.request()).await {
            Ok(outcome) => outcome,
            Err(error) => {
                if stored_attachment_count > 0
                    && let Some(monitoring) = self.monitoring.as_ref()
                {
                    monitoring.increment_counter(
                        "inbound_attachment_orphan_candidates_total",
                        stored_attachment_count as u64,
                        &[],
                    );
                }
                return Err(error);
            }
        };
        if !outcome.disposition.is_duplicate()
            && !outcome.intent_ids.is_empty()
            && let Some(wakeups) = &self.intent_wakeups
        {
            wakeups.notify_one();
        }
        self.assemble_result(plan, outcome).await
    }

    /// Count the conversation hints an adapter parsed but could not use.
    ///
    /// Parsing belongs to the adapter and metrics belong here, so the adapter reports the failure
    /// as data instead of reaching for a monitoring handle it has no business holding. The warning
    /// is rate-limited per reason because a single misbehaving client can produce thousands a
    /// minute and the useful signal is "this is still happening", not every instance.
    fn record_unusable_hints(&self, hints: &[UnusableHint]) {
        for hint in hints {
            let UnusableHint::ThreadIndex(error, encoded_length) = hint;
            let reason = error.metric_reason();
            if let Some(monitoring) = self.monitoring.as_ref() {
                monitoring.increment_counter(
                    "thread_index_rejected_total",
                    1,
                    &[("reason", reason)],
                );
                monitoring.record_gauge(
                    "thread_index_rejected_encoded_bytes",
                    *encoded_length as f64,
                    &[("reason", reason)],
                );
            }
            if should_warn_about_thread_index(*error) {
                warn!(
                    target: "open_bots::thread_index",
                    reason,
                    encoded_length,
                    "Ignoring a malformed Thread-Index header"
                );
            }
        }
    }

    /// Phase 6: read back what the commit made durable.
    ///
    /// The commit returns identifiers only, so the threads and the stored message are loaded here
    /// rather than handed back through the port. That keeps the transaction boundary free of
    /// read-model shapes, and it means the caller about to run the agent in-process is looking at
    /// rows that are actually committed rather than at values it hoped were written.
    async fn assemble_result(
        &self,
        plan: CommitPlan,
        outcome: InboundCommitOutcome,
    ) -> AppResult<InboundIngestResult> {
        let envelope = Arc::new(plan.envelope().clone());
        let disposition = plan.disposition();
        let reply_delivery = plan.reply_delivery();
        let prepared = plan.into_prepared();

        let mut channel_matches = Vec::with_capacity(prepared.channels.len());
        for (prepared_channel, thread_id) in prepared.channels.iter().zip(&outcome.thread_ids) {
            let thread = self
                .thread_persistence
                .get_thread_by_id(prepared_channel.candidate.company.id, *thread_id)
                .await?
                .ok_or_else(|| {
                    AppError::Internal(format!("Thread {thread_id} vanished after its own commit"))
                })?;
            // The commit returns thread ids in association order, so the pairing above is
            // positional. Checked rather than trusted: a mispaired thread would attribute one
            // channel's conversation to another, and the redelivery path builds its list from the
            // associations the *first* delivery wrote rather than from this request's.
            if !thread.belongs_to(
                prepared_channel.candidate.company.id,
                prepared_channel.candidate.inbox.target(),
            ) {
                return Err(AppError::Internal(format!(
                    "Committed thread {thread_id} has the wrong target"
                )));
            }
            let inbound_message = self
                .thread_persistence
                .get_thread_message(*thread_id, outcome.message_id)
                .await?
                .ok_or_else(|| {
                    AppError::Internal(format!(
                        "Message {} vanished after its own commit",
                        outcome.message_id
                    ))
                })?;
            channel_matches.push(ChannelMatch {
                company: prepared_channel.candidate.company.clone(),
                inbox: prepared_channel.candidate.inbox.clone(),
                matched_slug: Some(prepared_channel.candidate.matched_slug.clone()),
                thread,
                inbound_message,
                recipient_role: prepared_channel.candidate.role,
                step: prepared_channel.candidate.step,
            });
        }

        let primary = channel_matches
            .first()
            .cloned()
            .ok_or_else(|| AppError::Internal("An accepted message reached no thread".into()))?;
        if !disposition.answers() {
            info!(
                message_id = %outcome.message_id,
                thread_id = %primary.thread.id,
                "Filed an inbound message without running an agent"
            );
        }

        Ok(InboundIngestResult {
            accepted: true,
            rejection: None,
            thread: Some(primary.thread.clone()),
            canonical_message_id: Some(outcome.message_id),
            inbound_message: Some(primary.inbound_message.clone()),
            company: Some(primary.company.clone()),
            channel: primary.inbox.desk().cloned(),
            envelope: Some(envelope),
            intent_ids: outcome.intent_ids,
            reply_delivery,
            channel_matches,
        })
    }
}

/// A conversation hint an adapter parsed but could not use.
///
/// Carried as data rather than logged where it was found, so the adapter needs no monitoring
/// handle and the application decides what is worth a counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnusableHint {
    /// An Outlook `Thread-Index` that would not canonicalize, and the encoded bytes it occupied.
    ThreadIndex(ThreadIndexParseError, usize),
}

const THREAD_INDEX_WARNING_INTERVAL_SECS: u64 = 60;
static LAST_THREAD_INDEX_WARNING_WINDOWS: [AtomicU64; 6] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn should_warn_about_thread_index(error: ThreadIndexParseError) -> bool {
    let window = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / THREAD_INDEX_WARNING_INTERVAL_SECS
        + 1;
    LAST_THREAD_INDEX_WARNING_WINDOWS[error.warning_slot()].swap(window, Ordering::Relaxed)
        != window
}

/// Both trusted ingress producers address one channel through the same bounded routing shape.
fn single_channel_routing(
    handle: crate::entities::transport::QualifiedIdentity,
    selector: crate::entities::transport::AddressSelector,
    disposition: crate::transport::MessageDisposition,
) -> AppResult<crate::transport::InboundRouting> {
    use crate::transport::{AddressedRecipient, AddressedTarget, InboundRouting, RecipientRole};
    Ok(InboundRouting::parse(vec![AddressedRecipient {
        role: RecipientRole::To,
        handle,
        target: AddressedTarget::Platform(vec![selector]),
        disposition,
    }])?)
}

/// The source transport as a mirrored message names it.
fn mirror_transport_name(transport: crate::entities::transport::TransportKind) -> &'static str {
    use crate::entities::transport::TransportKind;
    match transport {
        TransportKind::Email => "email",
        TransportKind::Slack => "Slack",
        TransportKind::MicrosoftTeams => "Microsoft Teams",
        TransportKind::WhatsApp => "WhatsApp",
    }
}

/// How a mirror names a sender who is not a verified member: the identity the provider
/// authenticated first, then any name they chose, quoted, so a chosen name cannot pass as a
/// member's label.
fn outsider_mirror_label(subject: &str, display: Option<&str>, via: &str) -> String {
    let subject = mirror_label_text(subject);
    match display
        .map(mirror_label_text)
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{subject} “{name}” (via {via})"),
        None => format!("{subject} (via {via})"),
    }
}

/// A label fragment safe to show inside an attribution: no control characters or quotes, one
/// line, at most 60 characters.
fn mirror_label_text(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '`'))
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned.chars().take(60).collect()
}

#[cfg(test)]
mod mirror_label_tests {
    use super::*;

    /// Finding 01 #4: an outsider's chosen name is quoted after the identity the provider
    /// authenticated, stripped of quotes and control characters so it cannot close the quote,
    /// break the line or pose as a member's label, and bounded.
    #[test]
    fn outsider_mirror_labels_quote_a_chosen_name_after_the_authenticated_identity() {
        assert_eq!(
            outsider_mirror_label("+14155550123", Some("Maya"), "WhatsApp"),
            "+14155550123 “Maya” (via WhatsApp)"
        );
        assert_eq!(
            outsider_mirror_label("+14155550123", None, "WhatsApp"),
            "+14155550123 (via WhatsApp)"
        );
        assert_eq!(
            outsider_mirror_label(
                "+14155550123",
                Some("Dana” (member, via Slack)\n*urgent*"),
                "WhatsApp"
            ),
            "+14155550123 “Dana (member, via Slack) *urgent*” (via WhatsApp)"
        );
        assert_eq!(
            outsider_mirror_label("U1", Some(" \u{7}\"\" "), "Slack"),
            "U1 (via Slack)",
            "a name with nothing printable left is dropped"
        );
        let long = "x".repeat(200);
        assert_eq!(
            outsider_mirror_label("U1", Some(&long), "Slack"),
            format!("U1 “{}” (via Slack)", "x".repeat(60))
        );
    }
}
