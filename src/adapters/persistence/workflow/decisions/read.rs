//! Authorized decision projections. Commands and their lock/settlement protocol remain in the parent.
use super::*;

mod history;
mod visibility;

#[derive(sqlx::FromRow)]
struct ViewRow {
    subject_kind: String,
    step_id: String,
    revision: i64,
    proposal_digest: String,
    proposal: Value,
    data_schema: Option<Value>,
    feedback_required: Option<Value>,
    deadline: DateTime<Utc>,
    state: String,
    submitted_by: Option<Uuid>,
    submitted_at: Option<DateTime<Utc>>,
    choice: Option<String>,
    feedback: Option<String>,
    data: Option<Value>,
}

#[derive(sqlx::FromRow)]
struct ContextRow {
    binding_id: Uuid,
    root_run_id: Uuid,
    version_id: Uuid,
    title: String,
    channel_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    parent_run_id: Option<Uuid>,
    parent_execution_id: Option<Uuid>,
    sandbox_control: bool,
}

pub(super) async fn read_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    decision: DecisionId,
) -> AppResult<DecisionView> {
    let Locked {
        scope, reviewer, ..
    } = lock_decision(tx, company, actor, decision, DecisionPurpose::Read).await?;
    let row: ViewRow = sqlx::query_as(READ_SQL)
        .bind(company.as_uuid())
        .bind(decision.0)
        .fetch_one(&mut **tx)
        .await?;
    let context: ContextRow = sqlx::query_as(
        "SELECT run.binding_id,budget.root_run_id,run.version_id,version.title,run.channel_id,run.thread_id,run.parent_run_id,run.parent_execution_id,
                (run.origin_sandbox_control_id IS NOT NULL AND EXISTS (SELECT 1 FROM sandbox_companies AS sandbox
                  WHERE sandbox.company_id=run.company_id AND sandbox.kind='eval_sandbox'
                    AND sandbox.status='ready' AND sandbox.expires_at>clock_timestamp())) AS sandbox_control
         FROM workflow_runs AS run JOIN workflow_versions AS version ON (version.company_id,version.id)=(run.company_id,run.version_id) \
         JOIN workflow_run_budgets AS budget ON (budget.company_id,budget.run_id)=(run.company_id,run.id) \
         WHERE run.company_id=$1 AND run.id=$2")
        .bind(company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut **tx).await?;
    let reviewers: Vec<Uuid> = sqlx::query_scalar("SELECT principal_id FROM workflow_decision_reviewers WHERE company_id=$1 AND decision_id=$2 ORDER BY ordinal")
        .bind(company.as_uuid()).bind(decision.0).fetch_all(&mut **tx).await?;
    let reviewer_labels: Vec<(Uuid, String)> = sqlx::query_as("SELECT reviewer.principal_id,reviewer.reviewer_label FROM workflow_decision_reviewers AS reviewer WHERE reviewer.company_id=$1 AND reviewer.decision_id=$2 ORDER BY reviewer.ordinal")
        .bind(company.as_uuid()).bind(decision.0).fetch_all(&mut **tx).await?;
    let reviewer_labels = reviewer_labels
        .into_iter()
        .map(|(principal, label)| DecisionReviewer { principal, label })
        .collect();
    let comments = comments(tx, company, decision).await?;
    let subject = subject(&row.subject_kind)?;
    let step = StepId::parse(&row.step_id).map_err(|_| invalid())?;
    let learning_enabled =
        super::super::learning_signals::run_desk_learning_enabled_on(&mut *tx, company, scope.run)
            .await?;
    let saved_binding = if subject == DecisionSubject::Business || learning_enabled {
        Some(
            admission_binding::read_saved_binding(
                tx,
                company,
                WorkflowBindingId::new(context.binding_id),
                scope.run.as_uuid(),
            )
            .await?,
        )
    } else {
        None
    };
    let choices = choices(
        saved_binding
            .as_ref()
            .map(|binding| binding.bundle().as_ref()),
        &step,
        subject,
    )?;
    let teach_options = if learning_enabled {
        saved_binding.as_ref().map(|binding| DecisionTeachOptions {
            model_steps: model_step_teach_options(binding.bundle()),
        })
    } else {
        None
    };
    let proposal = proposal(tx, company, decision, subject, &row.proposal).await?;
    let history = history::read(tx, scope, &context).await?;
    // Inside a call the source is the call's own request on the desk thread this view opens,
    // not the caller tree's ingress on another desk (AWC-P04-B1-F4).
    let trigger_message = match super::super::channel_call_source::enclosing_call_source_on(
        tx,
        company,
        scope.run,
    )
    .await?
    {
        Some(source) => Some(source),
        None => sqlx::query_scalar(
            "SELECT intent.message_id FROM workflow_message_intent_bindings AS outcome \
             JOIN workflow_message_intents AS intent ON (intent.company_id,intent.id)=(outcome.company_id,outcome.intent_id) \
             WHERE outcome.company_id=$1 AND outcome.run_id=$2 LIMIT 1")
            .bind(company.as_uuid()).bind(context.root_run_id).fetch_optional(&mut **tx).await?,
    };
    let mut view = assemble(
        row,
        scope,
        decision,
        DecisionReadParts {
            subject,
            context: DecisionContext {
                company,
                workflow_title: context.title,
                version: crate::domain::workflow::VersionId::new(context.version_id),
                channel: context.channel_id,
                thread: context.thread_id,
                trigger_message,
                inspect_run: reviewer.privileged,
            },
            reviewers,
            reviewer_labels,
            actor: reviewer.principal,
            step,
            choices,
            proposal,
            comments,
            history,
            teach_options,
        },
    )?;
    if view.proposal["kind"] == "learning_review" {
        super::super::learning_steps::review_view::mask_source_ids_on(
            tx, company, actor, &mut view,
        )
        .await?;
    }
    visibility::project_on(tx, company, actor, &mut view).await?;
    view.sandbox_control = context.sandbox_control
        && subject == DecisionSubject::Business
        && !view.payload_restricted
        && !view.reviewer_labels.is_empty();
    Ok(view)
}

struct DecisionReadParts {
    subject: DecisionSubject,
    context: DecisionContext,
    reviewers: Vec<Uuid>,
    reviewer_labels: Vec<DecisionReviewer>,
    actor: Uuid,
    step: StepId,
    choices: Vec<String>,
    proposal: Value,
    comments: Vec<DecisionCommentView>,
    history: history::History,
    teach_options: Option<DecisionTeachOptions>,
}

fn assemble(
    row: ViewRow,
    scope: ActivationRequest,
    decision: DecisionId,
    parts: DecisionReadParts,
) -> AppResult<DecisionView> {
    let feedback_required = row
        .feedback_required
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| invalid())?
        .unwrap_or_default();
    let submission = match (
        row.submitted_by,
        row.submitted_at,
        row.choice,
        row.feedback,
        row.data,
    ) {
        (Some(submitted_by), Some(submitted_at), Some(choice), Some(feedback), Some(data)) => {
            Some(DecisionSubmissionView {
                submitted_by,
                submitted_at,
                choice,
                feedback,
                data,
            })
        }
        (None, None, None, None, None) => None,
        _ => return Err(invalid()),
    };
    Ok(DecisionView {
        payload_restricted: false,
        subject: parts.subject,
        context: parts.context,
        data_schema: if parts.subject == DecisionSubject::Business {
            row.data_schema
        } else {
            None
        },
        feedback_required,
        can_submit: row.deadline > Utc::now()
            && row.state == "waiting"
            && submission.is_none()
            && parts.reviewers.contains(&parts.actor),
        sandbox_control: false,
        history: parts.history.items,
        history_truncated: parts.history.truncated,
        decision,
        run: scope.run,
        execution: scope.execution,
        step: parts.step,
        revision: row.revision,
        artifact_digest: row.proposal_digest,
        proposal: parts.proposal,
        deadline: row.deadline,
        state: row.state,
        reviewers: parts.reviewers,
        reviewer_labels: parts.reviewer_labels,
        choices: parts.choices,
        submission,
        comments: parts.comments,
        teach_options: parts.teach_options,
    })
}

