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
            dispatch::{MeetingAccepted, MeetingActor, bad_request},
            in_person::{
                AbandonedRecording, CHUNK_BYTES, CHUNK_COUNT, CaptureUploadObligation, ChunkClaim,
                ChunkWrite, FinishPrecheck, FinishRecording, InspectionResult, InspectionWork,
                MeetingRecordingStore, RecordingJob, RecordingJobKind, UploadTarget, VerifiedChunk,
            },
            ports::{AudioContentType, STT_AUDIO_LIMIT},
        },
        transport::lease::WorkerId,
    },
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJobId, MeetingSessionId, MeetingSessionStatus, ScopedMeeting},
        value_objects::ObjectKey,
    },
};

use super::{
    admission::{cancel_on, conflict, hidden, lock_settings, requester_tx},
    leases::{LeaseColumns, database_now},
    objects::{
        MeetingObjectKind, MeetingObjectReservation, audio_chunk_key, reserve_meeting_object_on,
        verify_meeting_object_on,
    },
    transitions::{MeetingAuditActor, enqueue, set_meeting_audit_actor_on},
};

#[derive(sqlx::FromRow)]
struct RecordingRow {
    mode: String,
    expected_file_bytes: Option<i64>,
    next_seq: i32,
    verified_bytes: i64,
    mime: Option<String>,
    finish_requested_at: Option<DateTime<Utc>>,
    started_at: DateTime<Utc>,
    capture_source_epoch: i64,
    deadline: DateTime<Utc>,
    generation: i64,
    status: String,
    fenced: bool,
}

impl RecordingRow {
    fn open_for_chunk(&self, now: DateTime<Utc>) -> AppResult<()> {
        if self.status != "recording"
            || self.fenced
            || self.finish_requested_at.is_some()
            || self.deadline <= now
        {
            return Err(hidden());
        }
        Ok(())
    }

    fn maximum_ms(&self, current_limit_minutes: i32) -> u64 {
        let pinned = (self.deadline - self.started_at).num_milliseconds().max(0) as u64;
        pinned.min(current_limit_minutes as u64 * 60_000)
    }

    fn complete_file(&self) -> bool {
        self.expected_file_bytes == Some(self.verified_bytes)
    }
}

async fn recording(tx: &mut PgConnection, meeting: ScopedMeeting) -> AppResult<RecordingRow> {
    Ok(sqlx::query_as(
        "SELECT recording.mode,recording.expected_file_bytes,recording.next_seq,recording.verified_bytes,
            recording.mime,recording.finish_requested_at,recording.started_at,session.capture_deadline_at AS deadline,
            session.capture_source_epoch,session.generation,session.status,session.deletion_requested_at IS NOT NULL AS fenced
         FROM meeting_sessions AS session JOIN meeting_recordings AS recording
           ON (recording.company_id,recording.meeting_session_id)=(session.company_id,session.id)
         WHERE (session.company_id,session.id)=($1,$2) FOR UPDATE OF session,recording",
    ).bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid())
        .fetch_optional(tx).await?.ok_or_else(hidden)?)
}

async fn capture_enabled(tx: &mut PgConnection, meeting: ScopedMeeting) -> AppResult<bool> {
    let settings = lock_settings(tx, meeting.company.as_uuid()).await?;
    let epoch: i64 = sqlx::query_scalar(
        "SELECT capture_source_epoch FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_optional(tx)
    .await?
    .ok_or_else(hidden)?;
    Ok(settings.recording_session_enabled(epoch))
}

fn audio_mime(mime: &str) -> AppResult<AudioContentType> {
    match mime {
        "audio/webm" => Ok(AudioContentType::Webm),
        "audio/mp4" => Ok(AudioContentType::Mp4),
        "audio/mpeg" => Ok(AudioContentType::Mp3),
        "audio/wav" => Ok(AudioContentType::Wav),
        "audio/ogg" => Ok(AudioContentType::Ogg),
        _ => Err(hidden()),
    }
}

#[derive(sqlx::FromRow)]
struct ChunkRow {
    object_attempt_id: Option<Uuid>,
    sha256: Vec<u8>,
    byte_len: i32,
    write_state: String,
    write_deadline_at: Option<DateTime<Utc>>,
}

async fn chunk(tx: &mut PgConnection, target: UploadTarget) -> AppResult<Option<ChunkRow>> {
    Ok(sqlx::query_as(
        "SELECT chunk.object_attempt_id,chunk.sha256,chunk.byte_len,chunk.write_state,object.write_deadline_at
          FROM meeting_audio_chunks AS chunk LEFT JOIN meeting_objects AS object
            ON (object.company_id,object.meeting_session_id,object.id)=
               (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
         WHERE (chunk.company_id,chunk.meeting_session_id,chunk.seq)=($1,$2,$3)",
    )
    .bind(target.meeting.company.as_uuid())
    .bind(target.meeting.session.as_uuid())
    .bind(target.sequence as i32)
    .fetch_optional(tx)
    .await?)
}

fn object_reservation(write: &ChunkWrite) -> MeetingObjectReservation {
    MeetingObjectReservation {
        meeting: write.target.meeting,
        generation: write.generation,
        id: write.id,
        kind: MeetingObjectKind::AudioChunk,
        key: write.key.clone(),
        byte_len: write.bytes as i64,
        sha256: write.digest,
        attempt: write.execution,
        deadline: write.deadline,
    }
}

async fn finish_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    row: &RecordingRow,
    expected: FinishRecording,
    partial: bool,
) -> AppResult<MeetingAccepted> {
    if row.fenced
        || expected.last_sequence.checked_add(1) != u32::try_from(row.next_seq).ok()
        || i64::try_from(expected.total_bytes).ok() != Some(row.verified_bytes)
        || row.next_seq == 0
    {
        return Err(conflict(
            "The recording seal does not match the confirmed chunks.",
        ));
    }
    let id = meeting.session.as_uuid();
    if row.finish_requested_at.is_some() {
        let status = if row.mode == "file" {
            MeetingSessionStatus::Recording
        } else {
            MeetingSessionStatus::Transcribing
        };
        return Ok(MeetingAccepted {
            id,
            status,
            replay: true,
        });
    }
    if row.status != "recording" || (row.mode == "file" && !row.complete_file()) {
        return Err(conflict("The recording or file upload is incomplete."));
    }
    let company = meeting.company.as_uuid();
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM meeting_audio_chunks WHERE
        (company_id,meeting_session_id)=($1,$2) AND write_state<>'verified')",
    )
    .bind(company)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if pending {
        return Err(conflict("The last chunk has not been verified."));
    }
    sqlx::query(
        "UPDATE meeting_recordings SET finish_requested_at=clock_timestamp(),partial=$3,
            capture_sha256=public.meeting_capture_digest($1,$2)
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(company)
    .bind(id)
    .bind(partial)
    .execute(&mut *tx)
    .await?;
    if row.mode == "file" {
        enqueue(tx, meeting, row.generation, "inspect_audio", 0).await?;
        Ok(MeetingAccepted {
            id,
            status: MeetingSessionStatus::Recording,
            replay: false,
        })
    } else {
        seal_recording(tx, meeting, row.generation, None).await?;
        Ok(MeetingAccepted {
            id,
            status: MeetingSessionStatus::Transcribing,
            replay: false,
        })
    }
}

