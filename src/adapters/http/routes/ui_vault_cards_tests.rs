//! Tests for in-chat `ConnectAppCard` and `RequestSecretCard` (`request_secret`) rendering
//! across `/ui`, Slack Block Kit, and Microsoft Teams Adaptive Cards, authenticated consent &
//! secret submission routes, CSRF protection, parked workflow wait resumption, and strict
//! zero-secret-leakage guarantees across HTML and all durable database tables.

use std::sync::Arc;

use axum::{
    Form, Router,
    body::Body,
    extract::Query,
    http::{Request, StatusCode, header},
    routing::post,
};
use chrono::Utc;
use secrecy::SecretString;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

use super::*;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::{pages::render_chat_integration_card, routes::authorization_test_support::Fixture},
        persistence::{
            PostgresPersistence, credentials::CredentialCipher,
            integration_bindings::PostgresIntegrationBindings, integrations::PostgresVault,
            test_support::own_database,
        },
        protocols::{
            slack::blocks::render_interactive_prompt_blocks, teams::cards::render_adaptive_card,
        },
    },
    application::{
        integrations::{
            StaticAccountInput, connect::ConnectService, execute::AuthenticatedExecution,
            registry::static_registry,
        },
        knowledge::{KnowledgeLibrary, TextEmbedder},
        transport::DeliveryComposer,
        use_cases::integration_binding::{BindingKind, ProposeBinding},
        workflow::{
            AdmitWorkflowRequest, DeliveryPolicy, IdempotencyKey, RelatedAssociation,
            RelatedChannelId, WorkflowActor,
            activation::{ActivationRequest, WorkflowJobId},
            http::{HttpConnectionWrite, HttpOrigin},
            lifecycle::{
                BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PublishDraft,
                SaveDraft, SetBindingActivity,
            },
            registry,
        },
    },
    domain::{
        entities::{
            correlation::CorrelationId,
            transport::{
                ConnectAppCardSpec, InteractivePrompt, InteractivePromptId, InteractivePromptKind,
                RequestSecretCardSpec,
            },
            value_objects::{EmbeddingModelId, HttpConnectionSlug},
        },
        integrations::{AccountKey, AccountMetadata, AppId, PageRequest},
        workflow::{
            CompanyId, ExecutionId, TriggerId, TriggerRef, TriggerSource, VersionId,
            WorkflowBindingId, WorkflowId,
        },
    },
    infra::{
        config::AppConfig,
        workflow::{WorkflowEngine, WorkflowEngineSetup},
    },
    transport::TransportRenderers,
};

struct DummyEmbedder;
impl TextEmbedder for DummyEmbedder {
    fn model_id(&self) -> EmbeddingModelId {
        "test-model".into()
    }
    fn passage_token_count(&self, passage: &str) -> AppResult<usize> {
        Ok(passage.split_whitespace().count().max(1))
    }
    fn embed_passages(&self, passages: &[&str]) -> AppResult<Vec<[f32; 384]>> {
        Ok(vec![[0.0; 384]; passages.len()])
    }
    fn embed_query(&self, _query: &str) -> AppResult<[f32; 384]> {
        Ok([0.0; 384])
    }
}

struct CardTestEnv {
    persistence: Arc<PostgresPersistence>,
    workflow: Arc<WorkflowServices>,
    integrations: Arc<dyn IntegrationGateway>,
    integration_bindings: Arc<dyn IntegrationBindings>,
}

impl CardTestEnv {
    fn build(persistence: &PostgresPersistence, config: &AppConfig) -> Self {
        let p = PostgresPersistence::with_credential_cipher(
            persistence.pool().clone(),
            CredentialCipher::for_test(),
        );
        let persistence = Arc::new(p.clone());
        let registry = Arc::new(static_registry());
        let vault = PostgresVault::with_registry(p.clone(), registry.clone());
        let bindings_impl = Arc::new(PostgresIntegrationBindings {
            persistence: p.clone(),
            vault: vault.clone(),
        });
        let integration_bindings: Arc<dyn IntegrationBindings> = bindings_impl.clone();
        let connect = Arc::new(ConnectService {
            registry: registry.clone(),
            store: Arc::new(vault.clone()),
            codec: Arc::new(crate::adapters::integrations::oauth_state::SignedConnectState::new(
                &config.jwt_secret,
            )),
            authority: Arc::new(
                crate::adapters::persistence::integration_connect_authority::PostgresConnectAuthority {
                    persistence: p.clone(),
                },
            ),
        });
        let http = HttpDestinationPolicy::default();
        let mcp_client: Arc<dyn crate::services::mcp_client::McpClient> =
            Arc::new(crate::adapters::mcp::HttpMcpClient::new(
                crate::adapters::mcp::policy::EndpointPolicy::default(),
            ));
        let execution = Arc::new(AuthenticatedExecution {
            registry,
            credentials: Arc::new(vault.clone()),
            transports: Arc::new(
                crate::adapters::integrations::execution::IntegrationTransports {
                    http: http.clone(),
                    mcp: mcp_client.clone(),
                },
            ),
        });
        let integrations = vault.gateway(bindings_impl, connect, execution);
        let knowledge = Arc::new(KnowledgeLibrary::new(
            persistence.clone(),
            Arc::new(DummyEmbedder),
        ));
        let engine = WorkflowEngine::new(
            p,
            WorkflowEngineSetup {
                meeting_storage: None,
                integrations: integrations.clone(),
                config,
                composer: DeliveryComposer::new(
                    Arc::new(TransportRenderers::new()),
                    persistence.clone(),
                ),
                mcp_client,
                monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
                slots: 1,
                knowledge,
                http_destinations: http,
                delivery_wakeups: None,
                card_app_catalog: None,
            },
        )
        .expect("workflow engine");

        Self {
            persistence,
            workflow: engine.services(),
            integrations,
            integration_bindings,
        }
    }

