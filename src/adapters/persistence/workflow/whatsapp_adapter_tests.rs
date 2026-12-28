//! Database-backed verification for Phase p04 WhatsApp Business Adapter (WM-P04-B1).

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use crate::adapters::persistence::test_support::link_chat_account;
use crate::application::ports::participant::ParticipantIdentityLinker as _;
use crate::application::transport::chat_kit::identity_link::issue_identity_link_code;
use crate::use_cases::integration::InstallationPersistence as _;
use async_trait::async_trait;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use chrono::{Duration as ChronoDuration, Utc};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use uuid::Uuid;

use super::decision_tests::DecisionFixture;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::webhooks::{
            guard::WebhookAdmissionGuard,
            whatsapp::{WhatsAppHubQuery, WhatsAppWebhookVerifier, handle_hub_challenge},
        },
        monitoring::InMemoryMonitor,
        persistence::{
            PostgresPersistence,
            credentials::CredentialCipher,
            delivery::enqueue::insert_delivery_on,
            test_support::{create_channel, own_database},
        },
        protocols::{
            chat_kit::{ChatHttpClient, compute_hmac_sha256_hex},
            whatsapp::{
                ConnectWhatsAppInstallationRequest, WhatsAppAppConfig, WhatsAppBindingRequest,
                WhatsAppBindingTemplates, WhatsAppCloudClient, WhatsAppEgressClient,
                WhatsAppInboundDecoder, WhatsAppInstallationService, WhatsAppRenderer,
                WhatsAppTemplateSpec, encode_whatsapp_opaque_data,
            },
        },
        storage::{BucketKind, FileStorage, StoredObject},
    },
    app_error::{AppError, AppResult},
    application::{
        ports::{channel::ChannelWrite, integration::ChannelBindingPersistence},
        services::{
            delivery_worker::DeliveryWorker,
            inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        },
        settings::ThreadSettings,
        transport::{
            BoundedVec, CanonicalContent, ChatDeliveryContext, DeliveryComposer, DeliveryContext,
            DeliveryRequest, InboundDraft, InboundEventDecoderRegistry, InboundMessageCommitter,
            InboundOrigin, IngressDirectives, IngressPolicyFacts, PartIndex, ReplyDelivery,
            TransportRegistry, TransportRenderers,
            chat_kit::{
                ChatDeliveryEngine, ChatRateLimiter, CustomerCareWindowStore,
                InteractiveCallbackRouter, InteractivePromptDeliveryStore,
                NewInteractivePromptDelivery, TokenBucketPolicy,
            },
        },
        use_cases::{
            company::{CompanyPersistence, CompanyWrite},
            integration::{CredentialScope, InstallationCredentialStore},
            thread::{InboundIngestPorts, InboundPreflight, ThreadStores, ThreadUseCases},
            user::UserPersistence,
        },
    },
    entities::{
        address::AddressTarget,
        correlation::CorrelationId,
        creation::CreationProvenance,
        message::CanonicalMessageId,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, BindingStatus, DeliveryPurpose,
            DeliveryStatus, ExternalEndpointKey, ExternalMessageKey, ExternalThreadKey,
            FailureClass, IdentityNamespace, IdentitySubject, InstallationStatus,
            IntegrationCredentialKind, InteractiveAction, InteractiveActionStyle,
            InteractiveDecisionBinding, InteractivePrompt, InteractivePromptId,
            InteractivePromptKind, QualifiedIdentity, TransportKind,
        },
        upload::ImageUpload,
        value_objects::{ObjectKey, ObjectUrl},
    },
};

type BlobMap = Arc<Mutex<HashMap<String, (String, Vec<u8>)>>>;

#[derive(Clone, Default)]
struct InMemoryFileStorage {
    objects: BlobMap,
}

#[async_trait]
impl FileStorage for InMemoryFileStorage {
    async fn upload_image(&self, _key: &ObjectKey, _image: &ImageUpload) -> AppResult<ObjectUrl> {
        Err(AppError::Internal("unused in WhatsApp test".into()))
    }

    async fn store_object(
        &self,
        _bucket: BucketKind,
        key: &ObjectKey,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        self.objects
            .lock()
            .await
            .insert(key.as_str().to_string(), (content_type.to_string(), bytes));
        Ok(())
    }

    async fn delete_object(&self, _bucket: BucketKind, key: &ObjectKey) -> AppResult<()> {
        self.objects.lock().await.remove(key.as_str());
        Ok(())
    }

    async fn read_object_bounded(
        &self,
        _bucket: BucketKind,
        key: &ObjectKey,
        max_bytes: usize,
    ) -> AppResult<StoredObject> {
        let guard = self.objects.lock().await;
        let Some((ct, bytes)) = guard.get(key.as_str()) else {
            return Err(AppError::NotFound("object not found".into()));
        };
        if bytes.len() > max_bytes {
            return Err(AppError::BadRequest("object too large".into()));
        }
        Ok(StoredObject {
            bytes: bytes.clone(),
            content_type: ct.clone(),
        })
    }

    async fn read_object(&self, bucket: BucketKind, key: &ObjectKey) -> AppResult<StoredObject> {
        self.read_object_bounded(bucket, key, 16 * 1024 * 1024)
            .await
    }
}

/// A business account as Graph knows it: the token that manages it and its phone number IDs.
type GraphAccount = (String, Vec<String>);

#[derive(Clone)]
struct MockWhatsAppState {
    base_url: Arc<Mutex<String>>,
    sent_payloads: Arc<Mutex<Vec<Value>>>,
    send_calls: Arc<AtomicUsize>,
    media_download_calls: Arc<AtomicUsize>,
    fail_next_send_503_after_record: Arc<AtomicBool>,
    next_wamid_seq: Arc<AtomicUsize>,
    media_blobs: BlobMap,
    omit_file_size_ids: Arc<Mutex<Vec<String>>>,
    override_media_urls: Arc<Mutex<HashMap<String, String>>>,
    override_download_mimes: Arc<Mutex<HashMap<String, String>>>,
    /// Graph's view of each business account: its phone numbers and the token that manages it.
    graph_numbers: Arc<Mutex<HashMap<String, GraphAccount>>>,
}

impl MockWhatsAppState {
    async fn register_business_number(&self, waba_id: &str, phone_number_id: &str, token: &str) {
        self.graph_numbers
            .lock()
            .await
            .entry(waba_id.to_string())
            .or_insert_with(|| (token.to_string(), Vec::new()))
            .1
            .push(phone_number_id.to_string());
    }

