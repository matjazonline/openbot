use super::*;

#[tokio::test]
async fn meeting_provider_webhook_policy_is_rechecked_before_network_and_does_not_block_known_purge()
 {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let handle = ProviderSessionHandle::random();
    let deleted = axum::response::Response::builder()
        .status(204)
        .body(Body::empty())
        .unwrap();
    let server = Server::start([deleted]).await;
    let worker = composed_worker(&f, &server, policy.clone());
    let meeting = f.remote(f.owner).await;
    let dispatch = f.dispatch(meeting, Some(handle)).await;

    let first = worker_body(handle, dispatch.request, "ready", true, Utc::now());
    assert_eq!(
        f.send("policy-ready", first, true).await,
        StatusCode::ACCEPTED
    );
    make_job_due(&f, meeting, "poll_provider").await;
    policy.0.store(2, Ordering::SeqCst);
    worker.step().await.unwrap();
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
    assert!(server.calls().is_empty());
    assert_eq!(job_state(&f, meeting, "poll_provider").await.0, "pending");

    policy.0.store(1, Ordering::SeqCst);
    make_job_due(&f, meeting, "poll_provider").await;
    sqlx::query(
        "UPDATE meeting_webhook_receipts SET available_at=clock_timestamp() WHERE state='pending'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    worker.step().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "cancelled");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);

    // Denial applies to an existing fallback poll even when no signed receipt consumes it.
    let other = f.remote(f.owner).await;
    f.dispatch(other, Some(ProviderSessionHandle::random()))
        .await;
    make_job_due(&f, other, "poll_provider").await;
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp()+interval '1 minute'
        WHERE action='purge_provider' AND state='pending'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    worker.step().await.unwrap();
    assert_eq!(f.session_status(other).await, "cancelled");
    assert!(server.calls().is_empty());

    make_job_due(&f, meeting, "purge_provider").await;
    worker.step().await.unwrap();
    assert_eq!(
        server.calls(),
        vec![(
            "DELETE".to_owned(),
            format!("/v1/sessions/{}/media", handle.as_uuid())
        )]
    );
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "done");
}

#[tokio::test]
async fn meeting_provider_webhook_status_poll_recovers_a_missing_readiness_event() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    let probe = Arc::new(ProviderSpy::default());
    let worker = MeetingWebhookWorker::new(
        f.store.clone(),
        probe.clone(),
        Arc::new(Policy(AtomicU8::new(0))),
    );
    let meeting = f.remote(f.owner).await;
    f.dispatch(meeting, Some(ProviderSessionHandle::random()))
        .await;
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp() WHERE action='poll_provider'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    worker.step().await.unwrap();
    assert_eq!(probe.status_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
    assert_eq!(f.jobs(meeting, "publish").await, 0);
}

#[tokio::test]
async fn meeting_provider_webhook_ambiguous_recall_cleanup_keeps_quota_and_purge_outstanding() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    let meeting = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    f.dispatch(meeting, Some(handle)).await;
    request_deletion(&f, meeting).await;
    let active = recall_body(handle, "in_call_recording");
    let ended = recall_body(handle, "call_ended");
    let server = Server::start([
        response(200, active.clone()),
        response(404, json!({})),
        response(200, active),
        response(200, ended.clone()),
        response(202, json!({"id":handle})),
        response(200, ended),
    ])
    .await;
    let worker = composed_worker(&f, &server, Arc::new(Policy(AtomicU8::new(1))));
    let scoped = format!("/bot/{}/", handle.as_uuid());
    worker.step().await.unwrap();
    assert_eq!(job_state(&f, meeting, "leave_provider").await.0, "pending");
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "pending");
    assert!(capture_reserved(&f, meeting).await);
    assert!(!worker.step().await.unwrap());
    assert_eq!(
        server.calls(),
        [
            ("GET".to_owned(), scoped.clone()),
            ("POST".to_owned(), format!("{scoped}leave_call/")),
            ("GET".to_owned(), scoped.clone()),
        ]
    );

    make_job_due(&f, meeting, "leave_provider").await;
    worker.step().await.unwrap();
    assert!(!capture_reserved(&f, meeting).await);
    assert_eq!(job_state(&f, meeting, "leave_provider").await.0, "done");
    worker.step().await.unwrap();
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "pending");
    assert_eq!(
        server.calls()[3..],
        [
            ("GET".to_owned(), scoped.clone()),
            ("POST".to_owned(), format!("{scoped}delete_media/")),
            ("GET".to_owned(), scoped),
        ]
    );
}

