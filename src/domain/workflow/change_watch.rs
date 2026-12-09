//! Pure domain types, bounds, wildcard ignore-path parser, and safe DST-aware rolling
//! date/cursor template resolver for diff-gated Change-Watchers
//! (plan/.archive/07-external-event-triggers 03A, `ET-P03-D2`).

use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, Days, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::trigger::ChangeWatchDiffModeKind;
use super::webhook_filter::{MAX_JSON_PATH_BYTES, MAX_JSON_PATH_SEGMENTS};
use crate::domain::entities::schedule::ScheduleTimezone;

/// Maximum items extracted from one `ItemCollection` poll (fail-closed if exceeded).
pub const MAX_WATCHER_ITEMS_PER_POLL: usize = 500;
/// Smallest `max_seen_items`: one poll's page, so pruning never removes items the poll just
/// recorded (finding 03 #8). The schema CHECK holds the same bound.
pub const MIN_WATCHER_SEEN_ITEMS: u32 = 500;
const _: () = assert!(MIN_WATCHER_SEEN_ITEMS as usize == MAX_WATCHER_ITEMS_PER_POLL);
/// Maximum historical seen items loaded when `track_removals = true`.
pub const MAX_TRACKED_REMOVAL_ITEMS: usize = 5_000;
/// Maximum `ignore_paths` entries allowed in `WholeSnapshotHash`.
pub const MAX_WATCHER_IGNORE_PATHS: usize = 32;
/// Maximum `fingerprint_paths` entries allowed in `ItemCollection`.
pub const MAX_WATCHER_FINGERPRINT_PATHS: usize = 16;
/// Maximum nesting depth permitted in `query_template_json`.
pub const MAX_WATCHER_TEMPLATE_DEPTH: usize = 8;
/// Maximum serialized byte size of resolved `query_template_json`.
pub const MAX_WATCHER_TEMPLATE_BYTES: usize = 16 * 1024;
/// Maximum byte length of `watch_seen_items.item_key`.
pub const MAX_WATCHER_ITEM_KEY_BYTES: usize = 256;
/// Maximum byte length of `workflow_change_watchers.cursor_value`.
pub const MAX_WATCHER_CURSOR_BYTES: usize = 512;
/// Maximum rolling date offset in days for `{{today+Nd}}` / `{{today-Nd}}`.
pub const MAX_DATE_OFFSET_DAYS: u64 = 3_650;
/// Maximum serialized byte size of a workflow diff input emitted by a watcher poll.
pub const MAX_WATCHER_DIFF_PAYLOAD_BYTES: usize = 64 * 1024;
/// Consecutive hard authentication failures (401/403/OAuth revoked) before auto-pausing a watcher.
pub const MAX_CONSECUTIVE_AUTH_FAILURES: i32 = 3;
/// Minimum check interval in seconds (5 minutes).
pub const MIN_WATCHER_INTERVAL_SECONDS: i32 = 300;
/// Maximum check interval in seconds (24 hours).
pub const MAX_WATCHER_INTERVAL_SECONDS: i32 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChangeWatchError {
    #[error("invalid diff_config: {0}")]
    InvalidDiffConfig(String),
    #[error("invalid ignore path: {0}")]
    InvalidIgnorePath(String),
    #[error("invalid query template: {0}")]
    InvalidTemplate(String),
    #[error("resolved query template exceeds maximum of {MAX_WATCHER_TEMPLATE_BYTES} bytes")]
    TemplateTooLarge,
    #[error("items_path did not resolve to a JSON array")]
    MissingItemsArray,
    #[error("poll returned {actual} items, exceeding maximum of {MAX_WATCHER_ITEMS_PER_POLL}")]
    TooManyItems { actual: usize },
    #[error("item at index {index} has missing or invalid item_key")]
    InvalidItemKey { index: usize },
    #[error("duplicate item_key '{0}' within a single fetched page")]
    DuplicateItemKey(String),
    #[error(
        "cursor extracted from cursor_path is invalid or exceeds {MAX_WATCHER_CURSOR_BYTES} bytes"
    )]
    InvalidCursor,
    #[error("track_removals requires <= {MAX_TRACKED_REMOVAL_ITEMS} seen items")]
    TooManyTrackedItems,
}

