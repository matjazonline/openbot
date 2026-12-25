//! Bounded Gmail data at the workflow boundary. Values supplied by mail or the
//! model never determine a tool, account, recipient, or attachment.

mod reply_syntax;

use crate::{
    app_error::{AppError, AppResult},
    application::integrations::{
        manifests::{GoogleMailboxAddress, GoogleMcpTool},
        screening,
    },
    domain::integrations::{IntegrationError, IntegrationResult, authority::AuthorizationSnapshot},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_ENVELOPE_BYTES: usize = 32 * 1024;
const MAX_MESSAGE_BYTES: usize = 12 * 1024;
const MAX_THREAD_MESSAGES: usize = 50;

pub(crate) fn identifier(value: &Value) -> IntegrationResult<&str> {
    let id = bounded_text(value, 128)?;
    if !id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(IntegrationError::Denied);
    }
    Ok(id)
}

fn bounded_text(value: &Value, bytes: usize) -> IntegrationResult<&str> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.len() <= bytes)
        .ok_or(IntegrationError::Denied)
}

fn header(value: &Value) -> IntegrationResult<&str> {
    let text = bounded_text(value, 1024)?;
    if text.chars().any(char::is_control) {
        return Err(IntegrationError::Denied);
    }
    Ok(text)
}

fn within(value: &Value, bytes: usize) -> IntegrationResult<()> {
    if serde_json::to_vec(value)
        .map_err(|_| IntegrationError::Invalid)?
        .len()
        > bytes
    {
        return Err(IntegrationError::Limit);
    }
    screening::inspect(value)
}

fn object(value: &Value) -> IntegrationResult<&Value> {
    if !value.is_object() {
        return Err(IntegrationError::Denied);
    }
    Ok(value)
}

fn structured(envelope: &Value) -> IntegrationResult<&Value> {
    within(envelope, MAX_ENVELOPE_BYTES)?;
    if envelope.get("isError").and_then(Value::as_bool) != Some(false) {
        return Err(IntegrationError::Denied);
    }
    object(&envelope["structuredContent"])
}

fn items(value: &Value, limit: usize) -> IntegrationResult<&[Value]> {
    let items = value
        .as_array()
        .filter(|items| items.len() <= limit)
        .ok_or(IntegrationError::Denied)?;
    let mut ids = BTreeSet::new();
    for item in items {
        if !ids.insert(identifier(&item["id"])?) {
            return Err(IntegrationError::Denied);
        }
    }
    Ok(items)
}

fn optional_header(value: &Value) -> IntegrationResult<Option<&str>> {
    if value.is_null() {
        return Ok(None);
    }
    header(value).map(Some)
}

pub(crate) fn search(envelope: &Value) -> IntegrationResult<Value> {
    let content = structured(envelope)?;
    let threads = if content.get("threads").is_none() {
        &[]
    } else {
        items(&content["threads"], 10)?
    };
    let next = if content["nextPageToken"].is_null() {
        None
    } else {
        Some(bounded_text(&content["nextPageToken"], 4096)?)
    };
    Ok(json!({
        "threads":threads.iter().map(|thread| json!({"id":thread["id"]})).collect::<Vec<_>>(),
        "next_page_token":next,
        "incomplete":next.is_some(),
        "omitted_content":true
    }))
}

pub(crate) fn thread(envelope: &Value, thread_id: &Value) -> IntegrationResult<Value> {
    let content = structured(envelope)?;
    if identifier(&content["id"])? != identifier(thread_id)? {
        return Err(IntegrationError::Denied);
    }
    let messages = items(&content["messages"], MAX_THREAD_MESSAGES)?;
    if messages.is_empty()
        || content.get("nextPageToken").is_some()
        || content
            .get("messageCount")
            .is_some_and(|count| count.as_u64() != Some(messages.len() as u64))
    {
        return Err(IntegrationError::Denied);
    }
    let visible = messages
        .iter()
        .map(|message| -> IntegrationResult<_> {
            if !message["threadId"].is_null()
                && identifier(&message["threadId"])? != identifier(thread_id)?
            {
                return Err(IntegrationError::Denied);
            }
            Ok(json!({
                "id":message["id"],
                "sender":optional_header(&message["sender"])?,
                "subject":optional_header(&message["subject"])?,
                "date":optional_header(&message["date"])?
            }))
        })
        .collect::<IntegrationResult<Vec<_>>>()?;
    let incomplete = visible.iter().any(|message| {
        ["sender", "subject", "date"]
            .iter()
            .any(|key| message[*key].is_null())
    });
    Ok(json!({"id":thread_id,"messages":visible,"incomplete":incomplete,"omitted_content":true}))
}

