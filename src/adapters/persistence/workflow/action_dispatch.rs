//! Trusted SQL composition: authority owners and local effects share the writer transaction.
//! Hooks may only access this database; network/provider I/O is forbidden here.
use super::persistence_bound::{Attempt, End, Evidence, WriteBound};
use super::*;
use crate::application::workflow::actions::*;
use crate::application::workflow::binding::ResourceStatus;
use crate::application::workflow::lease::{
    ClaimedWorkflow, LeaseReleaseCause, LeaseWindow, WorkflowFence,
};
use serde_json::{Value, json};
use sqlx::Acquire;
use std::sync::Mutex;
use std::time::Duration;
#[cfg(test)]
use std::{collections::HashMap, sync::OnceLock};
use tokio::time::Instant;

pub(super) struct AuthorizedAction {
    pub action: FrozenAction,
    pub current_policy: Value,
    pub approval_required: bool,
}

pub struct LockedActionAuthority {
    pub resource: ResourceStatus,
    pub policy: CurrentActionPolicy,
}

#[async_trait]
pub trait SqlActionAuthority: Send + Sync {
    /// Lock actual resource/policy owners against revocation through commit. Missing
    /// or unsupported owners must return an error, never cached directory observations.
    async fn lock_current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        authority: &ActionRunAuthority,
    ) -> AppResult<LockedActionAuthority>;
}

#[async_trait]
pub trait SqlLocalAction: Send + Sync {
    /// Registered same-database effect only. All writes must use the supplied transaction.
    /// `subject` names the invocation, for effects that derive their identities from it.
    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        action: &FrozenAction,
        subject: &ApprovalSubject,
        window: EffectWindow,
    ) -> AppResult<Value>;
}

/// The action transaction's window: when it started, when it held its account prefix (the
/// company row among it), and when its attempt ends. An effect that holds the company row
/// counts its hold from `locked` and ends it inside `until` (plan 10 p05 D1.4a, B2-R1-F2).
#[derive(Debug, Clone, Copy)]
pub struct EffectWindow {
    pub started: std::time::Instant,
    pub locked: std::time::Instant,
    pub until: std::time::Instant,
}
impl EffectWindow {
    /// A window starting now with the stock 2 s attempt, for effects a test calls directly.
    #[cfg(test)]
    pub fn now() -> Self {
        let started = std::time::Instant::now();
        Self {
            started,
            locked: started,
            until: started + std::time::Duration::from_secs(2),
        }
    }
}

/// Production resource/policy owners are supplied by04.9/10. There is no fallback grant.
pub struct UnavailableActionAuthority;
#[async_trait]
impl SqlActionAuthority for UnavailableActionAuthority {
    async fn lock_current(
        &self,
        _: &mut Transaction<'_, Postgres>,
        _: &ActionRunAuthority,
    ) -> AppResult<LockedActionAuthority> {
        Err(missing())
    }
}

pub struct PostgresActionDispatch<A, L> {
    pub(super) persistence: PostgresPersistence,
    pub(super) authority: A,
    local: L,
    pub(super) decision_notices: Option<crate::application::workflow::decisions::DecisionNotices>,
}
impl<A, L> PostgresActionDispatch<A, L> {
    pub fn new(persistence: PostgresPersistence, authority: A, local: L) -> Self {
        Self {
            persistence,
            authority,
            local,
            decision_notices: None,
        }
    }
    pub fn with_decision_notices(
        mut self,
        notices: crate::application::workflow::decisions::DecisionNotices,
    ) -> Self {
        self.decision_notices = Some(notices);
        self
    }
}

impl<A: SqlActionAuthority, L> PostgresActionDispatch<A, L> {
    pub(super) async fn authorize_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        server: Duration,
    ) -> AppResult<AuthorizedAction> {
        let prefix =
            action_authority::prelock_dispatch_on(tx, request, self.decision_notices.as_ref())
                .await?;
        self.authorize_prelocked_on(tx, request, server, prefix)
            .await
    }

    pub(super) async fn authorize_prelocked_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        server: Duration,
        prefix: action_authority::AccountPrefix,
    ) -> AppResult<AuthorizedAction> {
        let scope = request.scope();
        Box::pin(super::meta_review_authority::step_on(
            tx,
            scope.company,
            scope.run,
            scope.execution,
            &["propose"],
        ))
        .await?;
        if !lease::lock_prelocked_fence(tx, request.fence, server).await? {
            return Err(conflict());
        }
        // The existing attempt remains the sole ownership ledger.
        let attempt: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM task_attempts WHERE task_id=$1 AND attempt_number=$2 \
             AND execution_generation=$3 AND worker_id=$4 AND status='processing' FOR UPDATE",
        )
        .bind(request.fence.scope.job.0)
        .bind(request.fence.attempt.0)
        .bind(request.fence.generation.0)
        .bind(request.fence.worker.0)
        .fetch_optional(&mut **tx)
        .await?;
        if attempt.is_none()
            || lease::live_window(tx, request.fence, Instant::now())
                .await?
                .is_none()
        {
            return Err(conflict());
        }
        let authority = Box::pin(action_authority::load_with_locks_on(
            tx,
            request.scope(),
            &request.subject,
            prefix.actor,
            action_authority::RunPhase::Claimed,
            prefix.locks,
        ))
        .await
        .map_err(|error| prefix.error(error))?;
        validate_run_authority(request.scope(), &request.subject, &authority)?;
        let action = authority.action.request();
        let protected = super::meta_financial::restricted_action_on(
            tx,
            request.scope(),
            Some(request.fence.scope.job),
        )
        .await?;
        if protected
            && (action.context.integration.is_some()
                || super::mcp::mcp_target(&action.target).is_err())
        {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let current = self.authority.lock_current(tx, &authority).await?;
        validate_resource(action, &current.resource)?;
        let decision = validate_current_authority(action, &current.policy)?;
        if protected && decision == ActionAccessDecision::ApprovalRequired {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        // Lock the exact immutable intent after all authoritative owners. No caller
        // observation or stored marker can substitute for these current checks.
        let intent: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 \
             AND execution_id=$3 AND id=$4 AND argument_digest=$5 FOR UPDATE",
        )
        .bind(request.scope().company.as_uuid())
        .bind(request.scope().run.as_uuid())
        .bind(request.scope().execution.as_uuid())
        .bind(request.subject.invocation.as_uuid())
        .bind(request.subject.argument_digest.as_str())
        .fetch_optional(&mut **tx)
        .await?;
        if intent.is_none() {
            return Err(missing());
        }
        let mut policy = json!({"tool":current.policy.tool,"approval_required":current.policy.approval_required});
        let approved = if protected {
            None
        } else {
            decisions::approvals::approved(
                tx,
                request.fence.scope,
                &request.subject,
                authority.action.operation_digest().as_str(),
            )
            .await?
        };
        let google_write = decisions::approvals::google_write(&authority.action);
        if let Some(id) = approved {
            if google_write {
                decisions::approvals::verify_google_decider(tx, request, &authority.action, id)
                    .await?;
            }
            policy["approval_required"] = json!(true);
            policy["approval_decision"] = json!(id);
        }
        Ok(AuthorizedAction {
            action: authority.action,
            current_policy: policy,
            approval_required: decision == ActionAccessDecision::ApprovalRequired
                && approved.is_none(),
        })
    }

    pub(super) async fn existing(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
    ) -> AppResult<bool> {
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM workflow_action_dispatches WHERE company_id=$1 AND invocation_id=$2)",
        ).bind(request.scope().company.as_uuid()).bind(request.subject.invocation.as_uuid())
            .fetch_one(&mut **tx).await?)
    }

    pub(super) async fn insert(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        marker: Uuid,
        kind: &str,
        policy: Value,
    ) -> AppResult<()> {
        Self::insert_subject(tx, request, marker, kind, policy, None, None).await
    }

    pub(super) async fn insert_subject(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        marker: Uuid,
        kind: &str,
        policy: Value,
        subject: Option<Vec<u8>>,
        provider_key: Option<&ProviderIdempotencyKey>,
    ) -> AppResult<()> {
        sqlx::query("INSERT INTO workflow_action_dispatches (company_id,run_id,execution_id,invocation_id,argument_digest,id,job_id,attempt_number,execution_generation,worker_id,effect_kind,current_policy,replay_subject,provider_key) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)")
            .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str()).bind(marker)
            .bind(request.fence.scope.job.0).bind(request.fence.attempt.0)
            .bind(request.fence.generation.0).bind(request.fence.worker.0)
            .bind(kind).bind(policy).bind(subject).bind(provider_key.map(ProviderIdempotencyKey::as_str)).execute(&mut **tx).await?;
        Ok(())
    }
}