/// Persistent memory status for one `(watcher_id, item_key)` in `watch_seen_items`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchSeenItemStatus {
    Seen,
    Reported,
    Skipped,
}

impl WatchSeenItemStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Seen => "seen",
            Self::Reported => "reported",
            Self::Skipped => "skipped",
        }
    }
}

impl fmt::Display for WatchSeenItemStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for WatchSeenItemStatus {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "seen" => Ok(Self::Seen),
            "reported" => Ok(Self::Reported),
            "skipped" => Ok(Self::Skipped),
            _ => Err("unknown watch_seen_items status"),
        }
    }
}

/// How `ItemCollection` changes are emitted to `TriggerAdmissionService`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeEmitMode {
    /// Emit one batched workflow run containing `{ added, updated, removed, diff_summary }`.
    #[default]
    Batched,
    /// Emit up to `max_runs_per_poll` separate runs (one per changed item) with distinct `firing_id`.
    PerItem,
}

/// Compact poll outcome recorded in `workflow_change_watch_polls.outcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchPollOutcome {
    BaselineSeeded,
    NoChange,
    Changed,
    Heartbeat,
    Refused,
    ConfigError,
    TransientError,
    AuthError,
    AutoPaused,
}

impl WatchPollOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BaselineSeeded => "baseline_seeded",
            Self::NoChange => "no_change",
            Self::Changed => "changed",
            Self::Heartbeat => "heartbeat",
            Self::Refused => "refused",
            Self::ConfigError => "config_error",
            Self::TransientError => "transient_error",
            Self::AuthError => "auth_error",
            Self::AutoPaused => "auto_paused",
        }
    }
}

impl FromStr for WatchPollOutcome {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "baseline_seeded" => Ok(Self::BaselineSeeded),
            "no_change" => Ok(Self::NoChange),
            "changed" => Ok(Self::Changed),
            "heartbeat" => Ok(Self::Heartbeat),
            "refused" => Ok(Self::Refused),
            "config_error" => Ok(Self::ConfigError),
            "transient_error" => Ok(Self::TransientError),
            "auth_error" => Ok(Self::AuthError),
            "auto_paused" => Ok(Self::AutoPaused),
            _ => Err("unknown workflow_change_watch_polls outcome"),
        }
    }
}

/// Segment of a bounded wildcard ignore path (supporting `$.a.b`, `$.items[0].ts`, `$.items[*].ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IgnorePathSegment {
    Field(String),
    Index(usize),
    Wildcard,
}

/// Validated ignore path used by canonical snapshot hashing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnorePath {
    segments: Vec<IgnorePathSegment>,
}

