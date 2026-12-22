//! The library: the workspace page, the sidebar, new drafts, template copies, one
//! workflow's pane and the step catalogue.
use super::*;

/// GET /ui/workflows — the workspace for the selected company and workflow.
pub(super) async fn workspace(
    ui: Ui,
    Query(query): Query<WorkspaceQuery>,
) -> AppResult<Html<String>> {
    let frame = ui.unit_frame(query.company_id).await?;
    let Some(company) = frame.company.as_ref().map(|access| &access.company) else {
        return Ok(Html(frame.render(&ui.config, |_, _| String::new())));
    };
    let company_id = company.id;
    let (items, next) = ui.list(company_id, None).await?;
    let creating = matches!(query.new.as_deref(), Some("1") | Some("true"));
    let tools = matches!(query.tools.as_deref(), Some("1") | Some("true"));
    let selected = query.workflow_id.or_else(|| {
        (!creating && !tools)
            .then(|| items.first().map(|item| item.workflow.as_uuid()))
            .flatten()
    });
    let pane = if creating {
        new_pane_html(&ui, company_id, None, None).await?
    } else if tools && query.workflow_id.is_none() {
        ui.tools_pane_html(company_id, None, None).await?
    } else {
        match selected {
            Some(workflow) => {
                let review_note = match (query.note_decision_id, query.note_index) {
                    (Some(decision_id), Some(note_idx)) => {
                        load_structural_note(&ui, company_id, workflow, decision_id, note_idx)
                            .await?
                    }
                    _ => None,
                };
                ui.pane_html(
                    company_id,
                    workflow,
                    pages::WorkflowTab::parse(query.tab.as_deref()),
                    EditorState {
                        review_note,
                        ..Default::default()
                    },
                )
                .await?
            }
            None => pages::workflow_empty_pane(
                "No workflows yet. Choose New to copy a template or start a blank draft.",
            ),
        }
    };
    let list = pages::WorkflowList {
        company_id,
        items: &items,
        selected,
        next,
    };
    Ok(Html(frame.render(&ui.config, |user, company| {
        pages::workflow_workspace_page(&pages::WorkflowWorkspace {
            user,
            company,
            list: &list,
            pane_html: &pane,
        })
    })))
}

/// GET /ui/workflows/list — the next sidebar page, replacing its "Load more" row.
pub(super) async fn list_page(ui: Ui, Query(query): Query<ListQuery>) -> AppResult<Html<String>> {
    ui.unit_company(query.company_id).await?;
    let (items, next) = ui.list(query.company_id, query.after).await?;
    Ok(Html(pages::workflow_list_entries(&pages::WorkflowList {
        company_id: query.company_id,
        items: &items,
        selected: None,
        next,
    })))
}

pub(super) async fn new_pane_html(
    ui: &Ui,
    company: Uuid,
    banner: Option<&str>,
    error: Option<&str>,
) -> AppResult<String> {
    let company_templates = ui.company_templates_html(company).await?;
    Ok(pages::workflow_new_pane(&pages::WorkflowNewPane {
        company_id: company,
        templates: ui.engine.template_catalogue().entries(),
        company_templates: &company_templates,
        banner,
        error,
    }))
}

/// GET /ui/workflows/new — the shipped and company templates and the blank-draft form.
pub(super) async fn new_pane(ui: Ui, Query(query): Query<CompanyQuery>) -> AppResult<Html<String>> {
    ui.unit_company(query.company_id).await?;
    Ok(Html(
        new_pane_html(&ui, query.company_id, None, None).await?,
    ))
}

/// A blank draft that compiles: one `data.map` step passing the input through.
pub(super) fn blank_source(workflow: Uuid) -> String {
    format!(
        "format_version: 1\nworkflow_id: {workflow}\ninput_schema: {{type: object}}\nparameter_schema: {{type: object, additionalProperties: false}}\noutput_schema: true\nresources: []\nentry: start\nsteps:\n  start:\n    type: data.map\n    with:\n      value: {{ref: /input}}\n      output_schema: {{literal: true}}\n    routes: {{success: $end}}\nlimits: {{max_steps: 10, max_context_bytes: 65536}}\n"
    )
}

