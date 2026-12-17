//! Database-backed verification for Phase p02 Slack Adapter & Interactive Approvals (WM-P02-B1).

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use crate::adapters::persistence::test_support::{chat_identity_on, link_chat_account};
use crate::application::ports::participant::LinkCodeRedemption;
use crate::application::transport::chat_kit::identity_link::issue_identity_link_code;
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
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
            slack::{SlackWebhookEndpoint, SlackWebhookVerifier},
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
            slack::{
                SlackApiClient, SlackAppConfig, SlackBindingRequest, SlackConversationInfo,
                SlackEgressClient, SlackInboundDecoder, SlackInstallationService,
                SlackOAuthStateCodec, SlackRenderer,
            },
        },
    },
    app_error::AppError,
    application::{
        ports::{
            channel::{ChannelPersistence, ChannelWrite, RoomCreate},
            integration::ChannelBindingPersistence,
            participant::ParticipantIdentityLinker,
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
                ChatDeliveryEngine, ChatRateLimiter, InteractiveCallbackRouter,
                InteractivePromptDeliveryStore, NewInteractivePromptDelivery,
            },
        },
        use_cases::{
            agent::{AgentPersistence, AgentWrite},
            company::{CompanyPersistence, CompanyWrite},
            integration::{CredentialScope, InstallationCredentialStore},
            thread::{InboundIngestPorts, ThreadStores, ThreadUseCases},
            user::UserPersistence,
        },
        workflow::{WorkflowActor, http::HttpOrigin},
    },
    entities::{
        address::AddressTarget,
        channel::ChannelKind,
        creation::CreationProvenance,
        message::CanonicalMessageId,
        participant::{IdentityProvenance, IdentityStatus, PrincipalKind},
        transport::{
            BindingAccessPolicy, BindingDeliveryPolicy, BindingStatus, DeliveryPurpose,
            DeliveryStatus, ExternalEndpointKey, ExternalMessageKey, ExternalThreadKey,
            InstallationStatus, IntegrationCredentialKind, InteractiveAction,
            InteractiveActionStyle, InteractiveDecisionBinding, InteractivePrompt,
            InteractivePromptDeliveryStatus, InteractivePromptId, InteractivePromptKind,
            TransportKind,
        },
    },
};

#[derive(Clone)]
struct MockSlackState {
    team_id: String,
    team_name: String,
    bot_token: String,
    bot_user_id: String,
    channels: Arc<Mutex<std::collections::HashMap<String, SlackConversationInfo>>>,
    posted_messages: Arc<Mutex<Vec<Value>>>,
    updated_messages: Arc<Mutex<Vec<Value>>>,
    revoke_calls: Arc<AtomicUsize>,
    users_info_calls: Arc<AtomicUsize>,
    fail_next_post_with_502_after_recording: Arc<AtomicBool>,
    post_calls: Arc<AtomicUsize>,
    next_ts_seq: Arc<AtomicUsize>,
    /// Unrelated messages listed ahead of the posted ones, and the page size (0: one page).
    history_filler: Arc<AtomicUsize>,
    history_page_size: Arc<AtomicUsize>,
}

impl MockSlackState {
    fn new(team_id: &str) -> Self {
        Self {
            team_id: team_id.to_string(),
            team_name: format!("Workspace {team_id}"),
            bot_token: format!("xoxb-secret-token-{team_id}"),
            bot_user_id: "U_OPENBOT_BOT".to_string(),
            channels: Arc::new(Mutex::new(std::collections::HashMap::new())),
            posted_messages: Arc::new(Mutex::new(Vec::new())),
            updated_messages: Arc::new(Mutex::new(Vec::new())),
            revoke_calls: Arc::new(AtomicUsize::new(0)),
            users_info_calls: Arc::new(AtomicUsize::new(0)),
            fail_next_post_with_502_after_recording: Arc::new(AtomicBool::new(false)),
            post_calls: Arc::new(AtomicUsize::new(0)),
            next_ts_seq: Arc::new(AtomicUsize::new(1)),
            history_filler: Arc::new(AtomicUsize::new(0)),
            history_page_size: Arc::new(AtomicUsize::new(0)),
        }
    }

    async fn add_channel(&self, info: SlackConversationInfo) {
        self.channels.lock().await.insert(info.id.clone(), info);
    }
}

async fn start_mock_slack(
    state: MockSlackState,
) -> (String, HttpOrigin, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let origin_str = format!("http://127.0.0.1:{}", addr.port());
    let origin = HttpOrigin::parse(&origin_str).unwrap();

    let app = Router::new()
        .route("/api/oauth.v2.access", post(mock_oauth_v2_access))
        .route("/api/auth.revoke", post(mock_auth_revoke))
        .route("/api/conversations.info", get(mock_conversations_info))
        .route("/api/users.info", get(mock_users_info))
        .route("/api/chat.postMessage", post(mock_chat_post_message))
        .route("/api/chat.update", post(mock_chat_update))
        .route(
            "/api/conversations.replies",
            get(mock_conversations_replies),
        )
        .route(
            "/api/conversations.history",
            get(mock_conversations_replies),
        )
        .with_state(state);

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (origin_str, origin, handle)
}

async fn mock_oauth_v2_access(State(state): State<MockSlackState>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "access_token": state.bot_token,
        "bot_user_id": state.bot_user_id,
        "app_id": "A_OPENBOT_TEST",
        "scope": "chat:write,groups:read,groups:history,im:read,im:history,users:read",
        "team": {
            "id": state.team_id,
            "name": state.team_name,
        }
    }))
}

async fn mock_auth_revoke(State(state): State<MockSlackState>) -> impl IntoResponse {
    state.revoke_calls.fetch_add(1, Ordering::SeqCst);
    Json(json!({ "ok": true, "revoked": true }))
}

async fn mock_conversations_info(
    State(state): State<MockSlackState>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    let channel_id = params.get("channel").cloned().unwrap_or_default();
    let map = state.channels.lock().await;
    if let Some(info) = map.get(&channel_id) {
        Json(json!({ "ok": true, "channel": info }))
    } else {
        Json(json!({ "ok": false, "error": "channel_not_found" }))
    }
}

async fn mock_users_info(
    State(state): State<MockSlackState>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    state.users_info_calls.fetch_add(1, Ordering::SeqCst);
    let uid = params.get("user").cloned().unwrap_or_default();
    Json(json!({
        "ok": true,
        "user": {
            "id": uid,
            "name": "alice",
            "profile": {
                "display_name": "Alice Slack",
                "email": "alice-slack-claim@example.test"
            }
        }
    }))
}

async fn mock_chat_post_message(
    State(state): State<MockSlackState>,
    Json(mut body): Json<Value>,
) -> axum::response::Response {
    state.post_calls.fetch_add(1, Ordering::SeqCst);
    let seq = state.next_ts_seq.fetch_add(1, Ordering::SeqCst);
    let ts = format!("1700000100.{seq:06}");
    body["ts"] = json!(ts);
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("C_UNKNOWN")
        .to_string();
    state.posted_messages.lock().await.push(body);

    if state
        .fail_next_post_with_502_after_recording
        .swap(false, Ordering::SeqCst)
    {
        return (StatusCode::BAD_GATEWAY, "upstream gateway timeout").into_response();
    }

    (
        StatusCode::OK,
        Json(json!({
            "ok": true,
            "channel": channel,
            "ts": ts
        })),
    )
        .into_response()
}

async fn mock_chat_update(
    State(state): State<MockSlackState>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("C_UNKNOWN")
        .to_string();
    let ts = body
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or("1700000100.000001")
        .to_string();
    state.updated_messages.lock().await.push(body);
    Json(json!({
        "ok": true,
        "channel": channel,
        "ts": ts
    }))
}

