//! Database-backed Phase 02 tests (`plan/.archive/07-external-event-triggers/02-signed-inbound-webhook-endpoints.md`):
//! - `webhook_trigger_ingress_*`: fail-closed `POST /hooks/{company_slug}/{endpoint_key}`,
//!   zero-disclosure `401` across unknown/cross-company/paused/sandbox/bad-sig/stale-ts,
//!   oversized `413`, pre-JSON-parse ingress rate limiting `429`, malformed JSON `400`,
//!   dual-secret rotation (`grace > 0` & `grace == 0` immediate revocation) + KEK v1->v2 rewrap,
//!   and idempotent duplicate `202 Accepted`.
//! - `webhook_trigger_worker_*`: Rust/SQL `valid_webhook_delivery_ignore_reason` parity,
//!   deterministic filter non-match `ignored(filter_not_matched)` at $0 LLM cost, payload
//!   projection + atomic `completed(admitted_run_id)`, expired `ExecutionLease` `LeaseLost`
//!   fencing + lease reaping, column-targeted `ON DELETE SET NULL (admitted_run_id)`, and
//!   competing two-worker concurrent Stripe + GitHub burst admission.

use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use chrono::Utc;
use ring::hmac;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use tokio::sync::Notify;
use tower::ServiceExt;

use super::*;
use crate::adapters::http::routes::webhooks::triggers::standalone_router;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::webhooks::ingress::WebhookIngressService;
use crate::adapters::webhooks::rate_limit::WebhookIngressRateLimiter;
use crate::application::ports::channel::ChannelWrite;
use crate::application::transport::WorkerId;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest,
    TriggerAdmissionService, WebhookDeliveryFence,
};
use crate::application::workflow::webhook_trigger::{WebhookDeliveryQueue, WebhookSecretManager};
use crate::application::workflow::webhook_trigger_worker::{
    WebhookTriggerWorker, WebhookWorkerTick,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    CompanyId, TriggerRefusalReason, WebhookTriggerId, WorkflowTriggerKind,
};

pub(super) type Admission = WorkflowService<
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    LifecycleAuthorizer<PostgresPersistence, PostgresPersistence, PostgresPersistence>,
>;

pub(super) fn admission(p: &PostgresPersistence) -> Admission {
    WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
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

pub(super) fn hmac_sha256_hex(secret: &str, data: &[u8]) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    hex_encode(hmac::sign(&key, data).as_ref())
}

pub(super) async fn channel(fixture: &Fixture, slug: &str) -> Uuid {
    crate::adapters::persistence::test_support::create_channel(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        ChannelWrite {
            name: slug.to_string(),
            slug: slug.to_string(),
            enabled: false,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap()
    .id
}

pub(super) async fn company_slug(pool: &sqlx::PgPool, company: Uuid) -> String {
    sqlx::query_scalar("SELECT slug FROM companies WHERE id = $1")
        .bind(company)
        .fetch_one(pool)
        .await
        .unwrap()
}

pub(super) struct SeedTriggerSpec<'a> {
    pub(super) company: Uuid,
    pub(super) desk: Option<Uuid>,
    pub(super) binding: Uuid,
    pub(super) slug: &'a str,
    pub(super) verifier_kind: &'a str,
    pub(super) filter_rules: Value,
    pub(super) input_mapping: Value,
    pub(super) idempotency_key_path: Option<&'a str>,
    pub(super) max_payload_bytes: i32,
}

pub(super) async fn seed_trigger_row(
    pool: &sqlx::PgPool,
    spec: SeedTriggerSpec<'_>,
) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let endpoint_key = format!("whk_{}_{}", id.simple(), "0123456789");
    sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          filter_rules, input_mapping, idempotency_key_path, max_payload_bytes, status, max_runs_per_minute) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'paused', 60)",
    )
    .bind(id)
    .bind(spec.company)
    .bind(spec.desk)
    .bind(spec.binding)
    .bind(spec.slug)
    .bind(&endpoint_key)
    .bind(spec.verifier_kind)
    .bind(spec.filter_rules)
    .bind(spec.input_mapping)
    .bind(spec.idempotency_key_path)
    .bind(spec.max_payload_bytes)
    .execute(pool)
    .await
    .unwrap();
    (id, endpoint_key)
}

/// Sets a fresh Stripe-shaped signing secret, as an operator pastes the one Stripe issues:
/// Stripe secrets are set, never minted (finding 03 #4).
pub(super) async fn set_provider_secret(
    p: &PostgresPersistence,
    company: CompanyId,
    trigger: Uuid,
    grace: Duration,
) -> secrecy::SecretString {
    let secret = format!("whsec_{}", Uuid::new_v4().simple());
    p.import_secret(
        company,
        WebhookTriggerId::new(trigger),
        secrecy::SecretString::from(secret.clone()),
        grace,
    )
    .await
    .expect("set the provider's signing secret");
    secrecy::SecretString::from(secret)
}

