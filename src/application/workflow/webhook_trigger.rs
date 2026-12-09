//! Application contracts for signed inbound webhook endpoints, dual-secret lifecycle,
//! durable webhook delivery inbox, and leased background dispatch
//! (plan/.archive/07-external-event-triggers 02A–02B, `ET-P02-D1`..`ET-P02-D4`).

use std::{fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde_json::Value;

use crate::application::app_error::AppResult;
use crate::application::transport::{
    ExecutionLease, InboundContentType, InboundEventPayload, InboundPayloadDigest, SafeHeaderFacts,
    WorkerId,
};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    CompanyId, TriggerRefusalReason, TriggerSlug, WebhookDeliveryId, WebhookTriggerId,
    WebhookVerifierKind,
};

/// Default lease duration held by one `WebhookTriggerWorker` while evaluating & admitting a delivery.
pub const WEBHOOK_DELIVERY_LEASE: Duration = Duration::from_secs(60);
/// Default batch size claimed per worker tick.
pub const WEBHOOK_DELIVERY_BATCH: i64 = 8;
/// Default maximum processing attempts before moving a delivery to `dead_letter`.
pub const MAX_WEBHOOK_DELIVERY_ATTEMPTS: i32 = 5;
/// Maximum byte length of `workflow_webhook_deliveries.idempotency_key`.
pub const MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES: usize = 256;
/// Maximum terminal deliveries pruned per maintenance/ingress sweep.
pub const WEBHOOK_PRUNE_BATCH_LIMIT: i64 = 64;
/// Exponential retry backoff base (`5s * 2^(attempt-1)` capped at [`WEBHOOK_BACKOFF_CAP_SECONDS`]).
pub const WEBHOOK_BACKOFF_BASE_SECONDS: u64 = 5;
/// Exponential retry backoff ceiling (5 minutes).
pub const WEBHOOK_BACKOFF_CAP_SECONDS: u64 = 300;
/// Maximum byte length of `workflow_webhook_deliveries.last_error_detail`.
pub const MAX_WEBHOOK_ERROR_DETAIL_BYTES: usize = 512;
/// Unsettled deliveries (`pending`, `retryable` or `processing`) one trigger may hold. Ingress
/// refuses a new delivery with 429 at this bound, so deferral cannot grow a trigger's backlog
/// without limit while its sender stays over the rate (finding 03 #3, FC-P03-F1). The bound may
/// be overrun by the number of concurrent ingress requests for the trigger.
pub const MAX_UNSETTLED_WEBHOOK_DELIVERIES: i64 = 1_000;
/// How long a delivery may be deferred for rate or capacity before it is dead-lettered as
/// `deferral_expired`, counted from `received_at` on the database clock.
pub const MAX_WEBHOOK_DEFERRAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Shortest wait before a deferred delivery is offered again; the wait is a quarter of the
/// delivery's age within [`WEBHOOK_DEFERRAL_MIN_BACKOFF`, `WEBHOOK_DEFERRAL_MAX_BACKOFF`].
pub const WEBHOOK_DEFERRAL_MIN_BACKOFF: Duration = Duration::from_secs(15);
/// Longest wait before a deferred delivery is offered again.
pub const WEBHOOK_DEFERRAL_MAX_BACKOFF: Duration = Duration::from_secs(5 * 60);

/// Why a delivery settled `ignored` (finding 03 #19). Stored as its code, one of
/// `valid_webhook_delivery_ignore_reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookDeliveryIgnoreReason {
    /// The trigger's filter rules did not match the payload.
    FilterNotMatched,
    /// Admission refused the run for good.
    Refused(TriggerRefusalReason),
}

impl WebhookDeliveryIgnoreReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FilterNotMatched => "filter_not_matched",
            Self::Refused(reason) => reason.code(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "webhook delivery idempotency key must be 1..={MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES} bytes without control characters"
)]
pub struct InvalidWebhookIdempotencyKey;

/// Validated, bounded deduplication key stored on `(company_id, trigger_id, idempotency_key)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WebhookDeliveryIdempotencyKey(String);

