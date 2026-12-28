//! End-to-end cross-transport verification suite for Phase p05 (`WM-P05-B1` / Batch 05A):
//!
//! 1. Multi-transport mirroring without echo loops (Email + Slack + Teams).
//! 2. Cross-channel `decision.human` approval sync (Slack + Teams + `/ui`) and late click refusal.
//! 3. Two-company tenant isolation & access boundary proofs across Slack, Teams, and WhatsApp.
//! 4. Competing-claimants concurrency suite (4 `InboundEventWorker` + 4 `DeliveryWorker` tasks)
//!    with fenced leases, per-installation `429 Retry-After` pacing, and exactly-one settlement.
//! 5. Zero-egress `guarded_http` wall check for Slack, Teams, and WhatsApp provider clients.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use crate::adapters::persistence::test_support::link_chat_account;
use async_trait::async_trait;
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
use tokio::sync::{Barrier, Mutex, broadcast};
use uuid::Uuid;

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
            delivery::enqueue::insert_delivery_on,
            test_support::{create_channel, own_database},
            workflow::tests::admission_tests::decision_tests::DecisionFixture,
        },
        protocols::{
            chat_kit::{ChatHttpClient, compute_hmac_sha256_hex},
            email::EmailRenderer,
            slack::{
                SlackApiClient, SlackAppConfig, SlackBindingRequest, SlackConversationInfo,
                SlackEgressClient, SlackInboundDecoder, SlackInstallationService,
                SlackOAuthStateCodec, SlackPostMessageRequest, SlackRenderer,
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
        ports::{channel::ChannelWrite, integration::ChannelBindingPersistence},
        services::{
            delivery_worker::DeliveryWorker,
            inbound_event_worker::{InboundEventWakeups, InboundEventWorker},
        },
        settings::ThreadSettings,
        transport::{
            BoundedVec, CanonicalContent, ChatDeliveryContext, DeliveryComposer, DeliveryContext,
            DeliveryRecord, DeliveryRequest, EmailIngressFacts, InboundDraft,
            InboundEventDecoderRegistry, InboundRouting, IngressDirectives, IngressPolicyFacts,
            ProviderSendOutcome, RenderedPart, TransportRegistry, TransportRenderers,
            TransportSender,
            chat_kit::{
                ChatDeliveryEngine, ChatRateLimiter, InteractiveCallbackRouter,
                InteractivePromptDeliveryStore, NewInteractivePromptDelivery, TokenBucketPolicy,
            },
        },
        use_cases::{
            company::{CompanyPersistence, CompanyWrite},
            integration::{
                CredentialScope, InstallationCredentialStore, InstallationPersistence,
                InstallationWrite,
            },
            thread::{
                InboundIngestPorts, InboundMessage, IngressOrigin, ThreadStores, ThreadUseCases,
            },
            user::UserPersistence,
        },
        workflow::http::HttpOrigin,
    },
    entities::{
        address::AddressTarget,
        auth::AuthVerdict,
        correlation::CorrelationId,
        creation::CreationProvenance,
        message::CanonicalMessageId,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, DeliveryPurpose, ExternalConversationKind,
            ExternalEndpointKey, ExternalMessageKey, ExternalTenantKey, ExternalThreadKey,
            IdentityNamespace, IdentitySubject, IntegrationCredentialKind, InteractiveAction,
            InteractiveActionStyle, InteractiveDecisionBinding, InteractivePrompt,
            InteractivePromptDeliveryStatus, InteractivePromptId, InteractivePromptKind,
            QualifiedIdentity, TransportKind,
        },
    },
};

// Throwaway test-only RSA-2048 fixture (DER base64, zero PEM headers) for real RS256 Teams JWTs.
const TEST_RSA_KID: &str = "p05-teams-kid-1";
const TEST_RSA_N: &str = "z_mGO7MLclbvU5JhUCEKhlFEQ-lUnWcp8Bhvvv_cxdQcgEsCu5dnJXGg6uVb6jX475_VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr--818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37_nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat-gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO-l4i81GJZyFcVz3u4dGSB-amkK_Z0_eTfI2dduUFW11i-FXrw7rqQRaKw";
const TEST_RSA_E: &str = "AQAB";
const TEST_RSA_DER_B64: &str = "MIIEowIBAAKCAQEAz/mGO7MLclbvU5JhUCEKhlFEQ+lUnWcp8Bhvvv/cxdQcgEsCu5dnJXGg6uVb6jX475/VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr++818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37/nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat+gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO+l4i81GJZyFcVz3u4dGSB+amkK/Z0/eTfI2dduUFW11i+FXrw7rqQRaKwIDAQABAoIBAQCrfx17uSblQF7V0U1BoB1nqTfbsFq/+UQR4nSzUZWh5EkkWbaFLlI2BD8ns75ZoewG3QvtuU/7nkedXXbfAXFNQtMSYuJJNGQyBVbRcKO+9dQzRNw0xjVgoLhlwgjDuvPzCMs80oLvOQJyyMvMRJgbrWa81olUO5BxvunomDMIW2s8Bgm60ykou3IBzpgdHdcEE5ONXcbQC7RBiuw45vsRVz0VMVWdHfPih66T/jYzKxpKvemxx8PUWcNei1rmOVMB+xdRjS3g1j+uf5YB8FUurEeG3Vm88jC14U0KcWMxlT7Dk4mxDn+UiiA9AkA4ehgzTwvDb6t4MJa1M2ixBbIxAoGBAO94iP0os7j1KbwqM1KXARgUHFZ24NNN6DOFdvj7Gs/FpJlKG2GnFWyRd5ZnRov0JZvvj9gOYgTrGitPz/FZK58OMlLItQxckFk1Vb4B0ZLSZhB/UkCdHMj+fPha9GoGK8Ic4IB2xzNArTD9PLp3wAc2t6ccfZ97ZGk3hQS3XtXPAoGBAN5Uc1WX7lISSOraQtcetLkWoo8hEk3ZlgpmYMvxIpvsO1myJgFWunXTNFEAEsvpM96GUJ5klQ/h8Xv8B9gVxR7Qiefs/vDRD+24aPNI8ThswCn+0szv2dZi1OsLTlUGtSw3r3RY19seYcH1JwU0FT9WJaUXDFvDhSHAVlNYPWjlAoGAdR4KQWYKn8anZrNs7lOT4WbUhSUWx8EucyQvD44fisYqvh2UTqocvEBYsGJKCmCZlC4Rt6UxIx6oac5a8LqfruaOjhZDFYyfvEFtccQJ7zifWioq3Bb64QI1tHEnYEMsW38r/SgaPGLBUVhIvxmZ/O0x3LT+a2U5sovIronQA9kCgYAVguxJ2tJnRHejqYyQDduEkQkXeiawO55F0VQKR4GGvpubeR4uQPr3jYDhWXV4H08yd6JzQN4fVEguK9uCb9DLw3ekZgzgtgmpgY8+As+8GuGY7pvs0kQsdxGM0GI63dRHu/eQ9UulWtIwlwy4dyqbHzWzPIConElUU6zGkaIXdQKBgEZWMBjH06YNJhJ1yagGTTBL2mUzFo2/nwSveg5TJvpJ5kUCu41VZkRjkxWgdrQ3cgk7uTD3OFs8qr5PoknS43SVBuqv3FHpbhtkGJb4uEDmo0qPOsRRVxFdVFyPZweVVaW7JBXloWBIihyiryGLNKJXbXPnBw9KvHs1i/AmdZRE";
const TEST_TEAMS_APP_ID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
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

fn teams_auth_headers(service_url: &str) -> HeaderMap {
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

fn slack_signed_headers(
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

fn wa_signed_headers(secret: &str, body: &[u8]) -> HeaderMap {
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

/// Recording Email transport sender so we capture frozen RFC payloads without external SMTP.
#[derive(Clone, Default)]
struct RecordingEmailSender {
    sent: Arc<Mutex<Vec<Value>>>,
}

#[async_trait]
impl TransportSender for RecordingEmailSender {
    fn transport(&self) -> TransportKind {
        TransportKind::Email
    }

    async fn send(&self, delivery: &DeliveryRecord, part: &RenderedPart) -> ProviderSendOutcome {
        let mut sent = self.sent.lock().await;
        sent.push(json!({
            "delivery_id": delivery.id.as_uuid().to_string(),
            "part_key": part.key.as_str(),
        }));
        ProviderSendOutcome::Delivered {
            provider_key: Some(
                ExternalMessageKey::parse(format!(
                    "<mirror-{}@example.test>",
                    delivery.id.as_uuid()
                ))
                .unwrap(),
            ),
        }
    }
}

/// Unified local mock server serving Slack Web API, Teams OIDC/Token/Bot Connector, and WhatsApp
/// Meta Cloud API on one loopback listener for deterministic cross-transport testing.
#[derive(Clone)]
struct UnifiedMockState {
    base_url: Arc<Mutex<String>>,
    slack_channels: Arc<Mutex<HashMap<String, SlackConversationInfo>>>,
    slack_posts: Arc<Mutex<Vec<Value>>>,
    slack_updates: Arc<Mutex<Vec<Value>>>,
    teams_posts: Arc<Mutex<Vec<Value>>>,
    teams_updates: Arc<Mutex<Vec<Value>>>,
    wa_posts: Arc<Mutex<Vec<Value>>>,
    rate_limit_next_slack_post: Arc<AtomicBool>,
    seq: Arc<AtomicUsize>,
}

impl UnifiedMockState {
    fn new() -> Self {
        Self {
            base_url: Arc::new(Mutex::new(String::new())),
            slack_channels: Arc::new(Mutex::new(HashMap::new())),
            slack_posts: Arc::new(Mutex::new(Vec::new())),
            slack_updates: Arc::new(Mutex::new(Vec::new())),
            teams_posts: Arc::new(Mutex::new(Vec::new())),
            teams_updates: Arc::new(Mutex::new(Vec::new())),
            wa_posts: Arc::new(Mutex::new(Vec::new())),
            rate_limit_next_slack_post: Arc::new(AtomicBool::new(false)),
            seq: Arc::new(AtomicUsize::new(1)),
        }
    }

    async fn register_private_slack_channel(&self, id: &str, name: &str) {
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

async fn start_unified_mock(state: UnifiedMockState) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/api/conversations.info", get(mock_slack_conv_info))
        .route("/api/chat.postMessage", post(mock_slack_post))
        .route("/api/chat.update", post(mock_slack_update))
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
    State(state): State<UnifiedMockState>,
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
    State(state): State<UnifiedMockState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if state
        .rate_limit_next_slack_post
        .swap(false, Ordering::SeqCst)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "1")],
            Json(json!({ "ok": false, "error": "ratelimited" })),
        )
            .into_response();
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
        .into_response()
}

async fn mock_slack_update(
    State(state): State<UnifiedMockState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if state
        .rate_limit_next_slack_post
        .swap(false, Ordering::SeqCst)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "1")],
            Json(json!({ "ok": false, "error": "ratelimited" })),
        )
            .into_response();
    }
    state.slack_updates.lock().await.push(body.clone());
    (
        StatusCode::OK,
        Json(json!({ "ok": true, "channel": body["channel"], "ts": body["ts"] })),
    )
        .into_response()
}

