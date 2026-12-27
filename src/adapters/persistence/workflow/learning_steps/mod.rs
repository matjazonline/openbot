//! PostgreSQL adapter for `learning.gather` and `learning.apply`
//! (`plan/.archive/feedback-learning/03-analysis-review-and-auto-apply.md`).
//!
//! Global lock-order DAG (`FBL-P03-B1-G1 / rev 2`):
//! 1. `lock_fenced_facts` (`lease::lock_fence` -> `companies FOR NO KEY UPDATE` -> own
//!    `workflow_runs/executions/background_tasks FOR UPDATE`, never upgrading `companies` from
//!    `FOR SHARE` and never taking `users FOR SHARE` or requiring `run_as` to still manage the
//!    department so a revoked `run_as` routes items to `needs_review` instead of crashing the pass)
//! 2. Optional `pg_advisory_xact_lock('learning_signals:' || company || ':' || parent_id)` for `move_up`
//! 3. `departments` (`ORDER BY id ASC FOR UPDATE`)
//! 4. `channels` (`ORDER BY id ASC FOR UPDATE`)
//! 5. `workflow_definitions` (`ORDER BY id ASC FOR UPDATE`)
mod apply;
pub(super) mod declines;
mod gather;
mod gather_projection;
mod gather_sources;
pub(crate) mod review_view;

use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::persistence_bound::{Attempt, End, WriteBound};
use super::*;
use crate::application::workflow::{
    binding::BindingRunAs,
    learning_steps::{APPLY_KIND, GATHER_KIND, LearningStepError, WorkflowLearningSteps},
    lease::{ClaimedWorkflow, LeasePolicy},
    polling::WorkflowStepKind,
    publication::{self, PublishedBundle},
    registry::ModelStep,
};
use crate::domain::{
    entities::{access_level::AccessLevel, department::DepartmentId},
    workflow::{CompanyId, ExecutionId, RunId},
};

/// Database errors convert here, in the persistence adapter, so the application layer's
/// `LearningStepError` stays free of `sqlx` (transport boundary).
impl From<sqlx::Error> for LearningStepError {
    fn from(error: sqlx::Error) -> Self {
        Self::from(crate::app_error::AppError::from(error))
    }
}

#[async_trait]
impl WorkflowLearningSteps for PostgresPersistence {
    async fn gather(&self, claim: &ClaimedWorkflow) -> Result<Value, LearningStepError> {
        run_step(self, claim, GATHER_KIND, |tx, claim, bound| {
            Box::pin(gather::gather_on(tx, claim, bound))
        })
        .await
    }

    async fn apply(&self, claim: &ClaimedWorkflow) -> Result<Value, LearningStepError> {
        run_step(self, claim, APPLY_KIND, |tx, claim, bound| {
            Box::pin(apply::apply_on(tx, claim, bound))
        })
        .await
    }
}

async fn run_step<F>(
    persistence: &PostgresPersistence,
    claim: &ClaimedWorkflow,
    name: &'static str,
    f: F,
) -> Result<Value, LearningStepError>
where
    F: for<'a> Fn(
        &'a mut Transaction<'_, Postgres>,
        &'a ClaimedWorkflow,
        &'a WriteBound,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Value, LearningStepError>> + Send + 'a>,
    >,
{
    let policy = LeasePolicy::new(std::time::Duration::from_secs(6))?;
    let bound = WriteBound::within(
        name,
        policy,
        claim.window.expires.min(claim.window.run_deadline),
    );
    let attempt = bound
        .attempt(Box::pin(async {
            let mut conn = bound.acquire(&persistence.pool).await?;
            let mut tx = bound.begin(&mut conn).await?;
            match f(&mut tx, claim, &bound).await {
                Ok(output) => bound.end(tx, Ok(End::Commit(Ok(output)))).await,
                Err(LearningStepError::Storage(error)) => {
                    tracing::warn!(step = name, ?error, "learning step storage error");
                    bound.end(tx, Err(error)).await
                }
                Err(domain_error) => bound.end(tx, Ok(End::Rollback(Err(domain_error)))).await,
            }
        }))
        .await;
    match attempt {
        Attempt::Done(outcome) => outcome,
        Attempt::Failed(AppError::Execution(crate::app_error::ExecutionFailure::OwnershipLost)) => {
            Err(LearningStepError::LeaseLost)
        }
        Attempt::Failed(AppError::KnowledgeRelease { .. }) => {
            Err(LearningStepError::KnowledgeRelease)
        }
        Attempt::Failed(error) => Err(LearningStepError::Storage(error)),
        Attempt::Ambiguous => Err(LearningStepError::Storage(bound.unresolved())),
    }
}

