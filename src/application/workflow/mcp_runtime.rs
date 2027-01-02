use super::*;
use crate::application::{
    agent::ActionEffect,
    services::mcp_client::{
        McpClient, McpPreparation, McpPreparationFailure, McpPreparationResult,
        McpRequestAuthority, McpSession, McpSessionBudget,
    },
    workflow::{
        actions::*, http::PreparedAuthentication, lease::*, polling::WorkflowStepKind,
        worker::WorkflowHandler,
    },
};
use crate::domain::workflow::ResourceName;
use crate::entities::mcp::McpEndpoint;
use chrono::{DateTime, Utc};
use secrecy::ExposeSecret;
use sha2::{Digest, Sha256};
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
    pub authentication: PreparedAuthentication,
    pub credential_revision: i64,
    pub approval_required: bool,
    pub(crate) financial: Option<crate::application::workflow::meta_financial::OutboundAudience>,
}
#[async_trait]
pub trait McpActionUse: Send + Sync {
    async fn mcp_use(&self, request: &ActionRequest) -> AppResult<McpUse>;
    async fn variant_lineage_lookup(&self, _original: &ActionRequest) -> AppResult<ActionRequest> {
        Err(AppError::NotFound(
            "No reviewed native variant receipt lookup".into(),
        ))
    }
    async fn reserve_review_session(
        &self,
        fence: WorkflowFence,
        identity: &ReviewSessionIdentity,
    ) -> AppResult<ReviewSessionAdmission>;
    async fn review_session_live(
        &self,
        fence: WorkflowFence,
        identity: &ReviewSessionIdentity,
        id: uuid::Uuid,
    ) -> AppResult<bool>;
    async fn close_review_session(
        &self,
        identity: &ReviewSessionIdentity,
        id: uuid::Uuid,
        retry_after: Option<chrono::DateTime<chrono::Utc>>,
    ) -> AppResult<()>;
}

/// A durable accounting identity shared by aliases of the same high-entropy native bearer.
#[derive(Clone)]
pub struct ReviewSessionIdentity {
    pub endpoint: McpEndpoint,
    pub credential: [u8; 32],
}

impl ReviewSessionIdentity {
    pub(crate) fn for_bearer(endpoint: McpEndpoint, token: &secrecy::SecretString) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"openbot-meta-review-credential-v1\0");
        digest.update(token.expose_secret().as_bytes());
        Self {
            endpoint,
            credential: digest.finalize().into(),
        }
    }
}

