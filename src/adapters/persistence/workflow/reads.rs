//! The workflow routes' read models (p08 B3b-1): plain company-scoped reads with no locks. A
//! route authorizes before it shows any of them.
use super::association::association_from_columns;
use super::board_reads;
use super::google_selection::{GoogleRerun, stored_google_rerun_on, version_google_rerun_on};
use super::*;
use crate::application::workflow::board::{BoardCount, RunBoardScope, VisibleInboxes};
use crate::application::workflow::reads::*;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::QueryBuilder;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// One parent's children in one state, as `child_rollup` groups them.
type ChildStateCount = (Uuid, String, i64);

pub(super) fn revision_of(value: i64) -> AppResult<u64> {
    u64::try_from(value).map_err(|_| invalid())
}

/// Rows fetched one past the page size become the page and its `more` flag.
fn paged<T>(mut rows: Vec<T>, size: i64) -> Page<T> {
    let size = usize::try_from(size).unwrap_or(0);
    let more = rows.len() > size;
    rows.truncate(size);
    Page { items: rows, more }
}

/// A detail list fetched one past [`MAX_LISTED`]: the kept rows and whether any were cut.
pub(super) fn bounded<T>(mut rows: Vec<T>) -> (Vec<T>, bool) {
    let cut = rows.len() > MAX_LISTED as usize;
    rows.truncate(MAX_LISTED as usize);
    (rows, cut)
}

fn stale_cursor() -> AppError {
    AppError::BadRequest("The page cursor no longer names a row; start the listing again".into())
}

#[derive(sqlx::FromRow)]
struct DefinitionRow {
    id: Uuid,
    revision: i64,
    title: String,
    archived: bool,
    template_origin: Option<Value>,
    company_template_id: Option<Uuid>,
    company_template_revision: Option<i64>,
}
#[derive(sqlx::FromRow)]
struct DefinitionDetailRow {
    #[sqlx(flatten)]
    summary: DefinitionRow,
    description: String,
    source: String,
}
const DEFINITION_SUMMARY_COLUMNS: &str = "id, revision, title, archived, template_origin, company_template_id, company_template_revision";

fn definition_summary(row: DefinitionRow) -> AppResult<DefinitionSummary> {
    let company_template = match (row.company_template_id, row.company_template_revision) {
        (None, None) => None,
        (Some(template), Some(revision)) => Some(CompanyTemplateOrigin::new(
            CompanyTemplateId::new(template),
            TemplateRevision::new(revision_of(revision)?).ok_or_else(invalid)?,
        )),
        _ => return Err(invalid()),
    };
    Ok(DefinitionSummary {
        workflow: WorkflowId::new(row.id),
        revision: revision_of(row.revision)?,
        title: row.title,
        archived: row.archived,
        template_origin: row.template_origin,
        company_template,
    })
}

#[derive(sqlx::FromRow)]
pub(super) struct BindingRow {
    id: Uuid,
    state_revision: i64,
    configuration_revision: i64,
    active: bool,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    workflow_id: Uuid,
    version_id: Uuid,
    params: Value,
    run_as_user_id: Uuid,
    message_trigger: Option<String>,
    escalation: Option<Value>,
}

pub(super) const BINDING_COLUMNS: &str = "binding.id, binding.state_revision, binding.configuration_revision, \
    binding.active, binding.channel_id,binding.principal_id, binding.thread_id, version.workflow_id, revision.version_id, \
    revision.params, revision.run_as_user_id, revision.message_trigger, revision.escalation";
pub(super) const BINDING_FROM: &str = "FROM workflow_bindings AS binding \
    JOIN workflow_binding_revisions AS revision ON revision.company_id = binding.company_id \
      AND revision.binding_id = binding.id AND revision.revision = binding.configuration_revision \
    JOIN workflow_versions AS version ON version.company_id = revision.company_id \
      AND version.id = revision.version_id";

impl PostgresPersistence {
    pub(crate) async fn ordinary_binding_summary(
        &self,
        company: CompanyId,
        binding: WorkflowBindingId,
    ) -> AppResult<Option<BindingSummary>> {
        sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} {BINDING_FROM} WHERE (binding.company_id,binding.id)=($1,$2)
             AND NOT revision.requires_meta_financial_scope
             AND NOT EXISTS(SELECT FROM workflow_meta_financial_scopes s WHERE (s.company_id,s.binding_id,s.binding_revision)=(revision.company_id,revision.binding_id,revision.revision))
             AND NOT EXISTS(SELECT FROM native_mcp_brokers n WHERE (n.company_id,n.workflow_binding_id)=(binding.company_id,binding.id))"
        ))
        .bind(company.as_uuid()).bind(binding.as_uuid()).fetch_optional(self.pool()).await?
        .map(binding_summary).transpose()
    }
}

pub(super) fn binding_summary(row: BindingRow) -> AppResult<BindingSummary> {
    Ok(BindingSummary {
        escalation: row
            .escalation
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| invalid())?,
        binding: WorkflowBindingId::new(row.id),
        state_revision: revision_of(row.state_revision)?,
        configuration_revision: revision_of(row.configuration_revision)?,
        active: row.active,
        association: association_from_columns(association::AssociationColumns {
            channel_id: row.channel_id,
            principal_id: row.principal_id,
            thread_id: row.thread_id,
        })?,
        workflow: WorkflowId::new(row.workflow_id),
        version: VersionId::new(row.version_id),
        params: row.params,
        run_as: row.run_as_user_id,
        message_trigger: row
            .message_trigger
            .map(|trigger| trigger.parse().map_err(|_| invalid()))
            .transpose()?,
    })
}

