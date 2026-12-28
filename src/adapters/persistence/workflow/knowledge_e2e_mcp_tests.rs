//! A real bound MCP service observes no public call after private search; a CRM cleared to9 works.
use super::*;
use crate::adapters::persistence::workflow::mcp::McpPublicationSelection;
use crate::adapters::persistence::{
    credentials::CredentialCipher, workflow::tests::mcp_tests::support as mcp_fixture,
};
use crate::application::use_cases::mcp::McpPersistence;
use crate::application::workflow::connection_level::ConnectionLevelCommand;
use crate::domain::workflow::{ResourceName, RuntimeResourceId, TypeName};
use crate::infra::workflow::WorkflowEngineSetup;

fn install_client(j: &mut SalesJourney, server: &mcp_fixture::McpServer) {
    let p = PostgresPersistence::with_credential_cipher(
        j.d.p().pool().clone(),
        CredentialCipher::for_test(),
    );
    j.d.fixture.persistence = p.clone();
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new(APP_DOMAIN)))
            .unwrap(),
    );
    let config = AppConfig {
        app_domain_name: APP_DOMAIN.into(),
        ..AppConfig::for_test()
    };
    let engine = WorkflowEngine::new(
        p.clone(),
        WorkflowEngineSetup {
            meeting_storage: None,
            integrations: Arc::new(
                crate::application::integrations::unavailable::UnavailableIntegrations,
            ),
            config: &config,
            composer: DeliveryComposer::new(renderers, Arc::new(p)),
            mcp_client: mcp_fixture::guarded_client(&server.url),
            monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
            slots: 1,
            knowledge: j.d.knowledge.clone(),
            http_destinations: crate::adapters::workflow_http::HttpDestinationPolicy::default(),
            delivery_wakeups: None,
            card_app_catalog: None,
        },
    )
    .unwrap();
    // No workers have started. Reuse the ONE existing knowledge Arc and retarget its wakeup.
    j.d.threads = composition::threads(
        j.d.p(),
        &config,
        Arc::new(
            TransportRenderers::new()
                .register(Arc::new(EmailRenderer::new(APP_DOMAIN)))
                .unwrap(),
        ),
        engine.intent_wakeups.clone(),
    );
    j.d.engine = engine;
}

async fn configure_connection(
    j: &mut SalesJourney,
    server: &mcp_fixture::McpServer,
    level: AccessLevel,
) {
    install_client(j, server);
    let (connection, _) = Box::pin(mcp_fixture::configured(&j.d.fixture, &server.url)).await;
    j.d.p()
        .set_mcp_level(ConnectionLevelCommand {
            company: j.d.fixture.target.company,
            actor: j.d.fixture.target.actor,
            connection: connection.id,
            expected_revision: connection.revision,
            access_level: level,
        })
        .await
        .unwrap();
    let agent =
        sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug='assistant'")
            .bind(j.d.fixture.target.company.as_uuid())
            .fetch_one(j.d.p().pool())
            .await
            .unwrap();
    crate::adapters::persistence::agent_capability::assign_test_tool_names(
        j.d.p(),
        agent,
        &[
            crate::application::workflow::knowledge::SEARCH_KNOWLEDGE,
            mcp_fixture::TOOL,
        ],
    )
    .await
    .unwrap();
    j.d.fixture.publish_agent(agent).await;
    j.d.mcp_selections = vec![McpPublicationSelection {
        connection: connection.id,
        slot: ResourceName::parse("service").unwrap(),
        tool: TypeName::parse(mcp_fixture::TOOL).unwrap(),
    }];
    j.d.resources = BTreeMap::from([(
        ResourceName::parse("service").unwrap(),
        RuntimeResourceId::new(connection.id),
    )]);
}

