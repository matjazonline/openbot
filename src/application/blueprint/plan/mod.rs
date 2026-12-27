//! Plan (plan 10, 02A–02C; gate `10B-P02-D1` r3): a parsed document and the live rows it names
//! become the ordered operations apply executes, or every reason it cannot be applied. Pure: no
//! `async`, no persistence, no clock.
//!
//! The walk visits the document's units parents first. Each unit's own changes go to the phase
//! they belong to (r2.5 order), so the concatenated phases are the plan. Agents are resolved after
//! the walk, when every placement the plan adds or removes is known, because an owner checks an
//! agent's reach at the moment its operation runs and every later use checks the final reach.
//!
//! A refusal path names a list entry by its slug (`unit.units[lab].agents[helper]`): parse sorts
//! entity and set lists, so an index would point at another entry than the author wrote. Ordered
//! lists, an agent's tools and skills, keep their index.
mod agent_rules;
mod agents;
mod bindings;
mod channels;
pub mod cost;
mod procedures;
mod roles;
mod schedules;
mod triggers;
mod units;

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::canonical;
use super::document::{
    BindingForm, Blueprint, ConnectionRef, GrantSource, PinnedModel, ProcedureOperationTarget,
    UnitSpec,
};
use super::operation::{
    Authority, ChangePlan, LiveDeskSwitch, MAX_PLAN_COST, Origin, PrincipalRef, RefusalCode,
    Refusals, SkillRef, Skipped, Step, UnitRef,
};
use crate::app_error::AppResult;
use crate::application::ports::blueprint::{
    AddressTarget, ChannelRecord, McpConnectionRecord, PlanAgent, PlanInputs, PlanNames, PlanSkill,
    PlanUnit, ReadyModel, UnitNeeds,
};
use crate::entities::department::{Department, DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{DepartmentSlug, PrincipalSlug};

/// Every name `blueprint` defines or references: the key of the plan read.
pub fn names(blueprint: &Blueprint) -> PlanNames {
    let mut names = PlanNames::default();
    let mut ancestors = Vec::new();
    collect(&blueprint.unit, &mut ancestors, &mut names);
    names.addresses.sort();
    names.addresses.dedup();
    names.skills.sort();
    names.skills.dedup();
    names.mcp_connections.sort();
    names.mcp_connections.dedup();
    names.mcp_operations.sort();
    names.mcp_operations.dedup();
    names.http_connections.sort();
    names.http_connections.dedup();
    names.http_operations.sort();
    names.http_operations.dedup();
    names.procedures.sort();
    names.procedures.dedup();
    names.run_as.sort();
    names.run_as.dedup();
    names.request_units.sort();
    names.request_units.dedup();
    names.webhook_slugs.sort();
    names.webhook_slugs.dedup();
    names.watcher_slugs.sort();
    names.watcher_slugs.dedup();
    names
}

fn collect(unit: &UnitSpec, ancestors: &mut Vec<DepartmentSlug>, names: &mut PlanNames) {
    names.request_units.extend(
        unit.requests
            .iter()
            .flatten()
            .map(|request| request.from.clone()),
    );
    names.units.push(UnitNeeds {
        slug: unit.slug.clone(),
        members: unit.members.is_some(),
        roles: unit.roles.is_some(),
        archived: unit.archived == Some(true),
    });
    let addresses = &mut names.addresses;
    addresses.push(unit.slug.to_string());
    let principals = unit
        .members
        .iter()
        .flatten()
        .chain(unit.roles.iter().flat_map(|roles| {
            let lead = roles.lead.iter().filter_map(|holder| holder.0.as_ref());
            let reviewers = roles.reviewers.iter().flatten();
            let sponsors = roles.sponsors.iter().flat_map(|sponsors| {
                let decider = sponsors
                    .decider
                    .iter()
                    .filter_map(|holder| holder.0.as_ref());
                decider.chain(sponsors.informed.iter().flatten())
            });
            lead.chain(reviewers).chain(sponsors)
        }));
    addresses.extend(principals.map(ToString::to_string));
    for desk in unit.desk.iter().chain(&unit.desks) {
        addresses.extend(desk.slug.iter().map(ToString::to_string));
        addresses.extend(desk.aliases.iter().flatten().map(ToString::to_string));
    }
    for room in &unit.rooms {
        addresses.push(room.slug.to_string());
        addresses.extend(room.aliases.iter().flatten().map(ToString::to_string));
        addresses.extend(room.roster.iter().flatten().map(ToString::to_string));
    }
    for binding in unit
        .desk
        .iter()
        .chain(&unit.desks)
        .flat_map(|desk| desk.bindings.iter().flatten())
    {
        if let Some(run_as) = &binding.run_as {
            names.addresses.push(run_as.to_string());
            names.run_as.push(run_as.to_string());
        }
        for webhook in binding.webhooks.iter().flatten() {
            names.webhook_slugs.push(webhook.slug.as_str().to_owned());
        }
        for watcher in binding.watchers.iter().flatten() {
            names.watcher_slugs.push(watcher.slug.as_str().to_owned());
        }
        match binding.form() {
            BindingForm::Responder(responder) => names.addresses.push(responder.agent.to_string()),
            BindingForm::Procedure(procedure) => names.procedures.push(procedure.id),
            BindingForm::Template(_) => {}
        }
        for target in binding.resources.iter().flatten().map(|(_, target)| target) {
            match target {
                ConnectionRef::Http(slug) => names.http_connections.push(slug.clone()),
                ConnectionRef::Mcp(slug) => names.mcp_connections.push(slug.clone()),
            }
        }
    }
    let mut unit_chain = Vec::with_capacity(ancestors.len() + 1);
    unit_chain.push(unit.slug.clone());
    unit_chain.extend(ancestors.iter().rev().cloned());
    for procedure in &unit.procedures {
        names.procedures.push(procedure.id);
        let operations = procedure.operations.clone().unwrap_or_default();
        for operation in &operations {
            match &operation.target {
                ProcedureOperationTarget::Http(http) => {
                    names.http_connections.push(http.connection.clone());
                }
                ProcedureOperationTarget::Mcp(mcp) => {
                    names.mcp_connections.push(mcp.connection.clone());
                }
            }
        }
        names
            .carried
            .push(crate::application::ports::blueprint::CarriedSource {
                id: procedure.id,
                unit_chain: unit_chain.clone(),
                title: procedure.title.clone(),
                description: procedure.description.clone(),
                source: procedure.source.clone(),
                operations,
            });
    }
    names
        .skills
        .extend(unit.skills.iter().map(|skill| skill.slug.clone()));
    for op in &unit.http_operations {
        names.http_connections.push(op.connection.clone());
        names.http_operations.push(op.operation_slug.to_string());
    }
    for agent in &unit.agents {
        names.addresses.push(agent.slug.to_string());
        names.agents.push(agent.slug.to_string());
        names.skills.extend(agent.skills.iter().flatten().cloned());
        for grant in agent.tools.iter().flatten() {
            match &grant.source {
                GrantSource::Mcp(mcp) => {
                    names.mcp_connections.push(mcp.connection.clone());
                    names.mcp_operations.push(mcp.operation.to_string());
                }
                GrantSource::Http(http) => {
                    names.http_connections.push(http.connection.clone());
                    names.http_operations.push(http.operation.to_string());
                }
                GrantSource::Builtin(_) | GrantSource::Existing(_) => {}
            }
        }
    }
    ancestors.push(unit.slug.clone());
    for child in &unit.units {
        collect(child, ancestors, names);
    }
    ancestors.pop();
}

/// 02A.1: the plan of `blueprint` against the live rows in `inputs`, or every refusal (at most
/// [`super::operation::MAX_REFUSALS`]). `Err` is a serialization failure only.
pub fn plan(
    blueprint: &Blueprint,
    inputs: &PlanInputs,
    origin: &Origin,
    catalogue: &crate::application::workflow::templates::TemplateCatalogue,
) -> AppResult<Result<ChangePlan, Refusals>> {
    plan_with_cost(blueprint, inputs, origin, catalogue, MAX_PLAN_COST)
}

/// Full-company setup carries bounded document and extension facts under the existing hold.
/// The 24 reference agents alone have at least 480 weighted steps. Ordinary plans keep their
/// tighter 384 budget. The focused setup budget test checks refusal before writer dispatch.
pub(crate) const MAX_SETUP_PLAN_COST: u32 = 8192;

pub(crate) fn plan_setup(
    blueprint: &Blueprint,
    inputs: &PlanInputs,
    catalogue: &crate::application::workflow::templates::TemplateCatalogue,
    remaining: &mut u32,
) -> AppResult<Result<ChangePlan, Refusals>> {
    let planned = plan_with_cost(blueprint, inputs, &Origin::Person, catalogue, *remaining)?;
    if let Ok(plan) = &planned {
        *remaining -= cost::cost(&plan.steps, inputs);
    }
    Ok(planned)
}

fn plan_with_cost(
    blueprint: &Blueprint,
    inputs: &PlanInputs,
    origin: &Origin,
    catalogue: &crate::application::workflow::templates::TemplateCatalogue,
    max_cost: u32,
) -> AppResult<Result<ChangePlan, Refusals>> {
    let Some(target) = inputs.target.first() else {
        return Err(crate::app_error::AppError::Internal(
            "a plan read returned no target".into(),
        ));
    };
    let mut planner = Planner::new(target, inputs, blueprint, catalogue);
    planner.carry_procedures(&blueprint.unit, origin);
    planner.root(&blueprint.unit);
    planner.check_homes();
    planner.resolve_agents();
    planner.check_roles();
    let Planner {
        mut refusals,
        phases,
        skipped,
        live_desk_switches,
        index,
        ..
    } = planner;
    let steps: Vec<Step> = phases.into_iter().flatten().collect();
    procedures::check_step_skill_bytes(&steps, inputs, &mut refusals);
    match origin {
        Origin::Agent {
            own_unit,
            selected_agents,
        } => agent_rules::check(&steps, inputs, *own_unit, selected_agents, &mut refusals),
        Origin::Person => agent_rules::check_person(&steps, &mut refusals),
    }
    let cost = cost::cost(&steps, inputs);
    if cost > max_cost {
        let advice = if cost::oversized_archive(&steps, inputs) {
            "a unit this large is archived from its own archive action, not by a blueprint"
        } else {
            "apply part of the document first, one unit at a time"
        };
        refusals.push(
            RefusalCode::TooLarge,
            "unit",
            format!(
                "the plan costs {cost} of the {max_cost} one apply holds (about 8 new agents \
                 with desks, or {max_cost} member changes); {advice}"
            ),
        );
    }
    if !refusals.is_empty() {
        return Ok(Err(refusals));
    }
    let document_digest = canonical::document_digest(blueprint)?;
    let plan_digest = canonical::digest_of(&serde_json::json!({
        "format_version": 1,
        "document_digest": document_digest,
        "target": index.target.id.as_uuid(),
        "operations": steps,
    }))?;
    Ok(Ok(ChangePlan {
        steps,
        plan_digest,
        document_digest,
        skipped,
        live_desk_switches,
        agent_origin: matches!(origin, Origin::Agent { .. }),
    }))
}

/// The viewer a preview marks steps for: the units they manage and whether they are the company
/// owner (a role at the root is the owner's alone, gate 10B-P03-D1 r2.1).
pub struct Viewer {
    pub managed: HashSet<DepartmentId>,
    pub owner: bool,
    /// Owner or root admin (never a root lead): e.g. root spend caps (Plan 11 04B).
    pub company_admin: bool,
    /// The viewer's person principal: a `run_as` naming them is theirs to choose (r2.3).
    pub principal: Option<PrincipalId>,
}

/// 02C.3: whether `viewer` could perform `step` themselves. A mark for the preview only; apply is
/// the check. A unit the plan creates lies inside the target, which the viewer manages to see the
/// preview at all.
pub fn permitted(step: &Step, viewer: &Viewer, inputs: &PlanInputs) -> bool {
    let managed = &viewer.managed;
    match &step.authority {
        Authority::Owner => viewer.owner,
        Authority::CompanyAdmin => viewer.owner || viewer.company_admin,
        Authority::Root => inputs
            .target
            .last()
            .is_some_and(|root| managed.contains(&root.id)),
        Authority::Unit(UnitRef::Existing(unit)) => managed.contains(&DepartmentId::new(*unit)),
        Authority::Unit(UnitRef::New(_)) => true,
        // Plan 11 02A.3: the manager of the agent's home; root management for none.
        Authority::Agent(agent) => inputs
            .agents
            .iter()
            .find(|candidate| candidate.record.id == *agent)
            .is_some_and(|agent| match agent.home() {
                Some(home) => managed.contains(&home),
                None => inputs
                    .target
                    .last()
                    .is_some_and(|root| managed.contains(&root.id)),
            }),
        Authority::RunAs(principal) => viewer.owner || viewer.principal == Some(*principal),
        Authority::Level(level) => viewer.owner || *level <= inputs.actor_level,
        Authority::Definition(definition) => inputs
            .procedures
            .iter()
            .find(|procedure| procedure.id == *definition)
            .is_some_and(|procedure| {
                procedure
                    .managing_units
                    .iter()
                    .any(|unit| managed.contains(unit))
            }),
        Authority::All(parts) => parts.iter().all(|authority| {
            permitted(
                &Step {
                    operation: step.operation.clone(),
                    authority: authority.clone(),
                },
                viewer,
                inputs,
            )
        }),
    }
}

/// Where in the plan an operation goes (r2.5): each phase's prerequisites come before it.
#[derive(Debug, Clone, Copy)]
enum Phase {
    Restore,
    CreateUnit,
    HttpOperations,
    Skill,
    CreateAgent,
    Place,
    UpdateAgent,
    Unplace,
    Channel,
    /// Carried procedures (plan 10 p04 B2), published before a binding binds them.
    Procedure,
    /// Desk bindings (plan 10 p04), once their desks, agents and roles are in place.
    Binding,
    /// Binding schedules (B2), once their bindings exist.
    Schedule,
    /// External triggers (webhooks and change-watchers), once their bindings exist.
    Trigger,
    UnitSettings,
    Archive,
}

const PHASES: usize = 15;

/// The live rows by the keys the document uses.
struct Index<'a> {
    target: &'a Department,
    target_parent: Option<&'a Department>,
    root: DepartmentId,
    units: HashMap<&'a str, &'a PlanUnit>,
    addresses: HashMap<&'a str, AddressTarget>,
    agents: HashMap<PrincipalId, &'a PlanAgent>,
    skills: HashMap<&'a str, &'a PlanSkill>,
    channels: HashMap<Uuid, &'a ChannelRecord>,
    /// Principals a read list names that have no address: no document can state them, so no
    /// stated list removes them (refinement 2).
    unaddressed: HashSet<PrincipalId>,
    /// The agents among the principals a read list names (plan 11 02A: one home each).
    listed_agents: HashSet<PrincipalId>,
    mcp: HashMap<&'a str, &'a McpConnectionRecord>,
    mcp_by_id: HashMap<Uuid, &'a McpConnectionRecord>,
    http: HashMap<&'a str, &'a crate::application::ports::blueprint::HttpConnectionRecord>,
    http_by_id: HashMap<Uuid, &'a crate::application::ports::blueprint::HttpConnectionRecord>,
    /// All HTTP connections matching named slugs (including disabled ones) for ownership and
    /// slug-collision checks when planning `http_operations`.
    all_http: HashMap<&'a str, &'a crate::application::ports::blueprint::HttpConnectionRecord>,
    http_operations: HashMap<
        (&'a str, &'a str),
        &'a crate::application::ports::blueprint::HttpConnectionOperationRecord,
    >,
    models: &'a [ReadyModel],
    chains: HashMap<DepartmentId, &'a [DepartmentId]>,
    defaults: HashMap<DepartmentId, Option<PinnedModel>>,
    /// Agents the document writes, by address.
    written: HashSet<&'a str>,
    /// Every address the document states: agents, desks, rooms and their aliases.
    claimed: HashSet<&'a str>,
    /// Every unit the document states, by slug: a request rule may name one it creates.
    stated_units: HashMap<&'a str, &'a UnitSpec>,
    /// The existing units request rules name (plan 11 D1.8).
    request_units: HashMap<&'a str, &'a crate::application::ports::blueprint::RequestUnit>,
}

