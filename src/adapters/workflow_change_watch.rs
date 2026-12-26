//! Production read-only `ChangeWatchSourceFetcher` adapter (`ET-P03-D3`).
//!
//! Routes connection-owned HTTP through `guarded_http::send_authenticated_for_watcher` (with
//! post-DNS reload of connection/revocation/credential state), connection-owned MCP through
//! `McpClient::connect` + live `session.discover()` + `discovery_matches` + guaranteed
//! `session.close().await`, and integration-backed HTTP / MCP / `ConnectedAppEvent` through
//! `ExecutionGateway` using `WatcherDispatchAuthority` + `WatcherBusinessDispatch`.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::adapters::guarded_http::{
    self, GuardedSendError, HttpAuthentication, HttpDestinationPolicy,
};
use crate::adapters::persistence::PostgresPersistence;
use crate::adapters::persistence::workflow::change_watch_fetch::{
    PreparedWatcherFetch, PreparedWatcherHttp, PreparedWatcherIntegration, PreparedWatcherMcp,
    WatcherFetchMode, watcher_execution_context,
};
use crate::app_error::AppError;
use crate::application::integrations::{
    AuthorizedInvocation, BusinessDispatch, ExecutionGateway, ExecutionOutcome, PreDispatchFailure,
    PreparedBusinessCall,
};
use crate::application::services::mcp_client::McpClient;
use crate::application::transport::MAX_INBOUND_EVENT_PAYLOAD_BYTES;
use crate::application::use_cases::integration_binding::BindingKind;
use crate::application::workflow::change_watch::{
    ChangeWatchFetchError, ChangeWatchFetchRequest, ChangeWatchSourceFetcher,
};
use crate::application::workflow::mcp::discovery_matches;
use crate::application::workflow::trigger_admission::{
    CompanyExecutionPolicy, LiveCompanyExecutionPolicy,
};
use crate::domain::integrations::{IntegrationError, IntegrationResult};
use crate::domain::workflow::change_watch::ResolvedWatchQuery;
use crate::domain::workflow::{ChangeWatcherId, CompanyId};

const WATCHER_FETCH_TIMEOUT: Duration = Duration::from_secs(30);

pub struct PostgresChangeWatchFetcher {
    persistence: PostgresPersistence,
    http_policy: HttpDestinationPolicy,
    mcp_client: Arc<dyn McpClient>,
    gateway: Arc<dyn ExecutionGateway>,
    execution_policy: Arc<dyn CompanyExecutionPolicy>,
}

impl PostgresChangeWatchFetcher {
    pub fn new(
        persistence: PostgresPersistence,
        http_policy: HttpDestinationPolicy,
        mcp_client: Arc<dyn McpClient>,
        gateway: Arc<dyn ExecutionGateway>,
    ) -> Self {
        Self {
            persistence,
            http_policy,
            mcp_client,
            gateway,
            execution_policy: Arc::new(LiveCompanyExecutionPolicy),
        }
    }

    pub fn with_execution_policy(mut self, policy: Arc<dyn CompanyExecutionPolicy>) -> Self {
        self.execution_policy = policy;
        self
    }

    async fn fetch_owned_http(
        &self,
        mode: &WatcherFetchMode,
        initial: PreparedWatcherHttp,
    ) -> Result<Value, ChangeWatchFetchError> {
        let client = guarded_http::client(&self.http_policy, &initial.origin)
            .await
            .map_err(|err| {
                ChangeWatchFetchError::Transient(format!(
                    "HTTP destination policy/DNS failed: {err}"
                ))
            })?;

        // F3: Re-read enabled/revocation/spec-op/credential state AFTER DNS resolution before send!
        let fresh = same_connection(
            &initial,
            self.persistence
                .prepare_watcher_fetch_mode(mode)
                .await
                .map_err(map_prepare_error)?,
        )?;

        let auth = match fresh.secret.as_ref() {
            Some(secret) => HttpAuthentication::Bearer(secret),
            None => HttpAuthentication::None,
        };
        let response = guarded_http::send_bounded(
            &client,
            &fresh.origin,
            auth,
            fresh.request,
            MAX_INBOUND_EVENT_PAYLOAD_BYTES,
        )
        .await
        .map_err(|err| match err {
            GuardedSendError::TooLarge => ChangeWatchFetchError::PermanentConfig(format!(
                "Upstream response exceeds the {MAX_INBOUND_EVENT_PAYLOAD_BYTES}-byte watcher limit"
            )),
            GuardedSendError::Failed(AppError::BadRequest(msg) | AppError::Forbidden(msg)) => {
                ChangeWatchFetchError::PermanentConfig(msg)
            }
            GuardedSendError::Failed(other) => ChangeWatchFetchError::Transient(other.to_string()),
        })?;

        classify_http_status(response.status, response.retry_after_secs, response.body)
    }

