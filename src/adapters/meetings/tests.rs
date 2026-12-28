use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::HeaderMap,
    response::Response,
    routing::any,
};
use chrono::{Duration, Utc};
use futures::StreamExt;
use secrecy::SecretString;
use serde_json::{Value, json};

use crate::{
    application::meetings::ports::*,
    domain::workflow::CompanyId,
    entities::meeting::{MeetingJoinUrl, MeetingProviderAccountId, MeetingRequestId},
};

use super::{
    ManagedMeetingApiDriver, SelfHostedCaptureDriver,
    stt::{STT_AUDIO_BYTES, STT_WIRE_BYTES, TranscriptionEndpointDriver},
};

struct RequestFact {
    method: String,
    uri: String,
    headers: HeaderMap,
    body: Bytes,
}
struct Script {
    replies: Mutex<VecDeque<Response>>,
    requests: Mutex<Vec<RequestFact>>,
}

pub(crate) struct Server {
    pub base: String,
    script: Arc<Script>,
    task: tokio::task::JoinHandle<()>,
}

impl Server {
    pub(crate) async fn start(replies: impl IntoIterator<Item = Response>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let script = Arc::new(Script {
            replies: Mutex::new(replies.into_iter().collect()),
            requests: Mutex::default(),
        });
        let app = Router::new()
            .fallback(any(receive))
            .with_state(script.clone());
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { base, script, task }
    }

    pub(crate) fn calls(&self) -> Vec<(String, String)> {
        self.requests()
            .iter()
            .map(|request| (request.method.clone(), request.uri.clone()))
            .collect()
    }

    pub(crate) fn headers(&self, index: usize) -> HeaderMap {
        self.requests()[index].headers.clone()
    }

    pub(crate) fn body(&self, index: usize) -> Bytes {
        self.requests()[index].body.clone()
    }

    fn requests(&self) -> std::sync::MutexGuard<'_, Vec<RequestFact>> {
        self.script.requests.lock().unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn receive(State(script): State<Arc<Script>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, super::stt::STT_WIRE_BYTES + 1024)
        .await
        .unwrap();
    let request_target = parts.uri.to_string();
    script.requests.lock().unwrap().push(RequestFact {
        method: parts.method.to_string(),
        uri: parts.uri.to_string(),
        headers: parts.headers,
        body,
    });
    let reply = script
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_else(|| response(500, json!({"error":"unexpected request"})));
    if reply.headers().contains_key("x-fixture-graph-next") {
        let bytes = to_bytes(reply.into_body(), 4096).await.unwrap();
        let mut body: Value = serde_json::from_slice(&bytes).unwrap();
        body["@odata.nextLink"] = json!(format!(
            "https://graph.microsoft.com{request_target}&%24skiptoken=fixture-second"
        ));
        response(200, body)
    } else {
        reply
    }
}

pub(crate) fn response(status: u16, json: Value) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap()
}

fn no_content() -> Response {
    Response::builder().status(204).body(Body::empty()).unwrap()
}

fn account(kind: MeetingProviderKind) -> ProviderAccount {
    ProviderAccount {
        company: CompanyId::new(uuid::Uuid::new_v4()),
        id: MeetingProviderAccountId::random(),
        kind,
        api_key: SecretString::from("fixture-key"),
    }
}

fn dispatch() -> DispatchBotRequest {
    DispatchBotRequest {
        id: MeetingRequestId::random(),
        join_url: MeetingJoinUrl::parse("https://zoom.us/j/123?pwd=fixture-passcode").unwrap(),
        display_name: "OpenBots Fixture Recorder".to_owned(),
        admission_deadline: Utc::now() + Duration::seconds(70),
        max_duration_seconds: 900,
        leave_when_alone_seconds: 2,
        callback_url: url::Url::parse("https://openbots.example/webhooks/meetings/fixture")
            .unwrap(),
    }
}