    fn new() -> Self {
        Self {
            base_url: Arc::new(Mutex::new(String::new())),
            sent_payloads: Arc::new(Mutex::new(Vec::new())),
            send_calls: Arc::new(AtomicUsize::new(0)),
            media_download_calls: Arc::new(AtomicUsize::new(0)),
            fail_next_send_503_after_record: Arc::new(AtomicBool::new(false)),
            next_wamid_seq: Arc::new(AtomicUsize::new(1)),
            media_blobs: Arc::new(Mutex::new(HashMap::new())),
            omit_file_size_ids: Arc::new(Mutex::new(Vec::new())),
            override_media_urls: Arc::new(Mutex::new(HashMap::new())),
            override_download_mimes: Arc::new(Mutex::new(HashMap::new())),
            graph_numbers: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

async fn start_mock_whatsapp_server(
    state: MockWhatsAppState,
) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/v21.0/{phone_number_id}/messages", post(mock_send_message))
        .route(
            "/v21.0/{phone_number_id}/phone_numbers",
            get(mock_business_phone_numbers),
        )
        .route("/v21.0/{media_id}", get(mock_media_metadata))
        .route("/media/{media_id}", get(mock_media_download))
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local mock WhatsApp listener");
    let addr = listener.local_addr().expect("mock local addr");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    *state.base_url.lock().await = base_url.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base_url, handle)
}

/// Graph lists a business account's numbers only to a token that manages it; an unknown
/// account answers like Graph does for a token without access.
async fn mock_business_phone_numbers(
    State(state): State<MockWhatsAppState>,
    Path(waba_id): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let account = state.graph_numbers.lock().await.get(&waba_id).cloned();
    match account {
        Some((token, numbers)) if bearer == format!("Bearer {token}") => Json(json!({
            "data": numbers
                .iter()
                .map(|id| json!({ "id": id, "display_phone_number": "+1 415-555-0100" }))
                .collect::<Vec<_>>(),
        }))
        .into_response(),
        _ => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": { "message": "Unsupported get request", "code": 100 } })),
        )
            .into_response(),
    }
}

async fn mock_send_message(
    State(state): State<MockWhatsAppState>,
    Path(phone_number_id): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    state.send_calls.fetch_add(1, Ordering::SeqCst);
    let seq = state.next_wamid_seq.fetch_add(1, Ordering::SeqCst);
    let wamid = format!("wamid.OUT_{seq}");
    body["_phone_number_id"] = json!(phone_number_id);
    body["_wamid"] = json!(wamid.clone());
    state.sent_payloads.lock().await.push(body);

    if state
        .fail_next_send_503_after_record
        .swap(false, Ordering::SeqCst)
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": { "message": "temporary upstream drop" } })),
        )
            .into_response();
    }

    (
        StatusCode::OK,
        Json(json!({
            "messaging_product": "whatsapp",
            "messages": [{ "id": wamid }]
        })),
    )
        .into_response()
}

async fn mock_media_metadata(
    State(state): State<MockWhatsAppState>,
    Path(media_id): Path<String>,
) -> impl IntoResponse {
    let base = state.base_url.lock().await.clone();
    let guard = state.media_blobs.lock().await;
    let Some((mime, bytes)) = guard.get(&media_id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" }))).into_response();
    };
    let url = state
        .override_media_urls
        .lock()
        .await
        .get(&media_id)
        .cloned()
        .unwrap_or_else(|| format!("{base}/media/{media_id}"));
    let omit_size = state.omit_file_size_ids.lock().await.contains(&media_id);
    let mut payload = json!({
        "id": media_id,
        "url": url,
        "mime_type": mime,
    });
    if !omit_size {
        payload["file_size"] = json!(bytes.len());
    }
    Json(payload).into_response()
}

async fn mock_media_download(
    State(state): State<MockWhatsAppState>,
    Path(media_id): Path<String>,
) -> impl IntoResponse {
    state.media_download_calls.fetch_add(1, Ordering::SeqCst);
    let guard = state.media_blobs.lock().await;
    let Some((mime, bytes)) = guard.get(&media_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let response_mime = state
        .override_download_mimes
        .lock()
        .await
        .get(&media_id)
        .cloned()
        .unwrap_or_else(|| mime.clone());
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, response_mime)],
        bytes.clone(),
    )
        .into_response()
}

fn test_persistence(pool: sqlx::PgPool) -> Arc<PostgresPersistence> {
    Arc::new(PostgresPersistence::with_credential_cipher(
        pool,
        CredentialCipher::for_test(),
    ))
}

async fn setup_company(p: &PostgresPersistence, label: &str) -> (Uuid, Uuid) {
    let suffix = Uuid::new_v4().simple().to_string();
    let username = format!("{label}_{suffix}");
    let email = format!("{username}@example.test");
    let user = p.create_user(&username, &email, "hash").await.unwrap();
    let company = CompanyPersistence::create(
        p,
        user.id,
        CompanyWrite {
            name: format!("{label} Corp"),
            slug: format!("{label}-{}", &suffix[..8]),
            ..CompanyWrite::default()
        },
    )
    .await
    .unwrap();
    (company.id, user.id)
}

fn test_chat_http_for(base_url: &str) -> ChatHttpClient {
    ChatHttpClient::new(
        HttpDestinationPolicy::new([base_url.to_string()]).expect("valid local test origin"),
    )
}

fn test_whatsapp_config(
    base_url: &str,
    app_secret: Option<&str>,
    verify_token: Option<&str>,
    max_media_bytes: usize,
) -> Arc<WhatsAppAppConfig> {
    Arc::new(WhatsAppAppConfig::for_test(
        format!("{base_url}/v21.0"),
        app_secret.map(ToOwned::to_owned),
        verify_token.map(ToOwned::to_owned),
        max_media_bytes,
        vec!["127.0.0.1".into()],
        true,
    ))
}

fn build_whatsapp_service(
    p: &Arc<PostgresPersistence>,
    config: Arc<WhatsAppAppConfig>,
    base_url: &str,
) -> WhatsAppInstallationService {
    WhatsAppInstallationService::new(
        config.clone(),
        WhatsAppCloudClient::new(test_chat_http_for(base_url), config),
        p.clone(),
        p.clone(),
        p.clone(),
    )
}

fn build_thread_use_cases(p: &Arc<PostgresPersistence>) -> Arc<ThreadUseCases> {
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(WhatsAppRenderer::new()))
            .expect("register whatsapp renderer"),
    );
    Arc::new(ThreadUseCases::new(
        ThreadStores {
            threads: p.clone(),
            channels: p.clone(),
            companies: p.clone(),
            participants: p.clone(),
        },
        InboundIngestPorts {
            committer: p.clone(),
            correlation: p.clone(),
            bindings: p.clone(),
            standalone_deliveries: p.clone(),
        },
        renderers,
        Arc::new(ThreadSettings {
            max_spam_score: 5.0,
            mail_domain: "example.test".into(),
        }),
    ))
}

