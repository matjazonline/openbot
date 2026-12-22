//! `blueprint_binding_`, `blueprint_binding_roles_` (plan 10 p04 B1 focused checks; gate
//! `10B-P04-D1` r2): desk bindings planned, applied through the real owners, re-planned and
//! exported on the test database.
use super::blueprint_apply::{count, operations, planned_apply, team};
use super::*;
use crate::adapters::workflow_source::WorkflowSourceDecoder;
use crate::application::blueprint::Encoding;
use crate::application::blueprint::operation::RefusalCode;
use crate::application::workflow::lifecycle::{
    DefinitionService, DefinitionTarget, DraftContent, PublishDraft, SaveDraft,
};
use crate::application::workflow::{IdempotencyKey, LifecycleAuthorizer};
use crate::domain::workflow::{DraftRevision, VersionId, WorkflowId};

/// A procedure with no agent: the message's acknowledgement, as a desk binds it.
fn procedure_source(workflow: Uuid, body: &str) -> String {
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
  required: [message, source_message]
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

/// Save and publish a procedure as the owner through the product's definition service, at the
/// next draft revision after `revision` (`None` for a new one).
async fn publish_procedure(
    f: &Departments,
    workflow: WorkflowId,
    revision: Option<u64>,
    body: &str,
) -> VersionId {
    let p = &f.persistence;
    let service = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        crate::adapters::persistence::workflow::step_builtins::StepBuiltinPublicationDirectory {
            persistence: p.clone(),
        },
    );
    let target = DefinitionTarget {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: WorkflowActor::authenticated(f.owner).unwrap(),
        workflow,
    };
    service
        .save(SaveDraft {
            target,
            expected: revision.map(|revision| DraftRevision::new(revision).unwrap()),
            content: DraftContent {
                title: "Acknowledge".into(),
                description: String::new(),
                source: procedure_source(workflow.as_uuid(), body),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    service
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(revision.map_or(1, |revision| revision + 1)).unwrap(),
            version,
            key: IdempotencyKey::parse(format!("procedure:{}", version.as_uuid())).unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    version
}

fn document(procedure: Uuid, responder: &str, template: &str, procedure_active: bool) -> String {
    format!(
        r#"
format_version: 1
unit:
  slug: team
  roles: {{lead: scout}}
  members: [scout]
  agents:
    - slug: scout
      name: Scout
      model: {{provider: openai, model: gpt-4o}}
  desks:
    - slug: team-help
      name: Team help
      bindings:
        - responder: {{agent: scout, reply: {responder}}}
        - template: {{name: role-lead-response, trigger: {template}}}
        - procedure: {{id: {procedure}}}
          active: {procedure_active}
"#
    )
}

/// The bindings on the `team-help` desk, by form: (template origin, active, trigger, params).
async fn desk_bindings(
    f: &Departments,
) -> Vec<(Option<String>, bool, Option<String>, serde_json::Value)> {
    sqlx::query_as(
        "SELECT definition.template_origin ->> 'template', binding.active, \
                configuration.message_trigger, configuration.params \
         FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         JOIN workflow_binding_revisions AS configuration \
           ON configuration.company_id = binding.company_id \
          AND configuration.binding_id = binding.id \
          AND configuration.revision = binding.configuration_revision \
         JOIN workflow_versions AS version \
           ON version.company_id = configuration.company_id AND version.id = configuration.version_id \
         JOIN workflow_definitions AS definition \
           ON definition.company_id = version.company_id AND definition.id = version.workflow_id \
         WHERE binding.company_id = $1 AND address.slug = 'team-help' \
         ORDER BY definition.template_origin ->> 'template' NULLS LAST",
    )
    .bind(f.company)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// One configuration column of the `team-help` desk's bindings, in `desk_bindings`' order.
fn desk_column(column: &str) -> String {
    format!(
        "SELECT {column} FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         JOIN workflow_binding_revisions AS configuration \
           ON configuration.company_id = binding.company_id \
          AND configuration.binding_id = binding.id \
          AND configuration.revision = binding.configuration_revision \
         JOIN workflow_versions AS version \
           ON version.company_id = configuration.company_id AND version.id = configuration.version_id \
         JOIN workflow_definitions AS definition \
           ON definition.company_id = version.company_id AND definition.id = version.workflow_id \
         WHERE binding.company_id = $1 AND address.slug = 'team-help' \
         ORDER BY definition.template_origin ->> 'template' NULLS LAST"
    )
}

async fn exported(f: &Departments, unit: DepartmentId) -> String {
    String::from_utf8(
        super::blueprint_export::export(f, f.owner, unit, Encoding::Yaml)
            .await
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn blueprint_binding_each_form_applies_updates_and_replans_to_nothing() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let workflow = WorkflowId::new(Uuid::new_v4());
    let published = publish_procedure(&f, workflow, None, "Received.").await;
    let source = document(workflow.as_uuid(), "autonomous", "mentioned", false);
    let applied = planned_apply(&f, f.owner, team, &source, "bindings")
        .await
        .unwrap()
        .unwrap();
    let created = applied
        .operations
        .iter()
        .filter(|op| op.op == "create_binding")
        .count();
    assert_eq!(created, 3, "{:?}", applied.operations);
    assert_eq!(
        operations(&f, team, &source).await,
        0,
        "applied state re-plans to nothing"
    );

    let bindings = desk_bindings(&f).await;
    assert_eq!(bindings.len(), 3, "{bindings:?}");
    // Responder (`autonomous-response` origin), template copy, procedure.
    let origins: Vec<Option<&str>> = bindings.iter().map(|row| row.0.as_deref()).collect();
    assert_eq!(
        origins,
        vec![
            Some("autonomous-response"),
            Some("role-lead-response"),
            None
        ]
    );
    assert!(
        bindings[0].1 && bindings[1].1,
        "responder and template active"
    );
    assert!(!bindings[2].1, "the procedure stated paused");
    assert_eq!(bindings[1].2.as_deref(), Some("mentioned"));
    // The template copy is the desk unit's, recorded as a copy of its template.
    let managed = count(
        &f,
        "SELECT count(*) FROM workflow_definitions AS definition \
         JOIN departments AS unit ON unit.company_id = definition.company_id \
          AND unit.id = definition.managing_department_id \
         WHERE definition.company_id = $1 AND unit.slug = 'team' \
           AND definition.template_origin ->> 'template' = 'role-lead-response'",
    )
    .await;
    assert_eq!(managed, 1);
    // Unstated, each runs as the applying person; the procedure is bound at its published version.
    let run_as: Vec<Uuid> = sqlx::query_scalar(&desk_column("configuration.run_as_user_id"))
        .bind(f.company)
        .fetch_all(f.pool())
        .await
        .unwrap();
    assert_eq!(run_as, vec![f.owner; 3]);
    let versions: Vec<Uuid> = sqlx::query_scalar(&desk_column("configuration.version_id"))
        .bind(f.company)
        .fetch_all(f.pool())
        .await
        .unwrap();
    assert_eq!(versions[2], published.as_uuid());
    let records = count(
        &f,
        "SELECT count(*) FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key LIKE 'blueprint:%' \
           AND result ->> 'reply_mode' = 'autonomous'",
    )
    .await;
    assert_eq!(records, 1, "the responder's provisioning record");

    // Export writes the three back, and the export re-plans to nothing.
    let document_out = exported(&f, team).await;
    for expected in [
        "reply: autonomous",
        "name: role-lead-response",
        "trigger: mentioned",
        &format!("id: {}", workflow.as_uuid()),
        "active: false",
    ] {
        assert!(
            document_out.contains(expected),
            "{expected} in\n{document_out}"
        );
    }
    assert_eq!(
        operations(&f, team, &document_out).await,
        0,
        "{document_out}"
    );

    // A reviewed responder republishes and takes the reviewer; the template's trigger changes;
    // the procedure resumes.
    let changed = document(workflow.as_uuid(), "reviewed", "any", true);
    let applied = planned_apply(&f, f.owner, team, &changed, "bindings-changed")
        .await
        .unwrap()
        .unwrap();
    let kinds: Vec<&str> = applied.operations.iter().map(|op| op.op.as_str()).collect();
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| **kind == "update_binding")
            .count(),
        2,
        "{kinds:?}"
    );
    assert!(kinds.contains(&"set_binding_active"), "{kinds:?}");
    assert_eq!(operations(&f, team, &changed).await, 0);
    let bindings = desk_bindings(&f).await;
    assert_eq!(
        bindings.len(),
        3,
        "updates make no new binding: {bindings:?}"
    );
    assert!(bindings.iter().all(|row| row.1), "all active: {bindings:?}");
    assert_eq!(bindings[1].2.as_deref(), Some("any"));
    assert_eq!(
        bindings[0].3["reviewer"],
        json!(f.owner_principal.as_uuid().to_string()),
        "a reviewed responder's reviewer is the applying person"
    );
    let reviewed = count(
        &f,
        "SELECT count(*) FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key LIKE 'blueprint:%' \
           AND result ->> 'reply_mode' = 'reviewed'",
    )
    .await;
    assert_eq!(reviewed, 1, "the record follows the reply mode");
    assert!(exported(&f, team).await.contains("reply: reviewed"));

    // A later publication of the procedure leaves its binding behind: export omits it.
    publish_procedure(&f, workflow, Some(1), "Got it.").await;
    let document_out = exported(&f, team).await;
    assert!(
        document_out.contains("superseded_version"),
        "{document_out}"
    );
    assert!(
        !document_out.contains(&format!("id: {}", workflow.as_uuid())),
        "{document_out}"
    );
}

#[tokio::test]
async fn blueprint_binding_roles_a_template_needing_an_unheld_role_is_refused_at_plan() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = r#"
format_version: 1
unit:
  slug: team
  desks:
    - slug: team-help
      name: Team help
      bindings:
        - template: {name: role-lead-response}
"#;
    let preview =
        super::blueprint_apply::blueprints(&f, crate::use_cases::agent::SpamScanning::Available)
            .preview(f.owner, f.company, team, source.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
    assert!(
        preview
            .refusals
            .iter()
            .any(|refusal| refusal.code == RefusalCode::RoleUnfilled),
        "{:?}",
        preview.refusals
    );
}

/// The preview's mark is the apply's outcome for binding steps (gate r2.3): a binding is its
/// desk unit's (D1.3), as the product's binding owner authorizes the association only, so a
/// unit lead binds a company procedure; another person's run-as is the owner's alone (C5).
#[tokio::test]
async fn blueprint_binding_authorization_permitted_matches_apply() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let sub = f.create("Sub", Some(team)).await.id;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            sub,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let model = "{provider: openai, model: gpt-4o}";
    let setup = format!(
        "format_version: 1\nunit:\n  slug: sub\n  agents: [{{slug: shared-agent, name: Shared, model: {model}}}]\n"
    );
    planned_apply(&f, f.owner, sub, &setup, "setup")
        .await
        .unwrap()
        .unwrap();
    let workflow = WorkflowId::new(Uuid::new_v4());
    publish_procedure(&f, workflow, None, "Received.").await;
    let owner = super::blueprint_export::address_of(&f, f.owner_principal).await;
    // Plan 11 04D: a root admin (not owner) who cannot see a grandchild unit's members-only desk
    // is refused `binding.run_as_cannot_see_desk` when defaulting `run_as` to themselves.
    let blind_admin = format!(
        "format_version: 1\nunit:\n  slug: sub\n  agents: [{{slug: a-blind, name: A, model: {model}}}]\n  desks: [{{slug: r-blind, name: R, bindings: [{{responder: {{agent: a-blind, reply: autonomous}}}}]}}]\n"
    );
    let blind_preview =
        super::blueprint_apply::blueprints(&f, crate::use_cases::agent::SpamScanning::Available)
            .preview(
                f.admin,
                f.company,
                sub,
                blind_admin.as_bytes(),
                Encoding::Yaml,
            )
            .await
            .unwrap();
    let blind_applied = super::blueprint_apply::apply_as(
        &f,
        f.admin,
        sub,
        &blind_admin,
        blind_preview.plan_digest.as_deref().unwrap(),
        "binding-blind-admin",
    )
    .await
    .unwrap();
    assert!(
        matches!(
            &blind_applied,
            Err(crate::application::ports::blueprint::ApplyRefusal::Operation {
                error: AppError::BadRequest(msg),
                ..
            }) if msg.contains("binding.run_as_cannot_see_desk")
        ),
        "blind admin must be refused under 04D: {blind_applied:?}"
    );
    // Once admin belongs to `sub`, admin sees its desks while `run_as: owner` stays owner-only.
    let admin_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.company)
    .bind(f.admin)
    .fetch_one(f.pool())
    .await
    .unwrap();
    f.use_cases
        .add_member(
            f.owner,
            f.company,
            sub,
            crate::entities::transport::PrincipalId::new(admin_principal),
        )
        .await
        .unwrap();
    let viewers = [
        ("owner", f.owner, [true, true, true]),
        ("admin", f.admin, [true, true, false]),
        ("target-lead", f.member, [true, true, false]),
    ];
    let mut seen = std::collections::BTreeSet::new();
    for (name, actor, expected) in viewers {
        let unit = |body: String| format!("format_version: 1\nunit:\n  slug: sub\n{body}");
        let documents = [
            unit(format!(
                "  agents: [{{slug: a-{name}, name: A, model: {model}}}]\n  desks: [{{slug: r-{name}, name: R, bindings: [{{responder: {{agent: a-{name}, reply: autonomous}}}}]}}]\n"
            )),
            unit(format!(
                "  desks: [{{slug: p-{name}, name: P, bindings: [{{procedure: {{id: {}}}}}]}}]\n",
                workflow.as_uuid()
            )),
            unit(format!(
                "  desks: [{{slug: q-{name}, name: Q, bindings: [{{responder: {{agent: shared-agent, reply: autonomous}}, run_as: {owner}}}]}}]\n"
            )),
        ];
        for ((index, source), expected) in documents.iter().enumerate().zip(expected) {
            let preview = super::blueprint_apply::blueprints(
                &f,
                crate::use_cases::agent::SpamScanning::Available,
            )
            .preview(actor, f.company, sub, source.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
            assert_eq!(preview.refusals, Vec::new(), "{name} {source}");
            let binding = preview
                .operations
                .iter()
                .find(|operation| operation["op"] == "create_binding")
                .unwrap_or_else(|| panic!("{name} {source}: {:?}", preview.operations));
            let permitted = binding["permitted"] == true;
            assert_eq!(permitted, expected, "{name} {source}: {binding}");
            seen.insert(permitted);
            let applied = super::blueprint_apply::apply_as(
                &f,
                actor,
                sub,
                source,
                preview.plan_digest.as_deref().unwrap(),
                &format!("binding-{name}-{index}"),
            )
            .await
            .unwrap();
            let everything = preview
                .operations
                .iter()
                .all(|operation| operation["permitted"] == true);
            assert_eq!(everything, applied.is_ok(), "{name} {source}: {applied:?}");
        }
    }
    assert_eq!(seen.len(), 2, "both marks were exercised");
}

/// A unit's own desk is configured in place (D1.4), and the binding that follows its lead is
/// automatic (D1.2): never exported, never touched.
#[tokio::test]
async fn blueprint_binding_the_own_desk_is_configured_in_place_and_its_lead_binding_untouched() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let lead_binding = "SELECT count(*) FROM workflow_provisioning_commands AS record \
         JOIN workflow_bindings AS binding ON binding.company_id = record.company_id \
          AND binding.id::text = record.result ->> 'binding_id' \
         WHERE record.company_id = $1 AND record.command_key LIKE 'department:%' \
           AND binding.active";
    let source = r#"
format_version: 1
unit:
  slug: team
  roles: {lead: scout}
  members: [scout]
  agents:
    - slug: scout
      name: Scout
      model: {provider: openai, model: gpt-4o}
  desk:
    bindings:
      - responder: {agent: scout, reply: autonomous}
"#;
    planned_apply(&f, f.owner, team, source, "own-desk")
        .await
        .unwrap()
        .unwrap();
    let leads = count(&f, lead_binding).await;
    assert!(leads >= 1, "the lead-following binding is in place");
    let own_desk_bindings = count(
        &f,
        "SELECT count(*) FROM workflow_bindings AS binding \
         JOIN workflow_provisioning_commands AS record \
           ON record.company_id = binding.company_id \
          AND (record.result -> 'channel' ->> 'id')::uuid = binding.channel_id \
          AND record.command_key LIKE 'department:%' \
         WHERE binding.company_id = $1 AND binding.thread_id IS NULL",
    )
    .await;
    assert_eq!(
        own_desk_bindings,
        leads + 1,
        "the responder joins the unit's own desk"
    );
    assert_eq!(operations(&f, team, source).await, 0);
    let document_out = exported(&f, team).await;
    assert_eq!(
        document_out.matches("responder:").count(),
        1,
        "only the responder is written, not the lead's binding:\n{document_out}"
    );
    assert_eq!(
        operations(&f, team, &document_out).await,
        0,
        "{document_out}"
    );
    assert_eq!(
        count(&f, lead_binding).await,
        leads,
        "the lead binding is untouched"
    );
}

fn responder_document(steps: &str, reply: &str) -> String {
    format!(
        r#"
format_version: 1
unit:
  slug: team
  members: [scout]
  agents:
    - slug: scout
      name: Scout
      model: {{provider: openai, model: gpt-4o}}
  desks:
    - slug: team-help
      name: Team help
      bindings:
        - responder: {{agent: scout, reply: {reply}{steps}}}
"#
    )
}

/// R1-F1: a responder composed with custom steps reads back as itself (its record names the
/// steps), so its document re-plans to nothing and exports with the steps; R1-F4 and the
/// republish refusal: a responder whose definition was edited in the product is not recomposed.
#[tokio::test]
async fn blueprint_binding_a_responder_with_steps_reads_back_and_an_edited_one_is_not_recomposed() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let steps = ", steps: [{id: triage, slot: before_draft, type: ai.classify, with: {\
        agent: {literal: scout}, \
        context: {object: {untrusted_message: {ref: /input/message}}}, \
        output_schema: {literal: {type: string, enum: [billing, other]}}}}]";
    let source = responder_document(steps, "autonomous");
    let preview =
        super::blueprint_apply::blueprints(&f, crate::use_cases::agent::SpamScanning::Available)
            .preview(f.owner, f.company, team, source.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{source}");
    let applied = planned_apply(&f, f.owner, team, &source, "steps")
        .await
        .unwrap();
    assert!(applied.is_ok(), "{applied:?}");
    assert_eq!(
        operations(&f, team, &source).await,
        0,
        "the same document re-plans to nothing"
    );
    let document_out = exported(&f, team).await;
    assert!(document_out.contains("triage"), "{document_out}");
    assert_eq!(
        operations(&f, team, &document_out).await,
        0,
        "{document_out}"
    );

    // An edit in the product leaves the bound version as it was, so it still verifies; the
    // recomposition is then refused rather than overwriting the edit.
    let workflow: Uuid = sqlx::query_scalar(&desk_column("definition.id"))
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let revision: i64 = sqlx::query_scalar(
        "SELECT revision FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(workflow)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let p = &f.persistence;
    DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        crate::adapters::persistence::workflow::step_builtins::StepBuiltinPublicationDirectory {
            persistence: p.clone(),
        },
    )
    .save(SaveDraft {
        target: DefinitionTarget {
            company: crate::domain::workflow::CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            workflow: WorkflowId::new(workflow),
        },
        expected: Some(DraftRevision::new(u64::try_from(revision).unwrap()).unwrap()),
        content: DraftContent {
            title: "Edited".into(),
            description: String::new(),
            source: procedure_source(workflow, "Edited."),
        },
    })
    .await
    .unwrap();
    let changed = responder_document(steps, "reviewed");
    let refused = planned_apply(&f, f.owner, team, &changed, "steps-reviewed")
        .await
        .unwrap();
    let refusal = format!("{:?}", refused.unwrap_err());
    assert!(
        refusal.contains("update_binding") && refusal.contains("edits its desk does not run"),
        "{refusal}"
    );
    let reviewed = count(
        &f,
        "SELECT count(*) FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key LIKE 'blueprint:%' \
           AND result ->> 'reply_mode' = 'reviewed'",
    )
    .await;
    assert_eq!(reviewed, 0, "the refused apply left the record as it was");
}

/// A template copy is refused when the catalogue no longer ships the planned revision.
#[tokio::test]
async fn blueprint_binding_a_template_copy_at_another_revision_is_a_conflict() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let mut tx = f.pool().begin().await.unwrap();
    let copied = crate::adapters::persistence::workflow::provisioning::publish_template_copy_on(
        &mut tx,
        &templates,
        crate::adapters::persistence::workflow::provisioning::TemplateCopy {
            company: crate::domain::workflow::CompanyId::new(f.company),
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            template: "role-lead-response",
            revision: 99,
            managing: team,
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(
            copied,
            Err(crate::application::workflow::provisioning::ProvisioningRefusal::Conflict(_))
        ),
        "{copied:?}"
    );
    tx.rollback().await.unwrap();
}

/// R1-F2: the copy is authorized by the desk's unit, not the actor's creating department — a
/// lead placed in two non-root units may still copy a template for their own unit's desk.
#[tokio::test]
async fn blueprint_binding_a_template_copy_is_the_desk_units_to_make() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let sub = f.create("Sub", Some(team)).await.id;
    let other = f.create("Other", Some(team)).await.id;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            sub,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    f.use_cases
        .add_member(f.owner, f.company, other, f.member_principal)
        .await
        .unwrap();
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let mut tx = f.pool().begin().await.unwrap();
    let copy = |managing| crate::adapters::persistence::workflow::provisioning::TemplateCopy {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: WorkflowActor::authenticated(f.member).unwrap(),
        template: "role-lead-response",
        revision: 1,
        managing,
    };
    let copied = crate::adapters::persistence::workflow::provisioning::publish_template_copy_on(
        &mut tx,
        &templates,
        copy(sub),
    )
    .await
    .unwrap();
    assert!(copied.is_ok(), "{copied:?}");
    tx.rollback().await.unwrap();
    let mut tx = f.pool().begin().await.unwrap();
    let outside = crate::adapters::persistence::workflow::provisioning::publish_template_copy_on(
        &mut tx,
        &templates,
        copy(other),
    )
    .await;
    assert!(
        outside.is_err(),
        "a unit the lead does not manage: {outside:?}"
    );
    tx.rollback().await.unwrap();
}

