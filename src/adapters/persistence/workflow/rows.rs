use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredOrigin {
    format: u8,
    template: TemplateId,
    revision: u64,
    source_identity: String,
}
/// The shipped-template provenance a draft stores in `template_origin` (definitions and
/// versions). A company-template copy stores none here: see [`company_origin_columns`].
pub(super) fn origin_json(draft: &CompanyWorkflowDraft) -> AppResult<Option<Value>> {
    draft
        .origin()
        .and_then(DraftOrigin::shipped)
        .map(|origin| {
            serde_json::to_value(StoredOrigin {
                format: 1,
                template: origin.template().clone(),
                revision: origin.revision().get(),
                source_identity: origin.source_identity().as_str().into(),
            })
            .map_err(|_| invalid())
        })
        .transpose()
}

/// `(company_template_id, company_template_revision)` for a company-template copy; both `None`
/// otherwise. Only `workflow_definitions` stores them (D5).
pub(super) fn company_origin_columns(
    draft: &CompanyWorkflowDraft,
) -> AppResult<(Option<Uuid>, Option<i64>)> {
    match draft.origin().and_then(DraftOrigin::company) {
        Some(origin) => Ok((
            Some(origin.template().as_uuid()),
            Some(revision(origin.revision().get())?),
        )),
        None => Ok((None, None)),
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct DraftRow {
    pub company_id: Uuid,
    pub workflow_id: Uuid,
    pub revision: i64,
    pub title: String,
    pub description: String,
    pub source: String,
    pub template_origin: Option<Value>,
    pub archived: bool,
    pub company_template_id: Option<Uuid>,
    pub company_template_revision: Option<i64>,
}
impl DraftRow {
    pub fn restore(self) -> AppResult<DraftState> {
        let shipped = self
            .template_origin
            .map(|value| {
                let origin: StoredOrigin = serde_json::from_value(value).map_err(|_| invalid())?;
                if origin.format != 1 {
                    return Err(invalid());
                }
                TemplateOrigin::restore(
                    origin.template,
                    TemplateRevision::new(origin.revision).ok_or_else(invalid)?,
                    origin.source_identity,
                )
            })
            .transpose()?;
        let company = match (self.company_template_id, self.company_template_revision) {
            (None, None) => None,
            (Some(template), Some(revision)) => Some(CompanyTemplateOrigin::new(
                CompanyTemplateId::new(template),
                TemplateRevision::new(u64::try_from(revision).map_err(|_| invalid())?)
                    .ok_or_else(invalid)?,
            )),
            _ => return Err(invalid()),
        };
        let origin = match (shipped, company) {
            (None, None) => None,
            (Some(shipped), None) => Some(DraftOrigin::Shipped(shipped)),
            (None, Some(company)) => Some(DraftOrigin::Company(company)),
            (Some(_), Some(_)) => return Err(invalid()),
        };
        if self.title.trim().is_empty()
            || self.title.len() > MAX_TITLE_BYTES
            || self.description.len() > MAX_DESCRIPTION_BYTES
            || self.source.len() > compiler::MAX_SOURCE_BYTES
        {
            return Err(invalid());
        }
        Ok(DraftState {
            draft: CompanyWorkflowDraft::saved(
                CompanyId::new(self.company_id),
                WorkflowId::new(self.workflow_id),
                DraftRevision::new(u64::try_from(self.revision).map_err(|_| invalid())?)
                    .ok_or_else(invalid)?,
                DraftContent {
                    title: self.title,
                    description: self.description,
                    source: self.source,
                },
                origin,
            ),
            archived: self.archived,
        })
    }
}
pub(super) const DRAFT_COLUMNS: &str = "company_id, id AS workflow_id, revision, title, description, source, template_origin, archived, company_template_id, company_template_revision";

#[derive(sqlx::FromRow)]
pub(super) struct VersionRow {
    company_id: Uuid,
    workflow_id: Uuid,
    id: Uuid,
    draft_revision: i64,
    command_key: String,
    actor_id: Uuid,
    title: String,
    description: String,
    source: String,
    template_origin: Option<Value>,
    bundle: Vec<u8>,
    content_hash: String,
    practice_moves: Value,
    google_tools: Value,
}
pub(super) const VERSION_COLUMNS: &str = "company_id, workflow_id, id, draft_revision, \
    command_key, actor_id, title, description, source, template_origin, bundle, content_hash, \
    practice_moves, google_tools";

pub(super) fn project_google_tools(
    bundle: &crate::application::workflow::publication::PublishedBundle,
) -> AppResult<Value> {
    serde_json::to_value(&bundle.snapshots().google_tools).map_err(|_| invalid())
}
impl VersionRow {
    pub fn restore(self) -> AppResult<PublishedCommand> {
        let bundle = restore_bundle(
            &self.bundle,
            &crate::adapters::workflow_source::WorkflowSourceDecoder,
        )?;
        let definition = bundle.compiled().graph().definition();
        if bundle.company_id().as_uuid() != self.company_id
            || definition.workflow_id.as_uuid() != self.workflow_id
            || definition.version_id.as_uuid() != self.id
            || bundle.content_hash().as_str() != self.content_hash
            || bundle.compiled().source() != self.source
            || self.google_tools != project_google_tools(&bundle)?
        {
            return Err(invalid());
        }
        let draft = DraftRow {
            company_id: self.company_id,
            workflow_id: self.workflow_id,
            revision: self.draft_revision,
            title: self.title,
            description: self.description,
            source: self.source,
            template_origin: self.template_origin,
            archived: false,
            // A version keeps only shipped provenance (D5): nothing decides by a version's origin.
            company_template_id: None,
            company_template_revision: None,
        }
        .restore()?
        .draft;
        let practice_moves: Vec<crate::application::workflow::lifecycle::PracticeMove> =
            serde_json::from_value(self.practice_moves).map_err(|_| invalid())?;
        Ok(PublishedCommand {
            request: PublishDraft {
                target: DefinitionTarget {
                    company: draft.company(),
                    workflow: draft.workflow(),
                    actor: WorkflowActor::authenticated(self.actor_id).map_err(|_| invalid())?,
                },
                expected: draft.revision(),
                version: VersionId::new(self.id),
                key: IdempotencyKey::parse(self.command_key).map_err(|_| invalid())?,
                practice_moves,
            },
            draft,
            bundle,
            selections: Default::default(),
        })
    }
}