impl IgnorePath {
    pub fn parse(path: &str) -> Result<Self, ChangeWatchError> {
        if path.is_empty() || path.len() > MAX_JSON_PATH_BYTES || path.chars().any(char::is_control)
        {
            return Err(ChangeWatchError::InvalidIgnorePath(
                "path must be 1..=256 bytes without control characters".into(),
            ));
        }
        let trimmed = if path == "$" {
            return Err(ChangeWatchError::InvalidIgnorePath(
                "ignore_path cannot target root '$'".into(),
            ));
        } else if let Some(rest) = path.strip_prefix("$.") {
            if rest.is_empty() {
                return Err(ChangeWatchError::InvalidIgnorePath(
                    "trailing dot after '$'".into(),
                ));
            }
            rest
        } else if let Some(rest) = path.strip_prefix('$') {
            if !rest.starts_with('[') {
                return Err(ChangeWatchError::InvalidIgnorePath(
                    "root '$' must be followed by '.' or '['".into(),
                ));
            }
            rest
        } else {
            path
        };

        let mut segments = Vec::new();
        let bytes = trimmed.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if segments.len() >= MAX_JSON_PATH_SEGMENTS {
                return Err(ChangeWatchError::InvalidIgnorePath(format!(
                    "path exceeds maximum of {MAX_JSON_PATH_SEGMENTS} segments"
                )));
            }
            if bytes[i] == b'.' {
                return Err(ChangeWatchError::InvalidIgnorePath(
                    "empty path segment".into(),
                ));
            }
            if bytes[i] == b'[' {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b']' {
                    i += 1;
                }
                if i >= bytes.len() || i == start {
                    return Err(ChangeWatchError::InvalidIgnorePath(
                        "unterminated or empty bracket segment".into(),
                    ));
                }
                let inner = &trimmed[start..i];
                if inner == "*" {
                    segments.push(IgnorePathSegment::Wildcard);
                } else {
                    if inner.len() > 1 && inner.starts_with('0') {
                        return Err(ChangeWatchError::InvalidIgnorePath(
                            "leading zeros are not allowed in array index".into(),
                        ));
                    }
                    let idx: usize = inner.parse().map_err(|_| {
                        ChangeWatchError::InvalidIgnorePath(
                            "bracket segment must be '*' or non-negative integer".into(),
                        )
                    })?;
                    segments.push(IgnorePathSegment::Index(idx));
                }
                i += 1; // skip ']'
                if i < bytes.len() {
                    if bytes[i] == b'.' {
                        i += 1;
                        if i == bytes.len() {
                            return Err(ChangeWatchError::InvalidIgnorePath(
                                "trailing dot in path".into(),
                            ));
                        }
                    } else if bytes[i] != b'[' {
                        return Err(ChangeWatchError::InvalidIgnorePath(
                            "bracket segment must be followed by '.' or '['".into(),
                        ));
                    }
                }
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
                    i += 1;
                }
                let field = &trimmed[start..i];
                if field.is_empty() {
                    return Err(ChangeWatchError::InvalidIgnorePath(
                        "empty field segment".into(),
                    ));
                }
                segments.push(IgnorePathSegment::Field(field.to_owned()));
                if i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    if i == bytes.len() {
                        return Err(ChangeWatchError::InvalidIgnorePath(
                            "trailing dot in path".into(),
                        ));
                    }
                }
            }
        }
        if segments.is_empty() {
            return Err(ChangeWatchError::InvalidIgnorePath("empty path".into()));
        }
        Ok(Self { segments })
    }

    pub fn segments(&self) -> &[IgnorePathSegment] {
        &self.segments
    }
}

