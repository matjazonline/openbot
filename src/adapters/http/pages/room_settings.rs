//! `/ui/rooms` (09R-P05-D1 r4 D1.1–D1.2): the rooms list grouped by owning unit, the create form
//! and one room's settings. Rooms are configured here; their conversations stay in the mailbox.
use uuid::Uuid;

use super::{
    MailboxUser, UiSection, UiShell, escape_html_attr, escape_html_text, form_error_banner,
    ui_shell,
};
use crate::entities::channel::{Channel, RoomMember};
use crate::entities::company::Company;
use crate::entities::department::{Department, DepartmentId, DepartmentPrincipal, department_tree};
use crate::entities::participant::PrincipalKind;
use crate::entities::transport::PrincipalId;

/// One row of the rooms list.
pub struct RoomListRow<'a> {
    pub room: &'a Channel,
    pub managed: bool,
    pub readable: bool,
    pub members: usize,
}

pub struct RoomsPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub company: &'a Company,
    pub app_domain_name: &'a str,
    pub rows: &'a [RoomListRow<'a>],
    /// Every unit of the company, archived included, for the groups and the filter.
    pub departments: &'a [Department],
    /// The selected unit: rooms in its subtree.
    pub filter: Option<DepartmentId>,
    /// The viewer manages a unit and may create rooms.
    pub can_create: bool,
}

/// Whether `unit` is `root` or below it.
fn in_subtree(departments: &[Department], root: DepartmentId, unit: DepartmentId) -> bool {
    let mut current = Some(unit);
    let mut hops = 0;
    while let Some(id) = current {
        if id == root {
            return true;
        }
        hops += 1;
        if hops > departments.len() {
            return false;
        }
        current = departments
            .iter()
            .find(|department| department.id == id)
            .and_then(|department| department.parent_id);
    }
    false
}

pub fn rooms_page(page: &RoomsPage<'_>) -> String {
    let company_id = page.company.id;
    let rows: Vec<&RoomListRow<'_>> = page
        .rows
        .iter()
        .filter(|row| {
            page.filter
                .is_none_or(|root| in_subtree(page.departments, root, row.room.department_id))
        })
        .collect();
    let mut groups = String::new();
    let known: std::collections::HashSet<_> = page.departments.iter().map(|unit| unit.id).collect();
    for (_, unit) in department_tree(page.departments) {
        let owned: String = rows
            .iter()
            .filter(|row| row.room.department_id == unit.id)
            .map(|row| room_row(page, row))
            .collect();
        if !owned.is_empty() {
            groups.push_str(&format!(
                r#"<section class="space-y-1"><h3 class="text-xs font-semibold uppercase opacity-60">{label}</h3><ul class="menu w-full p-0">{owned}</ul></section>"#,
                label = escape_html_text(&unit.label()),
            ));
        }
    }
    let rest: String = rows
        .iter()
        .filter(|row| !known.contains(&row.room.department_id))
        .map(|row| room_row(page, row))
        .collect();
    if !rest.is_empty() {
        groups.push_str(&format!(
            r#"<section class="space-y-1"><h3 class="text-xs font-semibold uppercase opacity-60">Other rooms</h3><ul class="menu w-full p-0">{rest}</ul></section>"#
        ));
    }
    if groups.is_empty() {
        groups = r#"<p class="py-6 text-center text-sm opacity-60">No rooms yet.</p>"#.into();
    }
    let new_room = if page.can_create {
        format!(
            r#"<a class="btn btn-primary btn-sm" href="/ui/rooms/new?company_id={company_id}">New Room</a>"#
        )
    } else {
        String::new()
    };
    let content = format!(
        r#"<main class="flex min-w-0 flex-1 flex-col gap-4 overflow-y-auto p-4 sm:p-6" data-kind="room" data-room-list>
            <div class="flex flex-wrap items-center justify-between gap-2">
                <div><h2 class="text-lg font-bold">Rooms</h2>
                <p class="text-xs opacity-70">Shared conversations between people and agents, grouped by the department that owns them.</p></div>
                {new_room}
            </div>
            <form method="get" action="/ui/rooms" class="join">
                <input type="hidden" name="company_id" value="{company_id}">
                {filter}
                <button type="submit" class="btn btn-sm join-item">Filter</button>
            </form>
            <div class="space-y-4">{groups}</div>
        </main>"#,
        filter = unit_filter(page.departments, page.filter),
    );
    ui_shell(&UiShell {
        title: "Rooms",
        user: page.user,
        company: Some(page.company),
        section: UiSection::Rooms,
        content: &content,
    })
}

