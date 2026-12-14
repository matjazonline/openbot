# Phase `p03` Independent Review Log

- **Phase:** `p03` (`plan/fix-connections/03-change-watcher-skip-items.md`)
- **Reviewer (B):** Independent subagent (`gemini-4-neon-high` fallback; `agy usage --json` on `2026-12-14` confirmed `Claude and GPT models` `3p-weekly: 0%`, resets `2026-12-20T09:31:20Z`)
- **Review Database:** `postgres://localhost/openbot_fxc_p03_review`

---

## `FXC-P03-G1` — Architecture Gate

### Round 1 — `FAIL` (2026-12-14)

- **Baseline Snapshot Digest Verified:** `ee0a2535dea01e7cc0f623eff7414bae0fe23dec1c2690b3922e15c1399b1d73` (matches `TASK.md` and `HANDOFF.md` via `snapshot.sh plan/fix-connections/phases/p03/docs plan/fix-connections/COORDINATION.md`).
- **Status:** `FAIL` — 4 blocking findings (`FXC-P03-G1-F1`..`FXC-P03-G1-F4`) must be resolved in `TASK.md` before `FXC-P03-B1` implementation begins.

#### Blocking Findings

- **`FXC-P03-G1-F1` (D3.2 — Concurrency bug: unchanged poll `touch_items` clobbers concurrent `reset_watcher_skipped_items`):**
  - Currently all four item-collection poll commit paths (`commit_no_change_or_seed`, `Heartbeat`, `BatchedCommit`, and `PerItem` `commit_poll_summary` in `src/application/workflow/change_watch_worker.rs:805,843,868,1093`) funnel unchanged `touch_items` — carrying stale pre-fetch `prev.status` — through `upsert_seen_items_on` (`src/adapters/persistence/workflow/change_watchers.rs:85-118`).
  - Under the proposed D3.2 `ON CONFLICT ... DO UPDATE` SQL:
    1. Item `X` is `status = 'skipped', content_digest = D, skipped_by_run_id = run1, recheck_pending = false`.
    2. A poll loads `X` into `touch_items` with `status = Skipped` (or `Reported` if skipped and reset right after load).
    3. Before the poll commits, an operator clicks **Unskip** / **Reset all skipped**, committing `status = 'seen', skipped_by_run_id = NULL, recheck_pending = true`.
    4. When the poll commits `upsert_seen_items_on`, `watch_seen_items.status` is now `'seen'` (not `'skipped'`), so the `ELSE` branch runs: it overwrites `status` back to `EXCLUDED.status` (`'skipped'` with `skipped_by_run_id = NULL`, or `'reported'`) and sets `recheck_pending = false` — silently losing the operator's reset so the item is never re-reported.
  - **Required revision:** Separate unchanged-item timestamp touches from newly-seeded/reported upserts. Add a dedicated `touch_seen_items_on(tx, company_id, watcher_id, keys)` that ONLY updates `last_seen_at = clock_timestamp()` (never modifying `status`, `skipped_by_run_id`, or `recheck_pending`), keep `touch_keys` separate from `upsert_items` in `BatchedWatchPollCommit` / `WatchPollSummaryCommit`, and retain the `CASE WHEN watch_seen_items.status = 'skipped' AND watch_seen_items.content_digest = EXCLUDED.content_digest` guard on `upsert_seen_items_on` for genuinely seeded/reported items. Add a DB concurrency test covering concurrent `reset_watcher_skipped_items` vs an in-flight unchanged poll commit.

- **`FXC-P03-G1-F2` (D1.3 & D3.2 — Test-only `ChangeWatchQueue::mark_item_skipped` remains dead in production, duplicating skip SQL):**
  - `plan/fix-connections/03-change-watcher-skip-items.md` exists specifically because finding 03 #18 identified `ChangeWatchQueue::mark_item_skipped` as reachable only from tests (`src/adapters/persistence/workflow/change_watchers_tests.rs:464,475`), and `src/AGENTS.md` enforces both *"Code that only tests reach is not shipped"* and *"One decision, one place"*.
  - Under D1.3 + D3.2, `watch_skip.rs` introduces a second, separate SQL implementation behind a new `WorkflowWatchSkip` port while leaving `ChangeWatchQueue::mark_item_skipped` on `ChangeWatchQueue` with zero production callers.
  - **Required revision:** Place the single transactional digest-guarded skip SQL helper in `src/adapters/persistence/workflow/change_watchers.rs` (e.g., `pub(super) async fn mark_item_skipped_on(tx: &mut Transaction<'_, Postgres>, ..., skipped_by_run_id: Option<RunId>) -> AppResult<SkipItemOutcome>` returning `Skipped | DigestMismatch | ItemNotFound`), call it from `watch_skip.rs` inside the lease-fenced transaction (passing `Some(claim.fence.scope.run)`), and **remove** the unreferenced test-only `ChangeWatchQueue::mark_item_skipped` trait method (plus its `Arc<T>` forwarder in `change_watch.rs` and mock impl in `change_watch_worker.rs`), updating `change_watchers_tests.rs` to exercise the production/shared path.

