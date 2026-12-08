# Phase 03 Task Record: Diff-Gated Change-Watchers (`p03`)

## Identity & Settings
- **Plan:** `plan/07-external-event-triggers`
- **Phase ID:** `p03`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p03/docs/`
- **Coordination authority:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md` (last checked rev `3`; applicable notices: `ET-PWI-001/r1`..`ET-PWI-006/r1`, `07ET-C001/r1`, `07ET-C002/r1` — acknowledged)
- **Root / Author (A):** conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, model `Gemini 4 Neon (High)` (`gemini-4-neon-high`)
- **Reviewer (B):** fresh fallback `Gemini 4 Neon (High)` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota check (`agy usage --json`, 2026-12-07T22:45+01:00):** `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = disabled. Pre-authorized fallback to `gemini-4-neon-high` via `invoke_subagent` selected.
  - **Reviewer conversation ID:** `80987cb3-838f-4975-950d-0bb3e06e95c6`
- **Worktree / Branch:** `/Users/mac02/dev/openbot` on branch `main`
- **Starting commit / Review base:** `8628d839d0a0e244471cf2f418009f3c1d8fb815` (with accepted Phase 02 `p02` working tree at digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`)
- **Prerequisite accepted artifacts:**
  - Phase 01 (`p01`): `ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`
  - Phase 02 (`p02`): `ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`
