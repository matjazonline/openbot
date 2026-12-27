//! `blueprint_plan_`, `blueprint_plan_digest_` and `blueprint_plan_roundtrip_` (plan 10, 02 focused
//! checks; gate `10B-P02-D1` r3): the pure plan over inputs built in memory, no mocks.
use std::collections::HashMap;

use uuid::Uuid;

use super::{names, plan};
use crate::application::blueprint::document::{BudgetPeriod, PinnedModel};
use crate::application::blueprint::export::{encode, export};
use crate::application::blueprint::export_tests::{agent, alias, built, channel, department};
use crate::application::blueprint::operation::*;
use crate::application::blueprint::parse::{Encoding, parse};
use crate::application::ports::blueprint::*;
use crate::domain::workflow::TypeName;
use crate::entities::agent_capability::AgentBuiltinTool;
use crate::entities::channel::ChannelKind;
use crate::entities::department::{Department, DepartmentId, DepartmentKind, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{
    DepartmentSlug, McpConnectionSlug, ModelName, ModelProvider, PrincipalSlug,
};

// ---------------------------------------------------------------------------------------------
// Fixture

/// A company root `company` with the target `team` under it; everything else is added per test.
struct World {
    inputs: PlanInputs,
    root: DepartmentId,
    team: DepartmentId,
    defaults: HashMap<DepartmentId, PinnedModel>,
}

fn gpt() -> PinnedModel {
    PinnedModel {
        provider: ModelProvider::from("openai"),
        model: ModelName::from("gpt-4o"),
    }
}

impl World {
    fn new() -> Self {
        let root = department("company", None);
        let root_id = root.id;
        let mut world = World {
            inputs: PlanInputs {
                target: Vec::new(),
                units: vec![PlanUnit {
                    department: root,
                    budgets: Vec::new(),
                    requests: Vec::new(),
                    own_desk: None,
                    members: None,
                    roles: Some(Vec::new()),
                    contents: None,
                }],
                addresses: Vec::new(),
                agents: Vec::new(),
                skills: Vec::new(),
                channels: Vec::new(),
                desk_learning_modes: Default::default(),
                managed_learning_procedures: Default::default(),
                principals: Vec::new(),
                mcp_connections: Vec::new(),
                http_connections: Vec::new(),
                http_connection_operations: Vec::new(),
                models: vec![ReadyModel {
                    provider: gpt().provider,
                    model: gpt().model,
                    unit: root_id,
                }],
                chains: Vec::new(),
                default_models: Vec::new(),
                holders: Vec::new(),
                bindings: Vec::new(),
                procedures: Vec::new(),
                managers: Vec::new(),
                actor: None,
                actor_level: crate::entities::access_level::AccessLevel::MAX,
                request_units: Vec::new(),
                carried: Vec::new(),
                schedules: Vec::new(),
                webhooks: Vec::new(),
                watchers: Vec::new(),
                company_webhook_slugs: Default::default(),
                company_watcher_slugs: Default::default(),
                allow_agent_procedures: false,
                now: chrono::Utc::now(),
            },
            root: root_id,
            team: root_id,
            defaults: HashMap::from([(root_id, gpt())]),
        };
        world.team = world.unit("team", root_id);
        world
    }

    fn department(&self, id: DepartmentId) -> &Department {
        &self.unit_ref(id).department
    }

    fn unit_ref(&self, id: DepartmentId) -> &PlanUnit {
        self.inputs
            .units
            .iter()
            .find(|unit| unit.department.id == id)
            .unwrap()
    }

    fn unit_mut(&mut self, id: DepartmentId) -> &mut PlanUnit {
        self.inputs
            .units
            .iter_mut()
            .find(|unit| unit.department.id == id)
            .unwrap()
    }

    /// A unit with its own desk at its slug.
    fn unit(&mut self, slug: &str, parent: DepartmentId) -> DepartmentId {
        let unit = department(slug, Some(parent));
        let id = unit.id;
        let desk = channel(slug, id, ChannelKind::Desk);
        self.address(
            slug,
            AddressTarget::Channel {
                channel: desk.id,
                primary: true,
            },
        );
        self.inputs.units.push(PlanUnit {
            department: unit,
            budgets: Vec::new(),
            requests: Vec::new(),
            own_desk: Some(desk.id),
            members: Some(Vec::new()),
            roles: Some(Vec::new()),
            contents: None,
        });
        self.inputs.channels.push(ChannelRecord {
            channel: desk,
            roster: Vec::new(),
        });
        id
    }

    fn address(&mut self, slug: &str, target: AddressTarget) {
        self.inputs.addresses.push(AddressRecord {
            slug: slug.into(),
            target,
        });
    }

    fn person(&mut self, slug: &str) -> PrincipalId {
        let id = PrincipalId::new(Uuid::new_v4());
        self.address(slug, AddressTarget::Person(id));
        self.inputs.principals.push(PrincipalRecord {
            id,
            slug: Some(PrincipalSlug::from(slug)),
            agent: false,
        });
        id
    }

    /// A principal no document can name.
    fn ghost(&mut self) -> PrincipalId {
        let id = PrincipalId::new(Uuid::new_v4());
        self.inputs.principals.push(PrincipalRecord {
            id,
            slug: None,
            agent: false,
        });
        id
    }

    /// An agent placed as a member of `unit`, on the root's default model.
    fn agent(&mut self, slug: &str, unit: DepartmentId) -> PrincipalId {
        let mut record = agent(slug);
        record.model = Some((gpt().provider, gpt().model));
        let principal = record.principal;
        self.address(slug, AddressTarget::Agent(principal));
        self.inputs.principals.push(PrincipalRecord {
            id: principal,
            slug: Some(PrincipalSlug::from(slug)),
            agent: true,
        });
        self.inputs.agents.push(PlanAgent {
            record,
            placements: Vec::new(),
            skills: Vec::new(),
        });
        self.member(unit, principal);
        principal
    }

    fn agent_mut(&mut self, principal: PrincipalId) -> &mut PlanAgent {
        self.inputs
            .agents
            .iter_mut()
            .find(|agent| agent.record.principal == principal)
            .unwrap()
    }

    fn place(&mut self, principal: PrincipalId, unit: DepartmentId, role: Option<DepartmentRole>) {
        if let Some(agent) = self
            .inputs
            .agents
            .iter_mut()
            .find(|agent| agent.record.principal == principal)
        {
            agent.placements.push(Placement { unit, role });
        }
    }

    /// A member of `unit`; an agent moves there from its one home (plan 11 02A).
    fn member(&mut self, unit: DepartmentId, principal: PrincipalId) {
        if let Some(agent) = self
            .inputs
            .agents
            .iter_mut()
            .find(|agent| agent.record.principal == principal)
        {
            agent
                .placements
                .retain(|placement| placement.role.is_some());
            for live in &mut self.inputs.units {
                if let Some(members) = live.members.as_mut() {
                    members.retain(|member| *member != principal);
                }
            }
        }
        if let Some(members) = self.unit_mut(unit).members.as_mut() {
            members.push(principal);
        }
        self.place(principal, unit, None);
    }

    fn role(
        &mut self,
        unit: DepartmentId,
        role: DepartmentRole,
        principal: PrincipalId,
        decider: bool,
    ) {
        self.unit_mut(unit)
            .roles
            .get_or_insert_with(Vec::new)
            .push(RoleRecord {
                role,
                principal,
                decider,
            });
        self.place(principal, unit, Some(role));
    }

    fn skill(&mut self, slug: &str, unit: DepartmentId) -> Uuid {
        let id = Uuid::new_v4();
        self.inputs.skills.push(PlanSkill {
            id,
            record: SkillRecord {
                unit,
                slug: slug.into(),
                current_revision_id: Uuid::new_v4(),
                name: format!("Skill {slug}"),
                description: "What it does.".into(),
                instructions: "Do it.".into(),
                required_tools: Vec::new(),
                files: 0,
            },
        });
        id
    }

    fn give_skill(&mut self, principal: PrincipalId, skill: Uuid) {
        let row = self
            .inputs
            .skills
            .iter()
            .find(|candidate| candidate.id == skill)
            .unwrap()
            .clone();
        let agent = self.agent_mut(principal);
        agent.record.skills.push(row.record.slug.clone());
        agent.skills.push(AgentSkillRow {
            id: row.id,
            unit: row.record.unit,
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
        });
    }

    /// An MCP connection with one reviewed operation; returns (connection, version).
    fn mcp(&mut self, slug: &str, unit: DepartmentId, operation: &str) -> (Uuid, Uuid) {
        let id = Uuid::new_v4();
        let version = Uuid::new_v4();
        self.inputs.mcp_connections.push(McpConnectionRecord {
            id,
            slug: McpConnectionSlug::from(slug),
            unit,
            access_level: crate::entities::access_level::AccessLevel::L0,
            ready: true,
            operations: vec![McpOperationRecord {
                name: TypeName::parse(operation).unwrap(),
                version,
                remote_name: operation.into(),
            }],
        });
        (id, version)
    }

    fn archive(&mut self, unit: DepartmentId) {
        self.unit_mut(unit).department.archived = Some(crate::entities::department::UnitArchive {
            at: chrono::Utc::now(),
            by: crate::entities::creation::CreationProvenance::system(),
        });
    }

    /// The inputs as the read would return them, against `target`.
    fn against(&self, target: DepartmentId) -> PlanInputs {
        let mut inputs = self.inputs.clone();
        let parent_of: HashMap<DepartmentId, Option<DepartmentId>> = inputs
            .units
            .iter()
            .map(|unit| (unit.department.id, unit.department.parent_id))
            .collect();
        let chain = |mut unit: DepartmentId| {
            let mut chain = vec![unit];
            while let Some(Some(parent)) = parent_of.get(&unit) {
                chain.push(*parent);
                unit = *parent;
            }
            chain
        };
        inputs.target = chain(target)
            .into_iter()
            .map(|unit| self.department(unit).clone())
            .collect();
        inputs.chains = parent_of
            .keys()
            .map(|unit| UnitChain {
                unit: *unit,
                chain: chain(*unit),
            })
            .collect();
        inputs.default_models = parent_of
            .keys()
            .map(|unit| UnitDefaultModel {
                unit: *unit,
                model: chain(*unit)
                    .into_iter()
                    .find_map(|unit| self.defaults.get(&unit))
                    .map(|model| (model.provider.clone(), model.model.clone())),
            })
            .collect();
        inputs
    }

    fn inputs(&self) -> PlanInputs {
        self.against(self.team)
    }
}

fn planned(yaml: &str, inputs: &PlanInputs) -> Result<ChangePlan, Refusals> {
    let document = parse(yaml.as_bytes(), Encoding::Yaml).expect("the test document parses");
    plan(&document, inputs, &Origin::Person, &catalogue()).expect("no serialization failure")
}

fn steps(yaml: &str, inputs: &PlanInputs) -> Vec<Step> {
    match planned(yaml, inputs) {
        Ok(plan) => plan.steps,
        Err(refusals) => panic!("unexpected refusals: {refusals:#?}"),
    }
}

fn operations(yaml: &str, inputs: &PlanInputs) -> Vec<Operation> {
    steps(yaml, inputs)
        .into_iter()
        .map(|step| step.operation)
        .collect()
}

fn refusals(yaml: &str, inputs: &PlanInputs) -> Vec<(RefusalCode, String)> {
    match planned(yaml, inputs) {
        Ok(plan) => panic!("expected refusals, got {:#?}", plan.steps),
        Err(refusals) => refusals
            .list
            .into_iter()
            .map(|refusal| (refusal.code, refusal.path))
            .collect(),
    }
}

fn existing(unit: DepartmentId) -> UnitRef {
    UnitRef::Existing(unit.as_uuid())
}

// ---------------------------------------------------------------------------------------------
// Round trip (02 focused check `blueprint_plan_roundtrip_`)

/// The export fixture's state as the plan read would return it, with the references its agent
/// uses resolvable.
fn state_inputs(state: &UnitState, ancestors: &[Department], target: DepartmentId) -> PlanInputs {
    let mut all: Vec<Department> = ancestors.to_vec();
    all.extend(state.units.iter().map(|unit| unit.department.clone()));
    let parent_of: HashMap<DepartmentId, Option<DepartmentId>> =
        all.iter().map(|unit| (unit.id, unit.parent_id)).collect();
    let chain = |mut unit: DepartmentId| {
        let mut chain = vec![unit];
        while let Some(Some(parent)) = parent_of.get(&unit) {
            chain.push(*parent);
            unit = *parent;
        }
        chain
    };
    let root = ancestors
        .last()
        .map_or(state.units[0].department.id, |root| root.id);
    let mut skills: Vec<PlanSkill> = state
        .skills
        .iter()
        .map(|record| PlanSkill {
            id: Uuid::new_v4(),
            record: record.clone(),
        })
        .collect();
    let mut addresses = Vec::new();
    for principal in &state.principals {
        let Some(slug) = &principal.slug else {
            continue;
        };
        let agent = state
            .agents
            .iter()
            .any(|agent| agent.principal == principal.id);
        addresses.push(AddressRecord {
            slug: slug.to_string(),
            target: if agent {
                AddressTarget::Agent(principal.id)
            } else {
                AddressTarget::Person(principal.id)
            },
        });
    }
    for record in &state.channels {
        let channel = &record.channel;
        addresses.push(AddressRecord {
            slug: channel.slug.to_string(),
            target: AddressTarget::Channel {
                channel: channel.id,
                primary: true,
            },
        });
        for alias in &channel.alias_slugs {
            addresses.push(AddressRecord {
                slug: alias.to_string(),
                target: AddressTarget::Channel {
                    channel: channel.id,
                    primary: false,
                },
            });
        }
    }
    let mut mcp_connections = Vec::new();
    let mut http_connections: Vec<crate::application::ports::blueprint::HttpConnectionRecord> =
        Vec::new();
    let mut agents = Vec::new();
    for record in &state.agents {
        let mut placements = Vec::new();
        for unit in &state.units {
            if unit.members.contains(&record.principal) {
                placements.push(Placement {
                    unit: unit.department.id,
                    role: None,
                });
            }
            for held in unit
                .roles
                .iter()
                .filter(|held| held.principal == record.principal)
            {
                placements.push(Placement {
                    unit: unit.department.id,
                    role: Some(held.role),
                });
            }
        }
        let mut rows = Vec::new();
        for slug in &record.skills {
            let row = match skills.iter().find(|skill| skill.record.slug == *slug) {
                Some(skill) => AgentSkillRow {
                    id: skill.id,
                    unit: skill.record.unit,
                    access_level: crate::entities::access_level::AccessLevel::PUBLIC,
                },
                None => {
                    // A skill owned above the subtree: the root's.
                    let id = Uuid::new_v4();
                    skills.push(PlanSkill {
                        id,
                        record: SkillRecord {
                            unit: root,
                            slug: slug.clone(),
                            current_revision_id: Uuid::new_v4(),
                            name: "Shared".into(),
                            description: "Shared.".into(),
                            instructions: "Share.".into(),
                            required_tools: Vec::new(),
                            files: 0,
                        },
                    });
                    AgentSkillRow {
                        id,
                        unit: root,
                        access_level: crate::entities::access_level::AccessLevel::PUBLIC,
                    }
                }
            };
            rows.push(row);
        }
        for binding in &record.bindings {
            match binding {
                BindingRecord::Mcp {
                    connection,
                    operation,
                    connection_id,
                    reviewed_version,
                    remote_name,
                    ..
                } => {
                    mcp_connections.push(McpConnectionRecord {
                        id: *connection_id,
                        slug: connection.clone(),
                        unit: state.units[0].department.id,
                        access_level: crate::entities::access_level::AccessLevel::L0,
                        ready: true,
                        operations: vec![McpOperationRecord {
                            name: operation.clone(),
                            version: *reviewed_version,
                            remote_name: remote_name.clone(),
                        }],
                    });
                }
                BindingRecord::Http {
                    connection,
                    operation,
                    connection_id,
                    ..
                } => {
                    let unit = state.units[0].department.id;
                    if let Some(existing) = http_connections
                        .iter_mut()
                        .find(|row| row.id == *connection_id)
                    {
                        if !existing.operations.contains(operation) {
                            existing.operations.push(operation.clone());
                        }
                    } else {
                        http_connections.push(
                            crate::application::ports::blueprint::HttpConnectionRecord {
                                id: *connection_id,
                                slug: connection.clone(),
                                origin: format!("https://{}.example.com", connection.as_str()),
                                unit,
                                access_level: crate::entities::access_level::AccessLevel::PUBLIC,
                                enabled: true,
                                ready: true,
                                operations: vec![operation.clone()],
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        agents.push(PlanAgent {
            record: record.clone(),
            placements,
            skills: rows,
        });
    }
    let models = state
        .agents
        .iter()
        .filter_map(|agent| agent.model.clone())
        .map(|(provider, model)| ReadyModel {
            provider,
            model,
            unit: root,
        })
        .collect();
    PlanInputs {
        target: chain(target)
            .into_iter()
            .map(|unit| {
                all.iter()
                    .find(|candidate| candidate.id == unit)
                    .unwrap()
                    .clone()
            })
            .collect(),
        units: state
            .units
            .iter()
            .map(|unit| PlanUnit {
                department: unit.department.clone(),
                budgets: unit.budgets.clone(),
                requests: unit.requests.clone(),
                own_desk: unit.own_desk,
                members: (!unit.department.is_root).then(|| unit.members.clone()),
                roles: Some(unit.roles.clone()),
                contents: None,
            })
            .collect(),
        addresses,
        agents,
        skills,
        channels: state.channels.clone(),
        desk_learning_modes: Default::default(),
        managed_learning_procedures: Default::default(),
        principals: state.principals.clone(),
        mcp_connections,
        http_connections,
        http_connection_operations: state.http_connection_operations.clone(),
        models,
        chains: all
            .iter()
            .map(|unit| UnitChain {
                unit: unit.id,
                chain: chain(unit.id),
            })
            .collect(),
        default_models: all
            .iter()
            .map(|unit| UnitDefaultModel {
                unit: unit.id,
                model: None,
            })
            .collect(),
        holders: Vec::new(),
        bindings: Vec::new(),
        procedures: Vec::new(),
        managers: Vec::new(),
        actor: None,
        actor_level: crate::entities::access_level::AccessLevel::MAX,
        // Every unit of the state is one a rule may name.
        request_units: all
            .iter()
            .map(|unit| crate::application::ports::blueprint::RequestUnit {
                id: unit.id,
                slug: unit.slug.clone(),
                archived: unit.is_archived(),
            })
            .collect(),
        carried: Vec::new(),
        schedules: Vec::new(),
        webhooks: Vec::new(),
        watchers: Vec::new(),
        company_webhook_slugs: Default::default(),
        company_watcher_slugs: Default::default(),
        allow_agent_procedures: false,
        now: chrono::Utc::now(),
    }
}

fn exported_yaml(state: &UnitState) -> String {
    let document = export(state).unwrap();
    String::from_utf8(encode(&document, Encoding::Yaml).unwrap()).unwrap()
}

#[test]
fn blueprint_plan_roundtrip_of_an_export_is_empty_at_the_unit_and_at_its_parent() {
    let state = built().state;
    let team = state.units[0].department.clone();
    let root = department("company", None);
    let mut team_under_root = state.clone();
    team_under_root.units[0].department.parent_id = Some(root.id);
    let yaml = exported_yaml(&team_under_root);

    // At the unit itself.
    let inputs = state_inputs(&team_under_root, std::slice::from_ref(&root), team.id);
    assert_eq!(steps(&yaml, &inputs), Vec::new());
    // At its parent: the document's root is a direct child of the target.
    let at_parent = state_inputs(&team_under_root, std::slice::from_ref(&root), root.id);
    let mut at_parent = at_parent;
    at_parent.units.push(PlanUnit {
        department: root.clone(),
        budgets: Vec::new(),
        requests: Vec::new(),
        own_desk: None,
        members: None,
        roles: None,
        contents: None,
    });
    assert_eq!(steps(&yaml, &at_parent), Vec::new());
}

#[test]
fn blueprint_plan_roundtrip_of_a_goal_with_a_decider_and_informed_sponsors_is_empty() {
    let mut state = built().state;
    let root = department("company", None);
    state.units[0].department.parent_id = Some(root.id);
    let goal = &mut state.units[1];
    goal.department.kind = DepartmentKind::Goal;
    goal.department.target_date = chrono::NaiveDate::from_ymd_opt(2027, 3, 1);
    let ana = state.principals[0].id;
    let helper = state.principals[1].id;
    state.units[1].roles = vec![
        RoleRecord {
            role: DepartmentRole::Sponsor,
            principal: ana,
            decider: true,
        },
        RoleRecord {
            role: DepartmentRole::Sponsor,
            principal: helper,
            decider: false,
        },
    ];
    let yaml = exported_yaml(&state);
    assert!(yaml.contains("decider: ana"), "{yaml}");
    let inputs = state_inputs(
        &state,
        std::slice::from_ref(&root),
        state.units[0].department.id,
    );
    assert_eq!(steps(&yaml, &inputs), Vec::new());
}

// ---------------------------------------------------------------------------------------------
// Create, update, no-op; lists; order (02B)

#[test]
fn blueprint_plan_creates_a_new_child_with_its_contents_in_order() {
    let mut world = World::new();
    let ana = world.person("ana");
    let team = world.team;
    let inputs = world.inputs();
    let yaml = r#"
format_version: 1
unit:
  slug: research
  name: Research
  kind: goal
  target_date: 2027-01-31
  budgets: [{period: month, cap_micros: 9}]
  roles:
    lead: scout
    sponsors: {decider: ana}
  skills:
    - {slug: digging, name: Digging, description: How to dig., instructions: Dig.}
  agents:
    - slug: scout
      name: Scout
      skills: [digging]
      tools: [{builtin: message.send}]
  desk: {name: Research desk, access: public}
  rooms:
    - {slug: research-room, name: Room, roster: [ana, scout]}
"#;
    let steps = steps(yaml, &inputs);
    let research = UnitRef::New(DepartmentSlug::from("research"));
    let scout = PrincipalRef::NewAgent(PrincipalSlug::from("scout"));
    let kinds: Vec<&str> = steps
        .iter()
        .map(|step| match &step.operation {
            Operation::CreateUnit(_) => "create_unit",
            Operation::CreateSkill(_) => "create_skill",
            Operation::CreateAgent(_) => "create_agent",
            Operation::AssignRole { .. } => "assign_role",
            Operation::SetUpOwnDesk { .. } => "set_up_own_desk",
            Operation::CreateRoom { .. } => "create_room",
            Operation::AddRoomMember { .. } => "add_room_member",
            Operation::SetBudget { .. } => "set_budget",
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "create_unit",
            "create_skill",
            "create_agent",
            "assign_role",
            "assign_role",
            "set_up_own_desk",
            "create_room",
            "add_room_member",
            "add_room_member",
            "set_budget",
        ]
    );
    let Operation::CreateUnit(unit) = &steps[0].operation else {
        unreachable!()
    };
    assert_eq!(unit.parent, existing(team));
    assert_eq!(unit.kind, DepartmentKind::Goal);
    // The lead is created by this plan, so it is a later assignment (D1.6).
    assert_eq!(unit.lead, None);
    assert_eq!(steps[0].authority, Authority::Unit(existing(team)));
    let Operation::CreateAgent(scout_create) = &steps[2].operation else {
        unreachable!()
    };
    assert_eq!(
        scout_create.model,
        gpt(),
        "default resolved and pinned (r2.2)"
    );
    assert_eq!(scout_create.skills, [SkillRef::New("digging".into())]);
    assert_eq!(
        scout_create.tools,
        [ResolvedTool::Builtin {
            alias: alias("message.send"),
            tool: AgentBuiltinTool::MessageSend,
        }]
    );
    assert_eq!(
        steps[3].operation,
        Operation::AssignRole {
            unit: research.clone(),
            role: DepartmentRole::Lead,
            principal: scout.clone(),
            decider: false,
            replaces: None,
        }
    );
    assert_eq!(
        steps[4].operation,
        Operation::AssignRole {
            unit: research.clone(),
            role: DepartmentRole::Sponsor,
            principal: PrincipalRef::Existing(ana),
            decider: true,
            replaces: None,
        }
    );
    // A unit's roles are its parent's to assign (03C).
    assert_eq!(steps[4].authority, Authority::Unit(existing(team)));
}

#[test]
fn blueprint_plan_create_with_an_existing_lead_uses_the_create_with_lead() {
    let mut world = World::new();
    let ana = world.person("ana");
    let inputs = world.inputs();
    let operations = operations(
        "format_version: 1\nunit: {slug: ops, name: Ops, roles: {lead: ana}}\n",
        &inputs,
    );
    let [Operation::CreateUnit(unit)] = operations.as_slice() else {
        panic!("{operations:?}")
    };
    assert_eq!(unit.lead, Some(ana));
}

#[test]
fn blueprint_plan_updates_stated_fields_only_and_an_equal_document_is_empty() {
    let mut world = World::new();
    let team = world.team;
    world.unit_mut(team).department.description = Some("Keeps going.".into());
    let inputs = world.inputs();
    assert_eq!(
        operations(
            "format_version: 1\nunit: {slug: team, name: Unit team}\n",
            &inputs
        ),
        Vec::new(),
        "equal: nothing"
    );
    let operations = operations(
        "format_version: 1\nunit: {slug: team, name: The team, charter: Ship.}\n",
        &inputs,
    );
    assert_eq!(
        operations,
        [Operation::UpdateUnit {
            unit: team.as_uuid(),
            changes: UnitChanges {
                name: Some(Change {
                    from: "Unit team".into(),
                    to: "The team".into(),
                }),
                charter: Some(Change {
                    from: None,
                    to: Some("Ship.".into()),
                }),
                ..UnitChanges::default()
            },
        }],
        "the unstated description is untouched"
    );
    let cleared = self::operations(
        "format_version: 1\nunit: {slug: team, description: ''}\n",
        &inputs,
    );
    assert!(
        matches!(&cleared[..], [Operation::UpdateUnit { changes, .. }]
        if changes.description == Some(Change { from: Some("Keeps going.".into()), to: None }))
    );
}

#[test]
fn blueprint_plan_a_stated_list_replaces_and_an_unstated_one_is_untouched() {
    let mut world = World::new();
    let team = world.team;
    let ana = world.person("ana");
    let bo = world.person("bo");
    let cy = world.person("cy");
    let ghost = world.ghost();
    world.member(team, ana);
    world.member(team, bo);
    world.member(team, ghost);
    world.role(team, DepartmentRole::Reviewer, bo, false);
    world.unit_mut(team).budgets = vec![BudgetRecord {
        period: BudgetPeriod::Day,
        cap_micros: 3,
    }];
    let inputs = world.inputs();
    let operations = operations(
        "format_version: 1\nunit: {slug: team, members: [ana, cy], budgets: [{period: total, cap_micros: 7}]}\n",
        &inputs,
    );
    assert_eq!(
        operations,
        [
            Operation::AddMember {
                unit: existing(team),
                principal: PrincipalRef::Existing(cy),
            },
            Operation::RemoveMember {
                unit: existing(team),
                principal: bo,
            },
            Operation::SetBudget {
                unit: existing(team),
                period: BudgetPeriod::Day,
                from: Some(3),
                to: None,
            },
            Operation::SetBudget {
                unit: existing(team),
                period: BudgetPeriod::Total,
                from: None,
                to: Some(7),
            },
        ],
        "the ghost has no address, so no document removes it (refinement 2); reviewers unstated"
    );
}

#[test]
fn blueprint_plan_three_hundred_live_members_against_a_stated_list_remove_every_one() {
    let mut world = World::new();
    let team = world.team;
    let keep = world.person("keep");
    world.member(team, keep);
    let mut others = Vec::new();
    for index in 0..300 {
        let person = world.person(&format!("p{index}"));
        world.member(team, person);
        others.push(person);
    }
    let inputs = world.inputs();
    let removed: Vec<PrincipalId> = operations(
        "format_version: 1\nunit: {slug: team, members: [keep]}\n",
        &inputs,
    )
    .into_iter()
    .map(|operation| match operation {
        Operation::RemoveMember { principal, .. } => principal,
        other => panic!("{other:?}"),
    })
    .collect();
    others.sort();
    assert_eq!(removed, others);
}

#[test]
fn blueprint_plan_a_written_agent_joins_its_unit_whether_members_are_stated_or_not() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let helper = world.agent("helper", team);
    // `members` unstated on `lab` and its members not read (r3.1): placements decide.
    world.unit_mut(lab).members = None;
    let inputs = world.inputs();
    let yaml = "format_version: 1\nunit:\n  slug: team\n  units:\n    - slug: lab\n      agents: [{slug: helper}]\n";
    assert_eq!(
        operations(yaml, &inputs),
        [Operation::AddMember {
            unit: existing(lab),
            principal: PrincipalRef::Existing(helper),
        }]
    );
    let stated =
        "format_version: 1\nunit:\n  slug: team\n  members: []\n  agents: [{slug: helper}]\n";
    assert_eq!(
        operations(stated, &inputs),
        Vec::new(),
        "written here: added to the stated list"
    );
}

#[test]
fn blueprint_plan_no_operation_removes_an_unnamed_entity() {
    let mut world = World::new();
    let team = world.team;
    world.unit("lab", team);
    world.agent("helper", team);
    world.skill("craft", team);
    let inputs = world.inputs();
    assert_eq!(
        operations("format_version: 1\nunit: {slug: team}\n", &inputs),
        Vec::new()
    );
}

// ---------------------------------------------------------------------------------------------
// Placement of the document's root, identity, refusals (02A)

#[test]
fn blueprint_plan_places_the_root_at_the_target_a_child_or_a_new_child() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    world.unit("elsewhere", world.root);
    world.person("ana");
    let inputs = world.inputs();
    let rename = |slug: &str| format!("format_version: 1\nunit: {{slug: {slug}, name: Renamed}}\n");
    let unit_of = |operations: Vec<Operation>| match operations.as_slice() {
        [Operation::UpdateUnit { unit, .. }] => *unit,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        unit_of(operations(&rename("team"), &inputs)),
        team.as_uuid()
    );
    assert_eq!(unit_of(operations(&rename("lab"), &inputs)), lab.as_uuid());
    assert!(matches!(
        operations(&rename("fresh"), &inputs).as_slice(),
        [Operation::CreateUnit(NewUnit { parent, .. })] if *parent == existing(team)
    ));
    assert_eq!(
        refusals(&rename("elsewhere"), &inputs),
        [(RefusalCode::Conflict, "unit.slug".into())]
    );
    assert_eq!(
        refusals(&rename("ana"), &inputs),
        [(RefusalCode::Conflict, "unit.slug".into())]
    );
}

#[test]
fn blueprint_plan_refuses_outside_target_moves_and_kind_conflicts() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let sibling = world.unit("sibling", world.root);
    world.agent("stranger", sibling);
    world.skill("theirs", sibling);
    world.skill("lab-skill", lab);
    let ana = world.person("ana");
    let _ = ana;
    world.unit("nested", lab);
    let inputs = world.inputs();
    let yaml = r#"
format_version: 1
unit:
  slug: team
  agents: [{slug: stranger}]
  skills:
    - {slug: theirs, name: T}
    - {slug: lab-skill, name: L}
  desks: [{slug: ana, name: Desk}]
  units:
    - slug: nested
"#;
    let mut found = refusals(yaml, &inputs);
    found.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        found,
        [
            (
                RefusalCode::OutsideTarget,
                "unit.agents[stranger].slug".into()
            ),
            (RefusalCode::Conflict, "unit.desks[ana].slug".into()),
            (
                RefusalCode::MoveUnsupported,
                "unit.skills[lab-skill].slug".into()
            ),
            (
                RefusalCode::OutsideTarget,
                "unit.skills[theirs].slug".into()
            ),
            (
                RefusalCode::MoveUnsupported,
                "unit.units[nested].slug".into()
            ),
        ]
    );
}

#[test]
fn blueprint_plan_root_restrictions() {
    let mut world = World::new();
    world.person("ana");
    let inputs = world.against(world.root);
    let found = refusals(
        "format_version: 1\nunit: {slug: company, members: [ana], desk: {name: D}, archived: true}\n",
        &inputs,
    );
    assert_eq!(
        found,
        [
            (RefusalCode::Invalid, "unit.archived".into()),
            (RefusalCode::RootMembership, "unit.members".into()),
            (RefusalCode::Invalid, "unit.desk".into()),
        ]
    );
}

#[test]
fn blueprint_plan_every_unknown_reference_is_reported_together() {
    let mut world = World::new();
    world.mcp("crm", world.team, "lookup");
    let inputs = world.inputs();
    let yaml = r#"
format_version: 1
unit:
  slug: team
  members: [nobody]
  agents:
    - slug: fresh
      name: Fresh
      model: {provider: anthropic, model: unknown}
      skills: [missing]
      tools:
        - {mcp: {connection: nowhere, operation: lookup}}
        - {mcp: {connection: crm, operation: absent}}
        - {existing: kept}
"#;
    let mut found = refusals(yaml, &inputs);
    found.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        found,
        [
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].model".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].skills[0]".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].tools[0].connection".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].tools[1].operation".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].tools[2]".into()
            ),
            (RefusalCode::UnknownReference, "unit.members[nobody]".into()),
        ]
    );
}

