//! Transactional mutations for learnings and learning modes.
//!
//! Unconditional lock order (`FBL-P01-B1-G1` D2 / F3):
//! 1. `workflow::management::begin` (`users FOR SHARE` -> `companies FOR NO KEY UPDATE`)
//! 2. `management::authorize_target_on` (person lock + `management_role_on`)
//! 3. Scope owner row lock(s) `FOR UPDATE` (for department scope: ancestors + target + descendants
//!    in `ORDER BY id FOR UPDATE`) + active-owner check (`archived_at IS NULL` / `NOT archived`)
//! 4. Clearance / cap / chain-cap / revision check + write.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::rows::{self, LEARNING_COLUMNS, LearningDb};
use crate::{
    adapters::persistence::{
        PostgresPersistence,
        workflow::{management, source_metadata::WorkflowSources},
    },
    app_error::{AppError, AppResult},
    application::{
        learning::{
            AddLearning, CAP_REACHED_CODE, CHAIN_CAP_REACHED_CODE, SetDepartmentMode, SetDeskMode,
            SupersedeLearning, limits,
        },
        ports::administration::ManagementTarget,
        workflow::WorkflowActor,
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::{AccessLevel, LevelActor},
        department::{DepartmentId, MAX_DEPARTMENT_DEPTH},
        learning::{
            DepartmentLearningSettings, DeskLearningSettings, Learning, LearningId, LearningKind,
            LearningMode, LearningRetireReason, LearningScope, LearningView,
        },
    },
};

fn not_found() -> AppError {
    AppError::NotFound("Learning scope not found".into())
}

pub(super) fn require_clearance(
    actor: LevelActor,
    level: AccessLevel,
    action: &str,
) -> AppResult<()> {
    if actor.membership.is_owner() || actor.access_level >= level {
        return Ok(());
    }
    Err(AppError::Forbidden(format!(
        "Your access level ({}) is below level {} required to {action} this learning.",
        actor.access_level.as_i16(),
        level.as_i16(),
    )))
}

fn archived_refusal(kind: &str) -> AppError {
    AppError::BadRequest(format!("Archived {kind} cannot be changed."))
}

/// Locks the target department, all its ancestors up to root, and all its descendants in
/// deterministic `ORDER BY id FOR UPDATE` order. Returns whether the target department is active
/// (non-archived).
async fn lock_department_chain_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<bool> {
    #[derive(sqlx::FromRow)]
    struct LockedRow {
        id: Uuid,
        archived: bool,
    }
    let locked: Vec<LockedRow> = sqlx::query_as(
        "WITH RECURSIVE \
           ancestors(id, parent_id, depth) AS ( \
               SELECT department.id, department.parent_id, 1 \
                 FROM departments AS department \
                WHERE department.company_id = $1 AND department.id = $2 \
               UNION ALL \
               SELECT parent.id, parent.parent_id, ancestors.depth + 1 \
                 FROM departments AS parent \
                 JOIN ancestors ON parent.company_id = $1 AND parent.id = ancestors.parent_id \
                WHERE ancestors.depth < $3 \
           ), \
           descendants(id, depth) AS ( \
               SELECT department.id, 1 \
                 FROM departments AS department \
                WHERE department.company_id = $1 AND department.id = $2 \
               UNION ALL \
               SELECT child.id, descendants.depth + 1 \
                 FROM departments AS child \
                 JOIN descendants ON child.company_id = $1 AND child.parent_id = descendants.id \
                WHERE descendants.depth < $3 \
           ), \
           affected(id) AS ( \
               SELECT id FROM ancestors \
               UNION \
               SELECT id FROM descendants \
           ) \
         SELECT department.id, (department.archived_at IS NOT NULL) AS archived \
           FROM departments AS department \
           JOIN affected ON affected.id = department.id \
          WHERE department.company_id = $1 \
          ORDER BY department.id ASC \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(MAX_DEPARTMENT_DEPTH as i32)
    .fetch_all(&mut **tx)
    .await?;
    let target = locked
        .into_iter()
        .find(|row| row.id == department.as_uuid())
        .ok_or_else(not_found)?;
    Ok(!target.archived)
}

#[derive(sqlx::FromRow)]
struct DeepestPath {
    id: Uuid,
    name: String,
    slug: String,
    total_rules: i64,
}

async fn ancestor_rule_count_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    start_parent: Option<Uuid>,
) -> AppResult<i64> {
    let Some(parent_id) = start_parent else {
        return Ok(0);
    };
    let count: i64 = sqlx::query_scalar(
        "WITH RECURSIVE ancestors(id, parent_id, depth) AS ( \
             SELECT department.id, department.parent_id, 1 \
               FROM departments AS department \
              WHERE department.company_id = $1 AND department.id = $2 \
             UNION ALL \
             SELECT parent.id, parent.parent_id, ancestors.depth + 1 \
               FROM departments AS parent \
               JOIN ancestors ON parent.company_id = $1 AND parent.id = ancestors.parent_id \
              WHERE ancestors.depth < $3 \
         ) \
         SELECT COUNT(learning.id)::bigint \
           FROM ancestors \
           LEFT JOIN learnings AS learning \
             ON learning.company_id = $1 \
            AND learning.scope = 'department' \
            AND learning.department_id = ancestors.id \
            AND learning.state = 'active'",
    )
    .bind(company.as_uuid())
    .bind(parent_id)
    .bind(MAX_DEPARTMENT_DEPTH as i32)
    .fetch_one(&mut **tx)
    .await?;
    Ok(count)
}

