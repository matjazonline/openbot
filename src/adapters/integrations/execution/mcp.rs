use super::*;
use crate::{
    application::{
        integrations::{
            calendar::{Availability, Booking, CalendarGuard, Suggestion, set_metadata},
            discovery::PreparedCatalog,
            dispatch::{CalendarFailure, CalendarGuardFailure},
            manifests::{CALENDAR_MCP_ENDPOINT, SHEETS_MCP_ENDPOINT, is_google_mcp},
            private::{CalendarOwnerMatch, CalendarOwnerProof, InjectionMethod},
            screening,
        },
        services::mcp_client::McpSession,
    },
    entities::mcp::{McpDiscoveredTool, McpEndpoint},
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

fn matches(target: &OperationTarget, tools: &[McpDiscoveredTool], google: bool) -> bool {
    let OperationTarget::Mcp {
        tool,
        input_schema,
        output_schema,
    } = target
    else {
        return false;
    };
    tools.iter().any(|offered| {
        offered.name == *tool
            && offered.input_schema == *input_schema
            && if google {
                offered.output_schema.is_some() && offered.output_schema == *output_schema
            } else {
                offered
                    .output_schema
                    .clone()
                    .unwrap_or_else(|| json!({"type":"object"}))
                    == output_schema
                        .clone()
                        .unwrap_or_else(|| json!({"type":"object"}))
            }
    })
}

fn check_schema(schema: &Value, value: &Value) -> IntegrationResult<()> {
    let schema = crate::application::services::tool_schema::compile(schema)
        .map_err(|_| IntegrationError::Invalid)?;
    schema
        .is_valid(value)
        .then_some(())
        .ok_or(IntegrationError::Invalid)
}

fn calendar_guard(i: &AuthorizedInvocation) -> IntegrationResult<Option<OperationTarget>> {
    let Some(evidence) = &i.calendar else {
        return Ok(None);
    };
    let Some(guard) = &evidence.guard else {
        return Ok(None);
    };
    guard.validate(
        i.arguments.value(),
        crate::application::integrations::manifests::GoogleMailboxAddress::parse(&evidence.owner)?,
    )?;
    check_schema(&guard.input_schema, guard.arguments.value())?;
    Ok(Some(guard.target()?))
}

fn preparation_error(
    error: crate::application::services::mcp_client::McpPreparationFailure,
    endpoint: &str,
) -> ResolutionError {
    use crate::application::services::mcp_client::McpPreparationFailure as Failure;
    match error {
        Failure::Denied => IntegrationError::Denied.into(),
        Failure::Quota => ResolutionError::QuotaExceeded,
        Failure::Authentication if endpoint == SHEETS_MCP_ENDPOINT => {
            ResolutionError::AuthenticationRejected
        }
        // A remote credential refusal on non-Sheets endpoints does not revoke local execution
        // authority. Keep the gateway's existing unavailable/retry outcome for that path.
        Failure::Changed | Failure::Deadline | Failure::Unavailable | Failure::Authentication => {
            ResolutionError::Retry(RetryReason::Unavailable, None)
        }
        Failure::Cancelled => ResolutionError::Cancelled,
    }
}
pub(super) async fn prepare(
    transports: &IntegrationTransports,
    i: &AuthorizedInvocation,
    c: &ExecutionContext,
    injection: TypedInjection,
    work: crate::application::services::mcp_client::McpPreparation,
) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
    let OperationTarget::Mcp {
        tool,
        input_schema,
        output_schema,
    } = &i.target
    else {
        return Err(IntegrationError::Invalid.into());
    };
    check_schema(input_schema, i.arguments.value())?;
    if i.authorization.destination.as_str() == SHEETS_MCP_ENDPOINT {
        let evidence = i.sheets.as_ref().ok_or(IntegrationError::Denied)?;
        if evidence.tool != tool.as_str()
            || i.arguments
                .value()
                .get("spreadsheetId")
                .and_then(Value::as_str)
                != Some(evidence.spreadsheet_id.as_str())
        {
            return Err(IntegrationError::Denied.into());
        }
    }
    let guard = calendar_guard(i)?;
    let opened = open(
        transports,
        &i.authorization.destination,
        injection,
        work.clone(),
    )
    .await?;
    if let Err(error) = opened.match_participants(i, tool.as_str()) {
        opened.close().await?;
        return Err(error.into());
    }
    if let Err(error) = opened.prove_calendar_owner(&work).await {
        opened.close().await?;
        return Err(error);
    }
    let google = is_google_mcp(i.authorization.destination.as_str());
    if !matches(&i.target, &opened.tools, google)
        || guard
            .as_ref()
            .is_some_and(|target| !matches(target, &opened.tools, true))
    {
        let close = opened.close().await;
        if google {
            return Err(ResolutionError::CatalogChanged);
        }
        close?;
        return Err(IntegrationError::Conflict.into());
    }
    Ok(Box::new(McpCall {
        opened,
        mcp_client: transports.mcp.clone(),
        target: i.target.clone(),
        destination: i.authorization.destination.clone(),
        app: i.authorization.app.clone(),
        correlation: i.correlation.as_str().to_owned(),
        dispatch: i.dispatch.as_uuid(),
        connection_revision: i.authorization.connection_revision.get(),
        tool: tool.clone(),
        arguments: i.arguments.value().clone(),
        guard: i.calendar.as_ref().and_then(|e| e.guard.clone()),
        output_schema: output_schema.clone(),
        calendar_failure: std::sync::OnceLock::new(),
        bound: c.response_bound,
        work,
    }))
}
pub(super) async fn discover(
    transports: &IntegrationTransports,
    c: &OwnerDiscoveryContext,
    injection: TypedInjection,
    work: crate::application::services::mcp_client::McpPreparation,
) -> ResolutionResult<Box<dyn PreparedCatalog>> {
    Ok(Box::new(
        open(transports, &c.authorization.destination, injection, work).await?,
    ))
}