#[test]
fn blueprint_plan_collects_at_most_sixty_four_refusals() {
    let world = World::new();
    let inputs = world.inputs();
    let members: Vec<String> = (0..100).map(|index| format!("nobody{index}")).collect();
    let yaml = format!(
        "format_version: 1\nunit: {{slug: team, members: [{}]}}\n",
        members.join(", ")
    );
    let Err(refused) = planned(&yaml, &inputs) else {
        panic!()
    };
    assert_eq!(refused.list.len(), MAX_REFUSALS);
    assert!(refused.truncated);
}

/// D1.9: a removal costs 1, so one more removal than the budget is too large, and the budget
/// itself is not.
#[test]
fn blueprint_plan_refuses_a_plan_over_the_cost_budget() {
    let removals = |count: u32| {
        let mut world = World::new();
        let team = world.team;
        for index in 0..count {
            let person = world.person(&format!("p{index}"));
            world.member(team, person);
        }
        planned(
            "format_version: 1\nunit: {slug: team, members: []}\n",
            &world.inputs(),
        )
    };
    let at_budget = removals(MAX_PLAN_COST).expect("a plan at the budget is accepted");
    assert_eq!(
        at_budget.steps.len(),
        usize::try_from(MAX_PLAN_COST).unwrap()
    );
    let over: Vec<_> = removals(MAX_PLAN_COST + 1)
        .unwrap_err()
        .list
        .into_iter()
        .map(|refusal| (refusal.code, refusal.path))
        .collect();
    assert_eq!(over, [(RefusalCode::TooLarge, "unit".to_owned())]);
}

