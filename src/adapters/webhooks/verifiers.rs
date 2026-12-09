//! Pluggable constant-time HMAC-SHA256 webhook signature verifiers (`ET-P02-D3`).
//!
//! Uses `ring::hmac::verify` directly across all five schemes with hard header length and
//! candidate-count bounds to prevent verification CPU/memory DoS before JSON parsing.

use std::collections::BTreeMap;

use axum::http::HeaderMap;
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use chrono::{DateTime, Utc};
use ring::hmac;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

use crate::domain::workflow::WebhookVerifierKind;
use crate::domain::workflow::webhook_signing::{
    GenericSignatureEncoding, GenericVerifierConfig, standard_webhooks_key, tolerance_seconds,
};

/// Maximum byte length allowed for any signature/timestamp/delivery header inspected during auth.
pub const MAX_SIGNATURE_HEADER_BYTES: usize = 2048;
/// Maximum candidate signatures permitted in multi-signature headers (`StandardWebhooksV1`, `StripeV1`).
pub const MAX_SIGNATURE_CANDIDATES: usize = 8;
/// Maximum length of a captured delivery ID header.
const MAX_DELIVERY_ID_BYTES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureError {
    MissingHeader,
    HeaderTooLong,
    TooManyCandidates,
    MalformedHeader,
    TimestampExpired,
    InvalidConfig,
    Mismatch,
}

impl SignatureError {
    pub const fn metric_reason(self) -> &'static str {
        match self {
            Self::MissingHeader => "missing_header",
            Self::HeaderTooLong => "header_too_long",
            Self::TooManyCandidates => "too_many_candidates",
            Self::MalformedHeader => "malformed_header",
            Self::TimestampExpired => "timestamp_expired",
            Self::InvalidConfig => "invalid_config",
            Self::Mismatch => "mismatch",
        }
    }
}

/// Timestamp replay check deferred until after HMAC verification, the size limit, the ingress
/// rate limit and JSON parsing. `LinearSha256` signs only the body, so its signed body field
/// `webhookTimestamp` is the only freshness proof, and a body without it is refused (finding
/// 03 #1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeferredJsonTimestampCheck {
    pub field_name: &'static str,
    pub tolerance_seconds: i64,
}

/// Verified signature metadata returned on cryptographic authentication success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSignature {
    /// A delivery id the signature covers (Standard Webhooks `webhook-id`). Unsigned delivery
    /// headers are display facts only, so nothing an attacker can change without the secret
    /// changes a delivery's idempotency key (finding 03 #1).
    pub delivery_id: Option<String>,
    /// A timestamp the signature covers.
    pub timestamp_raw: Option<String>,
    pub safe_header_facts: BTreeMap<String, String>,
    pub deferred_json_timestamp: Option<DeferredJsonTimestampCheck>,
}

/// Pluggable signature verifier for inbound webhook trigger schemes.
pub trait WebhookSignatureVerifier: Send + Sync {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        config: &Value,
        now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError>;
}

/// Resolve the static verifier implementation for a `WebhookVerifierKind`.
pub fn verifier_for(kind: WebhookVerifierKind) -> &'static dyn WebhookSignatureVerifier {
    static STANDARD_WEBHOOKS: StandardWebhooksV1Verifier = StandardWebhooksV1Verifier;
    static STRIPE: StripeV1Verifier = StripeV1Verifier;
    static GITHUB: GitHubSha256Verifier = GitHubSha256Verifier;
    static LINEAR: LinearSha256Verifier = LinearSha256Verifier;
    static GENERIC: GenericHmacSha256Verifier = GenericHmacSha256Verifier;

    match kind {
        WebhookVerifierKind::StandardWebhooksV1 => &STANDARD_WEBHOOKS,
        WebhookVerifierKind::StripeV1 => &STRIPE,
        WebhookVerifierKind::GitHubSha256 => &GITHUB,
        WebhookVerifierKind::LinearSha256 => &LINEAR,
        WebhookVerifierKind::GenericHmacSha256 => &GENERIC,
    }
}

