use super::*;
use crate::adapters::persistence::test_support::{WriteBarrier, competing_writes};

async fn final_attempt(f: &Fixture, meeting: ScopedMeeting, action: &str) -> Uuid {
    sqlx::query_scalar(
        "UPDATE meeting_jobs SET attempts=15,available_at=clock_timestamp()
        WHERE (company_id,meeting_session_id,action)=($1,$2,$3) AND state='pending' RETURNING id",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(action)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

async fn assert_retained_transcript(
    f: &Fixture,
    app: &MeetingHttp,
    meeting: ScopedMeeting,
    exports: &[(String, String, Vec<u8>, i64)],
) {
    assert_eq!(f.session_status(meeting).await, "completed");
    assert_eq!(current_exports(f, meeting).await, exports);
    let path = format!(
        "/ui/meetings/{}/download/json?company_id={}",
        meeting.session.as_uuid(),
        f.company.as_uuid()
    );
    let response = governance::ui(app, f.owner, &path).await;
    assert_eq!(response.status(), StatusCode::OK);
    let json = exports
        .iter()
        .find(|entry| entry.0 == "transcript_json")
        .unwrap();
    let bytes = to_bytes(response.into_body(), json.3 as usize)
        .await
        .unwrap();
    assert_eq!(Sha256::digest(&bytes).to_vec(), json.2);
    assert_eq!(f.jobs(meeting, "publish").await, 0);
    assert_eq!(f.jobs(meeting, "erase").await, 0);
}

#[tokio::test]
async fn meeting_setup_retained_provider_redrive_keeps_departure_order_and_original_handle() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let peer = Server::start([
        response_transcript("Original provider transcript"),
        response(503, json!({})),
        response(503, json!({})),
        Response::builder().status(204).body(Body::empty()).unwrap(),
        Response::builder().status(204).body(Body::empty()).unwrap(),
    ])
    .await;
    let storage = private_storage();
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage), None).await;
    let (meeting, handle) = remote_ready(&f, &peer).await;
    assert!(
        media_for_remote(&f, &app)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let exports = current_exports(&f, meeting).await;
    let lifecycle = composed_worker(&f, &peer, policy.clone());
    let purge = final_attempt(&f, meeting, "purge_provider").await;
    assert!(lifecycle.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "failed");
    assert!(!lifecycle.step().await.unwrap());

    let leave: Uuid = sqlx::query_scalar(
        "INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action,attempts)
        VALUES($1,$2,1,'leave_provider',15) RETURNING id",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(lifecycle.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "leave_provider").await.0, "failed");
    let (other, _) = f.sibling(MeetingProviderKind::SelfHosted).await;
    let wrong = f.remote(f.owner).await;
    for (company, session, job) in [
        (other, meeting.session, leave),
        (f.company, wrong.session, leave),
        (f.company, meeting.session, Uuid::new_v4()),
        (f.company, meeting.session, purge),
    ] {
        assert!(
            f.store
                .redrive_meeting_cleanup(company, session, job)
                .await
                .is_err()
        );
    }
    let other_generation: Uuid = sqlx::query_scalar(
        "INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action,state)
        VALUES($1,$2,2,'purge_provider','failed') RETURNING id",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, other_generation)
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM meeting_jobs WHERE id=$1")
        .bind(other_generation)
        .execute(f.pool())
        .await
        .unwrap();
    let writes = competing_writes(
        f.pool(),
        WriteBarrier::MeetingJobs,
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, leave),
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, leave),
    )
    .await;
    assert!(writes.first.is_ok());
    assert!(matches!(writes.second, Err(AppError::NotFound(_))));
    let restarted = composed_worker(&f, &peer, policy);
    assert!(restarted.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "leave_provider").await.0, "done");
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, leave)
            .await
            .is_err()
    );
    // A confirmed departure advances the existing poll. Its owner retires the obsolete
    // poll without a provider call before restoring the failed purge.
    let completed_departure_calls = peer.calls();
    assert!(restarted.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "poll_provider").await.0, "cancelled");
    assert_eq!(peer.calls(), completed_departure_calls);
    assert!(!restarted.step().await.unwrap());
    redrive_through_operator(&f, meeting, purge).await;
    assert!(restarted.step().await.unwrap());
    assert!(!restarted.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "done");
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, purge)
            .await
            .is_err()
    );
    let path = format!("/v1/sessions/{}", handle.as_uuid());
    assert_eq!(
        peer.calls(),
        [
            ("GET".into(), format!("{path}/transcript")),
            ("DELETE".into(), format!("{path}/media")),
            ("POST".into(), format!("{path}/leave")),
            ("POST".into(), format!("{path}/leave")),
            ("DELETE".into(), format!("{path}/media")),
        ]
    );
    assert_retained_transcript(&f, &app, meeting, &exports).await;
}

