//! Continued protected model-only work binds authorization before replacing the old attempt.
use super::mcp::review_permits::{
    self,
    authority::{self, Turn},
    joint,
};
use super::persistence_bound::{Attempt, End, WriteBound};
use super::{
    meta_financial as financial,
    meta_financial_park::{Kind, StartWitness},
    *,
};
use crate::application::workflow::{
    activation::ActivationRequest,
    agent::{
        AgentLaunch, PendingModelCommit, PendingModelEntry, PendingModelInput,
        PendingModelPreparation,
    },
    checkpoints::{WorkflowModelAdmission, WorkflowModelRequest},
    decisions::DecisionNotices,
    lease::{LeasePolicy, WorkflowGeneration, WorkflowWorkerId},
    meta_financial::denied,
};
use chrono::{DateTime, Utc};
use secrecy::SecretString;

pub(super) async fn prepare(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
) -> AppResult<PendingModelPreparation> {
    let source: Option<(Uuid, i32, Uuid)> = sqlx::query_as(
        "SELECT a.meta_financial_scope_id,j.attempt_ordinal,a.id FROM background_tasks j
         JOIN task_attempts a ON (a.task_id,a.id)=(j.id,j.meta_financial_park_attempt)
         WHERE (j.company_id,j.id,j.workflow_execution_id)=($1,$2,$3)
           AND j.status='pending' AND a.stop_reason='protected_authority_parked'
           AND a.meta_financial_park_kind='model_unentered'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.job.0)
    .bind(scope.execution.as_uuid())
    .fetch_optional(persistence.pool())
    .await?;
    let Some((financial_id, ordinal, park)) = source else {
        return Ok(PendingModelPreparation::Ordinary);
    };
    let Some(audience) = financial::PendingAuthority::load(persistence, scope).await? else {
        return Ok(PendingModelPreparation::Deferred);
    };
    if audience.financial() != financial_id || audience.position() != (ordinal, Some(park)) {
        return Ok(PendingModelPreparation::Deferred);
    }
    let turn = Turn {
        scope,
        financial: financial_id,
        id: Uuid::new_v4(),
        size: 4,
    };
    let (identity, pin) = audience.identity(persistence)?;
    let result = async {
        let mut tx = super::http::begin_http(persistence).await?;
        if super::token_budget::observe_scope(&mut tx, scope)
            .await?
            .protected_refusal
        {
            tx.rollback().await?;
            Box::pin(authority::retire_model_wait(
                persistence,
                &identity,
                pin,
                turn,
                (ordinal, Some(park)),
            ))
            .await?;
            return Err(denied());
        }
        tx.rollback().await?;
        match authority::reserve(persistence, &identity, pin, turn).await? {
            authority::Admission::Granted(_) => {}
            authority::Admission::Deferred(at) => return Err(AppError::McpPreparationDeferred(at)),
        }
        // These are independently paid eligibility and preparation checks.
        audience.check(persistence, turn, 0).await?;
        audience.check(persistence, turn, 1).await?;
        let mut tx = super::http::begin_http(persistence).await?;
        let witness = StartWitness::read_on(&mut tx, scope, financial_id, Kind::ModelUnentered)
            .await?
            .ok_or_else(denied)?;
        if (witness.ordinal, witness.park) != (ordinal, Some(park)) {
            return Err(denied());
        }
        let prepared = Box::pin(super::agent_history::pending_financial_model_on(
            &mut tx, scope,
        ))
        .await?;
        let selection = prepared.selection();
        let model = selection.agent().hosted_model()?;
        if !selection.tools().is_empty()
            || !financial::model_allowed(
                selection.agent().agent_id.as_uuid(),
                model.provider.as_str(),
            )
        {
            return Err(denied());
        }
        let spec = prepared.spec_for(scope)?;
        let checkpoint =
            match super::checkpoints::pending_checkpoint_on(&mut tx, scope, &spec).await? {
                Some(checkpoint) => checkpoint,
                None => super::checkpoints::proposed_checkpoint(&spec)?,
            };
        let blocked = super::checkpoints::blocked_reservation_on(&mut tx, scope).await?;
        tx.rollback().await?;
        // R21 requires a separate check after the actual model and projection validation.
        audience.check(persistence, turn, 2).await?;
        Ok(PendingModelPreparation::Ready(Box::new(
            PendingModelInput {
                scope,
                financial: financial_id,
                turn: turn.id,
                park: witness.park.ok_or_else(denied)?,
                ordinal: witness.ordinal,
                prepared,
                checkpoint,
                blocked,
            },
        )))
    }
    .await;
    finish_defer(persistence, &identity, turn, (ordinal, Some(park)), result).await
}

