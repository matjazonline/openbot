//! What makes a webhook trigger or change-watcher configuration usable (finding 03 #10).
//!
//! The UI's create path and Blueprint's preview, plan and apply run the same checks over the
//! same effective values (document defaults applied), so neither can store a specification the
//! worker would only refuse later as configuration. What needs the database (the watcher's
//! operation exists, is read-only and is reachable) is checked by the persistence adapter.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::webhook_trigger::MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES;
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::workflow::change_watch::{
    MIN_WATCHER_SEEN_ITEMS, WatchTemplateContext, parse_watch_diff_config, resolve_query_template,
};
use crate::domain::workflow::webhook_filter::{
    WebhookDeliveryMeta, parse_filter_rules, project_webhook_input,
};
use crate::domain::workflow::webhook_signing::GenericVerifierConfig;
use crate::domain::workflow::{ChangeWatchDiffModeKind, WebhookVerifierKind};

/// Default `max_payload_bytes` for newly created webhook triggers (256 KiB).
pub const DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES: u32 = 262_144;
/// Default `max_runs_per_minute` for newly created webhook triggers.
pub const DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE: u32 = 60;
/// Default `max_runs_per_minute` for newly created change-watchers.
pub const DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE: u32 = 30;
/// Default `retention_days` for external triggers.
pub const DEFAULT_TRIGGER_RETENTION_DAYS: u32 = 30;
/// Default bounded cursor/dedup row cap for external triggers.
pub const DEFAULT_TRIGGER_BOUNDED_ROWS: u32 = 10_000;
/// Default `max_runs_per_poll` for newly created change-watchers.
pub const DEFAULT_WATCHER_MAX_RUNS_PER_POLL: u32 = 10;

/// One unusable field of a trigger specification, named as Blueprint documents name it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct TriggerSpecError {
    pub field: &'static str,
    pub message: String,
}

fn refuse(field: &'static str, message: impl Into<String>) -> TriggerSpecError {
    TriggerSpecError {
        field,
        message: message.into(),
    }
}

fn within(
    field: &'static str,
    value: u32,
    range: std::ops::RangeInclusive<u32>,
) -> Result<(), TriggerSpecError> {
    if range.contains(&value) {
        Ok(())
    } else {
        Err(refuse(
            field,
            format!("must be between {} and {}", range.start(), range.end()),
        ))
    }
}

/// A webhook trigger's effective configuration.
#[derive(Debug, Clone, Copy)]
pub struct WebhookSpec<'a> {
    pub verifier_kind: WebhookVerifierKind,
    pub verifier_config: &'a Value,
    pub filter_rules: &'a Value,
    pub input_mapping: &'a Value,
    pub idempotency_key_path: Option<&'a str>,
    pub max_payload_bytes: u32,
    pub max_runs_per_minute: u32,
}

/// Checks a webhook trigger's configuration and returns the verifier configuration to store
/// (a Generic configuration in canonical form).
pub fn validate_webhook_spec(spec: WebhookSpec<'_>) -> Result<Value, TriggerSpecError> {
    within("max_runs_per_minute", spec.max_runs_per_minute, 1..=600)?;
    within(
        "max_payload_bytes",
        spec.max_payload_bytes,
        1_024..=1_048_576,
    )?;
    let verifier_config = match spec.verifier_kind {
        // Finding 03 #4: a Generic trigger is stored only with a configuration its verifier
        // accepts.
        WebhookVerifierKind::GenericHmacSha256 => {
            GenericVerifierConfig::parse(spec.verifier_config)
                .map_err(|err| refuse("verifier_config", err.to_string()))?
                .to_json()
        }
        _ if spec.verifier_config.is_object() => spec.verifier_config.clone(),
        _ => return Err(refuse("verifier_config", "must be a JSON object")),
    };
    parse_filter_rules(spec.filter_rules).map_err(|err| refuse("filter_rules", err.to_string()))?;
    if !spec.input_mapping.is_object() {
        return Err(refuse("input_mapping", "must be a JSON object"));
    }
    // The mapping's paths and depth, against an empty payload and the longest meta a delivery
    // can carry.
    let meta = WebhookDeliveryMeta {
        trigger_slug: "trigger".into(),
        received_at: Utc::now().to_rfc3339(),
        delivery_id: uuid::Uuid::nil().to_string(),
        idempotency_key: "k".repeat(MAX_WEBHOOK_IDEMPOTENCY_KEY_BYTES),
    };
    project_webhook_input(spec.input_mapping, &json!({}), &meta)
        .map_err(|err| refuse("input_mapping", err.to_string()))?;
    if let Some(path) = spec.idempotency_key_path
        && (path.trim().is_empty() || path.len() > 256 || path.chars().any(char::is_control))
    {
        return Err(refuse(
            "idempotency_key_path",
            "must be 1..=256 non-blank bytes without control characters",
        ));
    }
    Ok(verifier_config)
}

