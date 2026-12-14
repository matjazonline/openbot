//! Built-in provisioning tools (p08 D2): `list_company_agents` and `create_agent`, the
//! agent tools through which the Agent Builder reads the company's agents and creates an agent
//! with a team channel bound to a reply-mode workflow.
//!
//! A call is a marker-first local action (§04.10): the effect, its marker and its receipt commit
//! in one transaction, and a refusal commits a typed-error receipt with no effect. Only
//! `apply_blueprint` requires approval (plan 10 p05 D1.1); the others never park.
use crate::app_error::{AppError, AppResult};
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::workflow::actions::*;
use crate::application::workflow::agent::AgentToolObservation;
use crate::application::workflow::compiler::{Schema, SourceSpan};
use crate::application::workflow::lease::{LeasePolicy, WorkflowFence};
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::templates::{AgentWorkflow, CustomStep, MAX_CUSTOM_STEPS};
use crate::application::workflow::tools::tool_error;
use crate::domain::workflow::{CompanyId, TypeName};
use crate::entities::department::DepartmentRole;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

pub const LIST_COMPANY_AGENTS: &str = "list_company_agents";
pub const CREATE_AGENT: &str = "create_agent";
pub const CREATE_DESK_FOR_AGENT: &str = "create_desk_for_agent";
#[path = "provisioning_blueprint.rs"]
pub mod blueprint;
#[path = "provisioning_blueprint_review.rs"]
pub mod blueprint_review;
pub use blueprint::{APPLY_BLUEPRINT, PLAN_BLUEPRINT, READ_UNIT_BLUEPRINT};
/// The `ActionTarget::Local` resource kind of a provisioning call; its resource is the company.
pub const PROVISIONING: &str = "provisioning";

pub const PROVISIONING_FORBIDDEN: &str = "workflow.provisioning_forbidden";
pub const PROVISIONING_CONFLICT: &str = "workflow.provisioning_conflict";
pub const PROVISIONING_INVALID: &str = "workflow.invalid_input";

/// The step types the Agent Builder may add to a new agent's workflow: model-only or pure steps,
/// which need no connection, parameter or outbound destination, and the terminal response steps.
/// The compiler still refuses a response step outside a response owner (AWC-P04 D2a). Any other
/// step is added in the workflow editor.
pub const BUILDER_STEP_TYPES: [&str; 7] = [
    "ai.classify",
    "decision.agent",
    "decision.rule",
    "data.map",
    "channel.no_reply",
    "channel.deny",
    "channel.hand_off",
];

/// The most agents `list_company_agents` returns, by slug.
pub const MAX_LISTED_AGENTS: usize = 200;
/// The most `{provider, model}` pairs `list_company_agents` returns.
pub const MAX_LISTED_MODELS: usize = 256;
/// A listed agent's name and description are cut to these many characters.
pub const MAX_LISTED_NAME_CHARS: usize = 120;
pub const MAX_LISTED_DESCRIPTION_CHARS: usize = 300;
/// The most departments one listed agent names, by slug.
pub const MAX_LISTED_DEPARTMENTS: usize = 16;
/// The serialized listing stays within this many bytes, under the 64 KiB a receipt may hold
/// (F050): models first, then agents by slug, until the next entry would not fit.
pub const MAX_LISTING_BYTES: usize = 48 * 1024;
const MAX_REFUSAL_MESSAGE: usize = 2000;

/// What the model is told `list_company_agents` returns (01DEP-P03-D10).
pub const LIST_COMPANY_AGENTS_DESCRIPTION: &str = "List the company's agents and the models a new agent may use. Each agent names the departments it belongs to, with the roles it holds there: a department's members are the agents that list it. Pass department (a slug) to list only its members and role holders. An agent's address names its direct principal inbox; shared desks are created separately.";

/// What the model is told `read_unit_blueprint` does (agent-builder-debugging p01).
pub const READ_UNIT_BLUEPRINT_DESCRIPTION: &str = "Read a unit within or below this run's unit as a blueprint document, together with what is available to it (models, skills, connections, templates, procedures, roles and capabilities). If the response returns too_large, read the named child units one at a time.";

/// What the model is told `plan_blueprint` expects, including the compact document outline and a
/// valid example formatted from `application::blueprint::model_format` (agent-builder-debugging p01).
pub static PLAN_BLUEPRINT_DESCRIPTION: std::sync::LazyLock<String> = std::sync::LazyLock::new(
    crate::application::blueprint::model_format::plan_blueprint_description,
);

