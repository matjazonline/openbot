//! Runtime consumption uses the actual live claim, filters by its ceiling, and commits the
//! observation with the content-level rise. It does not grant any human viewer access.
//! Reader of the run's frozen thread history for `context.history` (06-D6 A). One read in
//! the claim's transaction: the admission snapshot (`workflow_history_members`), with
//! internal notes excluded at capture; only the newest 256 members join their messages,
//! so a long thread never materializes bodies it cannot return.
use super::http::runtime;
use super::persistence_bound::{Attempt, End, WriteBound};
use super::*;
use crate::application::meetings::{
    transcript::{ExportDescriptor, ExportKind},
    transcription::ExportEntry,
};
use crate::application::workflow::{
    actions::ActionScope,
    history::{
        FrozenHistory, HistoryMessage, HistoryPublication, KIND, MAX_HISTORY_ITEMS,
        MAX_HISTORY_TEXT,
    },
    lease::{ClaimedWorkflow, LeasePolicy},
    polling::WorkflowStepKind,
};
use crate::entities::message::{MessageAudience, MessageRole, ThreadEntryKind};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::str::FromStr;

#[derive(sqlx::FromRow)]
struct HistoryRow {
    message_id: Uuid,
    access_level: i16,
    content_exact: Option<bool>,
    at: DateTime<Utc>,
    role: String,
    audience: String,
    entry_kind: String,
    author_label: String,
    author_subject: Option<String>,
    subject: String,
    body: String,
    transcript_object: Option<Uuid>,
    transcript_key: Option<String>,
    transcript_bytes: Option<i64>,
    transcript_digest: Option<Vec<u8>>,
    attachment_digest: Option<String>,
}

impl HistoryRow {
    fn message(self) -> AppResult<HistoryMessage> {
        let malformed = || AppError::BadRequest("Invalid stored workflow history".into());
        let meeting = match (
            self.transcript_object,
            self.transcript_key,
            self.transcript_bytes,
            self.transcript_digest,
            self.attachment_digest,
        ) {
            (Some(id), Some(key), Some(size), Some(digest), Some(attachment_sha256)) => {
                Some(HistoryPublication {
                    object: ExportEntry {
                        id,
                        key: crate::entities::value_objects::ObjectKey::new(key),
                        settled: true,
                        upload: None,
                        descriptor: ExportDescriptor {
                            kind: ExportKind::Json,
                            mime: "application/json".into(),
                            size: size.try_into().map_err(|_| malformed())?,
                            digest: digest.try_into().map_err(|_| malformed())?,
                        },
                    },
                    attachment_sha256,
                    truncated: false,
                })
            }
            (None, None, None, None, None) => None,
            _ => return Err(malformed()),
        };
        Ok(HistoryMessage {
            message_id: self.message_id,
            at: self.at,
            role: MessageRole::from_str(&self.role).map_err(|_| malformed())?,
            audience: MessageAudience::from_str(&self.audience).map_err(|_| malformed())?,
            entry_kind: ThreadEntryKind::from_str(&self.entry_kind).map_err(|_| malformed())?,
            // The legacy display rule: the label, else the identity handle.
            author: match self.author_label.trim() {
                "" => self.author_subject.unwrap_or_else(|| "Unknown".into()),
                _ => self.author_label,
            },
            subject: self.subject,
            body: self.body,
            meeting,
        })
    }
}

#[async_trait]
impl crate::application::workflow::history::WorkflowHistory for PostgresPersistence {
    async fn frozen_history(&self, claim: &ClaimedWorkflow) -> AppResult<FrozenHistory> {
        let policy = LeasePolicy::new(std::time::Duration::from_secs(6))?;
        let bound = WriteBound::within(
            "history.consume",
            policy,
            claim.window.expires.min(claim.window.run_deadline),
        );
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(&self.pool).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let result = consume_on(&mut tx, claim, &bound).await.map(End::Commit);
                bound.end(tx, result).await
            }))
            .await;
        match attempt {
            Attempt::Done(history) => Ok(history),
            Attempt::Failed(error) => Err(error),
            // A possibly committed rise grants neither history nor downstream execution.
            Attempt::Ambiguous => Err(bound.unresolved()),
        }
    }

    async fn confirm_history(&self, claim: &ClaimedWorkflow) -> AppResult<()> {
        let policy = LeasePolicy::new(std::time::Duration::from_secs(6))?;
        let bound = WriteBound::within(
            "history.confirm",
            policy,
            (tokio::time::Instant::now() + std::time::Duration::from_secs(6))
                .min(claim.window.run_deadline),
        );
        let attempt = bound
            .attempt(Box::pin(async {
                let mut conn = bound.acquire(&self.pool).await?;
                let mut tx = bound.begin(&mut conn).await?;
                let result = async {
                    if !lease::lock_fence(&mut tx, claim.fence, bound.server_timeout()).await? {
                        return Err(ownership_lost());
                    }
                    live(&mut tx, claim, &bound).await?;
                    Ok(End::Commit(()))
                }
                .await;
                bound.end(tx, result).await
            }))
            .await;
        match attempt {
            Attempt::Done(()) => Ok(()),
            Attempt::Failed(error) => Err(error),
            Attempt::Ambiguous => Err(bound.unresolved()),
        }
    }
}