// ---------------------------------------------------------------------------------------------
// Archive and restore (02B.4, r2.4)

#[test]
fn blueprint_plan_archive_is_last_and_a_re_plan_of_an_archived_unit_is_empty() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let inputs = world.inputs();
    let yaml = "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, name: Closing, archived: true}\n";
    let operations = operations(yaml, &inputs);
    assert!(
        matches!(operations.last(), Some(Operation::ArchiveUnit { unit }) if *unit == lab.as_uuid())
    );
    assert!(matches!(
        operations.first(),
        Some(Operation::UpdateUnit { .. })
    ));

    world.archive(lab);
    let after = world.inputs();
    let Ok(plan) = planned(yaml, &after) else {
        panic!()
    };
    assert_eq!(plan.steps, Vec::new());
    assert_eq!(
        plan.skipped,
        [Skipped {
            path: "unit.units[lab]".into(),
            reason: "unit.archived",
        }]
    );
}

#[test]
fn blueprint_plan_restores_parents_first_and_refuses_a_child_under_an_archived_parent() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let bench = world.unit("bench", lab);
    world.archive(lab);
    world.archive(bench);
    let inputs = world.inputs();
    let both = "format_version: 1\nunit:\n  slug: team\n  units:\n    - slug: lab\n      archived: false\n      units: [{slug: bench, archived: false, name: Bench 2}]\n";
    let operations = operations(both, &inputs);
    assert_eq!(
        operations,
        [
            Operation::RestoreUnit {
                unit: lab.as_uuid()
            },
            Operation::RestoreUnit {
                unit: bench.as_uuid()
            },
            Operation::UpdateUnit {
                unit: bench.as_uuid(),
                changes: UnitChanges {
                    name: Some(Change {
                        from: "Unit bench".into(),
                        to: "Bench 2".into(),
                    }),
                    ..UnitChanges::default()
                },
            },
        ]
    );
    let lab_only_child =
        "format_version: 1\nunit:\n  slug: lab\n  units: [{slug: bench, archived: false}]\n";
    // An archived target that the document does not restore is refused (r2.4).
    assert_eq!(
        refusals(lab_only_child, &world.against(lab)),
        [(RefusalCode::UnitArchived, "unit".into())]
    );
    // Restored, its child may be restored under it.
    let restored = "format_version: 1\nunit:\n  slug: lab\n  archived: false\n  units: [{slug: bench, archived: false}]\n";
    assert_eq!(
        self::operations(restored, &world.against(lab)),
        [
            Operation::RestoreUnit {
                unit: lab.as_uuid()
            },
            Operation::RestoreUnit {
                unit: bench.as_uuid()
            },
        ]
    );
    let mut under_archived = world.inputs();
    under_archived.target = vec![
        world.department(bench).clone(),
        world.department(lab).clone(),
        world.department(team).clone(),
        world.department(world.root).clone(),
    ];
    assert_eq!(
        refusals(
            "format_version: 1\nunit: {slug: bench, archived: false}\n",
            &under_archived
        ),
        [(RefusalCode::UnitArchived, "unit.archived".into())]
    );
    assert_eq!(
        refusals(
            "format_version: 1\nunit: {slug: fresh, name: F}\n",
            &world.against(lab)
        ),
        [(RefusalCode::UnitArchived, "unit".into())],
        "a new unit under an archived target"
    );
}

