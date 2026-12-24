use super::*;

const GMAIL_READ: &str = "https://www.googleapis.com/auth/gmail.messages.readonly";
const GMAIL_DRAFT: &str = "https://www.googleapis.com/auth/gmail.drafts.create";
const GMAIL_READ_APP: &str = "gmail_mcp-read_only";
const GMAIL_DRAFT_APP: &str = "gmail_mcp-reply_draft";

async fn gmail_mcp_fixture() -> (
    Fixture,
    Arc<dyn IntegrationGateway>,
    crate::adapters::mcp::preparation_test_server::Server,
) {
    use crate::adapters::mcp::{HttpMcpClient, preparation_test_server::Server};
    use crate::application::integrations::manifests::GMAIL_MCP_ENDPOINT;
    use crate::infra::config::IntegrationOAuthConfig;
    let f = Box::pin(Fixture::new()).await;
    let oauth = IntegrationOAuthConfig::from_lookup(|key| {
        match key {
            "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => Some("google-client-fixture"),
            "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET" => Some("client-secret-sentinel"),
            _ => None,
        }
        .map(str::to_owned)
    })
    .unwrap();
    let mut config = AppConfig::for_test();
    config.app_domain_name = "localhost:3000".into();
    let server = Server::google_fixture(false, vec![], serde_json::json!({"content":[]})).await;
    let gateway = crate::infra::integrations::services_with_scripted_oauth(
        f.persistence(),
        &config,
        &oauth,
        f.oauth_http.clone(),
        Arc::new(HttpMcpClient::for_scripted_http(
            GMAIL_MCP_ENDPOINT,
            &server.url,
        )),
    )
    .unwrap()
    .gateway;
    (f, gateway, server)
}

async fn start_gmail(router: &Router, f: &Fixture, app: &str, body: &str) -> url::Url {
    let body = format!(
        "screening_acceptance={}{}{}",
        crate::application::integrations::screening::disclosure_digest(),
        if body.is_empty() { "" } else { "&" },
        body,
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
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "candidate OAuth app must be connectable"
    );
    url::Url::parse(response.headers()["hx-redirect"].to_str().unwrap()).unwrap()
}

fn gmail_callback(authorization: &url::Url, provider: &str) -> String {
    let state = authorization
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("state", &state)
        .append_pair("code", "synthetic-code")
        .finish();
    format!("/auth/integrations/{provider}/callback?{query}")
}

