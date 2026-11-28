//! Plan 09 p04 B2 `room_goal_*` on the production engine (gate 09R-P04-D2 r2 D2.1): a discussion
//! carries one goal lineage. Its first goal-bearing turn freezes the goal; every later turn of the
//! discussion records it ahead of the room's unit chain, whatever the tree does meanwhile; a new
//! human request opens a new discussion and resolves afresh.
use super::*;
use crate::application::ports::department::DepartmentEdit;
use crate::entities::department::DepartmentId;

/// A held scripted answer: `arrival` fires when the model is asked, `release` lets it answer.
pub(super) struct Held {
    pub exchange: crate::services::test_support::ScriptedExchange,
    pub arrival: tokio::sync::oneshot::Receiver<()>,
    pub release: tokio::sync::oneshot::Sender<()>,
}

pub(super) fn held(turn: LlmTurn) -> Held {
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let mut response =
        crate::services::test_support::ScriptedResponse::json_body(turn.into_body(0));
    response.barrier = Some((arrived, released));
    Held {
        exchange: crate::services::test_support::ScriptedExchange::new(|_| Ok(()), response),
        arrival,
        release,
    }
}

pub(super) fn noted() -> crate::services::test_support::ScriptedExchange {
    answering(crate::services::test_support::ScriptedResponse::turn(
        LlmTurn::text(json!({"body": "Noted"}).to_string()),
        0,
    ))
}

