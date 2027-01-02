use super::*;
use crate::application::workflow::{polling::*, worker::*};
use tokio_util::sync::CancellationToken;

#[path = "fairness_acceptance_tests.rs"]
mod acceptance_tests;

async fn denied(p: &PostgresPersistence, scope: ActivationRequest, requester: WorkflowWorkerId) {
    assert!(
        p.settled()
            .claim_io(scope, requester, lease())
            .await
            .unwrap()
            .is_none()
    );
}
async fn ticket(
    p: &PostgresPersistence,
    company: CompanyId,
) -> (i64, Option<chrono::DateTime<chrono::Utc>>) {
    sqlx::query_as(
        "SELECT ticket,opportunity_until FROM workflow_dispatch_demand WHERE company_id=$1",
    )
    .bind(company.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn workflow_fairness_full_wait_preserves_age_then_protects_quiet_retry() {
    let (f, a) = fixture().await;
    let b = tenant(&f).await;
    let quiet = tenant(&f).await;
    let noise = tenant(&f).await;
    let p = f.persistence();
    p.configure_capacity(WorkflowCapacityPolicy::new(2, 1).unwrap())
        .await
        .unwrap();
    let ca = p
        .settled()
        .claim_io(a, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let cb = p
        .settled()
        .claim_io(admit(&b, "owner").await, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let q = admit(&quiet, "quiet").await;
    let w = worker();
    denied(p, q, w).await;
    let original = ticket(p, q.company).await;
    assert!(original.1.is_none());
    for index in 0..8 {
        denied(p, admit(&noise, &format!("noise-{index}")).await, worker()).await;
        assert_eq!(ticket(p, q.company).await, original);
    }
    let sticky = p.poll_fair(w, 128).await.unwrap();
    assert_eq!(sticky.candidates.len(), 1);
    assert_eq!(sticky.candidates[0].scope, q);
    assert_eq!(sticky.demand, Some(DemandTicket(original.0)));
    // Release immediately after the quiet poll. Refill must protect its next retry.
    finish(p, &ca).await;
    let next_noise = admit(&noise, "refill").await;
    denied(p, next_noise, worker()).await;
    let offered = ticket(p, q.company).await;
    assert!(offered.1.is_some());
    for _ in 0..8 {
        denied(p, next_noise, worker()).await;
    }
    assert_eq!(ticket(p, q.company).await, offered);
    let cq = PostgresPersistence::new(p.pool().clone())
        .settled()
        .claim_io(q, w, lease())
        .await
        .unwrap()
        .unwrap();
    finish(p, &cq).await;
    finish(p, &cb).await;
    assert!(
        p.settled()
            .claim_io(next_noise, worker(), lease())
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn workflow_fairness_open_offer_survives_older_company_becoming_uncapped() {
    let (f, a) = fixture().await;
    let b = tenant(&f).await;
    let c = tenant(&f).await;
    let p = f.persistence();
    p.configure_capacity(WorkflowCapacityPolicy::new(3, 1).unwrap())
        .await
        .unwrap();
    let ca = p
        .settled()
        .claim_io(a, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let a2 = admit(&f, "older-capped").await;
    denied(p, a2, worker()).await;
    assert!(ticket(p, a.company).await.1.is_none());
    let b1 = admit(&b, "quiet").await;
    // Seed supported B demand while the singleton is held, by temporarily filling
    // the remaining global slots with independent real claims.
    let c1 = admit(&c, "owner-c").await;
    let d = tenant(&f).await;
    let cc = p
        .settled()
        .claim_io(c1, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let cd = p
        .settled()
        .claim_io(admit(&d, "owner-d").await, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let bw = worker();
    denied(p, b1, bw).await;
    finish(p, &cc).await;
    let c2 = admit(&c, "refill").await;
    denied(p, c2, worker()).await;
    let offered = ticket(p, b1.company).await;
    assert!(offered.1.is_some());
    finish(p, &ca).await; // Older A now eligible; B still owns the opportunity.
    denied(p, a2, worker()).await;
    assert_eq!(ticket(p, b1.company).await, offered);
    assert!(ticket(p, a.company).await.1.is_none());
    let quiet = p
        .settled()
        .claim_io(b1, bw, lease())
        .await
        .unwrap()
        .unwrap();
    finish(p, &quiet).await;
    finish(p, &cd).await;
    assert!(
        p.settled()
            .claim_io(a2, worker(), lease())
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn workflow_fairness_abandoned_offer_and_stale_withdrawal_are_bounded() {
    let (f, a) = fixture().await;
    let b = tenant(&f).await;
    let quiet = tenant(&f).await;
    let noise = tenant(&f).await;
    let p = f.persistence();
    p.configure_capacity(WorkflowCapacityPolicy::new(2, 1).unwrap())
        .await
        .unwrap();
    let ca = p
        .settled()
        .claim_io(a, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let cb = p
        .settled()
        .claim_io(admit(&b, "owner").await, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let q = admit(&quiet, "abandoned").await;
    let qw = worker();
    denied(p, q, qw).await;
    let old = ticket(p, q.company).await.0;
    let n = admit(&noise, "next").await;
    denied(p, n, worker()).await;
    p.withdraw_demand(worker(), DemandTicket(old))
        .await
        .unwrap();
    assert_eq!(ticket(p, q.company).await.0, old);
    finish(p, &ca).await;
    denied(p, n, worker()).await;
    sqlx::query("UPDATE workflow_dispatch_demand SET opportunity_until=clock_timestamp()-interval '1 second' WHERE ticket=$1")
        .bind(old).execute(p.pool()).await.unwrap();
    denied(p, n, worker()).await; // Retire expired offer, never recycle its old age.
    let cn = p
        .settled()
        .claim_io(n, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    denied(p, q, qw).await;
    let replacement = ticket(p, q.company).await.0;
    assert!(replacement > old);
    p.withdraw_demand(qw, DemandTicket(old)).await.unwrap();
    assert_eq!(ticket(p, q.company).await.0, replacement);
    finish(p, &cn).await;
    finish(p, &cb).await;
    assert!(
        p.settled()
            .claim_io(q, qw, lease())
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn workflow_fairness_worker_traversals_and_finite_horizons_are_independent() {
    let (f, first) = fixture().await;
    let other = tenant(&f).await;
    let second = admit(&other, "other").await;
    let p = f.persistence();
    let workers = [worker(), worker()];
    for w in workers {
        let a = p.poll_fair(w, 1).await.unwrap();
        let b = p.poll_fair(w, 1).await.unwrap();
        let mut found = vec![a.candidates[0].scope.company, b.candidates[0].scope.company];
        found.sort_by_key(|company| company.as_uuid());
        let mut expected = vec![first.company, second.company];
        expected.sort_by_key(|company| company.as_uuid());
        assert_eq!(found, expected);
    }
    // New work at EXACT horizon is deferred; it cannot fill the current epoch.
    let new = admit(&f, "new").await;
    sqlx::query("UPDATE background_tasks SET created_at=(SELECT horizon FROM workflow_poll_companies WHERE worker_id=$2 AND company_id=$3) WHERE id=$1")
        .bind(new.job.0).bind(workers[0].0).bind(first.company.as_uuid()).execute(p.pool()).await.unwrap();
    // Select this exact tenant and remove the UUID cursor as an alternative filter.
    sqlx::query("UPDATE workflow_poll_workers SET after_company=$2 WHERE worker_id=$1")
        .bind(workers[0].0)
        .bind(second.company.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_poll_companies SET after_job=NULL WHERE worker_id=$1 AND company_id=$2",
    )
    .bind(workers[0].0)
    .bind(first.company.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let epoch = p.poll_fair(workers[0], 128).await.unwrap();
    assert!(!epoch.candidates.is_empty());
    assert!(
        epoch
            .candidates
            .iter()
            .all(|c| c.scope.company == first.company)
    );
    assert!(!epoch.candidates.iter().any(|c| c.scope == new));
    let mut seen = false;
    for _ in 0..8 {
        seen |= p
            .poll_fair(workers[0], 128)
            .await
            .unwrap()
            .candidates
            .iter()
            .any(|c| c.scope == new);
    }
    assert!(seen);
    // Simultaneously revive two stale cursor owners; cleanup must skip their locks.
    sqlx::query("UPDATE workflow_poll_workers SET touched_at=clock_timestamp()-interval '2 days'")
        .execute(p.pool())
        .await
        .unwrap();
    let barrier = Barrier::new(2);
    let poll = |w| {
        let barrier = &barrier;
        async move {
            barrier.wait().await;
            p.poll_fair(w, 1).await
        }
    };
    let (a, b) = tokio::join!(poll(workers[0]), poll(workers[1]));
    assert!(a.is_ok() && b.is_ok());
}

#[path = "fairness_worker_tests.rs"]
mod worker_tests;

#[tokio::test]
async fn workflow_fairness_invalid_offer_is_cleaned_before_older_invalid_history() {
    let (f, a) = fixture().await;
    let b = tenant(&f).await;
    let quiet = tenant(&f).await;
    let noise = tenant(&f).await;
    let newer = tenant(&f).await;
    let p = f.persistence();
    // Reserve historical ticket numbers without constructing unrelated executions.
    sqlx::query("SELECT setval(pg_get_serial_sequence('workflow_dispatch_demand','ticket'),100)")
        .execute(p.pool())
        .await
        .unwrap();
    p.configure_capacity(WorkflowCapacityPolicy::new(2, 1).unwrap())
        .await
        .unwrap();
    let ca = p
        .settled()
        .claim_io(a, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    p.settled()
        .claim_io(admit(&b, "owner").await, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let q = admit(&quiet, "will-be-ineligible").await;
    denied(p, q, worker()).await;
    let n = admit(&noise, "abandoned-next").await;
    denied(p, n, worker()).await;
    finish(p, &ca).await;
    denied(p, n, worker()).await;
    assert!(ticket(p, q.company).await.1.is_some());
    // Simulate retained metadata whose runs and jobs no longer exist (deleted companies take
    // their demand rows with them through `workflow_dispatch_demand_company_fk`). The offered
    // invalid row follows more than the cleanup batch; all rows satisfy the schema.
    let owner: Uuid = sqlx::query_scalar("SELECT user_id FROM companies WHERE id=$1")
        .bind(q.company.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
    let mut stale = Vec::new();
    for old in 1..=33_i64 {
        let company = Uuid::new_v4();
        stale.push(company);
        crate::adapters::persistence::test_support::insert_company_with_owner(
            p.pool(),
            company,
            "Stale demand",
            &format!("stale-demand-{}", company.simple()),
            owner,
        )
        .await;
        sqlx::query("INSERT INTO workflow_dispatch_demand (company_id,ticket,worker_id,run_id,execution_id,job_id) OVERRIDING SYSTEM VALUE VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(company).bind(old).bind(Uuid::new_v4()).bind(Uuid::new_v4())
            .bind(Uuid::new_v4()).bind(Uuid::new_v4()).execute(p.pool()).await.unwrap();
    }
    sqlx::query(
        "UPDATE background_tasks SET run_at=clock_timestamp()+interval '1 hour' WHERE id=$1",
    )
    .bind(q.job.0)
    .execute(p.pool())
    .await
    .unwrap();
    let fresh = admit(&newer, "newer").await;
    denied(p, fresh, worker()).await; // Must not unique-violate and roll back cleanup.
    assert!(ticket(p, n.company).await.1.is_some());
    sqlx::query("UPDATE workflow_dispatch_demand SET opportunity_until=clock_timestamp()-interval '1 second' WHERE company_id=$1")
        .bind(n.company.as_uuid()).execute(p.pool()).await.unwrap();
    denied(p, fresh, worker()).await;
    assert!(
        p.settled()
            .claim_io(fresh, worker(), lease())
            .await
            .unwrap()
            .is_some()
    );
    // Leave no stale companies behind in the shared database; their demand rows cascade.
    sqlx::query("DELETE FROM companies WHERE id = ANY($1)")
        .bind(&stale)
        .execute(p.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn workflow_a3_sticky_due_witness_checks_the_actual_owned_hint() {
    use crate::adapters::persistence::workflow::tests::meta_w4_peer_tests::contenders::scheduler::Position;
    use crate::application::workflow::worker::fixture_observation::{DispatchOrigin, Selection};
    use chrono::{DateTime, Utc};
    let (f, incumbent) = fixture().await;
    let p = f.persistence();
    p.configure_capacity(WorkflowCapacityPolicy::new(2, 1).unwrap())
        .await
        .unwrap();
    let held = p
        .settled()
        .claim_io(incumbent, worker(), lease())
        .await
        .unwrap()
        .unwrap();
    let filler = tenant(&f).await;
    let filler_claim = p
        .settled()
        .claim_io(
            admit(&filler, "a3-sticky-capacity-filler").await,
            worker(),
            lease(),
        )
        .await
        .unwrap()
        .unwrap();
    let quiet = tenant(&f).await;
    let scope = admit(&quiet, "a3-sticky-witness").await;
    let requester = worker();
    denied(p, scope, requester).await;
    let owned = DemandTicket(ticket(p, scope.company).await.0);
    let due: DateTime<Utc> = sqlx::query_scalar(
        "UPDATE background_tasks SET meta_financial_retry_at=clock_timestamp()+interval '1 second'
          WHERE (company_id,workflow_execution_id,id)=($1,$2,$3) RETURNING meta_financial_retry_at",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let select = |page, candidate| Selection {
        worker: requester,
        page,
        candidate,
        origin: DispatchOrigin::Page {
            demand: Some(owned),
        },
        chain_left: 16,
        chain_time: Duration::from_millis(50),
        selected: Instant::now(),
        selected_utc: Utc::now(),
    };
    let page = p.poll_fair(requester, 16).await.unwrap();
    assert_eq!(page.demand, Some(owned));
    assert_eq!(page.candidates.len(), 1);
    let selected = select(1, page.candidates[0]);
    assert_eq!(selected.candidate.scope, scope);
    assert!(selected.selected_utc < due);
    assert!(
        Position::read(p, selected)
            .await
            .unwrap_err()
            .contains("not due")
    );
    eprintln!(
        "R47 actual supported demand {owned:?} returned the otherwise pending position before its committed retry due"
    );
    finish(p, &held).await;
    tokio::time::sleep((due - Utc::now()).to_std().unwrap_or_default() + Duration::from_millis(10))
        .await;
    let later = p.poll_fair(requester, 16).await.unwrap();
    assert_eq!(later.demand, Some(owned));
    assert_eq!(later.candidates.as_slice(), page.candidates.as_slice());
    Position::read(p, select(2, later.candidates[0]))
        .await
        .unwrap();
    let claim = p
        .settled()
        .claim_io(scope, requester, lease())
        .await
        .unwrap()
        .unwrap();
    finish(p, &claim).await;
    finish(p, &filler_claim).await;
}
