//! p08 end to end against PostgreSQL and the production composition: an accepted email becomes
//! an intent, the engine admits a run for it, a scripted agent answers, and the answer is a
//! `message.reply` that names its source and its run; a member's emailed answer to a workflow's
//! question resumes the wait that asked it.
use super::*;
use crate::adapters::protocols::email::EmailRenderer;
use crate::adapters::protocols::email::parser::RawInboundPayload;
use crate::application::ports::channel::ChannelPersistence;
use crate::application::ports::channel::ChannelWrite;
use crate::application::transport::TransportRenderers;
use crate::application::use_cases::agent::{AgentPersistence, AgentWrite, CompanyAgents};
use crate::application::use_cases::company::{CompanyModelConnectionWrite, CompanyPersistence};
use crate::application::use_cases::thread::{InboundIngestPorts, ThreadStores, ThreadUseCases};
use crate::application::workflow::channel_reply::*;
use crate::application::workflow::triggers::MessageTriggerInput;
use crate::domain::workflow::MessageTrigger;
use crate::infra::config::AppConfig;
use crate::infra::workflow::WorkflowEngine;
use crate::services::test_support::{
    LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, ScriptedLlm, register_scripted_agent_base_url,
    scripted_llm,
};
use crate::transport::DeliveryComposer;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[path = "message_ingress_binding_support.rs"]
mod binding_support;
use binding_support::SourceBinding;

#[path = "schedule_runtime_tests.rs"]
mod schedule_runtime_tests;

#[path = "provisioning_runtime_tests.rs"]
mod provisioning_runtime_tests;

#[path = "role_runtime_tests.rs"]
mod role_runtime_tests;

#[path = "reviewed_delivery_tests.rs"]
mod reviewed_delivery_tests;

#[path = "message_ingress_composition.rs"]
mod composition;

#[path = "knowledge_e2e_tests.rs"]
mod knowledge_e2e;

#[path = "autonomous_agent_entrypoint_tests.rs"]
mod autonomous_entrypoints;

#[path = "channel_reply_e2e_tests.rs"]
mod channel_reply_e2e;

#[path = "unit_archive_ingress_tests.rs"]
mod unit_archive_ingress;

#[path = "room_turn_e2e_tests.rs"]
mod room_turn_e2e;

const CUSTOMER: &str = "customer@partner.test";

/// The production engine and ingest over one company: a `support` channel the customer may
/// write to, and an agent answering through a scripted model.
struct Deployment {
    fixture: Fixture,
    channel: Uuid,
    threads: ThreadUseCases,
    engine: WorkflowEngine,
    knowledge: Arc<crate::application::knowledge::KnowledgeLibrary>,
    llm: ScriptedLlm,
    mcp_selections: Vec<crate::adapters::persistence::workflow::mcp::McpPublicationSelection>,
    resources:
        BTreeMap<crate::domain::workflow::ResourceName, crate::domain::workflow::RuntimeResourceId>,
}

/// The fake memory service's admin token (`Deployment::with_memory`).
const MEMORY_ADMIN: &str =
    "msk_adm_0190f1a2b3c44d5e8f9a0b1c2d3e4f50_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

impl Deployment {
    async fn new(turns: Vec<LlmTurn>) -> Self {
        Box::pin(Self::build(turns, None)).await
    }

    /// The same deployment with the memory service configured against `memory` (phase 05): its
    /// recall arms capture and its delivery worker sends to the fake.
    async fn with_memory(
        turns: Vec<LlmTurn>,
        memory: &crate::adapters::memory_service::contract_fake::ContractFake,
    ) -> Self {
        Box::pin(Self::build(turns, Some(memory))).await
    }

