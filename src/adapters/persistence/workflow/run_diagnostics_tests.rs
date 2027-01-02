//! `run_diagnostics_tool_` (`plan/.archive/agent-builder-debugging/03-run-diagnostics-tool.md`):
//! full-runtime and persistence checks for `read_run_diagnostics`:
//! - reads a failed run in the Builder's unit or a child unit with steps, codes and tool trail;
//! - `latest_failed` prefers the newest failed run in the calling run's thread, then on its desk;
//! - sibling, parent, foreign-company, and missing runs return identical uniform refusals;
//! - knowledge-level check refuses targets above destination level with
//!   `knowledge.audience_below_content`, and an allowed read raises the caller's `content_level`;
//! - an agent without the grant cannot call it.
use std::time::Duration;

use super::channel_call_support::*;
use super::goal_trail_tests::on_thread;
use super::support::{admitted_with_actor, lease, new_channel};
use super::workflow_tool_support::kind;
use super::*;
use crate::app_error::{ExecutionFailure, KNOWLEDGE_AUDIENCE_BELOW_CONTENT};
use crate::application::workflow::agent::AgentToolObservation;
use crate::application::workflow::completion::WorkflowCompletion;
use crate::application::workflow::lease::{
    ClaimedWorkflow, FencedWorkflowResult, LeaseReleaseCause, WorkflowFailure, WorkflowLeases,
    WorkflowWorkerId,
};
use crate::application::workflow::run_diagnostics::{
    DESCRIPTION, READ_RUN_DIAGNOSTICS, RUN_DIAGNOSTICS_NOT_FOUND, RunDiagnosticsDispatch,
    RunDiagnosticsToolCall,
};
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};
use crate::entities::access_level::AccessLevel;
use crate::entities::agent_capability::AgentBuiltinTool;
use crate::entities::harness::HarnessKind;
use crate::entities::value_objects::ToolId;
use crate::services::harness::runs::{
    ExecutionReservation, InvocationId, ModelRequestId, ModelReservation, Mutation,
    RigExecutionPolicy, RunCheckpoint, RunIdentity, SavedModelTurn, SavedToolCall,
    TokenUsageSource,
};
use crate::services::test_support::{LlmTurn, register_scripted_agent_base_url, scripted_llm};
use serde_json::{Value, json};

async fn create_unit(s: &CallSetup, parent: Uuid, slug: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO departments(id, company_id, parent_id, name, slug, created_by) \
         VALUES($1, $2, $3, $4, $5, '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Test\"}')",
    )
    .bind(id)
    .bind(s.company().as_uuid())
    .bind(parent)
    .bind(slug)
    .bind(slug)
    .execute(s.pool())
    .await
    .unwrap();
    id
}

async fn desk_in_unit(s: &CallSetup, unit: Uuid, slug: &str) -> Uuid {
    let desk = new_channel(&s.tool.fixture, slug).await;
    sqlx::query(
        "UPDATE channels SET enabled = true, access_mode = 'members', department_id = $2 WHERE id = $1",
    )
    .bind(desk)
    .bind(unit)
    .execute(s.pool())
    .await
    .unwrap();
    desk
}

async fn create_thread(s: &CallSetup, desk: Uuid, subject: &str) -> Uuid {
    let thread = Uuid::new_v4();
    sqlx::query("INSERT INTO threads(id, company_id, channel_id, subject) VALUES($1, $2, $3, $4)")
        .bind(thread)
        .bind(s.company().as_uuid())
        .bind(desk)
        .bind(subject)
        .execute(s.pool())
        .await
        .unwrap();
    thread
}

async fn admit_and_claim(
    s: &CallSetup,
    association: RelatedAssociation,
    key: &str,
) -> ClaimedWorkflow {
    admit_and_claim_as(s, association, key, s.tool.fixture.target.actor).await
}

async fn admit_and_claim_as(
    s: &CallSetup,
    association: RelatedAssociation,
    key: &str,
    actor: WorkflowActor,
) -> ClaimedWorkflow {
    let scope = admitted_with_actor(
        &s.tool.fixture,
        BindingTarget {
            actor,
            ..s.tool.target
        },
        association,
        key,
        crate::application::workflow::DeliveryPolicy::Deliver,
    )
    .await;
    s.p()
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .unwrap()
}

