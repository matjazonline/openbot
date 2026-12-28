//! Recall's current workspace signatures and the self-hosted worker v1 signature
//! both cover the exact body bytes with a separate delivery id and timestamp.
//! https://docs.recall.ai/docs/authenticating-requests-from-recallai
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::header::HeaderMap;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::application::meetings::{
    ports::{
        MeetingProviderKind, ProviderEventKind, ProviderObservation, ProviderSessionHandle,
        WebhookAccount,
    },
    webhook::Receipt,
};

use super::{
    recall::{RecallMetadata, recall_status_kind},
    self_hosted::WorkerStatus,
};

pub const MAX_WEBHOOK_BYTES: usize = 1024 * 1024;

#[derive(Debug)]
pub enum WebhookRefusal {
    Authentication,
    Payload,
}

fn decode_secret(secret: &SecretString) -> Option<Vec<u8>> {
    let encoded = secret.expose_secret().strip_prefix("whsec_")?;
    if encoded.len() > 172 {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    (24..=128).contains(&bytes.len()).then_some(bytes)
}

pub(crate) fn validate_webhook_secret(secret: &SecretString) -> bool {
    decode_secret(secret).is_some()
}

pub fn verify_and_decode(
    account: &WebhookAccount,
    headers: &HeaderMap,
    body: &[u8],
    now: DateTime<Utc>,
) -> Result<Option<Receipt>, WebhookRefusal> {
    let (id, timestamp, signatures) = signature_headers(headers)?;
    let timestamp_value: i64 = timestamp
        .parse()
        .map_err(|_| WebhookRefusal::Authentication)?;
    if now.timestamp().abs_diff(timestamp_value) > 300 {
        return Err(WebhookRefusal::Authentication);
    }
    let secret = decode_secret(&account.secret).ok_or(WebhookRefusal::Authentication)?;
    let mut mac =
        Hmac::<Sha256>::new_from_slice(&secret).map_err(|_| WebhookRefusal::Authentication)?;
    mac.update(id.as_bytes());
    mac.update(b".");
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    if !signatures.split_ascii_whitespace().take(8).any(|value| {
        value
            .strip_prefix("v1,")
            .and_then(|encoded| STANDARD.decode(encoded).ok())
            .is_some_and(|signature| mac.clone().verify_slice(&signature).is_ok())
    }) {
        return Err(WebhookRefusal::Authentication);
    }
    let observation = match account.kind {
        MeetingProviderKind::Recall => recall_event(body)?,
        MeetingProviderKind::SelfHosted => Some(
            serde_json::from_slice::<WorkerStatus>(body)
                .map_err(|_| WebhookRefusal::Payload)?
                .observation()
                .map_err(|_| WebhookRefusal::Payload)?,
        ),
    };
    Ok(observation.map(|observation| Receipt {
        company: account.company,
        account: account.id,
        event_id: id.to_owned(),
        payload_sha256: Sha256::digest(body).into(),
        observation,
    }))
}

fn signature_headers(headers: &HeaderMap) -> Result<(&str, &str, &str), WebhookRefusal> {
    let one = |key| {
        let values = headers.get_all(key);
        let mut values = values.iter();
        let value = values
            .next()
            .and_then(|value| value.to_str().ok())
            .ok_or(WebhookRefusal::Authentication)?;
        if values.next().is_some() {
            return Err(WebhookRefusal::Authentication);
        }
        Ok(value)
    };
    let id = one("webhook-id")?;
    let timestamp = one("webhook-timestamp")?;
    let signatures = one("webhook-signature")?;
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        || timestamp.len() > 20
        || signatures.len() > 1024
    {
        return Err(WebhookRefusal::Authentication);
    }
    Ok((id, timestamp, signatures))
}

#[derive(Deserialize)]
struct RecallEnvelope {
    event: String,
    data: Option<Box<serde_json::value::RawValue>>,
}

#[derive(Deserialize)]
struct RecallEventData {
    data: RecallWebhookStatus,
    bot: RecallEventBot,
}

#[derive(Deserialize)]
struct RecallWebhookStatus {
    code: String,
    sub_code: Option<String>,
    updated_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct RecallEventBot {
    id: ProviderSessionHandle,
    #[serde(default)]
    metadata: RecallMetadata,
}

fn recall_event(body: &[u8]) -> Result<Option<ProviderObservation>, WebhookRefusal> {
    let envelope: RecallEnvelope =
        serde_json::from_slice(body).map_err(|_| WebhookRefusal::Payload)?;
    let event = envelope.event.as_str();
    if !matches!(
        event,
        "bot.joining_call"
            | "bot.in_waiting_room"
            | "bot.in_call_not_recording"
            | "bot.recording_permission_allowed"
            | "bot.recording_permission_denied"
            | "bot.in_call_recording"
            | "bot.call_ended"
            | "bot.done"
            | "bot.fatal"
            | "recording.done"
            | "recording.failed"
            | "transcript.done"
            | "transcript.failed"
    ) {
        return Ok(None);
    }
    let data = envelope.data.ok_or(WebhookRefusal::Payload)?;
    let payload: RecallEventData =
        serde_json::from_str(data.get()).map_err(|_| WebhookRefusal::Payload)?;
    let kind = if let Some(code) = event.strip_prefix("bot.") {
        if code != payload.data.code {
            return Err(WebhookRefusal::Payload);
        }
        recall_status_kind(&payload.data.code, payload.data.sub_code.as_deref())
    } else {
        // Artifact events are hints. Only an authenticated bot lookup verifies readiness.
        ProviderEventKind::CompletionHint
    };
    Ok(Some(ProviderObservation {
        handle: payload.bot.id,
        request: payload.bot.metadata.openbot_request_id,
        kind,
        event_at: payload.data.updated_at,
        capture_ended: matches!(event, "bot.call_ended" | "bot.done" | "bot.fatal"),
    }))
}
