//! Plan 09 p04 B1 `room_budget_*` over every model path under a room root (gate 09R-P04-D1 r4
//! D1.6, verification plan; 09R-P04-B1-R1-F1 items 2 and 3): model-only steps (`ai.classify`,
//! `decision.agent`), a `workflow.call` child and a `channel.call` child count toward the
//! discussion's allowance and are refused by it before their provider, and Jev is refused the same
//! way.
use super::*;
use crate::application::workflow::channel_reply::ChannelReplyContract;

/// The shipped automatic final reply, made room-ready, with `step` run first under `id`.
fn reply_after(id: &str, step: Value) -> (Value, ChannelReplyContract) {
    let example =
        crate::application::workflow::channel_reply::examples::response_examples().remove(0);
    let mut source = example.source;
    room_ready_output(&mut source, "start");
    source["steps"][id] = step;
    source["entry"] = json!(id);
    (source, example.contract)
}

/// A model-only step of `kind` for `agent` on the triggering message, continuing to `start`.
fn model_only(kind: &str, agent: &str) -> Value {
    let with = json!({"agent": {"literal": agent},
        "context": {"object": {"message": {"ref": "/input/message"}}}});
    match kind {
        "ai.classify" => {
            let mut with = with;
            with["output_schema"] =
                json!({"literal": {"type": "string", "enum": ["support", "sales"]}});
            json!({"type": kind, "with": with, "routes": {"success": "start"}})
        }
        "decision.agent" => {
            let mut with = with;
            with["data_schema"] = json!({"literal": {"type": "string", "maxLength": 64}});
            json!({"type": kind, "with": with,
                "routes": {"choices": {"continue": "start", "revise": "start"}}})
        }
        other => panic!("not a model-only step: {other}"),
    }
}

/// Every usage row charged to the turn's root, as `(run, settled tokens)`.
async fn root_usage(d: &Deployment, root: Uuid) -> Vec<(Uuid, i64)> {
    sqlx::query_as(
        "SELECT run_id, COALESCE(input_tokens, 0)::bigint + COALESCE(output_tokens, 0)::bigint \
         FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2 AND settled_at IS NOT NULL \
         ORDER BY requested_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(root)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// The inspection read's settled tokens for the thread's only discussion.
async fn settled_in(d: &Deployment, room: Uuid, thread: Uuid) -> i64 {
    let inspected = ChannelPersistence::room_discussions(
        d.p(),
        d.fixture.target.company.as_uuid(),
        room,
        thread,
        50,
    )
    .await
    .unwrap();
    assert_eq!(inspected.len(), 1);
    inspected[0].tokens_settled
}

/// Wait for the thread's turns to settle, then return them.
async fn settled_turns(d: &Deployment, thread: Uuid, expected: usize) -> Vec<LimitRow> {
    Box::pin(d.run_until("the thread's turns settled", async || {
        let turns = thread_turns(d, thread).await;
        turns.len() == expected
            && turns
                .iter()
                .all(|turn| !matches!(turn.state.as_str(), "queued" | "active" | "cancelling"))
    }))
    .await;
    thread_turns(d, thread).await
}

/// How a turn ended: its member, state and reason.
#[derive(Debug, PartialEq, Eq)]
struct TurnOutcome<'a> {
    member: Uuid,
    state: &'a str,
    reason: Option<&'a str>,
}

fn ended<'a>(member: Uuid, state: &'a str, reason: Option<&'a str>) -> TurnOutcome<'a> {
    TurnOutcome {
        member,
        state,
        reason,
    }
}

fn outcomes(turns: &[LimitRow]) -> Vec<TurnOutcome<'_>> {
    turns
        .iter()
        .map(|turn| ended(turn.member, &turn.state, turn.reason.as_deref()))
        .collect()
}