fn signed_whatsapp_headers(secret: &str, body: &[u8]) -> HeaderMap {
    let sig = compute_hmac_sha256_hex(secret.as_bytes(), body);
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-hub-signature-256",
        HeaderValue::from_str(&format!("sha256={sig}")).unwrap(),
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers
}

#[tokio::test]
async fn whatsapp_ingress_hmac_challenge_dedup_media_cap_and_customer_window_tracking() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let mock = MockWhatsAppState::new();
    let small_pdf = b"%PDF-1.4\nhello invoice\n".to_vec();
    let oversized_pdf = vec![b'X'; 4096];
    let streamed_oversized = vec![b'Y'; 2048];
    mock.media_blobs.lock().await.insert(
        "90001".into(),
        ("application/pdf".into(), small_pdf.clone()),
    );
    // Return parameterized `application/octet-stream; charset=binary` on download so MIME parameter
    // stripping + fallback to metadata `application/pdf` is verified end-to-end.
    mock.override_download_mimes.lock().await.insert(
        "90001".into(),
        "application/octet-stream; charset=binary".into(),
    );
    mock.media_blobs
        .lock()
        .await
        .insert("90002".into(), ("application/pdf".into(), oversized_pdf));
    // 90004 has allowed metadata MIME (`application/pdf`) but omits `file_size` and streams
    // 2048 bytes (> 1024-byte cap) so streaming `ChatHttpError::BodyTooLarge` is directly exercised.
    mock.media_blobs.lock().await.insert(
        "90004".into(),
        ("application/pdf".into(), streamed_oversized),
    );
    mock.omit_file_size_ids.lock().await.push("90004".into());
    // 90005 points at a non-allowlisted SSRF URL to verify permanent `dead_letter` refusal.
    mock.media_blobs.lock().await.insert(
        "90005".into(),
        ("application/pdf".into(), small_pdf.clone()),
    );
    mock.override_media_urls.lock().await.insert(
        "90005".into(),
        "http://169.254.169.254/latest/meta-data".into(),
    );
    let (base_url, server) = start_mock_whatsapp_server(mock.clone()).await;

    let app_secret = "wa-app-secret-ingress";
    let verify_token = "wa-verify-token-secret";
    // Cap media downloads at 1024 bytes so 90001 (23 bytes) succeeds and 90002 (4096 bytes) fails.
    let config = test_whatsapp_config(&base_url, Some(app_secret), Some(verify_token), 1024);
    let service = build_whatsapp_service(&p, config.clone(), &base_url);

    let (company_a, admin_a) = setup_company(&p, "wainga").await;
    let (company_b, admin_b) = setup_company(&p, "waingb").await;
    let public_desk = create_channel(
        &p,
        company_a,
        ChannelWrite {
            name: "Customer Support".into(),
            slug: "customer-support".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create public desk");

    let waba_id = "100200300400";
    let phone_number_id = "555666777888";
    mock.register_business_number(waba_id, phone_number_id, "EAAG-perm-token")
        .await;

    // Finding 01 #3: connecting proves control through Graph before anything is stored. A token
    // that does not manage the account, and a number outside it, are refused.
    for (token, phone) in [
        ("token-of-someone-else", phone_number_id),
        ("EAAG-perm-token", "555666777999"),
    ] {
        let refused = service
            .connect_installation(ConnectWhatsAppInstallationRequest {
                company_id: company_a,
                waba_id: waba_id.into(),
                phone_number_id: phone.into(),
                display_phone_number: None,
                display_name: "Unproven".into(),
                access_token: SecretString::from(token.to_string()),
                app_secret: SecretString::from(app_secret.to_string()),
                verify_token: SecretString::from(verify_token.to_string()),
                actor: CreationProvenance::user(admin_a),
            })
            .await
            .expect_err("an unproven business account must be refused");
        assert!(matches!(refused, AppError::BadRequest(_)), "{refused:?}");
    }
    assert!(
        p.list_installations(company_a).await.unwrap().is_empty(),
        "nothing is stored for an unproven account"
    );

    let installation = service
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company_a,
            waba_id: waba_id.into(),
            phone_number_id: phone_number_id.into(),
            display_phone_number: Some("+14155550100".into()),
            display_name: "Acme WhatsApp".into(),
            access_token: SecretString::from("EAAG-perm-token".to_string()),
            app_secret: SecretString::from(app_secret.to_string()),
            verify_token: SecretString::from(verify_token.to_string()),
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect("connect WhatsApp installation");

    // Cross-company WABA hijack: company B's token does not manage A's account, so the proof
    // refuses it before the installation key is even consulted.
    let hijack = service
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company_b,
            waba_id: waba_id.into(),
            phone_number_id: phone_number_id.into(),
            display_phone_number: None,
            display_name: "Hijack WABA".into(),
            access_token: SecretString::from("token-b".to_string()),
            app_secret: SecretString::from("secret-b".to_string()),
            verify_token: SecretString::from("verify-b".to_string()),
            actor: CreationProvenance::user(admin_b),
        })
        .await
        .expect_err("cross-company WABA hijack must fail");
    assert!(matches!(hijack, AppError::BadRequest(_)), "{hijack:?}");

    // Non-member from company B cannot start linking a WhatsApp number on company A.
    let non_member_err =
        issue_identity_link_code(p.as_ref(), company_a, admin_b, installation.id, Utc::now())
            .await
            .expect_err("non-member refused");
    assert!(matches!(non_member_err, AppError::Forbidden(_)));

    let binding = service
        .bind_phone_number(WhatsAppBindingRequest {
            company_id: company_a,
            installation_id: installation.id,
            target: AddressTarget::Desk(public_desk.id),
            phone_number_id: phone_number_id.into(),
            display_label: "Support WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: admin_a,
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect("bind WhatsApp phone number");

    // 1. GET hub challenge verification: wrong token -> 403, valid token -> 200 text/plain.
    let bad_challenge = handle_hub_challenge(
        &config,
        p.as_ref(),
        p.as_ref(),
        &WhatsAppHubQuery {
            mode: Some("subscribe".into()),
            verify_token: Some("wrong-token".into()),
            challenge: Some("123456789".into()),
            waba_id: None,
        },
    )
    .await;
    assert_eq!(bad_challenge.status(), StatusCode::FORBIDDEN);

    let ok_challenge = handle_hub_challenge(
        &config,
        p.as_ref(),
        p.as_ref(),
        &WhatsAppHubQuery {
            mode: Some("subscribe".into()),
            verify_token: Some(verify_token.into()),
            challenge: Some("meta-challenge-9876".into()),
            waba_id: None,
        },
    )
    .await;
    assert_eq!(ok_challenge.status(), StatusCode::OK);
    assert_eq!(
        ok_challenge
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let ch_bytes = axum::body::to_bytes(ok_challenge.into_body(), 1024)
        .await
        .unwrap();
    assert_eq!(ch_bytes.as_ref(), b"meta-challenge-9876");

    // Per-installation `?waba_id=...` challenge verification and per-installation HMAC fallback
    // when global `app_secret`/`verify_token` env vars are unset.
    let per_install_config = test_whatsapp_config(&base_url, None, None, 1024);
    let per_install_challenge = handle_hub_challenge(
        &per_install_config,
        p.as_ref(),
        p.as_ref(),
        &WhatsAppHubQuery {
            mode: Some("subscribe".into()),
            verify_token: Some(verify_token.into()),
            challenge: Some("per-waba-challenge".into()),
            waba_id: Some(waba_id.into()),
        },
    )
    .await;
    assert_eq!(per_install_challenge.status(), StatusCode::OK);
    assert_eq!(
        per_install_challenge
            .headers()
            .get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );

    // Bind a Members-only desk on a second phone number to verify preflight rejects unauthorized
    // senders BEFORE downloading media bytes.
    let private_desk = create_channel(
        &p,
        company_a,
        ChannelWrite {
            name: "Private WA Desk".into(),
            slug: "private-wa-desk".into(),
            participant_emails: Some(vec![]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create private desk");
    let private_phone_number_id = "555666777999";
    let _private_binding = service
        .bind_phone_number(WhatsAppBindingRequest {
            company_id: company_a,
            installation_id: installation.id,
            target: AddressTarget::Desk(private_desk.id),
            phone_number_id: private_phone_number_id.into(),
            display_label: "Private WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: admin_a,
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect("bind private phone number");

    // 2. POST HMAC verification: invalid signature on malformed JSON returns 401 BEFORE parsing.
    let monitor = Arc::new(InMemoryMonitor::new());
    let wakeups = InboundEventWakeups::new();
    let guard = WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), monitor);
    let verifier = WhatsAppWebhookVerifier::new(config.clone(), p.clone(), p.clone());
    let now = Utc::now();
    // Meta stamps each message; the customer-care window must run from it (finding 01 #10).
    let customer_sent_at = now - chrono::Duration::hours(2);
    let customer_sent_ts = customer_sent_at.timestamp().to_string();

    let bad_headers = signed_whatsapp_headers("wrong-secret", b"{malformed-json");
    let bad_resp = guard
        .admit_at(&verifier, &bad_headers, Body::from("{malformed-json"), now)
        .await;
    assert_eq!(bad_resp.status(), StatusCode::UNAUTHORIZED);

    // 3. Admit valid text message TWICE (duplicate wamid) + valid PDF + oversized PDF + HTML MIME.
    let customer_wa_id = "14155550123";
    let make_wa_event = |msg: Value| {
        serde_json::to_vec(&json!({
            "object": "whatsapp_business_account",
            "entry": [{
                "id": waba_id,
                "changes": [{
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": phone_number_id },
                        "messages": [msg]
                    }
                }]
            }]
        }))
        .unwrap()
    };

    let msg_text = make_wa_event(json!({
        "id": "wamid.IN_001",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "type": "text",
        "text": { "body": "Hi, can you check order #1234?" }
    }));
    let msg_pdf_ok = make_wa_event(json!({
        "id": "wamid.IN_002",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "context": { "id": "wamid.IN_001" },
        "type": "document",
        "document": {
            "id": "90001",
            "mime_type": "application/pdf",
            "filename": "invoice-1234.pdf",
            "caption": "Here is my invoice"
        }
    }));
    let msg_pdf_too_big = make_wa_event(json!({
        "id": "wamid.IN_003",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "type": "document",
        "document": {
            "id": "90002",
            "mime_type": "application/pdf",
            "filename": "huge.pdf"
        }
    }));
    let msg_html_disallowed = make_wa_event(json!({
        "id": "wamid.IN_004",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "type": "document",
        "document": {
            "id": "90003",
            "mime_type": "text/html",
            "filename": "exploit.html"
        }
    }));
    let msg_streamed_oversized = make_wa_event(json!({
        "id": "wamid.IN_005",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "type": "document",
        "document": {
            "id": "90004",
            "mime_type": "application/pdf",
            "filename": "streamed-huge.pdf"
        }
    }));
    let msg_ssrf_media = make_wa_event(json!({
        "id": "wamid.IN_006",
        "from": customer_wa_id,
        "timestamp": customer_sent_ts,
        "type": "document",
        "document": {
            "id": "90005",
            "mime_type": "application/pdf",
            "filename": "ssrf.pdf"
        }
    }));
    let msg_private_outsider_media = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": private_phone_number_id },
                    "messages": [{
                        "id": "wamid.IN_PRIV_001",
                        "from": "14155550999",
                        "type": "document",
                        "document": {
                            "id": "90001",
                            "mime_type": "application/pdf",
                            "filename": "outsider.pdf"
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    // F1: Multi-message + mixed `statuses[]` batched webhook across multiple `changes[]`,
    // followed by an overlapping redelivery batch.
    let batched_webhook = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [
                {
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": phone_number_id },
                        "messages": [
                            {
                                "id": "wamid.BATCH_1",
                                "from": customer_wa_id,
                                "timestamp": customer_sent_ts,
                                "type": "text",
                                "text": { "body": "Batch item one" }
                            },
                            {
                                "id": "wamid.BATCH_2",
                                "from": customer_wa_id,
                                "timestamp": customer_sent_ts,
                                "type": "text",
                                "text": { "body": "Batch item two" }
                            }
                        ],
                        "statuses": [{
                            "id": "wamid.BATCH_STATUS_1",
                            "status": "sent",
                            "timestamp": now.timestamp().to_string(),
                            "recipient_id": customer_wa_id
                        }]
                    }
                },
                {
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": phone_number_id },
                        "messages": [{
                            "id": "wamid.BATCH_3",
                            "from": customer_wa_id,
                            "timestamp": customer_sent_ts,
                            "type": "text",
                            "text": { "body": "Batch item three" }
                        }]
                    }
                }
            ]
        }]
    }))
    .unwrap();
    let overlapping_batch_redelivery = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_number_id },
                    "messages": [
                        {
                            "id": "wamid.BATCH_2",
                            "from": customer_wa_id,
                            "timestamp": customer_sent_ts,
                            "type": "text",
                            "text": { "body": "Batch item two" }
                        },
                        {
                            "id": "wamid.BATCH_3",
                            "from": customer_wa_id,
                            "timestamp": customer_sent_ts,
                            "type": "text",
                            "text": { "body": "Batch item three" }
                        }
                    ]
                }
            }]
        }]
    }))
    .unwrap();

    // Post `wamid.IN_001` twice to verify deduplication, plus media edge cases and batched events.
    for body in [
        msg_text.clone(),
        msg_text,
        msg_pdf_ok,
        msg_pdf_too_big,
        msg_html_disallowed,
        msg_streamed_oversized,
        msg_ssrf_media,
        msg_private_outsider_media,
        batched_webhook,
    ] {
        let headers = signed_whatsapp_headers(app_secret, &body);
        let resp = guard
            .admit_at(&verifier, &headers, Body::from(body), now)
            .await;
        assert_eq!(resp.status(), StatusCode::OK);
    }

    // Verify per-installation `WebhookSigningSecret` lookup when global `app_secret` is unset.
    let per_install_verifier =
        WhatsAppWebhookVerifier::new(per_install_config, p.clone(), p.clone());
    let overlap_headers = signed_whatsapp_headers(app_secret, &overlapping_batch_redelivery);
    let overlap_resp = guard
        .admit_at(
            &per_install_verifier,
            &overlap_headers,
            Body::from(overlapping_batch_redelivery),
            now,
        )
        .await;
    assert_eq!(overlap_resp.status(), StatusCode::OK);

    let storage = Arc::new(InMemoryFileStorage::default());
    let wa_client = WhatsAppCloudClient::new(test_chat_http_for(&base_url), config.clone());
    let decoder = Arc::new(WhatsAppInboundDecoder::new(
        wa_client,
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        Some(storage.clone()),
        build_thread_use_cases(&p),
    ));
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(decoder)
            .expect("register whatsapp decoder"),
    );
    let worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));
    let (_tx, rx) = broadcast::channel(1);
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    // Duplicate `wamid.IN_001` produced exactly 1 `inbound_events` row and 2 total messages on 1 thread
    // (wamid.IN_001 + wamid.IN_002 with bridged PDF attachment).
    let thread_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM threads WHERE channel_id = $1")
            .bind(public_desk.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(thread_count, 1);

    let msg_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM external_messages WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_a)
    .bind(binding.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        msg_count, 5,
        "wamid.IN_001, wamid.IN_002, and all 3 batched messages (BATCH_1..BATCH_3) must commit with zero duplicates"
    );

    // F1: Mixed status in the batched webhook was also admitted and processed independently.
    let batch_status_state: String = sqlx::query_scalar(
        "SELECT status FROM inbound_events WHERE external_event_key = 'wa:555666777888:status:wamid.BATCH_STATUS_1:sent'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(batch_status_state, "ignored");

    // Verify `last_inbound_customer_message_at` was updated on `external_threads`.
    let thread_key = ExternalThreadKey::parse("+14155550123").unwrap();
    let last_inbound = p
        .last_inbound_customer_message_at(company_a, binding.id, &thread_key)
        .await
        .expect("read customer care window timestamp");
    assert_eq!(
        last_inbound.map(|at| at.timestamp()),
        Some(customer_sent_at.timestamp()),
        "the window must start at the customer's message time, not when it was processed"
    );

    // Finding 01 #2: a member links their WhatsApp number by sending their one-time code from it
    // to the business number. The code is redeemed before routing and never stored as a message.
    let issued =
        issue_identity_link_code(p.as_ref(), company_a, admin_a, installation.id, Utc::now())
            .await
            .unwrap();
    let link_msg = make_wa_event(json!({
        "id": "wamid.LINK_1",
        "from": "14155550555",
        "timestamp": customer_sent_ts,
        "type": "text",
        "text": { "body": issued.code.as_str() }
    }));
    let link_headers = signed_whatsapp_headers(app_secret, &link_msg);
    assert_eq!(
        guard
            .admit_at(&verifier, &link_headers, Body::from(link_msg), now)
            .await
            .status(),
        StatusCode::OK
    );
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}
    let linked: Vec<String> = p
        .list_verified_identities_for_user(company_a, admin_a)
        .await
        .unwrap()
        .into_iter()
        .filter(|identity| identity.transport == TransportKind::WhatsApp)
        .map(|identity| identity.subject.as_str().to_string())
        .collect();
    assert_eq!(linked, vec!["+14155550555".to_string()]);
    let after_link: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM external_messages WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_a)
    .bind(binding.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(after_link, 5, "the link code is not stored as a message");

    // F2: A `TrustedApplication` commit on a brand-new external thread MUST NOT open or extend
    // the WhatsApp 24-hour customer-care window.
    let internal_thread_key = ExternalThreadKey::parse("+14155550888").unwrap();
    let thread_use_cases = build_thread_use_cases(&p);
    let internal_draft = InboundDraft {
        sent_at: None,
        author_display: None,
        direct_parent_message_key: None,
        event_key: None,
        message_key: ExternalMessageKey::parse("wamid.INTERNAL_APP_1").unwrap(),
        thread_key: internal_thread_key.clone(),
        reply_message_keys: BoundedVec::empty(),
        reply_thread_keys: BoundedVec::empty(),
        author: QualifiedIdentity::new(
            TransportKind::WhatsApp,
            IdentityNamespace::parse(waba_id).unwrap(),
            IdentitySubject::parse("+14155550888").unwrap(),
        ),
        addressed: BoundedVec::empty(),
        content: CanonicalContent::parse("Internal Note", "System-originated note").unwrap(),
        attachments: BoundedVec::empty(),
        directives: IngressDirectives::default(),
        policy: IngressPolicyFacts::InstalledConversation,
        correlation_id: CorrelationId::new(),
        extension: crate::application::ports::thread::ProtocolExtension::None { version: 1 },
    };
    let InboundPreflight::Accepted(prepared_internal) = thread_use_cases
        .preflight_binding_inbound(&binding, internal_draft, ReplyDelivery::InAppOnly)
        .await
        .expect("preflight internal draft")
    else {
        panic!("expected internal draft preflight acceptance");
    };
    let mut internal_commit_req = prepared_internal.into_commit_request();
    internal_commit_req.origin = InboundOrigin::Application;
    p.commit_inbound(internal_commit_req)
        .await
        .expect("commit TrustedApplication message");
    assert!(
        p.last_inbound_customer_message_at(company_a, binding.id, &internal_thread_key)
            .await
            .expect("query internal thread window")
            .is_none(),
        "TrustedApplication commits must never open or extend last_inbound_customer_message_at"
    );

    // Verify valid PDF was hashed and stored in Private FileStorage; oversized, streamed-oversized,
    // HTML, and SSRF media were dead-lettered; private outsider media skipped download completely.
    let stored_objs = storage.objects.lock().await;
    assert_eq!(stored_objs.len(), 1, "only the bounded PDF must be stored");
    let (_, stored_bytes) = stored_objs.values().next().unwrap();
    assert_eq!(stored_bytes, &small_pdf);
    drop(stored_objs);

    assert_eq!(
        mock.media_download_calls.load(Ordering::SeqCst),
        2,
        "only valid 90001 and streaming-cap check 90004 should hit /media download; 90002/90003/90005/private-outsider must be refused before download"
    );

    for dead_key in [
        "wa:555666777888:msg:wamid.IN_003",
        "wa:555666777888:msg:wamid.IN_004",
        "wa:555666777888:msg:wamid.IN_005",
        "wa:555666777888:msg:wamid.IN_006",
    ] {
        let status: String =
            sqlx::query_scalar("SELECT status FROM inbound_events WHERE external_event_key = $1")
                .bind(dead_key)
                .fetch_one(&db.pool)
                .await
                .unwrap();
        assert_eq!(status, "dead_letter", "expected dead_letter for {dead_key}");
    }

    // Clean disconnect disables binding, deletes all 3 encrypted secrets, and revokes installation.
    let revoked = service
        .disconnect_installation(
            company_a,
            installation.id,
            CreationProvenance::user(admin_a),
        )
        .await
        .expect("disconnect WhatsApp installation");
    assert_eq!(revoked.status, InstallationStatus::Revoked);
    let b_after = p.get_binding(company_a, binding.id).await.unwrap().unwrap();
    assert_eq!(b_after.status, BindingStatus::Disabled);
    for kind in [
        IntegrationCredentialKind::BotAccessToken,
        IntegrationCredentialKind::WebhookSigningSecret,
        IntegrationCredentialKind::WebhookVerifyToken,
    ] {
        assert!(
            p.read_credential(&CredentialScope {
                company_id: company_a,
                installation_id: installation.id,
                transport: TransportKind::WhatsApp,
                kind,
            })
            .await
            .unwrap()
            .is_none()
        );
    }

    server.abort();
}

