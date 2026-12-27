//! The department page's Blueprint panels (plan 10, 06A): export, import, preview, apply and
//! history, each answering the panel's HTML. Every route runs the same [`BlueprintUseCases`] the
//! JSON routes run, so the unit's managers only are answered and anyone else gets the stranger's
//! `404`; a refusal the person can act on comes back in the panel.

use axum::{
    extract::{DefaultBodyLimit, FromRequest, Multipart, Query},
    http::{HeaderValue, header},
};

use super::*;
use crate::application::blueprint::{Encoding, parse::MAX_DOCUMENT_BYTES, samples};
use crate::application::ports::blueprint::ApplyRefusal;

#[path = "ui_department_sandbox_setup.rs"]
mod sandbox_setup;

/// The import form carries a pasted document and an uploaded file, each at the document bound.
const IMPORT_BODY_BYTES: usize = 2 * MAX_DOCUMENT_BYTES + 16 * 1024;
/// The apply form carries the document, form-encoded, and the previewed operation lines.
const APPLY_BODY_BYTES: usize = 4 * MAX_DOCUMENT_BYTES + 16 * 1024;
/// The previewed operation lines a stale apply compares; past this they are not compared.
const MAX_PREVIEWED_BYTES: usize = 64 * 1024;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .merge(sandbox_setup::router())
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/export",
            get(export_panel),
        )
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/download",
            get(download),
        )
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/import",
            get(import_panel),
        )
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/preview",
            post(preview).layer(DefaultBodyLimit::max(IMPORT_BODY_BYTES)),
        )
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/apply",
            post(apply).layer(DefaultBodyLimit::max(APPLY_BODY_BYTES)),
        )
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/history",
            get(history_panel),
        )
}

/// A refusal the person can act on, as the panel shows it; anything else, the stranger's `404`
/// included, stays an error.
fn shown(error: AppError) -> AppResult<String> {
    match error {
        AppError::BadRequest(_)
        | AppError::Conflict(_)
        | AppError::Forbidden(_)
        | AppError::CloneOnlySetup
        | AppError::UnitArchived
        | AppError::ResourceOutsideUnit(_)
        | AppError::WorkflowRole(_) => Ok(error.to_string()),
        other => Err(other),
    }
}

fn panel_error(message: &str) -> String {
    format!(
        r#"<div id="blueprint-error" class="alert alert-error text-sm whitespace-pre-wrap">{}</div>"#,
        pages::escape_html_text(message)
    )
}

/// JSON when the document starts with `{`; YAML otherwise.
fn encoding_of(document: &str) -> Encoding {
    if document.trim_start().starts_with('{') {
        Encoding::Json
    } else {
        Encoding::Yaml
    }
}

/// A browser submits a textarea's line breaks as CRLF; the document is read with LF.
fn from_textarea(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// GET …/blueprint/export - The unit's document as YAML beside what it leaves out (06A.2).
#[instrument(skip_all)]
async fn export_panel(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Html<String>> {
    let unit = DepartmentId::new(department_id);
    match workspace
        .blueprints
        .export_for_page_with_sheets(
            workspace.user_id,
            company_id,
            unit,
            &crate::adapters::workflow_source::WorkflowSourceDecoder,
        )
        .await
    {
        Ok((yaml, omitted, declared_spreadsheets)) => {
            let mut html = pages::blueprint_export_panel(
                company_id,
                unit,
                &yaml,
                &omitted,
                declared_spreadsheets,
            );
            sandbox_setup::append_action(&workspace, company_id, unit, &mut html).await?;
            Ok(Html(html))
        }
        Err(error) => Ok(Html(panel_error(&shown(error)?))),
    }
}

/// GET …/blueprint/download - The same document as a YAML file.
#[instrument(skip_all)]
async fn download(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let bytes = workspace
        .blueprints
        .export_unit(
            workspace.user_id,
            company_id,
            DepartmentId::new(department_id),
            Encoding::Yaml,
        )
        .await?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/yaml"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment; filename=\"blueprint.yaml\""),
            ),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Debug, Default, Deserialize)]
struct ImportQuery {
    #[serde(default)]
    sample: String,
}