async fn finish_defer<T>(
    persistence: &PostgresPersistence,
    identity: &crate::application::workflow::mcp::ReviewSessionIdentity,
    turn: Turn,
    position: (i32, Option<Uuid>),
    result: AppResult<T>,
) -> AppResult<T> {
    // At every authenticated wait rearm only the same unstarted queued owner.
    // Paid purposes remain retained by the existing bucket.
    if let Err(AppError::McpPreparationDeferred(at)) = &result {
        defer(persistence, identity, turn, position, *at).await?;
    } else if matches!(&result, Err(AppError::Forbidden(_))) {
        defer(
            persistence,
            identity,
            turn,
            position,
            Utc::now() + chrono::TimeDelta::seconds(5),
        )
        .await?;
    } else if result.is_err() {
        authority::rearm(persistence, identity, turn).await?;
    }
    result
}

async fn defer(
    persistence: &PostgresPersistence,
    identity: &crate::application::workflow::mcp::ReviewSessionIdentity,
    turn: Turn,
    position: (i32, Option<Uuid>),
    until: DateTime<Utc>,
) -> AppResult<()> {
    authority::rearm(persistence, identity, turn).await?;
    financial::defer_activation(persistence, turn.scope, turn.financial, position, until).await
}

pub(super) async fn abandon(
    persistence: &PostgresPersistence,
    input: &PendingModelInput,
) -> AppResult<()> {
    if let Some(audience) = financial::PendingAuthority::load(persistence, input.scope).await? {
        let (identity, _) = audience.identity(persistence)?;
        let turn = Turn {
            scope: input.scope,
            financial: input.financial,
            id: input.turn,
            size: 4,
        };
        authority::rearm(persistence, &identity, turn).await?;
    }
    Ok(())
}

