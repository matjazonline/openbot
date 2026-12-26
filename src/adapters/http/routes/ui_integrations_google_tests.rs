use super::*;
use crate::{
    adapters::{
        http::{routes::ui_vault_connect, session::SessionAuthority},
        integrations::oauth_engine::OAuthHttpClient,
        mcp::{HttpMcpClient, preparation_test_server::Server},
        persistence::integrations::renewal_tests::server::{Reply, TokenServer},
    },
    application::{
        integrations::{manifests::GMAIL_MCP_ENDPOINT, screening, *},
        use_cases::integration_binding::{BindingKind, BindingProposal, ProposeBinding},
        workflow::mcp::{GoogleCatalogReview, GoogleToolReview},
    },
    domain::{
        integrations::{
            AccountId, AppPolicyDigest, AuthorizationRevision, ConnectAttemptId, ConnectedAccount,
        },
        workflow::{
            ExecutionId, ResourceName, RunId, RuntimeResourceId, TriggerId, TriggerRef,
            TriggerSource, VersionId, WorkflowBindingId, WorkflowId,
        },
    },
    entities::{
        correlation::CorrelationId,
        mcp::{CompanyMcpConnection, McpAuth, McpDiscoveredTool},
    },
    infra::config::IntegrationOAuthConfig,
};
use serde_json::json;

const READ: &str = "https://www.googleapis.com/auth/gmail.messages.readonly";
const APP: &str = "gmail_mcp-read_only";
const SLUG: &str = "gmail-fixture";
const DRAFT_APP: &str = "gmail_mcp-reply_draft";
const CALENDAR_APP: &str = "calendar_mcp-read_only";
const CALENDAR_BOOKING_APP: &str = "calendar_mcp-create_event";
const SHEETS_APP: &str = "sheets_mcp";
const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const CALENDAR_SCOPES: &str = "https://www.googleapis.com/auth/calendar.events.readonly https://www.googleapis.com/auth/calendar.events.freebusy";

struct Journey {
    _db: crate::adapters::persistence::test_support::OwnDatabase,
    fixture: Fixture,
    env: TestEnv,
    token: TokenServer,
    mcp: Arc<HttpMcpClient>,
    server: Server,
    owner: VerifiedOwner,
    engine: WorkflowEngine,
    headers: axum::http::HeaderMap,
    app: AppId,
    endpoint: &'static str,
}

enum FixtureRole {
    MigrationOwner,
    Runtime,
}

impl Journey {
    async fn new() -> Self {
        Box::pin(Self::for_app(APP)).await
    }

    async fn for_app(app: &'static str) -> Self {
        Box::pin(Self::with_endpoint(app, None)).await
    }

    async fn with_endpoint(app: &'static str, extra: Option<(&str, &str)>) -> Self {
        Box::pin(Self::with_gateway_fault(app, extra, None)).await
    }

    async fn with_gateway_fault(
        app: &'static str,
        extra: Option<(&str, &str)>,
        wire: Option<crate::application::integrations::wire::test_transport::Fault>,
    ) -> Self {
        Box::pin(Self::with_role(
            app,
            extra,
            wire,
            FixtureRole::MigrationOwner,
        ))
        .await
    }

    async fn with_role(
        app: &'static str,
        extra: Option<(&str, &str)>,
        wire: Option<crate::application::integrations::wire::test_transport::Fault>,
        role: FixtureRole,
    ) -> Self {
        use crate::application::integrations::manifests::{
            CALENDAR_MCP_ENDPOINT, SHEETS_MCP_ENDPOINT,
        };
        let (endpoint, scopes, names): (_, _, &[_]) = match app {
            SHEETS_APP => (
                SHEETS_MCP_ENDPOINT,
                DRIVE_FILE_SCOPE.to_owned(),
                &[
                    "get_spreadsheet",
                    "get_values",
                    "append_values",
                    "update_values",
                    "update_formulas",
                ],
            ),
            CALENDAR_APP => (
                CALENDAR_MCP_ENDPOINT,
                CALENDAR_SCOPES.to_owned(),
                &["list_events"],
            ),
            CALENDAR_BOOKING_APP => (
                CALENDAR_MCP_ENDPOINT,
                "https://www.googleapis.com/auth/calendar.events".to_owned(),
                &["suggest_time", "create_event"],
            ),
            DRAFT_APP => (
                GMAIL_MCP_ENDPOINT,
                format!("{READ} https://www.googleapis.com/auth/gmail.drafts.create"),
                &["create_draft", "get_message"],
            ),
            _ => (
                GMAIL_MCP_ENDPOINT,
                READ.to_owned(),
                &["get_message", "send_message"],
            ),
        };
        let db = own_database().await.expect("disposable PostgreSQL");
        let pool = match role {
            FixtureRole::MigrationOwner => db.pool.clone(),
            FixtureRole::Runtime => Box::pin(calendar_tests::runtime_pool(&db.pool)).await,
        };
        let fixture = Fixture::with_pool(pool).await;
        let mut env = TestEnv::build(fixture.persistence.clone(), fixture.config.clone());
        let oauth = IntegrationOAuthConfig::from_lookup(|key| match key {
            "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => Some("google-client-fixture".into()),
            "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET" => Some("client-secret-sentinel".into()),
            _ => None,
        })
        .unwrap();
        let token = TokenServer::new().await;
        *token.state.reply.lock().unwrap() = Reply::Json(json!({
            "access_token":"fixture-google-bearer", "refresh_token":"fixture-refresh",
            "expires_in":3600,"token_type":"Bearer","scope":format!("openid email {scopes}"),
        }));
        let offered = names.iter().map(|&name| McpDiscoveredTool {
            name: McpToolName::try_from(name.to_owned()).unwrap(),
            description: "Fixture <metadata>".into(),
            input_schema: if name == "list_events" {
                serde_json::from_str::<serde_json::Value>(calendar_tests::LIST).unwrap()["reviewed_tools"]["list_events"]["input_schema"].clone()
            } else if name == "get_spreadsheet" {
                json!({"type":"object","properties":{"spreadsheetId":{"type":"string"},"includeGridData":{"type":"boolean"}},"required":["spreadsheetId"],"additionalProperties":false})
            } else if name == "get_values" {
                json!({"type":"object","properties":{"spreadsheetId":{"type":"string"},"range":{"type":"string"}},"required":["spreadsheetId","range"],"additionalProperties":false})
            } else if matches!(name, "append_values" | "update_values") {
                json!({"type":"object","properties":{"spreadsheetId":{"type":"string"},"range":{"type":"string"},"values":{"type":"array","items":{"type":"array"}}},"required":["spreadsheetId","range","values"],"additionalProperties":false})
            } else if name == "create_draft" {
                json!({"type":"object","properties":{"replyToMessageId":{"type":"string"},"to":{"type":"array","items":{"type":"string"}},"subject":{"type":"string"},"body":{"type":"string"}},"required":["replyToMessageId","to","subject","body"],"additionalProperties":false})
            } else {
                json!({"type":"object","properties":{"messageId":{"type":"string"},"messageFormat":{"const":"PLAIN_TEXT"}},"required":["messageId","messageFormat"],"additionalProperties":false})
            },
            output_schema: Some(if name == "get_spreadsheet" {
                json!({"type":"object","properties":{"spreadsheetId":{"type":"string"},"properties":{"type":"object","properties":{"title":{"type":"string"}},"required":["title"]}},"required":["spreadsheetId","properties"]})
            } else {
                json!({"type":"object"})
            }),
        }).collect();
        let server = Server::google_fixture(
            false,
            offered,
            json!({"content":[],"structuredContent":{"id":"m1","threadId":"t1","sender":"other@example.test","subject":"Synthetic","plaintextBody":"Fixture message"}}),
        )
        .await;
        let mcp = Arc::new(HttpMcpClient::for_scripted_endpoints(
            std::iter::once((endpoint, server.url.as_str())).chain(extra),
        ));
        let services = crate::infra::integrations::services_with_scripted_oauth(
            &env.persistence,
            &env.config,
            &oauth,
            Arc::new(OAuthHttpClient::scripted(
                token.url.clone(),
                Some(token.url.replace("/token", "/identity")),
            )),
            mcp.clone(),
        )
        .unwrap();
        let sessions = SessionAuthority::new(&env.config, env.persistence.clone());
        let cookie = sessions.cookie(&fixture.member).await.unwrap();
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("session={}", cookie.value()).parse().unwrap(),
        );
        let owner = ui_vault_connect::browser(&sessions, &headers)
            .await
            .unwrap();
        env.catalog = services.catalog;
        env.integrations = services.gateway;
        let worker_integrations: Arc<dyn ExecutionGateway> = match wire {
            Some(fault) => Arc::new(
                crate::application::integrations::wire::test_transport::SerializationGateway::new(
                    env.integrations.clone(),
                    owner.owner().clone(),
                    fault,
                ),
            ),
            None => env.integrations.clone(),
        };
        env.integration_bindings = services.bindings;
        env.mcp_use_cases = Arc::new(McpUseCases::new(
            env.persistence.clone(),
            env.persistence.clone(),
            env.persistence.clone(),
            mcp.clone(),
            services.discovery,
        ));
        let knowledge = Arc::new(KnowledgeLibrary::new(
            env.persistence.clone(),
            Arc::new(DummyEmbedder),
        ));
        let engine = WorkflowEngine::new(
            env.persistence.as_ref().clone(),
            WorkflowEngineSetup {
                integrations: worker_integrations,
                config: &env.config,
                composer: DeliveryComposer::new(
                    Arc::new(
                        TransportRenderers::new()
                            .register(Arc::new(
                                crate::adapters::protocols::email::EmailRenderer::new(
                                    &env.config.app_domain_name,
                                ),
                            ))
                            .unwrap(),
                    ),
                    env.persistence.clone(),
                ),
                mcp_client: mcp.clone(),
                monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
                slots: 1,
                knowledge,
                http_destinations: HttpDestinationPolicy::default(),
                delivery_wakeups: None,
                card_app_catalog: Some(services.card_app_catalog),
            },
        )
        .unwrap();
        env.workflow = engine.services();
        Self {
            _db: db,
            fixture,
            env,
            token,
            mcp,
            server,
            owner,
            engine,
            headers,
            app: AppId::parse(app).unwrap(),
            endpoint,
        }
    }

    fn app() -> AppId {
        AppId::parse(APP).unwrap()
    }

    fn acceptance() -> Option<AppPolicyDigest> {
        Some(AppPolicyDigest::parse(screening::disclosure_digest()).unwrap())
    }

    fn start(&self, accepted: Option<AppPolicyDigest>) -> BeginConnect {
        BeginConnect {
            app: self.app.clone(),
            config: crate::domain::integrations::AuthConfigId::parse(self.app.as_str()).unwrap(),
            requested_capabilities: RequestedCapabilities::try_from(
                match self.app.as_str() {
                    SHEETS_APP => vec!["sheets.read", "sheets.write"],
                    CALENDAR_APP => vec!["calendar.read"],
                    CALENDAR_BOOKING_APP => vec!["calendar.read", "calendar.create"],
                    DRAFT_APP => vec!["gmail.read", "gmail.draft"],
                    _ => vec!["gmail.read"],
                }
                .into_iter()
                .map(|name| crate::domain::integrations::Capability::parse(name).unwrap())
                .collect::<Vec<_>>(),
            )
            .unwrap(),
            return_target: SafeReturnTarget::parse("/ui/profile/vault".into()).unwrap(),
            reconnect: None,
            screening_acceptance: accepted,
        }
    }

    async fn account(&self) -> ConnectedAccount {
        self.connect_account(self.start(Self::acceptance())).await
    }

    async fn connect_account(&self, command: BeginConnect) -> ConnectedAccount {
        Box::pin(self.connect_account_scoped(command, None)).await
    }

    async fn connect_account_scoped(
        &self,
        command: BeginConnect,
        scopes: Option<&str>,
    ) -> ConnectedAccount {
        let router = consent_router(self);
        let start = send_form(
            &router,
            &self.headers,
            "POST",
            &format!("/ui/profile/vault/apps/{}/connect", command.app.as_str()),
            account_connect_form(&command),
        )
        .await;
        assert_eq!(start.status(), StatusCode::OK);
        let url = url::Url::parse(start.headers()["hx-redirect"].to_str().unwrap()).unwrap();
        if let Some(expected) = scopes {
            let actual = url.query_pairs().find(|(key, _)| key == "scope").unwrap().1;
            assert_eq!(
                actual.split_whitespace().collect::<BTreeSet<_>>(),
                expected.split_whitespace().collect::<BTreeSet<_>>(),
            );
        }
        let target = complete_oauth_browser(&router, &self.headers, &url).await;
        let id = Uuid::parse_str(target.rsplit('/').next().unwrap()).unwrap();
        let finished = self
            .env
            .integrations
            .get_connect_attempt(&self.owner, ConnectAttemptId::new(id))
            .await
            .unwrap();
        assert_eq!(finished.status, ConnectStatus::Connected);
        self.env
            .integrations
            .get_account(&self.owner, finished.account.unwrap())
            .await
            .unwrap()
    }

    async fn install(&self, user: Uuid, unit_id: Uuid) -> AppResult<Response> {
        install_google_mcp(
            self.env.workspace(&self.fixture, user),
            Form(InstallGoogleMcpForm {
                company_id: self.fixture.company.id,
                unit_id,
                entry_id: self.app.as_str().into(),
                slug: match self.app.as_str() {
                    SHEETS_APP => "sheets-fixture",
                    DRAFT_APP => "gmail-draft-fixture",
                    CALENDAR_APP => "calendar-read-fixture",
                    CALENDAR_BOOKING_APP => "calendar-booking-fixture",
                    _ => SLUG,
                }
                .into(),
            }),
        )
        .await
    }

    async fn current(&self, id: Uuid) -> CompanyMcpConnection {
        self.env
            .mcp_use_cases
            .get(self.fixture.owner.id, self.fixture.company.id, id)
            .await
            .unwrap()
    }

    async fn pending(&self) -> CompanyMcpConnection {
        let unit = self
            .env
            .persistence
            .test_root_unit(self.fixture.company.id)
            .await;
        let installed = self.install(self.fixture.owner.id, unit).await.unwrap();
        let location = installed.headers()[header::LOCATION].to_str().unwrap();
        let id = Uuid::parse_str(location.rsplit('/').next().unwrap()).unwrap();
        self.current(id).await
    }

    async fn discover(
        &self,
        pending: &CompanyMcpConnection,
    ) -> (CompanyMcpConnection, ConnectedAccount) {
        let account = self.account().await;
        let catalogue = Box::pin(self.discover_account(pending, &account)).await;
        (catalogue, account)
    }

    async fn discover_account(
        &self,
        pending: &CompanyMcpConnection,
        account: &ConnectedAccount,
    ) -> CompanyMcpConnection {
        let proposal = self.proposal(pending).await;
        self.confirm(proposal.id, account, Self::acceptance())
            .await
            .unwrap();
        self.env
            .mcp_use_cases
            .refresh_google(self.fixture.member.id, self.owner.clone(), proposal.id)
            .await
            .unwrap()
    }

    async fn reviewed(&self) -> (CompanyMcpConnection, ConnectedAccount) {
        let pending = self.pending().await;
        let (catalogue, account) = self.discover(&pending).await;
        let tool = match self.app.as_str() {
            CALENDAR_APP => "list_events",
            DRAFT_APP => "create_draft",
            _ => "get_message",
        };
        self.env
            .workflow
            .mcp_operations()
            .review_google_catalog(
                CompanyId::new(self.fixture.company.id),
                WorkflowActor::authenticated(self.fixture.owner.id).unwrap(),
                GoogleCatalogReview {
                    connection: pending.id,
                    catalog_revision: catalogue.revision,
                    tools: vec![GoogleToolReview {
                        name: tool.to_owned().try_into().unwrap(),
                        expected_version: None,
                        approval_required: tool == "create_draft",
                    }],
                    sheet_grants: Vec::new(),
                },
            )
            .await
            .unwrap();
        (self.current(pending.id).await, account)
    }

    async fn proposal(&self, current: &CompanyMcpConnection) -> BindingProposal {
        self.env
            .integration_bindings
            .propose(
                self.fixture.owner.id,
                ProposeBinding {
                    company: current.company_id,
                    connection: current.id,
                    kind: BindingKind::Mcp,
                    app: self.app.clone(),
                    expected_revision: current.revision,
                },
            )
            .await
            .unwrap()
    }

    async fn confirm(
        &self,
        id: Uuid,
        account: &ConnectedAccount,
        digest: Option<AppPolicyDigest>,
    ) -> AppResult<crate::domain::integrations::authority::UseGrant> {
        self.env
            .integration_bindings
            .confirm_screened(
                self.owner.clone(),
                id,
                account.id,
                account.authorization_revision,
                digest,
            )
            .await
    }
}

