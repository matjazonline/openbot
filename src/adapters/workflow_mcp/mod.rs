//! Production composition of `mcp.call` steps and direct agent MCP tools: the shared
//! ActionService over the SQL dispatch writer with the company MCP authority, and the
//! guarded MCP client. Worker startup and agent tool exposure are wired in 06/08.
use crate::{
    adapters::{
        persistence::{
            PostgresPersistence,
            workflow::{
                action_dispatch::{PendingMcpCommit, PostgresActionDispatch},
                mcp::McpActionAuthority,
                meta_financial_start::{McpStart, PendingMcp},
            },
        },
        workflow_http::NoLocal,
    },
    app_error::{AppError, AppResult},
    application::{
        services::mcp_client::McpClient,
        workflow::{
            actions::RemoteDispatchObservation,
            activation::ActivationRequest,
            lease::{
                ClaimedWorkflow, LeasePolicy, WorkflowFence, WorkflowHandlerOutcome,
                WorkflowWorkerId,
            },
            mcp::{McpActions, McpToolCall},
            polling::WorkflowStepKind,
            worker::{PreparedIoStart, WorkflowHandler},
        },
    },
};
use async_trait::async_trait;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct McpRuntime {
    persistence: PostgresPersistence,
    lease: LeasePolicy,
    inner: McpActions<
        PostgresPersistence,
        crate::adapters::integrations::workflow_dispatch::IntegrationActionDispatch<
            McpActionAuthority,
            NoLocal,
        >,
    >,
}
impl McpRuntime {
    /// `client` is the process's shared guarded MCP client (also used by legacy agent
    /// runs), so session capacity and shutdown supervision stay in one owner.
    pub fn new(
        persistence: PostgresPersistence,
        client: Arc<dyn McpClient>,
        lease: LeasePolicy,
    ) -> Self {
        Self::with_approvals(persistence, client, lease, None)
    }
    /// `notices` enables review of an ordinary approval-required tool call.
    pub fn with_approvals(
        persistence: PostgresPersistence,
        client: Arc<dyn McpClient>,
        lease: LeasePolicy,
        notices: Option<crate::application::workflow::decisions::DecisionNotices>,
    ) -> Self {
        Self::with_integrations(
            persistence,
            client,
            lease,
            notices,
            Arc::new(crate::application::integrations::unavailable::UnavailableIntegrations),
        )
    }
    pub fn with_integrations(
        persistence: PostgresPersistence,
        client: Arc<dyn McpClient>,
        lease: LeasePolicy,
        notices: Option<crate::application::workflow::decisions::DecisionNotices>,
        gateway: Arc<dyn crate::application::integrations::ExecutionGateway>,
    ) -> Self {
        let mut dispatch =
            PostgresActionDispatch::new(persistence.clone(), McpActionAuthority, NoLocal);
        if let Some(notices) = notices {
            dispatch = dispatch.with_decision_notices(notices);
        }
        let dispatch =
            crate::adapters::integrations::workflow_dispatch::IntegrationActionDispatch::new(
                persistence.clone(),
                dispatch,
                gateway,
            );
        Self {
            persistence: persistence.clone(),
            lease,
            inner: McpActions::new(persistence, dispatch, client, lease),
        }
    }
    async fn pending_deferral(
        &self,
        start: &McpStart,
        error: AppError,
    ) -> AppResult<PreparedIoStart<'_>> {
        match error {
            AppError::McpPreparationDeferred(until) => {
                start.defer(&self.persistence, until, self.lease).await?
            }
            AppError::Forbidden(_) | AppError::McpAuthentication => {
                start
                    .defer(
                        &self.persistence,
                        chrono::Utc::now() + chrono::TimeDelta::seconds(5),
                        self.lease,
                    )
                    .await?;
            }
            other => {
                start.release(&self.persistence, false, self.lease).await?;
                return Err(other);
            }
        }
        Ok(PreparedIoStart::Deferred)
    }

    async fn protected_start(
        &self,
        start: Box<McpStart>,
        worker: WorkflowWorkerId,
        shutdown: &CancellationToken,
    ) -> AppResult<PreparedIoStart<'_>> {
        if shutdown.is_cancelled() {
            return Ok(PreparedIoStart::Deferred);
        }
        match start.admit(&self.persistence, worker, self.lease).await {
            Ok(true) => {}
            Ok(false) => return Ok(PreparedIoStart::Deferred),
            Err(error) => return self.pending_deferral(&start, error).await,
        }
        let cancel = shutdown.child_token();
        let (usage, permit, owner) = match start
            .prepare_data(&self.persistence, cancel.child_token())
            .await
        {
            Ok(data) => data,
            Err(error) => return self.pending_deferral(&start, error).await,
        };
        let session = match self
            .inner
            .prepare_pending_review(usage, start.action.request(), permit)
            .await
        {
            Ok(session) => session,
            Err(error) => {
                if owner.close().await.is_err() {
                    tracing::warn!("Pending MCP debit will expire without an early close");
                }
                return self.pending_deferral(&start, error).await;
            }
        };
        if let Err(error) = start.authorize_entry(&self.persistence).await {
            cancel.cancel();
            self.inner
                .close_pending_review(
                    session,
                    tokio::time::Instant::now() + self.lease.supervision_guard(),
                )
                .await;
            return self.pending_deferral(&start, error).await;
        }
        if cancel.is_cancelled() {
            self.inner
                .close_pending_review(
                    session,
                    tokio::time::Instant::now() + self.lease.supervision_guard(),
                )
                .await;
            start.release(&self.persistence, false, self.lease).await?;
            return Ok(PreparedIoStart::Deferred);
        }
        let writer = self.inner.dispatch_writer().native_writer();
        // Preparation runs before the claimed handler supervisor. Bound this
        // post-COMMIT coordinator separately, reserving G for paid cleanup.
        let guard = self.lease.supervision_guard();
        let owner_deadline = owner.deadline();
        let started = tokio::time::Instant::now();
        let scoped_deadline = owner_deadline.min(started + guard * 3);
        let settlement_deadline = scoped_deadline - guard;
        #[cfg(test)]
        {
            use crate::application::workflow::mcp::fixture_settlement::{Event, record};
            let (scope, ordinal, park, generation) = start.fixture_position();
            record(Event::Coordinator {
                scope,
                worker,
                ordinal,
                park,
                generation,
                started,
                owner_deadline,
                settlement_deadline,
                cleanup_deadline: scoped_deadline,
            });
        }
        let settlement = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(AppError::Conflict(
                "Workflow action.protected_pending_mcp commit outcome unknown".into(),
            )),
            result = tokio::time::timeout_at(
                settlement_deadline,
                writer.commit_pending_mcp(&start, worker, self.lease, (&owner, &session)),
            ) => result.unwrap_or_else(|_| Err(AppError::Conflict(
                "Workflow action.protected_pending_mcp commit outcome unknown".into(),
            ))),
        };
        #[cfg(test)]
        crate::application::workflow::mcp::fixture_settlement::record(
            crate::application::workflow::mcp::fixture_settlement::Event::Settled(
                tokio::time::Instant::now(),
            ),
        );
        match settlement {
            Ok(PendingMcpCommit::Reserved { claim, reservation }) => {
                if let Err(error) = owner.confirmed(claim.fence) {
                    cancel.cancel();
                    self.inner
                        .close_pending_review(session, scoped_deadline)
                        .await;
                    return Err(error);
                }
                if !matches!(
                    tokio::time::timeout_at(
                        scoped_deadline,
                        start.release(&self.persistence, true, self.lease),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    tracing::warn!("Confirmed MCP start ticket will expire without an early close");
                }
                let run = Box::pin(self.inner.dispatch_pending_review(
                    writer,
                    *reservation,
                    session,
                    cancel,
                ));
                Ok(PreparedIoStart::Ready { claim, run })
            }
            Ok(PendingMcpCommit::PublicationUnavailable) => {
                cancel.cancel();
                self.inner
                    .close_pending_review(session, scoped_deadline)
                    .await;
                if !matches!(
                    tokio::time::timeout_at(
                        scoped_deadline,
                        start.release(&self.persistence, true, self.lease),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    tracing::warn!("Stopped MCP start ticket will expire without an early close");
                }
                Ok(PreparedIoStart::Finished)
            }
            Ok(PendingMcpCommit::Deferred) => {
                cancel.cancel();
                self.inner
                    .close_pending_review(session, scoped_deadline)
                    .await;
                if !matches!(
                    tokio::time::timeout_at(
                        scoped_deadline,
                        start.defer(&self.persistence, chrono::Utc::now(), self.lease),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    tracing::warn!("Deferred MCP start ticket will expire without an early close");
                }
                Ok(PreparedIoStart::Deferred)
            }
            Err(error) => {
                cancel.cancel();
                self.inner
                    .close_pending_review(session, scoped_deadline)
                    .await;
                Err(error)
            }
        }
    }

    pub async fn call_tool(
        &self,
        fence: WorkflowFence,
        call: McpToolCall,
        cancel: &CancellationToken,
    ) -> AppResult<RemoteDispatchObservation> {
        // Bound the provider/SQL composition at the external seam.
        Box::pin(self.inner.call_tool(fence, call, cancel)).await
    }
    /// Returns the durable result or protected-action suspension.
    pub async fn run(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> crate::application::workflow::lease::WorkflowHandlerOutcome {
        Box::pin(self.inner.run(kind, claim)).await
    }
}
#[async_trait]
impl WorkflowHandler for McpRuntime {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        self.inner.supports(kind)
    }
    async fn prepare_io_start<'a>(
        &'a self,
        scope: ActivationRequest,
        kind: &WorkflowStepKind,
        worker: WorkflowWorkerId,
        shutdown: &CancellationToken,
    ) -> AppResult<PreparedIoStart<'a>> {
        if !self.supports(kind) {
            return Ok(PreparedIoStart::Ordinary);
        }
        use crate::adapters::persistence::workflow::publication_restart::{self, Restart};
        match Box::pin(publication_restart::preflight(
            &self.persistence,
            scope,
            self.lease,
        ))
        .await?
        {
            Restart::Prepare => {}
            Restart::Held => return Ok(PreparedIoStart::Deferred),
            Restart::Finished => return Ok(PreparedIoStart::Finished),
        }
        match Box::pin(McpStart::load(&self.persistence, scope)).await? {
            PendingMcp::Ordinary => Ok(PreparedIoStart::Ordinary),
            PendingMcp::Unavailable => Ok(PreparedIoStart::Deferred),
            PendingMcp::Ready(start) => {
                Box::pin(self.protected_start(start, worker, shutdown)).await
            }
        }
    }

    async fn execute(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        // Bound the external provider/SQL composition at the adapter seam.
        Box::pin(self.inner.execute(kind, claim)).await
    }
}
