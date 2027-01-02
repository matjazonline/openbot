use super::{RelatedAssociation, WorkflowActor, binding::ConfiguredBinding};
use crate::application::app_error::{AppError, AppResult};
use crate::domain::entities::correlation::CorrelationId;
use crate::domain::workflow::{
    BindingRevision, ExecutionId, RunCausality, RunId, RunState, StepCausality, StepId, TriggerRef,
    VersionId, WorkflowBindingId, WorkflowId,
};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use uuid::Uuid;

macro_rules! uuid_id {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);
        impl $name {
            pub fn new(value: Uuid) -> Self {
                Self(value)
            }
            pub fn as_uuid(self) -> Uuid {
                self.0
            }
        }
    };
}

uuid_id!(WorkerId);
uuid_id!(FenceToken);
uuid_id!(OwnershipReceipt);
pub use crate::domain::workflow::CompanyId;

pub const MAX_IDEMPOTENCY_KEY_BYTES: usize = 128;
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdempotencyKey(String);
impl IdempotencyKey {
    pub fn parse(value: impl AsRef<str>) -> AppResult<Self> {
        let value = value.as_ref();
        if value.is_empty()
            || value.len() > MAX_IDEMPOTENCY_KEY_BYTES
            || !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':'))
        {
            return Err(AppError::BadRequest(
                "invalid workflow idempotency key".into(),
            ));
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a run's message steps email their recipients or publish in-app only (p08 D1.7).
/// Fixed at admission, inherited by every runtime child and part of replay equivalence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryPolicy {
    #[default]
    Deliver,
    /// Channel simulation's test mode: canonical messages, no email delivery.
    InAppOnly,
}
impl DeliveryPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deliver => "deliver",
            Self::InAppOnly => "in_app_only",
        }
    }
    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "deliver" => Ok(Self::Deliver),
            "in_app_only" => Ok(Self::InAppOnly),
            _ => Err(AppError::Internal(format!(
                "Unknown workflow delivery policy {value}"
            ))),
        }
    }
}

/// The idempotency key identifies a logical admission within one company;
/// it is independent of correlation IDs and proposed random run IDs.
pub struct AdmitWorkflowRequest {
    pub selection: Option<super::google_selection::GoogleSelection>,
    pub company_id: CompanyId,
    pub actor: WorkflowActor,
    pub association: RelatedAssociation,
    pub trigger: TriggerRef,
    /// Observability only. It is neither authority nor an idempotency or fence key.
    pub correlation_id: CorrelationId,
    pub binding_id: WorkflowBindingId,
    pub idempotency_key: IdempotencyKey,
    pub input: Value,
    /// A manual start that reruns this top-level run of the same workflow with changed input or
    /// definition. The link is for inspection only (07-D1 §D1.7).
    pub rerun_of: Option<RunId>,
    /// Trusted manual admission metadata, never part of the workflow input.
    pub history_session: Option<super::agent_history::AgentHistorySessionRef>,
    pub delivery_policy: DeliveryPolicy,
    /// The binding configuration revision the caller evaluated (an automatic trigger's
    /// eligibility). A fresh admission under any other current revision is `Stale`; a replay of
    /// an existing run is unaffected (p08 D1.4.5).
    pub expected_binding_revision: Option<BindingRevision>,
    /// Automatic queue ownership, checked and settled in the admission transaction.
    pub admission_claim: Option<AdmissionClaim>,
}

#[derive(Debug, Clone)]
pub enum AdmissionClaim {
    Message(super::message_admission::IntentClaim),
    Schedule(super::schedule_admission::OccurrenceClaim),
    MetaReviewRerun(ExecutionId),
    /// A room turn's claim (gate 09R-P03-D1 D1.6): its admission also takes the thread's agent
    /// slot and the response ownership, in the same transaction.
    RoomTurn(super::room_turns::TurnClaim),
    /// An external webhook or change-watcher trigger admission carrying its atomic quota fence.
    ExternalTrigger(super::trigger_admission::ExternalTriggerClaim),
    Meeting(Box<crate::application::meetings::publication::BindingSelection>),
}

