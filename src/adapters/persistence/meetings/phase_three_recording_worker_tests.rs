use super::*;

#[tokio::test]
async fn meeting_in_person_transcription_advances_past_a_full_locked_company_page() {
    use crate::adapters::persistence::meetings::media::MAX_MEDIA_COMPANY_SCAN;

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start(
        [
            "Beyond the locked page",
            "Released first",
            "Released second",
        ]
        .map(|text| response(200, json!({"text": text}))),
    )
    .await;
    let mut app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    let mut blocked = vec![seal_microphone(&f, &app).await];
    for index in 1..=MAX_MEDIA_COMPANY_SCAN {
        let (company, _) = f.sibling(MeetingProviderKind::Recall).await;
        sqlx::query(
            "UPDATE company_meeting_settings SET enabled=true,in_person_enabled=true,
                 last_media_claim_at=CASE WHEN $2 THEN clock_timestamp() END WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .bind(index == MAX_MEDIA_COMPANY_SCAN)
        .execute(f.pool())
        .await
        .unwrap();
        app.company = company;
        blocked.push(seal_microphone(&f, &app).await);
    }
    let healthy = blocked.pop().unwrap();
    blocked.sort_by_key(|meeting| meeting.company.as_uuid());
    let blocked_ids: Vec<_> = blocked
        .iter()
        .map(|meeting| meeting.session.as_uuid())
        .collect();
    let mut lock = f.pool().begin().await.unwrap();
    let attempts: Vec<i32> = sqlx::query_scalar(
        "SELECT attempts FROM meeting_jobs
         WHERE (action,state)=('transcribe_audio','pending') AND meeting_session_id=ANY($1)
         ORDER BY company_id FOR UPDATE",
    )
    .bind(&blocked_ids)
    .fetch_all(&mut *lock)
    .await
    .unwrap();
    assert_eq!(attempts, vec![0; MAX_MEDIA_COMPANY_SCAN]);

    let worker = media(&f, &app, &peer);
    assert!(!worker.step(WorkerId::random()).await.unwrap());
    assert!(peer.calls().is_empty());
    assert!(current_exports(&f, healthy).await.is_empty());
    assert!(worker.step(WorkerId::random()).await.unwrap());
    assert_eq!(current_exports(&f, healthy).await.len(), 2);
    assert_eq!(peer.calls().len(), 1);
    let attempts: Vec<i32> = sqlx::query_scalar(
        "SELECT attempts FROM meeting_jobs
         WHERE action='transcribe_audio' AND meeting_session_id=ANY($1)",
    )
    .bind(&blocked_ids)
    .fetch_all(&mut *lock)
    .await
    .unwrap();
    assert_eq!(attempts, vec![0; MAX_MEDIA_COMPANY_SCAN]);
    lock.commit().await.unwrap();

    let (first, second) = tokio::join!(
        worker.step(WorkerId::random()),
        worker.step(WorkerId::random()),
    );
    assert!(first.unwrap());
    assert!(second.unwrap());
    assert_eq!(peer.calls().len(), 3);
    let admitted: Vec<Uuid> = sqlx::query_scalar(
        "SELECT company_id FROM meeting_jobs
         WHERE (action,state)=('transcribe_audio','done') AND meeting_session_id=ANY($1)
         ORDER BY company_id",
    )
    .bind(blocked_ids)
    .fetch_all(f.pool())
    .await
    .unwrap();
    assert_eq!(
        admitted,
        [blocked[0].company.as_uuid(), blocked[1].company.as_uuid()]
    );
    for meeting in &blocked[..2] {
        assert_eq!(current_exports(&f, *meeting).await.len(), 2);
    }
}

#[tokio::test]
async fn meeting_in_person_transcription_skips_locked_due_job_across_worker_ticks() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start(
        ["Healthy first", "Healthy second", "Formerly locked"]
            .map(|text| response(200, json!({"text": text}))),
    )
    .await;
    let storage = private_storage();
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
    let blocked = seal_microphone(&f, &app).await;
    let mut lock = f.pool().begin().await.unwrap();
    let locked_job: Uuid = sqlx::query_scalar(
        "SELECT id FROM meeting_jobs WHERE (company_id,meeting_session_id,action,state)
         =($1,$2,'transcribe_audio','pending') FOR UPDATE",
    )
    .bind(f.company.as_uuid())
    .bind(blocked.session.as_uuid())
    .fetch_one(&mut *lock)
    .await
    .unwrap();

    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET enabled=true,in_person_enabled=true,
              last_media_claim_at=clock_timestamp() WHERE company_id=$1",
    )
    .bind(other.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let mut other_app = MeetingHttp::build(&f, &peer, policy, Some(storage), None).await;
    other_app.company = other;

    for expected in [1, 2] {
        let session = other_app.start_microphone(f.owner).await;
        assert_eq!(
            other_app
                .upload_chunk(f.owner, session, 0, Body::from(CAPTURE_WAVE))
                .await,
            StatusCode::OK
        );
        assert_eq!(
            other_app
                .json(
                    f.owner,
                    "POST",
                    &format!("/{session}/finish"),
                    None,
                    json!({"last_sequence":0, "total_bytes": CAPTURE_WAVE.len()})
                )
                .await
                .0,
            StatusCode::ACCEPTED
        );
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        assert_eq!(
            current_exports(
                &f,
                ScopedMeeting {
                    company: other,
                    session: MeetingSessionId::new(session)
                }
            )
            .await
            .len(),
            2
        );
        assert!(current_exports(&f, blocked).await.is_empty());
        assert_eq!(peer.calls().len(), expected);
    }
    let attempts: i32 = sqlx::query_scalar("SELECT attempts FROM meeting_jobs WHERE id=$1")
        .bind(locked_job)
        .fetch_one(&mut *lock)
        .await
        .unwrap();
    assert_eq!(attempts, 0);
    lock.commit().await.unwrap();
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(current_exports(&f, blocked).await.len(), 2);
    assert_eq!(peer.calls().len(), 3);
}

