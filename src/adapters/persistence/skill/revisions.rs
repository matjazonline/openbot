//! Immutable skill revision helpers, layer constraint checks, revision listing, and
//! access-scoped "Where used" queries (`plan/.archive/feedback-learning` 04 Batches A, B & D).

use std::collections::{BTreeMap, BTreeSet};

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

#[derive(Clone, PartialEq, Eq, sqlx::FromRow)]
struct StepAttachment {
    workflow_id: Uuid,
    step_key: String,
}

async fn step_attachments_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    skill_id: Uuid,
) -> AppResult<Vec<StepAttachment>> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT workflow_id, step_key FROM layer_skills
          WHERE company_id = $1 AND layer = 'step' AND skill_id = $2
          ORDER BY workflow_id, step_key",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .fetch_all(db)
    .await?)
}

pub(crate) struct SkillStepSources {
    attachments: Vec<StepAttachment>,
    sources: crate::adapters::persistence::workflow::source_metadata::WorkflowSources,
}

impl SkillStepSources {
    pub(crate) async fn prefetch_on(
        db: &mut sqlx::PgConnection,
        company: CompanyId,
        skill_id: Uuid,
    ) -> AppResult<Self> {
        let attachments = step_attachments_on(db, company, skill_id).await?;
        let workflows = Self::workflows(&attachments);
        let sources =
            crate::adapters::persistence::workflow::source_metadata::WorkflowSources::load_on(
                db, company, &workflows,
            )
            .await?;
        Ok(Self {
            attachments,
            sources,
        })
    }

