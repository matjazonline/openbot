//! Trusted learning records for departments, desks, and workflow steps
//! (`plan/.archive/feedback-learning/01-learning-records-and-prompt-layers.md`).
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    domain::workflow::WorkflowId,
    entities::{
        access_level::AccessLevel, creation::CreationProvenance, department::DepartmentId,
        transport::uuid_id,
    },
};

uuid_id!(LearningId);
uuid_id!(LearningSignalId);

/// Learning mode for a department or desk override.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningMode {
    #[default]
    Off,
    Review,
    Auto,
}

impl LearningMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Review => "review",
            Self::Auto => "auto",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "review" => Some(Self::Review),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

impl fmt::Display for LearningMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Audit metadata for the latest learning mode change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningModeChange {
    pub changed_by: Uuid,
    pub changed_at: DateTime<Utc>,
    pub reason: String,
}

/// Summary of the most recent learning analysis pass on a department (`03` Batch B #5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentPassSummary {
    pub run_id: Uuid,
    pub state: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub applied_count: usize,
    pub review_decision_id: Option<Uuid>,
}

/// Active pass schedule and analyst agent configuration on a department (`03` Batch B #3, #6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentPassConfig {
    pub analyst_agent_id: Option<Uuid>,
    pub analyst_agent_name: Option<String>,
    pub analyst_agent_slug: Option<String>,
    pub schedule_id: Option<Uuid>,
    pub binding_id: Option<Uuid>,
    pub interval_seconds: Option<i64>,
    pub schedule_enabled: bool,
    pub next_run_at: Option<DateTime<Utc>>,
}

/// Company agent eligible as a department's learning analyst (has a keyed model connection).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalystAgentOption {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
}

/// Learning mode settings on a department.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepartmentLearningSettings {
    pub department_id: DepartmentId,
    pub mode: LearningMode,
    pub revision: i64,
    pub changed: Option<LearningModeChange>,
    pub cap_signals_dropped: i64,
    #[serde(default)]
    pub review_signals_dropped: i64,
    #[serde(default)]
    pub last_skipped_above_level: i32,
    #[serde(default)]
    pub pass_config: Option<DepartmentPassConfig>,
    #[serde(default)]
    pub last_pass: Option<DepartmentPassSummary>,
}

/// Learning mode override and effective mode on a desk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskLearningSettings {
    pub channel_id: Uuid,
    pub department_id: DepartmentId,
    pub is_public: bool,
    pub department_mode: LearningMode,
    /// `None` inherits from the owning department.
    pub override_mode: Option<LearningMode>,
    pub effective_mode: LearningMode,
    pub revision: i64,
    pub changed: Option<LearningModeChange>,
}

/// One desk row in the department workspace's learning summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeskLearningSummary {
    pub channel_id: Uuid,
    pub name: String,
    pub is_public: bool,
    pub override_mode: Option<LearningMode>,
    pub effective_mode: LearningMode,
    pub active_count: usize,
}

/// Where a learning applies.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum LearningScope {
    Department {
        department_id: DepartmentId,
    },
    Desk {
        channel_id: Uuid,
    },
    Step {
        workflow_id: WorkflowId,
        step_key: String,
    },
}

impl LearningScope {
    pub const fn kind_str(&self) -> &'static str {
        match self {
            Self::Department { .. } => "department",
            Self::Desk { .. } => "desk",
            Self::Step { .. } => "step",
        }
    }
}

/// Whether a learning is a rule or (for step scope only) a corrected classifier example.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningKind {
    Rule,
    Example,
}

impl LearningKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Example => "example",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "rule" => Some(Self::Rule),
            "example" => Some(Self::Example),
            _ => None,
        }
    }
}

/// Authority that created a learning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningOriginKind {
    Manual,
    Reviewed,
    Automatic,
}

impl LearningOriginKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Reviewed => "reviewed",
            Self::Automatic => "automatic",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(Self::Manual),
            "reviewed" => Some(Self::Reviewed),
            "automatic" => Some(Self::Automatic),
            _ => None,
        }
    }
}

