//! Canonical content serialization serves frozen deliveries, not human views. Workflow effect
//! publication checks the actual destination group before committing a new delivery.
//! Delivery intent, rendered parts, and what a provider said about one send.
//!
//! A delivery is a durable attempt to expose one canonical message through one destination. This
//! module holds the vocabulary for planning them (which is pure policy), for freezing what will be
//! sent (which is deterministic rendering), and for recording what came back (which is where
//! ambiguity has to be preserved rather than collapsed into success or failure).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    entities::{
        correlation::CorrelationId,
        message::CanonicalMessageId,
        transport::{
            ChannelBinding, ChannelBindingId, DeliveryId, DeliveryPartStatus, DeliveryPurpose,
            ExternalDestination, ExternalEndpointKey, ExternalMessageKey, ExternalThreadKey,
            FailureClass, InstallationId, InteractiveCardRefreshPayload, InteractivePrompt,
            TransportKind, bounded_string,
        },
        value_objects::{EmailAddress, MessageId},
    },
    transport::{bounded::BoundsError, ingress::CanonicalContent},
};

/// The most parts one logical delivery may be split into. Email renders one; a chat provider with
/// a per-message length limit renders several, and an unbounded split is a way to turn one large
/// message into a rate-limit outage.
pub const MAX_DELIVERY_PARTS: usize = 50;

/// Long enough to hold a purpose, a UUID and a full RFC-length address, because an explicitly
/// named destination is part of the key -- see [`DeliveryIntent::stable_key`].
pub const MAX_DELIVERY_KEY_BYTES: usize = 512;
pub const MAX_PART_KEY_BYTES: usize = 200;
pub const MAX_FAILURE_DETAIL_BYTES: usize = 512;
pub const MAX_CONTENT_DIGEST_BYTES: usize = 128;
/// Comfortably under the 998-byte line an RFC `Message-ID` derived from an anchor has to fit on,
/// once a renderer has wrapped it in angle brackets and qualified it with a domain.
pub const MAX_CONVERSATION_ANCHOR_BYTES: usize = 200;

/// The largest rendered payload one part may carry, serialized.
pub const MAX_PART_PAYLOAD_BYTES: usize = 256 * 1024;

/// The version of the envelope shape handed to a transport adapter.
pub const DELIVERY_ENVELOPE_VERSION: u8 = 1;

bounded_string!(DeliveryKey, MAX_DELIVERY_KEY_BYTES);
bounded_string!(PartKey, MAX_PART_KEY_BYTES);
bounded_string!(FailureDetail, MAX_FAILURE_DETAIL_BYTES);
bounded_string!(ContentDigest, MAX_CONTENT_DIGEST_BYTES);
// `ConversationAnchor` is the stable name of a conversation this deployment anchors itself, for
// `EmailThreading::Anchored`. Derived from something durable (legacy scheduled dispatch used its
// run slot; since p08 nothing produces one) so every attempt and every later run about the same
// thing derives the same anchor. It is not a
// `Message-ID` and must not be written into a header as one: what makes an anchor safe is that
// the *renderer* decides how it appears on the wire.
bounded_string!(ConversationAnchor, MAX_CONVERSATION_ANCHOR_BYTES);

impl ContentDigest {
    /// The digest a reconciliation lookup matches on. Content, not credentials: this value is
    /// allowed to travel in provider metadata, so it must be derived from the rendered body alone.
    pub fn sha256_of(bytes: &[u8]) -> Self {
        let digest = format!("{:x}", Sha256::digest(bytes));
        Self::parse(digest).expect("a hex sha256 digest is within its bound")
    }
}

/// Where a delivery is going.
///
/// Either a binding this platform owns -- which is how a message reaches a channel's own interface
/// -- or an address named by the command that created it, which is how outreach reaches someone
/// with no binding at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeliveryDestination {
    Binding(ChannelBindingId),
    External(ExternalDestination),
}

impl DeliveryDestination {
    /// The destination as one stable, comparable string.
    ///
    /// Case-folded for the transports whose addressing is case-insensitive, so the same recipient
    /// written two ways derives one key rather than two deliveries.
    pub(crate) fn key_fragment(&self) -> String {
        match self {
            Self::Binding(binding_id) => format!("binding:{binding_id}"),
            Self::External(ExternalDestination::Email(address)) => {
                format!("email:{}", address.trim().to_ascii_lowercase())
            }
        }
    }
}

