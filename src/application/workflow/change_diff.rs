//! Pure deterministic `DiffEngine` for diff-gated Change-Watchers
//! (plan/.archive/07-external-event-triggers 03A, `ET-P03-D2`).
//!
//! Performs canonical key-sorted JSON hashing with wildcard `ignore_paths`, bounded `ItemCollection`
//! diffing (capped at 500 items/poll), `seen|reported|skipped` memory evaluation, baseline seed mode,
//! optional bounded `cursor_path` extraction, and size-capped workflow diff input construction.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::domain::workflow::change_watch::{
    ChangeWatchError, IgnorePath, IgnorePathSegment, ItemCollectionConfig,
    MAX_WATCHER_CURSOR_BYTES, MAX_WATCHER_DIFF_PAYLOAD_BYTES, MAX_WATCHER_ITEM_KEY_BYTES,
    MAX_WATCHER_ITEMS_PER_POLL, WatchSeenItemStatus,
};
use crate::domain::workflow::webhook_filter::extract_json_path;

/// One persisted row loaded from `watch_seen_items`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenItemRecord {
    pub item_key: String,
    pub content_digest: [u8; 32],
    pub status: WatchSeenItemStatus,
    pub recheck_pending: bool,
}

/// One `watch_seen_items` upsert produced by a poll diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenItemUpsert {
    pub item_key: String,
    pub content_digest: [u8; 32],
    pub status: WatchSeenItemStatus,
}

/// One extracted item from an `ItemCollection` payload prior to diffing.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedWatchItem {
    pub item_key: String,
    pub content_digest: [u8; 32],
    pub payload: Value,
}

/// One changed item classified by `DiffEngine`.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffItemChange {
    pub item_key: String,
    pub content_digest: [u8; 32],
    pub payload: Value,
}

/// Typed per-item change fed to [`build_per_item_input`], enforcing by construction that
/// `added`/`updated` items carry a `content_digest` while `removed` items omit it.
#[derive(Debug, Clone, Copy)]
pub enum PerItemChange<'a> {
    Added(&'a DiffItemChange),
    Updated(&'a DiffItemChange),
    Removed(&'a str),
}

/// Result of diffing a `WholeSnapshotHash` watcher response.
#[derive(Debug, Clone, PartialEq)]
pub enum SnapshotDiffOutcome {
    BaselineSeeded {
        digest: [u8; 32],
        next_cursor: Option<String>,
    },
    NoChange {
        digest: [u8; 32],
        next_cursor: Option<String>,
    },
    Heartbeat {
        digest: [u8; 32],
        next_cursor: Option<String>,
    },
    Changed {
        digest: [u8; 32],
        previous_digest: Option<[u8; 32]>,
        next_cursor: Option<String>,
    },
}

/// Result of diffing an `ItemCollection` watcher response.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemCollectionDiffOutcome {
    BaselineSeeded {
        items_fetched: usize,
        upsert_items: Vec<SeenItemUpsert>,
        next_cursor: Option<String>,
    },
    NoChange {
        items_fetched: usize,
        touch_keys: Vec<String>,
        remove_keys: Vec<String>,
        next_cursor: Option<String>,
    },
    Heartbeat {
        items_fetched: usize,
        touch_keys: Vec<String>,
        remove_keys: Vec<String>,
        next_cursor: Option<String>,
    },
    Changed {
        items_fetched: usize,
        added: Vec<DiffItemChange>,
        updated: Vec<DiffItemChange>,
        removed: Vec<String>,
        /// Unchanged item keys whose `last_seen_at` timestamp should be touched without
        /// overwriting concurrent `status`, `skipped_by_run_id`, or `recheck_pending` writes.
        touch_keys: Vec<String>,
        /// Emitted removed keys + absent skipped keys to delete from `watch_seen_items` on commit.
        remove_keys: Vec<String>,
        next_cursor: Option<String>,
    },
}

/// Recursively strip every configured wildcard `ignore_paths` from a clone of `value`, canonicalize
/// all object keys in lexicographical order, and compute SHA-256.
pub fn canonical_json_digest(value: &Value, ignore_paths: &[IgnorePath]) -> [u8; 32] {
    let mut cleaned = value.clone();
    for path in ignore_paths {
        strip_ignore_path(&mut cleaned, path.segments());
    }
    let canonical = canonicalize_value(&cleaned);
    let bytes = serde_json::to_vec(&canonical).expect("canonical JSON serialization is infallible");
    Sha256::digest(&bytes).into()
}

fn strip_ignore_path(current: &mut Value, segments: &[IgnorePathSegment]) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    match (current, first) {
        (Value::Object(map), IgnorePathSegment::Field(name)) => {
            if rest.is_empty() {
                map.remove(name);
            } else if let Some(child) = map.get_mut(name) {
                strip_ignore_path(child, rest);
            }
        }
        (Value::Array(items), IgnorePathSegment::Index(idx)) => {
            if rest.is_empty() {
                if *idx < items.len() {
                    items[*idx] = Value::Null;
                }
            } else if let Some(child) = items.get_mut(*idx) {
                strip_ignore_path(child, rest);
            }
        }
        (Value::Array(items), IgnorePathSegment::Wildcard) => {
            if rest.is_empty() {
                items.clear();
            } else {
                for child in items.iter_mut() {
                    strip_ignore_path(child, rest);
                }
            }
        }
        _ => {}
    }
}

