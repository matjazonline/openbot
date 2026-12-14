//! Provider-neutral `message.send` / `message.reply` (04.11-D2/D3/D4).
//!
//! One canonical message per destination; the publication transaction writes the `message`
//! marker first, then every thread, message, delivery, linkage row and (for a step that has
//! email) its effect wait, and closes the step's attempt in the same commit. Provider I/O
//! belongs to the delivery engine after commit. Handlers never see SMTP or SQL.
use crate::app_error::{AppError, AppResult};
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::ports::thread::MessageWrite;
use crate::application::transport::queue::NewDelivery;
use crate::application::transport::{BoundsError, CanonicalContent};
use crate::application::workflow::actions::*;
use crate::application::workflow::lease::{ClaimedWorkflow, WorkflowFence};
use crate::application::workflow::polling::WorkflowStepKind;
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::{MAX_MESSAGE_DESTINATIONS, ToolContract};
use crate::domain::workflow::{CompanyId, TypeName, WaitId};
use crate::entities::correlation::CorrelationId;
use crate::entities::message::CanonicalMessageId;
use crate::entities::value_objects::{ChannelSlug, CompanySlug, EmailAddress, MessageId};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

#[path = "message_planner.rs"]
mod planner;
pub use planner::{MessagePlanner, MessagePublicationIdentity};

#[path = "message_runtime.rs"]
mod runtime;
pub use runtime::*;

/// The most message markers one execution may hold: the `workflow_action_retry_safe` and
/// `workflow_action_not_applied_available` proof ceiling, so messaging never truncates them.
/// The SQL backstop `workflow_message_admission_guard` names this constant.
pub const MAX_MESSAGE_ACTIONS_PER_EXECUTION: usize = 128;

/// Names the workflow catalogue reserves for the built-in messaging step types.
pub fn is_builtin_message_tool(name: &str) -> bool {
    MessageKind::parse(name).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Send,
    Reply,
    /// A workflow-only reply whose result is an authorized human response.
    Ask,
}
impl MessageKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "message.send" => Some(Self::Send),
            "message.reply" => Some(Self::Reply),
            "message.ask" => Some(Self::Ask),
            _ => None,
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::Send => "message.send",
            Self::Reply => "message.reply",
            Self::Ask => "message.ask",
        }
    }
}

/// The trusted built-in tool snapshot for one messaging kind. Fixed schemas, write effect,
/// reconcile recovery and no connection slot: publication verifies snapshots against this,
/// never against an HTTP registration.
pub fn builtin_message_snapshot(company: CompanyId, kind: MessageKind) -> AppResult<ToolSnapshot> {
    let (input_schema, output_schema) =
        crate::application::workflow::registry::message_tool_schemas(kind.name())
            .ok_or_else(|| AppError::Internal("Unknown built-in message kind".into()))?;
    let name = TypeName::parse(kind.name()).map_err(|_| invalid_message())?;
    Ok(ToolSnapshot {
        workflow: None,
        company_id: company,
        contract: ToolContract {
            name: name.clone(),
            connection: None,
            input_schema,
            output_schema,
        },
        policy: ApprovedActionPolicy {
            capability: name,
            policy_revision: 1,
            effect: ActionEffect::Write,
            recovery: ActionRecovery::Reconcile,
        },
    })
}