#[tokio::test]
async fn knowledge_e2e_private_search_refuses_public_mcp_to_model_and_allows_level_nine_crm() {
    for level in [AccessLevel::PUBLIC, AccessLevel::L9] {
        let server = mcp_fixture::mcp_server(mcp_fixture::Call::Json).await;
        let scripted = vec![
            LlmTurn::tool_call(
                "search_knowledge",
                json!({"query":"What is the discount floor for AX-4410?"}),
            ),
            LlmTurn::tool_call(mcp_fixture::TOOL, json!({"customer_id":"c-42"})),
            LlmTurn::text("\"sales.md: PRIVATE FLOOR 60\""),
        ];
        let mut j = Box::pin(SalesJourney::new(scripted, Audience::Team)).await;
        configure_connection(&mut j, &server, level).await;
        let member = j.member(AccessLevel::L5).await;
        let mut source = answering_source();
        source["resources"] = json!([{"slot":"service","kind":"mcp"}]);
        j.d.bind(source, Some(MessageTrigger::Direct)).await;
        j.d.email(email(&j.d, member.email.as_str(), "mcp-sales"))
            .await;
        j.drive(1).await;
        let requests = j.d.llm.observed();
        assert_eq!(requests.len(), 3);
        assert!(requests[1]["messages"].to_string().contains(PRIVATE));
        let last = requests[2]["messages"].to_string();
        if level == AccessLevel::PUBLIC {
            assert_eq!(server.calls(), 0);
            assert!(last.contains(crate::app_error::KNOWLEDGE_AUDIENCE_BELOW_CONTENT));
        } else {
            assert_eq!(server.calls(), 1);
            assert!(last.contains("Ada"));
            assert!(!last.contains(crate::app_error::KNOWLEDGE_AUDIENCE_BELOW_CONTENT));
            let external_input: bool = sqlx::query_scalar(
                "SELECT learning_external_input FROM workflow_runs
                  WHERE company_id=$1 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(j.d.fixture.target.company.as_uuid())
            .fetch_one(j.d.p().pool())
            .await
            .unwrap();
            assert!(
                external_input,
                "the MCP result reached the agent's durable checkpoint"
            );
        }
        assert!(!last.contains(mcp_fixture::TOKEN));
        assert_eq!(j.transport.calls.load(Ordering::SeqCst), 1);
        let facts = j.facts().await;
        assert_eq!(facts["content"], 5);
        assert_eq!(facts["reply_levels"], json!([5]));
        j.d.knowledge.shutdown().await.unwrap();
        assert_eq!(j.d.llm.finish().await.unwrap(), 3);
    }
}

#[tokio::test]
async fn learning_e2e_mcp_result_taints_suggestion_on_an_internal_desk() {
    use crate::adapters::persistence::workflow::tests::message_tests::learning_capture_tests::enable_desk_learning;
    use crate::application::workflow::{
        AdmissionResult, AdmitWorkflowRequest, IdempotencyKey, RelatedAssociation, RelatedChannelId,
    };
    use crate::domain::entities::learning::LearningMode;
    use crate::domain::workflow::{TriggerId, TriggerRef, TriggerSource};
    use crate::entities::correlation::CorrelationId;

    for direct_step in [false, true] {
        let server = mcp_fixture::mcp_server(mcp_fixture::Call::Json).await;
        let mut turns = Vec::new();
        if !direct_step {
            turns.push(LlmTurn::tool_call(
                mcp_fixture::TOOL,
                json!({"customer_id":"c-42"}),
            ));
        }
        turns.push(LlmTurn::tool_call("propose_learning", json!({
            "text":"Check the customer profile.", "scope":"desk", "reason":"The lookup supplied this guidance."
        })));
        turns.push(LlmTurn::text("\"Recorded.\""));
        let mut j = Box::pin(SalesJourney::new(turns, Audience::Team).await);
        configure_connection(&mut j, &server, AccessLevel::L9).await;
        let d = &j.d;
        let (company, actor) = (d.fixture.target.company, d.fixture.target.actor);
        enable_desk_learning(
            d.p(),
            company,
            actor.user_id(),
            d.channel,
            LearningMode::Review,
        )
        .await;
        let agent =
            sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug='assistant'")
                .bind(company.as_uuid())
                .fetch_one(d.p().pool())
                .await
                .unwrap();
        crate::adapters::persistence::agent_capability::assign_test_tool_names(
            d.p(),
            agent,
            &[mcp_fixture::TOOL, "propose_learning"],
        )
        .await
        .unwrap();
        d.fixture.publish_agent(agent).await;
        let mut source = mcp_fixture::source();
        source["input_schema"] = json!({"type":"object"});
        let mut answer = answering_source()["steps"]["answer"].clone();
        answer["routes"]["success"] = json!("$end");
        if direct_step {
            source["steps"]["lookup"]["routes"]["success"] = json!("answer");
            source["steps"]["lookup"]["with"]["arguments"] =
                json!({"literal":{"customer_id":"c-42"}});
            answer["with"]["context"] = json!({"ref":"/steps/lookup/output"});
            source["steps"].as_object_mut().unwrap().remove("result");
            source["steps"]["answer"] = answer;
        } else {
            answer["with"]["context"] =
                json!({"literal":"Look up the customer and suggest a practice."});
            source["entry"] = json!("answer");
            source["steps"] = json!({"answer": answer});
        }
        let target = d
            .bind_source(super::super::binding_support::SourceBinding {
                source,
                params: json!({}),
                trigger: None,
            })
            .await;
        let admitted = d
            .engine
            .services()
            .service()
            .admit(AdmitWorkflowRequest {
                selection: None,
                company_id: company,
                actor,
                association: RelatedAssociation::Channel(RelatedChannelId::new(d.channel)),
                trigger: TriggerRef::new(
                    company,
                    TriggerId::new(Uuid::new_v4()),
                    TriggerSource::Manual,
                )
                .unwrap(),
                correlation_id: CorrelationId::new(),
                binding_id: target.binding,
                idempotency_key: IdempotencyKey::parse("learning-mcp-input").unwrap(),
                input: json!({}),
                rerun_of: None,
                history_session: None,
                delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
                expected_binding_revision: None,
                admission_claim: None,
            })
            .await
            .unwrap();
        let AdmissionResult::Created(run) = admitted else {
            panic!("expected a new run")
        };
        d.run_until("MCP result and captured feedback", async || {
            d.count(
                "SELECT count(*) FROM workflow_runs WHERE company_id=$1 AND state = 'succeeded'",
            )
            .await
                == 1
        })
        .await;
        assert_eq!(server.calls(), 1);
        let mut db = d.p().pool().acquire().await.unwrap();
        assert!(
            !crate::adapters::persistence::workflow::external_audience::answers_external_on(
                &mut db, company, run,
            )
            .await
            .unwrap()
        );
        let external: bool = sqlx::query_scalar(
            "SELECT external FROM learning_signals WHERE company_id=$1 AND run_id=$2 AND kind='suggestion'",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(&mut *db)
        .await
        .unwrap();
        assert!(external, "direct workflow tool: {direct_step}");
        d.knowledge.shutdown().await.unwrap();
    }
}
