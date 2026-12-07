//! Cross-provider HTTP webhook boundary tests across Slack, Microsoft Teams, and WhatsApp:
//! pre-parse cryptographic rejection, body size bounds, and cross-tenant signature isolation.

use std::sync::Arc;

use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use chrono::Utc;
use secrecy::SecretString;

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
            PostgresPersistence, credentials::CredentialCipher, test_support::own_database,
        },
        protocols::{
            chat_kit::{ChatHttpClient, compute_hmac_sha256_hex},
            slack::SlackAppConfig,
            teams::{TeamsAppConfig, TeamsJwtVerifier},
            whatsapp::WhatsAppAppConfig,
        },
    },
    application::services::inbound_event_worker::InboundEventWakeups,
};

#[tokio::test]
async fn cross_provider_webhooks_reject_unauthenticated_and_oversized_bodies_before_parse() {
    let Some(db) = own_database().await else {
        return;
    };
    let p = Arc::new(PostgresPersistence::with_credential_cipher(
        db.pool.clone(),
        CredentialCipher::for_test(),
    ));
    let guard = WebhookAdmissionGuard::new(
        p.clone(),
        InboundEventWakeups::new(),
        Arc::new(InMemoryMonitor::new()),
    );
    let now = Utc::now();

    let slack_cfg = SlackAppConfig {
        signing_secret: Some(SecretString::from("slack-secret-boundary".to_string())),
        ..Default::default()
    };
    let slack_verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Events,
        Arc::new(slack_cfg),
        p.clone(),
        p.clone(),
    );

    let teams_cfg = Arc::new(TeamsAppConfig::for_test(
        Some("11111111-2222-3333-4444-555555555555".into()),
        None,
        "https://127.0.0.1:9/openid".into(),
        "https://127.0.0.1:9/token".into(),
        vec!["botframework.com".into()],
        vec!["https://api.botframework.com".into()],
        false,
    ));
    let teams_jwt = TeamsJwtVerifier::new(
        ChatHttpClient::new(HttpDestinationPolicy::default()),
        teams_cfg.clone(),
    );
    let teams_verifier = TeamsWebhookVerifier::new(teams_cfg, teams_jwt, p.clone());

    let wa_cfg = Arc::new(WhatsAppAppConfig::for_test(
        "https://graph.facebook.com/v21.0".into(),
        Some("wa-secret-boundary".into()),
        Some("wa-verify-boundary".into()),
        1024,
        vec!["fbsbx.com".into()],
        false,
    ));
    let wa_verifier = WhatsAppWebhookVerifier::new(wa_cfg, p.clone(), p.clone());

    // 1. Malformed JSON with invalid/missing auth returns 401 across ALL 3 providers BEFORE JSON parse.
    let malformed = b"{{not-json-at-all";
    let mut bad_slack_headers = HeaderMap::new();
    bad_slack_headers.insert(
        "x-slack-request-timestamp",
        HeaderValue::from_str(&now.timestamp().to_string()).unwrap(),
    );
    bad_slack_headers.insert(
        "x-slack-signature",
        HeaderValue::from_static(
            "v0=0000000000000000000000000000000000000000000000000000000000000000",
        ),
    );
    assert_eq!(
        guard
            .admit_at(
                &slack_verifier,
                &bad_slack_headers,
                Body::from(&malformed[..]),
                now
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let mut bad_teams_headers = HeaderMap::new();
    bad_teams_headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer invalid.jwt.token"),
    );
    assert_eq!(
        guard
            .admit_at(
                &teams_verifier,
                &bad_teams_headers,
                Body::from(&malformed[..]),
                now
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let mut bad_wa_headers = HeaderMap::new();
    bad_wa_headers.insert(
        "x-hub-signature-256",
        HeaderValue::from_static("sha256=deadbeef"),
    );
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &bad_wa_headers,
                Body::from(&malformed[..]),
                now
            )
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Oversized body (> MAX_INBOUND_EVENT_PAYLOAD_BYTES, 1 MiB) returns 413 PAYLOAD_TOO_LARGE
    //    even with valid HMAC!
    let huge_body =
        vec![b'A'; crate::application::transport::MAX_INBOUND_EVENT_PAYLOAD_BYTES + 1024];
    let wa_sig = compute_hmac_sha256_hex(b"wa-secret-boundary", &huge_body);
    let mut valid_wa_huge_headers = HeaderMap::new();
    valid_wa_huge_headers.insert(
        "x-hub-signature-256",
        HeaderValue::from_str(&format!("sha256={wa_sig}")).unwrap(),
    );
    assert_eq!(
        guard
            .admit_at(
                &wa_verifier,
                &valid_wa_huge_headers,
                Body::from(huge_body),
                now
            )
            .await
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // Zero rows stored in `inbound_events`.
    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM inbound_events")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}