// ---------------------------------------------------------------------------------------------
// Roles as the owner performs them (r2.3, r3.2, refinement 1)

fn sponsors_world() -> (World, [PrincipalId; 4]) {
    let mut world = World::new();
    let team = world.team;
    let ana = world.person("ana");
    let bo = world.person("bo");
    let cy = world.person("cy");
    let dee = world.person("dee");
    world.role(team, DepartmentRole::Lead, ana, false);
    world.role(team, DepartmentRole::Sponsor, bo, true);
    world.role(team, DepartmentRole::Sponsor, cy, false);
    (world, [ana, bo, cy, dee])
}

fn roles_yaml(roles: &str) -> String {
    format!("format_version: 1\nunit:\n  slug: team\n  roles: {roles}\n")
}

#[test]
fn blueprint_plan_a_lead_change_is_one_assignment_that_replaces() {
    let (world, [ana, _, _, dee]) = sponsors_world();
    let team = existing(world.team);
    assert_eq!(
        operations(&roles_yaml("{lead: dee}"), &world.inputs()),
        [Operation::AssignRole {
            unit: team.clone(),
            role: DepartmentRole::Lead,
            principal: PrincipalRef::Existing(dee),
            decider: false,
            replaces: Some(ana),
        }]
    );
    assert_eq!(
        operations(&roles_yaml("{lead: ''}"), &world.inputs()),
        [Operation::ClearRole {
            unit: team,
            role: DepartmentRole::Lead,
            principal: ana,
        }]
    );
}

#[test]
fn blueprint_plan_a_decider_change_assigns_first_and_removes_the_decider_last() {
    let (world, [_, bo, cy, dee]) = sponsors_world();
    let team = existing(world.team);
    let inputs = world.inputs();
    let assign = |principal, decider| Operation::AssignRole {
        unit: team.clone(),
        role: DepartmentRole::Sponsor,
        principal: PrincipalRef::Existing(principal),
        decider,
        replaces: None,
    };
    let clear = |principal| Operation::ClearRole {
        unit: team.clone(),
        role: DepartmentRole::Sponsor,
        principal,
    };
    // New decider with an informed sponsor present: no successor is ever needed.
    assert_eq!(
        operations(
            &roles_yaml("{sponsors: {decider: dee, informed: [cy]}}"),
            &inputs
        ),
        [assign(dee, true), clear(bo)]
    );
    // The set emptied: informed first, the decider last.
    assert_eq!(
        operations(
            &roles_yaml("{sponsors: {decider: '', informed: []}}"),
            &inputs
        ),
        [clear(cy), clear(bo)]
    );
    // Refinement 1: naming the informed sponsor as decider promotes it.
    assert_eq!(
        operations(&roles_yaml("{sponsors: {decider: cy}}"), &inputs),
        [assign(cy, true), clear(bo)]
    );
    // r3.2 row 1: decider stated, informed unstated: the old decider is dropped, informed kept.
    assert_eq!(
        operations(&roles_yaml("{sponsors: {decider: dee}}"), &inputs),
        [assign(dee, true), clear(bo)]
    );
    // An unchanged decider and a changed informed list.
    assert_eq!(
        operations(&roles_yaml("{sponsors: {informed: [dee]}}"), &inputs),
        [assign(dee, false), clear(cy)]
    );
}

