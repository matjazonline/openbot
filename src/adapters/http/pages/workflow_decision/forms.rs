use super::*;
use crate::application::learning::limits;
use crate::application::workflow::authoring::{
    ParameterField, ParameterInput, field_value, fields_for, parameter_fields,
};
use crate::application::workflow::learning_steps::{LearningReviewSource, LearningReviewView};

/// Server-side initial validity check for a learning-proposal review form: Approve is disabled
/// while any kept item fails text/label/level bounds.
pub(super) fn learning_review_approvable(
    lr: &LearningReviewView,
    inputs: Option<&DecisionInputs>,
) -> bool {
    for item in &lr.items {
        let i = item.index;
        let kept = match inputs {
            Some(inp) => inp.get(&format!("lr:{i}:keep")) == Some("1"),
            None => true,
        };
        if !kept {
            continue;
        }
        if item.op != "retire" {
            let text = inputs
                .and_then(|inp| inp.get(&format!("lr:{i}:text")))
                .unwrap_or(&item.text)
                .trim();
            if text.is_empty() || text.len() > limits::MAX_LEARNING_TEXT_BYTES {
                return false;
            }
        }
        if item.kind == "example" && item.op != "retire" {
            let label = inputs
                .and_then(|inp| inp.get(&format!("lr:{i}:label")))
                .or(item.label.as_deref())
                .unwrap_or("")
                .trim();
            if label.is_empty() || label.len() > limits::MAX_EXAMPLE_LABEL_BYTES {
                return false;
            }
        }
        let level_raw = inputs
            .and_then(|inp| inp.get(&format!("lr:{i}:level")))
            .and_then(|s| s.parse::<i16>().ok())
            .unwrap_or(item.level);
        if !(0..=9).contains(&level_raw) {
            return false;
        }
    }
    for fold in &lr.folds {
        let i = fold.index;
        let kept = match inputs {
            Some(inp) => inp.get(&format!("lrf:{i}:keep")) == Some("1"),
            None => true,
        };
        if !kept {
            continue;
        }
        let instr = inputs
            .and_then(|inp| inp.get(&format!("lrf:{i}:instructions")))
            .unwrap_or(&fold.instructions)
            .trim();
        if instr.is_empty() || instr.len() > limits::MAX_FOLD_INSTRUCTIONS_BYTES {
            return false;
        }
    }
    true
}

