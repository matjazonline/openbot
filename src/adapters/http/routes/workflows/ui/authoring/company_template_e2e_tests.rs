//! End-to-end replay for company workflow templates (plan company-workflow-templates, batch 4):
//! through both the production UI authoring routes and the production JSON API routes, backed by
//! PostgreSQL, the production `WorkflowEngine`, `ThreadUseCases` email ingress, and a scripted LLM.
//!
//! Covers:
//! 1. publish a workflow (owner);
//! 2. save it as a company template through the UI route (and through the JSON API);
//! 3. copy it as a unit lead through the UI route (and through the JSON API);
//! 4. validate and publish the copy;
//! 5. bind it on a desk and activate it;
//! 6. admit a message to the desk and see the workflow run finish.
use super::*;
use crate::adapters::http::routes::workflows::{
    bindings as json_bindings, company_templates as json_company_templates,
    definitions as json_definitions,
};
use crate::adapters::protocols::email::EmailRenderer;
use crate::adapters::protocols::email::parser::RawInboundPayload;
use crate::application::knowledge::{KnowledgeLibrary, test_support::DeterministicTextEmbedder};
use crate::application::ports::channel::ChannelWrite;
use crate::application::ports::department::DepartmentWrite;
use crate::application::transport::TransportRenderers;
use crate::application::use_cases::agent::{AgentPlacement, AgentWrite, CompanyAgents};
use crate::application::use_cases::company::{CompanyModelConnectionWrite, CompanyPersistence};
use crate::application::use_cases::thread::{InboundIngestPorts, ThreadStores, ThreadUseCases};
use crate::application::workflow::triggers::MessageTriggerInput;
use crate::entities::transport::PrincipalId;
use crate::infra::config::AppConfig;
use crate::infra::workflow::{WorkflowEngine, WorkflowEngineSetup};
use crate::services::test_support::{
    LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, ScriptedLlm, register_scripted_agent_base_url,
    scripted_llm,
};
use crate::transport::DeliveryComposer;
use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const APP_DOMAIN: &str = "app.test";
const CUSTOMER: &str = "customer@partner.test";

/// Production composition over an owned database: workflow engine, email ingress, a `research`
/// department with a unit lead, a desk in `research`, and a scripted `assistant` agent.
struct E2eDeployment {
    _db: OwnDatabase,
    persistence: PostgresPersistence,
    engine: WorkflowEngine,
    threads: ThreadUseCases,
    llm: ScriptedLlm,
    config: Arc<AppConfig>,
    company: Uuid,
    company_slug: String,
    owner: Uuid,
    lead: Uuid,
    desk: Uuid,
    desk_slug: String,
}

