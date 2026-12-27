//! `blueprint_procedure_`, `blueprint_procedure_competing_`, `blueprint_schedule_` and the
//! extended `blueprint_roundtrip_` (plan 10 p04 B2 focused checks; gate `10B-P04-D1` D1.8):
//! carried procedures and binding schedules planned, applied through the real owners,
//! re-planned and exported on the test database.
use super::blueprint_apply::{
    apply_as, blueprints, count, digest, operations, planned_apply, ready_model, team,
};
use super::blueprint_export::address_of;
use super::*;
use crate::adapters::workflow_source::WorkflowSourceDecoder;
use crate::application::blueprint::Encoding;
use crate::application::blueprint::operation::RefusalCode;
use crate::application::ports::blueprint::ApplyRefusal;
use crate::application::workflow::lifecycle::{
    DefinitionService, DefinitionTarget, DraftContent, PublishDraft, SaveDraft,
};
use crate::application::workflow::{IdempotencyKey, LifecycleAuthorizer};
use crate::domain::workflow::{DraftRevision, VersionId, WorkflowId};
use crate::use_cases::agent::SpamScanning;

/// A procedure a desk's message and a schedule can both start: every input is optional.
pub(in crate::adapters::persistence) fn schedulable(workflow: Uuid, body: &str) -> String {
    format!(
        r#"format_version: 1
workflow_id: {workflow}
input_schema:
  type: object
  properties:
    message: {{type: string}}
    source_message: {{type: string, maxLength: 128}}
    subject: {{type: string, maxLength: 998}}
    sender: {{type: string, maxLength: 320}}
    scheduled_for: {{type: string, maxLength: 64}}
  additionalProperties: false
parameter_schema: {{type: object, additionalProperties: false}}
output_schema:
  type: object
  properties: {{body: {{type: string, maxLength: 16384}}}}
  required: [body]
  additionalProperties: false
resources: []
entry: reply
steps:
  reply:
    type: data.map
    with:
      value: {{literal: {{body: {body}}}}}
      output_schema:
        literal:
          type: object
          properties: {{body: {{type: string, maxLength: 16384}}}}
          required: [body]
          additionalProperties: false
    routes: {{success: $end}}
limits: {{max_steps: 10, max_context_bytes: 65536}}
"#
    )
}

pub(in crate::adapters::persistence) fn indented(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// `team` carrying procedure `id` (its `workflow_id` is `stated`) and binding it on `team-help`,
/// with the binding's `schedules` block, if any.
fn carried(id: Uuid, stated: Uuid, body: &str, schedules: &str) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {id}\n      title: \
         Acknowledge\n      source: |\n{source}  desks:\n    - slug: team-help\n      name: Team \
         help\n      bindings:\n        - procedure: {{id: {id}}}\n{schedules}",
        source = indented(&schedulable(stated, body), 8),
    )
}

/// The service the editor's routes use for a definition, without HTTP or MCP selections.
fn editor(f: &Departments) -> ProductionLikeEditor {
    DefinitionService::new(
        LifecycleAuthorizer::new(
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        ),
        f.persistence.clone(),
        WorkflowSourceDecoder,
        crate::adapters::persistence::workflow::step_builtins::StepBuiltinPublicationDirectory {
            persistence: f.persistence.clone(),
        },
    )
}

type ProductionLikeEditor = DefinitionService<
    LifecycleAuthorizer<PostgresPersistence, PostgresPersistence, PostgresPersistence>,
    PostgresPersistence,
    WorkflowSourceDecoder,
    crate::adapters::persistence::workflow::step_builtins::StepBuiltinPublicationDirectory,
>;

fn target(f: &Departments, workflow: Uuid) -> DefinitionTarget {
    DefinitionTarget {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: WorkflowActor::authenticated(f.owner).unwrap(),
        workflow: WorkflowId::new(workflow),
    }
}

