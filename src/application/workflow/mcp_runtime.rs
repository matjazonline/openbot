use super::*;
use crate::application::{
    services::mcp_client::{McpClient, McpSession},
    workflow::{actions::*, lease::*, polling::WorkflowStepKind, worker::WorkflowHandler},
};
use crate::domain::workflow::{CompanyId, ResourceName};
use crate::entities::mcp::McpEndpoint;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

/// Workflow callers resolve a saved slot; an agent caller supplies its immutable binding origin.
#[derive(Clone)]
pub enum McpToolTarget {
    Workflow {
        slot: ResourceName,
    },
    Agent {
        connection: uuid::Uuid,
        origin: crate::application::agent::AgentToolOrigin,
    },
}

/// A direct MCP tool call follows exactly one trusted target kind.
pub struct McpToolCall {
    pub target: McpToolTarget,
    pub tool: TypeName,
    pub arguments: Value,
    pub call: ModelToolCallId,
}

#[async_trait]
pub trait McpActionPreparation: Send + Sync {
    /// The exact frozen request of an `mcp.call` step, after current authority and
    /// resource readiness checks (the same ones reservation enforces).
    async fn mcp_step_request(
        &self,
        claim: &ClaimedWorkflow,
        kind: &WorkflowStepKind,
    ) -> AppResult<ActionRequest>;
    async fn mcp_tool_request(
        &self,
        scope: ActionScope,
        call: &McpToolCall,
    ) -> AppResult<ActionRequest>;
}

/// Use-time facts read in their own short transaction under current authority. Never a
/// grant: reservation re-decides under its locks.
pub struct McpUse {
    pub endpoint: McpEndpoint,
    pub authentication: crate::application::workflow::http::PreparedAuthentication,
    pub credential_revision: i64,
    pub approval_required: bool,
}
#[async_trait]
pub trait McpActionUse: Send + Sync {
    async fn require_mcp_destination(&self, company: CompanyId) -> AppResult<()>;
    async fn mcp_use(&self, request: &ActionRequest) -> AppResult<McpUse>;
}

/// `mcp.call` steps and direct agent MCP tools share one prepared invocation path.
pub struct McpActions<P, D> {
    persistence: P,
    dispatch: ActionService<D>,
    client: Arc<dyn McpClient>,
    lease: LeasePolicy,
}
impl<P, D> McpActions<P, D> {
    pub fn new(
        persistence: P,
        dispatch: D,
        client: Arc<dyn McpClient>,
        lease: LeasePolicy,
    ) -> Self {
        Self {
            persistence,
            dispatch: ActionService::new(dispatch),
            client,
            lease,
        }
    }
}

enum Failure {
    Preparation(AppError),
    Unavailable,
    ContractChanged,
    Dispatch(AppError),
}
impl Failure {
    fn into_error(self) -> AppError {
        match self {
            Self::Preparation(error) | Self::Dispatch(error) => error,
            Self::Unavailable => AppError::BadRequest("MCP server unavailable".into()),
            Self::ContractChanged => {
                AppError::Conflict("MCP tool no longer matches its approved contract".into())
            }
        }
    }
}

