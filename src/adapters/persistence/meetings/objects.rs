use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    entities::{meeting::ScopedMeeting, value_objects::ObjectKey},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingObjectKind {
    AudioChunk,
    TranscriptJson,
    TranscriptMarkdown,
    RetainedAudio,
}

impl MeetingObjectKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::AudioChunk => "audio_chunk",
            Self::TranscriptJson => "transcript_json",
            Self::TranscriptMarkdown => "transcript_markdown",
            Self::RetainedAudio => "retained_audio",
        }
    }
}

pub struct MeetingObjectReservation {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub id: Uuid,
    pub key: ObjectKey,
    pub kind: MeetingObjectKind,
    pub byte_len: i64,
    pub sha256: [u8; 32],
    pub attempt: Uuid,
    pub deadline: DateTime<Utc>,
}

pub fn audio_chunk_key(meeting: ScopedMeeting, seq: u32, digest: &[u8; 32]) -> ObjectKey {
    let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    ObjectKey::new(format!(
        "meetings/{}/{}/capture/{seq}/{hash}",
        meeting.company.as_uuid(),
        meeting.session.as_uuid(),
    ))
}

pub async fn reserve_meeting_object_on(
    tx: &mut PgConnection,
    record: &MeetingObjectReservation,
) -> AppResult<bool> {
    let meeting = record.meeting;
    let live: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM meeting_sessions
            WHERE (company_id,id,generation)=($1,$2,$3) AND deletion_requested_at IS NULL
                AND status IN ('recording','transcribing') FOR UPDATE",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(record.generation)
    .fetch_optional(&mut *tx)
    .await?;
    if live.is_none() {
        return Ok(false);
    }
    let inserted = sqlx::query(
        "INSERT INTO meeting_objects(id,company_id,meeting_session_id,generation,object_key,
            kind,byte_len,sha256,write_attempt,write_deadline_at)
          VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT DO NOTHING",
    )
    .bind(record.id)
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .bind(record.generation)
    .bind(record.key.as_str())
    .bind(record.kind.as_str())
    .bind(record.byte_len)
    .bind(record.sha256.as_slice())
    .bind(record.attempt)
    .bind(record.deadline)
    .execute(tx)
    .await?
    .rows_affected();
    Ok(inserted == 1)
}

/// Settle only this physical attempt. A stale completion is a durable purge obligation.
pub async fn verify_meeting_object_on(
    tx: &mut PgConnection,
    record: &MeetingObjectReservation,
    bytes: &[u8],
) -> AppResult<bool> {
    let meeting = record.meeting;
    let owned: Option<bool> = sqlx::query_scalar(
        "SELECT generation=$3 AND deletion_requested_at IS NULL AND status IN ('recording','transcribing')
         FROM meeting_sessions WHERE (company_id,id)=($1,$2) FOR UPDATE",
    ).bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(record.generation)
        .fetch_optional(&mut *tx).await?;
    let digest: [u8; 32] = Sha256::digest(bytes).into();
    let verified =
        owned == Some(true) && bytes.len() as i64 == record.byte_len && digest == record.sha256;
    let state = if verified { "verified" } else { "purge_due" };
    let changed = sqlx::query(
        "UPDATE meeting_objects SET state=$5 WHERE (company_id,meeting_session_id,id,write_attempt)=($1,$2,$3,$4)
         AND generation=$6 AND object_key=$7 AND byte_len=$8 AND sha256=$9 AND state='reserved'
         AND (NOT $10 OR write_deadline_at > clock_timestamp())",
    ).bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(record.id)
        .bind(record.attempt).bind(state).bind(record.generation).bind(record.key.as_str())
        .bind(record.byte_len).bind(record.sha256.as_slice()).bind(verified).execute(tx).await?.rows_affected();
    Ok(verified && changed == 1)
}