#[test]
fn blueprint_plan_refuses_sponsor_sets_the_owner_cannot_reach() {
    let (world, _) = sponsors_world();
    let inputs = world.inputs();
    let path = |field: &str| format!("unit.roles.sponsors.{field}");
    // r3.2 row 2: no decider, live informed remain.
    assert_eq!(
        refusals(&roles_yaml("{sponsors: {decider: ''}}"), &inputs),
        [(RefusalCode::Invalid, path("decider"))]
    );
    // Row 3: the live decider listed as informed.
    assert_eq!(
        refusals(&roles_yaml("{sponsors: {informed: [bo]}}"), &inputs),
        [(RefusalCode::Invalid, path("informed"))]
    );
    // Holders without a decider, stated outright.
    assert_eq!(
        refusals(
            &roles_yaml("{sponsors: {decider: '', informed: [cy]}}"),
            &inputs
        ),
        [(RefusalCode::Invalid, path("decider"))]
    );
    // Row 4: no live decider, informed stated.
    let mut world = World::new();
    world.person("ana");
    let empty = world.inputs();
    assert_eq!(
        refusals(&roles_yaml("{sponsors: {informed: [ana]}}"), &empty),
        [(RefusalCode::Invalid, path("decider"))]
    );
    assert_eq!(
        operations(&roles_yaml("{sponsors: {informed: []}}"), &empty),
        Vec::new()
    );
}

// ---------------------------------------------------------------------------------------------
// Models, tools, skills and reach (r2.2, r2.5, r2.7)

#[test]
fn blueprint_plan_default_model_is_equal_updated_or_refused() {
    let mut world = World::new();
    let team = world.team;
    let helper = world.agent("helper", team);
    let agent_yaml = |model: &str| {
        format!(
            "format_version: 1\nunit:\n  slug: team\n  agents: [{{slug: helper, model: {model}}}]\n"
        )
    };
    assert_eq!(
        operations(&agent_yaml("default"), &world.inputs()),
        Vec::new()
    );
    world.agent_mut(helper).record.model = None;
    assert_eq!(
        operations(&agent_yaml("default"), &world.inputs()),
        Vec::new(),
        "unset counts as the default"
    );
    world.agent_mut(helper).record.model =
        Some((ModelProvider::from("openai"), ModelName::from("gpt-old")));
    let operations = operations(&agent_yaml("default"), &world.inputs());
    assert!(
        matches!(&operations[..], [Operation::UpdateAgent { changes, .. }]
        if changes.model == Some(Change {
            from: Some(PinnedModel { provider: "openai".into(), model: "gpt-old".into() }),
            to: Some(gpt()),
        }))
    );
    world.defaults.clear();
    assert_eq!(
        refusals(&agent_yaml("default"), &world.inputs()),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].model".into()
        )]
    );
}

#[test]
fn blueprint_plan_a_model_outside_the_agents_reach_is_refused() {
    let mut world = World::new();
    let team = world.team;
    let sibling = world.unit("sibling", world.root);
    world.agent("helper", team);
    world.inputs.models.push(ReadyModel {
        provider: ModelProvider::from("anthropic"),
        model: ModelName::from("claude"),
        unit: sibling,
    });
    let yaml = "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: helper, model: {provider: anthropic, model: claude}}]\n";
    assert_eq!(
        refusals(yaml, &world.inputs()),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].model".into()
        )]
    );
}

#[test]
fn blueprint_plan_an_older_mcp_version_re_plans_to_the_current_one() {
    let mut world = World::new();
    let team = world.team;
    let helper = world.agent("helper", team);
    let (connection, current) = world.mcp("crm", team, "lookup");
    let old = Uuid::new_v4();
    world.agent_mut(helper).record.bindings = vec![BindingRecord::Mcp {
        alias: alias("crm_lookup"),
        connection: McpConnectionSlug::from("crm"),
        operation: TypeName::parse("lookup").unwrap(),
        connection_id: connection,
        reviewed_version: old,
        remote_name: "lookup".into(),
    }];
    let yaml = "format_version: 1\nunit:\n  slug: team\n  agents:\n    - slug: helper\n      tools: [{mcp: {connection: crm, operation: lookup}, alias: crm_lookup}]\n";
    let operations = operations(yaml, &world.inputs());
    let [Operation::UpdateAgent { changes, .. }] = operations.as_slice() else {
        panic!("{operations:?}")
    };
    let tools = changes.tools.as_ref().unwrap();
    assert!(
        matches!(&tools.to[..], [ResolvedTool::Mcp { reviewed_version, .. }] if *reviewed_version == current)
    );
    assert!(
        matches!(&tools.from[..], [ResolvedTool::Mcp { reviewed_version, .. }] if *reviewed_version == old)
    );
    // `existing` keeps the binding as it is, and refuses one whose connection was deleted.
    let keep = "format_version: 1\nunit:\n  slug: team\n  agents: [{slug: helper, tools: [{existing: crm_lookup}]}]\n";
    assert_eq!(self::operations(keep, &world.inputs()), Vec::new());
    world.inputs.mcp_connections.clear();
    assert_eq!(
        refusals(keep, &world.inputs()),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].tools[0]".into()
        )]
    );
}

#[test]
fn blueprint_plan_reach_follows_the_placements_the_plan_adds_and_removes() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let sibling = world.unit("sibling", team);
    let helper = world.agent("helper", lab);
    world.skill("sibling-skill", sibling);
    let lab_skill = world.skill("lab-skill", lab);
    world.give_skill(helper, lab_skill);
    let inputs = world.inputs();
    // The skill of `sibling` is reached once the plan moves the agent there (one home, plan 11
    // 02A); the lab's skill is then out of its reach.
    let moved = r#"
format_version: 1
unit:
  slug: team
  units:
    - slug: sibling
      agents: [{slug: helper, skills: [sibling-skill]}]
"#;
    let operations = operations(moved, &inputs);
    assert!(matches!(operations[0], Operation::AddMember { .. }));
    assert!(matches!(operations[1], Operation::UpdateAgent { .. }));
    assert_eq!(
        operations.len(),
        2,
        "no removal from the old home: {operations:?}"
    );
    let left = moved.replace(
        "skills: [sibling-skill]",
        "skills: [lab-skill, sibling-skill]",
    );
    assert_eq!(
        refusals(&left, &inputs),
        [(
            RefusalCode::UnknownReference,
            "unit.units[sibling].agents[helper].skills[0]".into()
        )]
    );
    // Not reached without it.
    let unreached = "format_version: 1\nunit:\n  slug: lab\n  agents: [{slug: helper, skills: [lab-skill, sibling-skill]}]\n";
    assert_eq!(
        refusals(unreached, &world.against(lab)),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].skills[1]".into()
        )]
    );
    // Moving it away from the only placement that reached its unstated skill is refused.
    let removed = r#"
format_version: 1
unit:
  slug: team
  units:
    - {slug: lab, members: []}
    - slug: sibling
      agents: [{slug: helper}]
"#;
    assert_eq!(
        refusals(removed, &world.inputs()),
        [(
            RefusalCode::UnknownReference,
            "unit.units[sibling].agents[helper].skills".into()
        )]
    );
}

#[test]
fn blueprint_plan_a_role_holding_counts_as_a_placement_for_reach() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let other = world.unit("other", team);
    let helper = world.agent("helper", other);
    world.role(lab, DepartmentRole::Lead, helper, false);
    world.skill("lab-skill", lab);
    let yaml = "format_version: 1\nunit:\n  slug: team\n  units:\n    - slug: other\n      agents: [{slug: helper, skills: [lab-skill]}]\n";
    assert!(matches!(
        operations(yaml, &world.inputs()).as_slice(),
        [Operation::UpdateAgent { .. }]
    ));
}

// ---------------------------------------------------------------------------------------------
// Digest (02B.7)

fn digest(yaml: &str, inputs: &PlanInputs) -> String {
    planned(yaml, inputs).unwrap().plan_digest
}

#[test]
fn blueprint_plan_digest_follows_touched_rows_and_the_document_only() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let helper = world.agent("helper", team);
    let skill = world.skill("craft", team);
    let _ = helper;
    let yaml = "format_version: 1\nunit:\n  slug: team\n  name: Renamed\n  agents: [{slug: helper, skills: [craft]}]\n";
    let base = world.inputs();
    let first = digest(yaml, &base);
    assert_eq!(first, digest(yaml, &base), "equal inputs, equal digests");

    let mut touched = world.inputs();
    touched
        .units
        .iter_mut()
        .find(|unit| unit.department.id == team)
        .unwrap()
        .department
        .name = "Someone else's".into();
    assert_ne!(first, digest(yaml, &touched), "a touched field changed");

    let mut repointed = world.inputs();
    repointed
        .skills
        .iter_mut()
        .find(|row| row.id == skill)
        .unwrap()
        .id = Uuid::new_v4();
    assert_ne!(
        first,
        digest(yaml, &repointed),
        "the slug points at another row"
    );

    assert_ne!(
        first,
        digest(&yaml.replace("Renamed", "Renamed again"), &base)
    );

    let mut untouched = world.inputs();
    untouched
        .units
        .iter_mut()
        .find(|unit| unit.department.id == lab)
        .unwrap()
        .department
        .name = "Lab renamed".into();
    assert_eq!(
        first,
        digest(yaml, &untouched),
        "an untouched entity does not enter"
    );
}

#[test]
fn blueprint_plan_digest_excludes_the_viewer_mark_and_skipped_units() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    world.archive(lab);
    let inputs = world.inputs();
    let yaml = |name: &str| {
        format!(
            "format_version: 1\nunit:\n  slug: team\n  name: Renamed\n  units: [{{slug: lab, name: {name}}}]\n"
        )
    };
    let plan = planned(&yaml("One"), &inputs).unwrap();
    assert_eq!(plan.skipped.len(), 1);
    let other = planned(&yaml("Two"), &inputs).unwrap();
    // The documents differ, so the digests differ only through the document digest.
    assert_ne!(plan.document_digest, other.document_digest);
    assert_eq!(plan.steps, other.steps);
    // `permitted` is computed per viewer outside the plan, from the same steps.
    // A unit's settings are its parent manager's to change (gate 10B-P03-D1 r2.1): the root here.
    let viewer = |managed: &[DepartmentId], owner: bool| super::Viewer {
        managed: managed.iter().copied().collect(),
        owner,
        company_admin: owner,
        principal: None,
    };
    assert!(matches!(
        plan.steps[0].operation,
        Operation::UpdateUnit { .. }
    ));
    assert!(super::permitted(
        &plan.steps[0],
        &viewer(&[world.root, team], false),
        &inputs
    ));
    assert!(!super::permitted(
        &plan.steps[0],
        &viewer(&[team], false),
        &inputs
    ));
    assert!(!super::permitted(
        &plan.steps[0],
        &viewer(&[], false),
        &inputs
    ));
    // A role at the root is the owner's alone, whoever else manages the root.
    let ana = world.person("ana");
    let _ = ana;
    let at_root = world.against(world.root);
    let root_slug = world.department(world.root).slug.to_string();
    let lead = planned(
        &format!("format_version: 1\nunit:\n  slug: {root_slug}\n  roles: {{lead: ana}}\n"),
        &at_root,
    )
    .unwrap();
    assert_eq!(lead.steps[0].authority, Authority::Owner);
    assert!(!super::permitted(
        &lead.steps[0],
        &viewer(&[world.root], false),
        &at_root
    ));
    assert!(super::permitted(
        &lead.steps[0],
        &viewer(&[], true),
        &at_root
    ));
    let encoded = serde_json::to_value(&plan.steps[0]).unwrap();
    assert!(
        encoded.get("authority").is_some(),
        "authority is digested with the operation"
    );
    assert!(encoded.get("permitted").is_none());
}