impl<'a> Index<'a> {
    fn new(target: &'a Department, inputs: &'a PlanInputs, blueprint: &'a Blueprint) -> Self {
        let mut written = HashSet::new();
        let mut claimed = HashSet::new();
        stated_addresses(&blueprint.unit, &mut written, &mut claimed);
        let mut stated_units = HashMap::new();
        stated_unit_specs(&blueprint.unit, &mut stated_units);
        Self {
            target,
            target_parent: inputs.target.get(1),
            root: inputs.target.last().map_or(target.id, |root| root.id),
            units: inputs
                .units
                .iter()
                .map(|unit| (unit.department.slug.as_str(), unit))
                .collect(),
            addresses: inputs
                .addresses
                .iter()
                .map(|address| (address.slug.as_str(), address.target))
                .collect(),
            agents: inputs
                .agents
                .iter()
                .map(|agent| (agent.record.principal, agent))
                .collect(),
            skills: inputs
                .skills
                .iter()
                .map(|skill| (skill.record.slug.as_str(), skill))
                .collect(),
            channels: inputs
                .channels
                .iter()
                .map(|channel| (channel.channel.id, channel))
                .collect(),
            unaddressed: inputs
                .principals
                .iter()
                .filter(|principal| principal.slug.is_none())
                .map(|principal| principal.id)
                .collect(),
            listed_agents: inputs
                .principals
                .iter()
                .filter(|principal| principal.agent)
                .map(|principal| principal.id)
                .collect(),
            mcp: inputs
                .mcp_connections
                .iter()
                .map(|connection| (connection.slug.as_str(), connection))
                .collect(),
            mcp_by_id: inputs
                .mcp_connections
                .iter()
                .map(|connection| (connection.id, connection))
                .collect(),
            http: inputs
                .http_connections
                .iter()
                .filter(|connection| connection.enabled)
                .map(|connection| (connection.slug.as_str(), connection))
                .collect(),
            http_by_id: inputs
                .http_connections
                .iter()
                .filter(|connection| connection.enabled)
                .map(|connection| (connection.id, connection))
                .collect(),
            all_http: inputs
                .http_connections
                .iter()
                .map(|connection| (connection.slug.as_str(), connection))
                .collect(),
            http_operations: inputs
                .http_connection_operations
                .iter()
                .map(|op| {
                    (
                        (op.spec.connection.as_str(), op.spec.operation_slug.as_str()),
                        op,
                    )
                })
                .collect(),
            models: &inputs.models,
            chains: inputs
                .chains
                .iter()
                .map(|chain| (chain.unit, chain.chain.as_slice()))
                .collect(),
            defaults: inputs
                .default_models
                .iter()
                .map(|default| {
                    let model = default.model.as_ref().map(|(provider, model)| PinnedModel {
                        provider: provider.clone(),
                        model: model.clone(),
                    });
                    (default.unit, model)
                })
                .collect(),
            written,
            claimed,
            stated_units,
            request_units: inputs
                .request_units
                .iter()
                .map(|unit| (unit.slug.as_str(), unit))
                .collect(),
        }
    }

