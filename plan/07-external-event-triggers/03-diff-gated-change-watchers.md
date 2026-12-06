# 03 — Diff-Gated Change-Watchers

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Implement **diff-gated Change-Watchers** that periodically check a connected SaaS app, HTTP/MCP
endpoint, or workspace artifact at **$0 LLM cost** and admit a workflow run **only when something
meaningfully changed**, while remembering previously reported or skipped items across runs.

Depends on [01 — Unified trigger contracts and admission spine](01-unified-trigger-contracts-and-admission-spine.md)
and `LocalIntegrationGateway` (`src/application/integrations/gateway.rs`).

## Batch 03A — Watcher schema, safe dynamic date templates, and deterministic `DiffEngine`

Create `src/domain/workflow/change_watch.rs` and `src/application/workflow/change_diff.rs`:

- **Watcher configuration (`workflow_change_watchers`):**
  - `source_kind`: `HttpOperation` | `McpTool` | `ConnectedAppEvent` (reusing existing company
    HTTP/MCP connections and Plan 05 catalog operations—never raw arbitrary URLs or inline secrets).
  - `check_interval_seconds`: bounded range (minimum `300s` / 5 min, max `86400s` / 1 day) with
    per-company jitter so polls never stampede on the minute boundary.
  - `query_template_json`: supports safe, deterministic rolling date/cursor expressions resolved in
    the watcher's configured timezone (`{{today}}`, `{{today+2d}}`, `{{today-7d}}`,
    `{{last_checked_iso}}`, `{{cursor}}`)—zero arbitrary code execution.
  - `diff_mode`:
    - `WholeSnapshotHash`: canonicalizes JSON (sorted keys, optional `ignore_paths` like
      `["$.generated_at", "$.request_id"]`), computes SHA-256, and fires when the digest changes.
    - `ItemCollection { items_path, item_id_path, fingerprint_paths }`: extracts a bounded array
      of records (cap 500 items/poll), computes per-item `(item_key, content_digest)`, and compares
      against `watch_seen_items` to classify `added`, `updated`, and `removed` items cleanly.
- **Persistent reported/skipped item memory (`watch_seen_items`):**
  - Keyed by `(watcher_id, item_key)` storing `(content_digest, status: 'seen' | 'reported' |
    'skipped', first_seen_at, last_seen_at)`.
  - First poll runs in **baseline seed mode** (configurable: `seed_without_firing = true` by
    default) so turning on a watcher for "new GitHub issues" doesn't flood 500 historical issues on
    minute one.
  - Workflows can explicitly mark an item `skipped` (via a deterministic output/action) so the
    watcher does not re-notify on unchanged skipped items—matching Rakazo's routine memory pattern.
  - Bounded LRU/TTL pruning caps `watch_seen_items` per watcher (e.g., max 10,000 rows).

**Focused checks:** `change_diff_engine_` unit tests verifying canonical JSON hashing with
`ignore_paths`, rolling date template resolution across DST/timezone boundaries, `added`/`updated`/
`skipped` classification, and baseline seeding.

## Batch 03B — Leased `ChangeWatchWorker` and resilient failure handling

Create `src/application/workflow/change_watch_worker.rs`:

- **Fenced leasing (sharing the `ScheduleMaterializerWorker` pattern):**
  - Claims due watchers (`next_check_at <= now() AND status = 'active'`) in bounded round-robin
    batches across companies using `FOR UPDATE SKIP LOCKED` + `ExecutionLease` (60s lease,
    heartbeat for slow upstream calls).
- **Zero-LLM poll cycle:**
  1. Resolves dynamic templates and executes the read-only HTTP/MCP query through
     `LocalIntegrationGateway` (honoring Plan 01's sandbox wall and vault path policies).
  2. Runs `DiffEngine` against persisted state.
  3. If **no changes**: updates `last_checked_at`, advances `next_check_at`, records compact
     `no_change` telemetry, and stops (**0 workflow runs, $0 LLM tokens**).
  4. If **changes detected**: in one transaction updates `watch_seen_items` / snapshot digest and
     calls `TriggerAdmissionService` with structured `{ added, updated, removed, diff_summary }`
     input (either one batched run or bounded per-item runs up to `max_runs_per_poll`).
- **Backoff & circuit breaking:**
  - Upstream 429/5xx or expired OAuth tokens apply exponential backoff up to a cap, surface a
    structured status badge (and `ConnectAppCard` if auth expired), and auto-pause after $N$
    consecutive hard auth failures so broken watchers don't waste quota.

**Focused checks:** `change_watch_worker_` database-backed tests with a local scripted HTTP/MCP
fixture:
- Unchanged polls admit 0 workflow runs; adding 2 items and updating 1 admits the exact diff.
- Marked-`skipped` item is not re-admitted on subsequent unchanged polls, but re-admits if its
  content digest changes.
- Competing-claimants test: two `ChangeWatchWorker` instances racing on the same due watcher
  execute exactly 1 upstream fetch and admit at most 1 run per change.