// ---------------------------------------------------------------------------------------------
// Names (the read key)

#[test]
fn blueprint_plan_names_list_what_the_document_uses_and_which_lists_it_states() {
    let document = parse(
        br#"
format_version: 1
unit:
  slug: team
  members: [ana]
  agents:
    - slug: helper
      skills: [craft]
      tools: [{mcp: {connection: crm, operation: lookup}}]
  units: [{slug: lab, roles: {lead: bo}}]
"#,
        Encoding::Yaml,
    )
    .unwrap();
    let names = names(&document);
    assert_eq!(
        names
            .units
            .iter()
            .map(|unit| (unit.slug.to_string(), unit.members, unit.roles))
            .collect::<Vec<_>>(),
        [("team".into(), true, false), ("lab".into(), false, true)]
    );
    assert_eq!(names.addresses, ["ana", "bo", "helper", "lab", "team"]);
    assert_eq!(
        names.skills,
        [crate::entities::value_objects::SkillSlug::from("craft")]
    );
    assert_eq!(names.mcp_operations, ["lookup"]);
}

// ---------------------------------------------------------------------------------------------
// Batch review 10B-P02-B1-R1: own-desk addresses (F1), unstated resources at the end reach (F2),
// defaulted tool aliases (F4).

#[test]
fn blueprint_plan_refuses_a_desk_room_or_agent_at_a_units_own_desk_address() {
    let world = World::new();
    let inputs = world.inputs();
    // An existing unit's own desk is stated under `desk`, never as a `desks` entry.
    let listed = "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: team, name: Team}]\n";
    assert_eq!(
        refusals(listed, &inputs),
        [(RefusalCode::Conflict, "unit.desks[team].slug".into())]
    );
    // A unit the plan creates gets its own desk at its slug: nothing else in the document may
    // take that address, a room or an agent alike.
    for claim in [
        "rooms: [{slug: crew, name: Crew}]",
        "agents: [{slug: crew, name: Crew}]",
    ] {
        let taken = format!(
            "format_version: 1\nunit:\n  slug: team\n  {claim}\n  units:\n    - {{slug: crew, name: Crew}}\n"
        );
        assert_eq!(
            refusals(&taken, &inputs),
            [(RefusalCode::Conflict, "unit.units[crew].slug".into())],
            "{claim}"
        );
    }
    // Stating the desk's own slug frees the unit's.
    let renamed = "format_version: 1\nunit:\n  slug: team\n  rooms: [{slug: crew, name: Crew}]\n  units:\n    - {slug: crew, name: Crew, desk: {slug: crew-desk}}\n";
    assert!(planned(renamed, &inputs).is_ok());
}

#[test]
fn blueprint_plan_a_removed_placement_checks_the_unstated_model_and_http_tools() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let sibling = world.unit("sibling", team);
    // Homed in `sibling`, whose model and HTTP connection it uses; the documents move it to `lab`.
    let helper = world.agent("helper", lab);
    world.member(sibling, helper);
    world.inputs.models.push(ReadyModel {
        provider: ModelProvider::from("anthropic"),
        model: ModelName::from("claude"),
        unit: sibling,
    });
    let weather = Uuid::new_v4();
    world.inputs.http_connections.push(
        crate::application::ports::blueprint::HttpConnectionRecord {
            id: weather,
            slug: crate::entities::value_objects::HttpConnectionSlug::from("weather"),
            origin: "https://weather.example.com".into(),
            unit: sibling,
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            enabled: true,
            ready: true,
            operations: vec![TypeName::parse("weather.get").unwrap()],
        },
    );
    let record = &mut world.agent_mut(helper).record;
    record.model = Some((ModelProvider::from("anthropic"), ModelName::from("claude")));
    record.bindings = vec![
        BindingRecord::Http {
            alias: alias("weather"),
            connection: crate::entities::value_objects::HttpConnectionSlug::from("weather"),
            operation: TypeName::parse("weather.get").unwrap(),
            connection_id: weather,
        },
        // A workflow tool is reached company-wide: never outside the reach.
        BindingRecord::Workflow {
            alias: alias("summarize"),
            binding: Uuid::new_v4(),
        },
    ];
    let inputs = world.inputs();
    let removed = "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, agents: [{slug: helper}]}\n    - {slug: sibling, members: []}\n";
    let mut found = refusals(removed, &inputs);
    found.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(
        found,
        [
            (
                RefusalCode::UnknownReference,
                "unit.units[lab].agents[helper].model".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.units[lab].agents[helper].tools".into()
            ),
        ]
    );
    // Kept by name, the HTTP tool is checked at its grant; a stated model replaces the old one.
    let kept = "format_version: 1\nunit:\n  slug: team\n  units:\n    - slug: lab\n      agents:\n        - slug: helper\n          model: {provider: openai, model: gpt-4o}\n          tools: [{existing: weather}, {existing: summarize}]\n    - {slug: sibling, members: []}\n";
    assert_eq!(
        refusals(kept, &inputs),
        [(
            RefusalCode::UnknownReference,
            "unit.units[lab].agents[helper].tools[0]".into()
        )]
    );
    // Without the move both are reached, and nothing changes.
    let stays = "format_version: 1\nunit:\n  slug: sibling\n  agents: [{slug: helper, tools: [{existing: weather}, {existing: summarize}]}]\n";
    assert_eq!(operations(stays, &world.against(sibling)), Vec::new());
    // A disabled HTTP connection is absent from PlanInputs.http_connections and cannot be kept.
    world.inputs.http_connections.clear();
    assert_eq!(
        refusals(stays, &world.against(sibling)),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].tools[0]".into()
        )]
    );
}

#[test]
fn blueprint_plan_refuses_two_tools_whose_defaulted_aliases_meet() {
    let mut world = World::new();
    let team = world.team;
    world.agent("helper", team);
    world.mcp("crm", team, "lookup");
    world.mcp("erp", team, "lookup");
    let yaml = "format_version: 1\nunit:\n  slug: team\n  agents:\n    - slug: helper\n      tools:\n        - {mcp: {connection: crm, operation: lookup}}\n        - {mcp: {connection: erp, operation: lookup}}\n";
    assert_eq!(
        refusals(yaml, &world.inputs()),
        [(
            RefusalCode::Invalid,
            "unit.agents[helper].tools[1].alias".into()
        )]
    );
    let named = yaml.replace(
        "operation: lookup}}\n        - {mcp: {connection: erp",
        "operation: lookup}, alias: crm_lookup}\n        - {mcp: {connection: erp",
    );
    assert!(planned(&named, &world.inputs()).is_ok());
}

/// The shipped catalogue, as the use cases hold it.
fn catalogue() -> crate::application::workflow::templates::TemplateCatalogue {
    crate::application::workflow::templates::TemplateCatalogue::shipped(
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
    )
    .unwrap()
}

// ---------------------------------------------------------------------------------------------
// Bindings (plan 10 p04 B1)

/// The team's own desk with a lead agent `scout`, the viewer `ana`, and `live` on the desk.
fn binding_world(
    live: impl FnOnce(&mut World, Uuid, PrincipalId, PrincipalId) -> Vec<PlanBinding>,
) -> PlanInputs {
    let mut world = World::new();
    let team = world.team;
    let scout = world.agent("scout", team);
    world.role(team, DepartmentRole::Lead, scout, false);
    let ana = world.person("ana");
    let desk = world.unit_ref(team).own_desk.unwrap();
    let bindings = live(&mut world, desk, scout, ana);
    let mut inputs = world.inputs();
    inputs.actor = Some(ana);
    inputs.bindings = bindings;
    inputs
}

fn own_desk_bindings(entries: &str) -> String {
    format!("format_version: 1\nunit:\n  slug: team\n  desk:\n    bindings:\n{entries}")
}

#[test]
fn blueprint_plan_binding_a_reply_change_names_no_person_and_its_digest_no_viewer() {
    use crate::application::blueprint::document::ReplySpec;
    use crate::application::blueprint::export_tests::live_binding;
    let inputs = binding_world(|_, desk, scout, ana| {
        vec![live_binding(
            desk,
            LiveBindingForm::Responder {
                agent: scout,
                reply: ReplySpec::Autonomous,
                steps: Vec::new(),
            },
            ana,
        )]
    });
    let source = own_desk_bindings("      - responder: {agent: scout, reply: reviewed}\n");
    let planned = operations(&source, &inputs);
    let [Operation::UpdateBinding { changes, .. }] = planned.as_slice() else {
        panic!("{planned:#?}");
    };
    assert_eq!(
        changes.responder.as_ref().unwrap().to.reply,
        ReplySpec::Reviewed
    );
    assert_eq!(
        changes.params, None,
        "apply derives the reviewer: the plan, and so its digest, names no person (R1-F3)"
    );
    let mut other = inputs.clone();
    other.actor = Some(PrincipalId::new(Uuid::new_v4()));
    assert_eq!(digest(&source, &inputs), digest(&source, &other));
    // Unchanged, it plans nothing.
    assert_eq!(
        operations(
            &own_desk_bindings("      - responder: {agent: scout, reply: autonomous}\n"),
            &inputs
        ),
        Vec::new()
    );
}

