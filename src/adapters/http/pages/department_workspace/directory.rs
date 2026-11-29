//! The directory: search, sort and a paged table of the visible departments.
use super::*;

pub(super) fn directory(view: &WorkspaceView<'_>) -> String {
    let r = &view.location.request;
    // Sorting by attention needs numbers; the read refuses it otherwise, so it is not offered.
    let sorts = [
        (DepartmentSort::Default, "Default (tree order)"),
        (DepartmentSort::Name, "Name"),
        (DepartmentSort::Attention, "Needs attention"),
    ]
    .into_iter()
    .filter(|(sort, _)| view.listing.total.is_some() || *sort != DepartmentSort::Attention)
    .map(|(sort, label)| {
        format!(
            r#"<option value="{}"{}>{label}</option>"#,
            sort.as_str(),
            if r.sort == sort { " selected" } else { "" }
        )
    })
    .collect::<String>();
    let clear = if r.q.is_empty() {
        String::new()
    } else {
        let mut clear = view.location.first_page();
        clear.request.q.clear();
        read_link(&clear.url(), "Clear", "btn btn-ghost btn-sm", false)
    };
    let search = read_form(
        "/ui/departments",
        &context_fields(view.location, &["q", "sort"]),
        &format!(
            r#"<label class="sr-only" for="dw-search">Find a department</label><input class="input" type="search" id="dw-search" name="q" maxlength="{max}" placeholder="Find a department…" value="{q}" data-dw-search><label class="sr-only" for="dw-sort">Sort departments</label><select class="select" id="dw-sort" name="sort" data-dw-submit-change>{sorts}</select><button class="btn btn-ghost">Search</button>{clear}"#,
            max = MAX_SEARCH_CHARS,
            q = attr(&r.q),
        ),
        "dw-search",
    );
    let rows = view
        .listing
        .cards
        .items
        .iter()
        .map(|card| row(view, card))
        .collect::<String>();
    let results = if !rows.is_empty() {
        format!(
            r#"<div class="dw-table-scroll"><table class="dw-directory"><thead><tr><th scope="col">Department</th><th scope="col">Lead</th><th scope="col">Team</th><th scope="col">Work</th><th scope="col"><span class="sr-only">Settings</span></th></tr></thead><tbody>{rows}</tbody></table></div>"#
        )
    } else if !r.q.is_empty() {
        r#"<p class="dw-empty" data-dw-key="no-results">No departments match this search.</p>"#
            .to_string()
    } else {
        r#"<p class="dw-empty" data-dw-key="no-departments">No departments on this page.</p>"#
            .to_string()
    };
    format!(
        r#"<section class="dw-panel dw-directory-panel" aria-label="Department directory">{search}{results}<footer class="dw-directory-footer"><span>{shown} of {matched} departments</span><span>Work counts each department's own desks.</span></footer>{more}</section>"#,
        shown = view.listing.cards.items.len(),
        matched = view.listing.matched,
        more = more(view),
    )
}

fn row(view: &WorkspaceView<'_>, card: &DepartmentCard) -> String {
    let id = card.department.id;
    let parent = if card.parent_unavailable {
        "Parent unavailable".to_string()
    } else {
        match card.department.parent_id {
            None => "Company".to_string(),
            Some(parent) => view.scope.department(parent).map_or_else(
                |_| "Parent unavailable".to_string(),
                |parent| parent.name.clone(),
            ),
        }
    };
    format!(
        r#"<tr data-dw-key="directory-{id}" class="dw-depth-{depth}{selected}"><th scope="row"><div class="dw-directory-name">{glyph}<div>{select}<small>{parent}</small>{goal}</div><a class="dw-small-link" href="{detail}">Open<span class="sr-only"> {name}</span></a></div></th><td>{lead}</td><td>{team}</td><td>{work}</td><td>{settings}</td></tr>"#,
        depth = card.depth.min(7),
        selected = if view.selected() == Some(id) {
            " selected"
        } else {
            ""
        },
        glyph = glyph(card.department.icon),
        select = read_link(
            &view.location.selected(id).url(),
            &text(&card.department.name),
            "dw-select",
            view.selected() == Some(id),
        ),
        parent = text(&parent),
        goal = map::goal_badge(&card.department),
        detail = attr(&view.location.detail(id, DepartmentTab::Overview)),
        name = text(&card.department.name),
        lead = lead(card.lead.as_ref()),
        team = team(card),
        work = mini_metrics(card),
        settings = settings(view, &card.department, "directory"),
    )
}