async fn heaviest_subtree_path_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    root_of_subtree: DepartmentId,
) -> AppResult<DeepestPath> {
    let row: DeepestPath = sqlx::query_as(
        "WITH RECURSIVE \
           dept_counts(department_id, rule_count) AS ( \
               SELECT learning.department_id, COUNT(*)::bigint AS rule_count \
                 FROM learnings AS learning \
                WHERE learning.company_id = $1 \
                  AND learning.scope = 'department' \
                  AND learning.state = 'active' \
                GROUP BY learning.department_id \
           ), \
           paths(id, name, slug, depth, total_rules) AS ( \
               SELECT department.id, department.name, department.slug::text AS slug, 1, \
                      COALESCE(counts.rule_count, 0) \
                 FROM departments AS department \
                 LEFT JOIN dept_counts AS counts ON counts.department_id = department.id \
                WHERE department.company_id = $1 AND department.id = $2 \
               UNION ALL \
               SELECT child.id, child.name, child.slug::text AS slug, paths.depth + 1, \
                      paths.total_rules + COALESCE(counts.rule_count, 0) \
                 FROM departments AS child \
                 JOIN paths ON child.company_id = $1 AND child.parent_id = paths.id \
                 LEFT JOIN dept_counts AS counts ON counts.department_id = child.id \
                WHERE paths.depth < $3 \
           ) \
         SELECT id, name, slug, total_rules \
           FROM paths \
          ORDER BY total_rules DESC, depth DESC, slug ASC, id ASC \
          LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(root_of_subtree.as_uuid())
    .bind(MAX_DEPARTMENT_DEPTH as i32)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row)
}

async fn check_department_add_caps_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
) -> AppResult<()> {
    let direct: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'department' \
            AND learning.department_id = $2 AND learning.state = 'active'",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    if direct as usize >= limits::MAX_DEPARTMENT_RULES {
        return Err(AppError::Conflict(format!(
            "{CAP_REACHED_CODE}: department already has {} active rules.",
            limits::MAX_DEPARTMENT_RULES,
        )));
    }
    let parent_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT department.parent_id FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let above = ancestor_rule_count_on(tx, company, parent_id).await?;
    let deepest = heaviest_subtree_path_on(tx, company, department).await?;
    if (above + deepest.total_rules + 1) as usize > limits::MAX_DEPARTMENT_CHAIN_RULES {
        return Err(AppError::Conflict(format!(
            "{CHAIN_CAP_REACHED_CODE}: exceeds {} department rules along the path to {} ({}, id {}).",
            limits::MAX_DEPARTMENT_CHAIN_RULES,
            deepest.name,
            deepest.slug,
            deepest.id,
        )));
    }
    Ok(())
}

/// Checks whether moving `moved_department` under `new_parent` would exceed the 24-rule
/// root-to-desk department chain cap. Called from `department/lifecycle.rs:update_department_on`
/// under the company write lock.
pub(crate) async fn check_reparent_chain_cap_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    moved_department: DepartmentId,
    new_parent: DepartmentId,
) -> AppResult<()> {
    let above = ancestor_rule_count_on(tx, company, Some(new_parent.as_uuid())).await?;
    let deepest = heaviest_subtree_path_on(tx, company, moved_department).await?;
    if (above + deepest.total_rules) as usize > limits::MAX_DEPARTMENT_CHAIN_RULES {
        return Err(AppError::Conflict(format!(
            "{CHAIN_CAP_REACHED_CODE}: moving this department would exceed {} department rules along the path to {} ({}, id {}).",
            limits::MAX_DEPARTMENT_CHAIN_RULES,
            deepest.name,
            deepest.slug,
            deepest.id,
        )));
    }
    Ok(())
}

