//! The canonical commit operand, scoped publication and immutable binding selection.
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            dispatch::MeetingActor,
            publication::{
                BindingOutcome, BindingSelection, CanonicalPublication, MeetingPublicationStore,
                PLACEHOLDER, PublicationClaim, PublicationPolicy, PublicationWork,
            },
        },
        ports::thread::qualified_email_identity,
        transport::{
            InboundCommitOutcome, InboundCommitRequest, MessageDisposition, ReplyDelivery,
            ThreadPrincipalReference, ThreadTarget, lease::WorkerId,
        },
    },
    domain::workflow::{BindingRevision, CompanyId, WorkflowBindingId},
    entities::{
        access_level::AccessLevel,
        meeting::{MeetingJobId, MeetingSessionId, ScopedMeeting},
        message::AttachmentMetadata,
        transport::PrincipalId,
        value_objects::ObjectKey,
    },
};

use super::{
    admission::{authorize_target, authorized_tx, hidden, inherit_thread_level_on, session_target},
    leases::{LeaseColumns, retry_delay},
};

const MAX_PUBLICATION_ATTEMPTS: i32 = 16;
const PUBLICATION_EXHAUSTED: &str = "publication_retry_exhausted";

#[derive(sqlx::FromRow)]
struct PublicationJob {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    meeting_session_id: Uuid,
    generation: i64,
}

#[derive(sqlx::FromRow)]
struct SourceRow {
    requested_by_user_id: Uuid,
    requester_principal_id: Uuid,
    email: String,
    channel_id: Uuid,
    thread_id: Option<Uuid>,
    manifest_id: Uuid,
    attachment_id: Uuid,
    object_key: String,
    sha256: Vec<u8>,
    byte_len: i64,
    message_exists: bool,
}

impl SourceRow {
    fn attachment(&self) -> AppResult<AttachmentMetadata> {
        let size = self.byte_len.try_into().map_err(|_| hidden())?;
        let hash = self
            .sha256
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(AttachmentMetadata {
            filename: "transcript.md".into(),
            content_type: "text/markdown".into(),
            sha256_hash: hash,
            size_bytes: size,
            storage_key: Some(ObjectKey::new(self.object_key.clone())),
            source: None,
        })
    }
}

