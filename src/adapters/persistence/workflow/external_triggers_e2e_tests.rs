//! Phase 05 end-to-end, adversarial, competing-claimants, portability, sandbox-wall, and
//! cross-unit RBAC verification suite (`plan/.archive/07-external-event-triggers/05-integration-verification-and-operations.md`):
//! - `external_triggers_e2e_adversarial_webhook_security_and_admission`
//! - `external_triggers_e2e_change_watcher_crm_journey_and_refusal_work_queue`
//! - `external_triggers_e2e_competing_claimants_and_live_secret_rotation`
//! - `external_triggers_e2e_blueprint_portability_sandbox_wall_and_cross_unit_rbac`

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::body::{Body, to_bytes};
use axum::extract::FromRef;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router, middleware};
use base64::Engine as _;
use chrono::Utc;
use ring::hmac;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Barrier, Notify};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use super::*;
use crate::adapters::crypto::argon2::ArgonPasswordHasher;
use crate::adapters::guarded_http::HttpDestinationPolicy;
use crate::adapters::http::routes::ui_triggers;
use crate::adapters::http::routes::webhooks::triggers::standalone_router;
use crate::adapters::http::session::SessionAuthority;
use crate::adapters::http::{auth, auth_admission, security};
use crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::department::PostgresDepartments;
use crate::adapters::persistence::test_support::{
    create_channel, insert_root_member, provisioning_templates,
};
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::persistence::workflow::triggers_admin::dry_run_watcher_with_fetcher;
use crate::adapters::webhooks::ingress::WebhookIngressService;
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::attention::AttentionPersistence;
use crate::application::blueprint::{BlueprintUseCases, Encoding};
use crate::application::integrations::unavailable::UnavailableIntegrations;
use crate::application::ports::channel::ChannelWrite;
use crate::application::ports::department::DepartmentWrite;
use crate::application::services::mcp_client::{
    McpClient, McpPreparation, McpPreparationFailure, McpPreparationResult, McpSession,
};
use crate::application::transport::{MAX_INBOUND_EVENT_PAYLOAD_BYTES, WorkerId};
use crate::application::use_cases::agent::SpamScanning;
use crate::application::use_cases::department::DepartmentUseCases;
use crate::application::workflow::change_watch_worker::{ChangeWatchTick, ChangeWatchWorker};
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, TriggerAdmissionService,
};
use crate::application::workflow::triggers_admin::{
    CreateChangeWatcherInput, CreateWebhookTriggerInput, ExternalTriggersAdminStore,
    TriggerAuthoringScope,
};
use crate::application::workflow::webhook_trigger::WebhookSecretManager;
use crate::application::workflow::webhook_trigger_worker::{
    WebhookTriggerWorker, WebhookWorkerTick,
};
use crate::application::workflow::{RelatedAssociation, RelatedChannelId};
use crate::domain::entities::access_level::AccessLevel;
use crate::domain::entities::attention::{AttentionQuery, AttentionSourceKind, AttentionView};
use crate::domain::entities::company_member::CompanyAccessRole;
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::entities::transport::PrincipalId;
use crate::domain::entities::user::User;
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, CompanyId, ExternalTriggerStatus,
    TriggerConnectionSlug, TriggerOperationName, TriggerSlug, TypeName, WebhookTriggerId,
    WebhookVerifierKind,
};
use crate::infra::config::AppConfig;
use crate::infra::workflow::WorkflowServices;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::company::CompanyUseCases;
use crate::use_cases::user::UserUseCases;

type Admission = WorkflowService<
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    LifecycleAuthorizer<PostgresPersistence, PostgresPersistence, PostgresPersistence>,
>;

fn admission(p: &PostgresPersistence) -> Admission {
    WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    )
}

#[derive(Clone)]
struct DenySandboxPolicy;

#[async_trait]
impl CompanyExecutionPolicy for DenySandboxPolicy {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(false)
    }
}

struct StubMcpClient;

#[async_trait]
impl McpClient for StubMcpClient {
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }
    fn validate_endpoint(&self, _: &crate::entities::mcp::McpEndpoint) -> AppResult<()> {
        Ok(())
    }
    async fn connect(
        &self,
        _: &crate::entities::mcp::McpEndpoint,
        _: Option<secrecy::SecretString>,
    ) -> AppResult<Box<dyn McpSession>> {
        Err(AppError::Internal("stub mcp unused".into()))
    }
    async fn connect_prepared(
        &self,
        _: &crate::entities::mcp::McpEndpoint,
        _: secrecy::SecretString,
        _: McpPreparation,
    ) -> McpPreparationResult<Box<dyn McpSession>> {
        Err(McpPreparationFailure::Unavailable)
    }
}

fn sign_standard_webhook(secret: &str, msg_id: &str, ts: i64, body: &[u8]) -> String {
    let raw_key = if let Some(rest) = secret.strip_prefix("whsec_") {
        base64::engine::general_purpose::STANDARD
            .decode(rest)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(rest))
            .unwrap_or_else(|_| secret.as_bytes().to_vec())
    } else {
        secret.as_bytes().to_vec()
    };
    let mut signed = Vec::with_capacity(msg_id.len() + 32 + body.len());
    signed.extend_from_slice(msg_id.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(ts.to_string().as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(body);
    let key = hmac::Key::new(hmac::HMAC_SHA256, &raw_key);
    let tag = hmac::sign(&key, &signed);
    format!(
        "v1,{}",
        base64::engine::general_purpose::STANDARD.encode(tag.as_ref())
    )
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sign_stripe_webhook(secret: &str, ts: i64, body: &[u8]) -> String {
    let mut signed = Vec::with_capacity(32 + body.len());
    signed.extend_from_slice(ts.to_string().as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(body);
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, &signed);
    format!("t={ts},v1={}", hex_encode(tag.as_ref()))
}

async fn post_hook(
    router: &Router,
    company_slug: &str,
    endpoint_key: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/hooks/{company_slug}/{endpoint_key}"))
        .header("content-type", "application/json");
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Body::from(body)).unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let json: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes).to_string()}));
    (status, json)
}

async fn seed_user(p: &PostgresPersistence, username: &str, email: &str) -> User {
    p.create_user(username, email, "test-password-hash")
        .await
        .unwrap()
}

