//! Classified retirement uses the existing job/attempt owners and progression writer.
use super::{
    lease::{LeaseJob, Retirement},
    *,
};
use crate::application::workflow::{activation::*, batch::PureCompletion, lease::*};
use crate::domain::workflow::{
    AttemptBudget, EngineDisposition, FailureClass, FailureCode, RecoveryDecision, RecoveryPolicy,
    RecoverySnapshot, RetryEligibility, RetrySafety, StepFailure, StepOutcome, resolve_outcome,
};
use chrono::{DateTime, Utc};

#[derive(sqlx::FromRow)]
struct Snapshot {
    binding_id: Uuid,
    max_steps: i32,
    deadline: DateTime<Utc>,
    now: DateTime<Utc>,
}

pub(super) async fn retire_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    reason: Retirement,
) -> AppResult<()> {
    let scope = fence.scope;
    let run = sqlx::query_as::<_, Snapshot>("SELECT binding_id,max_steps,deadline,clock_timestamp() AS now FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut *db).await?;
    let job = sqlx::query_as::<_, LeaseJob>("SELECT status,retry_count,attempt_ordinal,max_retries,worker_id,execution_generation,lock_expires_at,execution.step_id FROM background_tasks AS job JOIN workflow_executions AS execution ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id WHERE job.company_id=$1 AND job.id=$2")
        .bind(scope.company.as_uuid()).bind(scope.job.0).fetch_one(&mut *db).await?;
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let graph = binding.bundle().compiled().graph();
    let step = StepId::parse(job.step_id.clone()).map_err(|_| invalid())?;
    let definition = graph.definition().steps.get(&step).ok_or_else(invalid)?;
    let mut report = report(&reason, definition.step_type.as_str())?;
    let token_gate = token_budget::progression_on(db, scope).await?;
    let hard_limit = matches!(
        reason,
        Retirement::BudgetExhausted | Retirement::Interrupted(LeaseReleaseCause::ActivationLimit)
    );
    if let Some(code) = token_gate.failure_code()
        && !report.failure.fails_run()
        && (!hard_limit || matches!(token_gate, token_budget::Progression::Refused(_)))
    {
        report.failure = StepFailure::new(
            if token_gate == token_budget::Progression::AwaitingAllowance {
                FailureClass::Retryable
            } else {
                FailureClass::Terminal
            },
            FailureCode::parse(code).map_err(|_| invalid())?,
            None,
        )
        .map_err(|_| invalid())?;
    }
    // One DB predicate owns historical action scheduling for Rust retirement,
    // deferred SQL retirement, and operator reopen. It never grants provider I/O.
    let action_safe: Option<bool> = sqlx::query_scalar("SELECT workflow_action_retry_safe($1,$2)")
        .bind(scope.company.as_uuid())
        .bind(scope.execution.as_uuid())
        .fetch_one(&mut *db)
        .await?;
    if matches!(
        reason,
        Retirement::Interrupted(LeaseReleaseCause::AuthorityDeferred(_))
    ) && crate::application::workflow::registry::ModelStep::of(definition.step_type.as_str())
        .is_some()
    {
        // This path is reached only when the protected park could not prove an
        // unentered model or an exact final checkpoint. It cannot grant retry.
        report.safety = RetrySafety::EffectOutcomeUnknown;
    } else if let Some(safe) = action_safe {
        report.safety = if safe {
            RetrySafety::SafeToRetry
        } else {
            RetrySafety::EffectOutcomeUnknown
        };
    }
    let decision = recovery_decision(&job, &run, &report, &reason)?;
    close_attempt(db, fence, &report, &reason).await?;
    let routed = if decision == RecoveryDecision::FinalError
        && token_gate == token_budget::Progression::Open
    {
        route_failure(db, scope, &run, graph, &step, &report.failure).await?
    } else {
        false
    };
    if !routed {
        settle_run(db, scope, decision).await?;
    }
    finish_job(db, fence, decision, &reason).await?;
    record_retirement_on(
        db,
        scope,
        decision,
        (!routed).then_some(report.failure.code()),
    )
    .await
}

async fn record_retirement_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: RecoveryDecision,
    failure: Option<&FailureCode>,
) -> AppResult<()> {
    let Some(code) = failure else {
        return Ok(());
    };
    if decision == RecoveryDecision::Reconcile {
        action_uncertainty::record(db, scope.company, scope.run, Some(scope.execution), code)
            .await?;
    } else if matches!(
        decision,
        RecoveryDecision::FinalError | RecoveryDecision::FailRun(_)
    ) {
        // The actual attempt and failed job now prove the sealed terminal cause.
        // Box notification bookkeeping off the lease-worker debug stack.
        Box::pin(escalations::run_failed_on(db, scope, code)).await?;
    }
    Ok(())
}

