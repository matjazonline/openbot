use super::*;
use crate::application::workflow::templates::{MAX_DESCRIPTION_BYTES, MAX_TITLE_BYTES};
use crate::domain::workflow::TypeName;
use uuid::Uuid;

pub type LifecycleResult<T> = Result<T, LifecycleError>;

#[derive(Debug)]
pub enum LifecycleError {
    Application(AppError),
    Validation(Box<compiler::Diagnostic>),
}
impl From<AppError> for LifecycleError {
    fn from(error: AppError) -> Self {
        Self::Application(error)
    }
}
impl From<compiler::Diagnostic> for LifecycleError {
    fn from(error: compiler::Diagnostic) -> Self {
        Self::Validation(Box::new(error))
    }
}

pub struct DraftContent {
    pub title: String,
    pub description: String,
    pub source: String,
}
impl DraftContent {
    pub(crate) fn check(&self) -> AppResult<()> {
        if self.title.trim().is_empty()
            || self.title.len() > MAX_TITLE_BYTES
            || self.description.len() > MAX_DESCRIPTION_BYTES
            || self.source.len() > compiler::MAX_SOURCE_BYTES
        {
            return Err(AppError::BadRequest(
                "Workflow draft content exceeds bounds or has an empty title".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct DraftState {
    pub draft: CompanyWorkflowDraft,
    pub archived: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefinitionTarget {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub workflow: WorkflowId,
}

pub struct SaveDraft {
    pub target: DefinitionTarget,
    /// None means insert only. Existing drafts require their exact revision.
    pub expected: Option<DraftRevision>,
    pub content: DraftContent,
}

/// Action for active step learnings and step skills attached to a removed/changed step during
/// workflow publication (`plan/.archive/feedback-learning/05` Batch D #2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PracticeMoveAction {
    Move { to_step: String },
    Retire { retire: bool },
}

/// One publish-time practice migration directive (`{from_step, to_step | retire}`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct PracticeMove {
    pub from_step: String,
    #[serde(flatten)]
    pub action: PracticeMoveAction,
}

impl PracticeMove {
    pub fn move_to(from_step: impl Into<String>, to_step: impl Into<String>) -> Self {
        Self {
            from_step: from_step.into(),
            action: PracticeMoveAction::Move {
                to_step: to_step.into(),
            },
        }
    }

    pub fn retire(from_step: impl Into<String>) -> Self {
        Self {
            from_step: from_step.into(),
            action: PracticeMoveAction::Retire { retire: true },
        }
    }
}

/// Returns a canonical sorted list of practice moves for idempotent publish comparison and hashing.
pub fn canonicalize_practice_moves(moves: &[PracticeMove]) -> Vec<PracticeMove> {
    let mut normalized: Vec<PracticeMove> = moves
        .iter()
        .map(|m| PracticeMove {
            from_step: m.from_step.trim().to_owned(),
            action: match &m.action {
                PracticeMoveAction::Move { to_step } => PracticeMoveAction::Move {
                    to_step: to_step.trim().to_owned(),
                },
                PracticeMoveAction::Retire { retire } => {
                    PracticeMoveAction::Retire { retire: *retire }
                }
            },
        })
        .collect();
    normalized.sort();
    normalized
}

/// Publication command equivalence excludes the current dependency catalogue:
/// successful retries return the original captured content after reauthorization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishDraft {
    pub target: DefinitionTarget,
    pub expected: DraftRevision,
    pub version: VersionId,
    pub key: IdempotencyKey,
    pub practice_moves: Vec<PracticeMove>,
}
impl PublishDraft {
    pub fn equivalent(&self, other: &Self) -> bool {
        self.target.company == other.target.company
            && self.target.workflow == other.target.workflow
            && self.expected == other.expected
            && self.version == other.version
            && self.key == other.key
            && canonicalize_practice_moves(&self.practice_moves)
                == canonicalize_practice_moves(&other.practice_moves)
    }
}

/// One publish-time HTTP operation selection persisted alongside its `workflow_versions` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedHttpSelection {
    pub slot: Option<ResourceName>,
    pub connection_id: Uuid,
    pub operation_name: TypeName,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoogleMcpSelectionEvidence {
    pub authorization: crate::domain::integrations::authority::AuthorizationSnapshot,
    pub operation_version: Uuid,
    pub policy_revision: u64,
    pub approval_required: bool,
}

/// One publish-time MCP tool selection persisted alongside its `workflow_versions` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedMcpSelection {
    pub slot: ResourceName,
    pub connection_id: Uuid,
    pub tool_name: TypeName,
    pub google_evidence: Option<GoogleMcpSelectionEvidence>,
}

/// Publish-time HTTP and MCP selections captured into one `workflow_versions` row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublicationSelections {
    pub http: Vec<PublishedHttpSelection>,
    pub mcp: Vec<PublishedMcpSelection>,
}

impl PublicationSelections {
    pub fn extend(&mut self, other: Self) {
        self.http.extend(other.http);
        self.mcp.extend(other.mcp);
    }

