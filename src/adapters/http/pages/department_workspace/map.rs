//! The organization map: the root department on top, real parent edges below it, the selected
//! department's owned desks as chips, and a separate group for departments whose parent the
//! reader cannot see. Connectors are drawn by the script from `data-dw-node`/`data-dw-parent`.
use super::*;
use crate::entities::department::DepartmentKind;

pub(super) fn map(view: &WorkspaceView<'_>) -> String {
    let cards = &view.listing.cards.items;
    let loaded = |id: DepartmentId| cards.iter().any(|card| card.department.id == id);
    // A card starts a group when its parent is not on this page: the root, a department whose
    // parent the reader cannot see, or one whose parent is outside this page or branch.
    let (unavailable, tops): (Vec<&DepartmentCard>, Vec<&DepartmentCard>) = cards
        .iter()
        .filter(|card| {
            card.department
                .parent_id
                .is_none_or(|parent| !loaded(parent))
        })
        .partition(|card| card.parent_unavailable);
    let tree = tops
        .iter()
        .map(|card| match card.department.is_root {
            true => root_node(view, card),
            false => format!(
                r#"<ul class="dw-branches dw-detached">{}</ul>"#,
                branch(view, card)
            ),
        })
        .collect::<String>();
    let unavailable = if unavailable.is_empty() {
        String::new()
    } else {
        format!(
            r#"<section class="dw-unavailable" aria-label="Parent unavailable"><h3>Parent unavailable</h3><p class="dw-muted">You can see these departments but not the department above them.</p><ul class="dw-branches">{}</ul></section>"#,
            unavailable
                .iter()
                .map(|card| branch(view, card))
                .collect::<String>()
        )
    };
    let reveal = if view.selected().is_some_and(loaded) {
        ""
    } else {
        " disabled"
    };
    format!(
        r#"<section class="dw-panel dw-map" aria-label="Organization map"><p class="dw-map-legend">Lines show which department is part of which. Envelope chips are the desks a department owns.</p><div class="dw-map-scroll" tabindex="0" role="region" aria-label="Scrollable organization map"><div class="dw-map-stage"><div class="dw-tree"><svg class="dw-connectors" aria-hidden="true"></svg>{tree}{unavailable}</div></div></div><div class="dw-map-controls"><button class="btn btn-sm" type="button" data-dw-zoom="in" aria-label="Zoom in">+</button><button class="btn btn-sm" type="button" data-dw-zoom="out" aria-label="Zoom out">−</button><button class="btn btn-sm" type="button" data-dw-zoom="fit">Fit</button><output data-dw-zoom-label aria-label="Map zoom">100%</output><button class="btn btn-ghost btn-sm" type="button" data-dw-reveal{reveal}>Show selected</button>{focus}</div>{more}</section>"#,
        focus = branch_reset(view),
        more = more(view),
    )
}

