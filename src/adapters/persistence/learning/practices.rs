//! Read-only loading of active practices for model step preparation (`candidate_on`).
use std::collections::BTreeSet;

use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::workflow::{
        agent::{PracticeGroup, PracticeScope, PreparedPractice, PreparedPractices},
        registry::ModelStep,
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        department::MAX_DEPARTMENT_DEPTH,
        learning::{LearningKind, LearningOriginKind},
    },
};

#[derive(sqlx::FromRow)]
struct PracticeRow {
    id: Uuid,
    kind: String,
    text: String,
    label: Option<String>,
    access_level: i16,
    origin: String,
}

fn decode_entry(row: PracticeRow) -> AppResult<PreparedPractice> {
    let kind = LearningKind::parse(&row.kind)
        .ok_or_else(|| AppError::Internal(format!("Invalid learning kind '{}'", row.kind)))?;
    let access_level =
        AccessLevel::try_from(row.access_level).map_err(|err| AppError::Internal(err.into()))?;
    let origin = LearningOriginKind::parse(&row.origin)
        .ok_or_else(|| AppError::Internal(format!("Invalid learning origin '{}'", row.origin)))?;
    Ok(PreparedPractice {
        id: row.id,
        kind,
        text: row.text,
        label: row.label,
        access_level,
        origin,
    })
}

/// The model step whose practices are loaded.
pub(crate) struct PracticeStep<'a> {
    pub kind: ModelStep,
    /// The run's desk or room; `None` for a desk-less run.
    pub channel_id: Option<Uuid>,
    pub workflow_id: WorkflowId,
    pub step_key: &'a str,
    /// Accepted example labels of a classifier/decision step; `None` accepts every label.
    pub allowed_labels: Option<&'a BTreeSet<String>>,
}

/// Loads active practices for a model step at or below `read_ceiling`.
/// Strictly read-only (never modifies `workflow_runs.content_level`), so it is safe to call from
/// `candidate_on` and all read-only preparation callers (`plan_on`, `capture_targets_on`,
/// `scopes_on`, `proof_on`).
pub(crate) async fn load_practices_on(
    db: &mut PgConnection,
    company: CompanyId,
    step: PracticeStep<'_>,
    read_ceiling: AccessLevel,
) -> AppResult<PreparedPractices> {
    let PracticeStep {
        kind,
        channel_id,
        workflow_id,
        step_key,
        allowed_labels,
    } = step;
    let mut groups = Vec::new();
    if kind == ModelStep::AgentRun
        && let Some(channel_id) = channel_id
    {
        load_desk_and_chain_on(db, company, channel_id, read_ceiling, &mut groups).await?;
    }
    let step_entries = load_step_entries_on(
        db,
        company,
        kind,
        workflow_id,
        step_key,
        allowed_labels,
        read_ceiling,
    )
    .await?;
    if !step_entries.is_empty() {
        groups.push(PracticeGroup {
            scope: PracticeScope::Step {
                workflow_id: workflow_id.as_uuid(),
                step_key: step_key.to_owned(),
            },
            entries: step_entries,
        });
    }
    Ok(PreparedPractices { groups })
}

