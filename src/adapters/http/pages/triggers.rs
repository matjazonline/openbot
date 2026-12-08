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

pub fn webhook_create_form_pane(props: &WebhookCreateFormProps<'_>) -> String {
    let error_html = props.error.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="alert" class="alert alert-error text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });

    let mut binding_options = String::new();
    for b in props.bindings {
        let scope = b.desk_name.as_deref().unwrap_or("Company-wide");
        let paused = if b.active { "" } else { " (paused)" };
        let _ = write!(
            binding_options,
            r#"<option value="{id}">{scope} · {title}{paused}</option>"#,
            id = b.binding_id.as_uuid(),
            scope = escape_html_text(scope),
            title = escape_html_text(&b.workflow_title),
            paused = paused,
        );
    }

    let empty_note = if props.bindings.is_empty() {
        r#"<div role="alert" class="alert alert-warning text-sm"><span>No eligible desk or company workflow bindings are available in your managed scope. Bind a published workflow to a desk first.</span></div>"#
    } else {
        ""
    };

    format!(
        r##"<section id="trigger-detail-pane" class="flex-1 p-6 max-w-3xl space-y-4">
            <div class="flex items-center justify-between gap-2">
                <div>
                    <h2 class="text-lg font-semibold">New Signed Webhook Trigger</h2>
                    <p class="text-xs opacity-70">Generates a high-entropy signing secret shown once upon creation.</p>
                </div>
                <a class="btn btn-ghost btn-xs" href="/ui/triggers?company_id={company_id}">Cancel</a>
            </div>
            {error_html}
            {empty_note}
            <form method="post" action="/ui/triggers/webhooks?company_id={company_id}"
                hx-post="/ui/triggers/webhooks?company_id={company_id}"
                hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                hx-disabled-elt="find button[type=submit]"
                class="card border border-base-300 bg-base-200 p-5 space-y-4">
                <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Trigger slug</span>
                        <input type="text" name="slug" required pattern="[a-z0-9][a-z0-9_-]{{0,62}}[a-z0-9]"
                            placeholder="stripe-invoices" class="input input-sm w-full" />
                    </label>
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Target desk / workflow binding</span>
                        <select name="workflow_binding_id" required class="select select-sm w-full">
                            {binding_options}
                        </select>
                    </label>
                </div>
                <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Signature verifier preset</span>
                        <select name="verifier_kind" required class="select select-sm w-full">
                            <option value="standard_webhooks_v1">Standard Webhooks (v1)</option>
                            <option value="stripe_v1">Stripe (v1)</option>
                            <option value="github_sha256">GitHub (SHA-256)</option>
                            <option value="linear_sha256">Linear (SHA-256)</option>
                            <option value="generic_hmac_sha256">Generic HMAC-SHA256</option>
                        </select>
                    </label>
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Rate limit (runs / minute, 1–600)</span>
                        <input type="number" name="max_runs_per_minute" value="60" min="1" max="600" required
                            class="input input-sm w-full" />
                    </label>
                </div>
                <label class="flex flex-col gap-1 w-full">
                    <span class="text-xs font-medium">Idempotency key JSON path (optional)</span>
                    <input type="text" name="idempotency_key_path" placeholder="$.id"
                        class="input input-sm w-full font-mono" />
                </label>
                <label class="flex flex-col gap-1 w-full">
                    <span class="text-xs font-medium">Declarative filter rules (JSON array, optional)</span>
                    <textarea name="filter_rules" rows="3" class="textarea w-full font-mono"
                        placeholder='[{{"path":"$.type","op":"eq","value":"invoice.paid"}}]'>[]</textarea>
                </label>
                <label class="flex flex-col gap-1 w-full">
                    <span class="text-xs font-medium">Input projection (JSON object, optional)</span>
                    <textarea name="input_projection" rows="3" class="textarea w-full font-mono"
                        placeholder='{{}}'>{{}}</textarea>
                </label>
                <div class="flex items-center gap-3 pt-2">
                    <button type="submit" class="btn btn-primary btn-sm">
                        Create webhook &amp; generate secret
                        <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                    </button>
                </div>
            </form>
        </section>"##,
        company_id = props.company_id,
        error_html = error_html,
        empty_note = empty_note,
        binding_options = binding_options,
    )
}