    fn inside_target(&self, unit: DepartmentId) -> bool {
        self.chains
            .get(&unit)
            .is_some_and(|chain| chain.contains(&self.target.id))
    }
}

/// Every unit the document states, by slug (parse has made them unique).
fn stated_unit_specs<'a>(unit: &'a UnitSpec, units: &mut HashMap<&'a str, &'a UnitSpec>) {
    units.insert(unit.slug.as_str(), unit);
    for child in &unit.units {
        stated_unit_specs(child, units);
    }
}

/// The agents the document writes and every address it states (parse has made them unique).
fn stated_addresses<'a>(
    unit: &'a UnitSpec,
    written: &mut HashSet<&'a str>,
    claimed: &mut HashSet<&'a str>,
) {
    written.extend(unit.agents.iter().map(|agent| agent.slug.as_str()));
    claimed.extend(unit.agents.iter().map(|agent| agent.slug.as_str()));
    let desks = unit.desk.iter().chain(&unit.desks);
    for desk in desks {
        claimed.extend(desk.slug.iter().map(|slug| slug.as_str()));
        claimed.extend(desk.aliases.iter().flatten().map(|alias| alias.as_str()));
    }
    for room in &unit.rooms {
        claimed.insert(room.slug.as_str());
        claimed.extend(room.aliases.iter().flatten().map(|alias| alias.as_str()));
    }
    for child in &unit.units {
        stated_addresses(child, written, claimed);
    }
}

