//! Plan 09 p04 B1 end to end on the production engine (gate 09R-P04-D1 r4 D1.6, D1.7): every turn
//! of a discussion shares one token allowance; a call that cannot fit stops the discussion before
//! any provider sees it, and a new human request starts afresh.
use super::*;

/// A scripted answer that reports `prompt_tokens` of use, so the allowance can be spent without
/// sending that much.
fn answer_reporting(
    body: Value,
    prompt_tokens: u64,
) -> crate::services::test_support::ScriptedResponse {
    turn_reporting(LlmTurn::text(body.to_string()), prompt_tokens)
}

/// Any scripted turn (a tool call, say) reporting `prompt_tokens` of use.
fn turn_reporting(
    turn: LlmTurn,
    prompt_tokens: u64,
) -> crate::services::test_support::ScriptedResponse {
    let mut answer: Value = serde_json::from_str(&turn.into_body(0)).unwrap();
    answer["usage"] = json!({"prompt_tokens": prompt_tokens, "completion_tokens": 1, "total_tokens": prompt_tokens + 1});
    crate::services::test_support::ScriptedResponse::json_body(answer.to_string())
}

fn answering(
    response: crate::services::test_support::ScriptedResponse,
) -> crate::services::test_support::ScriptedExchange {
    crate::services::test_support::ScriptedExchange::new(|_| Ok(()), response)
}

#[derive(Debug, sqlx::FromRow)]
struct DiscussionRow {
    id: Uuid,
    state: String,
    stop_reason: Option<String>,
}

