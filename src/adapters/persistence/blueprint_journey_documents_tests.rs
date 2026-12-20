//! `blueprint_journey_` (plan 10, 07A items 2–5): a person's journeys through export, edit,
//! preview and apply on the test database, one company or two. The Builder's journey (07A item 1)
//! is `workflow/blueprint_journey_tests.rs`.
use super::blueprint_apply::{
    apply_as, blueprints, contents, digest, operations, planned_apply, ready_model, team,
};
use super::blueprint_carried::{indented, schedulable};
use super::blueprint_export::{address_of, connections_with, export};
use super::*;
use crate::application::agent::{AgentDraftPersistence, AgentPublicationScope, SaveCompanyAgent};
use crate::application::blueprint::document::Omission;
use crate::application::blueprint::operation::RefusalCode;
use crate::application::blueprint::{Encoding, parse::parse};
use crate::application::ports::blueprint::ApplyRefusal;
use crate::entities::agent_capability::AgentId;
use crate::use_cases::agent::{AgentWrite, SpamScanning};
use crate::use_cases::skill::AgentCapabilityReader;

async fn exported(f: &Departments, unit: DepartmentId) -> String {
    String::from_utf8(export(f, f.owner, unit, Encoding::Yaml).await.unwrap()).unwrap()
}

/// The primary address of the person `user`.
async fn person_address(f: &Departments, user: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT address.slug::text FROM addresses AS address \
         JOIN principals AS principal ON principal.company_id = address.company_id \
          AND principal.id = address.principal_id \
         WHERE address.company_id = $1 AND principal.user_id = $2 AND address.is_primary",
    )
    .bind(f.company)
    .bind(user)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// The MCP, HTTP and model connections of the export fixture at `unit`, its model connection the
/// unit's default in place of the fixture's, and an MCP endpoint an agent may be granted (the
/// export fixture's marks a secret in its query, which a grant refuses).
async fn connections_at(f: &Departments, unit: DepartmentId) {
    sqlx::query(
        "UPDATE company_model_connections SET default_for_unit = false WHERE company_id = $1",
    )
    .bind(f.company)
    .execute(f.pool())
    .await
    .unwrap();
    connections_with(f, unit, "https://crm.example/rpc").await;
}