async fn load_source(db: &mut PgConnection, claim: PublicationClaim) -> AppResult<SourceRow> {
    sqlx::query_as("SELECT session.requested_by_user_id,requester.id AS requester_principal_id,
        account.email::text,session.channel_id,session.thread_id,
        manifest.id AS manifest_id,object.id AS attachment_id,object.object_key,object.sha256,object.byte_len,
        EXISTS(SELECT 1 FROM meeting_publications AS publication WHERE
            (publication.company_id,publication.meeting_session_id,publication.generation)=(session.company_id,session.id,session.generation)) AS message_exists
        FROM meeting_sessions AS session JOIN users AS account ON account.id=session.requested_by_user_id
        JOIN principals AS requester ON (requester.company_id,requester.user_id)=(session.company_id,account.id)
        JOIN meeting_manifests AS manifest ON (manifest.company_id,manifest.meeting_session_id,manifest.id)=(session.company_id,session.id,session.manifest_id)
        JOIN meeting_manifest_entries AS entry ON (entry.company_id,entry.meeting_session_id,entry.manifest_id)=(session.company_id,session.id,manifest.id)
        JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=(entry.company_id,entry.meeting_session_id,entry.object_attempt_id)
        WHERE (session.company_id,session.id,session.generation)=($1,$2,$3) AND session.status='completed'
          AND session.visibility='channel_shared' AND session.deletion_requested_at IS NULL
          AND entry.kind='transcript_markdown' AND object.kind=entry.kind AND object.state='verified'")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
        .fetch_optional(db).await?.ok_or_else(hidden)
}

async fn live_job(tx: &mut PgConnection, claim: PublicationClaim) -> AppResult<Option<i32>> {
    Ok(sqlx::query_scalar("SELECT attempts FROM meeting_jobs WHERE
        (company_id,meeting_session_id,generation,id,lease_owner,lease_execution)=($1,$2,$3,$4,$5,$6)
        AND action='publish' AND state='leased' AND lease_expires_at>clock_timestamp() FOR UPDATE")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation).bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).fetch_optional(tx).await?)
}

async fn open_publication(
    p: &PostgresPersistence,
    canonical: CanonicalPublication,
) -> AppResult<(Transaction<'_, Postgres>, SourceRow, AccessLevel)> {
    let claim = canonical.claim;
    let actor = MeetingActor {
        company: claim.meeting.company,
        user: canonical.actor,
    };
    let (mut tx, authority) = authorized_tx(p, actor, Some(canonical.channel)).await?;
    let locked: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM meeting_sessions WHERE (company_id,id,generation)=($1,$2,$3)
        AND status='completed' AND deletion_requested_at IS NULL FOR UPDATE",
    )
    .bind(claim.meeting.company.as_uuid())
    .bind(claim.meeting.session.as_uuid())
    .bind(claim.generation)
    .fetch_optional(&mut *tx)
    .await?;
    if locked.is_none() || live_job(&mut tx, claim).await?.is_none() {
        return Err(hidden());
    }
    let row = load_source(&mut tx, claim).await?;
    if (
        row.manifest_id,
        row.requested_by_user_id,
        row.channel_id,
        row.thread_id,
    ) != (
        canonical.manifest,
        canonical.actor,
        canonical.channel,
        canonical.thread,
    ) {
        return Err(AppError::Conflict(
            "Meeting publication scope changed.".into(),
        ));
    }
    let target = session_target(&mut tx, claim.meeting).await?.target()?;
    if let Some(thread) = target.thread_id {
        let exact: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM threads
            WHERE (company_id,channel_id,id)=($1,$2,$3) FOR UPDATE",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(canonical.channel)
        .bind(thread)
        .fetch_optional(&mut *tx)
        .await?;
        if exact.is_none() {
            return Err(hidden());
        }
    }
    let target = inherit_thread_level_on(&mut tx, actor, target).await?;
    authorize_target(&mut tx, actor, authority, target).await?;
    Ok((tx, row, target.access_level))
}

pub(in crate::adapters::persistence) struct PublicationCommit<'a> {
    pub tx: Transaction<'a, Postgres>,
    pub level: AccessLevel,
    pub principal: PrincipalId,
    attachment_id: Uuid,
    digest: [u8; 32],
}

pub(in crate::adapters::persistence) async fn publication_transaction<'a>(
    p: &'a PostgresPersistence,
    request: &InboundCommitRequest,
    canonical: CanonicalPublication,
) -> AppResult<PublicationCommit<'a>> {
    let (tx, row, level) = open_publication(p, canonical).await?;
    let principal = PrincipalId::new(row.requester_principal_id);
    let disposition = request.envelope.directives.disposition;
    let association = request.associations.first();
    let expected = canonical
        .thread
        .map(ThreadTarget::Existing)
        .unwrap_or_else(|| ThreadTarget::Create {
            subject: PLACEHOLDER.to_owned(),
        });
    if request.company_id != canonical.claim.meeting.company.as_uuid()
        || request.associations.len() != 1
        || !association.is_some_and(|association| {
            association.address_target.desk_id() == Some(canonical.channel)
                && association.target == expected
                && association
                    .principals
                    .iter()
                    .all(|party| party.reference == ThreadPrincipalReference::Known(principal))
        })
        || disposition != MessageDisposition::FileOnly
        || request.reply_delivery != ReplyDelivery::InAppOnly
        || request.admissible
        || !request.deliveries.is_empty()
        || request.claimed_event.is_some()
        || request.envelope.author != qualified_email_identity(row.email.clone())?
        || !request.envelope.directives.mentions.is_empty()
        || request.envelope.directives.source_target.is_some()
        || request.envelope.content.subject() != PLACEHOLDER
        || request.envelope.content.body_text() != PLACEHOLDER
        || &*request.envelope.attachments != &[row.attachment()?]
    {
        return Err(hidden());
    }
    let encoded = serde_json::to_vec(&(
        request.company_id,
        canonical.claim.meeting.session.as_uuid(),
        canonical.claim.generation,
        canonical.manifest,
        canonical.channel,
        canonical.thread,
        i16::from(level),
        row.attachment_id,
        &row.sha256,
    ))
    .map_err(|_| hidden())?;
    Ok(PublicationCommit {
        tx,
        level,
        principal,
        attachment_id: row.attachment_id,
        digest: Sha256::digest(encoded).into(),
    })
}

