//! The department page's Blueprint card (plan 10, 06A): export, import with preview, apply and
//! history for the people who manage the unit. The card's panels load on demand into
//! `#department-blueprint-panel`, so drawing the department never runs an export.
//!
//! A document is shown as text and data only: every value it carries is escaped, nothing in it is
//! rendered as markup, fetched or expanded.

use serde_json::{Map, Value};

use super::*;
use crate::application::blueprint::Encoding;
use crate::application::blueprint::document::{BindingOmission, Omission};
use crate::application::blueprint::preview::Preview;
use crate::application::blueprint::samples::{SAMPLES, Sample};
use crate::application::ports::blueprint::AppliedDocument;
use crate::application::workflow::authoring::line_diff;

/// The panel every Blueprint request fills.
pub const BLUEPRINT_PANEL: &str = "department-blueprint-panel";

/// The operation fields a page does not list as data: its kind, the authority it is checked
/// against, and the marks the preview adds.
const MARK_FIELDS: [&str; 5] = ["op", "authority", "permitted", "group", "callouts"];

fn endpoint(company: Uuid, unit: DepartmentId, rest: &str) -> String {
    format!("/ui/companies/{company}/departments/{unit}/blueprint{rest}")
}

/// The card, for the unit's managers: the two warnings and the buttons that load each panel.
pub(super) fn blueprint_card(company: Uuid, unit: DepartmentId) -> String {
    let button = |rest: &str, id: &str, label: &str| {
        format!(
            r##"<button type="button" id="{id}" class="btn btn-sm btn-outline"
                hx-get="{url}" hx-target="#{BLUEPRINT_PANEL}" hx-swap="innerHTML"
                hx-sync="#{BLUEPRINT_PANEL}:replace">{label}</button>"##,
            url = endpoint(company, unit, rest),
        )
    };
    format!(
        r##"<section id="department-blueprint" class="card bg-base-200 p-4 space-y-3">
            <h3 class="font-semibold">Blueprint</h3>
            <p class="text-xs opacity-70">This department's setup as one document: its departments, agents, desks, rooms, skills, budgets and workflow bindings. Export it to copy the setup, or import a document to preview and apply its changes here.</p>
            <ul id="department-blueprint-warnings" class="text-sm list-disc pl-5 space-y-1">
                <li>An export is the setup, not a backup: conversations, memory and knowledge documents are not in it.</li>
                <li>Applying a document from someone else gives its agents the prompts and tool grants written in it. Read the preview before you apply.</li>
            </ul>
            <div class="flex flex-wrap gap-2">{export}{import}{history}</div>
            <div id="{BLUEPRINT_PANEL}" aria-live="polite"></div>
        </section>"##,
        export = button("/export", "department-blueprint-export", "Export"),
        import = button("/import", "department-blueprint-import", "Import"),
        history = button("/history", "department-blueprint-history", "History"),
    )
}

/// 06A.2: the document as YAML with copy and download, below what it leaves out.
pub fn blueprint_export_panel(
    company: Uuid,
    unit: DepartmentId,
    yaml: &str,
    omitted: &[Omission],
    declared_spreadsheets: usize,
) -> String {
    let omitted = if omitted.is_empty() {
        r#"<p class="text-sm opacity-70">Nothing this department holds is left out of the document, apart from conversations, memory and knowledge documents.</p>"#.to_owned()
    } else {
        let items: String = omitted
            .iter()
            .map(|omission| format!("<li>{}</li>", escape_html_text(&omission_words(omission))))
            .collect();
        format!(
            r#"<div id="blueprint-omitted" class="space-y-1"><p class="text-sm font-medium">A setup recreated from this document will lack:</p><ul class="text-sm list-disc pl-5">{items}</ul></div>"#
        )
    };
    let sheets_warning = if declared_spreadsheets > 0 {
        format!(
            r#"<div id="blueprint-sheets-id-warning" class="alert alert-warning text-sm" role="status">Review before sharing: exported workflows contain {} literal Google spreadsheet {}. Exporting source never includes Google grants or credentials; applying this document in another company requires selecting a fresh authorized Google Sheets connection there.</div>"#,
            declared_spreadsheets,
            if declared_spreadsheets == 1 {
                "ID"
            } else {
                "IDs"
            },
        )
    } else {
        String::new()
    };
    format!(
        r##"<div id="blueprint-export" class="space-y-3">
            {sheets_warning}
            {omitted}
            <div class="flex flex-wrap gap-2">
                <button type="button" class="btn btn-sm" data-action="copy-text" data-copy-from="blueprint-export-text" data-copied-label="Copied">Copy</button>
                <a class="btn btn-sm btn-ghost" href="{download}" download>Download YAML</a>
            </div>
            <pre id="blueprint-export-text" class="bg-base-100 rounded-box p-3 text-xs overflow-x-auto max-h-96">{yaml}</pre>
        </div>"##,
        download = endpoint(company, unit, "/download"),
        yaml = escape_html_text(yaml),
    )
}