/// Record a realistic harness tool call (with an error result) on a claimed step and fail it via
/// the production `release_io` terminal-failure path.
async fn fail_claimed_with_tool_trail(
    s: &CallSetup,
    claim: &ClaimedWorkflow,
    tool_id: &str,
    args: Value,
    result: Value,
    failure_code: &str,
) {
    let fence = claim.fence;
    let scope = fence.scope;
    let mut checkpoint = RunCheckpoint::new(
        RunIdentity {
            company_id: scope.company.as_uuid(),
            task_id: scope.job.0,
            agent_id: s.tool.agent,
            harness: HarnessKind::Rig,
            provider: "openai".into(),
            model: "fixture".into(),
            response_contract: None,
            capability_fingerprint: "b".repeat(64),
        },
        "create test department".into(),
        RigExecutionPolicy::default(),
    )
    .unwrap();
    let prepared = json!({
        "history": null,
        "selection": {
            "agent": {
                "agent_id": s.tool.agent,
                "tools": [],
                "skills": [],
                "model": {"provider": "openai", "model": "fixture", "max_output_tokens": 512}
            },
            "skills": []
        }
    });
    let row = json!({
        "id": checkpoint.run_id.0,
        "company_id": scope.company.as_uuid(),
        "task_id": scope.job.0,
        "agent_id": s.tool.agent,
        "workflow_run_id": scope.run.as_uuid(),
        "workflow_execution_id": scope.execution.as_uuid(),
        "workflow_generation": fence.generation.0,
        "workflow_worker_id": fence.worker.0,
        "workflow_attempt": fence.attempt.0,
        "workflow_prepared": prepared,
        "schema_version": 1,
        "revision": 0,
        "state": "active",
        "checkpoint": checkpoint,
        "created_at": chrono::Utc::now(),
        "updated_at": chrono::Utc::now(),
    });
    sqlx::query(
        "INSERT INTO task_harness_runs SELECT (jsonb_populate_record(NULL::task_harness_runs, $1)).*",
    )
    .bind(row)
    .execute(s.pool())
    .await
    .unwrap();

    let persist = |cp: &RunCheckpoint, model_req: Option<Uuid>| {
        let pool = s.pool().clone();
        let revision = cp.revision.0 as i64;
        let cp_json = serde_json::to_value(cp).unwrap();
        let run_id = cp.run_id.0;
        let (generation, worker_id, attempt) = match model_req {
            Some(_) => (
                Some(fence.generation.0),
                Some(fence.worker.0),
                Some(fence.attempt.0),
            ),
            None => (None, None, None),
        };
        async move {
            sqlx::query(
                "UPDATE task_harness_runs \
                    SET revision = $2, checkpoint = $3, model_request_id = $4, \
                        model_generation = $5, model_worker_id = $6, model_attempt = $7 \
                  WHERE id = $1",
            )
            .bind(run_id)
            .bind(revision)
            .bind(cp_json)
            .bind(model_req)
            .bind(generation)
            .bind(worker_id)
            .bind(attempt)
            .execute(&pool)
            .await
            .unwrap();
        }
    };

    checkpoint = checkpoint
        .apply(Mutation::Execution(ExecutionReservation {
            generation: fence.generation.0,
            allowance_ms: 60_000,
            started_at: chrono::Utc::now(),
            replayed_invocations: 0,
        }))
        .unwrap()
        .0;
    persist(&checkpoint, None).await;

    let req_id = ModelRequestId(Uuid::new_v4());
    let invocation_id = InvocationId(Uuid::new_v4());
    let call = SavedToolCall {
        invocation_id,
        call_id: format!("call-{}", invocation_id.0.simple()),
        item_id: None,
        tool_id: ToolId::from(tool_id),
        arguments: args,
    };
    checkpoint = checkpoint
        .apply(Mutation::Reserve(ModelReservation {
            repair: None,
            request_id: req_id,
            input_tokens: 100,
            output_tokens: 40,
        }))
        .unwrap()
        .0;
    persist(&checkpoint, Some(req_id.0)).await;
    checkpoint = checkpoint
        .apply(Mutation::Model(SavedModelTurn {
            token_usage_source: TokenUsageSource::Reported,
            invalid_response: None,
            request_id: req_id,
            text: String::new(),
            calls: vec![call],
            continuation: Vec::new(),
            input_tokens: 100,
            output_tokens: 40,
        }))
        .unwrap()
        .0;
    persist(&checkpoint, None).await;
    checkpoint = checkpoint
        .apply(Mutation::Prepare(invocation_id))
        .unwrap()
        .0;
    persist(&checkpoint, None).await;
    checkpoint = checkpoint
        .apply(Mutation::Result(invocation_id, result))
        .unwrap()
        .0;
    persist(&checkpoint, None).await;

    let released = s
        .p()
        .release_io(
            fence,
            lease(),
            LeaseReleaseCause::Classified(WorkflowFailure {
                failure: StepFailure::new(
                    FailureClass::Terminal,
                    FailureCode::parse(failure_code).unwrap(),
                    None,
                )
                .unwrap(),
                safety: RetrySafety::SafeToRetry,
            }),
        )
        .await
        .unwrap();
    assert!(released, "failed run release must commit");
}

fn call_origin(s: &CallSetup) -> crate::application::agent::AgentToolOrigin {
    crate::application::agent::AgentToolOrigin {
        manifest: crate::entities::agent_capability::DependencyManifestId::new(Uuid::new_v4()),
        agent: crate::entities::agent_capability::AgentId::new(s.tool.agent),
        revision: crate::entities::agent_capability::AgentRevisionId::new(Uuid::new_v4()),
        binding: crate::entities::agent_capability::AgentBindingId::new(Uuid::new_v4()),
    }
}

async fn invoke_direct(s: &CallSetup, caller: &ClaimedWorkflow, arguments: Value) -> Value {
    let AgentToolObservation::Completed(value) = s
        .p()
        .read_run_diagnostics(
            caller.fence,
            RunDiagnosticsToolCall {
                origin: call_origin(s),
                arguments,
            },
        )
        .await
        .unwrap()
    else {
        panic!("read_run_diagnostics must complete immediately");
    };
    value
}