async fn callback_location(router: &Router, cookie: &str, path: &str) -> String {
    let response = router
        .clone()
        .oneshot(request("GET", path, Some(cookie), "", None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    let location = response.headers()["location"].to_str().unwrap();
    assert!(!location.contains("synthetic-code"));
    location.to_owned()
}

async fn gmail_accounts(f: &Fixture) -> Vec<(Uuid, String, i64, i64, String)> {
    sqlx::query_as("SELECT id, auth_config_id, authorization_revision, credential_generation, status FROM integration_accounts ORDER BY auth_config_id")
        .fetch_all(f.pool()).await.unwrap()
}

#[tokio::test]
async fn gmail_mcp_oauth_registry_and_callback() {
    use crate::application::integrations::manifests::GMAIL_MCP_ENDPOINT;
    use crate::domain::integrations::authority::InvocationKind;
    use std::sync::atomic::Ordering;
    let (f, gateway, server) = Box::pin(gmail_mcp_fixture()).await;
    let router = app_with_gateway(&f, gateway.clone());
    let read = start_gmail(&router, &f, GMAIL_READ_APP, "").await;
    let draft = start_gmail(&router, &f, GMAIL_DRAFT_APP, "").await;
    let pairs: std::collections::BTreeMap<_, _> = read.query_pairs().collect();
    assert_eq!(pairs["client_id"], "google-client-fixture");
    assert_eq!(
        pairs["redirect_uri"],
        "http://localhost:3000/auth/integrations/google/callback"
    );
    assert_eq!(pairs["scope"], format!("openid email {GMAIL_READ}"));
    assert_eq!(pairs["code_challenge_method"], "S256");
    assert_eq!(pairs["access_type"], "offline");
    assert_eq!(pairs["prompt"], "consent");
    assert!(!pairs.contains_key("include_granted_scopes"));
    let read_path = gmail_callback(&read, "google");
    let switched = f.new_cookie().await;
    assert!(
        callback_location(&router, &switched, &read_path)
            .await
            .ends_with("invalid_state")
    );
    assert!(
        callback_location(&router, &f.cookie, &gmail_callback(&read, "github"))
            .await
            .ends_with("invalid_state")
    );
    assert_eq!(f.script.calls.load(Ordering::SeqCst), 0);

    f.script.token.lock().unwrap()["scope"] =
        serde_json::json!(format!("openid email {GMAIL_READ} {GMAIL_DRAFT}"));
    let draft_path = gmail_callback(&draft, "google");
    assert!(
        callback_location(&router, &f.cookie, &draft_path)
            .await
            .contains("/connect-attempts/")
    );

    f.script.token.lock().unwrap()["scope"] = serde_json::json!(format!(
        "openid https://www.googleapis.com/auth/userinfo.email {GMAIL_READ}"
    ));
    let (a, b) = tokio::join!(
        callback_location(&router, &f.cookie, &read_path),
        callback_location(&router, &f.cookie, &read_path),
    );
    assert!(a.contains("/connect-attempts/") || b.contains("/connect-attempts/"));
    assert_eq!(f.script.calls.load(Ordering::SeqCst), 2);
    assert_eq!(f.script.identities.load(Ordering::SeqCst), 2);
    assert!(
        f.script
            .observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .client_valid
    );
    assert_eq!(
        f.script
            .observed
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .challenge,
        pairs["code_challenge"]
    );

    let accounts = gmail_accounts(&f).await;
    assert_eq!(accounts.len(), 2);
    assert_ne!(accounts[0].0, accounts[1].0);
    for (row, app) in accounts.iter().zip([GMAIL_READ_APP, GMAIL_DRAFT_APP]) {
        assert_eq!((&*row.1, row.2, row.3, &*row.4), (app, 1, 1, "ready"));
    }

    let bindings = gateway.binding_apps().await.unwrap();
    for app in [GMAIL_READ_APP, GMAIL_DRAFT_APP] {
        let binding = bindings
            .iter()
            .find(|binding| binding.id.as_str() == app)
            .unwrap();
        assert_eq!(binding.config.as_str(), app);
        assert_eq!(binding.destinations.len(), 1);
        assert_eq!(binding.destinations[0].as_str(), GMAIL_MCP_ENDPOINT);
        assert_eq!(binding.purposes, [InvocationKind::DeterministicMcp]);
    }
    let duplicate = start_gmail(&router, &f, GMAIL_READ_APP, "").await;
    let location =
        callback_location(&router, &f.cookie, &gmail_callback(&duplicate, "google")).await;
    assert!(location.contains("/connect-attempts/") || location.ends_with("account_changed"));
    assert_eq!(gmail_accounts(&f).await, accounts);
    let reconnect = start_gmail(
        &router,
        &f,
        GMAIL_READ_APP,
        &format!("account={}&authorization=1", accounts[0].0),
    )
    .await;
    f.script
        .token
        .lock()
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("refresh_token");
    assert!(
        callback_location(&router, &f.cookie, &gmail_callback(&reconnect, "google"))
            .await
            .contains("/connect-attempts/")
    );
    let after = gmail_accounts(&f).await;
    assert_eq!((after[0].0, after[0].2, after[0].3), (accounts[0].0, 2, 2));
    assert_eq!(after[1], accounts[1]);
    let grants: i64 = sqlx::query_scalar("SELECT count(*) FROM integration_use_grants")
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(grants, 0);
    assert_eq!(server.counts().received, 0);
    assert_eq!(server.counts().initialize, 0);
    assert_eq!(server.counts().calls, 0);
}

async fn callback_attempt(
    gateway: &dyn IntegrationGateway,
    fixture: &Fixture,
    router: &Router,
    start: &url::Url,
) -> ConnectAttempt {
    let path = callback_location(router, &fixture.cookie, &gmail_callback(start, "google")).await;
    let id = Uuid::parse_str(
        path.strip_prefix("/ui/profile/vault/connect-attempts/")
            .unwrap(),
    )
    .unwrap();
    gateway
        .get_connect_attempt(&fixture.owner, ConnectAttemptId::new(id))
        .await
        .unwrap()
}

#[tokio::test]
async fn gmail_mcp_oauth_scope_case_and_unproven_exchange_grants() {
    let (f, gateway, server) = Box::pin(gmail_mcp_fixture()).await;
    let router = app_with_gateway(&f, gateway.clone());
    for (scope, expected) in [
        (None, ConnectStatus::MissingPermissions),
        (
            Some("openid email".to_owned()),
            ConnectStatus::MissingPermissions,
        ),
        (
            Some(format!(
                "openid email {}",
                GMAIL_READ.replace("https", "HTTPS")
            )),
            ConnectStatus::ExcessPermissions,
        ),
        (
            Some(format!(
                "openid email {GMAIL_READ} https://www.googleapis.com/auth/gmail.send"
            )),
            ConnectStatus::ExcessPermissions,
        ),
        (
            Some(format!(
                "openid email {GMAIL_READ} https://www.googleapis.com/auth/calendar.events"
            )),
            ConnectStatus::ExcessPermissions,
        ),
        (
            Some(format!("openid email {GMAIL_READ} {GMAIL_DRAFT}")),
            ConnectStatus::ExcessPermissions,
        ),
    ] {
        {
            let mut token = f.script.token.lock().unwrap();
            let fields = token.as_object_mut().unwrap();
            if let Some(scope) = scope {
                fields.insert("scope".into(), serde_json::json!(scope));
            } else {
                fields.remove("scope");
            }
        }
        let start = start_gmail(&router, &f, GMAIL_READ_APP, "").await;
        let attempt = callback_attempt(&*gateway, &f, &router, &start).await;
        assert_eq!(attempt.status, expected);
        assert!(attempt.account.is_none());
        assert!(gmail_accounts(&f).await.is_empty());
    }
    f.script.token.lock().unwrap()["scope"] =
        serde_json::json!(format!("openid email {GMAIL_READ}"));
    f.script
        .token
        .lock()
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("refresh_token");
    let start = start_gmail(&router, &f, GMAIL_READ_APP, "").await;
    let attempt = callback_attempt(&*gateway, &f, &router, &start).await;
    assert_eq!(attempt.status, ConnectStatus::MissingRefresh);
    assert!(attempt.account.is_none());
    assert!(gmail_accounts(&f).await.is_empty());

    for (index, identity) in ["email", "https://www.googleapis.com/auth/userinfo.email"]
        .into_iter()
        .enumerate()
    {
        f.script.token.lock().unwrap()["scope"] =
            serde_json::json!(format!("openid {identity} {GMAIL_READ}"));
        f.script.token.lock().unwrap()["refresh_token"] = serde_json::json!("fixture-refresh");
        f.script.profile.lock().unwrap()["sub"] =
            serde_json::json!(format!("positive-subject-{index}"));
        let start = start_gmail(&router, &f, GMAIL_READ_APP, "").await;
        let attempt = callback_attempt(&*gateway, &f, &router, &start).await;
        assert_eq!(attempt.status, ConnectStatus::Connected);
        let id = attempt.account.unwrap().as_uuid();
        let accounts = gmail_accounts(&f).await;
        assert_eq!(accounts.len(), index + 1);
        assert!(
            accounts
                .iter()
                .any(|row| row.0 == id && row.2 == 1 && row.3 == 1 && row.4 == "ready")
        );
    }
    assert_eq!(server.counts().received, 0);
    assert_eq!(server.counts().initialize, 0);
    assert_eq!(server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_oauth_scope_case_calendar_exchange() {
    use crate::adapters::integrations::oauth_engine::{
        OAuthClientCredentials, manifest_registration,
    };
    use crate::application::integrations::{
        manifests::calendar_mcp_oauth_fixture_manifest, registry::static_registry,
    };
    let f = Box::pin(Fixture::with_registry(
        time::Duration::days(1),
        |_, http| {
            let manifest = calendar_mcp_oauth_fixture_manifest();
            let entry = manifest_registration(
                &manifest,
                Some(OAuthClientCredentials {
                    client_id: ExternalSubject::parse("google-client-fixture").unwrap(),
                    client_secret: SecretString::from("client-secret-sentinel"),
                    redirect_url: url::Url::parse(
                        "http://localhost:3000/auth/integrations/google/callback",
                    )
                    .unwrap(),
                }),
                http,
            )
            .unwrap();
            let mut registry = static_registry();
            registry.register_with_manifest(entry, manifest).unwrap();
            registry
        },
    ))
    .await;
    let gateway = f.gateway();
    let router = app_with_gateway(&f, gateway.clone());
    f.script.token.lock().unwrap()["scope"] = serde_json::json!(
        "openid email https://www.googleapis.com/auth/Calendar.events.readonly https://www.googleapis.com/auth/calendar.events.freebusy"
    );
    let start = start_gmail(&router, &f, "calendar_mcp-read_only", "").await;
    assert_eq!(
        callback_attempt(&*gateway, &f, &router, &start)
            .await
            .status,
        ConnectStatus::ExcessPermissions
    );
    assert!(gmail_accounts(&f).await.is_empty());
    assert_eq!(
        f.script
            .identities
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    for (index, identity) in ["email", "https://www.googleapis.com/auth/userinfo.email"]
        .into_iter()
        .enumerate()
    {
        f.script.token.lock().unwrap()["scope"] = serde_json::json!(format!(
            "openid {identity} https://www.googleapis.com/auth/calendar.events.readonly https://www.googleapis.com/auth/calendar.events.freebusy"
        ));
        f.script.profile.lock().unwrap()["sub"] =
            serde_json::json!(format!("calendar-subject-{index}"));
        let start = start_gmail(&router, &f, "calendar_mcp-read_only", "").await;
        assert_eq!(
            callback_attempt(&*gateway, &f, &router, &start)
                .await
                .status,
            ConnectStatus::Connected
        );
    }
    let accounts = gmail_accounts(&f).await;
    assert_eq!(accounts.len(), 2);
    for (_, config, authorization, generation, status) in accounts {
        assert_eq!(
            (config.as_str(), authorization, generation, status.as_str()),
            ("calendar_mcp-read_only", 1, 1, "ready")
        );
    }
}

#[tokio::test]
async fn gmail_mcp_oauth_scope_case_duplicate_fields_at_callback() {
    let (fixture, gateway, server) = Box::pin(gmail_mcp_fixture()).await;
    let router = app_with_gateway(&fixture, gateway.clone());
    let exact = format!("openid email {GMAIL_READ}");
    let broad = format!("{exact} https://www.googleapis.com/auth/gmail.send");
    let mut refused = Vec::new();
    for (first, last) in [(&broad, &exact), (&exact, &broad)] {
        *fixture.script.raw_token.lock().unwrap() = Some(format!(
            r#"{{"access_token":"synthetic-oauth-access","refresh_token":"synthetic-oauth-refresh","token_type":"Bearer","expires_in":3600,"scope":{first:?},"scope":{last:?}}}"#
        ));
        let start = start_gmail(&router, &fixture, GMAIL_READ_APP, "").await;
        let attempt = callback_attempt(&*gateway, &fixture, &router, &start).await;
        refused.push((attempt.status, attempt.account.is_none()));
    }
    assert_eq!(refused, [(ConnectStatus::ProviderError, true); 2]);
    assert!(gmail_accounts(&fixture).await.is_empty());
    assert_eq!(server.counts().received, 0);
    assert_eq!(
        fixture
            .script
            .identities
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );

    *fixture.script.raw_token.lock().unwrap() = None;
    fixture.script.token.lock().unwrap()["scope"] = serde_json::json!(exact);
    let start = start_gmail(&router, &fixture, GMAIL_READ_APP, "").await;
    let attempt = callback_attempt(&*gateway, &fixture, &router, &start).await;
    assert_eq!(attempt.status, ConnectStatus::Connected);
    assert_eq!(gmail_accounts(&fixture).await.len(), 1);
    assert_eq!(server.counts().received, 0);
    assert_eq!(server.counts().calls, 0);
}

#[tokio::test]
async fn vault_google_e2e_mcp_retired_and_unknown_oauth_routes() {
    let (fixture, gateway, server) = Box::pin(gmail_mcp_fixture()).await;
    let app = app_with_gateway(&fixture, gateway);
    for slug in [
        "gmail",
        "gmail-read_only",
        "gmail-send_and_write",
        "google_calendar",
        "google_calendar-read_only",
        "google_calendar-events_write",
        "unknown-app",
    ] {
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &format!("/ui/profile/vault/apps/{slug}/connect"),
                Some(&fixture.cookie),
                &accept_screening(""),
                Some("http://localhost:3000"),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{slug}");
        assert!(response.headers().get("hx-redirect").is_none());
    }
    assert_eq!(fixture.attempt_count().await, 0);
    assert_eq!(
        fixture
            .script
            .calls
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert_eq!(server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_consent_g07_acceptance_direct_oauth_posts_for_both_products() {
    use crate::adapters::mcp::HttpMcpClient;
    use crate::infra::config::IntegrationOAuthConfig;
    use std::sync::atomic::Ordering;

    let fixture = Box::pin(Fixture::new()).await;
    let oauth = IntegrationOAuthConfig::from_lookup(|key| match key {
        "INTEGRATION_GOOGLE_MCP_CLIENT_ID" => Some("google-client-fixture".into()),
        "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET" => Some("client-secret-sentinel".into()),
        _ => None,
    })
    .unwrap();
    let mut config = AppConfig::for_test();
    config.app_domain_name = "localhost:3000".into();
    let gateway = crate::infra::integrations::services_with_scripted_oauth(
        fixture.persistence(),
        &config,
        &oauth,
        fixture.oauth_http.clone(),
        Arc::new(HttpMcpClient::new(
            crate::adapters::mcp::policy::EndpointPolicy::default(),
        )),
    )
    .unwrap()
    .gateway;
    let app = app_with_gateway(&fixture, gateway);
    let stale = format!("screening_acceptance={}", "0".repeat(64));
    for product in [GMAIL_READ_APP, "calendar_mcp-read_only"] {
        let path = format!("/ui/profile/vault/apps/{product}/connect");
        for body in ["", stale.as_str()] {
            let response = app
                .clone()
                .oneshot(request(
                    "POST",
                    &path,
                    Some(&fixture.cookie),
                    body,
                    Some("http://localhost:3000"),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert!(response.headers().get("hx-redirect").is_none());
        }
    }
    assert_eq!(fixture.script.calls.load(Ordering::SeqCst), 0);
    assert!(gmail_accounts(&fixture).await.is_empty());
}
