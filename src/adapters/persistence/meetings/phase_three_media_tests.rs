use super::*;
use crate::{
    adapters::storage::{BucketKind, FileStorage},
    application::meetings::{
        dispatch::MeetingActor,
        transcription::{MeetingMediaStore, MeetingMediaWorker, SttDestination},
    },
};

async fn seal_microphone(f: &Fixture, app: &MeetingHttp) -> ScopedMeeting {
    seal_microphone_for(f, app, f.owner).await
}

async fn seal_microphone_for(f: &Fixture, app: &MeetingHttp, requester: Uuid) -> ScopedMeeting {
    let meeting = app.start_microphone(requester).await;
    seal_recording_session(f, app, requester, meeting).await
}

async fn seal_recording_session(
    f: &Fixture,
    app: &MeetingHttp,
    requester: Uuid,
    meeting: Uuid,
) -> ScopedMeeting {
    assert_eq!(
        app.upload_chunk(requester, meeting, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK,
    );
    let (status, body) = app
        .json(
            requester,
            "POST",
            &format!("/{meeting}/finish"),
            None,
            json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let meeting = ScopedMeeting {
        company: app.company,
        session: MeetingSessionId::new(meeting),
    };
    assert_eq!(f.session_status(meeting).await, "transcribing");
    assert!(!capture_reserved(f, meeting).await);
    meeting
}

fn stt(peer: &Server) -> Arc<TranscriptionEndpointDriver> {
    Arc::new(
        TranscriptionEndpointDriver::new(scripted_stt())
            .unwrap()
            .with_scripted_endpoint(&peer.base),
    )
}

fn media(f: &Fixture, app: &MeetingHttp, peer: &Server) -> MeetingMediaWorker {
    MeetingMediaWorker::new(
        f.store.clone(),
        app.services.providers.clone(),
        app.services.storage.as_ref().unwrap().clone(),
        Some(stt(peer)),
        app.services.policy.clone(),
    )
}

fn response_transcript(text: &str) -> Response {
    response(
        200,
        json!({"language":"en","segments":[
            {"times":null,"speaker":{"kind":"observed","label":"Eve [demo]"},"text":text}
        ]}),
    )
}

async fn remote_ready(f: &Fixture, peer: &Server) -> (ScopedMeeting, ProviderSessionHandle) {
    let meeting = f.remote(f.owner).await;
    let handle = ready_remote_session(f, peer, meeting).await;
    (meeting, handle)
}

async fn ready_remote_session(
    f: &Fixture,
    peer: &Server,
    meeting: ScopedMeeting,
) -> ProviderSessionHandle {
    let handle = ProviderSessionHandle::random();
    let dispatch = f.dispatch(meeting, Some(handle)).await;
    assert_eq!(
        f.send(
            "finished",
            worker_body(handle, dispatch.request, "ready", true, Utc::now()),
            true
        )
        .await,
        StatusCode::ACCEPTED,
    );
    let worker = composed_worker(f, peer, Arc::new(Policy(AtomicU8::new(0))));
    worker.step().await.unwrap();
    assert_eq!(f.session_status(meeting).await, "transcribing");
    handle
}

async fn current_exports(
    f: &Fixture,
    meeting: ScopedMeeting,
) -> Vec<(String, String, Vec<u8>, i64)> {
    sqlx::query_as("SELECT object.kind,object.object_key,object.sha256,object.byte_len
        FROM meeting_sessions AS session
        JOIN meeting_manifest_entries AS entry
          ON (entry.company_id,entry.meeting_session_id,entry.manifest_id)=(session.company_id,session.id,session.manifest_id)
        JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=
            (entry.company_id,entry.meeting_session_id,entry.object_attempt_id)
        WHERE (session.company_id,session.id)=($1,$2) ORDER BY object.kind")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid())
        .fetch_all(f.pool()).await.unwrap()
}

async fn chunk_count(f: &Fixture, meeting: ScopedMeeting) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM meeting_audio_chunks WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

fn private_storage() -> Arc<FakeStorage> {
    Arc::new(FakeStorage::new())
}

#[path = "phase_three_remote_media_tests.rs"]
mod remote_media;

fn media_for_remote(f: &Fixture, app: &MeetingHttp) -> MeetingMediaWorker {
    MeetingMediaWorker::new(
        f.store.clone(),
        app.services.providers.clone(),
        app.services.storage.as_ref().unwrap().clone(),
        None,
        app.services.policy.clone(),
    )
}

#[tokio::test]
async fn meeting_in_person_transcription_pin_competing_claims_and_retained_cleanup() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET allow_audio_retention=true WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let original = Server::start([response(
        200,
        json!({"text":"Normal meeting","language":"en"}),
    )])
    .await;
    let replacement = Server::start([]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &original,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = seal_microphone(&f, &app).await;
    let (mut first_position, mut second_position) = (None, None);
    let (first, competitor) = tokio::join!(
        f.store.claim_media(WorkerId::random(), &mut first_position),
        f.store
            .claim_media(WorkerId::random(), &mut second_position),
    );
    let (first, competitor) = (first.unwrap(), competitor.unwrap());
    assert_eq!(
        usize::from(first.is_some()) + usize::from(competitor.is_some()),
        1
    );
    let claim = first.or(competitor).unwrap();
    let driver = stt(&original);
    f.store
        .prepare_media(
            claim,
            Some(SttDestination {
                fingerprint: driver.destination_fingerprint(),
                max_bytes: driver.max_audio_bytes(),
            }),
        )
        .await
        .unwrap();
    let reads_before = storage.reads();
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
        media(&f, &app, &replacement)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(storage.reads(), reads_before);
    assert!(replacement.calls().is_empty());
    assert_eq!(
        job_state(&f, meeting, "transcribe_audio")
            .await
            .1
            .as_deref(),
        Some("stt_destination_changed")
    );

    make_job_due(&f, meeting, "transcribe_audio").await;
    assert!(
        media(&f, &app, &original)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(
        original.calls(),
        vec![("POST".into(), "/audio/transcriptions".into())]
    );
    assert!(
        original
            .body(0)
            .windows(CAPTURE_WAVE.len())
            .any(|window| window == CAPTURE_WAVE)
    );
    let exports = current_exports(&f, meeting).await;
    assert_eq!(exports.len(), 3);
    assert_eq!(exports[0].0, "retained_audio");
    assert_eq!(exports[0].2, Sha256::digest(CAPTURE_WAVE).to_vec());
    let artifacts = storage.objects();
    let json_file = artifacts
        .iter()
        .find(|object| object.content_type == "application/json")
        .unwrap();
    let transcript: serde_json::Value = serde_json::from_slice(&json_file.bytes).unwrap();
    assert_eq!(transcript["source"], "in_person");
    assert!(transcript["platform"].is_null());
    assert_eq!(transcript["speakers"], json!([{"kind":"unattributed"}]));
    let early = sqlx::query("DELETE FROM meeting_audio_chunks WHERE meeting_session_id=$1")
        .bind(meeting.session.as_uuid())
        .execute(f.pool())
        .await
        .unwrap_err();
    assert_constraint(early, "meeting_capture_ledger_immutable");

    storage.fail_next_delete();
    assert!(app.recording_step().await);
    assert_eq!(chunk_count(&f, meeting).await, 1);
    make_job_due(&f, meeting, "purge_objects").await;
    assert!(app.recording_step().await);
    assert_eq!(chunk_count(&f, meeting).await, 0);
    assert_eq!(storage.objects().len(), 3);
    assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "done");

    sqlx::query(
        "UPDATE company_meeting_settings SET allow_audio_retention=false WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    assert!(!app.recording_step().await);
    assert_eq!(current_exports(&f, meeting).await, exports);
    let id = meeting.session.as_uuid();
    let download = format!(
        "/ui/meetings/{id}/download/json?company_id={}",
        f.company.as_uuid()
    );
    assert_eq!(
        governance::ui(&app, f.owner, &download).await.status(),
        StatusCode::OK
    );
    assert!(storage.objects().iter().any(
        |object| object.key.as_str() == exports[0].1 && object.bytes.as_slice() == CAPTURE_WAVE
    ));

    let (status, receipt) = app
        .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    assert_eq!(
        governance::ui(&app, f.owner, &download).await.status(),
        StatusCode::NOT_FOUND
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
}

#[tokio::test]
async fn meeting_in_person_transcription_failure_recovery_and_quarantined_corruption() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"invalid":"missing transcript text"}))]).await;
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
    assert_eq!(f.session_status(meeting).await, "failed");
    assert_eq!(chunk_count(&f, meeting).await, 1);
    let recovery = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .recovery
        .as_ref()
        .unwrap();
    let requester = MeetingActor {
        company: f.company,
        user: f.owner,
    };
    assert_eq!(
        recovery.read(requester, meeting).await.unwrap().1.as_ref(),
        CAPTURE_WAVE
    );
    let reads_before = storage.reads();
    assert!(
        recovery
            .read(
                MeetingActor {
                    company: f.company,
                    user: Uuid::new_v4()
                },
                meeting
            )
            .await
            .is_err()
    );
    assert_eq!(storage.reads(), reads_before);

    let second = seal_microphone(&f, &app).await;
    let key = storage
        .objects()
        .into_iter()
        .find(|object| {
            object
                .key
                .as_str()
                .contains(&second.session.as_uuid().to_string())
        })
        .unwrap()
        .key;
    let mut forged = CAPTURE_WAVE.to_vec();
    *forged.last_mut().unwrap() ^= 1;
    storage
        .store_object(BucketKind::Private, &key, "audio/wav", forged)
        .await
        .unwrap();
    assert!(
        media(&f, &app, &peer)
            .step(WorkerId::random())
            .await
            .unwrap()
    );
    assert_eq!(f.session_status(second).await, "failed");
    assert_eq!(
        job_state(&f, second, "transcribe_audio").await.1.as_deref(),
        Some("capture_integrity_failed")
    );
    assert!(recovery.read(requester, second).await.is_err());
    assert_eq!(peer.calls().len(), 1);
    assert_eq!(chunk_count(&f, second).await, 1);
}