#[test]
fn blueprint_plan_binding_refuses_an_edited_responder_an_ambiguous_key_and_a_held_run_as() {
    use crate::application::blueprint::export_tests::live_binding;
    let edited = binding_world(|_, desk, scout, ana| {
        vec![live_binding(
            desk,
            LiveBindingForm::EditedResponder { agent: scout },
            ana,
        )]
    });
    let codes = |source: &str, inputs: &PlanInputs| -> Vec<RefusalCode> {
        refusals(source, inputs)
            .into_iter()
            .map(|(code, _)| code)
            .collect()
    };
    assert!(
        codes(
            &own_desk_bindings("      - responder: {agent: scout, reply: autonomous}\n"),
            &edited
        )
        .contains(&RefusalCode::Conflict)
    );

    let template = || LiveBindingForm::Template {
        name: "role-lead-response".into(),
    };
    let ambiguous = binding_world(|_, desk, _, ana| {
        vec![
            live_binding(desk, template(), ana),
            live_binding(desk, template(), ana),
        ]
    });
    let stated = own_desk_bindings("      - template: {name: role-lead-response}\n");
    assert!(codes(&stated, &ambiguous).contains(&RefusalCode::AmbiguousBinding));

    let held = binding_world(|world, desk, _, ana| {
        world.person("bob");
        let mut binding = live_binding(desk, template(), ana);
        binding.resources.insert(
            crate::domain::workflow::ResourceName::parse("api").unwrap(),
            crate::application::ports::blueprint::LiveBindingResource::Opaque {
                id: Uuid::new_v4(),
            },
        );
        vec![binding]
    });
    let mut held = held;
    // `bob` may run it (an admin, r2.3), so only the resources refuse the move.
    let bob = held
        .principals
        .iter()
        .find(|principal| {
            principal
                .slug
                .as_ref()
                .is_some_and(|slug| slug.as_str() == "bob")
        })
        .unwrap()
        .id;
    held.managers.push(PersonManagement {
        principal: bob,
        owner_or_admin: true,
        units: Vec::new(),
    });
    let moved =
        own_desk_bindings("      - template: {name: role-lead-response}\n        run_as: bob\n");
    assert!(
        codes(&moved, &held).contains(&RefusalCode::BindingResources),
        "a run-as change on a binding holding resources: {:?}",
        refusals(&moved, &held)
    );
}

#[test]
fn blueprint_plan_digest_follows_a_binding_steps_stated_settings() {
    let inputs = binding_world(|_, _, _, _| Vec::new());
    let active = own_desk_bindings("      - responder: {agent: scout, reply: autonomous}\n");
    let paused = own_desk_bindings(
        "      - responder: {agent: scout, reply: autonomous}\n        active: false\n",
    );
    assert_eq!(digest(&active, &inputs), digest(&active, &inputs));
    assert_ne!(digest(&active, &inputs), digest(&paused, &inputs));
    let kinds: Vec<_> = steps(&paused, &inputs)
        .into_iter()
        .filter(|step| {
            matches!(
                step.operation,
                Operation::CreateBinding { active: false, .. }
            )
        })
        .collect();
    assert_eq!(kinds.len(), 1, "a paused new binding is created paused");
}

#[path = "plan_procedure_tests.rs"]
mod procedures;

#[path = "plan_agent_rules_tests.rs"]
mod agent_rules;

/// Plan 11 02A.1 (gate D1.9): a document places an agent in one unit; a move into another unit
/// carries the agent's own authority and removes nothing from the old home; dropping an agent
/// from a stated list without placing it elsewhere is refused.
#[test]
fn agent_home_blueprint_one_home_moves_and_refusals() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let sibling = world.unit("sibling", team);
    let helper = world.agent("helper", lab);
    let agent = world.agent_mut(helper).record.id;
    let inputs = world.inputs();

    // Two homes in one document.
    let twice = "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, agents: [{slug: helper}]}\n    - {slug: sibling, members: [helper]}\n";
    assert_eq!(
        refusals(twice, &inputs),
        [(RefusalCode::Conflict, "unit.units[sibling].members".into())]
    );

    // A move: one AddMember, needing the destination's and the agent's manager.
    let moved = "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, members: []}\n    - {slug: sibling, members: [helper]}\n";
    let planned = steps(moved, &inputs);
    assert_eq!(planned.len(), 1, "{planned:?}");
    assert_eq!(
        planned[0].operation,
        Operation::AddMember {
            unit: UnitRef::Existing(sibling.as_uuid()),
            principal: PrincipalRef::Existing(helper),
        }
    );
    assert_eq!(
        planned[0].authority,
        Authority::All(vec![
            Authority::Unit(UnitRef::Existing(sibling.as_uuid())),
            Authority::Agent(agent),
        ])
    );
    let viewer = |managed: &[DepartmentId]| super::Viewer {
        managed: managed.iter().copied().collect(),
        owner: false,
        company_admin: false,
        principal: None,
    };
    assert!(
        !super::permitted(&planned[0], &viewer(&[sibling]), &inputs),
        "not the agent's manager"
    );
    assert!(super::permitted(
        &planned[0],
        &viewer(&[sibling, lab]),
        &inputs
    ));

    // Dropped from its home's stated list and placed nowhere else.
    let dropped = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: lab, members: []}]\n";
    assert_eq!(
        refusals(dropped, &inputs),
        [(RefusalCode::Conflict, "unit.units[lab].members".into())]
    );
}

/// Gate D1.9 (11A-P02-B1-R1-F4): a role step and a unit created with a lead, naming an existing
/// agent, carry that agent's own authority; an agent homed outside the target is no exception.
#[test]
fn agent_home_blueprint_role_and_created_lead_carry_the_agents_authority() {
    let mut world = World::new();
    let team = world.team;
    let lab = world.unit("lab", team);
    let sibling = world.unit("sibling", team);
    let helper = world.agent("helper", lab);
    let helper_id = world.agent_mut(helper).record.id;
    let scout = world.agent("scout", world.root);
    let scout_id = world.agent_mut(scout).record.id;
    let inputs = world.inputs();
    let viewer = |managed: &[DepartmentId]| super::Viewer {
        managed: managed.iter().copied().collect(),
        owner: false,
        company_admin: false,
        principal: None,
    };

    // A reviewer homed at the root, outside the target `team`.
    let reviewer = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: sibling, roles: {reviewers: [scout]}}]\n";
    let planned = steps(reviewer, &inputs);
    let [assign] = planned
        .iter()
        .filter(|step| matches!(step.operation, Operation::AssignRole { .. }))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one role step: {planned:?}")
    };
    // A role in `sibling` is written by its parent's manager (plan 10), and here also the agent's.
    assert_eq!(
        assign.authority,
        Authority::All(vec![
            Authority::Unit(UnitRef::Existing(team.as_uuid())),
            Authority::Agent(scout_id),
        ])
    );
    assert!(!super::permitted(
        assign,
        &viewer(&[team, sibling]),
        &inputs
    ));
    assert!(super::permitted(
        assign,
        &viewer(&[team, world.root]),
        &inputs
    ));

    // A new unit led by an agent homed in `lab`.
    let created = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: goal, name: Goal, roles: {lead: helper}}]\n";
    let planned = steps(created, &inputs);
    let [create] = planned
        .iter()
        .filter(|step| matches!(step.operation, Operation::CreateUnit(_)))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one create: {planned:?}")
    };
    assert_eq!(
        create.authority,
        Authority::All(vec![
            Authority::Unit(UnitRef::Existing(team.as_uuid())),
            Authority::Agent(helper_id),
        ])
    );
    assert!(!super::permitted(create, &viewer(&[team]), &inputs));
    assert!(super::permitted(create, &viewer(&[team, lab]), &inputs));
    assert!(
        !planned
            .iter()
            .any(|step| matches!(step.operation, Operation::AssignRole { .. })),
        "the create carries the lead"
    );
}

// ---------------------------------------------------------------------------------------------
// Request rules (plan 11 D1.8, notice 11A-C001)

impl World {
    /// `unit` as a unit a request rule may name.
    fn askable(&mut self, unit: DepartmentId) {
        let department = self.department(unit).clone();
        self.inputs.request_units.push(RequestUnit {
            id: unit,
            slug: department.slug.clone(),
            archived: department.is_archived(),
        });
    }
}

fn request_steps(steps: Vec<Step>) -> Vec<(String, Option<i16>, Option<i16>, Authority)> {
    let mut rules: Vec<_> = steps
        .into_iter()
        .filter_map(|step| match step.operation {
            Operation::SetRequestRule {
                asking_slug,
                from,
                to,
                ..
            } => Some((
                asking_slug.to_string(),
                from.map(|level| level.as_i16()),
                to.map(|level| level.as_i16()),
                step.authority,
            )),
            _ => None,
        })
        .collect();
    rules.sort_by(|left, right| left.0.cmp(&right.0));
    rules
}

/// A stated `requests` set replaces the live one rule by rule: a new rule from an existing unit
/// and from one the document creates, an unchanged one untouched, one left out removed. A set
/// rule needs the unit's management and the level; a removal the management only.
#[test]
fn blueprint_plan_requests_replace_the_live_rules() {
    use crate::entities::access_level::AccessLevel as L;
    let mut world = World::new();
    let team = world.team;
    let root = world.root;
    let [sales, legal, old] = ["sales", "legal", "old"].map(|slug| world.unit(slug, root));
    for unit in [sales, legal, old] {
        world.askable(unit);
    }
    world.unit_mut(team).requests = vec![
        RequestRecord {
            from: legal,
            from_slug: "legal".into(),
            max_level: L::L2,
        },
        RequestRecord {
            from: old,
            from_slug: "old".into(),
            max_level: L::L1,
        },
    ];
    let inputs = world.inputs();
    let yaml = "format_version: 1\nunit:\n  slug: team\n  requests: [{from: sales, max_level: 3}, \
                {from: legal, max_level: 2}, {from: ops, max_level: 1}]\n  units: [{slug: ops, name: Ops}]\n";
    let team_unit = Authority::Unit(existing(team));
    let set = |level: L| Authority::All(vec![team_unit.clone(), Authority::Level(level)]);
    assert_eq!(
        request_steps(steps(yaml, &inputs)),
        [
            ("old".to_owned(), Some(1), None, team_unit.clone()),
            ("ops".to_owned(), None, Some(1), set(L::L1)),
            ("sales".to_owned(), None, Some(3), set(L::L3)),
        ]
    );
    // The new unit's rule follows its creation.
    let all = steps(yaml, &inputs);
    let created = all
        .iter()
        .position(|step| matches!(step.operation, Operation::CreateUnit(_)))
        .unwrap();
    let ruled = all
        .iter()
        .position(|step| {
            matches!(&step.operation, Operation::SetRequestRule { asking: UnitRef::New(slug), .. } if slug.as_str() == "ops")
        })
        .unwrap();
    assert!(created < ruled);
    // An unstated `requests` leaves the live rules alone.
    assert!(request_steps(steps("format_version: 1\nunit: {slug: team}\n", &inputs)).is_empty());
}

