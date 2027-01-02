//! rmcp's stock reqwest adapter buffers unbounded JSON/error bodies. Enforce byte ceilings before
//! parsing either JSON or SSE, and never include remote errors, headers or bodies in diagnostics.
pub(super) fn retry_after(response: &reqwest::Response) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::{DateTime, TimeDelta, Utc};
    if response.status() != StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    let now = Utc::now();
    let minimum = now + TimeDelta::seconds(1);
    let retry = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            if let Ok(seconds) = value.parse::<i64>() {
                Some(
                    TimeDelta::try_seconds(seconds.max(1))
                        .and_then(|delay| now.checked_add_signed(delay))
                        .unwrap_or(DateTime::<Utc>::MAX_UTC),
                )
            } else {
                DateTime::parse_from_rfc2822(value)
                    .ok()
                    .map(|date| date.to_utc())
            }
        })
        .unwrap_or(minimum);
    Some(retry.max(minimum))
}

use super::preparation::{Control, HttpLifetime};
use crate::application::services::mcp_client::{
    McpPreparation, McpPreparationFailure, McpSessionBudget,
};
#[cfg(test)]
#[path = "body_lifetime_tests.rs"]
mod body_lifetime_tests;
use futures::{StreamExt, stream::BoxStream};
use reqwest::{
    Method, StatusCode,
    header::{HeaderName, HeaderValue},
};
use rmcp::{
    model::ClientJsonRpcMessage,
    transport::streamable_http_client::{
        SseError, StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
    },
};
use secrecy::{ExposeSecret, SecretString};
use sse_stream::{Sse, SseStream};
use std::{collections::HashMap, io, sync::Arc};

pub(super) type Error = StreamableHttpError<HttpFailure>;

#[derive(Debug, thiserror::Error)]
pub(super) enum HttpFailure {
    #[error("MCP service rejected the configured credentials")]
    Authentication,
    #[error("MCP service quota exceeded")]
    Quota,
    #[error("MCP HTTP operation failed")]
    Unavailable,
    #[error("google_mcp_screening_blocked")]
    Screening,
}
#[derive(Clone)]
pub(super) struct BoundedHttp {
    pub client: reqwest::Client,
    pub remaining: Arc<std::sync::atomic::AtomicUsize>,
    pub control: Control,
    pub lifetime: Arc<HttpLifetime>,
    pub cleanup: Cleanup,
}
#[derive(Clone)]
pub(super) struct Cleanup {
    pub client: reqwest::Client,
    pub endpoint: String,
    pub screening_denied: Arc<std::sync::atomic::AtomicBool>,
    pub budget: Option<McpSessionBudget>,
    pub review_control: Option<McpPreparation>,
    pub token: Option<SecretString>,
    pub session: Arc<std::sync::Mutex<Option<SessionIdentity>>>,
    pub pending_call: Arc<std::sync::Mutex<Option<rmcp::model::RequestId>>>,
    pub gate: Arc<tokio::sync::Mutex<()>>,
    #[cfg(test)]
    pub registration_probe: Option<Arc<super::registration_test_support::RegistrationProbe>>,
    #[cfg(test)]
    pub scripted_target: Option<String>,
}
#[derive(Clone)]
pub(super) struct SessionIdentity {
    id: Option<String>,
    headers: HashMap<HeaderName, HeaderValue>,
}
impl Cleanup {
    fn charge(&self) -> Result<(), Error> {
        if let Some(budget) = &self.budget {
            budget.take().map_err(|_| failed())?;
        }
        Ok(())
    }

    async fn charge_cleanup(&self) -> Result<(), Error> {
        if let Some(control) = &self.review_control {
            control.check().await.map_err(|_| failed())?;
        }
        self.charge()
    }

    fn remember_throttle(&self, response: &reqwest::Response) {
        if let (Some(budget), Some(retry)) = (&self.budget, retry_after(response)) {
            budget.record_retry_after(retry);
        }
    }

