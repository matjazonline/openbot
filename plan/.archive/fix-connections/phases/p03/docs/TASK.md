# Phase `p03` — Change-Watcher Skip Items (`watch.skip_item`)

- **Plan:** `plan/fix-connections/03-change-watcher-skip-items.md`
- **Phase ID:** `p03` (`FXC-P03`)
- **Worktree:** `/Users/mac02/dev/openbot` (main worktree; sequential after `p02` closed at `574e03f13fa5afc7d2b35177c928e81e5ad35537e7b14b0a2917a411d3bbe9d5`)
- **Baseline Snapshot Digest (`snapshot.sh`):** `ee0a2535dea01e7cc0f623eff7414bae0fe23dec1c2690b3922e15c1399b1d73` (exclusions: `plan/fix-connections/phases/p03/docs`, `plan/fix-connections/COORDINATION.md`)
- **Author (A):** Gemini 4 Neon (High) (`9b64306d-15ae-418f-81ca-6bb20e0656e9`)
- **Reviewer (B):** Independent subagent (`b7e7aa34-9c67-4826-b5f7-68e033d59ce7`) — fallback `gemini-4-neon-high` (`Model: "inherit"`) authorized by `agy usage --json` on `2026-12-14` (`Claude and GPT models` `3p-weekly: 0%`, resets `2026-12-20T09:31:20Z`; `Gemini Models` `gemini-weekly: 56%`, `gemini-5h: 83%`)
- **Owned Test Databases:**
  - Author A: `postgres://localhost/openbot_fxc_p03_author`
  - Reviewer B: `postgres://localhost/openbot_fxc_p03_review`
- **Status:** `ACCEPTED & CLOSED` (`FXC-P03-G1` PASS R2; `FXC-P03-B1-R1` PASS at `cd9e4b88b0c36d43a41f4476ddee46f22c0e395da779cf4e012a9d0a6302a80c`; Reviewer B killed)

## No Backward Compatibility

We do not need backward compatibility and will reset the database when needed. Edit `migrations/20260817000000_init_schema.sql` in place and regenerate `.sqlx/` against a freshly migrated database; do not add backfills, dual reads/writes, or compatibility shims.

## Batch Breakdown

| Batch / Gate | Scope | Status |
| --- | --- | --- |
| `FXC-P03-G1` | Architecture gate covering D1 (`watch.skip_item` step catalogue, I/O dispatch, compiler gate, lease- & watcher-fenced runtime, single shared skip helper), D2 (`content_digest` in `PerItem` & `Batched` inputs with typed `PerItemChange`), D3 (`skipped_by_run_id` + `recheck_pending` schema, separated `touch_seen_items_on` vs `upsert_seen_items_on`, reset re-reporting, inspector UI, docs) | `PASS (R2)` |
| `FXC-P03-B1` | Single cohesive implementation batch implementing D1, D2, D3, `.sqlx/`, docs, and unit/DB/concurrency/E2E verification tests | `ACCEPTED (R1)` |

## Architecture Gate Proposal (`FXC-P03-G1` — Revised for Round 2)

### D1. `watch.skip_item` Step Catalogue, Compiler Gate, and Runtime Fencing

