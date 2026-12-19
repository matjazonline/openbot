//! Shared skill-library editor for company owners and platform operators, including
//! immutable revision history, diffing (`diff_block`), restore, and access-scoped usage
//! (`plan/.archive/feedback-learning` 04 Batch D).

use std::collections::BTreeMap;

use super::*;
use crate::application::ports::administration::ManagedUnit;
use crate::application::workflow::authoring::line_diff;
use crate::entities::creation::CreationProvenance;
use crate::entities::learning::PracticeRecentUse;
use crate::entities::skill::{
    MAX_SKILL_INSTRUCTIONS_BYTES, Skill, SkillRevision, SkillRevisionSource, SkillRevisionSummary,
    SkillSummary, SkillWhereUsed,
};

#[derive(Debug, Clone, Default)]
pub struct SkillDraft {
    pub id: Option<Uuid>,
    pub current_revision_id: Option<Uuid>,
    pub revision_number: Option<i32>,
    pub access_level: Option<crate::entities::access_level::AccessLevel>,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    /// The owning unit of a stored skill, or the one chosen for a new company skill.
    pub unit_id: Option<Uuid>,
}

impl SkillDraft {
    pub fn stored(skill: &Skill) -> Self {
        Self {
            unit_id: skill.unit_id,
            id: Some(skill.id),
            current_revision_id: Some(skill.current_revision_id),
            revision_number: Some(skill.revision_number),
            access_level: Some(skill.access_level),
            slug: skill.slug.to_string(),
            name: skill.name.clone(),
            description: skill.description.clone(),
            instructions: skill.instructions.clone(),
        }
    }
}

/// Optional company-skill revision history and access-scoped usage panels.
#[derive(Default)]
pub struct SkillDetailPanels<'a> {
    pub revisions: &'a [SkillRevisionSummary],
    pub revision_next_before: Option<i32>,
    pub where_used: Option<&'a SkillWhereUsed>,
    pub revision_usage: Option<&'a BTreeMap<Uuid, PracticeRecentUse>>,
}

/// Everything one skill-library section needs. `company_id = None` is the operator library.
pub struct SkillSection<'a> {
    pub company_id: Option<Uuid>,
    pub skills: &'a [SkillSummary],
    pub next_url: Option<&'a str>,
    pub previous_url: Option<&'a str>,
    pub draft: Option<&'a SkillDraft>,
    pub error: Option<&'a str>,
    pub notice: Option<&'a str>,
    pub editable: bool,
    /// The units this person manages (company skills); empty for the operator library.
    pub units: &'a [ManagedUnit],
    /// The unit a new company skill gets unless another is chosen.
    pub default_unit: Option<Uuid>,
    /// Revision history and "Where used" for the selected company skill (empty when none selected).
    pub detail: SkillDetailPanels<'a>,
}

pub fn company_skills_section(section: &SkillSection<'_>) -> String {
    if !section.editable {
        return r##"<div class="flex-1 overflow-y-auto px-4 py-4 sm:px-6">
            <div class="rounded-box border border-base-300 bg-base-200 p-5">
                <h3 class="font-semibold">Company skills</h3>
                <p class="mt-1 text-sm opacity-70">Only a department's managers can edit its skills.</p>
            </div>
        </div>"##
            .to_string();
    }

    let draft = section.draft.cloned().unwrap_or_default();
    let history_and_usage = match (section.company_id, draft.id) {
        (Some(company_id), Some(skill_id)) => format!(
            "{}{}",
            skill_revision_history_panel(
                company_id,
                skill_id,
                draft.current_revision_id,
                section.detail.revisions,
                section.detail.revision_next_before,
                section.detail.revision_usage,
            ),
            section
                .detail
                .where_used
                .map(skill_where_used_panel)
                .unwrap_or_default(),
        ),
        _ => String::new(),
    };
    format!(
        r##"<div id="skill-library-section" class="flex-1 overflow-y-auto px-4 py-4 sm:px-6">
            {error}{notice}
            <div class="grid grid-cols-1 gap-5 xl:grid-cols-[minmax(0,1fr)_minmax(24rem,1.25fr)]">
                <section class="space-y-3">
                    <div class="flex items-center justify-between gap-3">
                        <div><h3 class="font-semibold">Skills</h3><p class="text-xs opacity-60">Reusable instructions for agents and layers.</p></div>
                        {browse}
                    </div>
                    {list}
                    {pagination}
                </section>
                <section class="space-y-4">{editor}{history_and_usage}</section>
            </div>
        </div>"##,
        error = form_error_banner(section.error),
        notice = notice_banner(section.notice),
        browse = browse_button(section.company_id),
        list = skill_list(section),
        pagination = pagination(section.previous_url, section.next_url),
        editor = skill_editor_fragment(
            section.company_id,
            &draft,
            section.units,
            section.default_unit
        ),
    )
}

