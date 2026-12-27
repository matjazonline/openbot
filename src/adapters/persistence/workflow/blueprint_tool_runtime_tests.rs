//! `blueprint_tool_` (plan 10 p05 B2, gate `10B-P05-D1` D1.1–D1.8): the blueprint tools through
//! the agent runtime and the production provisioning composition. An agent's step names its
//! reviewers; `apply_blueprint` parks for them, applies as the approver once approved, returns the
//! reviewer's feedback when rejected, and is refused before anyone is asked when it cannot apply.
use super::*;
use crate::application::blueprint::{BlueprintUseCases, Encoding};
use crate::application::workflow::provisioning::{
    APPLY_BLUEPRINT, PLAN_BLUEPRINT, READ_UNIT_BLUEPRINT,
};
use crate::entities::department::DepartmentId;

const TOOLS: [&str; 3] = [READ_UNIT_BLUEPRINT, PLAN_BLUEPRINT, APPLY_BLUEPRINT];

/// An agent holding the three blueprint tools, on a step whose reviewer is the owner.
async fn builder_setup() -> AgentSetup {
    reviewed_by(Approval::Owner).await
}

async fn reviewed_by(approval: Approval) -> AgentSetup {
    Box::pin(agent_setup_tools(
        "http://127.0.0.1:1",
        None,
        approval,
        RunAssociation::Agent,
        &TOOLS,
        |_, _| {},
    ))
    .await
}

/// `agent_runtime` with the production provisioning tools, parking through the notices.
fn runtime(setup: &AgentSetup) -> WorkflowAgentRuntime<PostgresPersistence, AgentActionTools> {
    runtime_with(
        setup,
        crate::adapters::persistence::test_support::provisioning_templates(),
    )
}

/// [`runtime`] with a provisioning deployment of the test's choosing (its hold limits).
fn runtime_with(
    setup: &AgentSetup,
    deployment: crate::adapters::persistence::workflow::provisioning::ProvisioningDeployment,
) -> WorkflowAgentRuntime<PostgresPersistence, AgentActionTools> {
    let p = &setup.fixture.persistence;
    let http = HttpRuntime::with_approvals(
        p.clone(),
        HttpDestinationPolicy::new([setup.connection.origin.as_str().to_owned()]).unwrap(),
        lease(),
        Some(notices(p)),
    );
    let mcp = McpRuntime::new(
        p.clone(),
        Arc::new(HttpMcpClient::new(EndpointPolicy::default())),
        lease(),
    );
    let message = MessageRuntime::new(p.clone(), composer(p), "agents.test".into(), lease());
    let provisioning = crate::adapters::workflow_provisioning::ProvisioningRuntime::new(
        p.clone(),
        deployment,
        lease(),
        Some(notices(p)),
    );
    WorkflowAgentRuntime::new(
        ProviderRegistry::standard().unwrap(),
        p.clone(),
        AgentActionTools::new(Arc::new(http), Arc::new(mcp), Arc::new(message))
            .with_provisioning(Arc::new(provisioning)),
        Some(notices(p)),
        lease(),
    )
}

fn kind() -> WorkflowStepKind {
    WorkflowStepKind("agent.run".into())
}

/// The company's root unit, which a company-associated run has as its own unit.
async fn root(setup: &AgentSetup) -> (DepartmentId, String) {
    let (id, slug): (Uuid, String) =
        sqlx::query_as("SELECT id, slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(setup.fixture.target.company.as_uuid())
            .fetch_one(setup.fixture.persistence.pool())
            .await
            .unwrap();
    (DepartmentId::new(id), slug)
}

/// A child unit of the root, which the owner manages.
async fn child(setup: &AgentSetup, slug: &str) -> DepartmentId {
    let (root, _) = root(setup).await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments (id, company_id, parent_id, slug, name, created_by) \
         VALUES ($1,$2,$3,$4,$4,$5)",
    )
    .bind(id)
    .bind(setup.fixture.target.company.as_uuid())
    .bind(root.as_uuid())
    .bind(slug)
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Fixture"}))
    .execute(setup.fixture.persistence.pool())
    .await
    .unwrap();
    DepartmentId::new(id)
}

fn document(unit: &str, charter: &str) -> Value {
    json!({"format_version": 1, "unit": {"slug": unit, "charter": charter}})
}

/// The product's blueprint commands over the production apply.
fn blueprints(setup: &AgentSetup) -> BlueprintUseCases {
    let p = &setup.fixture.persistence;
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    BlueprintUseCases::new(
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                p.clone(),
                templates.clone(),
            ),
        ),
        crate::application::use_cases::agent::SpamScanning::Available,
        templates.blueprint(),
    )
}

/// The digest the owner's preview gives the document: what an agent's plan of it gives too.
async fn plan_digest(setup: &AgentSetup, target: DepartmentId, document: &Value) -> String {
    let preview = blueprints(setup)
        .preview(
            setup.fixture.target.actor.user_id(),
            setup.fixture.target.company.as_uuid(),
            target,
            &serde_json::to_vec(document).unwrap(),
            Encoding::Json,
        )
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new());
    preview.plan_digest.unwrap()
}

async fn charter(setup: &AgentSetup, unit: DepartmentId) -> Option<String> {
    sqlx::query_scalar("SELECT charter FROM departments WHERE id=$1")
        .bind(unit.as_uuid())
        .fetch_one(setup.fixture.persistence.pool())
        .await
        .unwrap()
}

/// Each committed receipt of the run, oldest first.
async fn receipts(setup: &AgentSetup) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT result FROM workflow_action_receipts WHERE company_id=$1 AND run_id=$2 \
         ORDER BY created_at",
    )
    .bind(setup.claim.fence.scope.company.as_uuid())
    .bind(setup.claim.fence.scope.run.as_uuid())
    .fetch_all(setup.fixture.persistence.pool())
    .await
    .unwrap()
}

async fn count(setup: &AgentSetup, query: &str) -> i64 {
    sqlx::query_scalar(query)
        .bind(setup.claim.fence.scope.run.as_uuid())
        .fetch_one(setup.fixture.persistence.pool())
        .await
        .unwrap()
}

/// Settles the one open decision of the execution with `choice` and `feedback`, as the owner.
async fn settle_open(setup: &AgentSetup, key: &str, choice: &str, feedback: &str) {
    settle_as(setup, setup.fixture.target.actor, key, choice, feedback)
        .await
        .unwrap();
}

async fn settle_as(
    setup: &AgentSetup,
    actor: WorkflowActor,
    key: &str,
    choice: &str,
    feedback: &str,
) -> AppResult<crate::application::workflow::decisions::DecisionSubmission> {
    use crate::application::workflow::decisions::{
        DecisionCommandKey, DecisionId, SubmitDecision, WorkflowDecisions,
    };
    let p = &setup.fixture.persistence;
    let scope = setup.claim.fence.scope;
    let id: Uuid = sqlx::query_scalar(
        "SELECT decision.id FROM workflow_decisions AS decision JOIN workflow_waits AS wait \
         ON wait.company_id=decision.company_id AND wait.id=decision.wait_id \
         WHERE decision.company_id=$1 AND decision.execution_id=$2 AND wait.state='waiting'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let view = p
        .read_decision(scope.company, actor, DecisionId(id))
        .await
        .unwrap();
    p.submit_decision(SubmitDecision {
        company: scope.company,
        actor,
        decision: view.decision,
        command_key: DecisionCommandKey::parse(key).unwrap(),
        expected_revision: view.revision,
        expected_artifact: view.artifact_digest,
        choice: choice.into(),
        feedback: feedback.into(),
        data: json!({}),
        teach: None,
    })
    .await
}

/// One `apply_blueprint` call that parks, with the digest of its document.
async fn parked_apply(
    setup: &AgentSetup,
) -> (
    DepartmentId,
    crate::application::services::test_support::ScriptedLlm,
) {
    let (root, slug) = root(setup).await;
    let proposed = document(&slug, "Proposed by an agent.");
    let digest = plan_digest(setup, root, &proposed).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"settled\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let parked = Box::pin(runtime(setup).execute(&kind(), &setup.claim)).await;
    let committed = receipts(setup).await;
    let observed = llm.observed();
    assert!(
        matches!(parked, WorkflowHandlerOutcome::Suspended(_)),
        "{parked:?} {committed:?} {observed:?}"
    );
    (root, llm)
}

/// 05B.2–05B.8: the call parks for the step's reviewer, nothing changes until the approval, and
/// the approved call applies as the approver, recorded with the run and the proposing agent.
#[tokio::test]
async fn blueprint_tool_apply_parks_then_applies_as_the_approver() {
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed by an agent.");
    let digest = plan_digest(&setup, root, &proposed).await;
    let llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"applied\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let runtime = runtime(&setup);
    let parked = Box::pin(runtime.execute(&kind(), &setup.claim)).await;
    assert!(
        matches!(parked, WorkflowHandlerOutcome::Suspended(_)),
        "{parked:?}"
    );
    assert_eq!(charter(&setup, root).await, None);
    assert!(receipts(&setup).await.is_empty());

    settle_open(&setup, "approve-blueprint", "approve", "").await;
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime.execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("applied"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    let application = Uuid::parse_str(receipts[0]["application"].as_str().unwrap()).unwrap();
    assert_eq!(receipts[0]["replayed"], json!(false));
    assert_eq!(
        charter(&setup, root).await.as_deref(),
        Some("Proposed by an agent.")
    );
    let p = &setup.fixture.persistence;
    let owner_principal = setup
        .fixture
        .principal(setup.fixture.target.actor.user_id())
        .await;
    let row: (String, Uuid, Option<Uuid>, Option<Uuid>, Option<String>, String) = sqlx::query_as(
        "SELECT application.origin, application.actor_principal_id, application.run_id, \
                application.proposer_principal_id, application.proposer_label, application.command_key \
         FROM blueprint_applications AS application WHERE application.id=$1",
    )
    .bind(application)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let proposer: Uuid = sqlx::query_scalar("SELECT id FROM principals WHERE agent_id=$1")
        .bind(setup.agent)
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(row.0, "agent");
    assert_eq!(row.1, owner_principal, "the approver is the actor (05B.4)");
    assert_eq!(row.2, Some(setup.claim.fence.scope.run.as_uuid()));
    assert_eq!(row.3, Some(proposer));
    assert_eq!(row.4.as_deref(), Some("Assistant"));
    assert!(row.5.starts_with("agent:"), "{}", row.5);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// 05B.9, D1.5: a rejection reopens the step and the model receives the reviewer's feedback as
/// the call's result; nothing is applied, and the rejection is audited.
#[tokio::test]
async fn blueprint_tool_apply_rejection_returns_the_reviewers_feedback() {
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed by an agent.");
    let digest = plan_digest(&setup, root, &proposed).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"revised\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let runtime = runtime(&setup);
    assert!(matches!(
        Box::pin(runtime.execute(&kind(), &setup.claim)).await,
        WorkflowHandlerOutcome::Suspended(_)
    ));
    settle_open(
        &setup,
        "reject-blueprint",
        "reject",
        "Name the goals office first.",
    )
    .await;
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime.execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("revised"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(
        receipts[0]["error"]["code"],
        json!("provisioning.approval_rejected")
    );
    assert_eq!(
        receipts[0]["error"]["feedback"],
        json!("Name the goals office first.")
    );
    let observed = llm.observed();
    assert!(
        observed[1]["messages"]
            .to_string()
            .contains("Name the goals office first."),
        "the model reads the feedback"
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM blueprint_applications WHERE run_id=$1"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_run_events WHERE run_id=$1 AND event_kind='action_rejected'"
        )
        .await,
        1
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// D1.8: a proposal whose plan moved is refused before anyone is asked; nothing parks.
#[tokio::test]
async fn blueprint_tool_apply_a_stale_proposal_asks_no_one() {
    let setup = builder_setup().await;
    let (_, slug) = root(&setup).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": document(&slug, "Proposed."),
                "plan_digest": "0".repeat(64)}),
        ),
        LlmTurn::text("\"replanned\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("replanned"));
    // The model received the refusal with the plan's current digest, which it may propose again.
    let answer = llm.observed()[1]["messages"].to_string();
    assert!(answer.contains("blueprint.stale"), "{answer}");
    let current = plan_digest(&setup, root(&setup).await.0, &document(&slug, "Proposed.")).await;
    assert!(answer.contains(&current), "{answer}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_decisions WHERE run_id=$1"
        )
        .await,
        0
    );
    assert!(receipts(&setup).await.is_empty(), "nothing was dispatched");
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// 05A.4–05A.5, D1.2: read and plan answer on the requester's authority within the run's unit;
/// the plan carries the agent rules (a refusal, no digest) and a planned change is not applied.
#[tokio::test]
async fn blueprint_tool_read_and_plan_answer_within_the_run_unit() {
    let setup = builder_setup().await;
    let (_, slug) = root(&setup).await;
    child(&setup, "ops").await;
    let llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "ops"})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "ops", "document": document("ops", "Run the office.")}),
        ),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": slug, "document": {"format_version": 1,
                "unit": {"slug": slug, "agents": [{"slug": "assistant", "name": "Renamed"}]}}}),
        ),
        LlmTurn::text("\"read\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("read"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 3, "{receipts:?}");
    assert_eq!(receipts[0]["document"]["unit"]["slug"], json!("ops"));
    assert_eq!(
        receipts[0]["available"]["models"][0]["model"],
        json!(SCRIPTED_MODEL)
    );
    assert!(receipts[0]["available"]["roles"].as_array().unwrap().len() > 1);
    assert!(receipts[1]["plan_digest"].is_string(), "{}", receipts[1]);
    assert_eq!(receipts[1]["refusals"], json!([]));
    assert_eq!(receipts[1]["operations"][0]["op"], json!("update_unit"));
    // The run's own agent is one it may not change (D1.3).
    assert_eq!(receipts[2]["plan_digest"], Value::Null, "{}", receipts[2]);
    assert_eq!(
        receipts[2]["refusals"][0]["code"],
        json!("blueprint.self_change")
    );
    let ops: Option<String> =
        sqlx::query_scalar("SELECT charter FROM departments WHERE company_id=$1 AND slug='ops'")
            .bind(setup.fixture.target.company.as_uuid())
            .fetch_one(setup.fixture.persistence.pool())
            .await
            .unwrap();
    assert_eq!(ops, None, "a plan writes nothing");
    assert_eq!(llm.finish().await.unwrap(), 4);
}

