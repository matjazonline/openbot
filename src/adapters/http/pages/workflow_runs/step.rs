//! One step of a run, loaded when its row opens: what it froze and produced, the agent it ran
//! with and that agent's frozen tools and skills, its model calls, action receipts and child
//! runs, and the worker attempts under a diagnostics disclosure.
use super::*;
use crate::application::workflow::run_views::{
    MAX_STEP_ITEMS, MAX_TOOL_CALL_FIELD_BYTES, StepView, ToolCallEntry, ToolCallTrail,
};

pub struct StepBodyView<'a> {
    pub company_id: Uuid,
    pub run: Uuid,
    pub step: &'a StepView,
    /// What the viewer may follow from the step's channel calls.
    pub calls: &'a super::CallAccess,
}

pub fn run_step_body(view: &StepBodyView<'_>) -> String {
    let step = view.step;
    let calls =
        super::calls::channel_calls(view.company_id, view.run, &step.channel_calls, view.calls);
    let practices = render_step_practices(&step.practices);
    if step.payload_restricted {
        return format!(
            "<p>Restricted run content</p><p>Step {} · created {}{}{} </p>{practices}{calls}",
            escape_html_text(&step.step),
            format_date_time(step.created_at),
            step.activated_at
                .map(|at| format!(" · started {}", format_date_time(at)))
                .unwrap_or_default(),
            step.completed_at
                .map(|at| format!(" · finished {}", format_date_time(at)))
                .unwrap_or_default()
        );
    }
    unrestricted_step_body(view)
}