/// Validated typed diff configuration parsed from `(diff_mode, diff_config, query_template_json)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchDiffConfig {
    WholeSnapshotHash {
        ignore_paths: Vec<IgnorePath>,
        cursor_path: Option<String>,
    },
    ItemCollection(ItemCollectionConfig),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCollectionConfig {
    pub items_path: String,
    pub item_id_path: String,
    pub fingerprint_paths: Vec<String>,
    pub emit_mode: ChangeEmitMode,
    pub track_removals: bool,
    pub cursor_path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawWholeSnapshotConfig {
    #[serde(default)]
    ignore_paths: Vec<String>,
    #[serde(default)]
    cursor_path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawItemCollectionConfig {
    #[serde(default = "default_items_path")]
    items_path: String,
    #[serde(default = "default_item_id_path")]
    item_id_path: String,
    #[serde(default)]
    fingerprint_paths: Vec<String>,
    #[serde(default)]
    emit_mode: ChangeEmitMode,
    #[serde(default)]
    track_removals: bool,
    #[serde(default)]
    cursor_path: Option<String>,
}

fn default_items_path() -> String {
    "$".to_owned()
}

fn default_item_id_path() -> String {
    "$.id".to_owned()
}

/// Parse and validate `diff_config` for `diff_mode` while enforcing cursor/removal compatibility.
pub fn parse_watch_diff_config(
    diff_mode: ChangeWatchDiffModeKind,
    diff_config: &Value,
    query_template: &Value,
) -> Result<WatchDiffConfig, ChangeWatchError> {
    if !diff_config.is_object() {
        return Err(ChangeWatchError::InvalidDiffConfig(
            "diff_config must be a JSON object".into(),
        ));
    }
    match diff_mode {
        ChangeWatchDiffModeKind::WholeSnapshotHash => {
            let raw: RawWholeSnapshotConfig = serde_json::from_value(diff_config.clone())
                .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?;
            if raw.ignore_paths.len() > MAX_WATCHER_IGNORE_PATHS {
                return Err(ChangeWatchError::InvalidDiffConfig(format!(
                    "ignore_paths exceeds maximum of {MAX_WATCHER_IGNORE_PATHS}"
                )));
            }
            let ignore_paths = raw
                .ignore_paths
                .iter()
                .map(|p| IgnorePath::parse(p))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(ref cursor_path) = raw.cursor_path {
                validate_plain_path(cursor_path)?;
            }
            Ok(WatchDiffConfig::WholeSnapshotHash {
                ignore_paths,
                cursor_path: raw.cursor_path,
            })
        }
        ChangeWatchDiffModeKind::ItemCollection => {
            let raw: RawItemCollectionConfig = serde_json::from_value(diff_config.clone())
                .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?;
            validate_plain_path(&raw.items_path)?;
            validate_plain_path(&raw.item_id_path)?;
            if raw.fingerprint_paths.len() > MAX_WATCHER_FINGERPRINT_PATHS {
                return Err(ChangeWatchError::InvalidDiffConfig(format!(
                    "fingerprint_paths exceeds maximum of {MAX_WATCHER_FINGERPRINT_PATHS}"
                )));
            }
            for fp in &raw.fingerprint_paths {
                validate_plain_path(fp)?;
            }
            if let Some(ref cursor_path) = raw.cursor_path {
                validate_plain_path(cursor_path)?;
            }
            if raw.track_removals
                && (raw.cursor_path.is_some() || template_uses_cursor(query_template))
            {
                return Err(ChangeWatchError::InvalidDiffConfig(
                    "track_removals cannot be enabled together with cursor pagination".into(),
                ));
            }
            Ok(WatchDiffConfig::ItemCollection(ItemCollectionConfig {
                items_path: raw.items_path,
                item_id_path: raw.item_id_path,
                fingerprint_paths: raw.fingerprint_paths,
                emit_mode: raw.emit_mode,
                track_removals: raw.track_removals,
                cursor_path: raw.cursor_path,
            }))
        }
    }
}

fn validate_plain_path(path: &str) -> Result<(), ChangeWatchError> {
    super::webhook_filter::extract_json_path(&Value::Null, path)
        .map(|_| ())
        .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))
}

fn template_uses_cursor(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("{{cursor}}"),
        Value::Array(items) => items.iter().any(template_uses_cursor),
        Value::Object(map) => map.values().any(template_uses_cursor),
        _ => false,
    }
}

/// Deterministic context for resolving rolling date and cursor placeholders in `query_template_json`.
#[derive(Debug, Clone)]
pub struct WatchTemplateContext<'a> {
    pub now_utc: DateTime<Utc>,
    pub timezone: ScheduleTimezone,
    /// Fetch start of the last poll whose changes were all recorded, which
    /// `{{last_checked_iso}}` renders (finding 03 #5).
    pub source_watermark: Option<DateTime<Utc>>,
    pub cursor: Option<&'a str>,
}

/// Deterministically resolve safe rolling date/cursor expressions (`{{today}}`, `{{today+Nd}}`,
/// `{{today-Nd}}`, `{{now_iso}}`, `{{last_checked_iso}}`, `{{cursor}}`) in `query_template_json`.
///
/// Rejects unknown or unclosed `{{...}}` placeholders (zero arbitrary code execution) and enforces
/// depth (`<= 8`) and serialized size (`<= 16 KiB`).
pub fn resolve_query_template(
    template: &Value,
    ctx: &WatchTemplateContext<'_>,
) -> Result<Value, ChangeWatchError> {
    resolve_template(template, ctx, false)
}