async fn lock_desk_and_authorize_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    channel_id: Uuid,
) -> AppResult<(LevelActor, DepartmentId, bool)> {
    #[derive(sqlx::FromRow)]
    struct ChannelLookup {
        department_id: Uuid,
        kind: String,
    }
    let lookup: ChannelLookup = sqlx::query_as(
        "SELECT channel.department_id, channel.kind \
           FROM channels AS channel \
          WHERE channel.company_id = $1 AND channel.id = $2",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(not_found)?;
    if lookup.kind != "desk" {
        return Err(not_found());
    }
    let department_id = DepartmentId::new(lookup.department_id);
    let level =
        management::authorize_target_on(tx, company, actor, ManagementTarget::Unit(department_id))
            .await?;
    // Global lock order (`FBL-P03-B1-G1 / rev 2`): lock `departments` BEFORE `channels`.
    let archived: Option<bool> = sqlx::query_scalar(
        "SELECT (department.archived_at IS NOT NULL) FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(department_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    match archived {
        None => return Err(not_found()),
        Some(true) => return Err(archived_refusal("departments")),
        Some(false) => {}
    }
    #[derive(sqlx::FromRow)]
    struct LockedChannel {
        department_id: Uuid,
        kind: String,
        access_mode: String,
    }
    let channel: LockedChannel = sqlx::query_as(
        "SELECT channel.department_id, channel.kind, channel.access_mode \
           FROM channels AS channel \
          WHERE channel.company_id = $1 AND channel.id = $2 \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(not_found)?;
    if channel.kind != "desk" || channel.department_id != department_id.as_uuid() {
        return Err(not_found());
    }
    Ok((level, department_id, channel.access_mode == "public"))
}

async fn lock_workflow_and_authorize_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    workflow: WorkflowId,
) -> AppResult<LevelActor> {
    let level =
        management::authorize_target_on(tx, company, actor, ManagementTarget::Definition(workflow))
            .await?;
    let archived: Option<bool> = sqlx::query_scalar(
        "SELECT definition.archived FROM workflow_definitions AS definition \
          WHERE definition.company_id = $1 AND definition.id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(workflow.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    match archived {
        None => Err(not_found()),
        Some(true) => Err(archived_refusal("workflows")),
        Some(false) => Ok(level),
    }
}

struct NewLearningRow<'a> {
    scope: &'a LearningScope,
    kind: LearningKind,
    text: &'a str,
    label: Option<&'a str>,
    access_level: AccessLevel,
    replaces_id: Option<LearningId>,
}

async fn insert_learning_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    row: NewLearningRow<'_>,
) -> AppResult<Learning> {
    let provenance = rows::actor_provenance_on(tx, actor.user_id()).await?;
    let provenance_json = serde_json::to_value(&provenance)
        .map_err(|err| AppError::Internal(format!("Invalid provenance JSON: {err}")))?;
    let (dept_id, chan_id, wf_id, step_key) = match row.scope {
        LearningScope::Department { department_id } => {
            (Some(department_id.as_uuid()), None, None, None)
        }
        LearningScope::Desk { channel_id } => (None, Some(*channel_id), None, None),
        LearningScope::Step {
            workflow_id,
            step_key,
        } => (
            None,
            None,
            Some(workflow_id.as_uuid()),
            Some(step_key.as_str()),
        ),
    };
    let id = Uuid::new_v4();
    let sql = format!(
        "INSERT INTO learnings AS learning \
             (id, company_id, scope, department_id, channel_id, workflow_id, step_key, \
              kind, text, label, access_level, origin, created_by, state, replaces_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::smallint, 'manual', $12, 'active', $13) \
         RETURNING {LEARNING_COLUMNS}"
    );
    let inserted: LearningDb = sqlx::query_as(&sql)
        .bind(id)
        .bind(company.as_uuid())
        .bind(row.scope.kind_str())
        .bind(dept_id)
        .bind(chan_id)
        .bind(wf_id)
        .bind(step_key)
        .bind(row.kind.as_str())
        .bind(row.text)
        .bind(row.label)
        .bind(row.access_level.as_i16())
        .bind(provenance_json)
        .bind(row.replaces_id.map(LearningId::as_uuid))
        .fetch_one(&mut **tx)
        .await?;
    Learning::try_from(inserted)
}

