//! `propose_learning` (`plan/.archive/feedback-learning/02-capturing-feedback.md` Batch C):
//! built-in agent tool that records a `suggestion` feedback signal for a desk with
//! learning enabled, without altering the agent's current instructions.
use crate::app_error::{AppError, AppResult};
use crate::application::{
    agent::{ActionEffect, ActionRecovery, AgentToolOrigin, ApprovedActionPolicy, ToolCallOrigin},
    learning::limits,
    workflow::{
        actions::ModelToolCallId,
        agent::{AgentToolObservation, AgentToolTarget, PreparedTool},
        lease::WorkflowFence,
        publication::{ResolvedAgent, ToolKind, ToolSnapshot},
        registry::ToolContract,
    },
};
use crate::domain::{
    entities::learning::LearningSignalScopeHint,
    workflow::{CompanyId, TypeName},
};
use crate::services::harness::runs::{
    InvocationId, InvocationState, RunCheckpoint, SavedInvocation,
};
use serde_json::{Value, json};

pub const PROPOSE_LEARNING: &str = "propose_learning";
pub const LEARNING_NOT_ENABLED: &str = "learning.not_enabled";
pub const LEARNING_SUGGESTION_LIMIT: &str = "learning.suggestion_limit";
pub const LEARNING_QUEUE_FULL: &str = "learning.queue_full";
pub const LEARNING_INVALID_INPUT: &str = "learning.invalid_input";

pub const DESCRIPTION: &str = "Suggest a lasting practice when a company member corrects you or says how work should be done from now on. A person or the company's policy decides; this never changes your current instructions.";

pub fn is_builtin_propose_learning_tool(name: &str) -> bool {
    name == PROPOSE_LEARNING
}

fn invalid() -> AppError {
    AppError::Internal("Invalid propose_learning contract".into())
}

fn missing() -> AppError {
    AppError::NotFound("Learning tool invocation".into())
}

pub fn propose_learning_schemas() -> (Value, Value) {
    let input = json!({
        "type": "object",
        "properties": {
            "text": {
                "type": "string",
                "minLength": 1,
                "maxLength": limits::MAX_LEARNING_TEXT_BYTES
            },
            "scope": {
                "type": "string",
                "enum": ["desk", "department", "step"]
            },
            "reason": {
                "type": "string",
                "minLength": 1,
                "maxLength": limits::MAX_SUGGESTION_REASON_CHARS
            }
        },
        "required": ["text", "scope", "reason"],
        "additionalProperties": false
    });
    let output = json!({
        "type": "object",
        "properties": {
            "status": {"type": "string", "enum": ["queued"]},
            "signal": {"type": "string"},
            "error": {
                "type": "object",
                "properties": {
                    "code": {"type": "string"},
                    "message": {"type": "string"}
                },
                "required": ["code", "message"],
                "additionalProperties": false
            }
        },
        "additionalProperties": false
    });
    (input, output)
}

pub fn builtin_propose_learning_snapshot(company: CompanyId) -> AppResult<ToolSnapshot> {
    let name = TypeName::parse(PROPOSE_LEARNING).map_err(|_| invalid())?;
    let (input_schema, output_schema) = propose_learning_schemas();
    Ok(ToolSnapshot {
        company_id: company,
        workflow: None,
        contract: ToolContract {
            name: name.clone(),
            connection: None,
            input_schema,
            output_schema,
        },
        policy: ApprovedActionPolicy {
            capability: name,
            policy_revision: 1,
            effect: ActionEffect::Write,
            recovery: ActionRecovery::Reconcile,
        },
    })
}

/// Whether a snapshot is exactly the trusted `propose_learning` built-in.
pub fn is_trusted_propose_learning_snapshot(snapshot: &ToolSnapshot) -> AppResult<bool> {
    if snapshot.kind() != ToolKind::Learning {
        return Ok(false);
    }
    let trusted = builtin_propose_learning_snapshot(snapshot.company_id)?;
    Ok(serde_json::to_value(snapshot).map_err(|_| invalid())?
        == serde_json::to_value(trusted).map_err(|_| invalid())?)
}

/// Validated `propose_learning` arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSuggestion {
    pub text: String,
    pub scope: LearningSignalScopeHint,
    pub reason: String,
}

