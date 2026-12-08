//! Fail-closed inbound webhook ingress service (`ET-P02-D3`).
//!
//! Enforces strict validation order before writing to `workflow_webhook_deliveries`:
//! 1. Hard raw body cap (1 MiB) and non-empty check
//! 2. Active endpoint lookup + `CompanyExecutionPolicy` check (uniform `401` zero-disclosure)
//! 3. Constant-time HMAC verification against primary & non-expired secondary secrets (`401`)
//! 4. Per-trigger `max_payload_bytes` cap (`413`)
//! 5. Pre-JSON-parse per-trigger `WebhookIngressRateLimiter` (`429`)
//! 6. JSON parse + deferred `LinearSha256` JSON timestamp validation (`400` / `401`)
//! 7. Deterministic `idempotency_key` derivation + atomic inbox store + wakeup + idempotent `202`

use std::sync::Arc;
use std::time::Instant;

use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

use crate::adapters::webhooks::rate_limit::WebhookIngressRateLimiter;
use crate::adapters::webhooks::verifiers::{
    encode_hex, validate_deferred_json_timestamp, verifier_for,
};
use crate::application::transport::{
    InboundContentType, InboundEventPayload, InboundPayloadDigest, InboundPayloadError,
    SafeHeaderFacts,
};
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, LiveCompanyExecutionPolicy,
};
use crate::application::workflow::webhook_trigger::{
    AuthenticatedWebhookDelivery, MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES, WebhookDeliveryIdempotencyKey,
    WebhookDeliveryInbox, WebhookDeliveryStoreOutcome, WebhookIngressStore,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::monitoring::MonitoringService;
use crate::domain::workflow::webhook_filter::extract_idempotency_key_at;

/// Uniform non-disclosing 401 body returned on unknown endpoints, paused triggers, sandbox
/// companies, invalid signatures, or expired timestamps.
const UNIFORM_AUTH_FAILURE_MESSAGE: &str = "Webhook verification failed";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WebhookIngressBody {
    pub accepted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<uuid::Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookIngressOutcome {
    pub status: StatusCode,
    pub body: WebhookIngressBody,
}

impl WebhookIngressOutcome {
    fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            body: WebhookIngressBody {
                accepted: false,
                delivery_id: None,
                duplicate: None,
                error: Some(UNIFORM_AUTH_FAILURE_MESSAGE),
            },
        }
    }

    fn error(status: StatusCode, error: &'static str) -> Self {
        Self {
            status,
            body: WebhookIngressBody {
                accepted: false,
                delivery_id: None,
                duplicate: None,
                error: Some(error),
            },
        }
    }

    fn accepted(delivery_id: uuid::Uuid, duplicate: bool) -> Self {
        Self {
            status: StatusCode::ACCEPTED,
            body: WebhookIngressBody {
                accepted: true,
                delivery_id: Some(delivery_id),
                duplicate: duplicate.then_some(true),
                error: None,
            },
        }
    }
}

pub struct WebhookIngressService<S, P = LiveCompanyExecutionPolicy> {
    store: S,
    policy: P,
    rate_limiter: Arc<WebhookIngressRateLimiter>,
    wakeups: Arc<Notify>,
    monitoring: Option<Arc<dyn MonitoringService>>,
}

impl<S> WebhookIngressService<S, LiveCompanyExecutionPolicy>
where
    S: WebhookIngressStore + WebhookDeliveryInbox,
{
    pub fn new(store: S, wakeups: Arc<Notify>) -> Self {
        Self {
            store,
            policy: LiveCompanyExecutionPolicy,
            rate_limiter: Arc::new(WebhookIngressRateLimiter::new()),
            wakeups,
            monitoring: None,
        }
    }
}