pub(super) async fn add_manual(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    input: AddLearning,
    command_key: crate::application::workflow::IdempotencyKey,
) -> AppResult<LearningView> {
    let identity = crate::application::workflow::change_diff::canonical_json_digest(
        &serde_json::json!({
            "scope": input.scope, "kind": input.kind, "text": input.text,
            "label": input.label, "access_level": input.access_level,
        }),
        &[],
    );
    let step_sources = if let LearningScope::Step { workflow_id, .. } = &input.scope {
        WorkflowSources::load_on(
            &mut *persistence.pool().acquire().await?,
            company,
            &[workflow_id.as_uuid()],
        )
        .await?
    } else {
        WorkflowSources::default()
    };
    let mut tx = management::begin(persistence, company, actor).await?;
    let level = match &input.scope {
        LearningScope::Department { department_id } => {
            let level = management::authorize_target_on(
                &mut tx,
                company,
                actor,
                ManagementTarget::Unit(*department_id),
            )
            .await?;
            if !lock_department_chain_on(&mut tx, company, *department_id).await? {
                return Err(archived_refusal("departments"));
            }
            level
        }
        LearningScope::Desk { channel_id } => {
            lock_desk_and_authorize_on(&mut tx, company, actor, *channel_id)
                .await?
                .0
        }
        LearningScope::Step { workflow_id, .. } => {
            lock_workflow_and_authorize_on(&mut tx, company, actor, *workflow_id).await?
        }
    };
    require_clearance(level, input.access_level, "add")?;

    // The company fence serializes all adds for this command identity, even across scopes.
    let receipt: Option<(Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT learning_id, fingerprint FROM learning_add_commands
          WHERE company_id = $1 AND actor_id = $2 AND command_key = $3",
    )
    .bind(company.as_uuid())
    .bind(actor.user_id())
    .bind(command_key.as_str())
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, fingerprint)) = receipt {
        if fingerprint != identity {
            return Err(AppError::Conflict(
                "This command key already added a different learning.".into(),
            ));
        }
        let sql = format!(
            "SELECT {LEARNING_COLUMNS} FROM learnings AS learning
              WHERE learning.company_id = $1 AND learning.id = $2",
        );
        let row: LearningDb = sqlx::query_as(&sql)
            .bind(company.as_uuid())
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        let learning = Learning::try_from(row)?;
        tx.commit().await?;
        return Ok(learning.project(level.access_level));
    }

    match &input.scope {
        LearningScope::Department { department_id } => {
            check_department_add_caps_on(&mut tx, company, *department_id).await?;
        }
        LearningScope::Desk { channel_id } => {
            let active_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings AS learning
                  WHERE learning.company_id = $1 AND learning.scope = 'desk'
                    AND learning.channel_id = $2 AND learning.state = 'active'",
            )
            .bind(company.as_uuid())
            .bind(*channel_id)
            .fetch_one(&mut *tx)
            .await?;
            if active_count as usize >= limits::MAX_DESK_RULES {
                return Err(AppError::Conflict(format!(
                    "{CAP_REACHED_CODE}: desk already has {} active rules.",
                    limits::MAX_DESK_RULES,
                )));
            }
        }
        LearningScope::Step {
            workflow_id,
            step_key,
        } => {
            if !step_sources
                .is_current_on(&mut tx, company, &[workflow_id.as_uuid()])
                .await?
            {
                return Err(AppError::Conflict(
                    "Workflow changed while preparing the learning.".into(),
                ));
            }
            step_sources.validate_learning(
                workflow_id.as_uuid(),
                step_key,
                input.label.as_deref(),
            )?;
            let active_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings AS learning
                  WHERE learning.company_id = $1 AND learning.scope = 'step'
                    AND learning.workflow_id = $2 AND learning.step_key = $3
                    AND learning.kind = $4 AND learning.state = 'active'",
            )
            .bind(company.as_uuid())
            .bind(workflow_id.as_uuid())
            .bind(step_key)
            .bind(input.kind.as_str())
            .fetch_one(&mut *tx)
            .await?;
            let cap = match input.kind {
                LearningKind::Rule => limits::MAX_STEP_RULES,
                LearningKind::Example => limits::MAX_STEP_EXAMPLES,
            };
            if active_count as usize >= cap {
                return Err(AppError::Conflict(format!(
                    "{CAP_REACHED_CODE}: step '{step_key}' already has {cap} active {}s.",
                    input.kind.as_str(),
                )));
            }
        }
    }
    let created = insert_learning_on(
        &mut tx,
        company,
        actor,
        NewLearningRow {
            scope: &input.scope,
            kind: input.kind,
            text: &input.text,
            label: input.label.as_deref(),
            access_level: input.access_level,
            replaces_id: None,
        },
    )
    .await?;
    sqlx::query(
        "INSERT INTO learning_add_commands (company_id, actor_id, command_key, fingerprint, learning_id)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(company.as_uuid())
    .bind(actor.user_id())
    .bind(command_key.as_str())
    .bind(identity.as_slice())
    .bind(created.id.as_uuid())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(created.project(level.access_level))
}

