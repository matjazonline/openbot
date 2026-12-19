use super::contracts::{SourceIdentity, TemplateError};
use crate::application::workflow::{
    compiler::{MAX_SOURCE_BYTES, SourceDecoder, SourceEncoder, rebase_workflow_id},
    provisioning::ReplyMode,
    registry::{self, CatalogueFacts},
};
use crate::domain::workflow::{TemplateId, TemplateRevision, VersionId, WorkflowId};
use std::collections::{BTreeMap, BTreeSet};

/// The shipped reply-mode templates (p08 D2.5); each has one `agent.run` step, `draft`.
pub const AUTONOMOUS_RESPONSE: &str = "autonomous-response";
pub const REVIEWED_SUPPORT: &str = "reviewed-support";
/// The unit lead's response (plan 10, README decision 8): the nearest lead agent answers.
pub const ROLE_LEAD_RESPONSE: &str = "role-lead-response";
/// A goal's procedure: the lead plans, the deciding sponsor approves, the lead dispatches.
pub const GOAL_PLAN_APPROVE_DISPATCH: &str = "goal-plan-approve-dispatch";
/// A department's feedback-learning analysis pass (plan/.archive/feedback-learning 03).
pub const LEARNING_REVIEW: &str = "learning-review";
const ROLE_LEAD_RESPONSE_SOURCE: &str = include_str!("role-lead-response.yaml");
const GOAL_PLAN_APPROVE_DISPATCH_SOURCE: &str = include_str!("goal-plan-approve-dispatch.yaml");
pub const LEARNING_REVIEW_SOURCE: &str = include_str!("learning-review.yaml");
/// The `agent.run` step of every shipped reply-mode template.
pub const REPLY_AGENT_STEP: &str = "draft";
/// The agent base every agent channel's workflow is composed from: the autonomous template.
pub const AGENT_BASE_SOURCE: &str = include_str!("../fixtures/autonomous-response.yaml");
/// The reviewed template's own root identity; it is composed from the base, which has another.
const REVIEWED_SUPPORT_WORKFLOW: uuid::Uuid = uuid::Uuid::from_u128(1);

pub const MAX_TEMPLATES: usize = 64;
pub const MAX_TITLE_BYTES: usize = 256;
pub const MAX_DESCRIPTION_BYTES: usize = 4096;
pub const MAX_CATALOGUE_BYTES: usize = 2 * 1024 * 1024;

/// Borrowed trusted assembly input. The complete list is preflighted before any
/// decoder/compiler work or owned entry allocation. Facts are illustrative only.
pub struct TemplateOffer<'a> {
    pub id: TemplateId,
    pub revision: TemplateRevision,
    pub title: &'a str,
    pub description: &'a str,
    pub source: &'a str,
    pub facts: &'a CatalogueFacts,
    pub dependencies: &'a BTreeMap<WorkflowId, BTreeSet<WorkflowId>>,
}

