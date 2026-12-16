//! `propose_learning` checkpoint-backed dispatch (`plan/.archive/feedback-learning/02-capturing-feedback.md`).
//!
//! Follows `memory_tool_checkpoint.rs`'s exact lock order: `authorize_on` + `lock_owner`
//! (`companies FOR NO KEY UPDATE` -> `workflow_runs FOR UPDATE`), then verifies the saved
//! invocation, checks replay, checks live desk mode, deduplicates normalized text within the run,
//! enforces the 3-per-run suggestion cap, captures the signal, and commits the receipt into the
//! canonical harness checkpoint in the same transaction.
use std::time::Duration;

use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::*;
use crate::{
    application::{
        learning::limits,
        workflow::{
            agent::{AgentToolObservation, PreparedTool},
            learning_tools::*,
            tools::tool_error,
        },
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            learning::{LearningSignalAuthor, LearningSignalKind, LearningSignalScopeHint},
        },
        workflow::WorkflowId,
    },
    services::harness::runs::InvocationState,
};

struct LoadedCall {
    checkpoint: RunCheckpoint,
    completed: Option<Value>,
    agent_id: Uuid,
    agent_name: String,
}

#[async_trait]
impl ProposeLearningDispatch for PostgresPersistence {
    async fn propose_learning(
        &self,
        fence: WorkflowFence,
        call: ProposeLearningToolCall,
    ) -> AppResult<AgentToolObservation> {
        let bound = WriteBound::start("learning.tool.propose", policy()?);
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(&self.pool).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let result = propose_on(&mut tx, fence, &call, &bound).await;
                bound.end(tx, result).await
            }))
            .await;
        let result = match attempt {
            Attempt::Done(value) => value,
            Attempt::Failed(error) => return Err(error),
            Attempt::Ambiguous => return Err(bound.unresolved()),
        };
        Ok(AgentToolObservation::Completed(result))
    }
}

async fn load_call(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    call: &ProposeLearningToolCall,
    bound: &WriteBound,
) -> AppResult<LoadedCall> {
    authorize_on(tx, fence).await?;
    if !lock_owner(tx, fence, bound).await? {
        return Err(ownership_lost());
    }
    let saved = load_on(tx, fence).await?.ok_or_else(missing)?;
    live(tx, fence, bound).await?;
    let frozen = super::knowledge::frozen_selection(tx, fence).await?;
    if serde_json::to_value(
        crate::application::workflow::agent_contract::AgentSelectionIdentity::from_selection(
            &frozen.selection,
        ),
    )
    .map_err(|_| invalid())?
        != saved.workflow_prepared["selection"]
    {
        return Err(missing());
    }
    let tools: Vec<PreparedTool> =
        serde_json::from_value(saved.workflow_prepared["tools"].clone()).map_err(|_| invalid())?;
    let checkpoint = decode(saved.id, saved.checkpoint)?;
    let invocation =
        require_propose_learning_invocation(fence, &frozen.selection, &tools, &checkpoint, call)?;
    let completed = (invocation.state == InvocationState::Completed)
        .then(|| invocation.result.clone())
        .flatten();
    if completed.is_none() && saved.model_request_id.is_some() {
        return Err(AppError::Conflict("Model request is still active".into()));
    }
    let agent = frozen.selection.agent();
    Ok(LoadedCall {
        checkpoint,
        completed,
        agent_id: agent.agent_id.as_uuid(),
        agent_name: agent.key.as_str().to_owned(),
    })
}

async fn propose_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    call: &ProposeLearningToolCall,
    bound: &WriteBound,
) -> AppResult<End<Value>> {
    let loaded = load_call(tx, fence, call, bound).await?;
    if let Some(existing) = loaded.completed {
        return Ok(End::Rollback(existing));
    }

    let result = match parse_suggestion_arguments(&call.arguments) {
        Err(message) => tool_error(LEARNING_INVALID_INPUT, &message),
        Ok(parsed) => execute_suggestion_on(tx, fence, &loaded, parsed).await?,
    };

    commit_result_on(tx, fence, call, &loaded.checkpoint, &result, bound).await?;
    Ok(End::Commit(result))
}

