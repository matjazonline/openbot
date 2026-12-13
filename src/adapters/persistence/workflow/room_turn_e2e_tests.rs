//! Plan 09 p03 B1 end to end on the production engine: a person asks one agent in a room, its
//! reply addresses a second agent through structured `mentions`, and the second agent's turn runs
//! after it in the same discussion (gate 09R-P03-D1 D1.5–D1.9, r4; 09R-C003 items 1 and 5).
use super::*;
use crate::application::ports::channel::RoomCreate;
use crate::entities::room_addressing::MentionSpan;
use crate::use_cases::thread::{CanonicalMessageIngress, IngressOrigin};

/// A second product agent answering through the same scripted model.
async fn scripted_agent(d: &Deployment, slug: &str, base_url: &str) -> Uuid {
    agent_with_tools(d, slug, base_url, "Answer briefly.", Vec::new()).await
}

/// A product agent holding the built-in `tools`, answering through `base_url`.
async fn agent_with_tools(
    d: &Deployment,
    slug: &str,
    base_url: &str,
    prompt: &str,
    tools: Vec<crate::entities::agent_capability::AgentBuiltinTool>,
) -> Uuid {
    let templates =
        crate::adapters::persistence::workflow::provisioning::ProvisioningDeployment::new(
            Arc::new(
                crate::application::workflow::templates::TemplateCatalogue::shipped(
                    &crate::adapters::workflow_source::WorkflowSourceDecoder,
                )
                .unwrap(),
            ),
            &[],
            APP_DOMAIN,
        );
    let created = crate::adapters::persistence::company_agent::CompanyAgentService::new(
        d.p().clone(),
        templates,
    )
    .create(
        d.fixture.target.actor,
        d.fixture.target.company,
        AgentWrite {
            name: format!("Agent {slug}"),
            slug: slug.into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some(prompt.into()),
            tool_bindings: (!tools.is_empty()).then(|| {
                tools
                    .into_iter()
                    .map(crate::entities::agent_capability::AgentToolBinding::builtin)
                    .collect()
            }),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    register_scripted_agent_base_url(created.agent.id, base_url);
    created.agent.id
}

pub(super) async fn agent_principal(d: &Deployment, slug: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT principal.id FROM principals AS principal JOIN agents AS agent \
           ON agent.company_id = principal.company_id AND agent.id = principal.agent_id \
         WHERE principal.company_id = $1 AND agent.slug = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(slug)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

pub(super) async fn owner_principal(d: &Deployment) -> Uuid {
    sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

pub(super) async fn handle_of(d: &Deployment, principal: Uuid) -> String {
    sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2 AND is_primary",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(principal)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// A room in the company's root unit with `members`, created by the owner.
pub(super) async fn open_room(d: &Deployment, slug: &str, members: &[Uuid]) -> Uuid {
    let unit: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(d.fixture.target.company.as_uuid())
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    open_room_in(d, slug, unit, members).await
}

/// [`open_room`] in `unit`.
pub(super) async fn open_room_in(d: &Deployment, slug: &str, unit: Uuid, members: &[Uuid]) -> Uuid {
    let company = d.fixture.target.company.as_uuid();
    ChannelPersistence::create_room(
        d.p(),
        d.fixture.target.actor,
        company,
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

/// The owner asks in the room, mentioning `mentioned` (principal, handle) with structured spans.
async fn ask(d: &Deployment, room: Uuid, mentioned: &[(Uuid, String)], text: &str) -> (Uuid, Uuid) {
    ask_in(d, room, None, mentioned, text).await
}

/// [`ask`], into an existing thread when `thread` names one.
async fn ask_in(
    d: &Deployment,
    room: Uuid,
    thread: Option<Uuid>,
    mentioned: &[(Uuid, String)],
    text: &str,
) -> (Uuid, Uuid) {
    let ingested = try_ask_in(d, room, thread, mentioned, text).await.unwrap();
    assert!(ingested.accepted, "{:?}", ingested.rejection);
    let message = ingested.inbound_message.unwrap();
    (message.thread_id, message.canonical_id.as_uuid())
}

/// [`ask_in`] through the production ingress, returning its outcome whatever it is.
async fn try_ask_in(
    d: &Deployment,
    room: Uuid,
    thread: Option<Uuid>,
    mentioned: &[(Uuid, String)],
    text: &str,
) -> AppResult<crate::use_cases::thread::InboundIngestResult> {
    let owner: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    try_ask_as(d, room, thread, mentioned, text, owner).await
}

/// [`try_ask_in`] from the account with `email`.
async fn try_ask_as(
    d: &Deployment,
    room: Uuid,
    thread: Option<Uuid>,
    mentioned: &[(Uuid, String)],
    text: &str,
    email: String,
) -> AppResult<crate::use_cases::thread::InboundIngestResult> {
    let mut body = String::new();
    let mut spans = Vec::new();
    for (principal, handle) in mentioned {
        let token = format!("@{handle}");
        spans.push(MentionSpan {
            start: body.len(),
            end: body.len() + token.len(),
            principal: crate::entities::transport::PrincipalId::new(*principal),
        });
        body.push_str(&token);
        body.push(' ');
    }
    body.push_str(text);
    let mut ingress = CanonicalMessageIngress::new(
        d.fixture.target.company.as_uuid(),
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(email).unwrap(),
        body,
        IngressOrigin::TrustedApplication,
    )
    .with_subject("Room question")
    .with_mentions(spans);
    if let Some(thread) = thread {
        ingress = ingress.with_target_thread(thread);
    }
    d.threads.ingest_canonical(ingress).await
}

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Published {
    pub(super) message_id: Uuid,
    pub(super) author_principal_id: Uuid,
    pub(super) clean_text_body: String,
    pub(super) entry_kind: String,
    pub(super) origin: String,
    pub(super) mention_source: String,
}

/// The thread's agent-authored conversation entries, oldest first.
pub(super) async fn published(d: &Deployment, thread: Uuid) -> Vec<Published> {
    sqlx::query_as(
        "SELECT message.id AS message_id, message.author_principal_id, message.clean_text_body, \
           association.entry_kind, header.origin, header.mention_source \
         FROM thread_messages AS association \
         JOIN messages AS message ON message.company_id = association.company_id \
           AND message.id = association.message_id \
         JOIN room_message_addressing AS header ON header.company_id = association.company_id \
           AND header.message_id = association.message_id \
         WHERE association.company_id = $1 AND association.thread_id = $2 AND message.role = 'agent' \
         ORDER BY message.created_at, message.id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion() {
    // The first reply names the second agent by its display label (D1.8 r4), the second answers.
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Over to you", "mentions": ["agent SECOND", "Nobody Here"]}).to_string(),
    )]))
    .await;
    // The second agent's model is scripted once the owner's handle is known: its reply names the
    // owner in prose only, which must address nobody (09R-C003 item 5(c)).
    let owner_handle = handle_of(&d, owner_principal(&d).await).await;
    // Its request is captured to show what the second agent sees (B1-R1-F1).
    let seen = Arc::new(std::sync::Mutex::new(None::<Value>));
    let capture = seen.clone();
    let second_llm = crate::services::test_support::scripted_scenario(vec![
        crate::services::test_support::ScriptedExchange::new(
            move |request| {
                *capture.lock().unwrap() = Some(request.body.clone());
                Ok(())
            },
            crate::services::test_support::ScriptedResponse::json_body(
                LlmTurn::text(json!({"body": format!("Done, thanks @{owner_handle}")}).to_string())
                    .into_body(0),
            ),
        ),
    ])
    .await;
    let second_agent = scripted_agent(&d, "second", &second_llm.base_url).await;
    let (assistant, second_principal, owner) = (
        agent_principal(&d, "assistant").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let second_handle = handle_of(&d, second_principal).await;
    let room = open_room(&d, "duo", &[owner, assistant, second_principal]).await;
    let assistant_handle = handle_of(&d, assistant).await;
    let (thread, _) = ask(&d, room, &[(assistant, assistant_handle)], "please start").await;
    Box::pin(d.run_until("both agents answered in the room", async || {
        published(&d, thread).await.len() == 2
            && d.count(
                "SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'",
            )
            .await
                == 2
    }))
    .await;
    let replies = published(&d, thread).await;
    assert_eq!(replies[0].author_principal_id, assistant);
    assert_eq!(
        replies[0].clean_text_body,
        format!("@{second_handle} Over to you")
    );
    assert_eq!(
        (
            replies[0].entry_kind.as_str(),
            replies[0].origin.as_str(),
            replies[0].mention_source.as_str()
        ),
        ("conversation", "agent", "structured")
    );
    let addressed: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT principal_id, reason FROM room_message_addressees WHERE company_id = $1 AND message_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(replies[0].message_id)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(addressed, vec![(second_principal, "mention".to_string())]);
    let unresolved: serde_json::Value = sqlx::query_scalar(
        "SELECT proposal.integrity_document->'room_recipients'->'unresolved' FROM channel_reply_proposals AS proposal \
         JOIN channel_reply_decisions AS final ON final.company_id = proposal.company_id \
           AND final.run_id = proposal.run_id AND final.proposal_id = proposal.id \
         WHERE final.company_id = $1 AND final.message_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(replies[0].message_id)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        unresolved,
        json!(["Nobody Here"]),
        "an unknown name is recorded, never addressed"
    );
    // The second reply addresses nobody and starts nothing.
    assert_eq!(replies[1].author_principal_id, second_principal);
    assert_eq!(
        replies[1].clean_text_body,
        format!("Done, thanks @{owner_handle}")
    );
    let prose: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_message_addressees WHERE company_id = $1 AND message_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(replies[1].message_id)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        prose, 0,
        "an agent's prose @handle and its reply address nobody"
    );
    assert_eq!(
        (
            replies[1].origin.as_str(),
            replies[1].mention_source.as_str()
        ),
        ("agent", "none")
    );
    // Both turns ran in one discussion, in order, as the room's actor; the successor continued
    // the trace one hop further, and its run proved the thread input.
    let order: Vec<(Uuid, i64, Uuid, Uuid, bool)> = sqlx::query_as(
        "SELECT turn.member_principal_id, turn.sequence, turn.discussion_id, run.actor_id, \
           COALESCE(session.thread_input_proven, false) \
         FROM room_turns AS turn JOIN workflow_runs AS run ON run.company_id = turn.company_id AND run.id = turn.run_id \
         LEFT JOIN workflow_agent_sessions AS session ON session.company_id = run.company_id AND session.run_id = run.id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 ORDER BY turn.sequence",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(order.len(), 2);
    assert_eq!((order[0].0, order[0].1), (assistant, 1));
    assert_eq!((order[1].0, order[1].1), (second_principal, 2));
    assert_eq!(
        order[0].2, order[1].2,
        "the successor inherits the discussion"
    );
    assert!(
        order
            .iter()
            .all(|turn| turn.3 == d.fixture.target.actor.user_id())
    );
    assert!(order[1].4, "the second agent's run proved its thread input");
    let hops: Vec<(String, i32)> = sqlx::query_as(
        "SELECT origin, hop_count FROM workflow_message_intents WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY hop_count",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(hops[0].0, "application");
    assert_eq!(
        &hops[1..],
        &[
            ("internal".to_string(), hops[0].1 + 1),
            ("internal".to_string(), hops[0].1 + 2)
        ]
    );
    let request = seen
        .lock()
        .unwrap()
        .take()
        .expect("the second agent's model was asked");
    assert_second_agent_sees_the_first_reply(&request, &second_handle);
    assert_foreign_exchange_refuses_authorship(&d, replies[0].message_id, second_agent).await;
    assert_publication_retry_enqueues_nothing(&d, replies[0].message_id, second_principal).await;
    assert_retired_publication_is_refused(&d, replies[0].message_id, assistant, second_principal)
        .await;
    assert_eq!(d.llm.finish().await.unwrap(), 1);
    assert_eq!(second_llm.finish().await.unwrap(), 1);
}

/// r6 F14: a member run with a completed exchange by another agent loses its author in both the
/// planner's route and the database's sender rule. The exchange is forged in a rolled-back
/// transaction with triggers off; the real guards make it unreachable.
async fn assert_foreign_exchange_refuses_authorship(
    d: &Deployment,
    published: Uuid,
    other_agent: Uuid,
) {
    let company = d.fixture.target.company;
    let (run, execution, invocation, source): (Uuid, Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT final.run_id, final.execution_id, proposal.invocation_id, \
           (proposal.integrity_document->>'source_message')::uuid \
         FROM channel_reply_decisions AS final JOIN channel_reply_proposals AS proposal \
           ON proposal.company_id = final.company_id AND proposal.run_id = final.run_id AND proposal.id = final.proposal_id \
         WHERE final.company_id = $1 AND final.message_id = $2",
    )
    .bind(company.as_uuid())
    .bind(published)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let sender = "SELECT sender_principal_id FROM workflow_message_sender($1, $2, $3, $4)";
    let mut tx = d.p().pool().begin().await.unwrap();
    let own: Option<Uuid> = sqlx::query_scalar(sender)
        .bind(company.as_uuid())
        .bind(run)
        .bind(execution)
        .bind(invocation)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(own.is_some(), "the member authors its own run");
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE agent_history_exchanges SET agent_id = $3 WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company.as_uuid())
    .bind(run)
    .bind(other_agent)
    .execute(&mut *tx)
    .await
    .unwrap();
    let forged: Option<Uuid> = sqlx::query_scalar(sender)
        .bind(company.as_uuid())
        .bind(run)
        .bind(execution)
        .bind(invocation)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        forged, None,
        "the database refuses another agent's exchange"
    );
    let route = super::super::super::super::message::final_reply_route_on(
        &mut tx,
        crate::application::workflow::actions::ActionScope {
            company,
            run: RunId::new(run),
            execution: crate::domain::workflow::ExecutionId::new(execution),
        },
        crate::entities::message::CanonicalMessageId::new(source),
    )
    .await;
    assert!(
        matches!(&route, Err(error) if error.to_string().contains("produced by another agent")),
        "the planner's route refuses it too: {route:?}"
    );
    tx.rollback().await.unwrap();
}

/// A thread's turn: (message, sequence, state, reason, run).
type TurnRow = (Uuid, i64, String, Option<String>, Option<Uuid>);

/// The intents of `thread`'s person messages: (message, outcome, matched run).
pub(super) async fn person_intents(
    d: &Deployment,
    thread: Uuid,
) -> Vec<(Uuid, Option<String>, Option<Uuid>)> {
    sqlx::query_as(
        "SELECT message_id, outcome, matched_run_id FROM workflow_message_intents \
         WHERE company_id = $1 AND thread_id = $2 AND origin <> 'internal' ORDER BY created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// The owner answers `question` in its room thread, optionally addressing `mentioned` too.
async fn answer_in_room(
    d: &Deployment,
    room: Uuid,
    thread: Uuid,
    question: Uuid,
    mentioned: Option<(Uuid, String)>,
    text: &str,
) -> Uuid {
    let owner: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
        .bind(d.fixture.target.actor.user_id())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    let mut body = String::new();
    let mut spans = Vec::new();
    if let Some((principal, handle)) = mentioned {
        let token = format!("@{handle}");
        spans.push(MentionSpan {
            start: 0,
            end: token.len(),
            principal: crate::entities::transport::PrincipalId::new(principal),
        });
        body.push_str(&token);
        body.push(' ');
    }
    body.push_str(text);
    let ingested = d
        .threads
        .ingest_canonical(
            CanonicalMessageIngress::new(
                d.fixture.target.company.as_uuid(),
                AddressTarget::Desk(room),
                crate::application::ports::thread::qualified_email_identity(owner).unwrap(),
                body,
                IngressOrigin::TrustedApplication,
            )
            .with_target_thread(thread)
            .with_reply_to_message(crate::entities::message::CanonicalMessageId::new(question))
            .with_mentions(spans),
        )
        .await
        .unwrap();
    assert!(ingested.accepted, "{:?}", ingested.rejection);
    ingested.inbound_message.unwrap().canonical_id.as_uuid()
}

/// Replace the agent's own workflow with the shipped "human input, then final reply" response
/// example (`message.ask` on the source message, then a data.map final), keeping its binding.
pub(super) async fn ask_back_workflow(d: &Deployment, slug: &str, room_ready: bool) {
    let example =
        crate::application::workflow::channel_reply::examples::response_examples().remove(3);
    let mut source = example.source;
    // A room member's response declares the recipients it may address (gate 09R-P03-D1 r4).
    if room_ready {
        room_ready_output(&mut source, "start");
    }
    Box::pin(own_workflow(
        d,
        slug,
        source,
        example.contract,
        BTreeMap::new(),
    ))
    .await;
}

/// Declare the room reply's `mentions` on the workflow output and on its final step `last`.
fn room_ready_output(source: &mut Value, last: &str) {
    let mentions =
        json!({"type": "array", "maxItems": 16, "items": {"type": "string", "maxLength": 160}});
    source["output_schema"]["properties"]["mentions"] = mentions.clone();
    source["steps"][last]["with"]["output_schema"]["literal"]["properties"]["mentions"] = mentions;
}

/// Publish `source` as the agent's own workflow, keeping its binding with `resources` added, and
/// configure its room/desk responder with `contract`.
async fn own_workflow(
    d: &Deployment,
    slug: &str,
    source: Value,
    contract: crate::application::workflow::channel_reply::ChannelReplyContract,
    resources: BTreeMap<
        crate::domain::workflow::ResourceName,
        crate::domain::workflow::RuntimeResourceId,
    >,
) {
    Box::pin(own_workflow_with(
        d, slug, source, contract, resources, None,
    ))
    .await;
}

/// [`own_workflow`] with the binding's parameters replaced by `params` when given.
async fn own_workflow_with(
    d: &Deployment,
    slug: &str,
    mut source: Value,
    contract: crate::application::workflow::channel_reply::ChannelReplyContract,
    resources: BTreeMap<
        crate::domain::workflow::ResourceName,
        crate::domain::workflow::RuntimeResourceId,
    >,
    params: Option<Value>,
) {
    let company = d.fixture.target.company;
    let (workflow, draft, binding): (Uuid, i64, Uuid) = sqlx::query_as(
        "SELECT workflow.id, workflow.revision, binding.id FROM agents AS agent \
         JOIN workflow_definitions AS workflow ON workflow.company_id = agent.company_id \
           AND workflow.owner_agent_id = agent.id \
         JOIN principals AS principal ON principal.company_id = agent.company_id AND principal.agent_id = agent.id \
         JOIN workflow_bindings AS binding ON binding.company_id = agent.company_id \
           AND binding.principal_id = principal.id \
         WHERE agent.company_id = $1 AND agent.slug = $2",
    )
    .bind(company.as_uuid())
    .bind(slug)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    source["workflow_id"] = json!(workflow.to_string());
    let definitions = d
        .engine
        .services()
        .definitions(Vec::new(), d.mcp_selections.clone());
    let target = DefinitionTarget {
        workflow: WorkflowId::new(workflow),
        ..d.fixture.target
    };
    let mut save = d
        .fixture
        .save(Some(DraftRevision::new(draft as u64).unwrap()));
    save.target = target;
    save.content.source = source.to_string();
    definitions.save(save).await.unwrap();
    let mut publication = d.fixture.publish();
    publication.target = target;
    publication.expected = DraftRevision::new(draft as u64 + 1).unwrap();
    publication.key = IdempotencyKey::parse(format!("own-{}", Uuid::new_v4().simple())).unwrap();
    let version = publication.version;
    definitions.publish(publication).await.unwrap();
    let binding = WorkflowBindingId::new(binding);
    let state = d.p().binding(company, binding).await.unwrap().unwrap();
    let target = BindingTarget {
        company,
        actor: d.fixture.target.actor,
        binding,
    };
    let mut bound = state.configuration.resources().clone();
    bound.extend(resources);
    let configured = d
        .engine
        .services()
        .bindings()
        .configure(ConfigureBinding {
            escalation: None,
            target,
            expected: Some(state.revision),
            association: state.association,
            version,
            params: params.unwrap_or_else(|| state.configuration.params().clone()),
            resources: bound,
            run_as: None,
            message_trigger: state.configuration.message_trigger(),
        })
        .await
        .unwrap();
    let principal = agent_principal(d, slug).await;
    let current = d
        .p()
        .channel_reply_settings(
            company,
            AddressTarget::Principal(crate::entities::transport::PrincipalId::new(principal)),
            d.fixture.target.actor,
        )
        .await
        .unwrap();
    d.p()
        .configure_channel_reply(ConfigureChannelReply {
            company,
            target: AddressTarget::Principal(crate::entities::transport::PrincipalId::new(
                principal,
            )),
            actor: d.fixture.target.actor,
            expected: current.map(|settings| settings.revision),
            responder: Some(ConfigureResponder {
                binding,
                expected_binding_revision: configured.revision,
                contract,
            }),
            approval_policy: None,
        })
        .await
        .unwrap();
}

/// 09R-C003 items 2–4 (`room_reply_wait_`): a room turn's run asks its requester back and parks;
/// the owner's explicit product reply to the question resumes it (`matched`, never a second
/// turn, even though it also addresses the agent), and a competing second answer to the same
/// question is an ordinary message that queues its own turn behind the parked run's slot.
#[tokio::test]
async fn room_reply_wait_an_explicit_answer_resumes_the_turn_and_a_competing_answer_is_ordinary() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", true)).await;
    let (assistant, owner) = (
        agent_principal(&d, "assistant").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "asks", &[owner, assistant]).await;
    let handle = handle_of(&d, assistant).await;
    let (thread, _) = ask(&d, room, &[(assistant, handle.clone())], "please decide").await;
    Box::pin(d.run_until("the turn parked on its question", async || {
        d.count(
            "SELECT count(*) FROM workflow_channel_questions AS question JOIN workflow_waits AS wait \
               ON wait.company_id = question.company_id AND wait.id = question.wait_id \
             WHERE question.company_id = $1 AND wait.state = 'waiting'",
        )
        .await
            == 1
    }))
    .await;
    let (question, run): (Uuid, Uuid) = sqlx::query_as(
        "SELECT question.message_id, wait.run_id FROM workflow_channel_questions AS question \
         JOIN workflow_waits AS wait ON wait.company_id = question.company_id AND wait.id = question.wait_id \
         WHERE question.company_id = $1",
    )
    .bind(d.fixture.target.company.as_uuid())
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    // The question is a room conversation entry in the same thread, not an email.
    let (entry, origin): (String, String) = sqlx::query_as(
        "SELECT association.entry_kind, header.origin FROM thread_messages AS association \
         JOIN room_message_addressing AS header ON header.company_id = association.company_id \
           AND header.message_id = association.message_id \
         WHERE association.company_id = $1 AND association.message_id = $2 AND association.thread_id = $3",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(question)
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(entry, "conversation");
    // A workflow step's question is the system's; only the final reply is the member's (r6 G2).
    assert_eq!(origin, "system");
    // B1-R1-F2: while this thread's run is parked holding its slot, another thread of the same
    // room still progresses: its turn runs (and parks on its own question).
    let (other, _) = ask(
        &d,
        room,
        &[(assistant, handle.clone())],
        "a separate matter",
    )
    .await;
    Box::pin(d.run_until("the other thread's turn ran while the first is parked", async || {
        d.count(
            "SELECT count(*) FROM workflow_channel_questions AS question JOIN workflow_waits AS wait \
               ON wait.company_id = question.company_id AND wait.id = question.wait_id \
             WHERE question.company_id = $1 AND wait.state = 'waiting'",
        )
        .await
            == 2
    }))
    .await;
    let parallel: (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(other)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(parallel.0, "active");
    assert!(parallel.1.is_some_and(|other_run| other_run != run));
    // Two answers race; both reply to the question and address the agent.
    let first = answer_in_room(
        &d,
        room,
        thread,
        question,
        Some((assistant, handle.clone())),
        "Ship it",
    )
    .await;
    let second = answer_in_room(
        &d,
        room,
        thread,
        question,
        Some((assistant, handle.clone())),
        "No, wait",
    )
    .await;
    // The answered run finishes; the losing answer's own turn runs this workflow again, which asks
    // back and parks on a second question.
    Box::pin(d.run_until(
        "the run answered and the losing answer's turn parked",
        async || {
            d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'")
                .await
                == 1
                && d.count(
                    "SELECT count(*) FROM room_turns AS turn JOIN workflow_runs AS run \
                   ON run.company_id = turn.company_id AND run.id = turn.run_id \
                 WHERE turn.company_id = $1 AND turn.state = 'active' AND run.state = 'waiting'",
                )
                .await
                    == 2
        },
    ))
    .await;
    // Exactly one answer wins the wait; which one is the intent workers' race.
    let intents = person_intents(&d, thread).await;
    let outcome = |message: Uuid| {
        intents
            .iter()
            .find(|intent| intent.0 == message)
            .map(|intent| (intent.1.clone(), intent.2))
            .unwrap()
    };
    let (winner, loser) = if outcome(first).0.as_deref() == Some("matched") {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(
        outcome(winner),
        (Some("matched".into()), Some(run)),
        "one answer resumes the wait"
    );
    assert_ne!(outcome(loser).0.as_deref(), Some("matched"), "and only one");
    let turns: Vec<TurnRow> = sqlx::query_as(
        "SELECT turn.message_id, turn.sequence, turn.state, turn.reason, turn.run_id FROM room_turns AS turn \
         WHERE turn.company_id = $1 AND turn.thread_id = $2 ORDER BY turn.sequence",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    let turn_of = |message: Uuid| {
        let found: Vec<_> = turns.iter().filter(|turn| turn.0 == message).collect();
        assert_eq!(
            found.len(),
            1,
            "the addressed answer was queued once: {turns:?}"
        );
        found[0].clone()
    };
    // The winner never also admits a turn: refused at the head, or still queued behind the
    // loser's parked run (it needs no slot to answer, and gets none).
    let won = turn_of(winner);
    assert_eq!(
        won.4, None,
        "a wait answer never also admits a turn: {turns:?}"
    );
    let lost = turn_of(loser);
    match won.2.as_str() {
        "refused" => assert_eq!(won.3.as_deref(), Some("room.wait_answered"), "{turns:?}"),
        "queued" => assert!(won.1 > lost.1, "only behind the loser's slot: {turns:?}"),
        other => panic!("unexpected winner turn state {other}: {turns:?}"),
    }
    // The loser is an ordinary message: its own turn ran, separately from the parked run.
    assert_eq!(lost.2, "active", "{turns:?}");
    assert!(
        lost.4.is_some_and(|other| other != run),
        "the losing answer ran its own turn"
    );
    let state: String = sqlx::query_scalar("SELECT state FROM workflow_runs WHERE id = $1")
        .bind(run)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(state, "succeeded");
    // The resumed run published the matched answer as its final reply, as the member.
    let replies = published(&d, thread).await;
    assert!(
        replies
            .iter()
            .any(|reply| reply.author_principal_id == assistant
                && reply.clean_text_body.ends_with(if winner == first {
                    "Ship it"
                } else {
                    "No, wait"
                })),
        "{:?}",
        replies
            .iter()
            .map(|reply| &reply.clean_text_body)
            .collect::<Vec<_>>()
    );
}

/// 09R-C003 item 5(a) and 5(c) for a tool call: a room turn's model sends into the room with
/// `message.send`, naming the owner's real `@handle` in prose. The workflow writer stores an
/// `agent` header with no addressee, and nothing queues a turn for it.
#[tokio::test]
async fn room_origin_tool_call_send_is_agent_authored_and_addresses_nobody() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let owner_handle = handle_of(&d, owner).await;
    // The model is scripted once the room exists; a placeholder listener registers the agent.
    let placeholder = scripted_llm(Vec::new()).await;
    let sender = Box::pin(sending_agent(&d, "sender", &placeholder.base_url)).await;
    let sender_principal = agent_principal(&d, "sender").await;
    let room = open_room(&d, "sends", &[owner, sender_principal]).await;
    let llm = scripted_llm(vec![
        LlmTurn::tool_call(
            "message__send",
            json!({"content": {"subject": "Heads up", "body": format!("@{owner_handle} the build is green")},
                   "destinations": [{"kind": "channel", "id": room.to_string()}]}),
        ),
        LlmTurn::text(json!({"body": "Posted."}).to_string()),
    ])
    .await;
    register_scripted_agent_base_url(sender, &llm.base_url);
    let handle = handle_of(&d, sender_principal).await;
    let (thread, _) = ask(&d, room, &[(sender_principal, handle)], "post the status").await;
    Box::pin(d.run_until("the turn completed", async || {
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'")
            .await
            == 1
    }))
    .await;
    let sent: Vec<(Uuid, Uuid, String, String, String)> = sqlx::query_as(
        "SELECT message.id, association.thread_id, association.entry_kind, header.origin, header.mention_source \
         FROM messages AS message JOIN thread_messages AS association \
           ON association.company_id = message.company_id AND association.message_id = message.id \
         JOIN room_message_addressing AS header ON header.company_id = association.company_id \
           AND header.message_id = association.message_id \
         WHERE message.company_id = $1 AND message.author_principal_id = $2 AND association.channel_id = $3 \
           AND message.clean_text_body LIKE '%build is green'",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(sender_principal)
    .bind(room)
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(sent.len(), 1, "one agent-authored send into the room");
    let (message, sent_thread, entry, origin, source) = sent[0].clone();
    assert_ne!(sent_thread, thread, "a channel send opens its own thread");
    assert_eq!(
        (entry.as_str(), origin.as_str(), source.as_str()),
        ("conversation", "agent", "none")
    );
    let addressed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_message_addressees WHERE company_id = $1 AND message_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(message)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(addressed, 0, "the prose @handle addresses nobody");
    let queued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(sent_thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(queued, 0, "an agent's send starts no turn");
    assert_eq!(llm.finish().await.unwrap(), 2);
}

/// 09R-P05-D2 D2.5: an agent in a room that asks `message.send` to email a person is refused at
/// planning. A refused tool call ends the agent run as `agent.rejected`, as every `message.send`
/// refusal does, so the turn fails; nothing is stored or planned for delivery. The same agent's
/// send into the room (above) is the positive control: only the destination kind differs.
#[tokio::test]
async fn room_origin_tool_call_send_to_a_person_is_refused_because_email_follows_the_turn() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let owner_user = d.fixture.target.actor.user_id();
    let placeholder = scripted_llm(Vec::new()).await;
    let sender = Box::pin(sending_agent(&d, "mailer", &placeholder.base_url)).await;
    let sender_principal = agent_principal(&d, "mailer").await;
    let room = open_room(&d, "mails", &[owner, sender_principal]).await;
    let llm = scripted_llm(vec![LlmTurn::tool_call(
        "message__send",
        json!({"content": {"subject": "By email", "body": "the build is green"},
               "destinations": [{"kind": "user", "id": owner_user.to_string()}]}),
    )])
    .await;
    register_scripted_agent_base_url(sender, &llm.base_url);
    let handle = handle_of(&d, sender_principal).await;
    let (thread, _) = ask(
        &d,
        room,
        &[(sender_principal, handle)],
        "email me the status",
    )
    .await;
    Box::pin(d.run_until("the turn ended", async || {
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'failed'")
            .await
            == 1
    }))
    .await;
    let (reason, code): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT turn.reason, attempt.workflow_failure_code FROM room_turns AS turn \
         JOIN background_tasks AS task ON task.company_id = turn.company_id \
           AND task.thread_id = turn.thread_id \
         JOIN task_attempts AS attempt ON attempt.task_id = task.id AND attempt.status = 'failed' \
         WHERE turn.company_id = $1 AND turn.thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        (reason.as_deref(), code.as_deref()),
        (Some("room.run_failed"), Some("agent.rejected"))
    );
    assert_eq!(
        d.count("SELECT count(*) FROM message_deliveries WHERE company_id = $1")
            .await,
        0,
        "no email is planned from a room run"
    );
    assert_eq!(
        d.count(
            "SELECT count(*) FROM workflow_message_destinations AS destination \
             JOIN workflow_runs AS run ON run.id = destination.run_id WHERE run.company_id = $1"
        )
        .await,
        0,
        "the refused send plans no destination"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);
}

/// A product agent with the `message.send` tool answering through `base_url`.
async fn sending_agent(d: &Deployment, slug: &str, base_url: &str) -> Uuid {
    agent_with_tools(
        d,
        slug,
        base_url,
        "Post updates when asked.",
        vec![crate::entities::agent_capability::AgentBuiltinTool::MessageSend],
    )
    .await
}

/// 09R-C001 (`room_retirement_publication_after_retirement_is_refused`): the publication fence
/// rechecks tenure at publish time. The published first reply's turn is put back to `active` in a
/// rolled-back transaction with triggers off (so a roster delete does not also reap it, as it does
/// in production): with every member present the fence holds; a removed recipient is dropped and
/// recorded; a removed author, or another author, is refused.
async fn assert_retired_publication_is_refused(
    d: &Deployment,
    published: Uuid,
    author: Uuid,
    recipient: Uuid,
) {
    use super::super::super::super::room_reply::{RoomFence, fence_on};
    use crate::application::ports::thread::MessageAuthorWrite;
    use crate::entities::transport::PrincipalId;
    let company = d.fixture.target.company;
    let (run, proposal, room): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT final.run_id, final.proposal_id, turn.channel_id FROM channel_reply_decisions AS final \
         JOIN channel_reply_runs AS owner ON owner.company_id = final.company_id AND owner.run_id = final.run_id \
         JOIN room_turns AS turn ON turn.company_id = owner.company_id AND turn.id = owner.room_turn_id \
         WHERE final.company_id = $1 AND final.message_id = $2",
    )
    .bind(company.as_uuid())
    .bind(published)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let mut tx = d.p().pool().begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE room_turns SET state = 'active', reason = NULL WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company.as_uuid())
    .bind(run)
    .execute(&mut *tx)
    .await
    .unwrap();
    let fence = async |tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, by: Uuid| {
        fence_on(
            tx,
            company,
            RunId::new(run),
            proposal,
            &MessageAuthorWrite::Principal(PrincipalId::new(by)),
        )
        .await
        .unwrap()
    };
    let RoomFence::Holds(publication) = fence(&mut tx, author).await else {
        panic!("the fence holds while the author and its recipient are members");
    };
    assert!(publication.dropped.is_empty());
    assert!(
        matches!(fence(&mut tx, recipient).await, RoomFence::Refused),
        "only the member authors"
    );
    let remove =
        "DELETE FROM room_members WHERE company_id = $1 AND channel_id = $2 AND principal_id = $3";
    sqlx::query(remove)
        .bind(company.as_uuid())
        .bind(room)
        .bind(recipient)
        .execute(&mut *tx)
        .await
        .unwrap();
    let RoomFence::Holds(publication) = fence(&mut tx, author).await else {
        panic!("a removed recipient does not stop the reply");
    };
    assert_eq!(
        publication.dropped,
        vec![recipient],
        "it is dropped and recorded"
    );
    assert!(publication.addressing.addressees.is_empty());
    sqlx::query(remove)
        .bind(company.as_uuid())
        .bind(room)
        .bind(author)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        matches!(fence(&mut tx, author).await, RoomFence::Refused),
        "a retired member's reply is never published"
    );
    tx.rollback().await.unwrap();
}

/// B1-R1-F5 (D1.3): an agent whose own workflow cannot carry `mentions` joins a room without a
/// member binding: the roster add succeeds for everybody, and its turns are refused
/// `room.unavailable`.
#[tokio::test]
async fn room_binding_an_agent_that_cannot_answer_rooms_joins_without_a_binding() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    Box::pin(ask_back_workflow(&d, "assistant", false)).await;
    let (assistant, owner) = (
        agent_principal(&d, "assistant").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "plain", &[owner]).await;
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        d.fixture.target.company.as_uuid(),
        room,
        crate::application::ports::channel::RoomRosterChange::Add(
            crate::entities::transport::PrincipalId::new(assistant),
        ),
    )
    .await
    .expect("the roster add succeeds");
    let bindings: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_bindings WHERE company_id = $1 AND channel_id = $2 \
           AND member_principal_id IS NOT NULL",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(room)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        bindings, 0,
        "no member binding for a workflow without mentions"
    );
    let handle = handle_of(&d, assistant).await;
    let (thread, _) = ask(&d, room, &[(assistant, handle)], "hello").await;
    let refused: (String, Option<String>, Option<Uuid>) = sqlx::query_as(
        "SELECT state, reason, run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        refused,
        ("refused".into(), Some("room.unavailable".into()), None)
    );
}

/// B1-R1-F1 (03B order): the second agent's model input carries the first agent's committed reply
/// as thread history under its author, and nothing of the first agent's private exchange: no
/// earlier input/output pairs and none of its raw output (the unresolved name it proposed).
fn assert_second_agent_sees_the_first_reply(request: &Value, second_handle: &str) {
    let messages = request["messages"].as_array().expect("chat messages");
    assert_eq!(
        messages.len(),
        2,
        "only the system prompt and this turn's context, no carried exchange: {request}"
    );
    let context = messages[1]["content"].as_str().expect("context text");
    let json = context
        .split_once("<context>\n")
        .and_then(|(_, rest)| rest.split_once("\n</context>"))
        .map(|(json, _)| json)
        .expect("a context block");
    let context: Value = serde_json::from_str(json).unwrap();
    let items = context["untrusted_history"]["items"].as_array().unwrap();
    let first_reply = items
        .iter()
        .find(|item| item["role"] == "agent")
        .expect("the first agent's reply is in the history");
    assert_eq!(
        first_reply["author"], "Assistant",
        "under its author's label"
    );
    assert_eq!(
        first_reply["body"],
        format!("@{second_handle} Over to you"),
        "the committed reply, as published"
    );
    assert_eq!(first_reply["entry_kind"], "conversation");
    assert!(
        items.iter().any(|item| item["role"] == "human"),
        "the person's question is there too"
    );
    let raw = request.to_string();
    assert!(
        !raw.contains("Nobody Here") && !raw.contains("agent SECOND"),
        "none of the first agent's private output reaches the second: {raw}"
    );
}

/// B1-R1-F2 (recovery around publication): a publication worker that retries after its commit
/// (a lost acknowledgement) gets the stored receipt, and the room side effects of the commit -
/// the successor intent and its turn - are not written again.
async fn assert_publication_retry_enqueues_nothing(d: &Deployment, published: Uuid, next: Uuid) {
    use crate::application::workflow::channel_reply::{
        ReplyPublicationClaim, ReplyPublicationOutcome, ReplyPublicationStore,
        ReplyPublicationWorker,
    };
    let company = d.fixture.target.company;
    let (run, proposal, integrity, thread): (Uuid, Uuid, String, Uuid) = sqlx::query_as(
        "SELECT final.run_id, final.proposal_id, final.integrity, association.thread_id \
         FROM channel_reply_decisions AS final JOIN thread_messages AS association \
           ON association.company_id = final.company_id AND association.message_id = final.message_id \
         WHERE final.company_id = $1 AND final.message_id = $2",
    )
    .bind(company.as_uuid())
    .bind(published)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let effects = async || -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM workflow_message_intents WHERE company_id = $1 AND thread_id = $2 \
                       AND origin = 'internal'), \
                    (SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
                       AND member_principal_id = $3)",
        )
        .bind(company.as_uuid())
        .bind(thread)
        .bind(next)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
    };
    let before = effects().await;
    let mut digest = [0u8; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&integrity[index * 2..index * 2 + 2], 16).unwrap();
    }
    let claim = ReplyPublicationClaim {
        company,
        run: RunId::new(run),
        proposal: crate::domain::workflow::ReplyProposalId::new(proposal),
        integrity: crate::domain::workflow::ReplyIntegrity::from_sha256(digest),
        worker: ReplyPublicationWorker(Uuid::new_v4()),
        generation: Uuid::new_v4(),
        expires_at: chrono::Utc::now() + chrono::Duration::seconds(30),
        attempt: 2,
    };
    let retried = d
        .p()
        .commit_reply_publication(
            claim,
            &crate::application::workflow::message::MessagePlan {
                destinations: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(&retried, ReplyPublicationOutcome::Published(receipt) if receipt.message.as_uuid() == published),
        "the retry returns the stored receipt: {retried:?}"
    );
    assert_eq!(effects().await, before, "no second successor or turn");
    assert_eq!(before.1, 1, "one successor turn for the addressed agent");
}