/// The root department, drawn as the company's node, with its children below.
fn root_node(view: &WorkspaceView<'_>, card: &DepartmentCard) -> String {
    let id = card.department.id;
    let children = children(view, id);
    let has_children = view
        .scope
        .visible()
        .iter()
        .any(|department| department.parent_id == Some(id));
    let below = if !has_children {
        empty_tree(view)
    } else if children.is_empty() {
        // Its children are on a later page; `more` says so.
        String::new()
    } else {
        format!(r#"<ul class="dw-branches">{children}</ul>"#)
    };
    let totals = card.metrics.map_or(String::new(), |metrics| {
        format!(
            "<p>{} running · {} need attention</p>",
            metrics.running, metrics.attention
        )
    });
    format!(
        r#"<div class="dw-root" data-dw-key="node-{id}"><article class="dw-company-node{selected}" data-dw-node="{id}">{glyph}<div><h2>{select}</h2>{totals}<small>{team}</small></div>{settings}</article>{desks}{below}</div>"#,
        selected = selected_class(view, id),
        glyph = glyph(card.department.icon),
        select = select_link(view, card),
        team = team(card),
        settings = settings(view, &card.department, "map"),
        desks = owned_desks(view, id),
    )
}

/// What the map says under a root with no child departments: no fake department, and a way to
/// add one only for someone who may.
fn empty_tree(view: &WorkspaceView<'_>) -> String {
    let create = if view.scope.capabilities().manages_root(view.root()) {
        format!(
            r#"<a class="btn btn-primary btn-sm" href="/ui/companies?company_id={}&amp;tab=departments&amp;new=1">New department</a>"#,
            view.company()
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="dw-empty" data-dw-key="empty-tree"><p>No child departments yet.</p>{create}</div>"#
    )
}

fn children(view: &WorkspaceView<'_>, parent: DepartmentId) -> String {
    view.listing
        .cards
        .items
        .iter()
        .filter(|child| child.department.parent_id == Some(parent))
        .map(|child| branch(view, child))
        .collect()
}

fn branch(view: &WorkspaceView<'_>, card: &DepartmentCard) -> String {
    let id = card.department.id;
    let children = children(view, id);
    let nested = if children.is_empty() {
        String::new()
    } else {
        format!(
            r#"<details open data-dw-key="branch-{id}" class="dw-branch-toggle"><summary>Sub-departments <span class="sr-only">of {name}</span></summary><ul class="dw-branches">{children}</ul></details>"#,
            name = text(&card.department.name),
        )
    };
    let parent = match (card.parent_unavailable, card.department.parent_id) {
        (true, _) | (false, None) => String::new(),
        (false, Some(parent)) => format!(r#" data-dw-parent="{parent}""#),
    };
    let note = if card.parent_unavailable {
        r#"<p class="dw-muted">Parent unavailable</p>"#
    } else if card.department.parent_id.is_some_and(|parent| {
        !view
            .listing
            .cards
            .items
            .iter()
            .any(|c| c.department.id == parent)
    }) {
        r#"<p class="dw-muted">Parent outside this view</p>"#
    } else {
        ""
    };
    let work = match card.metrics {
        Some(_) => format!(
            r#"<a class="dw-work-link" href="{}">View work →</a>"#,
            attr(&view.location.detail(id, DepartmentTab::Work))
        ),
        None => String::new(),
    };
    let focus = if children.is_empty() {
        String::new()
    } else {
        let mut focused = view.location.first_page();
        focused.request.branch = Some(id);
        read_link(&focused.url(), "Focus branch", "dw-small-link", false)
    };
    format!(
        r#"<li data-dw-key="node-{id}"><article class="dw-department-card{selected}" data-dw-node="{id}"{parent}><div class="dw-card-top">{glyph}<h3>{select}</h3>{settings}</div>{goal}{note}<div data-dw-key="lead-{id}">{lead}</div>{metrics}<p class="dw-team">{team}</p><div class="dw-card-footer">{work}{focus}</div></article>{desks}{nested}</li>"#,
        selected = selected_class(view, id),
        glyph = glyph(card.department.icon),
        select = select_link(view, card),
        settings = settings(view, &card.department, "map"),
        goal = goal_badge(&card.department),
        lead = lead(card.lead.as_ref()),
        metrics = mini_metrics(card),
        team = team(card),
        desks = owned_desks(view, id),
    )
}

/// A goal's card counts the desks it owns, like any department's; runs done for the goal on
/// other desks count where they ran (`UI-DEP-WS2-B1-F8`).
pub(super) fn goal_badge(department: &Department) -> String {
    match department.kind {
        DepartmentKind::Goal => r#"<p class="dw-goal" title="Counts work on this goal's own desks. Work done for the goal on other departments' desks counts there."><span class="badge badge-ghost badge-sm">Goal</span></p>"#.to_string(),
        DepartmentKind::Standing => String::new(),
    }
}

fn selected_class(view: &WorkspaceView<'_>, id: DepartmentId) -> &'static str {
    if view.selected() == Some(id) {
        " selected"
    } else {
        ""
    }
}

/// Selecting reads the inspector; it never navigates to the full page.
fn select_link(view: &WorkspaceView<'_>, card: &DepartmentCard) -> String {
    let id = card.department.id;
    read_link(
        &view.location.selected(id).url(),
        &text(&card.department.name),
        "dw-select",
        view.selected() == Some(id),
    )
}

/// The selected department's owned desks, as chips beside its card. Only desks the reader may
/// open are links.
fn owned_desks(view: &WorkspaceView<'_>, id: DepartmentId) -> String {
    let Some(snapshot) = view
        .snapshot
        .filter(|snapshot| snapshot.card.department.id == id)
    else {
        return String::new();
    };
    if snapshot.desks.items.is_empty() {
        return String::new();
    }
    let chips = snapshot
        .desks
        .items
        .iter()
        .map(|row| {
            let label = format!("{} {}", icon(Icon::Mail, BUTTON_ICON), text(&row.desk.name));
            match row.readable {
                true => format!(
                    r#"<a class="dw-desk-chip" data-dw-key="desk-{desk}" href="/ui?company_id={company}&amp;channel_id={desk}">{label}</a>"#,
                    desk = row.desk.id,
                    company = view.company(),
                ),
                false => format!(
                    r#"<span class="dw-desk-chip" data-dw-key="desk-{}">{label}</span>"#,
                    row.desk.id
                ),
            }
        })
        .collect::<String>();
    let all = if snapshot.desks.next_cursor.is_some() {
        format!(
            r#"<a data-dw-key="all-desks-{id}" href="{}">View all desks →</a>"#,
            attr(&view.location.detail(id, DepartmentTab::Desks))
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="dw-owned-desks" data-dw-key="owned-desks-{id}"><small>Owned desks</small>{chips}{all}</div>"#
    )
}

fn branch_reset(view: &WorkspaceView<'_>) -> String {
    if view.location.request.branch.is_none() {
        return String::new();
    }
    let mut whole = view.location.first_page();
    whole.request.branch = None;
    read_link(
        &whole.url(),
        "Show whole map",
        "btn btn-ghost btn-sm",
        false,
    )
}
