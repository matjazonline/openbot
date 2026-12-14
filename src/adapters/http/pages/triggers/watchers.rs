//! The change-watcher panes: the create form, the detail and inspector, and dry-run results.

use super::*;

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
            r#"<tr><td colspan="5" class="text-center text-xs opacity-60 py-3">No remembered items yet.</td></tr>"#,
        );
    } else {
        for item in props.seen_items {
            let status_cls = match item.status {
                WatchSeenItemStatus::Seen => "badge-ghost",
                WatchSeenItemStatus::Reported => "badge-info",
                WatchSeenItemStatus::Skipped => "badge-warning",
            };
            let skipped_run_cell = item.skipped_by_run_id.map_or_else(
                || r#"<span class="opacity-50">—</span>"#.to_owned(),
                |run_id| {
                    format!(
                        r#"<a class="link link-primary font-mono text-xs" href="/ui/workflow-runs?company_id={cid}&amp;run_id={run_id}">{run_id}</a>"#,
                        cid = company.id,
                    )
                },
            );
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
                    <td>{skipped_run_cell}</td>
                    <td class="font-mono text-xs">{last_seen}</td>
                    <td>{reset_btn}</td>
                </tr>"#,
                key = escape_html_text(&item.item_key),
                status_cls = status_cls,
                status = escape_html_text(item.status.as_str()),
                skipped_run_cell = skipped_run_cell,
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
                                <th>Skipped by Run</th>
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