/// `approvable` is false when Approve must be disabled: a blueprint plan that is stale or that
/// the reviewer could not perform (05C.3), or a learning proposal with an invalid kept item.
/// Reject stays available.
pub(super) fn submission(
    view: &DecisionView,
    inputs: Option<&DecisionInputs>,
    approvable: bool,
    learning_review: Option<&LearningReviewView>,
) -> String {
    let fresh_key = Uuid::new_v4().to_string();
    let revision = view.revision.to_string();
    let value = |name: &str, default: &str| {
        escape_html_attr(
            inputs
                .and_then(|inputs| inputs.get(name))
                .unwrap_or(default),
        )
    };
    let buttons:String=view.choices.iter().map(|choice|format!(r#"<button type="submit" name="choice" value="{value}" class="btn btn-outline"{disabled}>Submit decision: {choice}{required}</button>"#,
        value=escape_html_attr(choice),choice=escape_html_text(choice),required=if view.feedback_required.contains(choice){" (feedback required)"}else{""},
        disabled=if !approvable && choice=="approve" {" disabled"} else {""})).collect();
    let (submit, reviewer, teach) = if view.sandbox_control {
        let selected = inputs.and_then(|inputs| inputs.get("reviewer"));
        let reviewers = view
            .reviewer_labels
            .iter()
            .map(|reviewer| {
                let principal = reviewer.principal.to_string();
                let selected = if selected == Some(principal.as_str()) {
                    " selected"
                } else {
                    ""
                };
                format!(
                    r#"<option value="{principal}"{selected}>{}</option>"#,
                    escape_html_text(&reviewer.label)
                )
            })
            .collect::<String>();
        let level = value("content_level", "0");
        (
            "sandbox-submit",
            format!(
                r#"<label class="fieldset"><span class="fieldset-legend">Simulate the decision as</span>
            <select name="reviewer" class="select" required>{reviewers}</select></label>
            <label class="fieldset"><span class="fieldset-legend">New data and feedback level</span>
            <input name="content_level" type="number" min="0" max="9" value="{level}" required class="input"></label>"#,
            ),
            String::new(),
        )
    } else {
        ("submit", String::new(), teach_fieldset(view, inputs))
    };
    format!(
        r##"<form id="decision-inputs-{decision}-{revision}" hx-preserve="true"
        hx-post="/ui/workflow-decisions/{decision}/{submit}" hx-target="#workflow-decision" hx-swap="outerHTML"
        hx-sync="#decision-shell:queue all" hx-disabled-elt="#workflow-decision button[type='submit']" class="space-y-3">
        <input type="hidden" name="command_key" value="{key}">
        <input type="hidden" name="expected_revision" value="{expected}">
        <input type="hidden" name="expected_artifact" value="{artifact}">
        {reviewer}
        {data}<label class="fieldset"><span class="fieldset-legend">Feedback</span>
        <textarea name="feedback" rows="3" maxlength="16384" class="textarea w-full">
{feedback}</textarea></label>
        {teach}
        <p class="text-xs opacity-70">Submitting settles this exact artifact. Required feedback and data are validated before the decision closes.</p>
        <div class="flex flex-wrap gap-2">{buttons}</div>
        <span class="hidden text-sm [.htmx-request_&]:inline" role="status">Submitting…</span></form>"##,
        decision = view.decision.0,
        key = value("command_key", &fresh_key),
        expected = value("expected_revision", &revision),
        artifact = value("expected_artifact", &view.artifact_digest),
        data = match learning_review {
            Some(lr) => learning_review_form(lr, inputs),
            None => data(view, inputs),
        },
        feedback = escape_html_text(
            inputs
                .and_then(|inputs| inputs.get("feedback"))
                .unwrap_or("")
        ),
    )
}