/// GET …/blueprint/import - The import form, filled with a sample when one is picked (06B.3).
#[instrument(skip_all)]
async fn import_panel(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<ImportQuery>,
) -> AppResult<Html<String>> {
    let unit = DepartmentId::new(department_id);
    // Only the unit's managers are answered, as for every other panel.
    workspace
        .blueprints
        .require_management(workspace.user_id, company_id, unit)
        .await?;
    let sample = samples::sample(&query.sample);
    Ok(Html(pages::blueprint_import_panel(
        company_id,
        unit,
        sample.map_or("", |sample| sample.source),
        sample,
        None,
    )))
}

/// The import form as submitted: a pasted document, or an uploaded file that replaces it.
async fn submitted(mut multipart: Multipart) -> Result<String, String> {
    let mut pasted = String::new();
    let mut uploaded = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| too_large_or_cut())?
    {
        match field.name().unwrap_or_default() {
            "document" => {
                pasted = from_textarea(&field.text().await.map_err(|_| too_large_or_cut())?)
            }
            "file" => {
                uploaded = field
                    .bytes()
                    .await
                    .map_err(|_| too_large_or_cut())?
                    .to_vec()
            }
            _ => {}
        }
    }
    let document = if uploaded.is_empty() {
        pasted
    } else {
        String::from_utf8(uploaded)
            .map_err(|_| "The uploaded file is not UTF-8 text.".to_owned())?
    };
    // 06A.3: bounded before it is parsed.
    if document.len() > MAX_DOCUMENT_BYTES {
        return Err(format!(
            "The document is {} bytes; at most {MAX_DOCUMENT_BYTES} are accepted. Apply a larger setup in parts.",
            document.len()
        ));
    }
    if document.trim().is_empty() {
        return Err("Paste a document or choose a file.".into());
    }
    Ok(document)
}

fn too_large_or_cut() -> String {
    format!(
        "The form could not be read: a document is at most {MAX_DOCUMENT_BYTES} bytes, pasted or uploaded."
    )
}

/// POST …/blueprint/preview - The plan of a pasted or uploaded document (06A.3). Nothing is
/// written.
#[instrument(skip_all)]
async fn preview(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    multipart: Multipart,
) -> AppResult<Html<String>> {
    let unit = DepartmentId::new(department_id);
    // Anyone who does not manage the unit gets the stranger's `404` before the body is read
    // (10B-P06-B1-R1-F2).
    workspace
        .blueprints
        .require_management(workspace.user_id, company_id, unit)
        .await?;
    let document = match submitted(multipart).await {
        Ok(document) => document,
        Err(message) => {
            return Ok(Html(pages::blueprint_import_panel(
                company_id,
                unit,
                "",
                None,
                Some(&message),
            )));
        }
    };
    preview_panel(&workspace, company_id, unit, &document, None, None).await
}

/// The document's current plan as the panel shows it, or the import form with why it was not
/// planned.
async fn preview_panel(
    workspace: &Workspace,
    company_id: Uuid,
    unit: DepartmentId,
    document: &str,
    refusal: Option<String>,
    stale: Option<&pages::StalePreview>,
) -> AppResult<Html<String>> {
    let encoding = encoding_of(document);
    match workspace
        .blueprints
        .preview(
            workspace.user_id,
            company_id,
            unit,
            document.as_bytes(),
            encoding,
        )
        .await
    {
        Ok(preview) => Ok(Html(pages::blueprint_preview_panel(
            &pages::PreviewContext {
                company: company_id,
                unit,
                document,
                encoding,
                refusal,
                stale,
            },
            &preview,
        ))),
        Err(error) => {
            let message = shown(error)?;
            Ok(Html(pages::blueprint_import_panel(
                company_id,
                unit,
                document,
                None,
                Some(&message),
            )))
        }
    }
}

#[derive(Debug, Deserialize)]
struct ApplyForm {
    document: String,
    encoding: String,
    plan_digest: String,
    key: String,
    #[serde(default)]
    previewed: String,
}

