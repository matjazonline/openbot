//! Atomic folding of active learnings into skill revisions (`05` Batch B) and publish/orphan
//! step-practice migrations (`05` Batch D).
use std::collections::{BTreeMap, BTreeSet};

use crate::adapters::persistence::workflow::source_metadata::{BoundModelSteps, WorkflowSources};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::rows::actor_provenance_on;
use crate::adapters::persistence::{
    PostgresPersistence, administration,
    skill::layer_skills::compact_positions_on,
    workflow::{authority, management},
};
use crate::app_error::{AppError, AppResult};
use crate::application::{
    learning::{CAP_REACHED_CODE, LEARNING_CHANGED_CODE, LEARNING_LABEL_MISSING_CODE, limits},
    ports::administration::ManagementTarget,
    workflow::{
        WorkflowActor,
        authoring::ModelStepDescriptor,
        lifecycle::{PracticeMove, PracticeMoveAction},
        registry::ModelStep,
    },
};
use crate::domain::{
    entities::{
        access_level::{AccessLevel, LevelActor},
        department::DepartmentId,
        learning::{FoldLearningsInput, FoldResult, FoldTarget, LearningId, LearningScope},
        skill::{
            LayerSkillTarget, MAX_LAYER_SKILLS_PER_TARGET, MAX_MODEL_ONLY_STEP_SKILL_BYTES,
            TOO_LARGE_FOR_STEP_CODE, TOOLS_ON_LAYER_CODE,
        },
        value_objects::SkillSlug,
    },
    workflow::{CompanyId, WorkflowId},
};

fn learning_changed(msg: &str) -> AppError {
    AppError::Conflict(format!("{LEARNING_CHANGED_CODE}: {msg}"))
}

pub(crate) fn scope_to_layer_target(scope: &LearningScope) -> LayerSkillTarget {
    match scope {
        LearningScope::Department { department_id } => LayerSkillTarget::Department {
            department_id: department_id.as_uuid(),
        },
        LearningScope::Desk { channel_id } => LayerSkillTarget::Desk {
            channel_id: *channel_id,
        },
        LearningScope::Step {
            workflow_id,
            step_key,
        } => LayerSkillTarget::Step {
            workflow_id: workflow_id.as_uuid(),
            step_key: step_key.clone(),
        },
    }
}

async fn require_unit_manager_on(
    tx: &mut Transaction<'_, Postgres>,
    actor_user_id: Uuid,
    company: CompanyId,
    unit_id: Uuid,
) -> AppResult<()> {
    let role = administration::management_role_on(
        tx,
        actor_user_id,
        company,
        ManagementTarget::Unit(DepartmentId::new(unit_id)),
    )
    .await?;
    if role.is_none() {
        return Err(AppError::Forbidden(
            "You do not manage the unit that owns this skill.".into(),
        ));
    }
    Ok(())
}

pub(crate) struct ReviewedFold {
    pub decision_id: Uuid,
    pub input_level: AccessLevel,
}

