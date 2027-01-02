//! [`BlueprintReads::plan_inputs`] (plan 10, 02; gate `10B-P02-D1` r3, r2.1 and r3.1): the rows a
//! plan needs, keyed by the document's names, in the caller's `REPEATABLE READ` snapshot. A list
//! is read only when the document states it, in full up to its bound, and over the bound the plan
//! is `blueprint.too_large` — never computed on a cut list. Unnamed entities are not read, so the
//! size of the target's subtree does not bound a plan.
//!
//! [`BlueprintReads::plan_inputs`]: crate::application::ports::blueprint::BlueprintReads::plan_inputs
use std::collections::{BTreeMap, BTreeSet, HashMap};

use sqlx::PgConnection;
use uuid::Uuid;

use super::blueprint::{
    AgentScope, ChannelScope, SkillScope, agents, budgets, channels, malformed, members, own_desks,
    past, requests, roles, skills,
};
use super::department::{DEPARTMENT_COLUMNS, DepartmentDb};
use crate::app_error::AppResult;
use crate::application::blueprint::parse::too_large;
use crate::application::ports::blueprint::{
    AddressRecord, AddressTarget, BindingRecord, CarriedBundle, CarriedProcedure, CarriedSource,
    ChannelRecord, HttpConnectionRecord, MAX_PLAN_AGENT_ROWS, MAX_PLAN_LIST_ROWS,
    McpConnectionRecord, McpOperationRecord, Placement, PlanAgent, PlanInputs, PlanNames,
    PlanProcedure, PlanSkill, PlanUnit, ReadyModel, UnitChain, UnitDefaultModel,
};
use crate::domain::workflow::TypeName;
use crate::entities::access_level::AccessLevel;
use crate::entities::channel::MAX_ROOM_MEMBERS;
use crate::entities::department::{Department, DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{
    HttpConnectionSlug, McpConnectionSlug, ModelName, ModelProvider,
};

/// Units are nested at most this deep (`unit_reaches` walks 8); the chain read stops here.
const MAX_CHAIN_DEPTH: i32 = 16;

/// Whose plan, of what, and how live bindings are classified.
pub(super) struct Scope<'a> {
    pub company: Uuid,
    pub target: DepartmentId,
    pub actor: Uuid,
    pub catalogue: &'a crate::application::workflow::templates::TemplateCatalogue,
    /// The deployment step kinds a carried procedure is compiled refusing (B2).
    pub refused_kinds: &'static [&'static str],
    /// Whether this plan originates from an agent (`Origin::Agent`): adds `local_agent.run` to
    /// agent-only refused kinds and short-circuits carried compile when `allow_agent_procedures`
    /// is false.
    pub agent_origin: bool,
    pub setup: bool,
}

pub(super) async fn read(
    db: &mut PgConnection,
    scope: &Scope<'_>,
    names: &PlanNames,
) -> AppResult<PlanInputs> {
    let (company, target) = (scope.company, scope.target);
    let target_chain = chains(db, company, &[target.as_uuid()]).await?;
    let Some(chain) = target_chain.first() else {
        return Err(crate::use_cases::department::department_not_found());
    };
    let target_rows = departments_by_id(db, company, &chain.chain).await?;

    let unit_slugs: Vec<String> = names
        .units
        .iter()
        .map(|unit| unit.slug.to_string())
        .collect();
    let named = departments_by_slug(db, company, &unit_slugs).await?;
    let mut units = unit_rows(db, company, named, names).await?;
    let addresses = address_rows(db, company, &names.addresses, scope.setup).await?;
    let agents = plan_agents(db, company, &agent_principals(&addresses)).await?;
    let skills = named_skills(db, company, names).await?;
    let channel_ids = channel_ids(&addresses, &units);
    let channels = named_channels(db, company, &channel_ids).await?;
    let desk_learning_modes = desk_learning_modes(db, company, &channel_ids).await?;
    check_rosters(&channels)?;
    let principals = super::blueprint::addresses(
        db,
        company,
        &listed_principals(&units, &channels),
        super::blueprint::PrincipalProjection::ConfiguredAddresses,
    )
    .await?;
    let mcp_connections = mcp_connections(db, company, names, &bound_connections(&agents)).await?;
    let http_connections =
        http_connections(db, company, names, &bound_http_connections(&agents)).await?;
    let models = ready_models(db, company, scope.setup).await?;
    let mut chains_read = chains(
        db,
        company,
        &chain_starts(&units, &agents, &skills, &channels),
    )
    .await?;
    chains_read.extend(target_chain);
    let mut defaults_for: Vec<Uuid> = units
        .iter()
        .map(|unit| unit.department.id.as_uuid())
        .collect();
    defaults_for.push(target.as_uuid());
    let default_models = default_models(db, company, &defaults_for).await?;
    let allow_agent_procedures: bool =
        sqlx::query_scalar("SELECT allow_agent_procedures FROM companies WHERE id = $1")
            .bind(company)
            .fetch_one(&mut *db)
            .await?;
    let workflows = workflows(
        db,
        scope,
        names,
        &units,
        &channels,
        &chains_read,
        allow_agent_procedures,
    )
    .await?;
    // Load ancestor chains for any procedure managing units or invoked existing agent home units
    // not already present in `chains_read` (builder-workflow BW-P02-D1 F4).
    let have_chains: std::collections::HashSet<Uuid> = chains_read
        .iter()
        .map(|entry| entry.unit.as_uuid())
        .collect();
    let mut missing_chain_units: Vec<Uuid> = workflows
        .procedures
        .iter()
        .flat_map(|proc| proc.managing_units.iter().map(|u| u.as_uuid()))
        .chain(workflows.carried.iter().flat_map(|carried| {
            carried
                .compiled
                .as_ref()
                .ok()
                .into_iter()
                .flat_map(|bundle| {
                    bundle
                        .audit
                        .invoked_agents
                        .iter()
                        .filter_map(|invoked| invoked.existing.as_ref().and_then(|e| e.home_unit))
                        .map(|u| u.as_uuid())
                })
        }))
        .filter(|id| !have_chains.contains(id))
        .collect();
    missing_chain_units.sort_unstable();
    missing_chain_units.dedup();
    if !missing_chain_units.is_empty() {
        chains_read.extend(chains(db, company, &missing_chain_units).await?);
    }
    let request_units = request_units(db, company, &names.request_units).await?;
    let actor_level = super::workflow::knowledge::actor_level_on(
        db,
        crate::domain::workflow::CompanyId::new(company),
        Some(scope.actor),
    )
    .await?;

    let http_connection_operations =
        http_connection_operations(db, company, &http_connections, &names.http_operations).await?;

    units.sort_by(|a, b| a.department.slug.cmp(&b.department.slug));
    Ok(PlanInputs {
        target: target_rows,
        units,
        addresses,
        agents,
        skills,
        channels,
        desk_learning_modes,
        managed_learning_procedures: workflows.managed_learning_procedures,
        principals,
        mcp_connections,
        http_connections,
        http_connection_operations,
        models,
        chains: chains_read,
        default_models,
        holders: workflows.holders,
        bindings: workflows.bindings,
        procedures: workflows.procedures,
        managers: workflows.managers,
        actor: workflows.actor,
        actor_level,
        request_units,
        carried: workflows.carried,
        schedules: workflows.schedules,
        webhooks: workflows.webhooks,
        watchers: workflows.watchers,
        company_webhook_slugs: workflows.company_webhook_slugs,
        company_watcher_slugs: workflows.company_watcher_slugs,
        allow_agent_procedures,
        now: workflows.now,
    })
}