/// A unit (or role holding) an agent is placed in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PlacementKey {
    unit: UnitRef,
    role: Option<DepartmentRole>,
}

#[derive(Debug, Default)]
struct PlacementDelta {
    added: Vec<PlacementKey>,
    removed: Vec<PlacementKey>,
}

/// An agent the document writes, resolved after the walk.
struct AgentJob<'a> {
    spec: &'a super::document::AgentSpec,
    unit: UnitRef,
    path: String,
    existing: Option<&'a PlanAgent>,
}

struct Planner<'a> {
    index: Index<'a>,
    refusals: Refusals,
    phases: [Vec<Step>; PHASES],
    skipped: Vec<Skipped>,
    jobs: Vec<AgentJob<'a>>,
    placements: HashMap<PrincipalRef, PlacementDelta>,
    /// Plan 11 02A: where the document places each agent as a member (unit, path), and the live
    /// agent members a stated list drops (agent, path), checked once the walk is done.
    homes: HashMap<PrincipalRef, Vec<(UnitRef, String)>>,
    left_homes: Vec<(PrincipalId, String)>,
    /// A created unit, then its ancestors: what an agent placed in it reaches.
    new_chains: HashMap<DepartmentSlug, Vec<UnitRef>>,
    /// Skills the document defines: owner and reference.
    doc_skills: HashMap<&'a str, (UnitRef, SkillRef)>,
    /// Unbound HTTP connection slots created by this plan, by slug -> `(owning_unit, pinned_origin)`.
    ensured_http_connections: HashMap<&'a str, (UnitRef, &'a str)>,
    inputs: &'a PlanInputs,
    catalogue: &'a crate::application::workflow::templates::TemplateCatalogue,
    /// Bindings whose roles are checked once every role step is planned (r2.4).
    role_checks: Vec<bindings::RoleCheck>,
    /// What each carried procedure's binding binds (B2), settled before the walk.
    carried: HashMap<Uuid, procedures::Carried>,
    /// `CreateBinding` steps so far: a new binding's `BindingRef::New` (B2).
    new_bindings: u32,
    /// The plan is an agent's (`Origin::Agent`).
    agent_origin: bool,
    /// Number of created/updated carried procedures in an agent's plan (bounded by
    /// `procedures::MAX_AGENT_PROCEDURES`).
    agent_procedures_changed: usize,
    /// Active desk bindings kept live while switching to a newly changed procedure version.
    live_desk_switches: Vec<LiveDeskSwitch>,
}

