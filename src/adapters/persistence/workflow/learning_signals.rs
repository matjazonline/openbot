//! Capturing feedback signals (`learning_signals`) from decisions, agent suggestions,
//! and root run failures (`plan/.archive/feedback-learning/02-capturing-feedback.md`).
//!
//! Lock-order invariant (`FBL-P02-B1-G1 / rev 2`):
//! - Callers never acquire `departments FOR UPDATE` inside `capture_signal_on`.
//! - Pending-cap accounting (`<= 500` per department) serializes on a 64-bit
//!   `pg_advisory_xact_lock(hashtextextended('learning_signals:' || company || ':' || department, 0))`
//!   before counting pending rows and either inserting or incrementing
//!   `departments.learning_cap_signals_dropped`.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::{
        learning::limits,
        workflow::{activation::ActivationRequest, agent::PreparedTool, exactness},
    },
    domain::{
        entities::{
            access_level::AccessLevel,
            learning::{
                LearningSignalAuthor, LearningSignalId, LearningSignalKind, LearningSignalScopeHint,
            },
        },
        workflow::{CompanyId, RunId, WorkflowId},
    },
    services::harness::runs::RunCheckpoint,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) enum CaptureOutcome {
    Inserted(LearningSignalId),
    Duplicate,
    Skipped,
    DroppedCap,
}

#[derive(Debug, Clone)]
pub(in crate::adapters::persistence::workflow) enum SignalCaptureContent {
    Run,
    Displayed { level: AccessLevel, exact: bool },
}

#[derive(Debug, Clone)]
pub(in crate::adapters::persistence::workflow) struct SignalCaptureInput {
    pub company: CompanyId,
    pub run: RunId,
    pub workflow_id: Option<WorkflowId>,
    pub step_key: Option<String>,
    pub kind: LearningSignalKind,
    pub decision_id: Option<Uuid>,
    pub text: String,
    pub reason: Option<String>,
    pub scope_hint: Option<LearningSignalScopeHint>,
    pub expected_label: Option<String>,
    pub author: LearningSignalAuthor,
    pub content: SignalCaptureContent,
}

/// Truncate a string to at most `max_bytes` UTF-8 bytes without splitting a character,
/// then trim surrounding whitespace.
pub(in crate::adapters::persistence::workflow) fn truncate_utf8_bytes(
    input: &str,
    max_bytes: usize,
) -> String {
    let trimmed = input.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim_end().to_owned()
}