pub(super) async fn ensure_live(
    tx: &mut PgConnection,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<(), LearningStepError> {
    if lease::live_window(tx, claim.fence, bound.started())
        .await?
        .is_none()
    {
        return Err(LearningStepError::LeaseLost);
    }
    Ok(())
}

pub(super) async fn lock_fenced_facts(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<Arc<PublishedBundle>, LearningStepError> {
    let scope = claim.fence.scope;
    // Acquire `companies FOR NO KEY UPDATE` -> `workflow_runs/executions/jobs FOR UPDATE` in one
    // step via `lease::lock_fence` (avoiding any `FOR SHARE -> FOR NO KEY UPDATE` lock-upgrade
    // deadlock between concurrent passes, and never taking `users FOR SHARE` or requiring `run_as`
    // to still manage the department so a revoked `run_as` routes items to `needs_review`).
    if !lease::lock_fence(tx, claim.fence, bound.server_timeout()).await? {
        return Err(LearningStepError::LeaseLost);
    }
    ensure_live(&mut *tx, claim, bound).await?;
    let bundle_bytes: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT stored.bundle \
           FROM workflow_runs AS run \
           JOIN workflow_bundles AS stored \
             ON stored.company_id = run.company_id \
            AND stored.digest = run.bundle_digest \
          WHERE run.company_id = $1 \
            AND run.id = $2 \
            AND run.state IN ('queued', 'running') \
            AND run.deadline > clock_timestamp()",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(bundle_bytes) = bundle_bytes else {
        return Err(LearningStepError::LeaseLost);
    };
    let bundle = publication::restore_bundle(
        &bundle_bytes,
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
    )?;
    Ok(bundle)
}

pub(super) async fn frozen_inputs_on(
    tx: &mut Transaction<'_, Postgres>,
    bundle: &PublishedBundle,
    claim: &ClaimedWorkflow,
    kind: &WorkflowStepKind,
) -> Result<Value, LearningStepError> {
    let scope = claim.fence.scope;
    let Some((step, inputs)): Option<(String, Value)> = sqlx::query_as(
        "SELECT step_id, frozen_inputs \
           FROM workflow_executions \
          WHERE company_id = $1 AND run_id = $2 AND id = $3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Err(LearningStepError::LeaseLost);
    };
    if step != claim.activation.step.as_str() || inputs != claim.activation.inputs {
        return Err(LearningStepError::LeaseLost);
    }
    if bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&claim.activation.step)
        .is_none_or(|s| s.step_type.as_str() != kind.0)
    {
        return Err(LearningStepError::InvalidInput);
    }
    Ok(inputs)
}

#[derive(sqlx::FromRow)]
pub(super) struct StepReceipt {
    pub output: Value,
    pub raised_content_level: i16,
}