pub(crate) fn recipient(value: &Value) -> IntegrationResult<GoogleMailboxAddress> {
    GoogleMailboxAddress::parse(header(value)?)
}

pub(crate) fn reply_sender(
    sender: &str,
    own_email: Option<&str>,
) -> IntegrationResult<GoogleMailboxAddress> {
    let address = GoogleMailboxAddress::parse(sender)?;
    if own_email
        .map(GoogleMailboxAddress::parse)
        .transpose()?
        .is_some_and(|own| own == address)
        || own_email.is_some_and(|own| own.eq_ignore_ascii_case(sender))
    {
        return Err(IntegrationError::Denied);
    }
    Ok(address)
}

pub(crate) struct SelectedMessage<'a> {
    pub id: &'a str,
    pub thread: &'a str,
    pub sender: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
}

pub(crate) fn optional_thread(value: &Value) -> IntegrationResult<Option<&str>> {
    if value.is_null() {
        Ok(None)
    } else {
        identifier(value).map(Some)
    }
}

pub(crate) fn message<'a>(
    envelope: &'a Value,
    message_id: &Value,
    selected_thread: Option<&str>,
) -> IntegrationResult<SelectedMessage<'a>> {
    let content = structured(envelope)?;
    let id = identifier(&content["id"])?;
    let thread = identifier(&content["threadId"])?;
    if id != identifier(message_id)? || selected_thread.is_some_and(|selected| selected != thread) {
        return Err(IntegrationError::Denied);
    }
    let sender = header(&content["sender"])?;
    GoogleMailboxAddress::parse(sender)?;
    Ok(SelectedMessage {
        id,
        thread,
        sender,
        subject: header(&content["subject"])?,
        text: bounded_text(&content["plaintextBody"], MAX_MESSAGE_BYTES)?,
    })
}

