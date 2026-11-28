//! A room turn's reply (plan 09 p03, gate 09R-P03-D1 D1.8 as amended by r3 F11 and r4): the
//! structured `mentions` resolved against the roster at staging and frozen on the proposal, the
//! publication fence, and the successor the published reply starts in the same discussion.
use super::*;
use crate::entities::message::CanonicalMessageId;
use crate::entities::room_addressing::{
    AddressReason, MentionSource, RoomAddressee, RoomAddressing,
};
use crate::entities::transport::PrincipalId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One addressed member, as staging resolved it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RoomRecipient {
    pub principal: Uuid,
    pub handle: String,
}

/// What a room turn's reply addresses, frozen on its proposal for reviewers and publication.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct RoomRecipients {
    pub recipients: Vec<RoomRecipient>,
    /// Names that matched no current member, or more than one by label: shown, never addressed.
    pub unresolved: Vec<String>,
}

impl RoomRecipients {
    /// The body as published: a leading `@handle` per recipient, then the reply.
    pub fn render(&self, body: &str) -> String {
        if self.recipients.is_empty() {
            return body.to_owned();
        }
        let handles: Vec<String> = self
            .recipients
            .iter()
            .map(|recipient| format!("@{}", recipient.handle))
            .collect();
        format!("{} {body}", handles.join(" "))
    }
}

struct RosterEntry {
    principal: Uuid,
    handle: String,
    label: String,
}

/// Resolve the model's `mentions` against the room's current roster: by handle (an optional
/// leading `@`, case-insensitive), else by a display label that matches exactly one member. The
/// author is dropped; repeated names collapse.
pub(super) async fn resolve_on(
    db: &mut PgConnection,
    company: Uuid,
    room: Uuid,
    author: Uuid,
    names: Vec<String>,
) -> AppResult<RoomRecipients> {
    if names.is_empty() {
        return Ok(RoomRecipients::default());
    }
    let roster: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT member.principal_id, address.slug::text, principal.display_label \
         FROM room_members AS member \
         JOIN principals AS principal ON principal.company_id = member.company_id \
          AND principal.id = member.principal_id \
         JOIN addresses AS address ON address.company_id = member.company_id \
          AND address.principal_id = member.principal_id AND address.is_primary \
         WHERE member.company_id = $1 AND member.channel_id = $2 ORDER BY member.principal_id",
    )
    .bind(company)
    .bind(room)
    .fetch_all(&mut *db)
    .await?;
    let roster: Vec<RosterEntry> = roster
        .into_iter()
        .map(|(principal, handle, label)| RosterEntry {
            principal,
            handle,
            label,
        })
        .collect();
    Ok(resolve(&roster, author, names))
}

fn resolve(roster: &[RosterEntry], author: Uuid, names: Vec<String>) -> RoomRecipients {
    let mut resolved = RoomRecipients::default();
    for name in names {
        let name = name.trim();
        let handle = name.strip_prefix('@').unwrap_or(name);
        let by_handle = roster
            .iter()
            .find(|entry| entry.handle.eq_ignore_ascii_case(handle));
        let by_label = || {
            let folded = name.to_lowercase();
            let mut labelled = roster
                .iter()
                .filter(|entry| entry.label.trim().to_lowercase() == folded);
            match (labelled.next(), labelled.next()) {
                (Some(entry), None) => Some(entry),
                _ => None,
            }
        };
        match by_handle.or_else(by_label) {
            Some(entry) if entry.principal == author => {}
            Some(entry) => {
                if !resolved
                    .recipients
                    .iter()
                    .any(|recipient| recipient.principal == entry.principal)
                {
                    resolved.recipients.push(RoomRecipient {
                        principal: entry.principal,
                        handle: entry.handle.clone(),
                    });
                }
            }
            None if name.is_empty() => {}
            None => {
                if !resolved.unresolved.iter().any(|seen| seen == name) {
                    resolved.unresolved.push(name.to_owned());
                }
            }
        }
    }
    resolved
}

