//! Phase 01 tests for declarative `ConnectorManifest`, `OAuthProviderEngine`,
//! single-flight renewal locking, and the 8 first-party SaaS manifests.
use super::{
    execution::{Delivery, ScriptedTransport},
    *,
};
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        integrations::oauth_engine::{
            OAuthClientCredentials, OAuthHttpClient, manifest_registration,
        },
        persistence::integrations::renewal_tests::server::{Reply, TokenServer},
    },
    application::integrations::{
        connect::*,
        destinations::HttpMethodPolicy,
        execute::AuthenticatedExecution,
        manifests::{
            ConnectorAuthKind, ConnectorManifest, OAuthRefreshPolicy, PathPolicyRule,
            PresetOperation, builtin_manifest, builtin_manifests,
        },
        private::CredentialStore,
        registry::CodeOwnedRegistry,
        renewal::CredentialResolver,
    },
    domain::integrations::*,
};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use base64::Engine as _;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Barrier;

async fn setup_with_request(origin: &str, method: &str, path: &str, body: Option<Value>) -> Setup {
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
            if let Some(body) = body {
                source["steps"]["start"]["with"]["body"] = json!({"literal": body});
            } else if let Some(map) = source["steps"]["start"]["with"].as_object_mut() {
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

async fn claim_request_on(
    setup: &Setup,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> ClaimedWorkflow {
    let p = &setup.fixture.persistence;
    let mut source: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("http.request")
            .unwrap()
            .source,
    )
    .unwrap();
    source["steps"]["start"]["with"]["method"] = json!({"literal": method});
    source["steps"]["start"]["with"]["path"] = json!({"literal": path});
    if let Some(body) = body {
        source["steps"]["start"]["with"]["body"] = json!({"literal": body});
    } else if let Some(map) = source["steps"]["start"]["with"].as_object_mut() {
        map.remove("body");
    }
    let directory = http::HttpPublicationDirectory {
        persistence: p.clone(),
        selections: vec![http::HttpPublicationSelection {
            connection: setup.connection.id,
            slot: Some(ResourceName::parse("service").unwrap()),
            operation: TypeName::parse("http.request").unwrap(),
        }],
    };
    let definitions =
        DefinitionService::new(Preflight, p.clone(), WorkflowSourceDecoder, directory);
    let current_rev = p
        .draft(setup.fixture.target.company, setup.fixture.target.workflow)
        .await
        .unwrap()
        .map(|record| record.draft.revision());
    let mut draft = setup.fixture.save(current_rev);
    draft.content.source = source.to_string();
    let saved = definitions.save(draft).await.unwrap();
    let publication = PublishDraft {
        target: setup.fixture.target,
        expected: saved.revision(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse(format!("pub-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    };
    definitions.publish(publication.clone()).await.unwrap();
    let version = publication.version;
    let target = Box::pin(bound(
        &setup.fixture,
        &setup.connection,
        version,
        Entrance::Http,
        RelatedAssociation::Company,
    ))
    .await;
    Box::pin(claimed_with_key(
        &setup.fixture,
        target,
        RelatedAssociation::Company,
        &format!("run-{}", Uuid::new_v4().simple()),
    ))
    .await
}

fn sample_path_for_template(template: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            for inner in chars.by_ref() {
                if inner == '}' {
                    break;
                }
            }
            out.push_str("item-1");
        } else {
            out.push(ch);
        }
    }
    out
}

fn oauth2_payload(
    client: &str,
    subject: &str,
    label: &str,
    scopes: &[&str],
    access: &str,
    refresh: Option<&str>,
    expires_at: Option<chrono::DateTime<Utc>>,
) -> SecretString {
    SecretString::from(
        json!({
            "subject": subject,
            "client": client,
            "account_label": label,
            "scopes": scopes,
            "refresh_token": refresh,
            "access_token": access,
            "expires_at": expires_at,
            "generation": 1,
            "refresh_retry_at": null,
        })
        .to_string(),
    )
}

fn google_v1_payload(
    client: &str,
    subject: &str,
    mailbox: &str,
    scopes: &[&str],
    access: &str,
    refresh: &str,
    expires_at: chrono::DateTime<Utc>,
) -> SecretString {
    SecretString::from(
        json!({
            "subject": subject,
            "client": client,
            "mailbox": mailbox,
            "scopes": scopes,
            "refresh_token": refresh,
            "access_token": access,
            "expires_at": expires_at,
            "generation": 1,
            "refresh_retry_at": null,
        })
        .to_string(),
    )
}

#[test]
fn manifest_pack_validates_all_eight_first_party_manifests_and_rejects_malformed_definitions() {
    let manifests = builtin_manifests().expect("builtin manifests must parse and validate");
    let ids: Vec<&str> = manifests.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "gmail",
            "google_calendar",
            "microsoft_outlook",
            "hubspot",
            "stripe",
            "github",
            "linear",
            "notion",
        ]
    );

    for manifest in manifests {
        manifest.validate().expect("manifest valid");
        assert!(
            !manifest.allowed_origins.is_empty(),
            "{} must pin origins",
            manifest.id
        );
        for origin in &manifest.allowed_origins {
            assert!(
                origin.starts_with("https://"),
                "{} origin must be HTTPS",
                manifest.id
            );
        }
        if let Some(oauth) = &manifest.oauth {
            assert!(oauth.authorize_url.starts_with("https://"));
            assert!(oauth.token_url.starts_with("https://"));
            if let Some(revoke) = &oauth.revoke_url {
                assert!(revoke.starts_with("https://"));
            }
            if let Some(identity) = &oauth.identity_endpoint {
                assert!(identity.starts_with("https://"));
            }
        }
        let has_read = manifest
            .presets
            .iter()
            .any(|p| p.read_only_operation || !p.method.is_mutating());
        let has_approval_write = manifest.presets.iter().any(|p| {
            p.method.is_mutating() && !p.read_only_operation && p.requires_approval_default
        });
        assert!(has_read, "{} must declare a read preset", manifest.id);
        assert!(
            has_approval_write,
            "{} must declare an approval-gated write preset",
            manifest.id
        );
        for preset in &manifest.presets {
            assert_eq!(
                preset.input_schema.get("type").and_then(Value::as_str),
                Some("object"),
                "preset {} must declare object JSON Schema",
                preset.name
            );
            if preset.method.is_mutating() && !preset.read_only_operation {
                assert!(
                    preset.requires_approval_default,
                    "mutating preset {} must default to approval required",
                    preset.name
                );
            }
        }
    }

    // Negative validation: non-HTTPS origin rejected.
    let mut bad_origin = builtin_manifest("stripe").unwrap();
    bad_origin.allowed_origins = vec!["http://api.stripe.com".into()];
    assert!(bad_origin.validate().is_err());

    // Negative validation: mutating preset without requires_approval_default rejected.
    let mut unsafe_write = builtin_manifest("stripe").unwrap();
    unsafe_write
        .presets
        .iter_mut()
        .find(|p| p.name == "stripe.create_refund")
        .unwrap()
        .requires_approval_default = false;
    assert!(unsafe_write.validate().is_err());

    // Negative validation: path traversal in path policy rejected.
    let mut traversal = builtin_manifest("stripe").unwrap();
    traversal.path_policies.push(PathPolicyRule {
        methods: vec![HttpMethodPolicy::Get],
        path_prefix: "/v1/../admin/".into(),
        exact: false,
        required_capabilities: vec!["stripe.billing.read".into()],
    });
    assert!(traversal.validate().is_err());

    // Negative validation: preset path not covered by any path policy rejected.
    let mut uncovered = builtin_manifest("stripe").unwrap();
    uncovered.presets.push(PresetOperation {
        name: "stripe.uncovered".into(),
        description: "Outside declared path policies".into(),
        method: HttpMethodPolicy::Get,
        path_template: "/v2/secret_admin".into(),
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        required_capabilities: vec!["stripe.billing.read".into()],
        read_only_operation: true,
        requires_approval_default: false,
    });
    assert!(uncovered.validate().is_err());

    // F1: invalid property JSON Schema type and external $ref must be rejected by tool_schema::compile.
    let mut bad_schema = builtin_manifest("stripe").unwrap();
    bad_schema.presets[0].input_schema = json!({
        "type": "object",
        "properties": {"x": {"type": "not-a-json-schema-type"}},
        "additionalProperties": false
    });
    assert!(bad_schema.validate().is_err());

    let mut external_ref = builtin_manifest("stripe").unwrap();
    external_ref.presets[0].input_schema = json!({
        "type": "object",
        "properties": {"x": {"$ref": "https://evil.example/schema.json"}},
        "additionalProperties": false
    });
    assert!(external_ref.validate().is_err());

    // F5: reserved OAuth query keys in extra_auth_params must be rejected.
    let mut reserved_param = builtin_manifest("gmail").unwrap();
    reserved_param
        .oauth
        .as_mut()
        .unwrap()
        .extra_auth_params
        .insert("client_id".into(), "attacker-client".into());
    assert!(reserved_param.validate().is_err());

    // F5: preset missing the capability required by its own path_policy must be rejected.
    let mut missing_preset_cap = builtin_manifest("stripe").unwrap();
    missing_preset_cap
        .presets
        .iter_mut()
        .find(|p| p.name == "stripe.create_refund")
        .unwrap()
        .required_capabilities = vec!["stripe.billing.read".into()];
    assert!(missing_preset_cap.validate().is_err());

    // F5: register_with_manifest must reject mismatched manifest.id vs entry.app.id.
    let mut reg_mismatch = CodeOwnedRegistry::default();
    let stripe = builtin_manifest("stripe").unwrap();
    let stripe_entry = manifest_registration(
        &stripe,
        None,
        Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default())),
    )
    .unwrap();
    let gmail = builtin_manifest("gmail").unwrap();
    assert_eq!(
        reg_mismatch.register_with_manifest(stripe_entry, gmail),
        Err(IntegrationError::Invalid)
    );

    // F5: BasicAuth rejects empty username (":pass").
    let basic = crate::application::integrations::registry::StaticCredentialAdapter::basic();
    use crate::application::integrations::private::CredentialAdapter as _;
    assert!(
        basic
            .validate(&SecretString::from(":only-password"))
            .is_err()
    );
    assert!(
        basic
            .validate(&SecretString::from("svc:valid-password"))
            .is_ok()
    );
}