#[async_trait]
impl<A: SqlActionAuthority, L: SqlLocalAction> ActionDispatch for PostgresActionDispatch<A, L> {
    async fn local(&self, request: &ActionDispatchRequest) -> AppResult<LocalDispatchResult> {
        let scope = request.scope();
        if super::meta_financial::guard_run(&self.persistence, scope.company, scope.run, None, None)
            .await?
            .is_some()
        {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let bound = WriteBound::start("action.local", request.lease);
        let attempt = bound.attempt(Box::pin(async {
            let started = bound.started();
            let mut conn = bound.acquire(self.persistence.pool()).await?;
            let mut tx = bound.begin(&mut conn).await?;
            let dispatched: AppResult<End<_>> = async {
                let AuthorizedAction { action, current_policy: policy, approval_required: protected } = self.authorize_on(&mut tx, request, bound.server_timeout()).await?;
                // The account prefix, the company row among it, is held from here.
                let locked = std::time::Instant::now();
                token_budget::require_progression(&mut tx, request.fence.scope).await?;
                // A settled rejection of an `apply_blueprint` is its committed result (p05 D1.5).
                let rejection = if protected && decisions::approvals::approves_as_actor(&action) {
                    decisions::approvals::rejected_on(&mut tx, request.scope(), &request.subject, action.operation_digest().as_str()).await?
                } else {
                    None
                };
                if protected && rejection.is_none() {
                    return Ok(match decisions::approvals::park(&mut tx, request, &action, self.decision_notices.as_ref()).await? {
                        Some(wait) => End::Commit(LocalDispatchResult::ApprovalParked(wait)),
                        None => End::Rollback(LocalDispatchResult::ApprovalRequired),
                    });
                }
                if action_uncertainty::conflicted_on(&mut tx, request.scope()).await? { return Err(conflict()); }
                if Self::existing(&mut tx, request).await? {
                    let saved: Option<Value> = saved_receipt(&mut tx, request).await?;
                    return Ok(End::Rollback(match saved {
                        Some(result) => LocalDispatchResult::Committed(ActionReceipt { subject: request.subject.clone(), result: validate_action_result(&action, result)? }),
                        None => LocalDispatchResult::PossibleDispatchExists,
                    }));
                }
                let result = match rejection {
                    Some(feedback) => {
                        let marker = Uuid::new_v4();
                        Self::insert(&mut tx, request, marker, "local", policy).await?;
                        let result = validate_action_result(&action, crate::application::workflow::provisioning::blueprint::approval_rejected(&feedback))?;
                        (marker, result)
                    }
                    None => {
                        super::knowledge_release::evaluate_on(
                            &mut tx,
                            self.persistence.app_domain(),
                            &action,
                            super::knowledge_release::MessageRecipients::Current,
                        )
                        .await?;
                        let marker = Uuid::new_v4();
                        Self::insert(&mut tx, request, marker, "local", policy).await?;
                        let window = EffectWindow { started: started.into_std(), locked, until: bound.attempt_until().into_std() };
                        // Box the local adapter seam to keep debug/test stacks bounded.
                        let result = validate_action_result(&action, Box::pin(self.local.apply(&mut tx, &action, &request.subject, window)).await?)?;
                        (marker, result)
                    }
                };
                let (marker, result) = result;
                sqlx::query("INSERT INTO workflow_action_receipts (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,effect_kind,result) VALUES ($1,$2,$3,$4,$5,$6,'local',$7)")
                    .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
                    .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
                    .bind(request.subject.argument_digest.as_str()).bind(marker).bind(&result).execute(&mut *tx).await?;
                lease::live_window(&mut tx, request.fence, started).await?.ok_or_else(conflict)?;
                Ok(End::Commit(LocalDispatchResult::Committed(ActionReceipt { subject: request.subject.clone(), result })))
            }
            .await;
            bound.end(tx, dispatched).await
        })).await;
        match attempt {
            Attempt::Done(result) => Ok(result),
            Attempt::Failed(error) => Err(error),
            // The effect, its marker and its receipt share one transaction: the receipt
            // row is the whole evidence, and the effect ran at most once.
            Attempt::Ambiguous => {
                bound
                    .resolve(Box::pin(async {
                        let mut conn = bound.acquire(self.persistence.pool()).await?;
                        let mut tx = bound.begin(&mut conn).await?;
                        let saved = async {
                            lease::lock_scope(&mut tx, request.fence.scope, bound.server_timeout())
                                .await?;
                            if let Some(wait) =
                                decisions::approvals::parked(&mut tx, request).await?
                            {
                                return Ok(Some(LocalDispatchResult::ApprovalParked(wait)));
                            }
                            Ok(saved_receipt(&mut tx, request).await?.map(|result| {
                                LocalDispatchResult::Committed(ActionReceipt {
                                    subject: request.subject.clone(),
                                    result,
                                })
                            }))
                        }
                        .await;
                        let saved = bound.roll_back(tx, saved).await?;
                        // Stored only after validate_action_result, so it is already canonical.
                        Ok(saved.map_or(Evidence::NotApplied, Evidence::Applied))
                    }))
                    .await
            }
        }
    }

    async fn remote(
        &self,
        request: &ActionDispatchRequest,
        provider: &dyn RemoteAction,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> AppResult<RemoteDispatchObservation> {
        supervise_remote(self, request, provider, cancel).await
    }
}

/// Who a remote entry was reserved for: its marker and the fence it was reserved under.
#[derive(sqlx::FromRow)]
struct EntryOwner {
    dispatch_id: Uuid,
    invocation_id: Uuid,
    job_id: Uuid,
    attempt_number: i32,
    execution_generation: Uuid,
    worker_id: Uuid,
}
impl EntryOwner {
    /// Exactly the entry this call reserved, under its marker and fence.
    fn is(&self, request: &ActionDispatchRequest, marker: Option<Uuid>) -> bool {
        let fence = request.fence;
        marker == Some(self.dispatch_id)
            && self.invocation_id == request.subject.invocation.as_uuid()
            && self.job_id == fence.scope.job.0
            && self.attempt_number == fence.attempt.0
            && self.execution_generation == fence.generation.0
            && self.worker_id == fence.worker.0
    }
}

/// The reservation this call built, held while its COMMIT may be in flight. Exactly one of
/// the acknowledged COMMIT or the resolution takes it, so a call yields at most one.
type PendingReservation = Mutex<Option<RemoteReservation>>;

fn take(pending: &PendingReservation) -> Option<RemoteReservation> {
    pending.lock().ok().and_then(|mut pending| pending.take())
}

/// Adopts our reservation with the earlier of the window read before its COMMIT and the one
/// read under the resolution's locks, and only while that window is still open.
fn adopt((mut reservation, fresh): (RemoteReservation, LeaseWindow)) -> Option<RemoteReservation> {
    let window = LeaseWindow {
        expires: reservation.window.expires.min(fresh.expires),
        run_deadline: reservation.window.run_deadline.min(fresh.run_deadline),
    };
    (Instant::now() < window.expires.min(window.run_deadline)).then(|| {
        reservation.window = window;
        reservation
    })
}

impl<A: SqlActionAuthority, L: SqlLocalAction> PostgresActionDispatch<A, L> {
    /// The ambiguous COMMIT of a reservation. Under the original's own locks, our entry's
    /// absence proves the reservation aborted: a definite, retry-safe NotApplied. Its presence
    /// proves our COMMIT, so `stashed` is the same permit an acknowledged COMMIT returns,
    /// adopted while its fence still holds; enter_remote re-checks that fence before any
    /// provider. Otherwise it stays Unknown and the next owner sees PossibleDispatchExists.
    async fn resolve_reservation(
        &self,
        bound: &WriteBound,
        request: &ActionDispatchRequest,
        entry: Uuid,
        stashed: Option<RemoteReservation>,
    ) -> AppResult<RemoteReservationResult> {
        let marker = stashed.as_ref().map(|reservation| reservation.marker);
        let resolution = self.reserved_on(bound, request, entry, marker);
        match bound.resolve_retryable(Box::pin(resolution)).await? {
            None => Err(bound.not_applied()),
            Some(ReservationEvidence::Approval(wait)) => {
                Ok(RemoteReservationResult::ApprovalParked(wait))
            }
            Some(ReservationEvidence::Entry(fresh)) => match stashed.zip(fresh).and_then(adopt) {
                Some(reservation) => {
                    bound.adopted();
                    Ok(RemoteReservationResult::Reserved(Box::new(reservation)))
                }
                None => Err(bound.lapsed()),
            },
        }
    }

    /// Resolution of an ambiguous reservation, read-only: the original's run, execution and
    /// job locks and the fence predicate first, then the remote entry with the id minted
    /// before its timer, then our window. Absent ⇒ `NotApplied`; exactly ours under a fence
    /// that still holds ⇒ `Applied(Some(window))`; otherwise `Applied(None)`.
    async fn reserved_on(
        &self,
        bound: &WriteBound,
        request: &ActionDispatchRequest,
        entry: Uuid,
        marker: Option<Uuid>,
    ) -> AppResult<Evidence<ReservationEvidence>> {
        let observed = Instant::now();
        let mut conn = bound.acquire(self.persistence.pool()).await?;
        let mut tx = bound.begin(&mut conn).await?;
        let evidence = async {
            let fenced =
                lease::lock_fence(&mut tx, request.fence, bound.server_timeout()).await?;
            if let Some(wait) = decisions::approvals::parked(&mut tx, request).await? {
                return Ok(Evidence::Applied(ReservationEvidence::Approval(wait)));
            }
            let owner: Option<EntryOwner> = sqlx::query_as(
                "SELECT dispatch_id, invocation_id, job_id, attempt_number, execution_generation, worker_id \
                 FROM workflow_action_remote_entries WHERE company_id=$1 AND id=$2",
            )
            .bind(request.scope().company.as_uuid())
            .bind(entry)
            .fetch_optional(&mut *tx)
            .await?;
            Ok(match owner {
                None => Evidence::NotApplied,
                Some(owner) if fenced && owner.is(request, marker) => {
                    Evidence::Applied(ReservationEvidence::Entry(lease::live_window(&mut tx, request.fence, observed).await?))
                }
                Some(_) => Evidence::Applied(ReservationEvidence::Entry(None)),
            })
        }
        .await;
        bound.roll_back(tx, evidence).await
    }
}

/// How a reservation attempt ended its transaction, before the result is built from it.
enum ReservationEvidence {
    Approval(crate::domain::workflow::WaitId),
    Entry(Option<LeaseWindow>),
}

#[derive(Clone, Copy)]
enum ReserveMode {
    Prepare,
    Dispatch,
}

#[derive(Clone, Copy)]
struct ReservationAttempt<'a> {
    request: &'a ActionDispatchRequest,
    contract: Option<&'a ProviderReplayContract>,
    bound: &'a WriteBound,
    entry: Uuid,
    pending: &'a PendingReservation,
    mode: ReserveMode,
}
struct ReadyReservation {
    action: FrozenAction,
    policy: Value,
    window: LeaseWindow,
    provider: ProviderInvocation,
}

enum Reserving {
    Prepared(Box<FrozenAction>, LeaseWindow),
    Approval(crate::domain::workflow::WaitId),
    /// A receipt already exists: rolled back, then checked against the window read before.
    Receipt(ActionReceipt, LeaseWindow),
    /// Rolled back with nothing written.
    Refused(RemoteReservationResult),
    /// COMMIT sent: the reservation waits in `pending`.
    Reserved,
}

impl<A: SqlActionAuthority, L: SqlLocalAction> PostgresActionDispatch<A, L> {
    /// Current native authorization and replay eligibility without a remote effect marker.
    pub(crate) async fn preflight_remote(
        &self,
        request: &ActionDispatchRequest,
        contract: Option<&ProviderReplayContract>,
    ) -> AppResult<RemoteReservationResult> {
        Box::pin(self.reserve_for(request, contract, ReserveMode::Prepare)).await
    }

