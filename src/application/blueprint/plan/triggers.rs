//! External triggers on desk bindings (plan/.archive/07-external-event-triggers 01B): signed inbound
//! webhook triggers and diff-gated change-watchers, matched by company-unique `slug`, created
//! when absent and updated field-by-field when present. Never deletes unmentioned triggers,
//! never carries webhook signing secrets or endpoint keys, and refuses company-wide slug
//! collisions with other bindings at plan time.

use super::{Phase, Planner};
use crate::application::blueprint::document::{
    BindingSpec, ChangeWatcherSpec, DEFAULT_TRIGGER_BOUNDED_ROWS, DEFAULT_TRIGGER_RETENTION_DAYS,
    DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE, DEFAULT_WATCHER_MAX_RUNS_PER_POLL,
    DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES, DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE, WebhookTriggerSpec,
};
use crate::application::blueprint::operation::{
    Authority, BindingRef, Change, ChangeWatcherChanges, NewChangeWatcher, NewWebhookTrigger,
    Operation, RefusalCode, UnitRef, WebhookTriggerChanges,
};
use crate::application::ports::blueprint::{PlanChangeWatcher, PlanWebhookTrigger};
use serde_json::{Value, json};

impl<'a> Planner<'a> {
    pub(super) fn external_triggers(
        &mut self,
        spec: &BindingSpec,
        binding: BindingRef,
        unit: &UnitRef,
        at: &str,
    ) {
        if let Some(webhooks) = &spec.webhooks {
            let live: Vec<&PlanWebhookTrigger> = match binding {
                BindingRef::Existing(id) => self
                    .inputs
                    .webhooks
                    .iter()
                    .filter(|trigger| trigger.binding == id)
                    .collect(),
                BindingRef::New(_) => Vec::new(),
            };
            for webhook in webhooks {
                let path = format!("{at}.webhooks[{}]", webhook.slug);
                self.plan_webhook(webhook, binding, unit, &live, &path);
            }
        }
        if let Some(watchers) = &spec.watchers {
            let live: Vec<&PlanChangeWatcher> = match binding {
                BindingRef::Existing(id) => self
                    .inputs
                    .watchers
                    .iter()
                    .filter(|watcher| watcher.binding == id)
                    .collect(),
                BindingRef::New(_) => Vec::new(),
            };
            for watcher in watchers {
                let path = format!("{at}.watchers[{}]", watcher.slug);
                self.plan_watcher(watcher, binding, unit, &live, &path);
            }
        }
    }

    fn plan_webhook(
        &mut self,
        spec: &WebhookTriggerSpec,
        binding: BindingRef,
        unit: &UnitRef,
        live: &[&PlanWebhookTrigger],
        at: &str,
    ) {
        if let Some(&owner_binding) = self.inputs.company_webhook_slugs.get(&spec.slug)
            && !matches!(binding, BindingRef::Existing(id) if id == owner_binding)
        {
            self.refuse(
                RefusalCode::Conflict,
                format!("{at}.slug"),
                "a webhook trigger with this slug already exists on another binding in this company",
            );
            return;
        }
        let Some(&existing) = live.iter().find(|candidate| candidate.slug == spec.slug) else {
            self.push(
                Phase::Trigger,
                Operation::CreateWebhookTrigger {
                    binding,
                    webhook: NewWebhookTrigger {
                        slug: spec.slug.clone(),
                        verifier: spec.verifier,
                        verifier_config: spec.verifier_config.clone().unwrap_or_else(|| json!({})),
                        filter_rules: spec.filter_rules.clone().unwrap_or_default(),
                        input_mapping: spec.input_mapping.clone().unwrap_or_else(|| json!({})),
                        idempotency_key_path: spec.idempotency_key_path.clone(),
                        max_payload_bytes: spec
                            .max_payload_bytes
                            .unwrap_or(DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES),
                        max_runs_per_minute: spec
                            .max_runs_per_minute
                            .unwrap_or(DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE),
                        retention_days: spec
                            .retention_days
                            .unwrap_or(DEFAULT_TRIGGER_RETENTION_DAYS),
                        max_dedup_rows: spec.max_dedup_rows.unwrap_or(DEFAULT_TRIGGER_BOUNDED_ROWS),
                    },
                },
                Authority::Unit(unit.clone()),
            );
            return;
        };

        let changes = WebhookTriggerChanges {
            verifier: Change::of(existing.verifier, spec.verifier),
            verifier_config: spec
                .verifier_config
                .as_ref()
                .and_then(|to| json_change(&existing.verifier_config, to)),
            filter_rules: spec
                .filter_rules
                .as_ref()
                .and_then(|to| Change::of(existing.filter_rules.clone(), to.clone())),
            input_mapping: spec
                .input_mapping
                .as_ref()
                .and_then(|to| json_change(&existing.input_mapping, to)),
            idempotency_key_path: spec
                .idempotency_key_path
                .as_ref()
                .and_then(|to| Change::of(existing.idempotency_key_path.clone(), Some(to.clone()))),
            max_payload_bytes: spec
                .max_payload_bytes
                .and_then(|to| Change::of(existing.max_payload_bytes, to)),
            max_runs_per_minute: spec
                .max_runs_per_minute
                .and_then(|to| Change::of(existing.max_runs_per_minute, to)),
            retention_days: spec
                .retention_days
                .and_then(|to| Change::of(existing.retention_days, to)),
            max_dedup_rows: spec
                .max_dedup_rows
                .and_then(|to| Change::of(existing.max_dedup_rows, to)),
        };
        if !changes.is_empty() {
            self.push(
                Phase::Trigger,
                Operation::UpdateWebhookTrigger {
                    webhook: existing.id,
                    changes,
                },
                Authority::Unit(unit.clone()),
            );
        }
    }