/// Validate a deferred JSON millisecond/second timestamp after HMAC & rate limiting.
pub fn validate_deferred_json_timestamp(
    payload: &Value,
    check: DeferredJsonTimestampCheck,
    now: DateTime<Utc>,
) -> Result<(), SignatureError> {
    let Some(raw) = payload.get(check.field_name) else {
        return Err(SignatureError::MalformedHeader);
    };
    let Some(ts_num) = raw.as_i64() else {
        return Err(SignatureError::MalformedHeader);
    };
    let ts_secs = normalize_unix_seconds(ts_num);
    check_timestamp_window(ts_secs, now.timestamp(), check.tolerance_seconds)
}

pub struct StandardWebhooksV1Verifier;
pub struct StripeV1Verifier;
pub struct GitHubSha256Verifier;
pub struct LinearSha256Verifier;
pub struct GenericHmacSha256Verifier;

impl WebhookSignatureVerifier for StandardWebhooksV1Verifier {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        config: &Value,
        now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError> {
        let tolerance = extract_tolerance_seconds(config)?;
        let id = required_header(headers, "webhook-id")?;
        if id.len() > MAX_DELIVERY_ID_BYTES || id.chars().any(char::is_control) {
            return Err(SignatureError::MalformedHeader);
        }
        let ts_raw = required_header(headers, "webhook-timestamp")?;
        let ts_secs: i64 = ts_raw
            .parse()
            .map_err(|_| SignatureError::MalformedHeader)?;
        check_timestamp_window(ts_secs, now.timestamp(), tolerance)?;

        let sig_header = required_header(headers, "webhook-signature")?;
        let mut candidates: Vec<Vec<u8>> = Vec::new();
        for token in sig_header.split_whitespace() {
            if let Some(encoded) = token.strip_prefix("v1,") {
                if candidates.len() >= MAX_SIGNATURE_CANDIDATES {
                    return Err(SignatureError::TooManyCandidates);
                }
                if let Ok(decoded) = decode_base64_flex(encoded) {
                    candidates.push(decoded);
                }
            }
        }
        if candidates.is_empty() {
            return Err(SignatureError::MalformedHeader);
        }

        let mut signed = Vec::with_capacity(id.len() + ts_raw.len() + raw_body.len() + 2);
        signed.extend_from_slice(id.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(ts_raw.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(raw_body);

        let matched = secrets.iter().any(|secret| {
            standard_webhooks_key(secret.expose_secret())
                .is_some_and(|key| verify_hmac_sha256_any(&key, &signed, &candidates))
        });
        if !matched {
            return Err(SignatureError::Mismatch);
        }

        let mut facts = BTreeMap::new();
        insert_safe_fact(&mut facts, "webhook_id", id);
        insert_safe_fact(&mut facts, "webhook_timestamp", ts_raw);
        Ok(VerifiedSignature {
            delivery_id: Some(id.to_owned()),
            timestamp_raw: Some(ts_raw.to_owned()),
            safe_header_facts: facts,
            deferred_json_timestamp: None,
        })
    }
}

impl WebhookSignatureVerifier for StripeV1Verifier {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        config: &Value,
        now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError> {
        let tolerance = extract_tolerance_seconds(config)?;
        let sig_header = required_header(headers, "stripe-signature")?;

        let mut timestamp: Option<&str> = None;
        let mut candidates: Vec<Vec<u8>> = Vec::new();
        for part in sig_header.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            match k.trim() {
                "t" => timestamp = Some(v.trim()),
                "v1" => {
                    if candidates.len() >= MAX_SIGNATURE_CANDIDATES {
                        return Err(SignatureError::TooManyCandidates);
                    }
                    if let Ok(decoded) = decode_hex_32(v.trim()) {
                        candidates.push(decoded.to_vec());
                    }
                }
                _ => {}
            }
        }
        let ts_raw = timestamp.ok_or(SignatureError::MalformedHeader)?;
        let ts_secs: i64 = ts_raw
            .parse()
            .map_err(|_| SignatureError::MalformedHeader)?;
        check_timestamp_window(ts_secs, now.timestamp(), tolerance)?;
        if candidates.is_empty() {
            return Err(SignatureError::MalformedHeader);
        }

        let mut signed = Vec::with_capacity(ts_raw.len() + 1 + raw_body.len());
        signed.extend_from_slice(ts_raw.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(raw_body);

        let matched = secrets.iter().any(|secret| {
            verify_hmac_sha256_any(secret.expose_secret().as_bytes(), &signed, &candidates)
        });
        if !matched {
            return Err(SignatureError::Mismatch);
        }

        let mut facts = BTreeMap::new();
        insert_safe_fact(&mut facts, "stripe_timestamp", ts_raw);
        Ok(VerifiedSignature {
            delivery_id: None,
            timestamp_raw: Some(ts_raw.to_owned()),
            safe_header_facts: facts,
            deferred_json_timestamp: None,
        })
    }
}

impl WebhookSignatureVerifier for GitHubSha256Verifier {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        _config: &Value,
        _now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError> {
        let sig_header = required_header(headers, "x-hub-signature-256")?;
        let hex_sig = sig_header
            .strip_prefix("sha256=")
            .ok_or(SignatureError::MalformedHeader)?;
        let expected = decode_hex_32(hex_sig)?;

        let matched = secrets.iter().any(|secret| {
            let key = hmac::Key::new(hmac::HMAC_SHA256, secret.expose_secret().as_bytes());
            hmac::verify(&key, raw_body, &expected).is_ok()
        });
        if !matched {
            return Err(SignatureError::Mismatch);
        }

        // GitHub signs only the body: its delivery header is shown, never deduplicated on.
        let mut facts = BTreeMap::new();
        if let Some(delivery) = optional_delivery_id(headers, "x-github-delivery") {
            insert_safe_fact(&mut facts, "github_delivery", &delivery);
        }
        if let Ok(Some(event)) = optional_header(headers, "x-github-event") {
            insert_safe_fact(&mut facts, "github_event", event);
        }
        Ok(VerifiedSignature {
            delivery_id: None,
            timestamp_raw: None,
            safe_header_facts: facts,
            deferred_json_timestamp: None,
        })
    }
}

impl WebhookSignatureVerifier for LinearSha256Verifier {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        config: &Value,
        _now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError> {
        let tolerance = extract_tolerance_seconds(config)?;
        // F5: ALWAYS verify Linear-Signature HMAC over raw bytes FIRST before touching JSON!
        let sig_header = required_header(headers, "linear-signature")?;
        let expected = decode_hex_32(sig_header)?;

        let matched = secrets.iter().any(|secret| {
            let key = hmac::Key::new(hmac::HMAC_SHA256, secret.expose_secret().as_bytes());
            hmac::verify(&key, raw_body, &expected).is_ok()
        });
        if !matched {
            return Err(SignatureError::Mismatch);
        }

        // Linear signs only the body. Its delivery and timestamp headers are shown, never trusted:
        // freshness comes from the signed body field `webhookTimestamp`, which must be present.
        let mut facts = BTreeMap::new();
        if let Some(delivery) = optional_delivery_id(headers, "linear-delivery") {
            insert_safe_fact(&mut facts, "linear_delivery", &delivery);
        }
        if let Ok(Some(event)) = optional_header(headers, "linear-event") {
            insert_safe_fact(&mut facts, "linear_event", event);
        }
        if let Ok(Some(timestamp)) = optional_header(headers, "linear-timestamp") {
            insert_safe_fact(&mut facts, "linear_timestamp", timestamp);
        }
        Ok(VerifiedSignature {
            delivery_id: None,
            timestamp_raw: None,
            safe_header_facts: facts,
            deferred_json_timestamp: Some(DeferredJsonTimestampCheck {
                field_name: "webhookTimestamp",
                tolerance_seconds: tolerance,
            }),
        })
    }
}

impl WebhookSignatureVerifier for GenericHmacSha256Verifier {
    fn verify(
        &self,
        headers: &HeaderMap,
        raw_body: &[u8],
        secrets: &[&SecretString],
        config: &Value,
        now: DateTime<Utc>,
    ) -> Result<VerifiedSignature, SignatureError> {
        let config =
            GenericVerifierConfig::parse(config).map_err(|_| SignatureError::InvalidConfig)?;
        let tolerance = config.tolerance_seconds;

        let sig_raw = required_header(headers, &config.signature_header)?;
        let encoded = sig_raw
            .strip_prefix(config.signature_prefix.as_str())
            .ok_or(SignatureError::MalformedHeader)?;
        let candidate = match config.encoding {
            GenericSignatureEncoding::Hex => decode_hex_32(encoded)?.to_vec(),
            GenericSignatureEncoding::Base64 => decode_base64_flex(encoded)?,
        };

        let mut facts = BTreeMap::new();
        let (signed_payload, timestamp_raw) = if let Some(ts_name) = &config.timestamp_header {
            let ts_raw = required_header(headers, ts_name)?;
            let ts_secs: i64 = ts_raw
                .parse()
                .map_err(|_| SignatureError::MalformedHeader)?;
            check_timestamp_window(ts_secs, now.timestamp(), tolerance)?;
            insert_safe_fact(&mut facts, "webhook_timestamp", ts_raw);
            let mut buf = Vec::with_capacity(ts_raw.len() + 1 + raw_body.len());
            buf.extend_from_slice(ts_raw.as_bytes());
            buf.push(b'.');
            buf.extend_from_slice(raw_body);
            (buf, Some(ts_raw.to_owned()))
        } else {
            (raw_body.to_vec(), None)
        };

        let candidates = [candidate];
        let matched = secrets.iter().any(|secret| {
            verify_hmac_sha256_any(
                secret.expose_secret().as_bytes(),
                &signed_payload,
                &candidates,
            )
        });
        if !matched {
            return Err(SignatureError::Mismatch);
        }

        // The delivery header is not signed: it is shown, never deduplicated on.
        if let Some(delivery) = config
            .delivery_id_header
            .as_deref()
            .and_then(|name| optional_delivery_id(headers, name))
        {
            insert_safe_fact(&mut facts, "delivery_id", &delivery);
        }
        Ok(VerifiedSignature {
            delivery_id: None,
            timestamp_raw,
            safe_header_facts: facts,
            deferred_json_timestamp: None,
        })
    }
}

fn verify_hmac_sha256_any(key_bytes: &[u8], signed: &[u8], candidates: &[Vec<u8>]) -> bool {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key_bytes);
    candidates
        .iter()
        .any(|candidate| hmac::verify(&key, signed, candidate).is_ok())
}

fn decode_base64_flex(encoded: &str) -> Result<Vec<u8>, SignatureError> {
    STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .map_err(|_| SignatureError::MalformedHeader)
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], SignatureError> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return Err(SignatureError::MalformedHeader);
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_nibble(bytes[2 * i]).ok_or(SignatureError::MalformedHeader)?;
        let lo = hex_nibble(bytes[2 * i + 1]).ok_or(SignatureError::MalformedHeader)?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn normalize_unix_seconds(raw: i64) -> i64 {
    // Timestamps >= 10^12 are milliseconds (e.g., Linear webhookTimestamp).
    if raw.abs() >= 1_000_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

fn check_timestamp_window(
    ts_secs: i64,
    now_secs: i64,
    tolerance_secs: i64,
) -> Result<(), SignatureError> {
    if ts_secs <= 0 {
        return Err(SignatureError::TimestampExpired);
    }
    let delta = (now_secs - ts_secs).abs();
    if delta > tolerance_secs {
        return Err(SignatureError::TimestampExpired);
    }
    Ok(())
}

fn extract_tolerance_seconds(config: &Value) -> Result<i64, SignatureError> {
    tolerance_seconds(config).map_err(|_| SignatureError::InvalidConfig)
}

fn required_header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, SignatureError> {
    optional_header(headers, name)?.ok_or(SignatureError::MissingHeader)
}

fn optional_header<'a>(
    headers: &'a HeaderMap,
    name: &str,
) -> Result<Option<&'a str>, SignatureError> {
    let Some(value) = headers.get(name) else {
        return Ok(None);
    };
    if value.as_bytes().len() > MAX_SIGNATURE_HEADER_BYTES {
        return Err(SignatureError::HeaderTooLong);
    }
    let text = value
        .to_str()
        .map_err(|_| SignatureError::MalformedHeader)?
        .trim();
    if text.is_empty() {
        return Ok(None);
    }
    Ok(Some(text))
}

