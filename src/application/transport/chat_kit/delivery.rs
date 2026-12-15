//! Resilient chat delivery engine: token-bucket + `Retry-After` pacing and ambiguous-outcome
//! reconciliation.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::ChatChunkPolicy;
use crate::{
    app_error::AppResult,
    entities::transport::{
        ChannelBindingId, DeliveryId, DeliveryPartId, ExternalMessageKey, ExternalThreadKey,
        FailureClass, InstallationId, TransportKind,
    },
    transport::{
        DeliveryRecord, FailureDetail, ProviderSendOutcome, RenderedPart, StoredPart,
        TransportSender,
    },
};

/// Lower bound for `Retry-After` cooldowns so zero-second responses cannot spin a hot loop.
pub const MIN_RETRY_AFTER: Duration = Duration::from_secs(1);
/// Upper bound for `Retry-After` cooldowns so a hostile or buggy provider cannot stall forever.
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);
/// Hard bound on tracked pacing scopes to prevent unbounded memory growth.
pub const MAX_PACING_SCOPES: usize = 4_096;
/// Maximum reconciliation lookups for an `outcome_unknown` part before dead-lettering.
pub const MAX_RECONCILE_PROBES: i32 = 5;

/// Granularity at which chat egress pacing and `Retry-After` cooldowns are tracked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PacingScope {
    Installation(InstallationId),
    Conversation {
        installation_id: InstallationId,
        conversation_key: String,
    },
}

/// Token-bucket parameters for proactive pacing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TokenBucketPolicy {
    pub capacity: f64,
    pub refill_per_sec: f64,
}

impl TokenBucketPolicy {
    pub const INSTALLATION_DEFAULT: Self = Self {
        capacity: 40.0,
        refill_per_sec: 20.0,
    };

    pub const CONVERSATION_DEFAULT: Self = Self {
        capacity: 3.0,
        refill_per_sec: 1.0,
    };
}

#[derive(Debug, Clone)]
struct ScopeBucket {
    tokens: f64,
    last_refill: Instant,
    blocked_until: Option<Instant>,
    policy: TokenBucketPolicy,
}

impl ScopeBucket {
    fn new(policy: TokenBucketPolicy, now: Instant) -> Self {
        Self {
            tokens: policy.capacity,
            last_refill: now,
            blocked_until: None,
            policy,
        }
    }

    fn refill(&mut self, now: Instant) {
        let elapsed = now
            .saturating_duration_since(self.last_refill)
            .as_secs_f64();
        if elapsed > 0.0 {
            self.tokens =
                (self.tokens + elapsed * self.policy.refill_per_sec).min(self.policy.capacity);
            self.last_refill = now;
        }
        if self.blocked_until.is_some_and(|until| now >= until) {
            self.blocked_until = None;
        }
    }

    fn wait_needed(&self, now: Instant) -> Option<Duration> {
        let cooldown = self
            .blocked_until
            .and_then(|until| until.checked_duration_since(now));
        let token_wait = if self.tokens >= 1.0 {
            None
        } else {
            let deficit = 1.0 - self.tokens;
            let secs = (deficit / self.policy.refill_per_sec).max(0.0);
            Some(Duration::from_secs_f64(secs))
        };
        match (cooldown, token_wait) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    fn is_idle(&self, now: Instant) -> bool {
        self.blocked_until.is_none_or(|until| now >= until)
            && self.tokens >= self.policy.capacity - f64::EPSILON
    }
}

/// Clamps any provider-supplied or computed wait duration to `[MIN_RETRY_AFTER, MAX_RETRY_AFTER]`.
pub fn clamp_retry_after(duration: Duration) -> Duration {
    duration.clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER)
}

/// Per-installation and per-conversation token-bucket + `Retry-After` rate limiter.
///
/// Never sleeps inside `DeliveryWorker`: returns the wait duration immediately so `DeliveryQueue`
/// reschedules only the throttled delivery (`consumes_attempt = false`) while other companies keep
/// draining in the same round-robin batch.
#[derive(Debug)]
pub struct ChatRateLimiter {
    installation_policy: TokenBucketPolicy,
    conversation_policy: TokenBucketPolicy,
    scopes: Mutex<HashMap<PacingScope, ScopeBucket>>,
}