- **`FXC-P03-G1-F3` (D1.1 & D1.3 — Missing `completion::is_io_kind` registration and incomplete lease-fencing without `lease::live_window`):**
  - **Missing I/O dispatch classification:** `WorkflowWorker::process_once` (`src/application/workflow/worker.rs:295`) only dispatches IO handlers when `is_io_kind(&kind.0) && self.handler.supports(&kind)`, and `completion::prepare_io` (`src/application/workflow/completion.rs:37-73`, called by `complete_io` and `sample::external_step`) rejects any kind not in `is_io_kind`. D1 omits adding `"watch.skip_item"` to `completion::is_io_kind`, which would leave the step `WorkDisposition::Unsupported` in production and fail `prepare_io`/`complete_io`.
  - **Incomplete lease fencing:** `lease::lock_fence` (`src/adapters/persistence/workflow/lease.rs:348-378`) only verifies `job.status == 'processing'`, worker/generation/attempt match, and `run.state IN ('queued','running') AND run.deadline > clock_timestamp()`. It does **not** check `job.lock_expires_at > clock_timestamp()`, `execution.completed_at IS NULL`, `attempt.status = 'processing'`, or `native_mcp_run_live` (ancestor cancellation/deadline for child runs). Per `src/application/AGENTS.md` (*"make every side-effecting step re-check current ownership immediately before committing"*) and the existing `history_reader.rs:97-100,141` pattern, `watch_skip.rs` must check `lease::live_window(tx, claim.fence, bound.started())` after `lock_fence` and before committing the mutation, returning retryable `watch.lease_lost` on `None`.

- **`FXC-P03-G1-F4` (D1.2 — Compiler gate `allOf` bypass, closed `PerItem` schema gap, and contradiction with D1.3 child runs / existing registry tests):**
  - **`allOf` bypass:** `Schema::root_constraints()` (`src/application/workflow/compiler/schema.rs:88-140`) follows only `$ref`, not `allOf`. A non-watcher schema such as `{"allOf": [{"type": "object"}, {"required": ["source_message", "message"]}]}` would bypass `validate_watch_skip_inputs`. The validator must recursively flatten `allOf` branches (with bounded depth/visit limits) alongside `$ref`.
  - **Closed `PerItem` schema gap:** For a non-truncated `added`/`updated` `PerItem` run, `build_per_item_input` always emits `item` and `content_digest` in addition to `{watcher_slug, poll_id, polled_at, change_kind, item_key, diff_summary}`. A closed schema (`additionalProperties: false`) omitting `item` or `content_digest` from `properties` could never admit an `added`/`updated` `PerItem` run and should not be treated as `PerItem`-compatible.
  - **Child-run (`workflow.call` / `flow.repeat`) contract mismatch & existing test impact:** D1.3 explicitly allows `workflow.call` / `flow.repeat` child runs to execute `watch.skip_item`, and `TASK.md` plans a Batched child-run test. However, D1.2 requires every workflow containing `watch.skip_item` to accept the top-level `PerItem` or `Batched` envelope — which rejects closed child schemas (e.g., `{required: [item_key, content_digest], additionalProperties: false}`) or `flow.repeat` children with required loop-state keys (e.g., `required: [items, index]`). Clarify the exact D1.2 rule for child workflows (e.g., state explicitly that child workflows calling `watch.skip_item` must also declare a watcher-compatible `input_schema` such as `input_schema: true` or an open object schema with optional loop fields, or specify an explicit rule if narrower child schemas are intended) so D1.2, D1.3, docs, and tests agree. Also note `workflow_registry_each_type_validates_dynamic_required_inputs` (`src/application/workflow/registry/runtime_tests.rs:161-166`) sets `required: ["value"]` for every kind in `TYPES` and must use a watcher-compatible `input_schema` for `"watch.skip_item"`.

