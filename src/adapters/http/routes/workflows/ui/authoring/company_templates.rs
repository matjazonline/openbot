//! The workspace's company-template forms (plan company-workflow-templates, batch 3): copy, edit
//! details and delete from the "New" pane, and "Save as company template" on the Versions tab.
//! Each write is the JSON routes' own command or the service's, which authorizes it; a refusal
//! re-renders the form's region with what the command said, as `copy_template` does.
use super::super::super::company_templates::{
    CreateBody, copy_company_template_draft, save_company_template,
};
use super::*;
use crate::application::workflow::templates::{
    CompanyTemplateSummary, TemplateError, UpdateCompanyTemplate,
};
use crate::domain::workflow::{CompanyTemplateId, TemplateRevision};

/// What a refused template write tells the page; anything else is the route's error.
fn refusal(error: WorkflowError) -> Result<String, WorkflowError> {
    match error {
        WorkflowError::App(
            AppError::Conflict(message)
            | AppError::NotFound(message)
            | AppError::BadRequest(message),
        ) => Ok(message),
        WorkflowError::Diagnostic(diagnostic) => Ok(diagnostic.message.into()),
        error => Err(error),
    }
}

/// A template read's error as the page's: a missing template is not found.
fn read_error(error: TemplateError) -> AppError {
    match WorkflowError::from(error) {
        WorkflowError::App(error) => error,
        WorkflowError::Diagnostic(diagnostic) => AppError::Internal(diagnostic.message.into()),
    }
}

impl Ui {
    async fn company_templates(&self, company: Uuid) -> AppResult<Vec<CompanyTemplateSummary>> {
        self.engine
            .company_templates()
            .list(super::company(company), self.actor()?)
            .await
            .map_err(read_error)
    }

    /// The "New" pane's company section: every template the caller may copy, with the edit and
    /// delete forms only for owners and admins (a hint; the service decides).
    pub(super) async fn company_templates_html(&self, company: Uuid) -> AppResult<String> {
        let manage = self
            .unit_access(company)
            .await?
            .membership
            .administers_company();
        let templates = self.company_templates(company).await?;
        Ok(pages::company_templates_section(
            &pages::CompanyTemplatesView {
                company_id: company,
                templates: &templates,
                manage,
            },
        ))
    }