/// B1-R1-F2 / 09R-C001 r2 / 09R-C002 r1 (`room_membership_competing_`): a member's removal races
/// its turn's publication on the production engine. The agent's model answer is held at a
/// barrier, released, and the removal follows at a milestone of the turn's run: at once, once
/// its proposal is staged, once its publication decision exists, and once a reply exists. In every
/// round either the reply was published before the removal committed, or nothing by the agent
/// appears in the room; the turn always ends terminal and its slot frees.
#[tokio::test]
async fn room_membership_competing_removal_and_publication_never_publish_for_a_removed_member() {
    use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
    use std::sync::atomic::{AtomicBool, Ordering};
    // The milestone each round's removal waits for (a SQL count over the turn's run that turns 1).
    const MILESTONES: [&str; 4] = [
        "SELECT 1",
        "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2 \
           AND message_id IS NOT NULL",
    ];
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let mut arrivals = Vec::new();
    let mut releases = Vec::new();
    let mut exchanges = Vec::new();
    for _ in MILESTONES {
        let (arrived, arrival) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        arrivals.push(arrival);
        releases.push(release);
        let mut response = ScriptedResponse::json_body(
            LlmTurn::text(json!({"body": "Racing"}).to_string()).into_body(0),
        );
        response.barrier = Some((arrived, released));
        exchanges.push(ScriptedExchange::new(|_| Ok(()), response));
    }
    let llm = scripted_scenario(exchanges).await;
    Box::pin(scripted_agent(&d, "racer", &llm.base_url)).await;
    let racer = agent_principal(&d, "racer").await;
    let handle = handle_of(&d, racer).await;
    let mut outcomes = Vec::new();
    for (round, ((milestone, arrival), release)) in MILESTONES
        .into_iter()
        .zip(arrivals)
        .zip(releases)
        .enumerate()
    {
        let room = open_room(&d, &format!("race{round}"), &[owner, racer]).await;
        let (thread, _) = ask(&d, room, &[(racer, handle.clone())], "go").await;
        let raced = AtomicBool::new(false);
        let race = async {
            tokio::time::timeout(Duration::from_secs(20), arrival)
                .await
                .expect("the model was asked")
                .expect("barrier");
            release.send(()).expect("release the model answer");
            let run: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2",
            )
            .bind(company)
            .bind(thread)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            let reached = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let count: i64 = sqlx::query_scalar(milestone)
                        .bind(company)
                        .bind(run)
                        .fetch_one(d.p().pool())
                        .await
                        .unwrap_or(1);
                    if count > 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await;
            assert!(reached.is_ok(), "round {round}: the milestone was reached");
            ChannelPersistence::change_room_roster(
                d.p(),
                d.fixture.target.actor,
                company,
                room,
                crate::application::ports::channel::RoomRosterChange::Remove(
                    crate::entities::transport::PrincipalId::new(racer),
                ),
            )
            .await
            .expect("the removal commits");
            raced.store(true, Ordering::SeqCst);
        };
        let settled = d.run_until("the round settled", async || {
            raced.load(Ordering::SeqCst)
                && d.count(&format!(
                    "SELECT count(*) FROM room_turns AS turn LEFT JOIN workflow_runs AS run \
                       ON run.company_id = turn.company_id AND run.id = turn.run_id \
                     WHERE turn.company_id = $1 AND turn.thread_id = '{thread}' \
                       AND turn.state IN ('completed', 'cancelled', 'refused', 'failed') \
                       AND (run.id IS NULL OR run.state IN ('succeeded', 'failed', 'cancelled'))"
                ))
                .await
                    == 1
        });
        Box::pin(async { tokio::join!(settled, race) }).await;
        let published: Vec<Uuid> = sqlx::query_scalar(
            "SELECT message.id FROM thread_messages AS association JOIN messages AS message \
               ON message.company_id = association.company_id AND message.id = association.message_id \
             WHERE association.company_id = $1 AND association.thread_id = $2 \
               AND message.author_principal_id = $3",
        )
        .bind(company)
        .bind(thread)
        .bind(racer)
        .fetch_all(d.p().pool())
        .await
        .unwrap();
        assert!(published.len() <= 1, "round {round}: at most one reply");
        let (state, reason): (String, Option<String>) = sqlx::query_as(
            "SELECT state, reason FROM room_turns WHERE company_id = $1 AND thread_id = $2",
        )
        .bind(company)
        .bind(thread)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
        // The commit-order check (B1-R2-F2): the removal cancels every open turn, so a reply
        // published after it would leave the turn `cancelled`. A reply therefore exists exactly when
        // the turn completed with it, before the removal committed. (`created_at` cannot show the
        // order: the reply is stamped when planned, before publication's transaction and fence.)
        assert_eq!(
            !published.is_empty(),
            (state.as_str(), reason.as_deref()) == ("completed", Some("room.replied")),
            "round {round}: a reply exists if and only if the turn completed with it ({state}, {reason:?})"
        );
        if published.is_empty() {
            assert_eq!(
                (state.as_str(), reason.as_deref()),
                ("cancelled", Some("room.member_removed")),
                "round {round}: without a reply the removal ended the turn"
            );
        }
        outcomes.push((round, published.len(), state, reason));
    }
    eprintln!("room membership race outcomes (round, published, turn state, reason): {outcomes:?}");
    assert_eq!(llm.finish().await.unwrap(), MILESTONES.len());
}

