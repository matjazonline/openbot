//! Focused proof for Phase 1 of `plan/google-sheets/README.md`:
//! Sheets MCP manifest/endpoint policy, config pairs/absence, OAuth connect/overlap/scopes/wrong-account,
//! competing refreshes & revocation, and Google Picker verification & CSP isolation.
use super::*;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::{
            routes::{assets, ui_vault},
            security,
        },
        mcp::{HttpMcpClient, preparation_test_server::Server},
        persistence::integrations::lifecycle::retire_owner_on,
    },
    application::integrations::manifests::{
        GoogleMcpTool, SHEETS_MCP_ENDPOINT, builtin_manifest, is_google_mcp, is_google_mcp_app,
        reserved_google_mcp,
    },
    entities::mcp::{McpDiscoveredTool, McpToolName},
    infra::config::{GooglePickerClientConfig, GooglePickerConfig, IntegrationOAuthConfig},
};
use axum::{body::to_bytes, extract::FromRef, middleware};
use chrono::{Duration as ChronoDuration, Utc};
use secrecy::SecretString;
use serde_json::json;
use std::sync::atomic::Ordering;

const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";
const SHEETS_APP: &str = "sheets_mcp";
const GMAIL_READ_APP: &str = "gmail_mcp-read_only";
const GMAIL_READ_SCOPE: &str = "https://www.googleapis.com/auth/gmail.messages.readonly";

fn sheets_catalog_tools() -> Vec<McpDiscoveredTool> {
    vec![
        McpDiscoveredTool {
            name: McpToolName::try_from("get_spreadsheet".to_owned()).unwrap(),
            description: "Retrieve spreadsheet metadata".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "includeGridData": {"type": "boolean"}
                },
                "required": ["spreadsheetId"],
                "additionalProperties": false
            }),
            output_schema: Some(json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "properties": {
                        "type": "object",
                        "properties": {"title": {"type": "string"}},
                        "required": ["title"]
                    }
                },
                "required": ["spreadsheetId", "properties"]
            })),
        },
        McpDiscoveredTool {
            name: McpToolName::try_from("get_values".to_owned()).unwrap(),
            description: "Read cell values".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "spreadsheetId": {"type": "string"},
                    "range": {"type": "string"}
                },
                "required": ["spreadsheetId", "range"]
            }),
            output_schema: Some(json!({"type": "object"})),
        },
    ]
}

#[derive(Clone)]
struct PickerRouterState {
    gateway: Arc<dyn IntegrationGateway>,
    sessions: Arc<SessionAuthority>,
    picker: Option<GooglePickerClientConfig>,
}

impl FromRef<PickerRouterState> for Arc<dyn IntegrationGateway> {
    fn from_ref(state: &PickerRouterState) -> Self {
        state.gateway.clone()
    }
}
impl FromRef<PickerRouterState> for Arc<SessionAuthority> {
    fn from_ref(state: &PickerRouterState) -> Self {
        state.sessions.clone()
    }
}
impl FromRef<PickerRouterState> for Option<GooglePickerClientConfig> {
    fn from_ref(state: &PickerRouterState) -> Self {
        state.picker.clone()
    }
}

async fn sheets_fixture(
    titles: &[(&'static str, &'static str)],
) -> (Fixture, Arc<dyn IntegrationGateway>, Server) {
    let f = Box::pin(Fixture::new()).await;
    let oauth = IntegrationOAuthConfig::from_lookup(|key| {
        match key {
            "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => {
                Some("123456789012-agent.apps.googleusercontent.com")
            }
            "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET" => Some("client-secret-sentinel"),
            _ => None,
        }
        .map(str::to_owned)
    })
    .unwrap();
    let mut config = AppConfig::for_test();
    config.app_domain_name = "localhost:3000".into();
    let server = Server::google_fixture(false, sheets_catalog_tools(), json!({"content":[]})).await;
    server.install_sheets_fixture(titles.iter().copied());
    server.expect_bearer(SecretString::from("access-sentinel"));
    let gateway = crate::infra::integrations::services_with_scripted_oauth(
        f.persistence(),
        &config,
        &oauth,
        f.oauth_http.clone(),
        Arc::new(HttpMcpClient::for_scripted_http(
            SHEETS_MCP_ENDPOINT,
            &server.url,
        )),
    )
    .unwrap()
    .gateway;
    (f, gateway, server)
}

fn picker_app(
    f: &Fixture,
    gateway: Arc<dyn IntegrationGateway>,
    picker: Option<GooglePickerClientConfig>,
) -> Router {
    let mut config = AppConfig::for_test();
    config.secure_cookies = false;
    let state = PickerRouterState {
        gateway,
        sessions: f.sessions.clone(),
        picker,
    };
    let protected =
        ui_vault::sheets::router::<PickerRouterState>().layer(middleware::from_fn_with_state(
            f.sessions.clone(),
            crate::adapters::http::auth::require_auth,
        ));
    Router::new()
        .merge(super::router())
        .merge(protected)
        .merge(assets::router())
        .with_state(state)
        .layer(middleware::from_fn_with_state(
            Arc::new(config),
            security::browser_security,
        ))
}