    /// The header's line for a draft copied from a company template: its current title, or
    /// `None` once it was deleted.
    pub(super) async fn company_template_title(
        &self,
        company: Uuid,
        template: CompanyTemplateId,
    ) -> AppResult<Option<String>> {
        match self
            .engine
            .company_templates()
            .read(super::company(company), self.actor()?, template)
            .await
            .map_err(read_error)
        {
            Ok(template) => Ok(Some(template.summary.title)),
            Err(AppError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// POST /ui/workflows/company-templates/{template}/copy — the template at the revision the pane
/// offered, into a draft the key derives.
pub(super) async fn copy_company_template(
    ui: Ui,
    Path(template): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Response> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let copied = copy_company_template_draft(
        &ui.engine,
        company,
        ui.actor()?,
        template,
        form.number("revision")?,
        &form.text("command_key"),
    )
    .await;
    match copied {
        Ok(copied) => Ok(created(
            &ui,
            company,
            copied.workflow,
            "Company template copied into a draft of this company. Edit it, validate it, then publish."
                .into(),
        )
        .await?),
        Err(error) => {
            let message = format!("The template was not copied: {}", refusal(error)?);
            Ok(Html(new_pane_html(&ui, company, None, Some(&message)).await?).into_response())
        }
    }
}

/// POST /ui/workflows/company-templates/{template}/update — a new title and description at the
/// revision the pane showed; the source stays.
pub(super) async fn update_company_template(
    ui: Ui,
    Path(template): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let updated: WorkflowResult<_> = async {
        Ok(ui
            .engine
            .company_templates()
            .update(UpdateCompanyTemplate {
                company: super::company(company),
                actor: ui.actor()?,
                template: CompanyTemplateId::new(template),
                expected: revision(form.number("expected_revision")?, TemplateRevision::new)?,
                title: form.text("title"),
                description: form.text("description"),
                version: None,
            })
            .await?)
    }
    .await;
    let (banner, error) = match updated {
        Ok(template) => (
            Some(format!(
                "Saved the details of {} (revision {}).",
                template.summary.title,
                template.summary.revision.get()
            )),
            None,
        ),
        Err(error) => (
            None,
            Some(format!("The template was not changed: {}", refusal(error)?)),
        ),
    };
    Ok(Html(
        new_pane_html(&ui, company, banner.as_deref(), error.as_deref()).await?,
    ))
}

/// POST /ui/workflows/company-templates/{template}/delete — at the revision the pane showed.
pub(super) async fn delete_company_template(
    ui: Ui,
    Path(template): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let deleted: WorkflowResult<()> = async {
        Ok(ui
            .engine
            .company_templates()
            .delete(
                super::company(company),
                ui.actor()?,
                CompanyTemplateId::new(template),
                revision(form.number("expected_revision")?, TemplateRevision::new)?,
            )
            .await?)
    }
    .await;
    let (banner, error) = match deleted {
        Ok(()) => (
            Some(
                "Deleted the template. Drafts already copied from it keep their content."
                    .to_owned(),
            ),
            None,
        ),
        Err(error) => (
            None,
            Some(format!("The template was not deleted: {}", refusal(error)?)),
        ),
    };
    Ok(Html(
        new_pane_html(&ui, company, banner.as_deref(), error.as_deref()).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct TemplateFormQuery {
    pub company_id: Uuid,
    pub version_id: Uuid,
}

/// The form for one version, after a GET or a save: the caller's values and choice.
struct TemplateForm<'a> {
    version: Uuid,
    title: &'a str,
    description: &'a str,
    replace: Option<Uuid>,
    banner: Option<&'a str>,
    error: Option<&'a str>,
    declared_spreadsheet_count: usize,
}

impl Ui {
    async fn company_template_form_html(
        &self,
        company: Uuid,
        form: TemplateForm<'_>,
    ) -> WorkflowResult<String> {
        let templates = self.company_templates(company).await?;
        Ok(pages::company_template_form(
            &pages::CompanyTemplateFormView {
                company_id: company,
                version: form.version,
                title: form.title,
                description: form.description,
                templates: &templates,
                replace: form.replace,
                banner: form.banner,
                error: form.error,
                declared_spreadsheet_count: form.declared_spreadsheet_count,
            },
        ))
    }
}

/// GET /ui/workflows/company-templates/form — "Save as company template" for one published
/// version, prefilled from it. Only owners and admins who manage its workflow get one.
pub(super) async fn company_template_form(
    ui: Ui,
    Query(query): Query<TemplateFormQuery>,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let version = ui
        .engine
        .company_templates()
        .saveable_version(
            super::company(company),
            ui.actor()?,
            VersionId::new(query.version_id),
        )
        .await?;
    let declared_spreadsheet_count =
        crate::application::workflow::authoring::declared_spreadsheets(
            &WorkflowSourceDecoder,
            &version.source,
        )
        .len();
    Ok(Html(
        ui.company_template_form_html(
            company,
            TemplateForm {
                version: query.version_id,
                title: &version.title,
                description: &version.description,
                replace: None,
                banner: None,
                error: None,
                declared_spreadsheet_count,
            },
        )
        .await?,
    ))
}

/// The form's "Save as" choice: `new`, or `<template>@<revision>` to replace that template's
/// source at the revision the form showed.
fn target(value: &str) -> AppResult<Option<(Uuid, u64)>> {
    if value == "new" {
        return Ok(None);
    }
    value
        .split_once('@')
        .and_then(|(template, revision)| Some((template.parse().ok()?, revision.parse().ok()?)))
        .map(Some)
        .ok_or_else(|| AppError::BadRequest("Choose a new template or one to replace".into()))
}

/// POST /ui/workflows/company-templates — save a published version as a new template (keyed),
/// or replace an existing template's source with it at the revision the form showed.
pub(super) async fn save_company_template_form(
    ui: Ui,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let version = form
        .get("version_id")
        .and_then(|id| id.parse::<Uuid>().ok())
        .ok_or_else(|| AppError::BadRequest("Choose a published version".into()))?;
    let (title, description) = (form.text("title"), form.text("description"));
    let target = target(&form.text("target"))?;
    let saved = match target {
        None => save_company_template(
            &ui.engine,
            company,
            ui.actor()?,
            CreateBody {
                version_id: version,
                title: Some(title.clone()),
                description: Some(description.clone()),
                command_key: form.text("command_key"),
            },
        )
        .await
        .map(|(_, template)| template),
        Some((template, expected)) => {
            async {
                Ok(ui
                    .engine
                    .company_templates()
                    .update(UpdateCompanyTemplate {
                        company: super::company(company),
                        actor: ui.actor()?,
                        template: CompanyTemplateId::new(template),
                        expected: revision(expected, TemplateRevision::new)?,
                        title: title.clone(),
                        description: description.clone(),
                        version: Some(VersionId::new(version)),
                    })
                    .await?)
            }
            .await
        }
    };
    let (banner, error, replace) = match saved {
        Ok(template) => (
            Some(match target {
                None => format!(
                    "Saved as the company template {}. It is listed under New workflow.",
                    template.summary.title
                ),
                Some(_) => format!(
                    "Replaced {} with this version: now revision {}.",
                    template.summary.title,
                    template.summary.revision.get()
                ),
            }),
            None,
            None,
        ),
        Err(error) => (
            None,
            Some(format!("Nothing was saved: {}", refusal(error)?)),
            target.map(|(template, _)| template),
        ),
    };
    let declared_spreadsheet_count = ui
        .engine
        .company_templates()
        .saveable_version(
            super::company(company),
            ui.actor()?,
            VersionId::new(version),
        )
        .await
        .map(|saved| {
            crate::application::workflow::authoring::declared_spreadsheets(
                &WorkflowSourceDecoder,
                &saved.source,
            )
            .len()
        })
        .unwrap_or(0);
    Ok(Html(
        ui.company_template_form_html(
            company,
            TemplateForm {
                version,
                title: &title,
                description: &description,
                replace,
                banner: banner.as_deref(),
                error: error.as_deref(),
                declared_spreadsheet_count,
            },
        )
        .await?,
    ))
}