/// The desk workflow reads (plan 10 p04): bindings of the named desks, holders and run-as
/// management along every read chain, the named procedures, and the actor's principal.
struct Workflows {
    managed_learning_procedures: BTreeSet<Uuid>,
    holders: Vec<crate::application::ports::blueprint::UnitHolder>,
    bindings: Vec<crate::application::ports::blueprint::PlanBinding>,
    procedures: Vec<crate::application::ports::blueprint::PlanProcedure>,
    managers: Vec<crate::application::ports::blueprint::PersonManagement>,
    actor: Option<crate::entities::transport::PrincipalId>,
    carried: Vec<crate::application::ports::blueprint::CarriedProcedure>,
    schedules: Vec<crate::application::ports::blueprint::PlanSchedule>,
    webhooks: Vec<crate::application::ports::blueprint::PlanWebhookTrigger>,
    watchers: Vec<crate::application::ports::blueprint::PlanChangeWatcher>,
    company_webhook_slugs: std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>,
    company_watcher_slugs: std::collections::BTreeMap<crate::domain::workflow::TriggerSlug, Uuid>,
    now: chrono::DateTime<chrono::Utc>,
}

/// The skills the document names.
async fn named_skills(
    db: &mut PgConnection,
    company: Uuid,
    names: &PlanNames,
) -> AppResult<Vec<PlanSkill>> {
    let skill_slugs: Vec<String> = names.skills.iter().map(ToString::to_string).collect();
    Ok(within(
        skills(
            db,
            company,
            SkillScope::Slugs(&skill_slugs),
            MAX_PLAN_LIST_ROWS,
        )
        .await?,
        "named skills",
    )?
    .into_iter()
    .map(|(id, record)| PlanSkill { id, record })
    .collect())
}

async fn desk_learning_modes(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<BTreeMap<Uuid, crate::entities::learning::LearningMode>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, learning_mode FROM channels
         WHERE company_id = $1 AND id = ANY($2) AND kind = 'desk' AND learning_mode IS NOT NULL",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, mode)| {
        crate::entities::learning::LearningMode::parse(&mode)
            .map(|mode| (id, mode))
            .ok_or_else(|| malformed("a desk learning mode"))
    })
    .collect()
}

/// The desks and rooms the document's addresses and units name.
async fn named_channels(
    db: &mut PgConnection,
    company: Uuid,
    channel_ids: &[Uuid],
) -> AppResult<Vec<ChannelRecord>> {
    within(
        channels(
            db,
            company,
            ChannelScope::Ids(channel_ids),
            MAX_PLAN_LIST_ROWS,
        )
        .await?,
        "named desks and rooms",
    )
}

async fn workflows(
    db: &mut PgConnection,
    scope: &Scope<'_>,
    names: &PlanNames,
    plan_units: &[PlanUnit],
    channels: &[ChannelRecord],
    chains: &[UnitChain],
    allow_agent_procedures: bool,
) -> AppResult<Workflows> {
    use super::blueprint_bindings as bindings;
    let company = scope.company;
    let desks: Vec<Uuid> = channels
        .iter()
        .filter(|record| record.channel.kind == crate::entities::channel::ChannelKind::Desk)
        .map(|record| record.channel.id)
        .collect();
    let mut units: Vec<Uuid> = chains
        .iter()
        .flat_map(|chain| chain.chain.iter().map(|unit| unit.as_uuid()))
        .collect();
    units.sort();
    units.dedup();
    let actor: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND kind = 'person' AND user_id = $2",
    )
    .bind(company)
    .bind(scope.actor)
    .fetch_optional(&mut *db)
    .await?;
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *db)
        .await?;
    let managed_learning_procedures = managed_procedure_ids(db, company, &names.procedures).await?;
    let procedures: Vec<_> = names
        .procedures
        .iter()
        .copied()
        .filter(|id| !managed_learning_procedures.contains(id))
        .collect();
    // Setup can already have published exact carried sources in this transaction. Read
    // those scoped immutable bundles before considering another compilation of their source.
    let setup_publications = if scope.setup {
        Some(bindings::procedures(db, company, &procedures).await?)
    } else {
        None
    };
    let carried = if scope.agent_origin && !allow_agent_procedures {
        Vec::new()
    } else {
        carried_procedures(
            db,
            company,
            names,
            plan_units,
            scope,
            &managed_learning_procedures,
            setup_publications.as_deref().unwrap_or_default(),
        )
        .await?
    };
    Ok(Workflows {
        managed_learning_procedures,
        holders: bindings::holders(db, company, &units).await?,
        bindings: bindings::desk_bindings(db, company, &desks, scope.catalogue).await?,
        procedures: match setup_publications {
            Some(published) => published,
            None => bindings::procedures(db, company, &procedures).await?,
        },
        managers: if scope.setup {
            bindings::setup_managers(db, company, &names.run_as, &units).await?
        } else {
            bindings::managers(db, company, &names.run_as, &units).await?
        },
        actor: actor.map(crate::entities::transport::PrincipalId::new),
        carried,
        schedules: bindings::desk_schedules(db, company, &desks).await?,
        webhooks: bindings::desk_webhooks(db, company, &desks).await?,
        watchers: bindings::desk_watchers(db, company, &desks).await?,
        company_webhook_slugs: bindings::company_webhook_slugs(db, company, &names.webhook_slugs)
            .await?,
        company_watcher_slugs: bindings::company_watcher_slugs(db, company, &names.watcher_slugs)
            .await?,
        now,
    })
}

