//! `blueprint_apply_`, `blueprint_apply_authorization_`, `blueprint_apply_idempotent_`,
//! `blueprint_application_record_` (competing writers and bounds: `blueprint_apply_competing_tests.rs`) (plan 10, 03 focused checks;
//! gate `10B-P03-D1` r2): apply through the real owners on the test database.
use super::blueprint_export::address_of;
use super::*;
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::{BlueprintUseCases, Encoding};
use crate::application::ports::blueprint::{Application, ApplyRefusal};
use crate::application::ports::department::DepartmentRoleAssignment;
use crate::use_cases::agent::SpamScanning;

pub(super) fn blueprints(f: &Departments, spam: SpamScanning) -> BlueprintUseCases {
    BlueprintUseCases::new(
        Arc::new(f.persistence.clone()),
        Arc::new(f.persistence.clone()),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                f.persistence.clone(),
                provisioning_templates(),
            ),
        ),
        spam,
        crate::adapters::persistence::test_support::provisioning_templates().blueprint(),
    )
}

pub(super) async fn digest(
    f: &Departments,
    actor: Uuid,
    target: DepartmentId,
    source: &str,
) -> String {
    let preview = blueprints(f, SpamScanning::Available)
        .preview(actor, f.company, target, source.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{source}");
    preview.plan_digest.unwrap()
}

pub(super) async fn operations(f: &Departments, target: DepartmentId, source: &str) -> usize {
    blueprints(f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            target,
            source.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap()
        .operations
        .len()
}

pub(super) async fn apply_as(
    f: &Departments,
    actor: Uuid,
    target: DepartmentId,
    source: &str,
    plan_digest: &str,
    key: &str,
) -> AppResult<Result<Application, ApplyRefusal>> {
    blueprints(f, SpamScanning::Available)
        .apply(
            actor,
            f.company,
            target,
            source.as_bytes(),
            Encoding::Yaml,
            plan_digest.to_owned(),
            key.to_owned(),
        )
        .await
}

/// Preview as `actor`, then apply what was previewed.
pub(super) async fn planned_apply(
    f: &Departments,
    actor: Uuid,
    target: DepartmentId,
    source: &str,
    key: &str,
) -> AppResult<Result<Application, ApplyRefusal>> {
    let plan_digest = digest(f, actor, target, source).await;
    apply_as(f, actor, target, source, &plan_digest, key).await
}

pub(super) async fn count(f: &Departments, sql: &str) -> i64 {
    sqlx::query_scalar(sql)
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

pub(super) async fn ready_model(f: &Departments, unit: DepartmentId) {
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

/// A target `team` under the root, with a ready model at the root.
pub(super) async fn team(f: &Departments) -> (DepartmentId, DepartmentId) {
    let root = f.root_id().await;
    ready_model(f, root).await;
    let team = f.create("Team", Some(root)).await.id;
    (root, team)
}

pub(super) fn contents(member: &str) -> String {
    format!(
        r#"
format_version: 1
unit:
  slug: team
  charter: Ship it.
  members: [{member}, scout]
  skills:
    - {{slug: team-style, name: Style, description: How we write., instructions: Write plainly.}}
  agents:
    - slug: scout
      name: Scout
      model: {{provider: openai, model: gpt-4o}}
      skills: [team-style]
      tools: [{{builtin: search_knowledge}}]
  desks:
    - {{slug: team-help, name: Team help, aliases: [team-questions]}}
  rooms:
    - {{slug: team-room, name: Team room, roster: [{member}, scout]}}
  units:
    - slug: crew
      name: Crew
      charter: Crew things.
      desk: {{name: Crew desk}}
      members: [{member}]
"#
    )
}

#[tokio::test]
async fn blueprint_apply_creates_every_kind_in_one_operation_and_replans_to_nothing() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let member = address_of(&f, f.member_principal).await;
    let source = contents(&member);
    let before = count(
        &f,
        "SELECT count(*) FROM department_administration_events WHERE company_id = $1",
    )
    .await;
    let applied = planned_apply(&f, f.owner, team, &source, "first")
        .await
        .unwrap()
        .unwrap();
    assert!(!applied.replayed);
    let kinds: Vec<&str> = applied.operations.iter().map(|op| op.op.as_str()).collect();
    for kind in [
        "create_unit",
        "create_skill",
        "create_agent",
        "add_member",
        "create_desk",
        "create_room",
        "add_room_member",
        "update_unit",
        "set_up_own_desk",
    ] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    // The document now describes the state: planning it again changes nothing.
    assert_eq!(operations(&f, team, &source).await, 0);
    // One application row, and every administration event of the apply carries its id.
    let events: Vec<Uuid> = sqlx::query_scalar(
        "SELECT operation_id FROM department_administration_events WHERE company_id = $1 \
         ORDER BY created_at DESC, id DESC",
    )
    .bind(f.company)
    .fetch_all(f.pool())
    .await
    .unwrap();
    let new_events = &events[..events.len() - usize::try_from(before).unwrap()];
    assert!(!new_events.is_empty());
    assert!(
        new_events.iter().all(|id| *id == applied.id),
        "{new_events:?}"
    );
    let (actor, role): (Uuid, String) = sqlx::query_as(
        "SELECT actor_principal_id, acting_role FROM blueprint_applications \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(applied.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(actor, f.owner_principal.as_uuid());
    assert_eq!(role, "owner");
    // The new agent's tools and skill were published, not left in a draft.
    let published: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_revisions AS revision JOIN agents AS agent \
           ON agent.company_id = revision.company_id AND agent.id = revision.agent_id \
         WHERE agent.company_id = $1 AND agent.slug = 'scout'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        published >= 2,
        "created, then published with its tools: {published}"
    );
}

/// A late owner refusal (the public-ingress interlock, after a unit, a skill and the agent's
/// create) leaves no unit, skill, agent, principal, desk, event or application behind.
#[tokio::test]
async fn blueprint_apply_a_late_refusal_leaves_nothing_behind() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = r#"
format_version: 1
unit:
  slug: team
  skills:
    - {slug: lost-skill, name: Lost, description: Lost., instructions: Lost.}
  agents:
    - slug: lost-agent
      name: Lost
      model: {provider: openai, model: gpt-4o}
      open_to_public: true
  units:
    - {slug: lost-unit, name: Lost unit}
"#;
    let tables = [
        "SELECT count(*) FROM departments WHERE company_id = $1",
        "SELECT count(*) FROM skills WHERE company_id = $1",
        "SELECT count(*) FROM agents WHERE company_id = $1",
        "SELECT count(*) FROM principals WHERE company_id = $1",
        "SELECT count(*) FROM channels WHERE company_id = $1",
        "SELECT count(*) FROM department_administration_events WHERE company_id = $1",
        "SELECT count(*) FROM blueprint_applications WHERE company_id = $1",
        "SELECT count(*) FROM agent_revisions WHERE company_id = $1",
    ];
    let mut before = Vec::new();
    for sql in tables {
        before.push(count(&f, sql).await);
    }
    let plan_digest = digest(&f, f.owner, team, source).await;
    let refused = blueprints(&f, SpamScanning::Unavailable)
        .apply(
            f.owner,
            f.company,
            team,
            source.as_bytes(),
            Encoding::Yaml,
            plan_digest,
            "late".into(),
        )
        .await
        .unwrap()
        .unwrap_err();
    let ApplyRefusal::Operation { op, error, .. } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(op, "create_agent");
    assert!(matches!(error, AppError::BadRequest(message) if message.contains("Spam scanning")));
    for (sql, before) in tables.iter().zip(before) {
        assert_eq!(count(&f, sql).await, before, "{sql}");
    }
}

#[tokio::test]
async fn blueprint_apply_idempotent_replays_the_same_document_and_refuses_another() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    // An empty plan writes its application row and nothing else (gate r2.5).
    let unchanged = "format_version: 1\nunit: {slug: team}\n";
    let events = "SELECT count(*) FROM department_administration_events WHERE company_id = $1";
    let before = count(&f, events).await;
    let first = planned_apply(&f, f.owner, team, unchanged, "same")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.operations, Vec::new());
    assert_eq!(count(&f, events).await, before);
    let replay = planned_apply(&f, f.owner, team, unchanged, "same")
        .await
        .unwrap()
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.id, first.id);
    let other = "format_version: 1\nunit: {slug: team, charter: Other.}\n";
    let conflict = planned_apply(&f, f.owner, team, other, "same")
        .await
        .unwrap();
    assert!(
        matches!(conflict, Err(ApplyRefusal::KeyConflict)),
        "{conflict:?}"
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM blueprint_applications WHERE company_id = $1"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn blueprint_apply_a_product_edit_between_plan_and_apply_is_stale_unless_untouched() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, name: Renamed}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    // An untouched entity changes: the apply commits.
    f.create("Elsewhere", Some(root)).await;
    let committed = apply_as(&f, f.owner, team, source, &plan_digest, "untouched").await;
    assert!(matches!(committed, Ok(Ok(_))), "{committed:?}");
    // A touched field changes: stale, with the fresh digest.
    let source = "format_version: 1\nunit: {slug: team, charter: Planned.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    f.use_cases
        .update_department(
            f.owner,
            f.company,
            team,
            DepartmentEdit {
                charter: Some(Some("Edited meanwhile.".into())),
                ..DepartmentEdit::default()
            },
        )
        .await
        .unwrap();
    let stale = apply_as(&f, f.owner, team, source, &plan_digest, "touched")
        .await
        .unwrap();
    let Err(ApplyRefusal::Stale { plan_digest: fresh }) = stale else {
        panic!("{stale:?}")
    };
    assert_ne!(fresh, plan_digest);
    assert_eq!(fresh, digest(&f, f.owner, team, source).await);
}