#[tokio::test]
async fn run_diagnostics_tool_reads_failed_run_in_unit_and_child_unit_through_runtime() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let parent_unit = create_unit(&s, root, "engineering").await;
    let child_unit = create_unit(&s, parent_unit, "qa").await;
    let parent_desk = desk_in_unit(&s, parent_unit, "eng-desk").await;
    let child_desk = desk_in_unit(&s, child_unit, "qa-desk").await;

    // 1. Failed run in the Builder's own unit.
    let failed_own = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(parent_desk)),
        "diag-own-failed",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &failed_own,
        "plan_blueprint",
        json!({"target": "engineering", "document": {"unit": {"slug": "test"}}}),
        json!({"error": {"code": "blueprint.invalid", "message": "missing reply"}}),
        "agent.budget",
    )
    .await;

    // 2. Failed run in a child unit below the Builder's unit.
    let failed_child = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(child_desk)),
        "diag-child-failed",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &failed_child,
        "plan_blueprint",
        json!({"target": "qa"}),
        json!({"error": {"code": "blueprint.invalid", "message": "child refusal"}}),
        "agent.budget",
    )
    .await;

    // 3. Call through the full production WorkflowAgentRuntime + scripted LLM.
    let caller = s.claim_from(parent_desk, "diag-builder-caller").await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(
            READ_RUN_DIAGNOSTICS,
            json!({"run_id": failed_own.fence.scope.run.as_uuid().to_string()}),
        ),
        LlmTurn::tool_call(
            READ_RUN_DIAGNOSTICS,
            json!({"run_id": failed_child.fence.scope.run.as_uuid().to_string()}),
        ),
        LlmTurn::text("\"diagnosed\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm.base_url);
    let runtime = s.tool.runtime();
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &caller)).await
    else {
        panic!("Builder should read diagnostics and finish");
    };

    let first_req = llm.requests.recv().await.unwrap();
    let offered = first_req["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["function"]["name"] == READ_RUN_DIAGNOSTICS)
        .expect("read_run_diagnostics must be offered to the model");
    assert_eq!(offered["function"]["description"], DESCRIPTION);

    let second_req = llm.requests.recv().await.unwrap();
    let first_tool_msg = second_req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("first diagnostics tool result");
    let first_res: Value =
        serde_json::from_str(first_tool_msg["content"].as_str().unwrap()).unwrap();
    let diag = &first_res["diagnostics"];
    assert_eq!(diag["state"], "failed", "{first_res}");
    assert!(diag["finished_at"].is_string(), "{first_res}");
    assert_eq!(diag["failure_code"], "agent.budget", "{first_res}");
    assert_eq!(
        diag["steps"][0]["attempts"][0]["failure"],
        "terminal: agent.budget"
    );
    let trail = &diag["steps"][0]["tool_calls"]["calls"];
    assert_eq!(trail[0]["tool_id"], "plan_blueprint");
    assert_eq!(trail[0]["error_code"], "blueprint.invalid");
    assert_eq!(trail[0]["error_message"], "missing reply");

    let third_req = llm.requests.recv().await.unwrap();
    let tool_msgs: Vec<&Value> = third_req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .collect();
    assert_eq!(tool_msgs.len(), 2);
    let child_res: Value = serde_json::from_str(tool_msgs[1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        child_res["diagnostics"]["run_id"],
        failed_child.fence.scope.run.as_uuid().to_string(),
        "{child_res}"
    );
    assert_eq!(
        child_res["diagnostics"]["steps"][0]["tool_calls"]["calls"][0]["error_message"],
        "child refusal"
    );
}

#[tokio::test]
async fn run_diagnostics_tool_latest_failed_prefers_thread_then_desk() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "support").await;
    let desk = desk_in_unit(&s, unit, "support-desk").await;
    let thread_a = create_thread(&s, desk, "Thread A").await;
    let thread_b = create_thread(&s, desk, "Thread B").await;
    let thread_c = create_thread(&s, desk, "Thread C").await;

    // Failed run in thread A (earlier).
    let fail_a = admit_and_claim(&s, on_thread(desk, thread_a), "latest-fail-a").await;
    fail_claimed_with_tool_trail(
        &s,
        &fail_a,
        "plan_blueprint",
        json!({"target": "support"}),
        json!({"error": {"code": "blueprint.invalid", "message": "thread-a error"}}),
        "agent.budget",
    )
    .await;

    // Newer failed run in thread B on the same desk.
    tokio::time::sleep(Duration::from_millis(20)).await;
    let fail_b = admit_and_claim(&s, on_thread(desk, thread_b), "latest-fail-b").await;
    fail_claimed_with_tool_trail(
        &s,
        &fail_b,
        "plan_blueprint",
        json!({"target": "support"}),
        json!({"error": {"code": "blueprint.invalid", "message": "thread-b error"}}),
        "agent.budget",
    )
    .await;

    // Caller in thread A gets fail_a (thread takes precedence over newer desk failure).
    let caller_a = admit_and_claim(&s, on_thread(desk, thread_a), "latest-caller-a").await;
    let res_a = invoke_direct(&s, &caller_a, json!({"latest_failed": true})).await;
    assert_eq!(
        res_a["diagnostics"]["run_id"],
        fail_a.fence.scope.run.as_uuid().to_string(),
        "{res_a}"
    );

    // Caller in thread C (no failed runs in thread C) falls back to newest failed run on the desk (fail_b).
    let caller_c = admit_and_claim(&s, on_thread(desk, thread_c), "latest-caller-c").await;
    let res_c = invoke_direct(&s, &caller_c, json!({"latest_failed": true})).await;
    assert_eq!(
        res_c["diagnostics"]["run_id"],
        fail_b.fence.scope.run.as_uuid().to_string(),
        "{res_c}"
    );
}

#[tokio::test]
async fn run_diagnostics_tool_refuses_sibling_parent_and_missing_runs_identically() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let parent = create_unit(&s, root, "division").await;
    let own = create_unit(&s, parent, "team-a").await;
    let sibling = create_unit(&s, parent, "team-b").await;
    let parent_desk = desk_in_unit(&s, parent, "division-desk").await;
    let own_desk = desk_in_unit(&s, own, "team-a-desk").await;
    let sibling_desk = desk_in_unit(&s, sibling, "team-b-desk").await;

    let parent_fail = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(parent_desk)),
        "reach-parent-fail",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &parent_fail,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "parent secret"}}),
        "agent.budget",
    )
    .await;

    let sibling_fail = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(sibling_desk)),
        "reach-sibling-fail",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &sibling_fail,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "sibling secret"}}),
        "agent.budget",
    )
    .await;

    let foreign = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let foreign_root = foreign
        .p()
        .test_root_unit(foreign.company().as_uuid())
        .await;
    let foreign_unit = create_unit(&foreign, foreign_root, "foreign-team").await;
    let foreign_desk = desk_in_unit(&foreign, foreign_unit, "foreign-desk").await;
    let foreign_fail = admit_and_claim(
        &foreign,
        RelatedAssociation::Channel(RelatedChannelId::new(foreign_desk)),
        "reach-foreign-fail",
    )
    .await;
    fail_claimed_with_tool_trail(
        &foreign,
        &foreign_fail,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "foreign secret"}}),
        "agent.budget",
    )
    .await;

    let caller = s.claim_from(own_desk, "reach-caller").await;
    let missing_res =
        invoke_direct(&s, &caller, json!({"run_id": Uuid::new_v4().to_string()})).await;
    let parent_res = invoke_direct(
        &s,
        &caller,
        json!({"run_id": parent_fail.fence.scope.run.as_uuid().to_string()}),
    )
    .await;
    let sibling_res = invoke_direct(
        &s,
        &caller,
        json!({"run_id": sibling_fail.fence.scope.run.as_uuid().to_string()}),
    )
    .await;
    let foreign_res = invoke_direct(
        &s,
        &caller,
        json!({"run_id": foreign_fail.fence.scope.run.as_uuid().to_string()}),
    )
    .await;

    assert_eq!(missing_res["error"]["code"], RUN_DIAGNOSTICS_NOT_FOUND);
    assert_eq!(parent_res, missing_res, "parent refusal must match missing");
    assert_eq!(
        sibling_res, missing_res,
        "sibling refusal must match missing"
    );
    assert_eq!(
        foreign_res, missing_res,
        "foreign-company refusal must match missing"
    );
}