#[tokio::test]
async fn gmail_mcp_consent_disabled_install_to_review() {
    let journey = Box::pin(Journey::new()).await;
    let f = &journey.fixture;
    let response = integrations_page(
        journey.env.workspace(f, f.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(f.company.id),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (status, page) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("gmail_mcp") && page.contains(READ));
    assert!(
        page.contains(r#"action="/ui/integrations/google-mcp/install""#),
        "configured first-party Gmail MCP must offer disabled install without a public directory"
    );
    let unit = journey.env.persistence.test_root_unit(f.company.id).await;
    let foreign = journey.env.persistence.test_root_unit(f.foreign.id).await;
    assert!(journey.install(f.owner.id, foreign).await.is_err());
    assert!(journey.install(f.member.id, unit).await.is_err());
    let response = journey.install(f.owner.id, unit).await.unwrap();
    let destination = response.headers()[header::LOCATION].to_str().unwrap();
    let id = Uuid::parse_str(destination.rsplit('/').next().unwrap()).unwrap();
    assert_eq!(
        destination,
        format!(
            "/ui/companies/{}/connection-credentials/mcp/{id}",
            f.company.id
        )
    );
    assert!(
        journey.install(f.owner.id, unit).await.is_err(),
        "slug collision"
    );
    let pending = journey.current(id).await;
    assert!(
        !pending.enabled && pending.tool_grants.is_empty() && pending.discovered_tools.is_empty()
    );
    assert_eq!(pending.auth, McpAuth::None);
    let account = journey.account().await;
    let proposal = journey.proposal(&pending).await;

    assert!(journey.confirm(proposal.id, &account, None).await.is_err());
    assert!(
        journey
            .confirm(
                proposal.id,
                &account,
                Some(AppPolicyDigest::parse("0".repeat(64)).unwrap())
            )
            .await
            .is_err()
    );
    let sessions = SessionAuthority::new(&journey.env.config, journey.env.persistence.clone());
    let owner_cookie = sessions.cookie(&f.owner).await.unwrap();
    let mut wrong_headers = axum::http::HeaderMap::new();
    wrong_headers.insert(
        header::COOKIE,
        format!("session={}", owner_cookie.value()).parse().unwrap(),
    );
    let (status, _) = form_request(
        &consent_router(&journey),
        &wrong_headers,
        "POST",
        &format!("/ui/profile/vault/binding-proposals/{}", proposal.id),
        &[
            (
                "account_revision",
                &format!(
                    "{}:{}",
                    account.id.as_uuid(),
                    account.authorization_revision.get()
                ),
            ),
            ("screening_acceptance", &screening::disclosure_digest()),
        ],
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );

    let grant = journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let replay = journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    assert_eq!(grant.revision, replay.revision);
    let discovering = journey.current(id).await;
    assert!(!discovering.enabled && discovering.tool_grants.is_empty());
    assert!(
        journey
            .env
            .mcp_use_cases
            .refresh(
                f.owner.id,
                &discovering,
                verified_owner(&AuthenticatedUser { id: f.owner.id }),
            )
            .await
            .is_err(),
        "manager cannot borrow the owner's discovery authority"
    );

    let (a, b) = tokio::join!(
        journey
            .env
            .mcp_use_cases
            .refresh_google(f.member.id, journey.owner.clone(), proposal.id),
        journey
            .env
            .mcp_use_cases
            .refresh_google(f.member.id, journey.owner.clone(), proposal.id),
    );
    assert_ne!(
        a.is_ok(),
        b.is_ok(),
        "one catalogue may save the successor revision"
    );
    let discovered = journey.current(id).await;
    assert!(!discovered.enabled && discovered.tool_grants.is_empty());
    assert_eq!(discovered.discovered_tools.len(), 1);
    assert_eq!(discovered.discovered_tools[0].name.as_str(), "get_message");
    assert_eq!(journey.server.counts().calls, 0);
    assert_eq!(journey.token.calls(), 1, "discovery used the fresh bearer");

    let operation = journey.env.workflow.mcp_operations();
    let review = |name: &str, approval_required| GoogleCatalogReview {
        connection: id,
        catalog_revision: discovered.revision,
        tools: vec![GoogleToolReview {
            name: McpToolName::try_from(name.to_owned()).unwrap(),
            expected_version: None,
            approval_required,
        }],
        sheet_grants: Vec::new(),
    };
    let company = CompanyId::new(f.company.id);
    let manager = WorkflowActor::authenticated(f.owner.id).unwrap();
    assert!(
        operation
            .review_google_catalog(company, manager, review("send_message", true))
            .await
            .is_err()
    );
    assert!(
        operation
            .review_google_catalog(company, manager, review("get_message", true))
            .await
            .is_err()
    );
    let (a, b) = tokio::join!(
        operation.review_google_catalog(company, manager, review("get_message", false)),
        operation.review_google_catalog(company, manager, review("get_message", false)),
    );
    assert_ne!(
        a.is_ok(),
        b.is_ok(),
        "one review may save the successor revision"
    );
    let reviewed = journey.current(id).await;
    assert!(!reviewed.enabled && reviewed.tool_grants.len() == 1);
    let final_consent = journey.proposal(&reviewed).await;
    assert_eq!(
        final_consent
            .reviewed_tools
            .iter()
            .map(|tool| &tool.name)
            .collect::<Vec<_>>(),
        reviewed.tool_grants.iter().collect::<Vec<_>>(),
    );
    assert!(
        journey
            .confirm(final_consent.id, &account, None)
            .await
            .is_err()
    );
    let active = journey
        .confirm(final_consent.id, &account, Journey::acceptance())
        .await
        .unwrap();
    assert!(journey.current(id).await.enabled);
    assert_ne!(
        active.id, grant.id,
        "discovery and final consent bind different grants"
    );
    assert_eq!(
        journey
            .confirm(final_consent.id, &account, Journey::acceptance())
            .await
            .unwrap()
            .revision,
        active.revision
    );
    assert_eq!(journey.server.counts().calls, 0);
    assert!(
        journey
            .env
            .mcp_use_cases
            .refresh_google(f.member.id, journey.owner.clone(), proposal.id)
            .await
            .is_err(),
        "the discovery grant cannot replace a committed final consent"
    );
    let run = admit_fixture(
        &journey.env.workflow,
        f,
        "mcp.call",
        json!({
            "connection":{"literal":"mail"},
            "tool":{"literal":"get_message"},
            "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
        }),
        Some(id),
    )
    .await;
    drive_fixture(&journey, run).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(f.company.id)
            .bind(run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(state, "succeeded");
    assert_eq!(journey.server.counts().calls, 1);
    assert_eq!(journey.token.calls(), 1);
    crate::application::services::mcp_client::McpClient::shutdown(journey.mcp.as_ref())
        .await
        .unwrap();
}

#[derive(Clone)]
struct ConsentRoutes {
    gateway: Arc<dyn IntegrationGateway>,
    bindings: Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>,
    sessions: Arc<SessionAuthority>,
    cards: crate::adapters::http::routes::ui_vault_cards::VaultCardServices,
}

impl axum::extract::FromRef<ConsentRoutes> for Arc<dyn IntegrationGateway> {
    fn from_ref(state: &ConsentRoutes) -> Self {
        state.gateway.clone()
    }
}
impl axum::extract::FromRef<ConsentRoutes>
    for Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>
{
    fn from_ref(state: &ConsentRoutes) -> Self {
        state.bindings.clone()
    }
}
impl axum::extract::FromRef<ConsentRoutes> for Arc<SessionAuthority> {
    fn from_ref(state: &ConsentRoutes) -> Self {
        state.sessions.clone()
    }
}
impl axum::extract::FromRef<ConsentRoutes>
    for crate::adapters::http::routes::ui_vault_cards::VaultCardServices
{
    fn from_ref(state: &ConsentRoutes) -> Self {
        state.cards.clone()
    }
}

fn consent_router(journey: &Journey) -> Router {
    consent_router_with_bindings(journey, journey.env.integration_bindings.clone())
}

fn consent_router_with_bindings(
    journey: &Journey,
    bindings: Arc<dyn crate::application::use_cases::integration_binding::IntegrationBindings>,
) -> Router {
    use crate::adapters::http::{
        auth,
        routes::{ui_vault_bindings, ui_vault_cards},
    };
    let sessions = Arc::new(SessionAuthority::new(
        &journey.env.config,
        journey.env.persistence.clone(),
    ));
    let state = ConsentRoutes {
        gateway: journey.env.integrations.clone(),
        bindings: bindings.clone(),
        sessions: sessions.clone(),
        cards: ui_vault_cards::VaultCardServices {
            sessions: sessions.clone(),
            app_domain: journey.env.config.app_domain_name.clone(),
            connect_sessions: journey.env.persistence.clone(),
            company_use_cases: journey.fixture.companies.clone(),
            integrations: journey.env.integrations.clone(),
            integration_bindings: bindings,
            workflow: journey.env.workflow.clone(),
        },
    };
    ui_vault_bindings::router()
        .route(
            "/ui/profile/vault/{id}",
            axum::routing::get(crate::adapters::http::routes::ui_vault::detail),
        )
        .merge(ui_vault_cards::router())
        .merge(ui_vault_connect::router())
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(
            sessions,
            auth::require_auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            journey.env.config.clone(),
            crate::adapters::http::security::browser_security,
        ))
}

fn account_connect_form(command: &BeginConnect) -> String {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("return_target", command.return_target.as_str());
    if let Some(screening) = &command.screening_acceptance {
        form.append_pair("screening_acceptance", screening.as_str());
    }
    if let Some(target) = command.reconnect {
        form.append_pair("account", &target.account.as_uuid().to_string());
        form.append_pair("authorization", &target.authorization.get().to_string());
    }
    form.finish()
}

async fn complete_oauth_browser(
    router: &Router,
    headers: &axum::http::HeaderMap,
    authorization: &url::Url,
) -> String {
    let state = authorization
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("state", &state)
        .append_pair("code", "fixture-code")
        .finish();
    let callback = send_form(
        router,
        headers,
        "GET",
        &format!("/auth/integrations/google/callback?{query}"),
        String::new(),
    )
    .await;
    assert_eq!(callback.status(), StatusCode::SEE_OTHER);
    let target = callback.headers()[header::LOCATION].to_str().unwrap();
    assert!(
        target.starts_with("/ui/profile/vault/connect-attempts/"),
        "{target}"
    );
    target.to_owned()
}

async fn form_request(
    router: &Router,
    headers: &axum::http::HeaderMap,
    method: &str,
    path: &str,
    fields: &[(&str, &str)],
) -> (StatusCode, String) {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish();
    response_text(send_form(router, headers, method, path, body).await).await
}

async fn send_form(
    router: &Router,
    headers: &axum::http::HeaderMap,
    method: &str,
    path: &str,
    body: String,
) -> Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::HOST, "localhost")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(body))
        .unwrap();
    request.headers_mut().extend(headers.clone());
    router.clone().oneshot(request).await.unwrap()
}

async fn owner_headers(
    journey: &Journey,
    user: &crate::entities::user::User,
) -> axum::http::HeaderMap {
    let sessions = SessionAuthority::new(&journey.env.config, journey.env.persistence.clone());
    let cookie = sessions.cookie(user).await.unwrap();
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::COOKIE,
        format!("session={}", cookie.value()).parse().unwrap(),
    );
    headers
}

