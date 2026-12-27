//! The message publication transaction (04.11-D2 §2, D3 §A/§B, D4 F014.2).
//!
//! Order: `authorize_on` locks (company/actor, fence, run, current owners, intent), conflict
//! and replay checks, destination-owner locks in UUID order, the admission probe, then the
//! `message` marker as the first write, the action row, every thread/message/delivery and linkage row, the
//! atomic receipt (all in-app) or the effect park (a step with email). No provider I/O.
use super::super::action_dispatch::{AuthorizedAction, PostgresActionDispatch, SqlLocalAction};
use super::super::persistence_bound::{Attempt, End, Evidence, WriteBound};
use super::*;
use crate::application::workflow::actions::validate_action_result;
use serde_json::json;

/// Who is asking for the stored state: a fresh observation or an ambiguous-COMMIT resolution
/// that may be finding its own park.
#[derive(Clone, Copy)]
enum Reader {
    Observe,
    Resolve,
}

#[derive(sqlx::FromRow)]
struct StoredAction {
    state: String,
    origin: String,
    wait_id: Option<Uuid>,
    result: Option<Value>,
}

async fn stored_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    action: &FrozenAction,
    reader: Reader,
) -> AppResult<MessagePublication> {
    let stored: Option<StoredAction> = sqlx::query_as(
        "SELECT action.state, action.origin, action.wait_id, receipt.result FROM workflow_message_actions AS action \
         LEFT JOIN workflow_action_receipts AS receipt ON receipt.company_id=action.company_id AND receipt.invocation_id=action.invocation_id \
         WHERE action.company_id=$1 AND action.invocation_id=$2 AND action.argument_digest=$3",
    )
    .bind(request.scope().company.as_uuid())
    .bind(request.subject.invocation.as_uuid())
    .bind(request.subject.argument_digest.as_str())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(stored) = stored else {
        return Ok(MessagePublication::PossibleDispatchExists);
    };
    let question: Option<Uuid> = sqlx::query_scalar(
        "SELECT wait_id FROM workflow_channel_questions WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND invocation_id=$4",
    ).bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
        .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
        .fetch_optional(&mut **tx).await?;
    if let Some(wait) = question {
        return Ok(MessagePublication::Suspended(WaitId::new(wait)));
    }
    if let Some(result) = stored.result {
        return Ok(MessagePublication::Committed(ActionReceipt {
            subject: request.subject.clone(),
            result: validate_action_result(action, result)?,
        }));
    }
    let step = stored.origin == "step";
    Ok(
        match (stored.state.as_str(), step, reader, stored.wait_id) {
            ("pending", _, Reader::Resolve, Some(wait)) => {
                MessagePublication::Suspended(WaitId::new(wait))
            }
            (_, true, _, _) => MessagePublication::PossibleDispatchExists,
            ("pending", false, _, _) => MessagePublication::Pending,
            _ => MessagePublication::Uncertain,
        },
    )
}

