# Fix review 04 — Blueprint and retention seams

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commits: `8dfd11f2` (feedback-learning) where it meets older features; `a782f1dc` (merge)
and `cb3019de` were checked and are clean.
Status: proposed, 2026-12-16.

## Outcome

When this phase is done:

- A Blueprint preview refuses what its apply refuses for learning-owned rows, and an export
  never carries a department's managed pass.
- Retention metrics and delete paths account for the run trees learning keeps.
- The shared learning analyst is managed from the root, not from whichever department enabled
  learning first.

## Findings

### 4.1 Blueprint preview passes changes that apply then refuses (medium, CONFIRMED (re-read))

**Where:**
- New refusals in writers that Blueprint apply shares:
  - a department's learning-pass schedule cannot be updated, enabled or deleted
    (`src/adapters/persistence/workflow/schedules.rs:71`, applied at `:419`, `:464`, `:639`);
  - a desk in `auto` learning mode cannot become public (init migration, mapped at
    `src/adapters/persistence/channel.rs:787`);
  - a publish refuses model-only steps whose attached step skills exceed 4 KiB
    (`src/adapters/persistence/skill/revisions.rs`, from `definitions.rs` `insert_version`).
- The Blueprint code has no learning awareness (no match for "learning" under
  `src/application/blueprint` or `src/adapters/persistence/blueprint*`). The binding and schedule
  reads export the pass binding and its schedule (`blueprint_bindings.rs:57-112,573-590`); the
  planner emits update and enable for a schedule matched by name (`plan/schedules.rs:83-109`) and
  can change a desk's access (`plan/channels.rs:496`); apply calls the guarded writers
  (`blueprint_apply/schedules.rs:76,94`, `blueprint_apply/channels.rs:156`).

**Scenario:** export a department while learning is on; turn learning off (the pass schedule is
disabled); re-apply the export. The preview shows a clean "enable schedule"; apply fails with
`learning.schedule_managed_by_department` and rolls back. The same happens when a document makes
an `auto` desk public. `src/AGENTS.md` requires "a preview runs the checks its commit will run".

**Also (PLAUSIBLE):** importing that export into another unit would create a learning-review
binding and an enabled schedule that no department's `learning_pass_*` columns track, possibly
written as `template: learning-review` (`blueprint_bindings.rs:282`). With 01 finding 1.2's fix
such a binding can no longer gather, but it would still run and fail every interval.

**Fix direction:** exclude bindings and schedules referenced by `learning_pass_binding_id` /
`learning_pass_schedule_id` from export and planning. Give the planner the desks' learning modes
and step-skill sizes so it refuses with the same codes at preview.

### 4.2 The retention-lag gauge freezes once learning pins a run (low, CONFIRMED (traced))

**Where:** `storage_retention_eligible.sql:53-62` skips run trees referenced by learnings or skill
revisions; `src/adapters/persistence/workflow/storage.rs:190-196` (`oldest_terminal_root`) still
takes `min(finished_at)` over all terminal roots.

**Scenario:** 90 days after the first productive pass,
`workflow_storage_oldest_terminal_root_finished_timestamp_seconds` stops moving. A retention-lag
alert fires forever or means nothing.

**Fix direction:** compute the gauge over eligible roots and report pinned roots as their own
metric. If 02 finding 2.6 stops pinning pass runs, this reduces to a check that the gauge moves.

### 4.3 Retention deletes may scan learning tables under the company lock (low-medium, PLAUSIBLE)

**Where:** `learning_signals` has only partial indexes on `run_id` and `pass_run_id`, which its
cascade and set-null foreign keys cannot use; `learnings` has no index on `(company_id,
pass_run_id)` or `(company_id, decision_id)` (init migration). `retire_on` locks the company row
(`storage_retention.rs:10-17`) and then deletes runs (`:47-50`).

**Fix direction:** `EXPLAIN` the cascade on a populated fixture; add plain foreign-key indexes if
it scans, and record the evidence as `src/adapters/persistence/AGENTS.md` asks.

### 4.4 One department's leads control the analyst every department uses (medium-low, PLAUSIBLE)

**Where:** `src/adapters/persistence/learning/pass.rs:601-651`: the first enabling creates the
company copy of `learning-analyst` homed in that department; later departments reuse it by slug.
Agent management follows the home unit (`agent_management_role`, init migration).

**Scenario:** a lead of department A edits the analyst prompt; department B's next pass uses it,
and in auto mode applies what it proposes (bounded by 01's fixes).

**Fix direction:** home the shared analyst at the root, so only company-level managers change it.
A copy per department is out of scope.

### 4.5 A test helper still compiles the template catalogue per call (low, CONFIRMED (traced))

**Where:** `src/adapters/http/routes/onboarding.rs:579` (test-only), left over by `cb3019de`.

**Fix direction:** use `shipped_catalogue()`.

## Steps

1. **Reproduce 4.1** through the real Blueprint preview and apply, both scenarios. Prove or drop
   the import case. Run the 4.3 `EXPLAIN`.
2. **Blueprint (4.1).** Exclusion and preview checks, with the same error codes as apply.
3. **Retention (4.2, 4.3)**, after 02 finding 2.6 decides what stays pinned.
4. **Analyst home (4.4) and the test helper (4.5).**

## Focused checks

- Blueprint preview/apply tests for both 4.1 scenarios through the mounted routes.
- `cargo test --locked --offline --lib -- blueprint storage_retention learning_pass`.
- `scripts/lease-budget.sh` if 4.3 adds indexes on a hot delete path.

## Results

Not started.