/// A room turn's publication, once its fence holds.
pub(super) struct RoomPublication {
    pub source_intent: Uuid,
    pub discussion: Uuid,
    pub addressing: RoomAddressing,
    pub dropped: Vec<Uuid>,
}

pub(super) enum RoomFence {
    /// The response is not a room turn's.
    NotRoom,
    Refused,
    Holds(RoomPublication),
}

#[derive(sqlx::FromRow)]
struct TurnFacts {
    id: Uuid,
    channel_id: Uuid,
    thread_id: Uuid,
    intent_id: Uuid,
    member_id: Uuid,
    member_principal_id: Uuid,
    discussion_id: Option<Uuid>,
}

/// The publication fence (D1.8; r2 F6 order, after the run and route locks): `room_threads FOR
/// UPDATE` → the member's tenure and the staged recipients' roster rows `FOR KEY SHARE` (sorted) →
/// the discussion → the turn. Refused unless the turn is `active` with this run, its tenure holds,
/// the thread is unpaused at the turn's pause revision and the message is the member's own.
pub(super) async fn fence_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    proposal: Uuid,
    author: &crate::application::ports::thread::MessageAuthorWrite,
) -> AppResult<RoomFence> {
    let company_id = company.as_uuid();
    let Some(turn) = sqlx::query_as::<_, TurnFacts>(
        "SELECT turn.id, turn.channel_id, turn.thread_id, turn.intent_id, turn.member_id, \
           turn.member_principal_id, turn.discussion_id \
         FROM channel_reply_runs AS owner \
         JOIN room_turns AS turn ON turn.company_id = owner.company_id AND turn.id = owner.room_turn_id \
         WHERE owner.company_id = $1 AND owner.run_id = $2 AND owner.owner_kind = 'room_turn'",
    )
    .bind(company_id)
    .bind(run.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(RoomFence::NotRoom);
    };
    let gate: Option<(bool, i64)> = sqlx::query_as(
        "SELECT paused, pause_revision FROM room_threads WHERE company_id = $1 AND thread_id = $2 FOR UPDATE",
    )
    .bind(company_id)
    .bind(turn.thread_id)
    .fetch_optional(&mut **tx)
    .await?;
    let staged: Option<Value> = sqlx::query_scalar(
        "SELECT integrity_document->'room_recipients' FROM channel_reply_proposals \
         WHERE company_id = $1 AND run_id = $2 AND id = $3",
    )
    .bind(company_id)
    .bind(run.as_uuid())
    .bind(proposal)
    .fetch_one(&mut **tx)
    .await?;
    let staged: RoomRecipients = match staged {
        Some(Value::Null) | None => RoomRecipients::default(),
        Some(value) => serde_json::from_value(value).map_err(|_| invalid())?,
    };
    let mut principals: Vec<Uuid> = staged
        .recipients
        .iter()
        .map(|recipient| recipient.principal)
        .collect();
    principals.push(turn.member_principal_id);
    // One statement, so the roster rows are taken in one sorted pass.
    let present: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT member.id, member.principal_id FROM room_members AS member \
         WHERE member.company_id = $1 AND member.channel_id = $2 \
           AND (member.principal_id = ANY($3) OR member.id = $4) \
         ORDER BY member.id FOR KEY SHARE",
    )
    .bind(company_id)
    .bind(turn.channel_id)
    .bind(&principals)
    .bind(turn.member_id)
    .fetch_all(&mut **tx)
    .await?;
    let Some(discussion) = turn.discussion_id else {
        return Ok(RoomFence::Refused);
    };
    sqlx::query("SELECT id FROM room_discussions WHERE company_id = $1 AND id = $2 FOR UPDATE")
        .bind(company_id)
        .bind(discussion)
        .execute(&mut **tx)
        .await?;
    let holds: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM room_turns WHERE company_id = $1 AND id = $2 \
           AND state = 'active' AND run_id = $3 AND pause_revision = $4 FOR UPDATE)",
    )
    .bind(company_id)
    .bind(turn.id)
    .bind(run.as_uuid())
    .bind(gate.map_or(0, |(_, revision)| revision))
    .fetch_one(&mut **tx)
    .await?;
    let tenure = present.iter().any(|(member, _)| *member == turn.member_id);
    let own = matches!(author,
        crate::application::ports::thread::MessageAuthorWrite::Principal(principal)
            if principal.as_uuid() == turn.member_principal_id);
    if !holds || !tenure || !own || gate.is_none_or(|(paused, _)| paused) {
        return Ok(RoomFence::Refused);
    }
    let mut addressees = Vec::new();
    let mut dropped = Vec::new();
    for recipient in &staged.recipients {
        if present
            .iter()
            .any(|(_, principal)| *principal == recipient.principal)
        {
            addressees.push(RoomAddressee {
                principal: PrincipalId::new(recipient.principal),
                reason: AddressReason::Mention,
                settings_revision: 0,
            });
        } else {
            dropped.push(recipient.principal);
        }
    }
    Ok(RoomFence::Holds(RoomPublication {
        source_intent: turn.intent_id,
        discussion,
        addressing: RoomAddressing {
            source: if staged.recipients.is_empty() {
                MentionSource::None
            } else {
                MentionSource::Structured
            },
            addressees,
        },
        dropped,
    }))
}