pub(in crate::adapters::persistence) async fn finish_canonical_publication(
    commit: &mut PublicationCommit<'_>,
    canonical: CanonicalPublication,
    outcome: &InboundCommitOutcome,
) -> AppResult<()> {
    let claim = canonical.claim;
    let (company, meeting) = (
        claim.meeting.company.as_uuid(),
        claim.meeting.session.as_uuid(),
    );
    if live_job(&mut commit.tx, claim).await?.is_none() {
        return Err(hidden());
    }
    let [thread] = outcome.thread_ids.as_slice() else {
        return Err(hidden());
    };
    let inserted=sqlx::query("INSERT INTO meeting_publications(company_id,meeting_session_id,generation,manifest_id,channel_id,target_thread_id,
         thread_id,message_id,attachment_attempt_id,access_level,intent_sha256)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT(company_id,meeting_session_id,generation) DO NOTHING")
        .bind(company).bind(meeting).bind(claim.generation).bind(canonical.manifest).bind(canonical.channel).bind(canonical.thread)
        .bind(thread).bind(outcome.message_id.as_uuid()).bind(commit.attachment_id).bind(i16::from(commit.level))
        .bind(commit.digest.as_slice()).execute(&mut *commit.tx).await?.rows_affected();
    if inserted == 0 {
        let exact: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_publications WHERE
            (company_id,meeting_session_id,generation,message_id,intent_sha256)=($1,$2,$3,$4,$5))",
        )
        .bind(company)
        .bind(meeting)
        .bind(claim.generation)
        .bind(outcome.message_id.as_uuid())
        .bind(commit.digest.as_slice())
        .fetch_one(&mut *commit.tx)
        .await?;
        if !exact {
            return Err(AppError::Conflict(
                "Meeting publication replay differs from its receipt.".into(),
            ));
        }
        return Ok(());
    }
    let count=sqlx::query("INSERT INTO meeting_publication_bindings(company_id,meeting_session_id,generation,binding_id,binding_revision,
         binding_state_revision,trigger_revision,run_as_user_id,state,reason)
        SELECT binding.company_id,$2,$3,binding.id,binding.configuration_revision,binding.state_revision,trigger.revision,revision.run_as_user_id,
            CASE WHEN $6 THEN 'refused' ELSE 'pending' END,CASE WHEN $6 THEN 'meeting_policy_denied' END
        FROM workflow_bindings AS binding JOIN workflow_binding_revisions AS revision
          ON (revision.company_id,revision.binding_id,revision.revision)=(binding.company_id,binding.id,binding.configuration_revision)
        JOIN workflow_meeting_triggers AS trigger ON (trigger.company_id,trigger.binding_id)=(binding.company_id,binding.id)
        WHERE (binding.company_id,binding.channel_id)=($1,$4) AND binding.active AND trigger.enabled
          AND (binding.thread_id IS NULL OR binding.thread_id=$5)
        ORDER BY binding.id LIMIT 9 FOR SHARE OF binding,trigger")
        .bind(company).bind(meeting).bind(claim.generation).bind(canonical.channel).bind(thread)
        .bind(canonical.policy==PublicationPolicy::Denied).execute(&mut *commit.tx).await?.rows_affected();
    if count > 8 {
        return Err(AppError::Conflict(
            "Meeting binding capacity exceeded.".into(),
        ));
    }
    Ok(())
}

