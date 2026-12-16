//! Newtype wrappers around `String` for identifiers that are easy to mix up
//! (company slug vs. channel slug, email address vs. RFC Message-ID, ...).
//! See `src/AGENTS.md` for when to reach for one of these instead of `String`.

use std::borrow::Borrow;
use std::fmt;
use std::ops::Deref;

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde::{Deserialize, Serialize};

macro_rules! string_newtype_storage {
    ($name:ident) => {
        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
            pub fn into_string(self) -> String {
                self.0
            }
        }
        impl Deref for $name {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_string())
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
macro_rules! string_newtype_insensitive_traits {
    ($name:ident, $fold:path) => {
        impl PartialEq for $name {
            fn eq(&self, other: &Self) -> bool {
                $fold(self.as_str()) == $fold(other.as_str())
            }
        }
        impl Eq for $name {}
        impl std::hash::Hash for $name {
            fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
                std::hash::Hash::hash(&$fold(self.as_str()), state);
            }
        }
        impl Ord for $name {
            fn cmp(&self, other: &Self) -> std::cmp::Ordering {
                $fold(self.as_str()).cmp(&$fold(other.as_str()))
            }
        }
        impl PartialOrd for $name {
            fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
                Some(self.cmp(other))
            }
        }
        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                $fold(self.as_str()) == $fold(other)
            }
        }
        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                $fold(self.as_str()) == $fold(other)
            }
        }
        impl PartialEq<String> for $name {
            fn eq(&self, other: &String) -> bool {
                $fold(self.as_str()) == $fold(other)
            }
        }
    };
}
macro_rules! string_newtype {
    ($name:ident) => {
        #[derive(
            Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);
        string_newtype_storage!($name);
        impl Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }
        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }
        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }
        impl PartialEq<String> for $name {
            fn eq(&self, other: &String) -> bool {
                &self.0 == other
            }
        }
    };
    ($name:ident, case_insensitive = $fold:path) => {
        #[derive(Debug, Default, Clone, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
        string_newtype_storage!($name);
        // Borrow<str> would disagree with the case-insensitive Eq/Hash contract.
        string_newtype_insensitive_traits!($name, $fold);
    };
}

/// Matches the PostgreSQL18 pg_unicode_fast generated document key (Unicode16).
pub fn fold_knowledge_name(value: &str) -> String {
    icu_casemap::CaseMapper::new()
        .fold_string(value.trim())
        .into_owned()
}
string_newtype!(
    KnowledgeDocumentName,
    case_insensitive = fold_knowledge_name
);
string_newtype!(KnowledgeDocumentKey);
string_newtype!(EmbeddingModelId);
impl KnowledgeDocumentName {
    pub fn key(&self) -> KnowledgeDocumentKey {
        fold_knowledge_name(self.as_str()).into()
    }
}

// A company's URL slug, e.g. the `acme` in `support@acme.mailagents.com`.
string_newtype!(CompanySlug);

// Deployment mail domain and public application origin have distinct uses.
string_newtype!(MailDomain);
string_newtype!(PublicBaseUrl);

// A model vendor selected independently from the model name it offers.
string_newtype!(ModelProvider);

impl ModelProvider {
    /// Providers are matched case-insensitively wherever they are compared, so the fold happens
    /// once, here. Scattering `trim().to_ascii_lowercase()` across call sites is how the two
    /// halves of a comparison drift apart.
    pub fn canonical(value: impl AsRef<str>) -> Self {
        Self(value.as_ref().trim().to_ascii_lowercase())
    }
}

// One provider-specific model identifier. Kept distinct from `ModelProvider` because the two are
// submitted and persisted beside each other throughout model-connection configuration.
string_newtype!(ModelName);

impl ModelName {
    /// Trims but does not fold case: model identifiers are assigned by the provider and are
    /// case-sensitive (`gpt-4o` is not `GPT-4o`). The asymmetry with [`ModelProvider::canonical`]
    /// is deliberate, and stating it once here is what stops each comparison re-deciding it.
    pub fn canonical(value: impl AsRef<str>) -> Self {
        Self(value.as_ref().trim().to_string())
    }
}