pub(super) async fn verify_google_spreadsheets(
    transports: &IntegrationTransports,
    destination: &crate::domain::integrations::authority::ApprovedDestination,
    spreadsheet_ids: &[SpreadsheetId],
    injection: TypedInjection,
    work: crate::application::services::mcp_client::McpPreparation,
) -> ResolutionResult<Vec<VerifiedSpreadsheet>> {
    use crate::application::integrations::{
        manifests::{GoogleMcpTool, SHEETS_MCP_ENDPOINT},
        sheets,
    };
    if destination.as_str() != SHEETS_MCP_ENDPOINT {
        return Err(IntegrationError::Denied.into());
    }
    let opened = open(transports, destination, injection, work.clone()).await?;
    let outcome = async {
        let Some(tool_def) = opened
            .tools
            .iter()
            .find(|tool| tool.name.as_str() == GoogleMcpTool::GetSpreadsheet.name())
        else {
            return Err(ResolutionError::CatalogChanged);
        };
        let Some(output_schema) = tool_def.output_schema.as_ref() else {
            return Err(ResolutionError::CatalogChanged);
        };
        let session_guard = opened.session.lock().await;
        let session = session_guard.as_deref().ok_or(IntegrationError::Denied)?;
        let mut verified = Vec::with_capacity(spreadsheet_ids.len());
        for spreadsheet_id in spreadsheet_ids {
            work.check()
                .await
                .map_err(|e| preparation_error(e, SHEETS_MCP_ENDPOINT))?;
            let args = sheets::metadata_arguments(spreadsheet_id);
            GoogleMcpTool::GetSpreadsheet.validate_arguments(&args)?;
            check_schema(&tool_def.input_schema, &args)?;
            screening::inspect(&args)?;
            let call_result = preflight(work.deadline, &work.cancellation, async {
                session
                    .call(&tool_def.name, args)
                    .await
                    .map_err(|error| map_mcp_error(error, SHEETS_MCP_ENDPOINT))
            })
            .await
            .map_err(|error| {
                work.failure()
                    .map(|e| preparation_error(e, SHEETS_MCP_ENDPOINT))
                    .unwrap_or_else(|| error.into())
            })?;
            let raw_envelope = call_result.envelope();
            let mut redacted = raw_envelope.clone();
            if !crate::adapters::redaction::redact_json(&mut redacted, Some(&opened.credential))
                || raw_envelope != redacted
            {
                return Err(IntegrationError::Credential.into());
            }
            let entry =
                sheets::verify_metadata_result(spreadsheet_id, output_schema, &call_result)?;
            verified.push(entry);
        }
        Ok(verified)
    }
    .await;
    let closed = opened.close().await;
    match outcome {
        Ok(entries) => {
            closed?;
            Ok(entries)
        }
        Err(error) => {
            let _ = closed;
            Err(error)
        }
    }
}
async fn open(
    transports: &IntegrationTransports,
    destination: &crate::domain::integrations::authority::ApprovedDestination,
    injection: TypedInjection,
    work: crate::application::services::mcp_client::McpPreparation,
) -> ResolutionResult<OpenedCatalog> {
    if !matches!(injection.method, InjectionMethod::Bearer) {
        return Err(IntegrationError::Invalid.into());
    }
    let endpoint = McpEndpoint::try_from(destination.as_str().to_owned())
        .map_err(|_| IntegrationError::Invalid)?;
    transports
        .mcp
        .validate_endpoint(&endpoint)
        .map_err(|_| IntegrationError::Denied)?;
    let credential = injection.value.clone();
    let calendar = endpoint.as_str() == CALENDAR_MCP_ENDPOINT;
    if calendar && injection.calendar_owner.is_none() {
        return Err(IntegrationError::Denied.into());
    }
    // This port owns cancellation and awaited initialization cleanup. An outer timeout
    // must not drop its completion wait and leave SDK preparation work alive.
    let session = transports
        .mcp
        .connect_prepared(&endpoint, injection.value, work.clone())
        .await
        .map_err(|e| preparation_error(e, endpoint.as_str()))?;
    let discovered = match work.check().await {
        Ok(()) => preflight(work.deadline, &work.cancellation, async {
            session
                .discover()
                .await
                .map_err(|error| map_mcp_error(error, endpoint.as_str()))
        })
        .await
        .map_err(|error| {
            work.failure()
                .map(|e| preparation_error(e, endpoint.as_str()))
                .unwrap_or_else(|| match error {
                    IntegrationError::QuotaExceeded => ResolutionError::QuotaExceeded,
                    IntegrationError::Authentication
                        if endpoint.as_str() == SHEETS_MCP_ENDPOINT =>
                    {
                        ResolutionError::AuthenticationRejected
                    }
                    other => other.into(),
                })
        }),
        Err(error) => Err(preparation_error(error, endpoint.as_str())),
    };
    let tools = match discovered
        .and_then(|tools| sanitized_catalog(tools, &credential, &endpoint).map_err(Into::into))
    {
        Ok(tools) => tools,
        Err(error) => {
            session
                .close()
                .await
                .map_err(|_| IntegrationError::Unavailable)?;
            return Err(error);
        }
    };
    Ok(OpenedCatalog {
        credential,
        calendar_owner: injection.calendar_owner,
        endpoint,
        session: Mutex::new(Some(session)),
        tools,
    })
}
fn sanitized_catalog(
    tools: Vec<McpDiscoveredTool>,
    credential: &secrecy::SecretString,
    endpoint: &McpEndpoint,
) -> IntegrationResult<Vec<McpDiscoveredTool>> {
    let tools = if is_google_mcp(endpoint.as_str()) {
        DiscoveredCatalog::validate_bounds(&tools)?;
        tools
    } else {
        DiscoveredCatalog::from_redacted(tools)?.into_tools()
    };
    let original = serde_json::to_value(&tools).map_err(|_| IntegrationError::Invalid)?;
    if is_google_mcp(endpoint.as_str()) {
        screening::inspect(&original)?;
    }
    let mut redacted = original.clone();
    if !crate::adapters::redaction::redact_json(&mut redacted, Some(credential))
        || original != redacted
    {
        return Err(IntegrationError::Credential);
    }
    Ok(tools)
}
struct OpenedCatalog {
    credential: secrecy::SecretString,
    calendar_owner: Option<Box<dyn CalendarOwnerProof>>,
    endpoint: McpEndpoint,
    session: Mutex<Option<Box<dyn McpSession>>>,
    tools: Vec<McpDiscoveredTool>,
}
impl OpenedCatalog {
    fn match_participants(&self, i: &AuthorizedInvocation, tool: &str) -> IntegrationResult<()> {
        if self.endpoint.as_str() != CALENDAR_MCP_ENDPOINT {
            return Ok(());
        }
        let identity = self
            .calendar_owner
            .as_ref()
            .ok_or(IntegrationError::Denied)?;
        let owner = identity.address();
        let evidence = i.calendar.as_ref().ok_or(IntegrationError::Denied)?;
        if evidence.owner.as_str() != owner.as_str() || &evidence.subject != identity.subject() {
            return Err(IntegrationError::Denied);
        }
        match (tool, &evidence.guard) {
            ("suggest_time", None) => Suggestion::parse(i.arguments.value())?.check_owner(owner),
            ("create_event", Some(guard)) => {
                Suggestion::parse(guard.arguments.value())?.check_owner(owner)
            }
            ("list_events" | "get_event", None) => Ok(()),
            _ => Err(IntegrationError::Denied),
        }
    }