async fn mock_conversations_replies(
    State(state): State<MockSlackState>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> impl IntoResponse {
    let channel = params.get("channel").cloned().unwrap_or_default();
    let posted = state.posted_messages.lock().await;
    let filler = state.history_filler.load(Ordering::SeqCst);
    let messages: Vec<Value> = (0..filler)
        .map(|n| json!({ "ts": format!("1600000000.{n:06}"), "text": "unrelated" }))
        .chain(
            posted
                .iter()
                .filter(|m| m.get("channel").and_then(Value::as_str) == Some(channel.as_str()))
                .cloned(),
        )
        .collect();
    let page_size = state.history_page_size.load(Ordering::SeqCst);
    if page_size == 0 {
        return Json(json!({ "ok": true, "messages": messages }));
    }
    let offset: usize = params
        .get("cursor")
        .and_then(|cursor| cursor.parse().ok())
        .unwrap_or(0);
    let end = (offset + page_size).min(messages.len());
    let page = messages[offset.min(end)..end].to_vec();
    let more = end < messages.len();
    Json(json!({
        "ok": true,
        "messages": page,
        "has_more": more,
        "response_metadata": { "next_cursor": if more { end.to_string() } else { String::new() } }
    }))
}

fn slack_config(origin: HttpOrigin, signing_secret: &str) -> Arc<SlackAppConfig> {
    Arc::new(SlackAppConfig {
        client_id: Some("slack-client-id-test".into()),
        client_secret: Some(SecretString::from("slack-client-secret-test".to_string())),
        signing_secret: Some(SecretString::from(signing_secret.to_string())),
        api_origin: origin,
        oauth_authorize_url: "https://slack.com/oauth/v2/authorize".into(),
        redirect_uri: Some("https://app.example.test/api/integrations/slack/oauth/callback".into()),
        webhook_max_age_secs: 300,
        bot_scopes: vec!["chat:write".into(), "groups:read".into()],
    })
}

fn slack_service(
    p: &Arc<PostgresPersistence>,
    origin_str: &str,
    origin: HttpOrigin,
    signing_secret: &str,
) -> (
    SlackInstallationService,
    SlackApiClient,
    Arc<SlackAppConfig>,
    SlackOAuthStateCodec,
) {
    let config = slack_config(origin.clone(), signing_secret);
    let http = ChatHttpClient::new(HttpDestinationPolicy::new([origin_str.to_string()]).unwrap());
    let api = SlackApiClient::new(http, origin);
    let codec = SlackOAuthStateCodec::new("0123456789abcdef0123456789abcdef");
    let service = SlackInstallationService::new(
        config.clone(),
        api.clone(),
        codec.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
    );
    (service, api, config, codec)
}

fn signed_slack_headers(secret: &str, timestamp: i64, body: &[u8]) -> HeaderMap {
    let mut base = Vec::new();
    base.extend_from_slice(format!("v0:{timestamp}:").as_bytes());
    base.extend_from_slice(body);
    let sig = compute_hmac_sha256_hex(secret.as_bytes(), &base);
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-slack-signature",
        HeaderValue::from_str(&format!("v0={sig}")).unwrap(),
    );
    headers.insert(
        "x-slack-request-timestamp",
        HeaderValue::from_str(&timestamp.to_string()).unwrap(),
    );
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers
}

fn thread_use_cases(p: &Arc<PostgresPersistence>) -> Arc<ThreadUseCases> {
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(SlackRenderer::new()))
            .unwrap(),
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

fn test_persistence(pool: sqlx::PgPool) -> Arc<PostgresPersistence> {
    Arc::new(PostgresPersistence::with_credential_cipher(
        pool,
        CredentialCipher::for_test(),
    ))
}

#[tokio::test]
async fn slack_installation_oauth_encrypts_tokens_isolates_companies_and_disconnect_preserves_threads()
 {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_a, owner_a) = setup_company(&p, "slacka").await;
    let (company_b, owner_b) = setup_company(&p, "slackb").await;
    let desk_a = create_channel(
        &p,
        company_a,
        ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let mock = MockSlackState::new("T_ACME_01");
    mock.add_channel(SlackConversationInfo {
        id: "C_PRIV_01".into(),
        name: "ops-private".into(),
        is_private: true,
        is_im: false,
        is_mpim: false,
        is_shared: false,
        is_ext_shared: false,
        is_org_shared: false,
        is_archived: false,
        num_members: 4,
    })
    .await;
    let (origin_str, origin, server) = start_mock_slack(mock.clone()).await;
    let (service, _, _, _) = slack_service(&p, &origin_str, origin, "signing-secret-acme");

    let now = Utc::now();
    let (auth_url, state_token) = service.begin_install(company_a, owner_a, now).await_or_ok();
    assert!(auth_url.contains("client_id=slack-client-id-test"));
    assert!(auth_url.contains("state="));

    // Wrong acting user or expired state must be refused.
    assert!(matches!(
        service
            .complete_install("code-1", &state_token, owner_b, now)
            .await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        service
            .complete_install(
                "code-1",
                &state_token,
                owner_a,
                now + ChronoDuration::seconds(601)
            )
            .await,
        Err(AppError::Forbidden(_))
    ));

    // Complete install for Company A.
    let installation = service
        .complete_install("code-1", &state_token, owner_a, now)
        .await
        .unwrap();
    assert_eq!(installation.company_id, company_a);
    assert_eq!(installation.external_tenant_key.as_str(), "T_ACME_01");
    assert_eq!(
        installation
            .metadata
            .get("bot_user_id")
            .and_then(Value::as_str),
        Some("U_OPENBOT_BOT")
    );

    // Verify encrypted envelope on disk (not plaintext) and round-trip decryption.
    let raw_envelope: String = sqlx::query_scalar(
        "SELECT envelope FROM integration_credentials WHERE company_id = $1 AND installation_id = $2 AND credential_kind = 'bot_access_token'",
    )
    .bind(company_a)
    .bind(installation.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(raw_envelope.starts_with("enc:v2:"));
    assert!(!raw_envelope.contains("xoxb-secret-token-T_ACME_01"));

    // Cross-company isolation: Company B attempting to install the same Slack team_id fails with Conflict.
    let (_, state_b) = service.begin_install(company_b, owner_b, now).unwrap();
    assert!(matches!(
        service
            .complete_install("code-2", &state_b, owner_b, now)
            .await,
        Err(AppError::Conflict(_))
    ));

    // Link a private Slack channel and create a canonical thread on desk_a.
    let binding = service
        .link_conversation(SlackBindingRequest {
            company_id: company_a,
            installation_id: installation.id,
            target: AddressTarget::Desk(desk_a.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_PRIV_01".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_a,
            actor: CreationProvenance::user(owner_a),
        })
        .await
        .unwrap();

    let thread_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'Preserve me')",
    )
    .bind(thread_id)
    .bind(company_a)
    .bind(desk_a.id)
    .execute(p.pool())
    .await
    .unwrap();

    // Clean disconnect: disables bindings, calls auth.revoke, deletes credentials, revokes installation,
    // and leaves canonical threads intact.
    let revoked = service
        .disconnect_installation(
            company_a,
            installation.id,
            CreationProvenance::user(owner_a),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status, InstallationStatus::Revoked);
    assert_eq!(mock.revoke_calls.load(Ordering::SeqCst), 1);

    let reloaded_binding = p.get_binding(company_a, binding.id).await.unwrap().unwrap();
    assert_eq!(reloaded_binding.status, BindingStatus::Disabled);

    let token_after = p
        .read_credential(&CredentialScope {
            company_id: company_a,
            installation_id: installation.id,
            transport: TransportKind::Slack,
            kind: IntegrationCredentialKind::BotAccessToken,
        })
        .await
        .unwrap();
    assert!(token_after.is_none());

    let thread_still_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM threads WHERE id = $1)")
            .bind(thread_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert!(
        thread_still_exists,
        "disconnect must never delete canonical threads"
    );

    server.abort();
}

trait SyncResultExt<T, E> {
    fn await_or_ok(self) -> T;
}

impl<T, E: std::fmt::Debug> SyncResultExt<T, E> for Result<T, E> {
    fn await_or_ok(self) -> T {
        self.unwrap()
    }
}