#[path = "phase_three_publication_tests.rs"]
mod publication_handoff;
pub(in crate::adapters::persistence) use publication_handoff::erase_published_meeting_for_call;

async fn sealed_chunk_facts(f: &Fixture, meeting: ScopedMeeting) -> (String, serde_json::Value) {
    sqlx::query_as(
        "SELECT object.object_key,jsonb_build_object(
            'object_attempt',object.id,'object_state',object.state,'object_bytes',object.byte_len,
            'object_hash',encode(object.sha256,'hex'),
            'chunk_state',chunk.write_state,'chunk_bytes',chunk.byte_len,
            'chunk_hash',encode(chunk.sha256,'hex'),'chunk_seq',chunk.seq,
            'seal',recording.sealed_at,'capture_hash',encode(recording.capture_sha256,'hex'),
            'verified_bytes',recording.verified_bytes,'next_seq',recording.next_seq,
            'mime',recording.mime)
         FROM meeting_recordings AS recording
         JOIN meeting_audio_chunks AS chunk USING (company_id,meeting_session_id)
         JOIN meeting_objects AS object ON
            (object.company_id,object.meeting_session_id,object.id)=
            (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
         WHERE (recording.company_id,recording.meeting_session_id)=($1,$2)",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn meeting_in_person_transcription_retries_missing_sealed_private_bytes() {
    use publication_handoff::{counts, publish_binding, target, workflow};

    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"text":"Restored private audio"}))]).await;
    let storage = private_storage();
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let desk = target(&f, "missing-audio").await;
    let (engine, _, publisher) = workflow(&f, &app);
    publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
    let worker = media(&f, &app, &peer);
    let recovery = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .recovery
        .as_ref()
        .unwrap();

    for (restore, old_publications) in [(true, 0), (false, 1)] {
        let (status, recording) = app
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                json!({"title":"Room audio","target":{"access_level":0,"channel_id":desk.channel_id},
                "consent_confirmed":true, "capture":{"mode":"microphone"}}),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{recording}");
        let meeting = seal_recording_session(&f, &app, f.owner, id(&recording)).await;
        let sealed = sealed_chunk_facts(&f, meeting).await;
        assert_eq!(sealed.1["chunk_state"], "verified");
        assert_eq!(sealed.1["object_state"], "verified");
        assert!(!sealed.1["capture_hash"].is_null());
        assert!(!sealed.1["seal"].is_null());
        let withheld = storage
            .objects()
            .into_iter()
            .find(|object| object.key.as_str() == sealed.0)
            .unwrap();
        assert_eq!(withheld.bucket, BucketKind::Private);
        assert_eq!(withheld.bytes, CAPTURE_WAVE);
        storage
            .delete_object(BucketKind::Private, &withheld.key)
            .await
            .unwrap();
        assert!(
            !storage
                .objects()
                .iter()
                .any(|object| object.key == withheld.key)
        );

        let last_attempt = if restore { 1 } else { 6 };
        for attempt in 1..=last_attempt {
            let before = storage.reads();
            assert!(worker.step(WorkerId::random()).await.unwrap());
            assert_eq!(storage.reads(), before + 1);
            assert_eq!(peer.calls().len(), old_publications as usize);
            assert_eq!(sealed_chunk_facts(&f, meeting).await, sealed);
            let failed = !restore && attempt == last_attempt;
            let state = job_state(&f, meeting, "transcribe_audio").await;
            assert_eq!(state.0, if failed { "failed" } else { "pending" });
            assert_eq!(state.1.as_deref(), Some("media_retry"));
            let (attempts, deferred): (i32, bool) = sqlx::query_as(
                "SELECT attempts,available_at>clock_timestamp() FROM meeting_jobs
                 WHERE (company_id,meeting_session_id,action)=($1,$2,'transcribe_audio')",
            )
            .bind(meeting.company.as_uuid())
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(attempts, attempt);
            assert_eq!(deferred, !failed);
            assert!(!worker.step(WorkerId::random()).await.unwrap());
            assert_eq!(storage.reads(), before + 1);
            if attempt < last_attempt {
                make_job_due(&f, meeting, "transcribe_audio").await;
            }
        }
        let outputs = || async {
            sqlx::query_as::<_, (i64, i64, i64)>(
                "SELECT
                   (SELECT count(*) FROM meeting_stt_attempts WHERE
                       (company_id,meeting_session_id)=($1,$2)),
                   (SELECT count(*) FROM meeting_manifests WHERE
                       (company_id,meeting_session_id,export_state)=($1,$2,'committed')),
                   (SELECT count(*) FROM meeting_jobs WHERE
                       (company_id,meeting_session_id,action)=($1,$2,'publish'))",
            )
            .bind(meeting.company.as_uuid())
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap()
        };
        assert_eq!(outputs().await, (0, 0, 0));
        assert!(current_exports(&f, meeting).await.is_empty());
        assert_eq!(counts(&f, meeting).await, (0, 0, old_publications));
        assert!(!publisher.step().await.unwrap());

        if restore {
            storage
                .store_object(
                    withheld.bucket,
                    &withheld.key,
                    &withheld.content_type,
                    withheld.bytes,
                )
                .await
                .unwrap();
            make_job_due(&f, meeting, "transcribe_audio").await;
            assert!(worker.step(WorkerId::random()).await.unwrap());
            assert_eq!(peer.calls().len(), 1);
            assert_eq!(outputs().await, (1, 1, 1));
            assert_eq!(current_exports(&f, meeting).await.len(), 2);
            assert!(publisher.step().await.unwrap());
            assert_eq!(counts(&f, meeting).await, (1, 1, 1));
            assert!(!worker.step(WorkerId::random()).await.unwrap());
            assert!(!publisher.step().await.unwrap());
            assert_eq!(outputs().await, (1, 1, 1));
        } else {
            assert_eq!(f.session_status(meeting).await, "failed");
            let before = storage.reads();
            let actor = MeetingActor {
                company: f.company,
                user: f.owner,
            };
            assert!(matches!(
                recovery.read(actor, meeting).await,
                Err(AppError::NotFound(message)) if message == "Verified meeting audio is unavailable."
            ));
            assert_eq!(storage.reads(), before + 1);
            assert_eq!(sealed_chunk_facts(&f, meeting).await, sealed);
            assert_eq!(outputs().await, (0, 0, 0));
            assert_eq!(counts(&f, meeting).await, (0, 0, 1));
        }
    }
}