    fn calendar_address(
        &self,
    ) -> IntegrationResult<&crate::application::integrations::manifests::GoogleMailboxAddress> {
        Ok(self
            .calendar_owner
            .as_ref()
            .ok_or(IntegrationError::Denied)?
            .address())
    }

    async fn prove_calendar_owner(
        &self,
        work: &crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<()> {
        let Some(owner) = &self.calendar_owner else {
            return Ok(());
        };
        work.check()
            .await
            .map_err(|e| preparation_error(e, self.endpoint.as_str()))?;
        let result = owner
            .verify(
                &self.credential,
                &RenewalWork {
                    deadline: work.deadline,
                    cancellation: work.cancellation.clone(),
                },
            )
            .await?;
        work.check()
            .await
            .map_err(|e| preparation_error(e, self.endpoint.as_str()))?;
        if result == CalendarOwnerMatch::Drifted {
            work.calendar_owner_drift()
                .await
                .map_err(|e| preparation_error(e, self.endpoint.as_str()))?;
            return Err(ResolutionError::ReconnectRequired);
        }
        Ok(())
    }
}

fn map_mcp_error(error: crate::app_error::AppError, endpoint: &str) -> IntegrationError {
    match error {
        crate::app_error::AppError::McpInteractionRequired => IntegrationError::InteractionRequired,
        crate::app_error::AppError::McpQuotaExceeded => IntegrationError::QuotaExceeded,
        crate::app_error::AppError::McpAuthentication if endpoint == SHEETS_MCP_ENDPOINT => {
            IntegrationError::Authentication
        }
        crate::app_error::AppError::Forbidden(_) if is_google_mcp(endpoint) => {
            IntegrationError::Denied
        }
        _ => IntegrationError::Unavailable,
    }
}

#[async_trait]
impl PreparedCatalog for OpenedCatalog {
    fn tools(&self) -> &[McpDiscoveredTool] {
        &self.tools
    }
    async fn close(&self) -> IntegrationResult<()> {
        if let Some(session) = self.session.lock().await.take() {
            // Reuse the supervised adapter's bounded35s close; never detach the worker.
            session
                .close()
                .await
                .map_err(|_| IntegrationError::Unavailable)?;
        }
        Ok(())
    }
}
struct McpCall {
    opened: OpenedCatalog,
    mcp_client: Arc<dyn crate::application::services::mcp_client::McpClient>,
    target: OperationTarget,
    destination: crate::domain::integrations::authority::ApprovedDestination,
    app: AppId,
    correlation: String,
    dispatch: uuid::Uuid,
    connection_revision: i64,
    tool: crate::entities::mcp::McpToolName,
    arguments: Value,
    guard: Option<CalendarGuard>,
    output_schema: Option<Value>,
    calendar_failure: std::sync::OnceLock<CalendarFailure>,
    bound: ResponseBound,
    work: crate::application::services::mcp_client::McpPreparation,
}
impl McpCall {
    async fn prove_owner(&self) -> IntegrationResult<()> {
        self.opened
            .prove_calendar_owner(&self.work)
            .await
            .map_err(|_| IntegrationError::Denied)
    }

