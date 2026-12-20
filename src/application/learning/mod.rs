//! Application use cases and persistence port for feedback learnings.
pub mod limits;

pub(crate) const MANAGED_PASS_CODE: &str = "learning.schedule_managed_by_department";
pub(crate) const MANAGED_PASS_MESSAGE: &str =
    "Change this learning pass from the department's Learning section.";
pub(crate) const PUBLIC_DESK_AUTO_MESSAGE: &str =
    "Public desks cannot use automatic learning mode; change the desk's learning mode first.";

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        department::DepartmentId,
        learning::{
            AnalystAgentOption, DepartmentLearningSettings, DeskLearningSettings,
            DeskLearningSummary, FoldLearningsInput, FoldResult, LearningId, LearningKind,
            LearningMode, LearningScope, LearningView, PracticeRecentUse,
        },
    },
};

/// Stable error code when a scope reaches its active learning cap.
pub const CAP_REACHED_CODE: &str = "learning.cap_reached";
/// Stable error code when a department rule would exceed the 24-rule root-to-desk chain cap.
pub const CHAIN_CAP_REACHED_CODE: &str = "learning.chain_cap_reached";
/// Stable error code when a department learning pass interval is not 1h, 6h, or 24h.
pub const INTERVAL_UNSUPPORTED_CODE: &str = "learning.interval_unsupported";
/// Stable error code when a fold's absorbed learning or target skill revision moved before commit.
pub const LEARNING_CHANGED_CODE: &str = "learning.changed";
/// Stable error code when moving step examples to a step lacking one of their labels.
pub const LEARNING_LABEL_MISSING_CODE: &str = "learning.label_missing";
/// Review reason attached to cap-blocked adds routed to human review (`05` Batch B #4).
pub const FOLD_NEEDED_REASON: &str = "fold_needed";

/// Validated input for adding a manual learning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddLearning {
    pub scope: LearningScope,
    pub kind: LearningKind,
    pub text: String,
    pub label: Option<String>,
    pub access_level: AccessLevel,
}

impl AddLearning {
    pub fn validate(mut self) -> AppResult<Self> {
        self.text = normalize_practice_text(self.kind, &self.text)?;
        self.label = normalize_label(self.kind, &self.scope, self.label.as_deref())?;
        if let LearningScope::Step { step_key, .. } = &mut self.scope {
            *step_key = normalize_step_key(step_key)?;
        }
        Ok(self)
    }
}

/// Parent owner scope enforced by nested UI routes so a caller cannot mutate a learning
/// belonging to another department, desk, or workflow through an unrelated parent URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearningOwnerScope {
    Department(DepartmentId),
    Desk(Uuid),
    Workflow(WorkflowId),
}

impl LearningOwnerScope {
    pub fn matches(&self, scope: &LearningScope) -> bool {
        match (self, scope) {
            (Self::Department(expected), LearningScope::Department { department_id }) => {
                expected == department_id
            }
            (Self::Desk(expected), LearningScope::Desk { channel_id }) => expected == channel_id,
            (Self::Workflow(expected), LearningScope::Step { workflow_id, .. }) => {
                expected == workflow_id
            }
            _ => false,
        }
    }
}

/// Validated input for editing (superseding) an active learning.
/// When `access_level` is `None`, the replacement preserves the existing learning's access level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupersedeLearning {
    pub text: String,
    pub label: Option<String>,
    pub access_level: Option<AccessLevel>,
}

impl SupersedeLearning {
    pub fn validate(mut self) -> AppResult<Self> {
        self.text = normalize_text(&self.text)?;
        if let Some(label) = self.label.take() {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                if trimmed.len() > limits::MAX_EXAMPLE_LABEL_BYTES {
                    return Err(AppError::BadRequest(format!(
                        "Example label must be 1–{} bytes.",
                        limits::MAX_EXAMPLE_LABEL_BYTES
                    )));
                }
                self.label = Some(trimmed.to_owned());
            }
        }
        Ok(self)
    }
}

/// Validated input for changing a department's learning mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetDepartmentMode {
    pub mode: LearningMode,
    pub expected_revision: i64,
    pub reason: String,
}