pub fn webhook_detail_pane(props: &WebhookDetailProps<'_>) -> String {
    let wh = props.webhook;
    let company = props.company;
    let base = props.public_base_url.trim_end_matches('/');
    let endpoint_url = format!("{base}/hooks/{}/{}", company.slug, wh.endpoint_key);
    let scope_label = wh.desk_name.as_deref().unwrap_or("Company-wide");

    let reveal_html = props.reveal.as_ref().map_or_else(String::new, |rev| {
        let grace = rev.grace_note.map_or_else(String::new, |note| {
            format!(
                r#"<p class="text-xs opacity-80">{}</p>"#,
                escape_html_text(note)
            )
        });
        format!(
            r##"<div id="webhook-secret-reveal" role="status" class="alert alert-warning flex flex-col items-start gap-2">
                <div class="font-semibold text-sm">{title}</div>
                <p class="text-xs">Copy this signing secret now. For your security it is never shown again after you leave or reload this page.</p>
                <div class="w-full space-y-2">
                    <div class="text-xs font-medium">Signing secret</div>
                    <input type="text" readonly value="{secret}" aria-label="One-time webhook signing secret"
                        class="input input-sm w-full font-mono" />
                    <div class="text-xs font-medium">Webhook endpoint URL</div>
                    <input type="text" readonly value="{url}" aria-label="Webhook endpoint URL"
                        class="input input-sm w-full font-mono" />
                </div>
                {grace}
            </div>"##,
            title = escape_html_text(rev.title),
            secret = escape_html_attr(rev.plaintext_secret),
            url = escape_html_attr(rev.webhook_url),
            grace = grace,
        )
    });

    let notice_html = props.notice.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="status" class="alert alert-success text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });
    let error_html = props.error.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="alert" class="alert alert-error text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });

    let secret_status_html = if !wh.has_primary_secret {
        r#"<span class="badge badge-warning badge-sm">No secret yet — rotate to generate &amp; activate</span>"#.to_owned()
    } else if let Some(exp) = wh.secondary_expires_at {
        let mins = (exp - Utc::now()).num_minutes().max(0);
        let hours = mins / 60;
        let rem_mins = mins % 60;
        format!(
            r#"<span class="badge badge-info badge-sm">Dual-secret rotation active ({hours}h {rem_mins}m remaining, expires {})</span>"#,
            escape_html_text(&exp.format("%Y-%m-%d %H:%M UTC").to_string()),
        )
    } else {
        r#"<span class="badge badge-success badge-sm">Primary signing secret configured (hidden)</span>"#.to_owned()
    };

    let toggle_label = if wh.status == ExternalTriggerStatus::Active {
        "Pause"
    } else {
        "Activate"
    };
    let toggle_value = if wh.status == ExternalTriggerStatus::Active {
        "pause"
    } else {
        "activate"
    };

    let mut delivery_rows = String::new();
    if props.deliveries.is_empty() {
        delivery_rows.push_str(
            r#"<tr><td colspan="5" class="text-center text-xs opacity-60 py-4">No webhook receipts recorded yet.</td></tr>"#,
        );
    } else {
        for d in props.deliveries {
            let reason = d
                .ignore_reason
                .as_deref()
                .or(d.last_error_class.as_deref())
                .unwrap_or("—");
            let run_cell = d.admitted_run_id.map_or_else(
                || r#"<span class="opacity-50">—</span>"#.to_owned(),
                |run_id| {
                    format!(
                        r#"<a class="link link-primary font-mono text-xs" href="/ui/workflow-runs?company_id={}&amp;run_id={run_id}">Run</a>"#,
                        company.id
                    )
                },
            );
            let _ = write!(
                delivery_rows,
                r#"<tr>
                    <td class="font-mono text-xs whitespace-nowrap">{at}</td>
                    <td><span class="badge badge-outline badge-xs">{status}</span></td>
                    <td class="text-xs font-mono">{reason}</td>
                    <td>{run_cell}</td>
                    <td class="font-mono text-xs max-w-xs truncate">{preview}</td>
                </tr>"#,
                at = escape_html_text(&d.received_at.format("%Y-%m-%d %H:%M:%S").to_string()),
                status = escape_html_text(&d.status),
                reason = escape_html_text(reason),
                run_cell = run_cell,
                preview = escape_html_text(&d.payload_preview),
            );
        }
    }

    let filter_pretty = serde_json::to_string_pretty(&wh.filter_rules).unwrap_or_default();
    let refusal_banner = wh.last_refusal_code.as_deref().map_or_else(String::new, |code| {
        format!(
            r#"<div role="alert" class="alert alert-warning text-xs"><span>Last admission refusal: <code class="font-mono">{}</code></span></div>"#,
            escape_html_text(code)
        )
    });

    format!(
        r##"<section id="trigger-detail-pane" class="flex-1 p-6 space-y-6 max-w-5xl">
            {reveal_html}
            {notice_html}
            {error_html}
            {refusal_banner}
            <div class="flex flex-wrap items-start justify-between gap-3 border-b border-base-300 pb-4">
                <div class="space-y-1">
                    <div class="flex flex-wrap items-center gap-2">
                        <h2 class="text-lg font-semibold">{slug}</h2>
                        {status_badge}
                        <span class="badge badge-outline badge-sm">{verifier}</span>
                    </div>
                    <p class="text-xs opacity-70">
                        Scope: <strong>{scope}</strong> · Workflow: <strong>{wf_title}</strong> · Limit: {rate}/min
                    </p>
                </div>
                <div class="flex flex-wrap items-center gap-2">
                    <form method="post" action="/ui/triggers/webhooks/{id}/toggle?company_id={company_id}"
                        hx-post="/ui/triggers/webhooks/{id}/toggle?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type=submit]">
                        <input type="hidden" name="action" value="{toggle_value}" />
                        <button type="submit" class="btn btn-outline btn-xs">{toggle_label}</button>
                    </form>
                    <button type="button" class="btn btn-error btn-outline btn-xs"
                        hx-delete="/ui/triggers/webhooks/{id}?company_id={company_id}"
                        hx-confirm="Delete webhook trigger {slug_attr} and its delivery history?"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML">Delete</button>
                </div>
            </div>

            <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
                <div class="card border border-base-300 bg-base-200 p-4 space-y-3">
                    <h3 class="text-sm font-semibold">Endpoint &amp; Signing Secret Custody</h3>
                    <div class="space-y-1">
                        <div class="text-xs opacity-70">Inbound POST URL</div>
                        <input type="text" readonly value="{endpoint_url}" aria-label="Webhook endpoint URL"
                            class="input input-sm w-full font-mono" />
                    </div>
                    <div>{secret_status_html}</div>
                    <form method="post" action="/ui/triggers/webhooks/{id}/rotate?company_id={company_id}"
                        hx-post="/ui/triggers/webhooks/{id}/rotate?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type=submit]"
                        class="flex flex-wrap items-end gap-2 pt-2 border-t border-base-300">
                        <label class="flex flex-col gap-1">
                            <span class="text-xs">Dual-secret grace window</span>
                            <select name="grace_hours" class="select select-sm">
                                <option value="24" selected>24 hours (recommended)</option>
                                <option value="1">1 hour</option>
                                <option value="72">72 hours</option>
                                <option value="0">Immediate revoke (0h)</option>
                            </select>
                        </label>
                        <button type="submit" class="btn btn-warning btn-xs">
                            Rotate secret
                            <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                        </button>
                    </form>
                </div>

                <div class="card border border-base-300 bg-base-200 p-4 space-y-3">
                    <h3 class="text-sm font-semibold">Test Trigger (Zero-Mutation Dry Run)</h3>
                    <p class="text-xs opacity-70">Evaluates filter rules, input projection, and workflow schema without writing deliveries or starting runs.</p>
                    <form method="post" action="/ui/triggers/webhooks/{id}/dry-run?company_id={company_id}"
                        hx-post="/ui/triggers/webhooks/{id}/dry-run?company_id={company_id}"
                        hx-target="#webhook-dry-run-result" hx-swap="innerHTML"
                        hx-disabled-elt="find button[type=submit]"
                        class="space-y-2">
                        <textarea name="sample_payload" rows="4" required
                            class="textarea w-full font-mono"
                            placeholder='{{"type":"invoice.paid","id":"evt_123"}}'>{{"type":"example","id":"evt_1"}}</textarea>
                        <button type="submit" class="btn btn-primary btn-xs">
                            Test webhook payload
                            <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                        </button>
                    </form>
                    <div id="webhook-dry-run-result"></div>
                </div>
            </div>

            <div class="card border border-base-300 bg-base-200 p-4 space-y-2">
                <h3 class="text-sm font-semibold">Filter Rules</h3>
                <pre class="text-xs font-mono overflow-x-auto">{filter_pretty}</pre>
            </div>

            <div class="card border border-base-300 bg-base-200 p-4 space-y-3">
                <h3 class="text-sm font-semibold">Recent Deliveries (Last 50)</h3>
                <div class="overflow-x-auto">
                    <table class="table table-xs w-full">
                        <thead>
                            <tr>
                                <th>Received (UTC)</th>
                                <th>Status</th>
                                <th>Reason / Error</th>
                                <th>Run</th>
                                <th>Redacted Preview</th>
                            </tr>
                        </thead>
                        <tbody>{delivery_rows}</tbody>
                    </table>
                </div>
            </div>
        </section>"##,
        reveal_html = reveal_html,
        notice_html = notice_html,
        error_html = error_html,
        refusal_banner = refusal_banner,
        slug = escape_html_text(wh.slug.as_str()),
        slug_attr = escape_html_attr(wh.slug.as_str()),
        status_badge = status_badge_html(wh.status, !wh.has_primary_secret),
        verifier = escape_html_text(verifier_label(wh.verifier_kind)),
        scope = escape_html_text(scope_label),
        wf_title = escape_html_text(&wh.workflow_title),
        rate = wh.max_runs_per_minute,
        id = wh.id.as_uuid(),
        company_id = company.id,
        toggle_value = toggle_value,
        toggle_label = toggle_label,
        endpoint_url = escape_html_attr(&endpoint_url),
        secret_status_html = secret_status_html,
        filter_pretty = escape_html_text(&filter_pretty),
        delivery_rows = delivery_rows,
    )
}

