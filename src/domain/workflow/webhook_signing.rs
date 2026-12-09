//! Signing material of inbound webhook triggers: the secret an operator enters and the Generic
//! HMAC scheme's configuration (finding 03 #4). Every path that stores either checks it here, and
//! the verifier reads it back through the same functions, so what is accepted is what verifies.

use std::ops::RangeInclusive;

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value};

use super::WebhookVerifierKind;

/// Default replay window for schemes that sign a timestamp.
pub const DEFAULT_TOLERANCE_SECONDS: i64 = 300;
/// Smallest replay window an author may configure.
pub const MIN_TOLERANCE_SECONDS: i64 = 10;
/// Largest replay window an author may configure.
pub const MAX_TOLERANCE_SECONDS: i64 = 3600;

/// Length bounds of an entered signing secret, after trimming.
pub const SIGNING_SECRET_BYTES: RangeInclusive<usize> = 16..=256;
/// Prefix of the secrets Stripe and Standard Webhooks senders issue, and of minted secrets.
pub const SIGNING_SECRET_PREFIX: &str = "whsec_";
/// Key length a Standard Webhooks secret decodes to.
const STANDARD_WEBHOOKS_KEY_BYTES: RangeInclusive<usize> = 24..=64;
/// Characters a Stripe secret carries after its prefix.
const MIN_STRIPE_SECRET_BODY: usize = 16;
/// Longest Generic header name.
const MAX_HEADER_NAME_BYTES: usize = 64;
/// Longest Generic signature prefix.
const MAX_SIGNATURE_PREFIX_BYTES: usize = 32;

impl WebhookVerifierKind {
    /// Whether the provider issues the signing secret, so the trigger cannot mint one and stays
    /// paused until the operator enters the provider's secret.
    pub const fn provider_issues_secret(self) -> bool {
        matches!(self, Self::StripeV1)
    }
}

/// Why an entered signing secret was refused. The messages never contain the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SigningSecretError {
    #[error("A signing secret is 16–256 characters with no spaces or control characters")]
    Shape,
    #[error("This provider's signing secrets start with whsec_")]
    MissingPrefix,
    #[error("A Standard Webhooks signing secret is whsec_ followed by base64 of 24–64 bytes")]
    StandardWebhooksKey,
    #[error("A Stripe signing secret is whsec_ followed by at least 16 characters")]
    StripeBody,
}

/// A signing secret an operator entered, checked for the trigger's scheme.
pub struct WebhookSigningSecret(SecretString);

impl WebhookSigningSecret {
    /// Trims surrounding ASCII whitespace, then requires 16–256 visible ASCII characters and the
    /// scheme's own shape.
    pub fn parse(kind: WebhookVerifierKind, raw: &str) -> Result<Self, SigningSecretError> {
        let secret = raw.trim_matches([' ', '\t', '\r', '\n']);
        if !SIGNING_SECRET_BYTES.contains(&secret.len())
            || !secret.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
        {
            return Err(SigningSecretError::Shape);
        }
        match kind {
            WebhookVerifierKind::StandardWebhooksV1 => {
                if !secret.starts_with(SIGNING_SECRET_PREFIX) {
                    return Err(SigningSecretError::MissingPrefix);
                }
                standard_webhooks_key(secret).ok_or(SigningSecretError::StandardWebhooksKey)?;
            }
            WebhookVerifierKind::StripeV1 => {
                let body = secret
                    .strip_prefix(SIGNING_SECRET_PREFIX)
                    .ok_or(SigningSecretError::MissingPrefix)?;
                if body.len() < MIN_STRIPE_SECRET_BODY {
                    return Err(SigningSecretError::StripeBody);
                }
            }
            WebhookVerifierKind::GitHubSha256
            | WebhookVerifierKind::LinearSha256
            | WebhookVerifierKind::GenericHmacSha256 => {}
        }
        Ok(Self(SecretString::from(secret.to_owned())))
    }

    pub fn into_secret(self) -> SecretString {
        self.0
    }

    pub fn expose(&self) -> &str {
        self.0.expose_secret()
    }
}

/// The HMAC key of a Standard Webhooks secret: `whsec_` followed by base64 of 24–64 bytes.
/// Anything else has no key, so it verifies nothing.
pub fn standard_webhooks_key(secret: &str) -> Option<Vec<u8>> {
    let encoded = secret.strip_prefix(SIGNING_SECRET_PREFIX)?;
    let key = STANDARD
        .decode(encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(encoded))
        .ok()?;
    STANDARD_WEBHOOKS_KEY_BYTES
        .contains(&key.len())
        .then_some(key)
}

/// How a Generic HMAC signature is encoded in its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenericSignatureEncoding {
    Hex,
    Base64,
}