pub(super) async fn load_receipt_on(
    tx: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
) -> Result<Option<StepReceipt>, LearningStepError> {
    Ok(sqlx::query_as::<_, StepReceipt>(
        "SELECT output, raised_content_level::smallint AS raised_content_level \
           FROM learning_step_receipts \
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .fetch_optional(&mut *tx)
    .await?)
}

pub(super) async fn save_receipt_on(
    tx: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
    step_kind: &'static str,
    output: &Value,
    raised_content_level: AccessLevel,
) -> Result<(), LearningStepError> {
    sqlx::query(
        "INSERT INTO learning_step_receipts \
            (company_id, run_id, execution_id, step_kind, output, raised_content_level) \
         VALUES ($1, $2, $3, $4, $5, $6::smallint) \
         ON CONFLICT (company_id, run_id, execution_id) DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .bind(step_kind)
    .bind(output)
    .bind(raised_content_level.as_i16())
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub(super) struct RunDeskScope {
    pub channel_id: Uuid,
    pub department_id: DepartmentId,
    pub department_name: String,
    pub seat: PassSeat,
}

pub(super) enum PassSeat {
    Person(WorkflowActor),
    StandIn { principal: Uuid, level: AccessLevel },
}

/// Resolves the registered department and desk of a root admitted as a managed learning pass.
pub(super) async fn resolve_run_desk_on(
    tx: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> Result<RunDeskScope, LearningStepError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        channel_id: Uuid,
        department_id: Uuid,
        department_name: String,
        run_as_user_id: Option<Uuid>,
        run_as_standin_principal_id: Option<Uuid>,
    }
    let Some(row) = sqlx::query_as::<_, Row>(
        "SELECT run.channel_id, department.id AS department_id, \
                department.name AS department_name, rev.run_as_user_id, rev.run_as_standin_principal_id \
           FROM workflow_runs AS run \
           JOIN departments AS department \
             ON department.company_id = run.company_id \
            AND department.id = managed_learning_pass_department( \
                run.company_id, run.binding_id, run.workflow_id, run.version_id, run.channel_id) \
           JOIN workflow_binding_revisions AS rev \
             ON rev.company_id = run.company_id \
            AND rev.binding_id = run.binding_id \
            AND rev.revision = run.binding_revision \
          WHERE run.company_id = $1 AND run.id = $2 AND run.parent_run_id IS NULL \
            AND run.is_learning_pass",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Err(LearningStepError::ScopeUnavailable);
    };
    let seat = match (row.run_as_user_id, row.run_as_standin_principal_id) {
        (Some(user), None) => PassSeat::Person(WorkflowActor::authenticated(user)?),
        (None, Some(principal)) => {
            let (current, level) = sandbox_run::current_seat_on(tx, company, run).await?;
            if current
                != BindingRunAs::StandIn(crate::entities::transport::PrincipalId::new(principal))
            {
                return Err(LearningStepError::ScopeUnavailable);
            }
            PassSeat::StandIn { principal, level }
        }
        _ => return Err(LearningStepError::ScopeUnavailable),
    };
    Ok(RunDeskScope {
        channel_id: row.channel_id,
        department_id: DepartmentId::new(row.department_id),
        department_name: row.department_name,
        seat,
    })
}

/// Extracts `(step_type, labels)` for a named model step from a workflow YAML/JSON source.
pub(super) fn extract_step_metadata(step: &Value) -> Option<(String, Vec<String>)> {
    let step_type = step.get("type")?.as_str()?.to_owned();
    let mut labels = BTreeSet::new();
    match ModelStep::of(&step_type) {
        Some(ModelStep::Classify) => {
            if let Some(schema) = step
                .get("with")
                .and_then(|w| w.get("output_schema"))
                .and_then(|s| s.get("literal"))
            {
                collect_enum_strings(schema, &mut labels);
                if let Some(label_prop) = schema.get("properties").and_then(|p| p.get("label")) {
                    collect_enum_strings(label_prop, &mut labels);
                }
            }
        }
        Some(ModelStep::Decide) => {
            if let Some(choices) = step
                .get("routes")
                .and_then(|r| r.get("choices"))
                .and_then(Value::as_object)
            {
                for key in choices.keys() {
                    labels.insert(key.clone());
                }
            }
        }
        _ => {}
    }
    Some((step_type, labels.into_iter().collect()))
}

fn collect_enum_strings(schema: &Value, out: &mut BTreeSet<String>) {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        for v in values {
            if let Some(s) = v.as_str() {
                out.insert(s.to_owned());
            }
        }
    }
}

/// Fold IDs come from model output, so before anything they name is shown or routed to review
/// they are bound to the fold's declared scope (`05` Batch B #3, `FBL-P05-B1-F3`). Returns the
/// learnings among `ids` that belong to `scope`.
pub(super) async fn learnings_in_scope_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &crate::domain::entities::learning::LearningScope,
    ids: &[Uuid],
) -> crate::app_error::AppResult<BTreeSet<Uuid>> {
    let binds = ScopeBinds::of(scope);
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT learning.id FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.id = ANY($2) \
            AND CASE $3 \
                  WHEN 'department' THEN learning.scope = 'department' \
                                     AND learning.department_id = $4 \
                  WHEN 'desk' THEN learning.scope = 'desk' AND learning.channel_id = $5 \
                  WHEN 'step' THEN learning.scope = 'step' AND learning.workflow_id = $6 \
                               AND learning.step_key = $7 \
                  ELSE false \
                END",
    )
    .bind(company.as_uuid())
    .bind(ids)
    .bind(binds.kind)
    .bind(binds.department_id)
    .bind(binds.channel_id)
    .bind(binds.workflow_id)
    .bind(binds.step_key)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Whether `skill_id` is a fold target of `scope` for department `unit`: attached to that layer
