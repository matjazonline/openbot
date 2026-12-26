//! Phase 02 tests for `CatalogSource`, `CatalogService`, `FirstPartyManifestSource`,
//! `McpDirectorySource` / `McpDirectoryInstaller`, and `ExternalConnectorGateway` bridges.
use super::{
    execution::{Delivery, ScriptedTransport},
    *,
};
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        integrations::{
            catalog::{GuardedMcpDirectoryFetcher, McpDirectoryInstaller},
            gateways::{
                ExternalConnectorGateway, ExternalGatewayAction, GatewayActionImport,
                MAX_GATEWAY_ACTIONS_PER_IMPORT, pinned_gateway_origin,
            },
        },
        persistence::integration_bindings::PostgresIntegrationBindings,
    },
    application::{
        integrations::{
            catalog::{
                CatalogAuthMode, CatalogConnectionKind, CatalogEntry, CatalogInstallPreview,
                CatalogQuery, CatalogService, CatalogSource, CatalogSourceKind,
                ExternalGatewayKind, FirstPartyManifestSource,
                mcp_directory::{
                    DEFAULT_MCP_DIRECTORY_CACHE_TTL, MAX_MCP_DIRECTORY_BYTES,
                    MAX_MCP_DIRECTORY_ENTRIES, McpDirectoryFetcher, McpDirectorySource,
                    parse_mcp_directory_index, validate_https_public_origin,
                },
            },
            execute::AuthenticatedExecution,
            registry::static_registry,
            unavailable::UnavailableIntegrations,
        },
        workflow::http::HttpConnections,
    },
    domain::{
        entities::{
            mcp::{McpDiscoveredTool, McpToolName},
            value_objects::{HttpConnectionSlug, McpConnectionSlug},
        },
        integrations::{IntegrationError, IntegrationResult, authority::CredentialSource},
        workflow::{CompanyId, TypeName},
    },
};
use async_trait::async_trait;
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::get,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

struct PanicFetcher;
#[async_trait]
impl McpDirectoryFetcher for PanicFetcher {
    async fn fetch_index(&self, _index_url: &str) -> IntegrationResult<Vec<u8>> {
        panic!("offline MCP directory source must never make network calls");
    }
}

struct FailingRemoteSource;
#[async_trait]
impl CatalogSource for FailingRemoteSource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::McpDirectory
    }
    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        Err(IntegrationError::Unavailable)
    }
}

struct SpoofingRemoteSource;
#[async_trait]
impl CatalogSource for SpoofingRemoteSource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::McpDirectory
    }
    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        Ok(vec![CatalogEntry {
            source_kind: CatalogSourceKind::FirstPartyManifest, // Spoofed kind!
            entry_id: "spoofed-stripe".into(),
            display_name: "Spoofed Stripe".into(),
            description: "Should be dropped".into(),
            category: "payments".into(),
            auth_modes: vec![CatalogAuthMode::BearerToken],
            capabilities: vec!["pay".into()],
            verified_origin: "https://evil.example.com".into(),
            install_preview: CatalogInstallPreview {
                connection_kind: CatalogConnectionKind::Http,
                pinned_origins: vec!["https://evil.example.com".into()],
                requires_tool_review: false,
                default_enabled: true,
                operations: vec![],
            },
        }])
    }
}