pub fn webhook_dry_run_fragment(result: &WebhookDryRunResult) -> String {
    let filter_badge = if result.filter_matched {
        r#"<span class="badge badge-success badge-xs">Filter matched</span>"#
    } else {
        r#"<span class="badge badge-ghost badge-xs">Filtered out (ignored)</span>"#
    };
    let schema_badge = if result.schema_valid {
        r#"<span class="badge badge-success badge-xs">Input schema valid</span>"#
    } else {
        r#"<span class="badge badge-error badge-xs">Input schema rejected</span>"#
    };
    let binding_badge = if result.binding_active && result.version_selectable {
        r#"<span class="badge badge-success badge-xs">Binding active</span>"#
    } else {
        r#"<span class="badge badge-warning badge-xs">Binding paused or unavailable</span>"#
    };
    let err_line = result
        .schema_error
        .as_deref()
        .map_or_else(String::new, |e| {
            format!(
                r#"<p class="text-xs text-error">{}</p>"#,
                escape_html_text(e)
            )
        });
    format!(
        r#"<div class="rounded-box border border-base-300 bg-base-100 p-3 space-y-2 text-xs">
            <div class="flex flex-wrap gap-1.5">{filter_badge}{schema_badge}{binding_badge}</div>
            {err_line}
            <div class="opacity-70">Projected workflow input (redacted):</div>
            <pre class="font-mono overflow-x-auto">{preview}</pre>
        </div>"#,
        filter_badge = filter_badge,
        schema_badge = schema_badge,
        binding_badge = binding_badge,
        err_line = err_line,
        preview = escape_html_text(&result.projected_input_preview),
    )
}

