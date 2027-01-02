//! [`BlueprintReads`] (plan 10, 01C.1): one `REPEATABLE READ, READ ONLY` transaction, one batch
//! read per table keyed by `= ANY($ids)`, never a query per unit. Each read is bounded one past
//! the document's bound so export refuses an over-bound subtree instead of reading it whole.
use std::collections::HashMap;

use async_trait::async_trait;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PostgresPersistence;
use super::channel::{CHANNEL_SELECT, ChannelDb};
use super::department::{DEPARTMENT_COLUMNS, DepartmentDb};
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::document::BudgetPeriod;
use crate::application::blueprint::parse::{
    MAX_AGENTS, MAX_CHANNELS, MAX_OMITTED, MAX_SKILLS, MAX_UNIT_MEMBERS, MAX_UNITS,
};
use crate::application::ports::blueprint::{
    AgentRecord, AgentSkillRow, ArchivedUnit, BindingRecord, BlueprintReads, BudgetRecord,
    ChannelRecord, HttpConnectionSummary, LiveBindingForm, ModelConnectionRecord, PlanBinding,
    PlanInputs, PlanNames, PrincipalRecord, RoleRecord, SkillRecord, UnitRecord, UnitState,
};
use crate::domain::local_agents::LocalPermissions;
use crate::domain::workflow::{CompanyId, TypeName};
use crate::entities::access_level::AccessLevel;
use crate::entities::agent_capability::{AgentBuiltinTool, AgentId, AgentToolAlias};
use crate::entities::channel::{Channel, ChannelKind};
use crate::entities::department::{Department, DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{
    DepartmentSlug, HttpConnectionSlug, McpConnectionSlug, ModelName, ModelProvider, PrincipalSlug,
    SkillSlug,
};

pub(super) fn malformed(what: &str) -> AppError {
    AppError::Internal(format!("Invalid stored {what} for a blueprint export"))
}

/// One past a bound, as a query limit.
pub(super) fn past(bound: usize) -> i64 {
    bound as i64 + 1
}

#[async_trait]
impl BlueprintReads for PostgresPersistence {
    async fn unit_state(
        &self,
        company: CompanyId,
        unit: DepartmentId,
        catalogue: &crate::application::workflow::templates::TemplateCatalogue,
    ) -> AppResult<UnitState> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let state = read(
            &mut tx,
            company.as_uuid(),
            unit,
            catalogue,
            PrincipalProjection::PortableStandIns,
        )
        .await?;
        tx.commit().await?;
        Ok(state)
    }

    async fn applications(
        &self,
        company: CompanyId,
        unit: DepartmentId,
    ) -> AppResult<Vec<crate::application::ports::blueprint::AppliedDocument>> {
        super::blueprint_apply::applications(&self.pool, company, unit).await
    }

    async fn plan_inputs(
        &self,
        company: CompanyId,
        target: DepartmentId,
        names: &PlanNames,
        actor: Uuid,
        deployment: &crate::application::blueprint::BlueprintDeployment,
    ) -> AppResult<PlanInputs> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let scope = super::blueprint_plan::Scope {
            company: company.as_uuid(),
            target,
            actor,
            catalogue: &deployment.catalogue,
            refused_kinds: deployment.refused_kinds,
            agent_origin: false,
            setup: false,
        };
        let inputs = super::blueprint_plan::read(&mut tx, &scope, names).await?;
        tx.commit().await?;
        Ok(inputs)
    }
}

#[derive(Clone, Copy)]
pub(super) enum PrincipalProjection {
    ConfiguredAddresses,
    PortableStandIns,
}

