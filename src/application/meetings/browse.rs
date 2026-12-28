use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    entities::meeting::ScopedMeeting,
};

use super::{
    dispatch::MeetingActor,
    ports::MeetingObjectStorage,
    transcript::{CanonicalTranscript, ExportKind},
    transcription::{ExportEntry, verify_private},
};

pub const MEETINGS_PAGE: i64 = 30;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MeetingRow {
    pub id: Uuid,
    pub title: String,
    pub source: String,
    pub status: String,
    pub visibility: String,
    pub access_level: i16,
    pub channel_id: Option<Uuid>,
    pub thread_id: Option<Uuid>,
    pub scheduled_start_at: Option<DateTime<Utc>>,
    pub capture_deadline_at: Option<DateTime<Utc>>,
    pub active_since: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub can_control: bool,
    pub can_delete: bool,
    pub can_recover_audio: bool,
}

#[derive(Clone, Copy)]
pub struct MeetingPagePosition {
    pub updated_at: DateTime<Utc>,
    pub id: Uuid,
}

#[derive(Clone, Copy)]
pub struct MeetingPanelScope {
    pub actor: MeetingActor,
    pub channel: Option<Uuid>,
}

#[derive(Clone, Copy, Default)]
pub struct MeetingControls {
    pub remote: bool,
    pub record: bool,
    pub inspect_file: bool,
}

pub struct MeetingPanel {
    pub rows: Vec<MeetingRow>,
    pub more: bool,
    pub controls: MeetingControls,
}

#[derive(Clone, Deserialize)]
pub struct MeetingDestination {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
}

pub struct TranscriptRead {
    pub generation: i64,
    pub manifest: Uuid,
    pub attempt: Uuid,
    pub entry: ExportEntry,
}

#[async_trait]
pub trait MeetingBrowserStore: Send + Sync {
    async fn panel(
        &self,
        scope: MeetingPanelScope,
        after: Option<MeetingPagePosition>,
    ) -> AppResult<MeetingPanel>;
    async fn meeting(&self, actor: MeetingActor, meeting: ScopedMeeting) -> AppResult<MeetingRow>;
    async fn destinations(
        &self,
        actor: MeetingActor,
        level: i16,
    ) -> AppResult<Vec<MeetingDestination>>;
    async fn transcript(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        kind: ExportKind,
    ) -> AppResult<TranscriptRead>;
}

pub struct MeetingBrowser {
    pub store: Arc<dyn MeetingBrowserStore>,
    pub storage: Option<Arc<dyn MeetingObjectStorage>>,
}

impl MeetingBrowser {
    pub async fn read_export(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        kind: ExportKind,
    ) -> AppResult<Vec<u8>> {
        let read = self.store.transcript(actor, meeting, kind).await?;
        let storage = self.storage.as_deref().ok_or_else(hidden)?;
        let bytes = verify_private(storage, &read.entry)
            .await
            .map_err(|_| hidden())?;
        let current = self.store.transcript(actor, meeting, kind).await?;
        if (read.generation, read.manifest, read.attempt)
            != (current.generation, current.manifest, current.attempt)
        {
            return Err(hidden());
        }
        Ok(bytes)
    }

    pub async fn read_transcript(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<CanonicalTranscript> {
        let bytes = self.read_export(actor, meeting, ExportKind::Json).await?;
        let transcript: CanonicalTranscript =
            serde_json::from_slice(&bytes).map_err(|_| hidden())?;
        if transcript.meeting_session_id != meeting.session {
            return Err(hidden());
        }
        Ok(transcript)
    }
}

fn hidden() -> AppError {
    AppError::NotFound("Meeting is unavailable.".into())
}
