//! What a room thread's timeline shows beside each message (plan 09 p05, gate 09R-P05-D1 r4
//! D1.3–D1.4): the reply it answers, who it addressed, and the state of each agent turn it
//! started. Roster facts only: no message content, prompts, run internals or step output.
use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::department::RoleRefusalKind;
use super::participant::PrincipalKind;
use super::thread_activity::ThreadActivity;
use crate::entities::transport::PrincipalId;

/// How many messages with turns a room thread's live stream re-reads on a wake (D1.5); older
/// ones update on reload.
pub const ROOM_LIVE_MESSAGE_LIMIT: usize = 50;

/// How many discussions a room thread's panel shows (D1.3).
pub const ROOM_DISCUSSION_PANEL_LIMIT: usize = 20;

/// The room facts of one timeline message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomEntryView {
    pub reply_to: Option<RoomReplyRef>,
    pub addressees: Vec<RoomAddresseeView>,
    pub turns: Vec<RoomTurnView>,
}

impl RoomEntryView {
    /// The entry as a reader of the message sees it: a restricted message keeps its addressees
    /// and turn states, which every room reader may see, but never a review link (D1.3–D1.4).
    pub fn for_reader(mut self, message_readable: bool) -> Self {
        if !message_readable {
            for turn in &mut self.turns {
                turn.review = None;
            }
        }
        self
    }
}

/// The message a room message explicitly replies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomReplyRef {
    /// `messages.id` of the target.
    pub message_id: Uuid,
    pub author_label: String,
    /// Whether the target is inside the page's message window, so the reference can link to it.
    pub in_window: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressedVia {
    Mention,
    Reply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomAddresseeView {
    pub principal_id: PrincipalId,
    pub label: String,
    pub kind: PrincipalKind,
    pub via: AddressedVia,
    /// No longer on the room's roster.
    pub removed: bool,
}

/// One agent turn a message started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomTurnView {
    pub member_label: String,
    pub state: RoomTurnState,
    /// The stored reason code of a settled turn.
    pub reason: Option<String>,
    /// The open decision to link to: set only for a viewer listed as its reviewer, never on a
    /// restricted message.
    pub review: Option<Uuid>,
    /// Who the run is waiting on, for [`RoomTurnState::WaitingForInput`].
    pub respondent_label: Option<String>,
    /// The turn's run left some of the agent's earlier history out to fit its context.
    pub history_omitted: bool,
}

impl RoomTurnView {
    /// The chip's words.
    pub fn text(&self) -> String {
        match self.state {
            RoomTurnState::WaitingForInput => match self.respondent_label.as_deref() {
                Some(respondent) => format!("Waiting for an answer from {respondent}"),
                None => "Waiting for an answer".into(),
            },
            RoomTurnState::Ended
            | RoomTurnState::Refused
            | RoomTurnState::Failed
            | RoomTurnState::Cancelled
                if self.reason.is_some() =>
            {
                turn_reason_words(self.state, self.reason.as_deref().unwrap_or_default())
            }
            state => state.label().into(),
        }
    }
}

/// The product states of an agent turn (D1.4 mapping table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomTurnState {
    Queued,
    Working,
    AwaitingReview,
    WaitingForInput,
    NeedsAttention,
    Waiting,
    /// The run finished; the turn has not settled yet.
    Replying,
    Failed,
    Cancelling,
    Replied,
    NoReply,
    /// Completed with a reason other than a reply decision.
    Ended,
    Refused,
    Cancelled,
}

/// The stored facts a turn's state is read from.
#[derive(Debug, Clone, Copy)]
pub struct RoomTurnFacts<'a> {
    /// `room_turns.state`.
    pub turn_state: &'a str,
    /// `room_turns.reason`.
    pub reason: Option<&'a str>,
    /// `workflow_runs.state` of the turn's run.
    pub run_state: Option<&'a str>,
    /// `workflow_runs.waiting_reason`.
    pub waiting_reason: Option<&'a str>,
    /// The run's open wait is a channel question (`workflow_channel_questions`).
    pub question: bool,
}