impl E2eDeployment {
    async fn new(turns: Vec<LlmTurn>) -> Option<Self> {
        let _ = tracing_subscriber::fmt()
            .with_test_writer()
            .with_env_filter("open_bots=warn")
            .try_init();
        let db = own_database().await?;
        let persistence = PostgresPersistence::with_credential_cipher(
            db.pool.clone(),
            crate::adapters::persistence::credentials::CredentialCipher::for_test(),
        );
        let (owner, company) = owner_and_company(&persistence, "Templates E2E").await;
        let company_slug: String = sqlx::query_scalar("SELECT slug FROM companies WHERE id = $1")
            .bind(company)
            .fetch_one(persistence.pool())
            .await
            .unwrap();

        CompanyPersistence::replace_model_connections_for_user(
            &persistence,
            owner,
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

        // A unit lead of `research` (plain member at company level, manages `research`).
        let lead = teammate(&persistence, company, "member").await;
        let lead_principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
        )
        .bind(company)
        .bind(lead)
        .fetch_one(persistence.pool())
        .await
        .unwrap();
        let research =
            crate::adapters::persistence::test_support::department_use_cases(&persistence)
                .create_department(
                    owner,
                    company,
                    DepartmentWrite {
                        name: "Research".into(),
                        slug: "research".into(),
                        ..Default::default()
                    },
                    Some(PrincipalId::new(lead_principal)),
                )
                .await
                .unwrap();

        // Provision a published `assistant` agent in `research` backed by the scripted model.
        let templates =
            crate::adapters::persistence::workflow::provisioning::ProvisioningDeployment::new(
                crate::adapters::persistence::test_support::shipped_catalogue(),
                &[],
                APP_DOMAIN,
            );
        let created = crate::adapters::persistence::company_agent::CompanyAgentService::new(
            persistence.clone(),
            templates,
        )
        .create(
            WorkflowActor::authenticated(owner).unwrap(),
            CompanyId::new(company),
            AgentWrite {
                name: "Assistant".into(),
                slug: "assistant".into(),
                provider: Some(SCRIPTED_PROVIDER.into()),
                model: Some(SCRIPTED_MODEL.into()),
                system_prompt: Some("Answer the customer briefly.".into()),
                ..Default::default()
            },
            Some(AgentPlacement {
                department: research.id,
                role: None,
            }),
        )
        .await
        .unwrap();
        let llm = scripted_llm(turns).await;
        register_scripted_agent_base_url(created.agent.id, &llm.base_url);

        // An enabled desk owned by `research` that accepts email from CUSTOMER.
        let desk_slug = "research-desk".to_owned();
        let desk = crate::adapters::persistence::test_support::create_channel(
            &persistence,
            company,
            ChannelWrite {
                name: "Research Desk".into(),
                slug: desk_slug.clone(),
                participant_emails: Some(vec![CUSTOMER.into()]),
                enabled: true,
                department_id: Some(research.id),
                ..ChannelWrite::default()
            },
        )
        .await
        .unwrap()
        .id;

        let config = Arc::new(AppConfig {
            app_domain_name: APP_DOMAIN.into(),
            ..AppConfig::for_test()
        });
        let renderers = Arc::new(
            TransportRenderers::new()
                .register(Arc::new(EmailRenderer::new(APP_DOMAIN)))
                .unwrap(),
        );
        let store = Arc::new(persistence.clone());
        let knowledge = Arc::new(KnowledgeLibrary::new(
            store.clone(),
            Arc::new(DeterministicTextEmbedder::default()),
        ));
        let engine = WorkflowEngine::new(
            persistence.clone(),
            WorkflowEngineSetup {
                meeting_storage: None,
                integrations: Arc::new(
                    crate::application::integrations::unavailable::UnavailableIntegrations,
                ),
                config: &config,
                composer: DeliveryComposer::new(renderers.clone(), store.clone()),
                mcp_client: Arc::new(crate::adapters::mcp::HttpMcpClient::new(
                    crate::adapters::mcp::policy::EndpointPolicy::default(),
                )),
                monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
                slots: 1,
                knowledge,
                http_destinations: crate::adapters::workflow_http::HttpDestinationPolicy::default(),
                delivery_wakeups: None,
                card_app_catalog: None,
            },
        )
        .unwrap();
        let threads = ThreadUseCases::new(
            ThreadStores {
                threads: store.clone(),
                channels: store.clone(),
                companies: store.clone(),
                participants: store.clone(),
            },
            InboundIngestPorts {
                committer: store.clone(),
                correlation: store.clone(),
                bindings: store.clone(),
                standalone_deliveries: store,
            },
            renderers,
            config.thread_settings(),
        )
        .with_intent_wakeups(engine.intent_wakeups.clone());

        Some(Self {
            _db: db,
            persistence,
            engine,
            threads,
            llm,
            config,
            company,
            company_slug,
            owner,
            lead,
            desk,
            desk_slug,
        })
    }

    fn services(&self) -> Engine {
        self.engine.services()
    }

    fn state(&self) -> State<Engine> {
        State(self.services())
    }

    fn query(&self) -> Query<CompanyQuery> {
        Query(CompanyQuery {
            company_id: self.company,
        })
    }

    fn ui(&self, user: Uuid) -> Ui {
        let shared = Arc::new(self.persistence.clone());
        let reads = super::super::super::test_reads(&self.persistence);
        Ui {
            engine: self.services(),
            companies: Arc::new(CompanyUseCases::new(shared.clone())),
            users: Arc::new(UserUseCases::new(
                Arc::new(crate::infra::argon2_password_hasher()),
                shared.clone(),
                "test-attempt-secret".into(),
            )),
            agents: Arc::new(AgentUseCases::new(
                shared.clone(),
                shared.clone(),
                shared.clone(),
                crate::use_cases::agent::SpamScanning::Unavailable,
            )),
            departments: reads.0,
            attention: reads.1,
            learning: Some(Arc::new(
                crate::application::learning::LearningUseCases::new(shared.clone()),
            )),
            skills: Some(Arc::new(crate::use_cases::skill::SkillUseCases::new(
                shared.clone(),
                shared.clone(),
                shared,
            ))),
            config: self.config.clone(),
            user,
        }
    }

