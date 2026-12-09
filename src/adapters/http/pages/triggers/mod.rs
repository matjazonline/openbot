//! Server-rendered HTMX + daisyUI pages for the unified Triggers workspace (`/ui/triggers`,
//! `ET-P04-D3`).
//!
//! Strictly obeys `src/adapters/http/pages/AGENTS.md`:
//! - Zero inline `<script>`, `on*=`, or `hx-on*` attributes
//! - Zero daisyUI v4 `*-bordered` classes
//! - Product copy uses "desk" (never "channel")
//! - Every untrusted text and attribute value is explicitly escaped
//! - Never renders persisted signing secrets on `GET` views; one-time reveal renders exclusively
//!   when passed an ephemeral [`OneTimeSecretReveal`] from a `Cache-Control: no-store` `POST`

use std::fmt::Write as _;

use chrono::Utc;
use uuid::Uuid;

use super::*;
use crate::application::workflow::triggers_admin::{
    ChangeWatchPollInspectorRow, ChangeWatcherView, EligibleTriggerBinding,
    ReadOnlyOperationChoice, WatchSeenItemRow, WatcherDryRunResult, WebhookDeliveryInspectorRow,
    WebhookDryRunResult, WebhookTriggerView,
};
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ExternalTriggerStatus, WebhookVerifierKind,
};
use crate::entities::company::Company;

mod watchers;
mod webhooks;

pub use watchers::*;
pub use webhooks::*;

/// Ephemeral one-time reveal banner rendered ONLY in the immediate response to webhook creation
/// or secret rotation (`Cache-Control: no-store`).
pub struct OneTimeSecretReveal<'a> {
    pub title: &'a str,
    pub plaintext_secret: &'a str,
    pub webhook_url: &'a str,
    pub grace_note: Option<&'a str>,
}

pub struct TriggersPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub company: &'a Company,
    pub webhooks: &'a [WebhookTriggerView],
    pub watchers: &'a [ChangeWatcherView],
    pub selected_webhook_id: Option<Uuid>,
    pub selected_watcher_id: Option<Uuid>,
    pub detail_html: &'a str,
}

pub struct WebhookDetailProps<'a> {
    pub company: &'a Company,
    pub public_base_url: &'a str,
    pub webhook: &'a WebhookTriggerView,
    pub deliveries: &'a [WebhookDeliveryInspectorRow],
    pub reveal: Option<OneTimeSecretReveal<'a>>,
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub struct WebhookCreateFormProps<'a> {
    pub company_id: Uuid,
    pub bindings: &'a [EligibleTriggerBinding],
    pub error: Option<&'a str>,
}

pub struct WatcherDetailProps<'a> {
    pub company: &'a Company,
    pub watcher: &'a ChangeWatcherView,
    pub polls: &'a [ChangeWatchPollInspectorRow],
    pub seen_items: &'a [WatchSeenItemRow],
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub struct WatcherCreateFormProps<'a> {
    pub company_id: Uuid,
    pub bindings: &'a [EligibleTriggerBinding],
    pub operations: &'a [ReadOnlyOperationChoice],
    pub error: Option<&'a str>,
}

pub fn triggers_page(page: &TriggersPage<'_>) -> String {
    let company = page.company;
    let sidebar = triggers_sidebar_list(
        company.id,
        page.webhooks,
        page.watchers,
        page.selected_webhook_id,
        page.selected_watcher_id,
    );
    let empty = if page.selected_webhook_id.is_none()
        && page.selected_watcher_id.is_none()
        && page.detail_html.trim().is_empty()
    {
        " data-pane-empty"
    } else {
        ""
    };

    let content = format!(
        r##"
        <aside class="ui-pane-list flex w-72 shrink-0 flex-col border-r border-base-300 bg-base-200">
            <div class="border-b border-base-300 p-3">
                <div class="tabs tabs-box tabs-xs mb-2">
                    <a class="tab" href="/ui/schedules?company_id={company_id}">Schedules</a>
                    <a class="tab tab-active" href="/ui/triggers?company_id={company_id}">Triggers</a>
                </div>
                <div class="flex items-center justify-between gap-2">
                    <div>
                        <h1 class="text-sm font-semibold">External Triggers</h1>
                        <p class="text-xs opacity-70">Signed webhooks and diff-gated watchers.</p>
                    </div>
                </div>
                <div class="mt-2 flex flex-wrap gap-1.5">
                    <button type="button" class="btn btn-primary btn-xs"
                        hx-get="/ui/triggers/webhooks/new?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-sync="#trigger-detail-pane:replace"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;new=webhook">{plus_glyph} Webhook</button>
                    <button type="button" class="btn btn-secondary btn-xs"
                        hx-get="/ui/triggers/watchers/new?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-sync="#trigger-detail-pane:replace"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;new=watcher">{plus_glyph} Watcher</button>
                </div>
            </div>
            {sidebar}
        </aside>
        <div id="triggers-workspace"{empty} class="ui-pane-detail flex flex-1 min-w-0 overflow-y-auto bg-base-100">
            {detail_html}
        </div>
        "##,
        company_id = company.id,
        plus_glyph = icon(Icon::Plus, BUTTON_ICON),
        sidebar = sidebar,
        empty = empty,
        detail_html = page.detail_html,
    );

    ui_shell(&UiShell {
        title: &format!("{} Triggers", escape_html_text(&company.name)),
        user: page.user,
        company: Some(company),
        section: UiSection::Schedules,
        content: &content,
    })
}

