//! Phase 05 end-to-end, adversarial, concurrency, and Blueprint portability verification suite
//! for Plan 05 (`05-saas-integration-catalog/05-integration-verification-and-operations.md`).
use super::{
    execution::{Delivery, ScriptedTransport},
    *,
};
use crate::{
    adapters::{
        guarded_http::{self, HttpDestinationPolicy},
        integrations::{
            catalog::GuardedMcpDirectoryFetcher,
            gateways::ExternalConnectorGateway,
            oauth_engine::{OAuthClientCredentials, OAuthHttpClient, manifest_registration},
            spec_import::GuardedSpecFetcher,
        },
        persistence::{
            blueprint_apply::PostgresBlueprintApply,
            integrations::renewal_tests::server::{Reply, TokenServer},
            test_support::provisioning_templates,
            workflow::agent_publication::AgentPublicationDirectory,
        },
        workflow_http::HttpRuntime,
    },
    application::{
        blueprint::{
            BlueprintDeployment, export,
            operation::Origin as PlanOrigin,
            parse::{Encoding, parse as parse_blueprint},
            plan::{self, names as plan_names},
        },
        integrations::{
            catalog::{
                ExternalGatewayKind,
                mcp_directory::{McpDirectoryFetcher, validate_https_public_origin},
            },
            destinations::HttpMethodPolicy,
            execute::{AuthenticatedExecution, AuthenticatedTransports},
            manifests::{OAuthRefreshPolicy, builtin_manifest},
            private::{InjectionMethod, TypedInjection},
            registry::CodeOwnedRegistry,
            renewal::{CredentialResolver, ResolutionResult},
            spec_import::{
                GeneratedConnectionOperation, GeneratedOperationProtocol, SpecFormat,
                compile_operation_request, parse_spec,
            },
            unavailable::UnavailableIntegrations,
        },
        ports::{
            blueprint::{ApplyCommand, ApplyOrigin, BlueprintApply, BlueprintReads},
            thread::{MessageAuthorWrite, MessageWrite, ThreadPersistence},
        },
        services::test_support::{
            LlmTurn, SCRIPTED_MODEL, SCRIPTED_PROVIDER, register_scripted_agent_base_url,
            scripted_llm,
        },
        use_cases::{
            agent::{AgentPersistence, AgentWrite, SpamScanning},
            company::{CompanyModelConnectionWrite, CompanyPersistence, CompanyWrite},
        },
        workflow::{
            http::HttpConnectionOperations,
            polling::{PollPolicy, WorkflowPolling},
            reads::WorkflowReads,
            worker::WorkflowWorker,
        },
    },
    domain::{
        entities::{
            address::AddressTarget,
            department::DepartmentId,
            message::{MessageDirection, MessageRole},
            transport::{
                ConnectAppCardSpec, InteractivePrompt, InteractivePromptId, InteractivePromptKind,
                PrincipalId,
            },
            value_objects::HttpConnectionSlug,
        },
        integrations::*,
    },
    infra::workflow::WorkflowEngine,
};
use async_trait::async_trait;
use axum::{Router, body::Body, http::StatusCode, response::IntoResponse, routing::get};
use serde_json::{Value, json};
use std::io;
use std::sync::{Arc, Mutex};
use tokio::sync::{Barrier, Notify};
use tracing::instrument::WithSubscriber as _;

#[derive(Clone, Default)]
struct LogCapture(Arc<Mutex<Vec<u8>>>);

impl io::Write for LogCapture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl LogCapture {
    fn subscriber(&self) -> impl tracing::Subscriber + Send + Sync + 'static {
        let writer = self.clone();
        tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone())
            .finish()
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

async fn drive_run(f: &Fixture, engine: &WorkflowEngine, run: RunId) {
    let worker = WorkflowWorker {
        port: &f.persistence,
        handler: engine.handler(),
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: lease(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    for _ in 0..16 {
        let page = f.persistence.poll_work(None, 16).await.unwrap();
        let Some(candidate) = page.candidates.into_iter().find(|c| c.scope.run == run) else {
            return;
        };
        Box::pin(worker.process(candidate, &CancellationToken::new()))
            .await
            .unwrap();
    }
    panic!("workflow run {run:?} did not quiesce");
}

struct RecordingTransport {
    replies: Mutex<Vec<Value>>,
    recorded: Mutex<Vec<(String, String, String)>>,
}

impl RecordingTransport {
    fn new(replies: Vec<Value>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().rev().collect()),
            recorded: Mutex::new(Vec::new()),
        }
    }

    fn recorded(&self) -> Vec<(String, String, String)> {
        self.recorded.lock().unwrap().clone()
    }
}

struct RecordingCall {
    body: Value,
}

#[async_trait]
impl PreparedBusinessCall for RecordingCall {
    async fn call(&self) -> integration::IntegrationResult<ProviderData> {
        ProviderData::from_redacted(json!({
            "status": 200,
            "headers": {},
            "body": self.body,
        }))
    }

    async fn close(&self) -> integration::IntegrationResult<()> {
        Ok(())
    }
}

#[async_trait]
impl AuthenticatedTransports for RecordingTransport {
    fn mcp_destination(&self, _: &ApprovedDestination) -> integration::IntegrationResult<()> {
        Err(integration::IntegrationError::Denied)
    }

    async fn discover_mcp(
        &self,
        _: &OwnerDiscoveryContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn discovery::PreparedCatalog>> {
        Err(integration::IntegrationError::Denied.into())
    }

    async fn verify_google_spreadsheets(
        &self,
        _: &ApprovedDestination,
        _: &[integration::SpreadsheetId],
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Vec<integration::VerifiedSpreadsheet>> {
        Err(integration::IntegrationError::Denied.into())
    }

    fn http_url(&self, i: &AuthorizedInvocation) -> integration::IntegrationResult<url::Url> {
        let origin = HttpOrigin::parse(i.authorization.destination.as_str())
            .map_err(|_| integration::IntegrationError::Invalid)?;
        let request = HttpRequest::parse(i.arguments.value())
            .map_err(|_| integration::IntegrationError::Invalid)?;
        crate::adapters::guarded_http::request_url(&origin, &request)
            .map_err(|_| integration::IntegrationError::Invalid)
    }

    async fn prepare_http(
        &self,
        invocation: &AuthorizedInvocation,
        _: &ExecutionContext,
        injection: TypedInjection,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        let secret = secrecy::ExposeSecret::expose_secret(&injection.value);
        let header_val = match injection.method {
            InjectionMethod::Bearer => format!("Bearer {secret}"),
            InjectionMethod::ApiKeyHeader(name) => format!("{name}: {secret}"),
            InjectionMethod::Basic => format!("Basic {secret}"),
        };
        self.recorded.lock().unwrap().push((
            invocation.authorization.destination.as_str().to_string(),
            invocation.operation.as_str().to_string(),
            header_val,
        ));
        let body = self
            .replies
            .lock()
            .unwrap()
            .pop()
            .unwrap_or_else(|| json!({"ok": true}));
        Ok(Box::new(RecordingCall { body }))
    }

    async fn prepare_mcp(
        &self,
        _: &AuthorizedInvocation,
        _: &ExecutionContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        Err(integration::IntegrationError::Unavailable.into())
    }
}

fn oauth2_payload(
    client_id: &str,
    subject: &str,
    scopes: &[&str],
    access: &str,
    refresh: &str,
    expires_at: chrono::DateTime<Utc>,
) -> SecretString {
    SecretString::from(
        json!({
            "subject": subject,
            "client": client_id,
            "account_label": subject,
            "scopes": scopes,
            "access_token": access,
            "refresh_token": refresh,
            "expires_at": expires_at.to_rfc3339(),
            "generation": 1,
            "refresh_retry_at": null,
        })
        .to_string(),
    )
}

async fn setup_http_call(origin: &str, method: &str, path: &str) -> Setup {
    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let connection = Box::pin(configured(&fixture, origin, Entrance::Http)).await;
    let version = Box::pin(published_customized(
        &fixture,
        &connection,
        Entrance::Http,
        None,
        |source| {
            source["steps"]["start"]["with"]["method"] = json!({"literal": method});
            source["steps"]["start"]["with"]["path"] = json!({"literal": path});
            if let Some(map) = source["steps"]["start"]["with"].as_object_mut() {
                map.remove("body");
            }
        },
    ))
    .await;
    let target = Box::pin(bound(
        &fixture,
        &connection,
        version,
        Entrance::Http,
        RelatedAssociation::Company,
    ))
    .await;
    let claim = Box::pin(claimed(&fixture, target, RelatedAssociation::Company)).await;
    Setup {
        version,
        fixture,
        connection,
        claim,
        kind: WorkflowStepKind("http.request".into()),
    }
}

async fn claim_http_call_on(
    fixture: &Fixture,
    connection: &HttpConnection,
    method: &str,
    path: &str,
) -> ClaimedWorkflow {
    let p = &fixture.persistence;
    let mut source: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("http.request")
            .unwrap()
            .source,
    )
    .unwrap();
    source["steps"]["start"]["with"]["method"] = json!({"literal": method});
    source["steps"]["start"]["with"]["path"] = json!({"literal": path});
    if let Some(map) = source["steps"]["start"]["with"].as_object_mut() {
        map.remove("body");
    }
    let directory = http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: connection.id,
            operation: TypeName::parse("http.request").unwrap(),
            slot: Some(ResourceName::parse("service").unwrap()),
        }],
    };
    let workflow = WorkflowId::new(Uuid::new_v4());
    let version = VersionId::new(Uuid::new_v4());
    source["workflow_id"] = json!(workflow.as_uuid().to_string());
    let defs = DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let target = DefinitionTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        workflow,
    };
    let mut draft = fixture.save(None);
    draft.target = target;
    draft.content.source = source.to_string();
    let saved = defs.save(draft).await.unwrap();
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-http-{}", workflow.as_uuid().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();
    let btarget = Box::pin(bound(
        fixture,
        connection,
        version,
        Entrance::Http,
        RelatedAssociation::Company,
    ))
    .await;
    Box::pin(claimed_with_key(
        fixture,
        btarget,
        RelatedAssociation::Company,
        &format!("e2e-run-{}", Uuid::new_v4().simple()),
    ))
    .await
}