#[tokio::test]
async fn slack_binding_refuses_shared_archived_public_unconfirmed_and_records_consent() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slackbind").await;
    let members_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Private Desk".into(),
            slug: "private-desk".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let public_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Public Desk".into(),
            slug: "public-desk".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let mock = MockSlackState::new("T_BIND_01");
    for ch in [
        SlackConversationInfo {
            id: "C_ARCHIVED".into(),
            name: "old".into(),
            is_private: true,
            is_im: false,
            is_mpim: false,
            is_shared: false,
            is_ext_shared: false,
            is_org_shared: false,
            is_archived: true,
            num_members: 2,
        },
        SlackConversationInfo {
            id: "C_EXT_SHARED".into(),
            name: "partner-connect".into(),
            is_private: true,
            is_im: false,
            is_mpim: false,
            is_shared: true,
            is_ext_shared: true,
            is_org_shared: false,
            is_archived: false,
            num_members: 12,
        },
        SlackConversationInfo {
            id: "C_PUBLIC".into(),
            name: "general".into(),
            is_private: false,
            is_im: false,
            is_mpim: false,
            is_shared: false,
            is_ext_shared: false,
            is_org_shared: false,
            is_archived: false,
            num_members: 40,
        },
        SlackConversationInfo {
            id: "C_PRIVATE_OK".into(),
            name: "team-ops".into(),
            is_private: true,
            is_im: false,
            is_mpim: false,
            is_shared: false,
            is_ext_shared: false,
            is_org_shared: false,
            is_archived: false,
            num_members: 7,
        },
    ] {
        mock.add_channel(ch).await;
    }

    let (origin_str, origin, server) = start_mock_slack(mock).await;
    let (service, _, _, _) = slack_service(&p, &origin_str, origin, "bind-secret");
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();

    let make_req =
        |channel_id: &str, desk_id: Uuid, is_public_desk: bool, opt_in: bool, consent: bool| {
            SlackBindingRequest {
                company_id,
                installation_id: inst.id,
                target: AddressTarget::Desk(desk_id),
                target_is_public_desk: is_public_desk,
                caller_is_company_admin: true,
                explicit_public_opt_in: opt_in,
                slack_channel_id: channel_id.into(),
                access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
                delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
                consent_confirmed: consent,
                granted_by_user_id: owner_id,
                actor: CreationProvenance::user(owner_id),
            }
        };

    // Archived, Slack Connect, Public (without opt-in), and unconfirmed Private must ALL fail.
    assert!(matches!(
        service
            .link_conversation(make_req("C_ARCHIVED", members_desk.id, false, false, true))
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        service
            .link_conversation(make_req(
                "C_EXT_SHARED",
                members_desk.id,
                false,
                false,
                true
            ))
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        service
            .link_conversation(make_req("C_PUBLIC", members_desk.id, false, false, true))
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        service
            .link_conversation(make_req(
                "C_PRIVATE_OK",
                members_desk.id,
                false,
                false,
                false
            ))
            .await,
        Err(AppError::BadRequest(_))
    ));

    // Private channel with explicit manager consent succeeds and persists consent fields + audit.
    let priv_binding = service
        .link_conversation(make_req(
            "C_PRIVATE_OK",
            members_desk.id,
            false,
            false,
            true,
        ))
        .await
        .unwrap();
    let grant = priv_binding
        .access_grant
        .as_ref()
        .expect("access grant recorded");
    assert_eq!(grant.granted_by_user_id, owner_id);
    assert_eq!(grant.observed_member_count, 7);
    let audits = p
        .list_binding_audit_events(company_id, priv_binding.id, 10)
        .await
        .unwrap();
    assert_eq!(audits.len(), 1);

    // Public channel succeeds ONLY when an admin explicitly opts a `@public` desk in.
    let pub_binding = service
        .link_conversation(make_req("C_PUBLIC", public_desk.id, true, true, true))
        .await
        .unwrap();
    assert_eq!(pub_binding.external_endpoint_key.as_str(), "C_PUBLIC");

    server.abort();
}

#[tokio::test]
async fn slack_binding_identity_linking_and_profile_claim_never_auto_merges() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slackid").await;
    let owner_email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(owner_id)
        .fetch_one(p.pool())
        .await
        .unwrap();

    let mock = MockSlackState::new("T_ID_01");
    let (origin_str, origin, server) = start_mock_slack(mock.clone()).await;
    let (service, _, _, _) = slack_service(&p, &origin_str, origin, "id-secret");
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();

    // Cross-company non-member must be rejected BEFORE installation lookup or `users.info` API
    // calls using the victim company's bot token (WM-P02-B1-R1-F1).
    let (_other_company, foreign_user) = setup_company(&p, "slackforeign").await;
    let calls_before = mock.users_info_calls.load(Ordering::SeqCst);
    assert!(matches!(
        link_chat_account(p.as_ref(), company_id, foreign_user, inst.id, "U_PROBE_1").await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        link_chat_account(
            p.as_ref(),
            company_id,
            foreign_user,
            crate::entities::transport::InstallationId::random(),
            "U_PROBE_2"
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    assert_eq!(
        mock.users_info_calls.load(Ordering::SeqCst),
        calls_before,
        "a non-member link attempt must never decrypt victim credentials or call Slack users.info"
    );

    // Profile email matching the owner's email must NEVER auto-link into the owner's person principal.
    let claim = service
        .record_slack_profile_claim(
            company_id,
            "T_ID_01",
            "U_CLAIM_ONLY",
            Some("Owner Doppelganger"),
            Some(&owner_email),
        )
        .await
        .unwrap();
    assert_eq!(claim.principal.kind, PrincipalKind::External);
    assert_eq!(claim.identity.status, IdentityStatus::Observed);
    assert_eq!(
        claim.identity.provenance,
        IdentityProvenance::ProviderProfileClaim
    );

    // Explicit member linking attaches the Slack user ID to the owner's verified person principal.
    link_chat_account(p.as_ref(), company_id, owner_id, inst.id, "U_OWNER_01")
        .await
        .unwrap();
    let listed = p
        .list_verified_identities_for_user(company_id, owner_id)
        .await
        .unwrap();
    let linked = listed
        .iter()
        .find(|id| id.transport == TransportKind::Slack && id.subject.as_str() == "U_OWNER_01")
        .expect("linked Slack identity");
    assert_eq!(linked.status, IdentityStatus::Verified);
    assert_eq!(linked.provenance, IdentityProvenance::Account);

    // Another company member cannot steal an already-verified Slack user ID.
    let other_user = p
        .create_user("second_member", "second_member@example.test", "hash")
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        p.pool(),
        crate::domain::workflow::CompanyId::new(company_id),
        other_user.id,
        crate::entities::company_member::CompanyAccessRole::Member,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    assert!(matches!(
        link_chat_account(p.as_ref(), company_id, other_user.id, inst.id, "U_OWNER_01").await,
        Err(AppError::Conflict(_))
    ));

    server.abort();
}

#[tokio::test]
async fn slack_ingress_webhook_guard_rejects_bad_sig_stale_timestamp_and_answers_challenge() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slackwh").await;
    let mock = MockSlackState::new("T_WH_01");
    let (origin_str, origin, server) = start_mock_slack(mock).await;
    let signing_secret = "wh-signing-secret-123";
    let (service, _, config, _) = slack_service(&p, &origin_str, origin, signing_secret);
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let _inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();

    let verifier = SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, config, p.clone());
    let monitor = Arc::new(InMemoryMonitor::new());
    let guard = WebhookAdmissionGuard::new(p.clone(), InboundEventWakeups::new(), monitor);

    let event_body = serde_json::to_vec(&json!({
        "type": "event_callback",
        "team_id": "T_WH_01",
        "event_id": "Ev_TEST_001",
        "event": {
            "type": "message",
            "user": "U_ALICE",
            "channel": "C_PRIV",
            "text": "hello",
            "ts": "1700000001.000100"
        }
    }))
    .unwrap();

    // 1. Bad signature rejected with 401 before inbox write — even when body is malformed JSON
    //    (WM-P02-B1-R1-F2: no 400 parse oracle or DB lookup before HMAC verification).
    let bad_headers = signed_slack_headers("wrong-secret", now.timestamp(), &event_body);
    let resp = guard
        .admit_at(&verifier, &bad_headers, Body::from(event_body.clone()), now)
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let malformed_body = b"not-valid-json{{{";
    let malformed_headers = signed_slack_headers("wrong-secret", now.timestamp(), malformed_body);
    let malformed_resp = guard
        .admit_at(
            &verifier,
            &malformed_headers,
            Body::from(malformed_body.as_slice()),
            now,
        )
        .await;
    assert_eq!(
        malformed_resp.status(),
        StatusCode::UNAUTHORIZED,
        "invalid signature on malformed body must return 401 before JSON parsing"
    );

    // 2. Stale timestamp (> 5 min) rejected with 401 before inbox write.
    let stale_ts = now.timestamp() - 301;
    let stale_headers = signed_slack_headers(signing_secret, stale_ts, &event_body);
    let resp = guard
        .admit_at(
            &verifier,
            &stale_headers,
            Body::from(event_body.clone()),
            now,
        )
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 3. Valid `url_verification` challenge answers 200 with challenge JSON and writes ZERO inbox rows.
    let challenge_body = serde_json::to_vec(&json!({
        "type": "url_verification",
        "challenge": "challenge-xyz-999"
    }))
    .unwrap();
    let ch_headers = signed_slack_headers(signing_secret, now.timestamp(), &challenge_body);
    let resp = guard
        .admit_at(&verifier, &ch_headers, Body::from(challenge_body), now)
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(resp.into_body(), 4096).await.unwrap();
    let parsed: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(parsed["challenge"], "challenge-xyz-999");

    let count_before: i64 = sqlx::query_scalar("SELECT count(*) FROM inbound_events")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(
        count_before, 0,
        "challenge and rejections must write zero inbox rows"
    );

    // 4. Valid event admitted atomically before 200 OK; duplicate replay deduplicates.
    let good_headers = signed_slack_headers(signing_secret, now.timestamp(), &event_body);
    let resp1 = guard
        .admit_at(
            &verifier,
            &good_headers,
            Body::from(event_body.clone()),
            now,
        )
        .await;
    assert_eq!(resp1.status(), StatusCode::OK);
    let resp2 = guard
        .admit_at(&verifier, &good_headers, Body::from(event_body), now)
        .await;
    assert_eq!(resp2.status(), StatusCode::OK);

    let count_after: i64 = sqlx::query_scalar("SELECT count(*) FROM inbound_events")
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(count_after, 1);

    server.abort();
}