#[tokio::test]
async fn blueprint_apply_authorization_each_step_needs_its_owners_manager() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            team,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    // The lead manages the unit: a skill of its own commits.
    let skill = "format_version: 1\nunit:\n  slug: team\n  skills: [{slug: lead-skill, name: L, description: L., instructions: L.}]\n";
    let committed = planned_apply(&f, f.member, team, skill, "lead-skill").await;
    assert!(matches!(committed, Ok(Ok(_))), "{committed:?}");
    // Its settings are its parent's manager's: the step's owner refuses the lead, as the
    // preview marked it, and nothing is kept.
    let settings = "format_version: 1\nunit: {slug: team, charter: Lead's.}\n";
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.member,
            f.company,
            team,
            settings.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.operations[0]["permitted"], false);
    let refused = planned_apply(&f, f.member, team, settings, "lead-settings")
        .await
        .unwrap();
    assert!(
        matches!(&refused, Err(ApplyRefusal::Operation { op, .. }) if op == "update_unit"),
        "{refused:?}"
    );
    // A stranger is the unit's `NotFound` before anything is read.
    let stranger = apply_as(&f, f.stranger, team, settings, &"0".repeat(64), "stranger").await;
    assert!(
        matches!(stranger, Err(AppError::NotFound(_))),
        "{stranger:?}"
    );
}

