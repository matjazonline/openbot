//! Recall Meetings v1.11, US East. Operator prerequisites and vendor limits are
//! recorded alongside the sanitized contract fixtures in contract.md.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{Method, RequestBuilder, StatusCode};
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    application::meetings::ports::{
        DiarizedTranscript, DispatchBotRequest, MAX_TRANSCRIPT_BYTES, MeetingBotProvider,
        ProviderAccount, ProviderError, ProviderEventKind, ProviderObservation, ProviderResult,
        ProviderSessionHandle, TranscriptSegment, TranscriptSpeakerLabel, TranscriptTimeRange,
    },
    entities::meeting::MeetingRequestId,
};

use super::http::{self, MeetingHttpEndpoint};

const API: &str = "https://us-east-1.recall.ai/api/v1/";
const MEDIA: &str = "https://recallai-production-bot-data.s3.amazonaws.com";
const MAX_METADATA: usize = 1024 * 1024;
const REQUEST_METADATA: &str = "openbot_request_id";

pub struct ManagedMeetingApiDriver {
    api: MeetingHttpEndpoint,
    media: MeetingHttpEndpoint,
}

impl ManagedMeetingApiDriver {
    pub fn new() -> ProviderResult<Self> {
        Ok(Self {
            api: MeetingHttpEndpoint::public(API)?,
            media: MeetingHttpEndpoint::public(MEDIA)?,
        })
    }

    async fn request(
        &self,
        account: &ProviderAccount,
        method: Method,
        path: &str,
    ) -> ProviderResult<RequestBuilder> {
        let mut token = reqwest::header::HeaderValue::from_str(&format!(
            "Token {}",
            account.api_key.expose_secret()
        ))
        .map_err(|_| ProviderError::Authentication)?;
        token.set_sensitive(true);
        Ok(self
            .api
            .path(method, path)
            .await?
            .header(reqwest::header::AUTHORIZATION, token))
    }

    async fn bot(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<RecallBot> {
        let request = self
            .request(account, Method::GET, &format!("bot/{}/", handle.as_uuid()))
            .await?;
        let bot: RecallBot = http::bounded_json(http::send(request).await?, MAX_METADATA).await?;
        if bot.id != handle {
            return Err(ProviderError::InvalidResponse);
        }
        Ok(bot)
    }
    async fn confirm_exit(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        match self.status(account, handle).await {
            Ok(status) if status.capture_ended => Ok(()),
            Err(ProviderError::NotFound) => Ok(()),
            Ok(_) => Err(http::retryable()),
            Err(error) => Err(error),
        }
    }

    async fn confirm_purge(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        match self.bot(account, handle).await {
            Err(ProviderError::NotFound) => Ok(()),
            Ok(_) => Err(http::retryable()),
            Err(error) => Err(error),
        }
    }
}

fn dispatch_payload(request: &DispatchBotRequest) -> ProviderResult<Value> {
    let remaining = (request.admission_deadline - Utc::now()).num_seconds();
    let admission_seconds = u32::try_from(remaining).map_err(|_| ProviderError::Refused)?;
    if admission_seconds == 0
        || request.max_duration_seconds == 0
        || request.display_name.trim().is_empty()
        || request.display_name.len() > 100
        || request.callback_url.scheme() != "https"
    {
        return Err(ProviderError::Refused);
    }
    Ok(json!({
        "meeting_url": request.join_url.provider_value(),
        "bot_name": request.display_name,
        "chat": { "on_bot_join": { "send_to": "everyone",
            "message": "OpenBots Meeting Recorder is here to capture a transcript." } },
        "metadata": {
            (REQUEST_METADATA): request.id.as_uuid(),
            "dynamic_webhook_url": request.callback_url.as_str(),
        },
        "automatic_leave": {
            "waiting_room_timeout": admission_seconds,
            "noone_joined_timeout": admission_seconds,
            "in_call_not_recording_timeout": admission_seconds.min(request.max_duration_seconds),
            "in_call_recording_timeout": request.max_duration_seconds,
            "recording_permission_denied_timeout": 2,
            "everyone_left_timeout": { "timeout": request.leave_when_alone_seconds.max(2), "activate_after": null },
        },
        "recording_config": {
            "video_mixed_layout": "audio_only",
            "video_mixed_mp4": null,
            "transcript": {
                "provider": { "recallai_streaming": {} },
                "diarization": { "use_separate_streams_when_available": true },
            },
        },
    }))
}

#[async_trait]
impl MeetingBotProvider for ManagedMeetingApiDriver {
    async fn dispatch_bot(
        &self,
        account: &ProviderAccount,
        request: &DispatchBotRequest,
    ) -> ProviderResult<ProviderSessionHandle> {
        let payload = dispatch_payload(request).map_err(|_| ProviderError::CreateNotSent)?;
        let outgoing = self
            .request(account, Method::POST, "bot/")
            .await
            .map_err(|_| ProviderError::CreateNotSent)?
            .json(&payload);
        let response = http::send_create(outgoing).await?;
        // These create responses establish that Recall refused allocation.
        if response.status() == StatusCode::INSUFFICIENT_STORAGE {
            return Err(ProviderError::CreateRejected);
        }
        if response.status() == StatusCode::BAD_REQUEST {
            #[derive(Deserialize)]
            struct Refusal {
                code: String,
            }
            return match http::inspected_json::<Refusal>(response, 4096).await {
                Ok(refusal) if refusal.code == "teams_blacklisted_tenant" => {
                    Err(ProviderError::CreateRejected)
                }
                _ => Err(ProviderError::OutcomeUnknown),
            };
        }
        if !response.status().is_success() {
            return Err(ProviderError::OutcomeUnknown);
        }
        let reply: BotIdentity = http::bounded_json(response, MAX_METADATA)
            .await
            .map_err(|_| ProviderError::OutcomeUnknown)?;
        Ok(reply.id)
    }