#[tokio::test]
async fn meeting_setup_retained_provider_redrive_hands_off_to_native_delete_in_both_orders() {
    for delete_first in [true, false] {
        let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
        enable_recording(&f).await;
        let peer = Server::start([
            response_transcript("Retained provider transcript"),
            response(503, json!({})),
            Response::builder().status(204).body(Body::empty()).unwrap(),
        ])
        .await;
        let storage = private_storage();
        let policy = Arc::new(Policy(AtomicU8::new(0)));
        let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
        let (meeting, handle) = remote_ready(&f, &peer).await;
        assert!(
            media_for_remote(&f, &app)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        let purge = final_attempt(&f, meeting, "purge_provider").await;
        let lifecycle = composed_worker(&f, &peer, policy.clone());
        assert!(lifecycle.step().await.unwrap());
        let sibling = reserve_retained_sibling(&f, &app).await;
        let id = meeting.session.as_uuid();
        let path = format!("/{id}");
        let job = || {
            sqlx::query_as::<_, (Uuid, i64, String, i32)>(
                "SELECT id,generation,state,attempts FROM meeting_jobs
                 WHERE (company_id,meeting_session_id,action)=($1,$2,'purge_provider')",
            )
            .bind(f.company.as_uuid())
            .bind(id)
            .fetch_one(f.pool())
        };
        let identity = || {
            sqlx::query_as::<_, (Uuid, Uuid, i64)>(
                "SELECT provider_request_id,provider_session_id,generation FROM meeting_sessions
                 WHERE (company_id,id)=($1,$2)",
            )
            .bind(f.company.as_uuid())
            .bind(id)
            .fetch_one(f.pool())
        };
        let (request, session_handle, generation) = identity().await.unwrap();
        assert_eq!(session_handle, handle.as_uuid());
        let failed = (purge, generation, "failed".to_owned(), 16);
        let pending = (purge, generation, "pending".to_owned(), 0);
        assert_eq!(job().await.unwrap(), failed);
        let delete = || app.json(f.owner, "DELETE", &path, None, json!({}));
        let retained_redrive = || {
            f.store
                .redrive_meeting_cleanup(f.company, meeting.session, purge)
        };
        let ((status, receipt), retained_result) = if delete_first {
            let writes = competing_writes(
                f.pool(),
                WriteBarrier::MeetingJobs,
                delete(),
                retained_redrive(),
            )
            .await;
            (writes.first, writes.second)
        } else {
            let writes = competing_writes(
                f.pool(),
                WriteBarrier::MeetingJobs,
                retained_redrive(),
                delete(),
            )
            .await;
            (writes.second, writes.first)
        };
        assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
        assert_eq!(
            meeting_detail_status(&f, &app, meeting).await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            identity().await.unwrap(),
            (request, session_handle, generation + 1)
        );
        assert_eq!(f.jobs(meeting, "purge_provider").await, 1);
        assert!(matches!(
            retained_redrive().await,
            Err(AppError::NotFound(_))
        ));
        let operation = receipt["id"].as_str().unwrap().parse::<Uuid>().unwrap();
        assert!(matches!(
            f.store
                .redrive_meeting_erasure(f.company, Uuid::new_v4(), purge)
                .await,
            Err(AppError::NotFound(_))
        ));
        let erase = sqlx::query_scalar(
            "SELECT id FROM meeting_jobs WHERE (company_id,meeting_session_id,action)=($1,$2,'erase')",
        )
        .bind(f.company.as_uuid())
        .bind(id)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert!(matches!(
            f.store
                .redrive_meeting_erasure(f.company, operation, erase)
                .await,
            Err(AppError::NotFound(_))
        ));
        if delete_first {
            assert!(matches!(retained_result, Err(AppError::NotFound(_))));
            assert_eq!(job().await.unwrap(), failed);
            assert!(!lifecycle.step().await.unwrap());
            assert_eq!(
                f.store
                    .redrive_meeting_erasure(f.company, operation, purge)
                    .await
                    .unwrap(),
                1
            );
        } else {
            retained_result.unwrap();
        }
        assert_eq!(job().await.unwrap(), pending);
        assert!(matches!(
            f.store
                .redrive_meeting_erasure(f.company, operation, purge)
                .await,
            Err(AppError::NotFound(_))
        ));
        let restarted = composed_worker(&f, &peer, policy);
        assert!(restarted.step().await.unwrap());
        assert!(!restarted.step().await.unwrap());
        assert_eq!(job().await.unwrap(), (purge, generation, "done".into(), 1));
        assert!(matches!(
            f.store
                .redrive_meeting_erasure(f.company, operation, purge)
                .await,
            Err(AppError::NotFound(_))
        ));
        let provider_path = format!("/v1/sessions/{}", handle.as_uuid());
        assert_eq!(
            peer.calls(),
            [
                ("GET".into(), format!("{provider_path}/transcript")),
                ("DELETE".into(), format!("{provider_path}/media")),
                ("DELETE".into(), format!("{provider_path}/media")),
            ]
        );
        assert_eq!(f.jobs(meeting, "dispatch").await, 1);
        assert_eq!(f.jobs(meeting, "publish").await, 0);
        finish_native_erasure(&f, &app, &storage, meeting, &receipt, sibling).await;
    }
}

#[tokio::test]
async fn meeting_setup_retained_recording_purge_redrive_leaves_the_transcript() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(
        200,
        json!({"text":"Keep this transcript","language":"en"}),
    )])
    .await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let exports = current_exports(&f, meeting).await;
    let job = final_attempt(&f, meeting, "purge_objects").await;
    storage.fail_next_delete();
    assert!(app.recording_step().await);
    assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "failed");
    assert_eq!(chunk_count(&f, meeting).await, 1);
    assert!(!app.recording_step().await);
    let unsupported: Uuid = sqlx::query_scalar(
        "INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action,state)
        VALUES($1,$2,1,'publish','failed') RETURNING id",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, unsupported)
            .await
            .is_err()
    );
    sqlx::query("DELETE FROM meeting_jobs WHERE id=$1")
        .bind(unsupported)
        .execute(f.pool())
        .await
        .unwrap();
    f.store
        .redrive_meeting_cleanup(f.company, meeting.session, job)
        .await
        .unwrap();
    let worker = &app.services.runtime.as_ref().unwrap().recordings;
    let restarted = crate::application::meetings::in_person::RecordingWorker {
        capture: worker.capture.clone(),
        inspection: worker.inspection.clone(),
        owner: WorkerId::random(),
    };
    assert!(restarted.step().await.unwrap());
    assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "done");
    assert_eq!(chunk_count(&f, meeting).await, 0);
    assert_eq!(storage.objects().len(), 2);
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, job)
            .await
            .is_err()
    );
    assert_eq!(
        peer.calls(),
        [("POST".into(), "/audio/transcriptions".into())]
    );
    assert_retained_transcript(&f, &app, meeting, &exports).await;
}