impl<P, D> McpActions<P, D>
where
    P: McpActionPreparation + McpActionUse + ActionIntents + ActionEffectStates + Clone + 'static,
    D: ActionDispatch,
{
    pub async fn call_tool(
        &self,
        fence: WorkflowFence,
        call: McpToolCall,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteDispatchObservation> {
        let scope = ActionScope {
            company: fence.scope.company,
            run: fence.scope.run,
            execution: fence.scope.execution,
        };
        let request = self.persistence.mcp_tool_request(scope, &call).await?;
        let intent = ActionService::new(self.persistence.clone())
            .prepare_tool(request.clone(), call.call)
            .await?;
        Box::pin(self.dispatch_prepared(request, intent, fence, cancel))
            .await
            .map_err(Failure::into_error)
    }

    async fn step(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> Result<RemoteDispatchObservation, Failure> {
        let request = self
            .persistence
            .mcp_step_request(claim, kind)
            .await
            .map_err(Failure::Preparation)?;
        let intent = ActionService::new(self.persistence.clone())
            .prepare_step(request.clone())
            .await
            .map_err(Failure::Preparation)?;
        Box::pin(self.dispatch_prepared(request, intent, claim.fence, &CancellationToken::new()))
            .await
    }

    /// While the invocation is only `Prepared`, connect, initialize and compare live
    /// discovery before any possible-dispatch marker exists, so transport failure or drift
    /// fails cleanly. Otherwise reservation decides without MCP I/O (receipt, existing
    /// marker, protection); only an evidence-permitted re-reservation opens lazily.
    async fn dispatch_prepared(
        &self,
        request: ActionRequest,
        intent: ActionIntent,
        fence: WorkflowFence,
        cancel: &CancellationToken,
    ) -> Result<RemoteDispatchObservation, Failure> {
        let subject = intent.approval_subject();
        let state = self
            .persistence
            .effect_state(request.scope, &subject)
            .await
            .map_err(Failure::Dispatch)?;
        let provider = McpCall::<P> {
            persistence: self.persistence.clone(),
            client: self.client.clone(),
            opened: Mutex::new(None),
        };
        if state == ActionEffectState::Prepared
            && request.context.integration.is_none()
            && matches!(request.context.actor, ExecutionActor::User(_))
        {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(RemoteDispatchObservation::Interrupted),
                opened = provider.open(&request) => opened?,
            }
        }
        let observation = self
            .dispatch
            .dispatch_remote(
                &ActionDispatchRequest {
                    subject,
                    fence,
                    lease: self.lease,
                },
                &provider,
                cancel,
            )
            .await;
        provider.close_unused().await;
        observation.map_err(Failure::Dispatch)
    }
}

#[async_trait]
impl<P, D> WorkflowHandler for McpActions<P, D>
where
    P: McpActionPreparation + McpActionUse + ActionIntents + ActionEffectStates + Clone + 'static,
    D: ActionDispatch,
{
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        kind.0 == "mcp.call"
    }
    async fn execute(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        self.run(kind, claim).await
    }
}
impl<P, D> McpActions<P, D>
where
    P: McpActionPreparation + McpActionUse + ActionIntents + ActionEffectStates + Clone + 'static,
    D: ActionDispatch,
{
    /// Protected calls suspend before opening a provider session.
    pub async fn run(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        use ActionStepOutcome as Outcome;
        let result = match self.step(kind, claim).await {
            Ok(RemoteDispatchObservation::PreparationFailed(failure)) => {
                Err(integration_pre_dispatch_failure(ActionFamily::Mcp, failure))
            }
            Ok(RemoteDispatchObservation::Committed(receipt)) => {
                if mcp_result_is_error(&receipt.result) {
                    // The receipt keeps the bounded error result; a tool error never proves
                    // that the effect was not applied, so no new call is ever made for it.
                    match SheetsFailure::from_receipt(&receipt.result) {
                        Some(SheetsFailure::InteractionRequired) => {
                            fail(Outcome::InteractionRequired)
                        }
                        Some(SheetsFailure::QuotaExceeded) => fail(Outcome::QuotaExceeded),
                        Some(SheetsFailure::ReadUnavailable) => fail(Outcome::ReadUnavailable),
                        Some(SheetsFailure::InvalidResult) => fail(Outcome::InvalidResult),
                        None => fail(Outcome::ToolError),
                    }
                } else {
                    // Keep the original receipt for reconciliation. Workflow field
                    // bindings must never extract typed binary bytes into model text.
                    crate::services::mcp_client::observation::omit_binary_content(receipt.result)
                        .map_err(|_| {
                            action_step_failure(ActionFamily::Mcp, Outcome::ContractChanged)
                        })
                }
            }
            Ok(RemoteDispatchObservation::ApprovalParked(wait)) => {
                return WorkflowHandlerOutcome::Suspended(SuspendedWorkflow { wait });
            }
            Ok(RemoteDispatchObservation::ApprovalRequired) => fail(Outcome::ApprovalRequired),
            Ok(RemoteDispatchObservation::PossibleDispatchExists) => {
                fail(Outcome::PossibleDispatchExists)
            }
            Ok(RemoteDispatchObservation::Interrupted) => fail(Outcome::Interrupted),
            Err(Failure::Preparation(error)) => fail(Outcome::Preparation(&error)),
            Err(Failure::Unavailable) => fail(Outcome::Unavailable),
            Err(Failure::ContractChanged) => fail(Outcome::ContractChanged),
            Err(Failure::Dispatch(error)) => fail(Outcome::Dispatch(&error)),
        };
        result.into()
    }
}

struct Opened {
    session: Box<dyn McpSession>,
    credential_revision: i64,
}

/// The provider for exactly one dispatch. A session opened before reservation is moved into
/// the single `tools/call`; dropping this value (cancellation, lease loss) drops the session,
/// whose supervised worker sends protocol cancellation and closes it.
struct McpCall<P> {
    persistence: P,
    client: Arc<dyn McpClient>,
    opened: Mutex<Option<Opened>>,
}
impl<P: McpActionUse> McpCall<P> {
    async fn open(&self, request: &ActionRequest) -> Result<(), Failure> {
        self.persistence
            .require_mcp_destination(request.scope.company)
            .await
            .map_err(Failure::Preparation)?;
        let usage = self
            .persistence
            .mcp_use(request)
            .await
            .map_err(Failure::Preparation)?;
        if usage.approval_required {
            // Reservation reports protection without contacting the server.
            return Ok(());
        }
        let opened = connect_checked(&*self.client, usage, request).await?;
        *self.opened.lock().map_err(|_| Failure::Unavailable)? = Some(opened);
        Ok(())
    }
    fn take(&self) -> Option<Opened> {
        self.opened.lock().ok().and_then(|mut opened| opened.take())
    }
    async fn close_unused(&self) {
        if let Some(opened) = self.take() {
            close(opened.session).await;
        }
    }
}

