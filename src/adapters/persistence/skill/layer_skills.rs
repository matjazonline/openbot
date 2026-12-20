//! Layer-attached skills persistence and step preparation loading (`plan/.archive/feedback-learning` 04
//! Batches B & C).
//!
//! Global lock order (`FBL-P04-B1-G1`):
//! 1. `workflow::management::begin` (`users FOR SHARE` -> `companies FOR NO KEY UPDATE`)
//! 2. `management::authorize_target_on`
//! 3. Target owner lock (`departments ORDER BY id FOR UPDATE` -> `channels FOR UPDATE` /
//!    `workflow_definitions FOR UPDATE`) + active (non-archived) check
//! 4. `skills FOR SHARE` / `FOR UPDATE` -> `layer_skills`.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{PostgresPersistence, SKILL_JOIN, SKILL_SUMMARY_COLUMNS, SkillSummaryDb};
use crate::{
    adapters::persistence::workflow::management,
    app_error::{AppError, AppResult},
    application::{
        agent::ResolvedAgentSkill,
        ports::administration::ManagementTarget,
        use_cases::skill::AttachLayerSkillResult,
        workflow::{
            WorkflowActor,
            agent::{PreparedSkill, PreparedSkills, SkillLayer, WithheldSkill},
            registry::ModelStep,
        },
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        creation::CreationProvenance,
        department::{DepartmentId, MAX_DEPARTMENT_DEPTH},
        skill::{
            LayerSkillAttachment, LayerSkillLayer, LayerSkillTarget, LayerSkillWarning,
            MAX_LAYER_SKILLS_PER_TARGET, MAX_MODEL_ONLY_STEP_SKILL_BYTES, SkillSummary,
            TOO_LARGE_FOR_STEP_CODE, TOOLS_ON_LAYER_CODE, UNIT_UNAVAILABLE_CODE,
        },
        value_objects::SkillSlug,
    },
};

fn actor_of(actor: Uuid) -> AppResult<WorkflowActor> {
    WorkflowActor::authenticated(actor)
        .map_err(|_| AppError::NotFound("Layer skill scope not found".into()))
}

fn not_found() -> AppError {
    AppError::NotFound("Layer skill scope not found".into())
}

fn archived_refusal(kind: &str) -> AppError {
    AppError::BadRequest(format!("Archived {kind} cannot be changed."))
}

fn validate_step_key(step_key: &str) -> AppResult<String> {
    let trimmed = step_key.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(AppError::BadRequest(
            "Step key must be between 1 and 128 bytes.".into(),
        ));
    }
    Ok(trimmed.to_owned())
}

async fn root_department_id_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
) -> AppResult<Uuid> {
    let root: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL LIMIT 1",
    )
    .bind(company.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    root.ok_or_else(not_found)
}