// ---- B2: room_discussion_limits_ (D1.11) and room_pause_competing_ (D1.12) ---------------------

/// One of the thread's turns, as the B2 tests read them.
#[derive(Debug, sqlx::FromRow)]
struct LimitRow {
    member: Uuid,
    state: String,
    reason: Option<String>,
    discussion: Option<Uuid>,
    message: Uuid,
}

/// The thread's turns in sequence order.
async fn thread_turns(d: &Deployment, thread: Uuid) -> Vec<LimitRow> {
    sqlx::query_as(
        "SELECT member_principal_id AS member, state, reason, discussion_id AS discussion, \
           message_id AS message FROM room_turns \
         WHERE company_id = $1 AND thread_id = $2 ORDER BY sequence NULLS LAST, created_at, id",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_all(d.p().pool())
    .await
    .unwrap()
}

/// Branching and cycles across the shared allowance (03C.1–2), on the production engine. The
/// assistant (A) answers addressing B and C; B and C answer addressing A. Turns run in sequence
/// order, so the discussion takes 16 turns — A 7, B 5, C 4 — and one reply's two successors split at
/// the boundary. No agent is capped on its own: within one discussion an agent turn always follows
/// another agent's reply and a message addresses an agent once, so no agent can take more than 8 of
/// 16, and A's 7 are all admitted. Every one of the 16 answers is published; the 8 successors past
/// the bound are recorded `room.turn_limit`. A fresh human request on the same thread is a new
/// discussion and runs.
#[tokio::test]
async fn room_discussion_limits_a_branching_cycle_stops_at_the_shared_allowance_and_a_new_request_starts_afresh()
 {
    use crate::application::workflow::room_turns::MAX_DISCUSSION_TURNS;
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let placeholder = scripted_llm(Vec::new()).await;
    let bee_agent = Box::pin(scripted_agent(&d, "bee", &placeholder.base_url)).await;
    let sea_agent = Box::pin(scripted_agent(&d, "sea", &placeholder.base_url)).await;
    let (assistant, bee, sea, owner) = (
        agent_principal(&d, "assistant").await,
        agent_principal(&d, "bee").await,
        agent_principal(&d, "sea").await,
        owner_principal(&d).await,
    );
    let assistant_agent: Uuid =
        sqlx::query_scalar("SELECT agent_id FROM principals WHERE company_id = $1 AND id = $2")
            .bind(d.fixture.target.company.as_uuid())
            .bind(assistant)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    let assistant_handle = handle_of(&d, assistant).await;
    let to_both = json!({"body": "Your turns", "mentions": ["agent BEE", "agent SEA"]}).to_string();
    let back = json!({"body": "Back to you", "mentions": [assistant_handle.clone()]}).to_string();
    // (agent, principal, answers it gives, its answer).
    let cast = [
        (assistant_agent, assistant, 7_usize, to_both),
        (bee_agent, bee, 5, back.clone()),
        (sea_agent, sea, 4, back),
    ];
    let room = open_room(&d, "cycle", &[owner, assistant, bee, sea]).await;
    let (thread, _) = ask(&d, room, &[(assistant, assistant_handle.clone())], "go").await;
    let open = format!(
        "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
           AND state IN ('queued', 'active', 'cancelling')"
    );
    let completed = format!(
        "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
           AND state = 'completed'"
    );
    let failed = format!(
        "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' AND state = 'failed'"
    );
    // Sixteen sequential turns outlast one `run_until` window and a scripted listener's 60 s
    // lifetime (about seven seconds a turn at the workers' poll), so the engine runs in windows
    // that each must show progress, each with fresh listeners scripted with the answers each agent
    // still owes.
    let mut listeners = Vec::new();
    loop {
        let start = d.count(&completed).await;
        if start == 16 && d.count(&open).await == 0 {
            break;
        }
        // A window's shutdown can drop the room pass mid-admission, leaving a claimed turn whose
        // 60 s lease outlasts the next window (09R-C005 item 3). Its lease passes here, in test
        // time; the next window reclaims it, as a worker would once the lease expired.
        sqlx::query(
            "UPDATE room_turns SET lease_expires_at = clock_timestamp() \
             WHERE company_id = $1 AND thread_id = $2 AND state = 'queued' AND worker_id IS NOT NULL",
        )
        .bind(d.fixture.target.company.as_uuid())
        .bind(thread)
        .execute(d.p().pool())
        .await
        .unwrap();
        for (agent, principal, answers, body) in &cast {
            let done = thread_turns(&d, thread)
                .await
                .iter()
                .filter(|row| row.member == *principal && row.state == "completed")
                .count();
            let llm = scripted_llm(
                (done..*answers)
                    .map(|_| LlmTurn::text(body.clone()))
                    .collect(),
            )
            .await;
            register_scripted_agent_base_url(*agent, &llm.base_url);
            listeners.push(llm);
        }
        Box::pin(d.run_until("the discussion progressed", async || {
            let now = d.count(&completed).await;
            now >= start + 3
                || (now == 16 && d.count(&open).await == 0)
                || d.count(&failed).await > 0
        }))
        .await;
        assert_eq!(
            d.count(&failed).await,
            0,
            "no turn failed: {:?}",
            thread_turns(&d, thread).await
        );
    }
    let rows = thread_turns(&d, thread).await;
    let completed: Vec<&LimitRow> = rows.iter().filter(|row| row.state == "completed").collect();
    let limited: Vec<&LimitRow> = rows
        .iter()
        .filter(|row| {
            (row.state.as_str(), row.reason.as_deref()) == ("refused", Some("room.turn_limit"))
        })
        .collect();
    assert_eq!(
        completed.len(),
        usize::try_from(MAX_DISCUSSION_TURNS).unwrap()
    );
    assert!(
        completed
            .iter()
            .all(|row| row.reason.as_deref() == Some("room.replied"))
    );
    assert_eq!(limited.len(), 8, "{rows:?}");
    assert_eq!(
        rows.len(),
        24,
        "only completed and limit-refused turns: {rows:?}"
    );
    let per = |agent: Uuid| completed.iter().filter(|row| row.member == agent).count();
    assert_eq!((per(assistant), per(bee), per(sea)), (7, 5, 4));
    // One reply's two successors split at the boundary: one ran, one was refused.
    assert!(
        completed
            .iter()
            .any(|ran| limited.iter().any(|refused| refused.message == ran.message)),
        "a branch split at the bound: {rows:?}"
    );
    assert_eq!(
        published(&d, thread).await.len(),
        16,
        "every admitted answer is published, the boundary one included"
    );
    let first = completed[0].discussion.expect("a discussion");
    assert!(completed.iter().all(|row| row.discussion == Some(first)));
    let (state, reserved): (String, i16) = sqlx::query_as(
        "SELECT state, turns_reserved FROM room_discussions WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(first)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!((state.as_str(), reserved), ("closed", MAX_DISCUSSION_TURNS));
    // A fresh human request on the same thread opens a new discussion with its own allowance.
    let fresh_llm = scripted_llm(vec![LlmTurn::text(
        json!({"body": "Fresh start"}).to_string(),
    )])
    .await;
    register_scripted_agent_base_url(assistant_agent, &fresh_llm.base_url);
    ask_in(
        &d,
        room,
        Some(thread),
        &[(assistant, assistant_handle)],
        "again",
    )
    .await;
    Box::pin(d.run_until("the fresh request ran", async || {
        d.count(&format!(
            "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
               AND state = 'completed'"
        ))
        .await
            == 17
    }))
    .await;
    let fresh = thread_turns(&d, thread).await;
    let fresh = fresh
        .iter()
        .find(|row| row.state == "completed" && row.discussion != Some(first))
        .expect("the fresh request's turn");
    let (state, reserved): (String, i16) = sqlx::query_as(
        "SELECT state, turns_reserved FROM room_discussions WHERE company_id = $1 AND id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(fresh.discussion.unwrap())
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!((state.as_str(), reserved), ("closed", 1));
    assert_eq!(fresh_llm.finish().await.unwrap(), 1);
    drop((listeners, placeholder));
}

/// The allowance and the deadline at publication (03C.2). A real reply addresses a second agent,
/// which answers; then publication's own enqueue — `room_enqueue_turns` with the reply's successor
/// intent and inherited discussion, the call `continue_on` makes — is replayed in a rolled-back
/// transaction with that successor's row removed: past the deadline the successor is recorded
/// `room.deadline`, with no allowance left `room.turn_limit`, and with one turn left it queues.
/// Stand-in: the replay calls the function directly rather than racing a real publication against
/// the clock (the production cycle across the bound is the branching-cycle test).
#[tokio::test]
async fn room_discussion_limits_successors_past_the_deadline_or_the_allowance_are_recorded_not_queued()
 {
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Over to you", "mentions": ["agent SECOND"]}).to_string(),
    )]))
    .await;
    let second_llm = scripted_llm(vec![LlmTurn::text(json!({"body": "Done"}).to_string())]).await;
    Box::pin(scripted_agent(&d, "second", &second_llm.base_url)).await;
    let (assistant, second, owner) = (
        agent_principal(&d, "assistant").await,
        agent_principal(&d, "second").await,
        owner_principal(&d).await,
    );
    let company = d.fixture.target.company.as_uuid();
    let room = open_room(&d, "boundary", &[owner, assistant, second]).await;
    let (thread, _) = ask(
        &d,
        room,
        &[(assistant, handle_of(&d, assistant).await)],
        "go",
    )
    .await;
    Box::pin(d.run_until("both agents answered", async || {
        d.count(&format!(
            "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = '{thread}' \
               AND state = 'completed'"
        ))
        .await
            == 2
    }))
    .await;
    let (successor, intent, discussion): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT id, intent_id, discussion_id FROM room_turns \
         WHERE company_id = $1 AND thread_id = $2 AND member_principal_id = $3",
    )
    .bind(company)
    .bind(thread)
    .bind(second)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    // (deadline offset, turns already reserved, how the discussion stopped) → the replayed
    // successor's (state, reason). A discussion that is no longer open refuses with its own stop
    // reason, or `room.discussion_closed` when it closed without one (09R-P04-D1 D1.6, G5).
    for (past_deadline, reserved, stopped, expected) in [
        (true, 2_i16, None, ("refused", Some("room.deadline"))),
        (false, 16, None, ("refused", Some("room.turn_limit"))),
        (
            false,
            2,
            Some(("exhausted", Some("room.token_limit"))),
            ("refused", Some("room.token_limit")),
        ),
        (
            false,
            2,
            Some(("closed", None)),
            ("refused", Some("room.discussion_closed")),
        ),
        (false, 15, None, ("queued", None)),
    ] {
        let (stopped_state, stop_reason) = stopped.unzip();
        let mut tx = d.p().pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM room_turns WHERE company_id = $1 AND id = $2")
            .bind(company)
            .bind(successor)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE room_discussions SET state = COALESCE($5, 'open'), stop_reason = $6, \
               closed_at = CASE WHEN $5 IS NULL THEN NULL ELSE clock_timestamp() END, turns_reserved = $3, \
               deadline = clock_timestamp() + CASE WHEN $4 THEN interval '-1 second' ELSE interval '1 minute' END \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(company)
        .bind(discussion)
        .bind(reserved)
        .bind(past_deadline)
        .bind(stopped_state)
        .bind(stop_reason.flatten())
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SELECT room_enqueue_turns($1, $2, $3)")
            .bind(company)
            .bind(intent)
            .bind(discussion)
            .execute(&mut *tx)
            .await
            .unwrap();
        let (state, reason, sequence): (String, Option<String>, Option<i64>) = sqlx::query_as(
            "SELECT state, reason, sequence FROM room_turns \
             WHERE company_id = $1 AND intent_id = $2 AND member_principal_id = $3",
        )
        .bind(company)
        .bind(intent)
        .bind(second)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let after: i16 =
            sqlx::query_scalar("SELECT turns_reserved FROM room_discussions WHERE id = $1")
                .bind(discussion)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(
            (state.as_str(), reason.as_deref()),
            expected,
            "past deadline {past_deadline}, reserved {reserved}"
        );
        assert_eq!(sequence.is_some(), expected.0 == "queued");
        assert_eq!(
            after,
            reserved + i16::from(expected.0 == "queued"),
            "only a queued turn reserves"
        );
        tx.rollback().await.unwrap();
    }
    assert_eq!(second_llm.finish().await.unwrap(), 1);
}

