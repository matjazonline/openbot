# 04 — Authoring UI, Testing, and Observability

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Give operators a clear, self-service UI for creating, testing, monitoring, and rotating secrets on
both signed webhooks and change-watchers alongside existing Schedules (`/ui/schedules` -> unified
Triggers/Schedules workspace).

Depends on Steps [01](01-unified-trigger-contracts-and-admission-spine.md) through
[03](03-diff-gated-change-watchers.md).

## Batch 04A — Trigger authoring and secret-rotation UI

Extend `src/adapters/http/routes/schedule.rs` / add `src/adapters/http/routes/triggers.rs` and
HTMX + daisyUI templates:

- **Webhook trigger panel:**
  - Choose target channel/workflow binding, verifier preset (`Standard Webhooks`, `Stripe`,
    `GitHub`, `Linear`, `Generic HMAC`), optional JSON filter rules, and rate limit.
  - One-time reveal of generated signing secret + copyable `/hooks/{company_slug}/{endpoint_key}`
    URL; **Rotate secret** button creates a dual-secret grace window (e.g., 24h) and displays
    countdown status.
  - Never re-displays persisted secrets after initial creation/rotation.
- **Change-watcher panel:**
  - Pick existing company HTTP/MCP/catalog read operation, configure check interval (5m–24h),
    enter query parameters with inline autocomplete for `{{today+2d}}` templates, select
    `WholeSnapshotHash` or `ItemCollection` diff mode, and toggle `seed_without_firing`.
  - Shows "Baseline seeded / Watching N items" and lets operators inspect or reset `skipped` items.

**Focused checks:** `ui_triggers_authoring_` route and RBAC tests verifying management-role
enforcement (`404` for plain members/outsiders) and confirming persisted signing secrets are never
rendered in HTML responses.

## Batch 04B — Live event/diff inspector, "Test trigger", and operational metrics

- **Recent deliveries & poll history inspector:**
  - Shows the last 50 webhook receipts (timestamp, HTTP status, verifier result, filter match vs.
    ignored, admitted run link) and last 50 watcher polls (`no_change`, `changed (+N/~M)`,
    `backoff_error`, admitted run link) with sanitized/redacted payload previews.
- **Safe "Test trigger" dry run:**
  - Webhook: paste sample JSON payload -> previews filter match, projected workflow input, and
    input-schema validation without mutating dedup state.
  - Watcher: "Poll now (dry run)" fetches live via `LocalIntegrationGateway` and renders the exact
    computed diff preview without mutating `watch_seen_items` or admitting runs.
- **Metrics & Work List visibility:**
  - Expose Prometheus/runtime metrics (`webhook_triggers_received_total`, `webhook_signature_failed`,
    `change_watch_polls_total{outcome}`, `change_watch_lag_seconds`) and surface auto-paused
    watchers or repeated admission refusals in `/ui/work`.

**Focused checks:** `triggers_inspector_and_dry_run_` database-backed tests verifying dry runs leave
`watch_seen_items` and `workflow_runs` untouched and that auto-paused watchers appear in `/ui/work`.
