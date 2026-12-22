//! A company's own workflow templates (plan company-workflow-templates, batch 2): listed and read
//! by any unit manager, saved from a published version, edited and deleted by owners and admins,
//! and copied by key into a new draft. Separate from the shipped catalogue's routes, whose ids
//! are names (D8). The service authorizes every call; these handlers only map requests.
use super::*;
use crate::application::workflow::IdempotencyKey;
use crate::application::workflow::templates::{
    CompanyTemplate, CompanyTemplateSummary, CopyCompanyTemplate, CreateCompanyTemplate,
    UpdateCompanyTemplate,
};
use crate::domain::workflow::{CompanyTemplateId, TemplateRevision, VersionId, WorkflowId};
use axum::extract::{Path, Query, State};
use serde::Deserialize;

pub(in crate::adapters::http::routes) fn summary_json(summary: &CompanyTemplateSummary) -> Value {
    json!({
        "template_id": summary.id.as_uuid(),
        "revision": summary.revision.get(),
        "title": summary.title,
        "description": summary.description,
        "source_workflow_id": summary.saved_from.as_ref().map(|saved| saved.workflow.as_uuid()),
        "source_version_id": summary.source_version.as_uuid(),
        "created_at": summary.created_at,
        "updated_at": summary.updated_at,
    })
}

fn template_json(template: &CompanyTemplate) -> Value {
    let mut value = summary_json(&template.summary);
    value["source"] = json!(template.source);
    value
}

fn status(created: bool) -> StatusCode {
    if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    }
}

pub async fn list(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
) -> WorkflowResult<Json<Value>> {
    let templates = engine
        .company_templates()
        .list(company(company_id), actor(&user)?)
        .await?;
    Ok(ok(json!(
        templates.iter().map(summary_json).collect::<Vec<_>>()
    )))
}

pub async fn read(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, template)): Path<(Uuid, Uuid)>,
) -> WorkflowResult<Json<Value>> {
    let template = engine
        .company_templates()
        .read(
            company(company_id),
            actor(&user)?,
            CompanyTemplateId::new(template),
        )
        .await?;
    Ok(ok(template_json(&template)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateBody {
    /// The published version whose title, description and source the template keeps.
    pub version_id: Uuid,
    /// Defaults to the version's.
    pub title: Option<String>,
    /// Defaults to the version's.
    pub description: Option<String>,
    /// A retry with the key returns the template it saved.
    pub command_key: String,
}

/// A template saved by key: `created` false when a retry of the key found the template it saved.
pub(in crate::adapters::http::routes) async fn save_company_template(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    body: CreateBody,
) -> WorkflowResult<(bool, CompanyTemplate)> {
    let company = company(company_id);
    let key = IdempotencyKey::parse(body.command_key)?;
    let saved = engine
        .company_templates()
        .create(CreateCompanyTemplate {
            company,
            actor,
            template: CompanyTemplateId::new(keyed_id(
                "workflow.company_template",
                company,
                key.as_str(),
            )),
            version: VersionId::new(body.version_id),
            title: body.title,
            description: body.description,
        })
        .await?;
    Ok((saved.created, saved.template))
}

pub async fn create(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(body): Json<CreateBody>,
) -> WorkflowResult<(StatusCode, Json<Value>)> {
    let (created, template) =
        save_company_template(&engine, company_id, actor(&user)?, body).await?;
    Ok((status(created), ok(template_json(&template))))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBody {
    /// The revision the caller saw; another is a conflict.
    pub expected_revision: u64,
    pub title: String,
    pub description: String,
    /// Replace the source with this published version's.
    pub version_id: Option<Uuid>,
}

pub async fn update(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, template)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateBody>,
) -> WorkflowResult<Json<Value>> {
    let template = engine
        .company_templates()
        .update(UpdateCompanyTemplate {
            company: company(company_id),
            actor: actor(&user)?,
            template: CompanyTemplateId::new(template),
            expected: revision(body.expected_revision, TemplateRevision::new)?,
            title: body.title,
            description: body.description,
            version: body.version_id.map(VersionId::new),
        })
        .await?;
    Ok(ok(template_json(&template)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteQuery {
    pub expected_revision: u64,
}

pub async fn delete(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, template)): Path<(Uuid, Uuid)>,
    Query(query): Query<DeleteQuery>,
) -> WorkflowResult<StatusCode> {
    engine
        .company_templates()
        .delete(
            company(company_id),
            actor(&user)?,
            CompanyTemplateId::new(template),
            revision(query.expected_revision, TemplateRevision::new)?,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyBody {
    /// The template revision the caller was shown; another is a conflict.
    pub revision: u64,
    /// A retry with the key returns the draft it copied.
    pub command_key: String,
}

/// Copy a company template at the revision the caller was shown into the draft its key derives:
/// `created` false when a retry of the key found the copy it made (D6).
pub(in crate::adapters::http::routes) async fn copy_company_template_draft(
    engine: &WorkflowServices,
    company_id: Uuid,
    actor: WorkflowActor,
    template: Uuid,
    template_revision: u64,
    command_key: &str,
) -> WorkflowResult<super::definitions::CopiedTemplate> {
    let company = company(company_id);
    let key = IdempotencyKey::parse(command_key)?;
    let copied = engine
        .company_templates()
        .copy(CopyCompanyTemplate {
            company,
            actor,
            template: CompanyTemplateId::new(template),
            revision: revision(template_revision, TemplateRevision::new)?,
            workflow: WorkflowId::new(keyed_id(
                "workflow.company_template_copy",
                company,
                key.as_str(),
            )),
        })
        .await?;
    Ok(super::definitions::CopiedTemplate {
        created: copied.created,
        workflow: copied.draft.workflow().as_uuid(),
        revision: copied.draft.revision().get(),
    })
}

pub async fn copy(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, template)): Path<(Uuid, Uuid)>,
    Json(body): Json<CopyBody>,
) -> WorkflowResult<(StatusCode, Json<Value>)> {
    let copied = copy_company_template_draft(
        &engine,
        company_id,
        actor(&user)?,
        template,
        body.revision,
        &body.command_key,
    )
    .await?;
    Ok((
        status(copied.created),
        ok(json!({"workflow_id": copied.workflow, "revision": copied.revision})),
    ))
}