impl<'a> Planner<'a> {
    fn new(
        target: &'a Department,
        inputs: &'a PlanInputs,
        blueprint: &'a Blueprint,
        catalogue: &'a crate::application::workflow::templates::TemplateCatalogue,
    ) -> Self {
        Self {
            inputs,
            catalogue,
            role_checks: Vec::new(),
            carried: HashMap::new(),
            new_bindings: 0,
            agent_origin: false,
            agent_procedures_changed: 0,
            live_desk_switches: Vec::new(),
            index: Index::new(target, inputs, blueprint),
            refusals: Refusals::default(),
            phases: Default::default(),
            skipped: Vec::new(),
            jobs: Vec::new(),
            placements: HashMap::new(),
            homes: HashMap::new(),
            left_homes: Vec::new(),
            new_chains: HashMap::new(),
            doc_skills: HashMap::new(),
            ensured_http_connections: HashMap::new(),
        }
    }

    fn push(&mut self, phase: Phase, operation: super::operation::Operation, authority: Authority) {
        self.phases[phase as usize].push(Step {
            operation,
            authority,
        });
    }

    fn refuse(&mut self, code: RefusalCode, path: impl Into<String>, message: impl Into<String>) {
        self.refusals.push(code, path, message);
    }

    fn place(&mut self, principal: &PrincipalRef, unit: &UnitRef, role: Option<DepartmentRole>) {
        self.placements
            .entry(principal.clone())
            .or_default()
            .added
            .push(PlacementKey {
                unit: unit.clone(),
                role,
            });
    }