#[tokio::test]
async fn whatsapp_egress_window_guard_templates_interactive_approval_and_status_receipt_reconciliation()
 {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let pool = fixture.persistence().pool().clone();
    let p = test_persistence(pool.clone());
    let company_id = fixture.scope.company.as_uuid();
    let owner_id = fixture.admission.binding.target.actor.user_id();
    let reviewer_user_id = fixture.users[0];
    let prompt_id = InteractivePromptId::random();

    let mock = MockWhatsAppState::new();
    let (base_url, server) = start_mock_whatsapp_server(mock.clone()).await;
    let app_secret = "wa-app-secret-egress";
    let config = test_whatsapp_config(&base_url, Some(app_secret), Some("vt"), 1024 * 1024);
    let service = build_whatsapp_service(&p, config.clone(), &base_url);

    let waba_id = "200300400500";
    let phone_no_tpl = "600111222333";
    let phone_with_tpl = "600111222444";
    mock.register_business_number(waba_id, phone_no_tpl, "EAAG-egress-token")
        .await;
    let installation = service
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id,
            waba_id: waba_id.into(),
            phone_number_id: phone_no_tpl.into(),
            display_phone_number: Some("+14155550200".into()),
            display_name: "Egress WA".into(),
            access_token: SecretString::from("EAAG-egress-token".to_string()),
            app_secret: SecretString::from(app_secret.to_string()),
            verify_token: SecretString::from("vt".to_string()),
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("connect WhatsApp");

    let desk_no_tpl = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Approvals WA".into(),
            slug: "approvals-wa".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk_no_tpl");
    let desk_with_tpl = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Alerts WA".into(),
            slug: "alerts-wa".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk_with_tpl");

    let binding_no_tpl = service
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk_no_tpl.id),
            phone_number_id: phone_no_tpl.into(),
            display_label: "Approvals".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("bind no-template phone");

    let binding_with_tpl = service
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk_with_tpl.id),
            phone_number_id: phone_with_tpl.into(),
            display_label: "Alerts".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates {
                approval_needed: Some(WhatsAppTemplateSpec {
                    name: "approval_needed".into(),
                    language_code: "en_US".into(),
                }),
                case_update: Some(WhatsAppTemplateSpec {
                    name: "case_update".into(),
                    language_code: "en_US".into(),
                }),
                default_template: None,
            },
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("bind template phone");

    // Link reviewer phone number `+14155550777`.
    let reviewer_phone = "+14155550777";
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user_id,
        installation.id,
        reviewer_phone,
    )
    .await
    .expect("link reviewer phone");

    // Wire inbound + egress workers.
    let wa_client = WhatsAppCloudClient::new(test_chat_http_for(&base_url), config.clone());
    let renderer = Arc::new(WhatsAppRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(renderer.clone())
            .expect("register whatsapp renderer"),
    );
    let composer = DeliveryComposer::new(renderers, p.clone());
    let fast_policy = TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let engine = Arc::new(ChatDeliveryEngine::new(
        WhatsAppEgressClient::new(wa_client.clone(), p.clone(), p.clone(), p.clone()),
        Arc::new(ChatRateLimiter::new(fast_policy, fast_policy)),
    ));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(renderer, engine)
            .expect("register whatsapp transport"),
    );
    let delivery_worker = DeliveryWorker::new(p.clone(), registry);

    let wakeups = InboundEventWakeups::new();
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(WhatsAppInboundDecoder::new(
                wa_client,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                None,
                build_thread_use_cases(&p),
            )))
            .expect("register whatsapp decoder"),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups.clone())
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let guard = WebhookAdmissionGuard::new(p.clone(), wakeups, Arc::new(InMemoryMonitor::new()));
    let verifier = WhatsAppWebhookVerifier::new(config.clone(), p.clone(), p.clone());

    let now = Utc::now();
    let (_tx, mut drx) = broadcast::channel(1);
    let (_itx, irx) = broadcast::channel(1);

    let seed_msg = |byte: u8| {
        let pool = pool.clone();
        async move {
            let author_principal: Uuid = sqlx::query_scalar(
                "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2",
            )
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(&pool)
            .await
            .unwrap();
            let id = Uuid::now_v7();
            sqlx::query(
                r#"INSERT INTO messages (
                       id, company_id, author_principal_id, subject, clean_text_body,
                       direction, role, content_exact, correlation_id, content_hash, audience
                   ) VALUES ($1, $2, $3, 'WA Out', 'hello', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
            )
            .bind(id)
            .bind(company_id)
            .bind(author_principal)
            .bind(Uuid::new_v4())
            .bind(vec![byte; 32])
            .execute(&pool)
            .await
            .unwrap();
            CanonicalMessageId::new(id)
        }
    };

    // 1. OUTSIDE 24h window (no prior inbound message) on `binding_no_tpl`:
    //    MUST fail fast with `WindowExpiredTemplateRequired` and ZERO outbound HTTP calls!
    let msg_expired = seed_msg(1).await;
    let c_exp = CanonicalContent::parse("Update", "Checking in").unwrap();
    let d_exp = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk_no_tpl.id),
            message_id: msg_expired,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("wa-exp:{}", Uuid::new_v4()),
            content: &c_exp,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::WhatsApp,
                installation_id: installation.id,
                binding_id: binding_no_tpl.id,
                external_endpoint_key: ExternalEndpointKey::parse(phone_no_tpl).unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = pool.begin().await.unwrap();
        insert_delivery_on(&mut tx, &d_exp.delivery).await.unwrap();
        tx.commit().await.unwrap();
    }
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let (exp_status, exp_class): (String, Option<String>) =
        sqlx::query_as("SELECT status, last_error_class FROM message_deliveries WHERE id = $1")
            .bind(d_exp.delivery.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(exp_status, DeliveryStatus::DeadLetter.as_str());
    assert_eq!(
        exp_class.as_deref(),
        Some(FailureClass::WindowExpiredTemplateRequired.as_str())
    );
    assert_eq!(
        mock.send_calls.load(Ordering::SeqCst),
        0,
        "expired 24h window without template must fail fast with ZERO HTTP calls"
    );

    // 2. OUTSIDE 24h window on `binding_with_tpl`: sends approved Meta Message Template (`case_update`)!
    let msg_tpl = seed_msg(2).await;
    let c_tpl = CanonicalContent::parse("Update", "Case #42 resolved").unwrap();
    let d_tpl = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk_with_tpl.id),
            message_id: msg_tpl,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("wa-tpl:{}", Uuid::new_v4()),
            content: &c_tpl,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::WhatsApp,
                installation_id: installation.id,
                binding_id: binding_with_tpl.id,
                external_endpoint_key: ExternalEndpointKey::parse(phone_with_tpl).unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = pool.begin().await.unwrap();
        insert_delivery_on(&mut tx, &d_tpl.delivery).await.unwrap();
        tx.commit().await.unwrap();
    }
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    assert_eq!(mock.send_calls.load(Ordering::SeqCst), 1);
    {
        let sent = mock.sent_payloads.lock().await;
        assert_eq!(sent[0]["type"], "template");
        assert_eq!(sent[0]["template"]["name"], "case_update");
        assert_eq!(sent[0]["template"]["language"]["code"], "en_US");
    }

    // 3. OPEN 24h window via real inbound WhatsApp message from reviewer -> inside 24h sends
    //    free-form text + Interactive Reply Buttons (`accept` / `revise`) settling `decision.human`!
    let open_window_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "messages": [{
                        "id": "wamid.OPEN_WIN_1",
                        "from": "14155550777",
                        "type": "text",
                        "text": { "body": "Ready to review approvals" }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &open_window_body),
            Body::from(open_window_body),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    // Send Interactive Reply Buttons prompt inside the open 24h window.
    let prompt = InteractivePrompt::parse(
        prompt_id,
        InteractivePromptKind::HumanDecision,
        "Approve Release",
        "Deploy open_bots v2.4?",
        vec![],
        vec![
            InteractiveAction::parse("accept", "Approve", InteractiveActionStyle::Primary, false)
                .unwrap(),
            InteractiveAction::parse("revise", "Reject", InteractiveActionStyle::Danger, false)
                .unwrap(),
        ],
        Some(InteractiveDecisionBinding {
            decision_id: pending.decision.0,
            expected_revision: pending.revision,
            expected_artifact: pending.artifact_digest.clone(),
        }),
    )
    .unwrap();
    let msg_btn = seed_msg(3).await;
    let c_btn = CanonicalContent::parse("Approval", "Deploy open_bots v2.4?").unwrap();
    let d_btn = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk_no_tpl.id),
            message_id: msg_btn,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("wa-btn:{}", Uuid::new_v4()),
            content: &c_btn,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::WhatsApp,
                installation_id: installation.id,
                binding_id: binding_no_tpl.id,
                external_endpoint_key: ExternalEndpointKey::parse(phone_no_tpl).unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
                reply_to_message_key: None,
                interactive_prompt: Some(prompt),
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = pool.begin().await.unwrap();
        insert_delivery_on(&mut tx, &d_btn.delivery).await.unwrap();
        tx.commit().await.unwrap();
    }
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let prompt_wamid = {
        let sent = mock.sent_payloads.lock().await;
        let last = sent.last().unwrap();
        assert_eq!(last["type"], "interactive");
        assert_eq!(last["interactive"]["type"], "button");
        assert_eq!(
            last["interactive"]["action"]["buttons"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        last["_wamid"].as_str().unwrap().to_string()
    };

    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: binding_no_tpl.id,
        transport: TransportKind::WhatsApp,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(
            InteractiveDecisionBinding::parse(
                pending.decision.0,
                pending.revision,
                pending.artifact_digest.clone(),
            )
            .unwrap(),
        ),
        external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
        external_message_key: ExternalMessageKey::parse(&prompt_wamid).unwrap(),
    })
    .await
    .unwrap();

    // Unlinked WhatsApp sender tapping "Approve" MUST NOT settle the decision.
    let unlinked_click = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "messages": [{
                        "id": "wamid.BTN_CLICK_UNLINKED",
                        "from": "14155550999",
                        "context": { "id": prompt_wamid },
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": {
                                "id": format!("ob1:{}:accept", prompt_id.as_uuid()),
                                "title": "Approve"
                            }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &unlinked_click),
            Body::from(unlinked_click),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let choice_before: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        choice_before.is_none(),
        "unlinked WhatsApp sender must not settle decision"
    );

    // Linked reviewer taps "Approve" button -> settles `decision.human`!
    let button_click = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "messages": [{
                        "id": "wamid.BTN_CLICK_1",
                        "from": "14155550777",
                        "context": { "id": prompt_wamid },
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": {
                                "id": format!("ob1:{}:accept", prompt_id.as_uuid()),
                                "title": "Approve"
                            }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &button_click),
            Body::from(button_click),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    // Duplicate click on the already-settled prompt is recorded cleanly as `already_settled`.
    let dup_click = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "messages": [{
                        "id": "wamid.BTN_CLICK_DUP",
                        "from": "14155550777",
                        "context": { "id": prompt_wamid },
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": {
                                "id": format!("ob1:{}:revise", prompt_id.as_uuid()),
                                "title": "Reject"
                            }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &dup_click),
            Body::from(dup_click),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let audit_outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM interactive_callback_audits WHERE company_id = $1 AND prompt_id = $2 ORDER BY created_at ASC, id ASC",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        audit_outcomes,
        vec![
            "unlinked_actor".to_string(),
            "settled".to_string(),
            "already_settled".to_string(),
        ]
    );

    let dec_choice: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(dec_choice.as_deref(), Some("accept"));

    // Drain the enqueued settled confirmation notification delivery from step 3.
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    {
        let sent = mock.sent_payloads.lock().await;
        let last = sent.last().unwrap();
        assert_eq!(last["type"], "text");
        assert!(
            last["text"]["body"]
                .as_str()
                .unwrap_or_default()
                .contains("Settled"),
            "expected settled confirmation text, got: {last}"
        );
    }

    // 4. Status callback (`statuses[]`) reconciles `outcome_unknown` delivery by
    //    `biz_opaque_callback_data` + `wamid` with ZERO duplicate sends!
    let msg_ambig = seed_msg(4).await;
    let c_ambig = CanonicalContent::parse("Reply", "Free-form reply inside 24h").unwrap();
    let d_ambig = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk_no_tpl.id),
            message_id: msg_ambig,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("wa-ambig:{}", Uuid::new_v4()),
            content: &c_ambig,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::WhatsApp,
                installation_id: installation.id,
                binding_id: binding_no_tpl.id,
                external_endpoint_key: ExternalEndpointKey::parse(phone_no_tpl).unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = pool.begin().await.unwrap();
        insert_delivery_on(&mut tx, &d_ambig.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let sends_before_ambig = mock.send_calls.load(Ordering::SeqCst);
    mock.fail_next_send_503_after_record
        .store(true, Ordering::SeqCst);
    assert_eq!(delivery_worker.drain_once(&mut drx).await.unwrap(), 1);
    assert_eq!(
        mock.send_calls.load(Ordering::SeqCst),
        sends_before_ambig + 1
    );

    let ambig_status: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(d_ambig.delivery.id.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(ambig_status, DeliveryStatus::OutcomeUnknown.as_str());

    let opaque = encode_whatsapp_opaque_data(d_ambig.delivery.id, PartIndex::new(0));
    let status_webhook = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "statuses": [{
                        "id": "wamid.RECONCILED_DELIVERED_1",
                        "status": "delivered",
                        "timestamp": now.timestamp().to_string(),
                        "recipient_id": "14155550777",
                        "biz_opaque_callback_data": opaque,
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &status_webhook),
            Body::from(status_webhook),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let (final_status, provider_key): (String, Option<String>) = sqlx::query_as(
        "SELECT d.status, p.provider_message_key FROM message_deliveries d JOIN message_delivery_parts p ON p.delivery_id = d.id WHERE d.id = $1",
    )
    .bind(d_ambig.delivery.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(final_status, DeliveryStatus::Delivered.as_str());
    assert_eq!(
        provider_key.as_deref(),
        Some("wamid.RECONCILED_DELIVERED_1")
    );
    assert_eq!(
        mock.send_calls.load(Ordering::SeqCst),
        sends_before_ambig + 1,
        "status webhook reconciliation must never duplicate outbound sends"
    );

    // Confirm the status webhook event was recorded cleanly as `delivery_confirmation`.
    let status_reason: Option<String> = sqlx::query_scalar(
        "SELECT ignore_reason FROM inbound_events WHERE external_event_key = 'wa:600111222333:status:wamid.RECONCILED_DELIVERED_1:delivered'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status_reason.as_deref(), Some("delivery_confirmation"));

    // F3: Multi-byte UTF-8 failure detail (>512 bytes) in a `failed` status receipt is truncated
    // safely on a UTF-8 char boundary <= 512 bytes without failing the DB update.
    let long_emoji_error = "🚨".repeat(300); // 1,200 UTF-8 bytes
    let failed_status_webhook = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": waba_id,
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": phone_no_tpl },
                    "statuses": [{
                        "id": "wamid.RECONCILED_DELIVERED_1",
                        "status": "failed",
                        "timestamp": now.timestamp().to_string(),
                        "recipient_id": "14155550777",
                        "biz_opaque_callback_data": opaque,
                        "errors": [{ "code": 131047, "title": long_emoji_error }]
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &signed_whatsapp_headers(app_secret, &failed_status_webhook),
            Body::from(failed_status_webhook),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    let stored_err_detail: Option<String> = sqlx::query_scalar(
        "SELECT last_error_detail FROM message_delivery_parts WHERE delivery_id = $1",
    )
    .bind(d_ambig.delivery.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let err_detail = stored_err_detail.expect("failed status receipt stores bounded error detail");
    assert_eq!(
        err_detail.len(),
        512,
        "300x 4-byte emoji must truncate cleanly to exact 512-byte UTF-8 boundary, got {} bytes",
        err_detail.len()
    );
    assert!(err_detail.starts_with('🚨'));

    // 5. Explicitly expire the 24h window (25h ago) and verify `binding_no_tpl` fails fast again!
    sqlx::query(
        "UPDATE external_threads SET last_inbound_customer_message_at = $1 WHERE company_id = $2 AND binding_id = $3",
    )
    .bind(now - ChronoDuration::hours(25))
    .bind(company_id)
    .bind(binding_no_tpl.id.as_uuid())
    .execute(&pool)
    .await
    .unwrap();

    let sends_before_expired_2 = mock.send_calls.load(Ordering::SeqCst);
    let msg_exp_2 = seed_msg(5).await;
    let d_exp_2 = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk_no_tpl.id),
            message_id: msg_exp_2,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("wa-exp2:{}", Uuid::new_v4()),
            content: &c_exp,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::WhatsApp,
                installation_id: installation.id,
                binding_id: binding_no_tpl.id,
                external_endpoint_key: ExternalEndpointKey::parse(phone_no_tpl).unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse(reviewer_phone).unwrap()),
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = pool.begin().await.unwrap();
        insert_delivery_on(&mut tx, &d_exp_2.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    assert_eq!(
        mock.send_calls.load(Ordering::SeqCst),
        sends_before_expired_2
    );

    server.abort();
}