/// Pause races publication (03C.3) on the production engine: the agent's model answer is held at a
/// barrier, released, and the pause commits at a milestone of the turn's run — at once, once its
/// proposal is staged, once its decision exists, once a reply exists. In every round a reply exists
/// exactly when the turn completed with it before the pause; otherwise the turn ends
/// `room.paused` and nothing by the agent appears after the fence.
#[tokio::test]
async fn room_pause_competing_pause_and_publication_never_publish_past_the_fence() {
    use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
    const MILESTONES: [&str; 4] = [
        "SELECT 1",
        "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2 \
           AND message_id IS NOT NULL",
    ];
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let mut arrivals = Vec::new();
    let mut releases = Vec::new();
    let mut exchanges = Vec::new();
    for _ in MILESTONES {
        let (arrived, arrival) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        arrivals.push(arrival);
        releases.push(release);
        let mut response = ScriptedResponse::json_body(
            LlmTurn::text(json!({"body": "Answering"}).to_string()).into_body(0),
        );
        response.barrier = Some((arrived, released));
        exchanges.push(ScriptedExchange::new(|_| Ok(()), response));
    }
    let llm = scripted_scenario(exchanges).await;
    Box::pin(scripted_agent(&d, "pauser", &llm.base_url)).await;
    let agent = agent_principal(&d, "pauser").await;
    let handle = handle_of(&d, agent).await;
    let mut outcomes = Vec::new();
    for (round, ((milestone, arrival), release)) in MILESTONES
        .into_iter()
        .zip(arrivals)
        .zip(releases)
        .enumerate()
    {
        let room = open_room(&d, &format!("pause{round}"), &[owner, agent]).await;
        let (thread, _) = ask(&d, room, &[(agent, handle.clone())], "go").await;
        let paused = std::sync::atomic::AtomicBool::new(false);
        let race = async {
            tokio::time::timeout(Duration::from_secs(20), arrival)
                .await
                .expect("the model was asked")
                .expect("barrier");
            release.send(()).expect("release the model answer");
            let run: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2",
            )
            .bind(company)
            .bind(thread)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            let reached = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let count: i64 = sqlx::query_scalar(milestone)
                        .bind(company)
                        .bind(run)
                        .fetch_one(d.p().pool())
                        .await
                        .unwrap_or(1);
                    if count > 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await;
            assert!(reached.is_ok(), "round {round}: the milestone was reached");
            ChannelPersistence::set_room_thread_paused(
                d.p(),
                d.fixture.target.actor,
                company,
                room,
                thread,
                true,
            )
            .await
            .expect("the pause commits");
            paused.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let settled = d.run_until("the round settled", async || {
            paused.load(std::sync::atomic::Ordering::SeqCst)
                && d.count(&format!(
                    "SELECT count(*) FROM room_turns AS turn LEFT JOIN workflow_runs AS run \
                       ON run.company_id = turn.company_id AND run.id = turn.run_id \
                     WHERE turn.company_id = $1 AND turn.thread_id = '{thread}' \
                       AND turn.state IN ('completed', 'cancelled', 'refused', 'failed') \
                       AND (run.id IS NULL OR run.state IN ('succeeded', 'failed', 'cancelled'))"
                ))
                .await
                    == 1
        });
        Box::pin(async { tokio::join!(settled, race) }).await;
        let replies = published(&d, thread).await.len();
        let rows = thread_turns(&d, thread).await;
        let (state, reason) = (rows[0].state.clone(), rows[0].reason.clone());
        assert!(replies <= 1, "round {round}: at most one reply");
        // The pause cancels an open turn, so a reply published past the fence would leave the turn
        // cancelled beside a reply.
        assert_eq!(
            replies == 1,
            (state.as_str(), reason.as_deref()) == ("completed", Some("room.replied")),
            "round {round}: a reply exists iff the turn completed with it ({state}, {reason:?})"
        );
        if replies == 0 {
            assert_eq!(
                (state.as_str(), reason.as_deref()),
                ("cancelled", Some("room.paused")),
                "round {round}"
            );
        }
        outcomes.push((round, replies, state, reason));
    }
    eprintln!("room pause race outcomes (round, published, turn state, reason): {outcomes:?}");
    assert_eq!(llm.finish().await.unwrap(), MILESTONES.len());
}

