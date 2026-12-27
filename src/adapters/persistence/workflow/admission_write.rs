use super::*;
use crate::application::workflow::binding::ConfiguredBinding;
use admission_binding::SourceKey;
use chrono::{DateTime, Utc};
use serde_json::Value;

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    source: &SourceKey,
) -> AppResult<()> {
    let manifest = super::agent_manifest::capture_on(
        tx,
        super::agent_manifest::CaptureScope::admission(command),
    )
    .await?;
    let knowledge = super::knowledge::admission_levels_on(tx, command).await?;
    // A room turn continues its discussion's goal (09R-P04-D2 D2.1). Every admission holds the
    // company row, so the discussion's goal is read and frozen by one admission at a time.
    let discussion: Option<Uuid> = match command.admission_claim() {
        Some(AdmissionClaim::RoomTurn(claim)) => sqlx::query_scalar(
            "SELECT discussion_id FROM room_turns WHERE company_id = $1 AND id = $2",
        )
        .bind(claim.company.as_uuid())
        .bind(claim.turn)
        .fetch_optional(&mut **tx)
        .await?
        .flatten(),
        _ => None,
    };
    let goal = super::goals::resolve_on(
        tx,
        command.company_id(),
        super::goals::GoalOrigin {
            rerun_of: command.rerun_of(),
            discussion,
            ..super::goals::GoalOrigin::of(command.association())
        },
    )
    .await?;
    insert_run(
        tx,
        &RunRow {
            company: command.company_id(),
            knowledge: knowledge.levels,
            content_exact: knowledge.exact,
            run: command.proposed_run_id(),
            binding: command.binding(),
            association: command.association(),
            seat: RunSeat::User(command.actor().user_id()),
            trigger: command.trigger().trigger_id(),
            correlation: command.causality().correlation_id().as_uuid(),
            input: command.input(),
            google_selection: super::google_selection::command_pin(command)?,
            deadline: RunDeadline::AdmissionWindow,
            parent: None,
            rerun_of: command.rerun_of(),
            delivery_policy: command.delivery_policy(),
            native_mcp_call: None,
            goal,
        },
    )
    .await?;
    if let (Some(discussion), Some(goal)) = (discussion, goal) {
        // The first goal-bearing turn freezes it; the run insert's guard has just accepted it.
        sqlx::query(
            "UPDATE room_discussions SET goal_unit_id = $3 \
              WHERE company_id = $1 AND id = $2 AND goal_unit_id IS NULL",
        )
        .bind(command.company_id().as_uuid())
        .bind(discussion)
        .bind(goal.as_uuid())
        .execute(&mut **tx)
        .await?;
    }
    super::agent_manifest::persist_on(tx, &manifest).await?;
    insert_first_job(
        tx,
        &FirstJob {
            company: command.company_id(),
            run: command.proposed_run_id(),
            execution: command.first_execution_id(),
            entry: command.entry(),
            association: command.association(),
            correlation: command.causality().correlation_id().as_uuid(),
        },
    )
    .await?;
    admission_history::capture(tx, command).await?;
    insert_admission(
        tx,
        command.company_id(),
        command.binding().id(),
        source,
        command.proposed_run_id(),
    )
    .await?;
    admission_replay::insert_command(tx, command, command.proposed_run_id().as_uuid()).await?;
    insert_admitted(
        tx,
        command.company_id(),
        command.proposed_run_id(),
        Some(command.actor().user_id()),
    )
    .await?;
    agent_history_sessions::capture(tx, command).await?;
    super::run_scopes::capture_on(
        tx,
        super::agent_manifest::CaptureScope::admission(command),
        &manifest,
    )
    .await?;
    // Unit spend caps, from the run's write unit just captured (Plan07 02B.2): a refusal rolls
    // the whole admission back, so nothing above is written.
    crate::adapters::persistence::unit_budgets::check_admission_on(
        tx,
        command.company_id(),
        command.proposed_run_id(),
    )
    .await
}

/// When a new run must finish. External admission opens a fresh window; a runtime child
/// keeps its parent's absolute deadline and can never extend it (07-D1 §D1.5).
pub(super) enum RunDeadline {
    AdmissionWindow,
    Inherited(DateTime<Utc>),
}

/// The parent step execution of a runtime child. Lineage and budget links follow from it.
#[derive(Clone, Copy)]
pub(super) struct ParentLink {
    pub run: RunId,
    pub execution: ExecutionId,
}

/// One run row, shared by external admission and the runtime child writer (07-D1 §D1.2).
/// The configured binding supplies the frozen bundle, parameters and resources; its binding
/// identity is the admitting binding, or the parent's for a child (provenance only).
#[derive(Clone, Copy)]
pub(super) enum RunSeat {
    User(Uuid),
    StandIn {
        principal: Uuid,
        incarnation: Uuid,
        control: Uuid,
    },
}

