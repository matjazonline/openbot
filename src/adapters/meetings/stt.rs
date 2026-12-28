//! Published interfaces:
//! https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create
//! https://developers.openai.com/api/docs/guides/speech-to-text
//! https://github.com/shaba/transcribe-server#http-api
use std::time::Duration;

use async_trait::async_trait;
use bytes::{BufMut, Bytes, BytesMut};
use reqwest::Method;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::application::meetings::ports::{
    AudioContentType, DiarizedTranscript, MAX_TRANSCRIPT_BYTES, ProviderError, ProviderResult,
    SpeechToTextProvider, TranscriptSegment, TranscriptSpeakerLabel, TranscriptTimeRange,
};

use super::http::{self, MeetingHttpEndpoint};

pub const STT_WIRE_BYTES: usize = 25_000_000;
pub const STT_AUDIO_BYTES: usize = crate::application::meetings::ports::STT_AUDIO_LIMIT;

#[derive(Clone)]
pub struct SttConfig {
    pub base: url::Url,
    pub api_key: SecretString,
    pub model: String,
}

#[derive(Clone, Copy)]
enum SttFormat {
    OpenAiText,
    OpenAiDiarization,
    CompatibleSegments,
}

pub struct TranscriptionEndpointDriver {
    endpoint: MeetingHttpEndpoint,
    key: SecretString,
    model: String,
    format: SttFormat,
    audio_inspection: bool,
    permits: Semaphore,
}

impl TranscriptionEndpointDriver {
    pub fn new(config: SttConfig) -> ProviderResult<Self> {
        let format = match (config.base.host_str(), config.model.as_str()) {
            (Some("api.openai.com"), "gpt-4o-transcribe-diarize") => SttFormat::OpenAiDiarization,
            (Some("api.openai.com"), "gpt-transcribe") => SttFormat::OpenAiText,
            (Some("api.openai.com"), _) => return Err(ProviderError::Refused),
            _ => SttFormat::CompatibleSegments,
        };
        Ok(Self {
            endpoint: MeetingHttpEndpoint::operator(config.base.as_str())?,
            key: config.api_key,
            model: config.model,
            format,
            audio_inspection: false,
            permits: Semaphore::new(2),
        })
    }

    pub fn with_audio_inspection(mut self, enabled: bool) -> ProviderResult<Self> {
        if enabled
            && (!matches!(self.format, SttFormat::CompatibleSegments)
                || self.endpoint.url("").scheme() != "https")
        {
            return Err(ProviderError::Refused);
        }
        self.audio_inspection = enabled;
        Ok(self)
    }

    pub const fn has_audio_inspection(&self) -> bool {
        self.audio_inspection
    }

    fn multipart(
        &self,
        audio: Bytes,
        content_type: AudioContentType,
        language: Option<&str>,
    ) -> ProviderResult<(String, Bytes)> {
        if audio.is_empty() || audio.len() > self.max_audio_bytes() {
            return Err(ProviderError::Refused);
        }
        if language.is_some_and(|code| {
            code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_lowercase())
        }) {
            return Err(ProviderError::Refused);
        }
        let boundary = format!("openbot-{}", uuid::Uuid::new_v4().simple());
        let (mime, extension) = content_type.mime_and_extension();
        let (format, language_field) = match self.format {
            SttFormat::OpenAiDiarization => ("diarized_json", "language"),
            SttFormat::OpenAiText => ("json", "languages[]"),
            SttFormat::CompatibleSegments => ("verbose_json", "language"),
        };
        let mut parts = vec![("model", self.model.as_str()), ("response_format", format)];
        if let Some(language) = language {
            parts.push((language_field, language));
        }
        if matches!(self.format, SttFormat::OpenAiDiarization) {
            parts.push(("chunking_strategy", "auto"));
        }
        let disposition = multipart_metadata(&boundary, parts);
        let file = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"recording.{extension}\"\r\nContent-Type: {mime}\r\n\r\n"
        );
        let close = format!("\r\n--{boundary}--\r\n");
        let length = disposition.len() + file.len() + audio.len() + close.len();
        if length > STT_WIRE_BYTES {
            return Err(ProviderError::TooLarge);
        }
        let mut body = BytesMut::with_capacity(length);
        body.put_slice(disposition.as_bytes());
        body.put_slice(file.as_bytes());
        body.put(audio);
        body.put_slice(close.as_bytes());
        Ok((
            format!("multipart/form-data; boundary={boundary}"),
            body.freeze(),
        ))
    }
}

fn multipart_metadata<'a>(
    boundary: &str,
    parts: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    use std::fmt::Write as _;
    let mut fields = String::new();
    for (name, value) in parts {
        // Only configured and validated model identifiers and the supported option values reach here.
        let _ = write!(
            fields,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        );
    }
    fields
}

#[async_trait]
impl SpeechToTextProvider for TranscriptionEndpointDriver {
    fn max_audio_bytes(&self) -> usize {
        STT_AUDIO_BYTES
    }