async fn exercise_contract(
    provider: &dyn MeetingBotProvider,
    account: &ProviderAccount,
    request: &DispatchBotRequest,
    handle: ProviderSessionHandle,
) {
    assert_eq!(
        provider.dispatch_bot(account, request).await.unwrap(),
        handle
    );
    let lookup = provider
        .lookup_request(account, request.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((lookup.request, lookup.handle), (Some(request.id), handle));
    assert_eq!(
        provider.status(account, handle).await.unwrap().kind,
        ProviderEventKind::Ready
    );
    let transcript = provider.fetch_transcript(account, handle).await.unwrap();
    assert_eq!(transcript.segments.len(), 1);
    assert_eq!(transcript.segments[0].text, "The fixture transcript");
    assert_eq!(
        transcript.segments[0].speaker,
        TranscriptSpeakerLabel::Observed {
            label: "Riley".into()
        }
    );
    assert_eq!(
        transcript.segments[0].times,
        Some(TranscriptTimeRange {
            start_ms: 125,
            end_ms: 2250
        })
    );
    provider.leave_meeting(account, handle).await.unwrap();
    provider
        .delete_provider_media(account, handle)
        .await
        .unwrap();
}

fn recall_bot(
    request: &DispatchBotRequest,
    handle: ProviderSessionHandle,
    code: &str,
    media: Option<&str>,
) -> Value {
    let timestamp = "2026-12-26T14:00:00Z";
    let recordings = media.map_or_else(
        || json!([]),
        |url| {
            json!([{
                "media_shortcuts":{ "transcript": {
                    "status":{"code":"done","updated_at":timestamp},
                    "data":{"download_url":url}
                } }
            }])
        },
    );
    json!({
        "id":handle, "metadata":{"openbot_request_id":request.id},
        "status_changes":[{"code":code,"created_at":timestamp}], "recordings":recordings
    })
}

#[tokio::test]
async fn meeting_provider_webhook_recall_driver_conforms_to_published_api() {
    let request = dispatch();
    let handle = ProviderSessionHandle::random();
    let media = Server::start([response(200, json!([{
        "participant":{"id":17,"name":"Riley"},"language_code":"en",
        "words":[{"text":"The fixture transcript","start_timestamp":{"relative":0.125},"end_timestamp":{"relative":2.25}}]
    }]))]).await;
    let done = recall_bot(
        &request,
        handle,
        "done",
        Some(&format!("{}/transcript?temporary=example", media.base)),
    );
    let active = recall_bot(&request, handle, "in_call_recording", None);
    let api = Server::start([
        response(201, json!({"id":handle})),
        response(200, json!({"next":null,"results":[active.clone()]})),
        response(200, done.clone()),
        response(200, done.clone()),
        response(200, active),
        response(200, json!({})),
        response(200, done),
        response(200, json!({"id":handle})),
    ])
    .await;
    let provider = ManagedMeetingApiDriver::scripted(&format!("{}/api/v1/", api.base), &media.base);
    exercise_contract(
        &provider,
        &account(MeetingProviderKind::Recall),
        &request,
        handle,
    )
    .await;

    let calls = api.requests();
    assert_eq!(calls[0].method, "POST");
    assert_eq!(calls[0].uri, "/api/v1/bot/");
    assert_eq!(calls[0].headers["authorization"], "Token fixture-key");
    let payload: Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(payload["metadata"]["openbot_request_id"], json!(request.id));
    assert_eq!(
        payload["metadata"]["dynamic_webhook_url"],
        request.callback_url.as_str()
    );
    assert_eq!(payload["meeting_url"], request.join_url.provider_value());
    assert_eq!(payload["bot_name"], request.display_name);
    assert!(
        payload["automatic_leave"]["waiting_room_timeout"]
            .as_u64()
            .unwrap()
            <= 70
    );
    assert_eq!(payload["automatic_leave"]["in_call_recording_timeout"], 900);
    assert_eq!(
        payload["automatic_leave"]["everyone_left_timeout"]["timeout"],
        2
    );
    assert_eq!(
        payload["recording_config"]["video_mixed_layout"],
        "audio_only"
    );
    assert!(calls[1].uri.contains("metadata__openbot_request_id"));
    assert!(calls[5].uri.ends_with("/leave_call/"));
    assert!(calls[7].uri.ends_with("/delete_media/"));
    assert_eq!(calls.len(), 8);
    assert!(!media.requests()[0].headers.contains_key("authorization"));
}

#[tokio::test]
async fn meeting_provider_webhook_self_hosted_driver_preserves_operation_and_auth() {
    let request = dispatch();
    let handle = ProviderSessionHandle::random();
    let status = |kind, ended| {
        response(
            200,
            json!({
                "version":1,"handle":handle,"request_id":request.id,"kind":kind,
                "event_at":"2026-12-26T14:00:00Z","capture_ended":ended,
            }),
        )
    };
    let server = Server::start([
        status("status", false),
        status("joined", false),
        status("ready", true),
        response(
            200,
            json!({"language":"en","segments":[{
                "speaker":{"kind":"observed","label":"Riley"},
                "times":{"start_ms":125,"end_ms":2250},"text":"The fixture transcript"
            }]}),
        ),
        no_content(),
        no_content(),
    ])
    .await;
    let provider = SelfHostedCaptureDriver::scripted(&server.base);
    let account = account(MeetingProviderKind::SelfHosted);
    exercise_contract(&provider, &account, &request, handle).await;

    let calls = server.requests();
    assert_eq!(calls[0].method, "PUT");
    assert_eq!(
        calls[0].uri,
        format!("/v1/operations/{}", request.id.as_uuid())
    );
    assert_eq!(calls[0].uri, calls[1].uri);
    assert_eq!(calls[0].headers["authorization"], "Bearer fixture-key");
    assert_eq!(
        calls[0].headers["openbot-provider-account"]
            .to_str()
            .unwrap(),
        account.id.as_uuid().to_string()
    );
    let payload: Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(payload["version"], 1);
    assert_eq!(payload["request_id"], json!(request.id));
    assert_eq!(payload["leave_when_alone_seconds"], 2);
    assert_eq!(payload["max_duration_seconds"], 900);
    assert_eq!(payload["callback_url"], request.callback_url.as_str());
    assert_eq!(calls[5].method, "DELETE");
    assert!(calls[5].uri.ends_with("/media"));
    assert_eq!(calls.len(), 6);
}

#[tokio::test]
async fn meeting_provider_webhook_recall_ambiguous_dispatch_is_not_reported_as_retryable_create() {
    let request = dispatch();
    let account = account(MeetingProviderKind::Recall);
    let server = Server::start([
        response(503, json!({"message":"private upstream error"})),
        response(200, json!({"next":null,"results":[]})),
    ])
    .await;
    let provider = ManagedMeetingApiDriver::scripted(&server.base, &server.base);
    assert_eq!(
        provider.dispatch_bot(&account, &request).await,
        Err(ProviderError::OutcomeUnknown)
    );
    assert_eq!(
        provider.lookup_request(&account, request.id).await.unwrap(),
        None
    );
    assert_eq!(
        server
            .requests()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
}

fn stt(server: &Server, profile: &str) -> TranscriptionEndpointDriver {
    let (base, model) = match profile {
        "diarize" => (
            "https://api.openai.com/v1".to_owned(),
            "gpt-4o-transcribe-diarize",
        ),
        "text" => ("https://api.openai.com/v1".to_owned(), "gpt-transcribe"),
        "compatible" => (format!("{}/v1", server.base), "fixture-model"),
        _ => panic!("unknown profile"),
    };
    let config = crate::infra::config::meeting_stt_profile(
        Some(base),
        Some("stt-credential-canary".into()),
        Some(model.into()),
    )
    .unwrap()
    .unwrap();
    TranscriptionEndpointDriver::new(config)
        .unwrap()
        .with_scripted_endpoint(&format!("{}/v1", server.base))
}

#[derive(Clone, Default)]
struct TraceCapture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for TraceCapture {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl TraceCapture {
    fn subscriber(&self) -> impl tracing::Subscriber + use<> {
        let captured = self.clone();
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .without_time()
            .with_ansi(false)
            .with_writer(move || captured.clone())
            .finish()
    }

    fn assert_redacted(&self) {
        let log = self.0.lock().unwrap();
        let log = String::from_utf8_lossy(&log);
        assert!(log.contains("STT trace capture enabled"));
        for canary in [
            "stt-credential-canary",
            "stt-audio-canary",
            "stt-body-canary",
        ] {
            assert!(!log.contains(canary));
        }
    }
}

#[test]
fn meeting_stt_driver_loads_hosted_profile_from_process_environment() {
    const FLAG: &str = "OPENBOT_TEST_STT_CONFIG_CHILD";
    if std::env::var_os(FLAG).is_some() {
        let profile = crate::infra::config::AppConfig::from_env()
            .meeting_stt
            .unwrap();
        assert_eq!(profile.base.as_str(), "https://api.openai.com/v1");
        assert_eq!(profile.model, "gpt-4o-transcribe-diarize");
        assert!(TranscriptionEndpointDriver::new(profile).is_ok());
        return;
    }
    let test = concat!(
        module_path!(),
        "::meeting_stt_driver_loads_hosted_profile_from_process_environment"
    );
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            test.strip_prefix("open_bots::").unwrap_or(test),
            "--nocapture",
        ])
        .env_clear()
        .env(FLAG, "1")
        .env(
            "JWT_SECRET",
            "meeting-fixture-key-for-isolated-config-test-000",
        )
        .env(
            "AUTH_ATTEMPT_SECRET",
            "meeting-fixture-independent-auth-key-for-startup-test-001",
        )
        .env("MEETING_STT_BASE_URL", "https://api.openai.com/v1")
        .env("MEETING_STT_API_KEY", "stt-credential-canary")
        .env("MEETING_STT_MODEL", "gpt-4o-transcribe-diarize")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
}

#[tokio::test]
async fn meeting_stt_driver_success_maps_observed_absent_and_text_only_evidence() {
    let logs = TraceCapture::default();
    let _subscriber = tracing::subscriber::set_default(logs.subscriber());
    tracing::trace!("STT trace capture enabled");
    let server = Server::start([
        response(200, json!({"text":"first","segments":[{"speaker":"A","text":"first","start":0.5,"end":2.0}]})),
        response(200, json!({"text":"second","language":"en","segments":[{"text":"second","start":0.0,"end":1.0}]})),
        response(200, json!({"text":"third","languages":[{"code":"en"}]})),
    ]).await;
    for (profile, text, speaker, range) in [
        (
            "diarize",
            "first",
            TranscriptSpeakerLabel::Observed {
                label: "A".to_owned(),
            },
            Some(TranscriptTimeRange {
                start_ms: 500,
                end_ms: 2000,
            }),
        ),
        (
            "compatible",
            "second",
            TranscriptSpeakerLabel::Unattributed,
            Some(TranscriptTimeRange {
                start_ms: 0,
                end_ms: 1000,
            }),
        ),
        ("text", "third", TranscriptSpeakerLabel::Unattributed, None),
    ] {
        let audio = if profile == "diarize" {
            let mut largest = vec![b'x'; STT_AUDIO_BYTES];
            largest[..16].copy_from_slice(b"stt-audio-canary");
            Bytes::from(largest)
        } else {
            Bytes::from_static(b"stt-audio-canary")
        };
        let output = stt(&server, profile)
            .transcribe(audio, AudioContentType::Webm, Some("en"))
            .await
            .unwrap();
        let [segment] = output.segments.as_slice() else {
            panic!("one segment")
        };
        assert_eq!(
            (&segment.text, &segment.speaker, segment.times),
            (&text.to_owned(), &speaker, range)
        );
    }
    let requests = server.requests();
    let [diarized, compatible, text] = requests.as_slice() else {
        panic!("three verified profiles")
    };
    for req in [diarized, compatible, text] {
        assert_eq!(req.uri, "/v1/audio/transcriptions");
        assert_eq!(req.headers["authorization"], "Bearer stt-credential-canary");
        assert!(
            req.headers["content-type"]
                .to_str()
                .unwrap()
                .contains("multipart/form-data; boundary=")
        );
        let prefix = String::from_utf8_lossy(&req.body[..req.body.len().min(1024)]);
        assert!(prefix.contains("filename=\"recording.webm\"\r\nContent-Type: audio/webm"));
        assert!(prefix.contains("stt-audio-canary"));
        assert_eq!(
            req.headers["content-length"]
                .to_str()
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            req.body.len()
        );
    }
    assert!(diarized.body.len() > STT_AUDIO_BYTES);
    assert!(diarized.body.len() <= STT_WIRE_BYTES);
    let form = |req: &RequestFact| {
        String::from_utf8_lossy(&req.body[..req.body.len().min(1024)]).into_owned()
    };
    assert!(form(diarized).contains("name=\"model\"\r\n\r\ngpt-4o-transcribe-diarize\r\n"));
    assert!(form(diarized).contains("diarized_json"));
    assert!(form(diarized).contains("chunking_strategy"));
    assert!(form(compatible).contains("name=\"model\"\r\n\r\nfixture-model\r\n"));
    assert!(form(compatible).contains("verbose_json"));
    assert!(form(text).contains("name=\"model\"\r\n\r\ngpt-transcribe\r\n"));
    assert!(form(text).contains("languages[]"));
    logs.assert_redacted();
}

#[tokio::test]
async fn meeting_stt_driver_enforces_wire_caps_and_redacts_refused_payloads() {
    let logs = TraceCapture::default();
    let _subscriber = tracing::subscriber::set_default(logs.subscriber());
    tracing::trace!("STT trace capture enabled");
    let declared = Response::builder()
        .status(200)
        .header("content-length", MAX_TRANSCRIPT_BYTES + 1)
        .body(Body::from(vec![b'x'; MAX_TRANSCRIPT_BYTES + 1]))
        .unwrap();
    let streamed = Response::builder()
        .status(200)
        .body(Body::from_stream(futures::stream::iter((0..11).map(
            |_| Ok::<_, std::io::Error>(Bytes::from(vec![0u8; 1024 * 1024])),
        ))))
        .unwrap();
    let throttled = Response::builder()
        .status(429)
        .header("retry-after", "300")
        .body(Body::from("stt-body-canary"))
        .unwrap();
    let redirected = Response::builder()
        .status(307)
        .header("location", "/unexpected")
        .body(Body::empty())
        .unwrap();
    let server = Server::start([
        declared,
        streamed,
        throttled,
        response(401, json!({"key":"stt-credential-canary"})),
        response(200, json!({"unexpected":"stt-credential-canary"})),
        redirected,
    ])
    .await;
    let driver = stt(&server, "compatible");
    let oversized = Bytes::from(vec![0; driver.max_audio_bytes() + 1]);
    assert!(
        driver
            .transcribe(oversized, AudioContentType::Wav, None)
            .await
            .is_err()
    );
    assert_eq!(server.requests().len(), 0);
    for expected in [
        ProviderError::TooLarge,
        ProviderError::TooLarge,
        ProviderError::Retryable {
            after_seconds: Some(120),
        },
        ProviderError::Authentication,
        ProviderError::InvalidResponse,
        ProviderError::Refused,
    ] {
        let error = driver
            .transcribe(
                Bytes::from_static(b"stt-audio-canary"),
                AudioContentType::Wav,
                None,
            )
            .await
            .err()
            .unwrap();
        assert_eq!(error, expected);
        assert!(!format!("{error} {error:?}").contains("stt-credential-canary"));
    }
    assert_eq!(server.requests().len(), 6);
    logs.assert_redacted();
}

#[tokio::test]
async fn meeting_stt_driver_retries_a_response_that_stalls_after_headers() {
    let stalled = Response::builder()
        .status(200)
        .body(Body::from_stream(
            futures::stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"{")) })
                .chain(futures::stream::pending::<Result<Bytes, std::io::Error>>()),
        ))
        .unwrap();
    let server = Server::start([stalled]).await;
    let driver = stt(&server, "compatible");
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        driver.transcribe(
            Bytes::from_static(b"synthetic wav"),
            AudioContentType::Wav,
            None,
        ),
    )
    .await
    .expect("HTTP client times out before the outer transition deadline");
    assert_eq!(
        result.err(),
        Some(ProviderError::Retryable {
            after_seconds: None
        })
    );
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn meeting_manual_dispatch_provider_noncreation_requires_declared_status_and_scope() {
    let request = dispatch();
    let recall_account = account(MeetingProviderKind::Recall);
    let recall_server = Server::start([
        response(400, json!({"code":"teams_blacklisted_tenant"})),
        response(400, json!({"message":"teams_blacklisted_tenant"})),
    ])
    .await;
    let recall = ManagedMeetingApiDriver::scripted(&recall_server.base, &recall_server.base);
    assert_eq!(
        recall.dispatch_bot(&recall_account, &request).await,
        Err(ProviderError::CreateRejected)
    );
    assert_eq!(
        recall.dispatch_bot(&recall_account, &request).await,
        Err(ProviderError::OutcomeUnknown)
    );
    let local_account = account(MeetingProviderKind::SelfHosted);
    let local_server = Server::start([
        response(422, json!({"version":1,"request_id":request.id,"operation_created":false,"bot_created":false})),
        response(422, json!({"version":1,"request_id":MeetingRequestId::random(),"operation_created":false,"bot_created":false})),
        response(409, json!({"version":1,"request_id":request.id,"operation_created":false,"bot_created":false})),
    ]).await;
    let local = SelfHostedCaptureDriver::scripted(&local_server.base);
    assert_eq!(
        local.dispatch_bot(&local_account, &request).await,
        Err(ProviderError::CreateRejected)
    );
    for _ in 0..2 {
        assert_eq!(
            local.dispatch_bot(&local_account, &request).await,
            Err(ProviderError::OutcomeUnknown)
        );
    }
}

