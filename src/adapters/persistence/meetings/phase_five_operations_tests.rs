use super::*;
use crate::{
    adapters::monitoring::InMemoryMonitor,
    domain::monitoring::MonitoringService,
    infra::setup::{MeetingOperationsMonitor, spawn_meeting_workers},
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn meeting_setup_operations_distinguish_healthy_polls_from_committed_retries() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let meeting = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    let dispatch = f.dispatch(meeting, Some(handle)).await;
    let healthy = || {
        response(
            200,
            serde_json::from_str(&worker_body(
                handle,
                dispatch.request,
                "joined",
                false,
                Utc::now(),
            ))
            .unwrap(),
        )
    };
    let peer = Server::start([
        healthy(),
        healthy(),
        response(503, json!({"error":"private provider diagnostic"})),
        healthy(),
    ])
    .await;
    let worker = composed_worker(&f, &peer, Arc::new(Policy(AtomicU8::new(0))));
    for (attempts, retries) in [(1, 0), (2, 0), (3, 1), (4, 0)] {
        make_job_due(&f, meeting, "poll_provider").await;
        assert!(worker.step().await.unwrap());
        let count: i32 = sqlx::query_scalar(
            "SELECT attempts FROM meeting_jobs WHERE meeting_session_id=$1 AND action='poll_provider'",
        )
        .bind(meeting.session.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
        assert_eq!(count, attempts);
        let sample = f.store.meeting_operations().await.unwrap();
        assert_eq!(
            (sample.pending, sample.provider_retries_waiting),
            (1, retries)
        );
    }
    assert_eq!(peer.calls().len(), 4);
}

#[tokio::test]
async fn meeting_setup_operations_reports_independent_exhaustion_and_exact_redrive() {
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
    let id = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, id, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    let meeting = scoped(&f, id);
    let (status, receipt) = app
        .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let operation = receipt["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    sqlx::query("UPDATE meeting_erasure_operations SET created_at=clock_timestamp()-interval '2 hours' WHERE id=$1")
        .bind(operation).execute(f.pool()).await.unwrap();
    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    let sibling = Fixture::in_test_company(f.pool(), other, f.owner).await;
    insert_metric_job(&sibling, "failed", "purge_objects", 600).await;
    let object: Uuid = sqlx::query_scalar(
        "UPDATE meeting_objects SET erasure_attempts=15, erasure_available_at=clock_timestamp()
         WHERE meeting_session_id=$1 RETURNING id",
    )
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let worker = &app.services.runtime.as_ref().unwrap().erasure;
    storage.fail_next_delete();
    assert!(!worker.step().await.unwrap());
    let attempts: i32 = sqlx::query_scalar(
        "UPDATE meeting_objects SET erasure_available_at=clock_timestamp() WHERE id=$1
         RETURNING erasure_attempts",
    )
    .bind(object)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(attempts, 16);
    let coordinator: (String, i32) = sqlx::query_as(
        "SELECT state,attempts FROM meeting_jobs WHERE meeting_session_id=$1 AND action='erase'",
    )
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(coordinator, ("pending".into(), 0));
    let before = f.store.meeting_operations().await.unwrap();
    assert_eq!((before.storage_attention, before.memory_attention), (1, 0));
    assert!(before.oldest_cleanup_seconds >= 7200.0);
    assert_eq!(
        app.json(
            f.owner,
            "GET",
            &format!("/{id}/erasure/{operation}"),
            None,
            json!({})
        )
        .await
        .1["status"],
        "attention_required"
    );
    assert_eq!(
        f.store
            .redrive_meeting_erasure(f.company, operation, object)
            .await
            .unwrap(),
        1
    );
    make_job_due(&f, meeting, "erase").await;
    assert!(worker.step().await.unwrap());
    assert_eq!(f.session_status(meeting).await, "deleted");
    assert!(storage.objects().is_empty());
    let after = f.store.meeting_operations().await.unwrap();
    assert_eq!((after.storage_attention, after.failed), (0, 1));
    assert!((600.0..630.0).contains(&after.oldest_cleanup_seconds));
    assert!(peer.calls().is_empty());
}

async fn insert_metric_job(
    f: &Fixture,
    state: &str,
    action: &str,
    age_seconds: i64,
) -> ScopedMeeting {
    let meeting = f.remote(f.owner).await;
    sqlx::query(
        "INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action,state,
                  created_at,lease_owner,lease_execution,lease_expires_at)
                VALUES($1,$2,1,$3,$4,clock_timestamp()-$5::bigint*interval '1 second',
                    CASE WHEN $4='leased' THEN gen_random_uuid() END,
                    CASE WHEN $4='leased' THEN gen_random_uuid() END,
                    CASE WHEN $4='leased' THEN clock_timestamp()+interval '1 hour' END)",
    )
    .bind(f.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(action)
    .bind(state)
    .bind(age_seconds)
    .execute(f.pool())
    .await
    .unwrap();
    meeting
}

async fn expect_within(mut observed: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !observed() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("expected meeting metric was not published");
}

pub(super) async fn cancel_and_join(
    stop: CancellationToken,
    workers: Vec<(&'static str, tokio::task::JoinHandle<()>)>,
) {
    stop.cancel();
    for (name, worker) in workers {
        tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .unwrap_or_else(|_| panic!("{name} retained work after cancellation"))
            .unwrap();
    }
}

fn start_metric_fixture(
    f: &Fixture,
    peer: &Server,
    monitor: Arc<InMemoryMonitor>,
    interval: Duration,
) -> (
    CancellationToken,
    Vec<(&'static str, tokio::task::JoinHandle<()>)>,
) {
    let stop = CancellationToken::new();
    let workers = spawn_meeting_workers(
        composed_worker(f, peer, Arc::new(Policy(AtomicU8::new(0)))),
        None,
        MeetingOperationsMonitor::for_test(f.store.clone(), monitor, interval),
        &stop,
    );
    (stop, workers)
}

#[tokio::test]
async fn meeting_setup_operations_sampler_bounds_failure_recovers_and_joins_idle() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let empty = f.store.meeting_operations().await.unwrap();
    assert_eq!(
        (
            empty.pending,
            empty.leased,
            empty.failed,
            empty.outcome_unknown
        ),
        (0, 0, 0, 0)
    );
    assert_eq!(empty.oldest_cleanup_seconds, 0.0);
    let oldest = insert_metric_job(&f, "pending", "purge_objects", 3600).await;
    insert_metric_job(&f, "leased", "publish", 0).await;
    let (other, _) = f.sibling(MeetingProviderKind::Recall).await;
    let sibling = Fixture::in_test_company(f.pool(), other, f.owner).await;
    insert_metric_job(&sibling, "failed", "purge_objects", 1800).await;
    insert_metric_job(&f, "outcome_unknown", "publish", 0).await;
    let peer = Server::start([]).await;
    let monitor = Arc::new(InMemoryMonitor::new());
    let (stop, workers) = start_metric_fixture(&f, &peer, monitor.clone(), Duration::from_secs(1));
    let _stop_on_failure = stop.clone().drop_guard();
    expect_within(|| monitor.get_stats_json()["gauges"]["meeting_queue_depth"] == json!(4.0)).await;
    let mut lock = f.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE meeting_jobs IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let before = monitor.get_stats_json()["gauges"].clone();
    assert_eq!(before.as_object().unwrap().len(), 9);
    for state in ["pending", "leased", "failed", "outcome_unknown"] {
        assert_eq!(before[format!("meeting_jobs{{state={state}}}")], json!(1.0));
    }
    assert!(before["meeting_oldest_cleanup_seconds"].as_f64().unwrap() >= 3600.0);
    expect_within(|| {
        monitor.get_stats_json()["custom_counters"]["meeting_operations_probe_failures"] == json!(1)
    })
    .await;
    assert_eq!(monitor.get_stats_json()["gauges"], before);
    sqlx::query("UPDATE meeting_jobs SET state='done' WHERE meeting_session_id=$1")
        .bind(oldest.session.as_uuid())
        .execute(&mut *lock)
        .await
        .unwrap();
    lock.commit().await.unwrap();
    expect_within(|| monitor.get_stats_json()["gauges"]["meeting_queue_depth"] == json!(3.0)).await;
    let after = monitor.get_stats_json();
    let age = after["gauges"]["meeting_oldest_cleanup_seconds"]
        .as_f64()
        .unwrap();
    assert!((1800.0..1830.0).contains(&age), "{after}");
    assert_eq!(
        after["custom_counters"],
        json!({"meeting_operations_probe_failures":1})
    );
    cancel_and_join(stop, workers).await;
    assert_eq!(monitor.get_stats_json(), after);
    assert!(peer.calls().is_empty());
}

#[tokio::test]
async fn meeting_setup_operations_sampler_joins_while_real_snapshot_waits_on_database() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let peer = Server::start([]).await;
    let monitor = Arc::new(InMemoryMonitor::new());
    let mut lock = f.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE meeting_jobs IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (stop, workers) =
        start_metric_fixture(&f, &peer, monitor.clone(), Duration::from_millis(15));
    let _stop_on_failure = stop.clone().drop_guard();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database()
                    AND wait_event_type='Lock' AND query LIKE 'WITH jobs AS (%')",
            )
            .fetch_one(f.pool())
            .await
            .unwrap();
            if waiting {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap();
    cancel_and_join(stop, workers).await;
    lock.rollback().await.unwrap();
    let expected = monitor.get_stats_json();
    assert_eq!(expected["gauges"], json!({}));
    assert_eq!(expected["custom_counters"], json!({}));
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(monitor.get_stats_json(), expected);
    assert!(peer.calls().is_empty());
}

async fn configured_meetings(f: &Fixture, private_storage: bool, stt: bool) -> MeetingHttp {
    use crate::infra::config::meeting_stt_profile;
    let mut config = AppConfig::for_test();
    if stt {
        config.meeting_stt = meeting_stt_profile(
            Some("https://api.openai.com/v1".into()),
            Some("fixture-stt-token".into()),
            Some("gpt-transcribe".into()),
        )
        .unwrap();
    }
    build_configured_meeting_fixture(f, config, private_storage, None)
}

fn build_configured_meeting_fixture(
    f: &Fixture,
    config: AppConfig,
    private_storage: bool,
    scripted_peer: Option<&str>,
) -> MeetingHttp {
    use crate::{
        adapters::storage::FileStorage, infra::setup::compose_configured_meeting_services,
    };
    let storage = private_storage.then(|| Arc::new(FakeStorage::new()) as Arc<dyn FileStorage>);
    let integrations = services_with_scripted_oauth(
        &f.store,
        &config,
        &IntegrationOAuthConfig::default(),
        Arc::new(OAuthHttpClient::scripted(
            "http://127.0.0.1:1/token".into(),
            None,
        )),
        Arc::new(HttpMcpClient::new(EndpointPolicy::new([]).unwrap())),
    )
    .unwrap();
    let services = compose_configured_meeting_services(
        &config,
        f.store.as_ref().clone(),
        storage,
        integrations.gateway,
        None,
        scripted_peer,
    )
    .unwrap();
    MeetingHttp::with_services(f.company, Arc::new(config), Arc::new(services))
}

#[tokio::test]
async fn meeting_setup_production_readiness_controls_activation_and_native_admissions() {
    for (private_storage, stt, remote, recording) in [
        (false, false, false, false),
        (false, true, false, false),
        (true, false, true, false),
        (true, true, false, true),
        (true, true, true, true),
    ] {
        Box::pin(check_activation(private_storage, stt, remote, recording)).await;
    }
}

async fn check_activation(private_storage: bool, stt: bool, remote: bool, recording: bool) {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    sqlx::query("DELETE FROM company_meeting_settings WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let app = configured_meetings(&f, private_storage, stt).await;
    let (status, initial) = app.json(f.owner, "GET", "/settings", None, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["enabled"], false);
    assert_eq!(initial["has_provider_credentials"], false);
    assert_eq!(initial["readiness"]["remote_consumer"], private_storage);
    assert_eq!(
        initial["readiness"]["recording_consumer"],
        private_storage && stt
    );
    assert_eq!(initial["readiness"]["file_inspection"], false);

    let revision = initial["revision"].as_i64().unwrap();
    let mut desired = settings_body(revision, true, 3);
    desired["remote_enabled"] = json!(remote || !private_storage);
    desired["in_person_enabled"] = json!(recording || stt && !private_storage);
    desired["credentials"] = json!({"kind":"recall","api_key":"fixture-provider-token",
        "webhook_secret":"invalid-secret-marker"});
    let (bad_status, bad) = app
        .json(f.owner, "PUT", "/settings", None, desired.clone())
        .await;
    assert_eq!(
        bad_status,
        if private_storage {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::CONFLICT
        },
        "{bad}"
    );
    assert!(!bad.to_string().contains("invalid-secret-marker"));
    assert_eq!(settings_revision(&f).await, revision);

    desired["credentials"]["webhook_secret"] =
        json!(format!("whsec_{}", STANDARD.encode([42; 32])));
    let (status, result) = app.json(f.owner, "PUT", "/settings", None, desired).await;
    if !private_storage {
        assert_eq!(status, StatusCode::CONFLICT, "{result}");
        assert_eq!(settings_revision(&f).await, revision);
        return;
    }
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["has_provider_credentials"].as_bool().unwrap());
    assert_eq!(
        (
            result["remote_enabled"].as_bool(),
            result["in_person_enabled"].as_bool()
        ),
        (Some(remote), Some(recording))
    );
    let (status, result) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(
        status,
        if remote {
            StatusCode::ACCEPTED
        } else {
            StatusCode::CONFLICT
        },
        "{result}"
    );
    let (status, result) = app
        .json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(true),
        )
        .await;
    assert_eq!(
        status,
        if recording {
            StatusCode::ACCEPTED
        } else {
            StatusCode::CONFLICT
        },
        "{result}"
    );
}

