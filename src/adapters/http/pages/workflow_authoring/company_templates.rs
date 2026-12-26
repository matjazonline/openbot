//! A company's own workflow templates in the workspace (plan company-workflow-templates, batch
//! 3): the "New" pane's section that lists and copies them, with owners' and admins' edit and
//! delete forms, and the Versions tab's form that saves a published version as one. The pages
//! only offer what the caller may do; every write is checked again by the service.
use super::*;
use crate::application::workflow::templates::CompanyTemplateSummary;

/// The "Start from a company template" section of the "New" pane.
pub struct CompanyTemplatesView<'a> {
    pub company_id: Uuid,
    pub templates: &'a [CompanyTemplateSummary],
    /// Owners and admins: offer the edit and delete forms.
    pub manage: bool,
}

fn busy_button(class: &str, label: &str, busy: &str) -> String {
    format!(
        r#"<button type="submit" class="btn btn-sm {class}">
            <span class="loading loading-spinner loading-xs hidden [.htmx-request_&]:inline-block"></span>
            <span class="[.htmx-request_&]:hidden">{label}</span>
            <span class="hidden [.htmx-request_&]:inline">{busy}</span>
        </button>"#
    )
}

/// "saved from <title> version <id> (draft revision n)", or that the version is gone.
fn saved_from(template: &CompanyTemplateSummary) -> String {
    match &template.saved_from {
        Some(saved) => format!(
            "saved from {title} version {version} (draft revision {revision})",
            title = escape_html_text(&saved.title),
            version = short_id(template.source_version.as_uuid()),
            revision = saved.draft_revision,
        ),
        None => format!(
            "saved from version {} (no longer listed)",
            short_id(template.source_version.as_uuid())
        ),
    }
}

fn manage_forms(company_id: Uuid, template: &CompanyTemplateSummary) -> String {
    let id = template.id.as_uuid();
    let revision = template.revision.get();
    format!(
        r##"<details class="mt-1">
            <summary class="cursor-pointer text-sm">Edit details</summary>
            <form class="mt-2 space-y-2" hx-post="/ui/workflows/company-templates/{id}/update?company_id={company_id}"
                hx-target="#workflow-pane" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']">
                <input type="hidden" name="expected_revision" value="{revision}">
                <label class="fieldset">
                    <span class="fieldset-legend">Title</span>
                    <input class="input input-sm w-full" name="title" value="{title}" required maxlength="256" autocomplete="off">
                </label>
                <label class="fieldset">
                    <span class="fieldset-legend">Description</span>
                    <textarea class="textarea textarea-sm w-full" name="description" maxlength="4096">{description}</textarea>
                </label>
                {save}
            </form>
        </details>
        <form hx-post="/ui/workflows/company-templates/{id}/delete?company_id={company_id}"
            hx-target="#workflow-pane" hx-swap="outerHTML"
            hx-disabled-elt="find button[type='submit']"
            hx-confirm="Delete this company template? Drafts already copied from it keep their content.">
            <input type="hidden" name="expected_revision" value="{revision}">
            {delete}
        </form>"##,
        title = escape_html_attr(&template.title),
        description = escape_html_text(&template.description),
        save = busy_button("btn-outline", "Save details", "Saving…"),
        delete = busy_button("btn-ghost text-error", "Delete", "Deleting…"),
    )
}

pub fn company_templates_section(view: &CompanyTemplatesView<'_>) -> String {
    let company_id = view.company_id;
    let rows: String = view
        .templates
        .iter()
        .map(|template| {
            let id = template.id.as_uuid();
            format!(
                r##"<li class="card bg-base-200">
                    <div class="card-body gap-2 p-4">
                        <h4 class="font-semibold">{title}</h4>
                        <p class="text-sm opacity-70">{description}</p>
                        <p class="text-xs opacity-60">Revision {revision} · {saved_from}</p>
                        <div class="flex flex-wrap items-start gap-2">
                            <form hx-post="/ui/workflows/company-templates/{id}/copy?company_id={company_id}"
                                hx-target="#workflow-pane" hx-swap="outerHTML"
                                hx-disabled-elt="find button[type='submit']">
                                <input type="hidden" name="revision" value="{revision}">
                                <input type="hidden" name="command_key" value="{key}">
                                {copy}
                            </form>
                            {manage}
                        </div>
                    </div>
                </li>"##,
                title = escape_html_text(&template.title),
                description = escape_html_text(&template.description),
                revision = template.revision.get(),
                saved_from = saved_from(template),
                key = Uuid::new_v4(),
                copy = busy_button("btn-primary", "Copy", "Copying…"),
                manage = if view.manage {
                    manage_forms(company_id, template)
                } else {
                    String::new()
                },
            )
        })
        .collect();
    let list = if view.templates.is_empty() {
        r#"<p class="text-sm opacity-70">No company templates yet. Owners and admins can save a published version from its Versions tab.</p>"#.to_owned()
    } else {
        format!(r#"<ul class="grid gap-3">{rows}</ul>"#)
    };
    format!(
        r#"<div id="company-templates" class="mt-8 space-y-3">
            <h3 class="font-semibold">Start from a company template</h3>
            <p class="text-sm opacity-70">Saved by this company's owners and admins. A copy is a new draft; changing or deleting the template never changes it.</p>
            {list}
        </div>"#
    )
}

/// The Versions tab's "Save as company template" form, for one published version.
pub struct CompanyTemplateFormView<'a> {
    pub company_id: Uuid,
    pub version: Uuid,
    pub title: &'a str,
    pub description: &'a str,
    /// The templates the form may replace.
    pub templates: &'a [CompanyTemplateSummary],
    /// The chosen target: `None` is "New template".
    pub replace: Option<Uuid>,
    pub banner: Option<&'a str>,
    pub error: Option<&'a str>,
    /// Number of literal Google spreadsheet IDs declared in this published version's source.
    pub declared_spreadsheet_count: usize,
}

