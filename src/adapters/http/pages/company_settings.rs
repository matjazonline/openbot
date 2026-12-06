//! The `/ui` Companies workspace: the same shell as the mailbox, with the companies themselves in
//! the sidebar instead of one company's channels or agents.
//!
//! It is the one `/ui` workspace whose sidebar is not scoped to a company — picking an entry
//! swaps that company's settings into `#company-pane` over htmx, and every write re-renders the
//! pane with the sidebar list riding along out of band, so a rename or a delete shows up at once.
//!
//! The pane has two tabs: the company's own settings, and its team — see [`team_tab`], which is
//! rendered into [`CompanyPaneBody::Team`] rather than into a workspace of its own, because a
//! team only means anything as the team *of* a company.

use super::*;

/// Which half of a company's pane the request asked for.
///
/// The team used to be a workspace of its own; it is now the second tab of the company it belongs
/// to, so `?tab=` is what says which one to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompanyTab {
    #[default]
    Settings,
    Team,
    Skills,
    Departments,
    Goals,
}

impl CompanyTab {
    /// What `?tab=` names. Anything unrecognised is the settings the pane opens on.
    pub fn from_query(value: Option<&str>) -> Self {
        match value.map(str::trim) {
            Some("team") => CompanyTab::Team,
            Some("skills") => CompanyTab::Skills,
            Some("departments") => CompanyTab::Departments,
            Some("goals") => CompanyTab::Goals,
            _ => CompanyTab::Settings,
        }
    }
}

/// What the company pane holds below its tabs.
///
/// The team arrives pre-rendered rather than as its parts: it is [`team_tab`]'s own two columns,
/// and this pane's job is only to give them somewhere to sit. Holding the body rather than a
/// `tab` field beside it is also what keeps "Team is lit" and "the team is showing" the same
/// fact.
pub enum CompanyPaneBody<'a> {
    Settings,
    Team(&'a str),
    Skills(&'a str),
    Departments(&'a str),
    Goals(&'a str),
}

impl CompanyPaneBody<'_> {
    fn tab(&self) -> CompanyTab {
        match self {
            CompanyPaneBody::Settings => CompanyTab::Settings,
            CompanyPaneBody::Team(_) => CompanyTab::Team,
            CompanyPaneBody::Skills(_) => CompanyTab::Skills,
            CompanyPaneBody::Departments(_) => CompanyTab::Departments,
            CompanyPaneBody::Goals(_) => CompanyTab::Goals,
        }
    }
}

/// The company list in the sidebar — the only part of the workspace a write has to refresh.
pub struct CompanySettingsList<'a> {
    pub companies: &'a [Company],
    pub selected_company_id: Option<Uuid>,
}

/// The Companies workspace for one request.
pub struct CompanySettingsPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub list: &'a CompanySettingsList<'a>,
    /// Which company the rail's other workspaces point at, and whose face it ends on.
    ///
    /// Not the same as the list's selection: opening the create form deselects the list but must
    /// not empty the rail, and a user with no company yet has nothing for it to point at.
    pub rail_company: Option<&'a Company>,
    /// Pre-rendered right-hand pane: a company's settings, the create form, or a placeholder.
    pub pane_html: &'a str,
}

/// What a company form was last submitted with, so a rejected submit comes back filled in.
///
/// The create form and the edit form take exactly these fields, which is why they share one
/// renderer; only the URL they submit to differs.
#[derive(Debug, Clone)]
pub struct CompanyDraft<'a> {
    pub name: &'a str,
    pub slug: &'a str,
    /// The picture as the picker is holding it, blank for the letter bubble. Kept as the
    /// submitted text so a rejected save comes back showing what was picked -- see
    /// [`company_fields`], which is where it becomes an [`AvatarUrl`] again.
    pub avatar_url: &'a str,
    pub default_add_3rd_party: bool,
    pub allow_agent_procedures: bool,
    pub model_connections: Vec<CompanyModelConnectionDraft>,
}

