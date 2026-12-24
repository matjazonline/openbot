//! Database-backed tests for Phase 01 of `plan/.archive/07-external-event-triggers`:
//! - `trigger_schema_constraints_*`: composite-FK tenancy, principal-binding exclusion,
//!   `enc:v2` secret CHECKs, backoff/lease state-machine CHECKs, JSONB type/size & numeric bounds.
//! - `trigger_admission_spine_*`: unified `TriggerAdmissionService::admit_external` covering
//!   successful webhook & watcher admission, replay-at-capacity and replay-after-pause,
//!   competing-claimants burst race, per-company concurrency ceiling, paused binding/trigger,
//!   inactive `run_as` member, input schema mismatch, sandbox policy block, and strict
//!   `Channel`/`Company`-only association enforcement.

use super::*;
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::application::ports::channel::ChannelWrite;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, ExternalAdmissionOutcome, ExternalTriggerAdmissionRequest,
    TriggerAdmissionService,
};
use crate::application::workflow::work_limits::OwnWorkLimits;
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    ChangeWatchPollId, ChangeWatcherId, TriggerId, TriggerRef, TriggerRefusalReason, TriggerSource,
    WebhookDeliveryId, WebhookTriggerId, WorkflowTriggerKind,
};
use serde_json::json;

const VALID_ENVELOPE_PRIMARY: &str =
    "enc:v2:1:AAAAAAAAAAAAAAAA:BBBBBBBBBBBBBBBBBBBBBBBB:CCCCCCCCCCCCCCCC:DDDDDDDDDDDDDDDDDDDDDDDD";
const VALID_ENVELOPE_SECONDARY: &str =
    "enc:v2:1:EEEEEEEEEEEEEEEE:FFFFFFFFFFFFFFFFFFFFFFFF:GGGGGGGGGGGGGGGG:HHHHHHHHHHHHHHHHHHHHHHHH";
const VALID_ENDPOINT_KEY: &str = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";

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

