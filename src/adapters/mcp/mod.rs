//! Guarded Streamable HTTP adapter. All rmcp types stay behind the application session port.
mod connection;
mod errors;
mod http;
#[cfg(test)]
pub(crate) mod pinned_fixture;
pub mod policy;
mod preparation;
#[cfg(test)]
pub(crate) mod preparation_test_server;
#[cfg(test)]
pub(crate) mod preparation_tests;
#[cfg(test)]
mod registration_test_support;
mod worker;
use crate::{
    app_error::{AppError, AppResult},
    entities::mcp::*,
    services::mcp_client::{McpCallResult, McpClient, McpSession},
};
use async_trait::async_trait;
use policy::EndpointPolicy;
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, PaginatedRequestParams},
    service::RunningService,
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

pub struct HttpMcpClient {
    policy: EndpointPolicy,
    capacity: Arc<Semaphore>,
    endpoints: std::sync::Mutex<std::collections::HashMap<McpEndpoint, std::sync::Weak<Semaphore>>>,
    workers: tokio::sync::Mutex<tokio::task::JoinSet<()>>,
    shutdown: tokio_util::sync::CancellationToken,
    /// One bound for acquiring both session permits.
    permit_wait: Duration,
    #[cfg(test)]
    registration_probe: Option<Arc<registration_test_support::RegistrationProbe>>,
    #[cfg(test)]
    scripted_http: Option<std::collections::HashMap<McpEndpoint, url::Url>>,
}
impl HttpMcpClient {
    pub fn new(policy: EndpointPolicy) -> Self {
        Self {
            policy,
            capacity: Arc::new(Semaphore::new(32)),
            endpoints: Default::default(),
            workers: Default::default(),
            shutdown: Default::default(),
            permit_wait: Duration::from_secs(5),
            #[cfg(test)]
            registration_probe: None,
            #[cfg(test)]
            scripted_http: None,
        }
    }
    /// The public endpoint stays intact through the application and MCP protocol layers.
    /// Only the HTTP socket destination is mapped to the owned fixture in tests.
    #[cfg(test)]
    pub(crate) fn for_scripted_http(endpoint: &str, target: &str) -> Self {
        Self::for_scripted_endpoints([(endpoint, target)])
    }

    #[cfg(test)]
    pub(crate) fn for_scripted_endpoints<'a>(
        endpoints: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let routes = endpoints
            .into_iter()
            .map(|(endpoint, target)| {
                let endpoint = McpEndpoint::try_from(endpoint.to_owned()).unwrap();
                let target = url::Url::parse(target).unwrap();
                assert_eq!(target.scheme(), "http");
                assert_eq!(target.host_str(), Some("127.0.0.1"));
                (endpoint, target)
            })
            .collect();
        Self {
            scripted_http: Some(routes),
            ..Self::new(EndpointPolicy::default())
        }
    }
}
fn failed(message: &str) -> AppError {
    AppError::BadRequest(message.into())
}
#[async_trait]
impl McpClient for HttpMcpClient {
    async fn shutdown(&self) -> AppResult<()> {
        self.capacity.close();
        self.close_endpoint_capacity();
        self.shutdown.cancel();
        let mut workers = self.workers.lock().await;
        let mut failed_worker = false;
        while let Some(result) = workers.join_next().await {
            failed_worker |= result.is_err();
        }
        if failed_worker {
            return Err(failed("MCP worker shutdown failed"));
        }
        Ok(())
    }