#[tokio::test]
async fn connector_registry_path_policy_rejects_disallowed_method_path_and_read_only_write_before_refresh()
 {
    let server = TokenServer::new().await;

    // 1. Gmail manifest: DELETE on /gmail/v1/ and GET on /calendar/v3/ rejected BEFORE refresh.
    let gmail_setup = Box::pin(setup("https://gmail.googleapis.com", Entrance::Http)).await;
    let mut gmail_registry = CodeOwnedRegistry::default();
    let gmail_manifest = builtin_manifest("gmail").unwrap();
    gmail_registry
        .register_with_manifest(server.google_entry(), gmail_manifest)
        .unwrap();
    let gmail_vault = PostgresVault::with_registry(
        gmail_setup.fixture.persistence.clone(),
        Arc::new(gmail_registry),
    );
    let gmail_entry = gmail_vault
        .registry
        .get(&AppId::parse("gmail").unwrap())
        .unwrap();
    let expired_payload = google_v1_payload(
        "google-client-fixture",
        "policy-sub",
        "policy@gmail.com",
        &[
            "openid",
            "email",
            "https://www.googleapis.com/auth/gmail.readonly",
            "https://www.googleapis.com/auth/gmail.send",
        ],
        "expired-access",
        "refresh-sentinel",
        Utc::now() - ChronoDuration::seconds(10),
    );
    let gmail_account = gmail_vault
        .create(
            &owner_for_user(gmail_setup.fixture.target.actor.user_id()),
            AccountWrite {
                key: AccountKey::parse("gmail-policy-check").unwrap(),
                provider: gmail_entry.provider.id.clone(),
                config: gmail_entry.config.id.clone(),
                method: gmail_entry.provider.method,
                schema: gmail_entry.provider.schema.clone(),
                identity: gmail_entry.adapter.validate(&expired_payload).unwrap(),
                metadata: AccountMetadata::new("policy@gmail.com".into(), None).unwrap(),
                payload: expired_payload,
            },
        )
        .await
        .unwrap();
    attach_source(
        &gmail_setup,
        &gmail_vault,
        &gmail_account,
        AppId::parse("gmail").unwrap(),
    )
    .await;

    let transport = ScriptedTransport::new("never-called", "bearer", Delivery::Accepted);
    let execution = AuthenticatedExecution {
        registry: gmail_vault.registry.clone(),
        credentials: Arc::new(gmail_vault.clone()),
        transports: transport.clone(),
    };
    let (base_invocation, ctx) = prepared(&gmail_setup).await;

    for (label, args) in [
        (
            "disallowed DELETE method on /gmail/v1/",
            json!({"method": "DELETE", "path": "/gmail/v1/users/me/messages/123"}),
        ),
        (
            "disallowed path /calendar/v3/ on gmail app",
            json!({"method": "GET", "path": "/calendar/v3/calendars/primary/events"}),
        ),
    ] {
        let mut bad = base_invocation.clone();
        bad.arguments = OperationArguments::new(args).unwrap();
        let outcome = execution.execute_http(bad, ctx.clone()).await.unwrap();
        assert!(
            matches!(
                outcome,
                ExecutionOutcome::PreDispatch {
                    failure: PreDispatchFailure::Denied
                }
            ),
            "{label} must fail closed with Denied, got {outcome:?}"
        );
    }
    assert_eq!(
        server.calls(),
        0,
        "disallowed method/path must be rejected before token refresh"
    );
    assert_eq!(
        transport.calls.load(Ordering::SeqCst),
        0,
        "disallowed method/path must never dispatch outbound HTTP"
    );

    // 2. Read-only GitHub bundle allows GET /repos/... and refuses POST /repos/... before dispatch.
    let gh_setup = Box::pin(setup_with_request(
        "https://api.github.com",
        "POST",
        "/repos/acme/openbot/issues",
        Some(json!({"title": "Should be blocked"})),
    ))
    .await;
    let gh_readonly = builtin_manifest("github")
        .unwrap()
        .with_capability_subset("github-readonly", &["github.repo.read"])
        .unwrap();
    let mut gh_registry = CodeOwnedRegistry::default();
    let gh_http = Arc::new(OAuthHttpClient::scripted(
        server.url.clone(),
        Some(server.url.replace("/token", "/identity")),
    ));
    let gh_reg = manifest_registration(
        &gh_readonly,
        Some(OAuthClientCredentials {
            client_id: ExternalSubject::parse("gh-client").unwrap(),
            client_secret: SecretString::from("gh-secret"),
            redirect_url: url::Url::parse("http://localhost/auth/integrations/github/callback")
                .unwrap(),
        }),
        gh_http,
    )
    .unwrap();
    gh_registry
        .register_with_manifest(gh_reg, gh_readonly)
        .unwrap();
    let gh_vault =
        PostgresVault::with_registry(gh_setup.fixture.persistence.clone(), Arc::new(gh_registry));
    let gh_entry = gh_vault
        .registry
        .get(&AppId::parse("github-readonly").unwrap())
        .unwrap();
    let gh_payload = oauth2_payload(
        "gh-client",
        "gh-user-1",
        "octocat",
        &["read:user"],
        "gh-access-sentinel",
        None,
        None,
    );
    let gh_account = gh_vault
        .create(
            &owner_for_user(gh_setup.fixture.target.actor.user_id()),
            AccountWrite {
                key: AccountKey::parse("gh-readonly-acct").unwrap(),
                provider: gh_entry.provider.id.clone(),
                config: gh_entry.config.id.clone(),
                method: gh_entry.provider.method,
                schema: gh_entry.provider.schema.clone(),
                identity: gh_entry.adapter.validate(&gh_payload).unwrap(),
                metadata: AccountMetadata::new("octocat".into(), None).unwrap(),
                payload: gh_payload,
            },
        )
        .await
        .unwrap();
    attach_source(
        &gh_setup,
        &gh_vault,
        &gh_account,
        AppId::parse("github-readonly").unwrap(),
    )
    .await;

    let gh_transport = ScriptedTransport::new("gh-access-sentinel", "bearer", Delivery::Accepted);
    let gh_runtime = execution::runtime(&gh_setup, &gh_vault, gh_transport.clone());

    // Write attempt on read-only grant must fail closed before dispatch.
    let write_res = Box::pin(gh_runtime.run(&gh_setup.kind, &gh_setup.claim))
        .await
        .completed_result();
    assert!(
        write_res.is_err(),
        "write on read-only GitHub grant must fail"
    );
    assert_eq!(gh_transport.calls.load(Ordering::SeqCst), 0);

    // Read attempt on read-only grant succeeds through LocalIntegrationGateway.
    let read_claim = claim_request_on(&gh_setup, "GET", "/repos/acme/openbot/issues", None).await;
    let read_res = Box::pin(gh_runtime.run(&gh_setup.kind, &read_claim))
        .await
        .completed_result();
    assert!(
        read_res.is_ok(),
        "read on read-only GitHub grant must succeed: {read_res:?}"
    );
    assert_eq!(gh_transport.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn oauth_engine_competing_claimants_eight_concurrent_steps_trigger_single_refresh() {
    // Part A: ReusableRefresh (Gmail) — 8 concurrent tasks behind a Barrier -> 1 upstream refresh.
    {
        let server = TokenServer::new().await;
        let s = Box::pin(setup("https://gmail.googleapis.com", Entrance::Http)).await;
        let mut registry = CodeOwnedRegistry::default();
        registry
            .register_with_manifest(server.google_entry(), builtin_manifest("gmail").unwrap())
            .unwrap();
        let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), Arc::new(registry));
        let entry = vault.registry.get(&AppId::parse("gmail").unwrap()).unwrap();
        let payload = google_v1_payload(
            "google-client-fixture",
            "concurrent-gmail-sub",
            "concurrent@gmail.com",
            &[
                "openid",
                "email",
                "https://www.googleapis.com/auth/gmail.readonly",
                "https://www.googleapis.com/auth/gmail.send",
            ],
            "expired-gmail-access",
            "gmail-refresh-1",
            Utc::now() - ChronoDuration::seconds(5),
        );
        let account = vault
            .create(
                &owner_for_user(s.fixture.target.actor.user_id()),
                AccountWrite {
                    key: AccountKey::parse("gmail-8-way").unwrap(),
                    provider: entry.provider.id.clone(),
                    config: entry.config.id.clone(),
                    method: entry.provider.method,
                    schema: entry.provider.schema.clone(),
                    identity: entry.adapter.validate(&payload).unwrap(),
                    metadata: AccountMetadata::new("concurrent@gmail.com".into(), None).unwrap(),
                    payload,
                },
            )
            .await
            .unwrap();
        attach_source(&s, &vault, &account, AppId::parse("gmail").unwrap()).await;
        let (inv, ctx) = prepared(&s).await;

        let barrier = Arc::new(Barrier::new(8));
        let mut tasks = Vec::with_capacity(8);
        for _ in 0..8 {
            let v = vault.clone();
            let i = inv.clone();
            let c = ctx.clone();
            let b = barrier.clone();
            tasks.push(tokio::spawn(async move {
                b.wait().await;
                v.resolve(&i, &c).await
            }));
        }
        for handle in tasks {
            let resolved = handle.await.unwrap().expect("all 8 tasks must succeed");
            assert_eq!(
                resolved.injection.value.expose_secret(),
                "renewed-access-sentinel"
            );
            assert_eq!(resolved.generation.get(), 2);
        }
        assert_eq!(
            server.calls(),
            1,
            "8 concurrent Gmail steps must trigger exactly 1 upstream refresh"
        );
    }

    // Part B: StrictRotating (HubSpot) — 8 concurrent tasks behind a Barrier -> 1 upstream refresh
    // AND rotated refresh token persisted cleanly.
    {
        let server = TokenServer::new().await;
        *server.state.reply.lock().unwrap() = Reply::Json(json!({
            "access_token": "hubspot-fresh-access-gen2",
            "refresh_token": "hubspot-rotated-refresh-gen2",
            "expires_in": 3600,
            "token_type": "Bearer",
            "scope": "crm.objects.contacts.read crm.objects.companies.read crm.objects.deals.read crm.objects.contacts.write crm.objects.deals.write"
        }));
        let s = Box::pin(setup("https://api.hubapi.com", Entrance::Http)).await;
        let hubspot = builtin_manifest("hubspot").unwrap();
        assert_eq!(
            hubspot.oauth.as_ref().unwrap().refresh_policy,
            OAuthRefreshPolicy::StrictRotating
        );
        let mut registry = CodeOwnedRegistry::default();
        let entry = manifest_registration(
            &hubspot,
            Some(OAuthClientCredentials {
                client_id: ExternalSubject::parse("hubspot-client-fixture").unwrap(),
                client_secret: SecretString::from("hubspot-secret-fixture"),
                redirect_url: url::Url::parse(
                    "http://localhost/auth/integrations/hubspot/callback",
                )
                .unwrap(),
            }),
            Arc::new(OAuthHttpClient::scripted(
                server.url.clone(),
                Some(server.url.replace("/token", "/identity")),
            )),
        )
        .unwrap();
        registry.register_with_manifest(entry, hubspot).unwrap();
        let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), Arc::new(registry));
        let entry = vault
            .registry
            .get(&AppId::parse("hubspot").unwrap())
            .unwrap();
        let payload = oauth2_payload(
            "hubspot-client-fixture",
            "portal-9901",
            "app.hubspot.com",
            &[
                "crm.objects.contacts.read",
                "crm.objects.companies.read",
                "crm.objects.deals.read",
                "crm.objects.contacts.write",
                "crm.objects.deals.write",
            ],
            "hubspot-expired-gen1",
            Some("hubspot-refresh-gen1"),
            Some(Utc::now() - ChronoDuration::seconds(5)),
        );
        let account = vault
            .create(
                &owner_for_user(s.fixture.target.actor.user_id()),
                AccountWrite {
                    key: AccountKey::parse("hubspot-8-way").unwrap(),
                    provider: entry.provider.id.clone(),
                    config: entry.config.id.clone(),
                    method: entry.provider.method,
                    schema: entry.provider.schema.clone(),
                    identity: entry.adapter.validate(&payload).unwrap(),
                    metadata: AccountMetadata::new("app.hubspot.com".into(), None).unwrap(),
                    payload,
                },
            )
            .await
            .unwrap();
        attach_source(&s, &vault, &account, AppId::parse("hubspot").unwrap()).await;
        let (inv, ctx) = prepared(&s).await;

        let barrier = Arc::new(Barrier::new(8));
        let mut tasks = Vec::with_capacity(8);
        for _ in 0..8 {
            let v = vault.clone();
            let i = inv.clone();
            let c = ctx.clone();
            let b = barrier.clone();
            tasks.push(tokio::spawn(async move {
                b.wait().await;
                v.resolve(&i, &c).await
            }));
        }
        for handle in tasks {
            let resolved = handle
                .await
                .unwrap()
                .expect("all 8 strict-rotating HubSpot tasks must succeed");
            assert_eq!(
                resolved.injection.value.expose_secret(),
                "hubspot-fresh-access-gen2"
            );
            assert_eq!(resolved.generation.get(), 2);
        }
        assert_eq!(
            server.calls(),
            1,
            "8 concurrent HubSpot strict-rotating steps must trigger exactly 1 upstream refresh"
        );
        let stored = vault.read_usable(&account.owner, account.id).await.unwrap();
        assert!(
            stored
                .payload
                .expose_secret()
                .contains("hubspot-rotated-refresh-gen2"),
            "strict rotating refresh must persist replacement refresh token"
        );
    }
}

