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
    persistence: Arc<PostgresPersistence>,
    config: Arc<AppConfig>,
    workflow: Arc<WorkflowServices>,
    mcp_use_cases: Arc<McpUseCases>,
    integrations: Arc<dyn IntegrationGateway>,
    integration_bindings:
        Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>,
    catalog: Arc<CatalogService>,
    spec_fetcher: Arc<GuardedSpecFetcher>,
    mcp_directory_installer: Arc<McpDirectoryInstaller>,
    mcp_directory_configured: bool,
    external_gateways: Arc<BTreeMap<ExternalGatewayKind, Arc<ExternalConnectorGateway>>>,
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
            crate::infra::integrations::configured_registry(&config).expect("configured registry"),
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
        let integrations = vault.gateway(bindings.clone(), connect, execution);
        let knowledge = Arc::new(KnowledgeLibrary::new(
            persistence.clone(),
            Arc::new(DummyEmbedder),
        ));
        let engine = WorkflowEngine::new(
            p.clone(),
            WorkflowEngineSetup {
                meeting_storage: None,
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
                delivery_wakeups: None,
                card_app_catalog: None,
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
        let mcp_directory_installer = Arc::new(McpDirectoryInstaller::new(persistence.clone()));

        Self {
            persistence,
            config,
            workflow: engine.services(),
            mcp_use_cases,
            integrations,
            integration_bindings: bindings,
            catalog,
            spec_fetcher,
            mcp_directory_installer,
            mcp_directory_configured: false,
            external_gateways: Arc::new(BTreeMap::new()),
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
            mcp_directory_installer: self.mcp_directory_installer.clone(),
            mcp_directory_configured: self.mcp_directory_configured,
            external_gateways: self.external_gateways.clone(),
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

struct StaticMcpDirectorySource(Vec<crate::application::integrations::catalog::CatalogEntry>);

#[async_trait::async_trait]
impl crate::application::integrations::catalog::CatalogSource for StaticMcpDirectorySource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::McpDirectory
    }

    async fn list_entries(
        &self,
    ) -> crate::domain::integrations::IntegrationResult<
        Vec<crate::application::integrations::catalog::CatalogEntry>,
    > {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn ac1_mcp_directory_install_and_approve_tools_rbac_and_htmx_parity() {
    use crate::application::integrations::catalog::{
        CatalogAuthMode, CatalogConnectionKind, CatalogEntry, CatalogInstallPreview,
    };
    use crate::entities::mcp::{McpDiscoveredTool, McpToolName};

    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let mut env = TestEnv::build(fixture.persistence.clone(), fixture.config.clone());

    let mcp_entry = CatalogEntry {
        source_kind: CatalogSourceKind::McpDirectory,
        entry_id: "acme-docs-mcp".into(),
        display_name: "Acme Docs MCP".into(),
        description: "Search internal docs".into(),
        category: "mcp".into(),
        auth_modes: vec![CatalogAuthMode::McpBearer],
        capabilities: vec!["docs.search".into()],
        verified_origin: "https://mcp.acme-docs.example".into(),
        install_preview: CatalogInstallPreview {
            connection_kind: CatalogConnectionKind::Mcp,
            pinned_origins: vec!["https://mcp.acme-docs.example/sse".into()],
            requires_tool_review: true,
            default_enabled: false,
            operations: Vec::new(),
        },
    };
    env.catalog = Arc::new(CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        Arc::new(StaticMcpDirectorySource(vec![mcp_entry])),
    ]));

    // Create a non-admin unit manager (department lead) in the company.
    let ops_unit = env.persistence.test_unit(fixture.company.id, "ops").await;
    let unit_lead = env
        .persistence
        .test_unit_lead(fixture.company.id, ops_unit)
        .await;

    // 1. When MCP directory is NOT configured, even managers see NO install button and POST is 404.
    env.mcp_directory_configured = false;
    let unconfigured_page = integrations_page(
        env.workspace(&fixture, unit_lead),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "mcp".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, unconfigured_html) = response_text(unconfigured_page).await;
    assert!(!unconfigured_html.contains("/ui/integrations/mcp-directory/install"));
    assert!(matches!(
        install_mcp_directory_entry(
            env.workspace(&fixture, unit_lead),
            Form(InstallMcpDirectoryForm {
                company_id: fixture.company.id,
                entry_id: "acme-docs-mcp".into(),
                slug: "acme-docs".into(),
                unit_id: Some(ops_unit),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));

    // 2. Enable MCP directory: plain member still sees NO install button (full page OR HTMX) and is refused.
    env.mcp_directory_configured = true;
    let member_page = integrations_page(
        env.workspace(&fixture, fixture.member.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "mcp".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, member_html) = response_text(member_page).await;
    assert!(member_html.contains("Acme Docs MCP"));
    assert!(!member_html.contains("/ui/integrations/mcp-directory/install"));

    let member_frag = catalog_fragment(
        env.workspace(&fixture, fixture.member.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "mcp".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, member_frag_html) = response_text(member_frag).await;
    assert!(!member_frag_html.contains("/ui/integrations/mcp-directory/install"));

    for denied_user in [fixture.member.id, fixture.stranger.id] {
        assert!(matches!(
            install_mcp_directory_entry(
                env.workspace(&fixture, denied_user),
                Form(InstallMcpDirectoryForm {
                    company_id: fixture.company.id,
                    entry_id: "acme-docs-mcp".into(),
                    slug: "denied-mcp".into(),
                    unit_id: Some(ops_unit),
                }),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }

    // 3. Unit manager (non-admin!) sees install button on BOTH full page and HTMX fragment.
    let mgr_page = integrations_page(
        env.workspace(&fixture, unit_lead),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "mcp".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, mgr_html) = response_text(mgr_page).await;
    assert!(mgr_html.contains("/ui/integrations/mcp-directory/install"));
    assert!(mgr_html.contains("Install pending tool review"));

    let mgr_frag = catalog_fragment(
        env.workspace(&fixture, unit_lead),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            category: "mcp".into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, mgr_frag_html) = response_text(mgr_frag).await;
    assert!(mgr_frag_html.contains("/ui/integrations/mcp-directory/install"));

    // 4. Unit manager installs MCP directory server -> disabled with 0 tool_grants, redirects to review page.
    let install_resp = install_mcp_directory_entry(
        env.workspace(&fixture, unit_lead),
        Form(InstallMcpDirectoryForm {
            company_id: fixture.company.id,
            entry_id: "acme-docs-mcp".into(),
            slug: "acme-docs".into(),
            unit_id: Some(ops_unit),
        }),
    )
    .await
    .expect("unit manager installs MCP directory server");
    assert_eq!(install_resp.status(), StatusCode::SEE_OTHER);
    let location = install_resp
        .headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        location.starts_with(&format!(
            "/ui/companies/{}/mcp-connections/",
            fixture.company.id
        )),
        "{location}"
    );
    let installed_id = Uuid::parse_str(location.rsplit('/').next().unwrap()).unwrap();
    let installed = env
        .mcp_use_cases
        .get(unit_lead, fixture.company.id, installed_id)
        .await
        .unwrap();
    assert!(!installed.enabled, "new MCP install must start disabled");
    assert!(installed.tool_grants.is_empty());
    assert_eq!(installed.unit_id, Some(ops_unit));

    // Simulate tool discovery populating `discovered_tools` (including one tool with an invalid
    // workflow schema to prove validation runs BEFORE mutating connection grants or enabled state).
    let discovered_tool = McpDiscoveredTool {
        name: McpToolName::try_from("docs_search".to_string()).unwrap(),
        description: "Search company docs".into(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": { "q": { "type": "string" } },
            "required": ["q"],
            "additionalProperties": false
        }),
        output_schema: Some(serde_json::json!({"type": "object"})),
    };
    let invalid_workflow_tool = McpDiscoveredTool {
        name: McpToolName::try_from("Invalid Tool Name!".to_string()).unwrap(),
        description: "MCP tool name rejected by workflow TypeName::parse".into(),
        input_schema: serde_json::json!({ "type": "object" }),
        output_schema: None,
    };
    let with_tools = crate::application::use_cases::mcp::McpPersistence::update_mcp_connection(
        env.persistence.as_ref(),
        fixture.company.id,
        ops_unit,
        installed.id,
        installed.revision,
        crate::application::use_cases::mcp::McpConnectionWrite {
            slug: installed.slug.clone(),
            endpoint: installed.endpoint.clone(),
            enabled: false,
            auth: installed.auth.clone(),
            discovered_tools: vec![discovered_tool, invalid_workflow_tool],
            tool_grants: Vec::new(),
        },
    )
    .await
    .unwrap();

    // Unit manager sees managed MCP connection & approve-tools form on `/ui/integrations`.
    let mgr_reload = integrations_page(
        env.workspace(&fixture, unit_lead),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, mgr_reload_html) = response_text(mgr_reload).await;
    assert!(mgr_reload_html.contains(&format!(
        "/ui/integrations/mcp-connections/{}/approve-tools",
        with_tools.id
    )));
    assert!(mgr_reload_html.contains("docs_search"));

    // Plain member & stranger are refused from approving tools.
    for denied_user in [fixture.member.id, fixture.stranger.id] {
        assert!(matches!(
            approve_mcp_tools(
                env.workspace(&fixture, denied_user),
                Path(with_tools.id),
                Form(ApproveMcpToolsForm {
                    company_id: fixture.company.id,
                    expected_revision: with_tools.revision,
                    tool_names: vec!["docs_search".into()],
                    enable: Some("true".into()),
                }),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }

    // Undiscovered tool name is rejected (400 BadRequest).
    assert!(matches!(
        approve_mcp_tools(
            env.workspace(&fixture, unit_lead),
            Path(with_tools.id),
            Form(ApproveMcpToolsForm {
                company_id: fixture.company.id,
                expected_revision: with_tools.revision,
                tool_names: vec!["not_discovered".into()],
                enable: Some("true".into()),
            }),
        )
        .await,
        Err(AppError::BadRequest(_))
    ));

    // Invalid workflow tool schema in a mixed batch is rejected BEFORE mutating connection state (F2).
    assert!(matches!(
        approve_mcp_tools(
            env.workspace(&fixture, unit_lead),
            Path(with_tools.id),
            Form(ApproveMcpToolsForm {
                company_id: fixture.company.id,
                expected_revision: with_tools.revision,
                tool_names: vec!["docs_search".into(), "Invalid Tool Name!".into()],
                enable: Some("true".into()),
            }),
        )
        .await,
        Err(AppError::BadRequest(_))
    ));
    let untouched = env
        .mcp_use_cases
        .get(unit_lead, fixture.company.id, with_tools.id)
        .await
        .unwrap();
    assert!(
        !untouched.enabled,
        "failed approval must not enable connection"
    );
    assert!(
        untouched.tool_grants.is_empty(),
        "failed approval must not persist tool grants"
    );
    assert_eq!(untouched.revision, with_tools.revision);

    // Unit manager approves `docs_search` and enables the connection -> defaults to approval_required=true.
    let approve_1 = approve_mcp_tools(
        env.workspace(&fixture, unit_lead),
        Path(with_tools.id),
        Form(ApproveMcpToolsForm {
            company_id: fixture.company.id,
            expected_revision: with_tools.revision,
            tool_names: vec!["docs_search".into()],
            enable: Some("true".into()),
        }),
    )
    .await
    .expect("approve discovered MCP tools");
    assert_eq!(approve_1.status(), StatusCode::SEE_OTHER);

    let after_1 = env
        .mcp_use_cases
        .get(unit_lead, fixture.company.id, with_tools.id)
        .await
        .unwrap();
    assert!(after_1.enabled);
    assert_eq!(after_1.tool_grants.len(), 1);
    let reviewed = env
        .workflow
        .mcp_operations()
        .reviewed_mcp_operations(
            CompanyId::new(fixture.company.id),
            WorkflowActor::authenticated(unit_lead).unwrap(),
            McpOperationRead {
                connection: after_1.id,
                catalog_revision: after_1.revision,
                selection: McpOperationSelection::Exact(TypeName::parse("docs_search").unwrap()),
            },
        )
        .await
        .unwrap();
    assert_eq!(reviewed.operations.len(), 1);
    assert!(
        reviewed.operations[0].operation.approval_required,
        "approved MCP tools must default to require-approval"
    );

    // Re-approving at the new revision succeeds cleanly without 409 Conflict.
    let approve_2 = approve_mcp_tools(
        env.workspace(&fixture, unit_lead),
        Path(after_1.id),
        Form(ApproveMcpToolsForm {
            company_id: fixture.company.id,
            expected_revision: after_1.revision,
            tool_names: vec!["docs_search".into()],
            enable: Some("true".into()),
        }),
    )
    .await
    .expect("re-approve MCP tools without conflict");
    assert_eq!(approve_2.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn ac2_external_gateway_connect_import_cross_admin_disable_and_rbac() {
    use crate::entities::company_member::CompanyAccessRole;
    use axum::{Json, routing::get};

    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let mut env = TestEnv::build(fixture.persistence.clone(), fixture.config.clone());

    // Start a loopback mock gateway returning one read action and one write action.
    let mock_router = Router::new().route(
        "/api/v1/actions",
        get(|| async {
            Json(serde_json::json!({
                "apps": [{
                    "slug": "salesforce",
                    "display_name": "Salesforce",
                    "description": "CRM",
                    "actions": [
                        {
                            "app_slug": "salesforce",
                            "action_slug": "salesforce.list_accounts",
                            "display_name": "List Accounts",
                            "description": "Read accounts",
                            "method": "GET",
                            "path_template": "/api/v1/actions/salesforce.list_accounts/execute",
                            "input_schema": {"type": "object", "properties": {}, "additionalProperties": false},
                            "read_only": true
                        },
                        {
                            "app_slug": "salesforce",
                            "action_slug": "salesforce.create_lead",
                            "display_name": "Create Lead",
                            "description": "Create CRM lead",
                            "method": "POST",
                            "path_template": "/api/v1/actions/salesforce.create_lead/execute",
                            "input_schema": {
                                "type": "object",
                                "properties": {"email": {"type": "string"}},
                                "required": ["email"],
                                "additionalProperties": false
                            },
                            "read_only": false
                        }
                    ]
                }]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, mock_router).await.unwrap();
    });

    // Pure-BYOK gateway (no operator-level discovery key set).
    let composio = Arc::new(
        ExternalConnectorGateway::for_loopback_test(
            ExternalGatewayKind::Composio,
            None,
            format!("http://{addr}"),
            None,
            env.persistence.clone(),
            env.integrations.clone(),
            env.integration_bindings.clone(),
        )
        .unwrap(),
    );
    let mut gws = BTreeMap::new();
    gws.insert(ExternalGatewayKind::Composio, composio);
    env.external_gateways = Arc::new(gws);

    // Create a non-admin unit manager AND a second company admin (Admin B).
    let sales_unit = env.persistence.test_unit(fixture.company.id, "sales").await;
    let unit_lead = env
        .persistence
        .test_unit_lead(fixture.company.id, sales_unit)
        .await;
    let (admin_b, _) = crate::adapters::persistence::test_support::company_person(
        &env.persistence,
        fixture.company.id,
        CompanyAccessRole::Admin,
    )
    .await;

    // 1. Plain member, unit manager (non-admin), and stranger are refused from gateway connect AND do not see gateway UI.
    for non_admin in [fixture.member.id, unit_lead] {
        let page = integrations_page(
            env.workspace(&fixture, non_admin),
            Query(CatalogPageQuery {
                company_id: Some(fixture.company.id),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
        let (_, html) = response_text(page).await;
        assert!(!html.contains("external-connector-gateways"));
    }
    for denied in [fixture.member.id, unit_lead, fixture.stranger.id] {
        assert!(matches!(
            connect_external_gateway(
                env.workspace(&fixture, denied),
                Form(ConnectGatewayForm {
                    company_id: fixture.company.id,
                    gateway: "composio".into(),
                    slug: "denied-gw".into(),
                    api_key: SecretString::from("byok-secret".to_string()),
                }),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }

    // 2. Admin A (owner) sees gateway UI and connects BYOK Composio gateway.
    let admin_page = integrations_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, admin_html) = response_text(admin_page).await;
    assert!(admin_html.contains("external-connector-gateways"));

    let secret_key = "composio-byok-secret-do-not-echo";
    let conn_resp = connect_external_gateway(
        env.workspace(&fixture, fixture.owner.id),
        Form(ConnectGatewayForm {
            company_id: fixture.company.id,
            gateway: "composio".into(),
            slug: "composio-crm".into(),
            api_key: SecretString::from(secret_key.to_string()),
        }),
    )
    .await
    .expect("Admin A connects gateway");
    assert_eq!(conn_resp.status(), StatusCode::SEE_OTHER);

    let cid = CompanyId::new(fixture.company.id);
    let owner_actor = WorkflowActor::authenticated(fixture.owner.id).unwrap();
    let gw_conn = env
        .workflow
        .http_connections()
        .list_http(cid, owner_actor)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.slug.as_str() == "composio-crm")
        .expect("gateway HTTP connection created");
    assert!(gw_conn.enabled);

    // Reloading `/ui/integrations` renders the gateway anchor matching the connect redirect.
    let admin_after_connect = integrations_page(
        env.workspace(&fixture, fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(fixture.company.id),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (_, admin_after_connect_html) = response_text(admin_after_connect).await;
    assert!(
        admin_after_connect_html.contains(&format!(r#"id="gateway-connection-{}""#, gw_conn.id)),
        "gateway card must expose redirect anchor id"
    );

    // 3. Import: member/unit-lead/stranger refused; missing discovery key in pure-BYOK mode returns 400;
    //    supplying BYOK discovery key imports both actions with write defaulting to approval_required=true.
    for denied in [fixture.member.id, unit_lead, fixture.stranger.id] {
        assert!(matches!(
            import_gateway_actions(
                env.workspace(&fixture, denied),
                Path(gw_conn.id),
                Form(ImportGatewayActionsForm {
                    company_id: fixture.company.id,
                    action_slugs: vec!["salesforce.create_lead".into()],
                    action_slugs_csv: String::new(),
                    auto_approve_slugs: Vec::new(),
                    discovery_api_key: Some(SecretString::from(secret_key.to_string())),
                }),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }
    assert!(matches!(
        import_gateway_actions(
            env.workspace(&fixture, fixture.owner.id),
            Path(gw_conn.id),
            Form(ImportGatewayActionsForm {
                company_id: fixture.company.id,
                action_slugs: vec!["salesforce.create_lead".into()],
                action_slugs_csv: String::new(),
                auto_approve_slugs: Vec::new(),
                discovery_api_key: None,
            }),
        )
        .await,
        Err(AppError::BadRequest(_))
    ));
    let import_resp = import_gateway_actions(
        env.workspace(&fixture, fixture.owner.id),
        Path(gw_conn.id),
        Form(ImportGatewayActionsForm {
            company_id: fixture.company.id,
            action_slugs: Vec::new(),
            action_slugs_csv: "salesforce.list_accounts, salesforce.create_lead".into(),
            auto_approve_slugs: Vec::new(),
            discovery_api_key: Some(SecretString::from(secret_key.to_string())),
        }),
    )
    .await
    .expect("Admin A imports gateway actions");
    assert_eq!(import_resp.status(), StatusCode::SEE_OTHER);

    let imported_rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT name, approval_required FROM workflow_http_operations \
          WHERE company_id = $1 AND connection_id = $2 AND revoked_at IS NULL ORDER BY name ASC",
    )
    .bind(fixture.company.id)
    .bind(gw_conn.id)
    .fetch_all(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        imported_rows,
        vec![
            ("salesforce.create_lead".to_string(), true),
            ("salesforce.list_accounts".to_string(), false),
        ]
    );

    // 4. Disable: member/unit-lead/stranger refused; DIFFERENT company admin (Admin B!) cleanly
    //    disables Admin A's gateway, revokes the vault grant, and revokes all imported operations!
    for denied in [fixture.member.id, unit_lead, fixture.stranger.id] {
        assert!(matches!(
            disable_external_gateway(
                env.workspace(&fixture, denied),
                Path(gw_conn.id),
                Form(DisableGatewayForm {
                    company_id: fixture.company.id,
                    expected_revision: None,
                }),
            )
            .await,
            Err(AppError::NotFound(_))
        ));
    }

    let disable_resp = disable_external_gateway(
        env.workspace(&fixture, admin_b),
        Path(gw_conn.id),
        Form(DisableGatewayForm {
            company_id: fixture.company.id,
            expected_revision: None,
        }),
    )
    .await
    .expect("Admin B disables and revokes Admin A's gateway");
    assert_eq!(disable_resp.status(), StatusCode::SEE_OTHER);

    let after_disable = env
        .workflow
        .http_connections()
        .list_http(cid, owner_actor)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == gw_conn.id)
        .unwrap();
    assert!(!after_disable.enabled);

    let remaining_ops = env
        .workflow
        .http_connections()
        .list_http_operation_names(cid, owner_actor, gw_conn.id)
        .await
        .unwrap();
    assert!(
        remaining_ops.is_empty(),
        "all workflow_http_operations must be revoked on disable"
    );

    let enabled_grants: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration_use_grants \
          WHERE host_binding = $1 AND enabled = true",
    )
    .bind(format!("http/{}/{}", fixture.company.id, gw_conn.id))
    .fetch_one(env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(
        enabled_grants, 0,
        "vault use grant must be revoked even when a different admin disables the gateway"
    );

    server.abort();
}

#[path = "ui_integrations_google_tests.rs"]
pub(in crate::adapters::http::routes) mod google_tests;