/// D1.4 trust check, called directly: with no approving decision for the invocation, the effect
/// commits `blueprint.no_approver` and applies nothing, whatever the dispatch layer checked.
#[tokio::test]
async fn blueprint_tool_trust_no_effect_without_an_approving_row() {
    use crate::adapters::persistence::workflow::action_dispatch::{EffectWindow, SqlLocalAction};
    use crate::adapters::persistence::workflow::provisioning::ProvisioningEffects;
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed.");
    let digest = plan_digest(&setup, root, &proposed).await;
    let p = &setup.fixture.persistence;
    let llm = scripted_llm(vec![LlmTurn::tool_call(
        APPLY_BLUEPRINT,
        json!({"target": slug, "document": proposed, "plan_digest": digest}),
    )])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    // The parked call froze its request; run its effect with no decision settled.
    assert!(matches!(
        Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await,
        WorkflowHandlerOutcome::Suspended(_)
    ));
    let (action, subject) = frozen_call(&setup).await;
    let effects = ProvisioningEffects::new(
        crate::adapters::persistence::test_support::provisioning_templates(),
        p.pool().clone(),
    );
    let mut tx = p.pool().begin().await.unwrap();
    let result = effects
        .apply(&mut tx, &action, &subject, EffectWindow::now())
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(result["error"]["code"], json!("blueprint.no_approver"));
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(llm.finish().await.unwrap(), 1);
}

/// 05B.4–05B.7, D1.4: any current member person may approve an apply, and the approved call
/// locks that approver's account before the company row (wait sample, as
/// `delegated_provisioning_locks_requester_before_company`). A member who manages nothing the
/// document touches gets a committed refusal and no effect.
#[tokio::test]
async fn blueprint_approval_locks_a_member_approver_before_the_company() {
    let setup = reviewed_by(Approval::Member).await;
    let (member, _) = setup.member.unwrap();
    let (root, llm) = parked_apply(&setup).await;
    settle_as(
        &setup,
        WorkflowActor::authenticated(member).unwrap(),
        "member-approves",
        "approve",
        "",
    )
    .await
    .unwrap();
    let claim = reclaim(&setup).await;
    let p = &setup.fixture.persistence;
    let mut account = p.pool().begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *account)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(member)
        .execute(&mut *account)
        .await
        .unwrap();
    let runtime = runtime(&setup);
    let step = kind();
    let (outcome, ordered) = tokio::join!(Box::pin(runtime.execute(&step, &claim)), async {
        let ordered = company_free_while_account_waits(&setup, pid).await;
        account.rollback().await.unwrap();
        ordered
    });
    assert!(
        ordered,
        "the approved call waits for the approver's account before holding the company"
    );
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(
        receipts[0]["error"]["code"],
        json!("blueprint.approver_not_permitted")
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

async fn company_free_while_account_waits(setup: &AgentSetup, holder: i32) -> bool {
    let pool = setup.fixture.persistence.pool();
    let blocked = tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)) \
                 AND query LIKE '%FROM users%')",
            )
            .bind(holder)
            .fetch_one(pool)
            .await
            .unwrap();
            if blocked {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    if blocked.is_err() {
        return false;
    }
    let mut company = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='500ms'")
        .execute(&mut *company)
        .await
        .unwrap();
    let result = sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(setup.fixture.target.company.as_uuid())
        .execute(&mut *company)
        .await;
    company.rollback().await.unwrap();
    result.is_ok()
}

/// Two settlements of one approval race: one wins, the other is refused, and the call's
/// result follows the winner.
#[tokio::test]
async fn blueprint_approval_competing_settlements_one_wins() {
    let setup = builder_setup().await;
    let (root, llm) = parked_apply(&setup).await;
    let owner = setup.fixture.target.actor;
    let (approved, rejected) = tokio::join!(
        settle_as(&setup, owner, "race-approve", "approve", ""),
        settle_as(&setup, owner, "race-reject", "reject", "No.")
    );
    assert!(
        approved.is_ok() != rejected.is_ok(),
        "{approved:?} / {rejected:?}"
    );
    let choice: String = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE run_id=$1 AND subject_kind='action_approval'",
    )
    .bind(setup.claim.fence.scope.run.as_uuid())
    .fetch_one(setup.fixture.persistence.pool())
    .await
    .unwrap();
    assert_eq!(choice == "approve", approved.is_ok());
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    let applied = charter(&setup, root).await.is_some();
    assert_eq!(applied, approved.is_ok());
    assert_eq!(receipts(&setup).await.len(), 1);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// D1.1 trust: a built-in's approval comes from the trusted registration. A frozen
/// `apply_blueprint` binding lowered to no approval is not that built-in and is refused before
/// dispatch, as is any other built-in frozen as requiring one.
#[tokio::test]
async fn blueprint_tool_trust_a_lowered_binding_is_refused() {
    use crate::adapters::persistence::agent_publication::tools::direct_registration_with_locks_on;
    use crate::adapters::persistence::workflow::agent_authority::check_source_with_locks_on;
    use crate::adapters::persistence::workflow::row_locks::RowLocks;
    use crate::application::agent::ResolvedAgentTool;
    use crate::entities::agent_capability::{AgentBuiltinTool, AgentToolBinding};
    let setup = builder_setup().await;
    let company = setup.claim.fence.scope.company;
    let mut db = setup.fixture.persistence.pool().acquire().await.unwrap();
    for (tool, required) in [
        (AgentBuiltinTool::ApplyBlueprint, true),
        (AgentBuiltinTool::PlanBlueprint, false),
    ] {
        let binding = AgentToolBinding::builtin(tool);
        let current =
            direct_registration_with_locks_on(&mut db, company, &binding.source, RowLocks::Wait)
                .await
                .unwrap();
        assert_eq!(current.approval_required, required, "{tool:?}");
        let frozen = |approval_required| ResolvedAgentTool {
            binding: binding.clone(),
            input_schema: current.tool.contract.input_schema.clone(),
            output_schema: current.tool.contract.output_schema.clone(),
            policy: current.tool.policy.clone(),
            approval_required,
            unit_id: None,
        };
        check_source_with_locks_on(&mut db, company, &frozen(required), RowLocks::Wait)
            .await
            .unwrap_or_else(|error| panic!("{tool:?} as registered: {error:?}"));
        assert!(
            check_source_with_locks_on(&mut db, company, &frozen(!required), RowLocks::Wait)
                .await
                .is_err(),
            "{tool:?} frozen with approval {}",
            !required
        );
    }
}

/// D1.2, D1.8: a run with no unit of its own may neither read nor plan, and its apply is refused
/// before anyone is asked; a unit the requester cannot see is refused as forbidden.
#[tokio::test]
async fn blueprint_tool_refuses_outside_the_run_unit_and_asks_no_one() {
    let setup = Box::pin(agent_setup_tools(
        "http://127.0.0.1:1",
        None,
        Approval::Owner,
        RunAssociation::Company,
        &TOOLS,
        |_, _| {},
    ))
    .await;
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed.");
    let digest = plan_digest(&setup, root, &proposed).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "missing"})),
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": slug})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": slug, "document": proposed}),
        ),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"refused\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("refused"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 3, "{receipts:?}");
    assert_eq!(
        receipts[0]["error"]["code"],
        json!("workflow.provisioning_forbidden")
    );
    for receipt in &receipts[1..] {
        assert_eq!(
            receipt["error"]["code"],
            json!("blueprint.outside_run_unit"),
            "{receipt}"
        );
    }
    let answer = llm.observed()[4]["messages"].to_string();
    assert!(answer.contains("blueprint.outside_run_unit"), "{answer}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_decisions WHERE run_id=$1"
        )
        .await,
        0,
        "nobody was asked"
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(llm.finish().await.unwrap(), 5);
}

/// The run's one frozen tool call and its approval subject, as dispatch reads them.
async fn frozen_call(
    setup: &AgentSetup,
) -> (
    crate::application::workflow::actions::FrozenAction,
    crate::application::workflow::actions::ApprovalSubject,
) {
    let (invocation, operation): (Uuid, Value) = sqlx::query_as(
        "SELECT id, operation FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2",
    )
    .bind(setup.claim.fence.scope.company.as_uuid())
    .bind(setup.claim.fence.scope.run.as_uuid())
    .fetch_one(setup.fixture.persistence.pool())
    .await
    .unwrap();
    let action = crate::application::workflow::actions::FrozenAction::restore(operation).unwrap();
    let subject = crate::application::workflow::actions::ApprovalSubject {
        invocation: crate::domain::workflow::ActionInvocationId::new(invocation),
        argument_digest: action.argument_digest().clone(),
    };
    (action, subject)
}

async fn applications(setup: &AgentSetup) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM blueprint_applications WHERE company_id=$1")
        .bind(setup.fixture.target.company.as_uuid())
        .fetch_one(setup.fixture.persistence.pool())
        .await
        .unwrap()
}

/// B2-R1-F2: an approved call whose transaction only waited for its locks past the step
/// deadline does nothing and answers busy, so the attempt rolls back and the approval is not
/// spent; the retried call then applies.
#[tokio::test]
async fn blueprint_tool_apply_that_only_waited_answers_busy_and_keeps_its_approval() {
    use crate::adapters::persistence::blueprint_apply::HoldLimits;
    use crate::adapters::persistence::workflow::action_dispatch::{EffectWindow, SqlLocalAction};
    use crate::adapters::persistence::workflow::provisioning::ProvisioningEffects;
    let setup = builder_setup().await;
    let (root, llm) = parked_apply(&setup).await;
    settle_open(&setup, "approve-blueprint", "approve", "").await;
    let (action, subject) = frozen_call(&setup).await;
    let p = &setup.fixture.persistence;
    let effects = ProvisioningEffects::new(
        crate::adapters::persistence::test_support::provisioning_templates()
            .with_hold(HoldLimits::PRODUCTION),
        p.pool().clone(),
    );
    // The attempt began 1.4 s ago and held its locks only now: the hold's end is the attempt's
    // tail, and its deadline has passed before any step.
    let now = std::time::Instant::now();
    let window = EffectWindow {
        started: now - std::time::Duration::from_millis(1400),
        locked: now,
        until: now + std::time::Duration::from_millis(600),
    };
    let mut tx = p.pool().begin().await.unwrap();
    let error = effects
        .apply(&mut tx, &action, &subject, window)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert!(
        crate::adapters::persistence::company_invite::authority::is_busy(&error),
        "{error:?}"
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(applications(&setup).await, 0);
    // The approval stands: the retried call applies as the approver.
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    assert_eq!(receipts(&setup).await[0]["replayed"], json!(false));
    assert_eq!(
        charter(&setup, root).await.as_deref(),
        Some("Proposed by an agent.")
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// B2-R1-F1, serial: an approved call whose step is still waiting on a row at the hold's end
/// ends there on the action transaction, commits its refusal receipt in the same attempt, keeps
/// nothing, and frees the company row in time for a renewal queued behind it. The row's hold is
/// measured on the server's clock from the action transaction's start, which is no later than
/// the instant it took the company row.
#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_an_approved_call_ends_in_a_step_and_commits_its_receipt() {
    use crate::adapters::persistence::blueprint_apply::HoldLimits;
    let setup = builder_setup().await;
    let (root, llm) = parked_apply(&setup).await;
    settle_open(&setup, "approve-blueprint", "approve", "").await;
    let claim = reclaim(&setup).await;
    let p = &setup.fixture.persistence;
    // Another writer holds the unit row the charter update writes, past the hold's end.
    let mut blocker = p.pool().begin().await.unwrap();
    let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    sqlx::query("SELECT 1 FROM departments WHERE company_id=$1 AND id=$2 FOR NO KEY UPDATE")
        .bind(setup.fixture.target.company.as_uuid())
        .bind(root.as_uuid())
        .execute(&mut *blocker)
        .await
        .unwrap();
    // An end under the step's own 1 s lock bound, so the hold's end is what stops the wait.
    let limits = HoldLimits::new(
        std::time::Duration::from_millis(600),
        std::time::Duration::from_millis(800),
    );
    let runtime = runtime_with(
        &setup,
        crate::adapters::persistence::test_support::provisioning_templates().with_hold(limits),
    );
    let step = kind();
    let (outcome, held) = tokio::join!(Box::pin(runtime.execute(&step, &claim)), async {
        let pool = p.pool();
        let waiting = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let waiting: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
                    "SELECT xact_start FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid))",
                )
                .bind(blocker_pid)
                .fetch_optional(pool)
                .await
                .unwrap()
                .flatten();
                if let Some(started) = waiting {
                    break started;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the approved call waits on the unit row");
        let mut company = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *company)
            .await
            .unwrap();
        // The select list is computed before the row lock is taken, so read the clock after.
        sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(setup.fixture.target.company.as_uuid())
            .execute(&mut *company)
            .await
            .unwrap();
        let held: f64 =
            sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM clock_timestamp() - $1)::float8")
                .bind(waiting)
                .fetch_one(&mut *company)
                .await
                .unwrap();
        company.rollback().await.unwrap();
        std::time::Duration::from_secs_f64(held)
    });
    blocker.rollback().await.unwrap();
    eprintln!(
        "blueprint_apply hold: an approved call ended in a step; the company row was free {held:?} \
         after its action transaction began, of a {:?} end",
        limits.end()
    );
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(receipts[0]["error"]["code"], json!("blueprint.too_large"));
    assert!(
        receipts[0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("time bound"),
        "{}",
        receipts[0]
    );
    assert_eq!(charter(&setup, root).await, None, "nothing was kept");
    assert_eq!(applications(&setup).await, 0);
    assert!(
        held < limits.end() + HoldLimits::after_end(),
        "a renewal queued behind it still has its work's time: {held:?}"
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// A child unit of `parent`, which the owner manages through the root.
async fn unit_under(setup: &AgentSetup, parent: &str, slug: &str) -> DepartmentId {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO departments (id, company_id, parent_id, slug, name, created_by) \
         SELECT gen_random_uuid(), company_id, id, $3, $3, $4 FROM departments \
         WHERE company_id=$1 AND slug=$2 RETURNING id",
    )
    .bind(setup.fixture.target.company.as_uuid())
    .bind(parent)
    .bind(slug)
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Fixture"}))
    .fetch_one(setup.fixture.persistence.pool())
    .await
    .unwrap();
    DepartmentId::new(id)
}

async fn skill_in(setup: &AgentSetup, unit: DepartmentId, slug: &str) {
    crate::adapters::persistence::test_support::insert_raw_company_skill(
        setup.fixture.persistence.pool(),
        Uuid::new_v4(),
        setup.fixture.target.company.as_uuid(),
        unit.as_uuid(),
        slug,
        slug,
        "Fixture skill",
        "Follow it.",
        json!([]),
        &[],
    )
    .await;
}

/// 05A focused checks `blueprint_tool_scope_` and `blueprint_tool_read_` (gate plan, carried from
/// B2): a run whose own unit is `ops` may read and plan `ops` and a unit below it, and its
/// `available` lists an ancestor's skill but not a sibling's. The root (an ancestor) and `sales`
/// (a sibling) are refused for read, plan and apply, and the apply asks no one.
#[tokio::test]
async fn blueprint_tool_scope_a_child_run_reaches_down_not_up_or_across() {
    let setup = Box::pin(agent_setup_tools(
        "http://127.0.0.1:1",
        None,
        Approval::Owner,
        RunAssociation::AgentIn("ops"),
        &TOOLS,
        |_, _| {},
    ))
    .await;
    let (root, root_slug) = root(&setup).await;
    let sales = unit_under(&setup, &root_slug, "sales").await;
    unit_under(&setup, "ops", "ops-north").await;
    skill_in(&setup, root, "house-style").await;
    skill_in(&setup, sales, "sales-script").await;
    let proposed = document("sales", "Proposed.");
    let digest = plan_digest(&setup, sales, &proposed).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "ops"})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "ops-north", "document": document("ops-north", "North.")}),
        ),
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug})),
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "sales"})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "sales", "document": proposed}),
        ),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": "sales", "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"scoped\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("scoped"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 5, "{receipts:?}");
    assert_eq!(receipts[0]["document"]["unit"]["slug"], json!("ops"));
    let skills: Vec<&str> = receipts[0]["available"]["skills"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|skill| skill["slug"].as_str())
        .collect();
    assert!(skills.contains(&"house-style"), "{skills:?}");
    assert!(!skills.contains(&"sales-script"), "{skills:?}");
    assert!(receipts[1]["plan_digest"].is_string(), "{}", receipts[1]);
    for receipt in &receipts[2..] {
        assert_eq!(
            receipt["error"]["code"],
            json!("blueprint.outside_run_unit"),
            "{receipt}"
        );
    }
    let answer = llm.observed()[6]["messages"].to_string();
    assert!(answer.contains("blueprint.outside_run_unit"), "{answer}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_decisions WHERE run_id=$1"
        )
        .await,
        0,
        "nobody was asked"
    );
    assert_eq!(charter(&setup, sales).await, None);
    assert_eq!(llm.finish().await.unwrap(), 7);
}

