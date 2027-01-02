//! End-to-end B1 verification suite for `plan/fix-connections` p01 (AC1–AC7):
//!
//! - AC1: Real `decision.human` runs admitted from a bound Slack DM (both `Synchronous` and
//!   `Follow` reviewers) post Block Kit cards without proposal leakage, record
//!   `interactive_prompt_deliveries` on `complete_part`, settle on linked click, and refresh via
//!   `chat.update`.
//! - AC2: Real `decision.human` run admitted from a Teams channel posts an Adaptive Card to
//!   `{channel};messageid={root}`, records `interactive_prompt_deliveries`, settles on RS256-JWT
//!   invoke, burns link codes in `openbot_note`, and refreshes via `PUT .../activities/{id}`.
//! - AC3: Non-chat (manual/schedule, email-only), room, and `in_app_only` runs emit zero chat
//!   approval cards while preserving email notices where applicable.
//! - AC4: Dead-lettered card delivery writes 0 `interactive_prompt_deliveries` rows; reconciled
//!   `outcome_unknown` (`ConfirmedDelivered`, with `Some(key)` and fallback stored key) writes 1
//!   row; composite FK rejects mismatched `(company_id, delivery_id, binding_id, transport)`.
//! - AC5: Unlinked actors (and verified non-person principals) on Slack (`block_actions` incl.
//!   `opens_modal: true`), Teams (`invoke` HTTP body + malformed `from.aadObjectId` -> 400), and
//!   WhatsApp (in-window durable `SendText` + `delivery_wakeups` vs expired-window 0 HTTP calls).
//! - AC6: Slack `request_changes` modal (`views.open`, `modal_opened` ignore, terminal
//!   `expired_trigger_id` -> `dead_letter` on attempt 1, `view_submission` settlement with
//!   feedback, and link-code burning on both successful and failed/closed submissions).
//! - AC7: Competing linked clicks across Slack & Teams on two cards sharing one `prompt_id`
//!   settle exactly once and refresh both cards.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use base64::Engine as _;
use chrono::{Duration as ChronoDuration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Barrier, Mutex, Notify, broadcast};
use uuid::Uuid;

use super::super::message_tests::support::member;
use super::*;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::webhooks::{
            guard::WebhookAdmissionGuard,
            slack::{SlackWebhookEndpoint, SlackWebhookVerifier},
            teams::TeamsWebhookVerifier,
            whatsapp::WhatsAppWebhookVerifier,
        },
        monitoring::InMemoryMonitor,
        persistence::{
            PostgresPersistence,
            credentials::CredentialCipher,
            test_support::{create_channel, department_use_cases, link_chat_account},
        },
        protocols::{
            chat_kit::{ChatHttpClient, ChatInteractiveHintResponder, compute_hmac_sha256_hex},
            email::EmailRenderer,
            slack::{
                SlackApiClient, SlackAppConfig, SlackBindingRequest, SlackConversationInfo,
                SlackEgressClient, SlackInboundDecoder, SlackInstallationService,
                SlackOAuthStateCodec, SlackRenderer,
            },
            teams::{
                ConnectTeamsInstallationRequest, TeamsAppConfig, TeamsBindingRequest,
                TeamsBotConnectorClient, TeamsConsentStateCodec, TeamsEgressClient,
                TeamsInboundDecoder, TeamsInstallationService, TeamsJwtVerifier, TeamsRenderer,
            },
            whatsapp::{
                ConnectWhatsAppInstallationRequest, WhatsAppAppConfig, WhatsAppBindingRequest,
                WhatsAppBindingTemplates, WhatsAppCloudClient, WhatsAppEgressClient,
                WhatsAppInboundDecoder, WhatsAppInstallationService, WhatsAppRenderer,
            },
        },
    },
    application::{
        ports::{
            channel::{ChannelPersistence, ChannelWrite, RoomCreate},
            department::{DepartmentRoleAssignment, DepartmentWrite},
            participant::{LinkCodeRedemption, ParticipantIdentityLinker},
            thread::ThreadPersistence,
        },
        services::{
            delivery_worker::DeliveryWorker,
            inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        },
        settings::ThreadSettings,
        transport::{
            CanonicalContent, ChatDeliveryContext, DeliveryComposer, DeliveryContext,
            DeliveryRequest, InboundEventDecoderRegistry, TransportRegistry, TransportRenderers,
            chat_kit::{
                ChatDeliveryEngine, ChatDeliveryReconciler, ChatRateLimiter, ChatReconcileOutcome,
                ChatReconcileSettlement, CustomerCareWindowStore, InteractiveCallbackRouter,
                InteractivePromptDeliveryStore, NewInteractivePromptDelivery, ReconcileAuthority,
                TokenBucketPolicy, UNLINKED_ACTOR_APPROVAL_HINT,
                identity_link::issue_identity_link_code,
            },
        },
        use_cases::{
            integration::{
                CredentialScope, InstallationCredentialStore, InstallationPersistence,
                InstallationWrite,
            },
            thread::{InboundIngestPorts, ThreadStores, ThreadUseCases},
        },
        workflow::{
            DeliveryPolicy,
            activation::{ActivationRequest, WorkflowJobId},
            decisions::{DecisionNotices, WorkflowDecisions},
            http::HttpOrigin,
            message_admission::{MESSAGE_INTENT_PAGE, MessageAdmissions, MessageIntentWorkerId},
        },
    },
    domain::workflow::MessageTrigger,
    entities::{
        address::AddressTarget,
        correlation::CorrelationId,
        creation::CreationProvenance,
        department::{DepartmentId, DepartmentRole},
        message::CanonicalMessageId,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, ChannelBindingId, DeliveryId,
            DeliveryPartId, DeliveryPurpose, ExternalConversationKind, ExternalEndpointKey,
            ExternalMessageKey, ExternalTenantKey, ExternalThreadKey, IdentityNamespace,
            IdentitySubject, IntegrationCredentialKind, IntegrationInstallation, InteractiveAction,
            InteractiveActionStyle, InteractiveDecisionBinding, InteractivePrompt,
            InteractivePromptDeliveryStatus, InteractivePromptId, InteractivePromptKind,
            PrincipalId, QualifiedIdentity, TransportKind,
        },
        value_objects::EmailAddress,
    },
};

// Throwaway test-only RSA-2048 fixture (DER base64, zero PEM headers) for RS256 Teams JWTs.
const TEST_RSA_KID: &str = "fxc-p01-teams-kid-1";
const TEST_RSA_N: &str = "z_mGO7MLclbvU5JhUCEKhlFEQ-lUnWcp8Bhvvv_cxdQcgEsCu5dnJXGg6uVb6jX475_VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr--818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37_nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat-gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO-l4i81GJZyFcVz3u4dGSB-amkK_Z0_eTfI2dduUFW11i-FXrw7rqQRaKw";
const TEST_RSA_E: &str = "AQAB";
const TEST_RSA_DER_B64: &str = "MIIEowIBAAKCAQEAz/mGO7MLclbvU5JhUCEKhlFEQ+lUnWcp8Bhvvv/cxdQcgEsCu5dnJXGg6uVb6jX475/VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr++818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37/nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat+gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO+l4i81GJZyFcVz3u4dGSB+amkK/Z0/eTfI2dduUFW11i+FXrw7rqQRaKwIDAQABAoIBAQCrfx17uSblQF7V0U1BoB1nqTfbsFq/+UQR4nSzUZWh5EkkWbaFLlI2BD8ns75ZoewG3QvtuU/7nkedXXbfAXFNQtMSYuJJNGQyBVbRcKO+9dQzRNw0xjVgoLhlwgjDuvPzCMs80oLvOQJyyMvMRJgbrWa81olUO5BxvunomDMIW2s8Bgm60ykou3IBzpgdHdcEE5ONXcbQC7RBiuw45vsRVz0VMVWdHfPih66T/jYzKxpKvemxx8PUWcNei1rmOVMB+xdRjS3g1j+uf5YB8FUurEeG3Vm88jC14U0KcWMxlT7Dk4mxDn+UiiA9AkA4ehgzTwvDb6t4MJa1M2ixBbIxAoGBAO94iP0os7j1KbwqM1KXARgUHFZ24NNN6DOFdvj7Gs/FpJlKG2GnFWyRd5ZnRov0JZvvj9gOYgTrGitPz/FZK58OMlLItQxckFk1Vb4B0ZLSZhB/UkCdHMj+fPha9GoGK8Ic4IB2xzNArTD9PLp3wAc2t6ccfZ97ZGk3hQS3XtXPAoGBAN5Uc1WX7lISSOraQtcetLkWoo8hEk3ZlgpmYMvxIpvsO1myJgFWunXTNFEAEsvpM96GUJ5klQ/h8Xv8B9gVxR7Qiefs/vDRD+24aPNI8ThswCn+0szv2dZi1OsLTlUGtSw3r3RY19seYcH1JwU0FT9WJaUXDFvDhSHAVlNYPWjlAoGAdR4KQWYKn8anZrNs7lOT4WbUhSUWx8EucyQvD44fisYqvh2UTqocvEBYsGJKCmCZlC4Rt6UxIx6oac5a8LqfruaOjhZDFYyfvEFtccQJ7zifWioq3Bb64QI1tHEnYEMsW38r/SgaPGLBUVhIvxmZ/O0x3LT+a2U5sovIronQA9kCgYAVguxJ2tJnRHejqYyQDduEkQkXeiawO55F0VQKR4GGvpubeR4uQPr3jYDhWXV4H08yd6JzQN4fVEguK9uCb9DLw3ekZgzgtgmpgY8+As+8GuGY7pvs0kQsdxGM0GI63dRHu/eQ9UulWtIwlwy4dyqbHzWzPIConElUU6zGkaIXdQKBgEZWMBjH06YNJhJ1yagGTTBL2mUzFo2/nwSveg5TJvpJ5kUCu41VZkRjkxWgdrQ3cgk7uTD3OFs8qr5PoknS43SVBuqv3FHpbhtkGJb4uEDmo0qPOsRRVxFdVFyPZweVVaW7JBXloWBIihyiryGLNKJXbXPnBw9KvHs1i/AmdZRE";
pub(super) const TEST_TEAMS_APP_ID: &str = "11111111-2222-3333-4444-555555555555";
const TEST_TEAMS_ISSUER: &str = "https://api.botframework.com";

#[derive(Serialize)]
struct BotJwtClaims {
    iss: String,
    aud: String,
    exp: i64,
    nbf: i64,
    serviceurl: String,
}

fn sign_teams_jwt(service_url: &str) -> String {
    let der = base64::engine::general_purpose::STANDARD
        .decode(TEST_RSA_DER_B64)
        .expect("decode RSA DER");
    let key = EncodingKey::from_rsa_der(&der);
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(TEST_RSA_KID.into());
    let now = Utc::now().timestamp();
    encode(
        &header,
        &BotJwtClaims {
            iss: TEST_TEAMS_ISSUER.into(),
            aud: TEST_TEAMS_APP_ID.into(),
            exp: now + 300,
            nbf: now - 30,
            serviceurl: service_url.to_string(),
        },
        &key,
    )
    .expect("sign Teams RS256 JWT")
}

pub(super) fn teams_auth_headers(service_url: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {}", sign_teams_jwt(service_url))).unwrap(),
    );
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers
}

pub(super) fn slack_signed_headers(
    secret: &str,
    ts: i64,
    body: &[u8],
    content_type: &'static str,
) -> HeaderMap {
    let mut base = format!("v0:{ts}:").into_bytes();
    base.extend_from_slice(body);
    let sig = compute_hmac_sha256_hex(secret.as_bytes(), &base);
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-slack-request-timestamp",
        HeaderValue::from_str(&ts.to_string()).unwrap(),
    );
    headers.insert(
        "x-slack-signature",
        HeaderValue::from_str(&format!("v0={sig}")).unwrap(),
    );
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers
}