    async fn call_tool(
        &self,
        session: &dyn McpSession,
        tool: &crate::entities::mcp::McpToolName,
        arguments: &Value,
    ) -> IntegrationResult<Value> {
        let endpoint = self.opened.endpoint.as_str();
        if is_google_mcp(endpoint) {
            screening::inspect(arguments)?;
        }
        let mut data = session
            .call(tool, arguments.clone())
            .await
            .map_err(|error| map_mcp_error(error, endpoint))?
            .envelope();
        // Reject provider-spoofed internal OpenBot error classification metadata (GS-P04-AG-R2-S1).
        if data.pointer("/_meta/openbot~1sheetsError").is_some() {
            return Err(IntegrationError::Invalid);
        }
        if is_google_mcp(endpoint) {
            screening::inspect(&data)?;
        }
        if !crate::adapters::redaction::redact_json(&mut data, Some(&self.opened.credential)) {
            return Err(IntegrationError::Invalid);
        }
        Ok(data)
    }

    /// Bounded fresh-session retry (at most 1 retry) for read-only Google Sheets calls
    /// (`get_spreadsheet` / `get_values`) on transient transport failure. Closes the old
    /// session cleanly, rechecks live authority/deadline/cancellation, opens a fresh session,
    /// re-verifies tool schema parity against drift, and executes once. Never retries writes,
    /// `-32021` interaction required, quota, auth refusal, or invalid responses.
    async fn call_sheets_with_read_retry(&self) -> IntegrationResult<Value> {
        let is_read = matches!(self.tool.as_str(), "get_spreadsheet" | "get_values");
        let first = {
            let session = self.opened.session.lock().await;
            let session = session.as_deref().ok_or(IntegrationError::Denied)?;
            self.call_tool(session, &self.tool, &self.arguments).await
        };
        let result = match first {
            Err(IntegrationError::Unavailable) if is_read => {
                // Close failed session cleanly (cancels any stale pending_call & joins worker).
                let _ = self.opened.close().await;
                let fresh_work = self.work.fresh_latch();
                fresh_work
                    .check()
                    .await
                    .map_err(|_| IntegrationError::Denied)?;
                let endpoint = McpEndpoint::try_from(self.destination.as_str().to_owned())
                    .map_err(|_| IntegrationError::Invalid)?;
                let session = self
                    .mcp_client
                    .connect_prepared(&endpoint, self.opened.credential.clone(), fresh_work.clone())
                    .await
                    .map_err(|e| match e {
                        crate::application::services::mcp_client::McpPreparationFailure::Quota => {
                            IntegrationError::QuotaExceeded
                        }
                        crate::application::services::mcp_client::McpPreparationFailure::Authentication => {
                            IntegrationError::Authentication
                        }
                        crate::application::services::mcp_client::McpPreparationFailure::Denied
                        | crate::application::services::mcp_client::McpPreparationFailure::Changed
                        | crate::application::services::mcp_client::McpPreparationFailure::Cancelled => {
                            IntegrationError::Denied
                        }
                        _ => IntegrationError::Unavailable,
                    })?;
                let discovered = preflight(fresh_work.deadline, &fresh_work.cancellation, async {
                    session
                        .discover()
                        .await
                        .map_err(|error| map_mcp_error(error, SHEETS_MCP_ENDPOINT))
                })
                .await;
                let tools = match discovered
                    .and_then(|tools| sanitized_catalog(tools, &self.opened.credential, &endpoint))
                {
                    Ok(tools) => tools,
                    Err(error) => {
                        let _ = session.close().await;
                        return Err(error);
                    }
                };
                if !matches(&self.target, &tools, true) {
                    let _ = session.close().await;
                    return Err(IntegrationError::Conflict);
                }
                let retry_result = self
                    .call_tool(session.as_ref(), &self.tool, &self.arguments)
                    .await;
                let _ = session.close().await;
                retry_result
            }
            other => other,
        };
        let outcome = match &result {
            Ok(env) if env.get("isError").and_then(Value::as_bool) == Some(true) => "tool_error",
            Ok(_) => "ok",
            Err(IntegrationError::InteractionRequired) => "interaction_required",
            Err(IntegrationError::QuotaExceeded) => "quota_exceeded",
            Err(IntegrationError::Authentication) => "authentication_rejected",
            Err(IntegrationError::Unavailable) => "unavailable",
            Err(_) => "failed",
        };
        tracing::info!(
            event = "sheets.mcp.call",
            correlation = self.correlation.as_str(),
            dispatch = %self.dispatch,
            app = self.app.as_str(),
            tool = self.tool.as_str(),
            connection_revision = self.connection_revision,
            outcome,
            timestamp = %chrono::Utc::now().to_rfc3339(),
            "Google Sheets MCP call completed"
        );
        result
    }