/// Save `source` as the owner at the revision after `revision` (`None`: a new definition).
async fn editor_save(
    f: &Departments,
    workflow: Uuid,
    revision: Option<u64>,
    source: String,
) -> crate::application::workflow::lifecycle::LifecycleResult<()> {
    editor(f)
        .save(SaveDraft {
            target: target(f, workflow),
            expected: revision.map(|revision| DraftRevision::new(revision).unwrap()),
            content: DraftContent {
                title: "Acknowledge".into(),
                description: String::new(),
                source,
            },
        })
        .await
        .map(drop)
}

async fn editor_publish(
    f: &Departments,
    workflow: Uuid,
    revision: u64,
) -> crate::application::workflow::lifecycle::LifecycleResult<VersionId> {
    let version = VersionId::new(Uuid::new_v4());
    editor(f)
        .publish(PublishDraft {
            target: target(f, workflow),
            expected: DraftRevision::new(revision).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("editor:{}", version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .map(|_| version)
}

async fn exported(f: &Departments, unit: DepartmentId) -> String {
    String::from_utf8(
        super::blueprint_export::export(f, f.owner, unit, Encoding::Yaml)
            .await
            .unwrap(),
    )
    .unwrap()
}

/// The versions of `workflow` the `team-help` desk's bindings bind.
async fn bound_versions(f: &Departments, workflow: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT configuration.version_id FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration \
           ON configuration.company_id = binding.company_id \
          AND configuration.binding_id = binding.id \
          AND configuration.revision = binding.configuration_revision \
         JOIN workflow_versions AS version \
           ON version.company_id = configuration.company_id \
          AND version.id = configuration.version_id \
         WHERE binding.company_id = $1 AND version.workflow_id = $2",
    )
    .bind(f.company)
    .bind(workflow)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// The definition's revision, and its versions newest first: (id, draft revision).
async fn revisions(f: &Departments, workflow: Uuid) -> (i64, Vec<(Uuid, i64)>) {
    let revision = sqlx::query_scalar(
        "SELECT revision FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(workflow)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let versions = sqlx::query_as(
        "SELECT id, draft_revision FROM workflow_versions \
         WHERE company_id = $1 AND workflow_id = $2 ORDER BY draft_revision DESC",
    )
    .bind(f.company)
    .bind(workflow)
    .fetch_all(f.pool())
    .await
    .unwrap();
    (revision, versions)
}

async fn compiled_hash(f: &Departments, version: Uuid) -> String {
    let mut connection = f.pool().acquire().await.unwrap();
    let bundle = crate::adapters::persistence::workflow::selectable_version_on(
        &mut connection,
        crate::domain::workflow::CompanyId::new(f.company),
        VersionId::new(version),
    )
    .await
    .unwrap()
    .unwrap();
    bundle.compiled().content_hash().to_owned()
}

async fn refusals(
    f: &Departments,
    unit: DepartmentId,
    source: &str,
) -> Vec<crate::application::blueprint::operation::Refusal> {
    blueprints(f, SpamScanning::Available)
        .preview(f.owner, f.company, unit, source.as_bytes(), Encoding::Yaml)
        .await
        .unwrap()
        .refusals
}

fn kinds(applied: &crate::application::ports::blueprint::Application) -> Vec<&str> {
    applied.operations.iter().map(|op| op.op.as_str()).collect()
}

#[tokio::test]
async fn blueprint_procedure_a_carried_source_publishes_what_the_editor_publishes() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    // A source written for another id is rebased to the stated one (D1.4).
    let source = carried(id, Uuid::new_v4(), "Received.", "");
    let applied = planned_apply(&f, f.owner, team, &source, "carried")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        kinds(&applied),
        vec!["create_desk", "create_procedure", "create_binding"],
        "the procedure is published before the binding that binds it"
    );
    assert_eq!(operations(&f, team, &source).await, 0, "replans to nothing");
    let managing: Uuid = sqlx::query_scalar(
        "SELECT managing_department_id FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(managing, team.as_uuid(), "the stating unit manages it");
    let (revision, versions) = revisions(&f, id).await;
    assert_eq!((revision, versions.len()), (1, 1));
    assert_eq!(bound_versions(&f, id).await, vec![versions[0].0]);
    let stored: String = sqlx::query_scalar(
        "SELECT source FROM workflow_versions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(versions[0].0)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        stored,
        schedulable(id, "Received."),
        "the stored text is the rebased one"
    );

    // The editor publishing the same source under the same id, in another company, compiles the
    // same workflow.
    let Some(other) = Departments::new().await else {
        return;
    };
    editor_save(&other, id, None, schedulable(id, "Received."))
        .await
        .unwrap();
    let edited = editor_publish(&other, id, 1).await.unwrap();
    assert_eq!(
        compiled_hash(&f, versions[0].0).await,
        compiled_hash(&other, edited.as_uuid()).await
    );

    // A changed source is one revision and its publication; the binding moves to it.
    let changed = carried(id, id, "Got it.", "");
    let applied = planned_apply(&f, f.owner, team, &changed, "carried-changed")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kinds(&applied), vec!["update_procedure", "update_binding"]);
    let (revision, versions) = revisions(&f, id).await;
    assert_eq!(revision, 2);
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].1, 2, "published from the revision it saved");
    assert_eq!(bound_versions(&f, id).await, vec![versions[0].0]);
    assert_eq!(operations(&f, team, &changed).await, 0);

    // Export carries it with its current source, and the export re-plans to nothing.
    let document = exported(&f, team).await;
    assert!(document.contains(&format!("id: {id}")), "{document}");
    assert!(document.contains("Got it."), "{document}");
    assert_eq!(operations(&f, team, &document).await, 0, "{document}");
}