/// Pause races a live effect (03C.3): the agent's model is about to return a `message.send` tool
/// call when the pause commits; the run is cancelled in that commit, so the send never lands.
#[tokio::test]
async fn room_pause_competing_pause_before_a_tool_call_send_stops_the_effect() {
    use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let placeholder = scripted_llm(Vec::new()).await;
    let sender = Box::pin(sending_agent(&d, "sender", &placeholder.base_url)).await;
    let sender_principal = agent_principal(&d, "sender").await;
    let room = open_room(&d, "pause-send", &[owner, sender_principal]).await;
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let mut call = ScriptedResponse::json_body(
        LlmTurn::tool_call(
            "message__send",
            json!({"content": {"subject": "Heads up", "body": "after the pause"},
                   "destinations": [{"kind": "channel", "id": room.to_string()}]}),
        )
        .into_body(0),
    );
    call.barrier = Some((arrived, released));
    let llm = scripted_scenario(vec![
        ScriptedExchange::new(|_| Ok(()), call),
        ScriptedExchange::new(
            |_| Ok(()),
            ScriptedResponse::json_body(
                LlmTurn::text(json!({"body": "Posted."}).to_string()).into_body(1),
            ),
        ),
    ])
    .await;
    register_scripted_agent_base_url(sender, &llm.base_url);
    let handle = handle_of(&d, sender_principal).await;
    let (thread, _) = ask(&d, room, &[(sender_principal, handle)], "post the status").await;
    let paused = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        ChannelPersistence::set_room_thread_paused(
            d.p(),
            d.fixture.target.actor,
            company,
            room,
            thread,
            true,
        )
        .await
        .expect("the pause commits");
        paused.store(true, std::sync::atomic::Ordering::SeqCst);
        release.send(()).expect("release the tool call");
    };
    let settled = d.run_until("the paused turn settled", async || {
        paused.load(std::sync::atomic::Ordering::SeqCst)
            && d.count(&format!(
                "SELECT count(*) FROM room_turns AS turn JOIN workflow_runs AS run \
                   ON run.company_id = turn.company_id AND run.id = turn.run_id \
                 WHERE turn.company_id = $1 AND turn.thread_id = '{thread}' \
                   AND turn.state = 'cancelled' AND run.state = 'cancelled'"
            ))
            .await
                == 1
    });
    Box::pin(async { tokio::join!(settled, race) }).await;
    // Give a stale runtime a moment to act on the released tool call, then look.
    Box::pin(d.run_until("the runtime idled", async || {
        tokio::time::sleep(Duration::from_millis(500)).await;
        true
    }))
    .await;
    let sent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE company_id = $1 AND author_principal_id = $2",
    )
    .bind(company)
    .bind(sender_principal)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(sent, 0, "no send lands after the pause cancelled the run");
    let rows = thread_turns(&d, thread).await;
    assert_eq!(
        (rows[0].state.as_str(), rows[0].reason.as_deref()),
        ("cancelled", Some("room.paused"))
    );
}

