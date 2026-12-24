//! Published Calendar workflows use a fixed primary-calendar path.
use super::{lifecycle::PublishedMcpSelection, publication::PublishedBundle};
use crate::{
    app_error::{AppError, AppResult},
    application::{
        agent::{ActionEffect, ActionRecovery},
        integrations::manifests::{CALENDAR_MCP_ENDPOINT, GoogleMcpTool},
    },
    domain::workflow::{Binding, Routes, StepDefinition, TransitionTarget},
};

fn invalid() -> AppError {
    AppError::BadRequest(
        "Calendar MCP requires a manual primary-calendar workflow with its reviewed tools".into(),
    )
}

pub(crate) fn validate_graph(
    bundle: &PublishedBundle,
    selections: &[PublishedMcpSelection],
) -> AppResult<()> {
    let calendar: Vec<_> = selections
        .iter()
        .filter(|selection| {
            selection.google_evidence.as_ref().is_some_and(|evidence| {
                evidence.authorization.destination.as_str() == CALENDAR_MCP_ENDPOINT
            })
        })
        .collect();
    if calendar.is_empty() {
        return Ok(());
    }
    if calendar.len() != selections.len() {
        return validate_combined(bundle, selections, &calendar);
    }
    let definition = bundle.compiled().graph().definition();
    if !bundle.children().is_empty()
        || !bundle.snapshots().agents.is_empty()
        || !bundle.compiled().role_references().is_empty()
        || definition.resources.len() != 1
        || definition.resources[0].slot.as_str() != "calendar"
    {
        return Err(invalid());
    }
    let entry = definition
        .steps
        .get(&definition.entry)
        .ok_or_else(invalid)?;
    let first = selected_step(entry, "/input/arguments", &calendar)?;
    match (calendar.len(), definition.steps.len(), &entry.routes) {
        (1, 1, Routes::Success(TransitionTarget::End)) if first.read_only() => Ok(()),
        (2, 2, Routes::Success(TransitionTarget::Step(next)))
            if first == GoogleMcpTool::SuggestTime =>
        {
            let create = definition.steps.get(next).ok_or_else(invalid)?;
            if selected_step(create, "/input/event", &calendar)? != GoogleMcpTool::CreateEvent
                || create.routes != Routes::Success(TransitionTarget::End)
                || calendar[0].connection_id != calendar[1].connection_id
                || calendar[0]
                    .google_evidence
                    .as_ref()
                    .map(|e| &e.authorization)
                    != calendar[1]
                        .google_evidence
                        .as_ref()
                        .map(|e| &e.authorization)
            {
                return Err(invalid());
            }
            let contract = bundle
                .snapshots()
                .tools
                .iter()
                .find(|tool| {
                    tool.contract.name.as_str() == "create_event"
                        && tool.contract.connection.as_ref() == Some(&calendar[0].slot)
                })
                .ok_or_else(invalid)?;
            if contract.policy.effect != ActionEffect::Write
                || contract.policy.recovery != ActionRecovery::Reconcile
            {
                return Err(invalid());
            }
            Ok(())
        }
        _ => Err(invalid()),
    }
}

fn selected_step(
    step: &StepDefinition,
    input: &str,
    selections: &[&PublishedMcpSelection],
) -> AppResult<GoogleMcpTool> {
    let Some(Binding::Literal(name)) = step.inputs.get("tool") else {
        return Err(invalid());
    };
    if step.step_type.as_str() != "mcp.call"
        || step.final_error.is_some()
        || step.inputs.len() != if input == "/input/event" { 4 } else { 3 }
        || (input == "/input/event" && !approval(step))
        || !matches!(step.inputs.get("connection"), Some(Binding::Literal(slot)) if slot == "calendar")
        || !matches!(step.inputs.get("arguments"), Some(Binding::Reference(reference)) if reference.as_str() == input)
    {
        return Err(invalid());
    }
    let selection = selections
        .iter()
        .find(|selection| {
            selection.slot.as_str() == "calendar"
                && name.as_str() == Some(selection.tool_name.as_str())
        })
        .ok_or_else(invalid)?;
    let evidence = selection.google_evidence.as_ref().ok_or_else(invalid)?;
    let policy = GoogleMcpTool::for_app(&evidence.authorization.app, selection.tool_name.as_str())?;
    if evidence.approval_required != policy.approval_required() {
        return Err(invalid());
    }
    Ok(policy)
}

pub(crate) fn schedules_reply(bundle: &PublishedBundle) -> bool {
    bundle.snapshots().google_tools.iter().any(|tool| {
        tool.slot.as_str() == "calendar"
            && tool.app.as_str() == "calendar_mcp-read_only"
            && tool.name.as_str() == "suggest_time"
    }) && bundle
        .snapshots()
        .google_tools
        .iter()
        .any(|tool| tool.slot.as_str() == "mail" && tool.name.as_str() == "create_draft")
}