/// "All departments" and every unit in tree order, goal units included: a unit selects the rooms
/// of its subtree.
fn unit_filter(departments: &[Department], selected: Option<DepartmentId>) -> String {
    let options: String = department_tree(departments)
        .into_iter()
        .map(|(depth, unit)| {
            format!(
                r#"<option value="{id}"{selected}>{indent}{name}</option>"#,
                id = unit.id,
                selected = if selected == Some(unit.id) {
                    " selected"
                } else {
                    ""
                },
                indent = "&nbsp;&nbsp;".repeat(depth),
                name = escape_html_text(&unit.label()),
            )
        })
        .collect();
    format!(
        r#"<select class="select select-sm join-item" name="department_id" aria-label="Department"><option value="">All departments</option>{options}</select>"#
    )
}

fn room_row(page: &RoomsPage<'_>, row: &RoomListRow<'_>) -> String {
    let room = row.room;
    let address = room.inbound_address(&page.company.slug, page.app_domain_name);
    let archived = if room.unit_archived {
        r#"<span class="badge badge-ghost badge-sm">Archived</span>"#
    } else {
        ""
    };
    let open = if row.readable {
        format!(
            r#"<a class="link text-sm" href="/ui?company_id={company}&amp;channel_id={id}">Open</a>"#,
            company = page.company.id,
            id = room.id,
        )
    } else {
        // A managed room the viewer may not read: configuration only, no conversation.
        r#"<span class="badge badge-ghost badge-sm" data-config-only>Configuration only</span>"#
            .into()
    };
    let settings = if row.managed {
        format!(
            r#"<a class="link text-sm" href="/ui/rooms/{id}?company_id={company}">Settings</a>"#,
            company = page.company.id,
            id = room.id,
        )
    } else {
        String::new()
    };
    format!(
        r#"<li data-kind="room" data-room="{id}"><div class="flex flex-wrap items-center gap-2">
            <span class="font-semibold">{name}</span>{archived}
            <span class="font-mono text-[11px] opacity-60">{address}</span>
            <span class="text-xs opacity-60">{members} members</span>
            {open}{settings}
        </div></li>"#,
        id = room.id,
        name = escape_html_text(&room.name),
        address = escape_html_text(&address),
        members = row.members,
    )
}

/// What the create form was filled with, kept across a refusal.
#[derive(Debug, Clone, Default)]
pub struct RoomDraft {
    pub name: String,
    pub slug: String,
    pub department_id: Option<DepartmentId>,
    pub members: Vec<PrincipalId>,
}

pub struct RoomCreatePage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub company: &'a Company,
    pub app_domain_name: &'a str,
    /// The live units the viewer manages.
    pub units: &'a [Department],
    pub choices: &'a [DepartmentPrincipal],
    pub choices_cut: bool,
    pub draft: &'a RoomDraft,
    pub error: Option<&'a str>,
}

pub fn room_create_page(page: &RoomCreatePage<'_>) -> String {
    let units: String = department_tree(page.units)
        .into_iter()
        .map(|(depth, unit)| {
            format!(
                r#"<option value="{id}"{selected}>{indent}{name}</option>"#,
                id = unit.id,
                selected = if page.draft.department_id == Some(unit.id) {
                    " selected"
                } else {
                    ""
                },
                indent = "&nbsp;&nbsp;".repeat(depth),
                name = escape_html_text(&unit.label()),
            )
        })
        .collect();
    let members: String = page
        .choices
        .iter()
        .map(|choice| {
            format!(
                r#"<label class="label cursor-pointer justify-start gap-2"><input type="checkbox" class="checkbox checkbox-sm" name="members" value="{id}"{checked}><span>{name}</span><span class="text-xs opacity-60">{kind} · {detail}</span></label>"#,
                id = choice.principal_id.as_uuid(),
                checked = if page.draft.members.contains(&choice.principal_id) {
                    " checked"
                } else {
                    ""
                },
                name = escape_html_text(&choice.name),
                kind = kind_word(choice.kind),
                detail = escape_html_text(&choice.detail),
            )
        })
        .collect();
    let cut = if page.choices_cut {
        r#"<p class="text-xs opacity-60">Only the first 500 people and agents are listed; add others from the room's settings.</p>"#
    } else {
        ""
    };
    let content = format!(
        r#"<main class="flex min-w-0 flex-1 flex-col gap-4 overflow-y-auto p-4 sm:p-6" data-kind="room" data-room-create>
            <h2 class="text-lg font-bold">New Room</h2>
            {error}
            <form method="post" action="/ui/rooms?company_id={company}" data-submit="busy-once" class="max-w-2xl space-y-3">
                <label class="form-control block"><span class="label text-xs opacity-70">Name</span>
                    <input class="input w-full" name="name" required maxlength="200" value="{name}"></label>
                <label class="form-control block"><span class="label text-xs opacity-70">Address</span>
                    <input class="input w-full font-mono" name="slug" required maxlength="64" value="{slug}">
                    <span class="text-[11px] opacity-60">Posts reach the room at this name <span class="font-mono">@{company_slug}.{domain}</span>.</span></label>
                <label class="form-control block"><span class="label text-xs opacity-70">Owning department</span>
                    <select class="select w-full" name="department_id" required>{units}</select>
                    <span class="text-[11px] opacity-60">A room stays in the department it was created in.</span></label>
                <fieldset class="space-y-1"><legend class="label text-xs opacity-70">Members</legend>
                    <p class="text-xs opacity-70">Invited members see the room's existing history within their access level. The company owner keeps access.</p>
                    <div class="max-h-72 overflow-y-auto">{members}</div>{cut}</fieldset>
                <button type="submit" class="btn btn-primary btn-sm">Create room</button>
            </form>
        </main>"#,
        error = form_error_banner(page.error),
        company = page.company.id,
        name = escape_html_attr(&page.draft.name),
        slug = escape_html_attr(&page.draft.slug),
        company_slug = escape_html_text(&page.company.slug),
        domain = escape_html_text(page.app_domain_name),
    );
    ui_shell(&UiShell {
        title: "New Room",
        user: page.user,
        company: Some(page.company),
        section: UiSection::Rooms,
        content: &content,
    })
}