impl RunSeat {
    pub(super) fn columns(self) -> (Option<Uuid>, Option<Uuid>, Option<Uuid>, Option<Uuid>) {
        match self {
            Self::User(user) => (Some(user), None, None, None),
            Self::StandIn {
                principal,
                incarnation,
                control,
            } => (None, Some(principal), Some(incarnation), Some(control)),
        }
    }

    pub(super) fn from_columns(
        values: (Option<Uuid>, Option<Uuid>, Option<Uuid>, Option<Uuid>),
    ) -> AppResult<Self> {
        match values {
            (Some(user), None, None, None) => Ok(Self::User(user)),
            (None, Some(principal), Some(incarnation), Some(control)) => Ok(Self::StandIn {
                principal,
                incarnation,
                control,
            }),
            _ => Err(invalid()),
        }
    }
}

pub(super) struct RunRow<'a> {
    pub knowledge: crate::entities::access_level::RunKnowledge,
    /// Whether `knowledge.content()` accounts for everything the run starts with (phase 05 E3).
    pub content_exact: bool,
    pub company: CompanyId,
    pub run: RunId,
    pub binding: &'a ConfiguredBinding,
    pub association: RelatedAssociation,
    pub seat: RunSeat,
    pub trigger: TriggerId,
    pub correlation: Uuid,
    pub input: &'a Value,
    pub google_selection: Option<Value>,
    pub deadline: RunDeadline,
    pub parent: Option<ParentLink>,
    pub rerun_of: Option<RunId>,
    /// Admission's choice for a root; a runtime child inherits its parent's (p08 D1.7).
    pub delivery_policy: DeliveryPolicy,
    pub native_mcp_call: Option<crate::domain::local_agents::NativeMcpCallId>,
    /// The goal the run serves, resolved by `goals::resolve_on` (Plan08 03B); fixed at insert.
    pub goal: Option<crate::entities::department::DepartmentId>,
}