async fn consent_state(journey: &Journey, proposal: Uuid, run: Option<Uuid>) -> serde_json::Value {
    sqlx::query_scalar(
        "SELECT jsonb_build_array(
            to_jsonb(proposal), to_jsonb(connection),
            (SELECT jsonb_agg(jsonb_build_array(id,revision,enabled) ORDER BY id)
               FROM integration_use_grants WHERE host_binding IN (
                 'mcp/'||proposal.company_id::text||'/'||connection.id::text,
                 'mcp-discovery/'||proposal.company_id::text||'/'||connection.id::text)),
            (SELECT count(*) FROM workflow_wait_events WHERE company_id=proposal.company_id AND run_id=$2),
            (SELECT count(*) FROM workflow_executions WHERE company_id=proposal.company_id AND run_id=$2 AND step_id='finish'))
         FROM integration_binding_proposals AS proposal
         JOIN company_mcp_connections AS connection ON connection.company_id=proposal.company_id AND connection.id=proposal.connection_id
         WHERE proposal.id=$1",
    ).bind(proposal).bind(run).fetch_one(journey.env.persistence.pool()).await.unwrap()
}

#[tokio::test]
async fn gmail_mcp_consent_g07_acceptance() {
    for (app, scopes) in [(APP, READ), (CALENDAR_APP, CALENDAR_SCOPES)] {
        let journey = Box::pin(Journey::for_app(app)).await;
        Box::pin(screened_forms(&journey, scopes)).await;
    }
}

async fn screened_forms(journey: &Journey, scopes: &str) {
    let router = consent_router(journey);
    let account = journey.account().await;
    let pending = journey.pending().await;
    let discovery = journey.proposal(&pending).await;
    let proposal_url = format!("/ui/profile/vault/binding-proposals/{}", discovery.id);
    let (status, page) = form_request(&router, &journey.headers, "GET", &proposal_url, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let digest = screening::disclosure_digest();
    assert!(page.contains(&digest) && page.contains("Allow tool discovery"));
    let account_id = account.id.as_uuid().to_string();
    let authorization = account.authorization_revision.get().to_string();
    let revision = format!("{account_id}:{authorization}");
    let baseline = consent_state(journey, discovery.id, None).await;
    let reconnect_url = format!("/ui/profile/vault/apps/{}/connect", journey.app.as_str());
    for stale in [None, Some("0".repeat(64))] {
        let mut fields = vec![("account_revision", revision.as_str())];
        let mut reconnect = vec![
            ("account", account_id.as_str()),
            ("authorization", authorization.as_str()),
        ];
        if let Some(value) = &stale {
            fields.push(("screening_acceptance", value));
            reconnect.push(("screening_acceptance", value));
        }
        let (status, _) =
            form_request(&router, &journey.headers, "POST", &proposal_url, &fields).await;
        assert!(status.is_client_error(), "{status}");
        let (status, _) = form_request(
            &router,
            &journey.headers,
            "POST",
            &reconnect_url,
            &reconnect,
        )
        .await;
        assert!(status.is_client_error(), "{status}");
        assert_eq!(consent_state(journey, discovery.id, None).await, baseline);
    }
    let (status, _) = form_request(
        &router,
        &journey.headers,
        "POST",
        &proposal_url,
        &[
            ("account_revision", &revision),
            ("screening_acceptance", &digest),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let found = journey
        .env
        .mcp_use_cases
        .refresh_google(
            journey.fixture.member.id,
            journey.owner.clone(),
            discovery.id,
        )
        .await
        .unwrap();
    let reviewed = review_first(journey, &found).await;
    Box::pin(screened_card(
        journey, &router, &reviewed, &revision, &digest, scopes,
    ))
    .await;
}

async fn review_first(journey: &Journey, catalogue: &CompanyMcpConnection) -> CompanyMcpConnection {
    let tool = &catalogue.discovered_tools[0].name;
    journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            CompanyId::new(journey.fixture.company.id),
            WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
            GoogleCatalogReview {
                connection: catalogue.id,
                catalog_revision: catalogue.revision,
                tools: vec![GoogleToolReview {
                    name: tool.clone(),
                    expected_version: None,
                    approval_required: tool.as_str() == "create_draft",
                }],
                sheet_grants: Vec::new(),
            },
        )
        .await
        .unwrap();
    journey.current(catalogue.id).await
}

async fn screened_card(
    journey: &Journey,
    router: &Router,
    reviewed: &CompanyMcpConnection,
    revision: &str,
    digest: &str,
    scopes: &str,
) {
    use crate::domain::entities::transport::InteractivePrompt;
    let proposal = journey.proposal(reviewed).await;
    let proposal_url = format!("/ui/profile/vault/binding-proposals/{}", proposal.id);
    let stale = "0".repeat(64);
    let before = consent_state(journey, proposal.id, None).await;
    for fields in [
        vec![("account_revision", revision)],
        vec![
            ("account_revision", revision),
            ("screening_acceptance", stale.as_str()),
        ],
    ] {
        let (status, _) =
            form_request(router, &journey.headers, "POST", &proposal_url, &fields).await;
        assert!(status.is_client_error(), "{status}");
        assert_eq!(consent_state(journey, proposal.id, None).await, before);
    }

    let f = &journey.fixture;
    let mut inputs = json!({
        "app":{"literal":journey.app},"destination":{"literal":journey.endpoint},
        "proposal_id":{"literal":proposal.id},"recipient_user_id":{"literal":f.member.id},
    });
    if journey.app.as_str() == CALENDAR_APP {
        inputs["scopes"] = json!({"literal":["misleading-author-scope"]});
    }
    let run = admit_fixture(
        &journey.env.workflow,
        f,
        "integration.request_connect",
        inputs,
        None,
    )
    .await;
    drive_fixture(journey, run).await;
    let (prompt, correlation): (sqlx::types::Json<InteractivePrompt>, String) = sqlx::query_as(
        "SELECT message.interactive_prompt,card.correlation FROM workflow_integration_card_waits AS card
         JOIN messages AS message ON message.company_id=card.company_id AND message.id=card.message_id
         WHERE card.company_id=$1 AND card.run_id=$2",
    ).bind(f.company.id).bind(run).fetch_one(journey.env.persistence.pool()).await.unwrap();
    let link = prompt.0.actions[0].action_url.as_deref().unwrap();
    let url = url::Url::parse(&format!("https://example.test{link}")).unwrap();
    let expected_scopes = format!("openid email {scopes}");
    assert_eq!(
        url.query_pairs()
            .find(|(key, _)| key == "scopes")
            .unwrap()
            .1,
        expected_scopes
    );
    let shown = serde_json::to_string(&prompt.0.metadata).unwrap();
    assert!(
        shown.contains(&expected_scopes.replace(' ', ", "))
            && !shown.contains("misleading-author-scope")
    );
    let (status, page) = form_request(router, &journey.headers, "GET", link, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        page.contains(&expected_scopes)
            && page.contains(digest)
            && !page.contains("misleading-author-scope")
    );
    let card_session = page
        .split_once("name=\"card_session\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let company = f.company.id.to_string();
    let run_id = run.to_string();
    let proposal_id = proposal.id.to_string();
    let mut fields = vec![
        ("company_id", company.as_str()),
        ("app", journey.app.as_str()),
        ("destination", journey.endpoint),
        ("run_id", run_id.as_str()),
        ("correlation", correlation.as_str()),
        ("proposal_id", proposal_id.as_str()),
        ("card_session", card_session),
        ("account_revision", revision),
    ];
    let path = "/ui/profile/vault/connect/confirm";
    let stale = "0".repeat(64);
    let before = consent_state(journey, proposal.id, Some(run)).await;
    for acceptance in [None, Some(stale.as_str())] {
        if let Some(value) = acceptance {
            fields.push(("screening_acceptance", value));
        }
        let (status, _) = form_request(router, &journey.headers, "POST", path, &fields).await;
        assert!(status.is_client_error(), "{status}");
        assert_eq!(consent_state(journey, proposal.id, Some(run)).await, before);
    }
    fields.last_mut().unwrap().1 = digest;
    let (status, _) = form_request(router, &journey.headers, "POST", path, &fields).await;
    assert_eq!(status, StatusCode::OK);
    assert!(journey.current(reviewed.id).await.enabled);
    let after = consent_state(journey, proposal.id, Some(run)).await;
    assert_eq!((&after[3], &after[4]), (&json!(1), &json!(1)));
    let (account, auth) = revision.split_once(':').unwrap();
    let altered = format!("{account}:{}", auth.parse::<i64>().unwrap() + 1);
    fields
        .iter_mut()
        .find(|(key, _)| *key == "account_revision")
        .unwrap()
        .1 = &altered;
    let (status, _) = form_request(router, &journey.headers, "POST", path, &fields).await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(consent_state(journey, proposal.id, Some(run)).await, after);
    let published_probe = || {
        Box::pin(prepare_fixture(
            &journey.env.workflow,
            f,
            "mcp.call",
            json!({
                "connection":{"literal":"mail"},"tool":{"literal":reviewed.tool_grants[0]},
                "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
            }),
            Some(reviewed.id),
        ))
    };
    let probe = published_probe().await;
    journey
        .env
        .workflow
        .definitions(vec![], probe.selections)
        .publish(probe.publish)
        .await
        .unwrap();
    let account_id = Uuid::parse_str(account).unwrap();
    let account_rev = AuthorizationRevision::new(auth.parse().unwrap()).unwrap();
    for digest_drift in [None, Some(stale.as_str())] {
        sqlx::query("UPDATE integration_accounts SET screening_acceptance=$2 WHERE id=$1")
            .bind(account_id)
            .bind(digest_drift)
            .execute(journey.env.persistence.pool())
            .await
            .unwrap();
        let probe = published_probe().await;
        assert!(
            journey
                .env
                .workflow
                .definitions(vec![], probe.selections)
                .publish(probe.publish)
                .await
                .is_err()
        );
        assert_eq!(consent_state(journey, proposal.id, Some(run)).await, after);
    }
    let fresh = journey
        .connect_account(BeginConnect {
            reconnect: Some(ReconnectTarget {
                account: AccountId::new(account_id),
                authorization: account_rev,
            }),
            ..journey.start(Journey::acceptance())
        })
        .await;
    assert_eq!(fresh.id.as_uuid(), account_id);
    assert_ne!(fresh.authorization_revision, account_rev);
    let probe = published_probe().await;
    assert!(
        journey
            .env
            .workflow
            .definitions(vec![], probe.selections)
            .publish(probe.publish)
            .await
            .is_err()
    );

    assert_eq!(journey.server.counts().calls, 0);
    assert_eq!(journey.token.calls(), 2);
}

use crate::adapters::persistence::workflow::mcp::McpPublicationSelection;
use crate::application::workflow::lifecycle::{ConfigureBinding, PublishDraft};

struct WorkflowFixture {
    selections: Vec<McpPublicationSelection>,
    publish: PublishDraft,
    binding: ConfigureBinding,
}

async fn prepare_fixture(
    workflow: &WorkflowServices,
    fixture: &Fixture,
    step_type: &str,
    inputs: serde_json::Value,
    connection: Option<Uuid>,
) -> WorkflowFixture {
    use crate::application::workflow::{
        lifecycle::{DefinitionTarget, DraftContent, SaveDraft},
        *,
    };

    let company = CompanyId::new(fixture.company.id);
    let actor = WorkflowActor::authenticated(fixture.owner.id).unwrap();
    let workflow_id = WorkflowId::new(Uuid::new_v4());
    let mut source = json!({
        "format_version":1,
        "workflow_id":workflow_id,
        "input_schema":{"type":"object"},
        "parameter_schema":{"type":"object"},
        "output_schema":true,
        "resources":[],
        "entry":"start",
        "steps":{
            "start":{"type":step_type,"with":inputs,"routes":{"success":"finish"}},
            "finish":{"type":"data.map","with":{"value":{"literal":{"resumed":true}},"output_schema":{"literal":{"type":"object"}}},"routes":{"success":"$end"}}
        },
        "limits":{"max_steps":10,"max_context_bytes":65536}
    });
    let selected_tool = inputs["tool"]["literal"].as_str().unwrap_or("get_message");
    let slot = ResourceName::parse(if selected_tool == "list_events" {
        "calendar"
    } else {
        "mail"
    })
    .unwrap();
    let names = if selected_tool == "list_events" {
        source = serde_json::from_str::<serde_json::Value>(calendar_tests::LIST).unwrap()["source"]
            .clone();
        source["workflow_id"] = json!(workflow_id);
        vec![selected_tool]
    } else if selected_tool == "create_draft" {
        source =
            serde_json::from_str::<serde_json::Value>(gmail_reply_tests::REPLY).unwrap()["source"]
                .clone();
        source["workflow_id"] = json!(workflow_id);
        vec!["get_message", "create_draft"]
    } else {
        vec![selected_tool]
    };
    let params = if selected_tool == "create_draft" {
        let reviewer: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
        )
        .bind(company.as_uuid())
        .bind(actor.user_id())
        .fetch_one(fixture.persistence.pool())
        .await
        .unwrap();
        json!({"reviewers":[{"kind":"principal","id":reviewer}]})
    } else {
        json!({})
    };
    let target = DefinitionTarget {
        company,
        actor,
        workflow: workflow_id,
    };
    let (tools, resources) = if let Some(connection) = connection {
        source["resources"] = json!([{"slot":slot.as_str(),"kind":"mcp"}]);
        (
            names
                .into_iter()
                .map(|name| McpPublicationSelection {
                    connection,
                    slot: slot.clone(),
                    tool: TypeName::parse(name).unwrap(),
                })
                .collect(),
            BTreeMap::from([(slot, RuntimeResourceId::new(connection))]),
        )
    } else {
        (Vec::new(), BTreeMap::new())
    };
    let definitions = workflow.definitions(vec![], tools.clone());
    let saved = definitions
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: format!("Fixture {step_type}"),
                description: String::new(),
                source: source.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    WorkflowFixture {
        selections: tools,
        publish: PublishDraft {
            target,
            expected: saved.revision(),
            version,
            key: IdempotencyKey::parse(format!("publish-{}", Uuid::new_v4().simple())).unwrap(),
            practice_moves: Vec::new(),
        },
        binding: ConfigureBinding {
            target: crate::application::workflow::lifecycle::BindingTarget {
                company,
                actor,
                binding: WorkflowBindingId::new(Uuid::new_v4()),
            },
            expected: None,
            association: RelatedAssociation::Company,
            version,
            params,
            resources,
            run_as: None,
            message_trigger: None,
            escalation: None,
        },
    }
}

async fn admit_fixture(
    workflow: &WorkflowServices,
    fixture: &Fixture,
    step_type: &str,
    inputs: serde_json::Value,
    connection: Option<Uuid>,
) -> Uuid {
    let candidate = Box::pin(prepare_fixture(
        workflow, fixture, step_type, inputs, connection,
    ))
    .await;
    workflow
        .definitions(vec![], candidate.selections)
        .publish(candidate.publish)
        .await
        .unwrap();
    admit_published_fixture(workflow, candidate.binding).await
}

async fn admit_published_fixture(workflow: &WorkflowServices, request: ConfigureBinding) -> Uuid {
    use crate::application::workflow::{lifecycle::SetBindingActivity, *};
    let target = request.target;
    let company = target.company;
    let actor = target.actor;
    let binding = workflow.bindings().configure(request).await.unwrap();
    workflow
        .bindings()
        .activate(SetBindingActivity {
            target,
            expected: binding.revision,
        })
        .await
        .unwrap();
    let mut revision = None;
    let mut input = json!({});
    let selection = workflow
        .google_binding_evidence(company, actor, target.binding)
        .await
        .unwrap()
        .map(|evidence| {
            use crate::application::workflow::google_selection::GoogleSelection;
            use crate::domain::workflow::Binding;
            revision = Some(binding.configuration.revision());
            let definition = binding
                .configuration
                .bundle()
                .compiled()
                .graph()
                .definition();
            let step = &definition.steps[&definition.entry];
            if let Some(Binding::Literal(args)) = step.inputs.get("arguments") {
                if let Some(message) = args.get("messageId") {
                    input = json!({"message_id":message});
                }
            } else if evidence
                .operations
                .iter()
                .any(|name| name == "create_draft")
            {
                input = json!({"message_id":"B","thread_id":"T","recipient":"ben@example.test"});
            }
            GoogleSelection::Direct {
                accepted_policy_digest: AppPolicyDigest::parse(evidence.screening_policy_digest)
                    .unwrap(),
                binding_digest: evidence.digest,
            }
        });
    let admission = workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection,
            company_id: company,
            actor,
            binding_id: target.binding,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            association: RelatedAssociation::Company,
            correlation_id: CorrelationId::new(),
            idempotency_key: IdempotencyKey::parse(format!("run-{}", Uuid::new_v4().simple()))
                .unwrap(),
            input,
            delivery_policy: DeliveryPolicy::InAppOnly,
            history_session: None,
            rerun_of: None,
            expected_binding_revision: revision,
            admission_claim: None,
        })
        .await
        .unwrap();
    match admission {
        AdmissionResult::Created(run) => run.as_uuid(),
        other => panic!("Fixture run was not admitted: {other:?}"),
    }
}