/// R2-F1: steps at the parse bound, in the densest shape (`jsonb` text adds a byte per `:` and
/// `,`), still fit the provisioning record's 4096-byte check as the database renders it; one more
/// element is refused at parse.
#[tokio::test]
async fn blueprint_binding_responder_steps_at_the_bound_fit_the_record() {
    use crate::application::blueprint::parse::{
        Encoding as Format, MAX_RESPONDER_STEPS_BYTES, parse,
    };
    let Some(f) = Departments::new().await else {
        return;
    };
    let steps = |count: usize| {
        serde_json::json!([{"id": "x", "slot": "before_draft", "type": "decision.rule",
            "with": vec![0; count]}])
    };
    let mut count = 0;
    while serde_json::to_vec(&steps(count + 1)).unwrap().len() <= MAX_RESPONDER_STEPS_BYTES {
        count += 1;
    }
    let document = |steps: serde_json::Value| {
        serde_json::json!({"format_version": 1, "unit": {"slug": "team", "desks": [
            {"slug": "help", "bindings": [{"responder": {"agent": "scout", "reply": "reviewed",
                "steps": steps}}]}]}})
    };
    let encode = |value: serde_json::Value| serde_json::to_vec(&value).unwrap();
    assert!(parse(&encode(document(steps(count))), Format::Json).is_ok());
    assert!(parse(&encode(document(steps(count + 1))), Format::Json).is_err());
    // The record `provision_responder_on` writes, with the longest slug an address takes.
    let id = Uuid::new_v4().to_string();
    let record = serde_json::json!({
        "agent": {"id": id, "slug": "a".repeat(63)},
        "channel": {"id": id},
        "workflow_id": id, "version_id": id, "binding_id": id,
        "reply_mode": "autonomous",
        "steps": steps(count),
    });
    let rendered: i32 = sqlx::query_scalar("SELECT octet_length(($1::jsonb)::text)")
        .bind(&record)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert!(rendered <= 4096, "{rendered} bytes");

    // R3-F1: `jsonb` renders an exponent's number in full, so steps well inside the compact bound
    // can render past the record's: the write measures the database's rendering and refuses.
    let numbers = serde_json::json!([{"id": "x", "slot": "before_draft", "type": "decision.rule",
        "with": vec![1e300_f64; 13]}]);
    assert!(serde_json::to_vec(&numbers).unwrap().len() < MAX_RESPONDER_STEPS_BYTES);
    assert!(parse(&encode(document(numbers.clone())), Format::Json).is_ok());
    let mut record = record;
    record["steps"] = numbers;
    let rendered: i32 = sqlx::query_scalar("SELECT octet_length(($1::jsonb)::text)")
        .bind(&record)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert!(rendered > 4096, "{rendered} bytes");
    assert!(
        crate::adapters::persistence::workflow::provisioning::oversized(rendered).is_some(),
        "refused before the write rather than failing the check"
    );
    assert!(crate::adapters::persistence::workflow::provisioning::oversized(4096).is_none());
}