/// Input validated against the pinned bundle and aggregate input/parameter bound.
pub(super) struct AdmissionSnapshots {
    pub(super) input: Value,
}

/// A submitted UI rerun may recover its recorded result even when a fresh action is unavailable.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AdmissionMode {
    StartOrReplay,
    ReplayOnly,
}

/// Constructed only after authorization, checked binding selection and bounded input.
/// Retains the exact immutable configuration; adapters persist it with the run and
/// first job. Replay equivalence uses logical binding, input, association and stable
/// trigger under company/key, excluding revision, actor, correlation and random IDs.
#[derive(Clone)]
pub struct PreparedAdmission {
    mode: AdmissionMode,
    selection: Option<super::google_selection::GoogleSelection>,
    company_id: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
    causality: RunCausality,
    idempotency_key: IdempotencyKey,
    binding: Arc<ConfiguredBinding>,
    first_step: StepCausality,
    input: Value,
    rerun_of: Option<RunId>,
    history_session: Option<super::agent_history::AgentHistorySessionRef>,
    delivery_policy: DeliveryPolicy,
    expected_binding_revision: Option<BindingRevision>,
    admission_claim: Option<AdmissionClaim>,
    protection: Option<Arc<dyn AdmissionProtection>>,
}

impl PreparedAdmission {
    pub(super) fn new(
        request: AdmitWorkflowRequest,
        binding: Arc<ConfiguredBinding>,
        run_id: RunId,
        execution_id: ExecutionId,
        snapshots: AdmissionSnapshots,
        mode: AdmissionMode,
    ) -> AppResult<Self> {
        let delivery_policy =
            super::meta_financial::admission_delivery(binding.params(), &request)?;
        let causality = RunCausality::new(run_id, request.trigger, request.correlation_id)
            .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let first_step = StepCausality::new(
            &causality,
            crate::domain::workflow::ExecutionRef::new(
                request.company_id,
                run_id,
                execution_id,
                binding
                    .bundle()
                    .compiled()
                    .graph()
                    .definition()
                    .entry
                    .clone(),
            ),
        )
        .map_err(|error| AppError::Internal(error.to_string()))?;
        Ok(Self {
            mode,
            selection: request.selection,
            company_id: request.company_id,
            actor: request.actor,
            association: request.association,
            causality,
            idempotency_key: request.idempotency_key,
            binding,
            first_step,
            input: snapshots.input,
            rerun_of: request.rerun_of,
            history_session: request.history_session,
            delivery_policy,
            expected_binding_revision: request.expected_binding_revision,
            admission_claim: request.admission_claim,
            protection: None,
        })
    }

    pub(super) fn with_protection(
        mut self,
        protection: Option<Arc<dyn AdmissionProtection>>,
    ) -> Self {
        self.protection = protection;
        self
    }

    pub fn protection(&self) -> Option<&dyn AdmissionProtection> {
        self.protection.as_deref()
    }

    pub fn mode(&self) -> AdmissionMode {
        self.mode
    }

    pub fn selection(&self) -> Option<&super::google_selection::GoogleSelection> {
        self.selection.as_ref()
    }