async fn drive_fixture(journey: &Journey, run: Uuid) {
    drive_fixture_for_polls(journey, run, 4).await;
}

async fn drive_fixture_for_polls(journey: &Journey, run: Uuid, polls: usize) {
    use crate::application::workflow::{
        activation::{ActivationRequest, WorkflowJobId},
        lease::{LeasePolicy, WorkflowWorkerId},
        polling::{PollCandidate, PollPolicy, PollWork},
        worker::WorkflowWorker,
    };
    use std::time::Duration;
    let persistence = journey.env.persistence.as_ref();
    let company = journey.fixture.company.id;
    let worker = WorkflowWorker {
        port: persistence,
        handler: journey.engine.handler(),
        notices: Some(journey.env.workflow.decision_notices()),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = tokio_util::sync::CancellationToken::new();
    for _ in 0..polls {
        let jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT execution.id, job.id FROM background_tasks AS job
             JOIN workflow_executions AS execution ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id
             WHERE execution.company_id=$1 AND execution.run_id=$2 AND job.status='pending' ORDER BY job.id",
        ).bind(company).bind(run).fetch_all(persistence.pool()).await.unwrap();
        if jobs.is_empty() {
            return;
        }
        for (execution, job) in jobs {
            worker
                .process(
                    PollCandidate {
                        scope: ActivationRequest {
                            company: CompanyId::new(company),
                            run: RunId::new(run),
                            execution: ExecutionId::new(execution),
                            job: WorkflowJobId(job),
                        },
                        work: PollWork::Job,
                    },
                    &shutdown,
                )
                .await
                .unwrap();
        }
    }
}

async fn expire_discovery(journey: &Journey, connection: Uuid) {
    sqlx::query("UPDATE integration_binding_proposals SET expires_at=clock_timestamp()-interval '1 second'
        WHERE id=(SELECT google_proposal_id FROM company_mcp_connections WHERE company_id=$1 AND id=$2)
          AND google_consent='discover'")
        .bind(journey.fixture.company.id).bind(connection)
        .execute(journey.env.persistence.pool()).await.unwrap();
}

#[tokio::test]
async fn vault_google_e2e_mcp_review_races_gmail_mcp_consent_g03_card_race() {
    use crate::application::{
        ports::connect_card_sessions::{ConnectCardSession, ConnectCardSessions},
        use_cases::integration_binding::GoogleCardConfirmation,
        workflow::{
            CancelWorkflowRequest, IdempotencyKey, RunRevision,
            waits::{WorkflowEvent, WorkflowEventCorrelation, WorkflowEventId, WorkflowEventName},
        },
    };
    use crate::domain::integrations::authority::ApprovedDestination;

    for case in [
        "closed",
        "deadline",
        "rollback",
        "competing",
        "cascade",
        "expired-discovery",
        "orphan-race",
    ] {
        let journey = Box::pin(Journey::new()).await;
        let (reviewed, account) = journey.reviewed().await;
        let proposal = journey.proposal(&reviewed).await;
        let f = &journey.fixture;
        let p = &journey.env.persistence;
        let run = admit_fixture(
            &journey.env.workflow,
            f,
            "integration.request_connect",
            json!({
                "app":{"literal":APP},"destination":{"literal":GMAIL_MCP_ENDPOINT},
                "proposal_id":{"literal":proposal.id},"recipient_user_id":{"literal":f.member.id},
            }),
            None,
        )
        .await;
        drive_fixture(&journey, run).await;
        let correlation: String = sqlx::query_scalar(
            "SELECT correlation FROM workflow_integration_card_waits WHERE company_id=$1 AND run_id=$2",
        ).bind(f.company.id).bind(run).fetch_one(p.pool()).await.unwrap();
        let card_session = p
            .open(
                f.member.id,
                &ConnectCardSession {
                    company_id: f.company.id,
                    app_id: APP.into(),
                    destination: GMAIL_MCP_ENDPOINT.into(),
                    proposal_id: Some(proposal.id),
                    run_id: Some(run),
                    correlation: Some(correlation.clone()),
                },
            )
            .await
            .unwrap();
        let session = Arc::new(SessionAuthority::new(&journey.env.config, p.clone()));
        let submit = |accepted, requested_proposal| {
            crate::adapters::http::routes::ui_vault_cards::submit_card_fixture(
                crate::adapters::http::routes::ui_vault_cards::VaultCardServices {
                    connect_sessions: p.clone(),
                    company_use_cases: f.companies.clone(),
                    integrations: journey.env.integrations.clone(),
                    integration_bindings: journey.env.integration_bindings.clone(),
                    workflow: journey.env.workflow.clone(),
                    sessions: session.clone(),
                    app_domain: journey.env.config.app_domain_name.clone(),
                },
                AuthenticatedUser { id: f.member.id },
                journey.headers.clone(),
                GoogleCardConfirmation {
                    owner: journey.owner.clone(),
                    company: f.company.id,
                    run,
                    correlation: correlation.clone(),
                    proposal: requested_proposal,
                    card_session,
                    app: Journey::app(),
                    destination: ApprovedDestination::parse(GMAIL_MCP_ENDPOINT).unwrap(),
                    account: account.id,
                    authorization: account.authorization_revision,
                    screening_acceptance: accepted,
                },
            )
        };
        assert!(
            journey
                .confirm(proposal.id, &account, Journey::acceptance())
                .await
                .is_err(),
            "pinned proposal cannot be submitted directly"
        );
        assert!(submit(None, proposal.id).await.is_err());
        assert!(submit(Journey::acceptance(), Uuid::new_v4()).await.is_err());
        let forged_event = journey.env.workflow.waits().record_event(WorkflowEvent {
            company: CompanyId::new(f.company.id),
            run: RunId::new(run),
            id: WorkflowEventId(Uuid::new_v4()),
            name: WorkflowEventName("integration.connected".into()),
            correlation: WorkflowEventCorrelation(correlation.clone()),
            payload: json!({"status":"connected","app":APP,"account_id":account.id,"destination":GMAIL_MCP_ENDPOINT}),
        }).await;
        assert!(forged_event.is_err());
        if case == "closed" {
            let revision: i64 = sqlx::query_scalar(
                "SELECT revision FROM workflow_runs WHERE company_id=$1 AND id=$2",
            )
            .bind(f.company.id)
            .bind(run)
            .fetch_one(p.pool())
            .await
            .unwrap();
            let mut gate = p.pool().begin().await.unwrap();
            sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
                .bind(f.member.id)
                .fetch_one(&mut *gate)
                .await
                .unwrap();
            let (response, ()) = tokio::join!(submit(Journey::acceptance(), proposal.id), async {
                tokio::time::timeout(std::time::Duration::from_secs(3), async {
                        loop {
                            let waiting: bool = sqlx::query_scalar(
                                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                                 AND wait_event_type='Lock' AND query LIKE '%FROM users WHERE id=ANY%')",
                            ).fetch_one(p.pool()).await.unwrap();
                            if waiting { break; }
                            tokio::task::yield_now().await;
                        }
                    }).await.expect("authenticated POST waits for its recipient account lock");
                journey
                    .env
                    .workflow
                    .service()
                    .cancel(CancelWorkflowRequest {
                        company_id: CompanyId::new(f.company.id),
                        actor: WorkflowActor::authenticated(f.owner.id).unwrap(),
                        run_id: RunId::new(run),
                        expected_revision: RunRevision(u64::try_from(revision).unwrap()),
                        command_key: IdempotencyKey::parse("close-card").unwrap(),
                    })
                    .await
                    .unwrap();
                gate.rollback().await.unwrap();
            },);
            assert!(response.is_err());
        } else if case == "deadline" {
            sqlx::raw_sql(
                "CREATE FUNCTION slow_fixture_vault_grant() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN IF NEW.enabled THEN PERFORM pg_sleep(2); END IF; RETURN NEW; END
                 $$;
                 CREATE TRIGGER slow_fixture_vault_grant BEFORE INSERT OR UPDATE ON integration_use_grants
                 FOR EACH ROW EXECUTE FUNCTION slow_fixture_vault_grant();",
            )
            .execute(p.pool())
            .await
            .unwrap();
            sqlx::query("UPDATE workflow_waits SET deadline=clock_timestamp()+interval '1 second' WHERE company_id=$1 AND run_id=$2")
                .bind(f.company.id).bind(run).execute(p.pool()).await.unwrap();
            assert!(submit(Journey::acceptance(), proposal.id).await.is_err());
            let revision: i64 = sqlx::query_scalar(
                "SELECT revision FROM integration_use_grants WHERE account_id=$1 AND host_binding=$2 AND NOT enabled",
            ).bind(account.id.as_uuid()).bind(format!("mcp/{}/{}", f.company.id, reviewed.id))
                .fetch_one(p.pool()).await.unwrap();
            assert!(
                revision >= 2,
                "deadline crossed after the vault writer entered"
            );
        } else if case == "cascade" {
            sqlx::query("DELETE FROM messages WHERE company_id=$1 AND id=(
                SELECT message_id FROM workflow_integration_card_waits WHERE company_id=$1 AND run_id=$2)")
                .bind(f.company.id).bind(run).execute(p.pool()).await.unwrap();
            let fake = WorkflowEvent {
                company: CompanyId::new(f.company.id),
                run: RunId::new(run),
                id: WorkflowEventId(Uuid::new_v4()),
                name: WorkflowEventName("integration.connected".into()),
                correlation: WorkflowEventCorrelation(correlation.clone()),
                payload: json!({"status":"connected","app":APP,"account_id":account.id,"destination":GMAIL_MCP_ENDPOINT}),
            };
            assert!(matches!(
                journey
                    .env
                    .workflow
                    .waits()
                    .record_event(fake.clone())
                    .await,
                Err(AppError::Forbidden(_))
            ));
            // A stale event already in storage is fenced by the independent consumer guard.
            sqlx::query("INSERT INTO workflow_wait_events(company_id,run_id,id,event_name,correlation,payload,created_at) VALUES ($1,$2,$3,$4,$5,$6,clock_timestamp()-interval '2 seconds')")
                .bind(f.company.id).bind(run).bind(fake.id.0).bind(fake.name.0).bind(fake.correlation.0).bind(fake.payload)
                .execute(p.pool()).await.unwrap();
            assert_eq!(
                journey.env.workflow.waits().sweep_waits(8).await.unwrap(),
                0
            );
            // The orphan event cannot keep the wait answered after its deadline.
            sqlx::query("UPDATE workflow_waits SET created_at=clock_timestamp()-interval '5 seconds',
                    deadline=clock_timestamp()-interval '1 second' WHERE company_id=$1 AND run_id=$2")
                .bind(f.company.id).bind(run).execute(p.pool()).await.unwrap();
            assert_eq!(
                journey.env.workflow.waits().sweep_waits(8).await.unwrap(),
                1
            );
            sqlx::query("DELETE FROM workflow_wait_events WHERE company_id=$1 AND run_id=$2 AND id=$3 AND consumed_execution_id IS NULL")
                .bind(f.company.id).bind(run).bind(fake.id.0).execute(p.pool()).await.unwrap();
        } else if case == "expired-discovery" {
            expire_discovery(&journey, reviewed.id).await;
            assert!(submit(Journey::acceptance(), proposal.id).await.is_err());
        } else if case == "orphan-race" {
            sqlx::raw_sql(
                "CREATE SEQUENCE fixture_card_install_attempt;
                 CREATE FUNCTION hold_first_card_install() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN
                   IF nextval('fixture_card_install_attempt')=1 THEN
                     PERFORM pg_advisory_xact_lock(53003);
                     RAISE EXCEPTION 'fixture rollback after vault grant';
                   END IF;
                   RETURN NEW;
                 END $$;
                 CREATE TRIGGER hold_first_card_install BEFORE UPDATE OF google_confirmation_digest
                 ON workflow_integration_card_waits FOR EACH ROW EXECUTE FUNCTION hold_first_card_install();",
            ).execute(p.pool()).await.unwrap();
            let mut gate = p.pool().begin().await.unwrap();
            sqlx::query("SELECT pg_advisory_xact_lock(53003)")
                .execute(&mut *gate)
                .await
                .unwrap();
            let binding = format!("mcp/{}/{}", f.company.id, reviewed.id);
            let (first, (orphan_revision, winner)) = tokio::join!(
                submit(Journey::acceptance(), proposal.id),
                async {
                    wait_for_fixture_lock(
                        p.pool(),
                        "advisory",
                        "%UPDATE workflow_integration_card_waits%",
                    )
                    .await;
                    let orphan_revision: i64 = sqlx::query_scalar("SELECT revision FROM integration_use_grants WHERE account_id=$1 AND host_binding=$2 AND enabled")
                        .bind(account.id.as_uuid()).bind(&binding).fetch_one(p.pool()).await.unwrap();
                    let (second, ()) =
                        tokio::join!(submit(Journey::acceptance(), proposal.id), async {
                            wait_for_fixture_lock(
                                p.pool(),
                                "",
                                "%SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE%",
                            )
                            .await;
                            gate.rollback().await.unwrap();
                        },);
                    (orphan_revision, second)
                },
            );
            assert!(
                first.is_err() && winner.is_ok(),
                "first={first:?}, winner={winner:?}"
            );
            let revision: i64 = sqlx::query_scalar("SELECT revision FROM integration_use_grants WHERE account_id=$1 AND host_binding=$2 AND enabled")
                .bind(account.id.as_uuid()).bind(binding).fetch_one(p.pool()).await.unwrap();
            assert_eq!(
                revision,
                orphan_revision + 1,
                "stale rollback cleanup lost CAS to the waiting winner"
            );
        } else if case == "rollback" {
            sqlx::raw_sql(
                "CREATE FUNCTION fail_fixture_card_install() RETURNS trigger LANGUAGE plpgsql AS $$
                 BEGIN RAISE EXCEPTION 'fixture rollback after vault grant'; END
                 $$;
                 CREATE TRIGGER fail_fixture_card_install BEFORE UPDATE OF google_confirmation_digest
                 ON workflow_integration_card_waits FOR EACH ROW EXECUTE FUNCTION fail_fixture_card_install();",
            ).execute(p.pool()).await.unwrap();
            assert!(submit(Journey::acceptance(), proposal.id).await.is_err());
            let enabled: bool = sqlx::query_scalar(
                "SELECT enabled FROM integration_use_grants WHERE account_id=$1 AND host_binding=$2",
            ).bind(account.id.as_uuid()).bind(format!("mcp/{}/{}", f.company.id, reviewed.id))
                .fetch_one(p.pool()).await.unwrap();
            assert!(!enabled, "orphan grant is revoked after host rollback");
        } else {
            let (a, b) = tokio::join!(
                submit(Journey::acceptance(), proposal.id),
                submit(Journey::acceptance(), proposal.id),
            );
            assert!(a.is_ok() || b.is_ok());
            let active = journey.current(reviewed.id).await;
            assert!(active.enabled);
            assert_eq!(active.revision, reviewed.revision + 1);
            sqlx::query("UPDATE integration_binding_proposals SET expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
                .bind(proposal.id).execute(p.pool()).await.unwrap();
            assert!(
                submit(Journey::acceptance(), proposal.id).await.is_ok(),
                "lost acknowledgement must replay after proposal expiry"
            );
            let replayed = journey.current(reviewed.id).await;
            assert_eq!(replayed.revision, active.revision);
            assert_eq!(replayed.auth, active.auth);
        }
        let (events, consumed, successor): (i64, i64, i64) = sqlx::query_as(
            "SELECT
               (SELECT count(*) FROM workflow_wait_events WHERE company_id=$1 AND run_id=$2),
               (SELECT count(*) FROM workflow_wait_events WHERE company_id=$1 AND run_id=$2 AND consumed_execution_id IS NOT NULL),
               (SELECT count(*) FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND step_id='finish')",
        ).bind(f.company.id).bind(run).fetch_one(p.pool()).await.unwrap();
        if matches!(case, "competing" | "orphan-race") {
            assert_eq!((events, consumed, successor), (1, 1, 1));
        } else {
            assert_eq!((events, consumed, successor), (0, 0, 0));
            assert!(!journey.current(reviewed.id).await.enabled);
        }
        assert_eq!(journey.server.counts().calls, 0);
    }
}

async fn wait_for_fixture_lock(pool: &sqlx::PgPool, event: &str, statement: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                  AND wait_event_type='Lock' AND ($1='' OR wait_event=$1) AND query LIKE $2)",
            )
            .bind(event)
            .bind(statement)
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("fixture claimant reached the intended lock");
}