impl Default for ChatRateLimiter {
    fn default() -> Self {
        Self::new(
            TokenBucketPolicy::INSTALLATION_DEFAULT,
            TokenBucketPolicy::CONVERSATION_DEFAULT,
        )
    }
}

impl ChatRateLimiter {
    pub fn new(
        installation_policy: TokenBucketPolicy,
        conversation_policy: TokenBucketPolicy,
    ) -> Self {
        Self {
            installation_policy,
            conversation_policy,
            scopes: Mutex::new(HashMap::new()),
        }
    }

    fn policy_for(&self, scope: &PacingScope) -> TokenBucketPolicy {
        match scope {
            PacingScope::Installation(_) => self.installation_policy,
            PacingScope::Conversation { .. } => self.conversation_policy,
        }
    }

    fn evict_if_full(map: &mut HashMap<PacingScope, ScopeBucket>, now: Instant) {
        if map.len() < MAX_PACING_SCOPES {
            return;
        }
        map.retain(|_, bucket| {
            bucket.refill(now);
            !bucket.is_idle(now)
        });
        if map.len() >= MAX_PACING_SCOPES {
            // Deterministic bounded fallback: drop oldest-refilled entries down to 75% capacity.
            let target = MAX_PACING_SCOPES * 3 / 4;
            let mut entries: Vec<(PacingScope, Instant)> = map
                .iter()
                .map(|(k, v)| (k.clone(), v.last_refill))
                .collect();
            entries.sort_by_key(|(_, ts)| *ts);
            let remove_count = map.len().saturating_sub(target);
            for (scope, _) in entries.into_iter().take(remove_count) {
                map.remove(&scope);
            }
        }
    }

    /// Checks every scope atomically. Consumes one token per scope iff all scopes are permitted;
    /// otherwise returns the clamped retry delay without consuming tokens.
    pub fn check_and_consume(&self, scopes: &[PacingScope], now: Instant) -> Result<(), Duration> {
        if scopes.is_empty() {
            return Ok(());
        }
        let mut map = self.scopes.lock().expect("chat rate limiter lock");
        let mut max_wait: Option<Duration> = None;

        for scope in scopes {
            if !map.contains_key(scope) {
                Self::evict_if_full(&mut map, now);
                let policy = self.policy_for(scope);
                map.insert(scope.clone(), ScopeBucket::new(policy, now));
            }
            let bucket = map.get_mut(scope).expect("scope inserted");
            bucket.refill(now);
            if let Some(wait) = bucket.wait_needed(now) {
                max_wait = Some(max_wait.map_or(wait, |prev| prev.max(wait)));
            }
        }

        if let Some(wait) = max_wait {
            return Err(clamp_retry_after(wait));
        }

        for scope in scopes {
            if let Some(bucket) = map.get_mut(scope) {
                bucket.tokens = (bucket.tokens - 1.0).max(0.0);
            }
        }
        Ok(())
    }

    /// Records a provider `Retry-After` deadline for every affected scope.
    pub fn record_retry_after(&self, scopes: &[PacingScope], retry_after: Duration, now: Instant) {
        if scopes.is_empty() {
            return;
        }
        let clamped = clamp_retry_after(retry_after);
        let until = now + clamped;
        let mut map = self.scopes.lock().expect("chat rate limiter lock");
        for scope in scopes {
            if !map.contains_key(scope) {
                Self::evict_if_full(&mut map, now);
                let policy = self.policy_for(scope);
                map.insert(scope.clone(), ScopeBucket::new(policy, now));
            }
            let bucket = map.get_mut(scope).expect("scope inserted");
            bucket.refill(now);
            bucket.blocked_until = Some(bucket.blocked_until.map_or(until, |prev| prev.max(until)));
        }
    }

    #[cfg(test)]
    pub(crate) fn tracked_scope_count(&self) -> usize {
        self.scopes.lock().expect("chat rate limiter lock").len()
    }
}

