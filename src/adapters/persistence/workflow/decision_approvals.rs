//! Protected-action subjects use the decision ledger, but never complete a business step.
use super::super::approval_accounts::PrincipalAccount;
use super::*;
use crate::application::workflow::actions::{
    ActionDispatchRequest, ActionRequest, ActionScope, ActionTarget, ApprovalSubject, FrozenAction,
};
use crate::application::workflow::lease::WorkflowFence;

pub(in crate::adapters::persistence::workflow) async fn approved(
    db: &mut PgConnection,
    scope: ActivationRequest,
    subject: &ApprovalSubject,
    operation_digest: &str,
) -> AppResult<Option<Uuid>> {
    if super::meta_financial::restricted_action_on(
        db,
        ActionScope {
            company: scope.company,
            run: scope.run,
            execution: scope.execution,
        },
        Some(scope.job),
    )
    .await?
    {
        return Ok(None);
    }
    Ok(sqlx::query_scalar("SELECT decision.id FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.subject_kind='action_approval' AND decision.action_invocation_id=$4 AND decision.argument_digest=$5 AND decision.operation_digest=$6 AND decision.choice='approve' AND wait.state='completed'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(subject.invocation.as_uuid()).bind(subject.argument_digest.as_str()).bind(operation_digest).fetch_optional(db).await?)
}

/// Only trusted integration authorization can identify a Google effect.
pub(in crate::adapters::persistence::workflow) fn google_write(action: &FrozenAction) -> bool {
    use crate::application::integrations::manifests::GoogleMcpTool;
    action
        .request()
        .context
        .integration
        .as_ref()
        .is_some_and(|authorization| {
            GoogleMcpTool::for_app(&authorization.app, action.operation_key().as_str())
                .is_ok_and(|tool| !tool.read_only())
        })
}

pub(in crate::adapters::persistence::workflow) async fn verify_google_decider(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
    action: &FrozenAction,
    decision: Uuid,
) -> AppResult<()> {
    let scope = request.fence.scope;
    let digest = hex_digest(&proposal(request.subject.invocation.as_uuid(), action))?;
    let Some((principal, approval)) = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT reviewer.principal_id, execution.frozen_inputs->'approval'
         FROM workflow_decisions AS decision
         JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id
         JOIN workflow_decision_reviewers AS reviewer ON reviewer.company_id=decision.company_id
              AND reviewer.decision_id=decision.id AND reviewer.principal_id=decision.submitted_by
         JOIN workflow_executions AS execution ON execution.company_id=decision.company_id
              AND execution.run_id=decision.run_id AND execution.id=decision.execution_id
         WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.id=$4
           AND decision.proposal_digest=$5 AND wait.deadline>clock_timestamp() AND wait.state='completed'",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(decision).bind(digest).fetch_optional(&mut *db).await? else {
        return Err(missing());
    };
    let (selectors, deadline) = reviewer_deadline(&approval)?;
    let selected = super::reviewer_resolution::resolve_on(db, scope, &selectors).await?;
    if deadline <= waits::now(db).await?
        || !selected.contains(&principal)
        || approvers_by(db, scope, &[principal], ApproverRule::Privileged)
            .await?
            .is_none()
    {
        return Err(missing());
    }
    Ok(())
}

pub(in crate::adapters::persistence::workflow) async fn approved_request(
    db: &mut PgConnection,
    request: &ActionRequest,
) -> AppResult<bool> {
    if super::meta_financial::restricted_action_on(db, request.scope, None).await? {
        return Ok(false);
    }
    let frozen = FrozenAction::restore(serde_json::to_value(request).map_err(|_| invalid())?)?;
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id JOIN workflow_action_intents AS intent ON intent.company_id=decision.company_id AND intent.id=decision.action_invocation_id WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.subject_kind='action_approval' AND decision.argument_digest=$4 AND decision.operation_digest=$5 AND decision.choice='approve' AND wait.state='completed' AND intent.operation=$6)")
        .bind(request.scope.company.as_uuid()).bind(request.scope.run.as_uuid()).bind(request.scope.execution.as_uuid()).bind(frozen.argument_digest().as_str()).bind(frozen.operation_digest().as_str()).bind(frozen.saved_operation()).fetch_one(db).await?)
}