pub(in crate::adapters::http::routes) async fn emit_google_fixtures(directory: &std::path::Path) {
    for app in [APP, CALENDAR_APP, CALENDAR_BOOKING_APP] {
        let target = if app == APP {
            directory.to_path_buf()
        } else {
            directory.join(app)
        };
        std::fs::create_dir_all(&target).unwrap();
        Box::pin(emit_google_journey(&target, app)).await;
    }
}

async fn emit_google_journey(directory: &std::path::Path, app: &'static str) {
    let journey = Box::pin(Journey::for_app(app)).await;
    if app != APP {
        calendar_tests::owner_identity(&journey);
        journey
            .server
            .replace_tools(calendar_tests::setup_tools(app));
    }
    let f = &journey.fixture;
    let delegation = f.delegation().await;
    let alternate = crate::adapters::http::routes::authorization_test_support::create_company(
        &journey.env.persistence,
        &f.owner,
    )
    .await;
    let page = google_catalog_fixture(&journey, f.company.id).await;
    let alternate_page = google_catalog_fixture(&journey, alternate.id).await;
    let filtered = catalog_fragment(
        journey.env.workspace(f, f.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(f.company.id),
            q: if app == APP { "Gmail" } else { "Calendar" }.into(),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (status, fragment) = response_text(filtered).await;
    assert_eq!(status, StatusCode::OK);
    let response = journey
        .install(f.owner.id, delegation.unit.as_uuid())
        .await
        .unwrap();
    let pending = journey
        .current(
            Uuid::parse_str(
                response.headers()[header::LOCATION]
                    .to_str()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap(),
            )
            .unwrap(),
        )
        .await;
    let pending_setup = google_setup_fixture(&journey, pending.id).await;
    let router = consent_router(&journey);
    let account = journey.account().await;
    let manager_headers = owner_headers(&journey, &f.owner).await;
    let (discovery_share, path) =
        share_link_fixture(&router, &manager_headers, &pending, app).await;
    let discovery_id = Uuid::parse_str(path.rsplit('/').next().unwrap()).unwrap();
    let mut hx_headers = journey.headers.clone();
    hx_headers.insert("HX-Request", "true".parse().unwrap());
    let (status, discovery_consent) =
        form_request(&router, &journey.headers, "GET", &path, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let revision = format!(
        "{}:{}",
        account.id.as_uuid(),
        account.authorization_revision.get()
    );
    let digest = screening::disclosure_digest();
    let (status, discover_prompt) = form_request(
        &router,
        &hx_headers,
        "POST",
        &path,
        &[
            ("account_revision", &revision),
            ("screening_acceptance", &digest),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let request = Request::builder()
        .method("POST")
        .uri("/ui/integrations/google-mcp/discover")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("proposal={discovery_id}")))
        .unwrap();
    let form = <Form<super::super::google::DiscoveryForm> as axum::extract::FromRequest<()>>::from_request(request, &()).await.unwrap();
    let response = super::super::google::discover(
        journey.env.workspace(f, f.member.id),
        axum::extract::State(Arc::new(SessionAuthority::new(
            &journey.env.config,
            journey.env.persistence.clone(),
        ))),
        journey.headers.clone(),
        form,
    )
    .await
    .unwrap();
    let (status, discover_done) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    let discovered = journey.current(pending.id).await;
    let discovered_setup = google_setup_fixture(&journey, pending.id).await;
    let discovered_catalog = google_catalog_fixture(&journey, f.company.id).await;
    let response = super::super::google::review_page(
        journey.env.workspace(f, f.owner.id),
        axum::extract::State(journey.env.integration_bindings.clone()),
        Path(pending.id),
        Query(super::super::google::ReviewQuery {
            company_id: f.company.id,
        }),
    )
    .await
    .unwrap();
    let (status, review) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(review.contains("Fixture &lt;metadata&gt;"));

    let tools: &[&str] = match app {
        CALENDAR_APP => &["suggest_time"],
        CALENDAR_BOOKING_APP => &["suggest_time", "create_event"],
        _ => &["get_message"],
    };
    assert!(!discovered.enabled);
    let submit = |revision: i64| {
        let journey = &journey;
        let company = pending.company_id;
        let connection = pending.id;
        async move {
            let mut fields = url::form_urlencoded::Serializer::new(String::new());
            fields.append_pair("company_id", &company.to_string());
            fields.append_pair("expected_revision", &revision.to_string());
            for tool in tools {
                fields.append_pair("selection", &format!("{tool}:"));
            }
            let body = fields.finish();
            let request = Request::builder()
                .method("POST")
                .uri("/review")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap();
            let form = <Form<super::super::google::ReviewForm> as axum::extract::FromRequest<()>>::from_request(request, &()).await.unwrap();
            super::super::google::review_submit(
                journey.env.workspace(f, f.owner.id),
                Path(connection),
                form,
            )
            .await
            .unwrap()
        }
    };
    let (status, review_error) = response_text(submit(discovered.revision - 1).await).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(review_error.contains("Review again"));
    assert_eq!(
        submit(discovered.revision).await.status(),
        StatusCode::SEE_OTHER
    );
    let reviewed = journey.current(pending.id).await;
    let reviewed_setup = google_setup_fixture(&journey, pending.id).await;
    let (final_share, consent_path) =
        share_link_fixture(&router, &manager_headers, &reviewed, app).await;
    let (status, consent) =
        form_request(&router, &journey.headers, "GET", &consent_path, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let response = send_form(
        &router,
        &hx_headers,
        "POST",
        &consent_path,
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("account_revision", &revision)
            .append_pair("screening_acceptance", &digest)
            .finish(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let owner_redirect = response.headers()["HX-Redirect"]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        owner_redirect,
        format!("/ui/profile/vault/{}", account.id.as_uuid())
    );
    let (status, owner_account) =
        form_request(&router, &journey.headers, "GET", &owner_redirect, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!reviewed.enabled);
    assert!(journey.current(pending.id).await.enabled);
    let approved: Vec<(String, bool)> = sqlx::query_as(
        "SELECT name, approval_required FROM workflow_mcp_operations
         WHERE company_id=$1 AND connection_id=$2 ORDER BY name",
    )
    .bind(f.company.id)
    .bind(pending.id)
    .fetch_all(journey.env.persistence.pool())
    .await
    .unwrap();
    let mut expected = tools
        .iter()
        .map(|tool| (tool.to_string(), *tool == "create_event"))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(approved, expected);
    let active_setup = google_setup_fixture(&journey, pending.id).await;
    for (name, html) in [
        ("integrations.html", page),
        ("integrations-alternate.html", alternate_page),
        ("integrations-filter.html", fragment),
        ("integrations-discovered.html", discovered_catalog),
        ("google-setup.html", pending_setup),
        ("google-discovery-consent.html", discovery_consent),
        ("google-discovery-share.html", discovery_share),
        ("google-final-share.html", final_share),
        ("google-owner-redirect.txt", owner_redirect),
        ("google-owner-account.html", owner_account),
        ("google-discovery-prompt.html", discover_prompt),
        ("google-discovery-done.html", discover_done),
        ("google-setup-discovered.html", discovered_setup),
        ("google-setup-reviewed.html", reviewed_setup),
        ("google-setup-active.html", active_setup),
        ("google-final-consent.html", consent),
        ("google-review.html", review),
        ("google-review-error.html", review_error),
    ] {
        std::fs::write(directory.join(name), html).unwrap();
    }
}

async fn share_link_fixture(
    router: &Router,
    headers: &axum::http::HeaderMap,
    connection: &CompanyMcpConnection,
    app: &str,
) -> (String, String) {
    let company = connection.company_id.to_string();
    let id = connection.id.to_string();
    let revision = connection.revision.to_string();
    let (status, share) = form_request(
        router,
        headers,
        "POST",
        "/ui/profile/vault/binding-proposals",
        &[
            ("company", &company),
            ("connection", &id),
            ("kind", "mcp"),
            ("app", app),
            ("expected_revision", &revision),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = share
        .split_once(r#"href="/ui/profile/vault/binding-proposals/"#)
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let path = format!("/ui/profile/vault/binding-proposals/{id}");
    (share, path)
}

async fn google_catalog_fixture(journey: &Journey, company: Uuid) -> String {
    let response = integrations_page(
        journey
            .env
            .workspace(&journey.fixture, journey.fixture.owner.id),
        Query(CatalogPageQuery {
            company_id: Some(company),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let (status, page) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    page
}

async fn google_setup_fixture(journey: &Journey, connection: Uuid) -> String {
    use crate::application::use_cases::integration_binding::BindingTarget;
    let f = &journey.fixture;
    crate::adapters::http::routes::ui_vault_bindings::source::page(
        axum::extract::State(journey.env.integration_bindings.clone()),
        axum::extract::State(journey.env.integrations.clone()),
        AuthenticatedUser { id: f.owner.id },
        Path(BindingTarget {
            company: f.company.id,
            connection,
            kind: BindingKind::Mcp,
        }),
    )
    .await
    .unwrap()
    .0
}

#[tokio::test]
async fn gmail_mcp_policy_generic_create_update_token_and_direct_review_fail_closed() {
    use crate::application::use_cases::mcp::{
        McpConnectionWrite, McpCredentialPersistence, McpPersistence,
    };

    let journey = Box::pin(Journey::new()).await;
    let f = &journey.fixture;
    let unit = journey.env.persistence.test_root_unit(f.company.id).await;
    let p = &journey.env.persistence;
    let write = |endpoint: &str| McpConnectionWrite {
        slug: "untrusted-mcp".into(),
        endpoint: endpoint.to_owned().try_into().unwrap(),
        enabled: true,
        auth: McpAuth::Bearer,
        discovered_tools: vec![],
        tool_grants: vec![],
    };
    for alias in [
        GMAIL_MCP_ENDPOINT,
        "https://GMAILMCP.googleapis.com:443/mcp/v1self/",
        "https://gmailmcp.googleapis.com./mcp/%761self",
        "https://calendarmcp.googleapis.com/mcp/v1",
    ] {
        assert!(
            p.create_mcp_connection(f.company.id, unit, write(alias))
                .await
                .is_err()
        );
    }
    let draft = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let (reviewed, _) = draft.reviewed().await;
    let f = &draft.fixture;
    let unit = reviewed.unit_id.unwrap();
    let p = &draft.env.persistence;
    let version = draft.proposal(&reviewed).await.reviewed_tools[0].version;
    let control = p
        .create_mcp_connection(f.company.id, unit, write("https://mcp.example.test/mcp"))
        .await
        .unwrap();
    assert_eq!(
        p.replace_mcp_token(
            f.company.id,
            unit,
            control.id,
            control.revision,
            Some(SecretString::from("fixture-only"))
        )
        .await
        .unwrap(),
        control.revision + 1,
    );
    assert!(matches!(
        p.update_mcp_connection(f.company.id, unit, reviewed.id, reviewed.revision, write(GMAIL_MCP_ENDPOINT)).await,
        Err(AppError::Forbidden(message)) if message.contains("first-party Google MCP setup")
    ));
    assert!(matches!(
        p.replace_mcp_token(f.company.id, unit, reviewed.id, reviewed.revision, Some(SecretString::from("fixture-only"))).await,
        Err(AppError::Forbidden(message)) if message.contains("first-party Google MCP setup")
    ));
    let forged = McpOperation::review(
        CompanyId::new(f.company.id),
        reviewed
            .discovered_tools
            .iter()
            .find(|tool| tool.name.as_str() == "create_draft")
            .unwrap(),
        ActionEffect::Read,
        false,
        u64::try_from(reviewed.revision).unwrap(),
    )
    .unwrap();
    // The pinned policy cannot turn a real draft into an unapproved read.
    assert!(matches!(
        draft
            .env
            .workflow
            .mcp_operations()
            .register_mcp_operation(
                CompanyId::new(f.company.id),
                WorkflowActor::authenticated(f.owner.id).unwrap(),
                McpOperationWrite {
                    connection: reviewed.id,
                    catalog_revision: reviewed.revision,
                    expected_version: Some(version),
                    operation: forged,
                }
            )
            .await,
        Err(AppError::Forbidden(message)) if message.contains("through connection setup")
    ));
    assert!(!draft.current(reviewed.id).await.enabled);
    assert_eq!(draft.server.counts().calls, 0);
    assert_eq!(draft.token.calls(), 1);
}

#[tokio::test]
async fn gmail_mcp_policy_live_schema_drift_disables_without_business_call() {
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let run = admit_fixture(
        &journey.env.workflow,
        &journey.fixture,
        "mcp.call",
        json!({
            "connection":{"literal":"mail"},
            "tool":{"literal":"get_message"},
            "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
        }),
        Some(reviewed.id),
    )
    .await;
    use crate::adapters::persistence::workflow::change_watch_fetch::WatcherFetchMode;
    use crate::domain::workflow::{ChangeWatcherId, change_watch::ResolvedWatchQuery};
    let company = CompanyId::new(journey.fixture.company.id);
    let pool = journey.env.persistence.pool();
    let binding: Uuid =
        sqlx::query_scalar("SELECT binding_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(run)
            .fetch_one(pool)
            .await
            .unwrap();
    for kind in ["mcp_tool", "connected_app_event"] {
        let watcher = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO workflow_change_watchers (id,company_id,workflow_binding_id,slug,source_kind,
                 connection_slug,operation_name,diff_mode,status)
             VALUES ($1,$2,$3,$4,$4,$5,'get_message','whole_snapshot_hash','paused')",
        ).bind(watcher).bind(company.as_uuid()).bind(binding).bind(kind).bind(reviewed.slug.as_str())
            .execute(pool).await.unwrap();
        let prepared = journey
            .env
            .persistence
            .prepare_watcher_fetch_mode(&WatcherFetchMode::DryRun {
                company_id: company,
                watcher_id: ChangeWatcherId::new(watcher),
                resolved_query: ResolvedWatchQuery {
                    values: json!({"messageId":"m1","messageFormat":"PLAIN_TEXT"}),
                    raw_request: json!({}),
                },
            })
            .await;
        assert!(
            matches!(prepared, Err(AppError::Forbidden(message)) if message.contains("manually started workflow"))
        );
    }
    assert_eq!(journey.server.counts().calls, 0);
    let mut drifted = reviewed.discovered_tools;
    drifted[0].output_schema = Some(json!({
        "type":"object","properties":{"id":{"type":"string"}},"required":["id"],
    }));
    journey.server.replace_tools(drifted);
    journey.server.fail_delete();
    let deletes = journey.server.counts().deletes;
    drive_fixture(&journey, run).await;
    assert!(
        journey.server.counts().deletes > deletes,
        "awaited failed session cleanup"
    );
    let (state,): (String,) =
        sqlx::query_as("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(journey.fixture.company.id)
            .bind(run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(state, "failed");
    let reset = journey.current(reviewed.id).await;
    assert!(!reset.enabled && reset.tool_grants.is_empty() && reset.discovered_tools.is_empty());
    assert_eq!(journey.server.counts().calls, 0);
    assert_eq!(journey.token.calls(), 1);
}

#[tokio::test]
async fn gmail_mcp_policy_same_version_approval_drift_blocks_publish_binding_and_worker() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let connection = Box::pin(gmail_reply_tests::connect(&journey)).await;
    Box::pin(gmail_reply_tests::agent(&journey)).await;
    let reviewed = journey.current(connection).await;
    let operation_version: Uuid = sqlx::query_scalar(
        "SELECT version FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 AND name='create_draft' AND approval_required",
    ).bind(reviewed.company_id).bind(connection).fetch_one(journey.env.persistence.pool()).await.unwrap();
    let workflow = &journey.env.workflow;
    let draft_step = || {
        json!({
            "connection":{"literal":"mail"},"tool":{"literal":"create_draft"},
            "arguments":{"literal":{"replyToMessageId":"m1","to":["a@example.test"],"subject":"Re: example","body":"reply"}}
        })
    };
    let candidate = prepare_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        draft_step(),
        Some(reviewed.id),
    )
    .await;
    let unbound = prepare_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        draft_step(),
        Some(reviewed.id),
    )
    .await;
    workflow
        .definitions(vec![], candidate.selections)
        .publish(candidate.publish)
        .await
        .unwrap();
    workflow
        .definitions(vec![], unbound.selections)
        .publish(unbound.publish)
        .await
        .unwrap();
    let run = admit_published_fixture(workflow, candidate.binding).await;
    let unpublished = prepare_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        draft_step(),
        Some(reviewed.id),
    )
    .await;
    let changed = sqlx::query("UPDATE workflow_mcp_operations SET approval_required=false WHERE company_id=$1 AND connection_id=$2 AND version=$3 AND approval_required")
        .bind(reviewed.company_id).bind(reviewed.id).bind(operation_version).execute(journey.env.persistence.pool()).await.unwrap();
    assert_eq!(changed.rows_affected(), 1);
    let before = journey.server.counts();
    assert!(
        workflow
            .definitions(vec![], unpublished.selections)
            .publish(unpublished.publish)
            .await
            .is_err()
    );
    assert!(
        workflow
            .bindings()
            .configure(unbound.binding)
            .await
            .is_err()
    );
    drive_fixture(&journey, run).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(reviewed.company_id)
            .bind(run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(journey.server.counts(), before);
    assert_eq!(journey.token.calls(), 1);
}

#[tokio::test]
async fn gmail_mcp_consent_failed_discovery_and_expired_final_proposal_need_fresh_confirmation() {
    let journey = Box::pin(Journey::new()).await;
    let pending = journey.pending().await;
    let account = journey.account().await;
    let first = journey.proposal(&pending).await;
    journey
        .confirm(first.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let original = vec![McpDiscoveredTool {
        name: "get_message".to_owned().try_into().unwrap(),
        description: "fixture".into(),
        input_schema: json!({"type":"object"}),
        output_schema: Some(json!({"type":"object"})),
    }];
    journey.server.replace_tools(Vec::new());
    let refresh = |id| {
        journey.env.mcp_use_cases.refresh_google(
            journey.fixture.member.id,
            journey.owner.clone(),
            id,
        )
    };
    assert!(refresh(first.id).await.is_err());
    let reset = journey.current(pending.id).await;
    assert!(!reset.enabled && reset.auth == McpAuth::None && reset.tool_grants.is_empty());
    assert!(refresh(first.id).await.is_err());
    journey.server.replace_tools(original);
    let next = journey.proposal(&reset).await;
    journey
        .confirm(next.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let held = crate::adapters::mcp::preparation_test_server::Stage::new();
    journey.server.hold_next_list(held.clone());
    {
        let listing = Box::pin(refresh(next.id));
        tokio::select! {
            result = listing => panic!("list completed before interruption: {result:?}"),
            () = held.observed() => {}
        }
    }
    held.release();
    let before_retry = journey.server.counts().catalogs;
    assert!(matches!(refresh(next.id).await, Err(AppError::Conflict(_))));
    assert_eq!(journey.server.counts().catalogs, before_retry);
    let interrupted = journey.current(pending.id).await;
    assert!(!interrupted.enabled);
    journey
        .env
        .integration_bindings
        .reset_google(
            journey.fixture.owner.id,
            interrupted.company_id,
            interrupted.id,
            interrupted.revision,
        )
        .await
        .unwrap();
    let fresh = journey.proposal(&journey.current(pending.id).await).await;
    journey
        .confirm(fresh.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let found = refresh(fresh.id).await.unwrap();
    let reviewed = review_first(&journey, &found).await;
    let activate = journey.proposal(&reviewed).await;
    let before = consent_state(&journey, activate.id, None).await;
    expire_discovery(&journey, pending.id).await;
    assert!(
        journey
            .confirm(activate.id, &account, Journey::acceptance())
            .await
            .is_err()
    );
    assert_eq!(consent_state(&journey, activate.id, None).await, before);
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_policy_proposal_constraints_reject_unrelated_and_stale_rows() {
    let journey = Box::pin(Journey::new()).await;
    let pending = journey.pending().await;
    let competing_discovery = journey.proposal(&pending).await;
    let (discovered, _) = journey.discover(&pending).await;
    let reviewed = review_first(&journey, &discovered).await;
    let proposal = journey.proposal(&reviewed).await;
    let f = &journey.fixture;
    let pool = journey.env.persistence.pool();
    let same_company_wrong_unit = f.delegation().await.unit.as_uuid();
    let foreign_unit = journey.env.persistence.test_root_unit(f.foreign.id).await;
    for (company, unit, revision) in [
        (f.company.id, foreign_unit, proposal.connection_revision),
        (f.foreign.id, foreign_unit, proposal.connection_revision),
        (
            f.company.id,
            same_company_wrong_unit,
            proposal.connection_revision,
        ),
        (
            f.company.id,
            reviewed.unit_id.unwrap(),
            proposal.connection_revision - 1,
        ),
    ] {
        let mut tx = pool.begin().await.unwrap();
        let err = sqlx::query("INSERT INTO integration_binding_proposals (id,company_id,connection_id,kind,administrator_id,connection_revision,app_id,app_policy,destination,expires_at,google_consent,google_unit_id,google_reviewed_tools)
            SELECT $2,$3,connection_id,kind,administrator_id,$4,app_id,app_policy,destination,expires_at,google_consent,$5,google_reviewed_tools
            FROM integration_binding_proposals WHERE id=$1")
            .bind(proposal.id).bind(Uuid::new_v4()).bind(company).bind(revision).bind(unit)
            .execute(&mut *tx).await.unwrap_err();
        assert_eq!(
            err.as_database_error().unwrap().code().as_deref(),
            Some("23514")
        );
        tx.rollback().await.unwrap();
    }
    let mut tx = pool.begin().await.unwrap();
    let error = sqlx::query(
        "UPDATE company_mcp_connections SET google_proposal_id=$3 WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.id)
    .bind(reviewed.id)
    .bind(proposal.id)
    .execute(&mut *tx)
    .await
    .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    // Model a stale competing discovery even if it carries the right tenant and unit.
    sqlx::query("UPDATE integration_binding_proposals AS loser
        SET consumed=true, confirmed_by=winner.confirmed_by, confirmed_account_id=winner.confirmed_account_id,
            google_authorization=winner.google_authorization, google_session_id=winner.google_session_id,
            google_screening_digest=winner.google_screening_digest
        FROM company_mcp_connections AS connection JOIN integration_binding_proposals AS winner
          ON winner.company_id=connection.company_id AND winner.id=connection.google_proposal_id
        WHERE connection.company_id=$1 AND connection.id=$2 AND loser.id=$3")
        .bind(f.company.id).bind(reviewed.id).bind(competing_discovery.id).execute(&mut *tx).await.unwrap();
    let error = sqlx::query(
        "UPDATE company_mcp_connections SET google_proposal_id=$3 WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.id)
    .bind(reviewed.id)
    .bind(competing_discovery.id)
    .execute(&mut *tx)
    .await
    .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE integration_binding_proposals SET google_card_wait=$2 WHERE id=$1")
        .bind(proposal.id)
        .bind(Uuid::new_v4())
        .execute(&mut *tx)
        .await
        .unwrap();
    let error = sqlx::query("SET CONSTRAINTS google_proposal_card_pin IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn gmail_mcp_policy_partial_review_rolls_back_first_tool_on_stale_second_tool() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    let pending = journey.pending().await;
    let (catalogue, _) = journey.discover(&pending).await;
    let p = journey.env.persistence.pool();
    let company = CompanyId::new(catalogue.company_id);
    let actor = WorkflowActor::authenticated(journey.fixture.owner.id).unwrap();
    let operations = journey.env.workflow.mcp_operations();
    let review = |revision, first, second, need_approval| GoogleCatalogReview {
        connection: catalogue.id,
        catalog_revision: revision,
        tools: vec![
            GoogleToolReview {
                name: "create_draft".to_owned().try_into().unwrap(),
                expected_version: first,
                approval_required: need_approval,
            },
            GoogleToolReview {
                name: "get_message".to_owned().try_into().unwrap(),
                expected_version: second,
                approval_required: false,
            },
        ],
        sheet_grants: Vec::new(),
    };
    operations
        .review_google_catalog(company, actor, review(catalogue.revision, None, None, true))
        .await
        .unwrap();
    let reviewed = journey.current(catalogue.id).await;
    let before: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT version,approval_required FROM workflow_mcp_operations
        WHERE company_id=$1 AND connection_id=$2 AND revoked_at IS NULL ORDER BY name",
    )
    .bind(catalogue.company_id)
    .bind(catalogue.id)
    .fetch_all(p)
    .await
    .unwrap();
    let first = Some(before[0].0);
    assert!(matches!(
        operations
            .review_google_catalog(
                company,
                actor,
                review(reviewed.revision, first, Some(Uuid::new_v4()), false)
            )
            .await,
        Err(AppError::Conflict(_))
    ));
    let after: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT version,approval_required FROM workflow_mcp_operations
        WHERE company_id=$1 AND connection_id=$2 AND revoked_at IS NULL ORDER BY name",
    )
    .bind(catalogue.company_id)
    .bind(catalogue.id)
    .fetch_all(p)
    .await
    .unwrap();
    assert_eq!(after, before);
    assert_eq!(
        journey.current(catalogue.id).await.revision,
        reviewed.revision
    );
    operations
        .review_google_catalog(
            company,
            actor,
            review(reviewed.revision, first, Some(before[1].0), false),
        )
        .await
        .unwrap();
    assert_eq!(
        journey.current(catalogue.id).await.revision,
        reviewed.revision + 1
    );
}

async fn generic_mcp_control(
    journey: &Journey,
    reviewed: &CompanyMcpConnection,
) -> (CompanyMcpConnection, Uuid) {
    use crate::use_cases::mcp::{McpConnectionWrite, McpPersistence};
    let discovered = reviewed
        .discovered_tools
        .iter()
        .find(|tool| tool.name.as_str() == "get_message")
        .unwrap()
        .clone();
    let generic = journey
        .env
        .persistence
        .create_mcp_connection(
            reviewed.company_id,
            reviewed.unit_id.unwrap(),
            McpConnectionWrite {
                slug: "generic-fixture".into(),
                endpoint: "https://mcp.example.test/mcp"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                enabled: true,
                auth: McpAuth::None,
                discovered_tools: vec![discovered.clone()],
                tool_grants: vec![discovered.name.clone()],
            },
        )
        .await
        .unwrap();
    let company = CompanyId::new(reviewed.company_id);
    let version = journey
        .env
        .workflow
        .mcp_operations()
        .register_mcp_operation(
            company,
            WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
            McpOperationWrite {
                connection: generic.id,
                catalog_revision: generic.revision,
                expected_version: None,
                operation: McpOperation::review(company, &discovered, ActionEffect::Read, false, 1)
                    .unwrap(),
            },
        )
        .await
        .unwrap();
    (generic, version)
}

#[tokio::test]
async fn gmail_mcp_policy_agent_and_watcher_surfaces_exclude_active_google() {
    use crate::{
        application::{agent::*, workflow::triggers_admin::TriggerAuthoringScope},
        entities::agent_capability::{
            AgentBindingId, AgentBindingSource, AgentId, AgentToolAlias, AgentToolBinding,
        },
        use_cases::{
            agent::{AgentPersistence, AgentWrite},
            company::{CompanyModelConnectionWrite, CompanyPersistence},
        },
    };
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let google_version = proposal.reviewed_tools[0].version;
    journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let (generic, generic_version) = generic_mcp_control(&journey, &reviewed).await;
    let p = journey.env.persistence.as_ref();
    let owner = journey.fixture.owner.id;
    let company = CompanyId::new(reviewed.company_id);
    p.replace_model_connections_for_user(
        owner,
        company.as_uuid(),
        vec![CompanyModelConnectionWrite {
            provider: "openai".into(),
            api_key: Some("fixture-model-key".into()),
            models: vec!["fixture-model".into()],
            is_default: true,
        }],
    )
    .await
    .unwrap();
    let remote = reviewed.discovered_tools[0].name.clone();
    let name = TypeName::parse(remote.as_str()).unwrap();
    let source = |connection, reviewed_version| AgentBindingSource::Mcp {
        connection,
        operation: name.clone(),
        reviewed_version,
        remote_name: remote.clone(),
    };
    for native in [false, true] {
        let slug = if native {
            "native-gmail-check"
        } else {
            "hosted-gmail-check"
        };
        let direct = |source| AgentWrite {
            name: slug.into(),
            slug: slug.into(),
            provider: (!native).then(|| "openai".into()),
            model: (!native).then(|| "fixture-model".into()),
            tool_bindings: Some(vec![AgentToolBinding {
                id: AgentBindingId::new(Uuid::new_v4()),
                alias: AgentToolAlias::parse("gmail_fixture").unwrap(),
                source,
            }]),
            ..Default::default()
        };
        let agent = AgentPersistence::create(
            p,
            company.as_uuid(),
            direct(source(generic.id, generic_version)),
        )
        .await
        .unwrap();
        crate::adapters::persistence::test_support::register_native_agent_address(p, &agent).await;
        let scope = AgentPublicationScope {
            company,
            actor: WorkflowActor::authenticated(owner).unwrap(),
            agent: AgentId::new(agent.id),
        };
        let tools = p
            .tool_connections(scope, AgentToolKind::Mcp, None)
            .await
            .unwrap();
        assert!(tools.items.iter().any(|entry| entry.id == generic.id));
        assert!(tools.items.iter().all(|entry| entry.id != reviewed.id));
        let options = |connection| AgentToolPageRequest {
            scope,
            kind: AgentToolKind::Mcp,
            connection: Some(connection),
            after: None,
        };
        assert_eq!(
            p.tool_options(options(generic.id))
                .await
                .unwrap()
                .items
                .len(),
            1
        );
        assert!(matches!(
            p.tool_options(options(reviewed.id)).await,
            Err(AppError::NotFound(_))
        ));
        let control = p
            .publish_agent(PublishAgent {
                scope,
                expected_draft_revision: agent.draft_revision,
                expected_active_revision: None,
                key: AgentPublicationKey::parse("generic-control").unwrap(),
            })
            .await
            .unwrap();
        assert_eq!(control.definition.model.is_none(), native);
        let mut write = direct(source(reviewed.id, google_version));
        write.tool_bindings = None;
        let forged = p
            .save_company_agent(SaveCompanyAgent {
                scope,
                expected_revision: agent.draft_revision,
                write,
                tools: Some(vec![AgentToolAssignment {
                    binding: None,
                    alias: AgentToolAlias::parse("google").unwrap(),
                    choice: AgentToolChoice::Mcp {
                        connection: reviewed.id,
                        operation: name.clone(),
                        reviewed_version: google_version,
                        remote_name: remote.clone(),
                    },
                }]),
            })
            .await;
        assert!(forged.is_err());
        let draft =
            AgentPersistence::update(p, agent.id, direct(source(reviewed.id, google_version)))
                .await
                .unwrap();
        assert!(
            p.publish_agent(PublishAgent {
                scope,
                expected_draft_revision: draft.draft_revision,
                expected_active_revision: Some(control.id),
                key: AgentPublicationKey::parse("google-denied").unwrap()
            })
            .await
            .is_err()
        );
    }
    let watch = TriggerAuthoringScope {
        company_id: company,
        allow_company_wide: true,
        authorized_desk_ids: vec![],
    };
    let options = journey
        .env
        .workflow
        .triggers_admin()
        .list_read_only_operations(&watch)
        .await
        .unwrap();
    assert!(
        options
            .iter()
            .any(|choice| choice.connection_slug.as_str() == generic.slug.as_str())
    );
    assert!(
        options
            .iter()
            .all(|choice| choice.connection_slug.as_str() != reviewed.slug.as_str())
    );
    let mut tx = p.pool().begin().await.unwrap();
    use crate::domain::workflow::ChangeWatchSourceKind;
    PostgresPersistence::verify_read_only_operation_on(
        &mut tx,
        company,
        None,
        ChangeWatchSourceKind::McpTool,
        generic.slug.as_str(),
        remote.as_str(),
    )
    .await
    .unwrap();
    for kind in [
        ChangeWatchSourceKind::McpTool,
        ChangeWatchSourceKind::ConnectedAppEvent,
    ] {
        assert!(
            PostgresPersistence::verify_read_only_operation_on(
                &mut tx,
                company,
                None,
                kind,
                reviewed.slug.as_str(),
                remote.as_str()
            )
            .await
            .is_err()
        );
    }
    tx.rollback().await.unwrap();
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_policy_access_level_api_and_form_reset_setup_and_worker_denies_disabled() {
    use crate::adapters::http::{
        auth,
        routes::connection_levels::{ConnectionServices, router},
    };
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let active = journey.current(reviewed.id).await;
    let run = admit_fixture(
        &journey.env.workflow,
        &journey.fixture,
        "mcp.call",
        json!({
            "connection":{"literal":"mail"},"tool":{"literal":"get_message"},
            "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
        }),
        Some(active.id),
    )
    .await;
    let sessions = Arc::new(SessionAuthority::new(
        &journey.env.config,
        journey.env.persistence.clone(),
    ));
    let cookie = sessions.cookie(&journey.fixture.owner).await.unwrap();
    let auth = format!("session={}", cookie.value());
    let app = router()
        .with_state(ConnectionServices {
            workflow: journey.env.workflow.clone(),
            mcp_use_cases: journey.env.mcp_use_cases.clone(),
        })
        .layer(axum::middleware::from_fn_with_state(
            sessions,
            auth::require_auth,
        ));
    let api = format!(
        "/api/companies/{}/mcp-connections/{}/access-level",
        active.company_id, active.id
    );
    let ui = format!(
        "/ui/companies/{}/mcp-connections/{}/access-level",
        active.company_id, active.id
    );
    let submit = |method, path: String, kind, body: String| {
        app.clone().oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::COOKIE, &auth)
                .header(header::CONTENT_TYPE, kind)
                .body(Body::from(body))
                .unwrap(),
        )
    };
    let response = submit(
        "PUT",
        api.clone(),
        "application/json",
        json!({"expected_revision":active.revision,"access_level":1}).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let reset = journey.current(active.id).await;
    assert!(!reset.enabled && reset.auth == McpAuth::None && reset.tool_grants.is_empty());
    assert_eq!(reset.revision, active.revision + 1);
    let peer = journey.server.counts();
    drive_fixture(&journey, run).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(active.company_id)
            .bind(run)
            .fetch_one(journey.env.persistence.pool())
            .await
            .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(journey.server.counts(), peer);
    let discover = journey.proposal(&reset).await;
    journey
        .confirm(discover.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let discovering = journey.current(active.id).await;
    let response = submit(
        "POST",
        ui,
        "application/x-www-form-urlencoded",
        format!("expected_revision={}&access_level=0", discovering.revision),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let reset = journey.current(active.id).await;
    assert_eq!(reset.revision, discovering.revision + 1);
    assert_eq!(reset.auth, McpAuth::None);
    assert!(!reset.enabled);
    assert!(
        journey
            .env
            .mcp_use_cases
            .refresh_google(
                journey.fixture.member.id,
                journey.owner.clone(),
                discover.id
            )
            .await
            .is_err()
    );

    let (generic, _) = generic_mcp_control(&journey, &reviewed).await;
    let response = submit(
        "PUT",
        format!(
            "/api/companies/{}/mcp-connections/{}/access-level",
            generic.company_id, generic.id
        ),
        "application/json",
        json!({"expected_revision":generic.revision,"access_level":1}).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let generic_after = journey.current(generic.id).await;
    assert!(generic_after.enabled);
    assert_eq!(generic_after.tool_grants, generic.tool_grants);
    assert_eq!(generic_after.revision, generic.revision + 1);
}

#[tokio::test]
async fn gmail_mcp_policy_frozen_slot_substitution_regrant_and_member_loss() {
    use crate::use_cases::company_invite::{CompanyInvitePersistence, RemoveCompanyMember};
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let grant = journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let (generic, _) = generic_mcp_control(&journey, &reviewed).await;
    let workflow = &journey.env.workflow;
    let prep = || {
        Box::pin(prepare_fixture(
            workflow,
            &journey.fixture,
            "mcp.call",
            json!({
                "connection":{"literal":"mail"},"tool":{"literal":"get_message"},
                "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
            }),
            Some(reviewed.id),
        ))
    };
    let candidate = prep().await;
    workflow
        .definitions(vec![], candidate.selections)
        .publish(candidate.publish)
        .await
        .unwrap();
    let mut swap = candidate.binding;
    swap.resources.insert(
        ResourceName::parse("mail").unwrap(),
        RuntimeResourceId::new(generic.id),
    );
    assert!(
        workflow.bindings().configure(swap).await.is_err(),
        "same-schema generic connection cannot satisfy a Google selection"
    );
    let p = journey.env.persistence.as_ref();
    let candidate = prep().await;
    let version = candidate.publish.version;
    workflow
        .definitions(vec![], candidate.selections)
        .publish(candidate.publish)
        .await
        .unwrap();
    let stored = sqlx::query("UPDATE workflow_version_mcp_selections SET slot_name='sibling_slot' WHERE company_id=$1 AND version_id=$2 AND slot_name='mail'")
        .bind(reviewed.company_id).bind(version.as_uuid()).execute(p.pool()).await.unwrap();
    assert_eq!(stored.rows_affected(), 1);
    assert!(
        workflow
            .bindings()
            .configure(candidate.binding)
            .await
            .is_err(),
        "a valid Google connection has to match the exact frozen slot"
    );

    let candidate = prep().await;
    workflow
        .definitions(vec![], candidate.selections)
        .publish(candidate.publish)
        .await
        .unwrap();
    let run = admit_published_fixture(workflow, candidate.binding).await;
    let before = journey.server.counts();
    let changed = sqlx::query("UPDATE integration_use_grants SET revision=revision+1 WHERE id=$1")
        .bind(grant.id.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    drive_fixture(&journey, run).await;
    let state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(reviewed.company_id)
            .bind(run)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(journey.server.counts(), before);
    p.remove_member(RemoveCompanyMember {
        actor_id: journey.fixture.owner.id,
        company_id: reviewed.company_id,
        member_user_id: journey.fixture.member.id,
    })
    .await
    .unwrap();
    assert!(!journey.current(reviewed.id).await.enabled);
    assert!(
        journey
            .confirm(proposal.id, &account, Journey::acceptance())
            .await
            .is_err()
    );
    assert_eq!(journey.server.counts(), before);
    assert_eq!(journey.token.calls(), 1);
}

#[tokio::test]
async fn gmail_mcp_consent_sibling_manager_cannot_review_catalogue() {
    let journey = Box::pin(Journey::new()).await;
    let fixture = &journey.fixture;
    let delegation = fixture.delegation().await;
    let installed = journey
        .install(fixture.owner.id, delegation.unit.as_uuid())
        .await
        .unwrap();
    let location = installed.headers()[header::LOCATION].to_str().unwrap();
    let id = Uuid::parse_str(location.rsplit('/').next().unwrap()).unwrap();
    let pending = journey.current(id).await;
    let (discovered, _) = journey.discover(&pending).await;
    let result = journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            CompanyId::new(fixture.company.id),
            WorkflowActor::authenticated(delegation.sibling.id).unwrap(),
            GoogleCatalogReview {
                connection: id,
                catalog_revision: discovered.revision,
                tools: vec![GoogleToolReview {
                    name: "get_message".to_owned().try_into().unwrap(),
                    expected_version: None,
                    approval_required: false,
                }],
                sheet_grants: Vec::new(),
            },
        )
        .await;
    assert!(matches!(
        result,
        Err(AppError::NotFound(_) | AppError::Forbidden(_))
    ));
    assert_eq!(journey.current(id).await.revision, discovered.revision);
    assert!(journey.current(id).await.tool_grants.is_empty());
    assert_eq!(
        review_first(&journey, &discovered).await.tool_grants.len(),
        1
    );
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_policy_review_crossing_discovery_deadline_rolls_back() {
    let journey = Box::pin(Journey::new()).await;
    let pending = journey.pending().await;
    let (discovered, _) = journey.discover(&pending).await;
    let pool = journey.env.persistence.pool();
    sqlx::raw_sql(
        "CREATE SEQUENCE fixture_review_entered;
         CREATE FUNCTION pause_fixture_mcp_review() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
            PERFORM nextval('fixture_review_entered');
            PERFORM pg_sleep(2);
            RETURN NEW;
         END $$;
         CREATE TRIGGER pause_fixture_mcp_review BEFORE INSERT ON workflow_mcp_operations
         FOR EACH ROW EXECUTE FUNCTION pause_fixture_mcp_review();",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE integration_binding_proposals SET expires_at=clock_timestamp()+interval '1 second'
        WHERE id=(SELECT google_proposal_id FROM company_mcp_connections WHERE company_id=$1 AND id=$2)")
        .bind(discovered.company_id).bind(discovered.id).execute(pool).await.unwrap();
    let result = journey
        .env
        .workflow
        .mcp_operations()
        .review_google_catalog(
            CompanyId::new(discovered.company_id),
            WorkflowActor::authenticated(journey.fixture.owner.id).unwrap(),
            GoogleCatalogReview {
                connection: discovered.id,
                catalog_revision: discovered.revision,
                tools: vec![GoogleToolReview {
                    name: discovered.discovered_tools[0].name.clone(),
                    expected_version: None,
                    approval_required: false,
                }],
                sheet_grants: Vec::new(),
            },
        )
        .await;
    assert!(matches!(result, Err(AppError::Conflict(_))));
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT is_called FROM fixture_review_entered")
            .fetch_one(pool)
            .await
            .unwrap(),
        "the review passed its initial deadline check and entered the write"
    );
    let operations: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2",
    )
    .bind(discovered.company_id)
    .bind(discovered.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(operations, 0);
    let unchanged = journey.current(discovered.id).await;
    assert_eq!(unchanged.revision, discovered.revision);
    assert!(unchanged.tool_grants.is_empty() && !unchanged.enabled);
}

#[tokio::test]
async fn gmail_mcp_consent_revocation_wins_after_custody_commit() {
    for card in [false, true] {
        let journey = Box::pin(Journey::new()).await;
        Box::pin(revoke_after_vault_commit(&journey, card)).await;
    }
}

async fn revoke_after_vault_commit(journey: &Journey, card: bool) {
    use crate::adapters::persistence::integrations::renewal_tests::commit_proxy::{
        CommitProxy, Fault,
    };
    use crate::application::ports::connect_card_sessions::{
        ConnectCardSession, ConnectCardSessions,
    };
    use crate::application::use_cases::integration_binding::{
        GoogleCardConfirmation, IntegrationBindings,
    };
    use crate::domain::integrations::authority::ApprovedDestination;

    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let p = &journey.env.persistence;
    let f = &journey.fixture;
    let another_session = owner_headers(journey, &f.member).await;
    assert_ne!(
        another_session[header::COOKIE],
        journey.headers[header::COOKIE]
    );
    let (run, command) = if card {
        let run = admit_fixture(
            &journey.env.workflow,
            f,
            "integration.request_connect",
            json!({
                "app":{"literal":APP},"destination":{"literal":GMAIL_MCP_ENDPOINT},
                "proposal_id":{"literal":proposal.id},"recipient_user_id":{"literal":f.member.id},
            }),
            None,
        )
        .await;
        drive_fixture(journey, run).await;
        let correlation: String = sqlx::query_scalar("SELECT correlation FROM workflow_integration_card_waits WHERE company_id=$1 AND run_id=$2")
            .bind(f.company.id).bind(run).fetch_one(p.pool()).await.unwrap();
        let card_session = p
            .open(
                f.member.id,
                &ConnectCardSession {
                    company_id: f.company.id,
                    app_id: APP.into(),
                    destination: GMAIL_MCP_ENDPOINT.into(),
                    proposal_id: Some(proposal.id),
                    run_id: Some(run),
                    correlation: Some(correlation.clone()),
                },
            )
            .await
            .unwrap();
        (
            Some(run),
            Some(GoogleCardConfirmation {
                owner: journey.owner.clone(),
                company: f.company.id,
                run,
                correlation,
                proposal: proposal.id,
                card_session,
                app: Journey::app(),
                destination: ApprovedDestination::parse(GMAIL_MCP_ENDPOINT).unwrap(),
                account: account.id,
                authorization: account.authorization_revision,
                screening_acceptance: Journey::acceptance(),
            }),
        )
    } else {
        (None, None)
    };
    let proxy = CommitProxy::new(p.pool(), Fault::PauseGrantCommit).await;
    let gate = proxy.gate();
    let hold = gate.acquire().await.unwrap();
    let bindings = proxy_bindings(journey, &proxy, ProxyDatabase::Custody).await;
    let confirm = async {
        if let Some(command) = command {
            bindings
                .confirm_google_card(
                    command,
                    journey.env.workflow.decision_notices(),
                    &journey.env.config.app_domain_name,
                )
                .await
                .map(|installed| assert!(installed))
        } else {
            bindings
                .confirm_screened(
                    journey.owner.clone(),
                    proposal.id,
                    account.id,
                    account.authorization_revision,
                    Journey::acceptance(),
                )
                .await
                .map(|_| ())
        }
    };
    let business_key = format!("mcp/{}/{}", f.company.id, reviewed.id);
    let revoke = async {
        proxy.wait_drop().await;
        let grants = journey
            .env
            .integrations
            .inspect_grants(&journey.owner, account.id, None)
            .await
            .unwrap();
        let grant = grants
            .grants
            .into_iter()
            .find(|grant| grant.binding.as_str() == business_key)
            .unwrap();
        assert!(grant.enabled);
        let (status, _) = form_request(
            &consent_router(journey),
            &another_session,
            "POST",
            &format!("/ui/profile/vault/grants/{}/revoke", grant.id.as_uuid()),
            &[("expected_revision", &grant.revision.get().to_string())],
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        drop(hold);
        grant.id
    };
    let (result, grant) = tokio::join!(confirm, revoke);
    assert!(matches!(result, Err(AppError::Forbidden(_))), "{result:?}");
    let current = journey.current(reviewed.id).await;
    assert!(!current.enabled);
    assert_eq!(current.auth, reviewed.auth);
    assert_eq!(current.revision, reviewed.revision);
    let state = consent_state(journey, proposal.id, run).await;
    assert_eq!(state[0]["consumed"], json!(false));
    assert_eq!(state[3], 0);
    assert_eq!(state[4], 0);
    let enabled: bool =
        sqlx::query_scalar("SELECT enabled FROM integration_use_grants WHERE id=$1")
            .bind(grant.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert!(!enabled);
    assert_eq!(journey.server.counts().calls, 0);
}

enum ProxyDatabase {
    Custody,
    Host,
}

async fn proxy_bindings(
    journey: &Journey,
    proxy: &crate::adapters::persistence::integrations::renewal_tests::commit_proxy::CommitProxy,
    database: ProxyDatabase,
) -> PostgresIntegrationBindings {
    let pool = crate::adapters::persistence::test_support::pool_options()
        .max_connections(2)
        .connect_with(proxy.options.clone())
        .await
        .unwrap();
    let proxied = PostgresPersistence::with_credential_cipher(pool, CredentialCipher::for_test());
    let regular = journey.env.persistence.as_ref().clone();
    let (host, custody) = match database {
        ProxyDatabase::Custody => (regular, proxied),
        ProxyDatabase::Host => (proxied, regular),
    };
    let oauth = IntegrationOAuthConfig::from_lookup(|key| match key {
        "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => Some("google-client-fixture".into()),
        "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET" => Some("client-secret-sentinel".into()),
        _ => None,
    })
    .unwrap();
    let registry = crate::infra::integrations::registry_with_scripted_oauth(
        &journey.env.config,
        &oauth,
        Arc::new(OAuthHttpClient::scripted(journey.token.url.clone(), None)),
    )
    .unwrap();
    PostgresIntegrationBindings {
        persistence: host,
        vault: PostgresVault::with_registry(custody, Arc::new(registry)),
    }
}

#[tokio::test]
async fn gmail_mcp_consent_owner_discovery_rejects_workflow_invalid_schemas() {
    for (input, output) in [
        (
            json!({"type":"object","description":"fixture ".repeat(4300)}),
            json!({"type":"object","description":"fixture ".repeat(4300)}),
        ),
        (
            json!({"$schema":"http://json-schema.org/draft-07/schema#","type":"object"}),
            json!({"type":"object"}),
        ),
    ] {
        let journey = Box::pin(Journey::new()).await;
        crate::application::services::tool_schema::compile(&input).unwrap();
        crate::application::services::tool_schema::compile(&output).unwrap();
        journey.server.replace_tools(vec![McpDiscoveredTool {
            name: "get_message".to_owned().try_into().unwrap(),
            description: "Fixture schema".into(),
            input_schema: input,
            output_schema: Some(output),
        }]);
        let pending = journey.pending().await;
        let account = journey.account().await;
        let proposal = journey.proposal(&pending).await;
        journey
            .confirm(proposal.id, &account, Journey::acceptance())
            .await
            .unwrap();
        assert!(
            journey
                .env
                .mcp_use_cases
                .refresh_google(
                    journey.fixture.member.id,
                    journey.owner.clone(),
                    proposal.id
                )
                .await
                .is_err()
        );
        let reset = journey.current(pending.id).await;
        assert!(!reset.enabled && reset.auth == McpAuth::None);
        assert!(reset.discovered_tools.is_empty() && reset.tool_grants.is_empty());
        assert_eq!(journey.server.counts().calls, 0);
        assert_eq!(journey.server.counts().catalogs, 1);
    }
}

#[tokio::test]
async fn gmail_mcp_policy_malformed_wire_schema_requires_fresh_review() {
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let args = || {
        json!({
            "connection":{"literal":"mail"},"tool":{"literal":"get_message"},
            "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
        })
    };
    let workflow = &journey.env.workflow;
    let run = admit_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        args(),
        Some(reviewed.id),
    )
    .await;
    let original = reviewed.discovered_tools.clone();
    let mut malformed = original.clone();
    malformed[0].output_schema = Some(json!({"type":7}));
    journey.server.replace_tools(malformed);
    let before = journey.server.counts();
    drive_fixture(&journey, run).await;
    let after = journey.server.counts();
    assert!(after.catalogs > before.catalogs && after.deletes > before.deletes);
    assert_eq!(after.calls, 0);
    let reset = journey.current(reviewed.id).await;
    assert!(!reset.enabled && reset.auth == McpAuth::None && reset.tool_grants.is_empty());
    journey.server.replace_tools(original);
    let candidate = prepare_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        args(),
        Some(reviewed.id),
    )
    .await;
    assert!(
        workflow
            .definitions(vec![], candidate.selections)
            .publish(candidate.publish)
            .await
            .is_err()
    );
    assert_eq!(journey.server.counts(), after);
    assert_eq!(journey.token.calls(), 1);
}

#[path = "ui_integrations_google_repair_tests.rs"]
mod repair_tests;

#[path = "ui_integrations_gmail_reply_tests.rs"]
mod gmail_reply_tests;

#[path = "ui_integrations_calendar_tests.rs"]
mod calendar_tests;

#[path = "ui_integrations_sheets_grant_tests.rs"]
mod sheets_grant_tests;

#[path = "ui_integrations_sheets_publication_tests.rs"]
mod sheets_publication_tests;

#[path = "ui_integrations_sheets_dispatch_tests.rs"]
mod sheets_dispatch_tests;

#[path = "ui_integrations_sheets_journey_tests.rs"]
mod sheets_journey_tests;