// A channel's URL slug, e.g. the `support` in `support@acme.mailagents.com`.
string_newtype!(ChannelSlug);

// A department's slug, unique within its company. It is also the address of the department's own
// desk, so it obeys the channel slug rules, but it names a department, not a channel.
string_newtype!(DepartmentSlug);

// A company MCP catalog identifier, distinct from a mail channel address.
string_newtype!(McpConnectionSlug);

// A company HTTP connection identifier, unique within its company and usable by blueprints.
string_newtype!(HttpConnectionSlug);

impl HttpConnectionSlug {
    /// The longest slug the column stores (matching `company_mcp_connections_slug_check`).
    pub const MAX_CHARS: usize = 100;

    /// Lowercase ASCII letters, digits and inner hyphens, neither leading nor trailing.
    ///
    /// Mirrored by `workflow_http_connections_slug_check`, so a value that parses always stores.
    pub fn parse(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err("An HTTP connection slug is required.".to_string());
        }
        if trimmed.chars().count() > Self::MAX_CHARS {
            return Err(format!(
                "An HTTP connection slug may be at most {} characters.",
                Self::MAX_CHARS
            ));
        }
        let charset_ok = trimmed
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !charset_ok || trimmed.starts_with('-') || trimmed.ends_with('-') {
            return Err(
                "An HTTP connection slug uses lowercase letters, digits and hyphens, such as stripe-eu."
                    .to_string(),
            );
        }
        Ok(Self(trimmed.to_string()))
    }

    /// Suggest a valid lowercase hyphenated slug from an HTTP origin's hostname.
    pub fn suggest_from_origin(origin: &str) -> Self {
        let host = url::Url::parse(origin)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| origin.to_owned());
        let mut slug = String::new();
        let mut last_hyphen = true;
        for ch in host.chars() {
            if ch.is_ascii_alphanumeric() {
                slug.push(ch.to_ascii_lowercase());
                last_hyphen = false;
            } else if !last_hyphen {
                slug.push('-');
                last_hyphen = true;
            }
            if slug.len() >= Self::MAX_CHARS {
                break;
            }
        }
        let trimmed = slug.trim_matches('-');
        if trimmed.is_empty() {
            Self("http-connection".to_string())
        } else {
            Self(trimmed.to_string())
        }
    }
}

// A person's or an agent's address in the company namespace (plan 10 blueprints): what a document
// names a member, a role holder or a room's roster entry by. Distinct from the desk and unit slugs
// it sits beside in one document, so a swapped reference does not compile.
string_newtype!(PrincipalSlug);

// An email address as seen on the wire (not necessarily normalized/lowercased
// by construction — callers that need a normalized form should still trim /
// lowercase explicitly, this type only prevents mixing addresses up with
// unrelated strings such as slugs or message IDs).
string_newtype!(EmailAddress);

impl EmailAddress {
    /// Compare two addresses the way a mail system does: ignoring case.
    ///
    /// The derived `PartialEq` is case-*sensitive*, which is right for a `String` and wrong for an
    /// address — `Ops@Example.com` and `ops@example.com` are one mailbox. The columns these are
    /// matched against are `CITEXT`, so a `==` here would disagree with the same comparison made in
    /// Postgres. Anything deciding *who someone is* must go through this rather than `==`.
    pub fn eq_ignore_case(&self, other: &Self) -> bool {
        self.0.trim().eq_ignore_ascii_case(other.0.trim())
    }
}

// An RFC 5322 `Message-ID` (or `In-Reply-To` / one entry of `References`).
string_newtype!(MessageId);

// An Outlook conversation index, distinct from an RFC Message-ID. Construction and transparent
// deserialization stay permissive so an old malformed durable payload remains readable; use
// `parse` before storage or lookup.
string_newtype!(ThreadIndex);

