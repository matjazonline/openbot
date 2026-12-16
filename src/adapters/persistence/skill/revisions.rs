//! Immutable skill revision helpers, layer constraint checks, revision listing, and
//! access-scoped "Where used" queries (`plan/.archive/feedback-learning` 04 Batches A, B & D).

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::workflow::registry::ModelStep,
    domain::workflow::CompanyId,
    entities::{
        creation::CreationProvenance,
        skill::{
            LayerSkillLayer, MAX_MODEL_ONLY_STEP_SKILL_BYTES, SkillAgentRevisionUse, SkillLayerUse,
            SkillRevision, SkillWhereUsed, TOO_LARGE_FOR_STEP_CODE, TOOLS_ON_LAYER_CODE,
        },
    },
};

/// Returns `true` if `step_key` is a model-only step (`ai.classify` or `decision.agent`) in
/// `source` (YAML/JSON workflow definition).
pub(crate) fn step_is_model_only_in_source(source: &str, step_key: &str) -> bool {
    let Ok(doc) = serde_yaml::from_str::<serde_json::Value>(source) else {
        return false;
    };
    let Some(ty) = doc
        .get("steps")
        .and_then(serde_json::Value::as_object)
        .and_then(|steps| steps.get(step_key))
        .and_then(|step| step.get("type"))
        .and_then(serde_json::Value::as_str)
    else {
        return false;
    };
    matches!(
        ModelStep::of(ty),
        Some(ModelStep::Classify | ModelStep::Decide)
    )
}

/// Returns all step keys in `source` whose step type is `ai.classify` or `decision.agent`.
pub(crate) fn model_only_step_keys_in_source(source: &str) -> BTreeSet<String> {
    let Ok(doc) = serde_yaml::from_str::<serde_json::Value>(source) else {
        return BTreeSet::new();
    };
    let Some(steps) = doc.get("steps").and_then(serde_json::Value::as_object) else {
        return BTreeSet::new();
    };
    steps
        .iter()
        .filter(|(_, step)| {
            step.get("type")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|ty| {
                    matches!(
                        ModelStep::of(ty),
                        Some(ModelStep::Classify | ModelStep::Decide)
                    )
                })
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// Checks whether `(workflow_id, step_key)` is `ai.classify` or `decision.agent` in the
/// workflow's current draft OR any stored published version (`FBL-P04-G1-F4`).
pub(crate) async fn step_is_model_only_in_any_source_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow_id: Uuid,
    step_key: &str,
) -> AppResult<bool> {
    let sources: Vec<String> = sqlx::query_scalar(
        "SELECT source FROM workflow_definitions WHERE company_id = $1 AND id = $2 \
         UNION ALL \
         SELECT source FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(company.as_uuid())
    .bind(workflow_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(sources
        .iter()
        .any(|source| step_is_model_only_in_source(source, step_key)))
}

/// Shared constraint check run by `update_company`, `restore_company`, AND
/// `update_company_skill_on` (`blueprint_apply`) before writing a new skill revision
/// (`FBL-P04-G1-F4`).
///
/// Enforces:
/// 1. `skill.tools_on_layer`: a skill attached to any layer cannot acquire `required_tools`.
/// 2. `skill.too_large_for_step`: a skill attached to any `ai.classify` or `decision.agent`
///    step cannot push that step's total step-skill instructions over 4 KiB.
pub(crate) async fn check_revision_layer_constraints_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    skill_id: Uuid,
    required_tools: &[String],
    new_instructions_bytes: usize,
) -> AppResult<()> {
    if !required_tools.is_empty() {
        let on_layer: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM layer_skills WHERE company_id = $1 AND skill_id = $2)",
        )
        .bind(company.as_uuid())
        .bind(skill_id)
        .fetch_one(&mut **tx)
        .await?;
        if on_layer {
            return Err(AppError::BadRequest(format!(
                "{TOOLS_ON_LAYER_CODE}: detach this skill from all department, desk, and step layers before adding required tools."
            )));
        }
    }

    let step_attachments: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT workflow_id, step_key \
           FROM layer_skills \
          WHERE company_id = $1 AND layer = 'step' AND skill_id = $2",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .fetch_all(&mut **tx)
    .await?;

    for (workflow_id, step_key) in step_attachments {
        if !step_is_model_only_in_any_source_on(tx, company, workflow_id, &step_key).await? {
            continue;
        }
        let other_bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(octet_length(rev.instructions)), 0)::bigint \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'step' \
                AND ls.workflow_id = $2 AND ls.step_key = $3 \
                AND ls.skill_id <> $4",
        )
        .bind(company.as_uuid())
        .bind(workflow_id)
        .bind(&step_key)
        .bind(skill_id)
        .fetch_one(&mut **tx)
        .await?;
        let total = usize::try_from(other_bytes.max(0))
            .unwrap_or(usize::MAX)
            .saturating_add(new_instructions_bytes);
        if total > MAX_MODEL_ONLY_STEP_SKILL_BYTES {
            return Err(AppError::BadRequest(format!(
                "{TOO_LARGE_FOR_STEP_CODE}: step '{step_key}' on workflow {workflow_id} is a model-only step and its attached step skills would total {total} bytes (limit {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes)."
            )));
        }
    }
    Ok(())
}

