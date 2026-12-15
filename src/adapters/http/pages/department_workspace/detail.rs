//! A department's full page (ui-department 03): a breadcrumb back to the workspace view it came
//! from, the department's own summary strip and five URL-backed tabs.
use super::*;
use crate::entities::attention::AttentionItem;

/// Everything one detail render reads.
pub struct DetailView<'a> {
    pub scope: &'a WorkspaceScope,
    pub detail: &'a DepartmentDetail,
    pub learning: Option<&'a crate::application::learning::DepartmentLearningOverview>,
    pub location: &'a Location,
    pub domain: &'a str,
}

impl DetailView<'_> {
    fn id(&self) -> DepartmentId {
        self.detail.card.department.id
    }

    fn company(&self) -> Uuid {
        self.location.company
    }

    fn tab(&self, tab: DepartmentTab) -> Location {
        let mut next = self.location.clone();
        next.request.tab = tab;
        next.request.filter = WorkFilter::Open;
        next.request.page = PageInput::default();
        next
    }

    fn link(&self, tab: DepartmentTab, label: &str) -> String {
        read_link(
            &self.tab(tab).detail_url(self.id()),
            label,
            "dw-small-link",
            false,
        )
    }

    /// The settings menu and summary reuse the workspace's renderers through this view.
    fn workspace<'b>(&'b self, listing: &'b WorkspaceListing) -> WorkspaceView<'b> {
        WorkspaceView {
            scope: self.scope,
            listing,
            snapshot: None,
            building: None,
            location: self.location,
            companies: &[],
            domain: self.domain,
        }
    }
}

pub fn department_detail(view: &DetailView<'_>) -> String {
    let card = &view.detail.card;
    let department = &card.department;
    let id = department.id;
    let url = view.location.detail_url(id);
    let path = format!("/ui/departments/{id}");
    let as_of = view.scope.as_of();
    let empty = WorkspaceListing {
        cards: WorkspacePage {
            items: Vec::new(),
            next_cursor: None,
        },
        matched: 0,
        total: None,
        narrowed: false,
        selected: None,
    };
    let work = |filter: WorkFilter, class: &str, content: &str| {
        let mut next = view.tab(DepartmentTab::Work);
        next.request.filter = filter;
        read_link(&next.detail_url(id), content, class, false)
    };
    let summary = match card.metrics {
        Some(values) => format!(
            r#"<p class="dw-caption">{name} · work on the desks it owns, not its sub-departments'</p>{}"#,
            metrics(
                &values,
                view.location.request.window,
                &format!("{} work", department.name),
                Some(&work),
            ),
            name = text(&department.name),
        ),
        None => restricted(view.company()),
    };
    let mut tab_items = vec![
        (DepartmentTab::Overview, "Overview"),
        (DepartmentTab::Work, "Work"),
        (DepartmentTab::Members, "Members"),
        (DepartmentTab::Desks, "Desks"),
        (DepartmentTab::Activity, "Activity"),
    ];
    if view.scope.capabilities().manages(id) {
        tab_items.push((DepartmentTab::Learning, "Learning"));
    }
    let tabs = tab_items
        .into_iter()
        .map(|(tab, label)| {
            read_link(
                &view.tab(tab).detail_url(id),
                label,
                "dw-tab",
                view.location.request.tab == tab,
            )
        })
        .collect::<String>();
    let content = match &view.detail.content {
        DetailContent::Overview(overview) => overview_tab(view, overview),
        DetailContent::Work(work) => work_tab(view, work),
        DetailContent::Members(page) => members_tab(view, page),
        DetailContent::Desks(page) => desks_tab(view, page),
        DetailContent::Activity(activity) => activity_tab(view, activity),
        DetailContent::Learning => match view.learning {
            Some(overview) => crate::adapters::http::pages::department_learning_section(
                view.company(),
                id,
                overview,
                None,
                None,
            ),
            None => String::new(),
        },
    };
    format!(
        r##"<main id="department-workspace" class="dw-workspace dw-detail" tabindex="-1" data-company="{company}" data-dw-current="{url}" hx-sync="#department-workspace:replace"><nav class="dw-breadcrumb" aria-label="Breadcrumb"><a href="{back}">← Departments</a><span aria-hidden="true">/</span><span>{name}</span></nav><header class="dw-heading"><div class="dw-detail-heading">{glyph}<div><h1 id="dw-detail-title" tabindex="-1" data-dw-focus-fallback>{name}</h1>{goal}<p>{description}</p><div class="dw-detail-identity">{lead}<span>{team} · {desks}</span></div></div></div><div class="dw-controls">{window}<button type="button" class="btn btn-ghost btn-sm" data-dw-refresh hx-get="{url}&amp;part=workspace" hx-target="#department-workspace" hx-swap="none" hx-sync="#department-workspace:replace">Refresh</button>{settings}</div></header><div class="dw-freshness" role="status" aria-live="polite"><span data-dw-status>Updated <time datetime="{timestamp}" title="{timestamp}">{clock}</time></span><button type="button" class="btn btn-ghost btn-xs" data-dw-retry hidden>Retry</button></div><div data-dw-key="summary">{summary}</div><nav class="dw-tabs" aria-label="Department tabs">{tabs}</nav><div class="dw-detail-content" data-dw-key="detail-{tab}">{content}</div></main>"##,
        company = view.company(),
        url = attr(&url),
        back = attr(&view.location.workspace_return(id)),
        name = text(&department.name),
        glyph = glyph(department.icon),
        goal = map::goal_badge(department),
        description = text(
            department
                .description
                .as_deref()
                .or(department.charter.as_deref())
                .unwrap_or("No description added.")
        ),
        lead = lead(card.lead.as_ref()),
        team = team(card),
        desks = counted(card.summary.desks, "desk", "desks"),
        window = window_control(view.location, &path),
        settings = settings(&view.workspace(&empty), department, "detail"),
        timestamp = attr(&as_of.to_rfc3339()),
        clock = as_of.format("%H:%M:%S UTC"),
        tab = view.location.request.tab.as_str(),
    )
}

