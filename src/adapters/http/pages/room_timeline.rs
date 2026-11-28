//! A room thread's timeline parts (09R-P05-D1 r4 D1.3–D1.5, D1.8): the reply, addressees and
//! agent turns beside each message, the pause banner and the agent discussions panel. Each part
//! has one render function shared by the page and the live stream's out-of-band fragment.
use uuid::Uuid;

use super::{FragmentSwap, escape_html_attr, escape_html_text, format_date_time};
use crate::entities::channel::RoomDiscussion;
use crate::entities::message_view::ThreadMessageView;
use crate::entities::room_timeline::{
    AddressedVia, RoomEntryView, RoomThreadParts, RoomTurnState, RoomTurnView,
    discussion_reason_words,
};

/// The room facts under one bubble; empty for a message that is not in a room thread. The Reply
/// action is offered only on a message the viewer can read.
pub(crate) fn room_entry(message: &ThreadMessageView, reply_action: bool) -> String {
    let Some(entry) = message.room.as_ref() else {
        return String::new();
    };
    let id = message.canonical_id.as_uuid();
    let reply = entry.reply_to.as_ref().map_or_else(String::new, |target| {
        let author = escape_html_text(&target.author_label);
        if target.in_window {
            format!(
                r##"<p class="opacity-70" data-room-reply>Replying to <a class="link" href="#room-entry-{target}">{author}</a></p>"##,
                target = target.message_id,
            )
        } else {
            format!(
                r#"<p class="opacity-70" data-room-reply>Replying to {author} (an earlier message)</p>"#
            )
        }
    });
    let addressees = if entry.addressees.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = entry
            .addressees
            .iter()
            .map(|addressee| {
                let via = match addressee.via {
                    AddressedVia::Mention => "",
                    AddressedVia::Reply => " (reply)",
                };
                let removed = if addressee.removed {
                    " (no longer a member)"
                } else {
                    ""
                };
                format!(
                    r#"<span data-addressee="{principal}">{label}{via}{removed}</span>"#,
                    principal = addressee.principal_id.as_uuid(),
                    label = escape_html_text(&addressee.label),
                )
            })
            .collect();
        format!(
            r#"<p class="opacity-70" data-room-addressees>To: {}</p>"#,
            names.join(", ")
        )
    };
    let reply_button = if reply_action {
        format!(
            r#"<button type="button" class="btn btn-ghost btn-xs" data-action="room-reply" data-message-id="{id}" data-author="{author}">Reply</button>"#,
            author = escape_html_attr(message.author.display()),
        )
    } else {
        String::new()
    };
    format!(
        r#"<div id="room-entry-{id}" class="mt-1 space-y-1 text-xs" data-room-entry>{reply}{addressees}{turns}{reply_button}</div>"#,
        turns = room_turns_slot(id, entry, FragmentSwap::Inline),
    )
}

/// The turn chips of one message, independently replaceable by the live stream.
pub(crate) fn room_turns_slot(
    message_id: Uuid,
    entry: &RoomEntryView,
    swap: FragmentSwap,
) -> String {
    format!(
        r#"<div id="room-turns-{message_id}" class="flex flex-col gap-1" data-room-turns{oob}>{chips}</div>"#,
        oob = swap.oob_attribute(),
        chips = entry.turns.iter().map(room_turn_chip).collect::<String>(),
    )
}

fn room_turn_chip(turn: &RoomTurnView) -> String {
    let words = escape_html_text(&turn.text());
    let state = match turn.review {
        Some(decision) => format!(
            r#"<a class="badge badge-sm badge-accent" href="/ui/workflow-decisions/{decision}">{words}</a>"#
        ),
        None => format!(
            r#"<span class="badge badge-sm {style}">{words}</span>"#,
            style = turn_style(turn.state),
        ),
    };
    let history = if turn.history_omitted {
        r#"<span class="opacity-60" data-history-omitted>Earlier conversation history was left out to fit the agent's limit.</span>"#
    } else {
        ""
    };
    format!(
        r#"<span class="flex flex-wrap items-center gap-1" data-turn-state="{state_name}"><span class="font-semibold">{member}</span>{state}{history}</span>"#,
        state_name = state_name(turn.state),
        member = escape_html_text(&turn.member_label),
    )
}