    async fn fetch_owned_mcp(
        &self,
        prepared: PreparedWatcherMcp,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        let deadline = tokio::time::Instant::now() + WATCHER_FETCH_TIMEOUT;
        let session = tokio::select! { biased;
            _ = cancel.cancelled() => return Err(ChangeWatchFetchError::Cancelled),
            res = tokio::time::timeout_at(
                deadline,
                self.mcp_client.connect(&prepared.endpoint, prepared.secret),
            ) => match res {
                Ok(Ok(session)) => session,
                Ok(Err(err)) => return Err(map_mcp_error(err)),
                Err(_) => return Err(ChangeWatchFetchError::Transient(
                    "Change-watcher MCP connect timed out after 30s".into(),
                )),
            },
        };

        let result = tokio::select! { biased;
            _ = cancel.cancelled() => Err(ChangeWatchFetchError::Cancelled),
            res = tokio::time::timeout_at(deadline, async {
                let discovered = session.discover().await.map_err(map_mcp_error)?;
                if !discovery_matches(&prepared.operation.tool, &discovered) {
                    return Err(ChangeWatchFetchError::PermanentConfig(
                        "MCP tool schema drifted from reviewed discovery".into(),
                    ));
                }
                let call = session
                    .call(&prepared.tool_name, prepared.arguments)
                    .await
                    .map_err(map_mcp_error)?;
                if call.is_error {
                    return Err(ChangeWatchFetchError::Transient(
                        "MCP tool returned isError=true".into(),
                    ));
                }
                Ok(call
                    .structured_content
                    .clone()
                    .unwrap_or_else(|| call.envelope()))
            }) => match res {
                Ok(inner) => inner,
                Err(_) => Err(ChangeWatchFetchError::Transient(
                    "Change-watcher MCP call timed out after 30s".into(),
                )),
            },
        };

        // F2/F3: Always await session.close() on every exit path, including timeout & cancellation!
        if let Err(close_err) = session.close().await {
            tracing::warn!(error = %close_err, "Watcher MCP session close failed");
        }
        result
    }

