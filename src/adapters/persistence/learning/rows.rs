//! Row decoders, read queries, and provenance helpers for `learnings`.
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        creation::{CreationProvenance, CreatorType},
        department::DepartmentId,
        learning::{
            DepartmentLearningSettings, DeskLearningSettings, Learning, LearningId, LearningKind,
            LearningMode, LearningModeChange, LearningOrigin, LearningRetireReason, LearningScope,
            LearningState,
        },
    },
};

pub(super) const LEARNING_COLUMNS: &str = "learning.id, learning.company_id, learning.scope, \
    learning.department_id, learning.channel_id, learning.workflow_id, learning.step_key, \
    learning.kind, learning.text, learning.label, learning.access_level::smallint AS access_level, \
    learning.origin, learning.decision_id, learning.pass_run_id, learning.created_by, \
    learning.created_at, learning.state, learning.retired_at, learning.retired_by, \
    learning.retired_reason, learning.replaces_id, learning.folded_into";

#[derive(sqlx::FromRow)]
pub(super) struct LearningDb {
    pub id: Uuid,
    pub company_id: Uuid,
    pub scope: String,
    pub department_id: Option<Uuid>,
    pub channel_id: Option<Uuid>,
    pub workflow_id: Option<Uuid>,
    pub step_key: Option<String>,
    pub kind: String,
    pub text: String,
    pub label: Option<String>,
    pub access_level: i16,
    pub origin: String,
    pub decision_id: Option<Uuid>,
    pub pass_run_id: Option<Uuid>,
    pub created_by: Value,
    pub created_at: DateTime<Utc>,
    pub state: String,
    pub retired_at: Option<DateTime<Utc>>,
    pub retired_by: Option<Value>,
    pub retired_reason: Option<String>,
    pub replaces_id: Option<Uuid>,
    pub folded_into: Option<Uuid>,
}

impl TryFrom<LearningDb> for Learning {
    type Error = AppError;

    fn try_from(row: LearningDb) -> AppResult<Self> {
        let scope = match row.scope.as_str() {
            "department" => LearningScope::Department {
                department_id: DepartmentId::new(
                    row.department_id
                        .ok_or_else(|| AppError::Internal("Missing department_id".into()))?,
                ),
            },
            "desk" => LearningScope::Desk {
                channel_id: row
                    .channel_id
                    .ok_or_else(|| AppError::Internal("Missing channel_id".into()))?,
            },
            "step" => LearningScope::Step {
                workflow_id: WorkflowId::new(
                    row.workflow_id
                        .ok_or_else(|| AppError::Internal("Missing workflow_id".into()))?,
                ),
                step_key: row
                    .step_key
                    .ok_or_else(|| AppError::Internal("Missing step_key".into()))?,
            },
            other => {
                return Err(AppError::Internal(format!(
                    "Invalid learning scope '{other}'"
                )));
            }
        };
        let kind = LearningKind::parse(&row.kind)
            .ok_or_else(|| AppError::Internal(format!("Invalid learning kind '{}'", row.kind)))?;
        let access_level = AccessLevel::try_from(row.access_level)
            .map_err(|err| AppError::Internal(err.into()))?;
        let origin = match row.origin.as_str() {
            "manual" => LearningOrigin::Manual,
            "reviewed" => LearningOrigin::Reviewed {
                decision_id: row
                    .decision_id
                    .ok_or_else(|| AppError::Internal("Missing decision_id".into()))?,
            },
            "automatic" => LearningOrigin::Automatic {
                pass_run_id: row
                    .pass_run_id
                    .ok_or_else(|| AppError::Internal("Missing pass_run_id".into()))?,
            },
            other => {
                return Err(AppError::Internal(format!(
                    "Invalid learning origin '{other}'"
                )));
            }
        };
        let created_by: CreationProvenance = serde_json::from_value(row.created_by)
            .map_err(|err| AppError::Internal(format!("Invalid created_by: {err}")))?;
        let state = match row.state.as_str() {
            "active" => LearningState::Active,
            "retired" => {
                let retired_at = row
                    .retired_at
                    .ok_or_else(|| AppError::Internal("Missing retired_at".into()))?;
                let retired_by: CreationProvenance = serde_json::from_value(
                    row.retired_by
                        .ok_or_else(|| AppError::Internal("Missing retired_by".into()))?,
                )
                .map_err(|err| AppError::Internal(format!("Invalid retired_by: {err}")))?;
                let reason = row
                    .retired_reason
                    .as_deref()
                    .and_then(LearningRetireReason::parse)
                    .ok_or_else(|| AppError::Internal("Invalid retired_reason".into()))?;
                LearningState::Retired {
                    retired_at,
                    retired_by,
                    reason,
                }
            }
            other => {
                return Err(AppError::Internal(format!(
                    "Invalid learning state '{other}'"
                )));
            }
        };
        Ok(Learning {
            id: LearningId::new(row.id),
            company_id: row.company_id,
            scope,
            kind,
            text: row.text,
            label: row.label,
            access_level,
            origin,
            created_by,
            created_at: row.created_at,
            state,
            replaces_id: row.replaces_id.map(LearningId::new),
            folded_into: row.folded_into,
        })
    }
}

