use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectClass {
    Pure,
    BoundedRead,
    ModelInvocation,
    AgentActions,
    DurableWrite,
    SharedAction,
    DurableSuspension,
    ChildControl,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryMode {
    Recompute,
    ReuseCommittedResult,
    LogicalIdempotencyReceiptReconciliation,
    ResumeDurableIdentity,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityRequirement {
    ContextRead,
    MemoryRead,
    MemoryWrite,
    ModelInvoke,
    AgentInvoke,
    ResourceUse,
    SharedAction,
    MessageSend,
    HumanReview,
    EventWait,
    TimerWait,
    ChildInvoke,
    WatchStateWrite,
    LearningRead,
    LearningWrite,
}
#[derive(Debug, Clone, Serialize)]
pub struct ExecutionConstraints {
    pub effect: EffectClass,
    pub recovery: RecoveryMode,
    pub capabilities: Vec<CapabilityRequirement>,
    pub may_suspend: bool,
    pub shared_action_required: bool,
    pub sequential_repeat: bool,
    pub inherited_run_budgets: bool,
    pub frozen_inputs_required: bool,
    pub runtime_deadline_required: bool,
}

pub(super) fn constraints(name: &str) -> ExecutionConstraints {
    use CapabilityRequirement::*;
    use EffectClass::*;
    let (effect, capabilities) = match name {
        kind if super::super::batch::is_pure_kind(kind) => (Pure, vec![]),
        "context.history" | "context.meeting" => (BoundedRead, vec![ContextRead]),
        "memory.load" => (BoundedRead, vec![MemoryRead]),
        "memory.save" => (DurableWrite, vec![MemoryWrite]),
        "learning.gather" => (DurableWrite, vec![LearningRead]),
        "learning.apply" => (DurableWrite, vec![LearningWrite]),
        "ai.classify" | "decision.agent" => (ModelInvocation, vec![ModelInvoke]),
        "jev.evaluate" => (ModelInvocation, vec![ModelInvoke, ResourceUse]),
        "agent.run" => (AgentActions, vec![AgentInvoke]),
        "http.request" | "mcp.call" | "local_agent.run" => (
            EffectClass::SharedAction,
            vec![ResourceUse, CapabilityRequirement::SharedAction],
        ),
        "tool.call" => (
            EffectClass::SharedAction,
            vec![CapabilityRequirement::SharedAction],
        ),
        "message.send" | "message.reply" | "message.ask" => (
            EffectClass::SharedAction,
            vec![MessageSend, CapabilityRequirement::SharedAction],
        ),
        "decision.human" => (DurableSuspension, vec![HumanReview]),
        "wait.event" => (DurableSuspension, vec![EventWait]),
        "integration.request_connect" | "integration.request_secret" => {
            (DurableSuspension, vec![MessageSend, EventWait])
        }
        "watch.skip_item" => (DurableWrite, vec![WatchStateWrite]),
        "wait.timer" => (DurableSuspension, vec![TimerWait]),
        "workflow.call" | "flow.repeat" => (ChildControl, vec![ChildInvoke]),
        _ => unreachable!("checked registration"),
    };
    let recovery = match effect {
        Pure => RecoveryMode::Recompute,
        BoundedRead | ModelInvocation => RecoveryMode::ReuseCommittedResult,
        AgentActions | DurableWrite | EffectClass::SharedAction => {
            RecoveryMode::LogicalIdempotencyReceiptReconciliation
        }
        DurableSuspension | ChildControl => RecoveryMode::ResumeDurableIdentity,
    };
    ExecutionConstraints {
        effect,
        recovery,
        capabilities,
        may_suspend: matches!(
            effect,
            DurableSuspension | ChildControl | AgentActions | EffectClass::SharedAction
        ),
        shared_action_required: matches!(effect, EffectClass::SharedAction | AgentActions),
        sequential_repeat: name == "flow.repeat",
        inherited_run_budgets: true,
        frozen_inputs_required: true,
        runtime_deadline_required: effect != Pure,
    }
}
