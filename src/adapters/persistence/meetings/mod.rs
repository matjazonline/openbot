mod admission;
mod browse;
mod calendar;
mod chat;
mod credentials;
pub(super) mod deletion;
mod dispatch;
mod jobs;
mod leases;
mod media;
mod objects;
mod operations;
mod publication;
mod receipts;
mod recording;
pub(in crate::adapters::persistence) use publication::{
    finish_canonical_publication, publication_transaction,
};
mod transitions;

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(in crate::adapters::persistence) use tests::erase_published_meeting_for_call;

pub(crate) use browse::PostgresMeetingBrowser;
pub(crate) use calendar::PostgresMeetingCalendar;
pub(in crate::adapters::persistence) use calendar::confirm_calendar_rule;
pub(crate) use chat::PostgresMeetingChat;
pub use credentials::MeetingProviderCredentials;
pub(crate) use dispatch::PostgresMeetingDispatch;
pub use objects::{
    MeetingObjectKind, MeetingObjectReservation, audio_chunk_key, reserve_meeting_object_on,
    verify_meeting_object_on,
};
pub(crate) use operations::MeetingOperationsSnapshot;
pub use transitions::{
    ClaimedDispatch, DispatchReservation, MeetingAuditActor, begin_dispatch_on,
    enqueue_meeting_dispatch_on, fence_meeting_deletion_on, set_meeting_audit_actor_on,
};

use crate::app_error::AppError;

pub(super) fn teardown_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .and_then(|error| error.constraint())
        .is_some_and(|constraint| {
            matches!(
                constraint,
                "meeting_company_cleanup_pending"
                    | "meeting_sessions_requested_by_user_id_fkey"
                    | "meeting_sessions_consent_confirmed_by_user_id_fkey"
            )
        })
    {
        AppError::Conflict(
            "Meeting cleanup must finish before deleting this account or company.".into(),
        )
    } else {
        AppError::from(error)
    }
}