#[tokio::test]
async fn blueprint_application_record_refuses_update_and_delete() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    planned_apply(
        &f,
        f.owner,
        team,
        "format_version: 1\nunit: {slug: team}\n",
        "record",
    )
    .await
    .unwrap()
    .unwrap();
    for statement in [
        "UPDATE blueprint_applications SET command_key = 'changed' WHERE company_id = $1",
        "DELETE FROM blueprint_applications WHERE company_id = $1",
    ] {
        let error = sqlx::query(statement)
            .bind(f.company)
            .execute(f.pool())
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("immutable"),
            "{statement}: {error}"
        );
    }
}

/// S3: a kept tool keeps its binding row through an apply that changes another field, whether it
/// is kept by name or stated again as the same choice.
#[tokio::test]
async fn blueprint_apply_keeps_a_kept_tools_binding_row() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let member = address_of(&f, f.member_principal).await;
    planned_apply(&f, f.owner, team, &contents(&member), "create")
        .await
        .unwrap()
        .unwrap();
    let bindings = || async {
        sqlx::query_scalar::<_, Uuid>(
            "SELECT assigned.binding_id FROM agent_draft_bindings AS assigned \
             JOIN agents AS agent ON agent.company_id = assigned.company_id \
              AND agent.id = assigned.agent_id \
             WHERE assigned.company_id = $1 AND agent.slug = 'scout' \
             ORDER BY assigned.position",
        )
        .bind(f.company)
        .fetch_all(f.pool())
        .await
        .unwrap()
    };
    let before = bindings().await;
    assert_eq!(before.len(), 1);
    for (key, tools) in [
        ("by-name", "[{existing: search_knowledge}]"),
        ("restated", "[{builtin: search_knowledge}]"),
    ] {
        let source = format!(
            "format_version: 1\nunit:\n  slug: team\n  agents:\n    - {{slug: scout, name: Scout {key}, tools: {tools}}}\n"
        );
        let applied = planned_apply(&f, f.owner, team, &source, key)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(applied.operations.len(), 1, "{key}");
        assert_eq!(applied.operations[0].op, "update_agent");
        assert_eq!(bindings().await, before, "{key}");
    }
}