pub(super) fn workflow_url(company: Uuid, workflow: Uuid, tab: &str) -> String {
    format!("/ui/workflows?company_id={company}&workflow_id={workflow}&tab={tab}")
}

/// The pane of a draft a create or copy just made (or a retry of it found), with the sidebar.
pub(super) async fn created(
    ui: &Ui,
    company: Uuid,
    workflow: Uuid,
    message: String,
) -> AppResult<Response> {
    let pane = ui
        .pane_html(
            company,
            workflow,
            pages::WorkflowTab::Editor,
            EditorState {
                banner: Some(Banner::Saved(message)),
                ..Default::default()
            },
        )
        .await?;
    let menu = ui.menu_oob(company, workflow).await?;
    Ok(pushed(
        format!("{pane}{menu}"),
        &workflow_url(company, workflow, "editor"),
    ))
}

/// POST /ui/workflows/new — a blank draft whose identity the form's key derives, so a double
/// submit makes one draft.
pub(super) async fn create_draft(
    ui: Ui,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Response> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let key = crate::application::workflow::IdempotencyKey::parse(form.text("command_key"))?;
    let workflow = keyed_id("workflow.ui_draft", super::company(company), key.as_str());
    let title = form.text("title");
    let saved = save_draft(
        &ui.engine,
        company,
        ui.actor()?,
        workflow,
        None,
        DraftContent {
            title: title.trim().to_owned(),
            description: String::new(),
            source: blank_source(workflow),
        },
    )
    .await;
    match saved {
        Ok(_) => Ok(created(&ui, company, workflow, "Draft created.".into()).await?),
        // The key's draft exists: this is a retry of the create that made it.
        Err(WorkflowError::App(AppError::Conflict(_)))
            if ui
                .engine
                .reads()
                .definition(super::company(company), WorkflowId::new(workflow))
                .await?
                .is_some() =>
        {
            Ok(created(&ui, company, workflow, "Draft created.".into()).await?)
        }
        Err(WorkflowError::App(AppError::BadRequest(message))) => {
            Ok(Html(new_pane_html(&ui, company, None, Some(&message)).await?).into_response())
        }
        Err(error) => Err(error),
    }
}

/// POST /ui/workflows/templates/{template}/copy — the template at the catalogue revision the
/// page offered, into a draft the key derives.
pub(super) async fn copy_template(
    ui: Ui,
    Path(template): Path<String>,
    Query(query): Query<CompanyQuery>,
    body: Bytes,
) -> WorkflowResult<Response> {
    let company = ui.unit_company(query.company_id).await?.id;
    let form = FormFields::parse(&body);
    let copied = copy_template_draft(
        &ui.engine,
        company,
        ui.actor()?,
        &template,
        form.number("revision")?,
        &form.text("command_key"),
    )
    .await;
    match copied {
        Ok(CopiedTemplate { workflow, .. }) => Ok(created(
            &ui,
            company,
            workflow,
            "Template copied into a draft of this company. Edit it, validate it, then publish."
                .into(),
        )
        .await?),
        Err(WorkflowError::App(AppError::Conflict(message) | AppError::NotFound(message))) => {
            Ok(Html(
                new_pane_html(
                    &ui,
                    company,
                    None,
                    Some(&format!("The template was not copied: {message}")),
                )
                .await?,
            )
            .into_response())
        }
        Err(error) => Err(error),
    }
}

/// GET /ui/workflows/{workflow} — one workflow's pane.
pub(super) async fn pane(
    ui: Ui,
    Path(workflow): Path<Uuid>,
    Query(query): Query<PaneQuery>,
) -> AppResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    Ok(Html(
        ui.pane_html(
            company,
            workflow,
            pages::WorkflowTab::parse(query.tab.as_deref()),
            EditorState::default(),
        )
        .await?,
    ))
}

