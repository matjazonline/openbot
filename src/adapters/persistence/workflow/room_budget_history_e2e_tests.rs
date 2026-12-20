//! Plan 09 p04 B1 history under a room allowance on the production engine (gate 09R-P04-D1 r4
//! D1.6, the user's "no room cap, history trimmed to fit"; 09R-P04-B1-R1-F1 item 4): with little
//! left, a call carries only the newest exchanges that fit; with less left than the doubled
//! estimate but more than the real reservation, the call still runs on its floor.
use super::*;

/// The newest frozen preparation of `run`'s agent step.
async fn preparation(d: &Deployment, run: Uuid) -> Value {
    sqlx::query_scalar(
        "SELECT frozen_preparation FROM agent_history_exchanges WHERE company_id = $1 AND run_id = $2 \
         ORDER BY position DESC LIMIT 1",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

fn number(value: &Value) -> u64 {
    value
        .as_u64()
        .unwrap_or_else(|| panic!("not a count: {value}"))
}

/// A long answer, identifiable by `marker`.
fn long_answer(marker: &str) -> crate::services::test_support::ScriptedExchange {
    let body = format!("{marker} {}", "detail ".repeat(850));
    answering(crate::services::test_support::ScriptedResponse::turn(
        LlmTurn::text(json!({"body": body}).to_string()),
        0,
    ))
}

/// Five earlier answers of about 6,000 bytes each are the second agent's history in the thread
/// (about 12,000 estimated tokens each). A turn then reports 63,000 tokens of use and hands over,
/// leaving 65,000 (the thread's transcript alone is about 21,000 of mandatory input): the second agent's preparation freezes that remainder as its request limit,
/// keeps only the newest exchanges that fit, and its real reservation fits what is left, so the
/// call runs carrying the newest answer and not the oldest.
#[tokio::test]
async fn room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit() {
    let d = Box::pin(Deployment::new(vec![])).await;
    const EARLIER: usize = 5;
    let mut answers: Vec<_> = (1..=EARLIER)
        .map(|round| long_answer(&format!("answer-{round}")))
        .collect();
    answers.push(answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Trimmed reply"}).to_string()),
            0,
        ),
    ));
    let mut second_llm = crate::services::test_support::scripted_scenario(answers).await;
    let first_llm =
        crate::services::test_support::scripted_scenario(vec![answering(answer_reporting(
            json!({"body": "Over to you", "mentions": ["agent SECOND"]}),
            62_999,
        ))])
        .await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "history", &[owner, first, second]).await;
    let second_handle = handle_of(&d, second).await;
    let (thread, _) = ask(&d, room, &[(second, second_handle.clone())], "round 1").await;
    for round in 1..=EARLIER {
        if round > 1 {
            ask_in(
                &d,
                room,
                Some(thread),
                &[(second, second_handle.clone())],
                &format!("round {round}"),
            )
            .await;
        }
        Box::pin(d.run_until("the round answered", async || {
            thread_turns(&d, thread)
                .await
                .iter()
                .filter(|turn| turn.state == "completed")
                .count()
                == round
        }))
        .await;
    }
    assert_eq!(second_llm.observed().len(), EARLIER);
    ask_in(
        &d,
        room,
        Some(thread),
        &[(first, handle_of(&d, first).await)],
        "now you",
    )
    .await;
    Box::pin(d.run_until("the trimmed turn answered", async || {
        thread_turns(&d, thread)
            .await
            .iter()
            .filter(|turn| turn.state == "completed")
            .count()
            == EARLIER + 2
    }))
    .await;
    let requests = second_llm.observed();
    assert_eq!(requests.len(), 1, "the trimmed call ran");
    let request = requests[0].to_string();
    assert!(request.contains("answer-5"), "the newest exchange is kept");
    assert!(
        !request.contains("answer-1 "),
        "the oldest exchange is dropped"
    );
    let run = turn_runs(&d, thread).await.last().unwrap().run_id.unwrap();
    let prepared = preparation(&d, run).await;
    let left = number(&prepared["room_tokens_left"]);
    let budget = &prepared["history"]["budget"];
    assert_eq!(
        number(&budget["request_limit"]),
        left,
        "the remainder is the limit"
    );
    assert!(
        (64_000..=65_000).contains(&left),
        "about 65,000 left after the 63,000-token turn: {left}"
    );
    let omitted = number(&prepared["history"]["omitted_eligible"]);
    let seed = prepared["history"]["seed"].as_array().unwrap().len();
    assert!(
        omitted > 0 && seed > 0,
        "some exchanges kept, some dropped: seed {seed}, omitted {omitted}, budget {budget}, left {left}"
    );
    assert!(
        number(&budget["mandatory_tokens"])
            + number(&budget["history_tokens"])
            + number(&budget["reserved_output_tokens"])
            <= left
    );
    // The real reservation (request bytes plus the output reservation) fitted what was left.
    let reserved: i64 = sqlx::query_scalar(
        "SELECT reserved_input + reserved_output FROM model_usage_calls \
         WHERE company_id = $1 AND run_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(
        u64::try_from(reserved).unwrap() <= left,
        "{reserved} > {left}"
    );
    // The room timeline says so on that turn, and only there (09R-P05-D1 D1.4, R2-F3).
    let site = super::super::http::Site::on(&d).await;
    let pane = super::super::http::thread_pane(&site, site.owner, room, thread).await;
    let trimmed: Uuid = sqlx::query_scalar(
        "SELECT message_id FROM room_turns WHERE company_id = $1 AND run_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let chips = super::super::http::turns_of(&pane, trimmed);
    assert!(
        chips.contains("Earlier conversation history was left out to fit the agent's limit."),
        "{chips}"
    );
    // A prior turn can hit the normal agent ceiling as the thread grows.
    // Verify the exact turn-level projection instead of assuming only the
    // reduced room budget can trim history.
    let visible_messages: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT turn.message_id, count(*) FILTER (WHERE preparation.omitted > 0)
           FROM room_turns AS turn
           LEFT JOIN LATERAL (
               SELECT (frozen_preparation #>> '{history,omitted_eligible}')::bigint AS omitted
                 FROM agent_history_exchanges
                WHERE company_id=turn.company_id AND run_id=turn.run_id
                ORDER BY position DESC LIMIT 1
           ) AS preparation ON true
          WHERE turn.company_id=$1 AND turn.thread_id=$2
          GROUP BY turn.message_id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert!(visible_messages.iter().any(|(_, omitted)| *omitted == 0));
    for (message, omitted) in visible_messages {
        let chips = super::super::http::turns_of(&pane, message);
        assert_eq!(
            chips.matches("data-history-omitted").count(),
            omitted as usize,
            "{chips}"
        );
    }
}

/// The band case (09R-P04-D1-R4-S1): a turn leaves 21,500 tokens, less than the second agent's
/// doubled estimate with no history (its floor, about 24,000) but more than its real reservation
/// (about 18,000). The step prepares on the floor with empty history and the call runs. Without
/// the floor the preparation would fail `agent.budget`; with the estimate as the reservation the
/// call would be refused.
#[tokio::test]
async fn room_budget_a_remainder_between_the_real_reservation_and_the_estimate_still_runs_the_call()
{
    let d = Box::pin(Deployment::new(vec![])).await;
    let first_llm =
        crate::services::test_support::scripted_scenario(vec![answering(answer_reporting(
            json!({"body": "Over to you", "mentions": ["agent SECOND"]}),
            106_499,
        ))])
        .await;
    let mut second_llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Still here"}).to_string()),
            0,
        ),
    )])
    .await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "band", &[owner, first, second]).await;
    let (thread, _) = ask(&d, room, &[(first, handle_of(&d, first).await)], "start").await;
    Box::pin(d.run_until("both turns settled", async || {
        let turns = thread_turns(&d, thread).await;
        turns.len() == 2
            && turns
                .iter()
                .all(|turn| !matches!(turn.state.as_str(), "queued" | "active" | "cancelling"))
    }))
    .await;
    let turns = thread_turns(&d, thread).await;
    assert_eq!(
        turns
            .iter()
            .map(|turn| (turn.member, turn.state.as_str(), turn.reason.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (first, "completed", Some("room.replied")),
            (second, "completed", Some("room.replied")),
        ]
    );
    assert_eq!(second_llm.observed().len(), 1, "the call in the band ran");
    let run = turn_runs(&d, thread).await[1].run_id.unwrap();
    let prepared = preparation(&d, run).await;
    let left = number(&prepared["room_tokens_left"]);
    let budget = &prepared["history"]["budget"];
    let limit = number(&budget["request_limit"]);
    assert!(
        limit > left,
        "prepared on the floor above what was left: {limit} <= {left}"
    );
    assert_eq!(
        limit,
        number(&budget["mandatory_tokens"])
            + number(&budget["history_tokens"])
            + number(&budget["reserved_output_tokens"])
    );
    assert!(prepared["history"]["seed"].as_array().unwrap().is_empty());
    let reserved: i64 = sqlx::query_scalar(
        "SELECT reserved_input + reserved_output FROM model_usage_calls \
         WHERE company_id = $1 AND run_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(
        u64::try_from(reserved).unwrap() <= left,
        "the real reservation fits: {reserved} > {left}"
    );
}
