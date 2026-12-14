//! Message views are raw at this port; the application projects them for the current viewer.
//! Agent history and email threading reads are internal runtime/protocol inputs, not viewer grants.
//! The purpose-built message reads.
//!
//! Each query selects the columns of exactly one projection in
//! [`crate::entities::message_view`] and joins only the tables that projection needs. A thread
//! page therefore never reads a raw MIME body, an agent prompt never reads a provider key, and
//! neither joins `email_message_metadata` at all -- which is what makes a message no mail carried
//! render through the same code as one that did.
//!
//! Every list here is bounded at the query. `THREAD_HISTORY_LIMIT` is the newest-N window the
//! product shows and the prompt reads; the cursor-driven reads take their bound from the caller
//! and are clamped to the same ceiling, because a caller is not a bound.

use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use std::collections::HashMap;
use std::str::FromStr;
use uuid::Uuid;

use super::message::{decode_attachments, decode_response_contract};
use crate::{
    app_error::{AppError, AppResult},
    entities::{
        correlation::CorrelationId,
        cursor::MessageCursor,
        internal_note::{InternalNoteProvenance, InternalNoteView},
        message::{
            CanonicalMessageId, MessageAudience, MessageDirection, MessageRole, ThreadEntryKind,
        },
        message_view::{
            AgentHistoryMessage, AuthorView, EmailReplyContext, ExternalMessageRef,
            MessageAuditView, THREAD_HISTORY_LIMIT, ThreadMessageView,
        },
        transport::{
            ChannelBindingId, ExternalMessageKey, InteractivePrompt, InteractivePromptKind,
            PrincipalId, TransportKind,
        },
        value_objects::{EmailAddress, MessageId},
    },
};

/// The author columns every projection shares, and the joins that produce them.
///
/// One definition because the three queries below must agree on what "the author" is: the
/// principal's label, the handle they wrote under, and which interface that handle belongs to.
const AUTHOR_COLUMNS: &str = r#"
           message.author_principal_id,
           author.display_label AS author_label,
           author_identity.transport AS author_transport,
           author_identity.subject AS author_subject
"#;

const AUTHOR_JOINS: &str = r#"
    JOIN messages AS message
      ON (message.company_id, message.id) = (association.company_id, association.message_id)
    JOIN principals AS author
      ON (author.company_id, author.id) = (message.company_id, message.author_principal_id)
    LEFT JOIN participant_identities AS author_identity
      ON (author_identity.company_id, author_identity.id) =
         (message.company_id, message.authored_identity_id)
"#;

/// The author fields as every row below carries them.
#[derive(sqlx::FromRow, Debug)]
struct AuthorDb {
    author_principal_id: Uuid,
    author_label: String,
    author_transport: Option<String>,
    author_subject: Option<String>,
}

impl TryFrom<AuthorDb> for AuthorView {
    type Error = AppError;

    fn try_from(db: AuthorDb) -> AppResult<Self> {
        Ok(AuthorView {
            principal_id: PrincipalId::new(db.author_principal_id),
            label: db.author_label,
            handle: db.author_subject,
            transport: db
                .author_transport
                .as_deref()
                .map(transport_kind)
                .transpose()?,
        })
    }
}

/// Refuse a transport this build does not know rather than showing a message with no badge.
fn transport_kind(value: &str) -> AppResult<TransportKind> {
    TransportKind::from_str(value)
        .map_err(|error| AppError::Internal(format!("Stored identity is unusable: {error}")))
}

fn decode_interactive_prompt(
    message_id: CanonicalMessageId,
    raw: Option<Value>,
) -> Option<InteractivePrompt> {
    let raw = raw?;
    match serde_json::from_value::<InteractivePrompt>(raw) {
        Ok(prompt)
            if matches!(
                prompt.kind,
                InteractivePromptKind::ConnectAppCard | InteractivePromptKind::RequestSecretCard
            ) && prompt.validate().is_ok() =>
        {
            Some(prompt)
        }
        Ok(_) => {
            tracing::warn!(
                message_id = %message_id.as_uuid(),
                "Ignoring invalid or unsupported messages.interactive_prompt payload"
            );
            None
        }
        Err(error) => {
            tracing::warn!(
                message_id = %message_id.as_uuid(),
                error = %error,
                "Ignoring malformed messages.interactive_prompt payload"
            );
            None
        }
    }
}