impl RoomTurnState {
    /// The total mapping. For a queued or active turn the run part is
    /// [`ThreadActivity::from_run`], so a thread's strip and its chips cannot disagree; the room
    /// state refines it only where a stored fact says more (a channel question is a wait for
    /// input). `Err` for a combination the schema does not admit.
    pub fn from_facts(facts: RoomTurnFacts<'_>) -> Result<Self, &'static str> {
        Ok(match facts.turn_state {
            "queued" => Self::Queued,
            "active" => {
                let run = facts.run_state.ok_or("an active room turn has no run")?;
                match ThreadActivity::from_run(run, facts.waiting_reason) {
                    Some(ThreadActivity::Queued) => Self::Queued,
                    Some(ThreadActivity::Working) => Self::Working,
                    Some(ThreadActivity::AwaitingReview) => Self::AwaitingReview,
                    Some(ThreadActivity::NeedsAttention) => Self::NeedsAttention,
                    Some(ThreadActivity::Waiting)
                        if facts.waiting_reason == Some("event") && facts.question =>
                    {
                        Self::WaitingForInput
                    }
                    Some(ThreadActivity::Waiting) => Self::Waiting,
                    Some(ThreadActivity::Failed) => Self::Failed,
                    None => match run {
                        "succeeded" => Self::Replying,
                        "cancelled" => Self::Cancelling,
                        _ => return Err("an active room turn's run is in an unknown state"),
                    },
                }
            }
            "cancelling" => Self::Cancelling,
            "completed" => match facts.reason {
                Some("room.replied") => Self::Replied,
                Some("room.no_reply") => Self::NoReply,
                _ => Self::Ended,
            },
            "refused" => Self::Refused,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return Err("an unknown room turn state"),
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Working => "Agent working…",
            Self::AwaitingReview => "Awaiting review",
            Self::WaitingForInput => "Waiting for an answer",
            Self::NeedsAttention => "Needs attention",
            Self::Waiting => "Waiting",
            Self::Replying => "Replying…",
            Self::Failed => "Run failed",
            Self::Cancelling => "Stopping…",
            Self::Replied => "Replied",
            Self::NoReply => "No reply",
            Self::Ended => "Ended",
            Self::Refused => "Refused",
            Self::Cancelled => "Cancelled",
        }
    }
}

/// The words for a stored turn reason or discussion stop reason, for every code a reader can
/// meet (D1.4 reason table). `None` for a code with no row; callers fall back by state.
pub fn room_reason_text(code: &str) -> Option<&'static str> {
    if RoleRefusalKind::ALL.iter().any(|kind| kind.code() == code) {
        return Some("A role the agent's workflow needs could not be filled");
    }
    Some(match code {
        "room.replied" => "Replied",
        "room.no_reply" => "Chose not to reply",
        "room.publication_failed" => "The reply could not be posted",
        "room.no_decision" => "Ended without a reply decision",
        "room.run_failed" => "The agent's run failed",
        "room.run_cancelled" => "The agent's run was cancelled",
        "room.paused" => "Agent work in this thread was paused",
        "room.deadline" => "The discussion reached its deadline",
        "room.turn_limit" => "The discussion reached its turn limit",
        "room.token_limit" => "The discussion used its allowance",
        "room.busy" => "The agent was busy elsewhere",
        "room.unavailable" => "The agent cannot answer in rooms",
        "room.discussion_closed" => "The discussion had already ended",
        "room.member_removed" => "The agent is no longer a member",
        "room.initiator_removed" => "The person who asked is no longer a member",
        "room.admission_failed" => "The agent's run could not start",
        "room.intent_failed" => "The request could not be prepared",
        "room.stale_binding" => "The agent's room settings changed",
        "room.step_unsupported" => "The agent's workflow cannot answer in rooms",
        "room.actor_changed" => "The room's automation actor changed",
        "room.actor_unauthorized" => "The automation actor may not run this agent",
        "room.wait_answered" => "Answered while waiting",
        "unit.archived" => "The department was archived",
        "budget.unit_exhausted" => "The department's budget is used up",
        "budget.goal_exhausted" => "The goal's budget is used up",
        "admission.resource_outside_unit" => {
            "The agent uses something its department may not reach"
        }
        "knowledge.trigger_above_ceiling" => {
            "The message is above the access level this agent may read"
        }
        "input_rejected" => "The agent's workflow could not accept the request",
        "key_conflict" => "The request could not be started (it clashed with an earlier one)",
        // Admission outcomes a room turn reroutes or retries; worded so a turn that ever records
        // one still reads (found by the producer scan, 09R-P05-B1).
        "unavailable" => "The agent was unavailable",
        "transient_exhausted" => "The agent's run could not start after several tries",
        "rate_limited" => "The trigger reached its rate limit",
        "budget_exceeded" => "The company reached its active run limit",
        "queue_full" => "The company had too many runs waiting to start",
        "role_refused" => "A role the workflow needs could not be filled",
        _ => return None,
    })
}

/// A settled turn's reason in words; a code with no row is shown by state, never as "Ended" on a
/// refusal.
pub fn turn_reason_words(state: RoomTurnState, code: &str) -> String {
    if let Some(text) = room_reason_text(code) {
        return text.into();
    }
    let word = match state {
        RoomTurnState::Refused => "Refused",
        RoomTurnState::Failed => "Failed",
        RoomTurnState::Cancelled => "Cancelled",
        _ => "Ended",
    };
    format!("{word} ({code})")
}

/// A discussion's stop reason in words.
pub fn discussion_reason_words(code: &str) -> String {
    room_reason_text(code).map_or_else(|| format!("Stopped ({code})"), str::to_owned)
}

/// One member of the room's mention directory (D1.7): who the composer can address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomDirectoryEntry {
    pub principal_id: PrincipalId,
    pub kind: PrincipalKind,
    pub label: String,
    /// The member's `@handle`, without the `@`.
    pub handle: String,
}