/// r2 F5 / F6 (the room pass against a completion), and the deadline at publication on the
/// production path (03C.2): the agent's answer, addressing a second agent, is held at a barrier and
/// released, and its discussion's deadline is moved into the past at a milestone of the run — at
/// once, once its proposal is staged, once its decision exists, once its reply exists. Nothing else
/// is held: the worker's sweep and the publication race. In every round the outcome is one of:
/// - the sweep won: no reply, the turn `cancelled room.deadline`, the discussion `expired`, no
///   successor;
/// - publication won after the deadline: the reply, the turn `completed room.replied`, the
///   successor `refused room.deadline`, the discussion `closed`;
/// - publication won before the deadline: the reply and turn as above, the successor queued and
///   then swept `cancelled room.deadline`, the discussion `expired`.
///
/// The successor never runs, and the slot is never held by a run past its sweep.
#[tokio::test]
async fn room_discussion_limits_competing_deadline_and_publication_settle_one_way() {
    use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};
    const MILESTONES: [&str; 4] = [
        "SELECT 1",
        "SELECT count(*) FROM channel_reply_proposals WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2",
        "SELECT count(*) FROM channel_reply_decisions WHERE company_id = $1 AND run_id = $2 \
           AND message_id IS NOT NULL",
    ];
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let owner = owner_principal(&d).await;
    let company = d.fixture.target.company.as_uuid();
    let mut arrivals = Vec::new();
    let mut releases = Vec::new();
    let mut exchanges = Vec::new();
    for _ in MILESTONES {
        let (arrived, arrival) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        arrivals.push(arrival);
        releases.push(release);
        let mut response = ScriptedResponse::json_body(
            LlmTurn::text(json!({"body": "Late", "mentions": ["agent SECOND"]}).to_string())
                .into_body(0),
        );
        response.barrier = Some((arrived, released));
        exchanges.push(ScriptedExchange::new(|_| Ok(()), response));
    }
    let llm = scripted_scenario(exchanges).await;
    let idle = scripted_llm(Vec::new()).await;
    Box::pin(scripted_agent(&d, "late", &llm.base_url)).await;
    Box::pin(scripted_agent(&d, "second", &idle.base_url)).await;
    let (late, second) = (
        agent_principal(&d, "late").await,
        agent_principal(&d, "second").await,
    );
    let handle = handle_of(&d, late).await;
    let mut outcomes = Vec::new();
    for (round, ((milestone, arrival), release)) in MILESTONES
        .into_iter()
        .zip(arrivals)
        .zip(releases)
        .enumerate()
    {
        let room = open_room(&d, &format!("deadline{round}"), &[owner, late, second]).await;
        let (thread, _) = ask(&d, room, &[(late, handle.clone())], "go").await;
        let moved = std::sync::atomic::AtomicBool::new(false);
        let race = async {
            tokio::time::timeout(Duration::from_secs(20), arrival)
                .await
                .expect("the model was asked")
                .expect("barrier");
            release.send(()).expect("release the model answer");
            let run: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
                   AND member_principal_id = $3",
            )
            .bind(company)
            .bind(thread)
            .bind(late)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
            let reached = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let count: i64 = sqlx::query_scalar(milestone)
                        .bind(company)
                        .bind(run)
                        .fetch_one(d.p().pool())
                        .await
                        .unwrap_or(1);
                    if count > 0 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await;
            assert!(reached.is_ok(), "round {round}: the milestone was reached");
            sqlx::query(
                "UPDATE room_discussions SET deadline = clock_timestamp() - interval '1 second' \
                 WHERE company_id = $1 AND thread_id = $2",
            )
            .bind(company)
            .bind(thread)
            .execute(d.p().pool())
            .await
            .unwrap();
            moved.store(true, std::sync::atomic::Ordering::SeqCst);
        };
        let settled = d.run_until("the round settled", async || {
            moved.load(std::sync::atomic::Ordering::SeqCst)
                && d.count(&format!(
                    "SELECT count(*) FROM room_turns AS turn LEFT JOIN workflow_runs AS run \
                       ON run.company_id = turn.company_id AND run.id = turn.run_id \
                     WHERE turn.company_id = $1 AND turn.thread_id = '{thread}' \
                       AND (turn.state IN ('queued', 'active', 'cancelling') \
                         OR run.state IN ('queued', 'running', 'waiting'))"
                ))
                .await
                    == 0
                && d.count(&format!(
                    "SELECT count(*) FROM room_discussions WHERE company_id = $1 \
                       AND thread_id = '{thread}' AND state = 'open'"
                ))
                .await
                    == 0
        });
        Box::pin(async { tokio::join!(settled, race) }).await;
        let replies = published(&d, thread).await.len();
        let rows = thread_turns(&d, thread).await;
        let discussion: String = sqlx::query_scalar(
            "SELECT state FROM room_discussions WHERE company_id = $1 AND thread_id = $2",
        )
        .bind(company)
        .bind(thread)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
        let first = (
            rows[0].member,
            rows[0].state.as_str(),
            rows[0].reason.as_deref(),
        );
        let successor = rows
            .get(1)
            .map(|row| (row.member, row.state.as_str(), row.reason.as_deref()));
        match (replies, discussion.as_str()) {
            (0, "expired") => {
                assert_eq!(
                    first,
                    (late, "cancelled", Some("room.deadline")),
                    "round {round}"
                );
                assert_eq!(successor, None, "round {round}");
            }
            (1, "closed") => {
                assert_eq!(
                    first,
                    (late, "completed", Some("room.replied")),
                    "round {round}"
                );
                assert_eq!(
                    successor,
                    Some((second, "refused", Some("room.deadline"))),
                    "round {round}"
                );
            }
            (1, "expired") => {
                assert_eq!(
                    first,
                    (late, "completed", Some("room.replied")),
                    "round {round}"
                );
                assert_eq!(
                    successor,
                    Some((second, "cancelled", Some("room.deadline"))),
                    "round {round}"
                );
            }
            other => panic!("round {round}: unexpected outcome {other:?}: {rows:?}"),
        }
        outcomes.push((
            round,
            replies,
            discussion,
            successor.map(|row| row.1.to_string()),
        ));
    }
    eprintln!(
        "room deadline race outcomes (round, published, discussion, successor): {outcomes:?}"
    );
    assert_eq!(llm.finish().await.unwrap(), MILESTONES.len());
    assert_eq!(idle.finish().await.unwrap(), 0, "no successor ever ran");
}