fn turn_style(state: RoomTurnState) -> &'static str {
    match state {
        RoomTurnState::Queued => "badge-warning",
        RoomTurnState::Working | RoomTurnState::Replying => "badge-info animate-pulse",
        RoomTurnState::AwaitingReview => "badge-accent",
        RoomTurnState::WaitingForInput | RoomTurnState::Waiting => "badge-info badge-outline",
        RoomTurnState::NeedsAttention => "badge-error badge-outline",
        RoomTurnState::Failed => "badge-error",
        RoomTurnState::Cancelling | RoomTurnState::Cancelled => "badge-ghost",
        RoomTurnState::Replied => "badge-success",
        RoomTurnState::NoReply | RoomTurnState::Ended => "badge-ghost",
        RoomTurnState::Refused => "badge-warning badge-outline",
    }
}

/// A stable machine name for tests and styling.
fn state_name(state: RoomTurnState) -> &'static str {
    match state {
        RoomTurnState::Queued => "queued",
        RoomTurnState::Working => "working",
        RoomTurnState::AwaitingReview => "awaiting_review",
        RoomTurnState::WaitingForInput => "waiting_for_input",
        RoomTurnState::NeedsAttention => "needs_attention",
        RoomTurnState::Waiting => "waiting",
        RoomTurnState::Replying => "replying",
        RoomTurnState::Failed => "failed",
        RoomTurnState::Cancelling => "cancelling",
        RoomTurnState::Replied => "replied",
        RoomTurnState::NoReply => "no_reply",
        RoomTurnState::Ended => "ended",
        RoomTurnState::Refused => "refused",
        RoomTurnState::Cancelled => "cancelled",
    }
}

/// Where a room thread's pause control and banner render.
pub struct RoomPauseScope {
    pub company_id: Uuid,
    pub room_id: Uuid,
    pub thread_id: Uuid,
}

/// The pause banner: what pausing does, who paused, and the control (D1.8). `error` is a refusal
/// from the last pause or resume.
pub fn room_pause_banner(
    scope: &RoomPauseScope,
    parts: &RoomThreadParts,
    error: Option<&str>,
    swap: FragmentSwap,
) -> String {
    let state = &parts.state;
    let (text, action, label, busy) = if state.paused {
        let by = state
            .paused_by_label
            .as_deref()
            .map_or_else(String::new, |label| {
                format!(" by {}", escape_html_text(label))
            });
        let since = state
            .paused_at
            .map_or_else(String::new, |at| format!(" since {}", format_date_time(at)));
        (
            format!(
                "Agent work in this thread is paused{by}{since}. New agent requests are refused until someone resumes it; people can keep posting."
            ),
            "resume",
            "Resume agents",
            "Resuming…",
        )
    } else {
        (
            "Pausing stops the queued and running agent work in this thread; people can keep posting.".to_string(),
            "pause",
            "Pause agents",
            "Pausing…",
        )
    };
    let error = error.map_or_else(String::new, |message| {
        format!(
            r#"<p class="text-error" role="alert">{}</p>"#,
            escape_html_text(message)
        )
    });
    format!(
        r##"<div id="room-pause" class="flex flex-wrap items-center gap-2 border-t border-base-300 px-4 py-2 text-xs sm:px-6" data-paused="{paused}"{oob}>
            <p class="flex-1 opacity-70">{text}</p>{error}
            <form hx-post="/ui/rooms/{room}/threads/{thread}/{action}" hx-target="#room-pause" hx-swap="outerHTML">
                <input type="hidden" name="company_id" value="{company}">
                <button type="submit" class="btn btn-ghost btn-xs">
                    <span class="loading loading-spinner loading-xs hidden [.htmx-request_&]:inline-block"></span>
                    <span class="[.htmx-request_&]:hidden">{label}</span>
                    <span class="hidden [.htmx-request_&]:inline">{busy}</span>
                </button>
            </form>
        </div>"##,
        paused = state.paused,
        oob = swap.oob_attribute(),
        room = scope.room_id,
        thread = scope.thread_id,
        company = scope.company_id,
    )
}