    fn plan_watcher(
        &mut self,
        spec: &ChangeWatcherSpec,
        binding: BindingRef,
        unit: &UnitRef,
        live: &[&PlanChangeWatcher],
        at: &str,
    ) {
        if let Some(&owner_binding) = self.inputs.company_watcher_slugs.get(&spec.slug)
            && !matches!(binding, BindingRef::Existing(id) if id == owner_binding)
        {
            self.refuse(
                RefusalCode::Conflict,
                format!("{at}.slug"),
                "a change-watcher with this slug already exists on another binding in this company",
            );
            return;
        }
        let Some(&existing) = live.iter().find(|candidate| candidate.slug == spec.slug) else {
            self.push(
                Phase::Trigger,
                Operation::CreateChangeWatcher {
                    binding,
                    watcher: NewChangeWatcher {
                        slug: spec.slug.clone(),
                        source_kind: spec.source_kind,
                        connection_slug: spec.connection_slug.clone(),
                        operation_name: spec.operation_name.clone(),
                        query_template: spec.query_template.clone().unwrap_or_else(|| json!({})),
                        timezone: spec.timezone,
                        check_interval_seconds: spec.check_interval_seconds,
                        diff_mode: spec.diff_mode,
                        diff_config: spec.diff_config.clone().unwrap_or_else(|| json!({})),
                        seed_without_firing: spec.seed_without_firing.unwrap_or(true),
                        emit_on_no_change: spec.emit_on_no_change.unwrap_or(false),
                        max_runs_per_poll: spec
                            .max_runs_per_poll
                            .unwrap_or(DEFAULT_WATCHER_MAX_RUNS_PER_POLL),
                        max_runs_per_minute: spec
                            .max_runs_per_minute
                            .unwrap_or(DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE),
                        retention_days: spec
                            .retention_days
                            .unwrap_or(DEFAULT_TRIGGER_RETENTION_DAYS),
                        max_seen_items: spec.max_seen_items.unwrap_or(DEFAULT_TRIGGER_BOUNDED_ROWS),
                        enabled: spec.enabled.unwrap_or(true),
                    },
                },
                Authority::Unit(unit.clone()),
            );
            return;
        };

        let changes = ChangeWatcherChanges {
            source_kind: Change::of(existing.source_kind, spec.source_kind),
            connection_slug: Change::of(
                existing.connection_slug.clone(),
                spec.connection_slug.clone(),
            ),
            operation_name: Change::of(
                existing.operation_name.clone(),
                spec.operation_name.clone(),
            ),
            query_template: spec
                .query_template
                .as_ref()
                .and_then(|to| json_change(&existing.query_template, to)),
            timezone: Change::of(existing.timezone, spec.timezone),
            check_interval_seconds: Change::of(
                existing.check_interval_seconds,
                spec.check_interval_seconds,
            ),
            diff_mode: Change::of(existing.diff_mode, spec.diff_mode),
            diff_config: spec
                .diff_config
                .as_ref()
                .and_then(|to| json_change(&existing.diff_config, to)),
            seed_without_firing: spec
                .seed_without_firing
                .and_then(|to| Change::of(existing.seed_without_firing, to)),
            emit_on_no_change: spec
                .emit_on_no_change
                .and_then(|to| Change::of(existing.emit_on_no_change, to)),
            max_runs_per_poll: spec
                .max_runs_per_poll
                .and_then(|to| Change::of(existing.max_runs_per_poll, to)),
            max_runs_per_minute: spec
                .max_runs_per_minute
                .and_then(|to| Change::of(existing.max_runs_per_minute, to)),
            retention_days: spec
                .retention_days
                .and_then(|to| Change::of(existing.retention_days, to)),
            max_seen_items: spec
                .max_seen_items
                .and_then(|to| Change::of(existing.max_seen_items, to)),
        };
        if !changes.is_empty() {
            self.push(
                Phase::Trigger,
                Operation::UpdateChangeWatcher {
                    watcher: existing.id,
                    changes,
                },
                Authority::Unit(unit.clone()),
            );
        }
        if let Some(enabled) = spec.enabled.filter(|enabled| *enabled != existing.enabled) {
            self.push(
                Phase::Trigger,
                Operation::SetChangeWatcherEnabled {
                    watcher: existing.id,
                    enabled,
                },
                Authority::Unit(unit.clone()),
            );
        }
    }
}

fn json_change(from: &Value, to: &Value) -> Option<Change<Value>> {
    (from != to).then(|| Change {
        from: from.clone(),
        to: to.clone(),
    })
}