#[tokio::test]
async fn meeting_setup_fresh_process_config_controls_worker_and_inspection() {
    const MODE: &str = "OPENBOT_TEST_MEETING_SETUP_CHILD_MODE";
    if let Ok(mode) = std::env::var(MODE) {
        run_fresh_meeting_mode(&mode).await;
        return;
    }
    let test = concat!(
        module_path!(),
        "::meeting_setup_fresh_process_config_controls_worker_and_inspection"
    );
    let db = std::env::var("TEST_DATABASE_URL").expect("targeted PostgreSQL fixture");
    for (mode, remote, stt, inspection) in [
        ("default", false, false, false),
        ("recording", false, true, false),
        ("remote", true, false, false),
        ("full", true, true, true),
    ] {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                test.strip_prefix("open_bots::").unwrap_or(test),
                "--nocapture",
            ])
            .env_clear()
            .env(MODE, mode)
            .env("TEST_DATABASE_URL", &db)
            .env("RUST_MIN_STACK", "16777216")
            .env("JWT_SECRET", "meeting-activation-jwt-fixture-key-000")
            .env(
                "AUTH_ATTEMPT_SECRET",
                "meeting-activation-auth-fixture-key-001",
            )
            .env("APP_DOMAIN_NAME", "meetings.example.test");
        if remote {
            child.env(
                "MEETING_CAPTURE_WORKER_BASE_URL",
                "https://capture.example.test",
            );
        }
        if stt {
            child
                .env("MEETING_STT_BASE_URL", "https://speech.example.test")
                .env("MEETING_STT_API_KEY", "fixture-speech-credential")
                .env("MEETING_STT_MODEL", "compatible-transcription");
        }
        if inspection {
            child.env("MEETING_STT_AUDIO_INSPECTION", "true");
        }
        let result = child.output().unwrap();
        assert!(
            result.status.success(),
            "{mode}: {}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(
            String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{mode}"
        );
    }
}

