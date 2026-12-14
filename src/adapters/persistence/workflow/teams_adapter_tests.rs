//! Database-backed verification for Phase p03 Microsoft Teams Adapter (WM-P03-B1).

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use crate::adapters::persistence::test_support::link_chat_account;
use crate::application::ports::participant::ParticipantIdentityLinker as _;
use crate::application::transport::chat_kit::identity_link::issue_identity_link_code;
use crate::use_cases::integration::InstallationPersistence as _;
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing::{get, post, put},
};
use base64::Engine as _;
use chrono::{Duration as ChronoDuration, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use secrecy::SecretString;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Barrier, Mutex, broadcast};
use uuid::Uuid;

use super::decision_tests::DecisionFixture;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::webhooks::{guard::WebhookAdmissionGuard, teams::TeamsWebhookVerifier},
        monitoring::InMemoryMonitor,
        persistence::{
            PostgresPersistence,
            credentials::CredentialCipher,
            delivery::enqueue::insert_delivery_on,
            test_support::{create_channel, own_database},
        },
        protocols::{
            chat_kit::ChatHttpClient,
            teams::{
                ConnectTeamsInstallationRequest, TeamsAppConfig, TeamsBindingRequest,
                TeamsBotConnectorClient, TeamsConsentStateCodec, TeamsEgressClient,
                TeamsInboundDecoder, TeamsInstallationService, TeamsJwtVerifier, TeamsRenderer,
                validate_teams_service_url,
            },
        },
    },
    app_error::AppError,
    application::{
        ports::{
            channel::{ChannelPersistence, ChannelWrite, RoomCreate},
            integration::ChannelBindingPersistence,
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
                ChatDeliveryEngine, ChatRateLimiter, ChatReconcileSettlement,
                InteractiveCallbackRouter, InteractivePromptDeliveryStore,
                NewInteractivePromptDelivery,
            },
        },
        use_cases::{
            agent::{AgentPersistence, AgentWrite},
            company::{CompanyPersistence, CompanyWrite},
            integration::{CredentialScope, InstallationCredentialStore},
            thread::{InboundIngestPorts, ThreadStores, ThreadUseCases},
            user::UserPersistence,
        },
        workflow::WorkflowActor,
    },
    entities::{
        address::AddressTarget,
        channel::ChannelKind,
        creation::CreationProvenance,
        message::CanonicalMessageId,
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, BindingStatus, DeliveryPurpose,
            DeliveryStatus, ExternalConversationKind, ExternalEndpointKey, ExternalMessageKey,
            ExternalThreadKey, InstallationStatus, IntegrationCredentialKind, InteractiveAction,
            InteractiveActionStyle, InteractiveDecisionBinding, InteractivePrompt,
            InteractivePromptDeliveryStatus, InteractivePromptId, InteractivePromptKind,
            TransportKind,
        },
    },
};

// Throwaway test-only RSA-2048 key fixtures (DER base64) for exercising real RS256 JWKS
// verification in `TeamsJwtVerifier` without adding external keygen crates or PEM headers.
const TEST_RSA_KID_1: &str = "teams-test-key-1";
const TEST_RSA_N_1: &str = "z_mGO7MLclbvU5JhUCEKhlFEQ-lUnWcp8Bhvvv_cxdQcgEsCu5dnJXGg6uVb6jX475_VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr--818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37_nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat-gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO-l4i81GJZyFcVz3u4dGSB-amkK_Z0_eTfI2dduUFW11i-FXrw7rqQRaKw";
const TEST_RSA_E: &str = "AQAB";
const TEST_RSA_DER_B64_1: &str = "MIIEowIBAAKCAQEAz/mGO7MLclbvU5JhUCEKhlFEQ+lUnWcp8Bhvvv/cxdQcgEsCu5dnJXGg6uVb6jX475/VACq8gFjYN229YVkWJ2AAtPIkfqTHyFZet2W10NhnWUxs2Kpa0DaJsIYSFcBQQVFr++818cAr3Tn3IyQu9Hom1eTDQXEiMsJeh8YmOKLOF37/nwhTVcOEeKU9SprrsbAzY9RW6NfgvWMrkvFQo2ZZ1qBPx7QN3N4Vhat+gbGTWSSOIgZ3IiFu44u8SnANGUknSArm23eZAafwKPV57PfkPIMiO+l4i81GJZyFcVz3u4dGSB+amkK/Z0/eTfI2dduUFW11i+FXrw7rqQRaKwIDAQABAoIBAQCrfx17uSblQF7V0U1BoB1nqTfbsFq/+UQR4nSzUZWh5EkkWbaFLlI2BD8ns75ZoewG3QvtuU/7nkedXXbfAXFNQtMSYuJJNGQyBVbRcKO+9dQzRNw0xjVgoLhlwgjDuvPzCMs80oLvOQJyyMvMRJgbrWa81olUO5BxvunomDMIW2s8Bgm60ykou3IBzpgdHdcEE5ONXcbQC7RBiuw45vsRVz0VMVWdHfPih66T/jYzKxpKvemxx8PUWcNei1rmOVMB+xdRjS3g1j+uf5YB8FUurEeG3Vm88jC14U0KcWMxlT7Dk4mxDn+UiiA9AkA4ehgzTwvDb6t4MJa1M2ixBbIxAoGBAO94iP0os7j1KbwqM1KXARgUHFZ24NNN6DOFdvj7Gs/FpJlKG2GnFWyRd5ZnRov0JZvvj9gOYgTrGitPz/FZK58OMlLItQxckFk1Vb4B0ZLSZhB/UkCdHMj+fPha9GoGK8Ic4IB2xzNArTD9PLp3wAc2t6ccfZ97ZGk3hQS3XtXPAoGBAN5Uc1WX7lISSOraQtcetLkWoo8hEk3ZlgpmYMvxIpvsO1myJgFWunXTNFEAEsvpM96GUJ5klQ/h8Xv8B9gVxR7Qiefs/vDRD+24aPNI8ThswCn+0szv2dZi1OsLTlUGtSw3r3RY19seYcH1JwU0FT9WJaUXDFvDhSHAVlNYPWjlAoGAdR4KQWYKn8anZrNs7lOT4WbUhSUWx8EucyQvD44fisYqvh2UTqocvEBYsGJKCmCZlC4Rt6UxIx6oac5a8LqfruaOjhZDFYyfvEFtccQJ7zifWioq3Bb64QI1tHEnYEMsW38r/SgaPGLBUVhIvxmZ/O0x3LT+a2U5sovIronQA9kCgYAVguxJ2tJnRHejqYyQDduEkQkXeiawO55F0VQKR4GGvpubeR4uQPr3jYDhWXV4H08yd6JzQN4fVEguK9uCb9DLw3ekZgzgtgmpgY8+As+8GuGY7pvs0kQsdxGM0GI63dRHu/eQ9UulWtIwlwy4dyqbHzWzPIConElUU6zGkaIXdQKBgEZWMBjH06YNJhJ1yagGTTBL2mUzFo2/nwSveg5TJvpJ5kUCu41VZkRjkxWgdrQ3cgk7uTD3OFs8qr5PoknS43SVBuqv3FHpbhtkGJb4uEDmo0qPOsRRVxFdVFyPZweVVaW7JBXloWBIihyiryGLNKJXbXPnBw9KvHs1i/AmdZRE";
const TEST_RSA_DER_B64_2: &str = "MIIEpAIBAAKCAQEAwO4EI4T1pivjfLuesCRcgZIZ2xS+cJh4JqfjXFmDBwoF5BMR5caHpJuNK17rokshv5JsJ0lT0Hdlm/Cr7qoES8kOk3Vgje9EoPCIxTin7ywrnmtusi2Gb3njezkx27DL/d50qk4caZ1sU6Wmcl7/2yKeSlcEOuEWDdrw237wGtUDBxigJ5r6uDgN6mkHUqvrdLmc2kidGmzzxMoWplEve/pz0+sVY6NFikWvpCZp3ScBqIu74b6R8zLiAaziy4AVhVqU3GhuIctqa4E4gWQrHHkCuuuQmnOz5huxKJDhDHsbtnwdGANBEXfQHdsdubyrPUExRlwzmlcSuR5MI9kXTwIDAQABAoIBAQC5BQnPDnmOTNSzEDMU9SoJ0JUfNvuTe4TufV9bdzRjEceofGlTlFsND2gIydTsJWVOFRvHaVkJuRcmv14DWeUY0M47t/tK4sVMGqDvkm/qvM9v89OK6IHecmQoDie0ag6XfjkgAhzZZHE4nsnLMTPpcX+gB2c1GBtQWkFWHpwg/bB6RUqRRNfueksBlnVyBy/1vhnBh3MsUvMh41NCrVox7A+NawfBstgbG4q+7vagSSZYmp1kyFmHUa/IGwhJalccZu1pqfI03g36gfWV308zXGx+/vSXy8xqLD7JUXQ/QU15NBBkQYLV6IR9HJGzmyl4Q2FYgBEr6sRuwOG7IkkRAoGBAOdG8TFcqhdSFCcwr/vKLHROUSazyAlMGD3DYMuZnMbaVLx3+O8mGK5FDerkI2EKxr+f0ixro6XC457DfPFaVyyRZKf/BCgPp/D1tOSaXZTRB8KEbA74xnbMIL/fXCl9fK6EgUMQTiPqbcicgRGSaSR0H8ISiFAfIY0DNJWQrX6DAoGBANWNq/7TnHI3SAZAoQqmwlbQMdV9LteFBWh9QkRvTEDx+k1geyaBmhghSRzgKrNzZfU04ejQNIaBxtCAgwSwqps5r3OgwsOchSNRaqsmnvHIscuRNdL0LGtKpN9CgjUIzOTB8dGpl73iCKi7V23eZXf2KyFS07odMSNcfi/oMapFAoGAQ6D/DowmQMODmSInk90+upPcLxELQYy62fSz7VVx/sQBW0tJw8TEGtGejD1CCzJ3g7lcYBjptaMTpG1Nr9XW//VUFbwAnyZU2aU/zElHbCjjuAG5B3e/sSVnvjO2Y3uKZg3hLpcqAl6e07bQFy9VB4/daYa5zZQM34s8aS/xS7kCgYEAou3Y6K3ocZfNwr9yXp8GLJfhPYGpyFK74pGWioHjyrUThA91Rdahi4Fxt68rxQfpJSC4rxiSyoCfABrcWyqyr4VeYDip//Yd+ek3Ged4Yv388FQUnaMfdKhZi+DBWNcjA/EYnx7mH8AhXSK5vKBuCA1vsJfx49A72j/KIqDjq4UCgYAu7BQ9En2PU6WOmyyK5OXmh/vOrQzJGfX+8a1ng3SqT4vFvJynOVjv7/HEISnVHJ6SiNFZ8x++ks9Hwixno8GjWuQfBxuhMqMXaZAQHoyJ/8l5zM6Gpj6b2o6rMVqU73cSyIEQ+UsC1S/M3uVZZhrF+Kx0L/7a5QuHdRB0gMGm4A==";