    fn desk_address(&self) -> String {
        format!("{}@{}.{APP_DOMAIN}", self.desk_slug, self.company_slug)
    }

    async fn ingest_customer_email(
        &self,
        message_key: &str,
    ) -> crate::use_cases::thread::InboundIngestResult {
        let payload = RawInboundPayload {
            headers: Some(format!("Message-ID: <{message_key}@partner.test>\n")),
            to: self.desk_address(),
            from: CUSTOMER.into(),
            subject: Some(format!("Question {message_key}")),
            text: Some(format!("Please help with {message_key}")),
            ..Default::default()
        };
        let ingested = self.threads.ingest_test_email(payload).await.unwrap();
        assert!(ingested.accepted, "{:?}", ingested.reason());
        ingested
    }

    async fn run_until(&self, what: &str, done: impl AsyncFn() -> bool) {
        let shutdown = CancellationToken::new();
        let handles = self.engine.spawn(&shutdown);
        let settled = tokio::time::timeout(Duration::from_secs(10), async {
            while !done().await {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let stalled = match settled {
            Ok(()) => None,
            Err(_) => {
                let diag: Value = sqlx::query_scalar(
                    "SELECT jsonb_build_object( \
                       'intents', (SELECT jsonb_agg(to_jsonb(i)) \
                         FROM workflow_message_intents i WHERE company_id = $1), \
                       'runs', (SELECT jsonb_agg(to_jsonb(r) - 'input' - 'params') \
                         FROM workflow_runs r WHERE company_id = $1), \
                       'executions', (SELECT jsonb_agg(to_jsonb(e) - 'prepared_input') \
                         FROM workflow_executions e WHERE company_id = $1), \
                       'destinations', (SELECT jsonb_agg(to_jsonb(d)) \
                         FROM workflow_message_destinations d WHERE company_id = $1), \
                       'jobs', (SELECT jsonb_agg(to_jsonb(j) - 'payload') \
                         FROM background_tasks j WHERE company_id = $1))",
                )
                .bind(self.company)
                .fetch_one(self.persistence.pool())
                .await
                .unwrap_or_else(|e| json!({"diag_err": e.to_string()}));
                Some(serde_json::to_string_pretty(&diag).unwrap_or_default())
            }
        };
        shutdown.cancel();
        for (name, handle) in handles {
            tokio::time::timeout(Duration::from_secs(10), handle)
                .await
                .unwrap_or_else(|_| panic!("{name} did not stop"))
                .unwrap();
        }
        if let Some(diag) = stalled {
            panic!("the engine never reached: {what}\n{diag}");
        }
    }

    async fn succeeded_runs_for(&self, binding: Uuid) -> Vec<(Uuid, Uuid)> {
        sqlx::query_as(
            "SELECT id, trigger_id FROM workflow_runs \
             WHERE company_id = $1 AND binding_id = $2 AND state = 'succeeded'",
        )
        .bind(self.company)
        .bind(binding)
        .fetch_all(self.persistence.pool())
        .await
        .unwrap()
    }

    async fn answer_output_for(&self, run: Uuid) -> Option<Value> {
        sqlx::query_scalar(
            "SELECT committed_output FROM workflow_executions \
             WHERE company_id = $1 AND run_id = $2 AND step_id = 'answer'",
        )
        .bind(self.company)
        .bind(run)
        .fetch_optional(self.persistence.pool())
        .await
        .unwrap()
        .flatten()
    }
}

fn answering_source(workflow: Uuid) -> Value {
    json!({
        "format_version": 1,
        "workflow_id": workflow.to_string(),
        "input_schema": MessageTriggerInput::schema(),
        "parameter_schema": true,
        "output_schema": {
            "type": "object",
            "properties": {"body": {"type": "string", "maxLength": 128}},
            "required": ["body"],
            "additionalProperties": false
        },
        "resources": [],
        "entry": "context",
        "steps": {
            "context": {
                "type": "context.history",
                "with": {"max_tokens": {"literal": 8000}},
                "routes": {"success": "answer"}
            },
            "answer": {
                "type": "agent.run",
                "with": {
                    "agent": {"literal": "assistant"},
                    "context": {
                        "object": {
                            "message": {"ref": "/input/message"},
                            "history": {"ref": "/steps/context/output"}
                        }
                    },
                    "output_schema": {
                        "literal": {
                            "type": "object",
                            "properties": {"body": {"type": "string", "maxLength": 128}},
                            "required": ["body"],
                            "additionalProperties": false
                        }
                    }
                },
                "routes": {"success": "$end"}
            }
        },
        "limits": {"max_steps": 100, "max_context_bytes": 65536}
    })
}

async fn json_answer(response: impl IntoResponse) -> (StatusCode, Value) {
    let response = response.into_response();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 << 20)
        .await
        .unwrap();
    let body = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, body)
}

fn json_body<T: DeserializeOwned>(value: Value) -> Json<T> {
    Json(serde_json::from_value(value).unwrap())
}

fn auth(user: Uuid) -> crate::adapters::http::auth::AuthenticatedUser {
    crate::adapters::http::auth::AuthenticatedUser { id: user }
}

/// Batch 4 end-to-end replay through the UI authoring routes:
/// 1. owner publishes a workflow;
/// 2. owner saves it as a company template through the UI route;
/// 3. unit lead copies it through the UI route;
/// 4. unit lead validates and publishes the copy through the UI routes;
/// 5. unit lead binds and activates the published copy on their desk through the UI routes;
/// 6. an inbound message is admitted to the desk and the workflow run finishes.
#[tokio::test]
async fn company_templates_end_to_end_ui_replay_runs_on_a_desk() {
    let expected_reply = json!({"body": "Answered via UI template."});
    let Some(d) = E2eDeployment::new(vec![LlmTurn::text(expected_reply.to_string())]).await else {
        return;
    };

    // 1. Owner creates, validates and publishes a workflow through the UI routes.
    let create_key = "e2e-ui-source-draft";
    let source_workflow = keyed_id("workflow.ui_draft", company(d.company), create_key);
    let created_resp = create_draft(
        d.ui(d.owner),
        d.query(),
        form(&[("title", "Desk responder"), ("command_key", create_key)]),
    )
    .await
    .unwrap();
    assert!(created_resp.headers().contains_key("HX-Push-Url"));

    let source_text = answering_source(source_workflow).to_string();
    let validated = save(
        d.ui(d.owner),
        Path(source_workflow),
        d.query(),
        form(&[
            ("expected_revision", "1"),
            ("title", "Desk responder"),
            ("description", "Answers customer questions"),
            ("source", &source_text),
            ("intent", "validate"),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        validated.contains("Saved revision 2; it is valid."),
        "{validated}"
    );

    let published_resp = publish(
        d.ui(d.owner),
        Path(source_workflow),
        d.query(),
        form(&[
            ("expected_revision", "2"),
            ("command_key", "e2e-ui-source-publish"),
        ]),
    )
    .await
    .unwrap();
    let published_html = text(published_resp).await;
    assert!(
        published_html.contains("Published version"),
        "{published_html}"
    );
    let source_version: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(d.company)
    .bind(source_workflow)
    .fetch_one(d.persistence.pool())
    .await
    .unwrap();

    // 2. Owner saves the published version as a company template through the UI route.
    let save_key = "e2e-ui-save-template";
    let saved_template_html = save_company_template_form(
        d.ui(d.owner),
        d.query(),
        form(&[
            ("version_id", &source_version.to_string()),
            ("title", "Desk responder template"),
            ("description", "Standard customer desk responder"),
            ("target", "new"),
            ("command_key", save_key),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        saved_template_html.contains("Saved as the company template"),
        "{saved_template_html}"
    );
    let template_id = keyed_id("workflow.company_template", company(d.company), save_key);

    // 3. Unit lead copies the company template through the UI route.
    let copy_key = "e2e-ui-lead-copy";
    let copied_resp = copy_company_template(
        d.ui(d.lead),
        Path(template_id),
        d.query(),
        form(&[("revision", "1"), ("command_key", copy_key)]),
    )
    .await
    .unwrap();
    assert!(copied_resp.headers().contains_key("HX-Push-Url"));
    let copied_html = text(copied_resp).await;
    assert!(
        copied_html.contains("copied from company template Desk responder template"),
        "{copied_html}"
    );
    let copy_workflow = keyed_id(
        "workflow.company_template_copy",
        company(d.company),
        copy_key,
    );

    // Verify provenance is stored in the company-template columns, not `template_origin`.
    let copy_detail = d
        .services()
        .reads()
        .definition(CompanyId::new(d.company), WorkflowId::new(copy_workflow))
        .await
        .unwrap()
        .unwrap();
    assert!(copy_detail.summary.template_origin.is_none());
    let origin = copy_detail.summary.company_template.unwrap();
    assert_eq!(origin.template().as_uuid(), template_id);
    assert_eq!(origin.revision().get(), 1);

    // 4. Unit lead validates and publishes the copy through the UI routes.
    let copy_validated = save(
        d.ui(d.lead),
        Path(copy_workflow),
        d.query(),
        form(&[
            ("expected_revision", "1"),
            ("title", "Research desk responder"),
            ("description", &copy_detail.description),
            ("source", &copy_detail.source),
            ("intent", "validate"),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(
        copy_validated.contains("Saved revision 2; it is valid."),
        "{copy_validated}"
    );

    let copy_published_html = text(
        publish(
            d.ui(d.lead),
            Path(copy_workflow),
            d.query(),
            form(&[
                ("expected_revision", "2"),
                ("command_key", "e2e-ui-copy-publish"),
            ]),
        )
        .await
        .unwrap(),
    )
    .await;
    assert!(
        copy_published_html.contains("Published version"),
        "{copy_published_html}"
    );
    let copy_version: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_versions WHERE company_id = $1 AND workflow_id = $2",
    )
    .bind(d.company)
    .bind(copy_workflow)
    .fetch_one(d.persistence.pool())
    .await
    .unwrap();

    // 5. Unit lead binds the published copy on their desk and activates it through the UI routes.
    let binding_key = "e2e-ui-desk-binding";
    let binding_id = keyed_id("workflow.ui_binding", company(d.company), binding_key);
    let bound_html = save_binding(
        d.ui(d.lead),
        Path(copy_workflow),
        d.query(),
        form(&[
            ("form_key", binding_key),
            ("version_id", &copy_version.to_string()),
            ("association", &format!("channel:{}", d.desk)),
            ("message_trigger", "direct"),
            ("params_mode", "json"),
            ("params_json", "{}"),
        ]),
    )
    .await
    .unwrap()
    .0;
    assert!(bound_html.contains("Saved binding"), "{bound_html}");

    let activated_html = activate_binding(
        d.ui(d.lead),
        Path((copy_workflow, binding_id)),
        d.query(),
        axum::Form(ActivityForm {
            expected_state_revision: 1,
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(
        activated_html.contains("Activated binding"),
        "{activated_html}"
    );

    // 6. Admit an inbound email to the desk and wait for the production engine to finish the run.
    let ingested = d.ingest_customer_email("ui-e2e-1").await;
    assert_eq!(ingested.intent_ids.len(), 1);

    d.run_until("UI copied template run succeeds", async || {
        !d.succeeded_runs_for(binding_id).await.is_empty()
    })
    .await;

    let runs = d.succeeded_runs_for(binding_id).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1, ingested.intent_ids[0]);
    assert_eq!(d.answer_output_for(runs[0].0).await, Some(expected_reply));
    let admitted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_message_intents WHERE company_id = $1 AND outcome = 'admitted'",
    )
    .bind(d.company)
    .fetch_one(d.persistence.pool())
    .await
    .unwrap();
    assert_eq!(admitted, 1);
    assert_eq!(d.llm.finish().await.unwrap(), 1);
}

/// Batch 4 end-to-end replay through the JSON API routes:
/// owner publishes a workflow and creates a company template (plus replay), unit lead copies it
/// (plus replay), validates, publishes, binds on their desk, activates, and an inbound message
/// finishes its run.
#[tokio::test]
async fn company_templates_end_to_end_json_replay_runs_on_a_desk() {
    let expected_reply = json!({"body": "Answered via JSON template."});
    let Some(d) = E2eDeployment::new(vec![LlmTurn::text(expected_reply.to_string())]).await else {
        return;
    };

    // 1. Owner saves and publishes a workflow through the JSON API.
    let source_workflow = Uuid::new_v4();
    let (status, saved) = json_answer(
        json_definitions::save(
            d.state(),
            auth(d.owner),
            Path((d.company, source_workflow)),
            json_body(json!({
                "expected_revision": null,
                "title": "JSON Desk Responder",
                "description": "Answers customer messages",
                "source": answering_source(source_workflow).to_string()
            })),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let (status, published) = json_answer(
        json_definitions::publish(
            d.state(),
            auth(d.owner),
            Path((d.company, source_workflow)),
            json_body(json!({
                "expected_revision": 1,
                "command_key": "e2e-json-source-publish"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{published}");
    let source_version: Uuid = published["version_id"].as_str().unwrap().parse().unwrap();

    // 2. Owner creates a company template through the JSON API (and verifies keyed replay).
    let create_req = json!({
        "version_id": source_version,
        "title": "JSON Desk Template",
        "description": "Created via JSON API",
        "command_key": "e2e-json-create-template"
    });
    let (status, created) = json_answer(
        json_company_templates::create(
            d.state(),
            auth(d.owner),
            Path(d.company),
            json_body(create_req.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let template_id: Uuid = created["template_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(created["revision"], 1);

    let (status, replayed_create) = json_answer(
        json_company_templates::create(
            d.state(),
            auth(d.owner),
            Path(d.company),
            json_body(create_req),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed_create}");
    assert_eq!(replayed_create["template_id"], created["template_id"]);

    // 3. Unit lead copies the company template through the JSON API (and verifies keyed replay).
    let copy_req = json!({
        "revision": 1,
        "command_key": "e2e-json-lead-copy"
    });
    let (status, copied) = json_answer(
        json_company_templates::copy(
            d.state(),
            auth(d.lead),
            Path((d.company, template_id)),
            json_body(copy_req.clone()),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{copied}");
    let copy_workflow: Uuid = copied["workflow_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(copied["revision"], 1);

    let (status, replayed_copy) = json_answer(
        json_company_templates::copy(
            d.state(),
            auth(d.lead),
            Path((d.company, template_id)),
            json_body(copy_req),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed_copy}");
    assert_eq!(replayed_copy, copied);

    // Verify JSON definition read reports `company_template: {template_id, revision}`.
    let (status, read_copy) = json_answer(
        json_definitions::read(d.state(), auth(d.lead), Path((d.company, copy_workflow))).await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read_copy}");
    assert!(read_copy["template_origin"].is_null());
    assert_eq!(
        read_copy["company_template"],
        json!({"template_id": template_id, "revision": 1})
    );

    // 4. Unit lead validates and publishes the copied draft through the JSON API.
    let (status, valid) = json_answer(
        json_definitions::validate(
            d.state(),
            auth(d.lead),
            Path((d.company, copy_workflow)),
            json_body(json!({"expected_revision": 1})),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{valid}");
    assert_eq!(valid["valid"], true);

    let (status, copy_published) = json_answer(
        json_definitions::publish(
            d.state(),
            auth(d.lead),
            Path((d.company, copy_workflow)),
            json_body(json!({
                "expected_revision": 1,
                "command_key": "e2e-json-copy-publish"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{copy_published}");
    let copy_version: Uuid = copy_published["version_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 5. Unit lead configures and activates a desk binding through the JSON API.
    let binding_id = Uuid::new_v4();
    let (status, configured) = json_answer(
        json_bindings::configure(
            d.state(),
            auth(d.lead),
            Path((d.company, binding_id)),
            json_body(json!({
                "expected_state_revision": null,
                "association": {"kind": "channel", "channel_id": d.desk},
                "version_id": copy_version,
                "params": {},
                "message_trigger": "direct"
            })),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{configured}");

    let (status, activated) = json_answer(
        json_bindings::activate(
            d.state(),
            auth(d.lead),
            Path((d.company, binding_id)),
            json_body(json!({"expected_state_revision": 1})),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{activated}");
    assert_eq!(activated["active"], true);

    // 6. Admit an inbound email and wait for the production engine to finish the run.
    let ingested = d.ingest_customer_email("json-e2e-1").await;
    assert_eq!(ingested.intent_ids.len(), 1);

    d.run_until("JSON copied template run succeeds", async || {
        !d.succeeded_runs_for(binding_id).await.is_empty()
    })
    .await;

    let runs = d.succeeded_runs_for(binding_id).await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].1, ingested.intent_ids[0]);
    assert_eq!(d.answer_output_for(runs[0].0).await, Some(expected_reply));
    let admitted: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_message_intents WHERE company_id = $1 AND outcome = 'admitted'",
    )
    .bind(d.company)
    .fetch_one(d.persistence.pool())
    .await
    .unwrap();
    assert_eq!(admitted, 1);
    assert_eq!(d.llm.finish().await.unwrap(), 1);
}
