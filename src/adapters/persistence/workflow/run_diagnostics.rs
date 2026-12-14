//! `read_run_diagnostics` (`plan/.archive/agent-builder-debugging/03-run-diagnostics-tool.md`): read-only
//! run diagnostics over Phase `p02`'s bounded `step_tool_calls_on`, enforced with unit subtree
//! reach (`unit_reaches`), destination knowledge-level checks, and atomic content absorption.
use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Postgres, Transaction};

use super::persistence_bound::{Attempt, End, WriteBound};
use super::*;
use crate::app_error::{ExecutionFailure, KNOWLEDGE_AUDIENCE_BELOW_CONTENT};
use crate::application::workflow::actions::ActionScope;
use crate::application::workflow::agent::AgentToolObservation;
use crate::application::workflow::lease::{LeasePolicy, WorkflowFence};
use crate::application::workflow::run_diagnostics::{
    AttemptDiagnostics, DiagnosticsQuery, DiagnosticsToolTrail, MAX_DIAGNOSTICS_BYTES,
    RUN_DIAGNOSTICS_NOT_FOUND, RunDiagnostics, RunDiagnosticsDispatch, RunDiagnosticsToolCall,
    StepDiagnostics, parse_diagnostics_request, serialize_bounded,
};
use crate::application::workflow::run_views::{MAX_STEP_ITEMS, MAX_TOOL_CALL_FIELD_BYTES};
use crate::application::workflow::tools::tool_error;
use crate::entities::access_level::AccessLevel;
use crate::entities::department::DepartmentId;

fn not_found() -> AgentToolObservation {
    AgentToolObservation::Completed(tool_error(
        RUN_DIAGNOSTICS_NOT_FOUND,
        "No accessible run found",
    ))
}

fn knowledge_refusal() -> AgentToolObservation {
    AgentToolObservation::Completed(tool_error(
        KNOWLEDGE_AUDIENCE_BELOW_CONTENT,
        "This run's destination cannot receive the target run's content level",
    ))
}

enum ReadOutcome {
    Refused(AgentToolObservation),
    Diagnostics(RunDiagnostics),
}

#[cfg(test)]
pub(super) mod test_hooks {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    use tokio::sync::Notify;
    use uuid::Uuid;

    type PauseSlot = (Arc<Notify>, Arc<Notify>);

    fn slots() -> &'static Mutex<HashMap<Uuid, PauseSlot>> {
        static SLOTS: OnceLock<Mutex<HashMap<Uuid, PauseSlot>>> = OnceLock::new();
        SLOTS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Pause the next `read_run_diagnostics` call on `target_run` after its pre-read visibility
    /// check passes and before `load_diagnostics_on` queries executions/checkpoints.
    pub(in crate::adapters::persistence::workflow) fn arm_before_load(
        target_run: Uuid,
    ) -> (Arc<Notify>, Arc<Notify>) {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        slots()
            .lock()
            .unwrap()
            .insert(target_run, (entered.clone(), release.clone()));
        (entered, release)
    }

    pub(super) async fn maybe_pause_before_load(target_run: Uuid) {
        let slot = slots().lock().unwrap().remove(&target_run);
        if let Some((entered, release)) = slot {
            entered.notify_one();
            release.notified().await;
        }
    }
}

#[derive(sqlx::FromRow)]
struct CallerRunRow {
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    knowledge_ceiling: i16,
    content_level: i16,
}