/// Core atomic fold transaction shared by reviewed `learning.apply` (`decision_id = Some(...)`)
/// and manual manager folds (`decision_id = None`) (`05` Batch B #3–4, `FBL-P05-G1-F3`).
///
/// Global lock order (caller already holds `companies FOR NO KEY UPDATE` and scope owner row):
/// 1. `skills FOR UPDATE` (when `target = Existing`), BEFORE any `layer_skills`/`learnings` lock.
/// 2. `layer_skills` check / insert & compaction.
/// 3. `learnings ORDER BY id ASC FOR UPDATE`.
#[allow(clippy::too_many_arguments)]
pub(in crate::adapters::persistence) async fn apply_fold_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor_user_id: Uuid,
    actor_level: LevelActor,
    review: Option<ReviewedFold>,
    scope: &LearningScope,
    target: &FoldTarget,
    instructions: &str,
    absorbs: &[LearningId],
    sources: &crate::adapters::persistence::workflow::source_metadata::WorkflowSources,
) -> AppResult<FoldResult> {
    let instructions = instructions.trim();
    if instructions.is_empty() || instructions.len() > limits::MAX_FOLD_INSTRUCTIONS_BYTES {
        return Err(AppError::BadRequest(format!(
            "Folded skill instructions must be 1–{} bytes.",
            limits::MAX_FOLD_INSTRUCTIONS_BYTES
        )));
    }
    if absorbs.is_empty() || absorbs.len() > limits::MAX_FOLD_ABSORBS {
        return Err(AppError::BadRequest(format!(
            "A fold must absorb 1–{} learnings.",
            limits::MAX_FOLD_ABSORBS
        )));
    }
    let mut unique_ids: Vec<Uuid> = absorbs.iter().map(|id| id.as_uuid()).collect();
    unique_ids.sort();
    unique_ids.dedup();
    if unique_ids.len() != absorbs.len() {
        return Err(AppError::BadRequest(
            "Fold absorbs list contains duplicate learning IDs.".into(),
        ));
    }

    let layer_target = scope_to_layer_target(scope);
    let actor_provenance = actor_provenance_on(tx, actor_user_id).await?;
    let provenance_json = serde_json::to_value(&actor_provenance)
        .map_err(|err| AppError::Internal(err.to_string()))?;

    // 1. Lock and validate the target skill BEFORE locking `learnings` (`FBL-P05-G1-F3`).
    enum PreparedSkillWrite {
        Existing {
            skill_id: Uuid,
            skill_slug: String,
            next_number: i32,
            name: String,
            description: String,
            files: serde_json::Value,
            access_level: AccessLevel,
        },
        New {
            unit_id: Uuid,
            slug: String,
            name: String,
            description: String,
            files: serde_json::Value,
            access_level: AccessLevel,
            replaces_attachment: Option<Uuid>,
        },
    }

    let skill_write = match target {
        FoldTarget::Existing {
            skill_id,
            expected_revision_id,
        } => {
            #[derive(sqlx::FromRow)]
            struct LockedSkill {
                unit_id: Option<Uuid>,
                slug: String,
                current_revision_id: Uuid,
            }
            // Lock `skills` alone first (EPQ-safe, matching `skill.rs::update_company_skill_on`).
            let Some(skill) = sqlx::query_as::<_, LockedSkill>(
                "SELECT unit_id, slug::text AS slug, current_revision_id \
                   FROM skills \
                  WHERE company_id = $1 AND id = $2 \
                  FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(skill_id)
            .fetch_optional(&mut **tx)
            .await?
            else {
                return Err(learning_changed("Target skill no longer exists."));
            };
            let Some(unit_id) = skill.unit_id else {
                return Err(AppError::BadRequest(
                    "Library skills cannot be edited by a fold.".into(),
                ));
            };
            require_unit_manager_on(tx, actor_user_id, company, unit_id).await?;

            if skill.current_revision_id != *expected_revision_id {
                return Err(learning_changed(
                    "Target skill moved to a newer revision since gather.",
                ));
            }

            // Confirm the skill is attached to `scope` in `layer_skills`.
            let attachment: Option<Uuid> = match &layer_target {
                LayerSkillTarget::Department { department_id } => {
                    sqlx::query_scalar(
                        "SELECT id FROM layer_skills \
                      WHERE company_id = $1 AND layer = 'department' \
                        AND department_id = $2 AND skill_id = $3",
                    )
                    .bind(company.as_uuid())
                    .bind(department_id)
                    .bind(skill_id)
                    .fetch_optional(&mut **tx)
                    .await?
                }
                LayerSkillTarget::Desk { channel_id } => {
                    sqlx::query_scalar(
                        "SELECT id FROM layer_skills \
                      WHERE company_id = $1 AND layer = 'desk' \
                        AND channel_id = $2 AND skill_id = $3",
                    )
                    .bind(company.as_uuid())
                    .bind(channel_id)
                    .bind(skill_id)
                    .fetch_optional(&mut **tx)
                    .await?
                }
                LayerSkillTarget::Step {
                    workflow_id,
                    step_key,
                } => {
                    sqlx::query_scalar(
                        "SELECT id FROM layer_skills \
                      WHERE company_id = $1 AND layer = 'step' \
                        AND workflow_id = $2 AND step_key = $3 AND skill_id = $4",
                    )
                    .bind(company.as_uuid())
                    .bind(workflow_id)
                    .bind(step_key)
                    .bind(skill_id)
                    .fetch_optional(&mut **tx)
                    .await?
                }
            };
            let Some(attachment) = attachment else {
                return Err(learning_changed(
                    "Target skill is no longer attached to this scope.",
                ));
            };

            let shared: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM layer_skills
                    WHERE company_id = $1 AND skill_id = $2 AND id <> $3)",
            )
            .bind(company.as_uuid())
            .bind(skill_id)
            .bind(attachment)
            .fetch_one(&mut **tx)
            .await?;

            #[derive(sqlx::FromRow)]
            struct CurrentRev {
                number: i32,
                access_level: i16,
                name: String,
                description: String,
                files: serde_json::Value,
                required_tools: Vec<String>,
            }
            let cur: CurrentRev = sqlx::query_as(
                "SELECT number, access_level::smallint AS access_level, name, description, files, required_tools \
                   FROM skill_revisions \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(skill.current_revision_id)
            .fetch_one(&mut **tx)
            .await?;
            if !cur.required_tools.is_empty() {
                return Err(AppError::BadRequest(format!(
                    "{TOOLS_ON_LAYER_CODE}: layer skills cannot require tools."
                )));
            }
            let level = AccessLevel::try_from(cur.access_level)
                .map_err(|error| AppError::Internal(error.into()))?;
            if shared {
                let unit_id = fold_target_unit_on(tx, company, scope).await?;
                require_unit_manager_on(tx, actor_user_id, company, unit_id).await?;
                let suffix = format!("-fold-{}", Uuid::new_v4().simple());
                let stem_limit = SkillSlug::MAX_CHARS - suffix.len();
                let stem = skill.slug[..skill.slug.len().min(stem_limit)].trim_end_matches('-');
                PreparedSkillWrite::New {
                    unit_id,
                    slug: format!("{stem}{suffix}"),
                    name: cur.name,
                    description: cur.description,
                    files: cur.files,
                    access_level: level,
                    replaces_attachment: Some(attachment),
                }
            } else {
                PreparedSkillWrite::Existing {
                    skill_id: *skill_id,
                    skill_slug: skill.slug,
                    next_number: cur.number.checked_add(1).ok_or_else(|| {
                        AppError::Internal("Skill revision number overflow".into())
                    })?,
                    name: cur.name,
                    description: cur.description,
                    files: cur.files,
                    access_level: level,
                }
            }
        }
        FoldTarget::New {
            slug,
            name,
            description,
        } => {
            let slug = SkillSlug::parse(slug)
                .map_err(AppError::BadRequest)?
                .as_str()
                .to_owned();
            let name = name.trim();
            let description = description.trim();
            if name.is_empty() || name.chars().count() > 120 {
                return Err(AppError::BadRequest(
                    "Skill name must be 1–120 characters.".into(),
                ));
            }
            if description.is_empty() || description.chars().count() > 500 {
                return Err(AppError::BadRequest(
                    "Skill description must be 1–500 characters.".into(),
                ));
            }
            let unit_id = fold_target_unit_on(tx, company, scope).await?;
            require_unit_manager_on(tx, actor_user_id, company, unit_id).await?;

            // Enforce layer skill count cap (< 8) and model-only step 4 KiB cap.
            let existing_count = compact_positions_on(tx, company, &layer_target).await?;
            if existing_count >= MAX_LAYER_SKILLS_PER_TARGET {
                return Err(AppError::BadRequest(format!(
                    "Layer already has the maximum of {MAX_LAYER_SKILLS_PER_TARGET} attached skills."
                )));
            }

            PreparedSkillWrite::New {
                unit_id,
                slug,
                name: name.to_owned(),
                description: description.to_owned(),
                files: serde_json::json!([]),
                access_level: AccessLevel::PUBLIC,
                replaces_attachment: None,
            }
        }
    };

    // 2. Lock and verify ALL absorbed learnings in deterministic `ORDER BY id ASC`.
    #[derive(sqlx::FromRow)]
    struct AbsorbedRow {
        #[allow(dead_code)]
        id: Uuid,
        scope: String,
        department_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        step_key: Option<String>,
        state: String,
        access_level: i16,
    }
    let locked_learnings: Vec<AbsorbedRow> = sqlx::query_as(
        "SELECT id, scope, department_id, channel_id, workflow_id, step_key, state, \
                access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND id = ANY($2) \
          ORDER BY id ASC \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(&unique_ids)
    .fetch_all(&mut **tx)
    .await?;

    if locked_learnings.len() != unique_ids.len() {
        return Err(learning_changed(
            "One or more absorbed learnings no longer exist.",
        ));
    }
    let mut max_absorbed_level = AccessLevel::PUBLIC;
    for row in &locked_learnings {
        if row.state != "active" {
            return Err(learning_changed(
                "One or more absorbed learnings are no longer active.",
            ));
        }
        let matches_scope = match scope {
            LearningScope::Department { department_id } => {
                row.scope == "department" && row.department_id == Some(department_id.as_uuid())
            }
            LearningScope::Desk { channel_id } => {
                row.scope == "desk" && row.channel_id == Some(*channel_id)
            }
            LearningScope::Step {
                workflow_id,
                step_key,
            } => {
                row.scope == "step"
                    && row.workflow_id == Some(workflow_id.as_uuid())
                    && row.step_key.as_deref() == Some(step_key.as_str())
            }
        };
        if !matches_scope {
            return Err(learning_changed(
                "One or more absorbed learnings do not belong to the fold scope.",
            ));
        }
        let level = AccessLevel::try_from(row.access_level)
            .map_err(|err| AppError::Internal(err.into()))?;
        if level > max_absorbed_level {
            max_absorbed_level = level;
        }
    }
    let target_level = match &skill_write {
        PreparedSkillWrite::Existing { access_level, .. }
        | PreparedSkillWrite::New { access_level, .. } => *access_level,
    };
    let access_level = max_absorbed_level.max(target_level).max(
        review
            .as_ref()
            .map_or(AccessLevel::PUBLIC, |review| review.input_level),
    );
    if !actor_level.membership.is_owner() && actor_level.access_level < access_level {
        return Err(AppError::Forbidden(
            "The folded skill exceeds your access level.".into(),
        ));
    }
    if access_level > AccessLevel::PUBLIC && fold_scope_is_public_on(tx, company, scope).await? {
        return Err(AppError::Forbidden(
            "A layer that reaches a public desk requires a public folded skill.".into(),
        ));
    }
    let decision_id = review.map(|review| review.decision_id);
    let slug = match &skill_write {
        PreparedSkillWrite::Existing { skill_slug, .. } => skill_slug,
        PreparedSkillWrite::New { slug, .. } => slug,
    };
    let instructions = crate::entities::skill_bundle::rename_skill_markdown(instructions, slug)
        .map_err(AppError::BadRequest)?;
    if instructions.len() > limits::MAX_FOLD_INSTRUCTIONS_BYTES {
        return Err(AppError::BadRequest(
            "Folded skill instructions exceed the byte limit.".into(),
        ));
    }
    if let LearningScope::Step {
        workflow_id,
        step_key,
    } = scope
        && sources.is_model_only(workflow_id.as_uuid(), step_key)
    {
        let replaced_skill = match target {
            FoldTarget::Existing { skill_id, .. } => Some(*skill_id),
            FoldTarget::New { .. } => None,
        };
        check_fold_step_skill_cap_on(
            tx,
            company,
            workflow_id.as_uuid(),
            step_key,
            replaced_skill,
            instructions.len(),
        )
        .await?;
    }

    // 3. Write the new skill revision (or new skill + revision #1 + attachment).
    let (skill_id, skill_slug, revision_id, revision_number) = match skill_write {
        PreparedSkillWrite::Existing {
            skill_id,
            skill_slug,
            next_number,
            name,
            description,
            files,
            ..
        } => {
            let rev_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO skill_revisions \
                 (id, company_id, skill_id, number, name, description, instructions, files, \
                  required_tools, created_by, decision_id, slug, access_level) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, '{}'::text[], $9, $10, $11, $12)",
            )
            .bind(rev_id)
            .bind(company.as_uuid())
            .bind(skill_id)
            .bind(next_number)
            .bind(&name)
            .bind(&description)
            .bind(&instructions)
            .bind(&files)
            .bind(&provenance_json)
            .bind(decision_id)
            .bind(&skill_slug)
            .bind(access_level.as_i16())
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "UPDATE skills SET current_revision_id = $3, updated_at = CURRENT_TIMESTAMP \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(skill_id)
            .bind(rev_id)
            .execute(&mut **tx)
            .await?;
            (skill_id, skill_slug, rev_id, next_number)
        }
        PreparedSkillWrite::New {
            unit_id,
            slug,
            name,
            description,
            files,
            replaces_attachment,
            ..
        } => {
            let skill_id = Uuid::new_v4();
            let rev_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO skills (id, company_id, unit_id, slug, current_revision_id, created_by) \
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(skill_id)
            .bind(company.as_uuid())
            .bind(unit_id)
            .bind(&slug)
            .bind(rev_id)
            .bind(&provenance_json)
            .execute(&mut **tx)
            .await
            .map_err(|err| {
                if let Some(db) = err.as_database_error()
                    && db.code().as_deref() == Some("23505")
                {
                    return AppError::Conflict(format!(
                        "A skill with slug '{slug}' already exists in this company."
                    ));
                }
                AppError::from(err)
            })?;
            sqlx::query(
                "INSERT INTO skill_revisions \
                 (id, company_id, skill_id, number, name, description, instructions, files, \
                  required_tools, created_by, decision_id, slug, access_level) \
                 VALUES ($1, $2, $3, 1, $4, $5, $6, $7, '{}'::text[], $8, $9, $10, $11)",
            )
            .bind(rev_id)
            .bind(company.as_uuid())
            .bind(skill_id)
            .bind(&name)
            .bind(&description)
            .bind(&instructions)
            .bind(&files)
            .bind(&provenance_json)
            .bind(decision_id)
            .bind(&slug)
            .bind(access_level.as_i16())
            .execute(&mut **tx)
            .await?;

            if let Some(attachment) = replaces_attachment {
                let changed = sqlx::query(
                    "UPDATE layer_skills SET skill_id = $3 WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(attachment)
                .bind(skill_id)
                .execute(&mut **tx)
                .await?;
                if changed.rows_affected() != 1 {
                    return Err(learning_changed("Target skill attachment changed."));
                }
            } else {
                let pos = compact_positions_on(tx, company, &layer_target).await?;
                let position = i16::try_from(pos)
                    .map_err(|_| AppError::Internal("Layer skill position overflow".into()))?;
                let (dept_id, chan_id, wf_id, step_key) = match &layer_target {
                    LayerSkillTarget::Department { department_id } => {
                        (Some(*department_id), None, None, None)
                    }
                    LayerSkillTarget::Desk { channel_id } => (None, Some(*channel_id), None, None),
                    LayerSkillTarget::Step {
                        workflow_id,
                        step_key,
                    } => (None, None, Some(*workflow_id), Some(step_key.as_str())),
                };
                sqlx::query(
                    "INSERT INTO layer_skills \
                 (id, company_id, skill_id, layer, department_id, channel_id, workflow_id, \
                  step_key, position, created_by) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                )
                .bind(Uuid::new_v4())
                .bind(company.as_uuid())
                .bind(skill_id)
                .bind(layer_target.layer().as_str())
                .bind(dept_id)
                .bind(chan_id)
                .bind(wf_id)
                .bind(step_key)
                .bind(position)
                .bind(&provenance_json)
                .execute(&mut **tx)
                .await?;
            }
            (skill_id, slug, rev_id, 1)
        }
    };

    // 4. Atomically retire every absorbed learning with `retired_reason = 'folded'` and `folded_into`.
    let updated = sqlx::query(
        "UPDATE learnings \
            SET state = 'retired', \
                retired_at = clock_timestamp(), \
                retired_by = $3, \
                retired_reason = 'folded', \
                folded_into = $4 \
          WHERE company_id = $1 AND id = ANY($2) AND state = 'active'",
    )
    .bind(company.as_uuid())
    .bind(&unique_ids)
    .bind(&provenance_json)
    .bind(revision_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if usize::try_from(updated).unwrap_or(0) != unique_ids.len() {
        return Err(learning_changed(
            "One or more absorbed learnings changed concurrently during fold.",
        ));
    }

    Ok(FoldResult {
        skill_id,
        skill_slug,
        revision_id,
        revision_number,
        retired_learnings: unique_ids.into_iter().map(LearningId::new).collect(),
    })
}

pub(crate) async fn fold_target_unit_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
) -> AppResult<Uuid> {
    Ok(match scope {
        LearningScope::Department { department_id } => department_id.as_uuid(),
        LearningScope::Desk { channel_id } => sqlx::query_scalar(
            "SELECT department_id FROM channels \
                      WHERE company_id = $1 AND id = $2 AND kind = 'desk'",
        )
        .bind(company.as_uuid())
        .bind(channel_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Desk not found.".into()))?,
        LearningScope::Step { workflow_id, .. } => sqlx::query_scalar(
            "SELECT COALESCE(wd.managing_department_id, root.id) \
                       FROM workflow_definitions AS wd \
                       JOIN departments AS root \
                         ON root.company_id = wd.company_id AND root.is_root \
                      WHERE wd.company_id = $1 AND wd.id = $2",
        )
        .bind(company.as_uuid())
        .bind(workflow_id.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| AppError::NotFound("Workflow not found.".into()))?,
    })
}

pub(crate) async fn fold_scope_is_public_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
) -> AppResult<bool> {
    let (kind, id) = match scope {
        LearningScope::Department { department_id } => ("department", department_id.as_uuid()),
        LearningScope::Desk { channel_id } => ("desk", *channel_id),
        LearningScope::Step { workflow_id, .. } => ("step", workflow_id.as_uuid()),
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM channels AS desk
            WHERE desk.company_id = $1 AND desk.kind = 'desk' AND desk.access_mode = 'public'
              AND CASE $2
                WHEN 'desk' THEN desk.id = $3
                WHEN 'department' THEN public.unit_reaches($1, desk.department_id, $3)
                WHEN 'step' THEN EXISTS (
                    SELECT 1 FROM workflow_bindings AS binding
                    JOIN workflow_binding_revisions AS config ON config.company_id = binding.company_id
                        AND config.binding_id = binding.id AND config.revision = binding.configuration_revision
                    JOIN workflow_versions AS version ON version.company_id = config.company_id AND version.id = config.version_id
                    WHERE binding.company_id = $1 AND binding.active AND binding.channel_id = desk.id
                      AND version.workflow_id = $3
                )
                ELSE false END
        )",
    )
    .bind(company.as_uuid())
    .bind(kind)
    .bind(id)
    .fetch_one(&mut **tx)
    .await?)
}