/// Destination owners locked in one deterministic order, then compared with the plan.
async fn admission_full_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
) -> AppResult<bool> {
    let held: i64 = sqlx::query_scalar("SELECT workflow_message_slots($1,$2)")
        .bind(request.scope().company.as_uuid())
        .bind(request.scope().execution.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
    Ok(usize::try_from(held).map_err(|_| invalid())? >= MAX_MESSAGE_ACTIONS_PER_EXECUTION)
}

/// Whether the fenced job has used every continuation, so a delivery park could never resume.
async fn continuations_exhausted_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
) -> AppResult<bool> {
    let scope = request.fence.scope;
    let used: i16 = sqlx::query_scalar(
        "SELECT continuation_count FROM background_tasks \
         WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3 ",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.job.0)
    .bind(scope.execution.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    Ok(used >= super::super::WORKFLOW_JOB_CONTINUATION_LIMIT)
}

/// A destination's id in the one column its kind names, so each kind's target is a foreign key.
/// `workflow_message_destinations.destination_id` is generated from these.
struct DestinationTarget {
    channel: Option<Uuid>,
    user: Option<Uuid>,
    replied_message: Option<Uuid>,
}
impl DestinationTarget {
    const fn of(kind: DestinationKind, id: Uuid) -> Self {
        match kind {
            DestinationKind::Channel => Self {
                channel: Some(id),
                user: None,
                replied_message: None,
            },
            DestinationKind::User => Self {
                channel: None,
                user: Some(id),
                replied_message: None,
            },
            DestinationKind::Reply => Self {
                channel: None,
                user: None,
                replied_message: Some(id),
            },
        }
    }
}

/// Every thread, canonical message and delivery of the plan, in destination order.
async fn write_destinations_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    plan: &MessagePlan,
) -> AppResult<()> {
    let scope = request.scope();
    for (ordinal, destination) in plan.destinations.iter().enumerate() {
        // Box the shared storage seam to keep the explicit/final runtime frames bounded.
        let written = Box::pin(super::writer::write_destination_on(
            tx,
            scope,
            destination,
            None,
        ))
        .await?;
        let target = DestinationTarget::of(destination.kind, destination.destination_id);
        sqlx::query(
            "INSERT INTO workflow_message_destinations (company_id,run_id,invocation_id,ordinal,kind,destination_channel_id,destination_user_id,replied_message_id,channel_id,thread_id,message_id,delivery_id,principal_id,recipient_address,target_principal_id) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(request.subject.invocation.as_uuid())
        .bind(i16::try_from(ordinal).map_err(|_| invalid())?)
        .bind(destination.kind.as_str())
        .bind(target.channel)
        .bind(target.user)
        .bind(target.replied_message)
        .bind(destination.target.desk_id())
        .bind(destination.thread_id)
        .bind(written.message.as_uuid())
        .bind(written.delivery.map(|id| id.as_uuid()))
        .bind(destination.principal_id)
        .bind(destination.recipient.as_ref().map(|address| address.as_str().to_string()))
        .bind(destination.target.principal_id().map(|id| id.as_uuid()))
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn insert_action_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    marker: Uuid,
    origin: MessageOrigin,
    wait: Option<Uuid>,
    destinations: usize,
) -> AppResult<()> {
    let scope = request.scope();
    sqlx::query(
        "INSERT INTO workflow_message_actions (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,origin,wait_id,destination_count) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(request.subject.invocation.as_uuid())
    .bind(request.subject.argument_digest.as_str())
    .bind(marker)
    .bind(origin.as_str())
    .bind(wait)
    .bind(i16::try_from(destinations).map_err(|_| invalid())?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The all-in-app receipt, accepted at this commit; SQL recomputes and compares it.
async fn accept_in_app_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    marker: Uuid,
    result: &Value,
) -> AppResult<()> {
    let scope = request.scope();
    sqlx::query("INSERT INTO workflow_action_receipts (company_id,run_id,execution_id,invocation_id,argument_digest,dispatch_id,effect_kind,result) VALUES ($1,$2,$3,$4,$5,$6,'message',$7)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str())
        .bind(marker).bind(result).execute(&mut **tx).await?;
    sqlx::query("UPDATE workflow_message_actions SET state='accepted',updated_at=clock_timestamp() WHERE company_id=$1 AND invocation_id=$2")
        .bind(scope.company.as_uuid()).bind(request.subject.invocation.as_uuid()).execute(&mut **tx).await?;
    Ok(())
}

/// Park the step in its effect wait and close the exact fenced attempt and job (EffectParked).
async fn park_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    wait: Uuid,
) -> AppResult<()> {
    let fence = request.fence;
    let scope = fence.scope;
    sqlx::query("INSERT INTO workflow_waits (company_id,run_id,execution_id,id,reason,deadline,created_at) SELECT company_id,id,$3,$4,'effect',deadline,clock_timestamp() FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait)
        .execute(&mut **tx).await?;
    close_park_on(tx, request, wait, MessagePark::Effect).await
}

#[derive(Clone, Copy)]
enum MessagePark {
    Effect,
    Question,
}
impl MessagePark {
    const fn stop_reason(self) -> &'static str {
        match self {
            Self::Effect => "effect_parked",
            Self::Question => "question_parked",
        }
    }
    const fn waiting_reason(self) -> &'static str {
        match self {
            Self::Effect => "effect",
            Self::Question => "event",
        }
    }
}

async fn close_park_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    wait: Uuid,
    park: MessagePark,
) -> AppResult<()> {
    let fence = request.fence;
    let scope = fence.scope;
    let closed = sqlx::query("UPDATE task_attempts SET status='completed',stop_reason=$5,finished_at=clock_timestamp() WHERE task_id=$1 AND attempt_number=$2 AND worker_id=$3 AND execution_generation=$4 AND status='processing'")
        .bind(scope.job.0).bind(fence.attempt.0).bind(fence.worker.0).bind(fence.generation.0)
        .bind(park.stop_reason())
        .execute(&mut **tx).await?;
    let job = sqlx::query("UPDATE background_tasks SET status='completed',updated_at=clock_timestamp(),worker_id=NULL,execution_generation=NULL,locked_at=NULL,lock_expires_at=NULL WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3  AND status='processing' AND worker_id=$4 AND execution_generation=$5 AND attempt_ordinal=$6 AND lock_expires_at>clock_timestamp()")
        .bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid())
        .bind(fence.worker.0).bind(fence.generation.0).bind(fence.attempt.0)
        .execute(&mut **tx).await?;
    if closed.rows_affected() != 1 || job.rows_affected() != 1 {
        return Err(super::super::persistence_bound::refused("message park"));
    }
    sqlx::query("UPDATE workflow_runs SET state='waiting',waiting_reason=$3 WHERE company_id=$1 AND id=$2 AND state IN ('queued','running')")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(park.waiting_reason()).execute(&mut **tx).await?;
    super::super::waits::audit_wait(tx, scope, wait, "wait_parked").await?;
    Ok(())
}

struct PublicationWrite<'a> {
    request: &'a ActionDispatchRequest,
    action: FrozenAction,
    current_policy: Value,
    origin: MessageOrigin,
    plan: &'a MessagePlan,
    started: tokio::time::Instant,
}