#[tokio::test]
async fn meeting_setup_detached_writer_redrive_and_native_cancellation_preserve_purge_ownership() {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;

    for cancellation_first in [None, Some(true), Some(false)] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let peer = Server::start([]).await;
        let storage = private_storage();
        let app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(storage.clone()),
            None,
        )
        .await;
        let id = app.start_microphone(f.owner).await;
        let meeting = scoped(&f, id);
        storage.lose_next_capture_acknowledgement();
        assert_eq!(
            app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
                .await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let original: Uuid = sqlx::query_scalar(
            "UPDATE meeting_objects SET write_deadline_at=clock_timestamp()-interval '1 second'
            WHERE (company_id,meeting_session_id)=($1,$2) RETURNING id",
        )
        .bind(f.company.as_uuid())
        .bind(id)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(
            app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
                .await,
            StatusCode::OK
        );
        let job = final_attempt(&f, meeting, "fence_capture_uploads").await;
        storage.fail_next_capture_fence();
        assert!(app.recording_step().await);
        assert_eq!(
            job_state(&f, meeting, "fence_capture_uploads").await.0,
            "failed"
        );
        let detached = || {
            sqlx::query_as::<_, (bool, bool)>(
                "SELECT encrypted_upload_session IS NOT NULL,write_settled_at IS NOT NULL
            FROM meeting_objects WHERE id=$1",
            )
            .bind(original)
            .fetch_one(f.pool())
        };
        assert_eq!(detached().await.unwrap(), (true, false));
        let redrive = || {
            f.store
                .redrive_meeting_cleanup(f.company, meeting.session, job)
        };
        let Some(cancellation_first) = cancellation_first else {
            redrive().await.unwrap();
            assert!(app.recording_step().await);
            assert_eq!(detached().await.unwrap(), (false, true));
            assert_eq!(
                job_state(&f, meeting, "fence_capture_uploads").await.0,
                "done"
            );
            assert_eq!(storage.objects().len(), 1);
            assert!(redrive().await.is_err());
            continue;
        };
        let mut barrier = f.pool().begin().await.unwrap();
        sqlx::query("LOCK TABLE meeting_jobs IN SHARE MODE")
            .execute(&mut *barrier)
            .await
            .unwrap();
        let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *barrier)
            .await
            .unwrap();
        let cancel_path = format!("/{id}/cancel");
        let cancel = || app.json(f.owner, "POST", &cancel_path, None, json!({}));
        let release = async {
            let first = wait_until_blocked_by(f.pool(), blocker).await;
            wait_until_blocked_by(f.pool(), first).await;
            barrier.commit().await.unwrap();
        };
        let (cancelled, reset, ()) = if cancellation_first {
            tokio::join!(
                cancel(),
                async {
                    wait_until_blocked_by(f.pool(), blocker).await;
                    redrive().await
                },
                release
            )
        } else {
            let (reset, cancelled, ()) = tokio::join!(
                redrive(),
                async {
                    wait_until_blocked_by(f.pool(), blocker).await;
                    cancel().await
                },
                release
            );
            (cancelled, reset, ())
        };
        assert_eq!(cancelled.0, StatusCode::ACCEPTED, "{}", cancelled.1);
        assert_eq!(reset.is_err(), cancellation_first);
        assert!(redrive().await.is_err());
        assert_eq!(
            job_state(&f, meeting, "fence_capture_uploads").await,
            ("cancelled".into(), None)
        );
        assert_eq!(detached().await.unwrap(), (true, false));
        storage.fail_next_capture_fence();
        let worker = &app.services.runtime.as_ref().unwrap().recordings;
        let restarted = crate::application::meetings::in_person::RecordingWorker {
            capture: worker.capture.clone(),
            inspection: worker.inspection.clone(),
            owner: WorkerId::random(),
        };
        assert!(restarted.step().await.unwrap());
        assert_eq!(detached().await.unwrap(), (true, false));
        assert_eq!(storage.objects().len(), 1);
        make_job_due(&f, meeting, "purge_objects").await;
        assert!(restarted.step().await.unwrap());
        assert_eq!(detached().await.unwrap(), (false, true));
        assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "done");
        assert!(storage.objects().is_empty());
        assert_eq!(
            job_state(&f, meeting, "fence_capture_uploads").await,
            ("cancelled".into(), None)
        );
        assert!(peer.calls().is_empty());
    }
}