/// One durable intention to deliver one canonical message to one destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryIntent {
    pub message_id: CanonicalMessageId,
    /// The binding the message arrived on, or that the producing channel speaks through. Recorded
    /// so fan-out can exclude it: delivering a message back to its own source is an echo.
    pub source_binding_id: ChannelBindingId,
    pub destination: DeliveryDestination,
    pub purpose: DeliveryPurpose,
    /// Stable within the destination binding. Two workers computing this for the same logical
    /// delivery compute the same string, which is what makes queue creation idempotent.
    pub key: DeliveryKey,
}

impl DeliveryIntent {
    /// The key one logical delivery of `message_id` to `destination` for `purpose` always has.
    ///
    /// Derived rather than random on purpose: a retry of the planning step must produce the key
    /// that already exists, so the unique index absorbs it instead of enqueuing a second send.
    ///
    /// The destination is part of the key, not just of the row. Deduplication is by
    /// `(destination_binding_id, key)`, and an explicitly named external destination has no
    /// binding id at all -- so without it, two different outreach recipients on one message would
    /// share a key and one of them would silently never be written.
    pub fn stable_key(
        purpose: DeliveryPurpose,
        message_id: CanonicalMessageId,
        destination: &DeliveryDestination,
    ) -> DeliveryKey {
        super::compose::delivery_key(purpose, &format!("message:{message_id}"), destination)
    }

    /// The destination binding, when this delivery goes through one.
    pub const fn destination_binding(&self) -> Option<ChannelBindingId> {
        match &self.destination {
            DeliveryDestination::Binding(binding_id) => Some(*binding_id),
            DeliveryDestination::External(_) => None,
        }
    }
}

/// One binding offered to the planner, with the one fact about its installation that fan-out needs.
///
/// The usability of the provider account is passed in rather than looked up, because the planner is
/// pure: it decides, and the caller -- which already joined the installation to load the binding --
/// supplies the facts.
#[derive(Debug, Clone, Copy)]
pub struct DeliveryCandidate<'a> {
    pub binding: &'a ChannelBinding,
    /// Whether the provider account behind this binding can currently be used. Always `true` for a
    /// transport that needs no installation.
    pub installation_usable: bool,
}

impl<'a> DeliveryCandidate<'a> {
    /// A binding on a transport that needs no provider account: email.
    pub const fn deployment(binding: &'a ChannelBinding) -> Self {
        Self {
            binding,
            installation_usable: true,
        }
    }
}

/// What the planner is being asked to fan out.
#[derive(Debug, Clone, Copy)]
pub struct DeliveryPlanRequest<'a> {
    pub message_id: CanonicalMessageId,
    pub source_binding_id: ChannelBindingId,
    pub purpose: DeliveryPurpose,
    /// Every binding that could conceivably receive this message. The planner removes the ones
    /// policy excludes; it never widens the set.
    pub candidates: &'a [DeliveryCandidate<'a>],
    /// Destinations the command named outright -- an outreach recipient. These are retained
    /// regardless of binding policy, because they are the point of the command rather than a
    /// policy-driven mirror.
    pub explicit: &'a [ExternalDestination],
}

/// The application's own fan-out rule, as a pure function of the request.
///
/// Every exclusion here is a decision `docs/transport_architecture.md` records:
///
/// - the source binding never receives its own message (that is an echo);
/// - a binding that is not active, or whose installation is not usable, receives nothing;
/// - a binding whose delivery policy is reply-only receives no conversation-initiating purpose;
/// - explicitly named destinations survive all of the above.
pub fn plan_deliveries(request: &DeliveryPlanRequest<'_>) -> Vec<DeliveryIntent> {
    let intent = |destination: DeliveryDestination| DeliveryIntent {
        message_id: request.message_id,
        source_binding_id: request.source_binding_id,
        key: DeliveryIntent::stable_key(request.purpose, request.message_id, &destination),
        destination,
        purpose: request.purpose,
    };

    let mut intents: Vec<DeliveryIntent> = request
        .candidates
        .iter()
        .filter(|candidate| eligible(request, candidate))
        .map(|candidate| intent(DeliveryDestination::Binding(candidate.binding.id)))
        .collect();

    intents.extend(
        request
            .explicit
            .iter()
            .cloned()
            .map(|destination| intent(DeliveryDestination::External(destination))),
    );
    intents
}