/// A change-watcher's effective configuration.
#[derive(Debug, Clone, Copy)]
pub struct WatcherSpec<'a> {
    pub timezone: ScheduleTimezone,
    pub check_interval_seconds: u32,
    pub query_template: &'a Value,
    pub diff_mode: ChangeWatchDiffModeKind,
    pub diff_config: &'a Value,
    pub max_runs_per_poll: u32,
    pub max_runs_per_minute: u32,
    pub retention_days: u32,
    pub max_seen_items: u32,
}

/// Checks a change-watcher's configuration at `now`.
pub fn validate_watcher_spec(
    spec: WatcherSpec<'_>,
    now: DateTime<Utc>,
) -> Result<(), TriggerSpecError> {
    within(
        "check_interval_seconds",
        spec.check_interval_seconds,
        300..=86_400,
    )?;
    within("max_runs_per_poll", spec.max_runs_per_poll, 1..=100)?;
    within("max_runs_per_minute", spec.max_runs_per_minute, 1..=600)?;
    within("retention_days", spec.retention_days, 1..=365)?;
    // Never below one poll's page (finding 03 #8).
    within(
        "max_seen_items",
        spec.max_seen_items,
        MIN_WATCHER_SEEN_ITEMS..=100_000,
    )?;
    if !spec.query_template.is_object() {
        return Err(refuse("query_template", "must be a JSON object"));
    }
    resolve_query_template(
        spec.query_template,
        &WatchTemplateContext {
            now_utc: now,
            timezone: spec.timezone,
            source_watermark: None,
            cursor: None,
        },
    )
    .map_err(|err| refuse("query_template", err.to_string()))?;
    parse_watch_diff_config(spec.diff_mode, spec.diff_config, spec.query_template)
        .map_err(|err| refuse("diff_config", err.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webhook<'a>(
        filter_rules: &'a Value,
        input_mapping: &'a Value,
        verifier_config: &'a Value,
    ) -> WebhookSpec<'a> {
        WebhookSpec {
            verifier_kind: WebhookVerifierKind::GitHubSha256,
            verifier_config,
            filter_rules,
            input_mapping,
            idempotency_key_path: None,
            max_payload_bytes: DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES,
            max_runs_per_minute: DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE,
        }
    }

    #[test]
    fn webhook_defaults_pass_and_each_field_is_named_when_it_fails() {
        let (empty_rules, empty_map, empty_cfg) = (json!([]), json!({}), json!({}));
        assert!(validate_webhook_spec(webhook(&empty_rules, &empty_map, &empty_cfg)).is_ok());

        let bad_rules = json!([{"path": "$.type", "op": "no_such_op", "value": 1}]);
        assert_eq!(
            validate_webhook_spec(webhook(&bad_rules, &empty_map, &empty_cfg))
                .unwrap_err()
                .field,
            "filter_rules"
        );
        // A string that does not start with `$` is a literal; a `$` path must parse.
        let bad_map = json!({"x": "$.items[x]"});
        assert_eq!(
            validate_webhook_spec(webhook(&empty_rules, &bad_map, &empty_cfg))
                .unwrap_err()
                .field,
            "input_mapping"
        );
        let not_object = json!([]);
        assert_eq!(
            validate_webhook_spec(webhook(&empty_rules, &not_object, &empty_cfg))
                .unwrap_err()
                .field,
            "input_mapping"
        );
        let mut generic = webhook(&empty_rules, &empty_map, &empty_cfg);
        generic.verifier_kind = WebhookVerifierKind::GenericHmacSha256;
        assert_eq!(
            validate_webhook_spec(generic).unwrap_err().field,
            "verifier_config"
        );
        let mut fast = webhook(&empty_rules, &empty_map, &empty_cfg);
        fast.max_runs_per_minute = 601;
        assert_eq!(
            validate_webhook_spec(fast).unwrap_err().field,
            "max_runs_per_minute"
        );
        let mut keyed = webhook(&empty_rules, &empty_map, &empty_cfg);
        keyed.idempotency_key_path = Some(" ");
        assert_eq!(
            validate_webhook_spec(keyed).unwrap_err().field,
            "idempotency_key_path"
        );
    }

    fn watcher<'a>(
        diff_mode: ChangeWatchDiffModeKind,
        diff_config: &'a Value,
        query_template: &'a Value,
    ) -> WatcherSpec<'a> {
        WatcherSpec {
            timezone: ScheduleTimezone::utc(),
            check_interval_seconds: 600,
            query_template,
            diff_mode,
            diff_config,
            max_runs_per_poll: DEFAULT_WATCHER_MAX_RUNS_PER_POLL,
            max_runs_per_minute: DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE,
            retention_days: DEFAULT_TRIGGER_RETENTION_DAYS,
            max_seen_items: DEFAULT_TRIGGER_BOUNDED_ROWS,
        }
    }

    #[test]
    fn watcher_defaults_pass_and_each_field_is_named_when_it_fails() {
        let now = Utc::now();
        let (empty, template) = (json!({}), json!({"path": "/items?day={{today}}"}));
        assert!(
            validate_watcher_spec(
                watcher(
                    ChangeWatchDiffModeKind::WholeSnapshotHash,
                    &empty,
                    &template
                ),
                now
            )
            .is_ok()
        );
        // `item_collection` with no `diff_config` reads `$` and keys items by `$.id`, as the
        // worker does; a configuration the worker refuses is refused here.
        assert!(
            validate_watcher_spec(
                watcher(ChangeWatchDiffModeKind::ItemCollection, &empty, &template),
                now
            )
            .is_ok()
        );
        let paged = json!({"track_removals": true, "cursor_path": "$.next"});
        assert_eq!(
            validate_watcher_spec(
                watcher(ChangeWatchDiffModeKind::ItemCollection, &paged, &template),
                now
            )
            .unwrap_err()
            .field,
            "diff_config"
        );
        let unknown = json!({"path": "/items?x={{eval(1)}}"});
        assert_eq!(
            validate_watcher_spec(
                watcher(ChangeWatchDiffModeKind::WholeSnapshotHash, &empty, &unknown),
                now
            )
            .unwrap_err()
            .field,
            "query_template"
        );
        let mut small = watcher(
            ChangeWatchDiffModeKind::WholeSnapshotHash,
            &empty,
            &template,
        );
        small.max_seen_items = 100;
        assert_eq!(
            validate_watcher_spec(small, now).unwrap_err().field,
            "max_seen_items"
        );
        let mut quick = watcher(
            ChangeWatchDiffModeKind::WholeSnapshotHash,
            &empty,
            &template,
        );
        quick.check_interval_seconds = 60;
        assert_eq!(
            validate_watcher_spec(quick, now).unwrap_err().field,
            "check_interval_seconds"
        );
    }
}