/// A desk opened to the public needs spam scanning, or the product's confirmation, which a
/// blueprint never carries (F1): refused as the desk's own step on create and on update alike.
#[tokio::test]
async fn blueprint_apply_a_public_desk_needs_spam_scanning_like_the_product() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let apply = |spam, source: &'static str, key: &'static str| {
        let f = &f;
        async move {
            let plan_digest = digest(f, f.owner, team, source).await;
            blueprints(f, spam)
                .apply(
                    f.owner,
                    f.company,
                    team,
                    source.as_bytes(),
                    Encoding::Yaml,
                    plan_digest,
                    key.to_owned(),
                )
                .await
                .unwrap()
        }
    };
    let created = "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: open-help, name: Open, access: public}]\n";
    let gated = "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: gated, name: Gated}]\n";
    let opened = "format_version: 1\nunit:\n  slug: team\n  desks: [{slug: gated, name: Gated, access: public}]\n";
    let public_desks =
        "SELECT count(*) FROM channels WHERE company_id = $1 AND access_mode = 'public'";
    for (already, (source, op, key)) in [
        (created, "create_desk", "created"),
        (opened, "update_desk", "opened"),
    ]
    .into_iter()
    .enumerate()
    {
        if op == "update_desk" {
            apply(SpamScanning::Unavailable, gated, "gated")
                .await
                .unwrap();
        }
        let refused = apply(SpamScanning::Unavailable, source, op).await;
        assert!(
            matches!(&refused, Err(ApplyRefusal::Operation { op: refused_op, error: AppError::BadRequest(message), .. })
                if refused_op == op && message.contains("Spam scanning")),
            "{op}: {refused:?}"
        );
        assert_eq!(count(&f, public_desks).await, already as i64, "{op}");
        apply(SpamScanning::Available, source, key).await.unwrap();
    }
    assert_eq!(count(&f, public_desks).await, 2);
}

// ---------------------------------------------------------------------------------------------
// Authority: the preview's mark is the apply's outcome (gate r2.1).