#[tokio::test]
async fn meeting_journey_both_provider_profiles_accept_the_three_supported_platforms() {
    for link in [
        "https://zoom.us/j/987?pwd=platform-fixture",
        "https://meet.google.com/abc-defg-hij",
        "https://teams.microsoft.com/l/meetup-join/19%3ameeting_opaque%40thread.v2/0?context=%7B%7D",
    ] {
        let request = DispatchBotRequest {
            join_url: MeetingJoinUrl::parse(link).unwrap(),
            ..dispatch()
        };
        let handle = ProviderSessionHandle::random();
        let api = Server::start([response(201, json!({"id":handle}))]).await;
        let recall = ManagedMeetingApiDriver::scripted(&format!("{}/api/v1/", api.base), &api.base);
        assert_eq!(
            recall
                .dispatch_bot(&account(MeetingProviderKind::Recall), &request)
                .await
                .unwrap(),
            handle
        );
        let wire: Value = serde_json::from_slice(&api.body(0)).unwrap();
        assert_eq!(wire["meeting_url"], request.join_url.provider_value());
        assert_eq!(api.calls(), [("POST".into(), "/api/v1/bot/".into())]);

        let worker = Server::start([response(
            201,
            json!({
                "version":1,"handle":handle,"request_id":request.id,"kind":"waiting",
                "event_at":Utc::now(),"capture_ended":false,
            }),
        )])
        .await;
        let driver = SelfHostedCaptureDriver::scripted(&worker.base);
        assert_eq!(
            driver
                .dispatch_bot(&account(MeetingProviderKind::SelfHosted), &request)
                .await
                .unwrap(),
            handle
        );
        let wire: Value = serde_json::from_slice(&worker.body(0)).unwrap();
        assert_eq!(wire["meeting_url"], request.join_url.provider_value());
        assert_eq!(
            worker.calls(),
            [(
                "PUT".into(),
                format!("/v1/operations/{}", request.id.as_uuid())
            )]
        );
    }
}