async fn unit_slug(f: &Departments, unit: DepartmentId) -> String {
    sqlx::query_scalar("SELECT slug::text FROM departments WHERE id = $1")
        .bind(unit.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

async fn agent_prompt(f: &Departments, slug: &str) -> Option<String> {
    sqlx::query_scalar("SELECT system_prompt FROM agents WHERE company_id = $1 AND slug = $2")
        .bind(f.company)
        .bind(slug)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// The agent `slug`'s prompt edited in the product, as its editor saves it.
async fn edit_prompt(f: &Departments, slug: &str, prompt: &str) {
    let agent: Uuid =
        sqlx::query_scalar("SELECT id FROM agents WHERE company_id = $1 AND slug = $2")
            .bind(f.company)
            .bind(slug)
            .fetch_one(f.pool())
            .await
            .unwrap();
    let state = f
        .persistence
        .load_capabilities(f.company, agent, None)
        .await
        .unwrap()
        .unwrap();
    f.persistence
        .save_company_agent(SaveCompanyAgent {
            scope: AgentPublicationScope {
                company: CompanyId::new(f.company),
                actor: WorkflowActor::authenticated(f.owner).unwrap(),
                agent: AgentId::new(agent),
            },
            expected_revision: state.agent.draft_revision,
            tools: None,
            write: AgentWrite {
                name: state.agent.name,
                slug: state.agent.slug,
                provider: state.agent.provider,
                model: state.agent.model,
                system_prompt: Some(prompt.into()),
                skill_ids: state.skills.into_iter().map(|skill| skill.id).collect(),
                ..AgentWrite::default()
            },
        })
        .await
        .unwrap();
}

/// `document` with its `unit` changed by `change`, written back as YAML.
fn edited(document: &str, change: impl FnOnce(&mut serde_yaml::Value)) -> String {
    let mut value: serde_yaml::Value = serde_yaml::from_str(document).unwrap();
    change(&mut value["unit"]);
    serde_yaml::to_string(&value).unwrap()
}

fn set_prompt(unit: &mut serde_yaml::Value, agent: &str, prompt: &str) {
    let agents = unit["agents"].as_sequence_mut().unwrap();
    let agent = agents
        .iter_mut()
        .find(|spec| spec["slug"].as_str() == Some(agent))
        .unwrap();
    agent["prompt"] = prompt.into();
}

/// 07A.2 Change. A manager exports a unit, edits one prompt and adds one member, and previews
/// exactly two operations. An edit elsewhere in the company before apply leaves the plan
/// current; an edit to the same agent makes it stale, and the new preview shows that edit as the
/// value the document changes.
#[tokio::test]
async fn blueprint_journey_change_a_unit_from_its_export() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    let member = address_of(&f, f.member_principal).await;
    planned_apply(&f, f.owner, team, &contents(&member), "setup")
        .await
        .unwrap()
        .unwrap();
    let other = f.create("Other", Some(root)).await.id;
    planned_apply(
        &f,
        f.owner,
        other,
        "format_version: 1\nunit:\n  slug: other\n  agents:\n    - {slug: clerk, name: Clerk, model: {provider: openai, model: gpt-4o}}\n",
        "clerk",
    )
    .await
    .unwrap()
    .unwrap();

    let document = exported(&f, team).await;
    assert_eq!(operations(&f, team, &document).await, 0, "{document}");
    let admin = person_address(&f, f.admin).await;
    let changed = edited(&document, |unit| {
        set_prompt(unit, "scout", "Scout the market.");
        unit["members"]
            .as_sequence_mut()
            .unwrap()
            .push(admin.as_str().into());
    });
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, team, changed.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    let mut kinds: Vec<&str> = preview
        .operations
        .iter()
        .map(|op| op["op"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["add_member", "update_agent"], "{changed}");
    let plan_digest = preview.plan_digest.unwrap();

    // An edit elsewhere: the plan stays current and applies.
    edit_prompt(&f, "clerk", "File everything.").await;
    let applied = apply_as(&f, f.owner, team, &changed, &plan_digest, "change")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(applied.operations.len(), 2);
    assert_eq!(
        agent_prompt(&f, "scout").await.as_deref(),
        Some("Scout the market.")
    );

    // An edit to the same agent: stale, and the new preview shows the edit it would replace.
    let again = edited(&changed, |unit| {
        set_prompt(unit, "scout", "Scout the region.")
    });
    let plan_digest = digest(&f, f.owner, team, &again).await;
    edit_prompt(&f, "scout", "Edited in the product.").await;
    let stale = apply_as(&f, f.owner, team, &again, &plan_digest, "again")
        .await
        .unwrap();
    let Err(ApplyRefusal::Stale { plan_digest: fresh }) = stale else {
        panic!("{stale:?}")
    };
    assert_eq!(
        agent_prompt(&f, "scout").await.as_deref(),
        Some("Edited in the product."),
        "a stale apply writes nothing"
    );
    let replanned = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, team, again.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(replanned.plan_digest.as_deref(), Some(fresh.as_str()));
    assert_ne!(fresh, plan_digest);
    let update = replanned
        .operations
        .iter()
        .find(|op| op["op"] == "update_agent")
        .expect("the agent's update");
    assert_eq!(
        update["changes"]["prompt"],
        serde_json::json!({"from": "Edited in the product.", "to": "Scout the region."}),
        "{update}"
    );
}

/// A root holding a goal unit with every kind a document carries: a skill, an agent with a
/// built-in and an MCP grant, a carried procedure bound on a desk with a schedule, a room, roles,
/// a budget and a child unit.
fn company_document(root: &str, member: &str, procedure: Uuid) -> String {
    format!(
        r#"format_version: 1
unit:
  slug: {root}
  units:
    - slug: launch
      name: Launch
      kind: goal
      target_date: 2027-03-01
      charter: Ship to fifty pilots.
      members: [{member}, helper]
      roles: {{lead: helper, sponsors: {{decider: {member}}}}}
      budgets: [{{period: month, cap_micros: 400000000}}]
      skills:
        - {{slug: launch-checklist, name: Checklist, description: The steps., instructions: Follow the steps.}}
      agents:
        - slug: helper
          name: Helper
          prompt: Help the launch.
          model: {{provider: openai, model: gpt-4o}}
          skills: [launch-checklist]
          tools: [{{builtin: message.send}}, {{mcp: {{connection: crm, operation: lookup}}}}]
      procedures:
        - id: {procedure}
          title: Acknowledge
          source: |
{source}      desks:
        - slug: launch-plans
          name: Launch plans
          bindings:
            - procedure: {{id: {procedure}}}
              schedules:
                - {{name: hourly, every: 3600, timezone: UTC}}
      rooms:
        - {{slug: launch-room, name: Launch room, roster: [{member}, helper]}}
      units:
        - {{slug: research, name: Research, members: [{member}]}}
"#,
        source = indented(&schedulable(procedure, "Received."), 12),
    )
}

/// 07A.3 Recreate. A company's root, holding units, agents, skills, desks, rooms, a carried
/// procedure, a binding and a schedule, is exported. In a fresh database a new company plans it:
/// before its connections exist and while the document names the first company's people, the
/// plan lists every one of them as an unknown reference in one answer. After the connections
/// exist and the people are mapped, it lists none; the apply exports an equal document, and
/// `omitted` names what did not travel.
#[tokio::test]
async fn blueprint_journey_recreate_a_company_from_its_root() {
    let Some(first) = Departments::new().await else {
        return;
    };
    let root_a = first.root_id().await;
    ready_model(&first, root_a).await;
    connections_at(&first, root_a).await;
    let root_slug_a = unit_slug(&first, root_a).await;
    let member_a = address_of(&first, first.member_principal).await;
    let procedure = Uuid::new_v4();
    planned_apply(
        &first,
        first.owner,
        root_a,
        &company_document(&root_slug_a, &member_a, procedure),
        "build",
    )
    .await
    .unwrap()
    .unwrap();
    let document = exported(&first, root_a).await;
    for expected in [
        "slug: launch",
        "slug: research",
        "slug: helper",
        "slug: launch-checklist",
        "slug: launch-plans",
        "slug: launch-room",
        "name: hourly",
        "connection: crm",
        &format!("id: {procedure}"),
    ] {
        assert!(document.contains(expected), "{expected} in\n{document}");
    }
    let omitted = parse(document.as_bytes(), Encoding::Yaml).unwrap().omitted;
    for expected in [
        Omission::McpConnection {
            unit: root_slug_a.as_str().into(),
            connection: "crm".into(),
        },
        Omission::HttpConnection {
            unit: root_slug_a.as_str().into(),
            slug: "weather".into(),
            origin: "https://weather.example".into(),
        },
        Omission::ModelConnection {
            unit: root_slug_a.as_str().into(),
            provider: "anthropic".into(),
            default: true,
        },
    ] {
        assert!(omitted.contains(&expected), "{expected:?} in {omitted:?}");
    }

    let Some(database) = own_database().await else {
        return;
    };
    let second = Departments::on(database.pool.clone()).await;
    let root_b = second.root_id().await;
    ready_model(&second, root_b).await;
    let root_slug_b = unit_slug(&second, root_b).await;
    // The importer's root is its own: a text edit.
    let imported = document.replace(&root_slug_a, &root_slug_b);
    let people_a = [
        person_address(&first, first.owner).await,
        person_address(&first, first.admin).await,
        member_a.clone(),
    ];
    let before = blueprints(&second, SpamScanning::Available)
        .preview(
            second.owner,
            second.company,
            root_b,
            imported.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert!(before.plan_digest.is_none());
    assert!(
        before
            .refusals
            .iter()
            .all(|refusal| refusal.code == RefusalCode::UnknownReference),
        "{:?}",
        before.refusals
    );
    // The units name the member and, as the binding's `run_as`, the owner; the root's own
    // membership is the company's and is not written.
    let named: Vec<&String> = people_a
        .iter()
        .filter(|person| document.contains(person.as_str()))
        .collect();
    assert_eq!(named, [&people_a[0], &people_a[2]], "{document}");
    for person in named {
        assert!(
            before
                .refusals
                .iter()
                .any(|refusal| refusal.message.contains(person.as_str())),
            "{person} in {:?}",
            before.refusals
        );
    }
    assert!(
        before
            .refusals
            .iter()
            .any(|refusal| refusal.path.ends_with(".connection")),
        "crm in {:?}",
        before.refusals
    );

    // The connections exist and the people are mapped: nothing is unknown.
    connections_at(&second, root_b).await;
    let people_b = [
        person_address(&second, second.owner).await,
        person_address(&second, second.admin).await,
        address_of(&second, second.member_principal).await,
    ];
    let mapped = people_a
        .iter()
        .zip(&people_b)
        .fold(imported, |text, (a, b)| {
            text.replace(a.as_str(), b.as_str())
        });
    planned_apply(&second, second.owner, root_b, &mapped, "recreate")
        .await
        .unwrap()
        .unwrap();
    let again = people_b
        .iter()
        .zip(&people_a)
        .fold(exported(&second, root_b).await, |text, (b, a)| {
            text.replace(b.as_str(), a.as_str())
        })
        .replace(&root_slug_b, &root_slug_a);
    assert_eq!(again, document);
}

/// 07A.4 Share. A unit exported in one company is applied in another under a unit its importer
/// chose. The importer's edits are text edits on the document; a document has no parameters to
/// fill.
#[tokio::test]
async fn blueprint_journey_share_a_unit_with_another_company() {
    let Some(first) = Departments::new().await else {
        return;
    };
    let (_, team_a) = team(&first).await;
    let member_a = address_of(&first, first.member_principal).await;
    planned_apply(&first, first.owner, team_a, &contents(&member_a), "first")
        .await
        .unwrap()
        .unwrap();
    let document = exported(&first, team_a).await;

    let Some(database) = own_database().await else {
        return;
    };
    let second = Departments::on(database.pool.clone()).await;
    let root_b = second.root_id().await;
    ready_model(&second, root_b).await;
    let partners = second.create("Partners", Some(root_b)).await.id;
    let member_b = address_of(&second, second.member_principal).await;
    let mut shared = document.clone();
    for (from, to) in [
        (member_a.as_str(), member_b.as_str()),
        ("name: Scout\n", "name: Partner scout\n"),
        ("charter: Ship it.\n", "charter: Ship it for partners.\n"),
    ] {
        assert!(shared.contains(from), "{from} in\n{shared}");
        shared = shared.replace(from, to);
    }
    let parameters = format!("parameters: {{member: {member_b}}}\n{shared}");
    assert!(parse(parameters.as_bytes(), Encoding::Yaml).is_err());

    planned_apply(&second, second.owner, partners, &shared, "share")
        .await
        .unwrap()
        .unwrap();
    let (team_b, parent, charter): (Uuid, Uuid, Option<String>) = sqlx::query_as(
        "SELECT id, parent_id, charter FROM departments WHERE company_id = $1 AND slug = 'team'",
    )
    .bind(second.company)
    .fetch_one(second.pool())
    .await
    .unwrap();
    assert_eq!(parent, partners.as_uuid());
    assert_eq!(charter.as_deref(), Some("Ship it for partners."));
    let scout: String =
        sqlx::query_scalar("SELECT name FROM agents WHERE company_id = $1 AND slug = 'scout'")
            .bind(second.company)
            .fetch_one(second.pool())
            .await
            .unwrap();
    assert_eq!(scout, "Partner scout");
    assert_eq!(exported(&second, DepartmentId::new(team_b)).await, shared);
}

/// 07A.5, the reviewer case: a goal whose only deciding sponsor is an agent, bound to a template
/// whose approval asks that role's people, is refused at plan, so nothing can be applied.
#[tokio::test]
async fn blueprint_journey_a_reviewer_role_held_only_by_an_agent_is_refused() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = r#"format_version: 1
unit:
  slug: team
  units:
    - slug: launch
      name: Launch
      kind: goal
      members: [launch-lead]
      roles: {lead: launch-lead, sponsors: {decider: launch-lead}}
      agents:
        - {slug: launch-lead, name: Launch lead, model: {provider: openai, model: gpt-4o}}
      desks:
        - slug: launch-plans
          name: Launch plans
          bindings: [{template: {name: goal-plan-approve-dispatch}}]
"#;
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, team, source.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert!(preview.plan_digest.is_none());
    assert!(
        preview
            .refusals
            .iter()
            .any(|refusal| refusal.code == RefusalCode::RoleUnfilled),
        "{:?}",
        preview.refusals
    );
    let applied = apply_as(&f, f.owner, team, source, &"0".repeat(64), "agent-reviewer")
        .await
        .unwrap();
    assert!(
        matches!(applied, Err(ApplyRefusal::Refused(_))),
        "{applied:?}"
    );
    let units: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM departments WHERE company_id = $1 AND slug = 'launch'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(units, 0);
}
