//! What the open thread's live stream adds for rooms (09R-P05-D1 r4 D1.5), and the final `access`
//! event every thread stream sends when the reader's access is refused (F6, R2-F2).
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use axum::response::sse::Event;
use uuid::Uuid;

use crate::adapters::http::pages::{self, FragmentSwap};
use crate::app_error::{AppError, AppResult};
use crate::entities::room_timeline::ROOM_LIVE_MESSAGE_LIMIT;
use crate::entities::user::Viewer;
use crate::use_cases::thread::{ReadableInbox, ThreadReadScope, ThreadUseCases};

/// A definite refusal of the reader's access, as opposed to a failure to find out.
pub(super) fn is_refusal(error: &AppError) -> bool {
    matches!(error, AppError::NotFound(_) | AppError::Forbidden(_))
}

/// The last event of a stream whose reader lost access: it replaces the composers with a notice,
/// and the pane's `sse-close="access"` stops the page reconnecting. Only for [`is_refusal`];
/// any other failure ends the stream silently so the browser reconnects.
pub(super) fn access_lost(inbox: &ReadableInbox) -> Event {
    let what = match inbox.desk() {
        Some(channel) if channel.is_room() => "room",
        Some(_) => "desk",
        None => "conversation",
    };
    Event::default().event("access").data(format!(
        r#"<div id="thread-composer-form" hx-swap-oob="outerHTML" class="alert alert-warning mx-4 my-3 text-sm sm:mx-6" role="status" data-access-lost>You no longer have access to this {what}.</div><div id="internal-note-form" hx-swap-oob="delete"></div><div id="room-pause" hx-swap-oob="delete"></div>"#
    ))
}

/// The room parts one connection has sent, by digest, so a wake sends only what changed. A new
/// connection starts empty and sends every part once, which is what makes it correct after a
/// reconnect.
#[derive(Default)]
pub(super) struct RoomStreamParts {
    sent: HashMap<String, u64>,
}

impl RoomStreamParts {
    /// The out-of-band fragments of the room parts that changed: the turn chips of the newest
    /// messages with turns, the pause banner, the discussions panel and the live note. The same
    /// reads and render functions as the page.
    pub(super) async fn changed(
        &mut self,
        threads: &ThreadUseCases,
        viewer: &Viewer,
        scope: ThreadReadScope,
        room_id: Uuid,
    ) -> AppResult<String> {
        let (entries, more) =
            Box::pin(threads.room_live_entries(viewer, scope, ROOM_LIVE_MESSAGE_LIMIT)).await?;
        let parts = Box::pin(threads.room_thread_parts(viewer, scope)).await?;
        let pause = pages::RoomPauseScope {
            company_id: scope.inbox.company_id,
            room_id,
            thread_id: scope.thread_id,
        };
        let mut html = String::new();
        for (id, entry) in &entries {
            self.push(
                &mut html,
                format!("turns-{id}"),
                pages::room_turns_slot(*id, entry, FragmentSwap::OutOfBand),
            );
        }
        self.push(
            &mut html,
            "pause".into(),
            pages::room_pause_banner(&pause, &parts, None, FragmentSwap::OutOfBand),
        );
        self.push(
            &mut html,
            "discussions".into(),
            pages::room_discussions_panel(&parts, FragmentSwap::OutOfBand),
        );
        self.push(
            &mut html,
            "live-note".into(),
            pages::room_live_note(more, FragmentSwap::OutOfBand),
        );
        Ok(html)
    }

    fn push(&mut self, html: &mut String, key: String, fragment: String) {
        let mut hasher = DefaultHasher::new();
        fragment.hash(&mut hasher);
        let digest = hasher.finish();
        if self.sent.insert(key, digest) != Some(digest) {
            html.push_str(&fragment);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 09R-P05-B1-R1-F2: only a definite refusal ends a stream with the `access` event; a failure to
    /// find out ends it silently so the browser reconnects.
    #[test]
    fn room_stream_only_not_found_and_forbidden_are_refusals() {
        assert!(is_refusal(&AppError::NotFound("gone".into())));
        assert!(is_refusal(&AppError::Forbidden("not yours".into())));
        for failure in [
            AppError::Database("down".into()),
            AppError::DatabaseTimeout("slow".into()),
            AppError::ServiceUnavailable("busy".into()),
            AppError::Timeout("slow".into()),
            AppError::Internal("bug".into()),
            AppError::Superseded("again".into()),
            AppError::BadRequest("input".into()),
            AppError::Conflict("busy".into()),
            AppError::UnitArchived,
        ] {
            assert!(!is_refusal(&failure), "{failure:?}");
        }
    }
}
