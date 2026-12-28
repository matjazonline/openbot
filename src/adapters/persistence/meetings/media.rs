//! The completion lease, scoped media inputs and private export transaction.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        PostgresPersistence,
        credentials::{CredentialContext, envelope::MeetingCredentialSlot},
    },
    app_error::{AppError, AppResult},
    application::{
        meetings::{
            dispatch::MeetingActor,
            in_person::{CHUNK_BYTES, CHUNK_COUNT, VerifiedChunk},
            ports::{AudioContentType, ProviderSessionHandle, STT_AUDIO_LIMIT},
            transcript::{ExportDescriptor, ExportKind, TranscriptIdentity, TranscriptSummary},
            transcription::{
                ExportCandidate, ExportCleanupClaim, ExportEntry, MediaAction, MediaClaim,
                MediaClaimPosition, MediaFailure, MediaInput, MediaWork, MeetingMediaStore,
                SealedAudio, SttDestination,
            },
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::{
        meeting::{
            MeetingJobId, MeetingPlatform, MeetingProviderAccountId, MeetingSessionId,
            MeetingSource, ScopedMeeting,
        },
        value_objects::ObjectKey,
    },
};

use super::{
    admission::{SettingsRow, hidden, lock_settings, requester_tx},
    leases::{LeaseColumns, lock_company_custody, retry_delay},
    transitions::{MeetingAuditActor, enqueue, set_meeting_audit_actor_on},
};

const MAX_MEDIA_ATTEMPTS: i32 = 6;
pub(super) const MAX_MEDIA_COMPANY_SCAN: usize = 32;
const MAX_EXPORT_CLEANUP_ATTEMPTS: i32 = 16;

#[derive(sqlx::FromRow)]
struct MediaJobRow {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    meeting_session_id: Uuid,
    generation: i64,
    action: String,
}

impl MediaJobRow {
    fn claim(self) -> MediaClaim {
        MediaClaim {
            meeting: ScopedMeeting {
                company: CompanyId::new(self.lease.company_id),
                session: MeetingSessionId::new(self.meeting_session_id),
            },
            generation: self.generation,
            action: if self.action == "retrieve_transcript" {
                MediaAction::Retrieve
            } else {
                MediaAction::Transcribe
            },
            lease: self.lease.lease(MeetingJobId::new),
        }
    }
}

#[derive(sqlx::FromRow)]
struct MediaSession {
    source: String,
    platform: Option<String>,
    meeting_title: String,
    capture_source_epoch: i64,
    provider_account_id: Option<Uuid>,
    provider_session_id: Option<Uuid>,
    provider_capture_ended_at: Option<DateTime<Utc>>,
    consent_confirmed_by_user_id: Uuid,
    requested_by_user_id: Uuid,
}

impl MediaSession {
    fn current(&self, action: MediaAction, settings: &SettingsRow) -> bool {
        if self.consent_confirmed_by_user_id != self.requested_by_user_id {
            return false;
        }
        match action {
            MediaAction::Retrieve => {
                self.source == "remote_bot"
                    && settings.remote_session_enabled(self.capture_source_epoch)
                    && self.provider_capture_ended_at.is_some()
                    && self.provider_account_id == settings.provider_account_id
            }
            MediaAction::Transcribe => {
                self.source == "in_person"
                    && settings.recording_session_enabled(self.capture_source_epoch)
            }
        }
    }

    fn identity(
        self,
        meeting: ScopedMeeting,
        duration_ms: Option<u64>,
    ) -> AppResult<TranscriptIdentity> {
        let source = match self.source.as_str() {
            "remote_bot" => MeetingSource::RemoteBot,
            "in_person" => MeetingSource::InPerson,
            _ => return Err(integrity()),
        };
        let platform = match self.platform.as_deref() {
            None => None,
            Some("zoom") => Some(MeetingPlatform::Zoom),
            Some("google_meet") => Some(MeetingPlatform::GoogleMeet),
            Some("microsoft_teams") => Some(MeetingPlatform::MicrosoftTeams),
            _ => return Err(integrity()),
        };
        Ok(TranscriptIdentity {
            session: meeting.session,
            source,
            platform,
            title: self.meeting_title,
            measured_duration_ms: duration_ms,
        })
    }
}

fn integrity() -> AppError {
    AppError::BadRequest("Meeting media failed integrity validation.".into())
}

#[async_trait]
impl MeetingMediaStore for PostgresPersistence {
    async fn claim_media(
        &self,
        worker: WorkerId,
        after: &mut Option<MediaClaimPosition>,
    ) -> AppResult<Option<MediaClaim>> {
        use crate::adapters::persistence::company_invite::authority;
        if let Err(error) = retire_one_media(self, worker).await
            && !authority::is_busy(&error)
        {
            return Err(error);
        }
        for _ in 0..MAX_MEDIA_COMPANY_SCAN {
            let mut tx = self.pool.begin().await?;
            let candidate: Option<(Uuid, Option<DateTime<Utc>>)> = sqlx::query_as(
            "SELECT settings.company_id,settings.last_media_claim_at
             FROM company_meeting_settings AS settings
             WHERE ($2::uuid IS NULL OR
                 (COALESCE(settings.last_media_claim_at,'-infinity'::timestamptz),settings.company_id)
                 >(COALESCE($3::timestamptz,'-infinity'::timestamptz),$2))
             AND NOT EXISTS (SELECT 1 FROM meeting_jobs AS job WHERE job.company_id=settings.company_id
                 AND job.action IN ('retrieve_transcript','transcribe_audio') AND job.state='leased'
                 AND job.lease_expires_at>clock_timestamp())
             AND EXISTS (SELECT 1 FROM meeting_jobs AS job JOIN meeting_sessions AS session
                 ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
                 WHERE job.company_id=settings.company_id AND job.action IN ('retrieve_transcript','transcribe_audio')
                   AND session.status='transcribing' AND session.deletion_requested_at IS NULL
                   AND job.attempts<$1 AND job.created_at+interval '10 minutes'>clock_timestamp()
                   AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                        OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp())))
             ORDER BY settings.last_media_claim_at NULLS FIRST,settings.company_id
             LIMIT 1 FOR UPDATE OF settings SKIP LOCKED",
        ).bind(MAX_MEDIA_ATTEMPTS)
            .bind(after.map(|position| position.company.as_uuid()))
            .bind(after.and_then(|position| position.last_admitted_at))
            .fetch_optional(&mut *tx).await?;
            let Some((company, last_admitted_at)) = candidate else {
                *after = None;
                return Ok(None);
            };
            // The second statement sees any claim committed before we acquired the company lock.
            let job: Option<MediaJobRow> = sqlx::query_as(
            "WITH candidate AS (
                SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
                    ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
                WHERE job.company_id=$1 AND job.action IN ('retrieve_transcript','transcribe_audio')
                  AND session.status='transcribing' AND session.deletion_requested_at IS NULL
                  AND job.attempts<$3 AND job.created_at+interval '10 minutes'>clock_timestamp()
                  AND NOT EXISTS (SELECT 1 FROM meeting_jobs AS held WHERE held.company_id=$1
                    AND held.action IN ('retrieve_transcript','transcribe_audio') AND held.state='leased'
                    AND held.lease_expires_at>clock_timestamp())
                  AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                       OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
                ORDER BY CASE WHEN job.state='leased' THEN job.lease_expires_at ELSE job.available_at END,job.id
                LIMIT 1 FOR UPDATE OF job SKIP LOCKED
             ) UPDATE meeting_jobs AS job SET state='leased',attempts=job.attempts+1,lease_owner=$2,
                 lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '30 seconds'
               FROM candidate WHERE job.id=candidate.id
               RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
                         job.meeting_session_id,job.generation,job.action",
        ).bind(company).bind(worker.as_uuid()).bind(MAX_MEDIA_ATTEMPTS).fetch_optional(&mut *tx).await?;
            if let Some(job) = job {
                sqlx::query("UPDATE company_meeting_settings SET last_media_claim_at=clock_timestamp() WHERE company_id=$1")
                .bind(company).execute(&mut *tx).await?;
                tx.commit().await?;
                *after = None;
                return Ok(Some(job.claim()));
            }
            // Release the company gate and retain the position even if the whole page is busy.
            tx.rollback().await?;
            *after = Some(MediaClaimPosition {
                company: CompanyId::new(company),
                last_admitted_at,
            });
        }
        Ok(None)
    }

    async fn renew_media(&self, claim: MediaClaim) -> AppResult<bool> {
        let changed = sqlx::query(
            "UPDATE meeting_jobs AS job SET lease_expires_at=clock_timestamp()+interval '30 seconds'
             FROM meeting_sessions AS session,company_meeting_settings AS settings
             WHERE (job.company_id,job.meeting_session_id,job.id,job.generation,job.lease_owner,job.lease_execution)=($1,$2,$3,$4,$5,$6)
               AND job.state='leased' AND job.lease_expires_at>clock_timestamp()
               AND (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
               AND settings.company_id=session.company_id AND session.status='transcribing' AND session.deletion_requested_at IS NULL
               AND settings.enabled AND ((session.source='remote_bot' AND settings.remote_enabled
                   AND session.capture_source_epoch=settings.remote_capture_epoch)
                 OR (session.source='in_person' AND settings.in_person_enabled
                   AND session.capture_source_epoch=settings.in_person_capture_epoch))",
        ).bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.lease.row.as_uuid())
            .bind(claim.generation).bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid())
            .execute(&self.pool).await?.rows_affected();
        Ok(changed == 1)
    }

    async fn prepare_media(
        &self,
        claim: MediaClaim,
        destination: Option<SttDestination>,
    ) -> AppResult<MediaWork> {
        let (mut tx, session, settings) = media_tx(self, claim).await?;
        let (input, measured_duration) = match claim.action {
            MediaAction::Retrieve => {
                let account = self
                    .meeting_provider_account_on(
                        &mut tx,
                        claim.meeting.company,
                        MeetingProviderAccountId::new(
                            session.provider_account_id.ok_or_else(hidden)?,
                        ),
                    )
                    .await?
                    .ok_or_else(hidden)?;
                let handle =
                    ProviderSessionHandle::new(session.provider_session_id.ok_or_else(hidden)?);
                (MediaInput::Remote { account, handle }, None)
            }
            MediaAction::Transcribe => {
                let destination = destination.ok_or_else(hidden)?;
                let seal = sealed_facts(&mut tx, claim.meeting, claim.generation).await?;
                authorize_destination(&mut tx, claim, &seal, destination).await?;
                let measured = seal
                    .inspected_duration_ms
                    .map(u64::try_from)
                    .transpose()
                    .map_err(|_| integrity())?;
                let audio = sealed_audio_on(
                    &mut tx,
                    claim.meeting,
                    claim.generation,
                    &seal,
                    destination.max_bytes,
                    settings.allow_audio_retention,
                )
                .await?;
                (MediaInput::Recording(audio), measured)
            }
        };
        let identity = session.identity(claim.meeting, measured_duration)?;
        tx.commit().await?;
        Ok(MediaWork { identity, input })
    }

    async fn authorize_media(
        &self,
        claim: MediaClaim,
        destination: Option<SttDestination>,
        arm_send: bool,
    ) -> AppResult<()> {
        let (mut tx, _, _) = media_tx(self, claim).await?;
        if matches!(claim.action, MediaAction::Transcribe) {
            let seal = sealed_facts(&mut tx, claim.meeting, claim.generation).await?;
            authorize_destination(&mut tx, claim, &seal, destination.ok_or_else(hidden)?).await?;
            if arm_send {
                let armed = sqlx::query("INSERT INTO meeting_stt_attempts(company_id,meeting_session_id,generation,execution)
                    VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                    .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
                    .bind(claim.lease.execution.as_uuid()).execute(&mut *tx).await?.rows_affected();
                if armed != 1 {
                    return Err(hidden());
                }
            }
        }
        tx.commit().await?;
        Ok(())
    }

    async fn observe_stt(&self, claim: MediaClaim) -> AppResult<()> {
        // The exact receipt can settle even if the source was revoked while the request was in flight.
        sqlx::query(
            "UPDATE meeting_stt_attempts SET outcome='observed'
            WHERE (company_id,meeting_session_id,generation,execution)=($1,$2,$3,$4)",
        )
        .bind(claim.meeting.company.as_uuid())
        .bind(claim.meeting.session.as_uuid())
        .bind(claim.generation)
        .bind(claim.lease.execution.as_uuid())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn fail_media(&self, claim: MediaClaim, failure: MediaFailure) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        if !lock_company_custody(&mut tx, claim.meeting.company).await? {
            return Ok(());
        }
        lock_settings(&mut tx, claim.meeting.company.as_uuid()).await?;
        if lock_media_session(&mut tx, claim).await?.is_none() {
            return Ok(());
        }
        let Some(job) = lock_job(&mut tx, claim).await? else {
            return Ok(());
        };
        let retry = failure.retryable() && job.within_budget && job.attempts < MAX_MEDIA_ATTEMPTS;
        if retry {
            end_job_on(
                &mut tx,
                claim,
                "pending",
                Some(failure.code()),
                retry_delay(job.attempts, claim.lease.row.as_uuid(), 2),
            )
            .await?;
        } else {
            close_media_on(
                &mut tx,
                claim.meeting,
                claim.generation,
                claim.lease.owner,
                if matches!(failure, MediaFailure::Denied) {
                    "cancelled"
                } else {
                    "failed"
                },
                failure.code(),
            )
            .await?;
            end_job_on(&mut tx, claim, "failed", Some(failure.code()), 0).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn existing_export(&self, claim: MediaClaim) -> AppResult<Option<ExportCandidate>> {
        let (mut tx, _, _) = media_tx(self, claim).await?;
        let previous: Option<Uuid> = sqlx::query_scalar("UPDATE meeting_manifests SET export_execution=$4
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND export_state='candidate' RETURNING id")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
            .bind(claim.lease.execution.as_uuid()).fetch_optional(&mut *tx).await?;
        let Some(id) = previous else {
            return Ok(None);
        };
        let rows = export_entries_on(&mut tx, claim.meeting, id).await?;
        let candidate = ExportCandidate {
            id,
            entries: open_entries(self, claim.meeting, rows)?,
        };
        tx.commit().await?;
        Ok(Some(candidate))
    }

    async fn reserve_export(
        &self,
        claim: MediaClaim,
        summary: &TranscriptSummary,
        entries: &[ExportDescriptor],
    ) -> AppResult<ExportCandidate> {
        let (mut tx, _, _) = media_tx(self, claim).await?;
        supersede_exports(&mut tx, claim.meeting, claim.generation).await?;
        let id = Uuid::new_v4();
        let summary = serde_json::to_value(summary).map_err(|_| integrity())?;
        sqlx::query("INSERT INTO meeting_manifests(id,company_id,meeting_session_id,generation,summary,export_execution,export_state)
            VALUES($1,$2,$3,$4,$5,$6,'candidate')")
            .bind(id).bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid())
            .bind(claim.generation).bind(summary).bind(claim.lease.execution.as_uuid()).execute(&mut *tx).await?;
        for entry in entries {
            let object = Uuid::new_v4();
            let key = format!(
                "meetings/{}/{}/exports/{id}/{}",
                claim.meeting.company.as_uuid(),
                claim.meeting.session.as_uuid(),
                entry.kind.code()
            );
            sqlx::query("INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,kind,
                byte_len,sha256,write_attempt,write_deadline_at,export_manifest_id,content_type)
                VALUES($1,$2,$3,$4,$5,$6,$7,$8,$1,clock_timestamp()+interval '180 seconds',$9,$10)")
                .bind(object).bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid())
                .bind(claim.generation).bind(key).bind(entry.kind.code()).bind(entry.size as i64)
                .bind(entry.digest.as_slice()).bind(id).bind(&entry.mime).execute(&mut *tx).await?;
        }
        let rows = export_entries_on(&mut tx, claim.meeting, id).await?;
        let candidate = ExportCandidate {
            id,
            entries: open_entries(self, claim.meeting, rows)?,
        };
        tx.commit().await?;
        Ok(candidate)
    }

    async fn install_export_upload(
        &self,
        claim: MediaClaim,
        entry: &ExportEntry,
        upload: &SecretString,
    ) -> AppResult<()> {
        let (mut tx, _, _) = media_tx(self, claim).await?;
        let envelope = self
            .credential_cipher()?
            .seal_envelope(&export_context(claim.meeting, entry.id), upload)?;
        let changed = sqlx::query("UPDATE meeting_objects AS object SET encrypted_upload_session=$6
            FROM meeting_manifests AS manifest WHERE (object.company_id,object.meeting_session_id,object.id,object.generation)=($1,$2,$3,$4)
              AND (manifest.company_id,manifest.meeting_session_id,manifest.id)=(object.company_id,object.meeting_session_id,object.export_manifest_id)
              AND manifest.export_state='candidate' AND manifest.export_execution=$5 AND object.state='reserved'
              AND object.encrypted_upload_session IS NULL AND object.write_settled_at IS NULL AND object.write_deadline_at>clock_timestamp()")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(entry.id).bind(claim.generation)
            .bind(claim.lease.execution.as_uuid()).bind(envelope).execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Err(hidden());
        }
        tx.commit().await?;
        Ok(())
    }

    async fn verify_export(&self, claim: MediaClaim, entry: &ExportEntry) -> AppResult<()> {
        let (mut tx, _, _) = media_tx(self, claim).await?;
        let changed = sqlx::query("UPDATE meeting_objects AS object SET write_settled_at=coalesce(write_settled_at,clock_timestamp()),
            encrypted_upload_session=NULL,state='verified' FROM meeting_manifests AS manifest
            WHERE (object.company_id,object.meeting_session_id,object.id,object.generation)=($1,$2,$3,$4)
              AND (manifest.company_id,manifest.meeting_session_id,manifest.id)=(object.company_id,object.meeting_session_id,object.export_manifest_id)
              AND manifest.export_state='candidate' AND manifest.export_execution=$5
              AND (object.state='verified' OR (object.state='reserved' AND object.encrypted_upload_session IS NOT NULL))")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(entry.id).bind(claim.generation)
            .bind(claim.lease.execution.as_uuid()).execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Err(hidden());
        }
        tx.commit().await?;
        Ok(())
    }

    async fn commit_export(&self, claim: MediaClaim, candidate: Uuid) -> AppResult<()> {
        let (mut tx, session, settings) = media_tx(self, claim).await?;
        let (company, meeting) = (
            claim.meeting.company.as_uuid(),
            claim.meeting.session.as_uuid(),
        );
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
        let entries = sqlx::query("INSERT INTO meeting_manifest_entries(company_id,meeting_session_id,manifest_id,object_attempt_id,kind)
            SELECT object.company_id,object.meeting_session_id,manifest.id,object.id,object.kind
            FROM meeting_manifests AS manifest JOIN meeting_objects AS object
              ON (object.company_id,object.meeting_session_id,object.export_manifest_id)=(manifest.company_id,manifest.meeting_session_id,manifest.id)
            WHERE (manifest.company_id,manifest.meeting_session_id,manifest.id,manifest.generation)=($1,$2,$3,$4)
              AND manifest.export_state='candidate' AND manifest.export_execution=$5 AND object.state='verified'
              AND object.write_settled_at IS NOT NULL AND object.encrypted_upload_session IS NULL
              AND (object.kind<>'retained_audio' OR $6)")
            .bind(company).bind(meeting).bind(candidate).bind(claim.generation).bind(claim.lease.execution.as_uuid())
            .bind(settings.allow_audio_retention).execute(&mut *tx).await?.rows_affected();
        if entries < 2 {
            return Err(integrity());
        }
        sqlx::query("UPDATE meeting_manifests SET export_state='committed' WHERE id=$1")
            .bind(candidate)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE meeting_sessions SET status='completed',manifest_id=$4,terminal_at=clock_timestamp(),updated_at=clock_timestamp(),
               duration_seconds=(SELECT (summary->>'duration_seconds')::integer FROM meeting_manifests WHERE id=$4)
            WHERE (company_id,id,generation)=($1,$2,$3) AND status='transcribing' AND deletion_requested_at IS NULL")
            .bind(company).bind(meeting).bind(claim.generation).bind(candidate).execute(&mut *tx).await?;
        let action = if session.source == "remote_bot" {
            "purge_provider"
        } else {
            "purge_objects"
        };
        enqueue(&mut tx, claim.meeting, claim.generation, action, 0).await?;
        enqueue_export_retirement(&mut tx, claim.meeting, claim.generation).await?;
        sqlx::query("INSERT INTO meeting_jobs(company_id,meeting_session_id,generation,action)
            SELECT $1,$2,$3,'publish' FROM meeting_sessions WHERE (company_id,id,generation)=($1,$2,$3) AND visibility='channel_shared'
            ON CONFLICT(company_id,meeting_session_id,action,generation) DO NOTHING")
            .bind(company).bind(meeting).bind(claim.generation).execute(&mut *tx).await?;
        end_job_on(&mut tx, claim, "done", None, 0).await?;
        tx.commit().await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct OwnedMediaJob {
    attempts: i32,
    within_budget: bool,
}

async fn lock_job(tx: &mut PgConnection, claim: MediaClaim) -> AppResult<Option<OwnedMediaJob>> {
    Ok(sqlx::query_as("SELECT attempts,created_at+interval '10 minutes'>clock_timestamp() AS within_budget
        FROM meeting_jobs WHERE (company_id,meeting_session_id,id,generation,lease_owner,lease_execution,action)=($1,$2,$3,$4,$5,$6,$7)
          AND state='leased' AND lease_expires_at>clock_timestamp() FOR UPDATE")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.lease.row.as_uuid())
        .bind(claim.generation).bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).bind(claim.action.code())
        .fetch_optional(tx).await?)
}

async fn lock_media_session(
    tx: &mut PgConnection,
    claim: MediaClaim,
) -> AppResult<Option<MediaSession>> {
    Ok(sqlx::query_as("SELECT source,platform,meeting_title,capture_source_epoch,provider_account_id,provider_session_id,
            provider_capture_ended_at,consent_confirmed_by_user_id,requested_by_user_id
        FROM meeting_sessions WHERE (company_id,id,generation)=($1,$2,$3)
          AND status='transcribing' AND deletion_requested_at IS NULL FOR UPDATE")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
        .fetch_optional(tx).await?)
}

async fn media_tx(
    p: &PostgresPersistence,
    claim: MediaClaim,
) -> AppResult<(Transaction<'_, Postgres>, MediaSession, SettingsRow)> {
    let (company, session) = (
        claim.meeting.company.as_uuid(),
        claim.meeting.session.as_uuid(),
    );
    let requester: Option<Uuid> = sqlx::query_scalar("SELECT requested_by_user_id FROM meeting_sessions
        WHERE (company_id,id,generation)=($1,$2,$3) AND status='transcribing' AND deletion_requested_at IS NULL")
        .bind(company).bind(session).bind(claim.generation).fetch_optional(&p.pool).await?;
    let actor = MeetingActor {
        company: claim.meeting.company,
        user: requester.ok_or_else(hidden)?,
    };
    let mut tx = requester_tx(p, actor, claim.meeting).await?;
    let settings = lock_settings(&mut tx, company).await?;
    let row = lock_media_session(&mut tx, claim)
        .await?
        .ok_or_else(hidden)?;
    let job = lock_job(&mut tx, claim).await?.ok_or_else(hidden)?;
    if !row.current(claim.action, &settings) {
        return Err(hidden());
    }
    if !job.within_budget {
        return Err(AppError::ServiceUnavailable(
            "Meeting media budget expired.".into(),
        ));
    }
    Ok((tx, row, settings))
}

async fn end_job_on(
    tx: &mut PgConnection,
    claim: MediaClaim,
    state: &str,
    failure: Option<&str>,
    delay: i64,
) -> AppResult<()> {
    let changed = sqlx::query("UPDATE meeting_jobs SET state=$7,failure_code=$8,
        available_at=clock_timestamp()+($9::bigint*interval '1 second'),lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id,id,generation,lease_owner,lease_execution)=($1,$2,$3,$4,$5,$6)
          AND state='leased' AND lease_expires_at>clock_timestamp()")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.lease.row.as_uuid())
        .bind(claim.generation).bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid())
        .bind(state).bind(failure).bind(delay).execute(tx).await?.rows_affected();
    if changed == 1 { Ok(()) } else { Err(hidden()) }
}

async fn close_media_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
    worker: WorkerId,
    status: &str,
    code: &str,
) -> AppResult<()> {
    set_meeting_audit_actor_on(tx, MeetingAuditActor::Worker(worker)).await?;
    let source: Option<String> = sqlx::query_scalar("UPDATE meeting_sessions SET status=$4,failure_reason=$5,
        terminal_at=clock_timestamp(),updated_at=clock_timestamp(),capture_reserved_at=NULL
        WHERE (company_id,id,generation)=($1,$2,$3) AND status='transcribing' AND deletion_requested_at IS NULL RETURNING source")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(generation).bind(status).bind(code)
        .fetch_optional(&mut *tx).await?;
    if let Some(source) = source {
        if source == "in_person" {
            enqueue(tx, meeting, generation, "purge_objects", 0).await?;
        } else if status == "cancelled" {
            enqueue(tx, meeting, generation, "purge_provider", 0).await?;
        }
        supersede_exports(tx, meeting, generation).await?;
    }
    Ok(())
}

async fn retire_one_media(p: &PostgresPersistence, worker: WorkerId) -> AppResult<()> {
    use crate::adapters::persistence::company_invite::authority;
    let mut tx = p.pool.begin().await?;
    authority::bound_statements_on(&mut tx).await?;
    let expired: Option<(Uuid,Uuid,i64)> = sqlx::query_as("WITH retired AS (
        SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
          ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
        WHERE job.action IN ('retrieve_transcript','transcribe_audio') AND session.status='transcribing'
           AND session.deletion_requested_at IS NULL AND (job.state='pending' OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
           AND (job.attempts>=$1 OR job.created_at+interval '10 minutes'<=clock_timestamp())
        ORDER BY job.created_at,job.id LIMIT 1 FOR UPDATE OF session,job SKIP LOCKED
      ) UPDATE meeting_jobs AS job SET state='failed',failure_code='media_retry_exhausted',
          lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL FROM retired WHERE job.id=retired.id
      RETURNING job.company_id,job.meeting_session_id,job.generation")
        .bind(MAX_MEDIA_ATTEMPTS).fetch_optional(&mut *tx).await.map_err(authority::database)?;
    if let Some((company, session, generation)) = expired {
        close_media_on(
            &mut tx,
            ScopedMeeting {
                company: CompanyId::new(company),
                session: MeetingSessionId::new(session),
            },
            generation,
            worker,
            "failed",
            "media_retry_exhausted",
        )
        .await?;
    }
    tx.commit().await.map_err(authority::database)?;
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(super) struct SealedFacts {
    mode: String,
    mime: String,
    verified_bytes: i64,
    next_seq: i32,
    capture_sha256: Vec<u8>,
    inspected_duration_ms: Option<i64>,
    stt_destination_sha256: Option<Vec<u8>>,
}

pub(super) async fn sealed_facts(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
) -> AppResult<SealedFacts> {
    sqlx::query_as("SELECT recording.mode,recording.mime,recording.verified_bytes,recording.next_seq,recording.capture_sha256,
             recording.inspected_duration_ms,recording.stt_destination_sha256 FROM meeting_recordings AS recording
        JOIN meeting_sessions AS session ON (session.company_id,session.id)=(recording.company_id,recording.meeting_session_id)
        WHERE (session.company_id,session.id,session.generation)=($1,$2,$3) AND recording.sealed_at IS NOT NULL
          AND recording.capture_sha256=meeting_capture_digest($1,$2)
          AND NOT EXISTS(SELECT 1 FROM meeting_capture_retirement WHERE (company_id,meeting_session_id)=($1,$2))")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(generation)
        .fetch_optional(tx).await?.ok_or_else(integrity)
}

async fn authorize_destination(
    tx: &mut PgConnection,
    claim: MediaClaim,
    seal: &SealedFacts,
    destination: SttDestination,
) -> AppResult<()> {
    let fingerprint = destination.fingerprint.as_slice();
    let drift = || {
        AppError::Conflict(
            "The sealed recording is pinned to a different transcription endpoint.".into(),
        )
    };
    if !(1..=destination.max_bytes as i64).contains(&seal.verified_bytes) {
        return Err(integrity());
    }
    if seal.mode == "file" {
        return if seal.stt_destination_sha256.as_deref() == Some(fingerprint) {
            Ok(())
        } else {
            Err(drift())
        };
    }
    let (company, id) = (
        claim.meeting.company.as_uuid(),
        claim.meeting.session.as_uuid(),
    );
    sqlx::query("INSERT INTO meeting_transcription_pins(company_id,meeting_session_id,generation,execution,capture_sha256,destination_sha256)
        VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT(company_id,meeting_session_id,generation) DO NOTHING")
        .bind(company).bind(id).bind(claim.generation).bind(claim.lease.execution.as_uuid())
        .bind(&seal.capture_sha256).bind(fingerprint).execute(&mut *tx).await?;
    let pinned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_transcription_pins
        WHERE (company_id,meeting_session_id,generation,capture_sha256,destination_sha256)=($1,$2,$3,$4,$5))")
        .bind(company).bind(id).bind(claim.generation).bind(&seal.capture_sha256).bind(fingerprint).fetch_one(tx).await?;
    if pinned { Ok(()) } else { Err(drift()) }
}

pub(super) async fn sealed_audio_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
    seal: &SealedFacts,
    cap: usize,
    retain: bool,
) -> AppResult<SealedAudio> {
    let mime = match seal.mime.as_str() {
        "audio/wav" => AudioContentType::Wav,
        "audio/webm" => AudioContentType::Webm,
        "audio/ogg" => AudioContentType::Ogg,
        "audio/mpeg" => AudioContentType::Mp3,
        "audio/mp4" => AudioContentType::Mp4,
        "audio/flac" => AudioContentType::Flac,
        _ => return Err(integrity()),
    };
    let size = usize::try_from(seal.verified_bytes).map_err(|_| integrity())?;
    if !(1..=cap.min(STT_AUDIO_LIMIT)).contains(&size)
        || !(1..=CHUNK_COUNT as i32).contains(&seal.next_seq)
    {
        return Err(integrity());
    }
    let rows: Vec<(i32,String,i32,Vec<u8>)> = sqlx::query_as("SELECT chunk.seq,object.object_key,chunk.byte_len,chunk.sha256
        FROM meeting_audio_chunks AS chunk JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=
            (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
        WHERE (chunk.company_id,chunk.meeting_session_id)=($1,$2) AND chunk.write_state='verified'
          AND object.generation=$3 AND object.kind='audio_chunk' AND object.state='verified'
          AND object.write_settled_at IS NOT NULL AND object.encrypted_upload_session IS NULL
          AND object.byte_len=chunk.byte_len AND object.sha256=chunk.sha256 ORDER BY chunk.seq LIMIT 4097")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(generation).fetch_all(tx).await?;
    if rows.len() != seal.next_seq as usize {
        return Err(integrity());
    }
    let mut chunks = Vec::with_capacity(rows.len());
    let mut verified_bytes = 0;
    for (index, (seq, key, bytes, sha256)) in rows.into_iter().enumerate() {
        if seq != index as i32 || !(1..=CHUNK_BYTES as i32).contains(&bytes) {
            return Err(integrity());
        }
        verified_bytes += bytes as usize;
        chunks.push(VerifiedChunk {
            key: ObjectKey::new(key),
            bytes: bytes as usize,
            sha256: sha256.try_into().map_err(|_| integrity())?,
        });
    }
    if verified_bytes != size {
        return Err(integrity());
    }
    Ok(SealedAudio {
        mime,
        size,
        chunks,
        retain,
    })
}

pub(super) fn export_context(meeting: ScopedMeeting, id: Uuid) -> CredentialContext {
    CredentialContext::meeting_credential(
        meeting.company.as_uuid(),
        id,
        MeetingCredentialSlot::MeetingExportUploadSession,
    )
}

#[derive(sqlx::FromRow)]
pub(super) struct ExportRow {
    pub id: Uuid,
    pub object_key: String,
    kind: String,
    content_type: String,
    byte_len: i64,
    sha256: Vec<u8>,
    settled: bool,
    pub encrypted_upload_session: Option<String>,
}

async fn export_entries_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    candidate: Uuid,
) -> AppResult<Vec<ExportRow>> {
    Ok(sqlx::query_as("SELECT id,object_key,kind,content_type,byte_len,sha256,write_settled_at IS NOT NULL AS settled,
          encrypted_upload_session FROM meeting_objects WHERE (company_id,meeting_session_id,export_manifest_id)=($1,$2,$3)
          AND state IN ('reserved','verified') ORDER BY kind LIMIT 4")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(candidate).fetch_all(tx).await?)
}

fn open_entries(
    p: &PostgresPersistence,
    meeting: ScopedMeeting,
    rows: Vec<ExportRow>,
) -> AppResult<Vec<ExportEntry>> {
    if !(2..=3).contains(&rows.len()) {
        return Err(integrity());
    }
    rows.into_iter().map(|row| row.open(p, meeting)).collect()
}

impl ExportRow {
    pub(super) fn open(
        self,
        p: &PostgresPersistence,
        meeting: ScopedMeeting,
    ) -> AppResult<ExportEntry> {
        let kind = match self.kind.as_str() {
            "transcript_json" => ExportKind::Json,
            "transcript_markdown" => ExportKind::Markdown,
            "retained_audio" => ExportKind::Audio,
            _ => return Err(integrity()),
        };
        let upload = self
            .encrypted_upload_session
            .map(|envelope| {
                p.credential_cipher()?
                    .open_envelope(&export_context(meeting, self.id), &envelope)
            })
            .transpose()?;
        Ok(ExportEntry {
            id: self.id,
            key: ObjectKey::new(self.object_key),
            settled: self.settled,
            upload,
            descriptor: ExportDescriptor {
                kind,
                mime: self.content_type,
                size: self.byte_len.try_into().map_err(|_| integrity())?,
                digest: self.sha256.try_into().map_err(|_| integrity())?,
            },
        })
    }
}

async fn supersede_exports(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
) -> AppResult<()> {
    let changed = sqlx::query(
        "UPDATE meeting_manifests SET export_state='superseded'
        WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND export_state='candidate'",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(generation)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed > 0 {
        enqueue_export_retirement(tx, meeting, generation).await?;
    }
    Ok(())
}

async fn enqueue_export_retirement(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
) -> AppResult<()> {
    sqlx::query("INSERT INTO meeting_jobs AS job(company_id,meeting_session_id,generation,action)
        VALUES($1,$2,$3,'retire_exports') ON CONFLICT(company_id,meeting_session_id,generation,action) DO UPDATE
        SET state='pending',available_at=clock_timestamp(),failure_code=NULL,attempts=0 WHERE job.state IN ('done','failed')")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(generation).execute(tx).await?;
    Ok(())
}

#[async_trait]
impl crate::application::meetings::transcription::MeetingExportCleanupStore
    for PostgresPersistence
{
    async fn claim_export_cleanup(
        &self,
        worker: WorkerId,
    ) -> AppResult<Option<ExportCleanupClaim>> {
        let mut tx = self.pool.begin().await?;
        let exhausted: Vec<(Uuid, Uuid, Uuid, i64)> = sqlx::query_as(
            "SELECT job.id,job.company_id,job.meeting_session_id,job.generation
             FROM meeting_jobs AS job JOIN meeting_sessions AS session
                ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
             WHERE job.action='retire_exports' AND job.attempts >= $1 AND session.deletion_requested_at IS NULL
                AND job.state='leased' AND job.lease_expires_at<=clock_timestamp()
             ORDER BY job.lease_expires_at,job.id LIMIT 32 FOR UPDATE OF job SKIP LOCKED",
        )
        .bind(MAX_EXPORT_CLEANUP_ATTEMPTS)
        .fetch_all(&mut *tx)
        .await?;
        for (job, company, session, generation) in exhausted {
            let pending = unresolved_exports_on(&mut tx, company, session, generation).await?;
            let (state, reason) = if pending {
                ("failed", Some("export_cleanup_unresolved"))
            } else {
                ("done", None)
            };
            sqlx::query(
                "UPDATE meeting_jobs SET state=$2,failure_code=$3,
                lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL WHERE id=$1",
            )
            .bind(job)
            .bind(state)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
        let row:Option<MediaJobRow>=sqlx::query_as("WITH next AS (
            SELECT job.id FROM meeting_jobs AS job JOIN meeting_sessions AS session
              ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
            WHERE action='retire_exports' AND session.deletion_requested_at IS NULL AND job.attempts<$2
              AND ((job.state='pending' AND job.available_at<=clock_timestamp()) OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
            ORDER BY job.available_at,job.id LIMIT 1 FOR UPDATE OF job SKIP LOCKED)
          UPDATE meeting_jobs AS job SET state='leased',attempts=attempts+1,lease_owner=$1,
            lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
          FROM next WHERE job.id=next.id RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action")
            .bind(worker.as_uuid()).bind(MAX_EXPORT_CLEANUP_ATTEMPTS).fetch_optional(&mut *tx).await?;
        tx.commit().await?;
        Ok(row.map(|row| ExportCleanupClaim {
            meeting: ScopedMeeting {
                company: CompanyId::new(row.lease.company_id),
                session: MeetingSessionId::new(row.meeting_session_id),
            },
            generation: row.generation,
            lease: row.lease.lease(MeetingJobId::new),
        }))
    }

    async fn export_cleanup_batch(&self, claim: ExportCleanupClaim) -> AppResult<Vec<ExportEntry>> {
        let Some((mut tx, _)) = export_cleanup_tx(self, claim).await? else {
            return Ok(Vec::new());
        };
        let rows: Vec<ExportRow> =sqlx::query_as("SELECT object.id,object.object_key,object.kind,object.content_type,object.byte_len,
               object.sha256,object.write_settled_at IS NOT NULL AS settled,object.encrypted_upload_session
            FROM meeting_objects AS object JOIN meeting_manifests AS manifest
              ON (manifest.company_id,manifest.meeting_session_id,manifest.id)=(object.company_id,object.meeting_session_id,object.export_manifest_id)
            WHERE (object.company_id,object.meeting_session_id,object.generation)=($1,$2,$3) AND object.state<>'purged'
              AND manifest.export_state IN ('superseded','committed')
              AND NOT EXISTS(SELECT 1 FROM meeting_manifest_entries WHERE object_attempt_id=object.id)
            ORDER BY object.created_at,object.id LIMIT 3")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation).fetch_all(&mut *tx).await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|row| row.open(self, claim.meeting))
            .collect()
    }

    async fn settle_export_writer(
        &self,
        claim: ExportCleanupClaim,
        entry: &ExportEntry,
    ) -> AppResult<bool> {
        let Some((mut tx, _)) = export_cleanup_tx(self, claim).await? else {
            return Ok(false);
        };
        let changed=sqlx::query("UPDATE meeting_objects AS object SET state='purge_due',write_settled_at=coalesce(write_settled_at,clock_timestamp()),
               encrypted_upload_session=NULL FROM meeting_manifests AS manifest
            WHERE (object.company_id,object.meeting_session_id,object.generation,object.id,object.object_key)=($1,$2,$3,$4,$5)
              AND (manifest.company_id,manifest.meeting_session_id,manifest.id)=(object.company_id,object.meeting_session_id,object.export_manifest_id)
              AND manifest.export_state IN ('superseded','committed') AND object.state<>'purged'
              AND (object.encrypted_upload_session IS NULL OR $6)
              AND NOT EXISTS(SELECT 1 FROM meeting_manifest_entries WHERE object_attempt_id=object.id)")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
            .bind(entry.id).bind(entry.key.as_str()).bind(entry.upload.is_some()).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        Ok(changed == 1)
    }

    async fn settle_export_removal(
        &self,
        claim: ExportCleanupClaim,
        entry: &ExportEntry,
    ) -> AppResult<bool> {
        let Some((mut tx, _)) = export_cleanup_tx(self, claim).await? else {
            return Ok(false);
        };
        let changed=sqlx::query("UPDATE meeting_objects SET state='purged'
            WHERE (company_id,meeting_session_id,generation,id,object_key)=($1,$2,$3,$4,$5)
              AND export_manifest_id IS NOT NULL AND state='purge_due' AND write_settled_at IS NOT NULL
              AND NOT EXISTS(SELECT 1 FROM meeting_manifest_entries WHERE object_attempt_id=$4)")
            .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.generation)
            .bind(entry.id).bind(entry.key.as_str()).execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        Ok(changed == 1)
    }

    async fn finish_export_cleanup(
        &self,
        claim: ExportCleanupClaim,
        progress: bool,
    ) -> AppResult<()> {
        let Some((mut tx, attempts)) = export_cleanup_tx(self, claim).await? else {
            return Ok(());
        };
        let pending = unresolved_exports_on(
            &mut tx,
            claim.meeting.company.as_uuid(),
            claim.meeting.session.as_uuid(),
            claim.generation,
        )
        .await?;
        let (state, code, delay) =
            match (pending, progress, attempts >= MAX_EXPORT_CLEANUP_ATTEMPTS) {
                (false, _, _) => ("done", None, 0),
                (true, true, _) => ("pending", None, 0),
                (true, false, true) => ("failed", Some("export_cleanup_unresolved"), 0),
                (true, false, false) => (
                    "pending",
                    Some("export_cleanup_retry"),
                    retry_delay(attempts, claim.lease.row.as_uuid(), 2),
                ),
            };
        sqlx::query("UPDATE meeting_jobs SET state=$2,failure_code=$3,available_at=clock_timestamp()+($4::bigint*interval '1 second'),
            attempts=CASE WHEN $5 THEN 0 ELSE attempts END,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
            WHERE id=$1 AND lease_expires_at>clock_timestamp()")
            .bind(claim.lease.row.as_uuid()).bind(state).bind(code).bind(delay).bind(progress).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn unresolved_exports_on(
    tx: &mut PgConnection,
    company: Uuid,
    session: Uuid,
    generation: i64,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_objects AS object JOIN meeting_manifests AS manifest
             ON (manifest.company_id,manifest.meeting_session_id,manifest.id)=(object.company_id,object.meeting_session_id,object.export_manifest_id)
            WHERE (object.company_id,object.meeting_session_id,object.generation)=($1,$2,$3) AND object.state<>'purged'
              AND manifest.export_state IN ('superseded','committed') AND NOT EXISTS(SELECT 1 FROM meeting_manifest_entries WHERE object_attempt_id=object.id))")
            .bind(company).bind(session).bind(generation).fetch_one(tx).await?)
}

async fn export_cleanup_tx(
    p: &PostgresPersistence,
    claim: ExportCleanupClaim,
) -> AppResult<Option<(Transaction<'_, Postgres>, i32)>> {
    let mut tx = p.pool.begin().await?;
    let (company, id) = (
        claim.meeting.company.as_uuid(),
        claim.meeting.session.as_uuid(),
    );
    let session: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM meeting_sessions WHERE (company_id,id,generation)=($1,$2,$3)
        AND deletion_requested_at IS NULL FOR UPDATE",
    )
    .bind(company)
    .bind(id)
    .bind(claim.generation)
    .fetch_optional(&mut *tx)
    .await?;
    if session.is_none() {
        return Ok(None);
    }
    let owned:Option<i32>=sqlx::query_scalar("SELECT attempts FROM meeting_jobs
        WHERE (company_id,meeting_session_id,generation,id,lease_owner,lease_execution)=($1,$2,$3,$4,$5,$6)
          AND action='retire_exports' AND state='leased' AND lease_expires_at>clock_timestamp() FOR UPDATE")
        .bind(company).bind(id).bind(claim.generation).bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).fetch_optional(&mut *tx).await?;
    Ok(owned.map(|attempts| (tx, attempts)))
}

#[async_trait]
impl crate::application::meetings::transcription::MeetingAudioRecoveryStore
    for PostgresPersistence
{
    async fn recovery_audio(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<SealedAudio> {
        let (mut tx, generation) = recovery_tx(self, actor, meeting).await?;
        let facts = sealed_facts(&mut tx, meeting, generation)
            .await
            .map_err(|_| hidden())?;
        let audio = sealed_audio_on(&mut tx, meeting, generation, &facts, STT_AUDIO_LIMIT, false)
            .await
            .map_err(|_| hidden())?;
        tx.commit().await?;
        Ok(audio)
    }
    async fn recovery_live(&self, actor: MeetingActor, meeting: ScopedMeeting) -> AppResult<()> {
        let (tx, _) = recovery_tx(self, actor, meeting).await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn recovery_tx(
    p: &PostgresPersistence,
    actor: MeetingActor,
    meeting: ScopedMeeting,
) -> AppResult<(Transaction<'_, Postgres>, i64)> {
    let mut tx = requester_tx(p, actor, meeting).await?;
    let settings = lock_settings(&mut tx, meeting.company.as_uuid()).await?;
    let generation=sqlx::query_scalar("SELECT generation FROM meeting_sessions AS session
        WHERE (company_id,id)=($1,$2) AND source='in_person' AND status='failed' AND deletion_requested_at IS NULL
           AND failure_reason IS DISTINCT FROM 'capture_integrity_failed'
           AND terminal_at+($3::integer*interval '1 day')>clock_timestamp()
           AND NOT EXISTS(SELECT 1 FROM meeting_capture_retirement WHERE (company_id,meeting_session_id)=($1,$2)) FOR SHARE OF session")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(settings.transcript_retention_days)
        .fetch_optional(&mut *tx).await?.ok_or_else(hidden)?;
    Ok((tx, generation))
}