/// A watcher's query template resolved for both kinds of consumer (finding 03 #13).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedWatchQuery {
    /// Structured arguments, placeholders substituted as values: spec operations (whose request
    /// compiler encodes them), MCP tools and integrations.
    pub values: Value,
    /// A raw HTTP request (`{method, path, ...}`): every placeholder in the top-level `path`
    /// string is percent-encoded as a URL component, so a timestamp's `+` or a cursor's `/`,
    /// `+` and `=` reach the upstream intact. A `path` that is exactly `{{cursor}}` (a next-page
    /// path) is left as written.
    pub raw_request: Value,
}

pub fn resolve_watch_query(
    template: &Value,
    ctx: &WatchTemplateContext<'_>,
) -> Result<ResolvedWatchQuery, ChangeWatchError> {
    Ok(ResolvedWatchQuery {
        values: resolve_template(template, ctx, false)?,
        raw_request: resolve_template(template, ctx, true)?,
    })
}

fn resolve_template(
    template: &Value,
    ctx: &WatchTemplateContext<'_>,
    raw_request: bool,
) -> Result<Value, ChangeWatchError> {
    let Some(object) = template.as_object() else {
        return Err(ChangeWatchError::InvalidTemplate(
            "query_template_json must be a JSON object".into(),
        ));
    };
    let mut resolved = resolve_value(template, ctx, 0)?;
    if raw_request
        && let Some(Value::String(path)) = object.get("path")
        && !is_whole_cursor(path)
    {
        resolved["path"] = Value::String(resolve_template_string(path, ctx, true)?);
    }
    let encoded_len = serde_json::to_vec(&resolved)
        .map_err(|_| ChangeWatchError::InvalidTemplate("failed to serialize template".into()))?
        .len();
    if encoded_len > MAX_WATCHER_TEMPLATE_BYTES {
        return Err(ChangeWatchError::TemplateTooLarge);
    }
    Ok(resolved)
}

fn is_whole_cursor(path: &str) -> bool {
    path.strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .is_some_and(|expr| expr.trim() == "cursor")
}

/// RFC 3986 component encoding: unreserved characters stay, every other byte is `%XX`.
fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn resolve_value(
    value: &Value,
    ctx: &WatchTemplateContext<'_>,
    depth: usize,
) -> Result<Value, ChangeWatchError> {
    if depth > MAX_WATCHER_TEMPLATE_DEPTH {
        return Err(ChangeWatchError::InvalidTemplate(format!(
            "template exceeds maximum nesting depth of {MAX_WATCHER_TEMPLATE_DEPTH}"
        )));
    }
    match value {
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), resolve_value(v, ctx, depth + 1)?);
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(resolve_value(item, ctx, depth + 1)?);
            }
            Ok(Value::Array(out))
        }
        Value::String(text) => Ok(Value::String(resolve_template_string(text, ctx, false)?)),
        other => Ok(other.clone()),
    }
}

fn resolve_template_string(
    input: &str,
    ctx: &WatchTemplateContext<'_>,
    encode: bool,
) -> Result<String, ChangeWatchError> {
    if !input.contains("{{") && !input.contains("}}") {
        return Ok(input.to_owned());
    }
    let mut out = String::with_capacity(input.len() + 32);
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        let prefix = &rest[..start];
        if prefix.contains("}}") {
            return Err(ChangeWatchError::InvalidTemplate(
                "unexpected closing '}}' without opening '{{'".into(),
            ));
        }
        out.push_str(prefix);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find("}}") else {
            return Err(ChangeWatchError::InvalidTemplate(
                "unclosed '{{' placeholder".into(),
            ));
        };
        let expr = after_open[..end].trim();
        if expr.contains("{{") {
            return Err(ChangeWatchError::InvalidTemplate(
                "nested '{{' placeholder is not permitted".into(),
            ));
        }
        let value = eval_placeholder(expr, ctx)?;
        out.push_str(&if encode {
            encode_component(&value)
        } else {
            value
        });
        rest = &after_open[end + 2..];
    }
    if rest.contains("}}") {
        return Err(ChangeWatchError::InvalidTemplate(
            "unexpected closing '}}' without opening '{{'".into(),
        ));
    }
    out.push_str(rest);
    Ok(out)
}

