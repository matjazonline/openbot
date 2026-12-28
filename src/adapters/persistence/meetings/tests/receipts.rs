use super::*;

#[tokio::test]
async fn meeting_provider_webhook_signed_early_replay_conflict_and_competing_fences() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    assert_eq!(
        f.send("bad", "{".to_owned(), false).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.send("bad", "{".to_owned(), true).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let meeting = f.remote(f.owner).await;
    let dispatch = f.dispatch(meeting, None).await;
    let handle = ProviderSessionHandle::random();
    let now = Utc::now();
    let body = worker_body(handle, dispatch.request, "ready", true, now);
    let (a, b) = tokio::join!(
        f.send("ready", body.clone(), true),
        f.send("ready", body.clone(), true)
    );
    assert_eq!((a, b), (StatusCode::ACCEPTED, StatusCode::ACCEPTED));
    assert_eq!(
        f.send("ready", format!("{body} "), true).await,
        StatusCode::CONFLICT
    );
    let receipts: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_webhook_receipts")
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(receipts, 1);
    let claim = f
        .store
        .claim_receipt(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    f.store
        .apply_receipt(&claim, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    assert_eq!(f.session_status(meeting).await, "dispatching");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);

    f.store
        .record_meeting_dispatch_handle(dispatch, handle)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE meeting_webhook_receipts SET available_at=clock_timestamp() WHERE event_id='ready'",
    )
    .execute(f.pool())
    .await
    .unwrap();
    let (first, second) = tokio::join!(
        f.store.claim_receipt(WorkerId::random()),
        f.store.claim_receipt(WorkerId::random())
    );
    let first = match (first.unwrap(), second.unwrap()) {
        (Some(claim), None) | (None, Some(claim)) => claim,
        _ => panic!("exactly one claimant can lease a receipt"),
    };
    sqlx::query("UPDATE meeting_webhook_receipts SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE event_id='ready'")
        .execute(f.pool()).await.unwrap();
    let replacement = f
        .store
        .claim_receipt(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    f.store
        .apply_receipt(&first, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
    f.store
        .apply_receipt(&replacement, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 1);
    assert_eq!(f.jobs(meeting, "publish").await, 0);
    assert_eq!(f.session_status(meeting).await, "transcribing");
    let late = worker_body(
        handle,
        dispatch.request,
        "waiting",
        false,
        now - Duration::seconds(1),
    );
    assert_eq!(f.send("late", late, true).await, StatusCode::ACCEPTED);
    let claim = f
        .store
        .claim_receipt(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    f.store
        .apply_receipt(&claim, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE meeting_session_id=$1 AND action='meeting.transcribing'")
        .bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(audit, 1);
    assert_eq!(f.session_status(meeting).await, "transcribing");
}

#[tokio::test]
async fn meeting_provider_webhook_host_denial_and_empty_call_registry_close_capture() {
    let fixture = Box::pin(Fixture::new(MeetingProviderKind::Recall)).await;
    for (event, code, subcode, target) in [
        (
            "bot.recording_permission_denied",
            "recording_permission_denied",
            "recording_permission_denied",
            "denied_permission",
        ),
        (
            "bot.call_ended",
            "call_ended",
            "timeout_exceeded_everyone_left",
            "dispatching",
        ),
    ] {
        let meeting = fixture.remote(fixture.owner).await;
        let handle = ProviderSessionHandle::random();
        let dispatch = fixture.dispatch(meeting, Some(handle)).await;
        let body = json!({"event":event,"data":{
            "data":{"code":code,"sub_code":subcode,"updated_at":Utc::now()},
            "bot":{"id":handle,"metadata":{"openbot_request_id":dispatch.request}}
        }})
        .to_string();
        assert_eq!(fixture.send(code, body, true).await, StatusCode::ACCEPTED);
        let receipt = fixture
            .store
            .claim_receipt(WorkerId::random())
            .await
            .unwrap()
            .unwrap();
        fixture
            .store
            .apply_receipt(&receipt, WorkflowPolicyVerdict::Allow)
            .await
            .unwrap();
        assert_eq!(fixture.session_status(meeting).await, target);
        assert_eq!(fixture.jobs(meeting, "retrieve_transcript").await, 0);
        let capacity_held: bool = sqlx::query_scalar(
            "SELECT capture_reserved_at IS NOT NULL FROM meeting_sessions WHERE id=$1",
        )
        .bind(meeting.session.as_uuid())
        .fetch_one(fixture.pool())
        .await
        .unwrap();
        if event == "bot.call_ended" {
            assert!(!capacity_held);
        } else {
            assert!(capacity_held);
            assert_eq!(fixture.jobs(meeting, "leave_provider").await, 1);
        }
    }
}

#[tokio::test]
async fn meeting_provider_webhook_signed_foreign_account_and_late_success_cannot_schedule_retrieval()
 {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let (other, other_slug) = f.sibling(MeetingProviderKind::SelfHosted).await;
    let meeting = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    let dispatch = f.dispatch(meeting, Some(handle)).await;
    let delivered = worker_body(handle, dispatch.request, "ready", true, Utc::now());
    let now = Utc::now().timestamp();
    assert_eq!(
        f.send_to(&f.slug, "wrong-slug", delivered.clone(), [73; 32], now)
            .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.send_to(&f.slug, "expired", delivered.clone(), [42; 32], now - 301)
            .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.send(
            "oversized",
            "x".repeat(crate::adapters::meetings::webhook::MAX_WEBHOOK_BYTES + 1),
            true
        )
        .await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        f.send_to(&other_slug, "foreign", delivered.clone(), [73; 32], now)
            .await,
        StatusCode::ACCEPTED
    );
    let receipt = f
        .store
        .claim_receipt(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    f.store
        .apply_receipt(&receipt, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    let receipt_state: String = sqlx::query_scalar(
        "SELECT state FROM meeting_webhook_receipts
        WHERE company_id=$1 AND event_id='foreign'",
    )
    .bind(other.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(receipt_state, "quarantined");
    assert_eq!(f.session_status(meeting).await, "dispatching");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);

    sqlx::query(
        "UPDATE meeting_sessions SET status='cancelled',terminal_at=clock_timestamp() WHERE id=$1",
    )
    .bind(meeting.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    assert_eq!(
        f.send("late-success", delivered, true).await,
        StatusCode::ACCEPTED
    );
    let receipt = f
        .store
        .claim_receipt(WorkerId::random())
        .await
        .unwrap()
        .unwrap();
    f.store
        .apply_receipt(&receipt, WorkflowPolicyVerdict::Allow)
        .await
        .unwrap();
    assert_eq!(f.session_status(meeting).await, "cancelled");
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
    assert_eq!(f.jobs(meeting, "publish").await, 0);
    assert_eq!(f.jobs(meeting, "purge_provider").await, 1);
}

#[tokio::test]
async fn meeting_provider_webhook_slow_bodies_are_isolated_by_account_and_release_on_timeout() {
    let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
    let (_, sibling) = f.sibling(MeetingProviderKind::SelfHosted).await;
    let at = Utc::now().timestamp();
    let entered = Arc::new(tokio::sync::Semaphore::new(0));
    let mut slow = Vec::new();
    for index in 0..4 {
        let marker = entered.clone();
        let body = Body::from_stream(futures::stream::once(async move {
            marker.add_permits(1);
            std::future::pending::<Result<bytes::Bytes, std::io::Error>>().await
        }));
        let router = f.webhooks.clone();
        let request = webhook_request(&f.slug, &format!("slow-{index}"), at, "ignored", body);
        slow.push(tokio::spawn(async move {
            router.oneshot(request).await.unwrap().status()
        }));
    }
    let started = tokio::time::timeout(std::time::Duration::from_secs(3), entered.acquire_many(4))
        .await
        .unwrap()
        .unwrap();
    drop(started);
    let ready = worker_body(
        ProviderSessionHandle::random(),
        MeetingRequestId::random(),
        "ready",
        true,
        Utc::now(),
    );
    assert_eq!(
        f.send("same-limit", ready.clone(), true).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        f.send_to(&sibling, "sibling-progress", ready.clone(), [73; 32], at)
            .await,
        StatusCode::ACCEPTED
    );
    for pending in slow {
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(10), pending)
                .await
                .unwrap()
                .unwrap(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(
        f.send("permit-returned", ready, true).await,
        StatusCode::ACCEPTED
    );
}
