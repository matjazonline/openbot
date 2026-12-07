//! Inbound WhatsApp media download, MIME/size validation, SHA-256 hashing, and private object
//! storage bridging into canonical [`AttachmentMetadata`] (identical to email attachments).

use secrecy::SecretString;
use sha2::{Digest, Sha256};

use super::client::{WhatsAppApiError, WhatsAppCloudClient};
use crate::{
    adapters::{
        protocols::chat_kit::ChatHttpError,
        storage::{BucketKind, FileStorage},
    },
    entities::{message::AttachmentMetadata, upload::ImageFormat, value_objects::ObjectKey},
};

const WHATSAPP_ATTACHMENTS_FOLDER: &str = "whatsapp-attachments";
const DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";

/// Closed allowlist of inbound WhatsApp MIME types permitted for media download & bridging.
const ALLOWED_WHATSAPP_MIME_TYPES: &[&str] = &[
    "application/pdf",
    "image/jpeg",
    "image/png",
    "image/webp",
    "text/plain",
    "text/csv",
    "application/msword",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    "application/vnd.ms-excel",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundWhatsAppMediaRef {
    pub media_id: String,
    pub declared_mime: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhatsAppMediaError {
    UnsupportedMime(String),
    TooLarge {
        limit: usize,
    },
    /// Permanent policy/SSRF/invalid-parameter/4xx refusal (must dead-letter, never retry).
    Rejected(String),
    /// Transient transport/5xx/rate-limit failure (retryable).
    DownloadFailed(String),
    StorageFailed(String),
}

/// Checks whether a normalized MIME type is on the closed WhatsApp media allowlist.
pub fn is_allowed_whatsapp_mime(mime: &str) -> bool {
    let base = mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    ALLOWED_WHATSAPP_MIME_TYPES.contains(&base.as_str())
}

/// Downloads one WhatsApp media object via [`WhatsAppCloudClient`] (`guarded_http`), enforces
/// closed MIME and hard byte-size caps before allocation, computes SHA-256, and stores the bytes
/// in `BucketKind::Private` via [`FileStorage`].
pub async fn bridge_inbound_whatsapp_media(
    client: &WhatsAppCloudClient,
    storage: Option<&dyn FileStorage>,
    access_token: &SecretString,
    media: &InboundWhatsAppMediaRef,
) -> Result<AttachmentMetadata, WhatsAppMediaError> {
    let max_bytes = client.config().max_media_bytes;

    // 1. Refuse disallowed declared MIME types before issuing any network request.
    if let Some(declared) = media.declared_mime.as_deref()
        && !is_allowed_whatsapp_mime(declared)
    {
        return Err(WhatsAppMediaError::UnsupportedMime(declared.to_string()));
    }

    // 2. Fetch Meta Graph media metadata and refuse oversized or disallowed files early.
    let meta = client
        .get_media_metadata(&media.media_id, access_token)
        .await
        .map_err(classify_media_api_error)?;

    let effective_mime = meta
        .mime_type
        .as_deref()
        .or(media.declared_mime.as_deref())
        .unwrap_or_default();
    if !is_allowed_whatsapp_mime(effective_mime) {
        return Err(WhatsAppMediaError::UnsupportedMime(
            effective_mime.to_string(),
        ));
    }
    if meta.file_size.is_some_and(|sz| sz > max_bytes as u64) {
        return Err(WhatsAppMediaError::TooLarge { limit: max_bytes });
    }

    // 3. Stream-download bounded bytes through `guarded_http` with strict host allowlist + cap.
    let (bytes, response_mime) = client
        .download_media_bytes(&meta.url, access_token, max_bytes)
        .await
        .map_err(classify_media_api_error)?;

    if bytes.len() > max_bytes {
        return Err(WhatsAppMediaError::TooLarge { limit: max_bytes });
    }
    if let Some(resp_ct) = response_mime.as_deref() {
        let base_resp_ct = resp_ct.split(';').next().unwrap_or_default().trim();
        if !base_resp_ct.eq_ignore_ascii_case(DEFAULT_CONTENT_TYPE)
            && !is_allowed_whatsapp_mime(resp_ct)
        {
            return Err(WhatsAppMediaError::UnsupportedMime(resp_ct.to_string()));
        }
    }

    let sha256_hash = format!("{:x}", Sha256::digest(&bytes));
    let filename = sanitize_filename(media.filename.as_deref(), effective_mime, &media.media_id);
    let safe_stored_ct = match ImageFormat::detect(&bytes) {
        Some(fmt) => fmt.mime().to_string(),
        None => DEFAULT_CONTENT_TYPE.to_string(),
    };

    let storage_key = if let Some(store) = storage {
        let key = build_object_key(&sha256_hash, &filename);
        store
            .store_object(BucketKind::Private, &key, &safe_stored_ct, bytes.clone())
            .await
            .map_err(|err| WhatsAppMediaError::StorageFailed(err.to_string()))?;
        Some(key)
    } else {
        None
    };

    Ok(AttachmentMetadata {
        filename,
        content_type: effective_mime
            .split(';')
            .next()
            .unwrap_or(DEFAULT_CONTENT_TYPE)
            .trim()
            .to_ascii_lowercase(),
        sha256_hash,
        size_bytes: bytes.len(),
        storage_key,
        source: None,
    })
}

fn classify_media_api_error(err: WhatsAppApiError) -> WhatsAppMediaError {
    match err {
        WhatsAppApiError::Http(ChatHttpError::BodyTooLarge { limit }) => {
            WhatsAppMediaError::TooLarge { limit }
        }
        WhatsAppApiError::InvalidParameter(detail) => WhatsAppMediaError::Rejected(detail),
        WhatsAppApiError::Http(
            ChatHttpError::PolicyRefused { detail }
            | ChatHttpError::ClientRejected { detail, .. }
            | ChatHttpError::AuthRejected { detail, .. }
            | ChatHttpError::DestinationUnavailable { detail, .. },
        ) => WhatsAppMediaError::Rejected(detail),
        other => WhatsAppMediaError::DownloadFailed(format!("{other:?}")),
    }
}

fn build_object_key(sha256_hex: &str, filename: &str) -> ObjectKey {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    match ext {
        Some(e) => ObjectKey::new(format!(
            "{WHATSAPP_ATTACHMENTS_FOLDER}/{sha256_hex}.{}",
            e.to_ascii_lowercase()
        )),
        None => ObjectKey::new(format!("{WHATSAPP_ATTACHMENTS_FOLDER}/{sha256_hex}")),
    }
}

fn sanitize_filename(raw: Option<&str>, mime: &str, media_id: &str) -> String {
    if let Some(name) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        let cleaned: String = name
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
            .take(120)
            .collect();
        let trimmed = cleaned.trim_matches('.');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let ext = match mime.split(';').next().unwrap_or_default().trim() {
        "application/pdf" => "pdf",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/webp" => "webp",
        "text/plain" => "txt",
        "text/csv" => "csv",
        _ => "bin",
    };
    format!("whatsapp-{media_id}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatsapp_media_mime_allowlist_blocks_html_and_scripts() {
        assert!(is_allowed_whatsapp_mime("application/pdf"));
        assert!(is_allowed_whatsapp_mime("image/png; charset=binary"));
        assert!(!is_allowed_whatsapp_mime("text/html"));
        assert!(!is_allowed_whatsapp_mime("application/javascript"));
        assert!(!is_allowed_whatsapp_mime("image/svg+xml"));
    }
}