    fn unplace(&mut self, principal: PrincipalId, unit: &UnitRef, role: Option<DepartmentRole>) {
        self.placements
            .entry(PrincipalRef::Existing(principal))
            .or_default()
            .removed
            .push(PlacementKey {
                unit: unit.clone(),
                role,
            });
    }

    /// Each stated person or agent; an unknown one is refused and left out.
    fn principals(&mut self, slugs: &[PrincipalSlug], at: &str) -> Vec<PrincipalRef> {
        slugs
            .iter()
            .filter_map(|slug| self.principal(slug, &format!("{at}[{slug}]")))
            .collect()
    }

    /// Whether a stated list that leaves `principal` out removes it.
    fn removable(&self, principal: PrincipalId) -> bool {
        !self.index.unaddressed.contains(&principal)
    }

    /// A step that places `principal`: an existing agent also needs its manager (plan 11 02A.2,
    /// gate D1.9), which the preview marks and apply rechecks.
    fn placing(&self, principal: &PrincipalRef, authority: Authority) -> Authority {
        match principal {
            PrincipalRef::Existing(id) => match self.index.agents.get(id) {
                Some(agent) => Authority::All(vec![authority, Authority::Agent(agent.record.id)]),
                None => authority,
            },
            PrincipalRef::NewAgent(_) => authority,
        }
    }

