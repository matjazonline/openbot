//! The room timeline read (09R-P05-D1 r4 D1.3–D1.5): addressees, reply targets and turn states of
//! a page of room messages, the thread's pause state, and the newest messages that started turns.
//! Roster facts and run states only; the only preparation fact read is whether history was left
//! out, never its content.
use std::collections::HashMap;
use std::str::FromStr;

use uuid::Uuid;

use super::PostgresPersistence;
use crate::app_error::{AppError, AppResult};
use crate::entities::participant::PrincipalKind;
use crate::entities::room_timeline::{
    AddressedVia, RoomAddresseeView, RoomEntryView, RoomReplyRef, RoomThreadState, RoomTurnFacts,
    RoomTurnState, RoomTurnView,
};
use crate::entities::transport::PrincipalId;

#[derive(sqlx::FromRow)]
struct AddresseeRow {
    message_id: Uuid,
    principal_id: Uuid,
    reason: String,
    label: String,
    kind: String,
    removed: bool,
}

#[derive(sqlx::FromRow)]
struct ReplyRow {
    message_id: Uuid,
    reply_to: Uuid,
    author_label: String,
    in_window: bool,
}

#[derive(sqlx::FromRow)]
struct TurnRow {
    message_id: Uuid,
    member_label: String,
    state: String,
    reason: Option<String>,
    run_state: Option<String>,
    waiting_reason: Option<String>,
    question: bool,
    respondent_label: Option<String>,
    decision_id: Option<Uuid>,
    history_omitted: bool,
}

const ADDRESSEES_SQL: &str = "\
SELECT addressee.message_id, addressee.principal_id, addressee.reason, \
       principal.display_label AS label, principal.kind, \
       NOT EXISTS (SELECT 1 FROM room_members AS member \
                   WHERE member.company_id = addressee.company_id \
                     AND member.channel_id = addressee.channel_id \
                     AND member.principal_id = addressee.principal_id) AS removed \
  FROM room_message_addressees AS addressee \
  JOIN principals AS principal \
    ON principal.company_id = addressee.company_id AND principal.id = addressee.principal_id \
 WHERE addressee.company_id = $1 AND addressee.channel_id = $2 AND addressee.thread_id = $3 \
   AND addressee.message_id = ANY($4) \
 ORDER BY addressee.message_id, addressee.position";

/// The reply target, as the message's room intent stored it: a person's explicit target, or the
/// request an agent's reply answers (`responds_to_message_id`, display only). Whether the target is
/// among the thread's newest `$5` messages (the page window, `THREAD_HISTORY_LIMIT`).
const REPLIES_SQL: &str = "\
SELECT DISTINCT ON (intent.message_id) intent.message_id, target.id AS reply_to, \
       author.display_label AS author_label, \
       EXISTS (SELECT 1 FROM thread_messages AS own \
                WHERE own.company_id = intent.company_id AND own.thread_id = intent.thread_id \
                  AND own.message_id = target.id \
                  AND (SELECT count(*) FROM (SELECT 1 FROM thread_messages AS newer \
                        WHERE newer.company_id = own.company_id AND newer.thread_id = own.thread_id \
                          AND (newer.created_at, newer.id) > (own.created_at, own.id) \
                        LIMIT $5) AS window_rows) < $5) AS in_window \
  FROM workflow_message_intents AS intent \
  JOIN messages AS target \
    ON target.company_id = intent.company_id \
   AND target.id = COALESCE(intent.reply_to_message_id, intent.responds_to_message_id) \
  JOIN principals AS author \
    ON author.company_id = target.company_id AND author.id = target.author_principal_id \
 WHERE intent.company_id = $1 AND intent.channel_id = $2 AND intent.thread_id = $3 \
   AND intent.message_id = ANY($4) \
 ORDER BY intent.message_id, intent.id";