pub fn parse_suggestion_arguments(arguments: &Value) -> Result<ParsedSuggestion, String> {
    let Some(map) = arguments.as_object() else {
        return Err("propose_learning expects an object with text, scope, and reason".into());
    };
    for key in map.keys() {
        if !matches!(key.as_str(), "text" | "scope" | "reason") {
            return Err(format!("Unexpected argument '{key}'"));
        }
    }
    let text = map
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .ok_or_else(|| "text must be a non-empty string".to_owned())?;
    if text.is_empty() || text.len() > limits::MAX_LEARNING_TEXT_BYTES {
        return Err(format!(
            "text must be between 1 and {} UTF-8 bytes",
            limits::MAX_LEARNING_TEXT_BYTES
        ));
    }
    let scope = map
        .get("scope")
        .and_then(Value::as_str)
        .and_then(LearningSignalScopeHint::parse)
        .ok_or_else(|| "scope must be one of desk, department, or step".to_owned())?;
    let reason = map
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .ok_or_else(|| "reason must be a non-empty string".to_owned())?;
    let reason_chars = reason.chars().count();
    if reason_chars == 0 || reason_chars > limits::MAX_SUGGESTION_REASON_CHARS {
        return Err(format!(
            "reason must be between 1 and {} characters",
            limits::MAX_SUGGESTION_REASON_CHARS
        ));
    }
    Ok(ParsedSuggestion {
        text: text.to_owned(),
        scope,
        reason: reason.to_owned(),
    })
}

/// One `propose_learning` call by an agent.
#[derive(Debug, Clone)]
pub struct ProposeLearningToolCall {
    pub origin: AgentToolOrigin,
    pub call: ModelToolCallId,
    pub arguments: Value,
}

impl ProposeLearningToolCall {
    pub fn invocation(&self) -> AppResult<InvocationId> {
        self.call
            .as_str()
            .parse()
            .map(InvocationId)
            .map_err(|_| AppError::BadRequest("Invalid learning tool call".into()))
    }
}

/// Verify that the saved harness invocation matches the frozen `propose_learning` binding.
pub fn require_propose_learning_invocation<'a>(
    fence: WorkflowFence,
    selection: &ResolvedAgent,
    tools: &[PreparedTool],
    checkpoint: &'a RunCheckpoint,
    call: &ProposeLearningToolCall,
) -> AppResult<&'a SavedInvocation> {
    if selection.company_id() != fence.scope.company
        || checkpoint.identity.company_id != fence.scope.company.as_uuid()
        || checkpoint.identity.task_id != fence.scope.job.0
        || checkpoint.identity.agent_id != selection.agent().agent_id.as_uuid()
    {
        return Err(missing());
    }
    let id = call.invocation()?;
    let saved = checkpoint
        .invocations
        .iter()
        .find(|item| item.call.invocation_id == id && item.call.arguments == call.arguments)
        .ok_or_else(missing)?;
    let matching: Vec<_> = tools
        .iter()
        .filter(|tool| tool.declared.as_str() == saved.call.tool_id.as_str())
        .collect();
    let [tool] = matching.as_slice() else {
        return Err(missing());
    };
    let Some(tool_origin) = tool.origin else {
        return Err(missing());
    };
    if ToolCallOrigin::Agent(call.origin) != ToolCallOrigin::Agent(tool_origin)
        || tool.target != AgentToolTarget::ProposeLearning
        || tool.name.as_str() != PROPOSE_LEARNING
        || tool.input_schema != propose_learning_schemas().0
    {
        return Err(missing());
    }
    let snapshot = selection
        .tools()
        .iter()
        .find(|entry| entry.binding.id == tool_origin.binding)
        .ok_or_else(missing)?;
    let expected =
        crate::application::workflow::agent_contract::AgentSelectionIdentity::from_selection(
            selection,
        )
        .tool_origin(snapshot.binding.id);
    if tool_origin != expected
        || !matches!(
            snapshot.binding.source,
            crate::entities::agent_capability::AgentBindingSource::Builtin {
                tool: crate::entities::agent_capability::AgentBuiltinTool::ProposeLearning
            }
        )
    {
        return Err(missing());
    }
    let contract = crate::application::workflow::agent_contract::agent_action_snapshot(
        selection.company_id(),
        snapshot,
    )?;
    if !is_trusted_propose_learning_snapshot(&contract)? {
        return Err(missing());
    }
    match saved.state {
        InvocationState::Completed if saved.result.is_some() => Ok(saved),
        InvocationState::Prepared | InvocationState::Ready | InvocationState::Indeterminate
            if checkpoint
                .pending_call()
                .is_some_and(|pending| pending.invocation_id == id) =>
        {
            Ok(saved)
        }
        _ => Err(missing()),
    }
}

/// Records a `suggestion` signal and commits its receipt into the canonical harness checkpoint.
#[async_trait::async_trait]
pub trait ProposeLearningDispatch: Send + Sync {
    async fn propose_learning(
        &self,
        fence: WorkflowFence,
        call: ProposeLearningToolCall,
    ) -> AppResult<AgentToolObservation>;
}