/// The first agent answers with 120,000 tokens of reported use and hands over to `second`, so
/// what is left (under 8,000) cannot hold any of the second agent's calls.
fn spending_first() -> crate::services::test_support::ScriptedExchange {
    answering(answer_reporting(
        json!({"body": "Over to you", "mentions": ["agent SECOND"]}),
        120_000,
    ))
}

/// After the 120,000-token first turn, the second agent's turn is cancelled `room.token_limit` and
/// the discussion is `exhausted`.
async fn assert_spent(d: &Deployment, thread: Uuid, first: Uuid, second: Uuid) {
    let turns = settled_turns(d, thread, 2).await;
    assert_eq!(
        outcomes(&turns),
        vec![
            ended(first, "completed", Some("room.replied")),
            ended(second, "cancelled", Some("room.token_limit")),
        ]
    );
    let stopped = discussions(d, thread).await;
    assert_eq!(
        (stopped[0].state.as_str(), stopped[0].stop_reason.as_deref()),
        ("exhausted", Some("room.token_limit"))
    );
}

/// `ai.classify` and `decision.agent` steps of a room agent's own workflow: in a fresh discussion
/// the step's call is charged to the turn's root and the inspection read counts it; after a turn
/// that left less than the step's reservation, the step is refused before its provider and the
/// discussion stops.
#[tokio::test]
async fn room_budget_model_only_steps_under_a_room_root_count_toward_and_are_refused_by_the_allowance()
 {
    for (kind, answer) in [
        ("ai.classify", r#""support""#.to_string()),
        (
            "decision.agent",
            json!({"choice": "continue", "data": "approved"}).to_string(),
        ),
    ] {
        let d = Box::pin(Deployment::new(vec![])).await;
        let first_llm =
            crate::services::test_support::scripted_scenario(vec![spending_first()]).await;
        let mut second_llm = crate::services::test_support::scripted_scenario(vec![answering(
            crate::services::test_support::ScriptedResponse::turn(LlmTurn::text(answer), 0),
        )])
        .await;
        scripted_agent(&d, "first", &first_llm.base_url).await;
        scripted_agent(&d, "second", &second_llm.base_url).await;
        let (source, contract) = reply_after("model", model_only(kind, "second"));
        Box::pin(own_workflow(
            &d,
            "second",
            source,
            contract,
            BTreeMap::new(),
        ))
        .await;
        let (first, second, owner) = (
            agent_principal(&d, "first").await,
            agent_principal(&d, "second").await,
            owner_principal(&d).await,
        );
        let room = open_room(&d, "steps", &[owner, first, second]).await;
        // Counted.
        let (counted, _) = ask(
            &d,
            room,
            &[(second, handle_of(&d, second).await)],
            "sort this",
        )
        .await;
        let turns = settled_turns(&d, counted, 1).await;
        assert_eq!(
            outcomes(&turns),
            vec![ended(second, "completed", Some("room.replied"))],
            "{kind}"
        );
        assert_eq!(
            second_llm.observed().len(),
            1,
            "{kind}: the step called its model"
        );
        let root = turn_runs(&d, counted).await[0].run_id.unwrap();
        let charged = root_usage(&d, root).await;
        assert_eq!(charged.len(), 1, "{kind}: {charged:?}");
        assert_eq!(
            settled_in(&d, room, counted).await,
            charged[0].1,
            "{kind}: the discussion counts the step's call"
        );
        // Refused.
        let (spent, _) = ask(&d, room, &[(first, handle_of(&d, first).await)], "start").await;
        assert_spent(&d, spent, first, second).await;
        assert!(
            second_llm.observed().is_empty(),
            "{kind}: the refused step reached its provider"
        );
    }
}

/// A child workflow whose only step classifies its `text` input as `agent`.
fn classifying_child(agent: &str) -> Value {
    json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": {"type": "object", "properties": {"text": {"type": "string", "maxLength": 16384}},
            "required": ["text"], "additionalProperties": false},
        "parameter_schema": {"type": "object", "additionalProperties": false},
        "output_schema": {"type": "string", "enum": ["support", "sales"]},
        "resources": [],
        "entry": "classify",
        "steps": {"classify": {"type": "ai.classify", "with": {
            "agent": {"literal": agent},
            "context": {"object": {"text": {"ref": "/input/text"}}},
            "output_schema": {"literal": {"type": "string", "enum": ["support", "sales"]}}},
            "routes": {"success": "$end"}}},
        "limits": {"max_steps": 10, "max_context_bytes": 65536}
    })
}