async fn load_desk_and_chain_on(
    db: &mut PgConnection,
    company: CompanyId,
    channel_id: Uuid,
    read_ceiling: AccessLevel,
    groups: &mut Vec<PracticeGroup>,
) -> AppResult<()> {
    // Rooms take no department or desk learnings in v1 (`plan/.archive/feedback-learning/README.md`).
    let department_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT channel.department_id FROM channels AS channel \
          WHERE channel.company_id = $1 AND channel.id = $2 AND channel.kind = 'desk'",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .fetch_optional(&mut *db)
    .await?;
    let Some(department_id) = department_id else {
        return Ok(());
    };

    #[derive(sqlx::FromRow)]
    struct DeptChainRow {
        id: Uuid,
        name: String,
        slug: String,
        is_root: bool,
    }
    let chain: Vec<DeptChainRow> = sqlx::query_as(
        "WITH RECURSIVE ancestors(id, parent_id, name, slug, is_root, depth) AS ( \
             SELECT department.id, department.parent_id, department.name, \
                    department.slug::text AS slug, department.is_root, 1 \
               FROM departments AS department \
              WHERE department.company_id = $1 AND department.id = $2 \
             UNION ALL \
             SELECT parent.id, parent.parent_id, parent.name, \
                    parent.slug::text AS slug, parent.is_root, ancestors.depth + 1 \
               FROM departments AS parent \
               JOIN ancestors ON parent.company_id = $1 AND parent.id = ancestors.parent_id \
              WHERE ancestors.depth < $3 \
         ) \
         SELECT id, name, slug, is_root FROM ancestors ORDER BY depth DESC",
    )
    .bind(company.as_uuid())
    .bind(department_id)
    .bind(MAX_DEPARTMENT_DEPTH as i32)
    .fetch_all(&mut *db)
    .await?;

    let dept_ids: Vec<Uuid> = chain.iter().map(|dept| dept.id).collect();
    #[derive(sqlx::FromRow)]
    struct DeptPracticeRow {
        department_id: Uuid,
        id: Uuid,
        kind: String,
        text: String,
        label: Option<String>,
        access_level: i16,
        origin: String,
    }
    let dept_rows: Vec<DeptPracticeRow> = sqlx::query_as(
        "SELECT learning.department_id, learning.id, learning.kind, learning.text, \
                learning.label, learning.access_level::smallint AS access_level, learning.origin \
           FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'department' \
            AND learning.department_id = ANY($2) AND learning.state = 'active' \
            AND learning.kind = 'rule' AND learning.access_level <= $3::smallint \
          ORDER BY learning.created_at ASC, learning.id ASC",
    )
    .bind(company.as_uuid())
    .bind(&dept_ids)
    .bind(read_ceiling.as_i16())
    .fetch_all(&mut *db)
    .await?;

    for dept in chain {
        let entries: Vec<PreparedPractice> = dept_rows
            .iter()
            .filter(|row| row.department_id == dept.id)
            .map(|row| {
                decode_entry(PracticeRow {
                    id: row.id,
                    kind: row.kind.clone(),
                    text: row.text.clone(),
                    label: row.label.clone(),
                    access_level: row.access_level,
                    origin: row.origin.clone(),
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        if !entries.is_empty() {
            let scope = if dept.is_root {
                PracticeScope::Company
            } else {
                PracticeScope::Department {
                    id: dept.id,
                    name: dept.name,
                    slug: dept.slug,
                }
            };
            groups.push(PracticeGroup { scope, entries });
        }
    }

    let desk_rows: Vec<PracticeRow> = sqlx::query_as(
        "SELECT learning.id, learning.kind, learning.text, learning.label, \
                learning.access_level::smallint AS access_level, learning.origin \
           FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'desk' \
            AND learning.channel_id = $2 AND learning.state = 'active' \
            AND learning.kind = 'rule' AND learning.access_level <= $3::smallint \
          ORDER BY learning.created_at ASC, learning.id ASC",
    )
    .bind(company.as_uuid())
    .bind(channel_id)
    .bind(read_ceiling.as_i16())
    .fetch_all(&mut *db)
    .await?;
    if !desk_rows.is_empty() {
        let entries = desk_rows
            .into_iter()
            .map(decode_entry)
            .collect::<AppResult<Vec<_>>>()?;
        groups.push(PracticeGroup {
            scope: PracticeScope::Desk { channel_id },
            entries,
        });
    }
    Ok(())
}

async fn load_step_entries_on(
    db: &mut PgConnection,
    company: CompanyId,
    kind: ModelStep,
    workflow_id: WorkflowId,
    step_key: &str,
    allowed_labels: Option<&BTreeSet<String>>,
    read_ceiling: AccessLevel,
) -> AppResult<Vec<PreparedPractice>> {
    let allowed_kinds: &[&str] = match kind {
        ModelStep::AgentRun => &["rule"],
        ModelStep::Classify | ModelStep::Decide => &["rule", "example"],
    };
    let rows: Vec<PracticeRow> = sqlx::query_as(
        "SELECT learning.id, learning.kind, learning.text, learning.label, \
                learning.access_level::smallint AS access_level, learning.origin \
           FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.scope = 'step' \
            AND learning.workflow_id = $2 AND learning.step_key = $3 \
            AND learning.state = 'active' AND learning.kind = ANY($4) \
            AND learning.access_level <= $5::smallint \
          ORDER BY (learning.kind <> 'rule') ASC, learning.created_at ASC, learning.id ASC",
    )
    .bind(company.as_uuid())
    .bind(workflow_id.as_uuid())
    .bind(step_key)
    .bind(allowed_kinds)
    .bind(read_ceiling.as_i16())
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .filter(|row| {
            if row.kind != "example" {
                return true;
            }
            match (allowed_labels, row.label.as_deref()) {
                (Some(valid), Some(lbl)) => valid.contains(lbl),
                (Some(_), None) => false,
                (None, _) => true,
            }
        })
        .map(decode_entry)
        .collect()
}