#[derive(sqlx::FromRow, Debug)]
struct ThreadMessageDb {
    access_level: i16,
    response_contract: Option<Value>,
    interactive_prompt: Option<Value>,
    id: Uuid,
    canonical_id: Uuid,
    company_id: Uuid,
    thread_id: Uuid,
    #[sqlx(flatten)]
    author: AuthorDb,
    subject: String,
    clean_text_body: String,
    attachments: Option<Value>,
    direction: String,
    role: String,
    audience: String,
    entry_kind: String,
    created_at: DateTime<Utc>,
    note_id: Option<Uuid>,
    note_author_principal_id: Option<Uuid>,
    note_provenance: Option<String>,
    supersedes_note_id: Option<Uuid>,
    superseded_by_note_id: Option<Uuid>,
    tombstoned_at: Option<DateTime<Utc>>,
}

impl ThreadMessageDb {
    fn into_view(self, run_ids: Vec<Uuid>) -> AppResult<ThreadMessageView> {
        let internal_note = match (
            self.note_id,
            self.note_author_principal_id,
            self.note_provenance,
        ) {
            (Some(id), Some(author_principal_id), Some(provenance)) => Some(InternalNoteView {
                id,
                author_principal_id: PrincipalId::new(author_principal_id),
                provenance: InternalNoteProvenance::from_str(&provenance)
                    .map_err(AppError::Internal)?,
                supersedes_note_id: self.supersedes_note_id,
                superseded_by_note_id: self.superseded_by_note_id,
                tombstoned_at: self.tombstoned_at,
            }),
            (None, None, None) => None,
            _ => {
                return Err(AppError::Internal(format!(
                    "Incomplete internal note metadata for message {}",
                    self.canonical_id
                )));
            }
        };
        Ok(ThreadMessageView {
            restricted: false,
            access_level: crate::entities::access_level::AccessLevel::try_from(self.access_level)
                .map_err(|e| AppError::Internal(e.into()))?,
            response_contract: decode_response_contract(
                CanonicalMessageId::new(self.canonical_id),
                self.response_contract,
            ),
            interactive_prompt: decode_interactive_prompt(
                CanonicalMessageId::new(self.canonical_id),
                self.interactive_prompt,
            ),
            id: self.id,
            canonical_id: CanonicalMessageId::new(self.canonical_id),
            thread_id: self.thread_id,
            run_ids,
            author: self.author.try_into()?,
            subject: self.subject,
            body: self.clean_text_body,
            attachments: decode_attachments(self.attachments)?.unwrap_or_default(),
            direction: MessageDirection::from_str(&self.direction)
                .map_err(|error| AppError::Internal(error.to_string()))?,
            role: MessageRole::from_str(&self.role)
                .map_err(|error| AppError::Internal(error.to_string()))?,
            audience: MessageAudience::from_str(&self.audience)
                .map_err(|error| AppError::Internal(error.to_string()))?,
            entry_kind: ThreadEntryKind::from_str(&self.entry_kind)
                .map_err(|error| AppError::Internal(error.to_string()))?,
            internal_note,
            created_at: self.created_at,
            room: None,
        })
    }
}

#[derive(sqlx::FromRow, Debug)]
struct ThreadRunLookupDb {
    canonical_id: Uuid,
    run_ids: Vec<Uuid>,
}