/// Authorizes and locks the target owner for read or write, returning the target's unit reach
/// anchor department (`target_scope_dept`) used for attach-time cross-unit visibility
/// (`FBL-P04-G1-F3`).
async fn authorize_and_lock_target_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    target: &LayerSkillTarget,
    for_write: bool,
) -> AppResult<Uuid> {
    let lock = if for_write { " FOR UPDATE" } else { "" };
    match target {
        LayerSkillTarget::Department { department_id } => {
            let dept = DepartmentId::new(*department_id);
            if for_write {
                management::authorize_target_on(tx, company, actor, ManagementTarget::Unit(dept))
                    .await?;
            } else {
                management::authorize_target_read_on(
                    tx,
                    company,
                    actor,
                    ManagementTarget::Unit(dept),
                )
                .await?;
            }
            let archived: Option<bool> = sqlx::query_scalar(&format!(
                "SELECT (archived_at IS NOT NULL) FROM departments \
                  WHERE company_id = $1 AND id = $2{lock}"
            ))
            .bind(company.as_uuid())
            .bind(department_id)
            .fetch_optional(&mut **tx)
            .await?;
            match archived {
                None => Err(not_found()),
                Some(true) if for_write => Err(archived_refusal("departments")),
                Some(_) => Ok(*department_id),
            }
        }
        LayerSkillTarget::Desk { channel_id } => {
            #[derive(sqlx::FromRow)]
            struct DeskLookup {
                department_id: Uuid,
                kind: String,
            }
            let lookup: DeskLookup = sqlx::query_as(
                "SELECT department_id, kind FROM channels WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(not_found)?;
            if lookup.kind != "desk" {
                return Err(not_found());
            }
            let dept = DepartmentId::new(lookup.department_id);
            if for_write {
                management::authorize_target_on(tx, company, actor, ManagementTarget::Unit(dept))
                    .await?;
            } else {
                management::authorize_target_read_on(
                    tx,
                    company,
                    actor,
                    ManagementTarget::Unit(dept),
                )
                .await?;
            }
            // Global lock order: lock `departments` BEFORE `channels`.
            let dept_archived: Option<bool> = sqlx::query_scalar(&format!(
                "SELECT (archived_at IS NOT NULL) FROM departments \
                  WHERE company_id = $1 AND id = $2{lock}"
            ))
            .bind(company.as_uuid())
            .bind(lookup.department_id)
            .fetch_optional(&mut **tx)
            .await?;
            match dept_archived {
                None => return Err(not_found()),
                Some(true) if for_write => return Err(archived_refusal("departments")),
                Some(_) => {}
            }
            let desk_dept: Option<Uuid> = sqlx::query_scalar(&format!(
                "SELECT department_id FROM channels \
                  WHERE company_id = $1 AND id = $2 AND kind = 'desk'{lock}"
            ))
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_optional(&mut **tx)
            .await?;
            let Some(desk_dept) = desk_dept else {
                return Err(not_found());
            };
            if desk_dept != lookup.department_id {
                return Err(not_found());
            }
            Ok(desk_dept)
        }
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => {
            let _ = validate_step_key(step_key)?;
            let wf = WorkflowId::new(*workflow_id);
            if for_write {
                management::authorize_target_on(
                    tx,
                    company,
                    actor,
                    ManagementTarget::Definition(wf),
                )
                .await?;
            } else {
                management::authorize_target_read_on(
                    tx,
                    company,
                    actor,
                    ManagementTarget::Definition(wf),
                )
                .await?;
            }
            #[derive(sqlx::FromRow)]
            struct WfRow {
                archived: bool,
                managing_department_id: Option<Uuid>,
            }
            let row: Option<WfRow> = sqlx::query_as(&format!(
                "SELECT archived, managing_department_id FROM workflow_definitions \
                  WHERE company_id = $1 AND id = $2{lock}"
            ))
            .bind(company.as_uuid())
            .bind(workflow_id)
            .fetch_optional(&mut **tx)
            .await?;
            let Some(row) = row else {
                return Err(not_found());
            };
            if for_write && row.archived {
                return Err(archived_refusal("workflows"));
            }
            match row.managing_department_id {
                Some(dept) => Ok(dept),
                None => root_department_id_on(tx, company).await,
            }
        }
    }
}

#[derive(sqlx::FromRow)]
struct LayerSkillRow {
    id: Uuid,
    company_id: Uuid,
    skill_id: Uuid,
    skill_slug: String,
    skill_name: String,
    skill_description: String,
    skill_access_level: i16,
    skill_unit_id: Uuid,
    current_revision_id: Uuid,
    current_revision_number: i32,
    instructions_bytes: i32,
    layer: String,
    department_id: Option<Uuid>,
    channel_id: Option<Uuid>,
    workflow_id: Option<Uuid>,
    step_key: Option<String>,
    position: i16,
    created_by: serde_json::Value,
    created_at: DateTime<Utc>,
}

impl TryFrom<LayerSkillRow> for LayerSkillAttachment {
    type Error = AppError;
    fn try_from(row: LayerSkillRow) -> AppResult<Self> {
        let id = row.id;
        let target = match LayerSkillLayer::parse(&row.layer) {
            Some(LayerSkillLayer::Department) => LayerSkillTarget::Department {
                department_id: row
                    .department_id
                    .ok_or_else(|| AppError::Internal(format!("Invalid layer skill {id}")))?,
            },
            Some(LayerSkillLayer::Desk) => LayerSkillTarget::Desk {
                channel_id: row
                    .channel_id
                    .ok_or_else(|| AppError::Internal(format!("Invalid layer skill {id}")))?,
            },
            Some(LayerSkillLayer::Step) => LayerSkillTarget::Step {
                workflow_id: row
                    .workflow_id
                    .ok_or_else(|| AppError::Internal(format!("Invalid layer skill {id}")))?,
                step_key: row
                    .step_key
                    .ok_or_else(|| AppError::Internal(format!("Invalid layer skill {id}")))?,
            },
            None => {
                return Err(AppError::Internal(format!(
                    "Invalid layer '{}' on {id}",
                    row.layer
                )));
            }
        };
        Ok(Self {
            id,
            company_id: row.company_id,
            skill_id: row.skill_id,
            skill_slug: SkillSlug::parse(&row.skill_slug)
                .map_err(|_| AppError::Internal(format!("Invalid slug on layer skill {id}")))?,
            skill_name: row.skill_name,
            skill_description: row.skill_description,
            skill_access_level: AccessLevel::try_from(row.skill_access_level).map_err(|error| {
                AppError::Internal(format!("Invalid layer skill {id} access level: {error}"))
            })?,
            restricted: false,
            skill_unit_id: row.skill_unit_id,
            current_revision_id: row.current_revision_id,
            current_revision_number: row.current_revision_number,
            instructions_bytes: usize::try_from(row.instructions_bytes.max(0)).unwrap_or(0),
            target,
            position: row.position,
            created_by: serde_json::from_value::<CreationProvenance>(row.created_by)
                .map_err(|_| AppError::Internal(format!("Invalid provenance on {id}")))?,
            created_at: row.created_at,
        })
    }
}

const LAYER_SKILL_SELECT: &str = "\
    SELECT ls.id, ls.company_id, ls.skill_id, \
           s.slug::text AS skill_slug, rev.name AS skill_name, \
           rev.description AS skill_description, rev.access_level::smallint AS skill_access_level, s.unit_id AS skill_unit_id, \
           s.current_revision_id, rev.number AS current_revision_number, \
           octet_length(rev.instructions) AS instructions_bytes, \
           ls.layer, ls.department_id, ls.channel_id, ls.workflow_id, ls.step_key, \
           ls.position, ls.created_by, ls.created_at \
      FROM layer_skills AS ls \
      JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
      JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id";

async fn fetch_target_rows_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target: &LayerSkillTarget,
) -> AppResult<Vec<LayerSkillAttachment>> {
    let rows: Vec<LayerSkillRow> = match target {
        LayerSkillTarget::Department { department_id } => {
            sqlx::query_as(&format!(
                "{LAYER_SKILL_SELECT} \
                 WHERE ls.company_id = $1 AND ls.layer = 'department' AND ls.department_id = $2 \
                 ORDER BY ls.position ASC"
            ))
            .bind(company.as_uuid())
            .bind(department_id)
            .fetch_all(&mut **tx)
            .await?
        }
        LayerSkillTarget::Desk { channel_id } => {
            sqlx::query_as(&format!(
                "{LAYER_SKILL_SELECT} \
                 WHERE ls.company_id = $1 AND ls.layer = 'desk' AND ls.channel_id = $2 \
                 ORDER BY ls.position ASC"
            ))
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_all(&mut **tx)
            .await?
        }
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => {
            sqlx::query_as(&format!(
                "{LAYER_SKILL_SELECT} \
                 WHERE ls.company_id = $1 AND ls.layer = 'step' \
                   AND ls.workflow_id = $2 AND ls.step_key = $3 \
                 ORDER BY ls.position ASC"
            ))
            .bind(company.as_uuid())
            .bind(workflow_id)
            .bind(step_key)
            .fetch_all(&mut **tx)
            .await?
        }
    };
    rows.into_iter().map(TryInto::try_into).collect()
}

