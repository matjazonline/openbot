use std::fmt;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJoinUrl, MeetingProviderAccountId, MeetingRequestId},
        transport::uuid_id,
        value_objects::ObjectKey,
    },
};

uuid_id!(ProviderSessionHandle);

pub const MAX_IN_PERSON_AUDIO_BYTES: usize = 24 * 1024 * 1024;
/// Effective file size after reserving space for the configured multipart envelope.
pub const STT_AUDIO_LIMIT: usize = 24_900_000;
pub const MAX_TRANSCRIPT_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_TRANSCRIPT_SEGMENTS: usize = 20_000;
pub const MAX_TRANSCRIPT_SPEAKERS: usize = 256;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeetingProviderKind {
    Recall,
    SelfHosted,
}

impl MeetingProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recall => "recall",
            Self::SelfHosted => "self_hosted",
        }
    }

    pub fn from_code(value: &str) -> Option<Self> {
        match value {
            "recall" => Some(Self::Recall),
            "self_hosted" => Some(Self::SelfHosted),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct ProviderAccount {
    pub company: CompanyId,
    pub id: MeetingProviderAccountId,
    pub kind: MeetingProviderKind,
    pub api_key: SecretString,
}

#[derive(Clone)]
pub struct WebhookAccount {
    pub company: CompanyId,
    pub id: MeetingProviderAccountId,
    pub kind: MeetingProviderKind,
    pub secret: SecretString,
}

pub struct DispatchBotRequest {
    pub id: MeetingRequestId,
    pub join_url: MeetingJoinUrl,
    pub display_name: String,
    pub admission_deadline: DateTime<Utc>,
    pub max_duration_seconds: u32,
    pub leave_when_alone_seconds: u16,
    pub callback_url: url::Url,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderEventKind {
    Waiting,
    Joined,
    Status,
    CompletionHint,
    Ready,
    Denied,
    Failed,
    Left,
}

impl ProviderEventKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Joined => "joined",
            Self::Status => "status",
            Self::CompletionHint => "completion_hint",
            Self::Ready => "ready",
            Self::Denied => "denied",
            Self::Failed => "failed",
            Self::Left => "left",
        }
    }

    pub fn from_code(value: &str) -> Option<Self> {
        match value {
            "waiting" => Some(Self::Waiting),
            "joined" => Some(Self::Joined),
            "status" => Some(Self::Status),
            "completion_hint" => Some(Self::CompletionHint),
            "ready" => Some(Self::Ready),
            "denied" => Some(Self::Denied),
            "failed" => Some(Self::Failed),
            "left" => Some(Self::Left),
            _ => None,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ProviderObservation {
    pub handle: ProviderSessionHandle,
    pub request: Option<MeetingRequestId>,
    pub kind: ProviderEventKind,
    pub event_at: DateTime<Utc>,
    pub capture_ended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    Retryable { after_seconds: Option<u64> },
    OutcomeUnknown,
    CreateNotSent,
    CreateRejected,
    Authentication,
    Refused,
    InvalidResponse,
    TooLarge,
    NotFound,
}

impl fmt::Display for ProviderError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Retryable { .. } => "meeting endpoint temporarily unavailable",
            Self::OutcomeUnknown => "meeting endpoint effect could not be reconciled",
            Self::CreateNotSent => "meeting create did not enter the transport",
            Self::CreateRejected => "meeting endpoint confirmed it did not create a bot",
            Self::Authentication => "meeting endpoint authentication failed",
            Self::Refused => "meeting endpoint refused the request",
            Self::InvalidResponse => "meeting endpoint response is invalid",
            Self::TooLarge => "meeting endpoint response exceeds its limit",
            Self::NotFound => "meeting endpoint resource is absent",
        })
    }
}

impl std::error::Error for ProviderError {}

pub type ProviderResult<T> = Result<T, ProviderError>;