fn delayed_transcript() -> (Response, Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let signals = (entered.clone(), release.clone());
    let body = Body::from_stream(futures::stream::once(async move {
        signals.0.notify_one();
        signals.1.notified().await;
        Ok::<_, Infallible>(bytes::Bytes::from_static(
            b"{\"text\":\"Stale provider response\"}",
        ))
    }));
    let response = Response::builder()
        .status(200)
        .header("content-type", "application/json")
        .body(body)
        .unwrap();
    (response, entered, release)
}

#[tokio::test]
async fn meeting_in_person_transcription_late_stt_after_lease_loss_and_deletion_cannot_publish() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let (held, entered, release) = delayed_transcript();
    let (deleted, entered_deleted, release_deleted) = delayed_transcript();
    let peer = Server::start([
        held,
        response(
            200,
            json!({"text":"Winning provider response","language":"en"}),
        ),
        deleted,
    ])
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
    use publication_handoff::{counts, publish_binding, target, workflow};
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    let desk = target(&f, "winning-stt").await;
    let (engine, _, publisher) = workflow(&f, &app);
    publish_binding(&f, &engine, desk.channel_id.unwrap()).await;
    let (status, recording) = app
        .json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            json!({"title":"Room audio","target":{"access_level":0,"channel_id":desk.channel_id},
            "consent_confirmed":true, "capture":{"mode":"microphone"}}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{recording}");
    let meeting = seal_recording_session(&f, &app, f.owner, id(&recording)).await;
    let worker = media(&f, &app, &peer);
    let stale = tokio::spawn(async move { worker.step(WorkerId::random()).await.unwrap() });
    tokio::time::timeout(std::time::Duration::from_secs(8), entered.notified())
        .await
        .unwrap();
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
    assert_eq!(f.session_status(meeting).await, "completed");
    let outcomes = || {
        sqlx::query_scalar::<_, String>(
            "SELECT outcome FROM meeting_stt_attempts
            WHERE (company_id,meeting_session_id)=($1,$2) ORDER BY outcome",
        )
        .bind(f.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .fetch_all(f.pool())
    };
    assert_eq!(outcomes().await.unwrap(), ["observed", "unknown"]);
    assert!(publisher.step().await.unwrap());
    assert_eq!(counts(&f, meeting).await, (1, 1, 1));
    release.notify_one();
    assert!(stale.await.unwrap());
    // The superseded response closes the provider attempt without changing the winning exports.
    assert_eq!(outcomes().await.unwrap(), ["observed", "observed"]);
    assert_eq!(current_exports(&f, meeting).await, committed);
    assert!(!publisher.step().await.unwrap());
    assert_eq!(counts(&f, meeting).await, (1, 1, 1));
    let manifests: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_manifests
        WHERE (company_id,meeting_session_id,export_state)=($1,$2,'committed')",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(manifests, 1);
    let json_file = storage
        .objects()
        .into_iter()
        .find(|object| object.content_type == "application/json")
        .unwrap();
    assert!(
        std::str::from_utf8(&json_file.bytes)
            .unwrap()
            .contains("Winning provider response")
    );

    let erased = seal_microphone(&f, &app).await;
    let worker = media(&f, &app, &peer);
    let sending = tokio::spawn(async move { worker.step(WorkerId::random()).await.unwrap() });
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        entered_deleted.notified(),
    )
    .await
    .unwrap();
    let mut deletion = f.pool().begin().await.unwrap();
    let generation =
        fence_meeting_deletion_on(&mut deletion, erased, MeetingAuditActor::User(f.owner))
            .await
            .unwrap();
    assert_eq!(generation, 2);
    deletion.commit().await.unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(8), sending)
            .await
            .expect("heartbeat cancels a held STT request")
            .unwrap()
    );
    release_deleted.notify_one();
    assert!(current_exports(&f, erased).await.is_empty());
    assert_eq!(f.jobs(erased, "publish").await, 0);
    assert_eq!(
        job_state(&f, erased, "transcribe_audio").await.0,
        "cancelled"
    );
    let provider_state: String = sqlx::query_scalar(
        "SELECT outcome FROM meeting_stt_attempts
        WHERE (company_id,meeting_session_id,generation)=($1,$2,1)",
    )
    .bind(f.company.as_uuid())
    .bind(erased.session.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(provider_state, "unknown");
    assert_eq!(peer.calls().len(), 3);
}