/// Gate plan, carried from B2 (`blueprint_approval_competing_`): a member who leads the root
/// approves; their lead role is removed while the approved call waits for their account. The
/// owners' check under the lock refuses: a committed receipt, nothing applied.
#[tokio::test]
async fn blueprint_approval_competing_the_approvers_role_removed_while_the_apply_waits() {
    let setup = reviewed_by(Approval::Member).await;
    let (member, principal) = setup.member.unwrap();
    let (root, llm) = parked_apply(&setup).await;
    let p = &setup.fixture.persistence;
    let company = setup.fixture.target.company.as_uuid();
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, principal_id, role) \
         VALUES ($1, $2, $3, 'lead')",
    )
    .bind(company)
    .bind(root.as_uuid())
    .bind(principal)
    .execute(p.pool())
    .await
    .unwrap();
    settle_as(
        &setup,
        WorkflowActor::authenticated(member).unwrap(),
        "lead-approves",
        "approve",
        "",
    )
    .await
    .unwrap();
    let claim = reclaim(&setup).await;
    let mut account = p.pool().begin().await.unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *account)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(member)
        .execute(&mut *account)
        .await
        .unwrap();
    let runtime = runtime(&setup);
    let step = kind();
    let (outcome, ()) = tokio::join!(Box::pin(runtime.execute(&step, &claim)), async {
        let waiting = tokio::time::timeout(std::time::Duration::from_secs(4), async {
            loop {
                let blocked: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
                )
                .bind(pid)
                .fetch_one(p.pool())
                .await
                .unwrap();
                if blocked {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            waiting.is_ok(),
            "the approved call waits for the approver's account"
        );
        sqlx::query("DELETE FROM department_roles WHERE company_id=$1 AND principal_id=$2")
            .bind(company)
            .bind(principal)
            .execute(&mut *account)
            .await
            .unwrap();
        account.commit().await.unwrap();
    });
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(
        receipts[0]["error"]["code"],
        json!("blueprint.approver_not_permitted"),
        "{}",
        receipts[0]
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(applications(&setup).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// Gate plan, carried from B2 (`blueprint_approval_competing_`): after an approved apply, the
/// model repeats the identical call under a new call id; it gets the saved receipt, and no one
/// is asked again and nothing is applied twice.
#[tokio::test]
async fn blueprint_approval_competing_the_same_call_under_a_new_call_id_reuses_one_receipt() {
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed by an agent.");
    let digest = plan_digest(&setup, root, &proposed).await;
    let arguments = json!({"target": slug, "document": proposed, "plan_digest": digest});
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(APPLY_BLUEPRINT, arguments.clone()),
        LlmTurn::tool_call(APPLY_BLUEPRINT, arguments),
        LlmTurn::text("\"once\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let runtime = runtime(&setup);
    assert!(matches!(
        Box::pin(runtime.execute(&kind(), &setup.claim)).await,
        WorkflowHandlerOutcome::Suspended(_)
    ));
    settle_open(&setup, "approve-blueprint", "approve", "").await;
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime.execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("once"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(applications(&setup).await, 1);
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_decisions WHERE run_id=$1"
        )
        .await,
        1,
        "asked once"
    );
    let application = receipts[0]["application"].as_str().unwrap().to_owned();
    let requests = llm.observed();
    let last = requests.last().unwrap()["messages"].to_string();
    assert_eq!(
        last.matches(&application).count(),
        2,
        "both calls answered with the one receipt: {last}"
    );
    assert_eq!(llm.finish().await.unwrap(), 3);
}

/// 05B item 6 through the tool (gate plan, carried from B2): an agent's plan that opens a unit to
/// outsiders or hands out a provisioning tool is refused with that rule's code and no digest.
#[tokio::test]
async fn blueprint_tool_agent_origin_rules_refuse_public_access_and_provisioning_grants() {
    let setup = builder_setup().await;
    let (_, slug) = root(&setup).await;
    let public = json!({"format_version": 1, "unit": {"slug": slug,
        "agents": [{"slug": "greeter", "name": "Greeter", "open_to_public": true}]}});
    let grant = json!({"format_version": 1, "unit": {"slug": slug,
        "agents": [{"slug": "maker", "name": "Maker", "tools": [{"builtin": "create_agent"}]}]}});
    let llm = scripted_llm(vec![
        LlmTurn::tool_call(PLAN_BLUEPRINT, json!({"target": slug, "document": public})),
        LlmTurn::tool_call(PLAN_BLUEPRINT, json!({"target": slug, "document": grant})),
        LlmTurn::text("\"ruled\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("ruled"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 2, "{receipts:?}");
    for (receipt, code) in receipts
        .iter()
        .zip(["blueprint.public_access", "blueprint.provisioning_grant"])
    {
        assert_eq!(receipt["plan_digest"], Value::Null, "{receipt}");
        let codes: Vec<&str> = receipt["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|refusal| refusal["code"].as_str())
            .collect();
        assert!(codes.contains(&code), "{code}: {receipt}");
    }
    assert_eq!(llm.finish().await.unwrap(), 3);
}

/// 05B.10 (gate plan, carried from B2): the unit changed after the approval, so the approved
/// plan is stale under the lock: a committed `blueprint.stale` receipt, nothing applied.
#[tokio::test]
async fn blueprint_tool_apply_a_plan_gone_stale_after_approval_is_refused() {
    let setup = builder_setup().await;
    let (root, llm) = parked_apply(&setup).await;
    settle_open(&setup, "approve-blueprint", "approve", "").await;
    sqlx::query("UPDATE departments SET charter='Changed meanwhile.' WHERE id=$1")
        .bind(root.as_uuid())
        .execute(setup.fixture.persistence.pool())
        .await
        .unwrap();
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    let receipts = receipts(&setup).await;
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(receipts[0]["error"]["code"], json!("blueprint.stale"));
    assert_eq!(
        charter(&setup, root).await.as_deref(),
        Some("Changed meanwhile.")
    );
    assert_eq!(applications(&setup).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// Gate plan, carried from B2: a worker lost after the approval, with the effect done but not
/// committed, leaves nothing (effect, marker and receipt share one transaction); the retried
/// call applies once.
#[tokio::test]
async fn blueprint_approval_competing_a_worker_lost_before_commit_leaves_one_application() {
    use crate::adapters::persistence::workflow::action_dispatch::{EffectWindow, SqlLocalAction};
    use crate::adapters::persistence::workflow::provisioning::ProvisioningEffects;
    let setup = builder_setup().await;
    let (root, llm) = parked_apply(&setup).await;
    settle_open(&setup, "approve-blueprint", "approve", "").await;
    let (action, subject) = frozen_call(&setup).await;
    let p = &setup.fixture.persistence;
    let effects = ProvisioningEffects::new(
        crate::adapters::persistence::test_support::provisioning_templates(),
        p.pool().clone(),
    );
    let mut lost = p.pool().begin().await.unwrap();
    let applied = effects
        .apply(&mut lost, &action, &subject, EffectWindow::now())
        .await
        .unwrap();
    assert!(applied["application"].is_string(), "{applied}");
    drop(lost);
    assert_eq!(applications(&setup).await, 0);
    assert_eq!(charter(&setup, root).await, None);
    let claim = reclaim(&setup).await;
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("settled"));
    assert_eq!(applications(&setup).await, 1);
    assert_eq!(receipts(&setup).await.len(), 1);
    assert_eq!(
        charter(&setup, root).await.as_deref(),
        Some("Proposed by an agent.")
    );
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// D1.7 r9: every listed approver must be a current member person. With the member the step
/// names removed from the company, the apply asks no one, answers
/// `provisioning.approval_unavailable` naming that cause, writes nothing, and the run completes.
#[tokio::test]
async fn blueprint_tool_apply_with_an_approver_gone_from_the_company_is_unavailable() {
    use crate::application::use_cases::company_invite::CompanyInvitePersistence;
    let setup = reviewed_by(Approval::Member).await;
    let (member, _) = setup.member.unwrap();
    let (root, slug) = root(&setup).await;
    let proposed = document(&slug, "Proposed by an agent.");
    let digest = plan_digest(&setup, root, &proposed).await;
    CompanyInvitePersistence::remove_member(
        &setup.fixture.persistence,
        crate::application::use_cases::company_invite::RemoveCompanyMember {
            actor_id: setup.fixture.target.actor.user_id(),
            company_id: setup.fixture.target.company.as_uuid(),
            member_user_id: member,
        },
    )
    .await
    .unwrap();
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"no approver\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert_eq!(outcome.completed_result().unwrap(), json!("no approver"));
    let answer = llm.observed()[1]["messages"].to_string();
    assert!(
        answer.contains("provisioning.approval_unavailable"),
        "{answer}"
    );
    assert!(answer.contains("current company member"), "{answer}");
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM workflow_decisions WHERE run_id=$1"
        )
        .await,
        0,
        "nothing parks"
    );
    assert_eq!(charter(&setup, root).await, None);
    assert_eq!(applications(&setup).await, 0);
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// The decision page's review of the run's one open `apply_blueprint` approval, as `viewer`.
async fn review_as(
    setup: &AgentSetup,
    viewer: WorkflowActor,
) -> crate::application::workflow::provisioning::blueprint_review::BlueprintReview {
    let decision: Uuid = sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE run_id=$1")
        .bind(setup.claim.fence.scope.run.as_uuid())
        .fetch_one(setup.fixture.persistence.pool())
        .await
        .unwrap();
    crate::adapters::persistence::workflow::provisioning::PostgresBlueprintProposals::new(
        setup.fixture.persistence.clone(),
        crate::adapters::persistence::test_support::provisioning_templates(),
    )
    .review(
        setup.fixture.target.company,
        viewer,
        crate::application::workflow::decisions::DecisionId(decision),
    )
    .await
    .unwrap()
    .expect("an apply_blueprint approval")
}

/// 05C.3, D1.7 r9 R8-S1: the decision page plans the frozen document for its viewer as the apply
/// would (origin `Agent`): the owner sees the proposed plan, current and approvable; a member who
/// manages nothing sees every operation not permitted; once the unit changes, the plan is stale.
#[tokio::test]
async fn blueprint_review_plans_the_proposal_for_its_viewer() {
    use crate::application::workflow::provisioning::blueprint_review::BlueprintReview;
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let (_, _llm) = parked_apply(&setup).await;

    let owner = review_as(&setup, setup.fixture.target.actor).await;
    let BlueprintReview::Plan(plan) = &owner else {
        panic!("{owner:?}");
    };
    assert_eq!(plan.current_digest.as_ref(), Some(&plan.proposed_digest));
    assert_eq!(plan.units.len(), 1, "{plan:?}");
    assert_eq!(plan.units[0].unit, slug);
    assert_eq!(plan.units[0].operations[0].op, "update_unit");
    assert!(plan.units[0].operations[0].permitted);
    assert!(owner.approvable(), "{owner:?}");

    let (member, _) = member_person(&setup.fixture).await;
    let outsider = review_as(&setup, WorkflowActor::authenticated(member).unwrap()).await;
    let BlueprintReview::Plan(plan) = &outsider else {
        panic!("{outsider:?}");
    };
    assert!(plan.not_permitted > 0 && !outsider.approvable(), "{plan:?}");
    assert!(!outsider.stale());
    // B3-R1-F1: what they could not perform shows its kind only, none of the unit's live state.
    for operation in plan.units.iter().flat_map(|unit| &unit.operations) {
        assert!(!operation.permitted);
        assert_eq!(
            (&operation.detail, operation.notes.len()),
            (&Value::Null, 0),
            "{operation:?}"
        );
    }

    sqlx::query("UPDATE departments SET charter='Changed meanwhile.' WHERE id=$1")
        .bind(root.as_uuid())
        .execute(setup.fixture.persistence.pool())
        .await
        .unwrap();
    let moved = review_as(&setup, setup.fixture.target.actor).await;
    assert!(moved.stale() && !moved.approvable(), "{moved:?}");
}

/// B1-R2-S1: archiving a child unit calls out the agents placed in it, here one of the run's own.
#[tokio::test]
async fn blueprint_review_names_the_agents_an_archive_affects() {
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let old = child(&setup, "old").await;
    // Its one home moves to `old` (plan 11 02A).
    sqlx::query(
        "DELETE FROM department_members WHERE principal_id = (SELECT id FROM principals WHERE agent_id=$1)",
    )
    .bind(setup.agent)
    .execute(setup.fixture.persistence.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members (company_id, department_id, principal_id) \
         SELECT company_id, $2, id FROM principals WHERE agent_id=$1",
    )
    .bind(setup.agent)
    .bind(old.as_uuid())
    .execute(setup.fixture.persistence.pool())
    .await
    .unwrap();
    let proposed = json!({"format_version": 1,
        "unit": {"slug": slug, "units": [{"slug": "old", "archived": true}]}});
    let digest = plan_digest(&setup, root, &proposed).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text("\"settled\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let parked = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(
        matches!(parked, WorkflowHandlerOutcome::Suspended(_)),
        "{parked:?} {:?}",
        llm.observed()
    );
    let review = review_as(&setup, setup.fixture.target.actor).await;
    let crate::application::workflow::provisioning::blueprint_review::BlueprintReview::Plan(plan) =
        &review
    else {
        panic!("{review:?}");
    };
    let archive = plan
        .units
        .iter()
        .flat_map(|unit| unit.operations.iter().map(move |op| (&unit.unit, op)))
        .find(|(_, operation)| operation.op == "archive_unit")
        .unwrap_or_else(|| panic!("{plan:?}"));
    assert_eq!(archive.0, "old");
    assert_eq!(
        archive.1.notes,
        ["Archives the unit; affects agents: Assistant"]
    );
    assert!(review.approvable(), "{review:?}");

    // B3-R1-F1: a listed member who does not manage the unit is not told who is placed in it.
    let (member, _) = member_person(&setup.fixture).await;
    let outsider = review_as(&setup, WorkflowActor::authenticated(member).unwrap()).await;
    let crate::application::workflow::provisioning::blueprint_review::BlueprintReview::Plan(plan) =
        &outsider
    else {
        panic!("{outsider:?}");
    };
    assert!(!format!("{plan:?}").contains("Assistant"), "{plan:?}");
    assert!(!outsider.approvable());
}

/// B3-R2-F1: a person's blueprint cannot create an approving agent. The product's draft save may
/// keep or remove a provisioning built-in but never add one; since p07 (10B-C007 item 15) plan
/// refuses such a grant (`blueprint.provisioning_grant`), so the preview and apply agree and
/// nothing is created. Copying the Builder from the library is the only way to an approving agent
/// (10B-C007 items 10–11).
#[tokio::test]
async fn blueprint_apply_by_a_person_cannot_grant_apply_blueprint() {
    let setup = builder_setup().await;
    let (root, slug) = root(&setup).await;
    let document = json!({"format_version": 1, "unit": {"slug": slug, "agents": [{
        "slug": "second-builder", "name": "Second Builder",
        "model": {"provider": SCRIPTED_PROVIDER, "model": SCRIPTED_MODEL},
        "tools": [{"builtin": "read_unit_blueprint"}, {"builtin": "apply_blueprint"}]}]}});
    // 10B-C007 item 15 (p07): the preview refuses what apply would, so a person is told before
    // applying; an apply with any digest re-plans and is refused the same way.
    let source = serde_json::to_vec(&document).unwrap();
    let preview = blueprints(&setup)
        .preview(
            setup.fixture.target.actor.user_id(),
            setup.fixture.target.company.as_uuid(),
            root,
            &source,
            Encoding::Json,
        )
        .await
        .unwrap();
    assert_eq!(preview.plan_digest, None);
    let codes: Vec<_> = preview
        .refusals
        .iter()
        .map(|refusal| (refusal.code, refusal.path.as_str()))
        .collect();
    assert_eq!(
        codes,
        [(
            crate::application::blueprint::operation::RefusalCode::ProvisioningGrant,
            "operations[0]"
        )]
    );
    let applied = blueprints(&setup)
        .apply(
            setup.fixture.target.actor.user_id(),
            setup.fixture.target.company.as_uuid(),
            root,
            &source,
            Encoding::Json,
            "a".repeat(64),
            "second-builder".into(),
        )
        .await
        .unwrap();
    assert!(
        matches!(
            &applied,
            Err(crate::application::ports::blueprint::ApplyRefusal::Refused(refusals))
                if refusals.list.iter().any(|refusal| refusal.code
                    == crate::application::blueprint::operation::RefusalCode::ProvisioningGrant)
        ),
        "{applied:?}"
    );
    assert_eq!(
        count(
            &setup,
            "SELECT count(*) FROM agents WHERE slug='second-builder' \
             AND company_id=(SELECT company_id FROM workflow_runs WHERE id=$1)"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn blueprint_available_http_catalog_reach_bounds_and_zero_secrets() {
    use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
    use crate::application::workflow::connection_level::ConnectionLevelCommand;
    use crate::application::workflow::http::{
        HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
    };
    use crate::application::workflow::mcp::{McpOperation, McpOperationWrite, McpOperations};
    use crate::application::workflow::publication::ToolSnapshot;
    use crate::application::workflow::registry::ToolContract;
    use crate::domain::workflow::TypeName;
    use crate::entities::access_level::AccessLevel;
    use crate::entities::mcp::{McpAuth, McpDiscoveredTool};
    use crate::entities::value_objects::HttpConnectionSlug;
    use crate::use_cases::mcp::{McpConnectionWrite, McpCredentialPersistence, McpPersistence};
    use secrecy::SecretString;

    let setup = Box::pin(builder_setup()).await;
    let p = &setup.fixture.persistence;
    let company = setup.fixture.target.company;
    let actor = setup.fixture.target.actor;
    let (root_id, _root_slug) = root(&setup).await;
    let child = DepartmentId::new(p.test_unit(company.as_uuid(), "billing").await);
    let sibling = DepartmentId::new(p.test_unit(company.as_uuid(), "legal").await);

    let secret_token = "super-secret-http-bearer-999";
    let mcp_secret = "super-secret-mcp-bearer-888";

    // Reachable enabled HTTP connection in root with bearer secret + active & revoked operations.
    let stripe = p
        .create_http(
            company,
            actor,
            Some(root_id),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("stripe-eu").unwrap(),
                origin: HttpOrigin::parse("https://eu.stripe.test").unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let stripe = p
        .replace_http_secret(
            company,
            actor,
            stripe.id,
            stripe.revision,
            Some(SecretString::from(secret_token)),
        )
        .await
        .unwrap();
    let stripe = p
        .set_http_level(ConnectionLevelCommand {
            company,
            actor,
            connection: stripe.id,
            expected_revision: stripe.revision,
            access_level: AccessLevel::L2,
        })
        .await
        .unwrap();
    let make_op = |name: &str| HttpOperation {
        tool: ToolSnapshot {
            workflow: None,
            company_id: company,
            contract: ToolContract {
                name: TypeName::parse(name).unwrap(),
                connection: None,
                input_schema: json!({
                    "type": "object",
                    "properties": {"invoice_id": {"type": "string"}, "expand": {"type": "boolean"}},
                    "required": ["invoice_id"],
                    "additionalProperties": false
                }),
                output_schema: crate::application::workflow::registry::http_result_schema(json!(
                    true
                )),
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
    let stripe = p
        .register_http_operation(
            company,
            actor,
            stripe.id,
            stripe.revision,
            make_op("invoices.get"),
        )
        .await
        .unwrap();
    let stripe = p
        .register_http_operation(
            company,
            actor,
            stripe.id,
            stripe.revision,
            make_op("invoices.old"),
        )
        .await
        .unwrap();
    p.revoke_http_operation(
        company,
        actor,
        stripe.id,
        stripe.revision,
        TypeName::parse("invoices.old").unwrap(),
    )
    .await
    .unwrap();

    // Disabled HTTP connection in child and enabled connection in sibling: neither should appear.
    let disabled = p
        .create_http(
            company,
            actor,
            Some(child),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("disabled-api").unwrap(),
                origin: HttpOrigin::parse("https://disabled.test").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    p.set_http_enabled(company, actor, disabled.id, disabled.revision, false)
        .await
        .unwrap();
    p.create_http(
        company,
        actor,
        Some(sibling),
        HttpConnectionWrite {
            slug: HttpConnectionSlug::parse("legal-api").unwrap(),
            origin: HttpOrigin::parse("https://legal.test").unwrap(),
            bearer: false,
        },
    )
    .await
    .unwrap();

    // Enabled MCP connection with secret, access level, and granted tool.
    let discovered_tool = McpDiscoveredTool {
        name: "contacts.lookup".to_string().try_into().unwrap(),
        description: "Look up a CRM contact".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"email": {"type": "string"}},
            "required": ["email"]
        }),
        output_schema: None,
    };
    let mcp = p
        .create_mcp_connection(
            company.as_uuid(),
            root_id.as_uuid(),
            McpConnectionWrite {
                slug: "hubspot".into(),
                endpoint: "https://hubspot.test/mcp".to_string().try_into().unwrap(),
                enabled: true,
                auth: McpAuth::Bearer,
                discovered_tools: vec![discovered_tool.clone()],
                tool_grants: vec!["contacts.lookup".to_string().try_into().unwrap()],
            },
        )
        .await
        .unwrap();
    let rev = p
        .replace_mcp_token(
            company.as_uuid(),
            root_id.as_uuid(),
            mcp.id,
            mcp.revision,
            Some(SecretString::from(mcp_secret)),
        )
        .await
        .unwrap();
    let mcp = p
        .set_mcp_level(ConnectionLevelCommand {
            company,
            actor,
            connection: mcp.id,
            expected_revision: rev,
            access_level: AccessLevel::L3,
        })
        .await
        .unwrap();
    p.register_mcp_operation(
        company,
        actor,
        McpOperationWrite {
            connection: mcp.id,
            catalog_revision: mcp.revision,
            expected_version: None,
            operation: McpOperation::review(
                company,
                &discovered_tool,
                ActionEffect::Read,
                false,
                1,
            )
            .unwrap(),
        },
    )
    .await
    .unwrap();

    // Execute `read_unit_blueprint` on child unit `billing`.
    let llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "billing"})),
        LlmTurn::text("\"read\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm.base_url);
    let outcome = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(matches!(outcome, WorkflowHandlerOutcome::Completed(_)));
    let list = receipts(&setup).await;
    let payload = &list[0];
    let serialized = payload.to_string();
    assert!(!serialized.contains(secret_token), "HTTP secret leaked!");
    assert!(!serialized.contains(mcp_secret), "MCP secret leaked!");
    assert!(
        !serialized.contains("enc:v2:"),
        "ciphertext envelope leaked!"
    );

    let http_conns = payload["available"]["http_connections"].as_array().unwrap();
    let entry = http_conns
        .iter()
        .find(|item| item["slug"] == "stripe-eu")
        .expect("stripe-eu present in available.http_connections");
    assert!(!http_conns.iter().any(|item| item["slug"] == "disabled-api"));
    assert!(!http_conns.iter().any(|item| item["slug"] == "legal-api"));
    assert_eq!(entry["origin"], "https://eu.stripe.test");
    assert_eq!(entry["access_level"], 2);
    let ops = entry["operations"].as_array().unwrap();
    assert_eq!(ops.len(), 1, "revoked operation must be excluded: {ops:?}");
    assert_eq!(ops[0]["name"], "invoices.get");
    let summary = ops[0]["summary"].as_str().unwrap();
    assert!(summary.contains("invoice_id*"), "{summary}");

    let mcp_conns = payload["available"]["mcp_connections"].as_array().unwrap();
    assert_eq!(mcp_conns.len(), 1, "{mcp_conns:?}");
    assert_eq!(mcp_conns[0]["slug"], "hubspot");
    assert_eq!(mcp_conns[0]["access_level"], 3);
    let mcp_ops = mcp_conns[0]["operations"].as_array().unwrap();
    assert_eq!(mcp_ops.len(), 1, "{mcp_ops:?}");
    assert_eq!(mcp_ops[0]["name"], "contacts.lookup");
    let mcp_summary = mcp_ops[0]["summary"].as_str().unwrap();
    assert!(
        mcp_summary.contains("Look up a CRM contact") && mcp_summary.contains("email*"),
        "{mcp_summary}"
    );
    llm.finish().await.unwrap();

    // Truncation bound: MAX_AVAILABLE_ENTRIES + 1 enabled HTTP connections truncates cleanly.
    let setup2 = Box::pin(builder_setup()).await;
    let p2 = &setup2.fixture.persistence;
    let company2 = setup2.fixture.target.company;
    let child2 = DepartmentId::new(p2.test_unit(company2.as_uuid(), "bulk").await);
    for i in 0..crate::application::workflow::provisioning::blueprint::MAX_AVAILABLE_ENTRIES {
        sqlx::query(
            "INSERT INTO workflow_http_connections(company_id,id,slug,origin,enabled,bearer,unit_id) \
             VALUES($1,$2,$3,$4,true,false,$5)",
        )
        .bind(company2.as_uuid())
        .bind(Uuid::new_v4())
        .bind(format!("bulk-http-{i:03}"))
        .bind(format!("https://bulk-{i}.example.test"))
        .bind(child2.as_uuid())
        .execute(p2.pool())
        .await
        .unwrap();
    }
    let llm2 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": "bulk"})),
        LlmTurn::text("\"read-bulk\""),
    ])
    .await;
    register_scripted_agent_base_url(setup2.agent, &llm2.base_url);
    let outcome2 = Box::pin(runtime(&setup2).execute(&kind(), &setup2.claim)).await;
    assert!(matches!(outcome2, WorkflowHandlerOutcome::Completed(_)));
    let list2 = receipts(&setup2).await;
    let available = &list2[0]["available"];
    assert_eq!(
        available["http_connections"].as_array().unwrap().len(),
        crate::application::workflow::provisioning::blueprint::MAX_AVAILABLE_ENTRIES
    );
    assert!(
        available["truncated"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "http_connections"),
        "{:?}",
        available["truncated"]
    );
    llm2.finish().await.unwrap();
}

#[tokio::test]
async fn company_agent_procedures_toggle_read_unit_blueprint_reflects_live_value() {
    use crate::use_cases::company::{CompanyPersistence, CompanyUseCases, CompanyWrite};

    let set_toggle =
        |p: Arc<PostgresPersistence>, company_id: Uuid, owner_id: Uuid, allow: bool| async move {
            let companies = CompanyUseCases::new(p.clone());
            let stored = CompanyPersistence::get_by_id(p.as_ref(), company_id)
                .await
                .unwrap()
                .unwrap();
            companies
                .update_company_for_user(
                    owner_id,
                    company_id,
                    CompanyWrite {
                        name: stored.name,
                        slug: stored.slug.to_string(),
                        channel_defaults: stored.channel_defaults,
                        allow_agent_procedures: allow,
                        avatar_url: stored.avatar_url,
                    },
                )
                .await
                .expect("owner updates allow_agent_procedures");
        };

    // 1. Default off: read_unit_blueprint reports capabilities.allow_agent_procedures = false.
    let setup1 = Box::pin(builder_setup()).await;
    let (_root1, root_slug1) = root(&setup1).await;
    let llm1 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug1})),
        LlmTurn::text("\"read-off\""),
    ])
    .await;
    register_scripted_agent_base_url(setup1.agent, &llm1.base_url);
    let outcome1 = Box::pin(runtime(&setup1).execute(&kind(), &setup1.claim)).await;
    assert!(matches!(outcome1, WorkflowHandlerOutcome::Completed(_)));
    let list1 = receipts(&setup1).await;
    assert_eq!(
        list1[0]["available"]["capabilities"]["allow_agent_procedures"],
        json!(false)
    );
    assert!(list1[0]["available"]["http_connections"].is_array());
    assert!(list1[0]["available"]["mcp_connections"].is_array());
    llm1.finish().await.unwrap();

    // 2. Owner enables toggle -> read_unit_blueprint immediately reports true.
    let setup2 = Box::pin(builder_setup()).await;
    let (_root2, root_slug2) = root(&setup2).await;
    set_toggle(
        Arc::new(setup2.fixture.persistence.clone()),
        setup2.fixture.target.company.as_uuid(),
        setup2.fixture.target.actor.user_id(),
        true,
    )
    .await;
    let llm2 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug2})),
        LlmTurn::text("\"read-on\""),
    ])
    .await;
    register_scripted_agent_base_url(setup2.agent, &llm2.base_url);
    let outcome2 = Box::pin(runtime(&setup2).execute(&kind(), &setup2.claim)).await;
    assert!(matches!(outcome2, WorkflowHandlerOutcome::Completed(_)));
    let list2 = receipts(&setup2).await;
    assert_eq!(
        list2[0]["available"]["capabilities"]["allow_agent_procedures"],
        json!(true)
    );
    llm2.finish().await.unwrap();

    // 3. Owner enables then disables toggle -> read_unit_blueprint immediately reports false again.
    let setup3 = Box::pin(builder_setup()).await;
    let (_root3, root_slug3) = root(&setup3).await;
    let p3 = Arc::new(setup3.fixture.persistence.clone());
    let c3 = setup3.fixture.target.company.as_uuid();
    let o3 = setup3.fixture.target.actor.user_id();
    set_toggle(p3.clone(), c3, o3, true).await;
    set_toggle(p3, c3, o3, false).await;
    let llm3 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug3})),
        LlmTurn::text("\"read-off-again\""),
    ])
    .await;
    register_scripted_agent_base_url(setup3.agent, &llm3.base_url);
    let outcome3 = Box::pin(runtime(&setup3).execute(&kind(), &setup3.claim)).await;
    assert!(matches!(outcome3, WorkflowHandlerOutcome::Completed(_)));
    let list3 = receipts(&setup3).await;
    assert_eq!(
        list3[0]["available"]["capabilities"]["allow_agent_procedures"],
        json!(false)
    );
    llm3.finish().await.unwrap();
}