    fn validate_endpoint(&self, endpoint: &McpEndpoint) -> AppResult<()> {
        self.policy.validate(endpoint)
    }
    async fn connect(
        &self,
        endpoint: &McpEndpoint,
        token: Option<SecretString>,
    ) -> AppResult<Box<dyn McpSession>> {
        self.connect_control(endpoint, token, preparation::Control::owned(&self.shutdown))
            .await
            .map_err(|error| match error {
                crate::application::services::mcp_client::McpPreparationFailure::Authentication => {
                    AppError::McpAuthentication
                }
                error => failed(&error.to_string()),
            })
    }
    async fn connect_prepared(
        &self,
        endpoint: &McpEndpoint,
        token: SecretString,
        work: crate::application::services::mcp_client::McpPreparation,
    ) -> crate::application::services::mcp_client::McpPreparationResult<Box<dyn McpSession>> {
        let control = preparation::Control::prepared(&self.shutdown, work);
        self.connect_control(endpoint, Some(token), control).await
    }
}
struct Session {
    client: RunningService<RoleClient, ()>,
    _permit: OwnedSemaphorePermit,
    _endpoint_permit: OwnedSemaphorePermit,
    token: Option<SecretString>,
    remaining: Arc<std::sync::atomic::AtomicUsize>,
    pending_call: Arc<std::sync::Mutex<Option<rmcp::model::RequestId>>>,
    stop: tokio_util::sync::CancellationToken,
    finished: Option<tokio::sync::oneshot::Receiver<()>>,
    cleanup: http::Cleanup,
}
impl Session {
    fn screen<T: serde::Serialize>(&self, value: &T) -> AppResult<()> {
        if crate::application::integrations::manifests::is_google_mcp(&self.cleanup.endpoint) {
            let value = serde_json::to_value(value).map_err(|_| screening_blocked())?;
            crate::application::integrations::screening::inspect(&value)
                .map_err(|_| screening_blocked())?;
        }
        Ok(())
    }

    fn reject_secret(&self, value: &Value) -> AppResult<()> {
        if self
            .token
            .as_ref()
            .is_some_and(|s| contains_secret(value, s.expose_secret()))
        {
            return Err(failed("MCP response contained protected data"));
        }
        Ok(())
    }
    fn service_result<T>(
        &self,
        result: Result<T, rmcp::service::ServiceError>,
        message: &'static str,
    ) -> AppResult<T> {
        // The serialized session owns this verdict. A remote JSON-RPC error cannot set it.
        if self.cleanup.screening_denied() {
            return Err(screening_blocked());
        }
        result.map_err(|error| errors::service(error, message, &self.cleanup.endpoint))
    }

