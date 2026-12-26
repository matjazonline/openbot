//! Structured Google Sheets resource & step picker for the workflow editor.
//! Keeps `#workflow-source` YAML and visual edits in immediate round-trip sync while hiding other
//! owners' private metadata and surfacing broken spreadsheet references before publication.
use super::*;
use crate::application::workflow::compiler::sheets_edit::SheetsDraftInspection;
use crate::application::workflow::reads::AuthorizedSheetChoice;
use std::collections::BTreeMap;

pub struct WorkflowSheetsPicker<'a> {
    pub company: Uuid,
    pub workflow: Uuid,
    pub inspection: &'a SheetsDraftInspection,
    pub authorized: &'a [AuthorizedSheetChoice],
    pub status_message: Option<&'a str>,
    pub error_message: Option<&'a str>,
    pub applied_source: Option<&'a str>,
}

pub(super) fn workflow_sheets_picker_loader(
    company: Uuid,
    workflow: Uuid,
    auto_load: bool,
) -> String {
    if auto_load {
        format!(
            r##"<section id="workflow-sheets-picker" data-workflow-sheets-picker class="rounded-box border border-base-300 p-4" hx-post="/ui/workflows/{workflow}/sheets-picker?company_id={company}" hx-trigger="load" hx-include="#workflow-source" hx-params="source" hx-target="this" hx-swap="outerHTML" hx-sync="this:replace">Loading Google Sheets configuration…</section>"##
        )
    } else {
        format!(
            r##"<section id="workflow-sheets-picker" data-workflow-sheets-picker class="space-y-2 rounded-box border border-base-300 p-4"><div class="flex flex-wrap items-center justify-between gap-2"><h3 class="font-semibold">Google Sheets resources &amp; steps</h3><button type="button" class="btn btn-ghost btn-xs" hx-post="/ui/workflows/{workflow}/sheets-picker?company_id={company}" hx-include="#workflow-source" hx-params="source" hx-target="#workflow-sheets-picker" hx-swap="outerHTML" hx-sync="#workflow-sheets-picker:replace">Inspect Google Sheets in source</button></div><p class="text-xs opacity-70">Add a <code class="font-mono">google-sheets-v1</code> resource slot and inspect to edit named spreadsheets and step selectors visually.</p></section>"##
        )
    }
}

pub fn workflow_sheets_picker_error(company: Uuid, workflow: Uuid, message: &str) -> String {
    format!(
        r##"<section id="workflow-sheets-picker" data-workflow-sheets-picker class="space-y-2 rounded-box border border-base-300 p-4"><h3 class="font-semibold">Google Sheets resources &amp; steps</h3>{error}<button type="button" class="btn btn-ghost btn-sm" hx-post="/ui/workflows/{workflow}/sheets-picker?company_id={company}" hx-include="#workflow-source" hx-params="source" hx-target="#workflow-sheets-picker" hx-swap="outerHTML" hx-sync="#workflow-sheets-picker:replace">Refresh from current source</button></section>"##,
        error = error_alert(message)
    )
}

/// Renders the outer `<section id="workflow-sheets-picker">` containing `#workflow-sheets-picker-body`.
pub fn workflow_sheets_picker(view: &WorkflowSheetsPicker<'_>) -> String {
    format!(
        r##"<section id="workflow-sheets-picker" data-workflow-sheets-picker class="rounded-box border border-base-300 p-4"><div id="workflow-sheets-picker-body" class="space-y-3">{}</div></section>"##,
        workflow_sheets_picker_body(view),
    )
}

