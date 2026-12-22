//! A company's own workflow templates (plan company-workflow-templates, D1–D10).
//!
//! Owners and admins save a published version's title, description and source as a template, its
//! root `workflow_id` rebased to the template's own id, so the template does not depend on the
//! workflow it came from. Anyone who may create a workflow copies one into an independent draft
//! that records the template id and revision it came from. Every call authorizes before it reads;
//! every write rechecks the same authority under the company lock when it commits.
use super::{CompanyWorkflowDraft, TemplateError, TemplateOrigin};
use crate::application::app_error::AppError;
use crate::application::workflow::compiler::{SourceDecoder, rebase_workflow_id};
use crate::application::workflow::lifecycle::DraftContent;
use crate::application::workflow::{
    RelatedAssociation, WorkflowActor, WorkflowAuthorization, WorkflowOperation,
};
use crate::domain::workflow::{
    CompanyId, CompanyTemplateId, DraftRevision, TemplateRevision, VersionId, WorkflowId,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};

/// At most this many templates per company (D7), counted under the company lock.
pub const MAX_COMPANY_TEMPLATES: usize = 64;

/// A stale `expected_revision` or copy revision (D4).
pub fn stale_company_template() -> AppError {
    AppError::Conflict("The template changed; reload it.".into())
}

/// The 65th template (D7).
pub fn company_template_limit() -> AppError {
    AppError::Conflict(format!(
        "This company already has {MAX_COMPANY_TEMPLATES} workflow templates. Delete one first."
    ))
}

/// The same answer `TemplateError::Missing` gives at the routes.
pub fn missing_company_template() -> AppError {
    AppError::NotFound("Workflow template not found".into())
}

fn missing_version() -> AppError {
    AppError::NotFound("Workflow version not found".into())
}

/// The company template a draft was copied from, at the revision it was copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompanyTemplateOrigin {
    template: CompanyTemplateId,
    revision: TemplateRevision,
}
impl CompanyTemplateOrigin {
    pub fn new(template: CompanyTemplateId, revision: TemplateRevision) -> Self {
        Self { template, revision }
    }
    pub fn template(self) -> CompanyTemplateId {
        self.template
    }
    pub fn revision(self) -> TemplateRevision {
        self.revision
    }
}

/// Where a copied draft came from (D5). Stored apart: a shipped copy in `template_origin`, a
/// company copy in its own columns, because every reader of `template_origin` means "a shipped
/// copy" by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftOrigin {
    Shipped(TemplateOrigin),
    Company(CompanyTemplateOrigin),
}
impl DraftOrigin {
    pub fn shipped(&self) -> Option<&TemplateOrigin> {
        match self {
            Self::Shipped(origin) => Some(origin),
            Self::Company(_) => None,
        }
    }
    pub fn company(&self) -> Option<CompanyTemplateOrigin> {
        match self {
            Self::Shipped(_) => None,
            Self::Company(origin) => Some(*origin),
        }
    }
}

/// A template as a list shows it: never its source, so a list stays small.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyTemplateSummary {
    pub id: CompanyTemplateId,
    pub revision: TemplateRevision,
    pub title: String,
    pub description: String,
    /// The version the current source came from.
    pub source_version: VersionId,
    /// That version as it was published, or `None` once the version is gone (an agent-owned
    /// workflow is deleted with its agent). The template itself does not depend on it (D2).
    pub saved_from: Option<SavedFrom>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The published version a template's source came from: immutable once published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFrom {
    pub workflow: WorkflowId,
    /// The version's own title and the draft revision it was published from.
    pub title: String,
    pub draft_revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyTemplate {
    pub summary: CompanyTemplateSummary,
    pub source: String,
}

/// A published version's content, as a save takes it.
pub struct PublishedVersionContent {
    pub workflow: WorkflowId,
    pub title: String,
    pub description: String,
    pub source: String,
}

/// A create's result: `created` is false when the key's template already existed (D6).
#[derive(Debug)]
pub struct SavedCompanyTemplate {
    pub template: CompanyTemplate,
    pub created: bool,
}

/// A copy's draft: `created` is false when the key's draft already existed (D6).
#[derive(Debug)]
pub struct CopiedCompanyTemplate {
    pub draft: CompanyWorkflowDraft,
    pub created: bool,
}

