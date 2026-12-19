//! `blueprint_export_` against PostgreSQL (plan 10, 01C/01D): the persistence read and the export
//! use case over a unit holding every carried kind, with connections that store secrets.
use super::*;
use crate::adapters::persistence::test_support::register_native_agent_address;
use crate::app_error::AppError;
use crate::application::blueprint::document::{
    Blueprint, BudgetPeriod, DeskAccess, EscalationSpec, GrantSource, Holder, Omission, TargetDate,
};
use crate::application::blueprint::{BlueprintUseCases, Encoding, parse::parse};
use crate::application::ports::channel::ChannelWrite;
use crate::application::ports::department::{GoalWrite, OpenWork};
use crate::domain::workflow::TypeName;
use crate::entities::agent_capability::{AgentBindingSource, AgentBuiltinTool, AgentToolBinding};
use crate::entities::department::DepartmentKind;
use crate::entities::workflow_escalation::{EscalationHops, EscalationPolicy};
use crate::use_cases::agent::{AgentPersistence, AgentWrite};

const SECRET: &str = "SECRETbytes9f3c";

pub(super) fn blueprints(f: &Departments) -> BlueprintUseCases {
    BlueprintUseCases::new(
        Arc::new(f.persistence.clone()),
        Arc::new(f.persistence.clone()),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                f.persistence.clone(),
                provisioning_templates(),
            ),
        ),
        crate::use_cases::agent::SpamScanning::Available,
        crate::adapters::persistence::test_support::provisioning_templates().blueprint(),
    )
}

pub(super) async fn export(
    f: &Departments,
    actor: Uuid,
    unit: DepartmentId,
    encoding: Encoding,
) -> AppResult<Vec<u8>> {
    blueprints(f)
        .export_unit(actor, f.company, unit, encoding)
        .await
}

fn document(bytes: &[u8], encoding: Encoding) -> Blueprint {
    parse(bytes, encoding).expect("an export re-imports")
}

pub(super) async fn exec(f: &Departments, sql: &str, binds: &[Uuid]) {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = query.bind(bind);
    }
    query
        .execute(f.pool())
        .await
        .unwrap_or_else(|error| panic!("{sql}: {error}"));
}

pub(super) async fn principal_of_agent(f: &Departments, agent: Uuid) -> PrincipalId {
    PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(f.company)
            .bind(agent)
            .fetch_one(f.pool())
            .await
            .unwrap(),
    )
}