pub(in crate::adapters::persistence) async fn actor_provenance_on(
    db: &mut PgConnection,
    actor_id: Uuid,
) -> AppResult<CreationProvenance> {
    let display: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(NULLIF(btrim(username::text), ''), NULLIF(btrim(email::text), ''), 'Member') \
           FROM users WHERE id = $1",
    )
    .bind(actor_id)
    .fetch_optional(db)
    .await?;
    Ok(CreationProvenance {
        actor_type: CreatorType::User,
        actor_id: Some(actor_id),
        actor_name: display.unwrap_or_else(|| "Member".into()),
    })
}

fn decode_mode_change(
    revision: i64,
    changed_by: Option<Uuid>,
    changed_at: Option<DateTime<Utc>>,
    reason: Option<String>,
) -> AppResult<Option<LearningModeChange>> {
    if revision == 0 {
        return Ok(None);
    }
    Ok(Some(LearningModeChange {
        changed_by: changed_by.ok_or_else(|| AppError::Internal("Missing changed_by".into()))?,
        changed_at: changed_at.ok_or_else(|| AppError::Internal("Missing changed_at".into()))?,
        reason: reason.ok_or_else(|| AppError::Internal("Missing mode change reason".into()))?,
    }))
}

pub(super) async fn department_settings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<Option<DepartmentLearningSettings>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        learning_mode: String,
        learning_revision: i64,
        learning_mode_changed_by: Option<Uuid>,
        learning_mode_changed_at: Option<DateTime<Utc>>,
        learning_mode_change_reason: Option<String>,
        learning_signals_dropped: i64,
        learning_last_signals_dropped: i64,
        learning_last_skipped_above_level: i32,
        learning_pass_run_id: Option<Uuid>,
        learning_pass_binding_id: Option<Uuid>,
        learning_pass_schedule_id: Option<Uuid>,
        learning_analyst_agent_id: Option<Uuid>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT department.id, department.learning_mode, department.learning_revision, \
                department.learning_mode_changed_by, department.learning_mode_changed_at, \
                department.learning_mode_change_reason, department.learning_signals_dropped, \
                department.learning_last_signals_dropped, department.learning_last_skipped_above_level, \
                department.learning_pass_run_id, department.learning_pass_binding_id, \
                department.learning_pass_schedule_id, department.learning_analyst_agent_id \
           FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let mode = LearningMode::parse(&row.learning_mode).ok_or_else(|| {
        AppError::Internal(format!("Invalid department mode '{}'", row.learning_mode))
    })?;
    let changed = decode_mode_change(
        row.learning_revision,
        row.learning_mode_changed_by,
        row.learning_mode_changed_at,
        row.learning_mode_change_reason,
    )?;
    let (pass_config, last_pass) = super::pass::load_pass_details_on(
        tx,
        company,
        row.learning_pass_run_id,
        row.learning_pass_binding_id,
        row.learning_pass_schedule_id,
        row.learning_analyst_agent_id,
    )
    .await?;
    Ok(Some(DepartmentLearningSettings {
        department_id: DepartmentId::new(row.id),
        mode,
        revision: row.learning_revision,
        changed,
        signals_dropped: row.learning_signals_dropped,
        last_signals_dropped: row.learning_last_signals_dropped,
        last_skipped_above_level: row.learning_last_skipped_above_level,
        pass_config,
        last_pass,
    }))
}

