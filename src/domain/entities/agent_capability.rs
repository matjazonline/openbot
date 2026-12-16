//! Agent-owned identities and concrete capability bindings. These are configuration,
//! never authorization to make an effect or to open a credential.
use super::mcp::McpToolName;
use crate::domain::workflow::{TypeName, VersionId, WorkflowId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

pub const MAX_AGENT_BINDINGS: usize = 32;
pub const MAX_AGENT_BINDING_BYTES: usize = 65_536;

macro_rules! identity {
    ($($name:ident),+ $(,)?) => {$ (
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);
        impl $name {
            pub const fn new(id: Uuid) -> Self { Self(id) }
            pub const fn as_uuid(self) -> Uuid { self.0 }
        }
    )+};
}
identity!(
    AgentId,
    AgentRevisionId,
    AgentBindingId,
    AgentSkillAssignmentId,
    DependencyManifestId
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct AgentDraftRevision(u64);
impl AgentDraftRevision {
    pub fn new(value: u64) -> Result<Self, String> {
        if value == 0 || value > i64::MAX as u64 {
            return Err("Agent draft revision is outside its positive bigint range".into());
        }
        Ok(Self(value))
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
impl TryFrom<u64> for AgentDraftRevision {
    type Error = String;
    fn try_from(value: u64) -> Result<Self, String> {
        Self::new(value)
    }
}
impl From<AgentDraftRevision> for u64 {
    fn from(value: AgentDraftRevision) -> Self {
        value.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentToolAlias(TypeName);
impl AgentToolAlias {
    pub fn parse(value: impl AsRef<str>) -> Result<Self, String> {
        TypeName::parse(value)
            .map(Self)
            .map_err(|error| error.to_string())
    }
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
    pub fn as_type_name(&self) -> &TypeName {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentBuiltinTool {
    MessageSend,
    MessageReply,
    ListCompanyAgents,
    CreateAgent,
    CreateDeskForAgent,
    SearchKnowledge,
    /// The memory service tools (phase 05 E5), offered only while memory is enabled.
    SearchMemory,
    MemoryTimeline,
    MemoryDetails,
    SaveMemory,
    ReadEscalation,
    RespondToEscalation,
    /// Ask another desk and wait for its answer (agent-workflow-call).
    ChannelCall,
    /// Read the status of the goal the run serves (Plan08 03D.4).
    GoalStatus,
    /// Read diagnostics and tool call trails for a run in this unit or below it.
    ReadRunDiagnostics,
    /// A unit's blueprint and what a document under it may reference (plan 10 05A).
    ReadUnitBlueprint,
    /// Plan a blueprint document with an agent's origin (plan 10 05A).
    PlanBlueprint,
    /// Apply a planned blueprint; always approved by a person first (plan 10 05B).
    ApplyBlueprint,
    /// Suggest a lasting practice for the desk, department, or step (`plan/.archive/feedback-learning` 02).
    ProposeLearning,
    /// Read frozen instructions of a skill listed on demand (`plan/.archive/feedback-learning` 04).
    /// Reserved and automatically injected by `PreparedAgent` when skill instructions exceed
    /// `INLINE_SKILL_BYTES`; cannot be manually bound on an agent.
    ReadSkill,
}
impl AgentBuiltinTool {
    pub const fn name(self) -> &'static str {
        match self {
            Self::MessageSend => "message.send",
            Self::MessageReply => "message.reply",
            Self::ListCompanyAgents => "list_company_agents",
            Self::CreateAgent => "create_agent",
            Self::CreateDeskForAgent => "create_desk_for_agent",
            Self::SearchKnowledge => "search_knowledge",
            Self::SearchMemory => "search_memory",
            Self::MemoryTimeline => "memory_timeline",
            Self::MemoryDetails => "memory_details",
            Self::SaveMemory => "save_memory",
            Self::ReadEscalation => "read_escalation",
            Self::RespondToEscalation => "respond_to_escalation",
            Self::ChannelCall => "channel.call",
            Self::GoalStatus => "goal.status",
            Self::ReadRunDiagnostics => "read_run_diagnostics",
            Self::ReadUnitBlueprint => "read_unit_blueprint",
            Self::PlanBlueprint => "plan_blueprint",
            Self::ApplyBlueprint => "apply_blueprint",
            Self::ProposeLearning => "propose_learning",
            Self::ReadSkill => "read_skill",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "message.send" => Some(Self::MessageSend),
            "message.reply" => Some(Self::MessageReply),
            "list_company_agents" => Some(Self::ListCompanyAgents),
            "create_agent" => Some(Self::CreateAgent),
            "create_desk_for_agent" => Some(Self::CreateDeskForAgent),
            "search_knowledge" => Some(Self::SearchKnowledge),
            "search_memory" => Some(Self::SearchMemory),
            "memory_timeline" => Some(Self::MemoryTimeline),
            "memory_details" => Some(Self::MemoryDetails),
            "save_memory" => Some(Self::SaveMemory),
            "read_escalation" => Some(Self::ReadEscalation),
            "respond_to_escalation" => Some(Self::RespondToEscalation),
            "channel.call" => Some(Self::ChannelCall),
            "goal.status" => Some(Self::GoalStatus),
            "read_run_diagnostics" => Some(Self::ReadRunDiagnostics),
            "read_unit_blueprint" => Some(Self::ReadUnitBlueprint),
            "plan_blueprint" => Some(Self::PlanBlueprint),
            "apply_blueprint" => Some(Self::ApplyBlueprint),
            "propose_learning" => Some(Self::ProposeLearning),
            "read_skill" => Some(Self::ReadSkill),
            _ => None,
        }
    }
    pub const fn is_provisioning(self) -> bool {
        matches!(
            self,
            Self::ListCompanyAgents
                | Self::CreateAgent
                | Self::CreateDeskForAgent
                | Self::ReadUnitBlueprint
                | Self::PlanBlueprint
                | Self::ApplyBlueprint
        )
    }
    /// Built-ins an agent never grants (fix-review D1.2): the provisioning tools, and
    /// `read_run_diagnostics`, which reads other runs' conversations for the person a run serves.
    /// Only a person grants them, in authoring or through a person's Blueprint.
    pub const fn is_withheld_from_agents(self) -> bool {
        self.is_provisioning() || matches!(self, Self::ReadRunDiagnostics)
    }
    pub const fn is_memory(self) -> bool {
        matches!(
            self,
            Self::SearchMemory | Self::MemoryTimeline | Self::MemoryDetails | Self::SaveMemory
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AgentBindingSource {
    Builtin {
        tool: AgentBuiltinTool,
    },
    Http {
        connection: Uuid,
        operation: TypeName,
    },
    Mcp {
        connection: Uuid,
        operation: TypeName,
        reviewed_version: Uuid,
        remote_name: McpToolName,
    },
    Workflow {
        registration: TypeName,
        workflow: WorkflowId,
        version: VersionId,
        params: Value,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentToolBinding {
    pub id: AgentBindingId,
    pub alias: AgentToolAlias,
    pub source: AgentBindingSource,
}
impl AgentToolBinding {
    pub fn builtin(tool: AgentBuiltinTool) -> Self {
        Self {
            id: AgentBindingId::new(Uuid::new_v4()),
            alias: AgentToolAlias::parse(tool.name()).expect("closed built-in alias"),
            source: AgentBindingSource::Builtin { tool },
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if matches!(
            self.source,
            AgentBindingSource::Builtin {
                tool: AgentBuiltinTool::ReadSkill
            }
        ) || self.alias.as_str() == AgentBuiltinTool::ReadSkill.name()
        {
            return Err(
                "read_skill is reserved for step-prepared skill loading and cannot be bound".into(),
            );
        }
        let reserved = self.alias.as_str().starts_with("message.")
            || AgentBuiltinTool::parse(self.alias.as_str()).is_some();
        if reserved
            && !matches!(&self.source,
            AgentBindingSource::Builtin { tool } if tool.name() == self.alias.as_str())
        {
            return Err("Reserved agent alias must name its exact trusted built-in".into());
        }
        if let AgentBindingSource::Workflow { params, .. } = &self.source
            && !params.is_object()
        {
            return Err("Workflow tool parameters must be an object".into());
        }
        if serde_json::to_vec(self)
            .map_err(|error| error.to_string())?
            .len()
            > MAX_AGENT_BINDING_BYTES
        {
            return Err("Agent tool binding exceeds 64 KiB".into());
        }
        Ok(())
    }
}

pub fn validate_agent_bindings(bindings: &[AgentToolBinding]) -> Result<(), String> {
    if bindings.len() > MAX_AGENT_BINDINGS {
        return Err("An agent may have at most 32 tool bindings".into());
    }
    let mut aliases = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for binding in bindings {
        binding.validate()?;
        if !aliases.insert(&binding.alias) || !ids.insert(binding.id) {
            return Err("Agent tool aliases and binding identities must be distinct".into());
        }
    }
    Ok(())
}
