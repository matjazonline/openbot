//! WhatsApp Business (Meta Cloud API) webhook routes (`GET` & `POST /webhooks/whatsapp`) built
//! on [`WebhookAdmissionGuard`].
//!
//! - `GET /webhooks/whatsapp`: constant-time `hub.verify_token` verification answering
//!   `hub.challenge` as `text/plain` without touching tenant state.
//! - `POST /webhooks/whatsapp`: verifies `X-Hub-Signature-256` (`sha256=<hex>`) BEFORE parsing
//!   JSON when deployment `WHATSAPP_APP_SECRET` is configured (or fail-closed 401 on pre-HMAC
//!   errors when using per-installation `WebhookSigningSecret`), pins `waba_id` to an active
//!   WhatsApp installation, deduplicates redeliveries by `(phone_number_id, wamid)`, and persists
//!   durably into `InboundEventInbox` before returning `200 OK`.

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            routes::webhooks::guard::{
                VerifiedWebhookEvent, WebhookAdmissionGuard, WebhookRejection, WebhookVerifier,
            },
        },
        protocols::{
            chat_kit::verify_hmac_sha256_hex,
            whatsapp::{WhatsAppAppConfig, validate_whatsapp_numeric_id},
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

const SIGNATURE_HEADER: &str = "x-hub-signature-256";
const MAX_WHATSAPP_BATCH_ITEMS: usize = 256;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/webhooks/whatsapp",
        get(verify_hub_challenge).post(receive_webhook),
    )
}

#[derive(Deserialize)]
pub struct WhatsAppHubQuery {
    #[serde(rename = "hub.mode", default)]
    pub mode: Option<String>,
    #[serde(rename = "hub.verify_token", default)]
    pub verify_token: Option<String>,
    #[serde(rename = "hub.challenge", default)]
    pub challenge: Option<String>,
    /// Optional WABA ID query parameter for multi-tenant per-installation verify token lookup.
    #[serde(default)]
    pub waba_id: Option<String>,
}

/// Evaluates a Meta `GET /webhooks/whatsapp` hub challenge using constant-time token comparison.
pub async fn handle_hub_challenge(
    config: &WhatsAppAppConfig,
    installations: &dyn InstallationPersistence,
    credentials: &dyn InstallationCredentialStore,
    query: &WhatsAppHubQuery,
) -> Response {
    if query.mode.as_deref() != Some("subscribe") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(provided_token) = query
        .verify_token
        .as_deref()
        .filter(|t| !t.is_empty() && t.len() <= 512)
    else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let Some(challenge) = query
        .challenge
        .as_deref()
        .filter(|c| !c.is_empty() && c.len() <= 512 && c.bytes().all(|b| b.is_ascii_graphic()))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let mut matched = false;
    if let Some(expected) = &config.verify_token {
        matched = constant_time_str_eq(provided_token, expected.expose_secret());
    }
    if !matched
        && let Some(raw_waba) = query.waba_id.as_deref()
        && let Ok(valid_waba) = validate_whatsapp_numeric_id("waba_id", raw_waba)
        && let Ok(tenant_key) = ExternalTenantKey::parse(&valid_waba)
        && let Ok(Some(inst)) = installations
            .find_installation_by_tenant(TransportKind::WhatsApp, &tenant_key)
            .await
        && inst.is_usable()
        && let Ok(Some(stored)) = credentials
            .read_credential(&CredentialScope {
                company_id: inst.company_id,
                installation_id: inst.id,
                transport: TransportKind::WhatsApp,
                kind: IntegrationCredentialKind::WebhookVerifyToken,
            })
            .await
    {
        matched = constant_time_str_eq(provided_token, stored.expose_secret());
    }

    if !matched {
        return StatusCode::FORBIDDEN.into_response();
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        challenge.to_string(),
    )
        .into_response()
}

fn constant_time_str_eq(a: &str, b: &str) -> bool {
    // Compare SHA-256 digests in constant time so even token length does not leak.
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    bool::from(ha.as_slice().ct_eq(hb.as_slice()))
}

/// Reusable WhatsApp webhook verifier plugged into [`WebhookAdmissionGuard`].
pub struct WhatsAppWebhookVerifier {
    config: Arc<WhatsAppAppConfig>,
    installations: Arc<dyn InstallationPersistence>,
    credentials: Arc<dyn InstallationCredentialStore>,
}

impl WhatsAppWebhookVerifier {
    pub fn new(
        config: Arc<WhatsAppAppConfig>,
        installations: Arc<dyn InstallationPersistence>,
        credentials: Arc<dyn InstallationCredentialStore>,
    ) -> Self {
        Self {
            config,
            installations,
            credentials,
        }
    }
}

#[async_trait]
impl WebhookVerifier for WhatsAppWebhookVerifier {
    fn transport(&self) -> TransportKind {
        TransportKind::WhatsApp
    }