#[derive(Debug, Clone, Default)]
pub struct CompanyModelConnectionDraft {
    pub provider: String,
    pub models: String,
    pub is_default: bool,
    /// Safe metadata only. The renderer has no field capable of carrying the credential itself.
    pub has_api_key: bool,
    /// A deliberate request to remove this provider connection when the form is saved.
    pub remove: bool,
}

impl Default for CompanyDraft<'_> {
    fn default() -> Self {
        Self {
            name: "",
            slug: "",
            avatar_url: "",
            default_add_3rd_party: true,
            allow_agent_procedures: false,
            model_connections: Vec::new(),
        }
    }
}

/// The settings pane for a company that already exists.
pub struct CompanyEditPane<'a> {
    pub company: &'a Company,
    pub model_connections: &'a [CompanyModelConnection],
    /// Domain the channel addresses are built on, e.g. `mailagents.com`.
    pub app_domain_name: &'a str,
    /// How much the company holds, for the summary above the form.
    pub counts: CompanyCounts,
    /// What the user last typed, when a save was rejected; `None` shows the stored company.
    pub draft: Option<&'a CompanyDraft<'a>>,
    pub error: Option<&'a str>,
    /// Only owners may change company-level configuration.
    pub editable: bool,
    /// The Resend panel, already rendered — see [`company_resend_api_section`]. It is written by its
    /// own requests and arrives pre-rendered for the same reason the team tab does: this pane's
    /// job is to give it somewhere to sit, not to know what a provider account is.
    pub resend_api_section: &'a str,
    /// Which tab the pane is open on, and — for the team — what it is showing.
    pub body: CompanyPaneBody<'a>,
}

/// The pane for a company that does not exist yet.
pub struct CompanyCreatePane<'a> {
    pub draft: &'a CompanyDraft<'a>,
    pub error: Option<&'a str>,
}

/// What a company currently contains, as the pane summarises it.
///
/// Both numbers are counts of the same shape, so they are named rather than passed as a pair.
#[derive(Debug, Clone, Copy, Default)]
pub struct CompanyCounts {
    /// Desks only; rooms are counted apart (09R-P05-D1 D1.1).
    pub channels: usize,
    pub rooms: usize,
    pub departments: usize,
    pub agents: usize,
    pub skills: usize,
}

pub fn company_settings_page(page: &CompanySettingsPage<'_>) -> String {
    let content = format!(
        r##"
        <aside class="ui-pane-list flex w-64 shrink-0 flex-col border-r border-base-300 bg-base-200">
            {header}
            {list_html}
            <div class="border-t border-base-300 p-2">
                <button type="button" class="btn btn-primary btn-sm btn-block justify-start"
                    hx-get="/ui/companies/new"
                    hx-target="#company-pane" hx-swap="outerHTML" hx-sync="#company-pane:replace"
                    hx-push-url="/ui/companies?new=1">{plus_glyph} New Company</button>
            </div>
        </aside>
        {pane_html}
        "##,
        header = sidebar_header("Companies", "Every desk, agent and thread lives in one."),
        plus_glyph = icon(Icon::Plus, BUTTON_ICON),
        list_html = company_settings_list(page.list, FragmentSwap::Inline),
        pane_html = page.pane_html,
    );

    ui_shell(&UiShell {
        title: "Companies",
        user: page.user,
        company: page.rail_company,
        section: UiSection::Companies,
        content: &content,
    })
}

