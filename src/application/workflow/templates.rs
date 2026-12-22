//! Workflow templates and their independent draft copies.
//!
//! Shipped templates are an immutable catalogue compiled into the server; operators cannot
//! distribute or edit one. A company also keeps its own templates (`company`), saved from its
//! published versions by owners and admins. Copying either kind inserts a revision-1 draft through
//! production storage; publishing the copy and granting its resources are separate commands.
mod agent_workflow;
mod catalogue;
mod company;
mod contracts;
pub use agent_workflow::*;
pub use catalogue::*;
pub use company::*;
pub use contracts::*;

use super::compiler::{SourceDecoder, rebase_workflow_id};
use super::{RelatedAssociation, WorkflowAuthorization, WorkflowOperation};
use crate::application::app_error::AppError;
use async_trait::async_trait;

/// Atomically insert the entire draft, never upsert. Implementations must check
/// current owner/admin membership for the included actor and company in the same
/// durable transaction, returning NotFound on revocation and Conflict on any
/// destination identity collision. No partial source/metadata/origin writes.
/// `PostgresPersistence` is the production storage; there is no default implementation.
#[async_trait]
pub trait WorkflowDraftCopies: Send + Sync {
    async fn insert_copy(&self, copy: PreparedTemplateCopy) -> Result<(), AppError>;
}

pub struct TemplateCopyService<A, P, D> {
    authorization: A,
    persistence: P,
    decoder: D,
}
impl<A, P, D> TemplateCopyService<A, P, D>
where
    A: WorkflowAuthorization,
    P: WorkflowDraftCopies,
    D: SourceDecoder,
{
    pub fn new(authorization: A, persistence: P, decoder: D) -> Self {
        Self {
            authorization,
            persistence,
            decoder,
        }
    }

    pub async fn copy(
        &self,
        catalogue: &TemplateCatalogue,
        request: CopyTemplateRequest,
    ) -> Result<CompanyWorkflowDraft, TemplateError> {
        self.authorization
            .authorize(
                request.company,
                request.actor,
                RelatedAssociation::Company,
                WorkflowOperation::CopyTemplate(request.workflow),
            )
            .await?;
        let template = catalogue.selected(&request.template, request.revision)?;
        let source = rebase_workflow_id(&self.decoder, template.source(), request.workflow)?;
        let draft = CompanyWorkflowDraft::copied(&request, template, source);
        self.persistence
            .insert_copy(PreparedTemplateCopy::new(request.actor, draft.clone()))
            .await?;
        Ok(draft)
    }
}

#[cfg(test)]
#[path = "templates/tests.rs"]
mod tests;