#[tokio::test]
async fn meeting_in_person_transcription_retry_exhaustion_and_current_retention_deadline() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer =
        Server::start((0..6).map(|_| response(503, json!({"message":"temporarily unavailable"}))))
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
    let worker = media(&f, &app, &peer);
    for attempt in 1..=6 {
        assert!(worker.step(WorkerId::random()).await.unwrap());
        assert_eq!(peer.calls().len(), attempt);
        assert!(current_exports(&f, meeting).await.is_empty());
        assert_eq!(
            f.session_status(meeting).await,
            if attempt < 6 {
                "transcribing"
            } else {
                "failed"
            }
        );
        assert!(!worker.step(WorkerId::random()).await.unwrap());
        make_job_due(&f, meeting, "transcribe_audio").await;
    }
    assert_eq!(chunk_count(&f, meeting).await, 1);
    assert!(!app.recording_step().await);
    let recovery = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .recovery
        .as_ref()
        .unwrap();
    let requester = MeetingActor {
        company: f.company,
        user: f.owner,
    };
    assert_eq!(
        recovery.read(requester, meeting).await.unwrap().1.as_ref(),
        CAPTURE_WAVE
    );
    let cleanup: Uuid = sqlx::query_scalar("UPDATE meeting_jobs SET state='failed',attempts=16,
        failure_code='cleanup_retry_exhausted' WHERE (company_id,meeting_session_id,action)=($1,$2,'purge_objects') RETURNING id")
        .bind(f.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert!(
        f.store
            .redrive_meeting_cleanup(f.company, meeting.session, cleanup)
            .await
            .is_err()
    );
    assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "failed");
    sqlx::query(
        "UPDATE meeting_sessions SET terminal_at=clock_timestamp()-interval '2 days'
        WHERE (company_id,id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    sqlx::query(
        "UPDATE company_meeting_settings SET transcript_retention_days=1 WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let reads_before = storage.reads();
    assert!(recovery.read(requester, meeting).await.is_err());
    assert_eq!(storage.reads(), reads_before);
    f.store
        .redrive_meeting_cleanup(f.company, meeting.session, cleanup)
        .await
        .unwrap();
    assert!(app.recording_step().await);
    assert_eq!(chunk_count(&f, meeting).await, 0);
    assert!(storage.objects().is_empty());
    assert_eq!(job_state(&f, meeting, "purge_objects").await.0, "done");
}

#[tokio::test]
async fn meeting_transcript_store_rechecks_current_retrieval_policy_after_readiness() {
    for unavailable in [false, true] {
        let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
        let deleted = Response::builder().status(204).body(Body::empty()).unwrap();
        let replies = if unavailable {
            vec![response_transcript("Authorized transcription"), deleted]
        } else {
            vec![deleted]
        };
        let peer = Server::start(replies).await;
        let (meeting, handle) = remote_ready(&f, &peer).await;
        let policy = Arc::new(Policy(AtomicU8::new(if unavailable { 2 } else { 1 })));
        let app =
            MeetingHttp::build(&f, &peer, policy.clone(), Some(private_storage()), None).await;
        let worker = media_for_remote(&f, &app);
        assert!(worker.step(WorkerId::random()).await.unwrap());
        assert!(peer.calls().is_empty());
        assert!(current_exports(&f, meeting).await.is_empty());
        if unavailable {
            assert_eq!(
                job_state(&f, meeting, "retrieve_transcript").await.0,
                "pending"
            );
            assert_eq!(f.jobs(meeting, "purge_provider").await, 0);
            policy.0.store(0, Ordering::SeqCst);
            make_job_due(&f, meeting, "retrieve_transcript").await;
            assert!(worker.step(WorkerId::random()).await.unwrap());
            assert_eq!(f.session_status(meeting).await, "completed");
            assert_eq!(peer.calls().len(), 1);
        } else {
            assert_eq!(f.session_status(meeting).await, "cancelled");
        }
        let purge = composed_worker(&f, &peer, policy.clone());
        make_job_due(&f, meeting, "purge_provider").await;
        assert!(purge.step().await.unwrap());
        assert_eq!(job_state(&f, meeting, "purge_provider").await.0, "done");
        assert_eq!(
            peer.calls().last().unwrap(),
            &(
                "DELETE".into(),
                format!("/v1/sessions/{}/media", handle.as_uuid())
            )
        );
    }
}

#[tokio::test]
async fn meeting_in_person_transcription_file_duration_and_destination_remain_sealed() {
    for end in [1.201, 1.202] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let peer = Server::start([
            response(200,json!({"version":1,"verifies_duration":true})),
            response(200,json!({"version":1,"duration_ms":1201,"sha256":format!("{:x}",Sha256::digest(CAPTURE_WAVE))})),
            response(200,json!({"text":"Timed read","language":"en","segments":[
                {"start":0.0,"end":end,"text":"Timed read"}
            ]})),
        ]).await;
        let wrong = Server::start([]).await;
        let storage = private_storage();
        let app = MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(storage.clone()),
            Some(scripted_inspection(&peer)),
        )
        .await;
        let (status, response) = app
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                file_body(CAPTURE_WAVE.len()),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{response}");
        let session = id(&response);
        assert_eq!(
            app.upload_chunk(f.owner, session, 0, Body::from(CAPTURE_WAVE))
                .await,
            StatusCode::OK
        );
        assert_eq!(
            app.json(
                f.owner,
                "POST",
                &format!("/{session}/finish"),
                None,
                json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()})
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
        assert!(app.recording_step().await);
        let meeting = scoped(&f, session);
        assert_eq!(f.session_status(meeting).await, "transcribing");
        let before = storage.reads();
        assert!(
            media(&f, &app, &wrong)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        assert_eq!(storage.reads(), before);
        assert!(wrong.calls().is_empty());
        let pins: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM meeting_transcription_pins
            WHERE (company_id,meeting_session_id)=($1,$2)",
        )
        .bind(f.company.as_uuid())
        .bind(session)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(pins, 0);

        make_job_due(&f, meeting, "transcribe_audio").await;
        assert!(
            media(&f, &app, &peer)
                .step(WorkerId::random())
                .await
                .unwrap()
        );
        assert_eq!(peer.calls().len(), 3);
        if end > 1.201 {
            assert_eq!(f.session_status(meeting).await, "failed");
            assert!(current_exports(&f, meeting).await.is_empty());
            assert_eq!(chunk_count(&f, meeting).await, 1);
        } else {
            assert_eq!(f.session_status(meeting).await, "completed");
            assert_eq!(current_exports(&f, meeting).await.len(), 2);
            let audio = storage
                .objects()
                .into_iter()
                .find(|object| object.content_type == "application/json")
                .unwrap();
            let canonical: serde_json::Value = serde_json::from_slice(&audio.bytes).unwrap();
            assert_eq!(canonical["duration_seconds"], 2);
            assert_eq!(canonical["segments"][0]["end_ms"], 1201);
            assert!(canonical["started_at"].is_null());
            assert!(canonical["ended_at"].is_null());
        }
    }
}

#[tokio::test]
async fn meeting_in_person_transcription_busy_company_and_expired_page_leave_healthy_lane() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"text":"Other tenant has progressed"}))]).await;
    let storage = private_storage();
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
    let first = seal_microphone(&f, &app).await;
    let claim = f
        .store
        .claim_media(WorkerId::random(), &mut None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.meeting, first);
    let queued = seal_microphone(&f, &app).await;
    assert!(
        f.store
            .claim_media(WorkerId::random(), &mut None)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(job_state(&f, queued, "transcribe_audio").await.0, "pending");

    let mut poison = Vec::new();
    for _ in 0..4 {
        poison.push(seal_microphone(&f, &app).await.session.as_uuid());
    }
    sqlx::query(
        "UPDATE meeting_jobs SET attempts=6 WHERE (company_id,action)=($1,'transcribe_audio')
        AND meeting_session_id=ANY($2)",
    )
    .bind(f.company.as_uuid())
    .bind(&poison)
    .execute(f.pool())
    .await
    .unwrap();

    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    sqlx::query("UPDATE company_meeting_settings SET enabled=true,in_person_enabled=true WHERE company_id=$1")
        .bind(other.as_uuid()).execute(f.pool()).await.unwrap();
    let mut other_app = MeetingHttp::build(&f, &peer, policy, Some(storage), None).await;
    other_app.company = other;
    let other_session = other_app.start_microphone(f.owner).await;
    assert_eq!(
        other_app
            .upload_chunk(f.owner, other_session, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    assert_eq!(
        other_app
            .json(
                f.owner,
                "POST",
                &format!("/{other_session}/finish"),
                None,
                json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()})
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
                session: MeetingSessionId::new(other_session)
            }
        )
        .await
        .len(),
        2
    );
    assert_eq!(f.session_status(first).await, "transcribing");
    assert_eq!(f.session_status(queued).await, "transcribing");
    assert_eq!(peer.calls().len(), 1);
    let settled: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_jobs
        WHERE (company_id,action,state,failure_code)=($1,'transcribe_audio','failed','media_retry_exhausted')
          AND meeting_session_id=ANY($2)")
        .bind(f.company.as_uuid()).bind(&poison).fetch_one(f.pool()).await.unwrap();
    assert_eq!(settled, 1);
    assert!(f.store.renew_media(claim).await.unwrap());

    let idle = app.start_microphone(f.owner).await;
    sqlx::query(
        "UPDATE meeting_recordings SET started_at=clock_timestamp()-interval '6 minutes'
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(idle)
    .execute(f.pool())
    .await
    .unwrap();
    assert!(app.recording_step().await);
    assert_eq!(f.session_status(scoped(&f, idle)).await, "cancelled");
    assert!(!capture_reserved(&f, scoped(&f, idle)).await);
}

