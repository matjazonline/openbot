//! Thread failure note (`plan/.archive/agent-builder-debugging/04-failure-note-in-thread.md`).
//!
//! When a root workflow run attached to a thread transitions to `failed`, files one `system_event`
//! message on that thread in the same transaction. Includes the last tool error of the failing
//! attempt's final model turn only when the thread's audience may see the run's `content_level`,
//! skipping the checkpoint query completely otherwise.
use sqlx::PgConnection;

use super::*;
use crate::adapters::persistence::thread::{MessageStampSource, insert_message_on};
use crate::application::ports::thread::{MessageAuthorWrite, MessageWrite};
use crate::application::workflow::activation::ActivationRequest;
use crate::application::workflow::run_failure_note::{LastToolError, format_failure_note};
use crate::domain::workflow::FailureCode;
use crate::entities::access_level::AccessLevel;
use crate::entities::correlation::CorrelationId;
use crate::entities::message::{MessageDirection, MessageRole};

#[cfg(test)]
pub(super) mod test_hooks {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use uuid::Uuid;

    fn counts() -> &'static Mutex<HashMap<Uuid, usize>> {
        static COUNTS: OnceLock<Mutex<HashMap<Uuid, usize>>> = OnceLock::new();
        COUNTS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(super) fn record_checkpoint_query(run_id: Uuid) {
        *counts().lock().unwrap().entry(run_id).or_insert(0) += 1;
    }

    pub(in crate::adapters::persistence::workflow) fn checkpoint_query_count(
        run_id: Uuid,
    ) -> usize {
        counts().lock().unwrap().get(&run_id).copied().unwrap_or(0)
    }
}

#[derive(sqlx::FromRow)]
struct FailedRunFacts {
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Uuid,
    correlation_id: Uuid,
    content_level: i16,
    step_id: String,
}

#[derive(sqlx::FromRow)]
struct LastToolErrorRow {
    tool_id: String,
    error_code: Option<String>,
    error_message: Option<String>,
}

const FAILED_ROOT_RUN_SQL: &str = "\
SELECT run.channel_id, run.principal_id, run.thread_id, run.correlation_id,
       run.content_level::smallint AS content_level, execution.step_id
  FROM workflow_runs AS run
  JOIN workflow_executions AS execution
    ON execution.company_id = run.company_id
   AND execution.run_id = run.id
   AND execution.id = $3
 WHERE run.company_id = $1
   AND run.id = $2
   AND run.state = 'failed'
   AND run.terminal_execution_id = $3
   AND run.parent_run_id IS NULL
   AND run.thread_id IS NOT NULL";

