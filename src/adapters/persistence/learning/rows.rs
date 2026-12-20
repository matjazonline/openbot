//! Row decoders, read queries, and provenance helpers for `learnings`.
use crate::application::learning::{LearningHistoryCursor, LearningOwnerScope};
use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::workflow::WorkflowActor,
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        creation::{CreationProvenance, CreatorType},
        department::DepartmentId,
        learning::{
            DepartmentLearningSettings, DeskLearningSettings, Learning, LearningId, LearningKind,
            LearningMode, LearningModeChange, LearningOrigin, LearningRetireReason, LearningScope,
            LearningSignalKind, LearningSourceView, LearningState,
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
        learning_cap_signals_dropped: i64,
        learning_review_signals_dropped: i64,
        learning_last_skipped_above_level: i32,
        learning_pass_run_id: Option<Uuid>,
        learning_pass_binding_id: Option<Uuid>,
        learning_pass_schedule_id: Option<Uuid>,
        learning_analyst_agent_id: Option<Uuid>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT department.id, department.learning_mode, department.learning_revision, \
                department.learning_mode_changed_by, department.learning_mode_changed_at, \
                department.learning_mode_change_reason, department.learning_cap_signals_dropped, \
                department.learning_review_signals_dropped, department.learning_last_skipped_above_level, \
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
        cap_signals_dropped: row.learning_cap_signals_dropped,
        review_signals_dropped: row.learning_review_signals_dropped,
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

fn owner_column(owner: LearningOwnerScope) -> (&'static str, &'static str, Uuid) {
    match owner {
        LearningOwnerScope::Department(id) => ("department", "department_id", id.as_uuid()),
        LearningOwnerScope::Desk(id) => ("desk", "channel_id", id),
        LearningOwnerScope::Workflow(id) => ("step", "workflow_id", id.as_uuid()),
    }
}

pub(super) async fn active_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    owner: LearningOwnerScope,
) -> AppResult<Vec<Learning>> {
    let (scope, column, owner_id) = owner_column(owner);
    let sql = format!(
        "SELECT {LEARNING_COLUMNS} FROM learnings AS learning
          WHERE learning.company_id = $1 AND learning.scope = '{scope}'
            AND learning.{column} = $2 AND learning.state = 'active'
          ORDER BY learning.step_key, learning.created_at, learning.id"
    );
    let records: Vec<LearningDb> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(owner_id)
        .fetch_all(&mut **tx)
        .await?;
    records.into_iter().map(Learning::try_from).collect()
}

pub(super) async fn retired_learnings_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    owner: LearningOwnerScope,
    level: AccessLevel,
    before: Option<LearningHistoryCursor>,
) -> AppResult<(Vec<Learning>, i64, Option<LearningHistoryCursor>)> {
    const PAGE_SIZE: i64 = 20;
    #[derive(sqlx::FromRow)]
    struct RetiredRow {
        #[sqlx(flatten)]
        learning: LearningDb,
        visible_count: i64,
    }
    let (scope, column, owner_id) = owner_column(owner);
    let sql = format!(
        "SELECT {LEARNING_COLUMNS}, count(*) OVER () AS visible_count
           FROM learnings AS learning
          WHERE learning.company_id = $1 AND learning.scope = '{scope}'
            AND learning.{column} = $2 AND learning.state = 'retired'
            AND learning.access_level <= $3::smallint
            AND ($4::timestamptz IS NULL OR (learning.retired_at, learning.id) < ($4, $5::uuid))
          ORDER BY learning.retired_at DESC, learning.id DESC
          LIMIT $6"
    );
    let rows: Vec<RetiredRow> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(owner_id)
        .bind(level.as_i16())
        .bind(before.map(|cursor| cursor.retired_at))
        .bind(before.map(|cursor| cursor.id))
        .bind(PAGE_SIZE)
        .fetch_all(&mut **tx)
        .await?;
    let remaining = rows
        .first()
        .map_or(0, |row| row.visible_count - rows.len() as i64);
    let next = if remaining > 0 {
        rows.last().and_then(|row| {
            row.learning
                .retired_at
                .map(|retired_at| LearningHistoryCursor {
                    retired_at,
                    id: row.learning.id,
                })
        })
    } else {
        None
    };
    let records = rows
        .into_iter()
        .map(|row| Learning::try_from(row.learning))
        .collect::<AppResult<_>>()?;
    Ok((records, remaining, next))
}

#[derive(sqlx::FromRow)]
struct LearningSourceRow {
    learning_id: Uuid,
    signal_id: Uuid,
    channel_id: Uuid,
    kind: String,
    external: bool,
    access_level: i16,
    author: Value,
    captured_at: DateTime<Utc>,
    visible: bool,
}

impl LearningSourceRow {
    fn project(self) -> AppResult<LearningSourceView> {
        if !self.visible {
            return Ok(LearningSourceView::Restricted);
        }
        let kind = LearningSignalKind::parse(&self.kind)
            .ok_or_else(|| AppError::Internal("Invalid learning source kind".into()))?;
        Ok(LearningSourceView::Visible {
            signal_id: self.signal_id,
            channel_id: self.channel_id,
            kind,
            external: self.external,
            access_level: AccessLevel::try_from(self.access_level)
                .map_err(|error| AppError::Internal(error.into()))?,
            author: serde_json::from_value(self.author)
                .map_err(|error| AppError::Internal(error.to_string()))?,
            captured_at: self.captured_at,
        })
    }
}

/// Read evidence from the immutable snapshot. The feedback row may already have expired.
pub(super) async fn load_learning_sources_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    learning_ids: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Vec<LearningSourceView>>> {
    if learning_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<LearningSourceRow> = sqlx::query_as(
        "SELECT source.learning_id, source.signal_id, source.channel_id, source.kind, \
                source.external, source.access_level::smallint, source.author, source.captured_at, \
                (member.role = 'owner' OR member.access_level >= source.access_level) \
                 AND public.notification_principal_can_view($1, source.channel_id, principal.id) AS visible \
           FROM learning_sources AS source \
           JOIN principals AS principal ON principal.company_id = source.company_id \
                AND principal.kind = 'person' AND principal.user_id = $2 \
           JOIN LATERAL public.membership_of($2, source.company_id) AS member ON true \
          WHERE source.company_id = $1 AND source.learning_id = ANY($3) \
          ORDER BY source.learning_id, source.captured_at, source.signal_id",
    )
    .bind(company.as_uuid())
    .bind(actor.user_id())
    .bind(learning_ids)
    .fetch_all(&mut **tx)
    .await?;
    let mut sources: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for row in rows {
        sources
            .entry(row.learning_id)
            .or_default()
            .push(row.project()?);
    }
    Ok(sources)
}
