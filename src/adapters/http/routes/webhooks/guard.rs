//! Shared webhook admission guard for installed chat transports (WM-P01-D1 §D1.4).
//!
//! Enforces:
//! 1. Strict raw body cap (`MAX_INBOUND_EVENT_PAYLOAD_BYTES`, 1 MiB) before parsing.
//! 2. Empty-body refusal (`400 Bad Request`).
//! 3. Provider-specific async signature/JWT & replay-window verification via [`WebhookVerifier`].
//! 4. Safe handling of provider challenge handshakes without writing tenant state.
//! 5. Atomic persistence via [`MonitoredInboundEventInbox::store_authenticated`] before returning
//!    `200 OK`, followed by a local [`InboundEventWakeups::notify`] hint.
//! 6. A process-wide bound on unauthenticated work: reading, parsing and verifying a body (which
//!    for per-installation secrets includes a tenant lookup and a credential decryption) holds one
//!    of [`MAX_CONCURRENT_UNVERIFIED`] permits; with none free the request is refused with `503`
//!    before its body is read, and the provider retries. A permit is held for at most
//!    [`UNVERIFIED_WORK_DEADLINE`]: a sender that trickles or stalls its body, or a verification
//!    that waits on a slow key host, is answered `503` and gives its permit back. Verified events
//!    are stored outside the bound (finding 01 #11).

use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use tokio::sync::Semaphore;
use tracing::warn;

use crate::{
    domain::monitoring::MonitoringService,
    entities::transport::TransportKind,
    services::inbound_event_worker::InboundEventWakeups,
    transport::{
        AuthenticatedInboundEvent, InboundEventInbox, MAX_INBOUND_EVENT_PAYLOAD_BYTES,
        MonitoredInboundEventInbox,
    },
};

/// What a verified webhook request asks the admission guard to do.
pub enum VerifiedWebhookEvent {
    /// Respond directly to a provider handshake (e.g., Slack `url_verification`) without writing
    /// to `inbound_events` or touching tenant state.
    Challenge(Response),
    /// Persist this authenticated event into `inbound_events` before returning `200 OK`.
    Admit(AuthenticatedInboundEvent),
    /// Persist every authenticated event fanned out from one batched provider webhook payload
    /// (e.g., Meta WhatsApp `entry[]` / `changes[]` / `messages[]` / `statuses[]`) before
    /// returning `200 OK`.
    AdmitBatch(Vec<AuthenticatedInboundEvent>),
    /// Persist this authenticated event, then answer with `Response` instead of an empty `200`:
    /// for providers that read the acknowledgement's body, such as a Teams `invoke`.
    AdmitThenRespond(AuthenticatedInboundEvent, Response),
}

/// How many webhook requests may be read and verified at once in this process. Verification is
/// cheap per request, so this only binds under a flood; the refused requests get `503`, which
/// every chat provider retries.
pub const MAX_CONCURRENT_UNVERIFIED: usize = 64;

/// The longest one unauthenticated request may hold a permit: reading its body plus verifying it.
/// Without it, 64 connections that never finish their bodies would refuse every provider's
/// webhooks for as long as they stay open.
pub const UNVERIFIED_WORK_DEADLINE: Duration = Duration::from_secs(10);

static UNVERIFIED_PERMITS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_UNVERIFIED);

/// Low-cardinality rejection returned by a [`WebhookVerifier`]. Never embeds secrets or raw bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebhookRejection {
    pub status: StatusCode,
    pub reason: &'static str,
}

impl WebhookRejection {
    pub const fn unauthorized(reason: &'static str) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            reason,
        }
    }

    pub const fn bad_request(reason: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            reason,
        }
    }

    pub const fn forbidden(reason: &'static str) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            reason,
        }
    }

    pub const fn not_found(reason: &'static str) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            reason,
        }
    }

    /// A dependency needed to authenticate the request is down; the provider should retry.
    pub const fn unavailable(reason: &'static str) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            reason,
        }
    }

    pub const fn internal(reason: &'static str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            reason,
        }
    }
}

/// Provider-specific signature, replay-window, and tenant lookup verifier plugged into
/// [`WebhookAdmissionGuard`].
#[async_trait]
pub trait WebhookVerifier: Send + Sync {
    fn transport(&self) -> TransportKind;

    async fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, WebhookRejection>;
}

