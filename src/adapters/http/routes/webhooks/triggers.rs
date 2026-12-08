//! Public signed inbound webhook trigger route (`POST /hooks/{company_slug}/{endpoint_key}`).
//!
//! Bypasses session cookies and relies exclusively on per-trigger cryptographic signature
//! verification, hard payload caps, pre-parse ingress rate limiting, and atomic inbox persistence.

#[cfg(test)]
use std::sync::Arc;

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use chrono::Utc;

use crate::adapters::http::app_state::AppState;
use crate::adapters::webhooks::ingress::{WebhookIngressBody, WebhookIngressService};
use crate::application::transport::MAX_INBOUND_EVENT_PAYLOAD_BYTES;
use crate::application::workflow::trigger_admission::CompanyExecutionPolicy;
use crate::application::workflow::webhook_trigger::{WebhookDeliveryInbox, WebhookIngressStore};

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/hooks/{company_slug}/{endpoint_key}",
        post(receive_trigger_webhook),
    )
}

/// Standalone router mounted directly over a [`WebhookIngressService`] for focused HTTP tests.
#[cfg(test)]
pub fn standalone_router<S, P>(ingress: Arc<WebhookIngressService<S, P>>) -> Router
where
    S: WebhookIngressStore + WebhookDeliveryInbox + 'static,
    P: CompanyExecutionPolicy + 'static,
{
    Router::new()
        .route(
            "/hooks/{company_slug}/{endpoint_key}",
            post(receive_trigger_webhook_with_service::<S, P>),
        )
        .with_state(ingress)
}

async fn receive_trigger_webhook(
    State(state): State<AppState>,
    Path((company_slug, endpoint_key)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let ingress = state.workflow.webhook_ingress();
    dispatch_webhook_body(
        ingress.as_ref(),
        &company_slug,
        &endpoint_key,
        &headers,
        body,
    )
    .await
}

#[cfg(test)]
async fn receive_trigger_webhook_with_service<S, P>(
    State(ingress): State<Arc<WebhookIngressService<S, P>>>,
    Path((company_slug, endpoint_key)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response
where
    S: WebhookIngressStore + WebhookDeliveryInbox + 'static,
    P: CompanyExecutionPolicy + 'static,
{
    dispatch_webhook_body(
        ingress.as_ref(),
        &company_slug,
        &endpoint_key,
        &headers,
        body,
    )
    .await
}

async fn dispatch_webhook_body<S, P>(
    ingress: &WebhookIngressService<S, P>,
    company_slug: &str,
    endpoint_key: &str,
    headers: &HeaderMap,
    body: Body,
) -> Response
where
    S: WebhookIngressStore + WebhookDeliveryInbox,
    P: CompanyExecutionPolicy,
{
    let raw_bytes = match to_bytes(body, MAX_INBOUND_EVENT_PAYLOAD_BYTES + 1).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(WebhookIngressBody {
                    accepted: false,
                    delivery_id: None,
                    duplicate: None,
                    error: Some("Webhook payload exceeds maximum allowed size"),
                }),
            )
                .into_response();
        }
    };

    if raw_bytes.len() > MAX_INBOUND_EVENT_PAYLOAD_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(WebhookIngressBody {
                accepted: false,
                delivery_id: None,
                duplicate: None,
                error: Some("Webhook payload exceeds maximum allowed size"),
            }),
        )
            .into_response();
    }

    let outcome = ingress
        .handle_delivery(
            company_slug,
            endpoint_key,
            headers,
            raw_bytes.to_vec(),
            Utc::now(),
        )
        .await;

    (outcome.status, Json(outcome.body)).into_response()
}