    pub fn company_id(&self) -> CompanyId {
        self.company_id
    }
    /// Retained so the atomic persistence owner can recheck current authority.
    pub fn actor(&self) -> WorkflowActor {
        self.actor
    }
    pub fn association(&self) -> RelatedAssociation {
        self.association
    }
    pub fn idempotency_key(&self) -> &IdempotencyKey {
        &self.idempotency_key
    }
    pub fn proposed_run_id(&self) -> RunId {
        self.causality.run_id()
    }
    pub fn causality(&self) -> &RunCausality {
        &self.causality
    }
    pub fn trigger(&self) -> &TriggerRef {
        self.causality.trigger()
    }
    pub fn first_step(&self) -> &StepCausality {
        &self.first_step
    }
    pub fn workflow_id(&self) -> WorkflowId {
        self.binding
            .bundle()
            .compiled()
            .graph()
            .definition()
            .workflow_id
    }
    pub fn version_id(&self) -> VersionId {
        self.binding
            .bundle()
            .compiled()
            .graph()
            .definition()
            .version_id
    }
    /// The run owns this exact binding revision and complete frozen bundle.
    pub fn binding(&self) -> &Arc<ConfiguredBinding> {
        &self.binding
    }
    pub fn entry(&self) -> &StepId {
        self.first_step.execution().step_id()
    }
    pub fn first_execution_id(&self) -> ExecutionId {
        self.first_step.execution().execution_id()
    }
    pub fn input(&self) -> &Value {
        &self.input
    }
    pub fn params(&self) -> &Value {
        self.binding.params()
    }
    /// Part of replay equivalence; the admission owner authorizes the linked original.
    pub fn rerun_of(&self) -> Option<RunId> {
        self.rerun_of
    }
    pub fn history_session(&self) -> Option<super::agent_history::AgentHistorySessionRef> {
        self.history_session
    }
    /// Part of replay equivalence and inherited by runtime children.
    pub fn delivery_policy(&self) -> DeliveryPolicy {
        self.delivery_policy
    }
    pub fn expected_binding_revision(&self) -> Option<BindingRevision> {
        self.expected_binding_revision
    }
    pub fn admission_claim(&self) -> Option<&AdmissionClaim> {
        self.admission_claim.as_ref()
    }
}

/// What the binding pre-read selected: the configuration a committed run already saved for
/// this key or source (a replay), or the current active configuration.
pub struct AdmissionBinding {
    pub binding: Arc<ConfiguredBinding>,
    pub saved: bool,
    pub protection: Option<Arc<dyn AdmissionProtection>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AdmissionTarget {
    Current,
    Run(RunId),
    Refusal(Uuid),
}

/// The scalar identity authorized before reading a protected binding or saved admission.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AdmissionSelection {
    pub company: CompanyId,
    pub binding: WorkflowBindingId,
    pub revision: BindingRevision,
    pub version: VersionId,
    pub actor: WorkflowActor,
    pub financial_scope: Option<Uuid>,
    pub target: AdmissionTarget,
}

/// The prepared protected admission has its own live writer purpose.
#[async_trait::async_trait]
pub trait AdmissionProtection: Send + Sync {
    fn selection(&self) -> AdmissionSelection;
    fn expires_at(&self) -> Option<chrono::DateTime<chrono::Utc>>;
    async fn confirm_writer(&self) -> AppResult<()>;
    async fn finish(&self) -> AppResult<()>;
}

/// `Replayed` returns the originally committed run; `Conflict` means the same
/// company/key was used with a different logical binding, related association,
/// stable trigger identity/source, input or delivery policy. Configuration changes alone are not
/// conflicts. `Stale` means a fresh admission found the binding's current configuration other
/// than the one the caller evaluated or prepared against (reconfigured, deactivated or
/// re-selected concurrently): nothing was written, and the caller re-reads and decides again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionResult {
    Created(RunId),
    Replayed(RunId),
    Conflict,
    Stale,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct RunRevision(pub u64);

/// Company-scoped authoritative run identity, logical state, and revision.
/// The scope is a lookup boundary, not proof of caller authorization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHead {
    pub knowledge: crate::entities::access_level::RunKnowledge,
    pub causality: RunCausality,
    pub workflow_id: WorkflowId,
    pub version_id: VersionId,
    pub association: RelatedAssociation,
    pub state: RunState,
    pub revision: RunRevision,
    /// The top-level run this manual start reruns, for inspection (07-D1 §D1.7).
    pub rerun_of: Option<RunId>,
}
impl RunHead {
    pub fn company_id(&self) -> CompanyId {
        self.causality.company_id()
    }
    pub fn run_id(&self) -> RunId {
        self.causality.run_id()
    }
}