/// Compacts existing `position` values for one target to `0..count-1` in place (`FBL-P04-G1-F4`).
/// Relies on `layer_skills_target_position_unique DEFERRABLE INITIALLY DEFERRED`.
pub(crate) async fn compact_positions_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target: &LayerSkillTarget,
) -> AppResult<usize> {
    let ids: Vec<Uuid> = match target {
        LayerSkillTarget::Department { department_id } => {
            sqlx::query_scalar(
                "SELECT id FROM layer_skills \
                  WHERE company_id = $1 AND layer = 'department' AND department_id = $2 \
                  ORDER BY position ASC, id ASC",
            )
            .bind(company.as_uuid())
            .bind(department_id)
            .fetch_all(&mut **tx)
            .await?
        }
        LayerSkillTarget::Desk { channel_id } => {
            sqlx::query_scalar(
                "SELECT id FROM layer_skills \
                  WHERE company_id = $1 AND layer = 'desk' AND channel_id = $2 \
                  ORDER BY position ASC, id ASC",
            )
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_all(&mut **tx)
            .await?
        }
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => {
            sqlx::query_scalar(
                "SELECT id FROM layer_skills \
                  WHERE company_id = $1 AND layer = 'step' \
                    AND workflow_id = $2 AND step_key = $3 \
                  ORDER BY position ASC, id ASC",
            )
            .bind(company.as_uuid())
            .bind(workflow_id)
            .bind(step_key)
            .fetch_all(&mut **tx)
            .await?
        }
    };
    for (idx, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE layer_skills SET position = $3 WHERE company_id = $1 AND id = $2")
            .bind(company.as_uuid())
            .bind(id)
            .bind(i16::try_from(idx).map_err(|_| AppError::Internal("Position overflow".into()))?)
            .execute(&mut **tx)
            .await?;
    }
    Ok(ids.len())
}

pub(crate) async fn list_layer_skills(
    persistence: &PostgresPersistence,
    actor: Uuid,
    company_id: Uuid,
    target: LayerSkillTarget,
) -> AppResult<Vec<LayerSkillAttachment>> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor)?;
    let mut tx = persistence.pool.begin().await?;
    let _ = authorize_and_lock_target_on(&mut tx, company, actor, &target, false).await?;
    let items = fetch_target_rows_on(&mut tx, company, &target).await?;
    let items = mask_layer_rows_on(&mut tx, company, actor, items).await?;
    tx.commit().await?;
    Ok(items)
}

pub(crate) async fn list_workflow_layer_skills(
    persistence: &PostgresPersistence,
    actor: Uuid,
    company_id: Uuid,
    workflow_id: Uuid,
) -> AppResult<Vec<LayerSkillAttachment>> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor)?;
    let mut tx = persistence.pool.begin().await?;
    management::authorize_target_read_on(
        &mut tx,
        company,
        actor,
        ManagementTarget::Definition(WorkflowId::new(workflow_id)),
    )
    .await?;
    let rows: Vec<LayerSkillRow> = sqlx::query_as(&format!(
        "{LAYER_SKILL_SELECT} \
         WHERE ls.company_id = $1 AND ls.layer = 'step' AND ls.workflow_id = $2 \
         ORDER BY ls.step_key ASC, ls.position ASC"
    ))
    .bind(company.as_uuid())
    .bind(workflow_id)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows
        .into_iter()
        .map(TryInto::try_into)
        .collect::<AppResult<Vec<_>>>()?;
    let items = mask_layer_rows_on(&mut tx, company, actor, items).await?;
    tx.commit().await?;
    Ok(items)
}

