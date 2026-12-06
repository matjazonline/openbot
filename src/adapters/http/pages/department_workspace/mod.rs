//! The Departments workspace (ui-department 02): the organization map and the directory, with the
//! shared summary strip and inspector. Every value here comes from the application read
//! (`application::department_workspace`); these functions only lay it out and escape it.
use super::{
    AvatarSize, BUTTON_ICON, Icon, avatar_bubble, escape_html_attr as attr,
    escape_html_text as text, icon,
};
use crate::{
    application::department_workspace::*,
    entities::{
        company::CompanyAccess,
        department::{Department, DepartmentIcon, DepartmentId, DepartmentPrincipal},
        participant::PrincipalKind,
    },
};
use uuid::Uuid;

mod building;
mod detail;
mod directory;
mod inspector;
mod map;
pub use detail::{DetailView, department_detail};

pub const DEPARTMENT_WORKSPACE_SCRIPT: &str = include_str!("workspace.js");

/// Everything one workspace render reads.
pub struct WorkspaceView<'a> {
    pub scope: &'a WorkspaceScope,
    pub listing: &'a WorkspaceListing,
    /// The selected department's inspector content; `None` with nothing to select.
    pub snapshot: Option<&'a DepartmentSnapshot>,
    /// The building summary and open floor projection when `view == Building`.
    pub building: Option<&'a BuildingProjection>,
    pub location: &'a Location,
    /// The companies the reader may switch to.
    pub companies: &'a [CompanyAccess],
    pub domain: &'a str,
}

impl WorkspaceView<'_> {
    fn company(&self) -> Uuid {
        self.location.company
    }

    fn selected(&self) -> Option<DepartmentId> {
        self.location.request.selected
    }

    fn root(&self) -> Option<&Department> {
        self.scope.root()
    }
}

/// The workspace's URL state. Every link and form is built from it, so a full URL always renders
/// the same page and htmx reads stay in step with the address bar.
#[derive(Clone)]
pub struct Location {
    pub company: Uuid,
    pub request: WorkspaceRequest,
}

impl Location {
    pub fn url(&self) -> String {
        let r = &self.request;
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("company_id", &self.company.to_string())
            .append_pair("view", r.view.as_str())
            .append_pair("window", r.window.as_str());
        if r.sort != DepartmentSort::Default {
            query.append_pair("sort", r.sort.as_str());
        }
        if r.tab != DepartmentTab::Work {
            query.append_pair("tab", r.tab.as_str());
        }
        if !r.q.is_empty() {
            query.append_pair("q", &r.q);
        }
        if let Some(id) = r.selected {
            query.append_pair("department_id", &id.to_string());
        }
        if let Some(id) = r.branch {
            query.append_pair("branch", &id.to_string());
        }
        if r.view == DepartmentView::Building
            && let Some(floor) = r.floor
        {
            query.append_pair("floor", &floor.to_string());
        }
        if let Some(cursor) = r.page.token() {
            query.append_pair("cursor", &cursor);
        }
        if r.page.limit() != default_limit(r.view) {
            query.append_pair("limit", &r.page.limit().to_string());
        }
        format!("/ui/departments?{}", query.finish())
    }

    /// The same view with `id` selected. Selection keeps the page, search and sort.
    pub fn selected(&self, id: DepartmentId) -> Self {
        let mut next = self.clone();
        next.request.selected = Some(id);
        next
    }

    /// The same view from its first page: search, sort, branch or view changes reset paging.
    pub fn first_page(&self) -> Self {
        let mut next = self.clone();
        next.request.page = PageInput::first(default_limit(next.request.view));
        next
    }

    /// A department's full page at `tab`, from its first page.
    pub fn detail(&self, id: DepartmentId, tab: DepartmentTab) -> String {
        let mut next = self.selected(id);
        next.request.tab = tab;
        next.request.filter = WorkFilter::Open;
        next.request.page = PageInput::default();
        next.detail_url(id)
    }