async fn consume_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> AppResult<FrozenHistory> {
    let scope = claim.fence.scope;
    let facts = runtime::facts(
        tx,
        ActionScope {
            company: scope.company,
            run: scope.run,
            execution: scope.execution,
        },
    )
    .await?;
    if !lease::lock_fence(tx, claim.fence, bound.server_timeout()).await? {
        return Err(ownership_lost());
    }
    live(tx, claim, bound).await?;
    let inputs = runtime::frozen_inputs(tx, &facts, claim, &WorkflowStepKind(KIND.into())).await?;
    let max_tokens = inputs
        .get("max_tokens")
        .and_then(Value::as_u64)
        .ok_or_else(invalid)?;
    let eligible: i64 = sqlx::query_scalar(
        "SELECT eligible_count FROM workflow_history_snapshots WHERE company_id=$1 AND run_id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(0);
    let rows = read_rows(tx, scope).await?;
    let message_ids = rows.iter().map(|row| row.message_id).collect::<Vec<_>>();
    register_meeting_context(tx, scope, &message_ids).await?;
    let guarded: bool = sqlx::query_scalar("SELECT meeting_run_has_publication($1,$2)")
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
    let highest = rows
        .iter()
        .map(|row| {
            crate::entities::access_level::AccessLevel::try_from(row.access_level)
                .map_err(|_| invalid())
        })
        .collect::<AppResult<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or(crate::entities::access_level::AccessLevel::PUBLIC);
    // Every returned message counts, as for the level: human rows are conversational input,
    // and an inexact run's message carries its bit (E3).
    let mut exact = true;
    for row in &rows {
        exact &= super::knowledge::stored_message_exactness(&row.role, row.content_exact)?;
    }
    let history = FrozenHistory {
        max_tokens,
        eligible: u64::try_from(eligible).map_err(|_| invalid())?,
        guarded,
        newest: rows
            .into_iter()
            .map(HistoryRow::message)
            .collect::<AppResult<_>>()?,
    };
    super::knowledge::absorb_content_on(tx, scope.company, scope.run, highest, exact).await?;
    record_consumption(tx, claim, highest).await?;
    live(tx, claim, bound).await?;
    Ok(history)
}

async fn register_meeting_context(
    tx: &mut PgConnection,
    scope: crate::application::workflow::activation::ActivationRequest,
    messages: &[Uuid],
) -> AppResult<()> {
    sqlx::query("INSERT INTO workflow_run_meetings
        (company_id,run_id,meeting_session_id,publication_generation,publication_run_id)
        SELECT publication.company_id,run.lineage_root_run_id,publication.meeting_session_id,publication.generation,run.id
        FROM workflow_history_members AS member JOIN meeting_publications AS publication
          ON (publication.company_id,publication.message_id)=(member.company_id,member.message_id)
        JOIN workflow_runs AS run ON (run.company_id,run.id)=(member.company_id,member.run_id)
        WHERE (member.company_id,member.run_id)=($1,$2) AND member.message_id=ANY($3)
        UNION
        SELECT dependency.company_id,run.lineage_root_run_id,dependency.meeting_session_id,
            dependency.publication_generation,dependency.publication_run_id
        FROM workflow_history_members AS member
        JOIN workflow_runs AS run ON (run.company_id,run.id)=(member.company_id,member.run_id)
        JOIN workflow_message_producer_seals AS producer ON (producer.company_id,producer.message_id)=(member.company_id,member.message_id)
        JOIN workflow_runs AS producing ON (producing.company_id,producing.id)=(producer.company_id,producer.producer_run_id)
        JOIN workflow_run_meetings AS dependency ON dependency.company_id=producing.company_id
           AND dependency.run_id IN (producing.id,producing.lineage_root_run_id)
        WHERE (member.company_id,member.run_id)=($1,$2) AND member.message_id=ANY($3)
        ON CONFLICT DO NOTHING")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(messages).execute(tx).await?;
    Ok(())
}

async fn read_rows(
    tx: &mut Transaction<'_, Postgres>,
    scope: crate::application::workflow::activation::ActivationRequest,
) -> AppResult<Vec<HistoryRow>> {
    // Cut one character past the bound to mark truncation without unbounded bodies.
    let rows = sqlx::query_as(
            "SELECT newest.message_id, message.access_level::smallint AS access_level, message.content_exact, association.created_at AS at, message.role, message.audience, \
                    association.entry_kind, author.display_label AS author_label, \
                    author_identity.subject AS author_subject, \
                    left(message.subject, $3) AS subject, left(COALESCE(meeting_publication_header(message.company_id,message.id),message.clean_text_body), $3) AS body,
                    transcript.object_id AS transcript_object,transcript.object_key AS transcript_key,
                    transcript.byte_len AS transcript_bytes,transcript.sha256 AS transcript_digest,
                    transcript.attachment_digest \
               FROM (SELECT * FROM workflow_history_members WHERE company_id=$1 AND run_id=$2 \
                     ORDER BY ordinal DESC LIMIT $4) AS newest \
               JOIN thread_messages AS association \
                 ON (association.company_id, association.channel_id, association.thread_id, association.message_id) = \
                    ($1, newest.channel_id, newest.thread_id, newest.message_id) \
               JOIN messages AS message \
                 ON (message.company_id, message.id) = ($1, newest.message_id) \
               JOIN principals AS author \
                 ON (author.company_id, author.id) = (message.company_id, message.author_principal_id) \
               LEFT JOIN participant_identities AS author_identity \
                 ON (author_identity.company_id, author_identity.id) = (message.company_id, message.authored_identity_id) \
               LEFT JOIN LATERAL (
                 SELECT object.id AS object_id,object.object_key,object.byte_len,object.sha256,
                        encode(attachment.sha256,'hex') AS attachment_digest
                 FROM meeting_publications AS publication JOIN meeting_manifest_entries AS entry
                   ON (entry.company_id,entry.meeting_session_id,entry.manifest_id)=
                      (publication.company_id,publication.meeting_session_id,publication.manifest_id)
                 JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=
                      (entry.company_id,entry.meeting_session_id,entry.object_attempt_id)
                 JOIN meeting_objects AS attachment ON (attachment.company_id,attachment.meeting_session_id,attachment.id)=
                      (publication.company_id,publication.meeting_session_id,publication.attachment_attempt_id)
                 WHERE (publication.company_id,publication.message_id)=($1,newest.message_id)
                   AND entry.kind='transcript_json' AND object.kind=entry.kind
                   AND object.state='verified' AND object.write_settled_at IS NOT NULL
                   AND attachment.state='verified' AND attachment.write_settled_at IS NOT NULL
               ) AS transcript ON true
              WHERE NOT EXISTS (SELECT 1 FROM meeting_publications AS publication JOIN workflow_runs AS run
                  ON (run.company_id,run.id)=(publication.company_id,$2)
                  WHERE (publication.company_id,publication.message_id)=($1,newest.message_id)
                  AND NOT meeting_publication_reader(publication.company_id,publication.meeting_session_id,publication.generation,run.actor_id))
                AND NOT EXISTS (SELECT 1 FROM workflow_message_producer_seals AS producer JOIN workflow_runs AS run
                    ON (run.company_id,run.id)=(producer.company_id,$2)
                    WHERE (producer.company_id,producer.message_id)=($1,newest.message_id)
                        AND NOT meeting_run_publications_live(producer.company_id,producer.producer_run_id,run.actor_id))
              ORDER BY newest.ordinal DESC",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(MAX_HISTORY_TEXT as i32 + 1)
        .bind(MAX_HISTORY_ITEMS as i64)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows)
}

async fn live(tx: &mut PgConnection, claim: &ClaimedWorkflow, bound: &WriteBound) -> AppResult<()> {
    if lease::live_window(tx, claim.fence, bound.started())
        .await?
        .is_none()
    {
        return Err(ownership_lost());
    }
    Ok(())
}

fn ownership_lost() -> AppError {
    AppError::Execution(crate::app_error::ExecutionFailure::OwnershipLost)
}

async fn record_consumption(
    tx: &mut PgConnection,
    claim: &ClaimedWorkflow,
    highest: crate::entities::access_level::AccessLevel,
) -> AppResult<()> {
    let fence = claim.fence;
    let scope = fence.scope;
    // An identical replay still schedules the deferred live-fence check at COMMIT.
    sqlx::query("INSERT INTO workflow_history_consumptions
        (company_id,run_id,execution_id,job_id,attempt_number,execution_generation,worker_id,content_level)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
        ON CONFLICT (company_id,run_id,execution_id,job_id,attempt_number)
        DO UPDATE SET content_level=EXCLUDED.content_level")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(scope.job.0).bind(fence.attempt.0).bind(fence.generation.0).bind(fence.worker.0)
        .bind(highest.as_i16()).execute(tx).await?;
    Ok(())
}