#[tokio::test]
async fn run_diagnostics_tool_enforces_knowledge_level_and_raises_caller_content_level() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "ops-kl").await;
    let desk = desk_in_unit(&s, unit, "ops-kl-desk").await;
    let thread = create_thread(&s, desk, "Classified check").await;

    // Add a human participant at L2 on the thread so the thread's destination audience is L2.
    let user_id = Uuid::new_v4();
    let principal_id = Uuid::new_v4();
    let tag = Uuid::new_v4().simple().to_string();
    let mut tx = s.pool().begin().await.unwrap();
    sqlx::query("INSERT INTO users(id, username, email) VALUES($1, $2, $3)")
        .bind(user_id)
        .bind(format!("reader-{tag}"))
        .bind(format!("reader-{tag}@example.test"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO principals(id, company_id, kind, user_id, display_label) \
         VALUES($1, $2, 'person', $3, 'L2 Reader')",
    )
    .bind(principal_id)
    .bind(s.company().as_uuid())
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id, department_id, principal_id, access_level) \
         VALUES($1, $2, $3, $4)",
    )
    .bind(s.company().as_uuid())
    .bind(root)
    .bind(principal_id)
    .bind(AccessLevel::L2.as_i16())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_principals(company_id, channel_id, thread_id, principal_id, role) \
         VALUES($1, $2, $3, $4, 'participant')",
    )
    .bind(s.company().as_uuid())
    .bind(desk)
    .bind(thread)
    .bind(principal_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Target 1: content_level = L5 (above destination L2).
    let high_run = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "kl-high",
    )
    .await;
    let mut rtx = s.pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::knowledge::raise_content_level_on(
        &mut rtx,
        s.company(),
        high_run.fence.scope.run,
        AccessLevel::L5,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    fail_claimed_with_tool_trail(
        &s,
        &high_run,
        "plan_blueprint",
        json!({"secret": "l5-secret"}),
        json!({"error": {"code": "blueprint.invalid", "message": "l5-error"}}),
        "agent.budget",
    )
    .await;

    // Target 2: content_level = L2, content_exact = false (allowed at destination L2).
    let ok_run = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "kl-ok",
    )
    .await;
    let mut rtx = s.pool().begin().await.unwrap();
    crate::adapters::persistence::workflow::knowledge::absorb_content_on(
        &mut rtx,
        s.company(),
        ok_run.fence.scope.run,
        AccessLevel::L2,
        false,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    fail_claimed_with_tool_trail(
        &s,
        &ok_run,
        "plan_blueprint",
        json!({"note": "l2-visible"}),
        json!({"error": {"code": "blueprint.invalid", "message": "l2-error"}}),
        "agent.budget",
    )
    .await;

    // Caller on the L2 thread starts at content_level = L0.
    let caller = admit_and_claim(&s, on_thread(desk, thread), "kl-caller").await;
    let caller_id = caller.fence.scope.run.as_uuid();
    let initial: (i16, bool) = sqlx::query_as(
        "SELECT content_level::smallint, content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller_id)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(initial.0, AccessLevel::PUBLIC.as_i16());

    // 1. Reading L5 target is refused with knowledge.audience_below_content and does NOT raise caller.
    let refused = invoke_direct(
        &s,
        &caller,
        json!({"run_id": high_run.fence.scope.run.as_uuid().to_string()}),
    )
    .await;
    assert_eq!(
        refused["error"]["code"], KNOWLEDGE_AUDIENCE_BELOW_CONTENT,
        "{refused}"
    );
    let after_refusal: i16 = sqlx::query_scalar(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller_id)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(after_refusal, AccessLevel::PUBLIC.as_i16());

    // 2. Reading L2 target succeeds and raises caller's content_level to L2 (and propagates inexact).
    let allowed = invoke_direct(
        &s,
        &caller,
        json!({"run_id": ok_run.fence.scope.run.as_uuid().to_string()}),
    )
    .await;
    assert_eq!(
        allowed["diagnostics"]["run_id"],
        ok_run.fence.scope.run.as_uuid().to_string(),
        "{allowed}"
    );
    let after_allowed: (i16, bool) = sqlx::query_as(
        "SELECT content_level::smallint, content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller_id)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(after_allowed.0, AccessLevel::L2.as_i16());
    assert!(!after_allowed.1);
}

#[tokio::test]
async fn run_diagnostics_tool_without_grant_cannot_call_it() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ChannelCall],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "no-grant").await;
    let desk = desk_in_unit(&s, unit, "no-grant-desk").await;

    let caller = s.claim_from(desk, "no-grant-caller").await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_RUN_DIAGNOSTICS, json!({"latest_failed": true})),
        LlmTurn::text("\"refused\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm.base_url);
    let runtime = s.tool.runtime();
    let WorkflowHandlerOutcome::Completed(Ok(_)) =
        Box::pin(runtime.execute(&kind(), &caller)).await
    else {
        panic!("agent should receive unknown-tool refusal and finish");
    };

    let first_req = llm.requests.recv().await.unwrap();
    let offered: Vec<&str> = first_req["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert!(
        !offered.contains(&READ_RUN_DIAGNOSTICS),
        "ungranted tool must not be offered: {offered:?}"
    );

    let second_req = llm.requests.recv().await.unwrap();
    let tool_msg = second_req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("unknown-tool refusal");
    let content: Value = serde_json::from_str(tool_msg["content"].as_str().unwrap()).unwrap();
    assert!(content.get("diagnostics").is_none(), "{content}");
    assert!(content["error"]["code"].is_string(), "{content}");
}