/// The export read on `db`: the caller chooses the snapshot (the action path reads on its own
/// transaction, under the company row it holds).
pub(super) async fn read(
    db: &mut PgConnection,
    company: Uuid,
    target: DepartmentId,
    catalogue: &crate::application::workflow::templates::TemplateCatalogue,
    principals: PrincipalProjection,
) -> AppResult<UnitState> {
    let departments = units(db, company, target).await?;
    let Some(first) = departments.first() else {
        return Err(crate::use_cases::department::department_not_found());
    };
    if first.is_archived() {
        return Ok(UnitState {
            units: vec![bare(first.clone())],
            archived: Vec::new(),
            principals: Vec::new(),
            agents: Vec::new(),
            skills: Vec::new(),
            channels: Vec::new(),
            bindings: Vec::new(),
            schedules: Vec::new(),
            webhooks: Vec::new(),
            watchers: Vec::new(),
            procedures: Vec::new(),
            http_connection_operations: Vec::new(),
        });
    }
    let ids: Vec<Uuid> = departments.iter().map(|unit| unit.id.as_uuid()).collect();
    let roots: Vec<Uuid> = departments
        .iter()
        .filter(|unit| unit.is_root)
        .map(|unit| unit.id.as_uuid())
        .collect();
    let mut records: Vec<UnitRecord> = departments.into_iter().map(bare).collect();
    let index: HashMap<Uuid, usize> = records
        .iter()
        .enumerate()
        .map(|(position, record)| (record.department.id.as_uuid(), position))
        .collect();
    let at = |unit: Uuid| {
        index
            .get(&unit)
            .copied()
            .ok_or_else(|| malformed("unit reference"))
    };

    let archived = archived_children(db, company, &ids).await?;
    for row in budgets(db, company, &ids).await? {
        records[at(row.0)?].budgets.push(row.1);
    }
    for (unit, rule) in requests(db, company, &ids).await? {
        records[at(unit)?].requests.push(rule);
    }
    for (unit, role) in roles(db, company, &ids, MAX_UNIT_MEMBERS).await? {
        records[at(unit)?].roles.push(role);
    }
    for (unit, principal) in members(db, company, &ids, &roots, MAX_UNIT_MEMBERS).await? {
        records[at(unit)?].members.push(principal);
    }
    for (unit, desk) in own_desks(db, company, &ids).await? {
        records[at(unit)?].own_desk = Some(desk);
    }
    for (unit, slug) in mcp_connections(db, company, &ids).await? {
        records[at(unit)?].mcp_connections.push(slug);
    }
    for (unit, connection) in http_connections(db, company, &ids).await? {
        records[at(unit)?].http_connections.push(connection);
    }
    for (unit, connection) in model_connections(db, company, &ids).await? {
        records[at(unit)?].model_connections.push(connection);
    }
    for (unit, count) in knowledge_counts(db, company, &ids).await? {
        records[at(unit)?].knowledge_documents = count;
    }

    let agents = agents(db, company, AgentScope::MembersOf(&ids), MAX_AGENTS)
        .await?
        .into_iter()
        .map(|(agent, skills)| {
            if skills
                .iter()
                .any(|skill| skill.access_level != AccessLevel::PUBLIC)
            {
                return Err(AppError::Forbidden(
                    "Blueprints require public skill revisions.".into(),
                ));
            }
            Ok(agent)
        })
        .collect::<AppResult<Vec<_>>>()?;
    let skills = skills(db, company, SkillScope::OwnedBy(&ids), MAX_SKILLS)
        .await?
        .into_iter()
        .map(|(_, skill)| skill)
        .collect();
    let channels = channels(db, company, ChannelScope::OwnedBy(&ids), MAX_CHANNELS).await?;
    let desks: Vec<Uuid> = channels
        .iter()
        .filter(|record| record.channel.kind == ChannelKind::Desk)
        .map(|record| record.channel.id)
        .collect();
    let bindings = super::blueprint_bindings::desk_bindings(db, company, &desks, catalogue).await?;
    let schedules = super::blueprint_bindings::desk_schedules(db, company, &desks).await?;
    let webhooks = super::blueprint_bindings::desk_webhooks(db, company, &desks).await?;
    let watchers = super::blueprint_bindings::desk_watchers(db, company, &desks).await?;
    let procedures = super::blueprint_bindings::unit_procedures(db, company, &ids).await?;
    let http_connection_operations =
        http_connection_operations_for_units(db, company, &ids).await?;

    let principals = addresses(
        db,
        company,
        &referenced(&records, &channels, &bindings),
        principals,
    )
    .await?;

    Ok(UnitState {
        units: records,
        archived,
        principals,
        agents,
        skills,
        channels,
        bindings,
        schedules,
        webhooks,
        watchers,
        procedures,
        http_connection_operations,
    })
}