impl<S, P> WebhookIngressService<S, P>
where
    S: WebhookIngressStore + WebhookDeliveryInbox,
    P: CompanyExecutionPolicy,
{
    pub fn with_policy<P2: CompanyExecutionPolicy>(
        self,
        policy: P2,
    ) -> WebhookIngressService<S, P2> {
        WebhookIngressService {
            store: self.store,
            policy,
            rate_limiter: self.rate_limiter,
            wakeups: self.wakeups,
            monitoring: self.monitoring,
        }
    }

    pub fn with_rate_limiter(mut self, rate_limiter: Arc<WebhookIngressRateLimiter>) -> Self {
        self.rate_limiter = rate_limiter;
        self
    }

    pub fn with_monitoring(mut self, monitoring: Arc<dyn MonitoringService>) -> Self {
        self.monitoring = Some(monitoring);
        self
    }

    pub async fn handle_delivery(
        &self,
        company_slug: &str,
        endpoint_key: &str,
        headers: &HeaderMap,
        raw_body: Vec<u8>,
        now: DateTime<Utc>,
    ) -> WebhookIngressOutcome {
        // 1. Bounded raw payload check (empty -> 400, >1 MiB -> 413) before any DB lookup.
        let payload = match InboundEventPayload::parse(raw_body) {
            Ok(payload) => payload,
            Err(InboundPayloadError::Empty) => {
                return WebhookIngressOutcome::error(
                    StatusCode::BAD_REQUEST,
                    "Webhook payload must not be empty",
                );
            }
            Err(InboundPayloadError::TooLarge { .. }) => {
                return WebhookIngressOutcome::error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Webhook payload exceeds maximum allowed size",
                );
            }
        };

        if company_slug.trim().is_empty()
            || endpoint_key.len() < 32
            || endpoint_key.len() > 128
            || !endpoint_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            self.inc_counter(
                "webhook_signature_failed_total",
                &[("reason", "unknown_endpoint")],
            );
            return WebhookIngressOutcome::unauthorized();
        }

        // 2. Resolve active endpoint + sandbox execution policy (uniform 401 zero-disclosure).
        let endpoint = match self
            .store
            .resolve_active_endpoint(company_slug, endpoint_key)
            .await
        {
            Ok(Some(endpoint)) => endpoint,
            Ok(None) => {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[("reason", "unknown_or_inactive")],
                );
                return WebhookIngressOutcome::unauthorized();
            }
            Err(error) => {
                tracing::error!(error = %error, "Failed to resolve webhook trigger endpoint");
                return WebhookIngressOutcome::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal webhook ingress error",
                );
            }
        };

        match self
            .policy
            .allows_external_triggers(endpoint.company_id)
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[("reason", "sandbox_blocked")],
                );
                return WebhookIngressOutcome::unauthorized();
            }
            Err(error) => {
                tracing::error!(error = %error, "Failed to evaluate company execution policy");
                return WebhookIngressOutcome::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal webhook ingress error",
                );
            }
        }

        // 3. Constant-time HMAC verification against primary & non-expired secondary secrets.
        let mut secrets = Vec::with_capacity(2);
        secrets.push(&endpoint.primary_secret);
        if let Some(ref secondary) = endpoint.secondary_secret {
            secrets.push(secondary);
        }
        let verifier = verifier_for(endpoint.verifier_kind);
        let verified = match verifier.verify(
            headers,
            payload.as_bytes(),
            &secrets,
            &endpoint.verifier_config,
            now,
        ) {
            Ok(verified) => verified,
            Err(err) => {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[
                        ("scheme", endpoint.verifier_kind.as_str()),
                        ("reason", err.metric_reason()),
                    ],
                );
                return WebhookIngressOutcome::unauthorized();
            }
        };

        // 4. Per-trigger max_payload_bytes enforcement before JSON parse or inbox write.
        if payload.len() > endpoint.max_payload_bytes {
            return WebhookIngressOutcome::error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Webhook payload exceeds trigger size limit",
            );
        }

        // 5. Pre-JSON-parse per-trigger ingress rate limiter (429 Too Many Requests).
        if !self.rate_limiter.allow(
            endpoint.trigger_id,
            endpoint.max_runs_per_minute,
            Instant::now(),
        ) {
            self.inc_counter(
                "webhook_triggers_rate_limited_total",
                &[("stage", "ingress")],
            );
            return WebhookIngressOutcome::error(
                StatusCode::TOO_MANY_REQUESTS,
                "Webhook ingress rate limit exceeded",
            );
        }

        // 6. Validate JSON body (400 on malformed JSON) + Linear deferred JSON timestamp check.
        let parsed_json: Value = match serde_json::from_slice(payload.as_bytes()) {
            Ok(value) => value,
            Err(_) => {
                return WebhookIngressOutcome::error(
                    StatusCode::BAD_REQUEST,
                    "Webhook payload must be valid JSON",
                );
            }
        };
        if let Some(deferred) = verified.deferred_json_timestamp
            && let Err(err) = validate_deferred_json_timestamp(&parsed_json, deferred, now)
        {
            self.inc_counter(
                "webhook_signature_failed_total",
                &[
                    ("scheme", endpoint.verifier_kind.as_str()),
                    ("reason", err.metric_reason()),
                ],
            );
            return WebhookIngressOutcome::unauthorized();
        }

        // 7. Compute deterministic idempotency key & persist atomically before 202 Accepted.
        let idempotency_key = derive_idempotency_key(
            endpoint.idempotency_key_path.as_deref(),
            verified.delivery_id.as_deref(),
            verified.timestamp_raw.as_deref(),
            &parsed_json,
            payload.as_bytes(),
        );
        let content_type = headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|raw| InboundContentType::parse(raw.trim()).ok());
        let safe_header_facts =
            SafeHeaderFacts::parse(verified.safe_header_facts).unwrap_or_default();
        let content_hash = InboundPayloadDigest::sha256(&payload);

        let authenticated = AuthenticatedWebhookDelivery {
            company_id: endpoint.company_id,
            trigger_id: endpoint.trigger_id,
            idempotency_key,
            correlation_id: CorrelationId::new(),
            payload,
            content_type,
            content_hash,
            safe_header_facts,
            received_at: now,
        };

        match self.store.store_authenticated(authenticated).await {
            Ok(WebhookDeliveryStoreOutcome::Stored(delivery_id)) => {
                self.inc_counter(
                    "webhook_triggers_received_total",
                    &[
                        ("scheme", endpoint.verifier_kind.as_str()),
                        ("result", "stored"),
                    ],
                );
                self.wakeups.notify_one();
                WebhookIngressOutcome::accepted(delivery_id.as_uuid(), false)
            }
            Ok(WebhookDeliveryStoreOutcome::Duplicate {
                existing_id,
                content_hash_matched,
            }) => {
                if !content_hash_matched {
                    tracing::warn!(
                        company_id = %endpoint.company_id.as_uuid(),
                        trigger_id = %endpoint.trigger_id.as_uuid(),
                        existing_delivery_id = %existing_id.as_uuid(),
                        "Duplicate webhook idempotency_key arrived with differing payload hash; preserving original delivery"
                    );
                }
                self.inc_counter(
                    "webhook_triggers_received_total",
                    &[
                        ("scheme", endpoint.verifier_kind.as_str()),
                        ("result", "duplicate"),
                    ],
                );
                WebhookIngressOutcome::accepted(existing_id.as_uuid(), true)
            }
            Err(error) => {
                tracing::error!(
                    company_id = %endpoint.company_id.as_uuid(),
                    trigger_id = %endpoint.trigger_id.as_uuid(),
                    error = %error,
                    "Failed to persist authenticated webhook delivery"
                );
                WebhookIngressOutcome::error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to store webhook delivery",
                )
            }
        }
    }

    fn inc_counter(&self, name: &str, labels: &[(&str, &str)]) {
        if let Some(monitoring) = &self.monitoring {
            monitoring.increment_counter(name, 1, labels);
        }
    }
}

fn derive_idempotency_key(
    idempotency_key_path: Option<&str>,
    verifier_delivery_id: Option<&str>,
    timestamp_raw: Option<&str>,
    parsed_json: &Value,
    raw_body: &[u8],
) -> WebhookDeliveryIdempotencyKey {
    if let Some(path) = idempotency_key_path
        && let Ok(Some(extracted)) =
            extract_idempotency_key_at(parsed_json, path, MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES)
        && let Ok(key) = WebhookDeliveryIdempotencyKey::parse(&extracted)
    {
        return key;
    }
    if let Some(delivery_id) = verifier_delivery_id
        && let Ok(key) = WebhookDeliveryIdempotencyKey::parse(delivery_id)
    {
        return key;
    }
    let mut hasher = Sha256::new();
    if let Some(ts) = timestamp_raw {
        hasher.update(ts.as_bytes());
    }
    hasher.update(b":");
    hasher.update(raw_body);
    let digest = hasher.finalize();
    WebhookDeliveryIdempotencyKey::parse(format!("sha256:{}", encode_hex(&digest)))
        .expect("sha256 hex digest is always a valid idempotency key")
}