/// One entry per company, keyed `#company-menu` so the mailbox's selection highlighting applies
/// here unchanged.
///
/// Rendered out of band after a write, so a created, renamed or deleted company shows up without
/// the pane having to reload the whole workspace.
pub fn company_settings_list(list: &CompanySettingsList<'_>, swap: FragmentSwap) -> String {
    let entries: String = list
        .companies
        .iter()
        .map(|company| {
            company_settings_entry(company, list.selected_company_id == Some(company.id))
        })
        .collect();

    let menu_body = if list.companies.is_empty() {
        r##"<li class="px-2 py-6 text-center text-xs opacity-60">No companies yet. Create your first one below.</li>"##
            .to_string()
    } else {
        entries
    };

    format!(
        r##"<ul id="company-menu" class="menu w-full flex-1 flex-nowrap gap-1 overflow-y-auto px-2"{oob}>{menu_body}</ul>"##,
        oob = swap.oob_attribute(),
    )
}

fn company_settings_entry(company: &Company, selected: bool) -> String {
    format!(
        r##"
                <li>
                    <a href="/ui/companies?company_id={company_id}"
                        class="flex flex-col items-start gap-0.5 {active}">
                        <span class="w-full truncate">{name}</span>
                        <span class="w-full truncate font-mono text-[11px] opacity-60">/{slug}</span>
                    </a>
                </li>
        "##,
        active = if selected { "menu-active" } else { "" },
        company_id = company.id,
        name = escape_html_text(&company.name),
        slug = escape_html_text(&company.slug),
    )
}

/// The pane before a company is picked.
pub fn company_settings_empty_pane(message: &str, swap: FragmentSwap) -> String {
    format!(
        r##"
        <section id="company-pane"{PANE_SKELETON} data-pane-empty class="ui-pane-detail flex min-w-0 flex-1 items-center justify-center bg-base-100 p-8"{oob}>
            <p class="text-center text-sm opacity-60">{message}</p>
        </section>
        "##,
        oob = swap.oob_attribute(),
        message = escape_html_text(message),
    )
}

pub fn company_edit_pane(pane: &CompanyEditPane<'_>) -> String {
    let company_id = pane.company.id;

    format!(
        r##"
        <section id="company-pane"{PANE_SKELETON} class="ui-pane-detail flex min-w-0 flex-1 flex-col bg-base-100">
            <div class="border-b border-base-300 px-6 pt-4">
                <div class="flex items-start justify-between gap-3">
                    <div class="min-w-0">
                        <h2 class="truncate text-xl font-bold">{name}</h2>
                        <p class="truncate font-mono text-xs opacity-60">@{slug}.{app_domain_name} &middot; added {created_at}</p>
                    </div>
                    <a href="/ui?company_id={company_id}" class="btn btn-ghost btn-sm shrink-0">Open Mailbox</a>
                </div>
                {tabs}
            </div>
            {body}
        </section>
        "##,
        name = escape_html_text(&pane.company.name),
        slug = escape_html_text(&pane.company.slug),
        app_domain_name = escape_html_text(pane.app_domain_name),
        created_at = super::format_date(pane.company.created_at),
        tabs = company_tabs(company_id, pane.body.tab()),
        body = match pane.body {
            CompanyPaneBody::Settings => company_settings_body(pane),
            CompanyPaneBody::Team(html) => html.to_string(),
            CompanyPaneBody::Skills(html) => html.to_string(),
            CompanyPaneBody::Departments(html) => html.to_string(),
            CompanyPaneBody::Goals(html) => html.to_string(),
        },
    )
}