#[tokio::test]
async fn run_diagnostics_tool_post_read_recheck_blocks_concurrent_level_rise_and_absorbs_allowed_rise()
 {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "toctou-unit").await;
    let desk = desk_in_unit(&s, unit, "toctou-desk").await;
    let thread = create_thread(&s, desk, "Post-read check").await;

    // Thread audience at L2 so L5 rises must be refused while L2 rises must be absorbed.
    let user_id = Uuid::new_v4();
    let principal_id = Uuid::new_v4();
    let tag = Uuid::new_v4().simple().to_string();
    let mut tx = s.pool().begin().await.unwrap();
    sqlx::query("INSERT INTO users(id, username, email) VALUES($1, $2, $3)")
        .bind(user_id)
        .bind(format!("toctou_{tag}"))
        .bind(format!("toctou_{tag}@example.test"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO principals(id, company_id, kind, user_id, display_label) \
         VALUES($1, $2, 'person', $3, 'L2 Reader')",
    )
    .bind(principal_id)
    .bind(s.company().as_uuid())
    .bind(user_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id, department_id, principal_id, access_level) \
         VALUES($1, $2, $3, $4)",
    )
    .bind(s.company().as_uuid())
    .bind(root)
    .bind(principal_id)
    .bind(AccessLevel::L2.as_i16())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_principals(company_id, channel_id, thread_id, principal_id, role) \
         VALUES($1, $2, $3, $4, 'participant')",
    )
    .bind(s.company().as_uuid())
    .bind(desk)
    .bind(thread)
    .bind(principal_id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Case A: live target on desk (ceiling L9, starts L0/exact) rises to (L5, false) after pre-check passes.
    let target_high = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "toctou-high",
    )
    .await;
    let target_high_id = target_high.fence.scope.run.as_uuid();
    super::knowledge::exactness_fixture::mark_exact(
        s.pool(),
        s.company(),
        target_high.fence.scope.run,
    )
    .await;

    let caller = admit_and_claim(&s, on_thread(desk, thread), "toctou-caller").await;
    let caller_id = caller.fence.scope.run.as_uuid();
    super::knowledge::exactness_fixture::mark_exact(s.pool(), s.company(), caller.fence.scope.run)
        .await;

    let (entered, release) = super::run_diagnostics::test_hooks::arm_before_load(target_high_id);
    let p_clone = s.p().clone();
    let call_a = RunDiagnosticsToolCall {
        origin: call_origin(&s),
        arguments: json!({"run_id": target_high_id.to_string()}),
    };
    let reader_a = tokio::spawn(async move {
        p_clone
            .read_run_diagnostics(caller.fence, call_a)
            .await
            .unwrap()
    });
    entered.notified().await;
    let mut rtx = s.pool().begin().await.unwrap();
    super::knowledge::absorb_content_on(
        &mut rtx,
        s.company(),
        target_high.fence.scope.run,
        AccessLevel::L5,
        false,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    release.notify_one();

    let AgentToolObservation::Completed(res_a) = reader_a.await.unwrap() else {
        panic!("expected refusal observation");
    };
    assert_eq!(res_a["error"]["code"], KNOWLEDGE_AUDIENCE_BELOW_CONTENT);
    assert!(res_a.get("diagnostics").is_none(), "{res_a}");
    let after_a: (i16, bool) = sqlx::query_as(
        "SELECT content_level::smallint, content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller_id)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(after_a, (AccessLevel::L0.as_i16(), true));

    // Release target_high so only two runs (caller + target_ok) hold per-company capacity (default 2).
    fail_claimed_with_tool_trail(
        &s,
        &target_high,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "high"}}),
        "agent.budget",
    )
    .await;

    // Case B: live target starts at (L0, true), rises to (L2, false) after pre-check passes.
    let target_ok = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "toctou-ok",
    )
    .await;
    let target_ok_id = target_ok.fence.scope.run.as_uuid();
    super::knowledge::exactness_fixture::mark_exact(
        s.pool(),
        s.company(),
        target_ok.fence.scope.run,
    )
    .await;

    let (entered_b, release_b) = super::run_diagnostics::test_hooks::arm_before_load(target_ok_id);
    let p_clone_b = s.p().clone();
    let call_b = RunDiagnosticsToolCall {
        origin: call_origin(&s),
        arguments: json!({"run_id": target_ok_id.to_string()}),
    };
    let reader_b = tokio::spawn(async move {
        p_clone_b
            .read_run_diagnostics(caller.fence, call_b)
            .await
            .unwrap()
    });
    entered_b.notified().await;
    let mut rtx = s.pool().begin().await.unwrap();
    super::knowledge::absorb_content_on(
        &mut rtx,
        s.company(),
        target_ok.fence.scope.run,
        AccessLevel::L2,
        false,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    release_b.notify_one();

    let AgentToolObservation::Completed(res_b) = reader_b.await.unwrap() else {
        panic!("expected diagnostics observation");
    };
    assert_eq!(res_b["diagnostics"]["run_id"], target_ok_id.to_string());
    let after_b: (i16, bool) = sqlx::query_as(
        "SELECT content_level::smallint, content_exact FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller_id)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(
        after_b,
        (AccessLevel::L2.as_i16(), false),
        "post-read absorption must record the target's post-read level and inexactness"
    );
}