pub struct WorkflowTemplate {
    id: TemplateId,
    revision: TemplateRevision,
    title: String,
    description: String,
    source: String,
    source_identity: SourceIdentity,
    validation_identity: TemplateValidationIdentity,
    /// The roles its steps need filled from the desk's unit chain (plan 10 p04, gate r2.4).
    requirements: Vec<crate::application::workflow::roles::RoleRequirement>,
    /// Resource slots declared by this template that a binding must supply.
    resource_requirements: Vec<crate::domain::workflow::ResourceRequirement>,
}
/// Compiler-produced identity of the offered source plus its illustrative facts.
/// This is never the compiled identity of a rebased company draft.
pub struct TemplateValidationIdentity(String);
impl TemplateValidationIdentity {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl WorkflowTemplate {
    pub fn id(&self) -> &TemplateId {
        &self.id
    }
    pub fn revision(&self) -> TemplateRevision {
        self.revision
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn description(&self) -> &str {
        &self.description
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub fn requirements(&self) -> &[crate::application::workflow::roles::RoleRequirement] {
        &self.requirements
    }
    pub fn resource_requirements(&self) -> &[crate::domain::workflow::ResourceRequirement] {
        &self.resource_requirements
    }
    pub fn source_identity(&self) -> &SourceIdentity {
        &self.source_identity
    }
    pub fn validation_identity(&self) -> &TemplateValidationIdentity {
        &self.validation_identity
    }
}

/// Composition-time immutable snapshot. Future operator ingress must enforce
/// account/config operator policy before building it. Distribution is not wired.
/// Replacing this catalogue never changes previously copied company drafts.
pub struct TemplateCatalogue {
    entries: Vec<WorkflowTemplate>,
    managed_learning: Option<WorkflowTemplate>,
}
impl TemplateCatalogue {
    pub fn build(
        offers: &[TemplateOffer<'_>],
        decoder: &impl SourceDecoder,
    ) -> Result<Self, TemplateError> {
        preflight(offers)?;
        let mut entries = Vec::with_capacity(offers.len());
        for offer in offers {
            let compiled = registry::compile(
                decoder.decode(offer.source)?,
                VersionId::new(uuid::Uuid::nil()),
                offer.facts,
                offer.dependencies,
            )?;
            if compiled.graph().definition().workflow_id.as_uuid().is_nil() {
                return Err(crate::application::workflow::compiler::Diagnostic::at(
                    "template.identity",
                    "Template root workflow identity must be non-nil",
                    "/workflow_id",
                    compiled.source_map()["/workflow_id"],
                )
                .into());
            }
            entries.push(WorkflowTemplate {
                id: offer.id.clone(),
                revision: offer.revision,
                title: offer.title.into(),
                description: offer.description.into(),
                source: offer.source.into(),
                source_identity: SourceIdentity::of(offer.source),
                validation_identity: TemplateValidationIdentity(compiled.content_hash().into()),
                requirements: crate::application::workflow::roles::role_requirements(&compiled)
                    .collect(),
                resource_requirements: compiled.graph().definition().resources.clone(),
            });
        }
        Ok(Self {
            entries,
            managed_learning: None,
        })
    }
    /// The templates this deployment ships (p08 D-5, D2.5): the two reply modes an assistant
    /// channel is provisioned on, both composed from the agent base, and the two role-based
    /// procedures (plan 10, README decision 8). Validated once at composition; a template that
    /// does not compile stops startup.
    pub fn shipped(decoder: &(impl SourceDecoder + SourceEncoder)) -> Result<Self, TemplateError> {
        let reviewed = ReplyMode::Reviewed
            .agent_workflow()
            .compose(decoder, AGENT_BASE_SOURCE)
            .and_then(|source| decoder.encode(&source))
            .and_then(|source| {
                rebase_workflow_id(decoder, &source, WorkflowId::new(REVIEWED_SUPPORT_WORKFLOW))
            })?;
        let sources: [&str; 5] = [
            AGENT_BASE_SOURCE,
            &reviewed,
            ROLE_LEAD_RESPONSE_SOURCE,
            GOAL_PLAN_APPROVE_DISPATCH_SOURCE,
            LEARNING_REVIEW_SOURCE,
        ];
        let facts = CatalogueFacts::default();
        // Each is a root with no children or workflow tools.
        let mut dependencies = BTreeMap::new();
        for source in sources {
            let workflow = crate::application::workflow::compiler::parse_workflow(
                &decoder.decode(source)?,
                VersionId::new(uuid::Uuid::nil()),
            )?
            .definition
            .workflow_id;
            dependencies.insert(workflow, BTreeSet::new());
        }
        let offer = |id: &str, revision, title: &'static str, description: &'static str, source| {
            Ok::<_, TemplateError>(TemplateOffer {
                id: TemplateId::parse(id).map_err(|_| TemplateError::Limit("template id"))?,
                revision: TemplateRevision::new(revision).expect("current template revision"),
                title,
                description,
                source,
                facts: &facts,
                dependencies: &dependencies,
            })
        };
        let mut catalogue = Self::build(
            &[
                offer(
                    AUTONOMOUS_RESPONSE,
                    2,
                    "Autonomous response",
                    "The agent returns a typed answer; the channel's designated responder publishes the automatic final reply.",
                    sources[0],
                )?,
                offer(
                    REVIEWED_SUPPORT,
                    2,
                    "Reviewed response",
                    "A reviewer approves or edits the agent's answer before automatic publication; rejection completes without a reply.",
                    sources[1],
                )?,
                offer(
                    ROLE_LEAD_RESPONSE,
                    1,
                    "Lead response",
                    "The desk's unit lead answers: the nearest lead agent up the unit chain drafts the reply from the message and its history.",
                    sources[2],
                )?,
                offer(
                    GOAL_PLAN_APPROVE_DISPATCH,
                    1,
                    "Goal plan, approve, dispatch",
                    "For a goal's desk: the lead plans, the deciding sponsor approves, and the lead dispatches the work to department desks (its agent needs the desk-call tool).",
                    sources[3],
                )?,
                offer(
                    LEARNING_REVIEW,
                    1,
                    "Learning analysis pass",
                    "Scheduled per-department pass that gathers pending feedback signals, proposes scoped learning updates, auto-applies eligible changes, and routes the rest to human review.",
                    sources[4],
                )?,
            ],
            decoder,
        )?;
        let managed = catalogue
            .entries
            .iter()
            .position(|entry| entry.id.as_str() == LEARNING_REVIEW)
            .ok_or(TemplateError::Missing)?;
        catalogue.managed_learning = Some(catalogue.entries.remove(managed));
        Ok(catalogue)
    }
    pub fn entries(&self) -> &[WorkflowTemplate] {
        &self.entries
    }
    /// The shipped template with this id, at whatever revision the catalogue holds.
    pub fn template(&self, id: &str) -> Option<&WorkflowTemplate> {
        self.entries
            .iter()
            .chain(self.managed_learning.iter())
            .find(|entry| entry.id.as_str() == id)
    }
    pub(super) fn selected(
        &self,
        id: &TemplateId,
        revision: TemplateRevision,
    ) -> Result<&WorkflowTemplate, TemplateError> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.id == *id)
            .ok_or(TemplateError::Missing)?;
        if entry.revision != revision {
            return Err(TemplateError::StaleRevision);
        }
        Ok(entry)
    }
}
fn preflight(offers: &[TemplateOffer<'_>]) -> Result<(), TemplateError> {
    if offers.len() > MAX_TEMPLATES {
        return Err(TemplateError::Limit("template count"));
    }
    let mut remaining = MAX_CATALOGUE_BYTES;
    let mut ids = BTreeSet::new();
    for offer in offers {
        if offer.title.is_empty() || offer.title.len() > MAX_TITLE_BYTES {
            return Err(TemplateError::Limit("template title bytes"));
        }
        if offer.description.len() > MAX_DESCRIPTION_BYTES {
            return Err(TemplateError::Limit("template description bytes"));
        }
        if offer.source.len() > MAX_SOURCE_BYTES {
            return Err(TemplateError::Limit("template source bytes"));
        }
        for size in [
            offer.id.as_str().len(),
            std::mem::size_of::<u64>(),
            offer.title.len(),
            offer.description.len(),
            offer.source.len(),
        ] {
            remaining = remaining
                .checked_sub(size)
                .ok_or(TemplateError::Limit("aggregate catalogue bytes"))?;
        }
        if !ids.insert(&offer.id) {
            return Err(TemplateError::Duplicate(offer.id.clone()));
        }
    }
    Ok(())
}