/// The pane's tabs, as ordinary links rather than htmx swaps.
///
/// A tab is a whole pane, and a plain URL is what makes one shareable and what the back button
/// already understands — the same reason the sidebar's own entries are links.
fn company_tabs(company_id: Uuid, tab: CompanyTab) -> String {
    format!(
        r##"
                <div role="tablist" class="tabs tabs-border -mb-px mt-3">
                    <a role="tab" class="tab" href="/ui/companies/{company_id}/mcp-connections">MCP servers</a>
                    <a role="tab" class="tab" href="/ui/companies/{company_id}/local-agents">Local agents</a>
                    <a role="tab" class="tab {settings_active}" href="/ui/companies?company_id={company_id}">Settings</a>
                    <a role="tab" class="tab {team_active}" href="{team_url}">Team</a>
                    <a role="tab" class="tab {skills_active}" href="/ui/companies?company_id={company_id}&amp;tab=skills">Skills</a>
                    <a role="tab" class="tab {departments_active}" href="/ui/companies?company_id={company_id}&amp;tab=departments">Departments</a>
                    <a role="tab" class="tab {goals_active}" href="/ui/companies?company_id={company_id}&amp;tab=goals">Goals</a>
                </div>
        "##,
        settings_active = if tab == CompanyTab::Settings {
            "tab-active"
        } else {
            ""
        },
        team_active = if tab == CompanyTab::Team {
            "tab-active"
        } else {
            ""
        },
        skills_active = if tab == CompanyTab::Skills {
            "tab-active"
        } else {
            ""
        },
        departments_active = if tab == CompanyTab::Departments {
            "tab-active"
        } else {
            ""
        },
        goals_active = if tab == CompanyTab::Goals {
            "tab-active"
        } else {
            ""
        },
        team_url = team_url(company_id, TeamSelection::None),
    )
}

/// The Settings tab: what the company holds, and the form that changes it.
fn company_settings_body(pane: &CompanyEditPane<'_>) -> String {
    if !pane.editable {
        return format!(
            r##"
            <div class="flex-1 overflow-y-auto px-4 py-4 sm:px-6">
                <div class="rounded-box border border-base-300 bg-base-200 p-5">
                    <h3 class="font-semibold">Company settings</h3>
                    <p class="mt-1 text-sm opacity-70">Only the company owner can edit these settings.</p>
                </div>
                {typesafe}
                {memory}
            </div>
            "##,
            typesafe = company_typesafe::loader(pane.company.id),
            memory = company_memory::loader(pane.company.id)
        );
    }

    let stored = stored_draft(pane.company, pane.model_connections);
    let mut draft = pane.draft.cloned().unwrap_or(stored);
    // A rejected form contains only safe submitted metadata. Re-attach the stored/not-stored bit
    // from the server-side projection so a newly typed provider is never described as stored.
    for connection in &mut draft.model_connections {
        connection.has_api_key = pane
            .model_connections
            .iter()
            .any(|stored| stored.has_api_key && stored.provider.as_str() == connection.provider);
    }
    let company_id = pane.company.id;

    format!(
        r##"
            <div class="flex-1 overflow-y-auto px-4 py-4 sm:px-6">
                {error_html}
                {workspace_links}
                <form hx-put="/ui/companies/{company_id}" hx-target="#company-pane" hx-swap="outerHTML" class="space-y-4">
                    {fields}
                    <div class="flex items-center gap-3 border-t border-base-300 pt-4">
                        <button type="submit" class="btn btn-primary">
                            <span class="loading loading-spinner loading-sm hidden [.htmx-request_&]:inline-block"></span>
                            <span class="[.htmx-request_&]:hidden">Save Changes</span>
                            <span class="hidden [.htmx-request_&]:inline">Saving...</span>
                        </button>
                        <button type="button" class="btn btn-ghost"
                            hx-get="/ui/companies/close"
                            hx-target="#company-pane" hx-swap="outerHTML" hx-sync="#company-pane:replace"
                            hx-push-url="/ui/companies">Cancel</button>
                        <button type="button" class="btn btn-error btn-outline ml-auto"
                            hx-delete="/ui/companies/{company_id}"
                            hx-target="#company-pane" hx-swap="outerHTML"
                            hx-confirm="Delete company '{name}'? Its desks, agents and threads go with it."
                            hx-push-url="/ui/companies">Delete Company</button>
                    </div>
                </form>
                {resend_api_section}
                {typesafe}
                {memory}
            </div>
        "##,
        name = escape_html_text(&pane.company.name),
        error_html = form_error_banner(pane.error),
        resend_api_section = pane.resend_api_section,
        typesafe = company_typesafe::loader(company_id),
        memory = company_memory::loader(company_id),
        workspace_links = workspace_links(company_id, pane.counts),
        fields = company_fields(&draft),
    )
}