/// A rule naming no existing unit and none the document creates is refused; an archived unit
/// takes no new or changed rule but keeps an unchanged one; parse refuses a rule naming the unit
/// itself and a second rule for one unit.
#[test]
fn blueprint_plan_requests_refuse_missing_and_archived_units() {
    use crate::entities::access_level::AccessLevel as L;
    let mut world = World::new();
    let team = world.team;
    let root = world.root;
    let shelved = world.unit("shelved", root);
    world.unit_mut(shelved).department.archived = Some(crate::entities::department::UnitArchive {
        at: chrono::Utc::now(),
        by: crate::entities::creation::CreationProvenance::system(),
    });
    world.askable(shelved);
    world.unit_mut(team).requests = vec![RequestRecord {
        from: shelved,
        from_slug: "shelved".into(),
        max_level: L::L2,
    }];
    let inputs = world.inputs();
    assert_eq!(
        refusals(
            "format_version: 1\nunit: {slug: team, requests: [{from: nowhere, max_level: 1}]}\n",
            &inputs
        ),
        [(
            RefusalCode::UnknownReference,
            "unit.requests[0].from".to_owned()
        )]
    );
    assert_eq!(
        refusals(
            "format_version: 1\nunit: {slug: team, requests: [{from: shelved, max_level: 4}]}\n",
            &inputs
        ),
        [(
            RefusalCode::UnitArchived,
            "unit.requests[0].from".to_owned()
        )]
    );
    assert!(
        request_steps(steps(
            "format_version: 1\nunit: {slug: team, requests: [{from: shelved, max_level: 2}]}\n",
            &inputs
        ))
        .is_empty()
    );
    for refused in [
        "format_version: 1\nunit: {slug: team, requests: [{from: team, max_level: 1}]}\n",
        "format_version: 1\nunit: {slug: team, requests: [{from: a, max_level: 1}, {from: a, max_level: 2}]}\n",
        "format_version: 1\nunit: {slug: team, requests: [{from: a, max_level: 10}]}\n",
    ] {
        assert!(
            parse(refused.as_bytes(), Encoding::Yaml).is_err(),
            "{refused}"
        );
    }
}

/// A set rule is permitted to the unit's manager whose level reaches it, or to the owner; a
/// removal to the manager whatever their level.
#[test]
fn blueprint_plan_requests_permitted_up_to_the_viewers_level() {
    use crate::entities::access_level::AccessLevel as L;
    let mut world = World::new();
    let team = world.team;
    let sales = world.unit("sales", world.root);
    world.askable(sales);
    let mut inputs = world.inputs();
    inputs.actor_level = L::L2;
    let plan = planned(
        "format_version: 1\nunit: {slug: team, requests: [{from: sales, max_level: 3}]}\n",
        &inputs,
    )
    .unwrap();
    let step = plan
        .steps
        .iter()
        .find(|step| matches!(step.operation, Operation::SetRequestRule { .. }))
        .unwrap();
    let viewer = |managed: &[DepartmentId], owner: bool| super::Viewer {
        managed: managed.iter().copied().collect(),
        owner,
        company_admin: owner,
        principal: None,
    };
    assert!(!super::permitted(step, &viewer(&[team], false), &inputs));
    assert!(super::permitted(step, &viewer(&[team], true), &inputs));
    inputs.actor_level = L::L3;
    assert!(super::permitted(step, &viewer(&[team], false), &inputs));
    assert!(!super::permitted(step, &viewer(&[], false), &inputs));
}

/// An export carries a unit's rules, and planning it back changes nothing.
#[test]
fn blueprint_plan_roundtrip_carries_request_rules() {
    let mut state = built().state;
    let root = department("company", None);
    state.units[0].department.parent_id = Some(root.id);
    let asking = state.units[1].department.clone();
    state.units[0].requests = vec![RequestRecord {
        from: asking.id,
        from_slug: asking.slug.clone(),
        max_level: crate::entities::access_level::AccessLevel::L4,
    }];
    let yaml = exported_yaml(&state);
    assert!(
        yaml.contains(&format!("from: {}", asking.slug)) && yaml.contains("max_level: 4"),
        "{yaml}"
    );
    let team = state.units[0].department.id;
    let inputs = state_inputs(&state, std::slice::from_ref(&root), team);
    assert_eq!(steps(&yaml, &inputs), Vec::new());
}

#[test]
fn blueprint_http_grant_parse_plan_callouts_and_refusals() {
    use crate::application::blueprint::preview;
    use crate::application::ports::blueprint::HttpConnectionRecord;
    use crate::entities::access_level::AccessLevel;
    use crate::entities::value_objects::HttpConnectionSlug;

    let mut world = World::new();
    let team = world.team;
    let other = world.unit("other", world.root);
    let stripe_id = Uuid::new_v4();
    let other_id = Uuid::new_v4();
    world.inputs.http_connections.push(HttpConnectionRecord {
        id: stripe_id,
        slug: HttpConnectionSlug::from("stripe-eu"),
        origin: "https://eu.stripe.example.com".into(),
        unit: team,
        access_level: AccessLevel::L2,
        enabled: true,
        ready: true,
        operations: vec![TypeName::parse("invoices.get").unwrap()],
    });
    world.inputs.http_connections.push(HttpConnectionRecord {
        id: other_id,
        slug: HttpConnectionSlug::from("other-api"),
        origin: "https://other.example.com".into(),
        unit: other,
        access_level: AccessLevel::L1,
        enabled: true,
        ready: true,
        operations: vec![TypeName::parse("records.get").unwrap()],
    });
    let inputs = world.inputs();

    // Valid HTTP grant plans ResolvedTool::Http and calls out slug, access level, and operation.
    let valid = r#"
format_version: 1
unit:
  slug: team
  agents:
    - slug: billing-bot
      name: Billing Bot
      tools:
        - http: { connection: stripe-eu, operation: invoices.get }
          alias: get_invoice
"#;
    let plan = planned(valid, &inputs).unwrap();
    let create_step = plan
        .steps
        .iter()
        .find(|step| matches!(step.operation, Operation::CreateAgent(_)))
        .expect("create_agent step");
    let Operation::CreateAgent(agent) = &create_step.operation else {
        unreachable!();
    };
    assert_eq!(
        agent.tools,
        vec![ResolvedTool::Http {
            alias: alias("get_invoice"),
            connection: stripe_id,
            operation: TypeName::parse("invoices.get").unwrap(),
        }]
    );
    let notes = preview::callouts(&create_step.operation, &inputs, None);
    assert!(
        notes.iter().any(|note| note.contains("stripe-eu")
            && note.contains("access level 2")
            && note.contains("invoices.get")),
        "expected HTTP tool callout with slug, access level, and operation: {notes:?}"
    );

    // Invalid slug and combined http+mcp refused at parse.
    assert!(
        parse(
            br#"format_version: 1
unit:
  slug: team
  agents:
    - slug: bad
      name: Bad
      tools: [{http: {connection: "Bad_Slug", operation: invoices.get}}]"#,
            Encoding::Yaml,
        )
        .is_err()
    );
    assert!(parse(
        br#"format_version: 1
unit:
  slug: team
  agents:
    - slug: bad
      name: Bad
      tools: [{http: {connection: stripe-eu, operation: invoices.get}, mcp: {connection: crm, operation: lookup}}]"#,
        Encoding::Yaml,
    )
    .is_err());

    // Unknown slug, unknown/revoked operation, and out-of-unit connection refused at plan.
    let bad_slug = r#"
format_version: 1
unit:
  slug: team
  agents:
    - slug: bot
      name: Bot
      tools:
        - http: { connection: missing-api, operation: invoices.get }
"#;
    assert_eq!(
        refusals(bad_slug, &inputs),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[bot].tools[0].connection".into()
        )]
    );

    let bad_op = r#"
format_version: 1
unit:
  slug: team
  agents:
    - slug: bot
      name: Bot
      tools:
        - http: { connection: stripe-eu, operation: invoices.delete }
"#;
    assert_eq!(
        refusals(bad_op, &inputs),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[bot].tools[0].operation".into()
        )]
    );

    let out_of_unit = r#"
format_version: 1
unit:
  slug: team
  agents:
    - slug: bot
      name: Bot
      tools:
        - http: { connection: other-api, operation: records.get }
"#;
    assert_eq!(
        refusals(out_of_unit, &inputs),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[bot].tools[0].connection".into()
        )]
    );
}

#[test]
fn blueprint_setup_plan_refuses_an_overcost_graph_before_applying() {
    use super::{MAX_SETUP_PLAN_COST, plan_setup};
    // Each existing member removal costs one. The document is the same minimal valid
    // request in all three assertions, with only the underlying plan result varying.
    let blueprint = parse(
        "format_version: 1\nunit: {slug: team, members: []}\n".as_bytes(),
        Encoding::Yaml,
    )
    .unwrap();
    let plan_input = |count| {
        let mut world = World::new();
        let team = world.team;
        for index in 0..count {
            let person = world.person(&format!("p{index}"));
            world.member(team, person);
        }
        world.inputs()
    };
    let catalogue = catalogue();
    let at = MAX_SETUP_PLAN_COST;
    let inputs = plan_input(at);
    let mut remaining = at;
    let allowed = plan_setup(&blueprint, &inputs, &catalogue, &mut remaining)
        .unwrap()
        .unwrap();
    assert_eq!(allowed.steps.len(), at as usize);
    assert_eq!(remaining, 0);
    assert!(matches!(
        plan_setup(&blueprint, &plan_input(1), &catalogue, &mut remaining)
            .unwrap().unwrap_err().list.as_slice(),
        [entry] if entry.code == RefusalCode::TooLarge && entry.path == "unit"
    ));
    let mut fresh = at;
    let refused = plan_setup(&blueprint, &plan_input(at + 1), &catalogue, &mut fresh)
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        refused.list.as_slice(),
        [entry] if entry.code == RefusalCode::TooLarge && entry.path == "unit"
    ));
    assert!(
        plan(&blueprint, &inputs, &Origin::Person, &catalogue)
            .unwrap()
            .unwrap_err()
            .list
            .iter()
            .any(|entry| entry.code == RefusalCode::TooLarge)
    );
}
