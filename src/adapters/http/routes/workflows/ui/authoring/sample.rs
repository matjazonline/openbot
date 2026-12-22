use super::*;
use crate::application::workflow::lifecycle::DefinitionTarget;
use crate::application::workflow::sample::{MAX_SAMPLE_BYTES, SampleReport, SampleRequest};
use crate::application::workflow::sample_capture::SampleDefinitionCapture;

#[derive(Default)]
pub(super) struct SampleState {
    revision: Option<u64>,
    inputs: pages::SampleInputs,
    selections: Option<pages::WorkflowSelections>,
    report: Option<SampleReport>,
    error: Option<String>,
}
impl Ui {
    pub(super) async fn sample_body(
        &self,
        company: Uuid,
        detail: &DefinitionDetail,
        state: SampleState,
    ) -> AppResult<String> {
        let needs = WorkflowSourceDecoder
            .decode(&detail.source)
            .and_then(|decoded| publication_needs(&decoded));
        let (options, too_many) = match &needs {
            Ok(needs) => {
                self.editor_options(company, detail.summary.workflow, needs)
                    .await?
            }
            Err(_) => (PublicationOptions::default(), false),
        };
        let selections = state.selections.unwrap_or_else(|| {
            needs
                .as_ref()
                .map(|needs| default_selections(needs, &options))
                .unwrap_or_default()
        });
        let selection_html =
            pages::workflow_selection_fieldset(needs.as_ref(), &options, &selections, too_many, "");
        self.engine
            .sample_capture(vec![], vec![])
            .authorize_release(DefinitionTarget {
                company: super::company(company),
                actor: self.actor()?,
                workflow: detail.summary.workflow,
            })
            .await?;
        Ok(pages::workflow_sample(&pages::SampleView {
            company,
            workflow: detail.summary.workflow.as_uuid(),
            revision: state.revision.unwrap_or(detail.summary.revision),
            current_revision: detail.summary.revision,
            inputs: &state.inputs,
            selections_html: &selection_html,
            report: state.report.as_ref(),
            error: state.error.as_deref(),
        }))
    }
}
pub(super) async fn sample(
    ui: Ui,
    Path(workflow): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    // Form encoding can expand every byte to three characters; bound it before parsing.
    if body.len() > MAX_SAMPLE_BYTES * 3 {
        return Err(AppError::BadRequest("Sample form exceeds 768 KiB".into()).into());
    }
    ui.detail(company, workflow).await?;
    let form = FormFields::parse(&body);
    let revision = form.number("expected_revision")?;
    let selections = pages::WorkflowSelections::from_fields(form.pairs());
    let inputs = pages::SampleInputs {
        input: form.text("input"),
        params: form.text("params"),
        scripts: form.text("scripts"),
        response_contract: sample_option_field(&form, "response_contract"),
        response_approval_policy: sample_option_field(&form, "response_approval_policy"),
        call_targets: match form.text("call_targets") {
            raw if raw.trim().is_empty() => "[]".into(),
            raw => raw,
        },
    };
    let result = run_sample(&ui, company, workflow, revision, &inputs, &selections).await;
    let mut state = SampleState {
        revision: Some(revision),
        inputs,
        selections: Some(selections),
        ..Default::default()
    };
    match result {
        Ok(report) => state.report = Some(report),
        Err(WorkflowError::Diagnostic(error)) => state.error = Some(error.message.into()),
        Err(WorkflowError::App(AppError::BadRequest(message) | AppError::Conflict(message))) => {
            state.error = Some(message)
        }
        Err(WorkflowError::App(AppError::ResourceOutsideUnit(refusal))) => {
            state.error = Some(refusal.to_string())
        }
        Err(WorkflowError::App(AppError::NotFound(_))) => state.error = Some("A selected dependency is unavailable to this company. Check the draft and connection selections.".into()),
        Err(error) => return Err(error),
    }
    let detail = ui.detail(company, workflow).await?;
    let body = ui.sample_body(company, &detail, state).await?;
    Ok(Html(
        ui.render_pane(company, &detail, pages::WorkflowTab::Sample, body)
            .await?,
    ))
}
async fn run_sample(
    ui: &Ui,
    company: Uuid,
    workflow: Uuid,
    revision: u64,
    inputs: &pages::SampleInputs,
    selections: &pages::WorkflowSelections,
) -> WorkflowResult<SampleReport> {
    let parse = |raw: &str| {
        serde_json::from_str(raw)
            .map_err(|error| AppError::BadRequest(format!("Invalid sample JSON: {error}")))
    };
    let request = SampleRequest {
        response_contract: serde_json::from_str(&inputs.response_contract)
            .map_err(|error| AppError::BadRequest(format!("Invalid response mapping: {error}")))?,
        response_approval_policy: serde_json::from_str(&inputs.response_approval_policy).map_err(
            |error| AppError::BadRequest(format!("Invalid final approval policy: {error}")),
        )?,
        agents: vec![],
        input: parse(&inputs.input)?,
        params: parse(&inputs.params)?,
        scripts: serde_json::from_str(&inputs.scripts)
            .map_err(|error| AppError::BadRequest(format!("Invalid scripts: {error}")))?,
        call_targets: serde_json::from_str(&inputs.call_targets)
            .map_err(|error| AppError::BadRequest(format!("Invalid call targets: {error}")))?,
    };
    let (http, mcp) = selection_bodies(selections);
    let target = DefinitionTarget {
        company: super::company(company),
        actor: ui.actor()?,
        workflow: crate::domain::workflow::WorkflowId::new(workflow),
    };
    let prepared = super::super::super::definitions::capture_sample(
        &ui.engine, target, revision, &http, &mcp, request,
    )
    .await?;
    Ok(ui.engine.sample(prepared)?)
}

fn sample_option_field(form: &FormFields, name: &str) -> String {
    let raw = form.text(name);
    if raw.trim().is_empty() {
        "null".into()
    } else {
        raw
    }
}