struct SttEffectPolicy(AtomicU8);

#[async_trait::async_trait]
impl MeetingEgressPolicy for SttEffectPolicy {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        if effect != MeetingEffect::SpeechToText {
            return Ok(true);
        }
        match self.0.load(Ordering::SeqCst) {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(AppError::ServiceUnavailable(
                "test STT policy unavailable".into(),
            )),
        }
    }
}

#[tokio::test]
async fn meeting_in_person_transcription_checks_stt_and_requester_before_read_and_send() {
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::entities::{access_level::AccessLevel, company_member::CompanyAccessRole};

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = private_storage();
    let policy = Arc::new(SttEffectPolicy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
    for deny in [1, 2] {
        policy.0.store(0, Ordering::SeqCst);
        let meeting = seal_microphone(&f, &app).await;
        let before = storage.reads();
        policy.0.store(deny, Ordering::SeqCst);
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        assert_eq!(storage.reads(), before);
        assert!(current_exports(&f, meeting).await.is_empty());
        assert!(peer.calls().is_empty());
        // Retire this fixture so the later worker tick cannot retry the earlier denied job.
        request_deletion(&f, meeting).await;
    }
    policy.0.store(0, Ordering::SeqCst);

    for during in [false, true] {
        let member = insert_user(f.pool()).await;
        insert_root_member(
            f.pool(),
            f.company,
            member,
            CompanyAccessRole::Member,
            AccessLevel::PUBLIC,
        )
        .await;
        let meeting = seal_microphone_for(&f, &app, member).await;
        let before = storage.reads();
        let revoke = || async {
            use crate::application::use_cases::company_invite::{
                CompanyInvitePersistence, RemoveCompanyMember,
            };
            f.store
                .remove_member(RemoveCompanyMember {
                    actor_id: f.owner,
                    company_id: f.company.as_uuid(),
                    member_user_id: member,
                })
                .await
                .unwrap();
        };
        let worker = media(&f, &app, &peer);
        if during {
            let barrier = storage.hold_next_read();
            let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
                tokio::join!(worker.step(WorkerId::random()), async {
                    barrier.entered.notified().await;
                    revoke().await;
                    barrier.resume.notify_one();
                })
            })
            .await
            .unwrap();
            assert!(result.unwrap());
        } else {
            revoke().await;
            assert!(worker.step(WorkerId::random()).await.unwrap());
        }
        assert_eq!(storage.reads(), before + usize::from(during));
        assert!(peer.calls().is_empty());
        assert!(current_exports(&f, meeting).await.is_empty());
        let attempts: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM meeting_stt_attempts
            WHERE (company_id,meeting_session_id)=($1,$2)",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(attempts, 0);
    }
}