fn teach_fieldset(view: &DecisionView, inputs: Option<&DecisionInputs>) -> String {
    let Some(options) = &view.teach_options else {
        return String::new();
    };
    let decision = view.decision.0;
    let enabled = inputs.and_then(|i| i.get("teach_enabled")) == Some("1");
    let selected_scope = inputs.and_then(|i| i.get("teach_scope")).unwrap_or("desk");
    let selected_step = inputs.and_then(|i| i.get("teach_step_key")).unwrap_or("");
    let selected_label = inputs
        .and_then(|i| i.get("teach_expected_label"))
        .unwrap_or("");
    let note = inputs.and_then(|i| i.get("teach_note")).unwrap_or("");

    let mut scopes = vec![("desk", "This desk"), ("department", "Its department")];
    if !options.model_steps.is_empty() {
        scopes.push(("step", "One step"));
    }
    let scope_options: String = scopes
        .into_iter()
        .map(|(val, label)| {
            let sel = if val == selected_scope {
                " selected"
            } else {
                ""
            };
            format!(r#"<option value="{val}"{sel}>{label}</option>"#)
        })
        .collect();

    let step_select = if options.model_steps.is_empty() {
        String::new()
    } else {
        let mut step_opts = String::from(r#"<option value="">(none)</option>"#);
        for step in &options.model_steps {
            let sel = if step.step_key == selected_step {
                " selected"
            } else {
                ""
            };
            step_opts.push_str(&format!(
                r#"<option value="{val}"{sel}>{label} ({kind})</option>"#,
                val = escape_html_attr(&step.step_key),
                label = escape_html_text(&step.step_key),
                kind = escape_html_text(&step.step_type),
            ));
        }
        format!(
            r#"<label class="fieldset" for="teach-step-{decision}"><span class="fieldset-legend">Step (when teaching one step)</span><select id="teach-step-{decision}" name="teach_step_key" class="select w-full">{step_opts}</select></label>"#
        )
    };

    let labeled_steps: Vec<_> = options
        .model_steps
        .iter()
        .filter(|step| !step.labels.is_empty())
        .collect();
    let label_select = if labeled_steps.is_empty() {
        String::new()
    } else {
        let mut groups = String::from(r#"<option value="">(none)</option>"#);
        for step in labeled_steps {
            let mut opts = String::new();
            for label in &step.labels {
                let value = format!("{}::{label}", step.step_key);
                let sel = if value == selected_label || label == selected_label {
                    " selected"
                } else {
                    ""
                };
                opts.push_str(&format!(
                    r#"<option value="{val}"{sel}>{text}</option>"#,
                    val = escape_html_attr(&value),
                    text = escape_html_text(label),
                ));
            }
            groups.push_str(&format!(
                r#"<optgroup label="{group}">{opts}</optgroup>"#,
                group = escape_html_attr(&step.step_key),
            ));
        }
        format!(
            r#"<label class="fieldset" for="teach-label-{decision}"><span class="fieldset-legend">Expected label (optional, for classifier or decision steps)</span><select id="teach-label-{decision}" name="teach_expected_label" class="select w-full">{groups}</select></label>"#
        )
    };

    format!(
        r#"<fieldset class="space-y-2"><legend class="font-semibold">Teach this desk</legend>
        <label class="flex items-center gap-2 text-sm" for="teach-enabled-{decision}">
            <input id="teach-enabled-{decision}" type="checkbox" name="teach_enabled" value="1" class="checkbox checkbox-sm"{checked}>
            <span>Turn this feedback into a teaching signal</span>
        </label>
        <p class="text-xs opacity-70">The teaching signal keeps up to 4,096 UTF-8 bytes of its text. The analyst receives up to 2,048 bytes, subject to the available context. A teaching note goes before any feedback in that text.</p>
        <label class="fieldset" for="teach-scope-{decision}">
            <span class="fieldset-legend">Apply to</span>
            <select id="teach-scope-{decision}" name="teach_scope" class="select w-full">{scope_options}</select>
        </label>
        {step_select}
        {label_select}
        <label class="fieldset" for="teach-note-{decision}">
            <span class="fieldset-legend">Teaching note (optional)</span>
            <textarea id="teach-note-{decision}" name="teach_note" rows="2" maxlength="1024" class="textarea w-full">{note_text}</textarea>
        </label>
        </fieldset>"#,
        checked = if enabled { " checked" } else { "" },
        note_text = escape_html_text(note),
    )
}

fn learning_review_form(lr: &LearningReviewView, inputs: Option<&DecisionInputs>) -> String {
    let mut cards = String::new();
    for item in &lr.items {
        let i = item.index;
        let kept = match inputs {
            Some(inp) => inp.get(&format!("lr:{i}:keep")) == Some("1"),
            None => true,
        };
        let text_val = inputs
            .and_then(|inp| inp.get(&format!("lr:{i}:text")))
            .unwrap_or(&item.text);
        let scope_val = inputs
            .and_then(|inp| inp.get(&format!("lr:{i}:scope")))
            .unwrap_or(&item.scope_value);
        let level_val = inputs
            .and_then(|inp| inp.get(&format!("lr:{i}:level")))
            .and_then(|s| s.parse::<i16>().ok())
            .unwrap_or(item.level);
        let label_val = inputs
            .and_then(|inp| inp.get(&format!("lr:{i}:label")))
            .or(item.label.as_deref())
            .unwrap_or("");

        let outsider = if item.external {
            r#" <span class="badge badge-warning badge-xs">Outsider-influenced pass</span>"#
        } else {
            ""
        };
        let inexact = if item.content_exact {
            ""
        } else {
            r#" <span class="badge badge-warning badge-xs">Input level is inexact</span>"#
        };
        let reason_badge = if item.reason.as_deref() == Some("fold_needed") {
            r#" <span class="badge badge-warning badge-xs">Fold needed (cap reached)</span>"#
        } else {
            ""
        };
        let effectiveness_block = super::render_learning_effectiveness(item);
        let current_block = item
            .current_text
            .as_deref()
            .map(|curr| {
                format!(
                    r#"<div class="rounded-box bg-base-100 p-2 text-xs"><span class="font-semibold">Current text:</span> <p class="mt-1 whitespace-pre-wrap">{}</p></div>"#,
                    escape_html_text(curr),
                )
            })
            .unwrap_or_default();
        let text_control = if item.op == "retire" {
            format!(
                r#"<input type="hidden" name="lr:{i}:text" value="">
                   <p class="text-xs opacity-70">Approving retires the active learning shown above.</p>"#
            )
        } else {
            format!(
                r#"<label class="fieldset" for="lr-text-{i}">
                    <span class="fieldset-legend">Proposed text (1–{max} UTF-8 bytes)</span>
                    <textarea id="lr-text-{i}" name="lr:{i}:text" data-lr-text="1" rows="3" maxlength="{max}" class="textarea w-full text-sm">{val}</textarea>
                </label>"#,
                max = limits::MAX_LEARNING_TEXT_BYTES,
                val = escape_html_text(text_val),
            )
        };
        let label_control = if item.kind == "example" && item.op != "retire" {
            format!(
                r#"<label class="fieldset" for="lr-label-{i}">
                    <span class="fieldset-legend">Expected label (1–{max} bytes)</span>
                    <input id="lr-label-{i}" name="lr:{i}:label" data-lr-label="1" class="input input-sm w-full" maxlength="{max}" value="{val}">
                </label>"#,
                max = limits::MAX_EXAMPLE_LABEL_BYTES,
                val = escape_html_attr(label_val),
            )
        } else {
            format!(
                r#"<input type="hidden" name="lr:{i}:label" value="{val}">"#,
                val = escape_html_attr(label_val),
            )
        };
        let scope_control = if item.scope_editable {
            let mut opts = String::new();
            let mut matched = false;
            for choice in &lr.scope_choices {
                if item.kind == "example" && !choice.is_step {
                    continue;
                }
                let sel = if choice.value == scope_val {
                    matched = true;
                    " selected"
                } else {
                    ""
                };
                opts.push_str(&format!(
                    r#"<option value="{v}"{sel}>{l}</option>"#,
                    v = escape_html_attr(&choice.value),
                    l = escape_html_text(&choice.label),
                ));
            }
            if !matched && !scope_val.is_empty() {
                opts.push_str(&format!(
                    r#"<option value="{v}" selected>{l}</option>"#,
                    v = escape_html_attr(scope_val),
                    l = escape_html_text(&item.scope_label),
                ));
            }
            format!(
                r#"<label class="fieldset" for="lr-scope-{i}">
                    <span class="fieldset-legend">Scope</span>
                    <select id="lr-scope-{i}" name="lr:{i}:scope" class="select select-sm w-full">{opts}</select>
                </label>"#
            )
        } else {
            format!(
                r#"<input type="hidden" name="lr:{i}:scope" value="{v}">
                   <p class="text-xs"><span class="font-semibold">Scope:</span> {l} <span class="opacity-60">(fixed for {op})</span></p>"#,
                v = escape_html_attr(&item.scope_value),
                l = escape_html_text(&item.scope_label),
                op = escape_html_text(&item.op),
            )
        };
        let level_opts: String = (0..=9i16)
            .map(|lvl| {
                let sel = if lvl == level_val { " selected" } else { "" };
                format!(r#"<option value="{lvl}"{sel}>Level {lvl}</option>"#)
            })
            .collect();
        let sources_html: String = item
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

        cards.push_str(&format!(
            r#"<div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-2" data-lr-item="{i}" data-lr-op="{op}" data-lr-kind="{kind}">
                <input type="hidden" name="lr:{i}:op" value="{op}">
                <input type="hidden" name="lr:{i}:kind" value="{kind}">
                <input type="hidden" name="lr:{i}:target" value="{target}">
                <input type="hidden" name="lr:{i}:rationale" value="{rationale_attr}">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <div class="flex flex-wrap items-center gap-2 text-xs">
                        <span class="badge badge-outline badge-xs">{op}</span>
                        <span class="badge badge-ghost badge-xs">{kind}</span>
                        <span class="font-medium">{scope_label}</span>
                        {outsider}{inexact}{reason_badge}
                    </div>
                    <label class="flex items-center gap-2 text-xs font-medium" for="lr-keep-{i}">
                        <input id="lr-keep-{i}" type="checkbox" name="lr:{i}:keep" value="1" data-lr-keep="1" class="checkbox checkbox-sm"{checked}>
                        <span>Keep</span>
                    </label>
                </div>
                {effectiveness_block}
                {current_block}
                {text_control}
                {label_control}
                <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <div>{scope_control}</div>
                    <label class="fieldset" for="lr-level-{i}">
                        <span class="fieldset-legend">Access level (sources max L{max_src})</span>
                        <select id="lr-level-{i}" name="lr:{i}:level" data-lr-level="1" class="select select-sm w-full">{level_opts}</select>
                    </label>
                </div>
                <p class="text-xs opacity-80"><span class="font-semibold">Rationale:</span> {rationale}</p>
                <p class="text-xs"><span class="font-semibold">Sources:</span> {sources_html}</p>
            </div>"#,
            op = escape_html_attr(&item.op),
            kind = escape_html_attr(&item.kind),
            target = escape_html_attr(item.target.as_deref().unwrap_or("")),
            rationale_attr = escape_html_attr(&item.rationale),
            scope_label = escape_html_text(&item.scope_label),
            checked = if kept { " checked" } else { "" },
            max_src = item.max_source_level,
            rationale = escape_html_text(&item.rationale),
        ));
    }

    let mut fold_cards = String::new();
    for fold in &lr.folds {
        let i = fold.index;
        let kept = match inputs {
            Some(inp) => inp.get(&format!("lrf:{i}:keep")) == Some("1"),
            None => true,
        };
        let instr_val = inputs
            .and_then(|inp| inp.get(&format!("lrf:{i}:instructions")))
            .unwrap_or(&fold.instructions);
        let diff_html = fold
            .current_instructions
            .as_deref()
            .map(|curr| {
                let diff = crate::application::workflow::authoring::line_diff(curr, instr_val);
                format!(
                    r#"<details class="rounded-box bg-base-100 p-2 text-xs"><summary class="cursor-pointer font-semibold">Diff vs current skill instructions</summary><div class="mt-2">{}</div></details>"#,
                    crate::adapters::http::pages::diff_block(&diff, "Current", "Folded")
                )
            })
            .unwrap_or_default();
        let level_warning = if fold.required_access_level > 0 {
            format!(
                r#"<div role="alert" class="alert alert-warning text-xs">The folded revision requires access level L{}.</div>"#,
                fold.required_access_level
            )
        } else {
            String::new()
        };
        let attachment_scope = crate::adapters::http::pages::learning::fold_attachment_scope(
            &fold.attachments,
            fold.hidden_attachments,
        );
        let absorbed_list: String = fold
            .absorbed_summaries
            .iter()
            .map(|t| format!(r#"<li class="text-xs">{}</li>"#, escape_html_text(t)))
            .collect();
        let target_badge = if fold.target_kind == "new" {
            format!(
                r#"<span class="badge badge-info badge-xs">New skill: {}</span>"#,
                escape_html_text(fold.skill_slug.as_deref().unwrap_or(&fold.skill_name))
            )
        } else {
            format!(
                r#"<span class="badge badge-info badge-xs">Update skill: {}</span>"#,
                escape_html_text(&fold.skill_name)
            )
        };
        fold_cards.push_str(&format!(
            r#"<div class="rounded-box border border-base-300 bg-base-200 p-4 space-y-2" data-lr-fold="{i}">
                <input type="hidden" name="lrf:{i}:scope" value="{scope_val}">
                <input type="hidden" name="lrf:{i}:target_kind" value="{target_kind}">
                <input type="hidden" name="lrf:{i}:skill_id" value="{skill_id}">
                <input type="hidden" name="lrf:{i}:expected_revision_id" value="{expected_rev}">
                <input type="hidden" name="lrf:{i}:slug" value="{slug}">
                <input type="hidden" name="lrf:{i}:name" value="{name}">
                <input type="hidden" name="lrf:{i}:description" value="{desc}">
                <input type="hidden" name="lrf:{i}:absorbs" value="{absorbs_csv}">
                <input type="hidden" name="lrf:{i}:rationale" value="{rationale_attr}">
                <div class="flex flex-wrap items-center justify-between gap-2">
                    <div class="flex flex-wrap items-center gap-2 text-xs">
                        <span class="badge badge-outline badge-xs">fold</span>
                        <span class="font-medium">{scope_label}</span>
                        {target_badge}
                    </div>
                    <label class="flex items-center gap-2 text-xs font-medium" for="lrf-keep-{i}">
                        <input id="lrf-keep-{i}" type="checkbox" name="lrf:{i}:keep" value="1" data-lr-keep="1" class="checkbox checkbox-sm"{checked}>
                        <span>Keep</span>
                    </label>
                </div>
                {level_warning}
                {attachment_scope}
                <div class="rounded-box bg-base-100 p-2 space-y-1">
                    <p class="text-xs font-semibold">Absorbs {n} active learning(s):</p>
                    <ul class="list-disc pl-5 space-y-1">{absorbed_list}</ul>
                </div>
                {diff_html}
                <label class="fieldset" for="lrf-instructions-{i}">
                    <span class="fieldset-legend">Complete folded instructions (1–{max} UTF-8 bytes)</span>
                    <textarea id="lrf-instructions-{i}" name="lrf:{i}:instructions" rows="6" maxlength="{max}" class="textarea w-full font-mono text-xs">{instr_text}</textarea>
                </label>
                <p class="text-xs opacity-80"><span class="font-semibold">Rationale:</span> {rationale}</p>
            </div>"#,
            scope_val = escape_html_attr(&fold.scope_value),
            target_kind = escape_html_attr(&fold.target_kind),
            skill_id = escape_html_attr(fold.skill_id.as_deref().unwrap_or("")),
            expected_rev = escape_html_attr(fold.expected_revision_id.as_deref().unwrap_or("")),
            slug = escape_html_attr(fold.skill_slug.as_deref().unwrap_or("")),
            name = escape_html_attr(&fold.skill_name),
            desc = escape_html_attr(fold.skill_description.as_deref().unwrap_or("")),
            absorbs_csv = escape_html_attr(&fold.absorbs.join(",")),
            rationale_attr = escape_html_attr(&fold.rationale),
            scope_label = escape_html_text(&fold.scope_label),
            checked = if kept { " checked" } else { "" },
            n = fold.absorbs.len(),
            max = limits::MAX_FOLD_INSTRUCTIONS_BYTES,
            instr_text = escape_html_text(instr_val),
            rationale = escape_html_text(&fold.rationale),
        ));
    }

    let folds_section = if fold_cards.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="space-y-3 pt-2">
                <h3 class="text-sm font-semibold">Proposed skill folds (always reviewed)</h3>
                {fold_cards}
            </div>"#
        )
    };

    format!(
        r#"<input type="hidden" name="data_mode" value="learning_review">
        <input type="hidden" name="lr_count" value="{count}">
        <input type="hidden" name="lrf_count" value="{fold_count}">
        <fieldset class="space-y-3" data-learning-review-form="1">
            <legend class="font-semibold">Proposed learning changes</legend>
            <p class="text-xs opacity-70">Uncheck Keep to skip an item. Approve applies valid kept items and dismisses any feedback listed above. Reject leaves the feedback for a later pass.</p>
            {cards}
            {folds_section}
        </fieldset>"#,
        count = lr.items.len(),
        fold_count = lr.folds.len(),
    )
}

fn data(view: &DecisionView, inputs: Option<&DecisionInputs>) -> String {
    if view.subject != DecisionSubject::Business {
        return r#"<input type="hidden" name="data_mode" value="json"><input type="hidden" name="data" value="{}"><p class="text-sm">The protected request above is immutable. Approve or reject it as shown.</p>"#.into();
    }
    let fields = match inputs.and_then(|inputs| inputs.get("data_mode")) {
        Some("json") => None,
        Some("fields") => parameter_fields(view.data_schema.as_ref()),
        _ => fields_for(view.data_schema.as_ref(), &view.proposal),
    };
    let controls = if let Some(fields) = fields {
        let controls: String = fields
            .iter()
            .map(|field| {
                let name = format!("data:{}", field.name);
                let initial = field_value(field, &view.proposal);
                let value = inputs
                    .and_then(|inputs| inputs.get(&name))
                    .unwrap_or(&initial);
                field_control(field, value)
            })
            .collect();
        format!(
            r#"<input type="hidden" name="data_mode" value="fields"><fieldset class="space-y-2"><legend class="font-semibold">Editable decision data</legend>{controls}</fieldset>"#
        )
    } else {
        let initial = serde_json::to_string_pretty(&view.proposal).unwrap_or_default();
        let raw = inputs
            .and_then(|inputs| inputs.get("data"))
            .unwrap_or(&initial);
        format!(
            r#"<input type="hidden" name="data_mode" value="json"><label class="fieldset"><span class="fieldset-legend">Decision data (JSON)</span>
            <textarea name="data" rows="8" class="textarea w-full font-mono text-sm">
{raw}</textarea></label><p class="text-xs opacity-70">This value uses JSON so all keys and values are preserved exactly.</p>"#,
            raw = escape_html_text(raw)
        )
    };
    format!(
        r#"{controls}<details><summary class="link text-xs">Data schema</summary><pre class="whitespace-pre-wrap text-xs">{schema}</pre></details>"#,
        schema = pretty(
            view.data_schema
                .as_ref()
                .unwrap_or(&serde_json::Value::Null)
        )
    )
}

fn field_control(field: &ParameterField, value: &str) -> String {
    let name = escape_html_attr(&format!("data:{}", field.name));
    let required = if field.required { " required" } else { "" };
    let control = match &field.input {
        ParameterInput::Text { max_length } => format!(
            r#"<textarea name="{name}" class="textarea w-full" rows="2"{required}{max}>
{value}</textarea>"#,
            max = max_length
                .map(|max| format!(r#" maxlength="{max}""#))
                .unwrap_or_default(),
            value = escape_html_text(value)
        ),
        ParameterInput::Integer | ParameterInput::Number => format!(
            r#"<input type="number" name="{name}" class="input w-full" step="{step}" value="{value}"{required}>"#,
            step = if field.input == ParameterInput::Integer {
                "1"
            } else {
                "any"
            },
            value = escape_html_attr(value)
        ),
        ParameterInput::Boolean | ParameterInput::Choice(_) => {
            let choices: Vec<&str> = match &field.input {
                ParameterInput::Choice(choices) => choices.iter().map(String::as_str).collect(),
                _ => vec!["true", "false"],
            };
            let mut choices: Vec<_> = std::iter::once("").chain(choices).collect();
            if !choices.contains(&value) {
                choices.push(value);
            }
            let options: String = choices
                .into_iter()
                .map(|choice| {
                    format!(
                        r#"<option value="{value}"{selected}>{label}</option>"#,
                        value = escape_html_attr(choice),
                        selected = if choice == value { " selected" } else { "" },
                        label = escape_html_text(if choice.is_empty() {
                            "(not set)"
                        } else {
                            choice
                        })
                    )
                })
                .collect();
            format!(r#"<select name="{name}" class="select w-full"{required}>{options}</select>"#)
        }
        ParameterInput::Json => format!(
            r#"<textarea name="{name}" rows="3" class="textarea w-full font-mono text-xs"{required}>
{value}</textarea>"#,
            value = escape_html_text(value)
        ),
    };
    format!(
        r#"<label class="fieldset"><span class="fieldset-legend">{label}{mark}</span>{control}<span class="text-xs opacity-70">{description}</span></label>"#,
        label = escape_html_text(&field.name),
        mark = if field.required { " (required)" } else { "" },
        description = escape_html_text(field.description.as_deref().unwrap_or(""))
    )
}