/// Nested model work, `workflow.call`: the room agent's own workflow calls a child whose step uses
/// the model. The child shares the turn's root, so its call is charged there and counted by the
/// discussion; after a spent turn the child's call is refused before its provider and stops the
/// discussion.
#[tokio::test]
async fn room_budget_a_workflow_call_child_under_a_room_root_counts_toward_and_is_refused_by_the_allowance()
 {
    let d = Box::pin(Deployment::new(vec![])).await;
    let first_llm = crate::services::test_support::scripted_scenario(vec![spending_first()]).await;
    let mut second_llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(LlmTurn::text(r#""sales""#), 0),
    )])
    .await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (child, version) = d
        .publish_company_workflow(classifying_child("second"))
        .await;
    let (source, contract) = reply_after(
        "call",
        json!({"type": "workflow.call", "child_workflow_id": child.to_string(),
            "child_version_id": version.to_string(),
            "with": {"input": {"object": {"text": {"ref": "/input/message"}}}},
            "routes": {"success": "start"}}),
    );
    Box::pin(own_workflow(
        &d,
        "second",
        source,
        contract,
        BTreeMap::new(),
    ))
    .await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "children", &[owner, first, second]).await;
    let (counted, _) = ask(
        &d,
        room,
        &[(second, handle_of(&d, second).await)],
        "sort this",
    )
    .await;
    let turns = settled_turns(&d, counted, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(second, "completed", Some("room.replied"))]
    );
    assert_eq!(second_llm.observed().len(), 1, "the child called its model");
    let root = turn_runs(&d, counted).await[0].run_id.unwrap();
    let charged = root_usage(&d, root).await;
    assert_eq!(charged.len(), 1, "{charged:?}");
    assert_ne!(charged[0].0, root, "the call is the child's own run's");
    assert_eq!(settled_in(&d, room, counted).await, charged[0].1);
    let (spent, _) = ask(&d, room, &[(first, handle_of(&d, first).await)], "start").await;
    assert_spent(&d, spent, first, second).await;
    assert!(
        second_llm.observed().is_empty(),
        "the refused child reached its provider"
    );
    let children: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_runs AS run JOIN workflow_run_budgets AS link \
           ON link.company_id = run.company_id AND link.run_id = run.id \
         JOIN room_turns AS turn ON turn.company_id = link.company_id AND turn.run_id = link.root_run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 AND run.id <> link.root_run_id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(spent)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        children, 1,
        "the refusal happened in the child, under the room root"
    );
}