#[tokio::test]
async fn meeting_transcript_store_bounds_export_cleanup_open_failures_and_abandoned_claims() {
    use crate::application::meetings::transcription::{
        MeetingExportCleanupStore, MeetingExportCleanupWorker,
    };
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer =
        Server::start((0..8).map(|_| response(200, json!({"text":"Published transcript"})))).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let storage_port = app.services.storage.as_ref().unwrap();
    let inaccessible = MeetingExportCleanupWorker {
        store: Arc::new(PostgresPersistence::with_credential_cipher(
            f.pool().clone(),
            CredentialCipher::for_test_with_keys(&[(2, [8; 32])], 2),
        )),
        storage: storage_port.clone(),
        owner: WorkerId::random(),
    };
    let healthy = MeetingExportCleanupWorker {
        store: f.store.clone(),
        storage: storage_port.clone(),
        owner: WorkerId::random(),
    };
    for scenario in ["opening", "abandoned", "completed_before_loss", "healthy"] {
        let meeting = seal_microphone(&f, &app).await;
        let barrier = storage.hold_next_capture_write();
        let initial = media(&f, &app, &peer);
        let abandoned = tokio::spawn(async move { initial.step(WorkerId::random()).await });
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            barrier.entered.notified(),
        )
        .await
        .unwrap();
        abandoned.abort();
        assert!(abandoned.await.unwrap_err().is_cancelled());
        let installed: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM meeting_objects
            WHERE (company_id,meeting_session_id,kind)=($1,$2,'transcript_json')
              AND encrypted_upload_session IS NOT NULL",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(installed, 1);
        assert!(current_exports(&f, meeting).await.is_empty());
        sqlx::query(
            "UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
            WHERE (company_id,meeting_session_id,action)=($1,$2,'transcribe_audio')",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        let committed = current_exports(&f, meeting).await;
        assert_eq!(committed.len(), 2);
        let unresolved = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meeting_objects AS object
                JOIN meeting_manifests AS manifest ON manifest.id=object.export_manifest_id
                WHERE (object.company_id,object.meeting_session_id)=($1,$2)
                AND manifest.export_state='superseded' AND object.encrypted_upload_session IS NOT NULL
                AND object.state<>'purged'")
                .bind(f.company.as_uuid()).bind(meeting.session.as_uuid())
                .fetch_one(f.pool()).await.unwrap()
        };
        let before = unresolved().await;
        assert!(before > 0);
        if scenario == "opening" {
            assert!(inaccessible.step().await.is_err());
            assert_eq!(
                job_state(&f, meeting, "retire_exports").await,
                ("pending".into(), Some("export_cleanup_retry".into()))
            );
            assert!(!inaccessible.step().await.unwrap());
        }
        if scenario != "healthy" {
            sqlx::query(
                "UPDATE meeting_jobs SET attempts=15,available_at=clock_timestamp()
                WHERE (company_id,meeting_session_id,action)=($1,$2,'retire_exports')",
            )
            .bind(f.company.as_uuid())
            .bind(meeting.session.as_uuid())
            .execute(f.pool())
            .await
            .unwrap();
            if scenario == "opening" {
                assert!(inaccessible.step().await.is_err());
            } else if scenario == "completed_before_loss" {
                // Storage and row retirement finish before the job settlement loses its owner.
                sqlx::raw_sql(
                    "CREATE FUNCTION fixture_forget_export_cleanup() RETURNS trigger LANGUAGE plpgsql
                        AS $$BEGIN RAISE EXCEPTION 'fixture loses final cleanup lease'; END$$;
                     CREATE TRIGGER fixture_fail_export_cleanup BEFORE UPDATE ON meeting_jobs
                       FOR EACH ROW WHEN (OLD.action='retire_exports' AND NEW.state='done')
                       EXECUTE FUNCTION fixture_forget_export_cleanup();",
                )
                .execute(f.pool())
                .await
                .unwrap();
                assert!(healthy.step().await.is_err());
                sqlx::raw_sql("DROP FUNCTION fixture_forget_export_cleanup() CASCADE")
                    .execute(f.pool())
                    .await
                    .unwrap();
                assert_eq!(unresolved().await, 0);
            } else {
                let claim = f
                    .store
                    .claim_export_cleanup(WorkerId::random())
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(claim.meeting, meeting);
            }
            if scenario != "opening" {
                sqlx::query(
                    "UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
                    WHERE (company_id,meeting_session_id,action)=($1,$2,'retire_exports')",
                )
                .bind(f.company.as_uuid())
                .bind(meeting.session.as_uuid())
                .execute(f.pool())
                .await
                .unwrap();
            }
            assert!(!healthy.step().await.unwrap());
            if scenario == "completed_before_loss" {
                assert_eq!(
                    job_state(&f, meeting, "retire_exports").await,
                    ("done".into(), None)
                );
                assert_eq!(unresolved().await, 0);
            } else {
                assert_eq!(
                    job_state(&f, meeting, "retire_exports").await,
                    ("failed".into(), Some("export_cleanup_unresolved".into()))
                );
                assert_eq!(unresolved().await, before);
                let cleanup: Uuid = sqlx::query_scalar(
                    "SELECT id FROM meeting_jobs
                    WHERE (company_id,meeting_session_id,action)=($1,$2,'retire_exports')",
                )
                .bind(f.company.as_uuid())
                .bind(meeting.session.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
                f.store
                    .redrive_meeting_cleanup(f.company, meeting.session, cleanup)
                    .await
                    .unwrap();
                let restarted = MeetingExportCleanupWorker {
                    store: f.store.clone(),
                    storage: storage_port.clone(),
                    owner: WorkerId::random(),
                };
                assert!(restarted.step().await.unwrap());
                assert_eq!(job_state(&f, meeting, "retire_exports").await.0, "done");
                assert_eq!(unresolved().await, 0);
                assert!(
                    f.store
                        .redrive_meeting_cleanup(f.company, meeting.session, cleanup)
                        .await
                        .is_err()
                );
            }
        } else {
            assert!(healthy.step().await.unwrap());
            assert_eq!(job_state(&f, meeting, "retire_exports").await.0, "done");
            assert_eq!(unresolved().await, 0);
        }
        assert_eq!(current_exports(&f, meeting).await, committed);
        for (_, key, digest, _) in committed {
            let objects = storage.objects();
            let object = objects
                .iter()
                .find(|object| object.key.as_str() == key)
                .unwrap();
            assert_eq!(Sha256::digest(&object.bytes).to_vec(), digest);
        }
    }
}