async fn company_slug(pool: &sqlx::PgPool, company_id: Uuid) -> String {
    sqlx::query_scalar("SELECT slug FROM companies WHERE id = $1")
        .bind(company_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn root_department(pool: &sqlx::PgPool, company_id: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root LIMIT 1")
        .bind(company_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed_read_only_http_op(
    pool: &sqlx::PgPool,
    company_id: Uuid,
    unit_id: Uuid,
    slug: &str,
    origin: &str,
    op_name: &str,
) {
    let conn_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_http_connections \
         (id, company_id, unit_id, slug, origin, bearer, enabled) \
         VALUES ($1, $2, $3, $4, $5, false, true)",
    )
    .bind(conn_id)
    .bind(company_id)
    .bind(unit_id)
    .bind(slug)
    .bind(origin)
    .execute(pool)
    .await
    .unwrap();

    let snapshot = ToolSnapshot {
        workflow: None,
        company_id: CompanyId::new(company_id),
        contract: ToolContract {
            name: TypeName::parse(op_name).unwrap(),
            connection: None,
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
        },
        policy: ApprovedActionPolicy {
            capability: TypeName::parse("http.request").unwrap(),
            policy_revision: 1,
            effect: ActionEffect::Read,
            recovery: ActionRecovery::Reconcile,
        },
    };
    sqlx::query(
        "INSERT INTO workflow_http_operations \
         (company_id, connection_id, name, snapshot, approval_required) \
         VALUES ($1, $2, $3, $4, false)",
    )
    .bind(company_id)
    .bind(conn_id)
    .bind(op_name)
    .bind(serde_json::to_value(snapshot).unwrap())
    .execute(pool)
    .await
    .unwrap();
}

struct ScriptedCrmServer {
    origin: String,
    body: Arc<Mutex<Value>>,
    hits: Arc<AtomicUsize>,
    delay_ms: Arc<Mutex<u64>>,
    shutdown: CancellationToken,
}

impl ScriptedCrmServer {
    async fn start(initial_body: Value) -> Self {
        let body = Arc::new(Mutex::new(initial_body));
        let hits = Arc::new(AtomicUsize::new(0));
        let delay_ms = Arc::new(Mutex::new(0u64));
        let body_clone = Arc::clone(&body);
        let hits_clone = Arc::clone(&hits);
        let delay_clone = Arc::clone(&delay_ms);

        let app = Router::new().route(
            "/deals",
            get(move || {
                let body = Arc::clone(&body_clone);
                let hits = Arc::clone(&hits_clone);
                let delay = Arc::clone(&delay_clone);
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let ms = *delay.lock().unwrap();
                    if ms > 0 {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                    }
                    let val = body.lock().unwrap().clone();
                    (StatusCode::OK, Json(val))
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    stop.cancelled().await;
                })
                .await;
        });
        Self {
            origin: format!("http://127.0.0.1:{}", addr.port()),
            body,
            hits,
            delay_ms,
            shutdown,
        }
    }

    fn set_body(&self, value: Value) {
        *self.body.lock().unwrap() = value;
    }

    fn set_delay_ms(&self, ms: u64) {
        *self.delay_ms.lock().unwrap() = ms;
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for ScriptedCrmServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

#[derive(Clone)]
struct UiTriggersTestState {
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    user_use_cases: Arc<UserUseCases>,
    workflow: Arc<WorkflowServices>,
    config: Arc<AppConfig>,
}

impl FromRef<UiTriggersTestState> for Arc<CompanyUseCases> {
    fn from_ref(s: &UiTriggersTestState) -> Self {
        s.company_use_cases.clone()
    }
}
impl FromRef<UiTriggersTestState> for Arc<ChannelUseCases> {
    fn from_ref(s: &UiTriggersTestState) -> Self {
        s.channel_use_cases.clone()
    }
}
impl FromRef<UiTriggersTestState> for Arc<UserUseCases> {
    fn from_ref(s: &UiTriggersTestState) -> Self {
        s.user_use_cases.clone()
    }
}
impl FromRef<UiTriggersTestState> for Arc<WorkflowServices> {
    fn from_ref(s: &UiTriggersTestState) -> Self {
        s.workflow.clone()
    }
}
impl FromRef<UiTriggersTestState> for Arc<AppConfig> {
    fn from_ref(s: &UiTriggersTestState) -> Self {
        s.config.clone()
    }
}

fn build_ui_triggers_app(p: &PostgresPersistence) -> (Router, Arc<SessionAuthority>) {
    let mut cfg = AppConfig::for_test();
    cfg.app_domain_name = "localhost:3000".into();
    let config = Arc::new(cfg);
    let sessions = Arc::new(SessionAuthority::new(&config, Arc::new(p.clone())));
    let workflow = WorkflowServices::for_triggers_test(
        p.clone(),
        HttpDestinationPolicy::default(),
        Arc::new(StubMcpClient),
    );
    let p_arc = Arc::new(p.clone());
    let state = UiTriggersTestState {
        company_use_cases: Arc::new(CompanyUseCases::new(p_arc.clone())),
        channel_use_cases: Arc::new(ChannelUseCases::new(
            p_arc.clone(),
            p_arc.clone(),
            p_arc.clone(),
            SpamScanning::Unavailable,
        )),
        user_use_cases: Arc::new(UserUseCases::new(
            Arc::new(ArgonPasswordHasher::default()),
            p_arc,
            config.auth_attempt_secret.clone(),
        )),
        workflow,
        config: config.clone(),
    };
    let app = ui_triggers::router_with_state::<UiTriggersTestState>()
        .with_state(state)
        .layer(middleware::from_fn_with_state(
            sessions.clone(),
            auth::require_auth,
        ))
        .layer(middleware::from_fn_with_state(
            config,
            security::browser_security,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::new(auth_admission::AuthAdmission::new(vec![])),
            auth_admission::admit,
        ));
    (app, sessions)
}

fn ui_req(
    method: &str,
    uri: &str,
    cookie_val: &str,
    body: &str,
    origin: Option<&str>,
) -> Request<Body> {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost:3000")
        .header("cookie", format!("session={cookie_val}"))
        .header("content-type", "application/x-www-form-urlencoded");
    if let Some(o) = origin {
        b = b.header("origin", o);
    }
    b.body(Body::from(body.to_owned())).unwrap()
}

fn make_blueprints(p: &PostgresPersistence) -> BlueprintUseCases {
    let templates = provisioning_templates();
    BlueprintUseCases::new(
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        Arc::new(PostgresBlueprintApply::new(p.clone(), templates.clone())),
        SpamScanning::Available,
        templates.blueprint(),
    )
}

// ============================================================================
// 1. Adversarial webhook security & E2E admission suite
// ============================================================================
#[tokio::test]
async fn external_triggers_e2e_adversarial_webhook_security_and_admission() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let owner_a = seed_user(&p, "adv_a", "adv-a@example.test").await;
    let owner_b = seed_user(&p, "adv_b", "adv-b@example.test").await;
    let company_a = CompanyPersistence::create(
        &p,
        owner_a.id,
        CompanyWrite {
            name: "Adv Corp A".into(),
            slug: format!("adv-a-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let company_b = CompanyPersistence::create(
        &p,
        owner_b.id,
        CompanyWrite {
            name: "Adv Corp B".into(),
            slug: format!("adv-b-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk_a = create_channel(
        &p,
        company_a.id,
        ChannelWrite {
            name: "Ingress Desk".into(),
            slug: "ingress-desk".into(),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();

    let version = publish(&p, company_a.id, owner_a.id, source(None)).await;
    let binding_a = bind(
        &p,
        company_a.id,
        owner_a.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk_a.id)),
        None,
    )
    .await;
    let scope_a = TriggerAuthoringScope {
        company_id: CompanyId::new(company_a.id),
        authorized_desk_ids: vec![desk_a.id],
        allow_company_wide: true,
    };

    let created = p
        .create_webhook(
            &scope_a,
            CreateWebhookTriggerInput {
                workflow_binding_id: binding_a,
                slug: TriggerSlug::parse("adv-orders").unwrap(),
                verifier_kind: WebhookVerifierKind::StandardWebhooksV1,
                verifier_config: json!({}),
                filter_rules: json!([{"path": "$.event", "op": "eq", "value": "order.created"}]),
                input_projection: json!({"order_id": "$.data.id", "amount": "$.data.amount"}),
                idempotency_key_path: Some("$.id".into()),
                max_runs_per_minute: 60,
            },
        )
        .await
        .unwrap();
    let secret = created
        .plaintext_secret
        .as_ref()
        .expect("minted")
        .expose_secret()
        .to_owned();
    let slug_a = company_slug(&db.pool, company_a.id).await;
    let slug_b = company_slug(&db.pool, company_b.id).await;
    let endpoint_a = created.trigger.endpoint_key.clone();

    let wakeups = Arc::new(Notify::new());
    let live_router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::clone(&wakeups),
    )));
    let sandbox_router = standalone_router(Arc::new(
        WebhookIngressService::new(p.clone(), Arc::clone(&wakeups)).with_policy(DenySandboxPolicy),
    ));

    let expected_unauth = json!({"accepted": false, "error": "Webhook verification failed"});
    let now_ts = Utc::now().timestamp();
    let now_ts_str = now_ts.to_string();
    let valid_body =
        br#"{"id":"evt-100","event":"order.created","data":{"id":"ORD-9001","amount":420}}"#
            .to_vec();
    let valid_sig = sign_standard_webhook(&secret, "msg-adv-1", now_ts, &valid_body);

    // 1. Forged HMAC signature -> uniform 401
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-forged"),
            ("webhook-timestamp", &now_ts_str),
            (
                "webhook-signature",
                "v1,AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 2. Truncated / missing signature header -> uniform 401
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-trunc"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", "v1,short"),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-missing"),
            ("webhook-timestamp", &now_ts_str),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 3. Oversized signature header (> 2048 B) -> uniform 401
    let huge_sig = format!("v1,{}", "A".repeat(2100));
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-bigsig"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &huge_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 4. Replayed timestamp (> 300 s) -> uniform 401
    let stale_ts = now_ts - 600;
    let stale_ts_str = stale_ts.to_string();
    let stale_sig = sign_standard_webhook(&secret, "msg-stale", stale_ts, &valid_body);
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-stale"),
            ("webhook-timestamp", &stale_ts_str),
            ("webhook-signature", &stale_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 5. Cross-company (company_b_slug, trigger_a_endpoint_key) swap -> uniform 401
    let (st, j) = post_hook(
        &live_router,
        &slug_b,
        &endpoint_a,
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 6. Unknown endpoint -> uniform 401
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        "whk_nonexistent_0123456789abcdef",
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 7. Sandbox company policy -> uniform 401
    let (st, j) = post_hook(
        &sandbox_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));

    // 8. Paused trigger -> uniform 401
    p.pause_webhook(&scope_a, created.trigger.id).await.unwrap();
    let (st, j) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!((st, j), (StatusCode::UNAUTHORIZED, expected_unauth.clone()));
    p.resume_webhook(&scope_a, created.trigger.id)
        .await
        .unwrap();

    // 9a. Pre-auth oversized body (> 1 MiB MAX_INBOUND_EVENT_PAYLOAD_BYTES) -> 413
    let over_1mib = vec![b'x'; MAX_INBOUND_EVENT_PAYLOAD_BYTES + 64];
    let (st, _) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-over1m"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", "v1,ignored"),
        ],
        over_1mib,
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 9b. Post-signature oversized body (> 256 KiB per-trigger default, < 1 MiB) -> 413
    let over_256k = format!(r#"{{"pad":"{}"}}"#, "z".repeat(270 * 1024)).into_bytes();
    let over_256k_sig = sign_standard_webhook(&secret, "msg-over256k", now_ts, &over_256k);
    let (st, _) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-over256k"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &over_256k_sig),
        ],
        over_256k,
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 10. Signed malformed JSON -> 400
    let malformed = b"{not-valid-json".to_vec();
    let malformed_sig = sign_standard_webhook(&secret, "msg-badjson", now_ts, &malformed);
    let (st, _) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-badjson"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &malformed_sig),
        ],
        malformed,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // Zero deliveries, firings, or runs after all adversarial probes!
    let (delivs, firings, runs): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM workflow_webhook_deliveries WHERE company_id = $1), \
                (SELECT COUNT(*) FROM workflow_external_trigger_firings WHERE company_id = $1), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1)",
    )
    .bind(company_a.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((delivs, firings, runs), (0, 0, 0));

    // 11. Valid signed delivery + duplicate webhook-id -> 202 + idempotent dedup -> 1 admitted run
    let (st1, j1) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body.clone(),
    )
    .await;
    assert_eq!(st1, StatusCode::ACCEPTED);
    assert!(j1.get("duplicate").is_none());

    let (st2, j2) = post_hook(
        &live_router,
        &slug_a,
        &endpoint_a,
        &[
            ("webhook-id", "msg-adv-1"),
            ("webhook-timestamp", &now_ts_str),
            ("webhook-signature", &valid_sig),
        ],
        valid_body,
    )
    .await;
    assert_eq!(st2, StatusCode::ACCEPTED);
    assert_eq!(j2["duplicate"], json!(true));

    let worker = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    assert_eq!(worker.run_once().await.unwrap(), WebhookWorkerTick::Drained);
    assert_eq!(worker.run_once().await.unwrap(), WebhookWorkerTick::Idle);

    let (delivs_after, runs_after): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM workflow_webhook_deliveries WHERE company_id = $1), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1)",
    )
    .bind(company_a.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((delivs_after, runs_after), (1, 1));

    let run_input: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1")
            .bind(company_a.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(run_input["order_id"], json!("ORD-9001"));
    assert_eq!(run_input["amount"], json!(420));
}

// ============================================================================
// 2. E2E change-watcher CRM journey + /ui/work refusal visibility
// ============================================================================
#[tokio::test]
async fn external_triggers_e2e_change_watcher_crm_journey_and_refusal_work_queue() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let owner = seed_user(&p, "crm_owner", "crm-owner@example.test").await;
    let company = CompanyPersistence::create(
        &p,
        owner.id,
        CompanyWrite {
            name: "CRM Journey Corp".into(),
            slug: format!("crm-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk = create_channel(
        &p,
        company.id,
        ChannelWrite {
            name: "Sales Desk".into(),
            slug: "sales-desk".into(),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let root_dept = root_department(&db.pool, company.id).await;

    let initial_deals: Vec<Value> = (1..=10)
        .map(|i| json!({"id": format!("DEAL-{i:02}"), "name": format!("Existing Deal {i}")}))
        .collect();
    let crm = ScriptedCrmServer::start(json!({"results": initial_deals})).await;
    seed_read_only_http_op(
        &db.pool,
        company.id,
        root_dept,
        "hubspot-crm",
        &crm.origin,
        "list_deals",
    )
    .await;

    let version = publish(&p, company.id, owner.id, source(None)).await;
    let binding_id = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
        None,
    )
    .await;
    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(company.id),
        authorized_desk_ids: vec![desk.id],
        allow_company_wide: true,
    };

    let watcher = p
        .create_watcher(
            &scope,
            CreateChangeWatcherInput {
                workflow_binding_id: binding_id,
                slug: TriggerSlug::parse("hubspot-deals-watch").unwrap(),
                source_kind: ChangeWatchSourceKind::HttpOperation,
                connection_slug: TriggerConnectionSlug::parse("hubspot-crm").unwrap(),
                operation_name: TriggerOperationName::parse("list_deals").unwrap(),
                query_template_json: json!({"method": "GET", "path": "/deals"}),
                timezone: ScheduleTimezone::utc(),
                check_interval_seconds: 300,
                diff_mode: ChangeWatchDiffModeKind::ItemCollection,
                diff_config: json!({"items_path": "$.results", "item_id_path": "$.id"}),
                seed_without_firing: true,
                emit_on_no_change: false,
                max_runs_per_poll: 10,
            },
        )
        .await
        .unwrap();

    let fetcher = Arc::new(PostgresChangeWatchFetcher::new(
        p.clone(),
        HttpDestinationPolicy::new([crm.origin.clone()]).unwrap(),
        Arc::new(StubMcpClient),
        Arc::new(UnavailableIntegrations),
    ));
    let worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher,
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let cancel = CancellationToken::new();

    // Poll 1: baseline poll seeds 10 existing items with 0 workflow runs.
    // One watcher claimed per tick (finding 03 #11), so a poll that progressed reports that
    // more may be waiting.
    assert_eq!(
        worker.run_once(&cancel).await.unwrap(),
        ChangeWatchTick::MoreWaiting
    );
    let (seen_1, runs_1): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1)",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((seen_1, runs_1), (10, 0));

    // Poll 2: unchanged 10 deals -> no_change, 0 runs.
    sqlx::query(
        "UPDATE workflow_change_watchers SET next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();
    // One watcher claimed per tick (finding 03 #11), so a poll that progressed reports that
    // more may be waiting.
    assert_eq!(
        worker.run_once(&cancel).await.unwrap(),
        ChangeWatchTick::MoreWaiting
    );
    let runs_2: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(runs_2, 0);

    // Poll 3: add 1 net-new deal (DEAL-11) -> admits exact 1 deterministic run with ONLY DEAL-11.
    let mut updated_deals: Vec<Value> = (1..=10)
        .map(|i| json!({"id": format!("DEAL-{i:02}"), "name": format!("Existing Deal {i}")}))
        .collect();
    updated_deals.push(json!({"id": "DEAL-11", "name": "Net New Enterprise Deal"}));
    crm.set_body(json!({"results": updated_deals}));
    sqlx::query(
        "UPDATE workflow_change_watchers SET next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();
    // One watcher claimed per tick (finding 03 #11), so a poll that progressed reports that
    // more may be waiting.
    assert_eq!(
        worker.run_once(&cancel).await.unwrap(),
        ChangeWatchTick::MoreWaiting
    );

    let runs_3: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(runs_3, 1);

    let run_input: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let added = run_input["added"].as_array().expect("added array");
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["item_key"], json!("DEAL-11"));
    assert_eq!(run_input["updated"], json!([]));
    assert_eq!(run_input["removed"], json!([]));
    let serialized = serde_json::to_string(&run_input).unwrap();
    for i in 1..=10 {
        assert!(!serialized.contains(&format!("DEAL-{i:02}")));
    }

    let deal11_status: String = sqlx::query_scalar(
        "SELECT status FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2 AND item_key = 'DEAL-11'",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(deal11_status, "reported");

    // Poll 4: same 11 deals -> no_change, 0 additional runs.
    sqlx::query(
        "UPDATE workflow_change_watchers SET next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();
    // One watcher claimed per tick (finding 03 #11), so a poll that progressed reports that
    // more may be waiting.
    assert_eq!(
        worker.run_once(&cancel).await.unwrap(),
        ChangeWatchTick::MoreWaiting
    );
    let runs_4: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(runs_4, 1);
    assert_eq!(crm.hits(), 4);

    // ET-P04-B1-R1-S3: a refused watcher poll surfaces in /ui/work team_work BindingRefusal.
    sqlx::query(
        "INSERT INTO workflow_change_watch_polls \
         (id, company_id, watcher_id, outcome, items_fetched, added_count, updated_count, \
          removed_count, runs_admitted, refusal_code) \
         VALUES ($1, $2, $3, 'refused', 11, 1, 0, 0, 0, 'budget.unit_exhausted')",
    )
    .bind(Uuid::new_v4())
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();

    let owner_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company.id)
            .bind(owner.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let work_page = p
        .list_attention(AttentionQuery {
            company_id: company.id,
            principal_id: PrincipalId::new(owner_principal),
            visible_channel_ids: &[desk.id],
            manager: true,
            company_items: true,
            direct_items: true,
            view: AttentionView::TeamWork,
            cursor: None,
            limit: 50,
        })
        .await
        .unwrap();
    let refusal = work_page
        .items
        .iter()
        .find(|i| {
            i.source_kind == AttentionSourceKind::BindingRefusal
                && i.source_id == binding_id.as_uuid()
        })
        .expect("refused change-watch poll must surface in /ui/work BindingRefusal");
    assert!(refusal.next_action.contains("budget.unit_exhausted"));
}

// ============================================================================
// 3. Competing-claimants concurrency & zero-drop live secret rotation
// ============================================================================
#[tokio::test]
async fn external_triggers_e2e_competing_claimants_and_live_secret_rotation() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let owner = seed_user(&p, "conc_owner", "conc-owner@example.test").await;
    let company = CompanyPersistence::create(
        &p,
        owner.id,
        CompanyWrite {
            name: "Concurrency Corp".into(),
            slug: format!("conc-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk = create_channel(
        &p,
        company.id,
        ChannelWrite {
            name: "Conc Desk".into(),
            slug: "conc-desk".into(),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let root_dept = root_department(&db.pool, company.id).await;
    let version = publish(&p, company.id, owner.id, source(None)).await;
    let binding_id = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
        None,
    )
    .await;
    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(company.id),
        authorized_desk_ids: vec![desk.id],
        allow_company_wide: true,
    };

    // 3A. 8 concurrent duplicate webhook deliveries + 2 competing WebhookTriggerWorkers -> 1 run.
    let wh = p
        .create_webhook(
            &scope,
            CreateWebhookTriggerInput {
                workflow_binding_id: binding_id,
                slug: TriggerSlug::parse("burst-hook").unwrap(),
                verifier_kind: WebhookVerifierKind::StandardWebhooksV1,
                verifier_config: json!({}),
                filter_rules: json!([]),
                input_projection: json!({"deal": "$.deal"}),
                idempotency_key_path: Some("$.id".into()),
                max_runs_per_minute: 600,
            },
        )
        .await
        .unwrap();
    let secret_v1 = wh
        .plaintext_secret
        .as_ref()
        .expect("minted")
        .expose_secret()
        .to_owned();
    let c_slug = company_slug(&db.pool, company.id).await;
    let ep = wh.trigger.endpoint_key.clone();
    let wakeups = Arc::new(Notify::new());
    let router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::clone(&wakeups),
    )));

    let now_ts = Utc::now().timestamp();
    let ts_str = now_ts.to_string();
    let dup_body = br#"{"id":"dup-race-1","deal":"ACME-1"}"#.to_vec();
    let dup_sig = sign_standard_webhook(&secret_v1, "msg-dup-race", now_ts, &dup_body);

    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let r = router.clone();
        let b = Arc::clone(&barrier);
        let cs = c_slug.clone();
        let e = ep.clone();
        let ts = ts_str.clone();
        let sig = dup_sig.clone();
        let body = dup_body.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            post_hook(
                &r,
                &cs,
                &e,
                &[
                    ("webhook-id", "msg-dup-race"),
                    ("webhook-timestamp", &ts),
                    ("webhook-signature", &sig),
                ],
                body,
            )
            .await
        }));
    }
    for h in handles {
        let (st, _) = h.await.unwrap();
        assert_eq!(st, StatusCode::ACCEPTED);
    }

    let deliv_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_deliveries WHERE company_id = $1 AND trigger_id = $2",
    )
    .bind(company.id)
    .bind(wh.trigger.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(deliv_count, 1);

    let w_barrier = Arc::new(Barrier::new(2));
    let w1 = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let w2 = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let b1 = Arc::clone(&w_barrier);
    let b2 = Arc::clone(&w_barrier);
    let (r1, r2) = tokio::join!(
        async move {
            b1.wait().await;
            w1.run_once().await.unwrap()
        },
        async move {
            b2.wait().await;
            w2.run_once().await.unwrap()
        }
    );
    let processed_workers = [r1, r2]
        .iter()
        .filter(|t| !matches!(t, WebhookWorkerTick::Idle))
        .count();
    assert_eq!(processed_workers, 1);

    let runs_after_wh: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(runs_after_wh, 1);

    // 3B. Concurrent secret rotation (1h grace) + active ingress -> 0 dropped valid requests.
    let rot_barrier = Arc::new(Barrier::new(2));
    let p_rot = p.clone();
    let wh_id = wh.trigger.id;
    let cid = CompanyId::new(company.id);
    let rb1 = Arc::clone(&rot_barrier);
    let rot_task = tokio::spawn(async move {
        rb1.wait().await;
        <PostgresPersistence as WebhookSecretManager>::mint_or_rotate_secret(
            &p_rot,
            cid,
            wh_id,
            Duration::from_secs(3600),
        )
        .await
        .unwrap()
    });
    let r_old = router.clone();
    let cs_old = c_slug.clone();
    let ep_old = ep.clone();
    let sec_old = secret_v1.clone();
    let rb2 = Arc::clone(&rot_barrier);
    let old_burst_task = tokio::spawn(async move {
        rb2.wait().await;
        for i in 0..10 {
            let msg_id = format!("msg-rot-old-{i}");
            let body = format!(r#"{{"id":"rot-old-{i}","deal":"D-{i}"}}"#).into_bytes();
            let ts = Utc::now().timestamp();
            let ts_s = ts.to_string();
            let sig = sign_standard_webhook(&sec_old, &msg_id, ts, &body);
            let (st, _) = post_hook(
                &r_old,
                &cs_old,
                &ep_old,
                &[
                    ("webhook-id", &msg_id),
                    ("webhook-timestamp", &ts_s),
                    ("webhook-signature", &sig),
                ],
                body,
            )
            .await;
            assert_eq!(
                st,
                StatusCode::ACCEPTED,
                "old secret dropped during rotation"
            );
        }
    });
    let secret_v2 = rot_task.await.unwrap().expose_secret().to_owned();
    old_burst_task.await.unwrap();

    // Both old (secondary) and new (primary) succeed; unrelated secret fails 401.
    for (idx, sec) in [&secret_v1, &secret_v2].into_iter().enumerate() {
        let msg_id = format!("msg-post-rot-{idx}");
        let body = format!(r#"{{"id":"post-rot-{idx}","deal":"P-{idx}"}}"#).into_bytes();
        let ts = Utc::now().timestamp();
        let ts_s = ts.to_string();
        let sig = sign_standard_webhook(sec, &msg_id, ts, &body);
        let (st, _) = post_hook(
            &router,
            &c_slug,
            &ep,
            &[
                ("webhook-id", &msg_id),
                ("webhook-timestamp", &ts_s),
                ("webhook-signature", &sig),
            ],
            body,
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    let bad_body = br#"{"id":"post-rot-bad","deal":"BAD"}"#.to_vec();
    let ts = Utc::now().timestamp();
    let ts_s = ts.to_string();
    let bad_sig = sign_standard_webhook(
        "whsec_completelywrongsecret00000000",
        "msg-bad",
        ts,
        &bad_body,
    );
    let (st_bad, _) = post_hook(
        &router,
        &c_slug,
        &ep,
        &[
            ("webhook-id", "msg-bad"),
            ("webhook-timestamp", &ts_s),
            ("webhook-signature", &bad_sig),
        ],
        bad_body,
    )
    .await;
    assert_eq!(st_bad, StatusCode::UNAUTHORIZED);

    // 3C. 2 competing ChangeWatchWorkers racing on the same due watcher -> 1 HTTP fetch & 1 run.
    let crm = ScriptedCrmServer::start(json!({
        "results": [{"id": "RACE-1", "name": "Contended Deal"}]
    }))
    .await;
    crm.set_delay_ms(40);
    seed_read_only_http_op(
        &db.pool,
        company.id,
        root_dept,
        "race-crm",
        &crm.origin,
        "list_deals",
    )
    .await;
    let watcher = p
        .create_watcher(
            &scope,
            CreateChangeWatcherInput {
                workflow_binding_id: binding_id,
                slug: TriggerSlug::parse("race-watcher").unwrap(),
                source_kind: ChangeWatchSourceKind::HttpOperation,
                connection_slug: TriggerConnectionSlug::parse("race-crm").unwrap(),
                operation_name: TriggerOperationName::parse("list_deals").unwrap(),
                query_template_json: json!({"method": "GET", "path": "/deals"}),
                timezone: ScheduleTimezone::utc(),
                check_interval_seconds: 300,
                diff_mode: ChangeWatchDiffModeKind::ItemCollection,
                diff_config: json!({"items_path": "$.results", "item_id_path": "$.id"}),
                seed_without_firing: false,
                emit_on_no_change: false,
                max_runs_per_poll: 10,
            },
        )
        .await
        .unwrap();

    let fetcher = Arc::new(PostgresChangeWatchFetcher::new(
        p.clone(),
        HttpDestinationPolicy::new([crm.origin.clone()]).unwrap(),
        Arc::new(StubMcpClient),
        Arc::new(UnavailableIntegrations),
    ));
    let cw1 = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        Arc::clone(&fetcher),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let cw2 = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        fetcher,
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let cancel = CancellationToken::new();
    let cw_barrier = Arc::new(Barrier::new(2));
    let cb1 = Arc::clone(&cw_barrier);
    let cb2 = Arc::clone(&cw_barrier);
    let c1 = cancel.clone();
    let c2 = cancel.clone();
    let (t1, t2) = tokio::join!(
        async move {
            cb1.wait().await;
            cw1.run_once(&c1).await.unwrap()
        },
        async move {
            cb2.wait().await;
            cw2.run_once(&c2).await.unwrap()
        }
    );
    let cw_processed = [t1, t2]
        .iter()
        .filter(|t| !matches!(t, ChangeWatchTick::Idle))
        .count();
    assert_eq!(cw_processed, 1);
    assert_eq!(
        crm.hits(),
        1,
        "competing watch workers must issue exact 1 fetch"
    );

    let (seen_cnt, cw_runs): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1) - $3",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .bind(runs_after_wh)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((seen_cnt, cw_runs), (1, 1));
}

// ============================================================================
// 4. Blueprint portability, sandbox wall, and extended cross-unit RBAC
// ============================================================================
#[tokio::test]
async fn external_triggers_e2e_blueprint_portability_sandbox_wall_and_cross_unit_rbac() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let owner_a = seed_user(&p, "bp_owner_a", "bp-a@example.test").await;
    let owner_b = seed_user(&p, "bp_owner_b", "bp-b@example.test").await;
    let company_a = CompanyPersistence::create(
        &p,
        owner_a.id,
        CompanyWrite {
            name: "Blueprint Src".into(),
            slug: format!("bp-src-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let company_b = CompanyPersistence::create(
        &p,
        owner_b.id,
        CompanyWrite {
            name: "Blueprint Dst".into(),
            slug: format!("bp-dst-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let dept_uc = DepartmentUseCases::new(
        Arc::new(p.clone()),
        Arc::new(PostgresDepartments::new(
            p.clone(),
            provisioning_templates(),
        )),
    );
    let root_b = root_department(&db.pool, company_b.id).await;
    let unit_a = dept_uc
        .create_department(
            owner_a.id,
            company_a.id,
            DepartmentWrite {
                name: "Ops A".into(),
                slug: "ops-a".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let unit_b = dept_uc
        .create_department(
            owner_b.id,
            company_b.id,
            DepartmentWrite {
                name: "Ops B".into(),
                slug: "ops-b".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();

    // Seed source department A via Blueprint apply (portable procedure + desk + webhook + watcher).
    let proc_id = Uuid::new_v4();
    let bp_uc = make_blueprints(&p);
    let proc_source = source(None)
        .lines()
        .map(|l| format!("        {l}\n"))
        .collect::<String>();
    let proc_yaml = format!(
        concat!(
            "format_version: 1\n",
            "unit:\n",
            "  slug: ops-a\n",
            "  procedures:\n",
            "    - id: {proc_id}\n",
            "      title: Trigger Portability Proc\n",
            "      source: |\n",
            "{proc_source}",
            "  desks:\n",
            "    - slug: ops-desk\n",
            "      name: Ops Desk\n",
            "      bindings:\n",
            "        - procedure: {{id: {proc_id}}}\n",
            "          webhooks:\n",
            "            - slug: stripe-deals\n",
            "              verifier: stripe_v1\n",
            "              filter_rules:\n",
            "                - {{path: $.type, op: eq, value: deal.closed}}\n",
            "              input_mapping:\n",
            "                deal_id: $.data.id\n",
            "              max_runs_per_minute: 30\n",
            "          watchers:\n",
            "            - slug: crm-watcher\n",
            "              source_kind: http_operation\n",
            "              connection_slug: crm-api\n",
            "              operation_name: list_deals\n",
            "              timezone: UTC\n",
            "              check_interval_seconds: 600\n",
            "              diff_mode: item_collection\n",
            "              diff_config:\n",
            "                items_path: $.results\n",
            "                item_id_path: $.id\n",
            "              seed_without_firing: true\n",
            "              max_runs_per_poll: 5\n"
        ),
        proc_id = proc_id,
        proc_source = proc_source
    );

    // The watcher starts enabled, so the apply requires its read-only operation (finding 03 #10).
    let root_a = root_department(&db.pool, company_a.id).await;
    seed_read_only_http_op(
        &db.pool,
        company_a.id,
        root_a,
        "crm-api",
        "https://crm-a.example.test",
        "list_deals",
    )
    .await;
    let prev_a = bp_uc
        .preview(
            owner_a.id,
            company_a.id,
            unit_a.id,
            proc_yaml.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(prev_a.refusals, Vec::new());
    bp_uc
        .apply(
            owner_a.id,
            company_a.id,
            unit_a.id,
            proc_yaml.as_bytes(),
            Encoding::Yaml,
            prev_a.plan_digest.unwrap(),
            "seed-src-triggers".into(),
        )
        .await
        .unwrap()
        .unwrap();

    // Provision live encrypted primary + secondary secrets on Company A's webhook.
    let (wh_a_id, ep_a): (Uuid, String) = sqlx::query_as(
        "SELECT id, endpoint_key FROM workflow_webhook_triggers \
         WHERE company_id = $1 AND slug = 'stripe-deals'",
    )
    .bind(company_a.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    // Stripe issues its signing secrets, so they are set rather than minted (finding 03 #4); the
    // second is set with a grace window, keeping the first as the secondary.
    let sec_a_old = "whsec_e2eOldStripeSecret0123456789".to_owned();
    let sec_a_new = "whsec_e2eNewStripeSecret0123456789".to_owned();
    for (secret, grace) in [(&sec_a_old, 0), (&sec_a_new, 3600)] {
        <PostgresPersistence as WebhookSecretManager>::import_secret(
            &p,
            CompanyId::new(company_a.id),
            WebhookTriggerId::new(wh_a_id),
            secrecy::SecretString::from(secret.clone()),
            Duration::from_secs(grace),
        )
        .await
        .unwrap();
    }

    // Export Company A unit -> ZERO secret material or endpoint_key in exported YAML!
    let exported_bytes = bp_uc
        .export_unit(owner_a.id, company_a.id, unit_a.id, Encoding::Yaml)
        .await
        .unwrap();
    let exported_yaml = String::from_utf8(exported_bytes.clone()).unwrap();
    for expected in [
        "stripe-deals",
        "stripe_v1",
        "crm-watcher",
        "list_deals",
        "item_collection",
        "check_interval_seconds: 600",
    ] {
        assert!(
            exported_yaml.contains(expected),
            "missing {expected} in exported blueprint:\n{exported_yaml}"
        );
    }
    for forbidden in ["enc:v2:", &sec_a_old, &sec_a_new, &ep_a] {
        assert!(
            !exported_yaml.contains(forbidden),
            "exported blueprint leaked forbidden secret material ({forbidden})"
        );
    }

    // Remap company-specific `run_as` person address for Company B, then apply exported Blueprint!
    let addr_a: String = sqlx::query_scalar(
        "SELECT a.slug::text FROM addresses a \
         JOIN principals pr ON pr.company_id = a.company_id AND pr.id = a.principal_id \
         WHERE a.company_id = $1 AND pr.user_id = $2",
    )
    .bind(company_a.id)
    .bind(owner_a.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let addr_b: String = sqlx::query_scalar(
        "SELECT a.slug::text FROM addresses a \
         JOIN principals pr ON pr.company_id = a.company_id AND pr.id = a.principal_id \
         WHERE a.company_id = $1 AND pr.user_id = $2",
    )
    .bind(company_b.id)
    .bind(owner_b.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let ported_yaml = exported_yaml.replace(&addr_a, &addr_b);

    // Company B's operation exists before the import, as company A's did (finding 03 #10).
    let crm_b = ScriptedCrmServer::start(json!({"results": [{"id": "SB-1"}]})).await;
    seed_read_only_http_op(
        &db.pool,
        company_b.id,
        root_b,
        "crm-api",
        &crm_b.origin,
        "list_deals",
    )
    .await;

    let prev_b = bp_uc
        .preview(
            owner_b.id,
            company_b.id,
            unit_b.id,
            ported_yaml.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(prev_b.refusals, Vec::new());
    bp_uc
        .apply(
            owner_b.id,
            company_b.id,
            unit_b.id,
            ported_yaml.as_bytes(),
            Encoding::Yaml,
            prev_b.plan_digest.unwrap(),
            "apply-dst-triggers".into(),
        )
        .await
        .unwrap()
        .unwrap();

    let desk_b_id: Uuid =
        sqlx::query_scalar("SELECT id FROM channels WHERE company_id = $1 AND name = 'Ops Desk'")
            .bind(company_b.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let scope_b = TriggerAuthoringScope {
        company_id: CompanyId::new(company_b.id),
        authorized_desk_ids: vec![desk_b_id],
        allow_company_wide: true,
    };
    let webhooks_b = p.list_webhooks(&scope_b).await.unwrap();
    assert_eq!(webhooks_b.len(), 1);
    let wh_b = &webhooks_b[0];
    assert_eq!(wh_b.status, ExternalTriggerStatus::Paused);
    assert!(!wh_b.has_primary_secret);

    // Imported secretless webhook refuses activation and rejects ingress with uniform 401.
    assert!(p.resume_webhook(&scope_b, wh_b.id).await.is_err());
    let slug_b = company_slug(&db.pool, company_b.id).await;
    let wakeups = Arc::new(Notify::new());
    let live_router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::clone(&wakeups),
    )));
    let body_b = br#"{"type":"deal.closed","data":{"id":"D-BP-1"}}"#.to_vec();
    let ts_b = Utc::now().timestamp();
    let (st_uninit, j_uninit) = post_hook(
        &live_router,
        &slug_b,
        &wh_b.endpoint_key,
        &[(
            "stripe-signature",
            &sign_stripe_webhook(&sec_a_new, ts_b, &body_b),
        )],
        body_b.clone(),
    )
    .await;
    assert_eq!(st_uninit, StatusCode::UNAUTHORIZED);
    assert_eq!(
        j_uninit,
        json!({"accepted": false, "error": "Webhook verification failed"})
    );

    // Set Stripe's secret & activate in Company B -> now accepts signed Stripe webhook! A Stripe
    // secret is issued by Stripe, so rotating (minting) is refused (finding 03 #4).
    assert!(matches!(
        ExternalTriggersAdminStore::rotate_webhook_secret(
            &p,
            &scope_b,
            wh_b.id,
            Duration::from_secs(0),
        )
        .await,
        Err(AppError::BadRequest(_))
    ));
    let stripe_b = "whsec_CompanyBStripeSecret0123456789";
    ExternalTriggersAdminStore::import_webhook_secret(
        &p,
        &scope_b,
        wh_b.id,
        secrecy::SecretString::from(stripe_b.to_owned()),
        Duration::from_secs(0),
    )
    .await
    .unwrap();
    let active_b = p.resume_webhook(&scope_b, wh_b.id).await.unwrap();
    assert_eq!(active_b.status, ExternalTriggerStatus::Active);
    let sig_b = sign_stripe_webhook(stripe_b, ts_b, &body_b);
    let (st_ok, _) = post_hook(
        &live_router,
        &slug_b,
        &wh_b.endpoint_key,
        &[("stripe-signature", &sig_b)],
        body_b.clone(),
    )
    .await;
    assert_eq!(st_ok, StatusCode::ACCEPTED);

    // Sandbox wall: blocks both inbound webhooks (401) and live ChangeWatchWorker + dry-run (0 HTTP).
    let sandbox_router = standalone_router(Arc::new(
        WebhookIngressService::new(p.clone(), Arc::clone(&wakeups)).with_policy(DenySandboxPolicy),
    ));
    let (st_sb, _) = post_hook(
        &sandbox_router,
        &slug_b,
        &wh_b.endpoint_key,
        &[("stripe-signature", &sig_b)],
        body_b,
    )
    .await;
    assert_eq!(st_sb, StatusCode::UNAUTHORIZED);

    let watchers_b = p.list_watchers(&scope_b).await.unwrap();
    assert_eq!(watchers_b.len(), 1);
    let watcher_b = &watchers_b[0];
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET query_template_json = $3, next_check_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company_b.id)
    .bind(watcher_b.id.as_uuid())
    .bind(json!({"method": "GET", "path": "/deals"}))
    .execute(&db.pool)
    .await
    .unwrap();

    let sandbox_fetcher = Arc::new(
        PostgresChangeWatchFetcher::new(
            p.clone(),
            HttpDestinationPolicy::new([crm_b.origin.clone()]).unwrap(),
            Arc::new(StubMcpClient),
            Arc::new(UnavailableIntegrations),
        )
        .with_execution_policy(Arc::new(DenySandboxPolicy)),
    );
    let sandbox_worker = ChangeWatchWorker::new(
        Arc::new(p.clone()),
        Arc::clone(&sandbox_fetcher),
        admission(&p),
        p.clone(),
        WorkerId::random(),
        Duration::from_secs(1),
    )
    .with_policy(DenySandboxPolicy);
    let cancel = CancellationToken::new();
    let _ = sandbox_worker.run_once(&cancel).await.unwrap();
    let dry_err =
        dry_run_watcher_with_fetcher(&p, &sandbox_fetcher, &scope_b, watcher_b.id, &cancel)
            .await
            .unwrap_err();
    assert!(dry_err.to_string().contains("sandbox"));
    assert_eq!(
        crm_b.hits(),
        0,
        "sandbox company must make 0 live HTTP calls across worker poll and dry run"
    );

    // ET-P04-B1-R1-S3: Cross-unit RBAC — Unit A manager gets 404 on Unit B watcher routes
    // (GET, DELETE, toggle, dry-run, items/reset-skipped) and webhook toggle/dry-run.
    let mgr_a = seed_user(&p, "mgr_a", "mgr-a@example.test").await;
    insert_root_member(
        &db.pool,
        CompanyId::new(company_b.id),
        mgr_a.id,
        CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;
    let mgr_a_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company_b.id)
    .bind(mgr_a.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let _dept_a = dept_uc
        .create_department(
            owner_b.id,
            company_b.id,
            DepartmentWrite {
                name: "Unit A".into(),
                slug: "unit-a".into(),
                ..Default::default()
            },
            Some(PrincipalId::new(mgr_a_principal)),
        )
        .await
        .unwrap();

    let (ui_app, sessions) = build_ui_triggers_app(&p);
    let mgr_a_cookie = sessions.cookie(&mgr_a).await.unwrap().value().to_owned();
    let origin = Some("http://localhost:3000");

    let cross_unit_calls = [
        (
            "GET",
            format!(
                "/ui/triggers/watchers/{}?company_id={}",
                watcher_b.id.as_uuid(),
                company_b.id
            ),
            "",
        ),
        (
            "POST",
            format!(
                "/ui/triggers/watchers/{}/toggle?company_id={}",
                watcher_b.id.as_uuid(),
                company_b.id
            ),
            "action=pause",
        ),
        (
            "POST",
            format!(
                "/ui/triggers/watchers/{}/dry-run?company_id={}",
                watcher_b.id.as_uuid(),
                company_b.id
            ),
            "",
        ),
        (
            "POST",
            format!(
                "/ui/triggers/watchers/{}/items/reset-skipped?company_id={}",
                watcher_b.id.as_uuid(),
                company_b.id
            ),
            "",
        ),
        (
            "DELETE",
            format!(
                "/ui/triggers/watchers/{}?company_id={}",
                watcher_b.id.as_uuid(),
                company_b.id
            ),
            "",
        ),
        (
            "POST",
            format!(
                "/ui/triggers/webhooks/{}/toggle?company_id={}",
                wh_b.id.as_uuid(),
                company_b.id
            ),
            "action=pause",
        ),
        (
            "POST",
            format!(
                "/ui/triggers/webhooks/{}/dry-run?company_id={}",
                wh_b.id.as_uuid(),
                company_b.id
            ),
            "sample_payload=%7B%7D",
        ),
    ];

    for (method, uri, body) in cross_unit_calls {
        let resp = ui_app
            .clone()
            .oneshot(ui_req(method, &uri, &mgr_a_cookie, body, origin))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "Unit A manager must receive 404 on Unit B {method} {uri}"
        );
    }
}
