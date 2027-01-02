//! The run's controls, each the JSON route's own command: cancel, retry, rerun, and recording
//! what happened to an action (an annotation, never a resume). Every form carries the run
//! revision it was shown at and a fresh command key. A refusal that means the run moved answers
//! with the run as it is now, so the next press carries the new revision and a new key. A
//! request that fails outright (a 503) leaves the page and its key as they were, so pressing
//! again repeats the same request, which the command replays (WF-C005).
use super::super::super::bindings::{
    StartDetails, cancel_command, recover_rerun, retry_command, start_command,
};
use super::super::super::reconciliations::{self, ReconcileBody};
use super::*;
use crate::adapters::persistence::workflow::meta_financial_http::{Purpose, VISIBILITY};
use crate::application::workflow::actions::ReconcileActionCommand;
use crate::application::workflow::{
    actions::ReconciliationOutcome,
    reads::{GOOGLE_RERUN_TARGET_UNAVAILABLE, RunRerun, RunRerunTarget},
};
use axum::body::Bytes;

/// The message a control's refusal shows on the pane; `None` is the request's own failure.
fn refusal(error: &WorkflowError) -> Option<String> {
    match error {
        WorkflowError::App(AppError::Conflict(message)) => Some(format!(
            "Nothing was done: {message}. This is the run as it is now."
        )),
        WorkflowError::App(AppError::BadRequest(message)) => {
            Some(format!("Nothing was done: {message}."))
        }
        WorkflowError::App(AppError::ResourceOutsideUnit(refusal)) => {
            Some(format!("Nothing was done: {refusal}."))
        }
        WorkflowError::App(AppError::BudgetExhausted(refusal)) => {
            Some(format!("Nothing was done: {refusal}."))
        }
        WorkflowError::App(AppError::RunQueueFull) => {
            Some(format!("Nothing was done: {}.", AppError::RunQueueFull))
        }
        WorkflowError::Diagnostic(diagnostic) => {
            Some(format!("Nothing was done: {}.", diagnostic.message))
        }
        _ => None,
    }
}

/// The pane after a control: what it did, or why it did nothing.
async fn answered<T>(
    ui: &Ui,
    company: Uuid,
    run: Uuid,
    outcome: WorkflowResult<T>,
    done: impl FnOnce(T) -> String,
) -> WorkflowResult<Html<String>> {
    let message = match outcome {
        Ok(value) => Ok(done(value)),
        Err(error) => match refusal(&error) {
            Some(message) => Err(message),
            None => return Err(error),
        },
    };
    let banner = match &message {
        Ok(message) => pages::RunBanner::Done(message),
        Err(message) => pages::RunBanner::Refused(message),
    };
    Ok(Html(ui.run_pane_html(company, run, Some(banner)).await?))
}