pub enum ReviewSessionAdmission {
    Granted {
        id: uuid::Uuid,
        expires: chrono::DateTime<chrono::Utc>,
    },
    Deferred(chrono::DateTime<chrono::Utc>),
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
    Deferred(DateTime<Utc>),
}
impl Failure {
    fn into_error(self) -> AppError {
        match self {
            Self::Preparation(error) | Self::Dispatch(error) => error,
            Self::Unavailable => AppError::BadRequest("MCP server unavailable".into()),
            Self::ContractChanged => {
                AppError::Conflict("MCP tool no longer matches its approved contract".into())
            }
            Self::Deferred(_) => AppError::ServiceUnavailable(
                "The scheduled review MCP transport is rate limited".into(),
            ),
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
        if request.context.meta_review.is_some()
            && !serde_json::to_vec(&request.arguments)
                .is_ok_and(|bytes| bytes.len() <= McpSessionBudget::MAX_ARGUMENT_BYTES)
        {
            return Err(Failure::Preparation(AppError::BadRequest(
                "Scheduled review MCP arguments exceed 48 KiB".into(),
            )));
        }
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
            fence,
            cancel: cancel.child_token(),
        };
        if state == ActionEffectState::Prepared && request.context.integration.is_none() {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(RemoteDispatchObservation::Interrupted),
                opened = provider.open(&request, fence, cancel) => opened?,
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
    pub(crate) fn dispatch_writer(&self) -> &D {
        self.dispatch.writer()
    }

    pub(crate) async fn prepare_pending_review(
        &self,
        usage: McpUse,
        request: &ActionRequest,
        permit: PendingMcpPermit,
    ) -> AppResult<PendingMcpSession> {
        if usage.approval_required || !requires_prepared_session(&usage, request)? {
            return Err(AppError::Forbidden(
                "The reviewed MCP session is unavailable".into(),
            ));
        }
        let token = usage
            .authentication
            .into_owned()?
            .ok_or(AppError::McpAuthentication)?;
        let identity = ReviewSessionIdentity::for_bearer(usage.endpoint.clone(), &token);
        if identity.endpoint != permit.identity.endpoint
            || identity.credential != permit.identity.credential
        {
            return Err(AppError::McpAuthentication);
        }
        open_counted_review(
            &self.persistence,
            &*self.client,
            usage.endpoint,
            usage.credential_revision,
            token,
            request,
            permit,
        )
        .await
        .map(PendingMcpSession)
        .map_err(|failure| match failure {
            Failure::Deferred(at) => AppError::McpPreparationDeferred(at),
            other => other.into_error(),
        })
    }

    /// The pending session has no tool authority. Close its paid debit before
    /// waiting for transport shutdown, which can otherwise take 35 seconds.
    /// Neither close releases the separate joint preparation turn.
    pub(crate) async fn close_pending_review(
        &self,
        opened: PendingMcpSession,
        deadline: tokio::time::Instant,
    ) {
        let Opened {
            session, review, ..
        } = opened.0;
        let guard = self.lease.supervision_guard();
        if let Some(review) = review {
            let retry_after = review.budget.retry_after();
            let now = tokio::time::Instant::now();
            let outcome = if now < deadline {
                tokio::time::timeout_at(
                    deadline.min(now + guard),
                    self.persistence.close_review_session(
                        &review.identity,
                        review.lease,
                        retry_after,
                    ),
                )
                .await
                .ok()
            } else {
                None
            };
            #[cfg(test)]
            fixture_settlement::record(fixture_settlement::Event::Debit {
                started: now,
                until: deadline.min(now + guard),
                finished: tokio::time::Instant::now(),
                confirmed: matches!(&outcome, Some(Ok(()))),
            });
            if !matches!(&outcome, Some(Ok(()))) {
                tracing::warn!(
                    lease = %review.lease,
                    expires_at = %review.expires_at,
                    ?retry_after,
                    error = ?outcome.and_then(Result::err),
                    "Pending MCP debit close unconfirmed; natural expiry remains in effect"
                );
            }
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            tracing::warn!("Pending MCP transport dropped after the scoped cleanup deadline");
            return;
        }
        let outcome = tokio::time::timeout_at(deadline.min(now + guard), session.close()).await;
        #[cfg(test)]
        fixture_settlement::record(fixture_settlement::Event::Transport {
            started: now,
            until: deadline.min(now + guard),
            finished: tokio::time::Instant::now(),
            confirmed: matches!(&outcome, Ok(Ok(()))),
        });
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "Pending MCP transport close failed"),
            Err(_) => tracing::warn!("Pending MCP transport close timed out"),
        }
    }

    pub(crate) async fn dispatch_pending_review(
        &self,
        writer: &impl RemoteDispatch,
        reservation: RemoteReservation,
        session: PendingMcpSession,
        cancel: CancellationToken,
    ) -> WorkflowHandlerOutcome {
        let provider = McpCall {
            persistence: self.persistence.clone(),
            client: self.client.clone(),
            opened: Mutex::new(Some(session.0)),
            fence: reservation.request.fence,
            cancel: cancel.child_token(),
        };
        let observed = supervise_reserved_remote(writer, reservation, &provider, &cancel).await;
        provider.close_unused().await;
        Self::outcome(observed.map_err(Failure::Dispatch))
    }

    /// Protected calls suspend before opening a provider session.
    pub async fn run(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        Self::outcome(self.step(kind, claim).await)
    }

