//! Authorization, tenant-isolation, CSRF (`browser_security`), HTMX catalog search/filtering,
//! pinned-origin static credential connect (zero secret reflection), OpenAPI/GraphQL preview &
//! commit wizard, per-operation approval toggle, and XSS-escaping tests for `/ui/integrations`.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::{Path, Query},
    http::{Request, StatusCode, header},
    routing::post,
};
use axum_extra::extract::Form;
use secrecy::SecretString;
use tower::ServiceExt as _;
use uuid::Uuid;

use super::*;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::authorization_test_support::Fixture,
        integrations::spec_import::GuardedSpecFetcher,
        persistence::{
            PostgresPersistence, credentials::CredentialCipher,
            integration_bindings::PostgresIntegrationBindings, integrations::PostgresVault,
            test_support::own_database,
        },
    },
    application::{
        integrations::{
            catalog::{CatalogService, FirstPartyManifestSource},
            connect::ConnectService,
            execute::AuthenticatedExecution,
        },
        knowledge::{KnowledgeLibrary, TextEmbedder},
        transport::DeliveryComposer,
    },
    entities::value_objects::EmbeddingModelId,
    infra::{
        config::AppConfig,
        workflow::{WorkflowEngine, WorkflowEngineSetup},
    },
    transport::TransportRenderers,
    use_cases::mcp::{McpUseCases, UnavailableMcpDiscovery},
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

struct TestEnv {
    config: Arc<AppConfig>,
    workflow: Arc<WorkflowServices>,
    mcp_use_cases: Arc<McpUseCases>,
    integrations: Arc<dyn IntegrationGateway>,
    catalog: Arc<CatalogService>,
    spec_fetcher: Arc<GuardedSpecFetcher>,
}