async fn http_connection_operations_for_units(
    db: &mut PgConnection,
    company: Uuid,
    units: &[Uuid],
) -> AppResult<Vec<crate::application::ports::blueprint::HttpConnectionOperationRecord>> {
    use crate::application::blueprint::document::HttpConnectionOperationSpec;
    use crate::application::ports::blueprint::HttpConnectionOperationRecord;
    let rows = sqlx::query(
        "SELECT connection.unit_id, connection.id AS connection_id, connection.slug, connection.origin, \
                op.operation_slug, op.display_name, op.description, op.method, op.path_template, \
                op.protocol, op.input_schema, op.output_schema, op.read_only, op.requires_approval \
           FROM http_connection_operations AS op \
           JOIN workflow_http_connections AS connection \
             ON connection.company_id = op.company_id \
            AND connection.id = op.http_connection_id \
          WHERE op.company_id = $1 AND connection.unit_id = ANY($2) \
            AND op.revoked_at IS NULL \
          ORDER BY connection.slug, op.operation_slug \
          LIMIT 513",
    )
    .bind(company)
    .bind(units)
    .fetch_all(&mut *db)
    .await?;
    if rows.len() > 512 {
        return Err(crate::application::blueprint::parse::too_large(
            "the subtree holds more than 512 generated HTTP operations; a document carries at most 512",
        ));
    }
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let unit_id: Uuid = row.try_get("unit_id")?;
        let connection_id: Uuid = row.try_get("connection_id")?;
        let slug: String = row.try_get("slug")?;
        let origin: String = row.try_get("origin")?;
        let operation_slug: String = row.try_get("operation_slug")?;
        out.push(HttpConnectionOperationRecord {
            unit: DepartmentId::new(unit_id),
            connection_id,
            spec: HttpConnectionOperationSpec {
                connection: HttpConnectionSlug::from(slug),
                origin,
                operation_slug: TypeName::parse(operation_slug)
                    .map_err(|_| malformed("http operation slug"))?,
                display_name: row.try_get("display_name")?,
                description: row.try_get("description")?,
                method: row.try_get("method")?,
                path_template: row.try_get("path_template")?,
                protocol: row.try_get("protocol")?,
                input_schema: row.try_get("input_schema")?,
                output_schema: row.try_get("output_schema")?,
                read_only: row.try_get("read_only")?,
                requires_approval: row.try_get("requires_approval")?,
            },
        });
    }
    Ok(out)
}

/// Every principal a unit, role, room roster or desk binding names, once.
fn referenced(
    records: &[UnitRecord],
    channels: &[ChannelRecord],
    bindings: &[PlanBinding],
) -> Vec<Uuid> {
    let mut referenced: Vec<Uuid> = records
        .iter()
        .flat_map(|record| {
            record
                .members
                .iter()
                .chain(record.roles.iter().map(|role| &role.principal))
                .map(|principal| principal.as_uuid())
        })
        .chain(
            channels
                .iter()
                .flat_map(|channel| channel.roster.iter().map(|principal| principal.as_uuid())),
        )
        .chain(bindings.iter().flat_map(|binding| {
            let agent = match &binding.form {
                LiveBindingForm::Responder { agent, .. }
                | LiveBindingForm::EditedResponder { agent } => Some(agent.as_uuid()),
                LiveBindingForm::Template { .. } | LiveBindingForm::Procedure => None,
            };
            agent.into_iter().chain([binding.run_as.as_uuid()])
        }))
        .collect();
    referenced.sort_unstable();
    referenced.dedup();
    referenced
}

fn bare(department: Department) -> UnitRecord {
    UnitRecord {
        department,
        budgets: Vec::new(),
        requests: Vec::new(),
        roles: Vec::new(),
        members: Vec::new(),
        own_desk: None,
        mcp_connections: Vec::new(),
        http_connections: Vec::new(),
        model_connections: Vec::new(),
        knowledge_documents: 0,
    }
}

/// The target, then its active descendants, at most one past the unit bound. Recursion stops at an
/// archived unit, whose subtree is archived with it.
async fn units(
    db: &mut PgConnection,
    company: Uuid,
    target: DepartmentId,
) -> AppResult<Vec<Department>> {
    let query = format!(
        "WITH RECURSIVE tree(id, depth) AS ( \
             SELECT id, 0 FROM departments WHERE company_id = $1 AND id = $2 \
             UNION ALL \
             SELECT child.id, tree.depth + 1 FROM departments AS child \
             JOIN tree ON child.parent_id = tree.id \
             WHERE child.company_id = $1 AND child.archived_at IS NULL \
         ) \
         SELECT {DEPARTMENT_COLUMNS} FROM tree \
         JOIN departments AS department ON department.company_id = $1 AND department.id = tree.id \
         ORDER BY tree.depth, department.slug LIMIT $3"
    );
    let rows: Vec<DepartmentDb> = sqlx::query_as(&query)
        .bind(company)
        .bind(target.as_uuid())
        .bind(past(MAX_UNITS))
        .fetch_all(&mut *db)
        .await?;
    rows.into_iter().map(Department::try_from).collect()
}