async fn mask_layer_rows_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    actor: WorkflowActor,
    mut rows: Vec<LayerSkillAttachment>,
) -> AppResult<Vec<LayerSkillAttachment>> {
    let ceiling = crate::adapters::persistence::workflow::knowledge::actor_level_on(
        db,
        company,
        Some(actor.user_id()),
    )
    .await?;
    for row in &mut rows {
        if row.skill_access_level > ceiling {
            row.restricted = true;
            row.skill_slug = SkillSlug::from("restricted-skill".to_owned());
            row.skill_name = "Restricted skill".into();
            row.skill_description.clear();
            row.instructions_bytes = 0;
        }
    }
    Ok(rows)
}

/// Lists company skills eligible to attach to `target` (`FBL-P04-G1-F3`): instructions-only
/// (`cardinality(rev.required_tools) = 0`) and visible via `unit_reaches(target_scope_dept)` or
/// `unit_management_role(actor)`.
pub(crate) async fn list_attachable_layer_skills(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company_id: Uuid,
    target: LayerSkillTarget,
) -> AppResult<Vec<SkillSummary>> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor_id)?;
    let mut tx = persistence.pool.begin().await?;
    let target_scope_dept =
        authorize_and_lock_target_on(&mut tx, company, actor, &target, false).await?;
    let rows: Vec<SkillSummaryDb> = sqlx::query_as(&format!(
        "SELECT {SKILL_SUMMARY_COLUMNS} FROM skills AS skill {SKILL_JOIN} \
          WHERE skill.company_id = $1 \
            AND cardinality(rev.required_tools) = 0 \
            AND rev.access_level <= public.skill_reader_level($3, $1) \
            AND (public.unit_reaches($1, $2, skill.unit_id) \
                 OR public.unit_management_role($3, $1, skill.unit_id) IS NOT NULL) \
          ORDER BY rev.name ASC, skill.slug ASC LIMIT 200"
    ))
    .bind(company_id)
    .bind(target_scope_dept)
    .bind(actor_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

pub(crate) async fn attach_layer_skill(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company_id: Uuid,
    target: LayerSkillTarget,
    skill_id: Uuid,
) -> AppResult<AttachLayerSkillResult> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor_id)?;
    let target = match target {
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => LayerSkillTarget::Step {
            workflow_id,
            step_key: validate_step_key(&step_key)?,
        },
        other => other,
    };
    use crate::adapters::persistence::workflow::source_metadata::WorkflowSources;
    let sources = match &target {
        LayerSkillTarget::Step { workflow_id, .. } => {
            WorkflowSources::load_on(
                &mut *persistence.pool().acquire().await?,
                company,
                &[*workflow_id],
            )
            .await?
        }
        _ => WorkflowSources::default(),
    };
    let mut tx = management::begin(persistence, company, actor).await?;
    let target_scope_dept =
        authorize_and_lock_target_on(&mut tx, company, actor, &target, true).await?;

    #[derive(sqlx::FromRow)]
    struct CandidateSkill {
        unit_id: Uuid,
        required_tools: Vec<String>,
        instructions_bytes: i32,
        visible: bool,
    }
    let skill: CandidateSkill = sqlx::query_as(
        "SELECT s.unit_id, rev.required_tools, octet_length(rev.instructions) AS instructions_bytes, \
                (public.unit_reaches($1, $3, s.unit_id) \
                 OR public.unit_management_role($4, $1, s.unit_id) IS NOT NULL) AS visible \
           FROM skills AS s \
           JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
          WHERE s.company_id = $1 AND s.id = $2 \
            AND rev.access_level <= public.skill_reader_level($4, $1) \
          FOR SHARE OF s",
    )
    .bind(company_id)
    .bind(skill_id)
    .bind(target_scope_dept)
    .bind(actor_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound("Skill not found in this company.".into()))?;

    if !skill.visible {
        return Err(AppError::NotFound(
            "Skill not found in this company.".into(),
        ));
    }
    if !skill.required_tools.is_empty() {
        return Err(AppError::BadRequest(format!(
            "{TOOLS_ON_LAYER_CODE}: skills with required_tools cannot be attached to a department, desk, or step layer."
        )));
    }

    let existing = fetch_target_rows_on(&mut tx, company, &target).await?;
    if existing.iter().any(|row| row.skill_id == skill_id) {
        return Err(AppError::Conflict(
            "This skill is already attached to this layer.".into(),
        ));
    }
    if existing.len() >= MAX_LAYER_SKILLS_PER_TARGET {
        return Err(AppError::Conflict(format!(
            "At most {MAX_LAYER_SKILLS_PER_TARGET} skills may be attached to one layer."
        )));
    }

    let mut warnings = Vec::new();
    let reaches: bool = sqlx::query_scalar("SELECT public.unit_reaches($1, $2, $3)")
        .bind(company_id)
        .bind(target_scope_dept)
        .bind(skill.unit_id)
        .fetch_one(&mut *tx)
        .await?;
    if !reaches {
        let message = match &target {
            LayerSkillTarget::Department { .. } => {
                "Desks in this department or its descendants will withhold this skill when they cannot reach its unit."
            }
            LayerSkillTarget::Desk { .. } => {
                "This desk cannot reach the skill's unit and will withhold the skill."
            }
            LayerSkillTarget::Step { .. } => {
                "Runs using the workflow's managing department cannot reach the skill's unit and will withhold the skill."
            }
        };
        warnings.push(LayerSkillWarning {
            code: UNIT_UNAVAILABLE_CODE.to_owned(),
            channel_id: None,
            channel_name: String::new(),
            department_id: Some(target_scope_dept),
            department_name: String::new(),
            message: message.to_owned(),
        });
    }
    if let LayerSkillTarget::Step {
        workflow_id,
        ref step_key,
    } = target
    {
        if !sources
            .is_current_on(&mut tx, company, &[workflow_id])
            .await?
        {
            return Err(AppError::Conflict(
                "The workflow changed while preparing the attachment.".into(),
            ));
        }
        if sources.is_model_only(workflow_id, step_key) {
            let existing_bytes: usize = existing.iter().map(|row| row.instructions_bytes).sum();
            let candidate_bytes = usize::try_from(skill.instructions_bytes.max(0)).unwrap_or(0);
            let total = existing_bytes.saturating_add(candidate_bytes);
            if total > MAX_MODEL_ONLY_STEP_SKILL_BYTES {
                return Err(AppError::BadRequest(format!(
                    "{TOO_LARGE_FOR_STEP_CODE}: step '{step_key}' is a model-only step and its attached step skills would total {total} bytes (limit {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes)."
                )));
            }
        }
        #[derive(sqlx::FromRow)]
        struct WithheldBindingDesk {
            channel_id: Uuid,
            channel_name: String,
            department_id: Uuid,
            department_name: String,
            visible: bool,
        }
        let mismatched: Vec<WithheldBindingDesk> = sqlx::query_as(
            "SELECT DISTINCT chan.id AS channel_id, chan.name AS channel_name, \
                    dept.id AS department_id, dept.name AS department_name, \
                    (public.unit_management_role($4, $1, chan.department_id) IS NOT NULL) AS visible \
               FROM workflow_bindings AS binding \
               JOIN workflow_binding_revisions AS brev \
                 ON brev.company_id = binding.company_id \
                AND brev.binding_id = binding.id \
                AND brev.revision = binding.configuration_revision \
               JOIN workflow_versions AS wv \
                 ON wv.company_id = brev.company_id AND wv.id = brev.version_id \
               JOIN channels AS chan ON chan.company_id = binding.company_id AND chan.id = binding.channel_id \
               JOIN departments AS dept ON dept.company_id = chan.company_id AND dept.id = chan.department_id \
              WHERE binding.company_id = $1 AND wv.workflow_id = $2 \
                AND binding.active AND chan.kind = 'desk' \
                AND NOT public.unit_reaches($1, chan.department_id, $3) \
              ORDER BY dept.name ASC, chan.name ASC",
        )
        .bind(company_id)
        .bind(workflow_id)
        .bind(skill.unit_id)
        .bind(actor_id)
        .fetch_all(&mut *tx)
        .await?;
        for desk in mismatched {
            let (channel_name, department_name, message) = if desk.visible {
                let msg = format!(
                    "Desk '{}' in department '{}' does not reach this skill's unit and will withhold it ({UNIT_UNAVAILABLE_CODE}).",
                    desk.channel_name, desk.department_name
                );
                (desk.channel_name, desk.department_name, msg)
            } else {
                (
                    "a bound desk".to_owned(),
                    "another department".to_owned(),
                    format!(
                        "An active bound desk outside your managed scope does not reach this skill's unit and will withhold it ({UNIT_UNAVAILABLE_CODE})."
                    ),
                )
            };
            warnings.push(LayerSkillWarning {
                code: UNIT_UNAVAILABLE_CODE.to_owned(),
                channel_id: desk.visible.then_some(desk.channel_id),
                channel_name,
                department_id: desk.visible.then_some(desk.department_id),
                department_name,
                message,
            });
        }
    }

    // Compact positions (`0..count-1`) before inserting at `count` so cascade deletes never leave
    // a gap at position 7 (`FBL-P04-G1-F4`).
    let count = compact_positions_on(&mut tx, company, &target).await?;
    let position = i16::try_from(count)
        .map_err(|_| AppError::Internal("Layer skill position overflow".into()))?;
    let id = Uuid::new_v4();
    let provenance = serde_json::to_value(CreationProvenance::user(actor_id))
        .map_err(|err| AppError::Internal(err.to_string()))?;
    let (dept_id, chan_id, wf_id, step_key) = match &target {
        LayerSkillTarget::Department { department_id } => (Some(*department_id), None, None, None),
        LayerSkillTarget::Desk { channel_id } => (None, Some(*channel_id), None, None),
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => (None, None, Some(*workflow_id), Some(step_key.as_str())),
    };
    sqlx::query(
        "INSERT INTO layer_skills \
            (id, company_id, skill_id, layer, department_id, channel_id, workflow_id, step_key, position, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(company_id)
    .bind(skill_id)
    .bind(target.layer().as_str())
    .bind(dept_id)
    .bind(chan_id)
    .bind(wf_id)
    .bind(step_key)
    .bind(position)
    .bind(provenance)
    .execute(&mut *tx)
    .await
    .map_err(|err| {
        if let Some(db) = err.as_database_error()
            && db.message().contains(TOOLS_ON_LAYER_CODE)
        {
            return AppError::BadRequest(format!(
                "{TOOLS_ON_LAYER_CODE}: skills with required_tools cannot be attached to a layer."
            ));
        }
        AppError::from(err)
    })?;

    let attached = fetch_target_rows_on(&mut tx, company, &target)
        .await?
        .into_iter()
        .find(|row| row.id == id)
        .ok_or_else(|| AppError::Internal("Inserted layer skill disappeared".into()))?;
    tx.commit().await?;
    Ok(AttachLayerSkillResult {
        attachment: attached,
        warnings,
    })
}