    async fn reserve_for(
        &self,
        request: &ActionDispatchRequest,
        contract: Option<&ProviderReplayContract>,
        mode: ReserveMode,
    ) -> AppResult<RemoteReservationResult> {
        super::meta_financial::guard_io(
            &self.persistence,
            request.fence,
            crate::application::workflow::lease::ProtectedAuthorityBoundary::ActionEntry,
        )
        .await?;
        // Minted before the timer: the only COMMIT this operation sends inserts the remote
        // entry with exactly this id, which is what an ambiguous outcome is resolved by.
        let entry = Uuid::new_v4();
        let pending = PendingReservation::default();
        let bound = WriteBound::start(
            match mode {
                ReserveMode::Dispatch => "action.reserve_remote",
                ReserveMode::Prepare => "action.preflight_remote",
            },
            request.lease,
        );
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                // Box the SQL phase so approval composition does not enlarge the supervisor frame.
                let reserving = Box::pin(self.reserve_action(
                    &mut tx,
                    &ReservationAttempt {
                        request,
                        contract,
                        bound: &bound,
                        entry,
                        pending: &pending,
                        mode,
                    },
                ))
                .await;
                match bound.end(tx, reserving).await? {
                    Reserving::Prepared(action, window) => {
                        if Instant::now() >= window.expires.min(window.run_deadline) {
                            return Err(conflict());
                        }
                        Ok(RemoteReservationResult::Prepared(action))
                    }
                    Reserving::Receipt(receipt, window) => {
                        if Instant::now() >= window.expires.min(window.run_deadline) {
                            return Err(conflict());
                        }
                        Ok(RemoteReservationResult::Committed(receipt))
                    }
                    Reserving::Refused(result) => Ok(result),
                    Reserving::Approval(wait) => Ok(RemoteReservationResult::ApprovalParked(wait)),
                    // Unreachable when empty: only the resolution also takes it, and it runs
                    // only when this COMMIT's outcome is ambiguous.
                    Reserving::Reserved => {
                        let reservation = take(&pending).ok_or_else(|| bound.unresolved())?;
                        Ok(RemoteReservationResult::Reserved(Box::new(reservation)))
                    }
                }
            }))
            .await;
        match attempt {
            Attempt::Done(result) => Ok(result),
            Attempt::Failed(error) => Err(error),
            // Boxed: the resolution's state stays off this frame (the dispatch chain runs at
            // stock 2 MiB in stack-budget.sh).
            Attempt::Ambiguous => {
                Box::pin(self.resolve_reservation(&bound, request, entry, take(&pending))).await
            }
        }
    }

    async fn reserve_action(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        attempt: &ReservationAttempt<'_>,
    ) -> AppResult<End<Reserving>> {
        let ReservationAttempt {
            request,
            contract,
            bound,
            ..
        } = *attempt;
        let AuthorizedAction {
            action,
            current_policy: mut policy,
            approval_required: protected,
        } = self
            .authorize_on(tx, request, bound.server_timeout())
            .await?;
        token_budget::require_progression(tx, request.fence.scope).await?;
        if protected {
            return Ok(
                match decisions::approvals::park(
                    tx,
                    request,
                    &action,
                    self.decision_notices.as_ref(),
                )
                .await?
                {
                    Some(wait) => End::Commit(Reserving::Approval(wait)),
                    None => End::Rollback(Reserving::Refused(
                        RemoteReservationResult::ApprovalRequired,
                    )),
                },
            );
        }
        if action_uncertainty::conflicted_on(tx, request.scope()).await? {
            return Err(conflict());
        }
        if let Some(receipt) = self.receipt_on(tx, request, &action).await? {
            let window = lease::live_window(tx, request.fence, bound.started())
                .await?
                .ok_or_else(conflict)?;
            // This branch wrote nothing: ROLLBACK, so a stall cannot leave it
            // ambiguous (and fail closed for no reason).
            return Ok(End::Rollback(Reserving::Receipt(receipt, window)));
        }
        if decisions::approvals::consumed(tx, request).await? {
            return Ok(End::Rollback(Reserving::Refused(
                RemoteReservationResult::ApprovalRequired,
            )));
        }
        let window = lease::live_window(tx, request.fence, bound.started())
            .await?
            .ok_or_else(conflict)?;
        if !self.release_permits(tx, request, &action).await? {
            return Ok(End::Rollback(Reserving::Refused(
                RemoteReservationResult::PossibleDispatchExists,
            )));
        }
        let provider = self.provider_on(tx, request, &action, contract).await?;
        policy["provider_replay"] = provider.proof()?;
        self.write_reservation(
            tx,
            attempt,
            ReadyReservation {
                action,
                policy,
                window,
                provider,
            },
        )
        .await
    }

    async fn release_permits(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        action: &FrozenAction,
    ) -> AppResult<bool> {
        match super::knowledge_release::evaluate_on(
            tx,
            self.persistence.app_domain(),
            action,
            super::knowledge_release::MessageRecipients::Current,
        )
        .await
        {
            Ok(_) => Ok(true),
            Err(error) => {
                if matches!(
                    error,
                    AppError::KnowledgeRelease { .. } | AppError::RequestAboveLevel { .. }
                ) && Self::existing(tx, request).await?
                {
                    return Ok(false);
                }
                Err(error)
            }
        }
    }

    async fn write_reservation(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        attempt: &ReservationAttempt<'_>,
        ready: ReadyReservation,
    ) -> AppResult<End<Reserving>> {
        if matches!(attempt.mode, ReserveMode::Prepare) {
            if matches!(
                self.marker_state_on(tx, attempt.request, &ready.action, &ready.provider)
                    .await?,
                super::action_receipts::RemoteMarkerState::Refused
            ) {
                return Ok(End::Rollback(Reserving::Refused(
                    RemoteReservationResult::PossibleDispatchExists,
                )));
            }
            return Ok(End::Rollback(Reserving::Prepared(
                Box::new(ready.action),
                ready.window,
            )));
        }
        if !super::meta_publication_entry::candidate(&ready.action) {
            return Box::pin(self.write_entry(tx, attempt, ready)).await;
        }
        // A denied publication must leave neither a marker nor a possible entry.
        // The protected caller may still retire its validated outer claim.
        let mut reservation = tx.begin().await?;
        let result = Box::pin(self.write_entry(&mut reservation, attempt, ready)).await;
        match result {
            Ok(End::Commit(value)) => {
                reservation.commit().await?;
                Ok(End::Commit(value))
            }
            other => {
                reservation.rollback().await?;
                other
            }
        }
    }

    async fn write_entry(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        attempt: &ReservationAttempt<'_>,
        ready: ReadyReservation,
    ) -> AppResult<End<Reserving>> {
        let ReservationAttempt {
            request,
            entry,
            pending,
            ..
        } = *attempt;
        let ReadyReservation {
            action,
            policy,
            window,
            provider,
        } = ready;
        let Some(marker) = self
            .marker_on(tx, request, &action, policy, &provider)
            .await?
        else {
            return Ok(End::Rollback(Reserving::Refused(
                RemoteReservationResult::PossibleDispatchExists,
            )));
        };
        if !Self::reserve_entry_on(tx, request, marker, entry).await? {
            return Ok(End::Rollback(Reserving::Refused(
                RemoteReservationResult::PossibleDispatchExists,
            )));
        }
        use super::meta_publication_entry::PublicationClaim;
        let publication = Box::pin(super::meta_publication_entry::claim_on(
            tx,
            &action,
            &request.subject,
            marker,
            entry,
            provider.provider_key(),
        ))
        .await?;
        let publication = match publication {
            PublicationClaim::Ungoverned => None,
            PublicationClaim::Claimed(publication) => Some(publication),
            PublicationClaim::Unavailable => {
                return Ok(End::Rollback(Reserving::Refused(
                    RemoteReservationResult::PublicationUnavailable,
                )));
            }
        };
        let provider = provider.with_publication(publication);
        // Held before COMMIT is sent, so an ambiguous acknowledgement can still hand
        // back this same reservation once the resolution proves it committed.
        *pending.lock().map_err(|_| conflict())? = Some(RemoteReservation {
            marker,
            entry,
            action,
            request: request.clone(),
            window,
            provider,
        });
        Ok(End::Commit(Reserving::Reserved))
    }
}