    /// Sort selections into deterministic canonical order for persistence (`position = 0..N`).
    pub fn sort_canonical(&mut self) {
        self.http.sort_by(|left, right| {
            (
                left.slot.as_ref().map_or("", ResourceName::as_str),
                left.connection_id,
                left.operation_name.as_str(),
            )
                .cmp(&(
                    right.slot.as_ref().map_or("", ResourceName::as_str),
                    right.connection_id,
                    right.operation_name.as_str(),
                ))
        });
        self.mcp.sort_by(|left, right| {
            (
                left.slot.as_str(),
                left.connection_id,
                left.tool_name.as_str(),
            )
                .cmp(&(
                    right.slot.as_str(),
                    right.connection_id,
                    right.tool_name.as_str(),
                ))
        });
    }
}

#[derive(Clone)]
pub struct PublishedCommand {
    pub request: PublishDraft,
    /// Exact source and authoring metadata captured at publication, independent
    /// of subsequent draft edits and archive state.
    pub draft: CompanyWorkflowDraft,
    pub bundle: Arc<PublishedBundle>,
    pub selections: PublicationSelections,
}

pub struct PublicationDependencies {
    pub snapshots: publication::DependencySnapshots,
    pub children: Vec<Arc<PublishedBundle>>,
    pub selections: PublicationSelections,
}

pub struct PreparedDraft {
    pub(super) actor: WorkflowActor,
    pub(super) expected: Option<DraftRevision>,
    pub(super) state: DraftState,
}
impl PreparedDraft {
    pub fn actor(&self) -> WorkflowActor {
        self.actor
    }
    pub fn expected(&self) -> Option<DraftRevision> {
        self.expected
    }
    pub fn state(&self) -> &DraftState {
        &self.state
    }
}

pub struct PreparedPublication {
    pub(super) command: PublishedCommand,
}
impl PreparedPublication {
    pub fn command(&self) -> &PublishedCommand {
        &self.command
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindingTarget {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub binding: WorkflowBindingId,
}

#[derive(Clone)]
pub struct BindingState {
    pub configuration: Arc<ConfiguredBinding>,
    /// Fixed on creation: changing the associated resource requires a new binding.
    pub association: RelatedAssociation,
    pub revision: BindingStateRevision,
    pub active: bool,
}

pub struct ConfigureBinding {
    pub target: BindingTarget,
    pub expected: Option<BindingStateRevision>,
    pub association: RelatedAssociation,
    pub version: VersionId,
    pub params: serde_json::Value,
    pub resources: std::collections::BTreeMap<ResourceName, RuntimeResourceId>,
    /// `None` is the configuring actor on create and the stored run-as on reconfigure; only the
    /// company owner may name somebody else (p08 D1.1).
    pub run_as: Option<WorkflowActor>,
    pub message_trigger: Option<crate::domain::workflow::MessageTrigger>,
    pub escalation: Option<crate::application::workflow::binding::EscalationPolicy>,
}

#[derive(Debug, Clone, Copy)]
pub struct SetBindingActivity {
    pub target: BindingTarget,
    pub expected: BindingStateRevision,
}

pub struct PreparedBinding {
    pub(super) actor: WorkflowActor,
    pub(super) expected: Option<BindingStateRevision>,
    pub(super) state: BindingState,
    /// Set only by room provisioning and the room actor command: the agent member this room
    /// binding responds for (gate 09R-P03-D1 D1.1/D1.3). Fixed on creation; later edits leave it
    /// unset.
    pub(super) room_member: Option<RoomMemberBinding>,
}

/// A room member binding's change, and whether its actor is inherited from the room or chosen
/// (gate 09R-P03-D1 D1.4, r2 F7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomMemberBinding {
    pub member: crate::entities::transport::PrincipalId,
    pub actor_chosen: bool,
}

impl PreparedBinding {
    pub fn room_member(&self) -> Option<crate::entities::transport::PrincipalId> {
        self.room_member.map(|room| room.member)
    }
    /// Whether this change names the room's actor (`set_room_agent_actor`) rather than inheriting it.
    pub fn room_actor_chosen(&self) -> bool {
        self.room_member.is_some_and(|room| room.actor_chosen)
    }
    pub fn actor(&self) -> WorkflowActor {
        self.actor
    }
    pub fn expected(&self) -> Option<BindingStateRevision> {
        self.expected
    }
    pub fn state(&self) -> &BindingState {
        &self.state
    }
}

pub(super) fn conflict() -> AppError {
    AppError::Conflict("Workflow lifecycle revision or command conflict".into())
}
pub(super) fn missing() -> AppError {
    AppError::NotFound("Workflow lifecycle resource".into())
}
pub(super) fn next(value: u64) -> AppResult<u64> {
    value.checked_add(1).ok_or_else(conflict)
}