/// and owned by the department itself, the predicate gather uses for `fold_skills`.
pub(super) async fn fold_target_in_scope_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    unit: Uuid,
    scope: &crate::domain::entities::learning::LearningScope,
    skill_id: Uuid,
) -> crate::app_error::AppResult<bool> {
    let binds = ScopeBinds::of(scope);
    Ok(sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM layer_skills AS attachment \
               JOIN skills AS skill \
                 ON skill.company_id = attachment.company_id AND skill.id = attachment.skill_id \
              WHERE attachment.company_id = $1 AND attachment.skill_id = $2 \
                AND skill.unit_id = $3 \
                AND CASE $4 \
                      WHEN 'department' THEN attachment.layer = 'department' \
                                         AND attachment.department_id = $5 \
                      WHEN 'desk' THEN attachment.layer = 'desk' AND attachment.channel_id = $6 \
                      WHEN 'step' THEN attachment.layer = 'step' \
                                   AND attachment.workflow_id = $7 AND attachment.step_key = $8 \
                      ELSE false \
                    END)",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(unit)
    .bind(binds.kind)
    .bind(binds.department_id)
    .bind(binds.channel_id)
    .bind(binds.workflow_id)
    .bind(binds.step_key)
    .fetch_one(&mut **tx)
    .await?)
}

/// A learning scope as the nullable columns the scope-binding queries compare.
struct ScopeBinds {
    kind: &'static str,
    department_id: Option<Uuid>,
    channel_id: Option<Uuid>,
    workflow_id: Option<Uuid>,
    step_key: Option<String>,
}

impl ScopeBinds {
    fn of(scope: &crate::domain::entities::learning::LearningScope) -> Self {
        use crate::domain::entities::learning::LearningScope;
        let mut binds = Self {
            kind: scope.kind_str(),
            department_id: None,
            channel_id: None,
            workflow_id: None,
            step_key: None,
        };
        match scope {
            LearningScope::Department { department_id } => {
                binds.department_id = Some(department_id.as_uuid());
            }
            LearningScope::Desk { channel_id } => binds.channel_id = Some(*channel_id),
            LearningScope::Step {
                workflow_id,
                step_key,
            } => {
                binds.workflow_id = Some(workflow_id.as_uuid());
                binds.step_key = Some(step_key.clone());
            }
        }
        binds
    }
}