- **Snapshot exclusions:** `plan/07-external-event-triggers/phases/p01/docs` `plan/07-external-event-triggers/phases/p02/docs` `plan/07-external-event-triggers/phases/p03/docs` `plan/07-external-event-triggers/COORDINATION.md`
- **Owned resources:** Local PostgreSQL (`localhost:5432`) disposable test databases via `own_database()` / `test_pool()`, plus local ephemeral HTTP/MCP test fixtures.
- **Current status:** `accepted in phase` (`ET-P03-B1-R2` PASS, `ET-P03-B1-R2-N1`, accepted digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`; Reviewer B killed at phase acceptance)

## Original Requirements
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/README.md`
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/03-diff-gated-change-watchers.md`
  - **Batch 03A:** `src/domain/workflow/change_watch.rs` and `src/application/workflow/change_diff.rs` — bounded watcher configuration (`HttpOperation | McpTool | ConnectedAppEvent`, interval `300..=86400s` with per-company jitter), safe rolling date/cursor templates in watcher timezone (`{{today}}`, `{{today+2d}}`, `{{today-7d}}`, `{{last_checked_iso}}`, `{{cursor}}`, zero arbitrary code execution), deterministic `DiffEngine` (`WholeSnapshotHash` with canonical sorted JSON + `ignore_paths`; `ItemCollection` capped at 500 items/poll classifying `added`/`updated`/`removed`), persistent `watch_seen_items` (`seen|reported|skipped`), baseline seed mode (`seed_without_firing = true` default), skipped-item suppression unless digest changes, and bounded LRU/TTL pruning (max `10,000` default / configurable `100..=100,000`).
  - **Batch 03B:** `src/application/workflow/change_watch_worker.rs` — fenced leasing (`FOR UPDATE SKIP LOCKED` + 60s lease + heartbeat for slow upstream calls) in round-robin across companies, zero-LLM poll cycle via read-only HTTP/MCP/connected-app execution honoring sandbox wall & vault custody, unchanged polls record compact telemetry and admit 0 runs / $0 LLM tokens, changed polls admit structured `{ added, updated, removed, diff_summary }` via `TriggerAdmissionService` (batched or bounded per-item up to `max_runs_per_poll`), exponential backoff on transient/429/5xx, auto-pause after consecutive hard auth failures, and competing-claimants concurrency tests.

## Architecture Gate Decisions (Revision 2 — `ET-P03-G1-R2`)

> **Revision history:**
> - **r1 (`ET-P03-G1-R1`, REVISE):** Reviewed in `REVIEW.md` (`ET-P03-G1-R1-N1`, defects `F1`–`F5`, suggestions `S1`–`S3`).
> - **r2 (`ET-P03-G1-R2`):** Resolves `F1` (distinct UUIDv5 `firing_id` per `PerItem` run eliminating `SourceKey` collision + atomic watcher state/poll settlement inside `PostgresPersistence::admit::settle_claim`), `F2` (status/`Retry-After`-preserving `send_authenticated_for_watcher` in `guarded_http.rs` up to 1 MiB, explicit `ConnectedAppEvent` resolution over integration-backed `workflow_http_connections`/`company_mcp_connections`, and `WatcherDispatchAuthority` + `WatcherBusinessDispatch` via `PostgresVault::grant_metadata_on` preserving `integration-boundary.py`), `F3` (pre-fetch `inspect_external_trigger` preflight, `revoked_at IS NULL` + post-DNS HTTP recheck + GraphQL read-only vs raw `GET`/`HEAD` parity, and real connection-owned `McpClient::connect` + `company_mcp_tool_grants` + live `session.discover()`/`discovery_matches` + guaranteed `session.close().await` + `is_error` / `McpAuthentication` mapping), `F4` (delete emitted `Removed` keys on commit, fail-closed `>500` items, disallow `track_removals = true` with cursor pagination, default `track_removals = false` with bounded `WHERE item_key = ANY($3)` lookup, and digest-guarded `mark_item_skipped`), `F5` (`heartbeat` + `config_error` poll outcomes, backoff + poll row on lease reap, lease-bound child `CancellationToken` + awaited heartbeat `JoinHandle`, and fenced watcher refusal writes), and adopts `S1`–`S3`.

### `ET-P03-D1` / r2 — Persistent Item Memory (`watch_seen_items`) & Compact Poll Telemetry (`workflow_change_watch_polls`) (`F1`, `F4`, `F5`, `S2`)
- **Decision:**
  1. Add `public.watch_seen_items` and `public.workflow_change_watch_polls` directly to `migrations/20260817000000_init_schema.sql` (`ET-PWI-001` no backward compatibility):
     - **`public.watch_seen_items`**:
       - `company_id uuid NOT NULL`, `watcher_id uuid NOT NULL`, `item_key text NOT NULL` (`btrim(item_key) <> '' AND octet_length(item_key) BETWEEN 1 AND 256 AND item_key !~ '[[:cntrl:]]'`)
       - `content_digest bytea NOT NULL` (`octet_length(content_digest) = 32`)
       - `status text NOT NULL DEFAULT 'seen'` (`status IN ('seen', 'reported', 'skipped')`)
       - `first_seen_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`, `last_seen_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`
       - `PRIMARY KEY (company_id, watcher_id, item_key)`
       - `FOREIGN KEY (company_id, watcher_id) REFERENCES public.workflow_change_watchers(company_id, id) ON DELETE CASCADE`
       - Index `watch_seen_items_lru_idx (company_id, watcher_id, last_seen_at ASC, item_key ASC)` supporting bounded LRU/TTL eviction up to `watcher.max_seen_items` and `watcher.retention_days`.
     - **`public.workflow_change_watch_polls`**:
       - `id uuid NOT NULL`, `company_id uuid NOT NULL`, `watcher_id uuid NOT NULL`
       - `outcome text NOT NULL` (`outcome IN ('baseline_seeded', 'no_change', 'changed', 'heartbeat', 'refused', 'config_error', 'transient_error', 'auth_error', 'auto_paused')`) (`F5`, `S2`)
       - `items_fetched integer NOT NULL DEFAULT 0`, `added_count integer NOT NULL DEFAULT 0`, `updated_count integer NOT NULL DEFAULT 0`, `removed_count integer NOT NULL DEFAULT 0`, `runs_admitted integer NOT NULL DEFAULT 0` (all `>= 0`)
       - `admitted_run_id uuid` (`admitted_run_id IS NULL OR outcome IN ('changed', 'heartbeat')`), column-targeted composite FK: `FOREIGN KEY (company_id, admitted_run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE SET NULL (admitted_run_id)` (`F5`)
       - `refusal_code text` (`(outcome = 'refused') = (refusal_code IS NOT NULL)` and `refusal_code IS NULL OR (btrim(refusal_code) <> '' AND octet_length(refusal_code) <= 128)`)
       - `error_detail text` (`(outcome IN ('config_error', 'transient_error', 'auth_error', 'auto_paused')) = (error_detail IS NOT NULL)` and `error_detail IS NULL OR octet_length(error_detail) <= 512`)
       - `snapshot_digest bytea` (`snapshot_digest IS NULL OR octet_length(snapshot_digest) = 32`)
       - `polled_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`
       - `PRIMARY KEY (company_id, id)`
       - `FOREIGN KEY (company_id, watcher_id) REFERENCES public.workflow_change_watchers(company_id, id) ON DELETE CASCADE`
       - Index `workflow_change_watch_polls_history_idx (company_id, watcher_id, polled_at DESC, id DESC)`.
  2. Bounded retention: prune excess `watch_seen_items` (LRU over `max_seen_items` + TTL over `retention_days`, bounded batch) on watcher state commit, and prune expired `workflow_change_watch_polls` (older than `retention_days`, `LIMIT 64`) on poll write and idle worker ticks.

### `ET-P03-D2` / r2 — Pure Domain Contracts (`change_watch.rs`) & Deterministic `DiffEngine` (`change_diff.rs`) (`F4`, `S1`, `S3`)
- **Decision:**
  1. Create `src/domain/workflow/change_watch.rs` (pure domain, reusing `ScheduleTimezone` and `webhook_filter::extract_json_path`):
     - Explicit bounds (`ET-PWI-004`): `MAX_WATCHER_ITEMS_PER_POLL = 500`, `MAX_TRACKED_REMOVAL_ITEMS = 5000`, `MAX_WATCHER_IGNORE_PATHS = 32`, `MAX_WATCHER_FINGERPRINT_PATHS = 16`, `MAX_WATCHER_TEMPLATE_DEPTH = 8`, `MAX_WATCHER_TEMPLATE_BYTES = 16_384`, `MAX_WATCHER_ITEM_KEY_BYTES = 256`, `MAX_WATCHER_CURSOR_BYTES = 512`, `MAX_DATE_OFFSET_DAYS = 3650`, `MAX_WATCHER_DIFF_PAYLOAD_BYTES = 64 * 1024`, `MAX_CONSECUTIVE_AUTH_FAILURES = 3`.
     - Typed `WatchSeenItemStatus::{Seen, Reported, Skipped}`, `ChangeEmitMode::{Batched, PerItem}`, `WatchPollOutcome`, and `WatchDiffConfig`:
       - `WholeSnapshotHash { ignore_paths: Vec<String>, cursor_path: Option<String> }`
       - `ItemCollection { items_path: String, item_id_path: String, fingerprint_paths: Vec<String>, emit_mode: ChangeEmitMode, track_removals: bool /* default false */, cursor_path: Option<String> }`.
       - **Config validation (`F4`, `S1`):** Reject `track_removals = true` whenever `cursor_path.is_some()` OR `query_template_json` references `{{cursor}}` (preventing false mass-removals across paginated windows).
     - Dedicated bounded wildcard path parser (`IgnorePathSegment::{Field(String), Index(usize), Wildcard}`) for `ignore_paths` supporting `$.a.b`, `$.items[0].ts`, and `$.items[*].ts` (up to 16 segments / 256 bytes per path) (`S3`).
     - Safe rolling template resolver `resolve_query_template(template: &Value, ctx: &WatchTemplateContext)` supporting `{{today}}`, `{{today+Nd}}`, `{{today-Nd}}` (`1..=3650`, calendar-day arithmetic on `chrono_tz::Tz` `date_naive()` so DST spring-forward/fall-back transitions are exact), `{{now_iso}}`, `{{last_checked_iso}}`, and `{{cursor}}`. Rejects unknown or unclosed `{{...}}` placeholders deterministically (zero arbitrary code execution).
  2. Create `src/application/workflow/change_diff.rs` (pure application logic, zero SQL/adapter imports):
     - `canonical_json_digest(value: &Value, ignore_paths: &[String])`: recursively strips `ignore_paths` via the wildcard path parser, sorts all object keys canonically, and computes SHA-256 `[u8; 32]`.
     - Optional `cursor_path` extraction (`S1`): extracts scalar cursor string via `webhook_filter::extract_json_path`, bounded to `<= 512` bytes without control characters (matching `workflow_change_watchers_cursor_check`).
     - `diff_whole_snapshot(...)` and `diff_item_collection(...)`:
       - **Fail-closed item cap (`F4`):** If the array at `items_path` has `> MAX_WATCHER_ITEMS_PER_POLL (500)` items, return `Err(ChangeWatchError::TooManyItems)` (never silently truncate!).
       - **Duplicate `item_key` in one page (`S3`):** Return `Err(ChangeWatchError::DuplicateItemKey(key))` deterministically (covered by unit test).
       - First poll with `!baseline_seeded && seed_without_firing`: records items as `'seen'` (or baseline snapshot digest) and emits `BaselineSeeded` (**0 workflow runs**).
       - `Skipped` item with unchanged `content_digest`: stays suppressed (`0` diff); `Skipped` item whose `content_digest` changes classifies as `Updated` and re-admits!
       - **Removal lifecycle (`F4`):** When `track_removals = true`, keys in `existing` absent from the fetched page with `status != Skipped` emit as `Removed` AND are listed in `remove_keys` to be deleted from `watch_seen_items` on commit (so removals fire once and never re-fire infinitely); absent `Skipped` keys are silently included in `remove_keys` for cleanup without firing `Removed`!
       - Unchanged poll: if `emit_on_no_change = true`, returns `Heartbeat` (admitting 1 run with `outcome = 'heartbeat'`); otherwise returns `NoChange` (**0 workflow runs, $0 LLM cost**).
       - Changed poll produces structured, size-bounded (`<= 64 KiB`) workflow input `{ watcher_slug, poll_id, polled_at, added, updated, removed, diff_summary }` for `Batched` mode, or up to `min(changes.len(), max_runs_per_poll)` bounded per-item inputs for `PerItem` mode!

### `ET-P03-D3` / r2 — Read-Only Fetch Port (`ChangeWatchSourceFetcher`), Status-Preserving Guarded HTTP, Real MCP & Integration Vault Custody (`F2`, `F3`)
- **Decision:**
  1. Define `ChangeWatchSourceFetcher` trait in `src/application/workflow/change_watch.rs` taking a lease-bound `cancel: &CancellationToken` (`F5`) and returning `Result<ChangeWatchFetchResponse, ChangeWatchFetchError>` (`AuthExpired`, `RateLimited { retry_after, detail }`, `Transient`, `PermanentConfig`).
  2. **Status/`Retry-After`-preserving guarded HTTP helper (`F2`):**
     - Add `GuardedWatcherHttpResponse { pub status: u16, pub body: Value, pub retry_after_secs: Option<u64> }` and `send_authenticated_for_watcher(client, origin, authentication, request, max_response_bytes)` in `src/adapters/guarded_http.rs` (reusing `client`, `request_url`, zero-redirect SSRF pinning, and `adapters::redaction::redact_json`, leaving existing `MAX_HTTP_RESPONSE = 32_768` for workflow action steps untouched!).
     - Enforces `max_response_bytes <= MAX_INBOUND_EVENT_PAYLOAD_BYTES` (1 MiB), parses integer `Retry-After` clamped `<= 3600s`, classifies `401`/`403` -> `AuthExpired`, `429` -> `RateLimited`, `5xx` -> `Transient`, other `4xx` -> `PermanentConfig`, and returns the redacted parsed JSON body `Value` directly to `DiffEngine`!
  3. **Production adapter `PostgresChangeWatchFetcher` (`src/adapters/workflow_change_watch.rs`):**
     - Resolves ONLY registered company connections by `connection_slug` and active operations by `operation_name` (zero arbitrary URLs, zero inline secrets).
     - **`HttpOperation` (`F3`):**
       - Resolves enabled `workflow_http_connections` by `(company_id, connection_slug)` within unit reach of the watcher's desk/company (`resources::association_reach_on` + `authorize_use_on`).
       - Requires active `workflow_http_operations` (`revoked_at IS NULL`) with `effect == ActionEffect::Read && !approval_required`.
       - Checks active `http_connection_operations` (`revoked_at IS NULL`): if present, requires `read_only = true && !requires_approval` and compiles request via `spec_import::compile_operation_request` (allowing read-only GraphQL `POST` ONLY for read-only spec ops); if raw (no spec op), parses `HttpRequest` and strictly restricts `method` to `GET` or `HEAD`!
       - For connection-owned HTTP: resolves DNS via `guarded_http::client(&policy, &origin)`, then **re-reads connection enabled state, operation revocation, spec op, and decrypted credential AFTER DNS resolution** immediately before calling `send_authenticated_for_watcher` (closing the DNS-wait TOCTOU window!).
       - For integration-backed HTTP (`integration_grant_id IS NOT NULL`): dispatches through `ExecutionGateway::execute_http` using the dedicated `WatcherDispatchAuthority` + `WatcherBusinessDispatch` (below).
     - **`McpTool` (`F3`):**
       - Resolves non-deleted enabled `company_mcp_connections` (`deleted_at IS NULL AND enabled = true`) within unit reach, active `workflow_mcp_operations` (`revoked_at IS NULL`), `company_mcp_tool_grants`, and `McpOperation::validate`, enforcing `effect == ActionEffect::Read && !approval_required` and validating resolved arguments against the operation's `input_schema`.
       - For connection-owned MCP (`auth_type = 'none' | 'bearer'`): opens session via `McpClient::connect(&endpoint, secret_opt)`, calls live `session.discover()` and verifies `discovery_matches(&operation.tool, &tools)`, invokes `session.call(&tool_name, args)`, **ALWAYS calls `session.close().await` on every exit path**, rejects `result.is_error == true` as upstream error, and maps `AppError::McpAuthentication` -> `ChangeWatchFetchError::AuthExpired`!
       - For integration-backed MCP (`auth_type = 'integration'`): dispatches through `ExecutionGateway::call_mcp` via `WatcherDispatchAuthority` + `WatcherBusinessDispatch`.
     - **`ConnectedAppEvent` (`F2`):**
       - Explicitly resolves integration-backed `workflow_http_connections` (`integration_grant_id IS NOT NULL`) or integration-backed `company_mcp_connections` (`auth_type = 'integration'`) by `(company_id, connection_slug)` + active read-only operation, **refusing non-integration connections** (`PermanentConfig`), and executes via `ExecutionGateway` using `WatcherDispatchAuthority` + `WatcherBusinessDispatch`.
     - **Vault-custody-preserving integration dispatch (`F2`):**
       - Implement `WatcherDispatchAuthority` (`impl DispatchAuthority`) + `WatcherBusinessDispatch` (`impl BusinessDispatch`) using `PostgresVault::grant_metadata_on` (zero direct SQL on `integration_*` tables outside `src/adapters/persistence/integrations/`, preserving `scripts/integration-boundary.py`!), re-checking the live watcher lease, active binding, connection/operation read-only authority, and grant-owner company membership inside `DispatchAuthority::check`.
       - Extend `adapters/integrations/execution/http.rs` with a bounded watcher-eligible status/Retry-After preservation path (or `ExecutionContext` option / `IntegrationError::UpstreamHttp`) so `PreDispatchFailure::ReconnectRequired` AND upstream `401`/`403`/`429`/`5xx` propagate cleanly into `ChangeWatchFetchError` without changing `MAX_HTTP_RESPONSE` for workflow action steps.
     - Hard 30s timeout and cancellation via `tokio::select! { _ = cancel.cancelled() => ... }` on every upstream call.
  4. **Pre-fetch authorization & sandbox wall (`F3`):**
     - `ChangeWatchWorker` checks `CompanyExecutionPolicy::allows_external_triggers(company_id)` AND `ExternalTriggerAdmissionStore::inspect_external_trigger(company_id, ChangeWatch, watcher_id)` BEFORE invoking `ChangeWatchSourceFetcher::fetch`, short-circuiting to fenced `commit_poll_refusal` with **ZERO outbound HTTP/MCP calls** on `SandboxBlocked`, `BindingPaused`, `ActorInactive`, `UnitArchived`, `TriggerPaused`, or `BindingUnavailable`!

### `ET-P03-D4` / r2 — Atomically Lease-Fenced `ChangeWatchWorker`, Heartbeat Cancellation, Backoff & Auth Circuit Breaker (`F1`, `F4`, `F5`)
- **Decision:**
  1. **Atomic admission + state settlement (`F1`, `F5`):**
     - Add `ChangeWatcherSettlement` (`BatchedCommit { ... }` | `PerItemDelta { upsert_item, remove_key }`) and `ChangeWatcherFence { watcher_id, owner_worker_id, lease_generation, settlement }` as `pub watcher_lease: Option<ChangeWatcherFence>` on `ExternalTriggerClaim` and `ExternalTriggerAdmissionRequest` (`src/application/workflow/trigger_admission.rs`), mutually exclusive with `delivery_lease`.
     - In `PostgresPersistence::admit`:
       - `claim_holds`: verifies & locks `SELECT id FROM workflow_change_watchers WHERE company_id=$1 AND id=$2 AND status='active' AND lease_owner_worker_id=$3 AND lease_generation=$4 AND lease_expires_at > clock_timestamp() FOR UPDATE`. Expired/reclaimed lease rolls back as `Stale` -> `TriggerAdmissionService` checks `store.watcher_lease_active(...)` -> returns `ExternalAdmissionOutcome::LeaseLost` (0 runs!).
       - `settle_claim` (for BOTH `Created(run)` and `Replayed(run)`!):
         - **`BatchedCommit`:** atomically upserts `watch_seen_items`, deletes `remove_keys`, runs bounded LRU/TTL prune on `watch_seen_items`, updates `workflow_change_watchers` (`baseline_seeded_at`, `last_snapshot_digest`, `cursor_value`, `last_checked_at`, `next_check_at`, resets `consecutive_failures = 0, consecutive_auth_failures = 0, last_error = NULL`, clears `lease_* = NULL`), inserts `workflow_change_watch_polls` (`admitted_run_id = run`, `runs_admitted = 1`), and prunes expired polls (`LIMIT 64`) — ALL in the **same transaction** as `workflow_runs`!
         - **`PerItemDelta`:** atomically upserts that single admitted item (`status = 'reported'`) or deletes that single removed key in `watch_seen_items` in the **same transaction** as `workflow_runs` while keeping the watcher lease held! After the bounded `PerItem` loop (up to `max_runs_per_poll`), the worker calls fenced `commit_poll_summary` to record the poll row (`outcome = 'changed'` if `runs_admitted > 0`, else `'refused'`), advance `cursor_value` (ONLY when all detected changes were admitted without overflow/refusal), prune LRU/TTL, advance `next_check_at`, and clear `lease_* = NULL`!
       - `admission_refusal_claims::settle_on` (`F5`): fences on `watcher_lease`, updates `last_refused_at`/`last_refusal_code`, and for `BatchedCommit` releases `lease_* = NULL`, advances `next_check_at`, and inserts `workflow_change_watch_polls(outcome = 'refused', refusal_code = ...)` atomically!
     - **Distinct `PerItem` `firing_id` (`F1`):** Each `PerItem` run uses deterministic `firing_id = Uuid::new_v5(&poll_id.as_uuid(), &run_idx.to_be_bytes())` (unique 2-UUID `SourceKey`) and `IdempotencyKey = format!("cw:{}:{}", poll_id.as_uuid().simple(), run_idx)`.
     - **Fenced refusal writes (`F5`):** When `request.watcher_lease.is_some()`, `TriggerAdmissionService::record_refusal` skips unfenced `record_external_trigger_refusal`; the worker commits refusal telemetry through fenced `commit_poll_refusal` (so a stale worker can never overwrite an active owner's refusal fields).
  2. **Lease reaping, heartbeat supervision & backoff (`F4`, `F5`):**
     - `ChangeWatchQueue` (`src/application/workflow/change_watch.rs`, implemented by `PostgresPersistence` in `src/adapters/persistence/workflow/change_watchers.rs`):
       - `reap_expired_leases_and_recover_backoff(batch_limit)`:
         1. Reaps expired leases (`lease_owner_worker_id IS NOT NULL AND (lease_expires_at IS NULL OR lease_expires_at <= clock_timestamp())`): increments `consecutive_failures`, transitions to `status = 'error_backoff'`, sets exponential `backoff_until` & `next_check_at`, `last_error = 'lease_expired'`, clears `lease_* = NULL`, and inserts `workflow_change_watch_polls(outcome = 'transient_error', error_detail = 'Watcher poll lease expired before completion')` (`F5`).
         2. Recovers due `status = 'error_backoff'` watchers (`backoff_until <= clock_timestamp() AND lease_owner_worker_id IS NULL`) back to `status = 'active', backoff_until = NULL`.
       - `claim_due(worker_id, lease_duration, batch_limit)`: fair per-company round-robin over `status = 'active' AND next_check_at <= clock_timestamp() AND lease_owner_worker_id IS NULL` with `FOR UPDATE SKIP LOCKED` (60s lease, batch 8).
       - `renew_lease(company_id, lease, lease_duration)`: fenced renewal used by a 20s heartbeat task during slow upstream fetches. The worker creates `fetch_cancel = shutdown.child_token()`, passes `&fetch_cancel` into `fetch`, cancels `fetch_cancel` immediately if `renew_lease` returns `Ok(false)`, and **always cancels + awaits the heartbeat `JoinHandle`** before returning (`F5`).
       - `load_seen_items_for_keys(company_id, watcher_id, keys)` (`WHERE item_key = ANY($3)` when `track_removals = false`) and `load_all_seen_items_bounded(company_id, watcher_id, limit)` (`<= 5000` when `track_removals = true`) (`F4`).
       - Digest-guarded `mark_item_skipped(company_id, watcher_id, item_key, content_digest) -> AppResult<bool>` (`WHERE watch_seen_items.content_digest = EXCLUDED.content_digest`) (`F4`).
       - Fenced `commit_no_change_or_seed`, `commit_poll_summary`, `commit_poll_refusal`, `commit_poll_failure`:
         - `AuthExpired`: increments `consecutive_auth_failures`; at `>= 3`, transitions to `status = 'paused', backoff_until = NULL, lease_* = NULL` and records `outcome = 'auto_paused'`.
         - `Transient` / `RateLimited` / `PermanentConfig`: increments `consecutive_failures`, applies capped exponential backoff (honoring `Retry-After` up to 3600s) with `status = 'error_backoff', backoff_until = next_at, next_check_at = next_at, lease_* = NULL`, and records `transient_error` or `config_error` (`S2`).
         - Success: advances `next_check_at = clock_timestamp() + check_interval_seconds + deterministic_company_jitter` (`0..min(interval/10, 60)`).
  3. Poison-batch discipline & supervision: `ChangeWatchWorker::run_once` returns `ChangeWatchTick::{Idle, Drained, MoreWaiting}` (`MoreWaiting` ONLY when `full_batch && progressed > 0`), and `WorkflowEngine::spawn` (`src/infra/workflow.rs`) spawns `"workflow change watch worker"` under graceful `CancellationToken` shutdown.

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `migrations/20260817000000_init_schema.sql` (`watch_seen_items`, `workflow_change_watch_polls`) | `ChangeWatchQueue`, Phase 04 inspector, `.sqlx/` | Composite FKs, `ON DELETE SET NULL (admitted_run_id)`, `heartbeat`/`config_error` outcomes, LRU/history indexes, regenerate `.sqlx/` | `change_watch_worker_`, `sqlx prepare --check` |
| `ExternalTriggerClaim`, `ExternalTriggerAdmissionRequest`, `ExternalTriggerAdmissionStore`, `admission.rs`, `admission_refusal_claims.rs` | `trigger_admission.rs`, `external_triggers.rs`, `admission.rs`, `admission_refusal_claims.rs`, `webhook_trigger_worker.rs`, `change_watch_worker.rs` | Mutually exclusive `delivery_lease` / `watcher_lease`, atomic `BatchedCommit` & `PerItemDelta` settlement inside `settle_claim`, fenced watcher refusal settlement, `LeaseLost` short-circuit | `change_watch_worker_`, `webhook_trigger_worker_`, `trigger_admission_spine_` |
| `src/adapters/guarded_http.rs`, `src/adapters/integrations/execution/http.rs` | `PostgresChangeWatchFetcher`, `HttpProvider`, `ExecutionGateway` | Status/`Retry-After`-preserving `send_authenticated_for_watcher` up to 1 MiB without altering `MAX_HTTP_RESPONSE` (32 KiB) for existing workflow action steps | `change_watch_worker_` |
| `src/domain/workflow/change_watch.rs`, `src/application/workflow/change_diff.rs` | `ChangeWatchWorker`, Phase 04 dry-run tester | Pure domain/application (zero adapter/SQL imports), DST-safe templates, wildcard `ignore_paths`, `cursor_path` extraction, 500-item fail-closed cap, duplicate-key rejection, 64 KiB diff cap | `change_diff_engine_` |
| `src/application/workflow/change_watch.rs`, `change_watch_worker.rs`, `src/adapters/workflow_change_watch.rs`, `src/adapters/persistence/workflow/change_watchers.rs`, `src/infra/workflow.rs` | `WorkflowEngine::spawn`, `PostgresPersistence`, `ExecutionGateway`, `McpClient`, `HttpDestinationPolicy` | Pre-fetch sandbox + `inspect_external_trigger`, read-only HTTP/MCP/ConnectedAppEvent enforcement, post-DNS HTTP recheck, live MCP `discover`+`close`, `PostgresVault::grant_metadata_on` custody (`integration-boundary.py`), heartbeat cancel+join, backoff + 3-failure auth auto-pause, competing-claimants exact-once fetch | `change_watch_worker_` |

## Acceptance Mapping

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Pure domain templates & deterministic `DiffEngine` | `src/domain/workflow/change_watch.rs`, `src/application/workflow/change_diff.rs` | Canonical JSON hashing ignores wildcard `ignore_paths` (`$.items[*].ts`); rolling `{{today}}`/`{{today+2d}}`/`{{today-7d}}`/`{{last_checked_iso}}`/`{{cursor}}` resolve across DST/timezones (`America/New_York` spring-forward & fall-back) and reject unknown placeholders; `ItemCollection` fails closed on `>500` items and duplicate keys, rejects `track_removals=true` with cursor, classifies `added`/`updated`/`removed`, respects `skipped` suppression until digest changes, extracts bounded `cursor_path`, honors `seed_without_firing` & `emit_on_no_change`, and strictly bounds degraded batched payloads (`500×200B` added / `5000×200B` removed) `<= 64 KiB` (`F4`) | `logs/ET-P03-B1-R2.evidence.json` (`change_diff_engine_` 3/3) | PASS |
| AC2: Leased `ChangeWatchWorker` zero-LLM polls, skipped-item memory, `PerItem` multi-run & real HTTP/MCP fixtures | `change_watch_worker.rs`, `change_watchers.rs`, `workflow_change_watch.rs`, `admission.rs` | First poll seeds baseline with 0 runs; unchanged poll admits 0 runs & records `no_change`; `emit_on_no_change` admits `heartbeat` run; adding 2 items + updating 1 admits exact diff (both `Batched` and `PerItem` with distinct `firing_id` and no `KeyConflict`, leaving overflow un-committed); `Removed` deletes key so it fires once; digest-guarded `mark_item_skipped` suppresses unchanged item and ignores stale digest while re-admitting on content change; LRU/TTL pruning caps 300-item batch at `max_seen_items=100` in 1 commit (`F3`); read-only enforcement refuses write/approval ops; sandbox/paused-binding preflight makes 0 upstream HTTP/MCP calls; scripted MCP (`connect`/`discover`/`call`/`close`, `isError`, `McpAuthentication`, mid-call cancel `close()`) and real `PostgresVault`/`ExecutionGateway`/`WatcherDispatchAuthority` `ConnectedAppEvent` + revocation (`F1`, `F2`) | `logs/ET-P03-B1-R2.evidence.json` (`change_watch_worker_` 5/5, `webhook_trigger_worker_` 5/5, `trigger_admission_spine_` 4/4) | PASS |
| AC3: Backoff, 3-failure auth auto-pause, lease reaping/fencing & competing-claimants concurrency | `change_watch_worker.rs`, `change_watchers.rs`, `admission.rs` | 5xx/429 enters `error_backoff` (immediate second tick `Idle` with 0 HTTP hits, `S2`) and auto-recovers when `backoff_until` passes; 3 consecutive 401/403 auth errors auto-pause watcher (`status='paused'`, `backoff_until IS NULL`, `lease_* IS NULL`, `outcome='auto_paused'`); expired watcher lease fails admission with `LeaseLost` (0 runs) and reaps to `error_backoff` + `transient_error` poll row; poison full batch returns `Drained`; two competing `ChangeWatchWorker`s racing on the same due watcher execute **exactly 1** upstream HTTP fetch and admit at most 1 run per change | `logs/ET-P03-B1-R2.evidence.json` (`change_watch_worker_` 5/5) | PASS |
| AC4: Repo hygiene & boundary checks | `cargo fmt --check`, `git diff --check`, `clippy -D warnings`, `integration-boundary.py`, `check-integration-docs.py`, `sqlx prepare --check`, `source_modules` (`transport-boundary-check.sh` NOT EXERCISED due to missing `rg`) | Zero warnings, zero boundary violations, `.sqlx/` matches migrated schema | `logs/ET-P03-B1-R2.evidence.json` (3 PASS + 1 NOT EXERCISED) | PASS (partial: `transport-boundary-check.sh` NOT EXERCISED) |

## Check Results
- **Architecture Gate `ET-P03-G1-R2`:** `PASS` (`ET-P03-G1-R2-N1` in `REVIEW.md`).
- **Batch `ET-P03-B1-R1`:** `FAIL` (`ET-P03-B1-R1-N1`, defects `F1`–`F4`, suggestions `S1`–`S2`).
- **Batch `ET-P03-B1-R2` (`f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`, `logs/ET-P03-B1-R2-verify.txt` sha256 `f39f7bb80bf3b7dfa743a32340fc004966c77a1a54dd87fef567ee562e23c934`, validated `logs/ET-P03-B1-R2.evidence.json`):**
  - `sqlx migrate run` (fresh PG 18.7 `openbot_p03r2_e32c1488fe`): **PASS**
  - `cargo sqlx prepare --check -- --all-targets`: **PASS**
  - `cargo fmt --all -- --check`: **PASS**
  - `git diff HEAD --check`: **PASS**
  - `python3 scripts/integration-boundary.py`: **PASS**
  - `python3 scripts/check-integration-docs.py`: **PASS**
  - `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`: **PASS**
  - `cargo test --test source_modules -- --nocapture`: **PASS** (8/8)
  - `cargo test --lib change_diff_engine_ -- --nocapture`: **PASS** (3/3)
  - `cargo test --lib change_watch_worker_ -- --nocapture`: **PASS** (5/5)
  - `cargo test --lib webhook_trigger_worker_ -- --nocapture`: **PASS** (5/5)
  - `cargo test --lib trigger_admission_spine_ -- --nocapture`: **PASS** (4/4)
  - `scripts/transport-boundary-check.sh`: **NOT EXERCISED** (`rg` not installed on this host).
