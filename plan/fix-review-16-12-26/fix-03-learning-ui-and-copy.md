# Fix review 03 — Learning UI, write paths and copy

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `8dfd11f2`, [archived feedback-learning plan](../.archive/feedback-learning/README.md), phases p04 and p06.
Status: proposed, 2026-12-16.

## Outcome

When this phase is done:

- The department Learning tab works on the real department page: writes show their result,
  errors show, the fold panel and recent runs load.
- A background refresh never changes what a manager is about to submit.
- Learning writes are idempotent, validated against the workflow they name, and tested through
  the mounted router.
- Every doc and UI sentence about learning states what the code enforces.

## Findings

### 3.1 The department Learning tab never shows the result of a write (high, CONFIRMED (re-read))

**Where:**
- `src/adapters/http/pages/department_workspace/detail.rs:117-130`: the Learning section renders
  inside `<main id="department-workspace" … hx-sync="#department-workspace:replace">`.
- `src/adapters/http/pages/department_workspace/workspace.js:165-209`: every htmx request whose
  element is inside that root is claimed; `htmx:beforeOnLoad` is cancelled (`preventDefault`,
  which stops htmx's response handling), and a response without `#department-workspace` sets
  "Could not refresh. Retry to load current data."
- `src/adapters/http/pages/learning.rs`: 21 htmx-driven controls (modes, add, edit, retire, pass
  settings, fold link, skills panel `hx-trigger="load"`, recent runs). The forms also inherit
  `hx-sync="…:replace"`, so a tab click aborts an in-flight write.
- `src/adapters/http/routes/learning_tests.rs:940-963`: the browser fixture serves the panel in a
  bare `<main>`, so `scripts/tests/learning-browser.mjs` passes.

**Scenario:** a manager opens `/ui/departments/{id}?tab=learning`, the only production entry
(the schedules page links there too). "Save mode", "Add rule", "Edit", "Retire" and "Save pass
settings" commit on the server, but the section never updates and says "Could not refresh". Cap,
conflict and clearance errors are never shown. The fold link never opens; the skills panel stays
on "Loading…". Retry keeps the textarea's text, and add has no idempotency (3.6), so the rule is
added twice.

**Fix direction:** `workspace.js` claims only requests that target the workspace root (or skips
a section marked as its own boundary). Learning forms set their own `hx-sync`. The browser
protocol loads the real `?tab=learning` page from the fixture producer.

### 3.2 A poll keeps the stale mode on screen but sends the new revision (medium, PLAUSIBLE)

**Where:** `workspace.js:56-58,85-89,218` (morph keeps visible control values on `poll` and
`refresh`, updates hidden inputs); `pages/learning.rs:488` (`expected_revision` hidden input).

**Scenario:** manager A sees Review at revision 3; manager B switches to Auto (revision 4); A's poll
sets the hidden revision to 4 but leaves the select on Review; A saves and silently reverts B. The
revision check of plan 01 B3 never fires.

**Fix direction:** prove it in the real-page browser test (3.1). If it holds: a server-state
control is refreshed with its revision, or the hidden revision is kept while the form is dirty.

### 3.3 The dropped-signal count blames the wrong causes (medium-low, CONFIRMED (traced))

**Where:** `src/adapters/persistence/workflow/learning_steps/gather.rs:146-200` drops a signal
after two deferrals by any non-busy pass (a failed propose step, refused items, the model
ignoring it); `gather.rs:219-233` overwrites the counter every pass. The UI
(`pages/learning.rs:387`) and `docs/learning.md:135` say "pending cap … or expired review
deferrals".

**Fix direction:** count deferrals only for reviews that expired or were cancelled; a failed pass
leaves its signals pending. Keep a cumulative count by reason and fix the copy.

### 3.4 The manual "move orphaned" action is looser than publish (low, CONFIRMED (traced))

**Where:** `src/adapters/persistence/learning/fold.rs:1163-1268` checks only that the target step
exists; publish refuses when the source step still exists (`fold.rs:790-794`). Orphan move and
retire skip the archived-workflow check.

**Fix direction:** one validator shared with the publish path.

### 3.5 Manual step learnings are not checked against the workflow (low-medium, PLAUSIBLE)

**Where:** `src/adapters/persistence/learning/writes.rs:460-490`,
`src/adapters/http/routes/learning/api.rs:291-310`. The teach mark is validated
(`application/workflow/decisions.rs:214`, `validate_teach_against_bundle`); manual adds are not
(step exists, model step, examples only on `ai.classify`/`decision.agent`, label in the label
set). The loader then drops the learning (`learning/practices.rs:243-274`).

**Scenario:** a typo in a step key or label stores an "active" learning that never renders and
takes a cap slot.

**Fix direction:** the manual and apply paths use the teach mark's validator.

### 3.6 Add forms have no idempotency key (low, PLAUSIBLE)

**Where:** `src/adapters/http/routes/learning/ui.rs:255-304,461-507,608-670` and the JSON adds.

**Fix direction:** a `command_key` on add, as decisions and publish have.

### 3.7 The publish preview hides failures (low, PLAUSIBLE)

**Where:** `src/adapters/http/routes/workflows/ui/authoring/editor.rs:56-72`
(`unwrap_or_default` on the overview and layer-skill reads).

**Scenario:** any error drops the "removed steps" block and the publish orphans their learnings
without a warning.

**Fix direction:** show the error and block publish until the preview can be computed.

### 3.8 Retired learnings lists have no bound (low-medium, PLAUSIBLE)

**Where:** `src/adapters/persistence/learning/rows.rs:329-376` (no `LIMIT`); rendered on every
panel, write response and 30-second poll.

**Fix direction:** page the retired list and report how many are hidden.

### 3.9 Layer-skill routes are untested through the router, and a masked warning leaks ids (medium, CONFIRMED (traced))

**Where:**
- No test reaches the 21 routes in `src/adapters/http/routes/layer_skills.rs:49-123`, or the
  revisions, restore, where-used and diff routes, through the mounted router with real auth;
  `src/adapters/http/AGENTS.md` asks for cross-tenant id attempts.
- `src/adapters/persistence/skill/layer_skills.rs:617-640`: a masked step-attach warning hides the
  desk's name but still returns its `channel_id` and `department_id` in the JSON response.

**Fix direction:** mounted-route tests per mutation (owner, manager of another unit, id from
another company, concurrent edit 409). Masked warnings omit ids.

### 3.10 Attachments that can never apply give no warning (low, PLAUSIBLE)

**Where:** `layer_skills.rs:529-550` (attach passes when the person manages the skill's unit,
even if that unit cannot reach the target); only desk-bound step attachments warn (`:569-642`);
moving a skill (`pages/unit_resources.rs:100-141`) or a desk reports agents only.

**Fix direction:** warn on every attach and move that leaves an attachment withheld.

### 3.11 Long feedback is truncated without notice (low, PLAUSIBLE)

**Where:** decision feedback up to 64 KiB (`application/workflow/decisions.rs:279`); the signal
keeps 4 KiB (`workflow/learning_signals.rs:144`), gather 2 KiB (`gather.rs:307`).

**Fix direction:** the teach form says how much becomes a signal, or the API bounds it.

### 3.12 Docs and copy promise more than the code enforces (low, CONFIRMED (re-read))

Each line below is fixed in the phase that fixes its cause, or here if it is copy only:

- `docs/learning.md:14`: layer skills are "changed by the layer's managers; skill revisions are
  always reviewed". The skill's unit managers edit text directly; only pass folds are reviewed.
- `docs/learning.md:39`: "a lead or reviewer approves" (01 finding 1.3).
- `docs/learning.md:45,49`: outsider and public-desk guarantees (01 finding 1.1).
- `docs/learning.md:112,114`: interval and "applies only what that person may" (01, 1.2 and 1.4).
- `docs/learning.md:135`: dropped causes (3.3). `:144`: "who retired it and why" (01 finding 1.10;
  the UI also omits `retired_by`, `pages/learning.rs:239-271`).
- Levels section and fold copy: a fold drops the level (02 finding 2.1) and reaches every
  attachment (02 finding 2.2).
- "A pass with no new signals and nothing fold-due ends without any model call" (02 finding 2.4).
- `src/adapters/http/pages/company_skills.rs:276`: "Added to the prompt of every agent or layer
  given this skill" is false above 8 KiB (listed and read on demand) and when withheld.
- Workflow fold panel: changing the step does not reload its learnings or targets
  (`pages/learning.rs:953-972`).

## Steps

1. **Real-page browser test.** Extend the fixture producer to dump the real department page with
   `?tab=learning`, and the learning browser protocol to drive it: add, error, conflict, fold link,
   poll during an edit. It fails today (3.1); prove or drop 3.2.
2. **Workspace boundary (3.1, 3.2).**
3. **Write paths (3.4–3.6, 3.9).** Shared validators, command keys, mounted-route tests, masked
   ids.
4. **Bounds and errors (3.3, 3.7, 3.8, 3.11).**
5. **Copy (3.10, 3.12).**

## Focused checks

- `scripts/tests/learning-browser.mjs` and `scripts/tests/departments-browser.mjs` against the
  real-page fixtures.
- `cargo test --locked --offline --lib -- learning_ layer_skill` and the new mounted-route tests.
- `python3 scripts/check-integration-docs.py`.

## Results

Not started.
