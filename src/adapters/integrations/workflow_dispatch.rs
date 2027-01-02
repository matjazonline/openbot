//! Host adapter: native actions own durable effects; integrations own preparation and bytes.
use crate::{
    adapters::persistence::{
        PostgresPersistence,
        workflow::action_dispatch::{PostgresActionDispatch, SqlActionAuthority, SqlLocalAction},
    },
    app_error::{AppError, AppResult},
    application::{integrations::*, workflow::actions::*},
    domain::integrations::*,
};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio_util::sync::CancellationToken;

pub(crate) struct IntegrationActionDispatch<A, L> {
    persistence: PostgresPersistence,
    native: Arc<PostgresActionDispatch<A, L>>,
    gateway: Arc<dyn ExecutionGateway>,
}
impl<A, L> IntegrationActionDispatch<A, L> {
    pub(crate) fn new(
        persistence: PostgresPersistence,
        native: PostgresActionDispatch<A, L>,
        gateway: Arc<dyn ExecutionGateway>,
    ) -> Self {
        Self {
            persistence,
            native: Arc::new(native),
            gateway,
        }
    }
}
impl<A, L> IntegrationActionDispatch<A, L> {
    pub(crate) fn native_writer(&self) -> &PostgresActionDispatch<A, L> {
        &self.native
    }
}
type NativeObservation = Arc<Mutex<Option<AppResult<RemoteDispatchObservation>>>>;

