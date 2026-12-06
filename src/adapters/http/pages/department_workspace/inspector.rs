//! The inspector both views share: the selected department's header, charter, lead, team, a
//! Work/Members/Desks preview and its own indicators.
use super::*;
use crate::entities::attention::AttentionItem;

/// Work shows at most this many current items: attention first, then open runs.
const WORK_ITEMS: usize = 3;

pub(super) fn inspector(view: &WorkspaceView<'_>) -> String {
    let Some(snapshot) = view.snapshot else {
        return String::new();
    };
    let card = &snapshot.card;
    let department = &card.department;
    let id = department.id;
    let tabs = [
        (DepartmentTab::Work, "Work"),
        (DepartmentTab::Members, "Members"),
        (DepartmentTab::Desks, "Desks"),
    ]
    .into_iter()
    .map(|(tab, label)| {
        let mut next = view.location.clone();
        next.request.tab = tab;
        read_link(
            &next.url(),
            label,
            "dw-tab",
            view.location.request.tab == tab,
        )
    })
    .collect::<String>();
    let content = match view.location.request.tab {
        DepartmentTab::Members => members(view, snapshot),
        DepartmentTab::Desks => desks(view, snapshot),
        _ => work(view, snapshot),
    };
    let outside = if view.location.request.view == DepartmentView::Building
        || department.is_archived()
        || view
            .listing
            .cards
            .items
            .iter()
            .any(|card| card.department.id == id)
    {
        String::new()
    } else {
        let mut clear = view.location.first_page();
        clear.request.q.clear();
        clear.request.branch = None;
        format!(
            r#"<p class="dw-notice">Selected department is outside this filter. {}</p>"#,
            read_link(&clear.url(), "Clear filter", "link", false)
        )
    };
    let work = |filter: WorkFilter, class: &str, content: &str| {
        let mut next = view.location.selected(id);
        next.request.tab = DepartmentTab::Work;
        next.request.filter = filter;
        next.request.page = PageInput::default();
        format!(
            r#"<a class="{class}" href="{}">{content}</a>"#,
            attr(&next.detail_url(id))
        )
    };
    let own_metrics = card.metrics.map_or(String::new(), |values| {
        metrics(
            &values,
            view.location.request.window,
            &format!("{} work", department.name),
            Some(&work),
        )
    });
    let open_link = if department.is_archived() {
        String::new()
    } else {
        format!(
            r#"<a class="btn btn-primary dw-open" href="{}">Open {}</a>"#,
            attr(&view.location.detail(id, DepartmentTab::Overview)),
            text(&department.name),
        )
    };
    format!(
        r#"<aside class="dw-panel dw-inspector" aria-label="Selected department" data-dw-key="inspector"><div class="dw-inspector-heading">{glyph}<div><h2 id="dw-selection-title" tabindex="-1" data-dw-focus-fallback>{name}</h2><small>{kind}</small></div>{settings}</div>{goal}{outside}<section class="dw-charter"><h3>Charter</h3><p>{charter}</p></section><dl class="dw-facts"><div><dt>Lead</dt><dd>{lead}</dd></div><div><dt>Members</dt><dd>{team}</dd></div></dl><nav class="dw-tabs" aria-label="Inspector tabs">{tabs}</nav><div class="dw-inspector-content">{content}</div>{own_metrics}{open_link}</aside>"#,
        glyph = glyph(department.icon),
        name = text(&department.name),
        kind = if department.is_archived() {
            "Archived department"
        } else if department.is_root {
            "Company department"
        } else {
            "Department"
        },
        settings = settings(view, department, "inspector"),
        goal = map::goal_badge(department),
        charter = text(department.charter.as_deref().unwrap_or("No charter added.")),
        lead = lead(card.lead.as_ref()),
        team = team(card),
    )
}