1. **Catalogue, I/O Classification & Contract (`src/application/workflow/registry/`, `completion.rs`, `actions/failure.rs`, `exactness.rs`, `sample/dispatch.rs`):**
   - Add `"watch.skip_item"` to `TYPES` (27 → 28). Keep `CONTRACT_REVISION` (`workflow-catalogue-v1.12`) and `SEMANTIC_REVISION` (`12`) unchanged (additive step kind, no existing step contract changes).
   - **I/O step dispatch (`FXC-P03-G1-F3`):** Add `"watch.skip_item"` to `completion::is_io_kind` (`src/application/workflow/completion.rs`) so `WorkflowWorker::process_once`, `completion::prepare_io`, `complete_io`, and `sample::external_step` treat it as an I/O step.
   - **Inputs (`with`, `additionalProperties: false`):**
     - `item_key` (required `string`, `minLength: 1`, `maxLength: 256` — matches `watch_seen_items_item_key_check` `octet_length(item_key) <= 256`).
     - `content_digest` (required `string`, `minLength: 71`, `maxLength: 71`, `pattern: "^sha256:[0-9a-f]{64}$"`).
   - **Output (`additionalProperties: false`):**
     - `skipped` (required `boolean`).
     - `item_key` (required `string`, `minLength: 1`, `maxLength: 256`).
     - `content_digest` (required `string`, `minLength: 71`, `maxLength: 71`, `pattern: "^sha256:[0-9a-f]{64}$"`).
     - `reason` (optional `string`, `enum: ["digest_mismatch", "item_not_found"]`) — omitted when `skipped == true`, always present when `skipped == false`.
   - **Routes & Control:** `RouteContract::Success`, `ControlKind::None`, `ordered_rule: false`.
   - **Metadata (`registry/metadata.rs`):** `EffectClass::DurableWrite`, `RecoveryMode::LogicalIdempotencyReceiptReconciliation`, `capabilities: vec![CapabilityRequirement::WatchStateWrite]`, `may_suspend: false`, `shared_action_required: false`, `frozen_inputs_required: true`, `runtime_deadline_required: true`.
   - **Retry Safety & Exactness:**
     - `actions/failure.rs`: include `"watch.skip_item"` in `marker_owned_effect_kind` (sole effect is a digest-fenced, idempotent PostgreSQL status update on `watch_seen_items` inside a lease-fenced transaction; replaying after an interrupted attempt produces the same state or a clean `digest_mismatch` receipt with zero external I/O).
     - `exactness.rs`: map `"watch.skip_item" => StepAccounting::Receipt` (output contains only echoed inputs + skip receipt fields, no new external content).
   - **Sample Runner (`sample/dispatch.rs`):** include `"watch.skip_item"` in `external_step` so scripted sample runs succeed without production fallback.
   - **Authoring Example & Help (`registry/examples.rs`, `registry/help.rs`):** supply a valid `watch.skip_item` example (`item_key: "item-1"`, `content_digest: "sha256:0000...0000"`, `input_schema: true`) and notes documenting change-watcher-only scope, `input_schema` compatibility (including child workflows), digest fencing, and non-error mismatch/not-found receipts.
   - **Existing registry test (`FXC-P03-G1-F4`):** Update `workflow_registry_each_type_validates_dynamic_required_inputs` (`src/application/workflow/registry/runtime_tests.rs`) so `"watch.skip_item"` validates dynamic `"content_digest"` (with invalid value `"not-a-digest"`) against a watcher-compatible `input_schema` (`{"type":"object","properties":{"content_digest":true},"required":["content_digest"]}`).

2. **Compiler Gate (`registry/mod.rs` — "only in workflows a change-watcher can start", revised per `FXC-P03-G1-F4`):**
   - Because `WorkflowDefinition` carries `input_schema` (and no separate `triggers` block), `registry::compile` checks `validate_watch_skip_inputs(&parsed)` whenever any step has `step_type == "watch.skip_item"`:
     - Compiles `parsed.definition.input_schema` via `Schema::compile`.
     - Requires `input.object_possible() == true`.
     - **Recursive root constraint flattening (`FXC-P03-G1-F4`):** Collect all effective root constraint schemas by recursively expanding BOTH local `$ref` pointers AND `allOf` arrays (with bounded recursion depth `<= 32` and cycle guard so `{"allOf": [{"type":"object"}, {"required":["source_message"]}]}` cannot bypass the check; any branch that is `false` or forbids objects fails immediately).
     - Requires at least one of the two item-collection watcher payload shapes (`PerItem` or `Batched`) to be compatible with EVERY flattened root constraint:
       - `PerItem`:
         - Allowed keys: `{watcher_slug, poll_id, polled_at, change_kind, item_key, content_digest, item, item_truncated, diff_summary}`.
         - Emitted non-truncated `added`/`updated` keys (required in `properties` if `additionalProperties` is known-empty without `patternProperties`, per `FXC-P03-G1-F4`): `{watcher_slug, poll_id, polled_at, change_kind, item_key, content_digest, item, diff_summary}`.
         - Type checks (when key is present in `properties`): `string` for `watcher_slug`, `poll_id`, `polled_at`, `change_kind`, `item_key`, `content_digest`; `object` for `diff_summary` (`item` may be any JSON value/object/etc.).
       - `Batched`:
         - Allowed keys: `{watcher_slug, poll_id, polled_at, added, updated, removed, items_truncated, diff_summary}`.
         - Emitted non-truncated keys (required in `properties` if `additionalProperties` is known-empty without `patternProperties`): `{watcher_slug, poll_id, polled_at, added, updated, removed, diff_summary}`.
         - Type checks (when key is present in `properties`): `string` for `watcher_slug`, `poll_id`, `polled_at`; `array` for `added`, `updated`, `removed`; `object` for `diff_summary`.
       - Every `required` top-level key across the flattened root constraints must belong to that mode's allowed key set.
     - On incompatibility, fail compilation with `Diagnostic::at("registry.watch_only", "watch.skip_item requires an input_schema that accepts change-watcher item payloads", &format!("/steps/{id}/type"), ...)`.
   - **Child-workflow (`workflow.call` / `flow.repeat`) contract (`FXC-P03-G1-F4`):** D1.2 applies uniformly to every compiled workflow containing `watch.skip_item`, including child workflows called via `workflow.call` / `flow.repeat` from a batched watcher run. Such child workflows must declare a watcher-compatible `input_schema` (such as `input_schema: true` or an open object schema whose `required` keys are a subset of a watcher item payload — e.g. `required: ["item_key", "content_digest"]` with optional loop-state fields). This is documented in `registry/help.rs` and `docs/workflow-operations.md` and matches D1.3's runtime root climb cleanly.