const THREAD_INDEX_ROOT_BYTES: usize = 22;
const THREAD_INDEX_RESPONSE_BYTES: usize = 5;
pub const MAX_THREAD_INDEX_RESPONSE_LEVELS: usize = 128;
pub const MAX_THREAD_INDEX_DECODED_BYTES: usize =
    THREAD_INDEX_ROOT_BYTES + THREAD_INDEX_RESPONSE_BYTES * MAX_THREAD_INDEX_RESPONSE_LEVELS;
pub const MAX_THREAD_INDEX_ENCODED_BYTES: usize = MAX_THREAD_INDEX_DECODED_BYTES.div_ceil(3) * 4;
/// Enough room for RFC 2045 line folding while keeping work independent of the message-size cap.
pub const THREAD_INDEX_FOLDING_ALLOWANCE_BYTES: usize = 64;
pub const MAX_THREAD_INDEX_RAW_BYTES: usize =
    MAX_THREAD_INDEX_ENCODED_BYTES + THREAD_INDEX_FOLDING_ALLOWANCE_BYTES;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ThreadIndexParseError {
    #[error("empty")]
    Empty,
    #[error("raw_length_limit")]
    RawLengthLimit,
    #[error("invalid_base64")]
    InvalidBase64,
    #[error("invalid_length")]
    InvalidLength,
    #[error("response_level_limit")]
    ResponseLevelLimit,
    #[error("invalid_version")]
    InvalidVersion,
}

impl ThreadIndexParseError {
    pub const fn metric_reason(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::RawLengthLimit => "raw_length_limit",
            Self::InvalidBase64 => "invalid_base64",
            Self::InvalidLength => "invalid_length",
            Self::ResponseLevelLimit => "response_level_limit",
            Self::InvalidVersion => "invalid_version",
        }
    }

    pub const fn warning_slot(self) -> usize {
        match self {
            Self::Empty => 0,
            Self::RawLengthLimit => 1,
            Self::InvalidBase64 => 2,
            Self::InvalidLength => 3,
            Self::ResponseLevelLimit => 4,
            Self::InvalidVersion => 5,
        }
    }
}

impl ThreadIndex {
    /// Parse the bounded Microsoft MAPI shape and return canonical padded Base64.
    pub fn parse(raw: &str) -> Result<Self, ThreadIndexParseError> {
        let bytes = Self::decode_and_validate(raw)?;
        Ok(Self(BASE64_STANDARD.encode(bytes)))
    }

    /// Every binary ancestor, root first and the exact value last.
    ///
    /// Revalidates because the transparent newtype may have come from an old durable payload or a
    /// permissive `From<String>` call rather than [`Self::parse`].
    pub fn ancestor_chain(&self) -> Result<Vec<Self>, ThreadIndexParseError> {
        let bytes = Self::decode_and_validate(&self.0)?;
        let response_levels = (bytes.len() - THREAD_INDEX_ROOT_BYTES) / THREAD_INDEX_RESPONSE_BYTES;
        let mut ancestors = Vec::with_capacity(response_levels + 1);
        for level in 0..=response_levels {
            let prefix_len = THREAD_INDEX_ROOT_BYTES + level * THREAD_INDEX_RESPONSE_BYTES;
            ancestors.push(Self(BASE64_STANDARD.encode(&bytes[..prefix_len])));
        }
        Ok(ancestors)
    }