const LAST_TOOL_ERROR_SQL: &str = "\
WITH latest_harness AS (
    SELECT harness.checkpoint
      FROM task_harness_runs AS harness
     WHERE harness.company_id = $1
       AND harness.workflow_run_id = $2
       AND harness.workflow_execution_id = $3
     ORDER BY harness.created_at DESC, harness.id DESC
     LIMIT 1
),
invocations AS (
    SELECT invocation.value->'call'->>'invocation_id' AS invocation_id,
           CASE
               WHEN invocation.value->'result' IS NULL
                 OR invocation.value->'result' = 'null'::jsonb
               THEN NULL
               ELSE invocation.value->'result'
           END AS result_json
      FROM latest_harness AS latest
      CROSS JOIN LATERAL jsonb_array_elements(
          COALESCE(latest.checkpoint->'invocations', '[]'::jsonb)
      ) AS invocation(value)
),
calls AS (
    SELECT (turn.ordinality - 1)::integer AS turn,
           (call.ordinality - 1)::integer AS ordinal,
           COALESCE(call.value->>'tool_id', '') AS tool_id,
           CASE
               WHEN jsonb_typeof(invocation.result_json->'error') = 'object'
               THEN left(invocation.result_json->'error'->>'code', 128)
               ELSE NULL
           END AS error_code,
           CASE
               WHEN jsonb_typeof(invocation.result_json->'error') = 'object'
               THEN left(invocation.result_json->'error'->>'message', 512)
               ELSE NULL
           END AS error_message
      FROM latest_harness AS latest
      CROSS JOIN LATERAL jsonb_array_elements(
          COALESCE(latest.checkpoint->'turns', '[]'::jsonb)
      ) WITH ORDINALITY AS turn(value, ordinality)
      CROSS JOIN LATERAL jsonb_array_elements(
          COALESCE(turn.value->'calls', '[]'::jsonb)
      ) WITH ORDINALITY AS call(value, ordinality)
      LEFT JOIN invocations AS invocation
        ON invocation.invocation_id = call.value->>'invocation_id'
),
final_turn AS (
    SELECT (jsonb_array_length(COALESCE(latest.checkpoint->'turns', '[]'::jsonb)) - 1)::integer
             AS turn
      FROM latest_harness AS latest
)
-- Only an error of the final model turn: an earlier refusal the model recovered from is not
-- why the run failed (fix-review 1.6).
SELECT call.tool_id, call.error_code, call.error_message
  FROM calls AS call
  JOIN final_turn ON final_turn.turn = call.turn
 WHERE call.error_code IS NOT NULL OR call.error_message IS NOT NULL
 ORDER BY call.ordinal DESC
 LIMIT 1";

/// File one `system_event` failure note on the root run's thread, inside the same transaction
/// that just transitioned `workflow_runs.state` to `'failed'`.
pub(super) async fn file_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    reason: &FailureCode,
) -> AppResult<()> {
    let facts: Option<FailedRunFacts> = sqlx::query_as(FAILED_ROOT_RUN_SQL)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .fetch_optional(&mut *db)
        .await?;
    let Some(facts) = facts else {
        return Ok(());
    };

    // Callers pass the authoritative terminal FailureCode for this transition (matching
    // task_attempts.workflow_failure_code on live attempt failures without being shadowed by an
    // earlier retryable attempt's code when a pending job later fails).
    let failure_code = reason.as_str();

    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: facts.channel_id,
        principal_id: facts.principal_id,
        thread_id: Some(facts.thread_id),
    })?;
    let audience = knowledge::thread_audience_on(db, scope.company, association).await?;
    let content_level = AccessLevel::try_from(facts.content_level)
        .map_err(|error| AppError::Internal(error.into()))?;

    let last_error = if content_level <= audience {
        last_tool_error_on(db, scope).await?
    } else {
        None
    };

    let body = format_failure_note(&facts.step_id, failure_code, last_error.as_ref());
    let stamp = if last_error.is_some() && content_level > AccessLevel::PUBLIC {
        MessageStampSource::Relay {
            level: content_level,
            exact: false,
        }
    } else {
        MessageStampSource::Public
    };

    // MessageWrite::internal with MessageRole::System maps to ThreadEntryKind::SystemEvent.
    // Direction is Outbound: a failure note is platform feedback out to the thread, not inbound
    // system ingress directed at a private agent (which private_agent_notice_message_guard guards).
    let note = MessageWrite::internal(
        facts.thread_id,
        MessageAuthorWrite::Platform,
        format!("Run failed at step {}", facts.step_id),
        body,
        MessageDirection::Outbound,
        MessageRole::System,
        CorrelationId::from(facts.correlation_id),
    );
    insert_message_on(db, &note, stamp).await?;
    Ok(())
}

async fn last_tool_error_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<Option<LastToolError>> {
    #[cfg(test)]
    test_hooks::record_checkpoint_query(scope.run.as_uuid());

    let row: Option<LastToolErrorRow> = sqlx::query_as(LAST_TOOL_ERROR_SQL)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .fetch_optional(db)
        .await?;
    Ok(row.map(|row| LastToolError {
        tool_id: row.tool_id,
        error_code: row.error_code,
        error_message: row.error_message,
    }))
}