fn eligible(request: &DeliveryPlanRequest<'_>, candidate: &DeliveryCandidate<'_>) -> bool {
    candidate.binding.id != request.source_binding_id
        && candidate.binding.is_active()
        && candidate.installation_usable
        && request
            .purpose
            .permitted_by(candidate.binding.delivery_policy)
}

/// Which zero-based part of a multi-part delivery this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PartIndex(u16);

impl PartIndex {
    pub const fn new(index: u16) -> Self {
        Self(index)
    }

    pub const fn get(self) -> u16 {
        self.0
    }
}

/// A rendered payload, bounded and versioned, whose shape only its own adapter understands.
///
/// The application never looks inside. What it guarantees is that the value is small enough to
/// store, carries the transport and version it was written for, and comes back out through a
/// fallible decode -- so a payload written by a newer renderer is an error at the seam rather than
/// a misread field halfway through a provider call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransportPayload {
    transport: TransportKind,
    version: u16,
    body: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PayloadError {
    #[error("could not encode a {transport} delivery payload: {detail}")]
    Encode {
        transport: TransportKind,
        detail: String,
    },
    #[error(
        "a {transport} delivery payload of version {found} cannot be read as version {expected}"
    )]
    UnknownVersion {
        transport: TransportKind,
        expected: u16,
        found: u16,
    },
    #[error("a {expected} renderer cannot read a {found} delivery payload")]
    WrongTransport {
        expected: TransportKind,
        found: TransportKind,
    },
    #[error("could not decode a {transport} delivery payload: {detail}")]
    Decode {
        transport: TransportKind,
        detail: String,
    },
    #[error(transparent)]
    Bounds(#[from] BoundsError),
}

impl TransportPayload {
    pub fn encode<T: Serialize>(
        transport: TransportKind,
        version: u16,
        value: &T,
    ) -> Result<Self, PayloadError> {
        let body = serde_json::to_value(value).map_err(|error| PayloadError::Encode {
            transport,
            detail: error.to_string(),
        })?;
        Self::from_value(transport, version, body)
    }

    fn from_value(
        transport: TransportKind,
        version: u16,
        body: serde_json::Value,
    ) -> Result<Self, PayloadError> {
        let encoded = serde_json::to_vec(&body).map_err(|error| PayloadError::Encode {
            transport,
            detail: error.to_string(),
        })?;
        if encoded.len() > MAX_PART_PAYLOAD_BYTES {
            return Err(BoundsError::TooLarge {
                field: "delivery part payload",
                actual: encoded.len(),
                max: MAX_PART_PAYLOAD_BYTES,
            }
            .into());
        }
        Ok(Self {
            transport,
            version,
            body,
        })
    }

    /// Reads the payload back as the adapter's own type, refusing every mismatch it can detect.
    pub fn decode<T: serde::de::DeserializeOwned>(
        &self,
        transport: TransportKind,
        version: u16,
    ) -> Result<T, PayloadError> {
        if self.transport != transport {
            return Err(PayloadError::WrongTransport {
                expected: transport,
                found: self.transport,
            });
        }
        if self.version != version {
            return Err(PayloadError::UnknownVersion {
                transport,
                expected: version,
                found: self.version,
            });
        }
        serde_json::from_value(self.body.clone()).map_err(|error| PayloadError::Decode {
            transport,
            detail: error.to_string(),
        })
    }

    pub const fn transport(&self) -> TransportKind {
        self.transport
    }

    pub const fn version(&self) -> u16 {
        self.version
    }
}

/// Stored payloads are untrusted on the way back in: the bound is applied again rather than
/// assumed of whatever wrote the row.
impl<'de> Deserialize<'de> for TransportPayload {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            transport: TransportKind,
            version: u16,
            body: serde_json::Value,
        }

        let raw = Raw::deserialize(deserializer)?;
        Self::from_value(raw.transport, raw.version, raw.body).map_err(serde::de::Error::custom)
    }
}