/// company-workflow-templates D9 (batch 1, AC1.20): a copy of a company template has no
/// `template_origin`, so a desk binding on it exports as a procedure, while the shipped
/// template copy beside it still exports by template name.
#[tokio::test]
async fn blueprint_binding_company_template_copy_exports_as_a_procedure() {
    use crate::application::workflow::templates::{
        CompanyTemplateService, CopyCompanyTemplate, CreateCompanyTemplate,
    };
    use crate::domain::workflow::{CompanyId, CompanyTemplateId, TemplateRevision};
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source_workflow = WorkflowId::new(Uuid::new_v4());
    let version = publish_procedure(&f, source_workflow, None, "Received.").await;
    let p = &f.persistence;
    let company = CompanyId::new(f.company);
    let owner = WorkflowActor::authenticated(f.owner).unwrap();
    let templates = CompanyTemplateService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
    );
    let template = CompanyTemplateId::new(Uuid::new_v4());
    templates
        .create(CreateCompanyTemplate {
            company,
            actor: owner,
            template,
            version,
            title: None,
            description: None,
        })
        .await
        .unwrap();
    let copy = WorkflowId::new(Uuid::new_v4());
    templates
        .copy(CopyCompanyTemplate {
            company,
            actor: owner,
            template,
            revision: TemplateRevision::new(1).unwrap(),
            workflow: copy,
        })
        .await
        .unwrap();
    let definitions = DefinitionService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        p.clone(),
        WorkflowSourceDecoder,
        crate::adapters::persistence::workflow::step_builtins::StepBuiltinPublicationDirectory {
            persistence: p.clone(),
        },
    );
    definitions
        .publish(PublishDraft {
            target: DefinitionTarget {
                company,
                actor: owner,
                workflow: copy,
            },
            expected: DraftRevision::new(1).unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            key: IdempotencyKey::parse("company-template-copy").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let source = document(copy.as_uuid(), "autonomous", "mentioned", true);
    planned_apply(&f, f.owner, team, &source, "company-template-copy")
        .await
        .unwrap()
        .unwrap();
    let origins: Vec<Option<String>> = desk_bindings(&f)
        .await
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(
        origins,
        vec![
            Some("autonomous-response".into()),
            Some("role-lead-response".into()),
            None
        ]
    );
    let document_out = exported(&f, team).await;
    for expected in [
        format!("id: {}", copy.as_uuid()),
        "name: role-lead-response".into(),
    ] {
        assert!(
            document_out.contains(&expected),
            "{expected} in\n{document_out}"
        );
    }
    assert_eq!(
        operations(&f, team, &document_out).await,
        0,
        "{document_out}"
    );
}
