//! Microsoft Teams Bot Framework activity webhook route (`/webhooks/teams/messages`) built on
//! [`WebhookAdmissionGuard`].
//!
//! Verification order (03WM-C002):
//! 1. Cryptographically verify `Authorization: Bearer <jwt>` against cached Microsoft OpenID
//!    metadata + JWKS (`RS256`, `iss`, `aud`, `exp`, `nbf`) BEFORE parsing untrusted JSON or
//!    querying Postgres.
//! 2. Parse the Bot Framework activity JSON and enforce strict `serviceUrl` host allowlist
//!    validation (matching JWT `serviceurl` claim when present).
//! 3. Match `channelData.tenant.id` against the company's pinned active Teams installation and
//!    verify `claims.aud == installation.metadata.app_id`.
//! 4. Persist `message` and `invoke` (`adaptiveCard/action`) activities into `InboundEventInbox`
//!    atomically before returning `200 OK`.

use std::{collections::BTreeMap, sync::Arc};

use async_trait::async_trait;
use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, header},
    response::Response,
    routing::post,
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    adapters::{
        http::{
            app_state::AppState,
            routes::webhooks::guard::{
                VerifiedWebhookEvent, WebhookAdmissionGuard, WebhookRejection, WebhookVerifier,
            },
        },
        protocols::teams::{TeamsAppConfig, TeamsJwtVerifier, canonical_teams_tenant_id},
    },
    entities::{
        correlation::CorrelationId,
        transport::{ExternalEventKey, ExternalTenantKey, TransportKind},
    },
    transport::{
        AuthenticatedInboundEvent, InboundContentType, InboundEventPayload, SafeHeaderFacts,
    },
    use_cases::integration::InstallationPersistence,
};

pub fn router() -> Router<AppState> {
    Router::new().route("/webhooks/teams/messages", post(receive_messages))
}

/// Reusable Microsoft Teams Bot Framework verifier plugged into [`WebhookAdmissionGuard`].
pub struct TeamsWebhookVerifier {
    config: Arc<TeamsAppConfig>,
    jwt_verifier: TeamsJwtVerifier,
    installations: Arc<dyn InstallationPersistence>,
}

impl TeamsWebhookVerifier {
    pub fn new(
        config: Arc<TeamsAppConfig>,
        jwt_verifier: TeamsJwtVerifier,
        installations: Arc<dyn InstallationPersistence>,
    ) -> Self {
        Self {
            config,
            jwt_verifier,
            installations,
        }
    }
}

#[async_trait]
impl WebhookVerifier for TeamsWebhookVerifier {
    fn transport(&self) -> TransportKind {
        TransportKind::MicrosoftTeams
    }

