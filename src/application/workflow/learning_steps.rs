//! `learning.gather` and `learning.apply` workflow step runtime (`plan/.archive/feedback-learning/03`).
//!
//! Both step kinds run inside a single lease-fenced database transaction and record an exact
//! durable receipt in `learning_step_receipts` keyed by `(company_id, run_id, execution_id)` so
//! worker crash/retry between handler commit and `complete_io` replays identically with no double
//! claims or duplicate mutations.
use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    lease::{ClaimedWorkflow, WorkflowFailure, WorkflowHandlerOutcome},
    polling::WorkflowStepKind,
    worker::WorkflowHandler,
};
use crate::app_error::AppError;
use crate::domain::workflow::{FailureClass, FailureCode, RetrySafety, StepFailure};

pub const GATHER_KIND: &str = "learning.gather";
pub const APPLY_KIND: &str = "learning.apply";

/// Typed failures for `learning.gather` and `learning.apply`.
#[derive(Debug)]
pub enum LearningStepError {
    /// Run has no desk association or its owning department is archived/missing.
    ScopeUnavailable,
    /// Reviewed `learning.apply` lacked a submitted `approve` decision for `approval_step`.
    ApprovalRequired,
    /// Frozen step inputs failed runtime validation.
    InvalidInput,
    /// Run destination clearance is below content already consumed.
    KnowledgeRelease,
    /// Worker execution lease expired or run/ancestor was cancelled before commit.
    LeaseLost,
    /// A workflow source changed between prefetch and the company fence.
    MetadataChanged,
    /// Transient persistence or infrastructure failure.
    Storage(AppError),
}

impl From<AppError> for LearningStepError {
    fn from(error: AppError) -> Self {
        match error {
            AppError::KnowledgeRelease { .. } => Self::KnowledgeRelease,
            AppError::Execution(crate::app_error::ExecutionFailure::OwnershipLost) => {
                Self::LeaseLost
            }
            other => Self::Storage(other),
        }
    }
}

#[async_trait]
pub trait WorkflowLearningSteps: Send + Sync {
    async fn gather(&self, claim: &ClaimedWorkflow) -> Result<Value, LearningStepError>;
    async fn apply(&self, claim: &ClaimedWorkflow) -> Result<Value, LearningStepError>;
}

/// Composite handler serving both `learning.gather` and `learning.apply`.
pub struct LearningStepsRuntime<P> {
    port: P,
}

impl<P: WorkflowLearningSteps> LearningStepsRuntime<P> {
    pub fn new(port: P) -> Self {
        Self { port }
    }
}

fn failure(error: &LearningStepError) -> WorkflowFailure {
    let (class, code) = match error {
        LearningStepError::ScopeUnavailable => {
            (FailureClass::Terminal, "learning.scope_unavailable")
        }
        LearningStepError::ApprovalRequired => {
            (FailureClass::Terminal, "learning.approval_required")
        }
        LearningStepError::InvalidInput => (FailureClass::Terminal, "learning.invalid_input"),
        LearningStepError::KnowledgeRelease => {
            (FailureClass::Terminal, "knowledge.release_refused")
        }
        LearningStepError::LeaseLost => (FailureClass::Retryable, "learning.lease_lost"),
        LearningStepError::MetadataChanged => {
            (FailureClass::Retryable, "learning.metadata_changed")
        }
        LearningStepError::Storage(_) => (FailureClass::Retryable, "learning.unavailable"),
    };
    WorkflowFailure {
        failure: StepFailure::new(
            class,
            FailureCode::parse(code).expect("static learning step failure code"),
            None,
        )
        .expect("bounded learning step failure"),
        safety: RetrySafety::SafeToRetry,
    }
}

#[async_trait]
impl<P: WorkflowLearningSteps> WorkflowHandler for LearningStepsRuntime<P> {
    fn supports(&self, kind: &WorkflowStepKind) -> bool {
        matches!(kind.0.as_str(), GATHER_KIND | APPLY_KIND)
    }