fn validate_combined(
    bundle: &PublishedBundle,
    selections: &[PublishedMcpSelection],
    calendar: &[&PublishedMcpSelection],
) -> AppResult<()> {
    let [suggestion] = calendar else {
        return Err(invalid());
    };
    let definition = bundle.compiled().graph().definition();
    if selections.len() != 3
        || !schedules_reply(bundle)
        || definition.resources.len() != 2
        || definition.steps.len() != 5
        || !bundle.children().is_empty()
        || !bundle.snapshots().agents.is_empty()
        || !bundle.compiled().role_references().is_empty()
    {
        return Err(invalid());
    }
    let mail = |name| {
        selections.iter().find(|row| {
            row.slot.as_str() == "mail"
                && row.tool_name.as_str() == name
                && row.google_evidence.as_ref().is_some_and(|e| {
                    e.authorization.app.as_str() == "gmail_mcp-reply_draft"
                        && e.authorization.destination.as_str()
                            == crate::application::integrations::manifests::GMAIL_MCP_ENDPOINT
                })
        })
    };
    let (get, draft) = (
        mail("get_message").ok_or_else(invalid)?,
        mail("create_draft").ok_or_else(invalid)?,
    );
    if get.connection_id != draft.connection_id || get.connection_id == suggestion.connection_id {
        return Err(invalid());
    }
    let (read_id, read) = definition
        .steps
        .get_key_value(&definition.entry)
        .ok_or_else(invalid)?;
    let (calendar_id, suggest) = successor(definition, read)?;
    let (render_id, render) = successor(definition, suggest)?;
    let (save_id, write) = successor(definition, render)?;
    let (_, finish) = successor(definition, write)?;
    validate_mail_read(read)?;
    if selected_step(suggest, "/input/arguments", calendar)? != GoogleMcpTool::SuggestTime
        || render.step_type.as_str() != "gmail.reply"
        || render.final_error.is_some()
        || render.inputs.len() != 3
        || !has_ref(render, "message_id", "/input/message_id")
        || !has_ref(render, "selected", &format!("/steps/{read_id}/output"))
        || !matches!(render.inputs.get("reply"), Some(Binding::Default { reference, fallback })
            if reference.as_str() == format!("/steps/{calendar_id}/output/_meta/openbot~1calendarReply")
                && matches!(fallback.as_ref(), Binding::Literal(value) if value == "No verified Calendar times."))
        || !mail_call(write, "create_draft")
        || !has_ref(write, "arguments", &format!("/steps/{render_id}/output"))
        || !super::gmail::is_draft_reference(finish, save_id)
        || (draft
            .google_evidence
            .as_ref()
            .is_some_and(|e| e.approval_required)
            && !approval(write))
    {
        return Err(invalid());
    }
    Ok(())
}

fn successor<'a>(
    definition: &'a crate::domain::workflow::WorkflowDefinition,
    step: &StepDefinition,
) -> AppResult<(&'a crate::domain::workflow::StepId, &'a StepDefinition)> {
    let Routes::Success(TransitionTarget::Step(next)) = &step.routes else {
        return Err(invalid());
    };
    definition.steps.get_key_value(next).ok_or_else(invalid)
}

fn has_ref(step: &StepDefinition, field: &str, path: &str) -> bool {
    reference(step.inputs.get(field), path)
}

fn reference(binding: Option<&Binding>, path: &str) -> bool {
    matches!(binding, Some(Binding::Reference(reference)) if reference.as_str() == path)
}

fn approval(step: &StepDefinition) -> bool {
    matches!(step.inputs.get("approval"), Some(Binding::Object(fields))
        if fields.len() == 2 && reference(fields.get("reviewers"), "/params/reviewers")
            && reference(fields.get("deadline"), "/run/deadline"))
}

fn mail_call(step: &StepDefinition, name: &str) -> bool {
    step.step_type.as_str() == "mcp.call"
        && step.final_error.is_none()
        && !step.inputs.contains_key("idempotency_key")
        && matches!(step.inputs.get("connection"), Some(Binding::Literal(slot)) if slot == "mail")
        && matches!(step.inputs.get("tool"), Some(Binding::Literal(tool)) if tool == name)
}