#[async_trait]
pub trait MeetingBotProvider: Send + Sync {
    async fn dispatch_bot(
        &self,
        account: &ProviderAccount,
        request: &DispatchBotRequest,
    ) -> ProviderResult<ProviderSessionHandle>;
    async fn lookup_request(
        &self,
        account: &ProviderAccount,
        request: MeetingRequestId,
    ) -> ProviderResult<Option<ProviderObservation>>;
    async fn status(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<ProviderObservation>;
    async fn leave_meeting(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()>;
    async fn fetch_transcript(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<DiarizedTranscript>;
    async fn delete_provider_media(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()>;
}

pub trait MeetingProviderDirectory: Send + Sync {
    fn provider(&self, kind: MeetingProviderKind) -> Option<&dyn MeetingBotProvider>;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TranscriptSpeakerLabel {
    Unattributed,
    Observed { label: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptTimeRange {
    pub start_ms: u64,
    pub end_ms: u64,
}

impl TranscriptTimeRange {
    pub fn from_seconds(start: Option<f64>, end: Option<f64>) -> ProviderResult<Option<Self>> {
        match (start, end) {
            (None, None) => Ok(None),
            (Some(start), Some(end))
                if start.is_finite()
                    && start >= 0.0
                    && end.is_finite()
                    && end >= start
                    && end <= u32::MAX as f64 / 1000.0 =>
            {
                Ok(Some(Self {
                    start_ms: (start * 1000.0).round() as u64,
                    end_ms: (end * 1000.0).round() as u64,
                }))
            }
            _ => Err(ProviderError::InvalidResponse),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub times: Option<TranscriptTimeRange>,
    pub speaker: TranscriptSpeakerLabel,
    pub text: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiarizedTranscript {
    pub language: Option<String>,
    pub segments: Vec<TranscriptSegment>,
}

impl DiarizedTranscript {
    pub fn validate(self) -> ProviderResult<Self> {
        use std::collections::HashSet;
        if self.segments.len() > MAX_TRANSCRIPT_SEGMENTS {
            return Err(ProviderError::TooLarge);
        }
        if self.segments.is_empty()
            || self.language.as_deref().is_some_and(|language| {
                language.len() > 35
                    || language.is_empty()
                    || !language
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
            })
        {
            return Err(ProviderError::InvalidResponse);
        }
        let mut speakers = HashSet::new();
        let mut text_bytes = 0usize;
        for segment in &self.segments {
            if segment.text.trim().is_empty()
                || segment
                    .times
                    .is_some_and(|range| range.end_ms < range.start_ms)
            {
                return Err(ProviderError::InvalidResponse);
            }
            if let TranscriptSpeakerLabel::Observed { label } = &segment.speaker
                && (label.trim().is_empty()
                    || label.len() > 256
                    || label.chars().any(char::is_control))
            {
                return Err(ProviderError::InvalidResponse);
            }
            speakers.insert(&segment.speaker);
            text_bytes = text_bytes.saturating_add(segment.text.len());
            if speakers.len() > MAX_TRANSCRIPT_SPEAKERS || text_bytes > MAX_TRANSCRIPT_BYTES {
                return Err(ProviderError::TooLarge);
            }
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioContentType {
    Wav,
    Webm,
    Ogg,
    Mp3,
    Mp4,
    Flac,
}

impl AudioContentType {
    pub const fn mime_and_extension(self) -> (&'static str, &'static str) {
        match self {
            Self::Wav => ("audio/wav", "wav"),
            Self::Webm => ("audio/webm", "webm"),
            Self::Ogg => ("audio/ogg", "ogg"),
            Self::Mp3 => ("audio/mpeg", "mp3"),
            Self::Mp4 => ("audio/mp4", "m4a"),
            Self::Flac => ("audio/flac", "flac"),
        }
    }
}

#[async_trait]
pub trait SpeechToTextProvider: Send + Sync {
    fn max_audio_bytes(&self) -> usize;
    fn destination_fingerprint(&self) -> [u8; 32];
    async fn transcribe(
        &self,
        audio: bytes::Bytes,
        content_type: AudioContentType,
        language_hint: Option<&str>,
    ) -> ProviderResult<DiarizedTranscript>;
}

pub struct PrivateMeetingObject {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[async_trait]
pub trait MeetingObjectStorage: Send + Sync {
    fn supports_capture_upload(&self) -> bool;
    async fn begin_capture_upload(&self, key: &ObjectKey, mime: &str) -> AppResult<SecretString>;
    async fn upload_capture_bytes(
        &self,
        key: &ObjectKey,
        session: &SecretString,
        bytes: Vec<u8>,
    ) -> AppResult<()>;
    async fn fence_capture_upload(&self, key: &ObjectKey, session: &SecretString) -> AppResult<()>;
    async fn store(&self, key: &ObjectKey, mime: &str, bytes: Vec<u8>) -> AppResult<()>;
    async fn read(&self, key: &ObjectKey, max_bytes: usize) -> AppResult<PrivateMeetingObject>;
    async fn delete(&self, key: &ObjectKey) -> AppResult<()>;
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum MeetingEffect {
    Calendar,
    Dispatch,
    Retrieve,
    SpeechToText,
    InspectAudio,
    PublishWorkflow,
}

#[async_trait]
pub trait MeetingEgressPolicy: Send + Sync {
    async fn allows(&self, company: CompanyId, effect: MeetingEffect) -> AppResult<bool>;
}
