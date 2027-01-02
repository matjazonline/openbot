//! `blueprint_export_` without a database (plan 10, 01C.3–5): the pure export over an in-memory
//! state, so placement, references, `omitted` and the bounds are pinned independently of the
//! persistence read (whose own tests are `adapters::persistence::blueprint`'s).
use chrono::Utc;
use uuid::Uuid;

use super::canonical::document_digest;
use super::document::{Blueprint, GrantSource, Omission};
use super::export::{encode, export};
use super::parse::{Encoding, MAX_AGENTS, MAX_DOCUMENT_BYTES, MAX_UNITS, parse};
use crate::app_error::AppError;
use crate::application::ports::blueprint::*;
use crate::domain::local_agents::LocalPermissions;
use crate::domain::workflow::TypeName;
use crate::entities::agent_capability::{AgentBuiltinTool, AgentId, AgentToolAlias};
use crate::entities::channel::{Channel, ChannelAccessMode, ChannelKind};
use crate::entities::creation::CreationProvenance;
use crate::entities::department::{
    Department, DepartmentId, DepartmentKind, DepartmentRole, UnitArchive,
};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{
    ChannelSlug, DepartmentSlug, EmailAddress, McpConnectionSlug, ModelName, ModelProvider,
    PrincipalSlug, SkillSlug,
};

pub(super) fn department(slug: &str, parent: Option<DepartmentId>) -> Department {
    Department {
        id: DepartmentId::new(Uuid::new_v4()),
        company_id: Uuid::nil(),
        name: format!("Unit {slug}"),
        slug: DepartmentSlug::from(slug),
        description: None,
        charter: None,
        parent_id: parent,
        is_root: parent.is_none(),
        escalation: None,
        archived: None,
        kind: DepartmentKind::Standing,
        target_date: None,
        icon: Default::default(),
        created_by: CreationProvenance::system(),
        created_at: Utc::now(),
    }
}