async fn publish_and_claim_named_openapi_step(
    fixture: &Fixture,
    connection: &HttpConnection,
    operation_slug: &str,
) -> ClaimedWorkflow {
    let p = &fixture.persistence;
    let mut src: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("http.request")
            .unwrap()
            .source,
    )
    .unwrap();
    src["steps"]["start"]["with"] = json!({
        "connection": {"literal": "service"},
        "operation": {"literal": operation_slug},
        "arguments": {"literal": {}},
    });
    let directory = http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: connection.id,
            operation: TypeName::parse(operation_slug).unwrap(),
            slot: Some(ResourceName::parse("service").unwrap()),
        }],
    };
    let workflow = WorkflowId::new(Uuid::new_v4());
    let version = VersionId::new(Uuid::new_v4());
    src["workflow_id"] = json!(workflow.as_uuid().to_string());
    let defs = DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let target = DefinitionTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        workflow,
    };
    let mut draft = fixture.save(None);
    draft.target = target;
    draft.content.source = src.to_string();
    let saved = defs.save(draft).await.unwrap();
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-oa-{}", workflow.as_uuid().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .unwrap();
    let btarget = Box::pin(bound(
        fixture,
        connection,
        version,
        Entrance::Http,
        RelatedAssociation::Company,
    ))
    .await;
    Box::pin(claimed_with_key(
        fixture,
        btarget,
        RelatedAssociation::Company,
        &format!("e2e-run-{}", Uuid::new_v4().simple()),
    ))
    .await
}