/// Each turn with its run's state, the run's open wait, a channel question or an unsubmitted
/// decision on that wait, and whether the run's latest retained preparation left history out.
const TURNS_SQL: &str = "\
SELECT turn.message_id, member.display_label AS member_label, turn.state, turn.reason, \
       run.state AS run_state, run.waiting_reason, \
       question.respondent_label IS NOT NULL AS question, question.respondent_label, \
       decision.id AS decision_id, \
       COALESCE((SELECT (exchange.frozen_preparation #>> '{history,omitted_eligible}')::bigint > 0 \
                   FROM agent_history_exchanges AS exchange \
                  WHERE exchange.company_id = turn.company_id AND exchange.run_id = turn.run_id \
                    AND exchange.frozen_preparation IS NOT NULL \
                  ORDER BY exchange.position DESC LIMIT 1), false) AS history_omitted \
  FROM room_turns AS turn \
  JOIN principals AS member \
    ON member.company_id = turn.company_id AND member.id = turn.member_principal_id \
  LEFT JOIN workflow_runs AS run ON run.company_id = turn.company_id AND run.id = turn.run_id \
  LEFT JOIN LATERAL (SELECT wait.id FROM workflow_waits AS wait \
                      WHERE wait.company_id = run.company_id AND wait.run_id = run.id \
                        AND wait.state = 'waiting' \
                      ORDER BY wait.created_at DESC, wait.id LIMIT 1) AS wait ON true \
  LEFT JOIN LATERAL (SELECT respondent.display_label AS respondent_label \
                       FROM workflow_channel_questions AS asked \
                       JOIN principals AS respondent \
                         ON respondent.company_id = asked.company_id \
                        AND respondent.id = asked.respondent_id \
                      WHERE asked.company_id = turn.company_id AND asked.wait_id = wait.id) \
       AS question ON true \
  LEFT JOIN workflow_decisions AS decision \
    ON decision.company_id = turn.company_id AND decision.wait_id = wait.id \
   AND decision.submitted_at IS NULL \
   AND NOT workflow_meta_financial_budget(decision.company_id,decision.run_id) \
 WHERE turn.company_id = $1 AND turn.channel_id = $2 AND turn.thread_id = $3 \
   AND turn.message_id = ANY($4) \
 ORDER BY turn.message_id, turn.sequence NULLS LAST, turn.created_at, turn.id";

/// The decisions among `ids` that list the viewer (a person of the company) as a reviewer.
const REVIEWER_SQL: &str = "\
SELECT reviewer.decision_id FROM workflow_decision_reviewers AS reviewer \
  JOIN principals AS principal \
    ON principal.company_id = reviewer.company_id AND principal.id = reviewer.principal_id \
  JOIN workflow_decisions AS decision ON (decision.company_id,decision.id)=(reviewer.company_id,reviewer.decision_id) \
 WHERE NOT workflow_meta_financial_budget(decision.company_id,decision.run_id) \
   AND reviewer.company_id = $1 AND reviewer.decision_id = ANY($2) \
   AND principal.kind = 'person' AND principal.user_id = $3";

impl PostgresPersistence {
    /// The room facts of `message_ids` (canonical ids) in one room thread, for `viewer` (a user:
    /// review links only for a listed reviewer). A message with no room facts has an empty entry.
    pub async fn read_room_timeline(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        message_ids: &[Uuid],
        viewer: Uuid,
    ) -> AppResult<HashMap<Uuid, RoomEntryView>> {
        let mut entries: HashMap<Uuid, RoomEntryView> = message_ids
            .iter()
            .map(|id| (*id, RoomEntryView::default()))
            .collect();
        if message_ids.is_empty() {
            return Ok(entries);
        }
        let addressees = sqlx::query_as::<_, AddresseeRow>(ADDRESSEES_SQL)
            .bind(company_id)
            .bind(room_id)
            .bind(thread_id)
            .bind(message_ids)
            .fetch_all(self.pool())
            .await?;
        for row in addressees {
            let via = match row.reason.as_str() {
                "mention" => AddressedVia::Mention,
                "reply" => AddressedVia::Reply,
                _ => return Err(AppError::Internal("Invalid room addressee reason".into())),
            };
            let kind = PrincipalKind::from_str(&row.kind)
                .map_err(|_| AppError::Internal("Invalid principal kind".into()))?;
            if let Some(entry) = entries.get_mut(&row.message_id) {
                entry.addressees.push(RoomAddresseeView {
                    principal_id: PrincipalId::new(row.principal_id),
                    label: row.label,
                    kind,
                    via,
                    removed: row.removed,
                });
            }
        }
        let replies = sqlx::query_as::<_, ReplyRow>(REPLIES_SQL)
            .bind(company_id)
            .bind(room_id)
            .bind(thread_id)
            .bind(message_ids)
            .bind(crate::entities::message_view::THREAD_HISTORY_LIMIT as i64)
            .fetch_all(self.pool())
            .await?;
        for row in replies {
            if let Some(entry) = entries.get_mut(&row.message_id) {
                entry.reply_to = Some(RoomReplyRef {
                    message_id: row.reply_to,
                    author_label: row.author_label,
                    in_window: row.in_window,
                });
            }
        }
        let turns = sqlx::query_as::<_, TurnRow>(TURNS_SQL)
            .bind(company_id)
            .bind(room_id)
            .bind(thread_id)
            .bind(message_ids)
            .fetch_all(self.pool())
            .await?;
        let decisions: Vec<Uuid> = turns.iter().filter_map(|turn| turn.decision_id).collect();
        let reviewable: std::collections::HashSet<Uuid> = if decisions.is_empty() {
            Default::default()
        } else {
            sqlx::query_scalar::<_, Uuid>(REVIEWER_SQL)
                .bind(company_id)
                .bind(&decisions)
                .bind(viewer)
                .fetch_all(self.pool())
                .await?
                .into_iter()
                .collect()
        };
        for row in turns {
            let state = RoomTurnState::from_facts(RoomTurnFacts {
                turn_state: &row.state,
                reason: row.reason.as_deref(),
                run_state: row.run_state.as_deref(),
                waiting_reason: row.waiting_reason.as_deref(),
                question: row.question,
            })
            .map_err(|error| AppError::Internal(error.into()))?;
            let review = row
                .decision_id
                .filter(|id| state == RoomTurnState::AwaitingReview && reviewable.contains(id));
            if let Some(entry) = entries.get_mut(&row.message_id) {
                entry.turns.push(RoomTurnView {
                    member_label: row.member_label,
                    state,
                    reason: row.reason,
                    review,
                    respondent_label: row
                        .respondent_label
                        .filter(|_| state == RoomTurnState::WaitingForInput),
                    history_omitted: row.history_omitted,
                });
            }
        }
        Ok(entries)
    }