pub(crate) enum PendingMcpCommit {
    Deferred,
    PublicationUnavailable,
    Reserved {
        claim: Box<ClaimedWorkflow>,
        reservation: Box<RemoteReservation>,
    },
}

enum PendingMcpEvidence {
    Entry(Box<(ClaimedWorkflow, ActionDispatchRequest)>),
    PublicationUnavailable(WorkflowFence),
}

enum PendingMcpAttempt {
    Complete(PendingMcpCommit),
    PublicationNotApplied,
    PublicationUnknown(WorkflowFence),
}

#[cfg(test)]
type HandoffSignal = (
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);
#[cfg(test)]
static PENDING_MCP_HANDOFF: OnceLock<Mutex<HashMap<Uuid, HandoffSignal>>> = OnceLock::new();

#[cfg(test)]
pub(super) fn pending_mcp_handoff_gate(
    job: Uuid,
) -> (
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (reached, observed) = tokio::sync::oneshot::channel();
    let (resume, continued) = tokio::sync::oneshot::channel();
    PENDING_MCP_HANDOFF
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .insert(job, (reached, continued));
    (observed, resume)
}

#[cfg(test)]
async fn pause_after_first_pending_mcp_commit(job: Uuid) {
    let handoff = PENDING_MCP_HANDOFF
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap()
        .remove(&job);
    if let Some((reached, continued)) = handoff {
        let _ = reached.send(());
        let _ = continued.await;
    }
}

