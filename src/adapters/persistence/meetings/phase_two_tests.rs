use std::convert::Infallible;

use axum::{body::to_bytes, middleware, response::Response};
use sha2::Digest;
use tokio_stream::StreamExt;
use url::Url;

use crate::{
    adapters::{
        http::{auth, routes::meetings, session::SessionAuthority},
        integrations::oauth_engine::OAuthHttpClient,
        mcp::{HttpMcpClient, policy::EndpointPolicy},
        meetings::stt::{SttConfig, TranscriptionEndpointDriver},
        storage::test_support::FakeStorage,
    },
    application::meetings::{
        MeetingServices,
        dispatch::{MeetingDispatchWorker, MeetingReadiness},
        in_person::{AudioInspection, CHUNK_BYTES},
    },
    infra::{
        config::{AppConfig, IntegrationOAuthConfig},
        integrations::services_with_scripted_oauth,
        setup::{compose_meeting_runtime, compose_meeting_services},
    },
};

use super::*;

#[derive(Clone)]
pub(super) struct MeetingHttp {
    router: axum::Router,
    sessions: Arc<SessionAuthority>,
    config: Arc<AppConfig>,
    services: Arc<MeetingServices>,
    pub(super) company: CompanyId,
}

impl MeetingHttp {
    async fn build(
        fixture: &Fixture,
        provider: &Server,
        policy: Arc<dyn MeetingEgressPolicy>,
        storage: Option<Arc<FakeStorage>>,
        inspection: Option<Arc<dyn AudioInspection>>,
    ) -> Self {
        Self::build_with_stt(
            fixture,
            provider,
            policy,
            storage,
            inspection,
            Some(scripted_stt()),
        )
        .await
    }

    async fn build_with_stt(
        fixture: &Fixture,
        provider: &Server,
        policy: Arc<dyn MeetingEgressPolicy>,
        storage: Option<Arc<FakeStorage>>,
        inspection: Option<Arc<dyn AudioInspection>>,
        stt: Option<SttConfig>,
    ) -> Self {
        let config = Arc::new(AppConfig::for_test());
        let origins = EndpointPolicy::new([]).unwrap();
        let integrations = services_with_scripted_oauth(
            &fixture.store,
            &config,
            &IntegrationOAuthConfig::default(),
            Arc::new(OAuthHttpClient::scripted(
                format!("{}/token", provider.base),
                None,
            )),
            Arc::new(HttpMcpClient::new(origins)),
        )
        .unwrap();
        let mut services = compose_meeting_services(
            Arc::new(MeetingDrivers {
                managed: ManagedMeetingApiDriver::scripted(&provider.base, &provider.base),
                self_hosted: Some(SelfHostedCaptureDriver::scripted(&provider.base)),
            }),
            storage.map(|value| value as _),
            stt,
            policy,
        )
        .unwrap();
        let runtime = compose_meeting_runtime(
            fixture.store.as_ref().clone(),
            &services,
            integrations.gateway,
            Url::parse("https://openbot.example.test/").unwrap(),
            MeetingReadiness {
                managed_provider: true,
                self_hosted_provider: true,
                remote_consumer: true,
                recording_consumer: true,
                file_inspection: inspection.is_some(),
                memory_provisioner: None,
            },
            inspection,
        );
        Arc::get_mut(&mut services).unwrap().runtime = Some(runtime);
        Self::with_services(fixture.company, config, services)
    }

    pub(super) fn with_services(
        company: CompanyId,
        config: Arc<AppConfig>,
        services: Arc<MeetingServices>,
    ) -> Self {
        let sessions = Arc::new(SessionAuthority::for_test(&config));
        let router = meetings::router()
            .route_layer(middleware::from_fn_with_state(
                sessions.clone(),
                auth::require_auth,
            ))
            .layer(middleware::from_fn_with_state(
                config.clone(),
                crate::adapters::http::security::browser_security,
            ))
            .with_state(services.clone());
        Self {
            router,
            sessions,
            config,
            services,
            company,
        }
    }

    fn worker(&self) -> &Arc<MeetingDispatchWorker> {
        &self.services.runtime.as_ref().unwrap().dispatch
    }

    async fn raw(
        &self,
        user: Uuid,
        method: &str,
        suffix: &str,
        key: Option<Uuid>,
        body: Body,
    ) -> Response {
        self.raw_headers(user, method, suffix, key, body, &[]).await
    }

    async fn raw_headers(
        &self,
        user: Uuid,
        method: &str,
        suffix: &str,
        key: Option<Uuid>,
        body: Body,
        headers: &[(&'static str, String)],
    ) -> Response {
        let path = format!("/api/companies/{}/meetings{suffix}", self.company.as_uuid());
        let cookie = self.sessions.cookie_for_test(user).await;
        let origin = self.config.public_base_url();
        let host = Url::parse(&origin).unwrap();
        let authority = host.host_str().unwrap();
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", authority)
            .header("origin", origin)
            .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
            .header("content-type", "application/json");
        if let Some(key) = key {
            request = request.header("idempotency-key", key.to_string());
        }
        for (name, value) in headers {
            request
                .headers_mut()
                .unwrap()
                .insert(*name, value.parse().unwrap());
        }
        self.router
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    pub(super) async fn json(
        &self,
        user: Uuid,
        method: &str,
        suffix: &str,
        key: Option<Uuid>,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let response = self
            .raw(user, method, suffix, key, Body::from(body.to_string()))
            .await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 16 * 1024).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned())
            }),
        )
    }
}

fn remote_body(consent: bool) -> serde_json::Value {
    json!({
        "title":"Audit fixture","target":{"access_level":0},
        "consent_confirmed":consent,"join_url":"https://zoom.us/j/987?pwd=unique-canary-p02"
    })
}

fn id(value: &serde_json::Value) -> Uuid {
    value["id"].as_str().unwrap().parse().unwrap()
}

fn scoped(fixture: &Fixture, session: Uuid) -> ScopedMeeting {
    ScopedMeeting {
        company: fixture.company,
        session: MeetingSessionId::new(session),
    }
}

#[tokio::test]
async fn meeting_manual_dispatch_http_competing_claimants_and_definitive_noncreation() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET max_concurrent_meetings=1 WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let provider = Server::start([response(507, json!({"code":"out_of_adhoc"}))]).await;
    let app = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        None,
        None,
    )
    .await;
    let key = Uuid::new_v4();
    let other_key = Uuid::new_v4();
    assert_eq!(
        app.json(f.owner, "POST", "", Some(key), remote_body(false))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let ((a, first), (b, second)) = tokio::join!(
        app.json(f.owner, "POST", "", Some(key), remote_body(true)),
        app.json(f.owner, "POST", "", Some(other_key), remote_body(true)),
    );
    let (key, chosen) = match (a, b) {
        (StatusCode::ACCEPTED, StatusCode::CONFLICT) => (key, first),
        (StatusCode::CONFLICT, StatusCode::ACCEPTED) => (other_key, second),
        other => panic!("unexpected capacity result: {other:?}"),
    };
    let meeting = scoped(&f, id(&chosen));
    {
        let (status, replay) = app
            .json(f.owner, "POST", "", Some(key), remote_body(true))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert!(replay["replay"].as_bool().unwrap());
        assert_eq!(id(&replay), meeting.session.as_uuid());
    }
    let worker = app.worker();
    let other = MeetingDispatchWorker {
        store: worker.store.clone(),
        providers: worker.providers.clone(),
        policy: worker.policy.clone(),
        calendar: worker.calendar.clone(),
        owner: WorkerId::random(),
    };
    let (left, right) = tokio::join!(worker.step(), other.step());
    assert_eq!(u8::from(left.unwrap()) + u8::from(right.unwrap()), 1);
    assert_eq!(provider.calls().len(), 1);
    assert!(!capture_reserved(&f, meeting).await);
    let facts: (String, bool, Option<Uuid>) = sqlx::query_as(
        "SELECT status,provider_noncreation_at IS NOT NULL,provider_session_id FROM meeting_sessions WHERE id=$1",
    ).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!(facts, ("failed".into(), true, None));
    assert_eq!(
        job_state(&f, meeting, "dispatch").await,
        ("done".into(), Some("dispatch_rejected".into()))
    );
    assert!(!worker.step().await.unwrap());
    assert_eq!(provider.calls().len(), 1);
}

struct DenyFinalDispatch(AtomicUsize);
#[async_trait::async_trait]
impl MeetingEgressPolicy for DenyFinalDispatch {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        Ok(effect != MeetingEffect::Dispatch || self.0.fetch_add(1, Ordering::SeqCst) < 2)
    }
}

