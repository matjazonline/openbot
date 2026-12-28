//! The shared, bounded artifact format for remote and in-person meetings.
use std::{
    collections::{HashMap, HashSet},
    io::Write,
};

use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::entities::{
    meeting::{MeetingPlatform, MeetingSessionId, MeetingSource},
    unicode_sanitization::sanitize_invisible_unicode,
};

use super::ports::{
    DiarizedTranscript, MAX_TRANSCRIPT_BYTES, ProviderError, ProviderResult,
    TranscriptSpeakerLabel, TranscriptTimeRange,
};

const MAX_SEGMENT_TEXT: usize = 64 * 1024;
pub const MAX_EXCERPT_BYTES: usize = 8 * 1024;

pub struct TranscriptIdentity {
    pub session: MeetingSessionId,
    pub source: MeetingSource,
    pub platform: Option<MeetingPlatform>,
    pub title: String,
    pub measured_duration_ms: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TranscriptSummary {
    pub source: MeetingSource,
    pub platform: Option<MeetingPlatform>,
    pub duration_seconds: Option<u64>,
    pub speakers: Vec<TranscriptSpeakerLabel>,
}

impl TranscriptSummary {
    pub fn speaker_name(speaker: &TranscriptSpeakerLabel) -> &str {
        match speaker {
            TranscriptSpeakerLabel::Unattributed => "Unattributed",
            TranscriptSpeakerLabel::Observed { label } => label,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct CanonicalTranscript {
    pub meeting_session_id: MeetingSessionId,
    pub title: String,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    pub language: Option<String>,
    #[serde(flatten)]
    pub summary: TranscriptSummary,
    pub segments: Vec<CanonicalSegment>,
}

#[derive(Serialize, Deserialize)]
pub struct CanonicalSegment {
    pub seq: usize,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    pub speaker_label: usize,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Json,
    Markdown,
    Audio,
}

impl ExportKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Json => "transcript_json",
            Self::Markdown => "transcript_markdown",
            Self::Audio => "retained_audio",
        }
    }
}

pub struct ExportData {
    pub kind: ExportKind,
    pub mime: String,
    pub bytes: Bytes,
}

impl ExportData {
    pub fn descriptor(&self) -> ExportDescriptor {
        ExportDescriptor {
            kind: self.kind,
            mime: self.mime.clone(),
            size: self.bytes.len(),
            digest: Sha256::digest(&self.bytes).into(),
        }
    }
}

pub struct ExportDescriptor {
    pub kind: ExportKind,
    pub mime: String,
    pub size: usize,
    pub digest: [u8; 32],
}

pub struct TranscriptExports {
    pub summary: TranscriptSummary,
    pub documents: [ExportData; 2],
}

pub fn export(
    identity: TranscriptIdentity,
    transcript: DiarizedTranscript,
) -> ProviderResult<TranscriptExports> {
    let canonical = normalize(identity, transcript)?;
    let mut json = CappedWriter::default();
    serde_json::to_writer(&mut json, &canonical).map_err(|_| ProviderError::TooLarge)?;
    let mut markdown = CappedWriter::default();
    write_markdown(&mut markdown, &canonical).map_err(|_| ProviderError::TooLarge)?;
    Ok(TranscriptExports {
        summary: canonical.summary,
        documents: [
            ExportData {
                kind: ExportKind::Json,
                mime: "application/json".into(),
                bytes: json.finish(),
            },
            ExportData {
                kind: ExportKind::Markdown,
                mime: "text/markdown; charset=utf-8".into(),
                bytes: markdown.finish(),
            },
        ],
    })
}

fn normalize(
    identity: TranscriptIdentity,
    transcript: DiarizedTranscript,
) -> ProviderResult<CanonicalTranscript> {
    let transcript = transcript.validate()?;
    let invalid = || ProviderError::InvalidResponse;
    let title = sanitize_text(&identity.title)?;
    if title.trim().is_empty() || title.len() > 2048 {
        return Err(invalid());
    }
    if transcript
        .language
        .as_deref()
        .is_some_and(|tag| !well_formed_language(tag))
    {
        return Err(invalid());
    }
    let mut speakers = Vec::new();
    let mut speaker_index = HashMap::new();
    let mut segments = Vec::with_capacity(transcript.segments.len());
    for (seq, segment) in transcript.segments.into_iter().enumerate() {
        let text = sanitize_text(&segment.text)?;
        if text.trim().is_empty() {
            return Err(invalid());
        }
        if text.len() > MAX_SEGMENT_TEXT {
            return Err(ProviderError::TooLarge);
        }
        let (start_ms, end_ms) = match segment.times {
            Some(TranscriptTimeRange { start_ms, end_ms }) => {
                if identity
                    .measured_duration_ms
                    .is_some_and(|duration| end_ms > duration)
                {
                    return Err(invalid());
                }
                (Some(start_ms), Some(end_ms))
            }
            None => (None, None),
        };
        let speaker = match segment.speaker {
            TranscriptSpeakerLabel::Observed { label } => {
                let label = sanitize_text(&label)?;
                if label.trim().is_empty() {
                    return Err(invalid());
                }
                TranscriptSpeakerLabel::Observed { label }
            }
            speaker => speaker,
        };
        let speaker_label = *speaker_index.entry(speaker.clone()).or_insert_with(|| {
            let index = speakers.len();
            speakers.push(speaker);
            index
        });
        segments.push(CanonicalSegment {
            seq,
            start_ms,
            end_ms,
            speaker_label,
            text,
        });
    }
    Ok(CanonicalTranscript {
        meeting_session_id: identity.session,
        title,
        started_at: None,
        ended_at: None,
        language: transcript.language,
        summary: TranscriptSummary {
            source: identity.source,
            platform: identity.platform,
            duration_seconds: identity.measured_duration_ms.map(|ms| ms.div_ceil(1000)),
            speakers,
        },
        segments,
    })
}

/// BCP 47 structure (RFC 5646 §2.1). Preserve supplied casing and do not infer registry
/// membership or speaker identity from a provider's language tag.
fn well_formed_language(tag: &str) -> bool {
    let tag = tag.to_ascii_lowercase();
    if matches!(
        tag.as_str(),
        "en-gb-oed"
            | "i-ami"
            | "i-bnn"
            | "i-default"
            | "i-enochian"
            | "i-hak"
            | "i-klingon"
            | "i-lux"
            | "i-mingo"
            | "i-navajo"
            | "i-pwn"
            | "i-tao"
            | "i-tay"
            | "i-tsu"
            | "sgn-be-fr"
            | "sgn-be-nl"
            | "sgn-ch-de"
            | "art-lojban"
            | "cel-gaulish"
            | "no-bok"
            | "no-nyn"
            | "zh-guoyu"
            | "zh-hakka"
            | "zh-min"
            | "zh-min-nan"
            | "zh-xiang"
    ) {
        return true;
    }
    let mut parts = tag.split('-').peekable();
    if parts.clone().any(|part| {
        part.is_empty() || part.len() > 8 || !part.bytes().all(|c| c.is_ascii_alphanumeric())
    }) {
        return false;
    }
    let Some(primary) = parts.next() else {
        return false;
    };
    if primary == "x" {
        return parts.next().is_some();
    }
    let alphabetic = |part: &str| part.bytes().all(|c| c.is_ascii_alphabetic());
    if !(2..=8).contains(&primary.len()) || !alphabetic(primary) {
        return false;
    }
    if primary.len() <= 3 {
        for _ in 0..3 {
            if parts
                .next_if(|part| part.len() == 3 && alphabetic(part))
                .is_none()
            {
                break;
            }
        }
    }
    parts.next_if(|part| part.len() == 4 && alphabetic(part));
    parts.next_if(|part| {
        part.len() == 2 && alphabetic(part)
            || part.len() == 3 && part.bytes().all(|c| c.is_ascii_digit())
    });
    let mut variants = HashSet::new();
    while let Some(variant) = parts
        .next_if(|part| part.len() >= 5 || part.len() == 4 && part.as_bytes()[0].is_ascii_digit())
    {
        if !variants.insert(variant) {
            return false;
        }
    }
    let mut extensions = HashSet::new();
    while let Some(key) = parts.next() {
        if key == "x" {
            return parts.next().is_some();
        }
        if key.len() != 1
            || !extensions.insert(key)
            || parts.next_if(|part| part.len() >= 2).is_none()
        {
            return false;
        }
        while parts.next_if(|part| part.len() >= 2).is_some() {}
    }
    true
}

fn sanitize_text(text: &str) -> ProviderResult<String> {
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(ProviderError::InvalidResponse);
    }
    Ok(sanitize_invisible_unicode(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n"))
}

#[derive(Default)]
struct CappedWriter(Vec<u8>);

impl CappedWriter {
    fn finish(self) -> Bytes {
        Bytes::from(self.0)
    }
}

impl Write for CappedWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > MAX_TRANSCRIPT_BYTES - self.0.len() {
            return Err(std::io::Error::other(
                "Meeting transcript export exceeds the cap",
            ));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn write_markdown(out: &mut impl Write, transcript: &CanonicalTranscript) -> std::io::Result<()> {
    write!(out, "# ")?;
    plain_markdown(out, &transcript.title)?;
    match transcript.summary.duration_seconds {
        Some(seconds) => writeln!(out, "\n\nDuration: {seconds} seconds")?,
        None => writeln!(out, "\n\nDuration unavailable")?,
    }
    for segment in &transcript.segments {
        write!(out, "\n**")?;
        plain_markdown(
            out,
            TranscriptSummary::speaker_name(&transcript.summary.speakers[segment.speaker_label]),
        )?;
        write!(out, "**")?;
        if let (Some(start), Some(end)) = (segment.start_ms, segment.end_ms) {
            write!(out, " ({start}–{end} ms)")?;
        }
        write!(out, ": ")?;
        plain_markdown(out, &segment.text)?;
        writeln!(out)?;
    }
    Ok(())
}

fn plain_markdown(out: &mut impl Write, value: &str) -> std::io::Result<()> {
    for ch in value.chars() {
        match ch {
            '\n' | '\t' => out.write_all(b" ")?,
            ch if ch.is_ascii_punctuation() => write!(out, "&#{};", u32::from(ch))?,
            ch => out.write_all(ch.encode_utf8(&mut [0; 4]).as_bytes())?,
        }
    }
    Ok(())
}

/// The stored JSON is first verified against the exact manifest entry by the caller.
pub fn excerpt(verified: &[u8]) -> ProviderResult<(String, bool)> {
    if verified.len() > MAX_TRANSCRIPT_BYTES {
        return Err(ProviderError::TooLarge);
    }
    let transcript: CanonicalTranscript =
        serde_json::from_slice(verified).map_err(|_| ProviderError::InvalidResponse)?;
    let mut result = String::new();
    for segment in transcript.segments {
        for piece in ["\n", segment.text.as_str()] {
            if piece == "\n" && result.is_empty() {
                continue;
            }
            let left = MAX_EXCERPT_BYTES - result.len();
            let cut = piece.floor_char_boundary(left.min(piece.len()));
            result.push_str(&piece[..cut]);
            if cut < piece.len() {
                return Ok((result, true));
            }
        }
    }
    Ok((result, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::meetings::ports::TranscriptSegment;

    fn measured(duration: Option<u64>) -> TranscriptIdentity {
        TranscriptIdentity {
            session: MeetingSessionId::new(uuid::Uuid::from_u128(42)),
            source: MeetingSource::InPerson,
            platform: None,
            title: "Budget café".into(),
            measured_duration_ms: duration,
        }
    }

    fn segment(text: &str, times: Option<(u64, u64)>) -> TranscriptSegment {
        TranscriptSegment {
            text: text.into(),
            times: times.map(|(start_ms, end_ms)| TranscriptTimeRange { start_ms, end_ms }),
            speaker: TranscriptSpeakerLabel::Observed {
                label: "<Team>".into(),
            },
        }
    }

    #[test]
    fn meeting_transcript_store_deterministic_overlap_unknown_times_and_unicode() {
        let wire = DiarizedTranscript {
            language: Some("fr-CA".into()),
            segments: vec![
                segment(
                    "Premier\u{200b}\r\n[reference](https://bad.example)",
                    Some((5, 1200)),
                ),
                segment("Overlap", Some((1000, 1201))),
                segment("Untimed", None),
            ],
        };
        let first = export(measured(Some(1201)), wire.clone()).unwrap();
        let same = export(measured(Some(1201)), wire.clone()).unwrap();
        assert_eq!(first.documents[0].bytes, same.documents[0].bytes);
        assert_eq!(first.documents[1].bytes, same.documents[1].bytes);
        assert_eq!(first.summary.duration_seconds, Some(2));
        let canonical: serde_json::Value =
            serde_json::from_slice(&first.documents[0].bytes).unwrap();
        assert_eq!(canonical["segments"][1]["start_ms"], 1000);
        assert_eq!(canonical["segments"][1]["end_ms"], 1201);
        assert!(canonical["segments"][2]["start_ms"].is_null());
        assert_eq!(
            canonical["segments"][0]["text"],
            "Premier\n[reference](https://bad.example)"
        );
        assert!(canonical["started_at"].is_null());
        assert!(canonical["ended_at"].is_null());
        let markdown = std::str::from_utf8(&first.documents[1].bytes).unwrap();
        assert!(markdown.contains("&#60;Team&#62;"));
        assert!(!markdown.contains("[reference]("));
        assert!(matches!(
            export(measured(Some(1200)), wire),
            Err(ProviderError::InvalidResponse)
        ));
    }

    #[test]
    fn meeting_transcript_store_checks_segment_speaker_and_aggregate_limits() {
        use super::super::ports::{MAX_TRANSCRIPT_SEGMENTS, MAX_TRANSCRIPT_SPEAKERS};
        let export_segments = |segments| {
            export(
                measured(None),
                DiarizedTranscript {
                    language: None,
                    segments,
                },
            )
        };
        let mut segments = vec![segment("Short fragment", None); MAX_TRANSCRIPT_SEGMENTS];
        assert!(export_segments(segments.clone()).is_ok());
        segments.push(segment("Short fragment", None));
        assert!(matches!(
            export_segments(segments),
            Err(ProviderError::TooLarge)
        ));

        let speaker = |i| TranscriptSegment {
            speaker: TranscriptSpeakerLabel::Observed {
                label: format!("Speaker {i}"),
            },
            ..segment("Short fragment", None)
        };
        let mut speakers: Vec<_> = (0..MAX_TRANSCRIPT_SPEAKERS).map(speaker).collect();
        assert!(export_segments(speakers.clone()).is_ok());
        speakers.push(speaker(MAX_TRANSCRIPT_SPEAKERS));
        assert!(matches!(
            export_segments(speakers),
            Err(ProviderError::TooLarge)
        ));

        let maximum = segment(&"a".repeat(MAX_SEGMENT_TEXT), None);
        let mut transcript = DiarizedTranscript {
            language: None,
            segments: vec![maximum; MAX_TRANSCRIPT_BYTES / MAX_SEGMENT_TEXT],
        };
        assert!(transcript.clone().validate().is_ok());
        transcript.segments.push(segment("a", None));
        assert!(matches!(
            transcript.validate(),
            Err(ProviderError::TooLarge)
        ));
    }

    #[test]
    fn meeting_transcript_store_caps_utf8_segments_markdown_and_excerpt_independently() {
        let segment_at_boundary = |text| DiarizedTranscript {
            language: None,
            segments: vec![text],
        };
        let emoji = "🙂".repeat(MAX_SEGMENT_TEXT / 4);
        let work = export(measured(None), segment_at_boundary(segment(&emoji, None))).unwrap();
        let (limited, truncated) = excerpt(&work.documents[0].bytes).unwrap();
        assert!(truncated);
        assert_eq!(limited.len(), MAX_EXCERPT_BYTES);
        assert_eq!(limited.chars().count(), MAX_EXCERPT_BYTES / 4);
        let uneven = format!("x{emoji}");
        assert!(matches!(
            export(measured(None), segment_at_boundary(segment(&uneven, None))),
            Err(ProviderError::TooLarge)
        ));
        let split = format!("x{}", "é".repeat(MAX_EXCERPT_BYTES));
        let work = export(measured(None), segment_at_boundary(segment(&split, None))).unwrap();
        let (limited, truncated) = excerpt(&work.documents[0].bytes).unwrap();
        assert_eq!(limited.len(), MAX_EXCERPT_BYTES - 1);
        assert!(truncated);

        let punctuation = segment(&"!".repeat(MAX_SEGMENT_TEXT), None);
        let inflation = DiarizedTranscript {
            language: None,
            segments: vec![punctuation; 33],
        };
        assert!(matches!(
            export(measured(None), inflation),
            Err(ProviderError::TooLarge)
        ));
        for language in [
            "en--US",
            "1a",
            "x",
            "en-a",
            "en-x",
            "en-a-de-a-dup",
            "sl-rozaj-rozaj",
            "en-US-Latn",
        ] {
            let input = DiarizedTranscript {
                language: Some(language.into()),
                segments: vec![segment("allowed", None)],
            };
            assert!(matches!(
                export(measured(None), input),
                Err(ProviderError::InvalidResponse)
            ));
        }
        for language in [
            "en",
            "en-US",
            "zh-cmn-Hans-CN",
            "sr-Latn",
            "en-a-foo-u-bar",
            "en-x-private",
            "x-example",
            "i-klingon",
        ] {
            let input = DiarizedTranscript {
                language: Some(language.into()),
                segments: vec![segment("allowed", None)],
            };
            let artifact = export(measured(None), input).unwrap();
            let document: serde_json::Value =
                serde_json::from_slice(&artifact.documents[0].bytes).unwrap();
            assert_eq!(document["language"], language);
        }
        let control = segment_at_boundary(segment("forbidden\u{0001}", None));
        assert!(matches!(
            export(measured(None), control),
            Err(ProviderError::InvalidResponse)
        ));
    }
}
