use super::*;
use crate::{
    adapters::http::pages::{escape_html_attr, escape_html_text},
    application::workflow::{
        gmail::StepResult,
        google_selection::GoogleSelection,
        reads::{GOOGLE_RERUN_REFUSAL, RunRerun},
    },
};
use serde_json::json;

const CHOICE_PAGE: i64 = 20;

pub(super) const ROUTE: &str = "/ui/workflow-runs/gmail-selection";

#[derive(Deserialize)]
pub(super) struct Target {
    company_id: Uuid,
    binding_id: Uuid,
    run_id: Option<Uuid>,
    execution_id: Option<Uuid>,
    rerun_of: Option<Uuid>,
}

pub(super) fn initial_url(company: Uuid, binding: Uuid) -> String {
    format!("{ROUTE}?company_id={company}&binding_id={binding}")
}

pub(super) async fn choose_target(
    ui: &Ui,
    company: CompanyId,
    run: &RunSummary,
    execution: Uuid,
    result: &StepResult,
    after: Option<Uuid>,
) -> AppResult<String> {
    let target = ChoiceTarget {
        company,
        actor: ui.actor()?,
        run,
        execution,
        calendar_authorization: None,
    };
    let run_id = run.run.as_uuid();
    let mut links = Vec::new();
    if let StepResult::Search { projection, .. } = result
        && !projection["next_page_token"].is_null()
        && let Some(original) = ui
            .engine
            .reads()
            .binding_summary(company, run.binding)
            .await?
        && let Some(link) = target
            .link(ui, &original, "search_threads", "Next search page")
            .await?
    {
        links.push(link);
    }
    let choice = match result {
        StepResult::Search { projection, .. }
            if projection["threads"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()) =>
        {
            Some(("get_thread", "Choose a thread"))
        }
        StepResult::Thread(_) => Some(("create_draft", "Choose a message to reply to")),
        _ => None,
    };
    if let Some((tool, label)) = choice {
        let page = ui
            .engine
            .reads()
            .list_google_binding_candidates(
                company,
                run.association,
                &crate::domain::workflow::TypeName::parse(tool)
                    .expect("static Gmail selection operation"),
                None,
                PageRequest::new(after, Some(CHOICE_PAGE))?,
            )
            .await?;
        for candidate in &page.items {
            if let Some(link) = target.link(ui, candidate, tool, label).await? {
                links.push(link);
            }
        }
        if page.more
            && let Some(last) = page.items.last()
        {
            let url = format!(
                "/ui/workflow-runs/{run_id}/steps/{execution}?company_id={company}&amp;gmail_after={}",
                last.binding.as_uuid()
            );
            links.push(format!(
                r#"<li><a class="link" href="{url}" hx-get="{url}" hx-target="closest section" hx-sync="closest section:replace" hx-swap="outerHTML">More Gmail workflows</a></li>"#
            ));
        }
    }
    let choices = if links.is_empty() {
        "<p>No ready Gmail workflow can use this result.</p>".into()
    } else {
        format!("<ul>{}</ul>", links.join(""))
    };
    Ok(format!(
        r#"<section hx-history="false" class="space-y-2"><h3>Review selection</h3>{choices}</section>"#
    ))
}