fn eval_placeholder(
    expr: &str,
    ctx: &WatchTemplateContext<'_>,
) -> Result<String, ChangeWatchError> {
    let tz = ctx.timezone.tz();
    let local_now = ctx.now_utc.with_timezone(&tz);
    let today = local_now.date_naive();

    if expr == "today" {
        return Ok(today.format("%Y-%m-%d").to_string());
    }
    if let Some(offset_str) = expr.strip_prefix("today+") {
        let days = parse_day_offset(offset_str)?;
        let target = today
            .checked_add_days(Days::new(days))
            .ok_or_else(|| ChangeWatchError::InvalidTemplate("date offset overflow".into()))?;
        return Ok(target.format("%Y-%m-%d").to_string());
    }
    if let Some(offset_str) = expr.strip_prefix("today-") {
        let days = parse_day_offset(offset_str)?;
        let target = today
            .checked_sub_days(Days::new(days))
            .ok_or_else(|| ChangeWatchError::InvalidTemplate("date offset underflow".into()))?;
        return Ok(target.format("%Y-%m-%d").to_string());
    }
    // Second-precision UTC ending in `Z`: no `+00:00` for form decoding to turn into a space
    // (finding 03 #13).
    if expr == "now_iso" {
        return Ok(ctx.now_utc.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    }
    if expr == "last_checked_iso" {
        let dt = ctx.source_watermark.unwrap_or(ctx.now_utc);
        return Ok(dt.format("%Y-%m-%dT%H:%M:%SZ").to_string());
    }
    if expr == "cursor" {
        return Ok(ctx.cursor.unwrap_or_default().to_owned());
    }
    Err(ChangeWatchError::InvalidTemplate(format!(
        "unsupported template expression '{{{{{expr}}}}}'"
    )))
}

fn parse_day_offset(raw: &str) -> Result<u64, ChangeWatchError> {
    let Some(digits) = raw.strip_suffix('d') else {
        return Err(ChangeWatchError::InvalidTemplate(format!(
            "expected day offset ending in 'd', got '{raw}'"
        )));
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ChangeWatchError::InvalidTemplate(format!(
            "invalid day offset '{raw}'"
        )));
    }
    let days: u64 = digits
        .parse()
        .map_err(|_| ChangeWatchError::InvalidTemplate(format!("day offset overflow '{raw}'")))?;
    if days == 0 || days > MAX_DATE_OFFSET_DAYS {
        return Err(ChangeWatchError::InvalidTemplate(format!(
            "day offset must be between 1 and {MAX_DATE_OFFSET_DAYS}"
        )));
    }
    Ok(days)
}

/// Deterministic per-company jitter in seconds (`0..min(interval/10, 60)`) so watchers never
/// stampede on minute boundaries.
pub fn watcher_jitter_seconds(
    company_id: uuid::Uuid,
    watcher_id: uuid::Uuid,
    poll_id: uuid::Uuid,
    check_interval_seconds: i32,
) -> i64 {
    let cap = i64::from((check_interval_seconds / 10).clamp(1, 60));
    let mut acc: u64 = 0xcbf2_9ce4_8422_2325;
    for bytes in [
        company_id.as_bytes(),
        watcher_id.as_bytes(),
        poll_id.as_bytes(),
    ] {
        for &b in bytes {
            acc ^= u64::from(b);
            acc = acc.wrapping_mul(0x0100_0000_01b3);
        }
    }
    i64::try_from(acc % (cap as u64)).unwrap_or(0)
}

#[cfg(test)]
#[path = "change_watch_template_tests.rs"]
mod template_tests;