#[derive(sqlx::FromRow)]
struct TargetRunRow {
    id: Uuid,
    state: String,
    waiting_reason: Option<String>,
    created_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    terminal_execution_id: Option<Uuid>,
    content_level: i16,
    own_unit: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct StepRow {
    id: Uuid,
    step_id: String,
    activation: i64,
    committed_route: Option<String>,
    route_target: Option<String>,
    completed_at: Option<DateTime<Utc>>,
}

#[derive(sqlx::FromRow)]
struct AttemptRow {
    attempt_number: i32,
    status: String,
    stop_reason: Option<String>,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    workflow_failure_class: Option<String>,
    workflow_failure_code: Option<String>,
}

#[async_trait]
impl RunDiagnosticsDispatch for PostgresPersistence {
    async fn read_run_diagnostics(
        &self,
        fence: WorkflowFence,
        call: RunDiagnosticsToolCall,
    ) -> AppResult<AgentToolObservation> {
        let query = match parse_diagnostics_request(&call.arguments) {
            Ok(query) => query,
            Err(message) => {
                return Ok(AgentToolObservation::Completed(tool_error(
                    "invalid_input",
                    message,
                )));
            }
        };
        let policy = LeasePolicy::new(Duration::from_secs(6))?;
        let bound = WriteBound::start("workflow.run_diagnostics", policy);
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(&self.pool).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let result = read_run_diagnostics_on(&mut tx, fence, query, &bound).await;
                bound.end(tx, result).await
            }))
            .await;
        let outcome = match attempt {
            Attempt::Done(outcome) => outcome,
            Attempt::Failed(error) => return Err(error),
            // A possibly committed level rise grants no model continuation; replay resolves it.
            Attempt::Ambiguous => return Err(bound.unresolved()),
        };
        match outcome {
            ReadOutcome::Refused(observation) => Ok(observation),
            ReadOutcome::Diagnostics(diagnostics) => {
                let payload = serialize_bounded(diagnostics, MAX_DIAGNOSTICS_BYTES)?;
                Ok(AgentToolObservation::Completed(payload))
            }
        }
    }
}