/// What the model is told `apply_blueprint` does (agent-builder-debugging p01).
pub const APPLY_BLUEPRINT_DESCRIPTION: &str = "Propose applying a blueprint document and its exact plan_digest from plan_blueprint to a target unit within or below this run's unit. Parks for a person to approve that exact plan and applies it as that person.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvisioningKind {
    ListAgents,
    CreateAgent,
    CreateDeskForAgent,
    ReadUnitBlueprint,
    PlanBlueprint,
    ApplyBlueprint,
}
impl ProvisioningKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            LIST_COMPANY_AGENTS => Some(Self::ListAgents),
            CREATE_AGENT => Some(Self::CreateAgent),
            CREATE_DESK_FOR_AGENT => Some(Self::CreateDeskForAgent),
            READ_UNIT_BLUEPRINT => Some(Self::ReadUnitBlueprint),
            PLAN_BLUEPRINT => Some(Self::PlanBlueprint),
            APPLY_BLUEPRINT => Some(Self::ApplyBlueprint),
            _ => None,
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            Self::ListAgents => LIST_COMPANY_AGENTS,
            Self::CreateAgent => CREATE_AGENT,
            Self::CreateDeskForAgent => CREATE_DESK_FOR_AGENT,
            Self::ReadUnitBlueprint => READ_UNIT_BLUEPRINT,
            Self::PlanBlueprint => PLAN_BLUEPRINT,
            Self::ApplyBlueprint => APPLY_BLUEPRINT,
        }
    }
    const fn effect(self) -> ActionEffect {
        match self {
            Self::ListAgents | Self::ReadUnitBlueprint | Self::PlanBlueprint => ActionEffect::Read,
            Self::CreateAgent | Self::CreateDeskForAgent | Self::ApplyBlueprint => {
                ActionEffect::Write
            }
        }
    }
    /// Whether a person must approve every call (D1.1): the trusted side says so, at
    /// registration and in the current authority, so no stored binding can lower it.
    pub const fn requires_approval(self) -> bool {
        matches!(self, Self::ApplyBlueprint)
    }
    /// The three blueprint tools, which answer on a unit at or below the run's (D1.2).
    pub const fn is_blueprint(self) -> bool {
        matches!(
            self,
            Self::ReadUnitBlueprint | Self::PlanBlueprint | Self::ApplyBlueprint
        )
    }
}

/// Names the workflow catalogue reserves for the built-in provisioning tools.
pub fn is_builtin_provisioning_tool(name: &str) -> bool {
    ProvisioningKind::parse(name).is_some()
}

/// Every built-in tool name: no company HTTP operation, workflow tool or `tool.call` literal may
/// use one (p08 D2.1).
pub fn is_reserved_tool_name(name: &str) -> bool {
    crate::application::workflow::message::is_builtin_message_tool(name)
        || is_builtin_provisioning_tool(name)
        || crate::application::workflow::knowledge::is_builtin_knowledge_tool(name)
        || crate::application::workflow::memory_tools::is_builtin_memory_tool(name)
        || crate::application::workflow::channel_call::is_builtin_channel_call_tool(name)
        || crate::application::workflow::goal_status::is_builtin_goal_status_tool(name)
        || crate::application::workflow::run_diagnostics::is_builtin_run_diagnostics_tool(name)
        || crate::application::workflow::escalation::tools::EscalationTool::parse(name).is_some()
        || name == crate::application::local_agents::workflow::KIND
}

/// The fixed argument and result contracts. Each result is the success shape or the typed error
/// `tools::tool_error` returns, so a committed refusal is a valid receipt.
#[path = "provisioning_schemas.rs"]
mod schemas;
pub use schemas::provisioning_tool_schemas;

/// The trusted built-in snapshot for one provisioning kind: fixed schemas, no connection slot and
/// reconcile recovery. Whether it requires approval is the kind's (`requires_approval`), which
/// registration and the current authority apply. Publication and dispatch verify snapshots
/// against this, never against a registration.
pub fn builtin_provisioning_snapshot(
    company: CompanyId,
    kind: ProvisioningKind,
) -> AppResult<ToolSnapshot> {
    let (input_schema, output_schema) = provisioning_tool_schemas(kind);
    let name = TypeName::parse(kind.name()).map_err(|_| invalid())?;
    Ok(ToolSnapshot {
        workflow: None,
        company_id: company,
        contract: ToolContract {
            name: name.clone(),
            connection: None,
            input_schema,
            output_schema,
        },
        policy: ApprovedActionPolicy {
            capability: name,
            policy_revision: 1,
            effect: kind.effect(),
            recovery: ActionRecovery::Reconcile,
        },
    })
}