async fn managed_procedure_ids(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[Uuid],
) -> AppResult<BTreeSet<Uuid>> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    Ok(sqlx::query_scalar(
        "SELECT learning_pass_workflow_id FROM departments
         WHERE company_id = $1 AND learning_pass_workflow_id = ANY($2)",
    )
    .bind(company)
    .bind(ids)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect())
}

/// Each carried procedure compiled as the editor's publication compiles it (B2), assuming the
/// agents the document creates (B2-F2), and checking HTTP/MCP operation reach against the
/// existing definition's managing department or the nearest existing ancestor in `unit_chain`.
async fn carried_procedures(
    db: &mut sqlx::PgConnection,
    company: Uuid,
    names: &PlanNames,
    plan_units: &[PlanUnit],
    scope: &Scope<'_>,
    managed: &BTreeSet<Uuid>,
    setup_publications: &[PlanProcedure],
) -> AppResult<Vec<CarriedProcedure>> {
    let assumed: std::collections::BTreeSet<_> = names
        .agents
        .iter()
        .filter_map(crate::application::agent::AgentKey::parse)
        .collect();
    let ids: Vec<Uuid> = names.carried.iter().map(|source| source.id).collect();
    let existing_managing: HashMap<Uuid, DepartmentId> = if ids.is_empty() {
        HashMap::new()
    } else {
        sqlx::query_as::<_, (Uuid, Uuid)>(
            "SELECT id, managing_department_id FROM workflow_definitions \
             WHERE company_id = $1 AND id = ANY($2)",
        )
        .bind(company)
        .bind(&ids)
        .fetch_all(&mut *db)
        .await?
        .into_iter()
        .map(|(id, unit)| (id, DepartmentId::new(unit)))
        .collect()
    };
    let unit_by_slug: HashMap<&str, DepartmentId> = plan_units
        .iter()
        .map(|unit| (unit.department.slug.as_str(), unit.department.id))
        .collect();
    let mut carried = Vec::with_capacity(names.carried.len());
    for source in names
        .carried
        .iter()
        .filter(|source| !managed.contains(&source.id))
    {
        if let Some(carried_publication) = unchanged_setup_procedure(source, setup_publications) {
            carried.push(carried_publication);
            continue;
        }
        let managing_unit = existing_managing
            .get(&source.id)
            .copied()
            .or_else(|| {
                source
                    .unit_chain
                    .iter()
                    .find_map(|slug| unit_by_slug.get(slug.as_str()).copied())
            })
            .unwrap_or(scope.target);
        let refused = if scope.setup {
            crate::application::workflow::lifecycle::RefusedStepKinds::sandbox_setup(
                scope.refused_kinds,
            )
        } else if scope.agent_origin {
            crate::application::workflow::lifecycle::RefusedStepKinds::for_agent(
                scope.refused_kinds,
            )
        } else {
            crate::application::workflow::lifecycle::RefusedStepKinds::deployment(
                scope.refused_kinds,
            )
        };
        // Boxed: each compiles a workflow, as the editor's publication does.
        carried.push(
            Box::pin(super::workflow::provisioning::carried_procedure_on(
                db,
                crate::domain::workflow::CompanyId::new(company),
                source,
                managing_unit,
                refused,
                &assumed,
            ))
            .await?,
        );
    }
    Ok(carried)
}

fn unchanged_setup_procedure(
    source: &CarriedSource,
    procedures: &[PlanProcedure],
) -> Option<CarriedProcedure> {
    let live = procedures.iter().find(|live| live.id == source.id)?;
    if live.archived || live.agent_owned || live.unpublished_draft {
        return None;
    }
    let published = live.published.as_ref()?;
    if source.title != published.title
        || source.description != published.description
        || source.source != published.source
    {
        return None;
    }
    let mut operations = source.operations.clone();
    operations.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    if published.operations.as_deref() != Some(operations.as_slice()) {
        return None;
    }
    Some(CarriedProcedure {
        id: source.id,
        source: published.source.clone(),
        compiled: Ok(CarriedBundle {
            audit: published.audit.clone()?,
            requirements: published.requirements.clone(),
            resource_requirements: published.resource_requirements.clone(),
            // The planner emits no create/update step for byte-identical published content,
            // so there is no candidate step-skill size to recheck.
            step_skill_bytes: BTreeMap::new(),
        }),
    })
}

fn agent_principals(addresses: &[AddressRecord]) -> Vec<Uuid> {
    addresses
        .iter()
        .filter_map(|address| match address.target {
            AddressTarget::Agent(principal) => Some(principal.as_uuid()),
            _ => None,
        })
        .collect()
}