impl<L: SqlLocalAction> PostgresActionDispatch<MessageActionAuthority, L> {
    async fn authorize_sandbox_publication_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        bound: &WriteBound,
    ) -> AppResult<AuthorizedAction> {
        let scope = request.scope();
        super::super::lease::lock_lease_company_on(tx, scope.company).await?;
        super::super::sandbox_run::require_live_on(tx, scope.company, scope.run).await?;
        if !lease::lock_prelocked_fence(tx, request.fence, bound.server_timeout()).await?
            || lease::live_window(tx, request.fence, bound.started())
                .await?
                .is_none()
        {
            return Err(conflict());
        }
        let action = super::super::sandbox_dispatch::load_owned_intent_on(tx, request).await?;
        let operation = action.request();
        if message_target(&operation.target)? != scope.company.as_uuid() {
            return Err(missing());
        }
        super::super::agent_origin::current_on(tx, operation).await?;
        let kind = MessageKind::parse(operation.operation_key.as_str()).ok_or_else(missing)?;
        let tool = builtin_message_snapshot(scope.company, kind)?;
        let policy = CurrentActionPolicy {
            tool,
            approval_required: operation.context.approval_required,
        };
        let approval_required = validate_current_authority(operation, &policy)?
            == ActionAccessDecision::ApprovalRequired;
        if let MessageArguments::Reply { source, .. } =
            MessageArguments::parse(kind, &operation.arguments)?
        {
            let run = run_route_on(tx, scope).await?;
            if source_association_on(tx, scope.company, source, run.association).await?
                != Some(run.association)
            {
                return Err(missing());
            }
        }
        let current_policy = json!({"tool":policy.tool,"approval_required":approval_required});
        Ok(AuthorizedAction {
            action,
            current_policy,
            approval_required,
        })
    }

    async fn authorize_publication_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        plan: &MessagePlan,
        bound: &WriteBound,
    ) -> AppResult<AuthorizedAction> {
        if super::super::sandbox_run::is_sandbox_on(tx, request.scope().company).await? {
            return self
                .authorize_sandbox_publication_on(tx, request, bound)
                .await;
        }
        let actor = super::super::action_authority::prelock_message_on(
            tx,
            request,
            plan,
            self.decision_notices.as_ref(),
        )
        .await?;
        self.authorize_prelocked_on(
            tx,
            request,
            bound.server_timeout(),
            action_authority::AccountPrefix {
                actor,
                locks: super::row_locks::RowLocks::Wait,
            },
        )
        .await
    }

    async fn publish_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        origin: MessageOrigin,
        plan: &MessagePlan,
        bound: &WriteBound,
    ) -> AppResult<End<MessagePublication>> {
        let started = bound.started();
        let AuthorizedAction {
            action,
            current_policy,
            approval_required,
        } = match self
            .authorize_publication_on(tx, request, plan, bound)
            .await
        {
            Ok(authorized) => authorized,
            Err(error) => {
                return Self::rejected_on(tx, request, error)
                    .await
                    .map(End::Rollback);
            }
        };
        super::super::token_budget::require_progression(tx, request.fence.scope).await?;
        if approval_required {
            if matches!(
                action.request().context.actor,
                ExecutionActor::StandIn { .. }
            ) {
                return Ok(End::Rollback(MessagePublication::ApprovalRequired));
            }
            return Ok(
                match super::super::decisions::approvals::park(
                    tx,
                    request,
                    &action,
                    self.decision_notices.as_ref(),
                )
                .await?
                {
                    Some(wait) => End::Commit(MessagePublication::ApprovalParked(wait)),
                    None => End::Rollback(MessagePublication::ApprovalRequired),
                },
            );
        }
        // Remote dispatch refuses new work in a conflicted execution; messaging matches (F014.2).
        if super::super::action_uncertainty::conflicted_on(tx, request.scope()).await? {
            return Err(conflict());
        }
        if Self::existing(tx, request).await? {
            return Ok(End::Rollback(
                stored_on(tx, request, &action, Reader::Observe).await?,
            ));
        }
        if let Err(error) = super::writer::recheck_routes_on(
            tx,
            request.scope().company,
            request.scope().run.as_uuid(),
            plan,
        )
        .await
        {
            return Self::rejected_on(tx, request, error)
                .await
                .map(End::Rollback);
        }
        let recipients = super::super::knowledge_release::publication_recipients(plan)?;
        if let Err(error) = super::super::knowledge_release::evaluate_on(
            tx,
            self.persistence.app_domain(),
            &action,
            super::super::knowledge_release::MessageRecipients::Frozen(&recipients),
        )
        .await
        {
            return Self::rejected_on(tx, request, error)
                .await
                .map(End::Rollback);
        }
        // Box the atomic write phase; authorization and rendering frames stay off its stack.
        Box::pin(Self::write_on(
            tx,
            PublicationWrite {
                request,
                action,
                current_policy,
                origin,
                plan,
                started,
            },
        ))
        .await
    }

    async fn write_on(
        tx: &mut Transaction<'_, Postgres>,
        publication: PublicationWrite<'_>,
    ) -> AppResult<End<MessagePublication>> {
        let PublicationWrite {
            request,
            action,
            current_policy,
            origin,
            plan,
            started,
        } = publication;
        super::super::persistence_bound::locks_held();
        // A genuine message action owns the question as well as its transport receipt.
        // Box the declared-input/ownership checks to keep the I/O poll frame bounded.
        let question = match Box::pin(super::questions::prepare_on(tx, &action, plan, origin)).await
        {
            Ok(question) => question,
            Err(error) => {
                return Self::rejected_on(tx, request, error)
                    .await
                    .map(End::Rollback);
            }
        };
        // Refused before any write: a delivery parks the job, and a park the job could never be
        // reopened from would hold the run until its deadline. The SQL park guard backstops this.
        if (plan.has_delivery() || question.is_some())
            && continuations_exhausted_on(tx, request).await?
        {
            return Ok(End::Rollback(MessagePublication::ContinuationLimit));
        }
        if admission_full_on(tx, request).await? {
            return Ok(End::Rollback(MessagePublication::ActionLimit));
        }
        let marker = Uuid::new_v4();
        // The probe above holds the attempt lock, so the SQL admission backstop cannot fire here;
        // it exists for SQL-only writers.
        Self::insert(tx, request, marker, "message", current_policy).await?;
        // Steps and saved model tool calls both park on their own delivery wait; a tool call's
        // receipt later continues the agent job instead of completing the step (D4).
        let wait = (plan.has_delivery() || question.is_some()).then(Uuid::new_v4);
        insert_action_on(tx, request, marker, origin, wait, plan.destinations.len()).await?;
        write_destinations_on(tx, request, plan).await?;
        lease::live_window(tx, request.fence, started)
            .await?
            .ok_or_else(conflict)?;
        if let Some(question) = question {
            let wait = wait.ok_or_else(invalid)?;
            super::questions::insert_on(tx, request, wait, question).await?;
            if !plan.has_delivery() {
                let result = validate_action_result(&action, plan.accepted_result())?;
                accept_in_app_on(tx, request, marker, &result).await?;
            }
            close_park_on(tx, request, wait, MessagePark::Question).await?;
            return Ok(End::Commit(MessagePublication::Suspended(WaitId::new(
                wait,
            ))));
        }
        if !plan.has_delivery() {
            let result = validate_action_result(&action, plan.accepted_result())?;
            accept_in_app_on(tx, request, marker, &result).await?;
            return Ok(End::Commit(MessagePublication::Committed(ActionReceipt {
                subject: request.subject.clone(),
                result,
            })));
        }
        if let Some(wait) = wait {
            park_on(tx, request, wait).await?;
            return Ok(End::Commit(MessagePublication::Suspended(WaitId::new(
                wait,
            ))));
        }
        Ok(End::Commit(MessagePublication::Pending))
    }

    /// D2 §5.1 row 2: a routing or authority refusal while this invocation has no marker is
    /// Terminal `message.rejected` (the transaction rolls back, nothing was written). With a
    /// marker, or for any other error, the error stays a retryable dispatch failure.
    async fn rejected_on(
        tx: &mut Transaction<'_, Postgres>,
        request: &ActionDispatchRequest,
        error: AppError,
    ) -> AppResult<MessagePublication> {
        let refusal = matches!(
            error,
            AppError::NotFound(_) | AppError::BadRequest(_) | AppError::InvalidCredentials
        );
        if refusal && !Self::existing(tx, request).await? {
            return Ok(MessagePublication::Rejected(error));
        }
        Err(error)
    }

    async fn resolve_on(
        &self,
        request: &ActionDispatchRequest,
        bound: &WriteBound,
    ) -> AppResult<Evidence<MessagePublication>> {
        let mut conn = bound.acquire(self.persistence.pool()).await?;
        let mut tx = bound.begin(&mut conn).await?;
        let stored = async {
            lease::lock_scope(&mut tx, request.fence.scope, bound.server_timeout()).await?;
            if let Some(wait) = super::super::decisions::approvals::parked(&mut tx, request).await?
            {
                return Ok(Some(MessagePublication::ApprovalParked(wait)));
            }
            if !Self::existing(&mut tx, request).await? {
                return Ok(None);
            }
            // Read-only evidence of this operation: the frozen intent itself, whatever state the
            // park left the run in (a resolution never re-authorizes or writes).
            let operation: Value = sqlx::query_scalar(
                "SELECT operation FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 \
                   AND execution_id=$3 AND id=$4 AND argument_digest=$5",
            )
            .bind(request.scope().company.as_uuid())
            .bind(request.scope().run.as_uuid())
            .bind(request.scope().execution.as_uuid())
            .bind(request.subject.invocation.as_uuid())
            .bind(request.subject.argument_digest.as_str())
            .fetch_one(&mut *tx)
            .await?;
            let action = FrozenAction::restore(operation)?;
            Ok(Some(
                stored_on(&mut tx, request, &action, Reader::Resolve).await?,
            ))
        }
        .await;
        let stored = bound.roll_back(tx, stored).await?;
        Ok(stored.map_or(Evidence::NotApplied, Evidence::Applied))
    }
}