async fn seal_recording(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
    duration_ms: Option<u64>,
) -> AppResult<()> {
    let (company, id) = (meeting.company.as_uuid(), meeting.session.as_uuid());
    let duration = duration_ms.map(|ms| ms.div_ceil(1000) as i32);
    sqlx::query(
        "UPDATE meeting_recordings SET sealed_at=clock_timestamp(),inspected_duration_ms=$3
        WHERE (company_id,meeting_session_id)=($1,$2)",
    )
    .bind(company)
    .bind(id)
    .bind(duration_ms.map(|ms| ms as i64))
    .execute(&mut *tx)
    .await?;
    let result = sqlx::query("UPDATE meeting_sessions SET status='transcribing',capture_reserved_at=NULL,
        updated_at=clock_timestamp(),duration_seconds=COALESCE($4,
         ceil(extract(epoch FROM least(clock_timestamp(),capture_deadline_at)-created_at))::integer)
        WHERE (company_id,id,generation)=($1,$2,$3) AND status='recording' AND deletion_requested_at IS NULL")
        .bind(company).bind(id).bind(generation).bind(duration).execute(&mut *tx).await?;
    if result.rows_affected() != 1 {
        return Err(hidden());
    }
    enqueue(tx, meeting, generation, "transcribe_audio", 0).await
}

#[async_trait::async_trait]
impl MeetingRecordingStore for PostgresPersistence {
    async fn preflight(&self, target: UploadTarget) -> AppResult<()> {
        let mut tx = requester_tx(self, target.actor, target.meeting).await?;
        if !capture_enabled(&mut tx, target.meeting).await? {
            return Err(hidden());
        }
        let row = recording(&mut tx, target.meeting).await?;
        row.open_for_chunk(database_now(&mut tx).await?)?;
        if target.sequence as i32 > row.next_seq {
            return Err(conflict("The chunk sequence has a gap."));
        }
        tx.commit().await?;
        Ok(())
    }

    async fn reserve(
        &self,
        target: UploadTarget,
        bytes: usize,
        digest: [u8; 32],
        container: Option<AudioContentType>,
    ) -> AppResult<ChunkClaim> {
        if target.sequence >= CHUNK_COUNT || !(1..=CHUNK_BYTES).contains(&bytes) {
            return Err(bad_request("Recording chunk exceeds the capture limits."));
        }
        let mut tx = requester_tx(self, target.actor, target.meeting).await?;
        if !capture_enabled(&mut tx, target.meeting).await? {
            return Err(hidden());
        }
        let row = recording(&mut tx, target.meeting).await?;
        let now = database_now(&mut tx).await?;
        row.open_for_chunk(now)?;
        let existing = chunk(&mut tx, target).await?;
        if let Some(existing) = existing.as_ref() {
            if existing.sha256 != digest.as_slice() || existing.byte_len != bytes as i32 {
                return Err(conflict(
                    "This chunk sequence already has a different digest.",
                ));
            }
            if existing.write_state == "verified" {
                return Ok(ChunkClaim::Verified);
            }
            if existing
                .write_deadline_at
                .is_some_and(|deadline| deadline > now)
            {
                return Ok(ChunkClaim::Pending);
            }
        }
        if target.sequence as i32 != row.next_seq {
            return Err(conflict("The chunk sequence has a gap."));
        }
        if row
            .verified_bytes
            .checked_add(bytes as i64)
            .is_none_or(|total| {
                total > STT_AUDIO_LIMIT as i64
                    || row
                        .expected_file_bytes
                        .is_some_and(|expected| total > expected)
            })
        {
            return Err(bad_request("The recording exceeds its byte limit."));
        }
        let mime = match row.mime.as_deref() {
            Some(mime) => audio_mime(mime)?,
            None => container.ok_or_else(|| bad_request("Unsupported audio container."))?,
        };
        if let Some(attempt) = existing.as_ref().and_then(|chunk| chunk.object_attempt_id) {
            sqlx::query("UPDATE meeting_objects SET write_settled_at=clock_timestamp()
                WHERE (company_id,meeting_session_id,id)=($1,$2,$3) AND encrypted_upload_session IS NULL
                    AND write_settled_at IS NULL")
                .bind(target.meeting.company.as_uuid()).bind(target.meeting.session.as_uuid()).bind(attempt)
                .execute(&mut *tx).await?;
        }
        let write = ChunkWrite {
            target,
            generation: row.generation,
            id: Uuid::new_v4(),
            execution: Uuid::new_v4(),
            deadline: now + chrono::Duration::seconds(30),
            key: audio_chunk_key(target.meeting, target.sequence, &digest),
            mime,
            bytes,
            digest,
            repair: existing.is_some(),
        };
        if !reserve_meeting_object_on(&mut tx, &object_reservation(&write)).await? {
            return Err(hidden());
        }
        sqlx::query(
            "INSERT INTO meeting_audio_chunks(meeting_session_id,seq,company_id,sha256,byte_len,write_state,object_attempt_id)
             VALUES ($1,$2,$3,$4,$5,'reserved',$6) ON CONFLICT(meeting_session_id,seq)
             DO UPDATE SET object_attempt_id=excluded.object_attempt_id",
        ).bind(target.meeting.session.as_uuid()).bind(target.sequence as i32).bind(target.meeting.company.as_uuid())
            .bind(digest.as_slice()).bind(bytes as i32).bind(write.id).execute(&mut *tx).await?;
        sqlx::query("UPDATE meeting_recordings SET mime=COALESCE(mime,$3) WHERE (company_id,meeting_session_id)=($1,$2)")
            .bind(target.meeting.company.as_uuid()).bind(target.meeting.session.as_uuid())
            .bind(mime.mime_and_extension().0).execute(&mut *tx).await?;
        if write.repair {
            enqueue_writer_recovery(&mut tx, target.meeting, row.generation).await?;
        }
        tx.commit().await?;
        Ok(ChunkClaim::Write(write))
    }

    async fn install_upload_session(
        &self,
        write: &ChunkWrite,
        session: &SecretString,
    ) -> AppResult<bool> {
        let Ok(mut tx) = requester_tx(self, write.target.actor, write.target.meeting).await else {
            return Ok(false);
        };
        if !capture_enabled(&mut tx, write.target.meeting).await? {
            return Ok(false);
        }
        let row = recording(&mut tx, write.target.meeting).await?;
        if row.generation != write.generation
            || row.next_seq != write.target.sequence as i32
            || row.open_for_chunk(database_now(&mut tx).await?).is_err()
        {
            return Ok(false);
        }
        let cipher = self.credential_cipher()?;
        let envelope = cipher.seal_envelope(
            &capture_upload_context(write.target.meeting, write.id),
            session,
        )?;
        let installed = sqlx::query("UPDATE meeting_objects AS object SET encrypted_upload_session=$6
            FROM meeting_audio_chunks AS chunk
            WHERE (object.company_id,object.meeting_session_id,object.id,object.generation,object.write_attempt)=($1,$2,$3,$4,$5)
                AND object.state='reserved' AND object.encrypted_upload_session IS NULL AND object.write_settled_at IS NULL
                AND (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)=($1,$2,$3)
                AND object.write_deadline_at>clock_timestamp()")
            .bind(write.target.meeting.company.as_uuid()).bind(write.target.meeting.session.as_uuid())
            .bind(write.id).bind(write.generation).bind(write.execution).bind(envelope)
            .execute(&mut *tx).await?.rows_affected()==1;
        tx.commit().await?;
        Ok(installed)
    }

    async fn settle_unstarted(&self, write: &ChunkWrite) -> AppResult<()> {
        sqlx::query(
            "UPDATE meeting_objects SET write_settled_at=clock_timestamp()
            WHERE (company_id,meeting_session_id,id,generation,write_attempt)=($1,$2,$3,$4,$5)
                AND write_settled_at IS NULL AND encrypted_upload_session IS NULL",
        )
        .bind(write.target.meeting.company.as_uuid())
        .bind(write.target.meeting.session.as_uuid())
        .bind(write.id)
        .bind(write.generation)
        .bind(write.execution)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn write_acknowledged(&self, write: &ChunkWrite) -> AppResult<()> {
        sqlx::query(
            "UPDATE meeting_objects SET write_settled_at=clock_timestamp(),encrypted_upload_session=NULL
            WHERE (company_id,meeting_session_id,id,generation,write_attempt)=($1,$2,$3,$4,$5)
                AND encrypted_upload_session IS NOT NULL",
        )
        .bind(write.target.meeting.company.as_uuid())
        .bind(write.target.meeting.session.as_uuid())
        .bind(write.id)
        .bind(write.generation)
        .bind(write.execution)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn chunk_live(&self, write: &ChunkWrite) -> AppResult<bool> {
        let mut tx = match requester_tx(self, write.target.actor, write.target.meeting).await {
            Ok(tx) => tx,
            Err(AppError::NotFound(_) | AppError::Forbidden(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        if !capture_enabled(&mut tx, write.target.meeting).await? {
            return Ok(false);
        }
        let live = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_sessions AS session
            JOIN meeting_audio_chunks AS chunk ON (chunk.company_id,chunk.meeting_session_id)=(session.company_id,session.id)
            JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)
             =(chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
            WHERE (session.company_id,session.id,session.generation,session.requested_by_user_id)=($1,$2,$3,$4)
              AND (object.id,object.write_attempt)=($5,$6) AND object.write_deadline_at>clock_timestamp()
              AND session.status='recording' AND session.deletion_requested_at IS NULL AND session.capture_deadline_at>clock_timestamp())")
            .bind(write.target.meeting.company.as_uuid()).bind(write.target.meeting.session.as_uuid())
            .bind(write.generation).bind(write.target.actor.user).bind(write.id).bind(write.execution)
            .fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(live)
    }

    async fn seal_chunk(&self, write: &ChunkWrite, verified: &[u8]) -> AppResult<bool> {
        let Ok(mut tx) = requester_tx(self, write.target.actor, write.target.meeting).await else {
            return Ok(false);
        };
        if !capture_enabled(&mut tx, write.target.meeting).await? {
            return Ok(false);
        }
        let row = recording(&mut tx, write.target.meeting).await?;
        if row.generation != write.generation
            || row.next_seq != write.target.sequence as i32
            || row.open_for_chunk(database_now(&mut tx).await?).is_err()
        {
            return Ok(false);
        }
        let verified_object =
            verify_meeting_object_on(&mut tx, &object_reservation(write), verified).await?;
        if !verified_object {
            tx.commit().await?;
            return Ok(false);
        }
        let changed = sqlx::query("UPDATE meeting_audio_chunks SET write_state='verified'
            WHERE (company_id,meeting_session_id,seq,object_attempt_id)=($1,$2,$3,$4) AND write_state='reserved'")
            .bind(write.target.meeting.company.as_uuid()).bind(write.target.meeting.session.as_uuid())
            .bind(write.target.sequence as i32).bind(write.id).execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Ok(false);
        }
        sqlx::query(
            "UPDATE meeting_recordings SET next_seq=next_seq+1,verified_bytes=verified_bytes+$3,
            last_verified_at=clock_timestamp() WHERE (company_id,meeting_session_id)=($1,$2)",
        )
        .bind(write.target.meeting.company.as_uuid())
        .bind(write.target.meeting.session.as_uuid())
        .bind(write.bytes as i64)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn finish(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        expected: FinishRecording,
    ) -> AppResult<MeetingAccepted> {
        let mut tx = requester_tx(self, actor, meeting).await?;
        let settings = lock_settings(&mut tx, actor.company.as_uuid()).await?;
        let row = recording(&mut tx, meeting).await?;
        if row.finish_requested_at.is_none()
            && !settings.recording_session_enabled(row.capture_source_epoch)
        {
            return Err(hidden());
        }
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::User(actor.user)).await?;
        let result = finish_on(&mut tx, meeting, &row, expected, false).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn cancel(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted> {
        let mut tx = requester_tx(self, actor, meeting).await?;
        lock_settings(&mut tx, actor.company.as_uuid()).await?;
        recording(&mut tx, meeting).await?;
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::User(actor.user)).await?;
        let result = cancel_on(&mut tx, meeting, Some(actor.user), true).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn finish_precheck(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<FinishPrecheck> {
        let mut tx = requester_tx(self, actor, meeting).await?;
        let row = recording(&mut tx, meeting).await?;
        tx.commit().await?;
        Ok(if row.finish_requested_at.is_some() {
            FinishPrecheck::Receipt
        } else if row.mode == "file" {
            FinishPrecheck::Inspect
        } else {
            FinishPrecheck::Direct
        })
    }

    async fn abandoned_recording(&self) -> AppResult<Option<AbandonedRecording>> {
        abandoned(self).await
    }

    async fn sweep_recording(
        &self,
        owner: WorkerId,
        candidate: AbandonedRecording,
        allowed: bool,
    ) -> AppResult<bool> {
        sweep(self, owner, candidate, allowed).await
    }

    async fn inspection_access(&self, job: RecordingJob) -> AppResult<bool> {
        let Some(mut tx) = inspection_requester_tx(self, job.meeting).await? else {
            return Ok(false);
        };
        let live = capture_enabled(&mut tx, job.meeting).await?
            && job_live(&mut tx, job).await?
            && inspection_budget_on(&mut tx, job).await?;
        tx.commit().await?;
        Ok(live)
    }

    async fn claim_recording_job(&self, owner: WorkerId) -> AppResult<Option<RecordingJob>> {
        claim(self, owner).await
    }

    async fn recording_job_live(&self, job: RecordingJob) -> AppResult<bool> {
        job_live(&mut *self.pool.acquire().await?, job).await
    }

    async fn inspection_work(
        &self,
        job: RecordingJob,
        destination: [u8; 32],
    ) -> AppResult<Option<InspectionWork>> {
        inspect_work(self, job, destination).await
    }

    async fn finish_inspection(
        &self,
        job: RecordingJob,
        result: InspectionResult,
    ) -> AppResult<()> {
        finish_inspection(self, job, result).await
    }

    async fn purge_uploads(&self, job: RecordingJob) -> AppResult<Vec<CaptureUploadObligation>> {
        let mut tx = self.pool.begin().await?;
        let settings = lock_settings(&mut tx, job.meeting.company.as_uuid()).await?;
        let row = recording(&mut tx, job.meeting).await?;
        if !job_live(&mut tx, job).await? {
            return Ok(Vec::new());
        }
        let retire_capture = matches!(job.kind, RecordingJobKind::Purge);
        if retire_capture
            && !arm_retirement(
                &mut tx,
                job,
                &row.status,
                settings.transcript_retention_days,
            )
            .await?
        {
            return Ok(Vec::new());
        }
        retire_unstarted_uploads(&mut tx, job.meeting, retire_capture).await?;
        let pending: Vec<(Uuid, Uuid, String, String)> = sqlx::query_as(
            "SELECT id,write_attempt,object_key,encrypted_upload_session FROM meeting_objects AS object
             WHERE (object.company_id,object.meeting_session_id)=($1,$2) AND object.kind='audio_chunk' AND object.encrypted_upload_session IS NOT NULL
                AND ($3 OR NOT EXISTS (SELECT 1 FROM meeting_audio_chunks AS chunk
                    WHERE (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)=
                          (object.company_id,object.meeting_session_id,object.id)))
             ORDER BY object.created_at,object.id LIMIT 3",
        )
        .bind(job.meeting.company.as_uuid())
        .bind(job.meeting.session.as_uuid())
        .bind(retire_capture)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let cipher = self.credential_cipher()?;
        pending
            .into_iter()
            .map(|(id, execution, key, envelope)| {
                Ok(CaptureUploadObligation {
                    id,
                    execution,
                    key: ObjectKey::new(key),
                    session: cipher
                        .open_envelope(&capture_upload_context(job.meeting, id), &envelope)?,
                })
            })
            .collect()
    }

    async fn record_fenced_upload(
        &self,
        job: RecordingJob,
        upload: CaptureUploadObligation,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        recording(&mut tx, job.meeting).await?;
        if !job_live(&mut tx, job).await? {
            return Ok(());
        }
        sqlx::query("UPDATE meeting_objects SET write_settled_at=clock_timestamp(),encrypted_upload_session=NULL
            WHERE (company_id,meeting_session_id,id,write_attempt,object_key)=($1,$2,$3,$4,$5)
                AND kind='audio_chunk' AND encrypted_upload_session IS NOT NULL")
            .bind(job.meeting.company.as_uuid()).bind(job.meeting.session.as_uuid())
            .bind(upload.id).bind(upload.execution).bind(upload.key.as_str()).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn purge_keys(&self, job: RecordingJob) -> AppResult<Vec<ObjectKey>> {
        if !matches!(job.kind, RecordingJobKind::Purge) || !self.recording_job_live(job).await? {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT object_key FROM meeting_objects
             WHERE (company_id,meeting_session_id)=($1,$2) AND kind='audio_chunk' AND state<>'purged'
               AND EXISTS(SELECT 1 FROM meeting_capture_retirement WHERE (company_id,meeting_session_id)=($1,$2))
             GROUP BY object_key HAVING bool_and(write_settled_at IS NOT NULL)
             ORDER BY object_key LIMIT 8",
        )
        .bind(job.meeting.company.as_uuid())
        .bind(job.meeting.session.as_uuid())
        .fetch_all(&self.pool)
        .await?;
        Ok(keys.into_iter().map(ObjectKey::new).collect())
    }

    async fn record_purged(&self, job: RecordingJob, key: &ObjectKey) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        recording(&mut tx, job.meeting).await?;
        if !job_live(&mut tx, job).await? {
            return Ok(());
        }
        sqlx::query("UPDATE meeting_objects SET state='purged' WHERE (company_id,meeting_session_id,object_key)=($1,$2,$3)
            AND kind='audio_chunk' AND write_settled_at IS NOT NULL
            AND EXISTS(SELECT 1 FROM meeting_capture_retirement WHERE (company_id,meeting_session_id)=($1,$2))")
            .bind(job.meeting.company.as_uuid()).bind(job.meeting.session.as_uuid()).bind(key.as_str())
            .execute(&mut *tx).await?;
        sqlx::query("DELETE FROM meeting_audio_chunks AS chunk USING meeting_objects AS object
            WHERE (chunk.company_id,chunk.meeting_session_id)=($1,$2)
              AND (object.company_id,object.meeting_session_id,object.id)=(chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
              AND object.kind='audio_chunk' AND object.object_key=$3 AND object.state='purged'
              AND object.write_settled_at IS NOT NULL")
            .bind(job.meeting.company.as_uuid()).bind(job.meeting.session.as_uuid()).bind(key.as_str()).execute(&mut *tx).await?;
        if job_live(&mut tx, job).await? {
            tx.commit().await?;
        }
        Ok(())
    }

    async fn finish_purge(&self, job: RecordingJob, made_progress: bool) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        recording(&mut tx, job.meeting).await?;
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_objects AS object
            WHERE (object.company_id,object.meeting_session_id)=($1,$2) AND object.kind='audio_chunk' AND object.state<>'purged'
                AND ($3 OR (object.encrypted_upload_session IS NOT NULL AND NOT EXISTS (
                    SELECT 1 FROM meeting_audio_chunks AS chunk WHERE
                    (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)=
                    (object.company_id,object.meeting_session_id,object.id)))))",
        )
        .bind(job.meeting.company.as_uuid())
        .bind(job.meeting.session.as_uuid())
        .bind(matches!(job.kind, RecordingJobKind::Purge))
        .fetch_one(&mut *tx)
        .await?;
        if settle(
            &mut tx,
            job,
            match (pending, made_progress) {
                (false, _) => "done",
                (true, true) => "progress",
                (true, false) => "pending",
            },
            "object_purge_unresolved",
        )
        .await?
        {
            tx.commit().await?;
        }
        Ok(())
    }
}

async fn arm_retirement(
    tx: &mut PgConnection,
    job: RecordingJob,
    status: &str,
    retention_days: i32,
) -> AppResult<bool> {
    let (company, session) = (job.meeting.company.as_uuid(), job.meeting.session.as_uuid());
    sqlx::query(
        "INSERT INTO meeting_capture_retirement(company_id,meeting_session_id,generation)
        SELECT $1,$2,$3 FROM meeting_sessions WHERE (company_id,id,generation)=($1,$2,$3)
        AND (status IN ('cancelled','completed') OR (status='failed'
            AND terminal_at+($4::integer*interval '1 day')<=clock_timestamp()))
        ON CONFLICT(company_id,meeting_session_id) DO NOTHING",
    )
    .bind(company)
    .bind(session)
    .bind(job.generation)
    .bind(retention_days)
    .execute(&mut *tx)
    .await?;
    if matches!(status, "cancelled" | "completed" | "failed") {
        return Ok(sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM meeting_capture_retirement
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3))",
        )
        .bind(company)
        .bind(session)
        .bind(job.generation)
        .fetch_one(tx)
        .await?);
    }
    Ok(false)
}

pub(super) fn capture_upload_context(meeting: ScopedMeeting, attempt: Uuid) -> CredentialContext {
    CredentialContext::meeting_credential(
        meeting.company.as_uuid(),
        attempt,
        MeetingCredentialSlot::CaptureUploadSession,
    )
}

async fn retire_unstarted_uploads(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    cancelled: bool,
) -> AppResult<()> {
    // While holding the session, a retired or cancelled attempt cannot install a capability later.
    sqlx::query("UPDATE meeting_objects AS object SET write_settled_at=clock_timestamp()
        WHERE (object.company_id,object.meeting_session_id)=($1,$2) AND object.kind='audio_chunk' AND object.state='reserved'
            AND object.encrypted_upload_session IS NULL AND object.write_settled_at IS NULL
            AND ($3 OR NOT EXISTS (SELECT 1 FROM meeting_audio_chunks AS chunk
                WHERE (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)=
                      (object.company_id,object.meeting_session_id,object.id)))")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(cancelled).execute(tx).await?;
    Ok(())
}

async fn enqueue_writer_recovery(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    generation: i64,
) -> AppResult<()> {
    // The verified capture keeps its key. This action only closes detached writers before later erasure.
    sqlx::query("INSERT INTO meeting_jobs AS job(company_id,meeting_session_id,generation,action)
        SELECT $1,$2,$3,'fence_capture_uploads' WHERE EXISTS (SELECT 1 FROM meeting_objects AS object
            WHERE (object.company_id,object.meeting_session_id)=($1,$2) AND object.kind='audio_chunk' AND object.encrypted_upload_session IS NOT NULL
                AND NOT EXISTS(SELECT 1 FROM meeting_audio_chunks AS chunk
                    WHERE (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)=
                          (object.company_id,object.meeting_session_id,object.id)))
        ON CONFLICT(company_id,meeting_session_id,action,generation) DO UPDATE
            SET state='pending',available_at=clock_timestamp(),attempts=0,failure_code=NULL
            WHERE job.state IN ('done','failed')")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(generation).execute(tx).await?;
    Ok(())
}

async fn abandoned(p: &PostgresPersistence) -> AppResult<Option<AbandonedRecording>> {
    let candidate: Option<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT session.company_id,session.id,recording.mode FROM meeting_sessions AS session
            JOIN meeting_recordings AS recording ON (recording.company_id,recording.meeting_session_id)=(session.company_id,session.id)
         WHERE session.status='recording' AND session.deletion_requested_at IS NULL AND recording.finish_requested_at IS NULL
            AND (session.capture_deadline_at<=clock_timestamp()
              OR COALESCE(recording.last_verified_at,recording.started_at)<=clock_timestamp()-interval '5 minutes')
            AND NOT EXISTS (SELECT 1 FROM meeting_objects AS object
                WHERE (object.company_id,object.meeting_session_id)=(session.company_id,session.id)
                  AND object.state='reserved' AND object.write_deadline_at>clock_timestamp())
         ORDER BY COALESCE(recording.last_verified_at,recording.started_at),session.id LIMIT 1",
    ).fetch_optional(&p.pool).await?;
    Ok(candidate.map(|(company, id, mode)| AbandonedRecording {
        meeting: ScopedMeeting {
            company: CompanyId::new(company),
            session: MeetingSessionId::new(id),
        },
        file: mode == "file",
    }))
}

async fn sweep(
    p: &PostgresPersistence,
    owner: WorkerId,
    candidate: AbandonedRecording,
    allowed: bool,
) -> AppResult<bool> {
    let meeting = candidate.meeting;
    let (company, id) = (meeting.company.as_uuid(), meeting.session.as_uuid());
    let requester = inspection_requester_tx(p, meeting).await?;
    let authorized = requester.is_some() && allowed;
    let mut tx = match requester {
        Some(tx) => tx,
        None => {
            let mut tx = p.pool.begin().await?;
            if !super::leases::lock_company_custody(&mut tx, meeting.company).await? {
                return Ok(false);
            }
            tx
        }
    };
    let settings = lock_settings(&mut tx, company).await?;
    let row = recording(&mut tx, meeting).await?;
    if row.status != "recording" || row.fenced || row.finish_requested_at.is_some() {
        return Ok(false);
    }
    let due: bool = sqlx::query_scalar("SELECT session.capture_deadline_at<=clock_timestamp()
        OR COALESCE(recording.last_verified_at,recording.started_at)<=clock_timestamp()-interval '5 minutes'
        FROM meeting_sessions AS session JOIN meeting_recordings AS recording
        ON (recording.company_id,recording.meeting_session_id)=(session.company_id,session.id)
        WHERE (session.company_id,session.id)=($1,$2)")
        .bind(company).bind(id).fetch_one(&mut *tx).await?;
    if !due {
        return Ok(false);
    }
    set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(owner)).await?;
    if !authorized
        || !settings.recording_session_enabled(row.capture_source_epoch)
        || row.next_seq == 0
        || (row.mode == "file" && !row.complete_file())
    {
        cancel_on(&mut tx, meeting, None, true).await?;
    } else {
        // Only the confirmed prefix is recoverable. The physical attempt remains in custody.
        sqlx::query(
            "DELETE FROM meeting_audio_chunks AS chunk USING meeting_objects AS object
          WHERE (chunk.company_id,chunk.meeting_session_id)=($1,$2)
            AND (object.company_id,object.meeting_session_id,object.id)=
              (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
            AND chunk.write_state='reserved' AND object.write_deadline_at<=clock_timestamp()",
        )
        .bind(company)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        retire_unstarted_uploads(&mut tx, meeting, false).await?;
        enqueue_writer_recovery(&mut tx, meeting, row.generation).await?;
        finish_on(
            &mut tx,
            meeting,
            &row,
            FinishRecording {
                last_sequence: (row.next_seq - 1) as u32,
                total_bytes: row.verified_bytes as usize,
            },
            row.mode == "microphone",
        )
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

#[derive(sqlx::FromRow)]
struct JobRow {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    meeting_session_id: Uuid,
    generation: i64,
    action: String,
}

pub(super) const RECORDING_JOB_ELIGIBILITY: &str = "((job.action='inspect_audio' AND session.status='recording' AND session.deletion_requested_at IS NULL)
                 OR (job.action='purge_objects' AND session.deletion_requested_at IS NULL
                    AND (session.status IN ('completed','cancelled') OR (session.status='failed' AND (
                        EXISTS(SELECT 1 FROM meeting_capture_retirement AS retirement
                          WHERE (retirement.company_id,retirement.meeting_session_id)=(session.company_id,session.id))
                        OR EXISTS(SELECT 1 FROM company_meeting_settings AS settings WHERE settings.company_id=session.company_id
                          AND session.terminal_at+(settings.transcript_retention_days*interval '1 day')<=clock_timestamp())))))
                 OR (job.action='fence_capture_uploads' AND session.status IN ('recording','transcribing','completed','failed')
                        AND session.deletion_requested_at IS NULL))";

async fn claim(
    persistence: &PostgresPersistence,
    owner: WorkerId,
) -> AppResult<Option<RecordingJob>> {
    let row: Option<JobRow> = sqlx::query_as(
        &format!("WITH candidate AS (
            SELECT job.id FROM meeting_jobs AS job
            JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
                (job.company_id,job.meeting_session_id,job.generation)
            WHERE job.action IN ('inspect_audio','purge_objects','fence_capture_uploads') AND session.source='in_person'
              AND {RECORDING_JOB_ELIGIBILITY}
              AND ((job.state='pending' AND job.available_at<=clock_timestamp())
                OR (job.state='leased' AND job.lease_expires_at<=clock_timestamp()))
            ORDER BY CASE job.state WHEN 'leased' THEN job.lease_expires_at ELSE job.available_at END, job.id
            LIMIT 1 FOR UPDATE OF job SKIP LOCKED
        ) UPDATE meeting_jobs AS job SET state='leased', attempts=job.attempts+1,lease_owner=$1,
              lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
          FROM candidate WHERE job.id=candidate.id
          RETURNING job.id,job.company_id,job.lease_owner,job.lease_execution,job.lease_expires_at,
            job.meeting_session_id,job.generation,job.action"),
    ).bind(owner.as_uuid()).fetch_optional(&persistence.pool).await?;
    Ok(row.map(|row| RecordingJob {
        lease: row.lease.lease(MeetingJobId::new),
        meeting: ScopedMeeting {
            company: CompanyId::new(row.lease.company_id),
            session: MeetingSessionId::new(row.meeting_session_id),
        },
        generation: row.generation,
        kind: match row.action.as_str() {
            "inspect_audio" => RecordingJobKind::Inspect,
            "fence_capture_uploads" => RecordingJobKind::FenceUploads,
            _ => RecordingJobKind::Purge,
        },
    }))
}

async fn job_live(tx: &mut PgConnection, job: RecordingJob) -> AppResult<bool> {
    Ok(sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM meeting_jobs AS job
        JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=
          (job.company_id,job.meeting_session_id,job.generation)
        WHERE (job.company_id,job.meeting_session_id,job.id,job.generation)=($1,$2,$3,$4)
            AND (job.lease_owner,job.lease_execution)=($5,$6) AND job.state='leased'
            AND job.lease_expires_at>clock_timestamp()
            AND {RECORDING_JOB_ELIGIBILITY})"
    ))
    .bind(job.meeting.company.as_uuid())
    .bind(job.meeting.session.as_uuid())
    .bind(job.lease.row.as_uuid())
    .bind(job.generation)
    .bind(job.lease.owner.as_uuid())
    .bind(job.lease.execution.as_uuid())
    .fetch_one(tx)
    .await?)
}

async fn settle(
    tx: &mut PgConnection,
    job: RecordingJob,
    state: &str,
    reason: &str,
) -> AppResult<bool> {
    Ok(sqlx::query("UPDATE meeting_jobs SET
            state=CASE WHEN $7='progress' THEN 'pending'
                WHEN $7='pending' AND attempts>=16 THEN 'failed' ELSE $7 END,
            failure_code=CASE WHEN $7 IN ('done','progress') THEN NULL ELSE $8 END,
            available_at=CASE WHEN $7='progress' THEN clock_timestamp()
                ELSE clock_timestamp()+least(2^least(attempts,7),180)*interval '1 second' END,
            attempts=CASE WHEN $7='progress' THEN 0 ELSE attempts END,
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id,id,generation)=($1,$2,$3,$4)
            AND (lease_owner,lease_execution)=($5,$6) AND state='leased' AND lease_expires_at>clock_timestamp()")
        .bind(job.meeting.company.as_uuid()).bind(job.meeting.session.as_uuid()).bind(job.lease.row.as_uuid())
        .bind(job.generation).bind(job.lease.owner.as_uuid()).bind(job.lease.execution.as_uuid())
        .bind(state).bind(reason).execute(tx).await?.rows_affected()==1)
}

async fn inspection_budget_on(tx: &mut PgConnection, job: RecordingJob) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(recording.finish_requested_at+interval '10 minutes'>clock_timestamp(),false)
            AND job.attempts<=16
         FROM meeting_recordings AS recording JOIN meeting_jobs AS job
           ON (recording.company_id,recording.meeting_session_id)=(job.company_id,job.meeting_session_id)
         WHERE (job.company_id,job.meeting_session_id,job.id)=($1,$2,$3)",
    ).bind(job.meeting.company.as_uuid()).bind(job.meeting.session.as_uuid()).bind(job.lease.row.as_uuid())
        .fetch_optional(tx).await?.unwrap_or(false))
}

async fn inspect_work(
    p: &PostgresPersistence,
    job: RecordingJob,
    destination: [u8; 32],
) -> AppResult<Option<InspectionWork>> {
    let Some(mut tx) = inspection_requester_tx(p, job.meeting).await? else {
        return Ok(None);
    };
    let company = job.meeting.company.as_uuid();
    let id = job.meeting.session.as_uuid();
    let settings = lock_settings(&mut tx, company).await?;
    let row = recording(&mut tx, job.meeting).await?;
    if !job_live(&mut tx, job).await?
        || !inspection_budget_on(&mut tx, job).await?
        || !row.complete_file()
        || row.finish_requested_at.is_none()
        || !settings.recording_session_enabled(row.capture_source_epoch)
    {
        return Ok(None);
    }
    let saved: Option<Vec<u8>> = sqlx::query_scalar(
        "UPDATE meeting_recordings
        SET stt_destination_sha256=COALESCE(stt_destination_sha256,$3)
        WHERE (company_id,meeting_session_id)=($1,$2)
            AND (stt_destination_sha256 IS NULL OR stt_destination_sha256=$3)
        RETURNING stt_destination_sha256",
    )
    .bind(company)
    .bind(id)
    .bind(destination.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    if saved.is_none() {
        return Ok(None);
    }
    let rows: Vec<(String, i32, Vec<u8>)> = sqlx::query_as(
        "SELECT object.object_key,chunk.byte_len,chunk.sha256 FROM meeting_audio_chunks AS chunk
         JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=
            (chunk.company_id,chunk.meeting_session_id,chunk.object_attempt_id)
         WHERE (chunk.company_id,chunk.meeting_session_id)=($1,$2)
            AND chunk.write_state='verified' AND object.state='verified' AND object.generation=$3 ORDER BY chunk.seq",
    ).bind(company).bind(id).bind(job.generation).fetch_all(&mut *tx).await?;
    if rows.len() != row.next_seq as usize
        || rows
            .iter()
            .map(|(_, bytes, _)| i64::from(*bytes))
            .sum::<i64>()
            != row.verified_bytes
    {
        return Ok(None);
    }
    let chunks = rows
        .into_iter()
        .map(|(key, bytes, sha256)| {
            Ok(VerifiedChunk {
                key: ObjectKey::new(key),
                bytes: bytes as usize,
                sha256: sha256.try_into().map_err(|_| hidden())?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let mime = audio_mime(row.mime.as_deref().ok_or_else(hidden)?)?;
    let maximum_ms = row.maximum_ms(settings.max_meeting_duration_minutes);
    tx.commit().await?;
    Ok(Some(InspectionWork {
        chunks,
        mime,
        maximum_ms,
    }))
}

async fn inspection_requester_tx(
    p: &PostgresPersistence,
    meeting: ScopedMeeting,
) -> AppResult<Option<Transaction<'_, Postgres>>> {
    let hint = super::admission::session_target(&mut *p.pool.acquire().await?, meeting).await;
    let user = match hint {
        Ok(hint) => hint.requested_by_user_id,
        Err(AppError::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let Some(user) = user else {
        return Ok(None);
    };
    match requester_tx(
        p,
        MeetingActor {
            company: meeting.company,
            user,
        },
        meeting,
    )
    .await
    {
        Ok(tx) => Ok(Some(tx)),
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn finish_inspection(
    p: &PostgresPersistence,
    job: RecordingJob,
    result: InspectionResult,
) -> AppResult<()> {
    let company = job.meeting.company.as_uuid();
    let requester = inspection_requester_tx(p, job.meeting).await?;
    let authorized = requester.is_some();
    let mut tx = match requester {
        Some(tx) => tx,
        None => {
            let mut tx = p.pool.begin().await?;
            if !super::leases::lock_company_custody(&mut tx, job.meeting.company).await? {
                return Ok(());
            }
            tx
        }
    };
    let settings = lock_settings(&mut tx, company).await?;
    let row = recording(&mut tx, job.meeting).await?;
    if !job_live(&mut tx, job).await? {
        return Ok(());
    }
    let (attempts, within_budget): (i32,bool) = sqlx::query_as(
        "SELECT job.attempts,recording.finish_requested_at+interval '10 minutes'>clock_timestamp()
           FROM meeting_jobs AS job JOIN meeting_recordings AS recording
              ON (recording.company_id,recording.meeting_session_id)=(job.company_id,job.meeting_session_id)
          WHERE job.id=$1 FOR UPDATE OF job",
    ).bind(job.lease.row.as_uuid()).fetch_one(&mut *tx).await?;
    if matches!(result, InspectionResult::Retry)
        && authorized
        && settings.recording_session_enabled(row.capture_source_epoch)
        && within_budget
        && attempts < 16
    {
        if settle(&mut tx, job, "pending", "inspection_retry").await? {
            tx.commit().await?;
        }
        return Ok(());
    }
    set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(job.lease.owner)).await?;
    let duration = match result {
        InspectionResult::Duration(duration)
            if authorized
                && within_budget
                && attempts <= 16
                && settings.recording_session_enabled(row.capture_source_epoch)
                && row.complete_file()
                && duration > 0
                && duration <= row.maximum_ms(settings.max_meeting_duration_minutes) =>
        {
            Some(duration)
        }
        _ => None,
    };
    if let Some(duration) = duration {
        seal_recording(&mut tx, job.meeting, job.generation, Some(duration)).await?;
    } else {
        // Settle the active inspection first so cancellation only invalidates other work.
        if !settle(&mut tx, job, "failed", "inspection_unresolved").await? {
            return Ok(());
        }
        cancel_on(&mut tx, job.meeting, None, true).await?;
        tx.commit().await?;
        return Ok(());
    }
    if settle(&mut tx, job, "done", "").await? {
        tx.commit().await?;
    }
    Ok(())
}
