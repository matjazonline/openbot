//! `blueprint_plan_references_` (plan 10, 02 focused checks; gate `10B-P02-D1` r3): the preview
//! over the real plan read. An export plans back to nothing through the database; every missing
//! name is reported together; a deleted MCP or disabled HTTP connection is not kept; reach decides what resolves; an archived target and over-bound
//! stated lists are refused; unstated lists are never read, whatever their size.
use super::blueprint_export::{Launch, blueprints, exec, export, launch};
use super::*;
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::Encoding;
use crate::application::blueprint::operation::RefusalCode;
use crate::application::blueprint::preview::Preview;
use crate::application::ports::blueprint::MAX_PLAN_LIST_ROWS;
use crate::application::ports::department::OpenWork;

async fn preview(
    f: &Departments,
    target: DepartmentId,
    source: &str,
    encoding: Encoding,
) -> AppResult<Preview> {
    blueprints(f)
        .preview(f.owner, f.company, target, source.as_bytes(), encoding)
        .await
}

fn refusal_paths(preview: &Preview) -> Vec<(RefusalCode, String)> {
    let mut paths: Vec<_> = preview
        .refusals
        .iter()
        .map(|refusal| (refusal.code, refusal.path.clone()))
        .collect();
    paths.sort_by(|a, b| a.1.cmp(&b.1));
    paths
}

/// `count` people of the company (root members), each also a member of `unit` when given; none
/// has an address.
pub(super) async fn bulk_people(
    f: &Departments,
    root: DepartmentId,
    unit: Option<DepartmentId>,
    count: usize,
) {
    let users: Vec<Uuid> = (0..count).map(|_| Uuid::new_v4()).collect();
    let principals: Vec<Uuid> = (0..count).map(|_| Uuid::new_v4()).collect();
    let tag = Uuid::new_v4().simple().to_string();
    // A person principal and its root membership reference each other (deferred keys).
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO users(id, username, email) \
         SELECT id, 'bulk-' || $2 || '-' || n, 'bulk-' || $2 || '-' || n || '@example.com' \
         FROM unnest($1::uuid[]) WITH ORDINALITY AS person(id, n)",
    )
    .bind(&users)
    .bind(&tag)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO principals(id, company_id, kind, user_id, display_label) \
         SELECT principal, $1, 'person', person, 'Bulk person' \
         FROM unnest($2::uuid[], $3::uuid[]) AS bulk(principal, person)",
    )
    .bind(f.company)
    .bind(&principals)
    .bind(&users)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id, department_id, principal_id, access_level) \
         SELECT $1, $2, principal, 0 FROM unnest($3::uuid[]) AS bulk(principal)",
    )
    .bind(f.company)
    .bind(root.as_uuid())
    .bind(&principals)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    if let Some(unit) = unit {
        sqlx::query(
            "INSERT INTO department_members(company_id, department_id, principal_id) \
             SELECT $1, $2, principal FROM unnest($3::uuid[]) AS bulk(principal)",
        )
        .bind(f.company)
        .bind(unit.as_uuid())
        .bind(&principals)
        .execute(f.pool())
        .await
        .unwrap();
    }
}