pub(super) async fn calendar_choices(
    ui: &Ui,
    company: CompanyId,
    run: &RunSummary,
    execution: Uuid,
    result: &crate::application::workflow::calendar::StepResult,
    after: Option<Uuid>,
) -> AppResult<String> {
    use crate::application::workflow::calendar::StepResult;
    let StepResult::List {
        projection,
        next,
        authorization,
        ..
    } = result
    else {
        return Ok(String::new());
    };
    let target = ChoiceTarget {
        company,
        actor: ui.actor()?,
        run,
        execution,
        calendar_authorization: Some(authorization),
    };
    let reads = ui.engine.reads();
    let mut links = Vec::new();
    if after.is_none()
        && next.is_some()
        && let Some(binding) = reads.binding_summary(company, run.binding).await?
        && let Some(link) = target
            .link(ui, &binding, "list_events", "Next Calendar page")
            .await?
    {
        links.push(link);
    }
    if projection["events"]
        .as_array()
        .is_some_and(|events| !events.is_empty())
    {
        let options = reads
            .list_google_binding_candidates(
                company,
                run.association,
                &crate::domain::workflow::TypeName::parse("get_event")
                    .expect("static Calendar operation"),
                Some(authorization),
                PageRequest::new(after, Some(CHOICE_PAGE))?,
            )
            .await?;
        for binding in &options.items {
            if let Some(link) = target
                .link(ui, binding, "get_event", "Inspect a Calendar event")
                .await?
            {
                links.push(link);
            }
        }
        if options.more
            && let Some(last) = options.items.last()
        {
            let url = format!(
                "/ui/workflow-runs/{}/steps/{execution}?company_id={company}&amp;calendar_after={}",
                run.run.as_uuid(),
                last.binding.as_uuid()
            );
            links.push(format!(
                r#"<li><a class="link" href="{url}" hx-get="{url}" hx-target="closest section" hx-sync="closest section:replace" hx-swap="outerHTML">More Calendar workflows</a></li>"#
            ));
        }
    }
    if links.is_empty() {
        return Ok(String::new());
    }
    Ok(format!(
        r#"<section hx-history="false"><ul>{}</ul></section>"#,
        links.join("")
    ))
}

struct ChoiceTarget<'a> {
    company: CompanyId,
    actor: WorkflowActor,
    run: &'a RunSummary,
    execution: Uuid,
    calendar_authorization:
        Option<&'a crate::domain::integrations::authority::AuthorizationSnapshot>,
}

impl ChoiceTarget<'_> {
    async fn link(
        &self,
        ui: &Ui,
        candidate: &crate::application::workflow::reads::BindingSummary,
        tool: &str,
        label: &str,
    ) -> AppResult<Option<String>> {
        if !candidate.active || candidate.association != self.run.association {
            return Ok(None);
        }
        let evidence = ui
            .engine
            .google_binding_evidence(self.company, self.actor, candidate.binding)
            .await;
        let evidence = match evidence {
            Ok(Some(evidence)) if evidence.revision == candidate.configuration_revision => evidence,
            Ok(_) | Err(AppError::NotFound(_) | AppError::Forbidden(_) | AppError::Conflict(_)) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if evidence.calendar_authorization.as_ref() != self.calendar_authorization
            || !evidence.operations.iter().any(|name| name == tool)
        {
            return Ok(None);
        }
        let (run_id, binding) = (self.run.run.as_uuid(), candidate.binding.as_uuid());
        Ok(Some(format!(
            r#"<li><a class="link" href="{ROUTE}?company_id={company}&amp;binding_id={binding}&amp;run_id={run_id}&amp;execution_id={execution}">{label} · {mailbox} · {id}</a></li>"#,
            company = self.company,
            execution = self.execution,
            mailbox = escape_html_text(&evidence.accounts.join(", ")),
            id = &binding.simple().to_string()[..8],
        )))
    }
}

async fn require_read_rerun(
    ui: &Ui,
    company: Uuid,
    original: Uuid,
    binding: Uuid,
) -> WorkflowResult<crate::domain::workflow::VersionId> {
    let view = ui.visible_run(company, original).await?;
    let missing = || AppError::NotFound("Gmail read run not found".into());
    if view.payload_restricted || view.detail.summary.binding.as_uuid() != binding {
        return Err(missing().into());
    }
    match view.detail.rerun {
        RunRerun::GoogleRead(version) | RunRerun::CalendarRead(version) => Ok(version),
        RunRerun::CalendarEventSelection => Err(AppError::Conflict(
            "Open a Calendar list result and choose an event to inspect.".into(),
        )
        .into()),
        RunRerun::Blocked => Err(AppError::Conflict(GOOGLE_RERUN_REFUSAL.into()).into()),
        RunRerun::Standard => Err(missing().into()),
    }
}