/// A `workflow_runs` row as the run reads select it ([`RUN_COLUMNS`]), matched by column name.
#[derive(sqlx::FromRow)]
pub(super) struct RunRow {
    id: Uuid,
    binding_id: Uuid,
    workflow_id: Uuid,
    version_id: Uuid,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    state: String,
    waiting_reason: Option<String>,
    revision: i64,
    actor_id: Uuid,
    parent_run_id: Option<Uuid>,
    rerun_of_run_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    deadline: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

pub(super) const RUN_COLUMNS: &str = "id, binding_id, workflow_id, version_id, channel_id, principal_id, thread_id, state, \
    waiting_reason, revision, actor_id, parent_run_id, rerun_of_run_id, created_at, deadline, \
    finished_at";

pub(super) fn run_summary(row: RunRow) -> AppResult<RunSummary> {
    Ok(RunSummary {
        role_holders: Vec::new(),
        role_holders_truncated: false,
        run: RunId::new(row.id),
        binding: WorkflowBindingId::new(row.binding_id),
        workflow: WorkflowId::new(row.workflow_id),
        version: VersionId::new(row.version_id),
        association: association_from_columns(association::AssociationColumns {
            channel_id: row.channel_id,
            principal_id: row.principal_id,
            thread_id: row.thread_id,
        })?,
        state: row.state,
        waiting_reason: row.waiting_reason,
        revision: revision_of(row.revision)?,
        actor: row.actor_id,
        parent: row.parent_run_id.map(RunId::new),
        rerun_of: row.rerun_of_run_id.map(RunId::new),
        created_at: row.created_at,
        deadline: row.deadline,
        finished_at: row.finished_at,
    })
}

/// The run list's statement: newest first, `limit` rows, after `cursor` when given. Synchronous so
/// `dump_run_list_query_shapes` can hand `scripts/tests/run-list-query-plan.py` the shipped text.
///
/// With an agent, the versions that use it (their `agent_ids` display index, gate P09-B1b-D1) are
/// read in the same statement, and each version's runs are one ordered range of
/// `workflow_runs_version_newest` cut at `limit` before the ranges are merged. A page therefore
/// reads at most `limit` runs per such version — never more than the agent's history, but all of
/// it once its versions each hold no more runs than a page. A plain `version_id IN (...)` read and
/// sorted the whole history on every page. A top-level read takes its ranges from
/// `workflow_runs_version_top_level`, which leaves child runs out, so a version whose runs are all
/// children is empty rather than read to its end. Measurements, and the deferred run-to-agent link
/// table that would read one page, are in `docs/performance/run-list.md`.
fn run_list_query(
    company: CompanyId,
    filter: &RunFilter,
    cursor: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> QueryBuilder<'static, Postgres> {
    let mut query = QueryBuilder::new("");
    let Some(agent) = filter.agent else {
        push_run_page(
            &mut query,
            company,
            RunPageSelection::All,
            filter,
            cursor,
            limit,
        );
        return query;
    };
    query
        .push(format!(
            "SELECT {RUN_COLUMNS} FROM ((SELECT {RUN_COLUMNS} FROM (SELECT version.id AS used_version \
             FROM workflow_versions AS version WHERE version.company_id = "
        ))
        .push_bind(company.as_uuid())
        .push(" AND ")
        .push_bind(agent)
        .push(" = ANY(version.agent_ids)) AS agent_versions CROSS JOIN LATERAL (");
    push_run_page(
        &mut query,
        company,
        RunPageSelection::Version("agent_versions.used_version"),
        filter,
        cursor,
        limit,
    );
    query
        .push(") AS run ORDER BY created_at DESC, id DESC LIMIT ")
        .push_bind(limit);
    query.push(") UNION (");
    push_run_page(
        &mut query,
        company,
        RunPageSelection::RoleAgent(agent),
        filter,
        cursor,
        limit,
    );
    query
        .push(")) AS matching_runs ORDER BY created_at DESC, id DESC LIMIT ")
        .push_bind(limit);
    query
}

enum RunPageSelection {
    All,
    Version(&'static str),
    RoleAgent(Uuid),
}

pub(super) enum RoleAgentScope {
    List,
    BoardWindow,
}

/// Role selections belong to the root capture and are inherited by its child runs.
pub(super) fn push_role_agent_scope(
    query: &mut QueryBuilder<'static, Postgres>,
    company: CompanyId,
    agent: Uuid,
    scope: RoleAgentScope,
) {
    query.push(match scope {
        RoleAgentScope::List => "id IN (SELECT ownership.run_id ",
        RoleAgentScope::BoardWindow => "EXISTS (SELECT 1 ",
    });
    query.push("FROM run_dependency_manifests AS ownership \
        JOIN workflow_run_role_bindings AS role_binding ON role_binding.company_id=ownership.company_id \
          AND role_binding.run_id=ownership.root_run_id AND role_binding.manifest_id=ownership.manifest_id \
        WHERE ownership.company_id=").push_bind(company.as_uuid())
        .push(" AND role_binding.agent_id=").push_bind(agent).push(" AND role_binding.resolution_revision=0");
    if matches!(scope, RoleAgentScope::BoardWindow) {
        // The board already materialized its bounded window. Preserve correlation so a generic
        // plan probes each visible run rather than rebuilding the agent's entire history six times.
        query.push(" AND ownership.run_id=run_scope.id OFFSET 0");
    }
    query.push(")");
}

/// One newest-first page of the company's runs with the filters present — only those, because a
/// generic plan over `$n IS NULL OR ...` would not use the `workflow_runs_newest` /
/// `workflow_runs_binding_newest` keyset indexes. `version`, an outer column, narrows it to one
/// version's range.
fn push_run_page(
    query: &mut QueryBuilder<'static, Postgres>,
    company: CompanyId,
    selection: RunPageSelection,
    filter: &RunFilter,
    cursor: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) {
    query
        .push(format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs WHERE company_id = "
        ))
        .push_bind(company.as_uuid());
    query.push(" AND meta_financial_scope IS NULL");
    match selection {
        RunPageSelection::All => {}
        RunPageSelection::Version(version) => {
            query.push(format!(" AND version_id = {version}"));
        }
        RunPageSelection::RoleAgent(agent) => {
            query.push(" AND ");
            push_role_agent_scope(query, company, agent, RoleAgentScope::List);
        }
    }
    if let Some(binding) = filter.binding {
        query
            .push(" AND binding_id = ")
            .push_bind(binding.as_uuid());
    }
    if let Some(workflow) = filter.workflow {
        query
            .push(" AND workflow_id = ")
            .push_bind(workflow.as_uuid());
    }
    if let Some(state) = &filter.state {
        query.push(" AND state = ").push_bind(state.clone());
    }
    if filter.lineage == RunLineage::TopLevel {
        query.push(" AND parent_run_id IS NULL");
    }
    if let Some(department) = filter.department {
        query
            .push(
                " AND channel_id IN (SELECT desk.id FROM channels AS desk WHERE desk.company_id = ",
            )
            .push_bind(company.as_uuid())
            .push(" AND desk.department_id = ")
            .push_bind(department.as_uuid())
            .push(")");
    }
    if let Some(goal) = filter.goal {
        query.push(" AND goal_unit_id = ").push_bind(goal.as_uuid());
    }
    if let Some(channels) = &filter.channels {
        query
            .push(" AND channel_id = ANY(")
            .push_bind(channels.clone())
            .push(")");
    }
    if filter.open {
        query.push(" AND state IN ('queued', 'running', 'waiting')");
    }
    if let Some(since) = filter.finished_since {
        query.push(" AND finished_at >= ").push_bind(since);
    }
    if let Some((created, id)) = cursor {
        query
            .push(" AND (created_at, id) < (")
            .push_bind(created)
            .push(", ")
            .push_bind(id)
            .push(")");
    }
    query
        .push(" ORDER BY created_at DESC, id DESC LIMIT ")
        .push_bind(limit);
}

/// How long one run-list read may take before it is logged. The deleted task board's threshold
/// (`BOARD_QUERY_WARN_THRESHOLD`); `docs/performance/run-list.md` says how to read the line.
pub(crate) const RUN_LIST_QUERY_WARN_THRESHOLD: Duration = Duration::from_millis(500);

/// Whether a read that took `elapsed` is past `threshold`.
fn is_slow(elapsed: Duration, threshold: Duration) -> bool {
    elapsed > threshold
}

/// The state filter as the slow-read log names it: one of the run states, `none`, or `other`. The
/// JSON route passes the caller's text through unchecked, so it is never logged as given.
fn logged_state(state: Option<&str>) -> &'static str {
    match state {
        None => "none",
        Some(state) => RunStateName::parse(state).map_or("other", RunStateName::as_str),
    }
}