/// The desks and rooms the document's addresses name, and the named units' own desks.
fn channel_ids(addresses: &[AddressRecord], units: &[PlanUnit]) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = addresses
        .iter()
        .filter_map(|address| match address.target {
            AddressTarget::Channel {
                channel,
                primary: true,
            } => Some(channel),
            _ => None,
        })
        .chain(units.iter().filter_map(|unit| unit.own_desk))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// A room holds at most `MAX_ROOM_MEMBERS` (its owner's cap); a plan never compares a longer one.
fn check_rosters(channels: &[ChannelRecord]) -> AppResult<()> {
    match channels
        .iter()
        .find(|channel| channel.roster.len() > MAX_ROOM_MEMBERS)
    {
        Some(channel) => Err(too_large(format!(
            "the room `{}` has more than {MAX_ROOM_MEMBERS} members",
            channel.channel.slug
        ))),
        None => Ok(()),
    }
}

/// Every principal a read list names, for its address.
fn listed_principals(units: &[PlanUnit], channels: &[ChannelRecord]) -> Vec<Uuid> {
    let mut listed: BTreeSet<Uuid> = BTreeSet::new();
    for unit in units {
        listed.extend(unit.members.iter().flatten().map(|member| member.as_uuid()));
        listed.extend(
            unit.roles
                .iter()
                .flatten()
                .map(|role| role.principal.as_uuid()),
        );
    }
    for channel in channels {
        listed.extend(channel.roster.iter().map(|member| member.as_uuid()));
    }
    listed.into_iter().collect()
}

fn bound_connections(agents: &[PlanAgent]) -> Vec<Uuid> {
    agents
        .iter()
        .flat_map(|agent| &agent.record.bindings)
        .filter_map(|binding| match binding {
            BindingRecord::Mcp { connection_id, .. } => Some(*connection_id),
            _ => None,
        })
        .collect()
}

fn bound_http_connections(agents: &[PlanAgent]) -> Vec<Uuid> {
    agents
        .iter()
        .flat_map(|agent| &agent.record.bindings)
        .filter_map(|binding| match binding {
            BindingRecord::Http { connection_id, .. } => Some(*connection_id),
            _ => None,
        })
        .collect()
}

/// The units whose chains plan needs: named units, placements, and the owners of named skills and
/// channels.
fn chain_starts(
    units: &[PlanUnit],
    agents: &[PlanAgent],
    skills: &[PlanSkill],
    channels: &[ChannelRecord],
) -> Vec<Uuid> {
    let mut starts: BTreeSet<Uuid> = BTreeSet::new();
    starts.extend(units.iter().map(|unit| unit.department.id.as_uuid()));
    starts.extend(agents.iter().flat_map(|agent| {
        agent
            .placements
            .iter()
            .map(|placement| placement.unit.as_uuid())
    }));
    starts.extend(skills.iter().map(|skill| skill.record.unit.as_uuid()));
    starts.extend(
        channels
            .iter()
            .map(|channel| channel.channel.department_id.as_uuid()),
    );
    starts.into_iter().collect()
}

/// Each start unit's chain, itself first, then its ancestors to the root.
async fn chains(
    db: &mut PgConnection,
    company: Uuid,
    starts: &[Uuid],
) -> AppResult<Vec<UnitChain>> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "WITH RECURSIVE chain(start, id, parent_id, depth) AS ( \
             SELECT unit.id, unit.id, unit.parent_id, 0 FROM departments AS unit \
              WHERE unit.company_id = $1 AND unit.id = ANY($2) \
             UNION ALL \
             SELECT chain.start, parent.id, parent.parent_id, chain.depth + 1 FROM chain \
               JOIN departments AS parent ON parent.company_id = $1 AND parent.id = chain.parent_id \
              WHERE chain.depth < $3 \
         ) \
         SELECT start, id FROM chain ORDER BY start, depth",
    )
    .bind(company)
    .bind(starts)
    .bind(MAX_CHAIN_DEPTH)
    .fetch_all(&mut *db)
    .await?;
    let mut chains: Vec<UnitChain> = Vec::new();
    for (start, unit) in rows {
        let start = DepartmentId::new(start);
        match chains.last_mut() {
            Some(chain) if chain.unit == start => chain.chain.push(DepartmentId::new(unit)),
            _ => chains.push(UnitChain {
                unit: start,
                chain: vec![DepartmentId::new(unit)],
            }),
        }
    }
    Ok(chains)
}

/// Departments in the order of `ids`.
async fn departments_by_id(
    db: &mut PgConnection,
    company: Uuid,
    ids: &[DepartmentId],
) -> AppResult<Vec<Department>> {
    let uuids: Vec<Uuid> = ids.iter().map(|id| id.as_uuid()).collect();
    let rows: Vec<DepartmentDb> = sqlx::query_as(&format!(
        "SELECT {DEPARTMENT_COLUMNS} FROM departments AS department \
          WHERE department.company_id = $1 AND department.id = ANY($2)"
    ))
    .bind(company)
    .bind(&uuids)
    .fetch_all(&mut *db)
    .await?;
    let mut by_id: HashMap<DepartmentId, Department> = rows
        .into_iter()
        .map(|row| Department::try_from(row).map(|unit| (unit.id, unit)))
        .collect::<AppResult<_>>()?;
    ids.iter()
        .map(|id| by_id.remove(id).ok_or_else(|| malformed("unit chain")))
        .collect()
}

async fn departments_by_slug(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
) -> AppResult<Vec<Department>> {
    let rows: Vec<DepartmentDb> = sqlx::query_as(&format!(
        "SELECT {DEPARTMENT_COLUMNS} FROM departments AS department \
          WHERE department.company_id = $1 AND department.slug::text = ANY($2)"
    ))
    .bind(company)
    .bind(slugs)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter().map(Department::try_from).collect()
}