    fn decode_and_validate(raw: &str) -> Result<Vec<u8>, ThreadIndexParseError> {
        if raw.len() > MAX_THREAD_INDEX_RAW_BYTES {
            return Err(ThreadIndexParseError::RawLengthLimit);
        }

        let compact: Vec<u8> = raw
            .bytes()
            .filter(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            .collect();
        if compact.is_empty() {
            return Err(ThreadIndexParseError::Empty);
        }

        let decoded = BASE64_STANDARD
            .decode(compact)
            .map_err(|_| ThreadIndexParseError::InvalidBase64)?;
        if decoded.len() < THREAD_INDEX_ROOT_BYTES
            || !(decoded.len() - THREAD_INDEX_ROOT_BYTES)
                .is_multiple_of(THREAD_INDEX_RESPONSE_BYTES)
        {
            return Err(ThreadIndexParseError::InvalidLength);
        }

        let response_levels =
            (decoded.len() - THREAD_INDEX_ROOT_BYTES) / THREAD_INDEX_RESPONSE_BYTES;
        if response_levels > MAX_THREAD_INDEX_RESPONSE_LEVELS {
            return Err(ThreadIndexParseError::ResponseLevelLimit);
        }
        if decoded[0] != 0x01 {
            return Err(ThreadIndexParseError::InvalidVersion);
        }

        Ok(decoded)
    }
}

// A profile picture's URL, for a user or an agent. Rendered straight into an `<img src>`, which is
// why it is parsed rather than taken as typed -- see [`AvatarUrl::parse`].
string_newtype!(AvatarUrl);

impl AvatarUrl {
    /// What a submitted avatar field means: `Ok(None)` for a blank one (the letter bubble), and an
    /// error for anything that is not an `http`/`https` URL.
    ///
    /// The scheme check is the point of the type. The value ends up in an `<img src>` on every page
    /// that shows the owner, so `javascript:` and `data:` are refused here, at the one place a URL
    /// enters the system, rather than at each of the places that render one.
    pub fn parse(value: &str) -> Result<Option<Self>, String> {
        let trimmed = value.trim();

        if trimmed.is_empty() {
            return Ok(None);
        }

        let scheme_ok = ["http://", "https://"]
            .iter()
            .any(|scheme| trimmed.len() > scheme.len() && starts_with_ignore_case(trimmed, scheme));

        if !scheme_ok {
            return Err("An avatar URL must start with http:// or https://.".to_string());
        }

        Ok(Some(Self(trimmed.to_string())))
    }
}

// Where an uploaded file lives inside its bucket, e.g. `avatars/1f0c....png`. Distinct from the
// URL it is served from: one is a key the storage API takes, the other is what a browser fetches.
string_newtype!(ObjectKey);

impl ObjectKey {
    /// A fresh key under `folder`, named by a UUID rather than by anything the uploader sent.
    ///
    /// The name is generated, not derived from the client's file name, so `../` and a colliding
    /// upload are both impossible by construction rather than by sanitizing a submitted string.
    pub fn generated(folder: &str, extension: &str) -> Self {
        Self(format!(
            "{folder}/{name}.{extension}",
            folder = folder.trim_matches('/'),
            name = uuid::Uuid::new_v4(),
        ))
    }
}

// The opaque last segment of one company's Resend webhook URL, e.g. the `9f2c...` in
// `https://example.com/webhooks/email/resend_api/9f2c...`.
//
// Distinct from every other identifier a webhook could be addressed by -- and from `CompanySlug`
// in particular -- because it is the one string that says which tenant an unauthenticated request
// belongs to. Deliberately carries no company name: it is registered in a Resend dashboard the
// application does not control, and a token survives a rename that a slug would not.
string_newtype!(ResendApiWebhookToken);

impl ResendApiWebhookToken {
    /// The exact length the column's own check constraint enforces.
    pub const LENGTH: usize = 32;

    /// A fresh token: 122 bits of randomness, spelled as the 32 lowercase hex digits the column
    /// accepts. Generated rather than derived from anything about the company, so knowing a
    /// tenant tells an attacker nothing about the URL its mail arrives on.
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().simple().to_string())
    }

    /// What a URL path segment means. `None` for anything this application would not have
    /// written, so a malformed segment is refused before it reaches a query.
    pub fn parse(value: &str) -> Option<Self> {
        let trimmed = value.trim();
        (trimmed.len() == Self::LENGTH
            && trimmed
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()))
        .then(|| Self(trimmed.to_string()))
    }
}

// The `authserv-id` an `Authentication-Results` header must carry for its verdicts to be believed,
// e.g. `resend.com`.
//
// A newtype because it travels beside [`ResendApiWebhookToken`] as a sibling field of the same
// integration, and because it has a comparison rule of its own: the header names it
// case-insensitively, and re-deciding that at each reader is how a forged header becomes a pass.
string_newtype!(AuthservId);