/// A save the service authorized, bounded and rebased. Only the service builds one.
// Sealed to this module within the crate (`#[non_exhaustive]` only seals across crates).
#[allow(clippy::manual_non_exhaustive)]
pub struct PreparedTemplateSave {
    pub actor: WorkflowActor,
    pub company: CompanyId,
    pub template: CompanyTemplateId,
    pub version: VersionId,
    /// The version's workflow, whose management the commit rechecks (D3).
    pub source_workflow: WorkflowId,
    pub title: String,
    pub description: String,
    pub source: String,
    _prepared: (),
}

/// A replacement source from another published version, rebased to the template's id.
pub struct ReplacedSource {
    pub version: VersionId,
    pub workflow: WorkflowId,
    pub source: String,
}

/// A metadata edit, or a metadata edit with a new source. Only the service builds one.
#[allow(clippy::manual_non_exhaustive)]
pub struct PreparedTemplateUpdate {
    pub actor: WorkflowActor,
    pub company: CompanyId,
    pub template: CompanyTemplateId,
    pub expected: TemplateRevision,
    pub title: String,
    pub description: String,
    pub source: Option<ReplacedSource>,
    _prepared: (),
}

/// A hard delete at `expected` (D10). Only the service builds one.
#[allow(clippy::manual_non_exhaustive)]
pub struct PreparedTemplateDelete {
    pub actor: WorkflowActor,
    pub company: CompanyId,
    pub template: CompanyTemplateId,
    pub expected: TemplateRevision,
    _prepared: (),
}

/// A copy's complete draft and the template incarnation it was read from. Only the service
/// builds one.
#[allow(clippy::manual_non_exhaustive)]
pub struct PreparedCompanyTemplateCopy {
    pub actor: WorkflowActor,
    pub origin: CompanyTemplateOrigin,
    /// The template row's `created_at`: with the revision it names the exact row the copy read,
    /// so a template deleted and created again under the same key fails the copy (F6).
    pub template_created_at: DateTime<Utc>,
    pub draft: CompanyWorkflowDraft,
    _prepared: (),
}

/// Storage for company templates. Every write rechecks the actor's authority inside the
/// management transaction and decides under the company lock; nothing has a default.
#[async_trait]
pub trait CompanyTemplates: Send + Sync {
    /// At most [`MAX_COMPANY_TEMPLATES`], ordered by title then id.
    async fn list_company_templates(
        &self,
        company: CompanyId,
    ) -> Result<Vec<CompanyTemplateSummary>, AppError>;
    async fn company_template(
        &self,
        company: CompanyId,
        template: CompanyTemplateId,
    ) -> Result<Option<CompanyTemplate>, AppError>;
    /// A published version's content; `None` when it is absent or a native MCP broker's (D3).
    async fn published_version_content(
        &self,
        company: CompanyId,
        version: VersionId,
    ) -> Result<Option<PublishedVersionContent>, AppError>;
    /// The draft at `workflow`, if any, to resolve a copy retry (D6).
    async fn keyed_copy_draft(
        &self,
        company: CompanyId,
        workflow: WorkflowId,
    ) -> Result<Option<CompanyWorkflowDraft>, AppError>;
    /// Owner/admin and source-workflow management rechecked; a key that already saved this
    /// version returns its template with `created: false`, another version is a conflict; the
    /// 65th template is a conflict.
    async fn insert_company_template(
        &self,
        save: PreparedTemplateSave,
    ) -> Result<SavedCompanyTemplate, AppError>;
    /// Owner/admin (and the new source's management) rechecked; a revision other than
    /// `expected` is a conflict, an absent template not found. Adds 1 to the revision.
    async fn update_company_template(
        &self,
        update: PreparedTemplateUpdate,
    ) -> Result<CompanyTemplate, AppError>;
    /// Owner/admin rechecked; the same conflict and not-found split as `update`.
    async fn delete_company_template(&self, delete: PreparedTemplateDelete)
    -> Result<(), AppError>;
    /// Definition creation rechecked; the template must still be the exact row the service
    /// read (absent: not found; changed: conflict). Inserts the draft and its `copied` event in
    /// the creating department; an identity collision is a conflict.
    async fn insert_company_template_copy(
        &self,
        copy: PreparedCompanyTemplateCopy,
    ) -> Result<(), AppError>;
}

pub struct CreateCompanyTemplate {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    /// The keyed identity the ingress derived (D6).
    pub template: CompanyTemplateId,
    pub version: VersionId,
    /// Defaults to the version's.
    pub title: Option<String>,
    /// Defaults to the version's.
    pub description: Option<String>,
}

