use super::*;

#[tokio::test]
async fn meeting_provider_webhook_supervised_shutdown_drops_inflight_work_and_reclaims_the_lease() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    let meeting = f.remote(f.owner).await;
    f.dispatch(meeting, Some(ProviderSessionHandle::random()))
        .await;
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp() WHERE action='poll_provider'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    let blocked = Arc::new(BlockedStatus::default());
    let probe = Arc::new(ProviderSpy {
        blocked: Some(blocked.clone()),
        ..ProviderSpy::default()
    });
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let worker = Arc::new(MeetingWebhookWorker::new(
        f.store.clone(),
        probe.clone(),
        policy.clone(),
    ));
    let stop = tokio_util::sync::CancellationToken::new();
    let running = tokio::spawn(worker.run(stop.clone()));
    tokio::time::timeout(
        std::time::Duration::from_secs(3),
        blocked.entered.notified(),
    )
    .await
    .expect("worker entered the provider request");
    stop.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(3), running)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(blocked.dropped.load(Ordering::SeqCst), 1);
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
    let changed = sqlx::query(
        "UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
        WHERE action='poll_provider' AND state='leased' AND attempts=1",
    )
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    let replacement =
        MeetingWebhookWorker::new(f.store.clone(), Arc::new(ProviderSpy::default()), policy);
    replacement.step().await.unwrap();
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
}

#[tokio::test]
async fn meeting_provider_webhook_delayed_poll_cannot_overwrite_signed_readiness_and_stale_terminal_keeps_polling()
 {
    for callback_first in [true, false] {
        let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
        let meeting = f.remote(f.owner).await;
        let handle = ProviderSessionHandle::random();
        let dispatch = f.dispatch(meeting, Some(handle)).await;
        let now = Utc::now();
        assert_eq!(
            f.send(
                "signed-joined",
                worker_body(handle, dispatch.request, "joined", false, now),
                true
            )
            .await,
            StatusCode::ACCEPTED
        );

        let policy = Arc::new(Policy(AtomicU8::new(0)));
        let blocked = Arc::new(BlockedStatus::default());
        let provider = Arc::new(ProviderSpy {
            blocked: Some(blocked.clone()),
            status_error: callback_first.then_some(ProviderError::NotFound),
            status: Some(ProviderObservation {
                handle,
                request: Some(dispatch.request),
                kind: ProviderEventKind::Failed,
                event_at: now - Duration::seconds(1),
                capture_ended: true,
            }),
            ..ProviderSpy::default()
        });
        let receipt_worker =
            MeetingWebhookWorker::new(f.store.clone(), provider.clone(), policy.clone());
        receipt_worker.step().await.unwrap();
        assert_eq!(f.session_status(meeting).await, "in_call");
        let claim = claim_due_poll(&f, meeting, WorkerId::random()).await;
        let expected = f
            .store
            .provider_work(&claim)
            .await
            .unwrap()
            .unwrap()
            .expected;
        let worker = MeetingWebhookWorker::new(f.store.clone(), provider.clone(), policy);
        let poll = tokio::spawn(async move { worker.process_job(&claim).await.unwrap() });
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            blocked.entered.notified(),
        )
        .await
        .unwrap();
        if !callback_first {
            blocked.release.notify_one();
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    if job_state(&f, meeting, "poll_provider").await.0 == "pending" {
                        break;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(capture_reserved(&f, meeting).await);
            assert_eq!(f.session_status(meeting).await, "in_call");
            assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
        }

        let ready = worker_body(handle, dispatch.request, "ready", true, Utc::now());
        assert_eq!(
            f.send("signed-ready", ready, true).await,
            StatusCode::ACCEPTED
        );
        receipt_worker.step().await.unwrap();
        if callback_first {
            // Exercise the completion fence independently of the in-flight watcher.
            use crate::application::meetings::webhook::{ProviderJobReport, ProviderWorkResult};
            f.store
                .finish_provider_job(
                    &claim,
                    ProviderJobReport {
                        expected: Some(expected),
                        result: ProviderWorkResult::Failed(ProviderError::Authentication),
                        may_retrieve: WorkflowPolicyVerdict::Allow,
                    },
                )
                .await
                .unwrap();
            blocked.release.notify_one();
        }
        tokio::time::timeout(std::time::Duration::from_secs(4), poll)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(f.session_status(meeting).await, "transcribing");
        assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
        assert_eq!(f.jobs(meeting, "leave_provider").await, 0);
        assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
    }
}

#[tokio::test]
async fn meeting_provider_webhook_same_owner_takeover_drops_blocked_io_and_precall_policy() {
    for pre_call in [false, true] {
        let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
        let meeting = f.remote(f.owner).await;
        let handle = ProviderSessionHandle::random();
        f.dispatch(meeting, Some(handle)).await;
        let owner = WorkerId::random();
        let old = claim_due_poll(&f, meeting, owner).await;
        let old_lease = old.lease;
        let blocked = Arc::new(BlockedStatus::default());
        let probe = Arc::new(ProviderSpy {
            blocked: (!pre_call).then(|| blocked.clone()),
            ..ProviderSpy::default()
        });
        let policy: Arc<dyn MeetingEgressPolicy> = if pre_call {
            Arc::new(BlockingPolicy(blocked.clone()))
        } else {
            Arc::new(Policy(AtomicU8::new(0)))
        };
        let worker = MeetingWebhookWorker::new(f.store.clone(), probe.clone(), policy);
        let pending = tokio::spawn(async move { worker.process_job(&old).await.unwrap() });
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            blocked.entered.notified(),
        )
        .await
        .unwrap();
        // Claim and fence using a different database session while the old future is blocked.
        expire_job(&f, old_lease.row).await;
        let current = f.store.claim_provider_job(owner).await.unwrap().unwrap();
        assert_eq!(current.lease.row, old_lease.row);
        assert_eq!(current.lease.owner, old_lease.owner);
        assert_ne!(current.lease.execution, old_lease.execution);
        tokio::time::timeout(std::time::Duration::from_millis(1800), pending)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(blocked.dropped.load(Ordering::SeqCst), 1);
        assert_eq!(
            probe.status_calls.load(Ordering::SeqCst),
            usize::from(!pre_call)
        );
        assert_eq!(f.session_status(meeting).await, "dispatching");
        assert!(f.store.provider_job_live(&current).await.unwrap());
        assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
        assert_eq!(f.jobs(meeting, "purge_provider").await, 0);

        let worker = MeetingWebhookWorker::new(
            f.store.clone(),
            Arc::new(ProviderSpy::default()),
            Arc::new(Policy(AtomicU8::new(0))),
        );
        worker.process_job(&current).await.unwrap();
        assert_eq!(f.session_status(meeting).await, "transcribing");
        assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
    }
}