    /// This state as `id`'s full page: its tab, filter and page, plus the workspace view, sort,
    /// search and branch to go back to.
    pub fn detail_url(&self, id: DepartmentId) -> String {
        let r = &self.request;
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("company_id", &self.company.to_string())
            .append_pair("tab", r.tab.as_str())
            .append_pair("window", r.window.as_str());
        if r.view != DepartmentView::Map {
            query.append_pair("view", r.view.as_str());
        }
        if r.sort != DepartmentSort::Default {
            query.append_pair("sort", r.sort.as_str());
        }
        if !r.q.is_empty() {
            query.append_pair("q", &r.q);
        }
        if let Some(branch) = r.branch {
            query.append_pair("branch", &branch.to_string());
        }
        if r.view == DepartmentView::Building
            && let Some(floor) = r.floor
        {
            query.append_pair("floor", &floor.to_string());
        }
        if r.filter != WorkFilter::Open {
            query.append_pair("filter", r.filter.as_str());
        }
        if let Some(cursor) = r.page.token() {
            query.append_pair("cursor", &cursor);
        }
        if r.page.limit() != PageInput::DEFAULT_LIMIT {
            query.append_pair("limit", &r.page.limit().to_string());
        }
        format!("/ui/departments/{id}?{}", query.finish())
    }

    /// Back to the workspace at the view and filters the page came from, `id` selected.
    pub fn workspace_return(&self, id: DepartmentId) -> String {
        let mut next = self.selected(id);
        next.request.tab = DepartmentTab::Work;
        next.request.filter = WorkFilter::Open;
        next.first_page().url()
    }
}

/// How many rows a page of `view` shows when the URL does not say: the map's node cap, or the
/// directory's 50.
pub fn default_limit(view: DepartmentView) -> usize {
    match view {
        DepartmentView::Map | DepartmentView::Building => MAP_NODE_LIMIT,
        DepartmentView::Directory => PageInput::DEFAULT_LIMIT,
    }
}

/// A link that reads another workspace state into the page (htmx, history entry) and still
/// works as a plain link without script.
fn read_link(url: &str, label: &str, class: &str, current: bool) -> String {
    format!(
        r##"<a class="{class}" href="{url}" hx-get="{url}&amp;part=workspace" hx-target="#department-workspace" hx-swap="none" hx-sync="#department-workspace:replace" data-dw-url="{url}"{current}>{label}</a>"##,
        url = attr(url),
        current = if current {
            r#" aria-current="page""#
        } else {
            ""
        },
    )
}

/// The department's chosen picture; never inferred from its name.
fn glyph(choice: DepartmentIcon) -> String {
    let glyph = match choice {
        DepartmentIcon::Building => Icon::Organization,
        DepartmentIcon::Team => Icon::Team,
        DepartmentIcon::Chart => Icon::Graph,
        DepartmentIcon::Headset => Icon::Headset,
        DepartmentIcon::Coins => Icon::Coins,
        DepartmentIcon::Gear => Icon::Gear,
    };
    format!(
        r#"<span class="dw-glyph">{}</span>"#,
        icon(glyph, "h-6 w-6")
    )
}

fn kind_label(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Agent => "AI",
        _ => "Person",
    }
}

fn lead(principal: Option<&DepartmentPrincipal>) -> String {
    principal.map_or_else(
        || r#"<span class="dw-muted">No lead assigned</span>"#.to_string(),
        |lead| {
            format!(
                r#"<span class="dw-person">{}<span><strong>{}</strong><small>{} · Lead</small></span></span>"#,
                avatar_bubble(lead.avatar.as_ref(), &lead.name, AvatarSize::Row),
                text(&lead.name),
                kind_label(lead.kind),
            )
        },
    )
}

fn team(card: &DepartmentCard) -> String {
    format!(
        "{} · {}",
        counted(card.summary.agents, "AI agent", "AI agents"),
        counted(card.summary.people, "person", "people")
    )
}