#[tokio::test]
async fn slack_ingress_reply_before_root_self_echo_subtypes_room_mentions_and_agent_dm() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slacking").await;

    // Create a public desk, a Room with a roster agent, and an agent principal.
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let members_desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Finance Members".into(),
            slug: "finance-members".into(),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let agent = AgentPersistence::create(
        p.as_ref(),
        company_id,
        AgentWrite {
            name: "Helper Bot".into(),
            slug: "helper-bot".into(),
            system_prompt: Some("Help team".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let agent_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
            .bind(company_id)
            .bind(agent.id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    {
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query(
            "INSERT INTO addresses (company_id, slug, target_kind, principal_id, is_primary) \
             VALUES ($1, 'helper-bot', 'principal', $2, true)",
        )
        .bind(company_id)
        .bind(agent_principal)
        .execute(&mut *tx)
        .await
        .unwrap();
        crate::adapters::persistence::integration::email_binding::sync_principal_email_binding_on(
            &mut tx,
            company_id,
            crate::entities::transport::PrincipalId::new(agent_principal),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let owner_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(p.pool())
            .await
            .unwrap();

    // Create a Room with owner + agent on the roster.
    let root_dept: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(company_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let room_channel = ChannelPersistence::create_room(
        p.as_ref(),
        WorkflowActor::authenticated(owner_id).unwrap(),
        company_id,
        RoomCreate {
            settings: ChannelWrite {
                name: "War Room".into(),
                slug: "war-room".into(),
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
    .unwrap();
    assert_eq!(room_channel.kind, ChannelKind::Room);

    let mock = MockSlackState::new("T_ING_01");
    for (id, name) in [
        ("C_DESK_PRIV", "support-priv"),
        ("C_MEMBERS_DESK_PRIV", "finance-priv"),
        ("C_ROOM_PRIV", "war-room-priv"),
    ] {
        mock.add_channel(SlackConversationInfo {
            id: id.into(),
            name: name.into(),
            is_private: true,
            is_im: false,
            is_mpim: false,
            is_shared: false,
            is_ext_shared: false,
            is_org_shared: false,
            is_archived: false,
            num_members: 5,
        })
        .await;
    }
    let (origin_str, origin, server) = start_mock_slack(mock.clone()).await;
    let signing_secret = "ing-secret-123";
    let (service, api, config, _) = slack_service(&p, &origin_str, origin, signing_secret);
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();

    link_chat_account(p.as_ref(), company_id, owner_id, inst.id, "U_OWNER_ING")
        .await
        .unwrap();

    let desk_binding = service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_DESK_PRIV".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let _members_desk_binding = service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(members_desk.id),
            target_is_public_desk: false,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_MEMBERS_DESK_PRIV".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let _room_binding = service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(room_channel.id),
            target_is_public_desk: false,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_ROOM_PRIV".into(),
            access_policy: BindingAccessPolicy::TargetAcl,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let verifier = SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, config, p.clone());
    let monitor = Arc::new(InMemoryMonitor::new());
    let guard = WebhookAdmissionGuard::new(p.clone(), InboundEventWakeups::new(), monitor);
    let threads = thread_use_cases(&p);
    let decoder = Arc::new(SlackInboundDecoder::new(
        api.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        threads,
    ));
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(decoder)
            .unwrap(),
    );
    let worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        decoders,
        InboundEventWakeups::new(),
    ));

    let post_event = |payload: Value| {
        let guard = guard.clone();
        let verifier = &verifier;
        async move {
            let bytes = serde_json::to_vec(&payload).unwrap();
            let headers = signed_slack_headers(signing_secret, now.timestamp(), &bytes);
            let resp = guard
                .admit_at(verifier, &headers, Body::from(bytes), now)
                .await;
            assert_eq!(resp.status(), StatusCode::OK);
        }
    };

    // 1. Bot self-echo and disallowed subtype (`message_changed`).
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_BOT_ECHO",
        "event": {
            "type": "message",
            "bot_id": "B_SELF",
            "user": "U_OPENBOT_BOT",
            "channel": "C_DESK_PRIV",
            "text": "bot echo",
            "ts": "1700000010.000001"
        }
    }))
    .await;
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_EDIT",
        "event": {
            "type": "message",
            "subtype": "message_changed",
            "user": "U_OWNER_ING",
            "channel": "C_DESK_PRIV",
            "text": "edited",
            "ts": "1700000010.000002"
        }
    }))
    .await;

    // 2. Reply-before-root on desk_binding: reply arrives BEFORE root!
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_REPLY_FIRST",
        "event": {
            "type": "message",
            "user": "U_OWNER_ING",
            "channel": "C_DESK_PRIV",
            "text": "Reply arriving first",
            "ts": "1700000020.000200",
            "thread_ts": "1700000020.000100"
        }
    }))
    .await;
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_ROOT_SECOND",
        "event": {
            "type": "message",
            "user": "U_OWNER_ING",
            "channel": "C_DESK_PRIV",
            "text": "Root arriving second",
            "ts": "1700000020.000100"
        }
    }))
    .await;

    // 3. Room `@mention` routing: translates bot self-mention + `@helper-bot` into RoomAddressing.
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_ROOM_MENTION",
        "event": {
            "type": "message",
            "user": "U_OWNER_ING",
            "channel": "C_ROOM_PRIV",
            "text": "<@U_OPENBOT_BOT> @helper-bot please summarize the incident",
            "ts": "1700000030.000100"
        }
    }))
    .await;

    // 4. A linked member's DM to the app in a conversation no binding covers (fix-review 2.5):
    //    nothing could answer it there, so it admits no run and the member gets a hint.
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_DM_AGENT",
        "event": {
            "type": "message",
            "channel_type": "im",
            "user": "U_OWNER_ING",
            "channel": "D_OWNER_DM",
            "text": "@helper-bot check my invoice",
            "ts": "1700000040.000100"
        }
    }))
    .await;

    // 5. Organization-plan invariant (WM-P02-B1-R1-F3): `ConversationMembersReadAndParticipate`
    //    must NEVER override department-derived grants on a `ChannelAccessMode::Members` desk.
    //    An unlinked external Slack user is refused, while the authorized linked member succeeds.
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_MEMBERS_OUTSIDER",
        "event": {
            "type": "message",
            "user": "U_EXTERNAL_OUTSIDER",
            "channel": "C_MEMBERS_DESK_PRIV",
            "text": "Outsider trying to post into members-only desk",
            "ts": "1700000050.000100"
        }
    }))
    .await;
    post_event(json!({
        "type": "event_callback",
        "team_id": "T_ING_01",
        "event_id": "Ev_MEMBERS_OWNER",
        "event": {
            "type": "message",
            "user": "U_OWNER_ING",
            "channel": "C_MEMBERS_DESK_PRIV",
            "text": "Authorized member posting into members-only desk",
            "ts": "1700000051.000100"
        }
    }))
    .await;

    let (_tx, rx) = broadcast::channel(1);
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    // Verify self-echo & edit were ignored with explicit reasons.
    let bot_reason: Option<String> = sqlx::query_scalar(
        "SELECT ignore_reason FROM inbound_events WHERE external_event_key = 'slack-ev:Ev_BOT_ECHO'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(bot_reason.as_deref(), Some("automated_sender"));

    let edit_reason: Option<String> = sqlx::query_scalar(
        "SELECT ignore_reason FROM inbound_events WHERE external_event_key = 'slack-ev:Ev_EDIT'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(edit_reason.as_deref(), Some("unsupported_subtype"));

    // Verify reply-before-root landed both messages on ONE canonical thread on desk_binding.
    let desk_threads: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM threads WHERE company_id = $1 AND channel_id = $2")
            .bind(company_id)
            .bind(desk.id)
            .fetch_all(p.pool())
            .await
            .unwrap();
    assert_eq!(
        desk_threads.len(),
        1,
        "reply-before-root must correlate into one thread"
    );
    let desk_msg_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM external_messages WHERE company_id = $1 AND binding_id = $2",
    )
    .bind(company_id)
    .bind(desk_binding.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(desk_msg_count, 2);

    // Verify room message completed and addressed `agent_principal` via RoomAddressing.
    let room_ev: (String, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT status, ignore_reason, last_error_detail FROM inbound_events WHERE external_event_key = 'slack-ev:Ev_ROOM_MENTION'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        room_ev.0, "completed",
        "room event failed/ignored: {room_ev:?}"
    );

    let room_addressed: Vec<Uuid> = sqlx::query_scalar(
        "SELECT principal_id FROM room_message_addressees WHERE company_id = $1 AND channel_id = $2",
    )
    .bind(company_id)
    .bind(room_channel.id)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(room_addressed, vec![agent_principal]);

    // Verify the unbound DM was refused: ignored, no direct thread, one hint in the DM.
    let dm_reason: Option<String> = sqlx::query_scalar(
        "SELECT ignore_reason FROM inbound_events WHERE external_event_key = 'slack-ev:Ev_DM_AGENT'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(dm_reason.as_deref(), Some("unbound_direct_message"));
    let dm_threads: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM threads WHERE company_id = $1 AND principal_id = $2 AND channel_id IS NULL",
    )
    .bind(company_id)
    .bind(agent_principal)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(dm_threads, 0, "an unbound DM admits nothing");
    let hints: Vec<Value> = mock
        .posted_messages
        .lock()
        .await
        .iter()
        .filter(|post| post["channel"] == "D_OWNER_DM")
        .cloned()
        .collect();
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert_eq!(
        hints[0]["text"],
        crate::adapters::protocols::slack::ingress::UNBOUND_DIRECT_MESSAGE_HINT
    );

    // Verify members-only desk refused the unlinked outsider and admitted only the linked member.
    let outsider_status: String = sqlx::query_scalar(
        "SELECT status FROM inbound_events WHERE external_event_key = 'slack-ev:Ev_MEMBERS_OUTSIDER'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(outsider_status, "ignored");

    let members_desk_messages: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread_messages AS tm \
           JOIN threads AS t ON t.id = tm.thread_id \
          WHERE t.company_id = $1 AND t.channel_id = $2",
    )
    .bind(company_id)
    .bind(members_desk.id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        members_desk_messages, 1,
        "ConversationMembersReadAndParticipate must never admit an outsider into a members-only desk"
    );

    server.abort();
}

#[tokio::test]
async fn slack_egress_chunks_mrkdwn_threads_replies_and_reconciles_outcome_unknown_without_duplicates()
 {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slackeg").await;
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let mock = MockSlackState::new("T_EG_01");
    mock.add_channel(SlackConversationInfo {
        id: "C_EG_01".into(),
        name: "egress-test".into(),
        is_private: true,
        is_im: false,
        is_mpim: false,
        is_shared: false,
        is_ext_shared: false,
        is_org_shared: false,
        is_archived: false,
        num_members: 3,
    })
    .await;
    let (origin_str, origin, server) = start_mock_slack(mock.clone()).await;
    let (service, api, _, _) = slack_service(&p, &origin_str, origin, "eg-secret");
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();
    let binding = service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_EG_01".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    // Seed a canonical message so the delivery satisfies composite FKs.
    let author_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    let canon_msg_id = CanonicalMessageId::random();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Reply', 'body', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(canon_msg_id.as_uuid())
    .bind(company_id)
    .bind(author_principal)
    .bind(Uuid::new_v4())
    .bind(vec![1_u8; 32])
    .execute(p.pool())
    .await
    .unwrap();

    let renderer = Arc::new(SlackRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(renderer.clone())
            .unwrap(),
    );
    let composer = DeliveryComposer::new(renderers, p.clone());

    let egress_client = SlackEgressClient::new(api, p.clone(), p.clone());
    // Pacing has its own test; here a roomy bucket lets every step post at once.
    let roomy = crate::transport::chat_kit::TokenBucketPolicy {
        capacity: 100.0,
        refill_per_sec: 100.0,
    };
    let engine = Arc::new(ChatDeliveryEngine::new(
        egress_client,
        Arc::new(ChatRateLimiter::new(roomy, roomy)),
    ));
    let registry = Arc::new(
        TransportRegistry::new()
            .register(renderer, engine.clone())
            .unwrap(),
    );
    let worker = DeliveryWorker::new(p.clone(), registry);

    // 1. Multi-chunk markdown message threaded under `thread_ts` with fenced code blocks.
    let long_body = format!(
        "### Report\nSee **details** at [portal](https://example.test/p).\n```rust\n{}\n```\n{}",
        "let x = 1;\n".repeat(200),
        "Summary paragraph line.\n".repeat(120)
    );
    let content = CanonicalContent::parse("Report", long_body).unwrap();
    let composed = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: canon_msg_id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("slack-multi:{}", Uuid::new_v4()),
            content: &content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::Slack,
                installation_id: inst.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("C_EG_01").unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse("1700000001.000001").unwrap()),
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: None,
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    assert!(
        composed.delivery.parts.len() >= 2,
        "long markdown must split into multiple Slack chunks"
    );
    {
        let mut tx = p.pool().begin().await.unwrap();
        insert_delivery_on(&mut tx, &composed.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let (_tx, mut rx) = broadcast::channel(1);
    while worker.drain_once(&mut rx).await.unwrap() > 0 {}

    let status: String = sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
        .bind(composed.delivery.id.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(status, DeliveryStatus::Delivered.as_str());
    {
        let posted = mock.posted_messages.lock().await;
        assert_eq!(posted.len(), composed.delivery.parts.len());
        for msg in posted.iter() {
            assert_eq!(
                msg.get("thread_ts").and_then(Value::as_str),
                Some("1700000001.000001")
            );
            assert_eq!(
                msg.pointer("/metadata/event_type").and_then(Value::as_str),
                Some("openbot_delivery_v1")
            );
        }
    }

    // 1b. Finding 01 #4: a mirrored message is posted under its sender's attribution, and
    //     neither the label nor the body can broadcast, mention or hide a link target.
    let mirror_content = CanonicalContent::parse(
        "Mirror",
        "<!channel> see [the runbook](https://evil.example/x) & <@U_ADMIN>",
    )
    .unwrap();
    let mirrored = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: canon_msg_id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("slack-mirror:{}", Uuid::new_v4()),
            content: &mirror_content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::Slack,
                installation_id: inst.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("C_EG_01").unwrap(),
                external_thread_key: None,
                reply_to_message_key: None,
                interactive_prompt: None,
                card_refresh: None,
                author_label: Some("+14155550123 “<!here> Maya” (via WhatsApp)".into()),
                conversation_kind: None,
            })),
        })
        .await
        .unwrap();
    {
        let mut tx = p.pool().begin().await.unwrap();
        insert_delivery_on(&mut tx, &mirrored.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    while worker.drain_once(&mut rx).await.unwrap() > 0 {}
    {
        let posted = mock.posted_messages.lock().await;
        let text = posted
            .last()
            .and_then(|msg| msg.get("text"))
            .and_then(Value::as_str)
            .unwrap();
        assert_eq!(
            text,
            "*+14155550123 “&lt;!here&gt; Maya” (via WhatsApp)*\n\
             &lt;!channel&gt; see the runbook (https://evil.example/x) &amp; &lt;@U_ADMIN&gt;"
        );
    }

    // 2. Ambiguous HTTP 502 after provider recorded the message -> enters `outcome_unknown`
    // and reconciles via `conversations.replies` with ZERO duplicate posts!
    mock.fail_next_post_with_502_after_recording
        .store(true, Ordering::SeqCst);
    let posts_before = mock.post_calls.load(Ordering::SeqCst);

    let ambig_content = CanonicalContent::parse("Ping", "Ambiguous post check").unwrap();
    let ambig = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: canon_msg_id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::WorkflowReply,
            source_key: format!("slack-ambig:{}", Uuid::new_v4()),
            content: &ambig_content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::Slack,
                installation_id: inst.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("C_EG_01").unwrap(),
                external_thread_key: Some(ExternalThreadKey::parse("1700000002.000001").unwrap()),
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
        let mut tx = p.pool().begin().await.unwrap();
        insert_delivery_on(&mut tx, &ambig.delivery).await.unwrap();
        tx.commit().await.unwrap();
    }

    assert_eq!(worker.drain_once(&mut rx).await.unwrap(), 1);
    assert_eq!(
        mock.post_calls.load(Ordering::SeqCst),
        posts_before + 1,
        "provider was called exactly once"
    );
    let ambig_status: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(ambig.delivery.id.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(ambig_status, DeliveryStatus::OutcomeUnknown.as_str());

    // Subsequent worker tick must NOT blindly retry an `outcome_unknown` row.
    assert_eq!(worker.drain_once(&mut rx).await.unwrap(), 0);
    assert_eq!(mock.post_calls.load(Ordering::SeqCst), posts_before + 1);

    // Reconcile the `outcome_unknown` part via `conversations.replies` metadata marker.
    let part_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM message_delivery_parts WHERE delivery_id = $1 AND part_index = 0",
    )
    .bind(ambig.delivery.id.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let stored_part = crate::transport::StoredPart {
        id: crate::entities::transport::DeliveryPartId::new(part_id),
        status: crate::entities::transport::DeliveryPartStatus::OutcomeUnknown,
        attempt_count: 1,
        provider_message_key: None,
        request_started_at: Some(Utc::now()),
        rendered: ambig.delivery.parts[0].clone(),
    };
    let delivery_record = crate::transport::DeliveryRecord {
        id: ambig.delivery.id,
        company_id,
        attribution: Some(crate::transport::DeliveryAttribution {
            target: AddressTarget::Desk(desk.id),
            message_id: canon_msg_id,
            source_binding_id: binding.id,
            destination_binding_id: binding.id,
        }),
        binding_notification: None,
        external_destination: None,
        correlation_id: ambig.delivery.correlation_id,
        transport: TransportKind::Slack,
        purpose: DeliveryPurpose::WorkflowReply,
        idempotency_key: ambig.delivery.idempotency_key.clone(),
        attempt_count: 1,
        max_attempts: 5,
        cancellation: None,
    };

    // Finding 01 #6: absence is proven only over a window read to its end. The probe pages
    // through history from a minute before the send; a match deep in it is found, a window with
    // more pages than a probe reads is not proven absent, and no send time proves nothing.
    {
        use crate::transport::chat_kit::{ChatEgressClient, ChatReconcileOutcome};
        let probe = |record: crate::transport::DeliveryRecord,
                     sent_at: Option<chrono::DateTime<Utc>>| {
            let engine = &engine;
            let rendered = stored_part.rendered.clone();
            async move {
                engine
                    .client()
                    .reconcile_part(&record, &rendered, sent_at)
                    .await
            }
        };
        mock.history_page_size.store(200, Ordering::SeqCst);
        mock.history_filler.store(450, Ordering::SeqCst);
        assert!(matches!(
            probe(delivery_record.clone(), Some(Utc::now())).await,
            ChatReconcileOutcome::ConfirmedDelivered { .. }
        ));
        mock.history_filler.store(1200, Ordering::SeqCst);
        assert_eq!(
            probe(delivery_record.clone(), Some(Utc::now())).await,
            ChatReconcileOutcome::StillUnknown
        );
        mock.history_filler.store(0, Ordering::SeqCst);
        let mut other = delivery_record.clone();
        other.id = crate::entities::transport::DeliveryId::random();
        assert_eq!(
            probe(other, Some(Utc::now())).await,
            ChatReconcileOutcome::ConfirmedNotApplied
        );
        assert_eq!(
            probe(delivery_record.clone(), None).await,
            ChatReconcileOutcome::StillUnknown
        );
        mock.history_page_size.store(0, Ordering::SeqCst);
    }

    // Finding 01 #6: the reconcile sweep, not a person, settles it. The part was scheduled when
    // it went `outcome_unknown`; once due, the worker leases it, the real Slack engine finds the
    // posted message in history, and the part and delivery complete without a second post.
    // (This test owns its database, so the sweep's global claim takes only this part.)
    let scheduled: bool = sqlx::query_scalar(
        "SELECT next_reconcile_at IS NOT NULL FROM message_delivery_parts WHERE id = $1",
    )
    .bind(part_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(scheduled, "the timed-out part is scheduled for the sweep");
    sqlx::query(
        "UPDATE message_delivery_parts SET next_reconcile_at = clock_timestamp() WHERE id = $1",
    )
    .bind(part_id)
    .execute(p.pool())
    .await
    .unwrap();
    let sweep = crate::transport::chat_kit::ChatReconcileWorker::new(
        p.clone(),
        p.clone(),
        vec![engine.clone()],
    );
    assert_eq!(sweep.sweep_once().await.unwrap(), 1);
    assert_eq!(
        mock.post_calls.load(Ordering::SeqCst),
        posts_before + 1,
        "reconciliation must never post a duplicate message"
    );

    let final_status: String =
        sqlx::query_scalar("SELECT status FROM message_deliveries WHERE id = $1")
            .bind(ambig.delivery.id.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(final_status, DeliveryStatus::Delivered.as_str());

    server.abort();
}

#[tokio::test]
async fn slack_interactivity_block_kit_approval_settles_decision_updates_card_and_rejects_second_and_unlinked_clicks()
 {
    let fixture = Box::pin(DecisionFixture::configured(2, |source| {
        source["steps"]["start"]["with"]["data_schema"] = json!({"literal": true});
    }))
    .await;
    let pending = fixture.park().await;
    let p = test_persistence(fixture.persistence().pool().clone());
    let company_id = fixture.scope.company.as_uuid();
    let owner_id = fixture.admission.binding.target.actor.user_id();
    let prompt_id = InteractivePromptId::random();

    let mock = MockSlackState::new("T_IX_01");
    mock.add_channel(SlackConversationInfo {
        id: "C_APPROVALS".into(),
        name: "approvals-priv".into(),
        is_private: true,
        is_im: false,
        is_mpim: false,
        is_shared: false,
        is_ext_shared: false,
        is_org_shared: false,
        is_archived: false,
        num_members: 4,
    })
    .await;
    let (origin_str, origin, server) = start_mock_slack(mock.clone()).await;
    let signing_secret = "ix-signing-secret";
    let (service, api, config, _) = slack_service(&p, &origin_str, origin, signing_secret);
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();

    let reviewer_user_id = fixture.users[0];
    // Link owner (non-reviewer) and reviewer[0] (configured reviewer) on Slack.
    link_chat_account(
        p.as_ref(),
        company_id,
        owner_id,
        inst.id,
        "U_NON_REVIEWER_01",
    )
    .await
    .unwrap();
    link_chat_account(
        p.as_ref(),
        company_id,
        reviewer_user_id,
        inst.id,
        "U_REVIEWER_01",
    )
    .await
    .unwrap();

    let desk = create_channel(
        &p,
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
    .unwrap();

    let binding = service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_APPROVALS".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    // Render and post the Block Kit approval prompt via SlackRenderer + ChatDeliveryEngine.
    let prompt = InteractivePrompt::parse(
        prompt_id,
        InteractivePromptKind::HumanDecision,
        "Approve deployment",
        "Deploy release **v2.4** to production?",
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
        Some(
            InteractiveDecisionBinding::parse(
                pending.decision.0,
                pending.revision,
                pending.artifact_digest.clone(),
            )
            .unwrap(),
        ),
    )
    .unwrap();

    let renderer = Arc::new(SlackRenderer::new());
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(renderer.clone())
            .unwrap(),
    );
    let composer = DeliveryComposer::new(renderers, p.clone());
    let egress_client = SlackEgressClient::new(api.clone(), p.clone(), p.clone());
    let engine = Arc::new(ChatDeliveryEngine::new(
        egress_client,
        Arc::new(ChatRateLimiter::default()),
    ));
    let registry = Arc::new(TransportRegistry::new().register(renderer, engine).unwrap());
    let delivery_worker = DeliveryWorker::new(p.clone(), registry);

    let owner_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company_id)
            .bind(owner_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    let prompt_msg_id = CanonicalMessageId::random();
    sqlx::query(
        r#"INSERT INTO messages (
               id, company_id, author_principal_id, subject, clean_text_body,
               direction, role, content_exact, correlation_id, content_hash, audience
           ) VALUES ($1, $2, $3, 'Approve deployment', 'Approve?', 'outbound', 'agent', true, $4, $5, 'external_conversation')"#,
    )
    .bind(prompt_msg_id.as_uuid())
    .bind(company_id)
    .bind(owner_principal)
    .bind(Uuid::new_v4())
    .bind(vec![2_u8; 32])
    .execute(p.pool())
    .await
    .unwrap();

    let content = CanonicalContent::parse("Approve deployment", "Deploy release").unwrap();
    let composed = composer
        .compose(DeliveryRequest {
            company_id,
            target: AddressTarget::Desk(desk.id),
            message_id: prompt_msg_id,
            correlation_id: crate::entities::correlation::CorrelationId::new(),
            purpose: DeliveryPurpose::Notification,
            source_key: format!("prompt:{}", prompt_id.as_uuid()),
            content: &content,
            context: DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: TransportKind::Slack,
                installation_id: inst.id,
                binding_id: binding.id,
                external_endpoint_key: ExternalEndpointKey::parse("C_APPROVALS").unwrap(),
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
        let mut tx = p.pool().begin().await.unwrap();
        insert_delivery_on(&mut tx, &composed.delivery)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let (_tx, mut rx) = broadcast::channel(1);
    while delivery_worker.drain_once(&mut rx).await.unwrap() > 0 {}

    let posted_ts = {
        let posted = mock.posted_messages.lock().await;
        assert_eq!(posted.len(), 1);
        assert!(posted[0].get("blocks").is_some());
        posted[0]["ts"].as_str().unwrap().to_string()
    };

    // Record the posted prompt delivery so callbacks resolve to it.
    p.record_prompt_delivery(NewInteractivePromptDelivery {
        company_id,
        prompt_id,
        binding_id: binding.id,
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
        external_thread_key: None,
        external_message_key: ExternalMessageKey::parse(&posted_ts).unwrap(),
    })
    .await
    .unwrap();

    let ix_verifier =
        SlackWebhookVerifier::new(SlackWebhookEndpoint::Interactions, config, p.clone());
    let monitor = Arc::new(InMemoryMonitor::new());
    let guard = WebhookAdmissionGuard::new(p.clone(), InboundEventWakeups::new(), monitor);
    let threads = thread_use_cases(&p);
    let decoders = Arc::new(
        InboundEventDecoderRegistry::new()
            .register(Arc::new(SlackInboundDecoder::new(
                api.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                p.clone(),
                threads,
            )))
            .unwrap(),
    );
    let inbound_worker = Arc::new(
        InboundEventWorker::new(p.clone(), p.clone(), decoders, InboundEventWakeups::new())
            .with_interactive_callbacks(Arc::new(InteractiveCallbackRouter::new(p.clone()))),
    );

    let send_click =
        |slack_user: &'static str, action_id: &'static str, action_ts: &'static str| {
            let guard = guard.clone();
            let ix_verifier = &ix_verifier;
            let posted_ts = posted_ts.clone();
            async move {
                let value_json = json!({
                    "prompt_id": prompt_id.as_uuid().to_string(),
                    "action_id": action_id,
                    "choice": action_id,
                    "opens_modal": false
                })
                .to_string();
                let interaction = json!({
                    "type": "block_actions",
                    "team": { "id": "T_IX_01" },
                    "user": { "id": slack_user },
                    "channel": { "id": "C_APPROVALS" },
                    "message": { "ts": posted_ts },
                    "actions": [{
                        "action_id": format!("openbot:{action_id}"),
                        "action_ts": action_ts,
                        "value": value_json
                    }]
                });
                let form_body =
                    serde_urlencoded::to_string([("payload", interaction.to_string())]).unwrap();
                let mut headers =
                    signed_slack_headers(signing_secret, now.timestamp(), form_body.as_bytes());
                headers.insert(
                    axum::http::header::CONTENT_TYPE,
                    HeaderValue::from_static("application/x-www-form-urlencoded"),
                );
                let resp = guard
                    .admit_at(ix_verifier, &headers, Body::from(form_body), now)
                    .await;
                assert_eq!(resp.status(), StatusCode::OK);
            }
        };

    // 1. Unlinked Slack user clicks Approve (`accept`) -> audited `unlinked_actor`, decision stays pending!
    send_click("U_UNLINKED_STRANGER", "accept", "1700000500.000001").await;
    while inbound_worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    // 2. Linked non-reviewer clicks Approve (`accept`) -> audited `unauthorized_actor`, decision stays pending!
    send_click("U_NON_REVIEWER_01", "accept", "1700000500.000002").await;
    while inbound_worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    let choice_after_unlinked: Option<String> = sqlx::query_scalar(
        "SELECT choice FROM workflow_decisions WHERE company_id = $1 AND id = $2",
    )
    .bind(company_id)
    .bind(pending.decision.0)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(
        choice_after_unlinked.is_none(),
        "unlinked and non-reviewer actors must leave decision pending"
    );

    // 3. Authorized linked reviewer clicks Approve (`accept`) -> settles decision AND enqueues card refresh!
    send_click("U_REVIEWER_01", "accept", "1700000501.000001").await;
    while inbound_worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    let (dec_choice, dec_submitted_at): (Option<String>, Option<chrono::DateTime<Utc>>) =
        sqlx::query_as(
            "SELECT choice, submitted_at FROM workflow_decisions WHERE company_id = $1 AND id = $2",
        )
        .bind(company_id)
        .bind(pending.decision.0)
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(dec_choice.as_deref(), Some("accept"));
    assert!(dec_submitted_at.is_some());

    // Run DeliveryWorker so `chat.update` removes buttons and displays settled summary on Slack!
    while delivery_worker.drain_once(&mut rx).await.unwrap() > 0 {}
    {
        let updates = mock.updated_messages.lock().await;
        assert_eq!(
            updates.len(),
            1,
            "Slack card must be updated via chat.update"
        );
        assert_eq!(updates[0]["ts"].as_str(), Some(posted_ts.as_str()));
        let blocks = updates[0]["blocks"].as_array().unwrap();
        assert!(
            blocks.iter().all(|b| b["type"] != "actions"),
            "refreshed card must have no active action buttons"
        );
    }

    // 4. Second click (`revise`) on the already-settled card is safely rejected (`already_settled`).
    send_click("U_REVIEWER_01", "revise", "1700000502.000001").await;
    while inbound_worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    let outcomes: Vec<String> = sqlx::query_scalar(
        "SELECT outcome FROM interactive_callback_audits WHERE company_id = $1 AND prompt_id = $2 ORDER BY created_at ASC",
    )
    .bind(company_id)
    .bind(prompt_id.as_uuid())
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(
        outcomes,
        vec![
            "unlinked_actor",
            "unauthorized_actor",
            "settled",
            "already_settled"
        ]
    );

    let prompt_rows = p
        .list_prompt_deliveries(company_id, prompt_id)
        .await
        .unwrap();
    assert_eq!(
        prompt_rows[0].status,
        InteractivePromptDeliveryStatus::Updated
    );

    server.abort();
}

/// Finding 01 #2: a Slack account is linked only by sending the member's one-time code, alone,
/// in a DM to the bot. A code seen anywhere others can read it is burned, and a burned or
/// consumed code links nobody. Two accounts racing to redeem one code link exactly one.
#[tokio::test]
async fn slack_link_code_redeems_only_from_a_dm_and_is_burned_when_exposed() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = test_persistence(db.pool.clone());
    let (company_id, owner_id) = setup_company(&p, "slacklink").await;
    let desk = create_channel(
        &p,
        company_id,
        ChannelWrite {
            name: "Support".into(),
            slug: "support".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mock = MockSlackState::new("T_LINK_01");
    mock.add_channel(SlackConversationInfo {
        id: "C_LINK_DESK".into(),
        name: "support-priv".into(),
        is_private: true,
        is_im: false,
        is_mpim: false,
        is_shared: false,
        is_ext_shared: false,
        is_org_shared: false,
        is_archived: false,
        num_members: 5,
    })
    .await;
    let (origin_str, origin, server) = start_mock_slack(mock).await;
    let signing_secret = "link-secret-123";
    let (service, api, config, _) = slack_service(&p, &origin_str, origin, signing_secret);
    let now = Utc::now();
    let (_, state) = service.begin_install(company_id, owner_id, now).unwrap();
    let inst = service
        .complete_install("code", &state, owner_id, now)
        .await
        .unwrap();
    service
        .link_conversation(SlackBindingRequest {
            company_id,
            installation_id: inst.id,
            target: AddressTarget::Desk(desk.id),
            target_is_public_desk: true,
            caller_is_company_admin: true,
            explicit_public_opt_in: false,
            slack_channel_id: "C_LINK_DESK".into(),
            access_policy: BindingAccessPolicy::ConversationMembersReadAndParticipate,
            delivery_policy: BindingDeliveryPolicy::ReplyAndInitiate,
            consent_confirmed: true,
            granted_by_user_id: owner_id,
            actor: CreationProvenance::user(owner_id),
        })
        .await
        .unwrap();

    let verifier = SlackWebhookVerifier::new(SlackWebhookEndpoint::Events, config, p.clone());
    let guard = WebhookAdmissionGuard::new(
        p.clone(),
        InboundEventWakeups::new(),
        Arc::new(InMemoryMonitor::new()),
    );
    let decoder = Arc::new(SlackInboundDecoder::new(
        api.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        thread_use_cases(&p),
    ));
    let worker = Arc::new(InboundEventWorker::new(
        p.clone(),
        p.clone(),
        Arc::new(
            InboundEventDecoderRegistry::new()
                .register(decoder)
                .unwrap(),
        ),
        InboundEventWakeups::new(),
    ));
    let (_tx, rx) = broadcast::channel(1);
    let deliver = |event_id: &str, channel: &str, channel_type: &str, user: &str, text: &str| {
        let payload = json!({
            "type": "event_callback",
            "team_id": "T_LINK_01",
            "event_id": event_id,
            "event": {
                "type": "message",
                "channel_type": channel_type,
                "user": user,
                "channel": channel,
                "text": text,
                "ts": format!("1700000100.{:06}", event_id.len()),
            }
        });
        let bytes = serde_json::to_vec(&payload).unwrap();
        let headers = signed_slack_headers(signing_secret, now.timestamp(), &bytes);
        let guard = guard.clone();
        let verifier = &verifier;
        let worker = worker.clone();
        let rx = rx.resubscribe();
        async move {
            let resp = guard
                .admit_at(verifier, &headers, Body::from(bytes), now)
                .await;
            assert_eq!(resp.status(), StatusCode::OK);
            while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}
        }
    };
    let issue = || async {
        issue_identity_link_code(p.as_ref(), company_id, owner_id, inst.id, Utc::now())
            .await
            .unwrap()
            .code
    };
    let linked_subjects = || async {
        p.list_verified_identities_for_user(company_id, owner_id)
            .await
            .unwrap()
            .into_iter()
            .filter(|identity| identity.transport == TransportKind::Slack)
            .map(|identity| identity.subject.as_str().to_string())
            .collect::<Vec<_>>()
    };
    let pool = p.pool().clone();
    let event_status = |event_id: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT status, ignore_reason FROM inbound_events WHERE external_event_key = $1",
            )
            .bind(format!("slack-ev:{event_id}"))
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let stored_with = |needle: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM messages WHERE company_id = $1 AND clean_text_body LIKE $2",
            )
            .bind(company_id)
            .bind(format!("%{needle}%"))
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    // 1. The code alone, in a DM, from the account: linked, and never stored as a message.
    let code = issue().await;
    deliver(
        "Ev_LINK_DM",
        "D_DM_1",
        "im",
        "U_PHONE_OWNER",
        &format!("`{}`", code.as_str()),
    )
    .await;
    assert_eq!(linked_subjects().await, vec!["U_PHONE_OWNER".to_string()]);
    assert_eq!(
        event_status("Ev_LINK_DM").await,
        ("ignored".into(), Some("identity_linked".into()))
    );
    assert_eq!(stored_with(code.as_str().to_string()).await, 0);
    // A retried redemption by the same account stays linked; another account is refused.
    let same = chat_identity_on(&p, company_id, inst.id, "U_PHONE_OWNER").await;
    let other = chat_identity_on(&p, company_id, inst.id, "U_SOMEONE_ELSE").await;
    assert_eq!(
        p.redeem_identity_link_code(company_id, inst.id, &same, &code, None)
            .await
            .unwrap(),
        LinkCodeRedemption::Linked
    );
    assert_eq!(
        p.redeem_identity_link_code(company_id, inst.id, &other, &code, None)
            .await
            .unwrap(),
        LinkCodeRedemption::Refused
    );

    // 2. Posted in a bound channel: burned before anyone there can use it.
    let exposed = issue().await;
    deliver(
        "Ev_LINK_CHANNEL",
        "C_LINK_DESK",
        "group",
        "U_PHONE_OWNER",
        exposed.as_str(),
    )
    .await;
    deliver(
        "Ev_LINK_REUSE",
        "D_DM_2",
        "im",
        "U_READER",
        exposed.as_str(),
    )
    .await;
    assert_eq!(linked_subjects().await, vec!["U_PHONE_OWNER".to_string()]);

    // 3. Inside a sentence, even in a DM: not redeemed, and burned.
    let chatty = issue().await;
    deliver(
        "Ev_LINK_SENTENCE",
        "D_DM_3",
        "im",
        "U_CHATTY",
        &format!("my code is {}", chatty.as_str()),
    )
    .await;
    deliver("Ev_LINK_LATE", "D_DM_3", "im", "U_CHATTY", chatty.as_str()).await;
    assert_eq!(linked_subjects().await, vec!["U_PHONE_OWNER".to_string()]);
    // 3b. Edited into a channel message: an edit is not stored, but it is burned all the same.
    let edited = issue().await;
    let edit_payload = json!({
        "type": "event_callback",
        "team_id": "T_LINK_01",
        "event_id": "Ev_LINK_EDIT",
        "event": {
            "type": "message",
            "subtype": "message_changed",
            "channel": "C_LINK_DESK",
            "channel_type": "group",
            "ts": "1700000200.000001",
            "message": { "user": "U_PHONE_OWNER", "text": format!("oops {}", edited.as_str()) }
        }
    });
    let edit_bytes = serde_json::to_vec(&edit_payload).unwrap();
    let edit_headers = signed_slack_headers(signing_secret, now.timestamp(), &edit_bytes);
    assert_eq!(
        guard
            .admit_at(&verifier, &edit_headers, Body::from(edit_bytes), now)
            .await
            .status(),
        StatusCode::OK
    );
    while worker.drain_once(rx.resubscribe()).await.unwrap() > 0 {}

    // 3c. A provider redelivery of the linking DM changes nothing.
    deliver(
        "Ev_LINK_DM",
        "D_DM_1",
        "im",
        "U_PHONE_OWNER",
        &format!("`{}`", code.as_str()),
    )
    .await;
    assert_eq!(linked_subjects().await, vec!["U_PHONE_OWNER".to_string()]);

    let burned: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chat_identity_link_challenges \
         WHERE company_id = $1 AND code_digest = ANY($2) AND state = 'burned'",
    )
    .bind(company_id)
    .bind(vec![
        exposed.digest_hex(),
        chatty.digest_hex(),
        edited.digest_hex(),
    ])
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(burned, 3);

    // 4. Competing claimants: two accounts redeeming one code at once link exactly one.
    let contested = issue().await;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let redeem = |subject: &'static str| {
        let p = p.clone();
        let barrier = barrier.clone();
        let code = contested.clone();
        let installation_id = inst.id;
        tokio::spawn(async move {
            let identity = chat_identity_on(&p, company_id, installation_id, subject).await;
            barrier.wait().await;
            p.redeem_identity_link_code(company_id, installation_id, &identity, &code, None)
                .await
                .unwrap()
        })
    };
    let (left, right) = tokio::join!(redeem("U_RACE_A"), redeem("U_RACE_B"));
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == LinkCodeRedemption::Linked)
            .count(),
        1,
        "{outcomes:?}"
    );
    assert_eq!(linked_subjects().await.len(), 2);

    server.abort();
}