/// Up to three current items. Someone who inspects none of the department's desks sees the
/// restricted state, never an empty list or a dead Review link.
fn work(view: &WorkspaceView<'_>, snapshot: &DepartmentSnapshot) -> String {
    if snapshot.card.department.is_archived() {
        return r#"<p class="dw-muted">This department is archived and admits no new work.</p>"#
            .to_string();
    }
    let (Some(attention), Some(runs)) = (snapshot.attention.as_ref(), snapshot.work.as_ref())
    else {
        return restricted(view.company());
    };
    let administers = view.scope.access().membership.administers_company();
    let rows = attention
        .items
        .iter()
        .map(attention_row)
        .chain(runs.iter().map(|row| {
            run_row(
                view.company(),
                row.summary.run.as_uuid(),
                row.title.as_deref(),
                &row.summary.state,
                row.summary.created_at,
                administers,
            )
        }))
        .take(WORK_ITEMS)
        .collect::<String>();
    let list = if rows.is_empty() {
        r#"<p class="dw-empty">No current work.</p>"#.to_string()
    } else {
        format!(r#"<ul class="dw-work-list">{rows}</ul>"#)
    };
    format!(
        r#"{list}<a class="dw-small-link" href="{}">View work →</a>"#,
        attr(
            &view
                .location
                .detail(snapshot.card.department.id, DepartmentTab::Work)
        )
    )
}

fn attention_row(item: &AttentionItem) -> String {
    let action = item.href.as_deref().map_or_else(
        || format!("<small>{}</small>", text(&item.next_action)),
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
}

/// An open run, named by its workflow. Run pages are company administration, so only an
/// administrator gets a link (decision B2-b).
pub(super) fn run_row(
    company: Uuid,
    run: Uuid,
    title: Option<&str>,
    state: &str,
    started: chrono::DateTime<chrono::Utc>,
    administers: bool,
) -> String {
    let title = text(title.unwrap_or("Deleted workflow"));
    let title = match administers {
        true => format!(
            r#"<a href="{}"><strong>{title}</strong></a>"#,
            attr(&super::super::run_href(company, run))
        ),
        false => format!("<strong>{title}</strong>"),
    };
    format!(
        r#"<li data-dw-key="run-{run}"><div>{title}<small>Started {}</small></div><span class="dw-status {}">{}</span></li>"#,
        super::super::format_date_time(started),
        attr(state),
        text(state)
    )
}

fn members(view: &WorkspaceView<'_>, snapshot: &DepartmentSnapshot) -> String {
    let rows = snapshot
        .members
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
        "<p>No members yet.</p>".to_string()
    } else {
        format!(r#"<ul class="dw-member-list">{rows}</ul>"#)
    };
    if snapshot.card.department.is_archived() {
        return list;
    }
    format!(
        r#"{list}<a class="dw-small-link" href="{}">View all members →</a>"#,
        attr(
            &view
                .location
                .detail(snapshot.card.department.id, DepartmentTab::Members)
        )
    )
}

fn desks(view: &WorkspaceView<'_>, snapshot: &DepartmentSnapshot) -> String {
    let company = &view.scope.access().company;
    let rows = snapshot
        .desks
        .items
        .iter()
        .map(|row| {
            let body = format!(
                "{}<span><strong>{}</strong><small>{}@{}.{}</small></span>",
                icon(Icon::Mail, BUTTON_ICON),
                text(&row.desk.name),
                text(&row.desk.slug),
                text(&company.slug),
                text(view.domain),
            );
            match row.readable {
                true => format!(
                    r#"<li data-dw-key="desk-{desk}"><a href="/ui?company_id={company}&amp;channel_id={desk}">{body}</a></li>"#,
                    desk = row.desk.id,
                    company = company.id,
                ),
                false => format!(r#"<li data-dw-key="desk-{}">{body}</li>"#, row.desk.id),
            }
        })
        .collect::<String>();
    let list = if rows.is_empty() {
        "<p>This department owns no desks.</p>".to_string()
    } else {
        format!(r#"<ul class="dw-desk-list">{rows}</ul>"#)
    };
    if snapshot.card.department.is_archived() {
        return list;
    }
    format!(
        r#"{list}<a class="dw-small-link" href="{}">View all desks →</a>"#,
        attr(
            &view
                .location
                .detail(snapshot.card.department.id, DepartmentTab::Desks)
        )
    )
}
