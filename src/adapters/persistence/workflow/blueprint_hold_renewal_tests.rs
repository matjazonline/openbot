//! `blueprint_apply_hold_` (plan 10 p05 B1, gate `10B-P05-D1` r4 test (a), COORDINATION
//! `10B-C006` items 1 and 4): a lease renewal that starts just after an apply takes the company
//! row, and so waits out the apply's whole hold, still renews within its own bound.
//!
//! The holder stands in for the apply at its worst: it keeps the row to the hard end
//! `HoldLimits::PRODUCTION` gives plus the stop after it that `HoldLimits::after_end` allows, and
//! then rolls back. That no apply keeps it longer is the
//! department-side `blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end`.
use super::*;
use crate::adapters::persistence::blueprint_apply::HoldLimits;

#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_a_renewal_behind_a_whole_hold_renews_and_the_step_survives() {
    let (f, scope) = fixture().await;
    let p = f.persistence();
    // The production lease (`infra::workflow::LEASE`), whose renewal attempt is bounded at 2 s.
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    assert_eq!(lease.attempt_bound(), Duration::from_secs(2));
    let claim = p
        .settled()
        .claim_io(scope, worker(), lease)
        .await
        .unwrap()
        .unwrap();
    let mut holder = p.pool().begin().await.unwrap();
    let holder_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *holder)
        .await
        .unwrap();
    // The row `lock_team` and the action transaction take first.
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(scope.company.as_uuid())
        .execute(&mut *holder)
        .await
        .unwrap();
    let locked_at = std::time::Instant::now();
    let renewal = tokio::spawn({
        let p = p.clone();
        async move {
            let started = std::time::Instant::now();
            let renewed = p.renew_io(claim.fence, lease).await;
            (renewed, started.elapsed())
        }
    });
    // The renewal is queued behind the holder before the hold runs out.
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                 WHERE datname = current_database() AND $1 = ANY(pg_blocking_pids(pid)))",
            )
            .bind(holder_pid)
            .fetch_one(p.pool())
            .await
            .unwrap();
            if blocked {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the renewal waits on the company row");
    // To the end and the stop after it that the other hold tests allow (B1-R1-F4).
    tokio::time::sleep(
        (HoldLimits::PRODUCTION.end() + HoldLimits::after_end())
            .saturating_sub(locked_at.elapsed()),
    )
    .await;
    holder.rollback().await.unwrap();
    let released = locked_at.elapsed();
    let (renewed, waited) = renewal.await.unwrap();
    let window = renewed.unwrap();
    assert!(window.is_some(), "the renewal renews");
    eprintln!(
        "blueprint_apply_hold renewal: row released at {released:?}, renewal done in {waited:?}, \
         {:?} left of its {:?} bound",
        lease.attempt_bound().saturating_sub(waited),
        lease.attempt_bound()
    );
    assert!(waited < lease.attempt_bound(), "{waited:?}");
    // The step still owns its lease.
    assert!(p.validate_io(claim.fence, lease).await.unwrap());
}
