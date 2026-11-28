//! Target-preserving URLs and form fields shared by all mailbox surfaces.
use crate::entities::address::AddressTarget;

pub fn inbox_target_query(target: AddressTarget) -> String {
    match target {
        AddressTarget::Desk(id) => format!("channel_id={id}"),
        AddressTarget::Principal(id) => format!("principal_id={id}"),
    }
}

pub fn inbox_target_input(target: AddressTarget) -> String {
    let (name, id) = match target {
        AddressTarget::Desk(id) => ("channel_id", id),
        AddressTarget::Principal(id) => ("principal_id", id.as_uuid()),
    };
    format!(r#"<input type="hidden" name="{name}" value="{id}">"#)
}

use super::*;

pub(super) fn sidebar_items(page: &MailboxPage<'_>) -> String {
    let mut html = String::new();
    // Desks, Rooms, Direct (09R-P05-D1 D1.1): one inbox model, grouped by kind.
    for group in [
        SidebarGroup::Desks,
        SidebarGroup::Rooms,
        SidebarGroup::Direct,
    ] {
        html.push_str(&format!(
            r#"<li class="menu-title" data-sidebar-group="{key}">{title}</li>"#,
            key = group.key(),
            title = group.title(),
        ));
        let members: Vec<&ReadableInbox> = page
            .inboxes
            .iter()
            .filter(|inbox| group.holds(inbox))
            .collect();
        if members.is_empty() {
            html.push_str(group.empty());
        }
        for inbox in members {
            let address = inbox.slug().map(|slug| {
                crate::entities::address::address_for(
                    slug,
                    &page.company.slug,
                    page.app_domain_name,
                )
            });
            html.push_str(&channel_menu_item(
                page.company.id,
                inbox,
                address.as_ref(),
                page.selected_inbox
                    .is_some_and(|selected| selected.target() == inbox.target()),
            ));
        }
    }
    if page.direct_truncated {
        html.push_str(
            r#"<li class="px-2 text-xs opacity-60">Showing the first 200 direct inboxes.</li>"#,
        );
    }
    html
}

#[derive(Clone, Copy)]
enum SidebarGroup {
    Desks,
    Rooms,
    Direct,
}

impl SidebarGroup {
    fn holds(self, inbox: &ReadableInbox) -> bool {
        match self {
            Self::Desks => inbox.desk().is_some_and(|channel| !channel.is_room()),
            Self::Rooms => inbox.is_room(),
            Self::Direct => inbox.desk().is_none(),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Desks => "desks",
            Self::Rooms => "rooms",
            Self::Direct => "direct",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Desks => "Desks",
            Self::Rooms => "Rooms",
            Self::Direct => "Direct",
        }
    }

    fn empty(self) -> &'static str {
        match self {
            Self::Desks => r#"<li class="px-2 text-xs opacity-60">No desks yet.</li>"#,
            Self::Rooms => {
                r#"<li class="px-2 text-xs opacity-60">No rooms yet. Create one under Rooms.</li>"#
            }
            Self::Direct => "",
        }
    }
}

pub(super) fn new_message_button(pane: &MessagePane<'_>) -> String {
    if pane.inbox.slug().is_none() {
        return String::new();
    }
    format!(
        r##"<button type="button" class="btn btn-primary btn-sm" title="Send another message in this thread"
        hx-get="/ui/reply?company_id={company_id}&{target_query}&thread_id={thread_id}"
        hx-target="#detail-pane" hx-swap="outerHTML" hx-sync="#detail-pane:replace">{pencil} New Message</button>"##,
        company_id = pane.company_id,
        target_query = inbox_target_query(pane.inbox.target()),
        thread_id = pane.thread.id,
        pencil = icon(Icon::Pencil, BUTTON_ICON)
    )
}