impl GenericSignatureEncoding {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Base64 => "base64",
        }
    }
}

/// Why a verifier configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifierConfigError {
    #[error("verifier config must be a JSON object")]
    NotAnObject,
    #[error("verifier config has an unknown field `{0}`")]
    UnknownField(String),
    #[error("`{0}` must be an HTTP header name of at most 64 characters")]
    HeaderName(&'static str),
    #[error("`signature_header` is required")]
    MissingSignatureHeader,
    #[error("`signature_prefix` must be at most 32 visible characters")]
    SignaturePrefix,
    #[error("`encoding` must be `hex` or `base64`")]
    Encoding,
    #[error("`tolerance_seconds` must be a whole number from 10 to 3600")]
    Tolerance,
}

/// The configuration of a Generic HMAC-SHA256 trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenericVerifierConfig {
    /// Lower-case header carrying the signature.
    pub signature_header: String,
    /// Text before the encoded signature, such as `sha256=`.
    pub signature_prefix: String,
    pub encoding: GenericSignatureEncoding,
    /// Lower-case header carrying a signed Unix timestamp. When present, the signature covers
    /// `timestamp.body` and the timestamp must be within the tolerance.
    pub timestamp_header: Option<String>,
    /// Lower-case header whose value is shown with the delivery. It is not signed, so it never
    /// identifies a delivery for deduplication (finding 03 #1).
    pub delivery_id_header: Option<String>,
    pub tolerance_seconds: i64,
}

impl GenericVerifierConfig {
    pub fn parse(config: &Value) -> Result<Self, VerifierConfigError> {
        let object = config.as_object().ok_or(VerifierConfigError::NotAnObject)?;
        if let Some(unknown) = object.keys().find(|key| {
            !matches!(
                key.as_str(),
                "signature_header"
                    | "signature_prefix"
                    | "encoding"
                    | "timestamp_header"
                    | "delivery_id_header"
                    | "tolerance_seconds"
            )
        }) {
            return Err(VerifierConfigError::UnknownField(unknown.clone()));
        }
        let signature_header = header_name(object, "signature_header")?
            .ok_or(VerifierConfigError::MissingSignatureHeader)?;
        let signature_prefix = match object.get("signature_prefix") {
            None => String::new(),
            Some(value) => {
                let prefix = value.as_str().ok_or(VerifierConfigError::SignaturePrefix)?;
                if prefix.len() > MAX_SIGNATURE_PREFIX_BYTES
                    || !prefix.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
                {
                    return Err(VerifierConfigError::SignaturePrefix);
                }
                prefix.to_owned()
            }
        };
        let encoding = match object.get("encoding").map(Value::as_str) {
            None | Some(Some("hex")) => GenericSignatureEncoding::Hex,
            Some(Some("base64")) => GenericSignatureEncoding::Base64,
            Some(_) => return Err(VerifierConfigError::Encoding),
        };
        Ok(Self {
            signature_header,
            signature_prefix,
            encoding,
            timestamp_header: header_name(object, "timestamp_header")?,
            delivery_id_header: header_name(object, "delivery_id_header")?,
            tolerance_seconds: tolerance_seconds(config)?,
        })
    }

    /// The stored form, which [`Self::parse`] reads back unchanged.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "signature_header".into(),
            self.signature_header.clone().into(),
        );
        if !self.signature_prefix.is_empty() {
            object.insert(
                "signature_prefix".into(),
                self.signature_prefix.clone().into(),
            );
        }
        object.insert("encoding".into(), self.encoding.as_str().into());
        if let Some(header) = &self.timestamp_header {
            object.insert("timestamp_header".into(), header.clone().into());
        }
        if let Some(header) = &self.delivery_id_header {
            object.insert("delivery_id_header".into(), header.clone().into());
        }
        object.insert("tolerance_seconds".into(), self.tolerance_seconds.into());
        Value::Object(object)
    }
}

/// The replay window of a verifier configuration: absent means the default.
pub fn tolerance_seconds(config: &Value) -> Result<i64, VerifierConfigError> {
    let Some(raw) = config.get("tolerance_seconds") else {
        return Ok(DEFAULT_TOLERANCE_SECONDS);
    };
    raw.as_i64()
        .filter(|secs| (MIN_TOLERANCE_SECONDS..=MAX_TOLERANCE_SECONDS).contains(secs))
        .ok_or(VerifierConfigError::Tolerance)
}