#[tokio::test]
async fn meeting_provider_webhook_prequeued_dispatch_is_fenced_and_reconciles_lost_ack_once() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = f.remote(f.owner).await;
    let owner = WorkerId::random();
    let first = f.enqueue_dispatch(meeting, owner).await;
    assert!(
        f.store
            .claim_meeting_dispatch(WorkerId::random())
            .await
            .unwrap()
            .is_none()
    );
    expire_job(&f, first.lease.row).await;
    let takeover = f
        .store
        .claim_meeting_dispatch(owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.lease.row, takeover.lease.row);
    assert_ne!(first.lease.execution, takeover.lease.execution);

    let active = f.reservation(takeover);
    let stale = DispatchReservation {
        lease: first.lease,
        ..active
    };
    let mut tx = f.pool().begin().await.unwrap();
    assert!(!begin_dispatch_on(&mut tx, stale).await.unwrap());
    assert!(begin_dispatch_on(&mut tx, active).await.unwrap());
    tx.commit().await.unwrap();
    let handle = ProviderSessionHandle::random();
    assert!(
        !f.store
            .record_meeting_dispatch_handle(stale, handle)
            .await
            .unwrap()
    );
    assert_eq!(job_state(&f, meeting, "dispatch").await.0, "leased");
    let premature_poll = claim_due_poll(&f, meeting, owner).await;
    assert!(
        f.store
            .provider_work(&premature_poll)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(job_state(&f, meeting, "poll_provider").await.0, "pending");
    assert_eq!(job_state(&f, meeting, "dispatch").await.0, "leased");
    expire_job(&f, active.lease.row).await;
    assert!(
        f.store
            .claim_meeting_dispatch(owner)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !f.store
            .record_meeting_dispatch_handle(active, handle)
            .await
            .unwrap()
    );

    make_job_due(&f, meeting, "poll_provider").await;
    let probe = Arc::new(ProviderSpy {
        lookup: Some(handle),
        ..ProviderSpy::default()
    });
    let worker =
        MeetingWebhookWorker::new(f.store.clone(), probe, Arc::new(Policy(AtomicU8::new(0))));
    worker.step().await.unwrap();
    assert_eq!(job_state(&f, meeting, "dispatch").await.0, "done");
    assert_eq!(f.jobs(meeting, "dispatch").await, 1);
    let (observed, request): (Uuid, Uuid) = sqlx::query_as(
        "SELECT provider_session_id,provider_request_id FROM meeting_sessions WHERE id=$1",
    )
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        (observed, request),
        (handle.as_uuid(), active.request.as_uuid())
    );
    assert_eq!(f.session_status(meeting).await, "in_call");
}