    /// A room thread's pause state; a thread with no room row is not paused.
    pub async fn read_room_thread_state(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
    ) -> AppResult<RoomThreadState> {
        let row: Option<(bool, Option<String>, Option<chrono::DateTime<chrono::Utc>>)> =
            sqlx::query_as(
                "SELECT thread.paused, person.display_label, thread.paused_at \
                   FROM room_threads AS thread \
                   LEFT JOIN principals AS person \
                     ON person.company_id = thread.company_id AND person.kind = 'person' \
                    AND person.user_id = thread.paused_by \
                  WHERE thread.company_id = $1 AND thread.channel_id = $2 AND thread.thread_id = $3",
            )
            .bind(company_id)
            .bind(room_id)
            .bind(thread_id)
            .fetch_optional(self.pool())
            .await?;
        Ok(
            row.map_or_else(RoomThreadState::default, |(paused, by, at)| {
                RoomThreadState {
                    paused,
                    paused_by_label: by.filter(|_| paused),
                    paused_at: at.filter(|_| paused),
                }
            }),
        )
    }

    /// The newest `limit` messages of a room thread that started turns (canonical ids, newest
    /// first) with their access stamps, and whether older ones exist.
    pub async fn read_room_turn_messages(
        &self,
        company_id: Uuid,
        room_id: Uuid,
        thread_id: Uuid,
        limit: usize,
    ) -> AppResult<(
        Vec<(Uuid, crate::entities::access_level::AccessLevel)>,
        bool,
    )> {
        let mut rows: Vec<(Uuid, i16)> = sqlx::query_as(
            "SELECT started.message_id, message.access_level::smallint \
               FROM (SELECT turn.message_id, min(turn.created_at) AS first_turn \
                       FROM room_turns AS turn \
                      WHERE turn.company_id = $1 AND turn.channel_id = $2 AND turn.thread_id = $3 \
                      GROUP BY turn.message_id) AS started \
               JOIN messages AS message \
                 ON message.company_id = $1 AND message.id = started.message_id \
              ORDER BY started.first_turn DESC, started.message_id LIMIT $4",
        )
        .bind(company_id)
        .bind(room_id)
        .bind(thread_id)
        .bind((limit + 1) as i64)
        .fetch_all(self.pool())
        .await?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let rows = rows
            .into_iter()
            .map(|(id, level)| {
                crate::entities::access_level::AccessLevel::try_from(level)
                    .map(|level| (id, level))
                    .map_err(|_| AppError::Internal("Invalid message access level".into()))
            })
            .collect::<AppResult<_>>()?;
        Ok((rows, more))
    }
}