/// GET /ui/workflows/catalogue — the step catalogue and the company's agents.
pub(super) async fn catalogue(
    ui: Ui,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let agents = ui.agents.list_company_agents(ui.user, company).await?;
    let references: Vec<pages::AgentReference<'_>> = agents
        .iter()
        .map(|agent| pages::AgentReference {
            slug: &agent.slug,
            name: &agent.name,
            model: match (&agent.provider, &agent.model) {
                (Some(provider), Some(model)) => Some(format!("{provider} / {model}")),
                _ => None,
            },
        })
        .collect();
    Ok(Html(pages::workflow_catalogue(
        ui.engine.step_catalogue(),
        &references,
    )))
}

/// Loads a viewer-authorized structural note opened via `Open draft` from a learning review
/// decision (`05` Batch E, `FBL-P05-G1-F4`). Requires decision read access, `!payload_restricted`,
/// and exact `workflow_id` match. A decision the viewer cannot see shows no note; any other
/// failure propagates rather than silently dropping the note.
async fn load_structural_note(
    ui: &Ui,
    company_id: Uuid,
    workflow: Uuid,
    decision_id: Uuid,
    note_index: usize,
) -> AppResult<Option<String>> {
    let actor = ui.actor()?;
    let view = match ui
        .engine
        .decisions()
        .read_decision(
            super::company(company_id),
            actor,
            crate::application::workflow::decisions::DecisionId(decision_id),
        )
        .await
    {
        Ok(view) => view,
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if view.payload_restricted {
        return Ok(None);
    }
    Ok(structural_note_text(&view.proposal, workflow, note_index))
}

/// The note at `note_index` of a learning-review proposal, only when it targets `workflow`.
fn structural_note_text(
    proposal: &serde_json::Value,
    workflow: Uuid,
    note_index: usize,
) -> Option<String> {
    if proposal.get("kind").and_then(serde_json::Value::as_str) != Some("learning_review") {
        return None;
    }
    let note = proposal
        .get("notes")
        .and_then(serde_json::Value::as_array)
        .and_then(|arr| arr.get(note_index))?;
    let obj = note.as_object()?;
    let target_wf = obj
        .get("workflow_id")
        .and_then(serde_json::Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())?;
    if target_wf != workflow {
        return None;
    }
    let text = obj.get("text").and_then(serde_json::Value::as_str)?.trim();
    if text.is_empty() {
        return None;
    }
    match obj
        .get("step_key")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(step_key) => Some(format!("[Step: {step_key}] {text}")),
        None => Some(text.to_owned()),
    }
}

#[cfg(test)]
mod structural_note_tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::structural_note_text;

    #[test]
    fn open_draft_note_shows_only_a_learning_review_note_for_this_workflow() {
        let workflow = Uuid::new_v4();
        let other = Uuid::new_v4();
        let proposal = json!({
            "kind": "learning_review",
            "notes": [
                {"workflow_id": workflow.to_string(), "step_key": "triage", "text": " Add a refund label. "},
                {"workflow_id": other.to_string(), "text": "Elsewhere"},
                {"workflow_id": workflow.to_string(), "text": "   "},
                "plain string note",
            ],
        });
        assert_eq!(
            structural_note_text(&proposal, workflow, 0).as_deref(),
            Some("[Step: triage] Add a refund label.")
        );
        // Another workflow's note, an empty note, a non-object note and an out-of-range index
        // all show nothing.
        assert_eq!(structural_note_text(&proposal, workflow, 1), None);
        assert_eq!(structural_note_text(&proposal, other, 0), None);
        assert_eq!(structural_note_text(&proposal, workflow, 2), None);
        assert_eq!(structural_note_text(&proposal, workflow, 3), None);
        assert_eq!(structural_note_text(&proposal, workflow, 9), None);
        // Only a learning-review decision carries Open draft notes.
        let mut other_kind = proposal.clone();
        other_kind["kind"] = json!("blueprint_plan");
        assert_eq!(structural_note_text(&other_kind, workflow, 0), None);
    }
}