#[tokio::test]
async fn run_diagnostics_tool_succeeded_run_with_retried_failure_has_no_top_level_failure_code() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "retry-unit").await;
    let desk = desk_in_unit(&s, unit, "retry-desk").await;

    let first = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "retried-success",
    )
    .await;
    let scope = first.fence.scope;
    sqlx::query("UPDATE background_tasks SET max_retries = 2 WHERE company_id = $1 AND id = $2")
        .bind(scope.company.as_uuid())
        .bind(scope.job.0)
        .execute(s.pool())
        .await
        .unwrap();

    // Attempt 1 fails with a retryable failure code.
    let released = s
        .p()
        .release_io(
            first.fence,
            lease(),
            LeaseReleaseCause::Classified(WorkflowFailure {
                failure: StepFailure::new(
                    FailureClass::Retryable,
                    FailureCode::parse("workflow.operation_deadline").unwrap(),
                    None,
                )
                .unwrap(),
                safety: RetrySafety::SafeToRetry,
            }),
        )
        .await
        .unwrap();
    assert!(released);

    // Make the retry immediately claimable, claim attempt 2, and complete the run as succeeded.
    sqlx::query(
        "UPDATE background_tasks SET run_at = clock_timestamp() - interval '1 second' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.job.0)
    .execute(s.pool())
    .await
    .unwrap();
    let second = s
        .p()
        .claim_io(scope, WorkflowWorkerId(Uuid::new_v4()), lease())
        .await
        .unwrap()
        .expect("second attempt should claim");
    let committed = s
        .p()
        .complete_io(FencedWorkflowResult {
            fence: second.fence,
            output: json!("ok"),
            policy: lease(),
        })
        .await
        .unwrap();
    assert!(committed.is_some(), "second attempt should succeed");

    let caller = s.claim_from(desk, "retried-caller").await;
    let res = invoke_direct(
        &s,
        &caller,
        json!({"run_id": scope.run.as_uuid().to_string()}),
    )
    .await;
    assert_eq!(res["diagnostics"]["state"], "succeeded", "{res}");
    assert!(
        res["diagnostics"]["failure_code"].is_null(),
        "succeeded run must not report a top-level failure_code: {res}"
    );
    let attempts = res["diagnostics"]["steps"][0]["attempts"]
        .as_array()
        .unwrap();
    assert!(
        attempts
            .iter()
            .any(|a| a["failure_code"] == "workflow.operation_deadline"),
        "attempt-level failure history must still be preserved: {attempts:?}"
    );
}

#[tokio::test]
async fn run_diagnostics_tool_stale_fence_returns_ownership_lost_without_raising_level() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "fence-unit").await;
    let desk = desk_in_unit(&s, unit, "fence-desk").await;

    let target = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "fence-target",
    )
    .await;
    let mut rtx = s.pool().begin().await.unwrap();
    super::knowledge::raise_content_level_on(
        &mut rtx,
        s.company(),
        target.fence.scope.run,
        AccessLevel::L2,
    )
    .await
    .unwrap();
    rtx.commit().await.unwrap();
    fail_claimed_with_tool_trail(
        &s,
        &target,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "bad"}}),
        "agent.budget",
    )
    .await;

    let caller = s.claim_from(desk, "fence-caller").await;
    sqlx::query(
        "UPDATE background_tasks \
            SET locked_at = clock_timestamp() - interval '10 seconds', \
                lock_expires_at = clock_timestamp() - interval '1 second' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller.fence.scope.job.0)
    .execute(s.pool())
    .await
    .unwrap();

    let err = s
        .p()
        .read_run_diagnostics(
            caller.fence,
            RunDiagnosticsToolCall {
                origin: call_origin(&s),
                arguments: json!({"run_id": target.fence.scope.run.as_uuid().to_string()}),
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, AppError::Execution(ExecutionFailure::OwnershipLost)),
        "expired fence must return OwnershipLost: {err:?}"
    );
    let level: i16 = sqlx::query_scalar(
        "SELECT content_level::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(caller.fence.scope.run.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(level, AccessLevel::L0.as_i16());
}

#[tokio::test]
async fn run_diagnostics_tool_latest_failed_works_on_direct_address_builder_runs() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let agent_principal = crate::entities::transport::PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(s.company().as_uuid())
            .bind(s.tool.agent)
            .fetch_one(s.pool())
            .await
            .unwrap(),
    );
    let direct_assoc = RelatedAssociation::Principal(agent_principal);

    let failed = admit_and_claim(&s, direct_assoc, "direct-builder-fail").await;
    fail_claimed_with_tool_trail(
        &s,
        &failed,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "direct builder error"}}),
        "agent.budget",
    )
    .await;

    let caller = admit_and_claim(&s, direct_assoc, "direct-builder-caller").await;
    let res = invoke_direct(&s, &caller, json!({"latest_failed": true})).await;
    assert_eq!(
        res["diagnostics"]["run_id"],
        failed.fence.scope.run.as_uuid().to_string(),
        "{res}"
    );
    assert_eq!(res["diagnostics"]["failure_code"], "agent.budget");
}

/// Records `claim`'s run as admitted by a message `author` wrote in the run's own conversation,
/// the way a message intent admits it in production.
async fn admitted_by_message_of(s: &CallSetup, claim: &ClaimedWorkflow, author: Uuid) {
    use sha2::Digest;
    let (message, intent) = (Uuid::new_v4(), Uuid::new_v4());
    let company = s.company().as_uuid();
    sqlx::query(
        "INSERT INTO messages (id, company_id, author_principal_id, subject, clean_text_body, \
            direction, role, correlation_id, content_hash, audience, access_level, content_exact) \
         VALUES ($1, $2, $3, 'Help', 'why did my run fail?', 'inbound', 'human', $4, $5, \
            'external_conversation', 0, NULL)",
    )
    .bind(message)
    .bind(company)
    .bind(author)
    .bind(Uuid::new_v4())
    .bind(sha2::Sha256::digest(message.as_bytes()).to_vec())
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, principal_id, thread_id, \
            message_id, entry_kind) \
         SELECT gen_random_uuid(), run.company_id, run.channel_id, run.principal_id, run.thread_id, \
                $3, 'conversation' \
           FROM workflow_runs AS run WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company)
    .bind(claim.fence.scope.run.as_uuid())
    .bind(message)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, principal_id, \
            thread_id, role, mentioned, admissible, origin, hop_count, trace_targets, \
            delivery_policy, correlation_id) \
         SELECT run.company_id, $3, $4, run.channel_id, run.principal_id, run.thread_id, 'to', \
                false, true, 'external', 0, '[]'::jsonb, 'deliver', $3 \
           FROM workflow_runs AS run WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(company)
    .bind(claim.fence.scope.run.as_uuid())
    .bind(intent)
    .bind(message)
    .execute(s.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE workflow_runs SET trigger_id = $3 WHERE company_id = $1 AND id = $2")
        .bind(company)
        .bind(claim.fence.scope.run.as_uuid())
        .bind(intent)
        .execute(s.pool())
        .await
        .unwrap();
}

