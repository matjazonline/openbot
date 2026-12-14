//! Shared zero-egress-compliant HTTP client for chat transport adapters (WM-P01-D1 §D1.4).
//!
//! Constructs every outbound `reqwest::Client` strictly via [`crate::adapters::guarded_http::client`]
//! and resolves every URL through [`crate::adapters::guarded_http::request_url`] so SSRF rules,
//! pinned DNS, no-redirect guarantees, and sandbox egress walls apply uniformly across Slack,
//! Microsoft Teams, and WhatsApp.

use std::{collections::BTreeMap, time::Duration};

use chrono::Utc;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

use crate::{
    adapters::{
        guarded_http::{self, HttpDestinationPolicy},
        redaction::redact_text,
    },
    application::workflow::http::{HttpMethod, HttpOrigin, HttpPath, HttpRequest},
    entities::transport::FailureClass,
    transport::{
        FailureDetail, ProviderSendOutcome,
        chat_kit::{MAX_RETRY_AFTER, MIN_RETRY_AFTER, delivery::clamp_retry_after},
    },
};

/// Explicit per-request timeout strictly below `DeliveryWorker`'s 30s `PROVIDER_TIMEOUT`.
pub const CHAT_HTTP_TIMEOUT: Duration = Duration::from_secs(15);
/// Hard cap on provider response bytes read into memory (256 KiB).
pub const MAX_CHAT_HTTP_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
pub struct ChatHttpRequest {
    pub origin: HttpOrigin,
    pub method: HttpMethod,
    pub path: HttpPath,
    pub headers: BTreeMap<String, String>,
    pub bearer_token: Option<SecretString>,
    pub json_body: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct ChatHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl ChatHttpResponse {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_slice(&self.body).map_err(|error| error.to_string())
    }
}

/// Explicit outcome classification preserving `429 Retry-After`, `4xx Terminal`, and post-dispatch
/// ambiguous `5xx`/timeout semantics for [`ProviderSendOutcome`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatHttpError {
    /// Destination blocked by [`HttpDestinationPolicy`] (private/reserved/sandbox wall) before
    /// any network request was sent.
    PolicyRefused { detail: String },
    /// Provider returned `429 Too Many Requests` with clamped retry delay.
    RateLimited {
        retry_after: Duration,
        detail: String,
    },
    /// Provider returned `401` or `403`.
    AuthRejected { status: u16, detail: String },
    /// Provider returned `404` or `410`.
    DestinationUnavailable { status: u16, detail: String },
    /// Provider returned another non-retryable `4xx`.
    ClientRejected { status: u16, detail: String },
    /// Provider response exceeded the explicit caller-configured byte cap before allocation.
    BodyTooLarge { limit: usize },
    /// Request was dispatched and timed out, dropped, or returned `5xx`; provider may have acted.
    Ambiguous { class: FailureClass, detail: String },
    /// Nothing reached the provider: the host did not resolve, or the connection (TCP or TLS)
    /// was never established. Safe to retry (finding 01 #7).
    Unsent { class: FailureClass, detail: String },
}

impl ChatHttpError {
    pub fn into_provider_outcome(self) -> ProviderSendOutcome {
        match self {
            Self::PolicyRefused { detail } => ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: bounded_failure_detail(&detail),
            },
            Self::RateLimited {
                retry_after,
                detail,
            } => ProviderSendOutcome::RetryAfter {
                retry_after: clamp_retry_after(retry_after),
                class: FailureClass::RateLimited,
                detail: bounded_failure_detail(&detail),
            },
            Self::AuthRejected { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::Authentication,
                detail: bounded_failure_detail(&detail),
            },
            Self::DestinationUnavailable { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: bounded_failure_detail(&detail),
            },
            Self::ClientRejected { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::InvalidPayload,
                detail: bounded_failure_detail(&detail),
            },
            Self::BodyTooLarge { limit } => ProviderSendOutcome::Terminal {
                class: FailureClass::InvalidPayload,
                detail: bounded_failure_detail(&format!(
                    "Provider response exceeded {limit}-byte cap"
                )),
            },
            Self::Ambiguous { class, detail } => ProviderSendOutcome::OutcomeUnknown {
                class,
                detail: bounded_failure_detail(&detail),
            },
            Self::Unsent { class, detail } => ProviderSendOutcome::Retryable {
                class,
                detail: bounded_failure_detail(&detail),
            },
        }
    }
}

/// Shared guarded HTTP transport for all chat provider adapters.
#[derive(Clone)]
pub struct ChatHttpClient {
    policy: HttpDestinationPolicy,
    timeout: Duration,
}