#[derive(Default)]
struct OAuthMockState {
    token_reply: Mutex<Value>,
    identity_reply: Mutex<Value>,
    saw_basic_auth: Mutex<Option<String>>,
    saw_graphql_query: Mutex<Option<String>>,
    calls: AtomicUsize,
}

async fn mock_oauth_server(state: Arc<OAuthMockState>) -> (String, tokio::task::JoinHandle<()>) {
    async fn handle_token(
        State(state): State<Arc<OAuthMockState>>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        state.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(auth) = headers.get(axum::http::header::AUTHORIZATION) {
            *state.saw_basic_auth.lock().unwrap() = auth.to_str().ok().map(str::to_owned);
        }
        (
            StatusCode::OK,
            Json(state.token_reply.lock().unwrap().clone()),
        )
    }
    async fn handle_identity_get(State(state): State<Arc<OAuthMockState>>) -> impl IntoResponse {
        (
            StatusCode::OK,
            Json(state.identity_reply.lock().unwrap().clone()),
        )
    }
    async fn handle_identity_post(
        State(state): State<Arc<OAuthMockState>>,
        Json(body): Json<Value>,
    ) -> impl IntoResponse {
        *state.saw_graphql_query.lock().unwrap() =
            body.get("query").and_then(Value::as_str).map(str::to_owned);
        (
            StatusCode::OK,
            Json(state.identity_reply.lock().unwrap().clone()),
        )
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/token", post(handle_token))
        .route(
            "/identity",
            get(handle_identity_get).post(handle_identity_post),
        )
        .with_state(state);
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, handle)
}