    /// Whether `principal` is an agent: one the document writes or names, or a listed one.
    fn is_agent(&self, principal: &PrincipalRef) -> bool {
        match principal {
            PrincipalRef::NewAgent(_) => true,
            PrincipalRef::Existing(id) => {
                self.index.agents.contains_key(id) || self.index.listed_agents.contains(id)
            }
        }
    }

    /// Plan 11 02A.1 (gate D1.9): an agent has one home. The document places it as a member of one
    /// unit at most, and a stated list drops a live agent only when the document homes it elsewhere.
    fn check_homes(&mut self) {
        let mut refusals = Vec::new();
        for (principal, homes) in &self.homes {
            if let [_, (_, path), ..] = homes.as_slice() {
                refusals.push((
                    RefusalCode::Conflict,
                    path.clone(),
                    format!(
                        "{} is a member of one unit only; the document places it in {}",
                        self.agent_name(principal),
                        homes.len()
                    ),
                ));
            }
        }
        for (agent, path) in &self.left_homes {
            if !self.homes.contains_key(&PrincipalRef::Existing(*agent)) {
                refusals.push((
                    RefusalCode::Conflict,
                    path.clone(),
                    format!(
                        "{} lives in this unit and an agent always belongs to one; write it under \
                         the unit it moves to, or delete it",
                        self.agent_name(&PrincipalRef::Existing(*agent))
                    ),
                ));
            }
        }
        refusals.sort_by(|left, right| left.1.cmp(&right.1));
        for (code, path, message) in refusals {
            self.refuse(code, path, message);
        }
    }