pub fn watcher_create_form_pane(props: &WatcherCreateFormProps<'_>) -> String {
    let error_html = props.error.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="alert" class="alert alert-error text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });

    let mut binding_options = String::new();
    for b in props.bindings {
        let scope = b.desk_name.as_deref().unwrap_or("Company-wide");
        let paused = if b.active { "" } else { " (paused)" };
        let _ = write!(
            binding_options,
            r#"<option value="{id}">{scope} · {title}{paused}</option>"#,
            id = b.binding_id.as_uuid(),
            scope = escape_html_text(scope),
            title = escape_html_text(&b.workflow_title),
            paused = paused,
        );
    }

    let mut op_options = String::new();
    for op in props.operations {
        let value = format!(
            "{}|{}|{}",
            op.source_kind.as_str(),
            op.connection_slug,
            op.operation_name
        );
        let _ = write!(
            op_options,
            r#"<option value="{val}">{label}</option>"#,
            val = escape_html_attr(&value),
            label = escape_html_text(&op.summary),
        );
    }

    let empty_ops_note = if props.operations.is_empty() {
        r#"<div role="alert" class="alert alert-warning text-sm"><span>No enabled read-only HTTP or MCP operations found in your managed scope. Register a read-only operation first.</span></div>"#
    } else {
        ""
    };

    format!(
        r##"<section id="trigger-detail-pane" class="flex-1 p-6 max-w-3xl space-y-4">
            <div class="flex items-center justify-between gap-2">
                <div>
                    <h2 class="text-lg font-semibold">New Diff-Gated Change-Watcher</h2>
                    <p class="text-xs opacity-70">Polls a registered read-only operation at $0 LLM cost and admits runs only on detected change.</p>
                </div>
                <a class="btn btn-ghost btn-xs" href="/ui/triggers?company_id={company_id}">Cancel</a>
            </div>
            {error_html}
            {empty_ops_note}
            <form method="post" action="/ui/triggers/watchers?company_id={company_id}"
                hx-post="/ui/triggers/watchers?company_id={company_id}"
                hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                hx-disabled-elt="find button[type=submit]"
                class="card border border-base-300 bg-base-200 p-5 space-y-4">
                <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Watcher slug</span>
                        <input type="text" name="slug" required pattern="[a-z0-9][a-z0-9_-]{{0,62}}[a-z0-9]"
                            placeholder="linear-new-issues" class="input input-sm w-full" />
                    </label>
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Target desk / workflow binding</span>
                        <select name="workflow_binding_id" required class="select select-sm w-full">
                            {binding_options}
                        </select>
                    </label>
                </div>
                <label class="flex flex-col gap-1 w-full">
                    <span class="text-xs font-medium">Read-only source operation</span>
                    <select name="operation_ref" required class="select select-sm w-full">
                        {op_options}
                    </select>
                </label>
                <div class="grid grid-cols-1 gap-4 md:grid-cols-3">
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Check interval (300–86400s)</span>
                        <input type="number" name="check_interval_seconds" value="900" min="300" max="86400" required
                            class="input input-sm w-full" />
                    </label>
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Timezone (IANA)</span>
                        <input type="text" name="timezone" value="UTC" required list="watcher-timezone-presets"
                            class="input input-sm w-full" />
                        <datalist id="watcher-timezone-presets">
                            <option value="UTC"></option>
                            <option value="America/New_York"></option>
                            <option value="America/Los_Angeles"></option>
                            <option value="Europe/London"></option>
                            <option value="Europe/Berlin"></option>
                        </datalist>
                    </label>
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Diff mode</span>
                        <select name="diff_mode" required class="select select-sm w-full">
                            <option value="item_collection">Item collection (added / updated / removed)</option>
                            <option value="whole_snapshot_hash">Whole snapshot hash</option>
                        </select>
                    </label>
                </div>
                <div class="space-y-1">
                    <label class="flex flex-col gap-1 w-full">
                        <span class="text-xs font-medium">Query parameters template (JSON object)</span>
                        <textarea name="query_template_json" rows="3" required
                            class="textarea w-full font-mono">{{"method":"GET","path":"/items?since={{{{today-7d}}}}"}}</textarea>
                    </label>
                    <div class="flex flex-wrap items-center gap-1 text-xs opacity-70">
                        <span>Supported rolling tokens:</span>
                        <span class="badge badge-ghost badge-xs font-mono">{{{{today}}}}</span>
                        <span class="badge badge-ghost badge-xs font-mono">{{{{today+2d}}}}</span>
                        <span class="badge badge-ghost badge-xs font-mono">{{{{today-7d}}}}</span>
                        <span class="badge badge-ghost badge-xs font-mono">{{{{last_checked_iso}}}}</span>
                        <span class="badge badge-ghost badge-xs font-mono">{{{{cursor}}}}</span>
                    </div>
                </div>
                <label class="flex flex-col gap-1 w-full">
                    <span class="text-xs font-medium">Diff configuration (JSON object)</span>
                    <textarea name="diff_config" rows="3" required
                        class="textarea w-full font-mono">{{"items_path":"$.items","item_id_path":"$.id"}}</textarea>
                </label>
                <div class="flex flex-wrap gap-6 pt-1">
                    <label class="label cursor-pointer gap-2">
                        <input type="checkbox" name="seed_without_firing" value="true" checked class="checkbox checkbox-sm" />
                        <span class="text-xs">Seed baseline on first poll without firing</span>
                    </label>
                    <label class="label cursor-pointer gap-2">
                        <input type="checkbox" name="emit_on_no_change" value="true" class="checkbox checkbox-sm" />
                        <span class="text-xs">Emit heartbeat run on unchanged polls</span>
                    </label>
                </div>
                <div class="pt-2">
                    <button type="submit" class="btn btn-primary btn-sm">
                        Create change-watcher
                        <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                    </button>
                </div>
            </form>
        </section>"##,
        company_id = props.company_id,
        error_html = error_html,
        empty_ops_note = empty_ops_note,
        binding_options = binding_options,
        op_options = op_options,
    )
}