fn panel(title: &str, content: &str, link: &str) -> String {
    format!(
        r#"<section class="dw-panel dw-detail-panel"><header><h2>{title}</h2>{link}</header>{content}</section>"#
    )
}

fn overview_tab(view: &DetailView<'_>, overview: &Overview) -> String {
    let card = &view.detail.card;
    let operational = match (&overview.attention, &overview.work) {
        (Some(attention), Some(work)) => {
            let count = card.metrics.map_or(0, |metrics| metrics.attention);
            let mut all = view.tab(DepartmentTab::Work);
            all.request.filter = WorkFilter::Attention;
            let more = if count as usize > attention.items.len() {
                read_link(
                    &all.detail_url(view.id()),
                    "View all attention →",
                    "dw-small-link",
                    false,
                )
            } else {
                String::new()
            };
            format!(
                "{}{}",
                panel(
                    &format!(r#"Needs attention <span class="badge badge-sm">{count}</span>"#),
                    &attention_list(&attention.items),
                    &more
                ),
                panel(
                    "Work in progress",
                    &work_list(view, work),
                    &view.link(DepartmentTab::Work, "View all work →")
                )
            )
        }
        _ => restricted(view.company()),
    };
    let side = format!(
        "{}{}{}",
        about(view, &overview.members),
        panel(
            "Department desks",
            &desk_list(view, &overview.desks.items),
            &view.link(DepartmentTab::Desks, "View all desks →")
        ),
        overview
            .spend
            .as_deref()
            .map_or(String::new(), |states| spend(view, states))
    );
    format!(
        r#"<div class="dw-overview"><div class="dw-overview-main">{operational}</div><div class="dw-overview-side">{side}</div></div>"#
    )
}

fn about(view: &DetailView<'_>, members: &WorkspacePage<MemberRow>) -> String {
    let card = &view.detail.card;
    let parent = match &view.detail.parent {
        ParentLabel::Root => "None: this is the root department".to_string(),
        ParentLabel::Visible(parent) => parent.name.clone(),
        ParentLabel::Unavailable => "Parent unavailable".to_string(),
    };
    let stack = members
        .items
        .iter()
        .map(|(principal, _)| {
            avatar_bubble(principal.avatar.as_ref(), &principal.name, AvatarSize::Row)
        })
        .collect::<String>();
    panel(
        "About",
        &format!(
            r#"<section class="dw-charter"><h3>Charter</h3><p>{charter}</p></section><dl class="dw-facts"><div><dt>Part of</dt><dd>{parent}</dd></div><div><dt>Lead</dt><dd>{lead}</dd></div><div><dt>Members</dt><dd>{team}</dd></div></dl><div class="dw-avatar-stack">{stack}</div>"#,
            charter = text(
                card.department
                    .charter
                    .as_deref()
                    .unwrap_or("No charter added.")
            ),
            parent = text(&parent),
            lead = lead(card.lead.as_ref()),
            team = team(card),
        ),
        &view.link(DepartmentTab::Members, "View members →"),
    )
}

fn attention_list(items: &[AttentionItem]) -> String {
    if items.is_empty() {
        return r#"<p class="dw-empty">Nothing needs attention.</p>"#.to_string();
    }
    let rows = items
        .iter()
        .map(|item| {
            // A destination only where the source's own checks put one; otherwise its next step.
            let action = item.href.as_deref().map_or_else(
                || {
                    format!(
                        "<small>{} · no page to open from here</small>",
                        text(&item.next_action)
                    )
                },
                |href| {
                    format!(
                        r#"<a class="btn btn-primary btn-sm" href="{}">Review<span class="sr-only"> {}</span></a>"#,
                        attr(href),
                        text(&item.title)
                    )
                },
            );
            format!(
                r#"<li data-dw-key="attention-{}-{}"><div><strong>{}</strong><small>{}</small><small>{}</small></div>{action}</li>"#,
                item.source_kind.as_str(),
                item.source_id,
                text(&item.title),
                text(&item.responsibility_label),
                super::super::format_date_time(item.created_at)
            )
        })
        .collect::<String>();
    format!(r#"<ul class="dw-attention-list">{rows}</ul>"#)
}

/// Who is on a run: the agents of its open steps, never assumed to be the lead.
pub(super) fn owner(agents: &[String]) -> String {
    match agents {
        [] => "Unassigned".to_string(),
        [agent] => format!("AI · {agent}"),
        _ => "Multiple agents".to_string(),
    }
}

fn work_list(view: &DetailView<'_>, rows: &[WorkRow]) -> String {
    if rows.is_empty() {
        return r#"<p class="dw-empty">No work in progress.</p>"#.to_string();
    }
    let administers = view.scope.access().membership.administers_company();
    let rows = rows
        .iter()
        .map(|row| work_row(view.company(), row, administers))
        .collect::<String>();
    format!(r#"<ul class="dw-work-list">{rows}</ul>"#)
}

fn work_row(company: Uuid, row: &WorkRow, administers: bool) -> String {
    let run = row.summary.run.as_uuid();
    let title = text(row.title.as_deref().unwrap_or("Deleted workflow"));
    let title = match administers {
        true => format!(
            r#"<a href="{}"><strong>{title}</strong></a>"#,
            attr(&super::super::run_href(company, run))
        ),
        false => format!("<strong>{title}</strong>"),
    };
    let state = &row.summary.state;
    format!(
        r#"<li data-dw-key="run-{run}"><div>{title}<small>{owner} · {desk}</small><small>Started {at}</small></div><span class="dw-status {state_class}">{state}</span></li>"#,
        owner = text(&owner(&row.agents)),
        desk = text(row.desk.as_deref().unwrap_or("Desk unavailable")),
        at = super::super::format_date_time(row.summary.created_at),
        state_class = attr(state),
        state = text(state),
    )
}

fn next_page(view: &DetailView<'_>, cursor: Option<&str>, label: &str) -> String {
    let Some(cursor) = cursor else {
        return String::new();
    };
    let mut next = view.location.clone();
    next.request.page = match PageInput::new(Some(cursor), view.location.request.page.limit()) {
        Ok(page) => page,
        Err(_) => return String::new(),
    };
    format!(
        r#"<p class="dw-pagination">{}</p>"#,
        read_link(
            &next.detail_url(view.id()),
            label,
            "btn btn-ghost btn-sm",
            false
        )
    )
}

fn work_tab(view: &DetailView<'_>, work: &WorkContent) -> String {
    let filters = [
        (WorkFilter::Open, "Open"),
        (WorkFilter::Running, "Running"),
        (WorkFilter::Waiting, "Waiting"),
        (WorkFilter::Queued, "Queued"),
        (
            WorkFilter::Succeeded,
            &*format!("Succeeded {}", period(view.location.request.window)),
        ),
        (WorkFilter::Failed, "Failed"),
        (WorkFilter::Cancelled, "Cancelled"),
        (WorkFilter::Attention, "Needs attention"),
    ]
    .into_iter()
    .map(|(filter, label)| {
        let mut next = view.tab(DepartmentTab::Work);
        next.request.filter = filter;
        read_link(
            &next.detail_url(view.id()),
            label,
            "dw-tab",
            view.location.request.filter == filter,
        )
    })
    .collect::<String>();
    let body = match work {
        WorkContent::Restricted => return restricted(view.company()),
        WorkContent::Attention(page) => format!(
            "{}{}",
            attention_list(&page.items),
            next_page(view, page.next_cursor.as_deref(), "More attention →")
        ),
        WorkContent::Runs(page) => format!(
            "{}{}",
            if page.items.is_empty() {
                r#"<p class="dw-empty">No runs in this view.</p>"#.to_string()
            } else {
                work_list(view, &page.items)
            },
            next_page(view, page.next_cursor.as_deref(), "More runs →")
        ),
    };
    format!(
        r#"<nav class="dw-tabs dw-work-filters" aria-label="Work filters">{filters}</nav><section class="dw-panel dw-detail-panel">{body}</section>"#
    )
}

fn members_tab(view: &DetailView<'_>, page: &WorkspacePage<MemberRow>) -> String {
    let capabilities = view.scope.capabilities();
    let department = &view.detail.card.department;
    let base = format!(
        "/ui/companies?company_id={}&tab=departments&department_id={}",
        view.company(),
        department.id
    );
    let mut actions = String::new();
    if capabilities.manages_members(department) {
        actions.push_str(&format!(
            r#"<a class="btn btn-ghost btn-sm" href="{}">Manage members</a>"#,
            attr(&format!("{base}#department-members-card"))
        ));
    }
    if capabilities.assigns_roles(department) {
        actions.push_str(&format!(
            r#"<a class="btn btn-ghost btn-sm" href="{}">Manage roles</a>"#,
            attr(&format!("{base}#department-lead"))
        ));
    }
    let rows = page
        .items
        .iter()
        .map(|(principal, lead)| {
            format!(
                r#"<li class="dw-person" data-dw-key="member-{}">{}<span><strong>{}</strong><small>{}{}</small></span></li>"#,
                principal.principal_id,
                avatar_bubble(principal.avatar.as_ref(), &principal.name, AvatarSize::Row),
                text(&principal.name),
                kind_label(principal.kind),
                if *lead { " · Lead" } else { "" }
            )
        })
        .collect::<String>();
    let list = if rows.is_empty() {
        r#"<p class="dw-empty">No members yet.</p>"#.to_string()
    } else {
        format!(r#"<ul class="dw-member-list">{rows}</ul>"#)
    };
    // The lead need not be a member; it is named here, not added to the roster or its count.
    let lead = format!(
        r#"<p class="dw-caption">Lead: {}</p>"#,
        lead(view.detail.card.lead.as_ref())
    );
    panel(
        &format!("Members · {}", team(&view.detail.card)),
        &format!(
            "{lead}{list}{}",
            next_page(view, page.next_cursor.as_deref(), "More members →")
        ),
        &actions,
    )
}

fn desk_list(view: &DetailView<'_>, desks: &[WorkspaceDesk]) -> String {
    if desks.is_empty() {
        return r#"<p class="dw-empty">This department owns no desks.</p>"#.to_string();
    }
    let company = &view.scope.access().company;
    let configure = view.scope.capabilities().manages(view.id());
    let rows = desks
        .iter()
        .map(|row| {
            let desk = &row.desk;
            let body = format!(
                "{}<span><strong>{}</strong><small>{}@{}.{}{}</small></span>",
                icon(Icon::Mail, BUTTON_ICON),
                text(&desk.name),
                text(&desk.slug),
                text(&company.slug),
                text(view.domain),
                if desk.own { " · Department desk" } else { "" }
            );
            let open = match row.readable {
                true => format!(
                    r#"<a href="/ui?company_id={}&amp;channel_id={}">{body}</a>"#,
                    company.id, desk.id
                ),
                false => format!("<span>{body}</span>"),
            };
            // A manager may configure a desk they cannot read; the channel page checks again.
            let settings = match configure {
                true => format!(
                    r#"<a class="dw-small-link" href="/ui/channels?company_id={}&amp;channel_id={}">Configure<span class="sr-only"> {}</span></a>"#,
                    company.id,
                    desk.id,
                    text(&desk.name)
                ),
                false => String::new(),
            };
            format!(r#"<li data-dw-key="desk-{}">{open}{settings}</li>"#, desk.id)
        })
        .collect::<String>();
    format!(r#"<ul class="dw-desk-list">{rows}</ul>"#)
}

fn desks_tab(view: &DetailView<'_>, page: &WorkspacePage<WorkspaceDesk>) -> String {
    panel(
        &format!("Desks · {}", view.detail.card.summary.desks),
        &format!(
            "{}{}",
            desk_list(view, &page.items),
            next_page(view, page.next_cursor.as_deref(), "More desks →")
        ),
        "",
    )
}

fn activity_tab(view: &DetailView<'_>, activity: &Activity) -> String {
    let events = match &activity.events {
        None => restricted(view.company()),
        Some(page) => {
            let administers = view.scope.access().membership.administers_company();
            let rows = page
                .items
                .iter()
                .map(|row| {
                    let event = &row.event;
                    let run = event.run.as_uuid();
                    let title = text(row.title.as_deref().unwrap_or("Deleted workflow"));
                    let title = match administers {
                        true => format!(
                            r#"<a href="{}">{title}</a>"#,
                            attr(&super::super::run_href(view.company(), run))
                        ),
                        false => title,
                    };
                    format!(
                        r#"<li data-dw-key="event-{run}-{}"><div><strong>{title}</strong><small>{} · {} · {}</small></div><small>{}</small></li>"#,
                        event.sequence,
                        text(&event.kind.replace('_', " ")),
                        text(row.desk.as_deref().unwrap_or("Desk unavailable")),
                        text(event.actor.as_deref().unwrap_or("System")),
                        super::super::format_date_time(event.at),
                    )
                })
                .collect::<String>();
            let list = if rows.is_empty() {
                r#"<p class="dw-empty">No workflow activity retained on these desks.</p>"#
                    .to_string()
            } else {
                format!(r#"<ul class="dw-attention-list">{rows}</ul>"#)
            };
            panel(
                "Workflow activity",
                &format!(
                    r#"<p class="dw-caption">Run events on the desks you can inspect. This is not a full audit of the department.</p>{list}{}"#,
                    next_page(view, page.next_cursor.as_deref(), "Older activity →")
                ),
                "",
            )
        }
    };
    let history = activity
        .history
        .as_deref()
        .map_or(String::new(), |entries| {
            let rows = entries
                .iter()
                .map(|entry| {
                    format!(
                        r#"<li><div><strong>{}</strong> {}{}</div><small>{}</small></li>"#,
                        text(entry.actor.as_deref().unwrap_or("System")),
                        entry.action.label(),
                        entry
                            .subject
                            .as_deref()
                            .map(|subject| format!(": {}", text(subject)))
                            .unwrap_or_default(),
                        super::super::format_date_time(entry.created_at),
                    )
                })
                .collect::<String>();
            let list = if rows.is_empty() {
                r#"<p class="dw-empty">No administration recorded yet.</p>"#.to_string()
            } else {
                format!(r#"<ul class="dw-attention-list">{rows}</ul>"#)
            };
            panel("Recent administration", &list, "")
        });
    format!(
        r#"<div class="dw-overview"><div class="dw-overview-main">{events}</div><div class="dw-overview-side">{history}</div></div>"#
    )
}

/// The department's spend against its caps, for its managers: counted over its subtree, in UTC
/// days and months, independent of the completion window.
fn spend(
    view: &DetailView<'_>,
    states: &[crate::application::ports::unit_resources::UnitBudgetState],
) -> String {
    let usd = crate::services::model_usage::usd;
    let rows = states
        .iter()
        .map(|state| {
            let remaining = state.cap_micros.map_or("—".to_string(), |cap| {
                usd((cap - state.spent_micros).max(0))
            });
            format!(
                r#"<tr><th scope="row">{}</th><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
                match state.period {
                    "day" => "Today (UTC)",
                    "month" => "This month (UTC)",
                    _ => "Goal total",
                },
                state.cap_micros.map_or("No cap".to_string(), usd),
                usd(state.spent_micros),
                remaining,
                match state.unpriced_tokens {
                    0 => String::new(),
                    tokens => format!("{tokens} unpriced tokens not counted"),
                },
            )
        })
        .collect::<String>();
    let caps_link = if view
        .scope
        .capabilities()
        .manages_budgets(&view.detail.card.department)
    {
        let caps = format!(
            "/ui/companies?company_id={}&tab=departments&department_id={}#department-budgets",
            view.company(),
            view.id()
        );
        format!(
            r#"<a class="dw-small-link" href="{}">Spend caps →</a>"#,
            attr(&caps)
        )
    } else {
        String::new()
    };
    panel(
        "Spend",
        &format!(
            r#"<p class="dw-caption">Counted for this department and everything below it (UTC day / month).</p><div class="dw-table-scroll"><table class="dw-directory"><thead><tr><th scope="col">Period</th><th scope="col">Cap</th><th scope="col">Spent</th><th scope="col">Remaining</th><th scope="col"><span class="sr-only">Notes</span></th></tr></thead><tbody>{rows}</tbody></table></div>"#
        ),
        &caps_link,
    )
}