impl WebhookDeliveryIdempotencyKey {
    pub fn parse(raw: impl AsRef<str>) -> Result<Self, InvalidWebhookIdempotencyKey> {
        let trimmed = raw.as_ref().trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES
            || trimmed.chars().any(char::is_control)
        {
            return Err(InvalidWebhookIdempotencyKey);
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WebhookDeliveryIdempotencyKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Failure classes allowed on `workflow_webhook_deliveries.last_error_class`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookDeliveryErrorClass {
    InvalidPayload,
    Transient,
    LeaseExpired,
    Internal,
    /// Waiting for a rate or capacity limit (`retryable`); the attempt was given back.
    Deferred,
    /// Deferred for longer than [`MAX_WEBHOOK_DEFERRAL`] (`dead_letter`).
    DeferralExpired,
}

impl WebhookDeliveryErrorClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPayload => "invalid_payload",
            Self::Transient => "transient",
            Self::LeaseExpired => "lease_expired",
            Self::Internal => "internal",
            Self::Deferred => "deferred",
            Self::DeferralExpired => "deferral_expired",
        }
    }
}

/// Active webhook endpoint configuration and decrypted signing secrets loaded for verification.
///
/// Only returned when the company slug + endpoint key exist, the trigger is `active`, and a
/// primary signing secret is present. Secondary secret is populated only when non-null and
/// unexpired (`secondary_expires_at > clock_timestamp()`).
pub struct ResolvedWebhookEndpoint {
    pub company_id: CompanyId,
    pub trigger_id: WebhookTriggerId,
    pub slug: TriggerSlug,
    pub verifier_kind: WebhookVerifierKind,
    pub verifier_config: Value,
    pub idempotency_key_path: Option<String>,
    pub max_payload_bytes: usize,
    pub max_runs_per_minute: u32,
    pub retention_days: i32,
    pub max_dedup_rows: i32,
    pub primary_secret: SecretString,
    pub secondary_secret: Option<SecretString>,
    /// Declarative filter rules and input mapping, so ingress can build the input the worker
    /// will build (finding 03 #7).
    pub filter_rules: Value,
    pub input_mapping: Value,
    /// The bound workflow version's input limit (`workflow_versions.max_context_bytes`), or
    /// `None` when the binding has no current version.
    pub max_context_bytes: Option<usize>,
}

impl fmt::Debug for ResolvedWebhookEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedWebhookEndpoint")
            .field("company_id", &self.company_id)
            .field("trigger_id", &self.trigger_id)
            .field("slug", &self.slug)
            .field("verifier_kind", &self.verifier_kind)
            .field("max_payload_bytes", &self.max_payload_bytes)
            .field("max_runs_per_minute", &self.max_runs_per_minute)
            .field("has_secondary_secret", &self.secondary_secret.is_some())
            .finish_non_exhaustive()
    }
}

/// Cryptographically authenticated, bounded webhook delivery ready for durable inbox storage.
#[derive(Debug, Clone)]
pub struct AuthenticatedWebhookDelivery {
    pub company_id: CompanyId,
    pub trigger_id: WebhookTriggerId,
    pub idempotency_key: WebhookDeliveryIdempotencyKey,
    pub correlation_id: CorrelationId,
    pub payload: InboundEventPayload,
    pub content_type: Option<InboundContentType>,
    pub content_hash: InboundPayloadDigest,
    pub safe_header_facts: SafeHeaderFacts,
    pub received_at: DateTime<Utc>,
    /// The input this delivery would project to is over the bound workflow's limit: a new
    /// delivery is refused (`InputTooLarge`), while a duplicate of a stored one is still
    /// answered as a duplicate (finding 03 #7).
    pub over_input_limit: bool,
    /// The redacted, bounded preview the delivery inspector shows, computed once here
    /// (finding 03 #16).
    pub payload_preview: String,
}

/// The two path segments that address a webhook endpoint, named so they cannot be swapped
/// (finding 03 #19).
#[derive(Debug, Clone, Copy)]
pub struct WebhookEndpointAddress<'a> {
    pub company_slug: &'a str,
    pub endpoint_key: &'a str,
}

/// Result of durably storing an authenticated webhook delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebhookDeliveryStoreOutcome {
    Stored(WebhookDeliveryId),
    /// The trigger already holds [`MAX_UNSETTLED_WEBHOOK_DELIVERIES`]; nothing was stored and the
    /// sender is answered 429 so it retries later.
    BacklogFull,
    /// A new delivery whose input is over the bound workflow's limit; nothing was stored and the
    /// sender is answered 413.
    InputTooLarge,
    Duplicate {
        existing_id: WebhookDeliveryId,
        content_hash_matched: bool,
    },
}

