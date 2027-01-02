use super::*;
use crate::application::workflow::message::MessageOrigin;
use message::receipts::wait_origin_on;

#[path = "wait_account_hints.rs"]
pub(super) mod account_hints;
use crate::application::workflow::{activation::*, batch::PureCompletion, completion::*, waits::*};
use serde_json::{Value, json};

pub(super) async fn resume_on(
    db: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
    authority: &super::meta_financial::ActivationAuthority,
) -> AppResult<WaitProgress> {
    waits::bounds_on(db).await?;
    local_agents::prelock_wait_on(db, scope).await?;
    // Keep account planning/observations behind a boxed seam on the stock test stack.
    let accounts = Box::pin(account_hints::prelock_on(db, scope)).await?;
    if maintenance::expire_on(db, scope).await? {
        return Ok(WaitProgress::Expired(CommitDisposition::Committed));
    }
    if maintenance::revoke_meeting_on(db, scope).await? {
        return Ok(WaitProgress::Refused);
    }
    let Some(run) = waits::lock(db, scope, waits::LockPurpose::Transition).await? else {
        return Ok(WaitProgress::Refused);
    };
    let Some(wait) = waits::row(db, scope, waits::WaitSelection::Execution).await? else {
        return Ok(WaitProgress::Refused);
    };
    if matches!(wait.state.as_str(), "waiting" | "completed")
        && !Box::pin(authority.permits_on(db, scope)).await?
    {
        if wait.state == "waiting"
            && (run.state != "waiting" || wait.deadline <= waits::now(db).await?)
        {
            return expire(db, scope, &run.state).await;
        }
        return Ok(WaitProgress::Pending);
    }
    match wait.state.as_str() {
        "completed" => {
            // A failed child, like a failed receipt, completes its wait through the final-error
            // writer, so its execution may have no saved success.
            return saved(
                db,
                scope,
                CommitDisposition::Replayed,
                matches!(wait.reason.as_str(), "effect" | "child_run"),
            )
            .await;
        }
        "cancelled" => return Ok(WaitProgress::Refused),
        "expired" => return Ok(WaitProgress::Expired(CommitDisposition::Replayed)),
        "failed" => {
            return Ok(WaitProgress::Failed {
                disposition: CommitDisposition::Replayed,
                reason: match wait.failure_code.as_deref() {
                    Some("activation_limit") => WaitFailureReason::ActivationLimit,
                    Some("invalid_output") => WaitFailureReason::InvalidOutput,
                    Some("evidence_conflict") => WaitFailureReason::EvidenceConflict,
                    Some("root_budget_exhausted") => WaitFailureReason::RootBudgetExhausted,
                    Some("recipient_gone") => WaitFailureReason::RecipientGone,
                    _ => return Err(invalid()),
                },
            });
        }
        "waiting" => {}
        _ => return Err(invalid()),
    }
    // Keep the wait continuation behind a boxed seam rather than growing the worker frame.
    Box::pin(resume_waiting(
        db, app_domain, scope, run, wait, accounts, notices,
    ))
    .await
}

pub(super) async fn prelock_card_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    users: [Uuid; 2],
    event: &WorkflowEvent,
) -> AppResult<account_hints::Accounts> {
    account_hints::prelock_card_on(db, scope, users, event).await
}

pub(super) async fn resume_card_on(
    db: &mut Transaction<'_, Postgres>,
    app_domain: &str,
    scope: ActivationRequest,
    run: waits::WaitRun,
    wait: waits::WaitRow,
    accounts: account_hints::Accounts,
    notices: &crate::application::workflow::decisions::DecisionNotices,
) -> AppResult<WaitProgress> {
    Box::pin(resume_waiting(
        db,
        Some(app_domain),
        scope,
        run,
        wait,
        accounts,
        Some(notices),
    ))
    .await
}