async fn archived_children(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<ArchivedUnit>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT parent_id, slug::text FROM departments \
         WHERE company_id = $1 AND parent_id = ANY($2) AND archived_at IS NOT NULL \
         ORDER BY slug LIMIT $3",
    )
    .bind(company)
    .bind(ids)
    .bind(past(MAX_OMITTED))
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(parent, slug)| ArchivedUnit {
            parent: DepartmentId::new(parent),
            slug: DepartmentSlug::from(slug),
        })
        .collect())
}

/// The request rules of `ids` (plan 11 D1.8), each with its asking unit's slug.
pub(super) async fn requests(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, crate::application::ports::blueprint::RequestRecord)>> {
    let rows: Vec<(Uuid, Uuid, String, i16)> = sqlx::query_as(
        "SELECT rule.asked_unit_id, rule.asking_unit_id, asking.slug::text, rule.max_level::smallint \
         FROM unit_request_rules AS rule \
         JOIN departments AS asking ON asking.company_id = rule.company_id AND asking.id = rule.asking_unit_id \
         WHERE rule.company_id = $1 AND rule.asked_unit_id = ANY($2) \
         ORDER BY rule.asked_unit_id, asking.slug",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(unit, from, slug, level)| {
            Ok((
                unit,
                crate::application::ports::blueprint::RequestRecord {
                    from: DepartmentId::new(from),
                    from_slug: slug.into(),
                    max_level: crate::entities::access_level::AccessLevel::try_from(level)
                        .map_err(|_| malformed("request rule"))?,
                },
            ))
        })
        .collect()
}

pub(super) async fn budgets(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, BudgetRecord)>> {
    let rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT unit_id, period, cap_micros FROM unit_budgets \
         WHERE company_id = $1 AND unit_id = ANY($2) ORDER BY unit_id, period",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(unit, period, cap)| {
            Ok((
                unit,
                BudgetRecord {
                    period: BudgetPeriod::parse(&period).ok_or_else(|| malformed("budget"))?,
                    cap_micros: u64::try_from(cap).map_err(|_| malformed("budget"))?,
                },
            ))
        })
        .collect()
}

/// Lead, reviewers and sponsors; the root's `owner` and `admin` stay outside a document.
pub(super) async fn roles(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
    bound: usize,
) -> AppResult<Vec<(Uuid, RoleRecord)>> {
    let rows: Vec<(Uuid, String, Uuid, bool)> = sqlx::query_as(
        "SELECT department_id, role, principal_id, decider FROM ( \
             SELECT department_id, role, principal_id, decider, \
                    row_number() OVER (PARTITION BY department_id, role ORDER BY principal_id) AS n \
             FROM department_roles \
             WHERE company_id = $1 AND department_id = ANY($2) \
               AND role IN ('lead', 'reviewer', 'sponsor') \
         ) AS ranked WHERE n <= $3 ORDER BY department_id, role, principal_id",
    )
    .bind(company)
    .bind(ids)
    .bind(past(bound))
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|(unit, role, principal, decider)| {
            Ok((
                unit,
                RoleRecord {
                    role: role
                        .parse::<DepartmentRole>()
                        .map_err(|_| malformed("department role"))?,
                    principal: PrincipalId::new(principal),
                    decider,
                },
            ))
        })
        .collect()
}

/// Members per unit, one past `bound`. A root's are its agents only: its people are the
/// company's membership, which a document does not state.
pub(super) async fn members(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
    roots: &[Uuid],
    bound: usize,
) -> AppResult<Vec<(Uuid, PrincipalId)>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT department_id, principal_id FROM ( \
             SELECT member.department_id, member.principal_id, \
                    row_number() OVER (PARTITION BY member.department_id ORDER BY member.principal_id) AS n \
             FROM department_members AS member \
             JOIN principals AS principal \
               ON principal.company_id = member.company_id AND principal.id = member.principal_id \
             WHERE member.company_id = $1 AND member.department_id = ANY($2) \
               AND (principal.kind = 'agent' OR NOT member.department_id = ANY($3)) \
         ) AS ranked WHERE n <= $4 ORDER BY department_id, principal_id",
    )
    .bind(company)
    .bind(ids)
    .bind(roots)
    .bind(past(bound))
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, principal)| (unit, PrincipalId::new(principal)))
        .collect())
}