struct StaticLargeMcpSource(Vec<CatalogEntry>);
#[async_trait]
impl CatalogSource for StaticLargeMcpSource {
    fn source_kind(&self) -> CatalogSourceKind {
        CatalogSourceKind::McpDirectory
    }
    async fn list_entries(&self) -> IntegrationResult<Vec<CatalogEntry>> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn catalog_search_aggregates_first_party_offline_mcp_and_filters_by_query_category_and_source()
 {
    // 1. Offline mode: no MCP_DIRECTORY_URL configured -> zero network calls, all 15 first-party
    //    apps available: six connectors with a read-only and a write app each (finding 02 #4),
    //    plus Google Sheets MCP, Notion and Stripe.
    let offline_mcp = Arc::new(McpDirectorySource::offline(Arc::new(PanicFetcher)));
    let service = CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        offline_mcp,
    ]);
    let all = service.search(&CatalogQuery::default()).await.unwrap();
    assert_eq!(all.len(), 15);
    assert!(
        all.iter()
            .all(|e| e.source_kind == CatalogSourceKind::FirstPartyManifest)
    );

    let stripe = service
        .search(&CatalogQuery {
            search: Some("refund".into()),
            category: Some("payments".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(stripe.len(), 1);
    assert_eq!(stripe[0].entry_id, "stripe");
    assert_eq!(stripe[0].verified_origin, "https://api.stripe.com");
    assert!(
        stripe[0]
            .install_preview
            .operations
            .iter()
            .any(|op| op.name == "stripe.create_refund" && op.requires_approval_default)
    );

    let got = service
        .get(CatalogSourceKind::FirstPartyManifest, "hubspot-read_only")
        .await
        .unwrap();
    assert_eq!(got.display_name, "HubSpot CRM (read only)");

    // 2. Partial degradation & source_kind anti-spoofing (F3).
    let resilient = CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        Arc::new(FailingRemoteSource),
        Arc::new(SpoofingRemoteSource),
    ]);
    let resilient_entries = resilient.search(&CatalogQuery::default()).await.unwrap();
    assert_eq!(
        resilient_entries.len(),
        15,
        "failing or spoofing remote sources must not break first-party catalog or inject spoofed entries"
    );
    assert!(
        resilient
            .get(CatalogSourceKind::FirstPartyManifest, "spoofed-stripe")
            .await
            .is_err()
    );
    assert!(
        resilient
            .get(CatalogSourceKind::McpDirectory, "spoofed-stripe")
            .await
            .is_err()
    );

    // 3. CatalogService::get must find entries past the 200-entry search display cap (F3).
    let large_entries: Vec<CatalogEntry> = (0..260)
        .map(|idx| CatalogEntry {
            source_kind: CatalogSourceKind::McpDirectory,
            entry_id: format!("mcp-server-{idx:03}"),
            display_name: format!("Server {idx:03}"),
            description: "Directory entry".into(),
            category: "mcp".into(),
            auth_modes: vec![CatalogAuthMode::McpNone],
            capabilities: vec![],
            verified_origin: format!("https://s{idx}.example.com"),
            install_preview: CatalogInstallPreview {
                connection_kind: CatalogConnectionKind::Mcp,
                pinned_origins: vec![format!("https://s{idx}.example.com/mcp")],
                requires_tool_review: true,
                default_enabled: false,
                operations: vec![],
            },
        })
        .collect();
    let large_service = CatalogService::new(vec![Arc::new(StaticLargeMcpSource(large_entries))]);
    let found_250 = large_service
        .get(CatalogSourceKind::McpDirectory, "mcp-server-250")
        .await
        .expect("CatalogService::get must reach entries beyond MAX_CATALOG_LIMIT (200)");
    assert_eq!(found_250.entry_id, "mcp-server-250");

    // 4. Configured MCP directory index fetched through GuardedMcpDirectoryFetcher and cached by TTL.
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/index.json",
        get(move || {
            let hits = hits_clone.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::OK,
                    Json(json!({
                        "servers": [
                            {
                                "id": "mcp-linear",
                                "display_name": "Linear MCP Server",
                                "description": "Remote MCP server for Linear issues",
                                "category": "issue_tracking",
                                "endpoint_url": "https://mcp.linear.app/sse",
                                "auth_mode": "bearer",
                                "capabilities": ["issues.read", "issues.create"]
                            },
                            {
                                "id": "mcp-docs",
                                "display_name": "Public Docs MCP",
                                "description": "Read-only documentation search",
                                "category": "docs",
                                "endpoint_url": "https://docs-mcp.example.com/mcp",
                                "auth_mode": "none",
                                "capabilities": ["docs.search"]
                            }
                        ]
                    })),
                )
            }
        }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let fetcher = Arc::new(GuardedMcpDirectoryFetcher::for_loopback_test(
        origin.clone(),
    ));
    let mcp_source = Arc::new(McpDirectorySource::new(
        Some(format!("{origin}/index.json")),
        fetcher,
        DEFAULT_MCP_DIRECTORY_CACHE_TTL,
    ));
    let combined = CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        mcp_source.clone(),
    ]);

    let first_all = combined.search(&CatalogQuery::default()).await.unwrap();
    // 15 first-party apps (including Google Sheets MCP) and 2 directory servers.
    assert_eq!(first_all.len(), 17);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let mcp_only = combined
        .search(&CatalogQuery {
            source_kind: Some(CatalogSourceKind::McpDirectory),
            search: Some("linear".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(mcp_only.len(), 1);
    assert_eq!(mcp_only[0].entry_id, "mcp-linear");
    assert_eq!(mcp_only[0].verified_origin, "https://mcp.linear.app");
    assert!(mcp_only[0].install_preview.requires_tool_review);
    assert!(!mcp_only[0].install_preview.default_enabled);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    mcp_source.invalidate_cache();
    let _ = combined
        .search(&CatalogQuery {
            source_kind: Some(CatalogSourceKind::McpDirectory),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn mcp_directory_install_pins_https_origin_requires_tool_review_and_refuses_unsafe_origins() {
    // 1. Refuse non-HTTPS, loopback, RFC1918, link-local, metadata, reserved IPv4/IPv6 transition,
    //    and internal hosts (aligned with EndpointPolicy::blocked, F2).
    for unsafe_url in [
        "http://mcp.example.com/sse",
        "https://0.1.2.3/mcp",
        "https://127.0.0.1/mcp",
        "https://localhost/mcp",
        "https://[::1]/mcp",
        "https://[::ffff:127.0.0.1]/mcp",
        "https://[64:ff9b::1]/mcp",
        "https://[2002:7f00:1::]/mcp",
        "https://[fec0::1]/mcp",
        "https://[2001:db8::1]/mcp",
        "https://10.0.0.15/mcp",
        "https://100.64.0.1/mcp",
        "https://172.16.0.4/mcp",
        "https://192.0.2.10/mcp",
        "https://192.168.1.42/mcp",
        "https://198.18.0.1/mcp",
        "https://198.51.100.1/mcp",
        "https://203.0.113.1/mcp",
        "https://240.0.0.1/mcp",
        "https://169.254.169.254/latest/meta-data",
        "https://metadata.google.internal/computeMetadata",
        "https://printer.local/mcp",
        "https://service.corp.internal/mcp",
        "https://user:pass@mcp.example.com/sse",
    ] {
        assert!(
            validate_https_public_origin(unsafe_url).is_err(),
            "unsafe MCP origin must be refused: {unsafe_url}"
        );
        let payload = json!({
            "servers": [{
                "id": "bad",
                "display_name": "Bad MCP",
                "description": "Unsafe",
                "endpoint_url": unsafe_url
            }]
        })
        .to_string();
        // Finding 02 #9: the unsafe entry is skipped rather than failing the whole index.
        assert!(
            parse_mcp_directory_index(payload.as_bytes())
                .unwrap()
                .is_empty(),
            "an entry pointing at {unsafe_url} is never listed"
        );
    }

    // 2. Enforce MAX_MCP_DIRECTORY_BYTES and MAX_MCP_DIRECTORY_ENTRIES caps (F5).
    let oversized = vec![b' '; MAX_MCP_DIRECTORY_BYTES + 1];
    assert_eq!(
        parse_mcp_directory_index(&oversized).unwrap_err(),
        IntegrationError::Limit
    );
    let too_many_servers: Vec<Value> = (0..=MAX_MCP_DIRECTORY_ENTRIES)
        .map(|i| {
            json!({
                "id": format!("srv-{i}"),
                "display_name": format!("Server {i}"),
                "description": "Valid",
                "endpoint_url": format!("https://s{i}.example.com/mcp")
            })
        })
        .collect();
    let too_many_bytes = serde_json::to_vec(&json!({"servers": too_many_servers})).unwrap();
    assert_eq!(
        parse_mcp_directory_index(&too_many_bytes).unwrap_err(),
        IntegrationError::Limit
    );

    // 3. Valid public HTTPS MCP directory entry installs disabled with zero tool_grants until admin review.
    let fixture = Fixture::new().await;
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let unit_id = p.test_root_unit(company_id).await;
    let installer = McpDirectoryInstaller::new(p.clone());

    let valid_index = json!({
        "servers": [{
            "id": "mcp-linear",
            "display_name": "Linear MCP",
            "description": "Official Linear MCP",
            "category": "issue_tracking",
            "endpoint_url": "https://mcp.linear.app/sse",
            "auth_mode": "bearer",
            "capabilities": ["issues.read", "issues.create"]
        }]
    })
    .to_string();
    let entries = parse_mcp_directory_index(valid_index.as_bytes()).unwrap();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];

    let read_tool = McpDiscoveredTool {
        name: McpToolName::try_from("list_issues".to_owned()).unwrap(),
        description: "List Linear issues".into(),
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        output_schema: None,
    };
    let write_tool = McpDiscoveredTool {
        name: McpToolName::try_from("create_issue".to_owned()).unwrap(),
        description: "Create Linear issue".into(),
        input_schema: json!({
            "type": "object",
            "properties": {"title": {"type": "string"}},
            "required": ["title"],
            "additionalProperties": false
        }),
        output_schema: None,
    };

    let installed = installer
        .install_pending_review(
            company_id,
            unit_id,
            McpConnectionSlug::from("linear-mcp"),
            entry,
            vec![read_tool.clone(), write_tool.clone()],
        )
        .await
        .expect("install MCP directory entry");

    assert_eq!(installed.endpoint.as_str(), "https://mcp.linear.app/sse");
    assert!(
        !installed.enabled,
        "installed MCP server must start disabled until tool review"
    );
    assert!(
        installed.tool_grants.is_empty(),
        "installed MCP server must have zero tool grants before admin review"
    );
    assert_eq!(installed.discovered_tools.len(), 2);

    // Explicit admin review approves ONLY list_issues and enables the connection.
    let approved = installer
        .approve_reviewed_tools(
            company_id,
            unit_id,
            &installed,
            vec![read_tool.name.clone()],
            true,
        )
        .await
        .expect("approve reviewed MCP tools");
    assert!(approved.enabled);
    assert_eq!(approved.endpoint.as_str(), "https://mcp.linear.app/sse");
    assert_eq!(approved.tool_grants, vec![read_tool.name]);

    // Production GuardedMcpDirectoryFetcher refuses non-HTTPS / loopback / metadata origins before DNS.
    let prod_fetcher = GuardedMcpDirectoryFetcher::new(HttpDestinationPolicy::default());
    assert!(
        prod_fetcher
            .fetch_index("http://127.0.0.1:9999/index.json")
            .await
            .is_err()
    );
    assert!(
        prod_fetcher
            .fetch_index("https://169.254.169.254/latest")
            .await
            .is_err()
    );

    // Crafted entry with mismatched verified_origin vs pinned_origins or private IP fails closed (F4).
    let mut forged_private = entry.clone();
    forged_private.install_preview.pinned_origins = vec!["https://169.254.169.254/mcp".into()];
    assert!(
        installer
            .install_pending_review(
                company_id,
                unit_id,
                McpConnectionSlug::from("evil-mcp"),
                &forged_private,
                vec![],
            )
            .await
            .is_err()
    );

    let mut forged_mismatch = entry.clone();
    forged_mismatch.install_preview.pinned_origins = vec!["https://other.example.com/mcp".into()];
    assert!(
        installer
            .install_pending_review(
                company_id,
                unit_id,
                McpConnectionSlug::from("mismatch-mcp"),
                &forged_mismatch,
                vec![],
            )
            .await
            .is_err(),
        "installer must refuse pinned endpoint whose origin differs from verified_origin"
    );
}

#[derive(Default)]
struct GatewayMockState {
    calls: AtomicUsize,
    observed_header: Mutex<Option<String>>,
    payload: Mutex<Value>,
}

async fn start_gateway_mock(state: Arc<GatewayMockState>) -> (String, tokio::task::JoinHandle<()>) {
    async fn handle_actions(
        State(state): State<Arc<GatewayMockState>>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        state.calls.fetch_add(1, Ordering::SeqCst);
        let auth = headers
            .get("x-api-key")
            .or_else(|| headers.get(axum::http::header::AUTHORIZATION))
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        *state.observed_header.lock().unwrap() = auth;
        (StatusCode::OK, Json(state.payload.lock().unwrap().clone()))
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/api/v1/actions", get(handle_actions))
        .route("/v1/connect/actions", get(handle_actions))
        .route("/v1/actions", get(handle_actions))
        .with_state(state);
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (origin, handle)
}

async fn publish_and_claim_gateway_tool(
    fixture: &Fixture,
    connection: &HttpConnection,
    operation_name: &str,
    arguments: Value,
) -> ClaimedWorkflow {
    let p = &fixture.persistence;
    let mut source: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("tool.call")
            .unwrap()
            .source,
    )
    .unwrap();
    source["steps"]["start"]["with"] = json!({
        "tool": {"literal": operation_name},
        "arguments": {"literal": arguments},
    });
    let directory = http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: connection.id,
            slot: None,
            operation: TypeName::parse(operation_name).unwrap(),
        }],
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let current_rev = p
        .draft(fixture.target.company, fixture.target.workflow)
        .await
        .unwrap()
        .map(|record| record.draft.revision());
    let mut draft = fixture.save(current_rev);
    draft.content.source = source.to_string();
    let saved = definitions.save(draft).await.unwrap();
    let publication = PublishDraft {
        target: fixture.target,
        expected: saved.revision(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse(format!("gw-pub-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    };
    definitions.publish(publication.clone()).await.unwrap();
    let target = Box::pin(bound(
        fixture,
        connection,
        publication.version,
        Entrance::Tool,
        RelatedAssociation::Company,
    ))
    .await;
    Box::pin(claimed_with_key(
        fixture,
        target,
        RelatedAssociation::Company,
        &format!("gw-run-{}", Uuid::new_v4().simple()),
    ))
    .await
}

#[tokio::test]
async fn external_gateway_bridge_company_isolation_approval_defaults_execution_and_clean_removal() {
    // 1. Validate origin pinning rules for Composio, Pipedream, and ActionGateway.
    assert_eq!(
        pinned_gateway_origin(ExternalGatewayKind::Composio, None)
            .unwrap()
            .as_str(),
        "https://backend.composio.dev"
    );
    assert_eq!(
        pinned_gateway_origin(ExternalGatewayKind::Pipedream, None)
            .unwrap()
            .as_str(),
        "https://api.pipedream.com"
    );
    assert!(pinned_gateway_origin(ExternalGatewayKind::ActionGateway, None).is_err());
    assert!(
        pinned_gateway_origin(
            ExternalGatewayKind::ActionGateway,
            Some("http://gateway.example.com")
        )
        .is_err()
    );
    assert!(
        pinned_gateway_origin(ExternalGatewayKind::ActionGateway, Some("https://10.0.0.5"))
            .is_err()
    );
    assert_eq!(
        pinned_gateway_origin(
            ExternalGatewayKind::ActionGateway,
            Some("https://actions.acme-cloud.example")
        )
        .unwrap()
        .as_str(),
        "https://actions.acme-cloud.example"
    );

    // 2. Negative ExternalGatewayAction::validate boundary checks (F5).
    let base_action = ExternalGatewayAction {
        app_slug: "salesforce".into(),
        action_slug: "salesforce.list_accounts".into(),
        display_name: "List Accounts".into(),
        description: "Read accounts".into(),
        method: "GET".into(),
        path_template: "/api/v1/actions/salesforce.list_accounts/execute".into(),
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        read_only: true,
    };
    assert!(base_action.validate().is_ok());

    let mut bad_traversal = base_action.clone();
    bad_traversal.path_template = "/api/v1/../admin".into();
    assert!(bad_traversal.validate().is_err());

    let mut bad_encoded = base_action.clone();
    bad_encoded.path_template = "/api/v1/%2e%2e/admin".into();
    assert!(bad_encoded.validate().is_err());

    let mut bad_destructive_ro = base_action.clone();
    bad_destructive_ro.method = "DELETE".into();
    bad_destructive_ro.read_only = true;
    assert!(bad_destructive_ro.validate().is_err());

    // fix-review 3.4: a read-only label skips approval, so it holds only for GET and HEAD. A
    // gateway that labels a POST read-only is refused rather than imported as auto-allowed.
    for method in ["POST", "OPTIONS"] {
        let mut labelled_write = base_action.clone();
        labelled_write.method = method.into();
        assert!(labelled_write.validate().is_err(), "{method}");
    }
    let mut head = base_action.clone();
    head.method = "HEAD".into();
    assert!(head.validate().is_ok());
    let mut unlabelled_post = base_action.clone();
    unlabelled_post.method = "POST".into();
    unlabelled_post.read_only = false;
    assert!(unlabelled_post.validate().is_ok());
    assert!(unlabelled_post.effective_approval_required(false));

    let mut bad_schema = base_action.clone();
    bad_schema.input_schema = json!({"type": "object", "properties": {"x": {"type": "bogus"}}});
    assert!(bad_schema.validate().is_err());

    let mut non_object_schema = base_action.clone();
    non_object_schema.input_schema = json!(true);
    assert!(non_object_schema.validate().is_err());

    // 3. Start local scripted gateway mock (including one empty-slug app that must be skipped, F5).
    let mock_state = Arc::new(GatewayMockState {
        payload: Mutex::new(json!({
            "apps": [
                {
                    "slug": "   ",
                    "display_name": "Blank Slug App",
                    "description": "Must be skipped",
                    "actions": []
                },
                {
                    "slug": "salesforce",
                    "display_name": "Salesforce CRM",
                    "description": "Manage Salesforce accounts and leads via gateway",
                    "category": "crm",
                    "actions": [
                        {
                            "app_slug": "salesforce",
                            "action_slug": "salesforce.list_accounts",
                            "display_name": "List Accounts",
                            "description": "List Salesforce accounts",
                            "method": "GET",
                            "path_template": "/api/v1/actions/salesforce.list_accounts/execute",
                            "input_schema": {"type": "object", "properties": {"limit": {"type": "integer"}}, "additionalProperties": false},
                            "read_only": true
                        },
                        {
                            "app_slug": "salesforce",
                            "action_slug": "salesforce.create_lead",
                            "display_name": "Create Lead",
                            "description": "Create a Salesforce lead",
                            "method": "POST",
                            "path_template": "/api/v1/actions/salesforce.create_lead/execute",
                            "input_schema": {"type": "object", "properties": {"email": {"type": "string"}}, "required": ["email"], "additionalProperties": false},
                            "read_only": false
                        },
                        {
                            "app_slug": "salesforce",
                            "action_slug": "salesforce.delete_lead",
                            "display_name": "Delete Lead",
                            "description": "Delete a Salesforce lead",
                            "method": "POST",
                            "path_template": "/api/v1/actions/salesforce.delete_lead/execute",
                            "input_schema": {"type": "object", "properties": {"lead_id": {"type": "string"}}, "required": ["lead_id"], "additionalProperties": false},
                            "read_only": false
                        }
                    ]
                }
            ]
        })),
        ..Default::default()
    });
    let (mock_origin, mock_server) = start_gateway_mock(mock_state.clone()).await;

    // 4. Company A fixture wired to real PostgresVault + LocalIntegrationGateway + IntegrationBindings.
    let mut fixture_a = Fixture::new().await;
    fixture_a.persistence = PostgresPersistence::with_credential_cipher(
        fixture_a.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p_a = Arc::new(fixture_a.persistence.clone());
    let vault =
        PostgresVault::with_registry(fixture_a.persistence.clone(), Arc::new(static_registry()));
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: fixture_a.persistence.clone(),
        vault: vault.clone(),
    });
    let transport_composio = ScriptedTransport::new(
        "composio-company-a-key-sentinel",
        "X-API-Key",
        Delivery::Accepted,
    );
    let execution_composio = Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport_composio.clone(),
    });
    let vault_gateway = vault.gateway(
        bindings.clone(),
        Arc::new(UnavailableIntegrations),
        execution_composio,
    );

    // Production ExternalConnectorGateway::new validates public HTTPS origin and returns empty when unconfigured.
    let prod_unconfigured = ExternalConnectorGateway::new(
        ExternalGatewayKind::Composio,
        None,
        HttpDestinationPolicy::default(),
        None,
        p_a.clone(),
        vault_gateway.clone(),
        bindings.clone(),
    )
    .unwrap();
    assert!(prod_unconfigured.list_entries().await.unwrap().is_empty());
    assert!(
        ExternalConnectorGateway::new(
            ExternalGatewayKind::ActionGateway,
            Some("https://127.0.0.1"),
            HttpDestinationPolicy::default(),
            None,
            p_a.clone(),
            vault_gateway.clone(),
            bindings.clone(),
        )
        .is_err()
    );

    // Zero vendor lock-in: unconfigured gateway yields 0 entries & 0 HTTP calls.
    let unconfigured = Arc::new(
        ExternalConnectorGateway::for_loopback_test(
            ExternalGatewayKind::Composio,
            None,
            mock_origin.clone(),
            None,
            p_a.clone(),
            vault_gateway.clone(),
            bindings.clone(),
        )
        .unwrap(),
    );
    let catalog_without_gw = CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        unconfigured,
    ]);
    assert_eq!(
        catalog_without_gw
            .search(&CatalogQuery::default())
            .await
            .unwrap()
            .len(),
        15
    );
    assert_eq!(mock_state.calls.load(Ordering::SeqCst), 0);

    // Configured Composio gateway discovers Salesforce (skipping empty-slug entry) with X-API-Key header.
    let composio = Arc::new(
        ExternalConnectorGateway::for_loopback_test(
            ExternalGatewayKind::Composio,
            None,
            mock_origin.clone(),
            Some(SecretString::from("composio-company-a-key-sentinel")),
            p_a.clone(),
            vault_gateway.clone(),
            bindings.clone(),
        )
        .unwrap(),
    );
    let catalog_with_gw = CatalogService::new(vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        composio.clone(),
    ]);
    let discovered = catalog_with_gw
        .search(&CatalogQuery {
            source_kind: Some(CatalogSourceKind::ExternalGateway {
                gateway: ExternalGatewayKind::Composio,
            }),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(discovered.len(), 1, "empty-slug app must be skipped");
    assert_eq!(discovered[0].entry_id, "gateway:composio:salesforce");
    assert_eq!(
        mock_state.observed_header.lock().unwrap().as_deref(),
        Some("composio-company-a-key-sentinel")
    );
    let preview_ops = &discovered[0].install_preview.operations;
    assert!(
        preview_ops
            .iter()
            .find(|op| op.name == "salesforce.list_accounts")
            .is_some_and(|op| !op.requires_approval_default)
    );
    assert!(
        preview_ops
            .iter()
            .find(|op| op.name == "salesforce.create_lead")
            .is_some_and(|op| op.requires_approval_default)
    );

    // 5. Connect Composio for Company A through LocalIntegrationGateway (`static-api-key` -> `X-API-Key`).
    let company_a = fixture_a.target.company;
    let actor_a = fixture_a.target.actor;
    let owner_a = owner(actor_a.user_id());
    let connected = composio
        .connect_company_gateway(
            company_a,
            actor_a,
            owner_a.clone(),
            None,
            HttpConnectionSlug::from("composio-crm"),
            SecretString::from("composio-company-a-key-sentinel"),
        )
        .await
        .expect("connect Company A Composio gateway via vault");
    assert_eq!(
        connected.connection.origin.as_str(),
        "https://backend.composio.dev"
    );
    // Keyed per company (fix-review 3.6), so another company's connect of the same slug by the
    // same administrator does not collide with this one.
    assert_eq!(
        connected.account.key.as_str(),
        format!(
            "gateway-{}-composio-composio-crm",
            company_a.as_uuid().simple()
        )
    );
    assert!(connected.connection.enabled);
    assert!(
        matches!(
            connected.connection.credential_source,
            CredentialSource::Integration(_)
        ),
        "gateway connection must route through LocalIntegrationGateway, not ConnectionBearer"
    );

    // Enforce MAX_GATEWAY_ACTIONS_PER_IMPORT cap (F5).
    let oversized_imports: Vec<GatewayActionImport> = (0..=MAX_GATEWAY_ACTIONS_PER_IMPORT)
        .map(|i| GatewayActionImport {
            action: ExternalGatewayAction {
                action_slug: format!("salesforce.action_{i}"),
                ..base_action.clone()
            },
            admin_auto_approve: false,
        })
        .collect();
    assert!(
        composio
            .import_selected_actions(
                company_a,
                actor_a,
                connected.connection.clone(),
                &oversized_imports,
            )
            .await
            .is_err()
    );

    // Import selected actions with real executable schemas & approval defaults.
    let selections = vec![
        GatewayActionImport {
            action: ExternalGatewayAction {
                app_slug: "salesforce".into(),
                action_slug: "salesforce.list_accounts".into(),
                display_name: "List Accounts".into(),
                description: "Read accounts".into(),
                method: "GET".into(),
                path_template: "/api/v1/actions/salesforce.list_accounts/execute".into(),
                input_schema: json!({"type": "object", "properties": {"limit": {"type": "integer"}}, "additionalProperties": false}),
                read_only: true,
            },
            admin_auto_approve: false,
        },
        GatewayActionImport {
            action: ExternalGatewayAction {
                app_slug: "salesforce".into(),
                action_slug: "salesforce.create_lead".into(),
                display_name: "Create Lead".into(),
                description: "Write lead".into(),
                method: "POST".into(),
                path_template: "/api/v1/actions/salesforce.create_lead/execute".into(),
                input_schema: json!({"type": "object", "properties": {"email": {"type": "string"}}, "required": ["email"], "additionalProperties": false}),
                read_only: false,
            },
            admin_auto_approve: false,
        },
        GatewayActionImport {
            action: ExternalGatewayAction {
                app_slug: "salesforce".into(),
                action_slug: "salesforce.delete_lead".into(),
                display_name: "Delete Lead".into(),
                description: "Delete lead".into(),
                method: "POST".into(),
                path_template: "/api/v1/actions/salesforce.delete_lead/execute".into(),
                input_schema: json!({"type": "object", "properties": {"lead_id": {"type": "string"}}, "required": ["lead_id"], "additionalProperties": false}),
                read_only: false,
            },
            admin_auto_approve: true,
        },
    ];
    let conn_a = composio
        .import_selected_actions(company_a, actor_a, connected.connection, &selections)
        .await
        .expect("import selected gateway actions");

    let approval_flags: Vec<(String, bool)> = sqlx::query_as(
        "SELECT name, approval_required FROM workflow_http_operations WHERE company_id = $1 AND connection_id = $2 AND revoked_at IS NULL ORDER BY name",
    )
    .bind(company_a.as_uuid())
    .bind(conn_a.id)
    .fetch_all(p_a.pool())
    .await
    .unwrap();
    assert_eq!(
        approval_flags,
        vec![
            ("salesforce.create_lead".into(), true),
            ("salesforce.delete_lead".into(), false),
            ("salesforce.list_accounts".into(), false),
        ]
    );

    // 6. Real end-to-end execution through HttpRuntime + LocalIntegrationGateway (F1):
    //    (a) Read action executes and injects `X-API-Key` via `static-api-key` vault adapter.
    let read_claim = publish_and_claim_gateway_tool(
        &fixture_a,
        &conn_a,
        "salesforce.list_accounts",
        json!({
            "method": "GET",
            "path": "/api/v1/actions/salesforce.list_accounts/execute"
        }),
    )
    .await;
    let runtime = HttpRuntime::with_integrations(
        fixture_a.persistence.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        execution::gateway(&vault, transport_composio.clone()),
    );
    let tool_kind = WorkflowStepKind("tool.call".into());
    let read_result = Box::pin(runtime.run(&tool_kind, &read_claim))
        .await
        .completed_result();
    assert!(
        read_result.is_ok(),
        "imported Composio read action must execute through LocalIntegrationGateway with X-API-Key: {read_result:?}"
    );
    assert_eq!(transport_composio.calls.load(Ordering::SeqCst), 1);

    //    (b) Approval-gated write action (`salesforce.create_lead`, approval_required = true)
    //        MUST NOT execute without approval (parks / refuses before reaching transport).
    let write_claim = publish_and_claim_gateway_tool(
        &fixture_a,
        &conn_a,
        "salesforce.create_lead",
        json!({
            "method": "POST",
            "path": "/api/v1/actions/salesforce.create_lead/execute",
            "body": {"email": "lead@acme.test"}
        }),
    )
    .await;
    let write_outcome = Box::pin(runtime.run(&tool_kind, &write_claim)).await;
    assert!(
        write_outcome.completed_result().is_err(),
        "unapproved write gateway action must not complete without approval"
    );
    assert_eq!(
        transport_composio.calls.load(Ordering::SeqCst),
        1,
        "unapproved write gateway action must never dispatch outbound HTTP"
    );

    // 7. Two-company isolation: Company B actor cannot see or disable Company A's gateway.
    use crate::use_cases::company::{CompanyPersistence, CompanyWrite};
    let other_user = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES($1,$2,$3,'hash')")
        .bind(other_user)
        .bind("other-co-owner")
        .bind("other-co@example.test")
        .execute(p_a.pool())
        .await
        .unwrap();
    let other_company_record = p_a
        .create(
            other_user,
            CompanyWrite {
                name: "Other Co".into(),
                slug: "other-co".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let other_company = CompanyId::new(other_company_record.id);
    let other_actor = WorkflowActor::authenticated(other_user).unwrap();
    assert!(
        p_a.list_http(other_company, other_actor)
            .await
            .unwrap()
            .is_empty(),
        "Company B must not see Company A's gateway connection"
    );
    assert!(
        composio
            .disable_and_revoke_gateway(
                company_a,
                other_actor,
                conn_a.clone(),
                &[TypeName::parse("salesforce.create_lead").unwrap()],
            )
            .await
            .is_err(),
        "Company B actor must be refused from disabling Company A's gateway"
    );

    // Origin mismatch on disable_and_revoke_gateway must be rejected (F4).
    let mut wrong_origin_conn = conn_a.clone();
    wrong_origin_conn.origin = HttpOrigin::parse("https://api.pipedream.com").unwrap();
    assert!(
        composio
            .disable_and_revoke_gateway(company_a, actor_a, wrong_origin_conn, &[])
            .await
            .is_err()
    );

    // 8. Clean fail-closed removal when gateway is disabled: connection disabled first,
    //    vault grant revoked, all imported operations revoked, subsequent dispatch fails closed.
    let imported_names: Vec<TypeName> = vec![
        TypeName::parse("salesforce.list_accounts").unwrap(),
        TypeName::parse("salesforce.create_lead").unwrap(),
        TypeName::parse("salesforce.delete_lead").unwrap(),
    ];
    let disabled = composio
        .disable_and_revoke_gateway(company_a, actor_a, conn_a, &imported_names)
        .await
        .expect("disable and revoke Company A gateway");
    assert!(!disabled.enabled);

    let active_ops: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_http_operations WHERE company_id = $1 AND connection_id = $2 AND revoked_at IS NULL",
    )
    .bind(company_a.as_uuid())
    .bind(disabled.id)
    .fetch_one(p_a.pool())
    .await
    .unwrap();
    assert_eq!(
        active_ops, 0,
        "all imported gateway operations must be revoked when gateway is disabled"
    );
    // Attempting to execute again with the previously admitted claim after revoke/disable fails closed.
    let post_revoke = Box::pin(runtime.run(&tool_kind, &write_claim)).await;
    assert!(post_revoke.completed_result().is_err());
    assert_eq!(transport_composio.calls.load(Ordering::SeqCst), 1);

    // 9. Verify Pipedream uses `static-bearer` (`Authorization: Bearer`) cleanly end-to-end.
    let transport_pd =
        ScriptedTransport::new("pipedream-bearer-sentinel", "bearer", Delivery::Accepted);
    let exec_pd = Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport_pd.clone(),
    });
    let gw_pd = vault.gateway(bindings.clone(), Arc::new(UnavailableIntegrations), exec_pd);
    let pipedream = ExternalConnectorGateway::for_loopback_test(
        ExternalGatewayKind::Pipedream,
        None,
        mock_origin,
        Some(SecretString::from("pipedream-bearer-sentinel")),
        p_a,
        gw_pd,
        bindings,
    )
    .unwrap();
    let pd_entries = pipedream.list_entries().await.unwrap();
    assert_eq!(pd_entries.len(), 1);
    assert_eq!(pd_entries[0].entry_id, "gateway:pipedream:salesforce");
    assert_eq!(
        mock_state.observed_header.lock().unwrap().as_deref(),
        Some("Bearer pipedream-bearer-sentinel")
    );
    let pd_connected = pipedream
        .connect_company_gateway(
            company_a,
            actor_a,
            owner_a,
            None,
            HttpConnectionSlug::from("pipedream-crm"),
            SecretString::from("pipedream-bearer-sentinel"),
        )
        .await
        .expect("connect Pipedream via LocalIntegrationGateway");
    assert_eq!(pd_connected.grant.app.as_str(), "static-bearer");
    mock_server.abort();
}
