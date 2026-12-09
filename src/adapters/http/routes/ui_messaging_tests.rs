//! Authorization, tenant-isolation, CSRF (`browser_security`), explicit access-grant consent,
//! regional Teams `service_url` preservation, install-start redirect, and XSS-escaping tests for
//! `/ui/integrations/messaging`.

use std::sync::Arc;

use axum::{
    Form, Router,
    body::Body,
    extract::{Path, Query},
    http::{Request, StatusCode, header},
    routing::{get, post},
};
use secrecy::SecretString;
use tower::ServiceExt as _;
use uuid::Uuid;

use super::*;
use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        http::routes::authorization_test_support::Fixture,
        persistence::{
            PostgresPersistence, credentials::CredentialCipher, test_support::create_channel,
        },
        protocols::{
            chat_kit::ChatHttpClient,
            slack::{
                SlackApiClient, SlackAppConfig, SlackInstallationService, SlackOAuthStateCodec,
            },
            teams::{
                ConnectTeamsInstallationRequest, TeamsAppConfig, TeamsBotConnectorClient,
                TeamsConsentStateCodec, TeamsInstallationService,
            },
            whatsapp::{WhatsAppAppConfig, WhatsAppCloudClient, WhatsAppInstallationService},
        },
    },
    application::ports::channel::{ChannelPersistence, ChannelWrite, RoomCreate},
    entities::{department::ArchivedUnits, transport::InstallationStatus},
    infra::config::AppConfig,
    transport::TransportRegistry,
};

fn build_workspace_with_configs(
    fixture: &Fixture,
    persistence: &Arc<PostgresPersistence>,
    user_id: Uuid,
    slack_config: Arc<SlackAppConfig>,
    teams_config: Arc<TeamsAppConfig>,
) -> MessagingWorkspace {
    let provider = provider_mock();
    let whatsapp_config = Arc::new(WhatsAppAppConfig::for_test(
        format!("{provider}/graph"),
        None,
        None,
        5 * 1024 * 1024,
        Vec::new(),
        true,
    ));
    let http = ChatHttpClient::new(
        HttpDestinationPolicy::new([provider.to_string()]).expect("mock provider origin"),
    );

    let slack_service = Arc::new(SlackInstallationService::new(
        slack_config.clone(),
        SlackApiClient::new(http.clone(), slack_config.api_origin.clone()),
        SlackOAuthStateCodec::new("test-oauth-state-secret-32-bytes!"),
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
    ));
    let teams_service = Arc::new(TeamsInstallationService::new(
        teams_config.clone(),
        TeamsBotConnectorClient::new(http.clone(), teams_config.clone()),
        TeamsConsentStateCodec::new("test-teams-state-secret-32-bytes!"),
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
    ));
    let whatsapp_service = Arc::new(WhatsAppInstallationService::new(
        whatsapp_config.clone(),
        WhatsAppCloudClient::new(http.clone(), whatsapp_config.clone()),
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
    ));

    MessagingWorkspace {
        db: persistence.pool().clone(),
        config: Arc::new(AppConfig::for_test()),
        user_use_cases: fixture.users.clone(),
        company_use_cases: fixture.companies.clone(),
        channel_use_cases: fixture.channels.clone(),
        installations: persistence.clone(),
        channel_bindings: persistence.clone(),
        transports: Arc::new(TransportRegistry::new()),
        slack_config,
        slack_service,
        teams_config,
        teams_service,
        whatsapp_config,
        whatsapp_service,
        identities: persistence.clone(),
        user_id,
    }
}

/// Graph and Entra as the connect proofs see them (finding 01 #3): business account
/// `1122334455` lists phone number `9988776655`, and every tenant issues a token. One server for
/// the whole test binary, on its own thread, so it outlives each test's runtime.
fn provider_mock() -> &'static str {
    static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BASE.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind provider mock");
        listener.set_nonblocking(true).expect("non-blocking mock");
        let base = format!("http://{}", listener.local_addr().expect("mock addr"));
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("mock runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).expect("mock listener");
                let app = Router::new()
                    .route(
                        "/graph/{waba_id}/phone_numbers",
                        get(|Path(waba_id): Path<String>| async move {
                            if waba_id == "1122334455" {
                                (
                                    StatusCode::OK,
                                    axum::Json(serde_json::json!({ "data": [
                                        { "id": "9988776655", "display_phone_number": "+1 415 555 0111" }
                                    ]})),
                                )
                            } else {
                                (
                                    StatusCode::BAD_REQUEST,
                                    axum::Json(serde_json::json!({ "error": { "code": 100 } })),
                                )
                            }
                        }),
                    )
                    .route(
                        "/{tenant_id}/oauth2/v2.0/token",
                        post(|| async {
                            axum::Json(serde_json::json!({
                                "token_type": "Bearer",
                                "expires_in": 3600,
                                "access_token": "mock-entra-token",
                            }))
                        }),
                    );
                let _ = axum::serve(listener, app).await;
            });
        });
        base
    })
}