#[async_trait]
impl<A: SqlActionAuthority + 'static, L: SqlLocalAction + 'static> ActionDispatch
    for IntegrationActionDispatch<A, L>
{
    async fn local(&self, request: &ActionDispatchRequest) -> AppResult<LocalDispatchResult> {
        self.native.local(request).await
    }
    async fn remote(
        &self,
        request: &ActionDispatchRequest,
        provider: &dyn RemoteAction,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteDispatchObservation> {
        if !self.persistence.action_uses_integration(request).await? {
            return self.native.remote(request, provider, cancel).await;
        }
        if cancel.is_cancelled() {
            return Ok(RemoteDispatchObservation::Interrupted);
        }
        // HTTP/MCP currently advertise no provider replay guarantee. A new registration must
        // actually transmit its proof before this adapter can accept it.
        if provider.replay_contract().is_some() {
            return Ok(RemoteDispatchObservation::PreparationFailed(
                PreDispatchFailure::Invalid,
            ));
        }
        match self.native.preflight_remote(request, None).await? {
            RemoteReservationResult::Prepared(action)
                if action.request().context.integration.is_some() => {}
            other => return preflight_observation(other),
        }
        let prepared = self
            .persistence
            .prepare_integration_invocation(
                request.clone(),
                DispatchId::new(uuid::Uuid::new_v4()),
                Utc::now() + chrono::Duration::seconds(30),
                cancel.clone(),
            )
            .await;
        let (invocation, mut context) = match prepared {
            Ok(value) => value,
            Err(error) => {
                // This constructor cannot create a native entry. Preserve that phase even
                // when a valid native request exceeds the portable projection's bound.
                let failure = match error {
                    AppError::BadRequest(_) => PreDispatchFailure::Invalid,
                    AppError::Forbidden(_)
                    | AppError::NotFound(_)
                    | AppError::InvalidCredentials => PreDispatchFailure::Denied,
                    _ if cancel.is_cancelled() => PreDispatchFailure::Cancelled,
                    _ => PreDispatchFailure::Retry,
                };
                return Ok(RemoteDispatchObservation::PreparationFailed(failure));
            }
        };
        let observed = Arc::new(Mutex::new(None));
        context.dispatch = Arc::new(NativeBusinessDispatch {
            native: self.native.clone(),
            persistence: self.persistence.clone(),
            request: request.clone(),
            expected: invocation.clone(),
            cancel: cancel.clone(),
            observed: observed.clone(),
            entered: AtomicBool::new(false),
        });
        let authorization = invocation.authorization.clone();
        let result = match &invocation.target {
            OperationTarget::Http => self.gateway.execute_http(invocation, context).await,
            OperationTarget::Mcp { .. } => self.gateway.call_mcp(invocation, context).await,
        };
        if let Some(native) = observed.lock().map_err(|_| failed())?.take() {
            return native;
        }
        // No new native entry was made. Any retained earlier effect/proof stays authoritative.
        let failure = match result {
            Ok(ExecutionOutcome::PreDispatch { failure }) => failure,
            Err(IntegrationError::Denied | IntegrationError::NotFound) => {
                PreDispatchFailure::Denied
            }
            Err(IntegrationError::QuotaExceeded) => PreDispatchFailure::QuotaExceeded,
            Err(IntegrationError::Authentication) => PreDispatchFailure::AuthenticationRejected,
            Err(IntegrationError::Invalid | IntegrationError::Limit) => PreDispatchFailure::Invalid,
            _ => PreDispatchFailure::Retry,
        };
        if failure == PreDispatchFailure::CatalogChanged {
            self.persistence
                .invalidate_google_catalog(request, &authorization)
                .await?;
        }
        Ok(RemoteDispatchObservation::PreparationFailed(failure))
    }
}
fn preflight_observation(result: RemoteReservationResult) -> AppResult<RemoteDispatchObservation> {
    match result {
        RemoteReservationResult::Committed(receipt) => {
            Ok(RemoteDispatchObservation::Committed(receipt))
        }
        RemoteReservationResult::ApprovalRequired => {
            Ok(RemoteDispatchObservation::ApprovalRequired)
        }
        RemoteReservationResult::ApprovalParked(wait) => {
            Ok(RemoteDispatchObservation::ApprovalParked(wait))
        }
        RemoteReservationResult::PossibleDispatchExists => {
            Ok(RemoteDispatchObservation::PossibleDispatchExists)
        }
        RemoteReservationResult::PublicationUnavailable => {
            Ok(RemoteDispatchObservation::PublicationUnavailable)
        }
        RemoteReservationResult::Prepared(_) | RemoteReservationResult::Reserved(_) => {
            Err(failed())
        }
    }
}
struct NativeBusinessDispatch<A, L> {
    native: Arc<PostgresActionDispatch<A, L>>,
    persistence: PostgresPersistence,
    request: ActionDispatchRequest,
    expected: AuthorizedInvocation,
    cancel: CancellationToken,
    observed: NativeObservation,
    entered: AtomicBool,
}
#[async_trait]
impl<A: SqlActionAuthority, L: SqlLocalAction> BusinessDispatch for NativeBusinessDispatch<A, L> {
    async fn dispatch(
        &self,
        i: &AuthorizedInvocation,
        call: &dyn PreparedBusinessCall,
    ) -> IntegrationResult<ExecutionOutcome> {
        if serde_json::to_value(i).map_err(|_| IntegrationError::Invalid)?
            != serde_json::to_value(&self.expected).map_err(|_| IntegrationError::Invalid)?
            || self.entered.swap(true, Ordering::AcqRel)
        {
            return Err(IntegrationError::Denied);
        }
        let native = self
            .native
            .remote(
                &self.request,
                &NativeCall {
                    call,
                    persistence: &self.persistence,
                    request: &self.request,
                },
                &self.cancel,
            )
            .await;
        let projected = match &native {
            Ok(RemoteDispatchObservation::Committed(receipt)) => {
                ProviderData::from_redacted(receipt.result.clone())
                    .map(|data| ExecutionOutcome::Committed { data })
            }
            Ok(
                RemoteDispatchObservation::ApprovalRequired
                | RemoteDispatchObservation::ApprovalParked(_),
            ) => Ok(ExecutionOutcome::PreDispatch {
                failure: PreDispatchFailure::Denied,
            }),
            _ => Ok(ExecutionOutcome::Uncertain),
        };
        *self
            .observed
            .lock()
            .map_err(|_| IntegrationError::Unavailable)? = Some(native);
        projected
    }
}
struct NativeCall<'a> {
    call: &'a dyn PreparedBusinessCall,
    persistence: &'a PostgresPersistence,
    request: &'a ActionDispatchRequest,
}
#[async_trait]
impl RemoteAction for NativeCall<'_> {
    fn replay_contract(&self) -> Option<&ProviderReplayContract> {
        None
    }
    async fn invoke(&self, action: &FrozenAction, _: &ProviderInvocation) -> AppResult<Value> {
        use crate::application::{
            integrations::manifests::{GMAIL_MCP_ENDPOINT, GoogleMcpTool, SHEETS_MCP_ENDPOINT},
            workflow::{gmail, mcp::mcp_result_is_error},
        };
        let result = self.call.call().await;
        let request = action.request();
        if result.is_err()
            && let Some(failure) = self.call.calendar_failure()
        {
            self.persistence
                .record_calendar_failure(self.request, failure)
                .await?;
        }
        if let Some(auth) = request
            .context
            .integration
            .as_ref()
            .filter(|auth| auth.destination.as_str() == SHEETS_MCP_ENDPOINT)
        {
            let tool = GoogleMcpTool::for_app(&auth.app, request.operation_key.as_str())?;
            let result = sheets_result(request, tool, result);
            let scope = self.request.scope();
            let outcome = match &result {
                Ok(data) if mcp_result_is_error(data) => data
                    .pointer("/_meta/openbot~1sheetsError/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("tool_error"),
                Ok(_) => "validated",
                Err(_) => "uncertain",
            };
            tracing::info!(
                event = "workflow.sheets.action",
                run_id = %scope.run.as_uuid(),
                execution_id = %scope.execution.as_uuid(),
                invocation_id = %self.request.subject.invocation.as_uuid(),
                tool = tool.name(),
                connection_revision = auth.connection_revision.get(),
                outcome,
                timestamp = %Utc::now().to_rfc3339(),
                "Google Sheets action completed"
            );
            return result.map_err(Into::into);
        }
        let result = result?.value().clone();
        if request.context.calendar.is_some()
            && let Err(error) = validate_calendar_read(request, &result)
        {
            if request.operation_key.as_str() == "suggest_time" {
                self.persistence.record_calendar_failure(
                    self.request,
                    crate::application::integrations::dispatch::CalendarFailure::AvailabilityLookup,
                ).await?;
            }
            return Err(error);
        }
        if let Some(auth) = request
            .context
            .integration
            .as_ref()
            .filter(|auth| auth.destination.as_str() == GMAIL_MCP_ENDPOINT)
            && !mcp_result_is_error(&result)
        {
            match GoogleMcpTool::for_app(&auth.app, request.operation_key.as_str())? {
                GoogleMcpTool::SearchThreads => {
                    gmail::search(&result)?;
                }
                GoogleMcpTool::GetThread => {
                    gmail::thread(&result, &request.arguments["threadId"])?;
                }
                GoogleMcpTool::GetMessage => {
                    let selected_thread = request
                        .context
                        .gmail
                        .as_ref()
                        .ok_or(IntegrationError::Denied)?
                        .message_thread()?;
                    gmail::message(&result, &request.arguments["messageId"], selected_thread)?;
                }
                GoogleMcpTool::CreateDraft => {
                    let proof = request
                        .context
                        .gmail
                        .as_ref()
                        .and_then(gmail::ActionEvidence::reply)
                        .ok_or(IntegrationError::Denied)?;
                    gmail::draft(&result, &proof.thread_id)?;
                }
                _ => return Err(IntegrationError::Denied.into()),
            }
        }
        Ok(result)
    }
}