async fn connect_checked(
    client: &dyn McpClient,
    usage: McpUse,
    request: &ActionRequest,
) -> Result<Opened, Failure> {
    let session = client
        .connect(
            &usage.endpoint,
            usage
                .authentication
                .into_owned()
                .map_err(Failure::Preparation)?,
        )
        .await
        .map_err(connection_failure)?;
    match session.discover().await {
        Ok(tools) if discovery_matches(&request.contract, &tools) => Ok(Opened {
            session,
            credential_revision: usage.credential_revision,
        }),
        Ok(_) => {
            close(session).await;
            Err(Failure::ContractChanged)
        }
        Err(error) => {
            close(session).await;
            Err(connection_failure(error))
        }
    }
}

fn connection_failure(error: AppError) -> Failure {
    match error {
        AppError::McpAuthentication => Failure::Preparation(error),
        _ => Failure::Unavailable,
    }
}

async fn close(session: Box<dyn McpSession>) {
    if session.close().await.is_err() {
        tracing::warn!("MCP session close failed");
    }
}

#[async_trait]
impl<P: McpActionUse> RemoteAction for McpCall<P> {
    /// MCP registers no replay contract: annotations and session ids never prove safety.
    fn replay_contract(&self) -> Option<&ProviderReplayContract> {
        None
    }
    async fn invoke(
        &self,
        action: &FrozenAction,
        invocation: &ProviderInvocation,
    ) -> AppResult<Value> {
        let request = action.request();
        if let Err(error) = self
            .persistence
            .require_mcp_destination(request.scope.company)
            .await
        {
            self.close_unused().await;
            return Err(error);
        }
        let opened = match self.take() {
            Some(opened) => opened,
            // Only an evidence-permitted re-reservation reaches this: after the marker, any
            // failure here stays an unknown effect and nothing is sent.
            None => {
                let usage = self.persistence.mcp_use(request).await?;
                connect_checked(&*self.client, usage, request)
                    .await
                    .map_err(Failure::into_error)?
            }
        };
        // Immediately before tools/call: current authority, unchanged credential, no new
        // protection. Revocation or rotation since the session opened aborts unsent.
        match self.persistence.mcp_use(request).await {
            Ok(current)
                if current.credential_revision == opened.credential_revision
                    && !current.approval_required => {}
            Ok(_) => {
                close(opened.session).await;
                return Err(AppError::Conflict(
                    "MCP credential or policy changed before the call".into(),
                ));
            }
            Err(error) => {
                close(opened.session).await;
                return Err(error);
            }
        }
        let name = crate::entities::mcp::McpToolName::try_from(
            request.contract.contract.name.as_str().to_owned(),
        )
        .map_err(|_| invalid())?;
        let result = opened
            .session
            .call_keyed(
                &name,
                request.arguments.clone(),
                invocation
                    .provider_key()
                    .map(ProviderIdempotencyKey::as_str),
            )
            .await;
        close(opened.session).await;
        Ok(result?.envelope())
    }
}

#[cfg(test)]
pub(crate) async fn assert_mcp_destination_refused<P: McpActionUse>(
    persistence: P,
    client: Arc<dyn McpClient>,
    request: ActionRequest,
) {
    use crate::{
        app_error::AppError,
        entities::mcp::{McpDiscoveredTool, McpToolName},
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct IdleSession(Arc<AtomicUsize>);

    #[async_trait]
    impl McpSession for IdleSession {
        async fn discover(&self) -> AppResult<Vec<McpDiscoveredTool>> {
            panic!("a denied session cannot discover");
        }

        async fn call_keyed(
            &self,
            _name: &McpToolName,
            _arguments: Value,
            _idempotency_key: Option<&str>,
        ) -> AppResult<crate::services::mcp_client::McpCallResult> {
            panic!("a denied session cannot call");
        }

        async fn close(self: Box<Self>) -> AppResult<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let adapter = McpCall {
        persistence,
        client,
        opened: Mutex::new(None),
    };
    assert!(matches!(adapter.open(&request).await,
        Err(Failure::Preparation(AppError::BadRequest(reason)))
            if reason == "MCP destination is prohibited or unavailable"
    ));
    assert!(adapter.take().is_none());
    // Inject only an idle transport to verify the independent reentry gate after session open.
    // The guarded tenant and the frozen request remain unchanged.
    let closed = Arc::new(AtomicUsize::new(0));
    *adapter.opened.lock().unwrap() = Some(Opened {
        session: Box::new(IdleSession(closed.clone())),
        credential_revision: 1,
    });
    let action = FrozenAction::restore(serde_json::to_value(request).unwrap()).unwrap();
    let invocation = prepare_provider(&action, None, std::time::Duration::from_secs(30)).unwrap();
    assert!(matches!(adapter.invoke(&action, &invocation).await,
        Err(AppError::BadRequest(reason)) if reason == "MCP destination is prohibited or unavailable"
    ));
    assert!(adapter.take().is_none());
    assert_eq!(closed.load(Ordering::SeqCst), 1);
}

fn fail(outcome: ActionStepOutcome<'_>) -> WorkflowHandlerResult {
    Err(action_step_failure(ActionFamily::Mcp, outcome))
}