pub fn company_create_pane(pane: &CompanyCreatePane<'_>) -> String {
    format!(
        r##"
        <section id="company-pane"{PANE_SKELETON} class="ui-pane-detail flex min-w-0 flex-1 flex-col bg-base-100">
            <div class="border-b border-base-300 px-4 py-4 sm:px-6">
                <h2 class="text-xl font-bold">New company</h2>
                <p class="text-xs opacity-70">A company owns its desks, agents and threads, and its slug is the domain part their addresses are built on.</p>
            </div>
            <div class="flex-1 overflow-y-auto px-4 py-4 sm:px-6">
                {error_html}
                <form class="space-y-4" hx-post="/ui/companies" hx-target="#company-pane" hx-swap="outerHTML"
                    hx-disabled-elt="find button[type='submit']">
                    {fields}
                    <div class="flex items-center gap-3">
                        <button type="submit" class="btn btn-primary">
                            <span class="loading loading-spinner loading-sm hidden [.htmx-request_&]:inline-block"></span>
                            <span class="[.htmx-request_&]:hidden">Create Company</span>
                            <span class="hidden [.htmx-request_&]:inline">Creating...</span>
                        </button>
                        <button type="button" class="btn btn-ghost"
                            hx-get="/ui/companies/close"
                            hx-target="#company-pane" hx-swap="outerHTML" hx-sync="#company-pane:replace"
                            hx-push-url="/ui/companies">Cancel</button>
                    </div>
                </form>
            </div>
        </section>
        "##,
        error_html = form_error_banner(pane.error),
        fields = company_fields(pane.draft),
    )
}

/// Where the rest of `/ui` is for this company, with what it currently holds.
///
/// The workspace is reached from the rail too, but the rail is icons only — this says how much is
/// actually in there.
fn workspace_links(company_id: Uuid, counts: CompanyCounts) -> String {
    format!(
        r##"
                <div class="mb-4 grid grid-cols-2 gap-2 sm:grid-cols-8">
                    <a href="/ui/channels?company_id={company_id}" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{channels}</span>
                        <span class="text-[11px] font-normal opacity-60">Desks</span>
                    </a>
                    <a href="/ui/rooms?company_id={company_id}" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{rooms}</span>
                        <span class="text-[11px] font-normal opacity-60">Rooms</span>
                    </a>
                    <a href="/ui/companies?company_id={company_id}&amp;tab=departments" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{departments}</span>
                        <span class="text-[11px] font-normal opacity-60">Departments</span>
                    </a>
                    <a href="/ui/agents?company_id={company_id}" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{agents}</span>
                        <span class="text-[11px] font-normal opacity-60">Agents</span>
                    </a>
                    <a href="/ui/companies?company_id={company_id}&amp;tab=skills" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{skills}</span>
                        <span class="text-[11px] font-normal opacity-60">Skills</span>
                    </a>
                    <a href="/ui/companies/{company_id}/usage" class="btn btn-ghost h-auto flex-col gap-0 py-2">Model usage</a>
                    <a href="/ui/work?company_id={company_id}" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{work_glyph}</span>
                        <span class="text-[11px] font-normal opacity-60">Work</span>
                    </a>
                    <a href="/ui?company_id={company_id}" class="btn btn-ghost h-auto flex-col gap-0 py-2">
                        <span class="text-lg font-bold">{mailbox_glyph}</span>
                        <span class="text-[11px] font-normal opacity-60">Mailbox</span>
                    </a>
                </div>
        "##,
        channels = counts.channels,
        rooms = counts.rooms,
        departments = counts.departments,
        agents = counts.agents,
        skills = counts.skills,
        work_glyph = icon(Icon::Gear, "h-5 w-5"),
        mailbox_glyph = icon(Icon::Mail, "h-5 w-5"),
    )
}