pub(super) async fn desk_settings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    channel_id: Uuid,
) -> AppResult<Option<DeskLearningSettings>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        department_id: Uuid,
        access_mode: String,
        department_mode: String,
        override_mode: Option<String>,
        effective_mode: String,
        learning_revision: i64,
        learning_mode_changed_by: Option<Uuid>,
        learning_mode_changed_at: Option<DateTime<Utc>>,
        learning_mode_change_reason: Option<String>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT channel.id, channel.department_id, channel.access_mode, \
                department.learning_mode AS department_mode, \
                channel.learning_mode AS override_mode, \
                public.learning_mode_effective(channel.company_id, channel.id) AS effective_mode, \
                channel.learning_revision, channel.learning_mode_changed_by, \
                channel.learning_mode_changed_at, channel.learning_mode_change_reason \
           FROM channels AS channel \
           JOIN departments AS department \
             ON department.company_id = channel.company_id \
            AND department.id = channel.department_id \
          WHERE channel.company_id = $1 AND channel.id = $2 AND channel.kind = 'desk'",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let department_mode = LearningMode::parse(&row.department_mode).ok_or_else(|| {
        AppError::Internal(format!("Invalid department mode '{}'", row.department_mode))
    })?;
    let override_mode = row
        .override_mode
        .as_deref()
        .map(|value| {
            LearningMode::parse(value)
                .ok_or_else(|| AppError::Internal(format!("Invalid desk mode '{value}'")))
        })
        .transpose()?;
    let effective_mode = LearningMode::parse(&row.effective_mode).ok_or_else(|| {
        AppError::Internal(format!("Invalid effective mode '{}'", row.effective_mode))
    })?;
    let changed = decode_mode_change(
        row.learning_revision,
        row.learning_mode_changed_by,
        row.learning_mode_changed_at,
        row.learning_mode_change_reason,
    )?;
    Ok(Some(DeskLearningSettings {
        channel_id: row.id,
        department_id: DepartmentId::new(row.department_id),
        is_public: row.access_mode == "public",
        department_mode,
        override_mode,
        effective_mode,
        revision: row.learning_revision,
        changed,
    }))
}

pub(super) async fn list_department_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<Vec<Learning>> {
    let sql = format!(
        "SELECT {LEARNING_COLUMNS} FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'department' \
            AND learning.department_id = $2 \
          ORDER BY (learning.state <> 'active') ASC, learning.created_at ASC, learning.id ASC"
    );
    let list: Vec<LearningDb> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(department.as_uuid())
        .fetch_all(&mut **tx)
        .await?;
    list.into_iter().map(Learning::try_from).collect()
}

pub(super) async fn list_desk_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    channel_id: Uuid,
) -> AppResult<Vec<Learning>> {
    let sql = format!(
        "SELECT {LEARNING_COLUMNS} FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'desk' \
            AND learning.channel_id = $2 \
          ORDER BY (learning.state <> 'active') ASC, learning.created_at ASC, learning.id ASC"
    );
    let list: Vec<LearningDb> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(channel_id)
        .fetch_all(&mut **tx)
        .await?;
    list.into_iter().map(Learning::try_from).collect()
}

pub(super) async fn list_workflow_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow: WorkflowId,
) -> AppResult<Vec<Learning>> {
    let sql = format!(
        "SELECT {LEARNING_COLUMNS} FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'step' \
            AND learning.workflow_id = $2 \
          ORDER BY learning.step_key ASC, (learning.state <> 'active') ASC, \
                   learning.created_at ASC, learning.id ASC"
    );
    let list: Vec<LearningDb> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .fetch_all(&mut **tx)
        .await?;
    list.into_iter().map(Learning::try_from).collect()
}