/// A unit under `parent` (the root when `None`), of `kind`.
pub(super) async fn unit_under(
    d: &Deployment,
    slug: &str,
    parent: Option<Uuid>,
    kind: &str,
) -> Uuid {
    let company = d.fixture.target.company.as_uuid();
    let parent = match parent {
        Some(parent) => parent,
        None => d.p().test_root_unit(company).await,
    };
    sqlx::query_scalar(
        "INSERT INTO departments (id, company_id, parent_id, name, slug, kind, created_by) \
         VALUES (gen_random_uuid(), $1, $2, $3, $3, $4, \
         '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}') RETURNING id",
    )
    .bind(company)
    .bind(parent)
    .bind(slug)
    .bind(kind)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The goal each of the thread's turns' runs recorded, in turn order.
pub(super) async fn run_goals(d: &Deployment, thread: Uuid) -> Vec<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT run.goal_unit_id FROM room_turns AS turn JOIN workflow_runs AS run \
           ON run.company_id = turn.company_id AND run.id = turn.run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 ORDER BY turn.sequence",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// Each discussion's goal in the thread, oldest first.
pub(super) async fn discussion_goals(d: &Deployment, thread: Uuid) -> Vec<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT goal_unit_id FROM room_discussions WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

async fn move_unit(d: &Deployment, unit: Uuid, parent: Uuid) {
    crate::adapters::persistence::test_support::department_use_cases(d.p())
        .update_department(
            d.fixture.target.actor.user_id(),
            d.fixture.target.company.as_uuid(),
            DepartmentId::new(unit),
            DepartmentEdit {
                parent_id: Some(Some(DepartmentId::new(parent))),
                ..DepartmentEdit::default()
            },
        )
        .await
        .unwrap();
}

async fn completed(d: &Deployment, thread: Uuid) -> usize {
    thread_turns(d, thread)
        .await
        .iter()
        .filter(|turn| turn.state == "completed")
        .count()
}

/// A room in the standing unit `team` under the goal `launch`. The first agent's turn records
/// `launch` and freezes it on the discussion; while its model call is held, `team` moves under the
/// goal `expansion`. The second agent's turn, queued by the first reply, still records `launch`
/// (the discussion, ahead of the chain). A new human request in the same thread opens a second
/// discussion that resolves afresh to `expansion`. The frozen goal cannot be rewritten, and the
/// goal rollup (read as the owner; who may see a goal is 08's rule, never the room roster, see
/// `room_goal_visibility_not_from_room_roster`) counts the room's runs under each goal and carries
/// no message text.
#[tokio::test]
async fn room_goal_a_discussion_keeps_its_first_goal_and_a_new_request_resolves_afresh() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(
        json!({"body": "Over to you", "mentions": ["agent SECOND"]}).to_string(),
    ));
    let first_llm = crate::services::test_support::scripted_scenario(vec![exchange]).await;
    let second_llm = crate::services::test_support::scripted_scenario(vec![noted(), noted()]).await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let launch = unit_under(&d, "launch", None, "goal").await;
    let expansion = unit_under(&d, "expansion", None, "goal").await;
    let team = unit_under(&d, "team", Some(launch), "standing").await;
    let room = room_in(&d, "lineage", team, &[owner, first, second]).await;
    let (thread, _) = ask(
        &d,
        room,
        &[(first, handle_of(&d, first).await)],
        "marker-request-7f3",
    )
    .await;
    let moved = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the first model call")
            .expect("barrier");
        assert_eq!(discussion_goals(&d, thread).await, vec![Some(launch)]);
        move_unit(&d, team, expansion).await;
        release.send(()).expect("release");
        moved.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("both turns answered", async || {
        moved.load(std::sync::atomic::Ordering::SeqCst) && completed(&d, thread).await == 2
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    assert_eq!(
        run_goals(&d, thread).await,
        vec![Some(launch), Some(launch)],
        "the successor turn keeps the discussion's goal after the move"
    );
    // A new human request in the same thread resolves from the room's chain as it is now.
    ask_in(
        &d,
        room,
        Some(thread),
        &[(second, handle_of(&d, second).await)],
        "and now?",
    )
    .await;
    Box::pin(d.run_until("the new request answered", async || {
        completed(&d, thread).await == 3
    }))
    .await;
    assert_eq!(
        run_goals(&d, thread).await,
        vec![Some(launch), Some(launch), Some(expansion)]
    );
    assert_eq!(
        discussion_goals(&d, thread).await,
        vec![Some(launch), Some(expansion)]
    );
    // Fixed once set.
    let rewrite = sqlx::query(
        "UPDATE room_discussions SET goal_unit_id = $3 WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .bind(expansion)
    .execute(d.p().pool())
    .await
    .unwrap_err();
    assert!(
        rewrite.to_string().contains("a recorded goal is fixed"),
        "{rewrite}"
    );
    // The rollup counts the room runs and carries no message text.
    let departments = crate::adapters::persistence::test_support::department_use_cases(d.p());
    for (goal, runs) in [(launch, 2), (expansion, 1)] {
        let rollup = departments
            .goal_rollup(
                d.fixture.target.actor.user_id(),
                d.fixture.target.company.as_uuid(),
                DepartmentId::new(goal),
            )
            .await
            .unwrap();
        assert_eq!(rollup.runs_counted, runs);
        let worked: i64 = rollup
            .units
            .iter()
            .filter(|unit| unit.unit == team)
            .map(|unit| unit.succeeded)
            .sum();
        assert_eq!(
            worked, runs,
            "the room's unit did the goal's work: {rollup:?}"
        );
        let shown = format!("{rollup:?}");
        assert!(!shown.contains("marker-request-7f3") && !shown.contains("Over to you"));
    }
    // Usage is charged to the goal each run recorded.
    let charged: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT usage.goal_unit_id FROM model_usage_calls AS usage JOIN room_turns AS turn \
           ON turn.company_id = usage.company_id AND turn.run_id = usage.root_run_id \
         WHERE usage.company_id = $1 AND turn.thread_id = $2 ORDER BY turn.sequence",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(charged, vec![Some(launch), Some(launch), Some(expansion)]);
    // Company teardown with goal-bearing discussions (their `RESTRICT` goal key) succeeds.
    sqlx::query("DELETE FROM companies WHERE id = $1")
        .bind(d.fixture.target.company.as_uuid())
        .execute(d.p().pool())
        .await
        .expect("company teardown with goal-bearing discussions");
}

/// The accepted two-goal case (09R-P04-D2-R2-S1 item 3): a discussion whose first turn resolved no
/// goal freezes nothing, so a later turn of it, after the room's unit was made a goal, records that
/// goal and freezes it then.
#[tokio::test]
async fn room_goal_a_discussion_with_no_goal_takes_the_first_goal_a_later_turn_resolves() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let Held {
        exchange,
        arrival,
        release,
    } = held(LlmTurn::text(
        json!({"body": "Over to you", "mentions": ["agent SECOND"]}).to_string(),
    ));
    let first_llm = crate::services::test_support::scripted_scenario(vec![exchange]).await;
    let second_llm = crate::services::test_support::scripted_scenario(vec![noted()]).await;
    scripted_agent(&d, "first", &first_llm.base_url).await;
    scripted_agent(&d, "second", &second_llm.base_url).await;
    let (first, second, owner) = (
        agent_principal(&d, "first").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let team = unit_under(&d, "team", None, "standing").await;
    let room = room_in(&d, "later-goal", team, &[owner, first, second]).await;
    let (thread, _) = ask(&d, room, &[(first, handle_of(&d, first).await)], "start").await;
    let made = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the first model call")
            .expect("barrier");
        assert_eq!(discussion_goals(&d, thread).await, vec![None]);
        sqlx::query("UPDATE departments SET kind = 'goal' WHERE id = $1")
            .bind(team)
            .execute(d.p().pool())
            .await
            .unwrap();
        release.send(()).expect("release");
        made.store(true, std::sync::atomic::Ordering::SeqCst);
    };
    let ended = d.run_until("both turns answered", async || {
        made.load(std::sync::atomic::Ordering::SeqCst) && completed(&d, thread).await == 2
    });
    Box::pin(async { tokio::join!(ended, race) }).await;
    assert_eq!(run_goals(&d, thread).await, vec![None, Some(team)]);
    assert_eq!(discussion_goals(&d, thread).await, vec![Some(team)]);
}