/// Everything about a company except which URL its form submits to.
fn company_fields(draft: &CompanyDraft<'_>) -> String {
    let overrides_open = if draft.model_connections.is_empty() {
        ""
    } else {
        " open"
    };

    // Taken as text and parsed here rather than carried as a URL, so a tampered hidden field
    // cannot reach the `<img src>` the bubble draws.
    let picture = AvatarUrl::parse(draft.avatar_url).ok().flatten();
    let company_model_connections = company_model_connections(draft);

    format!(
        r##"
                    {picture_field}
                    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
                        <label class="form-control w-full">
                            <div class="label"><span class="text-xs opacity-70">Company Name</span></div>
                            <input type="text" name="name" required value="{name}" placeholder="Acme Corporation"
                                data-input="slugify"
                                class="input w-full">
                        </label>
                        <label class="form-control w-full">
                            <div class="label"><span class="text-xs opacity-70">Slug (the address domain)</span></div>
                            <input type="text" name="slug" required value="{slug}" placeholder="acme-corporation"
                                class="input w-full font-mono">
                        </label>
                    </div>
                    <details class="collapse-arrow collapse border border-base-300 bg-base-200">
                        <summary class="collapse-title text-sm font-medium">New assistant desk defaults</summary>
                        <div class="collapse-content space-y-4">
                            <label class="form-control"><span class="text-xs opacity-70">Allow trusted senders to add third parties</span>
                                <select name="default_add_3rd_party" class="select w-full"><option value="true"{default_third_party_yes}>Yes</option><option value="false"{default_third_party_no}>No</option></select>
                            </label>
                        </div>
                    </details>
                    <div class="rounded-box border border-base-300 bg-base-200 p-4">
                        <label class="label cursor-pointer items-start gap-3">
                            <input type="checkbox" name="allow_agent_procedures" value="true" class="checkbox checkbox-sm"{allow_agent_procedures_checked}>
                            <span class="flex flex-col gap-1">
                                <span class="text-sm font-medium">Allow Agent Builder to author YAML procedures</span>
                                <span class="text-xs opacity-70">Off by default. When enabled, Agent Builder may propose custom YAML procedures in blueprints, the person approving the blueprint sees each one in full, and desk bindings to a procedure the Builder adds or changes start paused until a person turns them on.</span>
                            </span>
                        </label>
                    </div>
                    <details class="collapse-arrow collapse border border-base-300 bg-base-200"{overrides_open}>
                        <summary class="collapse-title text-sm font-medium">Model providers</summary>
                        <div class="collapse-content space-y-4">
                            <p class="text-[11px] opacity-60">Enable provider credentials and the models agents may select. Leave an existing API key blank to keep it; use Remove provider to delete that credential deliberately. The default provider's first model is inherited by agents with no explicit selection.</p>
                            {company_model_connections}
                        </div>
                    </details>
        "##,
        picture_field = avatar_picker(&AvatarPicker {
            field_id: "company-avatar",
            avatar_url: picture.as_ref(),
            name: draft.name,
            label: "Company Picture",
            error: None,
        }),
        name = escape_html_text(draft.name),
        slug = escape_html_text(draft.slug),
        default_third_party_yes = if draft.default_add_3rd_party {
            " selected"
        } else {
            ""
        },
        default_third_party_no = if draft.default_add_3rd_party {
            ""
        } else {
            " selected"
        },
        allow_agent_procedures_checked = if draft.allow_agent_procedures {
            " checked"
        } else {
            ""
        },
    )
}

fn company_model_connections(draft: &CompanyDraft<'_>) -> String {
    unit_model_connection_fields(&draft.model_connections)
}

