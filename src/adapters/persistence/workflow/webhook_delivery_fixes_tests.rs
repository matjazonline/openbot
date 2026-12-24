//! Findings 03 #1, #3 and #4: a delivery is deduplicated only on what its signature covers, rate
//! and capacity limits defer a delivery instead of dropping it, a trigger's unsettled backlog is
//! bounded, and a Stripe signing secret is set, never minted.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use ring::hmac;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::sync::Notify;

use super::webhook_deliveries_tests::{
    Admission, SeedTriggerSpec, activate_trigger, admission, channel, company_slug, delivery_count,
    hmac_sha256_hex, post_hook, seed_trigger_row,
};
use super::*;
use crate::adapters::http::routes::webhooks::triggers::standalone_router;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::webhooks::ingress::WebhookIngressService;
use crate::application::transport::{ExecutionLease, WorkerId};
use crate::application::workflow::trigger_admission::{
    ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest, TriggerAdmissionService,
};
use crate::application::workflow::webhook_trigger::{
    MAX_UNSETTLED_WEBHOOK_DELIVERIES, WebhookDeliveryQueue, WebhookSecretManager,
};
use crate::application::workflow::webhook_trigger_worker::{
    WebhookTriggerWorker, WebhookWorkerTick,
};
use crate::application::workflow::work_limits::OwnWorkLimits;
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::webhook_signing::standard_webhooks_key;
use crate::domain::workflow::{
    CompanyId, TriggerId, TriggerRef, TriggerRefusalReason, TriggerSource, WebhookDeliveryId,
    WebhookTriggerId, WorkflowTriggerKind,
};

/// A company with a desk, a workflow bound to it and an ingress router.
struct Hooks {
    fixture: Fixture,
    pool: sqlx::PgPool,
    p: PostgresPersistence,
    desk: Uuid,
    binding: Uuid,
    slug: String,
    router: axum::Router,
}

impl Hooks {
    /// A desk bound to the `data.map` example workflow, whose input limit is 64 KiB like the
    /// authoring starter template's.
    async fn new(desk_slug: &str) -> Self {
        Self::with_source(desk_slug, source(None)).await
    }