#[tokio::test]
async fn meeting_manual_dispatch_final_local_refusal_is_distinct_from_unknown_create() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let provider = Server::start([response(503, json!({"status":"unavailable"}))]).await;
    let denied = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(DenyFinalDispatch(AtomicUsize::new(0))),
        None,
        None,
    )
    .await;
    let (status, value) = denied
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{value}");
    let meeting = scoped(&f, id(&value));
    assert!(denied.worker().step().await.unwrap());
    assert!(provider.calls().is_empty());
    assert!(!capture_reserved(&f, meeting).await);
    assert_eq!(
        job_state(&f, meeting, "dispatch").await.1.as_deref(),
        Some("dispatch_not_sent")
    );

    let allowed = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        None,
        None,
    )
    .await;
    let (status, value) = allowed
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{value}");
    let meeting = scoped(&f, id(&value));
    assert!(allowed.worker().step().await.unwrap());
    assert!(capture_reserved(&f, meeting).await);
    assert_eq!(
        job_state(&f, meeting, "dispatch").await.0,
        "outcome_unknown"
    );
    let request: Uuid =
        sqlx::query_scalar("SELECT provider_request_id FROM meeting_sessions WHERE id=$1")
            .bind(meeting.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(!request.is_nil());
    assert!(!allowed.worker().step().await.unwrap());
    assert_eq!(provider.calls().len(), 1);
}

#[tokio::test]
async fn meeting_in_person_capture_http_authorizes_before_body_and_replays_verified_chunk() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    sqlx::query("UPDATE company_meeting_settings SET in_person_enabled=true WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let peer = insert_user(f.pool()).await;
    let provider = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let body = json!({"title":"Room audio","target":{"access_level":0},"consent_confirmed":true,
        "capture":{"mode":"microphone"}});
    let (status, value) = app
        .json(f.owner, "POST", "/recordings", Some(Uuid::new_v4()), body)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{value}");
    let meeting = id(&value);
    let route = format!("/{meeting}/audio/0");
    let unread = Body::from_stream(tokio_stream::once(()).map(
        |()| -> Result<bytes::Bytes, Infallible> { panic!("request body must remain unpolled") },
    ));
    assert_eq!(
        app.raw(peer, "PUT", &route, None, unread).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.raw(
            peer,
            "POST",
            &format!("/{meeting}/cancel"),
            None,
            Body::empty()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert!(storage.objects().is_empty());

    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &route,
            None,
            Body::from(vec![0; CHUNK_BYTES + 1])
        )
        .await
        .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        app.raw_headers(
            f.owner,
            "PUT",
            &route,
            None,
            unread_body(),
            &[("content-length", (CHUNK_BYTES + 1).to_string())]
        )
        .await
        .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &route,
            None,
            streamed_chunk(vec![0; CHUNK_BYTES + 1])
        )
        .await
        .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &format!("/{meeting}/audio/4096"),
            None,
            unread_body()
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &format!("/{meeting}/audio/1"),
            None,
            unread_body()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.raw(f.owner, "PUT", &route, None, Body::from("invalid audio"))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut data = vec![0; CHUNK_BYTES];
    data[..12].copy_from_slice(b"RIFF\x0c\x00\x00\x00WAVE");
    for expected in [false, true] {
        let response = app
            .raw(f.owner, "PUT", &route, None, streamed_chunk(data.clone()))
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(reply["replay"], expected);
    }
    assert_eq!(storage.objects().len(), 1);
    let (status, seal) = app
        .json(
            f.owner,
            "POST",
            &format!("/{meeting}/finish"),
            None,
            json!({"last_sequence":0,"total_bytes":data.len()}),
        )
        .await;
    assert_eq!(
        (status, seal["status"].as_str()),
        (StatusCode::ACCEPTED, Some("transcribing"))
    );
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &format!("/{meeting}/audio/1"),
            None,
            unread_body()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let meeting = scoped(&f, meeting);
    assert!(!capture_reserved(&f, meeting).await);
    assert_eq!(
        job_state(&f, meeting, "transcribe_audio").await.0,
        "pending"
    );
}

#[tokio::test]
async fn meeting_in_person_capture_file_attests_duration_and_pins_transcription_destination() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    sqlx::query("UPDATE company_meeting_settings SET in_person_enabled=true,max_meeting_duration_minutes=1 WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let audio = b"RIFF\x0c\x00\x00\x00WAVEfixture";
    let digest = format!("{:x}", Sha256::digest(audio));
    let provider = Server::start([
        response(200, json!({"version":1,"verifies_duration":true})),
        response(
            200,
            json!({"version":1,"duration_ms":60_000,"sha256":digest}),
        ),
    ])
    .await;
    let probe = Arc::new(
        TranscriptionEndpointDriver::new(SttConfig {
            base: Url::parse("https://stt.example.test/v1").unwrap(),
            api_key: SecretString::from("scripted-key"),
            model: "fixture".into(),
        })
        .unwrap()
        .with_audio_inspection(true)
        .unwrap()
        .with_scripted_endpoint(&provider.base),
    );
    let destination = probe.destination();
    let app = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(Arc::new(FakeStorage::new())),
        Some(probe),
    )
    .await;
    let key = Uuid::new_v4();
    let input = json!({
        "title":"File audio","target":{"access_level":0},"consent_confirmed":true,
        "capture":{"mode":"file","bytes":audio.len()},
    });
    let (status, value) = app
        .json(f.owner, "POST", "/recordings", Some(key), input.clone())
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{value}");
    let (status, replay) = app
        .json(f.owner, "POST", "/recordings", Some(key), input)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(replay["id"], value["id"]);
    assert_eq!(replay["replay"], true);
    assert_eq!(
        provider.calls().len(),
        1,
        "a file replay must skip remote capability lookup"
    );
    let id = id(&value);
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &format!("/{id}/audio/0"),
            None,
            Body::from(audio.as_slice())
        )
        .await
        .status(),
        StatusCode::OK
    );
    let (status, result) = app
        .json(
            f.owner,
            "POST",
            &format!("/{id}/finish"),
            None,
            json!({"last_sequence":0,"total_bytes":audio.len()}),
        )
        .await;
    assert_eq!(
        (status, result["status"].as_str()),
        (StatusCode::ACCEPTED, Some("recording"))
    );
    let awaiting: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_jobs WHERE meeting_session_id=$1 AND action='transcribe_audio'")
        .bind(id).fetch_one(f.pool()).await.unwrap();
    assert_eq!(awaiting, 0);
    assert!(
        app.services
            .runtime
            .as_ref()
            .unwrap()
            .recordings
            .step()
            .await
            .unwrap()
    );
    assert_eq!(
        provider
            .calls()
            .iter()
            .map(|(method, _)| method.as_str())
            .collect::<Vec<_>>(),
        vec!["GET", "POST"]
    );
    let facts: (Vec<u8>, i64) = sqlx::query_as(
        "SELECT stt_destination_sha256,inspected_duration_ms FROM meeting_recordings WHERE meeting_session_id=$1",
    ).bind(id).fetch_one(f.pool()).await.unwrap();
    assert_eq!(facts, (destination.to_vec(), 60_000));
    assert_eq!(f.session_status(scoped(&f, id)).await, "transcribing");
    for (mutation, constraint) in [
        (
            "UPDATE meeting_audio_chunks SET sha256=decode(repeat('00',32),'hex') WHERE meeting_session_id=$1",
            "meeting_capture_ledger_immutable",
        ),
        (
            "UPDATE meeting_audio_chunks SET seq=4 WHERE meeting_session_id=$1",
            "meeting_capture_ledger_immutable",
        ),
        (
            "UPDATE meeting_audio_chunks SET object_attempt_id=NULL WHERE meeting_session_id=$1",
            "meeting_capture_ledger_immutable",
        ),
        (
            "UPDATE meeting_objects SET byte_len=1 WHERE meeting_session_id=$1",
            "meeting_capture_ledger_immutable",
        ),
        (
            "DELETE FROM meeting_audio_chunks WHERE meeting_session_id=$1",
            "meeting_capture_ledger_immutable",
        ),
        (
            "UPDATE meeting_recordings SET verified_bytes=2 WHERE meeting_session_id=$1",
            "meeting_capture_facts_immutable",
        ),
        (
            "UPDATE meeting_recordings SET inspected_duration_ms=1 WHERE meeting_session_id=$1",
            "meeting_capture_facts_immutable",
        ),
    ] {
        let error = sqlx::query(mutation)
            .bind(id)
            .execute(f.pool())
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().constraint(),
            Some(constraint)
        );
    }
    let finish = json!({"last_sequence":0,"total_bytes":audio.len()});
    for state in ["transcribing", "failed"] {
        if state == "failed" {
            sqlx::query("UPDATE meeting_sessions SET status='failed',terminal_at=clock_timestamp(),failure_reason='fixture_failure' WHERE id=$1")
                .bind(id).execute(f.pool()).await.unwrap();
        }
        assert_eq!(f.session_status(scoped(&f, id)).await, state);
        let (status, replay) = app
            .json(
                f.owner,
                "POST",
                &format!("/{id}/finish"),
                None,
                finish.clone(),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(replay["status"], "recording");
        assert_eq!(replay["replay"], true);
    }
    assert_eq!(
        job_state(&f, scoped(&f, id), "transcribe_audio").await.0,
        "pending"
    );
}