async fn execute_suggestion_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    loaded: &LoadedCall,
    parsed: ParsedSuggestion,
) -> AppResult<Value> {
    let scope = fence.scope;
    if !super::super::learning_signals::run_desk_learning_enabled_on(tx, scope.company, scope.run)
        .await?
    {
        return Ok(tool_error(
            LEARNING_NOT_ENABLED,
            "Learning is not enabled for this desk.",
        ));
    }

    // Deduplicate identical normalized suggestion text within the same run without
    // consuming another of the 3 per-run suggestion slots.
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM learning_signals \
          WHERE company_id = $1 AND run_id = $2 AND kind = 'suggestion' AND text = $3 \
          LIMIT 1",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(&parsed.text)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(existing_id) = existing {
        return Ok(json!({
            "status": "queued",
            "signal": existing_id.to_string(),
        }));
    }

    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learning_signals \
          WHERE company_id = $1 AND run_id = $2 AND kind = 'suggestion'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if count >= limits::MAX_SUGGESTIONS_PER_RUN {
        return Ok(tool_error(
            LEARNING_SUGGESTION_LIMIT,
            "This run has already reached its 3 learning suggestions limit.",
        ));
    }

    #[derive(sqlx::FromRow)]
    struct RunMeta {
        workflow_id: Uuid,
        content_level: i16,
        step_id: String,
    }
    let meta: RunMeta = sqlx::query_as(
        "SELECT run.workflow_id, run.content_level::smallint AS content_level, execution.step_id \
           FROM workflow_runs AS run \
           JOIN workflow_executions AS execution \
             ON execution.company_id = run.company_id \
            AND execution.run_id = run.id \
            AND execution.id = $3 \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let access_level =
        AccessLevel::try_from(meta.content_level).map_err(|err| AppError::Internal(err.into()))?;
    let (workflow_id, step_key) = if parsed.scope == LearningSignalScopeHint::Step {
        (Some(WorkflowId::new(meta.workflow_id)), Some(meta.step_id))
    } else {
        (None, None)
    };

    let outcome = super::super::learning_signals::capture_signal_on(
        tx,
        super::super::learning_signals::SignalCaptureInput {
            company: scope.company,
            run: scope.run,
            workflow_id,
            step_key,
            kind: LearningSignalKind::Suggestion,
            decision_id: None,
            text: parsed.text,
            reason: Some(parsed.reason),
            scope_hint: Some(parsed.scope),
            expected_label: None,
            author: LearningSignalAuthor::agent(loaded.agent_id, loaded.agent_name.clone()),
            access_level,
        },
    )
    .await?;

    Ok(match outcome {
        super::super::learning_signals::CaptureOutcome::Inserted(id) => json!({
            "status": "queued",
            "signal": id.as_uuid().to_string(),
        }),
        super::super::learning_signals::CaptureOutcome::DroppedCap => tool_error(
            LEARNING_QUEUE_FULL,
            "This department's learning signal queue is full.",
        ),
        super::super::learning_signals::CaptureOutcome::Skipped
        | super::super::learning_signals::CaptureOutcome::Duplicate => tool_error(
            LEARNING_NOT_ENABLED,
            "Learning is not enabled for this desk.",
        ),
    })
}

async fn commit_result_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
    call: &ProposeLearningToolCall,
    checkpoint: &RunCheckpoint,
    result: &Value,
    bound: &WriteBound,
) -> AppResult<()> {
    let write = WorkflowCheckpointWrite {
        fence,
        checkpoint: checkpoint.run_id,
        expected_revision: checkpoint.revision,
        lease_policy: policy()?,
    };
    let update = WorkflowCheckpointUpdate::InvocationResult {
        invocation: call.invocation()?,
        result: result.clone(),
    };
    let changed = updates::update_on(tx, write, update, bound).await?;
    if !matches!(changed, End::Commit(WriteOutcome::Applied(_))) {
        return Err(ownership_lost());
    }
    live(tx, fence, bound).await?;
    Ok(())
}

fn policy() -> AppResult<LeasePolicy> {
    LeasePolicy::new(Duration::from_secs(6))
}

fn ownership_lost() -> AppError {
    AppError::Execution(crate::app_error::ExecutionFailure::OwnershipLost)
}
