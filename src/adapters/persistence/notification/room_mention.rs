//! A room message's addressee rehydrates its room, thread and captured membership (plan 09 p02).
use super::projection::{SourceLifecycle, SourceSnapshot};
use super::*;
use crate::entities::{address::AddressTarget, notification::NotificationTarget};

#[derive(sqlx::FromRow)]
struct Source {
    principal_id: Uuid,
    room_id: Uuid,
    thread_id: Uuid,
    correlation_id: Uuid,
    visible: bool,
}

pub(super) async fn source_on(
    db: &mut PgConnection,
    event: &NotificationEvent,
) -> AppResult<Option<SourceSnapshot>> {
    let row = sqlx::query_as::<_, Source>(
        "SELECT addressee.principal_id,addressee.channel_id AS room_id,addressee.thread_id,message.correlation_id, \
         room_mention_notification_can_view($1,addressee.id,addressee.principal_id) AS visible \
         FROM room_message_addressees AS addressee \
         JOIN messages AS message ON message.company_id=addressee.company_id AND message.id=addressee.message_id \
         WHERE addressee.company_id=$1 AND addressee.id=$2",
    )
    .bind(event.company_id)
    .bind(event.source_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| SourceSnapshot {
        inbox: Some(AddressTarget::Desk(row.room_id)),
        thread_id: Some(row.thread_id),
        run_id: None,
        correlation_id: Some(row.correlation_id),
        responsible_principal_id: Some(row.principal_id),
        lifecycle: if row.visible {
            SourceLifecycle::Active
        } else {
            SourceLifecycle::Withdrawn
        },
        target: NotificationTarget::RoomThread {
            room_id: row.room_id,
            thread_id: row.thread_id,
        },
    }))
}

/// Called after the account/company projection prefix, in the direct-message order: the addressed
/// principal, then the source rows, then the captured roster tenure.
pub(super) async fn lock_source_on(
    db: &mut PgConnection,
    event: &NotificationEvent,
) -> AppResult<()> {
    sqlx::query(
        "SELECT target.id FROM room_message_addressees AS addressee \
         JOIN principals AS target ON target.company_id=addressee.company_id AND target.id=addressee.principal_id \
         WHERE addressee.company_id=$1 AND addressee.id=$2 FOR SHARE OF target",
    )
    .bind(event.company_id)
    .bind(event.source_id)
    .fetch_all(&mut *db)
    .await?;
    sqlx::query(
        "SELECT addressee.id FROM room_message_addressees AS addressee \
         JOIN messages AS message ON message.company_id=addressee.company_id AND message.id=addressee.message_id \
         WHERE addressee.company_id=$1 AND addressee.id=$2 FOR SHARE OF addressee,message",
    )
    .bind(event.company_id)
    .bind(event.source_id)
    .fetch_all(&mut *db)
    .await?;
    // The captured roster tenure: a removal in flight finishes first, and the re-resolve under
    // these locks sees whether it still stands (09R-P02-D1 r4).
    sqlx::query(
        "SELECT tenure.id FROM notification_events AS event \
         JOIN room_members AS tenure ON tenure.company_id=event.company_id AND tenure.id=event.room_member_id \
         WHERE event.company_id=$1 AND event.id=$2 FOR KEY SHARE OF tenure",
    )
    .bind(event.company_id)
    .bind(event.id.as_uuid())
    .fetch_all(&mut *db)
    .await?;
    Ok(())
}