/// The lineage filter as the slow-read log names it: `any` or `top_level`.
fn logged_lineage(lineage: RunLineage) -> &'static str {
    match lineage {
        RunLineage::Any => "any",
        RunLineage::TopLevel => "top_level",
    }
}

/// Log a run-list read past [`RUN_LIST_QUERY_WARN_THRESHOLD`] with the shape that ran — which
/// binding, workflow and agent filters were present (not their ids), the state asked for and the lineage —
/// and `page_rows`, the rows the statement returned: `page_size` plus one look-ahead row when the
/// page filled, fewer when it ran out of matches. That is the evidence for revisiting the index
/// decisions in `docs/performance/run-list.md`.
fn warn_if_run_list_is_slow(
    company: CompanyId,
    filter: &RunFilter,
    page_size: i64,
    page_rows: usize,
    elapsed: Duration,
) {
    if !is_slow(elapsed, RUN_LIST_QUERY_WARN_THRESHOLD) {
        return;
    }
    tracing::warn!(
        elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        company_id = %company.as_uuid(),
        binding = filter.binding.is_some(),
        workflow = filter.workflow.is_some(),
        state = logged_state(filter.state.as_deref()),
        agent = filter.agent.is_some(),
        department = filter.department.is_some(),
        channels = filter.channels.as_ref().map_or(0, Vec::len),
        open = filter.open,
        finished_since = filter.finished_since.is_some(),
        lineage = logged_lineage(filter.lineage),
        page_size,
        page_rows,
        "Workflow run list is slow"
    );
}