/// Checks the complete set of step skill instructions after a fold.
async fn check_fold_step_skill_cap_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow_id: Uuid,
    step_key: &str,
    replaced_skill: Option<Uuid>,
    new_bytes: usize,
) -> AppResult<()> {
    let existing_bytes: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(octet_length(rev.instructions)), 0)::bigint \
           FROM layer_skills AS ls \
           JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
           JOIN skill_revisions AS rev ON rev.id = s.current_revision_id \
          WHERE ls.company_id = $1 AND ls.layer = 'step' \
            AND ls.workflow_id = $2 AND ls.step_key = $3
            AND ($4::uuid IS NULL OR ls.skill_id <> $4)",
    )
    .bind(company.as_uuid())
    .bind(workflow_id)
    .bind(step_key)
    .bind(replaced_skill)
    .fetch_one(&mut **tx)
    .await?;
    let total = usize::try_from(existing_bytes)
        .unwrap_or(usize::MAX)
        .saturating_add(new_bytes);
    if total > MAX_MODEL_ONLY_STEP_SKILL_BYTES {
        return Err(AppError::BadRequest(format!(
            "{TOO_LARGE_FOR_STEP_CODE}: step '{step_key}' is a model-only step and its attached step skills would total {total} bytes (limit {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes)."
        )));
    }
    Ok(())
}