/// The workflow runs of each displayed message (p08 D4.6, F079): the run that wrote it, through
/// `workflow_message_destinations_company_id_message_id_key`, then every run its admission
/// started, through `workflow_message_intents_association_key` and the intent bindings' key, in
/// binding id order. A message holds at most one destination and one intent per channel, and an
/// intent at most one admission per binding.
pub(in crate::adapters::persistence) const THREAD_RUN_LOOKUP_SQL: &str = r#"
    SELECT rendered.canonical_id,
           ARRAY(
               SELECT found.run_id
                 FROM (
                     SELECT 0 AS source, NULL::uuid AS binding_id, destination.run_id
                       FROM workflow_message_destinations AS destination
                      WHERE destination.company_id = $1
                        AND destination.message_id = rendered.canonical_id
                        AND destination.thread_id = $2
                     UNION ALL
                     SELECT 1, admitted.binding_id, admitted.run_id
                       FROM workflow_message_intents AS intent
                       JOIN workflow_message_intent_bindings AS admitted
                         ON (admitted.company_id, admitted.intent_id) = (intent.company_id, intent.id)
                      WHERE intent.company_id = $1
                        AND intent.message_id = rendered.canonical_id
                        AND intent.thread_id = $2
                        AND admitted.outcome = 'admitted'
                 ) AS found
                ORDER BY found.source, found.binding_id
           ) AS run_ids
      FROM unnest($3::uuid[]) AS rendered (canonical_id)
"#;

/// Match the already-bounded rendered page in one round trip.
async fn fetch_thread_runs(
    pool: &PgPool,
    company_id: Uuid,
    thread_id: Uuid,
    rendered: &[ThreadMessageDb],
) -> AppResult<HashMap<Uuid, Vec<Uuid>>> {
    if rendered.len() > THREAD_HISTORY_LIMIT {
        return Err(AppError::Internal(
            "Thread run lookup exceeds the message page limit".into(),
        ));
    }
    if rendered.is_empty() {
        return Ok(HashMap::new());
    }
    let canonical_ids: Vec<Uuid> = rendered.iter().map(|row| row.canonical_id).collect();
    let runs = sqlx::query_as::<_, ThreadRunLookupDb>(THREAD_RUN_LOOKUP_SQL)
        .bind(company_id)
        .bind(thread_id)
        .bind(&canonical_ids)
        .fetch_all(pool)
        .await
        .map_err(AppError::from)?;
    Ok(runs
        .into_iter()
        .filter(|row| !row.run_ids.is_empty())
        .map(|row| {
            // A run that wrote a message is not also admitted by it, but the read does not rely on
            // that: the writer keeps its first place and a repeat is dropped.
            let mut run_ids = row.run_ids;
            let mut seen = std::collections::HashSet::new();
            run_ids.retain(|run_id| seen.insert(*run_id));
            (row.canonical_id, run_ids)
        })
        .collect())
}

fn thread_message_select() -> String {
    format!(
        r#"
    SELECT association.id,
           message.id AS canonical_id,
           association.company_id,
           association.thread_id,
{AUTHOR_COLUMNS},
           message.subject,
           message.clean_text_body, message.structured_response->'contract' AS response_contract,
           message.interactive_prompt,
           message.attachments,
           message.direction,
           message.role,
           message.audience,
           message.access_level::smallint AS access_level,
           association.entry_kind,
           association.created_at,
           note.id AS note_id,
           note.author_principal_id AS note_author_principal_id,
           note.provenance AS note_provenance,
           note.supersedes_note_id,
           successor.id AS superseded_by_note_id,
           tombstone.created_at AS tombstoned_at
    FROM thread_messages AS association
{AUTHOR_JOINS}
    LEFT JOIN internal_notes AS note
      ON (note.company_id, note.message_id) = (message.company_id, message.id)
    LEFT JOIN internal_notes AS successor ON successor.supersedes_note_id = note.id
    LEFT JOIN internal_note_tombstones AS tombstone ON tombstone.note_id = note.id
"#
    )
}