/// Reusable Axum admission guard enforcing payload bounds, signature/JWT verification, atomic
/// inbox persistence before `200 OK`, and secret-free metrics emission.
#[derive(Clone)]
pub struct WebhookAdmissionGuard {
    inbox: Arc<MonitoredInboundEventInbox>,
    wakeups: InboundEventWakeups,
    monitoring: Arc<dyn MonitoringService>,
    unverified_permits: &'static Semaphore,
}

impl WebhookAdmissionGuard {
    pub fn new(
        inbox: Arc<dyn InboundEventInbox>,
        wakeups: InboundEventWakeups,
        monitoring: Arc<dyn MonitoringService>,
    ) -> Self {
        Self {
            inbox: Arc::new(MonitoredInboundEventInbox::new(inbox, monitoring.clone())),
            wakeups,
            monitoring,
            unverified_permits: &UNVERIFIED_PERMITS,
        }
    }

    /// Uses `permits` instead of the process-wide bound, so a test can exhaust its own pool
    /// without starving every other test's webhooks.
    #[cfg(test)]
    pub fn with_unverified_permits(mut self, permits: &'static Semaphore) -> Self {
        self.unverified_permits = permits;
        self
    }

    /// Reads the bounded raw body, verifies signature & replay window via `verifier`, and
    /// persists to `inbound_events` before acknowledging `200 OK`.
    pub async fn admit(
        &self,
        verifier: &dyn WebhookVerifier,
        headers: &HeaderMap,
        body: Body,
    ) -> Response {
        self.admit_at(verifier, headers, body, Utc::now()).await
    }