#[tokio::test]
async fn meeting_in_person_transcription_rejects_malformed_language_without_commit() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start(
        ["x", "en-a", "en-x", "zh-Hans-CN-a-fixture-x-practice"].map(|language| {
            response(
                200,
                json!({"text": "Allowed content", "language": language}),
            )
        }),
    )
    .await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(private_storage()),
        None,
    )
    .await;
    for valid in [false, false, false, true] {
        let meeting = seal_microphone(&f, &app).await;
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        assert_eq!(
            current_exports(&f, meeting).await.len(),
            if valid { 2 } else { 0 }
        );
        if !valid {
            assert_eq!(f.session_status(meeting).await, "failed");
            assert_eq!(f.jobs(meeting, "publish").await, 0);
        }
    }
    assert_eq!(peer.calls().len(), 4);
}

#[tokio::test]
async fn meeting_in_person_transcription_capture_recovery_cannot_fence_live_export() {
    use crate::application::meetings::in_person::MeetingRecordingStore;
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET allow_audio_retention=true WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let peer = Server::start([response(200, json!({"text":"Verified prefix only"}))]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let session = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, session, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    storage.lose_next_capture_acknowledgement();
    assert_eq!(
        app.upload_chunk(f.owner, session, 1, Body::from("unknown tail"))
            .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    sqlx::query("UPDATE meeting_objects SET write_deadline_at=clock_timestamp()-interval '1 second'
        WHERE id=(SELECT object_attempt_id FROM meeting_audio_chunks WHERE meeting_session_id=$1 AND seq=1)")
        .bind(session).execute(f.pool()).await.unwrap();
    sqlx::query(
        "UPDATE meeting_recordings SET last_verified_at=clock_timestamp()-interval '6 minutes'
        WHERE meeting_session_id=$1",
    )
    .bind(session)
    .execute(f.pool())
    .await
    .unwrap();
    let abandoned = f.store.abandoned_recording().await.unwrap().unwrap();
    // Drive the sweep's committed prefix while leaving its independent cleanup job queued.
    assert!(
        f.store
            .sweep_recording(WorkerId::random(), abandoned, true)
            .await
            .unwrap()
    );
    let meeting = scoped(&f, session);
    assert_eq!(chunk_count(&f, meeting).await, 1);
    let hold = storage.hold_next_capture_write();
    let worker = media(&f, &app, &peer);
    let upload = tokio::spawn(async move { worker.step(WorkerId::random()).await.unwrap() });
    tokio::time::timeout(std::time::Duration::from_secs(8), hold.entered.notified())
        .await
        .unwrap();
    let pool = f.pool();
    let company = f.company.as_uuid();
    let pending = |kind: &'static str| async move {
        sqlx::query_scalar::<_,i64>("SELECT count(*) FROM meeting_objects
            WHERE (company_id,meeting_session_id,kind)=($1,$2,$3) AND encrypted_upload_session IS NOT NULL")
            .bind(company).bind(session).bind(kind).fetch_one(pool).await.unwrap()
    };
    assert_eq!(pending("audio_chunk").await, 1);
    assert_eq!(pending("transcript_json").await, 1);
    assert!(app.recording_step().await);
    assert_eq!(pending("audio_chunk").await, 0);
    assert_eq!(pending("transcript_json").await, 1);
    sqlx::query(
        "UPDATE company_meeting_settings SET allow_audio_retention=false WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    hold.resume.notify_one();
    assert!(upload.await.unwrap());
    let committed = current_exports(&f, meeting).await;
    assert_eq!(committed.len(), 2);
    assert!(
        committed
            .iter()
            .all(|(kind, _, _, _)| kind != "retained_audio")
    );
    assert!(app.recording_step().await);
    assert_eq!(chunk_count(&f, meeting).await, 0);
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
    assert_eq!(current_exports(&f, meeting).await, committed);
}
#[tokio::test]
async fn meeting_in_person_transcription_recovery_rechecks_deletion_and_stop_releases_media_lanes()
{
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let (delayed, entered, release) = delayed_transcript();
    let peer = Server::start([response(200, json!({"text":"", "language":"en"})), delayed]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let failed = seal_microphone(&f, &app).await;
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(failed).await, "failed");
    let requester = MeetingActor {
        company: f.company,
        user: f.owner,
    };
    let recovery = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .recovery
        .as_ref()
        .unwrap();
    assert_eq!(
        recovery.read(requester, failed).await.unwrap().1.as_ref(),
        CAPTURE_WAVE
    );
    let barrier = storage.hold_next_read();
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(recovery.read(requester, failed), async {
            barrier.entered.notified().await;
            request_deletion(&f, failed).await;
            barrier.resume.notify_one();
        })
    })
    .await
    .unwrap();
    assert!(result.is_err());
    let reads = storage.reads();
    assert!(recovery.read(requester, failed).await.is_err());
    assert_eq!(storage.reads(), reads);

    let meeting = seal_microphone(&f, &app).await;
    let stop = tokio_util::sync::CancellationToken::new();
    let lanes = tokio::spawn({
        let media = media(&f, &app, &peer);
        let stop = stop.clone();
        async move { media.run(stop).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    stop.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(10), lanes)
        .await
        .unwrap()
        .unwrap();
    release.notify_one();
    assert_eq!(peer.calls().len(), 2);
    assert!(current_exports(&f, meeting).await.is_empty());
    assert_eq!(job_state(&f, meeting, "transcribe_audio").await.0, "leased");
    assert_eq!(f.jobs(meeting, "publish").await, 0);
}

#[tokio::test]
async fn meeting_in_person_transcription_independent_sweep_seals_before_late_chunk() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"text":"Only the confirmed prefix"}))]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let session = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, session, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    let barrier = storage.hold_next_capture_write();
    let write = app.upload_chunk(f.owner, session, 1, Body::from("stale tail"));
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(write, async {
            barrier.entered.notified().await;
            sqlx::query("UPDATE meeting_objects SET write_deadline_at=clock_timestamp()-interval '1 second'
                WHERE id=(SELECT object_attempt_id FROM meeting_audio_chunks WHERE meeting_session_id=$1 AND seq=1)")
                .bind(session).execute(f.pool()).await.unwrap();
            sqlx::query("UPDATE meeting_recordings SET last_verified_at=clock_timestamp()-interval '6 minutes'
                WHERE meeting_session_id=$1")
                .bind(session).execute(f.pool()).await.unwrap();
            assert!(app.recording_step().await);
            barrier.resume.notify_one();
        })
    }).await.unwrap();
    assert!(matches!(
        result,
        StatusCode::NOT_FOUND | StatusCode::SERVICE_UNAVAILABLE
    ));
    let meeting = scoped(&f, session);
    assert_eq!(f.session_status(meeting).await, "transcribing");
    assert_eq!(chunk_count(&f, meeting).await, 1);
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    let wire = peer.body(0);
    assert!(
        wire.windows(CAPTURE_WAVE.len())
            .any(|part| part == CAPTURE_WAVE)
    );
    assert!(
        !wire
            .windows(b"stale tail".len())
            .any(|part| part == b"stale tail")
    );
    assert_eq!(current_exports(&f, meeting).await.len(), 2);
}