const RUN_GOOGLE_TOOLS: &str = "SELECT version.google_tools, run.google_selection IS NOT NULL
       FROM workflow_runs AS run JOIN workflow_versions AS version
         ON version.company_id=run.company_id AND version.id=run.version_id
      WHERE run.company_id=$1 AND run.id=$2 AND run.version_id=$3";

async fn original_rerun_policy(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: &RunSummary,
) -> AppResult<GoogleRerun> {
    let mut db = persistence.pool().acquire().await?;
    let original: Option<(Value, bool)> = sqlx::query_as(RUN_GOOGLE_TOOLS)
        .bind(company.as_uuid())
        .bind(run.run.as_uuid())
        .bind(run.version.as_uuid())
        .fetch_optional(&mut *db)
        .await?;
    let (tools, pin) = original.unzip();
    stored_google_rerun_on(&mut db, company, run.version, tools, pin).await
}

async fn run_rerun_mode(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: &RunSummary,
    original: GoogleRerun,
) -> AppResult<(GoogleRerun, RunRerunTarget)> {
    let Some(binding) = persistence.binding_summary(company, run.binding).await? else {
        return Ok((
            original,
            google_rerun_target(original, RunRerunTarget::Missing),
        ));
    };
    let mut db = persistence.pool().acquire().await?;
    let mut policy = original;
    if original.mode != RunRerun::Blocked && binding.version != run.version {
        let head = version_google_rerun_on(&mut db, company, binding.version, None).await?;
        if head.mode != RunRerun::Standard {
            policy = head;
        }
    }
    let target = if policy.mode == RunRerun::Standard {
        RunRerunTarget::Ready
    } else if !binding.active
        || !admission_binding::definition_is_selectable(&mut db, company, binding.workflow).await?
    {
        RunRerunTarget::Missing
    } else if binding.workflow != run.workflow {
        RunRerunTarget::ChangedWorkflow
    } else {
        RunRerunTarget::Ready
    };
    Ok((policy, target))
}

fn google_rerun_target(policy: GoogleRerun, otherwise: RunRerunTarget) -> RunRerunTarget {
    if policy.mode == RunRerun::Standard {
        RunRerunTarget::Ready
    } else {
        otherwise
    }
}

#[async_trait]
impl WorkflowReads for PostgresPersistence {
    async fn list_definitions(
        &self,
        company: CompanyId,
        managed_by: Option<WorkflowActor>,
        page: PageRequest,
    ) -> AppResult<Page<DefinitionSummary>> {
        let cursor: Option<(String, Uuid)> = match page.after {
            None => None,
            Some(after) => Some(
                sqlx::query_as(
                    "SELECT title, id FROM workflow_definitions WHERE company_id = $1 AND id = $2 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_definitions.company_id AND broker.workflow_id=workflow_definitions.id)",
                )
                .bind(company.as_uuid())
                .bind(after)
                .fetch_optional(self.pool())
                .await?
                .ok_or_else(stale_cursor)?,
            ),
        };
        let rows = sqlx::query_as::<_, DefinitionRow>(&format!(
            "SELECT {DEFINITION_SUMMARY_COLUMNS} FROM workflow_definitions \
             WHERE company_id = $1 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_definitions.company_id AND broker.workflow_id=workflow_definitions.id) AND ($2::text IS NULL OR (title, id) > ($2, $3)) \
             AND ($5::uuid IS NULL OR workflow_definition_management_role($5, company_id, id) IS NOT NULL) \
             ORDER BY title, id LIMIT $4"
        ))
        .bind(company.as_uuid())
        .bind(cursor.as_ref().map(|(title, _)| title.as_str()))
        .bind(cursor.as_ref().map(|(_, id)| *id))
        .bind(page.size + 1)
        .bind(managed_by.map(|actor| actor.user_id()))
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .map(definition_summary)
        .collect::<AppResult<Vec<_>>>()?;
        Ok(paged(rows, page.size))
    }