/// Classify from the frozen step kind, then let retirement's native action predicate
/// override safety when an earlier effect marker exists. A refusal proves no effect outcome.
pub(super) async fn classify_final_refusal_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    refusal: channel_reply_refusal::ReleaseRefusal,
) -> AppResult<WorkflowFailure> {
    let binding_id: Uuid =
        sqlx::query_scalar("SELECT binding_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_one(&mut *db)
            .await?;
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let step: String = sqlx::query_scalar(
        "SELECT step_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(db)
    .await?;
    let step = StepId::parse(step).map_err(|_| invalid())?;
    let definition = binding
        .bundle()
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&step)
        .ok_or_else(invalid)?;
    let mut classified = report(
        &Retirement::Interrupted(LeaseReleaseCause::InvalidResult),
        definition.step_type.as_str(),
    )?;
    classified.failure = refusal.step_failure();
    Ok(classified)
}

fn recovery_decision(
    job: &LeaseJob,
    run: &Snapshot,
    report: &WorkflowFailure,
    reason: &Retirement,
) -> AppResult<RecoveryDecision> {
    let attempts = AttemptBudget::new(
        u32::try_from(job.retry_count.checked_add(1).ok_or_else(invalid)?)
            .map_err(|_| invalid())?,
        u32::try_from(job.max_retries).map_err(|_| invalid())?,
    )
    .map_err(|_| invalid())?;
    Ok(RecoveryPolicy::default().decide(
        &report.failure,
        report.safety,
        RecoverySnapshot {
            attempts,
            work_budget: if matches!(reason, Retirement::BudgetExhausted) {
                RetryEligibility::Exhausted
            } else {
                RetryEligibility::Available
            },
            now: run.now,
            deadline: run.deadline,
        },
    ))
}

fn report(reason: &Retirement, kind: &str) -> AppResult<WorkflowFailure> {
    if let Retirement::Interrupted(LeaseReleaseCause::Classified(report)) = reason {
        return Ok(report.clone());
    }
    // Effect-free kinds cannot dispatch an effect, and action-owned kinds dispatch only
    // after a committed marker, so without a marker nothing was sent (the shared SQL
    // predicate overrides this default whenever a marker exists). Every other interrupted
    // handler is ambiguous until its owning subsystem reconciles it. Refusing new work
    // does not prove that earlier charged effects are safe.
    let safety = if crate::application::workflow::actions::retry_safe_without_marker(kind) {
        RetrySafety::SafeToRetry
    } else {
        RetrySafety::EffectOutcomeUnknown
    };
    let (class, code) = match reason {
        Retirement::BudgetExhausted => (FailureClass::Terminal, "workflow.root_budget_exhausted"),
        Retirement::Expired => (FailureClass::Retryable, "workflow.lease_expired"),
        Retirement::Interrupted(LeaseReleaseCause::ActivationLimit) => {
            (FailureClass::Terminal, "workflow.activation_limit")
        }
        Retirement::Interrupted(LeaseReleaseCause::InvalidResult) => {
            (FailureClass::Terminal, "workflow.invalid_result")
        }
        Retirement::Interrupted(LeaseReleaseCause::Deadline) => {
            (FailureClass::Retryable, "workflow.operation_deadline")
        }
        Retirement::Interrupted(_) => (FailureClass::Retryable, "workflow.interrupted"),
    };
    Ok(WorkflowFailure {
        failure: StepFailure::new(
            class,
            FailureCode::parse(code).map_err(|_| invalid())?,
            None,
        )
        .map_err(|_| invalid())?,
        safety,
    })
}

async fn close_attempt(
    db: &mut PgConnection,
    fence: WorkflowFence,
    report: &WorkflowFailure,
    reason: &Retirement,
) -> AppResult<()> {
    let refusal = report.failure.knowledge_refusal();
    let closed = sqlx::query(
        "UPDATE task_attempts SET status='failed', finished_at=clock_timestamp(), \
             workflow_failure_class=$5, workflow_failure_code=$6, workflow_retry_safety=$7, \
             workflow_retirement=$8, stop_reason=$9, knowledge_content_level=$10, knowledge_destination_level=$11 \
         WHERE task_id=$1 AND attempt_number=$2 AND execution_generation=$3 AND worker_id=$4 AND status='processing'")
        .bind(fence.scope.job.0).bind(fence.attempt.0).bind(fence.generation.0).bind(fence.worker.0)
        .bind(match report.failure.class() { FailureClass::Retryable => "retryable", FailureClass::Terminal => "terminal" })
        .bind(report.failure.code().as_str()).bind(match report.safety {
            RetrySafety::SafeToRetry | RetrySafety::SafeToRetryAfter(_) => "safe",
            RetrySafety::EffectOutcomeUnknown => "unknown"
        })
        .bind(if matches!(reason,Retirement::Expired) { "expired" } else { "live" })
        .bind(match reason { Retirement::Expired | Retirement::Interrupted(LeaseReleaseCause::LeaseLost) => Some("lease_lost"), Retirement::Interrupted(LeaseReleaseCause::Deadline) => Some("timed_out"), _ => None })
        .bind(refusal.map(|levels| levels.content.as_i16()))
        .bind(refusal.map(|levels| levels.destination.as_i16()))
        .execute(db).await?;
    if closed.rows_affected() != 1 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) async fn settle_run(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: RecoveryDecision,
) -> AppResult<()> {
    let (state, wait) = match decision {
        RecoveryDecision::RetryAt(_) => ("running", None),
        RecoveryDecision::Reconcile => ("waiting", Some("reconciliation")),
        _ => ("failed", None),
    };
    sqlx::query("UPDATE workflow_runs SET state=$3,waiting_reason=$4,terminal_execution_id=CASE WHEN $3='failed' THEN $5 ELSE NULL END WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(state).bind(wait).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    // Attempt identity makes each debit independently observable without duplicating the ledger.
    sqlx::query("INSERT INTO workflow_run_events(company_id,run_id,sequence,event_kind,actor_id,execution_id) SELECT company_id,id,(SELECT COALESCE(MAX(sequence),0)+1 FROM workflow_run_events WHERE company_id=$1 AND run_id=$2), 'attempt_failed:' || (SELECT attempt_ordinal FROM background_tasks WHERE id=$4),actor_id,$3 FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(scope.job.0).execute(db).await?;
    Ok(())
}

async fn finish_job(
    db: &mut PgConnection,
    fence: WorkflowFence,
    decision: RecoveryDecision,
    reason: &Retirement,
) -> AppResult<()> {
    let retry_at = match decision {
        RecoveryDecision::RetryAt(at) => Some(at),
        _ => None,
    };
    let changed = sqlx::query("UPDATE background_tasks SET status=$8,retry_count=retry_count+1,run_at=COALESCE($9,run_at),worker_id=NULL,execution_generation=NULL,locked_at=NULL,lock_expires_at=NULL,updated_at=clock_timestamp() WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3  AND status='processing' AND execution_generation=$4 AND worker_id=$5 AND attempt_ordinal=$6 AND ($7 OR lock_expires_at>clock_timestamp())")
        .bind(fence.scope.company.as_uuid()).bind(fence.scope.job.0).bind(fence.scope.execution.as_uuid()).bind(fence.generation.0).bind(fence.worker.0).bind(fence.attempt.0)
        .bind(matches!(reason,Retirement::Expired)).bind(if retry_at.is_some(){"pending"}else{"failed"}).bind(retry_at).execute(db).await?;
    if changed.rows_affected() != 1 {
        // Rolled back by the caller: the fence moved on or its lease is no longer live.
        return Err(super::persistence_bound::refused("lease retirement"));
    }
    Ok(())
}

async fn route_failure(
    db: &mut PgConnection,
    scope: ActivationRequest,
    run: &Snapshot,
    graph: &crate::domain::workflow::ValidatedWorkflow,
    step: &StepId,
    failure: &StepFailure,
) -> AppResult<bool> {
    let outcome = StepOutcome::Failed(failure.clone());
    let target = match resolve_outcome(graph, step, &outcome, RetryEligibility::Exhausted, run.now)
        .map_err(|_| invalid())?
    {
        EngineDisposition::Terminal { target, .. } => target.cloned(),
        _ => return Err(invalid()),
    };
    if target
        .as_ref()
        .is_some_and(|target| *target != TransitionTarget::End)
    {
        let protected: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_runs
             WHERE (company_id,id)=($1,$2) AND meta_financial_scope IS NOT NULL)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_one(&mut *db)
        .await?;
        if protected {
            return Ok(false);
        }
    }
    Ok(if let Some(target) = target {
        let activation = activation::activate_on(db, scope)
            .await?
            .ok_or_else(invalid)?;
        // A final-error branch cannot manufacture an activation beyond the run allowance.
        if target == TransitionTarget::End
            || activation.ordinal < u64::try_from(run.max_steps).map_err(|_| invalid())?
        {
            let failed_end = target == TransitionTarget::End;
            let completion = PureCompletion {
                response_disposition: ResponseDisposition::Automatic,
                output: serde_json::Value::Null,
                route: RouteSelection::FinalError,
                state: if failed_end {
                    RunState::Failed
                } else {
                    RunState::Running
                },
                target,
            };
            batch_commit::complete(
                db,
                None,
                scope,
                batch_commit::CompletedStep {
                    activated: &activation,
                    graph,
                },
                &completion,
                run.max_steps,
                completion_job::CompletionOwner::Recovered,
                None,
            )
            .await?;
            if failed_end {
                // Authored final_error: $end routes bypass escalations::run_failed_on so the
                // escalation ladder stays suppressed, but the thread still gets its failure note.
                // Box off the recovery async stack to keep the 2 MiB thread-stack budget.
                Box::pin(super::run_failure_note::file_on(db, scope, failure.code())).await?;
                super::learning_signals::capture_run_failure_on(db, scope, failure.code().as_str())
                    .await?;
            }
            true
        } else {
            false
        }
    } else {
        false
    })
}

/// Pending deterministic failures reuse the exact same final-error decision and writer.
pub(super) async fn route_pending_failure(
    db: &mut PgConnection,
    scope: ActivationRequest,
    failure_code: &FailureCode,
) -> AppResult<bool> {
    let run=sqlx::query_as::<_,Snapshot>("SELECT binding_id,max_steps,deadline,clock_timestamp() AS now FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut *db).await?;
    if run.deadline <= run.now {
        return Ok(false);
    }
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let step: String = sqlx::query_scalar(
        "SELECT step_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    let step = StepId::parse(step).map_err(|_| invalid())?;
    let failure = StepFailure::new(FailureClass::Terminal, failure_code.clone(), None)
        .map_err(|_| invalid())?;
    route_failure(
        db,
        scope,
        &run,
        binding.bundle().compiled().graph(),
        &step,
        &failure,
    )
    .await
}

/// A parked step's Terminal failure: a message step whose receipt failed (04.11-D2 §4.4) or a
/// decision past its deadline (05-D2 §7.3). The same final-error decision and writer as
/// retirement, never a resend and no retry budget. The caller has settled the wait and returned
/// the run to running; this takes the frozen `final_error` route (output `null`) or fails the
/// run with `terminal_execution_id`, then closes the parked job as a final error does.
pub(super) async fn route_parked_failure(
    db: &mut PgConnection,
    scope: ActivationRequest,
    failure: &StepFailure,
) -> AppResult<bool> {
    let run=sqlx::query_as::<_,Snapshot>("SELECT binding_id,max_steps,deadline,clock_timestamp() AS now FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut *db).await?;
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let step: String = sqlx::query_scalar(
        "SELECT step_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    let step = StepId::parse(step).map_err(|_| invalid())?;
    let routed = route_failure(
        db,
        scope,
        &run,
        binding.bundle().compiled().graph(),
        &step,
        failure,
    )
    .await?;
    if !routed {
        sqlx::query("UPDATE workflow_runs SET state='failed',waiting_reason=NULL,terminal_execution_id=$3 WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    }
    let closed = sqlx::query("UPDATE background_tasks SET status='failed',updated_at=clock_timestamp() WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3  AND status='completed'")
        .bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    if closed.rows_affected() != 1 {
        return Err(invalid());
    }
    Ok(routed)
}