/// Whether a bundle snapshot is exactly the trusted built-in for its name.
pub fn is_trusted_message_snapshot(snapshot: &ToolSnapshot) -> AppResult<bool> {
    if snapshot.kind() != crate::application::workflow::publication::ToolKind::Message {
        return Ok(false);
    }
    let Some(kind) = MessageKind::parse(snapshot.contract.name.as_str()) else {
        return Ok(false);
    };
    let trusted = builtin_message_snapshot(snapshot.company_id, kind)?;
    Ok(
        serde_json::to_value(snapshot).map_err(|_| invalid_message())?
            == serde_json::to_value(&trusted).map_err(|_| invalid_message())?,
    )
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DestinationKind {
    Channel,
    User,
    Reply,
}
impl DestinationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::User => "user",
            Self::Reply => "reply",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageDestinationInput {
    pub kind: DestinationKind,
    pub id: Uuid,
}

/// Frozen arguments, re-validated at runtime against the canonical owners' bounds.
#[derive(Debug, Clone)]
pub enum MessageArguments {
    Send {
        content: CanonicalContent,
        destinations: Vec<MessageDestinationInput>,
    },
    Reply {
        source: CanonicalMessageId,
        content: CanonicalContent,
    },
}
impl MessageArguments {
    pub fn parse(kind: MessageKind, arguments: &Value) -> AppResult<Self> {
        let content = parse_content(arguments.get("content"))?;
        match kind {
            MessageKind::Send => Ok(Self::Send {
                content,
                destinations: parse_destinations(arguments.get("destinations"))?,
            }),
            MessageKind::Reply | MessageKind::Ask => {
                let source = arguments
                    .get("source_message")
                    .and_then(Value::as_str)
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .ok_or_else(invalid_message)?;
                Ok(Self::Reply {
                    source: CanonicalMessageId::new(source),
                    content,
                })
            }
        }
    }
    pub fn content(&self) -> &CanonicalContent {
        match self {
            Self::Send { content, .. } | Self::Reply { content, .. } => content,
        }
    }
}

fn parse_content(content: Option<&Value>) -> AppResult<CanonicalContent> {
    let content = content
        .and_then(Value::as_object)
        .ok_or_else(invalid_message)?;
    let subject = match content.get("subject") {
        None => "",
        Some(value) => value.as_str().ok_or_else(invalid_message)?,
    };
    let body = content
        .get("body")
        .and_then(Value::as_str)
        .ok_or_else(invalid_message)?;
    let parsed = CanonicalContent::parse(subject, body).map_err(bounds)?;
    if parsed.body_text().trim().is_empty() {
        return Err(AppError::BadRequest(
            "A message body must contain text after sanitization".into(),
        ));
    }
    Ok(parsed)
}

fn parse_destinations(value: Option<&Value>) -> AppResult<Vec<MessageDestinationInput>> {
    let items = value
        .and_then(Value::as_array)
        .ok_or_else(invalid_message)?;
    if items.is_empty() || items.len() > MAX_MESSAGE_DESTINATIONS {
        return Err(AppError::BadRequest(format!(
            "A message names between 1 and {MAX_MESSAGE_DESTINATIONS} destinations"
        )));
    }
    let mut seen = BTreeSet::new();
    items
        .iter()
        .map(|item| {
            let kind = match item.get("kind").and_then(Value::as_str) {
                Some("user") => DestinationKind::User,
                Some("channel") => DestinationKind::Channel,
                _ => {
                    return Err(AppError::BadRequest(
                        "Message destinations are users or channels".into(),
                    ));
                }
            };
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or_else(invalid_message)?;
            if !seen.insert((kind, id)) {
                return Err(AppError::BadRequest(
                    "A destination may appear only once".into(),
                ));
            }
            Ok(MessageDestinationInput { kind, id })
        })
        .collect()
}

fn bounds(error: BoundsError) -> AppError {
    AppError::BadRequest(format!("Message content exceeds its bound: {error}"))
}
pub(crate) fn invalid_message() -> AppError {
    AppError::BadRequest("Invalid workflow message request".into())
}

/// A channel this message may be sent through or published into, as persistence read it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageSender {
    pub target: crate::entities::address::AddressTarget,
    pub slug: ChannelSlug,
    pub name: String,
}

/// Facts persistence resolved for one invocation. Not a grant: publication re-reads and
/// locks every one of them before writing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageRoutes {
    pub company_slug: CompanySlug,
    pub correlation_id: CorrelationId,
    pub targets: Vec<RouteTarget>,
    pub author: WorkflowMessageAuthor,
    /// The run's: `InAppOnly` publishes every email target in-app, with no delivery (p08 D1.7).
    pub delivery_policy: crate::application::workflow::DeliveryPolicy,
}

/// The authenticated producer, independent of the mailbox used for delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    content = "principal",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum WorkflowMessageAuthor {
    System,
    Agent(crate::entities::transport::PrincipalId),
}

impl WorkflowMessageAuthor {
    /// The writing agent's principal; `None` for a system author.
    pub fn agent(self) -> Option<crate::entities::transport::PrincipalId> {
        match self {
            Self::System => None,
            Self::Agent(principal) => Some(principal),
        }
    }

    pub(crate) fn matches_write(
        self,
        author: &crate::application::ports::thread::MessageAuthorWrite,
    ) -> bool {
        use crate::application::ports::thread::MessageAuthorWrite;
        match (self, author) {
            (Self::System, MessageAuthorWrite::Platform) => true,
            (Self::Agent(expected), MessageAuthorWrite::Principal(actual)) => expected == *actual,
            _ => false,
        }
    }