    fn outcome(observation: Result<RemoteDispatchObservation, Failure>) -> WorkflowHandlerOutcome {
        use ActionStepOutcome as Outcome;
        let result = match observation {
            Ok(RemoteDispatchObservation::PreparationFailed(failure)) => {
                Err(integration_pre_dispatch_failure(ActionFamily::Mcp, failure))
            }
            Ok(RemoteDispatchObservation::Committed(receipt)) => committed_result(receipt.result),
            Ok(RemoteDispatchObservation::ApprovalParked(wait)) => {
                return WorkflowHandlerOutcome::Suspended(SuspendedWorkflow { wait });
            }
            Ok(RemoteDispatchObservation::ApprovalRequired) => fail(Outcome::ApprovalRequired),
            Ok(RemoteDispatchObservation::PossibleDispatchExists) => {
                fail(Outcome::PossibleDispatchExists)
            }
            Ok(RemoteDispatchObservation::PublicationUnavailable) => {
                fail(Outcome::PublicationUnavailable)
            }
            Ok(RemoteDispatchObservation::Interrupted) => fail(Outcome::Interrupted),
            Err(
                Failure::Preparation(AppError::ProtectedAuthorityDeferred(delay))
                | Failure::Dispatch(AppError::ProtectedAuthorityDeferred(delay)),
            ) => {
                return WorkflowHandlerOutcome::AuthorityDeferred(delay);
            }
            Err(Failure::Preparation(error)) => fail(Outcome::Preparation(&error)),
            Err(Failure::Unavailable) => fail(Outcome::Unavailable),
            Err(Failure::ContractChanged) => fail(Outcome::ContractChanged),
            Err(Failure::Dispatch(error)) => {
                #[cfg(test)]
                if std::env::var_os("OPENBOT_META_W4_PEER").is_some() {
                    let category = match &error {
                        AppError::BadRequest(message) if message == "Invalid action result" => {
                            "frozen result schema"
                        }
                        AppError::BadRequest(message) if message == "Invalid MCP result" => {
                            "MCP result envelope"
                        }
                        AppError::BadRequest(message)
                            if message == "MCP effect indeterminate; do not retry" =>
                        {
                            "indeterminate transport reply"
                        }
                        AppError::BadRequest(_) => "other bounded request",
                        AppError::Conflict(_) => "action conflict",
                        AppError::Database(_) => "persistence",
                        AppError::DatabaseTimeout(_) => "persistence timeout",
                        AppError::Forbidden(_) => "authority refused",
                        AppError::Timeout(_) => "timeout",
                        AppError::ServiceUnavailable(_) => "service unavailable",
                        AppError::McpQuotaExceeded => "remote quota",
                        AppError::McpPreparationDeferred(_) => "preparation quota",
                        AppError::McpAuthentication => "remote authentication",
                        _ => "other action failure",
                    };
                    eprintln!("Owned native MCP fixture dispatch failure: {category}");
                }
                fail(Outcome::Dispatch(&error))
            }
            Err(Failure::Deferred(at)) => {
                let mut failure = action_step_failure(ActionFamily::Mcp, Outcome::Unavailable);
                failure.safety = crate::domain::workflow::RetrySafety::SafeToRetryAfter(at);
                Err(failure)
            }
        };
        result.into()
    }
}

/// A live, individually counted pending preparation. It cannot itself
/// dispatch a tool, and only the paired confirmed reservation can consume it.
pub(crate) struct PendingMcpSession(Opened);

impl PendingMcpSession {
    pub(crate) fn lease_id(&self) -> Option<uuid::Uuid> {
        self.0.review.as_ref().map(|review| review.lease)
    }
}

pub(crate) struct PendingMcpPermit {
    pub identity: ReviewSessionIdentity,
    pub lease: uuid::Uuid,
    pub expires: DateTime<Utc>,
    pub authority: Arc<dyn McpRequestAuthority>,
    pub cancel: CancellationToken,
}

struct Opened {
    session: Box<dyn McpSession>,
    endpoint: McpEndpoint,
    credential_revision: i64,
    review: Option<ReviewSession>,
}

impl Opened {
    fn check(&self, current: &McpUse, request: &ActionRequest) -> AppResult<()> {
        if current.approval_required
            || current.endpoint != self.endpoint
            || current.credential_revision != self.credential_revision
            || requires_prepared_session(current, request)? != self.review.is_some()
        {
            return Err(AppError::Conflict(
                "MCP credential or policy changed before the call".into(),
            ));
        }
        Ok(())
    }
}

struct ReviewSession {
    identity: ReviewSessionIdentity,
    lease: uuid::Uuid,
    expires_at: DateTime<Utc>,
    budget: McpSessionBudget,
}

struct ReviewRequestAuthority<P> {
    persistence: P,
    request: ActionRequest,
    fence: WorkflowFence,
    identity: ReviewSessionIdentity,
    lease: uuid::Uuid,
    credential_revision: i64,
}

#[async_trait]
impl<P: McpActionUse> McpRequestAuthority for ReviewRequestAuthority<P> {
    async fn check(&self) -> McpPreparationResult<()> {
        let current = self
            .persistence
            .mcp_use(&self.request)
            .await
            .map_err(|_| McpPreparationFailure::Denied)?;
        if current.approval_required
            || current.endpoint != self.identity.endpoint
            || current.credential_revision != self.credential_revision
            || !matches!(&current.authentication, PreparedAuthentication::ConnectionOwned(Some(token))
                if ReviewSessionIdentity::for_bearer(current.endpoint.clone(), token).credential
                    == self.identity.credential)
        {
            return Err(McpPreparationFailure::Changed);
        }
        if !self
            .persistence
            .review_session_live(self.fence, &self.identity, self.lease)
            .await
            .map_err(|_| McpPreparationFailure::Unavailable)?
        {
            return Err(McpPreparationFailure::Deadline);
        }
        Ok(())
    }
}