const TEST_ISSUER: &str = "https://api.botframework.com";
const TEST_APP_ID: &str = "11111111-2222-3333-4444-555555555555";

#[derive(Serialize)]
struct TestBotJwtClaims {
    iss: String,
    aud: String,
    exp: i64,
    nbf: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    serviceurl: Option<String>,
}

fn sign_test_jwt(
    der_b64: &str,
    kid: &str,
    iss: &str,
    aud: &str,
    exp: i64,
    nbf: i64,
    serviceurl: Option<&str>,
) -> String {
    let der = base64::engine::general_purpose::STANDARD
        .decode(der_b64)
        .expect("valid test RSA DER");
    let key = EncodingKey::from_rsa_der(&der);
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_string());
    let claims = TestBotJwtClaims {
        iss: iss.to_string(),
        aud: aud.to_string(),
        exp,
        nbf,
        serviceurl: serviceurl.map(ToOwned::to_owned),
    };
    encode(&header, &claims, &key).expect("sign test JWT")
}

#[derive(Clone)]
struct MockTeamsState {
    base_url: Arc<Mutex<String>>,
    token_calls: Arc<AtomicUsize>,
    token_delay_ms: Arc<AtomicUsize>,
    /// Tenants whose token endpoint was called, in order.
    token_tenants: Arc<Mutex<Vec<String>>>,
    /// Tenants where the app is not present: their token endpoint refuses it.
    rejected_tenants: Arc<Mutex<Vec<String>>>,
    posted_activities: Arc<Mutex<Vec<Value>>>,
    updated_activities: Arc<Mutex<Vec<Value>>>,
    post_calls: Arc<AtomicUsize>,
    fail_next_post_401: Arc<AtomicBool>,
    fail_next_post_429: Arc<AtomicBool>,
    fail_next_post_503_after_record: Arc<AtomicBool>,
    next_act_seq: Arc<AtomicUsize>,
}

impl MockTeamsState {
    fn new() -> Self {
        Self {
            base_url: Arc::new(Mutex::new(String::new())),
            token_calls: Arc::new(AtomicUsize::new(0)),
            token_delay_ms: Arc::new(AtomicUsize::new(0)),
            token_tenants: Arc::new(Mutex::new(Vec::new())),
            rejected_tenants: Arc::new(Mutex::new(Vec::new())),
            posted_activities: Arc::new(Mutex::new(Vec::new())),
            updated_activities: Arc::new(Mutex::new(Vec::new())),
            post_calls: Arc::new(AtomicUsize::new(0)),
            fail_next_post_401: Arc::new(AtomicBool::new(false)),
            fail_next_post_429: Arc::new(AtomicBool::new(false)),
            fail_next_post_503_after_record: Arc::new(AtomicBool::new(false)),
            next_act_seq: Arc::new(AtomicUsize::new(1)),
        }
    }
}

async fn start_mock_teams_server(state: MockTeamsState) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/.well-known/openidconfiguration", get(mock_openid_config))
        .route("/.well-known/jwks.json", get(mock_jwks))
        .route("/{tenant_id}/oauth2/v2.0/token", post(mock_oauth_token))
        .route(
            "/v3/conversations/{conv_id}/activities",
            post(mock_post_activity).get(mock_list_activities),
        )
        .route(
            "/v3/conversations/{conv_id}/activities/{act_id}",
            put(mock_update_activity),
        )
        .with_state(state.clone());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local mock Teams listener");
    let addr = listener.local_addr().expect("mock local addr");
    let base_url = format!("http://127.0.0.1:{}", addr.port());
    *state.base_url.lock().await = base_url.clone();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (base_url, handle)
}

async fn mock_openid_config(State(state): State<MockTeamsState>) -> impl IntoResponse {
    let base = state.base_url.lock().await.clone();
    Json(json!({
        "issuer": TEST_ISSUER,
        "jwks_uri": format!("{base}/.well-known/jwks.json"),
    }))
}

async fn mock_jwks() -> impl IntoResponse {
    Json(json!({
        "keys": [
            {
                "kty": "RSA",
                "kid": TEST_RSA_KID_1,
                "use": "sig",
                "alg": "RS256",
                "n": TEST_RSA_N_1,
                "e": TEST_RSA_E,
            }
        ]
    }))
}

async fn mock_oauth_token(
    State(state): State<MockTeamsState>,
    Path(tenant_id): Path<String>,
    body: String,
) -> axum::response::Response {
    state.token_tenants.lock().await.push(tenant_id.clone());
    // Entra issues a token only for an app present in that tenant, with its real secret.
    if state.rejected_tenants.lock().await.contains(&tenant_id)
        || body.contains("client_secret=wrong-secret")
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_client" })),
        )
            .into_response();
    }
    let delay = state.token_delay_ms.load(Ordering::SeqCst);
    if delay > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(delay as u64)).await;
    }
    let call_num = state.token_calls.fetch_add(1, Ordering::SeqCst) + 1;
    Json(json!({
        "token_type": "Bearer",
        "expires_in": 3600,
        "access_token": format!("teams-access-token-{call_num}"),
    }))
    .into_response()
}

async fn mock_post_activity(
    State(state): State<MockTeamsState>,
    Path(conv_id): Path<String>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    state.post_calls.fetch_add(1, Ordering::SeqCst);

    if state.fail_next_post_401.swap(false, Ordering::SeqCst) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "token_expired" })),
        )
            .into_response();
    }

    if state.fail_next_post_429.swap(false, Ordering::SeqCst) {
        let mut headers = HeaderMap::new();
        headers.insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
        return (
            StatusCode::TOO_MANY_REQUESTS,
            headers,
            Json(json!({ "error": "rate_limited" })),
        )
            .into_response();
    }

    let seq = state.next_act_seq.fetch_add(1, Ordering::SeqCst);
    let act_id = format!("teams-act-{seq}");
    body["id"] = json!(act_id.clone());
    body["_conversation_id"] = json!(conv_id);
    state.posted_activities.lock().await.push(body);

    if state
        .fail_next_post_503_after_record
        .swap(false, Ordering::SeqCst)
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "transient_gateway_drop" })),
        )
            .into_response();
    }

    (StatusCode::CREATED, Json(json!({ "id": act_id }))).into_response()
}

async fn mock_update_activity(
    State(state): State<MockTeamsState>,
    Path((conv_id, act_id)): Path<(String, String)>,
    Json(mut body): Json<Value>,
) -> impl IntoResponse {
    body["id"] = json!(act_id.clone());
    body["_conversation_id"] = json!(conv_id);
    state.updated_activities.lock().await.push(body);
    (StatusCode::OK, Json(json!({ "id": act_id }))).into_response()
}

async fn mock_list_activities(State(state): State<MockTeamsState>) -> impl IntoResponse {
    let items = state.posted_activities.lock().await.clone();
    Json(json!({ "activities": items }))
}

fn test_chat_http_for(base_url: &str) -> ChatHttpClient {
    ChatHttpClient::new(
        HttpDestinationPolicy::new([base_url.to_string()]).expect("valid local test origin"),
    )
}