    pub(super) fn screening_denied(&self) -> bool {
        self.screening_denied
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn request_target<'a>(&'a self, uri: &'a str) -> &'a str {
        #[cfg(test)]
        if let Some(target) = self.scripted_target.as_deref() {
            return target;
        }
        uri
    }

    fn record_protocol(&self, id: Option<&str>, headers: &HashMap<HeaderName, HeaderValue>) {
        *self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(SessionIdentity {
            id: id.map(str::to_owned),
            headers: headers.clone(),
        });
    }

    pub async fn cancel_pending(&self) -> Result<(), Error> {
        let _gate = self.gate.lock().await;
        self.cancel_locked().await
    }

    async fn cancel_locked(&self) -> Result<(), Error> {
        let pending = self
            .pending_call
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        let Some(request_id) = pending else {
            return Ok(());
        };
        let identity = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let Some(identity) = identity else {
            return Ok(());
        };
        let notification =
            rmcp::model::CancelledNotification::new(rmcp::model::CancelledNotificationParam {
                request_id,
                reason: Some("Local execution cancelled".into()),
            });
        let message = ClientJsonRpcMessage::notification(notification.into());
        // This fixed cleanup message must survive an already-stopped SDK. It cannot admit an effect.
        let request = BoundedHttp::request(
            &self.client,
            Method::POST,
            self.request_target(&self.endpoint),
            identity.id.as_deref(),
            self.token.as_ref().map(|t| t.expose_secret().to_owned()),
            identity.headers,
        )?
        .json(&message);
        self.charge_cleanup().await?;
        let response = tokio::time::timeout(std::time::Duration::from_secs(3), request.send())
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?;
        self.remember_throttle(&response);
        if response.status().is_success() {
            Ok(())
        } else {
            Err(failed())
        }
    }

    pub async fn finish(&self) -> Result<(), Error> {
        // Gate, cancellation and fallback DELETE share the original total cleanup budget.
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let _gate = self.gate.lock().await;
            let _ = self.cancel_locked().await;
            let session = self
                .session
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(SessionIdentity {
                id: Some(id),
                headers,
            }) = session
            {
                delete(
                    self,
                    self.request_target(&self.endpoint),
                    &id,
                    self.token.as_ref().map(|t| t.expose_secret().to_owned()),
                    headers,
                )
                .await?;
            }
            Ok(())
        })
        .await
        .map_err(|_| failed())?
    }
}
fn screen_event_stream(
    mut events: BoxStream<'static, Result<Sse, SseError>>,
    request_id: Option<rmcp::model::RequestId>,
    control: Control,
    screening_denied: Arc<std::sync::atomic::AtomicBool>,
) -> BoxStream<'static, Result<Sse, SseError>> {
    async_stream::try_stream! {
        while let Some(event) = events.next().await {
            let event = event?;
            if event.data.as_ref().is_some_and(|data| !data.is_empty() && inspect_protocol(data.as_bytes()).is_err()) {
                screening_denied.store(true, std::sync::atomic::Ordering::Release);
                control.record(McpPreparationFailure::Denied);
                // The SDK treats an ended POST stream as an outstanding request. Finish the
                // exact request with a fixed local error and stop reading provider content.
                if let Some(id) = request_id {
                    let refusal = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32000, "message": crate::application::integrations::screening::REASON}
                    });
                    yield Sse::default().event("message").data(refusal.to_string());
                    break;
                }
                Err::<(), _>(SseError::Body(Box::new(HttpFailure::Screening)))?;
            }
            yield event;
        }
    }.boxed()
}

fn inspect_protocol(bytes: &[u8]) -> Result<(), HttpFailure> {
    let value = serde_json::from_slice(bytes).map_err(|_| HttpFailure::Screening)?;
    crate::application::integrations::screening::inspect(&value).map_err(|_| HttpFailure::Screening)
}