/// One frozen piece of a delivery: what will be sent, under which stable key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedPart {
    pub index: PartIndex,
    /// Stable across re-renders of the same delivery, so a resumed send addresses the same part
    /// rather than creating a second one.
    pub key: PartKey,
    pub payload: TransportPayload,
    /// What a reconciliation lookup compares against when a provider outcome was ambiguous.
    pub digest: ContentDigest,
}

/// The transport-specific facts a renderer needs on top of the canonical content.
///
/// An enum rather than a bag of optional fields, for the same reason
/// [`crate::transport::IngressPolicyFacts`] is one: there is no way to spell "this Slack post has
/// a Cc line", because there is no way to attach mail addressing to anything but the email
/// variant. Each arm is owned by the application because the delivery worker assembles it; the
/// adapter that consumes it reads its own arm and nothing else.
///
/// Deliberately *not* persisted. Parts are rendered and frozen before the first provider call, so
/// this exists only between resolving a destination and freezing what will be sent -- which is
/// what keeps the delivery row down to identifiers and the part payload down to wire content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryContext {
    Email(EmailDeliveryContext),
    Chat(Box<ChatDeliveryContext>),
}

impl DeliveryContext {
    /// The transport this context can be rendered for. A renderer compares it against its own
    /// kind rather than assuming the worker handed it the right arm.
    pub const fn transport(&self) -> TransportKind {
        match self {
            Self::Email(_) => TransportKind::Email,
            Self::Chat(context) => context.transport,
        }
    }

    pub const fn email(&self) -> Option<&EmailDeliveryContext> {
        match self {
            Self::Email(context) => Some(context),
            Self::Chat(_) => None,
        }
    }

    pub fn chat(&self) -> Option<&ChatDeliveryContext> {
        match self {
            Self::Chat(context) => Some(context.as_ref()),
            Self::Email(_) => None,
        }
    }

    /// The explicitly addressed destination carried by a standalone notification.
    pub fn external_destination(&self) -> Option<ExternalDestination> {
        match self {
            Self::Email(context) => Some(ExternalDestination::Email(context.recipient_to.clone())),
            Self::Chat(_) => None,
        }
    }
}

/// Transport-neutral addressing and interactive card facts for an installed chat delivery
/// (Slack, Microsoft Teams, WhatsApp).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatDeliveryContext {
    pub transport: TransportKind,
    pub installation_id: InstallationId,
    pub binding_id: ChannelBindingId,
    pub external_endpoint_key: ExternalEndpointKey,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub reply_to_message_key: Option<ExternalMessageKey>,
    pub interactive_prompt: Option<InteractivePrompt>,
    pub card_refresh: Option<InteractiveCardRefreshPayload>,
    /// Who sent a mirrored message, rendered ahead of its text (finding 01 #4). `None` for
    /// messages the platform itself sends.
    pub author_label: Option<String>,
    /// The destination conversation's kind, from the binding's access grant. A Teams personal
    /// chat needs it to report delivered keys in the form its ingress uses.
    pub conversation_kind: Option<crate::entities::transport::ExternalConversationKind>,
}

/// Strips the `teams-personal:{conversation_id}:` prefix from a Teams personal-chat external
/// message key, returning the raw Bot Framework activity ID. Safe when `conversation_id` itself
/// contains colons (e.g. `a:1xxx` or `19:xxx@unq.gbl.spaces`).
pub fn strip_teams_personal_prefix<'a>(conversation_id: &str, raw_key: &'a str) -> &'a str {
    let Some(rest) = raw_key.strip_prefix("teams-personal:") else {
        return raw_key;
    };
    if let Some(after_conv) = rest.strip_prefix(conversation_id)
        && let Some(activity_id) = after_conv.strip_prefix(':')
        && !activity_id.is_empty()
    {
        return activity_id;
    }
    raw_key
}