pub(super) async fn page(ui: Ui, Query(target): Query<Target>) -> WorkflowResult<Html<String>> {
    let company = ui.unit_company(target.company_id).await?.id;
    let actor = ui.actor()?;
    let binding = visible_binding(
        &ui.engine,
        super::super::company(company),
        actor,
        target.binding_id,
    )
    .await?;
    if let Some(original) = target.rerun_of {
        let version = require_read_rerun(&ui, company, original, target.binding_id).await?;
        if version != binding.version {
            return Err(AppError::Conflict(
                "The Google binding changed. Open the selection again".into(),
            )
            .into());
        }
    }
    let evidence = ui
        .engine
        .google_binding_evidence(super::super::company(company), actor, binding.binding)
        .await?
        .filter(|value| value.revision == binding.configuration_revision)
        .ok_or_else(|| AppError::NotFound("Ready Google binding not found".into()))?;
    let searches = evidence
        .operations
        .iter()
        .any(|name| name == "search_threads");
    let reads_thread = evidence.operations.iter().any(|name| name == "get_thread");
    let drafts = evidence
        .operations
        .iter()
        .any(|name| name == "create_draft");
    let calendar_tool = ["create_event", "suggest_time", "list_events", "get_event"]
        .into_iter()
        .find(|tool| evidence.operations.iter().any(|name| name == *tool));
    let scope = |run| crate::application::workflow::run_views::RunReadScope {
        company: super::super::company(company),
        run: RunId::new(run),
        viewer: actor,
    };
    let selection = |kind| {
        json!({"kind":kind,"run_id":target.run_id,"execution_id":target.execution_id,
        "binding_digest":evidence.digest,"accepted_policy_digest":evidence.screening_policy_digest})
    };
    let (_, forms) = match (target.run_id, target.execution_id) {
        (Some(run), Some(execution)) => {
            ui.visible_run(company, run).await?;
            let step = ui
                .engine
                .run_views()
                .step_view(scope(run), execution)
                .await?
                .filter(|step| !step.payload_restricted)
                .ok_or_else(|| AppError::NotFound("Gmail selection result not found".into()))?;
            if let Some(crate::application::workflow::calendar::StepResult::List {
                projection,
                next,
                display_window,
                authorization,
            }) = step.calendar
            {
                if evidence.calendar_authorization.as_ref() != Some(authorization.as_ref()) {
                    return Err(AppError::Conflict(
                        "Choose a workflow for the same Calendar account and review.".into(),
                    )
                    .into());
                }
                match (calendar_tool, next) {
                    (Some("list_events"), Some(next)) =>
                        ("page", vec![("Next Calendar page".to_owned(), selection("page"), next, false)]),
                    (Some("get_event"), _) => (
                        "search_result", projection["events"].as_array().into_iter().flatten().map(|event| (
                            format!("Inspect event {}", event["id"].as_str().unwrap_or_default()),
                            selection("search_result"),
                            json!({"arguments":{"eventId":event["id"]},"display_window":display_window}),
                            false
                        )).collect(),
                    ),
                    _ => return Err(AppError::BadRequest("No further Calendar page".into()).into()),
                }
            } else if calendar_tool.is_some() {
                return Err(AppError::BadRequest(
                    "Start this Calendar workflow with fresh input or a Calendar list result."
                        .into(),
                )
                .into());
            } else {
                match step.gmail {
                Some(StepResult::Search { projection, query }) if searches => {
                    let token = projection["next_page_token"].as_str().ok_or_else(|| AppError::BadRequest("No further search page".into()))?;
                    ("page",vec![("Next search page".to_string(),selection("page"),
                        json!({"query":query,"page_token":token,"arguments":{"query":query,"pageToken":token,"pageSize":10,"includeSpamTrash":false,"messageFormat":"MINIMAL"}}),false)])
                }
                Some(StepResult::Search { projection, .. }) if reads_thread => (
                    "search_result",projection["threads"].as_array().into_iter().flatten().map(|thread| (
                        format!("Open thread {}",thread["id"].as_str().unwrap_or_default()),
                        selection("search_result"),json!({"thread_id":thread["id"]}),false
                    )).collect()),
                Some(StepResult::Thread(projection)) if drafts => (
                    "thread",projection["messages"].as_array().into_iter().flatten().filter_map(|message| {
                        let sender = message["sender"].as_str()?;
                        Some((format!("Message {} · {} · {} · {}",message["id"].as_str()?,sender,
                            message["date"].as_str().unwrap_or("Date unavailable"),message["subject"].as_str().unwrap_or("Subject unavailable")),
                            selection("thread"),json!({"thread_id":projection["id"],"message_id":message["id"],"recipient":sender}),true))
                    }).collect()),
                _ => return Err(AppError::BadRequest("This binding cannot use the selected Gmail result".into()).into()),
            }
            }
        }
        (None, None) => {
            if calendar_tool == Some("get_event") {
                return Ok(Html(pages::base_layout(
                    "Inspect Calendar event",
                    "<p>Open a Calendar list result and choose an event to inspect.</p>",
                )));
            }
            let mode = if searches { "search" } else { "direct" };
            (
                mode,
                vec![(
                    pages::google_workflow_start_label(&evidence.operations).to_owned(),
                    json!({"kind":mode,"binding_digest":evidence.digest,
                "accepted_policy_digest":evidence.screening_policy_digest}),
                    json!(null),
                    drafts,
                )],
            )
        }
        _ => {
            return Err(
                AppError::BadRequest("Both source run and step are required".into()).into(),
            );
        }
    };
    let association = super::super::association_json(binding.association);
    let calendar_owner = evidence
        .accounts_by_slot
        .get("calendar")
        .map(String::as_str);
    let account = if let Some(owner) = calendar_owner {
        let calendar = format!("Calendar account {}", escape_html_text(owner));
        match evidence.accounts_by_slot.get("mail") {
            Some(mailbox) => format!("{calendar} · Gmail mailbox {}", escape_html_text(mailbox)),
            None => calendar,
        }
    } else {
        format!(
            "Mailbox {}",
            escape_html_text(&evidence.accounts.join(", "))
        )
    };
    let disclosed = escape_html_text(evidence.screening_disclosure);
    let revision = evidence.revision;
    let binding_id = evidence.binding_id.as_uuid();
    let title = if calendar_tool.is_some() {
        "Select Calendar input"
    } else {
        "Select Gmail input"
    };
    let mut html = format!(
        r#"<section hx-history="false" class="space-y-3">
        <h1 class="font-semibold">{title}</h1>
        <p>{account} · binding {binding_id} · revision {revision}</p><p>Association {}</p>
        <p>{disclosed}</p>"#,
        escape_html_text(&association.to_string())
    );
    if target.run_id.is_some() && calendar_tool.is_none() {
        html.push_str("<p>Only available Gmail metadata is shown. Message bodies and attachments are omitted.</p>");
    }
    for (label, selection, input, confirm) in forms {
        let label = escape_html_text(&label);
        let command = json!({"command_key":Uuid::new_v4().simple().to_string(),
            "expected_binding_revision":revision,"association":association,"selection":selection,"input":input,"rerun_of":target.rerun_of,
            "calendar_tool":calendar_tool,"calendar_reply":calendar_tool.is_some() && drafts});
        let command = escape_html_attr(&command.to_string());
        let fields = if !input.is_null() && confirm {
            format!(
                r#"<p>Confirm the recipient {}.</p><label><input type="checkbox" name="recipient_confirmed" required> Confirm recipient</label>"#,
                escape_html_text(input["recipient"].as_str().unwrap_or_default())
            )
        } else if !input.is_null() {
            String::new()
        } else if searches {
            r#"<label>Gmail query <input class="input" name="query" maxlength="256" required></label>"#.into()
        } else if reads_thread {
            r#"<label>Thread ID <input class="input" name="thread_id" maxlength="128" required></label>"#.into()
        } else if drafts {
            r#"<label>Message ID <input class="input" name="message_id" maxlength="128" required></label>
            <label>Thread ID (optional) <input class="input" name="thread_id" maxlength="128"></label>
            <label>Recipient address <input class="input" type="email" name="recipient" required></label>
            <p>Use a read-only lookup first if you do not know the sender address. Check Gmail Drafts before making another selection for an uncertain run.</p>
            <label><input type="checkbox" name="recipient_confirmed" required> Confirm recipient</label>"#.into()
        } else {
            r#"<label>Message ID <input class="input" name="message_id" maxlength="128" required></label>"#.into()
        };
        let fields = if input.is_null()
            && let Some(tool) = calendar_tool
        {
            let mut fields = calendar_fields(tool, calendar_owner);
            if drafts {
                fields.push_str(&mail_fields_for_calendar());
            }
            fields
        } else {
            fields
        };
        let product = if calendar_tool.is_some() {
            "Google Workspace"
        } else {
            "Gmail"
        };
        html.push_str(&format!(r#"<form class="space-y-2" method="post" data-submit="busy-once" data-pending-label="Starting…" action="{ROUTE}?company_id={company}&amp;binding_id={binding_id}">
            <h2>{label}</h2><input type="hidden" name="command" value="{command}">
            {fields}<label><input type="checkbox" name="accept" required> I accept {product} MCP screening</label>
            <button type="submit" class="btn btn-sm"><span data-label>Start</span><span data-progress class="loading loading-spinner loading-xs hidden" aria-hidden="true"></span></button></form>"#));
    }
    html.push_str("</section>");
    Ok(Html(pages::base_layout(title, &html)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FormCommand {
    command_key: String,
    expected_binding_revision: u64,
    association: super::super::AssociationBody,
    selection: GoogleSelection,
    input: serde_json::Value,
    rerun_of: Option<Uuid>,
    #[serde(default)]
    calendar_tool: Option<String>,
    #[serde(default)]
    calendar_reply: bool,
}

pub(super) async fn submit(
    ui: Ui,
    Query(target): Query<Target>,
    body: axum::body::Bytes,
) -> WorkflowResult<Response> {
    let company = ui.unit_company(target.company_id).await?.id;
    let form = FormFields::parse(&body);
    let mut command: FormCommand = serde_json::from_str(&form.text("command"))
        .map_err(|_| AppError::BadRequest("Select the Gmail input again".into()))?;
    if form.get("accept") != Some("on") {
        return Err(
            AppError::BadRequest("Accept the displayed MCP screening policy".into()).into(),
        );
    }
    if command.input.is_null() {
        command.input = if let Some(tool) = command.calendar_tool.as_deref() {
            calendar_input(&form, tool, command.calendar_reply)?
        } else if matches!(command.selection, GoogleSelection::Search { .. }) {
            let query = form.text("query");
            json!({"query":query,"arguments":{"query":query,"pageSize":10,"includeSpamTrash":false,"messageFormat":"MINIMAL"}})
        } else {
            serde_json::Value::Object(
                ["thread_id", "message_id", "recipient"]
                    .into_iter()
                    .filter_map(|field| {
                        form.get(field)
                            .filter(|value| !value.is_empty())
                            .map(|value| (field.to_owned(), json!(value)))
                    })
                    .collect(),
            )
        };
    }
    if !command.input["recipient"].is_null() && form.get("recipient_confirmed") != Some("on") {
        return Err(AppError::BadRequest("Confirm the recipient address".into()).into());
    }
    if let Some(original) = command.rerun_of {
        require_read_rerun(&ui, company, original, target.binding_id).await?;
    }
    let (run, _) = super::super::super::bindings::start_command(
        &ui.engine,
        company,
        ui.actor()?,
        target.binding_id,
        super::super::super::bindings::StartDetails {
            association: Some(command.association.into()),
            input: command.input,
            key: command.command_key,
            selection: Some(command.selection),
            expected_binding_revision: Some(command.expected_binding_revision),
            rerun_of: command.rerun_of,
            history_session: None,
        },
    )
    .await?;
    Ok(axum::response::Redirect::to(&format!(
        "/ui/workflow-runs?company_id={company}&run_id={}",
        run.as_uuid()
    ))
    .into_response())
}

fn calendar_fields(tool: &str, calendar_owner: Option<&str>) -> String {
    let mut fields = r#"<label>Start <input class="input" type="datetime-local" name="start" required></label>
        <label>End <input class="input" type="datetime-local" name="end" required></label>
        <label>Time zone <input class="input" name="zone" placeholder="Europe/Berlin" required></label>"#.to_owned();
    if tool != "list_events" {
        let owner = calendar_owner.map(escape_html_attr).unwrap_or_default();
        fields.push_str(&format!(r#"<label>Calendar account email <input class="input" type="email" name="calendar_owner" value="{owner}" required></label>
            <label>Guest addresses (separate with commas) <input class="input" name="guests"></label>
            <label><input type="checkbox" name="confirmed_guests" required> Confirm the interval, account and guests</label>"#));
    }
    if tool == "suggest_time" {
        fields.push_str(r#"<label>Duration in minutes <input class="input" type="number" min="1" max="480" name="duration" required></label>"#);
    }
    if tool == "create_event" {
        fields.push_str(r#"<label>Event summary <input class="input" name="summary" maxlength="1024" required></label>
            <label>Guest notifications <select class="select" name="notifications" required>
                <option value="">Choose notifications</option><option value="NONE">None</option>
                <option value="EXTERNAL_ONLY">External guests only</option><option value="ALL">All guests</option>
            </select></label>"#);
    }
    fields
}

fn mail_fields_for_calendar() -> String {
    r#"<label>Message ID <input class="input" name="message_id" maxlength="128" required></label>
        <label>Thread ID (optional) <input class="input" name="thread_id" maxlength="128"></label>
        <label>Reply recipient <input class="input" type="email" name="recipient" required></label>
        <label><input type="checkbox" name="recipient_confirmed" required> Confirm recipient</label>"#.to_owned()
}

fn calendar_input(form: &FormFields, tool: &str, reply: bool) -> AppResult<serde_json::Value> {
    use crate::application::integrations::{calendar, manifests::GoogleMailboxAddress};
    let wall_time = |name| {
        let mut time = form.text(name);
        if time.len() == 16 {
            time.push_str(":00");
        }
        time
    };
    let mut args = json!({"startTime":wall_time("start"),"endTime":wall_time("end"),"timeZone":form.text("zone")});
    calendar::Window::parse_for_input(&args)?;
    if tool == "list_events" {
        args["pageSize"] = json!(10);
        return Ok(json!({"arguments":args}));
    }
    if form.get("confirmed_guests") != Some("on") {
        return Err(AppError::BadRequest(
            "Confirm the interval, account and guests".into(),
        ));
    }
    let owner = GoogleMailboxAddress::parse(&form.text("calendar_owner"))?;
    let guests: Vec<_> = form
        .text("guests")
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(GoogleMailboxAddress::parse)
        .collect::<Result<_, _>>()?;
    if tool == "create_event" {
        args["attendees"] = json!(
            guests
                .iter()
                .map(|guest| json!({"email":guest.as_str()}))
                .collect::<Vec<_>>()
        );
        args["summary"] = json!(form.text("summary"));
        args["notificationLevel"] = json!(form.text("notifications"));
        return Ok(
            json!({"calendar_owner":owner.as_str(),"arguments":calendar::Booking::parse(&args)?.guard(owner)?,"event":args}),
        );
    }
    let mut people = guests;
    people.push(owner.clone());
    people.sort_unstable();
    args["attendeeEmails"] = json!(
        people
            .iter()
            .map(GoogleMailboxAddress::as_str)
            .collect::<Vec<_>>()
    );
    args["durationMinutes"] = json!(
        form.text("duration")
            .parse::<i64>()
            .map_err(|_| AppError::BadRequest(
                "Enter a duration between 1 and 480 minutes".into()
            ))?
    );
    calendar::Suggestion::parse(&args)?;
    let mut input = json!({"calendar_owner":owner.as_str(),"arguments":args});
    if reply {
        input["message_id"] = json!(form.text("message_id"));
        input["recipient"] = json!(form.text("recipient"));
        if let Some(thread) = form.get("thread_id").filter(|thread| !thread.is_empty()) {
            input["thread_id"] = json!(thread);
        }
    }
    Ok(input)
}
