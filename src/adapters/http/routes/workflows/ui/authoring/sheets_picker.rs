//! Visual/structured Google Sheets editor routes: inspect declared slots & steps in the unsaved
//! draft and apply round-trip YAML mutations without touching Google or saving the draft.
use super::*;
use crate::application::workflow::compiler::sheets_edit::{
    inspect_sheets_draft, remove_sheet_declaration, set_step_spreadsheet, upsert_sheet_declaration,
};
use crate::application::workflow::reads::PublicationReach;
use axum::Form;

pub(super) const PICKER_ROUTE: &str = "/ui/workflows/{workflow_id}/sheets-picker";
pub(super) const APPLY_ROUTE: &str = "/ui/workflows/{workflow_id}/sheets-apply";

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(PICKER_ROUTE, post(picker))
        .route(APPLY_ROUTE, post(apply))
}

#[derive(Deserialize)]
pub(in crate::adapters::http::routes::workflows::ui) struct SheetsPickerForm {
    source: String,
}

#[derive(Deserialize)]
pub(in crate::adapters::http::routes::workflows::ui) struct SheetsApplyForm {
    source: String,
    action: String,
    slot: Option<String>,
    step_id: Option<String>,
    sheet_name: Option<String>,
    spreadsheet_id: Option<String>,
    authorized_spreadsheet_id: Option<String>,
}

pub(super) async fn picker(
    ui: Ui,
    Path(workflow): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<SheetsPickerForm>,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let detail = ui.detail(company, workflow).await?;
    if detail.summary.archived {
        return Err(AppError::BadRequest("An archived workflow cannot be edited".into()).into());
    }
    let inspection = match inspect_sheets_draft(&WorkflowSourceDecoder, &form.source) {
        Ok(inspection) => inspection,
        Err(error) => {
            return Ok(Html(pages::workflow_sheets_picker_error(
                company,
                workflow,
                &error.message,
            )));
        }
    };
    let authorized = ui
        .engine
        .authoring_reads()
        .authorized_sheets_for_workflow(
            super::company(company),
            PublicationReach {
                workflow: WorkflowId::new(workflow),
                author: ui.user,
            },
        )
        .await?;
    Ok(Html(pages::workflow_sheets_picker(
        &pages::WorkflowSheetsPicker {
            company,
            workflow,
            inspection: &inspection,
            authorized: &authorized,
            status_message: None,
            error_message: None,
            applied_source: None,
        },
    )))
}

pub(super) async fn apply(
    ui: Ui,
    Path(workflow): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<SheetsApplyForm>,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let detail = ui.detail(company, workflow).await?;
    if detail.summary.archived {
        return Err(AppError::BadRequest("An archived workflow cannot be edited".into()).into());
    }
    let decoder = WorkflowSourceDecoder;
    let authorized = ui
        .engine
        .authoring_reads()
        .authorized_sheets_for_workflow(
            super::company(company),
            PublicationReach {
                workflow: WorkflowId::new(workflow),
                author: ui.user,
            },
        )
        .await?;

    let mutation: Result<(String, &'static str), String> = match form.action.as_str() {
        "add_sheet" => {
            let slot = form.slot.as_deref().unwrap_or_default().trim();
            let name = form.sheet_name.as_deref().unwrap_or_default().trim();
            let id = form
                .authorized_spreadsheet_id
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .or_else(|| {
                    form.spreadsheet_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                })
                .unwrap_or_default();
            upsert_sheet_declaration(&decoder, &decoder, &form.source, slot, name, id)
                .map(|src| {
                    (
                        src,
                        "Spreadsheet row applied to YAML source. Save and validate when ready.",
                    )
                })
                .map_err(|error| error.message.into_string())
        }
        "remove_sheet" => {
            let slot = form.slot.as_deref().unwrap_or_default().trim();
            let name = form.sheet_name.as_deref().unwrap_or_default();
            remove_sheet_declaration(&decoder, &decoder, &form.source, slot, name)
                .map(|src| {
                    (
                        src,
                        "Spreadsheet row removed from YAML source. Save and validate when ready.",
                    )
                })
                .map_err(|error| error.message.into_string())
        }
        "set_step_sheet" => {
            let step_id = form.step_id.as_deref().unwrap_or_default().trim();
            let name = form.sheet_name.as_deref().unwrap_or_default();
            set_step_spreadsheet(&decoder, &decoder, &form.source, step_id, name)
                .map(|src| {
                    (
                        src,
                        "Step spreadsheet selector updated in YAML source. Save and validate when ready.",
                    )
                })
                .map_err(|error| error.message.into_string())
        }
        _ => {
            return Err(
                AppError::BadRequest("Unsupported Google Sheets edit action".into()).into(),
            );
        }
    };

    match mutation {
        Ok((updated, message)) => {
            let inspection = inspect_sheets_draft(&decoder, &updated)
                .map_err(|error| AppError::BadRequest(error.message.into_string()))?;
            Ok(Html(pages::workflow_sheets_picker_body(
                &pages::WorkflowSheetsPicker {
                    company,
                    workflow,
                    inspection: &inspection,
                    authorized: &authorized,
                    status_message: Some(message),
                    error_message: None,
                    applied_source: Some(&updated),
                },
            )))
        }
        Err(err_message) => {
            let inspection = inspect_sheets_draft(&decoder, &form.source).unwrap_or_default();
            Ok(Html(pages::workflow_sheets_picker_body(
                &pages::WorkflowSheetsPicker {
                    company,
                    workflow,
                    inspection: &inspection,
                    authorized: &authorized,
                    status_message: None,
                    error_message: Some(&err_message),
                    applied_source: None,
                },
            )))
        }
    }
}
