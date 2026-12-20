//! Transactional persistence and access-scoped read queries for `public.run_practices`
//! (`plan/.archive/feedback-learning/05` Batch A).
use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::adapters::persistence::PostgresPersistence;
use crate::adapters::persistence::workflow::{association, authority, management};
use crate::app_error::{AppError, AppResult};
use crate::application::ports::administration::ManagementTarget;
use crate::application::workflow::{
    WorkflowActor,
    agent::{PracticeScope, PreparedPractices, PreparedSkills, SkillLayer, SkillRenderMode},
    registry::ModelStep,
    run_views::{StepPracticeView, StepSkillView, StepSkillsView, StepWithheldSkillView},
};
use crate::domain::workflow::{CompanyId, ExecutionId, RunId, WorkflowId};
use crate::entities::{
    access_level::AccessLevel,
    department::DepartmentId,
    learning::{
        LearningId, LearningKind, LearningOriginKind, PracticeRecentUse, RecentPracticeRun,
    },
    skill::INLINE_SKILL_BYTES,
};

/// Canonical key tuple representing one row in `public.run_practices` for exact set comparison.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct RunPracticeKey {
    learning_id: Option<Uuid>,
    skill_revision_id: Option<Uuid>,
    layer: String,
}

fn expected_keys(
    practices: &PreparedPractices,
    skills: &PreparedSkills,
) -> BTreeSet<RunPracticeKey> {
    let mut keys = BTreeSet::new();
    for group in &practices.groups {
        let layer = match group.scope {
            PracticeScope::Company | PracticeScope::Department { .. } => "department",
            PracticeScope::Desk { .. } => "desk",
            PracticeScope::Step { .. } => "step",
        };
        for entry in &group.entries {
            keys.insert(RunPracticeKey {
                learning_id: Some(entry.id),
                skill_revision_id: None,
                layer: layer.to_owned(),
            });
        }
    }
    for item in &skills.items {
        let layer = match item.layer {
            SkillLayer::Department => "department",
            SkillLayer::Desk => "desk",
            SkillLayer::Step => "step",
            SkillLayer::Agent => "agent",
        };
        keys.insert(RunPracticeKey {
            learning_id: None,
            skill_revision_id: Some(item.revision_id),
            layer: layer.to_owned(),
        });
    }
    keys
}

/// Writes `public.run_practices` rows inside the preparation transaction from the exact frozen
/// `PreparedPractices` and `PreparedSkills` (`05` Batch A #1).
pub(crate) async fn record_run_practices_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
    practices: &PreparedPractices,
    skills: &PreparedSkills,
) -> AppResult<()> {
    let keys = expected_keys(practices, skills);
    if keys.is_empty() {
        return Ok(());
    }
    let mut learning_ids = Vec::with_capacity(keys.len());
    let mut revision_ids = Vec::with_capacity(keys.len());
    let mut layers = Vec::with_capacity(keys.len());
    for key in keys {
        learning_ids.push(key.learning_id);
        revision_ids.push(key.skill_revision_id);
        layers.push(key.layer);
    }
    sqlx::query(
        "INSERT INTO run_practices \
         (company_id, run_id, execution_id, learning_id, skill_revision_id, layer) \
         SELECT $1, $2, $3, practice.learning_id, practice.skill_revision_id, practice.layer \
           FROM unnest($4::uuid[], $5::uuid[], $6::text[]) \
                AS practice(learning_id, skill_revision_id, layer) \
         ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .bind(learning_ids)
    .bind(revision_ids)
    .bind(layers)
    .execute(db)
    .await?;
    Ok(())
}

/// Replaces any prior unexecuted `run_practices` rows for a `ModelOnly` execution (before the
/// first harness checkpoint exists) and inserts the current prepared set.
pub(crate) async fn replace_model_only_run_practices_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
    practices: &PreparedPractices,
    skills: &PreparedSkills,
) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM run_practices \
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .execute(&mut *db)
    .await?;
    record_run_practices_on(db, company, run, execution, practices, skills).await
}