#[tokio::test]
async fn blueprint_procedure_an_invalid_source_refuses_the_whole_apply_and_leaves_no_draft() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    let invalid = schedulable(id, "Received.").replace("type: data.map", "type: data.nothing");
    let source = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {id}\n      title: \
         Broken\n      source: |\n{}  desks:\n    - slug: team-extra\n      name: Extra\n",
        indented(&invalid, 8)
    );
    let refused = refusals(&f, team, &source).await;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].code, RefusalCode::Invalid);
    assert_eq!(refused[0].path, format!("unit.procedures[{id}].source"));
    let applied = apply_as(&f, f.owner, team, &source, &"0".repeat(64), "broken")
        .await
        .unwrap();
    assert!(
        matches!(applied, Err(ApplyRefusal::Refused(_))),
        "{applied:?}"
    );
    let drafts = count(
        &f,
        &format!("SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = '{id}'"),
    )
    .await;
    assert_eq!(drafts, 0, "no draft is left");
    let desks = count(
        &f,
        "SELECT count(*) FROM addresses WHERE company_id = $1 AND slug = 'team-extra'",
    )
    .await;
    assert_eq!(desks, 0, "nothing else of the document is written");
}

#[tokio::test]
async fn blueprint_procedure_outside_draft_archived_and_agent_origin_are_refused() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let refused = |refusals: &[crate::application::blueprint::operation::Refusal]| {
        refusals
            .iter()
            .map(|refusal| refusal.code)
            .collect::<Vec<_>>()
    };

    // A procedure the editor made at the root is managed outside the team.
    let outside = Uuid::new_v4();
    editor_save(&f, outside, None, schedulable(outside, "Root."))
        .await
        .unwrap();
    editor_publish(&f, outside, 1).await.unwrap();
    let source = carried(outside, outside, "Root.", "");
    assert!(
        refused(&refusals(&f, team, &source).await).contains(&RefusalCode::OutsideTarget),
        "{:?}",
        refusals(&f, team, &source).await
    );

    // The team's own procedure, with a draft saved after its publication.
    let id = Uuid::new_v4();
    let source = carried(id, id, "Received.", "");
    planned_apply(&f, f.owner, team, &source, "carried")
        .await
        .unwrap()
        .unwrap();
    editor_save(&f, id, Some(1), schedulable(id, "Draft."))
        .await
        .unwrap();
    assert_eq!(
        refused(&refusals(&f, team, &source).await),
        vec![RefusalCode::ProcedureDraft]
    );
    editor_publish(&f, id, 2).await.unwrap();
    // Published, the source is unchanged and the binding moves to the editor's version.
    let current = carried(id, id, "Draft.", "");
    let moved = planned_apply(&f, f.owner, team, &current, "moved")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kinds(&moved), vec!["update_binding"]);

    // Archived, it is restored in the editor first.
    editor(&f)
        .archive(target(&f, id), DraftRevision::new(2).unwrap())
        .await
        .unwrap();
    let codes = refused(&refusals(&f, team, &current).await);
    assert!(codes.contains(&RefusalCode::Conflict), "{codes:?}");

    // An agent's plan carries no procedure (proposal 2).
    let fresh = Uuid::new_v4();
    let document = crate::application::blueprint::parse::parse(
        carried(fresh, fresh, "Agent.", "").as_bytes(),
        Encoding::Yaml,
    )
    .unwrap();
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let deployment = templates.blueprint();
    let inputs = crate::application::ports::blueprint::BlueprintReads::plan_inputs(
        &f.persistence,
        crate::domain::workflow::CompanyId::new(f.company),
        team,
        &crate::application::blueprint::plan::names(&document),
        f.owner,
        &deployment,
    )
    .await
    .unwrap();
    let origin = crate::application::blueprint::operation::Origin::Agent {
        own_unit: team,
        selected_agents: Vec::new(),
    };
    let outcome = crate::application::blueprint::plan::plan(
        &document,
        &inputs,
        &origin,
        &deployment.catalogue,
    )
    .unwrap();
    let refusals = outcome.unwrap_err();
    assert!(
        refusals
            .list
            .iter()
            .any(|refusal| refusal.code == RefusalCode::ProcedureSource),
        "{refusals:?}"
    );
}