fn optional_delivery_id(headers: &HeaderMap, name: &str) -> Option<String> {
    optional_header(headers, name)
        .ok()
        .flatten()
        .filter(|value| {
            value.len() <= MAX_DELIVERY_ID_BYTES && !value.chars().any(char::is_control)
        })
        .map(str::to_owned)
}

fn insert_safe_fact(facts: &mut BTreeMap<String, String>, key: &str, value: &str) {
    if !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control) {
        facts.insert(key.to_owned(), value.to_owned());
    }
}

/// Encode bytes as lowercase hex (helper shared by ingress fallback hashing & tests).
pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use serde_json::json;

    fn sign_hmac(key_bytes: &[u8], msg: &[u8]) -> Vec<u8> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, key_bytes);
        hmac::sign(&key, msg).as_ref().to_vec()
    }

    #[test]
    fn webhook_trigger_verifier_standard_webhooks_v1_valid_stale_bounds_and_dual_secret() {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        let primary = SecretString::from("whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw");
        let secondary = SecretString::from("whsec_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        let body = br#"{"event":"order.created"}"#;
        let msg = format!(
            "msg_123.{}.{}",
            now.timestamp(),
            std::str::from_utf8(body).unwrap()
        );

        let sig_sec = STANDARD.encode(sign_hmac(
            &standard_webhooks_key(secondary.expose_secret()).unwrap(),
            msg.as_bytes(),
        ));
        let mut headers = HeaderMap::new();
        headers.insert("webhook-id", HeaderValue::from_static("msg_123"));
        headers.insert(
            "webhook-timestamp",
            HeaderValue::from_str(&now.timestamp().to_string()).unwrap(),
        );
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&format!("v1,{sig_sec}")).unwrap(),
        );

        // Dual secret accepts secondary during grace window.
        let verified = verifier_for(WebhookVerifierKind::StandardWebhooksV1)
            .verify(&headers, body, &[&primary, &secondary], &json!({}), now)
            .expect("secondary secret verifies");
        assert_eq!(verified.delivery_id.as_deref(), Some("msg_123"));

        // Primary-only rejects secondary once grace expires.
        assert_eq!(
            verifier_for(WebhookVerifierKind::StandardWebhooksV1).verify(
                &headers,
                body,
                &[&primary],
                &json!({}),
                now
            ),
            Err(SignatureError::Mismatch)
        );

        // Stale timestamp (>300s) rejected.
        let stale_now = now + chrono::Duration::seconds(301);
        assert_eq!(
            verifier_for(WebhookVerifierKind::StandardWebhooksV1).verify(
                &headers,
                body,
                &[&primary, &secondary],
                &json!({}),
                stale_now
            ),
            Err(SignatureError::TimestampExpired)
        );

        // >8 signature candidates rejected before HMAC verification (F5).
        let nine = (0..9)
            .map(|_| format!("v1,{sig_sec}"))
            .collect::<Vec<_>>()
            .join(" ");
        headers.insert("webhook-signature", HeaderValue::from_str(&nine).unwrap());
        assert_eq!(
            verifier_for(WebhookVerifierKind::StandardWebhooksV1).verify(
                &headers,
                body,
                &[&primary, &secondary],
                &json!({}),
                now
            ),
            Err(SignatureError::TooManyCandidates)
        );

        // Oversized header (>2048 bytes) rejected.
        let oversized = "v1,".to_owned() + &"A".repeat(MAX_SIGNATURE_HEADER_BYTES + 10);
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&oversized).unwrap(),
        );
        assert_eq!(
            verifier_for(WebhookVerifierKind::StandardWebhooksV1).verify(
                &headers,
                body,
                &[&primary],
                &json!({}),
                now
            ),
            Err(SignatureError::HeaderTooLong)
        );
    }

    #[test]
    fn webhook_trigger_verifier_stripe_github_linear_and_generic() {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        let secret = SecretString::from("whsec_test_stripe_secret");
        let body = br#"{"id":"evt_1","webhookTimestamp":1765000000000}"#;

        // 1. StripeV1 valid + >8 candidates rejected + stale rejected.
        let ts = now.timestamp().to_string();
        let stripe_sig = encode_hex(&sign_hmac(
            secret.expose_secret().as_bytes(),
            format!("{ts}.{}", std::str::from_utf8(body).unwrap()).as_bytes(),
        ));
        let mut h = HeaderMap::new();
        h.insert(
            "stripe-signature",
            HeaderValue::from_str(&format!("t={ts},v1={stripe_sig}")).unwrap(),
        );
        verifier_for(WebhookVerifierKind::StripeV1)
            .verify(&h, body, &[&secret], &json!({}), now)
            .expect("stripe valid");

        let too_many_v1 = format!(
            "t={ts},{}",
            (0..9)
                .map(|_| format!("v1={stripe_sig}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        h.insert(
            "stripe-signature",
            HeaderValue::from_str(&too_many_v1).unwrap(),
        );
        assert_eq!(
            verifier_for(WebhookVerifierKind::StripeV1).verify(
                &h,
                body,
                &[&secret],
                &json!({}),
                now
            ),
            Err(SignatureError::TooManyCandidates)
        );

        // 2. GitHubSha256 valid + truncated rejected.
        let gh_sig = encode_hex(&sign_hmac(secret.expose_secret().as_bytes(), body));
        let mut gh = HeaderMap::new();
        gh.insert(
            "x-hub-signature-256",
            HeaderValue::from_str(&format!("sha256={gh_sig}")).unwrap(),
        );
        gh.insert("x-github-delivery", HeaderValue::from_static("gh-deliv-1"));
        let res = verifier_for(WebhookVerifierKind::GitHubSha256)
            .verify(&gh, body, &[&secret], &json!({}), now)
            .expect("github valid");
        // Finding 03 #1: the unsigned delivery header is a display fact, never a dedup key.
        assert_eq!(res.delivery_id, None);
        assert_eq!(
            res.safe_header_facts
                .get("github_delivery")
                .map(String::as_str),
            Some("gh-deliv-1")
        );

        gh.insert(
            "x-hub-signature-256",
            HeaderValue::from_static("sha256=abcd"),
        );
        assert_eq!(
            verifier_for(WebhookVerifierKind::GitHubSha256).verify(
                &gh,
                body,
                &[&secret],
                &json!({}),
                now
            ),
            Err(SignatureError::MalformedHeader)
        );

        // 3. LinearSha256 verifies HMAC BEFORE JSON parsing (even on malformed JSON body!).
        let bad_json = b"{not-valid-json";
        let mut lin = HeaderMap::new();
        lin.insert(
            "linear-signature",
            HeaderValue::from_str(&encode_hex(&[0u8; 32])).unwrap(),
        );
        assert_eq!(
            verifier_for(WebhookVerifierKind::LinearSha256).verify(
                &lin,
                bad_json,
                &[&secret],
                &json!({}),
                now
            ),
            Err(SignatureError::Mismatch)
        );

        let lin_sig = encode_hex(&sign_hmac(secret.expose_secret().as_bytes(), body));
        lin.insert("linear-signature", HeaderValue::from_str(&lin_sig).unwrap());
        let lin_ok = verifier_for(WebhookVerifierKind::LinearSha256)
            .verify(&lin, body, &[&secret], &json!({}), now)
            .expect("linear hmac valid");
        let deferred = lin_ok.deferred_json_timestamp.expect("deferred check set");
        let parsed: Value = serde_json::from_slice(body).unwrap();
        assert!(validate_deferred_json_timestamp(&parsed, deferred, now).is_ok());
        assert_eq!(
            validate_deferred_json_timestamp(
                &parsed,
                deferred,
                now + chrono::Duration::seconds(301)
            ),
            Err(SignatureError::TimestampExpired)
        );

        // 4. GenericHmacSha256 with base64 + timestamp_header.
        let generic_cfg = json!({
            "signature_header": "x-custom-sig",
            "signature_prefix": "hmac=",
            "encoding": "base64",
            "timestamp_header": "x-custom-ts",
            "delivery_id_header": "x-custom-id",
            "tolerance_seconds": 60
        });
        let generic_sig = STANDARD.encode(sign_hmac(
            secret.expose_secret().as_bytes(),
            format!("{ts}.{}", std::str::from_utf8(body).unwrap()).as_bytes(),
        ));
        let mut gen_h = HeaderMap::new();
        gen_h.insert(
            "x-custom-sig",
            HeaderValue::from_str(&format!("hmac={generic_sig}")).unwrap(),
        );
        gen_h.insert("x-custom-ts", HeaderValue::from_str(&ts).unwrap());
        gen_h.insert("x-custom-id", HeaderValue::from_static("gen-42"));
        let gen_ok = verifier_for(WebhookVerifierKind::GenericHmacSha256)
            .verify(&gen_h, body, &[&secret], &generic_cfg, now)
            .expect("generic valid");
        assert_eq!(gen_ok.delivery_id, None);
        assert_eq!(
            gen_ok
                .safe_header_facts
                .get("delivery_id")
                .map(String::as_str),
            Some("gen-42")
        );
        assert_eq!(gen_ok.timestamp_raw.as_deref(), Some(ts.as_str()));
        assert_eq!(
            verifier_for(WebhookVerifierKind::GenericHmacSha256).verify(
                &gen_h,
                body,
                &[&secret],
                &generic_cfg,
                now + chrono::Duration::seconds(61),
            ),
            Err(SignatureError::TimestampExpired)
        );
    }

    /// Finding 03 #1: Linear freshness comes only from the signed body. A fresh unsigned
    /// `Linear-Timestamp` header does not rescue a stale body, and a body without
    /// `webhookTimestamp` is refused.
    #[test]
    fn linear_freshness_is_the_signed_body_timestamp() {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        let secret = SecretString::from("lin_wh_0123456789abcdef");
        let verify = |body: &[u8], header_ts: Option<i64>| {
            let mut headers = HeaderMap::new();
            let sig = encode_hex(&sign_hmac(secret.expose_secret().as_bytes(), body));
            headers.insert("linear-signature", HeaderValue::from_str(&sig).unwrap());
            if let Some(ts) = header_ts {
                headers.insert(
                    "linear-timestamp",
                    HeaderValue::from_str(&ts.to_string()).unwrap(),
                );
            }
            let verified = verifier_for(WebhookVerifierKind::LinearSha256)
                .verify(&headers, body, &[&secret], &json!({}), now)
                .expect("the body signature verifies");
            assert_eq!(verified.delivery_id, None);
            assert_eq!(verified.timestamp_raw, None);
            let parsed: Value = serde_json::from_slice(body).unwrap();
            validate_deferred_json_timestamp(
                &parsed,
                verified.deferred_json_timestamp.expect("always checked"),
                now,
            )
        };
        let stale_ms = (now.timestamp() - 3_600) * 1_000;
        let stale = format!(r#"{{"action":"create","webhookTimestamp":{stale_ms}}}"#);
        assert_eq!(
            verify(stale.as_bytes(), Some(now.timestamp() * 1_000)),
            Err(SignatureError::TimestampExpired)
        );
        assert_eq!(
            verify(br#"{"action":"create"}"#, Some(now.timestamp() * 1_000)),
            Err(SignatureError::MalformedHeader)
        );
        let fresh = format!(
            r#"{{"action":"create","webhookTimestamp":{}}}"#,
            now.timestamp() * 1_000
        );
        assert_eq!(verify(fresh.as_bytes(), None), Ok(()));
    }

    /// Finding 03 #4: a Standard Webhooks secret that does not decode to a key verifies nothing,
    /// even when the sender signed with its raw bytes.
    #[test]
    fn undecodable_standard_webhooks_secrets_verify_nothing() {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        let secret = SecretString::from("whsec_not*base64*at*all*here");
        let body = br#"{"event":"x"}"#;
        let msg = format!(
            "msg_1.{}.{}",
            now.timestamp(),
            std::str::from_utf8(body).unwrap()
        );
        let sig = STANDARD.encode(sign_hmac(secret.expose_secret().as_bytes(), msg.as_bytes()));
        let mut headers = HeaderMap::new();
        headers.insert("webhook-id", HeaderValue::from_static("msg_1"));
        headers.insert(
            "webhook-timestamp",
            HeaderValue::from_str(&now.timestamp().to_string()).unwrap(),
        );
        headers.insert(
            "webhook-signature",
            HeaderValue::from_str(&format!("v1,{sig}")).unwrap(),
        );
        assert_eq!(
            verifier_for(WebhookVerifierKind::StandardWebhooksV1).verify(
                &headers,
                body,
                &[&secret],
                &json!({}),
                now
            ),
            Err(SignatureError::Mismatch)
        );
    }
}