/// Unconditional exact set equality check for `ModelOnly` `proof_on` (`FBL-P05-G1-F2`, `N5`):
/// returns `true` iff persisted `run_practices` rows match `practices` + `skills` exactly.
pub(crate) async fn run_practices_match_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
    practices: &PreparedPractices,
    skills: &PreparedSkills,
) -> AppResult<bool> {
    #[derive(sqlx::FromRow)]
    struct Row {
        learning_id: Option<Uuid>,
        skill_revision_id: Option<Uuid>,
        layer: String,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT learning_id, skill_revision_id, layer \
           FROM run_practices \
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .fetch_all(&mut *db)
    .await?;
    let actual: BTreeSet<RunPracticeKey> = rows
        .into_iter()
        .map(|r| RunPracticeKey {
            learning_id: r.learning_id,
            skill_revision_id: r.skill_revision_id,
            layer: r.layer,
        })
        .collect();
    Ok(actual == expected_keys(practices, skills))
}

/// Reads step practices followed by an execution directly from `run_practices JOIN learnings`
/// (`05` Batch A #1) instead of parsing prepared JSONB documents.
pub(crate) async fn load_step_practices_from_run_practices(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    execution: Uuid,
) -> AppResult<Vec<StepPracticeView>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        learning_id: Uuid,
        layer: String,
        scope: String,
        department_name: Option<String>,
        department_is_root: Option<bool>,
        step_key: Option<String>,
        kind: String,
        text: String,
        label: Option<String>,
        access_level: i16,
        origin: String,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT rp.learning_id, rp.layer, l.scope, \
                d.name AS department_name, d.is_root AS department_is_root, \
                l.step_key, l.kind, l.text, l.label, \
                l.access_level::smallint AS access_level, l.origin \
           FROM run_practices AS rp \
           JOIN learnings AS l \
             ON l.company_id = rp.company_id AND l.id = rp.learning_id \
           LEFT JOIN departments AS d \
             ON d.company_id = l.company_id AND d.id = l.department_id \
          WHERE rp.company_id = $1 AND rp.run_id = $2 AND rp.execution_id = $3 \
            AND rp.learning_id IS NOT NULL \
          ORDER BY CASE rp.layer \
                     WHEN 'department' THEN 0 \
                     WHEN 'desk' THEN 1 \
                     WHEN 'step' THEN 2 \
                     ELSE 3 \
                   END ASC, \
                   (l.kind <> 'rule') ASC, \
                   l.created_at ASC, l.id ASC",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution)
    .fetch_all(persistence.pool())
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let kind = LearningKind::parse(&row.kind)
            .ok_or_else(|| AppError::Internal(format!("Invalid learning kind '{}'", row.kind)))?;
        let origin = LearningOriginKind::parse(&row.origin).ok_or_else(|| {
            AppError::Internal(format!("Invalid learning origin '{}'", row.origin))
        })?;
        let access_level = AccessLevel::try_from(row.access_level)
            .map_err(|err| AppError::Internal(err.into()))?;
        let scope_label = match row.scope.as_str() {
            "department" => {
                if row.department_is_root == Some(true) {
                    "Company".to_owned()
                } else {
                    format!(
                        "Department: {}",
                        row.department_name.as_deref().unwrap_or("Department")
                    )
                }
            }
            "desk" => "Desk".to_owned(),
            "step" => format!("Step: {}", row.step_key.as_deref().unwrap_or("")),
            _ => row.layer,
        };
        out.push(StepPracticeView {
            id: row.learning_id,
            scope_label,
            origin,
            kind,
            access_level,
            text: Some(row.text),
            label: row.label,
            restricted: false,
        });
    }
    Ok(out)
}