#### Non-Blocking Suggestions

- **`FXC-P03-G1-S1` (Verify `diff_mode = 'item_collection'` on the owning watcher in `watch_skip.rs`):** Joining `workflow_change_watchers` when resolving the owning watcher lets a `WholeSnapshotHash` watcher (which never populates `watch_seen_items`) fail terminally with `watch.not_watcher_run` (or a dedicated refusal) instead of silently returning `{"skipped": false, "reason": "item_not_found"}`.
- **`FXC-P03-G1-S2` (Type-safe `build_per_item_input` parameter):** Per `src/AGENTS.md` (*"No flag parameters"* / *"Don't grow the positional parameter list"*), instead of growing `build_per_item_input` to 7 positional parameters with sibling `Option`s where `("removed", Some(digest), Some(payload))` compiles, pass a typed enum (e.g., `PerItemChange::Added(&DiffItemChange) | Updated(&DiffItemChange) | Removed(&str)`) so `content_digest` presence/omission is enforced by the type system.
- **`FXC-P03-G1-S3` (Schema constraint & FK DB tests):** In `FXC-P03-B1`, include rollback/DB tests proving `watch_seen_items_skipped_by_run_check`, `watch_seen_items_recheck_pending_check`, cross-tenant rejection by `watch_seen_items_skipped_by_run_fk`, and `ON DELETE SET NULL (skipped_by_run_id)` preserving `status = 'skipped'` when a run is deleted.
- **`FXC-P03-G1-S4` (Docs & UI fixture touchpoints):** Update the stale `19-type` reference when documenting `watch.skip_item` in `docs/workflow-language-v1.md`, and remember to update the `WatchSeenItemRow` literal in `src/adapters/http/routes/ui_triggers/tests.rs:283` and verify rendered run-link escaping.

#### Notes

- Schema additions (`skipped_by_run_id`, `recheck_pending`, CHECK constraints, and composite FK with `ON DELETE SET NULL (skipped_by_run_id)`) align with existing Postgres 15+ patterns in `migrations/20260817000000_init_schema.sql` (e.g., `workflow_change_watch_polls_run_fk`).
- `PerItem` overflow (`max_runs_per_poll`) cleanly preserves `recheck_pending = true` on un-admitted items once `touch_items` is decoupled per `FXC-P03-G1-F1`.
- `workflow_admissions` enforces `UNIQUE (company_id, run_id)`, and stopping the recursive `parent_run_id` climb at `workflow_channel_calls` matches `memory_tool_checkpoint::user_scope_owner_on` and `knowledge::agent_request_ceiling_on`.
- `workflow_escalation_run_source_valid` accepts any `attempt.workflow_failure_code` dynamically for IO steps, so no SQL failure-code allowlist edit is needed for `watch.*` codes.

---

### Round 2 — `PASS` (2026-12-14)

- **Baseline Snapshot Digest Verified:** `ee0a2535dea01e7cc0f623eff7414bae0fe23dec1c2690b3922e15c1399b1d73` (unchanged).
- **Status:** `PASS` — Architecture gate `FXC-P03-G1` approved; `FXC-P03-B1` may proceed.
- **Finding Closure:**
  - `FXC-P03-G1-F1`: **Closed** — `touch_seen_items_on` (`last_seen_at`-only via `touch_keys: Vec<String>`) is cleanly separated from `upsert_seen_items_on`, eliminating the concurrent `reset_watcher_skipped_items` clobber race across all 4 poll commit paths, with a dedicated concurrency test planned.
  - `FXC-P03-G1-F2`: **Closed** — Single transactional `change_watchers::mark_item_skipped_on` helper called by `watch_skip.rs`, and the test-only `ChangeWatchQueue::mark_item_skipped` trait method / forwarder / mock is removed.
  - `FXC-P03-G1-F3`: **Closed** — `"watch.skip_item"` is registered in `completion::is_io_kind`, and `watch_skip.rs` enforces `lease::live_window` both after `lease::lock_fence` and immediately before commit, rolling back with retryable `watch.lease_lost` on fence/lease loss.
  - `FXC-P03-G1-F4`: **Closed** — `validate_watch_skip_inputs` recursively flattens `allOf` + local `$ref` with bounded recursion, requires all 8 emitted `PerItem` keys for closed schemas, aligns child-workflow `input_schema` rules uniformly across compiler/docs/tests, and updates `registry/runtime_tests.rs`.
  - `FXC-P03-G1-S1`..`S4`: All 4 suggestions incorporated (`diff_mode = 'item_collection'` check, typed `PerItemChange<'a>`, schema constraint/FK/`ON DELETE SET NULL` DB tests, and `workflow-language-v1.md` + `ui_triggers/tests.rs` updates).