fn build_workspace(
    fixture: &Fixture,
    persistence: &Arc<PostgresPersistence>,
    user_id: Uuid,
) -> MessagingWorkspace {
    let slack_config = Arc::new(SlackAppConfig::default());
    let teams_config = Arc::new(TeamsAppConfig::from_env("example.test"));
    build_workspace_with_configs(fixture, persistence, user_id, slack_config, teams_config)
}

async fn response_text(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("read body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// F4: Every `/ui/integrations/messaging/*` write route refuses cross-origin cookie POSTs
/// behind `browser_security` with `403 FORBIDDEN`.
#[tokio::test]
async fn ui_messaging_every_write_route_refuses_cross_origin_cookie_post() {
    let mut app = Router::new();
    for pattern in WRITE_ROUTES {
        app = app.route(pattern, post(|| async { StatusCode::NO_CONTENT }));
    }
    let app = app.layer(axum::middleware::from_fn_with_state(
        crate::adapters::http::routes::ui::stream_tests::test_config(),
        crate::adapters::http::security::browser_security,
    ));

    for pattern in WRITE_ROUTES {
        let path = pattern.replace("{installation_id}", &Uuid::new_v4().to_string());
        assert!(!path.contains('{'), "{path}");
        let make_req = |origin: &str| {
            Request::post(path.as_str())
                .header(header::HOST, "localhost")
                .header(header::COOKIE, "session=signed")
                .header(header::ORIGIN, origin)
                .body(Body::empty())
                .unwrap()
        };
        let foreign = app
            .clone()
            .oneshot(make_req("https://attacker.example"))
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN, "{path}");
        let same = app
            .clone()
            .oneshot(make_req("http://localhost"))
            .await
            .unwrap();
        assert_eq!(same.status(), StatusCode::NO_CONTENT, "{path}");
    }
}

#[tokio::test]
async fn ui_messaging_enforces_tenancy_consent_xss_escaping_and_member_identity_linking() {
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let persistence = Arc::new(PostgresPersistence::with_credential_cipher(
        fixture.persistence.pool().clone(),
        CredentialCipher::for_test(),
    ));
    let company_id = fixture.company.id;

    let hostile_desk_tag = concat!("<", "script>alert('desk')</", "script>");
    let desk = create_channel(
        &persistence,
        company_id,
        ChannelWrite {
            name: format!("Support {hostile_desk_tag}"),
            slug: "support-xss".into(),
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create desk");

    let private_desk = create_channel(
        &persistence,
        company_id,
        ChannelWrite {
            name: "Board Confidential Desk".into(),
            slug: "board-confidential".into(),
            participant_emails: Some(vec![]),
            enabled: true,
            ..Default::default()
        },
    )
    .await
    .expect("create private desk");

    let root_department_id = persistence
        .list_departments(company_id, ArchivedUnits::Exclude)
        .await
        .expect("list departments")
        .into_iter()
        .next()
        .expect("root department")
        .id;

    let room = fixture
        .channels
        .create_room(
            fixture.owner.id,
            company_id,
            RoomCreate {
                settings: ChannelWrite {
                    name: "Ops War Room".into(),
                    slug: "ops-war-room".into(),
                    enabled: true,
                    department_id: Some(root_department_id),
                    ..Default::default()
                },
                members: Vec::new(),
            },
        )
        .await
        .expect("create room");

    // 1. Stranger from another company receives 404 NotFound on GET and every POST mutation.
    let stranger_ws = build_workspace(&fixture, &persistence, fixture.stranger.id);
    assert!(matches!(
        messaging_page(
            stranger_ws,
            Query(MessagingQuery {
                company_id: Some(company_id),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let stranger_ws = build_workspace(&fixture, &persistence, fixture.stranger.id);
    assert!(matches!(
        connect_whatsapp(
            stranger_ws,
            Form(ConnectWhatsAppForm {
                company_id,
                display_name: "Stranger WA".into(),
                waba_id: "101010".into(),
                phone_number_id: "202020".into(),
                display_phone_number: None,
                access_token: SecretString::from("tok".to_string()),
                app_secret: SecretString::from("sec".to_string()),
                verify_token: SecretString::from("vt".to_string()),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let stranger_ws = build_workspace(&fixture, &persistence, fixture.stranger.id);
    assert!(matches!(
        start_slack_install(stranger_ws, Form(CompanyActionForm { company_id })).await,
        Err(AppError::NotFound(_))
    ));
    let stranger_ws = build_workspace(&fixture, &persistence, fixture.stranger.id);
    assert!(matches!(
        start_teams_install(stranger_ws, Form(CompanyActionForm { company_id })).await,
        Err(AppError::NotFound(_))
    ));

    // 2. F2: Slack & Teams install-start routes return styled 400 when unconfigured, and 303
    //    browser redirects when deployment credentials are configured!
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, html) = response_text(
        start_slack_install(owner_ws, Form(CompanyActionForm { company_id }))
            .await
            .expect("unconfigured slack install renders 400"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("role=\"alert\""));

    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, html) = response_text(
        start_teams_install(owner_ws, Form(CompanyActionForm { company_id }))
            .await
            .expect("unconfigured teams install renders 400"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("role=\"alert\""));

    let configured_slack = Arc::new(SlackAppConfig {
        client_id: Some("slack-client-id".into()),
        client_secret: Some(SecretString::from("slack-client-secret".to_string())),
        redirect_uri: Some("https://example.test/api/integrations/slack/oauth/callback".into()),
        ..Default::default()
    });
    let configured_teams = Arc::new(TeamsAppConfig::for_test(
        Some("11111111-2222-3333-4444-555555555555".into()),
        Some("teams-secret".into()),
        "https://login.botframework.com/v1/.well-known/openidconfiguration".into(),
        format!("{}/{{tenant_id}}/oauth2/v2.0/token", provider_mock()),
        vec!["botframework.com".into(), "teams.microsoft.com".into()],
        vec!["https://api.botframework.com".into()],
        false,
    ));
    let owner_cfg_ws = build_workspace_with_configs(
        &fixture,
        &persistence,
        fixture.owner.id,
        configured_slack.clone(),
        configured_teams.clone(),
    );
    let slack_redir = start_slack_install(owner_cfg_ws, Form(CompanyActionForm { company_id }))
        .await
        .expect("configured slack install redirects");
    assert_eq!(slack_redir.status(), StatusCode::SEE_OTHER);
    assert!(
        slack_redir
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|loc| loc.starts_with("https://slack.com/oauth/v2/authorize"))
    );

    let owner_cfg_ws = build_workspace_with_configs(
        &fixture,
        &persistence,
        fixture.owner.id,
        configured_slack.clone(),
        configured_teams.clone(),
    );
    let teams_redir = start_teams_install(owner_cfg_ws, Form(CompanyActionForm { company_id }))
        .await
        .expect("configured teams install redirects");
    assert_eq!(teams_redir.status(), StatusCode::SEE_OTHER);
    assert!(
        teams_redir
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|loc| loc.contains("adminconsent"))
    );

    // 3. Owner connects a WhatsApp installation with an XSS payload in display_name.
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let resp = connect_whatsapp(
        owner_ws,
        Form(ConnectWhatsAppForm {
            company_id,
            display_name: "Acme <img src=x onerror=alert(1)> WA".into(),
            waba_id: "1122334455".into(),
            phone_number_id: "9988776655".into(),
            display_phone_number: Some("+14155550111".into()),
            access_token: SecretString::from("EAAG-ui-secret-token".to_string()),
            app_secret: SecretString::from("ui-app-secret".to_string()),
            verify_token: SecretString::from("ui-verify-token".to_string()),
        }),
    )
    .await
    .expect("connect whatsapp via UI form");
    let (status, html) = response_text(resp).await;
    assert_eq!(status, StatusCode::OK);
    // Secrets must NEVER appear in rendered HTML; hostile tags must be escaped.
    assert!(!html.contains("EAAG-ui-secret-token"));
    assert!(!html.contains("ui-app-secret"));
    assert!(!html.contains("ui-verify-token"));
    assert!(!html.contains("<img src=x onerror=alert(1)>"));
    assert!(!html.contains(hostile_desk_tag));
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(
        html.contains("&lt;script&gt;alert(&#39;desk&#39;)&lt;/script&gt;")
            || html.contains("&lt;script&gt;alert(&#x27;desk&#x27;)&lt;/script&gt;")
    );
    assert!(!html.contains("input-bordered"));
    assert!(!html.contains("select-bordered"));
    assert!(!html.contains("textarea-bordered"));

    let installs = persistence
        .list_installations(company_id)
        .await
        .expect("list installations");
    assert_eq!(installs.len(), 1);
    let inst_id = installs[0].id;

    // 4. Attempting to bind WITHOUT explicit consent_confirmed returns 400 and creates NO binding.
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, html) = response_text(
        create_binding(
            owner_ws,
            Form(CreateBindingForm {
                company_id,
                installation_id: inst_id.as_uuid(),
                channel_id: desk.id,
                external_endpoint_key: "9988776655".into(),
                display_label: "Support WA".into(),
                delivery_policy: "reply_and_initiate".into(),
                service_url: None,
                consent_confirmed: None,
            }),
        )
        .await
        .expect("missing consent renders 400 error"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("Explicit manager access-grant confirmation is required"));

    // 5. Attempting to bind a Room is refused with 400.
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, html) = response_text(
        create_binding(
            owner_ws,
            Form(CreateBindingForm {
                company_id,
                installation_id: inst_id.as_uuid(),
                channel_id: room.id,
                external_endpoint_key: "9988776655".into(),
                display_label: "Room WA".into(),
                delivery_policy: "reply_and_initiate".into(),
                service_url: None,
                consent_confirmed: Some("true".into()),
            }),
        )
        .await
        .expect("room bind refused cleanly"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("Rooms cannot be bound"));

    // 6. Binding private desk WITH explicit consent_confirmed succeeds.
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, html) = response_text(
        create_binding(
            owner_ws,
            Form(CreateBindingForm {
                company_id,
                installation_id: inst_id.as_uuid(),
                channel_id: private_desk.id,
                external_endpoint_key: "9988776655".into(),
                display_label: "Board Secret Phone".into(),
                delivery_policy: "reply_and_initiate".into(),
                service_url: None,
                consent_confirmed: Some("true".into()),
            }),
        )
        .await
        .expect("consented bind succeeds"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("with recorded manager consent"));

    // 7. F3: Teams binding with blank `service_url` preserves regional `installation.metadata["service_url"]`!
    let owner_cfg_ws = build_workspace_with_configs(
        &fixture,
        &persistence,
        fixture.owner.id,
        configured_slack,
        configured_teams,
    );
    let teams_inst = owner_cfg_ws
        .teams_service
        .connect_installation(ConnectTeamsInstallationRequest {
            company_id,
            tenant_id: "77777777-7777-7777-7777-777777777777".into(),
            app_id: "11111111-2222-3333-4444-555555555555".into(),
            client_secret: SecretString::from("teams-secret".to_string()),
            service_url: "https://smba.botframework.com/emea".into(),
            display_name: "EMEA Teams".into(),
            bot_name: Some("OpenBot".into()),
            granted_scopes: vec!["https://api.botframework.com/.default".into()],
            actor: CreationProvenance::user(fixture.owner.id),
        })
        .await
        .expect("connect regional Teams installation");
    let (status, _) = response_text(
        create_binding(
            owner_cfg_ws,
            Form(CreateBindingForm {
                company_id,
                installation_id: teams_inst.id.as_uuid(),
                channel_id: desk.id,
                external_endpoint_key: "19:emea-ops@thread.tacv2".into(),
                display_label: "EMEA Ops".into(),
                delivery_policy: "reply_and_initiate".into(),
                service_url: Some("   ".into()),
                consent_confirmed: Some("true".into()),
            }),
        )
        .await
        .expect("bind regional teams conversation"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let all_bindings = persistence
        .list_bindings_for_company(company_id)
        .await
        .unwrap();
    let teams_binding = all_bindings
        .iter()
        .find(|b| b.transport == TransportKind::MicrosoftTeams)
        .expect("teams binding created");
    assert_eq!(
        teams_binding
            .metadata
            .get("service_url")
            .and_then(|v| v.as_str()),
        Some("https://smba.botframework.com/emea"),
        "blank service_url input must preserve installation's regional service_url"
    );

    // 8. F1 & F4: Regular company member sees ONLY `Link Your Chat Account` — NEVER private desk
    //    bindings, endpoint IDs, binding labels, `"Unknown desk"`, diagnostics, or `/ui/deliveries`;
    //    and CANNOT call manager POST mutations (`connect_whatsapp`, `create_binding`, `disconnect`).
    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    let member_html = messaging_page(
        member_ws,
        Query(MessagingQuery {
            company_id: Some(company_id),
        }),
    )
    .await
    .expect("member can view messaging page")
    .0;
    assert!(member_html.contains("Link Your Chat Account"));
    assert!(!member_html.contains("/disconnect"));
    assert!(!member_html.contains("/ui/deliveries"));
    assert!(!member_html.contains("messaging-diagnostics"));
    assert!(!member_html.contains("messaging-bindings"));
    assert!(!member_html.contains("9988776655"));
    assert!(!member_html.contains("Board Secret Phone"));
    assert!(!member_html.contains("Unknown desk"));

    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    assert!(matches!(
        connect_whatsapp(
            member_ws,
            Form(ConnectWhatsAppForm {
                company_id,
                display_name: "Member WA".into(),
                waba_id: "303030".into(),
                phone_number_id: "404040".into(),
                display_phone_number: None,
                access_token: SecretString::from("tok".to_string()),
                app_secret: SecretString::from("sec".to_string()),
                verify_token: SecretString::from("vt".to_string()),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    assert!(matches!(
        create_binding(
            member_ws,
            Form(CreateBindingForm {
                company_id,
                installation_id: inst_id.as_uuid(),
                channel_id: desk.id,
                external_endpoint_key: "505050".into(),
                display_label: "Unauth Bind".into(),
                delivery_policy: "reply_and_initiate".into(),
                service_url: None,
                consent_confirmed: Some("true".into()),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    assert!(matches!(
        disconnect_installation(
            member_ws,
            Path(inst_id.as_uuid()),
            Form(DisconnectForm { company_id }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));

    // Stranger cannot link identity onto Company A's installation either.
    let stranger_ws = build_workspace(&fixture, &persistence, fixture.stranger.id);
    assert!(matches!(
        link_identity(
            stranger_ws,
            Form(LinkIdentityForm {
                company_id,
                installation_id: inst_id.as_uuid(),
            }),
        )
        .await,
        Err(AppError::NotFound(_))
    ));

    // An active member gets a one-time code to send from their phone (finding 01 #2); nothing they
    // type is trusted as an account. The code is shown once, kept out of htmx history, no-store.
    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    let response = link_identity(
        member_ws,
        Form(LinkIdentityForm {
            company_id,
            installation_id: inst_id.as_uuid(),
        }),
    )
    .await
    .expect("member gets a link code");
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let (status, html) = response_text(response).await;
    assert_eq!(status, StatusCode::OK);
    let code_at = html.find("LINK-").expect("the page shows the code");
    let code = &html[code_at..code_at + "LINK-XXXXX-XXXXX".len()];
    assert!(
        crate::entities::transport::IdentityLinkCode::parse(code).is_some(),
        "{code}"
    );
    assert!(html.contains(r#"id="messaging-link-code" hx-history="false""#));
    assert!(
        html.contains("+14155550111"),
        "WhatsApp says which number to message"
    );

    // 9. Owner cleanly disconnects installation -> status becomes Revoked, and subsequent identity
    //    link against the revoked installation is cleanly refused with 400!
    let owner_ws = build_workspace(&fixture, &persistence, fixture.owner.id);
    let (status, _) = response_text(
        disconnect_installation(
            owner_ws,
            Path(inst_id.as_uuid()),
            Form(DisconnectForm { company_id }),
        )
        .await
        .expect("owner disconnect succeeds"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let inst_after = persistence
        .get_installation(company_id, inst_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(inst_after.status, InstallationStatus::Revoked);

    let member_ws = build_workspace(&fixture, &persistence, fixture.member.id);
    let (status, html) = response_text(
        link_identity(
            member_ws,
            Form(LinkIdentityForm {
                company_id,
                installation_id: inst_id.as_uuid(),
            }),
        )
        .await
        .expect("revoked installation link returns 400 error"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("role=\"alert\""));
}