#[derive(sqlx::FromRow)]
struct ParkHead {
    inputs: Value,
    step_id: String,
    deadline: DateTime<Utc>,
    remaining: bool,
}

/// A settled approval permits receipt reads, but never another attempt's remote entry.
pub(in crate::adapters::persistence::workflow) async fn consumed(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<bool> {
    if super::meta_financial::restricted_action_on(
        db,
        request.scope(),
        Some(request.fence.scope.job),
    )
    .await?
    {
        return Ok(false);
    }
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_action_dispatches WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND invocation_id=$4 AND current_policy->'approval_required'='true'::jsonb AND attempt_number<$5)")
        .bind(request.scope().company.as_uuid()).bind(request.scope().run.as_uuid())
        .bind(request.scope().execution.as_uuid()).bind(request.subject.invocation.as_uuid())
        .bind(request.fence.attempt.0).fetch_one(db).await?)
}

pub(in crate::adapters::persistence::workflow) async fn already_recorded_on(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<bool> {
    if super::meta_financial::restricted_action_on(
        db,
        request.scope(),
        Some(request.fence.scope.job),
    )
    .await?
    {
        return Ok(false);
    }
    let scope = request.fence.scope;
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_decisions WHERE company_id=$1 AND execution_id=$2 AND action_invocation_id=$3) OR EXISTS(SELECT 1 FROM workflow_action_dispatches WHERE company_id=$1 AND execution_id=$2 AND invocation_id=$3)")
        .bind(scope.company.as_uuid()).bind(scope.execution.as_uuid()).bind(request.subject.invocation.as_uuid()).fetch_one(db).await?)
}