/// Nested model work, `channel.call` (and D1.2's `RoomCapture::UnderRoot`, D1.4's return-only
/// delegation, and a step's second entry restoring its frozen remainder): the room agent asks a
/// desk with the built-in call tool. The desk's run is a child of the turn's root, captured as
/// under a room, so its model call is charged to the root and counted by the discussion. In a
/// second discussion the agent's own call reports 115,000 tokens, so the desk child's call cannot
/// fit: it is refused before the desk's provider and the discussion stops.
#[tokio::test]
async fn room_budget_a_channel_call_child_under_a_room_root_counts_toward_and_is_refused_by_the_allowance()
 {
    let mut d = Box::pin(Deployment::new(vec![LlmTurn::text(r#""support""#)])).await;
    let (desk_source, desk_contract) = reply_after("model", model_only("ai.classify", "assistant"));
    let binding = d.bind(desk_source, Some(MessageTrigger::Any)).await;
    d.configure_response(binding, desk_contract, None).await;
    public_desk(&d).await;
    let call = |body: &str| {
        LlmTurn::tool_call(
            "channel__call",
            json!({"channel_id": d.channel.to_string(), "content": {"body": body}}),
        )
    };
    let mut caller_llm = crate::services::test_support::scripted_scenario(vec![
        answering(crate::services::test_support::ScriptedResponse::turn(
            call("please sort this"),
            0,
        )),
        answering(crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "The desk says support"}).to_string()),
            1,
        )),
        answering(turn_reporting(call("and this one"), 115_000)),
    ])
    .await;
    agent_with_tools(
        &d,
        "caller",
        &caller_llm.base_url,
        "Ask the desk when needed.",
        vec![crate::entities::agent_capability::AgentBuiltinTool::ChannelCall],
    )
    .await;
    let (caller, owner) = (
        agent_principal(&d, "caller").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "calls", &[owner, caller]).await;
    let handle = handle_of(&d, caller).await;
    let (counted, _) = ask(&d, room, &[(caller, handle.clone())], "ask the desk").await;
    let turns = settled_turns(&d, counted, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(caller, "completed", Some("room.replied"))]
    );
    let seen = caller_llm.observed();
    assert_eq!(seen.len(), 2);
    let desk = d.llm.observed();
    assert_eq!(desk.len(), 1, "the desk child called its model");
    // D1.4: only the desk's reviewed return enters the room run; the desk's own model transcript
    // (its system instructions) does not.
    let returned = seen[1].to_string();
    assert!(returned.contains("Completed"), "the desk's answer returned");
    let desk_system = desk[0]["messages"][0]["content"].to_string();
    assert!(desk_system.len() > 20, "{desk_system}");
    assert!(
        !returned.contains(desk_system.trim_matches('"')),
        "the desk's transcript stayed in the desk"
    );
    let root = turn_runs(&d, counted).await[0].run_id.unwrap();
    let charged = root_usage(&d, root).await;
    assert_eq!(
        charged.len(),
        3,
        "two calls of the turn, one of the desk child: {charged:?}"
    );
    assert_eq!(
        charged.iter().filter(|(run, _)| *run != root).count(),
        1,
        "{charged:?}"
    );
    assert_eq!(
        settled_in(&d, room, counted).await,
        charged.iter().map(|(_, tokens)| tokens).sum::<i64>()
    );
    // A step's second entry after its own first call (D1.6 restore, R3): the caller's step parked
    // on the desk child and re-entered for its second call, which the strict reader
    // `agent_history_preparation_valid` admits only with the remainder it froze restored.
    let stops = stop_reasons(&d, root).await;
    assert!(
        stops
            .iter()
            .any(|stop| stop.as_deref() == Some("child_parked")),
        "the caller's step parked on the child and entered again: {stops:?}"
    );
    let frozen: Option<Value> = sqlx::query_scalar(
        "SELECT frozen_preparation->'room_tokens_left' FROM agent_history_exchanges \
         WHERE company_id = $1 AND run_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(root)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(
        frozen.is_some_and(|left| left.is_u64()),
        "the remainder stays frozen"
    );
    let (spent, _) = ask(&d, room, &[(caller, handle)], "and another").await;
    let turns = settled_turns(&d, spent, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(caller, "cancelled", Some("room.token_limit"))]
    );
    assert_eq!(
        caller_llm.observed().len(),
        1,
        "only the caller's own call ran"
    );
    assert!(
        d.llm.observed().is_empty(),
        "the refused desk child reached its provider"
    );
    let stopped = discussions(&d, spent).await;
    assert_eq!(
        (stopped[0].state.as_str(), stopped[0].stop_reason.as_deref()),
        ("exhausted", Some("room.token_limit"))
    );
    // The refused desk child names the limit (unless the room pass cancelled it first, R3-S1).
    let root = turn_runs(&d, spent).await[0].run_id.unwrap();
    let child = only_child(&d, root).await;
    let codes = attempt_codes(&d, child).await;
    eprintln!("rig room refusal attempt codes: {codes:?}");
    // R3-S1: the room pass may cancel the child before its attempt records the code; then the
    // child ends cancelled with no attempt code. Either way no other code is recorded.
    if codes.is_empty() {
        assert_eq!(run_state(&d, child).await, "cancelled");
    } else {
        assert!(
            codes.iter().all(|code| code == "agent.room_token_limit"),
            "{codes:?}"
        );
    }
}