async fn resume_waiting(
    db: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: waits::WaitRun,
    wait: waits::WaitRow,
    accounts: account_hints::Accounts,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
) -> AppResult<WaitProgress> {
    Box::pin(account_hints::ensure_wait_on(
        db, scope, &run, &wait, accounts,
    ))
    .await?;
    let now = waits::now(db).await?;
    if run.deadline <= now && maintenance::expire_on(db, scope).await? {
        return Ok(WaitProgress::Expired(CommitDisposition::Committed));
    }
    // An event recorded at or before an event wait's deadline still completes it, even when this
    // resume runs after the deadline; only a wait with no such event expires (p08 D1.5.6).
    let event_due = wait.reason == "event" && wait.deadline <= now;
    let timely_event = if event_due {
        Box::pin(account_hints::event_on(
            db,
            scope,
            &wait,
            Some(wait.deadline),
            waits::WaitRead::Lock,
        ))
        .await?
    } else {
        None
    };
    if run.state != "waiting" || (event_due && timely_event.is_none()) {
        return expire(db, scope, &run.state).await;
    }
    if wait.reason == "agent_turn" {
        return Box::pin(agent_history::turn_waits::resume_on(db, scope, wait.id)).await;
    }
    if wait.reason == "child_run" {
        // Box the child continuation: it may start the next round's child (07-D1 §D1.4).
        let purpose = if accounts == account_hints::Accounts::Company
            && channel_reply_completion::pending_reply_on(db, scope).await?
        {
            child_waits::ResumePurpose::WithoutReplyAccounts
        } else {
            child_waits::ResumePurpose::Continue
        };
        return Box::pin(child_waits::resume_on(
            db, app_domain, scope, run, wait.id, purpose, notices,
        ))
        .await;
    }
    if wait.reason == "decision" {
        // Submission settles a decision in its own command; a worker only times it out.
        if wait.deadline > now {
            return Ok(WaitProgress::Pending);
        }
        return Box::pin(decision_timed_out(db, scope, wait.id)).await;
    }
    // Box the existing receipt/event continuation rather than stacking another large future.
    Box::pin(resume_ready(
        db,
        app_domain,
        scope,
        ReadyWait {
            run,
            wait,
            accounts,
            now,
            event_due,
            timely_event,
        },
        notices,
    ))
    .await
}

struct ReadyWait {
    run: waits::WaitRun,
    wait: waits::WaitRow,
    accounts: account_hints::Accounts,
    now: chrono::DateTime<chrono::Utc>,
    event_due: bool,
    timely_event: Option<ReceivedEvent>,
}

async fn resume_ready(
    db: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    ready: ReadyWait,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
) -> AppResult<WaitProgress> {
    let ReadyWait {
        run,
        wait,
        accounts,
        now,
        event_due,
        timely_event,
    } = ready;
    let memory = if wait.reason == "effect" {
        memory_steps::effect_resume_on(db, scope, wait.id).await?
    } else {
        None
    };
    let wake = if let Some(memory) = memory {
        // A memory.save parked on its delivery intent (phase 05 E8).
        match memory {
            memory_steps::MemoryResume::Pending => return Ok(WaitProgress::Pending),
            memory_steps::MemoryResume::Failed(outcome) => {
                return Box::pin(memory_effect_failed(db, scope, wait.id, &outcome)).await;
            }
            memory_steps::MemoryResume::Delivered(output) => Wake::Effect(output),
        }
    } else if wait.reason == "effect" {
        if let Some(progress) = local_agents::resume_on(db, scope, wait.id).await? {
            return Ok(progress);
        }
        // Explicit, before the generic event lookup (04.11-D2 §4.4, D4 §M).
        match message::receipts::effect_resume_on(db, scope, wait.id).await? {
            message::receipts::EffectResume::Pending => return Ok(WaitProgress::Pending),
            message::receipts::EffectResume::Conflicted => {
                return Ok(WaitProgress::Failed {
                    disposition: CommitDisposition::Committed,
                    reason: WaitFailureReason::EvidenceConflict,
                });
            }
            // A saved model tool call's settled delivery (accepted or failed) is received
            // truth for the agent, not this step's result: continue the parked agent job.
            message::receipts::EffectResume::Failed
            | message::receipts::EffectResume::Accepted(_)
                if wait_origin_on(db, scope, wait.id, MessageOrigin::ModelTool).await? =>
            {
                return Box::pin(continue_delivery(db, scope, wait.id)).await;
            }
            message::receipts::EffectResume::Failed => {
                return Box::pin(effect_failed(db, scope)).await;
            }
            message::receipts::EffectResume::Accepted(result) => Wake::Effect(result),
        }
    } else if wait.reason == "timer" {
        if wait.deadline > now {
            return Ok(WaitProgress::Pending);
        }
        Wake::Timer
    } else {
        // Run-scoped: the oldest unconsumed event with this name and correlation, whenever it
        // arrived (05-D2 §11). Decision waits have no name, so they never match.
        // Past the deadline only an event recorded in time may complete it (checked above).
        let event = if event_due {
            timely_event
        } else {
            Box::pin(account_hints::event_on(
                db,
                scope,
                &wait,
                None,
                waits::WaitRead::Lock,
            ))
            .await?
        };
        let Some(event) = event else {
            return Ok(WaitProgress::Pending);
        };
        Wake::Event(event)
    };
    // Box the transactional continuation to keep the debug async stack shallow.
    Box::pin(advance(db, app_domain, scope, run, wake, accounts, notices)).await
}