fn test_teams_config(base_url: &str) -> Arc<TeamsAppConfig> {
    Arc::new(TeamsAppConfig::for_test(
        Some(TEST_APP_ID.to_string()),
        Some("test-bot-secret".to_string()),
        format!("{base_url}/.well-known/openidconfiguration"),
        format!("{base_url}/{{tenant_id}}/oauth2/v2.0/token"),
        vec!["127.0.0.1".into()],
        vec![TEST_ISSUER.into()],
        true,
    ))
}

fn build_teams_service(
    persistence: Arc<PostgresPersistence>,
    config: Arc<TeamsAppConfig>,
    http: ChatHttpClient,
) -> TeamsInstallationService {
    let client = TeamsBotConnectorClient::new(http, config.clone());
    let state_codec = TeamsConsentStateCodec::new("test-jwt-secret-for-teams-tests");
    TeamsInstallationService::new(
        config,
        client,
        state_codec,
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
    )
}

fn build_thread_use_cases(persistence: Arc<PostgresPersistence>) -> Arc<ThreadUseCases> {
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(TeamsRenderer::new()))
            .expect("register teams renderer"),
    );
    Arc::new(ThreadUseCases::new(
        ThreadStores {
            threads: persistence.clone(),
            channels: persistence.clone(),
            companies: persistence.clone(),
            participants: persistence.clone(),
        },
        InboundIngestPorts {
            committer: persistence.clone(),
            correlation: persistence.clone(),
            bindings: persistence.clone(),
            standalone_deliveries: persistence.clone(),
        },
        renderers,
        Arc::new(ThreadSettings {
            max_spam_score: 5.0,
            mail_domain: "example.test".into(),
        }),
    ))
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

#[tokio::test]
async fn teams_installation_tenant_pinning_service_url_allowlist_cross_company_isolation_and_disconnect()
 {
    let Some(db) = own_database().await else {
        return;
    };
    let persistence = test_persistence(db.pool.clone());
    let prod_config = Arc::new(TeamsAppConfig::from_env("app.openbots.test"));
    // Production allowlists, but Entra is the local mock: connecting proves the credentials
    // against the claimed tenant's token endpoint (finding 01 #3).
    let mock = MockTeamsState::new();
    let (base_url, server) = start_mock_teams_server(mock.clone()).await;
    let proving_config = Arc::new(TeamsAppConfig::for_test(
        Some(TEST_APP_ID.into()),
        None,
        format!("{base_url}/.well-known/openidconfiguration"),
        format!("{base_url}/{{tenant_id}}/oauth2/v2.0/token"),
        vec!["botframework.com".into(), "teams.microsoft.com".into()],
        vec![TEST_ISSUER.into()],
        false,
    ));
    let service = build_teams_service(
        persistence.clone(),
        proving_config,
        test_chat_http_for(&base_url),
    );

    let (company_a, admin_a) = setup_company(&persistence, "teamsa").await;
    let (company_b, admin_b) = setup_company(&persistence, "teamsb").await;
    let desk_a = create_channel(
        &persistence,
        company_a,
        ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk_a");

    // 1. Strict `serviceUrl` host allowlist refuses internal/IP/HTTP/arbitrary URLs.
    for bad_url in [
        "https://169.254.169.254/latest/meta-data",
        "https://127.0.0.1:8080/",
        "https://localhost/v3",
        "http://smba.botframework.com/amer/",
        "https://evilbotframework.com/amer/",
        "https://attacker.example.com/amer/",
    ] {
        let err = service
            .connect_installation(ConnectTeamsInstallationRequest {
                company_id: company_a,
                tenant_id: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into(),
                app_id: TEST_APP_ID.into(),
                client_secret: SecretString::from("teams-client-secret".to_string()),
                service_url: bad_url.into(),
                display_name: "Contoso M365".into(),
                bot_name: Some("OpenBot".into()),
                granted_scopes: vec!["https://api.botframework.com/.default".into()],
                actor: CreationProvenance::user(admin_a),
            })
            .await
            .expect_err(&format!("must refuse untrusted serviceUrl: {bad_url}"));
        assert!(matches!(err, AppError::BadRequest(_)), "got {err:?}");
    }
    assert!(
        validate_teams_service_url(
            "https://smba.botframework.com/amer/",
            &prod_config.allowed_service_hosts,
            false
        )
        .is_ok()
    );

    // 1b. Crafted non-UUID `tenant_id` (path/query injection) is refused (WM-P03-B1-R1-F2).
    let bad_tenant_err = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id: company_a,
            tenant_id: "abc/../../evil?foo=1#frag".into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret".to_string()),
            service_url: "https://smba.botframework.com/amer/".into(),
            display_name: "Injected Tenant".into(),
            bot_name: None,
            granted_scopes: vec![],
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect_err("must refuse path-injection tenant_id");
    assert!(matches!(bad_tenant_err, AppError::BadRequest(_)));
    assert!(prod_config.token_url_for_tenant("abc/../../evil").is_err());

    // 1c. Entra admin consent state issue + callback verification (WM-P03-B1-R1-F4).
    let consent_cfg = Arc::new(TeamsAppConfig::for_test(
        Some(TEST_APP_ID.into()),
        None,
        "https://login.botframework.com/v1/.well-known/openidconfiguration".into(),
        "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token".into(),
        vec!["botframework.com".into()],
        vec![TEST_ISSUER.into()],
        false,
    ));
    let consent_service = build_teams_service(
        persistence.clone(),
        consent_cfg,
        ChatHttpClient::new(HttpDestinationPolicy::default()),
    );
    let now = Utc::now();
    let (consent_url, consent_state) = consent_service
        .begin_admin_consent(company_a, admin_a, None, now)
        .expect("begin admin consent");
    assert!(consent_url.contains("/adminconsent?"));
    let verified_cb = consent_service
        .verify_admin_consent_callback(
            &consent_state,
            "AAAAAAAA-1111-2222-3333-BBBBBBBBBBBB",
            "True",
            admin_a,
            now,
        )
        .expect("valid consent callback");
    assert_eq!(verified_cb.company_id, company_a);
    assert_eq!(
        verified_cb.tenant_id,
        "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb"
    );
    assert!(matches!(
        consent_service
            .verify_admin_consent_callback(
                &consent_state,
                "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                "True",
                admin_b,
                now
            )
            .unwrap_err(),
        AppError::Forbidden(_)
    ));
    assert!(matches!(
        consent_service
            .verify_admin_consent_callback(
                &consent_state,
                "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                "True",
                admin_a,
                now + ChronoDuration::minutes(30)
            )
            .unwrap_err(),
        AppError::BadRequest(_)
    ));
    assert!(matches!(
        consent_service
            .verify_admin_consent_callback(
                "tampered.jwt.token",
                "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
                "True",
                admin_a,
                now
            )
            .unwrap_err(),
        AppError::BadRequest(_)
    ));

    // 1d. Finding 01 #3: nothing is installed without proof. A secret Entra refuses, a tenant
    //     the app is not present in, and (in shared-app mode) any app but the deployment's are
    //     all refused before a row or a secret is stored.
    mock.rejected_tenants
        .lock()
        .await
        .push("cccccccc-1111-2222-3333-dddddddddddd".into());
    for (tenant, app_id, secret) in [
        (
            "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
            TEST_APP_ID,
            "wrong-secret",
        ),
        (
            "cccccccc-1111-2222-3333-dddddddddddd",
            TEST_APP_ID,
            "teams-client-secret-a",
        ),
        (
            "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb",
            "99999999-8888-7777-6666-555555555555",
            "teams-client-secret-a",
        ),
    ] {
        let refused = service
            .connect_installation(ConnectTeamsInstallationRequest {
                company_id: company_a,
                tenant_id: tenant.into(),
                app_id: app_id.into(),
                client_secret: SecretString::from(secret.to_string()),
                service_url: "https://smba.botframework.com/amer/".into(),
                display_name: "Unproven".into(),
                bot_name: None,
                granted_scopes: vec![],
                actor: CreationProvenance::user(admin_a),
            })
            .await
            .expect_err("an unproven tenant claim must be refused");
        assert!(matches!(refused, AppError::BadRequest(_)), "{refused:?}");
    }
    assert!(
        persistence
            .list_installations(company_a)
            .await
            .unwrap()
            .is_empty(),
        "nothing is stored for an unproven claim"
    );
    // Entra unreachable: retryable, nothing stored.
    let unreachable = build_teams_service(
        persistence.clone(),
        Arc::new(TeamsAppConfig::for_test(
            Some(TEST_APP_ID.into()),
            None,
            format!("{base_url}/.well-known/openidconfiguration"),
            "http://127.0.0.1:9/{tenant_id}/oauth2/v2.0/token".into(),
            vec!["botframework.com".into()],
            vec![TEST_ISSUER.into()],
            true,
        )),
        ChatHttpClient::new(
            HttpDestinationPolicy::new(["http://127.0.0.1:9".to_string()]).unwrap(),
        ),
    )
    .connect_installation(ConnectTeamsInstallationRequest {
        company_id: company_a,
        tenant_id: "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb".into(),
        app_id: TEST_APP_ID.into(),
        client_secret: SecretString::from("teams-client-secret-a".to_string()),
        service_url: "https://smba.botframework.com/amer/".into(),
        display_name: "Unreachable".into(),
        bot_name: None,
        granted_scopes: vec![],
        actor: CreationProvenance::user(admin_a),
    })
    .await
    .expect_err("an unreachable Entra must not install anything");
    assert!(
        matches!(unreachable, AppError::ServiceUnavailable(_)),
        "{unreachable:?}"
    );

    // 2. Valid Microsoft 365 tenant installation (uppercase UUID canonicalized to lowercase)
    //    succeeds and seals OauthClientSecret.
    let tenant_id = "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb";
    let installation = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id: company_a,
            tenant_id: "AAAAAAAA-1111-2222-3333-BBBBBBBBBBBB".into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret-a".to_string()),
            service_url: "https://smba.botframework.com/amer/".into(),
            display_name: "Contoso M365".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["https://api.botframework.com/.default".into()],
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect("connect valid Teams tenant");
    assert_eq!(installation.transport, TransportKind::MicrosoftTeams);
    assert_eq!(installation.external_tenant_key.as_str(), tenant_id);
    assert_eq!(
        mock.token_tenants.lock().await.last().map(String::as_str),
        Some(tenant_id),
        "the proof asked the claimed tenant's own token endpoint"
    );
    assert_eq!(
        installation.metadata["service_url"],
        "https://smba.botframework.com/amer"
    );

    let stored_secret = persistence
        .read_credential(&CredentialScope {
            company_id: company_a,
            installation_id: installation.id,
            transport: TransportKind::MicrosoftTeams,
            kind: IntegrationCredentialKind::OauthClientSecret,
        })
        .await
        .expect("read credential");
    assert!(stored_secret.is_some());

    // 3. Cross-company isolation: company B cannot claim the same Microsoft 365 tenant.
    let hijack = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id: company_b,
            tenant_id: tenant_id.into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("teams-client-secret-b".to_string()),
            service_url: "https://smba.botframework.com/amer/".into(),
            display_name: "Hijack Tenant".into(),
            bot_name: None,
            granted_scopes: vec![],
            actor: CreationProvenance::user(admin_b),
        })
        .await
        .expect_err("cross-company tenant hijack must fail");
    assert!(matches!(hijack, AppError::Conflict(_)), "got {hijack:?}");

    // 4. Binding refuses missing manager consent and succeeds with explicit consent.
    let no_consent = service
        .bind_conversation(TeamsBindingRequest {
            company_id: company_a,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk_a.id),
            conversation_id: "19:chan-a@thread.tacv2".into(),
            team_id: Some("team-1".into()),
            service_url: None,
            display_label: "#support".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 5,
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: false,
            granted_by_user_id: admin_a,
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect_err("must require explicit consent");
    assert!(matches!(no_consent, AppError::BadRequest(_)));

    let binding = service
        .bind_conversation(TeamsBindingRequest {
            company_id: company_a,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk_a.id),
            conversation_id: "19:chan-a@thread.tacv2".into(),
            team_id: Some("team-1".into()),
            service_url: None,
            display_label: "#support".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 5,
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: admin_a,
            actor: CreationProvenance::user(admin_a),
        })
        .await
        .expect("bind private Teams channel");
    assert_eq!(binding.status, BindingStatus::Active);
    assert_eq!(
        binding.metadata["service_url"],
        "https://smba.botframework.com/amer"
    );

    // 5. A non-member from company B cannot start linking on company A (`Forbidden`); a member
    //    links their immutable AAD Object ID only by redeeming a code sent from it.
    let non_member_err = link_chat_account(
        persistence.as_ref(),
        company_a,
        admin_b,
        installation.id,
        "cccccccc-1111-2222-3333-dddddddddddd",
    )
    .await
    .expect_err("non-member cannot link Teams identity");
    assert!(matches!(non_member_err, AppError::Forbidden(_)));

    link_chat_account(
        persistence.as_ref(),
        company_a,
        admin_a,
        installation.id,
        "cccccccc-1111-2222-3333-dddddddddddd",
    )
    .await
    .expect("member links immutable AAD Object ID");
    let linked = persistence
        .list_verified_identities_for_user(company_a, admin_a)
        .await
        .unwrap()
        .into_iter()
        .find(|identity| identity.transport == TransportKind::MicrosoftTeams)
        .expect("linked Teams identity");
    assert_eq!(
        linked.subject.as_str(),
        "cccccccc-1111-2222-3333-dddddddddddd"
    );

    // 6. Clean disconnect disables bindings, deletes secrets, and revokes installation.
    let revoked = service
        .disconnect_installation(
            company_a,
            installation.id,
            CreationProvenance::user(admin_a),
        )
        .await
        .expect("disconnect Teams installation");
    assert_eq!(revoked.status, InstallationStatus::Revoked);

    let updated_binding = persistence
        .get_binding(company_a, binding.id)
        .await
        .expect("load binding")
        .expect("binding still exists for audit");
    assert_eq!(updated_binding.status, BindingStatus::Disabled);

    let secret_after = persistence
        .read_credential(&CredentialScope {
            company_id: company_a,
            installation_id: installation.id,
            transport: TransportKind::MicrosoftTeams,
            kind: IntegrationCredentialKind::OauthClientSecret,
        })
        .await
        .expect("read deleted credential");
    assert!(secret_after.is_none());
    server.abort();
}