impl TestEnv {
    fn build(persistence: Arc<PostgresPersistence>, config: Arc<AppConfig>) -> Self {
        let p = PostgresPersistence::with_credential_cipher(
            persistence.pool().clone(),
            CredentialCipher::for_test(),
        );
        let persistence = Arc::new(p.clone());
        let http = HttpDestinationPolicy::default();
        let registry = Arc::new(
            crate::infra::integrations::configured_registry(&config, None)
                .expect("configured registry"),
        );
        let vault = PostgresVault::with_registry(p.clone(), registry.clone());
        let bindings = Arc::new(PostgresIntegrationBindings {
            persistence: p.clone(),
            vault: vault.clone(),
        });
        let connect = Arc::new(ConnectService {
            registry: registry.clone(),
            store: Arc::new(vault.clone()),
            codec: Arc::new(
                crate::adapters::integrations::oauth_state::SignedConnectState::new(
                    &config.jwt_secret,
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
        let integrations = vault.gateway(bindings, connect, execution);
        let knowledge = Arc::new(KnowledgeLibrary::new(
            persistence.clone(),
            Arc::new(DummyEmbedder),
        ));
        let engine = WorkflowEngine::new(
            p.clone(),
            WorkflowEngineSetup {
                integrations: integrations.clone(),
                config: &config,
                composer: DeliveryComposer::new(
                    Arc::new(TransportRenderers::new()),
                    persistence.clone(),
                ),
                mcp_client: mcp_client.clone(),
                monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
                slots: 1,
                knowledge,
                http_destinations: http.clone(),
            },
        )
        .expect("workflow engine");
        let mcp_use_cases = Arc::new(McpUseCases::new(
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
            mcp_client,
            Arc::new(UnavailableMcpDiscovery),
        ));
        let catalog = Arc::new(CatalogService::new(vec![Arc::new(
            FirstPartyManifestSource::builtin(),
        )]));
        let spec_fetcher = Arc::new(GuardedSpecFetcher::new(http));

        Self {
            config,
            workflow: engine.services(),
            mcp_use_cases,
            integrations,
            catalog,
            spec_fetcher,
        }
    }

    fn workspace(&self, fixture: &Fixture, user_id: Uuid) -> IntegrationsWorkspace {
        IntegrationsWorkspace {
            config: self.config.clone(),
            user_use_cases: fixture.users.clone(),
            company_use_cases: fixture.companies.clone(),
            mcp_use_cases: self.mcp_use_cases.clone(),
            workflow: self.workflow.clone(),
            integrations: self.integrations.clone(),
            catalog: self.catalog.clone(),
            spec_fetcher: self.spec_fetcher.clone(),
            user: AuthenticatedUser { id: user_id },
        }
    }
}

async fn response_text(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("read response body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn ui_integrations_catalog_every_write_route_refuses_cross_origin_cookie_post() {
    let mut app = Router::new();
    for pattern in WRITE_ROUTES {
        app = app.route(pattern, post(|| async { StatusCode::NO_CONTENT }));
    }
    let app = app.layer(axum::middleware::from_fn_with_state(
        crate::adapters::http::routes::ui::stream_tests::test_config(),
        crate::adapters::http::security::browser_security,
    ));

    for pattern in WRITE_ROUTES {
        let path = pattern
            .replace("{connection_id}", &Uuid::new_v4().to_string())
            .replace("{operation_slug}", "get_customers");
        assert!(!path.contains('{'), "{path}");
        let make_req = |origin: &str| {
            Request::post(path.as_str())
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
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
        let same = app
            .clone()
            .oneshot(make_req("http://localhost"))
            .await
            .unwrap();
        assert_eq!(same.status(), StatusCode::NO_CONTENT, "{path}");
    }
}

#[tokio::test]
async fn ui_integrations_catalog_rbac_tenant_isolation_search_static_connect_spec_import_and_approval_toggle()
 {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let env = TestEnv::build(fixture.persistence.clone(), fixture.config.clone());

    // 1. Manager opens GET /ui/integrations -> sees full catalog + company connections + import wizard.
    let manager_resp = integrations_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .expect("manager page");
    assert_eq!(
        manager_resp
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let (status, manager_html) = response_text(manager_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(manager_html.contains("Integrations Catalog"));
    assert!(manager_html.contains("HubSpot"));
    assert!(manager_html.contains("Stripe"));
    assert!(manager_html.contains("spec-import-wizard"));
    assert!(manager_html.contains("https://api.stripe.com"));

    // 2. HTMX catalog search & category filter fragment.
    let search_resp = catalog_fragment(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            q: "hubspot".into(),
            category: "crm".into(),
            ..Default::default()
        }),
    )
    .await
    .expect("search fragment");
    let (status, search_html) = response_text(search_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(search_html.contains("HubSpot"));
    assert!(!search_html.contains("Stripe"));

    let custom_resp = catalog_fragment(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "custom".into(),
            ..Default::default()
        }),
    )
    .await
    .expect("custom fragment");
    let (_, custom_html) = response_text(custom_resp).await;
    assert!(custom_html.contains("Custom OpenAPI 3.x / GraphQL API"));

    // 3. Static credential connect: first-party `stripe` saves under `AppId("stripe")` (F5d),
    //    rejects mismatched origins for first-party manifests, and never reflects the secret.
    assert!(manager_html.contains(r#"<input type="hidden" name="app" value="stripe">"#));
    assert!(
        !manager_html.contains(
            r#"name="approved_origin" placeholder="https://api.example.com" maxlength="2048" required"#
        ),
        "approved_origin must not carry HTML5 required when selecting an existing connection (F5c)"
    );
    let stripe_wrong_origin = static_connect(
        env.workspace(&fixture, fixture.owner.id),
        Form(StaticConnectForm {
            company_id: fixture.company.id,
            app: "stripe".into(),
            destination: "https://evil.example".into(),
            key: "owner-stripe-bad-origin".into(),
            label: "Bad Origin".into(),
            value: SecretString::from("sk_bad".to_string()),
        }),
    )
    .await;
    assert!(matches!(stripe_wrong_origin, Err(AppError::BadRequest(_))));

    let secret_sentinel = "sk_live_never_echo_in_html_987654";
    let static_resp = static_connect(
        env.workspace(&fixture, fixture.owner.id),
        Form(StaticConnectForm {
            company_id: fixture.company.id,
            app: "stripe".into(),
            destination: "https://api.stripe.com".into(),
            key: "owner-stripe-key".into(),
            label: "Owner Private Stripe".into(),
            value: SecretString::from(secret_sentinel.to_string()),
        }),
    )
    .await
    .expect("owner static connect");
    assert_eq!(static_resp.status(), StatusCode::SEE_OTHER);
    let owner_accounts = env
        .integrations
        .list_accounts(
            &verified_owner(&AuthenticatedUser {
                id: fixture.owner.id,
            }),
            PageRequest::new(None, 50).unwrap(),
        )
        .await
        .expect("list owner accounts");
    let stripe_acc = owner_accounts
        .accounts
        .iter()
        .find(|a| a.key.as_str() == "owner-stripe-key")
        .expect("stripe account saved");
    assert_eq!(
        stripe_acc.provider_id.as_str(),
        "stripe",
        "first-party stripe must save under stripe provider, not static-bearer (F5d)"
    );
    let location = static_resp
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(!location.contains(secret_sentinel));
    assert!(location.contains("notice=static_saved"));

    // Private/non-HTTPS destination rejected.
    let bad_dest = static_connect(
        env.workspace(&fixture, fixture.owner.id),
        Form(StaticConnectForm {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "http://127.0.0.1:8080".into(),
            key: "bad-key".into(),
            label: "Bad".into(),
            value: SecretString::from("token".to_string()),
        }),
    )
    .await;
    assert!(bad_dest.is_err());

    // 4. Plain member RBAC & personal vault privacy isolation:
    //    Plain member NEVER sees owner's personal vault account ("Owner Private Stripe"),
    //    NEVER sees manager wizard, and CANNOT preview/commit specs.
    let member_resp = integrations_page(
        env.workspace(&fixture, fixture.member.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .expect("member page");
    let (status, member_html) = response_text(member_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(member_html.contains("company-connections-readonly"));
    assert!(!member_html.contains("spec-import-wizard"));
    assert!(!member_html.contains("Owner Private Stripe"));
    assert!(!member_html.contains(secret_sentinel));

    let hostile_title = concat!("<", "script>alert('xss')</", "script>");
    let openapi_yaml = format!(
        r#"openapi: 3.1.0
info:
  title: "{hostile_title}"
  version: "1.0.0"
servers:
  - url: https://api.acme-billing.example
paths:
  /v1/customers:
    get:
      operationId: list_customers
      summary: List customers
      responses:
        "200":
          description: ok
    post:
      operationId: create_customer
      summary: Create customer
      requestBody:
        required: true
        content:
          application/json:
            schema:
              type: object
              properties:
                name:
                  type: string
              required: [name]
              additionalProperties: false
      responses:
        "201":
          description: created
  /v1/remote:
    get:
      operationId: remote_lookup
      parameters:
        - $ref: "https://evil.example/params.yaml#/q"
      responses:
        "200":
          description: ok
"#
    );

    // Plain member cannot preview or commit OpenAPI specs.
    let member_preview = spec_preview(
        env.workspace(&fixture, fixture.member.id),
        Form(SpecPreviewForm {
            company_id: fixture.company.id,
            connection_id: None,
            new_connection_slug: "acme-billing".into(),
            approved_origin: "https://api.acme-billing.example".into(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml.clone(),
        }),
    )
    .await;
    assert!(matches!(
        member_preview,
        Err(AppError::Forbidden(_) | AppError::NotFound(_))
    ));

    // Stranger (foreign company) cannot open company A's catalog or preview specs.
    let stranger_page = integrations_page(
        env.workspace(&fixture, fixture.stranger.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await;
    assert!(matches!(
        stranger_page,
        Err(AppError::Forbidden(_) | AppError::NotFound(_))
    ));

    // 5a. Invalid preview origin returns 200 OK with inline HTMX alert fragment (F5a).
    let invalid_preview = spec_preview(
        env.workspace(&fixture, fixture.owner.id),
        Form(SpecPreviewForm {
            company_id: fixture.company.id,
            connection_id: None,
            new_connection_slug: "bad-local".into(),
            approved_origin: "http://127.0.0.1:8080".into(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml.clone(),
        }),
    )
    .await
    .expect("htmx inline alert response");
    let (err_status, err_html) = response_text(invalid_preview).await;
    assert_eq!(
        err_status,
        StatusCode::OK,
        "HTMX 2.0.4 swaps 200 OK inline alert fragments"
    );
    assert!(err_html.contains(r#"role="alert""#));
    assert!(err_html.contains("public HTTPS origin"));

    // 5b. Manager previews OpenAPI spec -> Read vs. Mutating grouping + XSS escaping + spec_digest!
    let preview_resp = spec_preview(
        env.workspace(&fixture, fixture.owner.id),
        Form(SpecPreviewForm {
            company_id: fixture.company.id,
            connection_id: None,
            new_connection_slug: "acme-billing".into(),
            approved_origin: "https://api.acme-billing.example".into(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml.clone(),
        }),
    )
    .await
    .expect("manager preview");
    let (status, preview_html) = response_text(preview_resp).await;
    assert_eq!(status, StatusCode::OK);
    assert!(preview_html.contains("list_customers"));
    assert!(preview_html.contains("create_customer"));
    assert!(preview_html.contains("Read operations (Auto-allow default)"));
    assert!(preview_html.contains("Mutating operations (Require approval default)"));
    // Finding 02 #6: an operation the importer refuses is listed with why; the rest import.
    assert!(preview_html.contains("Skipped (1)"), "{preview_html}");
    assert!(preview_html.contains("GET /v1/remote"));
    assert!(preview_html.contains("references another document"));
    assert!(preview_html.contains("&lt;script&gt;alert(&#39;xss&#39;)&lt;/script&gt;"));
    assert!(!preview_html.contains(hostile_title));

    let expected_digest = format!("{:x}", Sha256::digest(openapi_yaml.as_bytes()));
    assert!(
        preview_html.contains(&format!(
            r#"<input type="hidden" name="spec_digest" value="{expected_digest}">"#
        )),
        "preview fragment must bind spec_digest (F5b)"
    );

    // 5c. TOCTOU defense (F5b): committing with a mismatched spec_digest is refused with 409 Conflict.
    let toctou_err = spec_commit(
        env.workspace(&fixture, fixture.owner.id),
        Form(SpecCommitForm {
            company_id: fixture.company.id,
            connection_id: None,
            expected_revision: None,
            new_connection_slug: "acme-billing".into(),
            approved_origin: "https://api.acme-billing.example".into(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml.clone(),
            spec_digest: "0".repeat(64),
            selected_slugs: vec!["list_customers".into()],
        }),
    )
    .await;
    assert!(matches!(toctou_err, Err(AppError::Conflict(_))));

    // 6. Manager commits ONLY both selected operations -> persists connection & operations.
    let commit_resp = spec_commit(
        env.workspace(&fixture, fixture.owner.id),
        Form(SpecCommitForm {
            company_id: fixture.company.id,
            connection_id: None,
            expected_revision: None,
            new_connection_slug: "acme-billing".into(),
            approved_origin: "https://api.acme-billing.example".into(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml.clone(),
            spec_digest: expected_digest.clone(),
            selected_slugs: vec!["list_customers".into(), "create_customer".into()],
        }),
    )
    .await
    .expect("manager commit");
    assert_eq!(commit_resp.status(), StatusCode::SEE_OTHER);

    let cid = CompanyId::new(fixture.company.id);
    let actor = WorkflowActor::authenticated(fixture.owner.id).unwrap();
    let conns = env
        .workflow
        .http_connections()
        .list_http(cid, actor)
        .await
        .expect("list http");
    let conn = conns
        .iter()
        .find(|c| c.slug.as_str() == "acme-billing")
        .expect("created connection");
    let ops = env
        .workflow
        .http_connection_operations()
        .list_spec_operations(cid, actor, conn.id)
        .await
        .expect("list ops");
    assert_eq!(ops.len(), 2);
    let read_op = ops
        .iter()
        .find(|o| o.operation_slug.as_str() == "list_customers")
        .unwrap();
    let write_op = ops
        .iter()
        .find(|o| o.operation_slug.as_str() == "create_customer")
        .unwrap();
    assert!(!read_op.requires_approval);
    assert!(write_op.requires_approval);

    // 6b. Existing-connection commit succeeds with empty `approved_origin` (F5c).
    let existing_commit = spec_commit(
        env.workspace(&fixture, fixture.owner.id),
        Form(SpecCommitForm {
            company_id: fixture.company.id,
            connection_id: Some(conn.id),
            expected_revision: Some(conn.revision),
            new_connection_slug: String::new(),
            approved_origin: String::new(),
            format: "openapi".into(),
            graphql_path: String::new(),
            spec_url: String::new(),
            spec_text: openapi_yaml,
            spec_digest: expected_digest,
            selected_slugs: vec!["list_customers".into()],
        }),
    )
    .await
    .expect("existing connection commit with empty approved_origin");
    assert_eq!(existing_commit.status(), StatusCode::SEE_OTHER);
    let conn = env
        .workflow
        .http_connections()
        .list_http(cid, actor)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == conn.id)
        .unwrap();

    // 7. Plain member CANNOT toggle approval; manager CAN flip `list_customers` to Require approval.
    let member_toggle = toggle_operation_approval(
        env.workspace(&fixture, fixture.member.id),
        Path(OperationApprovalPath {
            connection_id: conn.id,
            operation_slug: "list_customers".into(),
        }),
        Form(OperationApprovalForm {
            company_id: fixture.company.id,
            expected_revision: conn.revision,
            requires_approval: true,
        }),
    )
    .await;
    assert!(matches!(
        member_toggle,
        Err(AppError::Forbidden(_) | AppError::NotFound(_))
    ));

    let toggle_resp = toggle_operation_approval(
        env.workspace(&fixture, fixture.owner.id),
        Path(OperationApprovalPath {
            connection_id: conn.id,
            operation_slug: "list_customers".into(),
        }),
        Form(OperationApprovalForm {
            company_id: fixture.company.id,
            expected_revision: conn.revision,
            requires_approval: true,
        }),
    )
    .await
    .expect("manager toggle approval");
    assert_eq!(toggle_resp.status(), StatusCode::SEE_OTHER);

    let ops_after = env
        .workflow
        .http_connection_operations()
        .list_spec_operations(cid, actor, conn.id)
        .await
        .expect("list ops after toggle");
    let read_op_after = ops_after
        .iter()
        .find(|o| o.operation_slug.as_str() == "list_customers")
        .unwrap();
    assert!(
        read_op_after.requires_approval,
        "approval toggle must persist Require approval"
    );

    // 8. Reloading manager page shows the connection, operations, and zero secret echo.
    let reload_resp = integrations_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .expect("manager reload");
    let (_, reload_html) = response_text(reload_resp).await;
    assert!(reload_html.contains("acme-billing"));
    assert!(reload_html.contains("list_customers"));
    assert!(reload_html.contains("Owner Private Stripe"));
    assert!(!reload_html.contains(secret_sentinel));
}