/// Native calls share admission across roots, children and aliases of the same bearer.
/// The current reviewed endpoint and tool policy determine membership, not the sample name.
fn native_effect(endpoint: &McpEndpoint, request: &ActionRequest) -> Option<ActionEffect> {
    use ActionEffect::{Read, Write};
    let url = url::Url::parse(endpoint.as_str()).ok()?;
    match (url.path(), request.operation_key.as_str()) {
        (
            "/mcp/marketing",
            "get_account_status"
            | "get_idea"
            | "get_idea_verdict_evidence"
            | "get_idea_verdict_receipt"
            | "get_lineage_receipt"
            | "get_performance"
            | "get_proposal"
            | "get_publication_attempt"
            | "get_publication_scope"
            | "get_review_evidence"
            | "get_variant"
            | "list_ideas"
            | "list_meta_objects"
            | "list_ready_variants"
            | "rank_idea_profit",
        )
        | ("/mcp/shop", "confirm_ranked_product" | "get_product" | "get_shop" | "rank_products") => {
            Some(Read)
        }
        (
            "/mcp/marketing",
            "create_idea"
            | "propose_batch"
            | "propose_publish_variant"
            | "reserve_variant_plan"
            | "update_idea",
        ) => Some(Write),
        ("/mcp/marketing", "create_variant") if request.arguments["plan"].is_object() => {
            Some(Write)
        }
        _ => None,
    }
}

fn requires_prepared_session(usage: &McpUse, request: &ActionRequest) -> AppResult<bool> {
    let Some(effect) = native_effect(&usage.endpoint, request) else {
        return Ok(request.context.meta_review.is_some() || usage.financial.is_some());
    };
    if request.contract.contract.name != request.operation_key
        || request.contract.policy.effect != effect
    {
        return Err(AppError::Conflict(
            "Native MCP operation policy changed".into(),
        ));
    }
    if !matches!(
        &usage.authentication,
        PreparedAuthentication::ConnectionOwned(Some(_))
    ) {
        return Err(AppError::McpAuthentication);
    }
    Ok(true)
}