/// A product publication racing an apply that carries the same procedure (D1.7): the company
/// lock serializes them, so one wins and the other is stale or refused, and the definition never
/// keeps a revision its versions do not account for.
#[tokio::test]
async fn blueprint_procedure_competing_a_product_publication_and_an_apply_never_half_write() {
    for round in 0..3 {
        let Some(f) = Departments::new().await else {
            return;
        };
        let (_, team) = team(&f).await;
        let id = Uuid::new_v4();
        let first = carried(id, id, "Received.", "");
        planned_apply(&f, f.owner, team, &first, "carried")
            .await
            .unwrap()
            .unwrap();
        let changed = carried(id, id, "From the document.", "");
        let plan_digest = digest(&f, f.owner, team, &changed).await;
        let product = async {
            editor_save(&f, id, Some(1), schedulable(id, "From the editor."))
                .await
                .ok()?;
            editor_publish(&f, id, 2).await.ok()
        };
        let apply = apply_as(&f, f.owner, team, &changed, &plan_digest, "racing");
        let (published, applied) = tokio::join!(product, apply);
        let applied = applied.unwrap();
        let (revision, versions) = revisions(&f, id).await;
        assert_eq!(versions.len(), 2, "round {round}: one winner: {applied:?}");
        assert_eq!(
            versions[0].1, revision,
            "round {round}: the latest version is the definition's revision"
        );
        match applied {
            Ok(_) => assert!(published.is_none(), "round {round}: both won"),
            Err(ApplyRefusal::Stale { .. }) => assert!(published.is_some()),
            Err(ApplyRefusal::Refused(refusals)) => {
                // The product's draft was saved and not yet published when apply planned again.
                assert_eq!(refusals.list[0].code, RefusalCode::ProcedureDraft);
                assert!(published.is_some());
            }
            other => panic!("round {round}: {other:?}"),
        }
    }
}

fn schedules(lines: &[&str]) -> String {
    let mut block = String::from("          schedules:\n");
    for line in lines {
        block.push_str(&format!("            - {line}\n"));
    }
    block
}

#[derive(sqlx::FromRow, Debug, PartialEq)]
struct Schedule {
    name: String,
    interval_seconds: Option<i64>,
    timezone: String,
    enabled: bool,
}