async fn discussions(d: &Deployment, thread: Uuid) -> Vec<DiscussionRow> {
    sqlx::query_as(
        "SELECT id, state, stop_reason FROM room_discussions WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// The first agent's call reports 120,000 tokens of use, so the second agent's call (its request
/// bytes plus a 16,384-token output reservation) cannot fit the 128,000 the discussion shares. The
/// second call is refused before its provider sees anything: its turn and the discussion record
/// `room.token_limit`, and the discussion is `exhausted` with nothing left queued. The inspection
/// read shows the settled use and what is left. A fresh human request starts a new discussion with
/// its own allowance, and the second agent then answers.
#[tokio::test]
async fn room_budget_a_call_that_cannot_fit_stops_the_discussion_before_its_provider() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let mut first_llm =
        crate::services::test_support::scripted_scenario(vec![answering(answer_reporting(
            json!({"body": "Over to you", "mentions": ["agent SECOND"]}),
            120_000,
        ))])
        .await;
    let mut second_llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Fresh answer"}).to_string()),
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
    let room = open_room(&d, "spent", &[owner, first, second]).await;
    let first_handle = handle_of(&d, first).await;
    let (thread, _) = ask(&d, room, &[(first, first_handle)], "please start").await;
    Box::pin(d.run_until("the discussion ran out of tokens", async || {
        let turns = thread_turns(&d, thread).await;
        turns.iter().any(|turn| turn.state == "failed")
            || (turns.len() == 2
                && turns
                    .iter()
                    .all(|turn| turn.state == "completed" || turn.state == "cancelled"))
    }))
    .await;
    assert_eq!(first_llm.observed().len(), 1);
    assert!(
        second_llm.observed().is_empty(),
        "the refused call reached its provider"
    );
    let turns = thread_turns(&d, thread).await;
    assert_eq!(
        turns
            .iter()
            .map(|turn| (turn.member, turn.state.as_str(), turn.reason.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            (first, "completed", Some("room.replied")),
            (second, "cancelled", Some("room.token_limit")),
        ]
    );
    let stopped = discussions(&d, thread).await;
    assert_eq!(stopped.len(), 1);
    assert_eq!(
        (stopped[0].state.as_str(), stopped[0].stop_reason.as_deref()),
        ("exhausted", Some("room.token_limit"))
    );
    // The second turn's run ended without a provider call; its own code says which limit stopped it
    // unless the room pass cancelled it first (R3-S1), so either terminal state is accepted here.
    let run_state: String = sqlx::query_scalar(
        "SELECT run.state FROM room_turns AS turn JOIN workflow_runs AS run \
           ON run.company_id = turn.company_id AND run.id = turn.run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 AND turn.member_principal_id = $3",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .bind(second)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(
        matches!(run_state.as_str(), "failed" | "cancelled"),
        "{run_state}"
    );
    // Inspection (D1.7): the settled 120,000+ and what is left; one turn of 16 remains unused
    // capacity only on paper, the discussion is stopped.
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
    let view = &inspected[0];
    assert_eq!(view.state, "exhausted");
    assert_eq!(view.stop_reason.as_deref(), Some("room.token_limit"));
    assert_eq!((view.turns_used, view.turns_left), (2, 14));
    assert!(view.tokens_settled >= 120_001, "{view:?}");
    assert_eq!(view.tokens_reserved, 0);
    assert_eq!(
        view.allowance_left,
        128_000 - view.tokens_settled,
        "{view:?}"
    );
    assert_eq!(
        view.turns
            .iter()
            .map(|turn| (turn.state.as_str(), turn.reason.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("completed", Some("room.replied")),
            ("cancelled", Some("room.token_limit"))
        ]
    );
    // A fresh request is a new discussion with its own allowance.
    let second_handle = handle_of(&d, second).await;
    ask_in(
        &d,
        room,
        Some(thread),
        &[(second, second_handle)],
        "and you?",
    )
    .await;
    Box::pin(d.run_until("the new discussion answered", async || {
        thread_turns(&d, thread)
            .await
            .iter()
            .filter(|turn| turn.state == "completed")
            .count()
            == 2
    }))
    .await;
    assert_eq!(second_llm.observed().len(), 1);
    let both = discussions(&d, thread).await;
    assert_eq!(both.len(), 2);
    assert_ne!(both[0].id, both[1].id);
    assert_eq!(both[1].state, "closed");
    assert_eq!(both[1].stop_reason, None);
}

/// A room in `unit` with `members`, created by the owner.
async fn room_in(d: &Deployment, slug: &str, unit: Uuid, members: &[Uuid]) -> Uuid {
    ChannelPersistence::create_room(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        RoomCreate {
            settings: ChannelWrite {
                name: format!("Room {slug}"),
                slug: slug.into(),
                enabled: true,
                department_id: Some(crate::entities::department::DepartmentId::new(unit)),
                ..ChannelWrite::default()
            },
            members: members
                .iter()
                .map(|member| crate::entities::transport::PrincipalId::new(*member))
                .collect(),
        },
    )
    .await
    .unwrap()
    .id
}

/// The turn's run and the facts its admission froze.
#[derive(Debug, sqlx::FromRow)]
struct TurnRun {
    state: String,
    reason: Option<String>,
    run_id: Option<Uuid>,
}

async fn turn_runs(d: &Deployment, thread: Uuid) -> Vec<TurnRun> {
    sqlx::query_as(
        "SELECT state, reason, run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY sequence NULLS LAST, created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// One captured run scope.
#[derive(Debug, sqlx::FromRow)]
struct ScopeRow {
    unit_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    access: String,
}

/// 04A.1: the same agent answering in rooms of two units writes and reads in each room's unit:
/// its run's base write scope is the room's unit and its personal scope is the agent itself.
#[tokio::test]
async fn room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let answer = || {
        answering(crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Noted"}).to_string()),
            0,
        ))
    };
    let llm = crate::services::test_support::scripted_scenario(vec![answer(), answer()]).await;
    scripted_agent(&d, "second", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let company = d.fixture.target.company.as_uuid();
    let billing = d.p().test_unit(company, "billing").await;
    let support = d.p().test_unit(company, "support").await;
    let handle = handle_of(&d, agent).await;
    let mut runs = Vec::new();
    for (slug, unit) in [("billing-room", billing), ("support-room", support)] {
        let room = room_in(&d, slug, unit, &[owner, agent]).await;
        let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "please look").await;
        Box::pin(d.run_until("the agent answered in the room", async || {
            turn_runs(&d, thread)
                .await
                .iter()
                .any(|turn| turn.state == "completed")
        }))
        .await;
        runs.push((unit, turn_runs(&d, thread).await[0].run_id.unwrap()));
    }
    for (unit, run) in runs {
        let scopes: Vec<ScopeRow> = sqlx::query_as(
            "SELECT unit_id, principal_id, access FROM workflow_run_scopes \
             WHERE company_id = $1 AND run_id = $2 AND access IN ('write', 'personal') ORDER BY access, acting_principal_id NULLS FIRST",
        )
        .bind(company)
        .bind(run)
        .fetch_all(d.p().pool())
        .await
        .unwrap();
        assert!(
            scopes
                .iter()
                .any(|scope| scope.access == "write" && scope.unit_id == Some(unit)),
            "the room's unit is the write unit: {scopes:?}"
        );
        assert!(
            scopes
                .iter()
                .all(|scope| scope.access != "write" || scope.unit_id == Some(unit)),
            "no other unit is written: {scopes:?}"
        );
        assert!(
            scopes
                .iter()
                .any(|scope| scope.access == "personal" && scope.principal_id == Some(agent)),
            "the agent's own personal scope: {scopes:?}"
        );
        // Spend is charged to the room's unit too (04B.1).
        let charged: Vec<Option<Uuid>> = sqlx::query_scalar(
            "SELECT unit_id FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2",
        )
        .bind(company)
        .bind(run)
        .fetch_all(d.p().pool())
        .await
        .unwrap();
        assert_eq!(charged, vec![Some(unit)]);
        // Neither room's unit is under a goal, so the turn records none and nothing is charged
        // to a goal (the goal lineage is `room_goal_*`).
        let goals: Vec<Option<Uuid>> = sqlx::query_scalar(
            "SELECT goal_unit_id FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2",
        )
        .bind(company)
        .bind(run)
        .fetch_all(d.p().pool())
        .await
        .unwrap();
        assert_eq!(goals, vec![None]);
    }
    // The spend rolls up the room's unit and its ancestors (D1.5: `charge_unit_spend`): each unit
    // holds its own room's tokens (unpriced here) and the root holds both.
    let spent = async |unit: Uuid| -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(unpriced_tokens), 0)::bigint FROM unit_spend \
             WHERE company_id = $1 AND unit_id = $2 AND period = 'day'",
        )
        .bind(company)
        .bind(unit)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
    };
    let root = d.p().test_root_unit(company).await;
    let (in_billing, in_support) = (spent(billing).await, spent(support).await);
    assert!(
        in_billing > 0 && in_support > 0,
        "{in_billing} {in_support}"
    );
    assert_eq!(spent(root).await, in_billing + in_support);
}

/// 04A.2 with D1.2: joining a room lends an agent nothing. Its skill belongs to the unit it is
/// placed in, a sibling of the room's unit: publication accepts it (the agent's own reach), but
/// the room's turn is refused before it runs, with no fallback. Moving the skill up to the root,
/// which the room reaches, lets the next turn run.
#[tokio::test]
async fn room_resources_an_agent_resource_the_room_cannot_reach_refuses_the_turn() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Now I can"}).to_string()),
            0,
        ),
    )])
    .await;
    let agent_id = scripted_agent(&d, "second", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let company = d.fixture.target.company.as_uuid();
    let billing = d.p().test_unit(company, "billing").await;
    let support = d.p().test_unit(company, "support").await;
    let skill = Uuid::new_v4();
    sqlx::query("INSERT INTO skills(id,company_id,slug,name,description,instructions,created_by,required_tools,unit_id) VALUES($1,$2,'escalation','Escalation','Escalation policy','Escalate politely.','{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}','{}',$3)")
        .bind(skill).bind(company).bind(billing).execute(d.p().pool()).await.unwrap();
    sqlx::query(
        "INSERT INTO agent_skills(company_id,agent_id,skill_id,position) VALUES($1,$2,$3,0)",
    )
    .bind(company)
    .bind(agent_id)
    .bind(skill)
    .execute(d.p().pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, role, principal_id) VALUES ($1, $2, 'lead', $3)",
    )
    .bind(company)
    .bind(billing)
    .bind(agent)
    .execute(d.p().pool())
    .await
    .unwrap();
    d.fixture.publish_agent(agent_id).await;
    let room = room_in(&d, "support-room", support, &[owner, agent]).await;
    let handle = handle_of(&d, agent).await;
    let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "please look").await;
    Box::pin(d.run_until("the turn was refused", async || {
        turn_runs(&d, thread)
            .await
            .iter()
            .any(|turn| turn.state == "refused")
    }))
    .await;
    let refused = turn_runs(&d, thread).await;
    assert_eq!(refused.len(), 1);
    assert_eq!(
        (refused[0].reason.as_deref(), refused[0].run_id),
        (Some("admission.resource_outside_unit"), None),
        "refused before any run exists: {refused:?}"
    );
    let root = d.p().test_root_unit(company).await;
    move_skill(&d, skill, root).await;
    let (again, _) = ask(&d, room, &[(agent, handle.clone())], "and now?").await;
    Box::pin(d.run_until("the next turn answered", async || {
        turn_runs(&d, again)
            .await
            .iter()
            .any(|turn| turn.state == "completed")
    }))
    .await;
    // 04B.1: the agent's placement in `billing` does not move the spend there; the turn's call is
    // charged to the room's unit.
    let run = turn_runs(&d, again).await[0].run_id.unwrap();
    let charged: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT unit_id FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2",
    )
    .bind(company)
    .bind(run)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(charged, vec![Some(support)]);
    // An ownership move out of the room's reach refuses the next turn again.
    move_skill(&d, skill, billing).await;
    let (moved, _) = ask(&d, room, &[(agent, handle)], "and after the move?").await;
    Box::pin(
        d.run_until("the turn after the move was refused", async || {
            turn_runs(&d, moved)
                .await
                .iter()
                .any(|turn| turn.state == "refused")
        }),
    )
    .await;
    assert_eq!(
        turn_runs(&d, moved).await[0].reason.as_deref(),
        Some("admission.resource_outside_unit")
    );
}