/// Result of a bounded provider lookup for an `outcome_unknown` delivery part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatReconcileOutcome {
    /// Verified by non-secret idempotency/content digest that the provider accepted the message.
    ConfirmedDelivered {
        provider_key: Option<ExternalMessageKey>,
    },
    /// Verified that the provider does not hold this part; safe to reopen if attempts remain.
    ConfirmedNotApplied,
    /// Lookup was inconclusive; keep `outcome_unknown` up to [`MAX_RECONCILE_PROBES`].
    StillUnknown,
    /// No further evidence can arrive (a transport with no history probe whose receipt window
    /// has passed): dead-letter it for a person, as exhausted probes are.
    Unresolvable,
}

/// On whose word a part leaves `outcome_unknown` (finding 01 #6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileAuthority {
    /// The provider's own statement about the message, such as a signed status receipt. It
    /// settles the part whether or not a sweeper holds it.
    ProviderStatement,
    /// The reconcile sweep's probe. It settles only while `owner` still holds the part's live
    /// lease; otherwise nothing changes ([`ChatReconcileSettlement::LeaseLost`]).
    Sweep { owner: Uuid },
}

/// One `outcome_unknown` part a sweeper claimed, with what probing it needs.
#[derive(Debug, Clone)]
pub struct ClaimedUnknownPart {
    pub delivery: DeliveryRecord,
    pub part: StoredPart,
}

/// The reconcile sweep's queue: leased claims over due `outcome_unknown` chat parts, and the
/// refresh of approval cards whose decision closed off-chat.
#[async_trait]
pub trait ChatReconcileQueue: Send + Sync {
    /// Enqueues a card refresh for up to `limit` live approval-card prompts whose decision is no
    /// longer open, however it closed: decided on its page, expired or cancelled (fix-review 2.3).
    /// Concurrent sweepers take disjoint prompts. Returns how many prompts it refreshed.
    async fn refresh_closed_decision_cards(&self, limit: i64) -> AppResult<usize>;

    /// Leases up to `limit` due parts of non-workflow chat deliveries to `owner` for `lease`.
    /// Concurrent claimants get disjoint parts.
    async fn claim_unknown_parts(
        &self,
        owner: Uuid,
        limit: i64,
        lease: Duration,
    ) -> AppResult<Vec<ClaimedUnknownPart>>;

    /// Gives a claimed part back without a probe, to be looked at again at `until`. `false` when
    /// `owner` no longer holds it.
    async fn defer_unknown_part(
        &self,
        company_id: Uuid,
        part_id: DeliveryPartId,
        owner: Uuid,
        until: DateTime<Utc>,
    ) -> AppResult<bool>;
}

/// Durable outcome recorded by [`ChatDeliveryReconciler`] for one `outcome_unknown` part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatReconcileSettlement {
    Delivered,
    RequeuedForContinuation,
    RequeuedNotApplied,
    DeadLettered {
        class: FailureClass,
    },
    StillUnknown {
        probes_used: i32,
    },
    WorkflowOwnedRequiresEvidence,
    NotOutcomeUnknown,
    /// A sweep settlement whose lease had lapsed or passed to another sweeper: nothing changed.
    LeaseLost,
}

/// Persistence port settling non-workflow `outcome_unknown` chat delivery parts honestly.
#[async_trait]
pub trait ChatDeliveryReconciler: Send + Sync {
    async fn settle_unknown_part(
        &self,
        company_id: Uuid,
        delivery_id: DeliveryId,
        part_id: DeliveryPartId,
        outcome: ChatReconcileOutcome,
        authority: ReconcileAuthority,
    ) -> AppResult<ChatReconcileSettlement>;
}

/// Transport-neutral store tracking the last inbound customer message timestamp per
/// `(binding_id, external_thread_key)` so customer-care window policies (e.g., WhatsApp 24-hour
/// session window) can evaluate freshness deterministically without calling the provider.
#[async_trait]
pub trait CustomerCareWindowStore: Send + Sync {
    async fn last_inbound_customer_message_at(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        external_thread_key: &ExternalThreadKey,
    ) -> AppResult<Option<DateTime<Utc>>>;

    async fn record_inbound_customer_message_at(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        external_thread_key: &ExternalThreadKey,
        observed_at: DateTime<Utc>,
    ) -> AppResult<()>;
}