async fn run_fresh_meeting_mode(mode: &str) {
    let remote = matches!(mode, "remote" | "full");
    let stt = matches!(mode, "recording" | "full");
    let inspection = mode == "full";
    let config = AppConfig::from_env();
    assert_eq!(config.meeting_capture_worker_base_url.is_some(), remote);
    assert_eq!(config.meeting_stt.is_some(), stt);
    assert_eq!(config.meeting_audio_inspection, inspection);
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    sqlx::query("DELETE FROM company_meeting_settings WHERE company_id=$1")
        .bind(f.company.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    let mut replies = Vec::new();
    if inspection {
        replies.push(response(
            200,
            json!({"version":1,"verifies_duration":false}),
        ));
        replies.push(response(200, json!({"version":1,"verifies_duration":true})));
    }
    if remote {
        replies.push(response(422, json!({"version":1,"created":false})));
    }
    let peer = Server::start(replies).await;
    let app = build_configured_meeting_fixture(&f, config, true, Some(&peer.base));
    let (status, initial) = app.json(f.owner, "GET", "/settings", None, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    assert_eq!(initial["enabled"], false);
    assert_eq!(initial["has_provider_credentials"], false);
    assert_eq!(initial["readiness"]["recording_consumer"], stt);
    assert_eq!(initial["readiness"]["file_inspection"], inspection);
    let revision = initial["revision"].as_i64().unwrap();
    let mut desired = settings_body(revision, remote || stt, 3);
    desired["remote_enabled"] = json!(remote);
    desired["in_person_enabled"] = json!(stt);
    let credentials = json!({"kind":"self_hosted","api_key":"fixture-worker-credential",
        "webhook_secret":format!("whsec_{}", STANDARD.encode([42; 32]))});
    if remote {
        desired["credentials"] = credentials;
    } else {
        let mut unavailable = desired.clone();
        unavailable["enabled"] = json!(true);
        unavailable["remote_enabled"] = json!(true);
        unavailable["credentials"] = credentials;
        let (status, refusal) = app
            .json(f.owner, "PUT", "/settings", None, unavailable)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
        assert_eq!(settings_revision(&f).await, revision);
    }
    let (status, configured) = app.json(f.owner, "PUT", "/settings", None, desired).await;
    assert_eq!(status, StatusCode::OK, "{configured}");
    assert_eq!(configured["has_provider_credentials"], remote);
    assert_eq!(configured["in_person_enabled"], stt);
    let (status, microphone) = app
        .json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            microphone_body(true),
        )
        .await;
    assert_eq!(
        status,
        if stt {
            StatusCode::ACCEPTED
        } else {
            StatusCode::CONFLICT
        },
        "{microphone}"
    );
    let (status, unavailable) = app
        .json(
            f.owner,
            "POST",
            "/recordings",
            Some(Uuid::new_v4()),
            file_body(CAPTURE_WAVE.len()),
        )
        .await;
    assert_eq!(
        status,
        if inspection {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::CONFLICT
        },
        "{unavailable}"
    );
    if inspection {
        let (status, available) = app
            .json(
                f.owner,
                "POST",
                "/recordings",
                Some(Uuid::new_v4()),
                file_body(CAPTURE_WAVE.len()),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{available}");
    }
    let (status, remote_result) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(
        status,
        if remote {
            StatusCode::ACCEPTED
        } else {
            StatusCode::CONFLICT
        },
        "{remote_result}"
    );
    if remote {
        assert!(app.worker().step().await.unwrap());
    }
    let calls = peer.calls();
    let inspection_calls = usize::from(inspection) * 2;
    assert_eq!(calls.len(), inspection_calls + usize::from(remote));
    for (index, call) in calls.iter().take(inspection_calls).enumerate() {
        assert_eq!(call, &("GET".into(), "/inspection-capabilities".into()));
        assert_eq!(
            peer.headers(index)["authorization"],
            "Bearer fixture-speech-credential"
        );
    }
    if remote {
        assert_eq!(calls[inspection_calls].0, "PUT");
        assert!(calls[inspection_calls].1.starts_with("/v1/operations/"));
        assert_eq!(
            peer.headers(inspection_calls)["authorization"],
            "Bearer fixture-worker-credential"
        );
    }
}

#[tokio::test]
async fn meeting_setup_supervised_shutdown_preserves_armed_dispatch_for_restart() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let (peer, entered) = held_provider_create().await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage.clone()), None).await;
    let (status, accepted) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let meeting = scoped(&f, id(&accepted));

    let stop = CancellationToken::new();
    let _stop_on_failure = stop.clone().drop_guard();
    let workers = spawn_meeting_workers(
        composed_worker(&f, &peer, policy.clone()),
        app.services.runtime.clone(),
        MeetingOperationsMonitor::for_test(
            f.store.clone(),
            Arc::new(InMemoryMonitor::new()),
            Duration::from_secs(60),
        ),
        &stop,
    );
    assert_eq!(workers.len(), 8);
    tokio::time::timeout(Duration::from_secs(8), entered.notified())
        .await
        .unwrap();
    cancel_and_join(stop, workers).await;

    let armed: (Uuid, Uuid, String, Option<Uuid>) = sqlx::query_as(
        "SELECT session.provider_request_id,job.id,job.state,session.provider_session_id
         FROM meeting_sessions session JOIN meeting_jobs job ON (job.company_id,job.meeting_session_id)=(session.company_id,session.id)
         WHERE session.id=$1 AND job.action='dispatch'",
    ).bind(meeting.session.as_uuid()).fetch_one(f.pool()).await.unwrap();
    assert_eq!((armed.2.as_str(), armed.3), ("leased", None));
    assert_eq!(
        peer.calls(),
        vec![("PUT".into(), format!("/v1/operations/{}", armed.0))]
    );
    expire_job(&f, crate::entities::meeting::MeetingJobId::new(armed.1)).await;

    let handle = ProviderSessionHandle::random();
    let peer = Server::start([response(
        200,
        serde_json::from_str(&worker_body(
            handle,
            MeetingRequestId::new(armed.0),
            "waiting",
            false,
            Utc::now(),
        ))
        .unwrap(),
    )])
    .await;
    let restarted = MeetingHttp::build(&f, &peer, policy.clone(), Some(storage), None).await;
    assert!(!restarted.worker().step().await.unwrap());
    make_job_due(&f, meeting, "poll_provider").await;
    assert!(composed_worker(&f, &peer, policy).step().await.unwrap());
    assert_eq!(
        peer.calls(),
        vec![("GET".into(), format!("/v1/operations/{}", armed.0))]
    );
    assert_eq!(f.session_status(meeting).await, "waiting_room");
    assert_eq!(job_state(&f, meeting, "dispatch").await.0, "done");
}