fn kind_word(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Person => "Person",
        PrincipalKind::Agent => "Agent",
        PrincipalKind::External => "External",
        PrincipalKind::System => "System",
        PrincipalKind::Standin => "Stand-in",
    }
}

/// A person the viewer may name as the room's automation actor.
pub struct ActorChoice {
    pub user_id: Uuid,
    pub label: String,
}

pub struct RoomSettingsPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub company: &'a Company,
    pub app_domain_name: &'a str,
    pub room: &'a Channel,
    pub unit: Option<&'a Department>,
    pub members: &'a [RoomMember],
    /// People and agents that may be added (not already members).
    pub candidates: &'a [DepartmentPrincipal],
    pub actor_choices: &'a [ActorChoice],
    pub readable: bool,
    pub error: Option<&'a str>,
}

pub fn room_settings_page(page: &RoomSettingsPage<'_>) -> String {
    let room = page.room;
    let company = page.company.id;
    let unit = page
        .unit
        .map_or_else(|| "Unknown department".to_owned(), Department::label);
    let archived = if room.unit_archived {
        r#"<span class="badge badge-warning badge-sm" data-room-archived>Archived with its department</span>"#
    } else {
        r#"<span class="badge badge-ghost badge-sm">Active</span>"#
    };
    let unit_field = format!(
        r#"<div class="text-sm" data-room-unit><span class="label text-xs opacity-70">Owning department</span><p class="font-semibold">{}</p><p class="text-[11px] opacity-60">A room stays in the department it was created in.</p></div>"#,
        escape_html_text(&unit)
    );
    let content = format!(
        r#"<main class="flex min-w-0 flex-1 flex-col gap-4 overflow-y-auto p-4 sm:p-6" data-kind="room" data-room-settings="{id}">
            <div class="flex flex-wrap items-center gap-2"><h2 class="text-lg font-bold">{name}</h2>{archived}{open}</div>
            {error}
            <section class="card card-border max-w-2xl"><div class="card-body gap-3">
                <h3 class="card-title text-base">Settings</h3>
                <form method="post" action="/ui/rooms/{id}/settings?company_id={company}" data-submit="busy-once" class="space-y-3">
                    <label class="form-control block"><span class="label text-xs opacity-70">Name</span>
                        <input class="input w-full" name="name" required maxlength="200" value="{name_attr}"></label>
                    <label class="form-control block"><span class="label text-xs opacity-70">Address</span>
                        <input class="input w-full font-mono" name="slug" required maxlength="64" value="{slug}"></label>
                    <label class="label cursor-pointer justify-start gap-2"><input type="checkbox" class="toggle toggle-sm" name="enabled" value="true"{enabled}><span>Accepting posts</span></label>
                    {unit_field}
                    <button type="submit" class="btn btn-primary btn-sm">Save settings</button>
                </form>
            </div></section>
            {roster}
            {actor}
            {danger}
        </main>"#,
        id = room.id,
        name = escape_html_text(&room.name),
        name_attr = escape_html_attr(&room.name),
        slug = escape_html_attr(&room.slug),
        enabled = if room.enabled { " checked" } else { "" },
        open = if page.readable {
            format!(
                r#"<a class="btn btn-ghost btn-sm" href="/ui?company_id={company}&amp;channel_id={}">Open conversation</a>"#,
                room.id
            )
        } else {
            String::new()
        },
        error = form_error_banner(page.error),
        roster = roster_card(page),
        actor = actor_card(page),
        danger = danger_card(page),
    );
    ui_shell(&UiShell {
        title: "Room settings",
        user: page.user,
        company: Some(page.company),
        section: UiSection::Rooms,
        content: &content,
    })
}

