//! Human decisions: read, submit and comment over the decision commands, which authorize the
//! reviewer (05-D2), and the page the review notices link to, which submits the same commands.
use super::*;
use crate::adapters::http::pages::{
    DecisionFormInputs, DecisionInputs, DecisionOutcome, workflow_decision_page,
    workflow_decision_section,
};
use crate::application::workflow::decisions::{
    AddDecisionComment, DecisionCommandKey, DecisionDisposition, DecisionId, DecisionSubmission,
    DecisionView, SubmitDecision, TeachMark, TeachScope,
};
use axum::{
    Form,
    body::Bytes,
    extract::{Path, State},
    response::Html,
};
use serde::Deserialize;

fn view_json(view: &DecisionView) -> Value {
    json!({
        "payload_restricted":view.payload_restricted,
        "subject":view.subject.as_str(),"data_schema":view.data_schema,"feedback_required":view.feedback_required,"can_submit":view.can_submit,
        "version_id":view.context.version.as_uuid(),
        "history":view.history.iter().map(|entry|json!({"payload_restricted":entry.payload_restricted,"decision_id":entry.decision.0,"run_id":entry.run.as_uuid(),"step":entry.step.as_str(),"round":entry.round,"artifact_digest":entry.artifact_digest,"choice":entry.choice,"feedback":entry.feedback,"state":entry.state})).collect::<Vec<_>>(),
        "history_truncated":view.history_truncated,
        "decision_id": view.decision.0,
        "run_id": view.run.as_uuid(),
        "execution_id": view.execution.as_uuid(),
        "step": view.step.as_str(),
        "revision": view.revision,
        "artifact_digest": view.artifact_digest,
        "proposal": view.proposal,
        "deadline": view.deadline,
        "state": view.state,
        "reviewers": view.reviewers,
        "reviewer_labels": view.reviewer_labels,
        "choices": view.choices,
        "submission": view.submission.as_ref().map(|submission| json!({
            "submitted_by": submission.submitted_by,
            "submitted_at": submission.submitted_at,
            "choice": submission.choice,
            "feedback": submission.feedback,
            "data": submission.data,
        })),
        "comments": view.comments.iter().map(|comment| json!({
            "sequence": comment.sequence,
            "author_principal": comment.author_principal,
            "body": comment.body,
            "created_at": comment.created_at,
        })).collect::<Vec<_>>(),
        "teach_options": view.teach_options,
    })
}

fn replayed(disposition: DecisionDisposition) -> bool {
    disposition == DecisionDisposition::Replayed
}