pub(super) async fn address_of(f: &Departments, principal: PrincipalId) -> String {
    sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(f.company)
    .bind(principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

fn operation_snapshot(company: Uuid) -> serde_json::Value {
    json!({"company_id": company, "contract": {"name": "lookup", "connection": null,
        "input_schema": {"type": "object"}, "output_schema": {"type": "object"}},
        "policy": {"capability": "lookup", "policy_revision": 1, "effect": "read", "recovery": "reconcile"}})
}

/// An MCP connection `crm` and an HTTP connection owned by `unit`, each with one `lookup`
/// operation; the MCP endpoint and the model connection's key carry [`SECRET`].
pub(super) async fn connections(f: &Departments, unit: DepartmentId) -> (Uuid, Uuid, Uuid) {
    connections_with(f, unit, &format!("https://crm.example/rpc?token={SECRET}")).await
}

/// [`connections`] with the MCP connection at `endpoint`.
pub(super) async fn connections_with(
    f: &Departments,
    unit: DepartmentId,
    endpoint: &str,
) -> (Uuid, Uuid, Uuid) {
    let (mcp, http, version) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let discovery = vec![crate::entities::mcp::McpDiscoveredTool {
        name: "lookup".to_owned().try_into().unwrap(),
        description: "Look up a record".into(),
        input_schema: json!({"type": "object"}),
        output_schema: Some(json!({"type": "object"})),
    }];
    sqlx::query(
        "INSERT INTO company_mcp_connections(company_id,id,slug,endpoint_url,enabled,auth_type,discovery_json,unit_id) \
         VALUES($1,$2,'crm',$3,true,'bearer',$4,$5)",
    )
    .bind(f.company)
    .bind(mcp)
    .bind(endpoint)
    .bind(serde_json::to_value(discovery).unwrap())
    .bind(unit.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    exec(f, "INSERT INTO company_mcp_tool_grants(company_id,connection_id,tool_name) VALUES($1,$2,'lookup')", &[f.company, mcp]).await;
    sqlx::query(
        "INSERT INTO workflow_mcp_operations(company_id,connection_id,name,snapshot,approval_required,version) \
         VALUES($1,$2,'lookup',$3,false,$4)",
    )
    .bind(f.company)
    .bind(mcp)
    .bind(operation_snapshot(f.company))
    .bind(version)
    .execute(f.pool())
    .await
    .unwrap();
    // Each connection kind's stored credential carries the marker too (B1-R1-F2).
    sqlx::query(
        "INSERT INTO company_mcp_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3)",
    )
    .bind(f.company)
    .bind(mcp)
    .bind(format!("enc:v2:{SECRET}"))
    .execute(f.pool())
    .await
    .unwrap();
    exec(
        f,
        "INSERT INTO workflow_http_connections(company_id,id,slug,origin,bearer,unit_id) VALUES($1,$2,'weather','https://weather.example',true,$3)",
        &[f.company, http, unit.as_uuid()],
    )
    .await;
    sqlx::query(
        "INSERT INTO workflow_http_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3)",
    )
    .bind(f.company)
    .bind(http)
    .bind(format!("enc:v2:{SECRET}"))
    .execute(f.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_http_operations(company_id,connection_id,name,snapshot,approval_required) \
         VALUES($1,$2,'lookup',$3,false)",
    )
    .bind(f.company)
    .bind(http)
    .bind(operation_snapshot(f.company))
    .execute(f.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit) \
         VALUES($1,$2,'anthropic',$3,ARRAY['claude-x'],true)",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .bind(format!("sk-ant-{SECRET}"))
    .execute(f.pool())
    .await
    .unwrap();
    (mcp, http, version)
}

pub(super) async fn skill(
    f: &Departments,
    unit: DepartmentId,
    slug: &str,
    files: serde_json::Value,
) -> Uuid {
    let id = Uuid::new_v4();
    crate::adapters::persistence::test_support::insert_raw_company_skill(
        f.pool(),
        id,
        f.company,
        unit.as_uuid(),
        slug,
        &format!("Skill {slug}"),
        "What it is for.",
        "Follow the steps.\n",
        files,
        &["crm.lookup"],
    )
    .await;
    id
}

pub(super) struct Launch {
    pub(super) root: DepartmentId,
    pub(super) launch: DepartmentId,
}

/// A goal `launch` (lead: the `worker` agent; sponsors: the member deciding, the owner informed)
/// with a budget, an escalation policy, a skill with a file, the agent `helper` (homed in
/// `launch`) holding built-in, MCP and HTTP grants and two skills, a
/// public desk, a room in `research`, connections, a knowledge document and an archived child.
pub(super) async fn launch(f: &Departments) -> Launch {
    let root = f.root_id().await;
    let launch = f
        .use_cases
        .create_department(
            f.owner,
            f.company,
            DepartmentWrite {
                name: "Launch".into(),
                slug: "launch".into(),
                charter: Some("Ship to fifty pilots.".into()),
                escalation: Some(EscalationPolicy {
                    notify: DepartmentRole::Sponsor,
                    hops: EscalationHops::try_from(2).unwrap(),
                }),
                goal: Some(GoalWrite {
                    target_date: Some(chrono::NaiveDate::from_ymd_opt(2027, 3, 1).unwrap()),
                    sponsors: vec![f.member_principal, f.owner_principal],
                }),
                ..DepartmentWrite::default()
            },
            Some(f.agent_principal),
        )
        .await
        .expect("a goal unit")
        .id;
    let research = f.create("Research", Some(launch)).await.id;
    let old = f.create("Old", Some(launch)).await.id;
    f.use_cases
        .archive_department(f.owner, f.company, old, OpenWork::Refuse)
        .await
        .expect("archived");

    let (mcp, http, version) = connections(f, launch).await;
    let owned = skill(
        f,
        launch,
        "launch-checklist",
        json!([{"path": "notes.txt", "content_base64": "aGk=", "executable": false}]),
    )
    .await;
    let inherited = skill(f, root, "company-style", json!([])).await;
    let agent = AgentPersistence::create(
        &f.persistence,
        f.company,
        AgentWrite {
            name: "Helper".into(),
            slug: "helper".into(),
            provider: Some("openai".into()),
            model: Some("gpt-4o".into()),
            system_prompt: Some("Help the launch.".into()),
            description: Some("Does the legwork.".into()),
            tool_bindings: Some(vec![
                AgentToolBinding::builtin(AgentBuiltinTool::MessageSend),
                AgentToolBinding {
                    id: crate::entities::agent_capability::AgentBindingId::new(Uuid::new_v4()),
                    alias: crate::entities::agent_capability::AgentToolAlias::parse("crm_lookup")
                        .unwrap(),
                    source: AgentBindingSource::Mcp {
                        connection: mcp,
                        operation: TypeName::parse("lookup").unwrap(),
                        reviewed_version: version,
                        remote_name: "lookup".to_owned().try_into().unwrap(),
                    },
                },
                AgentToolBinding {
                    id: crate::entities::agent_capability::AgentBindingId::new(Uuid::new_v4()),
                    alias: crate::entities::agent_capability::AgentToolAlias::parse("weather")
                        .unwrap(),
                    source: AgentBindingSource::Http {
                        connection: http,
                        operation: TypeName::parse("lookup").unwrap(),
                    },
                },
            ]),
            skill_ids: vec![owned, inherited],
            ..AgentWrite::default()
        },
    )
    .await
    .expect("an agent with bindings");
    register_native_agent_address(&f.persistence, &agent).await;
    let helper = principal_of_agent(f, agent.id).await;
    f.use_cases
        .add_member(f.owner, f.company, launch, helper)
        .await
        .expect("a member");
    f.use_cases
        .add_member(f.owner, f.company, launch, f.member_principal)
        .await
        .expect("a person member");

    crate::adapters::persistence::test_support::create_channel(
        &f.persistence,
        f.company,
        ChannelWrite {
            name: "Launch intake".into(),
            slug: "launch-intake".into(),
            alias_slugs: vec!["intake".into()],
            participant_emails: Some(vec!["@public".into(), "partner@example.com".into()]),
            enabled: true,
            department_id: Some(launch),
            ..ChannelWrite::default()
        },
    )
    .await
    .expect("a public desk");
    super::rooms::room(f, "launch-room", research, &[f.member_principal, helper]).await;

    sqlx::query(
        "INSERT INTO unit_budgets(company_id,unit_id,period,cap_micros,created_by) VALUES($1,$2,'month',400000000,$3)",
    )
    .bind(f.company)
    .bind(launch.as_uuid())
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(f.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO knowledge_documents(id,company_id,unit_id,name,access_level,content,content_sha256,uploaded_by) \
         VALUES($1,$2,$3,'Plan',0,$4,sha256(convert_to($4,'UTF8')),$5)",
    )
    .bind(Uuid::new_v4())
    .bind(f.company)
    .bind(launch.as_uuid())
    .bind(format!("knowledge content {SECRET}"))
    .bind(f.owner)
    .execute(f.pool())
    .await
    .unwrap();
    Launch { root, launch }
}

#[tokio::test]
async fn blueprint_export_writes_every_carried_kind_and_lists_what_it_leaves_out() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let fixture = launch(&f).await;
    let bytes = export(&f, f.owner, fixture.launch, Encoding::Json)
        .await
        .unwrap();
    let document = document(&bytes, Encoding::Json);
    let unit = &document.unit;
    let member = address_of(&f, f.member_principal).await;
    let owner = address_of(&f, f.owner_principal).await;
    let worker = address_of(&f, f.agent_principal).await;

    assert_eq!(unit.slug.as_str(), "launch");
    assert_eq!(unit.name.as_deref(), Some("Launch"));
    assert_eq!(unit.kind, Some(DepartmentKind::Goal));
    assert_eq!(
        unit.target_date,
        Some(TargetDate::Date(
            chrono::NaiveDate::from_ymd_opt(2027, 3, 1).unwrap()
        ))
    );
    assert_eq!(unit.charter.as_deref(), Some("Ship to fifty pilots."));
    assert!(
        matches!(unit.escalation, Some(EscalationSpec::Policy(policy)) if policy.notify == DepartmentRole::Sponsor)
    );
    let budgets = unit.budgets.as_ref().unwrap();
    assert_eq!(
        (budgets[0].period, budgets[0].cap_micros),
        (BudgetPeriod::Month, 400_000_000)
    );
    let roles = unit.roles.as_ref().unwrap();
    assert_eq!(roles.lead, Some(Holder(Some(worker.as_str().into()))));
    let sponsors = roles.sponsors.as_ref().unwrap();
    assert_eq!(sponsors.decider, Some(Holder(Some(member.as_str().into()))));
    assert_eq!(
        sponsors.informed.as_ref().unwrap(),
        &vec![crate::entities::value_objects::PrincipalSlug::from(
            owner.as_str()
        )]
    );
    let members: Vec<&str> = unit
        .members
        .iter()
        .flatten()
        .map(|slug| slug.as_str())
        .collect();
    assert!(
        members.contains(&"helper") && members.contains(&member.as_str()),
        "{members:?}"
    );

    // The skill owned here, in full.
    assert_eq!(unit.skills.len(), 1);
    let skill = &unit.skills[0];
    assert_eq!(skill.slug.as_str(), "launch-checklist");
    assert_eq!(skill.instructions.as_deref(), Some("Follow the steps.\n"));
    assert_eq!(
        skill.required_tools.as_ref().unwrap()[0].as_str(),
        "crm.lookup"
    );

    // The agent homed in `launch`, written here, with its grants in order.
    let helper = unit
        .agents
        .iter()
        .find(|agent| agent.slug.as_str() == "helper")
        .expect("helper");
    assert!(
        document.unit.units[0]
            .agents
            .iter()
            .all(|agent| agent.slug.as_str() != "helper")
    );
    assert_eq!(helper.name.as_deref(), Some("Helper"));
    assert_eq!(helper.prompt.as_deref(), Some("Help the launch."));
    assert_eq!(helper.description.as_deref(), Some("Does the legwork."));
    let tools = helper.tools.as_ref().unwrap();
    assert!(
        matches!(&tools[0].source, GrantSource::Builtin(tool) if tool.0 == AgentBuiltinTool::MessageSend)
    );
    assert!(
        matches!(&tools[1].source, GrantSource::Mcp(mcp) if mcp.connection.as_str() == "crm" && mcp.operation.as_str() == "lookup")
    );
    assert_eq!(tools[1].alias.as_ref().unwrap().as_str(), "crm_lookup");
    assert!(
        matches!(&tools[2].source, GrantSource::Http(http) if http.connection.as_str() == "weather" && http.operation.as_str() == "lookup")
    );
    assert_eq!(tools[2].alias.as_ref().unwrap().as_str(), "weather");
    assert_eq!(
        helper
            .skills
            .as_ref()
            .unwrap()
            .iter()
            .map(|slug| slug.as_str())
            .collect::<Vec<_>>(),
        ["launch-checklist", "company-style"]
    );
    assert_eq!(helper.open_to_public, Some(false));

    // The unit's own desk under `desk`; the public desk with its allowlist; the room in `research`.
    assert_eq!(
        unit.desk.as_ref().unwrap().slug.as_ref().unwrap().as_str(),
        "launch"
    );
    let intake = unit
        .desks
        .iter()
        .find(|desk| desk.slug.as_ref().unwrap().as_str() == "launch-intake")
        .unwrap();
    assert_eq!(intake.access, Some(DeskAccess::Public));
    assert_eq!(
        intake.allowlist.as_ref().unwrap()[0].as_str(),
        "partner@example.com"
    );
    assert_eq!(intake.aliases.as_ref().unwrap()[0].as_str(), "intake");
    assert_eq!(unit.units.len(), 1, "the archived child is not written");
    let research = &unit.units[0];
    assert_eq!(research.slug.as_str(), "research");
    let room = &research.rooms[0];
    assert_eq!(room.slug.as_str(), "launch-room");
    let roster: Vec<&str> = room
        .roster
        .iter()
        .flatten()
        .map(|slug| slug.as_str())
        .collect();
    assert!(
        roster.contains(&"helper") && roster.contains(&member.as_str()),
        "{roster:?}"
    );

    for expected in [
        Omission::ArchivedUnit { unit: "old".into() },
        Omission::McpConnection {
            unit: "launch".into(),
            connection: "crm".into(),
        },
        Omission::HttpConnection {
            unit: "launch".into(),
            slug: "weather".into(),
            origin: "https://weather.example".into(),
        },
        Omission::ModelConnection {
            unit: "launch".into(),
            provider: "anthropic".into(),
            default: true,
        },
        Omission::KnowledgeDocuments {
            unit: "launch".into(),
            count: 1,
        },
        Omission::SkillFiles {
            skill: "launch-checklist".into(),
            count: 1,
        },
    ] {
        assert!(
            document.omitted.contains(&expected),
            "missing {expected:?} in {:?}",
            document.omitted
        );
    }
}

#[tokio::test]
async fn blueprint_export_is_byte_stable_in_both_encodings_and_holds_no_secret() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let fixture = launch(&f).await;
    for encoding in [Encoding::Json, Encoding::Yaml] {
        let first = export(&f, f.owner, fixture.launch, encoding).await.unwrap();
        let second = export(&f, f.owner, fixture.launch, encoding).await.unwrap();
        assert_eq!(first, second, "{encoding:?}");
        let text = String::from_utf8(first.clone()).unwrap();
        assert!(!text.contains(SECRET), "{encoding:?} export holds a secret");
        assert!(!text.contains("knowledge content"));
        let back = document(&first, encoding);
        let json = document(
            &export(&f, f.owner, fixture.launch, Encoding::Json)
                .await
                .unwrap(),
            Encoding::Json,
        );
        assert_eq!(
            back, json,
            "{encoding:?} parses back to the JSON export's value"
        );
    }
    // The stored credentials exist, so their absence below is not vacuous.
    let stored: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM company_mcp_credentials WHERE company_id = $1 AND envelope LIKE '%' || $2 || '%') \
              + (SELECT count(*) FROM workflow_http_credentials WHERE company_id = $1 AND envelope LIKE '%' || $2 || '%') \
              + (SELECT count(*) FROM company_model_connections WHERE company_id = $1 AND api_key LIKE '%' || $2 || '%')",
    )
    .bind(f.company)
    .bind(SECRET)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(stored, 3);
    // The root's document: the whole company, no `members` on the root, no secret either way.
    let yaml = export(&f, f.owner, fixture.root, Encoding::Yaml)
        .await
        .unwrap();
    assert!(!String::from_utf8(yaml).unwrap().contains(SECRET));
    let root = export(&f, f.owner, fixture.root, Encoding::Json)
        .await
        .unwrap();
    assert!(!String::from_utf8(root.clone()).unwrap().contains(SECRET));
    let root = document(&root, Encoding::Json);
    assert_eq!(root.unit.members, None);
    assert!(
        root.unit
            .units
            .iter()
            .any(|unit| unit.slug.as_str() == "launch")
    );
    assert!(
        !String::from_utf8(serde_json::to_vec(&root).unwrap())
            .unwrap()
            .contains(SECRET)
    );
}