// Verification can supply the actual host executable to exercise the deployment command.
async fn redrive_through_operator(f: &Fixture, meeting: ScopedMeeting, job: Uuid) {
    use sqlx::ConnectOptions;

    let Some(cli) = std::env::var_os("OPENBOT_MEETING_REDRIVE_CLI") else {
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, job)
            .await
            .unwrap();
        return;
    };
    let target = f.pool().connect_options().to_url_lossy();
    let run = |company: CompanyId| {
        let mut command = tokio::process::Command::new(&cli);
        command
            .args([
                "meetings",
                "redrive-cleanup",
                &company.as_uuid().to_string(),
                &meeting.session.as_uuid().to_string(),
                &job.to_string(),
            ])
            .env_clear()
            .env("DATABASE_URL", target.as_str())
            .env(
                "CREDENTIAL_ENCRYPTION_KEYS",
                format!("1:{}", STANDARD.encode([7; 32])),
            )
            .env("CREDENTIAL_ENCRYPTION_ACTIVE_VERSION", "1")
            .kill_on_drop(true);
        async move {
            tokio::time::timeout(std::time::Duration::from_secs(15), command.output())
                .await
                .expect("operator fixture command terminated")
                .unwrap()
        }
    };
    assert!(!run(CompanyId::new(Uuid::new_v4())).await.status.success());
    let result = run(f.company).await;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        String::from_utf8_lossy(&result.stdout).contains("1 failed meeting cleanup job scheduled")
    );
    println!(
        "The deployment subprocess scheduled one exact retained cleanup after refusing the wrong company."
    );
}