#[tokio::test]
async fn blueprint_apply_authorization_permitted_matches_apply() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    let sub = f.create("Sub", Some(team)).await.id;
    let (parent_lead, parent_principal) = teammate(f.pool(), f.company, "member").await;
    for (unit, principal) in [(team, parent_principal), (sub, f.member_principal)] {
        f.use_cases
            .assign_role(
                f.owner,
                f.company,
                unit,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal,
                    decider: false,
                },
            )
            .await
            .unwrap();
    }
    let reviewer = address_of(&f, f.owner_principal).await;
    let viewers = [
        ("owner", f.owner),
        ("admin", f.admin),
        ("parent-lead", parent_lead),
        ("target-lead", f.member),
    ];
    // What the update and archive documents edit, made by the owner first.
    let model = "{provider: openai, model: gpt-4o}";
    let archivable: String = viewers
        .iter()
        .map(|(name, _)| format!("{{slug: x-{name}, name: X}}, "))
        .collect();
    let setup = format!(
        "format_version: 1\nunit:\n  slug: sub\n  skills: [{{slug: shared, name: S, description: S., instructions: S.}}]\n  desks: [{{slug: shared-desk, name: Shared}}]\n  agents: [{{slug: shared-agent, name: Shared, model: {model}}}]\n  units: [{archivable}]\n"
    );
    planned_apply(&f, f.owner, sub, &setup, "setup")
        .await
        .unwrap()
        .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for (viewer, (name, actor)) in viewers.into_iter().enumerate() {
        let unit = |body: String| format!("format_version: 1\nunit:\n  slug: sub\n{body}");
        let documents = [
            unit(format!(
                "  skills: [{{slug: s-{name}, name: S, description: S., instructions: S.}}]\n"
            )),
            format!("format_version: 1\nunit: {{slug: sub, charter: By {name}.}}\n"),
            unit(format!("  roles: {{reviewers: [{reviewer}]}}\n")),
            unit(format!(
                "  units: [{{slug: u-{name}, name: U, desk: {{name: U desk}}}}]\n"
            )),
            unit(format!("  desks: [{{slug: d-{name}, name: D}}]\n")),
            unit(format!(
                "  rooms: [{{slug: r-{name}, name: R, roster: [{reviewer}]}}]\n"
            )),
            unit(format!(
                "  agents: [{{slug: a-{name}, name: A, model: {model}}}]\n"
            )),
            unit(format!(
                "  budgets: [{{period: month, cap_micros: {}}}]\n",
                (viewer + 1) * 1000
            )),
            unit(format!(
                "  skills: [{{slug: shared, name: S, description: S., instructions: By {name}.}}]\n"
            )),
            unit(format!(
                "  desks: [{{slug: shared-desk, name: By {name}}}]\n"
            )),
            unit(format!(
                "  agents: [{{slug: shared-agent, name: By {name}, model: {model}}}]\n"
            )),
            unit(format!("  units: [{{slug: x-{name}, archived: true}}]\n")),
            unit(format!("  units: [{{slug: x-{name}, archived: false}}]\n")),
        ];
        for (index, source) in documents.iter().enumerate() {
            let preview = blueprints(&f, SpamScanning::Available)
                .preview(actor, f.company, sub, source.as_bytes(), Encoding::Yaml)
                .await
                .unwrap();
            assert_eq!(preview.refusals, Vec::new(), "{name} {source}");
            if preview.operations.is_empty() {
                continue; // nothing to do: an earlier step of this viewer was refused
            }
            let permitted = preview
                .operations
                .iter()
                .all(|operation| operation["permitted"] == true);
            for operation in &preview.operations {
                seen.insert((
                    operation["op"].as_str().unwrap().to_owned(),
                    operation["permitted"] == true,
                ));
            }
            let applied = apply_as(
                &f,
                actor,
                sub,
                source,
                preview.plan_digest.as_deref().unwrap(),
                &format!("{name}-{index}"),
            )
            .await
            .unwrap();
            assert_eq!(permitted, applied.is_ok(), "{name} {source}: {applied:?}");
            if applied.is_ok() && index == 2 {
                // Clear it again so the next viewer's reviewer step is planned too.
                f.use_cases
                    .clear_role(
                        f.owner,
                        f.company,
                        sub,
                        crate::application::ports::department::DepartmentRoleRemoval {
                            role: DepartmentRole::Reviewer,
                            principal: f.owner_principal,
                            successor: None,
                        },
                    )
                    .await
                    .unwrap();
            }
        }
    }
    // Each of these kinds was planned and its mark matched the apply. A unit-authority step in a
    // target the viewer manages is always theirs (they manage its descendants too), so only the
    // structural edit and the role assignment, whose authority is the parent's, are refused here;
    // the root's roles follow.
    let kinds: std::collections::BTreeSet<&str> = seen.iter().map(|(op, _)| op.as_str()).collect();
    let expected = [
        "add_room_member",
        "archive_unit",
        "assign_role",
        "create_agent",
        "create_desk",
        "create_room",
        "create_skill",
        "create_unit",
        "restore_unit",
        "set_budget",
        "set_up_own_desk",
        "update_agent",
        "update_desk",
        "update_skill",
        "update_unit",
    ];
    assert_eq!(kinds, expected.into_iter().collect(), "{seen:?}");
    for refused in ["assign_role", "set_budget", "update_unit"] {
        assert!(seen.contains(&(refused.to_owned(), false)), "{seen:?}");
    }
    // Root spend caps belong to company administration (owner or root admin), never a root lead
    // (Plan 11 04B).
    let root_slug: String = sqlx::query_scalar("SELECT slug::text FROM departments WHERE id = $1")
        .bind(root.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    let (root_lead, root_lead_principal) =
        crate::adapters::persistence::test_support::company_person(
            &f.persistence,
            f.company,
            crate::entities::company_member::CompanyAccessRole::Member,
        )
        .await;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            root,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: root_lead_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    for (idx, (actor, expected)) in [(root_lead, false), (f.admin, true), (f.owner, true)]
        .into_iter()
        .enumerate()
    {
        let budget_source = format!(
            "format_version: 1\nunit:\n  slug: {root_slug}\n  budgets: [{{period: month, cap_micros: {}}}]\n",
            (idx + 1) * 5_000
        );
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(
                actor,
                f.company,
                root,
                budget_source.as_bytes(),
                Encoding::Yaml,
            )
            .await
            .unwrap();
        assert_eq!(
            preview.operations[0]["permitted"] == true,
            expected,
            "root budget preview idx={idx}"
        );
        let applied = apply_as(
            &f,
            actor,
            root,
            &budget_source,
            preview.plan_digest.as_deref().unwrap(),
            &format!("root-budget-{idx}"),
        )
        .await
        .unwrap();
        assert_eq!(
            applied.is_ok(),
            expected,
            "root budget apply idx={idx}: {applied:?}"
        );
    }
    // A role at the root is the owner's alone: the admin, who manages the root, is marked
    // and refused alike.
    let member = address_of(&f, f.member_principal).await;
    let source = format!(
        "format_version: 1\nunit:\n  slug: {root_slug}\n  roles: {{reviewers: [{member}]}}\n"
    );
    for (actor, expected) in [(f.admin, false), (f.owner, true)] {
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(actor, f.company, root, source.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
        assert_eq!(preview.operations[0]["permitted"] == true, expected);
        let applied = apply_as(
            &f,
            actor,
            root,
            &source,
            preview.plan_digest.as_deref().unwrap(),
            &format!("root-{expected}"),
        )
        .await
        .unwrap();
        assert_eq!(applied.is_ok(), expected, "{applied:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Round trip and timing

/// An export applied in a second company, on its own database, exports to the same document.
#[tokio::test]
async fn blueprint_roundtrip_an_export_applied_in_a_second_company_exports_the_same() {
    let Some(first) = Departments::new().await else {
        return;
    };
    let (_, team_a) = team(&first).await;
    let member_a = address_of(&first, first.member_principal).await;
    planned_apply(&first, first.owner, team_a, &contents(&member_a), "first")
        .await
        .unwrap()
        .unwrap();
    let exported = String::from_utf8(
        super::blueprint_export::export(&first, first.owner, team_a, Encoding::Yaml)
            .await
            .unwrap(),
    )
    .unwrap();
    let Some(database) = own_database().await else {
        return;
    };
    let second = Departments::on(database.pool.clone()).await;
    let root_b = second.root_id().await;
    ready_model(&second, root_b).await;
    let member_b = address_of(&second, second.member_principal).await;
    let source = exported.replace(&member_a, &member_b);
    let started = std::time::Instant::now();
    let applied = planned_apply(&second, second.owner, root_b, &source, "second")
        .await
        .unwrap()
        .unwrap();
    eprintln!(
        "blueprint_roundtrip timing: {} steps applied in {:?}",
        applied.operations.len(),
        started.elapsed()
    );
    let team_b: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = 'team'")
            .bind(second.company)
            .fetch_one(second.pool())
            .await
            .unwrap();
    let again = String::from_utf8(
        super::blueprint_export::export(
            &second,
            second.owner,
            DepartmentId::new(team_b),
            Encoding::Yaml,
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(again.replace(&member_b, &member_a), exported);
}

/// The writes apply fills, each destructured without `..` beside p01's exclusion list (01A item
/// 8): a field added to one of them fails to compile here until it is carried or excluded.
#[allow(dead_code)]
fn blueprint_roundtrip_every_write_field_is_carried_or_excluded(
    unit: crate::application::ports::department::DepartmentWrite,
    agent: crate::use_cases::agent::AgentWrite,
    channel: crate::application::ports::channel::ChannelWrite,
    skill: crate::use_cases::skill::SkillWrite,
) {
    let crate::application::ports::department::DepartmentWrite {
        name: _,
        slug: _,
        description: _,
        charter: _,
        parent_id: _,
        escalation: _,
        created_by: _, // excluded: provenance is the apply's actor
        goal: _,       // carried as `kind` and `target_date`; sponsors are `roles.sponsors`
        icon: _,       // excluded: not in the document; a new unit takes the default icon
    } = unit;
    let crate::use_cases::agent::AgentWrite {
        name: _,
        slug: _,
        open_to_public: _,
        selected_user_ids: _,
        confirm_spam_disabled: _, // excluded: a person's confirmation, never a document's
        provider: _,
        model: _,
        system_prompt: _,
        native_permissions: _,
        description: _,
        tool_bindings: _, // carried as `tools`, through the owner's choices
        skill_ids: _,     // carried as `skills` by slug
        avatar_url: _,    // excluded (01A item 8): an uploaded asset
        created_by: _,    // excluded: provenance
    } = agent;
    let crate::application::ports::channel::ChannelWrite {
        name: _,
        description: _,
        slug: _,
        alias_slugs: _,
        participant_emails: _, // carried as `access` and `allowlist`
        enabled: _,
        add_3rd_party: _, // carried as `third_parties`
        created_by: _,    // excluded: provenance
        department_id: _, // the unit the desk is stated under
    } = channel;
    let crate::use_cases::skill::SkillWrite {
        access_level: _,
        slug: _,
        name: _,
        description: _,
        instructions: _,
        files: _, // excluded (01A item 8): uploaded bundle files
        required_tools: _,
        created_by: _, // excluded: provenance
    } = skill;
}

/// Plan 11 D1.8 (notice 11A-C001): a document's `requests` are applied through the unit page's
/// writer after the units it creates, replan to nothing, and a stated empty set removes them. A
/// lead at level 0 may set a level-0 rule on its unit but not a level-3 one: the preview marks it
/// and the writer refuses it at apply.
#[tokio::test]
async fn blueprint_apply_requests_through_the_rule_writer() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    f.create("Sales", Some(root)).await;
    let rules = |f: &Departments| {
        let pool = f.pool().clone();
        let company = f.company;
        async move {
            sqlx::query_as::<_, (String, i16)>(
                "SELECT asking.slug::text, rule.max_level::smallint FROM unit_request_rules AS rule \
                 JOIN departments AS asking ON asking.company_id=rule.company_id AND asking.id=rule.asking_unit_id \
                 WHERE rule.company_id=$1 AND rule.asked_unit_id=$2 ORDER BY 1",
            )
            .bind(company)
            .bind(team.as_uuid())
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    let source = "format_version: 1\nunit:\n  slug: team\n  requests: [{from: sales, max_level: 3}, \
                  {from: ops, max_level: 2}]\n  units: [{slug: ops, name: Ops}]\n";
    let applied = planned_apply(&f, f.owner, team, source, "requests").await;
    assert!(matches!(applied, Ok(Ok(_))), "{applied:?}");
    assert_eq!(
        rules(&f).await,
        [("ops".to_owned(), 2), ("sales".to_owned(), 3)]
    );
    assert_eq!(operations(&f, team, source).await, 0, "replans to nothing");
    let audited = count(
        &f,
        "SELECT count(*) FROM department_administration_events WHERE company_id=$1 \
           AND transition_kind='request_rule_set'",
    )
    .await;
    assert_eq!(
        audited, 2,
        "each rule write is the writer's, with its audit row"
    );
    // A missing `from` is a plan refusal.
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team,
            b"format_version: 1\nunit: {slug: team, requests: [{from: nowhere, max_level: 1}]}\n",
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.refusals.len(), 1, "{:?}", preview.refusals);
    // The level bound: the lead (level 0) is marked and refused for a level-3 rule.
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            team,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let raise = "format_version: 1\nunit:\n  slug: team\n  requests: [{from: sales, max_level: 4}, \
                 {from: ops, max_level: 2}]\n";
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.member, f.company, team, raise.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(preview.operations.len(), 1);
    assert_eq!(preview.operations[0]["permitted"], false);
    let refused = planned_apply(&f, f.member, team, raise, "lead-raise")
        .await
        .unwrap();
    assert!(
        matches!(&refused, Err(ApplyRefusal::Operation { op, .. }) if op == "set_request_rule"),
        "{refused:?}"
    );
    // A removal needs management only: the lead's empty set removes both.
    let cleared = planned_apply(
        &f,
        f.member,
        team,
        "format_version: 1\nunit: {slug: team, requests: []}\n",
        "lead-clear",
    )
    .await;
    assert!(matches!(cleared, Ok(Ok(_))), "{cleared:?}");
    assert_eq!(rules(&f).await, Vec::<(String, i16)>::new());
}