/// The deferred root-budget FK permits inserting the budget before its run; the run's
/// immediate budget-link FK then proves that every admitted root has compiled limits.
async fn insert_root_budget(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    limits: &crate::domain::workflow::RootBudgetLimits,
) -> AppResult<()> {
    use crate::domain::workflow::BudgetResource;
    sqlx::query("INSERT INTO workflow_root_budgets(company_id,root_run_id,activations,model_calls,repetitions,token_policy) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(company.as_uuid()).bind(run.as_uuid())
        .bind(i32::try_from(limits.limit(BudgetResource::Activation)).map_err(|_| invalid())?)
        .bind(i32::try_from(limits.limit(BudgetResource::ModelCall)).map_err(|_| invalid())?)
        .bind(i32::try_from(limits.limit(BudgetResource::Repetition)).map_err(|_| invalid())?)
        .bind(limits.tokens().map(|tokens| tokens.policy())).execute(&mut *db).await?;
    sqlx::query("INSERT INTO workflow_root_budget_usage(company_id,root_run_id) VALUES($1,$2)")
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .execute(db)
        .await?;
    Ok(())
}

pub(super) async fn insert_run(db: &mut PgConnection, row: &RunRow<'_>) -> AppResult<()> {
    let bytes = store_bundle(row.binding.bundle())?;
    let digest = super::bundle_store::insert_on(db, row.company, &bytes).await?;
    let association = association::association_columns(row.association);
    let definition = row.binding.bundle().compiled().graph().definition();
    if row.parent.is_none() {
        insert_root_budget(db, row.company, row.run, &definition.limits.root_budget).await?;
    }
    let resources = serde_json::to_value(row.binding.resources())
        .map_err(|_| AppError::Internal("Workflow resource encoding failed".into()))?;
    let inherited = match row.deadline {
        RunDeadline::AdmissionWindow => None,
        RunDeadline::Inherited(deadline) => Some(deadline),
    };
    let is_learning_pass = if let (None, Some(channel)) = (row.parent, association.channel_id) {
        sqlx::query_scalar(
            "SELECT managed_learning_pass_department($1, $2, $3, $4, $5) IS NOT NULL",
        )
        .bind(row.company.as_uuid())
        .bind(row.binding.id().as_uuid())
        .bind(definition.workflow_id.as_uuid())
        .bind(definition.version_id.as_uuid())
        .bind(channel)
        .fetch_one(&mut *db)
        .await?
    } else {
        false
    };
    let admission_deadline_secs = if is_learning_pass {
        admission::LEARNING_PASS_DEADLINE_SECONDS
    } else {
        admission::ADMISSION_DEADLINE_SECONDS
    };
    let (actor_id, standin, incarnation, control) = row.seat.columns();
    sqlx::query(
        "INSERT INTO workflow_runs (company_id, id, binding_id, binding_revision, workflow_id, version_id, \
         channel_id, thread_id, actor_id, trigger_id, correlation_id, bundle_digest, input, params, resources, \
         max_steps, max_context_bytes, deadline, parent_run_id, parent_execution_id, rerun_of_run_id, \
         delivery_policy, knowledge_ceiling, content_level, content_exact, escalation, principal_id, native_mcp_call_id, \
         goal_unit_id, is_learning_pass, learning_external_input, google_selection, \
         actor_standin_principal_id, actor_standin_membership_id, origin_sandbox_control_id) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17, \
         COALESCE($18, CURRENT_TIMESTAMP + make_interval(secs => $19)), $20, $21, $22, $23, $24::smallint, $25::smallint, $26, $27, $28, $29, $30, $31, \
         COALESCE((SELECT parent.learning_external_input FROM workflow_runs AS parent \
                     WHERE parent.company_id = $1 AND parent.id = $20), false), $32, $33, $34, $35)",
    ).bind(row.company.as_uuid()).bind(row.run.as_uuid())
        .bind(row.binding.id().as_uuid()).bind(revision(row.binding.revision().get())?)
        .bind(definition.workflow_id.as_uuid()).bind(definition.version_id.as_uuid()).bind(association.channel_id).bind(association.thread_id)
        .bind(actor_id).bind(row.trigger.as_uuid())
        .bind(row.correlation).bind(digest.as_bytes())
        .bind(row.input).bind(row.binding.params()).bind(resources)
        .bind(i32::try_from(definition.limits.max_steps).map_err(|_| invalid())?)
        .bind(i32::try_from(definition.limits.max_context_bytes).map_err(|_| invalid())?)
        .bind(inherited)
        .bind(f64::from(admission_deadline_secs))
        .bind(row.parent.map(|parent| parent.run.as_uuid()))
        .bind(row.parent.map(|parent| parent.execution.as_uuid()))
        .bind(row.rerun_of.map(|original| original.as_uuid()))
        .bind(row.delivery_policy.as_str()).bind(row.knowledge.ceiling().as_i16()).bind(row.knowledge.content().as_i16())
        .bind(row.content_exact)
        .bind(row.binding.escalation().map(serde_json::to_value).transpose().map_err(|_| invalid())?)
        .bind(association.principal_id)
        .bind(row.native_mcp_call.map(crate::domain::local_agents::NativeMcpCallId::as_uuid))
        .bind(row.goal.map(crate::entities::department::DepartmentId::as_uuid))
        .bind(is_learning_pass)
        .bind(&row.google_selection).bind(standin).bind(incarnation).bind(control)
        .execute(db).await?;
    Ok(())
}

/// A new run's entry execution and its pending job.
pub(super) struct FirstJob<'a> {
    pub company: CompanyId,
    pub run: RunId,
    pub execution: ExecutionId,
    pub entry: &'a StepId,
    pub association: RelatedAssociation,
    pub correlation: Uuid,
}

pub(super) async fn insert_first_job(db: &mut PgConnection, job: &FirstJob<'_>) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_executions (company_id, run_id, id, step_id, activation) VALUES ($1,$2,$3,$4,1)",
    ).bind(job.company.as_uuid()).bind(job.run.as_uuid()).bind(job.execution.as_uuid())
        .bind(job.entry.as_str()).execute(&mut *db).await?;
    let association = association::association_columns(job.association);
    sqlx::query(
        "INSERT INTO background_tasks (id, company_id, channel_id, thread_id, correlation_id, workflow_execution_id, principal_id) VALUES ($1,$2,$3,$4,$5,$6,$7)",
    ).bind(Uuid::new_v4()).bind(job.company.as_uuid()).bind(association.channel_id).bind(association.thread_id)
        .bind(job.correlation)
        .bind(job.execution.as_uuid()).bind(association.principal_id).execute(db).await?;
    Ok(())
}

pub(super) async fn insert_admission(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    source: &SourceKey,
    run: RunId,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_admissions (company_id, binding_id, source_key, run_id) VALUES ($1, $2, $3, $4)",
    ).bind(company.as_uuid()).bind(binding.as_uuid())
        .bind(source.as_str()).bind(run.as_uuid()).execute(&mut *db).await?;
    super::escalation_handling::capture_root_on(db, company, source, run).await
}

pub(super) async fn insert_admitted(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    actor_id: Option<Uuid>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_run_events (company_id, run_id, sequence, event_kind, actor_id) \
         VALUES ($1, $2, 1, 'admitted', $3)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(actor_id)
    .execute(db)
    .await?;
    Ok(())
}