/// Each unit's own desk, as its `department:{id}` provisioning record names it.
pub(super) async fn own_desks(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, Uuid)>> {
    let keys: Vec<String> = ids
        .iter()
        .map(|id| super::workflow::provisioning::department_desk_key(DepartmentId::new(*id)))
        .collect();
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT command_key, result -> 'channel' ->> 'id' FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key = ANY($2)",
    )
    .bind(company)
    .bind(&keys)
    .fetch_all(&mut *db)
    .await?;
    let by_key: HashMap<&str, Uuid> = keys
        .iter()
        .zip(ids)
        .map(|(key, id)| (key.as_str(), *id))
        .collect();
    rows.into_iter()
        .filter_map(|(key, channel)| Some((by_key.get(key.as_str()).copied()?, channel?)))
        .map(|(unit, channel)| {
            Ok((
                unit,
                channel
                    .parse::<Uuid>()
                    .map_err(|_| malformed("department desk record"))?,
            ))
        })
        .collect()
}

async fn mcp_connections(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, McpConnectionSlug)>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT unit_id, slug FROM company_mcp_connections \
         WHERE company_id = $1 AND unit_id = ANY($2) AND deleted_at IS NULL \
         ORDER BY unit_id, slug LIMIT $3",
    )
    .bind(company)
    .bind(ids)
    .bind(past(MAX_OMITTED))
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, slug)| (unit, McpConnectionSlug::from(slug)))
        .collect())
}

async fn http_connections(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, HttpConnectionSummary)>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT unit_id, slug, origin FROM workflow_http_connections \
         WHERE company_id = $1 AND unit_id = ANY($2) ORDER BY unit_id, slug, id LIMIT $3",
    )
    .bind(company)
    .bind(ids)
    .bind(past(MAX_OMITTED))
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, slug, origin)| {
            (
                unit,
                HttpConnectionSummary {
                    slug: HttpConnectionSlug::from(slug),
                    origin,
                },
            )
        })
        .collect())
}

async fn model_connections(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, ModelConnectionRecord)>> {
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT unit_id, provider, default_for_unit FROM company_model_connections \
         WHERE company_id = $1 AND unit_id = ANY($2) ORDER BY unit_id, provider LIMIT $3",
    )
    .bind(company)
    .bind(ids)
    .bind(past(MAX_OMITTED))
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, provider, default)| {
            (
                unit,
                ModelConnectionRecord {
                    provider: ModelProvider::from(provider),
                    default,
                },
            )
        })
        .collect())
}

async fn knowledge_counts(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<(Uuid, u64)>> {
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT unit_id, count(*) FROM knowledge_documents \
         WHERE company_id = $1 AND unit_id = ANY($2) GROUP BY unit_id",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, count)| (unit, count.max(0) as u64))
        .collect())
}