pub(super) fn wa_signed_headers(secret: &str, body: &[u8]) -> HeaderMap {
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

fn admitted_run_id(result: AdmissionResult) -> Uuid {
    match result {
        AdmissionResult::Created(id) | AdmissionResult::Replayed(id) => id.as_uuid(),
        other => panic!("expected admitted workflow run, got {other:?}"),
    }
}

#[derive(Clone)]
pub(super) struct MockProviderState {
    base_url: Arc<Mutex<String>>,
    slack_channels: Arc<Mutex<HashMap<String, SlackConversationInfo>>>,
    pub(super) slack_posts: Arc<Mutex<Vec<Value>>>,
    pub(super) slack_updates: Arc<Mutex<Vec<Value>>>,
    slack_views_open: Arc<Mutex<Vec<Value>>>,
    slack_response_urls: Arc<Mutex<Vec<Value>>>,
    slack_post_error: Arc<Mutex<Option<String>>>,
    slack_views_open_error: Arc<Mutex<Option<String>>>,
    pub(super) teams_posts: Arc<Mutex<Vec<Value>>>,
    pub(super) teams_updates: Arc<Mutex<Vec<Value>>>,
    pub(super) wa_posts: Arc<Mutex<Vec<Value>>>,
    seq: Arc<AtomicUsize>,
}

impl MockProviderState {
    pub(super) fn new() -> Self {
        Self {
            base_url: Arc::new(Mutex::new(String::new())),
            slack_channels: Arc::new(Mutex::new(HashMap::new())),
            slack_posts: Arc::new(Mutex::new(Vec::new())),
            slack_updates: Arc::new(Mutex::new(Vec::new())),
            slack_views_open: Arc::new(Mutex::new(Vec::new())),
            slack_response_urls: Arc::new(Mutex::new(Vec::new())),
            slack_post_error: Arc::new(Mutex::new(None)),
            slack_views_open_error: Arc::new(Mutex::new(None)),
            teams_posts: Arc::new(Mutex::new(Vec::new())),
            teams_updates: Arc::new(Mutex::new(Vec::new())),
            wa_posts: Arc::new(Mutex::new(Vec::new())),
            seq: Arc::new(AtomicUsize::new(1)),
        }
    }

    pub(super) async fn register_slack_dm(&self, id: &str) {
        self.slack_channels.lock().await.insert(
            id.into(),
            SlackConversationInfo {
                id: id.into(),
                name: id.into(),
                is_private: true,
                is_im: true,
                is_mpim: false,
                is_shared: false,
                is_ext_shared: false,
                is_org_shared: false,
                is_archived: false,
                num_members: 2,
            },
        );
    }

    pub(super) async fn register_slack_private_channel(&self, id: &str, name: &str) {
        self.slack_channels.lock().await.insert(
            id.into(),
            SlackConversationInfo {
                id: id.into(),
                name: name.into(),
                is_private: true,
                is_im: false,
                is_mpim: false,
                is_shared: false,
                is_ext_shared: false,
                is_org_shared: false,
                is_archived: false,
                num_members: 4,
            },
        );
    }
}

#[derive(Deserialize)]
struct SlackChannelQuery {
    channel: String,
}

pub(super) async fn start_mock_provider(
    state: MockProviderState,
) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/api/conversations.info", get(mock_slack_conv_info))
        .route("/api/chat.postMessage", post(mock_slack_post))
        .route("/api/chat.update", post(mock_slack_update))
        .route("/api/views.open", post(mock_slack_views_open))
        .route("/response/{*path}", post(mock_slack_response_url))
        .route("/openid/.well-known", get(mock_teams_openid))
        .route("/openid/jwks", get(mock_teams_jwks))
        .route("/oauth/{tenant_id}/token", post(mock_teams_token))
        .route(
            "/v3/conversations/{conv_id}/activities",
            post(mock_teams_post),
        )
        .route(
            "/v3/conversations/{conv_id}/activities/{act_id}",
            post(mock_teams_post_reply).put(mock_teams_put_update),
        )
        .route("/v21.0/{phone_number_id}/messages", post(mock_wa_post))
        .route(
            "/v21.0/{phone_number_id}/phone_numbers",
            get(mock_wa_business_numbers),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    *state.base_url.lock().await = base_url.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base_url, handle)
}

async fn mock_slack_conv_info(
    State(state): State<MockProviderState>,
    Query(q): Query<SlackChannelQuery>,
) -> impl IntoResponse {
    let guard = state.slack_channels.lock().await;
    let Some(info) = guard.get(&q.channel) else {
        return Json(json!({ "ok": false, "error": "channel_not_found" }));
    };
    Json(json!({
        "ok": true,
        "channel": {
            "id": info.id,
            "name": info.name,
            "is_private": info.is_private,
            "is_im": info.is_im,
            "is_mpim": info.is_mpim,
            "is_shared": info.is_shared,
            "is_ext_shared": info.is_ext_shared,
            "is_org_shared": info.is_org_shared,
            "is_archived": info.is_archived,
            "is_member": true,
            "num_members": info.num_members
        }
    }))
}

async fn mock_slack_post(
    State(state): State<MockProviderState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(code) = state.slack_post_error.lock().await.clone() {
        return (StatusCode::OK, Json(json!({ "ok": false, "error": code })));
    }
    let seq = state.seq.fetch_add(1, Ordering::SeqCst);
    let ts = format!("1735000000.{seq:06}");
    let mut rec = body.clone();
    rec["_ts"] = json!(ts);
    state.slack_posts.lock().await.push(rec);
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "channel": body["channel"], "ts": ts })),
    )
}

async fn mock_slack_update(
    State(state): State<MockProviderState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    state.slack_updates.lock().await.push(body.clone());
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "channel": body["channel"], "ts": body["ts"] })),
    )
}

async fn mock_slack_views_open(
    State(state): State<MockProviderState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    state.slack_views_open.lock().await.push(body);
    if let Some(code) = state.slack_views_open_error.lock().await.clone() {
        return (StatusCode::OK, Json(json!({ "ok": false, "error": code })));
    }
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "view": { "id": "V_OPENED_1" } })),
    )
}

async fn mock_slack_response_url(
    State(state): State<MockProviderState>,
    Path(path): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    body["_path"] = json!(path);
    state.slack_response_urls.lock().await.push(body);
    (StatusCode::OK, Json(json!({ "ok": true })))
}

async fn mock_teams_openid(State(state): State<MockProviderState>) -> impl IntoResponse {
    let base = state.base_url.lock().await.clone();
    Json(json!({
        "issuer": TEST_TEAMS_ISSUER,
        "jwks_uri": format!("{base}/openid/jwks")
    }))
}

async fn mock_teams_jwks() -> impl IntoResponse {
    Json(json!({
        "keys": [{
            "kty": "RSA",
            "kid": TEST_RSA_KID,
            "use": "sig",
            "n": TEST_RSA_N,
            "e": TEST_RSA_E
        }]
    }))
}

async fn mock_teams_token() -> impl IntoResponse {
    Json(json!({
        "token_type": "Bearer",
        "expires_in": 3600,
        "access_token": "mock-teams-token"
    }))
}

async fn mock_teams_post(
    State(state): State<MockProviderState>,
    Path(conv_id): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    let seq = state.seq.fetch_add(1, Ordering::SeqCst);
    let act_id = format!("teams-act-{seq}");
    body["_conv_id"] = json!(conv_id);
    body["_id"] = json!(act_id);
    state.teams_posts.lock().await.push(body);
    (StatusCode::CREATED, Json(json!({ "id": act_id })))
}

async fn mock_teams_post_reply(
    State(state): State<MockProviderState>,
    Path((conv_id, parent_id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    let seq = state.seq.fetch_add(1, Ordering::SeqCst);
    let act_id = format!("teams-reply-{seq}");
    body["_conv_id"] = json!(conv_id);
    body["_parent_id"] = json!(parent_id);
    body["_id"] = json!(act_id);
    state.teams_posts.lock().await.push(body);
    (StatusCode::CREATED, Json(json!({ "id": act_id })))
}

async fn mock_teams_put_update(
    State(state): State<MockProviderState>,
    Path((conv_id, act_id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    body["_conv_id"] = json!(conv_id);
    body["_id"] = json!(act_id);
    state.teams_updates.lock().await.push(body);
    (StatusCode::OK, Json(json!({ "id": act_id })))
}

async fn mock_wa_business_numbers(Path(waba_id): Path<String>) -> impl IntoResponse {
    let number = waba_id
        .strip_suffix("001")
        .map(|stem| format!("{stem}002"))
        .unwrap_or_default();
    Json(json!({ "data": [{ "id": number }] }))
}

async fn mock_wa_post(
    State(state): State<MockProviderState>,
    Path(phone_number_id): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    let seq = state.seq.fetch_add(1, Ordering::SeqCst);
    let wamid = format!("wamid.FXC_{seq}");
    body["_phone_number_id"] = json!(phone_number_id);
    body["_wamid"] = json!(wamid);
    state.wa_posts.lock().await.push(body);
    (
        StatusCode::OK,
        Json(json!({ "messaging_product": "whatsapp", "messages": [{ "id": wamid }] })),
    )
}

pub(super) fn chat_http_for(base_url: &str) -> ChatHttpClient {
    ChatHttpClient::new(
        HttpDestinationPolicy::new([base_url.to_string()]).expect("valid test origin"),
    )
}

pub(super) fn all_renderers() -> Arc<TransportRenderers> {
    Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new("agents.test")))
            .unwrap()
            .register(Arc::new(SlackRenderer::new()))
            .unwrap()
            .register(Arc::new(TeamsRenderer::new()))
            .unwrap()
            .register(Arc::new(WhatsAppRenderer::new()))
            .unwrap(),
    )
}

pub(super) fn build_thread_use_cases(p: &Arc<PostgresPersistence>) -> Arc<ThreadUseCases> {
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
        all_renderers(),
        Arc::new(ThreadSettings {
            max_spam_score: 5.0,
            mail_domain: "agents.test".into(),
        }),
    ))
}

pub(super) fn make_notices(p: &Arc<PostgresPersistence>) -> DecisionNotices {
    DecisionNotices::new(
        DeliveryComposer::new(all_renderers(), p.clone()),
        "https://agents.test",
        "agents.test",
    )
}

pub(super) fn slack_config_for(base_url: &str, secret: &str) -> Arc<SlackAppConfig> {
    Arc::new(SlackAppConfig {
        api_origin: HttpOrigin::parse(base_url).unwrap(),
        signing_secret: Some(SecretString::from(secret.to_string())),
        client_id: Some("slack-client-fxc".into()),
        client_secret: Some(SecretString::from("slack-secret-fxc".to_string())),
        ..Default::default()
    })
}

pub(super) fn teams_config_for(base_url: &str) -> Arc<TeamsAppConfig> {
    Arc::new(TeamsAppConfig::for_test(
        Some(TEST_TEAMS_APP_ID.into()),
        Some("teams-client-secret".into()),
        format!("{base_url}/openid/.well-known"),
        format!("{base_url}/oauth/{{tenant_id}}/token"),
        vec!["127.0.0.1".into()],
        vec![TEST_TEAMS_ISSUER.into()],
        true,
    ))
}

pub(super) fn wa_config_for(base_url: &str, secret: &str) -> Arc<WhatsAppAppConfig> {
    Arc::new(WhatsAppAppConfig::for_test(
        format!("{base_url}/v21.0"),
        Some(secret.to_string()),
        Some("wa-vt".to_string()),
        1024 * 1024,
        vec!["127.0.0.1".into()],
        true,
    ))
}

pub(super) async fn install_slack(
    p: &Arc<PostgresPersistence>,
    company_id: Uuid,
    team_id: &str,
    owner_id: Uuid,
) -> IntegrationInstallation {
    let inst = InstallationPersistence::install(
        p.as_ref(),
        InstallationWrite {
            company_id,
            transport: TransportKind::Slack,
            external_tenant_key: ExternalTenantKey::parse(team_id).unwrap(),
            display_name: format!("Workspace {team_id}"),
            granted_scopes: vec![
                "chat:write".into(),
                "im:history".into(),
                "groups:history".into(),
            ],
            metadata: json!({ "bot_user_id": "U_OPENBOT_BOT" }),
            actor: CreationProvenance::user(owner_id),
        },
    )
    .await
    .unwrap();
    InstallationCredentialStore::store_credential(
        p.as_ref(),
        &CredentialScope {
            company_id,
            installation_id: inst.id,
            transport: TransportKind::Slack,
            kind: IntegrationCredentialKind::BotAccessToken,
        },
        SecretString::from(format!("xoxb-{team_id}")),
    )
    .await
    .unwrap();
    inst
}

async fn insert_inbound_message(
    p: &PostgresPersistence,
    company_id: Uuid,
    channel_id: Uuid,
    thread_id: Uuid,
    author_principal_id: Uuid,
    body: &str,
) -> CanonicalMessageId {
    let msg_id = Uuid::now_v7();
    let hash = vec![0x42_u8; 32];
    sqlx::query(
        "INSERT INTO messages ( \
           id, company_id, author_principal_id, subject, clean_text_body, \
           direction, role, content_exact, correlation_id, content_hash, audience \
         ) VALUES ($1, $2, $3, 'Inquiry', $4, 'inbound', 'human', NULL, $5, $6, 'external_conversation')",
    )
    .bind(msg_id)
    .bind(company_id)
    .bind(author_principal_id)
    .bind(body)
    .bind(Uuid::new_v4())
    .bind(&hash)
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(channel_id)
    .bind(thread_id)
    .bind(msg_id)
    .execute(p.pool())
    .await
    .unwrap();
    CanonicalMessageId::new(msg_id)
}