    async fn definition(
        &self,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<Option<DefinitionDetail>> {
        let row: Option<DefinitionDetailRow> = sqlx::query_as(&format!(
            "SELECT {DEFINITION_SUMMARY_COLUMNS}, description, source \
                 FROM workflow_definitions WHERE company_id = $1 AND id = $2 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=workflow_definitions.company_id AND broker.workflow_id=workflow_definitions.id)"
        ))
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .fetch_optional(self.pool())
        .await?;
        let Some(DefinitionDetailRow {
            summary,
            description,
            source,
        }) = row
        else {
            return Ok(None);
        };
        let versions: Vec<(Uuid, i64, String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, draft_revision, content_hash, created_at FROM workflow_versions \
             WHERE company_id = $1 AND workflow_id = $2 ORDER BY created_at DESC, id DESC LIMIT $3",
        )
        .bind(company.as_uuid())
        .bind(workflow.as_uuid())
        .bind(MAX_LISTED + 1)
        .fetch_all(self.pool())
        .await?;
        let (versions, versions_truncated) = bounded(versions);
        Ok(Some(DefinitionDetail {
            summary: definition_summary(summary)?,
            description,
            source,
            versions: versions
                .into_iter()
                .map(|(version, draft, hash, created)| {
                    Ok(VersionSummary {
                        version: VersionId::new(version),
                        draft_revision: revision_of(draft)?,
                        content_hash: hash,
                        created_at: created,
                    })
                })
                .collect::<AppResult<_>>()?,
            versions_truncated,
        }))
    }

    async fn list_bindings(
        &self,
        company: CompanyId,
        page: PageRequest,
    ) -> AppResult<Page<BindingSummary>> {
        let rows = sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} {BINDING_FROM} WHERE binding.company_id = $1 \
             AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=binding.company_id AND broker.workflow_binding_id=binding.id) AND ($2::uuid IS NULL OR binding.id > $2) ORDER BY binding.id LIMIT $3"
        ))
        .bind(company.as_uuid())
        .bind(page.after)
        .bind(page.size + 1)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .map(binding_summary)
        .collect::<AppResult<Vec<_>>>()?;
        Ok(paged(rows, page.size))
    }

    async fn list_google_binding_candidates(
        &self,
        company: CompanyId,
        association: RelatedAssociation,
        tool: &TypeName,
        authorization: &crate::domain::integrations::authority::AuthorizationSnapshot,
        page: PageRequest,
    ) -> AppResult<Page<BindingSummary>> {
        let address = association_columns(association);
        use crate::application::integrations::manifests::{
            CALENDAR_MCP_ENDPOINT, GMAIL_MCP_ENDPOINT,
        };
        let gmail = authorization.destination.as_str() == GMAIL_MCP_ENDPOINT;
        let authorization = serde_json::to_value(authorization).map_err(|_| invalid())?;
        let rows = sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} {BINDING_FROM}
             WHERE binding.company_id=$1 AND binding.active
               AND binding.channel_id IS NOT DISTINCT FROM $2
               AND binding.principal_id IS NOT DISTINCT FROM $3
               AND binding.thread_id IS NOT DISTINCT FROM $4
               AND ($5::uuid IS NULL OR binding.id>$5)
               AND NOT EXISTS (
                   SELECT 1 FROM native_mcp_brokers AS broker
                   WHERE broker.company_id=binding.company_id AND broker.workflow_binding_id=binding.id
               )
               AND EXISTS (
                   SELECT 1 FROM workflow_definitions AS definition
                   WHERE definition.company_id=version.company_id AND definition.id=version.workflow_id
                     AND NOT definition.archived
               )
               AND EXISTS (
                   SELECT 1 FROM workflow_version_mcp_selections AS selection
                   WHERE selection.company_id=revision.company_id AND selection.version_id=revision.version_id
                     AND selection.tool_name=$6 AND selection.google_evidence->'authorization'=$8::jsonb
               )
               AND (NOT $9::bool OR NOT EXISTS (
                   SELECT 1 FROM workflow_version_mcp_selections AS calendar
                   WHERE calendar.company_id=revision.company_id AND calendar.version_id=revision.version_id
                     AND calendar.google_evidence#>>'{{authorization,destination}}'=$10
               ))
             ORDER BY binding.id LIMIT $7"
        ))
        .bind(company.as_uuid())
        .bind(address.channel_id)
        .bind(address.principal_id)
        .bind(address.thread_id)
        .bind(page.after)
        .bind(tool.as_str())
        .bind(page.size + 1)
        .bind(authorization)
        .bind(gmail)
        .bind(CALENDAR_MCP_ENDPOINT)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .map(binding_summary)
        .collect::<AppResult<Vec<_>>>()?;
        Ok(paged(rows, page.size))
    }

    async fn binding_summary(
        &self,
        company: CompanyId,
        binding: WorkflowBindingId,
    ) -> AppResult<Option<BindingSummary>> {
        sqlx::query_as::<_, BindingRow>(&format!(
            "SELECT {BINDING_COLUMNS} {BINDING_FROM} WHERE binding.company_id = $1 AND binding.id = $2 AND NOT EXISTS(SELECT 1 FROM native_mcp_brokers AS broker WHERE broker.company_id=binding.company_id AND broker.workflow_binding_id=binding.id)"
        ))
        .bind(company.as_uuid())
        .bind(binding.as_uuid())
        .fetch_optional(self.pool())
        .await?
        .map(binding_summary)
        .transpose()
    }

    async fn list_runs(
        &self,
        company: CompanyId,
        filter: &RunFilter,
        page: PageRequest,
    ) -> AppResult<Page<RunSummary>> {
        let cursor: Option<(DateTime<Utc>, Uuid)> = match page.after {
            None => None,
            Some(after) => Some(
                sqlx::query_as(
                    "SELECT created_at, id FROM workflow_runs \
                     WHERE company_id = $1 AND id = $2 AND meta_financial_scope IS NULL",
                )
                .bind(company.as_uuid())
                .bind(after)
                .fetch_optional(self.pool())
                .await?
                .ok_or_else(stale_cursor)?,
            ),
        };
        let started = Instant::now();
        let rows = run_list_query(company, filter, cursor, page.size + 1)
            .build_query_as::<RunRow>()
            .fetch_all(self.pool())
            .await?;
        let mut rows = rows
            .into_iter()
            .map(run_summary)
            .collect::<AppResult<Vec<_>>>()?;
        super::role_views::populate(self, company, &mut rows).await?;
        warn_if_run_list_is_slow(company, filter, page.size, rows.len(), started.elapsed());
        Ok(paged(rows, page.size))
    }

    async fn run_summary(&self, company: CompanyId, run: RunId) -> AppResult<Option<RunSummary>> {
        let mut summary = sqlx::query_as::<_, RunRow>(&format!(
            "SELECT {RUN_COLUMNS} FROM workflow_runs WHERE company_id = $1 AND id = $2"
        ))
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .fetch_optional(self.pool())
        .await?
        .map(run_summary)
        .transpose()?;
        if let Some(summary) = &mut summary {
            super::role_views::populate(self, company, std::slice::from_mut(summary)).await?;
        }
        Ok(summary)
    }

    async fn run_board_counts(
        &self,
        company: CompanyId,
        scope: &RunBoardScope,
        cutoff: DateTime<Utc>,
    ) -> AppResult<Vec<BoardCount>> {
        board_reads::board_counts_query(company, scope, cutoff)
            .build_query_as::<board_reads::BoardCountRow>()
            .fetch_all(self.pool())
            .await?
            .into_iter()
            .map(|row| {
                Ok(BoardCount {
                    state: RunStateName::parse(&row.state).ok_or_else(invalid)?,
                    target: association_from_columns(association::AssociationColumns {
                        channel_id: row.channel_id,
                        principal_id: row.principal_id,
                        thread_id: None,
                    })?
                    .target(),
                    runs: u64::try_from(row.runs).map_err(|_| invalid())?,
                })
            })
            .collect()
    }

    async fn run_board_cards(
        &self,
        company: CompanyId,
        scope: &RunBoardScope,
        cutoff: DateTime<Utc>,
        visible: &VisibleInboxes,
    ) -> AppResult<Vec<RunSummary>> {
        if visible.is_empty() {
            return Ok(Vec::new());
        }
        let mut rows = board_reads::board_cards_query(company, scope, cutoff, visible)
            .build_query_as::<RunRow>()
            .fetch_all(self.pool())
            .await?
            .into_iter()
            .map(run_summary)
            .collect::<AppResult<Vec<_>>>()?;
        super::role_views::populate(self, company, &mut rows).await?;
        Ok(rows)
    }

    async fn child_rollup(
        &self,
        company: CompanyId,
        parents: &[RunId],
    ) -> AppResult<HashMap<RunId, ChildCounts>> {
        if parents.len() > MAX_ROLLUP_PARENTS {
            return Err(AppError::BadRequest(format!(
                "A child rollup counts at most {MAX_ROLLUP_PARENTS} parent runs"
            )));
        }
        let parents: Vec<Uuid> = parents.iter().map(|run| run.as_uuid()).collect();
        // One grouped read over the parent index (`workflow_run_parents_by_parent`), never one per
        // card. `workflow_run_parents` holds direct links only, so grandchildren stay with their
        // own parent.
        let rows: Vec<ChildStateCount> = sqlx::query_as(
            "SELECT link.parent_run_id, child.state, COUNT(*)::bigint \
               FROM workflow_run_parents AS link \
               JOIN workflow_runs AS child ON child.company_id = link.company_id \
                AND child.id = link.child_run_id \
              WHERE link.company_id = $1 AND link.parent_run_id = ANY($2) \
                AND child.meta_financial_scope IS NULL \
              GROUP BY link.parent_run_id, child.state",
        )
        .bind(company.as_uuid())
        .bind(&parents)
        .fetch_all(self.pool())
        .await?;
        let mut rollup: HashMap<RunId, ChildCounts> = HashMap::new();
        for (parent, state, count) in rows {
            let count = u64::try_from(count).map_err(|_| invalid())?;
            let counts = rollup.entry(RunId::new(parent)).or_default();
            counts.total += count;
            match RunStateName::parse(&state) {
                Some(state) if state.is_open() => counts.open += count,
                Some(RunStateName::Failed) => counts.failed += count,
                Some(_) => {}
                None => return Err(invalid()),
            }
        }
        Ok(rollup)
    }

    async fn run_detail(&self, company: CompanyId, run: RunId) -> AppResult<Option<RunDetail>> {
        let Some(summary) = self.run_summary(company, run).await? else {
            return Ok(None);
        };
        let executions: Vec<(
            Uuid,
            String,
            i64,
            Option<DateTime<Utc>>,
            Option<DateTime<Utc>>,
            Option<String>,
        )> = sqlx::query_as(
            "SELECT id, step_id, activation, activated_at, completed_at, committed_route \
                 FROM workflow_executions WHERE company_id = $1 AND run_id = $2 \
                 ORDER BY activation DESC, id DESC LIMIT $3",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(MAX_LISTED + 1)
        .fetch_all(self.pool())
        .await?;
        let (executions, executions_truncated) = bounded(executions);
        let waits: Vec<(
            Uuid,
            Uuid,
            String,
            String,
            DateTime<Utc>,
            Option<Uuid>,
            Option<Uuid>,
        )> = sqlx::query_as(
            "SELECT wait.id, wait.execution_id, wait.reason, wait.state, wait.deadline, \
                   decision.id, wait.child_run_id \
                 FROM workflow_waits AS wait \
                 LEFT JOIN workflow_decisions AS decision ON decision.company_id = wait.company_id \
                   AND decision.wait_id = wait.id \
                   AND NOT workflow_meta_financial_budget(decision.company_id,decision.run_id) \
                 WHERE wait.company_id = $1 AND wait.run_id = $2 \
                 ORDER BY wait.created_at DESC, wait.id DESC LIMIT $3",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(MAX_LISTED + 1)
        .fetch_all(self.pool())
        .await?;
        let (waits, waits_truncated) = bounded(waits);
        let (actions, actions_truncated) = self.actions(company, run).await?;
        let original = original_rerun_policy(self, company, &summary).await?;
        let (rerun, rerun_target) = run_rerun_mode(self, company, &summary, original).await?;
        Ok(Some(RunDetail {
            google_write: original.is_write,
            rerun: rerun.mode,
            rerun_target,
            rerun_blocked_write: rerun.is_write,
            summary,
            executions: executions
                .into_iter()
                .map(
                    |(execution, step, activation, activated, completed, route)| ExecutionSummary {
                        execution,
                        step,
                        activation,
                        activated_at: activated,
                        completed_at: completed,
                        route,
                    },
                )
                .collect(),
            executions_truncated,
            waits: waits
                .into_iter()
                .map(
                    |(wait, execution, reason, state, deadline, decision, child)| WaitSummary {
                        wait,
                        execution,
                        reason,
                        state,
                        deadline,
                        decision,
                        child_run: child.map(RunId::new),
                    },
                )
                .collect(),
            waits_truncated,
            actions,
            actions_truncated,
        }))
    }

    async fn decision_company(&self, decision: Uuid) -> AppResult<Option<CompanyId>> {
        Ok(sqlx::query_scalar::<_, Uuid>(
            "SELECT company_id FROM workflow_decisions WHERE id=$1
               AND NOT workflow_meta_financial_budget(company_id,run_id)
             UNION SELECT assignment.company_id FROM workflow_escalation_decisions AS assignment
               JOIN workflow_escalation_cases AS escalation
                 ON (escalation.company_id,escalation.id)=(assignment.company_id,assignment.case_id)
               WHERE assignment.id=$1 AND NOT workflow_meta_financial_budget(escalation.company_id,escalation.run_id)",
        )
        .bind(decision)
        .fetch_optional(self.pool())
        .await?
        .map(CompanyId::new))
    }

    async fn run_agents(
        &self,
        company: CompanyId,
        runs: &[RunId],
    ) -> AppResult<std::collections::HashMap<RunId, Vec<String>>> {
        if runs.len() > MAX_ROLLUP_PARENTS {
            return Err(AppError::BadRequest(format!(
                "Read the agents of at most {MAX_ROLLUP_PARENTS} runs at once."
            )));
        }
        let ids: Vec<Uuid> = runs.iter().map(|run| run.as_uuid()).collect();
        // An open step is activated and not completed; its agent is the one its exchange names.
        let rows: Vec<(Uuid, Vec<String>)> = sqlx::query_as(
            "SELECT execution.run_id, array_agg(DISTINCT agent.name ORDER BY agent.name) \
             FROM workflow_executions AS execution \
             JOIN agent_history_exchanges AS exchange ON exchange.company_id = execution.company_id \
              AND exchange.run_id = execution.run_id AND exchange.execution_id = execution.id \
             JOIN agents AS agent ON agent.company_id = exchange.company_id AND agent.id = exchange.agent_id \
             JOIN workflow_runs AS run ON run.company_id = execution.company_id AND run.id = execution.run_id \
             WHERE execution.company_id = $1 AND execution.run_id = ANY($2) \
               AND run.meta_financial_scope IS NULL \
               AND execution.activated_at IS NOT NULL AND execution.completed_at IS NULL \
             GROUP BY execution.run_id",
        )
        .bind(company.as_uuid())
        .bind(&ids)
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(run, names)| (RunId::new(run), names))
            .collect())
    }

    async fn channel_activity(
        &self,
        company: CompanyId,
        channels: &[Uuid],
        after: Option<ActivityPosition>,
        limit: usize,
    ) -> AppResult<Vec<ActivityEvent>> {
        let rows: Vec<(Uuid, i64, String, DateTime<Utc>, Uuid, Uuid, Option<String>)> =
            // Unprepared, so every read is planned with its own desks: a cached generic plan cannot
            // tell a busy department (walk `workflow_run_events_newest`) from a quiet desk (read
            // its runs first), and reads a busy one's whole history.
            sqlx::query_as(CHANNEL_ACTIVITY_SQL)
                .persistent(false)
                .bind(company.as_uuid())
                .bind(channels)
                .bind(after.map(|position| position.at))
                .bind(after.map_or(Uuid::nil(), |position| position.run))
                .bind(after.map_or(0, |position| position.sequence))
                .bind(i64::try_from(limit).unwrap_or(i64::MAX))
                .fetch_all(self.pool())
                .await?;
        Ok(rows
            .into_iter()
            .map(
                |(run, sequence, kind, at, workflow, channel, actor)| ActivityEvent {
                    run: RunId::new(run),
                    sequence,
                    kind,
                    at,
                    workflow: WorkflowId::new(workflow),
                    channel,
                    actor,
                },
            )
            .collect())
    }
}

