//! One redaction rule for provider responses that may echo an active credential (HTTP
//! actions and MCP tool results): occurrences of the secret in strings, object keys and
//! scalars, plus values under credential-bearing field names.
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

const MAX_DEPTH: usize = 32;
pub(crate) const REDACTED: &str = "[REDACTED]";

pub(crate) fn redact_text(value: &str, secret: Option<&SecretString>) -> String {
    match secret {
        Some(secret) => value.replace(secret.expose_secret(), REDACTED),
        None => value.to_owned(),
    }
}

fn credential_field(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization" | "cookie" | "set-cookie" | "x-api-key" | "api-key" | "proxy-authorization"
    )
}

/// Redacts in place. Returns false (and leaves a partially redacted value that the caller
/// must discard) when nesting exceeds the bound.
#[must_use]
pub(crate) fn redact_json(value: &mut Value, secret: Option<&SecretString>) -> bool {
    redact_at(value, secret, 0)
}

fn redact_at(value: &mut Value, secret: Option<&SecretString>, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match value {
        Value::String(text) => *text = redact_text(text, secret),
        Value::Array(values) => {
            for value in values {
                if !redact_at(value, secret, depth + 1) {
                    return false;
                }
            }
        }
        Value::Object(values) => {
            let old = std::mem::take(values);
            for (name, mut value) in old {
                if credential_field(&name) {
                    value = json!(REDACTED);
                } else if !redact_at(&mut value, secret, depth + 1) {
                    return false;
                }
                values.insert(redact_text(&name, secret), value);
            }
        }
        Value::Number(_) | Value::Bool(_) | Value::Null => {
            // A bearer token can itself be a JSON scalar (for example a numeric PIN).
            // Parsing a provider's echo must not make it escape string redaction.
            if secret.is_some_and(|secret| value.to_string().contains(secret.expose_secret())) {
                *value = json!(REDACTED);
            }
        }
    }
    true
}

/// Bytes a stored or rendered payload preview may hold.
pub(crate) const PAYLOAD_PREVIEW_BYTES: usize = 512;
const MAX_SCRUB_DEPTH: usize = 32;

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "secret",
        "token",
        "password",
        "passwd",
        "authorization",
        "api_key",
        "apikey",
        "signature",
        "private_key",
        "access_token",
        "refresh_token",
        "client_secret",
        "webhook_secret",
        "credential",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn scrub_sensitive_keys(value: &mut Value, depth: usize) {
    if depth >= MAX_SCRUB_DEPTH {
        *value = Value::String("[redacted]".into());
        return;
    }
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key(k) {
                    *v = Value::String("[redacted]".into());
                } else {
                    scrub_sensitive_keys(v, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                scrub_sensitive_keys(item, depth + 1);
            }
        }
        _ => {}
    }
}

fn truncate_utf8(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let ellipsis = '…';
    let ellipsis_len = ellipsis.len_utf8();
    if max_bytes < ellipsis_len {
        let mut end = max_bytes;
        while end > 0 && !input.is_char_boundary(end) {
            end -= 1;
        }
        return input[..end].to_owned();
    }
    let mut end = max_bytes - ellipsis_len;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + ellipsis_len);
    out.push_str(&input[..end]);
    out.push(ellipsis);
    out
}

/// Run `#[must_use] redact_json` (fail-closed to `"[redacted payload]"` on failure), scrub
/// sensitive keys with bounded recursion depth (`MAX_SCRUB_DEPTH = 32`), and truncate on a UTF-8
/// char boundary so the serialized preview is strictly `<= max_bytes`.
pub(crate) fn sanitize_json_preview(value: &Value, max_bytes: usize) -> String {
    let mut scrubbed = value.clone();
    if !redact_json(&mut scrubbed, None) {
        return "[redacted payload]".into();
    }
    scrub_sensitive_keys(&mut scrubbed, 0);
    match serde_json::to_string(&scrubbed) {
        Ok(text) => truncate_utf8(&text, max_bytes),
        Err(_) => "[redacted payload]".into(),
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn triggers_preview_truncate_utf8_and_depth_bound_strictly_enforced() {
        // Multi-byte UTF-8 (4-byte emoji + 3-byte euro) must never exceed exact max_bytes.
        let multibyte = "€😀".repeat(200);
        assert!(multibyte.len() > PAYLOAD_PREVIEW_BYTES);
        let truncated = truncate_utf8(&multibyte, PAYLOAD_PREVIEW_BYTES);
        assert!(
            truncated.len() <= PAYLOAD_PREVIEW_BYTES,
            "truncated byte length {} exceeded {}",
            truncated.len(),
            PAYLOAD_PREVIEW_BYTES
        );
        assert!(truncated.ends_with('…'));

        // Tiny bounds < ellipsis UTF-8 width also stay strictly <= max_bytes.
        let tiny = truncate_utf8("abcdef", 2);
        assert!(tiny.len() <= 2);

        // Deeply nested JSON (> MAX_SCRUB_DEPTH) fails closed cleanly without leaking deep leaf.
        let mut nested = json!({"leaf_secret": "deep-secret-value"});
        for _ in 0..40 {
            nested = json!({"n": nested});
        }
        let preview = sanitize_json_preview(&nested, PAYLOAD_PREVIEW_BYTES);
        assert!(preview.len() <= PAYLOAD_PREVIEW_BYTES);
        assert!(
            !preview.contains("deep-secret-value"),
            "deeply nested value must be redacted fail-closed"
        );
        assert!(preview.contains("[redacted"));
    }
}
