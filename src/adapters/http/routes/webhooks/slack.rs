//! Slack Events API (`/webhooks/slack/events`) and Interactivity (`/webhooks/slack/interactions`)
//! HTTP webhook routes built on [`WebhookAdmissionGuard`].
//!
//! - Verifies `X-Slack-Signature` (`v0=<hmac-sha256>`) and `X-Slack-Request-Timestamp` (±5 min)
//!   before admitting any payload.
//! - Handles `url_verification` challenges safely without touching tenant state or `inbound_events`.
//! - Persists verified events and interactions durably into `InboundEventInbox` before `200 OK`.

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use chrono::{DateTime, Utc};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            routes::webhooks::guard::{
                VerifiedWebhookEvent, WebhookAdmissionGuard, WebhookRejection, WebhookVerifier,
            },
        },
        protocols::{
            chat_kit::{verify_hmac_sha256_hex, verify_replay_timestamp},
            slack::{SlackAppConfig, ingress::extract_interaction_json},
        },
    },
    entities::{
        correlation::CorrelationId,
        transport::{
            ExternalEventKey, ExternalTenantKey, IntegrationCredentialKind, TransportKind,
        },
    },
    transport::{
        AuthenticatedInboundEvent, InboundContentType, InboundEventPayload, SafeHeaderFacts,
    },
    use_cases::integration::{
        CredentialScope, InstallationCredentialStore, InstallationPersistence,
    },
};

const SIGNATURE_HEADER: &str = "x-slack-signature";
const TIMESTAMP_HEADER: &str = "x-slack-request-timestamp";
const RETRY_NUM_HEADER: &str = "x-slack-retry-num";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/webhooks/slack/events", post(receive_events))
        .route("/webhooks/slack/interactions", post(receive_interactions))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlackWebhookEndpoint {
    Events,
    Interactions,
}

impl SlackWebhookEndpoint {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Events => "events",
            Self::Interactions => "interactions",
        }
    }
}

/// Reusable Slack webhook verifier plugged into [`WebhookAdmissionGuard`].
pub struct SlackWebhookVerifier {
    endpoint: SlackWebhookEndpoint,
    config: Arc<SlackAppConfig>,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
}

impl SlackWebhookVerifier {
    pub fn new(
        endpoint: SlackWebhookEndpoint,
        config: Arc<SlackAppConfig>,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
    ) -> Self {
        Self {
            endpoint,
            config,
            installations,
            credentials,
        }
    }
}

#[async_trait]
impl WebhookVerifier for SlackWebhookVerifier {
    fn transport(&self) -> TransportKind {
        TransportKind::Slack
    }

