//! Shared protocol helpers for chat transport adapters (Slack, Microsoft Teams, WhatsApp).
//!
//! Provides constant-time HMAC-SHA256 signature verification, replay-window validation, and the
//! shared [`http::ChatHttpClient`] built on [`crate::adapters::guarded_http`].

pub mod hint_responder;
pub mod http;
pub(crate) mod meeting_reply;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub use hint_responder::ChatInteractiveHintResponder;
pub use http::{ChatHttpClient, ChatHttpError, ChatHttpRequest, ChatHttpResponse};

type HmacSha256 = Hmac<Sha256>;

/// Default webhook timestamp replay window (±5 minutes).
pub const DEFAULT_WEBHOOK_REPLAY_WINDOW_SECS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReplayWindowError {
    #[error("webhook timestamp is outside the allowed ±{max_skew_secs}s replay window")]
    OutsideWindow { max_skew_secs: u64 },
}

/// Verifies `expected_hex` (case-insensitive 64-char hex digest) against `HMAC-SHA256(secret, payload)`
/// in constant time. Never short-circuits on byte mismatches.
pub fn verify_hmac_sha256_hex(secret: &[u8], payload: &[u8], expected_hex: &str) -> bool {
    let Some(expected_bytes) = decode_hex_32(expected_hex) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret) else {
        return false;
    };
    mac.update(payload);
    let computed = mac.finalize().into_bytes();
    computed.as_slice().ct_eq(&expected_bytes).into()
}

/// Computes lowercase hex `HMAC-SHA256(secret, payload)`.
pub fn compute_hmac_sha256_hex(secret: &[u8], payload: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC-SHA256 accepts any key length");
    mac.update(payload);
    let digest = mac.finalize().into_bytes();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Validates that `timestamp_secs` is within `±max_skew_secs` of `now_secs`.
pub fn verify_replay_timestamp(
    timestamp_secs: i64,
    now_secs: i64,
    max_skew_secs: u64,
) -> Result<(), ReplayWindowError> {
    let skew = now_secs.abs_diff(timestamp_secs);
    if skew > max_skew_secs {
        return Err(ReplayWindowError::OutsideWindow { max_skew_secs });
    }
    Ok(())
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    for (i, chunk) in pairs.iter().enumerate() {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_kit_hmac_and_replay_window_checks() {
        let secret = b"top-secret-key";
        let body = b"v0:1700000000:{\"type\":\"event_callback\"}";
        let sig = compute_hmac_sha256_hex(secret, body);
        assert!(verify_hmac_sha256_hex(secret, body, &sig));
        assert!(verify_hmac_sha256_hex(
            secret,
            body,
            &sig.to_ascii_uppercase()
        ));
        assert!(!verify_hmac_sha256_hex(b"wrong-secret", body, &sig));
        assert!(!verify_hmac_sha256_hex(secret, body, "not-hex"));
        assert!(!verify_hmac_sha256_hex(secret, body, &sig[..62]));

        assert!(verify_replay_timestamp(1_700_000_000, 1_700_000_299, 300).is_ok());
        assert!(verify_replay_timestamp(1_700_000_300, 1_700_000_000, 300).is_ok());
        assert!(verify_replay_timestamp(1_700_000_000, 1_700_000_301, 300).is_err());
        assert!(verify_replay_timestamp(1_700_000_301, 1_700_000_000, 300).is_err());
    }
}