async fn principal_of(s: &CallSetup, user: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(s.company().as_uuid())
    .bind(user)
    .fetch_one(s.pool())
    .await
    .unwrap()
}

async fn agent_principal_of(s: &CallSetup) -> crate::entities::transport::PrincipalId {
    crate::entities::transport::PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(s.company().as_uuid())
            .bind(s.tool.agent)
            .fetch_one(s.pool())
            .await
            .unwrap(),
    )
}

/// A direct thread with the agent that `person` takes part in.
async fn direct_thread_of(
    s: &CallSetup,
    agent: crate::entities::transport::PrincipalId,
    person: Uuid,
) -> RelatedAssociation {
    let thread = Uuid::new_v4();
    sqlx::query("INSERT INTO threads(id, company_id, principal_id, subject) VALUES($1, $2, $3, 'Ask the Builder')")
        .bind(thread)
        .bind(s.company().as_uuid())
        .bind(agent.as_uuid())
        .execute(s.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO thread_principals(company_id, target_principal_id, thread_id, principal_id, role) \
         VALUES($1, $2, $3, $4, 'author')",
    )
    .bind(s.company().as_uuid())
    .bind(agent.as_uuid())
    .bind(thread)
    .bind(person)
    .execute(s.pool())
    .await
    .unwrap();
    RelatedAssociation::Thread {
        target: crate::entities::address::AddressTarget::Principal(agent),
        thread_id: RelatedThreadId::new(thread),
    }
}

async fn assert_manual_actor(s: &CallSetup, claim: &ClaimedWorkflow, user: Uuid) {
    let (actor, ordinary): (Uuid, bool) = sqlx::query_as(
        "SELECT actor_id,
                num_nonnulls(actor_standin_principal_id,actor_standin_membership_id,origin_sandbox_control_id)=0
           FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(s.company().as_uuid())
    .bind(claim.fence.scope.run.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!((actor, ordinary), (user, true));
}

/// fix-review 1.1: two people talk to the same agent on its direct address. A run working for
/// Alice finds no failed run in her thread, and must not fall back to Bob's private thread, by
/// `latest_failed` or by id. The owner, who may open both threads, reads Bob's failed run.
#[tokio::test]
async fn run_diagnostics_tool_reads_only_conversations_its_person_may_open() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let agent = agent_principal_of(&s).await;
    // Manual admission requires the agent's management role. A nonowner admin
    // can start the workflow while direct-thread visibility still follows participation.
    let alice_user = super::support::member(&s.tool.fixture, "admin").await;
    let bob_user = super::support::member(&s.tool.fixture, "admin").await;
    let alice_principal = principal_of(&s, alice_user).await;
    let bob_principal = principal_of(&s, bob_user).await;
    let alice_thread = direct_thread_of(&s, agent, alice_principal).await;
    let bob_thread = direct_thread_of(&s, agent, bob_principal).await;
    let visible: (bool, bool, bool) = sqlx::query_as(
        "SELECT direct_thread_can_view($1,$2,$3,$5),
                direct_thread_can_view($1,$2,$4,$5),
                direct_thread_can_view($1,$2,$4,$6)",
    )
    .bind(s.company().as_uuid())
    .bind(agent.as_uuid())
    .bind(alice_thread.thread_id().unwrap().as_uuid())
    .bind(bob_thread.thread_id().unwrap().as_uuid())
    .bind(alice_principal)
    .bind(bob_principal)
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(visible, (true, false, true));

    let bob_failed = admit_and_claim_as(
        &s,
        bob_thread,
        "private-bob-failed",
        WorkflowActor::authenticated(bob_user).unwrap(),
    )
    .await;
    assert_manual_actor(&s, &bob_failed, bob_user).await;
    fail_claimed_with_tool_trail(
        &s,
        &bob_failed,
        "plan_blueprint",
        json!({"document": {"unit": {"slug": "bobs-private-plan"}}}),
        json!({"error": {"code": "blueprint.invalid", "message": "bob's refusal"}}),
        "agent.budget",
    )
    .await;
    let bob_run = bob_failed.fence.scope.run.as_uuid().to_string();

    let alice_caller = admit_and_claim_as(
        &s,
        alice_thread,
        "private-alice-caller",
        WorkflowActor::authenticated(alice_user).unwrap(),
    )
    .await;
    assert_manual_actor(&s, &alice_caller, alice_user).await;
    let latest = invoke_direct(&s, &alice_caller, json!({"latest_failed": true})).await;
    assert_eq!(
        latest["error"]["code"], RUN_DIAGNOSTICS_NOT_FOUND,
        "{latest}"
    );
    let by_id = invoke_direct(&s, &alice_caller, json!({"run_id": bob_run})).await;
    assert_eq!(by_id["error"]["code"], RUN_DIAGNOSTICS_NOT_FOUND, "{by_id}");

    // The fixture's actor owns the company and may open every direct thread.
    let owner_caller = admit_and_claim(&s, alice_thread, "private-owner-caller").await;
    let owned = invoke_direct(&s, &owner_caller, json!({"latest_failed": true})).await;
    assert_eq!(owned["diagnostics"]["run_id"], bob_run, "{owned}");
    assert!(
        owned["diagnostics"]["content_notice"].is_string(),
        "{owned}"
    );

    // The reported scenario through the production entry point (fix-review 1.1 step 1): the
    // Builder's model asks for Bob's run in a turn it runs for Alice, through
    // `WorkflowAgentRuntime`, and the tool result the model sees is the uniform refusal. The
    // direct callers above finish first, so the binding has a slot for this one.
    for done in [&alice_caller, &owner_caller] {
        s.p()
            .complete_io(FencedWorkflowResult {
                fence: done.fence,
                output: json!("ok"),
                policy: lease(),
            })
            .await
            .unwrap()
            .expect("the direct caller completes");
    }
    // As in production, the run keeps its configured actor (here the owner, who may open every
    // thread) and works for the author of the message that admitted it: Alice.
    let model_caller = admit_and_claim(&s, alice_thread, "private-alice-model").await;
    admitted_by_message_of(&s, &model_caller, principal_of(&s, alice_user).await).await;
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_RUN_DIAGNOSTICS, json!({"run_id": bob_run})),
        LlmTurn::text("\"refused\""),
    ])
    .await;
    register_scripted_agent_base_url(s.tool.agent, &llm.base_url);
    let runtime = s.tool.runtime();
    let outcome = Box::pin(runtime.execute(&kind(), &model_caller)).await;
    let WorkflowHandlerOutcome::Completed(Ok(_)) = outcome else {
        panic!("the Builder turn should finish after the refusal: {outcome:?}");
    };
    let _offered = llm.requests.recv().await.unwrap();
    let second = llm.requests.recv().await.unwrap();
    let tool_message = second["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "tool")
        .expect("the diagnostics tool result");
    let seen: Value = serde_json::from_str(tool_message["content"].as_str().unwrap()).unwrap();
    assert_eq!(seen["error"]["code"], RUN_DIAGNOSTICS_NOT_FOUND, "{seen}");
    assert!(
        !tool_message["content"]
            .as_str()
            .unwrap()
            .contains("bob's refusal"),
        "Bob's thread content never reaches Alice's turn"
    );
}