/// The agent discussions panel (D1.3): open discussions first, the newest closed ones after.
pub fn room_discussions_panel(parts: &RoomThreadParts, swap: FragmentSwap) -> String {
    if parts.discussions.is_empty() {
        return format!(
            r#"<div id="room-discussions" data-room-discussions{oob}></div>"#,
            oob = swap.oob_attribute()
        );
    }
    let rows: String = parts.discussions.iter().map(discussion_row).collect();
    let more = if parts.discussions_truncated {
        r#"<li class="opacity-60">Showing the newest 20 discussions.</li>"#
    } else {
        ""
    };
    format!(
        r#"<details id="room-discussions" class="border-t border-base-300 px-4 py-2 text-xs sm:px-6" data-room-discussions{oob}>
            <summary class="cursor-pointer font-semibold">Agent discussions</summary>
            <p class="mt-1 opacity-60">Each human request starts a discussion its agent turns share: a deadline, a turn limit and a token allowance. A call needs its whole request plus room for its answer, so a discussion can stop with allowance left. The allowance shown is as of the last update.</p>
            <ul class="mt-1 space-y-1">{rows}{more}</ul>
        </details>"#,
        oob = swap.oob_attribute(),
    )
}

fn discussion_row(discussion: &RoomDiscussion) -> String {
    let state = match discussion.state.as_str() {
        "open" => "Open",
        "closed" => "Ended",
        "expired" => "Reached its deadline",
        "exhausted" => "Used its allowance",
        "cancelled" => "Cancelled",
        _ => "Ended",
    };
    let reason = discussion
        .stop_reason
        .as_deref()
        .map_or_else(String::new, |code| {
            format!(" — {}", escape_html_text(&discussion_reason_words(code)))
        });
    format!(
        r#"<li data-discussion="{id}" data-discussion-state="{raw}"><span class="font-semibold">{state}</span>{reason}. Deadline {deadline}; {used} turns used, {left} left; remaining allowance {allowance} tokens.</li>"#,
        id = discussion.id,
        raw = escape_html_attr(&discussion.state),
        deadline = format_date_time(discussion.deadline),
        used = discussion.turns_used,
        left = discussion.turns_left,
        allowance = discussion.allowance_left,
    )
}

/// The note under the strip when the thread has more messages with turns than the stream keeps
/// live (D1.5).
pub fn room_live_note(more: bool, swap: FragmentSwap) -> String {
    format!(
        r#"<p id="room-live-note" class="px-4 text-xs opacity-60 sm:px-6"{oob}>{text}</p>"#,
        oob = swap.oob_attribute(),
        text = if more {
            "Older agent turns update when you reload."
        } else {
            ""
        },
    )
}

/// One page of the composer's member directory (D1.7): `role="option"` items carrying the
/// member's principal and handle, and the cursor of the next page when there is one.
pub fn room_directory_fragment(
    room_id: Uuid,
    entries: &[crate::entities::room_timeline::RoomDirectoryEntry],
    next: Option<&str>,
) -> String {
    let options: String = entries
        .iter()
        .map(|entry| {
            let kind = match entry.kind {
                crate::entities::participant::PrincipalKind::Agent => "Agent",
                _ => "Person",
            };
            format!(
                r#"<li role="option" id="room-{room_id}-member-{principal}" class="flex cursor-pointer items-center gap-2 px-2 py-1" data-principal="{principal}" data-handle="{handle}" aria-selected="false"><span>{label}</span><span class="font-mono text-xs opacity-70">@{handle_text}</span><span class="text-[11px] opacity-60">{kind}</span></li>"#,
                principal = entry.principal_id.as_uuid(),
                handle = escape_html_attr(&entry.handle),
                handle_text = escape_html_text(&entry.handle),
                label = escape_html_text(&entry.label),
            )
        })
        .collect();
    let empty = if entries.is_empty() {
        r#"<li class="px-2 py-1 text-xs opacity-60" aria-disabled="true">No member matches.</li>"#
    } else {
        ""
    };
    format!(
        r#"<ul data-room-directory data-next="{next}">{options}{empty}</ul>"#,
        next = escape_html_attr(next.unwrap_or_default()),
    )
}
