# Phase `p03` Handoff

- **Phase:** `p03` (`plan/fix-connections/03-change-watcher-skip-items.md`)
- **Current Gate / Batch:** `FXC-P03-B1` — Round 1 (`FXC-P03-B1-R1`) — **ACCEPTED & CLOSED**
- **Status:** `CLOSED` (Reviewer B `b7e7aa34-9c67-4826-b5f7-68e033d59ce7` PASS & killed)
- **Frozen Snapshot Digest (`snapshot.sh`):** `cd9e4b88b0c36d43a41f4476ddee46f22c0e395da779cf4e012a9d0a6302a80c` (exclusions: `plan/fix-connections/phases/p03/docs`, `plan/fix-connections/COORDINATION.md`)
- **Evidence Manifest:** `plan/fix-connections/phases/p03/docs/logs/FXC-P03-B1-R1.evidence.json`
- **Owned Databases:** `openbot_fxc_p03_author` (Author A), `openbot_fxc_p03_review` (Reviewer B — reset & migrate before DB verification so `watch_seen_items.skipped_by_run_id` and `recheck_pending` are present!)
- **Reviewer B:** `b7e7aa34-9c67-4826-b5f7-68e033d59ce7` (fallback `gemini-4-neon-high`, authorized by `agy usage --json` on `2026-12-14`)

## Summary of Changes (`FXC-P03-B1-R1`)

### D1. `watch.skip_item` Step Catalogue, Compiler Gate, and Runtime Fencing
- Added `"watch.skip_item"` to `registry::TYPES` (27 → 28) in `src/application/workflow/registry/mod.rs`, `families.rs`, `metadata.rs` (`EffectClass::DurableWrite`, `CapabilityRequirement::WatchStateWrite`), `examples.rs`, `help.rs`, `tests.rs`, `runtime_tests.rs`.
- Added static compiler gate in `src/application/workflow/registry/watch.rs` (`validate_watch_skip_inputs`), recursively expanding `$ref`, `allOf`, `anyOf`/`oneOf` to accept `PerItem` (all 8 emitted fields when closed) or `Batched` (all 7 emitted fields when closed) `ItemCollection` schemas and rejecting non-watcher schemas with `registry.watch_only`.
- Registered `"watch.skip_item"` in `completion::is_io_kind` (`src/application/workflow/completion.rs`), `actions/failure.rs` (`marker_owned_effect_kind`), `exactness.rs` (`StepAccounting::Receipt`) + `exactness_tests.rs`, and `sample/dispatch.rs`.
- Implemented `WatchSkipRuntime` (`src/application/workflow/watch_skip.rs`) and its PostgreSQL adapter (`src/adapters/persistence/workflow/watch_skip.rs`), wired into `ProductionHandler` (`src/infra/workflow.rs`):
  - Full `WriteBound::within` + `lease::lock_fence` + double `lease::live_window` checks (after `lock_fence` and immediately before commit) returning retryable `watch.lease_lost` on fence loss.
  - Root-run `parent_run_id` climb stopping at `workflow_channel_calls` boundaries + `SourceKey::change_watcher` (`src/adapters/persistence/workflow/admission_binding.rs`) + `workflow_change_watchers.diff_mode = 'item_collection'` verification (`watch.not_watcher_run` for non-watcher and `WholeSnapshotHash` runs).
  - Delegates to the single shared transactional helper `change_watchers::mark_item_skipped_on` (`src/adapters/persistence/workflow/change_watchers.rs`); removed the dead test-only `ChangeWatchQueue::mark_item_skipped` trait method, `Arc<T>` forwarder, and mock impl (`change_watch.rs`, `change_watch_worker.rs`, `change_watchers.rs`), updating `change_watchers_tests.rs`.

### D2. `content_digest` in Change-Watcher Workflow Inputs
- Added `PerItemChange<'a>`, `format_content_digest`, and `parse_content_digest` in `src/application/workflow/change_diff.rs`.
- Emitted `"content_digest": "sha256:<64 lowercase hex>"` on `added`/`updated` items (including truncated fallbacks) and omitted on `removed` items in `build_per_item_input` and `build_batched_collection_input`; updated `change_watch_worker.rs`.

### D3. Schema, Concurrency-Safe Touch/Upsert, Reset Re-Reporting, Inspector UI, and Docs
- Updated `migrations/20260817000000_init_schema.sql` (`watch_seen_items.skipped_by_run_id`, `recheck_pending`, `watch_seen_items_skipped_by_run_check`, `watch_seen_items_recheck_pending_check`, `watch_seen_items_skipped_by_run_fk` with `ON DELETE SET NULL (skipped_by_run_id)`) and regenerated `.sqlx/`.
- Decoupled unchanged-item touches (`touch_seen_items_on`, updating ONLY `last_seen_at`) via `touch_keys: Vec<String>` across `change_diff.rs`, `change_watch.rs`, `change_watch_worker.rs`, `change_watchers.rs`, and `blueprint_watcher_reseed_tests.rs`, while retaining the digest-guarded `CASE` on `upsert_seen_items_on`.
- Updated `reset_watcher_skipped_items` (`src/adapters/persistence/workflow/triggers_admin/watchers.rs`) to set `status = 'seen', skipped_by_run_id = NULL, recheck_pending = true`, and updated `diff_item_collection` to re-emit `recheck_pending` items on the next poll.
- Added `skipped_by_run_id: Option<Uuid>` to `WatchSeenItemRow` (`triggers_admin.rs`, `triggers_admin/inspector.rs`), rendered the `Skipped by Run` column linking to `/ui/workflow-runs?company_id=...&amp;run_id=...` in `src/adapters/http/pages/triggers/watchers.rs`, and updated `ui_triggers/tests.rs`.
- Added comprehensive E2E, concurrency, lease-fence, and schema-constraint tests in `src/adapters/persistence/workflow/watch_skip_tests.rs` (mounted in `tests.rs`).
- Updated `docs/workflow-language-v1.md` (added `watch.skip_item` and updated catalogue count to 28) and `docs/workflow-operations.md`.

## Verification Summary (All Passed on Frozen Artifact)
- Focused tests (71/71 PASS): `logs/b1-r1-tests.txt`
- Boundaries + fmt + diff check (PASS): `logs/b1-r1-boundaries.txt`
- `cargo sqlx prepare --check -- --all-targets` (PASS): `logs/b1-r1-sqlx.txt`
- `cargo test --locked --offline --test source_modules` (8/8 PASS): `logs/b1-r1-source-modules.txt`
- `cargo clippy --locked --offline --all-targets -- -D warnings` (PASS, 0 warnings): `logs/b1-r1-clippy.txt`

Please verify the frozen snapshot digest, evidence manifest, code, and tests (against freshly reset & migrated `openbot_fxc_p03_review`), and record the `FXC-P03-B1-R1` verdict in `plan/fix-connections/phases/p03/docs/REVIEW.md`.