3. **Runtime Handler, Lease Fencing & Single Shared Skip Helper (`src/application/workflow/watch_skip.rs`, `src/adapters/persistence/workflow/watch_skip.rs`, `change_watchers.rs`, `src/infra/workflow.rs` — revised per `FXC-P03-G1-F2`, `FXC-P03-G1-F3`, `FXC-P03-G1-S1`):**
   - **Single shared skip SQL (`FXC-P03-G1-F2`):** Place ONE transactional helper in `src/adapters/persistence/workflow/change_watchers.rs`:
     ```rust
     pub(super) async fn mark_item_skipped_on(
         tx: &mut Transaction<'_, Postgres>,
         company_id: CompanyId,
         watcher_id: ChangeWatcherId,
         item_key: &str,
         content_digest: [u8; 32],
         skipped_by_run_id: RunId,
     ) -> AppResult<SkipItemOutcome>
     ```
     returning `SkipItemOutcome::{Skipped, DigestMismatch, ItemNotFound}`.
     - Locks the existing row for `(company_id, watcher_id, item_key)` with `SELECT content_digest FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2 AND item_key = $3 FOR UPDATE`.
     - `None` → no write; returns `SkipItemOutcome::ItemNotFound` (never inserts a synthetic row).
     - `Some(existing)` with `existing != content_digest` → no write; returns `SkipItemOutcome::DigestMismatch` (never clobbers a newer digest).
     - `Some(existing)` with `existing == content_digest` → `UPDATE watch_seen_items SET status = 'skipped', skipped_by_run_id = $4, recheck_pending = false, last_seen_at = clock_timestamp() WHERE company_id = $1 AND watcher_id = $2 AND item_key = $3 AND content_digest = $5`; returns `SkipItemOutcome::Skipped` (idempotent across retries).
   - **Remove dead test-only trait method (`FXC-P03-G1-F2`):** Delete `ChangeWatchQueue::mark_item_skipped` from `src/application/workflow/change_watch.rs` (trait + `Arc<T>` forwarder), `src/adapters/persistence/workflow/change_watchers.rs`, and `src/application/workflow/change_watch_worker.rs` (test stub). Update `src/adapters/persistence/workflow/change_watchers_tests.rs` to exercise the production `mark_item_skipped_on` / `watch.skip_item` path with a real run.
   - **Dedicated `WorkflowHandler`:** `WatchSkipRuntime<P: WorkflowWatchSkip>` wired into `ProductionHandler` (`src/infra/workflow.rs`, raising `handlers` array from 6 to 7).
   - **Full lease fencing & watcher resolution (`FXC-P03-G1-F3`, `FXC-P03-G1-S1`):** Persistence runs inside one `WriteBound::within("watch.skip_item", policy, claim.window.expires.min(claim.window.run_deadline))` transaction:
     1. Loads `runtime::facts`, acquires `lease::lock_fence(tx, claim.fence, bound.server_timeout())` → `false` rolls back and returns retryable `watch.lease_lost`.
     2. Calls `lease::live_window(tx, claim.fence, bound.started())` (checking `job.lock_expires_at > clock_timestamp()`, `execution.completed_at IS NULL`, `attempt.status = 'processing'`, and `native_mcp_run_live` for ancestor cancellation/deadline) → `None` rolls back and returns retryable `watch.lease_lost`.
     3. Loads `runtime::frozen_inputs(tx, &facts, claim, &WorkflowStepKind("watch.skip_item".into()))`, validates `item_key` (trimmed non-empty, `<= 256` bytes, no control chars) and parses `content_digest` (`"sha256:<64 lowercase hex>"` → `[u8; 32]`); malformed inputs fail terminally (`watch.invalid_input`).
     4. Resolves the owning `ChangeWatcherId` by climbing `workflow_runs.parent_run_id` up to `chain.parent IS NULL` (depth `< 64`, stopping at `workflow_channel_calls` boundaries), parsing `workflow_admissions.source_key` via `SourceKey::change_watcher(&source_key)` (`v1:["change_watch","<watcher_uuid>","<poll_uuid>"]`), AND verifying in `workflow_change_watchers` that `(company_id, watcher_id)` exists with `diff_mode = 'item_collection'` (`FXC-P03-G1-S1`).
        - Manual, message, schedule, webhook, cross-desk channel-call, and `WholeSnapshotHash` watcher runs fail terminally with `FailureCode("watch.not_watcher_run")` (zero mutation).
     5. Calls `change_watchers::mark_item_skipped_on(tx, scope.company, watcher_id, item_key, digest_bytes, scope.run)`.
     6. Re-checks `lease::live_window(tx, claim.fence, bound.started())` immediately before `End::Commit` (mirroring `history_reader.rs:141`) → `None` rolls back (undoing any `watch_seen_items` write) and returns retryable `watch.lease_lost`.
     7. Maps `SkipItemOutcome` to the step output JSON (`Skipped` → `{skipped: true, item_key, content_digest}`; `DigestMismatch` → `{skipped: false, reason: "digest_mismatch", item_key, content_digest}`; `ItemNotFound` → `{skipped: false, reason: "item_not_found", item_key, content_digest}`).