- **New Findings:** None.

---

## `FXC-P03-B1` — Implementation & Verification Review

### Round 1 (`FXC-P03-B1-R1`) — `PASS` (2026-12-14)

- **Frozen Snapshot Digest Verified:** `cd9e4b88b0c36d43a41f4476ddee46f22c0e395da779cf4e012a9d0a6302a80c` (matches `HANDOFF.md` and `FXC-P03-B1-R1.evidence.json` via `snapshot.sh plan/fix-connections/phases/p03/docs plan/fix-connections/COORDINATION.md`).
- **Evidence Manifest:** `check-evidence.py` validated `logs/FXC-P03-B1-R1.evidence.json` (`PASS: 5, FAIL: 0, NOT EXERCISED: 0`).
- **Status:** `PASS` — All requirements in `plan/fix-connections/03-change-watcher-skip-items.md` and all `FXC-P03-G1` decisions (`D1`..`D3`, `F1`..`F4`, `S1`..`S4`) are implemented cleanly and verified independently.

#### Independent Verification Results (against freshly reset & migrated `postgres://localhost/openbot_fxc_p03_review`)

- Fresh DB reset & migration: `dropdb --if-exists openbot_fxc_p03_review && createdb openbot_fxc_p03_review && DATABASE_URL=postgres://localhost/openbot_fxc_p03_review cargo sqlx migrate run` — **PASS** (`\d watch_seen_items` confirmed `skipped_by_run_id`, `recheck_pending`, all 5 CHECK constraints, and composite FK `watch_seen_items_skipped_by_run_fk` with `ON DELETE SET NULL (skipped_by_run_id)`).
- Focused unit + DB + concurrency + E2E tests (`watch_skip change_diff change_watch workflow_registry exactness workflow_effect_free ui_triggers blueprint_watcher_reseed workflow_sample`): **PASS** (`71 passed; 0 failed; 0 ignored`).
- Additional wiring/contract tests (`bounded_root_budget_and_external_kinds_never_fall_back workflow_action_marker_owned_kinds the_catalogue_covers_every_runnable_type infra::workflow::tests external_triggers_e2e`): **PASS** (`13 passed; 0 failed; 0 ignored`, including `production_handler_covers_every_io_kind_or_refuses_it`).
- `cargo fmt --check`, `git diff HEAD --check`, `scripts/workflow-sample-boundary.py`, `scripts/integration-boundary.py`, `scripts/check-integration-docs.py`, `scripts/transport-boundary-check.sh`: **PASS**.
- `SQLX_OFFLINE=false DATABASE_URL=postgres://localhost/openbot_fxc_p03_review cargo sqlx prepare --check -- --all-targets`: **PASS**.
- `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`: **PASS** (`8 passed; 0 failed`).
- `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`: **PASS** (0 warnings).
- Dead-code audit: `trail grep "mark_item_skipped"` confirmed only the single shared `change_watchers::mark_item_skipped_on` exists, called from production `watch_skip.rs:87`; the test-only `ChangeWatchQueue::mark_item_skipped` trait method/forwarder/mock are completely removed.

#### Blocking Findings

- None.

#### Non-Blocking Notes

- **`FXC-P03-B1-S1`:** `sample/dispatch.rs:69` wires `"watch.skip_item"` to `self.external_step`, though `bounded_root_budget_and_external_kinds_never_fall_back` (`src/application/workflow/sample/tests.rs:312-360`) does not include a `"watch.skip_item"` case; optional future addition. Similarly, `bad_fk` in `watch_skip_tests.rs:1255` probes a random UUID rather than a run owned by a second company (tenant isolation is structurally enforced by the composite FK `FOREIGN KEY (company_id, skipped_by_run_id) REFERENCES workflow_runs(company_id, id)`).