/// Validated input for changing a desk's learning mode override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetDeskMode {
    pub mode: Option<LearningMode>,
    pub expected_revision: i64,
    pub reason: String,
}

/// Validated input for changing a department's learning pass interval or analyst agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigureLearningPass {
    pub interval_seconds: Option<i64>,
    pub analyst_agent_id: Option<Uuid>,
}

/// Full management snapshot of a department's learning section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepartmentLearningOverview {
    pub settings: DepartmentLearningSettings,
    pub active: Vec<LearningView>,
    pub retired: LearningHistoryPage,
    pub desks: Vec<DeskLearningSummary>,
    pub analyst_options: Vec<AnalystAgentOption>,
}

/// Full management snapshot of a desk's learning settings and learnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeskLearningOverview {
    pub settings: DeskLearningSettings,
    pub active: Vec<LearningView>,
    pub retired: LearningHistoryPage,
}

/// Full management snapshot of a workflow definition's step learnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowLearningOverview {
    pub workflow_id: WorkflowId,
    pub active: Vec<LearningView>,
    pub retired: LearningHistoryPage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct LearningHistoryCursor {
    pub retired_at: chrono::DateTime<chrono::Utc>,
    pub id: Uuid,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct LearningHistoryPage {
    pub items: Vec<LearningView>,
    pub remaining: i64,
    pub next: Option<LearningHistoryCursor>,
}

pub fn normalize_text(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > limits::MAX_LEARNING_TEXT_BYTES {
        return Err(AppError::BadRequest(format!(
            "Learning text must be 1–{} bytes.",
            limits::MAX_LEARNING_TEXT_BYTES
        )));
    }
    Ok(trimmed.to_owned())
}

pub fn normalize_practice_text(kind: LearningKind, raw: &str) -> AppResult<String> {
    if kind == LearningKind::Rule
        && raw
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        return Err(AppError::BadRequest(
            "Learning rules must be a single line without control characters.".into(),
        ));
    }
    normalize_text(raw)
}

pub fn normalize_step_key(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > limits::MAX_STEP_KEY_BYTES {
        return Err(AppError::BadRequest(format!(
            "Step key must be 1–{} bytes.",
            limits::MAX_STEP_KEY_BYTES
        )));
    }
    Ok(trimmed.to_owned())
}

pub fn normalize_label(
    kind: LearningKind,
    scope: &LearningScope,
    raw: Option<&str>,
) -> AppResult<Option<String>> {
    match kind {
        LearningKind::Rule => {
            if raw.is_some_and(|v| !v.trim().is_empty()) {
                return Err(AppError::BadRequest(
                    "Rules cannot carry an example label.".into(),
                ));
            }
            Ok(None)
        }
        LearningKind::Example => {
            if !matches!(scope, LearningScope::Step { .. }) {
                return Err(AppError::BadRequest(
                    "Corrected examples are only allowed on workflow steps.".into(),
                ));
            }
            let trimmed = raw.map(str::trim).unwrap_or("");
            if trimmed.is_empty() || trimmed.len() > limits::MAX_EXAMPLE_LABEL_BYTES {
                return Err(AppError::BadRequest(format!(
                    "Example label must be 1–{} bytes.",
                    limits::MAX_EXAMPLE_LABEL_BYTES
                )));
            }
            Ok(Some(trimmed.to_owned()))
        }
    }
}

pub fn normalize_reason(raw: &str) -> AppResult<String> {
    let trimmed = raw.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > limits::MAX_MODE_REASON_CHARS {
        return Err(AppError::BadRequest(format!(
            "Mode change reason must be 1–{} characters.",
            limits::MAX_MODE_REASON_CHARS
        )));
    }
    Ok(trimmed.to_owned())
}

