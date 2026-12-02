//! `blueprint_binding_roles_` at admission (plan 10 p04, owed from B1 as `10B-P04-B1-R1-F5`):
//! the shipped `role-lead-response` template, bound by a blueprint on the desk of a unit the same
//! document creates, resolves that unit's lead when a message arrives, through the production
//! workers and a scripted model.
use super::*;
use crate::application::blueprint::{BlueprintUseCases, Encoding};

fn blueprints(d: &Deployment) -> BlueprintUseCases {
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    BlueprintUseCases::new(
        Arc::new(d.p().clone()),
        Arc::new(d.p().clone()),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                d.p().clone(),
                templates.clone(),
            ),
        ),
        crate::use_cases::agent::SpamScanning::Available,
        templates.blueprint(),
    )
}

#[tokio::test]
async fn blueprint_binding_roles_a_role_template_on_a_new_units_desk_runs_its_lead_at_admission() {
    let mut d = Deployment::new(vec![LlmTurn::text(r#"{"body":"On it."}"#)]).await;
    let lead = agent(&d, "bp-lead").await;
    let company = d.fixture.target.company.as_uuid();
    let actor = d.fixture.target.actor.user_id();
    let root: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(company)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let source = format!(
        r#"
format_version: 1
unit:
  slug: bp-team
  name: Blueprint team
  members: [bp-lead]
  roles: {{lead: bp-lead}}
  desks:
    - slug: bp-intake
      name: Blueprint intake
      access: members
      allowlist: ["{CUSTOMER}"]
      bindings:
        - template: {{name: role-lead-response, trigger: any}}
"#
    );
    let blueprints = blueprints(&d);
    let target = crate::entities::department::DepartmentId::new(root);
    let preview = blueprints
        .preview(actor, company, target, source.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{source}");
    blueprints
        .apply(
            actor,
            company,
            target,
            source.as_bytes(),
            Encoding::Yaml,
            preview.plan_digest.unwrap(),
            "role-template".into(),
        )
        .await
        .unwrap()
        .unwrap();

    d.email(RawInboundPayload {
        headers: Some("Message-ID: <blueprint-role@test>\n".into()),
        to: d.address("bp-intake"),
        from: CUSTOMER.into(),
        subject: Some("help".into()),
        text: Some("please help".into()),
        ..Default::default()
    })
    .await;
    Box::pin(d.run_until("the role template's run settled", async || {
        d.count("SELECT count(*) FROM workflow_runs WHERE company_id = $1 AND state = 'succeeded'")
            .await
            == 1
    }))
    .await;
    // The run's lead is the unit's, frozen at admission; the model call ran as that agent.
    let held: Uuid = sqlx::query_scalar(
        "SELECT holder.principal_id FROM workflow_run_role_bindings AS holder \
         WHERE holder.company_id = $1 AND holder.role = 'lead'",
    )
    .bind(company)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(held, lead.principal.as_uuid());
    let requests = d.llm.observed();
    assert_eq!(requests.len(), 1);
    assert!(system_text(&requests[0]).contains("ROLE_INSTRUCTIONS_bp-lead"));
    assert_eq!(d.llm.finish().await.unwrap(), 1);
}