/// Whether a workflow run sits on a desk whose effective learning mode is not `off`.
pub(in crate::adapters::persistence::workflow) async fn run_desk_learning_enabled_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<bool> {
    let enabled: Option<bool> = sqlx::query_scalar(
        "SELECT NOT run.is_learning_pass \
            AND channel.kind = 'desk' \
            AND public.learning_mode_effective(run.company_id, run.channel_id) IN ('review', 'auto') \
           FROM workflow_runs AS run \
           JOIN channels AS channel \
             ON channel.company_id = run.company_id \
            AND channel.id = run.channel_id \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    Ok(enabled.unwrap_or(false))
}

pub(in crate::adapters::persistence::workflow) async fn capture_signal_on(
    db: &mut PgConnection,
    input: SignalCaptureInput,
) -> AppResult<CaptureOutcome> {
    #[derive(sqlx::FromRow)]
    struct RunDesk {
        is_learning_pass: bool,
        content_exact: bool,
        content_level: i16,
        learning_external_input: bool,
        knowledge_ceiling: i16,
        channel_id: Option<Uuid>,
        channel_kind: Option<String>,
        department_id: Option<Uuid>,
        access_mode: Option<String>,
        effective_mode: Option<String>,
    }
    let Some(desk) = sqlx::query_as::<_, RunDesk>(
        "SELECT run.is_learning_pass, run.content_exact, run.learning_external_input, \
                run.knowledge_ceiling::smallint AS knowledge_ceiling, \
                run.content_level::smallint AS content_level, \
                run.channel_id, \
                channel.kind AS channel_kind, \
                channel.department_id, \
                channel.access_mode, \
                CASE WHEN run.channel_id IS NOT NULL \
                     THEN public.learning_mode_effective(run.company_id, run.channel_id) \
                     ELSE NULL END AS effective_mode \
           FROM workflow_runs AS run \
           LEFT JOIN channels AS channel \
             ON channel.company_id = run.company_id \
            AND channel.id = run.channel_id \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(input.company.as_uuid())
    .bind(input.run.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(CaptureOutcome::Skipped);
    };
    if desk.is_learning_pass {
        return Ok(CaptureOutcome::Skipped);
    }
    let (Some(channel_id), Some(department_id)) = (desk.channel_id, desk.department_id) else {
        return Ok(CaptureOutcome::Skipped);
    };
    if desk.channel_kind.as_deref() != Some("desk") {
        return Ok(CaptureOutcome::Skipped);
    }
    if matches!(desk.effective_mode.as_deref(), None | Some("off")) {
        return Ok(CaptureOutcome::Skipped);
    }

    let text = truncate_utf8_bytes(&input.text, limits::MAX_SIGNAL_TEXT_BYTES);
    if text.is_empty() {
        return Ok(CaptureOutcome::Skipped);
    }

    let external = desk.learning_external_input
        || desk.access_mode.as_deref() == Some("public")
        || super::external_audience::answers_external_on(db, input.company, input.run).await?;

    sqlx::query(
        "SELECT pg_advisory_xact_lock(\
            hashtextextended('learning_signals:' || $1::text || ':' || $2::text, 0))",
    )
    .bind(input.company.as_uuid())
    .bind(department_id)
    .execute(&mut *db)
    .await?;

    if let Some(decision_id) = input.decision_id {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM learning_signals \
              WHERE company_id = $1 AND decision_id = $2)",
        )
        .bind(input.company.as_uuid())
        .bind(decision_id)
        .fetch_one(&mut *db)
        .await?;
        if exists {
            return Ok(CaptureOutcome::Duplicate);
        }
    } else if input.kind == LearningSignalKind::RunFailure {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM learning_signals \
              WHERE company_id = $1 AND run_id = $2 AND kind = 'run_failure')",
        )
        .bind(input.company.as_uuid())
        .bind(input.run.as_uuid())
        .fetch_one(&mut *db)
        .await?;
        if exists {
            return Ok(CaptureOutcome::Duplicate);
        }
    }

    if !reserve_pending_on(db, input.company, department_id, external).await? {
        return Ok(CaptureOutcome::DroppedCap);
    }
    let (access_level, content_exact) = match input.content {
        SignalCaptureContent::Run => {
            let raw = if desk.content_exact {
                desk.content_level
            } else {
                desk.knowledge_ceiling
            };
            let level =
                AccessLevel::try_from(raw).map_err(|error| AppError::Internal(error.into()))?;
            (level, desk.content_exact)
        }
        SignalCaptureContent::Displayed { level, exact } => (level, exact),
    };

    let id = Uuid::new_v4();
    let author_json = serde_json::to_value(&input.author)
        .map_err(|err| AppError::Internal(format!("Failed to encode signal author: {err}")))?;
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO learning_signals ( \
            company_id, id, department_id, channel_id, run_id, workflow_id, step_key, \
            kind, decision_id, text, reason, scope_hint, expected_label, author, \
            external, access_level, content_exact \
         ) VALUES ( \
            $1, $2, $3, $4, $5, $6, $7, \
            $8, $9, $10, $11, $12, $13, $14, \
            $15, $16::smallint, $17 \
         ) \
         ON CONFLICT DO NOTHING \
         RETURNING id",
    )
    .bind(input.company.as_uuid())
    .bind(id)
    .bind(department_id)
    .bind(channel_id)
    .bind(input.run.as_uuid())
    .bind(input.workflow_id.map(WorkflowId::as_uuid))
    .bind(input.step_key.as_deref())
    .bind(input.kind.as_str())
    .bind(input.decision_id)
    .bind(&text)
    .bind(input.reason.as_deref())
    .bind(input.scope_hint.map(LearningSignalScopeHint::as_str))
    .bind(input.expected_label.as_deref())
    .bind(author_json)
    .bind(external)
    .bind(access_level.as_i16())
    .bind(content_exact)
    .fetch_optional(&mut *db)
    .await?;

    Ok(match inserted {
        Some(signal_id) => CaptureOutcome::Inserted(LearningSignalId::new(signal_id)),
        None => CaptureOutcome::Duplicate,
    })
}

/// Count pending and claimed signals so a pass can return its claims without exceeding
/// the queue limits. The destination's capture advisory lock must already be held.
pub(super) async fn reserve_pending_on(
    db: &mut PgConnection,
    company: CompanyId,
    department: Uuid,
    external: bool,
) -> AppResult<bool> {
    let (pending, outsiders): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE external) FROM learning_signals \
          WHERE company_id = $1 AND department_id = $2 AND state IN ('pending', 'claimed')",
    )
    .bind(company.as_uuid())
    .bind(department)
    .fetch_one(&mut *db)
    .await?;
    if pending < limits::MAX_PENDING_SIGNALS_PER_DEPARTMENT
        && (!external || outsiders < limits::MAX_PENDING_OUTSIDER_SIGNALS)
    {
        return Ok(true);
    }
    sqlx::query(
        "UPDATE departments SET learning_cap_signals_dropped = learning_cap_signals_dropped + 1 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(department)
    .execute(db)
    .await?;
    Ok(false)
}