#[tokio::test]
async fn blueprint_export_refuses_to_copy_restricted_skill_text() {
    use crate::{
        entities::access_level::AccessLevel,
        use_cases::skill::{SkillManagementPersistence, SkillWrite},
    };
    let Some(f) = Departments::new().await else {
        return;
    };
    let unit = f.create("Protected skills", None).await.id;
    let restricted = SkillManagementPersistence::create_company(
        &f.persistence,
        f.owner,
        f.company,
        unit.as_uuid(),
        SkillWrite {
            slug: "protected-guide".into(),
            name: "Protected guide".into(),
            description: "Instructions for restricted work.".into(),
            instructions: "Restricted guide body.".into(),
            access_level: Some(AccessLevel::L6),
            files: None,
            required_tools: None,
            created_by: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        export(&f, f.owner, unit, Encoding::Json).await,
        Err(AppError::Forbidden(message)) if message.contains("public skill revisions")
    ));

    let child = f.create("Child export", Some(unit)).await.id;
    let bytes = export(&f, f.owner, child, Encoding::Json).await.unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("protected-guide"));
    let agent = AgentPersistence::create(
        &f.persistence,
        f.company,
        AgentWrite {
            name: "Inherited guide reader".into(),
            slug: "inherited-guide-reader".into(),
            skill_ids: vec![restricted.id],
            ..AgentWrite::default()
        },
    )
    .await
    .unwrap();
    register_native_agent_address(&f.persistence, &agent).await;
    f.use_cases
        .add_member(
            f.owner,
            f.company,
            child,
            principal_of_agent(&f, agent.id).await,
        )
        .await
        .unwrap();
    assert!(matches!(
        export(&f, f.owner, child, Encoding::Json).await,
        Err(AppError::Forbidden(message)) if message.contains("public skill revisions")
    ));
}