/// Renders the inner body of `#workflow-sheets-picker-body`. Returned directly by `sheets-apply`
/// with `hx-target="#workflow-sheets-picker-body" hx-swap="innerHTML"` so the editable table,
/// step `<select>` options, and broken-reference warnings refresh immediately in the DOM while
/// `WORKFLOW_AGENT_PICKER_SCRIPT` applies `data-workflow-agent-source` to `#workflow-source`.
pub fn workflow_sheets_picker_body(view: &WorkflowSheetsPicker<'_>) -> String {
    let company = view.company;
    let workflow = view.workflow;
    let status_html = match (view.status_message, view.error_message) {
        (_, Some(err)) => format!(
            r#"<p class="text-xs text-error">{}</p>"#,
            escape_html_text(err)
        ),
        (Some(msg), None) => format!(
            r#"<p class="text-xs text-success">{}</p>"#,
            escape_html_text(msg)
        ),
        (None, None) => String::new(),
    };
    let applied_marker = view
        .applied_source
        .map(|src| {
            format!(
                r#"<span hidden data-workflow-agent-source="{}"></span>"#,
                escape_html_attr(src)
            )
        })
        .unwrap_or_default();

    if view.inspection.slots.is_empty() {
        return format!(
            r##"<div class="flex flex-wrap items-center justify-between gap-2">
                <h3 class="font-semibold">Google Sheets resources &amp; steps</h3>
                <button type="button" class="btn btn-ghost btn-xs" hx-post="/ui/workflows/{workflow}/sheets-picker?company_id={company}" hx-include="#workflow-source" hx-params="source" hx-target="#workflow-sheets-picker" hx-swap="outerHTML" hx-sync="#workflow-sheets-picker:replace">Refresh from source</button>
            </div>
            <p class="text-xs opacity-70">No <code class="font-mono">google-sheets-v1</code> resource slot declared in this draft yet. Add a <code class="font-mono">kind: mcp</code> resource with <code class="font-mono">contract: google-sheets-v1</code> and refresh to manage named spreadsheets here.</p>
            <div id="workflow-sheets-result" role="status" aria-live="polite">{status_html}{applied_marker}</div>"##
        );
    }

    let mut auth_by_id: BTreeMap<&str, Vec<&AuthorizedSheetChoice>> = BTreeMap::new();
    for choice in view.authorized {
        auth_by_id
            .entry(choice.spreadsheet_id.as_str())
            .or_default()
            .push(choice);
    }

    let authorized_options: String = view
        .authorized
        .iter()
        .map(|choice| {
            let scope_note = if choice.owned_by_viewer {
                "your connection"
            } else {
                "department connection"
            };
            format!(
                r#"<option value="{id}">{id} · {slug} ({tools}; {scope_note})</option>"#,
                id = escape_html_attr(&choice.spreadsheet_id),
                slug = escape_html_text(&choice.connection_slug),
                tools = escape_html_text(&choice.tools.join(", ")),
            )
        })
        .collect();

    let mut slots_html = String::new();
    for slot in &view.inspection.slots {
        let mut rows_html = String::new();
        for (name, id) in &slot.spreadsheets {
            let access_badge = match auth_by_id.get(id.as_str()) {
                Some(matches) => {
                    let summary = matches
                        .iter()
                        .map(|m| format!("{} ({})", m.connection_slug, m.tools.join(", ")))
                        .collect::<Vec<_>>()
                        .join("; ");
                    format!(
                        r#"<span class="badge badge-success badge-xs">Authorized</span> <span class="text-xs opacity-70">{}</span>"#,
                        escape_html_text(&summary)
                    )
                }
                None => r#"<span class="badge badge-warning badge-xs">Inaccessible or not granted</span> <span class="text-xs opacity-70">Not granted to this department (other owners' private metadata is never shown).</span>"#.to_owned(),
            };
            rows_html.push_str(&format!(
                r##"<tr>
                    <td class="font-medium">{name_txt}</td>
                    <td class="font-mono text-xs break-all">{id_txt}</td>
                    <td>{access_badge}</td>
                    <td>
                        <form hx-post="/ui/workflows/{workflow}/sheets-apply?company_id={company}" hx-include="#workflow-source" hx-target="#workflow-sheets-picker-body" hx-swap="innerHTML">
                            <input type="hidden" name="action" value="remove_sheet">
                            <input type="hidden" name="slot" value="{slot_attr}">
                            <input type="hidden" name="sheet_name" value="{name_attr}">
                            <button type="submit" class="btn btn-ghost btn-xs">Remove</button>
                        </form>
                    </td>
                </tr>"##,
                name_txt = escape_html_text(name),
                id_txt = escape_html_text(id),
                slot_attr = escape_html_attr(&slot.slot),
                name_attr = escape_html_attr(name),
            ));
        }
        if rows_html.is_empty() {
            rows_html.push_str(
                r#"<tr><td colspan="4" class="text-xs text-error">No spreadsheets declared on this slot yet; publication requires at least one named spreadsheet.</td></tr>"#,
            );
        }
        let authorized_select = if authorized_options.is_empty() {
            String::new()
        } else {
            format!(
                r#"<label class="form-control text-xs"><span>Or pick an authorized department file</span><select class="select select-sm" name="authorized_spreadsheet_id"><option value="">Use pasted literal ID instead</option>{authorized_options}</select></label>"#
            )
        };
        slots_html.push_str(&format!(
            r##"<div class="space-y-2 rounded-box bg-base-200 p-3" data-sheets-slot="{slot_attr}">
                <h4 class="font-mono text-sm font-semibold">Slot: {slot_txt}</h4>
                <div class="overflow-x-auto"><table class="table table-xs"><thead><tr><th>Local name</th><th>Spreadsheet ID</th><th>Department access</th><th>Action</th></tr></thead><tbody>{rows_html}</tbody></table></div>
                <form class="flex flex-wrap items-end gap-2" hx-post="/ui/workflows/{workflow}/sheets-apply?company_id={company}" hx-include="#workflow-source" hx-target="#workflow-sheets-picker-body" hx-swap="innerHTML">
                    <input type="hidden" name="action" value="add_sheet">
                    <input type="hidden" name="slot" value="{slot_attr}">
                    <label class="form-control text-xs"><span>Local name</span><input class="input input-sm" name="sheet_name" required maxlength="80" placeholder="Sales leads"></label>
                    {authorized_select}
                    <label class="form-control text-xs"><span>Literal spreadsheet ID</span><input class="input input-sm font-mono" name="spreadsheet_id" maxlength="256" placeholder="1ExampleLeads_AaBbCcDdEeFf"></label>
                    <button type="submit" class="btn btn-outline btn-sm">Add or update row</button>
                </form>
            </div>"##,
            slot_attr = escape_html_attr(&slot.slot),
            slot_txt = escape_html_text(&slot.slot),
        ));
    }

    let mut steps_html = String::new();
    for step in &view.inspection.steps {
        let declared_names: Vec<&str> = view
            .inspection
            .slots
            .iter()
            .find(|s| s.slot == step.slot)
            .map(|s| s.spreadsheets.iter().map(|(n, _)| n.as_str()).collect())
            .unwrap_or_default();
        let options: String = declared_names
            .iter()
            .map(|name| {
                let selected = if step.selected_spreadsheet.as_deref() == Some(*name) {
                    " selected"
                } else {
                    ""
                };
                format!(
                    r#"<option value="{v}"{selected}>{t}</option>"#,
                    v = escape_html_attr(name),
                    t = escape_html_text(name),
                )
            })
            .collect();
        let broken_alert = if step.broken_reference {
            let missing = step
                .selected_spreadsheet
                .as_deref()
                .unwrap_or("(missing selector)");
            format!(
                r#"<p class="text-xs text-error" data-sheets-broken-ref="{step_attr}">Broken reference: "{missing}" is not declared on slot "{slot}". Fix before publishing.</p>"#,
                step_attr = escape_html_attr(&step.step_id),
                missing = escape_html_text(missing),
                slot = escape_html_text(&step.slot),
            )
        } else {
            String::new()
        };
        let disabled = if declared_names.is_empty() {
            " disabled"
        } else {
            ""
        };
        steps_html.push_str(&format!(
            r##"<div class="space-y-1 rounded-box border border-base-300 p-2" data-sheets-step="{step_attr}">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <span class="font-mono text-xs font-semibold">{step_txt} · slot {slot_txt} · {tool_txt} · {range_txt}</span>
                    <form class="flex flex-wrap items-center gap-2" hx-post="/ui/workflows/{workflow}/sheets-apply?company_id={company}" hx-include="#workflow-source" hx-target="#workflow-sheets-picker-body" hx-swap="innerHTML">
                        <input type="hidden" name="action" value="set_step_sheet">
                        <input type="hidden" name="step_id" value="{step_attr}">
                        <select class="select select-xs" name="sheet_name" aria-label="Spreadsheet for step {step_attr}"{disabled}>{options}</select>
                        <button type="submit" class="btn btn-outline btn-xs"{disabled}>Set step spreadsheet</button>
                    </form>
                </div>
                {broken_alert}
            </div>"##,
            step_attr = escape_html_attr(&step.step_id),
            step_txt = escape_html_text(&step.step_id),
            slot_txt = escape_html_text(&step.slot),
            tool_txt = escape_html_text(step.tool.as_deref().unwrap_or("-")),
            range_txt = escape_html_text(step.range.as_deref().unwrap_or("-")),
        ));
    }

    format!(
        r##"<div class="flex flex-wrap items-center justify-between gap-2">
            <div>
                <h3 class="font-semibold">Google Sheets resources &amp; steps</h3>
                <p class="text-xs opacity-70">Edits update the YAML source above and round-trip cleanly. Save and validate before publishing; preview and sample runs use synthetic data with zero Google calls.</p>
            </div>
            <button type="button" class="btn btn-ghost btn-xs" hx-post="/ui/workflows/{workflow}/sheets-picker?company_id={company}" hx-include="#workflow-source" hx-params="source" hx-target="#workflow-sheets-picker" hx-swap="outerHTML" hx-sync="#workflow-sheets-picker:replace">Refresh from source</button>
        </div>
        {slots_html}
        {steps_section}
        <div id="workflow-sheets-result" role="status" aria-live="polite">{status_html}{applied_marker}</div>"##,
        steps_section = if steps_html.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="space-y-2"><h4 class="text-sm font-semibold">Step spreadsheet targets</h4>{steps_html}</div>"#
            )
        },
    )
}