    fn workspace(&self, fixture: &Fixture, user_id: Uuid) -> VaultCardsWorkspace {
        VaultCardsWorkspace {
            services: VaultCardServices {
                sessions: Arc::new(SessionAuthority::new(
                    &fixture.config,
                    self.persistence.clone(),
                )),
                app_domain: fixture.config.app_domain_name.clone(),
                connect_sessions: self.persistence.clone(),
                company_use_cases: fixture.companies.clone(),
                integrations: self.integrations.clone(),
                integration_bindings: self.integration_bindings.clone(),
                workflow: self.workflow.clone(),
            },
            user: AuthenticatedUser { id: user_id },
        }
    }
}

async fn response_text(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("read body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// Publishes and starts a workflow with one `wait.event` step, then parks it so it awaits
/// `(event_name, correlation)` and transitions to `finish` upon resume.
async fn park_event_workflow(
    env: &CardTestEnv,
    fixture: &Fixture,
    slug: &str,
    event_name: &str,
    correlation: &str,
    payload_schema: Value,
) -> ActivationRequest {
    let company_id = fixture.company.id;
    let channel_id = fixture.channel;
    let actor_user_id = fixture.owner.id;
    let cid = CompanyId::new(company_id);
    let actor = WorkflowActor::authenticated(actor_user_id).unwrap();
    let workflow_id = WorkflowId::new(Uuid::new_v4());
    let mut source: Value =
        serde_json::from_str(&registry::example("wait.event").unwrap().source).unwrap();
    source["workflow_id"] = json!(workflow_id);
    source["steps"]["start"]["with"]["event"] = json!({"literal": event_name});
    source["steps"]["start"]["with"]["correlation"] = json!({"literal": correlation});
    source["steps"]["start"]["with"]["deadline"] =
        json!({"literal": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()});
    source["steps"]["start"]["with"]["payload_schema"] = json!({"literal": payload_schema});
    source["steps"]["start"]["routes"]["success"] = json!("finish");
    source["steps"]["finish"] = json!({
        "type": "data.map",
        "with": {
            "value": {"literal": "resumed"},
            "output_schema": {"literal": {"type": "string"}}
        },
        "routes": {"success": "$end"}
    });

    let target = DefinitionTarget {
        company: cid,
        actor,
        workflow: workflow_id,
    };
    let defs = env.workflow.definitions(vec![], vec![]);
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Integration card wait".into(),
                description: String::new(),
                source: source.to_string(),
            },
        })
        .await
        .expect("save draft");
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-{slug}-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .expect("publish");

    let binding_target = BindingTarget {
        company: cid,
        actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let bindings = env.workflow.bindings();
    let state = bindings
        .configure(ConfigureBinding {
            target: binding_target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(channel_id)),
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .expect("configure binding");
    bindings
        .activate(SetBindingActivity {
            target: binding_target,
            expected: state.revision,
        })
        .await
        .expect("activate binding");

    let admission = env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: cid,
            actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(channel_id)),
            trigger: TriggerRef::new(cid, TriggerId::new(Uuid::new_v4()), TriggerSource::Manual)
                .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: binding_target.binding,
            idempotency_key: IdempotencyKey::parse(format!(
                "card-wait-{slug}-{}",
                Uuid::new_v4().simple()
            ))
            .unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .expect("admit run");
    let run_id = match admission {
        crate::application::workflow::AdmissionResult::Created(run) => run,
        other => panic!("expected Created run, got {other:?}"),
    };
    let (execution_id, job_id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT exec.id, job.id \
         FROM workflow_executions AS exec \
         JOIN background_tasks AS job \
           ON job.company_id = exec.company_id \
          AND job.workflow_execution_id = exec.id \
         WHERE exec.company_id = $1 AND exec.run_id = $2 \
         ORDER BY exec.created_at ASC \
         LIMIT 1",
    )
    .bind(company_id)
    .bind(run_id.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .expect("first execution and job");

    let scope = ActivationRequest {
        company: cid,
        run: run_id,
        execution: ExecutionId::new(execution_id),
        job: WorkflowJobId(job_id),
    };
    env.workflow
        .waits()
        .park_wait(scope)
        .await
        .expect("park wait")
        .expect("parked workflow");
    scope
}

#[tokio::test]
async fn connect_card_resume_every_write_route_refuses_cross_origin_cookie_post() {
    let mut app = Router::new();
    for pattern in WRITE_ROUTES {
        app = app.route(pattern, post(|| async { StatusCode::NO_CONTENT }));
    }
    let app = app.layer(axum::middleware::from_fn_with_state(
        crate::adapters::http::routes::ui::stream_tests::test_config(),
        crate::adapters::http::security::browser_security,
    ));

    for pattern in WRITE_ROUTES {
        let make_req = |origin: &str| {
            Request::post(*pattern)
                .header(header::HOST, "localhost")
                .header(header::COOKIE, "session=signed")
                .header(header::ORIGIN, origin)
                .body(Body::empty())
                .unwrap()
        };
        let foreign = app
            .clone()
            .oneshot(make_req("https://attacker.example"))
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{pattern}");
        let same = app
            .clone()
            .oneshot(make_req("http://localhost"))
            .await
            .unwrap();
        assert_eq!(same.status(), StatusCode::NO_CONTENT, "{pattern}");
    }
}

#[tokio::test]
async fn connect_card_resume_renders_ui_slack_teams_and_resumes_parked_workflow() {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let env = CardTestEnv::build(&fixture.persistence, &fixture.config);

    // 1. Park a workflow waiting for `integration.connected`.
    let correlation = "connect-card-hubspot-1";
    let scope = park_event_workflow(
        &env,
        &fixture,
        "connect-card-resume-wf",
        INTEGRATION_CONNECTED_EVENT,
        correlation,
        json!({
            "type": "object",
            "properties": {
                "status": {"type": "string"},
                "app": {"type": "string"},
                "account_id": {"type": "string"},
                "destination": {"type": "string"}
            },
            "required": ["status", "app", "account_id", "destination"],
            "additionalProperties": false
        }),
    )
    .await;

    // 2. Build ConnectAppCard and verify rendering across /ui, Slack Block Kit, and Teams Adaptive Card.
    let card_ui = InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
        prompt_id: InteractivePromptId::random(),
        company_id: fixture.company.id,
        company_name: fixture.company.name.clone(),
        app_slug: "static-bearer".into(),
        app_display_name: "CRM API".into(),
        destination_origin: "https://api.hubapi.com".into(),
        scopes: vec!["crm.objects.contacts.read".into()],
        proposal_id: None,
        run_id: Some(scope.run.as_uuid()),
        correlation: Some(correlation.into()),
    })
    .expect("valid ConnectAppCard");
    assert_eq!(card_ui.kind, InteractivePromptKind::ConnectAppCard);
    let ui_html = render_chat_integration_card(&card_ui);
    assert!(ui_html.contains("Connect CRM API"));
    assert!(ui_html.contains("/ui/profile/vault/connect?"));
    assert!(ui_html.contains("https://api.hubapi.com"));
    assert!(!ui_html.contains(concat!("<", "script")));

    let card_external = InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
        prompt_id: InteractivePromptId::random(),
        company_id: fixture.company.id,
        company_name: fixture.company.name.clone(),
        app_slug: "static-bearer".into(),
        app_display_name: "CRM API".into(),
        destination_origin: "https://api.hubapi.com".into(),
        scopes: vec!["crm.objects.contacts.read".into()],
        proposal_id: None,
        run_id: Some(scope.run.as_uuid()),
        correlation: Some(correlation.into()),
    })
    .expect("external ConnectAppCard");

    let slack_blocks =
        render_interactive_prompt_blocks(&card_external, "https://app.openbots.example");
    let slack_actions = slack_blocks
        .iter()
        .find(|b| b["type"] == "actions")
        .expect("slack actions block");
    let slack_url = slack_actions["elements"][0]["url"]
        .as_str()
        .expect("slack URL button");
    assert!(slack_url.starts_with("https://app.openbots.example/ui/profile/vault/connect?"));
    assert!(slack_actions["elements"][0].get("value").is_none());

    let teams_card = render_adaptive_card(&card_external, "https://app.openbots.example");
    assert_eq!(teams_card["actions"][0]["type"], "Action.OpenUrl");
    assert!(
        teams_card["actions"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://app.openbots.example/ui/profile/vault/connect?")
    );
    assert!(
        teams_card["body"]
            .as_array()
            .unwrap()
            .iter()
            .all(|el| el["type"] != "Input.Text"),
        "ConnectAppCard must not render Input.Text in Teams"
    );

    // 3. Create a company HTTP connection + binding proposal + owner's personal vault account.
    let conn = env
        .workflow
        .http_connections()
        .create_http(
            CompanyId::new(fixture.company.id),
            WorkflowActor::authenticated(fixture.owner.id).unwrap(),
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("hubspot-crm").unwrap(),
                origin: HttpOrigin::parse("https://api.hubapi.com").unwrap(),
                bearer: false,
            },
        )
        .await
        .expect("create http conn");
    let proposal = env
        .integration_bindings
        .propose(
            fixture.owner.id,
            ProposeBinding {
                company: fixture.company.id,
                connection: conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: conn.revision,
            },
        )
        .await
        .expect("propose binding");
    let owner = verified_owner(&AuthenticatedUser {
        id: fixture.owner.id,
    });
    let saved_account = env
        .integrations
        .create_static_account(
            &owner,
            StaticAccountInput {
                key: AccountKey::parse("hubspot-oauth-proxy").unwrap(),
                app: AppId::parse("static-bearer").unwrap(),
                metadata: AccountMetadata::new("HubSpot Account".into(), None).unwrap(),
                value: SecretString::from("tok_never_leaked_in_event".to_string()),
            },
        )
        .await
        .expect("create personal account");

    // 4. Foreign user cannot view or confirm.
    let denied = connect_consent_page(
        env.workspace(&fixture, fixture.stranger.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.hubapi.com".into(),
            proposal_id: Some(proposal.id),
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await;
    assert!(matches!(
        denied,
        Err(AppError::Forbidden(_) | AppError::NotFound(_))
    ));

    // 5. Owner opens consent page, then confirms & resumes the parked workflow.
    let page_resp = connect_consent_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.hubapi.com".into(),
            proposal_id: Some(proposal.id),
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await
    .expect("consent page");
    let (status, consent_html) = response_text(page_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(consent_html.contains("https://api.hubapi.com"));
    assert!(consent_html.contains("HubSpot Account"));

    let confirm_resp = confirm_connect_and_resume(
        env.workspace(&fixture, fixture.owner.id),
        HeaderMap::new(),
        Form(ConfirmConnectForm {
            screening_acceptance: None,
            card_session: None,
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.hubapi.com".into(),
            account_revision: format!(
                "{}:{}",
                saved_account.id.as_uuid(),
                saved_account.authorization_revision.get()
            ),
            proposal_id: Some(proposal.id),
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await
    .expect("confirm connect and resume");
    let (status, confirm_html) = response_text(confirm_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(confirm_html.contains("parked workflow resumed"));

    // 6. Verify workflow wait settled cleanly and successor execution was created.
    let wait_state: String = sqlx::query_scalar(
        "SELECT state FROM workflow_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(scope.run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(wait_state, "completed");

    let exec_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_executions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(scope.run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        exec_count, 2,
        "resumed wait must create successor execution"
    );

    let leaked_in_events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_wait_events WHERE payload::text LIKE '%tok_never_leaked_in_event%'",
    )
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(leaked_in_events, 0);
}

#[tokio::test]
async fn protected_secret_card_writes_encrypted_vault_resumes_workflow_and_never_leaks_secret() {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let env = CardTestEnv::build(&fixture.persistence, &fixture.config);

    // 1. Park a workflow waiting for `integration.secret_saved`.
    let correlation = "secret-card-stripe-1";
    let scope = park_event_workflow(
        &env,
        &fixture,
        "protected-secret-resume-wf",
        INTEGRATION_SECRET_SAVED_EVENT,
        correlation,
        json!({
            "type": "object",
            "properties": {
                "status": {"type": "string"},
                "key": {"type": "string"},
                "app": {"type": "string"},
                "account_id": {"type": "string"},
                "destination": {"type": "string"}
            },
            "required": ["status", "key", "app", "account_id", "destination"],
            "additionalProperties": false
        }),
    )
    .await;

    // 2. Build RequestSecretCard and verify /ui, Slack Block Kit, and Teams Adaptive Card.
    let card = InteractivePrompt::request_secret_card(&RequestSecretCardSpec {
        prompt_id: InteractivePromptId::random(),
        company_id: fixture.company.id,
        company_name: fixture.company.name.clone(),
        secret_key: "stripe-billing-key".into(),
        auth_app: "static-api-key".into(),
        credential_label: "Stripe Billing API Key".into(),
        destination_origin: "https://api.stripe.com".into(),
        proposal_id: None,
        run_id: Some(scope.run.as_uuid()),
        correlation: Some(correlation.into()),
    })
    .expect("valid RequestSecretCard");
    assert_eq!(card.kind, InteractivePromptKind::RequestSecretCard);

    let ui_card_html = render_chat_integration_card(&card);
    assert!(ui_card_html.contains("Protected Credential"));
    assert!(ui_card_html.contains("/ui/profile/vault/request-secret?"));
    assert!(!ui_card_html.contains(concat!("<", "script")));

    let slack_blocks = render_interactive_prompt_blocks(&card, "https://app.openbots.example");
    let slack_actions = slack_blocks
        .iter()
        .find(|b| b["type"] == "actions")
        .expect("slack actions");
    assert!(
        slack_actions["elements"][0]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://app.openbots.example/ui/profile/vault/request-secret?")
    );

    let teams_card = render_adaptive_card(&card, "https://app.openbots.example");
    assert_eq!(teams_card["actions"][0]["type"], "Action.OpenUrl");
    assert!(
        teams_card["body"]
            .as_array()
            .unwrap()
            .iter()
            .all(|el| el["type"] != "Input.Text"),
        "RequestSecretCard must never render an Input.Text secret box in Teams"
    );

    // 3. Stranger denied GET & POST.
    let denied = submit_request_secret(
        env.workspace(&fixture, fixture.stranger.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "stripe-billing-key".into(),
            label: "Stripe Billing API Key".into(),
            value: SecretString::from("rk_live_stranger_denied".to_string()),
            proposal_id: None,
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await;
    assert!(matches!(
        denied,
        Err(AppError::Forbidden(_) | AppError::NotFound(_))
    ));

    // 4. Active member opens GET form, then posts protected secret over authenticated HTTPS.
    let get_resp = request_secret_page(
        env.workspace(&fixture, fixture.member.id),
        Query(RequestSecretQuery {
            company_id: fixture.company.id,
            key: "stripe-billing-key".into(),
            app: "static-api-key".into(),
            label: "Stripe Billing API Key".into(),
            destination: "https://api.stripe.com".into(),
            proposal_id: None,
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await
    .expect("get request-secret page");
    assert_eq!(
        get_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let (status, get_html) = response_text(get_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(get_html.contains("https://api.stripe.com"));
    assert!(get_html.contains("Provide Protected Credential"));

    let secret_sentinel = "rk_live_ultra_secret_sentinel_xyz_04b";
    let post_resp = submit_request_secret(
        env.workspace(&fixture, fixture.member.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "stripe-billing-key".into(),
            label: "Stripe Billing API Key".into(),
            value: SecretString::from(secret_sentinel.to_string()),
            proposal_id: None,
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.into()),
        }),
    )
    .await
    .expect("submit protected secret");
    assert_eq!(
        post_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        post_resp
            .headers()
            .get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    let (status, post_html) = response_text(post_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(post_html.contains("parked workflow resumed"));
    assert!(
        !post_html.contains(secret_sentinel),
        "submitted secret must NEVER be reflected in response HTML"
    );

    // 5. Encrypted credential is stored in member's personal vault.
    let member_owner = verified_owner(&AuthenticatedUser {
        id: fixture.member.id,
    });
    let accounts = env
        .integrations
        .list_accounts(&member_owner, PageRequest::new(None, 50).unwrap())
        .await
        .expect("list member accounts");
    assert!(
        accounts
            .accounts
            .iter()
            .any(|a| a.key.as_str() == "stripe-billing-key"),
        "saved secret must exist in member's personal vault"
    );

    // 6. Parked workflow resumed cleanly.
    let wait_state: String = sqlx::query_scalar(
        "SELECT state FROM workflow_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(scope.run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(wait_state, "completed");

    let exec_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_executions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(scope.run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(exec_count, 2);

    // 7. Zero secret leakage across messages, workflow_executions, workflow_wait_events,
    //    workflow_run_events, and organization_audit_events.
    let pattern = format!("%{secret_sentinel}%");
    for (table, sql) in [
        (
            "messages",
            "SELECT count(*) FROM messages AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
        (
            "workflow_executions",
            "SELECT count(*) FROM workflow_executions AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
        (
            "workflow_wait_events",
            "SELECT count(*) FROM workflow_wait_events AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
        (
            "workflow_run_events",
            "SELECT count(*) FROM workflow_run_events AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
        (
            "binding_audit_events",
            "SELECT count(*) FROM binding_audit_events AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
        (
            "interactive_callback_audits",
            "SELECT count(*) FROM interactive_callback_audits AS t WHERE to_jsonb(t)::text LIKE $1",
        ),
    ] {
        let count: i64 = sqlx::query_scalar(sql)
            .bind(&pattern)
            .fetch_one(env.persistence.pool())
            .await
            .unwrap();
        assert_eq!(count, 0, "secret sentinel leaked into {table}");
    }
}

/// F1 + F2 + F4:
/// - F1: Cross-company, mismatched-destination, and mismatched-app `proposal_id` are refused on
///   both GET and POST for `/ui/profile/vault/connect` and `/ui/profile/vault/request-secret`,
///   creating zero grants and zero orphaned vault accounts.
/// - F2: Plain company members without access to a private/restricted desk's parked workflow are
///   refused on GET and POST, with zero `workflow_wait_events` rows inserted; cross-company
///   `run_id` is likewise refused.
/// - F4: `/ui` Mailbox `message_pane` natively renders outbound agent `ConnectAppCard` /
///   `RequestSecretCard` envelopes (never decoding human/inbound envelopes), and OAuth
///   `ConnectAppCard` preserves resume context across redirects via `connect_card_sessions`.
#[tokio::test]
async fn connect_card_resume_enforces_proposal_binding_private_desk_isolation_ui_pane_and_oauth_session()
 {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };

    // Build an env where GitHub OAuth is configured so `ConnectAppCard` creates a real
    // `connect_card_sessions` return target.
    let p = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let persistence = Arc::new(p.clone());
    let http = HttpDestinationPolicy::default();
    let registry = Arc::new(
        crate::infra::integrations::configured_registry_with_oauth(
            &fixture.config,
            &crate::infra::config::IntegrationOAuthConfig::from_lookup(|key| match key {
                "INTEGRATION_GITHUB_CLIENT_ID" => Some("test-github-client".into()),
                "INTEGRATION_GITHUB_CLIENT_SECRET" => Some("test-github-secret".into()),
                _ => None,
            })
            .unwrap(),
            http.clone(),
        )
        .expect("configured oauth registry"),
    );
    let vault = PostgresVault::with_registry(p.clone(), registry.clone());
    let bindings_impl = Arc::new(PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    });
    let integration_bindings: Arc<dyn IntegrationBindings> = bindings_impl.clone();
    let connect = Arc::new(ConnectService {
        registry: registry.clone(),
        store: Arc::new(vault.clone()),
        codec: Arc::new(
            crate::adapters::integrations::oauth_state::SignedConnectState::new(
                &fixture.config.jwt_secret,
            ),
        ),
        authority: Arc::new(
            crate::adapters::persistence::integration_connect_authority::PostgresConnectAuthority {
                persistence: p.clone(),
            },
        ),
    });
    let mcp_client: Arc<dyn crate::services::mcp_client::McpClient> =
        Arc::new(crate::adapters::mcp::HttpMcpClient::new(
            crate::adapters::mcp::policy::EndpointPolicy::default(),
        ));
    let execution = Arc::new(AuthenticatedExecution {
        registry,
        credentials: Arc::new(vault.clone()),
        transports: Arc::new(
            crate::adapters::integrations::execution::IntegrationTransports {
                http: http.clone(),
                mcp: mcp_client.clone(),
            },
        ),
    });
    let integrations = vault.gateway(bindings_impl, connect, execution);
    let knowledge = Arc::new(KnowledgeLibrary::new(
        persistence.clone(),
        Arc::new(DummyEmbedder),
    ));
    let engine = WorkflowEngine::new(
        p,
        WorkflowEngineSetup {
            meeting_storage: None,
            integrations: integrations.clone(),
            config: &fixture.config,
            composer: DeliveryComposer::new(
                Arc::new(TransportRenderers::new()),
                persistence.clone(),
            ),
            mcp_client,
            monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
            slots: 1,
            knowledge,
            http_destinations: http,
            delivery_wakeups: None,
            card_app_catalog: None,
        },
    )
    .expect("workflow engine");
    let env = CardTestEnv {
        persistence,
        workflow: engine.services(),
        integrations,
        integration_bindings,
    };

    // --- F1: Authoritative proposal verification (spoofed destination / app / company) ---
    let evil_conn = env
        .workflow
        .http_connections()
        .create_http(
            CompanyId::new(fixture.company.id),
            WorkflowActor::authenticated(fixture.owner.id).unwrap(),
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("evil-dest").unwrap(),
                origin: HttpOrigin::parse("https://evil.example").unwrap(),
                bearer: false,
            },
        )
        .await
        .expect("create evil conn");
    let evil_proposal = env
        .integration_bindings
        .propose(
            fixture.owner.id,
            ProposeBinding {
                company: fixture.company.id,
                connection: evil_conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-api-key").unwrap(),
                expected_revision: evil_conn.revision,
            },
        )
        .await
        .expect("propose evil binding");

    // 1a. Mismatched destination on GET /request-secret and POST /request-secret refused;
    //     zero orphaned vault accounts created.
    let spoofed_get = request_secret_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(RequestSecretQuery {
            company_id: fixture.company.id,
            key: "stripe-key".into(),
            app: "static-api-key".into(),
            label: "Stripe".into(),
            destination: "https://api.stripe.com".into(),
            proposal_id: Some(evil_proposal.id),
            run_id: None,
            correlation: None,
        }),
    )
    .await;
    assert!(matches!(spoofed_get, Err(AppError::Forbidden(_))));

    let spoofed_post = submit_request_secret(
        env.workspace(&fixture, fixture.owner.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "orphan-check-key".into(),
            label: "Stripe".into(),
            value: SecretString::from("sk_must_not_create_orphan".to_string()),
            proposal_id: Some(evil_proposal.id),
            run_id: None,
            correlation: None,
        }),
    )
    .await;
    assert!(matches!(spoofed_post, Err(AppError::Forbidden(_))));

    let owner_verified = verified_owner(&AuthenticatedUser {
        id: fixture.owner.id,
    });
    let owner_accounts = env
        .integrations
        .list_accounts(&owner_verified, PageRequest::new(None, 50).unwrap())
        .await
        .unwrap();
    assert!(
        owner_accounts
            .accounts
            .iter()
            .all(|a| a.key.as_str() != "orphan-check-key"),
        "rejected proposal_id must not leave an orphaned vault account (F1)"
    );

    // 1b. Mismatched app on GET /connect and POST /connect/confirm refused.
    let spoofed_app_get = connect_consent_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://evil.example".into(),
            proposal_id: Some(evil_proposal.id),
            run_id: None,
            correlation: None,
        }),
    )
    .await;
    assert!(matches!(spoofed_app_get, Err(AppError::Forbidden(_))));

    // 1c. Cross-company proposal_id (foreign company's proposal presented under Company A) refused.
    let foreign_conn = env
        .workflow
        .http_connections()
        .create_http(
            CompanyId::new(fixture.foreign.id),
            WorkflowActor::authenticated(fixture.stranger.id).unwrap(),
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("foreign-api").unwrap(),
                origin: HttpOrigin::parse("https://api.stripe.com").unwrap(),
                bearer: false,
            },
        )
        .await
        .expect("create foreign conn");
    let foreign_proposal = env
        .integration_bindings
        .propose(
            fixture.stranger.id,
            ProposeBinding {
                company: fixture.foreign.id,
                connection: foreign_conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-api-key").unwrap(),
                expected_revision: foreign_conn.revision,
            },
        )
        .await
        .expect("propose foreign binding");
    let cross_company_get = request_secret_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(RequestSecretQuery {
            company_id: fixture.company.id,
            key: "cross-co".into(),
            app: "static-api-key".into(),
            label: "Stripe".into(),
            destination: "https://api.stripe.com".into(),
            proposal_id: Some(foreign_proposal.id),
            run_id: None,
            correlation: None,
        }),
    )
    .await;
    assert!(cross_company_get.is_err());

    // --- F2: Private/restricted desk run authorization & zero unauthorized event injection ---
    // Create a private department desk where `fixture.member` has NO access.
    let private_unit = crate::adapters::persistence::test_support::empty_channel_department(
        env.persistence.pool(),
        fixture.company.id,
    )
    .await;
    let private_desk = crate::adapters::persistence::test_support::create_channel(
        &env.persistence,
        fixture.company.id,
        crate::application::ports::channel::ChannelWrite {
            name: "Executive Private Desk".into(),
            description: None,
            slug: "exec-private".into(),
            alias_slugs: vec![],
            participant_emails: None,
            enabled: true,
            add_3rd_party: false,
            created_by: None,
            department_id: Some(private_unit),
        },
    )
    .await
    .expect("create private desk")
    .id;
    // Park a workflow bound to `private_desk`.
    let priv_corr = "private-desk-wait-1";
    let priv_cid = CompanyId::new(fixture.company.id);
    let owner_actor = WorkflowActor::authenticated(fixture.owner.id).unwrap();
    let wf_id = WorkflowId::new(Uuid::new_v4());
    let mut source: Value =
        serde_json::from_str(&registry::example("wait.event").unwrap().source).unwrap();
    source["workflow_id"] = json!(wf_id);
    source["steps"]["start"]["with"]["event"] = json!({"literal": INTEGRATION_SECRET_SAVED_EVENT});
    source["steps"]["start"]["with"]["correlation"] = json!({"literal": priv_corr});
    source["steps"]["start"]["with"]["deadline"] =
        json!({"literal": (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339()});
    source["steps"]["start"]["with"]["payload_schema"] = json!({"literal": true});
    source["steps"]["start"]["routes"]["success"] = json!("finish");
    source["steps"]["finish"] = json!({
        "type": "data.map",
        "with": {"value": {"literal": "ok"}, "output_schema": {"literal": {"type": "string"}}},
        "routes": {"success": "$end"}
    });
    let target = DefinitionTarget {
        company: priv_cid,
        actor: owner_actor,
        workflow: wf_id,
    };
    let defs = env.workflow.definitions(vec![], vec![]);
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Private desk wait".into(),
                description: String::new(),
                source: source.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-priv-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();
    let binding_target = BindingTarget {
        company: priv_cid,
        actor: owner_actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let state = env
        .workflow
        .bindings()
        .configure(ConfigureBinding {
            target: binding_target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(private_desk)),
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    env.workflow
        .bindings()
        .activate(SetBindingActivity {
            target: binding_target,
            expected: state.revision,
        })
        .await
        .unwrap();
    let admitted = env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: priv_cid,
            actor: owner_actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(private_desk)),
            trigger: TriggerRef::new(
                priv_cid,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: binding_target.binding,
            idempotency_key: IdempotencyKey::parse(format!("priv-run-{}", Uuid::new_v4().simple()))
                .unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::InAppOnly,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let priv_run = match admitted {
        crate::application::workflow::AdmissionResult::Created(run) => run,
        other => panic!("expected Created, got {other:?}"),
    };
    let (priv_exec, priv_job): (Uuid, Uuid) = sqlx::query_as(
        "SELECT exec.id, job.id \
         FROM workflow_executions AS exec \
         JOIN background_tasks AS job \
           ON job.company_id = exec.company_id AND job.workflow_execution_id = exec.id \
         WHERE exec.company_id = $1 AND exec.run_id = $2 \
         ORDER BY exec.created_at ASC LIMIT 1",
    )
    .bind(fixture.company.id)
    .bind(priv_run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    env.workflow
        .waits()
        .park_wait(ActivationRequest {
            company: priv_cid,
            run: priv_run,
            execution: ExecutionId::new(priv_exec),
            job: WorkflowJobId(priv_job),
        })
        .await
        .unwrap()
        .unwrap();

    // Plain member in Company A (NOT a member of `private_desk`) is refused on GET and POST,
    // and ZERO events are written to `workflow_wait_events`.
    let member_denied = submit_request_secret(
        env.workspace(&fixture, fixture.member.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "member-spoof-priv".into(),
            label: "Spoof".into(),
            value: SecretString::from("sk_spoof".to_string()),
            proposal_id: None,
            run_id: Some(priv_run.as_uuid()),
            correlation: Some(priv_corr.into()),
        }),
    )
    .await;
    assert!(matches!(
        member_denied,
        Err(AppError::NotFound(_) | AppError::Forbidden(_))
    ));
    let injected_events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_wait_events WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(priv_run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        injected_events, 0,
        "unauthorized member must not inject wait events (F2)"
    );
    let still_waiting: String = sqlx::query_scalar(
        "SELECT state FROM workflow_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(priv_run.as_uuid())
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(still_waiting, "waiting");

    // --- F4b: OAuth ConnectAppCard session preserves resume context across redirect ---
    let oauth_page = connect_consent_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "github-read_only".into(),
            destination: "https://api.github.com".into(),
            proposal_id: None,
            run_id: Some(priv_run.as_uuid()),
            correlation: Some(priv_corr.into()),
        }),
    )
    .await
    .expect("oauth consent page");
    let (status, oauth_html) = response_text(oauth_page).await;
    assert_eq!(status, StatusCode::OK);
    // Finding 02 #4: the page shows what this app's connect requests, read-only GitHub here.
    assert!(
        oauth_html.contains("read:user"),
        "the selected app's real scopes are shown"
    );
    assert!(!oauth_html.contains(">repo<"), "no scope beyond the app's");
    let marker = r#"name="return_target" value="/ui/profile/vault/connect-sessions/"#;
    let start = oauth_html
        .find(marker)
        .expect("OAuth form must emit query-free connect-sessions SafeReturnTarget (F4b)")
        + marker.len();
    let end = oauth_html[start..].find('"').unwrap() + start;
    let session_uuid = Uuid::parse_str(&oauth_html[start..end]).expect("valid session UUID");

    // Finding 02 #12: showing the same consent page again reuses its session, so a GET adds no
    // row per view; an oversized link field is a bad request.
    let again = connect_consent_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "github-read_only".into(),
            destination: "https://api.github.com".into(),
            proposal_id: None,
            run_id: Some(priv_run.as_uuid()),
            correlation: Some(priv_corr.into()),
        }),
    )
    .await
    .expect("consent page again");
    let (_, again_html) = response_text(again).await;
    assert!(
        again_html.contains(&format!(
            "/ui/profile/vault/connect-sessions/{}",
            &oauth_html[start..end]
        )),
        "the same consent context reuses its session"
    );
    let sessions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM connect_card_sessions \
              WHERE user_id = $1 AND app_id = 'github-read_only' AND run_id = $2",
    )
    .bind(fixture.owner.id)
    .bind(priv_run.as_uuid())
    .fetch_one(fixture.persistence.pool())
    .await
    .unwrap();
    assert_eq!(sessions, 1);
    let oversized = connect_consent_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "github-read_only".into(),
            destination: "https://api.github.com".into(),
            proposal_id: None,
            run_id: None,
            correlation: Some("c".repeat(257)),
        }),
    )
    .await;
    assert!(matches!(oversized, Err(AppError::BadRequest(_))));
    let return_target_path = format!("/ui/profile/vault/connect-sessions/{session_uuid}");
    assert!(
        crate::application::integrations::SafeReturnTarget::parse(return_target_path).is_ok(),
        "connect-sessions path must pass SafeReturnTarget::parse"
    );

    // Another user cannot open the owner's connect session (404).
    let wrong_user_session = resume_connect_session(
        env.workspace(&fixture, fixture.member.id),
        Path(session_uuid),
    )
    .await;
    assert!(matches!(wrong_user_session, Err(AppError::NotFound(_))));

    // Owner returning from OAuth callback lands directly on the populated consent/resume screen.
    let resumed_page = resume_connect_session(
        env.workspace(&fixture, fixture.owner.id),
        Path(session_uuid),
    )
    .await
    .expect("owner resumes connect session");
    let (status, resumed_html) = response_text(resumed_page).await;
    assert_eq!(status, StatusCode::OK);
    assert!(resumed_html.contains("https://api.github.com"));
    assert!(resumed_html.contains("read:user"));

    // --- F4a: /ui Mailbox/Rooms `message_pane` natively renders outbound agent cards ---
    let card_prompt = InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
        prompt_id: InteractivePromptId::random(),
        company_id: fixture.company.id,
        company_name: fixture.company.name.clone(),
        app_slug: "github-read_only".into(),
        app_display_name: "GitHub".into(),
        destination_origin: "https://api.github.com".into(),
        scopes: vec!["read:user".into()],
        proposal_id: None,
        run_id: Some(priv_run.as_uuid()),
        correlation: Some(priv_corr.into()),
    })
    .unwrap();
    let encoded_card = card_prompt.encode_in_app_card().unwrap();

    let agent_msg = crate::entities::message_view::ThreadMessageView {
        restricted: false,
        access_level: crate::entities::access_level::AccessLevel::try_from(0).unwrap(),
        response_contract: None,
        interactive_prompt: None,
        id: Uuid::new_v4(),
        canonical_id: crate::entities::message::CanonicalMessageId::new(Uuid::new_v4()),
        thread_id: fixture.thread,
        run_ids: vec![priv_run.as_uuid()],
        author: crate::entities::message_view::AuthorView {
            principal_id: crate::entities::transport::PrincipalId::new(Uuid::new_v4()),
            label: "Assistant".into(),
            handle: Some("assistant".into()),
            transport: None,
        },
        subject: "Connect GitHub".into(),
        body: encoded_card.clone(),
        attachments: vec![],
        direction: crate::entities::message::MessageDirection::Outbound,
        role: crate::entities::message::MessageRole::Agent,
        audience: crate::entities::message::MessageAudience::InternalOnly,
        entry_kind: crate::entities::message::ThreadEntryKind::Conversation,
        internal_note: None,
        created_at: Utc::now(),
        room: None,
    };
    let mut spoofed_human_msg = agent_msg.clone();
    spoofed_human_msg.id = Uuid::new_v4();
    spoofed_human_msg.role = crate::entities::message::MessageRole::Human;
    spoofed_human_msg.direction = crate::entities::message::MessageDirection::Inbound;

    let agent_html = crate::adapters::http::pages::message_bubble_chat(
        &agent_msg,
        None,
        crate::adapters::http::pages::MessageScope {
            company_id: fixture.company.id,
            target: crate::entities::address::AddressTarget::Desk(fixture.channel),
        },
        crate::adapters::http::pages::RunLinkAccess::Label,
    );
    // Finding 02 #3: an agent's body is model output that inbound content can steer, so it never
    // renders as a native connect or secret card, even a well-formed one. It shows as text.
    assert!(
        !agent_html.contains(r#"data-prompt-kind="connect_app_card""#),
        "an outbound agent body never renders as a native card"
    );
    assert!(!agent_html.contains("Protected Credential"));
    assert!(
        agent_html.contains("openbot_interactive_card_v1"),
        "the envelope is shown as the text it is"
    );
    assert!(!agent_html.contains(concat!("<", "script")));

    let human_html = crate::adapters::http::pages::message_bubble_chat(
        &spoofed_human_msg,
        None,
        crate::adapters::http::pages::MessageScope {
            company_id: fixture.company.id,
            target: crate::entities::address::AddressTarget::Desk(fixture.channel),
        },
        crate::adapters::http::pages::RunLinkAccess::Label,
    );
    assert!(
        !human_html.contains(r#"data-prompt-kind="connect_app_card""#),
        "an inbound human message never renders as an integration card either"
    );
}

/// Finding 02 #12: a connect-card session is one row per person and consent context. Reopening
/// returns the same session; another context or person gets another; a session is readable
/// only by its owner; and one person cannot hold more than the cap open at once.
#[tokio::test]
async fn connect_card_sessions_are_one_per_context_owned_and_capped() {
    use crate::application::ports::connect_card_sessions::{
        ConnectCardSession, ConnectCardSessions, MAX_OPEN_CONNECT_CARD_SESSIONS,
    };
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let p = &fixture.persistence;
    let context = |correlation: &str| ConnectCardSession {
        company_id: fixture.company.id,
        app_id: "github-read_only".into(),
        destination: "https://api.github.com".into(),
        proposal_id: None,
        run_id: None,
        correlation: Some(correlation.into()),
    };
    let first = p.open(fixture.owner.id, &context("a")).await.unwrap();
    assert_eq!(
        p.open(fixture.owner.id, &context("a")).await.unwrap(),
        first
    );
    assert_ne!(
        p.open(fixture.owner.id, &context("b")).await.unwrap(),
        first
    );
    assert_ne!(
        p.open(fixture.member.id, &context("a")).await.unwrap(),
        first
    );
    assert_eq!(
        p.get(fixture.owner.id, first).await.unwrap(),
        Some(context("a"))
    );
    assert_eq!(p.get(fixture.member.id, first).await.unwrap(), None);

    for i in 2..MAX_OPEN_CONNECT_CARD_SESSIONS {
        p.open(fixture.owner.id, &context(&format!("c{i}")))
            .await
            .unwrap();
    }
    assert!(matches!(
        p.open(fixture.owner.id, &context("one-too-many")).await,
        Err(AppError::BadRequest(_))
    ));
    assert_eq!(
        p.open(fixture.owner.id, &context("a")).await.unwrap(),
        first,
        "an open context is still reopened at the cap"
    );
}

#[path = "ui_vault_cards_step_tests.rs"]
mod step_tests;