#[tokio::test]
async fn meeting_journey_refuses_missing_consent_and_unapproved_destinations_before_network() {
    let f = Fixture::new(MeetingProviderKind::Recall).await;
    let handle = ProviderSessionHandle::random();
    let peer = Server::start([response(201, json!({"id":handle}))]).await;
    let app = MeetingHttp::build(
        &f,
        &peer,
        Arc::new(Policy(AtomicU8::new(0))),
        Some(Arc::new(FakeStorage::new())),
        None,
    )
    .await;
    for (link, consent) in [
        ("https://zoom.us/j/123", false),
        ("https://evil.example/j/123", true),
        ("http://169.254.169.254/", true),
    ] {
        let mut body = remote_body(consent);
        body["join_url"] = json!(link);
        let (status, result) = app
            .json(f.owner, "POST", "", Some(Uuid::new_v4()), body)
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{result}");
        assert!(!app.worker().step().await.unwrap());
        assert!(peer.calls().is_empty());
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM meeting_sessions WHERE company_id=$1")
            .bind(f.company.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_eq!(count, 0);
    let (status, result) = app
        .json(f.owner, "POST", "", Some(Uuid::new_v4()), remote_body(true))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{result}");
    assert!(app.worker().step().await.unwrap());
    assert_eq!(peer.calls(), [("POST".into(), "/bot/".into())]);
}

async fn held_provider_create() -> (Server, Arc<tokio::sync::Notify>) {
    let entered = Arc::new(tokio::sync::Notify::new());
    let body = Body::from_stream(futures::stream::once({
        let entered = entered.clone();
        async move {
            entered.notify_one();
            std::future::pending::<Result<bytes::Bytes, std::io::Error>>().await
        }
    }));
    let peer = Server::start([Response::builder().status(201).body(body).unwrap()]).await;
    (peer, entered)
}

#[tokio::test]
async fn meeting_journey_manual_confirmation_replays_then_leaves_inflight_create() {
    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    let (peer, entered) = held_provider_create().await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let app = MeetingHttp::build(
        &f,
        &peer,
        policy.clone(),
        Some(Arc::new(FakeStorage::new())),
        None,
    )
    .await;
    let meeting = confirm_manual_journey(&f, &app, &peer).await;

    let dispatch = tokio::time::timeout(Duration::from_secs(8), async {
        let (dispatched, request) =
            tokio::join!(app.worker().step(), async {
                entered.notified().await;
                let stored: Uuid = sqlx::query_scalar(
                "SELECT provider_request_id FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
            ).bind(f.company.as_uuid()).bind(meeting.session.as_uuid())
                .fetch_one(f.pool()).await.unwrap();
                let (status, body) = app
                    .json(
                        f.owner,
                        "POST",
                        &format!("/{}/leave", meeting.session.as_uuid()),
                        None,
                        json!({}),
                    )
                    .await;
                assert_eq!(status, StatusCode::ACCEPTED, "{body}");
                assert!(capture_reserved(&f, meeting).await);
                MeetingRequestId::new(stored)
            });
        assert!(dispatched.unwrap());
        request
    })
    .await
    .unwrap();
    assert_eq!(
        peer.calls(),
        [(
            "PUT".into(),
            format!("/v1/operations/{}", dispatch.as_uuid())
        )]
    );

    let handle = ProviderSessionHandle::random();
    let recovery = Server::start([
        response(
            200,
            serde_json::from_str(&worker_body(handle, dispatch, "waiting", false, Utc::now()))
                .unwrap(),
        ),
        Response::builder().status(204).body(Body::empty()).unwrap(),
    ])
    .await;
    let lifecycle = composed_worker(&f, &recovery, policy);
    for _ in 0..2 {
        make_job_due(&f, meeting, "leave_provider").await;
        assert!(lifecycle.step().await.unwrap());
    }
    assert_eq!(
        recovery.calls(),
        [
            (
                "GET".into(),
                format!("/v1/operations/{}", dispatch.as_uuid())
            ),
            (
                "POST".into(),
                format!("/v1/sessions/{}/leave", handle.as_uuid())
            ),
        ]
    );
    assert!(!capture_reserved(&f, meeting).await);
    assert_eq!(f.jobs(meeting, "publish").await, 0);
    assert_eq!(f.jobs(meeting, "retrieve_transcript").await, 0);
}

async fn confirm_manual_journey(f: &Fixture, app: &MeetingHttp, peer: &Server) -> ScopedMeeting {
    use crate::application::meetings::dispatch::{
        JoinCommand, MeetingActor, MeetingTarget, join_command,
    };
    use crate::entities::access_level::AccessLevel;
    let link = "https://meet.google.com/abc-defg-hij";
    assert!(join_command(link).is_none());
    assert!(!app.worker().step().await.unwrap());
    let command = join_command(&format!("/join-meeting {link}"))
        .unwrap()
        .unwrap();
    let confirmation = app
        .services
        .runtime
        .as_ref()
        .unwrap()
        .admission
        .propose(JoinCommand {
            actor: MeetingActor {
                company: f.company,
                user: f.owner,
            },
            target: MeetingTarget {
                channel_id: None,
                thread_id: None,
                access_level: AccessLevel::PUBLIC,
            },
            key: Uuid::new_v4(),
            join: command,
        })
        .await
        .unwrap();
    assert!(!app.worker().step().await.unwrap());
    assert!(peer.calls().is_empty());
    let path = format!("/confirmations/{}", confirmation.id);
    let declined = app
        .json(
            f.owner,
            "POST",
            &path,
            None,
            json!({"consent_confirmed":false}),
        )
        .await
        .0;
    assert_eq!(declined, StatusCode::BAD_REQUEST);
    let (status, first) = app
        .json(
            f.owner,
            "POST",
            &path,
            None,
            json!({"consent_confirmed":true}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{first}");
    let (status, replay) = app
        .json(
            f.owner,
            "POST",
            &path,
            None,
            json!({"consent_confirmed":true}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
    assert_eq!(id(&first), id(&replay));
    let meeting = scoped(f, id(&first));
    assert_eq!(f.jobs(meeting, "dispatch").await, 1);
    meeting
}

#[derive(Default)]
struct ObservedErasureMemory(std::sync::Mutex<Vec<Uuid>>);

#[async_trait::async_trait]
impl crate::application::meetings::deletion::ErasureMemory for ObservedErasureMemory {
    async fn erase(
        &self,
        scope: crate::application::meetings::deletion::MemoryErasureScope,
    ) -> AppResult<bool> {
        self.0.lock().unwrap().push(scope.meeting);
        Ok(true)
    }
}

#[tokio::test]
async fn meeting_setup_operations_sink_reports_fixed_retry_and_attention_dimensions() {
    use crate::application::meetings::deletion::MeetingErasureWorker;

    let f = Fixture::new(MeetingProviderKind::SelfHosted).await;
    enable_recording(&f).await;
    sqlx::query(
        "UPDATE company_meeting_settings SET max_concurrent_meetings=4 WHERE company_id=$1",
    )
    .bind(f.company.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let remote = f.remote(f.owner).await;
    let handle = ProviderSessionHandle::random();
    let dispatch = f.dispatch(remote, Some(handle)).await;
    let peer = Server::start([
        response(503, json!({"error":"fixture private provider detail"})),
        response(
            200,
            serde_json::from_str(&worker_body(
                handle,
                dispatch.request,
                "joined",
                false,
                Utc::now(),
            ))
            .unwrap(),
        ),
    ])
    .await;
    let policy = Arc::new(Policy(AtomicU8::new(0)));
    let lifecycle = composed_worker(&f, &peer, policy.clone());
    make_job_due(&f, remote, "poll_provider").await;
    assert!(lifecycle.step().await.unwrap());
    sqlx::query(
        "UPDATE meeting_jobs SET available_at=clock_timestamp()+interval '1 hour'
        WHERE (company_id,meeting_session_id,action)=($1,$2,'poll_provider')",
    )
    .bind(f.company.as_uuid())
    .bind(remote.session.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
    let storage = Arc::new(FakeStorage::new());
    let app = MeetingHttp::build(&f, &peer, policy, Some(storage.clone()), None).await;
    let object_meeting = app.start_microphone(f.owner).await;
    assert_eq!(
        app.upload_chunk(f.owner, object_meeting, 0, Body::from(CAPTURE_WAVE))
            .await,
        StatusCode::OK
    );
    let memory_meetings = [
        app.start_microphone(f.owner).await,
        app.start_microphone(f.owner).await,
    ];
    let (status, receipt) = app
        .json(
            f.owner,
            "DELETE",
            &format!("/{object_meeting}"),
            None,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
    let object_operation = receipt["id"].as_str().unwrap().parse::<Uuid>().unwrap();
    let object: Uuid = sqlx::query_scalar("UPDATE meeting_objects SET erasure_attempts=16,
        erasure_available_at=clock_timestamp() WHERE (company_id,meeting_session_id)=($1,$2) RETURNING id")
        .bind(f.company.as_uuid()).bind(object_meeting).fetch_one(f.pool()).await.unwrap();
    sqlx::query("INSERT INTO memory_tenants(company_id,state,revision,disable_epoch,provisioner_credential_id,
        changed_by,changed_at) VALUES($1,'disabled',1,0,$2,$3,clock_timestamp())")
        .bind(f.company.as_uuid()).bind(Uuid::new_v4()).bind(f.owner).execute(f.pool()).await.unwrap();
    let mut memory_redrives = Vec::new();
    for id in memory_meetings {
        let (status, receipt) = app
            .json(f.owner, "DELETE", &format!("/{id}"), None, json!({}))
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{receipt}");
        let operation = receipt["id"].as_str().unwrap().parse::<Uuid>().unwrap();
        let job: Uuid = sqlx::query_scalar("UPDATE meeting_erasure_operations SET memory_attempts=16,
            memory_available_at=clock_timestamp() WHERE (company_id,id)=($1,$2) RETURNING memory_job_id")
            .bind(f.company.as_uuid()).bind(operation).fetch_one(f.pool()).await.unwrap();
        memory_redrives.push((operation, job));
    }
    let monitor = Arc::new(InMemoryMonitor::new());
    let (stop, workers) =
        start_metric_fixture(&f, &peer, monitor.clone(), Duration::from_millis(100));
    let _stop_on_failure = stop.clone().drop_guard();
    let expected_gauges = |depth: i32, retries: i32, storage: i32, memory: i32| {
        json!({
            "meeting_jobs{state=pending}":depth,
            "meeting_jobs{state=leased}":0,
            "meeting_jobs{state=failed}":0,
            "meeting_jobs{state=outcome_unknown}":0,
            "meeting_queue_depth":depth,
            "meeting_provider_retries_waiting":retries,
            "meeting_erasure_attention{kind=storage}":storage,
            "meeting_erasure_attention{kind=memory}":memory,
        })
    };
    let matches = |expected: serde_json::Value| {
        let mut current = monitor.get_stats_json()["gauges"].clone();
        let Some(gauges) = current.as_object_mut() else {
            return false;
        };
        let Some(age) = gauges.remove("meeting_oldest_cleanup_seconds") else {
            return false;
        };
        age.as_f64()
            .is_some_and(|age| age.is_finite() && age >= 0.0)
            && gauges.len() == expected.as_object().unwrap().len()
            && gauges
                .iter()
                .all(|(name, value)| value.as_f64() == expected[name].as_f64())
    };
    expect_within(|| matches(expected_gauges(4, 1, 1, 2))).await;

    f.store
        .redrive_meeting_erasure(f.company, object_operation, object)
        .await
        .unwrap();
    for (operation, job) in memory_redrives {
        f.store
            .redrive_meeting_erasure(f.company, operation, job)
            .await
            .unwrap();
    }
    let memory = Arc::new(ObservedErasureMemory::default());
    let original = &app.services.runtime.as_ref().unwrap().erasure;
    let worker = MeetingErasureWorker {
        store: original.store.clone(),
        storage: original.storage.clone(),
        memory: Some(memory.clone()),
        owner: WorkerId::random(),
    };
    for _ in 0..3 {
        assert!(worker.step().await.unwrap());
    }
    make_job_due(&f, remote, "poll_provider").await;
    expect_within(|| {
        matches(expected_gauges(1, 0, 0, 0))
            && monitor.get_stats_json()["gauges"]["meeting_oldest_cleanup_seconds"] == json!(0.0)
    })
    .await;
    cancel_and_join(stop, workers).await;
    let mut observed = memory.0.lock().unwrap().clone();
    observed.sort_unstable();
    let mut expected = memory_meetings;
    expected.sort_unstable();
    assert_eq!(observed, expected);
    assert!(storage.objects().is_empty());
    assert_eq!(peer.calls().len(), 2);
}