async fn channel(fixture: &Fixture, slug: &str) -> Uuid {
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

async fn seed_company_with_desk(strict_schema: bool) -> (Fixture, Uuid, Uuid, Uuid) {
    let fixture = Fixture::new().await;
    let desk = channel(&fixture, "hooks-desk").await;
    let schema = if strict_schema {
        Some(json!({
            "type": "object",
            "properties": { "event_type": { "type": "string" } },
            "required": ["event_type"],
            "additionalProperties": false
        }))
    } else {
        None
    };
    let version = publish(
        &fixture.persistence,
        fixture.target.company.as_uuid(),
        fixture.target.actor.user_id(),
        source(schema),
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
    (fixture, desk, binding.as_uuid(), version.as_uuid())
}

async fn insert_active_webhook(
    pool: &sqlx::PgPool,
    company: Uuid,
    desk: Option<Uuid>,
    binding: Uuid,
    slug: &str,
    max_runs_per_minute: i32,
) -> Uuid {
    let id = Uuid::new_v4();
    let endpoint_key = format!("wh_{}_{}", id.simple(), "0123456789");
    sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          encrypted_primary_secret, status, max_runs_per_minute) \
         VALUES ($1, $2, $3, $4, $5, $6, 'stripe_v1', $7, 'active', $8)",
    )
    .bind(id)
    .bind(company)
    .bind(desk)
    .bind(binding)
    .bind(slug)
    .bind(endpoint_key)
    .bind(VALID_ENVELOPE_PRIMARY)
    .bind(max_runs_per_minute)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn insert_active_watcher(
    pool: &sqlx::PgPool,
    company: Uuid,
    desk: Option<Uuid>,
    binding: Uuid,
    slug: &str,
    max_runs_per_minute: i32,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode, status, max_runs_per_minute) \
         VALUES ($1, $2, $3, $4, $5, 'http_operation', 'hubspot', 'list_deals', \
                 'item_collection', 'active', $6)",
    )
    .bind(id)
    .bind(company)
    .bind(desk)
    .bind(binding)
    .bind(slug)
    .bind(max_runs_per_minute)
    .execute(pool)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn trigger_schema_constraints_enforce_composite_fk_tenancy_and_state_machine_checks() {
    let (f_a, desk_a, binding_a, version_a) = seed_company_with_desk(false).await;
    let (f_b, desk_b, binding_b, _) = seed_company_with_desk(false).await;
    let other_desk_a = channel(&f_a, "other-desk").await;
    let pool = f_a.persistence.pool();

    // 1. Cross-company binding FK rejected on both tables.
    let err = sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, status) \
         VALUES ($1, $2, $3, $4, 'cross-co', $5, 'stripe_v1', 'paused')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_b)
    .bind(binding_b)
    .bind(VALID_ENDPOINT_KEY)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );

    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode) \
         VALUES ($1, $2, $3, $4, 'cross-co-w', 'http_operation', 'stripe', 'list', 'whole_snapshot_hash')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_b)
    .bind(binding_b)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );

    // 2. Mismatched channel_id vs binding's channel_id rejected on both tables.
    let err = sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, status) \
         VALUES ($1, $2, $3, $4, 'wrong-desk', $5, 'stripe_v1', 'paused')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(other_desk_a)
    .bind(binding_a)
    .bind(VALID_ENDPOINT_KEY)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );

    // NULL channel_id (company-wide) against a desk-scoped binding rejected by binding_scope_fk.
    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode) \
         VALUES ($1, $2, NULL, $3, 'scope-mismatch', 'http_operation', 'stripe', 'list', 'whole_snapshot_hash')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(binding_a)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );

    // 3. Principal-scoped binding rejected by composite FKs (principal bindings have company_wide=false, channel_id=NULL).
    let agent_id = Uuid::new_v4();
    let agent_principal = Uuid::new_v4();
    let agent_slug = format!("bot-{}", &agent_id.simple().to_string()[..8]);
    let created_by =
        serde_json::to_value(crate::entities::creation::CreationProvenance::system()).unwrap();
    sqlx::query(
        "INSERT INTO agents (id, company_id, name, slug, created_by) \
         VALUES ($1, $2, 'Trigger Test Agent', $3, $4)",
    )
    .bind(agent_id)
    .bind(f_a.target.company.as_uuid())
    .bind(&agent_slug)
    .bind(&created_by)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO principals (id, company_id, kind, agent_id, display_label) \
         VALUES ($1, $2, 'agent', $3, 'Trigger Test Agent')",
    )
    .bind(agent_principal)
    .bind(f_a.target.company.as_uuid())
    .bind(agent_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO addresses (company_id, slug, target_kind, principal_id, is_primary) \
         VALUES ($1, $2, 'principal', $3, true)",
    )
    .bind(f_a.target.company.as_uuid())
    .bind(&agent_slug)
    .bind(agent_principal)
    .execute(pool)
    .await
    .unwrap();
    let principal_binding = bind(
        &f_a.persistence,
        f_a.target.company.as_uuid(),
        f_a.target.actor.user_id(),
        VersionId::new(version_a),
        RelatedAssociation::Principal(crate::entities::transport::PrincipalId::new(
            agent_principal,
        )),
        None,
    )
    .await;
    let err = sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, status) \
         VALUES ($1, $2, NULL, $3, 'principal-wh', $4, 'stripe_v1', 'paused')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(principal_binding.as_uuid())
    .bind(VALID_ENDPOINT_KEY)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );
    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode) \
         VALUES ($1, $2, NULL, $3, 'principal-cw', 'http_operation', 'stripe', 'list', 'whole_snapshot_hash')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(principal_binding.as_uuid())
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_foreign_key_violation(),
        "{err}"
    );

    // 4. Active webhook without encrypted_primary_secret rejected; plaintext/enc:v1 secret rejected;
    //    secondary without expiry or without primary rejected.
    for (status, primary, secondary, sec_exp) in [
        ("active", None, None, None),
        ("paused", Some("plaintext-secret"), None, None),
        ("paused", Some("enc:v1:legacy"), None, None),
        (
            "paused",
            Some(VALID_ENVELOPE_PRIMARY),
            Some(VALID_ENVELOPE_SECONDARY),
            None,
        ),
        (
            "paused",
            None,
            Some(VALID_ENVELOPE_SECONDARY),
            Some(chrono::Utc::now()),
        ),
    ] {
        let err = sqlx::query(
            "INSERT INTO workflow_webhook_triggers \
             (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
              status, encrypted_primary_secret, encrypted_secondary_secret, secondary_expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 'stripe_v1', $7, $8, $9, $10)",
        )
        .bind(Uuid::new_v4())
        .bind(f_a.target.company.as_uuid())
        .bind(desk_a)
        .bind(binding_a)
        .bind(format!("bad-sec-{}", Uuid::new_v4().simple()))
        .bind(format!("key_{}_01234567", Uuid::new_v4().simple()))
        .bind(status)
        .bind(primary)
        .bind(secondary)
        .bind(sec_exp)
        .execute(pool)
        .await
        .unwrap_err();
        assert!(
            err.as_database_error().unwrap().is_check_violation(),
            "{status:?} {primary:?}: {err}"
        );
    }

    // 5. Backoff state-machine, paused-watcher lease, negative counter, JSONB typeof, and interval bounds.
    let err = sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          status, backoff_until) \
         VALUES ($1, $2, $3, $4, 'bad-backoff', $5, 'stripe_v1', 'error_backoff', NULL)",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_a)
    .bind(binding_a)
    .bind(VALID_ENDPOINT_KEY)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_check_violation(),
        "{err}"
    );

    let err = sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          filter_rules, status) \
         VALUES ($1, $2, $3, $4, 'bad-json', $5, 'stripe_v1', '{}'::jsonb, 'paused')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_a)
    .bind(binding_a)
    .bind(VALID_ENDPOINT_KEY)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_check_violation(),
        "{err}"
    );

    // Paused watcher holding a lease rejected.
    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode, status, lease_owner_worker_id, lease_generation, lease_expires_at) \
         VALUES ($1, $2, $3, $4, 'paused-lease', 'mcp_tool', 'linear', 'list_issues', \
                 'item_collection', 'paused', $5, $6, now() + interval '1 minute')",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_a)
    .bind(binding_a)
    .bind(Uuid::new_v4())
    .bind(Uuid::new_v4())
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_check_violation(),
        "{err}"
    );

    // Watcher interval < 300s rejected.
    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode, check_interval_seconds) \
         VALUES ($1, $2, $3, $4, 'too-fast', 'mcp_tool', 'linear', 'list_issues', \
                 'item_collection', 60)",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_a)
    .bind(binding_a)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_check_violation(),
        "{err}"
    );

    // Negative failure counter rejected.
    let err = sqlx::query(
        "INSERT INTO workflow_change_watchers \
         (id, company_id, channel_id, workflow_binding_id, slug, source_kind, connection_slug, \
          operation_name, diff_mode, consecutive_auth_failures) \
         VALUES ($1, $2, $3, $4, 'neg-fail', 'mcp_tool', 'linear', 'list_issues', \
                 'item_collection', -1)",
    )
    .bind(Uuid::new_v4())
    .bind(f_a.target.company.as_uuid())
    .bind(desk_a)
    .bind(binding_a)
    .execute(pool)
    .await
    .unwrap_err();
    assert!(
        err.as_database_error().unwrap().is_check_violation(),
        "{err}"
    );
    let _ = f_b;
}