    async fn fetch_integration(
        &self,
        prepared: PreparedWatcherIntegration,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        // F2: Do not drop `gateway.call_mcp` / `execute_http` via an outer `timeout`;
        // cancel a child token on deadline so the gateway can clean up MCP sessions gracefully.
        let fetch_cancel = cancel.child_token();
        let timed_out = Arc::new(AtomicBool::new(false));
        let timer_cancel = fetch_cancel.clone();
        let timer_flag = Arc::clone(&timed_out);
        let timer_handle = tokio::spawn(async move {
            tokio::select! {
                _ = timer_cancel.cancelled() => {}
                _ = tokio::time::sleep(WATCHER_FETCH_TIMEOUT) => {
                    timer_flag.store(true, Ordering::Release);
                    timer_cancel.cancel();
                }
            }
        });

        let dispatch = Arc::new(WatcherBusinessDispatch::new());
        let context =
            watcher_execution_context(prepared.authority, dispatch.clone(), fetch_cancel.clone());
        let outcome = match prepared.kind {
            BindingKind::Http => {
                self.gateway
                    .execute_http(prepared.invocation, context)
                    .await
            }
            BindingKind::Mcp => self.gateway.call_mcp(prepared.invocation, context).await,
        };
        fetch_cancel.cancel();
        let _ = timer_handle.await;

        if let Some(observed) = dispatch.take_observed() {
            return match observed {
                Ok(value) => extract_gateway_body(prepared.kind, value),
                Err(IntegrationError::UpstreamHttp {
                    status,
                    retry_after_secs,
                }) => classify_http_status(status, retry_after_secs, Value::Null),
                Err(IntegrationError::Credential | IntegrationError::Authentication) => {
                    Err(ChangeWatchFetchError::AuthExpired(
                        "Integration credential unavailable or expired".into(),
                    ))
                }
                Err(
                    IntegrationError::Denied
                    | IntegrationError::NotFound
                    | IntegrationError::InteractionRequired,
                ) => Err(ChangeWatchFetchError::PermanentConfig(
                    "Integration access denied".into(),
                )),
                Err(IntegrationError::Invalid | IntegrationError::Limit) => {
                    Err(ChangeWatchFetchError::PermanentConfig(
                        "Integration request or response exceeded limits".into(),
                    ))
                }
                Err(
                    IntegrationError::Unavailable
                    | IntegrationError::Storage
                    | IntegrationError::Conflict
                    | IntegrationError::QuotaExceeded,
                ) => Err(ChangeWatchFetchError::Transient(
                    "Integration upstream temporarily unavailable".into(),
                )),
            };
        }

        if timed_out.load(Ordering::Acquire) {
            return Err(ChangeWatchFetchError::Transient(
                "Change-watcher integration fetch timed out after 30s".into(),
            ));
        }

        match outcome {
            Ok(ExecutionOutcome::Committed { data }) => {
                extract_gateway_body(prepared.kind, data.value().clone())
            }
            Ok(ExecutionOutcome::PreDispatch {
                failure:
                    PreDispatchFailure::ReconnectRequired | PreDispatchFailure::AuthenticationRejected,
            }) => Err(ChangeWatchFetchError::AuthExpired(
                "Connected app requires OAuth reconnection".into(),
            )),
            Ok(ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::QuotaExceeded,
            }) => Err(ChangeWatchFetchError::Transient(
                "Connected app quota or rate limit exceeded".into(),
            )),
            Ok(ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::Cancelled,
            }) => Err(ChangeWatchFetchError::Cancelled),
            Ok(ExecutionOutcome::PreDispatch {
                failure:
                    PreDispatchFailure::Denied
                    | PreDispatchFailure::Invalid
                    | PreDispatchFailure::Configuration
                    | PreDispatchFailure::CatalogChanged,
            }) => Err(ChangeWatchFetchError::PermanentConfig(
                "Connected app operation is denied or misconfigured".into(),
            )),
            Ok(ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::Retry,
            })
            | Ok(ExecutionOutcome::Uncertain) => Err(ChangeWatchFetchError::Transient(
                "Connected app execution temporarily unavailable".into(),
            )),
            Err(IntegrationError::UpstreamHttp {
                status,
                retry_after_secs,
            }) => classify_http_status(status, retry_after_secs, Value::Null),
            Err(IntegrationError::Credential) => Err(ChangeWatchFetchError::AuthExpired(
                "Connected app credential unavailable".into(),
            )),
            Err(
                IntegrationError::Denied
                | IntegrationError::NotFound
                | IntegrationError::Invalid
                | IntegrationError::Limit,
            ) => Err(ChangeWatchFetchError::PermanentConfig(
                "Connected app operation refused".into(),
            )),
            Err(_) => Err(ChangeWatchFetchError::Transient(
                "Connected app execution failed transiently".into(),
            )),
        }
    }
    async fn execute_fetch_mode(
        &self,
        mode: &WatcherFetchMode,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        if cancel.is_cancelled() {
            return Err(ChangeWatchFetchError::Cancelled);
        }
        let prepared = tokio::select! { biased;
            _ = cancel.cancelled() => return Err(ChangeWatchFetchError::Cancelled),
            res = self.persistence.prepare_watcher_fetch_mode(mode) => res.map_err(map_prepare_error)?,
        };

        match prepared {
            PreparedWatcherFetch::OwnedHttp(http) => {
                tokio::select! { biased;
                    _ = cancel.cancelled() => Err(ChangeWatchFetchError::Cancelled),
                    timed = tokio::time::timeout(
                        WATCHER_FETCH_TIMEOUT,
                        self.fetch_owned_http(mode, http),
                    ) => match timed {
                        Ok(res) => res,
                        Err(_) => Err(ChangeWatchFetchError::Transient(
                            "Change-watcher HTTP fetch timed out after 30s".into(),
                        )),
                    },
                }
            }
            PreparedWatcherFetch::OwnedMcp(mcp) => self.fetch_owned_mcp(mcp, cancel).await,
            PreparedWatcherFetch::Integration(intg) => self.fetch_integration(intg, cancel).await,
        }
    }

    /// Safe zero-mutation dry-run fetch (`ET-P04-D2`): enforces sandbox wall, unit reach,
    /// post-DNS HTTP reload, MCP `discover`+`close`, and vault custody without acquiring a lease.
    pub async fn fetch_dry_run(
        &self,
        company_id: CompanyId,
        watcher_id: ChangeWatcherId,
        resolved_query: ResolvedWatchQuery,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        let allowed = self
            .execution_policy
            .allows_external_triggers(company_id)
            .await
            .map_err(|err| ChangeWatchFetchError::Transient(err.to_string()))?;
        if !allowed {
            return Err(ChangeWatchFetchError::PermanentConfig(
                "External triggers are blocked for sandbox companies".into(),
            ));
        }
        let mode = WatcherFetchMode::DryRun {
            company_id,
            watcher_id,
            resolved_query,
        };
        self.execute_fetch_mode(&mode, cancel).await
    }
}