/// Manager-initiated manual fold (no decision required) (`05` Batch B #4).
pub(super) async fn fold_manual(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    input: FoldLearningsInput,
) -> AppResult<FoldResult> {
    let workflows: Vec<_> = match &input.scope {
        LearningScope::Step { workflow_id, .. } => vec![workflow_id.as_uuid()],
        _ => Vec::new(),
    };
    let sources = if workflows.is_empty() {
        WorkflowSources::default()
    } else {
        WorkflowSources::load_on(
            &mut *persistence.pool().acquire().await?,
            company,
            &workflows,
        )
        .await?
    };
    let mut tx = management::begin(persistence, company, actor).await?;
    let actor_level = match &input.scope {
        LearningScope::Department { department_id } => {
            let level = management::authorize_target_on(
                &mut tx,
                company,
                actor,
                ManagementTarget::Unit(*department_id),
            )
            .await?;
            let archived: Option<bool> = sqlx::query_scalar(
                "SELECT (archived_at IS NOT NULL) FROM departments \
                  WHERE company_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(department_id.as_uuid())
            .fetch_optional(&mut *tx)
            .await?;
            if archived != Some(false) {
                return Err(AppError::Conflict(
                    "Department is archived or missing.".into(),
                ));
            }
            level
        }
        LearningScope::Desk { channel_id } => {
            let dept_id: Uuid = sqlx::query_scalar(
                "SELECT department_id FROM channels \
                  WHERE company_id = $1 AND id = $2 AND kind = 'desk'",
            )
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::NotFound("Desk not found.".into()))?;
            let level = management::authorize_target_on(
                &mut tx,
                company,
                actor,
                ManagementTarget::Unit(DepartmentId::new(dept_id)),
            )
            .await?;
            let dept_archived: Option<bool> = sqlx::query_scalar(
                "SELECT (archived_at IS NOT NULL) FROM departments \
                  WHERE company_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(dept_id)
            .fetch_optional(&mut *tx)
            .await?;
            if dept_archived != Some(false) {
                return Err(AppError::Conflict(
                    "Department is archived or missing.".into(),
                ));
            }
            let desk_ok: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM channels \
                  WHERE company_id = $1 AND id = $2 AND kind = 'desk' FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_optional(&mut *tx)
            .await?;
            if desk_ok.is_none() {
                return Err(AppError::NotFound("Desk not found.".into()));
            }
            level
        }
        LearningScope::Step { workflow_id, .. } => {
            let level = management::authorize_target_on(
                &mut tx,
                company,
                actor,
                ManagementTarget::Definition(*workflow_id),
            )
            .await?;
            let archived: Option<bool> = sqlx::query_scalar(
                "SELECT archived FROM workflow_definitions \
                  WHERE company_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(workflow_id.as_uuid())
            .fetch_optional(&mut *tx)
            .await?;
            if archived != Some(false) {
                return Err(AppError::Conflict(
                    "Workflow is archived or missing.".into(),
                ));
            }
            level
        }
    };

    if !sources.is_current_on(&mut tx, company, &workflows).await? {
        return Err(learning_changed(
            "The workflow changed while preparing the fold.",
        ));
    }
    let result = apply_fold_on(
        &mut tx,
        company,
        actor.user_id(),
        actor_level,
        None,
        &input.scope,
        &input.target,
        &input.instructions,
        &input.absorbs,
        &sources,
    )
    .await?;
    tx.commit().await?;
    Ok(result)
}

/// Applies `practice_moves` atomically inside `definitions::publish_on` (`05` Batch D #2,
/// `FBL-P05-G1-F5`, `FBL-P05-G1-F6`).
///
/// Caller holds `companies FOR NO KEY UPDATE`. Locks `workflow_definitions FOR UPDATE` first.
pub(in crate::adapters::persistence) async fn apply_publish_practice_moves_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow_id: WorkflowId,
    actor: WorkflowActor,
    new_steps: &BTreeMap<String, ModelStepDescriptor>,
    bound_steps: &BoundModelSteps,
    moves: &[PracticeMove],
) -> AppResult<()> {
    if moves.is_empty() {
        return Ok(());
    }
    // Lock workflow definition first in global order.
    let wf_exists: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflow_definitions WHERE company_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    if wf_exists.is_none() {
        return Err(AppError::NotFound("Workflow definition not found.".into()));
    }

    // 1. Validate directive graph (no duplicates, no overlap between `from_step` and `to_step`).
    bound_steps
        .ensure_current_on(tx, company, workflow_id.as_uuid())
        .await?;
    let mut from_set: BTreeSet<String> = BTreeSet::new();
    let mut to_set: BTreeSet<String> = BTreeSet::new();
    let mut normalized_moves: Vec<(String, Option<String>)> = Vec::with_capacity(moves.len());

    for m in moves {
        let from = m.from_step.trim().to_owned();
        if from.is_empty() || from.len() > limits::MAX_STEP_KEY_BYTES {
            return Err(AppError::BadRequest(
                "Invalid from_step in practice_moves.".into(),
            ));
        }
        if !from_set.insert(from.clone()) {
            return Err(AppError::BadRequest(format!(
                "Duplicate from_step '{from}' in practice_moves."
            )));
        }
        match &m.action {
            PracticeMoveAction::Move { to_step } => {
                let to = to_step.trim().to_owned();
                if to.is_empty() || to.len() > limits::MAX_STEP_KEY_BYTES {
                    return Err(AppError::BadRequest(
                        "Invalid to_step in practice_moves.".into(),
                    ));
                }
                practice_move_target(new_steps, &from, &to)?;
                to_set.insert(to.clone());
                normalized_moves.push((from, Some(to)));
            }
            PracticeMoveAction::Retire { retire } => {
                if !*retire {
                    return Err(AppError::BadRequest(
                        "practice_moves retire directive must set retire=true.".into(),
                    ));
                }
                normalized_moves.push((from, None));
            }
        }
    }
    if from_set.iter().any(|s| to_set.contains(s)) {
        return Err(AppError::BadRequest(
            "practice_moves cannot chain or overlap from_step and to_step keys.".into(),
        ));
    }

    let actor_provenance = actor_provenance_on(tx, actor.user_id()).await?;
    let provenance_json = serde_json::to_value(&actor_provenance)
        .map_err(|err| AppError::Internal(err.to_string()))?;

    // Lock all affected `layer_skills` and active `learnings` in deterministic order.
    let all_step_keys: Vec<String> = from_set.union(&to_set).cloned().collect();
    let _locked_skills: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND workflow_id = $2 \
            AND step_key = ANY($3) \
          ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(&all_step_keys)
    .fetch_all(&mut **tx)
    .await?;

    let locked_learnings: Vec<StepLearningRowProxy> = sqlx::query_as(
        "SELECT id, step_key, kind, text, label, access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND scope = 'step' AND workflow_id = $2 \
            AND step_key = ANY($3) AND state = 'active' \
          ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(&all_step_keys)
    .fetch_all(&mut **tx)
    .await?;

    // Track cumulative counts on every `to_step` across converging moves (`FBL-P05-G1-F6`).
    let mut to_rules_count: BTreeMap<String, usize> = BTreeMap::new();
    let mut to_examples_count: BTreeMap<String, usize> = BTreeMap::new();
    for row in &locked_learnings {
        if to_set.contains(&row.step_key) {
            if row.kind == "rule" {
                *to_rules_count.entry(row.step_key.clone()).or_default() += 1;
            } else {
                *to_examples_count.entry(row.step_key.clone()).or_default() += 1;
            }
        }
    }

    // Clearance (p01 `require_clearance`): every learning a directive supersedes or retires must
    // be within the publisher's level, or the whole publish is refused.
    let level = authority::authorize_person_read_on(tx, company, actor).await?;
    for (from_step, maybe_to) in &normalized_moves {
        let kept = maybe_to
            .is_none()
            .then(|| new_steps.get(from_step))
            .flatten();
        require_clearance_for_all(
            level,
            locked_learnings.iter().filter(|l| {
                &l.step_key == from_step && kept.is_none_or(|k| is_missing_label_example(l, k))
            }),
            "move or retire",
        )?;
    }

    for (from_step, maybe_to) in normalized_moves {
        let from_learnings: Vec<&StepLearningRowProxy> = locked_learnings
            .iter()
            .filter(|l| l.step_key == from_step)
            .collect();

        match maybe_to {
            Some(to_step) => {
                let target_desc = new_steps.get(&to_step).ok_or_else(|| {
                    AppError::BadRequest(format!("Target step '{to_step}' not found."))
                })?;
                move_step_learnings_and_skills_on(
                    tx,
                    company,
                    workflow_id,
                    &from_step,
                    &to_step,
                    target_desc,
                    &from_learnings,
                    &mut to_rules_count,
                    &mut to_examples_count,
                    &provenance_json,
                    bound_steps,
                )
                .await?;
            }
            None => {
                // `Retire` (`FBL-P05-G1-F6`): if `from_step` is STILL in the new version
                // (label-only removal), retire ONLY active examples whose label is missing!
                // If `from_step` is removed, retire ALL active step learnings + detach step skills.
                if let Some(kept_desc) = new_steps.get(&from_step) {
                    let missing_example_ids: Vec<Uuid> = from_learnings
                        .iter()
                        .filter(|l| is_missing_label_example(l, kept_desc))
                        .map(|l| l.id)
                        .collect();
                    if !missing_example_ids.is_empty() {
                        sqlx::query(
                            "UPDATE learnings \
                                SET state = 'retired', \
                                    retired_at = clock_timestamp(), \
                                    retired_by = $3, \
                                    retired_reason = 'orphan_retired' \
                              WHERE company_id = $1 AND id = ANY($2) AND state = 'active'",
                        )
                        .bind(company.as_uuid())
                        .bind(&missing_example_ids)
                        .bind(&provenance_json)
                        .execute(&mut **tx)
                        .await?;
                    }
                } else {
                    let retire_ids: Vec<Uuid> = from_learnings.iter().map(|l| l.id).collect();
                    if !retire_ids.is_empty() {
                        sqlx::query(
                            "UPDATE learnings \
                                SET state = 'retired', \
                                    retired_at = clock_timestamp(), \
                                    retired_by = $3, \
                                    retired_reason = 'orphan_retired' \
                              WHERE company_id = $1 AND id = ANY($2) AND state = 'active'",
                        )
                        .bind(company.as_uuid())
                        .bind(&retire_ids)
                        .bind(&provenance_json)
                        .execute(&mut **tx)
                        .await?;
                    }
                    sqlx::query(
                        "DELETE FROM layer_skills \
                          WHERE company_id = $1 AND layer = 'step' \
                            AND workflow_id = $2 AND step_key = $3",
                    )
                    .bind(company.as_uuid())
                    .bind(workflow_id.as_uuid())
                    .bind(&from_step)
                    .execute(&mut **tx)
                    .await?;
                }
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn move_step_learnings_and_skills_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow_id: WorkflowId,
    from_step: &str,
    to_step: &str,
    target_desc: &ModelStepDescriptor,
    from_learnings: &[&StepLearningRowProxy],
    to_rules_count: &mut BTreeMap<String, usize>,
    to_examples_count: &mut BTreeMap<String, usize>,
    provenance_json: &serde_json::Value,
    bound_steps: &BoundModelSteps,
) -> AppResult<usize> {
    // 1. Validate every example's label exists on `to_step` BEFORE mutating anything.
    let mut add_rules = 0usize;
    let mut add_examples = 0usize;
    for l in from_learnings {
        if l.kind == "example" {
            let label_ok = l.label.as_deref().is_some_and(|label| {
                crate::application::workflow::authoring::validate_step_learning(
                    to_step,
                    Some(&target_desc.labels),
                    Some(label),
                )
                .is_ok()
            });
            if !label_ok {
                return Err(AppError::BadRequest(format!(
                    "{LEARNING_LABEL_MISSING_CODE}: target step '{to_step}' does not define label '{}'.",
                    l.label.as_deref().unwrap_or("")
                )));
            }
            add_examples += 1;
        } else {
            add_rules += 1;
        }
    }

    let rules_after = to_rules_count.get(to_step).copied().unwrap_or(0) + add_rules;
    if rules_after > limits::MAX_STEP_RULES {
        return Err(AppError::Conflict(format!(
            "{CAP_REACHED_CODE}: moving rules to step '{to_step}' would exceed the limit of {} rules.",
            limits::MAX_STEP_RULES
        )));
    }
    let examples_after = to_examples_count.get(to_step).copied().unwrap_or(0) + add_examples;
    if examples_after > limits::MAX_STEP_EXAMPLES {
        return Err(AppError::Conflict(format!(
            "{CAP_REACHED_CODE}: moving examples to step '{to_step}' would exceed the limit of {} examples.",
            limits::MAX_STEP_EXAMPLES
        )));
    }
    to_rules_count.insert(to_step.to_owned(), rules_after);
    to_examples_count.insert(to_step.to_owned(), examples_after);

    // 2. Supersede each learning on `from_step` onto `to_step`.
    let mut moved_count = 0usize;
    for l in from_learnings {
        sqlx::query(
            "UPDATE learnings \
                SET state = 'retired', \
                    retired_at = clock_timestamp(), \
                    retired_by = $3, \
                    retired_reason = 'superseded' \
              WHERE company_id = $1 AND id = $2 AND state = 'active'",
        )
        .bind(company.as_uuid())
        .bind(l.id)
        .bind(provenance_json)
        .execute(&mut **tx)
        .await?;

        let new_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO learnings \
             (id, company_id, scope, workflow_id, step_key, kind, text, label, \
              access_level, origin, created_by, replaces_id) \
             VALUES ($1, $2, 'step', $3, $4, $5, $6, $7, $8::smallint, 'manual', $9, $10)",
        )
        .bind(new_id)
        .bind(company.as_uuid())
        .bind(workflow_id.as_uuid())
        .bind(to_step)
        .bind(&l.kind)
        .bind(&l.text)
        .bind(&l.label)
        .bind(l.access_level)
        .bind(provenance_json)
        .bind(l.id)
        .execute(&mut **tx)
        .await?;
        moved_count += 1;
    }

    // 3. Re-point step skills from `from_step` to `to_step` (dedup + <= 8 cap + compaction).
    let to_existing_skills: Vec<Uuid> = sqlx::query_scalar(
        "SELECT skill_id FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND workflow_id = $2 AND step_key = $3",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(to_step)
    .fetch_all(&mut **tx)
    .await?;
    let to_existing_set: BTreeSet<Uuid> = to_existing_skills.into_iter().collect();

    let from_skill_rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, skill_id FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND workflow_id = $2 AND step_key = $3 \
          ORDER BY position ASC, id ASC",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(from_step)
    .fetch_all(&mut **tx)
    .await?;

    let mut to_move_ids = Vec::new();
    let mut to_delete_dup_ids = Vec::new();
    for (row_id, skill_id) in from_skill_rows {
        if to_existing_set.contains(&skill_id) {
            to_delete_dup_ids.push(row_id);
        } else {
            to_move_ids.push(row_id);
        }
    }
    if to_existing_set.len() + to_move_ids.len() > MAX_LAYER_SKILLS_PER_TARGET {
        return Err(AppError::BadRequest(format!(
            "Moving step skills to '{to_step}' would exceed the maximum of {MAX_LAYER_SKILLS_PER_TARGET} skills."
        )));
    }
    if !to_move_ids.is_empty()
        && (target_desc.step_type != ModelStep::AgentRun || bound_steps.is_model_only(to_step))
    {
        let bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(octet_length(revision.instructions)), 0)::bigint
               FROM skills AS skill
               JOIN skill_revisions AS revision ON revision.skill_id = skill.id
                 AND revision.id = skill.current_revision_id
              WHERE skill.company_id = $1 AND EXISTS (
                SELECT 1 FROM layer_skills AS layer
                 WHERE layer.company_id = skill.company_id AND layer.skill_id = skill.id
                   AND layer.layer = 'step' AND layer.workflow_id = $2 AND layer.step_key IN ($3, $4)
              )",
        )
        .bind(company.as_uuid())
        .bind(workflow_id.as_uuid())
        .bind(from_step)
        .bind(to_step)
        .fetch_one(&mut **tx)
        .await?;
        if bytes > MAX_MODEL_ONLY_STEP_SKILL_BYTES as i64 {
            return Err(AppError::BadRequest(format!(
                "{TOO_LARGE_FOR_STEP_CODE}: moving skills to '{to_step}' exceeds the model-only step limit of {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes."
            )));
        }
    }
    if !to_delete_dup_ids.is_empty() {
        sqlx::query("DELETE FROM layer_skills WHERE company_id = $1 AND id = ANY($2)")
            .bind(company.as_uuid())
            .bind(&to_delete_dup_ids)
            .execute(&mut **tx)
            .await?;
    }
    if !to_move_ids.is_empty() {
        let to_target = LayerSkillTarget::Step {
            workflow_id: workflow_id.as_uuid(),
            step_key: to_step.to_owned(),
        };
        let mut next_pos = compact_positions_on(tx, company, &to_target).await?;
        for row_id in to_move_ids {
            let pos = i16::try_from(next_pos)
                .map_err(|_| AppError::Internal("Layer skill position overflow".into()))?;
            sqlx::query(
                "UPDATE layer_skills SET step_key = $3, position = $4 \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(row_id)
            .bind(to_step)
            .bind(pos)
            .execute(&mut **tx)
            .await?;
            next_pos += 1;
            moved_count += 1;
        }
    }
    Ok(moved_count)
}

#[derive(sqlx::FromRow, Clone)]
struct StepLearningRowProxy {
    id: Uuid,
    step_key: String,
    kind: String,
    text: String,
    label: Option<String>,
    access_level: i16,
}

/// The p01 rule for changing an existing learning (`writes::require_clearance`), applied to every
/// learning a publish move, orphan move or orphan retire supersedes or retires: one learning above
/// the actor's clearance refuses the whole operation before anything changes.
fn require_clearance_for_all<'a>(
    level: LevelActor,
    learnings: impl IntoIterator<Item = &'a StepLearningRowProxy>,
    action: &str,
) -> AppResult<()> {
    for learning in learnings {
        let required = AccessLevel::try_from(learning.access_level).unwrap_or(AccessLevel::MAX);
        super::writes::require_clearance(level, required, action)?;
    }
    Ok(())
}

/// Active examples of a kept step whose label the step no longer offers.
fn is_missing_label_example(learning: &StepLearningRowProxy, kept: &ModelStepDescriptor) -> bool {
    learning.kind == "example"
        && !learning
            .label
            .as_deref()
            .is_some_and(|label| kept.labels.contains(label))
}

fn practice_move_target<'a>(
    steps: &'a BTreeMap<String, ModelStepDescriptor>,
    from_step: &str,
    to_step: &str,
) -> AppResult<&'a ModelStepDescriptor> {
    if steps.contains_key(from_step) {
        return Err(AppError::Conflict(format!(
            "Cannot move step '{from_step}' because it still exists as a model step."
        )));
    }
    steps.get(to_step).ok_or_else(|| {
        AppError::BadRequest(format!(
            "Target step '{to_step}' is not an active model step."
        ))
    })
}

/// Manual orphan move from the workflow Learnings page (`05` Batch D #3).
pub(super) async fn move_orphan_step_practices(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    workflow: WorkflowId,
    from_step: &str,
    to_step: &str,
) -> AppResult<usize> {
    let mut conn = persistence.pool().acquire().await?;
    let metadata = WorkflowSources::load_on(&mut conn, company, &[workflow.as_uuid()]).await?;
    let bound_steps = BoundModelSteps::load_on(&mut conn, company, workflow.as_uuid()).await?;
    drop(conn);

    let mut tx = management::begin(persistence, company, actor).await?;
    let level = management::authorize_target_on(
        &mut tx,
        company,
        actor,
        ManagementTarget::Definition(workflow),
    )
    .await?;

    let steps = current_model_steps_on(&mut tx, company, workflow, &metadata).await?;
    bound_steps
        .ensure_current_on(&mut tx, company, workflow.as_uuid())
        .await?;
    let target_desc = practice_move_target(&steps, from_step, to_step)?;

    let keys = vec![from_step.to_owned(), to_step.to_owned()];
    let _locked_skills: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND workflow_id = $2 \
            AND step_key = ANY($3) ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .bind(&keys)
    .fetch_all(&mut *tx)
    .await?;

    let locked: Vec<StepLearningRowProxy> = sqlx::query_as(
        "SELECT id, step_key, kind, text, label, access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND scope = 'step' AND workflow_id = $2 \
            AND step_key = ANY($3) AND state = 'active' \
          ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .bind(&keys)
    .fetch_all(&mut *tx)
    .await?;

    let mut to_rules = BTreeMap::new();
    let mut to_examples = BTreeMap::new();
    for l in &locked {
        if l.step_key == to_step {
            if l.kind == "rule" {
                *to_rules.entry(to_step.to_owned()).or_default() += 1;
            } else {
                *to_examples.entry(to_step.to_owned()).or_default() += 1;
            }
        }
    }
    let from_refs: Vec<&StepLearningRowProxy> =
        locked.iter().filter(|l| l.step_key == from_step).collect();
    require_clearance_for_all(level, from_refs.iter().copied(), "move")?;
    let prov = serde_json::to_value(actor_provenance_on(&mut tx, actor.user_id()).await?)
        .map_err(|e| AppError::Internal(e.to_string()))?;

    let moved = move_step_learnings_and_skills_on(
        &mut tx,
        company,
        workflow,
        from_step,
        to_step,
        target_desc,
        &from_refs,
        &mut to_rules,
        &mut to_examples,
        &prov,
        &bound_steps,
    )
    .await?;

    // Re-check 4 KiB model-only step skill cap on `to_step` after moving skills.
    crate::adapters::persistence::skill::revisions::check_workflow_publish_step_skills_on(
        &mut tx,
        company,
        workflow.as_uuid(),
        &steps,
    )
    .await?;

    tx.commit().await?;
    Ok(moved)
}

/// Manual orphan retire from the workflow Learnings page (`05` Batch D #3).
pub(super) async fn retire_orphan_step_practices(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    workflow: WorkflowId,
    from_step: &str,
) -> AppResult<usize> {
    let metadata = WorkflowSources::load_on(
        &mut *persistence.pool().acquire().await?,
        company,
        &[workflow.as_uuid()],
    )
    .await?;
    let mut tx = management::begin(persistence, company, actor).await?;
    let level = management::authorize_target_on(
        &mut tx,
        company,
        actor,
        ManagementTarget::Definition(workflow),
    )
    .await?;

    let steps = current_model_steps_on(&mut tx, company, workflow, &metadata).await?;
    // A step the current version still has loses only its missing-label examples; a removed step
    // loses every learning and its step skills.
    let kept = steps.get(from_step);

    // Same lock order as the move paths: step `layer_skills`, then step `learnings`.
    let _locked_skills: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND workflow_id = $2 AND step_key = $3 \
          ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .bind(from_step)
    .fetch_all(&mut *tx)
    .await?;
    let locked: Vec<StepLearningRowProxy> = sqlx::query_as(
        "SELECT id, step_key, kind, text, label, access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND scope = 'step' AND workflow_id = $2 \
            AND step_key = $3 AND state = 'active' \
          ORDER BY id ASC FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .bind(from_step)
    .fetch_all(&mut *tx)
    .await?;
    let affected: Vec<&StepLearningRowProxy> = locked
        .iter()
        .filter(|l| kept.is_none_or(|k| is_missing_label_example(l, k)))
        .collect();
    require_clearance_for_all(level, affected.iter().copied(), "retire")?;

    let prov = serde_json::to_value(actor_provenance_on(&mut tx, actor.user_id()).await?)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let retire_ids: Vec<Uuid> = affected.iter().map(|l| l.id).collect();
    let mut retired = 0u64;
    if !retire_ids.is_empty() {
        retired += sqlx::query(
            "UPDATE learnings \
                SET state = 'retired', retired_at = clock_timestamp(), \
                    retired_by = $3, retired_reason = 'orphan_retired' \
              WHERE company_id = $1 AND id = ANY($2) AND state = 'active'",
        )
        .bind(company.as_uuid())
        .bind(&retire_ids)
        .bind(&prov)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    if kept.is_none() {
        retired += sqlx::query(
            "DELETE FROM layer_skills \
              WHERE company_id = $1 AND layer = 'step' \
                AND workflow_id = $2 AND step_key = $3",
        )
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .bind(from_step)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    let retired = usize::try_from(retired).unwrap_or(usize::MAX);

    tx.commit().await?;
    Ok(retired)
}

async fn current_model_steps_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow: WorkflowId,
    sources: &WorkflowSources,
) -> AppResult<BTreeMap<String, ModelStepDescriptor>> {
    let archived: Option<bool> = sqlx::query_scalar(
        "SELECT archived FROM workflow_definitions WHERE company_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    if archived != Some(false)
        || !sources
            .is_current_on(tx, company, &[workflow.as_uuid()])
            .await?
    {
        return Err(learning_changed(
            "The workflow changed or was archived while preparing the practice change.",
        ));
    }
    sources
        .latest_published_model_steps(workflow.as_uuid())
        .cloned()
        .ok_or_else(|| {
            AppError::Conflict("Publish the workflow before changing orphaned practices.".into())
        })
}