/// A department's Activity page (`WorkflowReads::channel_activity`): the newest run events on the
/// given desks, after the (time, run, sequence) cursor in `$3..$5` when `$3` is set. Named so
/// `scripts/tests/run-list-query-plan.py` measures this exact statement.
pub(crate) const CHANNEL_ACTIVITY_SQL: &str = "SELECT event.run_id, event.sequence, event.event_kind, event.created_at, \
        run.workflow_id, run.channel_id, account.username::text \
 FROM workflow_run_events AS event \
 JOIN workflow_runs AS run ON run.company_id = event.company_id AND run.id = event.run_id \
 LEFT JOIN users AS account ON account.id = event.actor_id \
 WHERE event.company_id = $1 AND run.channel_id = ANY($2) AND run.meta_financial_scope IS NULL \
   AND ($3::timestamptz IS NULL \
        OR (event.created_at, event.run_id, event.sequence) < ($3, $4, $5)) \
 ORDER BY event.created_at DESC, event.run_id DESC, event.sequence DESC \
 LIMIT $6";

#[derive(sqlx::FromRow)]
struct ActionRow {
    id: Uuid,
    execution_id: Uuid,
    invocation_id: Uuid,
    argument_digest: String,
    provider_key: Option<String>,
    effect_kind: String,
    attempt_number: i32,
    created_at: DateTime<Utc>,
    has_receipt: bool,
}