#[async_trait]
impl<L: SqlLocalAction> MessageDispatch for PostgresActionDispatch<MessageActionAuthority, L> {
    async fn observe(
        &self,
        request: &ActionDispatchRequest,
        _origin: MessageOrigin,
    ) -> AppResult<Option<MessagePublication>> {
        let bound = WriteBound::read_only("message.observe", request.lease);
        bound
            .read(Box::pin(async {
                let mut conn = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let observed = async {
                    let authorization = if super::super::sandbox_run::is_sandbox_on(
                        &mut tx,
                        request.scope().company,
                    )
                    .await?
                    {
                        self.authorize_sandbox_publication_on(&mut tx, request, &bound)
                            .await
                    } else {
                        self.authorize_on(&mut tx, request, bound.server_timeout())
                            .await
                    };
                    let authorized = match authorization {
                        Ok(authorized) => authorized,
                        Err(error) => {
                            return Self::rejected_on(&mut tx, request, error).await.map(Some);
                        }
                    };
                    if super::super::action_uncertainty::conflicted_on(&mut tx, request.scope())
                        .await?
                    {
                        return Err(conflict());
                    }
                    if !Self::existing(&mut tx, request).await? {
                        return Ok(None);
                    }
                    if authorized.approval_required {
                        return Ok(Some(MessagePublication::ApprovalRequired));
                    }
                    Ok(Some(
                        stored_on(&mut tx, request, &authorized.action, Reader::Observe).await?,
                    ))
                }
                .await;
                bound.roll_back(tx, observed).await
            }))
            .await
    }

    async fn publish(
        &self,
        request: &ActionDispatchRequest,
        origin: MessageOrigin,
        plan: &MessagePlan,
    ) -> AppResult<MessagePublication> {
        let bound = WriteBound::start("message.publish", request.lease);
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(self.persistence.pool()).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let published =
                    Box::pin(self.publish_on(&mut tx, request, origin, plan, &bound)).await;
                bound.end(tx, published).await
            }))
            .await;
        match attempt {
            Attempt::Done(publication) => Ok(publication),
            Attempt::Failed(error) => Err(error),
            // Marker, linkage and park share one transaction: the marker is the whole evidence.
            Attempt::Ambiguous => {
                bound
                    .resolve(Box::pin(self.resolve_on(request, &bound)))
                    .await
            }
        }
    }
}
