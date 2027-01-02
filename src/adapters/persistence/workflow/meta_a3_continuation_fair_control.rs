use std::sync::OnceLock;

use super::*;
use crate::application::workflow::{
    polling::{DemandTicket, FairPollPage},
    worker::fixture_observation::{DispatchOrigin, Observer, Selection, Step},
};

struct RetryPage {
    candidate: PollCandidate,
    failure_at: OnceLock<Instant>,
    failed: tokio::sync::Notify,
    selected: OnceLock<Selection>,
}

#[async_trait::async_trait(?Send)]
impl Observer for RetryPage {
    fn poll(&self, _: WorkflowWorkerId, page: u64, result: &AppResult<FairPollPage>) {
        match page {
            1 => {
                assert!(
                    matches!(result, Err(AppError::Conflict(reason)) if reason == READ_TIMEOUT)
                );
                self.failure_at.set(Instant::now()).unwrap();
                self.failed.notify_one();
            }
            2 => {
                let page = result.as_ref().unwrap();
                assert!(page.demand.is_none());
                assert_eq!(page.candidates, [self.candidate]);
            }
            _ => panic!("the first real fair retry must select the original scoped candidate"),
        }
    }

    fn withdrawal(&self, _: Selection, _: DemandTicket, _: &AppResult<()>) {
        panic!("the poll fault cannot create or withdraw a demand ticket");
    }

    fn spent(&self, _: Selection) {
        panic!("the original terminal fixture step creates no successor chain");
    }

    async fn dispatch(
        &self,
        selection: Selection,
        step: Step<'_>,
        shutdown: &CancellationToken,
    ) -> Option<AppResult<crate::application::workflow::worker::Processed>> {
        assert_eq!(selection.page, 2);
        assert_eq!(selection.candidate, self.candidate);
        assert!(matches!(
            selection.origin,
            DispatchOrigin::Page { demand: None }
        ));
        let observed_at = *self.failure_at.get().unwrap();
        assert!(selection.selected >= observed_at + Duration::from_millis(50));
        let result = step.await.unwrap();
        assert_eq!(result.disposition, WorkDisposition::Done);
        self.selected.set(selection).unwrap();
        shutdown.cancel();
        Some(Ok(result))
    }
}

#[tokio::test]
async fn meta_a3_r51_shared_fair_scheduler_recovers_from_its_own_poll_fault() {
    let live = Box::pin(ProtectedReader::new()).await;
    let snapshot = live.snapshot().await;
    let candidate = live
        .p()
        .poll_work(None, 128)
        .await
        .unwrap()
        .candidates
        .into_iter()
        .find(|candidate| candidate.scope.run == live.run)
        .unwrap();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(live.p().pool().connect_options().as_ref().clone())
        .await
        .unwrap();
    let reader =
        PostgresPersistence::with_credential_cipher(pool.clone(), CredentialCipher::for_test())
            .with_app_domain("agents.test");
    reader
        .set_meta_financial_client(live.client.clone())
        .unwrap();
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let handler = ReviewHandlers {
        mcp: McpRuntime::with_approvals(reader.clone(), live.client.clone(), lease, None),
        agent: None,
    };
    let worker = WorkflowWorker {
        port: &reader,
        handler: &handler,
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease,
        poll: PollPolicy::new(Duration::from_millis(50), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let owner = worker.worker.0;
    let held = pool.acquire().await.unwrap();
    let proof = Arc::new(RetryPage {
        candidate,
        failure_at: OnceLock::new(),
        failed: tokio::sync::Notify::new(),
        selected: OnceLock::new(),
    });
    let verify_then_release = async {
        proof.failed.notified().await;
        assert_eq!(live.snapshot().await, snapshot);
        let cursor = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM workflow_poll_workers WHERE worker_id=$1)",
        )
        .bind(owner)
        .fetch_one(live.p().pool())
        .await
        .unwrap();
        assert!(!cursor);
        drop(held);
    };
    let wake = tokio::sync::Notify::new();
    let shutdown = CancellationToken::new();
    let begin = Instant::now();
    tokio::time::timeout(Duration::from_secs(25), async {
        tokio::join!(
            Box::pin(worker.run_observed(&wake, &shutdown, proof.clone())),
            verify_then_release
        );
    })
    .await
    .unwrap();
    assert!(proof.failure_at.get().unwrap().duration_since(begin) >= Duration::from_secs(2));
    assert_eq!(
        proof.selected.get().unwrap().candidate.scope,
        candidate.scope
    );
    let saved: (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state,meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
    )
    .bind(candidate.scope.company.as_uuid())
    .bind(candidate.scope.run.as_uuid())
    .fetch_one(live.p().pool())
    .await
    .unwrap();
    assert_eq!(saved, ("succeeded".to_owned(), Some(live.financial)));
    pool.close().await;
}