pub(super) async fn activate_trigger(pool: &sqlx::PgPool, company: Uuid, id: Uuid) {
    sqlx::query(
        "UPDATE workflow_webhook_triggers SET status = 'active' WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

pub(super) async fn delivery_count(pool: &sqlx::PgPool, company: Uuid, trigger_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_deliveries WHERE company_id = $1 AND trigger_id = $2",
    )
    .bind(company)
    .bind(trigger_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

struct DenyAllSandboxPolicy;

#[async_trait]
impl CompanyExecutionPolicy for DenyAllSandboxPolicy {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(false)
    }
}

pub(super) async fn post_hook(
    router: &axum::Router,
    slug: &str,
    endpoint_key: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/hooks/{slug}/{endpoint_key}"))
        .header("content-type", "application/json");
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Body::from(body)).unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    (status, json)
}

#[tokio::test]
async fn webhook_trigger_ingress_fail_closed_dual_secret_rotation_kek_rewrap_rate_limit_and_dedup()
{
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p_v1 = PostgresPersistence::with_credential_cipher(
        pool.clone(),
        CredentialCipher::for_test_with_keys(&[(1, [11u8; 32])], 1),
    );

    let desk = channel(&fixture, "wh-ingress").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;

    let slug = company_slug(&pool, fixture.target.company.as_uuid()).await;
    let (stripe_id, stripe_key) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "stripe-hook",
            verifier_kind: "stripe_v1",
            filter_rules: json!([]),
            input_mapping: json!({}),
            idempotency_key_path: Some("$.id"),
            max_payload_bytes: 2048,
        },
    )
    .await;

    // Mint initial secret under KEK v1 while still paused.
    let secret1 = set_provider_secret(
        &p_v1,
        fixture.target.company,
        stripe_id,
        Duration::from_secs(3600),
    )
    .await;

    let router_v1 = standalone_router(Arc::new(WebhookIngressService::new(
        p_v1.clone(),
        Arc::new(Notify::new()),
    )));

    let now_ts = Utc::now().timestamp();
    let body = br#"{"id":"evt_stripe_1","type":"invoice.paid"}"#;
    let sig1 = hmac_sha256_hex(
        secret1.expose_secret(),
        format!("{now_ts}.{}", std::str::from_utf8(body).unwrap()).as_bytes(),
    );
    let stripe_hdr1 = format!("t={now_ts},v1={sig1}");

    // 1. Paused trigger -> uniform 401 zero-disclosure, 0 rows written.
    let (st_paused, body_paused) = post_hook(
        &router_v1,
        &slug,
        &stripe_key,
        &[("stripe-signature", &stripe_hdr1)],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_paused, StatusCode::UNAUTHORIZED);
    assert_eq!(body_paused["error"], "Webhook verification failed");

    // 2. Unknown endpoint key -> identical uniform 401 body.
    let (st_unknown, body_unknown) = post_hook(
        &router_v1,
        &slug,
        "whk_unknown_endpoint_key_0123456789abcdef",
        &[("stripe-signature", &stripe_hdr1)],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_unknown, StatusCode::UNAUTHORIZED);
    assert_eq!(body_unknown, body_paused);

    // 3. Cross-company slug swap -> identical uniform 401 body.
    activate_trigger(&pool, fixture.target.company.as_uuid(), stripe_id).await;
    let (st_cross, body_cross) = post_hook(
        &router_v1,
        "other-nonexistent-company",
        &stripe_key,
        &[("stripe-signature", &stripe_hdr1)],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_cross, StatusCode::UNAUTHORIZED);
    assert_eq!(body_cross, body_paused);

    // 4. Sandbox policy block -> identical uniform 401 body, 0 rows written.
    let sandbox_router = standalone_router(Arc::new(
        WebhookIngressService::new(p_v1.clone(), Arc::new(Notify::new()))
            .with_policy(DenyAllSandboxPolicy),
    ));
    let (st_sandbox, body_sandbox) = post_hook(
        &sandbox_router,
        &slug,
        &stripe_key,
        &[("stripe-signature", &stripe_hdr1)],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_sandbox, StatusCode::UNAUTHORIZED);
    assert_eq!(body_sandbox, body_paused);

    // 5. Invalid signature & stale timestamp (>5 min) -> uniform 401, 0 rows written.
    let (st_bad_sig, _) = post_hook(
        &router_v1,
        &slug,
        &stripe_key,
        &[(
            "stripe-signature",
            &format!("t={now_ts},v1={}", "0".repeat(64)),
        )],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_bad_sig, StatusCode::UNAUTHORIZED);

    let stale_ts = now_ts - 600;
    let stale_sig = hmac_sha256_hex(
        secret1.expose_secret(),
        format!("{stale_ts}.{}", std::str::from_utf8(body).unwrap()).as_bytes(),
    );
    let (st_stale, _) = post_hook(
        &router_v1,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={stale_ts},v1={stale_sig}"))],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_stale, StatusCode::UNAUTHORIZED);

    // 6. Oversized payload (> max_payload_bytes = 2048) -> 413 Payload Too Large, 0 rows written.
    let big_body = format!(r#"{{"id":"evt_big","pad":"{}"}}"#, "x".repeat(2500));
    let big_sig = hmac_sha256_hex(
        secret1.expose_secret(),
        format!("{now_ts}.{big_body}").as_bytes(),
    );
    let (st_big, _) = post_hook(
        &router_v1,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={now_ts},v1={big_sig}"))],
        big_body.into_bytes(),
    )
    .await;
    assert_eq!(st_big, StatusCode::PAYLOAD_TOO_LARGE);

    // 7. Malformed JSON with valid signature -> 400 Bad Request, 0 rows written.
    let bad_json = b"{invalid-json";
    let bad_json_sig = hmac_sha256_hex(
        secret1.expose_secret(),
        format!("{now_ts}.{}", std::str::from_utf8(bad_json).unwrap()).as_bytes(),
    );
    let (st_bad_json, _) = post_hook(
        &router_v1,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={now_ts},v1={bad_json_sig}"))],
        bad_json.to_vec(),
    )
    .await;
    assert_eq!(st_bad_json, StatusCode::BAD_REQUEST);
    assert_eq!(
        delivery_count(&pool, fixture.target.company.as_uuid(), stripe_id).await,
        0
    );

    // 8. Dual-secret rotation with grace_window = 3600s -> BOTH secret2 (primary) and secret1 (secondary) verify!
    let secret2 = set_provider_secret(
        &p_v1,
        fixture.target.company,
        stripe_id,
        Duration::from_secs(3600),
    )
    .await;
    assert_ne!(secret1.expose_secret(), secret2.expose_secret());

    // 9. KEK rotation v1 -> v2 rewraps BOTH primary and secondary envelopes without losing access!
    let p_v2 = PostgresPersistence::with_credential_cipher(
        pool.clone(),
        CredentialCipher::for_test_with_keys(&[(1, [11u8; 32]), (2, [22u8; 32])], 2),
    );
    let rotation = p_v2.rotate_credentials().await.expect("rotate KEK v1->v2");
    assert!(rotation.complete, "KEK rotation must complete cleanly");
    assert!(
        rotation.rotated >= 2,
        "both primary and secondary webhook secrets must be rewrapped (rotated={})",
        rotation.rotated
    );
    let (enc_p, enc_s): (String, Option<String>) = sqlx::query_as(
        "SELECT encrypted_primary_secret, encrypted_secondary_secret \
         FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(stripe_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(enc_p.starts_with("enc:v2:2:"));
    assert!(enc_s.as_deref().unwrap().starts_with("enc:v2:2:"));

    // Verify with KEK v2-only persistence (key v1 removed!).
    let p_v2_only = PostgresPersistence::with_credential_cipher(
        pool.clone(),
        CredentialCipher::for_test_with_keys(&[(2, [22u8; 32])], 2),
    );
    let router_v2 = standalone_router(Arc::new(WebhookIngressService::new(
        p_v2_only.clone(),
        Arc::new(Notify::new()),
    )));

    // Old secret1 (now secondary) STILL verifies during grace window!
    let (st_sec, resp_sec) = post_hook(
        &router_v2,
        &slug,
        &stripe_key,
        &[("stripe-signature", &stripe_hdr1)],
        body.to_vec(),
    )
    .await;
    assert_eq!(st_sec, StatusCode::ACCEPTED);
    let first_delivery_id = resp_sec["delivery_id"].as_str().unwrap().to_owned();
    assert!(resp_sec.get("duplicate").is_none());

    // Idempotent duplicate with SAME idempotency_key (`$.id = evt_stripe_1`) signed with NEW secret2
    // (even with slightly different payload bytes) returns 202 idempotently with same delivery_id!
    let dup_body = br#"{"id":"evt_stripe_1","type":"invoice.paid","extra":1}"#;
    let sig2_dup = hmac_sha256_hex(
        secret2.expose_secret(),
        format!("{now_ts}.{}", std::str::from_utf8(dup_body).unwrap()).as_bytes(),
    );
    let (st_dup, resp_dup) = post_hook(
        &router_v2,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={now_ts},v1={sig2_dup}"))],
        dup_body.to_vec(),
    )
    .await;
    assert_eq!(st_dup, StatusCode::ACCEPTED);
    assert_eq!(resp_dup["delivery_id"].as_str().unwrap(), first_delivery_id);
    assert_eq!(resp_dup["duplicate"], true);
    assert_eq!(
        delivery_count(&pool, fixture.target.company.as_uuid(), stripe_id).await,
        1
    );

    // 10. Immediate revocation (`grace_window == Duration::ZERO`) clears secondary immediately!
    let secret3 = set_provider_secret(
        &p_v2_only,
        fixture.target.company,
        stripe_id,
        Duration::ZERO,
    )
    .await;
    let sec_after_zero: Option<String> = sqlx::query_scalar(
        "SELECT encrypted_secondary_secret FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(stripe_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(sec_after_zero.is_none());

    // Old secret2 is immediately rejected with 401.
    let (st_revoked, _) = post_hook(
        &router_v2,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={now_ts},v1={sig2_dup}"))],
        dup_body.to_vec(),
    )
    .await;
    assert_eq!(st_revoked, StatusCode::UNAUTHORIZED);

    // 11. Pre-JSON-parse ingress rate limiter (`429 Too Many Requests` BEFORE JSON parsing!).
    let limited_router = standalone_router(Arc::new(
        WebhookIngressService::new(p_v2_only.clone(), Arc::new(Notify::new()))
            .with_rate_limiter(Arc::new(WebhookIngressRateLimiter::with_limit_override(2))),
    ));
    for idx in 1..=2 {
        let ev = format!(r#"{{"id":"evt_rl_{idx}"}}"#);
        let sig = hmac_sha256_hex(secret3.expose_secret(), format!("{now_ts}.{ev}").as_bytes());
        let (st, _) = post_hook(
            &limited_router,
            &slug,
            &stripe_key,
            &[("stripe-signature", &format!("t={now_ts},v1={sig}"))],
            ev.into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    // 3rd verified request carries INVALID JSON yet must return 429 (proving rate limit runs BEFORE JSON parse!).
    let rl_bad_json = b"{unparseable";
    let rl_sig = hmac_sha256_hex(
        secret3.expose_secret(),
        format!("{now_ts}.{}", std::str::from_utf8(rl_bad_json).unwrap()).as_bytes(),
    );
    let (st_429, _) = post_hook(
        &limited_router,
        &slug,
        &stripe_key,
        &[("stripe-signature", &format!("t={now_ts},v1={rl_sig}"))],
        rl_bad_json.to_vec(),
    )
    .await;
    assert_eq!(st_429, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        delivery_count(&pool, fixture.target.company.as_uuid(), stripe_id).await,
        3
    );

    // 12. LinearSha256 deferred JSON `webhookTimestamp` replay rejection after valid HMAC.
    let (linear_id, linear_key) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "linear-hook",
            verifier_kind: "linear_sha256",
            filter_rules: json!([]),
            input_mapping: json!({}),
            idempotency_key_path: None,
            max_payload_bytes: 65536,
        },
    )
    .await;
    let lin_secret = p_v2_only
        .mint_or_rotate_secret(
            fixture.target.company,
            WebhookTriggerId::new(linear_id),
            Duration::ZERO,
        )
        .await
        .unwrap();
    activate_trigger(&pool, fixture.target.company.as_uuid(), linear_id).await;

    let stale_ms = (now_ts - 600) * 1000;
    let stale_lin_body = format!(r#"{{"action":"create","webhookTimestamp":{stale_ms}}}"#);
    let stale_lin_sig = hmac_sha256_hex(lin_secret.expose_secret(), stale_lin_body.as_bytes());
    let (st_lin_stale, _) = post_hook(
        &router_v2,
        &slug,
        &linear_key,
        &[("linear-signature", &stale_lin_sig)],
        stale_lin_body.into_bytes(),
    )
    .await;
    assert_eq!(st_lin_stale, StatusCode::UNAUTHORIZED);
    assert_eq!(
        delivery_count(&pool, fixture.target.company.as_uuid(), linear_id).await,
        0
    );
}

#[tokio::test]
async fn webhook_trigger_worker_ignore_reason_sql_parity() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool();
    let all_reasons = [
        TriggerRefusalReason::ActorInactive.code(),
        TriggerRefusalReason::BindingPaused.code(),
        TriggerRefusalReason::RateLimited.code(),
        TriggerRefusalReason::SchemaMismatch.code(),
        TriggerRefusalReason::BudgetExceeded.code(),
        TriggerRefusalReason::SandboxBlocked.code(),
        TriggerRefusalReason::Unavailable.code(),
        TriggerRefusalReason::UnitArchived.code(),
        TriggerRefusalReason::KeyConflict.code(),
        TriggerRefusalReason::RoomStepUnsupported.code(),
        TriggerRefusalReason::KnowledgeAboveCeiling.code(),
        TriggerRefusalReason::RequestAboveLevel.code(),
        TriggerRefusalReason::ResourceOutsideUnit("publication.resource_outside_unit").code(),
        TriggerRefusalReason::ResourceOutsideUnit("binding.resource_outside_unit").code(),
        TriggerRefusalReason::ResourceOutsideUnit("admission.resource_outside_unit").code(),
        "filter_not_matched",
        "role_refused",
    ];

    for code in all_reasons {
        let valid: bool =
            sqlx::query_scalar("SELECT public.valid_webhook_delivery_ignore_reason($1)")
                .bind(code)
                .fetch_one(pool)
                .await
                .unwrap();
        assert!(
            valid,
            "SQL valid_webhook_delivery_ignore_reason must accept '{code}'"
        );
    }

    let invalid: bool =
        sqlx::query_scalar("SELECT public.valid_webhook_delivery_ignore_reason($1)")
            .bind("bogus_unregistered_reason")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(!invalid);
}

#[tokio::test]
async fn webhook_trigger_worker_filter_projection_lease_fencing_and_on_delete_set_null() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());

    let desk = channel(&fixture, "wh-worker").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let slug = company_slug(&pool, fixture.target.company.as_uuid()).await;

    let (trigger_id, endpoint_key) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "billing-events",
            verifier_kind: "github_sha256",
            filter_rules: json!([
                {"path": "$.action", "op": "eq", "value": "opened"},
                {"path": "$.amount", "op": "ge", "value": 100}
            ]),
            input_mapping: json!({
                "issue_action": "$.action",
                "amount": "$.amount",
                "slug": "$meta.trigger_slug",
                "key": "$meta.idempotency_key"
            }),
            idempotency_key_path: None,
            max_payload_bytes: 65536,
        },
    )
    .await;
    let secret = p
        .mint_or_rotate_secret(
            fixture.target.company,
            WebhookTriggerId::new(trigger_id),
            Duration::ZERO,
        )
        .await
        .unwrap();
    activate_trigger(&pool, fixture.target.company.as_uuid(), trigger_id).await;

    let router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::new(Notify::new()),
    )));

    // Enqueue 1 non-matching and 1 matching event.
    let non_match = br#"{"action":"closed","amount":500}"#;
    let sig_nm = format!(
        "sha256={}",
        hmac_sha256_hex(secret.expose_secret(), non_match)
    );
    let (st_nm, resp_nm) = post_hook(
        &router,
        &slug,
        &endpoint_key,
        &[
            ("x-hub-signature-256", &sig_nm),
            ("x-github-delivery", "deliv-non-match"),
        ],
        non_match.to_vec(),
    )
    .await;
    assert_eq!(st_nm, StatusCode::ACCEPTED);
    let nm_id: Uuid = resp_nm["delivery_id"].as_str().unwrap().parse().unwrap();

    let matched = br#"{"action":"opened","amount":250}"#;
    let sig_m = format!(
        "sha256={}",
        hmac_sha256_hex(secret.expose_secret(), matched)
    );
    let (st_m, resp_m) = post_hook(
        &router,
        &slug,
        &endpoint_key,
        &[
            ("x-hub-signature-256", &sig_m),
            ("x-github-delivery", "deliv-match-1"),
        ],
        matched.to_vec(),
    )
    .await;
    assert_eq!(st_m, StatusCode::ACCEPTED);
    let m_id: Uuid = resp_m["delivery_id"].as_str().unwrap().parse().unwrap();

    let worker = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_secs(1),
    );
    let tick = worker.run_once().await.expect("worker tick");
    assert_eq!(tick, WebhookWorkerTick::Drained);

    // Verify non-matching settled ignored(filter_not_matched) with 0 run.
    let (nm_status, nm_reason, nm_run): (String, Option<String>, Option<Uuid>) = sqlx::query_as(
        "SELECT status, ignore_reason, admitted_run_id \
         FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(nm_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(nm_status, "ignored");
    assert_eq!(nm_reason.as_deref(), Some("filter_not_matched"));
    assert!(nm_run.is_none());

    // Verify matching settled completed(admitted_run_id) with projected input.
    let (m_status, m_run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, admitted_run_id \
         FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(m_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(m_status, "completed");
    let run_id = m_run.expect("matching delivery must admit a run");
    let run_input: Value =
        sqlx::query_scalar("SELECT input FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(fixture.target.company.as_uuid())
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    // Finding 03 #1: GitHub's delivery header is not signed, so the delivery is keyed on its
    // signed content instead.
    let key = run_input["key"].as_str().unwrap().to_owned();
    assert!(key.starts_with("sha256:"), "{key}");
    assert_eq!(
        run_input,
        json!({
            "issue_action": "opened",
            "amount": 250,
            "slug": "billing-events",
            "key": key
        })
    );

    // Verify column-targeted `ON DELETE SET NULL (admitted_run_id)` (ET-P02-D1 F4):
    // clearing the execution's background_tasks row lets us delete the workflow_runs row,
    // verifying ONLY admitted_run_id becomes NULL while the delivery row & company_id stay intact.
    sqlx::query("DELETE FROM background_tasks WHERE company_id = $1")
        .bind(fixture.target.company.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM workflow_runs WHERE company_id = $1 AND id = $2")
        .bind(fixture.target.company.as_uuid())
        .bind(run_id)
        .execute(&pool)
        .await
        .unwrap();
    let (after_del_status, after_del_run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, admitted_run_id \
         FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(m_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after_del_status, "completed");
    assert!(after_del_run.is_none());

    // Verify atomic ExecutionLease fencing (ET-P02-D4 F2):
    // claim a fresh delivery, expire its lease in SQL, and attempt admit_external -> LeaseLost with 0 runs created!
    let fenced_body = br#"{"action":"opened","amount":999}"#;
    let sig_fenced = format!(
        "sha256={}",
        hmac_sha256_hex(secret.expose_secret(), fenced_body)
    );
    let (st_f, _) = post_hook(
        &router,
        &slug,
        &endpoint_key,
        &[
            ("x-hub-signature-256", &sig_fenced),
            ("x-github-delivery", "deliv-lease-expired"),
        ],
        fenced_body.to_vec(),
    )
    .await;
    assert_eq!(st_f, StatusCode::ACCEPTED);

    let claimed = p
        .claim_pending(WorkerId::random(), Duration::from_secs(60), 4)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let stale_item = &claimed[0];

    // Expire the lease in DB (keeping lock_expires_at > locked_at to satisfy CHECK!).
    sqlx::query(
        "UPDATE workflow_webhook_deliveries \
         SET locked_at = clock_timestamp() - interval '120 seconds', \
             lock_expires_at = clock_timestamp() - interval '10 seconds' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(stale_item.company_id.as_uuid())
    .bind(stale_item.delivery_id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    let svc = TriggerAdmissionService::new(admission(&p), p.clone());
    let outcome = svc
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: stale_item.company_id,
            trigger_kind: WorkflowTriggerKind::Webhook,
            trigger_row_id: stale_item.trigger_id.as_uuid(),
            firing_id: stale_item.delivery_id.as_uuid(),
            idempotency_key: IdempotencyKey::parse(&stale_item.idempotency_key).unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"issue_action": "opened"}),
            delivery_policy: DeliveryPolicy::Deliver,
            company_concurrency_limit: None,
            delivery_lease: Some(WebhookDeliveryFence {
                delivery_id: stale_item.delivery_id.as_uuid(),
                execution_id: stale_item.lease.execution.as_uuid(),
                owner_worker_id: stale_item.lease.owner.as_uuid(),
            }),
            watcher_lease: None,
        })
        .await
        .expect("admit_external returns LeaseLost cleanly");
    assert_eq!(outcome, ExternalAdmissionOutcome::LeaseLost);

    let runs_after_stale: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        runs_after_stale, 0,
        "expired delivery lease must create zero workflow_runs"
    );

    // Reap expired lease -> transitions cleanly to retryable(lease_expired).
    let reaped = p.reap_expired_leases(16).await.unwrap();
    assert_eq!(reaped, 1);
    let (reaped_status, reaped_class): (String, Option<String>) = sqlx::query_as(
        "SELECT status, last_error_class FROM workflow_webhook_deliveries \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(stale_item.company_id.as_uuid())
    .bind(stale_item.delivery_id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reaped_status, "retryable");
    assert_eq!(reaped_class.as_deref(), Some("lease_expired"));
}

#[tokio::test]
async fn webhook_trigger_worker_competing_claimants_stripe_and_github_burst() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());

    let desk = channel(&fixture, "wh-race").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let slug = company_slug(&pool, fixture.target.company.as_uuid()).await;

    let (stripe_id, stripe_key) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "race-stripe",
            verifier_kind: "stripe_v1",
            filter_rules: json!([{"path": "$.type", "op": "eq", "value": "invoice.paid"}]),
            input_mapping: json!({"event_id": "$.id", "provider": "stripe"}),
            idempotency_key_path: Some("$.id"),
            max_payload_bytes: 65536,
        },
    )
    .await;
    let (gh_id, gh_key) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "race-github",
            verifier_kind: "github_sha256",
            filter_rules: json!([{"path": "$.action", "op": "eq", "value": "published"}]),
            input_mapping: json!({"release": "$.tag", "provider": "github"}),
            idempotency_key_path: None,
            max_payload_bytes: 65536,
        },
    )
    .await;

    let stripe_secret =
        set_provider_secret(&p, fixture.target.company, stripe_id, Duration::ZERO).await;
    let gh_secret = p
        .mint_or_rotate_secret(
            fixture.target.company,
            WebhookTriggerId::new(gh_id),
            Duration::ZERO,
        )
        .await
        .unwrap();
    activate_trigger(&pool, fixture.target.company.as_uuid(), stripe_id).await;
    activate_trigger(&pool, fixture.target.company.as_uuid(), gh_id).await;

    let router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::new(Notify::new()),
    )));
    let now_ts = Utc::now().timestamp();

    // Send 6 unique matching Stripe events (each sent twice as duplicates!) + 4 non-matching Stripe events.
    for i in 0..6 {
        let payload = format!(r#"{{"id":"evt_s_match_{i}","type":"invoice.paid"}}"#);
        let sig = hmac_sha256_hex(
            stripe_secret.expose_secret(),
            format!("{now_ts}.{payload}").as_bytes(),
        );
        let hdr = format!("t={now_ts},v1={sig}");
        for _dup in 0..2 {
            let (st, _) = post_hook(
                &router,
                &slug,
                &stripe_key,
                &[("stripe-signature", &hdr)],
                payload.as_bytes().to_vec(),
            )
            .await;
            assert_eq!(st, StatusCode::ACCEPTED);
        }
    }
    for i in 0..4 {
        let payload = format!(r#"{{"id":"evt_s_skip_{i}","type":"customer.updated"}}"#);
        let sig = hmac_sha256_hex(
            stripe_secret.expose_secret(),
            format!("{now_ts}.{payload}").as_bytes(),
        );
        let (st, _) = post_hook(
            &router,
            &slug,
            &stripe_key,
            &[("stripe-signature", &format!("t={now_ts},v1={sig}"))],
            payload.into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }

    // Send 6 unique matching GitHub events (each sent twice as duplicates!) + 4 non-matching GitHub events.
    for i in 0..6 {
        let payload = format!(r#"{{"action":"published","tag":"v1.0.{i}"}}"#);
        let sig = format!(
            "sha256={}",
            hmac_sha256_hex(gh_secret.expose_secret(), payload.as_bytes())
        );
        let deliv = format!("gh-match-{i}");
        for _dup in 0..2 {
            let (st, _) = post_hook(
                &router,
                &slug,
                &gh_key,
                &[("x-hub-signature-256", &sig), ("x-github-delivery", &deliv)],
                payload.as_bytes().to_vec(),
            )
            .await;
            assert_eq!(st, StatusCode::ACCEPTED);
        }
    }
    for i in 0..4 {
        let payload = format!(r#"{{"action":"draft","tag":"v0.0.{i}"}}"#);
        let sig = format!(
            "sha256={}",
            hmac_sha256_hex(gh_secret.expose_secret(), payload.as_bytes())
        );
        let deliv = format!("gh-skip-{i}");
        let (st, _) = post_hook(
            &router,
            &slug,
            &gh_key,
            &[("x-hub-signature-256", &sig), ("x-github-delivery", &deliv)],
            payload.into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }

    // Two competing workers race concurrently to drain the 20 unique deliveries (12 matching + 8 non-matching).
    let w1 = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_millis(50),
    )
    .with_batch_limit(4);
    let w2 = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_millis(50),
    )
    .with_batch_limit(4);

    let drain = |w: WebhookTriggerWorker<PostgresPersistence, Admission, PostgresPersistence>| async move {
        for _ in 0..20 {
            if w.run_once().await.unwrap() == WebhookWorkerTick::Idle {
                break;
            }
        }
    };
    tokio::join!(drain(w1), drain(w2));

    let completed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_deliveries \
         WHERE company_id = $1 AND status = 'completed' AND admitted_run_id IS NOT NULL",
    )
    .bind(fixture.target.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let ignored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_deliveries \
         WHERE company_id = $1 AND status = 'ignored' AND ignore_reason = 'filter_not_matched'",
    )
    .bind(fixture.target.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_deliveries \
         WHERE company_id = $1 AND status IN ('pending', 'processing', 'retryable', 'dead_letter')",
    )
    .bind(fixture.target.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let distinct_runs: i64 =
        sqlx::query_scalar("SELECT COUNT(DISTINCT id) FROM workflow_runs WHERE company_id = $1")
            .bind(fixture.target.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(completed, 12, "all 12 unique matching events must complete");
    assert_eq!(ignored, 8, "all 8 non-matching events must be ignored");
    assert_eq!(
        remaining, 0,
        "no deliveries should remain pending/processing/dead_letter"
    );
    assert_eq!(
        distinct_runs, 12,
        "exact-once workflow run admission across competing workers and duplicate deliveries"
    );
}

#[tokio::test]
async fn webhook_trigger_worker_reclaims_retryable_handles_long_shared_keys_and_dead_letters_invalid_payload()
 {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let p = PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());

    let desk = channel(&fixture, "wh-retry-keys").await;
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(None),
    )
    .await;
    let binding = bind(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        None,
    )
    .await;
    let slug = company_slug(&pool, fixture.target.company.as_uuid()).await;

    let (trigger_a, key_a) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "trigger-alpha",
            verifier_kind: "github_sha256",
            filter_rules: json!([]),
            input_mapping: json!({}),
            idempotency_key_path: Some("$.event_id"),
            max_payload_bytes: 131_072,
        },
    )
    .await;
    let (trigger_b, key_b) = seed_trigger_row(
        &pool,
        SeedTriggerSpec {
            company: fixture.target.company.as_uuid(),
            desk: Some(desk),
            binding: binding.as_uuid(),
            slug: "trigger-beta",
            verifier_kind: "github_sha256",
            filter_rules: json!([]),
            input_mapping: json!({}),
            idempotency_key_path: Some("$.event_id"),
            max_payload_bytes: 131_072,
        },
    )
    .await;
    let secret_a = p
        .mint_or_rotate_secret(
            fixture.target.company,
            WebhookTriggerId::new(trigger_a),
            Duration::ZERO,
        )
        .await
        .unwrap();
    let secret_b = p
        .mint_or_rotate_secret(
            fixture.target.company,
            WebhookTriggerId::new(trigger_b),
            Duration::ZERO,
        )
        .await
        .unwrap();
    activate_trigger(&pool, fixture.target.company.as_uuid(), trigger_a).await;
    activate_trigger(&pool, fixture.target.company.as_uuid(), trigger_b).await;

    let router = standalone_router(Arc::new(WebhookIngressService::new(
        p.clone(),
        Arc::new(Notify::new()),
    )));
    let worker = WebhookTriggerWorker::new(
        p.clone(),
        TriggerAdmissionService::new(admission(&p), p.clone()),
        WorkerId::random(),
        Duration::from_secs(1),
    );

    // 1. F1: `retryable` -> `claim_pending` -> `processing` -> `completed`, plus `dead_letter` exhaustion!
    let retry_body = br#"{"event_id":"evt-reclaim-1"}"#;
    let sig_retry = format!(
        "sha256={}",
        hmac_sha256_hex(secret_a.expose_secret(), retry_body)
    );
    let (st, resp) = post_hook(
        &router,
        &slug,
        &key_a,
        &[("x-hub-signature-256", &sig_retry)],
        retry_body.to_vec(),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let retry_delivery_id: Uuid = resp["delivery_id"].as_str().unwrap().parse().unwrap();

    // Claim once, transition to retryable(transient), make immediately available, then let worker reclaim!
    let claimed = p
        .claim_pending(WorkerId::random(), Duration::from_secs(60), 4)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert!(
        p.mark_retryable_or_dead_letter(
            claimed[0].company_id,
            claimed[0].delivery_id,
            claimed[0].lease,
            crate::application::workflow::webhook_trigger::WebhookDeliveryErrorClass::Transient,
            "simulated transient outage",
            Duration::from_secs(5),
        )
        .await
        .unwrap()
    );
    sqlx::query(
        "UPDATE workflow_webhook_deliveries SET available_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(retry_delivery_id)
    .execute(&pool)
    .await
    .unwrap();

    // Worker MUST reclaim retryable cleanly (clearing last_error_class/detail) and settle completed!
    worker.run_once().await.expect("reclaim retryable row");
    let (status, attempts, run_id, err_class): (String, i32, Option<Uuid>, Option<String>) =
        sqlx::query_as(
            "SELECT status, attempt_count, admitted_run_id, last_error_class \
             FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
        )
        .bind(fixture.target.company.as_uuid())
        .bind(retry_delivery_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "completed");
    assert_eq!(attempts, 2);
    assert!(run_id.is_some());
    assert!(err_class.is_none());

    // Exhaustion path: attempt_count reaches max_attempts -> dead_letter.
    let exhaust_body = br#"{"event_id":"evt-exhaust-1"}"#;
    let sig_ex = format!(
        "sha256={}",
        hmac_sha256_hex(secret_a.expose_secret(), exhaust_body)
    );
    let (st_ex, resp_ex) = post_hook(
        &router,
        &slug,
        &key_a,
        &[("x-hub-signature-256", &sig_ex)],
        exhaust_body.to_vec(),
    )
    .await;
    assert_eq!(st_ex, StatusCode::ACCEPTED);
    let exhaust_id: Uuid = resp_ex["delivery_id"].as_str().unwrap().parse().unwrap();
    sqlx::query(
        "UPDATE workflow_webhook_deliveries SET max_attempts = 2 WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(exhaust_id)
    .execute(&pool)
    .await
    .unwrap();
    for expected_status in ["retryable", "dead_letter"] {
        sqlx::query(
            "UPDATE workflow_webhook_deliveries SET available_at = clock_timestamp() - interval '1 second' \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(fixture.target.company.as_uuid())
        .bind(exhaust_id)
        .execute(&pool)
        .await
        .unwrap();
        let c = p
            .claim_pending(WorkerId::random(), Duration::from_secs(60), 4)
            .await
            .unwrap();
        assert_eq!(c.len(), 1);
        assert!(
            p.mark_retryable_or_dead_letter(
                c[0].company_id,
                c[0].delivery_id,
                c[0].lease,
                crate::application::workflow::webhook_trigger::WebhookDeliveryErrorClass::Transient,
                "transient exhaustion test",
                Duration::from_secs(5),
            )
            .await
            .unwrap()
        );
        let st_now: String = sqlx::query_scalar(
            "SELECT status FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
        )
        .bind(fixture.target.company.as_uuid())
        .bind(exhaust_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(st_now, expected_status);
    }

    // 2. F2: 200-byte key with special chars (`/+@=`) AND two triggers in the SAME company
    //    receiving the EXACT SAME provider event ID both admit distinct runs with zero key_conflict!
    let shared_long_key = format!("provider/v2+event@{}={}", "a".repeat(80), "b".repeat(90));
    assert!(shared_long_key.len() > 128 && shared_long_key.len() <= 256);
    let shared_body = json!({"event_id": shared_long_key, "ok": true})
        .to_string()
        .into_bytes();
    let sig_shared_a = format!(
        "sha256={}",
        hmac_sha256_hex(secret_a.expose_secret(), &shared_body)
    );
    let sig_shared_b = format!(
        "sha256={}",
        hmac_sha256_hex(secret_b.expose_secret(), &shared_body)
    );
    let (st_a, resp_a) = post_hook(
        &router,
        &slug,
        &key_a,
        &[("x-hub-signature-256", &sig_shared_a)],
        shared_body.clone(),
    )
    .await;
    let (st_b, resp_b) = post_hook(
        &router,
        &slug,
        &key_b,
        &[("x-hub-signature-256", &sig_shared_b)],
        shared_body,
    )
    .await;
    assert_eq!(st_a, StatusCode::ACCEPTED);
    assert_eq!(st_b, StatusCode::ACCEPTED);
    let deliv_a: Uuid = resp_a["delivery_id"].as_str().unwrap().parse().unwrap();
    let deliv_b: Uuid = resp_b["delivery_id"].as_str().unwrap().parse().unwrap();

    worker
        .run_once()
        .await
        .expect("process shared long key deliveries");
    let (status_a, run_a): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, admitted_run_id FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(deliv_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status_b, run_b): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, admitted_run_id FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(deliv_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status_a, "completed");
    assert_eq!(status_b, "completed");
    assert!(run_a.is_some() && run_b.is_some() && run_a != run_b);

    // 3. F3: permanent InvalidPayload (`ProjectedOutputTooLarge`) settles directly to terminal
    //    `dead_letter` on attempt 1 without retry storms. Since finding 03 #7, ingress refuses a
    //    delivery whose projection is too large, so the worker meets one only when the mapping
    //    changes after ingress: the delivery is accepted under the default mapping, then 40
    //    copies of its 60,000-byte field project to over 2 MiB.
    let huge_body = json!({
        "event_id": "evt-huge-projection",
        "blob": "x".repeat(60_000)
    })
    .to_string()
    .into_bytes();
    let sig_huge = format!(
        "sha256={}",
        hmac_sha256_hex(secret_a.expose_secret(), &huge_body)
    );
    let (st_huge, resp_huge) = post_hook(
        &router,
        &slug,
        &key_a,
        &[("x-hub-signature-256", &sig_huge)],
        huge_body,
    )
    .await;
    assert_eq!(st_huge, StatusCode::ACCEPTED);
    let amplifying: serde_json::Map<String, Value> = (0..40)
        .map(|i| (format!("copy_{i}"), json!("$.blob")))
        .collect();
    sqlx::query(
        "UPDATE workflow_webhook_triggers SET input_mapping = $3 WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(trigger_a)
    .bind(Value::Object(amplifying))
    .execute(&pool)
    .await
    .unwrap();
    let huge_id: Uuid = resp_huge["delivery_id"].as_str().unwrap().parse().unwrap();

    worker
        .run_once()
        .await
        .expect("dead-letter oversized projection");
    let (huge_status, huge_attempts, huge_err_class, huge_processed): (
        String,
        i32,
        Option<String>,
        Option<chrono::DateTime<Utc>>,
    ) = sqlx::query_as(
        "SELECT status, attempt_count, last_error_class, processed_at \
         FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(huge_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(huge_status, "dead_letter");
    assert_eq!(
        huge_attempts, 1,
        "permanent InvalidPayload must dead-letter on attempt 1"
    );
    assert_eq!(huge_err_class.as_deref(), Some("invalid_payload"));
    assert!(huge_processed.is_some());
}
