//! The one write of a room message's addressing (plan 09 p02, gate 09R-P02-D1 D1.2).
//!
//! Every writer of a room conversation entry calls [`record_on`] in the transaction that writes the
//! association: the inbound commit with the addressees routing resolved, the workflow message
//! writer with none. The schema refuses a room conversation entry without its header at commit
//! (`room_message_addressing_required`), refuses a non-member addressee
//! (`room_message_addressees_member`) and keeps both rows immutable.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::PostgresPersistence;
use crate::app_error::{AppError, AppResult};
use crate::entities::room_addressing::{AddressingOrigin, RoomAddressing, RosterHandle};
use crate::entities::transport::PrincipalId;

/// The association a header belongs to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AddressingKey {
    pub company_id: Uuid,
    pub room_id: Uuid,
    pub thread_id: Uuid,
    pub message_id: Uuid,
}

pub(super) async fn roster_handles(
    persistence: &PostgresPersistence,
    company_id: Uuid,
    room_id: Uuid,
) -> AppResult<Vec<RosterHandle>> {
    let rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT member.principal_id, address.slug::text, principal.settings_revision \
           FROM room_members AS member \
           JOIN principals AS principal ON principal.company_id = member.company_id \
            AND principal.id = member.principal_id \
           JOIN addresses AS address ON address.company_id = member.company_id \
            AND address.principal_id = member.principal_id \
          WHERE member.company_id = $1 AND member.channel_id = $2 \
          ORDER BY member.principal_id",
    )
    .bind(company_id)
    .bind(room_id)
    .fetch_all(persistence.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(principal, handle, settings_revision)| RosterHandle {
            principal: PrincipalId::new(principal),
            handle,
            settings_revision,
        })
        .collect())
}

/// Write one association's header and addressees. A guard refusal means the roster moved outside
/// the gate (a retirement) after routing: the message is superseded and routed again.
pub(crate) async fn record_on(
    tx: &mut Transaction<'_, Postgres>,
    key: AddressingKey,
    origin: AddressingOrigin,
    addressing: &RoomAddressing,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO room_message_addressing \
             (company_id, channel_id, thread_id, message_id, origin, mention_source) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(key.company_id)
    .bind(key.room_id)
    .bind(key.thread_id)
    .bind(key.message_id)
    .bind(origin.as_str())
    .bind(addressing.source.as_str())
    .execute(&mut **tx)
    .await
    .map_err(guard_error)?;
    if addressing.addressees.is_empty() {
        return Ok(());
    }
    let principals: Vec<Uuid> = addressing
        .addressees
        .iter()
        .map(|addressee| addressee.principal.as_uuid())
        .collect();
    let reasons: Vec<&str> = addressing
        .addressees
        .iter()
        .map(|addressee| addressee.reason.as_str())
        .collect();
    sqlx::query(
        "INSERT INTO room_message_addressees \
             (company_id, channel_id, thread_id, message_id, principal_id, position, reason) \
         SELECT $1, $2, $3, $4, addressee.principal_id, (addressee.ordinal - 1)::smallint, \
                addressee.reason \
           FROM unnest($5::uuid[], $6::text[]) WITH ORDINALITY \
                AS addressee(principal_id, reason, ordinal) \
          ORDER BY addressee.ordinal",
    )
    .bind(key.company_id)
    .bind(key.room_id)
    .bind(key.thread_id)
    .bind(key.message_id)
    .bind(&principals)
    .bind(&reasons)
    .execute(&mut **tx)
    .await
    .map_err(guard_error)?;
    Ok(())
}

/// The header of a workflow-written room conversation entry: an agent's or the system's message,
/// addressing nobody in p02 (agent recipients arrive with p03's room turns, 09R-C003). The origin is
/// the role the writer stored from its authenticated author, never a request field.
pub(crate) async fn record_workflow_message_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    message_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO room_message_addressing \
             (company_id, channel_id, thread_id, message_id, origin, mention_source) \
         SELECT association.company_id, association.channel_id, association.thread_id, \
                association.message_id, \
                CASE WHEN message.role = 'agent' THEN 'agent' ELSE 'system' END, 'none' \
           FROM thread_messages AS association \
           JOIN channels AS room ON room.company_id = association.company_id \
            AND room.id = association.channel_id AND room.kind = 'room' \
           JOIN messages AS message ON message.company_id = association.company_id \
            AND message.id = association.message_id \
          WHERE association.company_id = $1 AND association.message_id = $2 \
            AND association.entry_kind = 'conversation' \
         ON CONFLICT DO NOTHING",
    )
    .bind(company_id)
    .bind(message_id)
    .execute(&mut **tx)
    .await
    .map_err(guard_error)?;
    Ok(())
}

fn guard_error(error: sqlx::Error) -> AppError {
    match error
        .as_database_error()
        .and_then(|database| database.constraint())
    {
        Some("room_message_addressees_member" | "room_message_addressing_room") => {
            AppError::Superseded("The room's roster changed; route the message again".into())
        }
        // An agent writes into a room only while it is a member (09R-P03-D1 r3 F11).
        Some("room_message_addressing_author") => {
            AppError::Forbidden("The agent is no longer a member of this room".into())
        }
        _ => AppError::from(error),
    }
}