pub(super) fn publication_unavailable_failure()
-> crate::application::workflow::lease::WorkflowFailure {
    action_step_failure(ActionFamily::Mcp, ActionStepOutcome::PublicationUnavailable)
}

impl<A: SqlActionAuthority, L: SqlLocalAction> PostgresActionDispatch<A, L> {
    async fn arm_pending_publication(
        &self,
        start: &super::meta_financial_start::McpStart,
        worker: crate::application::workflow::lease::WorkflowWorkerId,
        policy: crate::application::workflow::lease::LeasePolicy,
        data: (
            &super::meta_financial_start::DataSessionOwner,
            &crate::application::workflow::mcp::PendingMcpSession,
        ),
    ) -> AppResult<bool> {
        let bound = WriteBound::start("action.protected_publication.arm", policy);
        match bound
            .attempt(Box::pin(async {
                let mut connection = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut connection).await?;
                start.lock_on(&mut tx).await?;
                let prefix =
                    super::action_authority::prelock_live_on(&mut tx, start.action.scope(), None)
                        .await?;
                if prefix.actor.is_none()
                    || super::lease::lock_scope(&mut tx, start.scope, bound.server_timeout())
                        .await?
                        .is_none()
                    || !start.verify_on(&mut tx, data).await?
                    || !start
                        .authority
                        .checked()
                        .permits_on(&mut tx, start.scope)
                        .await?
                {
                    return bound.roll_back(tx, Ok(false)).await;
                }
                let armed = super::publication_restart::arm_on(
                    &mut tx,
                    start.scope,
                    start.generation(),
                    worker,
                )
                .await?;
                bound.end(tx, Ok(End::Commit(armed))).await
            }))
            .await
        {
            Attempt::Done(armed) => Ok(armed),
            Attempt::Failed(error) => Err(error),
            Attempt::Ambiguous => Err(bound.unresolved()),
        }
    }

    /// Keep the paid pending session through one exact post-COMMIT resolution and,
    /// only after proven rollback, one new full current-authority transaction.
    pub(crate) async fn commit_pending_mcp(
        &self,
        start: &super::meta_financial_start::McpStart,
        worker: crate::application::workflow::lease::WorkflowWorkerId,
        policy: crate::application::workflow::lease::LeasePolicy,
        data: (
            &super::meta_financial_start::DataSessionOwner,
            &crate::application::workflow::mcp::PendingMcpSession,
        ),
    ) -> AppResult<PendingMcpCommit> {
        if start.publication_grant(worker, policy).is_some()
            && !Box::pin(self.arm_pending_publication(start, worker, policy, data)).await?
        {
            return Ok(PendingMcpCommit::Deferred);
        }
        let first = Box::pin(self.commit_pending_mcp_once(start, worker, policy, data)).await?;
        #[cfg(test)]
        if matches!(
            &first,
            PendingMcpAttempt::PublicationNotApplied
                | PendingMcpAttempt::PublicationUnknown(_)
                | PendingMcpAttempt::Complete(PendingMcpCommit::PublicationUnavailable)
        ) {
            pause_after_first_pending_mcp_commit(start.scope.job.0).await;
        }
        match first {
            PendingMcpAttempt::Complete(result) => return Ok(result),
            PendingMcpAttempt::PublicationNotApplied => {}
            PendingMcpAttempt::PublicationUnknown(fence) => {
                // The first bound has dropped. A blocked COMMIT can now finish and
                // this separate read gets its own finite deadline and scope lock.
                let read = WriteBound::read_only("action.protected_pending_mcp.recheck", policy);
                let settled =
                    Box::pin(self.resolve_publication_unavailable(&read, start, fence)).await;
                drop(read);
                if let Some(result) = settled? {
                    return Ok(result);
                }
            }
        }
        // A fresh transaction repeats the current publication decision, not a
        // stale terminal-only write. The original native checks remain charged.
        match Box::pin(self.commit_pending_mcp_once(start, worker, policy, data)).await? {
            PendingMcpAttempt::Complete(result) => Ok(result),
            PendingMcpAttempt::PublicationNotApplied => Ok(PendingMcpCommit::Deferred),
            PendingMcpAttempt::PublicationUnknown(_) => Err(AppError::Conflict(
                "Workflow action.protected_pending_mcp commit outcome unknown".into(),
            )),
        }
    }

    /// One processing claim and its possible entry share one bounded local transaction.
    async fn commit_pending_mcp_once(
        &self,
        start: &super::meta_financial_start::McpStart,
        worker: crate::application::workflow::lease::WorkflowWorkerId,
        policy: crate::application::workflow::lease::LeasePolicy,
        data: (
            &super::meta_financial_start::DataSessionOwner,
            &crate::application::workflow::mcp::PendingMcpSession,
        ),
    ) -> AppResult<PendingMcpAttempt> {
        use super::{lease::ClaimIdentity, lease_claim::ClaimSource};
        use crate::application::workflow::lease::WorkflowGeneration;

        let bound = WriteBound::start("action.protected_pending_mcp", policy);
        let entry = Uuid::new_v4();
        let pending = PendingReservation::default();
        let commit_evidence: Mutex<Option<PendingMcpEvidence>> = Mutex::new(None);
        let attempted = bound
            .attempt(Box::pin(async {
                let mut connection = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut connection).await?;
                start.lock_on(&mut tx).await?;
                let prefix =
                    super::action_authority::prelock_live_on(&mut tx, start.action.scope(), None)
                        .await?;
                if prefix.actor.is_none() {
                    return bound
                        .end(tx, Ok(End::Rollback(PendingMcpCommit::Deferred)))
                        .await;
                }
                if super::lease::lock_scope(&mut tx, start.scope, bound.server_timeout())
                    .await?
                    .is_none()
                    || !start.verify_on(&mut tx, data).await?
                {
                    return bound
                        .end(tx, Ok(End::Rollback(PendingMcpCommit::Deferred)))
                        .await;
                }
                if let Some(grant) = start.publication_grant(worker, policy)
                    && !super::publication_restart::armed_on(
                        &mut tx,
                        start.scope,
                        start.generation(),
                        grant,
                    )
                    .await?
                {
                    return bound.roll_back(tx, Ok(PendingMcpCommit::Deferred)).await;
                }
                let identity = ClaimIdentity {
                    scope: start.scope,
                    worker,
                    generation: WorkflowGeneration(start.generation()),
                };
                let Some(claim) = Box::pin(super::lease_claim::claim_on(
                    &mut tx,
                    identity,
                    &bound,
                    policy,
                    &start.authority.checked(),
                    ClaimSource::ProtectedStart(start.authority.financial()),
                ))
                .await?
                else {
                    return bound
                        .end(tx, Ok(End::Commit(PendingMcpCommit::Deferred)))
                        .await;
                };
                if claim.activation != start.activation
                    || claim.fence.attempt.0 != start.witness.ordinal
                {
                    return bound
                        .end(tx, Ok(End::Rollback(PendingMcpCommit::Deferred)))
                        .await;
                }
                let intent = super::actions::prepare_pending_mcp_on(
                    &mut tx,
                    self.persistence.app_domain(),
                    &start.action,
                )
                .await?;
                let request = ActionDispatchRequest {
                    subject: intent.approval_subject(),
                    fence: claim.fence,
                    lease: policy,
                };
                let decision = Box::pin(self.reserve_action(
                    &mut tx,
                    &ReservationAttempt {
                        request: &request,
                        contract: None,
                        bound: &bound,
                        entry,
                        pending: &pending,
                        mode: ReserveMode::Dispatch,
                    },
                ))
                .await?;
                let result = match decision {
                    End::Commit(Reserving::Reserved) => {
                        let mut observed = commit_evidence.lock().map_err(|_| conflict())?;
                        *observed = Some(PendingMcpEvidence::Entry(Box::new((claim, request))));
                        End::Commit(())
                    }
                    End::Rollback(Reserving::Refused(
                        RemoteReservationResult::PublicationUnavailable,
                    )) => {
                        let fence = claim.fence;
                        let safe: Option<bool> =
                            sqlx::query_scalar("SELECT workflow_action_retry_safe($1,$2)")
                                .bind(fence.scope.company.as_uuid())
                                .bind(fence.scope.execution.as_uuid())
                                .fetch_one(&mut *tx)
                                .await?;
                        if safe == Some(false)
                            || super::lease::live_window(&mut tx, fence, Instant::now())
                                .await?
                                .is_none()
                        {
                            return bound
                                .end(tx, Ok(End::Rollback(PendingMcpCommit::Deferred)))
                                .await;
                        }
                        Box::pin(super::lease::retire(
                            &mut tx,
                            fence,
                            policy,
                            super::lease::Retirement::Interrupted(LeaseReleaseCause::Classified(
                                publication_unavailable_failure(),
                            )),
                        ))
                        .await?;
                        *commit_evidence.lock().map_err(|_| conflict())? =
                            Some(PendingMcpEvidence::PublicationUnavailable(fence));
                        return bound
                            .end(
                                tx,
                                Ok(End::Commit(PendingMcpCommit::PublicationUnavailable)),
                            )
                            .await;
                    }
                    _ => {
                        return bound
                            .end(tx, Ok(End::Rollback(PendingMcpCommit::Deferred)))
                            .await;
                    }
                };
                bound.end(tx, Ok(result)).await?;
                let Some(PendingMcpEvidence::Entry(accepted)) =
                    commit_evidence.lock().map_err(|_| conflict())?.take()
                else {
                    return Err(bound.unresolved());
                };
                let (claim, _) = *accepted;
                let reservation = take(&pending).ok_or_else(|| bound.unresolved())?;
                Ok(PendingMcpCommit::Reserved {
                    claim: Box::new(claim),
                    reservation: Box::new(reservation),
                })
            }))
            .await;
        match attempted {
            Attempt::Done(result) => Ok(PendingMcpAttempt::Complete(result)),
            Attempt::Failed(AppError::DatabaseTimeout(_) | AppError::Forbidden(_)) => {
                Ok(PendingMcpAttempt::Complete(PendingMcpCommit::Deferred))
            }
            Attempt::Failed(error) => Err(error),
            Attempt::Ambiguous => {
                let evidence = commit_evidence.lock().map_err(|_| conflict())?.take();
                let (mut claim, request) = match evidence {
                    Some(PendingMcpEvidence::Entry(accepted)) => *accepted,
                    Some(PendingMcpEvidence::PublicationUnavailable(fence)) => {
                        return Ok(
                            match Box::pin(
                                self.resolve_publication_unavailable(&bound, start, fence),
                            )
                            .await
                            {
                                Ok(Some(result)) => PendingMcpAttempt::Complete(result),
                                Ok(None) => PendingMcpAttempt::PublicationNotApplied,
                                Err(_) => PendingMcpAttempt::PublicationUnknown(fence),
                            },
                        );
                    }
                    None => return Err(bound.unresolved()),
                };
                match Box::pin(self.resolve_reservation(&bound, &request, entry, take(&pending)))
                    .await
                {
                    Ok(RemoteReservationResult::Reserved(reservation)) => {
                        claim.window = reservation.window;
                        Ok(PendingMcpAttempt::Complete(PendingMcpCommit::Reserved {
                            claim: Box::new(claim),
                            reservation,
                        }))
                    }
                    // The resolver emits this only with exact evidence of absence.
                    Err(AppError::DatabaseTimeout(_)) => {
                        Ok(PendingMcpAttempt::Complete(PendingMcpCommit::Deferred))
                    }
                    Err(error) => Err(error),
                    Ok(_) => Err(bound.unresolved()),
                }
            }
        }
    }
    async fn resolve_publication_unavailable(
        &self,
        bound: &WriteBound,
        start: &super::meta_financial_start::McpStart,
        fence: WorkflowFence,
    ) -> AppResult<Option<PendingMcpCommit>> {
        let settled = bound.resolve_retryable(Box::pin(async {
            let mut connection = bound.acquire(self.persistence.pool()).await?;
            let mut tx = bound.begin(&mut connection).await?;
            let evidence = async {
                // The company lock also serializes a finish whose run is already terminal.
                let active = super::lease::lock_scope(&mut tx, fence.scope, bound.server_timeout())
                    .await?
                    .is_some();
                let failure = publication_unavailable_failure();
                let settled: Option<bool> = sqlx::query_scalar(
                    "SELECT COALESCE(a.status='failed' AND a.finished_at IS NOT NULL
                                 AND a.workflow_failure_class='terminal' AND a.workflow_failure_code=$7
                                 AND NOT EXISTS(SELECT FROM workflow_action_dispatches d
                                   WHERE (d.company_id,d.run_id,d.execution_id,d.job_id,d.attempt_number,d.execution_generation,d.worker_id)
                                           =($1,$2,$3,$4,$5,$6,$8)), false)
                       FROM task_attempts a
                       JOIN background_tasks j ON j.id=a.task_id
                       JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
                      WHERE (e.company_id,e.run_id,e.id,a.task_id,a.attempt_number,a.execution_generation,a.worker_id)
                            =($1,$2,$3,$4,$5,$6,$8)",
                )
                .bind(fence.scope.company.as_uuid()).bind(fence.scope.run.as_uuid())
                .bind(fence.scope.execution.as_uuid()).bind(fence.scope.job.0)
                .bind(fence.attempt.0).bind(fence.generation.0)
                .bind(failure.failure.code().as_str()).bind(fence.worker.0)
                .fetch_optional(&mut *tx).await?;
                match settled {
                    Some(true) => Ok(Evidence::Applied(PendingMcpCommit::PublicationUnavailable)),
                    None if active && start.witness.matches_on(&mut tx, fence.scope, start.authority.financial()).await? => {
                        Ok(Evidence::NotApplied)
                    }
                    _ => Err(bound.unresolved()),
                }
            }.await;
            bound.roll_back(tx, evidence).await
        })).await?;
        Ok(settled)
    }
}