/// 05A.1 — Zero-trust non-leakage across HubSpot (OAuth), Stripe (API key), and an imported
/// OpenAPI tool: tokens, refresh tokens, and API keys are injected strictly at the HTTP egress
/// boundary and NEVER appear in workflow outputs, messages, audit tables, or Blueprint exports.
#[tokio::test]
async fn catalog_e2e_zero_trust_non_leakage_across_hubspot_stripe_and_openapi() {
    let hs_access = "hs_access_sentinel_05a_9911";
    let hs_refresh = "hs_refresh_sentinel_05a_2288";
    let stripe_key = "sk_live_stripe_sentinel_05a_7733";
    let openapi_bearer = "oa_bearer_sentinel_05a_4455";

    let setup = Box::pin(setup_http_call(
        "https://api.hubapi.com",
        "GET",
        "/crm/v3/objects/contacts",
    ))
    .await;
    let p = &setup.fixture.persistence;
    let company = setup.fixture.target.company;
    let actor = setup.fixture.target.actor;
    let user = actor.user_id();

    let server = TokenServer::new().await;
    let hubspot = builtin_manifest("hubspot").expect("hubspot manifest");
    let stripe = builtin_manifest("stripe").expect("stripe manifest");
    let mut registry = crate::application::integrations::registry::static_registry();
    let hs_entry = manifest_registration(
        &hubspot,
        Some(OAuthClientCredentials {
            client_id: ExternalSubject::parse("hs-e2e-client").unwrap(),
            client_secret: SecretString::from("hs-e2e-secret"),
            redirect_url: url::Url::parse("http://localhost/auth/integrations/hubspot/callback")
                .unwrap(),
        }),
        Arc::new(OAuthHttpClient::scripted(
            server.url.clone(),
            Some(server.url.replace("/token", "/identity")),
        )),
    )
    .unwrap();
    registry.register_with_manifest(hs_entry, hubspot).unwrap();
    let stripe_entry = manifest_registration(
        &stripe,
        None,
        Arc::new(OAuthHttpClient::scripted(server.url.clone(), None)),
    )
    .unwrap();
    registry
        .register_with_manifest(stripe_entry, stripe)
        .unwrap();
    let registry = Arc::new(registry);
    let vault = PostgresVault::with_registry(p.clone(), registry.clone());

    // 1. HubSpot OAuth account + company grant.
    let hs_reg = registry.get(&AppId::parse("hubspot").unwrap()).unwrap();
    let hs_payload = oauth2_payload(
        "hs-e2e-client",
        "portal-05a1",
        &[
            "crm.objects.contacts.read",
            "crm.objects.companies.read",
            "crm.objects.deals.read",
            "crm.objects.contacts.write",
            "crm.objects.deals.write",
        ],
        hs_access,
        hs_refresh,
        Utc::now() + ChronoDuration::minutes(30),
    );
    let hs_account = vault
        .create(
            &owner_for_user(user),
            AccountWrite {
                key: AccountKey::parse("hubspot-e2e").unwrap(),
                provider: hs_reg.provider.id.clone(),
                config: hs_reg.config.id.clone(),
                method: hs_reg.provider.method,
                schema: hs_reg.provider.schema.clone(),
                identity: hs_reg.adapter.validate(&hs_payload).unwrap(),
                metadata: AccountMetadata::new("HubSpot E2E".into(), None).unwrap(),
                payload: hs_payload,
            },
        )
        .await
        .unwrap();
    let bindings = PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    };
    let hs_proposal = bindings
        .propose(
            user,
            ProposeBinding {
                company: company.as_uuid(),
                connection: setup.connection.id,
                kind: BindingKind::Http,
                app: AppId::parse("hubspot").unwrap(),
                expected_revision: setup.connection.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner(user),
            hs_proposal.id,
            hs_account.id,
            hs_account.authorization_revision,
        )
        .await
        .unwrap();

    // 2. Stripe static API-key connection + grant.
    let stripe_conn = Box::pin(configured(
        &setup.fixture,
        "https://api.stripe.com",
        Entrance::Http,
    ))
    .await;
    let stripe_reg = registry.get(&AppId::parse("stripe").unwrap()).unwrap();
    let stripe_account = vault
        .create(
            &owner_for_user(user),
            AccountWrite {
                key: AccountKey::parse("stripe-e2e").unwrap(),
                provider: stripe_reg.provider.id.clone(),
                config: stripe_reg.config.id.clone(),
                method: stripe_reg.provider.method,
                schema: stripe_reg.provider.schema.clone(),
                identity: None,
                metadata: AccountMetadata::new("Stripe E2E".into(), None).unwrap(),
                payload: SecretString::from(stripe_key.to_owned()),
            },
        )
        .await
        .unwrap();
    let stripe_proposal = bindings
        .propose(
            user,
            ProposeBinding {
                company: company.as_uuid(),
                connection: stripe_conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("stripe").unwrap(),
                expected_revision: stripe_conn.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner(user),
            stripe_proposal.id,
            stripe_account.id,
            stripe_account.authorization_revision,
        )
        .await
        .unwrap();

    // 3. Imported OpenAPI tool on a vault-backed HTTP connection.
    let openapi_conn = p
        .create_http(
            company,
            actor,
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("invoices-api").unwrap(),
                origin: HttpOrigin::parse("https://api.invoices.example").unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let spec_yaml = r#"openapi: 3.1.0
info:
  title: Invoices API
  version: "1.0.0"
servers:
  - url: https://api.invoices.example
paths:
  /v1/invoices:
    get:
      operationId: list_invoices
      summary: List invoices
      responses:
        "200":
          description: ok
"#;
    let preview = parse_spec(
        spec_yaml.as_bytes(),
        Some(SpecFormat::OpenApiYaml),
        "https://api.invoices.example",
        None,
    )
    .expect("parse invoices openapi");
    let openapi_conn = p
        .import_spec_operations(
            company,
            actor,
            openapi_conn.id,
            openapi_conn.revision,
            &preview.operations,
        )
        .await
        .expect("import openapi operations");
    let oa_account = vault
        .create(&owner_for_user(user), write("openapi-e2e", openapi_bearer))
        .await
        .unwrap();
    let oa_proposal = bindings
        .propose(
            user,
            ProposeBinding {
                company: company.as_uuid(),
                connection: openapi_conn.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: openapi_conn.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner(user),
            oa_proposal.id,
            oa_account.id,
            oa_account.authorization_revision,
        )
        .await
        .unwrap();

    // Execute all three calls + an end-to-end HubSpot->Agent->Thread-Message workflow while
    // capturing structured tracing audit logs (`credential.used`, `tool.call`).
    let transport = Arc::new(RecordingTransport::new(vec![
        json!({"results": [{"id": "hs-contact-1"}]}),
        json!({"data": [{"id": "cus_123"}]}),
        json!({"invoices": [{"id": "inv_456"}]}),
    ]));
    let exec_gateway = Arc::new(AuthenticatedExecution {
        registry: registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport.clone(),
    });
    let gateway = vault.gateway(
        Arc::new(PostgresIntegrationBindings {
            persistence: p.clone(),
            vault: vault.clone(),
        }),
        Arc::new(UnavailableIntegrations),
        exec_gateway.clone(),
    );
    let runtime = HttpRuntime::with_integrations(
        p.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway,
    );

    // Seed a scripted LLM model connection + published agent for the HubSpot -> Agent workflow.
    CompanyPersistence::replace_model_connections_for_user(
        p,
        user,
        company.as_uuid(),
        vec![CompanyModelConnectionWrite {
            provider: SCRIPTED_PROVIDER.into(),
            api_key: Some("scripted-key".into()),
            models: vec![SCRIPTED_MODEL.into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    let agent = AgentPersistence::create(
        p,
        company.as_uuid(),
        AgentWrite {
            name: "CRM Summarizer".into(),
            slug: "crm-summarizer".into(),
            provider: Some(SCRIPTED_PROVIDER.into()),
            model: Some(SCRIPTED_MODEL.into()),
            system_prompt: Some("Summarize the HubSpot CRM contact for the team.".into()),
            tool_bindings: Some(vec![]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    setup.fixture.publish_agent(agent.id).await;
    let mut llm = scripted_llm(vec![LlmTurn::text("\"Summary for hs-contact-1\"")]).await;
    register_scripted_agent_base_url(agent.id, &llm.base_url);

    // Cancel the initial single-step HubSpot claim from setup_http_call so the HubSpot->Agent
    // workflow runs cleanly through WorkflowEngine.
    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(setup.claim.fence.scope.run.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();

    // Publish 2-step workflow: HubSpot OAuth `http.request` -> `agent.run`.
    let e2e_wf = WorkflowId::new(Uuid::new_v4());
    let e2e_ver = VersionId::new(Uuid::new_v4());
    let e2e_source = json!({
        "format_version": 1,
        "workflow_id": e2e_wf.as_uuid().to_string(),
        "input_schema": {"type": "object", "additionalProperties": false},
        "parameter_schema": {"type": "object", "additionalProperties": false},
        "output_schema": true,
        "resources": [{"slot": "service", "kind": "http"}],
        "limits": {"max_steps": 10, "max_context_bytes": 65536},
        "entry": "fetch",
        "steps": {
            "fetch": {
                "type": "http.request",
                "with": {
                    "connection": {"literal": "service"},
                    "method": {"literal": "GET"},
                    "path": {"literal": "/crm/v3/objects/contacts"}
                },
                "routes": {"success": "summarize"}
            },
            "summarize": {
                "type": "agent.run",
                "with": {
                    "agent": {"literal": "crm-summarizer"},
                    "context": {
                        "object": {
                            "contacts": {"ref": "/steps/fetch/output"},
                            "task": {"literal": "Summarize the HubSpot contact record."}
                        }
                    },
                    "output_schema": {
                        "literal": {"type": "string", "minLength": 1, "maxLength": 500}
                    }
                },
                "routes": {"success": "$end"}
            }
        }
    });
    let hs_defs = DefinitionService::new(
        Preflight,
        p.clone(),
        WorkflowSourceDecoder,
        AgentPublicationDirectory {
            persistence: p.clone(),
            inner: http::HttpPublicationDirectory {
                persistence: p.clone(),
                selections: vec![http::HttpPublicationSelection {
                    connection: setup.connection.id,
                    slot: Some(ResourceName::parse("service").unwrap()),
                    operation: TypeName::parse("http.request").unwrap(),
                }],
            },
        },
    );
    let hs_def_target = DefinitionTarget {
        company,
        actor,
        workflow: e2e_wf,
    };
    let mut hs_draft = setup.fixture.save(None);
    hs_draft.target = hs_def_target;
    hs_draft.content.source = e2e_source.to_string();
    let hs_saved = hs_defs.save(hs_draft).await.unwrap();
    hs_defs
        .publish(PublishDraft {
            target: hs_def_target,
            expected: hs_saved.revision(),
            version: e2e_ver,
            key: IdempotencyKey::parse(format!("pub-hs-agent-{}", e2e_wf.as_uuid().simple()))
                .unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let hs_binding = Box::pin(bound(
        &setup.fixture,
        &setup.connection,
        e2e_ver,
        Entrance::Http,
        RelatedAssociation::Company,
    ))
    .await;
    let hs_run = match WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: company,
            actor,
            association: RelatedAssociation::Company,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: crate::domain::entities::correlation::CorrelationId::new(),
            binding_id: hs_binding.binding,
            idempotency_key: IdempotencyKey::parse(format!(
                "hs-agent-run-{}",
                Uuid::new_v4().simple()
            ))
            .unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap()
    {
        AdmissionResult::Created(run) => run,
        other => panic!("expected Created run, got {other:?}"),
    };

    let engine = WorkflowEngine::for_tests_with_integrations(p.clone(), exec_gateway);
    let log_capture = LogCapture::default();

    // Run Call 1 (HubSpot OAuth -> Agent), Call 2 (Stripe API key), and Call 3 (OpenAPI tool)
    // under the scoped tracing subscriber so all `credential.used` / `tool.call` logs are captured.
    let (stripe_output_json, oa_output_json) = async {
        // Call 1: HubSpot OAuth -> Agent prompt execution via WorkflowEngine
        Box::pin(drive_run(&setup.fixture, &engine, hs_run)).await;

        // Call 2: Stripe static API key
        let stripe_claim = Box::pin(claim_http_call_on(
            &setup.fixture,
            &stripe_conn,
            "GET",
            "/v1/customers",
        ))
        .await;
        let stripe_outcome = Box::pin(runtime.run(&setup.kind, &stripe_claim)).await;
        let stripe_out = match stripe_outcome {
            WorkflowHandlerOutcome::Completed(Ok(out)) => serde_json::to_string(&out).unwrap(),
            other => panic!("stripe run failed: {other:?}"),
        };
        assert!(
            stripe_out.contains("cus_123"),
            "stripe output should carry business body: {stripe_out}"
        );
        sqlx::query(
            "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(company.as_uuid())
        .bind(stripe_claim.fence.scope.run.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();

        // Call 3: Imported OpenAPI tool (`list_invoices`)
        let oa_claim = Box::pin(publish_and_claim_named_openapi_step(
            &setup.fixture,
            &openapi_conn,
            "list_invoices",
        ))
        .await;
        let oa_outcome = Box::pin(runtime.run(&setup.kind, &oa_claim)).await;
        let oa_out = match oa_outcome {
            WorkflowHandlerOutcome::Completed(Ok(out)) => serde_json::to_string(&out).unwrap(),
            other => panic!("openapi run failed: {other:?}"),
        };
        assert!(
            oa_out.contains("inv_456"),
            "openapi output should carry business body: {oa_out}"
        );

        (stripe_out, oa_out)
    }
    .with_subscriber(log_capture.subscriber())
    .await;

    // Inspect the completed HubSpot -> Agent workflow detail, committed step outputs, and LLM prompt.
    let hs_detail = p
        .run_detail(company, hs_run)
        .await
        .unwrap()
        .expect("hubspot->agent run detail");
    assert_eq!(hs_detail.summary.state, "succeeded");
    let hs_detail_json = format!("{hs_detail:?}");
    let hs_step_outputs: Vec<(String, Value)> = sqlx::query_as(
        "SELECT step_id, committed_output FROM workflow_executions \
         WHERE company_id = $1 AND run_id = $2 ORDER BY activation",
    )
    .bind(company.as_uuid())
    .bind(hs_run.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    let hs_outputs_json = serde_json::to_string(&hs_step_outputs).unwrap();
    assert!(
        hs_outputs_json.contains("hs-contact-1")
            && hs_outputs_json.contains("Summary for hs-contact-1"),
        "committed workflow step outputs should contain business data and agent summary: {hs_outputs_json}"
    );
    let agent_summary = hs_step_outputs
        .iter()
        .find(|(step, _)| step == "summarize")
        .and_then(|(_, output)| output.as_str())
        .expect("summarize step committed string output")
        .to_owned();
    let llm_requests = llm.observed();
    assert_eq!(llm_requests.len(), 1, "agent must invoke LLM once");
    let llm_prompt_json = serde_json::to_string(&llm_requests[0]).unwrap();
    assert!(
        llm_prompt_json.contains("hs-contact-1"),
        "agent prompt must receive HubSpot business data: {llm_prompt_json}"
    );
    assert_eq!(llm.finish().await.unwrap(), 1);

    // Post the agent's committed summary into a real thread message so `messages` is non-vacuous.
    let desk = crate::adapters::persistence::test_support::create_channel(
        p,
        company.as_uuid(),
        crate::application::ports::channel::ChannelWrite {
            name: "CRM Summary Desk".into(),
            slug: "crm-summary".into(),
            ..crate::application::ports::channel::ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let thread = p
        .create_thread(
            company.as_uuid(),
            AddressTarget::Desk(desk.id),
            "HubSpot CRM Summary",
            &[],
        )
        .await
        .unwrap();
    let author_principal = PrincipalId::new(setup.fixture.principal(user).await);
    let posted_message = p
        .create_message(&MessageWrite::internal(
            thread.id,
            MessageAuthorWrite::Principal(author_principal),
            "HubSpot CRM Summary",
            &agent_summary,
            MessageDirection::Outbound,
            MessageRole::Agent,
            crate::domain::entities::correlation::CorrelationId::new(),
        ))
        .await
        .unwrap();
    assert!(
        posted_message
            .clean_text_body
            .contains("Summary for hs-contact-1"),
        "posted thread message should carry agent summary: {}",
        posted_message.clean_text_body
    );

    // Verify exact credentials were injected strictly at the transport boundary.
    let recorded = transport.recorded();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].2, format!("Bearer {hs_access}"));
    assert_eq!(recorded[1].2, format!("Bearer {stripe_key}"));
    assert_eq!(recorded[2].2, format!("Bearer {openapi_bearer}"));

    // Verify structured tracing audit logs were emitted (`credential.used`, `tool.call`) with zero secrets.
    let audit_log_text = log_capture.text();
    assert!(
        audit_log_text.contains("credential.used") && audit_log_text.contains("tool.call"),
        "expected credential.used and tool.call tracing audit events, got:\n{audit_log_text}"
    );

    // Export company Blueprint and assert zero credentials appear in the YAML.
    let root_unit = DepartmentId::new(p.test_root_unit(company.as_uuid()).await);
    let templates = provisioning_templates();
    let deployment: BlueprintDeployment = templates.blueprint();
    let state = p
        .unit_state(company, root_unit, &deployment.catalogue)
        .await
        .expect("load root unit state");
    let exported_doc = export::export(&state).expect("export blueprint");
    let exported_yaml =
        String::from_utf8(export::encode(&exported_doc, Encoding::Yaml).expect("encode yaml"))
            .unwrap();

    // Company-scoped non-vacuity guards: prove this test actually populated messages, workflow
    // runs/executions/intents/dispatches/receipts, and run events before scanning for leaks.
    for (table, sql) in [
        (
            "messages",
            "SELECT count(*) FROM messages WHERE company_id = $1",
        ),
        (
            "workflow_runs",
            "SELECT count(*) FROM workflow_runs WHERE company_id = $1",
        ),
        (
            "workflow_executions",
            "SELECT count(*) FROM workflow_executions WHERE company_id = $1",
        ),
        (
            "workflow_action_intents",
            "SELECT count(*) FROM workflow_action_intents WHERE company_id = $1",
        ),
        (
            "workflow_action_dispatches",
            "SELECT count(*) FROM workflow_action_dispatches WHERE company_id = $1",
        ),
        (
            "workflow_action_receipts",
            "SELECT count(*) FROM workflow_action_receipts WHERE company_id = $1",
        ),
        (
            "workflow_run_events",
            "SELECT count(*) FROM workflow_run_events WHERE company_id = $1",
        ),
    ] {
        let total: i64 = sqlx::query_scalar(sql)
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
        assert!(
            total > 0,
            "expected non-zero rows in {table} for company before sentinel scan"
        );
    }

    let sentinels = [hs_access, hs_refresh, stripe_key, openapi_bearer];
    for secret in sentinels {
        assert!(
            !llm_prompt_json.contains(secret),
            "LLM prompt leaked secret {secret}"
        );
        assert!(
            !hs_detail_json.contains(secret) && !hs_outputs_json.contains(secret),
            "HubSpot->Agent workflow detail/outputs leaked secret {secret}"
        );
        assert!(
            !stripe_output_json.contains(secret),
            "Stripe step output leaked secret {secret}"
        );
        assert!(
            !oa_output_json.contains(secret),
            "OpenAPI step output leaked secret {secret}"
        );
        assert!(
            !audit_log_text.contains(secret),
            "tracing audit log leaked secret {secret}"
        );
        assert!(
            !exported_yaml.contains(secret),
            "Blueprint export leaked secret {secret}"
        );
        let pattern = format!("%{secret}%");
        for (table, sql) in [
            (
                "messages",
                "SELECT count(*) FROM messages AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_runs",
                "SELECT count(*) FROM workflow_runs AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_action_intents",
                "SELECT count(*) FROM workflow_action_intents AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_executions",
                "SELECT count(*) FROM workflow_executions AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_action_dispatches",
                "SELECT count(*) FROM workflow_action_dispatches AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_action_receipts",
                "SELECT count(*) FROM workflow_action_receipts AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_run_events",
                "SELECT count(*) FROM workflow_run_events AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "workflow_wait_events",
                "SELECT count(*) FROM workflow_wait_events AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
            (
                "binding_audit_events",
                "SELECT count(*) FROM binding_audit_events AS t WHERE to_jsonb(t)::text LIKE $1",
            ),
        ] {
            let count: i64 = sqlx::query_scalar(sql)
                .bind(&pattern)
                .fetch_one(p.pool())
                .await
                .unwrap();
            assert_eq!(count, 0, "secret sentinel leaked into {table}");
        }
    }
}

/// 05A.2 — Hostile OpenAPI specs & SSRF attacks fail closed with bounded CPU/memory:
/// cyclic `$ref`, YAML anchor/alias bomb, header injection, cross-origin `servers`,
/// private/metadata IP URLs, 302 redirect to metadata IP, and >2 MiB streaming payload.
#[tokio::test]
async fn catalog_e2e_hostile_openapi_and_ssrf_fail_closed_bounded() {
    // 1. Cyclic `$ref` loop.
    let cyclic_ref = json!({
        "openapi": "3.1.0",
        "info": {"title": "Cyclic", "version": "1.0"},
        "servers": [{"url": "https://api.safe.example"}],
        "components": {
            "schemas": {
                "NodeA": {"$ref": "#/components/schemas/NodeB"},
                "NodeB": {"$ref": "#/components/schemas/NodeA"}
            }
        },
        "paths": {
            "/v1/items": {
                "post": {
                    "operationId": "create_item",
                    "requestBody": {
                        "content": {
                            "application/json": {
                                "schema": {"$ref": "#/components/schemas/NodeA"}
                            }
                        }
                    },
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    });
    assert!(
        parse_spec(
            cyclic_ref.to_string().as_bytes(),
            Some(SpecFormat::OpenApiJson),
            "https://api.safe.example",
            None,
        )
        .is_err(),
        "cyclic $ref must fail closed"
    );

    // 2. YAML billion-laughs anchor/alias bomb.
    let yaml_bomb = r#"openapi: 3.1.0
info:
  title: Bomb
  version: "1.0"
x-a: &a ["lol", "lol", "lol", "lol", "lol", "lol", "lol", "lol"]
x-b: &b [*a, *a, *a, *a, *a, *a, *a, *a]
x-c: &c [*b, *b, *b, *b, *b, *b, *b, *b]
x-d: &d [*c, *c, *c, *c, *c, *c, *c, *c]
paths: {}
"#;
    assert!(
        parse_spec(
            yaml_bomb.as_bytes(),
            Some(SpecFormat::OpenApiYaml),
            "https://api.safe.example",
            None,
        )
        .is_err(),
        "YAML alias bomb must fail closed"
    );

    // 3. Header injection (`Authorization`, `Cookie`, `X-Api-Key`):
    //    `parse_spec` excludes non-allowlisted headers from compiled operations and
    //    `compile_operation_request` fails closed when a caller attempts to smuggle them.
    for forbidden_header in ["Authorization", "Cookie", "X-Api-Key"] {
        let header_inject = json!({
            "openapi": "3.1.0",
            "info": {"title": "HeaderInject", "version": "1.0"},
            "servers": [{"url": "https://api.safe.example"}],
            "paths": {
                "/v1/items": {
                    "get": {
                        "operationId": "get_items",
                        "parameters": [{
                            "name": forbidden_header,
                            "in": "header",
                            "schema": {"type": "string"}
                        }],
                        "responses": {"200": {"description": "ok"}}
                    }
                }
            }
        });
        let parsed = parse_spec(
            header_inject.to_string().as_bytes(),
            Some(SpecFormat::OpenApiJson),
            "https://api.safe.example",
            None,
        )
        .expect("spec with auth header parameter parses with forbidden header stripped");
        assert_eq!(parsed.operations.len(), 1);
        let op = &parsed.operations[0];
        match &op.protocol {
            GeneratedOperationProtocol::Rest { header_params, .. } => assert!(
                header_params.is_empty(),
                "forbidden header {forbidden_header} must be stripped from header_params"
            ),
            other => panic!("expected Rest protocol, got {other:?}"),
        }
        assert!(
            op.input_schema["properties"]
                .as_object()
                .map(|m| !m.contains_key(forbidden_header))
                .unwrap_or(true),
            "forbidden header {forbidden_header} must not appear in input_schema"
        );
        assert!(
            compile_operation_request(op, &json!({ forbidden_header: "Bearer evil" })).is_err(),
            "smuggling {forbidden_header} at call time must fail closed"
        );
    }

    // 4. Cross-origin `servers` entry when pinned to `https://api.safe.example`.
    let cross_origin = json!({
        "openapi": "3.1.0",
        "info": {"title": "CrossOrigin", "version": "1.0"},
        "servers": [{"url": "https://evil.attacker.example"}],
        "paths": {
            "/v1/items": {
                "get": {
                    "operationId": "get_items",
                    "responses": {"200": {"description": "ok"}}
                }
            }
        }
    });
    assert!(
        parse_spec(
            cross_origin.to_string().as_bytes(),
            Some(SpecFormat::OpenApiJson),
            "https://api.safe.example",
            None,
        )
        .is_err(),
        "cross-origin servers entry must fail closed"
    );

    // 5. Private/loopback/metadata IP URLs refused by GuardedSpecFetcher.
    let prod_fetcher = GuardedSpecFetcher::new(HttpDestinationPolicy::default());
    for blocked_url in [
        "https://127.0.0.1/openapi.json",
        "https://10.0.0.5/openapi.json",
        "https://169.254.169.254/latest/meta-data",
        "http://api.safe.example/openapi.json",
    ] {
        assert!(
            prod_fetcher.fetch_bytes(blocked_url).await.is_err(),
            "SSRF URL {blocked_url} must be refused"
        );
    }

    // 6. Local server returning 302 redirect to metadata IP AND oversized >2 MiB streaming body.
    let app = Router::new()
        .route(
            "/redirect-metadata",
            get(|| async {
                (
                    StatusCode::FOUND,
                    [("location", "http://169.254.169.254/latest/meta-data")],
                    "",
                )
                    .into_response()
            }),
        )
        .route(
            "/oversized-stream",
            get(|| async {
                let chunk = axum::body::Bytes::from(vec![b'x'; 64 * 1024]);
                let stream = futures::stream::iter(
                    (0..40).map(move |_| Ok::<axum::body::Bytes, std::io::Error>(chunk.clone())),
                );
                (StatusCode::OK, Body::from_stream(stream)).into_response()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let origin = format!("http://{addr}");
    let loopback_fetcher = GuardedSpecFetcher::for_loopback_test(origin.clone()).unwrap();

    assert!(
        loopback_fetcher
            .fetch_bytes(&format!("{origin}/redirect-metadata"))
            .await
            .is_err(),
        "302 redirect to private/metadata IP must fail closed"
    );
    assert!(
        loopback_fetcher
            .fetch_bytes(&format!("{origin}/oversized-stream"))
            .await
            .is_err(),
        "streaming payload > 2 MiB must fail closed"
    );
    server_task.abort();
}

/// 05A.3 — Competing workflow workers hitting an expiring HubSpot OAuth token perform exactly ONE
/// upstream refresh, and concurrent vault grant revocation prevents credential injection after
/// revocation and surfaces a clean non-secret `ConnectAppCard`.
#[tokio::test]
async fn catalog_e2e_competing_oauth_refresh_and_concurrent_grant_revocation() {
    let server = TokenServer::new().await;
    *server.state.reply.lock().unwrap() = Reply::Json(json!({
        "access_token": "hs_refreshed_single_flight_tok",
        "refresh_token": "hs_refresh_rotated_tok",
        "expires_in": 3600,
        "token_type": "Bearer",
        "scope": "crm.objects.contacts.read crm.objects.companies.read crm.objects.deals.read crm.objects.contacts.write crm.objects.deals.write"
    }));
    let s = Box::pin(setup_http_call(
        "https://api.hubapi.com",
        "GET",
        "/crm/v3/objects/contacts",
    ))
    .await;
    let hubspot = builtin_manifest("hubspot").unwrap();
    assert_eq!(
        hubspot.oauth.as_ref().unwrap().refresh_policy,
        OAuthRefreshPolicy::StrictRotating
    );
    let mut registry = CodeOwnedRegistry::default();
    let entry = manifest_registration(
        &hubspot,
        Some(OAuthClientCredentials {
            client_id: ExternalSubject::parse("hs-race-client").unwrap(),
            client_secret: SecretString::from("hs-race-secret"),
            redirect_url: url::Url::parse("http://localhost/auth/integrations/hubspot/callback")
                .unwrap(),
        }),
        Arc::new(OAuthHttpClient::scripted(
            server.url.clone(),
            Some(server.url.replace("/token", "/identity")),
        )),
    )
    .unwrap();
    registry.register_with_manifest(entry, hubspot).unwrap();
    let registry = Arc::new(registry);
    let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), registry.clone());
    let reg = registry.get(&AppId::parse("hubspot").unwrap()).unwrap();
    let user = s.fixture.target.actor.user_id();

    let expired_payload = oauth2_payload(
        "hs-race-client",
        "portal-05a3",
        &[
            "crm.objects.contacts.read",
            "crm.objects.companies.read",
            "crm.objects.deals.read",
            "crm.objects.contacts.write",
            "crm.objects.deals.write",
        ],
        "hs_expired_tok",
        "hs_initial_refresh_tok",
        Utc::now() - ChronoDuration::seconds(10),
    );
    let account = vault
        .create(
            &owner_for_user(user),
            AccountWrite {
                key: AccountKey::parse("hubspot-race").unwrap(),
                provider: reg.provider.id.clone(),
                config: reg.config.id.clone(),
                method: reg.provider.method,
                schema: reg.provider.schema.clone(),
                identity: reg.adapter.validate(&expired_payload).unwrap(),
                metadata: AccountMetadata::new("HubSpot Race".into(), None).unwrap(),
                payload: expired_payload,
            },
        )
        .await
        .unwrap();
    let grant = attach_source(&s, &vault, &account, AppId::parse("hubspot").unwrap()).await;

    // 1. Four competing workers resolve against the expiring HubSpot token behind a Barrier ->
    //    ALL 4 succeed with the refreshed token while TokenServer receives EXACTLY 1 refresh call.
    let (inv, ctx) = prepared(&s).await;
    let barrier = Arc::new(Barrier::new(4));
    let mut handles = Vec::with_capacity(4);
    for _ in 0..4 {
        let v = vault.clone();
        let i = inv.clone();
        let c = ctx.clone();
        let b = barrier.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            v.resolve(&i, &c).await
        }));
    }
    for handle in handles {
        let resolved = handle.await.unwrap().expect("competing resolve succeeds");
        assert!(matches!(resolved.injection.method, InjectionMethod::Bearer));
        assert_eq!(
            secrecy::ExposeSecret::expose_secret(&resolved.injection.value),
            "hs_refreshed_single_flight_tok"
        );
    }
    assert_eq!(
        server.calls(),
        1,
        "4 competing workers hitting an expiring OAuth token must trigger exactly 1 upstream refresh"
    );

    // 2. Concurrent grant revocation DURING HttpRuntime::run execution through
    //    LocalIntegrationGateway + AuthenticatedExecution::prepare's post-prepare re-check.
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: s.fixture.persistence.clone(),
        vault: vault.clone(),
    });
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let transport = ScriptedTransport::new(
        "hs_refreshed_single_flight_tok",
        "bearer",
        Delivery::Wait {
            started: started.clone(),
            release: release.clone(),
        },
    );
    let gateway = vault.gateway(
        bindings,
        Arc::new(UnavailableIntegrations),
        Arc::new(AuthenticatedExecution {
            registry: registry.clone(),
            credentials: Arc::new(vault.clone()),
            transports: transport.clone(),
        }),
    );
    let rt = HttpRuntime::with_integrations(
        s.fixture.persistence.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway.clone(),
    );

    // Cancel Part 1's prepared claim and create a fresh HubSpot claim for the live mid-step race.
    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(s.fixture.target.company.as_uuid())
    .bind(s.claim.fence.scope.run.as_uuid())
    .execute(s.fixture.persistence.pool())
    .await
    .unwrap();
    let claim_race = Box::pin(claim_http_call_on(
        &s.fixture,
        &s.connection,
        "GET",
        "/crm/v3/objects/contacts",
    ))
    .await;
    let race_run_id = claim_race.fence.scope.run.as_uuid();
    let kind_race = s.kind.clone();
    let run_task = tokio::spawn(async move { Box::pin(rt.run(&kind_race, &claim_race)).await });

    // Wait until the workflow step has resolved once and entered `prepare_http`, then revoke
    // the vault grant BEFORE releasing `prepare_http` so `execute.rs`'s post-prepare re-check
    // catches the revocation and aborts BEFORE `PreparedBusinessCall::call()`.
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("HttpRuntime::run must enter prepare_http before timeout");
    gateway
        .revoke_use_grant(&owner(user), grant.id, grant.revision)
        .await
        .expect("concurrent grant revocation succeeds");
    release.notify_one();

    let race_outcome = run_task
        .await
        .expect("concurrent HttpRuntime::run task must not panic");
    assert!(
        matches!(race_outcome, WorkflowHandlerOutcome::Completed(Err(_))),
        "mid-step grant revocation must fail closed before business call: {race_outcome:?}"
    );
    let race_debug = format!("{race_outcome:?}");
    for secret in ["hs_refreshed_single_flight_tok", "hs_refresh_rotated_tok"] {
        assert!(
            !race_debug.contains(secret),
            "mid-step revocation refusal leaked secret {secret}: {race_debug}"
        );
    }
    assert_eq!(
        transport.calls.load(Ordering::SeqCst),
        0,
        "mid-step grant revocation must block PreparedBusinessCall::call() from executing"
    );

    // Subsequent post-revocation execution on a fresh claim also refuses before prepare/call.
    sqlx::query(
        "UPDATE workflow_runs SET state = 'cancelled', finished_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(s.fixture.target.company.as_uuid())
    .bind(race_run_id)
    .execute(s.fixture.persistence.pool())
    .await
    .unwrap();
    let post_claim = Box::pin(claim_http_call_on(
        &s.fixture,
        &s.connection,
        "GET",
        "/crm/v3/objects/contacts",
    ))
    .await;
    let rt_post = HttpRuntime::with_integrations(
        s.fixture.persistence.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway,
    );
    let preps_before = transport.preparations.load(Ordering::SeqCst);
    let post_revoke = Box::pin(rt_post.run(&s.kind, &post_claim)).await;
    assert!(
        matches!(post_revoke, WorkflowHandlerOutcome::Completed(Err(_))),
        "post-revocation step must fail closed: {post_revoke:?}"
    );
    let post_debug = format!("{post_revoke:?}");
    for secret in ["hs_refreshed_single_flight_tok", "hs_refresh_rotated_tok"] {
        assert!(
            !post_debug.contains(secret),
            "post-revocation refusal leaked secret {secret}: {post_debug}"
        );
    }
    assert_eq!(
        transport.preparations.load(Ordering::SeqCst),
        preps_before,
        "post-revocation step must never prepare outbound HTTP transport"
    );
    assert_eq!(
        transport.calls.load(Ordering::SeqCst),
        0,
        "revoked grant must never invoke outbound HTTP transport"
    );

    // Recovery ConnectAppCard surfaces cleanly with zero secret leakage.
    let recovery_card = InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
        prompt_id: InteractivePromptId::random(),
        company_id: s.fixture.target.company.as_uuid(),
        company_name: "Acme".into(),
        app_slug: "hubspot".into(),
        app_display_name: "HubSpot".into(),
        destination_origin: "https://api.hubapi.com".into(),
        scopes: vec!["crm.objects.contacts.read".into()],
        proposal_id: None,
        run_id: Some(s.claim.fence.scope.run.as_uuid()),
        correlation: Some("reconnect-hubspot-1".into()),
    })
    .expect("valid recovery ConnectAppCard");
    assert_eq!(recovery_card.kind, InteractivePromptKind::ConnectAppCard);
    let rendered = crate::adapters::http::pages::render_chat_integration_card(&recovery_card);
    assert!(rendered.contains("/ui/profile/vault/connect?"));
    assert!(!rendered.contains("hs_refreshed_single_flight_tok"));
}

/// 05A.4 — Cross-company Blueprint portability for catalog + OpenAPI connections (zero credential
/// leakage; target company binds its own credential slot cleanly) AND `guarded_http` zero-egress
/// wall enforcement across private/loopback/metadata/reserved destinations.
#[tokio::test]
async fn catalog_e2e_blueprint_portability_and_guarded_http_zero_egress() {
    let fixture = Fixture::new().await;
    let p = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let company_a = fixture.target.company;
    let user_a = fixture.target.actor.user_id();
    let actor_a = fixture.target.actor;
    let unit_a = DepartmentId::new(p.test_root_unit(company_a.as_uuid()).await);

    // 1. Company A registers BOTH a first-party catalog connector (`stripe` on `stripe-billing`)
    //    AND an OpenAPI connection (`crm-openapi` with 2 operations), each bound to its own vault
    //    credential.
    let stripe_manifest = builtin_manifest("stripe").expect("stripe manifest");
    let mut registry = crate::application::integrations::registry::static_registry();
    let stripe_entry = manifest_registration(
        &stripe_manifest,
        None,
        Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default())),
    )
    .unwrap();
    registry
        .register_with_manifest(stripe_entry, stripe_manifest.clone())
        .unwrap();
    let registry = Arc::new(registry);
    let vault = PostgresVault::with_registry(p.clone(), registry.clone());
    let bindings = PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    };

    // 1a. First-party catalog connector (`stripe-billing` with Stripe preset operation).
    let stripe_conn_a = p
        .create_http(
            company_a,
            actor_a,
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("stripe-billing").unwrap(),
                origin: HttpOrigin::parse("https://api.stripe.com").unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let stripe_preset = &stripe_manifest.presets[0];
    let stripe_op = GeneratedConnectionOperation {
        operation_slug: stripe_preset.name.clone(),
        display_name: "List Stripe Customers".into(),
        description: stripe_preset.description.clone(),
        method: HttpMethodPolicy::Get,
        path_template: stripe_preset.path_template.clone(),
        protocol: GeneratedOperationProtocol::Rest {
            method: HttpMethodPolicy::Get,
            path_template: stripe_preset.path_template.clone(),
            path_params: vec![],
            query_params: vec!["limit".into(), "email".into()],
            query_names: Default::default(),
            header_params: vec![],
            has_body: false,
        },
        input_schema: stripe_preset.input_schema.clone(),
        output_schema: json!(true),
        read_only: stripe_preset.read_only_operation,
        requires_approval: stripe_preset.requires_approval_default,
    };
    let stripe_conn_a = p
        .import_spec_operations(
            company_a,
            actor_a,
            stripe_conn_a.id,
            stripe_conn_a.revision,
            &[stripe_op],
        )
        .await
        .unwrap();
    let stripe_secret_a = "sk_live_company_a_stripe_never_exported_05a4";
    let stripe_reg = registry.get(&AppId::parse("stripe").unwrap()).unwrap();
    let stripe_account_a = vault
        .create(
            &owner_for_user(user_a),
            AccountWrite {
                key: AccountKey::parse("company-a-stripe").unwrap(),
                provider: stripe_reg.provider.id.clone(),
                config: stripe_reg.config.id.clone(),
                method: stripe_reg.provider.method,
                schema: stripe_reg.provider.schema.clone(),
                identity: None,
                metadata: AccountMetadata::new("Company A Stripe".into(), None).unwrap(),
                payload: SecretString::from(stripe_secret_a.to_owned()),
            },
        )
        .await
        .unwrap();
    let stripe_proposal_a = bindings
        .propose(
            user_a,
            ProposeBinding {
                company: company_a.as_uuid(),
                connection: stripe_conn_a.id,
                kind: BindingKind::Http,
                app: AppId::parse("stripe").unwrap(),
                expected_revision: stripe_conn_a.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner(user_a),
            stripe_proposal_a.id,
            stripe_account_a.id,
            stripe_account_a.authorization_revision,
        )
        .await
        .unwrap();

    // 1b. OpenAPI connection (`crm-openapi` with 2 compiled operations).
    let conn_a = p
        .create_http(
            company_a,
            actor_a,
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("crm-openapi").unwrap(),
                origin: HttpOrigin::parse("https://api.crm-portable.example").unwrap(),
                bearer: true,
            },
        )
        .await
        .unwrap();
    let spec = r#"openapi: 3.1.0
info:
  title: Portable CRM
  version: "1.0"
servers:
  - url: https://api.crm-portable.example
paths:
  /v1/deals:
    get:
      operationId: list_deals
      summary: List deals
      responses:
        "200":
          description: ok
    post:
      operationId: create_deal
      summary: Create deal
      requestBody:
        required: true
        content:
          application/json:
            schema:
              type: object
              properties:
                title:
                  type: string
              required: [title]
              additionalProperties: false
      responses:
        "201":
          description: created
"#;
    let preview = parse_spec(
        spec.as_bytes(),
        Some(SpecFormat::OpenApiYaml),
        "https://api.crm-portable.example",
        None,
    )
    .unwrap();
    let conn_a = p
        .import_spec_operations(
            company_a,
            actor_a,
            conn_a.id,
            conn_a.revision,
            &preview.operations,
        )
        .await
        .unwrap();

    let secret_a = "company_a_private_token_never_exported_05a4";
    let account_a = vault
        .create(&owner_for_user(user_a), write("company-a-crm", secret_a))
        .await
        .unwrap();
    let proposal_a = bindings
        .propose(
            user_a,
            ProposeBinding {
                company: company_a.as_uuid(),
                connection: conn_a.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: conn_a.revision,
            },
        )
        .await
        .unwrap();
    bindings
        .confirm(
            owner(user_a),
            proposal_a.id,
            account_a.id,
            account_a.authorization_revision,
        )
        .await
        .unwrap();

    // 2. Export Company A's department Blueprint -> assert zero credentials in YAML while both
    //    catalog (`stripe-billing`) and OpenAPI (`crm-openapi`) operations are carried.
    let templates = provisioning_templates();
    let deployment: BlueprintDeployment = templates.blueprint();
    let state_a = p
        .unit_state(company_a, unit_a, &deployment.catalogue)
        .await
        .expect("load company A unit state");
    let exported_doc = export::export(&state_a).expect("export blueprint");
    let exported_bytes = export::encode(&exported_doc, Encoding::Yaml).expect("encode yaml");
    let exported_yaml = String::from_utf8(exported_bytes.clone()).unwrap();
    assert!(!exported_yaml.contains(secret_a));
    assert!(!exported_yaml.contains(stripe_secret_a));
    assert!(exported_yaml.contains("stripe-billing"));
    assert!(exported_yaml.contains("stripe.list_customers"));
    assert!(exported_yaml.contains("crm-openapi"));
    assert!(exported_yaml.contains("list_deals"));
    assert!(exported_yaml.contains("create_deal"));

    // 3. Create Company B + plan & apply Blueprint -> verify BOTH slots arrive unbound with
    //    operations intact, then bind Company B's own independent vault accounts cleanly!
    let reparsed = parse_blueprint(&exported_bytes, Encoding::Yaml).expect("parse exported yaml");
    let user_b = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id, username, email, password_hash) VALUES($1, $2, $3, 'hash')")
        .bind(user_b)
        .bind(format!("owner-b-05a4-{}", user_b.simple()))
        .bind(format!("owner-b-05a4-{}@example.test", user_b.simple()))
        .execute(p.pool())
        .await
        .unwrap();
    let company_b_entity = CompanyPersistence::create(
        &p,
        user_b,
        CompanyWrite {
            name: "Company B".into(),
            slug: format!("company-b-05a4-{}", user_b.simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let company_b_uuid = company_b_entity.id;
    let company_b = CompanyId::new(company_b_uuid);
    let actor_b = WorkflowActor::authenticated(user_b).unwrap();
    let unit_b = DepartmentId::new(p.test_root_unit(company_b_uuid).await);

    let names_b = plan_names(&reparsed);
    let inputs_b = p
        .plan_inputs(company_b, unit_b, &names_b, user_b, &deployment)
        .await
        .unwrap();
    let plan_b = plan::plan(
        &reparsed,
        &inputs_b,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap()
    .expect("plan into Company B succeeds with zero refusals");

    let apply_svc = PostgresBlueprintApply::new(p.clone(), templates);
    apply_svc
        .apply(ApplyCommand {
            company: company_b,
            actor: actor_b,
            target: unit_b,
            blueprint: reparsed,
            document_digest: plan_b.document_digest,
            plan_digest: plan_b.plan_digest,
            key: format!("bp-e2e-05a4-{}", Uuid::new_v4()),
            spam: SpamScanning::Available,
            origin: ApplyOrigin::Person,
        })
        .await
        .unwrap()
        .expect("Blueprint apply into Company B succeeds");

    let conns_b = p.list_http(company_b, actor_b).await.unwrap();
    let stripe_conn_b = conns_b
        .iter()
        .find(|c| c.slug.as_str() == "stripe-billing")
        .expect("imported catalog connection stripe-billing in company B");
    assert!(
        !stripe_conn_b.secret_set,
        "imported stripe-billing slot must carry zero credentials from company A"
    );
    let stripe_ops_b = p
        .list_spec_operations(company_b, actor_b, stripe_conn_b.id)
        .await
        .unwrap();
    assert_eq!(stripe_ops_b.len(), 1);
    assert_eq!(stripe_ops_b[0].operation_slug, "stripe.list_customers");

    let conn_b = conns_b
        .iter()
        .find(|c| c.slug.as_str() == "crm-openapi")
        .expect("imported OpenAPI connection in company B");
    assert!(
        !conn_b.secret_set,
        "imported OpenAPI connection must carry zero credentials from company A"
    );
    let ops_b = p
        .list_spec_operations(company_b, actor_b, conn_b.id)
        .await
        .unwrap();
    assert_eq!(ops_b.len(), 2);

    // Bind Company B's own independent Stripe catalog credential AND OpenAPI credential cleanly.
    let stripe_account_b = vault
        .create(
            &owner_for_user(user_b),
            AccountWrite {
                key: AccountKey::parse("company-b-stripe").unwrap(),
                provider: stripe_reg.provider.id.clone(),
                config: stripe_reg.config.id.clone(),
                method: stripe_reg.provider.method,
                schema: stripe_reg.provider.schema.clone(),
                identity: None,
                metadata: AccountMetadata::new("Company B Stripe".into(), None).unwrap(),
                payload: SecretString::from("sk_live_company_b_own_key".to_owned()),
            },
        )
        .await
        .unwrap();
    let stripe_proposal_b = bindings
        .propose(
            user_b,
            ProposeBinding {
                company: company_b_uuid,
                connection: stripe_conn_b.id,
                kind: BindingKind::Http,
                app: AppId::parse("stripe").unwrap(),
                expected_revision: stripe_conn_b.revision,
            },
        )
        .await
        .unwrap();
    let stripe_grant_b = bindings
        .confirm(
            owner(user_b),
            stripe_proposal_b.id,
            stripe_account_b.id,
            stripe_account_b.authorization_revision,
        )
        .await
        .unwrap();
    assert!(stripe_grant_b.enabled);

    let account_b = vault
        .create(
            &owner_for_user(user_b),
            write("company-b-crm", "company_b_own_token"),
        )
        .await
        .unwrap();
    let proposal_b = bindings
        .propose(
            user_b,
            ProposeBinding {
                company: company_b_uuid,
                connection: conn_b.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: conn_b.revision,
            },
        )
        .await
        .unwrap();
    let grant_b = bindings
        .confirm(
            owner(user_b),
            proposal_b.id,
            account_b.id,
            account_b.authorization_revision,
        )
        .await
        .unwrap();
    assert!(grant_b.enabled);

    // 4. Verify `guarded_http` AND every new Plan 05 outbound adapter client
    //    (`GuardedMcpDirectoryFetcher`, `OAuthHttpClient`, `ExternalConnectorGateway`) enforce
    //    the zero-egress wall against loopback, RFC1918, cloud metadata, and reserved memory origins.
    let policy = HttpDestinationPolicy::default()
        .reserving("https://memory-internal.example:8443")
        .expect("reserve memory service origin");
    let mcp_fetcher = GuardedMcpDirectoryFetcher::new(policy.clone());
    let oauth_client = OAuthHttpClient::new(policy.clone());
    let dummy_gateway = vault.gateway(
        Arc::new(bindings.clone()),
        Arc::new(UnavailableIntegrations),
        Arc::new(AuthenticatedExecution {
            registry: registry.clone(),
            credentials: Arc::new(vault.clone()),
            transports: Arc::new(RecordingTransport::new(vec![])),
        }),
    );

    for blocked in [
        "http://127.0.0.1:8080",
        "https://127.0.0.1",
        "https://[::1]",
        "https://10.0.0.5",
        "https://172.16.0.1",
        "https://192.168.1.10",
        "https://169.254.169.254",
        "https://memory-internal.example:8443",
    ] {
        let origin = HttpOrigin::parse(blocked).expect("valid origin syntax");
        assert!(
            guarded_http::client(&policy, &origin).await.is_err(),
            "guarded_http must block private/reserved origin {blocked}"
        );
        assert!(
            mcp_fetcher
                .fetch_index(&format!("{blocked}/index.json"))
                .await
                .is_err(),
            "GuardedMcpDirectoryFetcher must fail closed on {blocked}"
        );
        assert!(
            oauth_client
                .post_token_form(
                    &format!("{blocked}/oauth/token"),
                    &[("grant_type", "refresh_token")],
                    None,
                    Utc::now() + ChronoDuration::seconds(5),
                    &CancellationToken::new(),
                )
                .await
                .is_err(),
            "OAuthHttpClient must fail closed on {blocked}"
        );
        let ext_gw = ExternalConnectorGateway::new(
            ExternalGatewayKind::ActionGateway,
            Some(blocked),
            policy.clone(),
            Some(SecretString::from("gw-egress-test-key".to_owned())),
            Arc::new(p.clone()),
            dummy_gateway.clone(),
            Arc::new(bindings.clone()),
        );
        match ext_gw {
            Err(_) => {} // Refused at construction (non-HTTPS/private/loopback/metadata)
            Ok(gw) => assert!(
                gw.discover_actions().await.is_err(),
                "ExternalConnectorGateway must fail closed at egress on {blocked}"
            ),
        }
    }
    for non_public in [
        "http://api.example.com",
        "https://127.0.0.1",
        "https://10.0.0.1",
        "https://169.254.169.254",
        "https://localhost",
    ] {
        assert!(
            validate_https_public_origin(non_public).is_err(),
            "validate_https_public_origin must reject {non_public}"
        );
    }
}
