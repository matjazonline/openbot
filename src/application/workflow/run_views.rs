//! What the run pages read (p09 B2a): one run with its lineage, children, controls and
//! history, and one step of it with its frozen inputs, output, model calls, receipts and worker
//! attempts. Routes authorize company/channel access before exposing a view. Bounded payload
//! reads finish before a fresh joint viewer/run-stamp statement and application projection.
use super::publication::PublishedBundle;
use super::reads::RunDetail;
use crate::app_error::AppResult;
use crate::application::agent::{AgentToolChoice, AgentToolOrigin, WorkflowVersionSelection};
use crate::domain::workflow::{CompanyId, RunId};
use crate::entities::agent_capability::{
    AgentBindingId, AgentSkillAssignmentId, AgentToolAlias, DependencyManifestId,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

/// The most of each kind of record one step lists.
pub const MAX_STEP_ITEMS: i64 = 50;
/// Each tool call's serialized `arguments` and `result` are cut to this many bytes in SQL.
pub const MAX_TOOL_CALL_FIELD_BYTES: usize = 4 * 1024;

/// Where a runtime child run came from (WF-C002): its parent run and the execution that
/// started it, the `flow.repeat` round, or the saved model call of a workflow tool (WF-C003).
#[derive(Debug, Clone, PartialEq)]
pub struct Lineage {
    pub parent: RunId,
    pub parent_execution: Uuid,
    pub parent_step: Option<String>,
    pub round: Option<i32>,
    pub tool_call: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChildRun {
    pub run: RunId,
    pub association: super::RelatedAssociation,
    pub payload_visible: bool,
    pub dependency: Option<WorkflowVersionSelection>,
    pub state: String,
    pub waiting_reason: Option<String>,
    pub execution: Uuid,
    pub step: Option<String>,
    pub round: Option<i32>,
    pub tool_call: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// A cancel or retry as the control command recorded it.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlRecord {
    pub operation: String,
    pub actor: Uuid,
    pub result: String,
    pub expected_revision: i64,
    pub result_revision: i64,
    pub created_at: DateTime<Utc>,
}

/// An action whose outcome reconciliation recorded (an annotation; nothing resumed from it).
#[derive(Debug, Clone, PartialEq)]
pub struct ReconciliationRecord {
    pub execution: Uuid,
    pub invocation: Uuid,
    pub dispatch: Uuid,
    pub effect_kind: String,
    pub failure_code: String,
    pub observed_at: DateTime<Utc>,
}

/// One entry of the run's audit history (`workflow_run_events`).
#[derive(Debug, Clone, PartialEq)]
pub struct RunEvent {
    pub sequence: i64,
    pub kind: String,
    pub actor: Uuid,
    pub execution: Option<Uuid>,
    pub decision: Option<Uuid>,
    pub terminal_state: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunView {
    pub payload_restricted: bool,
    pub dependencies: Option<RunDependencies>,
    pub calls: CallProvenancePage,
    pub detail: RunDetail,
    /// The saved execution attributed to the run’s terminal outcome, when known.
    pub terminal_execution: Option<Uuid>,
    pub workflow_title: String,
    pub draft_revision: u64,
    pub channel_name: Option<String>,
    /// The inbound message whose admission started the run, if a message did.
    pub trigger_message: Option<Uuid>,
    pub response: Option<super::channel_reply::ChannelResponseOutcome>,
    pub input: Value,
    pub params: Value,
    pub lineage: Option<Lineage>,
    /// Runs started as reruns of this one, newest first.
    pub reruns: Vec<RunId>,
    pub reruns_truncated: bool,
    /// Newest first.
    pub children: Vec<ChildRun>,
    pub children_truncated: bool,
    /// Newest first.
    pub controls: Vec<ControlRecord>,
    pub controls_truncated: bool,
    /// Newest first.
    pub reconciliations: Vec<ReconciliationRecord>,
    pub reconciliations_truncated: bool,
    /// Newest first.
    pub events: Vec<RunEvent>,
    pub events_truncated: bool,
    /// This run's `channel.call`s, newest first, at most [`MAX_STEP_ITEMS`].
    pub channel_calls: super::channel_call_views::ChannelCallPage,
    /// The call this run answers, when it is a call child.
    pub called_by: Option<super::channel_call_views::ChannelCallOrigin>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelCall {
    pub provider: String,
    pub model: String,
    pub requested_at: DateTime<Utc>,
    pub settled_at: Option<DateTime<Utc>>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub usage_source: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receipt {
    pub dispatch: Uuid,
    pub invocation: Uuid,
    pub effect_kind: String,
    pub result: Value,
    pub created_at: DateTime<Utc>,
}

/// One worker attempt at the step (diagnostics).
#[derive(Debug, Clone, PartialEq)]
pub struct Attempt {
    pub number: i32,
    pub status: String,
    pub stop_reason: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub failure_class: Option<String>,
    pub failure_code: Option<String>,
    pub retry_safety: Option<String>,
}

/// One tool call recorded in a step's harness checkpoint (`turns[].calls[]` joined to
/// `invocations[]` by `invocation_id`), oldest first.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ToolCallEntry {
    /// 0-based model turn index within the step's checkpoint.
    pub turn: i32,
    /// 0-based call ordinal within that turn.
    pub ordinal: i32,
    pub tool_id: String,
    /// Invocation state (`prepared`, `ready`, `completed`, `failed`, `indeterminate`, or
    /// `pending` when a saved turn call has no invocation entry yet).
    pub state: String,
    /// Serialized JSON of the call arguments, cut at [`MAX_TOOL_CALL_FIELD_BYTES`].
    pub arguments: String,
    pub arguments_truncated: bool,
    /// Serialized JSON of the invocation result, cut at [`MAX_TOOL_CALL_FIELD_BYTES`].
    pub result: Option<String>,
    pub result_truncated: bool,
    /// Structured error code/message extracted from `result.error` in SQL when present, even if
    /// `result` was cut at the field bound.
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

/// Bounded trail of tool calls executed inside one agent step, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize)]
pub struct ToolCallTrail {
    pub calls: Vec<ToolCallEntry>,
    pub truncated: bool,
}

/// Safe immutable metadata; never includes instructions, schemas or raw parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectedToolSummary {
    pub binding: AgentBindingId,
    pub alias: AgentToolAlias,
    pub target: AgentToolChoice,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectedSkillSummary {
    pub assignment: AgentSkillAssignmentId,
    pub skill: Uuid,
    pub name: String,
    pub access_level: crate::entities::access_level::AccessLevel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunDependencies {
    pub manifest: DependencyManifestId,
    pub root: RunId,
    pub agents: Vec<SelectedAgentSummary>,
    pub agents_truncated: bool,
    pub workflows: Vec<WorkflowVersionSelection>,
    pub workflows_truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallRecordKind {
    ActionInvocation,
    ChildToolCall,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallProvenance {
    pub kind: CallRecordKind,
    pub record: Uuid,
    pub origin: AgentToolOrigin,
    pub tool: SelectedToolSummary,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CallProvenancePage {
    pub items: Vec<CallProvenance>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SelectedAgentSummary {
    pub via_role: Option<super::reads::RunRoleHolder>,
    pub manifest: DependencyManifestId,
    pub bindings: Vec<SelectedToolSummary>,
    pub assignments: Vec<SelectedSkillSummary>,
    pub agent_id: crate::entities::agent_capability::AgentId,
    pub revision_id: crate::entities::agent_capability::AgentRevisionId,
    pub key: String,
    pub model: Option<String>,
    pub tools: Vec<String>,
    pub skills: Vec<String>,
}

impl SelectedAgentSummary {
    fn project_skills(&mut self, viewer: crate::entities::access_level::AccessLevel) {
        for skill in &mut self.assignments {
            if skill.access_level > viewer {
                skill.name = "Restricted skill".into();
            }
        }
        self.skills = self
            .assignments
            .iter()
            .map(|skill| skill.name.clone())
            .collect();
    }
}

/// One practice frozen into a model step, projected for the viewer's access level
/// (`plan/.archive/feedback-learning` 01 C5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepPracticeView {
    pub id: Uuid,
    pub scope_label: String,
    pub origin: crate::entities::learning::LearningOriginKind,
    pub kind: crate::entities::learning::LearningKind,
    pub access_level: crate::entities::access_level::AccessLevel,
    pub text: Option<String>,
    pub label: Option<String>,
    pub restricted: bool,
}

/// One skill revision frozen into a model step (`plan/.archive/feedback-learning` 04 C4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepSkillView {
    pub skill_id: Uuid,
    pub revision_id: Uuid,
    pub revision_number: i32,
    pub slug: String,
    pub name: String,
    pub layer: super::agent::SkillLayer,
}

/// One layer skill withheld from a model step (`skill.unit_unavailable`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepWithheldSkillView {
    pub skill_id: Uuid,
    pub revision_id: Uuid,
    pub revision_number: i32,
    pub slug: String,
    pub name: String,
    pub layer: super::agent::SkillLayer,
    pub reason: String,
}

/// Step-level skill provenance projected for the run step record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepSkillsView {
    pub mode: super::agent::SkillRenderMode,
    pub items: Vec<StepSkillView>,
    pub withheld: Vec<StepWithheldSkillView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepView {
    pub(crate) calendar: Option<super::calendar::StepResult>,
    pub(crate) gmail: Option<super::gmail::StepResult>,
    pub calls: CallProvenancePage,
    pub agent: Option<SelectedAgentSummary>,
    pub practices: Vec<StepPracticeView>,
    pub skills: StepSkillsView,
    pub payload_restricted: bool,
    pub execution: Uuid,
    pub step: String,
    pub activation: i64,
    pub created_at: DateTime<Utc>,
    pub activated_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub frozen_inputs: Option<Value>,
    pub committed_output: Option<Value>,
    pub frozen_choice: Option<String>,
    pub committed_route: Option<String>,
    pub route_target: Option<String>,
    /// Oldest first, at most [`MAX_STEP_ITEMS`] each.
    pub model_calls: Vec<ModelCall>,
    pub receipts: Vec<Receipt>,
    pub attempts: Vec<Attempt>,
    pub children: Vec<ChildRun>,
    /// This execution's harness tool call trail, oldest first, empty when payload-restricted.
    pub tool_calls: ToolCallTrail,
    /// This execution's `channel.call`s, newest first.
    pub channel_calls: super::channel_call_views::ChannelCallPage,
    /// Any of the lists was cut at [`MAX_STEP_ITEMS`] or a tool call payload was cut.
    pub truncated: bool,
}

#[async_trait]
pub trait RunViews: Send + Sync {
    /// Fresh joint viewer/stamp facts, after payload reads; never authorizes a later fetch.
    async fn run_visibility(
        &self,
        scope: RunReadScope,
    ) -> AppResult<Option<crate::application::knowledge::PayloadVisibility>>;
    async fn run_view(&self, scope: RunReadScope) -> AppResult<Option<RunView>>;
    async fn step_view(&self, scope: RunReadScope, execution: Uuid) -> AppResult<Option<StepView>>;
    /// Current Inspect authorization and bounded metadata, derived from this genuine step.
    async fn agent_history_page(
        &self,
        scope: RunReadScope,
        execution: Uuid,
        request: super::agent_history_views::HistoryPageRequest,
    ) -> AppResult<Option<super::agent_history_views::HistoryPage>>;
    /// One retained payload with a fresh authority/stamp/expiry projection after its fetch.
    async fn agent_history_exchange(
        &self,
        scope: RunReadScope,
        execution: Uuid,
        exchange: super::agent_history::AgentExchangeId,
    ) -> AppResult<Option<super::agent_history_views::HistoryDetail>>;
    /// The titles of these workflows of the company, by id (the run list names each run's).
    async fn workflow_titles(
        &self,
        company: CompanyId,
        workflows: &[Uuid],
    ) -> AppResult<std::collections::HashMap<Uuid, String>>;
    /// The workflow bundle admitted with the run; agent revisions are in its native manifest.
    async fn run_bundle(
        &self,
        company: CompanyId,
        run: RunId,
    ) -> AppResult<Option<Arc<PublishedBundle>>>;
}

/// Resource identity and authenticated actor, never a caller-supplied level.
#[derive(Debug, Clone, Copy)]
pub struct RunReadScope {
    pub company: CompanyId,
    pub run: RunId,
    pub viewer: super::WorkflowActor,
}
impl RunView {
    pub fn project(&mut self, visibility: crate::application::knowledge::PayloadVisibility) {
        if visibility.is_visible() {
            if let Some(dependencies) = &mut self.dependencies {
                for agent in &mut dependencies.agents {
                    agent.project_skills(visibility.viewer);
                }
            }
            return;
        }
        self.payload_restricted = true;
        self.response = None;
        self.dependencies = None;
        self.detail.summary.role_holders.clear();
        self.detail.summary.role_holders_truncated = false;
        for child in &mut self.children {
            child.dependency = None;
        }
        self.calls = CallProvenancePage::default();
        self.channel_calls.restrict();
        if let Some(origin) = &mut self.called_by {
            origin.desk_name.clear();
        }
        self.input = Value::Null;
        self.params = Value::Null;
        self.detail.project(visibility);
    }
}
impl StepView {
    pub fn project(&mut self, visibility: crate::application::knowledge::PayloadVisibility) {
        // Per-practice level redaction runs unconditionally before `visibility.is_visible()`,
        // so both unrestricted and `payload_restricted` step views expose metadata while hiding
        // any practice text above the viewer's clearance (`plan/.archive/feedback-learning` 01 C5).
        for practice in &mut self.practices {
            if practice.access_level > visibility.viewer {
                practice.text = None;
                practice.label = None;
                practice.restricted = true;
            }
        }
        if visibility.is_visible() {
            if let Some(agent) = &mut self.agent {
                agent.project_skills(visibility.viewer);
            }
            return;
        }
        self.payload_restricted = true;
        self.agent = None;
        self.skills = StepSkillsView::default();
        for child in &mut self.children {
            child.dependency = None;
        }
        self.calls = CallProvenancePage::default();
        self.channel_calls.restrict();
        self.gmail = None;
        self.calendar = None;
        self.frozen_inputs = None;
        self.committed_output = None;
        self.frozen_choice = None;
        self.committed_route = None;
        self.route_target = None;
        self.model_calls.clear();
        self.receipts.clear();
        self.attempts.clear();
        self.tool_calls = ToolCallTrail::default();
        self.truncated = false;
    }
}