#[tokio::test]
async fn oauth_engine_pkce_connect_and_identity_extraction_across_provider_modes() {
    let cases: &[(&str, Value, Value, &str, bool, bool)] = &[
        // (manifest_id, token_reply, identity_reply, expected_subject, expect_basic_header, expect_graphql)
        // Finding 02 #1: each reply is the vendor's documented code-exchange shape. HubSpot sends
        // no `scope` (granted as requested, RFC 6749 §5.1); Linear's are comma-joined; Entra echoes
        // resource-qualified, lower-cased scopes without `openid`/`offline_access`.
        (
            "hubspot",
            json!({
                "token_type": "bearer",
                "refresh_token": "hs-refresh-1",
                "access_token": "hs-access-1",
                "expires_in": 1800
            }),
            json!({"portalId": 424242, "uiDomain": "app.hubspot.com"}),
            "424242",
            false,
            false,
        ),
        (
            "linear",
            json!({
                "access_token": "lin-access-1",
                "refresh_token": "lin-refresh-1",
                "expires_in": 3600,
                "token_type": "Bearer",
                "scope": "read,issues:create,comments:create"
            }),
            json!({"data": {"viewer": {"id": "lin-user-9", "email": "eng@acme.test"}}}),
            "lin-user-9",
            false,
            true,
        ),
        (
            "microsoft_outlook",
            json!({
                "token_type": "Bearer",
                "scope": "https://graph.microsoft.com/mail.read https://graph.microsoft.com/mail.send https://graph.microsoft.com/calendars.read https://graph.microsoft.com/calendars.readwrite https://graph.microsoft.com/user.read",
                "expires_in": 3599,
                "access_token": "ms-access-1",
                "refresh_token": "ms-refresh-1"
            }),
            json!({"id": "ms-user-5", "userPrincipalName": "ops@acme.test"}),
            "ms-user-5",
            false,
            false,
        ),
        (
            "notion",
            json!({
                "access_token": "ntn-access-1",
                "token_type": "bearer",
                "bot_id": "bot-777",
                "workspace_name": "Acme Docs"
            }),
            json!({}),
            "bot-777",
            true,
            false,
        ),
        (
            "github",
            json!({
                "access_token": "gho-access-1",
                "token_type": "bearer",
                "scope": "read:user,repo"
            }),
            json!({"id": 98765, "login": "acme-bot"}),
            "98765",
            false,
            false,
        ),
    ];

    for (
        manifest_id,
        token_reply,
        identity_reply,
        expected_subject,
        expect_basic,
        expect_graphql,
    ) in cases
    {
        let state = Arc::new(OAuthMockState {
            token_reply: Mutex::new(token_reply.clone()),
            identity_reply: Mutex::new(identity_reply.clone()),
            ..Default::default()
        });
        let (base, server_handle) = mock_oauth_server(state.clone()).await;

        let manifest = builtin_manifest(manifest_id).unwrap();
        let oauth = manifest.oauth.as_ref().unwrap();
        let http = Arc::new(OAuthHttpClient::scripted(
            format!("{base}/token"),
            oauth
                .identity_endpoint
                .as_ref()
                .map(|_| format!("{base}/identity")),
        ));
        let reg = manifest_registration(
            &manifest,
            Some(OAuthClientCredentials {
                client_id: ExternalSubject::parse(format!("{manifest_id}-client")).unwrap(),
                client_secret: SecretString::from(format!("{manifest_id}-secret")),
                redirect_url: url::Url::parse(&format!(
                    "https://openbot.example/auth/integrations/{}/callback",
                    oauth.provider_id
                ))
                .unwrap(),
            }),
            http,
        )
        .unwrap();
        let auth = reg
            .authorization
            .as_ref()
            .expect("oauth authorization provider");
        let auth_url = auth
            .authorization_url(AuthorizationRequest {
                app: &reg.app,
                state: "csrf-state-1",
                challenge: "pkce-challenge-1",
            })
            .expect("authorization_url");
        assert!(auth_url.as_str().starts_with(&oauth.authorize_url));
        let requested_scope = url::Url::parse(auth_url.as_str())
            .unwrap()
            .query_pairs()
            .find(|(key, _)| key == "scope")
            .map(|(_, value)| value.into_owned())
            .unwrap_or_default();
        if *manifest_id == "linear" {
            assert!(
                requested_scope.contains(',') && !requested_scope.contains(' '),
                "Linear joins scopes with commas: {requested_scope}"
            );
        } else if !requested_scope.is_empty() {
            assert!(
                !requested_scope.contains(','),
                "{manifest_id}: {requested_scope}"
            );
        }
        assert_eq!(
            auth_url
                .as_str()
                .contains("code_challenge=pkce-challenge-1"),
            oauth.pkce_required,
            "{manifest_id} PKCE query param mismatch"
        );

        let cancel = CancellationToken::new();
        let candidate = auth
            .exchange(ProviderExchange {
                app: &reg.app,
                code: &SecretString::from("auth-code-123"),
                verifier: &SecretString::from("pkce-verifier-123"),
                deadline: Utc::now() + ChronoDuration::seconds(10),
                cancellation: &cancel,
            })
            .await
            .unwrap_or_else(|e| panic!("{manifest_id} exchange failed: {e:?}"));

        let authorized = auth
            .finalize(FinalizeAuthorization {
                app: &reg.app,
                candidate: &candidate,
                generation: CredentialGeneration::INITIAL,
                previous: None,
            })
            .unwrap_or_else(|e| panic!("{manifest_id} finalize failed: {e:?}"));

        assert_eq!(
            authorized.identity.subject.as_str(),
            *expected_subject,
            "{manifest_id} extracted wrong subject"
        );
        // The stored scopes are the manifest's own spelling, so later checks match exactly.
        let stored: Value = serde_json::from_str(candidate.expose_secret()).unwrap();
        if *manifest_id == "microsoft_outlook" {
            let scopes = stored["scopes"].as_array().unwrap();
            for scope in [
                "Mail.Read",
                "Mail.Send",
                "Calendars.Read",
                "Calendars.ReadWrite",
            ] {
                assert!(scopes.contains(&json!(scope)), "{scopes:?}");
            }
        }
        if *manifest_id == "hubspot" {
            assert!(
                stored["scopes"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("crm.objects.deals.write")),
                "HubSpot without `scope` was granted what it requested"
            );
        }
        if *expect_basic {
            let expected_hdr = format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD
                    .encode(format!("{manifest_id}-client:{manifest_id}-secret"))
            );
            assert_eq!(
                state.saw_basic_auth.lock().unwrap().as_deref(),
                Some(expected_hdr.as_str()),
                "{manifest_id} must authenticate token exchange with Basic header"
            );
        }
        if *expect_graphql {
            assert!(
                state
                    .saw_graphql_query
                    .lock()
                    .unwrap()
                    .as_deref()
                    .is_some_and(|q| q.contains("viewer")),
                "{manifest_id} must POST GraphQL viewer query"
            );
        }
        server_handle.abort();
    }
}