pub(crate) async fn reorder_layer_skills(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company_id: Uuid,
    target: LayerSkillTarget,
    attachment_ids: &[Uuid],
) -> AppResult<Vec<LayerSkillAttachment>> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor_id)?;
    let mut tx = management::begin(persistence, company, actor).await?;
    let _ = authorize_and_lock_target_on(&mut tx, company, actor, &target, true).await?;

    let existing = fetch_target_rows_on(&mut tx, company, &target).await?;
    let existing_set: HashSet<Uuid> = existing.iter().map(|row| row.id).collect();
    let requested_set: HashSet<Uuid> = attachment_ids.iter().copied().collect();
    if attachment_ids.len() != existing.len()
        || requested_set.len() != existing.len()
        || existing_set != requested_set
    {
        return Err(AppError::BadRequest(
            "Reorder list must contain every attached skill for this layer exactly once.".into(),
        ));
    }

    for (idx, id) in attachment_ids.iter().enumerate() {
        sqlx::query("UPDATE layer_skills SET position = $3 WHERE company_id = $1 AND id = $2")
            .bind(company_id)
            .bind(id)
            .bind(i16::try_from(idx).map_err(|_| AppError::Internal("Position overflow".into()))?)
            .execute(&mut *tx)
            .await?;
    }
    let ordered = fetch_target_rows_on(&mut tx, company, &target).await?;
    let ordered = mask_layer_rows_on(&mut tx, company, actor, ordered).await?;
    tx.commit().await?;
    Ok(ordered)
}