async fn live_schedules(f: &Departments) -> Vec<Schedule> {
    sqlx::query_as(
        "SELECT name, interval_seconds, timezone, enabled FROM channel_schedules \
         WHERE company_id = $1 ORDER BY name",
    )
    .bind(f.company)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn blueprint_schedule_create_change_and_pause_and_none_is_deleted() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    let source = carried(
        id,
        id,
        "Received.",
        &schedules(&[
            "{name: hourly, every: 3600, timezone: UTC}",
            "{name: launch, at: '2099-01-01T09:00:00Z', timezone: Europe/Ljubljana}",
        ]),
    );
    let applied = planned_apply(&f, f.owner, team, &source, "scheduled")
        .await
        .unwrap()
        .unwrap();
    let created = kinds(&applied)
        .iter()
        .filter(|kind| **kind == "create_schedule")
        .count();
    assert_eq!(created, 2, "{:?}", kinds(&applied));
    assert_eq!(
        live_schedules(&f).await,
        vec![
            Schedule {
                name: "hourly".into(),
                interval_seconds: Some(3600),
                timezone: "UTC".into(),
                enabled: true
            },
            Schedule {
                name: "launch".into(),
                interval_seconds: None,
                timezone: "Europe/Ljubljana".into(),
                enabled: true
            },
        ]
    );
    assert_eq!(operations(&f, team, &source).await, 0);
    let document = exported(&f, team).await;
    for expected in [
        "name: hourly",
        "every: 3600",
        "name: launch",
        "2099-01-01T09:00:00Z",
    ] {
        assert!(document.contains(expected), "{expected} in\n{document}");
    }
    assert_eq!(operations(&f, team, &document).await, 0, "{document}");

    // A changed cadence and a pause; the product's own path is the owner.
    let changed = carried(
        id,
        id,
        "Received.",
        &schedules(&[
            "{name: hourly, every: 7200, timezone: UTC}",
            "{name: launch, at: '2099-01-01T09:00:00Z', timezone: Europe/Ljubljana, enabled: false}",
        ]),
    );
    let applied = planned_apply(&f, f.owner, team, &changed, "rescheduled")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        kinds(&applied),
        vec!["update_schedule", "set_schedule_enabled"]
    );
    let live = live_schedules(&f).await;
    assert_eq!(live[0].interval_seconds, Some(7200));
    assert!(!live[1].enabled, "paused");
    assert_eq!(operations(&f, team, &changed).await, 0);

    // A list naming one schedule, or none, deletes nothing.
    for partial in [
        carried(
            id,
            id,
            "Received.",
            &schedules(&["{name: hourly, every: 7200, timezone: UTC}"]),
        ),
        carried(id, id, "Received.", ""),
    ] {
        assert_eq!(operations(&f, team, &partial).await, 0, "{partial}");
    }
    assert_eq!(live_schedules(&f).await.len(), 2);

    // A one-off is created only in the future (r2.8).
    let past = carried(
        id,
        id,
        "Received.",
        &schedules(&["{name: late, at: '2020-01-01T00:00:00Z', timezone: UTC}"]),
    );
    let refused = refusals(&f, team, &past).await;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].code, RefusalCode::Invalid);
    assert!(
        refused[0].path.ends_with(".schedules[late].at"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn blueprint_schedule_an_archived_units_desk_is_refused_with_unit_archived() {
    use crate::application::use_cases::schedule::SchedulePersistence;
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    let source = carried(
        id,
        id,
        "Received.",
        &schedules(&["{name: hourly, every: 3600, timezone: UTC}"]),
    );
    planned_apply(&f, f.owner, team, &source, "scheduled")
        .await
        .unwrap()
        .unwrap();
    let (schedule, desk, binding): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT id, channel_id, binding_id FROM channel_schedules WHERE company_id = $1",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.use_cases
        .archive_department(
            f.owner,
            f.company,
            team,
            crate::application::ports::department::OpenWork::Cancel,
        )
        .await
        .unwrap();
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    let company = crate::domain::workflow::CompanyId::new(f.company);
    let write = crate::entities::schedule::ScheduleWrite {
        name: "daily".into(),
        schedule_type: crate::entities::schedule::ScheduleType::Interval,
        interval_seconds: Some(86_400),
        scheduled_at: None,
        timezone: crate::entities::schedule::ScheduleTimezone::utc(),
        binding_id: binding,
        enabled: true,
    };
    let created = f.persistence.create(actor, company, desk, write).await;
    assert!(
        matches!(created, Err(AppError::UnitArchived)),
        "{created:?}"
    );
    let resumed = f
        .persistence
        .set_enabled(actor, company, schedule, true)
        .await;
    assert!(
        matches!(resumed, Err(AppError::UnitArchived)),
        "{resumed:?}"
    );
    // Pausing stops work, so an archived unit still allows it.
    f.persistence
        .set_enabled(actor, company, schedule, false)
        .await
        .unwrap();
}

/// A unit whose desk uses all three binding forms, a schedule and a carried procedure, exported,
/// applied in a second company on its own database, exports to the same document.
#[tokio::test]
async fn blueprint_roundtrip_bindings_schedules_and_a_carried_procedure_export_the_same() {
    let Some(first) = Departments::new().await else {
        return;
    };
    let (_, team_a) = team(&first).await;
    let id = Uuid::new_v4();
    let source = format!(
        "format_version: 1\nunit:\n  slug: team\n  roles: {{lead: scout}}\n  members: [scout]\n  \
         agents:\n    - slug: scout\n      name: Scout\n      model: {{provider: openai, model: \
         gpt-4o}}\n  procedures:\n    - id: {id}\n      title: Acknowledge\n      source: \
         |\n{source}  desks:\n    - slug: team-help\n      name: Team help\n      bindings:\n        \
         - responder: {{agent: scout, reply: autonomous}}\n        - template: {{name: \
         role-lead-response, trigger: mentioned}}\n        - procedure: {{id: {id}}}\n{schedules}",
        source = indented(&schedulable(id, "Received."), 8),
        schedules = schedules(&["{name: hourly, every: 3600, timezone: UTC}"]),
    );
    planned_apply(&first, first.owner, team_a, &source, "first")
        .await
        .unwrap()
        .unwrap();
    let exported_a = exported(&first, team_a).await;
    for expected in [
        "reply: autonomous",
        "role-lead-response",
        "name: hourly",
        &format!("id: {id}"),
    ] {
        assert!(exported_a.contains(expected), "{expected} in\n{exported_a}");
    }
    let Some(database) = own_database().await else {
        return;
    };
    let second = Departments::on(database.pool.clone()).await;
    let root_b = second.root_id().await;
    ready_model(&second, root_b).await;
    let owner_a = address_of(&first, first.owner_principal).await;
    let owner_b = address_of(&second, second.owner_principal).await;
    let member_a = address_of(&first, first.member_principal).await;
    let member_b = address_of(&second, second.member_principal).await;
    let into_b = exported_a
        .replace(&owner_a, &owner_b)
        .replace(&member_a, &member_b);
    planned_apply(&second, second.owner, root_b, &into_b, "second")
        .await
        .unwrap()
        .unwrap();
    let team_b: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = 'team'")
            .bind(second.company)
            .fetch_one(second.pool())
            .await
            .unwrap();
    let exported_b = exported(&second, DepartmentId::new(team_b)).await;
    assert_eq!(
        exported_b
            .replace(&owner_b, &owner_a)
            .replace(&member_b, &member_a),
        exported_a
    );
}

/// A procedure that runs an agent, `scout`, and replies.
fn runs_scout(workflow: Uuid) -> String {
    schedulable(workflow, "acknowledged").replace(
        "entry: reply\nsteps:\n",
        "entry: triage\nsteps:\n  triage:\n    type: ai.classify\n    with:\n      agent: \
         {literal: scout}\n      context: {object: {untrusted_message: {literal: hello}}}\n      \
         output_schema: {literal: {type: string, enum: [billing, other]}}\n    routes: {success: \
         reply}\n",
    )
}

/// B2-F2: one document creates an agent and carries a procedure that runs it. The plan assumes
/// the agent; apply creates it, publishes it as a responder's agent is published, and the
/// procedure's version captures its real identity. The export re-plans to nothing.
#[tokio::test]
async fn blueprint_procedure_a_carried_source_may_run_an_agent_the_same_document_creates() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    let document = format!(
        "format_version: 1\nunit:\n  slug: team\n  members: [scout]\n  agents:\n    - slug: \
         scout\n      name: Scout\n      model: {{provider: openai, model: gpt-4o}}\n  \
         procedures:\n    - id: {id}\n      title: Acknowledge\n      source: |\n{source}  \
         desks:\n    - slug: team-help\n      name: Team help\n      bindings:\n        - \
         procedure: {{id: {id}}}\n",
        source = indented(&runs_scout(id), 8),
    );
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team,
            document.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{document}");
    let applied = planned_apply(&f, f.owner, team, &document, "runs-scout")
        .await
        .unwrap();
    assert!(applied.is_ok(), "{applied:?}");

    let scout: Uuid = sqlx::query_scalar(
        "SELECT agent.id FROM agents AS agent WHERE agent.company_id = $1 AND agent.slug = 'scout' \
         AND EXISTS(SELECT 1 FROM agent_revisions AS revision \
                    WHERE revision.company_id = agent.company_id AND revision.agent_id = agent.id)",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .expect("the created agent is published");
    let versions = bound_versions(&f, id).await;
    assert_eq!(versions.len(), 1);
    let agents: Vec<Uuid> = sqlx::query_scalar(
        "SELECT agent_ids FROM workflow_versions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(versions[0])
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        agents,
        vec![scout],
        "the version captured the agent, not the preview's"
    );
    assert_eq!(operations(&f, team, &document).await, 0);
    let out = exported(&f, team).await;
    assert_eq!(operations(&f, team, &out).await, 0, "{out}");
}

#[tokio::test]
async fn blueprint_procedure_model_only_step_skill_limit_projects_earlier_skill_edits() {
    use crate::entities::skill::LayerSkillTarget;

    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let id = Uuid::new_v4();
    let classifier = runs_scout(id);
    let agent_run = classifier.replace("type: ai.classify", "type: agent.run");
    let document = |source: &str, skills: &str| {
        format!(
            "format_version: 1\nunit:\n  slug: team\n  members: [scout]\n  agents:\n    - slug: scout\n      name: Scout\n      model: {{provider: openai, model: gpt-4o}}\n  procedures:\n    - id: {id}\n      title: Acknowledge\n      source: |\n{}{skills}",
            indented(source, 8),
        )
    };
    planned_apply(
        &f,
        f.owner,
        team,
        &document(&agent_run, ""),
        "start-model-skills",
    )
    .await
    .unwrap()
    .unwrap();

    let p = std::sync::Arc::new(f.persistence.clone());
    let use_cases = crate::use_cases::skill::SkillUseCases::new(p.clone(), p.clone(), p);
    for (slug, instructions) in [
        ("triage-a", "é".repeat(1024)),
        ("triage-b", "b".repeat(2049)),
    ] {
        let skill = use_cases
            .create_company(
                f.owner,
                f.company,
                Some(team.as_uuid()),
                crate::use_cases::skill::SkillWrite {
                    slug: slug.into(),
                    name: slug.into(),
                    description: "Triage instructions".into(),
                    instructions,
                    access_level: None,
                    files: None,
                    required_tools: None,
                    created_by: None,
                },
            )
            .await
            .unwrap();
        use_cases
            .attach_layer_skill(
                f.owner,
                f.company,
                LayerSkillTarget::Step {
                    workflow_id: id,
                    step_key: "triage".into(),
                },
                skill.id,
            )
            .await
            .unwrap();
    }

    assert!(
        refusals(&f, team, &document(&agent_run, ""))
            .await
            .is_empty()
    );
    let refused = refusals(&f, team, &document(&classifier, "")).await;
    assert!(
        refused
            .iter()
            .any(|item| item.code == RefusalCode::ModelOnlyStepSkillsTooLarge
                && item.path.contains("triage")
                && item.message.contains("4097 bytes")),
        "{refused:?}"
    );
    assert_eq!(revisions(&f, id).await.0, 1);

    let shorter = format!(
        "  skills:\n    - slug: triage-b\n      instructions: {}\n",
        "b".repeat(2048)
    );
    let exact = document(&classifier, &shorter);
    let applied = planned_apply(&f, f.owner, team, &exact, "exact-model-skill-bytes")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kinds(&applied), vec!["update_skill", "update_procedure"]);
    assert_eq!(revisions(&f, id).await.0, 2);
}