    fn workflows(attachments: &[StepAttachment]) -> Vec<Uuid> {
        attachments
            .iter()
            .map(|target| target.workflow_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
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
    prefetched: Option<&SkillStepSources>,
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

    let attachments = step_attachments_on(tx, company, skill_id).await?;
    if let Some(snapshot) = prefetched
        && (attachments != snapshot.attachments
            || !snapshot
                .sources
                .is_current_on(tx, company, &SkillStepSources::workflows(&attachments))
                .await?)
    {
        return Err(AppError::Conflict(
            "A workflow or step attachment changed while preparing the skill revision.".into(),
        ));
    }
    for StepAttachment {
        workflow_id,
        step_key,
    } in attachments
    {
        let model_only = match prefetched {
            Some(snapshot) => snapshot.sources.is_model_only(workflow_id, &step_key),
            // Blueprint apply already owns its company transaction.
            None => {
                step_is_model_only_in_any_source_on(tx, company, workflow_id, &step_key).await?
            }
        };
        if !model_only {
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
    steps: &BTreeMap<String, crate::application::workflow::authoring::ModelStepDescriptor>,
) -> AppResult<()> {
    use crate::entities::skill::model_only_step_skill_limit;
    let model_only: Vec<_> = steps
        .iter()
        .filter(|(_, step)| step.step_type != ModelStep::AgentRun)
        .map(|(key, _)| key.clone())
        .collect();
    for (step, skills) in step_skill_bytes_on(tx, company, workflow_id, &model_only).await? {
        let total = skills.values().sum();
        if let Some(message) = model_only_step_skill_limit(&step, total) {
            return Err(AppError::BadRequest(format!(
                "{TOO_LARGE_FOR_STEP_CODE}: {message}"
            )));
        }
    }
    Ok(())
}

pub(in crate::adapters::persistence) async fn step_skill_bytes_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    workflow: Uuid,
    steps: &[String],
) -> AppResult<BTreeMap<String, BTreeMap<Uuid, usize>>> {
    #[derive(sqlx::FromRow)]
    struct Attachment {
        step_key: String,
        skill_id: Uuid,
        instruction_bytes: i32,
    }

    if steps.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<Attachment> = sqlx::query_as(
        "SELECT attachment.step_key, skill.id AS skill_id, octet_length(revision.instructions) AS instruction_bytes
         FROM layer_skills AS attachment
         JOIN skills AS skill ON skill.company_id = attachment.company_id AND skill.id = attachment.skill_id
         JOIN skill_revisions AS revision ON revision.skill_id = skill.id AND revision.id = skill.current_revision_id
         WHERE attachment.company_id = $1 AND attachment.layer = 'step'
           AND attachment.workflow_id = $2 AND attachment.step_key = ANY($3)",
    )
    .bind(company.as_uuid())
    .bind(workflow)
    .bind(steps)
    .fetch_all(db)
    .await?;
    let mut by_step = BTreeMap::<_, BTreeMap<_, _>>::new();
    for row in rows {
        by_step
            .entry(row.step_key)
            .or_default()
            .insert(row.skill_id, row.instruction_bytes as usize);
    }
    Ok(by_step)
}

#[derive(sqlx::FromRow)]
struct SkillRevisionRow {
    id: Uuid,
    company_id: Option<Uuid>,
    skill_id: Uuid,
    number: i32,
    slug: String,
    access_level: i16,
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
            slug: crate::entities::value_objects::SkillSlug::parse(&row.slug).map_err(|error| {
                AppError::Internal(format!("Invalid skill revision {id} slug: {error}"))
            })?,
            access_level: crate::entities::access_level::AccessLevel::try_from(row.access_level)
                .map_err(|error| {
                    AppError::Internal(format!("Invalid skill revision {id} access level: {error}"))
                })?,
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

pub(crate) async fn get_revision_on(
    pool: &PgPool,
    actor: Uuid,
    company_id: Uuid,
    skill_id: Uuid,
    revision_id: Uuid,
) -> AppResult<Option<SkillRevision>> {
    let row: Option<SkillRevisionRow> = sqlx::query_as(
        "SELECT rev.id, rev.company_id, rev.skill_id, rev.number, rev.slug::text AS slug, \
                rev.access_level::smallint AS access_level, rev.name, rev.description, \
                rev.instructions, rev.files, rev.required_tools, rev.created_by, rev.decision_id, \
                rev.restored_from_id, origin_rev.number AS restored_from_number, rev.created_at \
           FROM skill_revisions AS rev \
           JOIN skills AS skill ON skill.company_id = rev.company_id AND skill.id = rev.skill_id \
           LEFT JOIN skill_revisions AS origin_rev \
             ON origin_rev.skill_id = rev.skill_id AND origin_rev.id = rev.restored_from_id \
          WHERE rev.company_id = $1 AND rev.skill_id = $2 AND rev.id = $3 \
            AND public.unit_management_role($4, $1, skill.unit_id) IS NOT NULL \
            AND rev.access_level <= public.skill_reader_level($4, $1)",
    )
    .bind(company_id)
    .bind(skill_id)
    .bind(revision_id)
    .bind(actor)
    .fetch_optional(pool)
    .await?;
    row.map(TryInto::try_into).transpose()
}

pub(crate) async fn list_revisions_on(
    pool: &PgPool,
    actor: Uuid,
    company_id: Uuid,
    skill_id: Uuid,
    before: Option<i32>,
) -> AppResult<crate::entities::skill::SkillRevisionPage> {
    use crate::entities::{
        access_level::AccessLevel,
        skill::{SkillRevisionPage, SkillRevisionSource, SkillRevisionSummary},
    };
    const PAGE_SIZE: usize = 32;
    #[derive(sqlx::FromRow)]
    struct RevisionSummaryRow {
        id: Uuid,
        number: i32,
        access_level: i16,
        readable: bool,
        created_by: Option<serde_json::Value>,
        decision_id: Option<Uuid>,
        restored_from_id: Option<Uuid>,
        restored_from_number: Option<i32>,
        created_at: DateTime<Utc>,
    }
    let mut rows: Vec<RevisionSummaryRow> = sqlx::query_as(
        "WITH viewer AS (SELECT public.skill_reader_level($3, $1) AS clearance)
         SELECT rev.id, rev.number, rev.access_level::smallint AS access_level,
                rev.access_level <= viewer.clearance AS readable,
                CASE WHEN rev.access_level <= viewer.clearance THEN rev.created_by END AS created_by,
                rev.decision_id, rev.restored_from_id, origin.number AS restored_from_number,
                rev.created_at
           FROM skill_revisions AS rev
           JOIN skills AS skill ON skill.company_id = rev.company_id AND skill.id = rev.skill_id
           CROSS JOIN viewer
           LEFT JOIN skill_revisions AS origin ON origin.skill_id = rev.skill_id AND origin.id = rev.restored_from_id
          WHERE rev.company_id = $1 AND rev.skill_id = $2 AND viewer.clearance >= 0
            AND public.unit_management_role($3, $1, skill.unit_id) IS NOT NULL
            AND ($4::int IS NULL OR rev.number < $4)
          ORDER BY rev.number DESC LIMIT $5",
    )
    .bind(company_id)
    .bind(skill_id)
    .bind(actor)
    .bind(before)
    .bind((PAGE_SIZE + 1) as i64)
    .fetch_all(pool)
    .await?;
    let has_more = rows.len() > PAGE_SIZE;
    rows.truncate(PAGE_SIZE);
    let next_before = rows.last().filter(|_| has_more).map(|row| row.number);
    let entries = rows
        .into_iter()
        .map(|row| {
            let access_level = AccessLevel::try_from(row.access_level)
                .map_err(|error| AppError::Internal(error.into()))?;
            let source = row
                .readable
                .then_some(match (row.restored_from_id, row.decision_id) {
                    (Some(_), _) => SkillRevisionSource::Restore,
                    (_, Some(_)) => SkillRevisionSource::ReviewedFold,
                    _ => SkillRevisionSource::Manual,
                });
            Ok(SkillRevisionSummary {
                id: row.id,
                number: row.number,
                access_level,
                readable: row.readable,
                created_by: row
                    .created_by
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|error| {
                        AppError::Internal(format!("Invalid skill revision provenance: {error}"))
                    })?,
                source,
                restored_from_id: row.restored_from_id.filter(|_| row.readable),
                restored_from_number: row.restored_from_number.filter(|_| row.readable),
                created_at: row.created_at,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(SkillRevisionPage {
        entries,
        next_before,
    })
}

pub(crate) async fn layer_uses_on(
    db: &mut sqlx::PgConnection,
    actor: Uuid,
    company_id: Uuid,
    skill_id: Uuid,
) -> AppResult<(Vec<SkillLayerUse>, u64)> {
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
    .fetch_all(db)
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

    Ok((layers, hidden_count))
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
    let mut db = pool.acquire().await?;
    let (layers, mut hidden_count) = layer_uses_on(&mut db, actor, company_id, skill_id).await?;
    let hidden_layer_count = hidden_count;

    #[derive(sqlx::FromRow)]
    struct AgentRevUseRow {
        total: i64,
        agent_id: Option<Uuid>,
        agent_name: Option<String>,
        agent_revision_id: Option<Uuid>,
        skill_revision_id: Option<Uuid>,
        skill_revision_number: Option<i32>,
    }
    let agent_rows: Vec<AgentRevUseRow> = sqlx::query_as(
        "WITH linked AS NOT MATERIALIZED (
            SELECT ars.*
              FROM agent_revision_skills AS ars
              JOIN agent_skill_assignments AS assign
                ON assign.company_id = ars.company_id
               AND assign.agent_id = ars.agent_id
               AND assign.id = ars.assignment_id
               AND assign.live_skill_id = $3
             WHERE ars.company_id = $2 AND ars.skill_id = $3
        )
        SELECT history.total, live.*
          FROM (SELECT count(*) AS total FROM linked) AS history
          LEFT JOIN LATERAL (
              SELECT linked.agent_id, agent.name AS agent_name,
                     linked.revision_id AS agent_revision_id,
                     linked.skill_revision_id, revision.number AS skill_revision_number
                FROM linked
                JOIN agent_active_revisions AS active ON active.company_id = linked.company_id
                   AND active.agent_id = linked.agent_id AND active.revision_id = linked.revision_id
                JOIN agents AS agent ON agent.company_id = linked.company_id AND agent.id = linked.agent_id
                JOIN skill_revisions AS revision ON revision.skill_id = linked.skill_id
                   AND revision.id = linked.skill_revision_id
               WHERE public.agent_management_role($1, $2, linked.agent_id) IS NOT NULL
                 AND revision.access_level <= public.skill_reader_level($1, $2)
               ORDER BY agent.name, linked.agent_id, linked.revision_id
               LIMIT 32
          ) AS live ON true
          ORDER BY live.agent_name, live.agent_id, live.agent_revision_id",
    )
    .bind(actor)
    .bind(company_id)
    .bind(skill_id)
    .fetch_all(&mut *db)
    .await?;

    let total_agent_uses = agent_rows.first().map_or(0, |row| row.total as u64);
    let agent_revisions: Vec<_> = agent_rows
        .into_iter()
        .filter_map(|row| {
            Some(SkillAgentRevisionUse {
                agent_id: row.agent_id?,
                agent_name: row.agent_name?,
                agent_revision_id: row.agent_revision_id?,
                is_active: true,
                skill_revision_id: row.skill_revision_id?,
                skill_revision_number: row.skill_revision_number,
            })
        })
        .collect();
    hidden_count += total_agent_uses.saturating_sub(agent_revisions.len() as u64);

    Ok(SkillWhereUsed {
        layers,
        agent_revisions,
        hidden_layer_count,
        hidden_count,
    })
}