impl SelectedMessage<'_> {
    pub(crate) fn confirm(&self, input: &Value, own_email: Option<&str>) -> IntegrationResult<()> {
        let confirmed = GoogleMailboxAddress::parse(header(&input["recipient"])?)?;
        let sender = reply_sender(self.sender, own_email)?;
        if confirmed != sender || input["recipient"].as_str() != Some(self.sender) {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    pub(crate) fn model_input(&self) -> IntegrationResult<Value> {
        let input = json!({"subject":self.subject,"plaintextBody":self.text});
        within(&input, MAX_MESSAGE_BYTES)?;
        Ok(input)
    }

    pub(crate) fn reply(&self, output: &Value) -> IntegrationResult<Value> {
        let body = reply_text(output)?;
        let subject = crate::application::integrations::manifests::reply_subject(self.subject);
        let request =
            json!({"replyToMessageId":self.id,"to":[self.sender],"subject":subject,"body":body});
        GoogleMcpTool::CreateDraft.validate_arguments(&request)?;
        within(&request, 8 * 1024)?;
        Ok(request)
    }
}

pub(crate) fn reply_text(output: &Value) -> IntegrationResult<&str> {
    let text = bounded_text(output, 4096)?;
    if text
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\t' | '\r' | '\n'))
        || reply_syntax::has_directive(text)
    {
        return Err(IntegrationError::Denied);
    }
    within(output, 8192)?;
    crate::application::integrations::screening::inspect(output)?;
    Ok(text)
}

pub(crate) fn draft(envelope: &Value, selected_thread: &str) -> IntegrationResult<Value> {
    let result = structured(envelope)?;
    let draft_id = identifier(&result["id"])?;
    let thread_id = identifier(&result["threadId"])?;
    if thread_id != selected_thread {
        return Err(IntegrationError::Denied);
    }
    Ok(json!({"draft_id":draft_id,"thread_id":thread_id}))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyEvidence {
    pub thread_id: String,
    pub account_label: String,
    pub read_execution: uuid::Uuid,
    pub read_operation_digest: String,
    pub read_result_digest: String,
    pub source: ReplySource,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplySource {
    Model {
        execution: uuid::Uuid,
        result_digest: String,
    },
    Calendar {
        authorization: Box<crate::domain::integrations::authority::AuthorizationSnapshot>,
        operation_digest: String,
        result_digest: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionEvidence {
    MessageRead { thread_id: Option<String> },
    Reply(ReplyEvidence),
}

impl ActionEvidence {
    pub(crate) fn reply(&self) -> Option<&ReplyEvidence> {
        match self {
            Self::Reply(proof) => Some(proof),
            _ => None,
        }
    }

    pub(crate) fn message_thread(&self) -> IntegrationResult<Option<&str>> {
        match self {
            Self::MessageRead { thread_id } => Ok(thread_id.as_deref()),
            _ => Err(IntegrationError::Denied),
        }
    }
}

pub(crate) fn project_reply(inputs: &Value) -> IntegrationResult<Value> {
    let read = &inputs["selected"];
    let reply = message(read, &inputs["message_id"], None)?.reply(&inputs["reply"])?;
    crate::application::integrations::screening::inspect(&reply)?;
    Ok(reply)
}

/// Only a linear path may reach the Gmail reply effect. The content proof is
/// repeated from the actual receipts and frozen agent output at execution.
pub(crate) fn validate_graph(
    bundle: &super::publication::PublishedBundle,
    mcp: &[super::lifecycle::PublishedMcpSelection],
) -> crate::app_error::AppResult<()> {
    use crate::domain::workflow::{Binding, Routes, TransitionTarget};
    let gmail: Vec<_> = mcp
        .iter()
        .filter(|selection| {
            selection.google_evidence.as_ref().is_some_and(|evidence| {
                evidence.authorization.destination.as_str()
                    == crate::application::integrations::manifests::GMAIL_MCP_ENDPOINT
            })
        })
        .collect();
    if gmail.is_empty() || super::calendar::schedules_reply(bundle) {
        return Ok(());
    }
    let reject = || {
        crate::app_error::AppError::BadRequest(
            "Gmail MCP workflows must use a supported selection and reply sequence".into(),
        )
    };
    let definition = bundle.compiled().graph().definition();
    if !bundle.children().is_empty()
        || definition.resources.len() != 1
        || !bundle.compiled().role_references().is_empty()
        || gmail.len() != mcp.len()
        || gmail.len()
            != bundle
                .snapshots()
                .tools
                .iter()
                .filter(|tool| tool.contract.connection.is_some())
                .count()
    {
        return Err(reject());
    }
    let mut path = Vec::new();
    let mut steps = Vec::new();
    let mut visited = BTreeSet::new();
    let mut id = &definition.entry;
    loop {
        if path.len() == 5 || !visited.insert(id) {
            return Err(reject());
        }
        let step = definition.steps.get(id).ok_or_else(reject)?;
        if step.final_error.is_some() {
            return Err(reject());
        }
        let kind = match step.step_type.as_str() {
            "mcp.call" => {
                let (Some(Binding::Literal(slot)), Some(Binding::Literal(tool))) =
                    (step.inputs.get("connection"), step.inputs.get("tool"))
                else {
                    return Err(reject());
                };
                let tool = tool.as_str().ok_or_else(reject)?;
                if step.inputs.contains_key("idempotency_key")
                    || !gmail.iter().any(|selection| {
                        slot.as_str() == Some(selection.slot.as_str())
                            && tool == selection.tool_name.as_str()
                    })
                {
                    return Err(reject());
                }
                tool
            }
            "agent.run" => {
                let Some(Binding::Literal(agent)) = step.inputs.get("agent") else {
                    return Err(reject());
                };
                if step.inputs.len() != 3
                    || !bundle
                        .snapshots()
                        .agents
                        .iter()
                        .any(|reference| agent.as_str() == Some(reference.key.as_str()))
                {
                    return Err(reject());
                }
                "agent.run"
            }
            kind @ ("gmail.reply" | "data.map") => kind,
            _ => return Err(reject()),
        };
        path.push(kind);
        steps.push((id, step));
        match &step.routes {
            Routes::Success(TransitionTarget::Step(next)) => id = next,
            Routes::Success(TransitionTarget::End) => break,
            _ => return Err(reject()),
        }
    }
    if visited.len() != definition.steps.len()
        || !matches!(
            path.as_slice(),
            ["search_threads" | "get_thread" | "get_message"]
                | ["search_threads" | "get_thread" | "get_message", "data.map"]
                | [
                    "get_message",
                    "agent.run",
                    "gmail.reply",
                    "create_draft",
                    "data.map"
                ]
        )
    {
        return Err(reject());
    }
    if let [
        (read, get),
        (model, agent),
        (projection, reply),
        (write, draft),
        (_, terminal),
    ] = steps.as_slice()
    {
        let path = |step, field| format!("/steps/{step}/output{field}");

        fn object(value: Option<&Binding>) -> Option<&std::collections::BTreeMap<String, Binding>> {
            match value {
                Some(Binding::Object(fields)) => Some(fields),
                _ => None,
            }
        }
        let get_arguments = object(get.inputs.get("arguments")).ok_or_else(reject)?;
        let context = object(agent.inputs.get("context")).ok_or_else(reject)?;
        let approval_required = gmail.iter().any(|entry| {
            entry.tool_name.as_str() == "create_draft"
                && entry
                    .google_evidence
                    .as_ref()
                    .is_some_and(|evidence| evidence.approval_required)
        });
        if get_arguments.len() != 2
            || !reference(get_arguments.get("messageId"), "/input/message_id")
            || !matches!(get_arguments.get("messageFormat"), Some(Binding::Literal(value)) if value.as_str() == Some("PLAIN_TEXT"))
            || context.len() != 2
            || !reference(
                context.get("subject"),
                &path(read, "/structuredContent/subject"),
            )
            || !reference(
                context.get("plaintextBody"),
                &path(read, "/structuredContent/plaintextBody"),
            )
            || !reference(reply.inputs.get("selected"), &path(read, ""))
            || !reference(reply.inputs.get("message_id"), "/input/message_id")
            || !reference(reply.inputs.get("reply"), &path(model, ""))
            || !reference(draft.inputs.get("arguments"), &path(projection, ""))
            || !is_draft_reference(terminal, write)
        {
            return Err(reject());
        }
        if approval_required {
            let approval = object(draft.inputs.get("approval")).ok_or_else(reject)?;
            if approval.len() != 2
                || !reference(approval.get("reviewers"), "/params/reviewers")
                || !reference(approval.get("deadline"), "/run/deadline")
            {
                return Err(reject());
            }
        }
    }
    if gmail.len()
        != path
            .iter()
            .filter(|kind| {
                matches!(
                    **kind,
                    "get_message" | "get_thread" | "search_threads" | "create_draft"
                )
            })
            .count()
    {
        return Err(reject());
    }
    Ok(())
}

fn reference(value: Option<&crate::domain::workflow::Binding>, expected: &str) -> bool {
    use crate::domain::workflow::Binding;
    match value {
        Some(Binding::Reference(reference)) => reference.as_str() == expected,
        Some(Binding::Default {
            reference,
            fallback,
        }) => {
            reference.as_str() == expected
                && expected.contains("/structuredContent/")
                && matches!(fallback.as_ref(), Binding::Literal(value) if value.as_str() == Some(""))
        }
        _ => false,
    }
}

pub(crate) fn is_draft_reference(
    step: &crate::domain::workflow::StepDefinition,
    save: &crate::domain::workflow::StepId,
) -> bool {
    use crate::domain::workflow::{Binding, Routes, TransitionTarget};
    step.step_type.as_str() == "data.map"
        && step.final_error.is_none()
        && step.routes == Routes::Success(TransitionTarget::End)
        && matches!(step.inputs.get("value"), Some(Binding::Object(fields))
            if fields.len() == 2
                && reference(fields.get("draft_id"), &format!("/steps/{save}/output/structuredContent/id"))
                && reference(fields.get("thread_id"), &format!("/steps/{save}/output/structuredContent/threadId")))
}

#[derive(Clone, PartialEq)]
pub(crate) enum StepResult {
    Search {
        projection: Value,
        query: String,
        authorization: Box<AuthorizationSnapshot>,
    },
    Thread {
        projection: Value,
        authorization: Box<AuthorizationSnapshot>,
    },
    Message(Value),
    Draft(Value),
}

impl StepResult {
    pub(crate) fn authorization(&self) -> Option<&AuthorizationSnapshot> {
        match self {
            Self::Search { authorization, .. } | Self::Thread { authorization, .. } => {
                Some(authorization)
            }
            Self::Message(_) | Self::Draft(_) => None,
        }
    }
}

impl std::fmt::Debug for StepResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Search { .. } => f.debug_struct("Search").finish_non_exhaustive(),
            Self::Thread { .. } => f.debug_struct("Thread").finish_non_exhaustive(),
            Self::Message(projection) => f.debug_tuple("Message").field(projection).finish(),
            Self::Draft(projection) => f.debug_tuple("Draft").field(projection).finish(),
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublishedTool {
    pub app: crate::domain::integrations::AppId,
    pub slot: crate::domain::workflow::ResourceName,
    pub name: crate::domain::workflow::TypeName,
}

fn policy(bundle: &super::publication::PublishedBundle, inputs: &Value) -> Option<GoogleMcpTool> {
    let slot = inputs["connection"].as_str()?;
    let name = inputs["tool"].as_str()?;
    let tool = bundle.snapshots().google_tools.iter().find(|selection| {
        selection.slot.as_str() == slot
            && selection.name.as_str() == name
            && matches!(
                selection.app.as_str(),
                "gmail_mcp-read_only" | "gmail_mcp-reply_draft"
            )
    })?;
    GoogleMcpTool::for_app(&tool.app, name).ok()
}

pub(crate) fn check_inputs(
    bundle: &super::publication::PublishedBundle,
    inputs: &Value,
    context: &crate::domain::workflow::Context<'_>,
) -> AppResult<()> {
    let Some(policy) = policy(bundle, inputs) else {
        return Ok(());
    };
    let args = &inputs["arguments"];
    let input = context.input;
    let validation = policy.validate_arguments(args);
    if policy == GoogleMcpTool::SearchThreads {
        // These checks use only the saved input and evaluated arguments. A retry
        // cannot repair them, so pending recovery must settle the search as invalid input.
        if validation.is_err()
            || args["query"] != input["query"]
            || args["pageToken"] != input["page_token"]
        {
            return Err(AppError::BadRequest(
                "Invalid Gmail search arguments".into(),
            ));
        }
        return Ok(());
    }

    validation?;
    if !policy.read_only() {
        screening::inspect(args)?;
    }
    let valid = match policy {
        GoogleMcpTool::GetThread => args["threadId"] == input["thread_id"],
        GoogleMcpTool::GetMessage => args["messageId"] == input["message_id"],
        GoogleMcpTool::CreateDraft => {
            args["replyToMessageId"] == input["message_id"] && args["to"][0] == input["recipient"]
        }
        _ => false,
    };
    if !valid {
        return Err(IntegrationError::Denied.into());
    }
    Ok(())
}

pub(crate) fn check_result(
    bundle: &super::publication::PublishedBundle,
    activation: &super::activation::ActivatedExecution,
    output: &Value,
    selected_thread: Option<&Value>,
) -> IntegrationResult<()> {
    let args = &activation.inputs["arguments"];
    match policy(bundle, &activation.inputs) {
        Some(GoogleMcpTool::SearchThreads) => {
            search(output)?;
        }
        Some(GoogleMcpTool::GetThread) => {
            thread(output, &args["threadId"])?;
        }
        Some(GoogleMcpTool::GetMessage) => {
            let thread = selected_thread.map(optional_thread).transpose()?.flatten();
            message(output, &args["messageId"], thread)?;
        }
        Some(GoogleMcpTool::CreateDraft) => {
            identifier(&structured(output)?["id"])?;
        }
        _ if bundle
            .snapshots()
            .google_tools
            .iter()
            .any(|entry| entry.name.as_str() == "create_draft")
            && bundle.compiled().graph().definition().steps[&activation.step]
                .step_type
                .as_str()
                == "agent.run" =>
        {
            reply_text(output)?;
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn check_sample_reply(
    bundle: &super::publication::PublishedBundle,
    inputs: &Value,
    context: &crate::domain::workflow::Context<'_>,
    output: &Value,
) -> IntegrationResult<()> {
    if policy(bundle, inputs) != Some(GoogleMcpTool::CreateDraft) {
        return Ok(());
    }
    let mut messages = context
        .step_outputs
        .values()
        .filter(|value| value.pointer("/structuredContent/plaintextBody").is_some());
    let selected = message(
        messages.next().ok_or(IntegrationError::Denied)?,
        &context.input["message_id"],
        optional_thread(&context.input["thread_id"])?,
    )?;
    if messages.next().is_some() {
        return Err(IntegrationError::Denied);
    }
    selected.confirm(context.input, None)?;
    draft(output, selected.thread)?;
    Ok(())
}