    pub async fn admit_at(
        &self,
        verifier: &dyn WebhookVerifier,
        headers: &HeaderMap,
        body: Body,
        now: DateTime<Utc>,
    ) -> Response {
        let transport = verifier.transport().as_str();
        let verified = {
            let Ok(_permit) = self.unverified_permits.try_acquire() else {
                self.record_rejection(transport, "unverified_work_saturated");
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            };
            match tokio::time::timeout(
                UNVERIFIED_WORK_DEADLINE,
                self.read_and_verify(verifier, headers, body, now),
            )
            .await
            {
                Ok(Ok(verified)) => verified,
                Ok(Err(status)) => return status.into_response(),
                Err(_) => {
                    self.record_rejection(transport, "unverified_work_timeout");
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
            }
        };

        match verified {
            VerifiedWebhookEvent::Challenge(response) => {
                self.monitoring.increment_counter(
                    "webhook_challenge_total",
                    1,
                    &[("transport", transport)],
                );
                response
            }
            VerifiedWebhookEvent::Admit(event) => match self.store(verifier, vec![event]).await {
                Ok(()) => StatusCode::OK.into_response(),
                Err(status) => status.into_response(),
            },
            VerifiedWebhookEvent::AdmitBatch(events) => match self.store(verifier, events).await {
                Ok(()) => StatusCode::OK.into_response(),
                Err(status) => status.into_response(),
            },
            VerifiedWebhookEvent::AdmitThenRespond(event, response) => {
                match self.store(verifier, vec![event]).await {
                    Ok(()) => response,
                    Err(status) => status.into_response(),
                }
            }
        }
    }

    /// Reads the bounded body and verifies it. Everything here runs before the request is known
    /// to come from the provider.
    async fn read_and_verify(
        &self,
        verifier: &dyn WebhookVerifier,
        headers: &HeaderMap,
        body: Body,
        now: DateTime<Utc>,
    ) -> Result<VerifiedWebhookEvent, StatusCode> {
        let transport = verifier.transport().as_str();
        let bytes = to_bytes(body, MAX_INBOUND_EVENT_PAYLOAD_BYTES)
            .await
            .map_err(|_| {
                self.record_rejection(transport, "payload_too_large");
                StatusCode::PAYLOAD_TOO_LARGE
            })?;
        if bytes.is_empty() {
            self.record_rejection(transport, "empty_body");
            return Err(StatusCode::BAD_REQUEST);
        }
        verifier
            .verify(headers, &bytes, now)
            .await
            .map_err(|rejection| {
                self.record_rejection(transport, rejection.reason);
                rejection.status
            })
    }

    /// Stores verified events durably, then wakes the worker when any was new. A refusal is the
    /// status to answer with instead of the acknowledgement.
    async fn store(
        &self,
        verifier: &dyn WebhookVerifier,
        events: Vec<AuthenticatedInboundEvent>,
    ) -> Result<(), StatusCode> {
        let transport = verifier.transport().as_str();
        let mut any_stored = false;
        for event in events {
            if event.transport != verifier.transport() {
                self.record_rejection(transport, "transport_mismatch");
                return Err(StatusCode::INTERNAL_SERVER_ERROR);
            }
            match self.inbox.store_authenticated(event).await {
                Ok(outcome) => any_stored |= outcome.was_stored(),
                Err(_) => {
                    warn!(
                        transport,
                        "Webhook admission failed to persist authenticated event to durable inbox"
                    );
                    self.record_rejection(transport, "storage_error");
                    return Err(StatusCode::INTERNAL_SERVER_ERROR);
                }
            }
        }
        if any_stored {
            self.wakeups.notify();
        }
        Ok(())
    }

    fn record_rejection(&self, transport: &'static str, reason: &'static str) {
        self.monitoring.increment_counter(
            "webhook_admission_rejected_total",
            1,
            &[("transport", transport), ("reason", reason)],
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::adapters::monitoring::InMemoryMonitor;

    struct CountingVerifier(AtomicUsize);

    #[async_trait]
    impl WebhookVerifier for CountingVerifier {
        fn transport(&self) -> TransportKind {
            TransportKind::Slack
        }

        async fn verify(
            &self,
            _headers: &HeaderMap,
            _raw_body: &[u8],
            _now: DateTime<Utc>,
        ) -> Result<VerifiedWebhookEvent, WebhookRejection> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(WebhookRejection::unauthorized("test_refusal"))
        }
    }

    struct NoInbox;

    #[async_trait]
    impl InboundEventInbox for NoInbox {
        async fn store_authenticated(
            &self,
            _event: AuthenticatedInboundEvent,
        ) -> crate::app_error::AppResult<crate::transport::InboundEventStoreOutcome> {
            unreachable!("nothing in these tests verifies")
        }
    }

    /// Finding 01 #11: with every unverified-work permit taken, a request is refused with `503`
    /// before its body is read or verified, so a flood cannot queue unbounded parsing, lookups
    /// and decryptions. Once a permit frees, requests are verified again.
    #[tokio::test]
    async fn a_saturated_guard_refuses_before_reading_or_verifying() {
        let permits: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
        let guard = WebhookAdmissionGuard::new(
            Arc::new(NoInbox),
            InboundEventWakeups::new(),
            Arc::new(InMemoryMonitor::new()),
        )
        .with_unverified_permits(permits);
        let verifier = CountingVerifier(AtomicUsize::new(0));

        let held = permits.try_acquire().unwrap();
        let refused = guard
            .admit(&verifier, &HeaderMap::new(), Body::from("{}"))
            .await;
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(verifier.0.load(Ordering::SeqCst), 0, "nothing was verified");

        drop(held);
        let verified = guard
            .admit(&verifier, &HeaderMap::new(), Body::from("{}"))
            .await;
        assert_eq!(verified.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(verifier.0.load(Ordering::SeqCst), 1);
        assert_eq!(permits.available_permits(), 1, "the permit is returned");
    }

    /// FC-P01-B1-F1: a sender that never finishes its body holds its permit only until the
    /// deadline, then gets `503` and gives the permit back, so later requests are verified.
    #[tokio::test(start_paused = true)]
    async fn a_stalled_body_gives_its_permit_back_at_the_deadline() {
        let permits: &'static Semaphore = Box::leak(Box::new(Semaphore::new(1)));
        let guard = WebhookAdmissionGuard::new(
            Arc::new(NoInbox),
            InboundEventWakeups::new(),
            Arc::new(InMemoryMonitor::new()),
        )
        .with_unverified_permits(permits);
        let verifier = CountingVerifier(AtomicUsize::new(0));
        let stalled =
            Body::from_stream(futures::stream::pending::<Result<Vec<u8>, std::io::Error>>());

        let started = tokio::time::Instant::now();
        let timed_out = guard.admit(&verifier, &HeaderMap::new(), stalled).await;
        assert_eq!(timed_out.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(started.elapsed(), UNVERIFIED_WORK_DEADLINE);
        assert_eq!(verifier.0.load(Ordering::SeqCst), 0);
        assert_eq!(permits.available_permits(), 1, "the permit is returned");

        let verified = guard
            .admit(&verifier, &HeaderMap::new(), Body::from("{}"))
            .await;
        assert_eq!(verified.status(), StatusCode::UNAUTHORIZED);
    }
}
