//! B11-D1: supervision keeps the confirmed window through an unconfirmed renewal, against real
//! competing backends. Each renewal's COMMIT stalls on the resolution gate past its deadline,
//! so it returns "not confirmed" with its row locks still held. A 12 s lease: heartbeat 4 s,
//! A = 2 s, R = 1 s, T = 3 s, G = 3.5 s, retries 2 s apart until expiry − T.
use super::resolution_gate::*;
use super::*;
use crate::adapters::persistence::workflow::persistence_bound::recorder::Injected;
use crate::application::workflow::supervise::{StopReason, SupervisedResult, supervise_io};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

const RENEWAL: &str = "OLD.status='processing' AND NEW.status='processing' AND NEW.lock_expires_at > OLD.lock_expires_at";

fn twelve() -> LeasePolicy {
    LeasePolicy::new(Duration::from_secs(12)).unwrap()
}

#[derive(Debug, PartialEq, Eq)]
enum Renewed {
    Window,
    Refused,
    Unconfirmed,
    Other(String),
}

/// The real Postgres port, reporting each renewal's outcome as it returns.
struct Reported {
    p: PostgresPersistence,
    renewals: mpsc::UnboundedSender<Renewed>,
}
#[async_trait]
impl WorkflowLeases for Reported {
    async fn claim_io(
        &self,
        scope: ActivationRequest,
        worker: WorkflowWorkerId,
        policy: LeasePolicy,
    ) -> AppResult<Option<ClaimedWorkflow>> {
        self.p.claim_io(scope, worker, policy).await
    }
    async fn renew_io(
        &self,
        fence: WorkflowFence,
        policy: LeasePolicy,
    ) -> AppResult<Option<LeaseWindow>> {
        let renewed = self.p.renew_io(fence, policy).await;
        let _ = self.renewals.send(match &renewed {
            Ok(Some(_)) => Renewed::Window,
            Ok(None) => Renewed::Refused,
            Err(AppError::DatabaseTimeout(_)) => Renewed::Unconfirmed,
            Err(error) => Renewed::Other(format!("{error:?}")),
        });
        renewed
    }
    async fn validate_io(&self, fence: WorkflowFence, policy: LeasePolicy) -> AppResult<bool> {
        self.p.validate_io(fence, policy).await
    }
    async fn release_io(
        &self,
        fence: WorkflowFence,
        policy: LeasePolicy,
        cause: LeaseReleaseCause,
    ) -> AppResult<bool> {
        self.p.release_io(fence, policy, cause).await
    }
    async fn confirm_suspension(
        &self,
        fence: WorkflowFence,
        wait: crate::domain::workflow::WaitId,
    ) -> AppResult<bool> {
        self.p.confirm_suspension(fence, wait).await
    }
}

/// When the actual handler future was dropped.
struct Dropped(Arc<Mutex<Option<Instant>>>);
impl Drop for Dropped {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = Some(Instant::now());
    }
}

struct Supervised {
    claim: ClaimedWorkflow,
    dropped: Arc<Mutex<Option<Instant>>>,
    renewals: mpsc::UnboundedReceiver<Renewed>,
    result: tokio::task::JoinHandle<SupervisedResult>,
}

/// Claims the job for 12 s and supervises a handler that finishes after `runs`.
async fn supervise(f: &AdmissionFixture, scope: ActivationRequest, runs: Duration) -> Supervised {
    let claim = f
        .persistence()
        .settled()
        .claim_io(scope, worker(), twelve())
        .await
        .unwrap()
        .unwrap();
    let (sender, renewals) = mpsc::unbounded_channel();
    let port = Reported {
        p: f.persistence().clone(),
        renewals: sender,
    };
    let dropped: Arc<Mutex<Option<Instant>>> = Arc::default();
    let flag = Dropped(dropped.clone());
    let handler = async move {
        let _flag = flag;
        tokio::time::sleep(runs).await;
        Ok::<_, WorkflowFailure>(json!({"items":[],"token_count":0,"omitted":0}))
    };
    let supervised = claim.clone();
    let result = tokio::spawn(async move {
        supervise_io(
            &port,
            supervised,
            twelve(),
            Instant::now() + Duration::from_secs(60),
            handler,
            std::future::pending(),
        )
        .await
    });
    Supervised {
        claim,
        dropped,
        renewals,
        result,
    }
}

async fn next(renewals: &mut mpsc::UnboundedReceiver<Renewed>) -> Renewed {
    tokio::time::timeout(HANG_GUARD, renewals.recv())
        .await
        .expect("a renewal returns within the hang guard")
        .expect("supervision is still running")
}