/// The note under the form; the editor's "Connections for the draft's tools" is where a copy
/// chooses them (batch 3's copy check).
pub const COMPANY_TEMPLATE_NOTE: &str = "The template keeps this version's title, description and source. Bindings, schedules and the connections chosen for its tools are not included: a copy chooses its own connections in the editor before it is published.";

pub fn company_template_form(view: &CompanyTemplateFormView<'_>) -> String {
    let company_id = view.company_id;
    let choice = |value: &str, label: String, checked: bool| {
        format!(
            r#"<label class="flex items-center gap-2 text-sm"><input type="radio" class="radio radio-sm" name="target" value="{value}" autocomplete="off"{checked}> {label}</label>"#,
            value = escape_html_attr(value),
            checked = if checked { " checked" } else { "" },
        )
    };
    let mut choices = vec![choice(
        "new",
        "New template".to_owned(),
        view.replace.is_none(),
    )];
    choices.extend(view.templates.iter().map(|template| {
        choice(
            &format!("{}@{}", template.id.as_uuid(), template.revision.get()),
            format!(
                "Replace {} (revision {})",
                escape_html_text(&template.title),
                template.revision.get()
            ),
            view.replace == Some(template.id.as_uuid()),
        )
    }));
    let sheets_warning = if view.declared_spreadsheet_count > 0 {
        format!(
            r#"<div id="company-template-sheets-id-warning" class="alert alert-warning text-xs" role="status">This version declares {} literal Google spreadsheet {}. Saving or sharing this template exposes those spreadsheet IDs in its source (never grants or credentials). Any copy or destination company must select its own authorized Google Sheets connection before publishing or binding.</div>"#,
            view.declared_spreadsheet_count,
            if view.declared_spreadsheet_count == 1 {
                "ID"
            } else {
                "IDs"
            },
        )
    } else {
        String::new()
    };
    format!(
        r##"<section id="company-template-form" class="space-y-2 rounded-box border border-base-300 p-3">
            <h3 class="font-semibold">Save version {version_label} as a company template</h3>
            {banner}{error}{sheets_warning}
            <form class="space-y-2" hx-post="/ui/workflows/company-templates?company_id={company_id}"
                hx-target="#company-template-form" hx-swap="outerHTML"
                hx-disabled-elt="find button[type='submit']">
                <input type="hidden" name="version_id" value="{version}">
                <input type="hidden" name="command_key" value="{key}">
                <label class="fieldset">
                    <span class="fieldset-legend">Title</span>
                    <input class="input input-sm w-full" name="title" value="{title}" required maxlength="256" autocomplete="off">
                </label>
                <label class="fieldset">
                    <span class="fieldset-legend">Description</span>
                    <textarea class="textarea textarea-sm w-full" name="description" maxlength="4096">{description}</textarea>
                </label>
                <fieldset class="fieldset">
                    <legend class="fieldset-legend">Save as</legend>
                    {choices}
                </fieldset>
                <p class="text-xs opacity-70">{note}</p>
                {save}
            </form>
        </section>"##,
        version_label = short_id(view.version),
        version = view.version,
        key = Uuid::new_v4(),
        title = escape_html_attr(view.title),
        description = escape_html_text(view.description),
        choices = choices.join(""),
        note = COMPANY_TEMPLATE_NOTE,
        banner = view.banner.map(status_banner).unwrap_or_default(),
        error = form_error_banner(view.error),
        save = busy_button("btn-primary", "Save template", "Saving…"),
    )
}
