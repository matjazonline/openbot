//! Shared webhook admission guard for installed chat transports (WM-P01-D1 §D1.4).
//!
//! Enforces:
//! 1. Strict raw body cap (`MAX_INBOUND_EVENT_PAYLOAD_BYTES`, 1 MiB) before parsing.
//! 2. Empty-body refusal (`400 Bad Request`).
//! 3. Provider-specific async signature/JWT & replay-window verification via [`WebhookVerifier`].
//! 4. Safe handling of provider challenge handshakes without writing tenant state.
//! 5. Atomic persistence via [`MonitoredInboundEventInbox::store_authenticated`] before returning
//!    `200 OK`, followed by a local [`InboundEventWakeups::notify`] hint.

use std::sync::Arc;

use async_trait::async_trait;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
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
}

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
        }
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
        let bytes = match to_bytes(body, MAX_INBOUND_EVENT_PAYLOAD_BYTES).await {
            Ok(bytes) => bytes,
            Err(_) => {
                self.record_rejection(transport, "payload_too_large");
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            }
        };
        if bytes.is_empty() {
            self.record_rejection(transport, "empty_body");
            return StatusCode::BAD_REQUEST.into_response();
        }

        let verified = match verifier.verify(headers, &bytes, now).await {
            Ok(verified) => verified,
            Err(rejection) => {
                self.record_rejection(transport, rejection.reason);
                return rejection.status.into_response();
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
            VerifiedWebhookEvent::Admit(event) => {
                if event.transport != verifier.transport() {
                    self.record_rejection(transport, "transport_mismatch");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                match self.inbox.store_authenticated(event).await {
                    Ok(outcome) => {
                        if outcome.was_stored() {
                            self.wakeups.notify();
                        }
                        StatusCode::OK.into_response()
                    }
                    Err(_) => {
                        warn!(
                            transport,
                            "Webhook admission failed to persist authenticated event to durable inbox"
                        );
                        self.record_rejection(transport, "storage_error");
                        StatusCode::INTERNAL_SERVER_ERROR.into_response()
                    }
                }
            }
            VerifiedWebhookEvent::AdmitBatch(events) => {
                let mut any_stored = false;
                for event in events {
                    if event.transport != verifier.transport() {
                        self.record_rejection(transport, "transport_mismatch");
                        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                    }
                    match self.inbox.store_authenticated(event).await {
                        Ok(outcome) => {
                            if outcome.was_stored() {
                                any_stored = true;
                            }
                        }
                        Err(_) => {
                            warn!(
                                transport,
                                "Webhook batch admission failed to persist authenticated event to durable inbox"
                            );
                            self.record_rejection(transport, "storage_error");
                            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                        }
                    }
                }
                if any_stored {
                    self.wakeups.notify();
                }
                StatusCode::OK.into_response()
            }
        }
    }

    fn record_rejection(&self, transport: &'static str, reason: &'static str) {
        self.monitoring.increment_counter(
            "webhook_admission_rejected_total",
            1,
            &[("transport", transport), ("reason", reason)],
        );
    }
}