impl AuthservId {
    /// The longest value the column stores.
    pub const MAX_BYTES: usize = 255;

    /// One `authserv-id` token, trimmed. Rejects the whitespace-bearing values that could never
    /// match a header, rather than storing one that silently authenticates nothing.
    pub fn parse(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err("An authserv-id is required.".to_string());
        }
        if trimmed.len() > Self::MAX_BYTES {
            return Err(format!(
                "An authserv-id may be at most {} characters.",
                Self::MAX_BYTES
            ));
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err("An authserv-id is one token, such as resend.com.".to_string());
        }
        Ok(Self(trimmed.to_string()))
    }
}

// The public URL an uploaded object is served from. Becomes an [`AvatarUrl`] only by going through
// [`AvatarUrl::parse`], so a misconfigured base URL cannot put a non-`http` scheme in an `<img>`.
string_newtype!(ObjectUrl);

// The id of one tool a Rig run declares to the model. Workflow tools are named by `TypeName` and
// dispatched by workflow actions; this id keys the run's own record of a call.
//
// A newtype because it keys the run's tool registry, its trace and its diagnostics. It
// deliberately has no `parse`: a tool id is valid only by being registered in that run, and the
// registry's lookup is that check.
string_newtype!(ToolId);

// A skill's stable identifier within its company, which its catalogue entry in a Rig run carries.
string_newtype!(SkillSlug);

impl SkillSlug {
    /// The longest slug the column stores.
    pub const MAX_CHARS: usize = 120;