/// Enforces the 4 KiB model-only step-skill bound when publishing a workflow version
/// (`FBL-P04-G1-F4`), catching a draft that changes a step from `agent.run` to
/// `ai.classify` or `decision.agent` after large step skills were attached.
pub(crate) async fn check_workflow_publish_step_skills_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    workflow_id: Uuid,
    source: &str,
) -> AppResult<()> {
    let model_only_steps = model_only_step_keys_in_source(source);
    if model_only_steps.is_empty() {
        return Ok(());
    }
    for step_key in model_only_steps {
        let total_bytes: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(octet_length(rev.instructions)), 0)::bigint \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.skill_id = s.id AND rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'step' \
                AND ls.workflow_id = $2 AND ls.step_key = $3",
        )
        .bind(company.as_uuid())
        .bind(workflow_id)
        .bind(&step_key)
        .fetch_one(&mut **tx)
        .await?;
        let total = usize::try_from(total_bytes.max(0)).unwrap_or(usize::MAX);
        if total > MAX_MODEL_ONLY_STEP_SKILL_BYTES {
            return Err(AppError::BadRequest(format!(
                "{TOO_LARGE_FOR_STEP_CODE}: step '{step_key}' is a model-only step and its attached step skills total {total} bytes (limit {MAX_MODEL_ONLY_STEP_SKILL_BYTES} bytes)."
            )));
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct SkillRevisionRow {
    id: Uuid,
    company_id: Option<Uuid>,
    skill_id: Uuid,
    number: i32,
    name: String,
    description: String,
    instructions: String,
    files: serde_json::Value,
    required_tools: Vec<String>,
    created_by: serde_json::Value,
    decision_id: Option<Uuid>,
    restored_from_id: Option<Uuid>,
    restored_from_number: Option<i32>,
    created_at: DateTime<Utc>,
}

impl TryFrom<SkillRevisionRow> for SkillRevision {
    type Error = AppError;
    fn try_from(row: SkillRevisionRow) -> AppResult<Self> {
        let id = row.id;
        Ok(Self {
            id,
            company_id: row.company_id,
            skill_id: row.skill_id,
            number: row.number,
            name: row.name,
            description: row.description,
            instructions: row.instructions,
            files: serde_json::from_value(row.files)
                .map_err(|_| AppError::Internal(format!("Invalid skill revision {id} files")))?,
            required_tools: row.required_tools,
            created_by: serde_json::from_value::<CreationProvenance>(row.created_by).map_err(
                |err| AppError::Internal(format!("Invalid skill revision {id} provenance: {err}")),
            )?,
            decision_id: row.decision_id,
            restored_from_id: row.restored_from_id,
            restored_from_number: row.restored_from_number,
            created_at: row.created_at,
        })
    }
}

pub(crate) async fn list_revisions_on(
    pool: &PgPool,
    company_id: Uuid,
    skill_id: Uuid,
) -> AppResult<Vec<SkillRevision>> {
    let rows: Vec<SkillRevisionRow> = sqlx::query_as(
        "SELECT rev.id, rev.company_id, rev.skill_id, rev.number, rev.name, rev.description, \
                rev.instructions, rev.files, rev.required_tools, rev.created_by, rev.decision_id, \
                rev.restored_from_id, origin_rev.number AS restored_from_number, rev.created_at \
           FROM skill_revisions AS rev \
           LEFT JOIN skill_revisions AS origin_rev \
             ON origin_rev.skill_id = rev.skill_id AND origin_rev.id = rev.restored_from_id \
          WHERE rev.company_id = $1 AND rev.skill_id = $2 \
          ORDER BY rev.number DESC",
    )
    .bind(company_id)
    .bind(skill_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// Access-scoped "Where used" view (`FBL-P04-G1-F6`): returns only layer attachments and live
/// agent revisions in units/workflows/agents the actor manages; unmanaged references are folded
/// into `hidden_count` without leaking names or IDs.
pub(crate) async fn where_used_on(
    pool: &PgPool,
    actor: Uuid,
    company_id: Uuid,
    skill_id: Uuid,
) -> AppResult<SkillWhereUsed> {
    #[derive(sqlx::FromRow)]
    struct LayerUseRow {
        attachment_id: Uuid,
        layer: String,
        target_label: String,
        step_key: Option<String>,
        position: i16,
        visible: bool,
    }
    let layer_rows: Vec<LayerUseRow> = sqlx::query_as(
        "SELECT ls.id AS attachment_id, ls.layer, ls.step_key, ls.position, \
                CASE ls.layer \
                    WHEN 'department' THEN COALESCE(dept.name, '') \
                    WHEN 'desk' THEN COALESCE(chan.name, '') \
                    ELSE COALESCE(wf.title, '') \
                END AS target_label, \
                CASE ls.layer \
                    WHEN 'department' THEN (public.unit_management_role($1, $2, ls.department_id) IS NOT NULL) \
                    WHEN 'desk' THEN (chan.department_id IS NOT NULL AND public.unit_management_role($1, $2, chan.department_id) IS NOT NULL) \
                    ELSE (public.workflow_definition_management_role($1, $2, ls.workflow_id) IS NOT NULL) \
                END AS visible \
           FROM layer_skills AS ls \
           LEFT JOIN departments AS dept ON dept.company_id = ls.company_id AND dept.id = ls.department_id \
           LEFT JOIN channels AS chan ON chan.company_id = ls.company_id AND chan.id = ls.channel_id \
           LEFT JOIN workflow_definitions AS wf ON wf.company_id = ls.company_id AND wf.id = ls.workflow_id \
          WHERE ls.company_id = $2 AND ls.skill_id = $3 \
          ORDER BY ls.layer ASC, target_label ASC, ls.step_key ASC NULLS FIRST, ls.position ASC",
    )
    .bind(actor)
    .bind(company_id)
    .bind(skill_id)
    .fetch_all(pool)
    .await?;

    let mut layers = Vec::new();
    let mut hidden_count: u64 = 0;
    for row in layer_rows {
        if !row.visible {
            hidden_count += 1;
            continue;
        }
        let Some(layer) = LayerSkillLayer::parse(&row.layer) else {
            return Err(AppError::Internal(format!("Invalid layer '{}'", row.layer)));
        };
        layers.push(SkillLayerUse {
            attachment_id: row.attachment_id,
            layer,
            target_label: row.target_label,
            step_key: row.step_key,
            position: row.position,
        });
    }

    #[derive(sqlx::FromRow)]
    struct AgentRevUseRow {
        agent_id: Uuid,
        agent_name: String,
        agent_revision_id: Uuid,
        is_active: bool,
        skill_revision_id: Uuid,
        skill_revision_number: Option<i32>,
        visible: bool,
    }
    let agent_rows: Vec<AgentRevUseRow> = sqlx::query_as(
        "SELECT ars.agent_id, agent.name AS agent_name, ars.revision_id AS agent_revision_id, \
                (active.revision_id = ars.revision_id) AS is_active, \
                ars.skill_revision_id, rev.number AS skill_revision_number, \
                (public.agent_management_role($1, $2, ars.agent_id) IS NOT NULL) AS visible \
           FROM agent_revision_skills AS ars \
           JOIN agent_skill_assignments AS assign \
             ON assign.company_id = ars.company_id \
            AND assign.agent_id = ars.agent_id \
            AND assign.id = ars.assignment_id \
            AND assign.live_skill_id = $3 \
           JOIN agents AS agent ON agent.company_id = ars.company_id AND agent.id = ars.agent_id \
           JOIN agent_revisions AS arev \
             ON arev.company_id = ars.company_id AND arev.id = ars.revision_id \
           LEFT JOIN agent_active_revisions AS active \
             ON active.company_id = ars.company_id AND active.agent_id = ars.agent_id \
           LEFT JOIN skill_revisions AS rev \
             ON rev.skill_id = ars.skill_id AND rev.id = ars.skill_revision_id \
          WHERE ars.company_id = $2 AND ars.skill_id = $3 \
          ORDER BY is_active DESC, agent.name ASC, arev.created_at DESC, ars.revision_id DESC",
    )
    .bind(actor)
    .bind(company_id)
    .bind(skill_id)
    .fetch_all(pool)
    .await?;

    let mut agent_revisions = Vec::new();
    for row in agent_rows {
        if !row.visible {
            hidden_count += 1;
            continue;
        }
        agent_revisions.push(SkillAgentRevisionUse {
            agent_id: row.agent_id,
            agent_name: row.agent_name,
            agent_revision_id: row.agent_revision_id,
            is_active: row.is_active,
            skill_revision_id: row.skill_revision_id,
            skill_revision_number: row.skill_revision_number,
        });
    }

    Ok(SkillWhereUsed {
        layers,
        agent_revisions,
        hidden_count,
    })
}