    async fn execute(
        &self,
        kind: &WorkflowStepKind,
        claim: &ClaimedWorkflow,
    ) -> WorkflowHandlerOutcome {
        let outcome = match kind.0.as_str() {
            GATHER_KIND => self.port.gather(claim).await,
            APPLY_KIND => self.port.apply(claim).await,
            _ => Err(LearningStepError::InvalidInput),
        };
        match outcome {
            Ok(output) => WorkflowHandlerOutcome::Completed(Ok(output)),
            Err(error) => WorkflowHandlerOutcome::Completed(Err(failure(&error))),
        }
    }
}

/// One source reference rendered on the learning review decision page (`03` Batch B #4).
/// Linked only where the current viewer may open the source desk/run; otherwise restricted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LearningReviewSource {
    Linked { label: String, href: String },
    Restricted,
}

/// One selectable scope option on the learning review decision page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningScopeChoice {
    /// Encoded form value: `dept:<uuid>`, `desk:<uuid>`, or `step:<workflow_uuid>:<step_key>`.
    pub value: String,
    pub label: String,
    pub is_step: bool,
}

/// One proposed change item projected for the decision page learning review view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningReviewItem {
    pub index: usize,
    pub op: String,
    pub kind: String,
    pub scope_value: String,
    pub scope_label: String,
    pub scope_editable: bool,
    pub target: Option<String>,
    pub current_text: Option<String>,
    pub text: String,
    pub label: Option<String>,
    pub level: i16,
    pub max_source_level: i16,
    pub external: bool,
    pub content_exact: bool,
    pub rationale: String,
    pub reason: Option<String>,
    pub sources: Vec<LearningReviewSource>,
    /// Viewer-authorized use in the 30 days preceding the pass. Samples below five are withheld.
    pub runs_with: Option<i64>,
    pub runs_with_feedback: Option<i64>,
    pub idle: bool,
}

/// One proposed fold item projected for the decision page learning review view (`05` Batch B #3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningReviewFold {
    pub index: usize,
    pub scope_value: String,
    pub scope_label: String,
    pub target_kind: String,
    pub skill_id: Option<String>,
    pub expected_revision_id: Option<String>,
    pub skill_slug: Option<String>,
    pub skill_name: String,
    pub skill_description: Option<String>,
    pub current_instructions: Option<String>,
    pub instructions: String,
    pub absorbs: Vec<String>,
    pub absorbed_summaries: Vec<String>,
    pub max_absorbed_level: i16,
    pub required_access_level: i16,
    pub attachments: Vec<crate::entities::skill::SkillLayerUse>,
    pub hidden_attachments: u64,
    pub rationale: String,
}

/// One structural workflow observation rendered on the learning review decision (`05` Batch E).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningReviewNote {
    pub index: usize,
    pub text: String,
    pub workflow_id: Option<String>,
    pub step_key: Option<String>,
    /// Populated ONLY when `workflow_id` is set and the current viewer manages that workflow.
    pub open_draft_href: Option<String>,
}

/// Structured learning-proposal review projection for `decision.human` (`03` Batch B #4, `05` B/C/E).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearningReviewView {
    pub department_name: String,
    pub items: Vec<LearningReviewItem>,
    pub folds: Vec<LearningReviewFold>,
    pub notes: Vec<LearningReviewNote>,
    pub dismissals: Vec<String>,
    pub refusals: Vec<String>,
    pub scope_choices: Vec<LearningScopeChoice>,
}