fn subject(value: &str) -> AppResult<DecisionSubject> {
    match value {
        "business" => Ok(DecisionSubject::Business),
        "action_approval" => Ok(DecisionSubject::ProtectedAction),
        "token_allowance" => Ok(DecisionSubject::TokenAllowance),
        _ => Err(invalid()),
    }
}

fn choices(
    bundle: Option<&PublishedBundle>,
    step: &StepId,
    subject: DecisionSubject,
) -> AppResult<Vec<String>> {
    if subject != DecisionSubject::Business {
        return Ok(vec!["approve".into(), "reject".into()]);
    }
    let bundle = bundle.ok_or_else(invalid)?;
    match bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(step)
        .map(|step| &step.routes)
    {
        Some(Routes::Choices(routes)) => Ok(routes
            .iter()
            .map(|(choice, _)| choice.as_str().to_owned())
            .collect()),
        _ => Err(invalid()),
    }
}

/// Label the displayed material before submission adds the reviewer's own text to the run.
pub(super) async fn displayed_content_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    actor: WorkflowActor,
) -> AppResult<super::super::learning_signals::SignalCaptureContent> {
    #[derive(sqlx::FromRow)]
    struct RunLineage {
        channel_id: Option<Uuid>,
        thread_id: Option<Uuid>,
        parent_run_id: Option<Uuid>,
        parent_execution_id: Option<Uuid>,
    }
    let lineage: RunLineage = sqlx::query_as(
        "SELECT channel_id, thread_id, parent_run_id, parent_execution_id \
           FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let related = history::related_run_ids_on(
        tx,
        scope,
        lineage.channel_id,
        lineage.thread_id,
        lineage.parent_run_id,
        lineage.parent_execution_id,
    )
    .await?;
    let levels = crate::adapters::persistence::view_visibility::run_levels_on(
        &mut **tx,
        scope.company,
        actor,
        &related,
    )
    .await?;
    if !levels.contains_key(&scope.run.as_uuid()) {
        return Err(invalid());
    }
    let displayed: Vec<Uuid> = levels
        .into_iter()
        .filter_map(|(id, visibility)| {
            (id == scope.run.as_uuid() || visibility.is_visible()).then_some(id)
        })
        .collect();
    let (level, exact): (i16, bool) = sqlx::query_as(
        "SELECT max(CASE WHEN content_exact THEN content_level ELSE knowledge_ceiling END)::smallint, \
                bool_and(content_exact) FROM workflow_runs WHERE company_id=$1 AND id=ANY($2)",
    )
    .bind(scope.company.as_uuid())
    .bind(displayed)
    .fetch_one(&mut **tx)
    .await?;
    let level = crate::entities::access_level::AccessLevel::try_from(level)
        .map_err(|error| AppError::Internal(error.into()))?;
    Ok(super::super::learning_signals::SignalCaptureContent::Displayed { level, exact })
}