/// Agents that are members of a unit of the subtree, as the editor writes them.
/// Which agents a read takes.
#[derive(Clone, Copy)]
pub(super) enum AgentScope<'a> {
    /// Members of any of these units.
    MembersOf(&'a [Uuid]),
    /// These principals.
    Principals(&'a [Uuid]),
}

/// Agents with their draft bindings and skills (with each skill's row), at most one past `bound`.
pub(super) async fn agents(
    db: &mut PgConnection,
    company: Uuid,
    scope: AgentScope<'_>,
    bound: usize,
) -> AppResult<Vec<(AgentRecord, Vec<AgentSkillRow>)>> {
    let (filter, ids) = match scope {
        AgentScope::MembersOf(ids) => (
            "EXISTS (SELECT 1 FROM department_members AS member \
                     WHERE member.company_id = $1 AND member.department_id = ANY($2) \
                       AND member.principal_id = principal.id)",
            ids,
        ),
        AgentScope::Principals(ids) => ("principal.id = ANY($2)", ids),
    };
    let rows = sqlx::query(&format!(
        "SELECT agent.id, principal.id AS principal_id, agent.slug::text AS slug, agent.name, \
                agent.description, agent.system_prompt, agent.provider, agent.model, \
                agent.native_permissions, principal.open_to_public \
         FROM principals AS principal \
         JOIN agents AS agent ON agent.company_id = principal.company_id AND agent.id = principal.agent_id \
         WHERE principal.company_id = $1 AND principal.kind = 'agent' AND {filter} \
         ORDER BY agent.slug LIMIT $3"
    ))
    .bind(company)
    .bind(ids)
    .bind(past(bound))
    .fetch_all(&mut *db)
    .await?;
    let mut agents = rows
        .iter()
        .map(agent_record)
        .collect::<AppResult<Vec<_>>>()?;
    let agent_ids: Vec<Uuid> = agents.iter().map(|agent| agent.id.as_uuid()).collect();
    let position: HashMap<Uuid, usize> = agent_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    for (agent, binding) in bindings(db, company, &agent_ids).await? {
        if let Some(index) = position.get(&agent) {
            agents[*index].bindings.push(binding);
        }
    }
    let skills: Vec<(Uuid, String, Uuid, Uuid, i16)> = sqlx::query_as(
        "SELECT assigned.agent_id, revision.slug::text, skill.id, skill.unit_id, revision.access_level::smallint \
         FROM agent_skills AS assigned \
         JOIN skills AS skill ON skill.company_id = assigned.company_id AND skill.id = assigned.skill_id \
         JOIN skill_revisions AS revision ON revision.skill_id = skill.id AND revision.id = skill.current_revision_id \
         WHERE assigned.company_id = $1 AND assigned.agent_id = ANY($2) \
         ORDER BY assigned.agent_id, assigned.position",
    )
    .bind(company)
    .bind(&agent_ids)
    .fetch_all(&mut *db)
    .await?;
    let mut rows: Vec<Vec<AgentSkillRow>> = vec![Vec::new(); agents.len()];
    for (agent, slug, id, unit, access_level) in skills {
        if let Some(index) = position.get(&agent) {
            agents[*index].skills.push(SkillSlug::from(slug));
            rows[*index].push(AgentSkillRow {
                id,
                unit: DepartmentId::new(unit),
                access_level: AccessLevel::try_from(access_level)
                    .map_err(|_| malformed("skill access level"))?,
            });
        }
    }
    Ok(agents.into_iter().zip(rows).collect())
}

/// An agent row, without its bindings and skills.
fn agent_record(row: &sqlx::postgres::PgRow) -> AppResult<AgentRecord> {
    let provider: Option<String> = row.try_get("provider")?;
    let model: Option<String> = row.try_get("model")?;
    let permissions: String = row.try_get("native_permissions")?;
    Ok(AgentRecord {
        id: AgentId::new(row.try_get("id")?),
        principal: PrincipalId::new(row.try_get("principal_id")?),
        slug: PrincipalSlug::from(row.try_get::<String, _>("slug")?),
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        system_prompt: row.try_get("system_prompt")?,
        model: provider
            .zip(model)
            .map(|(provider, model)| (ModelProvider::from(provider), ModelName::from(model))),
        native_permissions: serde_json::from_value::<LocalPermissions>(serde_json::Value::String(
            permissions,
        ))
        .map_err(|_| malformed("agent permissions"))?,
        open_to_public: row.try_get("open_to_public")?,
        bindings: Vec::new(),
        skills: Vec::new(),
    })
}

/// One draft binding as stored.
#[derive(sqlx::FromRow)]
struct BindingRow {
    agent_id: Uuid,
    id: Uuid,
    alias: String,
    kind: String,
    builtin: Option<String>,
    connection_slug: Option<String>,
    mcp_connection_id: Option<Uuid>,
    operation_name: Option<String>,
    reviewed_version: Option<Uuid>,
    remote_name: Option<String>,
    http_slug: Option<String>,
    http_connection_id: Option<Uuid>,
}
#[derive(sqlx::FromRow)]
struct SkillRow {
    id: Uuid,
    unit_id: Uuid,
    slug: String,
    current_revision_id: Uuid,
    access_level: i16,
    name: String,
    description: String,
    instructions: String,
    required_tools: Vec<String>,
    files: i32,
}

#[derive(Clone, Copy)]
pub(super) enum SkillScope<'a> {
    OwnedBy(&'a [Uuid]),
    Slugs(&'a [String]),
}

/// Draft bindings in order (at most 32 per agent by the position check).
async fn bindings(
    db: &mut PgConnection,
    company: Uuid,
    agents: &[Uuid],
) -> AppResult<Vec<(Uuid, BindingRecord)>> {
    let rows: Vec<BindingRow> =
        sqlx::query_as(
            "SELECT assigned.agent_id, binding.id, binding.alias, binding.kind, binding.builtin, \
                    connection.slug AS connection_slug, binding.mcp_connection_id, \
                    binding.operation_name, binding.reviewed_version, binding.remote_name, \
                    http.slug AS http_slug, binding.http_connection_id \
             FROM agent_draft_bindings AS assigned \
             JOIN agent_capability_bindings AS binding \
               ON binding.company_id = assigned.company_id AND binding.id = assigned.binding_id \
             LEFT JOIN company_mcp_connections AS connection \
               ON connection.company_id = binding.company_id AND connection.id = binding.mcp_connection_id \
             LEFT JOIN workflow_http_connections AS http \
               ON http.company_id = binding.company_id AND http.id = binding.http_connection_id \
             WHERE assigned.company_id = $1 AND assigned.agent_id = ANY($2) \
             ORDER BY assigned.agent_id, assigned.position",
        )
        .bind(company)
        .bind(agents)
        .fetch_all(&mut *db)
        .await?;
    rows.into_iter()
        .map(|row| {
            let mcp = || malformed("MCP binding");
            let alias = AgentToolAlias::parse(&row.alias).map_err(|_| malformed("tool alias"))?;
            let binding = match row.kind.as_str() {
                "builtin" => BindingRecord::Builtin {
                    alias,
                    tool: row
                        .builtin
                        .and_then(|tool| {
                            serde_json::from_value::<AgentBuiltinTool>(serde_json::Value::String(
                                tool,
                            ))
                            .ok()
                        })
                        .ok_or_else(|| malformed("built-in binding"))?,
                },
                "mcp" => BindingRecord::Mcp {
                    alias,
                    connection: McpConnectionSlug::from(row.connection_slug.ok_or_else(mcp)?),
                    operation: TypeName::parse(row.operation_name.ok_or_else(mcp)?)
                        .map_err(|_| mcp())?,
                    connection_id: row.mcp_connection_id.ok_or_else(mcp)?,
                    reviewed_version: row.reviewed_version.ok_or_else(mcp)?,
                    remote_name: row.remote_name.ok_or_else(mcp)?,
                },
                "http" => {
                    let http = || malformed("HTTP binding");
                    BindingRecord::Http {
                        alias,
                        connection: HttpConnectionSlug::from(row.http_slug.ok_or_else(http)?),
                        operation: TypeName::parse(row.operation_name.ok_or_else(http)?)
                            .map_err(|_| http())?,
                        connection_id: row.http_connection_id.ok_or_else(http)?,
                    }
                }
                "workflow" => BindingRecord::Workflow {
                    alias,
                    binding: row.id,
                },
                _ => return Err(malformed("binding kind")),
            };
            let agent = row.agent_id;
            Ok((agent, binding))
        })
        .collect()
}

/// Skills with their ids, at most one past `bound`.
pub(super) async fn skills(
    db: &mut PgConnection,
    company: Uuid,
    scope: SkillScope<'_>,
    bound: usize,
) -> AppResult<Vec<(Uuid, SkillRecord)>> {
    let query = |filter: &str| {
        format!(
            "SELECT skill.id, skill.unit_id, skill.slug::text AS slug, skill.current_revision_id, \
                    rev.name, rev.description, rev.instructions, \
                    rev.access_level::smallint AS access_level, \
                    rev.required_tools, jsonb_array_length(rev.files) AS files \
             FROM skills AS skill \
             JOIN skill_revisions AS rev \
               ON rev.skill_id = skill.id AND rev.id = skill.current_revision_id \
             WHERE skill.company_id = $1 AND {filter} ORDER BY skill.slug LIMIT $3"
        )
    };
    let rows: Vec<SkillRow> = match scope {
        SkillScope::OwnedBy(ids) => {
            sqlx::query_as(&query("skill.unit_id = ANY($2)"))
                .bind(company)
                .bind(ids)
                .bind(past(bound))
                .fetch_all(&mut *db)
                .await?
        }
        SkillScope::Slugs(slugs) => {
            sqlx::query_as(&query("skill.slug::text = ANY($2)"))
                .bind(company)
                .bind(slugs)
                .bind(past(bound))
                .fetch_all(&mut *db)
                .await?
        }
    };
    rows.into_iter()
        .map(|row| {
            if row.access_level != 0 {
                return Err(AppError::Forbidden(
                    "Blueprints require public skill revisions.".into(),
                ));
            }
            Ok((
                row.id,
                SkillRecord {
                    unit: DepartmentId::new(row.unit_id),
                    slug: SkillSlug::from(row.slug),
                    current_revision_id: row.current_revision_id,
                    name: row.name,
                    description: row.description,
                    instructions: row.instructions,
                    required_tools: row
                        .required_tools
                        .into_iter()
                        .map(|tool| TypeName::parse(tool).map_err(|_| malformed("required tool")))
                        .collect::<AppResult<_>>()?,
                    files: row.files.max(0) as u64,
                },
            ))
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum ChannelScope<'a> {
    OwnedBy(&'a [Uuid]),
    Ids(&'a [Uuid]),
}

/// Desks and rooms, with each room's roster, at most one past `bound`.
pub(super) async fn channels(
    db: &mut PgConnection,
    company: Uuid,
    scope: ChannelScope<'_>,
    bound: usize,
) -> AppResult<Vec<ChannelRecord>> {
    let (filter, ids) = match scope {
        ChannelScope::OwnedBy(ids) => ("channel.department_id = ANY($2)", ids),
        ChannelScope::Ids(ids) => ("channel.id = ANY($2)", ids),
    };
    let query = format!(
        "{CHANNEL_SELECT} WHERE channel.company_id = $1 AND {filter} ORDER BY channel.id LIMIT $3"
    );
    let rows: Vec<ChannelDb> = sqlx::query_as(&query)
        .bind(company)
        .bind(ids)
        .bind(past(bound))
        .fetch_all(&mut *db)
        .await?;
    let channels: Vec<Channel> = rows
        .into_iter()
        .map(Channel::try_from)
        .collect::<AppResult<_>>()?;
    let rooms: Vec<Uuid> = channels
        .iter()
        .filter(|channel| channel.kind == ChannelKind::Room)
        .map(|channel| channel.id)
        .collect();
    let roster: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT channel_id, principal_id FROM room_members \
         WHERE company_id = $1 AND channel_id = ANY($2) ORDER BY channel_id, principal_id",
    )
    .bind(company)
    .bind(&rooms)
    .fetch_all(&mut *db)
    .await?;
    let mut by_room: HashMap<Uuid, Vec<PrincipalId>> = HashMap::new();
    for (room, principal) in roster {
        by_room
            .entry(room)
            .or_default()
            .push(PrincipalId::new(principal));
    }
    Ok(channels
        .into_iter()
        .map(|channel| ChannelRecord {
            roster: by_room.remove(&channel.id).unwrap_or_default(),
            channel,
        })
        .collect())
}

pub(super) async fn addresses(
    db: &mut PgConnection,
    company: Uuid,
    principals: &[Uuid],
    projection: PrincipalProjection,
) -> AppResult<Vec<PrincipalRecord>> {
    // Match aliases only for the ordinary read of a ready, P03-installed interactive
    // sandbox. A documentary alias has no row in the routing directory.
    let rows: Vec<(Uuid, Option<String>, bool, bool)> = sqlx::query_as(
        "SELECT principal.id, COALESCE(projection.slug,seat.address::text,address.slug::text),
                principal.kind='agent', conflict.slug IS NOT NULL
           FROM principals AS principal
           LEFT JOIN addresses AS address ON address.company_id=principal.company_id
            AND address.target_kind='principal' AND address.principal_id=principal.id
           LEFT JOIN sandbox_standins AS seat ON (seat.company_id,seat.principal_id)=(principal.company_id,principal.id)
           LEFT JOIN sandbox_companies AS lifecycle
             ON $3 AND (lifecycle.company_id,lifecycle.source_company_id)=(seat.company_id,seat.source_company_id)
            AND lifecycle.kind='eval_sandbox' AND lifecycle.status='ready'
           LEFT JOIN sandbox_setup_installs AS setup
             ON (setup.result_company_id,setup.company_id,setup.source_company_id)
                =(lifecycle.company_id,lifecycle.company_id,lifecycle.source_company_id)
            AND setup.kind='eval_sandbox'
           LEFT JOIN LATERAL (
                SELECT 'sandbox-person-' || replace(seat.principal_id::text,'-','') AS slug
                 WHERE setup.company_id IS NOT NULL
           ) AS projection ON true
           LEFT JOIN addresses AS conflict
             ON (conflict.company_id,conflict.slug)=(principal.company_id,projection.slug::citext)
          WHERE principal.company_id=$1 AND principal.id=ANY($2)",
    )
    .bind(company)
    .bind(principals)
    .bind(matches!(projection, PrincipalProjection::PortableStandIns))
    .fetch_all(db)
    .await?;
    let mut found = HashMap::new();
    for (id, slug, agent, occupied) in rows {
        if occupied {
            return Err(AppError::Conflict(
                "blueprint.standin_alias_conflict: A sandbox stand-in's export alias belongs to an existing address"
                    .into(),
            ));
        }
        found.insert(id, (slug, agent));
    }
    Ok(principals
        .iter()
        .map(|principal| {
            let (slug, agent) = found.remove(principal).unwrap_or((None, false));
            PrincipalRecord {
                id: PrincipalId::new(*principal),
                slug: slug.map(PrincipalSlug::from),
                agent,
            }
        })
        .collect())
}