fn counted(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// Shown instead of team work to someone who inspects none of the desks it is on.
fn restricted(company: Uuid) -> String {
    format!(
        r#"<p class="dw-restricted">Team work is shown to the people who manage a department, on the desks they can open. <a class="link" href="/ui/work?company_id={company}">Open My work</a></p>"#
    )
}

/// The settings menu of one department, holding only what the Administration table lets this
/// reader do (`DepartmentCapabilities`); with none of it there is no button.
fn settings(view: &WorkspaceView<'_>, department: &Department, place: &str) -> String {
    let capabilities = view.scope.capabilities();
    let company = view.company();
    let id = department.id;
    let base = format!("/ui/companies?company_id={company}&tab=departments&department_id={id}");
    let mut items: Vec<(String, &str)> = Vec::new();
    if capabilities.manages_placement(department) {
        items.push((format!("{base}#department-edit"), "Edit department"));
    }
    if capabilities.manages_members(department) {
        items.push((format!("{base}#department-members-card"), "Manage members"));
    }
    if capabilities.assigns_roles(department) {
        items.push((format!("{base}#department-lead"), "Manage roles"));
    }
    if !department.is_archived() && capabilities.manages(id) {
        items.push((format!("{base}#department-desks-card"), "Configure desks"));
    }
    if capabilities.manages_budgets(department) {
        items.push((format!("{base}#department-budgets"), "Spend caps"));
    }
    if department.is_root && view.scope.access().membership.is_owner() {
        items.push((
            format!("/ui/companies?company_id={company}"),
            "Company settings",
        ));
    }
    if items.is_empty() {
        return String::new();
    }
    let menu = format!("dw-menu-{place}-{id}");
    let links = items
        .into_iter()
        .map(|(href, label)| format!(r#"<a href="{}">{label}</a>"#, attr(&href)))
        .collect::<String>();
    format!(
        r#"<button type="button" class="btn btn-ghost btn-square btn-sm" id="{menu}-button" popovertarget="{menu}" aria-controls="{menu}" aria-expanded="false" aria-label="Settings for {name}">⋯</button><nav class="dw-menu" id="{menu}" popover data-dw-anchor="{menu}-button" aria-label="{name} settings">{links}</nav>"#,
        name = attr(&department.name),
    )
}

/// The four indicators. They overlap (a waiting run can own an attention item), so they are never
/// summed into one total.
/// How an indicator links to the list it counts: `(filter, class, content)` to the element.
type Destination<'a> = &'a dyn Fn(WorkFilter, &str, &str) -> String;

/// The completion window as the Done indicator and the Succeeded list name it.
fn period(window: CompletionWindow) -> &'static str {
    match window {
        CompletionWindow::Today => "today",
        CompletionWindow::Week => "in 7 days",
        CompletionWindow::Month => "in 30 days",
    }
}

/// The four indicators. A department's link to its Work tab's matching list; the company's,
/// which no single list holds, do not.
fn metrics(
    metrics: &WorkMetrics,
    window: CompletionWindow,
    label: &str,
    destination: Option<Destination<'_>>,
) -> String {
    let done = format!("Done {}", period(window));
    let values = [
        (
            metrics.running,
            "Running",
            "running",
            Icon::DotFill,
            WorkFilter::Running,
        ),
        (
            metrics.waiting,
            "Waiting",
            "waiting",
            Icon::Hourglass,
            WorkFilter::Waiting,
        ),
        (
            metrics.attention,
            "Need attention",
            "attention",
            Icon::Alert,
            WorkFilter::Attention,
        ),
        (
            metrics.done,
            done.as_str(),
            "done",
            Icon::Check,
            WorkFilter::Succeeded,
        ),
    ]
    .into_iter()
    .map(|(number, label, state, glyph, filter)| {
        let class = format!("dw-metric {state}");
        let content = format!(
            "{}<strong>{number}</strong><span>{label}</span>",
            icon(glyph, BUTTON_ICON)
        );
        match destination {
            Some(link) => link(filter, &class, &content),
            None => format!(r#"<div class="{class}">{content}</div>"#),
        }
    })
    .collect::<String>();
    format!(
        r#"<section class="dw-summary" aria-label="{label}" title="Attention items can overlap running and waiting work. These values are not a total.">{values}</section>"#,
        label = attr(label),
    )
}

fn mini_metrics(card: &DepartmentCard) -> String {
    match card.metrics {
        Some(metrics) => format!(
            r#"<div class="dw-mini-metrics"><span class="running">{} running</span><span class="waiting">{} waiting</span><span class="attention">{} attention</span></div>"#,
            metrics.running, metrics.waiting, metrics.attention
        ),
        None => r#"<span class="dw-muted">Restricted</span>"#.to_string(),
    }
}

/// The company summary: every inspectable desk, whatever is searched or selected.
fn summary(view: &WorkspaceView<'_>) -> String {
    let Some(total) = view.listing.total.as_ref() else {
        return restricted(view.company());
    };
    let caption = if view.listing.narrowed {
        "Work on desks you can inspect"
    } else {
        "Work on department desks"
    };
    format!(
        r#"<p class="dw-caption">{caption} · each department counts the desks it owns, not its sub-departments'</p>{}"#,
        metrics(total, view.location.request.window, caption, None)
    )
}

fn hidden(name: &str, value: &str) -> String {
    format!(
        r#"<input type="hidden" name="{name}" value="{}">"#,
        attr(value)
    )
}

/// The URL state a form carries besides its own fields.
fn context_fields(location: &Location, skip: &[&str]) -> String {
    let r = &location.request;
    let mut fields = vec![
        ("company_id", location.company.to_string()),
        ("view", r.view.as_str().to_string()),
        ("window", r.window.as_str().to_string()),
        ("sort", r.sort.as_str().to_string()),
        ("tab", r.tab.as_str().to_string()),
        ("q", r.q.clone()),
    ];
    if let Some(id) = r.selected {
        fields.push(("department_id", id.to_string()));
    }
    if let Some(id) = r.branch {
        fields.push(("branch", id.to_string()));
    }
    if r.view == DepartmentView::Building
        && let Some(floor) = r.floor
    {
        fields.push(("floor", floor.to_string()));
    }
    if r.filter != WorkFilter::Open {
        fields.push(("filter", r.filter.as_str().to_string()));
    }
    fields
        .into_iter()
        .filter(|(name, _)| !skip.contains(name))
        .map(|(name, value)| hidden(name, &value))
        .collect()
}

fn read_form(path: &str, fields: &str, controls: &str, class: &str) -> String {
    format!(
        r##"<form class="{class}" method="get" action="{path}" hx-get="{path}?part=workspace" hx-target="#department-workspace" hx-swap="none" hx-sync="#department-workspace:replace" data-dw-form>{fields}{controls}</form>"##
    )
}

fn window_control(location: &Location, path: &str) -> String {
    let options = [
        (CompletionWindow::Today, "Today (UTC)"),
        (CompletionWindow::Week, "Last 7 days"),
        (CompletionWindow::Month, "Last 30 days"),
    ]
    .into_iter()
    .map(|(window, label)| {
        format!(
            r#"<option value="{}"{}>{label}</option>"#,
            window.as_str(),
            if window == location.request.window {
                " selected"
            } else {
                ""
            }
        )
    })
    .collect::<String>();
    read_form(
        path,
        &context_fields(location, &["window"]),
        &format!(
            r#"<label class="sr-only" for="dw-window">Completion period</label><select class="select select-sm" id="dw-window" name="window" data-dw-submit-change>{options}</select><button class="btn btn-ghost btn-sm">Apply</button>"#
        ),
        "dw-window-form",
    )
}

fn company_switcher(view: &WorkspaceView<'_>) -> String {
    if view.companies.len() < 2 {
        return String::new();
    }
    let options = view
        .companies
        .iter()
        .map(|access| {
            format!(
                r#"<option value="{}"{}>{}</option>"#,
                access.company.id,
                if access.company.id == view.company() {
                    " selected"
                } else {
                    ""
                },
                text(&access.company.name)
            )
        })
        .collect::<String>();
    // A company change is a full navigation: department ids and cursors belong to the old one.
    format!(
        r#"<form method="get" action="/ui/departments"><label class="sr-only" for="dw-company">Show departments of</label><select class="select select-sm" id="dw-company" name="company_id">{options}</select><button class="btn btn-ghost btn-sm">Switch</button></form>"#
    )
}

fn view_tabs(view: &WorkspaceView<'_>) -> String {
    let r = &view.location.request;
    [
        (DepartmentView::Map, "Map"),
        (DepartmentView::Directory, "Directory"),
        (DepartmentView::Building, "Building"),
    ]
    .into_iter()
    .map(|(choice, label)| {
        let mut next = view.location.clone();
        next.request.view = choice;
        next.request.branch = None;
        next.request.sort = DepartmentSort::Default;
        if choice != DepartmentView::Building {
            next.request.floor = None;
            if next
                .request
                .selected
                .is_some_and(|id| view.scope.department(id).is_err())
            {
                next.request.selected = None;
            }
        }
        let next = next.first_page();
        read_link(&next.url(), label, "dw-tab", r.view == choice)
    })
    .collect()
}

/// Said when there are more departments than this page shows: never a silent cut.
fn more(view: &WorkspaceView<'_>) -> String {
    let Some(cursor) = view.listing.cards.next_cursor.as_deref() else {
        return String::new();
    };
    let mut next = view.location.clone();
    next.request.page = match PageInput::new(Some(cursor), view.location.request.page.limit()) {
        Ok(page) => page,
        Err(_) => return String::new(),
    };
    format!(
        r#"<p class="dw-pagination">{} of {} departments shown. {}</p>"#,
        view.listing.cards.items.len(),
        view.listing.matched,
        read_link(
            &next.url(),
            "More departments →",
            "btn btn-ghost btn-sm",
            false
        )
    )
}

/// The whole workspace region: header, summary, view tabs, the map or directory, and the
/// inspector. A `part=workspace` read returns just this, which the script morphs into place.
pub fn workspace(view: &WorkspaceView<'_>) -> String {
    let company = view.company();
    let url = view.location.url();
    let as_of = view.scope.as_of();
    let browse = match view.location.request.view {
        DepartmentView::Map => map::map(view),
        DepartmentView::Directory => directory::directory(view),
        DepartmentView::Building => building::building(view),
    };
    format!(
        r##"<main id="department-workspace" class="dw-workspace" tabindex="-1" data-company="{company}" data-dw-current="{url}" hx-sync="#department-workspace:replace"><header class="dw-heading"><div><p class="dw-eyebrow">Organization / {company_name}</p><h1>Departments</h1><p class="dw-muted">See who owns the work, and how it is going.</p></div><div class="dw-controls">{switcher}{window}<button type="button" class="btn btn-ghost btn-sm" data-dw-refresh hx-get="{url}&amp;part=workspace" hx-target="#department-workspace" hx-swap="none" hx-sync="#department-workspace:replace">Refresh</button></div></header><div class="dw-freshness" role="status" aria-live="polite"><span data-dw-status>Updated <time datetime="{timestamp}" title="{timestamp}">{clock}</time></span><button type="button" class="btn btn-ghost btn-xs" data-dw-retry hidden>Retry</button></div><div data-dw-key="summary">{summary}</div><nav class="dw-tabs" aria-label="Department views">{tabs}</nav><div class="dw-layout"><section class="dw-browse">{browse}</section>{inspector}</div></main>"##,
        company_name = text(&view.scope.access().company.name),
        url = attr(&url),
        switcher = company_switcher(view),
        window = window_control(view.location, "/ui/departments"),
        timestamp = attr(&as_of.to_rfc3339()),
        clock = as_of.format("%H:%M:%S UTC"),
        summary = summary(view),
        tabs = view_tabs(view),
        inspector = inspector::inspector(view),
    )
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