/// The ready model the fixture's `helper` agent is pinned to, owned by `unit`.
async fn openai_at(f: &Departments, unit: DepartmentId) {
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit) \
         VALUES($1,$2,'openai','sk-test',ARRAY['gpt-4o'],false) \
         ON CONFLICT (company_id, provider) DO UPDATE SET api_key = 'sk-test', unit_id = $2, \
             models = ARRAY(SELECT DISTINCT unnest(company_model_connections.models || ARRAY['gpt-4o']))",
    )
    .bind(f.company)
    .bind(unit.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn blueprint_plan_references_an_export_plans_back_to_nothing_through_the_database() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let Launch { root, launch } = launch(&f).await;
    openai_at(&f, root).await;
    for encoding in [Encoding::Json, Encoding::Yaml] {
        let bytes = export(&f, f.owner, launch, encoding).await.unwrap();
        let source = String::from_utf8(bytes).unwrap();
        let at_unit = preview(&f, launch, &source, encoding).await.unwrap();
        assert_eq!(at_unit.refusals, Vec::new(), "{source}");
        assert_eq!(
            at_unit.operations,
            Vec::<serde_json::Value>::new(),
            "{source}"
        );
        assert!(at_unit.plan_digest.is_some());
        // At its parent the document's root is a direct child: still nothing to do.
        let at_parent = preview(&f, root, &source, encoding).await.unwrap();
        assert_eq!(at_parent.refusals, Vec::new());
        assert_eq!(at_parent.operations, Vec::<serde_json::Value>::new());
    }

    // A soft-deleted connection no longer resolves, for an `mcp` grant as for `existing`.
    let source =
        String::from_utf8(export(&f, f.owner, launch, Encoding::Json).await.unwrap()).unwrap();
    exec(
        &f,
        "UPDATE company_mcp_connections SET deleted_at = now(), enabled = false, unit_id = NULL \
          WHERE company_id = $1 AND slug = 'crm'",
        &[f.company],
    )
    .await;
    let refused = preview(&f, launch, &source, Encoding::Json).await.unwrap();
    assert_eq!(
        refusal_paths(&refused),
        [(
            RefusalCode::UnknownReference,
            "unit.agents[helper].tools[1].connection".into()
        )]
    );
    assert!(refused.plan_digest.is_none());

    // A disabled HTTP connection no longer resolves for a kept tool (B1-R1-F2).
    exec(
        &f,
        "UPDATE workflow_http_connections SET enabled = false WHERE company_id = $1",
        &[f.company],
    )
    .await;
    let disabled = preview(&f, launch, &source, Encoding::Json).await.unwrap();
    let http: Vec<_> = disabled
        .refusals
        .iter()
        .filter(|refusal| refusal.message.contains("HTTP connection"))
        .map(|refusal| {
            (
                refusal.code,
                refusal.path.starts_with("unit.agents[helper].tools["),
            )
        })
        .collect();
    assert_eq!(
        http,
        [(RefusalCode::UnknownReference, true)],
        "{:?}",
        disabled.refusals
    );
}

#[tokio::test]
async fn blueprint_plan_references_reports_every_missing_name_and_resolves_by_reach() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let Launch { root, launch } = launch(&f).await;
    openai_at(&f, root).await;
    let sibling = f.create("Sibling", Some(root)).await.id;
    super::blueprint_export::skill(&f, sibling, "sibling-skill", serde_json::json!([])).await;
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit) \
         VALUES($1,$2,'groq','sk-test',ARRAY['g-large'],false)",
    )
    .bind(f.company)
    .bind(sibling.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let source = r#"
format_version: 1
unit:
  slug: launch
  members: [nobody]
  agents:
    - slug: helper
      skills: [launch-checklist, company-style, sibling-skill, missing-skill]
      tools:
        - {mcp: {connection: crm, operation: absent}}
        - {mcp: {connection: nowhere, operation: lookup}}
        - {existing: not-bound}
    - slug: fresh
      name: Fresh
      model: {provider: groq, model: g-large}
"#;
    let found = preview(&f, launch, source, Encoding::Yaml).await.unwrap();
    assert_eq!(
        refusal_paths(&found),
        [
            (
                RefusalCode::UnknownReference,
                "unit.agents[fresh].model".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[helper].skills[2]".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[helper].skills[3]".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[helper].tools[0].operation".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[helper].tools[1].connection".into()
            ),
            (
                RefusalCode::UnknownReference,
                "unit.agents[helper].tools[2]".into()
            ),
            (RefusalCode::UnknownReference, "unit.members[nobody]".into()),
        ],
        "an ancestor's skill resolves, a sibling's skill and model do not"
    );
}

