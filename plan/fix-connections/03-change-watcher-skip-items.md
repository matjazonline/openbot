# Fix connections 03 — Change-watcher item skipping

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed plan, 2026-12-09. Nothing in it is implemented.

Source: finding 03 #18 in `plan/.archive/fix-commits/03-8e73f7f0-external-event-triggers.md`. The user
decided (COORDINATION FC-I2) that code reachable only from tests is wired up through a plan
under `plan/fix-connections/`, not inside the fix phase.

When this plan is done, a workflow run started by a change-watcher can mark the item it was
started for as **skipped**. The watcher then stops reporting that item until its content changes
again. The `/ui/triggers` inspector's skipped counts and its **Reset skipped** buttons then show
and undo something that can actually happen.

## What exists, and what is missing

Already in place:

- **The seen-item state.** `watch_seen_items.status` is `seen`, `reported` or `skipped`. The
  diff engine (`src/application/workflow/change_diff.rs`) keeps a skipped item quiet while its
  content digest is unchanged, and reports it again as `updated` when the content changes.
- **The guarded mutation.** `ChangeWatchQueue::mark_item_skipped(company, watcher, item_key,
  content_digest)` (`src/application/workflow/change_watch.rs`; Postgres in
  `src/adapters/persistence/workflow/change_watchers.rs`) sets `skipped` only while the stored
  digest still matches the digest the caller saw.
- **The inspector.** `/ui/triggers` shows skipped counts, and its routes reset one item or all
  skipped items to `seen` (`reset_watcher_skipped_items`).

Missing (the defect):

- **No producer.** Nothing outside tests calls `mark_item_skipped`. No workflow step, tool or
  output marks an item skipped.
- **No digest in run inputs.** The run inputs built by `build_per_item_input` and
  `build_batched_collection_input` carry the item key and payload, but not the
  `content_digest` the guard needs. A workflow therefore cannot name the version of the item it
  decided to skip.

## Decisions to make first (architecture gate)

1. **The producer:**
   - A workflow step, for example `watch.skip_item`, taking `item_key` and `content_digest`.
   - It applies only to the watcher that started the run: the binding's trigger context names
     the watcher, so a run cannot skip another watcher's items.
   - Decide:
     - the step's name, effect class (a write that needs no approval) and compiler rules;
     - whether it may run in a batched run for several items, or only in per-item runs.
2. **The digest in inputs:**
   - Per-item and batched inputs gain `content_digest` per item, as `sha256:<hex>`, the format
     webhook projections already use.
   - Decide whether removed items carry one (no: a removed item has no content to skip).
3. **Races:**
   - The guard already refuses a skip when the item changed after the run started (digest
     mismatch).
   - Decide what the step returns then (not an error: `skipped: false` with the reason), so
     the workflow can tell.

## Steps

1. **Inputs:** add `content_digest` to the per-item and batched inputs and to the input schema
   the watcher documents. Update the example workflows.
2. **Step:** add the step from decision 1, its registry entry, compiler validation (only in
   workflows a change-watcher can start) and execution through `mark_item_skipped`, fenced to
   the run's own watcher.
3. **UI:** the inspector's skipped rows show which run skipped each item (a new
   `skipped_by_run_id` column on `watch_seen_items`, cleared by a reset).
4. **Docs:** describe skipping in `docs/workflow-operations.md` (Diff-gated change-watchers) and
   in the workflow language reference.

## Verification

- **Unit:** inputs carry the item's digest; the compiler refuses the step in a workflow no
  watcher starts.
- **DB:**
  - a per-item run skips its item, and the next poll with unchanged content reports nothing;
  - with changed content it reports `updated` and clears the skip;
  - a skip with a stale digest returns `skipped: false` and changes nothing;
  - a run cannot skip another watcher's item.
- **End-to-end:** the inspector shows the skipped item with its run, and **Reset skipped**
  makes the next poll report it again.
- **Final gate:** fmt, offline compilation, clippy, migrations on a fresh database, and the
  database-backed suite.