pub async fn read(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, decision)): Path<(Uuid, Uuid)>,
) -> WorkflowResult<Json<Value>> {
    let view = engine
        .decisions()
        .read_decision(company(company_id), actor(&user)?, DecisionId(decision))
        .await?;
    Ok(ok(view_json(&view)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitBody {
    pub command_key: String,
    pub expected_revision: i64,
    pub expected_artifact: String,
    pub choice: String,
    #[serde(default)]
    pub feedback: String,
    pub data: Value,
    #[serde(default)]
    pub teach: Option<TeachMark>,
}

async fn submit_command(
    engine: &WorkflowServices,
    company_id: Uuid,
    user: &AuthenticatedUser,
    decision: Uuid,
    body: SubmitBody,
) -> AppResult<DecisionSubmission> {
    let submitted = engine
        .decisions()
        .submit_decision(SubmitDecision {
            company: company(company_id),
            actor: actor(user)?,
            decision: DecisionId(decision),
            command_key: DecisionCommandKey::parse(body.command_key)?,
            expected_revision: body.expected_revision,
            expected_artifact: body.expected_artifact,
            choice: body.choice,
            feedback: body.feedback,
            data: body.data,
            teach: body.teach,
        })
        .await?;
    // The continuation committed with the submission; a worker runs it.
    if submitted.successor.is_some() {
        engine.wake_workers();
    }
    Ok(submitted)
}

pub async fn submit(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, decision)): Path<(Uuid, Uuid)>,
    Json(body): Json<SubmitBody>,
) -> WorkflowResult<Json<Value>> {
    let submission = submit_command(&engine, company_id, &user, decision, body).await?;
    Ok(ok(json!({
        "replayed": replayed(submission.disposition),
        "learning_feedback_dropped": submission.learning_feedback_dropped,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentBody {
    pub command_key: String,
    pub body: String,
}

async fn comment_command(
    engine: &WorkflowServices,
    company_id: Uuid,
    user: &AuthenticatedUser,
    decision: Uuid,
    body: CommentBody,
) -> AppResult<(DecisionDisposition, i64)> {
    let comment = engine
        .decisions()
        .add_decision_comment(AddDecisionComment {
            company: company(company_id),
            actor: actor(user)?,
            decision: DecisionId(decision),
            command_key: DecisionCommandKey::parse(body.command_key)?,
            body: body.body,
        })
        .await?;
    Ok((comment.disposition, comment.sequence))
}

pub async fn comment(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path((company_id, decision)): Path<(Uuid, Uuid)>,
    Json(body): Json<CommentBody>,
) -> WorkflowResult<(StatusCode, Json<Value>)> {
    let (disposition, sequence) =
        comment_command(&engine, company_id, &user, decision, body).await?;
    let status = if replayed(disposition) {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        ok(json!({"sequence": sequence, "replayed": replayed(disposition)})),
    ))
}

/// The decision's company, from the decision row (the notice links name only the decision). The
/// decision read then authorizes the viewer, so an unknown or foreign decision is not found.
async fn page_company(engine: &WorkflowServices, decision: Uuid) -> AppResult<Uuid> {
    engine
        .reads()
        .decision_company(decision)
        .await?
        .map(|company| company.as_uuid())
        .ok_or_else(|| AppError::NotFound("Decision not found".into()))
}

pub async fn page(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(decision): Path<Uuid>,
) -> AppResult<Html<String>> {
    let company_id = page_company(&engine, decision).await?;
    let view = engine
        .decisions()
        .read_decision(company(company_id), actor(&user)?, DecisionId(decision))
        .await?;
    let review = review(&engine, company_id, &user, &view).await?;
    let learning_review = learning_review(&engine, company_id, &user, &view).await?;
    Ok(Html(workflow_decision_page(
        &view,
        review.as_ref(),
        learning_review.as_ref(),
    )))
}

/// The plan of an `apply_blueprint` approval for the viewer (05C.3); `None` otherwise.
async fn review(
    engine: &WorkflowServices,
    company_id: Uuid,
    user: &AuthenticatedUser,
    view: &DecisionView,
) -> AppResult<Option<crate::application::workflow::provisioning::blueprint_review::BlueprintReview>>
{
    if !crate::adapters::http::pages::shows_blueprint_review(view) {
        return Ok(None);
    }
    engine
        .blueprint_review(company(company_id), actor(user)?, view.decision)
        .await
}

/// The structured learning-proposal review view for the viewer (`03` Batch B #4); `None` otherwise.
async fn learning_review(
    engine: &WorkflowServices,
    company_id: Uuid,
    user: &AuthenticatedUser,
    view: &DecisionView,
) -> AppResult<Option<crate::application::workflow::learning_steps::LearningReviewView>> {
    if !crate::adapters::http::pages::shows_learning_review(view) {
        return Ok(None);
    }
    engine
        .learning_review(company(company_id), actor(user)?, view.decision)
        .await
}

#[derive(Debug, Deserialize)]
pub struct CommentForm {
    pub command_key: String,
    pub body: String,
}

/// Re-render the section after a form command. A refusal the reviewer can act on (invalid input,
/// a decision that changed, no access) is a banner over the current view; any other failure is
/// the route's error, which the page's error feedback reports.
async fn section_after(
    engine: &WorkflowServices,
    company_id: Uuid,
    user: &AuthenticatedUser,
    decision: Uuid,
    result: AppResult<&str>,
    inputs: Option<&DecisionFormInputs>,
) -> AppResult<Html<String>> {
    // The banner: what the command did, or why it was refused.
    let banner: Result<&str, String> = match result {
        Ok(done) => Ok(done),
        Err(AppError::BadRequest(message) | AppError::Conflict(message)) => Err(message),
        Err(AppError::NotFound(_)) => Err("You cannot act on this decision".to_owned()),
        Err(error) => return Err(error),
    };
    let view = engine
        .decisions()
        .read_decision(company(company_id), actor(user)?, DecisionId(decision))
        .await?;
    let outcome = match &banner {
        Ok(done) => DecisionOutcome::Done(done),
        Err(refusal) => DecisionOutcome::Refused(refusal),
    };
    let review = review(engine, company_id, user, &view).await?;
    let learning_review = learning_review(engine, company_id, user, &view).await?;
    Ok(Html(workflow_decision_section(
        &view,
        review.as_ref(),
        learning_review.as_ref(),
        Some(outcome),
        if banner.is_err() { inputs } else { None },
    )))
}

pub async fn ui_submit(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(decision): Path<Uuid>,
    body: Bytes,
) -> AppResult<Html<String>> {
    let company_id = page_company(&engine, decision).await?;
    let view = engine
        .decisions()
        .read_decision(company(company_id), actor(&user)?, DecisionId(decision))
        .await?;
    let inputs = form_inputs(&body);
    let result = match submission_body(&view, &inputs) {
        Ok(body) => submit_command(&engine, company_id, &user, decision, body)
            .await
            .map(|result| {
                if result.learning_feedback_dropped {
                    "Decision submitted. The feedback queue is full, so the feedback was not saved for learning."
                } else {
                    "Decision submitted"
                }
            }),
        Err(error) => Err(error),
    };
    section_after(
        &engine,
        company_id,
        &user,
        decision,
        result,
        Some(&DecisionFormInputs::Submission(inputs)),
    )
    .await
}

fn form_inputs(body: &[u8]) -> DecisionInputs {
    let mut inputs = DecisionInputs::default();
    for (name, value) in super::ui::FormFields::parse(body).pairs() {
        inputs
            .values
            .entry(name.to_owned())
            .or_insert_with(|| value.to_owned());
    }
    inputs
}

pub async fn ui_submit_sandbox(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(decision): Path<Uuid>,
    body: Bytes,
) -> AppResult<Html<String>> {
    use crate::{
        application::workflow::sandbox_control::{SandboxController, SandboxDecision},
        entities::transport::PrincipalId,
    };
    let company_id = page_company(&engine, decision).await?;
    let viewer = actor(&user)?;
    let view = engine
        .decisions()
        .read_decision(company(company_id), viewer, DecisionId(decision))
        .await?;
    if !view.sandbox_control {
        return Err(AppError::NotFound(
            "Eligible sandbox decision not found".into(),
        ));
    }
    let inputs = form_inputs(&body);
    let result = async {
        let body = submission_body(&view, &inputs)?;
        let reviewer = inputs
            .get("reviewer")
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or_else(|| AppError::BadRequest("Choose a local reviewer".into()))?;
        let content_level = inputs
            .get("content_level")
            .and_then(|value| value.parse::<i16>().ok())
            .and_then(|value| value.try_into().ok())
            .ok_or_else(|| AppError::BadRequest("Choose a valid content level".into()))?;
        engine
            .sandbox_decisions()
            .submit_sandbox_decision(
                SandboxController::Operator(viewer),
                SandboxDecision {
                    company: company(company_id),
                    decision: DecisionId(decision),
                    reviewer: PrincipalId::new(reviewer),
                    key: DecisionCommandKey::parse(body.command_key)?,
                    revision: body.expected_revision,
                    artifact: body.expected_artifact,
                    choice: body.choice,
                    feedback: body.feedback,
                    data: body.data,
                    content_level,
                },
            )
            .await?;
        Ok("Sandbox decision submitted")
    }
    .await;
    section_after(
        &engine,
        company_id,
        &user,
        decision,
        result,
        Some(&DecisionFormInputs::Submission(inputs)),
    )
    .await
}

fn submission_body(view: &DecisionView, inputs: &DecisionInputs) -> AppResult<SubmitBody> {
    use crate::application::workflow::authoring::{parameter_fields, parameters_from_fields};
    let text = |name: &str| inputs.get(name).unwrap_or("").to_owned();
    let choice = text("choice");
    let data = if inputs.get("data_mode") == Some("learning_review") {
        parse_learning_review_form(inputs, &choice)?
    } else if inputs.get("data_mode") == Some("fields") {
        let fields = parameter_fields(view.data_schema.as_ref())
            .ok_or_else(|| AppError::BadRequest("This decision requires JSON data".into()))?;
        parameters_from_fields(&fields, |name| {
            inputs.get(&format!("data:{name}")).map(str::to_owned)
        })
        .map_err(AppError::BadRequest)?
    } else {
        serde_json::from_str(if text("data").trim().is_empty() {
            "null"
        } else {
            inputs.get("data").unwrap_or("null")
        })
        .map_err(|_| AppError::BadRequest("The data is not valid JSON".into()))?
    };
    let teach = parse_teach_form(inputs)?;
    Ok(SubmitBody {
        command_key: text("command_key"),
        expected_revision: text("expected_revision")
            .parse()
            .map_err(|_| AppError::BadRequest("The decision revision is missing".into()))?,
        expected_artifact: text("expected_artifact"),
        choice,
        feedback: text("feedback"),
        data,
        teach,
    })
}

fn parse_learning_review_form(inputs: &DecisionInputs, choice: &str) -> AppResult<Value> {
    // Reject applies nothing and marks signals handled; invalid edits must never block Reject.
    if choice == "reject" {
        return Ok(json!({"items": [], "folds": []}));
    }
    let count: usize = inputs
        .get("lr_count")
        .unwrap_or("0")
        .parse()
        .map_err(|_| AppError::BadRequest("Invalid learning review item count".into()))?;
    if count > crate::application::learning::limits::MAX_PROPOSED_CHANGES {
        return Err(AppError::BadRequest(
            "Too many learning review items".into(),
        ));
    }
    let mut items = Vec::new();
    for i in 0..count {
        if inputs.get(&format!("lr:{i}:keep")) != Some("1") {
            continue;
        }
        let op = inputs.get(&format!("lr:{i}:op")).unwrap_or("").trim();
        let kind = inputs.get(&format!("lr:{i}:kind")).unwrap_or("").trim();
        let raw_scope = inputs.get(&format!("lr:{i}:scope")).unwrap_or("").trim();
        let scope = decode_scope_value(raw_scope)?;
        let target = inputs
            .get(&format!("lr:{i}:target"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .unwrap_or(Value::Null);
        let text_val = if op == "retire" {
            Value::Null
        } else {
            let trimmed = inputs.get(&format!("lr:{i}:text")).unwrap_or("").trim();
            if trimmed.is_empty()
                || trimmed.len() > crate::application::learning::limits::MAX_LEARNING_TEXT_BYTES
            {
                return Err(AppError::BadRequest(format!(
                    "Item {} text must be 1–{} UTF-8 bytes",
                    i + 1,
                    crate::application::learning::limits::MAX_LEARNING_TEXT_BYTES
                )));
            }
            json!(trimmed)
        };
        let label_val = if kind == "example" && op != "retire" {
            let trimmed = inputs.get(&format!("lr:{i}:label")).unwrap_or("").trim();
            if trimmed.is_empty()
                || trimmed.len() > crate::application::learning::limits::MAX_EXAMPLE_LABEL_BYTES
            {
                return Err(AppError::BadRequest(format!(
                    "Item {} example label must be 1–{} UTF-8 bytes",
                    i + 1,
                    crate::application::learning::limits::MAX_EXAMPLE_LABEL_BYTES
                )));
            }
            json!(trimmed)
        } else {
            Value::Null
        };
        let level: i16 = inputs
            .get(&format!("lr:{i}:level"))
            .unwrap_or("0")
            .trim()
            .parse()
            .ok()
            .filter(|lvl| (0..=9).contains(lvl))
            .ok_or_else(|| {
                AppError::BadRequest(format!("Item {} access level must be 0–9", i + 1))
            })?;
        let rationale = inputs
            .get(&format!("lr:{i}:rationale"))
            .unwrap_or("")
            .trim()
            .to_owned();
        items.push(json!({
            "keep": true,
            "op": op,
            "scope": scope,
            "target": target,
            "kind": kind,
            "text": text_val,
            "label": label_val,
            "level": level,
            "proposal_index": i,
            "rationale": rationale,
        }));
    }
    let fold_count: usize = inputs
        .get("lrf_count")
        .unwrap_or("0")
        .parse()
        .map_err(|_| AppError::BadRequest("Invalid learning fold count".into()))?;
    if fold_count > crate::application::learning::limits::MAX_FOLDS_PER_PASS {
        return Err(AppError::BadRequest("Too many learning fold items".into()));
    }
    let mut folds = Vec::new();
    for i in 0..fold_count {
        if inputs.get(&format!("lrf:{i}:keep")) != Some("1") {
            continue;
        }
        let raw_scope = inputs.get(&format!("lrf:{i}:scope")).unwrap_or("").trim();
        let scope = decode_scope_value(raw_scope)?;
        let target_kind = inputs
            .get(&format!("lrf:{i}:target_kind"))
            .unwrap_or("")
            .trim();
        let target = match target_kind {
            "existing" => {
                let skill_id = inputs
                    .get(&format!("lrf:{i}:skill_id"))
                    .unwrap_or("")
                    .trim();
                let expected_revision_id = inputs
                    .get(&format!("lrf:{i}:expected_revision_id"))
                    .unwrap_or("")
                    .trim();
                json!({
                    "kind": "existing",
                    "skill_id": skill_id,
                    "expected_revision_id": expected_revision_id,
                })
            }
            "new" => {
                let slug = inputs.get(&format!("lrf:{i}:slug")).unwrap_or("").trim();
                let name = inputs.get(&format!("lrf:{i}:name")).unwrap_or("").trim();
                let description = inputs
                    .get(&format!("lrf:{i}:description"))
                    .unwrap_or("")
                    .trim();
                json!({
                    "kind": "new",
                    "slug": slug,
                    "name": name,
                    "description": description,
                })
            }
            _ => {
                return Err(AppError::BadRequest(format!(
                    "Fold {} has invalid target kind",
                    i + 1
                )));
            }
        };
        let instructions = inputs
            .get(&format!("lrf:{i}:instructions"))
            .unwrap_or("")
            .trim();
        if instructions.is_empty()
            || instructions.len()
                > crate::application::learning::limits::MAX_FOLD_INSTRUCTIONS_BYTES
        {
            return Err(AppError::BadRequest(format!(
                "Fold {} instructions must be 1–{} UTF-8 bytes",
                i + 1,
                crate::application::learning::limits::MAX_FOLD_INSTRUCTIONS_BYTES
            )));
        }
        let absorbs: Vec<Value> = inputs
            .get(&format!("lrf:{i}:absorbs"))
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| json!(s))
            .collect();
        if absorbs.is_empty() {
            return Err(AppError::BadRequest(format!(
                "Fold {} is missing absorbed learning IDs",
                i + 1
            )));
        }
        let rationale = inputs
            .get(&format!("lrf:{i}:rationale"))
            .unwrap_or("")
            .trim()
            .to_owned();
        folds.push(json!({
            "keep": true,
            "scope": scope,
            "target": target,
            "instructions": instructions,
            "absorbs": absorbs,
            "rationale": rationale,
        }));
    }
    Ok(json!({"items": items, "folds": folds}))
}

fn decode_scope_value(raw: &str) -> AppResult<Value> {
    if let Some(id) = raw.strip_prefix("dept:") {
        return Ok(json!({"kind": "department", "department_id": id}));
    }
    if let Some(id) = raw.strip_prefix("desk:") {
        return Ok(json!({"kind": "desk", "channel_id": id}));
    }
    if let Some(rest) = raw.strip_prefix("step:")
        && let Some((wf, step_key)) = rest.split_once(':')
    {
        return Ok(json!({"kind": "step", "workflow_id": wf, "step_key": step_key}));
    }
    Err(AppError::BadRequest("Invalid learning scope".into()))
}

fn parse_teach_form(inputs: &DecisionInputs) -> AppResult<Option<TeachMark>> {
    if inputs.get("teach_enabled") != Some("1") {
        return Ok(None);
    }
    let scope = match inputs.get("teach_scope").map(str::trim) {
        Some("desk") | None | Some("") => TeachScope::Desk,
        Some("department") => TeachScope::Department,
        Some("step") => TeachScope::Step,
        Some(_) => return Err(AppError::BadRequest("Invalid teaching scope".into())),
    };
    let note = inputs.get("teach_note").unwrap_or("").to_owned();
    let (step_key, expected_label) = if scope == TeachScope::Step {
        let step = inputs
            .get("teach_step_key")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let raw_label = inputs
            .get("teach_expected_label")
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let label = match raw_label {
            Some(raw) => {
                if let Some((prefix, label_part)) = raw.split_once("::") {
                    let Some(ref selected_step) = step else {
                        return Err(AppError::BadRequest(
                            "Select the step matching the expected label".into(),
                        ));
                    };
                    if prefix != selected_step {
                        return Err(AppError::BadRequest(
                            "Expected label does not belong to the selected step".into(),
                        ));
                    }
                    Some(label_part.to_owned())
                } else {
                    Some(raw.to_owned())
                }
            }
            None => None,
        };
        (step, label)
    } else {
        (None, None)
    };
    Ok(Some(TeachMark {
        scope,
        step_key,
        expected_label,
        note,
    }))
}

pub async fn ui_comment(
    State(engine): State<Engine>,
    user: AuthenticatedUser,
    Path(decision): Path<Uuid>,
    Form(form): Form<CommentForm>,
) -> AppResult<Html<String>> {
    let company_id = page_company(&engine, decision).await?;
    let inputs = DecisionFormInputs::Comment(DecisionInputs {
        values: [
            ("command_key".into(), form.command_key.clone()),
            ("body".into(), form.body.clone()),
        ]
        .into_iter()
        .collect(),
    });
    let result = comment_command(
        &engine,
        company_id,
        &user,
        decision,
        CommentBody {
            command_key: form.command_key,
            body: form.body,
        },
    )
    .await
    .map(|_| "Comment posted");
    section_after(&engine, company_id, &user, decision, result, Some(&inputs)).await
}

#[cfg(test)]
mod teach_form_tests {
    use super::*;

    fn inputs(pairs: &[(&str, &str)]) -> DecisionInputs {
        DecisionInputs {
            values: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn learning_capture_parse_teach_form_handles_grouped_labels_and_rejects_mismatch() {
        assert_eq!(parse_teach_form(&inputs(&[])).unwrap(), None);
        let parsed = parse_teach_form(&inputs(&[
            ("teach_enabled", "1"),
            ("teach_scope", "step"),
            ("teach_step_key", "triage"),
            ("teach_expected_label", "triage::billing"),
            ("teach_note", "Route invoices to billing"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.scope, TeachScope::Step);
        assert_eq!(parsed.step_key.as_deref(), Some("triage"));
        assert_eq!(parsed.expected_label.as_deref(), Some("billing"));
        assert_eq!(parsed.note, "Route invoices to billing");

        // Mismatched `<step>::<label>` prefix is rejected.
        let mismatch = parse_teach_form(&inputs(&[
            ("teach_enabled", "1"),
            ("teach_scope", "step"),
            ("teach_step_key", "triage"),
            ("teach_expected_label", "other_step::billing"),
        ]));
        assert!(matches!(mismatch, Err(AppError::BadRequest(_))));

        // Desk scope ignores residual step/label dropdown values.
        let desk = parse_teach_form(&inputs(&[
            ("teach_enabled", "1"),
            ("teach_scope", "desk"),
            ("teach_step_key", "triage"),
            ("teach_expected_label", "triage::billing"),
            ("teach_note", "Be concise"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(desk.scope, TeachScope::Desk);
        assert_eq!(desk.step_key, None);
        assert_eq!(desk.expected_label, None);
    }

    #[test]
    fn learning_pass_parse_learning_review_form_handles_approve_drop_and_unblocked_reject() {
        let dept = Uuid::new_v4().to_string();
        let desk = Uuid::new_v4().to_string();

        // Reject succeeds with empty items even when item text is empty/invalid.
        let rejected = parse_learning_review_form(
            &inputs(&[
                ("lr_count", "1"),
                ("lr:0:keep", "1"),
                ("lr:0:op", "add"),
                ("lr:0:kind", "rule"),
                ("lr:0:scope", &format!("dept:{dept}")),
                ("lr:0:text", ""),
                ("lr:0:level", "0"),
                ("lr:0:rationale", "reason"),
            ]),
            "reject",
        )
        .unwrap();
        assert_eq!(rejected, json!({"items": [], "folds": []}));

        // Approve omits unchecked items (even if invalid) and keeps valid checked items.
        let approved = parse_learning_review_form(
            &inputs(&[
                ("lr_count", "2"),
                ("lr:0:keep", "0"),
                ("lr:0:op", "add"),
                ("lr:0:kind", "rule"),
                ("lr:0:scope", &format!("dept:{dept}")),
                ("lr:0:text", ""),
                ("lr:0:level", "0"),
                ("lr:0:rationale", "dropped"),
                ("lr:1:keep", "1"),
                ("lr:1:op", "add"),
                ("lr:1:kind", "rule"),
                ("lr:1:scope", &format!("desk:{desk}")),
                ("lr:1:text", "Verify invoice number first."),
                ("lr:1:level", "2"),
                ("lr:1:rationale", "Repeated feedback."),
            ]),
            "approve",
        )
        .unwrap();
        let items = approved["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["text"], "Verify invoice number first.");
        assert_eq!(items[0]["proposal_index"], 1);
        assert_eq!(items[0]["level"], 2);
        assert_eq!(items[0]["scope"]["kind"], "desk");
        assert_eq!(items[0]["scope"]["channel_id"], desk);

        // Approve refuses kept item with >512 UTF-8 bytes.
        let too_long = "é".repeat(300); // 600 UTF-8 bytes
        let err = parse_learning_review_form(
            &inputs(&[
                ("lr_count", "1"),
                ("lr:0:keep", "1"),
                ("lr:0:op", "add"),
                ("lr:0:kind", "rule"),
                ("lr:0:scope", &format!("dept:{dept}")),
                ("lr:0:text", &too_long),
                ("lr:0:level", "0"),
                ("lr:0:rationale", "reason"),
            ]),
            "approve",
        );
        assert!(matches!(err, Err(AppError::BadRequest(_))));
    }
}