/// The provider for exactly one dispatch. A session opened before reservation is moved into
/// the single `tools/call`; dropping this value (cancellation, lease loss) drops the session,
/// whose supervised worker sends protocol cancellation and closes it.
struct McpCall<P> {
    persistence: P,
    client: Arc<dyn McpClient>,
    opened: Mutex<Option<Opened>>,
    fence: WorkflowFence,
    cancel: CancellationToken,
}
impl<P: McpActionUse + Clone + 'static> McpCall<P> {
    async fn open(
        &self,
        request: &ActionRequest,
        fence: WorkflowFence,
        cancel: &CancellationToken,
    ) -> Result<(), Failure> {
        let usage = self
            .persistence
            .mcp_use(request)
            .await
            .map_err(Failure::Preparation)?;
        if usage.approval_required {
            // Reservation reports protection without contacting the server.
            return Ok(());
        }
        let opened = if requires_prepared_session(&usage, request).map_err(Failure::Preparation)? {
            self.open_review(usage, request, fence, cancel).await?
        } else {
            connect_checked(&*self.client, usage, request).await?
        };
        *self.opened.lock().map_err(|_| Failure::Unavailable)? = Some(opened);
        Ok(())
    }

    async fn open_review(
        &self,
        usage: McpUse,
        request: &ActionRequest,
        fence: WorkflowFence,
        cancel: &CancellationToken,
    ) -> Result<Opened, Failure> {
        let token = usage
            .authentication
            .into_owned()
            .map_err(Failure::Preparation)?
            .ok_or(Failure::Preparation(AppError::McpAuthentication))?;
        let identity = ReviewSessionIdentity::for_bearer(usage.endpoint.clone(), &token);
        let (lease, expires) = match self
            .persistence
            .reserve_review_session(fence, &identity)
            .await
            .map_err(Failure::Preparation)?
        {
            ReviewSessionAdmission::Granted { id, expires } => (id, expires),
            ReviewSessionAdmission::Deferred(at) => return Err(Failure::Deferred(at)),
        };
        let authority = Arc::new(ReviewRequestAuthority {
            persistence: self.persistence.clone(),
            request: request.clone(),
            fence,
            identity: identity.clone(),
            lease,
            credential_revision: usage.credential_revision,
        });
        open_counted_review(
            &self.persistence,
            &*self.client,
            usage.endpoint,
            usage.credential_revision,
            token,
            request,
            PendingMcpPermit {
                identity,
                lease,
                expires,
                authority,
                cancel: cancel.child_token(),
            },
        )
        .await
    }

    async fn lookup_variant_lineage(
        &self,
        original: &ActionRequest,
        provider_key: &str,
    ) -> AppResult<Value> {
        use crate::application::workflow::meta_lineage;
        let lookup = self.persistence.variant_lineage_lookup(original).await?;
        let usage = self.persistence.mcp_use(&lookup).await?;
        if usage.approval_required
            || native_effect(&usage.endpoint, &lookup) != Some(ActionEffect::Read)
            || !requires_prepared_session(&usage, &lookup)?
        {
            return Err(AppError::NotFound(
                "Native variant reservation receipt unavailable".into(),
            ));
        }
        let opened = self
            .open_review(usage, &lookup, self.fence, &self.cancel)
            .await
            .map_err(Failure::into_error)?;
        let result = async {
            let current = self.persistence.mcp_use(&lookup).await?;
            opened.check(&current, &lookup)?;
            let tool =
                crate::entities::mcp::McpToolName::try_from(meta_lineage::LOOKUP_PLAN.to_owned())
                    .map_err(|_| invalid())?;
            let result = if let Some(audience) = &current.financial {
                opened
                    .session
                    .call_with_financial_audience(&tool, lookup.arguments, None, audience)
                    .await?
            } else {
                opened.session.call(&tool, lookup.arguments).await?
            }
            .envelope();
            meta_lineage::verify_original(
                original.operation_key.as_str(),
                &original.arguments,
                provider_key,
                &result,
            )?;
            Ok(result)
        }
        .await;
        self.close_opened(opened).await;
        result
    }

    async fn close_opened(&self, opened: Opened) {
        close(opened.session).await;
        if let Some(review) = &opened.review {
            release_review(&self.persistence, review).await;
        }
    }
    fn take(&self) -> Option<Opened> {
        self.opened.lock().ok().and_then(|mut opened| opened.take())
    }
    async fn close_unused(&self) {
        if let Some(opened) = self.take() {
            self.close_opened(opened).await;
        }
    }
}

async fn open_counted_review(
    persistence: &impl McpActionUse,
    client: &dyn McpClient,
    endpoint: McpEndpoint,
    credential_revision: i64,
    token: secrecy::SecretString,
    request: &ActionRequest,
    permit: PendingMcpPermit,
) -> Result<Opened, Failure> {
    let PendingMcpPermit {
        identity,
        lease,
        expires,
        authority,
        cancel,
    } = permit;
    let budget = if request.operation_key.as_str()
        == crate::application::workflow::meta_lineage::RESERVE_PLAN
        && url::Url::parse(endpoint.as_str()).is_ok_and(|url| url.path() == "/mcp/marketing")
    {
        McpSessionBudget::for_variant_reservation(expires)
    } else {
        McpSessionBudget::new(expires)
    };
    let work = McpPreparation::new(expires, cancel.child_token(), authority)
        .with_session_budget(budget.clone());
    let review = ReviewSession {
        identity,
        lease,
        expires_at: expires,
        budget,
    };
    let result = client.connect_prepared(&endpoint, token, work).await;
    let session = match result {
        Ok(session) => session,
        Err(error) => {
            release_review(persistence, &review).await;
            return Err(review.budget.retry_after().map_or_else(
                || match error {
                    McpPreparationFailure::Authentication => {
                        Failure::Preparation(AppError::McpAuthentication)
                    }
                    _ => Failure::Unavailable,
                },
                Failure::Deferred,
            ));
        }
    };
    let discovered = session.discover().await;
    if discovered
        .as_ref()
        .is_ok_and(|tools| discovery_matches(&request.contract, tools))
    {
        return Ok(Opened {
            session,
            endpoint,
            credential_revision,
            review: Some(review),
        });
    }
    close(session).await;
    release_review(persistence, &review).await;
    Err(review.budget.retry_after().map_or_else(
        || match discovered {
            Ok(_) => Failure::ContractChanged,
            Err(error) => connection_failure(error),
        },
        Failure::Deferred,
    ))
}