    fn destination_fingerprint(&self) -> [u8; 32] {
        Sha256::digest(format!("openbot_inspection_v1\n{}", self.endpoint.url("")).as_bytes())
            .into()
    }

    async fn transcribe(
        &self,
        audio: Bytes,
        content_type: AudioContentType,
        language_hint: Option<&str>,
    ) -> ProviderResult<DiarizedTranscript> {
        tokio::time::timeout(Duration::from_secs(35), async {
            let _slot = self
                .permits
                .acquire()
                .await
                .map_err(|_| http::retryable())?;
            let (mime, body) = self.multipart(audio, content_type, language_hint)?;
            let request = self
                .endpoint
                .path(Method::POST, "audio/transcriptions")
                .await?
                .bearer_auth(self.key.expose_secret())
                .header(reqwest::header::CONTENT_TYPE, mime)
                .body(body);
            let result: WireTranscript =
                http::bounded_json(http::send(request).await?, MAX_TRANSCRIPT_BYTES).await?;
            result.normalize()
        })
        .await
        .map_err(|_| http::retryable())?
    }
}

#[async_trait]
impl crate::application::meetings::in_person::AudioInspection for TranscriptionEndpointDriver {
    fn destination(&self) -> [u8; 32] {
        self.destination_fingerprint()
    }

    async fn available(&self) -> bool {
        #[derive(Deserialize)]
        struct Capabilities {
            version: u8,
            verifies_duration: bool,
        }
        if !self.audio_inspection {
            return false;
        }
        let capability = async {
            let call = self
                .endpoint
                .path(Method::GET, "inspection-capabilities")
                .await?
                .bearer_auth(self.key.expose_secret());
            http::bounded_json::<Capabilities>(http::send(call).await?, 4096).await
        };
        matches!(
            tokio::time::timeout(Duration::from_secs(5), capability).await,
            Ok(Ok(Capabilities {
                version: 1,
                verifies_duration: true
            }))
        )
    }

    async fn duration_ms(
        &self,
        audio: Vec<u8>,
        mime: AudioContentType,
    ) -> crate::app_error::AppResult<u64> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Evidence {
            version: u8,
            duration_ms: u64,
            sha256: String,
        }
        let unavailable = || {
            crate::app_error::AppError::ServiceUnavailable(
                "Audio inspection is unavailable.".into(),
            )
        };
        if !self.audio_inspection || audio.is_empty() || audio.len() > self.max_audio_bytes() {
            return Err(unavailable());
        }
        let digest = format!("{:x}", Sha256::digest(&audio));
        let answer = async {
            let _slot = self
                .permits
                .acquire()
                .await
                .map_err(|_| http::retryable())?;
            let call = self
                .endpoint
                .path(Method::POST, "inspect-audio")
                .await?
                .bearer_auth(self.key.expose_secret())
                .header(reqwest::header::CONTENT_TYPE, mime.mime_and_extension().0)
                .header("OpenBot-Audio-Sha256", digest.as_str())
                .body(audio);
            http::bounded_json::<Evidence>(http::send(call).await?, 4096).await
        };
        let response = tokio::time::timeout(Duration::from_secs(25), answer)
            .await
            .map_err(|_| unavailable())?
            .map_err(|_| unavailable())?;
        if response.version != 1 || response.sha256 != digest || response.duration_ms == 0 {
            return Err(unavailable());
        }
        Ok(response.duration_ms)
    }
}

#[derive(Deserialize)]
struct WireTranscript {
    text: String,
    language: Option<String>,
    #[serde(default)]
    languages: Vec<WireLanguage>,
    #[serde(default)]
    segments: Vec<WireSegment>,
}

#[derive(Deserialize)]
struct WireLanguage {
    code: String,
}

#[derive(Deserialize)]
struct WireSegment {
    text: String,
    speaker: Option<String>,
    start: Option<f64>,
    end: Option<f64>,
}

impl WireTranscript {
    fn normalize(self) -> ProviderResult<DiarizedTranscript> {
        let language = self.language.or_else(|| {
            let mut languages = self.languages.into_iter();
            let first = languages.next()?;
            languages.next().is_none().then_some(first.code)
        });
        let segments = if self.segments.is_empty() {
            vec![TranscriptSegment {
                times: None,
                speaker: TranscriptSpeakerLabel::Unattributed,
                text: self.text,
            }]
        } else {
            self.segments
                .into_iter()
                .map(|segment| {
                    Ok(TranscriptSegment {
                        times: TranscriptTimeRange::from_seconds(segment.start, segment.end)?,
                        speaker: segment
                            .speaker
                            .map_or(TranscriptSpeakerLabel::Unattributed, |label| {
                                TranscriptSpeakerLabel::Observed { label }
                            }),
                        text: segment.text,
                    })
                })
                .collect::<ProviderResult<Vec<_>>>()?
        };
        DiarizedTranscript { language, segments }.validate()
    }
}

#[cfg(test)]
impl TranscriptionEndpointDriver {
    pub(crate) fn with_scripted_endpoint(mut self, base: &str) -> Self {
        self.endpoint = MeetingHttpEndpoint::operator(base).unwrap();
        self
    }
}