#[tokio::test]
async fn blueprint_plan_references_refuses_an_archived_target_and_reads_only_stated_lists() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let root_slug: String = sqlx::query_scalar("SELECT slug::text FROM departments WHERE id = $1")
        .bind(root.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    let crowd = f.create("Crowd", Some(root)).await.id;
    // More units than a document may hold, and more members than the plan list bound.
    for index in 0..34 {
        f.create(&format!("Spare {index}"), Some(root)).await;
    }
    bulk_people(&f, root, Some(crowd), MAX_PLAN_LIST_ROWS + 1).await;

    let renamed = preview(
        &f,
        crowd,
        "format_version: 1\nunit: {slug: crowd, name: The crowd}\n",
        Encoding::Yaml,
    )
    .await
    .unwrap();
    assert_eq!(renamed.refusals, Vec::new());
    assert_eq!(
        renamed.operations.len(),
        1,
        "members unstated: not read, not bounded"
    );

    let stated = preview(
        &f,
        crowd,
        "format_version: 1\nunit: {slug: crowd, members: []}\n",
        Encoding::Yaml,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&stated, AppError::BadRequest(message) if message.starts_with("blueprint.too_large")),
        "{stated:?}"
    );

    // The root with more than 500 people plans in place: its members are never read.
    let at_root = preview(
        &f,
        root,
        &format!("format_version: 1\nunit: {{slug: {root_slug}, charter: Everyone.}}\n"),
        Encoding::Yaml,
    )
    .await
    .unwrap();
    assert_eq!(at_root.refusals, Vec::new());
    assert_eq!(at_root.operations.len(), 1);

    let gone = f.create("Gone", Some(root)).await.id;
    f.use_cases
        .archive_department(f.owner, f.company, gone, OpenWork::Refuse)
        .await
        .unwrap();
    let archived = preview(
        &f,
        gone,
        "format_version: 1\nunit: {slug: gone, name: Back}\n",
        Encoding::Yaml,
    )
    .await
    .unwrap();
    assert_eq!(
        refusal_paths(&archived),
        [(RefusalCode::UnitArchived, "unit".into())]
    );
    let restore = preview(
        &f,
        gone,
        "format_version: 1\nunit: {slug: gone, archived: false}\n",
        Encoding::Yaml,
    )
    .await
    .unwrap();
    assert_eq!(restore.operations.len(), 1);
    assert_eq!(restore.operations[0]["op"], "restore_unit");
}

#[tokio::test]
async fn builder_blueprint_format_example_plans_with_no_refusals() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    super::blueprint_apply::ready_model(&f, root).await;

    let example = crate::application::blueprint::model_format::EXAMPLE_DOCUMENT;
    assert!(
        crate::application::workflow::provisioning::PLAN_BLUEPRINT_DESCRIPTION.contains(example)
    );

    // Plans cleanly through the real DB-backed preview path.
    let planned = preview(&f, root, example, Encoding::Json).await.unwrap();
    assert_eq!(planned.refusals, Vec::new(), "{:?}", planned.refusals);
    let ops: Vec<&str> = planned
        .operations
        .iter()
        .filter_map(|op| op["op"].as_str())
        .collect();
    assert!(ops.contains(&"create_unit"), "{ops:?}");
    assert!(ops.contains(&"create_agent"), "{ops:?}");
    assert!(ops.contains(&"create_desk"), "{ops:?}");
    assert!(ops.contains(&"create_binding"), "{ops:?}");
    assert!(planned.plan_digest.is_some());

    // Also plans cleanly under agent origin (the path Agent Builder's plan_blueprint uses).
    let parsed =
        crate::application::blueprint::parse::parse(example.as_bytes(), Encoding::Json).unwrap();
    let deployment =
        crate::adapters::persistence::test_support::provisioning_templates().blueprint();
    let inputs = crate::application::ports::blueprint::BlueprintReads::plan_inputs(
        &f.persistence,
        crate::domain::workflow::CompanyId::new(f.company),
        root,
        &crate::application::blueprint::plan::names(&parsed),
        f.owner,
        &deployment,
    )
    .await
    .unwrap();
    let agent_origin = crate::application::blueprint::operation::Origin::Agent {
        own_unit: root,
        selected_agents: Default::default(),
    };
    let outcome = crate::application::blueprint::plan::plan(
        &parsed,
        &inputs,
        &agent_origin,
        &deployment.catalogue,
    )
    .unwrap();
    assert!(outcome.is_ok(), "agent-origin refusals: {outcome:?}");
}