pub fn triggers_empty_detail(company_id: Uuid) -> String {
    format!(
        r##"
        <section id="trigger-detail-pane" class="flex flex-1 flex-col items-center justify-center p-8 text-center">
            <div class="max-w-md space-y-3">
                <h2 class="text-base font-semibold">Select or create an external trigger</h2>
                <p class="text-sm opacity-70">
                    Connect signed inbound webhooks or diff-gated read-only change-watchers to any desk or company workflow binding.
                </p>
                <div class="flex flex-wrap justify-center gap-2 pt-2">
                    <button type="button" class="btn btn-primary btn-sm"
                        hx-get="/ui/triggers/webhooks/new?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;new=webhook">New Webhook</button>
                    <button type="button" class="btn btn-outline btn-sm"
                        hx-get="/ui/triggers/watchers/new?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;new=watcher">New Watcher</button>
                </div>
            </div>
        </section>
        "##,
        company_id = company_id,
    )
}

fn triggers_sidebar_list(
    company_id: Uuid,
    webhooks: &[WebhookTriggerView],
    watchers: &[ChangeWatcherView],
    selected_webhook_id: Option<Uuid>,
    selected_watcher_id: Option<Uuid>,
) -> String {
    let mut webhook_items = String::new();
    if webhooks.is_empty() {
        webhook_items.push_str(
            r#"<li class="px-3 py-2 text-xs opacity-60">No signed webhooks configured yet.</li>"#,
        );
    } else {
        for wh in webhooks {
            let active = if selected_webhook_id == Some(wh.id.as_uuid()) {
                "menu-active"
            } else {
                ""
            };
            let badge = status_badge_html(wh.status, !wh.has_primary_secret);
            let scope_label = wh.desk_name.as_deref().unwrap_or("Company-wide");
            let _ = write!(
                webhook_items,
                r##"<li>
                    <a class="flex flex-col items-start gap-1 {active}"
                        hx-get="/ui/triggers/webhooks/{id}?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-sync="#trigger-detail-pane:replace"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;webhook_id={id}">
                        <div class="flex w-full min-w-0 items-center justify-between gap-1">
                            <span class="min-w-0 truncate font-semibold text-sm">{slug}</span>
                            {badge}
                        </div>
                        <div class="flex w-full items-center justify-between gap-1 text-xs opacity-70">
                            <span class="truncate">{verifier}</span>
                            <span class="truncate">{scope}</span>
                        </div>
                    </a>
                </li>"##,
                active = active,
                id = wh.id.as_uuid(),
                company_id = company_id,
                slug = escape_html_text(wh.slug.as_str()),
                badge = badge,
                verifier = escape_html_text(verifier_label(wh.verifier_kind)),
                scope = escape_html_text(scope_label),
            );
        }
    }

    let mut watcher_items = String::new();
    if watchers.is_empty() {
        watcher_items.push_str(
            r#"<li class="px-3 py-2 text-xs opacity-60">No change-watchers configured yet.</li>"#,
        );
    } else {
        for w in watchers {
            let active = if selected_watcher_id == Some(w.id.as_uuid()) {
                "menu-active"
            } else {
                ""
            };
            let auto_paused =
                w.status == ExternalTriggerStatus::Paused && w.consecutive_auth_failures >= 3;
            let badge = if auto_paused {
                r#"<span class="badge badge-error badge-xs">Auth paused</span>"#
            } else {
                status_badge_html(w.status, false)
            };
            let scope_label = w.desk_name.as_deref().unwrap_or("Company-wide");
            let _ = write!(
                watcher_items,
                r##"<li>
                    <a class="flex flex-col items-start gap-1 {active}"
                        hx-get="/ui/triggers/watchers/{id}?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-sync="#trigger-detail-pane:replace"
                        hx-push-url="/ui/triggers?company_id={company_id}&amp;watcher_id={id}">
                        <div class="flex w-full min-w-0 items-center justify-between gap-1">
                            <span class="min-w-0 truncate font-semibold text-sm">{slug}</span>
                            {badge}
                        </div>
                        <div class="flex w-full items-center justify-between gap-1 text-xs opacity-70">
                            <span class="truncate font-mono">{conn}</span>
                            <span class="truncate">{scope}</span>
                        </div>
                    </a>
                </li>"##,
                active = active,
                id = w.id.as_uuid(),
                company_id = company_id,
                slug = escape_html_text(w.slug.as_str()),
                badge = badge,
                conn = escape_html_text(w.connection_slug.as_str()),
                scope = escape_html_text(scope_label),
            );
        }
    }

    format!(
        r##"<div id="triggers-sidebar-list" class="flex-1 overflow-y-auto p-2 space-y-3">
            <div>
                <div class="px-2 pb-1 text-xs font-semibold uppercase opacity-60">Webhooks ({wh_count})</div>
                <ul class="menu menu-sm w-full p-0 gap-0.5">{webhook_items}</ul>
            </div>
            <div>
                <div class="px-2 pb-1 text-xs font-semibold uppercase opacity-60">Change-Watchers ({w_count})</div>
                <ul class="menu menu-sm w-full p-0 gap-0.5">{watcher_items}</ul>
            </div>
        </div>"##,
        wh_count = webhooks.len(),
        w_count = watchers.len(),
        webhook_items = webhook_items,
        watcher_items = watcher_items,
    )
}

