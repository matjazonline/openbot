//! Plan 09 p04 gate 09R-P04-D1 D1.6: in a room, history is the newest exchanges that also fit
//! what the discussion has left, and the allowance alone never fails preparation.
use super::*;
use crate::services::harness::runs::{LogicalSeed, LogicalSeedPair};

fn agent_run() -> PreparedAgent {
    PreparedAgent::new(
        selection(vec![]),
        &inputs(),
        PreparedStep::AgentRun { targets: vec![] },
    )
    .unwrap()
}

fn seed(bytes: usize) -> LogicalSeed {
    LogicalSeed::new(vec![LogicalSeedPair {
        input: json!({"role":"user","text":"x".repeat(bytes)}),
        output: json!([null, "old answer"]),
    }])
    .unwrap()
}

fn budget_error(result: crate::app_error::AppResult<impl std::fmt::Debug>) -> bool {
    matches!(
        result,
        Err(crate::app_error::AppError::Execution(
            crate::app_error::ExecutionFailure::Budget
        ))
    )
}

#[test]
fn room_budget_history_is_trimmed_to_what_the_discussion_has_left() {
    let open = agent_run();
    let empty = open.history_budget(&LogicalSeed::default()).unwrap();
    let base = empty.mandatory_tokens + empty.reserved_output_tokens;
    // Off rooms the same exchange fits the model's request limit.
    let history = seed(4_000);
    let unbounded = open.history_budget(&history).unwrap();
    assert!(unbounded.history_tokens > 8_000);
    // With exactly room for the exchange it fits, and the limit is what the discussion has left.
    let exact = base + unbounded.history_tokens;
    let roomy = agent_run().with_room_tokens_left(Some(exact)).unwrap();
    assert_eq!(roomy.history_budget(&history).unwrap().request_limit, exact);
    // One token less and the selector's budget refuses it, so the exchange is left out.
    let tight = agent_run().with_room_tokens_left(Some(exact - 1)).unwrap();
    assert!(budget_error(tight.history_budget(&history)));
    assert!(tight.history_budget(&LogicalSeed::default()).is_ok());
    // A remainder above the model's own limit changes nothing.
    let rich = agent_run().with_room_tokens_left(Some(u64::MAX)).unwrap();
    assert_eq!(
        rich.history_budget(&history).unwrap().request_limit,
        unbounded.request_limit
    );
}

#[test]
fn room_budget_a_remainder_below_the_mandatory_estimate_still_prepares_with_empty_history() {
    // The floor (R3-F1): the history estimate doubles bytes and adds framing, so a remainder can
    // sit below it while the call's actual reservation still fits. Preparation must not fail or
    // stop the discussion there; it prepares with no history and the reservation check decides.
    let empty = agent_run().history_budget(&LogicalSeed::default()).unwrap();
    let floor = empty.mandatory_tokens + empty.history_tokens + empty.reserved_output_tokens;
    for left in [0, 1, floor / 2, floor - 1] {
        let prepared = agent_run().with_room_tokens_left(Some(left)).unwrap();
        let budget = prepared.history_budget(&LogicalSeed::default()).unwrap();
        assert_eq!(budget.request_limit, floor, "left {left}");
        assert!(budget_error(prepared.history_budget(&seed(1))));
        // Recall's share shrinks with it, below the size at which a recall runs at all.
        assert!(
            prepared.recall_tokens().unwrap()
                < crate::application::workflow::agent::MIN_RECALL_TOKENS
        );
    }
    // Mandatory input over the model's own limit still fails as before (agent.budget).
    let mut large = inputs();
    large["context"] = json!("x".repeat(131_072));
    let oversized = PreparedAgent::new(
        selection(vec![]),
        &large,
        PreparedStep::AgentRun { targets: vec![] },
    )
    .unwrap()
    .with_room_tokens_left(Some(u64::MAX))
    .unwrap();
    assert!(budget_error(
        oversized.history_budget(&LogicalSeed::default())
    ));
}

#[test]
fn room_budget_only_a_room_agent_run_carries_the_remainder_in_its_preparation() {
    // Off rooms the frozen preparation, and so its checkpoint identity, is unchanged.
    let desk = agent_run().spec(fence()).unwrap();
    assert!(desk.prepared.get("room_tokens_left").is_none());
    let room = agent_run()
        .with_room_tokens_left(Some(42_000))
        .unwrap()
        .spec(fence())
        .unwrap();
    assert_eq!(room.prepared["room_tokens_left"], 42_000);
    // Tool-free model steps have no history to trim and refuse the value.
    let mut classify_inputs = inputs();
    classify_inputs["output_schema"] = json!({"type":"string","enum":["support","sales"]});
    let classify = PreparedAgent::new(
        selection(vec![]).model_only(),
        &classify_inputs,
        PreparedStep::Classify,
    )
    .unwrap();
    assert!(classify.clone().with_room_tokens_left(None).is_ok());
    assert!(classify.with_room_tokens_left(Some(1)).is_err());
}