#[tokio::test]
async fn builder_authored_procedure_runtime_reads_grammar_fixes_compile_and_executes() {
    use crate::adapters::persistence::workflow::native_mcp_remote_fixture::{
        Call as McpCall, guarded_client as mcp_guarded_client, mcp_server,
    };
    use crate::adapters::workflow_mcp::McpRuntime;
    use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
    use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
    use crate::application::workflow::http::{
        HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
    };
    use crate::application::workflow::lease::ClaimedWorkflow;
    use crate::application::workflow::lifecycle::{
        BindingService, BindingTarget, SetBindingActivity,
    };
    use crate::application::workflow::mcp::{McpOperation, McpOperationWrite, McpOperations};
    use crate::application::workflow::polling::{
        PollCandidate, PollPolicy, PollWork, WorkflowPolling,
    };
    use crate::application::workflow::publication::ToolSnapshot;
    use crate::application::workflow::registry::ToolContract;
    use crate::application::workflow::worker::{WorkflowHandler, WorkflowWorker};
    use crate::application::workflow::{
        AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey, LifecycleAuthorizer,
        RelatedAssociation, RelatedChannelId, WorkflowService,
    };
    use crate::domain::entities::correlation::CorrelationId;
    use crate::domain::workflow::{
        BindingStateRevision, ExecutionId, RunId, TriggerId, TriggerRef, TriggerSource, TypeName,
        WorkflowBindingId,
    };
    use crate::entities::mcp::{McpAuth, McpDiscoveredTool};
    use crate::entities::value_objects::HttpConnectionSlug;
    use crate::use_cases::company::{CompanyPersistence, CompanyUseCases, CompanyWrite};
    use crate::use_cases::mcp::{McpConnectionWrite, McpCredentialPersistence, McpPersistence};
    use secrecy::SecretString;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn http_op(company: CompanyId) -> HttpOperation {
        HttpOperation {
            tool: ToolSnapshot {
                workflow: None,
                company_id: company,
                contract: ToolContract {
                    name: TypeName::parse("http.request").unwrap(),
                    connection: None,
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "method": {"type": "string"},
                            "path": {"type": "string"},
                            "headers": {"type": "object"},
                            "body": true
                        },
                        "required": ["method", "path"],
                        "additionalProperties": false
                    }),
                    output_schema: crate::application::workflow::registry::http_result_schema(
                        json!(true),
                    ),
                },
                policy: ApprovedActionPolicy {
                    capability: TypeName::parse("http.request").unwrap(),
                    policy_revision: 1,
                    effect: ActionEffect::Write,
                    recovery: ActionRecovery::Reconcile,
                },
            },
            approval_required: false,
        }
    }

    let discovered = McpDiscoveredTool {
        name: "lookup_customer".to_string().try_into().unwrap(),
        description: "Lookup CRM".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"customer_id": {"type": "string", "maxLength": 64}},
            "required": ["customer_id"],
            "additionalProperties": false
        }),
        output_schema: Some(json!({
            "type": "object",
            "properties": {"name": {"type": "string"}, "tier": {"type": "integer"}},
            "required": ["name"],
            "additionalProperties": false
        })),
    };

    let setup = Box::pin(builder_setup()).await;
    let p = Arc::new(setup.fixture.persistence.clone());
    let company = setup.fixture.target.company;
    let owner = setup.fixture.target.actor;
    let (root_id, root_slug) = root(&setup).await;

    // Enable allow_agent_procedures on the company.
    let companies = CompanyUseCases::new(p.clone());
    let stored = CompanyPersistence::get_by_id(p.as_ref(), company.as_uuid())
        .await
        .unwrap()
        .unwrap();
    companies
        .update_company_for_user(
            owner.user_id(),
            company.as_uuid(),
            CompanyWrite {
                name: stored.name,
                slug: stored.slug.to_string(),
                channel_defaults: stored.channel_defaults,
                allow_agent_procedures: true,
                avatar_url: stored.avatar_url,
            },
        )
        .await
        .unwrap();

    // Local HTTP & MCP servers + registered operations.
    let http_hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&http_hits);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http_origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let counter = Arc::clone(&counter);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                counter.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"ok":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    let http_conn = p
        .create_http(
            company,
            owner,
            Some(root_id),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::from("stripe-eu"),
                origin: HttpOrigin::parse(&http_origin).unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let http_conn = p
        .replace_http_secret(
            company,
            owner,
            http_conn.id,
            http_conn.revision,
            Some(SecretString::from("rt-http-secret")),
        )
        .await
        .unwrap();
    p.register_http_operation(
        company,
        owner,
        http_conn.id,
        http_conn.revision,
        http_op(company),
    )
    .await
    .unwrap();

    let mcp = mcp_server(McpCall::Json).await;
    let mcp_conn = p
        .create_mcp_connection(
            company.as_uuid(),
            root_id.as_uuid(),
            McpConnectionWrite {
                slug: "hubspot".into(),
                endpoint: mcp.url.clone().try_into().unwrap(),
                enabled: true,
                auth: McpAuth::Bearer,
                discovered_tools: vec![discovered.clone()],
                tool_grants: vec!["lookup_customer".to_string().try_into().unwrap()],
            },
        )
        .await
        .unwrap();
    let mcp_rev = p
        .replace_mcp_token(
            company.as_uuid(),
            root_id.as_uuid(),
            mcp_conn.id,
            mcp_conn.revision,
            Some(SecretString::from("rt-mcp-secret")),
        )
        .await
        .unwrap();
    let mcp_op = McpOperation::review(company, &discovered, ActionEffect::Read, false, 1).unwrap();
    p.register_mcp_operation(
        company,
        owner,
        McpOperationWrite {
            connection: mcp_conn.id,
            catalog_revision: mcp_rev,
            expected_version: None,
            operation: mcp_op,
        },
    )
    .await
    .unwrap();

    let proc_id = Uuid::new_v4();
    let bad_source = format!(
        "format_version: 1\nworkflow_id: \"{proc_id}\"\ninput_schema: {{type: object}}\n\
         parameter_schema: {{type: object, additionalProperties: false}}\noutput_schema: {{type: object}}\n\
         resources: []\nentry: bad\nsteps:\n  bad:\n    type: local_agent.run\n    with:\n      \
         profile_id: {{literal: \"00000000-0000-0000-0000-000000000006\"}}\n      \
         prompt: {{literal: \"hi\"}}\n    routes: {{success: $end}}\n\
         limits: {{max_steps: 10, max_context_bytes: 32768}}\n"
    );
    let good_source = format!(
        "format_version: 1\nworkflow_id: \"{proc_id}\"\ninput_schema:\n  type: object\n  properties:\n    \
         message: {{type: string}}\n    source_message: {{type: string, maxLength: 128}}\n    \
         subject: {{type: string, maxLength: 998}}\n    sender: {{type: string, maxLength: 320}}\n  \
         additionalProperties: false\nparameter_schema: {{type: object, additionalProperties: false}}\n\
         output_schema: {{type: object}}\nresources:\n  - slot: billing\n    kind: http\n  \
         - slot: crm\n    kind: mcp\nentry: call_http\nsteps:\n  call_http:\n    type: http.request\n    \
         with:\n      connection: {{literal: billing}}\n      method: {{literal: POST}}\n      \
         path: {{literal: /charge}}\n      body: {{literal: {{ok: true}}}}\n    routes: {{success: call_mcp}}\n  \
         call_mcp:\n    type: mcp.call\n    with:\n      connection: {{literal: crm}}\n      \
         tool: {{literal: lookup_customer}}\n      arguments: {{literal: {{customer_id: cust-1}}}}\n    \
         routes: {{success: $end}}\nlimits: {{max_steps: 20, max_context_bytes: 32768}}\n"
    );

    let bad_doc = json!({
        "format_version": 1,
        "unit": {
            "slug": root_slug,
            "procedures": [{"id": proc_id, "title": "Bad Proc", "source": bad_source}]
        }
    });
    let good_doc = json!({
        "format_version": 1,
        "unit": {
            "slug": root_slug,
            "procedures": [{
                "id": proc_id,
                "title": "Invoice Sync",
                "source": good_source,
                "operations": [
                    {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}},
                    {"slot": "crm", "mcp": {"connection": "hubspot", "operation": "lookup_customer"}}
                ]
            }],
            "desks": [{
                "slug": "invoice-desk",
                "name": "Invoice Desk",
                "bindings": [{
                    "procedure": {"id": proc_id},
                    "resources": {"billing": {"http": "stripe-eu"}, "crm": {"mcp": "hubspot"}}
                }]
            }]
        }
    });

    // Turn 1: Builder reads unit blueprint, tries bad YAML (refused), fixes YAML (plans cleanly),
    // and then we compute the exact plan_digest to propose `apply_blueprint`.
    let llm1 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug})),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": root_slug, "document": bad_doc}),
        ),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": root_slug, "document": good_doc}),
        ),
        LlmTurn::text("\"planned\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm1.base_url);
    let outcome1 = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(matches!(outcome1, WorkflowHandlerOutcome::Completed(_)));
    let list1 = receipts(&setup).await;
    assert_eq!(list1.len(), 3);
    // Check read_unit_blueprint workflow_grammar & size cap.
    let read_bytes = serde_json::to_vec(&list1[0]).unwrap().len();
    assert!(
        read_bytes
            <= crate::application::workflow::provisioning::blueprint::MAX_BLUEPRINT_RESULT_BYTES,
        "read result exceeded 63 KiB: {read_bytes}"
    );
    let grammar = &list1[0]["available"]["workflow_grammar"];
    assert_eq!(grammar["format_version"], json!(1));
    let allowed: Vec<&str> = grammar["allowed_step_types"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(!allowed.contains(&"local_agent.run"));
    assert!(allowed.contains(&"http.request"));
    assert!(allowed.contains(&"mcp.call"));
    let http_grammar = grammar["step_inputs"]["http.request"].as_str().unwrap();
    assert!(
        http_grammar.contains("method:")
            && http_grammar.contains("path:")
            && !http_grammar.contains("operation:"),
        "http.request grammar must match compiler contract: {http_grammar}"
    );
    let agent_grammar = grammar["step_inputs"]["agent.run"].as_str().unwrap();
    assert!(
        agent_grammar.contains("context:")
            && agent_grammar.contains("output_schema:")
            && !agent_grammar.contains("prompt:"),
        "agent.run grammar must match compiler contract: {agent_grammar}"
    );
    let choices_grammar = grammar["routes"]["choices"].as_str().unwrap();
    assert!(
        choices_grammar.contains("{choices: {<choice>:") && !choices_grammar.contains("[{when:"),
        "routes.choices grammar must be a map, not an array: {choices_grammar}"
    );
    // Bad plan refused with agent-blueprint reason.
    assert!(
        list1[1]["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["message"]
                .as_str()
                .unwrap_or_default()
                .contains("not available to an agent's blueprint")),
        "{:?}",
        list1[1]
    );
    // Good plan produced plan_digest with 0 refusals.
    let plan_digest = list1[2]["plan_digest"]
        .as_str()
        .expect("clean plan digest")
        .to_owned();
    assert_eq!(list1[2]["refusals"], json!([]));
    llm1.finish().await.unwrap();

    // Turn 2: Fresh Builder run calls apply_blueprint -> parks -> owner approves -> applies paused!
    let setup2 = Box::pin(builder_setup()).await;
    let p2 = Arc::new(setup2.fixture.persistence.clone());
    let c2 = setup2.fixture.target.company;
    let o2 = setup2.fixture.target.actor;
    let (root2, root_slug2) = root(&setup2).await;
    let companies2 = CompanyUseCases::new(p2.clone());
    let stored2 = CompanyPersistence::get_by_id(p2.as_ref(), c2.as_uuid())
        .await
        .unwrap()
        .unwrap();
    companies2
        .update_company_for_user(
            o2.user_id(),
            c2.as_uuid(),
            CompanyWrite {
                name: stored2.name,
                slug: stored2.slug.to_string(),
                channel_defaults: stored2.channel_defaults,
                allow_agent_procedures: true,
                avatar_url: stored2.avatar_url,
            },
        )
        .await
        .unwrap();
    let http_conn2 = p2
        .create_http(
            c2,
            o2,
            Some(root2),
            HttpConnectionWrite {
                slug: HttpConnectionSlug::from("stripe-eu"),
                origin: HttpOrigin::parse(&http_origin).unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let http_conn2 = p2
        .replace_http_secret(
            c2,
            o2,
            http_conn2.id,
            http_conn2.revision,
            Some(SecretString::from("rt-http-secret-2")),
        )
        .await
        .unwrap();
    p2.register_http_operation(c2, o2, http_conn2.id, http_conn2.revision, http_op(c2))
        .await
        .unwrap();
    let mcp_conn2 = p2
        .create_mcp_connection(
            c2.as_uuid(),
            root2.as_uuid(),
            McpConnectionWrite {
                slug: "hubspot".into(),
                endpoint: mcp.url.clone().try_into().unwrap(),
                enabled: true,
                auth: McpAuth::Bearer,
                discovered_tools: vec![discovered.clone()],
                tool_grants: vec!["lookup_customer".to_string().try_into().unwrap()],
            },
        )
        .await
        .unwrap();
    let mcp_rev2 = p2
        .replace_mcp_token(
            c2.as_uuid(),
            root2.as_uuid(),
            mcp_conn2.id,
            mcp_conn2.revision,
            Some(SecretString::from("rt-mcp-secret-2")),
        )
        .await
        .unwrap();
    let mcp_op2 = McpOperation::review(c2, &discovered, ActionEffect::Read, false, 1).unwrap();
    p2.register_mcp_operation(
        c2,
        o2,
        McpOperationWrite {
            connection: mcp_conn2.id,
            catalog_revision: mcp_rev2,
            expected_version: None,
            operation: mcp_op2,
        },
    )
    .await
    .unwrap();

    let doc2 = json!({
        "format_version": 1,
        "unit": {
            "slug": root_slug2,
            "procedures": [{
                "id": proc_id,
                "title": "Invoice Sync",
                "source": good_source,
                "operations": [
                    {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}},
                    {"slot": "crm", "mcp": {"connection": "hubspot", "operation": "lookup_customer"}}
                ]
            }],
            "desks": [{
                "slug": "invoice-desk",
                "name": "Invoice Desk",
                "bindings": [{
                    "procedure": {"id": proc_id},
                    "resources": {"billing": {"http": "stripe-eu"}, "crm": {"mcp": "hubspot"}}
                }]
            }]
        }
    });
    // Compute exact plan_digest for setup2 by running plan_blueprint first, then apply_blueprint.
    let parsed2 = crate::application::blueprint::parse::parse(
        &serde_json::to_vec(&doc2).unwrap(),
        Encoding::Json,
    )
    .unwrap();
    let mut conn2 = p2.pool().acquire().await.unwrap();
    let templates2 = crate::adapters::persistence::test_support::provisioning_templates();
    let scope2 = crate::adapters::persistence::blueprint_plan::Scope {
        company: c2.as_uuid(),
        target: root2,
        actor: o2.user_id(),
        catalogue: templates2.catalogue(),
        refused_kinds: templates2.refused_kinds(),
        agent_origin: true,
        setup: false,
    };
    let inputs2 = crate::adapters::persistence::blueprint_plan::read(
        &mut conn2,
        &scope2,
        &crate::application::blueprint::plan::names(&parsed2),
    )
    .await
    .unwrap();
    let agent_principal2: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND kind = 'agent' AND agent_id = $2",
    )
    .bind(c2.as_uuid())
    .bind(setup2.agent)
    .fetch_one(p2.pool())
    .await
    .unwrap();
    let digest2 = crate::application::blueprint::plan::plan(
        &parsed2,
        &inputs2,
        &crate::application::blueprint::operation::Origin::Agent {
            own_unit: root2,
            selected_agents: vec![crate::application::blueprint::operation::AgentKey {
                agent: crate::entities::agent_capability::AgentId::new(setup2.agent),
                principal: crate::entities::transport::PrincipalId::new(agent_principal2),
            }],
        },
        templates2.catalogue(),
    )
    .unwrap()
    .unwrap()
    .plan_digest;
    let _ = plan_digest;

    let llm2 = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": root_slug2, "document": doc2, "plan_digest": digest2}),
        ),
        LlmTurn::text("\"applied paused\""),
    ])
    .await;
    register_scripted_agent_base_url(setup2.agent, &llm2.base_url);
    let parked = Box::pin(runtime(&setup2).execute(&kind(), &setup2.claim)).await;
    assert!(matches!(parked, WorkflowHandlerOutcome::Suspended(_)));
    settle_open(&setup2, "approve-builder-proc", "approve", "looks good").await;
    let claim2 = reclaim(&setup2).await;
    let done = Box::pin(runtime(&setup2).execute(&kind(), &claim2)).await;
    assert!(matches!(done, WorkflowHandlerOutcome::Completed(_)));
    llm2.finish().await.unwrap();

    // Verify procedure is published and its new desk binding starts PAUSED.
    let (desk_id, binding_id, active_flag, state_rev): (Uuid, Uuid, bool, i64) = sqlx::query_as(
        "SELECT binding.channel_id, binding.id, binding.active, binding.state_revision \
         FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         WHERE binding.company_id = $1 AND address.slug = 'invoice-desk'",
    )
    .bind(c2.as_uuid())
    .fetch_one(p2.pool())
    .await
    .unwrap();
    assert!(!active_flag, "binding must be paused after approval");

    // Desk manager activates the binding, then an inbound message runs the procedure end to end!
    let bindings = BindingService::new(
        LifecycleAuthorizer::new(
            p2.as_ref().clone(),
            p2.as_ref().clone(),
            p2.as_ref().clone(),
        ),
        p2.as_ref().clone(),
        p2.as_ref().clone(),
        p2.as_ref().clone(),
    );
    bindings
        .activate(SetBindingActivity {
            target: BindingTarget {
                company: c2,
                actor: o2,
                binding: WorkflowBindingId::new(binding_id),
            },
            expected: BindingStateRevision::new(state_rev as u64).unwrap(),
        })
        .await
        .expect("desk manager activates binding");

    let service = WorkflowService::new(
        p2.as_ref().clone(),
        p2.as_ref().clone(),
        p2.as_ref().clone(),
        p2.as_ref().clone(),
        LifecycleAuthorizer::new(
            p2.as_ref().clone(),
            p2.as_ref().clone(),
            p2.as_ref().clone(),
        ),
    );
    let admitted = service
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: c2,
            actor: o2,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk_id)),
            trigger: TriggerRef::new(c2, TriggerId::new(Uuid::new_v4()), TriggerSource::Manual)
                .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: WorkflowBindingId::new(binding_id),
            idempotency_key: IdempotencyKey::parse("rt-exec-1").unwrap(),
            input: json!({
                "message": "sync invoice",
                "source_message": Uuid::new_v4().to_string(),
                "subject": "Sync",
                "sender": "owner@example.test"
            }),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let AdmissionResult::Created(run_id) = admitted else {
        panic!("expected Created, got {admitted:?}");
    };
    struct Combined {
        http: HttpRuntime,
        mcp: McpRuntime,
    }
    #[async_trait::async_trait]
    impl WorkflowHandler for Combined {
        fn supports(&self, k: &WorkflowStepKind) -> bool {
            self.http.supports(k) || self.mcp.supports(k)
        }
        async fn execute(
            &self,
            k: &WorkflowStepKind,
            c: &ClaimedWorkflow,
        ) -> WorkflowHandlerOutcome {
            if self.http.supports(k) {
                self.http.execute(k, c).await
            } else {
                self.mcp.execute(k, c).await
            }
        }
    }
    let handler = Combined {
        http: HttpRuntime::new(
            p2.as_ref().clone(),
            HttpDestinationPolicy::new([http_origin]).unwrap(),
            lease(),
        ),
        mcp: McpRuntime::new(p2.as_ref().clone(), mcp_guarded_client(&mcp.url), lease()),
    };
    let worker = WorkflowWorker {
        port: p2.as_ref(),
        handler: &handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = tokio_util::sync::CancellationToken::new();
    for _ in 0..25 {
        let state: String =
            sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
                .bind(c2.as_uuid())
                .bind(run_id.as_uuid())
                .fetch_one(p2.pool())
                .await
                .unwrap();
        if state == "succeeded" {
            break;
        }
        assert_ne!(state, "failed");
        let polled = p2.poll_work(None, 32).await.unwrap();
        if let Some(candidate) = polled
            .candidates
            .into_iter()
            .find(|c| c.scope.run == run_id)
        {
            worker.process(candidate, &shutdown).await.unwrap();
        } else {
            let jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
                "SELECT execution.id, job.id \
                 FROM workflow_executions AS execution \
                 JOIN background_tasks AS job ON job.workflow_execution_id = execution.id \
                 WHERE execution.run_id = $1 AND job.status = 'pending'",
            )
            .bind(run_id.as_uuid())
            .fetch_all(p2.pool())
            .await
            .unwrap();
            if let Some((exec_id, job_id)) = jobs.into_iter().next() {
                worker
                    .process(
                        PollCandidate {
                            scope: ActivationRequest {
                                company: c2,
                                run: RunId::new(run_id.as_uuid()),
                                execution: ExecutionId::new(exec_id),
                                job: WorkflowJobId(job_id),
                            },
                            work: PollWork::Job,
                        },
                        &shutdown,
                    )
                    .await
                    .unwrap();
            }
        }
    }
    let final_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(c2.as_uuid())
            .bind(run_id.as_uuid())
            .fetch_one(p2.pool())
            .await
            .unwrap();
    assert_eq!(final_state, "succeeded");
    assert_eq!(http_hits.load(Ordering::SeqCst), 1);
    assert_eq!(mcp.calls(), 1);
}