/// One leased webhook delivery claimed by a [`super::webhook_trigger_worker::WebhookTriggerWorker`].
#[derive(Debug, Clone)]
pub struct ClaimedWebhookDelivery {
    pub delivery_id: WebhookDeliveryId,
    pub company_id: CompanyId,
    pub trigger_id: WebhookTriggerId,
    pub trigger_slug: TriggerSlug,
    pub idempotency_key: String,
    pub correlation_id: CorrelationId,
    pub raw_payload: Vec<u8>,
    pub received_at: DateTime<Utc>,
    pub attempt_count: i32,
    pub max_attempts: i32,
    pub filter_rules: Value,
    pub input_mapping: Value,
    pub lease: ExecutionLease<WebhookDeliveryId>,
}

/// Dual-secret lifecycle port for inbound webhook triggers (`ET-P02-D2`).
#[async_trait]
pub trait WebhookSecretManager: Send + Sync {
    /// Mint a fresh 32-byte CSPRNG signing secret (`whsec_<base64>`), sealing it under the
    /// `(company_id, trigger_id, Primary)` envelope AAD.
    ///
    /// When `grace_window > Duration::ZERO` and an existing primary secret is present, the
    /// existing primary is decrypted and re-sealed under `(company_id, trigger_id, Secondary)`
    /// with `secondary_expires_at = clock_timestamp() + grace_window`.
    /// When `grace_window == Duration::ZERO` (immediate revocation) or no prior secret exists,
    /// `encrypted_secondary_secret` and `secondary_expires_at` are cleared to `NULL`.
    async fn mint_or_rotate_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<SecretString>;

    /// Seal a signing secret the provider issued as the primary, under the same
    /// `(company_id, trigger_id, Primary)` context as a minted one. The input is checked against
    /// the trigger's scheme with `WebhookSigningSecret::parse` while the trigger row is locked.
    /// When `grace_window > Duration::ZERO`, the previous primary becomes the secondary exactly as
    /// in a rotation.
    async fn import_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        secret: SecretString,
        grace_window: Duration,
    ) -> AppResult<()>;

    /// Immediately clear any active grace-window secondary secret.
    async fn expire_secondary_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()>;
}

/// Read-only ingress resolver returning active webhook endpoints and decrypted signing secrets.
#[async_trait]
pub trait WebhookIngressStore: Send + Sync {
    async fn resolve_active_endpoint(
        &self,
        address: WebhookEndpointAddress<'_>,
    ) -> AppResult<Option<ResolvedWebhookEndpoint>>;
}

/// Producer-side inbox port storing authenticated deliveries atomically before `202 Accepted`.
#[async_trait]
pub trait WebhookDeliveryInbox: Send + Sync {
    async fn store_authenticated(
        &self,
        delivery: AuthenticatedWebhookDelivery,
    ) -> AppResult<WebhookDeliveryStoreOutcome>;
}

/// Worker-side queue port for leased webhook delivery reaping, claiming, settlement, and pruning.
#[async_trait]
pub trait WebhookDeliveryQueue: Send + Sync {
    async fn reap_expired_leases(&self, batch_limit: i64) -> AppResult<u64>;

    async fn claim_pending(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedWebhookDelivery>>;

    async fn mark_ignored(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        ignore_reason: WebhookDeliveryIgnoreReason,
    ) -> AppResult<bool>;

    async fn mark_retryable_or_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
        retry_after: Duration,
    ) -> AppResult<bool>;

    async fn mark_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
    ) -> AppResult<bool>;

    /// Puts a leased delivery back after a rate or capacity refusal: `retryable` with the
    /// claim's attempt given back and the deferral backoff, or `dead_letter` as
    /// `deferral_expired` once [`MAX_WEBHOOK_DEFERRAL`] has passed since `received_at`. Fenced on
    /// the lease like every settlement; `false` means the lease was lost.
    async fn defer(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        reason: TriggerRefusalReason,
    ) -> AppResult<bool>;

    async fn prune_expired_deliveries(&self, batch_limit: i64) -> AppResult<u64>;
}