/// Persistence port for learnings and learning mode configuration.
/// Every write checks authority, active owner state, clearance, caps/revisions, and locks in one
/// transaction using the repository's global-before-local lock order.
#[async_trait]
pub trait LearningPersistence: Send + Sync {
    async fn department_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
    ) -> AppResult<DepartmentLearningOverview>;

    async fn desk_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<DeskLearningOverview>;

    async fn workflow_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<WorkflowLearningOverview>;

    async fn retired_history(
        &self,
        actor: Uuid,
        company: CompanyId,
        scope: LearningOwnerScope,
        before: Option<LearningHistoryCursor>,
    ) -> AppResult<LearningHistoryPage>;

    async fn effective_desk_mode(
        &self,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<Option<LearningMode>>;

    async fn add_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: AddLearning,
        command_key: crate::application::workflow::IdempotencyKey,
    ) -> AppResult<LearningView>;

    async fn supersede_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<LearningOwnerScope>,
        input: SupersedeLearning,
    ) -> AppResult<LearningView>;

    async fn retire_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<LearningOwnerScope>,
    ) -> AppResult<LearningView>;

    async fn set_department_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        input: SetDepartmentMode,
    ) -> AppResult<DepartmentLearningSettings>;

    async fn set_desk_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
        input: SetDeskMode,
    ) -> AppResult<DeskLearningSettings>;

    async fn configure_pass(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        input: ConfigureLearningPass,
    ) -> AppResult<DepartmentLearningSettings>;

    async fn fold_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: FoldLearningsInput,
    ) -> AppResult<FoldResult>;

    async fn learning_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        limit: i64,
    ) -> AppResult<PracticeRecentUse>;

    async fn skill_revision_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        skill_id: Uuid,
        revision_ids: &[Uuid],
    ) -> AppResult<BTreeMap<Uuid, PracticeRecentUse>>;

    async fn move_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
        to_step: &str,
    ) -> AppResult<usize>;

    async fn retire_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
    ) -> AppResult<usize>;
}

/// Application facade for managing learnings and modes across UI and JSON API surfaces.
#[derive(Clone)]
pub struct LearningUseCases {
    persistence: Arc<dyn LearningPersistence>,
}

impl LearningUseCases {
    pub fn new(persistence: Arc<dyn LearningPersistence>) -> Self {
        Self { persistence }
    }