#[tokio::test]
async fn room_turn_system_prompt_identifies_the_room_not_a_desk() {
    let mut d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "This is a room."}).to_string(),
    )]))
    .await;
    let (assistant, owner) = (
        agent_principal(&d, "assistant").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "construction", &[owner, assistant]).await;
    let assistant_handle = handle_of(&d, assistant).await;
    let (thread, _) = ask(
        &d,
        room,
        &[(assistant, assistant_handle)],
        "is this a room or desk?",
    )
    .await;
    Box::pin(d.run_until("assistant answered in the room", async || {
        published(&d, thread).await.len() == 1
            && d.count(
                "SELECT count(*) FROM room_turns WHERE company_id = $1 AND state = 'completed'",
            )
            .await
                == 1
    }))
    .await;
    let observed = d.llm.observed();
    let system_prompt: String = observed[0]["messages"]
        .as_array()
        .expect("messages array in LLM request")
        .iter()
        .filter(|message| message["role"] == "system")
        .flat_map(|message| message["content"].as_array().cloned().unwrap_or_default())
        .map(|part| part["text"].as_str().unwrap_or_default().to_owned())
        .collect();
    let expected = format!(
        "This conversation is in the room Room construction ({}) that the department owns, not on a desk.",
        d.address("construction")
    );
    assert!(system_prompt.contains(&expected), "{system_prompt}");
    assert!(
        !system_prompt.contains("This conversation is on a desk"),
        "{system_prompt}"
    );
    let frozen_channel: Value = sqlx::query_scalar(
        "SELECT exchange.frozen_preparation->'department'->'channel' \
         FROM room_turns AS turn \
         JOIN agent_history_exchanges AS exchange \
           ON exchange.company_id = turn.company_id AND exchange.run_id = turn.run_id \
         WHERE turn.company_id = $1 AND turn.thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(frozen_channel["kind"], "room");
    assert_eq!(frozen_channel["name"], "Room construction");
    assert_eq!(frozen_channel["address"], d.address("construction"));
    assert_eq!(d.llm.finish().await.unwrap(), 1);
}

#[path = "room_budget_e2e_tests.rs"]
mod budget;

#[path = "room_audience_e2e_tests.rs"]
mod audience;

#[path = "room_http_e2e_tests.rs"]
mod http;

#[path = "room_integration_e2e_tests.rs"]
mod integration;

#[path = "room_journey_e2e_tests.rs"]
mod journey;