/// Authority provenance of a learning row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "origin", rename_all = "snake_case")]
pub enum LearningOrigin {
    Manual,
    Reviewed { decision_id: Uuid },
    Automatic { pass_run_id: Uuid },
}

impl LearningOrigin {
    pub const fn kind(self) -> LearningOriginKind {
        match self {
            Self::Manual => LearningOriginKind::Manual,
            Self::Reviewed { .. } => LearningOriginKind::Reviewed,
            Self::Automatic { .. } => LearningOriginKind::Automatic,
        }
    }
}

/// Why a learning was retired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningRetireReason {
    Manual,
    Superseded,
    Folded,
    OrphanRetired,
    PassReviewed,
}

impl LearningRetireReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Superseded => "superseded",
            Self::Folded => "folded",
            Self::OrphanRetired => "orphan_retired",
            Self::PassReviewed => "pass_reviewed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(Self::Manual),
            "superseded" => Some(Self::Superseded),
            "folded" => Some(Self::Folded),
            "orphan_retired" => Some(Self::OrphanRetired),
            "pass_reviewed" => Some(Self::PassReviewed),
            _ => None,
        }
    }
}

/// Lifecycle state of a learning record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LearningState {
    Active,
    Retired {
        retired_at: DateTime<Utc>,
        retired_by: CreationProvenance,
        reason: LearningRetireReason,
    },
}

impl LearningState {
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Persisted learning record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Learning {
    pub id: LearningId,
    pub company_id: Uuid,
    pub scope: LearningScope,
    pub kind: LearningKind,
    pub text: String,
    pub label: Option<String>,
    pub access_level: AccessLevel,
    pub origin: LearningOrigin,
    pub created_by: CreationProvenance,
    pub created_at: DateTime<Utc>,
    pub state: LearningState,
    pub replaces_id: Option<LearningId>,
    #[serde(default)]
    pub folded_into: Option<Uuid>,
}

/// Viewer-projected learning: hides `text` and `label` when `access_level > viewer_level`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningView {
    pub id: LearningId,
    pub scope: LearningScope,
    pub kind: LearningKind,
    pub text: Option<String>,
    pub label: Option<String>,
    pub restricted: bool,
    pub access_level: AccessLevel,
    pub origin: LearningOrigin,
    pub created_by: CreationProvenance,
    pub created_at: DateTime<Utc>,
    pub state: LearningState,
    pub replaces_id: Option<LearningId>,
    #[serde(default)]
    pub folded_into: Option<Uuid>,
    pub sources: Vec<LearningSourceView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "visibility", rename_all = "snake_case")]
pub enum LearningSourceView {
    Visible {
        signal_id: Uuid,
        channel_id: Uuid,
        kind: LearningSignalKind,
        external: bool,
        access_level: AccessLevel,
        author: LearningSignalAuthor,
        captured_at: DateTime<Utc>,
    },
    Restricted,
}

impl Learning {
    pub fn project(self, viewer_level: AccessLevel) -> LearningView {
        let restricted = self.access_level > viewer_level;
        LearningView {
            id: self.id,
            scope: self.scope,
            kind: self.kind,
            text: (!restricted).then_some(self.text),
            label: if restricted { None } else { self.label },
            restricted,
            access_level: self.access_level,
            origin: self.origin,
            created_by: self.created_by,
            created_at: self.created_at,
            state: self.state,
            replaces_id: self.replaces_id,
            folded_into: self.folded_into,
            sources: Vec::new(),
        }
    }
}

/// One recent workflow run that followed a learning or skill revision (`05` Batch A #2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentPracticeRun {
    pub run_id: Uuid,
    pub workflow_title: String,
    pub state: String,
    pub created_at: DateTime<Utc>,
}

