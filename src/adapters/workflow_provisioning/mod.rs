//! Production composition of the built-in provisioning tools (p08 D2.2a): the shared
//! ActionService over the local SQL dispatch, with the provisioning authority and the
//! provisioning effects as its first production `SqlLocalAction`.
use crate::{
    adapters::persistence::{
        PostgresPersistence,
        workflow::{
            action_dispatch::PostgresActionDispatch,
            provisioning::{
                PostgresBlueprintProposals, ProvisioningActionAuthority, ProvisioningDeployment,
                ProvisioningEffects,
            },
        },
    },
    app_error::AppResult,
    application::workflow::{
        agent::AgentToolObservation,
        lease::{LeasePolicy, WorkflowFence},
        provisioning::{ProvisioningActions, ProvisioningToolCall},
    },
};

pub struct ProvisioningRuntime {
    inner: ProvisioningActions<
        PostgresPersistence,
        PostgresActionDispatch<ProvisioningActionAuthority, ProvisioningEffects>,
    >,
}
impl ProvisioningRuntime {
    /// `notices` lets `apply_blueprint` park for its reviewers (p05 D1.1); without them it
    /// ends as `provisioning.approval_unavailable`.
    pub fn new(
        persistence: PostgresPersistence,
        deployment: ProvisioningDeployment,
        lease: LeasePolicy,
        notices: Option<crate::application::workflow::decisions::DecisionNotices>,
    ) -> Self {
        let effects = ProvisioningEffects::new(deployment.clone(), persistence.pool().clone());
        let mut dispatch =
            PostgresActionDispatch::new(persistence.clone(), ProvisioningActionAuthority, effects);
        if let Some(notices) = notices {
            dispatch = dispatch.with_decision_notices(notices);
        }
        let proposals = std::sync::Arc::new(PostgresBlueprintProposals::new(
            persistence.clone(),
            deployment,
        ));
        Self {
            inner: ProvisioningActions::new(persistence, dispatch, lease, proposals),
        }
    }
    /// Direct tool entry: a committed receipt (the result or a typed refusal) or an error that
    /// left no marker.
    pub async fn call_tool(
        &self,
        fence: WorkflowFence,
        call: ProvisioningToolCall,
    ) -> AppResult<AgentToolObservation> {
        Box::pin(self.inner.call_tool(fence, call)).await
    }
}