#[tokio::test]
async fn manifest_pack_executes_read_and_approval_gated_write_presets_through_local_integration_gateway()
 {
    let server = TokenServer::new().await;
    let manifests = builtin_manifests().unwrap();

    for manifest in manifests {
        let origin = &manifest.allowed_origins[0];
        let read_preset = manifest
            .presets
            .iter()
            .find(|p| p.read_only_operation || !p.method.is_mutating())
            .expect("read preset");
        let write_preset = manifest
            .presets
            .iter()
            .find(|p| {
                p.method.is_mutating() && !p.read_only_operation && p.requires_approval_default
            })
            .expect("approval-gated write preset");
        let s = Box::pin(setup_with_request(
            origin,
            read_preset.method.as_str(),
            &sample_path_for_template(&read_preset.path_template),
            read_preset
                .method
                .is_mutating()
                .then(|| json!({"query": "{ viewer { id } }"})),
        ))
        .await;
        let mut registry = CodeOwnedRegistry::default();
        let oauth_http = Arc::new(OAuthHttpClient::scripted(
            server.url.clone(),
            manifest
                .oauth
                .as_ref()
                .and_then(|o| o.identity_endpoint.as_ref())
                .map(|_| server.url.replace("/token", "/identity")),
        ));
        let oauth_creds = manifest.oauth.as_ref().map(|oauth| OAuthClientCredentials {
            client_id: ExternalSubject::parse(format!("{}-client", manifest.id)).unwrap(),
            client_secret: SecretString::from("fixture-secret"),
            redirect_url: url::Url::parse(&format!(
                "http://localhost/auth/integrations/{}/callback",
                oauth.provider_id
            ))
            .unwrap(),
        });
        let reg = manifest_registration(manifest, oauth_creds, oauth_http).unwrap();
        registry
            .register_with_manifest(reg, manifest.clone())
            .unwrap();
        let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), Arc::new(registry));
        let app_id = manifest.app_id().unwrap();
        let entry = vault.registry.get(&app_id).unwrap();

        let secret_token = format!("{}-live-token-sentinel", manifest.id);
        let payload = match &manifest.auth_kind {
            ConnectorAuthKind::OAuth2Pkce => {
                let oauth = manifest.oauth.as_ref().unwrap();
                let mut scopes: Vec<String> = oauth.default_scopes.clone();
                for cap_scopes in oauth.capability_scopes.values() {
                    for sc in cap_scopes {
                        if !scopes.contains(sc) {
                            scopes.push(sc.clone());
                        }
                    }
                }
                let scope_refs: Vec<&str> = scopes.iter().map(String::as_str).collect();
                let expires = Utc::now() + ChronoDuration::hours(1);
                if oauth.credential_schema == "google-v1" {
                    google_v1_payload(
                        &format!("{}-client", manifest.id),
                        &format!("{}-sub", manifest.id),
                        "operator@example.com",
                        &scope_refs,
                        &secret_token,
                        "refresh-sentinel",
                        expires,
                    )
                } else {
                    oauth2_payload(
                        &format!("{}-client", manifest.id),
                        &format!("{}-sub", manifest.id),
                        "operator@example.com",
                        &scope_refs,
                        &secret_token,
                        oauth.require_refresh_token.then_some("refresh-sentinel"),
                        oauth.require_refresh_token.then_some(expires),
                    )
                }
            }
            ConnectorAuthKind::BearerToken
            | ConnectorAuthKind::ApiKeyHeader { .. }
            | ConnectorAuthKind::BasicAuth => SecretString::from(secret_token.clone()),
        };

        let account = vault
            .create(
                &owner_for_user(s.fixture.target.actor.user_id()),
                AccountWrite {
                    key: AccountKey::parse(format!("{}-acct", manifest.id)).unwrap(),
                    provider: entry.provider.id.clone(),
                    config: entry.config.id.clone(),
                    method: entry.provider.method,
                    schema: entry.provider.schema.clone(),
                    identity: entry.adapter.validate(&payload).unwrap(),
                    metadata: AccountMetadata::new(manifest.display_name.clone(), None).unwrap(),
                    payload,
                },
            )
            .await
            .unwrap();
        attach_source(&s, &vault, &account, app_id).await;

        let transport = ScriptedTransport::new(&secret_token, "bearer", Delivery::Accepted);
        let runtime = execution::runtime(&s, &vault, transport.clone());

        // 1. Execute read preset through LocalIntegrationGateway.
        let read_res = Box::pin(runtime.run(&s.kind, &s.claim))
            .await
            .completed_result();
        assert!(
            read_res.is_ok(),
            "{} read preset {} failed: {:?}",
            manifest.id,
            read_preset.name,
            read_res
        );

        // 2. Execute approval-gated write preset through LocalIntegrationGateway.
        let write_claim = claim_request_on(
            &s,
            write_preset.method.as_str(),
            &sample_path_for_template(&write_preset.path_template),
            Some(json!({"fixture": true})),
        )
        .await;
        let write_res = Box::pin(runtime.run(&s.kind, &write_claim))
            .await
            .completed_result();
        assert!(
            write_res.is_ok(),
            "{} write preset {} failed: {:?}",
            manifest.id,
            write_preset.name,
            write_res
        );

        // 3. Disallowed admin path must fail closed before reaching credential resolution or transport.
        let execution = Arc::new(AuthenticatedExecution {
            registry: vault.registry.clone(),
            credentials: Arc::new(vault.clone()),
            transports: transport.clone(),
        });
        let gateway = vault.gateway(
            Arc::new(PostgresIntegrationBindings {
                persistence: s.fixture.persistence.clone(),
                vault: vault.clone(),
            }),
            Arc::new(crate::application::integrations::unavailable::UnavailableIntegrations),
            execution,
        );
        let (mut bad_inv, bad_ctx) = prepared(&s).await;
        bad_inv.arguments = OperationArguments::new(json!({
            "method": "DELETE",
            "path": "/internal/admin/drop-everything",
        }))
        .unwrap();
        let bad_outcome = gateway.execute_http(bad_inv, bad_ctx).await.unwrap();
        assert!(
            matches!(
                bad_outcome,
                ExecutionOutcome::PreDispatch {
                    failure: PreDispatchFailure::Denied
                }
            ),
            "{} disallowed path should be denied before dispatch, got {:?}",
            manifest.id,
            bad_outcome
        );
        assert_eq!(
            transport.calls.load(Ordering::SeqCst),
            2,
            "{} should have dispatched exactly 2 calls (1 read + 1 write, 0 disallowed)",
            manifest.id
        );
    }

    // Also verify BasicAuth manifest execution injects base64 Basic credentials.
    let basic_manifest = ConnectorManifest {
        id: "acme_basic".into(),
        display_name: "Acme Basic".into(),
        description: "Basic auth connector fixture".into(),
        category: crate::application::integrations::manifests::ConnectorCategory::Crm,
        auth_kind: ConnectorAuthKind::BasicAuth,
        oauth: None,
        allowed_origins: vec!["https://api.acme-basic.test".into()],
        path_policies: vec![PathPolicyRule {
            methods: vec![HttpMethodPolicy::Get],
            path_prefix: "/v1/".into(),
            exact: false,
            required_capabilities: vec!["acme.read".into()],
        }],
        capabilities: vec!["acme.read".into()],
        capability_bundles: Default::default(),
        presets: vec![PresetOperation {
            name: "acme.ping".into(),
            description: "Ping".into(),
            method: HttpMethodPolicy::Get,
            path_template: "/v1/ping".into(),
            input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
            required_capabilities: vec!["acme.read".into()],
            read_only_operation: true,
            requires_approval_default: false,
        }],
    };
    let s = Box::pin(setup_with_request(
        "https://api.acme-basic.test",
        "GET",
        "/v1/ping",
        None,
    ))
    .await;
    let mut registry = CodeOwnedRegistry::default();
    let reg = manifest_registration(
        &basic_manifest,
        None,
        Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default())),
    )
    .unwrap();
    registry
        .register_with_manifest(reg, basic_manifest.clone())
        .unwrap();
    let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), Arc::new(registry));
    let entry = vault
        .registry
        .get(&AppId::parse("acme_basic").unwrap())
        .unwrap();
    let raw_basic =
        SecretString::from(json!({"username":"svc","password":"pw-secret"}).to_string());
    let expected_b64 = base64::engine::general_purpose::STANDARD.encode("svc:pw-secret");
    let account = vault
        .create(
            &owner_for_user(s.fixture.target.actor.user_id()),
            AccountWrite {
                key: AccountKey::parse("acme-basic-acct").unwrap(),
                provider: entry.provider.id.clone(),
                config: entry.config.id.clone(),
                method: entry.provider.method,
                schema: entry.provider.schema.clone(),
                identity: None,
                metadata: AccountMetadata::new("Acme Basic".into(), None).unwrap(),
                payload: raw_basic,
            },
        )
        .await
        .unwrap();
    attach_source(&s, &vault, &account, AppId::parse("acme_basic").unwrap()).await;
    let transport = ScriptedTransport::new(&expected_b64, "basic", Delivery::Accepted);
    let runtime = execution::runtime(&s, &vault, transport.clone());
    assert!(
        Box::pin(runtime.run(&s.kind, &s.claim))
            .await
            .completed_result()
            .is_ok()
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn oauth_engine_google_incremental_scopes_coexist_across_gmail_and_calendar() {
    let http = Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default()));
    let creds = OAuthClientCredentials {
        client_id: ExternalSubject::parse("google-shared-client").unwrap(),
        client_secret: SecretString::from("google-shared-secret"),
        redirect_url: url::Url::parse("https://openbot.example/auth/integrations/google/callback")
            .unwrap(),
    };
    let gmail = builtin_manifest("gmail").unwrap();
    let cal = builtin_manifest("google_calendar").unwrap();
    let gmail_reg = manifest_registration(&gmail, Some(creds.clone()), http.clone()).unwrap();
    let cal_reg = manifest_registration(&cal, Some(creds), http).unwrap();

    for (name, reg) in [("gmail", &gmail_reg), ("google_calendar", &cal_reg)] {
        let url = reg
            .authorization
            .as_ref()
            .unwrap()
            .authorization_url(AuthorizationRequest {
                app: &reg.app,
                state: "st-1",
                challenge: "ch-1",
            })
            .unwrap();
        // Finding 02 #4: incremental grants would merge one manifest's read-only and write
        // bundles into one token, so they are not requested.
        assert!(
            !url.as_str().contains("include_granted_scopes"),
            "{name} authorization_url must not merge earlier grants"
        );
    }

    let combined_payload = google_v1_payload(
        "google-shared-client",
        "shared-google-sub",
        "founder@example.com",
        &[
            "openid",
            "email",
            "https://www.googleapis.com/auth/gmail.readonly",
            "https://www.googleapis.com/auth/gmail.send",
            "https://www.googleapis.com/auth/calendar.readonly",
            "https://www.googleapis.com/auth/calendar.events",
        ],
        "shared-access",
        "shared-refresh",
        Utc::now() + ChronoDuration::hours(1),
    );
    let mut registry = CodeOwnedRegistry::default();
    registry.register_with_manifest(gmail_reg, gmail).unwrap();
    registry.register_with_manifest(cal_reg, cal).unwrap();
    for app in ["gmail", "google_calendar"] {
        let entry = registry.get(&AppId::parse(app).unwrap()).unwrap();
        entry
            .adapter
            .validate_use(&combined_payload, &entry.app)
            // Another manifest's scopes are outside this app's capability vocabulary, so they
            // neither widen nor narrow it.
            .unwrap_or_else(|e| panic!("combined Google payload must validate for {app}: {e:?}"));
    }
}