/// Whether a bundle snapshot is exactly the trusted built-in for its name.
pub fn is_trusted_provisioning_snapshot(snapshot: &ToolSnapshot) -> AppResult<bool> {
    if snapshot.kind() != crate::application::workflow::publication::ToolKind::Provisioning {
        return Ok(false);
    }
    let Some(kind) = ProvisioningKind::parse(snapshot.contract.name.as_str()) else {
        return Ok(false);
    };
    let trusted = builtin_provisioning_snapshot(snapshot.company_id, kind)?;
    Ok(serde_json::to_value(snapshot).map_err(|_| invalid())?
        == serde_json::to_value(&trusted).map_err(|_| invalid())?)
}

/// How the created channel's runs answer: the shipped template behind each mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyMode {
    /// `agent.run` → `message.reply`.
    Autonomous,
    /// `agent.run` → `decision.human` → `message.reply`; the requester reviews.
    Reviewed,
}
impl ReplyMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Autonomous => "autonomous",
            Self::Reviewed => "reviewed",
        }
    }
    /// The agent workflow behind this mode, before any custom step.
    pub fn agent_workflow(self) -> AgentWorkflow {
        match self {
            Self::Autonomous => AgentWorkflow::base(),
            Self::Reviewed => AgentWorkflow::base().reviewed(),
        }
    }
}

/// `create_agent` arguments, already valid against the input schema.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateAgent {
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub description: Option<String>,
    pub system_prompt: String,
    pub provider: String,
    pub model: String,
    /// The slug of the department the agent joins (plan 01-departments 03C item 0).
    #[serde(default)]
    pub department: Option<String>,
    /// A role it holds there; the schema allows only `lead`.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
}
impl CreateAgent {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        serde_json::from_value(arguments.clone()).map_err(|_| invalid())
    }
}

/// An explicitly named shared intake desk for an existing agent.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDeskForAgent {
    pub agent_slug: String,
    pub channel_slug: String,
    pub channel_name: String,
    pub reply_mode: ReplyMode,
    #[serde(default)]
    pub steps: Vec<CustomStep>,
}
impl CreateDeskForAgent {
    pub fn parse(arguments: &Value) -> AppResult<Self> {
        serde_json::from_value(arguments.clone()).map_err(|_| invalid())
    }
}

/// A deterministic refusal (D2.2a, F046). Built only at the named checks: the requester's
/// authority, the slug pre-checks and unique violations matched by constraint name, the pure
/// validators and the compile/publication diagnostics. Never inferred from an error variant,
/// which also carries transient failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvisioningRefusal {
    Forbidden,
    Conflict(String),
    Invalid(String),
}
impl ProvisioningRefusal {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => PROVISIONING_FORBIDDEN,
            Self::Conflict(_) => PROVISIONING_CONFLICT,
            Self::Invalid(_) => PROVISIONING_INVALID,
        }
    }
    pub fn message(&self) -> String {
        let message = match self {
            Self::Forbidden => {
                "Only a company owner or admin, writing in the app, may use this tool".into()
            }
            Self::Conflict(message) | Self::Invalid(message) => message.clone(),
        };
        message.chars().take(MAX_REFUSAL_MESSAGE).collect()
    }
    /// The committed result a refused call returns to the model.
    pub fn tool_error(&self) -> Value {
        tool_error(self.code(), &self.message())
    }
}

/// Either a provisioning outcome or the refusal to commit in its place.
pub type Provisioned<T> = Result<T, ProvisioningRefusal>;

/// "Create assistant channel" (p08 D2.4): an existing company agent answers a new team channel
/// on the chosen reply mode. The caller is the requester.
#[derive(Debug, Clone)]
pub struct AssistantChannelRequest {
    pub agent_slug: String,
    pub channel_slug: String,
    pub channel_name: String,
    pub reply_mode: ReplyMode,
    /// The client's idempotency key: a retry replays the stored result; the same key with a
    /// different request (or caller) conflicts.
    pub command_key: String,
}

/// The most bytes of an assistant-channel command key.
pub const MAX_COMMAND_KEY_BYTES: usize = 128;

#[async_trait]
pub trait AssistantChannels: Send + Sync {
    /// Owner/admin only (`NotFound` otherwise). `Ok(Err(refusal))` wrote nothing; a key reused
    /// for a different request is `Conflict`.
    async fn create_assistant_channel(
        &self,
        company: CompanyId,
        caller: crate::application::workflow::WorkflowActor,
        request: AssistantChannelRequest,
    ) -> AppResult<Provisioned<Value>>;