fn render_step_practices(
    practices: &[crate::application::workflow::run_views::StepPracticeView],
) -> String {
    if practices.is_empty() {
        return String::new();
    }
    let items: String = practices
        .iter()
        .map(|practice| {
            let body = if practice.restricted {
                format!(
                    r#"<span class="italic opacity-70">Restricted practice (level {})</span>"#,
                    practice.access_level.as_i16()
                )
            } else {
                let text = escape_html_text(practice.text.as_deref().unwrap_or_default());
                match practice.label.as_deref() {
                    Some(label) => format!(
                        r#"<span>Corrected example: &ldquo;{text}&rdquo; &rarr; {}</span>"#,
                        escape_html_text(label)
                    ),
                    None => format!(r#"<span>{text}</span>"#),
                }
            };
            format!(
                r#"<li class="text-xs"><span class="font-semibold">{scope}</span> · <span class="badge badge-ghost badge-xs">{origin}</span> · <span class="font-mono opacity-70">{id}</span> · L{level}: {body}</li>"#,
                scope = escape_html_text(&practice.scope_label),
                origin = escape_html_text(practice.origin.as_str()),
                id = practice.id,
                level = practice.access_level.as_i16(),
            )
        })
        .collect();
    format!(
        r#"<div class="space-y-1"><p class="text-xs font-semibold">Practices frozen for this step</p><ul class="space-y-1">{items}</ul></div>"#
    )
}

fn render_step_skills(skills: &crate::application::workflow::run_views::StepSkillsView) -> String {
    if skills.items.is_empty() && skills.withheld.is_empty() {
        return String::new();
    }
    let mode_label = match skills.mode {
        crate::application::workflow::agent::SkillRenderMode::Inline => "inline",
        crate::application::workflow::agent::SkillRenderMode::OnDemand => "on demand (read_skill)",
    };
    let mut parts = Vec::new();
    if !skills.items.is_empty() {
        let items: String = skills
            .items
            .iter()
            .map(|skill| {
                format!(
                    r#"<li class="text-xs"><span class="font-semibold">{name}</span> <span class="font-mono opacity-70">{slug}</span> · <span class="badge badge-ghost badge-xs">{layer}</span> · <span class="badge badge-outline badge-xs">Rev #{rev}</span> · <span class="font-mono opacity-60">{rev_id}</span></li>"#,
                    name = escape_html_text(&skill.name),
                    slug = escape_html_text(&skill.slug),
                    layer = escape_html_text(skill.layer.as_str()),
                    rev = skill.revision_number,
                    rev_id = skill.revision_id,
                )
            })
            .collect();
        parts.push(format!(r#"<ul class="space-y-1">{items}</ul>"#));
    }
    if !skills.withheld.is_empty() {
        let withheld: String = skills
            .withheld
            .iter()
            .map(|skill| {
                format!(
                    r#"<li class="text-xs"><span class="font-semibold">{name}</span> <span class="font-mono opacity-70">{slug}</span> · <span class="badge badge-ghost badge-xs">{layer}</span> · <span class="badge badge-outline badge-xs">Rev #{rev}</span> · <span class="badge badge-warning badge-xs">{reason}</span> · <span class="font-mono opacity-60">{rev_id}</span></li>"#,
                    name = escape_html_text(&skill.name),
                    slug = escape_html_text(&skill.slug),
                    layer = escape_html_text(skill.layer.as_str()),
                    rev = skill.revision_number,
                    reason = escape_html_text(&skill.reason),
                    rev_id = skill.revision_id,
                )
            })
            .collect();
        parts.push(format!(
            r#"<p class="text-xs font-semibold opacity-70">Withheld layer skills</p><ul class="space-y-1">{withheld}</ul>"#
        ));
    }
    format!(
        r#"<div class="space-y-1"><p class="text-xs font-semibold">Skills frozen for this step <span class="badge badge-ghost badge-xs">{mode_label}</span></p>{}</div>"#,
        parts.join("")
    )
}

fn unrestricted_step_body(view: &StepBodyView<'_>) -> String {
    let step = view.step;
    let company_id = view.company_id;
    let mut parts = vec![format!(
        r#"<p class="text-xs opacity-70">Created {created}{activated}{completed}{choice}{route}</p>"#,
        created = format_date_time(step.created_at),
        activated = step
            .activated_at
            .map(|at| format!(" · started {}", format_date_time(at)))
            .unwrap_or_default(),
        completed = step
            .completed_at
            .map(|at| format!(" · finished {}", format_date_time(at)))
            .unwrap_or_default(),
        choice = step
            .frozen_choice
            .as_deref()
            .map(|choice| format!(" · choice {}", escape_html_text(choice)))
            .unwrap_or_default(),
        route = match (&step.committed_route, &step.route_target) {
            (Some(route), Some(target)) => format!(
                " · route {} → {}",
                escape_html_text(route),
                escape_html_text(target)
            ),
            (Some(route), None) => format!(" · route {}", escape_html_text(route)),
            _ => String::new(),
        },
    )];
    if let Some(result) = &step.calendar {
        parts.push(calendar_result(result));
    }
    if let Some(crate::application::workflow::gmail::StepResult::Draft(draft)) = &step.gmail {
        let id = escape_html_text(draft["draft_id"].as_str().unwrap_or_default());
        parts.push(format!(
            r#"<p><strong>Draft saved</strong> <span class="font-mono">{id}</span></p>"#
        ));
    }
    if let Some(agent) = &step.agent {
        parts.push(section(
            "Agent selected for this step",
            super::provenance::agent_revision(agent),
        ));
    }
    let practices_html = render_step_practices(&step.practices);
    if !practices_html.is_empty() {
        parts.push(practices_html);
    }
    let skills_html = render_step_skills(&step.skills);
    if !skills_html.is_empty() {
        parts.push(skills_html);
    }
    parts.push(super::provenance::call_provenance(&step.calls));
    parts.push(section(
        "Inputs (frozen when the step started)",
        step.frozen_inputs
            .as_ref()
            .map(json_preview)
            .unwrap_or_else(|| r#"<p class="text-xs opacity-70">Not frozen yet.</p>"#.to_owned()),
    ));
    if let Some(result) = &step.gmail {
        use crate::application::workflow::gmail::StepResult;
        match result {
            StepResult::Search { projection, .. } => {
                let rows = projection["threads"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|thread| {
                        format!(
                            "<li>Thread {}</li>",
                            escape_html_text(thread["id"].as_str().unwrap_or_default())
                        )
                    })
                    .collect::<String>();
                let paging = if projection["incomplete"] == true {
                    "<p>Another search page is available.</p>"
                } else {
                    ""
                };
                let empty = if rows.is_empty() {
                    "<p>No visible threads on this page.</p>"
                } else {
                    ""
                };
                parts.push(section(
                    "Gmail search results",
                    format!("{paging}{empty}<ul>{rows}</ul>"),
                ));
            }
            StepResult::Thread { projection, .. } => {
                let rows = projection["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|message| {
                        let field =
                            |key| escape_html_text(message[key].as_str().unwrap_or("Unavailable"));
                        format!(
                            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                            field("id"),
                            field("sender"),
                            field("date"),
                            field("subject")
                        )
                    })
                    .collect::<String>();
                let incomplete = if projection["incomplete"] == true {
                    "<p>Some message metadata was unavailable.</p>"
                } else {
                    ""
                };
                parts.push(section("Gmail thread",format!(r#"{incomplete}<p>Message bodies and attachments omitted.</p>
                    <table class="table table-sm"><thead><tr><th>Message ID</th><th>Sender</th><th>Date</th><th>Subject</th></tr></thead><tbody>{rows}</tbody></table>"#)));
            }
            StepResult::Message(projection) => {
                parts.push(section("Gmail message", json_preview(projection)))
            }
            StepResult::Draft(_) => {}
        }
    } else if !matches!(
        step.calendar,
        Some(crate::application::workflow::calendar::StepResult::AvailabilityLookupFailed)
    ) {
        parts.push(section(
            "Output",
            step.committed_output
                .as_ref()
                .map(json_preview)
                .unwrap_or_else(|| {
                    r#"<p class="text-xs opacity-70">No output committed.</p>"#.to_owned()
                }),
        ));
    }
    if !step.tool_calls.calls.is_empty() {
        parts.push(section("Tool calls", tool_calls_section(&step.tool_calls)));
    }
    if !step.model_calls.is_empty() {
        let rows: String = step
            .model_calls
            .iter()
            .map(|call| {
                format!(
                    r#"<tr><td>{provider} / {model}</td><td>{input}</td><td>{output}</td><td>{source}</td><td>{at}</td></tr>"#,
                    provider = escape_html_text(&call.provider),
                    model = escape_html_text(&call.model),
                    input = call
                        .input_tokens
                        .map(|tokens| tokens.to_string())
                        .unwrap_or_else(|| "pending".into()),
                    output = call
                        .output_tokens
                        .map(|tokens| tokens.to_string())
                        .unwrap_or_else(|| "pending".into()),
                    source = escape_html_text(call.usage_source.as_deref().unwrap_or("-")),
                    at = format_date_time(call.requested_at),
                )
            })
            .collect();
        parts.push(section(
            "Model usage",
            format!(
                r#"<div class="overflow-x-auto"><table class="table table-xs"><thead class="text-base-content"><tr><th>Model</th><th>Input tokens</th><th>Output tokens</th><th>Usage</th><th>Requested</th></tr></thead><tbody>{rows}</tbody></table></div>"#
            ),
        ));
    }
    if !step.receipts.is_empty() && step.gmail.is_none() && step.calendar.is_none() {
        let rows: String = step
            .receipts
            .iter()
            .map(|receipt| {
                format!(
                    r#"<li class="space-y-1"><p class="text-xs">{kind} action accepted {at} · dispatch <span class="font-mono">{dispatch}</span></p>{result}</li>"#,
                    kind = escape_html_text(&receipt.effect_kind),
                    at = format_date_time(receipt.created_at),
                    dispatch = short_id(receipt.dispatch),
                    result = json_preview(&receipt.result),
                )
            })
            .collect();
        parts.push(section(
            "Action receipts",
            format!(r#"<ul class="space-y-2">{rows}</ul>"#),
        ));
    }
    if !step.children.is_empty() {
        let rows: String = step
            .children
            .iter()
            .map(|child| {
                let id = child.run.as_uuid();
                format!(
                    r#"<li class="text-sm">{link} {state}{round}{call}</li>"#,
                    link = super::detail::related_child_link(company_id, id, view.calls),
                    state = run_state_badge(&child.state, child.waiting_reason.as_deref()),
                    round = child
                        .round
                        .map(|round| format!(" · round {round}"))
                        .unwrap_or_default(),
                    call = child
                        .tool_call
                        .map(|call| format!(
                            r#" · tool call <span class="font-mono">{}</span>"#,
                            short_id(call)
                        ))
                        .unwrap_or_default(),
                )
            })
            .collect();
        parts.push(section("Child runs", format!(r#"<ul>{rows}</ul>"#)));
    }
    if !step.attempts.is_empty() {
        let rows: String = step
            .attempts
            .iter()
            .map(|attempt| {
                format!(
                    r#"<tr><td>{number}</td><td>{status}</td><td>{stop}</td><td>{failure}</td><td>{safety}</td><td>{started}</td><td>{finished}</td></tr>"#,
                    number = attempt.number,
                    status = escape_html_text(&attempt.status),
                    stop = escape_html_text(attempt.stop_reason.as_deref().unwrap_or("-")),
                    failure = escape_html_text(&match (&attempt.failure_class, &attempt.failure_code) {
                        (Some(class), Some(code)) => format!("{class}: {code}"),
                        (Some(class), None) => class.clone(),
                        (None, Some(code)) => code.clone(),
                        (None, None) => "-".to_owned(),
                    }),
                    safety = escape_html_text(attempt.retry_safety.as_deref().unwrap_or("-")),
                    started = format_date_time(attempt.started_at),
                    finished = attempt
                        .finished_at
                        .map(format_date_time)
                        .unwrap_or_else(|| "-".into()),
                )
            })
            .collect();
        parts.push(format!(
            r#"<details data-run-disclosure="attempts"><summary class="cursor-pointer text-xs font-semibold">Diagnostics: worker attempts</summary><div class="overflow-x-auto"><table class="table table-xs"><thead class="text-base-content"><tr><th>Attempt</th><th>Status</th><th>Stop</th><th>Failure</th><th>Retry safety</th><th>Started</th><th>Finished</th></tr></thead><tbody>{rows}</tbody></table></div></details>"#
        ));
        if let Some(guidance) = mcp_failure_guidance(&step.attempts) {
            parts.push(guidance);
        }
    }
    if step.truncated {
        parts.push(truncation_footer(step));
    }
    parts.push(super::calls::channel_calls(
        company_id,
        view.run,
        &step.channel_calls,
        view.calls,
    ));
    format!(
        r#"<div hx-history="false" class="space-y-3">{}</div>"#,
        parts.join("")
    )
}

fn truncation_footer(step: &StepView) -> String {
    let payload_cut = step
        .tool_calls
        .calls
        .iter()
        .any(|call| call.arguments_truncated || call.result_truncated);
    let max_items = MAX_STEP_ITEMS as usize;
    let payload_kib = MAX_TOOL_CALL_FIELD_BYTES / 1024;
    let other_list_at_cap = step.model_calls.len() >= max_items
        || step.receipts.len() >= max_items
        || step.attempts.len() >= max_items
        || step.children.len() >= max_items;
    let message = match (payload_cut, step.tool_calls.truncated, other_list_at_cap) {
        (false, _, _) => format!("Some lists here are cut at {MAX_STEP_ITEMS} entries."),
        (true, false, false) => {
            format!("Some tool call payloads here are cut at {payload_kib} KiB.")
        }
        (true, true, _) => format!(
            "Some lists (at {MAX_STEP_ITEMS} entries) and tool call payloads (at {payload_kib} KiB) here are cut."
        ),
        (true, false, true) => format!(
            "Some tool call payloads (at {payload_kib} KiB) or lists (at {MAX_STEP_ITEMS} entries) here are cut."
        ),
    };
    format!(r#"<p class="text-xs opacity-70">{message}</p>"#)
}

fn tool_calls_section(trail: &ToolCallTrail) -> String {
    let rows: String = trail.calls.iter().map(tool_call_row).collect();
    let cut_note = if trail.truncated {
        format!(r#"<p class="text-xs opacity-70">Tool calls cut at {MAX_STEP_ITEMS} entries.</p>"#)
    } else {
        String::new()
    };
    format!(r#"<ul class="space-y-2">{rows}</ul>{cut_note}"#)
}

fn tool_call_row(call: &ToolCallEntry) -> String {
    let error_line = match (call.error_code.as_deref(), call.error_message.as_deref()) {
        (Some(code), Some(message)) => format!(
            r#"<p class="font-mono text-xs text-error">{}: {}</p>"#,
            escape_html_text(code),
            escape_html_text(message),
        ),
        (Some(code), None) => format!(
            r#"<p class="font-mono text-xs text-error">{}</p>"#,
            escape_html_text(code),
        ),
        (None, Some(message)) => format!(
            r#"<p class="font-mono text-xs text-error">{}</p>"#,
            escape_html_text(message),
        ),
        (None, None) => String::new(),
    };
    let args_label = if call.arguments_truncated {
        "Arguments (prefix)"
    } else {
        "Arguments"
    };
    let key = format!("tool:{}:{}", call.turn, call.ordinal);
    let args_disclosure = format!(
        r#"<details data-run-disclosure="{key}:arguments"><summary class="cursor-pointer text-xs opacity-80">{args_label}</summary>{}</details>"#,
        json_text_preview(&call.arguments, call.arguments_truncated),
    );
    let result_part = match call.result.as_deref() {
        Some(result) => {
            let result_label = if call.result_truncated {
                "Result (prefix)"
            } else {
                "Result"
            };
            format!(
                r#"<details data-run-disclosure="{key}:result"><summary class="cursor-pointer text-xs opacity-80">{result_label}</summary>{}</details>"#,
                json_text_preview(result, call.result_truncated),
            )
        }
        None => r#"<p class="text-xs opacity-70">No result recorded yet.</p>"#.to_owned(),
    };
    format!(
        r#"<li class="space-y-1 rounded-box border border-base-300 p-2"><p class="text-xs"><span class="opacity-70">Turn {turn} · #{ordinal}</span> <span class="font-mono font-semibold">{tool}</span> <span class="badge badge-xs badge-ghost">{state}</span></p>{error_line}{args_disclosure}{result_part}</li>"#,
        turn = call.turn + 1,
        ordinal = call.ordinal + 1,
        tool = escape_html_text(&call.tool_id),
        state = escape_html_text(&call.state),
    )
}

fn json_text_preview(raw: &str, truncated: bool) -> String {
    if !truncated && let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) {
        return json_preview(&value);
    }
    let note = if truncated {
        format!(
            r#"<p class="text-xs opacity-70">Prefix shown (cut at {} KiB).</p>"#,
            MAX_TOOL_CALL_FIELD_BYTES / 1024
        )
    } else {
        String::new()
    };
    format!(
        r#"<pre class="max-h-96 overflow-auto rounded-box bg-base-200 p-3 font-mono text-xs">{}</pre>{note}"#,
        escape_html_text(raw),
    )
}

fn calendar_result(result: &crate::application::workflow::calendar::StepResult) -> String {
    use crate::application::workflow::calendar::StepResult;
    match result {
        StepResult::Created(event) => {
            let id = escape_html_text(event["id"].as_str().unwrap_or_default());
            if let Some(link) = event["link"].as_str() {
                format!(
                    r#"<p><strong>Event created</strong> <a class="link" href="{}">{id}</a></p>"#,
                    escape_html_attr(link)
                )
            } else {
                format!(
                    r#"<p><strong>Event created</strong> <span class="font-mono">{id}</span></p>"#
                )
            }
        }
        StepResult::AvailabilityLookupFailed => {
            "<p>Calendar availability lookup failed. No verified suggestions are available.</p>"
                .to_owned()
        }
        StepResult::Availability(result) => match result["status"].as_str() {
            Some("verified") => section("Verified suggestions", json_preview(result)),
            Some("unknown") => section(
                "Availability unknown",
                json_preview(&result["omitted_attendees"]),
            ),
            _ => "<p>No matching suggestion.</p>".to_owned(),
        },
        StepResult::List { projection, .. } => {
            let heading = if projection["partial"] == true {
                "Calendar events · partial results"
            } else {
                "Calendar events"
            };
            section(heading, json_preview(&projection["events"]))
        }
        StepResult::Event(event) => section("Calendar event", json_preview(event)),
        StepResult::GuardRefused(failure) => {
            use crate::application::integrations::dispatch::CalendarGuardFailure;
            let message = match failure {
                CalendarGuardFailure::Unavailable => "The final availability lookup failed.",
                CalendarGuardFailure::NoMatchingTime => "The selected time is no longer available.",
                CalendarGuardFailure::UnknownGuests => {
                    "Availability is unknown for one or more participants."
                }
            };
            format!("<p>{message} Choose another time to request a new booking.</p>")
        }
    }
}

fn section(title: &str, body: String) -> String {
    format!(
        r#"<div class="space-y-1"><p class="text-xs font-semibold">{}</p>{body}</div>"#,
        escape_html_text(title)
    )
}

fn mcp_failure_guidance(
    attempts: &[crate::application::workflow::run_views::Attempt],
) -> Option<String> {
    let latest = attempts.last()?;
    if latest.status != "failed" {
        return None;
    }
    let code = latest.failure_code.as_deref()?;
    let (title, body) = match code {
        "mcp.interaction_required" => (
            "Google requested interactive confirmation",
            "Google reported MissingRequiredClientCapability and stopped the operation. OpenBot did not retry, auto-accept, or switch endpoints. Inspect the target spreadsheet's Google sharing list and permissions in Google Drive or Google Sheets (private owner-only files typically run unattended, while shared files can require interactive prompts).",
        ),
        "mcp.authentication_rejected" => (
            "MCP authorization rejected",
            "The connected account or company MCP grant was rejected before execution. Reconnect the account in Vault (and re-verify selected files and department grants if using Google Sheets) before starting a new run.",
        ),
        "mcp.quota_exceeded" => (
            "MCP provider quota or rate limit reached",
            "The provider rejected the call due to quota or rate limits. Wait briefly before starting a new run; OpenBot did not automatically replay writes.",
        ),
        "mcp.tool_error" => (
            "Provider tool error",
            "The MCP server returned a definitive tool error (for example, a missing or renamed resource, invalid tab or range, or rejected arguments). Verify the target and inputs, then publish a corrected workflow version if needed.",
        ),
        "mcp.integration_catalog_changed" => (
            "Reviewed MCP tool contract changed",
            "The provider's tool schema drifted from the reviewed contract. Refresh discovery on the company MCP connection and re-review the approved tools (and sheet grants if applicable) before starting a new run.",
        ),
        "mcp.unresolved" => (
            "Outcome uncertain — reconciliation required",
            "The remote effect may have reached the provider before the response was lost. Check the external destination (such as Gmail Drafts, Calendar, or the target Google Sheet using a stable business reference like lead_id) before recording a reconciliation note or starting a fresh run so effects are not duplicated.",
        ),
        _ => return None,
    };
    Some(format!(
        r#"<div class="alert alert-warning text-xs" data-mcp-failure-guidance="{code}"><div class="space-y-1"><p class="font-semibold">{title}</p><p>{body}</p></div></div>"#,
        code = escape_html_attr(code),
        title = escape_html_text(title),
        body = escape_html_text(body),
    ))
}

#[cfg(test)]
mod guidance_tests {
    use super::*;
    use crate::application::workflow::run_views::Attempt;
    use chrono::Utc;

    fn attempt(number: i32, status: &str, code: Option<&str>) -> Attempt {
        Attempt {
            number,
            status: status.into(),
            stop_reason: None,
            failure_class: code.map(|_| "terminal".into()),
            failure_code: code.map(str::to_owned),
            retry_safety: Some("safe".into()),
            started_at: Utc::now(),
            finished_at: Some(Utc::now()),
        }
    }

    #[test]
    fn mcp_failure_guidance_ignores_prior_failures_after_succeeded_retry() {
        let attempts = vec![
            attempt(1, "failed", Some("mcp.quota_exceeded")),
            attempt(2, "completed", None),
        ];
        assert!(
            mcp_failure_guidance(&attempts).is_none(),
            "a succeeded retry must not display stale failure guidance"
        );
    }

    #[test]
    fn mcp_failure_guidance_renders_interaction_and_connector_neutral_mcp_copy() {
        let inter = mcp_failure_guidance(&[attempt(1, "failed", Some("mcp.interaction_required"))])
            .expect("interaction_required guidance");
        assert!(inter.contains("MissingRequiredClientCapability"));
        assert!(inter.contains("sharing"));

        let tool_err = mcp_failure_guidance(&[attempt(1, "failed", Some("mcp.tool_error"))])
            .expect("tool_error guidance");
        assert!(tool_err.contains("The MCP server returned a definitive tool error"));
        assert!(!tool_err.contains("Google Sheets returned"));
    }
}
