//! Validated successful progression. Failure recovery and parking have separate owners.
use super::{
    activation::*,
    batch::*,
    lease::{FencedWorkflowResult, LeasePolicy, WorkflowWorkerId},
    publication::PublishedBundle,
};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::workflow::{ChoiceName, ResponseDisposition, RouteSelection, TransitionTarget};
use async_trait::async_trait;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitDisposition {
    Committed,
    Replayed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommittedWorkflowStep {
    pub disposition: CommitDisposition,
    pub response_disposition: ResponseDisposition,
    pub output: Value,
    pub route: RouteSelection,
    pub target: TransitionTarget,
    pub successor: Option<ActivationRequest>,
}

pub enum ProtectedResultProgress {
    NoResult,
    Deferred,
    Finished(Option<ActivationRequest>),
}

#[async_trait]
pub trait WorkflowCompletion: Send + Sync {
    /// A protected pending result advances under its exact settled witness. A
    /// production adapter must select this before the ordinary handler claim.
    async fn advance_protected_result(
        &self,
        scope: ActivationRequest,
        worker: WorkflowWorkerId,
        policy: LeasePolicy,
    ) -> AppResult<ProtectedResultProgress>;

    /// Some returns a committed successful result or its exact replay. None means
    /// no successful result: either read-only fence/replay refusal, or durable
    /// validation/budget failure retirement (possibly requiring reconciliation).
    /// Storage failures propagate and roll back; callers must reread durable state
    /// to distinguish refusal from settled failure and must not redispatch on None.
    async fn complete_io(
        &self,
        result: FencedWorkflowResult,
    ) -> AppResult<Option<CommittedWorkflowStep>>;
}

pub fn is_io_kind(kind: &str) -> bool {
    matches!(
        kind,
        "context.history"
            | "context.meeting"
            | "memory.load"
            | "memory.save"
            | "learning.gather"
            | "learning.apply"
            | "ai.classify"
            | "jev.evaluate"
            | "agent.run"
            | "local_agent.run"
            | "decision.agent"
            | "http.request"
            | "tool.call"
            | "mcp.call"
            | "message.send"
            | "message.reply"
            | "message.ask"
            | "watch.skip_item"
    )
}

pub fn prepare_io(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
    mut output: Value,
    selected_thread: Option<&Value>,
) -> AppResult<PureCompletion> {
    let step = bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&activation.step)
        .ok_or_else(|| AppError::BadRequest("Unknown workflow step".into()))?;
    if !is_io_kind(step.step_type.as_str()) {
        return Err(AppError::Conflict(
            "Workflow step is not an I/O completion".into(),
        ));
    }
    super::gmail::check_result(bundle, activation, &output, selected_thread)?;
    if activation.step.as_str() == "propose" && super::meta_review::writes(bundle) {
        super::meta_review::annotate_receipt(&activation.inputs["arguments"], &mut output);
    }
    let route = if step.step_type.as_str() == "decision.agent" {
        RouteSelection::Choice(
            ChoiceName::parse(
                output
                    .get("choice")
                    .and_then(Value::as_str)
                    .ok_or_else(|| AppError::BadRequest("Missing workflow choice".into()))?,
            )
            .map_err(|_| AppError::BadRequest("Invalid workflow choice".into()))?,
        )
    } else {
        RouteSelection::Success
    };
    validate_completion(bundle, activation, output, route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::workflow::{publication::*, registry};
    use crate::domain::workflow::{CompanyId, ExecutionId, StepId, VersionId};
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn workflow_completion_declared_choice_and_terminal_schema() {
        let company = CompanyId::new(Uuid::new_v4());
        let mut source: Value =
            serde_json::from_str(&registry::example("decision.agent").unwrap().source).unwrap();
        source["output_schema"] = json!({"type":"object","properties":{"choice":{"const":"continue"},"data":{"type":"string"}},"required":["choice","data"]});
        let bundle = freeze(
            crate::adapters::workflow_source::decode(&source.to_string()).unwrap(),
            company,
            VersionId::new(Uuid::new_v4()),
            DependencySnapshots {
                google_tools: vec![],
                agents: vec![AgentReference {
                    agent_id: crate::entities::agent_capability::AgentId::new(Uuid::from_u128(1)),
                    company_id: company,
                    key: crate::application::agent::AgentKey::parse("reviewer").unwrap(),
                    uses: vec![AgentReferenceUse {
                        step: StepId::parse("start").unwrap(),
                        mode: AgentUseMode::ModelOnly,
                    }],
                }],
                ..Default::default()
            },
            vec![],
        )
        .unwrap();
        let activation = ActivatedExecution {
            execution: ExecutionId::new(Uuid::new_v4()),
            step: StepId::parse("start").unwrap(),
            ordinal: 1,
            inputs: json!({}),
            choice: None,
        };
        let saved = prepare_io(
            &bundle,
            &activation,
            json!({"choice":"continue","data":"accepted"}),
            None,
        )
        .unwrap();
        assert_eq!(
            saved.route,
            RouteSelection::Choice(ChoiceName::parse("continue").unwrap())
        );
        assert_eq!(saved.target, TransitionTarget::End);
        for output in [
            json!({"choice":"unknown","data":"x"}),
            json!({"choice":"continue","data":7}),
            json!({"choice":"revise","data":"x"}),
            json!({"data":"x"}),
        ] {
            assert!(prepare_io(&bundle, &activation, output, None).is_err());
        }
    }
}