### D2. `content_digest` in Change-Watcher Workflow Inputs (Revised per `FXC-P03-G1-S2`)

- Add `pub fn format_content_digest(bytes: &[u8; 32]) -> String` (`"sha256:<64 lowercase hex>"`) and `pub fn parse_content_digest(raw: &str) -> Option<[u8; 32]>` in `src/application/workflow/change_diff.rs`.
- **Typed `PerItemChange<'a>` (`FXC-P03-G1-S2`):**
  ```rust
  pub enum PerItemChange<'a> {
      Added(&'a DiffItemChange),
      Updated(&'a DiffItemChange),
      Removed(&'a str),
  }
  ```
  `build_per_item_input(watcher_slug: &str, poll_id: Uuid, polled_at: DateTime<Utc>, change: PerItemChange<'_>) -> Value` takes 4 parameters and enforces by construction that `Added`/`Updated` emit `"content_digest": "sha256:<hex>"` (on both full and truncated payloads) while `Removed` omits `"content_digest"`. Update all 3 call sites in `src/application/workflow/change_watch_worker.rs`.
- **`build_batched_collection_input`:** Each element of `added` and `updated` is `{"item_key": ..., "content_digest": "sha256:<hex>", "item": ...}` (and `{"item_key": ..., "content_digest": "sha256:<hex>"}` in the `items_truncated: true` fallback while staying `<= 64 KiB`). `removed` stays an array of `item_key` strings.
- `triggers_admin/dry_run.rs` automatically surfaces `content_digest` via `build_batched_collection_input`.

### D3. Schema (`skipped_by_run_id`, `recheck_pending`), Separated Touch vs Upsert, Reset Re-Reporting, Inspector UI, and Docs (Revised per `FXC-P03-G1-F1`, `S3`, `S4`)

1. **Init Migration (`migrations/20260817000000_init_schema.sql`):**
   - Add to `public.watch_seen_items`:
     - `skipped_by_run_id uuid`
     - `recheck_pending boolean DEFAULT false NOT NULL`
     - `CONSTRAINT watch_seen_items_skipped_by_run_check CHECK ((status = 'skipped'::text) OR (skipped_by_run_id IS NULL))`
     - `CONSTRAINT watch_seen_items_recheck_pending_check CHECK ((NOT recheck_pending) OR (status = 'seen'::text))`
     - `CONSTRAINT watch_seen_items_skipped_by_run_fk FOREIGN KEY (company_id, skipped_by_run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE SET NULL (skipped_by_run_id)`
   - Reset & migrate `openbot_fxc_p03_author`, regenerate `.sqlx/` via `cargo sqlx prepare -- --all-targets`.