    async fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, WebhookRejection> {
        // 1. Require `X-Hub-Signature-256: sha256=<hex>` header before parsing anything.
        let sig_header = headers
            .get(SIGNATURE_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| WebhookRejection::unauthorized("missing_signature"))?;
        let expected_hex = sig_header
            .strip_prefix("sha256=")
            .ok_or_else(|| WebhookRejection::unauthorized("invalid_signature_format"))?;

        // 2. When deployment-level `WHATSAPP_APP_SECRET` is configured, verify HMAC-SHA256 BEFORE
        //    parsing JSON or querying Postgres (03WM-C002).
        let app_verified = if let Some(app_secret) = &self.config.app_secret {
            if !verify_hmac_sha256_hex(
                app_secret.expose_secret().as_bytes(),
                raw_body,
                expected_hex,
            ) {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            }
            true
        } else {
            false
        };

        // 3. Parse Meta webhook JSON. When falling back to per-installation app secrets, map any
        //    pre-HMAC parse/tenant failure to 401 Unauthorized to avoid pre-auth oracles.
        let parsed: Value = serde_json::from_slice(raw_body).map_err(|_| {
            if app_verified {
                WebhookRejection::bad_request("invalid_json")
            } else {
                WebhookRejection::unauthorized("invalid_signature")
            }
        })?;

        let entries = parsed
            .get("entry")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
            .ok_or_else(|| {
                if app_verified {
                    WebhookRejection::bad_request("missing_entries")
                } else {
                    WebhookRejection::unauthorized("invalid_signature")
                }
            })?;

        // Extract and validate every entry's WABA ID up front.
        let mut entry_waba_ids = Vec::with_capacity(entries.len());
        for entry in entries {
            let waba_id = entry
                .get("id")
                .and_then(Value::as_str)
                .and_then(|raw| validate_whatsapp_numeric_id("waba_id", raw).ok())
                .ok_or_else(|| {
                    if app_verified {
                        WebhookRejection::bad_request("missing_waba_id")
                    } else {
                        WebhookRejection::unauthorized("invalid_signature")
                    }
                })?;
            entry_waba_ids.push(waba_id);
        }

        // 4. Per-installation `WebhookSigningSecret` verification when deployment secret is unset.
        // All entries in a single per-installation-signed webhook must belong to the verified WABA.
        let mut verified_waba_install: Option<crate::entities::transport::IntegrationInstallation> =
            None;
        if !app_verified {
            let first_waba = &entry_waba_ids[0];
            if entry_waba_ids.iter().any(|id| id != first_waba) {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            }
            let tenant_key = ExternalTenantKey::parse(first_waba)
                .map_err(|_| WebhookRejection::unauthorized("invalid_signature"))?;
            let installation = self
                .installations
                .find_installation_by_tenant(TransportKind::WhatsApp, &tenant_key)
                .await
                .map_err(|_| WebhookRejection::internal("installation_lookup_error"))?;
            let Some(inst) = installation.filter(|i| i.is_usable()) else {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            };
            let secret = self
                .credentials
                .read_credential(&CredentialScope {
                    company_id: inst.company_id,
                    installation_id: inst.id,
                    transport: TransportKind::WhatsApp,
                    kind: IntegrationCredentialKind::WebhookSigningSecret,
                })
                .await
                .map_err(|_| WebhookRejection::internal("credential_read_error"))?
                .ok_or_else(|| WebhookRejection::unauthorized("missing_signing_secret"))?;
            if !verify_hmac_sha256_hex(secret.expose_secret().as_bytes(), raw_body, expected_hex) {
                return Err(WebhookRejection::unauthorized("invalid_signature"));
            }
            verified_waba_install = Some(inst);
        }

        // 5. Fan out every entry -> change -> message / status into normalized single-item
        //    `AuthenticatedInboundEvent` records with deterministic per-item dedup keys
        //    (WM-P04-B1-R1-F1).
        let content_type = InboundContentType::parse("application/json")
            .map_err(|_| WebhookRejection::internal("content_type_bounds"))?;
        let mut events: Vec<AuthenticatedInboundEvent> = Vec::new();
        let mut known_install_count = 0usize;

        for (entry, waba_id) in entries.iter().zip(entry_waba_ids.iter()) {
            let installation = if let Some(inst) = verified_waba_install.as_ref() {
                inst.clone()
            } else {
                let tenant_key = ExternalTenantKey::parse(waba_id)
                    .map_err(|_| WebhookRejection::bad_request("invalid_waba_id"))?;
                let found = self
                    .installations
                    .find_installation_by_tenant(TransportKind::WhatsApp, &tenant_key)
                    .await
                    .map_err(|_| WebhookRejection::internal("installation_lookup_error"))?
                    .filter(|i| i.is_usable());
                let Some(inst) = found else {
                    continue;
                };
                inst
            };
            known_install_count += 1;

            let Some(changes) = entry.get("changes").and_then(Value::as_array) else {
                continue;
            };
            for change in changes {
                let field = change
                    .get("field")
                    .and_then(Value::as_str)
                    .unwrap_or("messages");
                let Some(value) = change.get("value") else {
                    continue;
                };
                let phone_number_id = value
                    .pointer("/metadata/phone_number_id")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let metadata = value.get("metadata").cloned().unwrap_or(Value::Null);

                if let Some(messages) = value.get("messages").and_then(Value::as_array) {
                    for msg in messages {
                        if events.len() >= MAX_WHATSAPP_BATCH_ITEMS {
                            return Err(WebhookRejection::bad_request("batch_too_large"));
                        }
                        let single_json = serde_json::json!({
                            "object": "whatsapp_business_account",
                            "entry": [{
                                "id": waba_id,
                                "changes": [{
                                    "field": field,
                                    "value": {
                                        "messaging_product": "whatsapp",
                                        "metadata": metadata,
                                        "messages": [msg],
                                    }
                                }]
                            }]
                        });
                        let item_bytes = serde_json::to_vec(&single_json)
                            .map_err(|_| WebhookRejection::internal("serialize_item_error"))?;
                        let raw_event_key = msg
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|wamid| format!("wa:{phone_number_id}:msg:{wamid}"))
                            .unwrap_or_else(|| {
                                let digest = Sha256::digest(&item_bytes);
                                format!("wa:{phone_number_id}:msg-sha256:{digest:x}")
                            });
                        events.push(build_whatsapp_inbound_event(
                            &installation,
                            waba_id,
                            phone_number_id,
                            raw_event_key,
                            item_bytes,
                            content_type.clone(),
                            now,
                        )?);
                    }
                }

                if let Some(statuses) = value.get("statuses").and_then(Value::as_array) {
                    for status_obj in statuses {
                        if events.len() >= MAX_WHATSAPP_BATCH_ITEMS {
                            return Err(WebhookRejection::bad_request("batch_too_large"));
                        }
                        let single_json = serde_json::json!({
                            "object": "whatsapp_business_account",
                            "entry": [{
                                "id": waba_id,
                                "changes": [{
                                    "field": field,
                                    "value": {
                                        "messaging_product": "whatsapp",
                                        "metadata": metadata,
                                        "statuses": [status_obj],
                                    }
                                }]
                            }]
                        });
                        let item_bytes = serde_json::to_vec(&single_json)
                            .map_err(|_| WebhookRejection::internal("serialize_item_error"))?;
                        let raw_event_key = status_obj
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|wamid| {
                                let status_str = status_obj
                                    .get("status")
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown");
                                format!("wa:{phone_number_id}:status:{wamid}:{status_str}")
                            })
                            .unwrap_or_else(|| {
                                let digest = Sha256::digest(&item_bytes);
                                format!("wa:{phone_number_id}:status-sha256:{digest:x}")
                            });
                        events.push(build_whatsapp_inbound_event(
                            &installation,
                            waba_id,
                            phone_number_id,
                            raw_event_key,
                            item_bytes,
                            content_type.clone(),
                            now,
                        )?);
                    }
                }
            }
        }

        if known_install_count == 0 {
            return Err(WebhookRejection::not_found("unknown_waba"));
        }

        Ok(VerifiedWebhookEvent::AdmitBatch(events))
    }
}