    /// Lowercase letters, digits and single-position hyphens, neither leading nor trailing.
    ///
    /// The same charset as `agents_slug_format`, and mirrored by the `skills_slug_format` CHECK,
    /// so a value that parses always stores rather than failing at the database with a constraint
    /// name in place of a message.
    pub fn parse(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err("A skill slug is required.".to_string());
        }
        if trimmed.chars().count() > Self::MAX_CHARS {
            return Err(format!(
                "A skill slug may be at most {} characters.",
                Self::MAX_CHARS
            ));
        }
        let charset_ok = trimmed
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !charset_ok || trimmed.starts_with('-') || trimmed.ends_with('-') {
            return Err(
                "A skill slug uses lowercase letters, digits and hyphens, such as triage-invoice."
                    .to_string(),
            );
        }
        Ok(Self(trimmed.to_string()))
    }
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// `UUIDv8(SHA-256(parts concatenated))`, RFC 9562 version 8 (custom), variant 10: the id a
/// keyed operation derives, so a retry with the same key names the same record. Each caller puts
/// its own domain prefix first, so keys of different kinds never alias.
pub fn keyed_uuid(parts: &[&[u8]]) -> uuid::Uuid {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest.finalize()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation_index(response_levels: usize) -> Vec<u8> {
        let mut bytes: Vec<u8> = (0..THREAD_INDEX_ROOT_BYTES)
            .map(|index| index as u8)
            .collect();
        bytes[0] = 0x01;
        for level in 0..response_levels {
            bytes.extend((0..THREAD_INDEX_RESPONSE_BYTES).map(|offset| {
                (THREAD_INDEX_ROOT_BYTES + level * THREAD_INDEX_RESPONSE_BYTES + offset) as u8
            }));
        }
        bytes
    }

    fn encoded_index(response_levels: usize) -> String {
        BASE64_STANDARD.encode(conversation_index(response_levels))
    }

    #[test]
    fn thread_index_canonicalizes_and_derives_binary_ancestors() {
        let root = encoded_index(0);
        let direct_reply = encoded_index(1);
        let second_reply = encoded_index(2);
        let third_reply = encoded_index(3);

        assert_eq!(ThreadIndex::parse(&root).unwrap().as_str(), root);
        assert_eq!(
            ThreadIndex::parse(&direct_reply)
                .unwrap()
                .ancestor_chain()
                .unwrap(),
            [root.clone(), direct_reply.clone()].map(ThreadIndex::from)
        );
        assert_eq!(
            ThreadIndex::parse(&second_reply)
                .unwrap()
                .ancestor_chain()
                .unwrap(),
            [root.clone(), direct_reply.clone(), second_reply.clone()].map(ThreadIndex::from)
        );
        assert_eq!(
            ThreadIndex::parse(&third_reply)
                .unwrap()
                .ancestor_chain()
                .unwrap(),
            [root, direct_reply, second_reply, third_reply].map(ThreadIndex::from)
        );
    }

    #[test]
    fn thread_index_normalizes_rfc_2045_folding() {
        let canonical = encoded_index(3);
        let folded = format!("{}\r\n\t{}", &canonical[..28], &canonical[28..]);
        assert_eq!(ThreadIndex::parse(&folded).unwrap().as_str(), canonical);
    }

    #[test]
    fn thread_index_rejects_malformed_and_unbounded_values() {
        assert_eq!(ThreadIndex::parse(""), Err(ThreadIndexParseError::Empty));
        assert_eq!(
            ThreadIndex::parse("not base64!!"),
            Err(ThreadIndexParseError::InvalidBase64)
        );

        let mut wrong_version = conversation_index(0);
        wrong_version[0] = 0x02;
        assert_eq!(
            ThreadIndex::parse(&BASE64_STANDARD.encode(wrong_version)),
            Err(ThreadIndexParseError::InvalidVersion)
        );
        assert_eq!(
            ThreadIndex::parse(&BASE64_STANDARD.encode([0x01; 21])),
            Err(ThreadIndexParseError::InvalidLength)
        );
        assert_eq!(
            ThreadIndex::parse(&BASE64_STANDARD.encode([0x01; 23])),
            Err(ThreadIndexParseError::InvalidLength)
        );
        assert_eq!(
            ThreadIndex::parse(&encoded_index(MAX_THREAD_INDEX_RESPONSE_LEVELS + 1)),
            Err(ThreadIndexParseError::ResponseLevelLimit)
        );
        assert_eq!(
            ThreadIndex::parse(&"A".repeat(MAX_THREAD_INDEX_RAW_BYTES + 1)),
            Err(ThreadIndexParseError::RawLengthLimit)
        );
    }

    #[test]
    fn thread_index_work_is_bounded_at_the_accepted_maximum() {
        let raw = encoded_index(MAX_THREAD_INDEX_RESPONSE_LEVELS);
        assert_eq!(raw.len(), MAX_THREAD_INDEX_ENCODED_BYTES);
        let parsed = ThreadIndex::parse(&raw).unwrap();
        let ancestors = parsed.ancestor_chain().unwrap();
        assert_eq!(ancestors.len(), MAX_THREAD_INDEX_RESPONSE_LEVELS + 1);
        assert_eq!(ancestors.last(), Some(&parsed));
    }

    #[test]
    fn thread_index_json_stays_permissive_until_the_decision_boundary() {
        let malformed: ThreadIndex = serde_json::from_str(r#""legacy-invalid""#).unwrap();
        assert_eq!(malformed.as_str(), "legacy-invalid");
        assert!(ThreadIndex::parse(malformed.as_str()).is_err());

        let canonical = ThreadIndex::parse(&encoded_index(1)).unwrap();
        let json = serde_json::to_string(&canonical).unwrap();
        let restored: ThreadIndex = serde_json::from_str(&json).unwrap();
        assert_eq!(ThreadIndex::parse(restored.as_str()).unwrap(), canonical);
    }

    /// An avatar URL is rendered into an `<img src>`, so what `parse` refuses is a security
    /// boundary and not a formatting preference.
    #[test]
    fn an_avatar_url_is_an_http_url_or_nothing() {
        assert_eq!(
            AvatarUrl::parse("https://example.com/me.png").unwrap(),
            Some(AvatarUrl::from("https://example.com/me.png"))
        );
        assert_eq!(
            AvatarUrl::parse("  http://example.com/me.png  ").unwrap(),
            Some(AvatarUrl::from("http://example.com/me.png"))
        );
        // A scheme is matched the way URLs are: case-insensitively.
        assert_eq!(
            AvatarUrl::parse("HTTPS://example.com/me.png").unwrap(),
            Some(AvatarUrl::from("HTTPS://example.com/me.png"))
        );

        // Blank is how a picture is removed, not an error.
        assert_eq!(AvatarUrl::parse("").unwrap(), None);
        assert_eq!(AvatarUrl::parse("   ").unwrap(), None);

        // Everything a page must never be pointed at.
        assert!(AvatarUrl::parse("javascript:alert(1)").is_err());
        assert!(AvatarUrl::parse("data:image/svg+xml,<svg/>").is_err());
        assert!(AvatarUrl::parse("//example.com/me.png").is_err());
        assert!(AvatarUrl::parse("example.com/me.png").is_err());
        // A scheme with nothing after it is not a URL either.
        assert!(AvatarUrl::parse("https://").is_err());
    }

    #[test]
    fn a_generated_object_key_is_named_by_us_not_by_the_uploader() {
        let key = ObjectKey::generated("avatars", "png");

        assert!(key.starts_with("avatars/"), "{key}");
        assert!(key.ends_with(".png"), "{key}");
        // Nothing but the folder, a UUID and the extension, so no upload can walk out of the
        // folder or land on another one's name.
        assert_eq!(key.matches('/').count(), 1);
        assert_eq!(key.len(), "avatars/".len() + 36 + ".png".len());
        assert_ne!(ObjectKey::generated("avatars", "png"), key);

        // A folder written with slashes around it still produces one clean join.
        assert!(ObjectKey::generated("/pictures/", "jpg").starts_with("pictures/"));
    }

    #[test]
    fn a_skill_slug_that_parses_is_one_the_column_accepts() {
        for accepted in ["triage-invoice", "a", "v2", "read-the-2nd-invoice"] {
            assert_eq!(
                SkillSlug::parse(accepted).expect(accepted).as_str(),
                accepted
            );
        }

        // Trimmed, because a form submits what a person typed.
        assert_eq!(SkillSlug::parse("  triage  ").unwrap(), "triage");

        for refused in [
            "",
            "   ",
            "-triage",
            "triage-",
            "Triage",
            "triage invoice",
            "triage_invoice",
            "triage.invoice",
            "triage/../etc",
        ] {
            assert!(
                SkillSlug::parse(refused).is_err(),
                "{refused:?} would fail the skills_slug_format CHECK"
            );
        }

        assert!(SkillSlug::parse(&"a".repeat(SkillSlug::MAX_CHARS)).is_ok());
        assert!(SkillSlug::parse(&"a".repeat(SkillSlug::MAX_CHARS + 1)).is_err());
    }

    #[test]
    fn http_slug_parse_and_suggest_match_column_bounds() {
        for accepted in ["stripe-eu", "a", "v2", "billing-api-2"] {
            assert_eq!(
                HttpConnectionSlug::parse(accepted)
                    .expect(accepted)
                    .as_str(),
                accepted
            );
        }
        assert_eq!(HttpConnectionSlug::parse("  stripe  ").unwrap(), "stripe");
        for refused in [
            "",
            "   ",
            "-stripe",
            "stripe-",
            "Stripe",
            "stripe eu",
            "stripe_eu",
            "stripe.eu",
        ] {
            assert!(
                HttpConnectionSlug::parse(refused).is_err(),
                "{refused:?} must be refused"
            );
        }
        assert!(HttpConnectionSlug::parse(&"a".repeat(HttpConnectionSlug::MAX_CHARS)).is_ok());
        assert!(HttpConnectionSlug::parse(&"a".repeat(HttpConnectionSlug::MAX_CHARS + 1)).is_err());
        assert_eq!(
            HttpConnectionSlug::suggest_from_origin("https://api.stripe.com").as_str(),
            "api-stripe-com"
        );
        assert_eq!(
            HttpConnectionSlug::suggest_from_origin("http://127.0.0.1:8080").as_str(),
            "127-0-0-1"
        );
    }
}