#[tokio::test]
async fn blueprint_export_refuses_an_over_bound_subtree_and_an_archived_unit() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let big = f.create("Big", None).await.id;
    for i in 0..32 {
        f.create(&format!("Part {i}"), Some(big)).await;
    }
    match export(&f, f.owner, big, Encoding::Json).await {
        Err(AppError::BadRequest(message)) => {
            assert!(
                message.starts_with("blueprint.too_large:") && message.contains("32 units"),
                "{message}"
            )
        }
        other => panic!(
            "expected blueprint.too_large, got {:?}",
            other.map(|bytes| bytes.len())
        ),
    }
    let archived = f.create("Gone", None).await.id;
    f.use_cases
        .archive_department(f.owner, f.company, archived, OpenWork::Refuse)
        .await
        .unwrap();
    assert!(matches!(
        export(&f, f.owner, archived, Encoding::Json).await,
        Err(AppError::Conflict(message)) if message.starts_with("blueprint.unit_archived:")
    ));
    // Another company's unit is the stranger's 404.
    let foreign_root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
            .bind(f.foreign_company)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(matches!(
        export(&f, f.owner, DepartmentId::new(foreign_root), Encoding::Json).await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn blueprint_http_grant_export_plan_apply_round_trip_and_enforcement() {
    use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
    use crate::application::blueprint::operation::RefusalCode;
    use crate::application::workflow::WorkflowActor;
    use crate::application::workflow::connection_level::ConnectionLevelCommand;
    use crate::application::workflow::http::{
        HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
    };
    use crate::application::workflow::publication::ToolSnapshot;
    use crate::application::workflow::registry::ToolContract;
    use crate::domain::workflow::CompanyId;
    use crate::entities::access_level::AccessLevel;
    use crate::entities::value_objects::HttpConnectionSlug;

    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let billing = f.create("Billing", Some(root)).await.id;
    let legal = f.create("Legal", Some(root)).await.id;
    let company = CompanyId::new(f.company);
    let actor = WorkflowActor::authenticated(f.owner).unwrap();

    // Seed a ready model on root so agents can be created.
    exec(
        &f,
        "INSERT INTO company_model_connections(id, company_id, provider, api_key, models, unit_id, default_for_unit) \
         VALUES (gen_random_uuid(), $1, 'openai', 'enc:v2:fixture', ARRAY['gpt-4o'], $2, true) \
         ON CONFLICT DO NOTHING",
        &[f.company, root.as_uuid()],
    )
    .await;

    let make_op = |name: &str| HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name: TypeName::parse(name).unwrap(),
                connection: None,
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {"id": {"type": "string"}},
                    "required": ["id"],
                    "additionalProperties": false
                }),
                output_schema: crate::application::workflow::registry::http_result_schema(
                    serde_json::json!(true),
                ),
            },
            policy: ApprovedActionPolicy {
                capability: TypeName::parse("http.request").unwrap(),
                policy_revision: 1,
                effect: ActionEffect::Read,
                recovery: ActionRecovery::Reconcile,
            },
        },
        approval_required: false,
    };

    let stripe = f
        .persistence
        .create_http(
            company,
            actor,
            Some(billing),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("stripe-eu").unwrap(),
                origin: HttpOrigin::parse("https://eu.stripe.test").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    let stripe = f
        .persistence
        .set_http_level(ConnectionLevelCommand {
            company,
            actor,
            connection: stripe.id,
            expected_revision: stripe.revision,
            access_level: AccessLevel::L2,
        })
        .await
        .unwrap();
    let stripe = f
        .persistence
        .register_http_operation(
            company,
            actor,
            stripe.id,
            stripe.revision,
            make_op("invoices.get"),
        )
        .await
        .unwrap();

    let legal_conn = f
        .persistence
        .create_http(
            company,
            actor,
            Some(legal),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("legal-api").unwrap(),
                origin: HttpOrigin::parse("https://legal.test").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    f.persistence
        .register_http_operation(
            company,
            actor,
            legal_conn.id,
            legal_conn.revision,
            make_op("contracts.get"),
        )
        .await
        .unwrap();

    let source = br#"
format_version: 1
unit:
  slug: billing
  agents:
    - slug: billing-bot
      name: Billing Bot
      model: { provider: openai, model: gpt-4o }
      tools:
        - http: { connection: stripe-eu, operation: invoices.get }
          alias: get_invoice
"#;
    let cases = blueprints(&f);
    let preview = cases
        .preview(f.owner, f.company, billing, source, Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    let digest = preview.plan_digest.clone().expect("plan digest");
    let has_callout = preview.operations.iter().any(|op| {
        op["callouts"].as_array().is_some_and(|notes| {
            notes.iter().any(|n| {
                let text = n.as_str().unwrap_or("");
                text.contains("stripe-eu")
                    && text.contains("access level 2")
                    && text.contains("invoices.get")
            })
        })
    });
    assert!(
        has_callout,
        "expected HTTP grant callout: {:?}",
        preview.operations
    );

    // Apply, export, and verify round-trip re-plans to 0 operations.
    cases
        .apply(
            f.owner,
            f.company,
            billing,
            source,
            Encoding::Yaml,
            digest,
            "http-grant-apply-1".into(),
        )
        .await
        .unwrap()
        .expect("apply succeeds");
    let exported_bytes = export(&f, f.owner, billing, Encoding::Yaml).await.unwrap();
    let exported_doc = document(&exported_bytes, Encoding::Yaml);
    let bot = exported_doc
        .unit
        .agents
        .iter()
        .find(|a| a.slug.as_str() == "billing-bot")
        .expect("exported agent");
    let tools = bot.tools.as_ref().unwrap();
    assert_eq!(tools.len(), 1);
    assert!(
        matches!(&tools[0].source, GrantSource::Http(h) if h.connection.as_str() == "stripe-eu" && h.operation.as_str() == "invoices.get")
    );
    assert_eq!(tools[0].alias.as_ref().unwrap().as_str(), "get_invoice");
    assert!(exported_doc.omitted.contains(&Omission::HttpConnection {
        unit: "billing".into(),
        slug: "stripe-eu".into(),
        origin: "https://eu.stripe.test".into(),
    }));
    let replanned = cases
        .preview(f.owner, f.company, billing, &exported_bytes, Encoding::Yaml)
        .await
        .unwrap();
    assert!(replanned.refusals.is_empty(), "{:?}", replanned.refusals);
    assert!(
        replanned.operations.is_empty(),
        "round-trip must plan 0 operations: {:?}",
        replanned.operations
    );

    // Out-of-unit HTTP connection refused.
    let out_of_unit = br#"
format_version: 1
unit:
  slug: billing
  agents:
    - slug: billing-bot
      tools:
        - http: { connection: legal-api, operation: contracts.get }
"#;
    let refused_reach = cases
        .preview(f.owner, f.company, billing, out_of_unit, Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(
        refused_reach
            .refusals
            .iter()
            .map(|r| (r.code, r.path.as_str()))
            .collect::<Vec<_>>(),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[billing-bot].tools[0].connection"
        )]
    );

    // Revoked operation refused.
    let stripe = f
        .persistence
        .revoke_http_operation(
            company,
            actor,
            stripe.id,
            stripe.revision,
            TypeName::parse("invoices.get").unwrap(),
        )
        .await
        .unwrap();
    let refused_revoked = cases
        .preview(f.owner, f.company, billing, source, Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(
        refused_revoked
            .refusals
            .iter()
            .map(|r| (r.code, r.path.as_str()))
            .collect::<Vec<_>>(),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[billing-bot].tools[0].operation"
        )]
    );

    // Disabled connection refused.
    let stripe = f
        .persistence
        .register_http_operation(
            company,
            actor,
            stripe.id,
            stripe.revision,
            make_op("invoices.get"),
        )
        .await
        .unwrap();
    f.persistence
        .set_http_enabled(company, actor, stripe.id, stripe.revision, false)
        .await
        .unwrap();
    let refused_disabled = cases
        .preview(f.owner, f.company, billing, source, Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(
        refused_disabled
            .refusals
            .iter()
            .map(|r| (r.code, r.path.as_str()))
            .collect::<Vec<_>>(),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[billing-bot].tools[0].connection"
        )]
    );
}