#[async_trait]
impl<A: SqlActionAuthority, L: SqlLocalAction> RemoteDispatch for PostgresActionDispatch<A, L> {
    async fn reserve_remote(
        &self,
        request: &ActionDispatchRequest,
        contract: Option<&ProviderReplayContract>,
    ) -> AppResult<RemoteReservationResult> {
        // Box the additional preparation seam to keep the native supervisor frame bounded.
        Box::pin(self.reserve_for(request, contract, ReserveMode::Dispatch)).await
    }

    async fn enter_remote(&self, reservation: RemoteReservation) -> AppResult<RemoteEntry> {
        let request = &reservation.request;
        // The pre-reservation check already debited the native permission endpoint.
        // The entry path rechecks local actor/fence here. MCP then verifies current
        // source pins and the data owner reauthorizes the audience on the actual call.
        // A second rate-limited precheck here would strand a known-unsent entry.
        let bound = WriteBound::read_only("action.enter_remote", request.lease);
        let window = bound.read(Box::pin(async {
            let started = bound.started();
            let mut conn = bound.acquire(self.persistence.pool()).await?;
            let mut tx = bound.begin(&mut conn).await?;
            let window = async {
                let AuthorizedAction {
                    approval_required: protected,
                    ..
                } = self.authorize_on(&mut tx, request, bound.server_timeout()).await?;
                token_budget::require_progression(&mut tx, request.fence.scope).await?;
                if protected {
                    return Err(missing());
                }
                Self::verify_entry_on(
                    &mut tx,
                    request,
                    reservation.marker,
                    reservation.entry,
                    &reservation.action,
                    &reservation.provider,
                )
                .await?;
                if reservation.provider.publication().is_some() {
                    super::meta_publication_entry::exact_on(
                        &mut tx,
                        reservation.action.request(),
                        &request.subject,
                        reservation.marker,
                        reservation.entry,
                        reservation.provider.provider_key().map(ProviderIdempotencyKey::as_str),
                    ).await?;
                }
                let allowed: bool = sqlx::query_scalar("SELECT NOT workflow_action_has_evidence_conflict($1,$2) AND NOT EXISTS(SELECT 1 FROM workflow_action_evidence WHERE company_id=$1 AND invocation_id=$3 AND disposition='applied') AND (NOT EXISTS(SELECT 1 FROM workflow_action_evidence_consumptions WHERE company_id=$1 AND remote_entry_id=$4) OR workflow_action_not_applied_available($1,$3,$4) IS NOT NULL)")
                    .bind(request.scope().company.as_uuid()).bind(request.scope().execution.as_uuid())
                    .bind(request.subject.invocation.as_uuid()).bind(reservation.entry).fetch_one(&mut *tx).await?;
                if !allowed { return Err(conflict()); }
                lease::live_window(&mut tx, request.fence, started)
                    .await?
                    .ok_or_else(conflict)
            }
            .await;
            // Read-only: ROLLBACK needs no synchronous flush and leaves nothing ambiguous.
            bound.roll_back(tx, window).await
        }))
        .await?;
        Ok(RemoteEntry {
            marker: reservation.marker,
            entry: reservation.entry,
            request: reservation.request,
            action: reservation.action,
            provider: reservation.provider,
            deadline: window
                .expires
                .min(window.run_deadline)
                .min(reservation.window.expires)
                .min(reservation.window.run_deadline),
        })
    }