pub fn watcher_detail_pane(props: &WatcherDetailProps<'_>) -> String {
    let w = props.watcher;
    let company = props.company;
    let scope_label = w.desk_name.as_deref().unwrap_or("Company-wide");

    let notice_html = props.notice.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="status" class="alert alert-success text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });
    let error_html = props.error.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="alert" class="alert alert-error text-sm"><span>{}</span></div>"#,
            escape_html_text(msg)
        )
    });

    let auto_paused_banner = if w.status == ExternalTriggerStatus::Paused
        && w.consecutive_auth_failures >= 3
    {
        r#"<div role="alert" class="alert alert-error text-xs"><span>Auto-paused after repeated authentication failures. Reconnect the integration or update credentials, run a dry-run test, then resume.</span></div>"#
    } else {
        ""
    };

    let baseline_badge = if w.baseline_seeded_at.is_some() {
        format!(
            r#"<span class="badge badge-success badge-sm">Baseline seeded · Watching {} items</span>"#,
            w.watched_items_count
        )
    } else {
        format!(
            r#"<span class="badge badge-ghost badge-sm">Awaiting baseline seed · {} items</span>"#,
            w.watched_items_count
        )
    };

    let toggle_label = if w.status == ExternalTriggerStatus::Active {
        "Pause"
    } else {
        "Resume"
    };
    let toggle_value = if w.status == ExternalTriggerStatus::Active {
        "pause"
    } else {
        "activate"
    };

    let mut poll_rows = String::new();
    if props.polls.is_empty() {
        poll_rows.push_str(
            r#"<tr><td colspan="5" class="text-center text-xs opacity-60 py-4">No polls recorded yet.</td></tr>"#,
        );
    } else {
        for poll in props.polls {
            let delta = format!(
                "+{} / ~{} / -{}",
                poll.added_count, poll.updated_count, poll.removed_count
            );
            let detail = poll
                .refusal_code
                .as_deref()
                .or(poll.error_detail.as_deref())
                .unwrap_or("—");
            let run_cell = poll.admitted_run_id.map_or_else(
                || r#"<span class="opacity-50">—</span>"#.to_owned(),
                |run_id| {
                    format!(
                        r#"<a class="link link-primary font-mono text-xs" href="/ui/workflow-runs?company_id={}&amp;run_id={run_id}">Run ({})</a>"#,
                        company.id, poll.runs_admitted
                    )
                },
            );
            let _ = write!(
                poll_rows,
                r#"<tr>
                    <td class="font-mono text-xs whitespace-nowrap">{at}</td>
                    <td>{badge}</td>
                    <td class="font-mono text-xs">{delta} ({fetched})</td>
                    <td>{run_cell}</td>
                    <td class="text-xs max-w-xs truncate">{detail}</td>
                </tr>"#,
                at = escape_html_text(&poll.polled_at.format("%Y-%m-%d %H:%M:%S").to_string()),
                badge = poll_outcome_badge(poll.outcome),
                delta = delta,
                fetched = poll.items_fetched,
                run_cell = run_cell,
                detail = escape_html_text(detail),
            );
        }
    }

    let mut seen_rows = String::new();
    if props.seen_items.is_empty() {
        seen_rows.push_str(
            r#"<tr><td colspan="4" class="text-center text-xs opacity-60 py-3">No remembered items yet.</td></tr>"#,
        );
    } else {
        for item in props.seen_items {
            let status_cls = match item.status {
                WatchSeenItemStatus::Seen => "badge-ghost",
                WatchSeenItemStatus::Reported => "badge-info",
                WatchSeenItemStatus::Skipped => "badge-warning",
            };
            let reset_btn = if item.status == WatchSeenItemStatus::Skipped {
                format!(
                    r##"<form method="post" action="/ui/triggers/watchers/{wid}/items/reset-skipped?company_id={cid}"
                        hx-post="/ui/triggers/watchers/{wid}/items/reset-skipped?company_id={cid}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML">
                        <input type="hidden" name="item_key" value="{key_attr}" />
                        <button type="submit" class="btn btn-ghost btn-xs">Unskip</button>
                    </form>"##,
                    wid = w.id.as_uuid(),
                    cid = company.id,
                    key_attr = escape_html_attr(&item.item_key),
                )
            } else {
                String::new()
            };
            let _ = write!(
                seen_rows,
                r#"<tr>
                    <td class="font-mono text-xs">{key}</td>
                    <td><span class="badge {status_cls} badge-xs">{status}</span></td>
                    <td class="font-mono text-xs">{last_seen}</td>
                    <td>{reset_btn}</td>
                </tr>"#,
                key = escape_html_text(&item.item_key),
                status_cls = status_cls,
                status = escape_html_text(item.status.as_str()),
                last_seen =
                    escape_html_text(&item.last_seen_at.format("%Y-%m-%d %H:%M").to_string()),
                reset_btn = reset_btn,
            );
        }
    }

    let reset_all_skipped_btn = if w.skipped_items_count > 0 {
        format!(
            r##"<form method="post" action="/ui/triggers/watchers/{wid}/items/reset-skipped?company_id={cid}"
                hx-post="/ui/triggers/watchers/{wid}/items/reset-skipped?company_id={cid}"
                hx-target="#trigger-detail-pane" hx-swap="outerHTML">
                <button type="submit" class="btn btn-outline btn-xs">Reset all {cnt} skipped</button>
            </form>"##,
            wid = w.id.as_uuid(),
            cid = company.id,
            cnt = w.skipped_items_count,
        )
    } else {
        String::new()
    };

    let query_pretty = serde_json::to_string_pretty(&w.query_template_json).unwrap_or_default();

    format!(
        r##"<section id="trigger-detail-pane" class="flex-1 p-6 space-y-6 max-w-5xl">
            {auto_paused_banner}
            {notice_html}
            {error_html}
            <div class="flex flex-wrap items-start justify-between gap-3 border-b border-base-300 pb-4">
                <div class="space-y-1">
                    <div class="flex flex-wrap items-center gap-2">
                        <h2 class="text-lg font-semibold">{slug}</h2>
                        {status_badge}
                        {baseline_badge}
                    </div>
                    <p class="text-xs opacity-70">
                        Scope: <strong>{scope}</strong> · Workflow: <strong>{wf_title}</strong> · Source: <code class="font-mono">{source} / {conn} / {op}</code> · Every {interval}s ({tz}) · Mode: {diff_mode}
                    </p>
                </div>
                <div class="flex flex-wrap items-center gap-2">
                    <form method="post" action="/ui/triggers/watchers/{id}/dry-run?company_id={company_id}"
                        hx-post="/ui/triggers/watchers/{id}/dry-run?company_id={company_id}"
                        hx-target="#watcher-dry-run-result" hx-swap="innerHTML"
                        hx-disabled-elt="find button[type=submit]">
                        <button type="submit" class="btn btn-primary btn-xs">
                            Poll now (dry run)
                            <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                        </button>
                    </form>
                    <form method="post" action="/ui/triggers/watchers/{id}/toggle?company_id={company_id}"
                        hx-post="/ui/triggers/watchers/{id}/toggle?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type=submit]">
                        <input type="hidden" name="action" value="{toggle_value}" />
                        <button type="submit" class="btn btn-outline btn-xs">{toggle_label}</button>
                    </form>
                    <button type="button" class="btn btn-error btn-outline btn-xs"
                        hx-delete="/ui/triggers/watchers/{id}?company_id={company_id}"
                        hx-confirm="Delete change-watcher {slug_attr} and its remembered item history?"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML">Delete</button>
                </div>
            </div>

            <div id="watcher-dry-run-result"></div>

            <div class="card border border-base-300 bg-base-200 p-4 space-y-2">
                <h3 class="text-sm font-semibold">Query Template</h3>
                <pre class="text-xs font-mono overflow-x-auto">{query_pretty}</pre>
            </div>

            <div class="card border border-base-300 bg-base-200 p-4 space-y-3">
                <h3 class="text-sm font-semibold">Recent Polls (Last 50)</h3>
                <div class="overflow-x-auto">
                    <table class="table table-xs w-full">
                        <thead>
                            <tr>
                                <th>Polled (UTC)</th>
                                <th>Outcome</th>
                                <th>Diff (Fetched)</th>
                                <th>Run</th>
                                <th>Detail</th>
                            </tr>
                        </thead>
                        <tbody>{poll_rows}</tbody>
                    </table>
                </div>
            </div>

            <div class="card border border-base-300 bg-base-200 p-4 space-y-3">
                <div class="flex items-center justify-between gap-2">
                    <h3 class="text-sm font-semibold">Remembered Items ({watched_count} total, {skipped_count} skipped)</h3>
                    {reset_all_skipped_btn}
                </div>
                <div class="overflow-x-auto">
                    <table class="table table-xs w-full">
                        <thead>
                            <tr>
                                <th>Item Key</th>
                                <th>Status</th>
                                <th>Last Seen (UTC)</th>
                                <th>Action</th>
                            </tr>
                        </thead>
                        <tbody>{seen_rows}</tbody>
                    </table>
                </div>
            </div>
        </section>"##,
        auto_paused_banner = auto_paused_banner,
        notice_html = notice_html,
        error_html = error_html,
        slug = escape_html_text(w.slug.as_str()),
        slug_attr = escape_html_attr(w.slug.as_str()),
        status_badge = status_badge_html(w.status, false),
        baseline_badge = baseline_badge,
        scope = escape_html_text(scope_label),
        wf_title = escape_html_text(&w.workflow_title),
        source = escape_html_text(source_kind_label(w.source_kind)),
        conn = escape_html_text(w.connection_slug.as_str()),
        op = escape_html_text(w.operation_name.as_str()),
        interval = w.check_interval_seconds,
        tz = escape_html_text(w.timezone.name()),
        diff_mode = escape_html_text(diff_mode_label(w.diff_mode)),
        id = w.id.as_uuid(),
        company_id = company.id,
        toggle_value = toggle_value,
        toggle_label = toggle_label,
        query_pretty = escape_html_text(&query_pretty),
        poll_rows = poll_rows,
        watched_count = w.watched_items_count,
        skipped_count = w.skipped_items_count,
        reset_all_skipped_btn = reset_all_skipped_btn,
        seen_rows = seen_rows,
    )
}