async fn map_ext_msg(
    p: &PostgresPersistence,
    company_id: Uuid,
    binding_id: ChannelBindingId,
    message_id: CanonicalMessageId,
    key: &str,
) {
    sqlx::query(
        "INSERT INTO external_messages (id, company_id, binding_id, message_id, external_message_key) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(binding_id.as_uuid())
    .bind(message_id.as_uuid())
    .bind(key)
    .execute(p.pool())
    .await
    .unwrap();
}

pub(super) fn decision_workflow_source(
    reviewers: Value,
    follow_role: bool,
    secret_proposal: &str,
) -> Value {
    let mut source: Value =
        serde_json::from_str(&registry::example("decision.human").unwrap().source).unwrap();
    source["steps"]["start"]["with"]["reviewers"] = json!({"literal": reviewers});
    if follow_role {
        source["steps"]["start"]["with"]["reviewers_follow_role"] = json!({"literal": true});
    }
    source["steps"]["start"]["with"]["proposal"] =
        json!({"literal": {"secret_token": secret_proposal, "amount": 4200}});
    source["steps"]["start"]["with"]["deadline"] =
        json!({"literal": (Utc::now() + ChronoDuration::minutes(20)).to_rfc3339()});
    source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    source["steps"]["start"]["with"]["feedback_required"] = json!({"literal": ["request_changes"]});
    source["steps"]["start"]["routes"]["choices"] = json!({
        "approve": "finish",
        "request_changes": "finish"
    });
    source["steps"]["finish"] = json!({
        "type": "data.map",
        "with": {"value": {"literal": 1}, "output_schema": {"literal": {"type": "integer"}}},
        "routes": {"success": "$end"}
    });
    source
}

pub(super) async fn publish_and_bind_message_workflow(
    fixture: &Fixture,
    channel_id: Uuid,
    source: Value,
) -> WorkflowBindingId {
    let p = &fixture.persistence;
    let workflow_id = WorkflowId::new(Uuid::new_v4());
    let version = fixture.publish_workflow(workflow_id, source).await;

    let binding_svc = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company: fixture.target.company,
        actor: fixture.target.actor,
        binding: binding_id,
    };
    let configured = binding_svc
        .configure(ConfigureBinding {
            escalation: None,
            target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(channel_id)),
            version,
            params: json!({}),
            resources: BTreeMap::new(),
            run_as: None,
            message_trigger: Some(MessageTrigger::Any),
        })
        .await
        .unwrap();
    binding_svc
        .activate(SetBindingActivity {
            target,
            expected: configured.revision,
        })
        .await
        .unwrap();
    binding_id
}

pub(super) async fn drain_message_admissions(p: &PostgresPersistence) -> usize {
    let admitter = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight);
    let admissions = MessageAdmissions::new(p.clone(), admitter, p.clone());
    let claimed = admissions
        .claim(MessageIntentWorkerId(Uuid::new_v4()), MESSAGE_INTENT_PAGE)
        .await
        .unwrap();
    let count = claimed.len();
    for intent in claimed {
        admissions.process(intent).await.unwrap();
    }
    count
}

pub(super) async fn activation_scope_for_run(
    p: &PostgresPersistence,
    company_id: CompanyId,
    run_id: Uuid,
) -> ActivationRequest {
    let (execution_id, job_id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT exec.id, task.id \
           FROM workflow_executions AS exec \
           JOIN background_tasks AS task ON task.workflow_execution_id = exec.id \
          WHERE exec.company_id = $1 AND exec.run_id = $2 \
          ORDER BY exec.created_at ASC LIMIT 1",
    )
    .bind(company_id.as_uuid())
    .bind(run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    ActivationRequest {
        company: company_id,
        run: RunId::new(run_id),
        execution: ExecutionId::new(execution_id),
        job: WorkflowJobId(job_id),
    }
}

pub(super) fn build_delivery_worker(
    p: &Arc<PostgresPersistence>,
    slack_api: SlackApiClient,
    teams_client: TeamsBotConnectorClient,
    wa_client: WhatsAppCloudClient,
    wakeups: Option<Arc<Notify>>,
) -> DeliveryWorker {
    let fast_policy = TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let registry = Arc::new(
        TransportRegistry::new()
            .register(
                Arc::new(SlackRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    SlackEgressClient::new(slack_api, p.clone(), p.clone()),
                    Arc::new(ChatRateLimiter::new(fast_policy, fast_policy)),
                )),
            )
            .unwrap()
            .register(
                Arc::new(TeamsRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    TeamsEgressClient::new(teams_client, p.clone(), p.clone(), p.clone()),
                    Arc::new(ChatRateLimiter::new(fast_policy, fast_policy)),
                )),
            )
            .unwrap()
            .register(
                Arc::new(WhatsAppRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    WhatsAppEgressClient::new(wa_client, p.clone(), p.clone(), p.clone()),
                    Arc::new(ChatRateLimiter::new(fast_policy, fast_policy)),
                )),
            )
            .unwrap(),
    );
    let mut worker = DeliveryWorker::new(p.clone(), registry);
    if let Some(notify) = wakeups {
        worker = worker.with_wakeups(notify);
    }
    worker
}