#[path = "phase_three_recording_worker_tests.rs"]
mod recording_worker;

#[path = "phase_four_tests.rs"]
mod governance;

#[tokio::test]
async fn meeting_journey_native_delete_contends_with_active_stt_in_both_orders() {
    use crate::adapters::persistence::test_support::wait_until_blocked_by;

    for delete_first in [true, false] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        let (response, entered, resume) = delayed_transcript();
        let peer = Server::start([response]).await;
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
        let sibling = reserve_retained_sibling(&f, &app).await;
        let worker = media(&f, &app, &peer);
        let path = format!("/{}", meeting.session.as_uuid());
        let deleting = || app.json(f.owner, "DELETE", &path, None, json!({}));
        let (worked, receipt) = tokio::time::timeout(std::time::Duration::from_secs(12), async {
            if delete_first {
                tokio::join!(worker.step(WorkerId::random()), async {
                    entered.notified().await;
                    let receipt = deleting().await;
                    assert_eq!(receipt.0, StatusCode::ACCEPTED, "{}", receipt.1);
                    assert_eq!(
                        meeting_detail_status(&f, &app, meeting).await,
                        StatusCode::NOT_FOUND
                    );
                    resume.notify_one();
                    receipt
                })
            } else {
                let mut barrier = f.pool().begin().await.unwrap();
                sqlx::query("LOCK TABLE meeting_manifest_entries IN SHARE MODE")
                    .execute(&mut *barrier)
                    .await
                    .unwrap();
                let blocker = sqlx::query_scalar("SELECT pg_backend_pid()")
                    .fetch_one(&mut *barrier)
                    .await
                    .unwrap();
                let (worked, receipt, ()) = tokio::join!(
                    worker.step(WorkerId::random()),
                    async {
                        entered.notified().await;
                        resume.notify_one();
                        wait_until_blocked_by(f.pool(), blocker).await;
                        deleting().await
                    },
                    async {
                        let committing = wait_until_blocked_by(f.pool(), blocker).await;
                        wait_until_blocked_by(f.pool(), committing).await;
                        barrier.commit().await.unwrap();
                    }
                );
                (worked, receipt)
            }
        })
        .await
        .unwrap();
        assert!(worked.unwrap());
        assert_eq!(receipt.0, StatusCode::ACCEPTED, "{}", receipt.1);
        assert_eq!(
            job_state(&f, meeting, "transcribe_audio").await.0,
            if delete_first { "cancelled" } else { "done" }
        );
        assert_eq!(
            current_exports(&f, meeting).await.len(),
            if delete_first { 0 } else { 2 }
        );
        assert_eq!(f.jobs(meeting, "publish").await, 0);
        assert_eq!(
            peer.calls(),
            [("POST".into(), "/audio/transcriptions".into())]
        );
        finish_native_erasure(&f, &app, &storage, meeting, &receipt.1, sibling).await;
    }
}