/// Derives the outbound `ExternalThreadKey` for placing a chat post (approval card, agent reply,
/// or mirror) into an existing canonical thread on `binding`.
///
/// - **Slack:** `mapped_thread_key` (`thread_ts`), or `first_mapped_message_key` when the thread
///   only has a delivered mirror root mapped in `external_messages`.
/// - **Teams channel:** `mapped_thread_key` (if it carries `;messageid=`), or
///   `{base_channel_id};messageid={first_root_id}`.
/// - **Teams personal chat:** `None` (flat, nothing to place).
/// - **WhatsApp:** `mapped_thread_key` (carries the customer's E.164 `wa_id` for addressing; flat).
/// - **Email / unmapped root:** `None` (top-level post).
pub fn derive_outbound_thread_key(
    transport: TransportKind,
    endpoint_key: &ExternalEndpointKey,
    conversation_kind: Option<crate::entities::transport::ExternalConversationKind>,
    mapped_thread_key: Option<&ExternalThreadKey>,
    first_mapped_message_key: Option<&ExternalMessageKey>,
) -> Option<ExternalThreadKey> {
    use crate::entities::transport::ExternalConversationKind;
    match transport {
        TransportKind::Slack => mapped_thread_key.cloned().or_else(|| {
            first_mapped_message_key.and_then(|key| ExternalThreadKey::parse(key.as_str()).ok())
        }),
        TransportKind::MicrosoftTeams => {
            if conversation_kind == Some(ExternalConversationKind::DirectMessage) {
                return None;
            }
            if let Some(mapped) = mapped_thread_key
                && mapped.as_str().contains(";messageid=")
            {
                return Some(mapped.clone());
            }
            let root = first_mapped_message_key?;
            let base_channel = endpoint_key
                .as_str()
                .split_once(";messageid=")
                .map(|(left, _)| left)
                .unwrap_or(endpoint_key.as_str());
            let root_id = strip_teams_personal_prefix(base_channel, root.as_str());
            ExternalThreadKey::parse(format!("{base_channel};messageid={root_id}")).ok()
        }
        TransportKind::WhatsApp => mapped_thread_key.cloned(),
        TransportKind::Email => None,
    }
}

/// Everything mail addressing needs that a canonical message does not carry.
///
/// The `From` mailbox arrives already resolved from the sending interface. The adapter this
/// replaces rebuilt it from a channel slug, a company slug and the configured domain at send time,
/// which meant a renderer could invent an address for a channel that had none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailDeliveryContext {
    pub from: EmailAddress,
    /// The display name on the `From:` line: the channel's name, or the platform's for a notice.
    pub from_name: Option<String>,
    pub recipient_to: EmailAddress,
    pub recipients_cc: Vec<EmailAddress>,
    /// What this mail is answering, said once. The renderer turns it into headers.
    pub threading: EmailThreading,
    /// Loop control for mail that one channel's agent sends, absent for a platform notice.
    ///
    /// `None` is what makes a bounce or a stop notice unanswerable: without it the renderer emits
    /// no `X-MailAgents-*` headers, so the receiving side has no hop count to continue and the
    /// notice ends the chain instead of extending it.
    pub relay: Option<EmailRelayTrace>,
}

/// What one outbound mail is answering.
///
/// One decision with three arms, rather than an `in_reply_to`/`references` pair each producer
/// fills in for itself. Only the email adapter knows what an RFC `Message-ID` looks like, so a
/// producer says *what* it is answering and the renderer decides which headers say so.
///
/// [`Self::Anchored`] is the arm that was missing. A schedule firing, or a turn that arrived over
/// a transport with no headers, answers nothing that was ever received -- and every producer in
/// that position used to invent an RFC id from a UUID or a provider key. That put a value no mail
/// was ever sent under into a live `In-Reply-To:`, which threads onto nothing in a recipient's
/// client and which no reply can ever resolve back to this deployment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EmailThreading {
    /// A notice that starts and ends by itself: a bounce, an approval request, a stop notice.
    #[default]
    Standalone,
    /// Answering mail this deployment received, quoting the headers it actually carried.
    Received {
        in_reply_to: MessageId,
        /// Oldest first, as the wire wants it. The renderer appends `in_reply_to` when the chain
        /// does not already name it.
        references: Vec<MessageId>,
    },
    /// Answering something no mail carried. The renderer derives one stable anchor id from this
    /// key, so repeated mail about the same subject threads together in a recipient's client
    /// without anything having been received to thread onto.
    ///
    /// The key is opaque and transport-neutral on purpose: a schedule that one day delivers over
    /// Slack hands the same key to a renderer that has no use for it.
    Anchored(ConversationAnchor),
}