#[tokio::test]
async fn teams_ingress_jwt_verification_tenant_pinning_service_url_and_pre_parse_rejection() {
    let Some(db) = own_database().await else {
        return;
    };
    let persistence = test_persistence(db.pool.clone());
    let mock = MockTeamsState::new();
    let (base_url, server) = start_mock_teams_server(mock.clone()).await;
    let config = test_teams_config(&base_url);
    let http = test_chat_http_for(&base_url);
    let service = build_teams_service(persistence.clone(), config.clone(), http.clone());

    let (company_id, admin_id) = setup_company(&persistence, "teamsjwt").await;
    let pinned_tenant = "11111111-aaaa-bbbb-cccc-222222222222";
    let installation = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: pinned_tenant.into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("bot-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "JWT Test Tenant".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec![],
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("connect tenant");

    let monitor = Arc::new(InMemoryMonitor::new());
    let guard =
        WebhookAdmissionGuard::new(persistence.clone(), InboundEventWakeups::new(), monitor);
    let verifier = TeamsWebhookVerifier::new(
        config.clone(),
        TeamsJwtVerifier::new(http, config.clone()),
        persistence.clone(),
        persistence.clone(),
    );

    let now = Utc::now();
    let exp_ok = (now + ChronoDuration::minutes(10)).timestamp();
    let nbf_ok = (now - ChronoDuration::minutes(1)).timestamp();

    let bearer_headers = |token: &str| {
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        h
    };

    // 1. Pre-parse auth gate: malformed JSON with forged signature (KEY2 claiming KID_1) returns
    //    401 Unauthorized (never 400 Bad Request!).
    let forged_jwt = sign_test_jwt(
        TEST_RSA_DER_B64_2,
        TEST_RSA_KID_1,
        TEST_ISSUER,
        TEST_APP_ID,
        exp_ok,
        nbf_ok,
        None,
    );
    let resp = guard
        .admit_at(
            &verifier,
            &bearer_headers(&forged_jwt),
            Body::from("{not-valid-json"),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 2. Spoofed issuer, spoofed audience, expired `exp`, and future `nbf` all rejected with 401.
    let valid_body = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-1",
        "serviceUrl": base_url,
        "conversation": { "id": "19:chan@thread.tacv2" },
        "from": { "id": "29:u1", "aadObjectId": "aaaaaaaa-0000-0000-0000-111111111111" },
        "channelData": { "tenant": { "id": pinned_tenant } },
        "text": "hello"
    }))
    .unwrap();

    for (label, token) in [
        (
            "spoofed_iss",
            sign_test_jwt(
                TEST_RSA_DER_B64_1,
                TEST_RSA_KID_1,
                "https://evil-issuer.example.com",
                TEST_APP_ID,
                exp_ok,
                nbf_ok,
                None,
            ),
        ),
        (
            "spoofed_aud",
            sign_test_jwt(
                TEST_RSA_DER_B64_1,
                TEST_RSA_KID_1,
                TEST_ISSUER,
                "99999999-9999-9999-9999-999999999999",
                exp_ok,
                nbf_ok,
                None,
            ),
        ),
        (
            "expired",
            sign_test_jwt(
                TEST_RSA_DER_B64_1,
                TEST_RSA_KID_1,
                TEST_ISSUER,
                TEST_APP_ID,
                (now - ChronoDuration::minutes(5)).timestamp(),
                (now - ChronoDuration::minutes(10)).timestamp(),
                None,
            ),
        ),
        (
            "future_nbf",
            sign_test_jwt(
                TEST_RSA_DER_B64_1,
                TEST_RSA_KID_1,
                TEST_ISSUER,
                TEST_APP_ID,
                (now + ChronoDuration::minutes(30)).timestamp(),
                (now + ChronoDuration::minutes(10)).timestamp(),
                None,
            ),
        ),
    ] {
        let resp = guard
            .admit_at(
                &verifier,
                &bearer_headers(&token),
                Body::from(valid_body.clone()),
                now,
            )
            .await;
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "case {label} must return 401"
        );
    }

    let good_jwt = sign_test_jwt(
        TEST_RSA_DER_B64_1,
        TEST_RSA_KID_1,
        TEST_ISSUER,
        TEST_APP_ID,
        exp_ok,
        nbf_ok,
        None,
    );

    // 3. Untrusted `serviceUrl` is refused (403) before persistence.
    let bad_service_body = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-bad-svc",
        "serviceUrl": "https://evil.example.com/v3",
        "conversation": { "id": "19:chan@thread.tacv2" },
        "from": { "id": "29:u1", "aadObjectId": "aaaaaaaa-0000-0000-0000-111111111111" },
        "channelData": { "tenant": { "id": pinned_tenant } },
        "text": "ssrf attempt"
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &bearer_headers(&good_jwt),
            Body::from(bad_service_body),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 4. Spoofed / unpinned `channelData.tenant.id` is refused (403) before persistence.
    let wrong_tenant_body = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-wrong-tenant",
        "serviceUrl": base_url,
        "conversation": { "id": "19:chan@thread.tacv2" },
        "from": { "id": "29:u1", "aadObjectId": "aaaaaaaa-0000-0000-0000-111111111111" },
        "channelData": { "tenant": { "id": "99999999-aaaa-bbbb-cccc-000000000000" } },
        "text": "wrong tenant"
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &bearer_headers(&good_jwt),
            Body::from(wrong_tenant_body),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    let count_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM inbound_events WHERE company_id = $1")
            .bind(company_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(count_before, 0, "rejected webhooks must never persist");

    // 5. Valid JWT + pinned tenant (even uppercase UUID on wire) + allowed serviceUrl admits cleanly.
    let upper_tenant_body = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-1",
        "serviceUrl": base_url,
        "conversation": { "id": "19:chan@thread.tacv2" },
        "from": { "id": "29:u1", "aadObjectId": "aaaaaaaa-0000-0000-0000-111111111111" },
        "channelData": { "tenant": { "id": pinned_tenant.to_ascii_uppercase() } },
        "text": "hello"
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &verifier,
            &bearer_headers(&good_jwt),
            Body::from(upper_tenant_body),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);

    let count_after: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM inbound_events WHERE company_id = $1 AND installation_id = $2",
    )
    .bind(company_id)
    .bind(installation.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(count_after, 1);

    // 6. Per-installation mode (`config.app_id == None`) MUST fail closed with 401 when
    //    `installation.metadata.app_id` is missing or blank (WM-P03-B1-R1-F1).
    sqlx::query(
        "UPDATE integration_installations SET metadata = jsonb_build_object('service_url', $1) WHERE id = $2",
    )
    .bind(&base_url)
    .bind(installation.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();
    let no_app_config = Arc::new(TeamsAppConfig::for_test(
        None,
        None,
        format!("{base_url}/.well-known/openidconfiguration"),
        format!("{base_url}/{{tenant_id}}/oauth2/v2.0/token"),
        vec!["127.0.0.1".into()],
        vec![TEST_ISSUER.into()],
        true,
    ));
    let no_app_verifier = TeamsWebhookVerifier::new(
        no_app_config.clone(),
        TeamsJwtVerifier::new(test_chat_http_for(&base_url), no_app_config),
        persistence.clone(),
        persistence.clone(),
    );
    let unrelated_bot_jwt = sign_test_jwt(
        TEST_RSA_DER_B64_1,
        TEST_RSA_KID_1,
        TEST_ISSUER,
        "99999999-8888-7777-6666-555555555555",
        exp_ok,
        nbf_ok,
        None,
    );
    let fail_closed_body = serde_json::to_vec(&json!({
        "type": "message",
        "id": "act-fail-closed",
        "serviceUrl": base_url,
        "conversation": { "id": "19:chan@thread.tacv2" },
        "from": { "id": "29:u1", "aadObjectId": "aaaaaaaa-0000-0000-0000-111111111111" },
        "channelData": { "tenant": { "id": pinned_tenant } },
        "text": "forged aud without pinned app_id"
    }))
    .unwrap();
    let resp = guard
        .admit_at(
            &no_app_verifier,
            &bearer_headers(&unrelated_bot_jwt),
            Body::from(fail_closed_body),
            now,
        )
        .await;
    assert_eq!(
        resp.status(),
        StatusCode::UNAUTHORIZED,
        "missing pinned app_id with config.app_id=None must fail closed with 401"
    );

    server.abort();
}

#[tokio::test]
async fn teams_ingress_at_mentions_aad_object_id_thread_correlation_and_members_desk_non_override()
{
    let Some(db) = own_database().await else {
        return;
    };
    let persistence = test_persistence(db.pool.clone());
    let mock = MockTeamsState::new();
    let (base_url, server) = start_mock_teams_server(mock.clone()).await;
    let config = test_teams_config(&base_url);
    let http = test_chat_http_for(&base_url);
    let service = build_teams_service(persistence.clone(), config.clone(), http.clone());

    let (company_id, admin_id) = setup_company(&persistence, "teamsing").await;
    let tenant_id = "22222222-aaaa-bbbb-cccc-333333333333";
    let installation = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("bot-secret".to_string()),
            service_url: base_url.clone(),
            display_name: "Ingress Tenant".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec![],
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("connect tenant");

    // Create a Room with owner + agent `triage` on the roster AND a Members-only Desk bound with
    // `ConversationMembersReadAndParticipate` to prove non-override.
    let agent = AgentPersistence::create(
        persistence.as_ref(),
        company_id,
        AgentWrite {
            name: "Triage Agent".into(),
            slug: "triage".into(),
            ..AgentWrite::default()
        },
    )
    .await
    .expect("create agent");

    let agent_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(company_id)
            .bind(agent.id)
            .fetch_one(persistence.pool())
            .await
            .unwrap();
    let owner_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(admin_id)
            .fetch_one(persistence.pool())
            .await
            .unwrap();
    let root_dept: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(company_id)
    .fetch_one(persistence.pool())
    .await
    .unwrap();

    let room = ChannelPersistence::create_room(
        persistence.as_ref(),
        WorkflowActor::authenticated(admin_id).unwrap(),
        company_id,
        RoomCreate {
            settings: ChannelWrite {
                name: "Ops Room".into(),
                slug: "ops-room".into(),
                department_id: Some(crate::entities::department::DepartmentId::new(root_dept)),
                enabled: true,
                ..Default::default()
            },
            members: vec![
                crate::entities::transport::PrincipalId::new(owner_principal),
                crate::entities::transport::PrincipalId::new(agent_principal),
            ],
        },
    )
    .await
    .expect("create room");
    assert_eq!(room.kind, ChannelKind::Room);

    let members_desk = create_channel(
        &persistence,
        company_id,
        ChannelWrite {
            name: "Private Desk".into(),
            slug: "private-desk".into(),
            participant_emails: Some(vec![]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create members desk");

    let room_conv_id = "19:ops-room@thread.tacv2";
    service
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(room.id),
            conversation_id: room_conv_id.into(),
            team_id: Some("team-ops".into()),
            service_url: None,
            display_label: "Ops Room".into(),
            conversation_kind: ExternalConversationKind::StandardChannel,
            observed_member_count: 10,
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: admin_id,
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("bind room");

    let desk_conv_id = "19:members-desk@thread.tacv2";
    service
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(members_desk.id),
            conversation_id: desk_conv_id.into(),
            team_id: Some("team-ops".into()),
            service_url: None,
            display_label: "Members Desk".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 4,
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: admin_id,
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("bind members desk");

    let admin_oid = "aaaaaaaa-1111-4444-8888-000000000001";
    let outsider_oid = "bbbbbbbb-1111-4444-8888-000000000002";
    link_chat_account(
        persistence.as_ref(),
        company_id,
        admin_id,
        installation.id,
        admin_oid,
    )
    .await
    .expect("link admin aadObjectId");

    let thread_uc = build_thread_use_cases(persistence.clone());
    let decoders = InboundEventDecoderRegistry::new()
        .register(Arc::new(TeamsInboundDecoder::new(
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
            thread_uc,
        )))
        .expect("register teams decoder");
    let wakeups = InboundEventWakeups::new();
    let worker = Arc::new(InboundEventWorker::new(
        persistence.clone(),
        persistence.clone(),
        Arc::new(decoders),
        wakeups.clone(),
    ));
    let monitor = Arc::new(InMemoryMonitor::new());
    let guard = WebhookAdmissionGuard::new(persistence.clone(), wakeups, monitor);
    let verifier = TeamsWebhookVerifier::new(
        config.clone(),
        TeamsJwtVerifier::new(http, config.clone()),
        persistence.clone(),
        persistence.clone(),
    );

    let now = Utc::now();
    let jwt = sign_test_jwt(
        TEST_RSA_DER_B64_1,
        TEST_RSA_KID_1,
        TEST_ISSUER,
        TEST_APP_ID,
        (now + ChronoDuration::minutes(10)).timestamp(),
        (now - ChronoDuration::minutes(1)).timestamp(),
        None,
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {jwt}")).unwrap(),
    );

    // 1. Root + reply in Ops Room with `<at>triage</at>` mention correlate into ONE canonical thread.
    let root_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000001000",
        "serviceUrl": base_url,
        "conversation": { "id": format!("{room_conv_id};messageid=1700000001000") },
        "from": { "id": "29:admin", "name": "Teams Admin", "aadObjectId": admin_oid },
        "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": room_conv_id } },
        "text": "<at>triage</at> Database latency spike on eu-west-1"
    }))
    .unwrap();
    let reply_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000002000",
        "replyToId": "1700000001000",
        "serviceUrl": base_url,
        "conversation": { "id": format!("{room_conv_id};messageid=1700000001000") },
        "from": { "id": "29:admin", "name": "Teams Admin", "aadObjectId": admin_oid },
        "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": room_conv_id } },
        "text": "Following up with p99 graphs"
    }))
    .unwrap();

    // 2. Activity missing `from.aadObjectId` (carrying only display name) must fail terminally.
    let no_oid_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000003000",
        "serviceUrl": base_url,
        "conversation": { "id": room_conv_id },
        "from": { "id": "29:spoof", "name": "Teams Admin" },
        "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": room_conv_id } },
        "text": "Spoofed display name without aadObjectId"
    }))
    .unwrap();

    // 3. Members-only desk non-override: unlinked outsider refused, linked member accepted.
    let outsider_desk_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000004000",
        "serviceUrl": base_url,
        "conversation": { "id": desk_conv_id },
        "from": { "id": "29:outsider", "name": "External Guest", "aadObjectId": outsider_oid },
        "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": desk_conv_id } },
        "text": "Outsider trying to post into members-only desk"
    }))
    .unwrap();
    let member_desk_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000005000",
        "serviceUrl": base_url,
        "conversation": { "id": desk_conv_id },
        "from": { "id": "29:admin", "name": "Teams Admin", "aadObjectId": admin_oid },
        "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": desk_conv_id } },
        "text": "Linked member posting into members-only desk"
    }))
    .unwrap();

    for body in [
        root_payload,
        reply_payload,
        no_oid_payload,
        outsider_desk_payload,
        member_desk_payload,
    ] {
        let resp = guard
            .admit_at(&verifier, &headers, Body::from(body), now)
            .await;
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let (_tx, rx) = broadcast::channel(1);
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    // Room has 1 correlated thread with 2 messages, and `<at>triage</at>` normalized to `@triage`.
    let room_threads: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM threads WHERE channel_id = $1")
            .bind(room.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(room_threads, 1);

    let room_bodies: Vec<String> = sqlx::query_scalar(
        "SELECT m.clean_text_body FROM messages m JOIN thread_messages tm ON tm.message_id = m.id JOIN threads t ON t.id = tm.thread_id WHERE t.channel_id = $1 ORDER BY tm.created_at",
    )
    .bind(room.id)
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(room_bodies.len(), 2);
    assert!(
        room_bodies[0].starts_with("@triage "),
        "expected normalized @triage mention, got: {}",
        room_bodies[0]
    );

    // Event without `from.aadObjectId` was marked dead/terminal, never ingested.
    let no_oid_status: String = sqlx::query_scalar(
        "SELECT status FROM inbound_events WHERE external_event_key LIKE 'teams:message:%:1700000003000'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(no_oid_status, "dead_letter");

    // Members-only desk received ONLY the linked member's message (outsider refused!).
    let desk_bodies: Vec<String> = sqlx::query_scalar(
        "SELECT m.clean_text_body FROM messages m JOIN thread_messages tm ON tm.message_id = m.id JOIN threads t ON t.id = tm.thread_id WHERE t.channel_id = $1",
    )
    .bind(members_desk.id)
    .fetch_all(&db.pool)
    .await
    .unwrap();
    assert_eq!(desk_bodies.len(), 1);
    assert!(desk_bodies[0].contains("Linked member"));

    // Finding 01 #2: a member links their Teams account by sending their one-time code in a
    // personal chat with the bot; it is redeemed before routing and never stored.
    let issued = issue_identity_link_code(
        persistence.as_ref(),
        company_id,
        admin_id,
        installation.id,
        Utc::now(),
    )
    .await
    .unwrap();
    let new_oid = "dddddddd-1111-4444-8888-000000000009";
    let link_payload = serde_json::to_vec(&json!({
        "type": "message",
        "id": "1700000009000",
        "serviceUrl": base_url,
        "conversation": { "id": "a:personal-chat-link", "conversationType": "personal" },
        "from": { "id": "29:second-account", "name": "Admin Phone", "aadObjectId": new_oid },
        "channelData": { "tenant": { "id": tenant_id } },
        "text": format!("<p>{}</p>", issued.code.as_str())
    }))
    .unwrap();
    assert_eq!(
        guard
            .admit_at(&verifier, &headers, Body::from(link_payload), now)
            .await
            .status(),
        StatusCode::OK
    );
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}
    let linked = persistence
        .list_verified_identities_for_user(company_id, admin_id)
        .await
        .unwrap();
    assert!(
        linked
            .iter()
            .any(|identity| identity.subject.as_str() == new_oid),
        "{linked:?}"
    );
    let stored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE company_id = $1 AND clean_text_body LIKE '%LINK-%'",
    )
    .bind(company_id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(stored, 0);

    server.abort();
}

#[tokio::test]
async fn teams_adaptive_card_execute_settles_human_decision_updates_card_and_rejects_unlinked_and_second_clicks()
 {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let pool = fixture.persistence().pool().clone();
    let persistence = test_persistence(pool.clone());
    let company_id = fixture.scope.company.as_uuid();
    let owner_id = fixture.admission.binding.target.actor.user_id();
    let reviewer_user_id = fixture.users[0];
    let prompt_id = InteractivePromptId::random();

    let mock = MockTeamsState::new();
    let (base_url, server) = start_mock_teams_server(mock.clone()).await;
    let config = test_teams_config(&base_url);
    let http = test_chat_http_for(&base_url);
    let service = build_teams_service(persistence.clone(), config.clone(), http.clone());

    let tenant_id = "33333333-aaaa-bbbb-cccc-444444444444";
    let installation = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("bot-secret-card".to_string()),
            service_url: base_url.clone(),
            display_name: "Approval Tenant".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec![],
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("connect tenant");

    let desk = create_channel(
        &persistence,
        company_id,
        ChannelWrite {
            name: "Approvals".into(),
            slug: "approvals".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create approvals desk");

    let conv_id = "19:approvals@thread.tacv2";
    let binding = service
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: conv_id.into(),
            team_id: Some("team-approvals".into()),
            service_url: None,
            display_label: "Approvals".into(),
            conversation_kind: ExternalConversationKind::PrivateChannel,
            observed_member_count: 3,
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .expect("bind approvals channel");

    let reviewer_oid = "dddddddd-1111-4444-8888-000000000001";
    let unlinked_oid = "eeeeeeee-1111-4444-8888-000000000002";
    link_chat_account(
        persistence.as_ref(),
        company_id,
        reviewer_user_id,
        installation.id,
        reviewer_oid,
    )
    .await
    .expect("link reviewer aadObjectId");

    // Seed a canonical message so the approval notification delivery satisfies composite FKs.
    let author_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let msg_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Approval needed', 'Deploy open_bots v2.4?', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(msg_id)
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![7u8; 32])
    .execute(&pool)
    .await
    .unwrap();

    // 1. Render and deliver the Adaptive Card v1.5 approval prompt via `ChatDeliveryEngine`.
    let renderer = Arc::new(TeamsRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(renderer.clone())
            .expect("register teams renderer"),
    );
    let composer = DeliveryComposer::new(renderers, persistence.clone());
    let bot_client = TeamsBotConnectorClient::new(http.clone(), config.clone());
    let sender = Arc::new(ChatDeliveryEngine::new(
        TeamsEgressClient::new(
            bot_client,
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
        ),
        Arc::new(ChatRateLimiter::default()),
    ));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(renderer, sender)
            .expect("register teams transport"),
    );

    let prompt = InteractivePrompt::parse(
        prompt_id,
        InteractivePromptKind::HumanDecision,
        "Approve production release",
        "Deploy open_bots v2.4 to production?",
        vec![],
        vec![
            InteractiveAction::parse("accept", "Approve", InteractiveActionStyle::Primary, false)
                .unwrap(),
            InteractiveAction::parse(
                "revise",
                "Request changes",
                InteractiveActionStyle::Danger,
                false,
            )
            .unwrap(),
        ],
        Some(InteractiveDecisionBinding {
            decision_id: pending.decision.0,
            expected_revision: pending.revision,
            expected_artifact: pending.artifact_digest.clone(),
        }),
    )
    .expect("valid prompt");

    let content = CanonicalContent::parse("Approval needed", "Deploy open_bots v2.4?").unwrap();
    let card_delivery = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: CanonicalMessageId::new(msg_id),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("teams-card:{}", Uuid::new_v4()),
            content: &content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::MicrosoftTeams,
                installation_id: installation.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse(conv_id).unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: Some(prompt),
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .expect("compose adaptive card delivery");

    let mut tx = pool.begin().await.unwrap();
    insert_delivery_on(&mut tx, &card_delivery.delivery)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let delivery_worker = DeliveryWorker::new(persistence.clone(), registry.clone());
    let (_dtx, mut drx) = broadcast::channel(1);
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let posted = mock.posted_activities.lock().await.clone();
    assert_eq!(posted.len(), 1);
    let card_activity_id = posted[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        posted[0]["attachments"][0]["contentType"],
        "application/vnd.microsoft.card.adaptive"
    );
    assert_eq!(posted[0]["attachments"][0]["content"]["version"], "1.5");
    assert_eq!(
        posted[0]["attachments"][0]["content"]["actions"][0]["type"],
        "Action.Execute"
    );

    // Record the delivered prompt so `InteractiveCallbackRouter` can settle & refresh it.
    persistence
        .record_prompt_delivery(NewInteractivePromptDelivery {
            company_id,
            prompt_id,
            binding_id: binding.id,
            transport: TransportKind::MicrosoftTeams,
            prompt_kind: InteractivePromptKind::HumanDecision,
            decision_binding: Some(
                InteractiveDecisionBinding::parse(
                    pending.decision.0,
                    pending.revision,
                    pending.artifact_digest.clone(),
                )
                .unwrap(),
            ),
            external_thread_key: Some(ExternalThreadKey::parse(conv_id).unwrap()),
            external_message_key: ExternalMessageKey::parse(&card_activity_id).unwrap(),
        })
        .await
        .expect("record prompt delivery");

    // 2. Wire `InboundEventWorker` + `InteractiveCallbackRouter`.
    let thread_uc = build_thread_use_cases(persistence.clone());
    let decoders = InboundEventDecoderRegistry::new()
        .register(Arc::new(TeamsInboundDecoder::new(
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
            thread_uc,
        )))
        .expect("register teams decoder");
    let wakeups = InboundEventWakeups::new();
    let callback_router = Arc::new(InteractiveCallbackRouter::new(persistence.clone()));
    let inbound_worker = Arc::new(
        InboundEventWorker::new(
            persistence.clone(),
            persistence.clone(),
            Arc::new(decoders),
            wakeups.clone(),
        )
        .with_interactive_callbacks(callback_router),
    );
    let guard = WebhookAdmissionGuard::new(
        persistence.clone(),
        wakeups,
        Arc::new(InMemoryMonitor::new()),
    );
    let verifier = TeamsWebhookVerifier::new(
        config.clone(),
        TeamsJwtVerifier::new(http, config.clone()),
        persistence.clone(),
        persistence.clone(),
    );

    let now = Utc::now();
    let jwt = sign_test_jwt(
        TEST_RSA_DER_B64_1,
        TEST_RSA_KID_1,
        TEST_ISSUER,
        TEST_APP_ID,
        (now + ChronoDuration::minutes(10)).timestamp(),
        (now - ChronoDuration::minutes(1)).timestamp(),
        None,
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {jwt}")).unwrap(),
    );

    let make_invoke = |event_id: &str, oid: &str, action: &str, note: Option<&str>| {
        serde_json::to_vec(&json!({
            "type": "invoke",
            "name": "adaptiveCard/action",
            "id": event_id,
            "replyToId": card_activity_id,
            "serviceUrl": base_url,
            "conversation": { "id": conv_id },
            "from": { "id": format!("29:{oid}"), "aadObjectId": oid },
            "channelData": { "tenant": { "id": tenant_id }, "channel": { "id": conv_id } },
            "value": {
                "action": {
                    "type": "Action.Execute",
                    "verb": action,
                    "data": {
                        "prompt_id": prompt_id.as_uuid(),
                        "action_id": action,
                        "choice": action,
                        "openbot_note": note,
                    }
                }
            }
        }))
        .unwrap()
    };

    let (_itx, irx) = broadcast::channel(1);

    // 3. Unlinked AAD user click is denied — decision remains open and card is NOT updated.
    let resp = guard
        .admit_at(
            &verifier,
            &headers,
            Body::from(make_invoke("inv-unlinked", unlinked_oid, "accept", None)),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    // Finding 01 #12: Universal Actions read an invoke response, not an empty body.
    let invoke_body = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let invoke_ack: Value = serde_json::from_slice(&invoke_body).expect("invoke response JSON");
    assert_eq!(invoke_ack["statusCode"], 200);
    assert_eq!(
        invoke_ack["type"],
        "application/vnd.microsoft.activity.message"
    );
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let choice_after_unlinked: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(choice_after_unlinked.is_none());
    assert!(mock.updated_activities.lock().await.is_empty());

    // 4. Linked reviewer click settles `decision.human` and updates the card in place via PUT.
    let resp = guard
        .admit_at(
            &verifier,
            &headers,
            Body::from(make_invoke(
                "inv-reviewer-approve",
                reviewer_oid,
                "accept",
                Some("Ship it!"),
            )),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let updated = mock.updated_activities.lock().await.clone();
    assert_eq!(
        updated.len(),
        1,
        "expected PUT in-place Adaptive Card update"
    );
    assert_eq!(updated[0]["id"], card_activity_id);
    assert_eq!(updated[0]["attachments"][0]["content"]["version"], "1.5");
    assert_eq!(
        updated[0]["attachments"][0]["content"]["actions"]
            .as_array()
            .unwrap()
            .len(),
        0,
        "settled card must remove all interactive buttons"
    );

    // 5. Second click (`revise`) after settlement is rejected without creating another update.
    let resp = guard
        .admit_at(
            &verifier,
            &headers,
            Body::from(make_invoke(
                "inv-second-click",
                reviewer_oid,
                "revise",
                None,
            )),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    while inbound_worker.drain_once(irx.resubscribe()).await.unwrap() > 0 {}
    while delivery_worker.drain_once(&mut drx).await.unwrap() > 0 {}

    let updated_after_second = mock.updated_activities.lock().await.clone();
    assert_eq!(
        updated_after_second.len(),
        1,
        "second click must not trigger another card update"
    );

    let (dec_choice, dec_submitted_at): (Option<String>, Option<chrono::DateTime<Utc>>) =
        sqlx::query_as(
            "SELECT choice, submitted_at FROM workflow_decisions WHERE company_id = $1 AND id = $2",
        )
        .bind(company_id)
        .bind(pending.decision.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(dec_choice.as_deref(), Some("accept"));
    assert!(dec_submitted_at.is_some());

    let outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM interactive_callback_audits WHERE company_id = $1 AND prompt_id = $2 ORDER BY created_at ASC",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        outcomes,
        vec!["unlinked_actor", "settled", "already_settled"]
    );

    let prompt_rows = persistence
        .list_prompt_deliveries(company_id, prompt_id)
        .await
        .unwrap();
    assert_eq!(
        prompt_rows[0].status,
        InteractivePromptDeliveryStatus::Updated
    );

    server.abort();
}

#[tokio::test]
async fn teams_egress_single_flight_token_refresh_under_concurrency_429_and_outcome_unknown_reconciliation()
 {
    let Some(db) = own_database().await else {
        return;
    };
    let persistence = test_persistence(db.pool.clone());
    let mock = MockTeamsState::new();
    // Introduce 40ms latency on token endpoint so concurrent callers genuinely contend on refresh.
    mock.token_delay_ms.store(40, Ordering::SeqCst);
    let (base_url, server) = start_mock_teams_server(mock.clone()).await;
    let config = test_teams_config(&base_url);
    let http = test_chat_http_for(&base_url);
    let service = build_teams_service(persistence.clone(), config.clone(), http.clone());

    let (company_id, admin_id) = setup_company(&persistence, "teamseg").await;
    let desk = create_channel(
        &persistence,
        company_id,
        ChannelWrite {
            name: "Egress Desk".into(),
            slug: "egress-desk".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk");

    let tenant_id = "44444444-aaaa-bbbb-cccc-555555555555";
    let installation = service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: tenant_id.into(),
            app_id: TEST_APP_ID.into(),
            client_secret: SecretString::from("bot-secret-egress".to_string()),
            service_url: base_url.clone(),
            display_name: "Egress Tenant".into(),
            bot_name: None,
            granted_scopes: vec![],
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("connect tenant");

    let conv_id = "19:egress@thread.tacv2";
    let binding = service
        .bind_conversation(TeamsBindingRequest {
            company_id,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk.id),
            conversation_id: conv_id.into(),
            team_id: Some("team-egress".into()),
            service_url: None,
            display_label: "Egress".into(),
            conversation_kind: ExternalConversationKind::StandardChannel,
            observed_member_count: 2,
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: admin_id,
            actor: CreationProvenance::user(admin_id),
        })
        .await
        .expect("bind egress channel");

    // 1. Single-flight token refresh under 8 concurrent callers: token endpoint called ONCE!
    let shared_client = TeamsBotConnectorClient::new(http, config.clone());
    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    // Connecting already proved the credentials with one token request (finding 01 #3).
    let tokens_before = mock.token_calls.load(Ordering::SeqCst);
    for i in 0..8 {
        let client = shared_client.clone();
        let b = barrier.clone();
        let inst_id = installation.id;
        let base = base_url.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            let token = client
                .acquire_token(
                    inst_id,
                    tenant_id,
                    TEST_APP_ID,
                    &SecretString::from("bot-secret-egress".to_string()),
                )
                .await
                .expect("acquire token");
            client
                .post_activity(
                    &base,
                    conv_id,
                    &token,
                    &json!({ "type": "message", "text": format!("concurrent-{i}") }),
                )
                .await
                .expect("post concurrent activity")
        }));
    }
    for handle in handles {
        handle.await.expect("join concurrent task");
    }
    assert_eq!(
        mock.token_calls.load(Ordering::SeqCst) - tokens_before,
        1,
        "8 concurrent deliveries must coalesce into exactly 1 OAuth token request"
    );
    assert_eq!(mock.posted_activities.lock().await.len(), 8);

    // Clear mock activities before testing 429 + outcome_unknown reconciliation via DeliveryWorker.
    mock.posted_activities.lock().await.clear();
    mock.post_calls.store(0, Ordering::SeqCst);

    let author_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(admin_id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let msg_id = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Egress Test', 'hello teams', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(msg_id)
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![0u8; 32])
    .execute(&db.pool)
    .await
    .unwrap();

    let renderer = Arc::new(TeamsRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(renderer.clone())
            .expect("register teams renderer"),
    );
    let composer = DeliveryComposer::new(renderers, persistence.clone());
    let engine = Arc::new(ChatDeliveryEngine::new(
        TeamsEgressClient::new(
            shared_client.clone(),
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
        ),
        Arc::new(ChatRateLimiter::default()),
    ));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(renderer.clone(), engine.clone())
            .expect("register teams transport"),
    );

    // 2. `429 Retry-After` schedules retry without losing the message.
    let c429 = CanonicalContent::parse("Rate limited", "Please retry after 429").unwrap();
    let d429 = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: CanonicalMessageId::new(msg_id),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("teams-429:{}", Uuid::new_v4()),
            content: &c429,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::MicrosoftTeams,
                installation_id: installation.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse(conv_id).unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .expect("compose 429 delivery");

    let mut tx = db.pool.begin().await.unwrap();
    insert_delivery_on(&mut tx, &d429.delivery).await.unwrap();
    tx.commit().await.unwrap();

    mock.fail_next_post_429.store(true, Ordering::SeqCst);
    let worker = DeliveryWorker::new(persistence.clone(), registry.clone());
    let (_tx, mut rx) = broadcast::channel(1);
    assert_eq!(worker.drain_once(&mut rx).await.unwrap(), 1);

    let (status_after_429, available_at): (String, chrono::DateTime<Utc>) =
        sqlx::query_as("SELECT status, available_at FROM message_deliveries WHERE id = $1")
            .bind(d429.delivery.id.as_uuid())
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(status_after_429, DeliveryStatus::Retryable.as_str());
    assert!(
        available_at > Utc::now(),
        "429 Retry-After must schedule a future retry attempt"
    );

    // 3. `outcome_unknown` reconciliation: use a fresh rate limiter (outside step 2's 429 cooldown
    //    window) so the 503-after-record send actually executes, enters `outcome_unknown`, and
    //    reconciles via `channelData.openbotReconcile` WITHOUT posting a duplicate!
    let fresh_engine = Arc::new(ChatDeliveryEngine::new(
        TeamsEgressClient::new(
            shared_client,
            persistence.clone(),
            persistence.clone(),
            persistence.clone(),
        ),
        Arc::new(ChatRateLimiter::default()),
    ));
    let fresh_registry = Arc::new(
        TransportRegistry::new()
            .register(renderer, fresh_engine.clone())
            .expect("register fresh teams transport"),
    );
    let fresh_worker = DeliveryWorker::new(persistence.clone(), fresh_registry);

    let msg_id_2 = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Ambiguous', 'reconcile me', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(msg_id_2)
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![1u8; 32])
    .execute(&db.pool)
    .await
    .unwrap();

    let c_unknown = CanonicalContent::parse("Ambiguous", "Reconcile without duplicating").unwrap();
    let d_unknown = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: CanonicalMessageId::new(msg_id_2),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("teams-ambig:{}", Uuid::new_v4()),
            content: &c_unknown,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::MicrosoftTeams,
                installation_id: installation.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse(conv_id).unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .expect("compose ambiguous delivery");

    let mut tx = db.pool.begin().await.unwrap();
    insert_delivery_on(&mut tx, &d_unknown.delivery)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    mock.posted_activities.lock().await.clear();
    mock.post_calls.store(0, Ordering::SeqCst);
    mock.fail_next_post_503_after_record
        .store(true, Ordering::SeqCst);
    assert_eq!(fresh_worker.drain_once(&mut rx).await.unwrap(), 1);

    let status_unknown: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(d_unknown.delivery.id.as_uuid())
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(status_unknown, DeliveryStatus::OutcomeUnknown.as_str());
    assert_eq!(mock.post_calls.load(Ordering::SeqCst), 1);

    let part_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM message_delivery_parts WHERE delivery_id = $1 AND part_index = 0",
    )
    .bind(d_unknown.delivery.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let stored_part = crate::transport::StoredPart {
        id: crate::entities::transport::DeliveryPartId::new(part_id),
        status: crate::entities::transport::DeliveryPartStatus::OutcomeUnknown,
        attempt_count: 1,
        provider_message_key: None,
        request_started_at: Some(Utc::now()),
        rendered: d_unknown.delivery.parts[0].clone(),
    };
    let delivery_record = crate::transport::DeliveryRecord {
        id: d_unknown.delivery.id,
        company_id,
        attribution: Some(crate::transport::DeliveryAttribution {
            target: AddressTarget::Desk(desk.id),
            message_id: CanonicalMessageId::new(msg_id_2),
            source_binding_id: binding.id,
            destination_binding_id: binding.id,
        }),
        binding_notification: None,
        external_destination: None,
        correlation_id: d_unknown.delivery.correlation_id,
        transport: TransportKind::MicrosoftTeams,
        purpose: DeliveryPurpose::WorkflowReply,
        idempotency_key: d_unknown.delivery.idempotency_key.clone(),
        attempt_count: 1,
        max_attempts: 5,
        cancellation: None,
    };

    let settlement = fresh_engine
        .reconcile_unknown_part(
            persistence.as_ref(),
            &delivery_record,
            &stored_part,
            crate::transport::chat_kit::ReconcileAuthority::ProviderStatement,
        )
        .await
        .expect("reconcile outcome_unknown");
    assert_eq!(settlement, ChatReconcileSettlement::Delivered);
    assert_eq!(
        mock.post_calls.load(Ordering::SeqCst),
        1,
        "reconciliation must confirm existing activity without posting a duplicate"
    );

    let status_final: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(d_unknown.delivery.id.as_uuid())
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(status_final, DeliveryStatus::Delivered.as_str());

    // 4. HTTP `401` on cached token refreshes once and succeeds without dead-lettering (WM-P03-B1-R1-F3).
    let msg_id_3 = Uuid::now_v7();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, '401 Refresh', 'recover after 401', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(msg_id_3)
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![2u8; 32])
    .execute(&db.pool)
    .await
    .unwrap();

    let c401 = CanonicalContent::parse("Token refresh", "Recover after 401").unwrap();
    let d401 = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: CanonicalMessageId::new(msg_id_3),
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("teams-401:{}", Uuid::new_v4()),
            content: &c401,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::MicrosoftTeams,
                installation_id: installation.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse(conv_id).unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .expect("compose 401 delivery");

    let mut tx = db.pool.begin().await.unwrap();
    insert_delivery_on(&mut tx, &d401.delivery).await.unwrap();
    tx.commit().await.unwrap();

    let tokens_before_401 = mock.token_calls.load(Ordering::SeqCst);
    mock.post_calls.store(0, Ordering::SeqCst);
    mock.fail_next_post_401.store(true, Ordering::SeqCst);
    assert_eq!(fresh_worker.drain_once(&mut rx).await.unwrap(), 1);

    let status_after_401: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(d401.delivery.id.as_uuid())
            .fetch_one(&db.pool)
            .await
            .unwrap();
    assert_eq!(
        status_after_401,
        DeliveryStatus::Delivered.as_str(),
        "401 on stale cached token must refresh once and deliver instead of dead-lettering"
    );
    assert_eq!(
        mock.token_calls.load(Ordering::SeqCst),
        tokens_before_401 + 1
    );
    assert_eq!(mock.post_calls.load(Ordering::SeqCst), 2);

    server.abort();
}