/// A stable command key and caller-observed revision identify one authorized control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelCommand {
    pub actor: WorkflowActor,
    pub command_key: IdempotencyKey,
    pub company_id: CompanyId,
    pub run_id: RunId,
    pub expected_revision: RunRevision,
}

/// A revision conflict is distinct from absence and an already terminal run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelResult {
    Applied { revision: RunRevision },
    AlreadyTerminalOrApplied { revision: RunRevision },
    RevisionConflict { current_revision: RunRevision },
    NotFound,
}

pub struct CancelWorkflowRequest {
    pub expected_revision: RunRevision,
    pub command_key: IdempotencyKey,
    pub company_id: CompanyId,
    pub actor: WorkflowActor,
    pub run_id: RunId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryCommand {
    pub company_id: CompanyId,
    pub actor: WorkflowActor,
    pub run_id: RunId,
    pub expected_revision: RunRevision,
    pub command_key: IdempotencyKey,
}

pub struct RetryWorkflowRequest {
    pub company_id: CompanyId,
    pub actor: WorkflowActor,
    pub run_id: RunId,
    pub expected_revision: RunRevision,
    pub command_key: IdempotencyKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryResult {
    Applied { revision: RunRevision },
    Unsafe { revision: RunRevision },
    RevisionConflict { current_revision: RunRevision },
    NotFound,
}

pub const MAX_CLAIM_BATCH: u16 = 100;
pub const MAX_LEASE_SECONDS: u64 = 300;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimBatch(u16);
impl ClaimBatch {
    pub fn new(value: u16) -> AppResult<Self> {
        if value == 0 || value > MAX_CLAIM_BATCH {
            return Err(AppError::BadRequest("invalid workflow claim batch".into()));
        }
        Ok(Self(value))
    }
    pub fn get(self) -> u16 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaseDuration(Duration);
impl LeaseDuration {
    pub fn new(value: Duration) -> AppResult<Self> {
        if value < Duration::from_secs(1) || value > Duration::from_secs(MAX_LEASE_SECONDS) {
            return Err(AppError::BadRequest(
                "invalid workflow lease duration".into(),
            ));
        }
        Ok(Self(value))
    }
    pub fn get(self) -> Duration {
        self.0
    }
}

/// Batch and lease constructors enforce positive platform bounds.
#[derive(Debug, Clone, Copy)]
pub struct ClaimRequest {
    pub worker_id: WorkerId,
    pub batch: ClaimBatch,
    pub lease: LeaseDuration,
}

/// Persisted exclusive ownership proof. Later writes must present this fresh
/// fence while the lease is live; expiry/recovery accounting belongs to phase 03.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedExecution {
    causality: RunCausality,
    step: StepCausality,
    pub worker_id: WorkerId,
    pub fence: FenceToken,
    pub receipt: OwnershipReceipt,
    pub lease_expires_at: SystemTime,
}
impl ClaimedExecution {
    pub fn new(
        causality: RunCausality,
        step: StepCausality,
        worker_id: WorkerId,
        fence: FenceToken,
        receipt: OwnershipReceipt,
        lease_expires_at: SystemTime,
    ) -> AppResult<Self> {
        if step.execution().company_id() != causality.company_id()
            || step.execution().run_id() != causality.run_id()
        {
            return Err(AppError::Internal(
                "claimed execution causality mismatch".into(),
            ));
        }
        Ok(Self {
            causality,
            step,
            worker_id,
            fence,
            receipt,
            lease_expires_at,
        })
    }
    pub fn causality(&self) -> &RunCausality {
        &self.causality
    }
    pub fn step(&self) -> &StepCausality {
        &self.step
    }
    pub fn company_id(&self) -> CompanyId {
        self.causality.company_id()
    }
    pub fn run_id(&self) -> RunId {
        self.causality.run_id()
    }
    pub fn execution_id(&self) -> ExecutionId {
        self.step.execution().execution_id()
    }
    pub fn step_id(&self) -> &StepId {
        self.step.execution().step_id()
    }
}