async fn move_skill(d: &Deployment, skill: Uuid, unit: Uuid) {
    sqlx::query("UPDATE skills SET unit_id = $3 WHERE company_id = $1 AND id = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(skill)
        .bind(unit)
        .execute(d.p().pool())
        .await
        .unwrap();
}

/// 04A.2 with D1.2, the model connection (its own reach query): the agent's model connection
/// belongs to `billing`, where the agent is placed, so publication accepts it; a room in the
/// sibling `support` cannot reach it and its turn is refused before any run, while a room in
/// `billing` runs the same agent.
#[tokio::test]
async fn room_resources_a_model_connection_the_room_cannot_reach_refuses_the_turn() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let llm = crate::services::test_support::scripted_scenario(vec![answering(
        crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "From billing"}).to_string()),
            0,
        ),
    )])
    .await;
    let agent_id = scripted_agent(&d, "second", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let company = d.fixture.target.company.as_uuid();
    let billing = d.p().test_unit(company, "billing").await;
    let support = d.p().test_unit(company, "support").await;
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, role, principal_id) VALUES ($1, $2, 'lead', $3)",
    )
    .bind(company)
    .bind(billing)
    .bind(agent)
    .execute(d.p().pool())
    .await
    .unwrap();
    let moved = sqlx::query(
        "UPDATE company_model_connections SET unit_id = $2 WHERE company_id = $1 AND provider = $3",
    )
    .bind(company)
    .bind(billing)
    .bind(SCRIPTED_PROVIDER)
    .execute(d.p().pool())
    .await
    .unwrap();
    assert_eq!(moved.rows_affected(), 1);
    d.fixture.publish_agent(agent_id).await;
    let handle = handle_of(&d, agent).await;
    let outside = room_in(&d, "support-room", support, &[owner, agent]).await;
    let (refused, _) = ask(&d, outside, &[(agent, handle.clone())], "please look").await;
    Box::pin(d.run_until("the turn was refused", async || {
        turn_runs(&d, refused)
            .await
            .iter()
            .any(|turn| turn.state == "refused")
    }))
    .await;
    let rows = turn_runs(&d, refused).await;
    assert_eq!(
        (rows[0].reason.as_deref(), rows[0].run_id),
        (Some("admission.resource_outside_unit"), None)
    );
    let inside = room_in(&d, "billing-room", billing, &[owner, agent]).await;
    let (answered, _) = ask(&d, inside, &[(agent, handle)], "please look").await;
    Box::pin(d.run_until("the billing room's turn answered", async || {
        turn_runs(&d, answered)
            .await
            .iter()
            .any(|turn| turn.state == "completed")
    }))
    .await;
}

