//! Room turns (plan 09 p03, gate 09R-P03-D1 D1.5-D1.7): addressed agents of a room take durable,
//! ordered turns on the shared thread. Acceptance queues them in the message's own transaction;
//! this pass admits the head of each thread whose agent slot is free, one transaction per turn
//! (claim fence, admission, slot and response owner), through the ordinary workflow admission.
//! Each pass first expires discussions past their deadline and reaps runs of cancelled turns.
//! The database settles turns from their runs and replies, so every path releases the slot.

use super::message_admission::{BindingOutcome, Classified, MessageIntentWorkerId, classify};
use super::{
    AdmissionClaim, AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey,
    RelatedAssociation, RelatedThreadId,
};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::entities::message::CanonicalMessageId;
use crate::domain::workflow::{
    BindingRevision, CompanyId, TriggerId, TriggerRef, TriggerSource, WorkflowBindingId,
};
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use uuid::Uuid;

/// Claims and attempts per turn, as for intents; lease expiry and transient failures spend them.
pub const MAX_TURN_ATTEMPTS: i16 = 5;
pub const ROOM_TURN_LEASE: Duration = Duration::from_secs(60);
/// Pending (queued or holding the slot) turns one room thread keeps; the database enforces it.
pub const MAX_PENDING_TURNS: usize = 64;
/// Agent turns one discussion may reserve across its initial and successor targets, and how long
/// it may run (D1.11); `room_enqueue_turns` enforces both and the schema bounds the count.
pub const MAX_DISCUSSION_TURNS: i16 = 16;
/// The input+output tokens all turns of one discussion share (09R-P04-D1 D1.6; the user's choice
/// over the plan's proposed 32,000). Mirrored by `room_discussion_token_allowance()`.
pub const DISCUSSION_TOKEN_ALLOWANCE: u64 = 128_000;
pub const DISCUSSION_DEADLINE: Duration = Duration::from_secs(15 * 60);
const TURN_CLAIM_PAGE: u16 = 8;
pub const REAP_PAGE: u16 = 16;

/// One claim's fence: every write after the claim names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnClaim {
    pub company: CompanyId,
    pub turn: Uuid,
    pub worker: MessageIntentWorkerId,
    pub generation: Uuid,
}

/// Why the claimed head turn may not be admitted at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnPrecondition {
    Admissible,
    /// A reply wait consumed the message (09R-C003 item 2).
    WaitAnswered,
    /// The message's intent failed; whether it answered a wait is unknown (r2 F4).
    IntentFailed,
    /// The frozen binding revision runs as someone other than the discussion's actor (D1.4).
    ActorChanged,
}

/// A claimed head turn and the frozen facts its admission uses.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedTurn {
    pub claim: TurnClaim,
    pub precondition: TurnPrecondition,
    pub intent: Uuid,
    pub message: CanonicalMessageId,
    pub room: Uuid,
    pub thread: Uuid,
    pub binding: WorkflowBindingId,
    pub revision: BindingRevision,
    /// The discussion's frozen automation actor.
    pub actor: super::binding::BindingRunAs,
    pub delivery_policy: DeliveryPolicy,
    pub correlation: CorrelationId,
    /// Including this claim.
    pub attempts: i16,
}

/// The durable room turn queue. Writes after a claim are fenced by it; `false` means the claim
/// was lost (the turn was cancelled, or its lease lapsed and was reclaimed).
#[async_trait]
pub trait RoomTurnQueue: Send + Sync {
    /// Fail turns whose last lease lapsed, then claim a fair page of ready thread heads.
    async fn claim_turns(
        &self,
        worker: MessageIntentWorkerId,
        page: u16,
    ) -> AppResult<Vec<ClaimedTurn>>;
    async fn turn_input(&self, turn: &ClaimedTurn) -> AppResult<serde_json::Value>;
    async fn admit_sandbox_turn(
        &self,
        turn: &ClaimedTurn,
        input: &serde_json::Value,
    ) -> AppResult<AdmissionResult>;

    /// Settle a claimed turn without a run: `refused` or `failed` with a bounded reason.
    async fn settle_turn(&self, claim: TurnClaim, failed: bool, reason: &str) -> AppResult<bool>;
    /// Settle a turn whose admission came back stale or unavailable with the reason that
    /// explains it now: the thread paused (`room.paused`), its binding moved
    /// (`room.stale_binding`), its actor lost the room or the unit (`room.actor_unauthorized`),
    /// or `room.unavailable`. Returns false, settling nothing, when this claim no longer holds the
    /// turn with a live lease: a lost claim is left for reclaim.
    async fn settle_explained(&self, claim: TurnClaim) -> AppResult<bool>;
    async fn defer_turn(&self, claim: TurnClaim) -> AppResult<bool>;
    /// Offer the turn again later without spending its attempt, while the company's run queue is
    /// full. The discussion's deadline ends the wait.
    async fn hold_turn(&self, claim: TurnClaim) -> AppResult<bool>;
    /// Cancel the live runs of turns that were cancelled while active (D1.7); returns how many.
    async fn cancel_turn_runs(&self, page: u16) -> AppResult<usize>;
    /// End discussions past their deadline (D1.11): `expired`, their open turns `room.deadline`,
    /// a live run cancelled with them; returns how many.
    async fn expire_discussions(&self, page: u16) -> AppResult<usize>;
}

#[async_trait]
pub trait RoomTurnAdmitter: Send + Sync {
    async fn admit(&self, request: AdmitWorkflowRequest) -> AppResult<super::AdmissionResult>;
}

#[async_trait]
impl<A: super::message_admission::WorkflowAdmitter> RoomTurnAdmitter for A {
    async fn admit(&self, request: AdmitWorkflowRequest) -> AppResult<super::AdmissionResult> {
        super::message_admission::WorkflowAdmitter::admit(self, request).await
    }
}