/// Capture a `run_failure` signal for a failed root run on a desk with learning enabled.
///
/// Called from BOTH `escalations::run_failed_on` (after internal escalation/notification
/// suppression) and `recovery::route_failure` (when an authored `final_error -> $end`
/// route completes the run as `RunState::Failed`).
pub(in crate::adapters::persistence::workflow) async fn capture_run_failure_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    failure_code: &str,
) -> AppResult<CaptureOutcome> {
    let suppressed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_run_notification_origins \
          WHERE company_id = $1 AND run_id = $2)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    if suppressed {
        return Ok(CaptureOutcome::Skipped);
    }

    #[derive(sqlx::FromRow)]
    struct FailedRunRow {
        workflow_id: Uuid,
        parent_run_id: Option<Uuid>,
        state: String,
        content_exact: bool,
        step_id: String,
    }
    let Some(run) = sqlx::query_as::<_, FailedRunRow>(
        "SELECT run.workflow_id, run.parent_run_id, run.state, \
                run.content_exact, \
                execution.step_id \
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
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(CaptureOutcome::Skipped);
    };
    if run.state != "failed" || run.parent_run_id.is_some() {
        return Ok(CaptureOutcome::Skipped);
    }

    let tool_error = if run.content_exact {
        last_accounted_tool_error_on(db, scope).await?
    } else {
        None
    };

    let code = failure_code.trim();
    let code = if code.is_empty() { "unknown" } else { code };
    let text = match tool_error {
        Some(detail) => format!("Step {} failed ({code}): {detail}", run.step_id),
        None => format!("Step {} failed ({code})", run.step_id),
    };

    capture_signal_on(
        db,
        SignalCaptureInput {
            company: scope.company,
            run: scope.run,
            workflow_id: Some(WorkflowId::new(run.workflow_id)),
            step_key: Some(run.step_id),
            kind: LearningSignalKind::RunFailure,
            decision_id: None,
            text,
            reason: None,
            scope_hint: None,
            expected_label: None,
            author: LearningSignalAuthor::system(),
            content: SignalCaptureContent::Run,
        },
    )
    .await
}

async fn last_accounted_tool_error_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<Option<String>> {
    #[derive(sqlx::FromRow)]
    struct HarnessRow {
        workflow_prepared: Value,
        checkpoint: Value,
    }
    let Some(row) = sqlx::query_as::<_, HarnessRow>(
        "SELECT harness.workflow_prepared, harness.checkpoint \
           FROM task_harness_runs AS harness \
          WHERE harness.company_id = $1 \
            AND harness.meeting_erased_at IS NULL \
            AND harness.workflow_run_id = $2 \
            AND harness.workflow_execution_id = $3 \
          ORDER BY harness.updated_at DESC, harness.id DESC \
          LIMIT 1",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(None);
    };

    // Fallible decoding per src/adapters/persistence/AGENTS.md: malformed checkpoints
    // never abort failure settlement; omit tool detail instead.
    let Ok(checkpoint) = serde_json::from_value::<RunCheckpoint>(row.checkpoint) else {
        return Ok(None);
    };
    let Ok(tools) = serde_json::from_value::<Vec<PreparedTool>>(
        row.workflow_prepared
            .get("tools")
            .cloned()
            .unwrap_or(Value::Null),
    ) else {
        return Ok(None);
    };

    for saved in checkpoint.invocations.iter().rev() {
        let Some(result) = &saved.result else {
            continue;
        };
        let Some(error_detail) = extract_error_summary(result) else {
            continue;
        };
        let target = tools
            .iter()
            .find(|tool| tool.declared.as_str() == saved.call.tool_id.as_str())
            .map(|tool| &tool.target);
        if !exactness::tool_result_exact(target) {
            return Ok(None);
        }
        let summary = format!(
            "tool {} returned {}",
            saved.call.tool_id.as_str(),
            error_detail
        );
        return Ok(Some(truncate_utf8_bytes(
            &summary,
            limits::MAX_FAILURE_TOOL_ERROR_BYTES,
        )));
    }
    Ok(None)
}

fn extract_error_summary(result: &Value) -> Option<String> {
    let error = result.get("error")?;
    match error {
        Value::String(msg) => {
            let trimmed = msg.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        Value::Object(map) => {
            let code = map
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let message = map
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match (code, message) {
                (Some(c), Some(m)) => Some(format!("{c}: {m}")),
                (Some(c), None) => Some(c.to_owned()),
                (None, Some(m)) => Some(m.to_owned()),
                (None, None) => None,
            }
        }
        _ => None,
    }
}
