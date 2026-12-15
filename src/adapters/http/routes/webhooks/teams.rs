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
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use chrono::{DateTime, Utc};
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
        protocols::teams::{
            TeamsAppConfig, TeamsJwtVerifier, canonical_teams_tenant_id,
            ingress::extract_aad_identity,
        },
    },
    application::ports::participant::ParticipantIdentityLinker,
    entities::{
        correlation::CorrelationId,
        transport::{ExternalEventKey, ExternalTenantKey, TransportKind},
    },
    transport::{
        AuthenticatedInboundEvent, InboundContentType, InboundEventPayload, SafeHeaderFacts,
        chat_kit::{UNLINKED_ACTOR_APPROVAL_HINT, identity_link::is_verified_linked_person},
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
    identities: Arc<dyn ParticipantIdentityLinker>,
}

impl TeamsWebhookVerifier {
    pub fn new(
        config: Arc<TeamsAppConfig>,
        jwt_verifier: TeamsJwtVerifier,
        installations: Arc<dyn InstallationPersistence>,
        identities: Arc<dyn ParticipantIdentityLinker>,
    ) -> Self {
        Self {
            config,
            jwt_verifier,
            installations,
            identities,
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
            .map_err(|err| {
                if err.is_unavailable() {
                    // The key host is down: a retryable status, so Teams redelivers.
                    WebhookRejection::unavailable(err.reason())
                } else {
                    WebhookRejection::unauthorized(err.reason())
                }
            })?;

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
        let raw_event_key = teams_event_key(&activity, activity_type, raw_body);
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

        let event = AuthenticatedInboundEvent {
            company_id: installation.company_id,
            transport: TransportKind::MicrosoftTeams,
            installation_id: Some(installation.id),
            external_event_key,
            content_type: Some(content_type),
            payload,
            safe_header_facts: headers_fact,
            correlation_id: CorrelationId::new(),
            received_at: now,
        };
        if activity_type == "invoke"
            && activity.get("name").and_then(Value::as_str) == Some("adaptiveCard/action")
        {
            // Universal Actions read the invoke response; an empty body shows the clicker an
            // error even though the click was recorded (finding 01 #12). Show the unlinked-actor
            // hint only to the clicker when their Entra identity is not linked to a verified
            // person principal (FXC-P01 D5); settlement authority stays in `settle_callback`.
            let actor_identity = extract_aad_identity(&tenant_id, &activity)
                .map_err(|_| WebhookRejection::bad_request("invalid_actor_identity"))?;
            let linked = is_verified_linked_person(
                self.identities.as_ref(),
                installation.company_id,
                &actor_identity,
            )
            .await
            .map_err(|_| WebhookRejection::unavailable("identity_lookup_error"))?;
            let response = if linked {
                card_action_acknowledgement()
            } else {
                card_action_message(UNLINKED_ACTOR_APPROVAL_HINT)
            };
            return Ok(VerifiedWebhookEvent::AdmitThenRespond(event, response));
        }
        Ok(VerifiedWebhookEvent::Admit(event))
    }
}

/// The invoke response for a stored `adaptiveCard/action`: settlement happens in the inbound
/// worker after this response, so it cannot say the choice was recorded (a non-reviewer's click
/// is refused there). The refreshed card shows the outcome (fix-review 2.4).
pub(crate) const CARD_ACTION_RECEIVED: &str = "Received. The card updates once your response is processed; if it does not change, your choice was not recorded.";

fn card_action_acknowledgement() -> Response {
    card_action_message(CARD_ACTION_RECEIVED)
}

fn card_action_message(text: &str) -> Response {
    (
        StatusCode::OK,
        Json(json!({
            "statusCode": 200,
            "type": "application/vnd.microsoft.activity.message",
            "value": text,
        })),
    )
        .into_response()
}

/// The inbound dedup key of one activity. Teams activity IDs are unique only within their
/// conversation (message IDs are millisecond timestamps), so the key is scoped by a digest of the
/// conversation ID: two channels of one tenant posting in the same millisecond stay distinct
/// (finding 01 #9). An activity without an ID is keyed by its body digest.
fn teams_event_key(activity: &Value, activity_type: &str, raw_body: &[u8]) -> String {
    let Some(id) = activity
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        let hash = Sha256::digest(raw_body);
        return format!("teams:{activity_type}:sha256:{hash:x}");
    };
    let conversation = activity
        .pointer("/conversation/id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let digest = Sha256::digest(conversation.as_bytes());
    let scope = digest
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("teams:{activity_type}:{scope}:{id}")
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
        state.participant_identities.clone(),
    );
    guard.admit(&verifier, &headers, body).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::teams_event_key;

    #[test]
    fn teams_event_key_is_scoped_to_the_conversation() {
        let in_a = json!({ "id": "1700000000123", "conversation": { "id": "19:a@thread.tacv2" } });
        let in_b = json!({ "id": "1700000000123", "conversation": { "id": "19:b@thread.tacv2" } });

        let key_a = teams_event_key(&in_a, "message", b"a");
        let key_b = teams_event_key(&in_b, "message", b"b");

        assert_ne!(
            key_a, key_b,
            "same activity ID in two conversations must not collide"
        );
        assert_eq!(key_a, teams_event_key(&in_a, "message", b"redelivery"));
        assert!(key_a.starts_with("teams:message:") && key_a.ends_with(":1700000000123"));
    }
}