fn validate_mail_read(step: &StepDefinition) -> AppResult<()> {
    let Some(Binding::Object(args)) = step.inputs.get("arguments") else {
        return Err(invalid());
    };
    if !mail_call(step, "get_message")
        || step.inputs.len() != 3
        || args.len() != 2
        || !reference(args.get("messageId"), "/input/message_id")
        || !matches!(args.get("messageFormat"), Some(Binding::Literal(format)) if format == "PLAIN_TEXT")
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StepResult {
    List {
        projection: serde_json::Value,
        next: Option<serde_json::Value>,
        display_window: serde_json::Value,
        authorization: Box<crate::domain::integrations::authority::AuthorizationSnapshot>,
    },
    Event(serde_json::Value),
    Availability(serde_json::Value),
    AvailabilityLookupFailed,
    Created(serde_json::Value),
    GuardRefused(crate::application::integrations::dispatch::CalendarGuardFailure),
}

/// Sealed samples simulate the same conditional check without a session or vault.
pub(super) fn sample_result(
    bundle: &PublishedBundle,
    inputs: &serde_json::Value,
    context: &crate::domain::workflow::Context<'_>,
    output: &mut serde_json::Value,
) -> AppResult<Option<serde_json::Value>> {
    use crate::application::integrations::{calendar, manifests::GoogleMailboxAddress, screening};
    use serde_json::json;
    let Some(tool) = bundle.snapshots().google_tools.iter().find(|tool| {
        inputs["connection"] == "calendar"
            && tool.slot.as_str() == "calendar"
            && inputs["tool"].as_str() == Some(tool.name.as_str())
    }) else {
        return Ok(None);
    };
    let tool = GoogleMcpTool::for_app(&tool.app, tool.name.as_str())?;
    let args = &inputs["arguments"];
    tool.validate_arguments(args)?;
    screening::inspect(args)?;
    screening::inspect(output)?;
    match tool {
        GoogleMcpTool::ListEvents => {
            calendar::list_result(output, args)?;
        }
        GoogleMcpTool::GetEvent => {
            calendar::selected_event(output, &args["eventId"], &context.input["display_window"])?;
        }
        GoogleMcpTool::SuggestTime => {
            let suggest = calendar::Suggestion::parse(args)?;
            let owner = GoogleMailboxAddress::parse(
                context.input["calendar_owner"]
                    .as_str()
                    .ok_or_else(invalid)?,
            )?;
            suggest.check_owner(&owner)?;
            let availability = suggest.result(output)?;
            calendar::set_metadata(
                output,
                "openbot/calendarAvailability",
                availability.projection(),
            )?;
            calendar::set_metadata(output, "openbot/calendarReply", json!(availability.reply()))?;
        }
        GoogleMcpTool::CreateEvent => {
            let owner = GoogleMailboxAddress::parse(
                context.input["calendar_owner"]
                    .as_str()
                    .ok_or_else(invalid)?,
            )?;
            let booking = calendar::Booking::parse(args)?;
            let expected = booking.guard(owner.clone())?;
            let conditional = output["_meta"]
                .as_object_mut()
                .and_then(|meta| meta.remove("openbot/conditionalCheck"))
                .ok_or_else(invalid)?;
            let graph = bundle.compiled().graph().definition();
            let prior = context.step_outputs.get(&graph.entry).ok_or_else(invalid)?;
            let suggest = calendar::Suggestion::parse(&expected)?;
            if conditional["arguments"] != expected
                || context.input["arguments"] != expected
                || !suggest.result(prior)?.verified_exact()
                || !suggest.result(&conditional["result"])?.verified_exact()
            {
                return Err(invalid());
            }
            let receipt = booking.receipt(output, &owner)?;
            calendar::set_metadata(output, "openbot/calendarEvent", receipt)?;
            return Ok(Some(conditional));
        }
        _ => return Err(invalid()),
    }
    Ok(None)
}

pub(super) fn check_reply_input(
    bundle: &PublishedBundle,
    step: &crate::domain::workflow::StepId,
    context: &crate::domain::workflow::Context<'_>,
    prepared: &serde_json::Value,
) -> AppResult<()> {
    use crate::application::integrations::calendar::Suggestion;
    if !schedules_reply(bundle)
        || bundle.compiled().graph().definition().steps[step]
            .step_type
            .as_str()
            != "gmail.reply"
    {
        return Ok(());
    }
    let missing = || AppError::BadRequest("No verified Calendar times for this reply".into());
    let mut results = context
        .step_outputs
        .values()
        .filter(|value| value["_meta"].get("openbot/calendarAvailability").is_some());
    let result = results.next().ok_or_else(missing)?;
    if results.next().is_some() {
        return Err(missing());
    }
    let text = Suggestion::parse(&context.input["arguments"])?
        .result(result)?
        .reply()
        .ok_or_else(missing)?;
    if prepared["reply"] != text {
        return Err(missing());
    }
    Ok(())
}