/// The published reply continues the discussion: its own message intent (origin `internal`, the
/// source's trace one hop further, and the request it answers as `responds_to_message_id`, which
/// the timeline shows and nothing addresses) and, under the thread gate, the turns of the agents
/// it addresses, after every turn already queued (D1.8).
pub(super) async fn continue_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    publication: &RoomPublication,
    message: CanonicalMessageId,
) -> AppResult<()> {
    let successor: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO workflow_message_intents (company_id, id, message_id, channel_id, thread_id, role, \
           mentioned, admissible, origin, reply_to_message_id, responder_principal_id, \
           responds_to_message_id, hop_count, trace_targets, delivery_policy, correlation_id, principal_id) \
         SELECT source.company_id, gen_random_uuid(), message.id, source.channel_id, source.thread_id, 'to', \
           $4, true, 'internal', NULL, message.author_principal_id, source.message_id, source.hop_count + 1, \
           source.trace_targets, source.delivery_policy, source.correlation_id, NULL \
         FROM workflow_message_intents AS source \
         JOIN messages AS message ON message.company_id = source.company_id AND message.id = $3 \
         WHERE source.company_id = $1 AND source.id = $2 AND source.hop_count < 64 \
         RETURNING id",
    )
    .bind(company.as_uuid())
    .bind(publication.source_intent)
    .bind(message.as_uuid())
    .bind(!publication.addressing.addressees.is_empty())
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(successor) = successor {
        sqlx::query("SELECT room_enqueue_turns($1, $2, $3)")
            .bind(company.as_uuid())
            .bind(successor)
            .bind(publication.discussion)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(principal: Uuid, handle: &str, label: &str) -> RosterEntry {
        RosterEntry {
            principal,
            handle: handle.into(),
            label: label.into(),
        }
    }

    #[test]
    fn room_reply_recipients_resolve_by_handle_then_unique_label() {
        let (author, ada, bob, twin_a, twin_b) = (
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        );
        let roster = [
            entry(author, "me", "Me"),
            entry(ada, "ada", "Ada Lovelace"),
            entry(bob, "bob", "Robert"),
            entry(twin_a, "twin-a", "Twin"),
            entry(twin_b, "twin-b", "Twin"),
        ];
        let resolved = resolve(
            &roster,
            author,
            vec![
                "@ADA".into(),
                "robert".into(),
                "ada".into(),
                "@me".into(),
                "Twin".into(),
                "nobody".into(),
                "nobody".into(),
            ],
        );
        assert_eq!(
            resolved.recipients,
            vec![
                RoomRecipient {
                    principal: ada,
                    handle: "ada".into()
                },
                RoomRecipient {
                    principal: bob,
                    handle: "bob".into()
                },
            ]
        );
        assert_eq!(
            resolved.unresolved,
            vec!["Twin".to_string(), "nobody".into()]
        );
        assert_eq!(resolved.render("Hello"), "@ada @bob Hello");
        assert_eq!(RoomRecipients::default().render("Hello"), "Hello");
    }
}