#[tokio::test]
async fn meeting_manual_dispatch_confirmation_rotates_consumes_and_expires_encrypted_operand() {
    use crate::application::meetings::dispatch::{
        JoinCommand, MeetingActor, MeetingTarget, join_command,
    };
    use crate::entities::access_level::AccessLevel;
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let provider = Server::start([]).await;
    let app = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        None,
        None,
    )
    .await;
    let actor = MeetingActor {
        company: f.company,
        user: f.owner,
    };
    let target = MeetingTarget {
        channel_id: None,
        thread_id: None,
        access_level: AccessLevel::PUBLIC,
    };
    let runtime = app.services.runtime.as_ref().unwrap();
    let command = |key| JoinCommand {
        actor,
        target,
        key,
        join: join_command("/join-meeting https://zoom.us/j/987?pwd=pending-canary-a7")
            .unwrap()
            .unwrap(),
    };
    let key = Uuid::new_v4();
    let pending = runtime.admission.propose(command(key)).await.unwrap();
    let repeated = runtime.admission.propose(command(key)).await.unwrap();
    assert_eq!(pending.id, repeated.id);
    let load_ciphertext = || async {
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT encrypted_join_url FROM meeting_join_confirmations WHERE id=$1",
        )
        .bind(pending.id)
        .fetch_one(f.pool())
        .await
        .unwrap()
    };
    let initial = load_ciphertext().await.unwrap();
    assert!(!initial.contains("pending-canary-a7"));
    let rotation = PostgresPersistence::with_credential_cipher(f.pool().clone(), cipher(2));
    let report = rotation.rotate_credentials().await.unwrap();
    assert!(report.complete);
    assert_eq!(report.final_status.old_rows, 0);
    let changed = load_ciphertext().await.unwrap();
    assert_ne!(changed, initial);
    let rotated = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        None,
        None,
    )
    .await;
    let confirmation = format!("/confirmations/{}", pending.id);
    let rotation_during_consume =
        PostgresPersistence::with_credential_cipher(f.pool().clone(), cipher(1));
    let (a, b, rewrapped) = tokio::join!(
        rotated.json(
            f.owner,
            "POST",
            &confirmation,
            None,
            json!({"consent_confirmed":true})
        ),
        rotated.json(
            f.owner,
            "POST",
            &confirmation,
            None,
            json!({"consent_confirmed":true})
        ),
        rotation_during_consume.rotate_credentials(),
    );
    assert!(rewrapped.unwrap().complete);
    assert_eq!(a.0, StatusCode::ACCEPTED, "{}", a.1);
    assert_eq!(b.0, StatusCode::ACCEPTED, "{}", b.1);
    assert_eq!(id(&a.1), id(&b.1));
    assert_ne!(a.1["replay"], b.1["replay"]);
    assert!(!a.1.to_string().contains("pending-canary-a7"));
    assert!(load_ciphertext().await.is_none());
    let pending = runtime
        .admission
        .propose(command(Uuid::new_v4()))
        .await
        .unwrap();
    sqlx::query("UPDATE meeting_join_confirmations SET expires_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(pending.id).execute(f.pool()).await.unwrap();
    super::super::admission::expire_join_confirmations(&f.store)
        .await
        .unwrap();
    let scrubbed: bool = sqlx::query_scalar(
        "SELECT encrypted_join_url IS NULL FROM meeting_join_confirmations WHERE id=$1",
    )
    .bind(pending.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(scrubbed);
    assert!(provider.calls().is_empty());
}

#[tokio::test]
async fn meeting_manual_dispatch_stop_hides_sessions_from_posting_peer_and_admin() {
    use crate::{
        adapters::persistence::test_support::create_channel,
        application::ports::channel::ChannelWrite,
        entities::{access_level::AccessLevel, company_member::CompanyAccessRole},
        use_cases::{
            company_invite::{CompanyInviteUseCases, CreateCompanyInvite},
            user::UserPersistence,
        },
    };
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    sqlx::query("UPDATE company_meeting_settings SET in_person_enabled=true,max_concurrent_meetings=2 WHERE company_id=$1")
        .bind(f.company.as_uuid()).execute(f.pool()).await.unwrap();
    let desk = create_channel(
        &f.store,
        f.company.as_uuid(),
        ChannelWrite {
            name: "Meeting desk fixture".into(),
            slug: "meeting-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let invites = CompanyInviteUseCases::new(f.store.clone(), f.store.clone());
    let member = || async {
        let id = insert_user(f.pool()).await;
        sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
            .bind(id)
            .execute(f.pool())
            .await
            .unwrap();
        let user = UserPersistence::get_by_id(f.store.as_ref(), id)
            .await
            .unwrap()
            .unwrap();
        let invite = invites
            .create_company_invite(CreateCompanyInvite {
                actor_id: f.owner,
                company_id: f.company.as_uuid(),
                email: user.email.as_str().into(),
                role: CompanyAccessRole::Member,
                access_level: AccessLevel::PUBLIC,
            })
            .await
            .unwrap();
        invites.accept_invite(&user, invite.id).await.unwrap();
        id
    };
    let recorder = member().await;
    let posting_peer = member().await;
    let provider = Server::start([]).await;
    let app = MeetingHttp::build(
        &f,
        &provider,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(Arc::new(FakeStorage::new())),
        None,
    )
    .await;
    let target = json!({"channel_id":desk.id,"access_level":0});
    let mut request = remote_body(true);
    request["target"] = target.clone();
    let (status, remote) = app
        .json(recorder, "POST", "", Some(Uuid::new_v4()), request)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{remote}");
    let (status,recording) = app.json(recorder,"POST","/recordings",Some(Uuid::new_v4()),json!({
        "title":"Desk audio","target":target,"consent_confirmed":true,"capture":{"mode":"microphone"},
    })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{recording}");
    let remote = id(&remote);
    let recording = id(&recording);
    let audit = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM meeting_audit WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap()
    };
    let before = audit().await;
    for other in [posting_peer, f.owner] {
        assert_eq!(
            app.raw(
                other,
                "POST",
                &format!("/{remote}/leave"),
                None,
                Body::empty()
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            app.raw(
                other,
                "POST",
                &format!("/{recording}/cancel"),
                None,
                Body::empty()
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(audit().await, before);
    assert!(
        capture_reserved(&f, scoped(&f, remote)).await
            && capture_reserved(&f, scoped(&f, recording)).await
    );
    assert_eq!(
        job_state(&f, scoped(&f, remote), "dispatch").await.0,
        "pending"
    );
    assert_eq!(
        app.raw(
            recorder,
            "POST",
            &format!("/{remote}/leave"),
            None,
            Body::empty()
        )
        .await
        .status(),
        StatusCode::ACCEPTED
    );
    assert_eq!(
        app.raw(
            recorder,
            "POST",
            &format!("/{recording}/cancel"),
            None,
            Body::empty()
        )
        .await
        .status(),
        StatusCode::ACCEPTED
    );
    assert!(
        !capture_reserved(&f, scoped(&f, remote)).await
            && !capture_reserved(&f, scoped(&f, recording)).await
    );
    assert!(provider.calls().is_empty());
}

struct HoldDispatchSettlement {
    store: Arc<dyn crate::application::meetings::dispatch::MeetingDispatchStore>,
    observed: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

use crate::application::meetings::{
    calendar_sync::PrejoinProof,
    dispatch::{ArmedDispatch, DispatchClaim, DispatchOutcome, MeetingDispatchStore},
};

#[async_trait::async_trait]
impl MeetingDispatchStore for HoldDispatchSettlement {
    async fn claim_dispatch(&self, owner: WorkerId) -> AppResult<Option<DispatchClaim>> {
        self.store.claim_dispatch(owner).await
    }
    async fn claim_live(&self, claim: DispatchClaim) -> AppResult<bool> {
        self.store.claim_live(claim).await
    }
    async fn arm_dispatch(
        &self,
        claim: DispatchClaim,
        proof: Option<PrejoinProof>,
    ) -> AppResult<Option<ArmedDispatch>> {
        self.store.arm_dispatch(claim, proof).await
    }
    async fn allow_dispatch(&self, claim: DispatchClaim, armed: &ArmedDispatch) -> AppResult<bool> {
        self.store.allow_dispatch(claim, armed).await
    }
    async fn defer_dispatch(&self, claim: DispatchClaim, expired: bool) -> AppResult<()> {
        self.store.defer_dispatch(claim, expired).await
    }
    async fn observe_dispatch(
        &self,
        claim: DispatchClaim,
        armed: &ArmedDispatch,
        outcome: DispatchOutcome,
    ) -> AppResult<()> {
        assert!(matches!(outcome, DispatchOutcome::Rejected));
        self.observed.notify_one();
        self.release.notified().await;
        self.store.observe_dispatch(claim, armed, outcome).await
    }
}

#[tokio::test]
async fn meeting_manual_dispatch_observed_absence_settles_original_execution_while_closing() {
    for expire in [false, true] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        let server = Server::start([response(507, json!({"code":"out_of_adhoc"}))]).await;
        let app =
            MeetingHttp::build(&f, &server, Arc::new(Policy(AtomicU8::new(0))), None, None).await;
        let (status, value) = app
            .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{value}");
        let session = id(&value);
        let meeting = scoped(&f, session);
        let original = app.worker();
        let hold = Arc::new(HoldDispatchSettlement {
            store: original.store.clone(),
            observed: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let competing = MeetingDispatchWorker {
            store: hold.clone(),
            providers: original.providers.clone(),
            policy: original.policy.clone(),
            calendar: original.calendar.clone(),
            owner: WorkerId::random(),
        };
        let work = tokio::spawn(async move { competing.step().await });
        tokio::time::timeout(std::time::Duration::from_secs(8), hold.observed.notified())
            .await
            .unwrap();
        assert_eq!(
            app.raw(
                f.owner,
                "POST",
                &format!("/{session}/leave"),
                None,
                Body::empty()
            )
            .await
            .status(),
            StatusCode::ACCEPTED
        );
        let revision: i64 =
            sqlx::query_scalar("SELECT revision FROM company_meeting_settings WHERE company_id=$1")
                .bind(f.company.as_uuid())
                .fetch_one(f.pool())
                .await
                .unwrap();
        let (status,settings) = app.json(f.owner,"PUT","/settings",None,json!({
            "expected_revision":revision,"enabled":false,"remote_enabled":false,"in_person_enabled":false,
            "max_concurrent_meetings":1,"max_meeting_duration_minutes":60,"default_bot_display_name":"Meeting bot",
        })).await;
        assert_eq!(status, StatusCode::OK, "{settings}");
        if expire {
            sqlx::query(
                "UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second'
                WHERE meeting_session_id=$1 AND action='dispatch'",
            )
            .bind(session)
            .execute(f.pool())
            .await
            .unwrap();
        }
        hold.release.notify_one();
        assert!(work.await.unwrap().unwrap());
        let absent: bool = sqlx::query_scalar(
            "SELECT provider_noncreation_at IS NOT NULL FROM meeting_sessions WHERE id=$1",
        )
        .bind(session)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(absent, !expire);
        assert_eq!(capture_reserved(&f, meeting).await, expire);
        if !expire {
            assert_eq!(job_state(&f, meeting, "dispatch").await.0, "done");
            for action in ["leave_provider", "purge_provider", "poll_provider"] {
                assert_eq!(job_state(&f, meeting, action).await.0, "cancelled");
            }
        }
        assert_eq!(server.calls().len(), 1);
    }
}

fn unread_body() -> Body {
    Body::from_stream(
        tokio_stream::once(()).map(|()| -> Result<bytes::Bytes, Infallible> {
            panic!("the denied body must remain unpolled")
        }),
    )
}

fn streamed_chunk(bytes: Vec<u8>) -> Body {
    let (a, b) = bytes.split_at(bytes.len() / 2);
    Body::from_stream(tokio_stream::iter([
        Ok::<_, Infallible>(bytes::Bytes::copy_from_slice(a)),
        Ok(bytes::Bytes::copy_from_slice(b)),
    ]))
}

fn microphone_body(consent: bool) -> serde_json::Value {
    json!({"title":"Room audio","target":{"access_level":0},"consent_confirmed":consent,
        "capture":{"mode":"microphone"}})
}

impl MeetingHttp {
    async fn start_microphone(&self, user: Uuid) -> Uuid {
        let (status, value) = self
            .json(
                user,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                microphone_body(true),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{value}");
        id(&value)
    }

    async fn cancel_capture(&self, user: Uuid, meeting: Uuid) {
        assert_eq!(
            self.raw(
                user,
                "POST",
                &format!("/{meeting}/cancel"),
                None,
                Body::empty()
            )
            .await
            .status(),
            StatusCode::ACCEPTED
        );
    }

    async fn recording_step(&self) -> bool {
        self.services
            .runtime
            .as_ref()
            .unwrap()
            .recordings
            .step()
            .await
            .unwrap()
    }
}

async fn enable_recording(f: &Fixture) {
    sqlx::query("UPDATE company_meeting_settings SET in_person_enabled=true WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
}

const CAPTURE_WAVE: &[u8] = b"RIFF\x0c\x00\x00\x00WAVEfixture";

#[tokio::test]
async fn meeting_in_person_capture_purge_progress_survives_more_than_sixteen_pages_and_errors() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = app.start_microphone(f.owner).await;
    for seq in 0u32..129 {
        let data = if seq == 0 {
            CAPTURE_WAVE.to_vec()
        } else {
            seq.to_le_bytes().to_vec()
        };
        let response = app
            .raw(
                f.owner,
                "PUT",
                &format!("/{meeting}/audio/{seq}"),
                None,
                Body::from(data),
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK, "chunk {seq}");
    }
    assert_eq!(storage.objects().len(), 129);
    app.cancel_capture(f.owner, meeting).await;
    storage.fail_next_delete();
    assert!(app.recording_step().await);
    assert_eq!(storage.objects().len(), 122);
    let mut claims = 1;
    while app.recording_step().await {
        claims += 1;
        assert!(claims <= 18);
        if claims == 10 {
            storage.fail_next_delete();
        }
    }
    assert!(claims > 16);
    assert!(storage.objects().is_empty());
    assert_eq!(
        job_state(&f, scoped(&f, meeting), "purge_objects").await,
        ("done".into(), None)
    );
    let remaining: (i64, i64) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM meeting_objects WHERE meeting_session_id=$1 AND state<>'purged'),
        (SELECT count(*) FROM meeting_audio_chunks WHERE meeting_session_id=$1)",
    )
    .bind(meeting)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(remaining, (0, 0));
}

#[tokio::test]
async fn meeting_in_person_capture_writer_fence_repairs_lost_ack_and_blocks_late_write() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = Arc::new(
        MeetingHttp::build(
            &f,
            &peer,
            Arc::new(Policy(AtomicU8::new(0))),
            Some(storage.clone()),
            None,
        )
        .await,
    );
    let meeting = app.start_microphone(f.owner).await;
    let requester = f.owner;
    let before_install = storage.hold_next_capture_initialization();
    let rejected = tokio::spawn({
        let app = app.clone();
        async move {
            app.raw(
                requester,
                "PUT",
                &format!("/{meeting}/audio/0"),
                None,
                Body::from(CAPTURE_WAVE),
            )
            .await
            .status()
        }
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        before_install.entered.notified(),
    )
    .await
    .unwrap();
    let reserved: (String,bool) = sqlx::query_as("SELECT state,encrypted_upload_session IS NULL FROM meeting_objects WHERE meeting_session_id=$1")
        .bind(meeting).fetch_one(f.pool()).await.unwrap();
    assert_eq!(reserved, ("reserved".into(), true));
    app.cancel_capture(requester, meeting).await;
    assert!(app.recording_step().await);
    before_install.resume.notify_one();
    assert_eq!(rejected.await.unwrap(), StatusCode::NOT_FOUND);
    assert_eq!(
        job_state(&f, scoped(&f, meeting), "purge_objects").await.0,
        "done"
    );
    assert!(storage.objects().is_empty());

    let meeting = app.start_microphone(requester).await;
    let first = format!("/{meeting}/audio/0");
    storage.lose_next_capture_acknowledgement();
    let refused = app
        .raw(requester, "PUT", &first, None, Body::from(CAPTURE_WAVE))
        .await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(storage.objects().len(), 1);
    let original: (Uuid, bool, bool) = sqlx::query_as(
        "SELECT id,encrypted_upload_session IS NOT NULL,write_settled_at IS NULL
        FROM meeting_objects WHERE meeting_session_id=$1",
    )
    .bind(meeting)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((original.1, original.2), (true, true));
    let rotation = PostgresPersistence::with_credential_cipher(f.pool().clone(), cipher(2));
    let rotation = rotation.rotate_credentials().await.unwrap();
    assert!(rotation.complete);
    let rewrapped: bool = sqlx::query_scalar(
        "SELECT split_part(encrypted_upload_session,':',3)='2' FROM meeting_objects WHERE id=$1",
    )
    .bind(original.0)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(rewrapped);
    sqlx::query("UPDATE meeting_objects SET write_deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(original.0).execute(f.pool()).await.unwrap();
    let repaired = app
        .raw(requester, "PUT", &first, None, Body::from(CAPTURE_WAVE))
        .await;
    assert_eq!(repaired.status(), StatusCode::OK);
    let repaired: serde_json::Value =
        serde_json::from_slice(&to_bytes(repaired.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(repaired["replay"], true);
    let winner: (Uuid,i32,i64) = sqlx::query_as("SELECT chunk.object_attempt_id,capture.next_seq,capture.verified_bytes
        FROM meeting_audio_chunks AS chunk JOIN meeting_recordings AS capture USING(company_id,meeting_session_id)
        WHERE chunk.meeting_session_id=$1")
        .bind(meeting).fetch_one(f.pool()).await.unwrap();
    assert_ne!(winner.0, original.0);
    assert_eq!((winner.1, winner.2), (1, CAPTURE_WAVE.len() as i64));
    assert_eq!(storage.objects().len(), 1);
    assert!(app.recording_step().await);
    let recovered: bool = sqlx::query_scalar(
        "SELECT write_settled_at IS NOT NULL AND encrypted_upload_session IS NULL
        FROM meeting_objects WHERE id=$1",
    )
    .bind(original.0)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert!(recovered);
    assert_eq!(storage.objects().len(), 1);
    assert_eq!(
        job_state(&f, scoped(&f, meeting), "fence_capture_uploads")
            .await
            .0,
        "done"
    );

    let before_bytes = storage.hold_next_capture_write();
    let blocked = tokio::spawn({
        let app = app.clone();
        async move {
            app.raw(
                requester,
                "PUT",
                &format!("/{meeting}/audio/1"),
                None,
                Body::from("blocked audio"),
            )
            .await
            .status()
        }
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        before_bytes.entered.notified(),
    )
    .await
    .unwrap();
    let ambiguous: i64 = sqlx::query_scalar("SELECT count(*) FROM meeting_objects WHERE meeting_session_id=$1 AND encrypted_upload_session IS NOT NULL")
        .bind(meeting).fetch_one(f.pool()).await.unwrap();
    assert_eq!(ambiguous, 1);
    app.cancel_capture(requester, meeting).await;
    assert!(app.recording_step().await);
    before_bytes.resume.notify_one();
    assert!(matches!(
        blocked.await.unwrap(),
        StatusCode::SERVICE_UNAVAILABLE | StatusCode::NOT_FOUND
    ));
    assert!(storage.objects().is_empty());
    let purged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM meeting_objects WHERE meeting_session_id=$1
        AND state='purged' AND encrypted_upload_session IS NULL AND write_settled_at IS NOT NULL",
    )
    .bind(meeting)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(purged, 3);
    assert_eq!(
        job_state(&f, scoped(&f, meeting), "purge_objects").await.0,
        "done"
    );
}

fn settings_body(revision: i64, enabled: bool, capacity: i32) -> serde_json::Value {
    json!({"expected_revision":revision,"enabled":enabled,"remote_enabled":enabled,"in_person_enabled":enabled,
        "max_concurrent_meetings":capacity,"max_meeting_duration_minutes":60,"default_bot_display_name":"Meeting bot"})
}

async fn settings_revision(f: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT revision FROM company_meeting_settings WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn meeting_manual_dispatch_disable_reenable_fences_all_old_sources_and_provider_custody() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let handle = Uuid::new_v4();
    let owned_handle = ProviderSessionHandle::new(handle);
    let peer = Server::start([
        response(201, json!({"id":handle})),
        response(503, json!({"error":"uncertain"})),
        response(200, recall_body(owned_handle, "call_ended")),
    ])
    .await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let initial = settings_revision(&f).await;
    assert_eq!(
        app.json(
            f.owner,
            "PUT",
            "/settings",
            None,
            settings_body(initial, true, 4)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        app.json(
            f.owner,
            "PUT",
            "/settings",
            None,
            settings_body(initial, true, 4)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let start_remote = || async {
        let (status, value) = app
            .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{value}");
        scoped(&f, id(&value))
    };
    let in_call = start_remote().await;
    assert!(app.worker().step().await.unwrap());
    sqlx::query("UPDATE meeting_sessions SET status='in_call' WHERE id=$1")
        .bind(in_call.session.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let armed = start_remote().await;
    assert!(app.worker().step().await.unwrap());
    let queued = start_remote().await;
    let microphone = app.start_microphone(f.owner).await;
    let revision = settings_revision(&f).await;
    let mut different = settings_body(revision, true, 4);
    different["credentials"] = json!({"kind":"recall","api_key":"other-account-token",
        "webhook_secret":format!("whsec_{}",STANDARD.encode([17;32]))});
    let (status, value) = app
        .json(f.owner, "PUT", "/settings", None, different.clone())
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{value}");
    assert_eq!(settings_revision(&f).await, revision);
    different["credentials"]["api_key"] = json!("provider-key-fixture");
    different["credentials"]["webhook_secret"] =
        json!(format!("whsec_{}", STANDARD.encode([42; 32])));
    assert_eq!(
        app.json(f.owner, "PUT", "/settings", None, different)
            .await
            .0,
        StatusCode::OK
    );

    for enabled in [false, true] {
        let revision = settings_revision(&f).await;
        let (status, value) = app
            .json(
                f.owner,
                "PUT",
                "/settings",
                None,
                settings_body(revision, enabled, 4),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{value}");
    }
    assert_eq!(
        app.raw(
            f.owner,
            "PUT",
            &format!("/{microphone}/audio/0"),
            None,
            unread_body()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(peer.calls().len(), 2);
    for _ in 0..4 {
        app.worker().step().await.unwrap();
    }
    for meeting in [in_call, armed, queued, scoped(&f, microphone)] {
        assert_eq!(f.session_status(meeting).await, "cancelled");
    }
    assert!(capture_reserved(&f, in_call).await && capture_reserved(&f, armed).await);
    let request_id: Uuid =
        sqlx::query_scalar("SELECT provider_request_id FROM meeting_sessions WHERE id=$1")
            .bind(in_call.session.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    let callback = json!({"event":"bot.in_call_recording","data":{
        "data":{"code":"in_call_recording","updated_at":Utc::now()},
        "bot":{"id":handle,"metadata":{"openbot_request_id":request_id}}
    }})
    .to_string();
    assert_eq!(
        f.send_to(
            &f.slug,
            "wrong-account",
            callback.clone(),
            [17; 32],
            Utc::now().timestamp()
        )
        .await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.send("old-account", callback, true).await,
        StatusCode::ACCEPTED
    );

    assert!(
        !capture_reserved(&f, queued).await && !capture_reserved(&f, scoped(&f, microphone)).await
    );
    assert_eq!(peer.calls().len(), 2);
    // Schedule the confirmed account first while retaining the other uncertain obligation.
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp()+interval '60 seconds'
        WHERE state='pending' AND (meeting_session_id<>$1 OR action<>'leave_provider')",
    )
    .bind(in_call.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let reconciler = composed_worker(&f, &peer, Arc::new(Policy(AtomicU8::new(0))));
    assert!(reconciler.step().await.unwrap());
    assert!(reconciler.step().await.unwrap());
    assert!(!capture_reserved(&f, in_call).await);
    assert!(capture_reserved(&f, armed).await);
    assert!(
        peer.headers(2)
            .get("authorization")
            .is_some_and(|value| value == "Token provider-key-fixture")
    );
    make_job_due(&f, scoped(&f, microphone), "purge_objects").await;
    assert!(app.recording_step().await);
    assert!(storage.objects().is_empty());
    let new = app.start_microphone(f.owner).await;
    assert_eq!(f.session_status(scoped(&f, new)).await, "recording");
}

#[tokio::test]
async fn meeting_in_person_capture_shared_admission_and_competing_writes_respect_the_verified_cursor()
 {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let peer = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app =
        Arc::new(MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await);
    let start = || {
        app.json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(true),
        )
    };
    assert_eq!(start().await.0, StatusCode::CONFLICT);
    enable_recording(&f).await;
    assert_eq!(
        app.json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(false)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let unsupported = MeetingHttp::build(&f, &peer, policy, None, None).await;
    assert_eq!(
        unsupported
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                microphone_body(true)
            )
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (capture, bot) = tokio::join!(
        start(),
        app.json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
    );
    let meeting = match (capture.0, bot.0) {
        (StatusCode::ACCEPTED, StatusCode::CONFLICT) => id(&capture.1),
        (StatusCode::CONFLICT, StatusCode::ACCEPTED) => {
            let bot = id(&bot.1);
            assert_eq!(
                app.raw(
                    f.owner,
                    "POST",
                    &format!("/{bot}/leave"),
                    None,
                    Body::empty()
                )
                .await
                .status(),
                StatusCode::ACCEPTED
            );
            app.start_microphone(f.owner).await
        }
        other => panic!("expected one winner for the mixed last slot, got {other:?}"),
    };
    let caller = f.owner;
    let barrier = storage.hold_next_capture_write();
    let upload = |bytes: &'static [u8]| {
        let app = app.clone();
        tokio::spawn(async move {
            app.raw(
                caller,
                "PUT",
                &format!("/{meeting}/audio/0"),
                None,
                Body::from(bytes),
            )
            .await
        })
    };
    let winner = upload(CAPTURE_WAVE);
    tokio::time::timeout(
        std::time::Duration::from_secs(8),
        barrier.entered.notified(),
    )
    .await
    .unwrap();
    let same = upload(CAPTURE_WAVE);
    assert_eq!(
        upload(b"RIFF\x0c\x00\x00\x00WAVEdifferent")
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    barrier.resume.notify_one();
    assert_eq!(winner.await.unwrap().status(), StatusCode::OK);
    let same = same.await.unwrap();
    assert_eq!(same.status(), StatusCode::OK);
    let replay: serde_json::Value =
        serde_json::from_slice(&to_bytes(same.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(replay["replay"], true);
    assert_eq!(storage.objects().len(), 1);

    let finish_path = format!("/{meeting}/finish");
    let cancel_path = format!("/{meeting}/cancel");
    let (seal, cancel) = tokio::join!(
        app.json(
            caller,
            "POST",
            &finish_path,
            None,
            json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()})
        ),
        app.raw(caller, "POST", &cancel_path, None, Body::empty()),
    );
    assert_eq!(
        usize::from(seal.0 == StatusCode::ACCEPTED)
            + usize::from(cancel.status() == StatusCode::ACCEPTED),
        1
    );
    assert!(!capture_reserved(&f, scoped(&f, meeting)).await);
    if seal.0 == StatusCode::ACCEPTED {
        assert_eq!(f.session_status(scoped(&f, meeting)).await, "transcribing");
        assert_eq!(f.jobs(scoped(&f, meeting), "transcribe_audio").await, 1);
    } else {
        assert_eq!(f.session_status(scoped(&f, meeting)).await, "cancelled");
        assert!(app.recording_step().await);
        assert!(storage.objects().is_empty());
    }
    assert!(peer.calls().is_empty());
}

fn file_body(bytes: usize) -> serde_json::Value {
    json!({"title":"Room audio","target":{"access_level":0},"consent_confirmed":true,
        "capture":{"mode":"file","bytes":bytes}})
}

fn scripted_stt() -> SttConfig {
    SttConfig {
        base: Url::parse("https://stt.example.test/v1").unwrap(),
        api_key: SecretString::from("scripted-key"),
        model: "fixture".into(),
    }
}

fn scripted_inspection(peer: &Server) -> Arc<TranscriptionEndpointDriver> {
    Arc::new(
        TranscriptionEndpointDriver::new(scripted_stt())
            .unwrap()
            .with_audio_inspection(true)
            .unwrap()
            .with_scripted_endpoint(&peer.base),
    )
}

struct InspectEffects(AtomicU8);

#[async_trait::async_trait]
impl MeetingEgressPolicy for InspectEffects {
    async fn allows(&self, _: CompanyId, effect: MeetingEffect) -> AppResult<bool> {
        match (effect, self.0.load(Ordering::SeqCst)) {
            (MeetingEffect::InspectAudio, 1) => Ok(false),
            (MeetingEffect::InspectAudio, 2) => Err(AppError::ServiceUnavailable(
                "fixture policy failure".into(),
            )),
            _ => Ok(true),
        }
    }
}

#[tokio::test]
async fn meeting_in_person_capture_inspection_refusals_do_not_read_or_send_after_exhaustion() {
    for variant in [
        "lease",
        "policy",
        "policy_error",
        "digest",
        "below",
        "at",
        "above",
    ] {
        let f = Fixture::new(MeetingProviderKind::Recall).await;
        enable_recording(&f).await;
        sqlx::query("UPDATE company_meeting_settings SET max_meeting_duration_minutes=1 WHERE company_id=$1")
            .bind(f.company.as_uuid()).execute(f.pool()).await.unwrap();
        let digest = if variant == "digest" {
            "00".repeat(32)
        } else {
            format!("{:x}", Sha256::digest(CAPTURE_WAVE))
        };
        let duration_ms = match variant {
            "below" | "digest" => 59_999,
            "at" => 60_000,
            _ => 60_001,
        };
        let peer = Server::start([
            response(200, json!({"version":1,"verifies_duration":true})),
            response(
                200,
                json!({"version":1,"duration_ms":duration_ms,"sha256":digest}),
            ),
        ])
        .await;
        let storage = Arc::new(FakeStorage::new());
        let policy = Arc::new(InspectEffects(AtomicU8::new(0)));
        let app = MeetingHttp::build(
            &f,
            &peer,
            policy.clone(),
            Some(storage.clone()),
            Some(scripted_inspection(&peer)),
        )
        .await;
        let too_large = crate::application::meetings::ports::STT_AUDIO_LIMIT + 1;
        assert_eq!(
            app.json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                file_body(too_large)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        assert!(peer.calls().is_empty());
        let (status, value) = app
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                file_body(CAPTURE_WAVE.len()),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{value}");
        let meeting = id(&value);
        let route = format!("/{meeting}/audio/0");
        assert_eq!(
            app.raw(
                f.owner,
                "PUT",
                &route,
                None,
                Body::from([CAPTURE_WAVE, b"!"].concat())
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            app.raw(f.owner, "PUT", &route, None, Body::from(CAPTURE_WAVE))
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            app.json(
                f.owner,
                "POST",
                &format!("/{meeting}/finish"),
                None,
                json!({"last_sequence":0,"total_bytes":CAPTURE_WAVE.len()})
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
        if matches!(variant, "lease" | "policy" | "policy_error") {
            sqlx::query("UPDATE meeting_jobs SET state='leased',attempts=$2,lease_owner=gen_random_uuid(),
                lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()-interval '1 second'
                WHERE meeting_session_id=$1 AND action='inspect_audio'")
                .bind(meeting).bind(if variant=="lease" {16} else {15}).execute(f.pool()).await.unwrap();
        } else {
            sqlx::query("UPDATE meeting_jobs SET attempts=15 WHERE meeting_session_id=$1 AND action='inspect_audio'")
                .bind(meeting).execute(f.pool()).await.unwrap();
        }
        if variant == "policy" {
            policy.0.store(1, Ordering::SeqCst);
        }
        if variant == "policy_error" {
            policy.0.store(2, Ordering::SeqCst);
        }
        let reads_before = storage.reads();
        assert!(app.recording_step().await);
        if matches!(variant, "lease" | "policy" | "policy_error") {
            assert_eq!(peer.calls().len(), 1, "{variant}");
            assert_eq!(storage.reads(), reads_before, "{variant}");
        } else {
            assert_eq!(peer.calls().len(), 2, "{variant}");
            assert_eq!(storage.reads(), reads_before + 1, "{variant}");
        }
        let scoped = scoped(&f, meeting);
        assert!(!capture_reserved(&f, scoped).await);
        if matches!(variant, "below" | "at") {
            assert_eq!(f.session_status(scoped).await, "transcribing", "{variant}");
            assert_eq!(job_state(&f, scoped, "transcribe_audio").await.0, "pending");
            let measured: i64 = sqlx::query_scalar(
                "SELECT inspected_duration_ms FROM meeting_recordings WHERE meeting_session_id=$1",
            )
            .bind(meeting)
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(measured, duration_ms);
            assert_eq!(storage.objects().len(), 1);
        } else {
            assert_eq!(f.session_status(scoped).await, "cancelled", "{variant}");
            assert_eq!(f.jobs(scoped, "transcribe_audio").await, 0);
            assert!(app.recording_step().await);
            assert!(storage.objects().is_empty());
        }
    }
}

#[tokio::test]
async fn meeting_in_person_capture_sweep_seals_only_confirmed_mic_prefix_and_discards_incomplete_files()
 {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([response(200, json!({"version":1,"verifies_duration":true}))]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        Some(scripted_inspection(&peer)),
    )
    .await;
    for variant in ["empty", "partial", "file"] {
        let meeting = if variant == "file" {
            let (status, value) = app
                .json(
                    f.owner,
                    "POST",
                    "/recordings",
                    Some(Uuid::new_v4()),
                    file_body(CAPTURE_WAVE.len() + 1),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{value}");
            id(&value)
        } else {
            app.start_microphone(f.owner).await
        };
        if variant != "empty" {
            assert_eq!(
                app.raw(
                    f.owner,
                    "PUT",
                    &format!("/{meeting}/audio/0"),
                    None,
                    Body::from(CAPTURE_WAVE)
                )
                .await
                .status(),
                StatusCode::OK
            );
        }
        if variant == "partial" {
            storage.lose_next_capture_acknowledgement();
            assert_eq!(
                app.raw(
                    f.owner,
                    "PUT",
                    &format!("/{meeting}/audio/1"),
                    None,
                    Body::from("unconfirmed tail")
                )
                .await
                .status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
            sqlx::query("UPDATE meeting_objects SET write_deadline_at=clock_timestamp()-interval '1 second'
                WHERE id=(SELECT object_attempt_id FROM meeting_audio_chunks WHERE meeting_session_id=$1 AND seq=1)")
                .bind(meeting).execute(f.pool()).await.unwrap();
        }
        sqlx::query("UPDATE meeting_recordings SET started_at=clock_timestamp()-interval '6 minutes',
            last_verified_at=CASE WHEN last_verified_at IS NULL THEN NULL ELSE clock_timestamp()-interval '6 minutes' END
            WHERE meeting_session_id=$1").bind(meeting).execute(f.pool()).await.unwrap();
        let custody = scoped(&f, meeting);
        assert!(app.recording_step().await);
        assert!(!capture_reserved(&f, custody).await);
        let facts:(String,bool,i64)=sqlx::query_as("SELECT session.status,capture.partial,capture.verified_bytes
            FROM meeting_sessions AS session JOIN meeting_recordings AS capture ON session.id=capture.meeting_session_id
            WHERE session.id=$1").bind(meeting).fetch_one(f.pool()).await.unwrap();
        if variant == "partial" {
            assert_eq!(
                facts,
                ("transcribing".into(), true, CAPTURE_WAVE.len() as i64)
            );
            assert_eq!(f.jobs(custody, "transcribe_audio").await, 1);
            assert_eq!(
                job_state(&f, custody, "fence_capture_uploads").await.0,
                "done"
            );
            let detached:(i64,i64)=sqlx::query_as("SELECT
                (SELECT count(*) FROM meeting_audio_chunks WHERE meeting_session_id=$1),
                (SELECT count(*) FROM meeting_objects WHERE meeting_session_id=$1 AND state='reserved'
                    AND write_settled_at IS NOT NULL AND encrypted_upload_session IS NULL)").bind(meeting).fetch_one(f.pool()).await.unwrap();
            assert_eq!(detached, (1, 1));
        } else {
            assert_eq!(facts.0, "cancelled");
            assert_eq!(job_state(&f, custody, "purge_objects").await.0, "done");
            assert_eq!(f.jobs(custody, "transcribe_audio").await, 0);
        }
    }
    assert_eq!(peer.calls().len(), 1);
    assert_eq!(storage.objects().len(), 2);
}

#[tokio::test]
async fn meeting_manual_dispatch_requester_leave_keeps_quota_until_confirmed_exit() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let handle = ProviderSessionHandle::random();
    let peer = Server::start([
        response(201, json!({"id":handle})),
        response(200, recall_body(handle, "in_call_recording")),
        response(200, json!({})),
        response(200, recall_body(handle, "call_ended")),
    ])
    .await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(&f, &peer, policy.clone(), None, None).await;
    let (status, value) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{value}");
    let meeting = id(&value);
    assert!(app.worker().step().await.unwrap());
    let recorded: Uuid =
        sqlx::query_scalar("SELECT provider_session_id FROM meeting_sessions WHERE id=$1")
            .bind(meeting)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(recorded, handle.as_uuid());
    assert_eq!(
        app.raw(
            f.owner,
            "POST",
            &format!("/{meeting}/leave"),
            None,
            Body::empty()
        )
        .await
        .status(),
        StatusCode::ACCEPTED
    );
    let custody = scoped(&f, meeting);
    assert!(capture_reserved(&f, custody).await);
    let (status, _) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let reconciler = composed_worker(&f, &peer, policy);
    assert!(reconciler.step().await.unwrap());
    assert!(!capture_reserved(&f, custody).await);
    assert_eq!(job_state(&f, custody, "leave_provider").await.0, "done");
    let requests = peer.calls();
    assert_eq!(requests.len(), 4);
    assert_eq!(
        requests[2],
        (
            "POST".into(),
            format!("/bot/{}/leave_call/", handle.as_uuid())
        )
    );
    assert_eq!(
        app.json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
            .await
            .0,
        StatusCode::ACCEPTED
    );
}

#[tokio::test]
async fn meeting_manual_dispatch_source_epoch_fences_signed_and_polled_ready_before_drain() {
    for (signed, stale) in [(true, true), (true, false), (false, true), (false, false)] {
        let f = Box::pin(Fixture::new(MeetingProviderKind::SelfHosted)).await;
        let meeting = f.remote(f.owner).await;
        let handle = ProviderSessionHandle::random();
        let dispatch = f.dispatch(meeting, Some(handle)).await;
        sqlx::query("UPDATE meeting_sessions SET status='in_call' WHERE id=$1")
            .bind(meeting.session.as_uuid())
            .execute(f.pool())
            .await
            .unwrap();
        let ready = worker_body(handle, dispatch.request, "ready", true, Utc::now());
        let peer = if signed {
            Server::start([Response::builder().status(204).body(Body::empty()).unwrap()]).await
        } else {
            Server::start([response(200, serde_json::from_str(&ready).unwrap())]).await
        };
        let policy = Arc::new(Policy(AtomicU8::new(0)));
        let app = MeetingHttp::build(&f, &peer, policy.clone(), None, None).await;
        if stale {
            for enabled in [false, true] {
                let mut settings = settings_body(settings_revision(&f).await, enabled, 1);
                settings["in_person_enabled"] = json!(false);
                let (status, reply) = app.json(f.owner, "PUT", "/settings", None, settings).await;
                assert_eq!(status, StatusCode::OK, "{reply}");
            }
        }
        assert_eq!(f.session_status(meeting).await, "in_call");
        assert!(capture_reserved(&f, meeting).await);
        if signed {
            assert_eq!(
                f.send("epoch-ready", ready, true).await,
                StatusCode::ACCEPTED
            );
            sqlx::query(
                "UPDATE meeting_jobs SET available_at=clock_timestamp()+interval '1 minute'
                WHERE meeting_session_id=$1 AND action='poll_provider'",
            )
            .bind(meeting.session.as_uuid())
            .execute(f.pool())
            .await
            .unwrap();
        } else {
            make_job_due(&f, meeting, "poll_provider").await;
        }
        let provider_worker = composed_worker(&f, &peer, policy);
        // Observe through the receipt or provider worker before running any dispatch drain.
        assert!(provider_worker.step().await.unwrap());
        assert_eq!(
            f.session_status(meeting).await,
            if stale { "cancelled" } else { "transcribing" },
            "signed={signed}, stale={stale}"
        );
        assert_eq!(
            f.jobs(meeting, "retrieve_transcript").await,
            i64::from(!stale)
        );
        assert_eq!(f.jobs(meeting, "purge_provider").await, i64::from(stale));
        assert_eq!(f.jobs(meeting, "leave_provider").await, 0);
        let facts: (Uuid,Uuid,bool,i64,i64,bool) = sqlx::query_as("SELECT session.provider_session_id,
            session.provider_request_id,session.provider_capture_ended_at IS NOT NULL,session.capture_source_epoch,
            settings.remote_capture_epoch,session.capture_reserved_at IS NOT NULL FROM meeting_sessions AS session
            JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id WHERE session.id=$1")
            .bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
        assert_eq!(
            (facts.0, facts.1, facts.2, facts.5),
            (handle.as_uuid(), dispatch.request.as_uuid(), true, false)
        );
        assert_eq!(facts.3 != facts.4, stale);
        if signed {
            let receipt_state: String = sqlx::query_scalar(
                "SELECT state FROM meeting_webhook_receipts WHERE company_id=$1",
            )
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
            assert_eq!(receipt_state, "applied");
        } else {
            assert_eq!(
                peer.calls(),
                [("GET".into(), format!("/v1/sessions/{}", handle.as_uuid()))]
            );
            assert_eq!(job_state(&f, meeting, "poll_provider").await.0, "done");
        }
    }
}

#[tokio::test]
async fn meeting_in_person_capture_unconfigured_stt_and_unproven_file_inspection_refuse_before_audio()
 {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let storage = Arc::new(FakeStorage::new());
    let peer = Server::start([
        response(200, json!({"version":1,"verifies_duration":false})),
        response(200, json!({"version":99,"verifies_duration":true})),
    ])
    .await;
    let missing_stt = MeetingHttp::build_with_stt(
        &f,
        &peer,
        policy.clone(),
        Some(storage.clone()),
        Some(scripted_inspection(&peer)),
        None,
    )
    .await;
    for (input, message) in [
        (microphone_body(true), "microphone"),
        (file_body(CAPTURE_WAVE.len()), "file"),
    ] {
        assert_eq!(
            missing_stt
                .json(f.owner, "POST", "/recordings", Some(Uuid::new_v4()), input)
                .await
                .0,
            StatusCode::CONFLICT,
            "{message}"
        );
    }
    let healthy_without_probe =
        MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
    assert_eq!(
        healthy_without_probe
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                file_body(CAPTURE_WAVE.len())
            )
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(peer.calls().is_empty());
    let unproven = MeetingHttp::build(
        &f,
        &peer,
        policy,
        Some(storage.clone()),
        Some(scripted_inspection(&peer)),
    )
    .await;
    for _ in 0..2 {
        assert_eq!(
            unproven
                .json(
                    f.owner,
                    "POST",
                    "/recordings",
                    Some(Uuid::new_v4()),
                    file_body(CAPTURE_WAVE.len())
                )
                .await
                .0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert!(
        peer.calls()
            .iter()
            .all(|(method, path)| method == "GET" && path.ends_with("/inspection-capabilities"))
    );
    assert_eq!(peer.calls().len(), 2);
    assert!(storage.objects().is_empty());
    assert_eq!(storage.reads(), 0);
    let capture_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM meeting_sessions WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(capture_count, 0);
    let healthy = healthy_without_probe.start_microphone(f.owner).await;
    assert!(capture_reserved(&f, scoped(&f, healthy)).await);
}

impl MeetingHttp {
    async fn upload_chunk(
        &self,
        user: Uuid,
        meeting: Uuid,
        sequence: u32,
        body: Body,
    ) -> StatusCode {
        self.raw(
            user,
            "PUT",
            &format!("/{meeting}/audio/{sequence}"),
            None,
            body,
        )
        .await
        .status()
    }
}

#[tokio::test]
async fn meeting_in_person_capture_cumulative_bytes_enforce_limit_minus_one_limit_and_limit_plus_one()
 {
    use crate::application::meetings::ports::STT_AUDIO_LIMIT;
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = app.start_microphone(f.owner).await;
    let mut budget = STT_AUDIO_LIMIT - 1;
    let mut next = 0u32;
    while budget > 0 {
        let bytes = budget.min(CHUNK_BYTES);
        let mut data = vec![0; bytes];
        if next == 0 {
            data[..CAPTURE_WAVE.len()].copy_from_slice(CAPTURE_WAVE);
        }
        assert_eq!(
            app.upload_chunk(f.owner, meeting, next, Body::from(data))
                .await,
            StatusCode::OK,
            "sequence {next}"
        );
        next += 1;
        budget -= bytes;
    }
    assert_eq!(
        storage
            .objects()
            .iter()
            .map(|object| object.bytes.len())
            .sum::<usize>(),
        STT_AUDIO_LIMIT - 1
    );
    assert_eq!(
        app.upload_chunk(f.owner, meeting, next, Body::from("xx"))
            .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(storage.objects().len(), next as usize);
    assert_eq!(
        app.upload_chunk(f.owner, meeting, next, Body::from("x"))
            .await,
        StatusCode::OK
    );
    let reads_before = storage.reads();
    assert_eq!(
        app.upload_chunk(f.owner, meeting, next + 1, Body::from("x"))
            .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(storage.reads(), reads_before);
    assert_eq!(
        storage
            .objects()
            .iter()
            .map(|object| object.bytes.len())
            .sum::<usize>(),
        STT_AUDIO_LIMIT
    );
    let cursor:(i32,i64,i64)=sqlx::query_as("SELECT recording.next_seq,recording.verified_bytes,
          (SELECT count(*) FROM meeting_objects AS object WHERE object.meeting_session_id=recording.meeting_session_id)
        FROM meeting_recordings AS recording WHERE meeting_session_id=$1")
        .bind(meeting).fetch_one(f.pool()).await.unwrap();
    assert_eq!(
        cursor,
        ((next + 1) as i32, STT_AUDIO_LIMIT as i64, (next + 1) as i64)
    );
}

#[tokio::test]
async fn meeting_in_person_capture_count_edges_and_server_deadline_gate_the_body() {
    use crate::application::meetings::in_person::CHUNK_COUNT;
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    enable_recording(&f).await;
    let peer = Server::start([]).await;
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(storage.clone()),
        None,
    )
    .await;
    let meeting = app.start_microphone(f.owner).await;
    let prefix = CHUNK_COUNT - 2;
    // Seed a legal verified prefix so the final three requests exercise the route at the count boundary.
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query("WITH seeded AS (
        INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,byte_len,sha256,write_attempt,
            write_deadline_at,write_settled_at,state)
        SELECT gen_random_uuid(),$1,$2,1,'meetings/'||$1||'/'||$2||'/capture/'||seq||'/'||encode(sha256(data),'hex'),
            'audio_chunk',octet_length(data),sha256(data),gen_random_uuid(),clock_timestamp(),clock_timestamp(),'verified'
          FROM (SELECT seq,CASE WHEN seq=0 THEN $4 ELSE 'x'::bytea END AS data FROM generate_series(0,$3::int-1) AS seq) AS prefix
        RETURNING company_id,meeting_session_id,id,object_key,byte_len,sha256
    ) INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
      SELECT meeting_session_id,split_part(object_key,'/',5)::int,company_id,sha256,byte_len,'verified',id FROM seeded")
        .bind(f.company.as_uuid()).bind(meeting).bind(prefix as i32).bind(CAPTURE_WAVE).execute(&mut *tx).await.unwrap();
    let prefix_bytes = prefix as i64 - 1 + CAPTURE_WAVE.len() as i64;
    sqlx::query(
        "UPDATE meeting_recordings SET mime='audio/wav',next_seq=$2,verified_bytes=$3,
        last_verified_at=clock_timestamp() WHERE meeting_session_id=$1",
    )
    .bind(meeting)
    .bind(prefix as i32)
    .bind(prefix_bytes)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    for sequence in prefix..CHUNK_COUNT {
        assert_eq!(
            app.upload_chunk(f.owner, meeting, sequence, Body::from("x"))
                .await,
            StatusCode::OK
        );
        let cursor: i32 = sqlx::query_scalar(
            "SELECT next_seq FROM meeting_recordings WHERE meeting_session_id=$1",
        )
        .bind(meeting)
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(cursor, (sequence + 1) as i32);
    }
    assert_eq!(
        app.upload_chunk(f.owner, meeting, CHUNK_COUNT, unread_body())
            .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(storage.objects().len(), 2);
    let (chunks, bytes): (i64, i64) = sqlx::query_as(
        "SELECT count(*),sum(byte_len)
        FROM meeting_audio_chunks WHERE meeting_session_id=$1 AND write_state='verified'",
    )
    .bind(meeting)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((chunks, bytes), (i64::from(CHUNK_COUNT), prefix_bytes + 2));
    // A replay of an allowed sequence still cannot poll the request body after the server deadline.
    assert_eq!(
        app.upload_chunk(f.owner, meeting, CHUNK_COUNT - 1, Body::from("x"))
            .await,
        StatusCode::OK
    );
    sqlx::query("UPDATE meeting_sessions SET capture_deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(meeting).execute(f.pool()).await.unwrap();
    assert_eq!(
        app.upload_chunk(f.owner, meeting, CHUNK_COUNT - 1, unread_body())
            .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(storage.objects().len(), 2);
}

#[path = "phase_three_media_tests.rs"]
mod media_completion;
pub(in crate::adapters::persistence) use media_completion::erase_published_meeting_for_call;

#[path = "phase_five_operations_tests.rs"]
mod operations;