pub(crate) async fn detach_layer_skill(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company_id: Uuid,
    target: LayerSkillTarget,
    attachment_id: Uuid,
) -> AppResult<()> {
    let company = CompanyId::new(company_id);
    let actor = actor_of(actor_id)?;
    let mut tx = management::begin(persistence, company, actor).await?;
    let _ = authorize_and_lock_target_on(&mut tx, company, actor, &target, true).await?;

    let deleted = match &target {
        LayerSkillTarget::Department { department_id } => {
            sqlx::query(
                "DELETE FROM layer_skills \
                  WHERE company_id = $1 AND id = $2 AND layer = 'department' AND department_id = $3",
            )
            .bind(company_id)
            .bind(attachment_id)
            .bind(department_id)
            .execute(&mut *tx)
            .await?
        }
        LayerSkillTarget::Desk { channel_id } => {
            sqlx::query(
                "DELETE FROM layer_skills \
                  WHERE company_id = $1 AND id = $2 AND layer = 'desk' AND channel_id = $3",
            )
            .bind(company_id)
            .bind(attachment_id)
            .bind(channel_id)
            .execute(&mut *tx)
            .await?
        }
        LayerSkillTarget::Step {
            workflow_id,
            step_key,
        } => {
            sqlx::query(
                "DELETE FROM layer_skills \
                  WHERE company_id = $1 AND id = $2 AND layer = 'step' \
                    AND workflow_id = $3 AND step_key = $4",
            )
            .bind(company_id)
            .bind(attachment_id)
            .bind(workflow_id)
            .bind(step_key)
            .execute(&mut *tx)
            .await?
        }
    };
    if deleted.rows_affected() == 0 {
        return Err(AppError::NotFound(
            "Layer skill attachment not found.".into(),
        ));
    }
    compact_positions_on(&mut tx, company, &target).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) struct SkillStep<'a> {
    pub kind: ModelStep,
    pub channel_id: Option<Uuid>,
    pub workflow_id: WorkflowId,
    pub key: &'a str,
}