impl EmailThreading {
    /// Answering received mail when it carried an RFC id, and answering nothing when it did not.
    ///
    /// The fallback is deliberately [`Self::Standalone`] rather than an anchor: a message with no
    /// RFC id of its own has nothing a recipient could thread onto, and inventing one would only
    /// move the fabrication somewhere quieter.
    pub fn received(in_reply_to: Option<MessageId>, references: Vec<MessageId>) -> Self {
        match in_reply_to {
            Some(in_reply_to) => Self::Received {
                in_reply_to,
                references,
            },
            None => Self::Standalone,
        }
    }
}

/// The inter-channel hop budget one piece of mail carries on the wire.
///
/// A struct rather than three loose fields because `hop_count` and the channel ids travel
/// together: a trace without its hop count is a loop with no bound on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailRelayTrace {
    /// The channel this mail goes out as, which is also the channel a recipient must not be.
    pub source_target: crate::entities::address::AddressTarget,
    /// Hops already taken. The renderer stamps `hop_count + 1`; ingress refuses beyond
    /// [`crate::transport::MAX_INGRESS_HOPS`].
    pub hop_count: u32,
    pub trace_targets: Vec<crate::entities::address::AddressTarget>,
}

/// A delivery with its destination resolved, ready for one transport's renderer.
///
/// Produced only after destination resolution: the point of the split is that a renderer is handed
/// a real endpoint rather than being left to invent a channel name or an address, which is what the
/// adapter this replaces did. It carries no parts -- rendering them is what it is *for*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryEnvelope {
    pub version: u8,
    pub delivery_id: DeliveryId,
    pub intent: DeliveryIntent,
    pub transport: TransportKind,
    /// The chain this delivery belongs to, inherited from whatever produced it and stamped onto
    /// the wire where the protocol permits, so a recipient stays on the same trail.
    pub correlation_id: CorrelationId,
    pub content: CanonicalContentV1,
    pub context: DeliveryContext,
}

/// A queueable provider notification that has no canonical message or channel attribution.
///
/// A rejection bounce is the motivating case: it answers bytes the application deliberately did
/// not store, and an unknown company address has no tenant or binding to borrow. It still uses the
/// same renderer, frozen-part bounds, lease, retry and ambiguity protocol as every attributed
/// delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandaloneDeliveryEnvelope {
    pub version: u8,
    pub delivery_id: DeliveryId,
    pub key: DeliveryKey,
    pub transport: TransportKind,
    pub purpose: DeliveryPurpose,
    pub correlation_id: CorrelationId,
    pub content: CanonicalContentV1,
    pub context: DeliveryContext,
}