    async fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, WebhookRejection> {
        // 1. Verify Bot Framework RS256 bearer JWT BEFORE parsing body JSON or querying Postgres.
        let auth_header = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let claims = self
            .jwt_verifier
            .verify_authorization_header(
                auth_header,
                self.config.app_id.as_deref(),
                now.timestamp(),
            )
            .await
            .map_err(|err| WebhookRejection::unauthorized(err.reason()))?;

        // 2. Parse activity JSON after JWT verification succeeds.
        let activity: Value = serde_json::from_slice(raw_body)
            .map_err(|_| WebhookRejection::bad_request("invalid_json"))?;

        // 3. Enforce strict `serviceUrl` host allowlist before persistence.
        let raw_service_url = activity
            .get("serviceUrl")
            .and_then(Value::as_str)
            .ok_or_else(|| WebhookRejection::bad_request("missing_service_url"))?;
        let normalized_service_url = self
            .config
            .validate_service_url(raw_service_url)
            .map_err(|_| WebhookRejection::forbidden("untrusted_service_url"))?;

        if let Some(claim_service_url) = claims.serviceurl.as_deref() {
            let normalized_claim = self
                .config
                .validate_service_url(claim_service_url)
                .map_err(|_| WebhookRejection::unauthorized("untrusted_jwt_service_url"))?;
            if normalized_claim != normalized_service_url {
                return Err(WebhookRejection::unauthorized("service_url_mismatch"));
            }
        }

        // 4. Pin `channelData.tenant.id` (canonical lowercase Entra UUID) against an active Teams
        // installation and fail-closed verify `claims.aud == installation.metadata.app_id`
        // (WM-P03-B1-R1-F1, WM-P03-B1-R1-F2).
        let raw_tenant_id = activity
            .pointer("/channelData/tenant/id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WebhookRejection::bad_request("missing_tenant_id"))?;
        let tenant_id = canonical_teams_tenant_id(raw_tenant_id)
            .map_err(|_| WebhookRejection::bad_request("invalid_tenant_id"))?;
        let tenant_key = ExternalTenantKey::parse(&tenant_id)
            .map_err(|_| WebhookRejection::bad_request("invalid_tenant_id"))?;

        let installation = self
            .installations
            .find_installation_by_tenant(TransportKind::MicrosoftTeams, &tenant_key)
            .await
            .map_err(|_| WebhookRejection::internal("installation_lookup_error"))?
            .filter(|inst| inst.is_usable())
            .ok_or_else(|| WebhookRejection::forbidden("unpinned_tenant"))?;

        let pinned_app_id = installation
            .metadata
            .get("app_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match pinned_app_id {
            Some(expected_app_id) if claims.aud == expected_app_id => {}
            Some(_) => return Err(WebhookRejection::unauthorized("audience_mismatch")),
            None if self.config.app_id.is_none() => {
                // Fail closed: neither deployment config nor installation pins an app_id.
                return Err(WebhookRejection::unauthorized("missing_pinned_app_id"));
            }
            None => {}
        }

        // 5. Build deterministic deduplication key and admit into `InboundEventInbox`.
        let activity_type = activity
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let raw_event_key = activity
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|id| format!("teams:{activity_type}:{id}"))
            .unwrap_or_else(|| {
                let hash = Sha256::digest(raw_body);
                format!("teams:{activity_type}:sha256:{hash:x}")
            });
        let external_event_key = ExternalEventKey::parse(raw_event_key)
            .map_err(|_| WebhookRejection::bad_request("invalid_event_key"))?;

        let payload = InboundEventPayload::parse(raw_body.to_vec())
            .map_err(|_| WebhookRejection::bad_request("payload_bounds"))?;

        let mut safe_headers = BTreeMap::new();
        safe_headers.insert("teams_activity_type".into(), activity_type.to_string());
        safe_headers.insert("teams_tenant_id".into(), tenant_id.to_string());
        safe_headers.insert("teams_service_url".into(), normalized_service_url);
        let headers_fact = SafeHeaderFacts::parse(safe_headers)
            .map_err(|_| WebhookRejection::internal("header_facts_bounds"))?;

        let content_type = InboundContentType::parse("application/json")
            .map_err(|_| WebhookRejection::internal("content_type_bounds"))?;

        Ok(VerifiedWebhookEvent::Admit(AuthenticatedInboundEvent {
            company_id: installation.company_id,
            transport: TransportKind::MicrosoftTeams,
            installation_id: Some(installation.id),
            external_event_key,
            content_type: Some(content_type),
            payload,
            safe_header_facts: headers_fact,
            correlation_id: CorrelationId::new(),
            received_at: now,
        }))
    }
}

async fn receive_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let guard = WebhookAdmissionGuard::new(
        state.inbound_event_inbox.clone(),
        state.inbound_event_wakeups.clone(),
        state.monitoring.clone(),
    );
    let verifier = TeamsWebhookVerifier::new(
        state.teams_config.clone(),
        state.teams_jwt_verifier.clone(),
        state.integration_installations.clone(),
    );
    guard.admit(&verifier, &headers, body).await
}