async fn read_run_diagnostics_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    query: DiagnosticsQuery,
    bound: &WriteBound,
) -> AppResult<End<ReadOutcome>> {
    if !super::lease::lock_fence(tx, fence, bound.server_timeout()).await? {
        return Err(AppError::Execution(ExecutionFailure::OwnershipLost));
    }
    require_live_fence(tx, fence, bound).await?;

    let company = fence.scope.company;
    let caller_run = fence.scope.run;
    let caller: CallerRunRow = sqlx::query_as(
        "SELECT run.channel_id, run.principal_id, run.thread_id, \
                run.knowledge_ceiling::smallint AS knowledge_ceiling, \
                run.content_level::smallint AS content_level \
           FROM workflow_runs AS run \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company.as_uuid())
    .bind(caller_run.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::Execution(ExecutionFailure::OwnershipLost))?;

    let Some(caller_unit) = super::provisioning::run_unit_on(
        tx,
        ActionScope {
            company,
            run: caller_run,
            execution: fence.scope.execution,
        },
    )
    .await?
    else {
        return Ok(End::Rollback(ReadOutcome::Refused(not_found())));
    };

    let Some(target) =
        resolve_target_on(tx, company, caller_run, &caller, caller_unit, query).await?
    else {
        return Ok(End::Rollback(ReadOutcome::Refused(not_found())));
    };

    let caller_levels =
        super::knowledge::stored_levels(caller.knowledge_ceiling, caller.content_level)?;
    let pre_level = AccessLevel::try_from(target.content_level)
        .map_err(|error| AppError::Internal(error.into()))?;
    // Pre-check before touching executions/checkpoints so disallowed targets never read payloads.
    if !target_visible_on(tx, company, caller_run, caller_levels, pre_level).await? {
        return Ok(End::Rollback(ReadOutcome::Refused(knowledge_refusal())));
    }

    #[cfg(test)]
    test_hooks::maybe_pause_before_load(target.id).await;

    let target_id = target.id;
    let diagnostics = load_diagnostics_on(tx, company, target).await?;

    // Post-read re-check under READ COMMITTED: both content_level (non-decreasing) and
    // content_exact (non-increasing) are monotonic and written before/with checkpoints, so
    // re-checking after load bounds every returned tool trail and any concurrent thread reader
    // drop before absorbing and committing.
    let Some((post_level_raw, post_exact)): Option<(i16, bool)> = sqlx::query_as(
        "SELECT run.content_level::smallint, run.content_exact \
           FROM workflow_runs AS run \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company.as_uuid())
    .bind(target_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(End::Rollback(ReadOutcome::Refused(not_found())));
    };
    let post_level =
        AccessLevel::try_from(post_level_raw).map_err(|error| AppError::Internal(error.into()))?;
    if !target_visible_on(tx, company, caller_run, caller_levels, post_level).await? {
        return Ok(End::Rollback(ReadOutcome::Refused(knowledge_refusal())));
    }

    super::knowledge::absorb_content_on(tx, company, caller_run, post_level, post_exact).await?;
    require_live_fence(tx, fence, bound).await?;
    Ok(End::Commit(ReadOutcome::Diagnostics(diagnostics)))
}

async fn target_visible_on(
    db: &mut PgConnection,
    company: CompanyId,
    caller_run: RunId,
    caller_levels: crate::entities::access_level::RunKnowledge,
    target_level: AccessLevel,
) -> AppResult<bool> {
    let destination = super::knowledge::destination_level_on(db, company, caller_run).await?;
    let max_readable = caller_levels.ceiling().min(destination);
    Ok(destination >= caller_levels.content() && target_level <= max_readable)
}

async fn require_live_fence(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    bound: &WriteBound,
) -> AppResult<()> {
    if super::lease::live_window(tx, fence, bound.started())
        .await?
        .is_none()
    {
        return Err(AppError::Execution(ExecutionFailure::OwnershipLost));
    }
    Ok(())
}

async fn resolve_target_on(
    db: &mut PgConnection,
    company: CompanyId,
    caller_run: RunId,
    caller: &CallerRunRow,
    caller_unit: DepartmentId,
    query: DiagnosticsQuery,
) -> AppResult<Option<TargetRunRow>> {
    match query {
        DiagnosticsQuery::ById(target_id) => {
            let row: Option<TargetRunRow> = sqlx::query_as(
                "SELECT run.id, run.state, run.waiting_reason, run.created_at, run.finished_at, \
                        run.terminal_execution_id, run.content_level::smallint AS content_level, \
                        scope.unit_id AS own_unit \
                   FROM workflow_runs AS run \
                   LEFT JOIN workflow_run_scopes AS scope \
                     ON scope.company_id = run.company_id AND scope.run_id = run.id \
                    AND scope.acting_principal_id IS NULL AND scope.access = 'write' AND scope.own \
                  WHERE run.company_id = $1 AND run.id = $2",
            )
            .bind(company.as_uuid())
            .bind(target_id.as_uuid())
            .fetch_optional(&mut *db)
            .await?;
            let Some(row) = row else {
                return Ok(None);
            };
            let Some(target_unit) = row.own_unit else {
                return Ok(None);
            };
            let reaches: bool = sqlx::query_scalar("SELECT unit_reaches($1, $2, $3)")
                .bind(company.as_uuid())
                .bind(target_unit)
                .bind(caller_unit.as_uuid())
                .fetch_one(db)
                .await?;
            Ok(reaches.then_some(row))
        }
        DiagnosticsQuery::LatestFailed => {
            if let Some(thread_id) = caller.thread_id {
                let in_thread: Option<TargetRunRow> = sqlx::query_as(LATEST_FAILED_IN_THREAD_SQL)
                    .bind(company.as_uuid())
                    .bind(caller_run.as_uuid())
                    .bind(thread_id)
                    .bind(caller.channel_id)
                    .bind(caller.principal_id)
                    .bind(caller_unit.as_uuid())
                    .fetch_optional(&mut *db)
                    .await?;
                if in_thread.is_some() {
                    return Ok(in_thread);
                }
            }
            if caller.channel_id.is_some() || caller.principal_id.is_some() {
                let on_desk: Option<TargetRunRow> = sqlx::query_as(LATEST_FAILED_ON_DESK_SQL)
                    .bind(company.as_uuid())
                    .bind(caller_run.as_uuid())
                    .bind(caller.channel_id)
                    .bind(caller.principal_id)
                    .bind(caller_unit.as_uuid())
                    .fetch_optional(db)
                    .await?;
                return Ok(on_desk);
            }
            Ok(None)
        }
    }
}

const LATEST_FAILED_IN_THREAD_SQL: &str = "\
SELECT run.id, run.state, run.waiting_reason, run.created_at, run.finished_at,
       run.terminal_execution_id, run.content_level::smallint AS content_level,
       scope.unit_id AS own_unit
  FROM workflow_runs AS run
  JOIN workflow_run_scopes AS scope
    ON scope.company_id = run.company_id AND scope.run_id = run.id
   AND scope.acting_principal_id IS NULL AND scope.access = 'write' AND scope.own
 WHERE run.company_id = $1
   AND run.id <> $2
   AND run.state = 'failed'
   AND run.thread_id = $3
   AND run.channel_id IS NOT DISTINCT FROM $4
   AND run.principal_id IS NOT DISTINCT FROM $5
   AND unit_reaches($1, scope.unit_id, $6)
 ORDER BY COALESCE(run.finished_at, run.created_at) DESC, run.id DESC
 LIMIT 1";

const LATEST_FAILED_ON_DESK_SQL: &str = "\
SELECT run.id, run.state, run.waiting_reason, run.created_at, run.finished_at,
       run.terminal_execution_id, run.content_level::smallint AS content_level,
       scope.unit_id AS own_unit
  FROM workflow_runs AS run
  JOIN workflow_run_scopes AS scope
    ON scope.company_id = run.company_id AND scope.run_id = run.id
   AND scope.acting_principal_id IS NULL AND scope.access = 'write' AND scope.own
 WHERE run.company_id = $1
   AND run.id <> $2
   AND run.state = 'failed'
   AND run.channel_id IS NOT DISTINCT FROM $3
   AND run.principal_id IS NOT DISTINCT FROM $4
   AND unit_reaches($1, scope.unit_id, $5)
 ORDER BY COALESCE(run.finished_at, run.created_at) DESC, run.id DESC
 LIMIT 1";

const EXECUTIONS_SQL: &str = "\
SELECT execution.id, execution.step_id, execution.activation,
       execution.committed_route, execution.route_target, execution.completed_at
  FROM workflow_executions AS execution
 WHERE execution.company_id = $1 AND execution.run_id = $2
 ORDER BY execution.created_at ASC, execution.activation ASC, execution.id ASC
 LIMIT $3";

const STEP_ATTEMPTS_SQL: &str = "\
SELECT attempt.attempt_number, attempt.status, attempt.stop_reason,
       attempt.started_at, attempt.finished_at,
       attempt.workflow_failure_class, attempt.workflow_failure_code
  FROM background_tasks AS task
  JOIN workflow_executions AS execution
    ON execution.company_id = task.company_id AND execution.id = task.workflow_execution_id
  JOIN task_attempts AS attempt ON attempt.task_id = task.id
 WHERE task.company_id = $1 AND execution.run_id = $2 AND task.workflow_execution_id = $3
 ORDER BY attempt.started_at ASC, attempt.attempt_number ASC
 LIMIT $4";

const TERMINAL_FAILURE_CODE_SQL: &str = "\
SELECT attempt.workflow_failure_code
  FROM background_tasks AS task
  JOIN workflow_executions AS execution
    ON execution.company_id = task.company_id AND execution.id = task.workflow_execution_id
  JOIN task_attempts AS attempt ON attempt.task_id = task.id
 WHERE task.company_id = $1
   AND execution.run_id = $2
   AND task.workflow_execution_id = $3
   AND attempt.workflow_failure_code IS NOT NULL
 ORDER BY attempt.started_at DESC, attempt.attempt_number DESC
 LIMIT 1";

fn build_attempt_diagnostics(attempt: AttemptRow) -> AttemptDiagnostics {
    let failure = match (
        attempt.workflow_failure_class.as_deref(),
        attempt.workflow_failure_code.as_deref(),
    ) {
        (Some(class), Some(code)) => Some(format!("{class}: {code}")),
        (Some(class), None) => Some(class.to_owned()),
        (None, Some(code)) => Some(code.to_owned()),
        (None, None) => None,
    };
    AttemptDiagnostics {
        number: attempt.attempt_number,
        status: attempt.status,
        stop_reason: attempt.stop_reason,
        failure,
        failure_class: attempt.workflow_failure_class,
        failure_code: attempt.workflow_failure_code,
        started_at: attempt.started_at,
        finished_at: attempt.finished_at,
    }
}

async fn load_diagnostics_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: TargetRunRow,
) -> AppResult<RunDiagnostics> {
    let target_run = RunId::new(target.id);
    let step_limit = usize::try_from(MAX_STEP_ITEMS).map_err(|_| invalid())?;
    let mut step_rows: Vec<StepRow> = sqlx::query_as(EXECUTIONS_SQL)
        .bind(company.as_uuid())
        .bind(target.id)
        .bind(MAX_STEP_ITEMS + 1)
        .fetch_all(&mut *db)
        .await?;
    let mut truncated = step_rows.len() > step_limit;
    step_rows.truncate(step_limit);

    let mut steps = Vec::with_capacity(step_rows.len());
    for row in step_rows {
        let mut attempt_rows: Vec<AttemptRow> = sqlx::query_as(STEP_ATTEMPTS_SQL)
            .bind(company.as_uuid())
            .bind(target.id)
            .bind(row.id)
            .bind(MAX_STEP_ITEMS + 1)
            .fetch_all(&mut *db)
            .await?;
        if attempt_rows.len() > step_limit {
            truncated = true;
            attempt_rows.truncate(step_limit);
        }
        let attempts = attempt_rows
            .into_iter()
            .map(build_attempt_diagnostics)
            .collect();

        let trail = super::run_view_calls::step_tool_calls_on(
            &mut *db,
            company,
            target_run,
            row.id,
            MAX_STEP_ITEMS,
            MAX_TOOL_CALL_FIELD_BYTES,
        )
        .await?;
        if trail.truncated
            || trail
                .calls
                .iter()
                .any(|call| call.arguments_truncated || call.result_truncated)
        {
            truncated = true;
        }
        let tool_calls = (!trail.calls.is_empty()).then(|| DiagnosticsToolTrail::from(trail));

        steps.push(StepDiagnostics {
            execution_id: row.id,
            step: row.step_id,
            activation: row.activation,
            committed_route: row.committed_route,
            route_target: row.route_target,
            completed_at: row.completed_at,
            attempts,
            tool_calls,
        });
    }

    // Only failed runs report a top-level failure_code, derived strictly from the latest failed
    // attempt of terminal_execution_id (unaffected by step/attempt truncation or retried attempts
    // on succeeded/running runs).
    let failure_code: Option<String> = if target.state == "failed" {
        match target.terminal_execution_id {
            Some(terminal_execution_id) => sqlx::query_scalar(TERMINAL_FAILURE_CODE_SQL)
                .bind(company.as_uuid())
                .bind(target.id)
                .bind(terminal_execution_id)
                .fetch_optional(&mut *db)
                .await?
                .flatten(),
            None => None,
        }
    } else {
        None
    };

    Ok(RunDiagnostics {
        run_id: target.id,
        state: target.state,
        waiting_reason: target.waiting_reason,
        created_at: target.created_at,
        finished_at: target.finished_at,
        failure_code,
        steps,
        truncated,
    })
}