impl PostgresPersistence {
    /// The run's newest remote and message dispatches (P08-D3 §D3.4): the evidence-conflict
    /// check once per distinct execution, and message destinations in one read.
    async fn actions(
        &self,
        company: CompanyId,
        run: RunId,
    ) -> AppResult<(Vec<ActionSummary>, bool)> {
        let rows: Vec<ActionRow> = sqlx::query_as(
            "SELECT dispatch.id, dispatch.execution_id, dispatch.invocation_id, \
                    dispatch.argument_digest, dispatch.effect_kind, dispatch.attempt_number, \
                    dispatch.created_at, dispatch.provider_key, \
                    EXISTS(SELECT 1 FROM workflow_action_receipts AS receipt \
                           WHERE receipt.company_id = dispatch.company_id \
                             AND receipt.invocation_id = dispatch.invocation_id) AS has_receipt \
               FROM workflow_action_dispatches AS dispatch \
              WHERE dispatch.company_id = $1 AND dispatch.run_id = $2 \
                AND dispatch.effect_kind IN ('remote', 'message') \
              ORDER BY dispatch.created_at DESC, dispatch.id DESC LIMIT $3",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(MAX_LISTED + 1)
        .fetch_all(self.pool())
        .await?;
        let (rows, truncated) = bounded(rows);
        let executions = rows
            .iter()
            .map(|row| row.execution_id)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let conflicted: std::collections::HashMap<Uuid, bool> = sqlx::query_as(
            "SELECT execution, workflow_action_has_evidence_conflict($1, execution) \
               FROM unnest($2::uuid[]) AS execution",
        )
        .bind(company.as_uuid())
        .bind(&executions)
        .fetch_all(self.pool())
        .await?
        .into_iter()
        .collect();
        let messages = rows
            .iter()
            .filter(|row| row.effect_kind == "message")
            .map(|row| row.invocation_id)
            .collect::<Vec<_>>();
        let mut destinations: std::collections::HashMap<Uuid, Vec<DestinationSummary>> =
            std::collections::HashMap::new();
        if !messages.is_empty() {
            let rows: Vec<(Uuid, i16, Uuid, String, i64)> = sqlx::query_as(
                "SELECT target.invocation_id, target.ordinal, delivery.id, delivery.status, \
                        (SELECT count(*) FROM message_delivery_parts AS part \
                          WHERE part.delivery_id = delivery.id) \
                   FROM workflow_message_destinations AS target \
                   JOIN message_deliveries AS delivery \
                     ON delivery.company_id = target.company_id AND delivery.id = target.delivery_id \
                  WHERE target.company_id = $1 AND target.run_id = $2 \
                    AND target.invocation_id = ANY($3) \
                  ORDER BY target.invocation_id, target.ordinal",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .bind(&messages)
            .fetch_all(self.pool())
            .await?;
            for (invocation, ordinal, delivery, status, parts) in rows {
                destinations
                    .entry(invocation)
                    .or_default()
                    .push(DestinationSummary {
                        ordinal,
                        delivery,
                        status,
                        parts,
                    });
            }
        }
        let actions = rows
            .into_iter()
            .map(|row| ActionSummary {
                marker: row.id,
                execution: row.execution_id,
                invocation: row.invocation_id,
                argument_digest: row.argument_digest,
                provider_key: row.provider_key,
                destinations: destinations.remove(&row.invocation_id).unwrap_or_default(),
                effect_kind: row.effect_kind,
                attempt: row.attempt_number,
                created_at: row.created_at,
                has_receipt: row.has_receipt,
                evidence_conflict: conflicted.get(&row.execution_id).copied().unwrap_or(false),
            })
            .collect();
        Ok((actions, truncated))
    }
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