#[async_trait]
impl<T: WebhookSecretManager + ?Sized> WebhookSecretManager for Arc<T> {
    async fn mint_or_rotate_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        grace_window: Duration,
    ) -> AppResult<SecretString> {
        (**self)
            .mint_or_rotate_secret(company_id, trigger_id, grace_window)
            .await
    }

    async fn import_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
        secret: SecretString,
        grace_window: Duration,
    ) -> AppResult<()> {
        (**self)
            .import_secret(company_id, trigger_id, secret, grace_window)
            .await
    }

    async fn expire_secondary_secret(
        &self,
        company_id: CompanyId,
        trigger_id: WebhookTriggerId,
    ) -> AppResult<()> {
        (**self)
            .expire_secondary_secret(company_id, trigger_id)
            .await
    }
}

#[async_trait]
impl<T: WebhookIngressStore + ?Sized> WebhookIngressStore for Arc<T> {
    async fn resolve_active_endpoint(
        &self,
        address: WebhookEndpointAddress<'_>,
    ) -> AppResult<Option<ResolvedWebhookEndpoint>> {
        (**self).resolve_active_endpoint(address).await
    }
}

#[async_trait]
impl<T: WebhookDeliveryInbox + ?Sized> WebhookDeliveryInbox for Arc<T> {
    async fn store_authenticated(
        &self,
        delivery: AuthenticatedWebhookDelivery,
    ) -> AppResult<WebhookDeliveryStoreOutcome> {
        (**self).store_authenticated(delivery).await
    }
}

#[async_trait]
impl<T: WebhookDeliveryQueue + ?Sized> WebhookDeliveryQueue for Arc<T> {
    async fn reap_expired_leases(&self, batch_limit: i64) -> AppResult<u64> {
        (**self).reap_expired_leases(batch_limit).await
    }

    async fn claim_pending(
        &self,
        worker_id: WorkerId,
        lease_duration: Duration,
        batch_limit: i64,
    ) -> AppResult<Vec<ClaimedWebhookDelivery>> {
        (**self)
            .claim_pending(worker_id, lease_duration, batch_limit)
            .await
    }

    async fn mark_ignored(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        ignore_reason: WebhookDeliveryIgnoreReason,
    ) -> AppResult<bool> {
        (**self)
            .mark_ignored(company_id, delivery_id, lease, ignore_reason)
            .await
    }

    async fn mark_retryable_or_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
        retry_after: Duration,
    ) -> AppResult<bool> {
        (**self)
            .mark_retryable_or_dead_letter(
                company_id,
                delivery_id,
                lease,
                error_class,
                error_detail,
                retry_after,
            )
            .await
    }

    async fn mark_dead_letter(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        error_class: WebhookDeliveryErrorClass,
        error_detail: &str,
    ) -> AppResult<bool> {
        (**self)
            .mark_dead_letter(company_id, delivery_id, lease, error_class, error_detail)
            .await
    }

    async fn defer(
        &self,
        company_id: CompanyId,
        delivery_id: WebhookDeliveryId,
        lease: ExecutionLease<WebhookDeliveryId>,
        reason: TriggerRefusalReason,
    ) -> AppResult<bool> {
        (**self).defer(company_id, delivery_id, lease, reason).await
    }

    async fn prune_expired_deliveries(&self, batch_limit: i64) -> AppResult<u64> {
        (**self).prune_expired_deliveries(batch_limit).await
    }
}

/// Deterministic exponential backoff: `5s * 2^(attempt-1)` capped at 300s.
pub fn webhook_retry_backoff(attempt_count: i32) -> Duration {
    let shift = u32::try_from(attempt_count.saturating_sub(1))
        .unwrap_or(0)
        .min(10);
    let secs = WEBHOOK_BACKOFF_BASE_SECONDS
        .saturating_mul(1u64 << shift)
        .min(WEBHOOK_BACKOFF_CAP_SECONDS);
    Duration::from_secs(secs)
}

/// Truncate an error detail string to valid UTF-8 within [`MAX_WEBHOOK_ERROR_DETAIL_BYTES`].
pub fn truncate_error_detail(detail: &str) -> String {
    let sanitized: String = detail
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    if sanitized.len() <= MAX_WEBHOOK_ERROR_DETAIL_BYTES {
        return sanitized;
    }
    let mut end = MAX_WEBHOOK_ERROR_DETAIL_BYTES;
    while end > 0 && !sanitized.is_char_boundary(end) {
        end -= 1;
    }
    sanitized[..end].to_owned()
}