/// A mention of a refused send that still validates against the current roster, for the form
/// that is shown again (D1.6): byte offsets of the submitted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomKeptMention {
    pub start: usize,
    pub end: usize,
    pub principal_id: PrincipalId,
    pub handle: String,
    pub label: String,
}

/// A mention of a refused send that no longer validates (D1.6): what it said in the text, when its
/// offsets still cut the text, and whether its principal left the roster (otherwise the span no
/// longer matches that member's handle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomDroppedMention {
    pub text: Option<String>,
    pub left_room: bool,
}

impl RoomDroppedMention {
    /// The recipients line's sentence for it.
    pub fn sentence(&self) -> String {
        let named = self.text.as_deref().unwrap_or("A mention");
        if self.left_room {
            format!("{named} is no longer in the room, so it was dropped.")
        } else {
            format!("{named} no longer matches the member it named, so it was dropped.")
        }
    }
}

/// A directory page holds at most this many members.
pub const ROOM_DIRECTORY_PAGE: usize = 20;

/// The longest directory search accepted.
pub const ROOM_DIRECTORY_QUERY_MAX: usize = 64;

/// One page of the directory, in handle order, and the cursor for the next (the last handle).
pub fn room_directory_page(
    mut members: Vec<RoomDirectoryEntry>,
    query: &str,
    after: Option<&str>,
) -> (Vec<RoomDirectoryEntry>, Option<String>) {
    let needle = query.trim().trim_start_matches('@').to_lowercase();
    members.retain(|member| {
        (needle.is_empty()
            || member.handle.to_lowercase().contains(&needle)
            || member.label.to_lowercase().contains(&needle))
            && after.is_none_or(|after| member.handle.as_str() > after)
    });
    members.sort_by(|left, right| left.handle.cmp(&right.handle));
    let next = (members.len() > ROOM_DIRECTORY_PAGE)
        .then(|| members[ROOM_DIRECTORY_PAGE - 1].handle.clone());
    members.truncate(ROOM_DIRECTORY_PAGE);
    (members, next)
}

/// The thread-level room parts the pane shows: the pause banner and the discussions panel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomThreadParts {
    pub state: RoomThreadState,
    /// Open discussions first, then the newest closed ones.
    pub discussions: Vec<super::channel::RoomDiscussion>,
    /// More discussions exist than the panel shows.
    pub discussions_truncated: bool,
}

/// A room thread's pause state (`room_threads`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoomThreadState {
    pub paused: bool,
    pub paused_by_label: Option<String>,
    pub paused_at: Option<DateTime<Utc>>,
}

#[cfg(test)]
#[path = "room_timeline_tests.rs"]
mod tests;
