//! `blueprint_journey_` (plan 10 p07, 07A): complete journeys through the production composition,
//! the real workers and a scripted model. Mounted under `provisioning_runtime_tests` for its
//! deployment helpers.
use super::*;
use crate::application::blueprint::{BlueprintUseCases, Encoding};
use crate::application::workflow::decisions::{
    DecisionCommandKey, DecisionId, SubmitDecision, WorkflowDecisions,
};
use crate::entities::department::DepartmentId;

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
        crate::application::use_cases::agent::SpamScanning::Available,
        templates.blueprint(),
    )
}

/// The address of a principal of the deployment's company.
async fn address_of(d: &Deployment, principal: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(principal)
    .fetch_one(d.p().pool())
    .await
    .unwrap_or_else(|error| panic!("principal {principal} has no address: {error}"))
}

async fn unit_id(d: &Deployment, slug: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(slug)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

/// A person previews and applies `document` to `target` as `actor`; the application.
async fn person_applies(d: &Deployment, actor: Uuid, target: Uuid, document: &Value, key: &str) {
    let source = serde_json::to_vec(document).unwrap();
    let blueprints = blueprints(d);
    let company = d.fixture.target.company.as_uuid();
    let target = DepartmentId::new(target);
    let preview = blueprints
        .preview(actor, company, target, &source, Encoding::Json)
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{document}");
    blueprints
        .apply(
            actor,
            company,
            target,
            &source,
            Encoding::Json,
            preview.plan_digest.unwrap(),
            key.into(),
        )
        .await
        .unwrap()
        .unwrap();
}

/// The open decision of the binding's runs and its reviewers.
async fn open_decision(d: &Deployment, binding: Uuid) -> (Uuid, Vec<Uuid>) {
    sqlx::query_as(
        "SELECT decision.id, ARRAY(SELECT reviewer.principal_id FROM workflow_decision_reviewers \
           AS reviewer WHERE reviewer.company_id = decision.company_id \
           AND reviewer.decision_id = decision.id ORDER BY reviewer.principal_id) \
         FROM workflow_decisions AS decision JOIN workflow_runs AS run \
           ON run.company_id = decision.company_id AND run.id = decision.run_id \
         WHERE run.binding_id = $1 AND decision.submitted_at IS NULL",
    )
    .bind(binding)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Approve `decision` as `actor`, with the step's `data` (`{}` for an action approval, `null` for
/// a step whose data schema is null).
async fn approve(d: &Deployment, actor: WorkflowActor, decision: Uuid, key: &str, data: Value) {
    let company = d.fixture.target.company;
    let view = d
        .p()
        .read_decision(company, actor, DecisionId(decision))
        .await
        .unwrap();
    d.p()
        .submit_decision(SubmitDecision {
            company,
            actor,
            decision: view.decision,
            command_key: DecisionCommandKey::parse(key).unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest,
            choice: "approve".into(),
            feedback: String::new(),
            data,
            teach: None,
        })
        .await
        .unwrap();
}

/// The Agent Builder copied from the library by `copier` into `unit`; its agent id, and the
/// binding its direct address answers through.
async fn library_builder(d: &Deployment, copier: Uuid, unit: Uuid) -> (Uuid, Uuid) {
    use crate::application::use_cases::builtin_agent_library::{
        BuiltinAgentLibraryPersistence, agent_builder_definition,
    };
    let p = d.p();
    BuiltinAgentLibraryPersistence::ensure_library_agent(p, agent_builder_definition())
        .await
        .unwrap();
    let library: Uuid = sqlx::query_scalar(
        "SELECT id FROM agents WHERE company_id IS NULL AND slug = 'agent-builder'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    let mut copied = agent_builder_definition().write;
    copied.tool_bindings = None;
    copied.provider = Some(SCRIPTED_PROVIDER.into());
    copied.model = Some(SCRIPTED_MODEL.into());
    let agent = Box::pin(
        crate::adapters::persistence::test_support::company_agents(p).copy_from_library(
            WorkflowActor::authenticated(copier).unwrap(),
            d.fixture.target.company,
            library,
            copied,
            Some(crate::application::use_cases::agent::AgentPlacement {
                department: DepartmentId::new(unit),
                role: None,
            }),
        ),
    )
    .await
    .unwrap()
    .agent;
    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding.id FROM workflow_bindings AS binding \
         JOIN principals AS principal ON principal.company_id = binding.company_id \
           AND principal.id = binding.principal_id WHERE principal.agent_id = $1",
    )
    .bind(agent.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    (agent.id, binding)
}

/// 07A.1 Build for a goal. A person asks the Builder in the goals office for a goal team; the
/// Builder plans and calls apply, and the run parks with nothing written. The office's head
/// approves: the goal unit, its lead agent, its deciding sponsor, its desk with the
/// `goal-plan-approve-dispatch` binding and its budget exist from one commit, one application row
/// naming the head as actor and the Builder as proposer. A message to the goal's desk then runs
/// the plan, the sponsor's approval and the dispatch; its runs and model calls carry the goal and
/// count against its spend.
#[tokio::test]
async fn blueprint_journey_build_for_a_goal() {
    let d = Deployment::new(vec![]).await;
    let company = d.fixture.target.company.as_uuid();
    let (head, email) = person(&d, "admin").await;
    let head_principal = d.fixture.principal(head).await;
    let head_address = address_of(&d, head_principal).await;
    let (root, root_slug): (Uuid, String) =
        sqlx::query_as("SELECT id, slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(company)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    // The goals office, led by its head, applied by a person.
    person_applies(
        &d,
        head,
        root,
        &json!({"format_version": 1, "unit": {"slug": root_slug, "units": [{
            "slug": "goals-office", "name": "Goals office", "kind": "standing",
            "members": [head_address], "roles": {"lead": head_address}}]}}),
        "goals-office",
    )
    .await;
    let office = unit_id(&d, "goals-office").await;
    let (_, builder_binding) = library_builder(&d, head, office).await;

    let proposed = json!({"format_version": 1, "unit": {"slug": "goals-office", "units": [{
        "slug": "launch", "name": "Launch", "kind": "goal", "target_date": "2027-03-01",
        "members": ["launch-lead", head_address],
        "roles": {"lead": "launch-lead", "sponsors": {"decider": head_address}},
        "budgets": [{"period": "total", "cap_micros": 50_000_000}],
        "agents": [{"slug": "launch-lead", "name": "Launch lead",
            "prompt": "Plan and dispatch the launch.",
            "model": {"provider": SCRIPTED_PROVIDER, "model": SCRIPTED_MODEL}}],
        "desks": [{"slug": "launch-plans", "name": "Launch plans", "access": "members",
            "bindings": [{"template": {"name": "goal-plan-approve-dispatch", "trigger": "any"}}]}]}]}});
    let digest = blueprints(&d)
        .preview(
            head,
            company,
            DepartmentId::new(office),
            &serde_json::to_vec(&proposed).unwrap(),
            Encoding::Json,
        )
        .await
        .unwrap();
    assert_eq!(digest.refusals, Vec::new());
    let digest = digest.plan_digest.unwrap();
    let mut builder_llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "goals-office"})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "goals-office", "document": proposed}),
        ),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": "goals-office", "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text(r#"{"body": "The launch team is set up."}"#),
    ])
    .await;
    let (builder_agent, _) = (
        sqlx::query_scalar::<_, Uuid>(
            "SELECT agent_id FROM principals WHERE company_id=$1 AND id=(SELECT principal_id \
             FROM workflow_bindings WHERE id=$2)",
        )
        .bind(company)
        .bind(builder_binding)
        .fetch_one(d.p().pool())
        .await
        .unwrap(),
        (),
    );
    register_scripted_agent_base_url(builder_agent, &builder_llm.base_url);
    write(
        &d,
        &email,
        "agent-builder",
        "Set up a team for the launch goal.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    let parked = format!(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 \
         AND binding_id = '{builder_binding}' AND waiting_reason = 'decision'"
    );
    d.run_until("the Builder's apply waits for the head", async || {
        d.count(&parked).await == 1
    })
    .await;
    let goal_units = "SELECT count(*) FROM departments WHERE company_id = $1 AND slug = 'launch'";
    assert_eq!(
        d.count(goal_units).await,
        0,
        "nothing exists before approval"
    );
    let (decision, reviewers) = open_decision(&d, builder_binding).await;
    assert_eq!(reviewers, [head_principal]);
    approve(
        &d,
        WorkflowActor::authenticated(head).unwrap(),
        decision,
        "approve-launch",
        json!({}),
    )
    .await;
    d.run_until("the approved apply replied", async || {
        replied(&d, builder_binding).await == 1
    })
    .await;
    // The Builder's last turn reads the apply's answer: a success receipt, not a refusal.
    let answer = builder_llm.observed()[3]["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .map(Value::to_string)
        .unwrap_or_default();
    assert!(
        answer.contains("replayed") && !answer.contains("blueprint."),
        "{answer}"
    );
    assert_eq!(builder_llm.finish().await.unwrap(), 4);

    // One commit: the goal unit with its lead, sponsor, desk, binding and budget, and one
    // application row naming the head and the Builder.
    let goal = unit_id(&d, "launch").await;
    let lead: (Uuid, Uuid) = sqlx::query_as(
        "SELECT agent.id, principal.id FROM agents AS agent JOIN principals AS principal \
           ON principal.company_id = agent.company_id AND principal.agent_id = agent.id \
         WHERE agent.company_id = $1 AND agent.slug = 'launch-lead'",
    )
    .bind(company)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let roles: Vec<(String, Uuid, bool)> = sqlx::query_as(
        "SELECT role::text, principal_id, decider FROM department_roles \
         WHERE company_id = $1 AND department_id = $2 ORDER BY role::text",
    )
    .bind(company)
    .bind(goal)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        roles,
        [
            ("lead".to_owned(), lead.1, false),
            ("sponsor".to_owned(), head_principal, true)
        ]
    );
    let cap: i64 = sqlx::query_scalar(
        "SELECT cap_micros FROM unit_budgets WHERE company_id=$1 AND unit_id=$2 AND period='total'",
    )
    .bind(company)
    .bind(goal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(cap, 50_000_000);
    let mut applications: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT actor_principal_id, proposer_principal_id, origin FROM blueprint_applications \
         WHERE company_id = $1 AND target_unit_id = $2",
    )
    .bind(company)
    .bind(office)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(applications.len(), 1, "one application row");
    let (application_actor, proposer, origin) = applications.remove(0);
    let builder_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2")
            .bind(company)
            .bind(builder_agent)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    assert_eq!(
        (application_actor, proposer, origin.as_str()),
        (head_principal, builder_principal, "agent")
    );
    let goal_desk_binding: Uuid = sqlx::query_scalar(
        "SELECT binding.id FROM workflow_bindings AS binding JOIN channels AS desk \
           ON desk.company_id = binding.company_id AND desk.id = binding.channel_id \
         JOIN addresses AS address ON address.company_id = desk.company_id \
           AND address.channel_id = desk.id \
         WHERE binding.company_id = $1 AND desk.department_id = $2 AND binding.active \
           AND address.slug = 'launch-plans'",
    )
    .bind(company)
    .bind(goal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();

    // The goal's desk runs the plan, the sponsor's approval and the dispatch.
    let lead_llm = scripted_llm(vec![
        LlmTurn::text(r#"{"body": "Plan: ship the launch page by March."}"#),
        LlmTurn::text(r#"{"body": "Dispatched the launch page work."}"#),
    ])
    .await;
    register_scripted_agent_base_url(lead.0, &lead_llm.base_url);
    write(
        &d,
        &email,
        "launch-plans",
        "Plan the launch.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    let waiting = format!(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 \
         AND binding_id = '{goal_desk_binding}' AND waiting_reason = 'decision'"
    );
    d.run_until("the plan waits for the sponsor", async || {
        d.count(&waiting).await == 1
    })
    .await;
    let (decision, reviewers) = open_decision(&d, goal_desk_binding).await;
    assert_eq!(reviewers, [head_principal], "the deciding sponsor");
    approve(
        &d,
        WorkflowActor::authenticated(head).unwrap(),
        decision,
        "approve-plan",
        Value::Null,
    )
    .await;
    // The template ends in its output (`reply` maps the dispatch's body), so the run succeeding
    // is the end of the journey's procedure.
    let succeeded = format!(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 \
         AND binding_id = '{goal_desk_binding}' AND state = 'succeeded'"
    );
    d.run_until("the dispatch finished", async || {
        d.count(&succeeded).await == 1
    })
    .await;
    assert_eq!(lead_llm.finish().await.unwrap(), 2);
    let runs: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT goal_unit_id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company)
    .bind(goal_desk_binding)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert!(
        !runs.is_empty() && runs.iter().all(|run| *run == Some(goal)),
        "{runs:?}"
    );
    let calls: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT call.goal_unit_id FROM model_usage_calls AS call JOIN workflow_runs AS run \
           ON run.company_id = call.company_id AND run.id = call.run_id \
         WHERE call.company_id = $1 AND run.binding_id = $2",
    )
    .bind(company)
    .bind(goal_desk_binding)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        calls,
        [Some(goal), Some(goal)],
        "both model calls count for the goal"
    );
    let counted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_spend WHERE company_id = $1 AND goal_unit_id = $2 \
         AND (spent_micros > 0 OR unpriced_tokens > 0)",
    )
    .bind(company)
    .bind(goal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(counted > 0, "the goal's spend counter moved");
}