/// Loads and freezes all eligible + withheld skills for a model step during preparation
/// (`plan/.archive/feedback-learning` 04 Batches B & C, `FBL-P04-G1-F2`, `FBL-P04-G1-F3`).
///
/// Order: agent's own pinned skills -> root-to-leaf department skills (desks only) -> desk skills
/// (desks only) -> step skills. Deduplicates eligible skills by `skill_id` keeping the most
/// specific layer. `Classify` and `Decide` steps receive only step skills (always inline,
/// `<= 4096` bytes).
pub(crate) async fn load_prepared_skills_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    step: SkillStep<'_>,
    agent_skills: &[ResolvedAgentSkill],
    read_ceiling: AccessLevel,
) -> AppResult<PreparedSkills> {
    let SkillStep {
        kind: step_kind,
        channel_id,
        workflow_id,
        key: step_key,
    } = step;
    #[derive(sqlx::FromRow)]
    struct ChannelMeta {
        kind: String,
        department_id: Uuid,
    }
    let channel_meta: Option<ChannelMeta> = match channel_id {
        Some(cid) => {
            sqlx::query_as(
                "SELECT kind, department_id FROM channels WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(cid)
            .fetch_optional(&mut **tx)
            .await?
        }
        None => None,
    };

    // Determine unit reach anchor: `COALESCE(channel.department_id, workflow.managing_department_id, root_dept)`.
    let reach_anchor: Option<Uuid> = if let Some(ref meta) = channel_meta {
        Some(meta.department_id)
    } else {
        let wf_dept: Option<Uuid> = sqlx::query_scalar(
            "SELECT managing_department_id FROM workflow_definitions \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(workflow_id.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        match wf_dept {
            Some(dept) => Some(dept),
            None => sqlx::query_scalar(
                "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL LIMIT 1",
            )
            .bind(company.as_uuid())
            .fetch_optional(&mut **tx)
            .await?,
        }
    };

    #[derive(sqlx::FromRow)]
    struct LayerSkillCandidate {
        skill_id: Uuid,
        revision_id: Uuid,
        revision_number: i32,
        access_level: i16,
        slug: String,
        name: String,
        description: String,
        instructions: String,
        eligible: bool,
    }

    let mut ordered_eligible: Vec<PreparedSkill> = Vec::new();
    let mut withheld_map: HashMap<Uuid, WithheldSkill> = HashMap::new();
    let mut withheld_order: Vec<Uuid> = Vec::new();
    let mut pinned = HashSet::new();

    // 1. Agent's own pinned skills (`agent.run` only).
    if step_kind == ModelStep::AgentRun {
        for assigned in agent_skills {
            pinned.insert(assigned.skill.skill_id);
            if assigned.skill.access_level > read_ceiling {
                withheld_order.push(assigned.skill.skill_id);
                withheld_map.insert(
                    assigned.skill.skill_id,
                    WithheldSkill {
                        skill_id: assigned.skill.skill_id,
                        revision_id: assigned.skill.revision_id,
                        revision_number: assigned.skill.revision_number.max(1),
                        slug: "restricted-skill".into(),
                        name: "Restricted skill".into(),
                        layer: SkillLayer::Agent,
                        reason: "skill.above_read_ceiling".into(),
                    },
                );
                continue;
            }
            ordered_eligible.push(PreparedSkill {
                skill_id: assigned.skill.skill_id,
                revision_id: assigned.skill.revision_id,
                revision_number: assigned.skill.revision_number.max(1),
                access_level: assigned.skill.access_level,
                slug: assigned.skill.name.as_str().to_owned(),
                name: if assigned.skill.display_name.is_empty() {
                    assigned.skill.name.as_str().to_owned()
                } else {
                    assigned.skill.display_name.clone()
                },
                description: assigned.skill.description.clone(),
                instructions: assigned.skill.instructions.clone(),
                layer: SkillLayer::Agent,
            });
        }
    }

    let mut record_layer_rows =
        |layer: SkillLayer, rows: Vec<LayerSkillCandidate>| -> AppResult<()> {
            for row in rows {
                let level = AccessLevel::try_from(row.access_level)
                    .map_err(|error| AppError::Internal(error.into()))?;
                if withheld_map
                    .get(&row.skill_id)
                    .is_some_and(|item| item.layer == SkillLayer::Agent)
                {
                    continue;
                }
                let reason = if pinned.contains(&row.skill_id) {
                    Some("skill.pinned")
                } else if level > read_ceiling {
                    Some("skill.above_read_ceiling")
                } else if !row.eligible {
                    Some(UNIT_UNAVAILABLE_CODE)
                } else {
                    None
                };
                if let Some(reason) = reason {
                    if !withheld_map.contains_key(&row.skill_id) {
                        withheld_order.push(row.skill_id);
                    }
                    // A withheld skill does not raise run content level, so run viewers may
                    // have less clearance than the step that recorded this metadata.
                    let (slug, name) = if level > AccessLevel::PUBLIC {
                        ("restricted-skill".into(), "Restricted skill".into())
                    } else {
                        (row.slug, row.name)
                    };
                    withheld_map.insert(
                        row.skill_id,
                        WithheldSkill {
                            skill_id: row.skill_id,
                            revision_id: row.revision_id,
                            revision_number: row.revision_number,
                            slug,
                            name,
                            layer,
                            reason: reason.into(),
                        },
                    );
                } else {
                    ordered_eligible.push(PreparedSkill {
                        skill_id: row.skill_id,
                        revision_id: row.revision_id,
                        revision_number: row.revision_number,
                        access_level: level,
                        slug: row.slug,
                        name: row.name,
                        description: row.description,
                        instructions: row.instructions,
                        layer,
                    });
                }
            }
            Ok(())
        };

    // 2. Department (root -> desk dept) and Desk skills (`agent.run` on desks only; rooms get none).
    if step_kind == ModelStep::AgentRun
        && let (Some(cid), Some(meta)) = (channel_id, channel_meta.as_ref())
        && meta.kind == "desk"
    {
        let dept_rows: Vec<LayerSkillCandidate> = sqlx::query_as(
            "WITH RECURSIVE chain(id, parent_id, depth) AS ( \
                 SELECT d.id, d.parent_id, 1 \
                   FROM departments AS d \
                  WHERE d.company_id = $1 AND d.id = $2 \
                 UNION ALL \
                 SELECT p.id, p.parent_id, chain.depth + 1 \
                   FROM departments AS p \
                   JOIN chain ON p.company_id = $1 AND p.id = chain.parent_id \
                  WHERE chain.depth < $3 \
             ) \
             SELECT s.id AS skill_id, rev.id AS revision_id, rev.number AS revision_number, \
                    rev.slug::text AS slug, rev.name, rev.description, rev.instructions, rev.access_level::smallint AS access_level, \
                    public.unit_reaches($1, $4, s.unit_id) AS eligible \
               FROM chain \
               JOIN layer_skills AS ls \
                 ON ls.company_id = $1 AND ls.layer = 'department' AND ls.department_id = chain.id \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
              ORDER BY chain.depth DESC, ls.position ASC",
        )
        .bind(company.as_uuid())
        .bind(meta.department_id)
        .bind(MAX_DEPARTMENT_DEPTH as i32)
        .bind(meta.department_id)
        .fetch_all(&mut **tx)
        .await?;
        record_layer_rows(SkillLayer::Department, dept_rows)?;

        let desk_rows: Vec<LayerSkillCandidate> = sqlx::query_as(
            "SELECT s.id AS skill_id, rev.id AS revision_id, rev.number AS revision_number, \
                    rev.slug::text AS slug, rev.name, rev.description, rev.instructions, rev.access_level::smallint AS access_level, \
                    public.unit_reaches($1, $3, s.unit_id) AS eligible \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'desk' AND ls.channel_id = $2 \
              ORDER BY ls.position ASC",
        )
        .bind(company.as_uuid())
        .bind(cid)
        .bind(meta.department_id)
        .fetch_all(&mut **tx)
        .await?;
        record_layer_rows(SkillLayer::Desk, desk_rows)?;
    }

    // 3. Step skills (all model step kinds).
    let step_rows: Vec<LayerSkillCandidate> = sqlx::query_as(
        "SELECT s.id AS skill_id, rev.id AS revision_id, rev.number AS revision_number, \
                rev.slug::text AS slug, rev.name, rev.description, rev.instructions, rev.access_level::smallint AS access_level, \
                CASE WHEN $4::uuid IS NULL THEN false \
                     ELSE public.unit_reaches($1, $4, s.unit_id) END AS eligible \
           FROM layer_skills AS ls \
           JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
           JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
          WHERE ls.company_id = $1 AND ls.layer = 'step' \
            AND ls.workflow_id = $2 AND ls.step_key = $3 \
          ORDER BY ls.position ASC",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(step_key)
    .bind(reach_anchor)
    .fetch_all(&mut **tx)
    .await?;
    record_layer_rows(SkillLayer::Step, step_rows)?;

    // Deduplicate eligible skills by `skill_id`, keeping the MOST SPECIFIC (last) occurrence
    // (`plan/.archive/feedback-learning` 04 C1).
    let mut last_index: HashMap<Uuid, usize> = HashMap::new();
    for (idx, item) in ordered_eligible.iter().enumerate() {
        last_index.insert(item.skill_id, idx);
    }
    let items: Vec<PreparedSkill> = ordered_eligible
        .into_iter()
        .enumerate()
        .filter(|(idx, item)| last_index.get(&item.skill_id) == Some(idx))
        .map(|(_, item)| item)
        .collect();

    // Only report withheld entries for skills not already included as eligible (an ineligible
    // layer attachment never drops an eligible agent skill).
    let included_ids: HashSet<Uuid> = items.iter().map(|s| s.skill_id).collect();
    let withheld: Vec<WithheldSkill> = withheld_order
        .into_iter()
        .filter_map(|id| withheld_map.remove(&id))
        .filter(|item| !included_ids.contains(&item.skill_id) || item.reason == "skill.pinned")
        .collect();

    PreparedSkills::from_collected(step_kind, items, withheld)
}
