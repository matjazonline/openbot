//! HTML cards for attaching, ordering, and detaching layer skills on departments, desks,
//! and workflow steps (`plan/.archive/feedback-learning` 04 Batch D).

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::{escape_html_attr, escape_html_text};
use crate::entities::skill::{
    LayerSkillAttachment, LayerSkillTarget, LayerSkillWarning, MAX_LAYER_SKILLS_PER_TARGET,
    SkillSummary,
};

fn alerts_html(
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> String {
    let mut out = String::new();
    if let Some(error) = error {
        out.push_str(&format!(
            r#"<div role="alert" class="alert alert-error text-sm">{}</div>"#,
            escape_html_text(error)
        ));
    }
    if let Some(status) = status {
        out.push_str(&format!(
            r#"<div role="status" class="alert alert-success text-sm">{}</div>"#,
            escape_html_text(status)
        ));
    }
    for warning in warnings {
        out.push_str(&format!(
            r#"<div role="alert" class="alert alert-warning text-sm">{}</div>"#,
            escape_html_text(&warning.message)
        ));
    }
    out
}

fn attachable_options(attachable: &[SkillSummary], attached_ids: &BTreeSet<Uuid>) -> String {
    attachable
        .iter()
        .filter(|skill| !attached_ids.contains(&skill.id))
        .map(|skill| {
            format!(
                r#"<option value="{id}">{name} ({slug} · Rev #{rev})</option>"#,
                id = skill.id,
                name = escape_html_text(&skill.name),
                slug = escape_html_text(skill.slug.as_str()),
                rev = skill.revision_number,
            )
        })
        .collect()
}

fn render_attachment_list(
    attachments: &[LayerSkillAttachment],
    base_url: &str,
    company_id: Uuid,
    hx_target: &str,
    step_key: Option<&str>,
) -> String {
    if attachments.is_empty() {
        return r#"<p class="text-xs opacity-60">No skills attached to this layer yet.</p>"#
            .to_owned();
    }
    let total = attachments.len();
    let step_input = step_key
        .map(|key| {
            format!(
                r#"<input type="hidden" name="step_key" value="{}">"#,
                escape_html_attr(key)
            )
        })
        .unwrap_or_default();
    let target_attr = escape_html_attr(hx_target);
    let rows: String = attachments
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            let move_url = escape_html_attr(&format!(
                "{base_url}/{}/move?company_id={company_id}",
                item.id
            ));
            let detach_url = escape_html_attr(&format!(
                "{base_url}/{}/detach?company_id={company_id}",
                item.id
            ));
            let up_btn = if idx > 0 {
                format!(
                    r##"<form method="post" action="{move_url}" hx-post="{move_url}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']">
                        {step_input}<input type="hidden" name="direction" value="up">
                        <button type="submit" class="btn btn-ghost btn-xs">Up</button>
                    </form>"##
                )
            } else {
                String::new()
            };
            let down_btn = if idx + 1 < total {
                format!(
                    r##"<form method="post" action="{move_url}" hx-post="{move_url}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']">
                        {step_input}<input type="hidden" name="direction" value="down">
                        <button type="submit" class="btn btn-ghost btn-xs">Down</button>
                    </form>"##
                )
            } else {
                String::new()
            };
            format!(
                r##"<li class="rounded-box border border-base-300 bg-base-100 p-3 flex flex-wrap items-center justify-between gap-2">
                    <div class="min-w-0 flex-1">
                        <div class="flex flex-wrap items-center gap-2">
                            <span class="badge badge-outline badge-xs">#{pos}</span>
                            <span class="text-sm font-semibold">{name}</span>
                            <span class="font-mono text-xs opacity-60">{slug}</span>
                            <span class="badge badge-ghost badge-xs">Rev #{rev}</span>
                            <span class="text-xs opacity-60">{bytes} B</span>
                        </div>
                        <p class="mt-0.5 text-xs opacity-70">{desc}</p>
                    </div>
                    <div class="flex items-center gap-1">
                        {up_btn}
                        {down_btn}
                        <form method="post" action="{detach_url}" hx-post="{detach_url}" hx-target="{target_attr}" hx-sync="{target_attr}:drop" hx-swap="outerHTML" hx-disabled-elt="find button[type='submit']">
                            {step_input}
                            <button type="submit" class="btn btn-ghost btn-xs text-error">Detach</button>
                        </form>
                    </div>
                </li>"##,
                pos = idx + 1,
                name = escape_html_text(&item.skill_name),
                slug = escape_html_text(item.skill_slug.as_str()),
                rev = item.current_revision_number,
                bytes = item.instructions_bytes,
                desc = escape_html_text(&item.skill_description),
            )
        })
        .collect();
    format!(r#"<ul class="space-y-2">{rows}</ul>"#)
}