fn failed() -> Error {
    StreamableHttpError::Client(HttpFailure::Unavailable)
}
impl BoundedHttp {
    fn request(
        client: &reqwest::Client,
        method: Method,
        uri: &str,
        session: Option<&str>,
        token: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<reqwest::RequestBuilder, Error> {
        let mut request = client
            .request(method, uri)
            .header("accept", "application/json, text/event-stream");
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        if let Some(token) = token {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| failed())?;
            value.set_sensitive(true);
            request = request.header("authorization", value);
        }
        // Only rmcp's negotiated protocol header is needed. No tenant-supplied headers exist.
        for (name, value) in headers {
            if name == "mcp-protocol-version" {
                request = request.header(name, value);
            }
        }
        Ok(request)
    }
}
fn bounded(
    response: reqwest::Response,
    remaining: Arc<std::sync::atomic::AtomicUsize>,
    control: Control,
    lifetime: Arc<HttpLifetime>,
) -> BoxStream<'static, Result<bytes::Bytes, io::Error>> {
    let mut source = response.bytes_stream();
    async_stream::try_stream! {
        let _lifetime=lifetime;
        while let Some(chunk) = control.run(async {Ok(source.next().await)}).await.map_err(|_|io::Error::other("MCP stream cancelled"))? {
            let chunk = chunk.map_err(|_| io::Error::other("MCP stream failed"))?;
            remaining.try_update(std::sync::atomic::Ordering::SeqCst,std::sync::atomic::Ordering::SeqCst,|value|value.checked_sub(chunk.len())).map_err(|_|io::Error::other("MCP response exceeds limit"))?;
            yield chunk;
        }
    }.boxed()
}
impl StreamableHttpClient for BoundedHttp {
    type Error = HttpFailure;
    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, Error> {
        // Only protocol cancellation is cleanup; initialize/catalog/call always require
        // the real selected-generation authority after every preceding wait.
        self.cleanup
            .record_protocol(session_id.as_deref(), &headers);
        let cleanup = matches!(&message, ClientJsonRpcMessage::Notification(n) if matches!(&n.notification,rmcp::model::ClientNotification::CancelledNotification(_)));
        if !cleanup {
            if self.cleanup.screening_denied() {
                return Err(StreamableHttpError::Client(HttpFailure::Screening));
            }
            self.control.check().await.map_err(|_| failed())?;
        }
        let request = Self::request(
            &self.client,
            Method::POST,
            self.cleanup.request_target(&uri),
            session_id.as_deref(),
            auth,
            headers.clone(),
        )?
        .json(&message);
        let response = if cleanup {
            self.cleanup.charge_cleanup().await?;
            tokio::time::timeout(std::time::Duration::from_secs(5), request.send())
                .await
                .map_err(|_| failed())?
                .map_err(|_| failed())?
        } else {
            self.cleanup.charge()?;
            self.control
                .run(async {
                    request
                        .send()
                        .await
                        .map_err(|_| McpPreparationFailure::Unavailable)
                })
                .await
                .map_err(|_| failed())?
        };
        self.cleanup.remember_throttle(&response);
        let status = response.status();
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(StreamableHttpError::Client(HttpFailure::Authentication));
        }
        if status == StatusCode::TOO_MANY_REQUESTS
            && self.cleanup.endpoint
                == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT
        {
            return Err(StreamableHttpError::Client(HttpFailure::Quota));
        }
        if !status.is_success() {
            return Err(failed());
        }
        if matches!(status, StatusCode::ACCEPTED | StatusCode::NO_CONTENT) {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        let session = response
            .headers()
            .get("mcp-session-id")
            .map(|v| v.to_str().map(str::to_owned))
            .transpose()
            .map_err(|_| failed())?;
        if session.as_ref().is_some_and(|s| s.len() > 1024) {
            return Err(failed());
        }
        self.cleanup
            .record_protocol(session.as_deref().or(session_id.as_deref()), &headers);
        let mime = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .unwrap_or("")
            .trim()
            .to_owned();
        let mut stream = bounded(
            response,
            self.remaining.clone(),
            self.control.clone(),
            self.lifetime.clone(),
        );
        let screened =
            crate::application::integrations::manifests::is_google_mcp(&self.cleanup.endpoint);
        match mime.as_str() {
            "text/event-stream" => {
                let events = SseStream::from_bytes_stream(stream).boxed();
                let events = if screened {
                    let request_id = match &message {
                        ClientJsonRpcMessage::Request(request) => Some(request.id.clone()),
                        _ => None,
                    };
                    screen_event_stream(
                        events,
                        request_id,
                        self.control.clone(),
                        self.cleanup.screening_denied.clone(),
                    )
                } else {
                    events
                };
                Ok(StreamableHttpPostResponse::Sse(events, session))
            }
            "application/json" => {
                let mut bytes = Vec::new();
                while let Some(chunk) = stream.next().await {
                    bytes.extend_from_slice(&chunk.map_err(|_| failed())?);
                }
                if screened {
                    inspect_protocol(&bytes).map_err(|error| {
                        self.cleanup
                            .screening_denied
                            .store(true, std::sync::atomic::Ordering::Release);
                        self.control.record(McpPreparationFailure::Denied);
                        StreamableHttpError::Client(error)
                    })?;
                }
                let message = serde_json::from_slice(&bytes).map_err(|_| failed())?;
                Ok(StreamableHttpPostResponse::Json(message, session))
            }
            _ => Err(failed()),
        }
    }
    async fn delete_session(
        &self,
        uri: Arc<str>,
        session: Arc<str>,
        auth: Option<String>,
        headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), Error> {
        #[cfg(test)]
        if let Some(probe) = &self.cleanup.registration_probe {
            probe.deleting(self.cleanup.gate.try_lock().is_err());
        }
        let _gate = self.cleanup.gate.lock().await;
        let _ = self.cleanup.cancel_locked().await;
        #[cfg(test)]
        if let Some(probe) = &self.cleanup.registration_probe {
            probe.cleanup_claimed.notify_one();
        }
        delete(
            &self.cleanup,
            self.cleanup.request_target(&uri),
            &session,
            auth,
            headers,
        )
        .await?;
        self.cleanup
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        Ok(())
    }
    async fn get_stream(
        &self,
        _uri: Arc<str>,
        _session: Arc<str>,
        _last: Option<String>,
        _auth: Option<String>,
        _headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, Error> {
        // Optional unsolicited server streams are not needed for explicit bounded refresh/call.
        // POST SSE is fully supported. Avoid reconnecting a background notification stream.
        Err(StreamableHttpError::ServerDoesNotSupportSse)
    }
}

async fn delete(
    cleanup: &Cleanup,
    uri: &str,
    session: &str,
    auth: Option<String>,
    headers: HashMap<HeaderName, HeaderValue>,
) -> Result<(), Error> {
    cleanup.charge_cleanup().await?;
    let response = BoundedHttp::request(
        &cleanup.client,
        Method::DELETE,
        uri,
        Some(session),
        auth,
        headers,
    )?
    .send()
    .await
    .map_err(|_| failed())?;
    cleanup.remember_throttle(&response);
    if response.status().is_success()
        || matches!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_FOUND
        )
    {
        Ok(())
    } else {
        Err(failed())
    }
}