/// An optional header name: an RFC 9110 token of at most 64 characters, stored in lower case.
fn header_name(
    object: &Map<String, Value>,
    field: &'static str,
) -> Result<Option<String>, VerifierConfigError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    let name = value
        .as_str()
        .ok_or(VerifierConfigError::HeaderName(field))?;
    let is_token = !name.is_empty()
        && name.len() <= MAX_HEADER_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte));
    if !is_token {
        return Err(VerifierConfigError::HeaderName(field));
    }
    Ok(Some(name.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MINTED: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw8Sn6nb0eZz0";

    #[test]
    fn entered_secrets_are_trimmed_and_checked_for_their_scheme() {
        use WebhookVerifierKind::*;
        let parsed = WebhookSigningSecret::parse(GitHubSha256, "  \tcorrect-horse-battery\r\n");
        assert_eq!(parsed.unwrap().expose(), "correct-horse-battery");
        let refusals = [
            (
                GitHubSha256,
                "correct horse battery",
                SigningSecretError::Shape,
            ),
            (GitHubSha256, "fifteen-bytes-x", SigningSecretError::Shape),
            (LinearSha256, &"x".repeat(257), SigningSecretError::Shape),
            (
                GenericHmacSha256,
                "secret-with-\u{e9}-accent",
                SigningSecretError::Shape,
            ),
            (
                StandardWebhooksV1,
                &MINTED[6..],
                SigningSecretError::MissingPrefix,
            ),
            (
                StandardWebhooksV1,
                "whsec_not*base64*at*all*here",
                SigningSecretError::StandardWebhooksKey,
            ),
            // Base64 of 16 bytes: a key shorter than 24 bytes.
            (
                StandardWebhooksV1,
                "whsec_AAAAAAAAAAAAAAAAAAAAAA==",
                SigningSecretError::StandardWebhooksKey,
            ),
            (
                StripeV1,
                "sk_live_0123456789abcdef",
                SigningSecretError::MissingPrefix,
            ),
            (StripeV1, "whsec_0123456789", SigningSecretError::StripeBody),
        ];
        for (kind, raw, expected) in refusals {
            assert_eq!(
                WebhookSigningSecret::parse(kind, raw).err(),
                Some(expected),
                "{kind} {raw:?}"
            );
        }
        for kind in [
            StandardWebhooksV1,
            StripeV1,
            GitHubSha256,
            LinearSha256,
            GenericHmacSha256,
        ] {
            assert!(WebhookSigningSecret::parse(kind, MINTED).is_ok(), "{kind}");
        }
        assert_eq!(standard_webhooks_key(MINTED).map(|key| key.len()), Some(32));
        assert_eq!(standard_webhooks_key("whsec_%%%"), None);
        assert_eq!(standard_webhooks_key(&MINTED[6..]), None);
    }

    #[test]
    fn generic_config_round_trips_and_refuses_what_cannot_verify() {
        let config = GenericVerifierConfig::parse(&json!({
            "signature_header": "X-Signature",
            "signature_prefix": "sha256=",
            "encoding": "base64",
            "timestamp_header": "X-Timestamp",
            "delivery_id_header": "X-Delivery",
            "tolerance_seconds": 60
        }))
        .unwrap();
        assert_eq!(config.signature_header, "x-signature");
        assert_eq!(config.timestamp_header.as_deref(), Some("x-timestamp"));
        assert_eq!(GenericVerifierConfig::parse(&config.to_json()), Ok(config));

        let minimal = GenericVerifierConfig::parse(&json!({"signature_header": "x-sig"})).unwrap();
        assert_eq!(minimal.encoding, GenericSignatureEncoding::Hex);
        assert_eq!(minimal.tolerance_seconds, DEFAULT_TOLERANCE_SECONDS);

        let refusals = [
            (json!({}), VerifierConfigError::MissingSignatureHeader),
            (json!([]), VerifierConfigError::NotAnObject),
            (
                json!({"signature_header": "x sig"}),
                VerifierConfigError::HeaderName("signature_header"),
            ),
            (
                json!({"signature_header": "x-sig", "timestamp_header": ""}),
                VerifierConfigError::HeaderName("timestamp_header"),
            ),
            (
                json!({"signature_header": "x-sig", "encoding": "hex2"}),
                VerifierConfigError::Encoding,
            ),
            (
                json!({"signature_header": "x-sig", "signature_prefix": "a b"}),
                VerifierConfigError::SignaturePrefix,
            ),
            (
                json!({"signature_header": "x-sig", "tolerance_seconds": 5}),
                VerifierConfigError::Tolerance,
            ),
            (
                json!({"signature_header": "x-sig", "secret": "x"}),
                VerifierConfigError::UnknownField("secret".into()),
            ),
        ];
        for (config, expected) in refusals {
            assert_eq!(
                GenericVerifierConfig::parse(&config),
                Err(expected),
                "{config}"
            );
        }
    }
}