fn canonicalize_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<&String, Value> = map
                .iter()
                .map(|(k, v)| (k, canonicalize_value(v)))
                .collect();
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.clone(), v);
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        other => other.clone(),
    }
}

/// Extract an optional bounded cursor value from `payload` at `cursor_path`.
pub fn extract_cursor(
    payload: &Value,
    cursor_path: Option<&str>,
) -> Result<Option<String>, ChangeWatchError> {
    let Some(path) = cursor_path else {
        return Ok(None);
    };
    let extracted = extract_json_path(payload, path)
        .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?;
    let Some(value) = extracted else {
        return Ok(None);
    };
    let cursor = match value {
        Value::Null => return Ok(None),
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Array(_) | Value::Object(_) => return Err(ChangeWatchError::InvalidCursor),
    };
    if cursor.is_empty() {
        return Ok(None);
    }
    if cursor.len() > MAX_WATCHER_CURSOR_BYTES || cursor.chars().any(char::is_control) {
        return Err(ChangeWatchError::InvalidCursor);
    }
    Ok(Some(cursor))
}

/// Extract and validate all items from an `ItemCollection` response, failing closed on `>500` items,
/// missing/invalid `item_key`, or duplicate `item_key` within the same page.
pub fn extract_collection_items(
    payload: &Value,
    cfg: &ItemCollectionConfig,
) -> Result<Vec<ExtractedWatchItem>, ChangeWatchError> {
    let arr_val = extract_json_path(payload, &cfg.items_path)
        .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?;
    let Some(Value::Array(raw_items)) = arr_val else {
        return Err(ChangeWatchError::MissingItemsArray);
    };
    if raw_items.len() > MAX_WATCHER_ITEMS_PER_POLL {
        return Err(ChangeWatchError::TooManyItems {
            actual: raw_items.len(),
        });
    }

    let mut seen_in_page = HashSet::with_capacity(raw_items.len());
    let mut extracted = Vec::with_capacity(raw_items.len());
    for (index, item) in raw_items.iter().enumerate() {
        let key_val = extract_json_path(item, &cfg.item_id_path)
            .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?;
        let item_key = match key_val {
            Some(Value::String(s)) => s.trim().to_owned(),
            Some(Value::Number(n)) => n.to_string(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => return Err(ChangeWatchError::InvalidItemKey { index }),
        };
        if item_key.is_empty()
            || item_key.len() > MAX_WATCHER_ITEM_KEY_BYTES
            || item_key.chars().any(char::is_control)
        {
            return Err(ChangeWatchError::InvalidItemKey { index });
        }
        if !seen_in_page.insert(item_key.clone()) {
            return Err(ChangeWatchError::DuplicateItemKey(item_key));
        }

        let digest_input = if cfg.fingerprint_paths.is_empty() {
            item.clone()
        } else {
            let mut projection = Map::with_capacity(cfg.fingerprint_paths.len());
            for fp in &cfg.fingerprint_paths {
                let val = extract_json_path(item, fp)
                    .map_err(|err| ChangeWatchError::InvalidDiffConfig(err.to_string()))?
                    .cloned()
                    .unwrap_or(Value::Null);
                projection.insert(fp.clone(), val);
            }
            Value::Object(projection)
        };
        let content_digest = canonical_json_digest(&digest_input, &[]);
        extracted.push(ExtractedWatchItem {
            item_key,
            content_digest,
            payload: item.clone(),
        });
    }
    Ok(extracted)
}

/// Evaluate `WholeSnapshotHash` diff semantics.
pub fn diff_whole_snapshot(
    payload: &Value,
    ignore_paths: &[IgnorePath],
    cursor_path: Option<&str>,
    previous_digest: Option<[u8; 32]>,
    baseline_seeded: bool,
    seed_without_firing: bool,
    emit_on_no_change: bool,
) -> Result<SnapshotDiffOutcome, ChangeWatchError> {
    let digest = canonical_json_digest(payload, ignore_paths);
    let next_cursor = extract_cursor(payload, cursor_path)?;

    if !baseline_seeded && seed_without_firing {
        return Ok(SnapshotDiffOutcome::BaselineSeeded {
            digest,
            next_cursor,
        });
    }
    if previous_digest == Some(digest) {
        if emit_on_no_change {
            return Ok(SnapshotDiffOutcome::Heartbeat {
                digest,
                next_cursor,
            });
        }
        return Ok(SnapshotDiffOutcome::NoChange {
            digest,
            next_cursor,
        });
    }
    Ok(SnapshotDiffOutcome::Changed {
        digest,
        previous_digest,
        next_cursor,
    })
}

/// Evaluate `ItemCollection` diff semantics against loaded `watch_seen_items`.
pub fn diff_item_collection(
    items: Vec<ExtractedWatchItem>,
    cfg: &ItemCollectionConfig,
    existing: &HashMap<String, SeenItemRecord>,
    next_cursor: Option<String>,
    baseline_seeded: bool,
    seed_without_firing: bool,
    emit_on_no_change: bool,
) -> ItemCollectionDiffOutcome {
    let items_fetched = items.len();
    if !baseline_seeded && seed_without_firing {
        let upsert_items = items
            .into_iter()
            .map(|item| SeenItemUpsert {
                item_key: item.item_key,
                content_digest: item.content_digest,
                status: WatchSeenItemStatus::Seen,
            })
            .collect();
        return ItemCollectionDiffOutcome::BaselineSeeded {
            items_fetched,
            upsert_items,
            next_cursor,
        };
    }

    let mut current_keys = HashSet::with_capacity(items_fetched);
    let mut added = Vec::new();
    let mut updated = Vec::new();
    let mut touch_keys = Vec::new();

    for item in items {
        current_keys.insert(item.item_key.clone());
        match existing.get(&item.item_key) {
            None => added.push(DiffItemChange {
                item_key: item.item_key,
                content_digest: item.content_digest,
                payload: item.payload,
            }),
            Some(prev) if prev.content_digest != item.content_digest || prev.recheck_pending => {
                // Content meaningfully changed, or operator reset a previously skipped item -> report!
                updated.push(DiffItemChange {
                    item_key: item.item_key,
                    content_digest: item.content_digest,
                    payload: item.payload,
                });
            }
            Some(_) => {
                // Unchanged (whether Seen, Reported, or Skipped) — touch `last_seen_at` only.
                touch_keys.push(item.item_key);
            }
        }
    }

    let mut removed = Vec::new();
    let mut remove_keys = Vec::new();
    if cfg.track_removals {
        let mut absent: Vec<&SeenItemRecord> = existing
            .values()
            .filter(|rec| !current_keys.contains(&rec.item_key))
            .collect();
        absent.sort_by(|a, b| a.item_key.cmp(&b.item_key));
        for rec in absent {
            remove_keys.push(rec.item_key.clone());
            if rec.status != WatchSeenItemStatus::Skipped {
                removed.push(rec.item_key.clone());
            }
        }
    }

    if added.is_empty() && updated.is_empty() && removed.is_empty() {
        if emit_on_no_change {
            return ItemCollectionDiffOutcome::Heartbeat {
                items_fetched,
                touch_keys,
                remove_keys,
                next_cursor,
            };
        }
        return ItemCollectionDiffOutcome::NoChange {
            items_fetched,
            touch_keys,
            remove_keys,
            next_cursor,
        };
    }

    ItemCollectionDiffOutcome::Changed {
        items_fetched,
        added,
        updated,
        removed,
        touch_keys,
        remove_keys,
        next_cursor,
    }
}

/// Build bounded (`<= 64 KiB`) structured workflow input for a `WholeSnapshotHash` run.
pub fn build_snapshot_workflow_input(
    watcher_slug: &str,
    poll_id: uuid::Uuid,
    polled_at: DateTime<Utc>,
    digest: [u8; 32],
    changed: bool,
    payload: &Value,
) -> Value {
    let digest_hex = hex_digest(&digest);
    let candidate = json!({
        "watcher_slug": watcher_slug,
        "poll_id": poll_id.to_string(),
        "polled_at": polled_at.to_rfc3339(),
        "changed": changed,
        "snapshot_digest": digest_hex,
        "payload": payload,
        "diff_summary": {
            "added": if changed { 1 } else { 0 },
            "updated": 0,
            "removed": 0,
        }
    });
    if serde_json::to_vec(&candidate)
        .map(|v| v.len() <= MAX_WATCHER_DIFF_PAYLOAD_BYTES)
        .unwrap_or(false)
    {
        return candidate;
    }
    json!({
        "watcher_slug": watcher_slug,
        "poll_id": poll_id.to_string(),
        "polled_at": polled_at.to_rfc3339(),
        "changed": changed,
        "snapshot_digest": digest_hex,
        "payload_truncated": true,
        "diff_summary": {
            "added": if changed { 1 } else { 0 },
            "updated": 0,
            "removed": 0,
        }
    })
}

/// Build bounded (`<= 64 KiB`) structured workflow input for a batched `ItemCollection` run.
pub fn build_batched_collection_input(
    watcher_slug: &str,
    poll_id: uuid::Uuid,
    polled_at: DateTime<Utc>,
    added: &[DiffItemChange],
    updated: &[DiffItemChange],
    removed: &[String],
) -> Value {
    let summary = json!({
        "added": added.len(),
        "updated": updated.len(),
        "removed": removed.len(),
    });
    let full = json!({
        "watcher_slug": watcher_slug,
        "poll_id": poll_id.to_string(),
        "polled_at": polled_at.to_rfc3339(),
        "added": added.iter().map(|i| json!({
            "item_key": i.item_key,
            "content_digest": format_content_digest(&i.content_digest),
            "item": i.payload,
        })).collect::<Vec<_>>(),
        "updated": updated.iter().map(|i| json!({
            "item_key": i.item_key,
            "content_digest": format_content_digest(&i.content_digest),
            "item": i.payload,
        })).collect::<Vec<_>>(),
        "removed": removed,
        "diff_summary": summary,
    });
    if serde_json::to_vec(&full)
        .map(|v| v.len() <= MAX_WATCHER_DIFF_PAYLOAD_BYTES)
        .unwrap_or(false)
    {
        return full;
    }
    // Gracefully degrade to compact keys + summary while staying strictly <= 64 KiB (F4).
    let summary_only = json!({
        "watcher_slug": watcher_slug,
        "poll_id": poll_id.to_string(),
        "polled_at": polled_at.to_rfc3339(),
        "added": [],
        "updated": [],
        "removed": [],
        "items_truncated": true,
        "diff_summary": {
            "added": added.len(),
            "updated": updated.len(),
            "removed": removed.len(),
        },
    });
    let base_len = serde_json::to_vec(&summary_only)
        .map(|v| v.len())
        .unwrap_or(MAX_WATCHER_DIFF_PAYLOAD_BYTES);
    if base_len >= MAX_WATCHER_DIFF_PAYLOAD_BYTES {
        return summary_only;
    }

    let mut budget = MAX_WATCHER_DIFF_PAYLOAD_BYTES.saturating_sub(base_len);
    let mut compact_added = Vec::new();
    for item in added {
        let entry = json!({
            "item_key": item.item_key,
            "content_digest": format_content_digest(&item.content_digest),
        });
        let cost = serde_json::to_vec(&entry)
            .map(|v| v.len() + 1)
            .unwrap_or(usize::MAX);
        if cost > budget {
            break;
        }
        budget -= cost;
        compact_added.push(entry);
    }
    let mut compact_updated = Vec::new();
    for item in updated {
        let entry = json!({
            "item_key": item.item_key,
            "content_digest": format_content_digest(&item.content_digest),
        });
        let cost = serde_json::to_vec(&entry)
            .map(|v| v.len() + 1)
            .unwrap_or(usize::MAX);
        if cost > budget {
            break;
        }
        budget -= cost;
        compact_updated.push(entry);
    }
    let mut compact_removed = Vec::new();
    for key in removed {
        let entry = Value::String(key.clone());
        let cost = serde_json::to_vec(&entry)
            .map(|v| v.len() + 1)
            .unwrap_or(usize::MAX);
        if cost > budget {
            break;
        }
        budget -= cost;
        compact_removed.push(entry);
    }

    let degraded = json!({
        "watcher_slug": watcher_slug,
        "poll_id": poll_id.to_string(),
        "polled_at": polled_at.to_rfc3339(),
        "added": compact_added,
        "updated": compact_updated,
        "removed": compact_removed,
        "items_truncated": true,
        "diff_summary": {
            "added": added.len(),
            "updated": updated.len(),
            "removed": removed.len(),
        },
    });
    if serde_json::to_vec(&degraded)
        .map(|v| v.len() <= MAX_WATCHER_DIFF_PAYLOAD_BYTES)
        .unwrap_or(false)
    {
        degraded
    } else {
        summary_only
    }
}

/// Build bounded (`<= 64 KiB`) workflow input for a single `PerItem` change run.
pub fn build_per_item_input(
    watcher_slug: &str,
    poll_id: uuid::Uuid,
    polled_at: DateTime<Utc>,
    change: PerItemChange<'_>,
) -> Value {
    let (change_kind, item_key, content_digest, item_payload) = match change {
        PerItemChange::Added(item) => (
            "added",
            item.item_key.as_str(),
            Some(format_content_digest(&item.content_digest)),
            Some(&item.payload),
        ),
        PerItemChange::Updated(item) => (
            "updated",
            item.item_key.as_str(),
            Some(format_content_digest(&item.content_digest)),
            Some(&item.payload),
        ),
        PerItemChange::Removed(key) => ("removed", key, None, None),
    };
    let mut full = Map::new();
    full.insert("watcher_slug".into(), json!(watcher_slug));
    full.insert("poll_id".into(), json!(poll_id.to_string()));
    full.insert("polled_at".into(), json!(polled_at.to_rfc3339()));
    full.insert("change_kind".into(), json!(change_kind));
    full.insert("item_key".into(), json!(item_key));
    if let Some(digest) = &content_digest {
        full.insert("content_digest".into(), json!(digest));
    }
    full.insert("item".into(), item_payload.cloned().unwrap_or(Value::Null));
    full.insert(
        "diff_summary".into(),
        json!({
            "added": if change_kind == "added" { 1 } else { 0 },
            "updated": if change_kind == "updated" { 1 } else { 0 },
            "removed": if change_kind == "removed" { 1 } else { 0 },
        }),
    );
    let full = Value::Object(full);
    if serde_json::to_vec(&full)
        .map(|v| v.len() <= MAX_WATCHER_DIFF_PAYLOAD_BYTES)
        .unwrap_or(false)
    {
        return full;
    }
    let mut truncated = Map::new();
    truncated.insert("watcher_slug".into(), json!(watcher_slug));
    truncated.insert("poll_id".into(), json!(poll_id.to_string()));
    truncated.insert("polled_at".into(), json!(polled_at.to_rfc3339()));
    truncated.insert("change_kind".into(), json!(change_kind));
    truncated.insert("item_key".into(), json!(item_key));
    if let Some(digest) = content_digest {
        truncated.insert("content_digest".into(), json!(digest));
    }
    truncated.insert("item_truncated".into(), json!(true));
    truncated.insert(
        "diff_summary".into(),
        json!({
            "added": if change_kind == "added" { 1 } else { 0 },
            "updated": if change_kind == "updated" { 1 } else { 0 },
            "removed": if change_kind == "removed" { 1 } else { 0 },
        }),
    );
    Value::Object(truncated)
}

/// Format a 32-byte item content digest for workflow inputs and `watch.skip_item`.
pub fn format_content_digest(bytes: &[u8; 32]) -> String {
    format!("sha256:{}", hex_digest(bytes))
}

/// Parse a `"sha256:<64 lowercase hex>"` content digest string back into 32 bytes.
pub fn parse_content_digest(raw: &str) -> Option<[u8; 32]> {
    let hex = raw.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let (pairs, remainder) = hex.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(pairs) {
        let hi = decode_lower_hex_nibble(pair[0])?;
        let lo = decode_lower_hex_nibble(pair[1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn decode_lower_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_digest(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::schedule::ScheduleTimezone;
    use crate::domain::workflow::ChangeWatchDiffModeKind;
    use crate::domain::workflow::change_watch::{
        ChangeEmitMode, WatchTemplateContext, parse_watch_diff_config, resolve_query_template,
    };
    use chrono::TimeZone;
    use std::str::FromStr;

    #[test]
    fn change_diff_engine_canonical_json_hashing_with_wildcard_ignore_paths() {
        let a = json!({
            "b": 2,
            "a": 1,
            "generated_at": "2026-12-07T00:00:00Z",
            "items": [
                {"id": "1", "ts": 100, "title": "Alpha"},
                {"id": "2", "ts": 200, "title": "Beta"}
            ]
        });
        let b = json!({
            "items": [
                {"title": "Alpha", "id": "1", "ts": 999},
                {"title": "Beta", "id": "2", "ts": 888}
            ],
            "generated_at": "2026-12-08T12:34:56Z",
            "a": 1,
            "b": 2
        });
        let ignores = vec![
            IgnorePath::parse("$.generated_at").unwrap(),
            IgnorePath::parse("$.items[*].ts").unwrap(),
        ];
        assert_eq!(
            canonical_json_digest(&a, &ignores),
            canonical_json_digest(&b, &ignores)
        );

        let c = json!({
            "a": 1,
            "b": 3,
            "generated_at": "2026-12-08T12:34:56Z",
            "items": [
                {"id": "1", "ts": 999, "title": "Alpha"},
                {"id": "2", "ts": 888, "title": "Beta"}
            ]
        });
        assert_ne!(
            canonical_json_digest(&a, &ignores),
            canonical_json_digest(&c, &ignores)
        );
    }

    #[test]
    fn change_diff_engine_rolling_date_templates_across_dst_and_rejection() {
        // America/New_York springs forward on 2026-03-08 (02:00 -> 03:00, 23h day)
        // and falls back on 2026-11-01 (02:00 -> 01:00, 25h day).
        let ny = ScheduleTimezone::from_str("America/New_York").unwrap();
        let spring_eve = Utc.with_ymd_and_hms(2026, 3, 8, 4, 30, 0).unwrap(); // 2026-03-07 23:30 EST!
        let last = Utc.with_ymd_and_hms(2026, 3, 7, 15, 0, 0).unwrap();
        let template = json!({
            "since": "{{today-7d}}",
            "from": "{{today}}",
            "until": "{{today+2d}}",
            "updated_after": "{{last_checked_iso}}",
            "cursor": "{{cursor}}",
            "path": "/events?from={{today}}&to={{today+2d}}"
        });
        let resolved = resolve_query_template(
            &template,
            &WatchTemplateContext {
                now_utc: spring_eve,
                timezone: ny,
                source_watermark: Some(last),
                cursor: Some("cur_42"),
            },
        )
        .expect("spring-forward DST template resolves");
        assert_eq!(resolved["from"], "2026-03-07");
        assert_eq!(resolved["until"], "2026-03-09");
        assert_eq!(resolved["since"], "2026-02-28");
        assert_eq!(resolved["cursor"], "cur_42");
        assert_eq!(resolved["path"], "/events?from=2026-03-07&to=2026-03-09");
        // Finding 03 #13: timestamps are second-precision UTC with `Z`, whatever the timezone.
        assert_eq!(resolved["updated_after"], "2026-03-07T15:00:00Z");

        // Fall-back day: 2026-11-01 05:30 UTC is 2026-11-01 01:30 EDT -> today+1d = 2026-11-02.
        let fall_back = Utc.with_ymd_and_hms(2026, 11, 1, 5, 30, 0).unwrap();
        let fb = resolve_query_template(
            &json!({"d": "{{today}}", "next": "{{today+1d}}"}),
            &WatchTemplateContext {
                now_utc: fall_back,
                timezone: ny,
                source_watermark: None,
                cursor: None,
            },
        )
        .unwrap();
        assert_eq!(fb["d"], "2026-11-01");
        assert_eq!(fb["next"], "2026-11-02");

        // Unknown / unclosed / code-injection placeholders are rejected deterministically.
        for bad in [
            json!({"x": "{{eval(1+1)}}"}),
            json!({"x": "{{today+0d}}"}),
            json!({"x": "{{today+99999d}}"}),
            json!({"x": "{{unclosed"}),
            json!({"x": "trailing}}"}),
        ] {
            assert!(
                resolve_query_template(
                    &bad,
                    &WatchTemplateContext {
                        now_utc: spring_eve,
                        timezone: ny,
                        source_watermark: None,
                        cursor: None,
                    },
                )
                .is_err(),
                "expected template error for {bad}"
            );
        }
    }

    #[test]
    fn change_diff_engine_item_collection_baseline_added_updated_skipped_removed_and_bounds() {
        let cfg = ItemCollectionConfig {
            items_path: "$.issues".into(),
            item_id_path: "$.id".into(),
            fingerprint_paths: vec!["$.title".into(), "$.status".into()],
            emit_mode: ChangeEmitMode::Batched,
            track_removals: true,
            cursor_path: None,
        };

        // 1. Baseline seed emits 0 workflow runs & records items as `seen`.
        let page1 = json!({
            "issues": [
                {"id": "ISS-1", "title": "First", "status": "open", "noise": 1},
                {"id": "ISS-2", "title": "Second", "status": "open", "noise": 2}
            ]
        });
        let extracted1 = extract_collection_items(&page1, &cfg).unwrap();
        let seeded =
            diff_item_collection(extracted1, &cfg, &HashMap::new(), None, false, true, false);
        let existing: HashMap<String, SeenItemRecord> = match seeded {
            ItemCollectionDiffOutcome::BaselineSeeded { upsert_items, .. } => upsert_items
                .into_iter()
                .map(|u| {
                    assert_eq!(u.status, WatchSeenItemStatus::Seen);
                    (
                        u.item_key.clone(),
                        SeenItemRecord {
                            item_key: u.item_key,
                            content_digest: u.content_digest,
                            status: u.status,
                            recheck_pending: false,
                        },
                    )
                })
                .collect(),
            other => panic!("expected BaselineSeeded, got {other:?}"),
        };

        // 2. Unchanged poll (only ignored `noise` changed) -> NoChange.
        let mut existing_with_skip = existing.clone();
        existing_with_skip.get_mut("ISS-1").unwrap().status = WatchSeenItemStatus::Skipped;
        let page2 = json!({
            "issues": [
                {"id": "ISS-1", "title": "First", "status": "open", "noise": 999},
                {"id": "ISS-2", "title": "Second", "status": "open", "noise": 888}
            ]
        });
        let no_change = diff_item_collection(
            extract_collection_items(&page2, &cfg).unwrap(),
            &cfg,
            &existing_with_skip,
            None,
            true,
            true,
            false,
        );
        assert!(matches!(
            no_change,
            ItemCollectionDiffOutcome::NoChange { .. }
        ));

        // 3. ISS-1 (Skipped) changes title -> Updated; ISS-2 removed -> Removed; ISS-3 added -> Added.
        let page3 = json!({
            "issues": [
                {"id": "ISS-1", "title": "First REVISED", "status": "open"},
                {"id": "ISS-3", "title": "Third", "status": "open"}
            ]
        });
        let changed = diff_item_collection(
            extract_collection_items(&page3, &cfg).unwrap(),
            &cfg,
            &existing_with_skip,
            None,
            true,
            true,
            false,
        );
        match changed {
            ItemCollectionDiffOutcome::Changed {
                added,
                updated,
                removed,
                remove_keys,
                ..
            } => {
                assert_eq!(added.len(), 1);
                assert_eq!(added[0].item_key, "ISS-3");
                assert_eq!(updated.len(), 1);
                assert_eq!(updated[0].item_key, "ISS-1");
                assert_eq!(removed, vec!["ISS-2"]);
                assert_eq!(remove_keys, vec!["ISS-2"]);
            }
            other => panic!("expected Changed, got {other:?}"),
        }

        // 4. Fail-closed >500 items & duplicate keys & cursor + track_removals conflict.
        let huge_page = json!({
            "issues": (0..=MAX_WATCHER_ITEMS_PER_POLL).map(|i| json!({"id": format!("id-{i}")})).collect::<Vec<_>>()
        });
        assert!(matches!(
            extract_collection_items(&huge_page, &cfg),
            Err(ChangeWatchError::TooManyItems { actual: 501 })
        ));

        let dup_page = json!({"issues": [{"id": "dup-1"}, {"id": "dup-1"}]});
        assert_eq!(
            extract_collection_items(&dup_page, &cfg),
            Err(ChangeWatchError::DuplicateItemKey("dup-1".into()))
        );

        assert!(
            parse_watch_diff_config(
                ChangeWatchDiffModeKind::ItemCollection,
                &json!({"items_path": "$.issues", "item_id_path": "$.id", "track_removals": true, "cursor_path": "$.next_cursor"}),
                &json!({}),
            )
            .is_err()
        );
        assert!(
            parse_watch_diff_config(
                ChangeWatchDiffModeKind::ItemCollection,
                &json!({"items_path": "$.issues", "item_id_path": "$.id", "track_removals": true}),
                &json!({"after": "{{cursor}}"}),
            )
            .is_err()
        );

        // 5. F4: degraded batched payload stays strictly <= MAX_WATCHER_DIFF_PAYLOAD_BYTES (64 KiB)
        //    even with 500 x 200-byte added keys or 5000 x 200-byte removed keys.
        let long_added: Vec<DiffItemChange> = (0..MAX_WATCHER_ITEMS_PER_POLL)
            .map(|i| DiffItemChange {
                item_key: format!("add-{i:04}-{}", "a".repeat(190)),
                content_digest: [0u8; 32],
                payload: json!({"blob": "x".repeat(512)}),
            })
            .collect();
        let degraded_added = build_batched_collection_input(
            "large-added",
            uuid::Uuid::new_v4(),
            Utc::now(),
            &long_added,
            &[],
            &[],
        );
        let degraded_added_bytes = serde_json::to_vec(&degraded_added).unwrap().len();
        assert!(
            degraded_added_bytes <= MAX_WATCHER_DIFF_PAYLOAD_BYTES,
            "degraded added payload must be <= 64 KiB, got {degraded_added_bytes}"
        );
        assert_eq!(degraded_added["items_truncated"], json!(true));
        assert_eq!(
            degraded_added["diff_summary"]["added"],
            json!(MAX_WATCHER_ITEMS_PER_POLL)
        );

        let long_removed: Vec<String> = (0..5_000)
            .map(|i| format!("rem-{i:04}-{}", "r".repeat(190)))
            .collect();
        let degraded_removed = build_batched_collection_input(
            "large-removed",
            uuid::Uuid::new_v4(),
            Utc::now(),
            &[],
            &[],
            &long_removed,
        );
        let degraded_removed_bytes = serde_json::to_vec(&degraded_removed).unwrap().len();
        assert!(
            degraded_removed_bytes <= MAX_WATCHER_DIFF_PAYLOAD_BYTES,
            "degraded removed payload must be <= 64 KiB, got {degraded_removed_bytes}"
        );
        assert_eq!(degraded_removed["items_truncated"], json!(true));
        assert_eq!(degraded_removed["diff_summary"]["removed"], json!(5_000));
    }

    #[test]
    fn change_diff_content_digest_format_parse_inputs_and_recheck_pending() {
        let digest = [0xab_u8; 32];
        let formatted = format_content_digest(&digest);
        assert_eq!(formatted, format!("sha256:{}", "ab".repeat(32)));
        assert_eq!(parse_content_digest(&formatted), Some(digest));
        assert_eq!(parse_content_digest(&"ab".repeat(32)), None);
        assert_eq!(
            parse_content_digest(&format!("sha256:{}", "AB".repeat(32))),
            None
        );
        assert_eq!(parse_content_digest("sha256:1234"), None);

        let poll_id = uuid::Uuid::new_v4();
        let now = Utc::now();
        let item = DiffItemChange {
            item_key: "ISS-7".into(),
            content_digest: digest,
            payload: json!({"id": "ISS-7", "title": "Need triage"}),
        };
        let per_added = build_per_item_input("watch-a", poll_id, now, PerItemChange::Added(&item));
        assert_eq!(per_added["content_digest"], json!(formatted));
        assert_eq!(per_added["change_kind"], json!("added"));

        let huge_item = DiffItemChange {
            item_key: "ISS-HUGE".into(),
            content_digest: digest,
            payload: json!({"blob": "x".repeat(MAX_WATCHER_DIFF_PAYLOAD_BYTES + 1024)}),
        };
        let per_truncated =
            build_per_item_input("watch-a", poll_id, now, PerItemChange::Updated(&huge_item));
        assert_eq!(per_truncated["item_truncated"], json!(true));
        assert_eq!(per_truncated["content_digest"], json!(formatted));

        let per_removed =
            build_per_item_input("watch-a", poll_id, now, PerItemChange::Removed("ISS-7"));
        assert!(per_removed.get("content_digest").is_none());
        assert_eq!(per_removed["change_kind"], json!("removed"));

        let batched = build_batched_collection_input(
            "watch-a",
            poll_id,
            now,
            std::slice::from_ref(&item),
            std::slice::from_ref(&item),
            &["ISS-OLD".into()],
        );
        assert_eq!(batched["added"][0]["content_digest"], json!(formatted));
        assert_eq!(batched["updated"][0]["content_digest"], json!(formatted));
        assert_eq!(batched["removed"], json!(["ISS-OLD"]));

        let batched_trunc = build_batched_collection_input(
            "watch-a",
            poll_id,
            now,
            std::slice::from_ref(&huge_item),
            &[],
            &[],
        );
        assert_eq!(batched_trunc["items_truncated"], json!(true));
        assert_eq!(
            batched_trunc["added"][0]["content_digest"],
            json!(formatted)
        );
        assert!(batched_trunc["added"][0].get("item").is_none());

        // `recheck_pending: true` re-emits an otherwise unchanged item on the next poll.
        let cfg = ItemCollectionConfig {
            items_path: "$.issues".into(),
            item_id_path: "$.id".into(),
            fingerprint_paths: vec!["$.title".into()],
            emit_mode: ChangeEmitMode::PerItem,
            track_removals: false,
            cursor_path: None,
        };
        let page = json!({"issues": [{"id": "ISS-1", "title": "Same"}]});
        let extracted = extract_collection_items(&page, &cfg).unwrap();
        let mut existing = HashMap::new();
        existing.insert(
            "ISS-1".into(),
            SeenItemRecord {
                item_key: "ISS-1".into(),
                content_digest: extracted[0].content_digest,
                status: WatchSeenItemStatus::Seen,
                recheck_pending: true,
            },
        );
        let outcome = diff_item_collection(extracted, &cfg, &existing, None, true, true, false);
        match outcome {
            ItemCollectionDiffOutcome::Changed {
                added,
                updated,
                touch_keys,
                ..
            } => {
                assert!(added.is_empty());
                assert_eq!(updated.len(), 1);
                assert_eq!(updated[0].item_key, "ISS-1");
                assert!(touch_keys.is_empty());
            }
            other => panic!("expected Changed for recheck_pending item, got {other:?}"),
        }
    }
}