/// Provider delivery receipt state reported asynchronously via webhook (e.g., WhatsApp `statuses`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderDeliveryStatus {
    Sent,
    Delivered,
    Read,
    Failed,
}

/// Normalized provider status receipt carrying the provider message ID (`wamid`) and optional
/// non-secret opaque correlation `(delivery_id, part_index)` echoed by the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatusReceipt {
    pub provider_message_key: ExternalMessageKey,
    pub status: ProviderDeliveryStatus,
    pub correlated_delivery: Option<(DeliveryId, u16)>,
    pub failure_detail: Option<String>,
}

/// Result of applying an asynchronous provider status receipt to `message_deliveries`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusReceiptOutcome {
    Reconciled(ChatReconcileSettlement),
    RecordedTelemetry,
    Unmatched,
}

/// Persistence port applying asynchronous provider delivery status webhooks and resolving
/// `outcome_unknown` delivery parts cleanly.
#[async_trait]
pub trait DeliveryStatusReceiptStore: Send + Sync {
    async fn apply_provider_status_receipt(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        receipt: &ProviderStatusReceipt,
    ) -> AppResult<StatusReceiptOutcome>;
}

/// Thin provider egress interface wrapped by [`ChatDeliveryEngine`].
#[async_trait]
pub trait ChatEgressClient: Send + Sync {
    fn transport(&self) -> TransportKind;

    fn chunk_policy(&self) -> ChatChunkPolicy;

    /// Scopes paced for this delivery part (installation and optional external conversation).
    fn pacing_scopes(&self, delivery: &DeliveryRecord, part: &RenderedPart) -> Vec<PacingScope>;

    /// Executes one frozen provider send request. Must classify ambiguous timeouts/5xx as
    /// [`ProviderSendOutcome::OutcomeUnknown`] rather than blind retry.
    async fn send_part(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
    ) -> ProviderSendOutcome;

    /// Bounded provider lookup using the part's non-secret digest/idempotency marker. Absence is
    /// reported (`ConfirmedNotApplied`) only over a window that provably covers `sent_at`, the
    /// moment the request started; anything less is `StillUnknown`.
    async fn reconcile_part(
        &self,
        delivery: &DeliveryRecord,
        part: &RenderedPart,
        sent_at: Option<DateTime<Utc>>,
    ) -> ChatReconcileOutcome;

    /// Whether [`Self::reconcile_part`] can ever learn anything. A transport without a history
    /// API (WhatsApp) settles only through provider receipts, so the sweep never probes it.
    fn probes_history(&self) -> bool {
        true
    }
}

/// What the reconcile sweep needs from one transport's engine.
#[async_trait]
pub trait UnknownPartProber: Send + Sync {
    fn transport(&self) -> TransportKind;
    fn probes_history(&self) -> bool;
    async fn probe(&self, delivery: &DeliveryRecord, part: &StoredPart) -> ChatReconcileOutcome;
}

/// Shared resilient chat sender implementing [`TransportSender`].
pub struct ChatDeliveryEngine<C: ChatEgressClient> {
    client: C,
    limiter: Arc<ChatRateLimiter>,
}

impl<C: ChatEgressClient> ChatDeliveryEngine<C> {
    pub fn new(client: C, limiter: Arc<ChatRateLimiter>) -> Self {
        Self { client, limiter }
    }

    pub fn client(&self) -> &C {
        &self.client
    }

    pub fn limiter(&self) -> &Arc<ChatRateLimiter> {
        &self.limiter
    }

    /// Reconciles one `outcome_unknown` part via the underlying client and commits the honest
    /// transition through `reconciler`.
    pub async fn reconcile_unknown_part(
        &self,
        reconciler: &dyn ChatDeliveryReconciler,
        delivery: &DeliveryRecord,
        part: &StoredPart,
        authority: ReconcileAuthority,
    ) -> AppResult<ChatReconcileSettlement> {
        let outcome = self
            .client
            .reconcile_part(delivery, &part.rendered, part.request_started_at)
            .await;
        reconciler
            .settle_unknown_part(
                delivery.company_id,
                delivery.id,
                part.id,
                outcome,
                authority,
            )
            .await
    }
}