async fn load_and_lock_existing_scope_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    learning_id: LearningId,
    expected_owner: Option<crate::application::learning::LearningOwnerScope>,
) -> AppResult<(Learning, LevelActor)> {
    let sql = format!(
        "SELECT {LEARNING_COLUMNS} FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.id = $2"
    );
    let existing: LearningDb = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(learning_id.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(not_found)?;
    let existing = Learning::try_from(existing)?;
    if let Some(expected) = expected_owner
        && !expected.matches(&existing.scope)
    {
        return Err(not_found());
    }
    let level = match &existing.scope {
        LearningScope::Department { department_id } => {
            let level = management::authorize_target_on(
                tx,
                company,
                actor,
                ManagementTarget::Unit(*department_id),
            )
            .await?;
            if !lock_department_chain_on(tx, company, *department_id).await? {
                return Err(archived_refusal("departments"));
            }
            level
        }
        LearningScope::Desk { channel_id } => {
            let (level, _, _) = lock_desk_and_authorize_on(tx, company, actor, *channel_id).await?;
            level
        }
        LearningScope::Step { workflow_id, .. } => {
            lock_workflow_and_authorize_on(tx, company, actor, *workflow_id).await?
        }
    };
    Ok((existing, level))
}

async fn retire_active_row_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    learning_id: LearningId,
    reason: LearningRetireReason,
) -> AppResult<Learning> {
    let provenance = rows::actor_provenance_on(tx, actor.user_id()).await?;
    let provenance_json = serde_json::to_value(&provenance)
        .map_err(|err| AppError::Internal(format!("Invalid provenance JSON: {err}")))?;
    let sql = format!(
        "UPDATE learnings AS learning \
            SET state = 'retired', retired_at = clock_timestamp(), \
                retired_by = $3, retired_reason = $4 \
          WHERE learning.company_id = $1 AND learning.id = $2 AND learning.state = 'active' \
         RETURNING {LEARNING_COLUMNS}"
    );
    let retired: Option<LearningDb> = sqlx::query_as(&sql)
        .bind(company.as_uuid())
        .bind(learning_id.as_uuid())
        .bind(provenance_json)
        .bind(reason.as_str())
        .fetch_optional(&mut **tx)
        .await?;
    match retired {
        Some(row) => Learning::try_from(row),
        None => Err(AppError::Conflict("Learning is already retired.".into())),
    }
}

