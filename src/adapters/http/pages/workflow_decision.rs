//! Exact human decision identities, artifacts and discussion over the production commands.
use super::*;
use crate::application::workflow::decisions::{DecisionSubject, DecisionView};
use crate::application::workflow::learning_steps::{LearningReviewSource, LearningReviewView};
use crate::application::workflow::provisioning::blueprint_review::BlueprintReview;
use std::collections::BTreeMap;

mod forms;

pub enum DecisionOutcome<'a> {
    Done(&'a str),
    Refused(&'a str),
}

/// Raw form values survive validation errors without being coerced through a JSON value first.
#[derive(Debug, Clone, Default)]
pub struct DecisionInputs {
    pub values: BTreeMap<String, String>,
}
pub enum DecisionFormInputs {
    Submission(DecisionInputs),
    Comment(DecisionInputs),
}
impl DecisionInputs {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }
}

pub fn workflow_decision_page(
    view: &DecisionView,
    review: Option<&BlueprintReview>,
    learning_review: Option<&LearningReviewView>,
) -> String {
    base_layout(
        view.subject.label(),
        &format!(
            r#"<main id="decision-shell" hx-history="false" class="mx-auto w-full max-w-3xl px-4 py-6">{}</main>"#,
            workflow_decision_section(view, review, learning_review, None, None)
        ),
    )
}

/// Whether the page computes a blueprint review for `view` (05C.3): only an open protected
/// action whose payload the viewer may read. This is the privacy boundary the adapter trusts.
pub fn shows_blueprint_review(view: &DecisionView) -> bool {
    !view.payload_restricted
        && view.subject == DecisionSubject::ProtectedAction
        && view.state == "waiting"
}

/// Whether the page renders the structured learning-proposal review view (`03` Batch B #4).
pub fn shows_learning_review(view: &DecisionView) -> bool {
    !view.payload_restricted
        && view.subject == DecisionSubject::Business
        && view
            .proposal
            .get("kind")
            .and_then(serde_json::Value::as_str)
            == Some("learning_review")
}