async fn mock_teams_openid(State(state): State<UnifiedMockState>) -> impl IntoResponse {
    let base = state.base_url.lock().await.clone();
    Json(json!({
        "issuer": TEST_TEAMS_ISSUER,
        "jwks_uri": format!("{base}/openid/jwks"),
    }))
}

async fn mock_teams_jwks() -> impl IntoResponse {
    Json(json!({
        "keys": [{
            "kty": "RSA",
            "kid": TEST_RSA_KID,
            "use": "sig",
            "alg": "RS256",
            "n": TEST_RSA_N,
            "e": TEST_RSA_E
        }]
    }))
}

async fn mock_teams_token() -> impl IntoResponse {
    Json(json!({
        "token_type": "Bearer",
        "expires_in": 3600,
        "access_token": "teams-access-token-p05"
    }))
}

async fn mock_teams_post(
    State(state): State<UnifiedMockState>,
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
    State(state): State<UnifiedMockState>,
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
    State(state): State<UnifiedMockState>,
    Path((conv_id, act_id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    body["_conv_id"] = json!(conv_id);
    body["_id"] = json!(act_id);
    state.teams_updates.lock().await.push(body);
    (StatusCode::OK, Json(json!({ "id": act_id })))
}

/// Graph's phone-number list for the business accounts these tests connect (finding 01 #3):
/// each account `<n>001` owns number `<n>002`.
async fn mock_wa_business_numbers(Path(waba_id): Path<String>) -> impl IntoResponse {
    let number = waba_id
        .strip_suffix("001")
        .map(|stem| format!("{stem}002"))
        .unwrap_or_default();
    Json(json!({ "data": [{ "id": number }] }))
}

async fn mock_wa_post(
    State(state): State<UnifiedMockState>,
    Path(phone_number_id): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    let seq = state.seq.fetch_add(1, Ordering::SeqCst);
    let wamid = format!("wamid.P05_{seq}");
    body["_phone_number_id"] = json!(phone_number_id);
    body["_wamid"] = json!(wamid);
    state.wa_posts.lock().await.push(body);
    (
        StatusCode::OK,
        Json(json!({ "messaging_product": "whatsapp", "messages": [{ "id": wamid }] })),
    )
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

fn chat_http_for(base_url: &str) -> ChatHttpClient {
    ChatHttpClient::new(
        HttpDestinationPolicy::new([base_url.to_string()]).expect("valid local test origin"),
    )
}

fn build_all_renderers() -> Arc<TransportRenderers> {
    Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new("example.test")))
            .unwrap()
            .register(Arc::new(SlackRenderer::new()))
            .unwrap()
            .register(Arc::new(TeamsRenderer::new()))
            .unwrap()
            .register(Arc::new(WhatsAppRenderer::new()))
            .unwrap(),
    )
}

fn build_thread_use_cases(p: &Arc<PostgresPersistence>) -> Arc<ThreadUseCases> {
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
        build_all_renderers(),
        Arc::new(ThreadSettings {
            max_spam_score: 5.0,
            mail_domain: "example.test".into(),
        }),
    ))
}

fn slack_config_for(base_url: &str, signing_secret: Option<&str>) -> Arc<SlackAppConfig> {
    Arc::new(SlackAppConfig {
        api_origin: HttpOrigin::parse(base_url).unwrap(),
        signing_secret: signing_secret.map(|s| SecretString::from(s.to_string())),
        client_id: Some("slack-client-p05".into()),
        client_secret: Some(SecretString::from("slack-secret-p05".to_string())),
        ..Default::default()
    })
}

fn teams_config_for(base_url: &str) -> Arc<TeamsAppConfig> {
    Arc::new(TeamsAppConfig::for_test(
        Some(TEST_TEAMS_APP_ID.into()),
        Some("teams-client-secret-p05".into()),
        format!("{base_url}/openid/.well-known"),
        format!("{base_url}/oauth/{{tenant_id}}/token"),
        vec!["127.0.0.1".into()],
        vec![TEST_TEAMS_ISSUER.into()],
        true,
    ))
}

fn wa_config_for(base_url: &str, secret: Option<&str>) -> Arc<WhatsAppAppConfig> {
    Arc::new(WhatsAppAppConfig::for_test(
        format!("{base_url}/v21.0"),
        secret.map(ToOwned::to_owned),
        secret.map(|_| "verify-token-p05".to_string()),
        1024 * 1024,
        vec!["127.0.0.1".into()],
        true,
    ))
}