/// Access-scoped recent-use summary for a learning or skill revision (`05` Batch A #2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PracticeRecentUse {
    /// Visible runs among the examined candidates; a lower bound when `truncated`.
    pub run_count: i64,
    pub hidden_count: i64,
    pub can_open_runs: bool,
    pub runs: Vec<RecentPracticeRun>,
    /// Only the newest candidate runs were examined (`MAX_RECENT_USE_CANDIDATE_RUNS`), so the
    /// counts are lower bounds.
    pub truncated: bool,
}

/// Target skill for folding active learnings (`05` Batch B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FoldTarget {
    Existing {
        skill_id: Uuid,
        expected_revision_id: Uuid,
    },
    New {
        slug: String,
        name: String,
        description: String,
    },
}

/// Input to fold a set of active learnings in one scope into a skill revision (`05` Batch B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldLearningsInput {
    pub scope: LearningScope,
    pub target: FoldTarget,
    pub instructions: String,
    pub absorbs: Vec<LearningId>,
}

/// Outcome of an atomic fold operation (`05` Batch B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldResult {
    pub skill_id: Uuid,
    pub skill_slug: String,
    pub revision_id: Uuid,
    pub revision_number: i32,
    pub retired_learnings: Vec<LearningId>,
}

/// Kind of captured feedback signal (`plan/.archive/feedback-learning/02-capturing-feedback.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningSignalKind {
    DecisionFeedback,
    Teach,
    Suggestion,
    RunFailure,
}

impl LearningSignalKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DecisionFeedback => "decision_feedback",
            Self::Teach => "teach",
            Self::Suggestion => "suggestion",
            Self::RunFailure => "run_failure",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "decision_feedback" => Some(Self::DecisionFeedback),
            "teach" => Some(Self::Teach),
            "suggestion" => Some(Self::Suggestion),
            "run_failure" => Some(Self::RunFailure),
            _ => None,
        }
    }
}

/// Optional target scope hint on a captured feedback signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningSignalScopeHint {
    Desk,
    Department,
    Step,
}

impl LearningSignalScopeHint {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desk => "desk",
            Self::Department => "department",
            Self::Step => "step",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "desk" => Some(Self::Desk),
            "department" => Some(Self::Department),
            "step" => Some(Self::Step),
            _ => None,
        }
    }
}

/// Queue state of a captured feedback signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningSignalState {
    Pending,
    Claimed,
    Handled,
    Dropped,
}

impl LearningSignalState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Claimed => "claimed",
            Self::Handled => "handled",
            Self::Dropped => "dropped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "claimed" => Some(Self::Claimed),
            "handled" => Some(Self::Handled),
            "dropped" => Some(Self::Dropped),
            _ => None,
        }
    }
}

/// Author actor type for a captured feedback signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LearningSignalActorType {
    User,
    Agent,
    System,
}

/// Immutable attribution for a captured feedback signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearningSignalAuthor {
    pub actor_type: LearningSignalActorType,
    pub actor_id: Option<Uuid>,
    pub actor_name: String,
}

impl LearningSignalAuthor {
    pub fn user(id: Uuid, name: impl Into<String>) -> Self {
        let trimmed = name.into();
        let actor_name = if trimmed.trim().is_empty() {
            "Member".to_owned()
        } else {
            trimmed.trim().to_owned()
        };
        Self {
            actor_type: LearningSignalActorType::User,
            actor_id: Some(id),
            actor_name,
        }
    }

    pub fn agent(id: Uuid, name: impl Into<String>) -> Self {
        let trimmed = name.into();
        let actor_name = if trimmed.trim().is_empty() {
            "Agent".to_owned()
        } else {
            trimmed.trim().to_owned()
        };
        Self {
            actor_type: LearningSignalActorType::Agent,
            actor_id: Some(id),
            actor_name,
        }
    }

    pub fn system() -> Self {
        Self {
            actor_type: LearningSignalActorType::System,
            actor_id: None,
            actor_name: "System".to_owned(),
        }
    }
}