/// AC1: Bound Slack DM `decision.human` runs (both `Synchronous` and `Follow` reviewers) post
/// Block Kit approval cards with `thread_ts`, full `public_base_url` link, and zero `proposal`
/// leakage; `complete_part` writes `interactive_prompt_deliveries`; linked reviewer click settles
/// `workflow_decisions` and refreshes the card via `chat.update`.
#[tokio::test]
async fn ac1_slack_dm_decision_card_sync_and_follow_settle_and_confidentiality() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let reviewer_user = member(&fixture, "admin").await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(reviewer_user)
        .execute(p.pool())
        .await
        .unwrap();
    let reviewer_principal = fixture.principal(reviewer_user).await;

    let depts = department_use_cases(&p);
    let dept = depts
        .create_department(
            owner_id,
            company_id,
            DepartmentWrite {
                name: "Approvals".into(),
                slug: "approvals".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    depts
        .add_member(
            owner_id,
            company_id,
            dept,
            PrincipalId::new(reviewer_principal),
        )
        .await
        .unwrap();
    depts
        .assign_role(
            owner_id,
            company_id,
            dept,
            DepartmentRoleAssignment {
                role: DepartmentRole::Reviewer,
                principal: PrincipalId::new(reviewer_principal),
                decider: false,
            },
        )
        .await
        .unwrap();

    let dm_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Slack DM Desk".into(),
            slug: "slack-dm-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            department_id: Some(dept),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "ac1-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac1-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC1_DM", owner_id).await;
    mock.register_slack_dm("D_AC1_DM").await;
    let dm_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(dm_desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC1_DM".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user,
        slack_inst.id,
        "U_AC1_REV",
    )
    .await
    .unwrap();

    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg);
    let wa_cfg = wa_config_for(&base_url, "wa-sec");
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg);
    let delivery_worker =
        build_delivery_worker(&p, slack_api.clone(), teams_client, wa_client, None);

    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_events_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, slack_cfg.clone(), p.clone());
    let slack_inter_verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Interactions,
        slack_cfg.clone(),
        p.clone(),
    );
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups)
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let notices = make_notices(&p);

    // Subcase A: Synchronous reviewer.
    let secret_sync = "SECRET-SYNC-PROPOSAL-DO-NOT-LEAK";
    let sync_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        secret_sync,
    );
    let sync_wf_binding =
        publish_and_bind_message_workflow(&fixture, dm_desk.id, sync_source).await;

    let now = Utc::now();
    let dm_event_1 = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_AC1_DM",
        "event_id": "Ev_AC1_SYNC_1",
        "event": {
            "type": "message",
            "channel": "D_AC1_DM",
            "channel_type": "im",
            "user": "U_AC1_REV",
            "text": "Please approve my expense",
            "ts": "1735001000.000100"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &dm_event_1,
                    "application/json",
                ),
                Body::from(dm_event_1),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let sync_run_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(sync_wf_binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let sync_scope = activation_scope_for_run(&p, fixture.target.company, sync_run_id).await;
    p.park_decision(sync_scope, &notices)
        .await
        .unwrap()
        .unwrap();
    let sync_decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(sync_run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let posts = mock.slack_posts.lock().await.clone();
    assert_eq!(posts.len(), 1, "expected 1 Slack DM approval card post");
    let post_str = posts[0].to_string();
    assert_eq!(posts[0]["channel"], "D_AC1_DM");
    assert_eq!(posts[0]["thread_ts"], "1735001000.000100");
    assert!(
        post_str.contains(&format!(
            "https://agents.test/ui/workflow-decisions/{sync_decision_id}"
        )),
        "card must include full public_base_url decision link: {post_str}"
    );
    assert!(
        !post_str.contains(secret_sync),
        "card must NEVER leak proposal payload: {post_str}"
    );
    let card_ts = posts[0]["_ts"].as_str().unwrap().to_string();

    let (prompt_id, stored_msg_key, status): (Uuid, String, String) = sqlx::query_as(
        "SELECT prompt_id, external_message_key, status \
           FROM interactive_prompt_deliveries \
          WHERE company_id = $1 AND decision_id = $2 AND binding_id = $3",
    )
    .bind(company_id)
    .bind(sync_decision_id)
    .bind(dm_binding.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(stored_msg_key, card_ts);
    assert_eq!(status, "active");

    let click_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id,
        "action_id": "approve",
        "choice": "approve"
    }))
    .unwrap();
    let click_payload = json!({
        "type": "block_actions",
        "team": { "id": "T_AC1_DM" },
        "user": { "id": "U_AC1_REV" },
        "channel": { "id": "D_AC1_DM" },
        "message": { "ts": card_ts },
        "trigger_id": "trig_ac1_approve",
        "actions": [{
            "action_id": "approve",
            "block_id": format!("openbot_prompt:{prompt_id}"),
            "value": click_val
        }]
    });
    assert_eq!(
        p.list_prompt_deliveries(company_id, InteractivePromptId::new(prompt_id))
            .await
            .unwrap()
            .len(),
        1,
    );
    // The test fixture allows a hostile saved snapshot. Protected workflows never
    // publish this ordinary prompt through admission or the real decision writer.
    let mark = sqlx::query("UPDATE workflow_runs SET params=params||'{\"meta_financial_scope\":null}'::jsonb WHERE (company_id,id)=($1,$2) AND NOT requires_meta_financial_scope")
        .bind(company_id).bind(sync_run_id).execute(p.pool()).await.unwrap();
    assert_eq!(mark.rows_affected(), 1);
    assert!(
        p.list_prompt_deliveries(company_id, InteractivePromptId::new(prompt_id))
            .await
            .unwrap()
            .is_empty()
    );
    let mut hostile_click = click_payload.clone();
    hostile_click["trigger_id"] = json!("trig_ac1_protected");
    let body = serde_urlencoded::to_string([("payload", hostile_click.to_string())])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &body,
                    "application/x-www-form-urlencoded"
                ),
                Body::from(body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let unchanged: (bool, String, i64) = sqlx::query_as(
        "SELECT choice IS NULL AND submitted_at IS NULL,
                (SELECT status FROM interactive_prompt_deliveries
                 WHERE (company_id,prompt_id,binding_id)=($1,$3,$4)),
                (SELECT count(*) FROM interactive_callback_audits WHERE (company_id,prompt_id)=($1,$3))
           FROM workflow_decisions WHERE (company_id,id)=($1,$2)",
    ).bind(company_id).bind(sync_decision_id).bind(prompt_id).bind(dm_binding.id.as_uuid())
      .fetch_one(p.pool()).await.unwrap();
    assert_eq!(unchanged, (true, "active".into(), 0));
    delivery_worker.drain_once(&mut shutdown_rx).await.unwrap();
    assert!(mock.slack_updates.lock().await.is_empty());
    let restore = sqlx::query("UPDATE workflow_runs SET params=params-'meta_financial_scope' WHERE (company_id,id)=($1,$2) AND requires_meta_financial_scope")
        .bind(company_id).bind(sync_run_id).execute(p.pool()).await.unwrap();
    assert_eq!(restore.rows_affected(), 1);
    let click_body = serde_urlencoded::to_string([("payload", click_payload.to_string())])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &click_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(click_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let (submitted_at, choice): (Option<chrono::DateTime<Utc>>, Option<String>) = sqlx::query_as(
        "SELECT submitted_at, choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(sync_decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(submitted_at.is_some(), "decision must be settled");
    assert_eq!(choice.as_deref(), Some("approve"));

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let updates = mock.slack_updates.lock().await.clone();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["channel"], "D_AC1_DM");
    assert_eq!(updates[0]["ts"], card_ts);

    // Subcase B: Follow reviewer (`reviewers_follow_role: true`) also emits chat card.
    let binding_svc = BindingService::new(
        Preflight,
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
    );
    let sync_state = p
        .binding(fixture.target.company, sync_wf_binding)
        .await
        .unwrap()
        .unwrap();
    binding_svc
        .deactivate(SetBindingActivity {
            target: BindingTarget {
                company: fixture.target.company,
                actor: fixture.target.actor,
                binding: sync_wf_binding,
            },
            expected: sync_state.revision,
        })
        .await
        .unwrap();

    let secret_follow = "SECRET-FOLLOW-PROPOSAL-DO-NOT-LEAK";
    let follow_source = decision_workflow_source(json!(["reviewer"]), true, secret_follow);
    let follow_wf_binding =
        publish_and_bind_message_workflow(&fixture, dm_desk.id, follow_source).await;

    let dm_event_2 = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_AC1_DM",
        "event_id": "Ev_AC1_FOLLOW_2",
        "event": {
            "type": "message",
            "channel": "D_AC1_DM",
            "channel_type": "im",
            "user": "U_AC1_REV",
            "text": "Follow-role approval request",
            "ts": "1735002000.000200"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &dm_event_2,
                    "application/json",
                ),
                Body::from(dm_event_2),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let follow_run_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(follow_wf_binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let follow_scope = activation_scope_for_run(&p, fixture.target.company, follow_run_id).await;
    p.park_decision(follow_scope, &notices)
        .await
        .unwrap()
        .unwrap();
    let follow_decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(follow_run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let posts_after_follow = mock.slack_posts.lock().await.clone();
    assert_eq!(
        posts_after_follow.len(),
        2,
        "Follow reviewer must also post Slack card"
    );
    let follow_post_str = posts_after_follow[1].to_string();
    assert_eq!(posts_after_follow[1]["thread_ts"], "1735002000.000200");
    assert!(follow_post_str.contains(&format!(
        "https://agents.test/ui/workflow-decisions/{follow_decision_id}"
    )));
    assert!(!follow_post_str.contains(secret_follow));
    let follow_prompt_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM interactive_prompt_deliveries WHERE company_id = $1 AND decision_id = $2",
    )
    .bind(company_id)
    .bind(follow_decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(follow_prompt_count, 1);
}

/// AC2: Real `decision.human` run admitted from a Teams channel posts Adaptive Card to
/// `{channel};messageid={root}`, records `interactive_prompt_deliveries`, settles on RS256-JWT
/// invoke, burns link codes in `openbot_note`, and refreshes via `PUT .../activities/{id}`.
#[tokio::test]
async fn ac2_teams_channel_decision_card_posts_to_thread_records_and_settles() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();

    let reviewer_user = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer_user).await;
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Teams Approvals".into(),
            slug: "teams-approvals".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg.clone(),
        teams_client.clone(),
        TeamsConsentStateCodec::new("ac2-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let tenant_id = "22222222-3333-4444-5555-666666666666";
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "AC2 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["ChannelMessage.Send".into()],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:ac2-chan@thread.tacv2".into(),
            team_id: Some("team-ac2".into()),
            service_url: Some(base_url.clone()),
            display_label: "AC2 Channel".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 5,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let rev_aad = "77777777-8888-9999-aaaa-bbbbbbbbbbbb";
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user,
        teams_inst.id,
        rev_aad,
    )
    .await
    .unwrap();

    let wf_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        "SECRET-TEAMS-PROPOSAL",
    );
    let wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source).await;

    let slack_cfg = slack_config_for(&base_url, "unused");
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let wa_cfg = wa_config_for(&base_url, "unused");
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg);
    let delivery_worker = build_delivery_worker(&p, slack_api, teams_client, wa_client, None);

    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http.clone(), teams_cfg),
        p.clone(),
        p.clone(),
    );
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups)
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );

    let now = Utc::now();
    let teams_msg = serde_json::to_vec(&json!({
        "type": "message",
        "id": "teams-root-77",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": {
            "id": "19:ac2-chan@thread.tacv2;messageid=teams-root-77",
            "tenantId": tenant_id,
            "conversationType": "channel"
        },
        "from": { "id": "29:rev", "name": "Rev", "aadObjectId": rev_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "text": "Need channel approval"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(teams_msg),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(drain_message_admissions(&p).await, 1);

    let run_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(wf_binding.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let scope = activation_scope_for_run(&p, fixture.target.company, run_id).await;
    p.park_decision(scope, &make_notices(&p))
        .await
        .unwrap()
        .unwrap();
    let decision_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let teams_posts = mock.teams_posts.lock().await.clone();
    assert_eq!(teams_posts.len(), 1);
    assert_eq!(
        teams_posts[0]["_conv_id"],
        "19:ac2-chan@thread.tacv2;messageid=teams-root-77"
    );
    let post_str = teams_posts[0].to_string();
    assert!(post_str.contains(&format!(
        "https://agents.test/ui/workflow-decisions/{decision_id}"
    )));
    assert!(!post_str.contains("SECRET-TEAMS-PROPOSAL"));
    let card_act_id = teams_posts[0]["_id"].as_str().unwrap().to_string();

    let (prompt_id, stored_key): (Uuid, String) = sqlx::query_as(
        "SELECT prompt_id, external_message_key \
           FROM interactive_prompt_deliveries \
          WHERE company_id = $1 AND decision_id = $2 AND binding_id = $3",
    )
    .bind(company_id)
    .bind(decision_id)
    .bind(teams_binding.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(stored_key, card_act_id);

    let issued = issue_identity_link_code(p.as_ref(), company_id, owner_id, teams_inst.id, now)
        .await
        .unwrap();
    let note_text = format!("Please update budget ref {}", issued.code.as_str());
    let invoke_body = serde_json::to_vec(&json!({
        "type": "invoke",
        "name": "adaptiveCard/action",
        "id": "teams-invoke-ac2",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": {
            "id": "19:ac2-chan@thread.tacv2;messageid=teams-root-77",
            "tenantId": tenant_id
        },
        "from": { "id": "29:rev", "aadObjectId": rev_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "replyToId": card_act_id,
        "value": {
            "action": {
                "verb": "request_changes",
                "data": {
                    "prompt_id": prompt_id,
                    "action_id": "request_changes",
                    "choice": "request_changes",
                    "openbot_note": note_text
                }
            }
        }
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &teams_verifier,
            &teams_auth_headers(&base_url),
            Body::from(invoke_body),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024)
        .await
        .unwrap();
    let body_json: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(
        body_json["value"],
        crate::adapters::http::routes::webhooks::teams::CARD_ACTION_RECEIVED
    );

    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let (choice, feedback): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT choice, feedback FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(choice.as_deref(), Some("request_changes"));
    assert_eq!(feedback.as_deref(), Some(note_text.as_str()));

    let redeem = p
        .redeem_identity_link_code(
            company_id,
            teams_inst.id,
            &QualifiedIdentity::new(
                TransportKind::MicrosoftTeams,
                IdentityNamespace::parse(tenant_id).unwrap(),
                IdentitySubject::parse("99999999-9999-9999-9999-999999999999").unwrap(),
            ),
            &issued.code,
            None,
        )
        .await
        .unwrap();
    assert_eq!(redeem, LinkCodeRedemption::Refused);

    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let updates = mock.teams_updates.lock().await.clone();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["_id"], card_act_id);
}

/// AC3: Manual/schedule, email-only, room, and `in_app_only` runs emit zero chat approval cards
/// while preserving email notices where applicable.
#[tokio::test]
async fn ac3_non_chat_room_and_in_app_only_suppress_chat_cards() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let owner_principal = fixture.principal(owner_id).await;
    let reviewer_user = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer_user).await;
    let notices = make_notices(&p);

    let wf_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        "SECRET-AC3",
    );

    // 1. Manual run (no trigger message) -> 0 chat cards, 1 email notice.
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC3 Desk".into(),
            slug: "ac3-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source.clone()).await;
    let admitter = WorkflowService::new(
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        Preflight,
    );
    let manual_admit = admitter
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: wf_binding,
            idempotency_key: IdempotencyKey::parse("ac3-manual").unwrap(),
            input: json!({"value": 1}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let manual_run_id = admitted_run_id(manual_admit);
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, manual_run_id).await,
        &notices,
    )
    .await
    .unwrap()
    .unwrap();
    let manual_chat_cards: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_delivery_interactive_prompts WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let email_deliveries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_deliveries WHERE company_id = $1 AND transport = 'email'",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(manual_chat_cards, 0);
    assert_eq!(email_deliveries, 1);

    // 2. Email-triggered run (message without chat binding) -> 0 chat cards.
    let email_thread = p
        .create_thread(
            company_id,
            AddressTarget::Desk(desk.id),
            "Email inquiry",
            &[EmailAddress::from("customer@partner.test")],
        )
        .await
        .unwrap();
    let email_msg = insert_inbound_message(
        &p,
        company_id,
        desk.id,
        email_thread.id,
        owner_principal,
        "Approve via email",
    )
    .await;
    sqlx::query(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, \
           role, mentioned, admissible, origin, responder_principal_id, hop_count, trace_targets, \
           delivery_policy, correlation_id) \
         SELECT $1, $2, m.id, $3, $4, 'to', false, true, 'external', m.author_principal_id, 0, '[]', 'deliver', $2 \
           FROM messages AS m WHERE m.company_id = $1 AND m.id = $5",
    )
    .bind(company_id)
    .bind(Uuid::new_v4())
    .bind(desk.id)
    .bind(email_thread.id)
    .bind(email_msg.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(drain_message_admissions(&p).await, 1);
    let email_run_id: Uuid =
        sqlx::query_scalar("SELECT id FROM workflow_runs WHERE company_id = $1 AND id <> $2")
            .bind(company_id)
            .bind(manual_run_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, email_run_id).await,
        &notices,
    )
    .await
    .unwrap()
    .unwrap();
    let chat_cards_after_email: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_delivery_interactive_prompts WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(chat_cards_after_email, 0);

    // Set up Slack on both the desk (for in_app_only) and a Room (for room suppression).
    let http = chat_http_for(&base_url);
    let slack_cfg = slack_config_for(&base_url, "ac3-slack-secret");
    let slack_api = SlackApiClient::new(http, slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg,
        slack_api,
        SlackOAuthStateCodec::new("ac3-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC3", owner_id).await;
    mock.register_slack_dm("D_AC3_DESK").await;
    mock.register_slack_private_channel("G_AC3_ROOM", "war-room")
        .await;

    let desk_slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC3_DESK".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    // 3. Chat-triggered run with `delivery_policy = 'in_app_only'` -> 0 chat cards.
    let in_app_msg = insert_inbound_message(
        &p,
        company_id,
        desk.id,
        email_thread.id,
        owner_principal,
        "Simulate chat trigger",
    )
    .await;
    map_ext_msg(
        &p,
        company_id,
        desk_slack_binding.id,
        in_app_msg,
        "1735003000.000100",
    )
    .await;
    sqlx::query(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, \
           role, mentioned, admissible, origin, responder_principal_id, hop_count, trace_targets, \
           delivery_policy, correlation_id) \
         SELECT $1, $2, m.id, $3, $4, 'to', false, true, 'external', m.author_principal_id, 0, '[]', 'in_app_only', $2 \
           FROM messages AS m WHERE m.company_id = $1 AND m.id = $5",
    )
    .bind(company_id)
    .bind(Uuid::new_v4())
    .bind(desk.id)
    .bind(email_thread.id)
    .bind(in_app_msg.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(drain_message_admissions(&p).await, 1);
    let in_app_run_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id = $1 AND delivery_policy = 'in_app_only'",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, in_app_run_id).await,
        &notices,
    )
    .await
    .unwrap()
    .unwrap();
    let chat_cards_after_in_app: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_delivery_interactive_prompts WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(chat_cards_after_in_app, 0);

    // 4. Room channel with Slack binding -> 0 chat cards.
    let root_dept: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let room = ChannelPersistence::create_room(
        p.as_ref(),
        WorkflowActor::authenticated(owner_id).unwrap(),
        company_id,
        RoomCreate {
            settings: ChannelWrite {
                name: "War Room".into(),
                slug: "war-room".into(),
                department_id: Some(DepartmentId::new(root_dept)),
                enabled: true,
                ..Default::default()
            },
            members: vec![
                PrincipalId::new(owner_principal),
                PrincipalId::new(reviewer_principal),
            ],
        },
    )
    .await
    .unwrap();
    let room_slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(room.id),
            target_is_public_desk: false,
            caller_is_company_admin: true,
            slack_channel_id: "G_AC3_ROOM".into(),
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let room_wf_version = fixture
        .publish_workflow(WorkflowId::new(Uuid::new_v4()), wf_source)
        .await;
    let room_wf_target =
        super::super::message_tests::support::bound(&fixture, room_wf_version).await;
    let room_thread = p
        .create_thread(
            company_id,
            AddressTarget::Desk(room.id),
            "Room incident",
            &[EmailAddress::from("customer@partner.test")],
        )
        .await
        .unwrap();
    let room_msg = {
        let mut tx = p.pool().begin().await.unwrap();
        let msg_id = Uuid::now_v7();
        let hash = vec![0x42_u8; 32];
        sqlx::query(
            "INSERT INTO messages ( \
               id, company_id, author_principal_id, subject, clean_text_body, \
               direction, role, content_exact, correlation_id, content_hash, audience \
             ) VALUES ($1, $2, $3, 'Inquiry', 'Room approval test', 'inbound', 'human', NULL, $4, $5, 'external_conversation')",
        )
        .bind(msg_id)
        .bind(company_id)
        .bind(owner_principal)
        .bind(Uuid::new_v4())
        .bind(&hash)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO thread_messages (id, company_id, channel_id, thread_id, message_id, entry_kind) \
             VALUES ($1, $2, $3, $4, $5, 'conversation')",
        )
        .bind(Uuid::new_v4())
        .bind(company_id)
        .bind(room.id)
        .bind(room_thread.id)
        .bind(msg_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO room_message_addressing (company_id, channel_id, thread_id, message_id, origin, mention_source) \
             VALUES ($1, $2, $3, $4, 'human', 'none')",
        )
        .bind(company_id)
        .bind(room.id)
        .bind(room_thread.id)
        .bind(msg_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        CanonicalMessageId::new(msg_id)
    };
    map_ext_msg(
        &p,
        company_id,
        room_slack_binding.id,
        room_msg,
        "1735004000.000100",
    )
    .await;
    let room_scope = super::super::message_tests::support::admitted_as(
        &fixture,
        room_wf_target,
        RelatedAssociation::Channel(RelatedChannelId::new(room.id)),
        "ac3-room-run",
    )
    .await;
    let room_intent_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, \
           role, mentioned, admissible, origin, responder_principal_id, hop_count, trace_targets, \
           delivery_policy, correlation_id) \
         SELECT $1, $2, m.id, $3, $4, 'to', false, true, 'external', m.author_principal_id, 0, '[]', 'deliver', $2 \
           FROM messages AS m WHERE m.company_id = $1 AND m.id = $5",
    )
    .bind(company_id)
    .bind(room_intent_id)
    .bind(room.id)
    .bind(room_thread.id)
    .bind(room_msg.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO workflow_message_intent_bindings (company_id, intent_id, binding_id, binding_revision, outcome, run_id) \
         SELECT $1, $2, id, state_revision, 'admitted', $4 \
           FROM workflow_bindings WHERE company_id = $1 AND id = $3",
    )
    .bind(company_id)
    .bind(room_intent_id)
    .bind(room_wf_target.binding.as_uuid())
    .bind(room_scope.run.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    p.park_decision(room_scope, &notices)
        .await
        .unwrap()
        .unwrap();
    let chat_cards_after_room: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_delivery_interactive_prompts WHERE company_id = $1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        chat_cards_after_room, 0,
        "rooms must never emit chat approval cards"
    );
}