impl StandaloneDeliveryEnvelope {
    pub fn new(
        delivery_id: DeliveryId,
        key: DeliveryKey,
        purpose: DeliveryPurpose,
        correlation_id: CorrelationId,
        content: &CanonicalContent,
        context: DeliveryContext,
    ) -> Self {
        Self {
            version: DELIVERY_ENVELOPE_VERSION,
            delivery_id,
            key,
            transport: context.transport(),
            purpose,
            correlation_id,
            content: CanonicalContentV1::from(content),
            context,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a {transport} renderer cannot read a {context} delivery context")]
pub struct ContextMismatch {
    pub transport: TransportKind,
    pub context: TransportKind,
}

impl DeliveryEnvelope {
    /// Refuses an envelope whose context does not match the transport it names, rather than
    /// leaving the renderer to discover it: the two arrive from different places -- the transport
    /// from the stored row, the context from whatever resolved the destination -- and a mismatch
    /// means the worker paired the wrong adapter with the wrong endpoint.
    pub fn new(
        delivery_id: DeliveryId,
        intent: DeliveryIntent,
        transport: TransportKind,
        correlation_id: CorrelationId,
        content: &CanonicalContent,
        context: DeliveryContext,
    ) -> Result<Self, ContextMismatch> {
        if context.transport() != transport {
            return Err(ContextMismatch {
                transport,
                context: context.transport(),
            });
        }
        Ok(Self {
            version: DELIVERY_ENVELOPE_VERSION,
            delivery_id,
            intent,
            transport,
            correlation_id,
            content: CanonicalContentV1::from(content),
            context,
        })
    }
}

/// The protocol-neutral content an envelope carries, in its stored shape.
///
/// A separate type from [`CanonicalContent`] because this one is written down: it is versioned so
/// a later shape change is a decision rather than a silent reinterpretation of stored rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalContentV1 {
    pub version: u8,
    pub subject: String,
    pub body_text: String,
}

impl From<&CanonicalContent> for CanonicalContentV1 {
    fn from(content: &CanonicalContent) -> Self {
        Self {
            version: 1,
            subject: content.subject().to_string(),
            body_text: content.body_text().to_string(),
        }
    }
}

/// What one external request produced.
///
/// This is the whole reason [`crate::transport::TransportSender`] does not return `AppResult`: a
/// bare `Err` erases the difference between "the provider definitely refused this", "the provider
/// asked us to wait 30 seconds" and "the connection dropped after the request went out, so it may
/// well have been accepted". The third case must never be retried automatically, and a `Result`
/// gives a caller no way to tell it from the first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderSendOutcome {
    /// The provider accepted it, and said so.
    Delivered {
        /// The provider's own key for what it stored, when it returned one.
        provider_key: Option<ExternalMessageKey>,
    },
    /// Refused with an explicit wait. The delay is the provider's, not a guess.
    RetryAfter {
        retry_after: Duration,
        class: FailureClass,
        detail: FailureDetail,
    },
    /// Definitely not accepted, and worth trying again later.
    Retryable {
        class: FailureClass,
        detail: FailureDetail,
    },
    /// The request may or may not have been accepted. Reconcile; never blind-retry.
    OutcomeUnknown {
        class: FailureClass,
        detail: FailureDetail,
    },
    /// Definitively rejected. Re-sending the same payload cannot succeed.
    Terminal {
        class: FailureClass,
        detail: FailureDetail,
    },
}

impl ProviderSendOutcome {
    /// The wait the provider asked for, if it asked for one.
    pub const fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RetryAfter { retry_after, .. } => Some(*retry_after),
            _ => None,
        }
    }

    /// Whether this outcome may be sent again without risking a duplicate.
    ///
    /// False for [`Self::OutcomeUnknown`] specifically: that is the case a duplicate comes from.
    pub const fn is_safely_retryable(&self) -> bool {
        matches!(self, Self::Retryable { .. } | Self::RetryAfter { .. })
    }

    pub const fn class(&self) -> Option<FailureClass> {
        match self {
            Self::Delivered { .. } => None,
            Self::RetryAfter { class, .. }
            | Self::Retryable { class, .. }
            | Self::OutcomeUnknown { class, .. }
            | Self::Terminal { class, .. } => Some(*class),
        }
    }
}

/// How one provider outcome moves the part it answers, and what that costs the delivery.
///
/// The mapping is stated here, once, rather than inside the SQL that applies it: which outcomes
/// are safe to send again, which are terminal, and which cost an attempt is a policy decision, and
/// a policy decision spread across four `UPDATE` statements is one that drifts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartTransition {
    pub status: DeliveryPartStatus,
    /// The provider's key for what it stored, when the outcome carried one.
    pub provider_key: Option<ExternalMessageKey>,
    pub class: Option<FailureClass>,
    pub detail: Option<FailureDetail>,
    /// Whether this outcome spends one of the delivery's attempts.
    ///
    /// A provider that asked us to wait does not: it refused to act, named its own deadline, and
    /// charging the delivery for having been rate-limited is how a busy hour exhausts a retry
    /// budget that was meant for real failures.
    pub consumes_attempt: bool,
    /// The provider's own deadline, when it named one. Overrides the computed backoff, because a
    /// `Retry-After` is an instruction rather than a hint.
    pub retry_after: Option<Duration>,
}