#[async_trait]
impl ChangeWatchSourceFetcher for PostgresChangeWatchFetcher {
    async fn fetch(
        &self,
        request: &ChangeWatchFetchRequest,
        cancel: &CancellationToken,
    ) -> Result<Value, ChangeWatchFetchError> {
        let mode = WatcherFetchMode::Leased(request.clone());
        self.execute_fetch_mode(&mode, cancel).await
    }
}

struct WatcherBusinessDispatch {
    observed: Mutex<Option<IntegrationResult<Value>>>,
}

impl WatcherBusinessDispatch {
    fn new() -> Self {
        Self {
            observed: Mutex::new(None),
        }
    }

    fn take_observed(&self) -> Option<IntegrationResult<Value>> {
        self.observed.lock().ok().and_then(|mut guard| guard.take())
    }
}

#[async_trait]
impl BusinessDispatch for WatcherBusinessDispatch {
    async fn dispatch(
        &self,
        _invocation: &AuthorizedInvocation,
        call: &dyn PreparedBusinessCall,
    ) -> IntegrationResult<ExecutionOutcome> {
        match call.call().await {
            Ok(data) => {
                if let Ok(mut guard) = self.observed.lock() {
                    *guard = Some(Ok(data.value().clone()));
                }
                Ok(ExecutionOutcome::Committed { data })
            }
            Err(error) => {
                if let Ok(mut guard) = self.observed.lock() {
                    *guard = Some(Err(error));
                }
                Err(error)
            }
        }
    }
}

fn extract_gateway_body(kind: BindingKind, value: Value) -> Result<Value, ChangeWatchFetchError> {
    match kind {
        BindingKind::Http => Ok(value.get("body").cloned().unwrap_or(value)),
        BindingKind::Mcp => {
            if value.get("isError").and_then(Value::as_bool) == Some(true) {
                return Err(ChangeWatchFetchError::Transient(
                    "Integration MCP tool returned isError=true".into(),
                ));
            }
            Ok(value.get("structuredContent").cloned().unwrap_or(value))
        }
    }
}

fn classify_http_status(
    status: u16,
    retry_after_secs: Option<u64>,
    body: Value,
) -> Result<Value, ChangeWatchFetchError> {
    if (200..300).contains(&status) {
        return Ok(body);
    }
    match status {
        // Finding 03 #12: GitHub and others answer a rate limit with 403 and a retry hint, which
        // is not an expired credential and must not count toward auto-pause.
        403 if retry_after_secs.is_some() => Err(ChangeWatchFetchError::RateLimited {
            retry_after: retry_after_secs.map(Duration::from_secs),
            detail: "Upstream returned HTTP 403 with a rate-limit retry hint".into(),
        }),
        401 | 403 => Err(ChangeWatchFetchError::AuthExpired(format!(
            "Upstream returned HTTP {status} authentication failure"
        ))),
        429 => Err(ChangeWatchFetchError::RateLimited {
            retry_after: retry_after_secs.map(Duration::from_secs),
            detail: "Upstream returned HTTP 429 Too Many Requests".into(),
        }),
        500..=599 => Err(ChangeWatchFetchError::Transient(format!(
            "Upstream returned HTTP {status}"
        ))),
        other => Err(ChangeWatchFetchError::PermanentConfig(format!(
            "Upstream rejected watcher request with HTTP {other}"
        ))),
    }
}