/// The room pass the message admission worker runs after each intent page.
#[async_trait]
pub trait RoomTurnPass: Send + Sync {
    /// Cancel orphaned runs, then admit or settle a page of thread heads; returns whether the
    /// page was full.
    async fn pass(&self, worker: MessageIntentWorkerId) -> bool;
}

pub struct RoomTurns<Q, A> {
    queue: Q,
    admitter: A,
    admitted: Option<Arc<Notify>>,
}

impl<Q: RoomTurnQueue, A: RoomTurnAdmitter> RoomTurns<Q, A> {
    pub fn new(queue: Q, admitter: A) -> Self {
        Self {
            queue,
            admitter,
            admitted: None,
        }
    }

    pub fn with_admitted(mut self, admitted: Arc<Notify>) -> Self {
        self.admitted = Some(admitted);
        self
    }

    pub fn queue(&self) -> &Q {
        &self.queue
    }

    /// Process one claimed head turn to a run, a settlement, a deferral, or a lost claim.
    pub async fn process(&self, turn: ClaimedTurn) -> AppResult<()> {
        let reason = match turn.precondition {
            TurnPrecondition::Admissible => None,
            TurnPrecondition::WaitAnswered => Some((false, "room.wait_answered")),
            TurnPrecondition::IntentFailed => Some((true, "room.intent_failed")),
            TurnPrecondition::ActorChanged => Some((false, "room.actor_changed")),
        };
        if let Some((failed, reason)) = reason {
            self.queue.settle_turn(turn.claim, failed, reason).await?;
            return Ok(());
        }
        let input = self.queue.turn_input(&turn).await?;
        let result = match turn.actor {
            super::binding::BindingRunAs::User(_) => {
                self.admitter.admit(admission_request(&turn, input)?).await
            }
            super::binding::BindingRunAs::StandIn(_) => {
                self.queue.admit_sandbox_turn(&turn, &input).await
            }
        };
        match classify(result) {
            Classified::Settled(BindingOutcome::Admitted(_)) => {
                if let Some(admitted) = &self.admitted {
                    admitted.notify_waiters();
                }
            }
            Classified::Settled(BindingOutcome::Refused("unavailable")) | Classified::Stale => {
                self.queue.settle_explained(turn.claim).await?;
            }
            Classified::Settled(BindingOutcome::Refused(reason)) => {
                self.queue.settle_turn(turn.claim, false, reason).await?;
            }
            Classified::Settled(BindingOutcome::RoleRefused(refusal)) => {
                // Admission recorded the refusal on the turn in its own transaction; this
                // settles it again only if that write lost to a concurrent claim.
                self.queue
                    .settle_turn(turn.claim, false, refusal.kind.code())
                    .await?;
            }
            Classified::Settled(BindingOutcome::Failed(reason)) => {
                self.queue.settle_turn(turn.claim, true, reason).await?;
            }
            Classified::QueueFull => {
                self.queue.hold_turn(turn.claim).await?;
            }
            Classified::Transient if turn.attempts < MAX_TURN_ATTEMPTS => {
                self.queue.defer_turn(turn.claim).await?;
            }
            Classified::Transient => {
                self.queue
                    .settle_turn(turn.claim, true, "room.admission_failed")
                    .await?;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl<Q: RoomTurnQueue, A: RoomTurnAdmitter> RoomTurnPass for RoomTurns<Q, A> {
    async fn pass(&self, worker: MessageIntentWorkerId) -> bool {
        if let Err(error) = self.queue.expire_discussions(REAP_PAGE).await {
            tracing::warn!(error = %error, "Expiring room discussions failed");
        }
        if let Err(error) = self.queue.cancel_turn_runs(REAP_PAGE).await {
            tracing::warn!(error = %error, "Cancelling the runs of cancelled room turns failed");
        }
        let turns = match self.queue.claim_turns(worker, TURN_CLAIM_PAGE).await {
            Ok(turns) => turns,
            Err(error) => {
                tracing::warn!(error = %error, "Room turn claim failed");
                return false;
            }
        };
        let full = turns.len() == usize::from(TURN_CLAIM_PAGE);
        let results = futures::future::join_all(turns.into_iter().map(|turn| async {
            let id = turn.claim.turn;
            (id, self.process(turn).await)
        }))
        .await;
        for (id, result) in results {
            if let Err(error) = result {
                tracing::warn!(turn_id = %id, error = %error,
                    "Room turn processing failed; its lease will expire");
            }
        }
        full
    }
}

fn admission_request(
    turn: &ClaimedTurn,
    input: serde_json::Value,
) -> AppResult<AdmitWorkflowRequest> {
    let company = turn.claim.company;
    Ok(AdmitWorkflowRequest {
        selection: None,
        history_session: None,
        company_id: company,
        actor: turn.actor.require_user()?,
        association: RelatedAssociation::Thread {
            target: crate::entities::address::AddressTarget::Desk(turn.room),
            thread_id: RelatedThreadId::new(turn.thread),
        },
        trigger: TriggerRef::new(
            company,
            TriggerId::new(turn.intent),
            TriggerSource::Message {
                message_id: turn.message,
            },
        )
        .map_err(|error| AppError::Internal(error.to_string()))?,
        correlation_id: turn.correlation,
        binding_id: turn.binding,
        idempotency_key: IdempotencyKey::parse(format!("r:{}", turn.claim.turn))?,
        input,
        rerun_of: None,
        delivery_policy: turn.delivery_policy,
        expected_binding_revision: Some(turn.revision),
        admission_claim: Some(AdmissionClaim::RoomTurn(turn.claim)),
    })
}