/// Only definite rejections and read failures can be settled locally. An unproven
/// write must leave the dispatch marker without a receipt for reconciliation.
fn sheets_result(
    request: &ActionRequest,
    tool: manifests::GoogleMcpTool,
    result: IntegrationResult<ProviderData>,
) -> IntegrationResult<Value> {
    use crate::application::workflow::mcp::{SheetsFailure, mcp_result_is_error};

    let failure = match result {
        Ok(data) => {
            if !mcp_result_is_error(data.value())
                && let Err(error) = sheets::validate_tool_result(
                    tool,
                    &request.arguments,
                    &request.contract.contract.output_schema,
                    data.value(),
                )
            {
                if tool.read_only() {
                    return Ok(SheetsFailure::InvalidResult.receipt());
                }
                return Err(error);
            }
            return Ok(data.value().clone());
        }
        Err(IntegrationError::InteractionRequired) => SheetsFailure::InteractionRequired,
        Err(IntegrationError::QuotaExceeded) => SheetsFailure::QuotaExceeded,
        Err(IntegrationError::Unavailable) if tool.read_only() => SheetsFailure::ReadUnavailable,
        Err(IntegrationError::Invalid | IntegrationError::Limit) if tool.read_only() => {
            SheetsFailure::InvalidResult
        }
        Err(error) => return Err(error),
    };
    Ok(failure.receipt())
}

fn validate_calendar_read(request: &ActionRequest, result: &Value) -> AppResult<()> {
    use crate::application::integrations::calendar;
    let Some(evidence) = &request.context.calendar else {
        return Err(IntegrationError::Denied.into());
    };
    if crate::application::workflow::mcp::mcp_result_is_error(result) {
        return Err(IntegrationError::Denied.into());
    }
    let schema = crate::application::services::tool_schema::compile(
        &request.contract.contract.output_schema,
    )?;
    if !schema.is_valid(&result["structuredContent"]) {
        return Err(IntegrationError::Invalid.into());
    }
    match request.operation_key.as_str() {
        "list_events" => {
            calendar::list_result(result, &request.arguments)?;
        }
        "get_event" => {
            calendar::selected_event(
                result,
                &request.arguments["eventId"],
                evidence
                    .display_window
                    .as_ref()
                    .ok_or(IntegrationError::Denied)?,
            )?;
        }
        "suggest_time" | "create_event" => {}
        _ => return Err(IntegrationError::Denied.into()),
    }
    Ok(())
}

fn failed() -> AppError {
    AppError::Internal("Integration dispatch state unavailable".into())
}