    async fn build(
        turns: Vec<LlmTurn>,
        memory: Option<&crate::adapters::memory_service::contract_fake::ContractFake>,
    ) -> Self {
        // The engine's warnings land in this test's captured output, shown when it fails.
        let _ = tracing_subscriber::fmt()
            .with_test_writer()
            .with_env_filter("open_bots=warn")
            .try_init();
        let mut fixture = Fixture::new().await;
        // Credentials are sealed envelopes, as in production: memory namespace credentials the
        // delivery worker opens, and Jev connections admission opens.
        fixture.persistence = PostgresPersistence::with_credential_cipher(
            fixture.persistence.pool().clone(),
            crate::adapters::persistence::credentials::CredentialCipher::for_test(),
        );
        let p = fixture.persistence.clone();
        let company = fixture.target.company.as_uuid();
        CompanyPersistence::replace_model_connections_for_user(
            &p,
            fixture.target.actor.user_id(),
            company,
            vec![CompanyModelConnectionWrite {
                provider: SCRIPTED_PROVIDER.into(),
                api_key: Some("scripted-key".into()),
                models: vec![SCRIPTED_MODEL.into()],
                is_default: true,
            }],
        )
        .await
        .unwrap();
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
            p.clone(),
            templates,
        )
        .create(
            fixture.target.actor,
            fixture.target.company,
            AgentWrite {
                name: "Assistant".into(),
                slug: "assistant".into(),
                provider: Some(SCRIPTED_PROVIDER.into()),
                model: Some(SCRIPTED_MODEL.into()),
                system_prompt: Some("Answer the customer briefly.".into()),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        let agent = created.agent;
        let channel = crate::adapters::persistence::test_support::create_channel(
            &p,
            company,
            ChannelWrite {
                name: "Support".into(),
                slug: "support".into(),
                participant_emails: Some(vec![CUSTOMER.into()]),
                // Until B4 retires channel-owned agents, an enabled channel still names one.
                enabled: true,
                ..ChannelWrite::default()
            },
        )
        .await
        .unwrap()
        .id;
        let llm = scripted_llm(turns).await;
        register_scripted_agent_base_url(agent.id, &llm.base_url);
        let config = Arc::new(AppConfig {
            app_domain_name: APP_DOMAIN.into(),
            ..AppConfig::for_test()
        });
        let renderers = Arc::new(
            TransportRenderers::new()
                .register(Arc::new(EmailRenderer::new(APP_DOMAIN)))
                .unwrap(),
        );
        let composition::Composition {
            mut engine,
            knowledge,
        } = composition::engine(&p, &config, renderers.clone());
        if let Some(fake) = memory {
            let config = crate::infra::memory_config::MemoryServiceConfig {
                base_url: fake.base_url.clone(),
                provisioner: crate::infra::memory_config::ProvisionerToken::parse(
                    MEMORY_ADMIN.into(),
                )
                .unwrap(),
                request_timeout: Duration::from_secs(5),
                recall_deadline: Duration::from_secs(1),
                interactive_in_flight: 2,
                background_in_flight: 1,
            };
            let client =
                Arc::new(crate::adapters::memory_service::MemoryServiceHttp::new(&config).unwrap());
            engine = engine.with_memory(
                client.clone(),
                client,
                config.provisioner.credential_id(),
                config.background_in_flight,
            );
        }
        let threads = composition::threads(&p, &config, renderers, engine.intent_wakeups.clone());
        Self {
            fixture,
            channel,
            threads,
            engine,
            knowledge,
            llm,
            mcp_selections: Vec::new(),
            resources: BTreeMap::new(),
        }
    }

    fn p(&self) -> &PostgresPersistence {
        &self.fixture.persistence
    }

    async fn configure_response(
        &self,
        binding: BindingTarget,
        contract: ChannelReplyContract,
        approval_policy: Option<ReplyApprovalPolicy>,
    ) -> ChannelReplySettings {
        let company = self.fixture.target.company;
        let actor = self.fixture.target.actor;
        let channel = RelatedChannelId::new(self.channel);
        let current = self
            .p()
            .channel_reply_settings(
                company,
                crate::entities::address::AddressTarget::Desk((channel).as_uuid()),
                actor,
            )
            .await
            .unwrap();
        let state = self
            .p()
            .binding(company, binding.binding)
            .await
            .unwrap()
            .unwrap();
        self.p()
            .configure_channel_reply(ConfigureChannelReply {
                company,
                target: AddressTarget::Desk(channel.as_uuid()),
                actor,
                expected: current.map(|settings| settings.revision),
                responder: Some(ConfigureResponder {
                    binding: binding.binding,
                    expected_binding_revision: state.revision,
                    contract,
                }),
                approval_policy,
            })
            .await
            .unwrap()
    }

    fn address(&self, local: &str) -> String {
        format!("{local}@workflow-tests.{APP_DOMAIN}")
    }

    /// Publish `source` through the production composition and bind it to the channel.
    fn bind(
        &self,
        source: Value,
        trigger: Option<MessageTrigger>,
    ) -> impl std::future::Future<Output = BindingTarget> {
        // Return the shared future directly; this fixture wrapper adds no async frame.
        self.bind_source(SourceBinding {
            source,
            params: json!({}),
            trigger,
        })
    }

    async fn email(
        &self,
        payload: RawInboundPayload,
    ) -> crate::use_cases::thread::InboundIngestResult {
        let ingested = self.threads.ingest_test_email(payload).await.unwrap();
        assert!(ingested.accepted, "{:?}", ingested.reason());
        ingested
    }

    /// Run the production workers until `done` holds, then shut them down and join them.
    async fn run_until(&self, what: &str, done: impl AsyncFn() -> bool) {
        let shutdown = CancellationToken::new();
        let handles = self.engine.spawn(&shutdown);
        let settled = tokio::time::timeout(Duration::from_secs(30), async {
            while !done().await {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        // Taken before shutdown, on a connection of its own, so a stalled worker is seen holding
        // whatever it holds (WF-P08-F029).
        let stalled = match settled {
            Ok(()) => None,
            Err(_) => Some(self.diagnostics().await),
        };
        shutdown.cancel();
        for (name, handle) in handles {
            tokio::time::timeout(Duration::from_secs(10), handle)
                .await
                .unwrap_or_else(|_| panic!("{name} did not stop"))
                .unwrap();
        }
        if let Some(state) = stalled {
            panic!("the engine never reached: {what}\n{state}");
        }
    }

    /// The queue and run state a timeout is diagnosed from (WF-P08-F029).
    async fn diagnostics(&self) -> String {
        use sqlx::Connection;
        let pool = self.p().pool();
        let pool_state = format!("pool size {} idle {}", pool.size(), pool.num_idle());
        let mut connection = match sqlx::PgConnection::connect_with(&pool.connect_options()).await {
            Ok(connection) => connection,
            Err(error) => return format!("{pool_state}; no diagnostic connection: {error}"),
        };
        let state: Value = sqlx::query_scalar(
            "SELECT jsonb_build_object( \
               'intents', (SELECT jsonb_agg(jsonb_build_object('id', id, 'state', state, \
                 'attempts', attempts, 'available_at', available_at, 'lease', lease_expires_at, \
                 'outcome', outcome, 'reply_settled', reply_settled, 'now', clock_timestamp(), \
                 'updated_at', updated_at, 'worker', worker_id)) \
                 FROM workflow_message_intents WHERE company_id = $1), \
               'runs', (SELECT jsonb_agg(jsonb_build_object('id', id, 'state', state, \
                 'waiting', waiting_reason)) FROM workflow_runs WHERE company_id = $1), \
               'jobs', (SELECT jsonb_agg(jsonb_build_object('id', id, 'status', status, \
                 'lock_expires_at', lock_expires_at, 'run_at', run_at)) \
                 FROM background_tasks WHERE company_id = $1 ), \
               'waits', (SELECT jsonb_agg(jsonb_build_object('run', run_id, 'reason', reason, \
                 'state', state, 'deadline', deadline, 'settled_at', settled_at, \
                 'consumed', consumed_event_id)) FROM workflow_waits WHERE company_id = $1), \
               'room_turns', (SELECT jsonb_agg(jsonb_build_object('id', id, 'state', state, 'reason', reason, \
                 'sequence', sequence, 'attempts', attempts, 'run', run_id)) FROM room_turns WHERE company_id = $1), \
               'executions', (SELECT jsonb_agg(jsonb_build_object('run', run_id, 'step', step_id, \
                 'output', left(committed_output::text, 600))) FROM workflow_executions WHERE company_id = $1), \
               'model_usage', (SELECT jsonb_agg(jsonb_build_object('root', root_run_id, 'run', run_id, \
                 'execution', execution_id, 'request', request_id, 'reserved_input', reserved_input, \
                 'reserved_output', reserved_output, 'input', input_tokens, 'output', output_tokens, \
                 'requested_at', requested_at, 'settled_at', settled_at) ORDER BY requested_at) \
                 FROM model_usage_calls WHERE company_id = $1), \
               'decisions', (SELECT jsonb_agg(jsonb_build_object('run', run_id, 'state', state, \
                 'diagnostic', diagnostic_code, 'attempts', attempts)) FROM channel_reply_decisions WHERE company_id = $1), \
               'events', (SELECT jsonb_agg(jsonb_build_object('id', id, 'created_at', created_at, \
                 'consumed_by', consumed_execution_id)) FROM workflow_wait_events WHERE company_id = $1), \
               'sessions', (SELECT jsonb_agg(jsonb_build_object('pid', pid, 'state', state, \
                 'wait', wait_event_type || ':' || wait_event, 'xact_start', xact_start, \
                 'blocked_by', pg_blocking_pids(pid), 'query', left(query, 160))) \
                 FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid()))",
        )
        .bind(self.fixture.target.company.as_uuid())
        .fetch_one(&mut connection)
        .await
        .unwrap_or_else(|error| json!({"diagnostics_unavailable": error.to_string()}));
        format!(
            "{pool_state}\n{}",
            serde_json::to_string_pretty(&state).unwrap_or_default()
        )
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.fixture.target.company.as_uuid())
            .fetch_one(self.p().pool())
            .await
            .unwrap()
    }
}

/// An agent answers the message, and the workflow replies to exactly that message.
fn answering_source() -> Value {
    json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": MessageTriggerInput::schema(),
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "answer",
        "steps": {
            "answer": {"type": "agent.run", "with": {
                "agent": {"literal": "assistant"},
                "context": {"object": {"message": {"ref": "/input/message"}}},
                "output_schema": {"literal": {"type": "string", "maxLength": 128}}},
                "routes": {"success": "reply"}},
            "reply": {"type": "message.reply", "with": {
                "content": {"object": {"body": {"ref": "/steps/answer/output"}}},
                "source_message": {"ref": "/input/source_message"}},
                "routes": {"success": "$end"}}
        },
        "limits": {"max_steps": 100, "max_context_bytes": 65536}
    })
}

fn customer_email(
    deployment: &Deployment,
    key: &str,
    in_reply_to: Option<&str>,
) -> RawInboundPayload {
    let mut headers = format!("Message-ID: <{key}@partner.test>\n");
    if let Some(parent) = in_reply_to {
        headers.push_str(&format!("In-Reply-To: <{parent}@partner.test>\n"));
    }
    RawInboundPayload {
        headers: Some(headers),
        to: deployment.address("support"),
        from: CUSTOMER.into(),
        subject: Some("Invoice".into()),
        text: Some(format!("Question {key}")),
        ..Default::default()
    }
}

/// Each reply the workflows published: `(run, answered message, thread)`.
async fn replies(deployment: &Deployment) -> Vec<(Uuid, Uuid, Uuid)> {
    sqlx::query_as(
        "SELECT run_id, destination_id, thread_id FROM workflow_message_destinations \
         WHERE company_id = $1 AND kind = 'reply' ORDER BY created_at",
    )
    .bind(deployment.fixture.target.company.as_uuid())
    .fetch_all(deployment.p().pool())
    .await
    .unwrap()
}

/// Verification plan, end to end: inbound email → intent → run → scripted agent →
/// `message.reply` naming its source and run; and two messages in one thread keep separate
/// runs and separate replies, each answering its own message.
#[tokio::test]
async fn message_ingress_end_to_end_each_message_gets_its_own_run_and_reply() {
    let d = Deployment::new(vec![
        LlmTurn::text("\"We are on it.\""),
        LlmTurn::text("\"We are on it.\""),
    ])
    .await;
    let binding = d
        .bind(answering_source(), Some(MessageTrigger::Direct))
        .await;

    let first = d.email(customer_email(&d, "first", None)).await;
    let second = d.email(customer_email(&d, "second", Some("first"))).await;
    let thread = first.thread.as_ref().unwrap().id;
    assert_eq!(
        second.thread.as_ref().unwrap().id,
        thread,
        "one conversation"
    );
    assert_eq!((first.intent_ids.len(), second.intent_ids.len()), (1, 1));

    d.run_until("two replies", async || replies(&d).await.len() == 2)
        .await;

    let sources: Vec<Uuid> = [&first, &second]
        .iter()
        .map(|ingest| {
            ingest
                .inbound_message
                .as_ref()
                .unwrap()
                .canonical_id
                .as_uuid()
        })
        .collect();
    let runs: Vec<(Uuid, Uuid, Value)> = sqlx::query_as(
        "SELECT id, trigger_id, input FROM workflow_runs WHERE binding_id = $1 ORDER BY created_at",
    )
    .bind(binding.binding.as_uuid())
    .fetch_all(d.p().pool())
    .await
    .unwrap();
    assert_eq!(runs.len(), 2, "one run per message");
    let replies = replies(&d).await;
    for (index, ingest) in [&first, &second].iter().enumerate() {
        let (run, trigger, input) = &runs
            .iter()
            .find(|run| run.1 == ingest.intent_ids[0])
            .cloned()
            .expect("each message's intent admitted its own run");
        assert_eq!(*trigger, ingest.intent_ids[0]);
        assert_eq!(input["source_message"], sources[index].to_string());
        let answered: Vec<_> = replies.iter().filter(|reply| reply.0 == *run).collect();
        assert_eq!(answered.len(), 1, "one reply per run");
        assert_eq!((answered[0].1, answered[0].2), (sources[index], thread));
    }
    assert_eq!(
        d.count("SELECT count(*) FROM workflow_message_intents WHERE company_id = $1 AND outcome = 'admitted'")
            .await,
        2
    );
    assert_eq!(d.llm.finish().await.unwrap(), 2);
}

/// A plain member provisioned as production does: a principal holding their account email as a
/// verified identity, so mail from that address is theirs. Returns the user and that address.
async fn verified_member(fixture: &Fixture) -> (Uuid, String) {
    let pool = fixture.persistence.pool();
    let company = fixture.target.company.as_uuid();
    let user = Uuid::new_v4();
    let email = format!("{}@example.test", user.simple());
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash) VALUES ($1, $2, $3, 'test')",
    )
    .bind(user)
    .bind(user.simple().to_string())
    .bind(&email)
    .execute(pool)
    .await
    .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        pool,
        crate::domain::workflow::CompanyId::new(company),
        user,
        crate::entities::company_member::CompanyAccessRole::Member,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    let mut connection = pool.acquire().await.unwrap();
    crate::adapters::persistence::participant::create_person_principal_on(
        &mut connection,
        company,
        user,
        "Member",
        &email,
    )
    .await
    .unwrap();
    (user, email)
}