/// fix-review 1.4: a run with more executions than the window returns the newest ones, so the
/// failing step is there, and says how many older ones it left out.
#[tokio::test]
async fn run_diagnostics_tool_window_keeps_the_failing_step_of_a_long_run() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "long-runs").await;
    let desk = desk_in_unit(&s, unit, "long-desk").await;
    let failed = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "long-run-failed",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &failed,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "the failing call"}}),
        "agent.budget",
    )
    .await;
    // Sixty earlier, unactivated executions of the same run: the failing one stays the newest.
    sqlx::query(
        "INSERT INTO workflow_executions \
         SELECT (jsonb_populate_record(NULL::workflow_executions, to_jsonb(execution) \
             || jsonb_build_object('id', gen_random_uuid(), 'activation', 1000 + n, \
                'step_id', 'earlier', \
                'created_at', execution.created_at - make_interval(secs => 100 - n), \
                'activated_at', NULL, 'frozen_inputs', NULL, 'frozen_choice', NULL, \
                'completed_at', NULL, 'committed_output', NULL, 'committed_route', NULL, \
                'route_target', NULL, 'successor_execution_id', NULL))).* \
           FROM workflow_executions AS execution, generate_series(1, 60) AS n \
          WHERE execution.company_id = $1 AND execution.id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(failed.fence.scope.execution.as_uuid())
    .execute(s.pool())
    .await
    .unwrap();

    let caller = s.claim_from(desk, "long-run-caller").await;
    let res = invoke_direct(
        &s,
        &caller,
        json!({"run_id": failed.fence.scope.run.as_uuid().to_string()}),
    )
    .await;
    let steps = res["diagnostics"]["steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 50, "{res}");
    let last = steps.last().unwrap();
    assert_eq!(
        last["execution_id"],
        failed.fence.scope.execution.as_uuid().to_string(),
        "{res}"
    );
    assert_eq!(
        last["tool_calls"]["calls"][0]["error_message"],
        "the failing call"
    );
    assert_eq!(res["diagnostics"]["omitted_before"], 11, "{res}");
    assert_eq!(res["diagnostics"]["truncated"], true);
}

/// fix-review 1.3: the payload is read before the fence. While a read is between its checks and
/// its load, the company row the fence locks stays free for every other lease in the company.
#[tokio::test]
async fn run_diagnostics_tool_reads_without_holding_the_company_row() {
    let s = Box::pin(CallSetup::with_tools(
        destination(None),
        &[AgentBuiltinTool::ReadRunDiagnostics],
    ))
    .await;
    let root = s.p().test_root_unit(s.company().as_uuid()).await;
    let unit = create_unit(&s, root, "unlocked").await;
    let desk = desk_in_unit(&s, unit, "unlocked-desk").await;
    let failed = admit_and_claim(
        &s,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        "unlocked-failed",
    )
    .await;
    fail_claimed_with_tool_trail(
        &s,
        &failed,
        "plan_blueprint",
        json!({}),
        json!({"error": {"code": "blueprint.invalid", "message": "unlocked"}}),
        "agent.budget",
    )
    .await;
    let caller = s.claim_from(desk, "unlocked-caller").await;
    let target = failed.fence.scope.run.as_uuid();
    let (entered, release) = super::run_diagnostics::test_hooks::arm_before_load(target);
    let p = s.p().clone();
    let fence = caller.fence;
    let origin = call_origin(&s);
    let read = tokio::spawn(async move {
        p.read_run_diagnostics(
            fence,
            RunDiagnosticsToolCall {
                origin,
                arguments: json!({"run_id": target.to_string()}),
            },
        )
        .await
    });
    entered.notified().await;
    let mut tx = s.pool().begin().await.unwrap();
    let locked: Result<Option<i32>, _> =
        sqlx::query_scalar("SELECT 1 FROM companies WHERE id = $1 FOR NO KEY UPDATE NOWAIT")
            .bind(s.company().as_uuid())
            .fetch_optional(&mut *tx)
            .await;
    tx.rollback().await.unwrap();
    release.notify_one();
    let observation = read.await.unwrap().unwrap();
    assert!(
        locked.is_ok(),
        "the company row is locked during the read: {locked:?}"
    );
    let AgentToolObservation::Completed(value) = observation else {
        panic!("read_run_diagnostics must complete");
    };
    assert_eq!(
        value["diagnostics"]["run_id"],
        target.to_string(),
        "{value}"
    );
}