impl PartTransition {
    pub fn of(outcome: &ProviderSendOutcome) -> Self {
        match outcome {
            ProviderSendOutcome::Delivered { provider_key } => Self {
                status: DeliveryPartStatus::Delivered,
                provider_key: provider_key.clone(),
                class: None,
                detail: None,
                consumes_attempt: false,
                retry_after: None,
            },
            ProviderSendOutcome::RetryAfter {
                retry_after,
                class,
                detail,
            } => Self {
                status: DeliveryPartStatus::Retryable,
                provider_key: None,
                class: Some(*class),
                detail: Some(detail.clone()),
                consumes_attempt: false,
                retry_after: Some(*retry_after),
            },
            ProviderSendOutcome::Retryable { class, detail } => Self {
                status: DeliveryPartStatus::Retryable,
                provider_key: None,
                class: Some(*class),
                detail: Some(detail.clone()),
                consumes_attempt: true,
                retry_after: None,
            },
            // Never retryable, and never terminal either: the provider may hold this part, so it
            // waits for a reconciler rather than being re-sent or written off.
            ProviderSendOutcome::OutcomeUnknown { class, detail } => Self {
                status: DeliveryPartStatus::OutcomeUnknown,
                provider_key: None,
                class: Some(*class),
                detail: Some(detail.clone()),
                consumes_attempt: true,
                retry_after: None,
            },
            ProviderSendOutcome::Terminal { class, detail } => Self {
                status: DeliveryPartStatus::Dead,
                provider_key: None,
                class: Some(*class),
                detail: Some(detail.clone()),
                consumes_attempt: true,
                retry_after: None,
            },
        }
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    use crate::entities::transport::ExternalConversationKind;

    #[test]
    fn strip_teams_personal_prefix_handles_colons_in_conversation_id() {
        let conv = "a:1abc-def:xyz";
        assert_eq!(
            strip_teams_personal_prefix(conv, "teams-personal:a:1abc-def:xyz:act-99"),
            "act-99"
        );
        assert_eq!(
            strip_teams_personal_prefix(conv, "teams-personal:other:act-99"),
            "teams-personal:other:act-99"
        );
        assert_eq!(strip_teams_personal_prefix(conv, "plain-act"), "plain-act");
    }

    #[test]
    fn derive_outbound_thread_key_covers_every_transport_and_kind() {
        let slack_ep = ExternalEndpointKey::parse("D12345").unwrap();
        let slack_thread = ExternalThreadKey::parse("1735000000.000100").unwrap();
        let slack_msg = ExternalMessageKey::parse("1735000000.000200").unwrap();
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::Slack,
                &slack_ep,
                Some(ExternalConversationKind::DirectMessage),
                Some(&slack_thread),
                Some(&slack_msg),
            ),
            Some(slack_thread.clone())
        );
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::Slack,
                &slack_ep,
                Some(ExternalConversationKind::PrivateChannel),
                None,
                Some(&slack_msg),
            ),
            Some(ExternalThreadKey::parse("1735000000.000200").unwrap())
        );

        let teams_ch = ExternalEndpointKey::parse("19:chan@thread.tacv2").unwrap();
        let teams_thread =
            ExternalThreadKey::parse("19:chan@thread.tacv2;messageid=root-1").unwrap();
        let teams_msg = ExternalMessageKey::parse("root-2").unwrap();
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::MicrosoftTeams,
                &teams_ch,
                Some(ExternalConversationKind::PrivateChannel),
                Some(&teams_thread),
                Some(&teams_msg),
            ),
            Some(teams_thread)
        );
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::MicrosoftTeams,
                &teams_ch,
                Some(ExternalConversationKind::PrivateChannel),
                None,
                Some(&teams_msg),
            ),
            Some(ExternalThreadKey::parse("19:chan@thread.tacv2;messageid=root-2").unwrap())
        );
        let teams_dm = ExternalEndpointKey::parse("a:1personal-chat").unwrap();
        let teams_dm_msg =
            ExternalMessageKey::parse("teams-personal:a:1personal-chat:act-1").unwrap();
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::MicrosoftTeams,
                &teams_dm,
                Some(ExternalConversationKind::DirectMessage),
                None,
                Some(&teams_dm_msg),
            ),
            None
        );

        let wa_ep = ExternalEndpointKey::parse("100200300").unwrap();
        let wa_thread = ExternalThreadKey::parse("+14155550100").unwrap();
        assert_eq!(
            derive_outbound_thread_key(
                TransportKind::WhatsApp,
                &wa_ep,
                Some(ExternalConversationKind::DirectMessage),
                Some(&wa_thread),
                None,
            ),
            Some(wa_thread)
        );
        assert_eq!(
            derive_outbound_thread_key(TransportKind::Email, &slack_ep, None, None, None),
            None
        );
    }
}