impl ChatHttpClient {
    pub fn new(policy: HttpDestinationPolicy) -> Self {
        Self {
            policy,
            timeout: CHAT_HTTP_TIMEOUT,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn policy(&self) -> &HttpDestinationPolicy {
        &self.policy
    }

    /// Executes one bounded, SSRF- and egress-policy-checked HTTP request.
    pub async fn send(&self, request: ChatHttpRequest) -> Result<ChatHttpResponse, ChatHttpError> {
        self.send_inner(request, None, MAX_CHAT_HTTP_RESPONSE_BYTES)
            .await
    }

    /// Executes one bounded, SSRF- and egress-policy-checked `application/x-www-form-urlencoded`
    /// request (for OAuth token exchange endpoints).
    pub async fn send_form(
        &self,
        request: ChatHttpRequest,
        form: &[(String, String)],
    ) -> Result<ChatHttpResponse, ChatHttpError> {
        self.send_inner(request, Some(form), MAX_CHAT_HTTP_RESPONSE_BYTES)
            .await
    }

    /// Downloads bounded binary media bytes through `guarded_http`, refusing declared or streamed
    /// payloads larger than `max_bytes` before buffering them in memory.
    pub async fn download_bytes(
        &self,
        request: ChatHttpRequest,
        max_bytes: usize,
    ) -> Result<ChatHttpResponse, ChatHttpError> {
        self.send_inner(request, None, max_bytes).await
    }

    async fn send_inner(
        &self,
        request: ChatHttpRequest,
        form: Option<&[(String, String)]>,
        max_response_bytes: usize,
    ) -> Result<ChatHttpResponse, ChatHttpError> {
        let client = guarded_http::resolve_client(&self.policy, &request.origin)
            .await
            .map_err(|refusal| match refusal {
                guarded_http::ClientRefusal::Refused => ChatHttpError::PolicyRefused {
                    detail: "Outbound chat destination is refused by HTTP destination policy"
                        .into(),
                },
                guarded_http::ClientRefusal::Unresolved => ChatHttpError::Unsent {
                    class: FailureClass::Network,
                    detail: "Chat provider host could not be resolved".into(),
                },
            })?;

        let workflow_req = HttpRequest {
            method: request.method,
            path: request.path.clone(),
            headers: BTreeMap::new(),
            body: None,
        };
        let url = guarded_http::request_url(&request.origin, &workflow_req).map_err(|_| {
            ChatHttpError::ClientRejected {
                status: 400,
                detail: "Invalid outbound chat request URL".into(),
            }
        })?;
        let method =
            reqwest::Method::from_bytes(request.method.as_str().as_bytes()).map_err(|_| {
                ChatHttpError::ClientRejected {
                    status: 400,
                    detail: "Invalid HTTP method".into(),
                }
            })?;

        let mut outgoing = client
            .request(method, url)
            .map_err(|_| ChatHttpError::PolicyRefused {
                detail: "Outbound chat destination is outside the resolved origin".into(),
            })?
            .timeout(self.timeout);
        for (name, value) in &request.headers {
            outgoing = outgoing.header(name.as_str(), value.as_str());
        }
        if let Some(secret) = &request.bearer_token {
            outgoing = outgoing.bearer_auth(secret.expose_secret());
        }
        if let Some(form_fields) = form {
            outgoing = outgoing.form(form_fields);
        } else if let Some(body) = &request.json_body {
            outgoing = outgoing.json(body);
        }

        let response = match outgoing.send().await {
            Ok(resp) => resp,
            Err(error) => {
                let is_connect = error.is_connect();
                let is_timeout = error.is_timeout();
                // Strip the URL before formatting so capability-bearing paths (such as Slack's
                // interactivity `response_url`) never appear in error strings or logs.
                let redacted = redact_text(
                    &error.without_url().to_string(),
                    request.bearer_token.as_ref(),
                );
                // A connection that was never established (refused, unreachable, TLS handshake)
                // carried no request: retry it. Anything after that may have reached the provider.
                if is_connect {
                    return Err(ChatHttpError::Unsent {
                        class: FailureClass::Network,
                        detail: format!("Chat provider connection failed: {redacted}"),
                    });
                }
                let class = if is_timeout {
                    FailureClass::Timeout
                } else {
                    FailureClass::Network
                };
                return Err(ChatHttpError::Ambiguous {
                    class,
                    detail: format!("Chat provider request did not confirm completion: {redacted}"),
                });
            }
        };

        let status = response.status().as_u16();
        let retry_after_header = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        let mut headers = BTreeMap::new();
        for (name, value) in response.headers() {
            if let Ok(text) = value.to_str()
                && text.len() <= 512
            {
                headers.insert(
                    name.as_str().to_ascii_lowercase(),
                    redact_text(text, request.bearer_token.as_ref()),
                );
            }
        }

        let bytes =
            read_bounded_body(response, request.bearer_token.as_ref(), max_response_bytes).await?;

        if (200..300).contains(&status) {
            return Ok(ChatHttpResponse {
                status,
                headers,
                body: bytes,
            });
        }

        let raw_snippet = String::from_utf8_lossy(&bytes);
        let snippet = redact_text(
            truncate_chars(&raw_snippet, 200),
            request.bearer_token.as_ref(),
        );

        match status {
            429 => {
                let parsed = retry_after_header
                    .as_deref()
                    .and_then(parse_retry_after)
                    .unwrap_or(MIN_RETRY_AFTER);
                Err(ChatHttpError::RateLimited {
                    retry_after: clamp_retry_after(parsed),
                    detail: format!("Provider rate-limited (HTTP 429): {snippet}"),
                })
            }
            401 | 403 => Err(ChatHttpError::AuthRejected {
                status,
                detail: format!("Provider authentication refused (HTTP {status}): {snippet}"),
            }),
            404 | 410 => Err(ChatHttpError::DestinationUnavailable {
                status,
                detail: format!("Provider destination unavailable (HTTP {status}): {snippet}"),
            }),
            400..=499 => Err(ChatHttpError::ClientRejected {
                status,
                detail: format!("Provider rejected payload (HTTP {status}): {snippet}"),
            }),
            _ => Err(ChatHttpError::Ambiguous {
                class: FailureClass::ProviderFault,
                detail: format!("Provider returned ambiguous HTTP {status}: {snippet}"),
            }),
        }
    }
}

async fn read_bounded_body(
    mut response: reqwest::Response,
    secret: Option<&SecretString>,
    max_bytes: usize,
) -> Result<Vec<u8>, ChatHttpError> {
    if response
        .content_length()
        .is_some_and(|n| n > max_bytes as u64)
    {
        return Err(ChatHttpError::BodyTooLarge { limit: max_bytes });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        let redacted = redact_text(&error.to_string(), secret);
        ChatHttpError::Ambiguous {
            class: FailureClass::Network,
            detail: format!("Provider response body truncated: {redacted}"),
        }
    })? {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(ChatHttpError::BodyTooLarge { limit: max_bytes });
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Parses an HTTP `Retry-After` header (integer seconds or RFC 2822 HTTP-date) clamped to
/// `[MIN_RETRY_AFTER, MAX_RETRY_AFTER]`.
pub fn parse_retry_after(value: &str) -> Option<Duration> {
    let trimmed = value.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(clamp_retry_after(Duration::from_secs(secs)));
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(trimmed) {
        let now = Utc::now();
        let diff = dt.with_timezone(&Utc).signed_duration_since(now);
        let secs = diff.num_seconds().max(0) as u64;
        return Some(Duration::from_secs(secs).clamp(MIN_RETRY_AFTER, MAX_RETRY_AFTER));
    }
    None
}

fn truncate_chars(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => &text[..idx],
        None => text,
    }
}

fn bounded_failure_detail(detail: &str) -> FailureDetail {
    let mut sanitized = String::with_capacity(detail.len().min(512));
    let mut prev_space = true;
    for ch in detail.chars() {
        let mapped = if ch.is_control() || ch.is_whitespace() {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !prev_space {
                sanitized.push(' ');
                prev_space = true;
            }
        } else {
            sanitized.push(mapped);
            prev_space = false;
        }
        if sanitized.len() >= crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES {
            break;
        }
    }
    let mut text = sanitized.trim().to_string();
    if text.len() > crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES {
        let mut end = crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text = text.trim().to_string();
    }
    if text.is_empty() {
        text = "Chat provider request failed".into();
    }
    FailureDetail::parse(text).unwrap_or_else(|_| {
        FailureDetail::parse("Chat provider request failed").expect("static ASCII failure detail")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_to(origin: &str) -> ChatHttpRequest {
        ChatHttpRequest {
            origin: HttpOrigin::parse(origin).unwrap(),
            method: HttpMethod::Post,
            path: HttpPath::parse("/api/chat.postMessage").unwrap(),
            headers: BTreeMap::new(),
            bearer_token: None,
            json_body: Some(serde_json::json!({ "text": "hi" })),
        }
    }

    /// Finding 01 #7: a connection that is refused carried no request, so it is retryable,
    /// never an unknown outcome.
    #[tokio::test]
    async fn a_refused_connection_is_retryable_not_unknown() {
        let client = ChatHttpClient::new(
            HttpDestinationPolicy::new(["http://127.0.0.1:9".to_string()]).unwrap(),
        );
        let error = client
            .send(request_to("http://127.0.0.1:9"))
            .await
            .unwrap_err();
        assert!(matches!(error, ChatHttpError::Unsent { .. }), "{error:?}");
        assert!(matches!(
            error.into_provider_outcome(),
            ProviderSendOutcome::Retryable { .. }
        ));
    }

    /// Finding 01 #7: a host that does not resolve is not a policy refusal: retryable.
    #[tokio::test]
    async fn an_unresolvable_host_is_retryable_not_a_policy_refusal() {
        let client = ChatHttpClient::new(HttpDestinationPolicy::default());
        let error = client
            .send(request_to("https://openbot-chat-test.invalid"))
            .await
            .unwrap_err();
        assert!(matches!(error, ChatHttpError::Unsent { .. }), "{error:?}");

        // A destination the policy refuses stays terminal.
        let refused = client
            .send(request_to("http://127.0.0.1:9"))
            .await
            .unwrap_err();
        assert!(
            matches!(refused, ChatHttpError::PolicyRefused { .. }),
            "{refused:?}"
        );
        assert!(matches!(
            refused.into_provider_outcome(),
            ProviderSendOutcome::Terminal { .. }
        ));
    }
}