/// POST …/blueprint/apply - Apply the previewed plan (06A.4): the document, the digest the
/// person read and a fresh key. Applied, the section is drawn again with the change; stale, the
/// new preview says what changed; refused, the preview shows why.
#[instrument(skip_all)]
async fn apply(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    request: axum::extract::Request,
) -> AppResult<Response> {
    let unit = DepartmentId::new(department_id);
    // As for preview: the management check comes before the form is read.
    workspace
        .blueprints
        .require_management(workspace.user_id, company_id, unit)
        .await?;
    let Form(form) = Form::<ApplyForm>::from_request(request, &())
        .await
        .map_err(|rejection| {
            AppError::BadRequest(format!("blueprint.invalid: {}", rejection.body_text()))
        })?;
    let document = from_textarea(&form.document);
    let encoding = match form.encoding.as_str() {
        "json" => Encoding::Json,
        "yaml" => Encoding::Yaml,
        _ => {
            return Err(AppError::BadRequest(
                "blueprint.invalid: encoding is yaml or json".into(),
            ));
        }
    };
    let outcome = match workspace
        .blueprints
        .apply(
            workspace.user_id,
            company_id,
            unit,
            document.as_bytes(),
            encoding,
            form.plan_digest,
            form.key,
        )
        .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            let message = shown(error)?;
            return Ok(Html(pages::blueprint_import_panel(
                company_id,
                unit,
                &document,
                None,
                Some(&message),
            ))
            .into_response());
        }
    };
    let (refusal, previewed) = match outcome {
        Ok(application) => {
            let access = workspace.readable(company_id).await?;
            let notice = applied_notice(&application);
            let mut response = workspace.saved(&access, Some(unit), &notice).await?;
            // The form targets the panel; an applied document redraws the whole section.
            let headers = response.headers_mut();
            headers.insert("HX-Retarget", HeaderValue::from_static("#department-section"));
            headers.insert("HX-Reswap", HeaderValue::from_static("outerHTML"));
            return Ok(response);
        }
        Err(ApplyRefusal::Stale { .. }) => (
            None,
            Some(if form.previewed.len() <= MAX_PREVIEWED_BYTES {
                pages::StalePreview::Compared(from_textarea(&form.previewed))
            } else {
                pages::StalePreview::Uncompared
            }),
        ),
        Err(ApplyRefusal::Refused(_)) => (
            Some("The document no longer plans here; nothing was applied.".to_owned()),
            None,
        ),
        Err(ApplyRefusal::KeyConflict) => (
            Some("This apply was already used for another document; nothing was applied. Apply the preview below.".to_owned()),
            None,
        ),
        Err(ApplyRefusal::Deadline) => (
            Some("blueprint.too_large: the apply ran past its time bound, so nothing was applied. Apply the document in smaller parts, one unit at a time.".to_owned()),
            None,
        ),
        Err(ApplyRefusal::Operation { index, op, error }) => (
            Some(format!(
                "Operation {} ({op}) was refused, so nothing was applied: {}",
                index + 1,
                shown(error)?
            )),
            None,
        ),
    };
    Ok(preview_panel(
        &workspace,
        company_id,
        unit,
        &document,
        refusal,
        previewed.as_ref(),
    )
    .await?
    .into_response())
}

/// What an applied document did, in one line.
fn applied_notice(application: &crate::application::ports::blueprint::Application) -> String {
    if application.replayed {
        // A second submit of the same preview (its key) returns the first apply's result.
        return "This preview was already applied; nothing more was changed.".into();
    }
    let count = application.operations.len();
    let created = application.created();
    let mut notice = format!(
        "Applied the blueprint: {count} operation{}.",
        if count == 1 { "" } else { "s" }
    );
    if !created.is_empty() {
        notice.push_str(&format!(" Created {}.", created.join(", ")));
    }
    notice
}

/// GET …/blueprint/history - The unit's last ten applications (06A.5).
#[instrument(skip_all)]
async fn history_panel(
    workspace: Workspace,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Html<String>> {
    let applications = workspace
        .blueprints
        .history(
            workspace.user_id,
            company_id,
            DepartmentId::new(department_id),
        )
        .await?;
    Ok(Html(pages::blueprint_history_panel(&applications)))
}

#[cfg(test)]
#[path = "ui_department_blueprint_tests.rs"]
mod tests;