/// A workflow emails a member a question and waits for their answer.
fn asking_source(member: Uuid) -> Value {
    json!({
        "format_version": 1,
        "workflow_id": Uuid::nil().to_string(),
        "input_schema": true,
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "ask",
        "steps": {
            "ask": {"type": "message.send", "with": {
                "content": {"literal": {"subject": "Approve the refund?", "body": "Please answer."}},
                "destinations": {"literal": [{"kind": "user", "id": member.to_string()}]}},
                "routes": {"success": "answer"}},
            "answer": {"type": "wait.event", "with": {
                "event": {"literal": "message.reply"},
                "correlation": {"ref": "/steps/ask/output/messages/0/message_id"},
                "deadline": {"literal": (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()},
                "payload_schema": {"literal": MessageTriggerInput::schema()}},
                "routes": {"success": "$end"}}
        },
        "limits": {"max_steps": 100, "max_context_bytes": 65536}
    })
}

/// D1.5.4/.7 (F016.3): a member, not on the channel's allowlist, answers a workflow's emailed
/// question by email; ingress accepts it as a party of the thread the question opened, and the
/// answer resumes the run's wait rather than starting another run.
#[tokio::test]
async fn message_ingress_member_email_reply_resumes_the_question_on_an_allowlist_channel() {
    let d = Deployment::new(Vec::new()).await;
    let (user, email) = verified_member(&d.fixture).await;
    let target = d.bind(asking_source(user), None).await;
    let other = d.bind(answering_source(), Some(MessageTrigger::Any)).await;
    let scope = Box::pin(admitted(&d.fixture, target, d.channel, "ask-member")).await;
    let run = scope.run.as_uuid();

    // The question goes out; the delivery engine is not running, so settle it by hand.
    d.run_until("the question's delivery", async || {
        d.count("SELECT count(*) FROM workflow_message_destinations WHERE company_id = $1 AND delivery_id IS NOT NULL")
            .await
            == 1
    })
    .await;
    deliver(
        d.p().pool(),
        delivery(d.p().pool(), scope.run, 0).await,
        "delivered",
    )
    .await;
    let parked = async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM workflow_waits WHERE run_id = $1 AND reason = 'event' AND state = 'waiting'",
        )
        .bind(run)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
            == 1
    };
    d.run_until("the wait parked", parked).await;

    let (question, rfc): (Uuid, String) = sqlx::query_as(
        "SELECT target.message_id, metadata.rfc_message_id FROM workflow_message_destinations AS target \
         JOIN email_message_metadata AS metadata ON metadata.company_id = target.company_id \
           AND metadata.message_id = target.message_id WHERE target.run_id = $1",
    )
    .bind(run)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let answer = d
        .email(RawInboundPayload {
            headers: Some(format!(
                "Message-ID: <answer@example.test>\nIn-Reply-To: {rfc}\nReferences: {rfc}\n"
            )),
            to: d.address("support"),
            from: email,
            subject: Some("Re: Approve the refund?".into()),
            text: Some("Approved.".into()),
            ..Default::default()
        })
        .await;
    assert_eq!(answer.intent_ids.len(), 1);

    let intent = answer.intent_ids[0];
    d.run_until("the answer matched", async || {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT outcome FROM workflow_message_intents WHERE id = $1",
        )
        .bind(intent)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
        .is_some()
    })
    .await;
    let (outcome, matched, reply_to): (Option<String>, Option<Uuid>, Option<Uuid>) =
        sqlx::query_as(
            "SELECT outcome, matched_run_id, reply_to_message_id FROM workflow_message_intents WHERE id = $1",
        )
        .bind(intent)
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(reply_to, Some(question));
    assert_eq!((outcome.as_deref(), matched), (Some("matched"), Some(run)));
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_runs WHERE binding_id = $1")
        .bind(other.binding.as_uuid())
        .fetch_one(d.p().pool())
        .await
        .unwrap();
    assert_eq!(runs, 0, "the answer started nothing else");
    d.run_until("the run completed", async || {
        sqlx::query_scalar::<_, String>("SELECT state FROM workflow_runs WHERE id = $1")
            .bind(run)
            .fetch_one(d.p().pool())
            .await
            .unwrap()
            == "succeeded"
    })
    .await;
}