/// The provider rows of a model connection form, plus one blank row while below the bound; the
/// company settings form (the root's connections) and a department's form (Plan07 02A) share it.
pub fn unit_model_connection_fields(rows: &[CompanyModelConnectionDraft]) -> String {
    let mut rows = rows.to_vec();
    if rows.len() < crate::use_cases::company::MAX_COMPANY_MODEL_CONNECTIONS {
        rows.push(CompanyModelConnectionDraft {
            is_default: rows.is_empty(),
            ..CompanyModelConnectionDraft::default()
        });
    }
    rows.into_iter()
        .enumerate()
        .map(|(index, connection)| {
            let default_checked = if connection.is_default { " checked" } else { "" };
            let key_placeholder = if connection.has_api_key {
                "Leave blank to keep the stored key"
            } else {
                "Required for a new provider"
            };
            let unused_option = if connection.has_api_key {
                ""
            } else {
                r#"<option value="">Unused</option>"#
            };
            let remove_control = if connection.has_api_key || connection.remove {
                format!(
                    r#"<label class="label cursor-pointer gap-2 self-end pb-3 text-error"><input type="checkbox" name="connection_{index}_remove" value="true" class="checkbox checkbox-error checkbox-sm"{}><span class="text-xs">Remove provider</span></label>"#,
                    if connection.remove { " checked" } else { "" },
                )
            } else {
                String::new()
            };
            format!(
                r##"<fieldset class="rounded-box border border-base-300 p-3">
                    <div class="grid grid-cols-1 gap-3 md:grid-cols-[1fr_2fr_2fr_auto_auto]">
                        <label class="form-control"><span class="text-xs opacity-70">Provider</span>
                            <select name="connection_{index}_provider" class="select w-full font-mono text-sm">
                                {unused_option}
                                {provider_options}
                            </select>
                        </label>
                        <label class="form-control"><span class="text-xs opacity-70">Enabled models</span>
                            <input name="connection_{index}_models" value="{models}" placeholder="model-a, model-b" class="input w-full font-mono text-sm">
                        </label>
                        <label class="form-control"><span class="text-xs opacity-70">API key</span>
                            <input type="password" name="connection_{index}_api_key" value="" placeholder="{key_placeholder}" autocomplete="new-password" class="input w-full font-mono text-sm">
                        </label>
                        <label class="label cursor-pointer gap-2 self-end pb-3"><input type="radio" name="default_model_provider" value="{index}" class="radio radio-sm"{default_checked}><span class="text-xs">Default</span></label>
                        {remove_control}
                    </div>
                </fieldset>"##,
                unused_option = unused_option,
                provider_options = crate::model_providers::SUPPORTED_MODEL_PROVIDERS
                    .into_iter()
                    .map(|provider| format!(
                        r#"<option value="{provider}"{}>{provider}</option>"#,
                        if connection.provider == provider { " selected" } else { "" }
                    ))
                    .collect::<String>(),
                models = escape_html_attr(&connection.models),
                key_placeholder = escape_html_attr(key_placeholder),
                remove_control = remove_control,
            )
        })
        .collect()
}

/// Stored connections as the form rows see them.
pub fn model_connection_drafts(
    connections: &[CompanyModelConnection],
) -> Vec<CompanyModelConnectionDraft> {
    connections
        .iter()
        .map(|connection| CompanyModelConnectionDraft {
            provider: connection.provider.to_string(),
            models: connection
                .models
                .iter()
                .map(ModelName::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            is_default: connection.is_default,
            has_api_key: connection.has_api_key,
            remove: false,
        })
        .collect()
}

/// A stored company as the form sees it.
fn stored_draft<'a>(
    company: &'a Company,
    connections: &[CompanyModelConnection],
) -> CompanyDraft<'a> {
    CompanyDraft {
        name: &company.name,
        slug: &company.slug,
        avatar_url: company.avatar_url.as_deref().unwrap_or(""),
        default_add_3rd_party: company.channel_defaults.add_3rd_party,
        allow_agent_procedures: company.allow_agent_procedures,
        model_connections: model_connection_drafts(connections),
    }
}