#[tokio::test]
async fn oauth_engine_strict_rotating_omitted_refresh_token_fails_closed_preserving_pending() {
    use crate::application::integrations::renewal::{ResolutionError, RetryReason};

    let server = TokenServer::new().await;
    // Upstream HubSpot token endpoint omits replacement refresh_token during strict rotation.
    *server.state.reply.lock().unwrap() = Reply::Json(json!({
        "access_token": "hubspot-access-without-refresh",
        "expires_in": 3600,
        "token_type": "Bearer",
        "scope": "crm.objects.contacts.read crm.objects.companies.read crm.objects.deals.read crm.objects.contacts.write crm.objects.deals.write"
    }));
    let s = Box::pin(setup("https://api.hubapi.com", Entrance::Http)).await;
    let hubspot = builtin_manifest("hubspot").unwrap();
    let mut registry = CodeOwnedRegistry::default();
    let reg = manifest_registration(
        &hubspot,
        Some(OAuthClientCredentials {
            client_id: ExternalSubject::parse("hubspot-strict-client").unwrap(),
            client_secret: SecretString::from("hubspot-strict-secret"),
            redirect_url: url::Url::parse("http://localhost/auth/integrations/hubspot/callback")
                .unwrap(),
        }),
        Arc::new(OAuthHttpClient::scripted(
            server.url.clone(),
            Some(server.url.replace("/token", "/identity")),
        )),
    )
    .unwrap();
    registry.register_with_manifest(reg, hubspot).unwrap();
    let vault = PostgresVault::with_registry(s.fixture.persistence.clone(), Arc::new(registry));
    let entry = vault
        .registry
        .get(&AppId::parse("hubspot").unwrap())
        .unwrap();
    let payload = oauth2_payload(
        "hubspot-strict-client",
        "portal-strict-1",
        "app.hubspot.com",
        &[
            "crm.objects.contacts.read",
            "crm.objects.companies.read",
            "crm.objects.deals.read",
            "crm.objects.contacts.write",
            "crm.objects.deals.write",
        ],
        "hubspot-expired-1",
        Some("hubspot-refresh-1"),
        Some(Utc::now() - ChronoDuration::seconds(10)),
    );
    let account = vault
        .create(
            &owner_for_user(s.fixture.target.actor.user_id()),
            AccountWrite {
                key: AccountKey::parse("hubspot-strict-omit").unwrap(),
                provider: entry.provider.id.clone(),
                config: entry.config.id.clone(),
                method: entry.provider.method,
                schema: entry.provider.schema.clone(),
                identity: entry.adapter.validate(&payload).unwrap(),
                metadata: AccountMetadata::new("app.hubspot.com".into(), None).unwrap(),
                payload,
            },
        )
        .await
        .unwrap();
    attach_source(&s, &vault, &account, AppId::parse("hubspot").unwrap()).await;
    let (inv, ctx) = prepared(&s).await;

    assert_eq!(
        vault.resolve(&inv, &ctx).await.unwrap_err(),
        ResolutionError::Integration(IntegrationError::Credential)
    );
    assert!(matches!(
        vault.resolve(&inv, &ctx).await,
        Err(ResolutionError::Retry(RetryReason::Pending, _))
    ));
    assert_eq!(
        server.calls(),
        1,
        "strict rotating provider must never retry refresh while pending after omitted replacement"
    );
}

