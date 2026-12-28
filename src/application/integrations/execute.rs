//! Private authenticated execution, before entering the host's native effect protocol.
use super::{private::TypedInjection, registry::CodeOwnedRegistry, renewal::*, *};
use crate::domain::integrations::*;
use async_trait::async_trait;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[async_trait]
pub(crate) trait AuthenticatedTransports: Send + Sync {
    fn mcp_destination(
        &self,
        destination: &crate::domain::integrations::authority::ApprovedDestination,
    ) -> IntegrationResult<()>;
    async fn discover_mcp(
        &self,
        context: &OwnerDiscoveryContext,
        injection: TypedInjection,
        work: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn discovery::PreparedCatalog>>;
    fn http_url(&self, invocation: &AuthorizedInvocation) -> IntegrationResult<url::Url>;
    fn http_method(&self, invocation: &AuthorizedInvocation) -> IntegrationResult<String> {
        invocation
            .arguments
            .value()
            .get("method")
            .and_then(|value| value.as_str())
            .map(|method| method.trim().to_ascii_uppercase())
            .filter(|method| !method.is_empty())
            .ok_or(IntegrationError::Invalid)
    }
    async fn prepare_http(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        injection: TypedInjection,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>>;
    async fn prepare_mcp(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        injection: TypedInjection,
        work: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>>;
    async fn verify_google_spreadsheets(
        &self,
        destination: &crate::domain::integrations::authority::ApprovedDestination,
        spreadsheet_ids: &[SpreadsheetId],
        injection: TypedInjection,
        work: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Vec<VerifiedSpreadsheet>>;
}

pub(crate) struct AuthenticatedExecution {
    pub registry: Arc<CodeOwnedRegistry>,
    pub credentials: Arc<dyn ExecutionCredentials>,
    pub transports: Arc<dyn AuthenticatedTransports>,
}
impl AuthenticatedExecution {
    pub(crate) fn validate(&self, i: &AuthorizedInvocation) -> IntegrationResult<()> {
        i.target.validate()?;
        // Revalidate even an in-process projection, just as a decoded wire message would be.
        OperationArguments::new(i.arguments.value().clone())?;
        let entry = self.registry.get(&i.authorization.app)?;
        if self.registry.policy(&i.authorization.app)? != i.authorization.app_policy
            || !entry.app.destinations.is_empty()
                && !entry
                    .app
                    .destinations
                    .contains(&i.authorization.destination)
        {
            return Err(IntegrationError::Denied);
        }
        let manifest = self
            .registry
            .manifest(&i.authorization.app)
            .and_then(|entry| entry.mcp.as_ref());
        let reserved = super::manifests::reserved_google_mcp(i.authorization.destination.as_str());
        let is_sheets = super::manifests::is_sheets_mcp_app(&i.authorization.app)
            || i.authorization.destination.as_str() == super::manifests::SHEETS_MCP_ENDPOINT;
        if is_sheets {
            if !super::manifests::is_sheets_mcp_app(&i.authorization.app)
                || i.authorization.destination.as_str() != super::manifests::SHEETS_MCP_ENDPOINT
            {
                return Err(IntegrationError::Denied);
            }
            let Some(evidence) = i.sheets.as_ref() else {
                return Err(IntegrationError::Denied);
            };
            let OperationTarget::Mcp { tool, .. } = &i.target else {
                return Err(IntegrationError::Denied);
            };
            if evidence.tool != tool.as_str()
                || i.arguments
                    .value()
                    .get("spreadsheetId")
                    .and_then(serde_json::Value::as_str)
                    != Some(evidence.spreadsheet_id.as_str())
            {
                return Err(IntegrationError::Denied);
            }
        } else if i.sheets.is_some() {
            return Err(IntegrationError::Denied);
        }
        super::calendar::validate_invocation(i)?;
        if let Some(policy) = manifest {
            if policy.endpoint()?.as_str() != i.authorization.destination.as_str()
                || !matches!(i.target, OperationTarget::Mcp { .. })
            {
                return Err(IntegrationError::Denied);
            }
        } else if reserved {
            return Err(IntegrationError::Denied);
        }
        match &i.target {
            OperationTarget::Http => {
                let url = self.transports.http_url(i)?;
                meeting_calendar_http(i, &url)?;
                if super::manifests::reserved_google_mcp(url.as_str()) {
                    return Err(IntegrationError::Denied);
                }
                let method = self.transports.http_method(i)?;
                entry
                    .app
                    .transport
                    .http_request(&method, &url, &entry.app.capabilities)
            }
            OperationTarget::Mcp {
                tool,
                output_schema,
                ..
            } => {
                entry.app.transport.mcp()?;
                if let Some(mcp) = manifest {
                    let policy = mcp.tool(tool.as_str())?;
                    if output_schema.is_none() {
                        return Err(IntegrationError::Denied);
                    }
                    super::screening::inspect(i.arguments.value())?;
                    policy.validate_arguments(i.arguments.value())?;
                }
                self.transports
                    .mcp_destination(&i.authorization.destination)
            }
        }
    }
    async fn prepare(
        &self,
        i: &AuthorizedInvocation,
        c: &ExecutionContext,
    ) -> ResolutionResult<(Box<dyn PreparedBusinessCall>, CredentialGeneration)> {
        self.validate(i)?;
        for _ in 0..2 {
            let credential = self.credentials.resolve(i, c).await?;
            if credential.authorization != i.authorization {
                return Err(IntegrationError::Denied.into());
            }
            let generation = credential.generation;
            let call = match &i.target {
                OperationTarget::Http => {
                    self.transports
                        .prepare_http(i, c, credential.injection)
                        .await?
                }
                OperationTarget::Mcp { .. } => {
                    self.transports
                        .prepare_mcp(
                            i,
                            c,
                            credential.injection,
                            super::preparation::business(
                                self.credentials.clone(),
                                i,
                                c,
                                generation,
                            ),
                        )
                        .await?
                }
            };
            // DNS/catalog may have waited. The same genuine host guard is required again.
            let latest = match self.credentials.resolve(i, c).await {
                Ok(value) => value,
                Err(error) => {
                    let _ = call.close().await;
                    return Err(error);
                }
            };
            if latest.authorization != i.authorization {
                call.close().await?;
                return Err(IntegrationError::Denied.into());
            }
            if latest.generation == generation {
                return Ok((call, generation));
            }
            call.close().await?;
        }
        Err(ResolutionError::Retry(RetryReason::Unavailable, None))
    }
    async fn execute(&self, i: AuthorizedInvocation, c: ExecutionContext) -> ExecutionOutcome {
        tracing::debug!(correlation=i.correlation.as_str(), dispatch=%i.dispatch.as_uuid(), app=i.authorization.app.as_str(), "Preparing integration operation");
        let (call, generation) = match Box::pin(self.prepare(&i, &c)).await {
            Ok(prepared) => prepared,
            Err(error) => {
                return ExecutionOutcome::PreDispatch {
                    failure: preparation_failure(error),
                };
            }
        };
        let guarded = GuardedCall {
            call,
            credentials: self.credentials.clone(),
            invocation: i.clone(),
            context: c.clone(),
            generation,
            called: AtomicBool::new(false),
        };
        // Native dispatch supervises the actual work and settles bounded late truth. Do not
        // drop its settlement with another timeout here; native cancellation owns that boundary.
        tracing::info!(
            event = "credential.used",
            correlation = i.correlation.as_str(),
            dispatch = %i.dispatch.as_uuid(),
            app = i.authorization.app.as_str(),
            grant_id = %i.authorization.grant.as_uuid(),
            "Injecting vault credential at outbound integration dispatch"
        );
        tracing::info!(
            event = "tool.call",
            correlation = i.correlation.as_str(),
            dispatch = %i.dispatch.as_uuid(),
            app = i.authorization.app.as_str(),
            operation = i.operation.as_str(),
            "Dispatching authenticated integration operation"
        );
        let outcome = match c.dispatch.dispatch(&i, &guarded).await {
            Ok(outcome) => outcome,
            Err(_) => ExecutionOutcome::Uncertain,
        };
        if guarded.close().await.is_err() {
            tracing::warn!("Integration transport cleanup did not finish cleanly");
        }
        outcome
    }
}

fn preparation_failure(error: ResolutionError) -> PreDispatchFailure {
    match error {
        ResolutionError::ReconnectRequired => PreDispatchFailure::ReconnectRequired,
        ResolutionError::Configuration => PreDispatchFailure::Configuration,
        ResolutionError::CatalogChanged => PreDispatchFailure::CatalogChanged,
        ResolutionError::QuotaExceeded
        | ResolutionError::Integration(IntegrationError::QuotaExceeded) => {
            PreDispatchFailure::QuotaExceeded
        }
        ResolutionError::AuthenticationRejected
        | ResolutionError::Integration(IntegrationError::Authentication) => {
            PreDispatchFailure::AuthenticationRejected
        }
        ResolutionError::Cancelled => PreDispatchFailure::Cancelled,
        ResolutionError::Retry(_, _) => PreDispatchFailure::Retry,
        ResolutionError::Integration(IntegrationError::Invalid | IntegrationError::Limit) => {
            PreDispatchFailure::Invalid
        }
        ResolutionError::Integration(IntegrationError::Storage | IntegrationError::Unavailable) => {
            PreDispatchFailure::Retry
        }
        ResolutionError::Integration(_) => PreDispatchFailure::Denied,
    }
}

struct GuardedCall {
    call: Box<dyn PreparedBusinessCall>,
    credentials: Arc<dyn ExecutionCredentials>,
    invocation: AuthorizedInvocation,
    context: ExecutionContext,
    generation: CredentialGeneration,
    called: AtomicBool,
}
#[async_trait]
impl PreparedBusinessCall for GuardedCall {
    async fn call(&self) -> IntegrationResult<ProviderData> {
        if self.called.swap(true, Ordering::AcqRel) {
            return Err(IntegrationError::Denied);
        }
        super::preparation::check_business_authority(
            self.credentials.as_ref(),
            &self.invocation,
            &self.context,
            self.generation,
        )
        .await?;
        self.call.call().await
    }
    fn calendar_failure(&self) -> Option<super::dispatch::CalendarFailure> {
        self.call.calendar_failure()
    }
    async fn close(&self) -> IntegrationResult<()> {
        self.call.close().await
    }
}
#[async_trait]
impl ExecutionGateway for AuthenticatedExecution {
    async fn discover_mcp(&self, c: OwnerDiscoveryContext) -> IntegrationResult<DiscoveredCatalog> {
        let entry = self.registry.get(&c.authorization.app)?;
        if (super::manifests::is_sheets_mcp_app(&c.authorization.app)
            || c.authorization.destination.as_str() == super::manifests::SHEETS_MCP_ENDPOINT)
            && (!super::manifests::is_sheets_mcp_app(&c.authorization.app)
                || c.authorization.destination.as_str() != super::manifests::SHEETS_MCP_ENDPOINT
                || !c
                    .authorization
                    .binding
                    .as_str()
                    .starts_with("mcp-discovery/"))
        {
            return Err(IntegrationError::Denied);
        }
        if self.registry.policy(&c.authorization.app)? != c.authorization.app_policy
            || !entry.app.destinations.is_empty()
                && !entry
                    .app
                    .destinations
                    .contains(&c.authorization.destination)
        {
            return Err(IntegrationError::Denied);
        }
        entry.app.transport.mcp()?;
        let mcp = self
            .registry
            .manifest(&c.authorization.app)
            .and_then(|manifest| manifest.mcp.as_ref());
        if mcp.is_none() && super::manifests::is_google_mcp(c.authorization.destination.as_str()) {
            return Err(IntegrationError::Denied);
        }
        self.transports
            .mcp_destination(&c.authorization.destination)?;
        for _ in 0..2 {
            let credential = self
                .credentials
                .resolve_configuration(&c)
                .await
                .map_err(discovery_error)?;
            if credential.authorization != c.authorization {
                return Err(IntegrationError::Denied);
            }
            let generation = credential.generation;
            let catalog = self
                .transports
                .discover_mcp(
                    &c,
                    credential.injection,
                    super::preparation::configuration(self.credentials.clone(), &c, generation),
                )
                .await
                .map_err(discovery_error)?;
            let latest = self.credentials.resolve_configuration(&c).await;
            let tools = catalog
                .tools()
                .iter()
                .filter(|tool| mcp.is_none_or(|policy| policy.tool(tool.name.as_str()).is_ok()))
                .cloned()
                .collect();
            let closed = catalog.close().await;
            let latest = latest.map_err(discovery_error)?;
            closed?;
            if latest.authorization != c.authorization {
                return Err(IntegrationError::Denied);
            }
            if generation != latest.generation {
                continue;
            }
            self.credentials.check_configuration(&c, generation).await?;
            return DiscoveredCatalog::from_redacted(tools);
        }
        Err(IntegrationError::Conflict)
    }
    async fn execute_http(
        &self,
        i: AuthorizedInvocation,
        c: ExecutionContext,
    ) -> IntegrationResult<ExecutionOutcome> {
        if i.target != OperationTarget::Http {
            return Err(IntegrationError::Invalid);
        }
        Ok(self.execute(i, c).await)
    }
    async fn call_mcp(
        &self,
        i: AuthorizedInvocation,
        c: ExecutionContext,
    ) -> IntegrationResult<ExecutionOutcome> {
        if !matches!(i.target, OperationTarget::Mcp { .. }) {
            return Err(IntegrationError::Invalid);
        }
        Ok(self.execute(i, c).await)
    }
    async fn verify_google_spreadsheets(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        spreadsheet_ids: Vec<SpreadsheetId>,
        work: ConnectWork,
    ) -> IntegrationResult<Vec<VerifiedSpreadsheet>> {
        if spreadsheet_ids.is_empty() || spreadsheet_ids.len() > MAX_VERIFY_SPREADSHEETS_PER_REQUEST
        {
            return Err(IntegrationError::Invalid);
        }
        if work.cancellation.is_cancelled() || work.deadline <= chrono::Utc::now() {
            return Err(IntegrationError::Denied);
        }
        let mut unique = Vec::with_capacity(spreadsheet_ids.len());
        let mut seen = std::collections::BTreeSet::new();
        for id in spreadsheet_ids {
            if seen.insert(id.clone()) {
                unique.push(id);
            }
        }
        let app = AppId::parse("sheets_mcp")?;
        let entry = self.registry.get(&app)?;
        entry.app.transport.mcp()?;
        let destination = crate::domain::integrations::authority::ApprovedDestination::parse(
            super::manifests::SHEETS_MCP_ENDPOINT,
        )?;
        if !entry.app.destinations.contains(&destination) {
            return Err(IntegrationError::Denied);
        }
        self.transports.mcp_destination(&destination)?;
        for _ in 0..2 {
            let credential = self
                .credentials
                .resolve_owner_sheets_credential(owner, account, expected, &work)
                .await
                .map_err(discovery_error)?;
            let generation = credential.generation;
            let verified = self
                .transports
                .verify_google_spreadsheets(
                    &destination,
                    &unique,
                    credential.injection,
                    super::preparation::owner_sheets(
                        self.credentials.clone(),
                        owner,
                        account,
                        expected,
                        &work,
                        generation,
                    ),
                )
                .await
                .map_err(discovery_error)?;
            match self
                .credentials
                .check_owner_sheets_generation(owner, account, expected, generation)
                .await
            {
                Ok(()) => {
                    return self
                        .credentials
                        .save_verified_spreadsheets(owner, account, expected, generation, &verified)
                        .await;
                }
                Err(IntegrationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(IntegrationError::Conflict)
    }
}

fn discovery_error(error: ResolutionError) -> IntegrationError {
    match error {
        ResolutionError::Integration(error) => error,
        ResolutionError::ReconnectRequired => IntegrationError::Credential,
        ResolutionError::AuthenticationRejected => IntegrationError::Authentication,
        ResolutionError::QuotaExceeded => IntegrationError::QuotaExceeded,
        ResolutionError::CatalogChanged
        | ResolutionError::Configuration
        | ResolutionError::Retry(_, _) => IntegrationError::Unavailable,
        ResolutionError::Cancelled => IntegrationError::Denied,
    }
}

fn meeting_calendar_http(i: &AuthorizedInvocation, url: &url::Url) -> IntegrationResult<()> {
    let path = url.path();
    let calendar_path = match url.host_str() {
        Some("www.googleapis.com") => path.starts_with("/calendar/v3/"),
        Some("graph.microsoft.com") => {
            path == "/v1.0/me/calendar"
                || path.starts_with("/v1.0/me/calendar/")
                || path.starts_with("/v1.0/me/calendars/")
        }
        _ => false,
    };
    let scheduler = i
        .authorization
        .binding
        .as_str()
        .starts_with("meeting-calendar/");
    let list = i.operation.as_str() == "meeting.calendar.list";
    let get = i.operation.as_str() == "meeting.calendar.get";
    let identity = i.operation.as_str() == "meeting.calendar.primary_id";
    if calendar_path != scheduler || scheduler != (list || get || identity) {
        return Err(IntegrationError::Denied);
    }
    if !scheduler {
        return Ok(());
    }
    let segments: Vec<_> = url
        .path_segments()
        .ok_or(IntegrationError::Denied)?
        .collect();
    let exact = match (url.host_str(), segments.as_slice()) {
        (Some("www.googleapis.com"), ["calendar", "v3", "calendars", "primary"]) => {
            identity && url.query() == Some("fields=id")
        }
        (Some("graph.microsoft.com"), ["v1.0", "me", "calendar"]) => {
            identity && url.query_pairs().eq([("$select".into(), "id".into())])
        }
        (Some("www.googleapis.com"), ["calendar", "v3", "calendars", calendar, "events"]) => {
            !calendar.is_empty() && list
        }
        (
            Some("www.googleapis.com"),
            ["calendar", "v3", "calendars", calendar, "events", event],
        ) => !calendar.is_empty() && !event.is_empty() && get,
        (Some("graph.microsoft.com"), ["v1.0", "me", "calendar", "calendarView"]) => list,
        (Some("graph.microsoft.com"), ["v1.0", "me", "calendars", calendar, "calendarView"]) => {
            !calendar.is_empty() && list
        }
        (Some("graph.microsoft.com"), ["v1.0", "me", "calendar", "events", event]) => {
            !event.is_empty() && get
        }
        (Some("graph.microsoft.com"), ["v1.0", "me", "calendars", calendar, "events", event]) => {
            !calendar.is_empty() && !event.is_empty() && get
        }
        _ => false,
    };
    if !exact
        || i.arguments
            .value()
            .get("method")
            .and_then(serde_json::Value::as_str)
            != Some("GET")
    {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}