async fn release_review(persistence: &impl McpActionUse, review: &ReviewSession) {
    if persistence
        .close_review_session(&review.identity, review.lease, review.budget.retry_after())
        .await
        .is_err()
    {
        tracing::warn!("Prepared MCP debit will expire without an early close");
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
            endpoint: usage.endpoint,
            credential_revision: usage.credential_revision,
            review: None,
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
impl<P: McpActionUse + Clone + 'static> RemoteAction for McpCall<P> {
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
        let opened = match self.take() {
            Some(opened) => opened,
            // Only an evidence-permitted re-reservation reaches this: after the marker, any
            // failure here stays an unknown effect and nothing is sent.
            None => {
                let usage = self.persistence.mcp_use(request).await?;
                if usage.approval_required || requires_prepared_session(&usage, request)? {
                    return Err(AppError::Conflict(
                        "The action has no reserved MCP session".into(),
                    ));
                }
                connect_checked(&*self.client, usage, request)
                    .await
                    .map_err(Failure::into_error)?
            }
        };
        // Immediately before tools/call: current authority, unchanged credential, no new
        // protection. Revocation or rotation since the session opened aborts unsent.
        let current = match self.persistence.mcp_use(request).await.and_then(|current| {
            opened.check(&current, request)?;
            Ok(current)
        }) {
            Ok(current) => current,
            Err(error) => {
                self.close_opened(opened).await;
                return Err(error);
            }
        };
        let financial = current.financial;
        let native_endpoint = url::Url::parse(current.endpoint.as_str())
            .is_ok_and(|endpoint| endpoint.path() == "/mcp/marketing");
        let name = crate::entities::mcp::McpToolName::try_from(
            request.contract.contract.name.as_str().to_owned(),
        )
        .map_err(|_| invalid())?;
        if native_endpoint
            && name.as_str() == crate::application::workflow::meta_publication::FILE
            && invocation.publication().is_none()
        {
            self.close_opened(opened).await;
            return Err(invalid());
        }
        let key = invocation
            .provider_key()
            .map(ProviderIdempotencyKey::as_str);
        let result = if let Some(attempt) = invocation.publication() {
            opened
                .session
                .call_managed_publication(
                    &name,
                    request.arguments.clone(),
                    key.ok_or_else(invalid)?,
                    financial.as_ref(),
                    attempt,
                )
                .await
        } else if let Some(audience) = &financial {
            opened
                .session
                .call_with_financial_audience(&name, request.arguments.clone(), key, audience)
                .await
        } else {
            opened
                .session
                .call_keyed(&name, request.arguments.clone(), key)
                .await
        };
        self.close_opened(opened).await;
        use crate::application::workflow::meta_lineage;
        if !native_endpoint || !meta_lineage::supports(name.as_str(), &request.arguments) {
            return Ok(result?.envelope());
        }
        let provider_key = key.ok_or_else(invalid)?;
        if let Ok(result) = result {
            let observed = result.envelope();
            if meta_lineage::observed_write(
                name.as_str(),
                &request.arguments,
                provider_key,
                &observed,
            ) {
                return Ok(observed);
            }
        }
        // This is a new bounded read under the original workflow's reviewed
        // connection. An uncertain reservation is never sent a second time.
        Box::pin(self.lookup_variant_lineage(request, provider_key)).await
    }
}

pub(crate) fn committed_result(result: serde_json::Value) -> WorkflowHandlerResult {
    use ActionStepOutcome as Outcome;
    if mcp_result_is_error(&result) {
        // The committed tool error never proves that the underlying effect was not applied.
        match SheetsFailure::from_receipt(&result) {
            Some(SheetsFailure::InteractionRequired) => fail(Outcome::InteractionRequired),
            Some(SheetsFailure::QuotaExceeded) => fail(Outcome::QuotaExceeded),
            Some(SheetsFailure::ReadUnavailable) => fail(Outcome::ReadUnavailable),
            Some(SheetsFailure::InvalidResult) => fail(Outcome::InvalidResult),
            None => fail(Outcome::ToolError),
        }
    } else {
        crate::services::mcp_client::observation::omit_binary_content(result)
            .map_err(|_| action_step_failure(ActionFamily::Mcp, Outcome::ContractChanged))
    }
}

fn fail(outcome: ActionStepOutcome<'_>) -> WorkflowHandlerResult {
    Err(action_step_failure(ActionFamily::Mcp, outcome))
}

#[cfg(test)]
#[path = "mcp_settlement_observation.rs"]
pub(crate) mod fixture_settlement;
