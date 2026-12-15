//! Interactive card callback routing and prompt-delivery persistence ports.

use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    entities::transport::{
        ChannelBindingId, ExternalMessageKey, ExternalThreadKey, InboundEventErrorClass,
        InboundEventId, InstallationId, InteractiveCallback, InteractiveDecisionBinding,
        InteractivePromptDelivery, InteractivePromptId, InteractivePromptKind, PrincipalId,
        TransportKind,
    },
    transport::{ExecutionLease, InboundEventRecord},
};

/// Ephemeral hint returned when an unlinked external provider user clicks an approval button.
pub const UNLINKED_ACTOR_APPROVAL_HINT: &str = "Link your OpenBots account to approve";
/// A linked member who is not one of this request's reviewers clicked a decision button.
pub const NOT_A_REVIEWER_NOTICE: &str =
    "You are not a reviewer of this request, so your choice was not recorded.";
/// The request was decided before this click arrived.
pub const ALREADY_DECIDED_NOTICE: &str =
    "This request was already decided, so your choice was not recorded.";
/// The request expired, was cancelled, or its card is no longer current.
pub const NO_LONGER_OPEN_NOTICE: &str =
    "This request is no longer open, so your choice was not recorded.";
/// The choice needs something the click did not carry, such as a note.
pub const INVALID_CHOICE_NOTICE: &str = "That choice could not be recorded. Requesting changes needs a note: open the request to add one.";

/// Parameters for recording one posted interactive prompt on a bound channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInteractivePromptDelivery {
    pub company_id: Uuid,
    pub prompt_id: InteractivePromptId,
    pub binding_id: ChannelBindingId,
    pub transport: TransportKind,
    pub prompt_kind: InteractivePromptKind,
    pub decision_binding: Option<InteractiveDecisionBinding>,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub external_message_key: ExternalMessageKey,
}

/// Durable outcome of processing one normalized [`InteractiveCallback`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveCallbackOutcome {
    Settled {
        decision_id: Uuid,
        choice: String,
        summary: String,
        refresh_enqueued: usize,
        wake_workflow: bool,
    },
    Replayed {
        decision_id: Uuid,
        summary: String,
        wake_workflow: bool,
    },
    AlreadySettled {
        decision_id: Uuid,
        summary: String,
        refresh_enqueued: usize,
    },
    UnlinkedActor {
        hint: &'static str,
    },
    UnauthorizedActor,
    InactiveBinding,
    PromptNotFound,
    StalePrompt,
    InvalidAction {
        detail: String,
    },
    ConnectAppAcknowledged {
        principal_id: PrincipalId,
        user_id: Uuid,
        prompt_id: InteractivePromptId,
        action_id: String,
    },
}

impl InteractiveCallbackOutcome {
    pub const fn wakes_workflow(&self) -> bool {
        match self {
            Self::Settled { wake_workflow, .. } | Self::Replayed { wake_workflow, .. } => {
                *wake_workflow
            }
            _ => false,
        }
    }

    /// What the person who clicked is told when the click changed nothing (fix-review D2.2).
    /// A settled or replayed click says so through the refreshed card instead.
    pub const fn clicker_notice(&self) -> Option<&'static str> {
        match self {
            Self::UnlinkedActor { hint } => Some(hint),
            Self::UnauthorizedActor => Some(NOT_A_REVIEWER_NOTICE),
            Self::AlreadySettled { .. } => Some(ALREADY_DECIDED_NOTICE),
            Self::StalePrompt | Self::PromptNotFound | Self::InactiveBinding => {
                Some(NO_LONGER_OPEN_NOTICE)
            }
            Self::InvalidAction { .. } => Some(INVALID_CHOICE_NOTICE),
            Self::Settled { .. } | Self::Replayed { .. } | Self::ConnectAppAcknowledged { .. } => {
                None
            }
        }
    }

    pub const fn refresh_enqueued(&self) -> usize {
        match self {
            Self::Settled {
                refresh_enqueued, ..
            }
            | Self::AlreadySettled {
                refresh_enqueued, ..
            } => *refresh_enqueued,
            _ => 0,
        }
    }
}

/// Execution classification returned to `InboundEventWorker` so `LeaseLost` and transient retries
/// stay distinct from committed terminal callback outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveCallbackExecution {
    Completed(InteractiveCallbackOutcome),
    LeaseLost,
    Retryable {
        class: InboundEventErrorClass,
        detail: String,
    },
}

/// Persistence port for recording and querying posted interactive prompts.
#[async_trait]
pub trait InteractivePromptDeliveryStore: Send + Sync {
    async fn record_prompt_delivery(
        &self,
        record: NewInteractivePromptDelivery,
    ) -> AppResult<InteractivePromptDelivery>;

    async fn list_prompt_deliveries(
        &self,
        company_id: Uuid,
        prompt_id: InteractivePromptId,
    ) -> AppResult<Vec<InteractivePromptDelivery>>;
}

/// Single-transaction callback settlement port implemented by persistence.
#[async_trait]
pub trait InteractiveCallbackStore: Send + Sync {
    async fn settle_callback(
        &self,
        callback: &InteractiveCallback,
        expected_installation_id: Option<InstallationId>,
        fence: Option<&ExecutionLease<InboundEventId>>,
    ) -> AppResult<InteractiveCallbackExecution>;
}

/// Transport-specific best-effort delivery of a notice to the person who clicked (e.g., Slack
/// `response_url` ephemeral message or WhatsApp in-window reply): why their click changed
/// nothing (`InteractiveCallbackOutcome::clicker_notice`). Never settles a decision.
#[async_trait]
pub trait InteractiveHintResponder: Send + Sync {
    async fn send_clicker_notice(
        &self,
        event: &InboundEventRecord,
        callback: &InteractiveCallback,
        notice: &'static str,
    ) -> AppResult<()>;
}

/// Transport-neutral router validating and settling normalized interactive callbacks.
#[derive(Clone)]
pub struct InteractiveCallbackRouter {
    store: Arc<dyn InteractiveCallbackStore>,
}

impl InteractiveCallbackRouter {
    pub fn new(store: Arc<dyn InteractiveCallbackStore>) -> Self {
        Self { store }
    }

    /// Processes a callback decoded from a leased `inbound_events` row under its live fence.
    pub async fn process_claimed(
        &self,
        callback: &InteractiveCallback,
        expected_installation_id: Option<InstallationId>,
        fence: &ExecutionLease<InboundEventId>,
    ) -> AppResult<InteractiveCallbackExecution> {
        callback
            .validate()
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        self.store
            .settle_callback(callback, expected_installation_id, Some(fence))
            .await
    }

    /// Processes a callback directly without an `inbound_events` lease (e.g., unit/integration tests).
    pub async fn process_direct(
        &self,
        callback: &InteractiveCallback,
    ) -> AppResult<InteractiveCallbackExecution> {
        callback
            .validate()
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        self.store
            .settle_callback(callback, callback.installation_id, None)
            .await
    }
}