pub fn watcher_dry_run_fragment(result: &WatcherDryRunResult) -> String {
    let binding_badge = if result.binding_active {
        r#"<span class="badge badge-success badge-xs">Binding active</span>"#
    } else {
        r#"<span class="badge badge-warning badge-xs">Binding paused</span>"#
    };
    let added_list = if result.added_keys.is_empty() {
        "none".to_owned()
    } else {
        result.added_keys.join(", ")
    };
    let updated_list = if result.updated_keys.is_empty() {
        "none".to_owned()
    } else {
        result.updated_keys.join(", ")
    };
    let removed_list = if result.removed_keys.is_empty() {
        "none".to_owned()
    } else {
        result.removed_keys.join(", ")
    };
    format!(
        r#"<div role="status" class="card border border-base-300 bg-base-200 p-4 space-y-2 text-xs">
            <div class="flex flex-wrap items-center gap-2">
                <span class="font-semibold">Dry-Run Diff Preview (Zero Writes)</span>
                <span class="badge badge-info badge-xs">{outcome}</span>
                {binding_badge}
            </div>
            <div class="grid grid-cols-1 gap-1 md:grid-cols-3 font-mono">
                <div>Added: {added}</div>
                <div>Updated: {updated}</div>
                <div>Removed: {removed}</div>
            </div>
            <div class="opacity-70">Resolved query:</div>
            <pre class="font-mono overflow-x-auto">{resolved}</pre>
            <div class="opacity-70">Projected workflow input (redacted):</div>
            <pre class="font-mono overflow-x-auto">{sample}</pre>
        </div>"#,
        outcome = escape_html_text(&result.outcome_label),
        binding_badge = binding_badge,
        added = escape_html_text(&added_list),
        updated = escape_html_text(&updated_list),
        removed = escape_html_text(&removed_list),
        resolved = escape_html_text(&result.resolved_query_preview),
        sample = escape_html_text(&result.sample_input_preview),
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