/// Complete the exact delivery wait and reopen the agent job it parked (continuation
/// debit only). The agent replays its saved call and reads the receipt; the step itself is
/// not completed here. The SQL reopen guard requires this action's marker attempt.
pub(super) async fn continue_delivery(
    db: &mut PgConnection,
    scope: ActivationRequest,
    wait: Uuid,
) -> AppResult<WaitProgress> {
    let settled = sqlx::query("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND reason='effect' AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait).execute(&mut *db).await?;
    if settled.rows_affected() != 1 {
        return Err(invalid());
    }
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2 AND state='waiting' AND waiting_reason='effect'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    decisions::approvals::reopen_job(db, scope).await?;
    waits::audit_wait(db, scope, wait, "wait_completed").await?;
    Ok(WaitProgress::Continued)
}

/// What woke the wait: its timer, its event, or its message action's accepted receipt.
enum Wake {
    Timer,
    Event(ReceivedEvent),
    Effect(Value),
}

/// A decision past its own deadline (before the run's): Terminal `decision.timed_out` takes the
/// declared `error` route, whose successor receives `null`, or fails the run with
/// `terminal_execution_id` set. The code stays durable as the audit event kind (05-D2 §4.3).
async fn decision_timed_out(
    db: &mut PgConnection,
    scope: ActivationRequest,
    wait: Uuid,
) -> AppResult<WaitProgress> {
    sqlx::query("UPDATE workflow_waits SET state='expired',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait).execute(&mut *db).await?;
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    let token: Option<Uuid> = sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE company_id=$1 AND wait_id=$2 AND subject_kind='token_allowance'")
        .bind(scope.company.as_uuid()).bind(wait).fetch_optional(&mut *db).await?;
    if let Some(token) = token {
        decisions::tokens::fail(
            db,
            scope,
            crate::application::workflow::decisions::DecisionId(token),
            "token_allowance_expired",
        )
        .await?;
        return Ok(WaitProgress::Expired(CommitDisposition::Committed));
    }
    let approval: Option<Uuid> = sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE company_id=$1 AND wait_id=$2 AND subject_kind='action_approval'")
        .bind(scope.company.as_uuid()).bind(wait).fetch_optional(&mut *db).await?;
    if let Some(approval) = approval {
        decisions::approvals::fail(
            db,
            scope,
            crate::application::workflow::decisions::DecisionId(approval),
            "approval_expired",
        )
        .await?;
        return Ok(WaitProgress::Expired(CommitDisposition::Committed));
    }
    waits::audit(db, scope, DECISION_TIMED_OUT).await?;
    let failure = crate::domain::workflow::StepFailure::new(
        crate::domain::workflow::FailureClass::Terminal,
        crate::domain::workflow::FailureCode::parse(DECISION_TIMED_OUT).map_err(|_| invalid())?,
        None,
    )
    .map_err(|_| invalid())?;
    if !recovery::route_parked_failure(db, scope, &failure).await? {
        Box::pin(escalations::run_failed_on(db, scope, failure.code())).await?;
    }
    Ok(WaitProgress::Expired(CommitDisposition::Committed))
}
pub(super) const DECISION_TIMED_OUT: &str = "decision.timed_out";

/// A failed message receipt: the wait completes and the failure takes the shared final-error
/// writer with Terminal `message.delivery_failed`; nothing resends (04.11-D2 §4.4).
async fn effect_failed(db: &mut PgConnection, scope: ActivationRequest) -> AppResult<WaitProgress> {
    sqlx::query("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    let failure = crate::application::workflow::message::message_delivery_failed().failure;
    let routed = recovery::route_parked_failure(db, scope, &failure).await?;
    waits::audit(db, scope, "message_delivery_failed").await?;
    if !routed {
        Box::pin(escalations::run_failed_on(db, scope, failure.code())).await?;
    }
    saved(db, scope, CommitDisposition::Committed, true).await
}

/// A terminal memory intent fails its step with the intent's outcome (E2, E8).
async fn memory_effect_failed(
    db: &mut PgConnection,
    scope: ActivationRequest,
    wait: Uuid,
    outcome: &str,
) -> AppResult<WaitProgress> {
    let settled = sqlx::query("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND reason='effect' AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait).execute(&mut *db).await?;
    if settled.rows_affected() != 1 {
        return Err(invalid());
    }
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    let failure = crate::application::workflow::memory::save_failed(outcome).failure;
    let routed = recovery::route_parked_failure(db, scope, &failure).await?;
    waits::audit(db, scope, "memory_delivery_failed").await?;
    if !routed {
        Box::pin(escalations::run_failed_on(db, scope, failure.code())).await?;
    }
    saved(db, scope, CommitDisposition::Committed, true).await
}

async fn advance(
    db: &mut PgConnection,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: waits::WaitRun,
    wake: Wake,
    accounts: account_hints::Accounts,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
) -> AppResult<WaitProgress> {
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let activation = activation::activate_on(db, scope)
        .await?
        .ok_or_else(invalid)?;
    let (prepared, event) = account_hints::prepare_wake(binding.bundle(), &activation, wake);
    let completion = match prepared {
        Ok(completion) => completion,
        Err(AppError::BadRequest(_)) => {
            return fail(db, scope, WaitFailureReason::InvalidOutput).await;
        }
        Err(error) => return Err(error),
    };
    Box::pin(account_hints::ensure_completion_on(
        db,
        scope,
        accounts,
        &completion,
        &activation,
        run.max_steps,
    ))
    .await?;
    let step = batch_commit::CompletedStep {
        activated: &activation,
        graph: binding.bundle().compiled().graph(),
    };
    commit_wake(
        db, app_domain, scope, &run, step, completion, event, notices,
    )
    .await
}

pub(super) fn activation_limited(
    ordinal: u64,
    completion: &PureCompletion,
    max_steps: i32,
) -> AppResult<bool> {
    let max_steps = u64::try_from(max_steps).map_err(|_| invalid())?;
    Ok(ordinal > max_steps
        || (ordinal >= max_steps && matches!(completion.target, TransitionTarget::Step(_))))
}

/// Complete the parked step with its wake output: the activation limit, the consumed event (if
/// any), the settled wait and the shared progression writer, in the caller's transaction.
#[allow(clippy::too_many_arguments)]
pub(super) async fn commit_wake(
    db: &mut PgConnection,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: &waits::WaitRun,
    step: batch_commit::CompletedStep<'_>,
    completion: crate::application::workflow::batch::PureCompletion,
    event: Option<Uuid>,
    notices: Option<&crate::application::workflow::decisions::DecisionNotices>,
) -> AppResult<WaitProgress> {
    let activation = step.activated;
    if activation_limited(activation.ordinal, &completion, run.max_steps)? {
        return fail(db, scope, WaitFailureReason::ActivationLimit).await;
    }
    if let Some(event) = event {
        let consumed = sqlx::query("UPDATE workflow_wait_events SET consumed_execution_id=$3 WHERE company_id=$1 AND run_id=$2 AND id=$4 AND consumed_execution_id IS NULL")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(event).execute(&mut *db).await?;
        if consumed.rows_affected() != 1 {
            return Err(invalid());
        }
    }
    let source_wait: Uuid = sqlx::query_scalar("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp(),consumed_event_id=$4 WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND state='waiting' RETURNING id")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(event).fetch_one(&mut *db).await?;
    message::questions::close_on(db, scope).await?;
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    let successor = batch_commit::complete(
        db,
        app_domain,
        scope,
        step,
        &completion,
        run.max_steps,
        completion_job::CompletionOwner::Parked(WaitId::new(source_wait)),
        notices,
    )
    .await?;
    if matches!(successor, batch_commit::CompletionProgress::Refused) {
        return Ok(WaitProgress::Failed {
            disposition: CommitDisposition::Committed,
            reason: WaitFailureReason::InvalidOutput,
        });
    }
    let batch_commit::CompletionProgress::Advanced(successor) = successor else {
        return Ok(WaitProgress::Pending);
    };
    Ok(WaitProgress::Completed(Box::new(CommittedWorkflowStep {
        disposition: CommitDisposition::Committed,
        response_disposition: completion.response_disposition,
        output: completion.output,
        route: completion.route,
        target: completion.target,
        successor,
    })))
}
#[derive(sqlx::FromRow)]
struct ReceivedEvent {
    id: Uuid,
    payload: Value,
}
async fn expire(
    db: &mut PgConnection,
    scope: ActivationRequest,
    run_state: &str,
) -> AppResult<WaitProgress> {
    sqlx::query("UPDATE workflow_waits SET state='expired',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    message::questions::close_on(db, scope).await?;
    if run_state == "waiting" {
        sqlx::query("UPDATE workflow_runs SET state='failed',waiting_reason=NULL,terminal_execution_id=$3 WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    }
    waits::audit(db, scope, "wait_expired").await?;
    if run_state == "waiting" {
        let reason = crate::domain::workflow::FailureCode::parse("workflow.wait_deadline")
            .map_err(|_| invalid())?;
        Box::pin(escalations::run_failed_on(db, scope, &reason)).await?;
    }
    Ok(WaitProgress::Expired(CommitDisposition::Committed))
}
#[derive(sqlx::FromRow)]
struct SavedResult {
    response_disposition: String,
    committed_output: Value,
    committed_route: String,
    route_target: String,
    successor_execution_id: Option<Uuid>,
}
/// The saved completion of a completed wait. Only a message step's failed receipt completes its
/// wait through the final-error writer; with no declared route that failed the run instead.
pub(super) async fn saved(
    db: &mut PgConnection,
    scope: ActivationRequest,
    disposition: CommitDisposition,
    effect: bool,
) -> AppResult<WaitProgress> {
    let saved=sqlx::query_as::<_,SavedResult>("SELECT response_disposition,committed_output,committed_route,route_target,successor_execution_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3 AND completed_at IS NOT NULL AND committed_route IS NOT NULL")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).fetch_optional(&mut *db).await?;
    let Some(saved) = saved else {
        if channel_reply_proposals::existing_on(db, scope)
            .await?
            .is_some()
        {
            return Ok(WaitProgress::Pending);
        }
        if !effect {
            return Err(invalid());
        }
        return Ok(WaitProgress::Completed(Box::new(CommittedWorkflowStep {
            disposition,
            response_disposition: ResponseDisposition::Automatic,
            output: Value::Null,
            route: RouteSelection::FinalError,
            target: TransitionTarget::End,
            successor: None,
        })));
    };
    let target = if saved.route_target == "$end" {
        TransitionTarget::End
    } else {
        TransitionTarget::Step(StepId::parse(saved.route_target).map_err(|_| invalid())?)
    };
    let successor = if let Some(id) = saved.successor_execution_id {
        let job = sqlx::query_scalar(
            "SELECT id FROM background_tasks WHERE company_id=$1 AND workflow_execution_id=$2 ",
        )
        .bind(scope.company.as_uuid())
        .bind(id)
        .fetch_one(db)
        .await?;
        Some(ActivationRequest {
            execution: ExecutionId::new(id),
            job: WorkflowJobId(job),
            ..scope
        })
    } else {
        None
    };
    Ok(WaitProgress::Completed(Box::new(CommittedWorkflowStep {
        disposition,
        response_disposition: saved.response_disposition.parse().map_err(|_| invalid())?,
        output: saved.committed_output,
        route: saved_route(&saved.committed_route)?,
        target,
        successor,
    })))
}

/// Replay every committed route: `success`, `final_error` and a decision's `choice:<name>`.
pub(super) fn saved_route(route: &str) -> AppResult<RouteSelection> {
    Ok(match route {
        "success" => RouteSelection::Success,
        "final_error" => RouteSelection::FinalError,
        other => RouteSelection::Choice(
            crate::domain::workflow::ChoiceName::parse(
                other.strip_prefix("choice:").ok_or_else(invalid)?,
            )
            .map_err(|_| invalid())?,
        ),
    })
}

pub(super) async fn fail(
    db: &mut PgConnection,
    scope: ActivationRequest,
    reason: WaitFailureReason,
) -> AppResult<WaitProgress> {
    let code = match reason {
        WaitFailureReason::ActivationLimit => "activation_limit",
        WaitFailureReason::InvalidOutput => "invalid_output",
        WaitFailureReason::EvidenceConflict => "evidence_conflict",
        WaitFailureReason::RootBudgetExhausted => "root_budget_exhausted",
        WaitFailureReason::RecipientGone => "recipient_gone",
    };
    sqlx::query("UPDATE workflow_waits SET state='failed',failure_code=$4,settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(code).execute(&mut *db).await?;
    sqlx::query(
        "UPDATE workflow_runs SET state='failed',waiting_reason=NULL,terminal_execution_id=$3 WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .execute(&mut *db)
    .await?;
    waits::audit(db, scope, "wait_failed").await?;
    // A failed wait is never routed: an unhandled root failure starts the default ladder (D1.3).
    let cause = crate::domain::workflow::FailureCode::parse(format!("workflow.{code}").as_str())
        .map_err(|_| invalid())?;
    Box::pin(escalations::run_failed_on(db, scope, &cause)).await?;
    Ok(WaitProgress::Failed {
        disposition: CommitDisposition::Committed,
        reason,
    })
}