#[tokio::test]
async fn meeting_provider_webhook_poison_batch_preserves_obligations_and_does_not_skip_cleanup() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let existing = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    let established = f.dispatch(existing, Some(handle)).await;
    let poisoned = f.remote(f.owner).await;
    let unconfirmed = f.dispatch(poisoned, None).await;
    expire_job(&f, unconfirmed.lease.row).await;

    // Model an apply failure. The defer path can still leave the receipt eligible at a
    // later time, and the same worker iteration must also make a provider claim.
    sqlx::raw_sql(
        "CREATE FUNCTION meeting_test_poison_receipt() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
           IF NEW.event_id='poison-receipt' AND NEW.state='applied' THEN RAISE EXCEPTION 'fixture failure'; END IF;
           RETURN NEW;
         END $$;
         CREATE TRIGGER meeting_test_poison_receipt BEFORE UPDATE ON meeting_webhook_receipts
         FOR EACH ROW EXECUTE FUNCTION meeting_test_poison_receipt();")
        .execute(f.pool()).await.unwrap();
    assert_eq!(
        f.send(
            "poison-receipt",
            worker_body(handle, established.request, "joined", false, Utc::now()),
            true
        )
        .await,
        StatusCode::ACCEPTED
    );

    make_job_due(&f, poisoned, "poll_provider").await;
    let probe = Arc::new(ProviderSpy {
        lookup: Some(handle),
        ..ProviderSpy::default()
    });
    let worker = MeetingWebhookWorker::new(
        f.store.clone(),
        probe.clone(),
        Arc::new(Policy(AtomicU8::new(0))),
    );
    assert!(worker.step().await.is_err());
    assert_eq!(
        job_state(&f, poisoned, "poll_provider").await,
        ("failed".into(), Some("provider_binding_mismatch".into()))
    );
    assert_eq!(
        job_state(&f, poisoned, "dispatch").await.0,
        "outcome_unknown"
    );
    assert!(capture_reserved(&f, poisoned).await);
    assert!(
        f.store
            .claim_meeting_dispatch(WorkerId::random())
            .await
            .unwrap()
            .is_none()
    );
    let unresolved: Option<Uuid> =
        sqlx::query_scalar("SELECT provider_session_id FROM meeting_sessions WHERE id=$1")
            .bind(poisoned.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(unresolved.is_none());
    let (receipt_state, attempts): (String, i32) = sqlx::query_as(
        "SELECT state,attempts FROM meeting_webhook_receipts WHERE event_id='poison-receipt'",
    )
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((receipt_state.as_str(), attempts), ("pending", 1));

    assert_eq!(
        f.send(
            "healthy-receipt",
            worker_body(handle, established.request, "joined", false, Utc::now()),
            true
        )
        .await,
        StatusCode::ACCEPTED
    );
    worker.step().await.unwrap();
    assert_eq!(f.session_status(existing).await, "in_call");

    sqlx::query(
        "UPDATE meeting_webhook_receipts SET attempts=15,available_at=clock_timestamp()
        WHERE event_id='poison-receipt'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    request_deletion(&f, existing).await;
    assert!(worker.step().await.is_err());
    let state: String = sqlx::query_scalar(
        "SELECT state FROM meeting_webhook_receipts WHERE event_id='poison-receipt'",
    )
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(probe.leave_calls.load(Ordering::SeqCst), 1);
    worker.step().await.unwrap();
    assert_eq!(probe.purge_calls.load(Ordering::SeqCst), 1);

    // Reclaimed work consumes an attempt even when the previous worker died before settlement.
    let exhausted = f.remote(f.owner).await;
    f.dispatch(exhausted, Some(ProviderSessionHandle::random()))
        .await;
    let claim = claim_due_poll(&f, exhausted, WorkerId::random()).await;
    sqlx::query("UPDATE meeting_jobs SET attempts=512 WHERE id=$1")
        .bind(claim.lease.row.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    expire_job(&f, claim.lease.row).await;
    worker.step().await.unwrap();
    assert_eq!(
        job_state(&f, exhausted, "poll_provider").await,
        ("failed".into(), Some("provider_reconcile_exhausted".into()))
    );
    assert_eq!(probe.status_calls.load(Ordering::SeqCst), 0);
    sqlx::raw_sql(
        "DROP TRIGGER meeting_test_poison_receipt ON meeting_webhook_receipts;
        DROP FUNCTION meeting_test_poison_receipt();",
    )
    .execute(f.pool())
    .await
    .unwrap();
}

#[tokio::test]
async fn meeting_provider_webhook_duration_cap_leaves_then_waits_for_confirmed_transcript() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let meeting = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    let dispatch = f.dispatch(meeting, Some(handle)).await;

    // A mature poll counter and a fresh signed live observation may not push past attendance.
    sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()+interval '20 seconds' WHERE id=$1")
        .bind(meeting.session.as_uuid()).execute(f.pool()).await.unwrap();
    sqlx::query(
        "UPDATE meeting_jobs SET attempts=100,available_at=clock_timestamp()+interval '2 minutes'
        WHERE meeting_session_id=$1 AND action='poll_provider'",
    )
    .bind(meeting.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let joined = worker_body(handle, dispatch.request, "joined", false, Utc::now());
    assert_eq!(
        f.send("signed-cap-joined", joined, true).await,
        StatusCode::ACCEPTED
    );
    let probe = Arc::new(ProviderSpy {
        status: Some(ProviderObservation {
            handle,
            request: None,
            kind: ProviderEventKind::Joined,
            event_at: Utc::now(),
            capture_ended: false,
        }),
        ..ProviderSpy::default()
    });
    let worker = MeetingWebhookWorker::new(
        f.store.clone(),
        probe.clone(),
        Arc::new(Policy(AtomicU8::new(0))),
    );
    worker.step().await.unwrap();
    assert_eq!(probe.status_calls.load(Ordering::SeqCst), 0);
    assert!(poll_due_by_cap(&f, meeting).await);
    make_job_due(&f, meeting, "poll_provider").await;
    worker.step().await.unwrap();
    assert!(poll_due_by_cap(&f, meeting).await);

    sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(meeting.session.as_uuid()).execute(f.pool()).await.unwrap();
    make_job_due(&f, meeting, "poll_provider").await;
    worker.step().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "in_call");
    assert_eq!(probe.status_calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.jobs(meeting, "leave_provider").await, 1);
    assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
    worker.step().await.unwrap();
    assert_eq!(probe.leave_calls.load(Ordering::SeqCst), 1);
    assert!(!capture_reserved(&f, meeting).await);
    let processing_probe = Arc::new(ProviderSpy {
        status: Some(ProviderObservation {
            handle,
            request: None,
            kind: ProviderEventKind::Left,
            event_at: Utc::now(),
            capture_ended: true,
        }),
        ..ProviderSpy::default()
    });
    let processing = MeetingWebhookWorker::new(
        f.store.clone(),
        processing_probe,
        Arc::new(Policy(AtomicU8::new(0))),
    );
    processing.step().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "in_call");
    assert_eq!(job_state(&f, meeting, "poll_provider").await.0, "pending");
    assert_eq!(f.jobs(meeting, "purge_provider").await, 0);

    make_job_due(&f, meeting, "poll_provider").await;
    let ready = MeetingWebhookWorker::new(
        f.store.clone(),
        Arc::new(ProviderSpy::default()),
        Arc::new(Policy(AtomicU8::new(0))),
    );
    ready.step().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "transcribing");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
    assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
}

async fn poll_due_by_cap(f: &Fixture, meeting: ScopedMeeting) -> bool {
    sqlx::query_scalar("SELECT job.available_at<=session.capture_deadline_at
        FROM meeting_jobs AS job JOIN meeting_sessions AS session ON session.id=job.meeting_session_id
        WHERE session.id=$1 AND job.action='poll_provider'")
        .bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap()
}