pub(in crate::adapters::persistence::workflow) async fn park(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionDispatchRequest,
    action: &FrozenAction,
    notices: Option<&DecisionNotices>,
) -> AppResult<Option<WaitId>> {
    if super::meta_financial::restricted_action_on(
        tx,
        request.scope(),
        Some(request.fence.scope.job),
    )
    .await?
    {
        return Ok(None);
    }
    let Some(notices) = notices else {
        return Ok(None);
    };
    let scope = request.fence.scope;
    let head: ParkHead = sqlx::query_as("SELECT execution.frozen_inputs AS inputs,execution.step_id,run.deadline,(job.continuation_count<workflow_job_continuation_limit()) AS remaining FROM workflow_executions AS execution JOIN workflow_runs AS run ON run.company_id=execution.company_id AND run.id=execution.run_id JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id WHERE execution.company_id=$1 AND execution.id=$2 AND job.id=$3")
        .bind(scope.company.as_uuid()).bind(scope.execution.as_uuid()).bind(scope.job.0).fetch_one(&mut **tx).await?;
    let Some(config) = head.inputs.get("approval") else {
        return Ok(None);
    };
    let Ok((selectors, deadline)) = reviewer_deadline(config) else {
        return Ok(None);
    };
    let deadline = deadline.min(head.deadline);
    if !head.remaining || deadline <= waits::now(tx).await? {
        return Ok(None);
    }
    // One approval per immutable invocation; unrelated completed actions retain their history.
    if already_recorded_on(tx, request).await? {
        return Ok(None);
    }
    let principals = match super::reviewer_resolution::resolve_on(tx, scope, &selectors).await {
        Ok(principals) => principals,
        Err(AppError::BadRequest(_) | AppError::WorkflowRole(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let rule = if approves_as_actor(action) {
        ApproverRule::Member
    } else {
        ApproverRule::Privileged
    };
    let Some(reviewers) = approvers_by(tx, scope, &principals, rule).await? else {
        return Ok(None);
    };
    let context: NoticeContext = sqlx::query_as("SELECT run.company_id,version.title,company.name AS company_label,run.correlation_id FROM workflow_runs AS run JOIN workflow_versions AS version ON version.company_id=run.company_id AND version.workflow_id=run.workflow_id AND version.id=run.version_id JOIN companies AS company ON company.id=run.company_id WHERE run.company_id=$1 AND run.id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut **tx).await?;
    let (decision, wait) = (Uuid::new_v4(), Uuid::new_v4());
    let step = StepId::parse(head.step_id).map_err(|_| invalid())?;
    let composed = match compose_notices(notices, &reviewers, &context, &step, decision, deadline) {
        Ok(composed) => composed,
        Err(AppError::BadRequest(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let digest = hex_digest(&proposal(request.subject.invocation.as_uuid(), action))?;
    sqlx::query("INSERT INTO workflow_waits(company_id,run_id,execution_id,id,reason,deadline,notification_intent) VALUES($1,$2,$3,$4,'decision',$5,$6)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait).bind(deadline).bind(json!({"version":1,"kind":"wait_registered","wait_id":wait,"run_id":scope.run.as_uuid(),"execution_id":scope.execution.as_uuid()})).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO workflow_decisions(company_id,run_id,execution_id,id,wait_id,subject_kind,proposal_digest,action_invocation_id,argument_digest,operation_digest,job_id,parked_attempt_number) VALUES($1,$2,$3,$4,$5,'action_approval',$6,$7,$8,$9,$10,$11)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(decision).bind(wait).bind(digest).bind(request.subject.invocation.as_uuid()).bind(action.argument_digest().as_str()).bind(action.operation_digest().as_str()).bind(scope.job.0).bind(request.fence.attempt.0).execute(&mut **tx).await?;
    insert_reviewers(tx, scope.company, decision, &reviewers, &composed).await?;
    close_attempt(tx, request.fence).await?;
    audit(tx, scope, DecisionId(decision), "action_approval_opened").await?;
    Ok(Some(WaitId::new(wait)))
}

pub(in crate::adapters::persistence::workflow) async fn approvers(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principals: &[Uuid],
) -> AppResult<Option<Vec<Reviewer>>> {
    approvers_by(db, scope, principals, ApproverRule::Privileged).await
}

/// Who may approve a protected action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApproverRule {
    /// A company owner or admin: every protected action but `apply_blueprint`.
    Privileged,
    /// Any current member person: `apply_blueprint`, whose operations each recheck the
    /// approver's own authority, so no approver can do more than in the product (p05 D1.4).
    Member,
}

async fn approvers_by(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principals: &[Uuid],
    rule: ApproverRule,
) -> AppResult<Option<Vec<Reviewer>>> {
    let mut reviewers = Vec::with_capacity(principals.len());
    for principal in principals {
        let Some(reviewer) = eligible_reviewer(db, scope, *principal).await? else {
            return Ok(None);
        };
        let eligible: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM principals AS principal JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true JOIN companies AS company ON company.id=member.company_id WHERE member.company_id=$1 AND principal.id=$2 AND principal.kind='person' AND ($3 OR member.role IN ('admin','owner') OR company.user_id=member.user_id))")
            .bind(scope.company.as_uuid()).bind(principal).bind(rule == ApproverRule::Member).fetch_one(&mut *db).await?;
        if !eligible {
            return Ok(None);
        }
        reviewers.push(reviewer);
    }
    Ok(Some(reviewers))
}

/// The protected contract whose approver is the actor and whose rejection returns to the model
/// (plan 10 p05 D1.4–D1.5, keyed on the contract by F4): the trusted `apply_blueprint`.
pub(in crate::adapters::persistence::workflow) fn approves_as_actor(action: &FrozenAction) -> bool {
    use crate::application::workflow::provisioning::{APPLY_BLUEPRINT, PROVISIONING};
    matches!(&action.request().target,
        ActionTarget::Local { resource_kind, .. } if resource_kind.as_str() == PROVISIONING)
        && action.request().contract.contract.name.as_str() == APPLY_BLUEPRINT
}

/// The account of the person whose approval of this exact invocation settled, when they are
/// still a current member person (p05 D1.4); `None` otherwise.
pub(in crate::adapters::persistence::workflow) async fn approver_on(
    db: &mut PgConnection,
    scope: crate::application::workflow::actions::ActionScope,
    subject: &ApprovalSubject,
    operation_digest: &str,
) -> AppResult<Option<PrincipalAccount>> {
    if super::meta_financial::restricted_action_on(db, scope, None).await? {
        return Ok(None);
    }
    Ok(sqlx::query_as("SELECT principal.id AS principal_id,principal.user_id FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id JOIN principals AS principal ON principal.company_id=decision.company_id AND principal.id=decision.submitted_by AND principal.kind='person' JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.subject_kind='action_approval' AND decision.action_invocation_id=$4 AND decision.argument_digest=$5 AND decision.operation_digest=$6 AND decision.choice='approve' AND wait.state='completed'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(subject.invocation.as_uuid()).bind(subject.argument_digest.as_str()).bind(operation_digest).fetch_optional(db).await?)
}

/// The reviewer's feedback when this exact invocation's approval settled as a rejection.
pub(in crate::adapters::persistence::workflow) async fn rejected_on(
    db: &mut PgConnection,
    scope: crate::application::workflow::actions::ActionScope,
    subject: &ApprovalSubject,
    operation_digest: &str,
) -> AppResult<Option<String>> {
    if super::meta_financial::restricted_action_on(db, scope, None).await? {
        return Ok(None);
    }
    Ok(sqlx::query_scalar("SELECT decision.feedback FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.subject_kind='action_approval' AND decision.action_invocation_id=$4 AND decision.argument_digest=$5 AND decision.operation_digest=$6 AND decision.choice='reject' AND wait.state='completed'")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(subject.invocation.as_uuid()).bind(subject.argument_digest.as_str()).bind(operation_digest).fetch_optional(db).await?)
}

pub(in crate::adapters::persistence::workflow) fn proposal(
    invocation: Uuid,
    action: &FrozenAction,
) -> Value {
    let mut proposal = json!({"invocation":invocation,"operation":action.operation_key(),"target":action.request().target,
        "arguments":action.request().arguments,"argument_digest":action.argument_digest().as_str(),"operation_digest":action.operation_digest().as_str()});
    if let Some(proof) = action
        .request()
        .context
        .gmail
        .as_ref()
        .and_then(crate::application::workflow::gmail::ActionEvidence::reply)
    {
        proposal["gmail_reply"] = json!({
            "account":proof.account_label,
            "thread_id":proof.thread_id,
            "message_id":action.request().arguments["replyToMessageId"],
            "note":"Gmail may quote the original message in the saved reply draft.",
        });
    }
    if let Some(calendar) = action.request().context.calendar.as_ref()
        && calendar.guard.is_some()
    {
        proposal["calendar_booking"] = json!({"account":calendar.owner,"calendar":"Primary"});
    }
    if let Some(sheets) = action.request().context.sheets.as_ref() {
        let effect = match sheets.tool.as_str() {
            "get_spreadsheet" | "get_values" => "read",
            _ => "write",
        };
        proposal["sheets_target"] = json!({
            "company_id": action.request().scope.company.as_uuid(),
            "spreadsheet_name": sheets.spreadsheet_name.as_deref(),
            "spreadsheet_id": sheets.spreadsheet_id.as_str(),
            "tool": sheets.tool,
            "effect": effect,
            "approval_mode": "approval_required",
            "range": action.request().arguments.get("range").and_then(Value::as_str),
            "connection_revision": action
                .request()
                .context
                .integration
                .as_ref()
                .map(|auth| auth.connection_revision.get()),
            "policy_digest": sheets.policy_digest.as_str(),
            "policy_revision": action.request().contract.policy.policy_revision,
        });
    }
    proposal
}

pub(in crate::adapters::persistence::workflow) async fn close_attempt(
    db: &mut PgConnection,
    fence: WorkflowFence,
) -> AppResult<()> {
    let scope = fence.scope;
    let closed = sqlx::query("UPDATE task_attempts SET status='completed',stop_reason='approval_parked',finished_at=clock_timestamp() WHERE task_id=$1 AND attempt_number=$2 AND worker_id=$3 AND execution_generation=$4 AND status='processing'")
        .bind(scope.job.0).bind(fence.attempt.0).bind(fence.worker.0).bind(fence.generation.0).execute(&mut *db).await?;
    let job = sqlx::query("UPDATE background_tasks SET status='completed',updated_at=clock_timestamp(),worker_id=NULL,execution_generation=NULL,locked_at=NULL,lock_expires_at=NULL WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3  AND status='processing' AND worker_id=$4 AND execution_generation=$5 AND attempt_ordinal=$6 AND continuation_count<workflow_job_continuation_limit() AND lock_expires_at>clock_timestamp()")
        .bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid()).bind(fence.worker.0).bind(fence.generation.0).bind(fence.attempt.0).execute(&mut *db).await?;
    if closed.rows_affected() != 1 || job.rows_affected() != 1 {
        return Err(closed_error());
    }
    sqlx::query("UPDATE workflow_runs SET state='waiting',waiting_reason='decision' WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(db).await?;
    Ok(())
}
fn closed_error() -> AppError {
    AppError::Conflict("Approval park lost ownership".into())
}

/// Exact attempt history proves a park even if a fast reviewer already settled it.
pub(in crate::adapters::persistence::workflow) async fn parked(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<Option<WaitId>> {
    if super::meta_financial::restricted_action_on(
        db,
        request.scope(),
        Some(request.fence.scope.job),
    )
    .await?
    {
        return Ok(None);
    }
    let fence = request.fence;
    let wait: Option<Uuid> = sqlx::query_scalar("SELECT decision.wait_id FROM workflow_decisions AS decision JOIN task_attempts AS attempt ON attempt.task_id=decision.job_id AND attempt.attempt_number=decision.parked_attempt_number WHERE decision.job_id=$4 AND decision.parked_attempt_number=$5 AND decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.subject_kind='action_approval' AND decision.action_invocation_id=$8 AND decision.argument_digest=$9 AND attempt.worker_id=$6 AND attempt.execution_generation=$7 AND attempt.status='completed' AND attempt.stop_reason='approval_parked'")
        .bind(fence.scope.company.as_uuid()).bind(fence.scope.run.as_uuid()).bind(fence.scope.execution.as_uuid()).bind(fence.scope.job.0).bind(fence.attempt.0).bind(fence.worker.0).bind(fence.generation.0).bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str()).fetch_optional(db).await?;
    Ok(wait.map(WaitId::new))
}

pub(super) async fn view_proposal(
    db: &mut PgConnection,
    company: CompanyId,
    decision: DecisionId,
) -> AppResult<Value> {
    let (invocation, operation): (Uuid, Value) = sqlx::query_as("SELECT intent.id,intent.operation FROM workflow_decisions AS decision JOIN workflow_action_intents AS intent ON intent.company_id=decision.company_id AND intent.id=decision.action_invocation_id WHERE decision.company_id=$1 AND decision.id=$2")
        .bind(company.as_uuid()).bind(decision.0).fetch_one(&mut *db).await?;
    let mut view = proposal(invocation, &FrozenAction::restore(operation)?);
    // A call's final response returns to the calling agent rather than being mailed, so its
    // reviewer is told where approval sends it (AWC-P04-D1 D4).
    let call: Option<(Uuid, String, Option<Value>)> = sqlx::query_as(
        "SELECT call.run_id, proposal.closure, proposal.fields FROM workflow_action_intents AS intent \
         JOIN channel_reply_proposals AS proposal ON proposal.company_id=intent.company_id AND proposal.id=intent.reply_proposal_id \
         JOIN channel_reply_runs AS owner ON owner.company_id=proposal.company_id AND owner.run_id=proposal.run_id \
         JOIN workflow_channel_calls AS call ON call.company_id=owner.company_id AND call.source_message_id=owner.call_source_message_id \
         WHERE intent.company_id=$1 AND intent.id=$2 AND owner.owner_kind='call'",
    )
    .bind(company.as_uuid())
    .bind(invocation)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((caller, closure, fields)) = call {
        view["response"] = json!({
            "returns_to": "calling_agent",
            "caller_run_id": caller,
            "closure": closure,
            "fields": fields,
            "note": CALL_REVIEW_NOTE,
        });
    }
    Ok(view)
}

/// What approving a call's final response does, shown to its reviewer (AWC-P04-D1 D4).
pub(in crate::adapters::persistence::workflow) const CALL_REVIEW_NOTE: &str = "Approving returns this answer to the agent that called this desk. It is recorded in the desk's thread and is not mailed.";

pub(super) async fn submit(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principal: Uuid,
    command: &SubmitDecision,
    fingerprint: &str,
) -> AppResult<DecisionSubmission> {
    record_choice(db, scope, principal, command, fingerprint).await?;
    let successor = if command.choice == "approve" {
        reopen_job(db, scope).await?;
        audit(db, scope, command.decision, "action_approved").await?;
        None
    } else if approves_as_actor(&action_of(db, scope, command.decision).await?) {
        // The model receives the rejection and its feedback as the call's result (D1.5).
        reopen_job(db, scope).await?;
        audit(db, scope, command.decision, "action_rejected").await?;
        None
    } else {
        fail(db, scope, command.decision, "approval_rejected").await?;
        successor_of(db, scope).await?
    };
    Ok(DecisionSubmission {
        learning_feedback_dropped: false,
        disposition: DecisionDisposition::Applied,
        revision: command.expected_revision + 1,
        successor,
    })
}

pub(in crate::adapters::persistence::workflow) async fn fail(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: DecisionId,
    reason: &str,
) -> AppResult<()> {
    let action = action_of(db, scope, decision).await?;
    let (ActionTarget::Connection { resource_kind, .. }
    | ActionTarget::Local { resource_kind, .. }) = &action.request().target;
    let family = match resource_kind.as_str() {
        "http" => "http",
        "mcp" => "mcp",
        "messaging" => "message",
        crate::application::workflow::provisioning::PROVISIONING => "provisioning",
        _ => return Err(invalid()),
    };
    let code = format!("{family}.{reason}");
    let failure = crate::domain::workflow::StepFailure::new(
        crate::domain::workflow::FailureClass::Terminal,
        crate::domain::workflow::FailureCode::parse(&code).map_err(|_| invalid())?,
        None,
    )
    .map_err(|_| invalid())?;
    audit(db, scope, decision, &code).await?;
    // A rejected or expired approval that no authored route consumes fails the root and starts
    // the default ladder, as a refused token allowance does (D1.3).
    if !recovery::route_parked_failure(db, scope, &failure).await? {
        Box::pin(super::escalations::run_failed_on(db, scope, failure.code())).await?;
    }
    Ok(())
}

pub(in crate::adapters::persistence::workflow) async fn action_of(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: DecisionId,
) -> AppResult<FrozenAction> {
    let operation: Value = sqlx::query_scalar("SELECT intent.operation FROM workflow_decisions AS decision JOIN workflow_action_intents AS intent ON intent.company_id=decision.company_id AND intent.id=decision.action_invocation_id WHERE decision.company_id=$1 AND decision.id=$2 AND decision.subject_kind='action_approval'")
        .bind(scope.company.as_uuid()).bind(decision.0).fetch_one(&mut *db).await?;
    FrozenAction::restore(operation)
}

/// Confirms a suspension the handler reported: an action approval or a token-allowance pause
/// (06-D4), each parked in its own exact attempt with the same `approval_parked` witness.
pub(in crate::adapters::persistence::workflow) async fn confirm(
    persistence: &PostgresPersistence,
    fence: WorkflowFence,
    wait: WaitId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_decisions AS decision JOIN task_attempts AS attempt ON attempt.task_id=decision.job_id AND attempt.attempt_number=decision.parked_attempt_number WHERE decision.job_id=$4 AND decision.parked_attempt_number=$5 AND decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.wait_id=$8 AND decision.subject_kind IN ('action_approval','token_allowance') AND attempt.worker_id=$6 AND attempt.execution_generation=$7 AND attempt.status='completed' AND attempt.stop_reason='approval_parked')")
        .bind(fence.scope.company.as_uuid()).bind(fence.scope.run.as_uuid()).bind(fence.scope.execution.as_uuid()).bind(fence.scope.job.0).bind(fence.attempt.0).bind(fence.worker.0).bind(fence.generation.0).bind(wait.as_uuid()).fetch_one(persistence.pool()).await?)
}

pub(in crate::adapters::persistence::workflow) async fn audit(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: DecisionId,
    kind: &str,
) -> AppResult<()> {
    sqlx::query("INSERT INTO workflow_run_events(company_id,run_id,sequence,event_kind,actor_id,execution_id,decision_id) SELECT run.company_id,run.id,(SELECT COALESCE(MAX(event.sequence),0)+1 FROM workflow_run_events AS event WHERE event.company_id=$1 AND event.run_id=$2),$4,run.actor_id,$3,$5 FROM workflow_runs AS run WHERE run.company_id=$1 AND run.id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(kind).bind(decision.0).execute(db).await?;
    Ok(())
}

// Shared choice commit; subject-specific approval and refusal remain with their owner.
pub(super) async fn record_choice(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principal: Uuid,
    command: &SubmitDecision,
    fingerprint: &str,
) -> AppResult<()> {
    if !matches!(command.choice.as_str(), "approve" | "reject")
        || command.data != json!({})
        || command.feedback.chars().count() > crate::application::workflow::registry::MAX_TEXT
    {
        return Err(AppError::BadRequest("Invalid approval submission".into()));
    }
    sqlx::query("UPDATE workflow_decisions SET submitted_at=clock_timestamp(),submitted_by=$3,command_key=$4,command_fingerprint=$5,choice=$6,feedback=$7,data=$8,revision=revision+1 WHERE company_id=$1 AND id=$2 AND submitted_at IS NULL")
        .bind(scope.company.as_uuid()).bind(command.decision.0).bind(principal).bind(command.command_key.as_str()).bind(fingerprint).bind(&command.choice).bind(&command.feedback).bind(&command.data).execute(&mut *db).await?;
    sqlx::query("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp() WHERE company_id=$1 AND id=(SELECT wait_id FROM workflow_decisions WHERE company_id=$1 AND id=$2) AND reason='decision' AND state='waiting'")
        .bind(scope.company.as_uuid()).bind(command.decision.0).execute(&mut *db).await?;
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut *db).await?;
    Ok(())
}

pub(in crate::adapters::persistence::workflow) async fn reopen_job(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<()> {
    let reopened = sqlx::query("UPDATE background_tasks SET status='pending',continuation_count=continuation_count+1,run_at=clock_timestamp(),updated_at=clock_timestamp() WHERE company_id=$1 AND id=$2 AND workflow_execution_id=$3 AND status='completed' AND continuation_count<workflow_job_continuation_limit()")
            .bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid()).execute(&mut *db).await?;
    if reopened.rows_affected() != 1 {
        return Err(closed_error());
    }
    Ok(())
}