/// POST /ui/workflow-runs/{run}/cancel — cancel a top-level run at the revision seen.
pub(super) async fn cancel(
    ui: Ui,
    Path(run): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let revision = form.number("expected_revision")?;
    let key = form.text("command_key");
    let protected = protect_control(&ui, company, run, "cancel-pane", revision, &key).await?;
    let mut ui = ui;
    ui.engine = protected.engine.clone();
    let outcome = cancel_command(&ui.engine, company, ui.actor()?, run, revision, &key).await;
    let result = answered(&ui, company, run, outcome, |revision| {
        format!(
            "Cancelled (revision {revision}). Steps not yet started will not run; effects already accepted stay."
        )
    }).await;
    let closed = protected.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

/// POST /ui/workflow-runs/{run}/retry — resume a failed run at its failed step, when safe.
pub(super) async fn retry(
    ui: Ui,
    Path(run): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let revision = form.number("expected_revision")?;
    let key = form.text("command_key");
    let protected = protect_control(&ui, company, run, "retry-pane", revision, &key).await?;
    let mut ui = ui;
    ui.engine = protected.engine.clone();
    let outcome = retry_command(&ui.engine, company, ui.actor()?, run, revision, &key).await;
    let result = answered(&ui, company, run, outcome, |revision| {
        format!(
            "Retrying the failed step (revision {revision}). It is the same run, not a new one."
        )
    })
    .await;
    let closed = protected.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

async fn protect_control(
    ui: &Ui,
    company: Uuid,
    run: Uuid,
    route: &'static str,
    revision: u64,
    key: &str,
) -> WorkflowResult<crate::infra::workflow::ProtectedWorkflowRequest> {
    let identity = serde_json::to_vec(&(revision, key))
        .map_err(|_| AppError::BadRequest("Invalid workflow control".into()))?;
    Ok(super::super::super::protect_read(
        &ui.engine,
        ui.run_read_scope(company, run)?,
        route,
        &identity,
        &[Purpose::Control, VISIBILITY[0], VISIBILITY[1]],
    )
    .await?)
}

/// POST /ui/workflow-runs/{run}/rerun — a new run of the same binding with this run's input,
/// recorded as its rerun. The pane moves to the new run.
pub(super) async fn rerun(
    ui: Ui,
    Path(run): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Response> {
    let company = ui.unit_company(query.company_id).await?.id;
    use crate::adapters::persistence::workflow::admission_binding::RunRerunSurface;
    let form = FormFields::parse(&body);
    let protected = super::super::super::protect_rerun(
        &ui.engine,
        crate::application::workflow::run_views::RunReadScope {
            company: super::super::company(company),
            viewer: ui.actor()?,
            run: RunId::new(run),
        },
        &form.text("command_key"),
        RunRerunSurface::Html,
    )
    .await?;
    let mut ui = ui;
    ui.engine = protected.engine.clone();
    let result = rerun_in_scope(&ui, &protected, company, run, &form).await;
    let closed = protected.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

async fn rerun_in_scope(
    ui: &Ui,
    protected: &crate::infra::workflow::ProtectedWorkflowRequest,
    company: Uuid,
    run: Uuid,
    form: &FormFields,
) -> WorkflowResult<Response> {
    let view = ui.visible_run(company, run).await?;
    let summary = &view.detail.summary;
    if summary.parent.is_some() {
        return Ok(answered(
            ui,
            company,
            run,
            Err::<(), _>(WorkflowError::App(AppError::Conflict(
                "a child run is rerun through its parent".into(),
            ))),
            |_| String::new(),
        )
        .await?
        .into_response());
    }
    let actor = ui.actor()?;
    let binding = summary.binding.as_uuid();
    let details = StartDetails {
        selection: None,
        expected_binding_revision: None,
        association: Some(summary.association),
        input: view.input.clone(),
        key: form.text("command_key"),
        rerun_of: Some(run),
        history_session: None,
    };
    let started = if view.detail.rerun == RunRerun::Standard {
        start_command(&ui.engine, company, actor, binding, details).await
    } else {
        if view.payload_restricted {
            return Err(AppError::NotFound("Google run not found".into()).into());
        }
        // Opening a fresh confirmation can precede submission of any command key.
        if details.key.is_empty() {
            return fresh_google_rerun(ui, company, &view).await;
        }
        match recover_rerun(&ui.engine, company, actor, binding, details).await {
            Ok(Some(saved)) => Ok((saved, true)),
            Ok(None) => return fresh_google_rerun(ui, company, &view).await,
            Err(error) => Err(error),
        }
    };
    if let Ok((run, _)) = &started {
        protected.bind_rerun_result(*run).await?;
    }
    rerun_answer(ui, company, &view, started).await
}

async fn fresh_google_rerun(ui: &Ui, company: Uuid, view: &RunView) -> WorkflowResult<Response> {
    let run = view.detail.summary.run.as_uuid();
    let binding = view.detail.summary.binding.as_uuid();
    if view.detail.rerun_target != RunRerunTarget::Missing {
        super::super::super::bindings::visible_binding(
            &ui.engine,
            super::super::company(company),
            ui.actor()?,
            binding,
        )
        .await?;
    }
    let message = if view.detail.rerun_target != RunRerunTarget::Ready {
        GOOGLE_RERUN_TARGET_UNAVAILABLE
    } else {
        match view.detail.rerun {
            RunRerun::Blocked => RunRerun::blocked_reason(view.detail.rerun_blocked_write),
            RunRerun::CalendarEventSelection => {
                return Err(AppError::Conflict(
                    "Open a Calendar list result and choose an event to inspect.".into(),
                )
                .into());
            }
            _ => {
                let destination =
                    format!("{}&rerun_of={run}", gmail::initial_url(company, binding));
                let mut response = StatusCode::OK.into_response();
                response.headers_mut().insert(
                    "HX-Redirect",
                    HeaderValue::from_str(&destination)
                        .map_err(|_| AppError::Internal("Invalid Google selection URL".into()))?,
                );
                return Ok(response);
            }
        }
    };
    Ok(answered(
        ui,
        company,
        run,
        Err::<(), _>(AppError::Conflict(message.into()).into()),
        |_| String::new(),
    )
    .await?
    .into_response())
}

async fn rerun_answer(
    ui: &Ui,
    company: Uuid,
    view: &RunView,
    started: WorkflowResult<(RunId, bool)>,
) -> WorkflowResult<Response> {
    let run = view.detail.summary.run.as_uuid();
    match started {
        Ok((new_run, replayed)) => {
            let new_run = new_run.as_uuid();
            let key_note = if view
                .detail
                .actions
                .iter()
                .any(|action| action.provider_key.is_some())
            {
                " Matching company HTTP MCP writes reuse their keys."
            } else {
                ""
            };
            let message = format!(
                "{} run {} as a rerun of {}.{key_note}",
                if replayed {
                    "Already started"
                } else {
                    "Started"
                },
                pages::short_id(new_run),
                pages::short_id(run),
            );
            let html = ui
                .run_pane_html(company, new_run, Some(pages::RunBanner::Done(&message)))
                .await?;
            Ok(selected(pushed(
                html,
                &format!("/ui/workflow-runs?company_id={company}&run_id={new_run}"),
            )))
        }
        Err(error) => Ok(
            answered(ui, company, run, Err::<(), _>(error), |_| String::new())
                .await?
                .into_response(),
        ),
    }
}

/// POST /ui/workflow-runs/{run}/reconcile — record what happened to one action as an unknown
/// note. An annotation: the run never resumes from it.
pub(super) async fn reconcile(
    ui: Ui,
    Path(run): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let target = match form.get("target") {
        Some("message_delivery") => serde_json::json!({
            "kind": "message_delivery",
            "ordinal": form.number("ordinal")?,
            "delivery_id": form.text("delivery_id"),
        }),
        _ => serde_json::json!({"kind": "remote"}),
    };
    let body: ReconcileBody = serde_json::from_value(serde_json::json!({
        "execution_id": form.text("execution_id"),
        "invocation_id": form.text("invocation_id"),
        "argument_digest": form.text("argument_digest"),
        "marker_id": form.text("marker_id"),
        "target": target,
        "expected_revision": form.number("expected_revision")?,
        "command_key": form.text("command_key"),
        "evidence": {"kind": "unknown_note", "note": form.text("note"), "claimed": "unknown"},
    }))
    .map_err(|_| AppError::BadRequest("The reconciliation form is incomplete".into()))?;
    let command = reconciliations::reconcile_request(company, ui.actor()?, run, body)?;
    let protected = reconciliations::protect(&ui.engine, &command, true, None).await?;
    let mut ui = ui;
    ui.engine = protected.engine.clone();
    let result = reconcile_in_scope(&ui, company, run, &command).await;
    let closed = protected.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

async fn reconcile_in_scope(
    ui: &Ui,
    company: Uuid,
    run: Uuid,
    command: &ReconcileActionCommand,
) -> WorkflowResult<Html<String>> {
    let view = ui.visible_run(company, run).await?;
    let outcome =
        reconciliations::execute(&ui.engine, command, std::time::Duration::from_secs(5)).await;
    let (banner, done) = match outcome {
        Ok(result) => match result.outcome {
            ReconciliationOutcome::UnknownRecorded => (
                format!(
                    "Recorded: what happened to this action is unknown. The run does not resume from this. {}",
                    pages::reconciliation_recovery(&view.detail)
                ),
                true,
            ),
            ReconciliationOutcome::RevisionConflict => (
                "Nothing was recorded: the run changed since the page was shown. This is the run \
                 as it is now."
                    .to_owned(),
                false,
            ),
            // The same form sent again with other content: what it sent first may well have been
            // recorded, and is then in the timeline.
            ReconciliationOutcome::IdempotencyConflict => (
                "Nothing new was recorded: this form was already sent with a different note. If \
                 the first one was recorded, it is in the timeline; this is the run as it is now."
                    .to_owned(),
                false,
            ),
            ReconciliationOutcome::Blocked { reason } => (
                format!(
                    "Nothing was recorded: {}.",
                    serde_json::to_value(reason)
                        .ok()
                        .and_then(|value| value.as_str().map(|text| text.replace('_', " ")))
                        .unwrap_or_else(|| "the action cannot be reconciled now".into())
                ),
                false,
            ),
            ReconciliationOutcome::EvidenceConflict => (
                "Recorded, but it conflicts with other evidence for this action.".to_owned(),
                false,
            ),
            other => (
                format!(
                    "Recorded ({}).",
                    serde_json::to_value(&other)
                        .ok()
                        .map(|value| value.to_string())
                        .unwrap_or_default()
                ),
                true,
            ),
        },
        Err(error) => match refusal(&error) {
            Some(message) => (message, false),
            None => return Err(error),
        },
    };
    let banner = if done {
        pages::RunBanner::Done(&banner)
    } else {
        pages::RunBanner::Refused(&banner)
    };
    Ok(Html(ui.run_pane_html(company, run, Some(banner)).await?))
}