async fn reserve_retained_sibling(f: &Fixture, app: &MeetingHttp) -> ScopedMeeting {
    let sibling = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, sibling, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    scoped(f, sibling)
}

async fn meeting_detail_status(
    f: &Fixture,
    app: &MeetingHttp,
    meeting: ScopedMeeting,
) -> StatusCode {
    governance::ui(
        app,
        f.owner,
        &format!(
            "/ui/meetings/{}?company_id={}",
            meeting.session.as_uuid(),
            meeting.company.as_uuid()
        ),
    )
    .await
    .status()
}

async fn finish_native_erasure(
    f: &Fixture,
    app: &MeetingHttp,
    storage: &FakeStorage,
    meeting: ScopedMeeting,
    receipt: &serde_json::Value,
    sibling: ScopedMeeting,
) {
    use crate::application::meetings::deletion::MeetingErasureWorker;

    assert_eq!(
        meeting_detail_status(f, app, meeting).await,
        StatusCode::NOT_FOUND
    );
    let id = meeting.session.as_uuid();
    let original = &app.services.runtime.as_ref().unwrap().erasure;
    let restarted = MeetingErasureWorker {
        store: original.store.clone(),
        storage: original.storage.clone(),
        memory: original.memory.clone(),
        owner: WorkerId::random(),
    };
    assert!(restarted.step().await.unwrap());
    let (status, replay) = app
        .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay["id"], receipt["id"]);
    assert_eq!(replay["status"], "deleted");
    let (events, outstanding): (i64, i64) = sqlx::query_as("SELECT
        (SELECT count(*) FROM meeting_audit WHERE (company_id,meeting_session_id,action)=($1,$2,'meeting.deleted')),
        (SELECT count(*) FROM meeting_objects WHERE (company_id,meeting_session_id)=($1,$2)
            AND (state<>'purged' OR encrypted_upload_session IS NOT NULL))")
        .bind(f.company.as_uuid()).bind(id).fetch_one(f.pool()).await.unwrap();
    assert_eq!((events, outstanding), (1, 0));
    assert_eq!(f.session_status(sibling).await, "recording");
    assert_eq!(chunk_count(f, sibling).await, 1);
    let surviving = storage.objects();
    assert_eq!(surviving.len(), 1);
    assert_eq!(surviving[0].bytes.as_slice(), CAPTURE_WAVE);
}

#[path = "phase_five_cleanup_tests.rs"]
mod retained_cleanup;
