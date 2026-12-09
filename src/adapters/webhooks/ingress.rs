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

use crate::adapters::redaction::{PAYLOAD_PREVIEW_BYTES, sanitize_json_preview};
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
    VerifiedSignature, encode_hex, validate_deferred_json_timestamp, verifier_for,
};
use crate::application::transport::{
    InboundContentType, InboundEventPayload, InboundPayloadDigest, InboundPayloadError,
    SafeHeaderFacts,
};
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, LiveCompanyExecutionPolicy,
};
use crate::application::workflow::webhook_trigger::{
    AuthenticatedWebhookDelivery, MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES, ResolvedWebhookEndpoint,
    WebhookDeliveryIdempotencyKey, WebhookDeliveryInbox, WebhookDeliveryStoreOutcome,
    WebhookEndpointAddress, WebhookIngressStore,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::monitoring::MonitoringService;
use crate::domain::workflow::webhook_filter::{
    WebhookDeliveryMeta, WebhookFilterError, evaluate_filter_rules, extract_idempotency_key_at,
    parse_filter_rules, project_webhook_input,
};
use crate::domain::workflow::{ContextError, ContextLimits, validate_context_value};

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
        match self
            .accept_delivery(company_slug, endpoint_key, headers, raw_body, now)
            .await
        {
            Ok(outcome) | Err(outcome) => outcome,
        }
    }

    /// The ingress phases in order; each refuses with the answer the sender gets.
    async fn accept_delivery(
        &self,
        company_slug: &str,
        endpoint_key: &str,
        headers: &HeaderMap,
        raw_body: Vec<u8>,
        now: DateTime<Utc>,
    ) -> Result<WebhookIngressOutcome, WebhookIngressOutcome> {
        // 1. Bounded raw payload check (empty -> 400, >1 MiB -> 413) before any DB lookup.
        let payload = bounded_payload(raw_body)?;
        // 2. Active endpoint and sandbox policy (uniform 401 zero-disclosure).
        self.check_address(company_slug, endpoint_key)?;
        let endpoint = self.resolve_endpoint(company_slug, endpoint_key).await?;
        // 3. Constant-time HMAC verification against primary and unexpired secondary secrets.
        let verified = self.verify(&endpoint, headers, &payload, now)?;
        // 4-5. Per-trigger size cap (413) and pre-parse rate limiter (429).
        self.check_limits(&endpoint, &payload)?;
        // 6. JSON body (400) and Linear's signed body timestamp (401).
        let parsed_json = self.parse_body(&endpoint, &verified, &payload, now)?;
        // 7. Idempotency key and atomic store before 202 Accepted.
        let authenticated =
            authenticated_delivery(&endpoint, headers, verified, payload, &parsed_json, now);
        Ok(self.store(&endpoint, authenticated).await)
    }

    fn check_address(
        &self,
        company_slug: &str,
        endpoint_key: &str,
    ) -> Result<(), WebhookIngressOutcome> {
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
            return Err(WebhookIngressOutcome::unauthorized());
        }
        Ok(())
    }

    async fn resolve_endpoint(
        &self,
        company_slug: &str,
        endpoint_key: &str,
    ) -> Result<ResolvedWebhookEndpoint, WebhookIngressOutcome> {
        let internal = || {
            WebhookIngressOutcome::error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal webhook ingress error",
            )
        };
        let endpoint = match self
            .store
            .resolve_active_endpoint(WebhookEndpointAddress {
                company_slug,
                endpoint_key,
            })
            .await
        {
            Ok(Some(endpoint)) => endpoint,
            Ok(None) => {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[("reason", "unknown_or_inactive")],
                );
                return Err(WebhookIngressOutcome::unauthorized());
            }
            Err(error) => {
                tracing::error!(error = %error, "Failed to resolve webhook trigger endpoint");
                return Err(internal());
            }
        };
        match self
            .policy
            .allows_external_triggers(endpoint.company_id)
            .await
        {
            Ok(true) => Ok(endpoint),
            Ok(false) => {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[("reason", "sandbox_blocked")],
                );
                Err(WebhookIngressOutcome::unauthorized())
            }
            Err(error) => {
                tracing::error!(error = %error, "Failed to evaluate company execution policy");
                Err(internal())
            }
        }
    }

    fn verify(
        &self,
        endpoint: &ResolvedWebhookEndpoint,
        headers: &HeaderMap,
        payload: &InboundEventPayload,
        now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, WebhookIngressOutcome> {
        let mut secrets = Vec::with_capacity(2);
        secrets.push(&endpoint.primary_secret);
        if let Some(ref secondary) = endpoint.secondary_secret {
            secrets.push(secondary);
        }
        verifier_for(endpoint.verifier_kind)
            .verify(
                headers,
                payload.as_bytes(),
                &secrets,
                &endpoint.verifier_config,
                now,
            )
            .map_err(|err| {
                self.inc_counter(
                    "webhook_signature_failed_total",
                    &[
                        ("scheme", endpoint.verifier_kind.as_str()),
                        ("reason", err.metric_reason()),
                    ],
                );
                WebhookIngressOutcome::unauthorized()
            })
    }

    fn check_limits(
        &self,
        endpoint: &ResolvedWebhookEndpoint,
        payload: &InboundEventPayload,
    ) -> Result<(), WebhookIngressOutcome> {
        if payload.len() > endpoint.max_payload_bytes {
            return Err(WebhookIngressOutcome::error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Webhook payload exceeds trigger size limit",
            ));
        }
        if !self.rate_limiter.allow(
            endpoint.trigger_id,
            endpoint.max_runs_per_minute,
            Instant::now(),
        ) {
            self.inc_counter(
                "webhook_triggers_rate_limited_total",
                &[("stage", "ingress")],
            );
            return Err(WebhookIngressOutcome::error(
                StatusCode::TOO_MANY_REQUESTS,
                "Webhook ingress rate limit exceeded",
            ));
        }
        Ok(())
    }

    fn parse_body(
        &self,
        endpoint: &ResolvedWebhookEndpoint,
        verified: &VerifiedSignature,
        payload: &InboundEventPayload,
        now: DateTime<Utc>,
    ) -> Result<Value, WebhookIngressOutcome> {
        let parsed_json: Value = serde_json::from_slice(payload.as_bytes()).map_err(|_| {
            WebhookIngressOutcome::error(
                StatusCode::BAD_REQUEST,
                "Webhook payload must be valid JSON",
            )
        })?;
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
            return Err(WebhookIngressOutcome::unauthorized());
        }
        Ok(parsed_json)
    }

    async fn store(
        &self,
        endpoint: &ResolvedWebhookEndpoint,
        authenticated: AuthenticatedWebhookDelivery,
    ) -> WebhookIngressOutcome {
        let scheme = endpoint.verifier_kind.as_str();
        match self.store.store_authenticated(authenticated).await {
            Ok(WebhookDeliveryStoreOutcome::Stored(delivery_id)) => {
                self.inc_counter(
                    "webhook_triggers_received_total",
                    &[("scheme", scheme), ("result", "stored")],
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
                    &[("scheme", scheme), ("result", "duplicate")],
                );
                WebhookIngressOutcome::accepted(existing_id.as_uuid(), true)
            }
            Ok(WebhookDeliveryStoreOutcome::InputTooLarge) => {
                self.inc_counter(
                    "webhook_triggers_received_total",
                    &[("scheme", scheme), ("result", "input_too_large")],
                );
                WebhookIngressOutcome::error(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Webhook payload exceeds the workflow's input limit",
                )
            }
            Ok(WebhookDeliveryStoreOutcome::BacklogFull) => {
                self.inc_counter(
                    "webhook_triggers_rate_limited_total",
                    &[("stage", "backlog")],
                );
                WebhookIngressOutcome::error(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Webhook delivery backlog is full; retry later",
                )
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

/// The raw body, bounded: empty is 400, over 1 MiB is 413.
fn bounded_payload(raw_body: Vec<u8>) -> Result<InboundEventPayload, WebhookIngressOutcome> {
    InboundEventPayload::parse(raw_body).map_err(|err| match err {
        InboundPayloadError::Empty => WebhookIngressOutcome::error(
            StatusCode::BAD_REQUEST,
            "Webhook payload must not be empty",
        ),
        InboundPayloadError::TooLarge { .. } => WebhookIngressOutcome::error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Webhook payload exceeds maximum allowed size",
        ),
    })
}

/// The delivery to store: its idempotency key, the facts it keeps, whether the bound workflow
/// can take its input (finding 03 #7) and its inspector preview (#16).
fn authenticated_delivery(
    endpoint: &ResolvedWebhookEndpoint,
    headers: &HeaderMap,
    verified: VerifiedSignature,
    payload: InboundEventPayload,
    parsed_json: &Value,
    now: DateTime<Utc>,
) -> AuthenticatedWebhookDelivery {
    let idempotency_key = derive_idempotency_key(
        endpoint.idempotency_key_path.as_deref(),
        verified.delivery_id.as_deref(),
        verified.timestamp_raw.as_deref(),
        parsed_json,
        payload.as_bytes(),
    );
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| InboundContentType::parse(raw.trim()).ok());
    let safe_header_facts = SafeHeaderFacts::parse(verified.safe_header_facts).unwrap_or_default();
    let content_hash = InboundPayloadDigest::sha256(&payload);
    let over_input_limit =
        exceeds_workflow_input(endpoint, parsed_json, now, idempotency_key.as_str());
    AuthenticatedWebhookDelivery {
        company_id: endpoint.company_id,
        trigger_id: endpoint.trigger_id,
        idempotency_key,
        correlation_id: CorrelationId::new(),
        payload,
        content_type,
        content_hash,
        safe_header_facts,
        received_at: now,
        over_input_limit,
        payload_preview: sanitize_json_preview(parsed_json, PAYLOAD_PREVIEW_BYTES),
    }
}

/// Finding 03 #7: whether the input the worker will build for this delivery is over the bound
/// workflow's limit. Ingress builds the same projection the worker builds (the trigger's mapping,
/// and meta whose fields are at least as long as the stored ones: `received_at` here keeps
/// nanoseconds, the stored value microseconds, and a delivery id has a fixed length) and runs
/// the check admission runs, so bytes, nodes and depth all agree. Only a delivery the filter
/// keeps is checked; a delivery the filter drops is settled `ignored` whatever its size.
fn exceeds_workflow_input(
    endpoint: &ResolvedWebhookEndpoint,
    payload: &Value,
    received_at: DateTime<Utc>,
    idempotency_key: &str,
) -> bool {
    let Some(limit) = endpoint.max_context_bytes else {
        return false;
    };
    let Ok(rules) = parse_filter_rules(&endpoint.filter_rules) else {
        return false;
    };
    if !evaluate_filter_rules(&rules, payload).unwrap_or(false) {
        return false;
    }
    let meta = WebhookDeliveryMeta {
        trigger_slug: endpoint.slug.as_str().to_owned(),
        received_at: received_at.to_rfc3339(),
        delivery_id: uuid::Uuid::nil().to_string(),
        idempotency_key: idempotency_key.to_owned(),
    };
    match project_webhook_input(&endpoint.input_mapping, payload, &meta) {
        Ok(projected) => matches!(
            validate_context_value(
                &projected,
                ContextLimits {
                    output_bytes: limit,
                    ..ContextLimits::default()
                }
            ),
            Err(ContextError::Limit(_))
        ),
        Err(WebhookFilterError::ProjectedOutputTooLarge) => true,
        Err(_) => false,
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