/// `review` is the plan of an `apply_blueprint` proposal computed for this viewer (05C.3).
/// `learning_review` is the viewer-gated projection of a `learning_review` proposal (`03` Batch B #4).
pub fn workflow_decision_section(
    view: &DecisionView,
    review: Option<&BlueprintReview>,
    learning_review: Option<&LearningReviewView>,
    outcome: Option<DecisionOutcome<'_>>,
    inputs: Option<&DecisionFormInputs>,
) -> String {
    if view.payload_restricted {
        return format!(
            r#"<section id="workflow-decision" hx-history="false"><p>Restricted run content</p><p>Run {} · step {} · {}</p></section>"#,
            view.run.as_uuid(),
            escape_html_text(view.step.as_str()),
            escape_html_text(&view.state)
        );
    }

    let submission = inputs.and_then(|inputs| match inputs {
        DecisionFormInputs::Submission(inputs) => Some(inputs),
        _ => None,
    });
    let comment = inputs.and_then(|inputs| match inputs {
        DecisionFormInputs::Comment(inputs) => Some(inputs),
        _ => None,
    });
    let banner = match outcome {
        None => String::new(),
        Some(DecisionOutcome::Done(message)) => format!(
            r#"<div role="status" class="alert alert-success text-sm">{}</div>"#,
            escape_html_text(message)
        ),
        Some(DecisionOutcome::Refused(message)) => form_error_banner(Some(message)),
    };
    let decision = view.decision.0;
    let open =
        view.state == "waiting" && view.submission.is_none() && view.deadline > chrono::Utc::now();
    let learning_view = learning_review.filter(|_| shows_learning_review(view));
    let artifact_section = if let Some(lr) = learning_view {
        let signal_review = |heading: &str, values: &[String]| {
            if values.is_empty() {
                return String::new();
            }
            let entries = values
                .iter()
                .map(|value| format!("<li>{}</li>", escape_html_text(value)))
                .collect::<String>();
            format!(
                r#"<h3 class="text-sm font-semibold">{heading}</h3><ul class="list-disc pl-5">{entries}</ul>"#
            )
        };
        let dismissals = signal_review("Feedback proposed for dismissal", &lr.dismissals);
        let refusals = signal_review("Changes the pass could not apply", &lr.refusals);
        let notes_html = if lr.notes.is_empty() {
            String::new()
        } else {
            let items: String = lr
                .notes
                .iter()
                .map(|n| {
                    let step_badge = n
                        .step_key
                        .as_deref()
                        .map(|sk| {
                            format!(
                                r#" <span class="badge badge-ghost badge-xs">{}</span>"#,
                                escape_html_text(sk)
                            )
                        })
                        .unwrap_or_default();
                    let open_link = n
                        .open_draft_href
                        .as_deref()
                        .map(|href| {
                            format!(
                                r#" <a class="btn btn-outline btn-xs" href="{}">Open draft</a>"#,
                                escape_html_attr(href)
                            )
                        })
                        .unwrap_or_default();
                    format!(
                        r#"<li class="flex flex-wrap items-center gap-2 text-sm"><span>{}</span>{step_badge}{open_link}</li>"#,
                        escape_html_text(&n.text)
                    )
                })
                .collect();
            format!(
                r#"<div class="rounded-box border border-base-300 bg-base-200 p-3 space-y-1">
                    <h3 class="text-xs font-semibold">Structural observations (not auto-applied)</h3>
                    <ul class="list-disc pl-5 space-y-1">{items}</ul>
                </div>"#
            )
        };
        let readonly_items = if !((view.can_submit || view.sandbox_control) && open) {
            learning_review_summary(lr)
        } else {
            String::new()
        };
        format!(
            r#"<section id="learning-review-header" class="space-y-2">
                <h2 class="font-semibold">Proposed learning updates · {dept}</h2>
                <p class="break-all font-mono text-xs">SHA-256 {digest}</p>
                {dismissals}{refusals}{notes_html}
                {readonly_items}
            </section>"#,
            dept = escape_html_text(&lr.department_name),
            digest = escape_html_text(&view.artifact_digest),
        )
    } else if !view.payload_restricted
        && let Some(booking) = view.proposal.get("calendar_booking")
    {
        let args = &view.proposal["arguments"];
        let text = |value: &serde_json::Value| escape_html_text(value.as_str().unwrap_or_default());
        let guests = args["attendees"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|attendee| text(&attendee["email"]))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            r#"<section class="space-y-2"><h2 class="font-semibold">Create Calendar event</h2>
            <dl><dt>Account</dt><dd>{account}</dd><dt>Calendar</dt><dd>Primary</dd>
            <dt>Summary</dt><dd>{summary}</dd><dt>Start</dt><dd>{start}</dd>
            <dt>End</dt><dd>{end}</dd><dt>Time zone</dt><dd>{zone}</dd>
            <dt>Guests</dt><dd>{guests}</dd><dt>Notifications</dt><dd>{notifications}</dd></dl>
            <p>Calendar will check this exact time for the account and all guests again before creating the event.</p></section>"#,
            account = text(&booking["account"]),
            summary = text(&args["summary"]),
            start = text(&args["startTime"]),
            end = text(&args["endTime"]),
            zone = text(&args["timeZone"]),
            guests = if guests.is_empty() {
                "None".to_owned()
            } else {
                guests
            },
            notifications = text(&args["notificationLevel"]),
        )
    } else if !view.payload_restricted
        && let Some(reply) = view.proposal.get("gmail_reply")
    {
        let arguments = &view.proposal["arguments"];
        let text = |value: &serde_json::Value| escape_html_text(value.as_str().unwrap_or_default());
        format!(
            r#"<section class="space-y-2"><h2 class="font-semibold">Save Gmail reply draft</h2>
            <dl><dt>Mailbox</dt><dd>{account}</dd><dt>Connection</dt><dd>{connection}</dd>
            <dt>Original message</dt><dd>{message}</dd>
            <dt>Thread</dt><dd>{thread}</dd><dt>Recipient</dt><dd>{recipient}</dd><dt>Subject</dt><dd>{subject}</dd></dl>
            <pre class="whitespace-pre-wrap">{body}</pre><p>{note}</p></section>"#,
            account = text(&reply["account"]),
            connection = text(&view.proposal["target"]["resource"]),
            message = text(&reply["message_id"]),
            thread = text(&reply["thread_id"]),
            recipient = text(&arguments["to"][0]),
            subject = text(&arguments["subject"]),
            body = text(&arguments["body"]),
            note = text(&reply["note"]),
        )
    } else if view.subject == DecisionSubject::ProtectedAction
        && !view.payload_restricted
        && let Some(sheets) = view.proposal.get("sheets_target")
    {
        let text = |value: &serde_json::Value| escape_html_text(value.as_str().unwrap_or("-"));
        let effect = match sheets["effect"].as_str() {
            Some("read") => "Read",
            Some("write") => "Write",
            _ => "Action",
        };
        let approval_mode = match sheets["approval_mode"].as_str() {
            Some("approval_required") => "Require approval",
            Some("auto_allowed") => "Auto-allow",
            _ => "Reviewed policy",
        };
        let values_preview = view
            .proposal
            .get("arguments")
            .and_then(|args| args.get("values"))
            .map(|values| {
                format!(
                    r#"<div class="space-y-1"><h3 class="text-xs font-semibold">Proposed row values</h3><pre class="overflow-x-auto whitespace-pre-wrap rounded-box bg-base-200 p-3 text-xs">{}</pre></div>"#,
                    pretty(values)
                )
            })
            .unwrap_or_default();
        format!(
            r#"<section class="space-y-2" data-sheets-approval-review><h2 class="font-semibold">Google Sheets action</h2>
            <p class="break-all font-mono text-xs">SHA-256 {digest}</p>
            <dl class="grid grid-cols-1 gap-1 text-sm sm:grid-cols-2">
                <dt class="font-semibold">Spreadsheet name</dt><dd>{name}</dd>
                <dt class="font-semibold">Spreadsheet ID</dt><dd class="font-mono text-xs break-all">{id}</dd>
                <dt class="font-semibold">Tab &amp; range</dt><dd class="font-mono text-xs">{range}</dd>
                <dt class="font-semibold">Tool &amp; effect</dt><dd><span class="font-mono">{tool}</span> ({effect})</dd>
                <dt class="font-semibold">Approval mode</dt><dd>{approval_mode}</dd>
                <dt class="font-semibold">Connection revision</dt><dd>{conn_rev} · policy rev {policy_rev}</dd>
            </dl>
            {values_preview}
            <p class="text-xs opacity-70">OpenBot rechecks current department grants and the compiled spreadsheet ID immediately before calling Google Sheets. OpenBot approval and Google's own sharing/confirmation policy are independent.</p></section>"#,
            digest = escape_html_text(&view.artifact_digest),
            name = text(&sheets["spreadsheet_name"]),
            id = text(&sheets["spreadsheet_id"]),
            range = text(&sheets["range"]),
            tool = text(&sheets["tool"]),
            conn_rev = sheets["connection_revision"]
                .as_i64()
                .map(|r| r.to_string())
                .unwrap_or_else(|| "-".into()),
            policy_rev = sheets["policy_revision"]
                .as_i64()
                .map(|r| r.to_string())
                .unwrap_or_else(|| "-".into()),
        )
    } else {
        format!(
            r#"<section class="space-y-2"><h2 class="font-semibold">Reviewed artifact</h2>
            <p class="break-all font-mono text-xs">SHA-256 {digest}</p>
            <pre class="overflow-x-auto whitespace-pre-wrap rounded-box bg-base-200 p-3 text-sm">{proposal}</pre></section>"#,
            digest = escape_html_text(&view.artifact_digest),
            proposal = pretty(&view.proposal),
        )
    };
    let learning_approvable = learning_view
        .map(|lr| forms::learning_review_approvable(lr, submission))
        .unwrap_or(true);
    let approvable = review.is_none_or(BlueprintReview::approvable) && learning_approvable;
    format!(
        r##"<section id="workflow-decision" hx-history="false" class="space-y-6">
        <header class="space-y-1"><h1 class="text-xl font-bold">{subject}</h1>
        <p class="text-sm">{title} · step {step}</p><p class="text-xs opacity-70">Decision {decision} · deadline {deadline}</p></header>
        {banner}{context}<p class="text-sm">Reviewers: {reviewers}</p>
        {artifact_section}
        {plan}{form}{history}{discussion}
        </section>"##,
        subject = view.subject.label(),
        title = escape_html_text(&view.context.workflow_title),
        step = escape_html_text(view.step.as_str()),
        deadline = escape_html_text(&view.deadline.to_rfc3339()),
        context = context(view),
        reviewers = view
            .reviewer_labels
            .iter()
            .map(|reviewer| escape_html_text(&reviewer.label))
            .collect::<Vec<_>>()
            .join(", "),
        plan = review
            .filter(|_| open && shows_blueprint_review(view))
            .map(blueprint_plan)
            .unwrap_or_default(),
        form = if (view.can_submit || view.sandbox_control) && open {
            forms::submission(view, submission, approvable, learning_view)
        } else {
            settled(view, submission, open)
        },
        history = history(view),
        discussion = discussion(view, open, comment),
    )
}