/// Batch 03B integrated E2E (`builder_procedure_e2e_`): full lifecycle in one company from
/// default-off refusal -> owner enables toggle -> Builder proposes slot-based HTTP+MCP procedure
/// bound to `billing-eu` (`stripe-eu`) & `billing-us` (`stripe-us`) with `active` unstated ->
/// decision page renders full YAML, audit callouts, and paused notice -> approval publishes
/// paused bindings (0 runs/hits) -> manager activates `billing-eu` -> live execution hits
/// `stripe-eu` & `hubspot` (0 hits `stripe-us`), export->re-plan yields 0 ops -> Builder proposes
/// update -> decision page renders diff & `Live desk billing-eu switches from version 1` ->
/// approval updates `billing-eu` to v2 while `billing-us` stays paused -> rejected proposal
/// publishes nothing, returns feedback to Builder, and revised proposal with same id plans as
/// `update_procedure` -> owner turns toggle back off -> `billing-eu` keeps running while new
/// agent procedure proposals are refused again.
#[tokio::test]
async fn builder_procedure_e2e_full_lifecycle_from_default_off_through_update_rejection_and_toggle_off()
 {
    use crate::adapters::http::pages::workflow_decision_section;
    use crate::adapters::persistence::workflow::native_mcp_remote_fixture::{
        Call as McpCall, guarded_client as mcp_guarded_client, mcp_server,
    };
    use crate::adapters::workflow_mcp::McpRuntime;
    use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
    use crate::application::workflow::activation::{ActivationRequest, WorkflowJobId};
    use crate::application::workflow::completion::WorkflowCompletion;
    use crate::application::workflow::decisions::{DecisionId, WorkflowDecisions};
    use crate::application::workflow::http::{
        HttpConnectionWrite, HttpConnections, HttpOperation, HttpOrigin,
    };
    use crate::application::workflow::lease::{ClaimedWorkflow, FencedWorkflowResult};
    use crate::application::workflow::lifecycle::{
        BindingService, BindingTarget, SetBindingActivity,
    };
    use crate::application::workflow::mcp::{McpOperation, McpOperationWrite, McpOperations};
    use crate::application::workflow::polling::{
        PollCandidate, PollPolicy, PollWork, WorkflowPolling,
    };
    use crate::application::workflow::publication::ToolSnapshot;
    use crate::application::workflow::registry::ToolContract;
    use crate::application::workflow::worker::{WorkflowHandler, WorkflowWorker};
    use crate::application::workflow::{
        AdmissionResult, AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey, LifecycleAuthorizer,
        RelatedAssociation, RelatedChannelId, WorkflowService,
    };
    use crate::domain::entities::correlation::CorrelationId;
    use crate::domain::workflow::{
        BindingStateRevision, ExecutionId, RunId, TriggerId, TriggerRef, TriggerSource, TypeName,
        WorkflowBindingId,
    };
    use crate::entities::agent_capability::AgentId;
    use crate::entities::mcp::{McpAuth, McpDiscoveredTool};
    use crate::entities::value_objects::HttpConnectionSlug;
    use crate::use_cases::company::{CompanyPersistence, CompanyUseCases, CompanyWrite};
    use crate::use_cases::mcp::{McpConnectionWrite, McpCredentialPersistence, McpPersistence};
    use secrecy::SecretString;
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn start_recording_http() -> (String, Arc<AtomicUsize>, Arc<Mutex<Vec<String>>>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let paths = Arc::new(Mutex::new(Vec::<String>::new()));
        let counter = Arc::clone(&hits);
        let log = Arc::clone(&paths);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let counter = Arc::clone(&counter);
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if let Some(first_line) = req.lines().next() {
                        log.lock().unwrap().push(first_line.to_owned());
                    }
                    counter.fetch_add(1, Ordering::SeqCst);
                    let body = r#"{"ok":true}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        (origin, hits, paths)
    }

    fn http_op(company: CompanyId) -> HttpOperation {
        HttpOperation {
            tool: ToolSnapshot {
                workflow: None,
                company_id: company,
                contract: ToolContract {
                    name: TypeName::parse("http.request").unwrap(),
                    connection: None,
                    input_schema: json!({
                        "type": "object",
                        "properties": {
                            "method": {"type": "string"},
                            "path": {"type": "string"},
                            "headers": {"type": "object"},
                            "body": true
                        },
                        "required": ["method", "path"],
                        "additionalProperties": false
                    }),
                    output_schema: crate::application::workflow::registry::http_result_schema(
                        json!(true),
                    ),
                },
                policy: ApprovedActionPolicy {
                    capability: TypeName::parse("http.request").unwrap(),
                    policy_revision: 1,
                    effect: ActionEffect::Write,
                    recovery: ActionRecovery::Reconcile,
                },
            },
            approval_required: false,
        }
    }

    async fn set_toggle(
        p: &Arc<PostgresPersistence>,
        company: CompanyId,
        owner: WorkflowActor,
        allow: bool,
    ) {
        let companies = CompanyUseCases::new(p.clone());
        let stored = CompanyPersistence::get_by_id(p.as_ref(), company.as_uuid())
            .await
            .unwrap()
            .unwrap();
        companies
            .update_company_for_user(
                owner.user_id(),
                company.as_uuid(),
                CompanyWrite {
                    name: stored.name,
                    slug: stored.slug.to_string(),
                    channel_defaults: stored.channel_defaults,
                    allow_agent_procedures: allow,
                    avatar_url: stored.avatar_url,
                },
            )
            .await
            .unwrap();
    }

    async fn agent_plan_digest(setup: &AgentSetup, target: DepartmentId, doc: &Value) -> String {
        let p = &setup.fixture.persistence;
        let company = setup.fixture.target.company;
        let owner = setup.fixture.target.actor;
        let (root_id, _) = root(setup).await;
        let parsed = crate::application::blueprint::parse::parse(
            &serde_json::to_vec(doc).unwrap(),
            Encoding::Json,
        )
        .unwrap();
        let mut conn = p.pool().acquire().await.unwrap();
        let templates = crate::adapters::persistence::test_support::provisioning_templates();
        let scope = crate::adapters::persistence::blueprint_plan::Scope {
            company: company.as_uuid(),
            target,
            actor: owner.user_id(),
            catalogue: templates.catalogue(),
            refused_kinds: templates.refused_kinds(),
            agent_origin: true,
            setup: false,
        };
        let inputs = crate::adapters::persistence::blueprint_plan::read(
            &mut conn,
            &scope,
            &crate::application::blueprint::plan::names(&parsed),
        )
        .await
        .unwrap();
        let agent_principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id = $1 AND kind = 'agent' AND agent_id = $2",
        )
        .bind(company.as_uuid())
        .bind(setup.agent)
        .fetch_one(p.pool())
        .await
        .unwrap();
        crate::application::blueprint::plan::plan(
            &parsed,
            &inputs,
            &crate::application::blueprint::operation::Origin::Agent {
                own_unit: root_id,
                selected_agents: vec![crate::application::blueprint::operation::AgentKey {
                    agent: AgentId::new(setup.agent),
                    principal: crate::entities::transport::PrincipalId::new(agent_principal),
                }],
            },
            templates.catalogue(),
        )
        .unwrap()
        .unwrap()
        .plan_digest
    }

    async fn render_open_decision_html(setup: &AgentSetup) -> String {
        let p = &setup.fixture.persistence;
        let scope = setup.claim.fence.scope;
        let owner = setup.fixture.target.actor;
        let decision_id: Uuid = sqlx::query_scalar(
            "SELECT decision.id FROM workflow_decisions AS decision JOIN workflow_waits AS wait \
             ON wait.company_id=decision.company_id AND wait.id=decision.wait_id \
             WHERE decision.company_id=$1 AND decision.execution_id=$2 AND wait.state='waiting'",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.execution.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        let view = p
            .read_decision(scope.company, owner, DecisionId(decision_id))
            .await
            .unwrap();
        let review = review_as(setup, owner).await;
        assert!(review.approvable(), "review must be approvable: {review:?}");
        workflow_decision_section(&view, Some(&review), None, None, None)
    }

    struct Combined {
        http: HttpRuntime,
        mcp: McpRuntime,
    }
    #[async_trait::async_trait]
    impl WorkflowHandler for Combined {
        fn supports(&self, k: &WorkflowStepKind) -> bool {
            self.http.supports(k) || self.mcp.supports(k)
        }
        async fn execute(
            &self,
            k: &WorkflowStepKind,
            c: &ClaimedWorkflow,
        ) -> WorkflowHandlerOutcome {
            if self.http.supports(k) {
                self.http.execute(k, c).await
            } else {
                self.mcp.execute(k, c).await
            }
        }
    }

    async fn run_desk_if_active(
        p: &Arc<PostgresPersistence>,
        company: CompanyId,
        owner: WorkflowActor,
        desk_slug: &str,
        http_origins: &[String],
        mcp_url: &str,
        key: &str,
    ) -> usize {
        let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT binding.channel_id, binding.id \
             FROM workflow_bindings AS binding \
             JOIN addresses AS address \
               ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
              AND address.target_kind = 'desk' \
             WHERE binding.company_id = $1 AND address.slug = $2 AND binding.active",
        )
        .bind(company.as_uuid())
        .bind(desk_slug)
        .fetch_all(p.pool())
        .await
        .unwrap();
        if rows.is_empty() {
            return 0;
        }
        let service = WorkflowService::new(
            p.as_ref().clone(),
            p.as_ref().clone(),
            p.as_ref().clone(),
            p.as_ref().clone(),
            LifecycleAuthorizer::new(p.as_ref().clone(), p.as_ref().clone(), p.as_ref().clone()),
        );
        let handler = Combined {
            http: HttpRuntime::new(
                p.as_ref().clone(),
                HttpDestinationPolicy::new(http_origins.iter().cloned()).unwrap(),
                lease(),
            ),
            mcp: McpRuntime::new(p.as_ref().clone(), mcp_guarded_client(mcp_url), lease()),
        };
        let worker = WorkflowWorker {
            port: p.as_ref(),
            handler: &handler,
            notices: None,
            worker: WorkflowWorkerId(Uuid::new_v4()),
            lease: lease(),
            poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
            active_jobs: None,
            monitoring: None,
        };
        let shutdown = tokio_util::sync::CancellationToken::new();
        let mut ran = 0;
        for (desk_id, binding_id) in rows {
            let admitted = service
                .admit(AdmitWorkflowRequest {
                    selection: None,
                    history_session: None,
                    company_id: company,
                    actor: owner,
                    association: RelatedAssociation::Channel(RelatedChannelId::new(desk_id)),
                    trigger: TriggerRef::new(
                        company,
                        TriggerId::new(Uuid::new_v4()),
                        TriggerSource::Manual,
                    )
                    .unwrap(),
                    correlation_id: CorrelationId::new(),
                    binding_id: WorkflowBindingId::new(binding_id),
                    idempotency_key: IdempotencyKey::parse(key).unwrap(),
                    input: json!({
                        "message": "charge invoice",
                        "source_message": Uuid::new_v4().to_string(),
                        "subject": "Invoice",
                        "sender": "owner@example.test"
                    }),
                    rerun_of: None,
                    delivery_policy: DeliveryPolicy::Deliver,
                    expected_binding_revision: None,
                    admission_claim: None,
                })
                .await
                .unwrap();
            let AdmissionResult::Created(run_id) = admitted else {
                panic!("expected Created, got {admitted:?}");
            };
            let mut last_state = String::new();
            for _ in 0..25 {
                let state: String = sqlx::query_scalar(
                    "SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(run_id.as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap();
                last_state = state.clone();
                if state == "succeeded" {
                    ran += 1;
                    break;
                }
                assert_ne!(state, "failed", "run {run_id} failed on desk {desk_slug}");
                let jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
                    "SELECT execution.id, job.id \
                     FROM workflow_executions AS execution \
                     JOIN background_tasks AS job ON job.workflow_execution_id = execution.id \
                     WHERE execution.run_id = $1 AND job.status = 'pending'",
                )
                .bind(run_id.as_uuid())
                .fetch_all(p.pool())
                .await
                .unwrap();
                if let Some((exec_id, job_id)) = jobs.into_iter().next() {
                    worker
                        .process(
                            PollCandidate {
                                scope: ActivationRequest {
                                    company,
                                    run: RunId::new(run_id.as_uuid()),
                                    execution: ExecutionId::new(exec_id),
                                    job: WorkflowJobId(job_id),
                                },
                                work: PollWork::Job,
                            },
                            &shutdown,
                        )
                        .await
                        .unwrap();
                } else {
                    let polled = p.poll_work(None, 32).await.unwrap();
                    if let Some(candidate) = polled
                        .candidates
                        .into_iter()
                        .find(|c| c.scope.run == run_id)
                    {
                        worker.process(candidate, &shutdown).await.unwrap();
                    } else {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
            }
            assert_eq!(
                last_state, "succeeded",
                "run {run_id} on desk {desk_slug} ended in state {last_state}"
            );
        }
        ran
    }

    async fn complete_builder_turn(
        p: &PostgresPersistence,
        claim: &ClaimedWorkflow,
        outcome: WorkflowHandlerOutcome,
    ) {
        let output = outcome
            .completed_result()
            .expect("expected Builder turn to complete");
        p.complete_io(FencedWorkflowResult {
            fence: claim.fence,
            output,
            policy: lease(),
        })
        .await
        .unwrap();
    }

    let mut setup = Box::pin(builder_setup()).await;
    let p = Arc::new(setup.fixture.persistence.clone());
    let company = setup.fixture.target.company;
    let owner = setup.fixture.target.actor;
    let (root_id, root_slug) = root(&setup).await;
    let billing_id = child(&setup, "billing").await;
    let _support_id = child(&setup, "support").await;

    // Remember Builder's own binding so we can start fresh runs in the SAME company across stages.
    let builder_binding_id: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(setup.claim.fence.scope.run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let builder_target = BindingTarget {
        company,
        actor: owner,
        binding: WorkflowBindingId::new(builder_binding_id),
    };
    let builder_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND kind = 'agent' AND agent_id = $2",
    )
    .bind(company.as_uuid())
    .bind(setup.agent)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let builder_assoc = RelatedAssociation::Principal(
        crate::domain::entities::transport::PrincipalId::new(builder_principal),
    );

    // Set up two keyed HTTP connections (`stripe-eu`, `stripe-us`) + one ready MCP (`hubspot`).
    let (eu_origin, eu_hits, eu_paths) = start_recording_http().await;
    let (us_origin, us_hits, _us_paths) = start_recording_http().await;
    let mcp = mcp_server(McpCall::Json).await;
    for (slug, origin) in [("stripe-eu", &eu_origin), ("stripe-us", &us_origin)] {
        let conn = p
            .create_http(
                company,
                owner,
                Some(root_id),
                HttpConnectionWrite {
                    slug: HttpConnectionSlug::from(slug),
                    origin: HttpOrigin::parse(origin).unwrap(),
                    bearer: true,
                },
            )
            .await
            .unwrap();
        let conn = p
            .replace_http_secret(
                company,
                owner,
                conn.id,
                conn.revision,
                Some(SecretString::from(format!("e2e-secret-{slug}"))),
            )
            .await
            .unwrap();
        p.register_http_operation(company, owner, conn.id, conn.revision, http_op(company))
            .await
            .unwrap();
    }
    let discovered = McpDiscoveredTool {
        name: "lookup_customer".to_string().try_into().unwrap(),
        description: "Lookup CRM".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"customer_id": {"type": "string", "maxLength": 64}},
            "required": ["customer_id"],
            "additionalProperties": false
        }),
        output_schema: Some(json!({
            "type": "object",
            "properties": {"name": {"type": "string"}, "tier": {"type": "integer"}},
            "required": ["name"],
            "additionalProperties": false
        })),
    };
    let mcp_conn = p
        .create_mcp_connection(
            company.as_uuid(),
            root_id.as_uuid(),
            McpConnectionWrite {
                slug: "hubspot".into(),
                endpoint: mcp.url.clone().try_into().unwrap(),
                enabled: true,
                auth: McpAuth::Bearer,
                discovered_tools: vec![discovered.clone()],
                tool_grants: vec!["lookup_customer".to_string().try_into().unwrap()],
            },
        )
        .await
        .unwrap();
    let mcp_rev = p
        .replace_mcp_token(
            company.as_uuid(),
            root_id.as_uuid(),
            mcp_conn.id,
            mcp_conn.revision,
            Some(SecretString::from("e2e-mcp-secret")),
        )
        .await
        .unwrap();
    let mcp_op = McpOperation::review(company, &discovered, ActionEffect::Read, false, 1).unwrap();
    p.register_mcp_operation(
        company,
        owner,
        McpOperationWrite {
            connection: mcp_conn.id,
            catalog_revision: mcp_rev,
            expected_version: None,
            operation: mcp_op,
        },
    )
    .await
    .unwrap();

    let proc_id = Uuid::new_v4();
    let make_yaml = |path: &str| {
        format!(
            "format_version: 1\nworkflow_id: \"{proc_id}\"\ninput_schema:\n  type: object\n  properties:\n    \
             message: {{type: string}}\n    source_message: {{type: string, maxLength: 128}}\n    \
             subject: {{type: string, maxLength: 998}}\n    sender: {{type: string, maxLength: 320}}\n  \
             additionalProperties: false\nparameter_schema: {{type: object, additionalProperties: false}}\n\
             output_schema: {{type: object}}\nresources:\n  - slot: billing\n    kind: http\n  \
             - slot: crm\n    kind: mcp\nentry: call_http\nsteps:\n  call_http:\n    type: http.request\n    \
             with:\n      connection: {{literal: billing}}\n      method: {{literal: POST}}\n      \
             path: {{literal: {path}}}\n      body: {{literal: {{ok: true}}}}\n    routes: {{success: call_mcp}}\n  \
             call_mcp:\n    type: mcp.call\n    with:\n      connection: {{literal: crm}}\n      \
             tool: {{literal: lookup_customer}}\n      arguments: {{literal: {{customer_id: cust-1}}}}\n    \
             routes: {{success: $end}}\nlimits: {{max_steps: 20, max_context_bytes: 32768}}\n"
        )
    };
    let make_doc = |title: &str, path: &str| {
        json!({
            "format_version": 1,
            "unit": {
                "slug": "billing",
                "procedures": [{
                    "id": proc_id,
                    "title": title,
                    "source": make_yaml(path),
                    "operations": [
                        {"slot": "billing", "http": {"connection": "stripe-eu", "operation": "http.request"}},
                        {"slot": "crm", "mcp": {"connection": "hubspot", "operation": "lookup_customer"}}
                    ]
                }],
                "desks": [
                    {
                        "slug": "billing-eu",
                        "name": "Billing EU",
                        "bindings": [{
                            "procedure": {"id": proc_id},
                            "resources": {"billing": {"http": "stripe-eu"}, "crm": {"mcp": "hubspot"}}
                        }]
                    },
                    {
                        "slug": "billing-us",
                        "name": "Billing US",
                        "bindings": [{
                            "procedure": {"id": proc_id},
                            "resources": {"billing": {"http": "stripe-us"}, "crm": {"mcp": "hubspot"}}
                        }]
                    }
                ]
            }
        })
    };

    let doc_v1 = make_doc("Invoice Sync v1", "/v1/charge");

    // 1. Default-off check: Builder attempts to plan a blueprint carrying a procedure -> refused `blueprint.procedure_source`.
    let llm_off = scripted_llm(vec![
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "billing", "document": doc_v1}),
        ),
        LlmTurn::text("\"refused\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm_off.base_url);
    let out_off = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    complete_builder_turn(&p, &setup.claim, out_off).await;
    let r_off = receipts(&setup).await;
    assert!(
        r_off[0]["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == json!("blueprint.procedure_source")),
        "{r_off:?}"
    );
    llm_off.finish().await.unwrap();

    // 2. Owner enables toggle -> `read_unit_blueprint` reports `allow_agent_procedures: true` plus HTTP & MCP slugs.
    set_toggle(&p, company, owner, true).await;
    let digest_v1 = agent_plan_digest(&setup, billing_id, &doc_v1).await;
    setup.claim = Box::pin(claimed_with_key(
        &setup.fixture,
        builder_target,
        builder_assoc,
        "e2e-stage-2",
    ))
    .await;
    let llm_v1 = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": root_slug})),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": "billing", "document": doc_v1, "plan_digest": digest_v1}),
        ),
        LlmTurn::text("\"v1 applied\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm_v1.base_url);
    let parked_v1 = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(matches!(parked_v1, WorkflowHandlerOutcome::Suspended(_)));

    // Verify `read_unit_blueprint` capabilities + HTTP/MCP slugs.
    let r_v1_pre = receipts(&setup).await;
    assert_eq!(
        r_v1_pre[0]["available"]["capabilities"]["allow_agent_procedures"],
        json!(true)
    );
    let http_slugs: Vec<&str> = r_v1_pre[0]["available"]["http_connections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["slug"].as_str())
        .collect();
    assert!(
        http_slugs.contains(&"stripe-eu") && http_slugs.contains(&"stripe-us"),
        "{http_slugs:?}"
    );
    let mcp_slugs: Vec<&str> = r_v1_pre[0]["available"]["mcp_connections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["slug"].as_str())
        .collect();
    assert!(mcp_slugs.contains(&"hubspot"), "{mcp_slugs:?}");

    // 3. Approver reviews the decision page: full YAML, audit callouts, slots, paused notice, Approve enabled.
    let html_v1 = render_open_decision_html(&setup).await;
    for expected in [
        "Procedure YAML source",
        "/v1/charge",
        "HTTP: stripe-eu (L0) → http.request",
        "MCP: hubspot (L0) → lookup_customer",
        "Binds resource slot `billing` → HTTP stripe-eu (L0)",
        "Binds resource slot `billing` → HTTP stripe-us (L0)",
        "New bindings to this procedure start paused; a desk manager turns them on after the apply",
    ] {
        assert!(
            html_v1.contains(expected),
            "v1 decision page missing `{expected}`"
        );
    }
    assert!(!html_v1.contains(r#"value="approve" class="btn btn-outline" disabled>"#));

    // Approve -> procedure published, both bindings PAUSED, message produces 0 runs & 0 hits!
    settle_open(&setup, "e2e-approve-v1", "approve", "Approved v1").await;
    let claim_v1 = reclaim(&setup).await;
    let done_v1 = Box::pin(runtime(&setup).execute(&kind(), &claim_v1)).await;
    complete_builder_turn(&p, &claim_v1, done_v1).await;
    llm_v1.finish().await.unwrap();

    let paused_rows: Vec<(String, Uuid, bool, i64)> = sqlx::query_as(
        "SELECT address.slug::text, binding.id, binding.active, binding.state_revision \
         FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         WHERE binding.company_id = $1 AND address.slug IN ('billing-eu', 'billing-us') \
         ORDER BY address.slug",
    )
    .bind(company.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(paused_rows.len(), 2);
    assert!(
        !paused_rows[0].2 && !paused_rows[1].2,
        "both bindings must start paused"
    );
    let origins = vec![eu_origin.clone(), us_origin.clone()];
    assert_eq!(
        run_desk_if_active(
            &p,
            company,
            owner,
            "billing-eu",
            &origins,
            &mcp.url,
            "paused-1"
        )
        .await,
        0
    );
    assert_eq!(eu_hits.load(Ordering::SeqCst), 0);
    assert_eq!(us_hits.load(Ordering::SeqCst), 0);
    assert_eq!(mcp.calls(), 0);

    // 4. Desk manager turns `billing-eu` on with Activate toggle -> live execution hits `stripe-eu` & `hubspot`, 0 hits `stripe-us`.
    let bindings = BindingService::new(
        LifecycleAuthorizer::new(p.as_ref().clone(), p.as_ref().clone(), p.as_ref().clone()),
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
    );
    bindings
        .activate(SetBindingActivity {
            target: BindingTarget {
                company,
                actor: owner,
                binding: WorkflowBindingId::new(paused_rows[0].1),
            },
            expected: BindingStateRevision::new(paused_rows[0].3 as u64).unwrap(),
        })
        .await
        .expect("activate billing-eu");
    assert_eq!(
        run_desk_if_active(
            &p,
            company,
            owner,
            "billing-eu",
            &origins,
            &mcp.url,
            "live-v1"
        )
        .await,
        1
    );
    assert_eq!(eu_hits.load(Ordering::SeqCst), 1);
    assert_eq!(mcp.calls(), 1);
    assert_eq!(us_hits.load(Ordering::SeqCst), 0);
    assert!(eu_paths.lock().unwrap()[0].contains("/v1/charge"));

    // Export -> re-plan yields 0 operations!
    let exported = blueprints(&setup)
        .export_unit(
            owner.user_id(),
            company.as_uuid(),
            billing_id,
            Encoding::Yaml,
        )
        .await
        .unwrap();
    let replanned = blueprints(&setup)
        .preview(
            owner.user_id(),
            company.as_uuid(),
            billing_id,
            &exported,
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(replanned.refusals, Vec::new());
    assert_eq!(
        replanned.operations.len(),
        0,
        "export -> re-plan must be 0 ops"
    );

    // 5. Builder proposes update (v2) -> decision page shows diff + `Live desk billing-eu switches from version 1`.
    let doc_v2 = make_doc("Invoice Sync v2", "/v2/charge");
    let digest_v2 = agent_plan_digest(&setup, billing_id, &doc_v2).await;
    setup.claim = Box::pin(claimed_with_key(
        &setup.fixture,
        builder_target,
        builder_assoc,
        "e2e-stage-5",
    ))
    .await;
    let llm_v2 = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": "billing", "document": doc_v2, "plan_digest": digest_v2}),
        ),
        LlmTurn::text("\"v2 applied\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm_v2.base_url);
    let parked_v2 = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(matches!(parked_v2, WorkflowHandlerOutcome::Suspended(_)));

    let html_v2 = render_open_decision_html(&setup).await;
    for expected in [
        "Changes from live published version",
        "/v1/charge",
        "/v2/charge",
        "Live desk `billing-eu` switches from version 1 to this change on approval",
    ] {
        assert!(
            html_v2.contains(expected),
            "v2 decision page missing `{expected}`"
        );
    }

    settle_open(&setup, "e2e-approve-v2", "approve", "Approved v2").await;
    let claim_v2 = reclaim(&setup).await;
    let done_v2 = Box::pin(runtime(&setup).execute(&kind(), &claim_v2)).await;
    complete_builder_turn(&p, &claim_v2, done_v2).await;
    llm_v2.finish().await.unwrap();

    // `billing-eu` runs v2 (`/v2/charge`), `billing-us` stays paused!
    assert_eq!(
        run_desk_if_active(
            &p,
            company,
            owner,
            "billing-eu",
            &origins,
            &mcp.url,
            "live-v2"
        )
        .await,
        1
    );
    assert_eq!(eu_hits.load(Ordering::SeqCst), 2);
    assert_eq!(mcp.calls(), 2);
    assert_eq!(us_hits.load(Ordering::SeqCst), 0);
    assert!(eu_paths.lock().unwrap()[1].contains("/v2/charge"));
    let us_active: bool = sqlx::query_scalar(
        "SELECT binding.active FROM workflow_bindings AS binding \
         JOIN addresses AS address \
           ON address.company_id = binding.company_id AND address.channel_id = binding.channel_id \
          AND address.target_kind = 'desk' \
         WHERE binding.company_id = $1 AND address.slug = 'billing-us'",
    )
    .bind(company.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(!us_active, "billing-us must stay paused after v2 approval");

    // 6. Rejected proposal with feedback -> nothing published, Builder gets feedback, revised proposal plans as `update_procedure`.
    let doc_v3_bad = make_doc("Invoice Sync v3 Bad", "/v3/bad");
    let doc_v3_rev = make_doc("Invoice Sync v3 Revised", "/v3/revised");
    let digest_v3_bad = agent_plan_digest(&setup, billing_id, &doc_v3_bad).await;
    setup.claim = Box::pin(claimed_with_key(
        &setup.fixture,
        builder_target,
        builder_assoc,
        "e2e-stage-6",
    ))
    .await;
    let llm_rej = scripted_llm(vec![
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": "billing", "document": doc_v3_bad, "plan_digest": digest_v3_bad}),
        ),
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "billing", "document": doc_v3_rev}),
        ),
        LlmTurn::text("\"revised\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm_rej.base_url);
    let parked_v3 = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    assert!(matches!(parked_v3, WorkflowHandlerOutcome::Suspended(_)));
    settle_open(&setup, "e2e-reject-v3", "reject", "Keep v2 path").await;
    let claim_v3 = reclaim(&setup).await;
    let done_v3 = Box::pin(runtime(&setup).execute(&kind(), &claim_v3)).await;
    complete_builder_turn(&p, &claim_v3, done_v3).await;
    llm_rej.finish().await.unwrap();

    let version_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(company.as_uuid())
    .bind(proc_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(version_count, 2, "rejection must publish nothing");
    let r_rej = receipts(&setup).await;
    assert_eq!(r_rej.len(), 2);
    assert_eq!(
        r_rej[0]["error"]["code"],
        json!("provisioning.approval_rejected")
    );
    assert_eq!(
        r_rej[0]["error"]["feedback"],
        json!("Keep v2 path"),
        "{:?}",
        r_rej[0]
    );
    assert_eq!(r_rej[1]["refusals"], json!([]));
    assert!(
        r_rej[1]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|op| op["op"] == json!("update_procedure")),
        "revised proposal with same id must plan as update_procedure: {:?}",
        r_rej[1]
    );

    // 7. Owner turns toggle back OFF -> `billing-eu` keeps working, new agent procedure proposal refused again!
    set_toggle(&p, company, owner, false).await;
    assert_eq!(
        run_desk_if_active(
            &p,
            company,
            owner,
            "billing-eu",
            &origins,
            &mcp.url,
            "live-after-off"
        )
        .await,
        1
    );
    assert_eq!(eu_hits.load(Ordering::SeqCst), 3);
    assert_eq!(mcp.calls(), 3);

    setup.claim = Box::pin(claimed_with_key(
        &setup.fixture,
        builder_target,
        builder_assoc,
        "e2e-stage-7",
    ))
    .await;
    let llm_off2 = scripted_llm(vec![
        LlmTurn::tool_call(
            PLAN_BLUEPRINT,
            json!({"target": "billing", "document": doc_v3_rev}),
        ),
        LlmTurn::text("\"refused again\""),
    ])
    .await;
    register_scripted_agent_base_url(setup.agent, &llm_off2.base_url);
    let out_off2 = Box::pin(runtime(&setup).execute(&kind(), &setup.claim)).await;
    complete_builder_turn(&p, &setup.claim, out_off2).await;
    let r_off2 = receipts(&setup).await;
    assert!(
        r_off2[0]["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["code"] == json!("blueprint.procedure_source")),
        "{r_off2:?}"
    );
    llm_off2.finish().await.unwrap();
}