2. **Separated Touch vs Upsert & Diff (`FXC-P03-G1-F1` — `change_watchers.rs`, `change_diff.rs`, `change_watch.rs`, `change_watch_worker.rs`):**
   - Add `pub recheck_pending: bool` to `SeenItemRecord` (loaded in `load_seen_items_for_keys` and `load_all_seen_items_bounded`).
   - In `diff_item_collection`:
     - Treat `Some(prev) if prev.content_digest != item.content_digest || prev.recheck_pending` as `updated` so a reset item is reported again on the next poll (and dry-run preview).
     - Return `touch_keys: Vec<String>` (instead of `touch_items: Vec<SeenItemUpsert>`) for unchanged items.
   - In `BatchedWatchPollCommit`: keep `upsert_items: Vec<SeenItemUpsert>` strictly for newly seeded (`BaselineSeeded`) or newly reported (`added`/`updated`) items, and add `touch_keys: Vec<String>` for unchanged items. In `WatchPollSummaryCommit`: replace `touch_items: Vec<SeenItemUpsert>` with `touch_keys: Vec<String>`.
   - Add `touch_seen_items_on(tx, company_id, watcher_id, keys: &[String])`:
     ```sql
     UPDATE watch_seen_items
     SET last_seen_at = clock_timestamp()
     WHERE company_id = $1 AND watcher_id = $2 AND item_key = ANY($3)
     ```
     Because `touch_seen_items_on` ONLY updates `last_seen_at`, an in-flight unchanged poll commit can NEVER overwrite a concurrent `reset_watcher_skipped_items` (`status = 'seen', skipped_by_run_id = NULL, recheck_pending = true`) OR a concurrent `watch.skip_item` (`status = 'skipped', skipped_by_run_id = run_id`)!
   - Keep the digest-guarded `CASE` on `upsert_seen_items_on` for genuinely seeded/reported items:
     ```sql
     ON CONFLICT (company_id, watcher_id, item_key) DO UPDATE
     SET content_digest = EXCLUDED.content_digest,
         status = CASE
             WHEN watch_seen_items.status = 'skipped'
              AND watch_seen_items.content_digest = EXCLUDED.content_digest
             THEN 'skipped'
             ELSE EXCLUDED.status
         END,
         skipped_by_run_id = CASE
             WHEN watch_seen_items.status = 'skipped'
              AND watch_seen_items.content_digest = EXCLUDED.content_digest
             THEN watch_seen_items.skipped_by_run_id
             ELSE NULL
         END,
         recheck_pending = false,
         last_seen_at = clock_timestamp()
     ```
     Notice that when a reset item (`status = 'seen', recheck_pending = true`) is re-reported on the next poll, `watch_seen_items.status` is `'seen'` (not `'skipped'`), so `upsert_seen_items_on` cleanly sets `status = 'reported', skipped_by_run_id = NULL, recheck_pending = false`. When an item is un-admitted due to `PerItem` `max_runs_per_poll` overflow, it is in neither `upsert_items` nor `touch_keys`, so its `recheck_pending = true` is preserved for the next poll.
3. **Reset Skipped (`triggers_admin/watchers.rs`):**
   - `reset_watcher_skipped_items` executes `UPDATE watch_seen_items SET status = 'seen', skipped_by_run_id = NULL, recheck_pending = true WHERE company_id = $1 AND watcher_id = $2 AND status = 'skipped' [AND item_key = $3]`.
   - Row stays in `watch_seen_items` with `status = 'seen'` and `skipped_by_run_id = NULL`, and the next poll reports the item again and resets `recheck_pending = false`.
4. **Inspector UI (`triggers_admin.rs`, `triggers_admin/inspector.rs`, `pages/triggers/watchers.rs`, `ui_triggers/tests.rs` — `FXC-P03-G1-S4`):**
   - Add `pub skipped_by_run_id: Option<Uuid>` to `WatchSeenItemRow` and select it in `list_watcher_seen_items`.
   - Render a `Skipped by Run` column in the Remembered Items table on `watcher_detail_pane` (5 columns; empty-state `colspan="5"`), linking to `/ui/workflow-runs?company_id={cid}&amp;run_id={run_id}` when present.
   - Update `WatchSeenItemRow` fixture in `src/adapters/http/routes/ui_triggers/tests.rs:283` and verify rendered run-link & escaping.