pub(super) fn record(department: Department) -> UnitRecord {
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

pub(super) fn channel(slug: &str, unit: DepartmentId, kind: ChannelKind) -> Channel {
    Channel {
        id: Uuid::new_v4(),
        company_id: Uuid::nil(),
        name: format!("Channel {slug}"),
        description: None,
        slug: ChannelSlug::from(slug),
        alias_slugs: Vec::new(),
        participant_emails: None,
        access_mode: ChannelAccessMode::Members,
        principal_grants: Vec::new(),
        enabled: true,
        add_3rd_party: false,
        settings_revision: 1,
        created_by: CreationProvenance::system(),
        created_at: Utc::now(),
        department_id: unit,
        unit_archived: false,
        kind,
    }
}

pub(super) fn alias(value: &str) -> AgentToolAlias {
    AgentToolAlias::parse(value).unwrap()
}

pub(super) fn agent(slug: &str) -> AgentRecord {
    AgentRecord {
        id: AgentId::new(Uuid::new_v4()),
        principal: PrincipalId::new(Uuid::new_v4()),
        slug: PrincipalSlug::from(slug),
        name: format!("Agent {slug}"),
        description: None,
        system_prompt: Some("Help.".into()),
        model: None,
        native_permissions: LocalPermissions::Full,
        open_to_public: false,
        bindings: Vec::new(),
        skills: Vec::new(),
    }
}

/// A non-root target `team` with children `b-child` and `a-child` (so tree order is a, b), an
/// agent homed in the target (its one membership, plan 11 02A), people, roles, a skill, desks and a room.
pub(super) struct Built {
    pub(super) state: UnitState,
}

pub(super) fn built() -> Built {
    let root = department("company", None);
    let team = department("team", Some(root.id));
    let a = department("a-child", Some(team.id));
    let b = department("b-child", Some(team.id));
    let ana = PrincipalId::new(Uuid::new_v4());
    let ghost = PrincipalId::new(Uuid::new_v4());
    let mut helper = agent("helper");
    helper.model = Some((ModelProvider::from("openai"), ModelName::from("gpt-4o")));
    helper.skills = vec![
        SkillSlug::from("team-skill"),
        SkillSlug::from("company-style"),
    ];
    let weather_id = Uuid::new_v4();
    helper.bindings = vec![
        BindingRecord::Workflow {
            alias: alias("summarize"),
            binding: Uuid::new_v4(),
        },
        BindingRecord::Builtin {
            alias: alias("message.send"),
            tool: AgentBuiltinTool::MessageSend,
        },
        BindingRecord::Http {
            alias: alias("weather"),
            connection: crate::entities::value_objects::HttpConnectionSlug::from("weather"),
            operation: TypeName::parse("weather.get").unwrap(),
            connection_id: weather_id,
        },
        BindingRecord::Mcp {
            alias: alias("crm_lookup"),
            connection: McpConnectionSlug::from("crm"),
            operation: TypeName::parse("lookup").unwrap(),
            connection_id: Uuid::new_v4(),
            reviewed_version: Uuid::new_v4(),
            remote_name: "lookup".into(),
        },
        BindingRecord::Http {
            alias: alias("forecast"),
            connection: crate::entities::value_objects::HttpConnectionSlug::from("weather"),
            operation: TypeName::parse("weather.forecast").unwrap(),
            connection_id: weather_id,
        },
    ];
    let helper_principal = helper.principal;

    let mut team_record = record(team.clone());
    team_record.department.charter = Some("Do the work.".into());
    team_record.budgets = vec![BudgetRecord {
        period: super::document::BudgetPeriod::Month,
        cap_micros: 5,
    }];
    team_record.roles = vec![
        RoleRecord {
            role: DepartmentRole::Lead,
            principal: ana,
            decider: false,
        },
        RoleRecord {
            role: DepartmentRole::Reviewer,
            principal: helper_principal,
            decider: false,
        },
    ];
    team_record.members = vec![ana, helper_principal, ghost];
    let desk = channel("team", team.id, ChannelKind::Desk);
    team_record.own_desk = Some(desk.id);
    team_record.mcp_connections = vec![McpConnectionSlug::from("crm")];
    team_record.http_connections = vec![
        crate::application::ports::blueprint::HttpConnectionSummary {
            slug: "weather".into(),
            origin: "https://weather.example".into(),
        },
    ];
    team_record.model_connections = vec![ModelConnectionRecord {
        provider: ModelProvider::from("openai"),
        default: true,
    }];
    team_record.knowledge_documents = 3;

    let a_record = record(a.clone());
    let mut b_record = record(b.clone());
    b_record.members = vec![ana];

    let mut public = channel("team-intake", team.id, ChannelKind::Desk);
    public.access_mode = ChannelAccessMode::Public;
    public.participant_emails = Some(vec![
        EmailAddress::from("@public"),
        EmailAddress::from("partner@example.com"),
    ]);
    public.alias_slugs = vec![ChannelSlug::from("intake")];
    let room = channel("team-room", b.id, ChannelKind::Room);

    Built {
        state: UnitState {
            // A descendant before the target's other children: export must not depend on order.
            units: vec![team_record, b_record, a_record],
            archived: vec![ArchivedUnit {
                parent: team.id,
                slug: DepartmentSlug::from("old-team"),
            }],
            principals: vec![
                PrincipalRecord {
                    id: ana,
                    slug: Some(PrincipalSlug::from("ana")),
                    agent: false,
                },
                PrincipalRecord {
                    id: helper_principal,
                    slug: Some(PrincipalSlug::from("helper")),
                    agent: true,
                },
                PrincipalRecord {
                    id: ghost,
                    slug: None,
                    agent: false,
                },
            ],
            agents: vec![helper],
            skills: vec![SkillRecord {
                unit: team.id,
                slug: SkillSlug::from("team-skill"),
                current_revision_id: Uuid::new_v4(),
                name: "Team skill".into(),
                description: "How the team works.".into(),
                instructions: "Work.\n".into(),
                required_tools: vec![TypeName::parse("crm.lookup").unwrap()],
                files: 2,
            }],
            channels: vec![
                ChannelRecord {
                    channel: room,
                    roster: vec![ana, helper_principal, ghost],
                },
                ChannelRecord {
                    channel: public,
                    roster: Vec::new(),
                },
                ChannelRecord {
                    channel: desk,
                    roster: Vec::new(),
                },
            ],
            bindings: Vec::new(),
            schedules: Vec::new(),
            webhooks: Vec::new(),
            watchers: Vec::new(),
            procedures: Vec::new(),
            http_connection_operations: Vec::new(),
        },
    }
}

fn too_large(result: Result<Blueprint, AppError>) -> String {
    match result {
        Err(AppError::BadRequest(message)) if message.starts_with("blueprint.too_large:") => {
            message
        }
        other => panic!("expected blueprint.too_large, got {other:?}"),
    }
}

#[test]
fn blueprint_export_writes_each_stated_field_and_places_agents_once() {
    let Built { state, .. } = built();
    let document = export(&state).unwrap();
    let unit = &document.unit;
    assert_eq!(unit.slug.as_str(), "team");
    assert_eq!(unit.name.as_deref(), Some("Unit team"));
    assert_eq!(unit.charter.as_deref(), Some("Do the work."));
    assert_eq!(unit.budgets.as_ref().unwrap()[0].cap_micros, 5);
    let roles = unit.roles.as_ref().unwrap();
    assert_eq!(
        roles.lead.as_ref().unwrap().0.as_ref().unwrap().as_str(),
        "ana"
    );
    assert_eq!(roles.reviewers.as_ref().unwrap()[0].as_str(), "helper");
    // Members by address; the unaddressed one is counted, not written.
    assert_eq!(
        unit.members.as_ref().unwrap(),
        &vec![PrincipalSlug::from("ana"), PrincipalSlug::from("helper")]
    );
    // The agent's home is the target: written once, under it, and named nowhere else.
    assert_eq!(unit.agents.len(), 1);
    assert!(unit.units.iter().all(|child| child.agents.is_empty()));
    assert_eq!(
        unit.units
            .iter()
            .map(|child| child.slug.as_str())
            .collect::<Vec<_>>(),
        ["a-child", "b-child"]
    );
    assert_eq!(
        unit.units[1].members.as_ref().unwrap(),
        &vec![PrincipalSlug::from("ana")]
    );
    // Own desk under `desk`; the other desk with its access and allowlist; the room in its unit.
    assert_eq!(
        unit.desk.as_ref().unwrap().slug.as_ref().unwrap().as_str(),
        "team"
    );
    let intake = &unit.desks[0];
    assert_eq!(intake.access, Some(super::document::DeskAccess::Public));
    assert_eq!(
        intake.allowlist.as_ref().unwrap(),
        &vec![EmailAddress::from("partner@example.com")]
    );
    assert_eq!(intake.aliases.as_ref().unwrap()[0].as_str(), "intake");
    let room = &unit.units[1].rooms[0];
    assert_eq!(
        room.roster.as_ref().unwrap(),
        &vec![PrincipalSlug::from("ana"), PrincipalSlug::from("helper")]
    );
    // The skill owned here is written in full; the ancestor's is only the agent's slug.
    assert_eq!(unit.skills.len(), 1);
    assert_eq!(unit.skills[0].instructions.as_deref(), Some("Work.\n"));
    assert_eq!(
        unit.agents[0].skills.as_ref().unwrap(),
        &vec![
            SkillSlug::from("team-skill"),
            SkillSlug::from("company-style")
        ]
    );
}

#[test]
fn blueprint_export_keeps_every_binding_in_order_and_lists_what_does_not_travel() {
    let Built { state, .. } = built();
    let document = export(&state).unwrap();
    let tools = document.unit.agents[0].tools.as_ref().unwrap();
    let kinds: Vec<String> = tools
        .iter()
        .map(|grant| match &grant.source {
            GrantSource::Builtin(tool) => format!("builtin:{}", tool.0.name()),
            GrantSource::Mcp(mcp) => format!("mcp:{}/{}", mcp.connection, mcp.operation),
            GrantSource::Http(http) => format!("http:{}/{}", http.connection, http.operation),
            GrantSource::Existing(alias) => format!("existing:{}", alias.as_str()),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "existing:summarize",
            "builtin:message.send",
            "http:weather/weather.get",
            "mcp:crm/lookup",
            "http:weather/weather.forecast"
        ]
    );
    assert_eq!(
        tools[1].alias, None,
        "a built-in under its own name states no alias"
    );
    assert_eq!(tools[3].alias.as_ref().unwrap().as_str(), "crm_lookup");
    let omitted = &document.omitted;
    for expected in [
        Omission::ArchivedUnit {
            unit: "old-team".into(),
        },
        Omission::McpConnection {
            unit: "team".into(),
            connection: "crm".into(),
        },
        Omission::HttpConnection {
            unit: "team".into(),
            slug: "weather".into(),
            origin: "https://weather.example".into(),
        },
        Omission::ModelConnection {
            unit: "team".into(),
            provider: "openai".into(),
            default: true,
        },
        Omission::KnowledgeDocuments {
            unit: "team".into(),
            count: 3,
        },
        Omission::SkillFiles {
            skill: "team-skill".into(),
            count: 2,
        },
        Omission::WorkflowTool {
            agent: "helper".into(),
            aliases: vec![alias("summarize")],
        },
        Omission::UnaddressedMember {
            unit: "team".into(),
            count: 1,
        },
        Omission::UnaddressedMember {
            unit: "b-child".into(),
            count: 1,
        },
    ] {
        assert!(
            omitted.contains(&expected),
            "missing {expected:?} in {omitted:?}"
        );
    }
    assert_eq!(omitted.len(), 9);
}

#[test]
fn blueprint_export_is_deterministic_and_reimports_in_both_encodings() {
    let Built { state, .. } = built();
    let mut shuffled = state.clone();
    shuffled.units.reverse();
    shuffled.units.rotate_left(2); // the target first again, children in another order
    shuffled.channels.reverse();
    shuffled.principals.reverse();
    let first = export(&state).unwrap();
    let second = export(&shuffled).unwrap();
    for encoding in [Encoding::Json, Encoding::Yaml] {
        let bytes = encode(&first, encoding).unwrap();
        assert_eq!(bytes, encode(&second, encoding).unwrap());
        let back = parse(&bytes, encoding).expect("an export re-imports");
        assert_eq!(back, first);
        assert_eq!(
            document_digest(&back).unwrap(),
            document_digest(&first).unwrap()
        );
    }
}

#[test]
fn blueprint_export_of_a_root_states_no_members() {
    let root = department("company", None);
    let mut helper = agent("helper");
    helper.bindings = vec![BindingRecord::Builtin {
        alias: alias("message.send"),
        tool: AgentBuiltinTool::MessageSend,
    }];
    let mut root_record = record(root);
    root_record.members = vec![helper.principal];
    let state = UnitState {
        units: vec![root_record],
        archived: Vec::new(),
        principals: vec![PrincipalRecord {
            id: helper.principal,
            slug: Some("helper".into()),
            agent: true,
        }],
        agents: vec![helper],
        skills: Vec::new(),
        channels: Vec::new(),
        bindings: Vec::new(),
        schedules: Vec::new(),
        webhooks: Vec::new(),
        watchers: Vec::new(),
        procedures: Vec::new(),
        http_connection_operations: Vec::new(),
    };
    let document = export(&state).unwrap();
    assert_eq!(document.unit.members, None);
    assert_eq!(
        document.unit.agents.len(),
        1,
        "the root's agents are still written"
    );
}

#[test]
fn blueprint_export_refuses_an_archived_target_and_over_bound_state_without_truncating() {
    let Built { state, .. } = built();
    let mut archived = state.clone();
    archived.units.truncate(1);
    archived.units[0].department.archived = Some(UnitArchive {
        at: Utc::now(),
        by: CreationProvenance::system(),
    });
    match export(&archived) {
        Err(AppError::Conflict(message)) => {
            assert!(message.starts_with("blueprint.unit_archived:"))
        }
        other => panic!("expected blueprint.unit_archived, got {other:?}"),
    }

    let mut units = state.clone();
    let team = units.units[0].department.id;
    for i in 0..MAX_UNITS - units.units.len() {
        units
            .units
            .push(record(department(&format!("extra-{i}"), Some(team))));
    }
    let at_limit = export(&units).expect("exactly the unit limit exports");
    assert_eq!(at_limit.unit.units.len() + 1, MAX_UNITS);
    units
        .units
        .push(record(department("over-limit", Some(team))));
    assert!(too_large(export(&units)).contains("more than 32 units"));

    let mut agents = state.clone();
    for i in 0..MAX_AGENTS - agents.agents.len() {
        let added = agent(&format!("a{i}"));
        agents.units[0].members.push(added.principal);
        agents.agents.push(added);
    }
    let at_limit = export(&agents).expect("exactly the agent limit exports");
    assert_eq!(at_limit.unit.agents.len(), MAX_AGENTS);
    let over = agent("over-limit");
    agents.units[0].members.push(over.principal);
    agents.agents.push(over);
    assert!(too_large(export(&agents)).contains("more than 64 agents"));

    let mut members = state.clone();
    members.units[0].members = (0..129).map(|_| PrincipalId::new(Uuid::new_v4())).collect();
    assert!(too_large(export(&members)).contains("128 members"));

    // A live shape the format cannot hold is refused too, never cut.
    let mut aliases = state.clone();
    aliases.channels[1].channel.alias_slugs = (0..65)
        .map(|i| ChannelSlug::from(format!("alias-{i}")))
        .collect();
    assert!(too_large(export(&aliases)).contains("at most 64 aliases"));

    // Counts within bounds, bytes over.
    let mut bytes = state.clone();
    bytes.agents.clear();
    bytes.units[0].members.clear();
    for i in 0..20 {
        let mut big = agent(&format!("big-{i}"));
        big.system_prompt = Some("\"".repeat(15_000));
        bytes.units[0].members.push(big.principal);
        bytes.agents.push(big);
    }
    assert!(too_large(export(&bytes)).contains("bytes"));
}

#[test]
fn blueprint_export_refuses_yaml_over_the_bound_while_its_json_fits() {
    let Built { mut state, .. } = built();
    // Multi-line text renders longer in YAML (indentation on every line) than escaped in JSON.
    state.units[0].department.charter = None;
    state.agents.clear();
    state.units[0].members.clear();
    for i in 0..16 {
        let mut long = agent(&format!("long-{i}"));
        long.system_prompt = Some("a\n".repeat(4_100));
        state.units[0].members.push(long.principal);
        state.agents.push(long);
    }
    let document = export(&state).unwrap();
    let json = encode(&document, Encoding::Json).unwrap();
    assert!(json.len() <= MAX_DOCUMENT_BYTES);
    let message = match encode(&document, Encoding::Yaml) {
        Err(AppError::BadRequest(message)) => message,
        other => panic!(
            "expected the YAML to be refused, got {:?}",
            other.map(|b| b.len())
        ),
    };
    assert!(message.starts_with("blueprint.too_large:"), "{message}");
}

pub(super) fn live_binding(desk: Uuid, form: LiveBindingForm, run_as: PrincipalId) -> PlanBinding {
    PlanBinding {
        desk,
        id: Uuid::new_v4(),
        state_revision: 1,
        form,
        active: true,
        version: Uuid::new_v4(),
        version_number: 1,
        definition: Uuid::new_v4(),
        params: serde_json::json!({}),
        trigger: None,
        run_as,
        resources: Default::default(),
        escalation: false,
        superseded: false,
    }
}

/// D1.6: each verified form is written with its configuration, a written binding's resources,
/// escalation and unaddressed run-as are listed, and what the format cannot state is omitted —
/// a whole desk when two of its bindings share a key (D1.2).
#[test]
fn blueprint_export_bindings_write_each_form_and_omit_what_the_format_cannot_state() {
    use super::document::{BindingOmission, ReplySpec, TriggerSpec};
    let root = department("company", None);
    let help = channel("help", root.id, ChannelKind::Desk);
    let busy = channel("busy", root.id, ChannelKind::Desk);
    let principal = || PrincipalId::new(Uuid::new_v4());
    let (ana, ghost, scout, lost) = (principal(), principal(), principal(), principal());
    let responder = live_binding(
        help.id,
        LiveBindingForm::Responder {
            agent: scout,
            reply: ReplySpec::Reviewed,
            steps: Vec::new(),
        },
        ana,
    );
    let mut template = live_binding(
        help.id,
        LiveBindingForm::Template {
            name: "role-lead-response".into(),
        },
        ana,
    );
    template.params = serde_json::json!({"tone": "brief"});
    template.trigger = Some(crate::domain::workflow::MessageTrigger::Any);
    template.resources.insert(
        crate::domain::workflow::ResourceName::parse("api").unwrap(),
        crate::application::ports::blueprint::LiveBindingResource::Opaque { id: Uuid::new_v4() },
    );
    // Mixing a live HTTP slot with an opaque slot must still omit `resources` whole rather than
    // emitting a partial slot map (BIP-P02-B1-R1-F1).
    template.resources.insert(
        crate::domain::workflow::ResourceName::parse("billing").unwrap(),
        crate::application::ports::blueprint::LiveBindingResource::Http {
            id: Uuid::new_v4(),
            slug: crate::entities::value_objects::HttpConnectionSlug::from("stripe-eu"),
        },
    );
    template.active = false;
    let mut procedure = live_binding(help.id, LiveBindingForm::Procedure, ghost);
    procedure.escalation = true;
    let edited = live_binding(
        help.id,
        LiveBindingForm::EditedResponder { agent: principal() },
        ana,
    );
    let mut superseded = live_binding(help.id, LiveBindingForm::Procedure, ana);
    superseded.superseded = true;
    let unaddressed = live_binding(
        help.id,
        LiveBindingForm::Responder {
            agent: lost,
            reply: ReplySpec::Autonomous,
            steps: Vec::new(),
        },
        ana,
    );
    let copy = || {
        live_binding(
            busy.id,
            LiveBindingForm::Template {
                name: "role-lead-response".into(),
            },
            ana,
        )
    };
    let bindings = vec![
        responder.clone(),
        template.clone(),
        procedure.clone(),
        edited.clone(),
        superseded.clone(),
        unaddressed.clone(),
        copy(),
        copy(),
    ];
    let addressed = |id, slug: Option<&str>| PrincipalRecord {
        id,
        slug: slug.map(PrincipalSlug::from),
        agent: false,
    };
    let state = UnitState {
        units: vec![record(root)],
        archived: Vec::new(),
        principals: vec![
            addressed(ana, Some("ana")),
            addressed(ghost, None),
            addressed(scout, Some("scout")),
            addressed(lost, None),
        ],
        agents: Vec::new(),
        skills: Vec::new(),
        channels: vec![
            ChannelRecord {
                channel: help.clone(),
                roster: Vec::new(),
            },
            ChannelRecord {
                channel: busy.clone(),
                roster: Vec::new(),
            },
        ],
        bindings,
        schedules: Vec::new(),
        webhooks: Vec::new(),
        watchers: Vec::new(),
        procedures: Vec::new(),
        http_connection_operations: Vec::new(),
    };
    let document = export(&state).unwrap();
    let desk = |slug: &str| {
        document
            .unit
            .desks
            .iter()
            .find(|desk| desk.slug.as_ref().is_some_and(|desk| desk.as_str() == slug))
            .unwrap()
    };
    let written = desk("help").bindings.as_ref().unwrap();
    assert_eq!(written.len(), 3, "{written:?}");
    let responder_spec = written[0].responder.as_ref().unwrap();
    assert_eq!(responder_spec.agent.as_str(), "scout");
    assert_eq!(responder_spec.reply, ReplySpec::Reviewed);
    assert_eq!(written[0].run_as.as_ref().map(|s| s.as_str()), Some("ana"));
    let template_spec = written[1].template.as_ref().unwrap();
    assert_eq!(template_spec.name, "role-lead-response");
    assert_eq!(template_spec.trigger, Some(TriggerSpec::Any));
    assert_eq!(
        template_spec.parameters.as_ref().unwrap()["tone"],
        serde_json::json!("brief")
    );
    assert_eq!(written[1].active, Some(false));
    let procedure_spec = written[2].procedure.as_ref().unwrap();
    assert_eq!(procedure_spec.id, procedure.definition);
    assert_eq!(
        procedure_spec.parameters, None,
        "empty parameters are unstated"
    );
    assert_eq!(
        written[2].run_as, None,
        "an unaddressed run-as is not written"
    );
    assert_eq!(desk("busy").bindings, None);

    let help_slug = ChannelSlug::from("help");
    let held = |binding: &PlanBinding, reason| Omission::Binding {
        desk: help_slug.clone(),
        binding: binding.id,
        reason,
    };
    for omission in [
        Omission::AmbiguousBindings {
            desk: ChannelSlug::from("busy"),
        },
        held(&edited, BindingOmission::EditedResponder),
        held(&superseded, BindingOmission::SupersededVersion),
        held(&unaddressed, BindingOmission::UnaddressedAgent),
        Omission::BindingResources {
            desk: help_slug.clone(),
            binding: template.id,
        },
        Omission::BindingEscalation {
            desk: help_slug.clone(),
            binding: procedure.id,
        },
        Omission::BindingRunAs {
            desk: help_slug.clone(),
            binding: procedure.id,
        },
    ] {
        assert!(
            document.omitted.contains(&omission),
            "{omission:?} in {:?}",
            document.omitted
        );
    }
    // What export writes re-imports as itself.
    for encoding in [Encoding::Yaml, Encoding::Json] {
        let bytes = encode(&document, encoding).unwrap();
        assert_eq!(parse(&bytes, encoding).unwrap(), document);
    }
}

/// B2-F4: procedures that do not fit (more than the bound, or past the byte bound with them)
/// leave the document whole without them, each listed as left out; within bounds they travel.
#[test]
fn blueprint_export_procedures_that_do_not_fit_are_left_out_and_the_rest_exports() {
    use crate::application::blueprint::document::ProcedureSpec;
    use crate::application::blueprint::parse::MAX_PROCEDURES;
    let Built { state, .. } = built();
    let team = state.units[0].department.id;
    let procedure = |source: String| UnitProcedure {
        unit: team,
        id: Uuid::new_v4(),
        published: Some(ProcedureSpec {
            id: Uuid::nil(),
            title: "Acknowledge".into(),
            description: String::new(),
            source,
            operations: None,
        }),
        missing_operations: Vec::new(),
    };
    let with = |procedures: Vec<UnitProcedure>| {
        let mut state = state.clone();
        state.procedures = procedures
            .into_iter()
            .map(|mut procedure| {
                procedure.published.as_mut().unwrap().id = procedure.id;
                procedure
            })
            .collect();
        export(&state).unwrap()
    };
    let left_out = |blueprint: &Blueprint| {
        blueprint
            .omitted
            .iter()
            .filter(|omission| matches!(omission, Omission::ProcedureLeftOut { .. }))
            .count()
    };

    let fits = with(
        (0..MAX_PROCEDURES)
            .map(|_| procedure("format_version: 1\n".into()))
            .collect(),
    );
    assert_eq!(fits.unit.procedures.len(), MAX_PROCEDURES);
    assert_eq!(left_out(&fits), 0);

    let many = with(
        (0..=MAX_PROCEDURES)
            .map(|_| procedure("format_version: 1\n".into()))
            .collect(),
    );
    assert!(many.unit.procedures.is_empty());
    assert_eq!(left_out(&many), MAX_PROCEDURES + 1);
    assert!(
        !many.unit.agents.is_empty(),
        "the rest of the unit still exports"
    );

    let large = with(
        (0..3)
            .map(|_| procedure(format!("# {}\n", "x".repeat(100_000))))
            .collect(),
    );
    assert!(large.unit.procedures.is_empty());
    assert_eq!(left_out(&large), 3);
}