async fn start_app(router: &Router, f: &Fixture, app: &str, extra: &str) -> url::Url {
    let body = format!(
        "screening_acceptance={}{}{}",
        crate::application::integrations::screening::disclosure_digest(),
        if extra.is_empty() { "" } else { "&" },
        extra,
    );
    let response = router
        .clone()
        .oneshot(request(
            "POST",
            &format!("/ui/profile/vault/apps/{app}/connect"),
            Some(&f.cookie),
            &body,
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "app {app} connect start");
    url::Url::parse(response.headers()["hx-redirect"].to_str().unwrap()).unwrap()
}

fn google_callback(authorization: &url::Url, code: &str) -> String {
    let state = authorization
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("state", &state)
        .append_pair("code", code)
        .finish();
    format!("/auth/integrations/google/callback?{query}")
}

async fn follow_callback(router: &Router, cookie: &str, path: &str) -> String {
    let response = router
        .clone()
        .oneshot(request("GET", path, Some(cookie), "", None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert_eq!(response.headers()["cache-control"], "no-store");
    response.headers()["location"].to_str().unwrap().to_owned()
}

async fn connect_sheets_account(
    router: &Router,
    f: &Fixture,
    gateway: &Arc<dyn IntegrationGateway>,
) -> ConnectedAccount {
    f.script.token.lock().unwrap()["scope"] = json!(format!("openid email {DRIVE_FILE_SCOPE}"));
    let auth_url = start_app(router, f, SHEETS_APP, "").await;
    let loc = follow_callback(
        router,
        &f.cookie,
        &google_callback(&auth_url, "sheets-code"),
    )
    .await;
    assert!(loc.contains("/connect-attempts/"), "{loc}");
    gateway
        .list_accounts(&f.owner, PageRequest::new(None, 50).unwrap())
        .await
        .unwrap()
        .accounts
        .into_iter()
        .find(|a| a.auth_config_id.as_str() == SHEETS_APP)
        .expect("sheets_mcp account must be connected")
}

#[test]
fn sheets_oauth_manifest_and_endpoint_policy() {
    let manifest = builtin_manifest(SHEETS_APP).unwrap();
    manifest.validate().unwrap();
    let app_id = AppId::parse(SHEETS_APP).unwrap();
    assert!(is_google_mcp_app(&app_id));
    assert!(is_google_mcp(SHEETS_MCP_ENDPOINT));
    assert_eq!(
        manifest.destinations().unwrap()[0].as_str(),
        SHEETS_MCP_ENDPOINT
    );
    let oauth = manifest.oauth.as_ref().unwrap();
    assert_eq!(oauth.env_prefix, "GOOGLE_MCP");
    assert_eq!(oauth.config_id, SHEETS_APP);
    assert!(
        !oauth
            .extra_auth_params
            .contains_key("include_granted_scopes")
    );
    assert_eq!(
        oauth.requested_scopes(manifest.capabilities.iter().map(String::as_str)),
        vec!["openid", "email", DRIVE_FILE_SCOPE]
    );

    // Exactly 4 supported tools; the other 5 Google Sheets MCP tools are unavailable.
    for allowed in [
        "get_spreadsheet",
        "get_values",
        "append_values",
        "update_values",
    ] {
        assert!(
            GoogleMcpTool::for_app(&app_id, allowed).is_ok(),
            "{allowed}"
        );
    }
    for forbidden in [
        "update_spreadsheet",
        "update_formulas",
        "insert_dimension",
        "copy_sheet_to_another_spreadsheet",
        "batch_clear_values",
    ] {
        assert!(
            GoogleMcpTool::for_app(&app_id, forbidden).is_err(),
            "{forbidden}"
        );
    }

    // get_spreadsheet allows metadata-only and explicitly rejects grid dumps, comments, and unknown keys.
    assert!(
        GoogleMcpTool::GetSpreadsheet
            .validate_arguments(&json!({"spreadsheetId": "1ExampleLeads_AaBb0123"}))
            .is_ok()
    );
    assert!(
        GoogleMcpTool::GetSpreadsheet
            .validate_arguments(
                &json!({"spreadsheetId": "1ExampleLeads_AaBb0123", "includeGridData": false})
            )
            .is_ok()
    );
    for bad in [
        json!({"spreadsheetId": "1ExampleLeads_AaBb0123", "includeGridData": true}),
        json!({"spreadsheetId": "1ExampleLeads_AaBb0123", "commentsIncluded": true}),
        json!({"spreadsheetId": "1ExampleLeads_AaBb0123", "includeComments": true}),
        json!({"spreadsheetId": "1ExampleLeads_AaBb0123", "ranges": ["Leads!A1:B2"]}),
        json!({"spreadsheetId": "https://docs.google.com/spreadsheets/d/abc/edit"}),
    ] {
        assert!(
            GoogleMcpTool::GetSpreadsheet
                .validate_arguments(&bad)
                .is_err(),
            "{bad}"
        );
    }

    // Reserved host rejects alternate origins, paths, ports, casing, trailing dot, and query strings.
    for variant in [
        "https://sheetsmcp.googleapis.com/mcp/v1self",
        "https://sheetsmcp.googleapis.com/mcp/v1",
        "https://SHEETSmcp.googleapis.com:443/mcp/v1self",
        "https://sheetsmcp.googleapis.com./mcp/v1self?extra=1",
        "https://sheetsmcp.googleapis.com:8443/other",
    ] {
        assert!(reserved_google_mcp(variant), "{variant}");
    }
    assert!(!is_google_mcp("https://sheetsmcp.googleapis.com/mcp/v1"));
    assert!(!is_google_mcp(
        "https://sheetsmcp.googleapis.com/mcp/v1self?x=1"
    ));

    // Generic HTTP origin parser denies sheetsmcp.googleapis.com before any HTTP client is built.
    assert!(
        crate::application::workflow::http::HttpOrigin::parse("https://sheetsmcp.googleapis.com")
            .is_err()
    );
}

#[test]
fn sheets_oauth_configuration_pairs_and_absence() {
    // Partial Google MCP pair fails naming both keys.
    let err = IntegrationOAuthConfig::from_lookup(|k| match k {
        "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => Some("only-id".into()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("INTEGRATION_GOOGLE_MCP_CLIENT_ID")
            && err.contains("INTEGRATION_GOOGLE_MCP_CLIENT_SECRET"),
        "{err}"
    );

    // Partial Picker pair fails naming both keys.
    let err = GooglePickerConfig::from_lookup(|k| match k {
        "INTEGRATION_GOOGLE_PICKER_APP_ID" => Some("123456789012".into()),
        _ => None,
    })
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("INTEGRATION_GOOGLE_PICKER_APP_ID")
            && err.contains("INTEGRATION_GOOGLE_PICKER_API_KEY"),
        "{err}"
    );

    // Non-numeric project number rejected.
    assert!(
        GooglePickerConfig::from_lookup(|k| match k {
            "INTEGRATION_GOOGLE_PICKER_APP_ID" => Some("not-a-number".into()),
            "INTEGRATION_GOOGLE_PICKER_API_KEY" => Some("AIzaSyTestKey".into()),
            _ => None,
        })
        .is_err()
    );

    // Picker without Google MCP OAuth fails startup.
    let picker = GooglePickerConfig::from_lookup(|k| match k {
        "INTEGRATION_GOOGLE_PICKER_APP_ID" => Some("123456789012".into()),
        "INTEGRATION_GOOGLE_PICKER_API_KEY" => Some("AIzaSyTestKey".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    assert!(picker.clone().bind_to_google_mcp(None).is_err());

    // Project number mismatch against .apps.googleusercontent.com client ID fails startup.
    assert!(
        picker
            .clone()
            .bind_to_google_mcp(Some("999999999999-agent.apps.googleusercontent.com"))
            .is_err()
    );

    // Matching project number succeeds.
    let bound = picker
        .bind_to_google_mcp(Some("123456789012-agent.apps.googleusercontent.com"))
        .unwrap();
    assert_eq!(bound.app_id, "123456789012");
    assert_eq!(bound.api_key, "AIzaSyTestKey");
    assert_eq!(
        bound.client_id,
        "123456789012-agent.apps.googleusercontent.com"
    );

    // Absence of Google MCP & Picker leaves other connectors usable.
    assert!(GooglePickerConfig::from_lookup(|_| None).unwrap().is_none());
    let github_only = IntegrationOAuthConfig::from_lookup(|k| match k {
        "INTEGRATION_GITHUB_CLIENT_ID" => Some("gh-id".into()),
        "INTEGRATION_GITHUB_CLIENT_SECRET" => Some("gh-secret".into()),
        _ => None,
    })
    .unwrap();
    let registry = crate::infra::integrations::configured_registry_with_oauth(
        &AppConfig::for_test(),
        &github_only,
        HttpDestinationPolicy::default(),
    )
    .unwrap();
    assert!(registry.get(&AppId::parse(SHEETS_APP).unwrap()).is_err());
    assert!(registry.get(&AppId::parse("stripe").unwrap()).is_ok());
    assert!(
        registry
            .get(&AppId::parse("github-read_only").unwrap())
            .is_ok()
    );
}

#[tokio::test]
async fn sheets_oauth_connect_overlap_scopes_and_wrong_account() {
    let (f, gateway, _server) = Box::pin(sheets_fixture(&[])).await;
    let router = picker_app(&f, gateway.clone(), None);

    // Overlapping Google sign-ins: start Gmail read-only and Sheets concurrently.
    let gmail_url = start_app(&router, &f, GMAIL_READ_APP, "").await;
    let sheets_url = start_app(&router, &f, SHEETS_APP, "").await;
    let pairs: std::collections::BTreeMap<_, _> = sheets_url.query_pairs().collect();
    assert_eq!(
        pairs["client_id"],
        "123456789012-agent.apps.googleusercontent.com"
    );
    assert_eq!(
        pairs["redirect_uri"],
        "http://localhost:3000/auth/integrations/google/callback"
    );
    assert_eq!(pairs["scope"], format!("openid email {DRIVE_FILE_SCOPE}"));
    assert_eq!(pairs["code_challenge_method"], "S256");
    assert_eq!(pairs["access_type"], "offline");
    assert_eq!(pairs["prompt"], "consent");
    assert!(!pairs.contains_key("include_granted_scopes"));

    // Switched session cannot complete the callback.
    let other_cookie = f.new_cookie().await;
    let sheets_cb = google_callback(&sheets_url, "code-1");
    assert!(
        follow_callback(&router, &other_cookie, &sheets_cb)
            .await
            .ends_with("invalid_state")
    );

    // Complete Gmail and Sheets independently (competing duplicate callback on Sheets consumes once).
    f.script.token.lock().unwrap()["scope"] = json!(format!("openid email {GMAIL_READ_SCOPE}"));
    let gmail_loc = follow_callback(
        &router,
        &f.cookie,
        &google_callback(&gmail_url, "gmail-code"),
    )
    .await;
    assert!(gmail_loc.contains("/connect-attempts/"), "{gmail_loc}");

    f.script.token.lock().unwrap()["scope"] = json!(format!("openid email {DRIVE_FILE_SCOPE}"));
    let (a, b) = tokio::join!(
        follow_callback(&router, &f.cookie, &sheets_cb),
        follow_callback(&router, &f.cookie, &sheets_cb),
    );
    assert!(a.contains("/connect-attempts/") ^ b.contains("/connect-attempts/"));

    // Missing scope rejected.
    let missing_url = start_app(&router, &f, SHEETS_APP, "").await;
    f.script.token.lock().unwrap()["scope"] = json!("openid email");
    let loc = follow_callback(
        &router,
        &f.cookie,
        &google_callback(&missing_url, "missing-scope"),
    )
    .await;
    let status_page = to_bytes(
        router
            .clone()
            .oneshot(request("GET", &loc, Some(&f.cookie), "", None))
            .await
            .unwrap()
            .into_body(),
        65_536,
    )
    .await
    .unwrap();
    assert!(
        String::from_utf8_lossy(&status_page).contains("Required app permissions were not granted")
    );

    // Excess scope (broader Drive or merged Gmail) rejected.
    for excess in [
        format!("openid email {DRIVE_FILE_SCOPE} https://www.googleapis.com/auth/drive"),
        format!("openid email {DRIVE_FILE_SCOPE} {GMAIL_READ_SCOPE}"),
    ] {
        let excess_url = start_app(&router, &f, SHEETS_APP, "").await;
        f.script.token.lock().unwrap()["scope"] = json!(excess);
        let loc = follow_callback(
            &router,
            &f.cookie,
            &google_callback(&excess_url, "excess-scope"),
        )
        .await;
        let page = to_bytes(
            router
                .clone()
                .oneshot(request("GET", &loc, Some(&f.cookie), "", None))
                .await
                .unwrap()
                .into_body(),
            65_536,
        )
        .await
        .unwrap();
        assert!(
            String::from_utf8_lossy(&page)
                .contains("The provider granted more access than this app asks for")
        );
    }

    // Wrong account on reconnect fails with IdentityMismatch.
    let account = gateway
        .list_accounts(&f.owner, PageRequest::new(None, 50).unwrap())
        .await
        .unwrap()
        .accounts
        .into_iter()
        .find(|a| a.auth_config_id.as_str() == SHEETS_APP)
        .unwrap();
    let reconnect_url = start_app(
        &router,
        &f,
        SHEETS_APP,
        &format!(
            "account={}&authorization={}",
            account.id.as_uuid(),
            account.authorization_revision.get()
        ),
    )
    .await;
    f.script.token.lock().unwrap()["scope"] = json!(format!("openid email {DRIVE_FILE_SCOPE}"));
    *f.script.profile.lock().unwrap() = json!({
        "sub": "different-google-sub",
        "email": "other@example.test",
        "email_verified": true
    });
    let loc = follow_callback(
        &router,
        &f.cookie,
        &google_callback(&reconnect_url, "wrong-account"),
    )
    .await;
    let page = to_bytes(
        router
            .clone()
            .oneshot(request("GET", &loc, Some(&f.cookie), "", None))
            .await
            .unwrap()
            .into_body(),
        65_536,
    )
    .await
    .unwrap();
    assert!(
        String::from_utf8_lossy(&page)
            .contains("The selected provider identity cannot reconnect this entry")
    );

    // Denied/cancelled OAuth consent callback fails cleanly.
    let cancel_url = start_app(&router, &f, SHEETS_APP, "").await;
    let state = cancel_url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1;
    let loc = follow_callback(
        &router,
        &f.cookie,
        &format!("/auth/integrations/google/callback?state={state}&error=access_denied"),
    )
    .await;
    let page = to_bytes(
        router
            .clone()
            .oneshot(request("GET", &loc, Some(&f.cookie), "", None))
            .await
            .unwrap()
            .into_body(),
        65_536,
    )
    .await
    .unwrap();
    assert!(String::from_utf8_lossy(&page).contains("Provider consent was denied"));
}

#[tokio::test]
async fn sheets_oauth_competing_refresh_and_revocation() {
    use crate::adapters::persistence::credentials::envelope::CredentialContext;

    let (f, gateway, server) = Box::pin(sheets_fixture(&[
        ("1SheetAlpha_001", "Sales leads"),
        ("1SheetBeta_002", "Report log"),
    ]))
    .await;
    let router = picker_app(&f, gateway.clone(), None);
    let account = connect_sheets_account(&router, &f, &gateway).await;
    let owner = &f.owner;

    // Expire the stored access token in DB so verification triggers OAuth refresh.
    let expired_payload = SecretString::from(
        json!({
            "subject": "provider-subject",
            "client": "123456789012-agent.apps.googleusercontent.com",
            "mailbox": "different-mailbox@gmail.com",
            "scopes": ["openid", "email", DRIVE_FILE_SCOPE],
            "refresh_token": "refresh-sentinel",
            "access_token": "stale-access",
            "expires_at": (Utc::now() - ChronoDuration::seconds(30)).to_rfc3339(),
            "generation": 1,
            "refresh_retry_at": null
        })
        .to_string(),
    );
    let sealed = f
        .persistence()
        .credential_cipher()
        .unwrap()
        .seal_envelope(
            &CredentialContext::integration_account(&account),
            &expired_payload,
        )
        .unwrap();
    sqlx::query("UPDATE integration_accounts SET envelope=$1 WHERE id=$2")
        .bind(&sealed)
        .bind(account.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();

    // Script refreshed token and expect the refreshed bearer at Sheets MCP.
    let before_calls = f.script.calls.load(Ordering::SeqCst);
    *f.script.token.lock().unwrap() = json!({
        "access_token": "renewed-sheets-access",
        "token_type": "Bearer",
        "expires_in": 3600,
        "scope": format!("openid email {DRIVE_FILE_SCOPE}")
    });
    server.expect_bearer(SecretString::from("renewed-sheets-access"));

    let work = || ConnectWork {
        deadline: Utc::now() + ChronoDuration::seconds(30),
        cancellation: tokio_util::sync::CancellationToken::new(),
    };
    let (r1, r2) = tokio::join!(
        gateway.verify_google_spreadsheets(
            owner,
            account.id,
            account.authorization_revision,
            vec![SpreadsheetId::parse("1SheetAlpha_001").unwrap()],
            work(),
        ),
        gateway.verify_google_spreadsheets(
            owner,
            account.id,
            account.authorization_revision,
            vec![SpreadsheetId::parse("1SheetBeta_002").unwrap()],
            work(),
        ),
    );
    assert_eq!(r1.unwrap()[0].title, "Sales leads");
    assert_eq!(r2.unwrap()[0].title, "Report log");
    // Single-flight lock ensures competing refreshes make exactly one OAuth token request.
    assert_eq!(f.script.calls.load(Ordering::SeqCst) - before_calls, 1);

    // Verified spreadsheets survive routine renewal (authorization_revision unchanged).
    let listed = gateway
        .list_verified_spreadsheets(owner, account.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 2);

    // Upstream revocation (invalid_grant) during refresh transitions to ReconnectRequired
    // and clears integration_account_sheets.
    let expired_again = SecretString::from(
        json!({
            "subject": "provider-subject",
            "client": "123456789012-agent.apps.googleusercontent.com",
            "mailbox": "different-mailbox@gmail.com",
            "scopes": ["openid", "email", DRIVE_FILE_SCOPE],
            "refresh_token": "refresh-sentinel",
            "access_token": "renewed-sheets-access",
            "expires_at": (Utc::now() - ChronoDuration::seconds(30)).to_rfc3339(),
            "generation": 2,
            "refresh_retry_at": null
        })
        .to_string(),
    );
    let sealed2 = f
        .persistence()
        .credential_cipher()
        .unwrap()
        .seal_envelope(
            &CredentialContext::integration_account(&account),
            &expired_again,
        )
        .unwrap();
    sqlx::query("UPDATE integration_accounts SET envelope=$1 WHERE id=$2")
        .bind(&sealed2)
        .bind(account.id.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    *f.script.status.lock().unwrap() = 400;
    *f.script.token.lock().unwrap() = json!({"error": "invalid_grant"});

    let err = gateway
        .verify_google_spreadsheets(
            owner,
            account.id,
            account.authorization_revision,
            vec![SpreadsheetId::parse("1SheetAlpha_001").unwrap()],
            work(),
        )
        .await
        .unwrap_err();
    assert_eq!(err, IntegrationError::Credential);
    let updated = gateway.get_account(owner, account.id).await.unwrap();
    assert_eq!(updated.status, AccountStatus::ReconnectRequired);
    let remaining: i64 =
        sqlx::query_scalar("SELECT count(*) FROM integration_account_sheets WHERE account_id=$1")
            .bind(account.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(remaining, 0);

    // Re-connect a fresh account and prove disconnect + owner retirement clear verified files.
    *f.script.status.lock().unwrap() = 200;
    *f.script.token.lock().unwrap() = json!({
        "access_token": "access-sentinel",
        "refresh_token": "refresh-sentinel-2",
        "token_type": "Bearer",
        "expires_in": 3600,
        "scope": format!("openid email {DRIVE_FILE_SCOPE}")
    });
    server.expect_bearer(SecretString::from("access-sentinel"));
    let reconnect_url = start_app(
        &router,
        &f,
        SHEETS_APP,
        &format!(
            "account={}&authorization={}",
            updated.id.as_uuid(),
            updated.authorization_revision.get()
        ),
    )
    .await;
    let loc = follow_callback(
        &router,
        &f.cookie,
        &google_callback(&reconnect_url, "reconnect-code"),
    )
    .await;
    assert!(loc.contains("/connect-attempts/"));
    let reconnected = gateway.get_account(owner, account.id).await.unwrap();
    assert_eq!(reconnected.status, AccountStatus::Ready);
    gateway
        .verify_google_spreadsheets(
            owner,
            reconnected.id,
            reconnected.authorization_revision,
            vec![SpreadsheetId::parse("1SheetAlpha_001").unwrap()],
            work(),
        )
        .await
        .unwrap();
    let mut tx = f.pool().begin().await.unwrap();
    retire_owner_on(&mut tx, owner.owner()).await.unwrap();
    tx.commit().await.unwrap();
    let after_retire: i64 =
        sqlx::query_scalar("SELECT count(*) FROM integration_account_sheets WHERE account_id=$1")
            .bind(account.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(after_retire, 0);

    // Phase-1 fail-closed guard: business call_mcp and company discover_mcp for sheets_mcp are denied.
    let app = AppId::parse(SHEETS_APP).unwrap();
    let policy = AppPolicyDigest::parse("a".repeat(64)).unwrap();
    let dest =
        crate::domain::integrations::authority::ApprovedDestination::parse(SHEETS_MCP_ENDPOINT)
            .unwrap();
    let auth_snap = crate::domain::integrations::authority::AuthorizationSnapshot {
        account: account.id,
        grant: UseGrantId::new(Uuid::new_v4()),
        client: owner.owner().namespace.clone(),
        binding: HostBinding::parse("mcp/test/conn").unwrap(),
        app: app.clone(),
        app_policy: policy,
        destination: dest,
        account_authorization: reconnected.authorization_revision,
        grant_revision: GrantRevision::INITIAL,
        connection_revision: ConnectionRevision::INITIAL,
        catalog_revision: CatalogRevision::INITIAL,
    };
    struct DenyConfigAuth;
    #[async_trait::async_trait]
    impl ConfigurationAuthority for DenyConfigAuth {
        async fn check(
            &self,
            _: &OwnerDiscoveryContext,
            _: &dyn ConfigurationCredentialGate,
        ) -> IntegrationResult<()> {
            panic!("sheets_mcp company discover_mcp must fail closed before host authority")
        }
    }
    let discover_err = gateway
        .discover_mcp(OwnerDiscoveryContext {
            owner: owner.clone(),
            authorization: auth_snap.clone(),
            authority: Arc::new(DenyConfigAuth),
            deadline: Utc::now() + ChronoDuration::seconds(30),
            cancellation: tokio_util::sync::CancellationToken::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(discover_err, IntegrationError::Denied);

    struct DenyDispatch;
    #[async_trait::async_trait]
    impl crate::application::integrations::dispatch::BusinessDispatch for DenyDispatch {
        async fn dispatch(
            &self,
            _: &AuthorizedInvocation,
            _: &dyn crate::application::integrations::dispatch::PreparedBusinessCall,
        ) -> IntegrationResult<ExecutionOutcome> {
            panic!("sheets_mcp business call_mcp must fail closed before dispatch")
        }
    }
    struct DenyDispatchAuth;
    #[async_trait::async_trait]
    impl crate::application::integrations::execution::DispatchAuthority for DenyDispatchAuth {
        async fn check(
            &self,
            _: &AuthorizedInvocation,
            _: &dyn crate::application::integrations::execution::CredentialDispatchGate,
        ) -> IntegrationResult<()> {
            panic!("sheets_mcp business call_mcp must fail closed before authority check")
        }
    }
    let call_outcome = gateway
        .call_mcp(
            AuthorizedInvocation {
                dispatch: DispatchId::new(Uuid::new_v4()),
                correlation: CorrelationId::parse("sheets-p1-deny").unwrap(),
                cancellation: CancellationId::parse("sheets-p1-cancel").unwrap(),
                deadline: Utc::now() + ChronoDuration::seconds(30),
                authorization: auth_snap,
                operation: OperationId::parse("get_values").unwrap(),
                target: OperationTarget::Mcp {
                    tool: McpToolName::try_from("get_values".to_owned()).unwrap(),
                    input_schema: json!({"type": "object"}),
                    output_schema: Some(json!({"type": "object"})),
                },
                arguments: OperationArguments::new(json!({
                    "spreadsheetId": "1SheetAlpha_001",
                    "range": "Leads!A1:B2"
                }))
                .unwrap(),
                request_digest: [0u8; 32],
                host_authority: HostAuthorityReference::parse("host-auth").unwrap(),
                calendar: None,
                sheets: None,
            },
            ExecutionContext {
                authority: Arc::new(DenyDispatchAuth),
                dispatch: Arc::new(DenyDispatch),
                cancellation: tokio_util::sync::CancellationToken::new(),
                response_bound: ResponseBound::Standard,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        call_outcome,
        ExecutionOutcome::PreDispatch {
            failure: PreDispatchFailure::Denied
        }
    ));
}

#[tokio::test]
async fn sheets_oauth_picker_verification_and_csp() {
    let (f, gateway, server) = Box::pin(sheets_fixture(&[
        ("1ExampleLeads_AaBbCcDdEeFf0123456789", "Sales leads"),
        ("1ExampleReports_XxYyZz9876543210", "Report log"),
    ]))
    .await;
    let picker = GooglePickerClientConfig {
        app_id: "123456789012".into(),
        api_key: "AIzaSyPublicPickerKey".into(),
        client_id: "123456789012-agent.apps.googleusercontent.com".into(),
    };
    let router = picker_app(&f, gateway.clone(), Some(picker));
    let account = connect_sheets_account(&router, &f, &gateway).await;
    let id = account.id.as_uuid();
    let rev = account.authorization_revision.get();

    // Embedded Picker JS asset is served at /assets/google-sheets-picker.js with required guards.
    let js_res = router
        .clone()
        .oneshot(request(
            "GET",
            assets::google_sheets_picker_js_url(),
            None,
            "",
            None,
        ))
        .await
        .unwrap();
    assert_eq!(js_res.status(), StatusCode::OK);
    let js_body =
        String::from_utf8(to_bytes(js_res.into_body(), 65_536).await.unwrap().to_vec()).unwrap();
    assert!(js_body.contains("include_granted_scopes: false"));
    assert!(js_body.contains("hasGrantedAllScopes"));
    assert!(js_body.contains("ViewId.SPREADSHEETS"));
    assert!(js_body.contains("MULTISELECT_ENABLED"));
    assert!(js_body.contains("Action.CANCEL"));
    // Copy buttons must bind before the Picker launch-button guard so they work when Picker is unconfigured.
    assert!(
        js_body.find("[data-copy-text]").unwrap() < js_body.find("sheets-picker-launch").unwrap()
    );

    // Phase 2 unlocks sheets_mcp in the company /ui/integrations first-party catalog.
    let catalog =
        crate::application::integrations::catalog::CatalogService::with_first_party_only();
    let entries = catalog
        .search(&crate::application::integrations::catalog::CatalogQuery::default())
        .await
        .unwrap();
    assert!(entries.iter().any(|entry| entry.entry_id == SHEETS_APP));

    // Picker page gets narrowed Picker CSP, no-store, no-referrer, hx-history=false, and leaks zero secrets.
    let picker_path = format!("/ui/profile/vault/{id}/sheets-picker");
    let page_res = router
        .clone()
        .oneshot(request("GET", &picker_path, Some(&f.cookie), "", None))
        .await
        .unwrap();
    assert_eq!(page_res.status(), StatusCode::OK);
    let csp = page_res.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(csp.contains("https://apis.google.com"), "{csp}");
    assert!(csp.contains("https://accounts.google.com"), "{csp}");
    assert!(csp.contains("https://docs.google.com"), "{csp}");
    assert!(csp.contains("https://drive.google.com"), "{csp}");
    assert!(
        !csp.contains("'unsafe-inline'")
            || !csp
                .split("script-src")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .contains("'unsafe-inline'")
    );
    assert_eq!(page_res.headers()["cache-control"], "no-store");
    assert_eq!(page_res.headers()["referrer-policy"], "no-referrer");
    let page_html = String::from_utf8(
        to_bytes(page_res.into_body(), 131_072)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(page_html.contains("hx-history=\"false\""));
    assert!(page_html.contains("data-app-id=\"123456789012\""));
    assert!(page_html.contains("data-api-key=\"AIzaSyPublicPickerKey\""));
    assert!(!page_html.contains("client-secret-sentinel"));
    assert!(!page_html.contains("access-sentinel"));
    assert!(!page_html.contains("refresh-sentinel"));

    // Vault account card links to /sheets-picker when Ready.
    let vault_html = crate::adapters::http::pages::vault::vault_content(
        &AccountPage {
            accounts: vec![account.clone()],
            next: None,
        },
        None,
        &gateway.connectable_apps().await.unwrap(),
    );
    assert!(vault_html.contains(&picker_path));

    // Another user cannot view or verify against this account.
    let other_cookie = f.other_cookie().await;
    let foreign_res = router
        .clone()
        .oneshot(request("GET", &picker_path, Some(&other_cookie), "", None))
        .await
        .unwrap();
    assert_eq!(foreign_res.status(), StatusCode::NOT_FOUND);

    // Cross-origin CSRF POST to verify is rejected by browser_security.
    let verify_path = format!("/ui/profile/vault/{id}/sheets-picker/verify");
    let csrf_res = router
        .clone()
        .oneshot(request(
            "POST",
            &verify_path,
            Some(&f.cookie),
            &format!(
                "expected_authorization={rev}&spreadsheet_ids=1ExampleLeads_AaBbCcDdEeFf0123456789"
            ),
            Some("https://evil.example"),
        ))
        .await
        .unwrap();
    assert_eq!(csrf_res.status(), StatusCode::FORBIDDEN);

    // Malformed URL pasted instead of ID is rejected before any MCP call.
    let bad_res = router
        .clone()
        .oneshot(request(
            "POST",
            &verify_path,
            Some(&f.cookie),
            &format!(
                "expected_authorization={rev}&spreadsheet_ids=https%3A%2F%2Fdocs.google.com%2Fspreadsheets%2Fd%2Fabc%2Fedit"
            ),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_res.status(), StatusCode::SEE_OTHER);
    assert!(
        bad_res.headers()["location"]
            .to_str()
            .unwrap()
            .ends_with("notice=invalid")
    );
    assert_eq!(server.sheets_calls().len(), 0);

    // Multi-select verification calls get_spreadsheet with includeGridData=false and stores canonical titles.
    let verify_res = router
        .clone()
        .oneshot(request(
            "POST",
            &verify_path,
            Some(&f.cookie),
            &format!(
                "expected_authorization={rev}&spreadsheet_ids=1ExampleLeads_AaBbCcDdEeFf0123456789%0A1ExampleReports_XxYyZz9876543210"
            ),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(verify_res.status(), StatusCode::SEE_OTHER);
    assert!(
        verify_res.headers()["location"]
            .to_str()
            .unwrap()
            .ends_with("notice=verified")
    );
    let calls = server.sheets_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["name"], "get_spreadsheet");
    assert_eq!(calls[0]["arguments"]["includeGridData"], false);
    assert_eq!(
        calls[0]["arguments"]["spreadsheetId"],
        "1ExampleLeads_AaBbCcDdEeFf0123456789"
    );

    // Copyable name/ID YAML mapping renders on the picker page, including when Picker is unconfigured.
    let updated_res = router
        .clone()
        .oneshot(request("GET", &picker_path, Some(&f.cookie), "", None))
        .await
        .unwrap();
    let updated_html = String::from_utf8(
        to_bytes(updated_res.into_body(), 131_072)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(updated_html.contains("Sales leads"));
    assert!(updated_html.contains("1ExampleLeads_AaBbCcDdEeFf0123456789"));
    assert!(updated_html.contains("Report log"));
    assert!(updated_html.contains("Copy YAML entry"));

    let unconfigured_router = picker_app(&f, gateway.clone(), None);
    let fallback_res = unconfigured_router
        .oneshot(request("GET", &picker_path, Some(&f.cookie), "", None))
        .await
        .unwrap();
    assert_eq!(fallback_res.status(), StatusCode::OK);
    let fallback_html = String::from_utf8(
        to_bytes(fallback_res.into_body(), 131_072)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(fallback_html.contains("Google Picker is not configured"));
    assert!(fallback_html.contains("id=\"sheets-picker-status\""));
    assert!(fallback_html.contains("data-copy-text="));

    // Inaccessible file fails closed without storing the ID.
    let denied_res = router
        .clone()
        .oneshot(request(
            "POST",
            &verify_path,
            Some(&f.cookie),
            &format!("expected_authorization={rev}&spreadsheet_ids=1NotAccessible_999"),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert!(
        denied_res.headers()["location"]
            .to_str()
            .unwrap()
            .ends_with("notice=inaccessible")
    );

    // Grid dump or comment field in get_spreadsheet response fails closed.
    server.script_sheets([json!({
        "content": [{"type": "text", "text": "Grid leaked"}],
        "structuredContent": {
            "spreadsheetId": "1GridLeak_001",
            "properties": {"title": "Secret"},
            "sheets": [{"data": [{"rowData": [{"values": [{"formattedValue": "secret-cell"}]}]}]}]
        },
        "isError": false
    })]);
    let leak_res = router
        .clone()
        .oneshot(request(
            "POST",
            &verify_path,
            Some(&f.cookie),
            &format!("expected_authorization={rev}&spreadsheet_ids=1GridLeak_001"),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert!(
        leak_res.headers()["location"]
            .to_str()
            .unwrap()
            .ends_with("notice=inaccessible")
    );

    // Remove one verified spreadsheet and verify strict CSP on non-picker route.
    let remove_res = router
        .clone()
        .oneshot(request(
            "POST",
            &format!(
                "/ui/profile/vault/{id}/sheets-picker/1ExampleReports_XxYyZz9876543210/remove"
            ),
            Some(&f.cookie),
            &format!("expected_authorization={rev}"),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert!(
        remove_res.headers()["location"]
            .to_str()
            .unwrap()
            .ends_with("notice=removed")
    );
    let remaining = gateway
        .list_verified_spreadsheets(&f.owner, account.id)
        .await
        .unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(
        remaining[0].spreadsheet_id.as_str(),
        "1ExampleLeads_AaBbCcDdEeFf0123456789"
    );

    // Disconnect clears verified spreadsheets immediately.
    gateway
        .disconnect_account(&f.owner, account.id, account.authorization_revision)
        .await
        .unwrap();
    let after_disconnect: i64 =
        sqlx::query_scalar("SELECT count(*) FROM integration_account_sheets WHERE account_id=$1")
            .bind(account.id.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(after_disconnect, 0);

    // Non-picker route keeps strict CSP (no Google domains).
    let connect_status_csp = router
        .clone()
        .oneshot(request(
            "GET",
            "/ui/profile/vault/connect-attempts/00000000-0000-0000-0000-000000000000",
            Some(&f.cookie),
            "",
            None,
        ))
        .await
        .unwrap();
    let strict_csp = connect_status_csp.headers()["content-security-policy"]
        .to_str()
        .unwrap();
    assert!(!strict_csp.contains("apis.google.com"), "{strict_csp}");
    assert!(!strict_csp.contains("docs.google.com"), "{strict_csp}");
}
