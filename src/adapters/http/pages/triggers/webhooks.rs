//! The webhook trigger panes: the create form, the detail and inspector, and dry-run results.

use super::*;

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
                    <p class="text-xs opacity-70">Generates a high-entropy signing secret shown once upon creation. Stripe issues its own secret: a Stripe trigger starts paused until you set it.</p>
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
                {generic_fields}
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
                        Create webhook
                        <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                    </button>
                </div>
            </form>
        </section>"##,
        company_id = props.company_id,
        error_html = error_html,
        empty_note = empty_note,
        binding_options = binding_options,
        generic_fields = trigger_webhook_signing::generic_verifier_fields(),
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
            r##"<div id="webhook-secret-reveal" role="status" hx-history="false" class="alert alert-warning flex flex-col items-start gap-2">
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
        trigger_webhook_signing::signing_secret_status(wh).to_owned()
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
                    {signing_forms}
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
        signing_forms = trigger_webhook_signing::signing_secret_forms(wh, props.company.id),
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
