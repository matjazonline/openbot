//! p08 D2 end to end through the production composition: an admin asks the Agent Builder, in
//! the app, for an assistant; the Builder lists the company's agents and creates the agent and
//! its team channel on the chosen reply mode; and the new channel then answers through its own
//! workflow. Members and emailed requests are refused (F037, F039).
use super::*;
use crate::application::use_cases::thread::IngressOrigin;
use crate::application::workflow::provisioning::*;

#[path = "provisioning_requester_lock_tests.rs"]
mod requester_locks;

#[path = "delegated_builder_runtime_tests.rs"]
mod delegated_builder;

#[path = "blueprint_journey_tests.rs"]
mod blueprint_journey;

#[path = "channel_reply_native_runtime_tests.rs"]
mod channel_reply_native_runtime_tests;

/// The Agent Builder on the scripted model, granted the provisioning tools, answering its team
/// channel `builder` through the shipped autonomous template ("Create assistant channel", run
/// by the owner). Returns the Builder channel's binding.
async fn builder(d: &Deployment) -> Uuid {
    let p = d.p();
    let mut write =
        crate::application::use_cases::builtin_agent_library::agent_builder_definition().write;
    write.provider = Some(SCRIPTED_PROVIDER.into());
    write.model = Some(SCRIPTED_MODEL.into());
    // Real company provisioning publishes the built-in definition's complete capability set.
    let agent = Box::pin(
        crate::adapters::persistence::test_support::company_agents(p).create(
            d.fixture.target.actor,
            d.fixture.target.company,
            write,
            None,
        ),
    )
    .await
    .unwrap()
    .agent;
    register_scripted_agent_base_url(agent.id, &d.llm.base_url);
    let created = d
        .engine
        .services()
        .assistant_channels()
        .create_assistant_channel(
            d.fixture.target.company,
            d.fixture.target.actor,
            AssistantChannelRequest {
                agent_slug: "agent-builder".into(),
                channel_slug: "builder".into(),
                channel_name: "Builder".into(),
                reply_mode: ReplyMode::Autonomous,
                command_key: "builder".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap()
}

/// A verified company member with `role`, whose address is theirs.
async fn person(d: &Deployment, role: &str) -> (Uuid, String) {
    let (user, email) = verified_member(&d.fixture).await;
    sqlx::query("WITH cleared AS (DELETE FROM department_roles AS holder USING department_members AS member WHERE holder.company_id=member.company_id AND holder.department_id=member.department_id AND holder.principal_id=member.principal_id AND holder.role='admin' AND member.root_user_id = $1 AND $2::text='member') INSERT INTO department_roles (company_id, department_id, principal_id, role) SELECT member.company_id, member.department_id, member.principal_id, 'admin' FROM department_members AS member WHERE member.root_user_id = $1 AND $2::text='admin' ON CONFLICT DO NOTHING")
        .bind(user)
        .bind(role)
        .execute(d.p().pool())
        .await
        .unwrap();
    (user, email)
}

/// `from` writes `text` to the channel `to`: signed in through the app, or by email.
async fn write(d: &Deployment, from: &str, to: &str, text: &str, origin: IngressOrigin) {
    let headers = format!("Message-ID: <{}@example.test>\n", Uuid::new_v4());
    write_with(d, from, to, text, origin, headers).await;
}

async fn write_with(
    d: &Deployment,
    from: &str,
    to: &str,
    text: &str,
    origin: IngressOrigin,
    headers: String,
) {
    let ingested = d
        .threads
        .ingest_test_email_as(
            RawInboundPayload {
                headers: Some(headers),
                to: d.address(to),
                from: from.into(),
                subject: Some("Assistant".into()),
                text: Some(text.into()),
                ..Default::default()
            },
            origin,
        )
        .await
        .unwrap();
    assert!(ingested.accepted, "{:?}", ingested.reason());
}

/// Runs of the binding that are done with their steps: finished, or parked on the delivery of
/// the reply they published (no delivery engine runs here).
async fn finished_runs(d: &Deployment, binding: Uuid) -> i64 {
    d.count(&format!(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 AND binding_id = '{binding}' \
         AND (state IN ('succeeded', 'failed') OR waiting_reason = 'effect')"
    ))
    .await
}

/// Runs of the binding that published their reply and did not fail.
async fn replied(d: &Deployment, binding: Uuid) -> i64 {
    d.count(&format!(
        "SELECT count(*) FROM workflow_runs AS run WHERE run.company_id = $1 \
         AND run.binding_id = '{binding}' AND run.state <> 'failed' \
         AND (EXISTS (SELECT 1 FROM workflow_message_destinations AS reply \
           WHERE reply.company_id = run.company_id AND reply.run_id = run.id AND reply.kind = 'reply') \
           OR EXISTS (SELECT 1 FROM channel_reply_decisions AS final \
           WHERE final.company_id=run.company_id AND final.run_id=run.id AND final.state='published'))"
    ))
    .await
}

/// Each provisioning receipt of the binding's runs, oldest first.
async fn receipts(d: &Deployment, binding: Uuid) -> Vec<Value> {
    sqlx::query_scalar(
        "SELECT receipt.result FROM workflow_action_receipts AS receipt \
         JOIN workflow_runs AS run ON run.company_id = receipt.company_id AND run.id = receipt.run_id \
         WHERE run.binding_id = $1 ORDER BY receipt.created_at",
    )
    .bind(binding)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// A directly addressable agent, independent of any shared intake desk.
fn spec(slug: &str) -> Value {
    json!({"name":"Helper", "slug":slug, "system_prompt":"Answer the team briefly.",
        "provider":SCRIPTED_PROVIDER, "model":SCRIPTED_MODEL})
}

fn desk_spec(agent: &str, desk: &str, mode: ReplyMode) -> Value {
    json!({"agent_slug":agent, "channel_slug":desk, "channel_name":"Shared intake",
        "reply_mode":mode.as_str()})
}

/// D2 verification: a signed-in admin's request runs the Builder, which lists, then creates the
/// agent, a team channel and its active binding, all as the admin even though the Builder runs
/// as the owner (F036); the new channel then answers a message through its workflow.
#[tokio::test]
async fn builder_provisions_an_assistant_for_a_signed_in_admin() {
    let d = Deployment::new(vec![
        LlmTurn::tool_call(LIST_COMPANY_AGENTS, json!({})),
        LlmTurn::tool_call(CREATE_AGENT, spec("helper")),
        LlmTurn::text(r#"{"body": "Created helper."}"#),
        LlmTurn::text(r#"{"body": "Hello from helper."}"#),
    ])
    .await;
    let builder = builder(&d).await;
    let (admin, email) = person(&d, "admin").await;
    write(
        &d,
        &email,
        "builder",
        "Make me a helper.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the Builder's run finished", async || {
        replied(&d, builder).await == 1
    })
    .await;

    assert_eq!(
        replied(&d, builder).await,
        1,
        "the Builder's run replies too"
    );
    let receipts = receipts(&d, builder).await;
    assert_eq!(receipts.len(), 2, "{receipts:?}");
    let listed: Vec<&str> = receipts[0]["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|agent| agent["slug"].as_str().unwrap())
        .collect();
    assert_eq!(listed, ["agent-builder", "assistant"]);
    // Each model names the department owning its connection, here the root (Plan07 02A).
    assert_eq!(receipts[0]["models"].as_array().unwrap().len(), 1);
    assert_eq!(receipts[0]["models"][0]["provider"], SCRIPTED_PROVIDER);
    assert_eq!(receipts[0]["models"][0]["model"], SCRIPTED_MODEL);
    assert!(receipts[0]["models"][0]["department"].is_string());
    let created = &receipts[1];
    assert_eq!(created["agent"]["slug"], "helper", "{created}");
    assert_eq!(created["address"], d.address("helper"), "F051");
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();
    let (run_as, actor, active): (Uuid, Uuid, bool) = sqlx::query_as(
        "SELECT revision.run_as_user_id, revision.actor_id, binding.active \
         FROM workflow_bindings AS binding JOIN workflow_binding_revisions AS revision \
           ON revision.company_id = binding.company_id AND revision.binding_id = binding.id \
         WHERE binding.id = $1",
    )
    .bind(binding)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!((run_as, actor, active), (admin, admin, true));
    let builder_run_as: Uuid = sqlx::query_scalar(
        "SELECT run_as_user_id FROM workflow_binding_revisions WHERE binding_id = $1",
    )
    .bind(builder)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(builder_run_as, d.fixture.target.actor.user_id());
    let (principal, channel): (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT principal_id,channel_id FROM workflow_bindings WHERE id=$1")
            .bind(binding)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    assert_eq!(json!(principal), created["principal_id"]);
    assert!(channel.is_none());
    assert!(created.get("channel").is_none());
    assert_eq!(d.count("SELECT count(*) FROM addresses WHERE company_id=$1 AND slug='helper' AND target_kind='desk'").await, 0);

    // The new assistant answers its channel through the provisioned workflow.
    register_scripted_agent_base_url(
        Uuid::parse_str(created["agent"]["id"].as_str().unwrap()).unwrap(),
        &d.llm.base_url,
    );
    write(
        &d,
        &email,
        "helper",
        "Hi there",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the helper answered", async || {
        replied(&d, binding).await == 1
    })
    .await;
    assert_eq!(replied(&d, binding).await, 1, "the helper's run replies");
    assert_eq!(
        reply_count(&d).await,
        2,
        "the Builder's reply and the helper's"
    );
    assert_eq!(d.llm.finish().await.unwrap(), 4);
}

/// The Builder holds a conversation: a follow-up in the same thread reaches the agent with the
/// thread so far, so the earlier message is still in front of it.
#[tokio::test]
async fn builder_sees_the_conversation_so_far() {
    let mut d = Deployment::new(vec![
        LlmTurn::text(r#"{"body": "What should the new agent handle?"}"#),
        LlmTurn::text(r#"{"body": "A billing agent, then."}"#),
    ])
    .await;
    let builder = builder(&d).await;
    let (_, email) = person(&d, "admin").await;
    let first = format!("{}@example.test", Uuid::new_v4());
    write_with(
        &d,
        &email,
        "builder",
        "Make me an agent for the finance team.",
        IngressOrigin::TrustedApplication,
        format!("Message-ID: <{first}>\n"),
    )
    .await;
    d.run_until("the first answer", async || replied(&d, builder).await == 1)
        .await;
    write_with(
        &d,
        &email,
        "builder",
        "Billing questions.",
        IngressOrigin::TrustedApplication,
        format!(
            "Message-ID: <{}@example.test>\nIn-Reply-To: <{first}>\nReferences: <{first}>\n",
            Uuid::new_v4()
        ),
    )
    .await;
    d.run_until("the follow-up answer", async || {
        replied(&d, builder).await == 2
    })
    .await;

    let requests = d.llm.observed();
    let follow_up = requests[1].to_string();
    assert!(
        follow_up.contains(r#"\"untrusted_message\":\"Billing questions.\""#),
        "{follow_up}"
    );
    assert!(
        follow_up.contains("untrusted_history")
            && follow_up.contains("Make me an agent for the finance team."),
        "the follow-up sees the first message: {follow_up}"
    );
    assert!(
        !requests[0].to_string().contains("Billing questions."),
        "history is frozen when a run starts"
    );
    assert_eq!(d.llm.finish().await.unwrap(), 2);
}

/// The Builder's spec adds its own steps to the reply mode's: a classifier before the draft,
/// whose label the agent reads, and a rule before the reply that lets only billing questions
/// through. The new desk -- beside the agent's default one, which takes no steps -- runs them in
/// that order.
#[tokio::test]
async fn builder_adds_custom_steps_to_the_new_agents_workflow() {
    let mut desk = desk_spec("helper", "billing", ReplyMode::Autonomous);
    let labels = json!({"literal": {"type": "string", "enum": ["billing", "other"]}});
    desk["steps"] = json!([
        {"id": "topic", "slot": "before_draft", "type": "ai.classify", "with": {
            "agent": {"literal": "helper"},
            "context": {"object": {"untrusted_message": {"ref": "/input/message"}}},
            "output_schema": labels}},
        {"id": "billing_only", "slot": "before_reply", "type": "decision.rule",
            "with": {"data": {"ref": "/steps/topic/output"}, "data_schema": labels},
            "rule": {"cases": [{"when": {"eq": [{"ref": "/steps/topic/output"},
                {"literal": "billing"}]}, "choice": "send"}], "default": "hold"},
            "routes": {"choices": {"send": "$next", "hold": "$next"}}}
    ]);
    let mut d = Deployment::new(vec![
        LlmTurn::tool_call(CREATE_AGENT, spec("helper")),
        LlmTurn::tool_call(CREATE_DESK_FOR_AGENT, desk),
        LlmTurn::text(r#"{"body": "Created helper."}"#),
        LlmTurn::text(r#""billing""#),
        LlmTurn::text(r#"{"body": "Your invoice is attached."}"#),
    ])
    .await;
    let builder = builder(&d).await;
    let (_, email) = person(&d, "admin").await;
    write(
        &d,
        &email,
        "builder",
        "Make me a billing helper.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the Builder's run finished", async || {
        replied(&d, builder).await == 1
    })
    .await;
    let all = receipts(&d, builder).await;
    let agent = &all[0];
    let created = &all[1];
    assert_eq!(agent["agent"]["slug"], "helper", "{agent}");
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();

    register_scripted_agent_base_url(
        Uuid::parse_str(agent["agent"]["id"].as_str().unwrap()).unwrap(),
        &d.llm.base_url,
    );
    write(
        &d,
        &email,
        "billing",
        "Where is my invoice?",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the helper answered", async || {
        replied(&d, binding).await == 1
    })
    .await;
    assert_eq!(replied(&d, binding).await, 1, "billing passes the rule");
    let steps: Vec<String> = sqlx::query_scalar(
        "SELECT execution.step_id FROM workflow_executions AS execution \
         JOIN workflow_runs AS run \
           ON run.company_id = execution.company_id AND run.id = execution.run_id \
         WHERE run.binding_id = $1 ORDER BY execution.activation",
    )
    .bind(binding)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        steps,
        ["context", "topic", "draft", "billing_only", "reply"],
        "the custom steps run in their slots"
    );
    let draft = d.llm.observed().remove(4).to_string();
    assert!(
        draft.contains(r#"\"untrusted_topic\":\"billing\""#),
        "{draft}"
    );
    assert_eq!(d.llm.finish().await.unwrap(), 5);
}

/// An admin's message the Builder cannot act on yet, and a model that keeps listing: the listing
/// runs twice, the third identical request is refused before it runs, and the step fails as a
/// repeated call after three model calls instead of spending its whole allowance. The model saw
/// the message's subject as well as its body.
#[tokio::test]
async fn builder_stops_a_listing_loop_once_its_result_repeats() {
    let mut d = Deployment::new(vec![
        LlmTurn::tool_call(LIST_COMPANY_AGENTS, json!({})),
        LlmTurn::tool_call(LIST_COMPANY_AGENTS, json!({})),
        LlmTurn::tool_call(LIST_COMPANY_AGENTS, json!({})),
    ])
    .await;
    let builder = builder(&d).await;
    let (_, email) = person(&d, "admin").await;
    write(
        &d,
        &email,
        "builder",
        "we are in CET",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the Builder's run finished", async || {
        finished_runs(&d, builder).await == 1
    })
    .await;

    let failure: ListingLoopFailure = sqlx::query_as(
        "SELECT run.state, attempt.workflow_failure_code FROM workflow_runs AS run \
         JOIN workflow_executions AS execution \
           ON execution.company_id = run.company_id AND execution.run_id = run.id \
           AND execution.id = run.terminal_execution_id \
         JOIN background_tasks AS job \
           ON job.company_id = execution.company_id AND job.workflow_execution_id = execution.id \
         JOIN task_attempts AS attempt ON attempt.task_id = job.id \
         WHERE run.binding_id = $1",
    )
    .bind(builder)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(failure.state, "failed");
    assert_eq!(failure.workflow_failure_code, "agent.repeated_tool_call");
    let work: ListingLoopWork = sqlx::query_as(
        "SELECT jsonb_array_length(harness.checkpoint->'turns') AS turns, \
           jsonb_array_length(harness.checkpoint->'invocations') AS invocations \
         FROM task_harness_runs AS harness JOIN workflow_runs AS run \
           ON run.company_id = harness.company_id AND run.id = harness.workflow_run_id \
         WHERE run.binding_id = $1",
    )
    .bind(builder)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(work.turns, 3);
    assert_eq!(work.invocations, 2, "the third listing never ran");
    let first = d.llm.observed().remove(0).to_string();
    assert!(
        first.contains(r#"\"untrusted_subject\":\"Assistant\""#),
        "{first}"
    );
    assert_eq!(d.llm.finish().await.unwrap(), 3);
}

/// F037/F039: a plain member in the app, and an admin by email, get the forbidden refusal from
/// both tools; nothing is listed or provisioned.
#[tokio::test]
async fn builder_refuses_members_and_emailed_requests() {
    let d = Deployment::new(vec![
        LlmTurn::tool_call(LIST_COMPANY_AGENTS, json!({})),
        LlmTurn::tool_call(CREATE_AGENT, spec("helper")),
        LlmTurn::text(r#"{"body": "Not allowed."}"#),
        LlmTurn::tool_call(CREATE_AGENT, spec("helper")),
        LlmTurn::text(r#"{"body": "Not allowed."}"#),
    ])
    .await;
    let builder = builder(&d).await;
    let agents = d
        .count("SELECT count(*) FROM agents WHERE company_id = $1")
        .await;
    let channels = d
        .count("SELECT count(*) FROM channels WHERE company_id = $1")
        .await;

    let (_, member) = person(&d, "member").await;
    write(
        &d,
        &member,
        "builder",
        "Make me a helper.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the member's run finished", async || {
        replied(&d, builder).await == 1
    })
    .await;
    let (_, admin) = person(&d, "admin").await;
    write(
        &d,
        &admin,
        "builder",
        "Make me a helper.",
        IngressOrigin::ExternalTransport,
    )
    .await;
    d.run_until("the emailed run finished", async || {
        replied(&d, builder).await == 2
    })
    .await;

    let codes: Vec<Value> = receipts(&d, builder)
        .await
        .iter()
        .map(|receipt| receipt["error"]["code"].clone())
        .collect();
    assert_eq!(codes, vec![json!(PROVISIONING_FORBIDDEN); 3]);
    assert_eq!(
        replied(&d, builder).await,
        2,
        "the Builder explains, both times"
    );
    assert_eq!(
        d.count("SELECT count(*) FROM agents WHERE company_id = $1")
            .await,
        agents
    );
    assert_eq!(
        d.count("SELECT count(*) FROM channels WHERE company_id = $1")
            .await,
        channels
    );
    assert_eq!(d.llm.finish().await.unwrap(), 5);
}

/// D2.5: a reviewed assistant's answer waits for its reviewer, the requester, until the run's
/// own deadline.
#[tokio::test]
async fn reviewed_assistants_park_their_answer_until_the_run_deadline() {
    let d = Deployment::new(vec![
        LlmTurn::tool_call(CREATE_AGENT, spec("reviewed-agent")),
        LlmTurn::tool_call(
            CREATE_DESK_FOR_AGENT,
            desk_spec("reviewed-agent", "reviewed", ReplyMode::Reviewed),
        ),
        LlmTurn::text(r#"{"body": "Created."}"#),
        LlmTurn::text(r#"{"body": "A draft for review."}"#),
    ])
    .await;
    let builder = builder(&d).await;
    let (admin, email) = person(&d, "admin").await;
    write(
        &d,
        &email,
        "builder",
        "A reviewed helper.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the Builder's run finished", async || {
        replied(&d, builder).await == 1
    })
    .await;
    let all = receipts(&d, builder).await;
    let agent = &all[0];
    let created = &all[1];
    assert_eq!(created["reply_mode"], "reviewed", "{created}");
    register_scripted_agent_base_url(
        Uuid::parse_str(agent["agent"]["id"].as_str().unwrap()).unwrap(),
        &d.llm.base_url,
    );
    let binding = Uuid::parse_str(created["binding_id"].as_str().unwrap()).unwrap();
    write(
        &d,
        &email,
        "reviewed",
        "Question",
        IngressOrigin::TrustedApplication,
    )
    .await;
    d.run_until("the answer waits for review", async || {
        d.count(&format!(
            "SELECT count(*) FROM workflow_runs WHERE company_id = $1 \
             AND binding_id = '{binding}' AND waiting_reason = 'decision'"
        ))
        .await
            == 1
    })
    .await;
    let (expires_with_run, reviewer): (bool, Value) = sqlx::query_as(
        "SELECT wait.deadline = run.deadline, revision.params -> 'reviewer' \
         FROM workflow_waits AS wait \
         JOIN workflow_runs AS run ON run.company_id = wait.company_id AND run.id = wait.run_id \
         JOIN workflow_binding_revisions AS revision ON revision.company_id = run.company_id \
           AND revision.binding_id = run.binding_id AND revision.revision = run.binding_revision \
         WHERE run.binding_id = $1 AND wait.reason = 'decision'",
    )
    .bind(binding)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert!(expires_with_run);
    // The reviewer is the requester's person principal, which the decision resolves.
    assert_eq!(
        reviewer,
        json!(d.fixture.principal(admin).await.to_string())
    );
    assert_eq!(d.llm.finish().await.unwrap(), 4);
}

#[derive(sqlx::FromRow)]
struct ListingLoopFailure {
    state: String,
    workflow_failure_code: String,
}
#[derive(sqlx::FromRow)]
struct ListingLoopWork {
    turns: i32,
    invocations: i32,
}

async fn reply_count(d: &Deployment) -> usize {
    replies(d).await.len() + d.count(
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id=$1 AND state='published'"
    ).await as usize
}

/// 01DEP-P03-D8/D9 end to end: a department led by a person has a plain desk; when an agent takes
/// the lead the desk answers through it, and after the lead moves to another agent the same desk
/// and binding answer through the new lead.
#[tokio::test]
async fn department_lead_desk_answers_through_its_current_lead() {
    use crate::adapters::persistence::department::PostgresDepartments;
    use crate::application::ports::department::{
        DepartmentPersistence, DepartmentScope, DepartmentWrite,
    };
    use crate::entities::department::DepartmentRole;
    let d = Deployment::new(vec![
        LlmTurn::text(r#"{"body": "From the first lead."}"#),
        LlmTurn::text(r#"{"body": "From the second lead."}"#),
    ])
    .await;
    let p = d.p();
    let company = d.fixture.target.company;
    let owner = d.fixture.target.actor;
    let agents = crate::adapters::persistence::test_support::company_agents(p);
    let mut leads = Vec::new();
    for slug in ["first-lead", "second-lead"] {
        let created = agents
            .create(
                owner,
                company,
                AgentWrite {
                    name: slug.into(),
                    slug: slug.into(),
                    system_prompt: Some("Answer briefly.".into()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        register_scripted_agent_base_url(created.agent.id, &d.llm.base_url);
        let principal: Uuid =
            sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
                .bind(company.as_uuid())
                .bind(created.agent.id)
                .fetch_one(p.pool())
                .await
                .unwrap();
        leads.push((
            created.agent.id,
            crate::entities::transport::PrincipalId::new(principal),
        ));
    }
    let departments = PostgresDepartments::new(
        p.clone(),
        crate::adapters::persistence::test_support::provisioning_templates(),
    );
    let scope = DepartmentScope {
        actor: owner,
        company,
    };
    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company.as_uuid())
    .bind(owner.user_id())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let department = departments
        .create(
            scope,
            DepartmentWrite {
                name: "Ops".into(),
                slug: "ops".into(),
                ..DepartmentWrite::default()
            },
            Some(crate::entities::transport::PrincipalId::new(
                owner_principal,
            )),
        )
        .await
        .unwrap();
    departments
        .assign_role(
            scope,
            department.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: leads[0].1,
                decider: false,
            },
        )
        .await
        .unwrap();
    let binding: Uuid = sqlx::query_scalar(
        "SELECT (result->>'binding_id')::uuid FROM workflow_provisioning_commands \
         WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(format!("department:{}", department.id))
    .fetch_one(p.pool())
    .await
    .unwrap();
    let (sender, email) = person(&d, "admin").await;
    let principal =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(company.as_uuid())
            .bind(sender)
            .fetch_one(p.pool())
            .await
            .unwrap();
    departments
        .add_member(
            scope,
            department.id,
            crate::entities::transport::PrincipalId::new(principal),
        )
        .await
        .unwrap();
    write(
        &d,
        &email,
        "ops",
        "Who answers?",
        IngressOrigin::TrustedApplication,
    )
    .await;
    Box::pin(d.run_until("the first lead answered", async || {
        replied(&d, binding).await == 1
    }))
    .await;
    departments
        .assign_role(
            scope,
            department.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: leads[1].1,
                decider: false,
            },
        )
        .await
        .unwrap();
    write(
        &d,
        &email,
        "ops",
        "And now?",
        IngressOrigin::TrustedApplication,
    )
    .await;
    Box::pin(d.run_until("the second lead answered", async || {
        replied(&d, binding).await == 2
    }))
    .await;
    let answered_by: Vec<Uuid> = sqlx::query_scalar(
        "SELECT exchange.agent_id FROM agent_history_exchanges AS exchange \
         JOIN workflow_runs AS run ON run.company_id = exchange.company_id \
          AND run.id = exchange.run_id \
         WHERE run.binding_id = $1 ORDER BY run.created_at",
    )
    .bind(binding)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(answered_by, [leads[0].0, leads[1].0]);
    assert_eq!(d.llm.finish().await.unwrap(), 2);
}

/// The system text of a scripted request, whose content is a list of text parts.
fn system_text(request: &Value) -> String {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "system")
        .flat_map(|message| message["content"].as_array().cloned().unwrap_or_default())
        .map(|part| part["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// 03C.1 (C003, 01DEP-P03-D11): the lead answering on its department's desk is given the
/// department's name and charter, that it is the lead, and the desks around it, as system text
/// after its own instructions; the same member agent answering on its own desk is given none.
#[tokio::test]
async fn department_context_reaches_the_lead_on_its_department_desk() {
    use crate::adapters::persistence::department::PostgresDepartments;
    use crate::application::ports::department::{
        DepartmentPersistence, DepartmentScope, DepartmentWrite,
    };
    use crate::entities::department::DepartmentRole;
    let mut d = Deployment::new(vec![
        LlmTurn::text(r#"{"body": "From the lead."}"#),
        LlmTurn::text(r#"{"body": "From the member."}"#),
    ])
    .await;
    let p = d.p().clone();
    let company = d.fixture.target.company;
    let owner = d.fixture.target.actor;
    let agents = crate::adapters::persistence::test_support::company_agents(&p);
    let mut created = Vec::new();
    for slug in ["ops-lead", "helper"] {
        let agent = agents
            .create(
                owner,
                company,
                AgentWrite {
                    name: slug.into(),
                    slug: slug.into(),
                    system_prompt: Some("Answer briefly.".into()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap()
            .agent;
        register_scripted_agent_base_url(agent.id, &d.llm.base_url);
        let principal: Uuid =
            sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
                .bind(company.as_uuid())
                .bind(agent.id)
                .fetch_one(p.pool())
                .await
                .unwrap();
        created.push((
            agent.id,
            crate::entities::transport::PrincipalId::new(principal),
        ));
    }
    let departments = PostgresDepartments::new(
        p.clone(),
        crate::adapters::persistence::test_support::provisioning_templates(),
    );
    let scope = DepartmentScope {
        actor: owner,
        company,
    };
    let department = departments
        .create(
            scope,
            DepartmentWrite {
                name: "Ops".into(),
                slug: "ops".into(),
                charter: Some("Keep the lights on.".into()),
                ..DepartmentWrite::default()
            },
            None,
        )
        .await
        .unwrap();
    departments
        .assign_role(
            scope,
            department.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: created[0].1,
                decider: false,
            },
        )
        .await
        .unwrap();
    departments
        .add_member(scope, department.id, created[1].1)
        .await
        .unwrap();
    let binding = |key: String| {
        let p = p.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT (result->>'binding_id')::uuid FROM workflow_provisioning_commands \
                 WHERE company_id = $1 AND command_key = $2",
            )
            .bind(company.as_uuid())
            .bind(key)
            .fetch_one(p.pool())
            .await
            .unwrap()
        }
    };
    let ops = binding(format!("department:{}", department.id)).await;
    let helper: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(created[1].1.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let (sender, email) = person(&d, "admin").await;
    let principal =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(company.as_uuid())
            .bind(sender)
            .fetch_one(p.pool())
            .await
            .unwrap();
    departments
        .add_member(
            scope,
            department.id,
            crate::entities::transport::PrincipalId::new(principal),
        )
        .await
        .unwrap();
    write(
        &d,
        &email,
        "ops",
        "Who answers?",
        IngressOrigin::TrustedApplication,
    )
    .await;
    Box::pin(d.run_until("the lead answered", async || replied(&d, ops).await == 1)).await;
    let lead = system_text(&d.llm.observed()[0]);
    let expected = format!(
        "Answer briefly.\n\n\
         Department: Ops (ops). This conversation is on a desk the department owns.\n\
         Charter:\nKeep the lights on.\n\
         You answer as this department's lead.\n\
         Desks around this department:\n\
         - This department's desk: {}\n\
         - Parent department Workflow tests (workflow-tests): no address\n\
         - Agent helper (helper): {}\n\
         - Agent ops-lead (ops-lead, lead): {}\n\n",
        d.address("ops"),
        d.address("helper"),
        d.address("ops-lead"),
    );
    assert!(lead.contains(&expected), "{lead}");
    write(
        &d,
        &email,
        "helper",
        "And you?",
        IngressOrigin::TrustedApplication,
    )
    .await;
    Box::pin(d.run_until("the member answered", async || {
        replied(&d, helper).await == 1
    }))
    .await;
    let member = system_text(&d.llm.observed()[0]);
    assert!(member.starts_with("Answer briefly."), "{member}");
    assert!(!member.contains("Department:"), "{member}");
    assert_eq!(d.llm.finish().await.unwrap(), 2);
}

/// p05 D1.7 r9 (T12): the Agent Builder copied from the library by a person gets its own
/// workflow with `approvers = [that person]`; a message to its direct address runs it, its
/// `apply_blueprint` parks for that person, and once they approve it applies as them.
#[tokio::test]
async fn library_builder_copy_parks_its_apply_for_the_copier_and_applies_as_them() {
    use crate::application::blueprint::{BlueprintUseCases, Encoding};
    use crate::application::use_cases::builtin_agent_library::{
        BuiltinAgentLibraryPersistence, agent_builder_definition,
    };
    use crate::application::workflow::decisions::{
        DecisionCommandKey, DecisionId, SubmitDecision, WorkflowDecisions,
    };
    use crate::application::workflow::templates::APPROVERS;
    let d = Deployment::new(vec![]).await;
    let p = d.p();
    let company = d.fixture.target.company;
    BuiltinAgentLibraryPersistence::ensure_library_agent(p, agent_builder_definition())
        .await
        .unwrap();
    let library: Uuid = sqlx::query_scalar(
        "SELECT id FROM agents WHERE company_id IS NULL AND slug = 'agent-builder'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    let (admin, email) = person(&d, "admin").await;
    let (root, slug): (Uuid, String) =
        sqlx::query_as("SELECT id, slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let copier = WorkflowActor::authenticated(admin).unwrap();
    let mut copied = agent_builder_definition().write;
    copied.tool_bindings = None;
    copied.provider = Some(SCRIPTED_PROVIDER.into());
    copied.model = Some(SCRIPTED_MODEL.into());
    let agent = Box::pin(
        crate::adapters::persistence::test_support::company_agents(p).copy_from_library(
            copier,
            company,
            library,
            copied,
            // Placed in the root, which becomes its runs' own unit.
            Some(crate::application::use_cases::agent::AgentPlacement {
                department: crate::entities::department::DepartmentId::new(root),
                role: None,
            }),
        ),
    )
    .await
    .unwrap()
    .agent;
    let admin_principal = d.fixture.principal(admin).await;
    let (binding, params, agent_principal): (Uuid, Value, Uuid) = sqlx::query_as(
        "SELECT binding.id, revision.params, principal.id FROM workflow_bindings AS binding \
         JOIN principals AS principal ON principal.company_id = binding.company_id \
           AND principal.id = binding.principal_id \
         JOIN workflow_binding_revisions AS revision ON revision.company_id = binding.company_id \
           AND revision.binding_id = binding.id \
         WHERE principal.agent_id = $1 ORDER BY revision.revision DESC LIMIT 1",
    )
    .bind(agent.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        params[APPROVERS],
        json!([{"kind": "principal", "id": admin_principal}]),
        "the copier approves the copy's applies"
    );

    let proposed = json!({"format_version": 1,
        "unit": {"slug": slug, "charter": "Proposed by the Builder."}});
    let templates = crate::adapters::persistence::test_support::provisioning_templates();
    let digest = BlueprintUseCases::new(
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
    .preview(
        admin,
        company.as_uuid(),
        crate::entities::department::DepartmentId::new(root),
        &serde_json::to_vec(&proposed).unwrap(),
        Encoding::Json,
    )
    .await
    .unwrap()
    .plan_digest
    .unwrap();
    let mut llm = scripted_llm(vec![
        LlmTurn::tool_call(READ_UNIT_BLUEPRINT, json!({"unit": slug})),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "document": proposed, "plan_digest": digest}),
        ),
        LlmTurn::text(r#"{"body": "Applied."}"#),
        LlmTurn::tool_call(
            APPLY_BLUEPRINT,
            json!({"target": slug, "plan_digest": digest, "document": {"format_version": 1,
                "unit": {"slug": slug, "charter": "Proposed by mail."}}}),
        ),
        LlmTurn::text(r#"{"body": "Not allowed."}"#),
    ])
    .await;
    register_scripted_agent_base_url(agent.id, &llm.base_url);
    write(
        &d,
        &email,
        "agent-builder",
        "Set the company charter.",
        IngressOrigin::TrustedApplication,
    )
    .await;
    let waiting = format!(
        "SELECT count(*) FROM workflow_runs WHERE company_id = $1 \
         AND binding_id = '{binding}' AND waiting_reason = 'decision'"
    );
    d.run_until("the apply waits for the copier", async || {
        d.count(&waiting).await == 1
    })
    .await;
    let charter = "SELECT count(*) FROM departments WHERE company_id = $1 AND is_root \
                   AND charter = 'Proposed by the Builder.'";
    assert_eq!(d.count(charter).await, 0, "nothing applies before approval");
    let (decision, reviewers): (Uuid, Vec<Uuid>) = sqlx::query_as(
        "SELECT decision.id, ARRAY(SELECT reviewer.principal_id FROM workflow_decision_reviewers \
           AS reviewer WHERE reviewer.company_id = decision.company_id \
           AND reviewer.decision_id = decision.id) \
         FROM workflow_decisions AS decision JOIN workflow_runs AS run \
           ON run.company_id = decision.company_id AND run.id = decision.run_id \
         WHERE run.binding_id = $1",
    )
    .bind(binding)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(reviewers, [admin_principal], "parked for the copier alone");
    let view = p
        .read_decision(company, copier, DecisionId(decision))
        .await
        .unwrap();
    p.submit_decision(SubmitDecision {
        company,
        actor: copier,
        decision: view.decision,
        command_key: DecisionCommandKey::parse("approve-library-copy").unwrap(),
        expected_revision: view.revision,
        expected_artifact: view.artifact_digest,
        choice: "approve".into(),
        feedback: String::new(),
        data: json!({}),
        teach: None,
    })
    .await
    .unwrap();
    d.run_until("the approved apply replied", async || {
        replied(&d, binding).await == 1
    })
    .await;
    assert_eq!(d.count(charter).await, 1, "applied once approved");
    let (actor, proposer, origin): (Uuid, Uuid, String) = sqlx::query_as(
        "SELECT actor_principal_id, proposer_principal_id, origin \
         FROM blueprint_applications WHERE company_id = $1",
    )
    .bind(company.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        (actor, proposer, origin.as_str()),
        (admin_principal, agent_principal, "agent"),
        "applied as the copier, proposed by the copy"
    );

    // The same person by email is a message-origin root with no application author: the apply
    // is refused as forbidden before anyone is asked (r9 R8-F2 stand-in).
    write(
        &d,
        &email,
        "agent-builder",
        "Change the charter again.",
        IngressOrigin::ExternalTransport,
    )
    .await;
    d.run_until("the emailed run replied", async || {
        replied(&d, binding).await == 2
    })
    .await;
    let answer = llm.observed().last().unwrap()["messages"].to_string();
    assert!(answer.contains(PROVISIONING_FORBIDDEN), "{answer}");
    assert_eq!(
        d.count(&format!(
            "SELECT count(*) FROM workflow_decisions AS decision JOIN workflow_runs AS run \
             ON run.company_id = decision.company_id AND run.id = decision.run_id \
             WHERE run.company_id = $1 AND run.binding_id = '{binding}'"
        ))
        .await,
        1,
        "the emailed apply asks no one"
    );
    assert_eq!(d.count(charter).await, 1, "and changes nothing");
    assert_eq!(llm.finish().await.unwrap(), 5);
}