    async fn with_source(desk_slug: &str, workflow_source: String) -> Self {
        let fixture = Fixture::new().await;
        let pool = fixture.persistence.pool().clone();
        let p =
            PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test());
        let company = fixture.target.company.as_uuid();
        let actor = fixture.target.actor.user_id();
        let desk = channel(&fixture, desk_slug).await;
        let version = publish(&fixture.persistence, company, actor, workflow_source).await;
        let binding = bind(
            &fixture.persistence,
            company,
            actor,
            version,
            RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            None,
        )
        .await
        .as_uuid();
        let slug = company_slug(&pool, company).await;
        let router = standalone_router(Arc::new(WebhookIngressService::new(
            p.clone(),
            Arc::new(Notify::new()),
        )));
        Self {
            fixture,
            pool,
            p,
            desk,
            binding,
            slug,
            router,
        }
    }

    fn company(&self) -> CompanyId {
        self.fixture.target.company
    }

    /// A paused trigger of `verifier_kind` with no filter, the default projection and no
    /// idempotency path.
    async fn trigger(&self, slug: &str, verifier_kind: &str) -> (Uuid, String) {
        self.trigger_with(slug, verifier_kind, 65_536, json!([]))
            .await
    }

    async fn trigger_with(
        &self,
        slug: &str,
        verifier_kind: &str,
        max_payload_bytes: i32,
        filter_rules: serde_json::Value,
    ) -> (Uuid, String) {
        seed_trigger_row(
            &self.pool,
            SeedTriggerSpec {
                company: self.company().as_uuid(),
                desk: Some(self.desk),
                binding: self.binding,
                slug,
                verifier_kind,
                filter_rules,
                input_mapping: json!({}),
                idempotency_key_path: None,
                max_payload_bytes,
            },
        )
        .await
    }

    /// An active GitHub trigger with a minted secret and the given payload cap and filter.
    async fn github_with(
        &self,
        slug: &str,
        max_payload_bytes: i32,
        filter_rules: serde_json::Value,
    ) -> (Uuid, String, SecretString) {
        let (id, key) = self
            .trigger_with(slug, "github_sha256", max_payload_bytes, filter_rules)
            .await;
        let secret = self
            .p
            .mint_or_rotate_secret(self.company(), WebhookTriggerId::new(id), Duration::ZERO)
            .await
            .unwrap();
        activate_trigger(&self.pool, self.company().as_uuid(), id).await;
        (id, key, secret)
    }

    /// Runs one worker until the queue is idle.
    async fn drain(&self) {
        let worker = WebhookTriggerWorker::new(
            self.p.clone(),
            TriggerAdmissionService::new(admission(&self.p), self.p.clone()),
            WorkerId::random(),
            Duration::from_millis(50),
        );
        for _ in 0..10 {
            if worker.run_once().await.unwrap() == WebhookWorkerTick::Idle {
                break;
            }
        }
    }

    /// An active trigger of `verifier_kind` with a minted secret.
    async fn minted(&self, slug: &str, verifier_kind: &str) -> (Uuid, String, SecretString) {
        let (id, key) = self.trigger(slug, verifier_kind).await;
        let secret = self
            .p
            .mint_or_rotate_secret(self.company(), WebhookTriggerId::new(id), Duration::ZERO)
            .await
            .unwrap();
        activate_trigger(&self.pool, self.company().as_uuid(), id).await;
        (id, key, secret)
    }

    async fn post_github(
        &self,
        key: &str,
        secret: &SecretString,
        body: &[u8],
        delivery: &str,
    ) -> (StatusCode, serde_json::Value) {
        let signature = format!("sha256={}", hmac_sha256_hex(secret.expose_secret(), body));
        post_hook(
            &self.router,
            &self.slug,
            key,
            &[
                ("x-hub-signature-256", &signature),
                ("x-github-delivery", delivery),
            ],
            body.to_vec(),
        )
        .await
    }

    async fn delivery_state(&self, id: Uuid) -> (String, i32, Option<String>, Option<String>) {
        sqlx::query_as(
            "SELECT status, attempt_count, last_error_class, last_error_detail \
             FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company().as_uuid())
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    fn external_request(&self, trigger: Uuid, key: &str) -> ExternalTriggerAdmissionRequest {
        ExternalTriggerAdmissionRequest {
            company_id: self.company(),
            trigger_kind: WorkflowTriggerKind::Webhook,
            trigger_row_id: trigger,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse(key).unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        }
    }
}

/// Finding 03 #1: headers the signature does not cover never make a replay a new delivery,
/// while a signed delivery id (Standard Webhooks `webhook-id`) still tells deliveries apart.
#[tokio::test]
async fn unsigned_delivery_headers_never_split_a_delivery() {
    let h = Hooks::new("dedup-desk").await;
    let company = h.company().as_uuid();
    let body = br#"{"action":"opened","number":7}"#;

    let (github, github_key, github_secret) = h.minted("dedup-github", "github_sha256").await;
    let (first, first_body) = h
        .post_github(&github_key, &github_secret, body, "replay-1")
        .await;
    let (second, second_body) = h
        .post_github(&github_key, &github_secret, body, "replay-2")
        .await;
    assert_eq!(
        (first, second),
        (StatusCode::ACCEPTED, StatusCode::ACCEPTED)
    );
    assert_eq!(second_body["duplicate"], true, "{second_body}");
    assert_eq!(second_body["delivery_id"], first_body["delivery_id"]);
    assert_eq!(delivery_count(&h.pool, company, github).await, 1);

    let (generic, generic_key) = h.trigger("dedup-generic", "generic_hmac_sha256").await;
    sqlx::query(
        "UPDATE workflow_webhook_triggers SET verifier_config = $3 WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(generic)
    .bind(json!({"signature_header": "x-sig", "delivery_id_header": "x-delivery"}))
    .execute(&h.pool)
    .await
    .unwrap();
    let generic_secret =
        h.p.mint_or_rotate_secret(h.company(), WebhookTriggerId::new(generic), Duration::ZERO)
            .await
            .unwrap();
    activate_trigger(&h.pool, company, generic).await;
    let signature = hmac_sha256_hex(generic_secret.expose_secret(), body);
    for delivery in ["generic-1", "generic-2"] {
        let (status, _) = post_hook(
            &h.router,
            &h.slug,
            &generic_key,
            &[("x-sig", &signature), ("x-delivery", delivery)],
            body.to_vec(),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
    }
    assert_eq!(delivery_count(&h.pool, company, generic).await, 1);

    let (standard, standard_key, standard_secret) =
        h.minted("dedup-standard", "standard_webhooks_v1").await;
    let key = standard_webhooks_key(standard_secret.expose_secret()).unwrap();
    let key = hmac::Key::new(hmac::HMAC_SHA256, &key);
    let timestamp = Utc::now().timestamp().to_string();
    for id in ["msg_1", "msg_2"] {
        let signed = format!("{id}.{timestamp}.{}", std::str::from_utf8(body).unwrap());
        let signature = format!(
            "v1,{}",
            STANDARD.encode(hmac::sign(&key, signed.as_bytes()))
        );
        let (status, _) = post_hook(
            &h.router,
            &h.slug,
            &standard_key,
            &[
                ("webhook-id", id),
                ("webhook-timestamp", &timestamp),
                ("webhook-signature", &signature),
            ],
            body.to_vec(),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
    }
    assert_eq!(delivery_count(&h.pool, company, standard).await, 2);
}

/// Finding 03 #3: the company ceiling counts only runs that external triggers admitted, and a
/// long run keeps its firing ledger row, so it stays counted past the ledger's hour.
#[tokio::test]
async fn the_company_ceiling_counts_only_external_trigger_runs() {
    let h = Hooks::new("ceiling-desk").await;
    let (trigger, _, _) = h.minted("ceiling-hook", "github_sha256").await;

    let manual = admission(&h.p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: h.company(),
            actor: h.fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(h.desk)),
            trigger: TriggerRef::new(
                h.company(),
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: WorkflowBindingId::new(h.binding),
            idempotency_key: IdempotencyKey::parse("ceiling-manual").unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    assert!(matches!(manual, AdmissionResult::Created(_)), "{manual:?}");

    let service: TriggerAdmissionService<Admission, PostgresPersistence> =
        TriggerAdmissionService::new(admission(&h.p), h.p.clone());
    let set_limit = async |trigger_runs| {
        let own = OwnWorkLimits {
            trigger_runs: Some(trigger_runs),
            ..OwnWorkLimits::NONE
        };
        let operator = h.fixture.target.actor.user_id();
        h.p.set_own_work_limits(operator, h.company().as_uuid(), own)
            .await;
    };
    set_limit(1).await;
    let first = service
        .admit_external(h.external_request(trigger, "ceiling-1"))
        .await
        .unwrap();
    let ExternalAdmissionOutcome::Admitted(first_run) = first else {
        panic!("the queued manual run does not count: {first:?}");
    };
    assert_eq!(
        service
            .admit_external(h.external_request(trigger, "ceiling-2"))
            .await
            .unwrap(),
        ExternalAdmissionOutcome::Deferred(TriggerRefusalReason::BudgetExceeded)
    );

    let ledger_rows = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM workflow_external_trigger_firings \
             WHERE company_id = $1 AND run_id = $2",
        )
        .bind(h.company().as_uuid())
        .bind(first_run.as_uuid())
        .fetch_one(&h.pool)
        .await
        .unwrap()
    };
    sqlx::query(
        "UPDATE workflow_external_trigger_firings \
            SET admitted_at = clock_timestamp() - interval '2 hours' \
          WHERE company_id = $1 AND run_id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(first_run.as_uuid())
    .execute(&h.pool)
    .await
    .unwrap();
    set_limit(2).await;
    // This admission prunes the trigger's ledger rows older than an hour, except active runs.
    assert!(matches!(
        service
            .admit_external(h.external_request(trigger, "ceiling-3"))
            .await
            .unwrap(),
        ExternalAdmissionOutcome::Admitted(_)
    ));
    assert_eq!(ledger_rows().await, 1, "a queued run keeps its ledger row");
    assert_eq!(
        service
            .admit_external(h.external_request(trigger, "ceiling-4"))
            .await
            .unwrap(),
        ExternalAdmissionOutcome::Deferred(TriggerRefusalReason::BudgetExceeded)
    );
}

/// A delivery that finds the company's run queue full waits without spending an attempt, and is
/// admitted once there is a place.
#[tokio::test]
async fn webhook_delivery_waits_while_the_run_queue_is_full() {
    let h = Hooks::new("queue-desk").await;
    let (_, key, secret) = h.minted("queue-hook", "github_sha256").await;
    let limit_queue = async |queued_runs| {
        let own = OwnWorkLimits {
            queued_runs: Some(queued_runs),
            ..OwnWorkLimits::NONE
        };
        let operator = h.fixture.target.actor.user_id();
        h.p.set_own_work_limits(operator, h.company().as_uuid(), own)
            .await;
    };
    // Each needs its own payload: the same one again is a duplicate of the stored delivery.
    let post = async |payload: &[u8]| -> Uuid {
        let (status, body) = h.post_github(&key, &secret, payload, "queue").await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(body["duplicate"].is_null(), "{body}");
        body["delivery_id"].as_str().unwrap().parse().unwrap()
    };
    limit_queue(1).await;
    let admitted = post(br#"{"n":1}"#).await;
    h.drain().await;
    assert_eq!(h.delivery_state(admitted).await.0, "completed");
    let held = post(br#"{"n":2}"#).await;
    h.drain().await;
    assert_eq!(
        h.delivery_state(held).await,
        (
            "retryable".into(),
            0,
            Some("deferred".into()),
            Some("Admission deferred: queue_full".into())
        )
    );
    limit_queue(2).await;
    sqlx::query(
        "UPDATE workflow_webhook_deliveries SET available_at = clock_timestamp() WHERE id = $1",
    )
    .bind(held)
    .execute(&h.pool)
    .await
    .unwrap();
    h.drain().await;
    assert_eq!(h.delivery_state(held).await.0, "completed");
}

/// Finding 03 #3: a deferral is fenced on the lease, gives the claim's attempt back and waits
/// at least 15 seconds; a deferral more than a day after receipt dead-letters the delivery.
#[tokio::test]
async fn deferred_deliveries_keep_their_attempts_and_expire_after_a_day() {
    let h = Hooks::new("defer-desk").await;
    let (_, key, secret) = h.minted("defer-hook", "github_sha256").await;
    let (status, body) = h.post_github(&key, &secret, br#"{"n":1}"#, "defer-1").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let delivery: Uuid = body["delivery_id"].as_str().unwrap().parse().unwrap();
    let claim = || async {
        let claimed =
            h.p.claim_pending(WorkerId::random(), Duration::from_secs(60), 8)
                .await
                .unwrap();
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].attempt_count, 1);
        claimed.into_iter().next().unwrap()
    };

    let claimed = claim().await;
    let stranger = ExecutionLease::new(
        WebhookDeliveryId::new(delivery),
        WorkerId::random(),
        Utc::now() + chrono::Duration::seconds(60),
    );
    assert!(
        !h.p.defer(
            h.company(),
            claimed.delivery_id,
            stranger,
            TriggerRefusalReason::RateLimited
        )
        .await
        .unwrap(),
        "another worker's lease cannot defer the delivery"
    );
    assert!(
        h.p.defer(
            h.company(),
            claimed.delivery_id,
            claimed.lease,
            TriggerRefusalReason::RateLimited
        )
        .await
        .unwrap()
    );
    assert_eq!(
        h.delivery_state(delivery).await,
        (
            "retryable".into(),
            0,
            Some("deferred".into()),
            Some("Admission deferred: rate_limited".into())
        )
    );
    let wait: f64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM available_at - clock_timestamp())::float8 \
         FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(delivery)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert!((10.0..=15.5).contains(&wait), "{wait}");

    sqlx::query(
        "UPDATE workflow_webhook_deliveries \
            SET received_at = clock_timestamp() - interval '25 hours', \
                available_at = clock_timestamp() - interval '1 second' \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(delivery)
    .execute(&h.pool)
    .await
    .unwrap();
    let claimed = claim().await;
    assert!(
        h.p.defer(
            h.company(),
            claimed.delivery_id,
            claimed.lease,
            TriggerRefusalReason::BudgetExceeded
        )
        .await
        .unwrap()
    );
    assert_eq!(
        h.delivery_state(delivery).await,
        (
            "dead_letter".into(),
            1,
            Some("deferral_expired".into()),
            Some("Admission deferred: budget_exceeded".into())
        )
    );
}

/// Finding 03 #3 (FC-P03-F1): a trigger holding the bound of unsettled deliveries answers a new
/// delivery 429 and stores nothing, still answers a duplicate 202, and accepts again once one
/// settles.
#[tokio::test]
async fn a_full_backlog_is_answered_429_while_duplicates_still_get_202() {
    let h = Hooks::new("backlog-desk").await;
    let company = h.company().as_uuid();
    let (trigger, key, secret) = h.minted("backlog-hook", "github_sha256").await;
    let stored = br#"{"n":0}"#;
    let fresh = br#"{"n":1}"#;
    assert_eq!(
        h.post_github(&key, &secret, stored, "b-0").await.0,
        StatusCode::ACCEPTED
    );
    sqlx::query(
        "INSERT INTO workflow_webhook_deliveries \
           (id, company_id, trigger_id, idempotency_key, correlation_id, raw_payload, content_hash, \
            status, available_at, payload_preview) \
         SELECT gen_random_uuid(), $1, $2, 'filler-' || n, gen_random_uuid(), '\\x7b7d'::bytea, \
                sha256(n::text::bytea), 'pending', clock_timestamp() + interval '1 hour', '{}' \
           FROM generate_series(1, $3) AS n",
    )
    .bind(company)
    .bind(trigger)
    .bind(MAX_UNSETTLED_WEBHOOK_DELIVERIES - 1)
    .execute(&h.pool)
    .await
    .unwrap();

    let (full, _) = h.post_github(&key, &secret, fresh, "b-1").await;
    assert_eq!(full, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        delivery_count(&h.pool, company, trigger).await,
        MAX_UNSETTLED_WEBHOOK_DELIVERIES
    );
    let (duplicate, duplicate_body) = h.post_github(&key, &secret, stored, "b-0").await;
    assert_eq!(duplicate, StatusCode::ACCEPTED);
    assert_eq!(duplicate_body["duplicate"], true);

    sqlx::query(
        "UPDATE workflow_webhook_deliveries \
            SET status = 'completed', processed_at = clock_timestamp() \
          WHERE company_id = $1 AND trigger_id = $2 AND idempotency_key = 'filler-1'",
    )
    .bind(company)
    .bind(trigger)
    .execute(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        h.post_github(&key, &secret, fresh, "b-1").await.0,
        StatusCode::ACCEPTED
    );
}

/// Finding 03 #3 with competing claimants: two workers drain five deliveries against a rate of
/// two a minute. Exactly two are admitted; the other three are deferred with their attempts
/// given back, and none is ignored or dead-lettered.
#[tokio::test]
async fn competing_workers_defer_what_the_rate_limit_refuses() {
    let h = Hooks::new("defer-race").await;
    let company = h.company().as_uuid();
    let (trigger, key, secret) = h.minted("defer-race-hook", "github_sha256").await;
    sqlx::query(
        "UPDATE workflow_webhook_triggers SET max_runs_per_minute = 2 \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(trigger)
    .execute(&h.pool)
    .await
    .unwrap();
    for n in 0..5 {
        let body = format!(r#"{{"n":{n}}}"#);
        let (status, _) = h
            .post_github(&key, &secret, body.as_bytes(), &format!("race-{n}"))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
    }

    let worker = || {
        WebhookTriggerWorker::new(
            h.p.clone(),
            TriggerAdmissionService::new(admission(&h.p), h.p.clone()),
            WorkerId::random(),
            Duration::from_millis(50),
        )
        .with_batch_limit(2)
    };
    let drain = |w: WebhookTriggerWorker<PostgresPersistence, Admission, PostgresPersistence>| async move {
        for _ in 0..20 {
            if w.run_once().await.unwrap() == WebhookWorkerTick::Idle {
                break;
            }
        }
    };
    tokio::join!(drain(worker()), drain(worker()));

    let counts: Vec<(String, Option<String>, i32, i64)> = sqlx::query_as(
        "SELECT status, last_error_class, attempt_count, count(*) \
           FROM workflow_webhook_deliveries WHERE company_id = $1 AND trigger_id = $2 \
          GROUP BY 1, 2, 3 ORDER BY 1",
    )
    .bind(company)
    .bind(trigger)
    .fetch_all(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        counts,
        [
            ("completed".into(), None, 1, 2),
            ("retryable".into(), Some("deferred".into()), 0, 3),
        ]
    );
}

/// Finding 03 #4: Stripe issues its signing secret, so none is minted; the operator's paste is
/// trimmed and checked, and a request Stripe signs with it verifies.
#[tokio::test]
async fn stripe_secrets_are_set_never_minted() {
    let h = Hooks::new("stripe-desk").await;
    let (trigger, key) = h.trigger("stripe-set", "stripe_v1").await;
    let id = WebhookTriggerId::new(trigger);
    assert!(matches!(
        h.p.mint_or_rotate_secret(h.company(), id, Duration::ZERO)
            .await,
        Err(AppError::BadRequest(_))
    ));
    for refused in [
        "sk_live_0123456789abcdef",
        "whsec_short",
        "whsec_has space inside 0123456789",
    ] {
        assert!(
            matches!(
                h.p.import_secret(
                    h.company(),
                    id,
                    SecretString::from(refused.to_owned()),
                    Duration::ZERO
                )
                .await,
                Err(AppError::BadRequest(_))
            ),
            "{refused}"
        );
    }
    let has_secret = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT encrypted_primary_secret IS NOT NULL FROM workflow_webhook_triggers \
             WHERE company_id = $1 AND id = $2",
        )
        .bind(h.company().as_uuid())
        .bind(trigger)
        .fetch_one(&h.pool)
        .await
        .unwrap()
    };
    assert!(!has_secret().await);

    let issued = "whsec_StripeIssuedSecret0123456789";
    h.p.import_secret(
        h.company(),
        id,
        SecretString::from(format!("  {issued}\n")),
        Duration::ZERO,
    )
    .await
    .unwrap();
    assert!(has_secret().await);
    activate_trigger(&h.pool, h.company().as_uuid(), trigger).await;
    let body = br#"{"id":"evt_set_1","type":"invoice.paid"}"#;
    let timestamp = Utc::now().timestamp();
    let signature = hmac_sha256_hex(
        issued,
        format!("{timestamp}.{}", std::str::from_utf8(body).unwrap()).as_bytes(),
    );
    let (status, _) = post_hook(
        &h.router,
        &h.slug,
        &key,
        &[("stripe-signature", &format!("t={timestamp},v1={signature}"))],
        body.to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

/// Finding 03 #7 (FC-P03-F3), the finding's own scenario: a workflow whose input limit is
/// 64 KiB (as the starter template's), a trigger with the default 256 KiB payload cap and the
/// default mapping. An 80 KiB event is refused 413 and stored nowhere, so the sender sees it; a
/// 60 KiB event is accepted and becomes a run.
#[tokio::test]
async fn a_payload_the_workflow_cannot_take_is_refused_at_ingress() {
    let h = Hooks::new("limit-desk").await;
    let company = h.company().as_uuid();
    let (trigger, key, secret) = h.github_with("limit-hook", 262_144, json!([])).await;

    let large = json!({"blob": "x".repeat(80 * 1024)}).to_string();
    let (status, body) = h.post_github(&key, &secret, large.as_bytes(), "l-1").await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    assert_eq!(delivery_count(&h.pool, company, trigger).await, 0);

    let fits = json!({"blob": "x".repeat(60 * 1024)}).to_string();
    let (status, body) = h.post_github(&key, &secret, fits.as_bytes(), "l-2").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let delivery: Uuid = body["delivery_id"].as_str().unwrap().parse().unwrap();
    h.drain().await;
    let (status, run): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, admitted_run_id FROM workflow_webhook_deliveries          WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(delivery)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(status, "completed");
    assert!(run.is_some());
}

/// Finding 03 #7 (FC-P03-F4): ingress runs admission's own check, so a body under the byte
/// limit with more elements than a run input may hold is refused too, while a large delivery
/// the filter drops is stored and ignored rather than refused.
#[tokio::test]
async fn ingress_checks_nodes_and_leaves_filtered_deliveries_to_the_filter() {
    let mut roomy: serde_json::Value = serde_json::from_str(&source(None)).unwrap();
    roomy["limits"]["max_context_bytes"] = json!(1_048_576);
    let h = Hooks::with_source("nodes-desk", roomy.to_string()).await;
    let company = h.company().as_uuid();

    let (wide, wide_key, wide_secret) = h.github_with("nodes-hook", 1_048_576, json!([])).await;
    let elements = json!({"items": vec![0; 70_000]}).to_string();
    assert!(elements.len() < 1_048_576 - 4_096);
    let (status, _) = h
        .post_github(&wide_key, &wide_secret, elements.as_bytes(), "n-1")
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(delivery_count(&h.pool, company, wide).await, 0);

    let (filtered, filtered_key, filtered_secret) = h
        .github_with(
            "filtered-hook",
            1_048_576,
            json!([{"path": "$.type", "op": "eq", "value": "wanted"}]),
        )
        .await;
    let unwanted = json!({"type": "other", "items": vec![0; 70_000]}).to_string();
    let (status, body) = h
        .post_github(&filtered_key, &filtered_secret, unwanted.as_bytes(), "f-1")
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let delivery: Uuid = body["delivery_id"].as_str().unwrap().parse().unwrap();
    h.drain().await;
    let (status, reason): (String, Option<String>) = sqlx::query_as(
        "SELECT status, ignore_reason FROM workflow_webhook_deliveries          WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(delivery)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(
        (status.as_str(), reason.as_deref()),
        ("ignored", Some("filter_not_matched"))
    );
    assert_eq!(delivery_count(&h.pool, company, filtered).await, 1);
}

/// Finding 03 #7: publishing stores the version's input limit, which ingress reads.
#[tokio::test]
async fn publishing_records_the_version_input_limit() {
    let h = Hooks::new("publish-desk").await;
    let limit: i32 = sqlx::query_scalar(
        "SELECT version_row.max_context_bytes FROM workflow_bindings AS binding_row            JOIN workflow_binding_revisions AS revision_row              ON revision_row.company_id = binding_row.company_id             AND revision_row.binding_id = binding_row.id             AND revision_row.revision = binding_row.configuration_revision            JOIN workflow_versions AS version_row              ON version_row.company_id = revision_row.company_id             AND version_row.id = revision_row.version_id           WHERE binding_row.company_id = $1 AND binding_row.id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(h.binding)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(limit, 65_536);
}

/// Finding 03 #16: ingress stores the redacted, bounded preview the inspector shows, and the
/// inspector reads only that.
#[tokio::test]
async fn the_inspector_reads_the_preview_stored_at_ingest() {
    use crate::adapters::redaction::{PAYLOAD_PREVIEW_BYTES, sanitize_json_preview};
    use crate::application::workflow::triggers_admin::{
        ExternalTriggersAdminStore, TriggerAuthoringScope,
    };

    let h = Hooks::new("preview-desk").await;
    let (trigger, key, secret) = h.github_with("preview-hook", 65_536, json!([])).await;
    let body = json!({
        "event": "order.created",
        "api_key": "sk-live-preview-secret",
        "data": {"id": "ORD-7", "auth": {"access_token": "tok-preview-secret"}},
        "note": "x".repeat(2_000)
    });
    let (status, reply) = h
        .post_github(&key, &secret, body.to_string().as_bytes(), "p-1")
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let delivery: Uuid = reply["delivery_id"].as_str().unwrap().parse().unwrap();

    let stored: String = sqlx::query_scalar(
        "SELECT payload_preview FROM workflow_webhook_deliveries WHERE company_id = $1 AND id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(delivery)
    .fetch_one(&h.pool)
    .await
    .unwrap();
    assert_eq!(stored, sanitize_json_preview(&body, PAYLOAD_PREVIEW_BYTES));
    assert!(stored.len() <= PAYLOAD_PREVIEW_BYTES);
    assert!(stored.contains("ORD-7"));
    assert!(!stored.contains("sk-live-preview-secret") && !stored.contains("tok-preview-secret"));

    // The list never reads the payload: replacing it with 1 MiB that is not JSON changes nothing.
    sqlx::query(
        "UPDATE workflow_webhook_deliveries SET raw_payload = $3 WHERE company_id = $1 AND id = $2",
    )
    .bind(h.company().as_uuid())
    .bind(delivery)
    .bind(vec![0xffu8; 1024 * 1024])
    .execute(&h.pool)
    .await
    .unwrap();
    let scope = TriggerAuthoringScope {
        company_id: h.company(),
        allow_company_wide: true,
        authorized_desk_ids: vec![h.desk],
    };
    let rows =
        h.p.list_recent_webhook_deliveries(&scope, WebhookTriggerId::new(trigger), 50)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].payload_preview, stored);
}

/// Finding 03 #15: ingress keeps a trigger's settled history at `max_dedup_rows`, deleting only
/// settled rows past the bound, and nothing below it.
#[tokio::test]
async fn ingress_prunes_settled_rows_past_the_dedup_bound_and_nothing_else() {
    let h = Hooks::new("prune-desk").await;
    let company = h.company().as_uuid();
    let seed = |trigger: Uuid, count: i32, status: &'static str, age: i32| {
        let pool = h.pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO workflow_webhook_deliveries \
                   (id, company_id, trigger_id, idempotency_key, correlation_id, raw_payload, \
                    content_hash, status, available_at, received_at, payload_preview, \
                    processed_at) \
                 SELECT gen_random_uuid(), $1, $2, $3 || '-' || n, gen_random_uuid(), \
                        '\\x7b7d'::bytea, sha256(($3 || n)::bytea), $3, \
                        clock_timestamp() + interval '1 hour', \
                        clock_timestamp() - make_interval(secs => $4 + n), '{}', \
                        CASE WHEN $3 IN ('completed', 'ignored', 'dead_letter') \
                             THEN clock_timestamp() END \
                   FROM generate_series(1, $5) AS n",
            )
            .bind(company)
            .bind(trigger)
            .bind(status)
            .bind(f64::from(age))
            .bind(count)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    let counts = |trigger: Uuid| {
        let pool = h.pool.clone();
        async move {
            let row: (i64, i64) = sqlx::query_as(
                "SELECT COUNT(*) FILTER (WHERE status = 'completed'), \
                        COUNT(*) FILTER (WHERE status = 'pending') \
                 FROM workflow_webhook_deliveries WHERE company_id = $1 AND trigger_id = $2",
            )
            .bind(company)
            .bind(trigger)
            .fetch_one(&pool)
            .await
            .unwrap();
            row
        }
    };

    // 130 settled rows, then 5 older unsettled ones, with a bound of 100.
    let (full, full_key, full_secret) = h.github_with("full-hook", 65_536, json!([])).await;
    sqlx::query("UPDATE workflow_webhook_triggers SET max_dedup_rows = 100 WHERE id = $1")
        .bind(full)
        .execute(&h.pool)
        .await
        .unwrap();
    seed(full, 130, "completed", 10).await;
    seed(full, 5, "pending", 1_000).await;
    let (status, _) = h.post_github(&full_key, &full_secret, b"{}", "f-1").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    // Newest first: the new row, 130 settled (ranks 2-131), 5 unsettled. Past rank 100: settled
    // ranks 101-131 go, the unsettled stay.
    assert_eq!(counts(full).await, (99, 6));

    // Below the bound nothing is removed.
    let (short, short_key, short_secret) = h.github_with("short-hook", 65_536, json!([])).await;
    sqlx::query("UPDATE workflow_webhook_triggers SET max_dedup_rows = 100 WHERE id = $1")
        .bind(short)
        .execute(&h.pool)
        .await
        .unwrap();
    seed(short, 50, "completed", 10).await;
    let (status, _) = h.post_github(&short_key, &short_secret, b"{}", "s-1").await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(counts(short).await, (50, 1));
}