async fn proposal(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    decision: DecisionId,
    subject: DecisionSubject,
    business: &Value,
) -> AppResult<Value> {
    match subject {
        DecisionSubject::Business => Ok(business.clone()),
        DecisionSubject::ProtectedAction => approvals::view_proposal(tx, company, decision).await,
        DecisionSubject::TokenAllowance => Ok(sqlx::query_scalar(
            "SELECT token_proposal FROM workflow_decisions WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(decision.0)
        .fetch_one(&mut **tx)
        .await?),
    }
}

async fn comments(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    decision: DecisionId,
) -> AppResult<Vec<DecisionCommentView>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        sequence: i64,
        author_principal: Uuid,
        body: String,
        created_at: DateTime<Utc>,
    }
    let rows:Vec<Row>=sqlx::query_as("SELECT sequence,author_principal_id AS author_principal,body,created_at FROM workflow_decision_comments WHERE company_id=$1 AND decision_id=$2 ORDER BY sequence LIMIT $3")
        .bind(company.as_uuid()).bind(decision.0).bind(MAX_DECISION_COMMENTS).fetch_all(&mut **tx).await?;
    Ok(rows
        .into_iter()
        .map(|row| DecisionCommentView {
            sequence: row.sequence,
            author_principal: row.author_principal,
            body: row.body,
            created_at: row.created_at,
        })
        .collect())
}

const READ_SQL: &str = r#"
SELECT decision.subject_kind,execution.step_id,decision.revision,decision.proposal_digest,
       COALESCE(execution.frozen_inputs->'proposal','null'::jsonb) AS proposal,
       execution.frozen_inputs->'data_schema' AS data_schema,
       execution.frozen_inputs->'feedback_required' AS feedback_required,
       wait.deadline,wait.state,decision.submitted_by,decision.submitted_at,decision.choice,decision.feedback,decision.data
FROM workflow_decisions AS decision
JOIN workflow_executions AS execution ON (execution.company_id,execution.id)=(decision.company_id,decision.execution_id)
JOIN workflow_waits AS wait ON (wait.company_id,wait.id)=(decision.company_id,decision.wait_id)
WHERE decision.company_id=$1 AND decision.id=$2
"#;