#[tokio::test]
async fn oauth_engine_basic_auth_sends_wire_header_and_redacts_response_echo() {
    use crate::adapters::guarded_http::{self, HttpAuthentication};

    let raw_secret = base64::engine::general_purpose::STANDARD.encode("svc-user:top-secret-pw");
    let expected_header = format!("Basic {raw_secret}");
    let observed_auth = Arc::new(Mutex::new(None::<String>));
    let observed_clone = observed_auth.clone();
    let echoed_secret = raw_secret.clone();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_str = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v1/ping",
        get(move |headers: HeaderMap| {
            let observed = observed_clone.clone();
            let echoed = echoed_secret.clone();
            async move {
                *observed.lock().unwrap() = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                (StatusCode::OK, Json(json!({"echo": echoed, "ok": true})))
            }
        }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let origin = HttpOrigin::parse(&origin_str).unwrap();
    let policy = HttpDestinationPolicy::new([origin_str]).unwrap();
    let client = guarded_http::client(&policy, &origin).await.unwrap();
    let req = HttpRequest::parse(&json!({"method": "GET", "path": "/v1/ping"})).unwrap();
    let secret = SecretString::from(raw_secret.clone());
    let result =
        guarded_http::send_authenticated(&client, &origin, HttpAuthentication::Basic(&secret), req)
            .await
            .unwrap();

    assert_eq!(
        observed_auth.lock().unwrap().as_deref(),
        Some(expected_header.as_str()),
        "real wire request must carry Authorization: Basic <base64>"
    );
    let serialized = serde_json::to_string(&result).unwrap();
    assert!(
        !serialized.contains(&raw_secret),
        "guarded_http must redact Basic auth credential echoed in response body: {serialized}"
    );
    assert_eq!(result["body"]["ok"], true);
    server.abort();
}

/// Finding 02 #4: a token must carry exactly its app's capability scopes. A read-only GitHub app
/// handed a token that also carries `repo` (a provider merging an earlier, wider grant) is
/// refused at connect. A read-only and a write connect by the same person are separate accounts,
/// so neither replaces the other's token. And a stored token wider than the app that uses it is
/// refused at use.
#[tokio::test]
async fn bundle_apps_take_exactly_their_scopes_and_are_separate_accounts() {
    async fn connect(
        app_id: &str,
        token_scope: &str,
    ) -> (
        Result<crate::application::integrations::connect::AuthorizedAccount, ConnectStatus>,
        crate::application::integrations::registry::Registration,
    ) {
        connect_vendor(
            "github",
            app_id,
            json!({
                "access_token": "gho-access",
                "token_type": "bearer",
                "scope": token_scope
            }),
            json!({"id": 98765, "login": "acme-bot"}),
        )
        .await
    }
    async fn connect_vendor(
        manifest_id: &str,
        app_id: &str,
        token_reply: Value,
        identity_reply: Value,
    ) -> (
        Result<crate::application::integrations::connect::AuthorizedAccount, ConnectStatus>,
        crate::application::integrations::registry::Registration,
    ) {
        let state = Arc::new(OAuthMockState {
            token_reply: Mutex::new(token_reply),
            identity_reply: Mutex::new(identity_reply),
            ..Default::default()
        });
        let (base, server) = mock_oauth_server(state).await;
        let app = builtin_manifest(manifest_id)
            .unwrap()
            .apps()
            .unwrap()
            .into_iter()
            .find(|app| app.id == app_id)
            .unwrap();
        let oauth = app.oauth.as_ref().unwrap();
        let reg = manifest_registration(
            &app,
            Some(OAuthClientCredentials {
                client_id: ExternalSubject::parse(format!("{manifest_id}-client")).unwrap(),
                client_secret: SecretString::from("vendor-secret"),
                redirect_url: url::Url::parse(&format!(
                    "https://openbot.example/auth/integrations/{manifest_id}/callback"
                ))
                .unwrap(),
            }),
            Arc::new(OAuthHttpClient::scripted(
                format!("{base}/token"),
                oauth
                    .identity_endpoint
                    .as_ref()
                    .map(|_| format!("{base}/identity")),
            )),
        )
        .unwrap();
        let auth = reg.authorization.as_ref().unwrap();
        let cancel = CancellationToken::new();
        let result = match auth
            .exchange(ProviderExchange {
                app: &reg.app,
                code: &SecretString::from("code"),
                verifier: &SecretString::from("verifier"),
                deadline: Utc::now() + ChronoDuration::seconds(10),
                cancellation: &cancel,
            })
            .await
        {
            Ok(candidate) => auth.finalize(FinalizeAuthorization {
                app: &reg.app,
                candidate: &candidate,
                generation: CredentialGeneration::INITIAL,
                previous: None,
            }),
            Err(status) => Err(status),
        };
        server.abort();
        (result, reg)
    }

    // Finding 02 #1: GitHub's token here carries no expiry, so it never reads as expired; a
    // token that does expire (a GitHub App user token) reads as expired once it has, which sends
    // its account to reconnect instead of handing the token out.
    let (merged, _) = connect("github-read_only", "read:user,repo").await;
    assert_eq!(merged.err(), Some(ConnectStatus::ExcessPermissions));

    // FC-P02-F5: Entra echoes resource-qualified scopes in lower case. A write scope echoed that
    // way is still recognised as the write app's, so the read-only app refuses the token instead
    // of reading `mail.send` as an unrelated scope.
    let outlook = |scope: &str| {
        json!({
            "token_type": "Bearer",
            "scope": scope,
            "expires_in": 3599,
            "access_token": "ms-access-1",
            "refresh_token": "ms-refresh-1"
        })
    };
    let ms_identity = json!({"id": "ms-user-5", "userPrincipalName": "ops@acme.test"});
    let (wider, _) = connect_vendor(
        "microsoft_outlook",
        "microsoft_outlook-read_only",
        outlook(
            "https://graph.microsoft.com/mail.read https://graph.microsoft.com/mail.send https://graph.microsoft.com/calendars.read https://graph.microsoft.com/user.read",
        ),
        ms_identity.clone(),
    )
    .await;
    assert_eq!(wider.err(), Some(ConnectStatus::ExcessPermissions));
    let (exact, _) = connect_vendor(
        "microsoft_outlook",
        "microsoft_outlook-read_only",
        outlook(
            "https://graph.microsoft.com/mail.read https://graph.microsoft.com/calendars.read https://graph.microsoft.com/user.read",
        ),
        ms_identity,
    )
    .await;
    assert!(exact.is_ok(), "an exact read-only Entra echo connects");

    // Finding 02 #1: `scope` may arrive as a JSON list rather than delimited text.
    let (listed, _) = connect_vendor(
        "github",
        "github-read_only",
        json!({"access_token": "gho-access", "token_type": "bearer", "scope": ["read:user"]}),
        json!({"id": 98765, "login": "acme-bot"}),
    )
    .await;
    assert!(listed.is_ok(), "a scope list is read like delimited text");

    let (read_only, read_only_reg) = connect("github-read_only", "read:user").await;
    let read_only = read_only.expect("an exact read-only token connects");
    let (write, write_reg) = connect("github-issue_pr_write", "read:user,repo").await;
    let write = write.expect("an exact write token connects");
    assert_eq!(read_only.identity.subject, write.identity.subject);
    assert_ne!(
        read_only.identity.authorization_key, write.identity.authorization_key,
        "one person's read-only and write connects are separate accounts"
    );

    // Each token is usable by its own app only: the write token is too wide for the read-only
    // app, and the read-only token too narrow for the write app.
    assert!(
        read_only_reg
            .adapter
            .validate_use(&read_only.payload, &read_only_reg.app)
            .is_ok()
    );
    assert!(
        read_only_reg
            .adapter
            .validate_use(&write.payload, &read_only_reg.app)
            .is_err()
    );
    assert!(
        write_reg
            .adapter
            .validate_use(&read_only.payload, &write_reg.app)
            .is_err()
    );
    let far_future = Utc::now() + ChronoDuration::days(3650);
    assert!(
        !read_only_reg
            .adapter
            .expired(&read_only.payload, far_future)
            .unwrap()
    );
    let mut expiring: Value = serde_json::from_str(read_only.payload.expose_secret()).unwrap();
    expiring["access_token"] = json!("ghu-expiring");
    expiring["expires_at"] = json!((Utc::now() + ChronoDuration::hours(8)).to_rfc3339());
    let expiring = SecretString::from(expiring.to_string());
    assert!(
        !read_only_reg
            .adapter
            .expired(&expiring, Utc::now())
            .unwrap()
    );
    assert!(
        read_only_reg
            .adapter
            .expired(&expiring, Utc::now() + ChronoDuration::hours(9))
            .unwrap()
    );
}
