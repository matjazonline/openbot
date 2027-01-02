//! A settled protected result reaches completion without reopening the I/O handler.
use super::{
    lease::ClaimIdentity,
    lease_claim::{self, ClaimSource},
    meta_financial::{ResultTurn, ResultTurnAdmission},
    meta_financial_park::ResultWitness,
    persistence_bound::{Attempt, End, Evidence, WriteBound},
    *,
};
use crate::application::workflow::{
    activation::ActivationRequest,
    completion::ProtectedResultProgress,
    lease::{
        FencedWorkflowResult, LeasePolicy, LeaseReleaseCause, WorkflowGeneration,
        WorkflowHandlerResult, WorkflowWorkerId,
    },
};

pub(super) async fn advance(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    worker: WorkflowWorkerId,
    policy: LeasePolicy,
) -> AppResult<ProtectedResultProgress> {
    use ProtectedResultProgress::*;
    let witness = {
        let mut db = persistence.pool().acquire().await?;
        ResultWitness::pending(&mut db, scope).await?
    };
    let Some(witness) = witness else {
        return Ok(NoResult);
    };
    let ResultTurnAdmission::Held(turn) = ResultTurn::admit(
        persistence,
        scope,
        witness.financial_scope,
        witness.position,
        witness.capacity(),
    )
    .await?
    else {
        return Ok(Deferred);
    };
    let result = match Box::pin(check_result(persistence, scope, &witness, &turn)).await {
        Ok(output) => {
            Box::pin(commit(
                persistence,
                scope,
                worker,
                policy,
                &witness,
                &turn,
                output,
            ))
            .await
        }
        Err(error) => Err(error),
    };
    let (progress, retry) = match result {
        Err(AppError::McpPreparationDeferred(until)) => (Ok(Deferred), Some(until)),
        Err(AppError::DatabaseTimeout(_)) => (Ok(Deferred), Some(chrono::Utc::now())),
        other => (other, None),
    };
    turn.close(persistence, retry).await?;
    progress
}

async fn check_result(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    witness: &ResultWitness,
    turn: &ResultTurn,
) -> AppResult<WorkflowHandlerResult> {
    turn.check(persistence, 0).await?;
    #[cfg(test)]
    super::meta_a3_pressure_gate::after_checked_claim(scope.job.0).await;

    if witness.capacity() == 4 {
        turn.check(persistence, 1).await?;
        let mut db = persistence.pool().acquire().await?;
        witness.prepare_model(&mut db, scope).await?;
    }
    turn.check(persistence, witness.capacity() - 2).await?;
    let output = {
        let mut db = persistence.pool().acquire().await?;
        witness.output(&mut db, scope).await?
    };
    turn.check(persistence, witness.capacity() - 1).await?;
    Ok(output)
}

async fn commit(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    worker: WorkflowWorkerId,
    policy: LeasePolicy,
    witness: &ResultWitness,
    turn: &ResultTurn,
    output: WorkflowHandlerResult,
) -> AppResult<ProtectedResultProgress> {
    use ProtectedResultProgress::*;
    let bound = WriteBound::start("protected.result", policy);
    let attempt = bound
        .attempt(Box::pin(async {
            let mut conn = bound.acquire(persistence.pool()).await?;
            let mut tx = bound.begin(&mut conn).await?;
            let result = Box::pin(finish_on(
                persistence,
                &mut tx,
                &bound,
                FinishResult {
                    scope,
                    worker,
                    policy,
                    witness,
                    turn,
                    output,
                },
            ))
            .await;
            bound.end(tx, result).await
        }))
        .await;
    match attempt {
        Attempt::Done(progress) => Ok(progress),
        Attempt::Failed(error) => Err(error),
        Attempt::Ambiguous => bound.resolve(Box::pin(async {
            let mut conn = bound.acquire(persistence.pool()).await?;
            let mut tx = bound.begin(&mut conn).await?;
            let evidence = async {
                // Establish the exact generation's terminal attempt under the same DB owners.
                super::lease::lock_scope(&mut tx, scope, bound.server_timeout()).await?;
                let retired: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM task_attempts a
                     JOIN background_tasks j ON j.id=a.task_id
                     WHERE (j.company_id,j.id,j.workflow_execution_id,a.execution_generation,a.worker_id)=($1,$2,$3,$4,$5)
                       AND a.status IN ('completed','failed'))",
                ).bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid())
                    .bind(turn.id()).bind(worker.0).fetch_one(&mut *tx).await?;
                Ok(if retired { Evidence::Applied(Finished(None)) } else { Evidence::NotApplied })
            }.await;
            bound.roll_back(tx,evidence).await
        })).await,
    }
}

struct FinishResult<'a> {
    scope: ActivationRequest,
    worker: WorkflowWorkerId,
    policy: LeasePolicy,
    witness: &'a ResultWitness,
    turn: &'a ResultTurn,
    output: WorkflowHandlerResult,
}

async fn finish_on(
    persistence: &PostgresPersistence,
    db: &mut PgConnection,
    bound: &WriteBound,
    result: FinishResult<'_>,
) -> AppResult<End<ProtectedResultProgress>> {
    let FinishResult {
        scope,
        worker,
        policy,
        witness,
        turn,
        output,
    } = result;
    use ProtectedResultProgress::*;
    let claim = ClaimIdentity {
        scope,
        worker,
        generation: WorkflowGeneration(turn.id()),
    };
    if super::lease::lock_scope(db, scope, bound.server_timeout())
        .await?
        .is_none()
        || !turn.valid_on(db).await?
        || !witness.verify_on(db, scope).await?
    {
        return Ok(End::Rollback(Deferred));
    }
    let Some(claimed) = Box::pin(lease_claim::claim_on(
        db,
        claim,
        bound,
        policy,
        turn.activation(),
        ClaimSource::ProtectedResult(witness.id),
    ))
    .await?
    else {
        return Ok(End::Commit(Deferred));
    };
    let fence = claimed.fence;
    let authority = turn.completion_on(db).await?;
    let successor = match output {
        Ok(output) => {
            if serde_json::to_vec(&output)
                .map_or(true, |bytes| bytes.len() > claimed.max_result_bytes)
            {
                super::lease::retire(
                    db,
                    fence,
                    policy,
                    super::lease::Retirement::Interrupted(LeaseReleaseCause::InvalidResult),
                )
                .await?;
                None
            } else {
                Box::pin(super::completion::complete_on(
                    db,
                    persistence.app_domain(),
                    FencedWorkflowResult {
                        fence,
                        output,
                        policy,
                    },
                    persistence.channel_reply_notices(),
                    &authority,
                ))
                .await?
                .and_then(|step| step.successor)
            }
        }
        Err(failure) => {
            super::lease::retire(
                db,
                fence,
                policy,
                super::lease::Retirement::Interrupted(LeaseReleaseCause::Classified(failure)),
            )
            .await?;
            None
        }
    };
    let processing: bool = sqlx::query_scalar(
        "SELECT status='processing' FROM background_tasks WHERE (company_id,id,workflow_execution_id)=($1,$2,$3)",
    ).bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid()).fetch_one(db).await?;
    Ok(if processing {
        End::Rollback(Deferred)
    } else {
        End::Commit(Finished(successor))
    })
}