fn roster_card(page: &RoomSettingsPage<'_>) -> String {
    let room = page.room.id;
    let company = page.company.id;
    let rows: String = page
        .members
        .iter()
        .map(|member| {
            let readiness = match member.ready {
                Some(true) => r#"<span class="badge badge-success badge-sm" data-readiness="ready">Can answer in rooms</span>"#,
                Some(false) => r#"<span class="badge badge-warning badge-sm" data-readiness="unavailable">Cannot answer in rooms</span>"#,
                None => "",
            };
            format!(
                r#"<li class="flex flex-wrap items-center gap-2" data-member="{principal}"><span>{label}</span><span class="text-xs opacity-60">{kind}</span>{readiness}
                    <form method="post" action="/ui/rooms/{room}/members/remove?company_id={company}" data-submit="busy-once" class="ml-auto"><input type="hidden" name="principal_id" value="{principal}"><button type="submit" class="btn btn-ghost btn-xs">Remove</button></form></li>"#,
                principal = member.principal_id.as_uuid(),
                label = escape_html_text(&member.label),
                kind = kind_word(member.kind),
            )
        })
        .collect();
    let options: String = page
        .candidates
        .iter()
        .map(|choice| {
            format!(
                r#"<option value="{id}">{name} ({kind})</option>"#,
                id = choice.principal_id.as_uuid(),
                name = escape_html_text(&choice.name),
                kind = kind_word(choice.kind),
            )
        })
        .collect();
    let add = if options.is_empty() {
        String::new()
    } else {
        format!(
            r#"<form method="post" action="/ui/rooms/{room}/members?company_id={company}" data-submit="busy-once" class="join"><select class="select select-sm join-item" name="principal_id" aria-label="Add a member">{options}</select><button type="submit" class="btn btn-sm join-item">Add member</button></form>"#
        )
    };
    format!(
        r#"<section class="card card-border max-w-2xl" data-room-roster><div class="card-body gap-3">
            <h3 class="card-title text-base">Members</h3>
            <p class="text-xs opacity-70">Only members read and post in a room. Invited members see its existing history within their access level.</p>
            <ul class="space-y-2">{rows}</ul>{add}
        </div></section>"#
    )
}

fn actor_card(page: &RoomSettingsPage<'_>) -> String {
    let current: Vec<String> = page
        .members
        .iter()
        .filter_map(|member| member.actor_label.as_deref())
        .map(escape_html_text)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let current = if current.is_empty() {
        "No agent in this room can answer yet.".to_owned()
    } else {
        format!("Agents answer as {}.", current.join(", "))
    };
    let options: String = page
        .actor_choices
        .iter()
        .map(|choice| {
            format!(
                r#"<option value="{}">{}</option>"#,
                choice.user_id,
                escape_html_text(&choice.label)
            )
        })
        .collect();
    format!(
        r#"<section class="card card-border max-w-2xl" data-room-actor><div class="card-body gap-3">
            <h3 class="card-title text-base">Automation actor</h3>
            <p class="text-xs opacity-70">The person the room's agents act as when they answer. {current}</p>
            <form method="post" action="/ui/rooms/{room}/actor?company_id={company}" data-submit="busy-once" class="join"><select class="select select-sm join-item" name="run_as" aria-label="Automation actor">{options}</select><button type="submit" class="btn btn-sm join-item">Set actor</button></form>
        </div></section>"#,
        room = page.room.id,
        company = page.company.id,
    )
}

fn danger_card(page: &RoomSettingsPage<'_>) -> String {
    format!(
        r#"<section class="card card-border border-error/40 max-w-2xl" data-room-delete><div class="card-body gap-3">
            <h3 class="card-title text-base">Delete room</h3>
            <p class="text-xs opacity-70">A room can be deleted only before it has any threads, schedules or runs. A room in use ends with its department's archive instead.</p>
            <form method="post" action="/ui/rooms/{room}/delete?company_id={company}" data-submit="confirm-busy" data-confirm="{confirm}"><button type="submit" class="btn btn-error btn-outline btn-sm">Delete room</button></form>
        </div></section>"#,
        room = page.room.id,
        company = page.company.id,
        confirm = escape_html_attr(&format!("Delete the room {}?", page.room.name)),
    )
}