fn make_slack_service(
    p: &Arc<PostgresPersistence>,
    http: ChatHttpClient,
    cfg: Arc<SlackAppConfig>,
) -> (SlackApiClient, SlackInstallationService) {
    let api = SlackApiClient::new(http, cfg.api_origin.clone());
    let svc = SlackInstallationService::new(
        cfg,
        api.clone(),
        SlackOAuthStateCodec::new("p05-slack-oauth-state-secret-32b!"),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    (api, svc)
}

fn make_teams_service(
    p: &Arc<PostgresPersistence>,
    http: ChatHttpClient,
    cfg: Arc<TeamsAppConfig>,
) -> (TeamsBotConnectorClient, TeamsInstallationService) {
    let client = TeamsBotConnectorClient::new(http, cfg.clone());
    let svc = TeamsInstallationService::new(
        cfg,
        client.clone(),
        TeamsConsentStateCodec::new("p05-teams-consent-state-secret-32b!"),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    (client, svc)
}

async fn install_slack_fixture(
    p: &Arc<PostgresPersistence>,
    company_id: Uuid,
    team_id: &str,
    actor: Uuid,
) -> crate::entities::transport::IntegrationInstallation {
    let inst = p
        .install(InstallationWrite {
            company_id,
            transport: TransportKind::Slack,
            external_tenant_key: ExternalTenantKey::parse(team_id).unwrap(),
            display_name: format!("Slack {team_id}"),
            granted_scopes: vec!["chat:write".into(), "groups:read".into()],
            metadata: json!({ "bot_user_id": "U_OPENBOT_BOT" }),
            actor: CreationProvenance::user(actor),
        })
        .await
        .expect("install slack");
    p.store_credential(
        &CredentialScope {
            company_id,
            installation_id: inst.id,
            transport: TransportKind::Slack,
            kind: IntegrationCredentialKind::BotAccessToken,
        },
        SecretString::from(format!("xoxb-token-{team_id}")),
    )
    .await
    .unwrap();
    inst
}

async fn connect_teams_fixture(
    svc: &TeamsInstallationService,
    company_id: Uuid,
    tenant_uuid: &str,
    base_url: &str,
    display_name: &str,
    actor: Uuid,
) -> crate::entities::transport::IntegrationInstallation {
    svc.connect_installation(ConnectTeamsInstallationRequest {
        company_id,
        tenant_id: tenant_uuid.into(),
        app_id: TEST_TEAMS_APP_ID.into(),
        client_secret: SecretString::from("teams-client-secret-p05".to_string()),
        service_url: base_url.into(),
        display_name: display_name.into(),
        bot_name: Some("OpenBot".into()),
        granted_scopes: vec!["https://api.botframework.com/.default".into()],
        actor: CreationProvenance::user(actor),
    })
    .await
    .expect("connect teams installation")
}

/// 05A-1: Multi-transport mirroring without echo loops.
/// A desk bound simultaneously to Email + Slack + Teams receives a Slack message ->
/// canonical thread records once -> mirrors to Email and Teams -> excludes source Slack binding ->
/// provider echoes back on Slack, Teams, and Email are ignored with zero secondary runs/messages.
#[tokio::test]
async fn workplace_messaging_multi_transport_mirroring_without_echo_loops() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let mock = UnifiedMockState::new();
    let (base_url, server) = start_unified_mock(mock.clone()).await;

    let (company_id, owner_id) = setup_company(&p, "mirror").await;
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Multi-Transport Desk".into(),
            slug: "multi-desk".into(),
            participant_emails: Some(vec!["@public".into(), "ops-mirror@partner.test".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk");

    let http = chat_http_for(&base_url);
    let slack_secret = "slack-mirror-secret";
    let slack_cfg = slack_config_for(&base_url, Some(slack_secret));
    let (slack_api, slack_svc) = make_slack_service(&p, http.clone(), slack_cfg.clone());
    let teams_cfg = teams_config_for(&base_url);
    let (teams_client, teams_svc) = make_teams_service(&p, http.clone(), teams_cfg.clone());

    let slack_inst = install_slack_fixture(&p, company_id, "T_MIRROR_1", owner_id).await;
    mock.register_private_slack_channel("G_MIRROR_1", "ops-private")
        .await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_MIRROR_1".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("bind slack");

    let tenant_uuid = "11111111-1111-1111-1111-111111111111";
    let teams_inst = connect_teams_fixture(
        &teams_svc,
        company_id,
        tenant_uuid,
        &base_url,
        "Mirror Teams",
        owner_id,
    )
    .await;
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:mirror-conv@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "Ops Teams".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 4,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("bind teams");

    // Verify all 3 active bindings exist on the single desk (Email + Slack + Teams).
    let active_bindings = p
        .active_bindings_for_target(company_id, AddressTarget::Desk(desk.id))
        .await
        .unwrap();
    assert_eq!(active_bindings.len(), 3);
    let email_binding = active_bindings
        .iter()
        .find(|b| b.transport == TransportKind::Email)
        .expect("canonical email binding")
        .clone();

    let thread_use_cases = build_thread_use_cases(&p);
    let wakeups = InboundEventWakeups::new();
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let slack_events_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, slack_cfg.clone(), p.clone());
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http, teams_cfg),
        p.clone(),
        p.clone(),
    );

    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                thread_use_cases.clone(),
            )))
            .unwrap()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                thread_use_cases.clone(),
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        wakeups,
    ));

    let email_sender = Arc::new(RecordingEmailSender::default());
    let fast_policy = TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let registry = Arc::new(
        TransportRegistry::new()
            .register(
                Arc::new(EmailRenderer::new("example.test")),
                email_sender.clone(),
            )
            .unwrap()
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
            .unwrap(),
    );
    let delivery_worker = DeliveryWorker::new(p.clone(), registry);

    // Finding 01 #4: an email copy of a chat message goes only to addresses a desk editor
    // listed for exactly that purpose (here two), never to the intake allowlist.
    crate::application::ports::channel::ChannelPersistence::set_chat_mirror_recipients(
        p.as_ref(),
        company_id,
        desk.id,
        &[
            crate::entities::value_objects::EmailAddress::from("mirror-lead@example.test"),
            crate::entities::value_objects::EmailAddress::from("mirror-ops@example.test"),
        ],
    )
    .await
    .unwrap();

    // 1. Human sends a message in Slack.
    let now = Utc::now();
    let slack_event = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_MIRROR_1",
        "event_id": "Ev_MIRROR_HUMAN_1",
        "event": {
            "type": "message",
            "channel": "G_MIRROR_1",
            "user": "U_HUMAN_ALICE",
            "text": "Customer outage on EU-West gateway",
            "ts": "1735000100.000100"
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
                    &slack_event,
                    "application/json"
                ),
                Body::from(slack_event),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    let (_itx, irx) = broadcast::channel(1);
    let (_dtx, mut drx) = broadcast::channel(1);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    // Canonical thread & message recorded ONCE.
    let msg_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE company_id = $1")
        .bind(company_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(msg_count, 1);
    let intent_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_message_intents WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(intent_count, 1);

    // Mirror deliveries planned atomically: Email + Teams ONLY; source Slack binding EXCLUDED!
    let delivery_rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT source_binding_id, destination_binding_id, transport FROM message_deliveries WHERE company_id = $1 ORDER BY transport ASC",
    )
    .bind(company_id)
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        delivery_rows.len(),
        2,
        "must mirror to Email and Teams only"
    );
    for (src, dst, _) in &delivery_rows {
        assert_eq!(*src, slack_binding.id.as_uuid());
        assert_ne!(*dst, slack_binding.id.as_uuid());
    }
    let destinations: Vec<Uuid> = delivery_rows.iter().map(|r| r.1).collect();
    assert!(destinations.contains(&email_binding.id.as_uuid()));
    assert!(destinations.contains(&teams_binding.id.as_uuid()));

    // Drain DeliveryWorker: Email and Teams both receive the mirror; Slack receives ZERO posts!
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    assert_eq!(email_sender.sent.lock().await.len(), 1);
    assert_eq!(mock.teams_posts.lock().await.len(), 1);
    assert_eq!(mock.slack_posts.lock().await.len(), 0);

    // Finding 01 #4: the mirror says whose words they are, as plain text, and only the listed
    // addresses receive the email copy.
    {
        let teams_posts = mock.teams_posts.lock().await;
        let mirror = &teams_posts[0];
        assert_eq!(mirror["textFormat"], "plain", "{mirror}");
        let text = mirror["text"].as_str().unwrap();
        assert!(
            text.starts_with("U_HUMAN_ALICE (via Slack):\n"),
            "attributed to the sender: {text}"
        );
    }
    let email_payload: Value = sqlx::query_scalar(
        "SELECT part.payload FROM message_delivery_parts AS part \
           JOIN message_deliveries AS delivery ON delivery.id = part.delivery_id \
          WHERE delivery.company_id = $1 AND delivery.transport = 'email'",
    )
    .bind(company_id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let email_payload = email_payload.to_string();
    assert!(
        email_payload.contains("mirror-lead@example.test"),
        "{email_payload}"
    );
    assert!(
        email_payload.contains("mirror-ops@example.test"),
        "{email_payload}"
    );
    assert!(
        email_payload.contains("U_HUMAN_ALICE (via Slack) wrote:"),
        "{email_payload}"
    );
    // Finding 01 #4: the delivered Teams copy is mapped to the canonical message, so a reply
    // quoting it resolves to the same thread.
    let mirror_activity = mock.teams_posts.lock().await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mapped: Option<Uuid> = sqlx::query_scalar(
        "SELECT message_id FROM external_messages WHERE binding_id = $1 AND external_message_key = $2",
    )
    .bind(teams_binding.id.as_uuid())
    .bind(&mirror_activity)
    .fetch_optional(&db.pool)
    .await
    .unwrap();
    let original: Uuid = sqlx::query_scalar("SELECT id FROM messages WHERE company_id = $1")
        .bind(company_id)
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(mapped, Some(original), "the delivered mirror is mapped");

    // 2. Feed provider ECHOES back on ALL 3 transports -> ALL ignored with ZERO secondary messages/intents!
    let slack_echo = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_MIRROR_1",
        "event_id": "Ev_MIRROR_ECHO_SLACK",
        "event": {
            "type": "message",
            "subtype": "bot_message",
            "bot_id": "B_OPENBOT",
            "channel": "G_MIRROR_1",
            "text": "Customer outage on EU-West gateway",
            "ts": "1735000101.000100"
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
                    &slack_echo,
                    "application/json"
                ),
                Body::from(slack_echo),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    let teams_echo = serde_json::to_vec(&json!({
        "type": "message",
        "id": "teams-echo-act-1",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_uuid } },
        "conversation": { "id": "19:mirror-conv@thread.tacv2", "tenantId": tenant_uuid },
        "from": { "id": format!("28:{TEST_TEAMS_APP_ID}"), "name": "OpenBot", "role": "bot" },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "text": "Customer outage on EU-West gateway"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(teams_echo),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    // Email Auto-Submitted (`is_auto_reply = true`) echo -> rejected by ingress guard!
    let email_echo_draft = InboundDraft {
        sent_at: None,
        author_display: None,
        direct_parent_message_key: None,
        event_key: None,
        message_key: ExternalMessageKey::parse("<auto-echo-1@example.test>").unwrap(),
        thread_key: ExternalThreadKey::parse("<auto-echo-1@example.test>").unwrap(),
        reply_message_keys: BoundedVec::empty(),
        reply_thread_keys: BoundedVec::empty(),
        author: QualifiedIdentity::new(
            TransportKind::Email,
            IdentityNamespace::parse("email").unwrap(),
            IdentitySubject::parse("ops-mirror@partner.test").unwrap(),
        ),
        addressed: BoundedVec::empty(),
        content: CanonicalContent::parse("Re: Outage", "Auto-replied echo").unwrap(),
        attachments: BoundedVec::empty(),
        directives: IngressDirectives {
            is_auto_reply: true,
            ..Default::default()
        },
        policy: IngressPolicyFacts::Email(EmailIngressFacts {
            spf: AuthVerdict::Pass,
            dkim: AuthVerdict::Pass,
            dmarc: AuthVerdict::Pass,
            spam_score: None,
        }),
        correlation_id: CorrelationId::new(),
        extension: crate::application::ports::thread::ProtocolExtension::None { version: 1 },
    };
    let email_echo_result = thread_use_cases
        .ingest(InboundMessage::arriving(
            email_echo_draft,
            InboundRouting::default(),
            IngressOrigin::ExternalTransport,
        ))
        .await
        .expect("email auto-reply echo refused cleanly");
    assert!(email_echo_result.rejection.is_some());

    let final_msg_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let final_intent_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workflow_message_intents WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(final_msg_count, 1);
    assert_eq!(final_intent_count, 1);

    // 3. Finding 01 #4: a member's message is mirrored under their name. Then that member, who
    //    is no party to Alice's thread, answers in Teams under Alice's mirrored message: the
    //    reply carries the mirror's activity as its root, the delivered-key mapping resolves it to
    //    Alice's message, and the bound conversation's access admits the member into her thread
    //    (user decision 2026-12-08), so the answer lands under the customer's message.
    for (installation, subject) in [
        (slack_inst.id, "U_HUMAN_OWNER"),
        (teams_inst.id, "bbbbbbbb-0000-4000-8000-000000000001"),
    ] {
        link_chat_account(p.as_ref(), company_id, owner_id, installation, subject)
            .await
            .expect("link the owner's chat account");
    }
    // With the email-mirror list emptied, the member's message gets no email copy at all.
    crate::application::ports::channel::ChannelPersistence::set_chat_mirror_recipients(
        p.as_ref(),
        company_id,
        desk.id,
        &[],
    )
    .await
    .unwrap();
    let member_event = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_MIRROR_1",
        "event_id": "Ev_MIRROR_MEMBER_2",
        "event": {
            "type": "message",
            "channel": "G_MIRROR_1",
            "user": "U_HUMAN_OWNER",
            "text": "Failing over to EU-Central",
            "ts": "1735000200.000100"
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
                    &member_event,
                    "application/json"
                ),
                Body::from(member_event),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    let (member_mirror, member_text) = {
        let posts = mock.teams_posts.lock().await;
        assert_eq!(posts.len(), 2, "the member's message was mirrored to Teams");
        (
            posts[1]["_id"].as_str().unwrap().to_string(),
            posts[1]["text"].as_str().unwrap().to_string(),
        )
    };
    assert!(
        member_text.contains("(member, via Slack):\n") && !member_text.contains("U_HUMAN_OWNER"),
        "a member is named, not their provider handle: {member_text}"
    );
    assert_eq!(
        email_sender.sent.lock().await.len(),
        1,
        "no email copy without listed recipients"
    );
    let email_deliveries: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM message_deliveries WHERE company_id = $1 AND transport = 'email'",
    )
    .bind(company_id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(email_deliveries, 1, "no email delivery was even planned");

    let teams_reply = serde_json::to_vec(&json!({
        "type": "message",
        "id": "teams-human-reply-1",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_uuid } },
        "conversation": {
            "id": format!("19:mirror-conv@thread.tacv2;messageid={mirror_activity}"),
            "tenantId": tenant_uuid
        },
        "replyToId": mirror_activity,
        "from": {
            "id": "29:teams-owner",
            "name": "Owner",
            "aadObjectId": "bbbbbbbb-0000-4000-8000-000000000001"
        },
        "text": "We are on it, failing over now"
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base_url),
                Body::from(teams_reply),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    let thread_of = |key: String| {
        let pool = db.pool.clone();
        let binding = teams_binding.id.as_uuid();
        async move {
            sqlx::query_scalar::<_, Uuid>(
                "SELECT tm.thread_id FROM external_messages AS em \
                   JOIN thread_messages AS tm ON tm.message_id = em.message_id \
                  WHERE em.binding_id = $1 AND em.external_message_key = $2",
            )
            .bind(binding)
            .bind(key)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };
    let alice_thread = thread_of(mirror_activity.clone()).await;
    let member_thread = thread_of(member_mirror.clone()).await;
    assert!(
        alice_thread.is_some() && member_thread.is_some(),
        "both mirrors are mapped"
    );
    assert_ne!(
        alice_thread, member_thread,
        "the member's message opened its own thread"
    );
    assert_eq!(
        thread_of("teams-human-reply-1".into()).await,
        alice_thread,
        "the colleague's Teams answer joined the customer's thread"
    );

    server.abort();
}

/// 05A-2: Cross-channel human approval synchronization.
/// Workflow reaches `decision.human` -> posts interactive prompts to Slack and Teams + `/ui` ->
/// reviewer approves from Teams -> workflow resumes -> Slack card updates via `chat.update` ->
/// late click in Slack returns `already_settled` without mutating workflow state.
#[tokio::test]
async fn workplace_messaging_cross_channel_approval_sync_and_late_click() {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let pool = fixture.persistence().pool().clone();
    let p = test_persistence(pool.clone());
    let company_id = fixture.scope.company.as_uuid();
    let owner_id = fixture.owner_id();
    let reviewer_user_id = fixture.users[0];
    let prompt_id = InteractivePromptId::random();

    let mock = UnifiedMockState::new();
    let (base_url, server) = start_unified_mock(mock.clone()).await;
    let http = chat_http_for(&base_url);

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Approvals Sync Desk".into(),
            slug: "approvals-sync".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let slack_secret = "slack-sync-secret";
    let slack_cfg = slack_config_for(&base_url, Some(slack_secret));
    let (slack_api, slack_svc) = make_slack_service(&p, http.clone(), slack_cfg.clone());
    let slack_inst = install_slack_fixture(&p, company_id, "T_SYNC_1", owner_id).await;
    mock.register_private_slack_channel("G_SYNC_1", "approvals-private")
        .await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_SYNC_1".into(),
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
    let (teams_client, teams_svc) = make_teams_service(&p, http.clone(), teams_cfg.clone());
    let tenant_uuid = "22222222-2222-2222-2222-222222222222";
    let teams_inst = connect_teams_fixture(
        &teams_svc,
        company_id,
        tenant_uuid,
        &base_url,
        "Sync Teams",
        owner_id,
    )
    .await;
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:sync-conv@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "Approvals Teams".into(),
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

    // Link the SAME reviewer principal on BOTH Slack and Teams.
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user_id,
        slack_inst.id,
        "U_REV_SYNC",
    )
    .await
    .unwrap();
    let reviewer_aad = "33333333-3333-3333-3333-333333333333";
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user_id,
        teams_inst.id,
        reviewer_aad,
    )
    .await
    .unwrap();

    let composer = DeliveryComposer::new(build_all_renderers(), p.clone());
    let fast_policy = TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let registry = Arc::new(
        TransportRegistry::new()
            .register(
                Arc::new(SlackRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    SlackEgressClient::new(slack_api.clone(), p.clone(), p.clone()),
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
            .unwrap(),
    );
    let delivery_worker = DeliveryWorker::new(p.clone(), registry);

    let wakeups = InboundEventWakeups::new();
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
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
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups.clone())
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let guard = WebhookAdmissionGuard::new(p.clone(), wakeups, Arc::new(InMemoryMonitor::new()));
    let slack_inter_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Interactions, slack_cfg, p.clone());
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http, teams_cfg),
        p.clone(),
        p.clone(),
    );

    let prompt = InteractivePrompt::parse(
        prompt_id,
        InteractivePromptKind::HumanDecision,
        "Approve Production Release",
        "Ship v2.5 to eu-west?",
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

    let author_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let canonical_msg_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Approval', 'Ship v2.5?', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(canonical_msg_id)
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![7u8; 32])
    .execute(&pool)
    .await
    .unwrap();
    let msg_id = CanonicalMessageId::new(canonical_msg_id);
    let content = CanonicalContent::parse("Approval", "Ship v2.5 to eu-west?").unwrap();

    let d_slack = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: msg_id,
            correlation_id: CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("sync-slack:{}", Uuid::new_v4()),
            content: &content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::Slack,
                installation_id: slack_inst.id,
                binding_id: slack_binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("G_SYNC_1").unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: Some(prompt.clone()),
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    let d_teams = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: msg_id,
            correlation_id: CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("sync-teams:{}", Uuid::new_v4()),
            content: &content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::MicrosoftTeams,
                installation_id: teams_inst.id,
                binding_id: teams_binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("19:sync-conv@thread.tacv2")
                    .unwrap(),
                external_thread_key: None,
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
        insert_delivery_on(&mut tx, &d_slack.delivery)
            .await
            .unwrap();
        insert_delivery_on(&mut tx, &d_teams.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let (_dtx, mut drx) = broadcast::channel(1);
    let (_itx, irx) = broadcast::channel(1);
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let slack_ts = mock.slack_posts.lock().await[0]["_ts"]
        .as_str()
        .unwrap()
        .to_string();
    let teams_act_id = mock.teams_posts.lock().await[0]["_id"]
        .as_str()
        .unwrap()
        .to_string();

    let binding_meta = InteractiveDecisionBinding::parse(
        pending.decision.0,
        pending.revision,
        pending.artifact_digest.clone(),
    )
    .unwrap();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: slack_binding.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(binding_meta.clone()),
        external_thread_key: Some(ExternalThreadKey::parse(&slack_ts).unwrap()),
        external_message_key: ExternalMessageKey::parse(&slack_ts).unwrap(),
    })
    .await
    .unwrap();
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: teams_binding.id,
        transport: TransportKind::MicrosoftTeams,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(binding_meta),
        external_thread_key: Some(ExternalThreadKey::parse("19:sync-conv@thread.tacv2").unwrap()),
        external_message_key: ExternalMessageKey::parse(&teams_act_id).unwrap(),
    })
    .await
    .unwrap();

    // 1. Reviewer approves from TEAMS (`adaptiveCard/action` invoke).
    let now = Utc::now();
    let teams_submit = serde_json::to_vec(&json!({
        "type": "invoke",
        "name": "adaptiveCard/action",
        "id": "teams-approve-click-1",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_uuid } },
        "conversation": { "id": "19:sync-conv@thread.tacv2", "tenantId": tenant_uuid },
        "from": { "id": "29:rev-sync", "aadObjectId": reviewer_aad, "name": "Reviewer One" },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "replyToId": teams_act_id,
        "value": {
            "action": {
                "verb": "accept",
                "data": {
                    "prompt_id": prompt_id.as_uuid(),
                    "action_id": "accept",
                    "choice": "accept",
                    "openbot_note": "Approved from Teams"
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
                Body::from(teams_submit),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let (choice, is_submitted): (Option<String>, bool) = sqlx::query_as(
        "SELECT choice, submitted_at IS NOT NULL FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(choice.as_deref(), Some("accept"));
    assert!(is_submitted);

    // Drain card-refresh deliveries -> BOTH Slack (`chat.update`) AND Teams (`PUT`) update to decided!
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}
    assert_eq!(mock.slack_updates.lock().await.len(), 1);
    assert_eq!(mock.teams_updates.lock().await.len(), 1);
    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT status FROM interactive_prompt_deliveries WHERE company_id = $1 AND prompt_id = $2",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        statuses
            .iter()
            .all(|s| s == InteractivePromptDeliveryStatus::Updated.as_str())
    );

    // 2. Late click in SLACK (`revise`) -> `already_settled` without mutating workflow!
    let slack_action_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id.as_uuid(),
        "action_id": "revise",
        "choice": "revise"
    }))
    .unwrap();
    let slack_interaction_json = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_SYNC_1" },
        "user": { "id": "U_REV_SYNC" },
        "channel": { "id": "G_SYNC_1" },
        "message": { "ts": slack_ts },
        "trigger_id": "trig_late_click_1",
        "actions": [{
            "action_id": "revise",
            "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
            "value": slack_action_val
        }]
    }))
    .unwrap();
    let slack_form_body = serde_urlencoded::to_string([("payload", slack_interaction_json)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret,
                    now.timestamp(),
                    &slack_form_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(slack_form_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let final_choice: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(final_choice.as_deref(), Some("accept"));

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
        vec!["settled".to_string(), "already_settled".to_string()]
    );

    server.abort();
}

/// 05A-3: Two-company tenant isolation & access boundary proofs.
/// - Forged cross-company `team_id` / `tenant_id` / `phone_number_id` or cross-company `prompt_id`
///   is rejected with zero cross-tenant disclosure or mutation.
/// - External Slack and WhatsApp users cannot trigger a `Members`-only desk or settle an internal
///   `decision.human` prompt.
#[tokio::test]
async fn workplace_messaging_two_company_tenant_isolation_and_access_boundaries() {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let pool = fixture.persistence().pool().clone();
    let p = test_persistence(pool.clone());
    let company_a = fixture.scope.company.as_uuid();
    let owner_a = fixture.owner_id();
    let (company_b, owner_b) = setup_company(&p, "tenantb").await;
    let prompt_a = InteractivePromptId::random();

    let mock = UnifiedMockState::new();
    let (base_url, server) = start_unified_mock(mock.clone()).await;
    let http = chat_http_for(&base_url);

    let members_desk_a = create_channel(
        &p,
        company_a,
        ChannelWrite {
            name: "Internal Only A".into(),
            slug: "internal-only-a".into(),
            participant_emails: Some(vec![]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk_b = create_channel(
        &p,
        company_b,
        ChannelWrite {
            name: "Desk B".into(),
            slug: "desk-b".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Slack on Company A & Company B (per-installation signing secrets, no global secret).
    // One Slack app serves every workspace, so both tenants' events carry its one signing secret
    // (finding 01 #11); tenant isolation is by `team_id` and installation, not by secret.
    let slack_secret_a = "slack-deployment-signing-secret";
    let slack_secret_b = slack_secret_a;
    let slack_cfg_no_global = slack_config_for(&base_url, Some(slack_secret_a));
    let (slack_api, slack_svc) = make_slack_service(&p, http.clone(), slack_cfg_no_global.clone());
    let slack_a = install_slack_fixture(&p, company_a, "T_TENANT_A", owner_a).await;
    let slack_b = install_slack_fixture(&p, company_b, "T_TENANT_B", owner_b).await;
    mock.register_private_slack_channel("G_TENANT_A", "priv-a")
        .await;
    mock.register_private_slack_channel("G_TENANT_B", "priv-b")
        .await;
    let slack_bind_a = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id: company_a,
            installation_id: slack_a.id,
            target: AddressTarget::Desk(members_desk_a.id),
            target_is_public_desk: false,
            caller_is_company_admin: true,
            slack_channel_id: "G_TENANT_A".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_a,
            actor: CreationProvenance::user(owner_a),
        })
        .await
        .unwrap();
    let _slack_bind_b = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id: company_b,
            installation_id: slack_b.id,
            target: AddressTarget::Desk(desk_b.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_TENANT_B".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner_b,
            actor: CreationProvenance::user(owner_b),
        })
        .await
        .unwrap();
    link_chat_account(p.as_ref(), company_b, owner_b, slack_b.id, "U_OWNER_B")
        .await
        .unwrap();

    // WhatsApp on Company A (bound to Members-only desk A) & Company B.
    let wa_secret_a = "wa-secret-a";
    let wa_secret_b = "wa-secret-b";
    let wa_cfg_no_global = wa_config_for(&base_url, None);
    let wa_svc = WhatsAppInstallationService::new(
        wa_cfg_no_global.clone(),
        WhatsAppCloudClient::new(http.clone(), wa_cfg_no_global.clone()),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let wa_a = wa_svc
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company_a,
            waba_id: "7001001001".into(),
            phone_number_id: "7001001002".into(),
            display_phone_number: Some("+14155550301".into()),
            display_name: "WA Tenant A".into(),
            access_token: SecretString::from("tok-a".to_string()),
            app_secret: SecretString::from(wa_secret_a.to_string()),
            verify_token: SecretString::from("vt-a".to_string()),
            actor: CreationProvenance::user(owner_a),
        })
        .await
        .unwrap();
    let _wa_bind_a = wa_svc
        .bind_phone_number(WhatsAppBindingRequest {
            company_id: company_a,
            installation_id: wa_a.id,
            target: AddressTarget::Desk(members_desk_a.id),
            phone_number_id: "7001001002".into(),
            display_label: "WA Internal A".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_a,
            actor: CreationProvenance::user(owner_a),
        })
        .await
        .unwrap();
    let _wa_b = wa_svc
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company_b,
            waba_id: "8002002001".into(),
            phone_number_id: "8002002002".into(),
            display_phone_number: Some("+14155550302".into()),
            display_name: "WA Tenant B".into(),
            access_token: SecretString::from("tok-b".to_string()),
            app_secret: SecretString::from(wa_secret_b.to_string()),
            verify_token: SecretString::from("vt-b".to_string()),
            actor: CreationProvenance::user(owner_b),
        })
        .await
        .unwrap();

    // Teams on Company A.
    let teams_cfg = teams_config_for(&base_url);
    let (_, teams_svc) = make_teams_service(&p, http.clone(), teams_cfg.clone());
    let tenant_a = "44444444-4444-4444-4444-444444444444";
    let _teams_a = connect_teams_fixture(
        &teams_svc, company_a, tenant_a, &base_url, "Teams A", owner_a,
    )
    .await;

    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id: company_a,
        prompt_id: prompt_a,
        binding_id: slack_bind_a.id,
        transport: TransportKind::Slack,
        prompt_kind: InteractivePromptKind::HumanDecision,
        decision_binding: Some(
            InteractiveDecisionBinding::parse(
                pending.decision.0,
                pending.revision,
                pending.artifact_digest.clone(),
            )
            .unwrap(),
        ),
        external_thread_key: Some(ExternalThreadKey::parse("1735000999.000100").unwrap()),
        external_message_key: ExternalMessageKey::parse("1735000999.000100").unwrap(),
    })
    .await
    .unwrap();

    let wakeups = InboundEventWakeups::new();
    let thread_uc = build_thread_use_cases(&p);
    let wa_client = WhatsAppCloudClient::new(http.clone(), wa_cfg_no_global.clone());
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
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
            .register(Arc::new(WhatsAppInboundDecoder::new(
                wa_client,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                None,
                thread_uc,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups.clone())
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let guard = WebhookAdmissionGuard::new(p.clone(), wakeups, Arc::new(InMemoryMonitor::new()));
    let slack_events_verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Events,
        slack_cfg_no_global.clone(),
        p.clone(),
    );
    let slack_inter_verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Interactions,
        slack_cfg_no_global,
        p.clone(),
    );
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(http, teams_cfg),
        p.clone(),
        p.clone(),
    );
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg_no_global, p.clone(), p.clone());
    let now = Utc::now();

    // 1. Forged Slack payload not signed by the Slack app, claiming Company A's `team_id` -> 401!
    let forged_slack = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_TENANT_A",
        "event_id": "Ev_FORGED_TEAM_1",
        "event": { "type": "message", "channel": "G_TENANT_A", "user": "U_ATK", "text": "pwn", "ts": "1.1" }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    "not-the-slack-app-signing-secret",
                    now.timestamp(),
                    &forged_slack,
                    "application/json",
                ),
                Body::from(forged_slack),
                now,
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Forged WhatsApp payload signed with Company B's secret claiming Company A's `waba_id` -> 401!
    let forged_wa = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "7001001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "7001001002" },
                    "messages": [{ "id": "wamid.FORGED_1", "from": "14155550999", "type": "text", "text": { "body": "forged" } }]
                }
            }]
        }]
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret_b, &forged_wa),
                Body::from(forged_wa),
                now,
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // 3. Forged Teams activity with unknown `tenant_id` -> refused (403 Forbidden) without touching Company A!
    let forged_teams = serde_json::to_vec(&json!({
        "type": "message",
        "id": "teams-forged-tenant-1",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": "99999999-9999-9999-9999-999999999999" } },
        "conversation": { "id": "19:evil@thread.tacv2", "tenantId": "99999999-9999-9999-9999-999999999999" },
        "from": { "id": "29:evil", "aadObjectId": "88888888-8888-8888-8888-888888888888" },
        "text": "forged tenant"
    }))
    .unwrap();
    let teams_resp = guard
        .admit_at(
            &teams_verifier,
            &teams_auth_headers(&base_url),
            Body::from(forged_teams),
            now,
        )
        .await;
    assert_eq!(teams_resp.status(), StatusCode::FORBIDDEN);

    // 4. Cross-company interactive callback: authenticated Company B owner clicks Company A's `prompt_a`
    //    via Company B's Slack workspace -> MUST NOT settle Company A's decision!
    let cross_action_val = serde_json::to_string(&json!({
        "prompt_id": prompt_a.as_uuid(),
        "action_id": "accept",
        "choice": "accept"
    }))
    .unwrap();
    let cross_tenant_click = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_TENANT_B" },
        "user": { "id": "U_OWNER_B" },
        "channel": { "id": "G_TENANT_B" },
        "message": { "ts": "1735000999.000100" },
        "trigger_id": "trig_cross_tenant_1",
        "actions": [{
            "action_id": "accept",
            "block_id": format!("openbot_prompt:{}", prompt_a.as_uuid()),
            "value": cross_action_val
        }]
    }))
    .unwrap();
    let cross_tenant_body = serde_urlencoded::to_string([("payload", cross_tenant_click)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret_b,
                    now.timestamp(),
                    &cross_tenant_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(cross_tenant_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    // 5. External unlinked Slack user AND external WhatsApp user try to post to Company A's
    //    `Members`-only desk -> BOTH must be refused during preflight!
    let external_slack_msg = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_TENANT_A",
        "event_id": "Ev_EXT_MEMBERS_DESK",
        "event": {
            "type": "message",
            "channel": "G_TENANT_A",
            "user": "U_EXTERNAL_OUTSIDER",
            "text": "Trying to enter members-only desk",
            "ts": "1735000800.000100"
        }
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(
                &slack_events_verifier,
                &slack_signed_headers(
                    slack_secret_a,
                    now.timestamp(),
                    &external_slack_msg,
                    "application/json",
                ),
                Body::from(external_slack_msg),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    let external_wa_msg = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "7001001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "7001001002" },
                    "messages": [{
                        "id": "wamid.EXT_MEMBERS_1",
                        "from": "14155550998",
                        "type": "text",
                        "text": { "body": "Outsider trying members-only WhatsApp desk" }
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
                &wa_signed_headers(wa_secret_a, &external_wa_msg),
                Body::from(external_wa_msg),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    // 6. Unlinked external Slack user attempts to settle Company A's internal `decision.human`.
    let ext_action_val = serde_json::to_string(&json!({
        "prompt_id": prompt_a.as_uuid(),
        "action_id": "accept",
        "choice": "accept"
    }))
    .unwrap();
    let external_click = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_TENANT_A" },
        "user": { "id": "U_EXTERNAL_OUTSIDER" },
        "channel": { "id": "G_TENANT_A" },
        "message": { "ts": "1735000999.000100" },
        "trigger_id": "trig_ext_click_1",
        "actions": [{
            "action_id": "accept",
            "block_id": format!("openbot_prompt:{}", prompt_a.as_uuid()),
            "value": ext_action_val
        }]
    }))
    .unwrap();
    let external_click_body = serde_urlencoded::to_string([("payload", external_click)])
        .unwrap()
        .into_bytes();
    assert_eq!(
        guard
            .admit_at(
                &slack_inter_verifier,
                &slack_signed_headers(
                    slack_secret_a,
                    now.timestamp(),
                    &external_click_body,
                    "application/x-www-form-urlencoded",
                ),
                Body::from(external_click_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    let (_itx, irx) = broadcast::channel(1);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}

    let choice_a: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_a)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(choice_a.is_none());

    let members_desk_threads: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM threads WHERE company_id = $1 AND channel_id = $2",
    )
    .bind(company_a)
    .bind(members_desk_a.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(members_desk_threads, 0);

    server.abort();
}

/// 05A-4: Competing-claimants concurrency suite.
/// Four concurrent `InboundEventWorker` tasks race on Slack + Teams + WhatsApp bursts AND
/// simultaneous approval clicks on the same `decision.human` prompt; four concurrent
/// `DeliveryWorker` tasks race on outbound Slack + Teams + WhatsApp deliveries with a `429`
/// `Retry-After` on Slack proving per-installation pacing and zero duplicate sends.
#[tokio::test]
async fn workplace_messaging_competing_claimants_concurrency_and_rate_pacing() {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let pool = fixture.persistence().pool().clone();
    let p = test_persistence(pool.clone());
    let company_id = fixture.scope.company.as_uuid();
    let owner_id = fixture.owner_id();
    let reviewer_a = fixture.users[0];
    let reviewer_b = fixture.users[1];
    let prompt_id = InteractivePromptId::random();

    let mock = UnifiedMockState::new();
    let (base_url, server) = start_unified_mock(mock.clone()).await;
    let http = chat_http_for(&base_url);

    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Concurrency Desk".into(),
            slug: "concurrency-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let slack_secret = "slack-race-secret";
    let slack_cfg = slack_config_for(&base_url, Some(slack_secret));
    let (slack_api, slack_svc) = make_slack_service(&p, http.clone(), slack_cfg.clone());
    let slack_inst = install_slack_fixture(&p, company_id, "T_RACE_1", owner_id).await;
    mock.register_private_slack_channel("G_RACE_1", "race-priv")
        .await;
    let slack_binding = slack_svc
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: slack_inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_RACE_1".into(),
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
    let (teams_client, teams_svc) = make_teams_service(&p, http.clone(), teams_cfg.clone());
    let tenant_uuid = "55555555-5555-5555-5555-555555555555";
    let teams_inst = connect_teams_fixture(
        &teams_svc,
        company_id,
        tenant_uuid,
        &base_url,
        "Race Teams",
        owner_id,
    )
    .await;
    let teams_binding = teams_svc
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: teams_inst.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:race-conv@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base_url.clone()),
            display_label: "Race Teams".into(),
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

    let wa_secret = "wa-race-secret";
    let wa_cfg = wa_config_for(&base_url, Some(wa_secret));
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
            waba_id: "9001001001".into(),
            phone_number_id: "9001001002".into(),
            display_phone_number: Some("+14155550400".into()),
            display_name: "Race WA".into(),
            access_token: SecretString::from("wa-race-tok".to_string()),
            app_secret: SecretString::from(wa_secret.to_string()),
            verify_token: SecretString::from("verify-token-p05".to_string()),
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();
    let wa_binding = wa_svc
        .bind_phone_number(WhatsAppBindingRequest {
            company_id,
            installation_id: wa_inst.id,
            target: AddressTarget::Desk(desk.id),
            phone_number_id: "9001001002".into(),
            display_label: "Race WA".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_a,
        slack_inst.id,
        "U_RACE_A",
    )
    .await
    .unwrap();
    let rev_b_aad = "66666666-6666-6666-6666-666666666666";
    link_chat_account(p.as_ref(), company_id, reviewer_b, teams_inst.id, rev_b_aad)
        .await
        .unwrap();
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_a,
        wa_inst.id,
        "+14155550444",
    )
    .await
    .unwrap();

    let binding_meta = InteractiveDecisionBinding::parse(
        pending.decision.0,
        pending.revision,
        pending.artifact_digest.clone(),
    )
    .unwrap();
    for (bid, tr, tk, mk) in [
        (
            slack_binding.id,
            TransportKind::Slack,
            "1735001.1",
            "1735001.1",
        ),
        (
            teams_binding.id,
            TransportKind::MicrosoftTeams,
            "19:race-conv@thread.tacv2",
            "teams-prompt-race",
        ),
        (
            wa_binding.id,
            TransportKind::WhatsApp,
            "+14155550444",
            "wamid.PROMPT_RACE",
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
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());
    let now = Utc::now();

    // Enqueue 3 competing simultaneous interactive clicks (Slack + Teams + WhatsApp) + 6 WhatsApp messages.
    let race_slack_val = serde_json::to_string(&json!({
        "prompt_id": prompt_id.as_uuid(),
        "action_id": "accept",
        "choice": "accept"
    }))
    .unwrap();
    let slack_click_json = serde_json::to_string(&json!({
        "type": "block_actions",
        "team": { "id": "T_RACE_1" },
        "user": { "id": "U_RACE_A" },
        "channel": { "id": "G_RACE_1" },
        "message": { "ts": "1735001.1" },
        "trigger_id": "trig_race_slack",
        "actions": [{
            "action_id": "accept",
            "block_id": format!("openbot_prompt:{}", prompt_id.as_uuid()),
            "value": race_slack_val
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
        "id": "teams-race-click",
        "serviceUrl": base_url,
        "channelId": "msteams",
        "channelData": { "tenant": { "id": tenant_uuid } },
        "conversation": { "id": "19:race-conv@thread.tacv2", "tenantId": tenant_uuid },
        "from": { "id": "29:race-b", "aadObjectId": rev_b_aad },
        "recipient": { "id": format!("28:{TEST_TEAMS_APP_ID}") },
        "replyToId": "teams-prompt-race",
        "value": {
            "action": {
                "verb": "revise",
                "data": {
                    "prompt_id": prompt_id.as_uuid(),
                    "action_id": "revise",
                    "choice": "revise",
                    "openbot_note": "Requesting revision from Teams"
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

    let wa_click_body = serde_json::to_vec(&json!({
        "object": "whatsapp_business_account",
        "entry": [{
            "id": "9001001001",
            "changes": [{
                "field": "messages",
                "value": {
                    "messaging_product": "whatsapp",
                    "metadata": { "phone_number_id": "9001001002" },
                    "messages": [{
                        "id": "wamid.RACE_CLICK_WA",
                        "from": "14155550444",
                        "context": { "id": "wamid.PROMPT_RACE" },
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
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_click_body),
                Body::from(wa_click_body),
                now,
            )
            .await
            .status(),
        StatusCode::OK
    );

    for idx in 1..=6 {
        let wa_msg = serde_json::to_vec(&json!({
            "object": "whatsapp_business_account",
            "entry": [{
                "id": "9001001001",
                "changes": [{
                    "field": "messages",
                    "value": {
                        "messaging_product": "whatsapp",
                        "metadata": { "phone_number_id": "9001001002" },
                        "messages": [{
                            "id": format!("wamid.RACE_BURST_{idx}"),
                            "from": "14155550444",
                            "type": "text",
                            "text": { "body": format!("Burst message #{idx}") }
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
                    &wa_signed_headers(wa_secret, &wa_msg),
                    Body::from(wa_msg),
                    now,
                )
                .await
                .status(),
            StatusCode::OK
        );
    }

    // Race 4 competing InboundEventWorker instances behind a Barrier!
    let thread_uc = build_thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                slack_api.clone(),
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
            .register(Arc::new(WhatsAppInboundDecoder::new(
                wa_client.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                None,
                thread_uc,
            )))
            .unwrap(),
    );
    let barrier = Arc::new(Barrier::new(4));
    let mut inbound_handles = Vec::new();
    for _ in 0..4 {
        let worker = Arc::new(
            InboundEventWorker::new(p.clone(), p.clone(), decoders.clone(), wakeups.clone())
                .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
        );
        let b = barrier.clone();
        inbound_handles.push(tokio::spawn(async move {
            let (_tx, rx) = broadcast::channel(1);
            b.wait().await;
            while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}
        }));
    }
    for h in inbound_handles {
        h.await.unwrap();
    }

    // If any competing callback hit optimistic-lock retry backoff (`Superseded`), advance its
    // `available_at` and finish draining so every admitted event reaches terminal completion.
    sqlx::query(
        "UPDATE inbound_events SET available_at = $1 WHERE company_id = $2 AND status = 'retryable'",
    )
    .bind(Utc::now() - ChronoDuration::seconds(5))
    .bind(company_id)
    .execute(&pool)
    .await
    .unwrap();
    let final_inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders.clone(), wakeups.clone())
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );
    let (_tx, rx) = broadcast::channel(1);
    while final_inbound_worker
        .drain_once(rx.resubscribe())
        .await
        .unwrap()
        > 0
    {}

    let audit_outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM interactive_callback_audits WHERE company_id = $1 AND prompt_id = $2 ORDER BY created_at ASC, id ASC",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(&pool)
    .await
    .unwrap();
    let settled_count = audit_outcomes
        .iter()
        .filter(|o| o.as_str() == "settled")
        .count();
    let already_settled_count = audit_outcomes
        .iter()
        .filter(|o| o.as_str() == "already_settled")
        .count();
    assert_eq!(
        settled_count, 1,
        "expected exactly 1 settled audit, got outcomes={audit_outcomes:?}"
    );
    assert_eq!(
        already_settled_count, 2,
        "expected 2 already_settled audits, got outcomes={audit_outcomes:?}"
    );

    let wa_committed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM external_messages WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(wa_binding.id.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(wa_committed, 6);

    // Trigger a `429 Retry-After: 1` on Slack and race 4 competing DeliveryWorker instances!
    mock.rate_limit_next_slack_post
        .store(true, Ordering::SeqCst);

    let fast_policy = TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let shared_limiter = Arc::new(ChatRateLimiter::new(fast_policy, fast_policy));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(
                Arc::new(SlackRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    SlackEgressClient::new(slack_api, p.clone(), p.clone()),
                    shared_limiter.clone(),
                )),
            )
            .unwrap()
            .register(
                Arc::new(TeamsRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    TeamsEgressClient::new(teams_client, p.clone(), p.clone(), p.clone()),
                    shared_limiter.clone(),
                )),
            )
            .unwrap()
            .register(
                Arc::new(WhatsAppRenderer::new()),
                Arc::new(ChatDeliveryEngine::new(
                    WhatsAppEgressClient::new(wa_client, p.clone(), p.clone(), p.clone()),
                    shared_limiter,
                )),
            )
            .unwrap(),
    );

    let d_barrier = Arc::new(Barrier::new(4));
    let mut delivery_handles = Vec::new();
    for _ in 0..4 {
        let worker = DeliveryWorker::new(p.clone(), registry.clone());
        let b = d_barrier.clone();
        delivery_handles.push(tokio::spawn(async move {
            let (_tx, mut rx) = broadcast::channel(1);
            b.wait().await;
            while worker.drain_once(&mut rx).await.unwrap() > 0 {}
        }));
    }
    for h in delivery_handles {
        h.await.unwrap();
    }

    let slack_retryable: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM message_deliveries WHERE company_id = $1 AND transport = 'slack' AND status = 'retryable'",
    )
    .bind(company_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(slack_retryable >= 1);
    assert!(!mock.teams_updates.lock().await.is_empty());
    assert!(!mock.wa_posts.lock().await.is_empty());

    // Wait for the real 1s per-installation `Retry-After` cooldown in `ChatRateLimiter` to expire,
    // advance Slack's `available_at`, and drain -> every rate-limited Slack delivery completes!
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    sqlx::query(
        "UPDATE message_deliveries SET available_at = $1 WHERE company_id = $2 AND transport = 'slack' AND status = 'retryable'",
    )
    .bind(Utc::now() - ChronoDuration::seconds(5))
    .bind(company_id)
    .execute(&pool)
    .await
    .unwrap();
    let final_worker = DeliveryWorker::new(p.clone(), registry);
    let (_tx, mut rx) = broadcast::channel(1);
    while final_worker.drain_once(&mut rx).await.unwrap() > 0 {}

    let undelivered: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM message_deliveries WHERE company_id = $1 AND transport IN ('slack', 'microsoft_teams', 'whatsapp') AND status <> 'delivered'",
    )
    .bind(company_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(undelivered, 0);

    server.abort();
}

/// 05A-5: Zero-egress compatibility check.
/// Verifies dynamically that Slack, Teams, and WhatsApp provider clients traverse `guarded_http`
/// and refuse outbound traffic with ZERO TCP connections under a zero-egress destination policy,
/// and structurally that zero raw `reqwest::Client::new()`/`builder()` calls exist under
/// `src/adapters/protocols/{chat_kit,slack,teams,whatsapp}/`.
#[tokio::test]
async fn workplace_messaging_provider_clients_respect_guarded_http_egress_wall() {
    let hit_count = Arc::new(AtomicUsize::new(0));
    let hits = hit_count.clone();
    let app = Router::new().fallback(move || {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let zero_egress_http = ChatHttpClient::new(HttpDestinationPolicy::default());

    // 1. SlackApiClient blocked inside guarded_http before any socket connects.
    let slack_api = SlackApiClient::new(
        zero_egress_http.clone(),
        HttpOrigin::parse(&base_url).unwrap(),
    );
    let slack_err = slack_api
        .chat_post_message(
            &SecretString::from("xoxb-test".to_string()),
            &SlackPostMessageRequest {
                channel: "C123".into(),
                text: "blocked".into(),
                thread_ts: None,
                blocks: None,
                metadata: None,
            },
        )
        .await
        .expect_err("zero-egress policy must refuse Slack client");
    assert!(!format!("{slack_err:?}").is_empty());

    // 2. TeamsBotConnectorClient blocked inside guarded_http before any socket connects.
    let teams_cfg = teams_config_for(&base_url);
    let teams_client = TeamsBotConnectorClient::new(zero_egress_http.clone(), teams_cfg);
    let teams_err = teams_client
        .post_activity(
            &base_url,
            "19:conv@thread.tacv2",
            &SecretString::from("teams-tok".to_string()),
            &json!({ "type": "message", "text": "blocked" }),
        )
        .await
        .expect_err("zero-egress policy must refuse Teams client");
    assert!(!format!("{teams_err:?}").is_empty());

    // 3. WhatsAppCloudClient blocked inside guarded_http before any socket connects.
    let wa_cfg = wa_config_for(&base_url, Some("s"));
    let wa_client = WhatsAppCloudClient::new(zero_egress_http, wa_cfg);
    let wa_err = wa_client
        .send_text(
            "555666777",
            &SecretString::from("wa-tok".to_string()),
            "+14155550100",
            "blocked",
            None,
            "opaque-zero-egress",
        )
        .await
        .expect_err("zero-egress policy must refuse WhatsApp client");
    assert!(!format!("{wa_err:?}").is_empty());

    assert_eq!(
        hit_count.load(Ordering::SeqCst),
        0,
        "zero HTTP requests may escape the guarded_http egress wall"
    );

    // Structural invariant: no raw reqwest::Client construction in chat protocol adapters.
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for dir in ["chat_kit", "slack", "teams", "whatsapp"] {
        let folder = manifest_dir.join("src/adapters/protocols").join(dir);
        for entry in std::fs::read_dir(&folder).expect("read protocol adapter dir") {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            let code_only: String = src
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                !code_only.contains("reqwest::Client::new")
                    && !code_only.contains("reqwest::Client::builder"),
                "{} must traverse ChatHttpClient / guarded_http, never construct reqwest::Client directly",
                path.display()
            );
        }
    }

    server.abort();
}

#[tokio::test]
async fn meeting_manual_dispatch_signed_slack_keeps_exact_ingress_and_redacts_replies() {
    let db = own_database().await.expect("PostgreSQL fixture");
    let p = test_persistence(db.pool.clone());
    let mock = UnifiedMockState::new();
    let (base, server) = start_unified_mock(mock.clone()).await;
    let (company, owner) = setup_company(&p, "meeting-chat").await;
    let desk = create_channel(
        &p,
        company,
        ChannelWrite {
            name: "Meeting chat".into(),
            slug: "meeting-chat".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let signing = "meeting-chat-signing-fixture";
    let config = slack_config_for(&base, Some(signing));
    let (api, install) = make_slack_service(&p, chat_http_for(&base), config.clone());
    let installation = install_slack_fixture(&p, company, "T_MEETING_CHAT", owner).await;
    mock.register_private_slack_channel("G_MEETING_CHAT", "meeting-chat")
        .await;
    install
        .link_conversation(SlackBindingRequest {
            company_id: company,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            slack_channel_id: "G_MEETING_CHAT".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            explicit_public_opt_in: false,
            granted_by_user_id: owner,
            actor: CreationProvenance::user(owner),
        })
        .await
        .unwrap();
    link_chat_account(
        p.as_ref(),
        company,
        owner,
        installation.id,
        "U_MEETING_OWNER",
    )
    .await
    .unwrap();
    let teams_cfg = teams_config_for(&base);
    let (_, teams_install) = make_teams_service(&p, chat_http_for(&base), teams_cfg.clone());
    let tenant = "66666666-6666-6666-6666-666666666666";
    let teams = connect_teams_fixture(
        &teams_install,
        company,
        tenant,
        &base,
        "Meeting Teams",
        owner,
    )
    .await;
    teams_install
        .bind_conversation(TeamsBindingRequest {
            company_id: company,
            installation_id: teams.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: "19:meeting-chat@thread.tacv2".into(),
            team_id: None,
            service_url: Some(base.clone()),
            display_label: "Meeting Teams".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 2,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner,
            actor: CreationProvenance::user(owner),
        })
        .await
        .unwrap();
    let teams_verifier = TeamsWebhookVerifier::new(
        teams_cfg.clone(),
        TeamsJwtVerifier::new(chat_http_for(&base), teams_cfg),
        p.clone(),
        p.clone(),
    );
    let wa_secret = "meeting-command-wa-secret";
    let wa_cfg = wa_config_for(&base, Some(wa_secret));
    let wa_client = WhatsAppCloudClient::new(chat_http_for(&base), wa_cfg.clone());
    let wa_install = WhatsAppInstallationService::new(
        wa_cfg.clone(),
        wa_client.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    let wa = wa_install
        .connect_installation(ConnectWhatsAppInstallationRequest {
            company_id: company,
            waba_id: "6001001001".into(),
            phone_number_id: "6001001002".into(),
            display_phone_number: Some("+14155550400".into()),
            display_name: "Meeting WhatsApp".into(),
            access_token: SecretString::from("meeting-whatsapp-token"),
            app_secret: SecretString::from(wa_secret),
            verify_token: SecretString::from("meeting-wa-verification"),
            actor: CreationProvenance::user(owner),
        })
        .await
        .unwrap();
    wa_install
        .bind_phone_number(WhatsAppBindingRequest {
            company_id: company,
            installation_id: wa.id,
            target: AddressTarget::Desk(desk.id),
            phone_number_id: "6001001002".into(),
            display_label: "Meeting WhatsApp".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            templates: WhatsAppBindingTemplates::default(),
            consent_confirmed: true,
            granted_by_user_id: owner,
            actor: CreationProvenance::user(owner),
        })
        .await
        .unwrap();
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());
    let wakeups = InboundEventWakeups::new();
    let verify = SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, config, p.clone());
    let guard =
        WebhookAdmissionGuard::new(p.clone(), wakeups.clone(), Arc::new(InMemoryMonitor::new()));
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                api,
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                build_thread_use_cases(&p),
            )))
            .unwrap()
            .register(Arc::new(TeamsInboundDecoder::new(
                p.clone(),
                p.clone(),
                p.clone(),
                build_thread_use_cases(&p),
            )))
            .unwrap()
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
            .unwrap(),
    );
    p.store_meeting_provider_credentials(
        CompanyId::new(company),
        &MeetingProviderCredentials {
            id: MeetingProviderAccountId::random(),
            kind: MeetingProviderKind::Recall,
            api_key: SecretString::from("linked-test-key"),
            webhook_secret: SecretString::from("linked-test-webhook"),
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE company_meeting_settings SET enabled=true,remote_enabled=true WHERE company_id=$1",
    )
    .bind(company)
    .execute(p.pool())
    .await
    .unwrap();
    let worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, wakeups).with_meeting_commands(
            Arc::new(
                crate::adapters::persistence::meetings::PostgresMeetingChat {
                    persistence: p.as_ref().clone(),
                    public_origin: url::Url::parse("https://openbot.example.test/").unwrap(),
                    readiness: MeetingReadiness {
                        managed_provider: true,
                        remote_consumer: true,
                        ..Default::default()
                    },
                },
            ),
        ),
    );

    let canary = "signed-slack-pending-canary-f2";
    let now = Utc::now();
    let make_raw = |event, user, timestamp| {
        serde_json::to_vec(&json!({
        "type":"event_callback","team_id":"T_MEETING_CHAT","event_id":event,
        "event":{"type":"message","channel":"G_MEETING_CHAT","channel_type":"group",
            "user":user,"text":format!("/join-meeting <https://zoom.us/j/987?pwd={canary}>"),"ts":timestamp},
    })).unwrap()
    };
    let linked = make_raw("Ev_MEET_LINKED", "U_MEETING_OWNER", "1735000100.000100");
    let outsider = make_raw(
        "Ev_MEET_UNLINKED",
        "U_MEETING_OUTSIDER",
        "1735000100.000200",
    );
    for raw in [&linked, &linked, &outsider] {
        assert_eq!(
            guard
                .admit_at(
                    &verify,
                    &slack_signed_headers(signing, now.timestamp(), raw, "application/json"),
                    Body::from(raw.clone()),
                    now
                )
                .await
                .status(),
            StatusCode::OK
        );
    }
    let teams_canary = "signed-teams-refused-canary";
    let teams_body=serde_json::to_vec(&json!({"type":"message","id":"teams-meeting-1","serviceUrl":base,
        "channelId":"msteams","channelData":{"tenant":{"id":tenant}},
        "conversation":{"id":"19:meeting-chat@thread.tacv2","tenantId":tenant},"from":{"id":"29:unlinked","name":"Unlinked","role":"user","aadObjectId":"cccccccc-0000-4000-8000-000000000001"},
        "recipient":{"id":format!("28:{TEST_TEAMS_APP_ID}")},"text":format!("/join-meeting https://zoom.us/j/987?pwd={teams_canary}")
    })).unwrap();
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &teams_auth_headers(&base),
                Body::from(teams_body.clone()),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    let wa_canary = "signed-whatsapp-refused-canary";
    let wa_body=serde_json::to_vec(&json!({"object":"whatsapp_business_account","entry":[{"id":"6001001001",
        "changes":[{"field":"messages","value":{"messaging_product":"whatsapp","metadata":{"phone_number_id":"6001001002"},
        "messages":[{"id":"wamid.MEETING_1","from":"14155550444","type":"text",
            "text":{"body":format!("/join-meeting https://zoom.us/j/987?pwd={wa_canary}")}}]}}]}]})).unwrap();
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &wa_signed_headers(wa_secret, &wa_body),
                Body::from(wa_body.clone()),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    let (_shutdown, receiver) = broadcast::channel(1);
    while worker.drain_once(receiver.resubscribe()).await.unwrap() > 0 {}

    let rows: Vec<(Vec<u8>, Vec<u8>, String, Option<String>)> = sqlx::query_as(
        "SELECT raw_payload,content_hash,status,ignore_reason FROM inbound_events WHERE company_id=$1 AND transport='slack' ORDER BY external_event_key",
    ).bind(company).fetch_all(p.pool()).await.unwrap();
    assert_eq!(rows.len(), 2);
    use sha2::Digest;
    assert_eq!(
        rows[0],
        (
            linked.clone(),
            sha2::Sha256::digest(&linked).to_vec(),
            "completed".into(),
            None
        )
    );
    assert_eq!(
        rows[1],
        (
            outsider.clone(),
            sha2::Sha256::digest(&outsider).to_vec(),
            "ignored".into(),
            Some("meeting_command_refused".into())
        )
    );
    for raw in [teams_body, wa_body] {
        let recorded:(String,Option<String>)=sqlx::query_as("SELECT status,ignore_reason FROM inbound_events WHERE company_id=$1 AND raw_payload=$2")
            .bind(company).bind(raw).fetch_one(p.pool()).await.unwrap();
        assert_eq!(
            recorded,
            ("ignored".into(), Some("meeting_command_refused".into()))
        );
    }
    let ciphertext: String = sqlx::query_scalar(
        "SELECT encrypted_join_url FROM meeting_join_confirmations WHERE company_id=$1",
    )
    .bind(company)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(!ciphertext.contains(canary));
    let parts: Vec<String> =
        sqlx::query_scalar("SELECT payload::text FROM message_delivery_parts WHERE company_id=$1")
            .bind(company)
            .fetch_all(p.pool())
            .await
            .unwrap();
    assert_eq!(parts.len(), 1);
    assert!(parts[0].contains("/ui/meetings/"));
    for secret in [canary, teams_canary, wa_canary] {
        assert!(!parts[0].contains(secret));
    }
    for relation in [
        "messages",
        "workflow_message_intents",
        "meeting_sessions",
        "meeting_jobs",
        "meeting_audit",
    ] {
        let count: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM {relation} WHERE company_id=$1"
        ))
        .bind(company)
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert_eq!(count, 0, "{relation}");
    }
    use crate::{
        adapters::{
            http::{auth, session::SessionAuthority},
            integrations::oauth_engine::OAuthHttpClient,
            mcp::{HttpMcpClient, policy::EndpointPolicy},
            meetings::{ManagedMeetingApiDriver, MeetingDrivers, tests::Server},
            persistence::meetings::MeetingProviderCredentials,
        },
        application::meetings::{
            dispatch::MeetingReadiness, ports::MeetingProviderKind,
            webhook::LiveMeetingEgressPolicy,
        },
        domain::workflow::CompanyId,
        entities::meeting::MeetingProviderAccountId,
        infra::{
            config::{AppConfig, IntegrationOAuthConfig},
            integrations::services_with_scripted_oauth,
            setup::{compose_meeting_runtime, compose_meeting_services},
        },
    };
    use tower::ServiceExt;
    sqlx::query("INSERT INTO memory_tenants(company_id,state,revision,disable_epoch,provisioner_credential_id,
        changed_by,changed_at) VALUES($1,'disabled',1,0,gen_random_uuid(),$2,clock_timestamp())")
        .bind(company).bind(owner).execute(p.pool()).await.unwrap();
    let cleanup_unavailable = make_raw(
        "Ev_MEET_CLEANUP_UNAVAILABLE",
        "U_MEETING_OWNER",
        "1735000100.000300",
    );
    assert_eq!(
        guard
            .admit_at(
                &verify,
                &slack_signed_headers(
                    signing,
                    now.timestamp(),
                    &cleanup_unavailable,
                    "application/json"
                ),
                Body::from(cleanup_unavailable.clone()),
                now
            )
            .await
            .status(),
        StatusCode::OK
    );
    while worker.drain_once(receiver.resubscribe()).await.unwrap() > 0 {}
    let refused: (String, Option<String>) = sqlx::query_as(
        "SELECT status,ignore_reason FROM inbound_events WHERE company_id=$1 AND raw_payload=$2",
    )
    .bind(company)
    .bind(cleanup_unavailable)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        refused,
        ("ignored".into(), Some("meeting_command_refused".into()))
    );
    let after: (i64, i64) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM meeting_join_confirmations WHERE company_id=$1),
        (SELECT count(*) FROM message_delivery_parts WHERE company_id=$1)",
    )
    .bind(company)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(after, (1, 1));
    let provider = Server::start([]).await;
    let config = Arc::new(AppConfig::for_test());
    let gateway = services_with_scripted_oauth(
        &p,
        &config,
        &IntegrationOAuthConfig::default(),
        Arc::new(OAuthHttpClient::new(Default::default())),
        Arc::new(HttpMcpClient::new(EndpointPolicy::new([]).unwrap())),
    )
    .unwrap()
    .gateway;
    let mut services = compose_meeting_services(
        Arc::new(MeetingDrivers {
            managed: ManagedMeetingApiDriver::scripted(&provider.base, &provider.base),
            self_hosted: None,
        }),
        None,
        None,
        Arc::new(LiveMeetingEgressPolicy),
    )
    .unwrap();
    let runtime = compose_meeting_runtime(
        p.as_ref().clone(),
        &services,
        gateway,
        url::Url::parse("https://openbot.example.test/").unwrap(),
        MeetingReadiness {
            managed_provider: true,
            remote_consumer: true,
            ..Default::default()
        },
        None,
    );
    Arc::get_mut(&mut services).unwrap().runtime = Some(runtime);
    let sessions = Arc::new(SessionAuthority::for_test(&config));
    let cookie = sessions.cookie_for_test(owner).await;
    let app = crate::adapters::http::routes::meetings::router()
        .with_state(services)
        .route_layer(axum::middleware::from_fn_with_state(
            sessions,
            auth::require_auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            config.clone(),
            crate::adapters::http::security::browser_security,
        ));
    let pending: Uuid =
        sqlx::query_scalar("SELECT id FROM meeting_join_confirmations WHERE company_id=$1")
            .bind(company)
            .fetch_one(p.pool())
            .await
            .unwrap();
    let action = format!("/ui/meetings/{company}/confirmations/{pending}");
    assert!(parts[0].contains(&action));
    let origin = config.public_base_url();
    let parsed = url::Url::parse(&origin).unwrap();
    for attempt in 0..3 {
        let form = axum::http::Request::post(&action)
            .header(
                "host",
                &parsed[url::Position::BeforeHost..url::Position::AfterPort],
            )
            .header("origin", origin.as_str())
            .header("cookie", format!("{}={}", cookie.name(), cookie.value()))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from("consent_confirmed=true"))
            .unwrap();
        let reply = app.clone().oneshot(form).await.unwrap();
        if attempt == 0 {
            assert_eq!(reply.status(), StatusCode::CONFLICT);
            let calls: i64 =
                sqlx::query_scalar("SELECT count(*) FROM meeting_sessions WHERE company_id=$1")
                    .bind(company)
                    .fetch_one(p.pool())
                    .await
                    .unwrap();
            assert_eq!(calls, 0);
            sqlx::query("DELETE FROM memory_tenants WHERE company_id=$1")
                .bind(company)
                .execute(p.pool())
                .await
                .unwrap();
        } else {
            assert_eq!(reply.status(), StatusCode::ACCEPTED);
        }
        assert!(
            !String::from_utf8_lossy(&axum::body::to_bytes(reply.into_body(), 8192).await.unwrap())
                .contains(canary)
        );
    }
    assert!(provider.calls().is_empty());
    let facts: (i64, i64, bool) = sqlx::query_as(
        "SELECT
        (SELECT count(*) FROM meeting_sessions WHERE company_id=$1),
        (SELECT count(*) FROM meeting_jobs WHERE company_id=$1 AND action='dispatch'),
        (SELECT encrypted_join_url IS NULL FROM meeting_join_confirmations WHERE id=$2)",
    )
    .bind(company)
    .bind(pending)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(facts, (1, 1, true));
    server.abort();
}