/// 04A.3 with D1.3: a room's readers are its current person members, whether or not they took
/// part in a thread, so a lower-level member who never posted lowers the turn's knowledge ceiling.
/// The same request in a room without that member keeps the owner's ceiling.
#[tokio::test]
async fn room_audience_a_lower_level_member_who_never_posted_bounds_the_turn() {
    let d = Box::pin(Deployment::new(vec![])).await;
    let answer = || {
        answering(crate::services::test_support::ScriptedResponse::turn(
            LlmTurn::text(json!({"body": "Noted"}).to_string()),
            0,
        ))
    };
    let llm = crate::services::test_support::scripted_scenario(vec![answer(), answer()]).await;
    scripted_agent(&d, "second", &llm.base_url).await;
    let (agent, owner) = (
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let company = d.fixture.target.company;
    let email = "reader@example.test";
    d.p().create_user("reader", email, "hash").await.unwrap();
    let reader = d.p().get_by_email(email).await.unwrap().unwrap();
    let low = crate::entities::access_level::AccessLevel::try_from(2).unwrap();
    let reader_principal = crate::adapters::persistence::test_support::insert_root_member(
        d.p().pool(),
        company,
        reader.id,
        crate::entities::company_member::CompanyAccessRole::Member,
        low,
    )
    .await;
    let handle = handle_of(&d, agent).await;
    let mut ceilings = Vec::new();
    for (slug, members) in [
        ("mixed", vec![owner, reader_principal.as_uuid(), agent]),
        ("owners", vec![owner, agent]),
    ] {
        let room = open_room(&d, slug, &members).await;
        let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "what is the plan?").await;
        Box::pin(d.run_until("the agent answered", async || {
            turn_runs(&d, thread)
                .await
                .iter()
                .any(|turn| turn.state == "completed")
        }))
        .await;
        let run = turn_runs(&d, thread).await[0].run_id.unwrap();
        let ceiling: i16 = sqlx::query_scalar(
            "SELECT knowledge_ceiling::smallint FROM workflow_runs WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(run)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
        ceilings.push(ceiling);
    }
    assert_eq!(
        ceilings,
        vec![2, crate::entities::access_level::AccessLevel::MAX.as_i16()],
        "the never-posting member lowers only their own room's ceiling"
    );
}

/// One more unsettled reservation on `root`, copied from its first call, as a reserver writes it.
async fn reserve_row(db: &mut sqlx::PgConnection, company: Uuid, root: Uuid, tokens: i64) {
    let inserted = sqlx::query(
        "INSERT INTO model_usage_calls (company_id, request_id, task_id, agent_id, provider, model, \
           reserved_input, reserved_output, workflow_id, version_id, run_id, execution_id, root_run_id) \
         SELECT company_id, gen_random_uuid(), task_id, agent_id, provider, model, $3 - 1, 1, \
           workflow_id, version_id, run_id, execution_id, root_run_id \
         FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2 ORDER BY requested_at LIMIT 1",
    )
    .bind(company)
    .bind(root)
    .bind(tokens)
    .execute(db)
    .await
    .unwrap();
    assert_eq!(inserted.rows_affected(), 1);
}

/// A room turn's answered discussion, reopened as if its turn were still running, with the turn's
/// run as the reserving scope: the fixture of the two-connection protocol tests below.
struct Reopened {
    company: crate::domain::workflow::CompanyId,
    room: Uuid,
    thread: Uuid,
    root: Uuid,
    discussion: Uuid,
    scope: crate::application::workflow::activation::ActivationRequest,
}

async fn reopened(d: &Deployment, slug: &str) -> Reopened {
    let agent = agent_principal(d, "first").await;
    let owner = owner_principal(d).await;
    let room = open_room(d, slug, &[owner, agent]).await;
    let handle = handle_of(d, agent).await;
    let (thread, _) = ask(d, room, &[(agent, handle)], "go").await;
    Box::pin(d.run_until("the turn answered", async || {
        thread_turns(d, thread)
            .await
            .iter()
            .any(|turn| turn.state == "completed")
    }))
    .await;
    let company = d.fixture.target.company;
    let root = turn_runs(d, thread).await[0].run_id.unwrap();
    let discussion = discussions(d, thread).await[0].id;
    reopen(d, discussion).await;
    let scope = crate::application::workflow::activation::ActivationRequest {
        company,
        run: crate::domain::workflow::RunId::new(root),
        execution: crate::domain::workflow::ExecutionId::new(Uuid::new_v4()),
        job: crate::application::workflow::activation::WorkflowJobId(Uuid::new_v4()),
    };
    Reopened {
        company,
        room,
        thread,
        root,
        discussion,
        scope,
    }
}

/// Open `discussion` again, whatever stopped it.
async fn reopen(d: &Deployment, discussion: Uuid) {
    sqlx::query(
        "UPDATE room_discussions SET state = 'open', stop_reason = NULL, closed_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(discussion)
    .execute(d.p().pool())
    .await
    .unwrap();
}

/// A scripted model for the agent `first` that answers `answers` times.
async fn first_agent(d: &Deployment, answers: usize) -> crate::services::test_support::ScriptedLlm {
    let llm = crate::services::test_support::scripted_scenario(
        (0..answers)
            .map(|_| {
                answering(crate::services::test_support::ScriptedResponse::turn(
                    LlmTurn::text(json!({"body": "Noted"}).to_string()),
                    0,
                ))
            })
            .collect(),
    )
    .await;
    scripted_agent(d, "first", &llm.base_url).await;
    llm
}

/// The discussion's state and stop reason.
async fn stopped(d: &Deployment, thread: Uuid) -> (String, Option<String>) {
    let rows = discussions(d, thread).await;
    (rows[0].state.clone(), rows[0].stop_reason.clone())
}

/// D1.6's protocol with competing claimants (AGENTS.md): two reservers of one discussion race for
/// an allowance that holds one of them. Declared stand-in (gate verification plan): each claimant
/// runs the production check (`token_budget::discussion_on`) and writes its reservation row in its
/// own transaction on its own connection, rather than two live model steps. The second waits on the
/// discussion row behind the first, then sees the first's unsettled reservation and is refused, and
/// its refusal stops the discussion in the same commit.
#[tokio::test]
async fn room_budget_competing_reservers_for_the_last_allowance_admit_exactly_one() {
    use crate::adapters::persistence::workflow::token_budget::{DiscussionTokens, discussion_on};
    let d = Box::pin(Deployment::new(vec![])).await;
    let _llm = first_agent(&d, 1).await;
    let Reopened {
        company,
        thread,
        root,
        discussion,
        scope,
        ..
    } = reopened(&d, "race").await;
    // The SQL mirror of the allowance agrees with the Rust constant (G7).
    let mirrored: i64 = sqlx::query_scalar("SELECT room_discussion_token_allowance()")
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(
        u64::try_from(mirrored).unwrap(),
        crate::application::workflow::room_turns::DISCUSSION_TOKEN_ALLOWANCE
    );
    let want: u64 = 70_000; // one fits what is left (~127,998), two do not
    let mut first = d.p().pool().begin().await.unwrap();
    assert_eq!(
        discussion_on(&mut first, scope, want).await.unwrap(),
        DiscussionTokens::Fits
    );
    reserve_row(&mut first, company.as_uuid(), root, want as i64).await;
    let pool = d.p().pool().clone();
    let second = tokio::spawn(async move {
        let mut tx = pool.begin().await.unwrap();
        let verdict = discussion_on(&mut tx, scope, want).await.unwrap();
        if verdict == DiscussionTokens::Fits {
            reserve_row(&mut tx, company.as_uuid(), root, want as i64).await;
        }
        tx.commit().await.unwrap();
        verdict
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !second.is_finished(),
        "the second reserver waits on the discussion row"
    );
    first.commit().await.unwrap();
    assert_eq!(second.await.unwrap(), DiscussionTokens::Refused);
    let unsettled: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM model_usage_calls WHERE company_id = $1 AND root_run_id = $2 AND settled_at IS NULL",
    )
    .bind(company.as_uuid())
    .bind(root)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(unsettled, 1, "exactly one reservation was written");
    assert_eq!(
        stopped(&d, thread).await,
        ("exhausted".into(), Some("room.token_limit".into()))
    );
    // A stopped discussion refuses even a one-token call, by its stop reason; the winner's
    // unsettled reservation is still charged against what is left.
    let mut later = d.p().pool().begin().await.unwrap();
    assert_eq!(
        discussion_on(&mut later, scope, 1).await.unwrap(),
        DiscussionTokens::Refused
    );
    later.rollback().await.unwrap();
    let left = crate::adapters::persistence::workflow::token_budget::room_tokens_left_on(
        &mut d.p().pool().acquire().await.unwrap(),
        company,
        discussion,
    )
    .await
    .unwrap();
    assert!(left < want && left > 0, "{left}");
}

#[path = "room_budget_race_e2e_tests.rs"]
mod races;

#[path = "room_budget_steps_e2e_tests.rs"]
mod steps;

#[path = "room_budget_history_e2e_tests.rs"]
mod history;

#[path = "room_goal_e2e_tests.rs"]
mod goals;

#[path = "room_lifecycle_e2e_tests.rs"]
mod lifecycle;