/// The existing units request rules name, wherever they are in the company (plan 11 D1.8).
async fn request_units(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[crate::entities::value_objects::DepartmentSlug],
) -> AppResult<Vec<crate::application::ports::blueprint::RequestUnit>> {
    let slugs: Vec<String> = slugs.iter().map(ToString::to_string).collect();
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT id, slug::text, archived_at IS NOT NULL FROM departments \
         WHERE company_id = $1 AND slug::text = ANY($2) ORDER BY slug",
    )
    .bind(company)
    .bind(slugs)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, slug, archived)| crate::application::ports::blueprint::RequestUnit {
                id: DepartmentId::new(id),
                slug: slug.into(),
                archived,
            },
        )
        .collect())
}

/// The named units with budgets and own desk always, members and roles only where stated.
async fn unit_rows(
    db: &mut PgConnection,
    company: Uuid,
    named: Vec<Department>,
    names: &PlanNames,
) -> AppResult<Vec<PlanUnit>> {
    let needs = |unit: &Department| {
        names
            .units
            .iter()
            .find(|needs| needs.slug == unit.slug)
            .map_or((false, false), |needs| (needs.members, needs.roles))
    };
    let archived = |unit: &Department| {
        names
            .units
            .iter()
            .any(|needs| needs.slug == unit.slug && needs.archived)
    };
    let archived_ids: Vec<Uuid> = named
        .iter()
        .filter(|unit| archived(unit))
        .map(|unit| unit.id.as_uuid())
        .collect();
    let ids: Vec<Uuid> = named.iter().map(|unit| unit.id.as_uuid()).collect();
    // A root's members are the company's people and never stated (D1.3), so never read.
    let member_ids: Vec<Uuid> = named
        .iter()
        .filter(|unit| needs(unit).0 && !unit.is_root)
        .map(|unit| unit.id.as_uuid())
        .collect();
    let role_ids: Vec<Uuid> = named
        .iter()
        .filter(|unit| needs(unit).1)
        .map(|unit| unit.id.as_uuid())
        .collect();
    let mut units: Vec<PlanUnit> = named
        .into_iter()
        .map(|department| {
            let (members, roles) = needs(&department);
            PlanUnit {
                members: (members && !department.is_root).then(Vec::new),
                roles: roles.then(Vec::new),
                department,
                budgets: Vec::new(),
                requests: Vec::new(),
                own_desk: None,
                contents: None,
            }
        })
        .collect();
    let index: HashMap<Uuid, usize> = units
        .iter()
        .enumerate()
        .map(|(position, unit)| (unit.department.id.as_uuid(), position))
        .collect();
    let at = |unit: Uuid| {
        index
            .get(&unit)
            .copied()
            .ok_or_else(|| malformed("unit reference"))
    };
    for (unit, budget) in budgets(db, company, &ids).await? {
        units[at(unit)?].budgets.push(budget);
    }
    for (unit, rule) in requests(db, company, &ids).await? {
        units[at(unit)?].requests.push(rule);
    }
    for (unit, desk) in own_desks(db, company, &ids).await? {
        units[at(unit)?].own_desk = Some(desk);
    }
    for (unit, member) in members(db, company, &member_ids, &[], MAX_PLAN_LIST_ROWS).await? {
        units[at(unit)?]
            .members
            .get_or_insert_with(Vec::new)
            .push(member);
    }
    for (unit, role) in roles(db, company, &role_ids, MAX_PLAN_LIST_ROWS).await? {
        units[at(unit)?]
            .roles
            .get_or_insert_with(Vec::new)
            .push(role);
    }
    for (unit, contents) in archive_contents(db, company, &archived_ids).await? {
        units[at(unit)?].contents = Some(u32::try_from(contents).unwrap_or(u32::MAX));
    }
    check_lists(&units)?;
    Ok(units)
}

/// What archiving each of `units` walks (`department/archive.rs`: `subtree_on`, `desks_of_on`,
/// `placed_principals_on`): its descendant units, the channels and the placed principals of its
/// subtree. Counted, never listed, so a large subtree costs one row per archived unit (D1.9 r7).
async fn archive_contents(
    db: &mut PgConnection,
    company: Uuid,
    units: &[Uuid],
) -> AppResult<Vec<(Uuid, i64)>> {
    if units.is_empty() {
        return Ok(Vec::new());
    }
    // Depth is bounded by the eight-level tree; the walk stops at ten, as the archive's does.
    Ok(sqlx::query_as(
        "WITH RECURSIVE subtree(root, id, depth) AS ( \
             SELECT id, id, 1 FROM departments WHERE company_id = $1 AND id = ANY($2) \
             UNION ALL \
             SELECT subtree.root, child.id, subtree.depth + 1 FROM subtree \
             JOIN departments AS child ON child.company_id = $1 AND child.parent_id = subtree.id \
             WHERE subtree.depth < 10), \
         descendant_count AS (SELECT root, count(*) - 1 AS n FROM subtree GROUP BY root), \
         channel_count AS ( \
             SELECT subtree.root, count(*) AS n FROM subtree \
             JOIN channels AS channel \
               ON channel.company_id = $1 AND channel.department_id = subtree.id \
             GROUP BY subtree.root), \
         placed_count AS ( \
             SELECT subtree.root, count(DISTINCT holding.principal_id) AS n FROM subtree \
             JOIN (SELECT department_id, principal_id FROM department_members \
                    WHERE company_id = $1 \
                   UNION ALL \
                   SELECT department_id, principal_id FROM department_roles \
                    WHERE company_id = $1) AS holding \
               ON holding.department_id = subtree.id \
             GROUP BY subtree.root) \
         SELECT descendant_count.root, descendant_count.n \
                + coalesce(channel_count.n, 0) + coalesce(placed_count.n, 0) \
           FROM descendant_count \
           LEFT JOIN channel_count USING (root) \
           LEFT JOIN placed_count USING (root)",
    )
    .bind(company)
    .bind(units)
    .fetch_all(&mut *db)
    .await?)
}