/// (f) Renewals never confirm: supervision stops by its confirmed expiry with the handler
/// already dropped, a competitor cannot claim before that expiry, and the old fence's late
/// completion is refused once the competitor owns attempt 2.
#[tokio::test]
async fn workflow_lease_unconfirmed_renewals_stop_by_expiry_before_any_competitor_claims() {
    let _injected = Injected::mark();
    let (f, scope) = fixture().await;
    let mut gate = Gate::arm(&f, "background_tasks", "UPDATE", RENEWAL, Stall::Commit).await;
    gate.abort_on_release(Abort::Every).await;
    let mut s = supervise(&f, scope, Duration::from_secs(60)).await;
    let old = s.claim.fence;
    let expires = s.claim.window.expires;
    assert_eq!(next(&mut s.renewals).await, Renewed::Unconfirmed);
    assert!(
        s.dropped.lock().unwrap().is_none(),
        "the first unconfirmed renewal keeps the step"
    );
    // A competitor while the window holds: it waits behind the stalled renewal and owns nothing.
    let competitor = f.persistence().claim_io(scope, worker(), twelve()).await;
    assert!(
        matches!(competitor, Ok(None) | Err(AppError::DatabaseTimeout(_))),
        "{competitor:?}"
    );
    let result = tokio::time::timeout(HANG_GUARD, &mut s.result)
        .await
        .expect("supervision stops by its expiry")
        .unwrap();
    assert!(
        matches!(
            result,
            SupervisedResult::Stopped(StopReason::Persistence | StopReason::LeaseLost)
        ),
        "{result:?}"
    );
    // Release may wait out its guard behind the stalled renewal; the handler went first.
    let dropped = s.dropped.lock().unwrap().expect("the handler was dropped");
    assert!(
        dropped <= expires,
        "dropped {:?} after expiry",
        dropped - expires
    );
    while let Ok(renewed) = s.renewals.try_recv() {
        assert_eq!(renewed, Renewed::Unconfirmed);
    }
    gate.drain().await;
    // The stalled renewals aborted: the job is claimable only after the server expiry.
    let claim = loop {
        match f.persistence().claim_io(scope, worker(), twelve()).await {
            Ok(Some(claim)) => break claim,
            Ok(None) | Err(AppError::DatabaseTimeout(_)) => {
                assert!(Instant::now() < expires + HANG_GUARD, "never claimable");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => panic!("{error:?}"),
        }
    };
    assert!(
        Instant::now() >= expires,
        "claimed before the confirmed expiry"
    );
    assert_eq!(claim.fence.attempt, WorkflowAttempt(2));
    let late = f
        .persistence()
        .settled()
        .complete_io(FencedWorkflowResult {
            fence: old,
            output: json!({"items":[],"token_count":0,"omitted":0}),
            policy: twelve(),
        })
        .await;
    assert!(matches!(late, Ok(None)), "{late:?}");
    let rows = attempts(&f, scope).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter().filter(|row| row.status == "processing").count(),
        1
    );
}

/// (g) One renewal is not confirmed and the next lands: the step completes on its one attempt.
#[tokio::test]
async fn workflow_lease_unconfirmed_renewal_then_landed_renewal_completes_one_attempt() {
    let _injected = Injected::mark();
    let (f, scope) = fixture().await;
    let mut gate = Gate::arm(&f, "background_tasks", "UPDATE", RENEWAL, Stall::Commit).await;
    gate.abort_on_release(Abort::Every).await;
    let mut s = supervise(&f, scope, Duration::from_secs(10)).await;
    assert_eq!(next(&mut s.renewals).await, Renewed::Unconfirmed);
    // Abort the stalled renewal, then let later renewals through the open gate.
    gate.drain().await;
    gate.abort_on_release(Abort::Nothing).await;
    assert_eq!(next(&mut s.renewals).await, Renewed::Window);
    let result = tokio::time::timeout(HANG_GUARD, &mut s.result)
        .await
        .expect("the handler finishes")
        .unwrap();
    let SupervisedResult::Ready(result) = result else {
        panic!("{result:?}")
    };
    assert_eq!(result.fence, s.claim.fence);
    let committed = f.persistence().settled().complete_io(result).await.unwrap();
    assert!(committed.is_some());
    let rows = attempts(&f, scope).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "completed");
}

/// (h) The run is cancelled after an unconfirmed renewal, before the retry: the retry is
/// refused, and the handler is dropped with the lease lost and nothing completed.
#[tokio::test]
async fn workflow_lease_unconfirmed_renewal_then_cancelled_run_loses_the_lease() {
    let _injected = Injected::mark();
    let (f, scope) = fixture().await;
    let mut gate = Gate::arm(&f, "background_tasks", "UPDATE", RENEWAL, Stall::Commit).await;
    gate.abort_on_release(Abort::Every).await;
    let mut s = supervise(&f, scope, Duration::from_secs(60)).await;
    assert_eq!(next(&mut s.renewals).await, Renewed::Unconfirmed);
    gate.drain().await;
    let mut tx = f.persistence().pool().begin().await.unwrap();
    super::super::controls::cancel_run_on(&mut tx, scope.company, scope.run)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(next(&mut s.renewals).await, Renewed::Refused);
    let result = tokio::time::timeout(HANG_GUARD, &mut s.result)
        .await
        .expect("supervision stops at the refusal")
        .unwrap();
    assert!(
        matches!(result, SupervisedResult::Stopped(StopReason::LeaseLost)),
        "{result:?}"
    );
    let dropped = s.dropped.lock().unwrap().expect("the handler was dropped");
    assert!(dropped < s.claim.window.expires);
    let rows = attempts(&f, scope).await;
    assert_eq!(rows.len(), 1);
    assert_ne!(rows[0].status, "completed");
}