fn build_whatsapp_inbound_event(
    installation: &crate::entities::transport::IntegrationInstallation,
    waba_id: &str,
    phone_number_id: &str,
    raw_event_key: String,
    item_bytes: Vec<u8>,
    content_type: InboundContentType,
    now: DateTime<Utc>,
) -> Result<AuthenticatedInboundEvent, WebhookRejection> {
    let external_event_key = ExternalEventKey::parse(raw_event_key)
        .map_err(|_| WebhookRejection::bad_request("invalid_event_key"))?;
    let payload = InboundEventPayload::parse(item_bytes)
        .map_err(|_| WebhookRejection::bad_request("payload_bounds"))?;
    let mut safe_headers = BTreeMap::new();
    safe_headers.insert("whatsapp_waba_id".into(), waba_id.to_string());
    safe_headers.insert(
        "whatsapp_phone_number_id".into(),
        phone_number_id.to_string(),
    );
    let safe_header_facts = SafeHeaderFacts::parse(safe_headers)
        .map_err(|_| WebhookRejection::internal("header_facts_bounds"))?;
    Ok(AuthenticatedInboundEvent {
        company_id: installation.company_id,
        transport: TransportKind::WhatsApp,
        installation_id: Some(installation.id),
        external_event_key,
        content_type: Some(content_type),
        payload,
        safe_header_facts,
        correlation_id: CorrelationId::new(),
        received_at: now,
    })
}

async fn verify_hub_challenge(
    State(state): State<AppState>,
    Query(query): Query<WhatsAppHubQuery>,
) -> Response {
    handle_hub_challenge(
        &state.whatsapp_config,
        state.integration_installations.as_ref(),
        state.integration_credentials.as_ref(),
        &query,
    )
    .await
}

async fn receive_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let guard = WebhookAdmissionGuard::new(
        state.inbound_event_inbox.clone(),
        state.inbound_event_wakeups.clone(),
        state.monitoring.clone(),
    );
    let verifier = WhatsAppWebhookVerifier::new(
        state.whatsapp_config.clone(),
        state.integration_installations.clone(),
        state.integration_credentials.clone(),
    );
    guard.admit(&verifier, &headers, body).await
}