pub fn trigger_dry_run_error_fragment(message: &str) -> String {
    format!(
        r#"<div role="alert" class="alert alert-error text-xs"><span>{}</span></div>"#,
        escape_html_text(message)
    )
}

fn status_badge_html(status: ExternalTriggerStatus, missing_secret: bool) -> &'static str {
    if missing_secret {
        return r#"<span class="badge badge-warning badge-xs">Needs secret</span>"#;
    }
    match status {
        ExternalTriggerStatus::Active => {
            r#"<span class="badge badge-success badge-xs">Active</span>"#
        }
        ExternalTriggerStatus::Paused => {
            r#"<span class="badge badge-ghost badge-xs">Paused</span>"#
        }
        ExternalTriggerStatus::ErrorBackoff => {
            r#"<span class="badge badge-warning badge-xs">Backoff</span>"#
        }
    }
}

fn poll_outcome_badge(outcome: WatchPollOutcome) -> &'static str {
    match outcome {
        WatchPollOutcome::BaselineSeeded => {
            r#"<span class="badge badge-info badge-xs">baseline_seeded</span>"#
        }
        WatchPollOutcome::NoChange => {
            r#"<span class="badge badge-ghost badge-xs">no_change</span>"#
        }
        WatchPollOutcome::Changed => r#"<span class="badge badge-success badge-xs">changed</span>"#,
        WatchPollOutcome::Heartbeat => {
            r#"<span class="badge badge-info badge-xs">heartbeat</span>"#
        }
        WatchPollOutcome::Refused => r#"<span class="badge badge-warning badge-xs">refused</span>"#,
        WatchPollOutcome::ConfigError => {
            r#"<span class="badge badge-error badge-xs">config_error</span>"#
        }
        WatchPollOutcome::TransientError => {
            r#"<span class="badge badge-warning badge-xs">transient_error</span>"#
        }
        WatchPollOutcome::AuthError => {
            r#"<span class="badge badge-error badge-xs">auth_error</span>"#
        }
        WatchPollOutcome::AutoPaused => {
            r#"<span class="badge badge-error badge-xs">auto_paused</span>"#
        }
    }
}

const fn verifier_label(kind: WebhookVerifierKind) -> &'static str {
    match kind {
        WebhookVerifierKind::StandardWebhooksV1 => "Standard Webhooks",
        WebhookVerifierKind::StripeV1 => "Stripe",
        WebhookVerifierKind::GitHubSha256 => "GitHub",
        WebhookVerifierKind::LinearSha256 => "Linear",
        WebhookVerifierKind::GenericHmacSha256 => "Generic HMAC",
    }
}

const fn source_kind_label(kind: ChangeWatchSourceKind) -> &'static str {
    match kind {
        ChangeWatchSourceKind::HttpOperation => "HTTP",
        ChangeWatchSourceKind::McpTool => "MCP",
        ChangeWatchSourceKind::ConnectedAppEvent => "Connected App",
    }
}

const fn diff_mode_label(mode: ChangeWatchDiffModeKind) -> &'static str {
    match mode {
        ChangeWatchDiffModeKind::WholeSnapshotHash => "Whole Snapshot",
        ChangeWatchDiffModeKind::ItemCollection => "Item Collection",
    }
}
