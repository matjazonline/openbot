//! The Building view's 3D stage, lift, semantic list fallback, and JSON data block
//! (`plan/building-3d/01C`, `02B`, `02C`).
use super::*;
use crate::adapters::http::routes::building_assets::building_view_js_url;

/// Serialize `projection` as safe inline JSON inside `<script type="application/json">`.
/// Escapes `<`, `>` and `&` as Unicode escapes so no text value can close the script element
/// while keeping the document valid JSON with zero HTML markup.
pub(crate) fn encode_building_json(projection: &BuildingProjection) -> String {
    let raw = serde_json::to_string(projection).unwrap_or_else(|_| "{}".to_string());
    raw.replace('&', "\\u0026")
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
}

fn lift_nav(view: &WorkspaceView<'_>, projection: &BuildingProjection) -> String {
    let current_floor = projection.floor.index;
    let items: String = projection
        .building
        .floors
        .iter()
        .rev()
        .map(|entry| {
            let mut next = view.location.clone();
            next.request.view = DepartmentView::Building;
            next.request.floor = Some(entry.index);
            next.request.selected = None;
            let badge = match entry.kind {
                FloorKind::Lobby => "L".to_string(),
                FloorKind::Offices => format!("F{}", entry.index),
            };
            let working = entry.working_agents.map_or(String::new(), |count| {
                format!(
                    r#"<span class="dw-building-lift-work" data-dw-lift-work="{}">{count} working</span>"#,
                    entry.index
                )
            });
            let label = format!(
                r#"<span class="dw-building-lift-badge">{badge}</span><span class="dw-building-lift-name">{}</span>{working}"#,
                text(&entry.name)
            );
            let current = entry.index == current_floor;
            format!(
                r#"<li data-dw-lift-floor="{}">{}</li>"#,
                entry.index,
                read_link(&next.url(), &label, "dw-building-lift-link", current)
            )
        })
        .collect();
    format!(r#"<nav class="dw-building-lift" aria-label="Building floors"><ul>{items}</ul></nav>"#)
}

fn desk_work_badge(work: Option<&DeskWork>) -> String {
    let Some(work) = work else {
        return String::new();
    };
    if work.needs_attention > 0 {
        format!(
            r#"<span class="dw-building-work attention">{} attention</span>"#,
            work.needs_attention
        )
    } else if work.awaiting_review > 0 {
        format!(
            r#"<span class="dw-building-work review">{} review</span>"#,
            work.awaiting_review
        )
    } else if work.working > 0 || work.queued > 0 {
        format!(
            r#"<span class="dw-building-work working">{} active</span>"#,
            work.working + work.queued
        )
    } else {
        String::new()
    }
}

fn floor_list(view: &WorkspaceView<'_>, projection: &BuildingProjection) -> String {
    floor_list_with_location(view.location, projection)
}

#[cfg(test)]
pub(super) fn floor_list_for_tests(location: &Location, projection: &BuildingProjection) -> String {
    floor_list_with_location(location, projection)
}

fn render_seat_item(unit_id: DepartmentId, desk_id: Uuid, seat: &DeskSeat) -> String {
    let active_class = if seat.active == Some(true) {
        " active"
    } else {
        ""
    };
    let active_note = if seat.active == Some(true) {
        " · at work"
    } else {
        ""
    };
    format!(
        r#"<li><button type="button" class="dw-building-seat{active_class}" data-dw-building-seat="{agent}" data-dw-building-desk="{desk_id}" data-dw-building-dept="{unit_id}">{name}{active_note}</button></li>"#,
        agent = seat.agent_id,
        name = text(&seat.name),
    )
}

fn render_desk_item(company: Uuid, unit_id: DepartmentId, desk: &OfficeDesk) -> String {
    let desk_label = if desk.readable {
        format!(
            r#"<a class="dw-building-desk-link" href="/ui?company_id={company}&amp;channel_id={id}">{name}</a>"#,
            id = desk.id,
            name = text(&desk.name),
        )
    } else {
        format!(
            r#"<span class="dw-building-desk-plain" data-dw-unreadable-desk="{id}">{name}</span>"#,
            id = desk.id,
            name = text(&desk.name),
        )
    };
    let work = desk_work_badge(desk.work.as_ref());
    let seats_html: String = desk
        .seats
        .iter()
        .map(|seat| render_seat_item(unit_id, desk.id, seat))
        .collect();
    let extra_seats = if desk.extra_seats > 0 {
        format!(
            r#"<li class="dw-muted">+{}</li>"#,
            counted(desk.extra_seats, "more seat", "more seats")
        )
    } else {
        String::new()
    };
    let seat_list = if seats_html.is_empty() && extra_seats.is_empty() {
        String::new()
    } else {
        format!(r#"<ul class="dw-building-seats">{seats_html}{extra_seats}</ul>"#)
    };
    format!(
        r#"<li class="dw-building-desk" data-dw-building-desk-item="{id}"><div class="dw-building-desk-head">{desk_label}{work}</div>{seat_list}</li>"#,
        id = desk.id,
    )
}

fn render_office_card(location: &Location, floor_index: usize, unit: &OfficeProjection) -> String {
    let mut next = location.selected(unit.id);
    next.request.view = DepartmentView::Building;
    next.request.floor = Some(floor_index);
    let url = next.url();
    let select = format!(
        r##"<a class="dw-select" href="{url}" hx-get="{url}&amp;part=workspace" hx-target="#department-workspace" hx-swap="none" hx-sync="#department-workspace:replace" data-dw-url="{url}" data-dw-building-office-select="{id}">{name}</a>"##,
        url = attr(&url),
        id = unit.id,
        name = text(&unit.name),
    );
    let archived_badge = if unit.archived {
        r#" <span class="badge badge-ghost badge-xs">Archived</span>"#
    } else {
        ""
    };
    let desks_html: String = unit
        .desks
        .iter()
        .map(|desk| render_desk_item(location.company, unit.id, desk))
        .collect();
    let extra_desks = if unit.extra_desks > 0 && !unit.archived {
        format!(
            r#"<p class="dw-building-extra"><a class="dw-small-link" href="{}">+{} →</a></p>"#,
            attr(&location.detail(unit.id, DepartmentTab::Desks)),
            counted(unit.extra_desks, "more desk", "more desks"),
        )
    } else if unit.extra_desks > 0 {
        format!(
            r#"<p class="dw-building-extra dw-muted">+{}</p>"#,
            counted(unit.extra_desks, "more desk", "more desks"),
        )
    } else {
        String::new()
    };
    let desks_block = if desks_html.is_empty() {
        r#"<p class="dw-muted">No desks owned directly.</p>"#.to_string()
    } else {
        format!(r#"<ul class="dw-building-desks">{desks_html}</ul>"#)
    };
    let selected_cls = if location.request.selected == Some(unit.id) {
        " selected"
    } else {
        ""
    };
    let archived_cls = if unit.archived { " archived" } else { "" };
    format!(
        r#"<li class="dw-building-office{selected_cls}{archived_cls}" data-dw-building-office="{id}"><h3>{select}{archived_badge}</h3>{desks_block}{extra_desks}</li>"#,
        id = unit.id,
    )
}

fn floor_list_with_location(location: &Location, projection: &BuildingProjection) -> String {
    if projection.floor.units.is_empty() {
        return r#"<section class="dw-building-list" aria-label="Offices on this floor"><p class="dw-muted">No offices on this floor.</p></section>"#.to_string();
    }
    let cards: String = projection
        .floor
        .units
        .iter()
        .map(|unit| render_office_card(location, projection.floor.index, unit))
        .collect();
    format!(
        r#"<section class="dw-building-list" aria-label="Offices on this floor"><ul class="dw-building-offices">{cards}</ul></section>"#
    )
}

pub(super) fn building(view: &WorkspaceView<'_>) -> String {
    let Some(projection) = view.building else {
        return r#"<section class="dw-panel dw-building" aria-label="Building view"><p class="dw-muted">Building data is unavailable.</p></section>"#.to_string();
    };
    let json = encode_building_json(projection);
    let floor = &projection.floor;
    let floor_label = match floor.kind {
        FloorKind::Lobby => format!("Lobby — {}", text(&floor.name)),
        FloorKind::Offices => format!("Floor {} — {}", floor.index, text(&floor.name)),
    };
    let counts = format!(
        "{} · {} · {} · {}",
        counted(floor.offices, "office", "offices"),
        counted(floor.agents, "agent", "agents"),
        counted(floor.seats, "seat", "seats"),
        counted(floor.people, "person", "people"),
    );
    let selected_attr = view
        .selected()
        .map(|id| format!(r#" data-dw-selected="{id}""#))
        .unwrap_or_default();
    let lift = lift_nav(view, projection);
    let list = floor_list(view, projection);
    let events_url = format!(
        "/ui/departments/building/events?company_id={}&floor={}",
        view.location.company, floor.index
    );
    format!(
        r#"<section class="dw-panel dw-building" aria-label="Building view" data-dw-key="building" data-dw-building data-dw-floor="{floor_idx}" data-dw-building-module="{module}" data-dw-building-events="{events}"{selected_attr}><header class="dw-building-header"><div><h2>{floor_label}</h2><p class="dw-muted">{counts}</p></div><div class="dw-building-controls" aria-label="Building zoom controls"><button type="button" class="btn btn-sm" data-dw-building-zoom="in" aria-label="Zoom in">+</button><button type="button" class="btn btn-sm" data-dw-building-zoom="out" aria-label="Zoom out">−</button><button type="button" class="btn btn-sm" data-dw-building-zoom="fit">Fit</button><output data-dw-building-range aria-label="Camera range">Floor</output></div></header><p class="dw-building-legend dw-muted" aria-label="Building status legend">Lit screen: queued or working · Amber light &amp; papers: awaiting review · Red light: needs attention · Seat light: at work on this desk</p><p class="dw-notice dw-building-fallback" data-dw-building-fallback hidden>The 3D view is unavailable in this browser. Use the floor list below.</p><div class="dw-building-viewport"><div class="dw-building-stage" data-dw-building-stage data-dw-key="building-stage"></div>{lift}</div>{list}<script type="application/json" id="dw-building-data">{json}</script></section>"#,
        floor_idx = floor.index,
        module = attr(building_view_js_url()),
        events = attr(&events_url),
    )
}