pub(super) async fn commit(
    persistence: &PostgresPersistence,
    input: PendingModelInput,
    request: WorkflowModelRequest,
    worker: WorkflowWorkerId,
    policy: LeasePolicy,
    notices: Option<&DecisionNotices>,
) -> AppResult<PendingModelCommit> {
    let scope = input.scope;
    let Some(audience) = financial::PendingAuthority::load(persistence, scope).await? else {
        return Ok(PendingModelCommit::Deferred);
    };
    if audience.financial() != input.financial
        || audience.position() != (input.ordinal, Some(input.park))
    {
        return Ok(PendingModelCommit::Deferred);
    }
    let (identity, pin) = audience.identity(persistence)?;
    let turn = Turn {
        scope,
        financial: input.financial,
        id: input.turn,
        size: 4,
    };
    if let Err(error) = audience.check(persistence, turn, 3).await {
        return finish_defer(
            persistence,
            &identity,
            turn,
            (input.ordinal, Some(input.park)),
            Err(error),
        )
        .await;
    }
    let bound = WriteBound::start("checkpoint.model.pending_start", policy);
    let attempt = bound
        .attempt(Box::pin(async {
            let mut connection = bound.acquire(persistence.pool()).await?;
            let mut tx = bound.begin(&mut connection).await?;
            review_permits::lock_start_bucket(&mut tx, &identity).await?;
            let authority =
                super::checkpoints::prepare_pending_on(&mut tx, scope, &request, notices).await?;
            let super::checkpoints::ModelAuthorityPreparation::Current(model_authority) = authority
            else {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            };
            if super::lease::lock_scope(&mut tx, scope, bound.server_timeout())
                .await?
                .is_none()
                || !super::meta_financial_start::paid_on(
                    &mut tx,
                    joint::Leg {
                        identity: &identity,
                        pin,
                        turn,
                    },
                )
                .await?
            {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            }
            let Some(witness) =
                StartWitness::read_on(&mut tx, scope, input.financial, Kind::ModelUnentered)
                    .await?
            else {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            };
            if witness.park != Some(input.park) || witness.ordinal != input.ordinal {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            }
            let prepared = Box::pin(super::agent_history::pending_financial_model_on(
                &mut tx, scope,
            ))
            .await?;
            if serde_json::to_value(&prepared).map_err(|_| invalid())?
                != serde_json::to_value(&input.prepared).map_err(|_| invalid())?
            {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            }
            let identity = super::lease::ClaimIdentity {
                scope,
                worker,
                generation: WorkflowGeneration(turn.id),
            };
            let Some(claim) = Box::pin(super::lease_claim::claim_on(
                &mut tx,
                identity,
                &bound,
                policy,
                &audience.checked(),
                super::lease_claim::ClaimSource::ProtectedStart(input.financial),
            ))
            .await?
            else {
                return bound.end(tx, Ok(End::Commit(None))).await;
            };
            if claim.fence.attempt.0 != input.ordinal {
                return bound.end(tx, Ok(End::Rollback(None))).await;
            }
            let result = Box::pin(super::checkpoints::reserve_pending_model_on(
                &mut tx,
                &claim,
                (&input, &request),
                notices,
                &bound,
                model_authority,
                policy,
            ))
            .await?;
            let result = match result {
                End::Commit((before, outcome)) => End::Commit(Some((claim, before, outcome))),
                End::Rollback(_) => End::Rollback(None),
            };
            bound.end(tx, Ok(result)).await
        }))
        .await;
    let result = match attempt {
        Attempt::Done(result) => result,
        Attempt::Failed(AppError::DatabaseTimeout(_) | AppError::Forbidden(_)) => {
            defer(
                persistence,
                &identity,
                turn,
                (input.ordinal, Some(input.park)),
                Utc::now(),
            )
            .await?;
            return Ok(PendingModelCommit::Deferred);
        }
        Attempt::Failed(error) => {
            authority::rearm(persistence, &identity, turn).await?;
            return Err(error);
        }
        // As with ordinary model admission, an ambiguous acknowledgement
        // does not confer provider entry even if later inspection sees spend.
        Attempt::Ambiguous => return Err(bound.unresolved()),
    };
    let Some((claim, before, model)) = result else {
        authority::rearm(persistence, &identity, turn).await?;
        return Ok(PendingModelCommit::Deferred);
    };
    if authority::finish(persistence, &identity, turn)
        .await
        .is_err()
    {
        tracing::warn!("Confirmed model start ticket will expire without an early close");
    }
    match model {
        WorkflowModelAdmission::New(admission) => {
            let model = input.prepared.selection().agent().hosted_model()?;
            let provider =
                crate::entities::value_objects::ModelProvider::from(model.provider.as_str());
            let secret = crate::application::use_cases::company::CompanyPersistence::model_api_key(
                persistence,
                input.scope.company.as_uuid(),
                &provider,
            )
            .await?
            .ok_or_else(denied)?;
            let launch = AgentLaunch {
                prepared: input.prepared,
                secret: SecretString::from(secret),
            };
            Ok(PendingModelCommit::Ready(Box::new(PendingModelEntry {
                claim,
                launch,
                before: before.ok_or_else(invalid)?,
                request,
                admission,
            })))
        }
        WorkflowModelAdmission::Parked(_) => Ok(PendingModelCommit::Deferred),
        WorkflowModelAdmission::BudgetExhausted => Ok(PendingModelCommit::Failed(
            Box::new(claim),
            AppError::Execution(crate::app_error::ExecutionFailure::Budget),
        )),
        WorkflowModelAdmission::RoomTokenLimit => Ok(PendingModelCommit::Failed(
            Box::new(claim),
            AppError::Execution(crate::app_error::ExecutionFailure::RoomTokenLimit),
        )),
        _ => Err(denied()),
    }
}