/// Reads step skill revisions followed by an execution directly from `run_practices`
/// (`05` Batch A #1), deriving `StepSkillsView.mode` from `model_step` (`FBL-P05-G1-N1`) and
/// loading any withheld skills (`skill.unit_unavailable`) if present on the frozen document.
pub(crate) async fn load_step_skills_from_run_practices(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    execution: Uuid,
    model_step: Option<ModelStep>,
) -> AppResult<StepSkillsView> {
    #[derive(sqlx::FromRow)]
    struct Row {
        skill_id: Uuid,
        revision_id: Uuid,
        revision_number: i32,
        slug: String,
        name: String,
        layer: String,
        instructions_len: i32,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT sr.skill_id, rp.skill_revision_id AS revision_id, sr.number AS revision_number, \
                sr.slug::text AS slug, sr.name, rp.layer, \
                octet_length(sr.instructions)::integer AS instructions_len \
           FROM run_practices AS rp \
           JOIN skill_revisions AS sr \
             ON sr.company_id = rp.company_id AND sr.id = rp.skill_revision_id \
          WHERE rp.company_id = $1 AND rp.run_id = $2 AND rp.execution_id = $3 \
            AND rp.skill_revision_id IS NOT NULL \
          ORDER BY CASE rp.layer \
                     WHEN 'department' THEN 0 \
                     WHEN 'desk' THEN 1 \
                     WHEN 'step' THEN 2 \
                     WHEN 'agent' THEN 3 \
                     ELSE 4 \
                   END ASC, \
                   sr.slug ASC, sr.id ASC",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution)
    .fetch_all(persistence.pool())
    .await?;

    let mut total_bytes: usize = 0;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let layer = match row.layer.as_str() {
            "department" => SkillLayer::Department,
            "desk" => SkillLayer::Desk,
            "step" => SkillLayer::Step,
            "agent" => SkillLayer::Agent,
            other => {
                return Err(AppError::Internal(format!(
                    "Invalid run_practices layer '{other}'"
                )));
            }
        };
        total_bytes =
            total_bytes.saturating_add(usize::try_from(row.instructions_len).unwrap_or(0));
        items.push(StepSkillView {
            skill_id: row.skill_id,
            revision_id: row.revision_id,
            revision_number: row.revision_number,
            slug: row.slug,
            name: row.name,
            layer,
        });
    }

    // Withheld skills were not followed and are not in `run_practices`; read only `withheld` from
    // frozen metadata when present.
    let withheld_json: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT COALESCE( \
             (SELECT workflow_prepared->'skills'->'withheld' FROM task_harness_runs \
               WHERE company_id = $1 AND workflow_run_id = $2 AND workflow_execution_id = $3 \
               ORDER BY created_at DESC LIMIT 1), \
             (SELECT frozen_preparation->'skills'->'withheld' FROM agent_history_exchanges \
               WHERE company_id = $1 AND run_id = $2 AND execution_id = $3 \
                 AND frozen_preparation IS NOT NULL) \
         )",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution)
    .fetch_optional(persistence.pool())
    .await?
    .flatten();

    let withheld: Vec<StepWithheldSkillView> = match withheld_json {
        Some(value) if value.is_array() => {
            let parsed: Vec<crate::application::workflow::agent::WithheldSkill> =
                serde_json::from_value(value).unwrap_or_default();
            parsed
                .into_iter()
                .map(|w| StepWithheldSkillView {
                    skill_id: w.skill_id,
                    revision_id: w.revision_id,
                    revision_number: w.revision_number,
                    slug: w.slug,
                    name: w.name,
                    layer: w.layer,
                    reason: w.reason,
                })
                .collect()
        }
        _ => Vec::new(),
    };

    let mode = match model_step {
        Some(ModelStep::Classify | ModelStep::Decide) => SkillRenderMode::Inline,
        _ if total_bytes > INLINE_SKILL_BYTES => SkillRenderMode::OnDemand,
        _ => SkillRenderMode::Inline,
    };

    Ok(StepSkillsView {
        mode,
        items,
        withheld,
    })
}