    fn agent_name(&self, principal: &PrincipalRef) -> String {
        match principal {
            PrincipalRef::NewAgent(slug) => format!("the agent `{slug}`"),
            PrincipalRef::Existing(id) => self
                .index
                .agents
                .get(id)
                .map(|agent| format!("the agent `{}`", agent.record.slug))
                .or_else(|| {
                    self.inputs
                        .principals
                        .iter()
                        .find(|record| record.id == *id)
                        .and_then(|record| record.slug.as_ref())
                        .map(|slug| format!("the agent `{slug}`"))
                })
                .unwrap_or_else(|| "an agent".into()),
        }
    }

    /// `unit`, then its ancestors.
    fn chain_of(&self, unit: &UnitRef) -> Vec<UnitRef> {
        match unit {
            UnitRef::Existing(id) => self
                .index
                .chains
                .get(&DepartmentId::new(*id))
                .map(|chain| {
                    chain
                        .iter()
                        .map(|unit| UnitRef::Existing(unit.as_uuid()))
                        .collect()
                })
                .unwrap_or_else(|| vec![unit.clone()]),
            UnitRef::New(slug) => self
                .new_chains
                .get(slug)
                .cloned()
                .unwrap_or_else(|| vec![unit.clone()]),
        }
    }

    /// The units a placement set reaches (`agent_reaches`): each and its ancestors, the root alone
    /// when there is none (an agent about to be created in no unit lives at the root).
    fn reach<'k>(&self, units: impl Iterator<Item = &'k UnitRef>) -> HashSet<UnitRef> {
        let mut reach: HashSet<UnitRef> = units.flat_map(|unit| self.chain_of(unit)).collect();
        if reach.is_empty() {
            reach.insert(UnitRef::Existing(self.index.root.as_uuid()));
        }
        reach
    }

    /// A person or agent by address, refused when nothing answers to it.
    fn principal(&mut self, slug: &PrincipalSlug, path: &str) -> Option<PrincipalRef> {
        match self.index.addresses.get(slug.as_str()) {
            Some(AddressTarget::Person(principal) | AddressTarget::Agent(principal)) => {
                Some(PrincipalRef::Existing(*principal))
            }
            Some(AddressTarget::Channel { .. }) => {
                self.refuse(
                    RefusalCode::UnknownReference,
                    path,
                    format!("`{slug}` is a desk or room, not a person or agent"),
                );
                None
            }
            None if self.index.written.contains(slug.as_str()) => {
                Some(PrincipalRef::NewAgent(slug.clone()))
            }
            None => {
                self.refuse(
                    RefusalCode::UnknownReference,
                    path,
                    format!("no person or agent has the address `{slug}`"),
                );
                None
            }
        }
    }
}

/// `""` states "none" for optional text.
fn text(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
#[path = "../plan_tests.rs"]
mod tests;