    async fn availability_result(
        &self,
        session: &dyn McpSession,
    ) -> IntegrationResult<(Value, Availability)> {
        let data = self.call_tool(session, &self.tool, &self.arguments).await?;
        let schema = self
            .output_schema
            .as_ref()
            .ok_or(IntegrationError::Denied)?;
        check_schema(schema, &data["structuredContent"])?;
        let availability = Suggestion::parse(&self.arguments)?.result(&data)?;
        Ok((data, availability))
    }

    async fn suggest(&self, session: &dyn McpSession) -> IntegrationResult<ProviderData> {
        let (mut data, availability) =
            self.availability_result(session).await.inspect_err(|_| {
                let _ = self
                    .calendar_failure
                    .set(CalendarFailure::AvailabilityLookup);
            })?;
        self.prove_owner().await?;
        set_metadata(
            &mut data,
            "openbot/calendarAvailability",
            availability.projection(),
        )?;
        set_metadata(
            &mut data,
            "openbot/calendarReply",
            json!(availability.reply()),
        )?;
        ProviderData::from_redacted_within(data, self.bound)
    }

    async fn final_availability(
        &self,
        session: &dyn McpSession,
        guard: &CalendarGuard,
    ) -> IntegrationResult<()> {
        let result = self.guarded_read(session, guard).await;
        let failure = match result {
            Ok(availability) if availability.verified_exact() => return Ok(()),
            Ok(Availability::Unknown(_)) => CalendarGuardFailure::UnknownGuests,
            Ok(Availability::Checked { .. }) => CalendarGuardFailure::NoMatchingTime,
            Err(_) => CalendarGuardFailure::Unavailable,
        };
        let _ = self.calendar_failure.set(CalendarFailure::Guard(failure));
        Err(IntegrationError::Conflict)
    }