struct DenySandboxPolicy;

#[async_trait]
impl CompanyExecutionPolicy for DenySandboxPolicy {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(false)
    }
}

#[tokio::test]
async fn trigger_admission_spine_admits_replays_enforces_atomic_burst_concurrency_and_refusals() {
    let (f, desk, binding, version) = seed_company_with_desk(true).await;
    let p = f.persistence.clone();
    let pool = p.pool();
    let service = TriggerAdmissionService::new(admission(&p), p.clone());

    let webhook_id = insert_active_webhook(
        pool,
        f.target.company.as_uuid(),
        Some(desk),
        binding,
        "stripe-in",
        2,
    )
    .await;
    let watcher_id = insert_active_watcher(
        pool,
        f.target.company.as_uuid(),
        Some(desk),
        binding,
        "crm-watch",
        10,
    )
    .await;

    // 1. Schema mismatch recorded on trigger without admitting any run.
    let mismatch = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::Webhook,
            trigger_row_id: webhook_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("wh-bad-schema").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"wrong": 1}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert_eq!(
        mismatch,
        ExternalAdmissionOutcome::Refused(TriggerRefusalReason::SchemaMismatch)
    );
    let last_refusal: Option<String> = sqlx::query_scalar(
        "SELECT last_refusal_code FROM workflow_webhook_triggers WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(webhook_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(last_refusal.as_deref(), Some("schema_mismatch"));

    // 2. Competing-claimants burst race: 5 concurrent callers against max_runs_per_minute = 2
    //    must admit EXACTLY 2 runs and refuse 3 with RateLimited.
    let mut handles = Vec::new();
    for i in 0..5 {
        let svc = TriggerAdmissionService::new(admission(&p), p.clone());
        let company = f.target.company;
        handles.push(tokio::spawn(async move {
            svc.admit_external(ExternalTriggerAdmissionRequest {
                company_id: company,
                trigger_kind: WorkflowTriggerKind::Webhook,
                trigger_row_id: webhook_id,
                firing_id: Uuid::new_v4(),
                idempotency_key: IdempotencyKey::parse(format!("wh-burst-{i}")).unwrap(),
                correlation_id: CorrelationId::new(),
                input: json!({"event_type": "invoice.paid"}),
                delivery_policy: DeliveryPolicy::Deliver,
                delivery_lease: None,
                watcher_lease: None,
            })
            .await
            .unwrap()
        }));
    }
    let mut admitted_runs = Vec::new();
    let mut rate_limited = 0usize;
    let mut first_key_and_firing = None;
    for (idx, handle) in handles.into_iter().enumerate() {
        match handle.await.unwrap() {
            ExternalAdmissionOutcome::Admitted(run) => {
                admitted_runs.push(run);
                if first_key_and_firing.is_none() {
                    first_key_and_firing = Some((idx, run));
                }
            }
            // Finding 03 #3: a rate limit defers rather than refuses.
            ExternalAdmissionOutcome::Deferred(TriggerRefusalReason::RateLimited) => {
                rate_limited += 1;
            }
            other => panic!("unexpected burst outcome: {other:?}"),
        }
    }
    assert_eq!(
        admitted_runs.len(),
        2,
        "burst cap must admit exactly 2 runs"
    );
    assert_eq!(rate_limited, 3, "burst cap must refuse 3 excess calls");
    let firing_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_external_trigger_firings \
         WHERE company_id = $1 AND trigger_kind = 'webhook' AND trigger_id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(webhook_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(firing_rows, 2);

    // 3. Exact idempotent replay succeeds even while the trigger is saturated at 2/2 AND even
    //    after the trigger is paused!
    let replay_delivery = Uuid::new_v4();
    let watcher_admitted = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher_id,
            firing_id: replay_delivery,
            idempotency_key: IdempotencyKey::parse("cw-replay-1").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "deal.created"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    let ExternalAdmissionOutcome::Admitted(watcher_run) = watcher_admitted else {
        panic!("expected watcher run, got {watcher_admitted:?}");
    };
    // Lower watcher burst cap to 1 so it is now saturated, and verify direct WorkflowService::admit
    // replay still returns Replayed(watcher_run) even after pausing the watcher.
    sqlx::query(
        "UPDATE workflow_change_watchers SET max_runs_per_minute = 1, status = 'paused' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(watcher_id)
    .execute(pool)
    .await
    .unwrap();
    let direct_replay = admission(&p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: f.target.company,
            actor: f.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            trigger: TriggerRef::new(
                f.target.company,
                TriggerId::new(replay_delivery),
                TriggerSource::ChangeWatch {
                    watcher_id: ChangeWatcherId::new(watcher_id),
                    poll_id: ChangeWatchPollId::new(replay_delivery),
                },
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: WorkflowBindingId::new(binding),
            idempotency_key: IdempotencyKey::parse("cw-replay-1").unwrap(),
            input: json!({"event_type": "deal.created"}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    assert_eq!(direct_replay, AdmissionResult::Replayed(watcher_run));

    // Re-activate watcher with higher burst cap to test company concurrency ceiling (3 active runs exist).
    sqlx::query(
        "UPDATE workflow_change_watchers SET max_runs_per_minute = 10, status = 'active' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(watcher_id)
    .execute(pool)
    .await
    .unwrap();
    let own = |trigger_runs| OwnWorkLimits {
        trigger_runs,
        ..OwnWorkLimits::NONE
    };
    let (operator, company) = (f.target.actor.user_id(), f.target.company.as_uuid());
    p.set_own_work_limits(operator, company, own(Some(3))).await;
    let concurrency_refused = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("cw-over-concurrency").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "deal.updated"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert_eq!(
        concurrency_refused,
        ExternalAdmissionOutcome::Deferred(TriggerRefusalReason::BudgetExceeded)
    );
    p.set_own_work_limits(operator, company, own(None)).await;

    // 4. Sandbox policy blocks admission and records `sandbox_blocked`.
    let sandbox_service =
        TriggerAdmissionService::new(admission(&p), p.clone()).with_policy(DenySandboxPolicy);
    let blocked = sandbox_service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("cw-sandbox").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "deal.updated"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert_eq!(
        blocked,
        ExternalAdmissionOutcome::Refused(TriggerRefusalReason::SandboxBlocked)
    );

    // 5. Paused binding refuses with BindingPaused.
    sqlx::query(
        "UPDATE workflow_bindings SET active = false, activated_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(binding)
    .execute(pool)
    .await
    .unwrap();
    let paused = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: watcher_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("cw-binding-paused").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "deal.updated"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert_eq!(
        paused,
        ExternalAdmissionOutcome::Refused(TriggerRefusalReason::BindingPaused)
    );

    // Re-activate binding, then revoke run_as membership -> ActorInactive.
    sqlx::query(
        "UPDATE workflow_bindings SET active = true, activated_at = clock_timestamp() \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(binding)
    .execute(pool)
    .await
    .unwrap();
    // Create a second admin user, bind a second active binding running as them, attach an active
    // watcher, then remove them through the real CompanyInvitePersistence::remove_member path.
    let secondary_user = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash) VALUES ($1, $2, $3, 'hash')",
    )
    .bind(secondary_user)
    .bind(format!("temp-admin-{}", secondary_user.simple()))
    .bind(format!(
        "temp-admin-{}@example.com",
        secondary_user.simple()
    ))
    .execute(pool)
    .await
    .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        pool,
        f.target.company,
        secondary_user,
        crate::entities::company_member::CompanyAccessRole::Admin,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    let admin_binding = bind(
        &p,
        f.target.company.as_uuid(),
        f.target.actor.user_id(),
        VersionId::new(version),
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
        Some(secondary_user),
    )
    .await;
    let admin_watcher_id = insert_active_watcher(
        pool,
        f.target.company.as_uuid(),
        Some(desk),
        admin_binding.as_uuid(),
        "retired-actor-watch",
        10,
    )
    .await;
    crate::use_cases::company_invite::CompanyInvitePersistence::remove_member(
        &p,
        crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.target.actor.user_id(),
            company_id: f.target.company.as_uuid(),
            member_user_id: secondary_user,
        },
    )
    .await
    .unwrap();
    let inactive_actor = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::ChangeWatch,
            trigger_row_id: admin_watcher_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("cw-actor-inactive").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "deal.updated"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert_eq!(
        inactive_actor,
        ExternalAdmissionOutcome::Refused(TriggerRefusalReason::ActorInactive)
    );
    let last_code: Option<String> = sqlx::query_scalar(
        "SELECT last_refusal_code FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(f.target.company.as_uuid())
    .bind(admin_watcher_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(last_code.as_deref(), Some("actor_inactive"));

    // 6. Direct admission rejects Thread/Principal associations for Webhook source with NotFound.
    let bad_assoc = admission(&p)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: f.target.company,
            actor: f.target.actor,
            association: RelatedAssociation::Thread {
                target: AddressTarget::Desk(desk),
                thread_id: RelatedThreadId::new(Uuid::new_v4()),
            },
            trigger: TriggerRef::new(
                f.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Webhook {
                    trigger_id: WebhookTriggerId::new(webhook_id),
                    delivery_id: WebhookDeliveryId::new(Uuid::new_v4()),
                },
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: WorkflowBindingId::new(binding),
            idempotency_key: IdempotencyKey::parse("wh-bad-assoc").unwrap(),
            input: json!({"event_type": "invoice.paid"}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await;
    assert!(
        matches!(bad_assoc, Err(AppError::NotFound(_))),
        "{bad_assoc:?}"
    );

    // 7. Company-wide external trigger (`channel_id IS NULL`, `RelatedAssociation::Company`) admits cleanly.
    let company_binding = bind(
        &p,
        f.target.company.as_uuid(),
        f.target.actor.user_id(),
        VersionId::new(version),
        RelatedAssociation::Company,
        None,
    )
    .await;
    let company_wh_id = insert_active_webhook(
        pool,
        f.target.company.as_uuid(),
        None,
        company_binding.as_uuid(),
        "company-wide-hook",
        10,
    )
    .await;
    let company_outcome = service
        .admit_external(ExternalTriggerAdmissionRequest {
            company_id: f.target.company,
            trigger_kind: WorkflowTriggerKind::Webhook,
            trigger_row_id: company_wh_id,
            firing_id: Uuid::new_v4(),
            idempotency_key: IdempotencyKey::parse("wh-company-wide-1").unwrap(),
            correlation_id: CorrelationId::new(),
            input: json!({"event_type": "company.alert"}),
            delivery_policy: DeliveryPolicy::Deliver,
            delivery_lease: None,
            watcher_lease: None,
        })
        .await
        .unwrap();
    assert!(
        matches!(company_outcome, ExternalAdmissionOutcome::Admitted(_)),
        "expected company-wide webhook admission, got {company_outcome:?}"
    );
}