    /// The stored result of a command key, which a replay would return. `None` when nothing was
    /// committed under it or the caller is not the company's owner or an admin; it takes no lock.
    async fn assistant_channel_result(
        &self,
        company: CompanyId,
        caller: crate::application::workflow::WorkflowActor,
        command_key: &str,
    ) -> AppResult<Option<Value>>;
}

/// One saved model call of a provisioning tool.
#[derive(Debug, Clone)]
pub struct ProvisioningToolCall {
    pub origin: crate::application::agent::ToolCallOrigin,
    pub kind: ProvisioningKind,
    pub arguments: Value,
    pub call: ModelToolCallId,
}

/// The frozen action request for one call; the trusted built-in must be in the run's bundle.
#[async_trait]
pub trait ProvisioningPreparation: Send + Sync {
    async fn provisioning_tool_request(
        &self,
        scope: ActionScope,
        call: &ProvisioningToolCall,
    ) -> AppResult<ActionRequest>;
}

/// The direct-tool entry: freeze the call, then dispatch it as a local action.
pub struct ProvisioningActions<P, D> {
    persistence: P,
    dispatch: ActionService<D>,
    lease: LeasePolicy,
    /// The check before an `apply_blueprint` proposal may ask a person (D1.8).
    proposals: std::sync::Arc<dyn blueprint::BlueprintProposals>,
}
impl<P, D> ProvisioningActions<P, D> {
    pub fn new(
        persistence: P,
        dispatch: D,
        lease: LeasePolicy,
        proposals: std::sync::Arc<dyn blueprint::BlueprintProposals>,
    ) -> Self {
        Self {
            persistence,
            dispatch: ActionService::new(dispatch),
            lease,
            proposals,
        }
    }
}
impl<P: ProvisioningPreparation + ActionIntents + Clone, D: ActionDispatch>
    ProvisioningActions<P, D>
{
    pub async fn call_tool(
        &self,
        fence: WorkflowFence,
        call: ProvisioningToolCall,
    ) -> AppResult<AgentToolObservation> {
        // Arguments the contract refuses go back to the model before any marker exists.
        let (input_schema, _) = provisioning_tool_schemas(call.kind);
        let span = SourceSpan {
            start: 0,
            end: 0,
            line: 1,
            column: 1,
        };
        if let Err(diagnostic) = Schema::compile(input_schema, "/input", span)
            .and_then(|schema| schema.validate(&call.arguments, "/input", span))
        {
            return Ok(AgentToolObservation::Completed(
                ProvisioningRefusal::Invalid(diagnostic.message.to_string()).tool_error(),
            ));
        }
        let request = self
            .persistence
            .provisioning_tool_request(
                crate::application::workflow::message::tool_scope(fence),
                &call,
            )
            .await?;
        let intent = ActionService::new(self.persistence.clone())
            .prepare_tool(request.clone(), call.call)
            .await?;
        if call.kind.requires_approval()
            && let Some(refused) = self
                .proposals
                .check_proposal(&request, &intent.approval_subject())
                .await?
        {
            return Ok(AgentToolObservation::Completed(refused));
        }
        let dispatched = self
            .dispatch
            .dispatch_local(&ActionDispatchRequest {
                subject: intent.approval_subject(),
                fence,
                lease: self.lease,
            })
            .await?;
        match dispatched {
            LocalDispatchResult::Committed(receipt) => {
                Ok(AgentToolObservation::Completed(receipt.result))
            }
            LocalDispatchResult::ApprovalParked(wait) => Ok(AgentToolObservation::Parked(wait)),
            // Nothing parked and nothing was written (D1.8 r2 F6).
            LocalDispatchResult::ApprovalRequired if call.kind.requires_approval() => Ok(
                AgentToolObservation::Completed(blueprint::approval_unavailable()),
            ),
            LocalDispatchResult::ApprovalRequired => Err(AppError::Internal(
                "Only apply_blueprint requires approval".into(),
            )),
            // A local marker commits with its receipt, so this cannot follow a provisioning call.
            LocalDispatchResult::PossibleDispatchExists => Ok(AgentToolObservation::Uncertain),
        }
    }
}

fn invalid() -> AppError {
    AppError::BadRequest("Invalid provisioning tool".into())
}

#[cfg(test)]
#[path = "provisioning_tests.rs"]
mod tests;
