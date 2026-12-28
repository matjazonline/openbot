use super::*;

#[tokio::test]
async fn meeting_transcript_store_real_remote_drivers_commit_identical_exports() {
    use crate::entities::access_level::AccessLevel;
    let session = MeetingSessionId::random();
    let text = "Résumé\u{200b} [numbers](https://bad.example)";
    let policy = Arc::new(Policy(AtomicU8::new(0)));

    let managed = Fixture::new(MeetingProviderKind::Recall).await;
    let managed_meeting = managed
        .remote_at_level_with_id(managed.owner, AccessLevel::L2, session)
        .await;
    let handle = ProviderSessionHandle::random();
    let dispatch = managed.dispatch(managed_meeting, Some(handle)).await;
    let media_peer = Server::start([response(
        200,
        json!([{
            "participant":{"name":"Eve [demo]"}, "language_code":"en",
            "words":[{"text":text}]
        }]),
    )])
    .await;
    let ready = json!({
        "id":handle,
        "metadata":{"openbot_request_id":dispatch.request},
        "status_changes":[{"code":"done","created_at":Utc::now()}],
        "recordings":[{"media_shortcuts":{"transcript":{
            "status":{"code":"done"},
            "data":{"download_url":format!("{}/transcript", media_peer.base)}
        }}}]
    });
    let managed_peer = Server::start([response(200, ready.clone()), response(200, ready)]).await;
    make_job_due(&managed, managed_meeting, "poll_provider").await;
    assert!(
        composed_worker(&managed, &managed_peer, policy.clone())
            .step()
            .await
            .unwrap()
    );
    assert_eq!(
        managed.session_status(managed_meeting).await,
        "transcribing"
    );

    let managed_storage = private_storage();
    let managed_app = MeetingHttp::build(
        &managed,
        &managed_peer,
        policy.clone(),
        Some(managed_storage.clone()),
        None,
    )
    .await;
    let worker = MeetingMediaWorker::new(
        managed.store.clone(),
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&managed_peer.base, &media_peer.base),
            self_hosted: None,
        }),
        managed_app.services.storage.as_ref().unwrap().clone(),
        None,
        policy.clone(),
    );
    assert!(worker.step(WorkerId::random()).await.unwrap());
    assert_eq!(managed_peer.calls().len(), 2);
    assert_eq!(media_peer.calls(), [("GET".into(), "/transcript".into())]);

    let hosted = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let hosted_meeting = hosted
        .remote_at_level_with_id(hosted.owner, AccessLevel::L2, session)
        .await;
    let hosted_peer = Server::start([response_transcript(text)]).await;
    ready_remote_session(&hosted, &hosted_peer, hosted_meeting).await;
    let hosted_storage = private_storage();
    let hosted_app = MeetingHttp::build(
        &hosted,
        &hosted_peer,
        policy,
        Some(hosted_storage.clone()),
        None,
    )
    .await;
    assert!(
        media_for_remote(&hosted, &hosted_app)
            .step(WorkerId::random())
            .await
            .unwrap()
    );

    let collect = |files: &FakeStorage, exports: Vec<(String, String, Vec<u8>, i64)>| {
        let objects = files.objects();
        exports
            .into_iter()
            .map(|(kind, key, digest, size)| {
                let object = objects
                    .iter()
                    .find(|object| object.key.as_str() == key)
                    .unwrap();
                assert_eq!(Sha256::digest(&object.bytes).to_vec(), digest);
                assert_eq!(object.bytes.len() as i64, size);
                (kind, digest, object.bytes.clone())
            })
            .collect::<Vec<_>>()
    };
    let expected = collect(
        &hosted_storage,
        current_exports(&hosted, hosted_meeting).await,
    );
    assert_eq!(expected.len(), 2);
    assert_eq!(
        collect(
            &managed_storage,
            current_exports(&managed, managed_meeting).await
        ),
        expected
    );

    let stt_peer = Server::start([response(200, json!({"text": text, "language":"en"}))]).await;
    enable_recording(&hosted).await;
    let stt_storage = private_storage();
    let stt_app = MeetingHttp::build(
        &hosted,
        &stt_peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(stt_storage.clone()),
        None,
    )
    .await;
    let recording = seal_microphone(&hosted, &stt_app).await;
    assert!(
        media(&hosted, &stt_app, &stt_peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let stt_exports = collect(&stt_storage, current_exports(&hosted, recording).await);
    let stt_json: serde_json::Value = serde_json::from_slice(&stt_exports[0].2).unwrap();
    let remote_json: serde_json::Value = serde_json::from_slice(&expected[0].2).unwrap();
    assert_eq!(stt_json["segments"], remote_json["segments"]);
    assert_eq!(stt_json["language"], remote_json["language"]);
    assert_eq!(stt_json["source"], "in_person");
    assert_eq!(remote_json["source"], "remote_bot");
    assert_eq!(stt_json["speakers"], json!([{"kind":"unattributed"}]));
}

#[tokio::test]
async fn meeting_transcript_store_partial_and_lost_commit_recover_through_real_workers() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let peer = Server::start([
        response_transcript("Résumé\u{200b}\n[trap](https://bad.example)"),
        response_transcript("Résumé\u{200b}\n[trap](https://bad.example)"),
        response(503, json!({"failure":"transient"})),
        Response::builder().status(204).body(Body::empty()).unwrap(),
    ])
    .await;
    let (meeting, handle) = remote_ready(&f, &peer).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let media = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .media
        .as_ref()
        .unwrap();
    storage.lose_next_capture_acknowledgement();
    assert!(media.step(WorkerId::random()).await.unwrap());
    assert_eq!(storage.objects().len(), 1);
    assert!(current_exports(&f, meeting).await.is_empty());
    assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
    assert_eq!(f.jobs(meeting, "publish").await, 0);

    // PostgreSQL fault injection rolls back the completion transaction after both writes.
    sqlx::raw_sql(
        "CREATE FUNCTION fixture_fail_completed() RETURNS trigger LANGUAGE plpgsql AS
        $$BEGIN RAISE EXCEPTION 'fixture loses completion commit'; END$$;
        CREATE TRIGGER fixture_fail_completed BEFORE UPDATE ON meeting_sessions FOR EACH ROW
        WHEN (NEW.status='completed') EXECUTE FUNCTION fixture_fail_completed();",
    )
    .execute(f.pool())
    .await
    .unwrap();
    make_job_due(&f, meeting, "retrieve_transcript").await;
    assert!(media.step(WorkerId::random()).await.unwrap());
    assert_eq!(storage.objects().len(), 3);
    assert!(current_exports(&f, meeting).await.is_empty());
    assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
    assert_eq!(peer.calls().len(), 2);

    sqlx::raw_sql(
        "DROP TRIGGER fixture_fail_completed ON meeting_sessions;
        DROP FUNCTION fixture_fail_completed();",
    )
    .execute(f.pool())
    .await
    .unwrap();
    make_job_due(&f, meeting, "retrieve_transcript").await;
    use crate::adapters::persistence::integrations::renewal_tests::commit_proxy::{
        CommitProxy, Fault,
    };
    let proxy = CommitProxy::new(f.pool(), Fault::DropMeetingCompletionCommit).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(proxy.options.clone())
        .await
        .unwrap();
    let interrupted = MeetingMediaWorker::new(
        Arc::new(PostgresPersistence::with_credential_cipher(
            connection,
            cipher(1),
        )),
        app.services.providers.clone(),
        app.services.storage.as_ref().unwrap().clone(),
        None,
        app.services.policy.clone(),
    );
    assert!(interrupted.step(WorkerId::random()).await.unwrap());
    proxy.wait_drop().await;
    assert_eq!(proxy.dropped(), 1);
    let restarted = media_for_remote(&f, &app);
    let committed = current_exports(&f, meeting).await;
    assert_eq!(committed.len(), 2);
    assert_eq!(f.session_status(meeting).await, "completed");
    assert_eq!(
        job_state(&f, meeting, "retrieve_transcript").await.0,
        "done"
    );
    assert_eq!(f.jobs(meeting, "publish").await, 0);
    assert!(!restarted.step(WorkerId::random()).await.unwrap());
    assert_eq!(peer.calls().len(), 2);
    for (kind, key, digest, bytes) in committed {
        let objects = storage.objects();
        let file = objects
            .iter()
            .find(|object| object.key.as_str() == key)
            .unwrap();
        assert_eq!(file.bucket, BucketKind::Private);
        assert!(key.starts_with(&format!(
            "meetings/{}/{}/",
            f.company.as_uuid(),
            meeting.session.as_uuid()
        )));
        assert_eq!(digest, Sha256::digest(&file.bytes).to_vec());
        assert_eq!(bytes as usize, file.bytes.len());
        let content = std::str::from_utf8(&file.bytes).unwrap();
        assert!(!content.contains('\u{200b}'));
        if kind == "transcript_json" {
            let artifact: serde_json::Value = serde_json::from_str(content).unwrap();
            assert_eq!(file.content_type, "application/json");
            assert_eq!(artifact["source"], "remote_bot");
            assert_eq!(artifact["platform"], "zoom");
            assert_eq!(artifact["segments"][0]["seq"], 0);
            assert!(artifact["segments"][0]["start_ms"].is_null());
        } else {
            assert_eq!(file.content_type, "text/markdown; charset=utf-8");
            assert!(content.contains("Résumé"));
            assert!(!content.contains("[trap]("));
        }
    }

    let purge = composed_worker(&f, &peer, Arc::new(Policy(AtomicU8::new(0))));
    make_job_due(&f, meeting, "purge_provider").await;
    purge.step().await.unwrap();
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "pending");
    make_job_due(&f, meeting, "purge_provider").await;
    purge.step().await.unwrap();
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "done");
    assert_eq!(
        peer.calls()
            .iter()
            .filter(|(method, path)| method == "DELETE"
                && path == &format!("/v1/sessions/{}/media", handle.as_uuid()))
            .count(),
        2
    );
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .export_cleanup
            .as_ref()
            .unwrap()
            .step()
            .await
            .unwrap()
    );
    assert_eq!(storage.objects().len(), 2);
    let calls = peer.calls();
    assert_eq!(
        app.json(
            f.owner,
            "DELETE",
            &format!("/{}", meeting.session.as_uuid()),
            None,
            json!({})
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .erasure
            .step()
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert!(storage.objects().is_empty());
    assert!(!purge.step().await.unwrap());
    assert_eq!(peer.calls(), calls);
    assert_eq!(f.jobs(meeting, "purge_provider").await, 1);
    let audits: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_audit WHERE (company_id,meeting_session_id,action)=($1,$2,'meeting.deleted')")
        .bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(audits, 1);
}