pub struct UpdateCompanyTemplate {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub template: CompanyTemplateId,
    pub expected: TemplateRevision,
    pub title: String,
    pub description: String,
    /// Replace the source with this published version's.
    pub version: Option<VersionId>,
}

pub struct CopyCompanyTemplate {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub template: CompanyTemplateId,
    /// The revision the caller was shown; another is a conflict.
    pub revision: TemplateRevision,
    /// The keyed identity the ingress derived for the new draft (D6).
    pub workflow: WorkflowId,
}

pub struct CompanyTemplateService<A, P, D> {
    authorization: A,
    persistence: P,
    decoder: D,
}
impl<A, P, D> CompanyTemplateService<A, P, D>
where
    A: WorkflowAuthorization,
    P: CompanyTemplates,
    D: SourceDecoder,
{
    pub fn new(authorization: A, persistence: P, decoder: D) -> Self {
        Self {
            authorization,
            persistence,
            decoder,
        }
    }

    pub async fn list(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
    ) -> Result<Vec<CompanyTemplateSummary>, TemplateError> {
        self.authorize(company, actor, WorkflowOperation::ListManaged)
            .await?;
        Ok(self.persistence.list_company_templates(company).await?)
    }

    pub async fn read(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        template: CompanyTemplateId,
    ) -> Result<CompanyTemplate, TemplateError> {
        self.authorize(company, actor, WorkflowOperation::ListManaged)
            .await?;
        self.persistence
            .company_template(company, template)
            .await?
            .ok_or(TemplateError::Missing)
    }

    pub async fn create(
        &self,
        request: CreateCompanyTemplate,
    ) -> Result<SavedCompanyTemplate, TemplateError> {
        if request.template.as_uuid().is_nil() {
            return Err(AppError::BadRequest("A template identity is required".into()).into());
        }
        self.authorize(
            request.company,
            request.actor,
            WorkflowOperation::ManageTemplates,
        )
        .await?;
        let version = self
            .saved_version(request.company, request.actor, request.version)
            .await?;
        let content = self.rebased(
            DraftContent {
                title: request.title.unwrap_or(version.title),
                description: request.description.unwrap_or(version.description),
                source: version.source,
            },
            template_root(request.template),
        )?;
        Ok(self
            .persistence
            .insert_company_template(PreparedTemplateSave {
                actor: request.actor,
                company: request.company,
                template: request.template,
                version: request.version,
                source_workflow: version.workflow,
                title: content.title,
                description: content.description,
                source: content.source,
                _prepared: (),
            })
            .await?)
    }

    pub async fn update(
        &self,
        request: UpdateCompanyTemplate,
    ) -> Result<CompanyTemplate, TemplateError> {
        self.authorize(
            request.company,
            request.actor,
            WorkflowOperation::ManageTemplates,
        )
        .await?;
        let (content, source) = match request.version {
            None => {
                let content = DraftContent {
                    title: request.title,
                    description: request.description,
                    source: String::new(),
                };
                content.check()?;
                (content, None)
            }
            Some(version) => {
                let saved = self
                    .saved_version(request.company, request.actor, version)
                    .await?;
                let workflow = saved.workflow;
                let content = self.rebased(
                    DraftContent {
                        title: request.title,
                        description: request.description,
                        source: saved.source,
                    },
                    template_root(request.template),
                )?;
                let replaced = ReplacedSource {
                    version,
                    workflow,
                    source: content.source.clone(),
                };
                (content, Some(replaced))
            }
        };
        Ok(self
            .persistence
            .update_company_template(PreparedTemplateUpdate {
                actor: request.actor,
                company: request.company,
                template: request.template,
                expected: request.expected,
                title: content.title,
                description: content.description,
                source,
                _prepared: (),
            })
            .await?)
    }

    pub async fn delete(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        template: CompanyTemplateId,
        expected: TemplateRevision,
    ) -> Result<(), TemplateError> {
        self.authorize(company, actor, WorkflowOperation::ManageTemplates)
            .await?;
        Ok(self
            .persistence
            .delete_company_template(PreparedTemplateDelete {
                actor,
                company,
                template,
                expected,
                _prepared: (),
            })
            .await?)
    }

    /// Copy the template at the revision the caller was shown into a revision-1 draft at the
    /// keyed `workflow`. A retry of the key returns the draft it made, even after the template
    /// changed or was deleted (D6, gate r2 F2).
    pub async fn copy(
        &self,
        request: CopyCompanyTemplate,
    ) -> Result<CopiedCompanyTemplate, TemplateError> {
        if request.workflow.as_uuid().is_nil() {
            return Err(AppError::BadRequest("A workflow identity is required".into()).into());
        }
        // For an existing draft at the key this already requires managing it.
        self.authorize(
            request.company,
            request.actor,
            WorkflowOperation::CopyTemplate(request.workflow),
        )
        .await?;
        if let Some(copied) = self.replayed(&request).await? {
            return Ok(copied);
        }
        let template = self
            .persistence
            .company_template(request.company, request.template)
            .await?
            .ok_or(TemplateError::Missing)?;
        if template.summary.revision != request.revision {
            return Err(stale_company_template().into());
        }
        let source = rebase_workflow_id(&self.decoder, &template.source, request.workflow)?;
        let origin = CompanyTemplateOrigin::new(template.summary.id, template.summary.revision);
        let draft = CompanyWorkflowDraft::saved(
            request.company,
            request.workflow,
            DraftRevision::new(1).expect("initial draft revision"),
            DraftContent {
                title: template.summary.title,
                description: template.summary.description,
                source,
            },
            Some(DraftOrigin::Company(origin)),
        );
        let inserted = self
            .persistence
            .insert_company_template_copy(PreparedCompanyTemplateCopy {
                actor: request.actor,
                origin,
                template_created_at: template.summary.created_at,
                draft: draft.clone(),
                _prepared: (),
            })
            .await;
        match inserted {
            Ok(()) => Ok(CopiedCompanyTemplate {
                draft,
                created: true,
            }),
            // A concurrent retry of the key may have inserted the draft first.
            Err(AppError::Conflict(message)) => self
                .replayed(&request)
                .await?
                .ok_or_else(|| AppError::Conflict(message).into()),
            Err(error) => Err(error.into()),
        }
    }

    /// The draft an earlier copy with this key made: a copy of this template is the replay;
    /// any other draft under the key is a conflict.
    async fn replayed(
        &self,
        request: &CopyCompanyTemplate,
    ) -> Result<Option<CopiedCompanyTemplate>, TemplateError> {
        let Some(draft) = self
            .persistence
            .keyed_copy_draft(request.company, request.workflow)
            .await?
        else {
            return Ok(None);
        };
        match draft.origin().and_then(DraftOrigin::company) {
            Some(origin) if origin.template() == request.template => {
                Ok(Some(CopiedCompanyTemplate {
                    draft,
                    created: false,
                }))
            }
            _ => Err(AppError::Conflict(
                "This key already made another workflow draft; use a new key".into(),
            )
            .into()),
        }
    }

    /// A published version's title, description and source as a save would take them, for a
    /// form that offers to save it: only to owners and admins who manage its workflow (D1, D3).
    pub async fn saveable_version(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        version: VersionId,
    ) -> Result<PublishedVersionContent, TemplateError> {
        self.authorize(company, actor, WorkflowOperation::ManageTemplates)
            .await?;
        self.saved_version(company, actor, version).await
    }

    /// The published version a save takes its source from, once the actor is shown to manage
    /// its workflow (D3). Absent and broker-owned versions are not found.
    async fn saved_version(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        version: VersionId,
    ) -> Result<PublishedVersionContent, TemplateError> {
        let saved = self
            .persistence
            .published_version_content(company, version)
            .await?
            .ok_or_else(missing_version)?;
        self.authorize(
            company,
            actor,
            WorkflowOperation::ManageDefinition(saved.workflow),
        )
        .await?;
        Ok(saved)
    }

    /// Bounds first (the same check and limits as a definition draft, D7), then the source's
    /// root `workflow_id` rebased to `root` (D2). Never compiled again here.
    fn rebased(
        &self,
        content: DraftContent,
        root: WorkflowId,
    ) -> Result<DraftContent, TemplateError> {
        content.check()?;
        let source = rebase_workflow_id(&self.decoder, &content.source, root)?;
        Ok(DraftContent { source, ..content })
    }

    async fn authorize(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        operation: WorkflowOperation,
    ) -> Result<(), TemplateError> {
        Ok(self
            .authorization
            .authorize(company, actor, RelatedAssociation::Company, operation)
            .await?)
    }
}

/// A template's source names the template's own id as its root `workflow_id`.
fn template_root(template: CompanyTemplateId) -> WorkflowId {
    WorkflowId::new(template.as_uuid())
}