pub(super) async fn supersede_manual(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    learning_id: LearningId,
    expected_owner: Option<crate::application::learning::LearningOwnerScope>,
    input: SupersedeLearning,
) -> AppResult<LearningView> {
    let mut tx = management::begin(persistence, company, actor).await?;
    let (existing, level) =
        load_and_lock_existing_scope_on(&mut tx, company, actor, learning_id, expected_owner)
            .await?;
    let new_level = input.access_level.unwrap_or(existing.access_level);
    require_clearance(level, existing.access_level, "edit")?;
    require_clearance(level, new_level, "edit")?;
    let text = crate::application::learning::normalize_practice_text(existing.kind, &input.text)?;
    let label = crate::application::learning::normalize_label(
        existing.kind,
        &existing.scope,
        input.label.as_deref(),
    )?;
    if let LearningScope::Step {
        workflow_id,
        step_key,
    } = &existing.scope
    {
        let sources = WorkflowSources::load_on(&mut tx, company, &[workflow_id.as_uuid()]).await?;
        sources.validate_learning(workflow_id.as_uuid(), step_key, label.as_deref())?;
    }
    retire_active_row_on(
        &mut tx,
        company,
        actor,
        learning_id,
        LearningRetireReason::Superseded,
    )
    .await?;
    let replacement = insert_learning_on(
        &mut tx,
        company,
        actor,
        NewLearningRow {
            scope: &existing.scope,
            kind: existing.kind,
            text: &text,
            label: label.as_deref(),
            access_level: new_level,
            replaces_id: Some(existing.id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(replacement.project(level.access_level))
}

pub(super) async fn retire_manual(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    learning_id: LearningId,
    expected_owner: Option<crate::application::learning::LearningOwnerScope>,
) -> AppResult<LearningView> {
    let mut tx = management::begin(persistence, company, actor).await?;
    let (existing, level) =
        load_and_lock_existing_scope_on(&mut tx, company, actor, learning_id, expected_owner)
            .await?;
    require_clearance(level, existing.access_level, "retire")?;
    let retired = retire_active_row_on(
        &mut tx,
        company,
        actor,
        learning_id,
        LearningRetireReason::Manual,
    )
    .await?;
    tx.commit().await?;
    Ok(retired.project(level.access_level))
}

pub(super) async fn set_department_mode(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    department: DepartmentId,
    input: SetDepartmentMode,
) -> AppResult<DepartmentLearningSettings> {
    let mut tx = management::begin(persistence, company, actor).await?;
    management::authorize_target_on(&mut tx, company, actor, ManagementTarget::Unit(department))
        .await?;
    let row: Option<(bool, i64)> = sqlx::query_as(
        "SELECT (department.archived_at IS NOT NULL), department.learning_revision \
           FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = $2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((archived, current_revision)) = row else {
        return Err(not_found());
    };
    if archived {
        return Err(archived_refusal("departments"));
    }
    if current_revision != input.expected_revision {
        return Err(AppError::Conflict(format!(
            "Department learning settings changed (current revision {current_revision}); reload and try again.",
        )));
    }
    super::pass::require_editable_pass_on(&mut tx, company, department).await?;
    sqlx::query(
        "UPDATE departments AS department \
            SET learning_mode = $3, \
                learning_revision = department.learning_revision + 1, \
                learning_mode_changed_by = $4, \
                learning_mode_changed_at = clock_timestamp(), \
                learning_mode_change_reason = $5 \
          WHERE department.company_id = $1 AND department.id = $2",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(input.mode.as_str())
    .bind(actor.user_id())
    .bind(&input.reason)
    .execute(&mut *tx)
    .await?;
    super::pass::reconcile_department_pass_on(
        persistence,
        &mut tx,
        company,
        actor,
        department,
        None,
        None,
        None,
    )
    .await?;
    let updated = rows::department_settings_on(&mut tx, company, department)
        .await?
        .ok_or_else(not_found)?;
    tx.commit().await?;
    Ok(updated)
}

pub(super) async fn set_desk_mode(
    persistence: &PostgresPersistence,
    actor: WorkflowActor,
    company: CompanyId,
    channel_id: Uuid,
    input: SetDeskMode,
) -> AppResult<DeskLearningSettings> {
    let mut tx = management::begin(persistence, company, actor).await?;
    let (_, department_id, is_public) =
        lock_desk_and_authorize_on(&mut tx, company, actor, channel_id).await?;
    if is_public && input.mode == Some(LearningMode::Auto) {
        return Err(AppError::BadRequest(
            "Public desks cannot use automatic learning mode; they always review.".into(),
        ));
    }
    let current_revision: i64 = sqlx::query_scalar(
        "SELECT channel.learning_revision FROM channels AS channel \
          WHERE channel.company_id = $1 AND channel.id = $2",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .fetch_one(&mut *tx)
    .await?;
    if current_revision != input.expected_revision {
        return Err(AppError::Conflict(format!(
            "Desk learning settings changed (current revision {current_revision}); reload and try again.",
        )));
    }
    super::pass::require_editable_pass_on(&mut tx, company, department_id).await?;
    sqlx::query(
        "UPDATE channels AS channel \
            SET learning_mode = $3, \
                learning_revision = channel.learning_revision + 1, \
                learning_mode_changed_by = $4, \
                learning_mode_changed_at = clock_timestamp(), \
                learning_mode_change_reason = $5 \
          WHERE channel.company_id = $1 AND channel.id = $2",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .bind(input.mode.map(LearningMode::as_str))
    .bind(actor.user_id())
    .bind(&input.reason)
    .execute(&mut *tx)
    .await?;
    super::pass::reconcile_department_pass_on(
        persistence,
        &mut tx,
        company,
        actor,
        department_id,
        Some(channel_id),
        None,
        None,
    )
    .await?;
    let updated = rows::desk_settings_on(&mut tx, company, channel_id)
        .await?
        .ok_or_else(not_found)?;
    tx.commit().await?;
    Ok(updated)
}
