//! Finding 03 #15: the delivery claim ranks a bounded candidate set per company, and competing
//! claimers still share one company's backlog. Each test owns its database, because a claim takes
//! due rows from every company.

use std::collections::HashSet;
use std::time::Duration;

use serde_json::json;

use super::*;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::test_support::{OwnDatabase, create_channel, own_database};
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::persistence::workflow::webhook_deliveries::{
    CLAIM_PENDING_SQL, PRUNE_TO_DEDUP_BOUND_SQL,
};
use crate::application::ports::channel::ChannelWrite;
use crate::application::transport::WorkerId;
use crate::application::workflow::triggers_admin::{
    CreateWebhookTriggerInput, ExternalTriggersAdminStore, TriggerAuthoringScope,
};
use crate::application::workflow::webhook_trigger::WebhookDeliveryQueue;
use crate::application::workflow::{RelatedAssociation, RelatedChannelId};
use crate::domain::workflow::{TriggerSlug, WebhookVerifierKind};

/// A company with a desk, a bound workflow and one webhook trigger; returns (company, trigger).
async fn company_with_trigger(p: &PostgresPersistence, name: &str) -> (Uuid, Uuid) {
    let owner = p
        .create_user(name, &format!("{name}@example.test"), "test-password-hash")
        .await
        .unwrap();
    let company = CompanyPersistence::create(
        p,
        owner.id,
        CompanyWrite {
            name: name.into(),
            slug: format!("{name}-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk = create_channel(
        p,
        company.id,
        ChannelWrite {
            name: format!("{name} desk"),
            slug: "queue-desk".into(),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let version = publish(p, company.id, owner.id, source(None)).await;
    let binding = bind(
        p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
        None,
    )
    .await;
    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(company.id),
        allow_company_wide: true,
        authorized_desk_ids: vec![desk.id],
    };
    let created = p
        .create_webhook(
            &scope,
            CreateWebhookTriggerInput {
                workflow_binding_id: binding,
                slug: TriggerSlug::parse(format!("{name}-hook")).unwrap(),
                verifier_kind: WebhookVerifierKind::GitHubSha256,
                verifier_config: json!({}),
                filter_rules: json!([]),
                input_projection: json!({}),
                idempotency_key_path: None,
                max_runs_per_minute: 60,
            },
        )
        .await
        .unwrap();
    (company.id, created.trigger.id.as_uuid())
}

/// `count` deliveries with `status`, received `age_seconds` ago plus one second per row (row 1 is
/// the newest), due now.
async fn seed(
    pool: &sqlx::PgPool,
    (company, trigger): (Uuid, Uuid),
    count: i32,
    status: &str,
    age_seconds: i32,
) {
    sqlx::query(
        "INSERT INTO workflow_webhook_deliveries \
           (id, company_id, trigger_id, idempotency_key, correlation_id, raw_payload, content_hash, \
            status, available_at, received_at, payload_preview, processed_at) \
         SELECT gen_random_uuid(), $1, $2, $3 || '-' || n, gen_random_uuid(), '\\x7b7d'::bytea, \
                sha256(($3 || n)::bytea), $3, \
                clock_timestamp() - make_interval(secs => $4 + n), \
                clock_timestamp() - make_interval(secs => $4 + n), '{}', \
                CASE WHEN $3 IN ('completed', 'ignored', 'dead_letter') \
                     THEN clock_timestamp() END \
           FROM generate_series(1, $5) AS n",
    )
    .bind(company)
    .bind(trigger)
    .bind(status)
    .bind(f64::from(age_seconds))
    .bind(count)
    .execute(pool)
    .await
    .unwrap();
}

async fn setup() -> Option<(OwnDatabase, PostgresPersistence)> {
    let db = own_database().await?;
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    Some((db, p))
}

async fn claim(p: &PostgresPersistence, limit: i64) -> Vec<(Uuid, Uuid)> {
    p.claim_pending(WorkerId::random(), Duration::from_secs(60), limit)
        .await
        .unwrap()
        .into_iter()
        .map(|claimed| (claimed.company_id.as_uuid(), claimed.delivery_id.as_uuid()))
        .collect()
}

/// A company with a long backlog does not hold back another company's single due row.
#[tokio::test]
async fn webhook_claims_rank_each_companys_oldest_row_first() {
    let Some((db, p)) = setup().await else {
        return;
    };
    let busy = company_with_trigger(&p, "busy").await;
    let quiet = company_with_trigger(&p, "quiet").await;
    // The busy company's 300 rows are all older than the quiet company's one.
    seed(&db.pool, busy, 300, "pending", 100).await;
    seed(&db.pool, quiet, 1, "pending", 1).await;

    let claimed = claim(&p, 8).await;
    assert_eq!(claimed.len(), 8);
    assert_eq!(
        claimed
            .iter()
            .filter(|(company, _)| *company == quiet.0)
            .count(),
        1,
        "the quiet company's row is claimed in the first batch"
    );
}

/// Two claimers at the same moment over one company's backlog both get work, never the same row,
/// and together drain it exactly.
#[tokio::test]
async fn webhook_competing_claims_share_one_companys_backlog() {
    let Some((db, p)) = setup().await else {
        return;
    };
    let only = company_with_trigger(&p, "only").await;
    seed(&db.pool, only, 200, "pending", 10).await;

    // A first claim whose transaction is still open holds its rows locked; a second claim
    // meanwhile skips them and still finds due rows (S5: four batches of candidates per company).
    let mut held = db.pool.begin().await.unwrap();
    let held_ids: Vec<Uuid> = sqlx::query(CLAIM_PENDING_SQL)
        .bind(Uuid::new_v4())
        .bind(60.0_f64)
        .bind(8_i64)
        .fetch_all(&mut *held)
        .await
        .unwrap()
        .iter()
        .map(|row| sqlx::Row::get(row, "id"))
        .collect();
    assert_eq!(held_ids.len(), 8);
    let meanwhile = claim(&p, 8).await;
    assert_eq!(
        meanwhile.len(),
        8,
        "the second claim finds work past the locked rows"
    );
    assert!(meanwhile.iter().all(|(_, id)| !held_ids.contains(id)));
    held.rollback().await.unwrap();

    let (first, second) = tokio::join!(claim(&p, 8), claim(&p, 8));
    let mut seen: HashSet<Uuid> = meanwhile.into_iter().map(|(_, id)| id).collect();
    for (_, id) in first.into_iter().chain(second) {
        assert!(seen.insert(id), "claimed twice: {id}");
    }
    loop {
        let (a, b) = tokio::join!(claim(&p, 8), claim(&p, 8));
        if a.is_empty() && b.is_empty() {
            break;
        }
        for (_, id) in a.into_iter().chain(b) {
            assert!(seen.insert(id), "claimed twice: {id}");
        }
    }
    assert_eq!(seen.len(), 200);
}

/// Evidence for the gate (D12, S5): the plans of the claim and the ingress prune over 100,000
/// retained rows. Printed for the log; the assertions are only that both run.
#[tokio::test]
async fn webhook_queue_query_plans_over_a_large_history() {
    let Some((db, p)) = setup().await else {
        return;
    };
    let busy = company_with_trigger(&p, "plans").await;
    seed(&db.pool, busy, 100_000, "completed", 10).await;
    seed(&db.pool, busy, 2_000, "pending", 1).await;
    sqlx::query(
        "UPDATE workflow_webhook_triggers SET max_dedup_rows = 100000 \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(busy.0)
    .bind(busy.1)
    .execute(&db.pool)
    .await
    .unwrap();
    sqlx::query("ANALYZE workflow_webhook_deliveries")
        .execute(&db.pool)
        .await
        .unwrap();

    let mut tx = db.pool.begin().await.unwrap();
    let claim_plan: Vec<String> = sqlx::query_scalar(&format!(
        "EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) {CLAIM_PENDING_SQL}"
    ))
    .bind(Uuid::new_v4())
    .bind(60.0_f64)
    .bind(8_i64)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    let prune_plan: Vec<String> = sqlx::query_scalar(&format!(
        "EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) {PRUNE_TO_DEDUP_BOUND_SQL}"
    ))
    .bind(busy.0)
    .bind(busy.1)
    .bind(64_i64)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    eprintln!("CLAIM PLAN\n{}", claim_plan.join("\n"));
    eprintln!("PRUNE PLAN\n{}", prune_plan.join("\n"));
    assert!(
        claim_plan
            .iter()
            .any(|line| line.contains("workflow_webhook_deliveries_claim_idx"))
    );
}