#[async_trait]
impl MeetingPublicationStore for PostgresPersistence {
    async fn claim_publication(&self, worker: WorkerId) -> AppResult<Option<PublicationClaim>> {
        let mut tx = self.pool.begin().await?;
        let expired: Vec<ExpiredPublication> = sqlx::query_as(
            "SELECT job.id,job.company_id,job.meeting_session_id,job.generation FROM meeting_jobs AS job
             JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
                (job.company_id,job.meeting_session_id,job.generation)
             WHERE job.action='publish' AND job.state='leased' AND job.attempts >= $1
               AND job.lease_expires_at<=clock_timestamp()
               AND session.status='completed' AND session.deletion_requested_at IS NULL
             ORDER BY job.lease_expires_at,job.id LIMIT 32 FOR UPDATE OF job SKIP LOCKED",
        ).bind(MAX_PUBLICATION_ATTEMPTS).fetch_all(&mut *tx).await?;
        for expired in expired {
            expired.settle(&mut tx).await?;
        }
        let row:Option<PublicationJob>=sqlx::query_as("WITH next AS (
            SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
              ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
            WHERE action='publish' AND session.status='completed' AND session.visibility='channel_shared'
              AND session.deletion_requested_at IS NULL AND job.attempts<$2
              AND ((job.state='pending' AND job.available_at<=clock_timestamp()) OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
            ORDER BY job.available_at,job.id LIMIT 1 FOR UPDATE OF job SKIP LOCKED)
          UPDATE meeting_jobs AS job SET state='leased',attempts=job.attempts+1,lease_owner=$1,
            lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
          FROM next WHERE job.id=next.id RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation")
            .bind(worker.as_uuid()).bind(MAX_PUBLICATION_ATTEMPTS).fetch_optional(&mut *tx).await?;
        tx.commit().await?;
        Ok(row.map(|row| PublicationClaim {
            meeting: ScopedMeeting {
                company: CompanyId::new(row.lease.company_id),
                session: MeetingSessionId::new(row.meeting_session_id),
            },
            generation: row.generation,
            lease: row.lease.lease(MeetingJobId::new),
        }))
    }

    async fn prepare_publication(
        &self,
        claim: PublicationClaim,
        policy: PublicationPolicy,
    ) -> AppResult<PublicationWork> {
        let row = load_source(&mut *self.pool.acquire().await?, claim).await?;
        let canonical = CanonicalPublication {
            claim,
            manifest: row.manifest_id,
            actor: row.requested_by_user_id,
            channel: row.channel_id,
            thread: row.thread_id,
            policy,
        };
        let (tx, row, _) = open_publication(self, canonical).await?;
        let attachment = row.attachment()?;
        tx.commit().await?;
        Ok(PublicationWork {
            canonical,
            author_email: row.email,
            attachment,
            message_exists: row.message_exists,
        })
    }

    async fn pending_bindings(&self, claim: PublicationClaim) -> AppResult<Vec<BindingSelection>> {
        let mut tx = self.pool.begin().await?;
        if live_job(&mut tx, claim).await?.is_none() {
            return Err(hidden());
        }
        let rows:Vec<(Uuid,i64,Uuid,Uuid,Uuid,Uuid,Uuid)>=sqlx::query_as("SELECT binding.binding_id,binding.binding_revision,binding.run_as_user_id,
            publication.channel_id,publication.thread_id,publication.manifest_id,publication.message_id
          FROM meeting_publication_bindings AS binding JOIN meeting_publications AS publication USING(company_id,meeting_session_id,generation)
          JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=(binding.company_id,binding.meeting_session_id,binding.generation)
          WHERE (binding.company_id,binding.meeting_session_id,binding.generation)=($1,$2,$3) AND binding.state='pending'
            AND session.status='completed' AND session.deletion_requested_at IS NULL ORDER BY binding.binding_id LIMIT 8")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        rows.into_iter()
            .map(
                |(binding, revision, run_as, channel, thread, manifest, message)| {
                    Ok(BindingSelection {
                        claim,
                        binding: WorkflowBindingId::new(binding),
                        revision: BindingRevision::new(revision.try_into().map_err(|_| hidden())?)
                            .ok_or_else(hidden)?,
                        run_as,
                        channel,
                        thread,
                        manifest,
                        message,
                    })
                },
            )
            .collect()
    }

    async fn settle_binding(
        &self,
        selection: &BindingSelection,
        outcome: BindingOutcome,
    ) -> AppResult<()> {
        let (state, reason, run) = match outcome {
            BindingOutcome::Admitted(run) => ("admitted", None, Some(run.as_uuid())),
            BindingOutcome::Refused(reason) => ("refused", Some(reason), None),
            BindingOutcome::Retry(reason) => ("pending", Some(reason), None),
        };
        let claim = selection.claim;
        let mut tx = self.pool.begin().await?;
        if live_job(&mut tx, claim).await?.is_none() {
            return Ok(());
        }
        sqlx::query("UPDATE meeting_publication_bindings SET state=$5,reason=$6,run_id=$7
            WHERE (company_id,meeting_session_id,generation,binding_id)=($1,$2,$3,$4) AND state='pending'")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation).bind(selection.binding.as_uuid())
            .bind(state).bind(reason).bind(run).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn finish_publication(
        &self,
        claim: PublicationClaim,
        failed: Option<&'static str>,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        let Some(attempts) = live_job(&mut tx, claim).await? else {
            return Ok(());
        };
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_publication_bindings
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND state='pending')",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(claim.generation)
        .fetch_one(&mut *tx)
        .await?;
        let (state, code) = match failed {
            Some("publication_refused" | "publication_conflict") => ("failed", failed),
            _ if attempts >= MAX_PUBLICATION_ATTEMPTS && (pending || failed.is_some()) => {
                ("failed", Some(PUBLICATION_EXHAUSTED))
            }
            _ if pending || failed.is_some() => ("pending", failed),
            _ => ("done", None),
        };
        let changed=sqlx::query("UPDATE meeting_jobs SET state=$2,failure_code=$3,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
             available_at=clock_timestamp()+($4::bigint*interval '1 second') WHERE id=$1 AND lease_expires_at>clock_timestamp()")
            .bind(claim.lease.row.as_uuid()).bind(state).bind(code).bind(retry_delay(attempts,claim.lease.row.as_uuid(),2)).execute(&mut *tx).await?.rows_affected();
        if changed == 1 && state == "failed" {
            refuse_pending(
                &mut tx,
                claim.meeting.company.as_uuid(),
                claim.meeting.session.as_uuid(),
                claim.generation,
                code.unwrap_or(PUBLICATION_EXHAUSTED),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct ExpiredPublication {
    id: Uuid,
    company_id: Uuid,
    meeting_session_id: Uuid,
    generation: i64,
}

impl ExpiredPublication {
    async fn settle(&self, tx: &mut PgConnection) -> AppResult<()> {
        let complete: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_publications
                WHERE (company_id,meeting_session_id,generation)=($1,$2,$3))
              AND NOT EXISTS(SELECT 1 FROM meeting_publication_bindings
                WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND state='pending')",
        )
        .bind(self.company_id)
        .bind(self.meeting_session_id)
        .bind(self.generation)
        .fetch_one(&mut *tx)
        .await?;
        if !complete {
            refuse_pending(
                tx,
                self.company_id,
                self.meeting_session_id,
                self.generation,
                PUBLICATION_EXHAUSTED,
            )
            .await?;
        }
        let (state, reason) = if complete {
            ("done", None)
        } else {
            ("failed", Some(PUBLICATION_EXHAUSTED))
        };
        sqlx::query("UPDATE meeting_jobs SET state=$2,failure_code=$3,lease_owner=NULL,lease_execution=NULL,
            lease_expires_at=NULL WHERE id=$1")
            .bind(self.id).bind(state).bind(reason).execute(tx).await?;
        Ok(())
    }
}

async fn refuse_pending(
    db: &mut PgConnection,
    company: Uuid,
    meeting: Uuid,
    generation: i64,
    reason: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE meeting_publication_bindings SET state='refused',reason=$4
        WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND state='pending'",
    )
    .bind(company)
    .bind(meeting)
    .bind(generation)
    .bind(reason)
    .execute(db)
    .await?;
    Ok(())
}