    pub fn message_author(self) -> crate::application::ports::thread::MessageAuthorWrite {
        match self {
            Self::System => crate::application::ports::thread::MessageAuthorWrite::Platform,
            Self::Agent(principal) => {
                crate::application::ports::thread::MessageAuthorWrite::Principal(principal)
            }
        }
    }

    pub const fn role(self) -> crate::entities::message::MessageRole {
        match self {
            Self::System => crate::entities::message::MessageRole::System,
            Self::Agent(_) => crate::entities::message::MessageRole::Agent,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RouteTarget {
    Channel {
        channel: Uuid,
    },
    User {
        user: Uuid,
        principal: Uuid,
        email: EmailAddress,
        sender: MessageSender,
    },
    ReplyEmail {
        source: CanonicalMessageId,
        thread: Uuid,
        sender: MessageSender,
        recipient: EmailAddress,
        in_reply_to: MessageId,
        references: Vec<MessageId>,
        /// The relay trace recorded for the source, or `None` when nothing recorded one.
        relay: Option<SourceRelay>,
    },
    /// A room's answer to the turn a person's received email opened: the room's conversation
    /// entry, also emailed to that person alone from the room's address (09R-P05-D2 D2.3).
    /// Whether they may still receive it is decided at delivery, never frozen here.
    RoomReplyEmail {
        source: CanonicalMessageId,
        thread: Uuid,
        sender: MessageSender,
        recipient: EmailAddress,
        in_reply_to: MessageId,
        references: Vec<MessageId>,
        relay: Option<SourceRelay>,
    },
    /// A desk or agent reply to an inbound message received on Slack, Microsoft Teams, or WhatsApp
    /// (FXC-P01 D3). Carries only immutable source-route facts; outbound `external_thread_key` is
    /// resolved at planning time via `ExternalCorrelationStore::outbound_thread_placement` so the
    /// frozen `route_snapshot` remains stable across publication and delivery admission.
    ReplyChat {
        source: CanonicalMessageId,
        thread: Uuid,
        target: crate::entities::address::AddressTarget,
        transport: crate::entities::transport::TransportKind,
        binding_id: crate::entities::transport::ChannelBindingId,
        installation_id: crate::entities::transport::InstallationId,
        external_endpoint_key: crate::entities::transport::ExternalEndpointKey,
        reply_to_message_key: crate::entities::transport::ExternalMessageKey,
        conversation_kind: Option<crate::entities::transport::ExternalConversationKind>,
    },
    ReplyInternal {
        source: CanonicalMessageId,
        thread: Uuid,
        target: crate::entities::address::AddressTarget,
        /// A room's thread is one conversation: an answer there is a conversation entry its
        /// members read and address, not a note beside it (plan 09 p03).
        conversation: bool,
    },
}

/// The inter-channel relay trace recorded when the source arrived (its inbound task). An email
/// reply continues it, as an agent answer does (04.11-D2 §1.3); a source with none recorded
/// starts a chain, as an answer to direct mail does.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRelay {
    pub hop_count: u32,
    pub trace_targets: Vec<crate::entities::address::AddressTarget>,
}

/// What publication must find unchanged under its locks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteCheck {
    /// The channel exists and still admits the message's writer: its agent author, or `None`
    /// for a system author (plan 11 gate r3, R3-F1).
    Channel {
        channel: Uuid,
        writer: Option<crate::entities::transport::PrincipalId>,
    },
    Member {
        user: Uuid,
        principal: Uuid,
        email: EmailAddress,
        sender: crate::entities::address::AddressTarget,
    },
    Source {
        source: CanonicalMessageId,
        thread: Uuid,
        target: crate::entities::address::AddressTarget,
    },
    ChatSource {
        source: CanonicalMessageId,
        thread: Uuid,
        target: crate::entities::address::AddressTarget,
        binding_id: crate::entities::transport::ChannelBindingId,
        transport: crate::entities::transport::TransportKind,
    },
}

#[derive(Debug, Clone)]
pub struct NewThread {
    pub id: Uuid,
    pub target: crate::entities::address::AddressTarget,
    pub subject: String,
    /// The goal the thread records: set only for a channel call's thread, from the calling run's
    /// goal (Plan08 03B.3); a `message.send` thread records none.
    pub goal_unit_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct PlannedDestination {
    pub kind: DestinationKind,
    pub destination_id: Uuid,
    pub new_thread: Option<NewThread>,
    /// The exact inbox of `thread_id`, enforced by the destination's message membership key.
    pub target: crate::entities::address::AddressTarget,
    pub thread_id: Uuid,
    pub message: MessageWrite,
    pub delivery: Option<NewDelivery>,
    pub principal_id: Option<Uuid>,
    pub recipient: Option<EmailAddress>,
    pub check: RouteCheck,
}

/// Everything one publication writes, composed without provider I/O.
#[derive(Debug, Clone)]
pub struct MessagePlan {
    pub destinations: Vec<PlannedDestination>,
}
impl MessagePlan {
    pub fn has_delivery(&self) -> bool {
        self.destinations
            .iter()
            .any(|destination| destination.delivery.is_some())
    }
    /// The receipt of an all-in-app publication; SQL recomputes and compares it exactly.
    pub fn accepted_result(&self) -> Value {
        json!({
            "status": "accepted",
            "messages": self.destinations.iter().map(|destination| json!({
                "destination": {"kind": destination.kind.as_str(), "id": destination.destination_id.to_string()},
                "message_id": destination.message.id.to_string(),
                "status": "accepted",
            })).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageOrigin {
    Step,
    ModelTool,
}
impl MessageOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::ModelTool => "model_tool",
        }
    }
}

/// The durable state of one invocation after (or instead of) publication.
pub enum MessagePublication {
    /// A receipt exists: all destinations in-app at commit, or a later derived receipt.
    Committed(ActionReceipt),
    /// The message step parked in its effect wait in the publication transaction.
    Suspended(WaitId),
    /// Deliveries are queued or in flight; no provider acceptance is claimed.
    Pending,
    /// Every destination is terminal and at least one outcome is unknown.
    Uncertain,
    ApprovalRequired,
    ApprovalParked(WaitId),
    /// `MAX_MESSAGE_ACTIONS_PER_EXECUTION` reached; nothing was written.
    ActionLimit,
    /// The send would park its job on a delivery wait, but the job has no continuation left to
    /// resume it with; nothing was written and nothing is sent.
    ContinuationLimit,
    /// A step re-entered an unresolved marker it cannot replay.
    PossibleDispatchExists,
    /// A routing or authority refusal (`NotFound`/`BadRequest`/`InvalidCredentials`) while no
    /// marker exists: the transaction rolled back and nothing was written, so the step fails
    /// Terminal `message.rejected` (04.11-D2 §5.1 row 2). With a marker the same refusal stays
    /// a retryable dispatch error.
    Rejected(AppError),
}

#[async_trait]
pub trait MessageActionPreparation: Send + Sync {
    async fn message_step_request(
        &self,
        claim: &ClaimedWorkflow,
        kind: &WorkflowStepKind,
    ) -> AppResult<ActionRequest>;
    async fn message_tool_request(
        &self,
        scope: ActionScope,
        call: &MessageToolCall,
    ) -> AppResult<ActionRequest>;
    /// Read-only resolution of destinations and the reply source. Errors are refusals.
    async fn message_routes(
        &self,
        request: &ActionRequest,
        arguments: &MessageArguments,
    ) -> AppResult<MessageRoutes>;
}

#[async_trait]
pub trait MessageDispatch: Send + Sync {
    /// Existing durable state under current authority, or None when nothing was published.
    async fn observe(
        &self,
        request: &ActionDispatchRequest,
        origin: MessageOrigin,
    ) -> AppResult<Option<MessagePublication>>;
    async fn publish(
        &self,
        request: &ActionDispatchRequest,
        origin: MessageOrigin,
        plan: &MessagePlan,
    ) -> AppResult<MessagePublication>;
}

/// A direct agent message tool call (port seam; the agent host is phase 06/08).
pub struct MessageToolCall {
    pub origin: crate::application::agent::ToolCallOrigin,
    pub kind: MessageKind,
    pub arguments: Value,
    pub call: ModelToolCallId,
}

/// What a direct tool observes. Pending never claims provider acceptance.
pub enum MessageObservation {
    Committed(ActionReceipt),
    /// The publication parked this execution on its delivery wait in the same commit.
    DeliveryParked(WaitId),
    Pending,
    Uncertain,
    ApprovalRequired,
    ApprovalParked(WaitId),
    ActionLimit,
    /// The agent job has no continuation left for a delivery wait; nothing was written.
    ContinuationLimit,
}

pub(crate) fn tool_scope(fence: WorkflowFence) -> ActionScope {
    ActionScope {
        company: fence.scope.company,
        run: fence.scope.run,
        execution: fence.scope.execution,
    }
}

#[cfg(test)]
#[path = "message_unit_tests.rs"]
mod tests;