/// Checks whether `viewer` may see a run according to BOTH clearance (`run.content_level`) AND
/// exact association visibility (`FBL-P05-G1-F4`, `FBL-P05-G1-N6`).
/// Most candidate runs one recent-use read examines, newest first; older runs are not counted and
/// the result is marked `truncated` (`05` Batch A #2 bound, `FBL-P05-B1-F6`).
pub(crate) const MAX_RECENT_USE_CANDIDATE_RUNS: i64 = 200;

fn within_clearance(
    viewer_level: crate::entities::access_level::LevelActor,
    run: &CandidateRunRow,
) -> bool {
    let run_level = AccessLevel::try_from(run.content_level).unwrap_or(AccessLevel::MAX);
    viewer_level.membership.is_owner() || viewer_level.access_level >= run_level
}

/// Whether the viewer may read the run's association (desk, direct principal or thread).
async fn association_visible_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    viewer_level: crate::entities::access_level::LevelActor,
    key: AssociationKey,
) -> AppResult<bool> {
    let assoc = association::association_from_columns(association::AssociationColumns {
        channel_id: key.channel_id,
        principal_id: key.principal_id,
        thread_id: key.thread_id,
    })?;
    if assoc.target().is_none() {
        return Ok(
            viewer_level.membership.is_owner() || viewer_level.membership.administers_company()
        );
    }
    // Only a denial hides the run; any other failure propagates rather than becoming a decision
    // (`src/AGENTS.md`: don't collapse errors into defaults on authorization paths).
    match association::authorize_association_read(tx, company, viewer, assoc).await {
        Ok(()) => Ok(true),
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

/// The columns that decide a run's association visibility; runs sharing them share the decision.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct AssociationKey {
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct CandidateRunRow {
    run_id: Uuid,
    workflow_title: String,
    state: String,
    created_at: DateTime<Utc>,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    content_level: i16,
}

async fn filter_recent_runs_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    viewer_level: crate::entities::access_level::LevelActor,
    mut rows: Vec<CandidateRunRow>,
    limit: usize,
) -> AppResult<PracticeRecentUse> {
    let cap = usize::try_from(MAX_RECENT_USE_CANDIDATE_RUNS).unwrap_or(usize::MAX);
    let truncated = rows.len() > cap;
    rows.truncate(cap);
    let can_open_runs =
        viewer_level.membership.is_owner() || viewer_level.membership.administers_company();
    let mut decisions: BTreeMap<AssociationKey, bool> = BTreeMap::new();
    let mut run_count: i64 = 0;
    let mut hidden_count: i64 = 0;
    let mut runs = Vec::new();
    for row in rows {
        let key = AssociationKey {
            channel_id: row.channel_id,
            principal_id: row.principal_id,
            thread_id: row.thread_id,
        };
        let visible = within_clearance(viewer_level, &row)
            && match decisions.get(&key) {
                Some(&decided) => decided,
                None => {
                    let decided =
                        association_visible_on(tx, company, viewer, viewer_level, key).await?;
                    decisions.insert(key, decided);
                    decided
                }
            };
        if visible {
            run_count += 1;
            if runs.len() < limit {
                runs.push(RecentPracticeRun {
                    run_id: row.run_id,
                    workflow_title: row.workflow_title,
                    state: row.state,
                    created_at: row.created_at,
                });
            }
        } else {
            hidden_count += 1;
        }
    }
    Ok(PracticeRecentUse {
        run_count,
        hidden_count,
        can_open_runs,
        runs,
        truncated,
    })
}

/// Access-scoped recent use for one learning (`05` Batch A #2, `FBL-P05-G1-F4`, `N6`).
pub(crate) async fn learning_recent_use(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company: CompanyId,
    learning_id: LearningId,
    limit: i64,
) -> AppResult<PracticeRecentUse> {
    let viewer = WorkflowActor::authenticated(actor_id)
        .map_err(|_| AppError::NotFound("Learning not found.".into()))?;
    let mut tx = persistence.pool().begin().await?;
    let viewer_level = authority::authorize_person_read_on(&mut tx, company, viewer).await?;

    #[derive(sqlx::FromRow)]
    struct LearningMeta {
        scope: String,
        department_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        access_level: i16,
    }
    let Some(meta) = sqlx::query_as::<_, LearningMeta>(
        "SELECT scope, department_id, channel_id, workflow_id, \
                access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(learning_id.as_uuid())
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Err(AppError::NotFound("Learning not found.".into()));
    };

    // Verify viewer can manage/read the learning's owning scope.
    let target = match meta.scope.as_str() {
        "department" => {
            ManagementTarget::Unit(DepartmentId::new(meta.department_id.ok_or_else(|| {
                AppError::Internal("Department learning missing department_id".into())
            })?))
        }
        "desk" => {
            let chan = meta
                .channel_id
                .ok_or_else(|| AppError::Internal("Desk learning missing channel_id".into()))?;
            let dept: Uuid = sqlx::query_scalar(
                "SELECT department_id FROM channels WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(chan)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| AppError::NotFound("Learning not found.".into()))?;
            ManagementTarget::Unit(DepartmentId::new(dept))
        }
        "step" => ManagementTarget::Definition(WorkflowId::new(
            meta.workflow_id
                .ok_or_else(|| AppError::Internal("Step learning missing workflow_id".into()))?,
        )),
        _ => return Err(AppError::NotFound("Learning not found.".into())),
    };
    management::authorize_target_read_on(&mut tx, company, viewer, target).await?;

    let l_level = AccessLevel::try_from(meta.access_level).unwrap_or(AccessLevel::MAX);
    if !viewer_level.membership.is_owner() && viewer_level.access_level < l_level {
        return Err(AppError::NotFound("Learning not found.".into()));
    }

    // Newest distinct runs first, one more than the cap so truncation is visible.
    let rows: Vec<CandidateRunRow> = sqlx::query_as(
        "SELECT r.id AS run_id, \
                COALESCE(wd.title, 'Workflow') AS workflow_title, \
                r.state, \
                r.created_at, \
                r.channel_id, \
                r.principal_id, \
                r.thread_id, \
                r.content_level::smallint AS content_level \
           FROM workflow_runs AS r \
           LEFT JOIN workflow_definitions AS wd \
             ON wd.company_id = r.company_id AND wd.id = r.workflow_id \
          WHERE r.company_id = $1 \
            AND r.id IN (SELECT used.run_id FROM run_practices AS used \
                          WHERE used.company_id = $1 AND used.learning_id = $2) \
          ORDER BY r.created_at DESC, r.id DESC \
          LIMIT $3",
    )
    .bind(company.as_uuid())
    .bind(learning_id.as_uuid())
    .bind(MAX_RECENT_USE_CANDIDATE_RUNS + 1)
    .fetch_all(&mut *tx)
    .await?;

    let usage = filter_recent_runs_on(
        &mut tx,
        company,
        viewer,
        viewer_level,
        rows,
        usize::try_from(limit.max(1)).unwrap_or(10),
    )
    .await?;
    tx.rollback().await?;
    Ok(usage)
}

/// Access-scoped recent use for one or more revisions of a company skill (`05` Batch A #2).
pub(crate) async fn skill_revision_recent_use(
    persistence: &PostgresPersistence,
    actor_id: Uuid,
    company: CompanyId,
    skill_id: Uuid,
    revision_ids: &[Uuid],
) -> AppResult<BTreeMap<Uuid, PracticeRecentUse>> {
    if revision_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let viewer = WorkflowActor::authenticated(actor_id)
        .map_err(|_| AppError::NotFound("Skill not found.".into()))?;
    let mut tx = persistence.pool().begin().await?;
    let viewer_level = authority::authorize_person_read_on(&mut tx, company, viewer).await?;

    // The viewer must be able to view the skill: manage its unit, the rule every other skill read
    // applies (`SkillUseCases::managed_skill`). Enforced here so the UI and JSON callers share it.
    let unit: Option<Uuid> =
        sqlx::query_scalar("SELECT unit_id FROM skills WHERE company_id = $1 AND id = $2")
            .bind(company.as_uuid())
            .bind(skill_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    let Some(unit) = unit else {
        return Err(AppError::NotFound("Skill not found.".into()));
    };
    match management::authorize_target_read_on(
        &mut tx,
        company,
        viewer,
        ManagementTarget::Unit(DepartmentId::new(unit)),
    )
    .await
    {
        Ok(_) => {}
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
            return Err(AppError::NotFound("Skill not found.".into()));
        }
        Err(error) => return Err(error),
    }

    #[derive(sqlx::FromRow)]
    struct RevRunRow {
        revision_id: Uuid,
        run_id: Uuid,
        workflow_title: String,
        state: String,
        created_at: DateTime<Utc>,
        channel_id: Option<Uuid>,
        principal_id: Option<Uuid>,
        thread_id: Option<Uuid>,
        content_level: i16,
    }
    // Per revision: its newest distinct runs, one more than the cap so truncation is visible.
    let rows: Vec<RevRunRow> = sqlx::query_as(
        "SELECT ranked.revision_id, ranked.run_id, ranked.workflow_title, ranked.state, \
                ranked.created_at, ranked.channel_id, ranked.principal_id, ranked.thread_id, \
                ranked.content_level \
           FROM ( \
             SELECT revision.id AS revision_id, \
                    r.id AS run_id, \
                    COALESCE(wd.title, 'Workflow') AS workflow_title, \
                    r.state, \
                    r.created_at, \
                    r.channel_id, \
                    r.principal_id, \
                    r.thread_id, \
                    r.content_level::smallint AS content_level, \
                    row_number() OVER ( \
                        PARTITION BY revision.id ORDER BY r.created_at DESC, r.id DESC \
                    ) AS position \
               FROM skill_revisions AS revision \
               JOIN workflow_runs AS r \
                 ON r.company_id = revision.company_id \
                AND r.id IN (SELECT used.run_id FROM run_practices AS used \
                              WHERE used.company_id = revision.company_id \
                                AND used.skill_revision_id = revision.id) \
               LEFT JOIN workflow_definitions AS wd \
                 ON wd.company_id = r.company_id AND wd.id = r.workflow_id \
              WHERE revision.company_id = $1 \
                AND revision.skill_id = $2 \
                AND revision.id = ANY($3) \
           ) AS ranked \
          WHERE ranked.position <= $4 \
          ORDER BY ranked.revision_id, ranked.created_at DESC, ranked.run_id DESC",
    )
    .bind(company.as_uuid())
    .bind(skill_id)
    .bind(revision_ids)
    .bind(MAX_RECENT_USE_CANDIDATE_RUNS + 1)
    .fetch_all(&mut *tx)
    .await?;

    let mut grouped: BTreeMap<Uuid, Vec<CandidateRunRow>> = BTreeMap::new();
    for &rev_id in revision_ids {
        grouped.insert(rev_id, Vec::new());
    }
    for row in rows {
        grouped
            .entry(row.revision_id)
            .or_default()
            .push(CandidateRunRow {
                run_id: row.run_id,
                workflow_title: row.workflow_title,
                state: row.state,
                created_at: row.created_at,
                channel_id: row.channel_id,
                principal_id: row.principal_id,
                thread_id: row.thread_id,
                content_level: row.content_level,
            });
    }

    let mut out = BTreeMap::new();
    for (rev_id, cand) in grouped {
        let usage = filter_recent_runs_on(&mut tx, company, viewer, viewer_level, cand, 5).await?;
        out.insert(rev_id, usage);
    }
    tx.rollback().await?;
    Ok(out)
}