    async fn finish_remote(
        &self,
        entry: RemoteEntry,
        result: Value,
    ) -> AppResult<RemoteDispatchObservation> {
        self.commit_remote(entry, result).await
    }

    async fn owns_remote(&self, request: &ActionDispatchRequest) -> AppResult<bool> {
        let bound = WriteBound::read_only("action.owns_remote", request.lease);
        bound
            .read(Box::pin(async {
                let mut conn = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let live = async {
                    Ok(
                        lease::lock_fence(&mut tx, request.fence, bound.server_timeout()).await?
                            && !action_uncertainty::conflicted_on(&mut tx, request.scope()).await?
                            && lease::live_window(&mut tx, request.fence, Instant::now())
                                .await?
                                .is_some(),
                    )
                }
                .await;
                bound.roll_back(tx, live).await
            }))
            .await
    }
}

async fn saved_receipt(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
) -> AppResult<Option<Value>> {
    Ok(sqlx::query_scalar("SELECT result FROM workflow_action_receipts WHERE company_id=$1 AND invocation_id=$2 AND argument_digest=$3")
        .bind(request.scope().company.as_uuid()).bind(request.subject.invocation.as_uuid())
        .bind(request.subject.argument_digest.as_str()).fetch_optional(&mut **tx).await?)
}