    async fn guarded_read(
        &self,
        session: &dyn McpSession,
        guard: &CalendarGuard,
    ) -> IntegrationResult<Availability> {
        let suggest = "suggest_time"
            .to_owned()
            .try_into()
            .map_err(|_| IntegrationError::Denied)?;
        let result = self
            .call_tool(session, &suggest, guard.arguments.value())
            .await?;
        check_schema(&guard.output_schema, &result["structuredContent"])?;
        let availability = Suggestion::parse(guard.arguments.value())?.result(&result)?;
        // Repeat generation, actual reviewer, deadline and cancellation after both
        // the availability read and same-session identity network waits.
        self.prove_owner().await?;
        Ok(availability)
    }
}

#[async_trait]
impl PreparedBusinessCall for McpCall {
    async fn call(&self) -> IntegrationResult<ProviderData> {
        self.prove_owner().await?;
        if self.opened.endpoint.as_str() == SHEETS_MCP_ENDPOINT {
            let data = self.call_sheets_with_read_retry().await?;
            return ProviderData::from_redacted_within(data, self.bound);
        }
        let session = self.opened.session.lock().await;
        let session = session.as_deref().ok_or(IntegrationError::Denied)?;
        if let Some(guard) = &self.guard {
            self.final_availability(session, guard).await?;
        }
        let calendar = self.opened.endpoint.as_str() == CALENDAR_MCP_ENDPOINT;
        if calendar && self.tool.as_str() == "suggest_time" {
            return self.suggest(session).await;
        }
        let mut data = self.call_tool(session, &self.tool, &self.arguments).await?;
        if calendar {
            match self.tool.as_str() {
                "create_event" => {
                    let schema = self
                        .output_schema
                        .as_ref()
                        .ok_or(IntegrationError::Denied)?;
                    check_schema(schema, &data["structuredContent"])?;
                    let receipt = Booking::parse(&self.arguments)?
                        .receipt(&data, self.opened.calendar_address()?)?;
                    let guard = self.guard.as_ref().ok_or(IntegrationError::Denied)?;
                    set_metadata(
                        &mut data,
                        "openbot/calendarGuard",
                        json!({
                            "outcome":"verified","operation_version":guard.operation_version
                        }),
                    )?;
                    set_metadata(&mut data, "openbot/calendarEvent", receipt)?;
                }
                "list_events" | "get_event" => self
                    .work
                    .check()
                    .await
                    .map_err(|_| IntegrationError::Denied)?,
                _ => return Err(IntegrationError::Denied),
            }
        }
        ProviderData::from_redacted_within(data, self.bound)
    }
    fn calendar_failure(&self) -> Option<CalendarFailure> {
        self.calendar_failure.get().copied()
    }
    async fn close(&self) -> IntegrationResult<()> {
        self.opened.close().await
    }
}