fn notice_banner(notice: Option<&str>) -> String {
    notice.map_or_else(String::new, |message| {
        format!(
            r#"<div role="status" class="alert alert-success mb-4 text-sm">{}</div>"#,
            escape_html_text(message)
        )
    })
}

fn browse_button(company_id: Option<Uuid>) -> String {
    company_id.map_or_else(String::new, |company_id| {
        format!(
            r##"<button type="button" class="btn btn-ghost btn-sm"
                hx-get="/ui/companies/{company_id}/skills/library"
                hx-target="#skill-library-browser" hx-swap="innerHTML"
                hx-sync="#skill-library-browser:replace" hx-disabled-elt="this">
                Browse library</button>"##
        )
    })
}

fn skill_list(section: &SkillSection<'_>) -> String {
    if section.skills.is_empty() {
        return r#"<p class="rounded-box border border-dashed border-base-300 p-5 text-sm opacity-60">No skills yet.</p><div id="skill-library-browser"></div>"#.to_string();
    }
    let company_id = section.company_id;
    let rows = section
        .skills
        .iter()
        .map(|skill| {
            let edit_url = skill_url(company_id, Some(skill.id));
            format!(
                r##"<article class="rounded-box border border-base-300 bg-base-200/40 p-4">
                    <div class="flex items-start justify-between gap-3">
                        <div class="min-w-0">
                            <div class="flex flex-wrap items-center gap-2">
                                <h4 class="truncate font-semibold">{name}</h4>
                                <span class="badge badge-ghost badge-xs">Rev #{rev}</span>
                            </div>
                            <p class="font-mono text-xs opacity-60">{slug}</p>
                            <p class="mt-1 text-sm opacity-70">{description}</p>
                        </div>
                        <button type="button" class="btn btn-ghost btn-xs"
                            hx-get="{edit_url}" hx-target="#skill-library-section" hx-swap="outerHTML"
                            hx-sync="#skill-library-section:replace">Edit</button>
                    </div>
                </article>"##,
                name = escape_html_text(&skill.name),
                rev = skill.revision_number,
                slug = escape_html_text(skill.slug.as_str()),
                description = escape_html_text(&skill.description),
            )
        })
        .collect::<String>();
    format!(r#"<div class="space-y-2">{rows}</div><div id="skill-library-browser"></div>"#)
}

fn pagination(previous: Option<&str>, next: Option<&str>) -> String {
    if previous.is_none() && next.is_none() {
        return String::new();
    }
    let link = |label: &str, url: Option<&str>| {
        url.map_or_else(String::new, |url| {
            format!(
                r#"<a class="btn btn-ghost btn-sm" href="{}">{label}</a>"#,
                escape_html_attr(url)
            )
        })
    };
    format!(
        r#"<nav class="mt-3 flex justify-between" aria-label="Skill pages">{}{}</nav>"#,
        link("Previous", previous),
        link("Next", next)
    )
}

fn skill_url(company_id: Option<Uuid>, skill_id: Option<Uuid>) -> String {
    match (company_id, skill_id) {
        (Some(company_id), Some(skill_id)) => {
            format!("/ui/companies/{company_id}/skills/{skill_id}")
        }
        (Some(company_id), None) => format!("/ui/companies/{company_id}/skills"),
        (None, Some(skill_id)) => format!("/ui/skill-library/{skill_id}"),
        (None, None) => "/ui/skill-library".to_string(),
    }
}

pub fn skill_editor_fragment(
    company_id: Option<Uuid>,
    draft: &SkillDraft,
    units: &[ManagedUnit],
    default_unit: Option<Uuid>,
) -> String {
    // A new company skill names its unit; a stored one moves with its own form.
    let unit = match (company_id, draft.id) {
        (Some(_), None) => unit_picker(units, draft.unit_id.or(default_unit)),
        _ => String::new(),
    };
    let unit_move = match (company_id, draft.id) {
        (Some(_), Some(skill_id)) => unit_move_form(
            &format!("{}/move", skill_url(company_id, Some(skill_id))),
            Some("#skill-library-section"),
            units,
            draft.unit_id,
        ),
        _ => String::new(),
    };
    let save_url = skill_url(company_id, draft.id);
    let method = if draft.id.is_some() { "put" } else { "post" };
    let title = if let Some(num) = draft.revision_number {
        format!(r#"Edit skill <span class="badge badge-outline badge-xs ml-1">Rev #{num}</span>"#)
    } else if draft.id.is_some() {
        "Edit skill".to_owned()
    } else {
        "New skill".to_owned()
    };
    let expected_revision_input = draft
        .current_revision_id
        .map(|rev| format!(r#"<input type="hidden" name="expected_revision_id" value="{rev}">"#))
        .unwrap_or_default();
    let access_level = if company_id.is_some() {
        let selected = draft.access_level.map_or(0, |level| level.as_i16());
        let options = (0..=9)
            .map(|level| {
                let selected = if level == selected { " selected" } else { "" };
                format!("<option value=\"{level}\"{selected}>L{level}</option>")
            })
            .collect::<String>();
        format!(
            r#"<label class="form-control"><span class="label text-xs opacity-70">Access level</span>
            <select class="select" name="access_level">{options}</select></label>"#
        )
    } else {
        String::new()
    };
    let delete = draft.id.map_or_else(String::new, |skill_id| {
        format!(
            r##"<button type="button" class="btn btn-error btn-outline ml-auto"
                hx-delete="{}" hx-target="#skill-library-section" hx-swap="outerHTML"
                hx-confirm="Delete this skill? Agents using it will continue without it."
                hx-disabled-elt="this">Delete</button>"##,
            skill_url(company_id, Some(skill_id))
        )
    });
    let editor = format!(
        r##"<form id="skill-editor" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-4"
            hx-{method}="{save_url}" hx-target="#skill-library-section" hx-swap="outerHTML"
            hx-disabled-elt="#skill-library-section button[type='submit']">
            {expected_revision_input}
            <h3 class="font-semibold">{title}</h3>
            <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
                <label class="form-control"><span class="label text-xs opacity-70">Name</span>
                    <input class="input w-full" name="name" required maxlength="120" value="{name}"></label>
                <label class="form-control"><span class="label text-xs opacity-70">Slug</span>
                    <input class="input w-full font-mono" name="slug" required maxlength="80" value="{slug}"></label>
            </div>
            {unit}
            {access_level}
            <label class="form-control"><span class="label text-xs opacity-70">Description</span>
                <textarea class="textarea w-full" name="description" maxlength="500" required>{description}</textarea></label>
            <label class="form-control"><span class="label text-xs opacity-70">Instructions</span>
                <textarea class="textarea min-h-48 w-full" name="instructions" maxlength="{max_instructions}" required>{instructions}</textarea>
                <span class="label text-xs opacity-60">Available to runs cleared for this skill's access level. At most {max_instructions} bytes.</span></label>
            <div class="flex items-center gap-3 border-t border-base-300 pt-4">
                <button type="submit" class="btn btn-primary">
                    <span class="loading loading-spinner loading-sm hidden [.htmx-request_&]:inline-block"></span>
                    <span class="[.htmx-request_&]:hidden">Save skill</span>
                    <span class="hidden [.htmx-request_&]:inline">Saving...</span></button>
                <button type="button" class="btn btn-ghost"
                    hx-get="{base_url}" hx-target="#skill-library-section" hx-swap="outerHTML"
                    hx-sync="#skill-library-section:replace">Clear</button>{delete}
            </div>
        </form>"##,
        method = method,
        save_url = save_url,
        title = title,
        name = escape_html_attr(&draft.name),
        slug = escape_html_attr(&draft.slug),
        description = escape_html_text(&draft.description),
        instructions = escape_html_text(&draft.instructions),
        max_instructions = MAX_SKILL_INSTRUCTIONS_BYTES,
        base_url = skill_url(company_id, None),
        unit = unit,
    );
    format!(
        "{editor}{unit_move}{}",
        skill_bundle_editor(
            company_id,
            draft.id,
            draft.current_revision_id,
            draft.access_level.is_none_or(|level| level.as_i16() == 0),
        )
    )
}

fn provenance_author_label(created_by: &CreationProvenance) -> String {
    match created_by.actor_id {
        Some(id) => format!("{} ({id})", created_by.actor_name),
        None => created_by.actor_name.clone(),
    }
}

/// Renders the diff between two skill revisions using the shared `diff_block` renderer.
pub fn skill_revision_diff_fragment(from: &SkillRevision, to: &SkillRevision) -> String {
    let show_carriage_returns = from.instructions.contains('\r') || to.instructions.contains('\r');
    let before = revision_text_for_diff(from, show_carriage_returns);
    let after = revision_text_for_diff(to, show_carriage_returns);
    let diff = line_diff(&before, &after);
    super::diff_block(
        &diff,
        &format!("Rev #{}", from.number),
        &format!("Rev #{}", to.number),
    )
}

fn revision_text_for_diff(revision: &SkillRevision, show_carriage_returns: bool) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut text = format!(
        "Slug: {}\nName: {}\nDescription: {}\nAccess level: L{}\nRequired tools: {}\nFinal instruction newline: {}\n",
        revision.slug.as_str(),
        revision.name,
        revision.description,
        revision.access_level.as_i16(),
        revision.required_tools.join(", "),
        if revision.instructions.ends_with('\n') {
            "present"
        } else {
            "absent"
        },
    );
    for file in &revision.files {
        let hash = file
            .bytes()
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            .unwrap_or_else(|_| "invalid contents".to_owned());
        let mode = if file.executable {
            "executable"
        } else {
            "regular"
        };
        let _ = writeln!(text, "File {} ({mode}, SHA-256 {hash})", file.path.as_str());
    }
    text.push_str("\nInstructions\n");
    if show_carriage_returns {
        text.push_str(
            &revision
                .instructions
                .replace('\\', "\\\\")
                .replace('\r', "\\r"),
        );
    } else {
        text.push_str(&revision.instructions);
    }
    text
}

fn skill_revision_history_panel(
    company_id: Uuid,
    skill_id: Uuid,
    current_revision_id: Option<Uuid>,
    revisions: &[SkillRevisionSummary],
    next_before: Option<i32>,
    revision_usage: Option<&BTreeMap<Uuid, PracticeRecentUse>>,
) -> String {
    if revisions.is_empty() {
        return String::new();
    }
    let rows: String = revisions
        .iter()
        .map(|rev| {
            let is_current = current_revision_id == Some(rev.id);
            let source_label = match rev.source {
                Some(SkillRevisionSource::Restore) => match rev.restored_from_number {
                    Some(num) => format!("Restored from Rev #{num}"),
                    None => "Restore".to_owned(),
                },
                Some(other) => other.label().to_owned(),
                None => format!("Requires access level L{}", rev.access_level.as_i16()),
            };
            let current_badge = if is_current {
                r#"<span class="badge badge-info badge-xs">current</span>"#
            } else {
                ""
            };
            let restore_btn = match current_revision_id {
                Some(expected) if !is_current && rev.readable => format!(
                    r##"<form method="post" action="/ui/companies/{company_id}/skills/{skill_id}/revisions/{rev_id}/restore"
                        hx-post="/ui/companies/{company_id}/skills/{skill_id}/revisions/{rev_id}/restore"
                        hx-target="#skill-library-section" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type='submit']">
                        <input type="hidden" name="expected_revision_id" value="{expected}">
                        <button type="submit" class="btn btn-ghost btn-xs">Restore</button>
                    </form>"##,
                    rev_id = rev.id,
                ),
                _ => String::new(),
            };
            let usage_html = revision_usage.and_then(|map| map.get(&rev.id)).map_or_else(
                String::new,
                |usage| {
                    let run_noun = if usage.run_count == 1 { "run" } else { "runs" };
                    let hidden_note = if usage.hidden_count > 0 {
                        format!(" (+{} hidden)", usage.hidden_count)
                    } else {
                        String::new()
                    };
                    let body = super::practice_recent_use_fragment(company_id, usage);
                    format!(
                        r#"<details class="mt-2 text-xs">
                            <summary class="cursor-pointer opacity-70">Used in {count} {run_noun}{hidden_note}</summary>
                            <div class="mt-1">{body}</div>
                        </details>"#,
                        count = usage.run_count,
                    )
                },
            );
            format!(
                r#"<li class="rounded-box border border-base-300 bg-base-100 p-3 flex flex-wrap items-start justify-between gap-2">
                    <div class="min-w-0 flex-1">
                        <div class="flex flex-wrap items-center gap-2 text-xs">
                            <span class="font-semibold">Rev #{num}</span>
                            {current_badge}
                            <span class="badge badge-ghost badge-xs">{source}</span>
                            <span class="opacity-70">{author}</span>
                            <span class="opacity-60">{at}</span>
                        </div>
                        <p class="mt-0.5 font-mono text-xs opacity-60">{rev_id}</p>
                        {usage_html}
                    </div>
                    {restore_btn}
                </li>"#,
                num = rev.number,
                source = escape_html_text(&source_label),
                author = escape_html_text(&rev.created_by.as_ref().map(provenance_author_label).unwrap_or_default()),
                at = escape_html_text(&format_date_time(rev.created_at)),
                rev_id = rev.id,
            )
        })
        .collect();

    let readable: Vec<_> = revisions.iter().filter(|rev| rev.readable).collect();
    let compare_section = if readable.len() >= 2 {
        let to_default = readable[0];
        let from_default = readable[1];
        let options = |selected: Uuid| -> String {
            readable
                .iter()
                .map(|rev| {
                    let sel = if rev.id == selected { " selected" } else { "" };
                    format!(
                        r#"<option value="{id}"{sel}>Rev #{num} ({source})</option>"#,
                        id = rev.id,
                        num = rev.number,
                        source = escape_html_text(
                            rev.source
                                .map(SkillRevisionSource::label)
                                .unwrap_or_default()
                        ),
                    )
                })
                .collect()
        };
        format!(
            r##"<div class="border-t border-base-300 pt-3 space-y-2">
                <h4 class="text-xs font-semibold">Compare revisions</h4>
                <form hx-get="/ui/companies/{company_id}/skills/{skill_id}/diff"
                    hx-target="#skill-revision-diff" hx-swap="innerHTML"
                    class="flex flex-wrap items-end gap-2">
                    <label class="flex flex-col gap-1"><span class="text-xs">From</span>
                        <select name="from" class="select select-sm">{from_opts}</select></label>
                    <label class="flex flex-col gap-1"><span class="text-xs">To</span>
                        <select name="to" class="select select-sm">{to_opts}</select></label>
                    <button type="submit" class="btn btn-ghost btn-sm">Compare</button>
                </form>
                <div id="skill-revision-diff"></div>
            </div>"##,
            from_opts = options(from_default.id),
            to_opts = options(to_default.id),
        )
    } else {
        String::new()
    };
    let older = next_before.map(|before| {
        let url = format!("/ui/companies/{company_id}/skills/{skill_id}?revision_before={before}");
        format!(r##"<a class="btn btn-ghost btn-sm" href="{url}" hx-get="{url}" hx-target="#skill-library-section" hx-swap="outerHTML">Older revisions</a>"##)
    }).unwrap_or_default();

    format!(
        r#"<section id="skill-revision-history" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
            <div>
                <h3 class="font-semibold">Revision history ({count})</h3>
                <p class="text-xs opacity-70">Revisions are immutable. Restoring writes a new revision copying the selected one.</p>
            </div>
            <ul class="space-y-2">{rows}</ul>
            {older}
            {compare_section}
        </section>"#,
        count = revisions.len(),
    )
}

fn skill_where_used_panel(used: &SkillWhereUsed) -> String {
    let layers_html = if used.layers.is_empty() {
        r#"<p class="text-xs opacity-60">Not attached to any layer you manage.</p>"#.to_owned()
    } else {
        let items: String = used
            .layers
            .iter()
            .map(|entry| {
                let step = entry
                    .step_key
                    .as_deref()
                    .map(|k| format!(" · step <code>{}</code>", escape_html_text(k)))
                    .unwrap_or_default();
                format!(
                    r#"<li class="text-xs"><span class="badge badge-ghost badge-xs">{layer}</span> <span class="font-semibold">{label}</span>{step} <span class="opacity-60">(position #{pos})</span></li>"#,
                    layer = escape_html_text(entry.layer.as_str()),
                    label = escape_html_text(&entry.target_label),
                    pos = entry.position + 1,
                )
            })
            .collect();
        format!(r#"<ul class="space-y-1">{items}</ul>"#)
    };
    let agents_html = if used.agent_revisions.is_empty() {
        r#"<p class="text-xs opacity-60">No visible active pins.</p>"#.to_owned()
    } else {
        let items: String = used
            .agent_revisions
            .iter()
            .map(|entry| {
                let active = if entry.is_active {
                    r#"<span class="badge badge-info badge-xs">active</span>"#
                } else {
                    r#"<span class="badge badge-ghost badge-xs">historical</span>"#
                };
                let rev_label = entry
                    .skill_revision_number
                    .map(|n| format!("Rev #{n}"))
                    .unwrap_or_else(|| entry.skill_revision_id.to_string());
                format!(
                    r#"<li class="text-xs"><span class="font-semibold">{agent}</span> {active} · pins <span class="badge badge-outline badge-xs">{rev}</span> · <span class="font-mono opacity-60">agent rev {arev}</span></li>"#,
                    agent = escape_html_text(&entry.agent_name),
                    rev = escape_html_text(&rev_label),
                    arev = entry.agent_revision_id,
                )
            })
            .collect();
        format!(r#"<ul class="space-y-1">{items}</ul>"#)
    };
    let hidden_note = if used.hidden_count > 0 {
        format!(
            r#"<p class="text-xs opacity-60">Additional uses omitted: {}. This includes historical pins, uses outside your access, and pins beyond the display limit.</p>"#,
            used.hidden_count
        )
    } else {
        String::new()
    };
    format!(
        r#"<section id="skill-where-used" class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
            <h3 class="font-semibold">Where used</h3>
            <div class="space-y-1"><h4 class="text-xs font-semibold opacity-70">Layer attachments</h4>{layers_html}</div>
            <div class="space-y-1"><h4 class="text-xs font-semibold opacity-70">Agent revisions</h4>{agents_html}<p class="text-xs opacity-60">An agent uses its pinned revision when a layer also attaches this skill.</p></div>
            {hidden_note}
        </section>"#
    )
}

fn skill_bundle_editor(
    company: Option<Uuid>,
    id: Option<Uuid>,
    current_revision_id: Option<Uuid>,
    public_revision: bool,
) -> String {
    let base = skill_url(company, None);
    let selected = skill_url(company, id);
    let upload = if id.is_some() {
        format!("{selected}/bundle")
    } else {
        format!("{base}/import")
    };
    let action = if id.is_some() {
        "Replace directory"
    } else {
        "Import directory"
    };
    let expected_revision_input = if id.is_some() {
        current_revision_id
            .map(|rev| {
                format!(r#"<input type="hidden" name="expected_revision_id" value="{rev}">"#)
            })
            .unwrap_or_default()
    } else {
        String::new()
    };
    let download = if public_revision {
        format!(r#"<a class="link" href="{selected}/bundle">Download ZIP</a>"#)
    } else {
        r#"<p class="text-sm opacity-70">ZIP export is available for public revisions.</p>"#.into()
    };
    let saved = id.map_or_else(String::new, |_| format!(
        r##"{download}
        <div hx-get="{selected}/bundle/files" hx-trigger="load" hx-swap="innerHTML"
            hx-sync="#skill-library-section:replace"><span class="loading loading-spinner loading-sm"></span> Loading files…</div>"##,
    ));
    format!(
        r##"<section class="rounded-box border border-base-300 bg-base-200 p-4 space-y-3">
        <h3 class="font-semibold">Skill directory</h3>
        <p class="text-sm opacity-70">Include SKILL.md and its scripts, references and assets. Executable file permissions are preserved.</p>
        {saved}
        <form method="post" action="{upload}" enctype="multipart/form-data" hx-post="{upload}"
            hx-encoding="multipart/form-data" hx-target="#skill-library-section" hx-swap="outerHTML"
            hx-disabled-elt="#skill-library-section button[type='submit']" class="space-y-3">
            {expected_revision_input}
            <label class="form-control"><span class="label text-xs">ZIP, up to 1 MiB; 64 supporting files and 512 KiB of decoded assets</span>
                <input type="file" class="file-input w-full" name="bundle" accept=".zip,application/zip" required></label>
            <button type="submit" class="btn btn-secondary">
                <span class="loading loading-spinner loading-sm hidden [.htmx-request_&]:inline-block"></span>
                <span class="[.htmx-request_&]:hidden">{action}</span>
                <span class="hidden [.htmx-request_&]:inline">Importing…</span></button>
        </form></section>"##
    )
}

pub fn skill_bundle_files(skill: &Skill) -> String {
    let mut html = String::from(
        "<ul class=\"text-sm space-y-1\"><li><code>SKILL.md</code> — instructions</li>",
    );
    for file in &skill.files {
        let size = match file.bytes() {
            Ok(bytes) => format!("{} bytes", bytes.len()),
            Err(_) => "invalid file data".into(),
        };
        let mode = if file.executable {
            "executable"
        } else {
            "regular file"
        };
        html.push_str(&format!(
            "<li><code>{}</code> — {size}, {mode}</li>",
            escape_html_text(file.path.as_str())
        ));
    }
    html.push_str("</ul>");
    html
}

pub fn library_skill_browser(
    company_id: Uuid,
    skills: &[SkillSummary],
    units: &[ManagedUnit],
    default_unit: Option<Uuid>,
) -> String {
    if skills.is_empty() {
        return r#"<p class="mt-3 text-sm opacity-60">The global skill library is empty.</p>"#
            .to_string();
    }
    let rows = skills
        .iter()
        .map(|skill| {
            format!(
                r##"<form class="mt-2 flex items-center gap-3 rounded-box border border-base-300 p-3"
                    hx-post="/ui/companies/{company_id}/skills/from-library" hx-include="#skill-copy-unit select"
                    hx-target="#skill-library-section" hx-swap="outerHTML" hx-disabled-elt="find button">
                    <input type="hidden" name="skill_id" value="{id}">
                    <span class="min-w-0 flex-1"><strong class="block truncate">{name}</strong>
                        <span class="block text-xs opacity-60">{description}</span></span>
                    <button class="btn btn-primary btn-outline btn-sm">
                        <span class="loading loading-spinner loading-xs hidden [.htmx-request_&]:inline-block"></span>
                        <span class="[.htmx-request_&]:hidden">Copy</span><span class="hidden [.htmx-request_&]:inline">Copying...</span></button>
                </form>"##,
                id = skill.id,
                name = escape_html_text(&skill.name),
                description = escape_html_text(&skill.description),
            )
        })
        .collect::<String>();
    format!(
        r#"<div class="mt-3"><h4 class="text-sm font-semibold">Global library</h4>
            <div id="skill-copy-unit">{picker}</div>{rows}</div>"#,
        picker = unit_picker(units, default_unit),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_instructions_with_html_in_their_text_are_escaped() {
        let draft = SkillDraft {
            instructions: ["</textarea><scr", "ipt>alert(1)</scr", "ipt>"].concat(),
            ..SkillDraft::default()
        };
        let html = skill_editor_fragment(Some(Uuid::nil()), &draft, &[], None);
        assert!(!html.contains(&["<scr", "ipt>"].concat()));
        // The whole form has honest `</textarea></label>` closes; only the injected one must not appear.
        assert!(!html.contains(&["</textarea><scr", "ipt>"].concat()));
        assert!(html.contains("&lt;/textarea&gt;&lt;script&gt;"));
    }
}