/// AC4: Dead-lettered card delivery writes 0 `interactive_prompt_deliveries` rows (email notice
/// stands); `outcome_unknown` reconciled `ConfirmedDelivered` (with `Some(key)` and with fallback
/// stored key) writes 1 row; composite FK rejects mismatched `(company_id, delivery_id, binding_id,
/// transport)`.
#[tokio::test]
async fn ac4_card_dead_letter_reconcile_and_composite_fk() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let reviewer_user = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer_user).await;
    let notices = make_notices(&p);

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC4 Desk".into(),
            slug: "ac4-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_cfg = slack_config_for(&base_url, "ac4-secret");
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg,
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac4-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC4", owner_id).await;
    mock.register_slack_dm("D_AC4_1").await;
    mock.register_slack_dm("D_AC4_2").await;
    let binding_1 = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC4_1".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let binding_2 = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC4_2".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let wf_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        "SECRET-AC4",
    );
    let _wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source).await;

    let spawn_chat_decision = |idx: u32| {
        let p = p.clone();
        let notices = notices.clone();
        let company_key = fixture.target.company;
        let desk_id = desk.id;
        let binding_id = binding_1.id;
        async move {
            let thread = p
                .create_thread(
                    company_id,
                    AddressTarget::Desk(desk_id),
                    &format!("AC4 thread {idx}"),
                    &[EmailAddress::from("customer@partner.test")],
                )
                .await
                .unwrap();
            let msg = insert_inbound_message(
                &p,
                company_id,
                desk_id,
                thread.id,
                // The reviewer writes in its own DM, so the card may go there (fix-review D2.1).
                reviewer_principal,
                "Trigger decision",
            )
            .await;
            map_ext_msg(
                &p,
                company_id,
                binding_id,
                msg,
                &format!("173500500{idx}.000100"),
            )
            .await;
            sqlx::query(
                "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, \
                   role, mentioned, admissible, origin, responder_principal_id, hop_count, trace_targets, \
                   delivery_policy, correlation_id) \
                 SELECT $1, $2, m.id, $3, $4, 'to', false, true, 'external', m.author_principal_id, 0, '[]', 'deliver', $2 \
                   FROM messages AS m WHERE m.company_id = $1 AND m.id = $5",
            )
            .bind(company_id)
            .bind(Uuid::new_v4())
            .bind(desk_id)
            .bind(thread.id)
            .bind(msg.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
            assert_eq!(drain_message_admissions(&p).await, 1);
            let run_id: Uuid = sqlx::query_scalar(
                "SELECT id FROM workflow_runs WHERE company_id = $1 ORDER BY created_at DESC LIMIT 1",
            )
            .bind(company_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
            p.park_decision(
                activation_scope_for_run(&p, company_key, run_id).await,
                &notices,
            )
            .await
            .unwrap()
            .unwrap();
            let decision_id: Uuid = sqlx::query_scalar(
                "SELECT id FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
            )
            .bind(company_id)
            .bind(run_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
            let (delivery_id, part_id): (Uuid, Uuid) = sqlx::query_as(
                "SELECT prompt.delivery_id, part.id \
                   FROM message_delivery_interactive_prompts AS prompt \
                   JOIN message_delivery_parts AS part ON part.delivery_id = prompt.delivery_id \
                  WHERE prompt.company_id = $1 AND prompt.decision_id = $2 AND part.part_index = 0",
            )
            .bind(company_id)
            .bind(decision_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
            (decision_id, delivery_id, part_id)
        }
    };

    // Part A: Dead-letter card delivery writes 0 interactive_prompt_deliveries; email stands.
    *mock.slack_post_error.lock().await = Some("channel_not_found".into());
    let (dl_decision_id, dl_delivery_id, _) = spawn_chat_decision(1).await;
    let delivery_worker = build_delivery_worker(
        &p,
        slack_api,
        TeamsBotConnectorClient::new(http.clone(), teams_config_for(&base_url)),
        WhatsAppCloudClient::new(http, wa_config_for(&base_url, "wa")),
        None,
    );
    let (_shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let dl_status: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(dl_delivery_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(dl_status, "dead_letter");
    let dl_prompt_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM interactive_prompt_deliveries WHERE company_id = $1 AND decision_id = $2",
    )
    .bind(company_id)
    .bind(dl_decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(dl_prompt_rows, 0);
    let email_notice_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_deliveries WHERE company_id = $1 AND transport = 'email'",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(email_notice_rows >= 1, "email notice must remain intact");
    *mock.slack_post_error.lock().await = None;

    // Part B1: `outcome_unknown` reconciled `ConfirmedDelivered { provider_key: Some(key) }`.
    let (rec1_decision, rec1_delivery, rec1_part) = spawn_chat_decision(2).await;
    sqlx::query("UPDATE message_deliveries SET status = 'outcome_unknown' WHERE id = $1")
        .bind(rec1_delivery)
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE message_delivery_parts SET status = 'outcome_unknown', request_started_at = clock_timestamp() WHERE id = $1",
    )
        .bind(rec1_part)
        .execute(p.pool())
        .await
        .unwrap();
    let rec1_key = ExternalMessageKey::parse("1735005099.000111").unwrap();
    let settled1 = p
        .settle_unknown_part(
            company_id,
            DeliveryId::new(rec1_delivery),
            DeliveryPartId::new(rec1_part),
            ChatReconcileOutcome::ConfirmedDelivered {
                provider_key: Some(rec1_key.clone()),
            },
            ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(settled1, ChatReconcileSettlement::Delivered);
    let recorded_key_1: String = sqlx::query_scalar(
        "SELECT external_message_key FROM interactive_prompt_deliveries \
          WHERE company_id = $1 AND decision_id = $2",
    )
    .bind(company_id)
    .bind(rec1_decision)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(recorded_key_1, rec1_key.as_str());

    // Part B2: `outcome_unknown` reconciled `ConfirmedDelivered { provider_key: None }` using
    // pre-stored `provider_message_key` on part 0.
    let (rec2_decision, rec2_delivery, rec2_part) = spawn_chat_decision(3).await;
    sqlx::query("UPDATE message_deliveries SET status = 'outcome_unknown' WHERE id = $1")
        .bind(rec2_delivery)
        .execute(p.pool())
        .await
        .unwrap();
    sqlx::query(
        "UPDATE message_delivery_parts SET status = 'outcome_unknown', request_started_at = clock_timestamp(), provider_message_key = $2 WHERE id = $1",
    )
    .bind(rec2_part)
    .bind("1735005099.000222")
    .execute(p.pool())
    .await
    .unwrap();
    let settled2 = p
        .settle_unknown_part(
            company_id,
            DeliveryId::new(rec2_delivery),
            DeliveryPartId::new(rec2_part),
            ChatReconcileOutcome::ConfirmedDelivered { provider_key: None },
            ReconcileAuthority::ProviderStatement,
        )
        .await
        .unwrap();
    assert_eq!(settled2, ChatReconcileSettlement::Delivered);
    let recorded_key_2: String = sqlx::query_scalar(
        "SELECT external_message_key FROM interactive_prompt_deliveries \
          WHERE company_id = $1 AND decision_id = $2",
    )
    .bind(company_id)
    .bind(rec2_decision)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(recorded_key_2, "1735005099.000222");

    // Part D (fix-review 2.3): a decision closed off-chat (here approved on the web) refreshes its
    // card from the reconcile sweep: one refresh per prompt delivery, the prompt moves to
    // `updated`, a second sweep adds nothing, and the still-open decision's card is untouched.
    let (expected_revision, expected_artifact): (i64, String) = sqlx::query_as(
        "SELECT expected_revision, expected_artifact FROM message_delivery_interactive_prompts \
          WHERE company_id = $1 AND decision_id = $2",
    )
    .bind(company_id)
    .bind(rec1_decision)
    .fetch_one(p.pool())
    .await
    .unwrap();
    p.submit_decision(crate::application::workflow::decisions::SubmitDecision {
        company: fixture.target.company,
        actor: crate::application::workflow::WorkflowActor::authenticated(reviewer_user).unwrap(),
        decision: crate::application::workflow::decisions::DecisionId(rec1_decision),
        command_key: crate::application::workflow::decisions::DecisionCommandKey::parse(
            "ac4-web-approve",
        )
        .unwrap(),
        expected_revision,
        expected_artifact,
        choice: "approve".into(),
        feedback: String::new(),
        data: json!({}),
        teach: None,
    })
    .await
    .unwrap();
    let sweep = || async {
        crate::application::transport::chat_kit::ChatReconcileQueue::refresh_closed_decision_cards(
            &*p, 50,
        )
        .await
        .unwrap()
    };
    assert!(sweep().await >= 1);
    let prompt_rows = |decision: Uuid| {
        let p = p.clone();
        async move {
            sqlx::query_as::<_, (Uuid, String)>(
                "SELECT prompt_id, status FROM interactive_prompt_deliveries \
                  WHERE company_id = $1 AND decision_id = $2",
            )
            .bind(company_id)
            .bind(decision)
            .fetch_all(p.pool())
            .await
            .unwrap()
        }
    };
    let closed = prompt_rows(rec1_decision).await;
    assert!(!closed.is_empty());
    let refreshes = || {
        let p = p.clone();
        let prompt = closed[0].0;
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM message_deliveries \
                  WHERE company_id = $1 AND idempotency_key LIKE $2",
            )
            .bind(company_id)
            .bind(format!("interactive_refresh:{prompt}:%"))
            .fetch_one(p.pool())
            .await
            .unwrap()
        }
    };
    assert!(
        closed.iter().all(|(_, status)| status == "updated"),
        "{closed:?}"
    );
    assert_eq!(refreshes().await, closed.len() as i64);
    sweep().await;
    assert_eq!(
        refreshes().await,
        closed.len() as i64,
        "a second sweep adds nothing"
    );
    assert!(
        prompt_rows(rec2_decision)
            .await
            .iter()
            .all(|(_, status)| status == "active"),
        "an open decision's card is not refreshed"
    );

    // Part C: Composite FK rejects mismatched binding_id / transport on message_delivery_interactive_prompts.
    sqlx::query("DELETE FROM message_delivery_interactive_prompts WHERE delivery_id = $1")
        .bind(dl_delivery_id)
        .execute(p.pool())
        .await
        .unwrap();
    let valid_digest = "a".repeat(64);
    let mismatch_binding = sqlx::query(
        "INSERT INTO message_delivery_interactive_prompts \
         (delivery_id, company_id, prompt_id, binding_id, transport, prompt_kind, decision_id, expected_revision, expected_artifact) \
         VALUES ($1, $2, $3, $4, 'slack', 'human_decision', $5, 1, $6)",
    )
    .bind(dl_delivery_id)
    .bind(company_id)
    .bind(Uuid::new_v4())
    .bind(binding_2.id.as_uuid())
    .bind(dl_decision_id)
    .bind(&valid_digest)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert_eq!(
        mismatch_binding
            .as_database_error()
            .and_then(|e| e.code())
            .as_deref(),
        Some("23503"),
        "mismatched binding_id must fail composite delivery FK: {mismatch_binding}"
    );
    let mismatch_transport = sqlx::query(
        "INSERT INTO message_delivery_interactive_prompts \
         (delivery_id, company_id, prompt_id, binding_id, transport, prompt_kind, decision_id, expected_revision, expected_artifact) \
         VALUES ($1, $2, $3, $4, 'microsoft_teams', 'human_decision', $5, 1, $6)",
    )
    .bind(dl_delivery_id)
    .bind(company_id)
    .bind(Uuid::new_v4())
    .bind(binding_1.id.as_uuid())
    .bind(dl_decision_id)
    .bind(&valid_digest)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert_eq!(
        mismatch_transport
            .as_database_error()
            .and_then(|e| e.code())
            .as_deref(),
        Some("23503"),
        "mismatched transport must fail composite delivery FK: {mismatch_transport}"
    );
}

/// AC5: Unlinked actors (and verified non-person principals) on Slack (`block_actions` incl.
/// `opens_modal: true` + spoofed `response_url`), Teams (`invoke` HTTP body + malformed
/// `from.aadObjectId` -> 400), and WhatsApp (in-window durable `SendText` + `delivery_wakeups`
/// vs expired-window 0 HTTP calls).
#[tokio::test]
async fn ac5_unlinked_and_non_person_hint_across_slack_teams_whatsapp() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let reviewer_user = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer_user).await;

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC5 Desk".into(),
            slug: "ac5-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let wf_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        "SECRET-AC5",
    );
    let wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source).await;
    let admitter = WorkflowService::new(
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        Preflight,
    );
    let admitted = admitter
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: wf_binding,
            idempotency_key: IdempotencyKey::parse("ac5-decision").unwrap(),
            input: json!({"value": 1}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let run_id = admitted_run_id(admitted);
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, run_id).await,
        &make_notices(&p),
    )
    .await
    .unwrap()
    .unwrap();
    let (decision_id, proposal_digest): (Uuid, String) = sqlx::query_as(
        "SELECT id, proposal_digest FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "ac5-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac5-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC5", owner_id).await;
    mock.register_slack_dm("D_AC5").await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC5".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg.clone(),
        teams_client.clone(),
        TeamsConsentStateCodec::new("ac5-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let tenant_id = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "AC5 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec![],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:ac5@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "AC5 Teams".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 3,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let wa_secret = "ac5-wa-secret";
    let wa_cfg = wa_config_for(&base_url, wa_secret);
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg.clone());
    let wa_svc = WhatsAppInstallationService::new(
        wa_cfg.clone(),
        wa_client.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let wa_inst = wa_svc
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id,
            waba_id: "5001001".into(),
            phone_number_id: "5001002".into(),
            display_phone_number: Some("+14155550100".into()),
            display_name: "AC5 WA".into(),
            access_token: SecretString::from("wa-token".to_string()),
            app_secret: SecretString::from(wa_secret.to_string()),
            verify_token: SecretString::from("wa-vt".to_string()),
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let wa_binding = wa_svc
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: wa_inst.id,
            target: AddressTarget::Desk(desk.id),
            phone_number_id: "5001002".into(),
            display_label: "AC5 WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    // Verified NON-PERSON principal (external, user_id = NULL) on Slack and Teams.
    let non_person_principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO principals (company_id, id, kind, display_label, user_id) \
         VALUES ($1, $2, 'external', 'External Contact', NULL)",
    )
    .bind(company_id)
    .bind(non_person_principal)
    .execute(p.pool())
    .await
    .unwrap();
    let non_person_aad = "cccccccc-dddd-eeee-ffff-000000000001";
    for (tr, ns, subj) in [
        ("slack", "T_AC5", "U_NON_PERSON"),
        ("microsoft_teams", tenant_id, non_person_aad),
    ] {
        sqlx::query(
            "INSERT INTO participant_identities \
             (id, company_id, principal_id, transport, namespace, subject, display_label, status, claim_metadata, provenance) \
             VALUES ($1, $2, $3, $4, $5, $6, 'External Contact', 'verified', '{}'::jsonb, 'system')",
        )
        .bind(Uuid::new_v4())
        .bind(company_id)
        .bind(non_person_principal)
        .bind(tr)
        .bind(ns)
        .bind(subj)
        .execute(p.pool())
        .await
        .unwrap();
    }

    let prompt_id = InteractivePromptId::random();
    let binding_meta = InteractiveDecisionBinding::parse(decision_id, 1, proposal_digest).unwrap();
    for (bid, tr, tk, mk) in [
        (
            slack_binding.id,
            TransportKind::Slack,
            "1735006.1",
            "1735006.1",
        ),
        (
            teams_binding.id,
            TransportKind::MicrosoftTeams,
            "19:ac5@thread.tacv2",
            "teams-prompt-ac5",
        ),
        (
            wa_binding.id,
            TransportKind::WhatsApp,
            "+14155550111",
            "wamid.AC5_PROMPT",
        ),
    ] {
        p.record_prompt_delivery(NewInteractivePromptDelivery {
            company_id,
            prompt_id,
            binding_id: bid,
            transport: tr,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(binding_meta.clone()),
            external_thread_key: Some(ExternalThreadKey::parse(tk).unwrap()),
            external_message_key: ExternalMessageKey::parse(mk).unwrap(),
        })
        .await
        .unwrap();
    }

    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let delivery_wakeups = Arc::new(Notify::new());
    let delivery_worker = build_delivery_worker(
        &p,
        slack_api.clone(),
        teams_client,
        wa_client.clone(),
        Some(delivery_wakeups.clone()),
    );
    let hint_responder = Arc::new(
        ChatInteractiveHintResponder::new(slack_cfg.clone(), slack_api.clone(), p.clone())
            .with_delivery_wakeups(delivery_wakeups.clone()),
    );
    let notice_responder =
        ChatInteractiveHintResponder::new(slack_cfg.clone(), slack_api.clone(), p.clone());
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_inter_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Interactions, slack_cfg, p.clone());
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http.clone(), teams_cfg),
        p.clone(),
        p.clone(),
    );
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());

    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc.clone(),
            )))
            .unwrap()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc.clone(),
            )))
            .unwrap()
            .register(Arc::new(
                WhatsAppInboundDecoder::new(
                    wa_client,
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    p.clone(),
                    None,
                    thread_uc,
                )
                .with_window_store(p.clone()),
            ))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups)
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone())))
            .with_interactive_hint_responder(hint_responder),
    );
    let now = Utc::now();

    // 1. Slack unlinked & non-person click on `opens_modal: true` -> NO views.open, ephemeral hint.
    let modal_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id.as_uuid(),
        "action_id": "request_changes",
        "choice": "request_changes",
        "opens_modal": true
    }))
    .unwrap();
    for (uid, trig, resp_url) in [
        (
            "U_UNLINKED_1",
            "trig_unlinked_1",
            format!("{base_url}/response/unlinked-1"),
        ),
        (
            "U_NON_PERSON",
            "trig_non_person",
            format!("{base_url}/response/non-person"),
        ),
        (
            "U_UNLINKED_2",
            "trig_spoofed",
            "https://hooks.slack.com.evil.test/actions/pwn".into(),
        ),
    ] {
        let payload = serde_json::to_string(&json!({
            "type": "block_actions",
            "team": { "id": "T_AC5" },
            "user": { "id": uid },
            "channel": { "id": "D_AC5" },
            "message": { "ts": "1735006.1" },
            "trigger_id": trig,
            "response_url": resp_url,
            "actions": [{
                "action_id": "request_changes",
                "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
                "value": modal_val
            }]
        }))
        .unwrap();
        let body = serde_urlencoded::to_string([("payload", payload)])
            .unwrap()
            .into_bytes();
        assert_eq!(
            guard
                .admit_at(
                    &slack_inter_verifier,
                    &slack_signed_headers(
                        slack_secret,
                        now.timestamp(),
                        &body,
                        "application/x-www-form-urlencoded",
                    ),
                    Body::from(body),
                    now,
                )
                .await
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        3
    );
    assert!(
        mock.slack_views_open.lock().await.is_empty(),
        "unlinked and non-person clicks must NEVER open a Slack modal"
    );
    let slack_hints = mock.slack_response_urls.lock().await.clone();
    assert_eq!(
        slack_hints.len(),
        2,
        "2 valid response_url hints sent, spoofed host rejected"
    );
    for hint in &slack_hints {
        assert_eq!(hint["response_type"], "ephemeral");
        assert_eq!(hint["replace_original"], false);
        assert_eq!(hint["text"], UNLINKED_ACTOR_APPROVAL_HINT);
    }

    // 2. Teams webhook invokes:
    // (a) Missing/malformed `from.aadObjectId` -> 400 Bad Request (not admitted).
    let bad_aad_invoke = serde_json::to_vec(&json!({
        "type": "invoke",
        "name": "adaptiveCard/action",
        "id": "teams-bad-aad",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": { "id": "19:ac5@thread.tacv2", "tenantId": tenant_id },
        "from": { "id": "29:bad", "aadObjectId": "not-a-uuid" },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "replyToId": "teams-prompt-ac5",
        "value": { "action": { "verb": "approve", "data": { "prompt_id": prompt_id.as_uuid(), "action_id": "approve" } } }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(bad_aad_invoke),
                now
            )
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );

    // (b) Unlinked valid AAD OID and verified non-person principal -> HTTP 200 with UNLINKED hint.
    for (idx, aad) in ["12345678-1234-1234-1234-1234567890ab", non_person_aad]
        .into_iter()
        .enumerate()
    {
        let invoke = serde_json::to_vec(&json!({
            "type": "invoke",
            "name": "adaptiveCard/action",
            "id": format!("teams-unlinked-{idx}"),
            "serviceUrl": base_url,
            "channelId": "msteams",
            "channelData": { "tenant": { "id": tenant_id } },
            "conversation": { "id": "19:ac5@thread.tacv2", "tenantId": tenant_id },
            "from": { "id": format!("29:u-{idx}"), "aadObjectId": aad },
            "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
            "replyToId": "teams-prompt-ac5",
            "value": {
                "action": {
                    "verb": "approve",
                    "data": { "prompt_id": prompt_id.as_uuid(), "action_id": "approve", "choice": "approve" }
                }
            }
        }))
        .unwrap();
        let resp = guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(invoke),
                now,
            )
            .await;
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 16 * 1024)
            .await
            .unwrap();
        let json_body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json_body["value"], UNLINKED_ACTOR_APPROVAL_HINT);
    }
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        2
    );

    // 2c. A linked clicker's Teams outcome (fix-review D2.2): the invoke answer is neutral, so the
    //     notice follows as a durable message, only in a personal chat with the bot, whose one
    //     reader is the clicker. A channel reply would tell everyone, so a channel gets none.
    let dm_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC5 Teams DM".into(),
            slug: "ac5-teams-dm".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let teams_dm = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(dm_desk.id),
            conversation_id: "a:ac5-personal-chat".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "AC5 Teams DM".into(),
            conversation_kind: ExternalConversationKind::DirectMessage,
            observed_member_count: 2,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    use crate::{
        application::transport::{
            InboundEventPayload, InboundEventRecord, InboundPayloadDigest, SafeHeaderFacts,
            chat_kit::{InteractiveHintResponder, interactivity::NOT_A_REVIEWER_NOTICE},
        },
        entities::transport::{ExternalEventKey, InboundEventId, InteractiveCallback},
    };
    for (binding, expected) in [(teams_dm.id, 1_i64), (teams_binding.id, 0)] {
        let payload = InboundEventPayload::parse(b"{}".to_vec()).unwrap();
        let event = InboundEventRecord {
            id: InboundEventId::random(),
            company_id,
            installation_id: Some(teams_inst.id),
            transport: TransportKind::MicrosoftTeams,
            external_event_key: ExternalEventKey::parse(format!("teams-notice-{binding}")).unwrap(),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            payload_digest: InboundPayloadDigest::sha256(&payload),
            payload,
            content_type: None,
            safe_header_facts: SafeHeaderFacts::default(),
            attempt_count: 0,
            max_attempts: 5,
            received_at: now,
        };
        let callback = InteractiveCallback {
            company_id,
            installation_id: Some(teams_inst.id),
            actor_identity: QualifiedIdentity::new(
                TransportKind::MicrosoftTeams,
                IdentityNamespace::parse(tenant_id).unwrap(),
                IdentitySubject::parse("12345678-1234-1234-1234-1234567890ab").unwrap(),
            ),
            binding_id: binding,
            external_message_key: ExternalMessageKey::parse("teams-prompt-ac5").unwrap(),
            prompt_id,
            action_id: "approve".into(),
            note: None,
            callback_correlation_id: format!("cb-teams-notice-{binding}"),
        };
        notice_responder
            .send_clicker_notice(&event, &callback, NOT_A_REVIEWER_NOTICE)
            .await
            .unwrap();
        let notices: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM message_deliveries \
              WHERE company_id = $1 AND destination_binding_id = $2 AND idempotency_key = $3",
        )
        .bind(company_id)
        .bind(binding.as_uuid())
        .bind(format!(
            "notification:clicker-notice:{}",
            event.id.as_uuid()
        ))
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(notices, expected, "Teams clicker notice on {binding}");
    }

    // 3. WhatsApp unlinked interactive taps:
    // Seed existing external_threads for both WhatsApp customers:
    // - `+14155550111` starts with an expired timestamp (25h ago) so the fresh interactive tap
    //   proves `WhatsAppInboundDecoder::with_window_store` monotonically refreshes the 24h window.
    // - `+14155550222` starts 30h ago and taps with an expired timestamp -> 0 Meta HTTP calls.
    let wa_thread_1 = p
        .create_thread(
            company_id,
            AddressTarget::Desk(desk.id),
            "WA customer 1",
            &[EmailAddress::from("wa1@partner.test")],
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO external_threads (id, company_id, channel_id, binding_id, thread_id, external_thread_key, last_inbound_customer_message_at) \
         VALUES ($1, $2, $3, $4, $5, '+14155550111', $6)",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(desk.id)
    .bind(wa_binding.id.as_uuid())
    .bind(wa_thread_1.id)
    .bind(now - ChronoDuration::hours(25))
    .execute(p.pool())
    .await
    .unwrap();
    let wa_thread_2 = p
        .create_thread(
            company_id,
            AddressTarget::Desk(desk.id),
            "WA customer 2",
            &[EmailAddress::from("wa2@partner.test")],
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO external_threads (id, company_id, channel_id, binding_id, thread_id, external_thread_key, last_inbound_customer_message_at) \
         VALUES ($1, $2, $3, $4, $5, '+14155550222', $6)",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(desk.id)
    .bind(wa_binding.id.as_uuid())
    .bind(wa_thread_2.id)
    .bind(now - ChronoDuration::hours(30))
    .execute(p.pool())
    .await
    .unwrap();

    // (a) Fresh timestamp -> inside 24h window -> durable SendText delivered to Meta.
    let wa_in_window = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "5001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "5001002" },
                    "messages": [{
                        "id": "wamid.AC5_UNLINKED_FRESH",
                        "from": "14155550111",
                        "timestamp": now.timestamp().to_string(),
                        "context": { "id": "wamid.AC5_PROMPT" },
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": {
                                "id": format!("ob1:{}:approve", prompt_id.as_uuid()),
                                "title": "Approve"
                            }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_in_window),
                Body::from(wa_in_window),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    let wa_posts = mock.wa_posts.lock().await.clone();
    assert_eq!(wa_posts.len(), 1);
    assert_eq!(wa_posts[0]["to"], "+14155550111");
    assert_eq!(wa_posts[0]["text"]["body"], UNLINKED_ACTOR_APPROVAL_HINT);

    // (b) Expired 24h window -> dead-lettered with 0 new Meta HTTP calls.
    let expired_at = now - ChronoDuration::hours(30);
    p.record_inbound_customer_message_at(
        company_id,
        wa_binding.id,
        &ExternalThreadKey::parse("+14155550222").unwrap(),
        expired_at,
    )
    .await
    .unwrap();
    let wa_expired = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "5001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "5001002" },
                    "messages": [{
                        "id": "wamid.AC5_UNLINKED_EXPIRED",
                        "from": "14155550222",
                        "timestamp": expired_at.timestamp().to_string(),
                        "context": { "id": "wamid.AC5_PROMPT" },
                        "type": "interactive",
                        "interactive": {
                            "type": "button_reply",
                            "button_reply": {
                                "id": format!("ob1:{}:approve", prompt_id.as_uuid()),
                                "title": "Approve"
                            }
                        }
                    }]
                }
            }]
        }]
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_expired),
                Body::from(wa_expired),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 1);
    assert_eq!(
        mock.wa_posts.lock().await.len(),
        1,
        "expired WhatsApp window must make ZERO outbound HTTP calls"
    );
    let (expired_delivery_status, expired_error_class): (String, Option<String>) = sqlx::query_as(
        "SELECT d.status, p.last_error_class \
           FROM message_deliveries AS d \
           JOIN message_delivery_parts AS p ON p.delivery_id = d.id \
          WHERE d.company_id = $1 AND d.transport = 'whatsapp' AND p.part_index = 0 \
          ORDER BY d.created_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(expired_delivery_status, "dead_letter");
    assert_eq!(
        expired_error_class.as_deref(),
        Some("window_expired_template_required")
    );

    let submitted_at: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(
        "SELECT submitted_at FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(submitted_at.is_none(), "unlinked actors must never settle");
    let unlinked_audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM interactive_callback_audits \
          WHERE company_id = $1 AND prompt_id = $2 AND outcome = 'unlinked_actor'",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(unlinked_audits, 7);
}

/// AC6: Slack `request_changes` modal (`views.open`, `modal_opened` ignore, terminal
/// `expired_trigger_id` -> `dead_letter` on attempt 1, `view_submission` settlement with feedback,
/// and live link-code burning on both successful and failed/closed submissions).
#[tokio::test]
async fn ac6_slack_request_changes_modal_terminal_errors_and_link_code_burn() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let reviewer_user = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer_user).await;

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC6 Desk".into(),
            slug: "ac6-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "ac6-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http, slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac6-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC6", owner_id).await;
    mock.register_slack_dm("D_AC6").await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC6".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user,
        slack_inst.id,
        "U_AC6_REV",
    )
    .await
    .unwrap();

    let wf_source = decision_workflow_source(
        json!([{"kind": "principal", "id": reviewer_principal}]),
        false,
        "SECRET-AC6",
    );
    let wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source).await;
    let admitter = WorkflowService::new(
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        Preflight,
    );
    let admitted = admitter
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: wf_binding,
            idempotency_key: IdempotencyKey::parse("ac6-decision").unwrap(),
            input: json!({"value": 1}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let run_id = admitted_run_id(admitted);
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, run_id).await,
        &make_notices(&p),
    )
    .await
    .unwrap()
    .unwrap();
    let (decision_id, proposal_digest): (Uuid, String) = sqlx::query_as(
        "SELECT id, proposal_digest FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    let prompt_id = InteractivePromptId::random();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: slack_binding.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(
            InteractiveDecisionBinding::parse(decision_id, 1, proposal_digest).unwrap(),
        ),
        external_thread_key: Some(ExternalThreadKey::parse("1735007.1").unwrap()),
        external_message_key: ExternalMessageKey::parse("1735007.1").unwrap(),
    })
    .await
    .unwrap();

    let (shutdown_tx, _shutdown_rx) = broadcast::channel::<()>(1);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_inter_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Interactions, slack_cfg, p.clone());
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups)
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let now = Utc::now();

    // 1. Linked reviewer clicks `opens_modal: true` -> `views.open` called, event ignored as
    // `modal_opened`, decision stays open.
    let modal_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id.as_uuid(),
        "action_id": "request_changes",
        "choice": "request_changes",
        "opens_modal": true
    }))
    .unwrap();
    let click_ok = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_AC6" },
        "user": { "id": "U_AC6_REV" },
        "channel": { "id": "D_AC6" },
        "message": { "ts": "1735007.1" },
        "trigger_id": "trig_ac6_open_ok",
        "actions": [{
            "action_id": "request_changes",
            "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
            "value": modal_val
        }]
    }))
    .unwrap();
    let click_ok_body = serde_urlencoded::to_string([("payload", click_ok)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &click_ok_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(click_ok_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let opened_views = mock.slack_views_open.lock().await.clone();
    assert_eq!(opened_views.len(), 1);
    assert_eq!(opened_views[0]["trigger_id"], "trig_ac6_open_ok");
    assert_eq!(
        opened_views[0]["view"]["callback_id"],
        "openbot_request_changes"
    );
    let (ev_status, ignore_reason): (String, Option<String>) = sqlx::query_as(
        "SELECT status, ignore_reason FROM inbound_events WHERE company_id = $1 ORDER BY received_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(ev_status, "ignored");
    assert_eq!(ignore_reason.as_deref(), Some("modal_opened"));
    let open_check: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(
        "SELECT submitted_at FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(open_check.is_none());

    // 2. `expired_trigger_id` lands in `dead_letter` on first attempt (zero retry loop).
    *mock.slack_views_open_error.lock().await = Some("expired_trigger_id".into());
    let click_exp = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_AC6" },
        "user": { "id": "U_AC6_REV" },
        "channel": { "id": "D_AC6" },
        "message": { "ts": "1735007.1" },
        "trigger_id": "trig_ac6_expired",
        "actions": [{
            "action_id": "request_changes",
            "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
            "value": modal_val
        }]
    }))
    .unwrap();
    let click_exp_body = serde_urlencoded::to_string([("payload", click_exp)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &click_exp_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(click_exp_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let (exp_status, exp_attempts): (String, i32) = sqlx::query_as(
        "SELECT status, attempt_count FROM inbound_events WHERE company_id = $1 ORDER BY received_at DESC LIMIT 1",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(exp_status, "dead_letter");
    assert_eq!(exp_attempts, 1);
    *mock.slack_views_open_error.lock().await = None;

    // 3. `view_submission` settles decision with note AND burns live link code.
    let code_1 = issue_identity_link_code(p.as_ref(), company_id, owner_id, slack_inst.id, now)
        .await
        .unwrap();
    let note_1 = format!(
        "Fix pricing table; accidental code {}",
        code_1.code.as_str()
    );
    let private_meta = opened_views[0]["view"]["private_metadata"]
        .as_str()
        .unwrap()
        .to_string();
    let submit_1 = serde_json::to_string(&json!({
        "type": "view_submission",
        "team": { "id": "T_AC6" },
        "user": { "id": "U_AC6_REV" },
        "view": {
            "id": "V_SUB_1",
            "hash": "H_SUB_1",
            "callback_id": "openbot_request_changes",
            "private_metadata": private_meta,
            "state": {
                "values": {
                    "note_block": {
                        "note_input": { "type": "plain_text_input", "value": note_1 }
                    }
                }
            }
        }
    }))
    .unwrap();
    let submit_1_body = serde_urlencoded::to_string([("payload", submit_1)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &submit_1_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(submit_1_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    let (choice, feedback): (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT choice, feedback FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(decision_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(choice.as_deref(), Some("request_changes"));
    assert_eq!(feedback.as_deref(), Some(note_1.as_str()));
    assert_eq!(
        p.redeem_identity_link_code(
            company_id,
            slack_inst.id,
            &QualifiedIdentity::new(
                TransportKind::Slack,
                IdentityNamespace::parse("T_AC6").unwrap(),
                IdentitySubject::parse("U_ATTACKER").unwrap(),
            ),
            &code_1.code,
            None,
        )
        .await
        .unwrap(),
        LinkCodeRedemption::Refused,
        "link code in settled modal note must be burned"
    );

    // 4. Second `view_submission` (now after decision is closed) ALSO burns its live link code!
    let code_2 = issue_identity_link_code(p.as_ref(), company_id, owner_id, slack_inst.id, now)
        .await
        .unwrap();
    let note_2 = format!("Late submission with code {}", code_2.code.as_str());
    let submit_2 = serde_json::to_string(&json!({
        "type": "view_submission",
        "team": { "id": "T_AC6" },
        "user": { "id": "U_AC6_REV" },
        "view": {
            "id": "V_SUB_2",
            "hash": "H_SUB_2",
            "callback_id": "openbot_request_changes",
            "private_metadata": private_meta,
            "state": {
                "values": {
                    "note_block": {
                        "note_input": { "type": "plain_text_input", "value": note_2 }
                    }
                }
            }
        }
    }))
    .unwrap();
    let submit_2_body = serde_urlencoded::to_string([("payload", submit_2)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &submit_2_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(submit_2_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        inbound_worker
            .drain_once(shutdown_tx.subscribe())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        p.redeem_identity_link_code(
            company_id,
            slack_inst.id,
            &QualifiedIdentity::new(
                TransportKind::Slack,
                IdentityNamespace::parse("T_AC6").unwrap(),
                IdentitySubject::parse("U_ATTACKER").unwrap(),
            ),
            &code_2.code,
            None,
        )
        .await
        .unwrap(),
        LinkCodeRedemption::Refused,
        "link code in closed/failed modal submission must still be burned at decode time"
    );
}

/// AC7: Competing linked clicks across Slack & Teams on two cards sharing one `prompt_id` settle
/// exactly once (`Applied`), second observes `AlreadySettled`/`Closed`, and both cards refresh.
#[tokio::test]
async fn ac7_competing_linked_clicks_across_slack_and_teams_shared_prompt() {
    let mock = MockProviderState::new();
    let (base_url, _server) = start_mock_provider(mock.clone()).await;

    let mut fixture = Fixture::new().await;
    fixture.persistence = PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let p = Arc::new(fixture.persistence.clone());
    let company_id = fixture.target.company.as_uuid();
    let owner_id = fixture.target.actor.user_id();
    let reviewer_a = member(&fixture, "admin").await;
    let reviewer_b = member(&fixture, "admin").await;
    let principal_a = fixture.principal(reviewer_a).await;
    let principal_b = fixture.principal(reviewer_b).await;

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "AC7 Race Desk".into(),
            slug: "ac7-race-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let wf_source = decision_workflow_source(
        json!([
            {"kind": "principal", "id": principal_a},
            {"kind": "principal", "id": principal_b}
        ]),
        false,
        "SECRET-AC7",
    );
    let wf_binding = publish_and_bind_message_workflow(&fixture, desk.id, wf_source).await;
    let admitter = WorkflowService::new(
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        p.as_ref().clone(),
        Preflight,
    );
    let admitted = admitter
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: fixture.target.company,
            actor: fixture.target.actor,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
            trigger: TriggerRef::new(
                fixture.target.company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id: wf_binding,
            idempotency_key: IdempotencyKey::parse("ac7-race").unwrap(),
            input: json!({"value": 1}),
            rerun_of: None,
            delivery_policy: DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let run_id = admitted_run_id(admitted);
    p.park_decision(
        activation_scope_for_run(&p, fixture.target.company, run_id).await,
        &make_notices(&p),
    )
    .await
    .unwrap()
    .unwrap();
    let (decision_id, proposal_digest): (Uuid, String) = sqlx::query_as(
        "SELECT id, proposal_digest FROM workflow_decisions WHERE company_id = $1 AND run_id = $2",
    )
    .bind(company_id)
    .bind(run_id)
    .fetch_one(p.pool())
    .await
    .unwrap();

    let http = chat_http_for(&base_url);
    let slack_secret = "ac7-slack-secret";
    let slack_cfg = slack_config_for(&base_url, slack_secret);
    let slack_api = SlackApiClient::new(http.clone(), slack_cfg.api_origin.clone());
    let slack_svc = SlackInstallationService::new(
        slack_cfg.clone(),
        slack_api.clone(),
        SlackOAuthStateCodec::new("ac7-slack-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let slack_inst = install_slack(&p, company_id, "T_AC7", owner_id).await;
    mock.register_slack_dm("D_AC7").await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "D_AC7".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(http.clone(), teams_cfg.clone());
    let teams_svc = TeamsInstallationService::new(
        teams_cfg.clone(),
        teams_client.clone(),
        TeamsConsentStateCodec::new("ac7-teams-state-secret-32-bytes!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let tenant_id = "dddddddd-1111-2222-3333-eeeeeeeeeeee";
    let teams_inst = teams_svc
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_TEAMS_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "AC7 Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec![],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:ac7@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "AC7 Teams".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 4,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    link_chat_account(p.as_ref(), company_id, reviewer_a, slack_inst.id, "U_AC7_A")
        .await
        .unwrap();
    let aad_b = "eeeeeeee-1111-2222-3333-ffffffffffff";
    link_chat_account(p.as_ref(), company_id, reviewer_b, teams_inst.id, aad_b)
        .await
        .unwrap();

    // Post both cards sharing ONE `prompt_id` through DeliveryComposer + DeliveryWorker.
    let prompt_id = InteractivePromptId::random();
    let prompt = InteractivePrompt::parse(
        prompt_id,
        InteractivePromptKind::HumanDecision,
        "AC7 Approval",
        "Race test",
        vec![],
        vec![
            InteractiveAction::parse("approve", "Approve", InteractiveActionStyle::Primary, false)
                .unwrap(),
            InteractiveAction::parse(
                "request_changes",
                "Request Changes",
                InteractiveActionStyle::Danger,
                false,
            )
            .unwrap(),
        ],
        Some(InteractiveDecisionBinding::parse(decision_id, 1, proposal_digest.clone()).unwrap()),
    )
    .unwrap();
    let composer = DeliveryComposer::new(all_renderers(), p.clone());
    let content = CanonicalContent::parse("AC7 Approval", "Race test").unwrap();
    for (bid, tr, inst_id, ep, tk, kind) in [
        (
            slack_binding.id,
            TransportKind::Slack,
            slack_inst.id,
            "D_AC7",
            Some("1735008.1"),
            ExternalConversationKind::DirectMessage,
        ),
        (
            teams_binding.id,
            TransportKind::MicrosoftTeams,
            teams_inst.id,
            "19:ac7@thread.tacv2",
            None,
            ExternalConversationKind::PrivateChannel,
        ),
    ] {
        let composed = composer
            .compose(DeliveryRequest {
                company_id,
                target: AddressTarget::Desk(desk.id),
                message_id: CanonicalMessageId::random(),
                correlation_id: CorrelationId::new(),
                purpose: DeliveryPurpose::Notification,
                source_key: format!("ac7:card:{}", bid.as_uuid()),
                content: &content,
                context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                    transport: tr,
                    installation_id: inst_id,
                    binding_id: bid,
                    external_endpoint_key: ExternalEndpointKey::parse(ep).unwrap(),
                    external_thread_key: tk.map(|s| ExternalThreadKey::parse(s).unwrap()),
                    reply_to_message_key: None,
                    interactive_prompt: Some(prompt.clone()),
                    card_refresh: None,
                    author_label: None,
                    conversation_kind: Some(kind),
                })),
            })
            .await
            .unwrap();
        let mut tx = p.pool().begin().await.unwrap();
        let notif = crate::transport::NewBindingNotificationDelivery {
            id: composed.delivery.id,
            company_id,
            target: AddressTarget::Desk(desk.id),
            destination_binding_id: bid,
            correlation_id: composed.delivery.correlation_id,
            transport: tr,
            idempotency_key: composed.delivery.idempotency_key,
            max_attempts: composed.delivery.max_attempts,
            parts: composed.delivery.parts,
        };
        crate::adapters::persistence::delivery::enqueue::insert_binding_notification_delivery_on(
            &mut tx, &notif,
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO message_delivery_interactive_prompts \
             (delivery_id, company_id, prompt_id, binding_id, transport, prompt_kind, decision_id, expected_revision, expected_artifact, external_thread_key) \
             VALUES ($1, $2, $3, $4, $5, 'human_decision', $6, 1, $7, $8)",
        )
        .bind(notif.id.as_uuid())
        .bind(company_id)
        .bind(prompt_id.as_uuid())
        .bind(bid.as_uuid())
        .bind(tr.as_str())
        .bind(decision_id)
        .bind(&proposal_digest)
        .bind(tk)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let (shutdown_tx, mut shutdown_rx) = broadcast::channel::<()>(1);
    let delivery_worker = build_delivery_worker(
        &p,
        slack_api.clone(),
        teams_client,
        WhatsAppCloudClient::new(http.clone(), wa_config_for(&base_url, "wa")),
        None,
    );
    assert!(delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() >= 2);
    let slack_ts = mock.slack_posts.lock().await[0]["_ts"]
        .as_str()
        .unwrap()
        .to_string();
    let teams_act = mock.teams_posts.lock().await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();

    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_inter_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Interactions, slack_cfg, p.clone());
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http, teams_cfg),
        p.clone(),
        p.clone(),
    );
    let now = Utc::now();

    let slack_click_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id.as_uuid(),
        "action_id": "approve",
        "choice": "approve"
    }))
    .unwrap();
    let slack_click_json = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_AC7" },
        "user": { "id": "U_AC7_A" },
        "channel": { "id": "D_AC7" },
        "message": { "ts": slack_ts },
        "trigger_id": "trig_ac7_race",
        "actions": [{
            "action_id": "approve",
            "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
            "value": slack_click_val
        }]
    }))
    .unwrap();
    let slack_click_body = serde_urlencoded::to_string([("payload", slack_click_json)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &slack_click_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(slack_click_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    let teams_click_body = serde_json::to_vec(&json!({
        "type": "invoke",
        "name": "adaptiveCard/action",
        "id": "teams-ac7-race",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_id } },
        "conversation": { "id": "19:ac7@thread.tacv2", "tenantId": tenant_id },
        "from": { "id": "29:b", "aadObjectId": aad_b },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "replyToId": teams_act,
        "value": {
            "action": {
                "verb": "request_changes",
                "data": {
                    "prompt_id": prompt_id.as_uuid(),
                    "action_id": "request_changes",
                    "choice": "request_changes",
                    "openbot_note": "Competing Teams revision"
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(teams_click_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    // Race 2 competing InboundEventWorkers behind a Barrier!
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc.clone(),
            )))
            .unwrap()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                thread_uc,
            )))
            .unwrap(),
    );
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let p = p.clone();
        let decoders = decoders.clone();
        let wakeups = wakeups.clone();
        let barrier = barrier.clone();
        let shutdown_tx = shutdown_tx.clone();
        handles.push(tokio::spawn(async move {
            let worker = Arc::new(
                InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups)
                    .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p))),
            );
            barrier.wait().await;
            while worker.drain_once(shutdown_tx.subscribe()).await.unwrap() > 0 {}
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    let outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM interactive_callback_audits WHERE company_id = $1 AND prompt_id = $2 ORDER BY outcome ASC",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(outcomes.len(), 2, "both callbacks audited: {outcomes:?}");
    assert_eq!(
        outcomes.iter().filter(|o| o.as_str() == "settled").count(),
        1,
        "exactly one claimant must settle: {outcomes:?}"
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|o| matches!(o.as_str(), "already_settled" | "closed"))
            .count(),
        1,
        "second claimant must observe already_settled/closed: {outcomes:?}"
    );

    while delivery_worker.drain_once(&mut shutdown_rx).await.unwrap() > 0 {}
    assert!(
        !mock.slack_updates.lock().await.is_empty(),
        "Slack card sharing prompt_id must be refreshed"
    );
    assert!(
        !mock.teams_updates.lock().await.is_empty(),
        "Teams card sharing prompt_id must be refreshed"
    );

    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM interactive_prompt_deliveries WHERE company_id = $1 AND prompt_id = $2",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(statuses.len(), 2);
    assert!(
        statuses.iter().all(|s| {
            s == InteractivePromptDeliveryStatus::Updated.as_str()
                || s == InteractivePromptDeliveryStatus::Closed.as_str()
        }),
        "both prompt deliveries must leave active state: {statuses:?}"
    );
}