    async fn lookup_request(
        &self,
        account: &ProviderAccount,
        request: MeetingRequestId,
    ) -> ProviderResult<Option<ProviderObservation>> {
        let outgoing = self.request(account, Method::GET, "bot/").await?.query(&[(
            "metadata__openbot_request_id",
            request.as_uuid().to_string(),
        )]);
        let result: BotPage = http::bounded_json(http::send(outgoing).await?, MAX_METADATA).await?;
        match result.results.as_slice() {
            [] if result.next.is_none() => Ok(None),
            [bot] if result.next.is_none() && bot.metadata.openbot_request_id == Some(request) => {
                Ok(Some(bot.observation()?))
            }
            _ => Err(ProviderError::OutcomeUnknown),
        }
    }

    async fn status(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<ProviderObservation> {
        self.bot(account, handle).await?.observation()
    }

    async fn leave_meeting(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        let bot = match self.bot(account, handle).await {
            Err(ProviderError::NotFound) => return Ok(()),
            result => result?,
        };
        if bot.observation()?.capture_ended {
            return Ok(());
        }
        if bot
            .status_changes
            .last()
            .is_some_and(|status| status.code == "ready")
        {
            let scheduled = self
                .request(
                    account,
                    Method::DELETE,
                    &format!("bot/{}/", handle.as_uuid()),
                )
                .await?;
            match http::send(scheduled).await?.status() {
                StatusCode::NO_CONTENT => return Ok(()),
                StatusCode::NOT_FOUND => return self.confirm_exit(account, handle).await,
                StatusCode::METHOD_NOT_ALLOWED => {}
                _ => return Err(ProviderError::OutcomeUnknown),
            }
        }
        let request = self
            .request(
                account,
                Method::POST,
                &format!("bot/{}/leave_call/", handle.as_uuid()),
            )
            .await?;
        let response = http::send(request).await?;
        if response.status() != StatusCode::NOT_FOUND {
            http::check_success(&response)?;
        }
        // A command response cannot attest that the bound participant is gone.
        self.confirm_exit(account, handle).await
    }

    async fn fetch_transcript(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<DiarizedTranscript> {
        let bot = self.bot(account, handle).await?;
        let artifact = bot.transcript()?;
        let url = artifact.download_url().ok_or_else(http::retryable)?;
        if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
            return Err(ProviderError::Refused);
        }
        let request = self.media.request(Method::GET, url).await?;
        let utterances: Vec<RecallUtterance> =
            http::bounded_json(http::send(request).await?, MAX_TRANSCRIPT_BYTES).await?;
        normalize_transcript(utterances)
    }

    async fn delete_provider_media(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        let request = self
            .request(
                account,
                Method::POST,
                &format!("bot/{}/delete_media/", handle.as_uuid()),
            )
            .await?;
        let response = http::send(request).await?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::ACCEPTED | StatusCode::NOT_FOUND => {
                return self.confirm_purge(account, handle).await;
            }
            status if status.is_success() => return Err(ProviderError::InvalidResponse),
            _ => return http::check_success(&response),
        }
        let reply: BotIdentity = http::bounded_json(response, MAX_METADATA).await?;
        if reply.id != handle {
            return Err(ProviderError::InvalidResponse);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct BotIdentity {
    id: ProviderSessionHandle,
}

#[derive(Deserialize)]
struct BotPage {
    results: Vec<RecallBot>,
    next: Option<String>,
}

#[derive(Default, Deserialize)]
pub(super) struct RecallMetadata {
    pub openbot_request_id: Option<MeetingRequestId>,
}

#[derive(Deserialize)]
struct RecallBot {
    id: ProviderSessionHandle,
    #[serde(default)]
    metadata: RecallMetadata,
    #[serde(default)]
    status_changes: Vec<RecallStatus>,
    #[serde(default)]
    recordings: Vec<RecallRecording>,
    join_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct RecallStatus {
    code: String,
    sub_code: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct RecallRecording {
    media_shortcuts: Option<RecallMedia>,
}
#[derive(Deserialize)]
struct RecallMedia {
    transcript: Option<RecallArtifact>,
}
#[derive(Deserialize)]
struct RecallArtifact {
    status: RecallArtifactStatus,
    data: Option<RecallDownload>,
}
#[derive(Deserialize)]
struct RecallArtifactStatus {
    code: String,
}
#[derive(Deserialize)]
struct RecallDownload {
    download_url: Option<String>,
}

impl RecallArtifact {
    fn download_url(&self) -> Option<Url> {
        (self.status.code == "done").then_some(())?;
        Url::parse(self.data.as_ref()?.download_url.as_deref()?).ok()
    }
}

impl RecallBot {
    fn transcript(&self) -> ProviderResult<&RecallArtifact> {
        let [recording] = self.recordings.as_slice() else {
            return Err(if self.recordings.is_empty() {
                http::retryable()
            } else {
                ProviderError::InvalidResponse
            });
        };
        recording
            .media_shortcuts
            .as_ref()
            .and_then(|media| media.transcript.as_ref())
            .ok_or_else(http::retryable)
    }

    fn observation(&self) -> ProviderResult<ProviderObservation> {
        let request = self.metadata.openbot_request_id;
        let handle = self.id;
        let Some(status) = self.status_changes.last() else {
            return Ok(ProviderObservation {
                handle,
                request,
                kind: ProviderEventKind::Status,
                event_at: self.join_at.unwrap_or_else(Utc::now),
                capture_ended: false,
            });
        };
        let capture_ended = matches!(status.code.as_str(), "done" | "fatal" | "call_ended");
        let kind = if self
            .transcript()
            .ok()
            .and_then(RecallArtifact::download_url)
            .is_some()
            && capture_ended
        {
            ProviderEventKind::Ready
        } else if self.status_changes.iter().any(|entry| {
            recall_status_kind(&entry.code, entry.sub_code.as_deref()) == ProviderEventKind::Denied
        }) {
            ProviderEventKind::Denied
        } else if status.code == "done"
            && !self
                .status_changes
                .iter()
                .any(|entry| entry.code == "in_call_recording")
        {
            ProviderEventKind::Failed
        } else {
            recall_status_kind(&status.code, status.sub_code.as_deref())
        };
        Ok(ProviderObservation {
            handle,
            request,
            kind,
            event_at: status.created_at,
            capture_ended,
        })
    }
}

pub(super) fn recall_status_kind(code: &str, sub_code: Option<&str>) -> ProviderEventKind {
    use ProviderEventKind::*;
    match (code, sub_code) {
        ("in_waiting_room", _) => Waiting,
        ("in_call_recording" | "in_call_not_recording" | "recording_permission_allowed", _) => {
            Joined
        }
        ("recording_permission_denied", _)
        | (
            "fatal" | "call_ended",
            Some("bot_rejected_from_waiting_room" | "recording_permission_denied"),
        ) => Denied,
        ("fatal", _) => Failed,
        ("call_ended" | "done", _) => Left,
        _ => Status,
    }
}

#[derive(Deserialize)]
struct RecallUtterance {
    participant: RecallParticipant,
    language_code: Option<String>,
    words: Vec<RecallWord>,
}
#[derive(Deserialize)]
struct RecallParticipant {
    name: Option<String>,
}
#[derive(Deserialize)]
struct RecallWord {
    text: String,
    start_timestamp: Option<RelativeTime>,
    end_timestamp: Option<RelativeTime>,
}
#[derive(Deserialize)]
struct RelativeTime {
    relative: Option<f64>,
}

fn normalize_transcript(utterances: Vec<RecallUtterance>) -> ProviderResult<DiarizedTranscript> {
    let language = utterances
        .first()
        .and_then(|first| first.language_code.clone())
        .filter(|code| {
            utterances
                .iter()
                .all(|utt| utt.language_code.as_ref() == Some(code))
        });
    let mut segments = Vec::new();
    for utterance in utterances {
        let Some(first) = utterance.words.first() else {
            continue;
        };
        let start = first
            .start_timestamp
            .as_ref()
            .and_then(|time| time.relative);
        let end = utterance
            .words
            .last()
            .and_then(|word| word.end_timestamp.as_ref())
            .and_then(|time| time.relative);
        let times = if start.is_some() && end.is_some() {
            TranscriptTimeRange::from_seconds(start, end)?
        } else {
            None
        };
        segments.push(TranscriptSegment {
            speaker: utterance
                .participant
                .name
                .filter(|name| !name.trim().is_empty())
                .map_or(TranscriptSpeakerLabel::Unattributed, |label| {
                    TranscriptSpeakerLabel::Observed { label }
                }),
            times,
            text: utterance
                .words
                .into_iter()
                .map(|word| word.text)
                .collect::<Vec<_>>()
                .join(" "),
        });
    }
    DiarizedTranscript { language, segments }.validate()
}

#[cfg(test)]
impl ManagedMeetingApiDriver {
    pub(crate) fn scripted(api: &str, media: &str) -> Self {
        Self {
            api: MeetingHttpEndpoint::operator(api).unwrap(),
            media: MeetingHttpEndpoint::operator(media).unwrap(),
        }
    }
}