fn learning_review_summary(lr: &LearningReviewView) -> String {
    if lr.items.is_empty() && lr.folds.is_empty() {
        return r#"<p class="text-xs opacity-60">No proposed items.</p>"#.to_owned();
    }
    let rows: String = lr
        .items
        .iter()
        .map(|item| {
            let outsider = if item.external {
                r#" <span class="badge badge-warning badge-xs">Outsider-influenced pass</span>"#
            } else {
                ""
            };
            let effectiveness = render_learning_effectiveness(item);
            let sources: String = item
                .sources
                .iter()
                .map(|src| match src {
                    LearningReviewSource::Linked { label, href } => format!(
                        r#"<a class="link text-xs" href="{href}">{label}</a>"#,
                        href = escape_html_attr(href),
                        label = escape_html_text(label),
                    ),
                    LearningReviewSource::Restricted => {
                        r#"<span class="text-xs opacity-60">source restricted</span>"#.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let current = item
                .current_text
                .as_deref()
                .map(|t| {
                    format!(
                        r#"<p class="text-xs opacity-70">Current: {}</p>"#,
                        escape_html_text(t)
                    )
                })
                .unwrap_or_default();
            format!(
                r#"<li class="rounded-box border border-base-300 bg-base-200 p-3 space-y-1">
                    <div class="flex flex-wrap items-center gap-2 text-xs">
                        <span class="badge badge-outline badge-xs">{op}</span>
                        <span class="font-medium">{scope}</span>
                        <span class="badge badge-ghost badge-xs">L{level}</span>{outsider}
                    </div>
                    {current}
                    {effectiveness}
                    <p class="text-sm">{text}</p>
                    <p class="text-xs opacity-70">{rationale}</p>
                    <p class="text-xs">Sources: {sources}</p>
                </li>"#,
                op = escape_html_text(&item.op),
                scope = escape_html_text(&item.scope_label),
                level = item.level,
                text = escape_html_text(&item.text),
                rationale = escape_html_text(&item.rationale),
            )
        })
        .collect();
    let fold_rows: String = lr
        .folds
        .iter()
        .map(|fold| {
            format!(
                r#"<li class="rounded-box border border-base-300 bg-base-200 p-3 space-y-1">
                    <div class="flex flex-wrap items-center gap-2 text-xs">
                        <span class="badge badge-info badge-xs">fold</span>
                        <span class="font-medium">{scope}</span>
                        <span>→ {skill}</span>
                        <span class="badge badge-ghost badge-xs">{n} absorbed</span>
                    </div>
                    <p class="text-xs opacity-70">{rationale}</p>
                </li>"#,
                scope = escape_html_text(&fold.scope_label),
                skill = escape_html_text(&fold.skill_name),
                n = fold.absorbs.len(),
                rationale = escape_html_text(&fold.rationale),
            )
        })
        .collect();
    format!(r#"<ul class="space-y-2">{rows}{fold_rows}</ul>"#)
}

/// The proposal's plan as this reviewer would apply it: operations grouped by unit with their
/// call-outs, what the reviewer could not perform, and staleness (05C.3).
fn blueprint_plan(review: &BlueprintReview) -> String {
    let plan = match review {
        BlueprintReview::Unavailable { code, message } => {
            return format!(
                r#"<section id="blueprint-plan" class="space-y-2"><h2 class="font-semibold">Proposed changes</h2>
                <div role="alert" class="alert alert-warning text-sm">The plan cannot be computed for you ({code}): {message}. Approve is unavailable.</div></section>"#,
                code = escape_html_text(code),
                message = escape_html_text(message),
            );
        }
        BlueprintReview::Plan(plan) => plan,
    };
    let mut notices = String::new();
    if review.stale() {
        notices.push_str(&format!(
            r#"<div role="alert" class="alert alert-warning text-sm">This plan is stale: the units changed since the agent proposed it (proposed {proposed}, now {current}). Approve is unavailable; reject it so the agent plans again.</div>"#,
            proposed = escape_html_text(&plan.proposed_digest),
            current = escape_html_text(plan.current_digest.as_deref().unwrap_or("refused")),
        ));
    }
    if plan.not_permitted > 0 {
        notices.push_str(&format!(
            r#"<div role="alert" class="alert alert-warning text-sm">You could not perform {count} of these operations yourself, so you cannot approve them.</div>"#,
            count = plan.not_permitted,
        ));
    }
    if plan.omitted > 0 {
        notices.push_str(&format!(
            r#"<div role="alert" class="alert alert-warning text-sm">{count} more operations or carried procedures could not be shown in full; a plan this large cannot be approved here.</div>"#,
            count = plan.omitted,
        ));
    }
    let refusals: String = plan
        .refusals
        .iter()
        .map(|refusal| format!(r#"<li class="font-mono text-xs">{}</li>"#, pretty(refusal)))
        .collect();
    let refusals = if refusals.is_empty() {
        String::new()
    } else {
        format!(
            r#"<h3 class="font-semibold text-sm">Refusals</h3><ul class="space-y-1">{refusals}</ul>"#
        )
    };
    let units: String = plan
        .units
        .iter()
        .map(|unit| {
            let operations: String = unit
                .operations
                .iter()
                .map(|operation| {
                    let notes: String = operation
                        .notes
                        .iter()
                        .map(|note| {
                            format!(
                                r#"<li class="badge badge-outline h-auto whitespace-normal">{}</li>"#,
                                escape_html_text(note)
                            )
                        })
                        .collect();
                    let procedure = operation
                        .procedure
                        .as_ref()
                        .filter(|_| operation.permitted)
                        .map(|proc| {
                            let diff = proc
                                .previous_source
                                .as_deref()
                                .filter(|prev| *prev != proc.source.as_str())
                                .map(|prev| {
                                    let diff = crate::application::workflow::authoring::line_diff(
                                        prev,
                                        &proc.source,
                                    );
                                    format!(
                                        r#"<div class="space-y-1" data-procedure-diff="true"><p class="text-xs font-semibold">Changes from live published version</p>{}</div>"#,
                                        super::diff_block(
                                            &diff,
                                            "Live published version",
                                            "Proposed version"
                                        )
                                    )
                                })
                                .unwrap_or_default();
                            format!(
                                r#"<div class="space-y-2 rounded-box border border-base-300 bg-base-100 p-3" data-procedure-review="{id}">
                                <p class="text-sm font-semibold">Procedure: {title} <span class="font-mono text-xs opacity-70">{id}</span></p>
                                {diff}
                                <div class="space-y-1" data-procedure-source="true"><p class="text-xs font-semibold">Procedure YAML source</p>
                                <pre class="max-h-96 overflow-auto whitespace-pre-wrap rounded-box bg-base-200 p-3 font-mono text-xs">{source}</pre></div>
                                </div>"#,
                                id = proc.id,
                                title = escape_html_text(&proc.title),
                                source = escape_html_text(&proc.source),
                            )
                        })
                        .unwrap_or_default();
                    format!(
                        r#"<li class="space-y-2 rounded-box border border-base-300 p-2" data-op="{op}" data-permitted="{permitted}">
                        <p class="text-sm font-medium">{op}{refused}</p><ul class="flex flex-wrap gap-1 text-xs">{notes}</ul>
                        {procedure}
                        <pre class="overflow-x-auto whitespace-pre-wrap text-xs">{detail}</pre></li>"#,
                        op = escape_html_text(&operation.op),
                        permitted = operation.permitted,
                        refused = if operation.permitted {
                            ""
                        } else {
                            r#" <span class="badge badge-warning">Not permitted for you</span>"#
                        },
                        detail = pretty(&operation.detail),
                    )
                })
                .collect();
            format!(
                r#"<section class="space-y-1"><h3 class="font-semibold text-sm">Unit {unit}</h3><ul class="space-y-1">{operations}</ul></section>"#,
                unit = escape_html_text(&unit.unit),
            )
        })
        .collect();
    format!(
        r#"<section id="blueprint-plan" class="space-y-2"><h2 class="font-semibold">Proposed changes</h2>
        <p class="text-xs opacity-70">Planned for you now, as approving would apply it. Applying checks every operation again.</p>
        {notices}{refusals}{units}</section>"#
    )
}

fn pretty(value: &serde_json::Value) -> String {
    escape_html_text(&serde_json::to_string_pretty(value).unwrap_or_default())
}

fn context(view: &DecisionView) -> String {
    let company = view.context.company.as_uuid();
    let conversation = match (view.context.channel, view.context.thread) {
        (Some(channel), Some(thread)) => {
            let (href, label) = match view.context.trigger_message {
                Some(message) => (
                    format!(
                        "/ui/message?company_id={company}&channel_id={channel}&thread_id={thread}&message_id={message}"
                    ),
                    "Source message",
                ),
                None => (
                    format!("/ui?company_id={company}&channel_id={channel}&thread_id={thread}"),
                    "Conversation",
                ),
            };
            format!(
                r#"<a class="link" href="{}">{label}</a>"#,
                escape_html_attr(&href)
            )
        }
        _ => String::new(),
    };
    format!(
        r#"<section class="space-y-1 text-xs"><h2 class="font-semibold">Context</h2><p>{run} · {conversation}</p>
        <p class="break-all">Published version {version} · execution {execution} · decision revision {revision}</p></section>"#,
        run = run_chip(
            company,
            view.run.as_uuid(),
            if view.context.inspect_run {
                RunLinkAccess::Inspect
            } else {
                RunLinkAccess::Label
            }
        ),
        version = view.context.version.as_uuid(),
        execution = view.execution.as_uuid(),
        revision = view.revision
    )
}

fn settled(view: &DecisionView, inputs: Option<&DecisionInputs>, open: bool) -> String {
    let message = if open {
        "You can read and discuss this decision; only its assigned reviewers may submit it."
    } else {
        "This exact decision is closed or its deadline has passed. This link cannot submit to a later round."
    };
    let outcome=view.submission.as_ref().map(|submission|format!(r#"<p>Decided: <strong>{choice}</strong> at {at}.</p>
        <p class="whitespace-pre-wrap">{feedback}</p><details><summary class="link">Submitted data</summary><pre class="whitespace-pre-wrap">{data}</pre></details>"#,
        choice=escape_html_text(&submission.choice),at=escape_html_text(&submission.submitted_at.to_rfc3339()),
        feedback=escape_html_text(&submission.feedback),data=pretty(&submission.data))).unwrap_or_default();
    let unsent=inputs.map(|inputs|format!(r#"<details open><summary>Your unsubmitted input</summary><pre class="whitespace-pre-wrap text-xs">{}</pre></details>"#,
        pretty(&serde_json::to_value(inputs.values.iter().filter(|(key, _)| matches!(key.as_str(), "choice" | "feedback" | "data") || key.starts_with("data:")).collect::<BTreeMap<_,_>>()).unwrap_or_default()))).unwrap_or_default();
    format!(r#"<section class="space-y-2 text-sm"><p>{message}</p>{outcome}{unsent}</section>"#)
}

fn history(view: &DecisionView) -> String {
    let rows:String=view.history.iter().map(|entry|{
        let round=entry.round.map(|round|format!(" · round {round}")).unwrap_or_default();
        let choice=if entry.payload_restricted { "Restricted run content" } else { entry.choice.as_deref().unwrap_or(&entry.state) };
        format!(r#"<li class="space-y-1 rounded-box border border-base-300 p-3 text-xs">
            <a class="link" href="/ui/workflow-decisions/{id}">{subject} · {step}{round}{current}</a>
            <p>{choice} · {at}</p><p class="break-all font-mono">Artifact {digest}</p><p class="whitespace-pre-wrap">{feedback}</p></li>"#,
            id=entry.decision.0,subject=entry.subject.label(),step=escape_html_text(entry.step.as_str()),
            current=if entry.decision==view.decision {" (this decision)"}else{""},choice=escape_html_text(choice),
            at=escape_html_text(&entry.created_at.to_rfc3339()),digest=escape_html_text(&entry.artifact_digest),
            feedback=escape_html_text(entry.feedback.as_deref().unwrap_or("")))
    }).collect();
    format!(
        r#"<section class="space-y-2"><h2 class="font-semibold">Draft and decision history</h2>
        <p class="text-xs opacity-70">Exact artifacts and feedback in this run and its sibling revision rounds. Open a decision to inspect its draft.</p>
        <ol class="space-y-2">{rows}</ol>{more}</section>"#,
        more = if view.history_truncated {
            "<p class=\"text-xs\">Showing the newest 40 decisions from up to 20 recent rounds. Older history is omitted.</p>"
        } else {
            ""
        }
    )
}

fn discussion(view: &DecisionView, open: bool, inputs: Option<&DecisionInputs>) -> String {
    let comments:String=view.comments.iter().map(|comment|format!(r#"<li class="rounded-box border border-base-300 p-3 text-sm">
        <p class="whitespace-pre-wrap">{body}</p><p class="text-xs opacity-60">{at} · author {author}</p></li>"#,
        body=escape_html_text(&comment.body),at=escape_html_text(&comment.created_at.to_rfc3339()),author=comment.author_principal)).collect();
    let form = if open {
        format!(
            r##"<form hx-post="/ui/workflow-decisions/{decision}/comments" hx-target="#workflow-decision" hx-swap="outerHTML"
        hx-sync="#decision-shell:queue all" hx-disabled-elt="#workflow-decision button[type='submit']" class="space-y-2">
        <input type="hidden" name="command_key" value="{key}"><label class="fieldset"><span class="fieldset-legend">Comment</span>
        <textarea name="body" rows="2" required maxlength="16384" class="textarea w-full">
{body}</textarea></label>
        <p class="text-xs opacity-70">Add comment leaves the decision open. It does not approve, reject or request a revision.</p>
        <button type="submit" class="btn btn-sm">Add comment</button><span class="hidden text-sm [.htmx-request_&]:inline" role="status">Posting…</span></form>"##,
            decision = view.decision.0,
            key = escape_html_attr(
                inputs
                    .and_then(|inputs| inputs.get("command_key"))
                    .unwrap_or(&Uuid::new_v4().to_string())
            ),
            body = escape_html_text(inputs.and_then(|inputs| inputs.get("body")).unwrap_or(""))
        )
    } else {
        inputs
            .and_then(|inputs| inputs.get("body"))
            .map(|body| {
                format!(
                    r#"<p>Your unposted comment:</p><p class="whitespace-pre-wrap">{}</p>"#,
                    escape_html_text(body)
                )
            })
            .unwrap_or_default()
    };
    format!(
        r#"<section class="space-y-2"><h2 class="font-semibold">Discussion</h2><ul class="space-y-2">{comments}</ul>{form}</section>"#
    )
}

/// A single exact context message; no live-window owner or newest-message scrolling applies.
pub fn workflow_source_message_page(
    message: &crate::entities::message_view::ThreadMessageView,
    viewer_email: &crate::entities::value_objects::EmailAddress,
    scope: MessageScope,
    run_access: RunLinkAccess<'_>,
    sandbox_repliers: &[(Uuid, String)],
) -> String {
    let company = scope.company_id;
    let target_query = super::inbox_target_query(scope.target);
    let thread = message.thread_id;
    let id = message.canonical_id.as_uuid();
    let reply_form = if sandbox_repliers.is_empty() {
        String::new()
    } else {
        let choices = sandbox_repliers
            .iter()
            .map(|(principal, label)| {
                format!(
                    r#"<option value="{principal}">{}</option>"#,
                    escape_html_text(label)
                )
            })
            .collect::<String>();
        let key = Uuid::new_v4();
        format!(
            r#"<form method="post" action="/ui/message/sandbox-reply?company_id={company}&amp;{target_query}&amp;thread_id={thread}&amp;message_id={id}" class="space-y-2">
            <input type="hidden" name="command_key" value="{key}">
            <label class="fieldset"><span class="fieldset-legend">Simulate a reply as</span>
            <select class="select" name="author" required>{choices}</select></label>
            <label class="fieldset"><span class="fieldset-legend">Reply</span>
            <textarea class="textarea w-full" name="body" required></textarea></label>
            <label class="fieldset"><span class="fieldset-legend">Reply content level</span>
            <input class="input" type="number" name="content_level" min="0" max="9" value="0" required></label>
            <button type="submit" class="btn btn-outline">Submit sandbox reply</button>
        </form>"#
        )
    };
    base_layout(
        "Source message",
        &format!(
            r#"<main class="mx-auto w-full max-w-3xl space-y-4">
        <h1 class="text-xl font-bold">Source message</h1>
        <p class="break-all text-xs">Message {id}</p>
        <article id="source-message" tabindex="-1" autofocus>{bubble}</article>
        {reply_form}
        <a class="link" href="/ui?company_id={company}&amp;{target_query}&amp;thread_id={thread}">Open latest conversation</a>
        </main>"#,
            bubble = message_bubble_readonly(message, Some(viewer_email), scope, run_access),
        ),
    )
}

#[cfg(test)]
mod tests;

fn render_learning_effectiveness(
    item: &crate::application::workflow::learning_steps::LearningReviewItem,
) -> String {
    let count = match (item.runs_with, item.runs_with_feedback) {
        (Some(runs), Some(with_feedback)) => format!(
            r#"<p class="text-xs opacity-70" data-lr-effectiveness="1">{with_feedback} of {runs} runs had matching feedback in the 30 days before the pass.</p>"#
        ),
        _ => String::new(),
    };
    let idle = if item.idle {
        r#"<p class="text-xs opacity-70">Idle (&gt;90d)</p>"#
    } else {
        ""
    };
    format!("{count}{idle}")
}