/// The newest turns of a thread, oldest first.
///
/// The window is the newest `THREAD_HISTORY_LIMIT`, then reversed: a page shows the end of a
/// conversation, and the alternative -- the oldest 200 -- would freeze a busy thread's view at
/// whatever it looked like when it started.
pub(super) async fn list_thread_messages(
    pool: &PgPool,
    thread_id: Uuid,
) -> AppResult<Vec<ThreadMessageView>> {
    let select = thread_message_select();
    let query = format!(
        r#"SELECT recent.response_contract, recent.interactive_prompt, recent.id, recent.canonical_id, recent.company_id,
                   recent.thread_id, recent.author_principal_id, recent.author_label,
                   recent.author_transport, recent.author_subject, recent.subject,
                   recent.clean_text_body, recent.attachments, recent.direction, recent.role,
                   recent.audience, recent.access_level, recent.entry_kind, recent.created_at,
                   recent.note_id, recent.note_author_principal_id, recent.note_provenance,
                   recent.supersedes_note_id, recent.superseded_by_note_id, recent.tombstoned_at
            FROM (
               {select}
               WHERE association.thread_id = $1
               ORDER BY association.created_at DESC, association.id DESC
               LIMIT $2
           ) AS recent
           ORDER BY recent.created_at ASC, recent.id ASC"#
    );
    let rows = sqlx::query_as::<_, ThreadMessageDb>(&query)
        .bind(thread_id)
        .bind(THREAD_HISTORY_LIMIT as i64)
        .fetch_all(pool)
        .await
        .map_err(AppError::from)?;

    // The thread's company, read off a row already in hand rather than looked up again: the
    // composite key on `thread_messages` is what makes any row of the window as good as any other.
    let Some(company_id) = rows.first().map(|row| row.company_id) else {
        return Ok(Vec::new());
    };

    let mut runs = fetch_thread_runs(pool, company_id, thread_id, &rows).await?;
    rows.into_iter()
        .map(|row| {
            let run_ids = runs.remove(&row.canonical_id).unwrap_or_default();
            row.into_view(run_ids)
        })
        .collect()
}

/// The turns a live reader is missing, oldest first.
///
/// Ascending and unwrapped, unlike the read above: this walks *forwards* from a point the reader
/// has already seen, so there is no newest-N window to reverse. `(created_at, id)` as a row
/// comparison is exactly `thread_messages_thread_created_idx`.
pub(super) async fn list_thread_messages_after(
    pool: &PgPool,
    thread_id: Uuid,
    after: Option<MessageCursor>,
    limit: usize,
) -> AppResult<Vec<ThreadMessageView>> {
    let select = thread_message_select();
    let query = format!(
        r#"{select}
           WHERE association.thread_id = $1
             AND ($2::timestamptz IS NULL
                  OR (association.created_at, association.id) > ($2, $3))
           ORDER BY association.created_at ASC, association.id ASC
           LIMIT $4"#
    );
    let rows = sqlx::query_as::<_, ThreadMessageDb>(&query)
        .bind(thread_id)
        // Both sides stay `timestamptz`. Binding a naive value instead would make Postgres promote
        // it through the *session* `TimeZone` to compare it, so the same cursor would mean
        // different instants on a UTC server and a local one.
        .bind(after.map(|cursor| cursor.created_at))
        .bind(after.map(|cursor| cursor.id))
        .bind(limit.min(THREAD_HISTORY_LIMIT) as i64)
        .fetch_all(pool)
        .await
        .map_err(AppError::from)?;

    let Some(company_id) = rows.first().map(|row| row.company_id) else {
        return Ok(Vec::new());
    };

    let mut runs = fetch_thread_runs(pool, company_id, thread_id, &rows).await?;
    rows.into_iter()
        .map(|row| {
            let run_ids = runs.remove(&row.canonical_id).unwrap_or_default();
            row.into_view(run_ids)
        })
        .collect()
}

/// One message as a page renders it, scoped through the thread it is being read from.
pub(super) async fn get_thread_message(
    pool: &PgPool,
    thread_id: Uuid,
    message_id: CanonicalMessageId,
) -> AppResult<Option<ThreadMessageView>> {
    let select = thread_message_select();
    let query =
        format!("{select} WHERE association.thread_id = $1 AND association.message_id = $2");
    let row = sqlx::query_as::<_, ThreadMessageDb>(&query)
        .bind(thread_id)
        .bind(message_id.as_uuid())
        .fetch_optional(pool)
        .await
        .map_err(AppError::from)?;

    let Some(row) = row else {
        return Ok(None);
    };

    let mut runs =
        fetch_thread_runs(pool, row.company_id, thread_id, std::slice::from_ref(&row)).await?;
    let run_ids = runs.remove(&row.canonical_id).unwrap_or_default();
    Ok(Some(row.into_view(run_ids)?))
}

#[derive(sqlx::FromRow, Debug)]
struct AgentHistoryDb {
    access_level: i16,
    role: String,
    audience: String,
    entry_kind: String,
    author_label: String,
    author_subject: Option<String>,
    subject: String,
    clean_text_body: String,
}

