//! Human decisions (05-D1 amended by D2–D4): an explicit list of company-member reviewers,
//! append-only comments separate from the one submission, and durable member notices on the
//! delivery engine. The wait row owns the lifecycle; the decision row owns the frozen
//! assignment and the single authoritative submission.
use super::registry::ModelStep;
use super::{
    activation::*,
    authorization::WorkflowActor,
    batch::{PureCompletion, validate_completion},
    publication::PublishedBundle,
    waits::ParkedWorkflow,
};
use crate::app_error::{AppError, AppResult};
use crate::application::learning::limits;
use crate::domain::entities::learning::LearningSignalScopeHint;
use crate::domain::workflow::{
    ChoiceName, CompanyId, ExecutionId, RouteSelection, Routes, RunId, StepId,
    validate_context_value,
};
use crate::entities::address::AddressTarget;
use crate::entities::correlation::CorrelationId;
use crate::entities::message::CanonicalMessageId;
use crate::entities::transport::{
    ChannelBindingId, DeliveryId, DeliveryPurpose, ExternalConversationKind, ExternalEndpointKey,
    ExternalThreadKey, InstallationId, InteractiveAction, InteractiveActionStyle,
    InteractiveDecisionBinding, InteractiveMetadataPair, InteractivePrompt, InteractivePromptId,
    InteractivePromptKind, MAX_INTERACTIVE_ACTIONS, MAX_INTERACTIVE_TITLE_BYTES, TransportKind,
};
use crate::entities::value_objects::EmailAddress;
use crate::transport::{
    CanonicalContent, ChatDeliveryContext, DeliveryComposer, DeliveryContext, DeliveryDestination,
    DeliveryEnvelope, DeliveryIntent, DeliveryKey, EmailDeliveryContext, EmailThreading,
    MAX_DELIVERY_ATTEMPTS, NewBindingNotificationDelivery, NewDelivery, NewStandaloneDelivery,
    StandaloneDeliveryRequest,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

/// The comment bound per decision (05-D2 §12), also enforced by the schema.
pub const MAX_DECISION_COMMENTS: i64 = 1000;
/// The comment body bound in characters (05-D2 §12), also enforced by the schema.
pub const MAX_COMMENT_CHARS: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecisionId(pub Uuid);

/// A client-chosen idempotency key: 1..128 printable ASCII bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionCommandKey(String);
impl DecisionCommandKey {
    pub fn parse(value: impl Into<String>) -> AppResult<Self> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 128
            || !value.bytes().all(|byte| (33..=126).contains(&byte))
        {
            return Err(AppError::BadRequest("Invalid decision command key".into()));
        }
        Ok(Self(value))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Target scope for an explicit teaching signal attached to a decision submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeachScope {
    Desk,
    Department,
    Step,
}

impl TeachScope {
    pub const fn as_hint(self) -> LearningSignalScopeHint {
        match self {
            Self::Desk => LearningSignalScopeHint::Desk,
            Self::Department => LearningSignalScopeHint::Department,
            Self::Step => LearningSignalScopeHint::Step,
        }
    }
}

/// Optional teaching mark attached to a decision submission (`plan/.archive/feedback-learning` 02 Batch B).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeachMark {
    pub scope: TeachScope,
    #[serde(default)]
    pub step_key: Option<String>,
    #[serde(default)]
    pub expected_label: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// Validated and trimmed teaching mark ready for persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedTeachMark {
    pub scope: TeachScope,
    pub step_key: Option<String>,
    pub expected_label: Option<String>,
    pub note: String,
}

impl TeachMark {
    pub fn validate(&self) -> AppResult<()> {
        let trimmed_note = self.note.trim();
        if trimmed_note.len() > limits::MAX_TEACH_NOTE_BYTES {
            return Err(AppError::BadRequest(format!(
                "Teaching note must be at most {} bytes",
                limits::MAX_TEACH_NOTE_BYTES
            )));
        }
        match self.scope {
            TeachScope::Desk | TeachScope::Department => {
                if self.step_key.is_some() || self.expected_label.is_some() {
                    return Err(AppError::BadRequest(
                        "Step key and expected label are only allowed when teaching a step".into(),
                    ));
                }
            }
            TeachScope::Step => {
                let Some(step_key) = self.step_key.as_deref().map(str::trim) else {
                    return Err(AppError::BadRequest(
                        "Teaching a step requires step_key".into(),
                    ));
                };
                if step_key.is_empty() || step_key.len() > limits::MAX_STEP_KEY_BYTES {
                    return Err(AppError::BadRequest("Invalid teaching step_key".into()));
                }
                if let Some(label) = self.expected_label.as_deref() {
                    let trimmed = label.trim();
                    if trimmed.is_empty() || trimmed.len() > limits::MAX_EXAMPLE_LABEL_BYTES {
                        return Err(AppError::BadRequest(
                            "Invalid teaching expected_label".into(),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// One model step exposed to the decision page's "Teach this desk" selector.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DecisionModelStepOption {
    pub step_key: String,
    pub step_type: String,
    pub labels: Vec<String>,
}

/// Teaching options surfaced on a decision page when desk learning is enabled.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DecisionTeachOptions {
    pub model_steps: Vec<DecisionModelStepOption>,
}

/// Extract model steps and declared classifier/decision labels from a pinned workflow bundle.
/// Shared by decision reads and `submit_on_typed` validation (`src/AGENTS.md`: one place).
pub fn model_step_teach_options(bundle: &PublishedBundle) -> Vec<DecisionModelStepOption> {
    let compiled = bundle.compiled();
    let definition = compiled.graph().definition();
    let mut out = Vec::new();
    for (step_id, step) in &definition.steps {
        let Some(kind) = ModelStep::of(step.step_type.as_str()) else {
            continue;
        };
        let choices = match &step.routes {
            Routes::Choices(routes) => routes
                .iter()
                .map(|(choice, _)| choice.as_str().to_owned())
                .collect(),
            _ => Vec::new(),
        };
        let labels = super::authoring::extract_labels_from_compiled_step(
            kind,
            compiled.step_output_schema(step_id),
            choices,
        )
        .into_iter()
        .collect();
        out.push(DecisionModelStepOption {
            step_key: step_id.as_str().to_owned(),
            step_type: step.step_type.as_str().to_owned(),
            labels,
        });
    }
    out
}

/// Validate a [`TeachMark`] against the run's pinned workflow bundle and submission feedback.
pub fn validate_teach_against_bundle(
    teach: &TeachMark,
    feedback: &str,
    bundle: &PublishedBundle,
) -> AppResult<NormalizedTeachMark> {
    teach.validate()?;
    let note = teach.note.trim().to_owned();
    let step_key = teach.step_key.as_deref().map(|s| s.trim().to_owned());
    let expected_label = teach.expected_label.as_deref().map(|s| s.trim().to_owned());
    if note.is_empty() && feedback.trim().is_empty() && expected_label.is_none() {
        return Err(AppError::BadRequest(
            "Teaching signal requires feedback, a teaching note, or an expected label".into(),
        ));
    }
    if teach.scope == TeachScope::Step {
        let Some(ref key) = step_key else {
            return Err(AppError::BadRequest(
                "Teaching a step requires step_key".into(),
            ));
        };
        let options = model_step_teach_options(bundle);
        let labels = options
            .iter()
            .find(|step| &step.step_key == key)
            .map(|step| step.labels.as_slice());
        super::authoring::validate_step_learning(key, labels, expected_label.as_deref())?;
    }
    Ok(NormalizedTeachMark {
        scope: teach.scope,
        step_key,
        expected_label,
        note,
    })
}

/// The final choice, feedback and data, against the revision and artifact the reviewer saw.
#[derive(Debug, Clone, PartialEq)]
pub struct SubmitDecision {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub decision: DecisionId,
    pub command_key: DecisionCommandKey,
    pub expected_revision: i64,
    pub expected_artifact: String,
    pub choice: String,
    pub feedback: String,
    pub data: Value,
    pub teach: Option<TeachMark>,
}
impl SubmitDecision {
    /// Replay identity: the same key with a different command is a conflict.
    pub(crate) fn fingerprint(&self) -> AppResult<String> {
        if self.choice.len() > 140
            || self.feedback.len() > 65_536
            || self.expected_artifact.len() != 64
        {
            return Err(AppError::BadRequest("Invalid decision submission".into()));
        }
        if let Some(teach) = &self.teach {
            teach.validate()?;
        }
        validate_context_value(
            &self.data,
            crate::domain::workflow::ContextLimits::default(),
        )
        .map_err(|_| AppError::BadRequest("Decision data exceeds context limits".into()))?;
        hex_digest(&json!({
            "operation":"submit",
            "decision":self.decision.0,
            "expected_revision":self.expected_revision,
            "expected_artifact":self.expected_artifact,
            "choice":self.choice,
            "feedback":self.feedback,
            "data":self.data,
            "teach":self.teach,
        }))
    }
}

/// Append-only discussion; never settles the decision or changes its revision.
#[derive(Debug, Clone, PartialEq)]
pub struct AddDecisionComment {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub decision: DecisionId,
    pub command_key: DecisionCommandKey,
    pub body: String,
}
impl AddDecisionComment {
    pub(crate) fn validate(&self) -> AppResult<()> {
        let length = self.body.chars().count();
        if length == 0 || length > MAX_COMMENT_CHARS {
            return Err(AppError::BadRequest("Invalid decision comment".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionDisposition {
    Applied,
    Replayed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionSubmission {
    pub learning_feedback_dropped: bool,
    pub disposition: DecisionDisposition,
    pub revision: i64,
    /// The continuation committed with the submission; `None` when the route ends the run or
    /// the run's activation bound failed it.
    pub successor: Option<ActivationRequest>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionComment {
    pub disposition: DecisionDisposition,
    pub sequence: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionCommentView {
    pub sequence: i64,
    pub author_principal: Uuid,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionSubmissionView {
    pub submitted_by: Uuid,
    pub submitted_at: DateTime<Utc>,
    pub choice: String,
    pub feedback: String,
    pub data: Value,
}

/// The subject whose immutable artifact a reviewer is settling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionSubject {
    Business,
    ProtectedAction,
    TokenAllowance,
}
impl DecisionSubject {
    pub fn label(self) -> &'static str {
        match self {
            Self::Business => "Business decision",
            Self::ProtectedAction => "Protected-action approval",
            Self::TokenAllowance => "Token allowance approval",
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Business => "business",
            Self::ProtectedAction => "action_approval",
            Self::TokenAllowance => "token_allowance",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecisionContext {
    pub company: CompanyId,
    pub workflow_title: String,
    pub version: crate::domain::workflow::VersionId,
    pub channel: Option<Uuid>,
    pub thread: Option<Uuid>,
    pub trigger_message: Option<Uuid>,
    pub inspect_run: bool,
}

/// Bounded links to exact artifacts in this run and sibling revision rounds.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionHistoryEntry {
    pub payload_restricted: bool,
    pub decision: DecisionId,
    pub run: RunId,
    pub step: StepId,
    pub round: Option<i32>,
    pub artifact_digest: String,
    pub subject: DecisionSubject,
    pub state: String,
    pub choice: Option<String>,
    pub feedback: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DecisionReviewer {
    pub principal: Uuid,
    pub label: String,
}

/// What a member with run visibility may see. Comments are internal discussion.
#[derive(Debug, Clone, PartialEq)]
pub struct DecisionView {
    pub payload_restricted: bool,
    pub subject: DecisionSubject,
    pub context: DecisionContext,
    pub data_schema: Option<Value>,
    pub feedback_required: Vec<String>,
    pub can_submit: bool,
    /// The viewer can reach the interactive sandbox control for this local business review.
    pub sandbox_control: bool,
    pub history: Vec<DecisionHistoryEntry>,
    pub history_truncated: bool,
    pub decision: DecisionId,
    pub run: RunId,
    pub execution: ExecutionId,
    pub step: StepId,
    pub revision: i64,
    pub artifact_digest: String,
    pub proposal: Value,
    pub deadline: DateTime<Utc>,
    /// The wait state: `waiting` is open; any other value is settled.
    pub state: String,
    pub reviewers: Vec<Uuid>,
    pub reviewer_labels: Vec<DecisionReviewer>,
    /// What a submission may choose: a business decision's declared routes in order; an
    /// approval's `approve` or `reject`.
    pub choices: Vec<String>,
    pub submission: Option<DecisionSubmissionView>,
    pub comments: Vec<DecisionCommentView>,
    pub teach_options: Option<DecisionTeachOptions>,
}

#[async_trait]
pub trait WorkflowDecisions: Send + Sync {
    /// Park a `decision.human` step: wait, decision, reviewers and one notice per reviewer in
    /// one transaction. A configuration failure fails the run unrouted; nothing parks.
    async fn park_decision(
        &self,
        scope: ActivationRequest,
        notices: &DecisionNotices,
    ) -> AppResult<Option<ParkedWorkflow>>;
    /// The first valid authorized submission settles the decision and commits its continuation.
    async fn submit_decision(&self, command: SubmitDecision) -> AppResult<DecisionSubmission>;
    async fn add_decision_comment(&self, command: AddDecisionComment)
    -> AppResult<DecisionComment>;
    async fn read_decision(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        decision: DecisionId,
    ) -> AppResult<DecisionView>;
}

/// The frozen assignment facts of one decision execution.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DecisionSpecification {
    /// Principal and literal role selectors, in declared order.
    pub reviewers: Vec<super::reviewers::ReviewerSelector>,
    pub reviewers_follow_role: bool,
    pub deadline: DateTime<Utc>,
    pub proposal_digest: String,
    pub choices: Vec<String>,
    pub feedback_required: Vec<String>,
}

pub(crate) fn specification(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
) -> AppResult<DecisionSpecification> {
    let step = bundle
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&activation.step)
        .ok_or_else(invalid)?;
    if step.step_type.as_str() != "decision.human" {
        return Err(invalid());
    }
    let (reviewers, deadline) = reviewer_deadline(&activation.inputs)?;
    let proposal = activation.inputs.get("proposal").ok_or_else(invalid)?;
    let choices = match &step.routes {
        crate::domain::workflow::Routes::Choices(routes) => routes
            .iter()
            .map(|(choice, _)| choice.as_str().to_owned())
            .collect(),
        _ => return Err(invalid()),
    };
    let feedback_required: Vec<String> = activation
        .inputs
        .get("feedback_required")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| invalid())?
        .unwrap_or_default();
    Ok(DecisionSpecification {
        reviewers_follow_role: match step.inputs.get("reviewers_follow_role") {
            None => false,
            Some(crate::domain::workflow::Binding::Literal(Value::Bool(follow))) => *follow,
            _ => return Err(invalid()),
        },
        reviewers,
        deadline,
        proposal_digest: hex_digest(proposal)?,
        choices,
        feedback_required,
    })
}

/// Validate a submission into the step's completion without settling anything. The choice must
/// be declared; `{choice, data, feedback}` must satisfy the step's output contract (data
/// schema, feedback rules and lengths) and the run's context limits (05-D2 §7.2).
pub(crate) fn reviewer_deadline(
    inputs: &Value,
) -> AppResult<(Vec<super::reviewers::ReviewerSelector>, DateTime<Utc>)> {
    let deadline = inputs
        .get("deadline")
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .ok_or_else(invalid)?
        .with_timezone(&Utc);
    let reviewers =
        super::reviewers::parse_reviewers(inputs.get("reviewers").ok_or_else(invalid)?)?;
    Ok((reviewers, deadline))
}

pub(crate) fn prepare_submission(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
    command: &SubmitDecision,
) -> AppResult<PureCompletion> {
    prepare_business_choice(
        bundle,
        activation,
        &command.choice,
        &command.feedback,
        &command.data,
    )
}

pub(crate) fn prepare_business_choice(
    bundle: &PublishedBundle,
    activation: &ActivatedExecution,
    choice: &str,
    feedback: &str,
    data: &Value,
) -> AppResult<PureCompletion> {
    let choice = ChoiceName::parse(choice)
        .map_err(|_| AppError::BadRequest("Unknown decision choice".into()))?;
    let output = json!({"choice":choice.as_str(),"data":data,"feedback":feedback});
    validate_context_value(&output, bundle.compiled().graph().context_limits())
        .map_err(|_| AppError::BadRequest("Decision submission exceeds context limits".into()))?;
    validate_completion(bundle, activation, output, RouteSelection::Choice(choice))
}

/// Canonical SHA-256: object keys sorted at every depth, so a digest names content, not order.
pub(crate) fn hex_digest(value: &Value) -> AppResult<String> {
    let value = super::canonical::context(value)?;
    super::canonical::digest(&value)
}

/// One reviewer's notice, as the park transaction resolved it.
#[derive(Debug, Clone)]
pub(crate) struct DecisionNotice<'a> {
    pub company: Uuid,
    pub decision: Uuid,
    pub principal: Uuid,
    pub recipient: EmailAddress,
    pub correlation: Uuid,
    pub workflow_title: &'a str,
    pub step: &'a StepId,
    pub company_label: &'a str,
    pub deadline: DateTime<Utc>,
}

/// Chat approval card input resolved at `decision.human` park time (D1).
#[derive(Debug, Clone)]
pub(crate) struct DecisionChatCard<'a> {
    pub company: Uuid,
    pub target: AddressTarget,
    pub decision: Uuid,
    pub proposal_digest: &'a str,
    pub correlation: Uuid,
    pub workflow_title: &'a str,
    pub step: &'a StepId,
    pub company_label: &'a str,
    pub deadline: DateTime<Utc>,
    pub choices: &'a [String],
    pub feedback_required: &'a [String],
    pub transport: TransportKind,
    pub installation_id: InstallationId,
    pub binding_id: ChannelBindingId,
    pub external_endpoint_key: ExternalEndpointKey,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub conversation_kind: Option<ExternalConversationKind>,
}

/// Pending prompt metadata written beside `message_deliveries` so `complete_part` and
/// `settle_unknown_part` record `interactive_prompt_deliveries` once part 0 is delivered (D2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingInteractivePrompt {
    pub delivery_id: DeliveryId,
    pub company_id: Uuid,
    pub prompt_id: InteractivePromptId,
    pub binding_id: ChannelBindingId,
    pub transport: TransportKind,
    pub prompt_kind: InteractivePromptKind,
    pub decision_binding: InteractiveDecisionBinding,
    pub external_thread_key: Option<ExternalThreadKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComposedDecisionChatCard {
    pub delivery: NewBindingNotificationDelivery,
    pub pending_prompt: PendingInteractivePrompt,
}

/// Narrow metadata-only catalog lookup for `integration.request_connect` card prompts.
/// Never touches credential storage or private vault ports.
pub trait IntegrationCardAppCatalog: Send + Sync {
    fn resolve_connect_app(&self, app_slug: &str) -> Option<String>;
    fn connect_scopes(&self, app_slug: &str) -> Option<Vec<String>>;
}

/// Pure default lookup covering built-in first-party manifests and static secret apps when a
/// test constructs `DecisionNotices` without wiring a custom catalog.
pub(crate) fn default_connect_app_display_name(app_slug: &str) -> Option<String> {
    match app_slug {
        "static-bearer" => return Some("Bearer Token".to_string()),
        "static-api-key" => return Some("API Key".to_string()),
        _ => {}
    }
    if let Ok(manifests) = crate::application::integrations::manifests::builtin_manifests() {
        for manifest in manifests {
            if let Ok(apps) = manifest.apps() {
                for app in apps {
                    if app.id == app_slug {
                        return Some(app.display_name);
                    }
                }
            }
        }
    }
    None
}

/// External chat delivery input for an `integration.request_connect` or
/// `integration.request_secret` step (FXC-P02 D1).
#[derive(Debug, Clone)]
pub(crate) struct IntegrationCardChatDelivery<'a> {
    pub company: Uuid,
    pub execution: Uuid,
    pub target: AddressTarget,
    pub correlation: Uuid,
    pub prompt: &'a InteractivePrompt,
    pub transport: TransportKind,
    pub installation_id: InstallationId,
    pub binding_id: ChannelBindingId,
    pub external_endpoint_key: ExternalEndpointKey,
    pub external_thread_key: Option<ExternalThreadKey>,
    pub conversation_kind: Option<ExternalConversationKind>,
}

/// Renders member notices for the existing delivery engine (05-D2 §10). Pure: no I/O, so the
/// park transaction can call it. The link is a page reference, never a credential.
#[derive(Clone)]
pub struct DecisionNotices {
    deliveries: DeliveryComposer,
    public_base_url: String,
    from: String,
    subject_prefix: String,
    app_catalog: Option<std::sync::Arc<dyn IntegrationCardAppCatalog>>,
    delivery_wakeups: Option<std::sync::Arc<tokio::sync::Notify>>,
}
impl DecisionNotices {
    /// `public_base_url` is `AppConfig::public_base_url()`; `app_domain` is `APP_DOMAIN_NAME`.
    pub fn new(deliveries: DeliveryComposer, public_base_url: &str, app_domain: &str) -> Self {
        Self {
            deliveries,
            public_base_url: public_base_url.trim_end_matches('/').to_string(),
            from: format!("notifications@{app_domain}"),
            subject_prefix: "Review requested".into(),
            app_catalog: None,
            delivery_wakeups: None,
        }
    }

    /// Attach a read-only app display-name catalog for `integration.request_connect` validation.
    pub fn with_app_catalog(
        mut self,
        catalog: std::sync::Arc<dyn IntegrationCardAppCatalog>,
    ) -> Self {
        self.app_catalog = Some(catalog);
        self
    }

    /// Attach the shared delivery-worker wakeup signal so parked external cards wake delivery
    /// immediately after the park transaction commits.
    pub fn with_delivery_wakeups(mut self, wakeups: std::sync::Arc<tokio::sync::Notify>) -> Self {
        self.delivery_wakeups = Some(wakeups);
        self
    }

    pub(crate) fn resolve_connect_app(&self, app_slug: &str) -> Option<String> {
        match &self.app_catalog {
            Some(catalog) => catalog.resolve_connect_app(app_slug),
            None => default_connect_app_display_name(app_slug),
        }
    }

    pub(crate) fn connect_scopes(
        &self,
        app: &crate::domain::integrations::AppId,
    ) -> Option<Vec<String>> {
        if let Some(catalog) = &self.app_catalog {
            return catalog.connect_scopes(app.as_str());
        }
        let manifest = crate::application::integrations::manifests::builtin_manifests()
            .ok()?
            .iter()
            .flat_map(|manifest| manifest.apps().into_iter().flatten())
            .find(|manifest| manifest.id == app.as_str())?;
        Some(
            manifest
                .oauth
                .as_ref()?
                .requested_scopes(manifest.capabilities.iter().map(String::as_str)),
        )
    }

    pub(crate) fn notify_delivery_wakeup(&self) {
        if let Some(wakeups) = &self.delivery_wakeups {
            wakeups.notify_one();
        }
    }

    /// A composer whose subject cannot render, for the deterministic-failure path.
    #[cfg(test)]
    pub(crate) fn unrenderable(mut self) -> Self {
        self.subject_prefix = "x".repeat(4096);
        self
    }

    /// The prefix the reviewer row's provenance trigger requires (05-D3 §3.1).
    pub(crate) fn expected_key_prefix(decision: Uuid, principal: Uuid) -> String {
        format!("notification:workflow-decision:{decision}:principal:{principal}:")
    }

    /// A deterministic failure (unrenderable content, or a key the trigger cannot prove because
    /// a long address made `delivery_key` hash it) is `BadRequest`: the reviewer cannot be given a
    /// provable notice, and the park settles `decision.reviewer_unavailable` (05-D4 §2).
    pub(crate) fn compose(&self, notice: &DecisionNotice<'_>) -> AppResult<NewStandaloneDelivery> {
        let subject = format!(
            "{}: {} / {}",
            self.subject_prefix, notice.workflow_title, notice.step
        );
        let body = format!(
            "A workflow decision is waiting for your review in {}.\n\nDeadline: {}\nDecision: {}\n\nOpen it: {}/ui/workflow-decisions/{}",
            notice.company_label,
            notice.deadline.to_rfc3339(),
            notice.decision,
            self.public_base_url,
            notice.decision,
        );
        let content = CanonicalContent::parse(subject, body)
            .map_err(|_| AppError::BadRequest("Decision notice cannot be rendered".into()))?;
        let delivery = self
            .deliveries
            .compose_standalone(StandaloneDeliveryRequest {
                company_id: notice.company,
                correlation_id: notice.correlation.into(),
                purpose: DeliveryPurpose::Notification,
                source_key: format!(
                    "workflow-decision:{}:principal:{}",
                    notice.decision, notice.principal
                ),
                content: &content,
                context: DeliveryContext::Email(EmailDeliveryContext {
                    from: self.from.clone().into(),
                    from_name: Some("Mail Agents".into()),
                    recipient_to: notice.recipient.clone(),
                    recipients_cc: Vec::new(),
                    threading: EmailThreading::Standalone,
                    relay: None,
                }),
            })?;
        if !delivery
            .idempotency_key
            .as_str()
            .starts_with(&Self::expected_key_prefix(
                notice.decision,
                notice.principal,
            ))
        {
            return Err(AppError::BadRequest(
                "Decision notice key cannot be proven".into(),
            ));
        }
        Ok(delivery)
    }

    /// Composes one interactive approval card delivery for a `decision.human` step originating
    /// from an active chat binding (FXC-P01 D1). Pure and I/O-free; never embeds `proposal`
    /// contents so chat readers cannot bypass `workflow_runs.content_level`.
    pub(crate) fn compose_chat_card(
        &self,
        card: &DecisionChatCard<'_>,
    ) -> AppResult<ComposedDecisionChatCard> {
        let prompt_id = InteractivePromptId::random();
        let raw_title = format!(
            "{}: {} / {}",
            self.subject_prefix, card.workflow_title, card.step
        );
        let title = truncate_utf8_chars(&raw_title, MAX_INTERACTIVE_TITLE_BYTES);
        let summary_markdown = format!(
            "A workflow decision is waiting for your review in {}.\n\nDeadline: {}\nDecision: {}\n\nOpen it: {}/ui/workflow-decisions/{}",
            card.company_label,
            card.deadline.to_rfc3339(),
            card.decision,
            self.public_base_url,
            card.decision,
        );
        let metadata = vec![
            InteractiveMetadataPair::parse("Decision", card.decision.to_string())
                .map_err(|error| AppError::BadRequest(error.to_string()))?,
            InteractiveMetadataPair::parse("Step", card.step.as_str())
                .map_err(|error| AppError::BadRequest(error.to_string()))?,
            InteractiveMetadataPair::parse("Deadline", card.deadline.to_rfc3339())
                .map_err(|error| AppError::BadRequest(error.to_string()))?,
        ];
        let mut actions = Vec::new();
        for choice in card.choices.iter().take(MAX_INTERACTIVE_ACTIONS) {
            let style = match choice.as_str() {
                "approve" => InteractiveActionStyle::Primary,
                "reject" => InteractiveActionStyle::Danger,
                _ => InteractiveActionStyle::Secondary,
            };
            let confirm_required =
                choice == "request_changes" || card.feedback_required.iter().any(|c| c == choice);
            let label = humanize_choice_label(choice);
            actions.push(
                InteractiveAction::parse(choice.as_str(), label, style, confirm_required)
                    .map_err(|error| AppError::BadRequest(error.to_string()))?,
            );
        }
        let decision_binding =
            InteractiveDecisionBinding::parse(card.decision, 1, card.proposal_digest)
                .map_err(|error| AppError::BadRequest(error.to_string()))?;
        let prompt = InteractivePrompt::parse(
            prompt_id,
            InteractivePromptKind::HumanDecision,
            title.clone(),
            summary_markdown.clone(),
            metadata,
            actions,
            Some(decision_binding.clone()),
        )
        .map_err(|error| AppError::BadRequest(error.to_string()))?;

        let content = CanonicalContent::parse(title, summary_markdown)
            .map_err(|_| AppError::BadRequest("Decision chat card cannot be rendered".into()))?;
        let idempotency_key = DeliveryKey::parse(format!(
            "notification:workflow-decision:{}:card:{}",
            card.decision, card.binding_id
        ))
        .map_err(|error| AppError::Internal(format!("Invalid chat card delivery key: {error}")))?;
        let delivery_id = DeliveryId::random();
        let intent = DeliveryIntent {
            message_id: CanonicalMessageId::new(Uuid::nil()),
            source_binding_id: card.binding_id,
            destination: DeliveryDestination::Binding(card.binding_id),
            purpose: DeliveryPurpose::Notification,
            key: idempotency_key.clone(),
        };
        let correlation_id = CorrelationId::from(card.correlation);
        let envelope = DeliveryEnvelope::new(
            delivery_id,
            intent,
            card.transport,
            correlation_id,
            &content,
            DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: card.transport,
                installation_id: card.installation_id,
                binding_id: card.binding_id,
                external_endpoint_key: card.external_endpoint_key.clone(),
                external_thread_key: card.external_thread_key.clone(),
                reply_to_message_key: None,
                interactive_prompt: Some(prompt),
                card_refresh: None,
                author_label: None,
                conversation_kind: card.conversation_kind,
            })),
        )
        .map_err(|error| AppError::Internal(error.to_string()))?;
        let renderer = self.deliveries.renderer(card.transport)?;
        let parts = renderer.render(&envelope)?;
        let delivery = NewBindingNotificationDelivery {
            id: delivery_id,
            company_id: card.company,
            target: card.target,
            destination_binding_id: card.binding_id,
            correlation_id,
            transport: card.transport,
            idempotency_key,
            max_attempts: MAX_DELIVERY_ATTEMPTS,
            parts: NewDelivery::frozen_parts(parts)
                .map_err(|error| AppError::Internal(error.to_string()))?,
        };
        Ok(ComposedDecisionChatCard {
            delivery,
            pending_prompt: PendingInteractivePrompt {
                delivery_id,
                company_id: card.company,
                prompt_id,
                binding_id: card.binding_id,
                transport: card.transport,
                prompt_kind: InteractivePromptKind::HumanDecision,
                decision_binding,
                external_thread_key: card.external_thread_key.clone(),
            },
        })
    }

    /// Composes one Slack or Teams DM card delivery for an `integration.request_connect` or
    /// `integration.request_secret` step (FXC-P02 D1). Pure and I/O-free; renders through the
    /// transport's `SlackRenderer` / `TeamsRenderer` so `action_url` is joined with `APP_DOMAIN_NAME`.
    pub(crate) fn compose_integration_card_delivery(
        &self,
        card: &IntegrationCardChatDelivery<'_>,
    ) -> AppResult<NewBindingNotificationDelivery> {
        let content = CanonicalContent::parse(
            card.prompt.title.clone(),
            card.prompt.summary_markdown.clone(),
        )
        .map_err(|_| AppError::BadRequest("Integration card cannot be rendered".into()))?;
        let idempotency_key = DeliveryKey::parse(format!(
            "notification:integration-card:{}:{}",
            card.execution, card.binding_id
        ))
        .map_err(|error| {
            AppError::Internal(format!("Invalid integration card delivery key: {error}"))
        })?;
        let delivery_id = DeliveryId::random();
        let intent = DeliveryIntent {
            message_id: CanonicalMessageId::new(Uuid::nil()),
            source_binding_id: card.binding_id,
            destination: DeliveryDestination::Binding(card.binding_id),
            purpose: DeliveryPurpose::Notification,
            key: idempotency_key.clone(),
        };
        let correlation_id = CorrelationId::from(card.correlation);
        let envelope = DeliveryEnvelope::new(
            delivery_id,
            intent,
            card.transport,
            correlation_id,
            &content,
            DeliveryContext::Chat(Box::new(ChatDeliveryContext {
                transport: card.transport,
                installation_id: card.installation_id,
                binding_id: card.binding_id,
                external_endpoint_key: card.external_endpoint_key.clone(),
                external_thread_key: card.external_thread_key.clone(),
                reply_to_message_key: None,
                interactive_prompt: Some(card.prompt.clone()),
                card_refresh: None,
                author_label: None,
                conversation_kind: card.conversation_kind,
            })),
        )
        .map_err(|error| AppError::Internal(error.to_string()))?;
        let renderer = self.deliveries.renderer(card.transport)?;
        let parts = renderer.render(&envelope)?;
        Ok(NewBindingNotificationDelivery {
            id: delivery_id,
            company_id: card.company,
            target: card.target,
            destination_binding_id: card.binding_id,
            correlation_id,
            transport: card.transport,
            idempotency_key,
            max_attempts: MAX_DELIVERY_ATTEMPTS,
            parts: NewDelivery::frozen_parts(parts)
                .map_err(|error| AppError::Internal(error.to_string()))?,
        })
    }
}

fn humanize_choice_label(choice: &str) -> String {
    let mut words = choice
        .split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if let Some(first) = words.first_mut() {
        let mut chars = first.chars();
        if let Some(c) = chars.next() {
            *first = format!("{}{}", c.to_uppercase(), chars.as_str());
        }
    }
    let joined = words.join(" ");
    let raw = if joined.is_empty() {
        choice.to_string()
    } else {
        joined
    };
    truncate_utf8_chars(
        &raw,
        crate::entities::transport::MAX_INTERACTIVE_ACTION_LABEL_BYTES,
    )
}

fn truncate_utf8_chars(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].trim_end().to_string()
}

fn invalid() -> AppError {
    AppError::BadRequest("Invalid workflow decision".into())
}

impl DecisionView {
    pub fn project(&mut self, visibility: crate::application::knowledge::PayloadVisibility) {
        if visibility.is_visible() {
            return;
        }
        self.payload_restricted = true;
        self.can_submit = false;
        self.proposal = Value::Null;
        self.artifact_digest.clear();
        self.data_schema = None;
        self.feedback_required.clear();
        self.choices.clear();
        self.submission = None;
        self.comments.clear();
        self.teach_options = None;
        for entry in &mut self.history {
            entry.redact_payload();
        }
    }
}
impl DecisionHistoryEntry {
    pub fn redact_payload(&mut self) {
        self.payload_restricted = true;
        self.artifact_digest.clear();
        self.choice = None;
        self.feedback = None;
    }
}