    async fn list(&self) -> AppResult<Vec<McpDiscoveredTool>> {
        let mut tools = Vec::new();
        let mut cursors = std::collections::HashSet::new();
        let mut cursor = None;
        let mut bytes = 0;
        let mut names = std::collections::HashSet::new();
        for _ in 0..=MAX_MCP_DISCOVERED_TOOLS {
            let page = self
                .client
                .list_tools(cursor.map(|cursor| {
                    let mut params = PaginatedRequestParams::default();
                    params.cursor = Some(cursor);
                    params
                }))
                .await;
            let page = self.service_result(page, "MCP discovery failed")?;
            self.screen(&page)?;
            for tool in page.tools {
                let name = McpToolName::try_from(tool.name.into_owned())
                    .map_err(|_| failed("Invalid MCP tool name"))?;
                if !names.insert(name.clone()) {
                    return Err(failed("Duplicate discovered MCP tool name"));
                }
                let tool = McpDiscoveredTool {
                    name,
                    description: tool.description.map(|v| v.into_owned()).unwrap_or_default(),
                    input_schema: Value::Object((*tool.input_schema).clone()),
                    output_schema: tool
                        .output_schema
                        .map(|schema| Value::Object((*schema).clone())),
                };
                // Google workflow preparation compares the offered schemas to the
                // frozen review. Discovery validates them before they can be saved.
                if !crate::application::integrations::manifests::is_google_mcp(
                    &self.cleanup.endpoint,
                ) {
                    crate::services::tool_schema::compile(&tool.input_schema)?;
                    if let Some(schema) = &tool.output_schema {
                        crate::services::tool_schema::compile(schema)?;
                    }
                }
                let encoded =
                    serde_json::to_string(&tool).map_err(|_| failed("Invalid MCP discovery"))?;
                self.reject_secret(
                    &serde_json::to_value(&tool).map_err(|_| failed("Invalid discovery"))?,
                )?;
                bytes += encoded.len();
                tools.push(tool);
                if tools.len() > MAX_MCP_DISCOVERED_TOOLS || bytes > MAX_MCP_DISCOVERY_BYTES {
                    return Err(failed("MCP discovery exceeds server limits"));
                }
            }
            match page.next_cursor {
                None => return Ok(tools),
                Some(next) if next.len() <= 4096 && cursors.insert(next.clone()) => {
                    cursor = Some(next)
                }
                _ => return Err(failed("Invalid MCP discovery pagination")),
            }
        }
        Err(failed("MCP discovery page limit exceeded"))
    }
}
#[async_trait]
impl McpSession for Session {
    async fn discover(&self) -> AppResult<Vec<McpDiscoveredTool>> {
        self.remaining
            .store(MAX_MCP_DISCOVERY_BYTES, std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(30), self.list())
            .await
            .map_err(|_| failed("MCP discovery timed out"))?
    }
    async fn call_keyed(
        &self,
        name: &McpToolName,
        arguments: Value,
        idempotency_key: Option<&str>,
    ) -> AppResult<McpCallResult> {
        self.remaining
            .store(MAX_MCP_DISCOVERY_BYTES, std::sync::atomic::Ordering::SeqCst);
        if arguments.to_string().len() > MAX_MCP_SCHEMA_BYTES {
            return Err(failed("MCP arguments exceed 64 KiB"));
        }
        self.screen(&arguments)?;
        let args = arguments
            .as_object()
            .cloned()
            .ok_or_else(|| failed("MCP arguments must be an object"))?;
        let mut params = CallToolRequestParams::new(name.as_str().to_owned()).with_arguments(args);
        if let Some(key) = idempotency_key {
            let mut meta = rmcp::model::Meta::new();
            meta.0.insert(
                crate::application::services::mcp_client::MCP_IDEMPOTENCY_META_KEY.to_owned(),
                Value::String(key.to_owned()),
            );
            params.meta = Some(meta);
        }
        let request = rmcp::model::CallToolRequest::new(params);
        let handle = {
            // SDK enqueue can dispatch on another thread before returning the real ID. Cleanup
            // must wait for synchronous publication, then run without waiting for the response.
            let _registration = self.cleanup.gate.lock().await;
            if self.stop.is_cancelled()
                || self.client.is_closed()
                || self.client.is_transport_closed()
            {
                return Err(failed("MCP session unavailable"));
            }
            let handle = self
                .client
                .send_cancellable_request(
                    request.into(),
                    rmcp::service::PeerRequestOptions::no_options(),
                )
                .await
                .map_err(|error| {
                    errors::service(
                        error,
                        "MCP effect indeterminate; do not retry",
                        &self.cleanup.endpoint,
                    )
                })?;
            #[cfg(test)]
            if let Some(probe) = &self.cleanup.registration_probe {
                probe.pause();
            }
            *self
                .pending_call
                .lock()
                .map_err(|_| failed("MCP session unavailable"))? = Some(handle.id.clone());
            handle
        };
        let response = tokio::time::timeout(Duration::from_secs(30), handle.await_response()).await;
        if matches!(
            &response,
            Ok(Ok(_)) | Ok(Err(rmcp::service::ServiceError::McpError(_)))
        ) {
            self.pending_call
                .lock()
                .map_err(|_| failed("MCP session unavailable"))?
                .take();
        }
        let result = self.service_result(
            response.map_err(|_| failed("MCP effect indeterminate; do not retry"))?,
            "MCP effect indeterminate; do not retry",
        )?;
        let rmcp::model::ServerResult::CallToolResult(result) = result else {
            return Err(failed("MCP effect indeterminate; do not retry"));
        };
        self.parse_result(result)
    }
    async fn close(mut self: Box<Self>) -> AppResult<()> {
        self.cancel_pending().await;
        self.stop.cancel();
        let closed = self
            .client
            .close_with_timeout(Duration::from_secs(35))
            .await;
        if let Some(finished) = self.finished.take() {
            finished
                .await
                .map_err(|_| failed("MCP HTTP cleanup failed"))?;
        }
        self.cleanup
            .finish()
            .await
            .map_err(|_| failed("MCP session cleanup failed"))?;
        closed
            .map_err(|_| failed("MCP shutdown failed"))?
            .ok_or_else(|| failed("MCP shutdown timed out"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod doop_tests;

impl Session {
    /// The typed boundary: `_meta` and unknown remote fields are dropped by rmcp's model,
    /// an absent `isError` is false, and an echoed bearer token is redacted rather than
    /// failing the call, so the observed result can still become the durable receipt.
    fn parse_result(&self, result: rmcp::model::CallToolResult) -> AppResult<McpCallResult> {
        self.screen(&result)?;
        let invalid = || failed("Invalid MCP result");
        let mut content = result
            .content
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| invalid())?;
        let mut structured_content = result.structured_content;
        let token = self.token.as_ref();
        for value in content.iter_mut().chain(structured_content.as_mut()) {
            if !crate::adapters::redaction::redact_json(value, token) {
                return Err(invalid());
            }
        }
        Ok(McpCallResult {
            content,
            structured_content,
            is_error: result.is_error.unwrap_or(false),
        })
    }
}

fn screening_blocked() -> AppError {
    AppError::Forbidden(crate::application::integrations::screening::REASON.into())
}

fn contains_secret(value: &Value, secret: &str) -> bool {
    match value {
        Value::String(text) => text.contains(secret),
        Value::Array(values) => values.iter().any(|v| contains_secret(v, secret)),
        Value::Object(values) => values
            .iter()
            .any(|(key, v)| key.contains(secret) || contains_secret(v, secret)),
        _ => false,
    }
}

impl HttpMcpClient {
    /// Endpoint permit first, then the global one, under one deadline. A caller queued for a
    /// busy endpoint holds no global permit, so one hot endpoint (possibly shared by several
    /// tenants) cannot starve sessions to every other endpoint. Shutdown fails waiters at once.
    async fn permits(
        &self,
        endpoint: &McpEndpoint,
    ) -> AppResult<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
        let deadline = tokio::time::Instant::now() + self.permit_wait;
        let endpoint_permit = self
            .acquire(self.endpoint_capacity(endpoint)?, deadline)
            .await?;
        let permit = self.acquire(self.capacity.clone(), deadline).await?;
        Ok((endpoint_permit, permit))
    }
    async fn acquire(
        &self,
        semaphore: Arc<Semaphore>,
        deadline: tokio::time::Instant,
    ) -> AppResult<OwnedSemaphorePermit> {
        tokio::select! {
            biased;
            _ = self.shutdown.cancelled() => Err(failed("MCP client is shutting down")),
            permit = tokio::time::timeout_at(deadline, semaphore.acquire_owned()) => match permit {
                Ok(Ok(permit)) => Ok(permit),
                Ok(Err(_)) => Err(failed("MCP client is shutting down")),
                Err(_) => Err(failed("MCP connection capacity exhausted")),
            },
        }
    }
    fn endpoint_capacity(&self, endpoint: &McpEndpoint) -> AppResult<Arc<Semaphore>> {
        let mut endpoints = self
            .endpoints
            .lock()
            .map_err(|_| failed("MCP capacity unavailable"))?;
        endpoints.retain(|_, v| v.strong_count() > 0);
        let capacity = endpoints
            .get(endpoint)
            .and_then(std::sync::Weak::upgrade)
            .unwrap_or_else(|| Arc::new(Semaphore::new(4)));
        endpoints.insert(endpoint.clone(), Arc::downgrade(&capacity));
        Ok(capacity)
    }
    fn close_endpoint_capacity(&self) {
        if let Ok(endpoints) = self.endpoints.lock() {
            for capacity in endpoints.values().filter_map(std::sync::Weak::upgrade) {
                capacity.close();
            }
        }
    }
}

impl Session {
    async fn cancel_pending(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(3), self.cleanup.cancel_pending()).await;
    }
}