5. **Docs (`docs/workflow-language-v1.md`, `docs/workflow-operations.md` — `FXC-P03-G1-S4`):**
   - Document `watch.skip_item` in `docs/workflow-language-v1.md` and update the stale `19-name` count to the actual 28-name catalogue.
   - Update `docs/workflow-operations.md` change-watcher section with `content_digest` in `PerItem` and `Batched` inputs, the `watch.skip_item` step contract (including child-workflow `input_schema` rule), `skipped_by_run_id` in the inspector, and **Reset skipped** re-reporting behavior.

## Planned Focused Verification (`FXC-P03-B1`)

- Unit & compiler tests:
  - `watch.skip_item` catalogue registration (`TYPES.len() == 28`), authoring help/example compile, input/output schema validation (including `runtime_tests.rs`), `completion::is_io_kind`, exactness classification (`StepAccounting::Receipt`), `marker_owned_effect_kind` + `retry_safe_without_marker`, sample dispatch.
  - Compiler gate accepts `input_schema: true`, `PerItem` schemas (open or closed with all 8 emitted fields, including custom `item` properties), and `Batched` schemas (open or closed with all 7 emitted fields); rejects message (`required: ["source_message", "message"]`), `allOf`-wrapped non-watcher schemas, closed `PerItem` omitting `item` or `content_digest`, snapshot (`required: ["snapshot_digest"]`), custom-required, and non-object `input_schema` with `registry.watch_only`.
  - `change_diff` tests for `content_digest` (`sha256:<64 hex>`) in `PerItem` (`PerItemChange::Added`/`Updated` vs omitted on `Removed`, full & truncated) and `Batched` (added/updated vs removed, full & truncated), plus `recheck_pending` re-emission.
- Database-backed, Concurrency & E2E tests (against `openbot_fxc_p03_author`):
  - Schema constraint tests (`FXC-P03-G1-S3`): `watch_seen_items_skipped_by_run_check`, `watch_seen_items_recheck_pending_check`, cross-company rejection by `watch_seen_items_skipped_by_run_fk`, and `ON DELETE SET NULL (skipped_by_run_id)` preserving `status = 'skipped'`.
  - Concurrency tests (`FXC-P03-G1-F1`): in-flight unchanged poll commit (`touch_seen_items_on`) preserves BOTH concurrent `reset_watcher_skipped_items` (`status = 'seen', recheck_pending = true`) AND concurrent `watch.skip_item` (`status = 'skipped', skipped_by_run_id = run_id`); expired/cancelled lease fence rolls back `watch.skip_item` with `watch.lease_lost` (`FXC-P03-G1-F3`).
  - Full E2E with real `ChangeWatchWorker` + `WorkflowWorker` (`ProductionHandler` / `WatchSkipRuntime`):
    - `PerItem` watcher fires → workflow executes `watch.skip_item` → `watch_seen_items` becomes `skipped` with `skipped_by_run_id = run_id` → next poll does NOT fire → item content changes → next poll DOES fire and clears `skipped_by_run_id`.
    - `Batched` watcher fires (including a `workflow.call` / `flow.repeat` child run with watcher-compatible `input_schema`) → `watch.skip_item` succeeds and skips only the targeted item.
    - Stale digest mismatch → returns `{ skipped: false, reason: "digest_mismatch", ... }` cleanly (run succeeds, row unchanged).
    - Missing/untracked item → returns `{ skipped: false, reason: "item_not_found", ... }` cleanly (run succeeds, no row created).
    - Non-watcher runs (manual, message, schedule, webhook) AND `WholeSnapshotHash` watcher runs (`FXC-P03-G1-S1`) reaching `watch.skip_item` fail terminally with `watch.not_watcher_run` (zero mutation).
    - Cross-watcher fencing: a run started by watcher A cannot skip an item belonging to watcher B (even with the exact same `item_key` and `content_digest`).
    - Inspector UI & Reset skipped E2E: `/ui/triggers/watchers/{id}` displays the `skipped_by_run_id` link; **Reset skipped** clears `skipped_by_run_id`, sets `status = 'seen'` + `recheck_pending = true`, and the next poll reports the item again.
- Repository gates: `cargo fmt --check`, `git diff HEAD --check`, `cargo sqlx prepare --check -- --all-targets`, `cargo test --locked --offline --test source_modules`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `scripts/workflow-sample-boundary.py`, `scripts/integration-boundary.py`, `scripts/check-integration-docs.py`, `scripts/transport-boundary-check.sh`.