/// Department skills card rendered below learnings in the department workspace.
pub fn department_layer_skills_card(
    company_id: Uuid,
    department_id: Uuid,
    attachments: &[LayerSkillAttachment],
    attachable: &[SkillSummary],
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> String {
    let base_url = format!("/ui/departments/{department_id}/skills");
    let attached_ids: BTreeSet<Uuid> = attachments.iter().map(|a| a.skill_id).collect();
    let options = attachable_options(attachable, &attached_ids);
    let list_html = render_attachment_list(
        attachments,
        &base_url,
        company_id,
        "#department-layer-skills",
        None,
    );
    let attach_form = if attachments.len() >= MAX_LAYER_SKILLS_PER_TARGET {
        format!(
            r#"<p class="text-xs opacity-60">Maximum of {MAX_LAYER_SKILLS_PER_TARGET} department skills attached.</p>"#
        )
    } else if options.is_empty() {
        r#"<p class="text-xs opacity-60">No additional instructions-only skills available to attach.</p>"#
            .to_owned()
    } else {
        let post_url = escape_html_attr(&format!("{base_url}?company_id={company_id}"));
        format!(
            r##"<form method="post" action="{post_url}" hx-post="{post_url}"
                hx-target="#department-layer-skills" hx-sync="#department-layer-skills:drop" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-end gap-2 border-t border-base-300 pt-3">
                <label class="flex flex-col gap-1 flex-1 min-w-0" for="dept-skill-pick-{department_id}">
                    <span class="text-xs">Attach skill (instructions only)</span>
                    <select id="dept-skill-pick-{department_id}" name="skill_id" class="select select-sm w-full" required>{options}</select>
                </label>
                <button type="submit" class="btn btn-primary btn-sm">Attach skill</button>
            </form>"##
        )
    };
    format!(
        r##"<div id="department-layer-skills" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
            <div>
                <h2 class="font-semibold">Department skills ({count}/{cap})</h2>
                <p class="text-xs opacity-70">Runs on desks in this department and its descendants can use these instructions when their desk reaches the skill's unit and the run has clearance. Layer skills never grant tools.</p>
            </div>
            {alerts}
            {list_html}
            {attach_form}
        </div>"##,
        count = attachments.len(),
        cap = MAX_LAYER_SKILLS_PER_TARGET,
        alerts = alerts_html(status, error, warnings),
    )
}

/// Desk skills card rendered below learnings in desk settings.
pub fn desk_layer_skills_card(
    company_id: Uuid,
    channel_id: Uuid,
    attachments: &[LayerSkillAttachment],
    attachable: &[SkillSummary],
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> String {
    let base_url = format!("/ui/channels/{channel_id}/skills");
    let attached_ids: BTreeSet<Uuid> = attachments.iter().map(|a| a.skill_id).collect();
    let options = attachable_options(attachable, &attached_ids);
    let list_html = render_attachment_list(
        attachments,
        &base_url,
        company_id,
        "#desk-layer-skills",
        None,
    );
    let attach_form = if attachments.len() >= MAX_LAYER_SKILLS_PER_TARGET {
        format!(
            r#"<p class="text-xs opacity-60">Maximum of {MAX_LAYER_SKILLS_PER_TARGET} desk skills attached.</p>"#
        )
    } else if options.is_empty() {
        r#"<p class="text-xs opacity-60">No additional instructions-only skills available to attach.</p>"#
            .to_owned()
    } else {
        let post_url = escape_html_attr(&format!("{base_url}?company_id={company_id}"));
        format!(
            r##"<form method="post" action="{post_url}" hx-post="{post_url}"
                hx-target="#desk-layer-skills" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']" class="flex flex-wrap items-end gap-2 border-t border-base-300 pt-3">
                <label class="flex flex-col gap-1 flex-1 min-w-0" for="desk-skill-pick-{channel_id}">
                    <span class="text-xs">Attach skill (instructions only)</span>
                    <select id="desk-skill-pick-{channel_id}" name="skill_id" class="select select-sm w-full" required>{options}</select>
                </label>
                <button type="submit" class="btn btn-primary btn-sm">Attach skill</button>
            </form>"##
        )
    };
    format!(
        r##"<div id="desk-layer-skills" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
            <div>
                <h3 class="font-semibold">Desk skills ({count}/{cap})</h3>
                <p class="text-xs opacity-70">Agent steps on this desk can use these instructions when the desk reaches the skill's unit and the run has clearance.</p>
            </div>
            {alerts}
            {list_html}
            {attach_form}
        </div>"##,
        count = attachments.len(),
        cap = MAX_LAYER_SKILLS_PER_TARGET,
        alerts = alerts_html(status, error, warnings),
    )
}

/// Step skills panel rendered below step learnings on the workflow authoring page.
#[allow(clippy::too_many_arguments)]
pub fn workflow_layer_skills_card(
    company_id: Uuid,
    workflow_id: Uuid,
    attachments: &[LayerSkillAttachment],
    attachable: &[SkillSummary],
    active_model_steps: &BTreeSet<String>,
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> String {
    let base_url = format!("/ui/workflows/{workflow_id}/skills");
    let mut grouped: BTreeMap<String, Vec<LayerSkillAttachment>> = BTreeMap::new();
    for item in attachments {
        if let LayerSkillTarget::Step { step_key, .. } = &item.target {
            grouped
                .entry(step_key.clone())
                .or_default()
                .push(item.clone());
        }
    }
    let mut current_groups = String::new();
    let mut orphan_groups = String::new();
    for (step_key, items) in &grouped {
        let bytes: usize = items.iter().map(|i| i.instructions_bytes).sum();
        let list = render_attachment_list(
            items,
            &base_url,
            company_id,
            "#workflow-layer-skills",
            Some(step_key),
        );
        let is_orphan = !active_model_steps.contains(step_key);
        let badge = if is_orphan {
            r#"<span class="badge badge-warning badge-xs">orphaned</span>"#
        } else {
            ""
        };
        let block = format!(
            r#"<div class="rounded-box border border-base-300 bg-base-100 p-3 space-y-2">
                <div class="flex items-center justify-between gap-2">
                    <div class="flex items-center gap-2">
                        <h4 class="font-mono text-sm font-semibold">{step}</h4>
                        {badge}
                    </div>
                    <span class="text-xs opacity-60">{count}/{cap} · {bytes} B total</span>
                </div>
                {list}
            </div>"#,
            step = escape_html_text(step_key),
            count = items.len(),
            cap = MAX_LAYER_SKILLS_PER_TARGET,
        );
        if is_orphan {
            orphan_groups.push_str(&block);
        } else {
            current_groups.push_str(&block);
        }
    }
    let groups_html = if current_groups.is_empty() {
        r#"<p class="text-xs opacity-60">No step skills attached on current model steps.</p>"#
            .to_owned()
    } else {
        current_groups
    };
    let orphan_skills_section = if orphan_groups.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="space-y-2 border-t border-base-300 pt-3">
                <h4 class="text-xs font-semibold">Orphaned step skills</h4>
                <p class="text-xs opacity-70">These skills stay attached and are not used right now. If a later published version brings their step key back, they will apply again automatically.</p>
                {orphan_groups}
            </div>"#
        )
    };
    let step_datalist: String = active_model_steps
        .iter()
        .map(|key| format!(r#"<option value="{}"></option>"#, escape_html_attr(key)))
        .collect();
    let options: String = attachable
        .iter()
        .map(|skill| {
            format!(
                r#"<option value="{id}">{name} ({slug} · Rev #{rev})</option>"#,
                id = skill.id,
                name = escape_html_text(&skill.name),
                slug = escape_html_text(skill.slug.as_str()),
                rev = skill.revision_number,
            )
        })
        .collect();
    let attach_form = if options.is_empty() {
        r#"<p class="text-xs opacity-60">No instructions-only skills available to attach.</p>"#
            .to_owned()
    } else {
        let post_url = escape_html_attr(&format!("{base_url}?company_id={company_id}"));
        format!(
            r##"<form method="post" action="{post_url}" hx-post="{post_url}"
                hx-target="#workflow-layer-skills" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']" class="space-y-2 border-t border-base-300 pt-3">
                <div class="grid gap-2 sm:grid-cols-2">
                    <label class="flex flex-col gap-1" for="wf-skill-step-key">
                        <span class="text-xs">Step key</span>
                        <input id="wf-skill-step-key" name="step_key" list="wf-skill-model-steps" class="input input-sm w-full" maxlength="128" required>
                        <datalist id="wf-skill-model-steps">{step_datalist}</datalist>
                    </label>
                    <label class="flex flex-col gap-1" for="wf-skill-pick">
                        <span class="text-xs">Skill (instructions only)</span>
                        <select id="wf-skill-pick" name="skill_id" class="select select-sm w-full" required>{options}</select>
                    </label>
                </div>
                <button type="submit" class="btn btn-primary btn-sm">Attach</button>
            </form>"##
        )
    };
    format!(
        r##"<div id="workflow-layer-skills" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
            <div>
                <h3 class="text-sm font-semibold">Step skills</h3>
                <p class="text-xs opacity-70">Instructions-only skills for individual model steps (max {cap} per step; classifier and decision steps total at most 4 KiB inline).</p>
            </div>
            {alerts}
            <div class="space-y-2">{groups_html}</div>
            {orphan_skills_section}
            {attach_form}
        </div>"##,
        cap = MAX_LAYER_SKILLS_PER_TARGET,
        alerts = alerts_html(status, error, warnings),
    )
}