    async fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, WebhookRejection> {
        // 1. Require signature + replay timestamp headers and verify replay window BEFORE parsing.
        let sig_header = headers
            .get(SIGNATURE_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| WebhookRejection::unauthorized("missing_signature"))?;
        let expected_hex = sig_header
            .strip_prefix("v0=")
            .ok_or_else(|| WebhookRejection::unauthorized("invalid_signature_format"))?;

        let ts_str = headers
            .get(TIMESTAMP_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| WebhookRejection::unauthorized("missing_timestamp"))?;
        let ts_secs: i64 = ts_str
            .trim()
            .parse()
            .map_err(|_| WebhookRejection::unauthorized("invalid_timestamp"))?;

        if verify_replay_timestamp(ts_secs, now.timestamp(), self.config.webhook_max_age_secs)
            .is_err()
        {
            return Err(WebhookRejection::unauthorized("stale_timestamp"));
        }

        // Build Slack signing base string: `v0:<timestamp>:<raw_body>`.
        let mut basestring = Vec::with_capacity(4 + ts_str.len() + raw_body.len());
        basestring.extend_from_slice(b"v0:");
        basestring.extend_from_slice(ts_str.trim().as_bytes());
        basestring.push(b':');
        basestring.extend_from_slice(raw_body);

        // 2. When the deployment-level Slack App signing secret is configured, verify HMAC-SHA256
        // BEFORE parsing any JSON/form payload or querying Postgres (WM-P02-B1-R1-F2).
        let app_verified = if let Some(app_secret) = &self.config.signing_secret {
            if !verify_hmac_sha256_hex(
                app_secret.expose_secret().as_bytes(),
                &basestring,
                expected_hex,
            ) {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            }
            true
        } else {
            false
        };

        // 3. Parse envelope minimally. When falling back to per-installation signing secrets
        // (`app_verified == false`), map any pre-HMAC parse/tenant failure to 401 Unauthorized.
        let parsed: Value = match self.endpoint {
            SlackWebhookEndpoint::Events => serde_json::from_slice(raw_body).map_err(|_| {
                if app_verified {
                    WebhookRejection::bad_request("invalid_json")
                } else {
                    WebhookRejection::unauthorized("invalid_signature")
                }
            })?,
            SlackWebhookEndpoint::Interactions => {
                extract_interaction_json(raw_body).map_err(|_| {
                    if app_verified {
                        WebhookRejection::bad_request("invalid_interaction_payload")
                    } else {
                        WebhookRejection::unauthorized("invalid_signature")
                    }
                })?
            }
        };

        let team_id = match self.endpoint {
            SlackWebhookEndpoint::Events => parsed
                .get("team_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
            SlackWebhookEndpoint::Interactions => parsed
                .pointer("/team/id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned),
        };

        let installation = match team_id.as_deref() {
            Some(tid) => {
                let tenant_key = ExternalTenantKey::parse(tid).map_err(|_| {
                    if app_verified {
                        WebhookRejection::bad_request("invalid_team_id")
                    } else {
                        WebhookRejection::unauthorized("invalid_signature")
                    }
                })?;
                self.installations
                    .find_installation_by_tenant(TransportKind::Slack, &tenant_key)
                    .await
                    .map_err(|_| WebhookRejection::internal("installation_lookup_error"))?
            }
            None => None,
        };

        // 4. If no app-level secret was configured, verify against the installation's stored
        // `WebhookSigningSecret` (refusing unknown workspaces as 401 before revealing status).
        if !app_verified {
            let Some(inst) = installation.as_ref() else {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            };
            let per_install = self
                .credentials
                .read_credential(&CredentialScope {
                    company_id: inst.company_id,
                    installation_id: inst.id,
                    transport: TransportKind::Slack,
                    kind: IntegrationCredentialKind::WebhookSigningSecret,
                })
                .await
                .map_err(|_| WebhookRejection::internal("credential_read_error"))?
                .ok_or_else(|| WebhookRejection::unauthorized("missing_signing_secret"))?;
            if !verify_hmac_sha256_hex(
                per_install.expose_secret().as_bytes(),
                &basestring,
                expected_hex,
            ) {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            }
        }

        // 4. Safe `url_verification` handshake without writing `inbound_events` or tenant state.
        if self.endpoint == SlackWebhookEndpoint::Events
            && parsed.get("type").and_then(Value::as_str) == Some("url_verification")
        {
            let challenge = parsed
                .get("challenge")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty() && c.len() <= 512)
                .ok_or_else(|| WebhookRejection::bad_request("missing_challenge"))?;
            let response =
                (StatusCode::OK, Json(json!({ "challenge": challenge }))).into_response();
            return Ok(VerifiedWebhookEvent::Challenge(response));
        }

        // 5. Tenant lookup: refuse unknown or inactive workspaces.
        let Some(installation) = installation.filter(|inst| inst.is_usable()) else {
            return Err(WebhookRejection::not_found("unknown_workspace"));
        };

        let event_key = derive_event_key(self.endpoint, &parsed, raw_body)?;
        let payload = InboundEventPayload::parse(raw_body.to_vec())
            .map_err(|_| WebhookRejection::bad_request("invalid_payload_bounds"))?;

        let content_type = headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| InboundContentType::parse(v).ok());

        let mut facts = BTreeMap::new();
        facts.insert(
            "slack_endpoint".to_string(),
            self.endpoint.as_str().to_string(),
        );
        if let Some(retry_num) = headers
            .get(RETRY_NUM_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty() && v.len() <= 16)
        {
            facts.insert("slack_retry_num".to_string(), retry_num.to_string());
        }
        let safe_header_facts = SafeHeaderFacts::parse(facts)
            .map_err(|_| WebhookRejection::internal("invalid_header_facts"))?;

        Ok(VerifiedWebhookEvent::Admit(AuthenticatedInboundEvent {
            transport: TransportKind::Slack,
            company_id: installation.company_id,
            installation_id: Some(installation.id),
            external_event_key: event_key,
            correlation_id: CorrelationId::new(),
            payload,
            content_type,
            safe_header_facts,
            received_at: now,
        }))
    }
}

fn derive_event_key(
    endpoint: SlackWebhookEndpoint,
    parsed: &Value,
    raw_body: &[u8],
) -> Result<ExternalEventKey, WebhookRejection> {
    let digest = format!("{:x}", Sha256::digest(raw_body));
    let short_hash = &digest[..24];
    let raw_key = match endpoint {
        SlackWebhookEndpoint::Events => parsed
            .get("event_id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|id| format!("slack-ev:{id}"))
            .unwrap_or_else(|| format!("slack-ev:{short_hash}")),
        SlackWebhookEndpoint::Interactions => {
            let anchor = parsed
                .pointer("/actions/0/action_ts")
                .or_else(|| parsed.get("trigger_id"))
                .or_else(|| parsed.pointer("/view/hash"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("ix");
            format!("slack-ix:{anchor}:{short_hash}")
        }
    };
    ExternalEventKey::parse(raw_key).map_err(|_| WebhookRejection::bad_request("invalid_event_key"))
}

async fn receive_events(State(state): State<AppState>, headers: HeaderMap, body: Body) -> Response {
    let verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Events,
        state.slack_config.clone(),
        state.integration_installations.clone(),
        state.integration_credentials.clone(),
    );
    let guard = WebhookAdmissionGuard::new(
        state.inbound_event_inbox.clone(),
        state.inbound_event_wakeups.clone(),
        state.monitoring.clone(),
    );
    guard.admit(&verifier, &headers, body).await
}

async fn receive_interactions(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let verifier = SlackWebhookVerifier::new(
        SlackWebhookEndpoint::Interactions,
        state.slack_config.clone(),
        state.integration_installations.clone(),
        state.integration_credentials.clone(),
    );
    let guard = WebhookAdmissionGuard::new(
        state.inbound_event_inbox.clone(),
        state.inbound_event_wakeups.clone(),
        state.monitoring.clone(),
    );
    guard.admit(&verifier, &headers, body).await
}