/// The post-resolution re-read, accepted only when it is the connection the guarded client was
/// resolved for (finding 03 #2). Another origin on the same connection is refused again by the
/// pinned client itself.
fn same_connection(
    initial: &PreparedWatcherHttp,
    refetched: PreparedWatcherFetch,
) -> Result<PreparedWatcherHttp, ChangeWatchFetchError> {
    match refetched {
        PreparedWatcherFetch::OwnedHttp(fresh) if fresh.connection_id == initial.connection_id => {
            Ok(fresh)
        }
        _ => Err(ChangeWatchFetchError::PermanentConfig(
            "HTTP connection configuration changed during fetch".into(),
        )),
    }
}

fn map_prepare_error(error: AppError) -> ChangeWatchFetchError {
    match error {
        AppError::Conflict(_) => ChangeWatchFetchError::Cancelled,
        AppError::NotFound(msg) | AppError::Forbidden(msg) | AppError::BadRequest(msg) => {
            ChangeWatchFetchError::PermanentConfig(msg)
        }
        AppError::InvalidCredentials => {
            ChangeWatchFetchError::AuthExpired("Invalid watcher connection credentials".into())
        }
        other => ChangeWatchFetchError::Transient(other.to_string()),
    }
}

/// `PermanentConfig` text reaches the author: a watcher dry run shows it on the page
/// (`dry_run_fetch_error`, finding 03 #17). Only refusals whose text the MCP adapter writes itself
/// may be forwarded; an error that can carry upstream, transport or database text must map to
/// `Transient`, whose text is only logged.
fn map_mcp_error(error: AppError) -> ChangeWatchFetchError {
    match error {
        AppError::McpAuthentication | AppError::InvalidCredentials => {
            ChangeWatchFetchError::AuthExpired("MCP server authentication failed".into())
        }
        AppError::BadRequest(msg) | AppError::Forbidden(msg) | AppError::NotFound(msg) => {
            ChangeWatchFetchError::PermanentConfig(msg)
        }
        other => ChangeWatchFetchError::Transient(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::workflow::http::{HttpOrigin, HttpRequest};
    use serde_json::json;
    use uuid::Uuid;

    fn prepared(connection_id: Uuid, origin: &str) -> PreparedWatcherHttp {
        PreparedWatcherHttp {
            connection_id,
            origin: HttpOrigin::parse(origin).unwrap(),
            secret: None,
            request: HttpRequest::parse(&json!({"method": "GET", "path": "/items"})).unwrap(),
        }
    }

    #[test]
    fn the_re_read_must_be_the_resolved_connection() {
        let connection = Uuid::new_v4();
        let initial = prepared(connection, "https://api.example.com");
        assert!(
            same_connection(
                &initial,
                PreparedWatcherFetch::OwnedHttp(prepared(connection, "https://api.example.com")),
            )
            .is_ok()
        );
        // A slug now naming another connection is a permanent configuration error.
        assert!(matches!(
            same_connection(
                &initial,
                PreparedWatcherFetch::OwnedHttp(prepared(
                    Uuid::new_v4(),
                    "https://api.example.com"
                )),
            ),
            Err(ChangeWatchFetchError::PermanentConfig(_))
        ));
    }

    #[test]
    fn a_403_with_a_retry_hint_is_a_rate_limit_not_an_expired_credential() {
        assert!(matches!(
            classify_http_status(403, Some(120), Value::Null),
            Err(ChangeWatchFetchError::RateLimited { retry_after: Some(wait), .. })
                if wait == Duration::from_secs(120)
        ));
        assert!(matches!(
            classify_http_status(403, None, Value::Null),
            Err(ChangeWatchFetchError::AuthExpired(_))
        ));
        assert!(matches!(
            classify_http_status(401, Some(120), Value::Null),
            Err(ChangeWatchFetchError::AuthExpired(_))
        ));
    }
}