    pub async fn department_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
    ) -> AppResult<DepartmentLearningOverview> {
        self.persistence
            .department_overview(actor, company, department)
            .await
    }

    pub async fn desk_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<DeskLearningOverview> {
        self.persistence
            .desk_overview(actor, company, channel_id)
            .await
    }

    pub async fn workflow_overview(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<WorkflowLearningOverview> {
        self.persistence
            .workflow_overview(actor, company, workflow)
            .await
    }

    pub async fn retired_history(
        &self,
        actor: Uuid,
        company: CompanyId,
        scope: LearningOwnerScope,
        before: Option<LearningHistoryCursor>,
    ) -> AppResult<LearningHistoryPage> {
        self.persistence
            .retired_history(actor, company, scope, before)
            .await
    }

    pub async fn effective_desk_mode(
        &self,
        company: CompanyId,
        channel_id: Uuid,
    ) -> AppResult<Option<LearningMode>> {
        self.persistence
            .effective_desk_mode(company, channel_id)
            .await
    }

    pub async fn add_manual_keyed(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: AddLearning,
        command_key: &str,
    ) -> AppResult<LearningView> {
        let key = crate::application::workflow::IdempotencyKey::parse(command_key)
            .map_err(|_| AppError::BadRequest("Invalid learning command key.".into()))?;
        let validated = input.validate()?;
        self.persistence
            .add_manual(actor, company, validated, key)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn add_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        input: AddLearning,
    ) -> AppResult<LearningView> {
        self.add_manual_keyed(actor, company, input, &Uuid::new_v4().to_string())
            .await
    }

    pub async fn supersede_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<LearningOwnerScope>,
        input: SupersedeLearning,
    ) -> AppResult<LearningView> {
        let validated = input.validate()?;
        self.persistence
            .supersede_manual(actor, company, learning_id, expected_owner, validated)
            .await
    }

    pub async fn retire_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        expected_owner: Option<LearningOwnerScope>,
    ) -> AppResult<LearningView> {
        self.persistence
            .retire_manual(actor, company, learning_id, expected_owner)
            .await
    }

    pub async fn set_department_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        mut input: SetDepartmentMode,
    ) -> AppResult<DepartmentLearningSettings> {
        input.reason = normalize_reason(&input.reason)?;
        if input.expected_revision < 0 {
            return Err(AppError::BadRequest("Invalid learning revision.".into()));
        }
        self.persistence
            .set_department_mode(actor, company, department, input)
            .await
    }

    pub async fn set_desk_mode(
        &self,
        actor: Uuid,
        company: CompanyId,
        channel_id: Uuid,
        mut input: SetDeskMode,
    ) -> AppResult<DeskLearningSettings> {
        input.reason = normalize_reason(&input.reason)?;
        if input.expected_revision < 0 {
            return Err(AppError::BadRequest("Invalid learning revision.".into()));
        }
        self.persistence
            .set_desk_mode(actor, company, channel_id, input)
            .await
    }

    pub async fn configure_pass(
        &self,
        actor: Uuid,
        company: CompanyId,
        department: DepartmentId,
        input: ConfigureLearningPass,
    ) -> AppResult<DepartmentLearningSettings> {
        if let Some(interval) = input.interval_seconds
            && !limits::is_supported_pass_interval(interval)
        {
            return Err(AppError::BadRequest(format!(
                "{INTERVAL_UNSUPPORTED_CODE}: learning pass interval must be 1 hour (3600s), 6 hours (21600s), or 24 hours (86400s)."
            )));
        }
        self.persistence
            .configure_pass(actor, company, department, input)
            .await
    }

    pub async fn fold_manual(
        &self,
        actor: Uuid,
        company: CompanyId,
        mut input: FoldLearningsInput,
    ) -> AppResult<FoldResult> {
        let trimmed = input.instructions.trim();
        if trimmed.is_empty() || trimmed.len() > limits::MAX_FOLD_INSTRUCTIONS_BYTES {
            return Err(AppError::BadRequest(format!(
                "Folded skill instructions must be 1–{} bytes.",
                limits::MAX_FOLD_INSTRUCTIONS_BYTES
            )));
        }
        input.instructions = trimmed.to_owned();
        if input.absorbs.is_empty() || input.absorbs.len() > limits::MAX_FOLD_ABSORBS {
            return Err(AppError::BadRequest(format!(
                "Select 1–{} active learnings to fold.",
                limits::MAX_FOLD_ABSORBS
            )));
        }
        if let LearningScope::Step { step_key, .. } = &mut input.scope {
            *step_key = normalize_step_key(step_key)?;
        }
        self.persistence.fold_manual(actor, company, input).await
    }

    pub async fn learning_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        learning_id: LearningId,
        limit: i64,
    ) -> AppResult<PracticeRecentUse> {
        let bounded = limit.clamp(1, 25);
        self.persistence
            .learning_recent_use(actor, company, learning_id, bounded)
            .await
    }

    pub async fn skill_revision_recent_use(
        &self,
        actor: Uuid,
        company: CompanyId,
        skill_id: Uuid,
        revision_ids: &[Uuid],
    ) -> AppResult<BTreeMap<Uuid, PracticeRecentUse>> {
        self.persistence
            .skill_revision_recent_use(actor, company, skill_id, revision_ids)
            .await
    }

    pub async fn move_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
        to_step: &str,
    ) -> AppResult<usize> {
        let from = normalize_step_key(from_step)?;
        let to = normalize_step_key(to_step)?;
        if from == to {
            return Err(AppError::BadRequest(
                "Target step must differ from the source step.".into(),
            ));
        }
        self.persistence
            .move_orphan_step_practices(actor, company, workflow, &from, &to)
            .await
    }

    pub async fn retire_orphan_step_practices(
        &self,
        actor: Uuid,
        company: CompanyId,
        workflow: WorkflowId,
        from_step: &str,
    ) -> AppResult<usize> {
        let from = normalize_step_key(from_step)?;
        self.persistence
            .retire_orphan_step_practices(actor, company, workflow, &from)
            .await
    }
}