/// The thread so far, as an agent prompt reads it.
///
/// Four columns. An agent needs no ids, no addresses and no headers to follow a conversation, and
/// selecting any would put provider strings inside the prompt fence for nothing.
pub(super) async fn list_agent_history(
    pool: &PgPool,
    thread_id: Uuid,
) -> AppResult<Vec<AgentHistoryMessage>> {
    let rows = sqlx::query_as::<_, AgentHistoryDb>(
        r#"SELECT recent.role, recent.audience, recent.access_level, recent.entry_kind,
                  recent.author_label, recent.author_subject, recent.subject, recent.clean_text_body
             FROM (
               SELECT message.role,
                      message.audience,
                      message.access_level::smallint AS access_level,
                      association.entry_kind,
                      author.display_label AS author_label,
                      author_identity.subject AS author_subject,
                      message.subject,
                      message.clean_text_body,
                      association.created_at,
                      association.id
                 FROM thread_messages AS association
                 JOIN messages AS message
                   ON (message.company_id, message.id) =
                      (association.company_id, association.message_id)
                 JOIN principals AS author
                   ON (author.company_id, author.id) =
                      (message.company_id, message.author_principal_id)
                LEFT JOIN participant_identities AS author_identity
                   ON (author_identity.company_id, author_identity.id) =
                      (message.company_id, message.authored_identity_id)
                WHERE association.thread_id = $1
                  AND NOT EXISTS (
                      SELECT 1 FROM internal_notes AS private_note
                       WHERE private_note.company_id = association.company_id
                         AND private_note.message_id = association.message_id
                  )
                ORDER BY association.created_at DESC, association.id DESC
                LIMIT $2
           ) AS recent
           ORDER BY recent.created_at ASC, recent.id ASC"#,
    )
    .bind(thread_id)
    .bind(THREAD_HISTORY_LIMIT as i64)
    .fetch_all(pool)
    .await
    .map_err(AppError::from)?;

    rows.into_iter()
        .map(|row| {
            Ok(AgentHistoryMessage {
                access_level: crate::entities::access_level::AccessLevel::try_from(
                    row.access_level,
                )
                .map_err(|e| AppError::Internal(e.into()))?,
                role: MessageRole::from_str(&row.role)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                audience: MessageAudience::from_str(&row.audience)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                entry_kind: ThreadEntryKind::from_str(&row.entry_kind)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                author_display: display_name(row.author_label, row.author_subject),
                subject: row.subject,
                body: row.clean_text_body,
            })
        })
        .collect()
}

/// The same rule [`AuthorView::display`] applies, for the projections that carry only the name.
fn display_name(label: String, handle: Option<String>) -> String {
    match label.trim() {
        "" => handle.unwrap_or_else(|| "Unknown".to_string()),
        _ => label,
    }
}

#[derive(sqlx::FromRow, Debug)]
struct EmailReplyContextDb {
    canonical_id: Uuid,
    author_transport: Option<String>,
    author_subject: Option<String>,
    rfc_message_id: Option<String>,
    references_list: Option<Vec<String>>,
    cc: Vec<String>,
}