#[async_trait]
impl<C: ChatEgressClient> UnknownPartProber for ChatDeliveryEngine<C> {
    fn transport(&self) -> TransportKind {
        self.client.transport()
    }

    fn probes_history(&self) -> bool {
        self.client.probes_history()
    }

    async fn probe(&self, delivery: &DeliveryRecord, part: &StoredPart) -> ChatReconcileOutcome {
        self.client
            .reconcile_part(delivery, &part.rendered, part.request_started_at)
            .await
    }
}

#[async_trait]
impl<C: ChatEgressClient> TransportSender for ChatDeliveryEngine<C> {
    fn transport(&self) -> TransportKind {
        self.client.transport()
    }

    async fn send(&self, delivery: &DeliveryRecord, part: &RenderedPart) -> ProviderSendOutcome {
        let scopes = self.client.pacing_scopes(delivery, part);
        let now = Instant::now();
        if let Err(wait) = self.limiter.check_and_consume(&scopes, now) {
            let detail = FailureDetail::parse(format!(
                "Pacing backoff active for {}; retry in {}s",
                self.client.transport(),
                wait.as_secs()
            ))
            .expect("static pacing failure detail fits bound");
            return ProviderSendOutcome::RetryAfter {
                retry_after: wait,
                class: FailureClass::RateLimited,
                detail,
            };
        }

        let outcome = self.client.send_part(delivery, part).await;
        if let ProviderSendOutcome::RetryAfter {
            retry_after,
            class,
            detail,
        } = outcome
        {
            let clamped = clamp_retry_after(retry_after);
            self.limiter
                .record_retry_after(&scopes, clamped, Instant::now());
            return ProviderSendOutcome::RetryAfter {
                retry_after: clamped,
                class,
                detail,
            };
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_kit_delivery_rate_limiter_isolates_installations_clamps_and_evicts() {
        let limiter = ChatRateLimiter::new(
            TokenBucketPolicy {
                capacity: 2.0,
                refill_per_sec: 1.0,
            },
            TokenBucketPolicy {
                capacity: 2.0,
                refill_per_sec: 1.0,
            },
        );
        let now = Instant::now();
        let inst_a = InstallationId::random();
        let inst_b = InstallationId::random();

        // Throttle installation A with an extreme 0s and then 999s Retry-After; both clamp.
        limiter.record_retry_after(&[PacingScope::Installation(inst_a)], Duration::ZERO, now);
        let wait_min = limiter
            .check_and_consume(&[PacingScope::Installation(inst_a)], now)
            .unwrap_err();
        assert_eq!(wait_min, MIN_RETRY_AFTER);

        limiter.record_retry_after(
            &[PacingScope::Installation(inst_a)],
            Duration::from_secs(999),
            now,
        );
        let wait_max = limiter
            .check_and_consume(&[PacingScope::Installation(inst_a)], now)
            .unwrap_err();
        assert_eq!(wait_max, MAX_RETRY_AFTER);

        // Installation B is completely unaffected while A is backed off.
        assert!(
            limiter
                .check_and_consume(&[PacingScope::Installation(inst_b)], now)
                .is_ok()
        );
        assert!(
            limiter
                .check_and_consume(&[PacingScope::Installation(inst_b)], now)
                .is_ok()
        );
        // Third immediate call on B hits token-bucket pacing.
        assert!(
            limiter
                .check_and_consume(&[PacingScope::Installation(inst_b)], now)
                .is_err()
        );
        // After 1s refill, B proceeds again.
        assert!(
            limiter
                .check_and_consume(
                    &[PacingScope::Installation(inst_b)],
                    now + Duration::from_secs(2)
                )
                .is_ok()
        );
    }

    #[test]
    fn chat_kit_delivery_rate_limiter_bounds_tracked_scopes() {
        let limiter = ChatRateLimiter::default();
        let now = Instant::now();
        let inst = InstallationId::random();
        for idx in 0..(MAX_PACING_SCOPES + 128) {
            let scope = PacingScope::Conversation {
                installation_id: inst,
                conversation_key: format!("C{idx}"),
            };
            let _ = limiter.check_and_consume(&[scope], now);
        }
        assert!(limiter.tracked_scope_count() <= MAX_PACING_SCOPES);
    }
}