/// `run`'s state.
async fn run_state(d: &Deployment, run: Uuid) -> String {
    sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(run)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

/// The stop reasons of `run`'s attempts, oldest first.
async fn stop_reasons(d: &Deployment, run: Uuid) -> Vec<Option<String>> {
    sqlx::query_scalar(
        "SELECT attempt.stop_reason FROM task_attempts AS attempt \
         JOIN background_tasks AS job ON job.id = attempt.task_id \
         JOIN workflow_executions AS execution \
           ON (execution.company_id, execution.id) = (job.company_id, job.workflow_execution_id) \
         WHERE execution.company_id = $1 AND execution.run_id = $2 ORDER BY attempt.started_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// The one child run under `root`.
async fn only_child(d: &Deployment, root: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT run_id FROM workflow_run_budgets WHERE company_id = $1 AND root_run_id = $2 AND run_id <> $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(root)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// Open the deployment's desk to calls from any agent, as the desk-call fixtures do.
async fn public_desk(d: &Deployment) {
    sqlx::query("UPDATE channels SET access_mode = 'public' WHERE company_id = $1 AND id = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(d.channel)
        .execute(d.p().pool())
        .await
        .unwrap();
}

/// The attempt failure codes recorded for `run`'s executions.
async fn attempt_codes(d: &Deployment, run: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT attempt.workflow_failure_code FROM task_attempts AS attempt \
         JOIN background_tasks AS job ON job.id = attempt.task_id \
         JOIN workflow_executions AS execution \
           ON (execution.company_id, execution.id) = (job.company_id, job.workflow_execution_id) \
         WHERE execution.company_id = $1 AND execution.run_id = $2 \
           AND attempt.workflow_failure_code IS NOT NULL",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// Jev under a room root (G2). An agent's own workflow is provisioned and declares no resource
/// slots, so Jev reaches a room only through a desk whose workflow evaluates with it: the room
/// agent asks that desk with `channel.call`, after its own call reported 115,000 tokens. The desk
/// child's Jev reservation (its bounded request, as for rig) cannot fit what is left and is refused
/// in `admit_on` before any provider request: nothing is admitted or reserved for it, the turn is
/// cancelled `room.token_limit` and the discussion is `exhausted`. The child's attempt records
/// `jev.room_token_limit` unless the room pass cancelled the run first (R3-S1), which leaves no
/// attempt code; no other code may appear.
#[tokio::test]
async fn room_budget_a_jev_desk_child_under_a_room_root_is_refused_before_its_provider() {
    use crate::application::workflow::jev::JevConnections;
    let mut d = Box::pin(Deployment::new(vec![])).await;
    let connection = d
        .p()
        .create_jev(
            d.fixture.target.company,
            d.fixture.target.actor,
            crate::application::workflow::jev::JevConnectionWrite {
                enabled: true,
                models: [crate::application::workflow::jev::JevModel::parse("jev-1.14.0").unwrap()]
                    .into(),
                secret: secrecy::SecretString::from("fixture-jev-secret"),
            },
        )
        .await
        .unwrap();
    let example: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("jev.evaluate")
            .unwrap()
            .source,
    )
    .unwrap();
    let mut step = example["steps"]["start"].clone();
    step["routes"] = json!({"success": "start"});
    let (mut desk_source, desk_contract) = reply_after("evaluate", step);
    desk_source["resources"] = example["resources"].clone();
    d.resources.insert(
        crate::domain::workflow::ResourceName::parse("service").unwrap(),
        crate::domain::workflow::RuntimeResourceId::new(connection.id),
    );
    let binding = d.bind(desk_source, Some(MessageTrigger::Any)).await;
    d.configure_response(binding, desk_contract, None).await;
    public_desk(&d).await;
    let caller_llm =
        crate::services::test_support::scripted_scenario(vec![answering(turn_reporting(
            LlmTurn::tool_call(
                "channel__call",
                json!({"channel_id": d.channel.to_string(), "content": {"body": "Payment failed"}}),
            ),
            115_000,
        ))])
        .await;
    agent_with_tools(
        &d,
        "caller",
        &caller_llm.base_url,
        "Ask the desk when needed.",
        vec![crate::entities::agent_capability::AgentBuiltinTool::ChannelCall],
    )
    .await;
    let (caller, owner) = (
        agent_principal(&d, "caller").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "jev", &[owner, caller]).await;
    let (spent, _) = ask(
        &d,
        room,
        &[(caller, handle_of(&d, caller).await)],
        "triage this",
    )
    .await;
    let turns = settled_turns(&d, spent, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(caller, "cancelled", Some("room.token_limit"))]
    );
    let stopped = discussions(&d, spent).await;
    assert_eq!(
        (stopped[0].state.as_str(), stopped[0].stop_reason.as_deref()),
        ("exhausted", Some("room.token_limit"))
    );
    let root = turn_runs(&d, spent).await[0].run_id.unwrap();
    let child = only_child(&d, root).await;
    let count = async |sql: &str| -> i64 {
        sqlx::query_scalar(sql)
            .bind(d.fixture.target.company.as_uuid())
            .bind(child)
            .fetch_one(d.p().pool())
            .await
            .unwrap()
    };
    assert_eq!(
        count(
            "SELECT count(*) FROM workflow_jev_invocations WHERE company_id = $1 AND run_id = $2"
        )
        .await,
        0,
        "no Jev request was admitted"
    );
    assert_eq!(
        count("SELECT count(*) FROM model_usage_calls WHERE company_id = $1 AND run_id = $2").await,
        0,
        "nothing was reserved for the refused call"
    );
    let codes = attempt_codes(&d, child).await;
    eprintln!("jev room refusal attempt codes: {codes:?}");
    // R3-S1: the room pass may cancel the child before its attempt records the code; then the
    // child ends cancelled with no attempt code. Either way no other code is recorded.
    if codes.is_empty() {
        assert_eq!(run_state(&d, child).await, "cancelled");
    } else {
        assert!(
            codes.iter().all(|code| code == "jev.room_token_limit"),
            "{codes:?}"
        );
    }
}

/// 06A journey 6, goal caps stay separate and effective (09R-P06-B2-R1-F2): a room in a unit under
/// a goal whose total cap is spent refuses a person's request `budget.goal_exhausted` before any
/// provider call.
#[tokio::test]
async fn room_budget_a_spent_goal_cap_refuses_the_room_turn_before_its_provider() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let caller_llm = crate::services::test_support::scripted_scenario(Vec::new()).await;
    Box::pin(scripted_agent(&d, "goalie", &caller_llm.base_url)).await;
    let (agent, owner) = (
        agent_principal(&d, "goalie").await,
        owner_principal(&d).await,
    );
    let goal = super::goals::unit_under(&d, "capped", None, "goal").await;
    let team = super::goals::unit_under(&d, "capped-team", Some(goal), "standing").await;
    let room = room_in(&d, "capped-room", team, &[owner, agent]).await;
    crate::application::use_cases::company::CompanyPersistence::set_unit_budget(
        d.p(),
        d.fixture.target.actor.user_id(),
        d.fixture.target.company.as_uuid(),
        goal,
        "total",
        1,
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO goal_spend (company_id, goal_unit_id, unit_id, spent_micros) VALUES ($1, $2, $2, 5)",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(goal)
    .execute(d.p().pool())
    .await
    .unwrap();
    let (thread, _) = ask(&d, room, &[(agent, handle_of(&d, agent).await)], "go").await;
    let turns = settled_turns(&d, thread, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(agent, "refused", Some("budget.goal_exhausted"))]
    );
    assert_eq!(caller_llm.finish().await.unwrap(), 0, "no provider call");
}

/// 06A journey 5, authorized delegated work appears in 08's rollup (09R-P06-B2-R1-F3): a room in
/// a goal's unit asks a desk with `channel.call`; the desk's child run records the goal and the
/// goal's rollup counts the room turn's run and the delegated child.
#[tokio::test]
async fn room_budget_delegated_desk_work_from_a_goal_room_appears_in_the_goal_rollup() {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(r#""support""#)])).await;
    let (desk_source, desk_contract) = reply_after("model", model_only("ai.classify", "assistant"));
    let binding = d.bind(desk_source, Some(MessageTrigger::Any)).await;
    d.configure_response(binding, desk_contract, None).await;
    public_desk(&d).await;
    let caller_llm = crate::services::test_support::scripted_scenario(vec![
        answering(crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::tool_call(
                "channel__call",
                json!({"channel_id": d.channel.to_string(), "content": {"body": "please sort this"}}),
            ),
            0,
        )),
        answering(crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "The desk says support"}).to_string()),
            1,
        )),
    ])
    .await;
    agent_with_tools(
        &d,
        "delegator",
        &caller_llm.base_url,
        "Ask the desk when needed.",
        vec![crate::entities::agent_capability::AgentBuiltinTool::ChannelCall],
    )
    .await;
    let (caller, owner) = (
        agent_principal(&d, "delegator").await,
        owner_principal(&d).await,
    );
    let goal = super::goals::unit_under(&d, "delegating", None, "goal").await;
    let team = super::goals::unit_under(&d, "delegating-team", Some(goal), "standing").await;
    let room = room_in(&d, "delegating-room", team, &[owner, caller]).await;
    let (thread, _) = ask(
        &d,
        room,
        &[(caller, handle_of(&d, caller).await)],
        "ask the desk",
    )
    .await;
    let turns = settled_turns(&d, thread, 1).await;
    assert_eq!(
        outcomes(&turns),
        vec![ended(caller, "completed", Some("room.replied"))]
    );
    let root = turn_runs(&d, thread).await[0].run_id.unwrap();
    let goals: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, goal_unit_id FROM workflow_runs WHERE company_id = $1 AND (id = $2 OR parent_run_id = $2) \
         ORDER BY created_at",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(root)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    let rollup = crate::adapters::persistence::test_support::department_use_cases(d.p())
        .goal_rollup(
            d.fixture.target.actor.user_id(),
            d.fixture.target.company.as_uuid(),
            crate::entities::department::DepartmentId::new(goal),
        )
        .await
        .unwrap();
    assert_eq!(
        goals.len(),
        2,
        "the turn's run and its desk child: {goals:?}"
    );
    assert!(
        goals.iter().all(|(_, recorded)| *recorded == Some(goal)),
        "the delegated child records the room's goal: {goals:?}"
    );
    assert_eq!(rollup.runs_counted, 2, "{rollup:?}");
    let succeeded = |unit: Uuid| {
        rollup
            .units
            .iter()
            .filter(|row| row.unit == unit)
            .map(|row| row.succeeded)
            .sum::<i64>()
    };
    let desk_unit: Uuid =
        sqlx::query_scalar("SELECT department_id FROM channels WHERE company_id = $1 AND id = $2")
            .bind(d.fixture.target.company.as_uuid())
            .bind(d.channel)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    assert_eq!(
        (succeeded(team), succeeded(desk_unit)),
        (1, 1),
        "the room's unit and the desk's unit each did one run of the goal: {rollup:?}"
    );
    assert_eq!(rollup.calls.done, 1, "the call is counted: {rollup:?}");
    assert_eq!(caller_llm.finish().await.unwrap(), 2);
}