/// What the mail renderer needs to answer the newest message in a thread.
///
/// The only projection that joins `email_message_metadata`, and it returns `None` fields rather
/// than fabricating them: a thread whose newest turn arrived over a transport with no headers has
/// no `Message-ID` to reply to, and the caller has to decide what to do about that.
pub(super) async fn latest_email_reply_context(
    pool: &PgPool,
    thread_id: Uuid,
) -> AppResult<Option<EmailReplyContext>> {
    let row = sqlx::query_as::<_, EmailReplyContextDb>(
        r#"SELECT message.id AS canonical_id,
                  author_identity.transport AS author_transport,
                  author_identity.subject AS author_subject,
                  email.rfc_message_id,
                  email.references_list,
                  COALESCE((
                      SELECT array_agg(identity.subject ORDER BY participant.position)
                        FROM message_participants AS participant
                        JOIN participant_identities AS identity
                          ON (identity.company_id, identity.id) =
                             (participant.company_id, participant.participant_identity_id)
                       WHERE participant.company_id = message.company_id
                         AND participant.message_id = message.id
                         AND participant.kind = 'cc'
                         AND identity.transport = 'email'
                  ), ARRAY[]::text[]) AS cc
             FROM thread_messages AS association
             JOIN messages AS message
               ON (message.company_id, message.id) =
                  (association.company_id, association.message_id)
             LEFT JOIN participant_identities AS author_identity
               ON (author_identity.company_id, author_identity.id) =
                  (message.company_id, message.authored_identity_id)
            LEFT JOIN email_message_metadata AS email
              ON (email.company_id, email.message_id) = (message.company_id, message.id)
            WHERE association.thread_id = $1
            ORDER BY association.created_at DESC, association.id DESC
            LIMIT 1"#,
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
    .map_err(AppError::from)?;

    Ok(row.map(email_reply_context))
}

/// Find the external inbound turn a human completion is answering. Internal quiet context and
/// agent messages may be newer in the canonical thread, but neither supplies a customer address
/// and neither may redirect the final response.
pub(super) async fn latest_replyable_email_context(
    pool: &PgPool,
    thread_id: Uuid,
) -> AppResult<Option<EmailReplyContext>> {
    let row = sqlx::query_as::<_, EmailReplyContextDb>(
        r#"SELECT message.id AS canonical_id,
                  author_identity.transport AS author_transport,
                  author_identity.subject AS author_subject,
                  email.rfc_message_id,
                  email.references_list,
                  COALESCE((
                      SELECT array_agg(identity.subject ORDER BY participant.position)
                        FROM message_participants AS participant
                        JOIN participant_identities AS identity
                          ON (identity.company_id, identity.id) =
                             (participant.company_id, participant.participant_identity_id)
                       WHERE participant.company_id = message.company_id
                         AND participant.message_id = message.id
                         AND participant.kind = 'cc'
                         AND identity.transport = 'email'
                  ), ARRAY[]::text[]) AS cc
             FROM thread_messages AS association
             JOIN messages AS message
               ON (message.company_id, message.id) =
                  (association.company_id, association.message_id)
             JOIN participant_identities AS author_identity
               ON (author_identity.company_id, author_identity.id) =
                  (message.company_id, message.authored_identity_id)
              AND author_identity.transport = 'email'
             JOIN email_message_metadata AS email
               ON (email.company_id, email.message_id) = (message.company_id, message.id)
            WHERE association.thread_id = $1
              AND message.direction = 'inbound'
              AND message.audience = 'external_conversation'
              AND association.entry_kind = 'conversation'
            ORDER BY association.created_at DESC, association.id DESC
            LIMIT 1"#,
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
    .map_err(AppError::from)?;

    Ok(row.map(email_reply_context))
}

fn email_reply_context(row: EmailReplyContextDb) -> EmailReplyContext {
    let author_email = row
        .author_subject
        .filter(|_| row.author_transport.as_deref() == Some(TransportKind::Email.as_str()))
        .map(EmailAddress::from);

    EmailReplyContext {
        canonical_id: CanonicalMessageId::new(row.canonical_id),
        author_email,
        rfc_message_id: row.rfc_message_id.map(MessageId::from),
        references: row
            .references_list
            .unwrap_or_default()
            .into_iter()
            .map(MessageId::from)
            .collect(),
        cc: row.cc.into_iter().map(EmailAddress::from).collect(),
    }
}

/// The newest RFC Message-ID in a thread, looking back past turns with no email headers.
pub(super) async fn latest_thread_rfc_message_id(
    pool: &PgPool,
    thread_id: Uuid,
) -> AppResult<Option<MessageId>> {
    let row: Option<String> = sqlx::query_scalar(
        r#"SELECT email.rfc_message_id
             FROM thread_messages AS association
             JOIN email_message_metadata AS email
               ON (email.company_id, email.message_id) =
                  (association.company_id, association.message_id)
            WHERE association.thread_id = $1
              AND email.rfc_message_id IS NOT NULL
            ORDER BY association.created_at DESC, association.id DESC
            LIMIT 1"#,
    )
    .bind(thread_id)
    .fetch_optional(pool)
    .await
    .map_err(AppError::from)?;

    Ok(row.map(MessageId::from))
}

#[derive(sqlx::FromRow, Debug)]
struct MessageAuditDb {
    access_level: i16,
    id: Uuid,
    canonical_id: Uuid,
    company_id: Uuid,
    thread_id: Uuid,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    #[sqlx(flatten)]
    author: AuthorDb,
    direction: String,
    role: String,
    audience: String,
    entry_kind: String,
    correlation_id: Uuid,
    external_keys: Value,
    created_at: DateTime<Utc>,
}

#[derive(serde::Deserialize)]
struct ExternalKeyRow {
    binding_id: Uuid,
    transport: String,
    key: String,
}

/// One message with the provider keys that reach it, for an authorized diagnostic pane.
///
/// Tenant-scoped by `company_id` in the predicate rather than by whatever the caller believed:
/// this is the read that would otherwise let a guessed association id return another company's
/// correlation trail.
pub(super) async fn get_message_audit(
    pool: &PgPool,
    company_id: Uuid,
    association_id: Uuid,
) -> AppResult<Option<MessageAuditView>> {
    let query = format!(
        r#"
    SELECT association.id,
           message.id AS canonical_id,
           message.company_id,
           association.thread_id,
           association.channel_id,
           association.principal_id,
{AUTHOR_COLUMNS},
           message.direction,
           message.role,
           message.audience,
           message.access_level::smallint AS access_level,
           association.entry_kind,
           message.correlation_id,
           association.created_at,
           COALESCE((
               SELECT jsonb_agg(jsonb_build_object(
                          'binding_id', external.binding_id,
                          'transport', binding.transport,
                          'key', external.external_message_key)
                      ORDER BY external.created_at, external.id)
                 FROM external_messages AS external
                 JOIN channel_bindings AS binding
                   ON (binding.company_id, binding.id) =
                      (external.company_id, external.binding_id)
                WHERE external.company_id = message.company_id
                  AND external.message_id = message.id
           ), '[]'::jsonb) AS external_keys
    FROM thread_messages AS association
{AUTHOR_JOINS}
    WHERE association.id = $1 AND association.company_id = $2"#
    );

    let Some(db) = sqlx::query_as::<_, MessageAuditDb>(&query)
        .bind(association_id)
        .bind(company_id)
        .fetch_optional(pool)
        .await
        .map_err(AppError::from)?
    else {
        return Ok(None);
    };

    let rows: Vec<ExternalKeyRow> = serde_json::from_value(db.external_keys).map_err(|error| {
        AppError::Internal(format!("Unreadable external message keys: {error}"))
    })?;
    let mut external_keys = Vec::with_capacity(rows.len());
    for row in rows {
        external_keys.push(ExternalMessageRef {
            binding_id: ChannelBindingId::new(row.binding_id),
            transport: transport_kind(&row.transport)?,
            key: ExternalMessageKey::parse(row.key).map_err(|error| {
                AppError::Internal(format!("Stored provider key is unusable: {error}"))
            })?,
        });
    }

    Ok(Some(MessageAuditView {
        access_level: crate::entities::access_level::AccessLevel::try_from(db.access_level)
            .map_err(|e| AppError::Internal(e.into()))?,
        id: db.id,
        canonical_id: CanonicalMessageId::new(db.canonical_id),
        company_id: db.company_id,
        thread_id: db.thread_id,
        target: crate::entities::address::AddressTarget::from_parts(
            db.channel_id,
            db.principal_id
                .map(crate::entities::transport::PrincipalId::new),
        )
        .ok_or_else(|| AppError::Internal("Invalid message audit target".into()))?,
        author: db.author.try_into()?,
        direction: MessageDirection::from_str(&db.direction)
            .map_err(|error| AppError::Internal(error.to_string()))?,
        role: MessageRole::from_str(&db.role)
            .map_err(|error| AppError::Internal(error.to_string()))?,
        audience: MessageAudience::from_str(&db.audience)
            .map_err(|error| AppError::Internal(error.to_string()))?,
        entry_kind: ThreadEntryKind::from_str(&db.entry_kind)
            .map_err(|error| AppError::Internal(error.to_string()))?,
        correlation_id: CorrelationId::from(db.correlation_id),
        external_keys,
        created_at: db.created_at,
    }))
}