/// r3.1: a stated list over the plan's list bound refuses the plan; it is never compared cut.
fn check_lists(units: &[PlanUnit]) -> AppResult<()> {
    for unit in units {
        let slug = &unit.department.slug;
        if unit
            .members
            .as_ref()
            .is_some_and(|members| members.len() > MAX_PLAN_LIST_ROWS)
        {
            return Err(too_large(format!(
                "the unit `{slug}` has more than {MAX_PLAN_LIST_ROWS} members to compare"
            )));
        }
        for role in [DepartmentRole::Reviewer, DepartmentRole::Sponsor] {
            let held = unit
                .roles
                .iter()
                .flatten()
                .filter(|held| held.role == role)
                .count();
            if held > MAX_PLAN_LIST_ROWS {
                return Err(too_large(format!(
                    "the unit `{slug}` has more than {MAX_PLAN_LIST_ROWS} {role} holders to compare"
                )));
            }
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct AddressRow {
    slug: String,
    target_kind: String,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    is_primary: bool,
    principal_kind: Option<String>,
}

async fn address_rows(
    db: &mut PgConnection,
    company: Uuid,
    slugs: &[String],
    setup: bool,
) -> AppResult<Vec<AddressRecord>> {
    let rows: Vec<AddressRow> = sqlx::query_as(
        "SELECT address.slug::text AS slug, address.target_kind, address.channel_id, \
                address.principal_id, address.is_primary, principal.kind AS principal_kind \
         FROM addresses AS address \
         LEFT JOIN principals AS principal \
           ON principal.company_id = address.company_id AND principal.id = address.principal_id \
         WHERE address.company_id = $1 AND address.slug::text = ANY($2)
         UNION ALL SELECT seat.address::text,'principal',NULL::uuid,seat.principal_id,true,'standin'
         FROM sandbox_standins AS seat WHERE $3 AND seat.company_id=$1 AND seat.address::text=ANY($2)",
    )
    .bind(company)
    .bind(slugs)
    .bind(setup)
    .fetch_all(&mut *db)
    .await?;
    rows.into_iter()
        .map(|row| {
            let target = match (
                row.target_kind.as_str(),
                row.channel_id,
                row.principal_id,
                row.principal_kind.as_deref(),
            ) {
                ("desk", Some(channel), None, _) => AddressTarget::Channel {
                    channel,
                    primary: row.is_primary,
                },
                ("principal", None, Some(principal), Some("agent")) => {
                    AddressTarget::Agent(PrincipalId::new(principal))
                }
                ("principal", None, Some(principal), Some(_)) => {
                    AddressTarget::Person(PrincipalId::new(principal))
                }
                _ => return Err(malformed("address")),
            };
            Ok(AddressRecord {
                slug: row.slug,
                target,
            })
        })
        .collect()
}

/// `rows`, read at most one past `MAX_PLAN_LIST_ROWS`, unless that one is there: a plan never
/// compares a cut list.
fn within<T>(rows: Vec<T>, what: &str) -> AppResult<Vec<T>> {
    if rows.len() > MAX_PLAN_LIST_ROWS {
        return Err(too_large(format!(
            "more than {MAX_PLAN_LIST_ROWS} {what} to compare"
        )));
    }
    Ok(rows)
}

/// The named agents with every placement (members and role holdings).
async fn plan_agents(
    db: &mut PgConnection,
    company: Uuid,
    principals: &[Uuid],
) -> AppResult<Vec<PlanAgent>> {
    let read = within(
        agents(
            db,
            company,
            AgentScope::Principals(principals),
            MAX_PLAN_LIST_ROWS,
        )
        .await?,
        "named agents",
    )?;
    let ids: Vec<Uuid> = read
        .iter()
        .map(|(agent, _)| agent.principal.as_uuid())
        .collect();
    let rows: Vec<(Uuid, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT principal_id, department_id, role FROM ( \
             SELECT principal_id, department_id, role, \
                    row_number() OVER (PARTITION BY principal_id ORDER BY department_id, role) AS n \
             FROM ( \
                 SELECT principal_id, department_id, NULL::text AS role FROM department_members \
                  WHERE company_id = $1 AND principal_id = ANY($2) \
                 UNION ALL \
                 SELECT principal_id, department_id, role FROM department_roles \
                  WHERE company_id = $1 AND principal_id = ANY($2) \
             ) AS placed \
         ) AS ranked WHERE n <= $3 ORDER BY principal_id, department_id, role",
    )
    .bind(company)
    .bind(&ids)
    .bind(past(MAX_PLAN_AGENT_ROWS))
    .fetch_all(&mut *db)
    .await?;
    let mut placements: HashMap<Uuid, Vec<Placement>> = HashMap::new();
    for (principal, unit, role) in rows {
        let role = role
            .map(|role| {
                role.parse::<DepartmentRole>()
                    .map_err(|_| malformed("department role"))
            })
            .transpose()?;
        placements.entry(principal).or_default().push(Placement {
            unit: DepartmentId::new(unit),
            role,
        });
    }
    read.into_iter()
        .map(|(record, skills)| {
            let placements = placements
                .remove(&record.principal.as_uuid())
                .unwrap_or_default();
            if placements.len() > MAX_PLAN_AGENT_ROWS {
                return Err(too_large(format!(
                    "the agent `{}` has more than {MAX_PLAN_AGENT_ROWS} placements",
                    record.slug
                )));
            }
            Ok(PlanAgent {
                record,
                placements,
                skills,
            })
        })
        .collect()
}

/// The named connections and those the named agents' bindings use, that a binding may name now
/// (enabled, not deleted, owned by a unit), with their operations that are not revoked and keep a
/// live grant (`agent_authoring/choices.rs`).
async fn mcp_connections(
    db: &mut PgConnection,
    company: Uuid,
    names: &PlanNames,
    bound: &[Uuid],
) -> AppResult<Vec<McpConnectionRecord>> {
    let slugs: Vec<String> = names
        .mcp_connections
        .iter()
        .map(ToString::to_string)
        .collect();
    let rows: Vec<(Uuid, String, Uuid, i16, bool)> = sqlx::query_as(
        "SELECT connection.id, connection.slug, connection.unit_id, \
                connection.access_level::smallint, \
                (connection.enabled \
                 AND EXISTS(SELECT 1 FROM company_mcp_tool_grants AS grant_row \
                             WHERE grant_row.company_id = connection.company_id \
                               AND grant_row.connection_id = connection.id \
                               AND grant_row.revoked_at IS NULL) \
                 AND (connection.auth_type <> 'bearer' \
                      OR EXISTS(SELECT 1 FROM company_mcp_credentials AS credential \
                                 WHERE credential.company_id = connection.company_id \
                                   AND credential.connection_id = connection.id))) AS ready \
           FROM company_mcp_connections AS connection \
          WHERE connection.company_id = $1 AND connection.enabled AND connection.deleted_at IS NULL \
            AND connection.unit_id IS NOT NULL \
            AND (connection.slug = ANY($2) OR connection.id = ANY($3))",
    )
    .bind(company)
    .bind(&slugs)
    .bind(bound)
    .fetch_all(&mut *db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
    let operations: Vec<(Uuid, String, Uuid, String)> = sqlx::query_as(
        "SELECT operation.connection_id, operation.name, operation.version, \
                operation.snapshot -> 'contract' ->> 'name' \
         FROM workflow_mcp_operations AS operation \
         JOIN company_mcp_tool_grants AS grant_row \
           ON grant_row.company_id = operation.company_id \
          AND grant_row.connection_id = operation.connection_id \
          AND grant_row.tool_name = operation.snapshot -> 'contract' ->> 'name' \
          AND grant_row.revoked_at IS NULL \
         WHERE operation.company_id = $1 AND operation.connection_id = ANY($2) \
           AND operation.revoked_at IS NULL AND operation.name = ANY($3) \
         ORDER BY operation.connection_id, operation.name",
    )
    .bind(company)
    .bind(&ids)
    .bind(&names.mcp_operations)
    .fetch_all(&mut *db)
    .await?;
    let mut by_connection: HashMap<Uuid, Vec<McpOperationRecord>> = HashMap::new();
    for (connection, name, version, remote_name) in operations {
        by_connection
            .entry(connection)
            .or_default()
            .push(McpOperationRecord {
                name: TypeName::parse(name).map_err(|_| malformed("MCP operation"))?,
                version,
                remote_name,
            });
    }
    rows.into_iter()
        .map(|(id, slug, unit, level, ready)| {
            let access_level = crate::entities::access_level::AccessLevel::try_from(level)
                .map_err(|_| malformed("MCP connection access level"))?;
            Ok(McpConnectionRecord {
                id,
                slug: McpConnectionSlug::from(slug),
                unit: DepartmentId::new(unit),
                access_level,
                ready,
                operations: by_connection.remove(&id).unwrap_or_default(),
            })
        })
        .collect()
}

/// The named HTTP connections and those the named agents' bindings use, that a binding may name
/// now (enabled), with their active (non-revoked) registered operations.
async fn http_connections(
    db: &mut PgConnection,
    company: Uuid,
    names: &PlanNames,
    bound: &[Uuid],
) -> AppResult<Vec<HttpConnectionRecord>> {
    if names.http_connections.is_empty() && bound.is_empty() {
        return Ok(Vec::new());
    }
    let slugs: Vec<String> = names
        .http_connections
        .iter()
        .map(ToString::to_string)
        .collect();
    let rows: Vec<(Uuid, String, String, Uuid, i16, bool, bool)> = sqlx::query_as(
        "SELECT connection.id, connection.slug, connection.origin, connection.unit_id, \
                connection.access_level::smallint, connection.enabled, \
                (connection.enabled \
                 AND (NOT (connection.bearer AND connection.integration_grant_id IS NULL) \
                      OR EXISTS(SELECT 1 FROM workflow_http_credentials AS credential \
                                 WHERE credential.company_id = connection.company_id \
                                   AND credential.connection_id = connection.id))) AS ready \
           FROM workflow_http_connections AS connection \
          WHERE connection.company_id = $1 \
            AND (connection.slug = ANY($2) OR connection.id = ANY($3))",
    )
    .bind(company)
    .bind(&slugs)
    .bind(bound)
    .fetch_all(&mut *db)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
    let operations: Vec<(Uuid, String)> = if ids.is_empty() || names.http_operations.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT operation.connection_id, operation.name \
             FROM workflow_http_operations AS operation \
             WHERE operation.company_id = $1 AND operation.connection_id = ANY($2) \
               AND operation.revoked_at IS NULL AND operation.name = ANY($3) \
             ORDER BY operation.connection_id, operation.name",
        )
        .bind(company)
        .bind(&ids)
        .bind(&names.http_operations)
        .fetch_all(&mut *db)
        .await?
    };
    let mut by_connection: HashMap<Uuid, Vec<TypeName>> = HashMap::new();
    for (connection, name) in operations {
        by_connection
            .entry(connection)
            .or_default()
            .push(TypeName::parse(name).map_err(|_| malformed("HTTP operation"))?);
    }
    rows.into_iter()
        .map(|(id, slug, origin, unit, access_level, enabled, ready)| {
            Ok(HttpConnectionRecord {
                id,
                slug: HttpConnectionSlug::from(slug),
                origin,
                unit: DepartmentId::new(unit),
                access_level: AccessLevel::try_from(access_level)
                    .map_err(|_| malformed("HTTP connection access level"))?,
                enabled,
                ready,
                operations: by_connection.remove(&id).unwrap_or_default(),
            })
        })
        .collect()
}

async fn http_connection_operations(
    db: &mut PgConnection,
    company: Uuid,
    connections: &[HttpConnectionRecord],
    operation_names: &[String],
) -> AppResult<Vec<crate::application::ports::blueprint::HttpConnectionOperationRecord>> {
    use crate::application::blueprint::document::HttpConnectionOperationSpec;
    use crate::application::ports::blueprint::HttpConnectionOperationRecord;
    use sqlx::Row;
    if connections.is_empty() || operation_names.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = connections.iter().map(|c| c.id).collect();
    let by_id: HashMap<Uuid, &HttpConnectionRecord> =
        connections.iter().map(|c| (c.id, c)).collect();
    let rows = sqlx::query(
        "SELECT http_connection_id, operation_slug, display_name, description, method, \
                path_template, protocol, input_schema, output_schema, read_only, requires_approval \
           FROM http_connection_operations \
          WHERE company_id = $1 AND http_connection_id = ANY($2) \
            AND operation_slug = ANY($3) AND revoked_at IS NULL \
          ORDER BY http_connection_id, operation_slug",
    )
    .bind(company)
    .bind(&ids)
    .bind(operation_names)
    .fetch_all(&mut *db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let connection_id: Uuid = row.try_get("http_connection_id")?;
        let Some(conn) = by_id.get(&connection_id) else {
            continue;
        };
        let operation_slug: String = row.try_get("operation_slug")?;
        out.push(HttpConnectionOperationRecord {
            unit: conn.unit,
            connection_id,
            spec: HttpConnectionOperationSpec {
                connection: conn.slug.clone(),
                origin: conn.origin.clone(),
                operation_slug: TypeName::parse(operation_slug)
                    .map_err(|_| malformed("HTTP operation slug"))?,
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

/// `ready_models_on` with each connection's unit.
async fn ready_models(
    db: &mut PgConnection,
    company: Uuid,
    setup: bool,
) -> AppResult<Vec<ReadyModel>> {
    let rows: Vec<(String, Vec<String>, Uuid)> = sqlx::query_as(
        "SELECT provider, models, unit_id FROM company_model_connections \
          WHERE company_id = $1 AND (api_key IS NOT NULL OR ($2 AND sandbox_stub)) ORDER BY provider",
    )
    .bind(company)
    .bind(setup)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .flat_map(|(provider, models, unit)| {
            models.into_iter().map(move |model| ReadyModel {
                provider: ModelProvider::from(provider.clone()),
                model: ModelName::from(model),
                unit: DepartmentId::new(unit),
            })
        })
        .collect())
}

async fn default_models(
    db: &mut PgConnection,
    company: Uuid,
    units: &[Uuid],
) -> AppResult<Vec<UnitDefaultModel>> {
    let rows: Vec<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT unit.id, chosen.provider, chosen.model FROM unnest($2::uuid[]) AS unit(id) \
         LEFT JOIN LATERAL unit_default_model($1, unit.id) AS chosen ON true",
    )
    .bind(company)
    .bind(units)
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(unit, provider, model)| UnitDefaultModel {
            unit: DepartmentId::new(unit),
            model: provider
                .zip(model)
                .map(|(provider, model)| (ModelProvider::from(provider), ModelName::from(model))),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_error::AppError;

    /// B1-R1-F3: a list read one past the bound is refused, never compared cut.
    #[test]
    fn sandbox_clone_procedures_planner_reuses_only_exact_publication() {
        use crate::application::ports::blueprint::{ProcedureAuditSummary, PublishedProcedure};

        let id = Uuid::new_v4();
        let source = CarriedSource {
            id,
            unit_chain: Vec::new(),
            title: "Original title".into(),
            description: "Original purpose".into(),
            source: "immutable source bytes".into(),
            operations: Vec::new(),
        };
        let published = PublishedProcedure {
            version: Uuid::new_v4(),
            content_hash: "immutable digest".into(),
            title: source.title.clone(),
            description: source.description.clone(),
            source: source.source.clone(),
            operations: Some(Vec::new()),
            requirements: Vec::new(),
            resource_requirements: Vec::new(),
            audit: Some(ProcedureAuditSummary {
                step_kinds: BTreeSet::from(["data.map".into()]),
                ..ProcedureAuditSummary::default()
            }),
        };
        let mut live = PlanProcedure {
            id,
            archived: false,
            agent_owned: false,
            revision: 1,
            published: Some(published),
            unpublished_draft: false,
            managing_units: Vec::new(),
        };
        let reused = unchanged_setup_procedure(&source, std::slice::from_ref(&live)).unwrap();
        assert_eq!(reused.source, source.source);
        assert_eq!(
            reused.compiled.unwrap().audit.step_kinds,
            BTreeSet::from(["data.map".into()])
        );

        let different_source = CarriedSource {
            source: "edited source bytes".into(),
            ..source.clone()
        };
        assert!(
            unchanged_setup_procedure(&different_source, std::slice::from_ref(&live)).is_none()
        );
        let different_title = CarriedSource {
            title: "Edited title".into(),
            ..source.clone()
        };
        assert!(unchanged_setup_procedure(&different_title, std::slice::from_ref(&live)).is_none());
        live.unpublished_draft = true;
        assert!(unchanged_setup_procedure(&source, std::slice::from_ref(&live)).is_none());
        live.unpublished_draft = false;
        live.published.as_mut().unwrap().operations = None;
        assert!(unchanged_setup_procedure(&source, &[live]).is_none());
    }

    #[test]
    fn blueprint_plan_bound_refuses_a_named_list_read_past_it() {
        assert_eq!(
            within(vec![(); MAX_PLAN_LIST_ROWS], "named agents")
                .unwrap()
                .len(),
            MAX_PLAN_LIST_ROWS
        );
        let past = within(vec![(); MAX_PLAN_LIST_ROWS + 1], "named agents").unwrap_err();
        assert!(
            matches!(&past, AppError::BadRequest(message) if message.starts_with("blueprint.too_large")),
            "{past:?}"
        );
    }
}