/// Deterministic canonical SHA-256 digest of a proposed or approved fold item (`05` Batch B #3).
pub fn canonical_fold_digest(fold: &Value) -> Option<String> {
    let obj = fold.as_object()?;
    let scope = canonical_scope(obj.get("scope")?)?;
    let target_obj = obj.get("target")?.as_object()?;
    let target_kind = target_obj.get("kind")?.as_str()?;
    let target = match target_kind {
        "existing" => json!({
            "kind": "existing",
            "skill_id": target_obj.get("skill_id")?.as_str()?.trim().to_ascii_lowercase(),
            "expected_revision_id": target_obj.get("expected_revision_id")?.as_str()?.trim().to_ascii_lowercase(),
        }),
        "new" => json!({
            "kind": "new",
            "slug": target_obj.get("slug")?.as_str()?.trim().to_ascii_lowercase(),
            "name": target_obj.get("name")?.as_str()?.trim(),
            "description": target_obj.get("description")?.as_str()?.trim(),
        }),
        _ => return None,
    };
    let instructions = obj.get("instructions")?.as_str()?.trim();
    if instructions.is_empty() {
        return None;
    }
    let mut absorbs: Vec<String> = obj
        .get("absorbs")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    absorbs.sort();
    absorbs.dedup();
    if absorbs.is_empty() {
        return None;
    }
    let rationale = obj
        .get("rationale")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let canonical = json!({
        "scope": scope,
        "target": target,
        "instructions": instructions,
        "absorbs": absorbs,
        "rationale": rationale,
    });
    let bytes = serde_json::to_vec(&canonical).ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

/// Deterministic canonical SHA-256 digest of a proposed or approved learning change item.
///
/// Used both when emitting `needs_review` items and when verifying `learning.apply` inputs against
/// the immutable `workflow_decisions.data` row in reviewed mode (`03` Batch A #5).
pub fn canonical_change_digest(item: &Value) -> Option<String> {
    let obj = item.as_object()?;
    let op = obj.get("op")?.as_str()?;
    let scope = canonical_scope(obj.get("scope")?)?;
    let target = obj
        .get("target")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let kind = obj.get("kind")?.as_str()?;
    let text = obj
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let label = obj
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let level = obj.get("level").and_then(Value::as_i64);
    let mut sources: Vec<String> = obj
        .get("sources")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    sources.sort();
    sources.dedup();
    let rationale = obj
        .get("rationale")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    let canonical = json!({
        "op": op,
        "scope": scope,
        "target": target,
        "kind": kind,
        "text": text,
        "label": label,
        "level": level,
        "sources": sources,
        "rationale": rationale,
    });
    let bytes = serde_json::to_vec(&canonical).ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}

fn canonical_scope(scope: &Value) -> Option<Value> {
    let obj = scope.as_object()?;
    let kind = obj
        .get("kind")
        .or_else(|| obj.get("scope"))
        .and_then(Value::as_str)?;
    match kind {
        "department" => Some(json!({
            "kind": "department",
            "department_id": obj.get("department_id")?.as_str()?.trim().to_ascii_lowercase(),
        })),
        "desk" => Some(json!({
            "kind": "desk",
            "channel_id": obj.get("channel_id")?.as_str()?.trim().to_ascii_lowercase(),
        })),
        "step" => Some(json!({
            "kind": "step",
            "workflow_id": obj.get("workflow_id")?.as_str()?.trim().to_ascii_lowercase(),
            "step_key": obj.get("step_key")?.as_str()?.trim(),
        })),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_change_digest_is_order_independent_for_sources_and_sensitive_to_edits() {
        let a = json!({
            "op": "add",
            "scope": {"kind": "desk", "channel_id": "00000000-0000-0000-0000-000000000001"},
            "kind": "rule",
            "text": "Ask for the order number.",
            "level": 0,
            "sources": ["00000000-0000-0000-0000-000000000010", "00000000-0000-0000-0000-000000000002"],
            "rationale": "Repeated feedback."
        });
        let b = json!({
            "op": "add",
            "scope": {"kind": "desk", "channel_id": "00000000-0000-0000-0000-000000000001"},
            "kind": "rule",
            "text": "  Ask for the order number. ",
            "level": 0,
            "sources": ["00000000-0000-0000-0000-000000000002", "00000000-0000-0000-0000-000000000010"],
            "rationale": "Repeated feedback.",
            "keep": true
        });
        let mut c = a.clone();
        c["text"] = json!("Different rule.");
        assert_eq!(canonical_change_digest(&a), canonical_change_digest(&b));
        assert_ne!(canonical_change_digest(&a), canonical_change_digest(&c));
    }
}