/// What a recreated setup lacks, in plain words.
pub fn omission_words(omission: &Omission) -> String {
    let plural = |count: u64, one: &str, many: &str| {
        if count == 1 {
            format!("1 {one}")
        } else {
            format!("{count} {many}")
        }
    };
    match omission {
        Omission::ArchivedUnit { unit } => {
            format!("the archived department {unit}, with everything under it")
        }
        Omission::McpConnection { unit, connection } => format!(
            "the MCP connection {connection} of {unit}; a connection by that name must exist where the document is applied"
        ),
        Omission::HttpConnection { unit, slug, origin } => {
            format!(
                "the HTTP connection {slug} ({origin}) of {unit}; a connection by that slug must exist where the document is applied"
            )
        }
        Omission::ModelConnection {
            unit,
            provider,
            default,
        } => format!(
            "the {provider} model connection of {unit}{}",
            if *default {
                ", which sets its default model"
            } else {
                ""
            }
        ),
        Omission::KnowledgeDocuments { unit, count } => format!(
            "{} of {unit}",
            plural(*count, "knowledge document", "knowledge documents")
        ),
        Omission::SkillFiles { skill, count } => {
            format!(
                "{} of the skill {skill}",
                plural(*count, "attached file", "attached files")
            )
        }
        Omission::WorkflowTool { agent, aliases } => format!(
            "the workflow tools of {agent} ({}); they stay where they are and do not travel",
            aliases
                .iter()
                .map(|alias| alias.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Omission::UnaddressedMember { unit, count } => format!(
            "{} of {unit} without an address in the company",
            plural(*count, "member", "members")
        ),
        Omission::AmbiguousBindings { desk } => {
            format!("the workflow bindings of the desk {desk}, which binds one workflow twice")
        }
        Omission::Binding { desk, reason, .. } => match reason {
            BindingOmission::EditedResponder => {
                format!("a responder on the desk {desk} that was edited in the product")
            }
            BindingOmission::UnaddressedAgent => {
                format!("a responder on the desk {desk} whose agent has no address in the company")
            }
            BindingOmission::SupersededVersion => {
                format!("a binding on the desk {desk} pinned to an older version of its workflow")
            }
        },
        Omission::BindingResources { desk, .. } => {
            format!("the resources of a binding on the desk {desk}")
        }
        Omission::BindingEscalation { desk, .. } => {
            format!("the escalation of a binding on the desk {desk}")
        }
        Omission::BindingRunAs { desk, .. } => {
            format!("who a binding on the desk {desk} runs as: they have no address in the company")
        }
        Omission::ProcedureDraft { unit, .. } => format!(
            "a workflow of {unit} whose draft is newer than its publication, or never published"
        ),
        Omission::ProcedureLeftOut { unit, .. } => format!(
            "a workflow of {unit} that does not fit in the document; its bindings still name it"
        ),
        Omission::ProcedureOperation {
            slot, operation, ..
        } => match slot {
            Some(slot) => format!(
                "a workflow omitted because the connection captured for {operation} on slot {slot} no longer exists"
            ),
            None => format!(
                "a workflow omitted because the connection captured for {operation} no longer exists"
            ),
        },
        Omission::Schedules { desk, count, .. } => format!(
            "{} of a binding on the desk {desk} that is not in the document",
            plural(*count, "schedule", "schedules")
        ),
        Omission::AmbiguousSchedules { desk, .. } => {
            format!("the schedules of a binding on the desk {desk}, two of which share a name")
        }
        Omission::SpentSchedule { desk, name, .. } => {
            format!("the one-off schedule {name} on the desk {desk}, which has already run")
        }
        Omission::CompanyWideSchedule { desk, count } => format!(
            "{} on the desk {desk} that run a company-wide binding",
            plural(*count, "schedule", "schedules")
        ),
    }
}

/// 06A.3 and 06B.3: paste or upload a document, or start from a sample. `error` is why the last
/// submit was not previewed.
pub fn blueprint_import_panel(
    company: Uuid,
    unit: DepartmentId,
    draft: &str,
    sample: Option<&Sample>,
    error: Option<&str>,
) -> String {
    let options: String = SAMPLES
        .iter()
        .map(|candidate| {
            format!(
                r#"<option value="{id}"{selected}>{title}</option>"#,
                id = escape_html_attr(candidate.id),
                selected = if sample.is_some_and(|sample| sample.id == candidate.id) {
                    " selected"
                } else {
                    ""
                },
                title = escape_html_text(candidate.title),
            )
        })
        .collect();
    let seats = sample.map_or_else(String::new, |sample| {
        let seats: String = sample
            .seats
            .iter()
            .map(|seat| format!("<li>{}</li>", escape_html_text(seat)))
            .collect();
        format!(
            r#"<div id="blueprint-sample-seats" class="text-sm space-y-1"><p>{description}</p><p class="font-medium">A sample names no person. After applying it, fill:</p><ul class="list-disc pl-5">{seats}</ul><p class="text-xs opacity-70">Or type your own addresses into the document's <code>roles</code> before you preview.</p></div>"#,
            description = escape_html_text(sample.description),
        )
    });
    let error = error.map_or_else(String::new, |error| {
        format!(
            r#"<div id="blueprint-import-error" class="alert alert-error text-sm whitespace-pre-wrap">{}</div>"#,
            escape_html_text(error)
        )
    });
    format!(
        r##"<div id="blueprint-import" class="space-y-3">
            <label class="flex max-w-sm flex-col gap-1"><span class="text-sm">Start from a sample</span>
                <select name="sample" class="select select-sm"
                    hx-get="{import}" hx-trigger="change" hx-target="#{BLUEPRINT_PANEL}" hx-swap="innerHTML"
                    hx-sync="#{BLUEPRINT_PANEL}:replace">
                    <option value="">None</option>{options}
                </select></label>
            {seats}
            {error}
            <form class="space-y-3" hx-post="{preview}" hx-encoding="multipart/form-data"
                hx-target="#{BLUEPRINT_PANEL}" hx-swap="innerHTML" hx-sync="#{BLUEPRINT_PANEL}:replace">
                <label class="flex flex-col gap-1"><span class="text-sm">Document (YAML, or JSON when it starts with <code>{{</code>)</span>
                    <textarea name="document" rows="14" class="textarea w-full font-mono text-xs" spellcheck="false">{draft}</textarea></label>
                <label class="flex flex-col gap-1"><span class="text-sm">Or upload a file</span>
                    <input type="file" name="file" accept=".yaml,.yml,.json,application/yaml,application/json" class="file-input file-input-sm"></label>
                <p class="text-xs opacity-70">Up to {limit} KiB. Previewing changes nothing; you apply the preview afterwards.</p>
                <button type="submit" class="btn btn-sm btn-primary">Preview</button>
            </form>
        </div>"##,
        import = endpoint(company, unit, "/import"),
        preview = endpoint(company, unit, "/preview"),
        draft = escape_html_text(draft),
        limit = crate::application::blueprint::parse::MAX_DOCUMENT_BYTES / 1024,
    )
}

/// What the page knows when it shows a preview: the document that was planned and why the
/// preview is shown again, if it is.
pub struct PreviewContext<'a> {
    pub company: Uuid,
    pub unit: DepartmentId,
    pub document: &'a str,
    pub encoding: Encoding,
    /// A refused apply's reason, shown above the fresh preview.
    pub refusal: Option<String>,
    /// A stale apply, and what the person had previewed.
    pub stale: Option<&'a StalePreview>,
}

/// What a stale apply compares the fresh plan with.
pub enum StalePreview {
    /// The operation lines of the preview the person had read.
    Compared(String),
    /// The previewed lines were too long to send back and compare.
    Uncompared,
}

/// 06A.3 and 06A.4: the plan grouped by unit, long texts as line diffs, call-outs and the
/// operations this person could not perform, every refusal with its path; Apply only without a
/// refusal.
pub fn blueprint_preview_panel(context: &PreviewContext<'_>, preview: &Preview) -> String {
    let refusal = context.refusal.as_deref().map_or_else(String::new, |message| {
        format!(
            r#"<div id="blueprint-apply-refused" class="alert alert-error text-sm whitespace-pre-wrap">{}</div>"#,
            escape_html_text(message)
        )
    });
    let lines = operation_lines(preview);
    let stale = context.stale.map_or_else(String::new, |stale| {
        let changed = match stale {
            StalePreview::Compared(previewed) => {
                let diff = line_diff(previewed, &lines);
                if diff.changed() {
                    super::diff_block(&diff, "Your preview", "Now")
                } else {
                    r#"<p class="text-sm">The operations are the same; a value in one of them changed.</p>"#.to_owned()
                }
            }
            StalePreview::Uncompared => r#"<p class="text-sm">Your preview had too many operations to compare here; read the plan below in full.</p>"#.to_owned(),
        };
        format!(
            r#"<div id="blueprint-stale" class="alert alert-warning flex-col items-start text-sm"><p>The department changed after your preview, so nothing was applied. The plan below is current; read it and apply again.</p>{changed}</div>"#
        )
    });
    let refusals = if preview.refusals.is_empty() {
        String::new()
    } else {
        let items: String = preview
            .refusals
            .iter()
            .map(|refusal| {
                let code = serde_json::to_value(refusal.code)
                    .ok()
                    .and_then(|code| code.as_str().map(str::to_owned))
                    .unwrap_or_default();
                format!(
                    r#"<li><code>{path}</code> <span class="badge badge-error badge-sm">{code}</span> {message}</li>"#,
                    path = escape_html_text(if refusal.path.is_empty() {
                        "(document)"
                    } else {
                        &refusal.path
                    }),
                    code = escape_html_text(&code),
                    message = escape_html_text(&refusal.message),
                )
            })
            .collect();
        let truncated = if preview.truncated {
            r#"<p class="text-xs">More refusals were found than are listed.</p>"#
        } else {
            ""
        };
        format!(
            r#"<div id="blueprint-refusals" class="space-y-1"><p class="text-sm font-medium text-error">The document cannot be applied here:</p><ul class="text-sm list-disc pl-5 space-y-1">{items}</ul>{truncated}</div>"#
        )
    };
    let skipped: String = preview
        .skipped
        .iter()
        .map(|skipped| {
            format!(
                r#"<li><code>{}</code> {}</li>"#,
                escape_html_text(&skipped.path),
                escape_html_text(skipped.reason)
            )
        })
        .collect();
    let skipped = if skipped.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div id="blueprint-skipped" class="text-sm"><p class="font-medium">Left as they are:</p><ul class="list-disc pl-5">{skipped}</ul></div>"#
        )
    };
    let not_permitted = preview
        .operations
        .iter()
        .filter(|operation| operation["permitted"] == Value::Bool(false))
        .count();
    let summary = if preview.plan_digest.is_some() {
        let mut summary = format!(
            "{count} operation{s}; this apply uses {cost} of the {max} one apply may do.",
            count = preview.operations.len(),
            s = if preview.operations.len() == 1 {
                ""
            } else {
                "s"
            },
            cost = preview.cost,
            max = preview.max_cost,
        );
        if preview.operations.is_empty() {
            summary =
                "The department already matches the document; applying changes nothing.".into();
        }
        if not_permitted > 0 {
            summary.push_str(&format!(
                " You could not perform {not_permitted} of them yourself; applying is refused at the first."
            ));
        }
        format!(
            r#"<p id="blueprint-summary" class="text-sm">{}</p>"#,
            escape_html_text(&summary)
        )
    } else {
        String::new()
    };
    let apply = match &preview.plan_digest {
        Some(digest) if preview.refusals.is_empty() => apply_form(context, digest, &lines),
        _ => String::new(),
    };
    format!(
        r##"<div id="blueprint-preview" class="space-y-3">
            {refusal}{stale}{refusals}{summary}{groups}{skipped}{apply}
            <button type="button" class="btn btn-sm btn-ghost" hx-get="{import}" hx-target="#{BLUEPRINT_PANEL}" hx-swap="innerHTML" hx-sync="#{BLUEPRINT_PANEL}:replace">Import another document</button>
        </div>"##,
        groups = groups(preview),
        import = endpoint(context.company, context.unit, "/import"),
    )
}

/// The operations grouped by the unit each belongs to, in plan order.
fn groups(preview: &Preview) -> String {
    let mut groups: Vec<(&str, Vec<&Value>)> = Vec::new();
    for operation in &preview.operations {
        let group = operation["group"].as_str().unwrap_or_default();
        match groups.iter_mut().find(|(name, _)| *name == group) {
            Some((_, operations)) => operations.push(operation),
            None => groups.push((group, vec![operation])),
        }
    }
    groups
        .iter()
        .map(|(group, operations)| {
            let items: String = operations
                .iter()
                .map(|operation| operation_item(operation, &preview.principals))
                .collect();
            format!(
                r#"<div class="blueprint-group space-y-1" data-unit="{attr}"><h4 class="font-medium text-sm">{name}</h4><ol class="space-y-2">{items}</ol></div>"#,
                attr = escape_html_attr(group),
                name = escape_html_text(group),
            )
        })
        .collect()
}

fn operation_item(
    operation: &Value,
    principals: &std::collections::BTreeMap<String, String>,
) -> String {
    let op = operation["op"].as_str().unwrap_or_default();
    let not_permitted = if operation["permitted"] == Value::Bool(false) {
        r#" <span class="badge badge-warning badge-sm blueprint-not-permitted">you cannot perform this</span>"#
    } else {
        ""
    };
    let callouts: String = operation["callouts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|note| {
            format!(
                r#"<li class="blueprint-callout text-warning">{}</li>"#,
                escape_html_text(note)
            )
        })
        .collect();
    let callouts = if callouts.is_empty() {
        String::new()
    } else {
        format!(r#"<ul class="text-sm">{callouts}</ul>"#)
    };
    let mut fields = String::new();
    if let Value::Object(object) = operation {
        let data: Map<String, Value> = object
            .iter()
            .filter(|(key, _)| !MARK_FIELDS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        detail(&Value::Object(data), "", principals, &mut fields);
    }
    format!(
        r#"<li class="rounded-box bg-base-100 p-2 space-y-1" data-op="{attr}"><p class="text-sm"><span class="font-mono">{op_text}</span>{not_permitted}</p>{callouts}<dl class="text-xs space-y-1">{fields}</dl></li>"#,
        attr = escape_html_attr(op),
        op_text = escape_html_text(op),
    )
}

/// The operation's data as escaped rows: a replaced text as a line diff, any other change as
/// `before → after`, anything else as its value.
fn detail(
    value: &Value,
    path: &str,
    principals: &std::collections::BTreeMap<String, String>,
    out: &mut String,
) {
    let row = |out: &mut String, path: &str, body: String| {
        out.push_str(&format!(
            r#"<div><dt class="inline font-medium">{}</dt> <dd class="inline">{body}</dd></div>"#,
            escape_html_text(path)
        ));
    };
    match value {
        Value::Object(object) if object.contains_key("from") && object.contains_key("to") => {
            let (from, to) = (&object["from"], &object["to"]);
            match (text_side(from), text_side(to)) {
                (Some(from), Some(to)) if from.contains('\n') || to.contains('\n') => row(
                    out,
                    path,
                    super::diff_block(&line_diff(from, to), "Now", "Document"),
                ),
                _ => row(
                    out,
                    path,
                    format!(
                        "{} → {}",
                        escape_html_text(&scalar(from, principals)),
                        escape_html_text(&scalar(to, principals))
                    ),
                ),
            }
        }
        Value::Object(object) if object.contains_key("sha256") && object.contains_key("bytes") => {
            row(
                out,
                path,
                escape_html_text(&format!(
                    "a text of {} bytes, too long to show",
                    object["bytes"]
                )),
            )
        }
        Value::Object(object) => {
            for (key, child) in object {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                detail(child, &child_path, principals, out);
            }
        }
        Value::String(text) if text.contains('\n') => row(
            out,
            path,
            format!(
                r#"<pre class="whitespace-pre-wrap bg-base-200 rounded p-1">{}</pre>"#,
                escape_html_text(text)
            ),
        ),
        other => row(out, path, escape_html_text(&scalar(other, principals))),
    }
}

/// A text side of a change; `null` is the empty text.
fn text_side(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => Some(text),
        Value::Null => Some(""),
        _ => None,
    }
}

/// A value as one line: a person or agent the preview names by id as their address.
fn scalar(value: &Value, principals: &std::collections::BTreeMap<String, String>) -> String {
    match value {
        Value::Null => "none".into(),
        Value::String(text) => principals
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.clone()),
        Value::Array(items)
            if items
                .iter()
                .all(|item| !item.is_object() && !item.is_array()) =>
        {
            if items.is_empty() {
                "none".into()
            } else {
                items
                    .iter()
                    .map(|item| scalar(item, principals))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
        other => other.to_string(),
    }
}

/// One line per operation, `unit · op name`, to say what changed when an apply was stale.
fn operation_lines(preview: &Preview) -> String {
    preview
        .operations
        .iter()
        .map(|operation| {
            let name = ["slug", "name", "alias", "key"]
                .iter()
                .find_map(|key| operation[*key].as_str())
                .map(|name| format!(" {name}"))
                .unwrap_or_default();
            format!(
                "{} · {}{name}\n",
                operation["group"].as_str().unwrap_or_default(),
                operation["op"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

/// The previewed document, its plan digest and a fresh key, posted to apply.
fn apply_form(context: &PreviewContext<'_>, digest: &str, lines: &str) -> String {
    format!(
        r##"<form id="blueprint-apply" class="space-y-2" hx-post="{apply}" hx-target="#{BLUEPRINT_PANEL}" hx-swap="innerHTML"
            hx-confirm="Apply this plan to the department?" hx-disabled-elt="find button">
            <textarea name="document" hidden>{document}</textarea>
            <input type="hidden" name="encoding" value="{encoding}">
            <input type="hidden" name="plan_digest" value="{digest}">
            <input type="hidden" name="key" value="{key}">
            <textarea name="previewed" hidden>{lines}</textarea>
            <button type="submit" class="btn btn-sm btn-primary">Apply</button>
        </form>"##,
        apply = endpoint(context.company, context.unit, "/apply"),
        document = escape_html_text(context.document),
        encoding = match context.encoding {
            Encoding::Json => "json",
            Encoding::Yaml => "yaml",
        },
        digest = escape_html_attr(digest),
        key = Uuid::new_v4(),
        lines = escape_html_text(lines),
    )
}

/// 06A.5: the unit's newest applications, who applied each, when, and whether an agent
/// proposed it.
pub fn blueprint_history_panel(applications: &[AppliedDocument]) -> String {
    if applications.is_empty() {
        return r#"<p id="blueprint-history" class="text-sm opacity-70">No blueprint has been applied to this department.</p>"#.to_owned();
    }
    let rows: String = applications
        .iter()
        .map(|application| {
            let origin = match &application.proposer_label {
                Some(agent) => format!(
                    r#"<span class="badge badge-ghost badge-sm" data-origin="agent">proposed by {}</span>"#,
                    escape_html_text(agent)
                ),
                None => r#"<span class="badge badge-ghost badge-sm" data-origin="person">their own document</span>"#.to_owned(),
            };
            let counts = application
                .counts()
                .iter()
                .map(|(op, count)| format!("{op} ×{count}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                r#"<li class="py-1 text-sm"><span class="font-medium">{actor}</span> applied {total} operation{s} {origin}
                    <span class="block text-xs opacity-70">{counts}</span>
                    <span class="block text-xs opacity-60">{at}</span></li>"#,
                actor = escape_html_text(&application.actor_label),
                total = application.operations.len(),
                s = if application.operations.len() == 1 { "" } else { "s" },
                counts = escape_html_text(&counts),
                at = super::format_date_time(application.applied_at),
            )
        })
        .collect();
    format!(
        r#"<div id="blueprint-history" class="space-y-1"><p class="text-sm font-medium">Last applied documents</p><ul class="divide-y divide-base-300">{rows}</ul></div>"#
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;
    use crate::application::blueprint::operation::{Refusal, RefusalCode};
    use crate::application::ports::blueprint::SummaryOperation;

    const HOSTILE: &str = concat!(
        "<script>",
        r#"alert("x")</script><img src=x onerror=alert(1)>"#
    );

    fn context(stale: Option<&StalePreview>) -> PreviewContext<'_> {
        PreviewContext {
            company: Uuid::nil(),
            unit: DepartmentId::new(Uuid::nil()),
            document: HOSTILE,
            encoding: Encoding::Yaml,
            refusal: None,
            stale,
        }
    }

    fn planned(operations: Vec<Value>) -> Preview {
        Preview {
            plan_digest: Some("d".repeat(64)),
            document_digest: "e".repeat(64),
            operations,
            skipped: Vec::new(),
            refusals: Vec::new(),
            truncated: false,
            cost: 3,
            max_cost: 384,
            principals: BTreeMap::from([(
                "00000000-0000-0000-0000-000000000007".to_owned(),
                "planner".to_owned(),
            )]),
        }
    }

    fn operations() -> Vec<Value> {
        vec![
            json!({"op": "create_agent", "authority": "root", "permitted": true,
                "group": "ops", "callouts": ["Grants tools: message_send"],
                "slug": "planner", "prompt": format!("line one\n{HOSTILE}")}),
            json!({"op": "update_agent", "authority": "root", "permitted": false,
                "group": "ops", "callouts": [],
                "agent": "00000000-0000-0000-0000-000000000007",
                "changes": {"prompt": {"from": "old\nsame", "to": "new\nsame"},
                            "name": {"from": "A", "to": "B"}}}),
            json!({"op": "set_budget", "authority": "root", "permitted": true,
                "group": "sales", "callouts": ["Budget (day): none → 5000000"],
                "period": "day", "from": null, "to": 5000000}),
        ]
    }

    /// 06A.3: grouped by unit in plan order, call-outs, the operations this person cannot
    /// perform, a replaced text as a line diff, ids as addresses; Apply carries the document,
    /// its digest and a fresh key.
    #[test]
    fn blueprint_page_preview_renders_operations_marks_and_apply() {
        let html = blueprint_preview_panel(&context(None), &planned(operations()));
        let ops = html.find(r#"data-unit="ops""#).unwrap();
        let sales = html.find(r#"data-unit="sales""#).unwrap();
        assert!(ops < sales);
        assert!(html.contains(r#"data-op="create_agent""#));
        assert!(html.contains("Grants tools: message_send"));
        assert!(html.contains("Budget (day): none → 5000000"));
        assert_eq!(html.matches("blueprint-not-permitted").count(), 1);
        assert!(html.contains("You could not perform 1 of them yourself"));
        // The replaced prompt as a diff, the short name as before → after.
        assert!(html.contains("- old") && html.contains("+ new"));
        assert!(html.contains("A → B"));
        assert!(html.contains("planner"));
        assert!(!html.contains("00000000-0000-0000-0000-000000000007"));
        assert!(html.contains(r#"id="blueprint-apply""#));
        assert!(html.contains(&format!(r#"name="plan_digest" value="{}""#, "d".repeat(64))));
        assert!(html.contains(r#"name="encoding" value="yaml""#));
        let key = |html: &str| {
            let at = html.find(r#"name="key" value=""#).unwrap() + 18;
            html[at..at + 36].to_owned()
        };
        let again = blueprint_preview_panel(&context(None), &planned(operations()));
        assert_ne!(key(&html), key(&again), "each preview carries a fresh key");
    }

    /// 06A.3 and 06A.4: every refusal with its path; no Apply.
    #[test]
    fn blueprint_page_preview_lists_refusals_and_offers_no_apply() {
        let mut preview = planned(Vec::new());
        preview.plan_digest = None;
        preview.refusals = vec![Refusal {
            code: RefusalCode::UnknownReference,
            path: "units[0].agents[1].skills[0]".into(),
            message: format!("unknown skill {HOSTILE}"),
        }];
        preview.truncated = true;
        let html = blueprint_preview_panel(&context(None), &preview);
        assert!(html.contains("<code>units[0].agents[1].skills[0]</code>"));
        assert!(html.contains("blueprint.unknown_reference"));
        assert!(html.contains("More refusals were found"));
        assert!(!html.contains(r#"id="blueprint-apply""#));
        assert!(!html.contains("<script>"));
    }

    /// 06A.4: a stale apply shows the current plan and what changed against the preview the
    /// person had read.
    #[test]
    fn blueprint_page_stale_apply_rerenders_with_what_changed() {
        let previewed =
            StalePreview::Compared("ops · create_agent planner\nops · remove_member\n".into());
        let html = blueprint_preview_panel(&context(Some(&previewed)), &planned(operations()));
        assert!(html.contains(r#"id="blueprint-stale""#));
        assert!(html.contains("- ops · remove_member"));
        assert!(html.contains("+ sales · set_budget"));
        assert!(html.contains(r#"id="blueprint-apply""#));
        let same = StalePreview::Compared(operation_lines(&planned(operations())));
        let html = blueprint_preview_panel(&context(Some(&same)), &planned(operations()));
        assert!(html.contains("The operations are the same"));
        let html = blueprint_preview_panel(
            &context(Some(&StalePreview::Uncompared)),
            &planned(operations()),
        );
        assert!(
            html.contains(r#"id="blueprint-stale""#)
                && html.contains("too many operations to compare")
        );
    }

    /// 06A.6: nothing a document carries is rendered as markup, in the preview, the apply form,
    /// the import draft, the export or the history.
    #[test]
    fn blueprint_page_hostile_document_text_is_escaped() {
        let mut hostile = operations();
        hostile[0]["group"] = json!(HOSTILE);
        hostile[0]["callouts"] = json!([HOSTILE]);
        let mut preview = planned(hostile);
        preview.skipped = vec![crate::application::blueprint::operation::Skipped {
            path: HOSTILE.into(),
            reason: "archived",
        }];
        let unit = DepartmentId::new(Uuid::nil());
        let html = [
            blueprint_preview_panel(
                &context(Some(&StalePreview::Compared(HOSTILE.into()))),
                &preview,
            ),
            blueprint_import_panel(Uuid::nil(), unit, HOSTILE, None, Some(HOSTILE)),
            blueprint_export_panel(Uuid::nil(), unit, HOSTILE, &[], 0),
            blueprint_history_panel(&[AppliedDocument {
                applied_at: chrono::Utc::now(),
                actor_label: HOSTILE.into(),
                proposer_label: Some(HOSTILE.into()),
                operations: vec![SummaryOperation {
                    op: HOSTILE.into(),
                    unit: None,
                    slug: None,
                }],
            }]),
        ]
        .concat();
        assert!(!html.contains("<script"), "{html}");
        assert!(!html.contains("<img"), "{html}");
        assert!(html.contains("&lt;script&gt;"));
    }

    /// 06A.5: whether a person applied their own document or approved an agent's.
    #[test]
    fn blueprint_page_history_shows_person_and_agent_origins() {
        let applied = |proposer: Option<&str>| AppliedDocument {
            applied_at: chrono::Utc::now(),
            actor_label: "Ada".into(),
            proposer_label: proposer.map(str::to_owned),
            operations: ["create_unit", "create_agent", "create_agent"]
                .into_iter()
                .map(|op| SummaryOperation {
                    op: op.into(),
                    unit: None,
                    slug: None,
                })
                .collect(),
        };
        let html = blueprint_history_panel(&[applied(Some("builder")), applied(None)]);
        assert!(html.contains(r#"data-origin="agent">proposed by builder"#));
        assert!(html.contains(r#"data-origin="person">their own document"#));
        assert!(html.contains("applied 3 operations"));
        assert!(html.contains("create_unit ×1, create_agent ×2"));
        assert!(blueprint_history_panel(&[]).contains("No blueprint has been applied"));
    }

    /// 06A.2: every omission in plain words.
    #[test]
    fn blueprint_page_export_names_omissions() {
        let unit = crate::entities::value_objects::DepartmentSlug::new("ops");
        let html = blueprint_export_panel(
            Uuid::nil(),
            DepartmentId::new(Uuid::nil()),
            "version: 1\n",
            &[
                Omission::KnowledgeDocuments {
                    unit: unit.clone(),
                    count: 3,
                },
                Omission::ArchivedUnit { unit },
            ],
            0,
        );
        assert!(html.contains("A setup recreated from this document will lack"));
        assert!(html.contains("3 knowledge documents of ops"));
        assert!(html.contains("the archived department ops, with everything under it"));
        assert!(html.contains(r#"data-copy-from="blueprint-export-text""#));
        assert!(html.contains("/blueprint/download"));
    }
}
