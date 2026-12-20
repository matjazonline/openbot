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

## Implementation notes

Use the completed 02 tree, including bounded gather, source authorization and fold checks.
Re-run the plausible cases before changing behavior and record any that already pass.
Treat the following as implementation defaults. Paths below are relative to `src/adapters/`
unless qualified.

### 1. Make the real page the browser fixture (3.1, 3.2, 3.12)

1. Extend `http/routes/learning_tests.rs::dump_learning_browser_fixtures`. Use the mounted
   department detail route with the company and `tab=learning`, plus its `part=workspace`
   poll response. Reuse the department fixture setup for authentication and scripts. In
   `scripts/tests/learning-browser.mjs`, distinguish GET URLs and query parameters from
   POSTs. Serve the real shell, workspace controller, htmx and router fragments. Assert the
   workspace root exists and an actual poll completes before trusting the test.
2. In `http/pages/department_workspace/workspace.js`, register an XHR in `requests` only
   when its resolved htmx target is the current workspace root. Only those XHRs increment
   the workspace generation, set busy status or reach the custom response parser. Keep
   root navigation, history, focus, company switch and loss-of-access clearing intact.
   A section swap, nested usage GET or skills load must reach ordinary htmx processing.
3. In `http/pages/learning.rs` override inherited root `hx-sync` on writes, including forms
   returned after a swap. Use a form-local policy such as `this:drop` for repeated submits.
   Isolate nested reads too. A tab change must not abort a committed write. Prevent an
   older poll from replacing a newer successful section. A late response must not restore a
   detached section after navigation. Exercise each order with delayed responses.
4. Morph a pristine mode and its hidden revision together. For a dirty form preserve the
   user's editable values and original revision together, keyed by stable form and scope.
   Preserve an add key across retries and background refresh. Drop local state when the
   resource, permission or option disappears. Continue refreshing protected rows and
   warnings. Never preserve a whole authorized subtree just to keep a draft.
5. Drive Review at revision 3 → a second manager saves Auto at 4 → poll → submit. Inspect
   the actual POST. A clean form shows Auto/4. A dirty form submits its edit against 3 and
   shows a conflict. Assert the second manager's change survives. Include a focused but
   pristine control, unsaved text, mode and pass settings, add/edit/retire, inline cap and
   clearance errors, recent runs and the skills load. Verify the database as well as the
   fragment for mutations through the mounted router.
6. On workflow fold step change reload `ui_workflow_fold_form` with company and step key.
   Replace the scope's learnings, eligible targets, revision IDs and checkboxes together.
   Test two steps with disjoint choices and a rapid switch. A delayed response for the old
   step must not supply operands for the new one.

### 2. Make a manual add one durable command (3.6)

Follow `http/routes/learning/{ui,api}.rs` through the add input and use case to
`persistence/learning/writes.rs::add_manual`. Cover department, desk and workflow step,
including JSON clients, fixtures and examples. Reuse the command-key parser and canonical
fingerprinting conventions of decisions/publish. Generate a fresh hidden key when rendering
a new add form. Require a caller key for JSON. Rotate after success or a deliberate new add.
A lost response must be retriable with the same key.

- Store an immutable command identity and result in the add transaction. A narrow receipt
  keyed by company, actor and command key can point to the created learning. Fingerprint
  normalized typed scope (including step key), kind, text, label and level. Use a unique
  database constraint and the existing scope locks to settle races. Avoid a check followed
  by an unguarded insert. Keep the receipt and learning atomic, including cap failures.
- Authenticate and recheck current authority before returning a replay. Resolve an exact
  replay before checking spare capacity, since the first commit may have filled the last
  slot. Same key with changed scope or payload conflicts. Fresh keys permit intentional
  identical entries subject to caps. Return a current authorized projection of the original
  result. A retry after retirement must never reactivate it.
- Run two independent requests with one key and one free slot. Assert one row, one receipt
  and the same result ID. Repeat with conflicting text, another scope, malformed or missing
  key, lost response and revoked access. Check JSON status and the UI's inline error
  fragment separately (`inline_error_message` renders several errors as HTML).

### 3. Share workflow validation and protect publication (3.4, 3.5, 3.7)

- Extract the step/label rule behind `src/application/workflow/decisions.rs` functions
  `model_step_teach_options` and `validate_teach_against_bundle`. Keep teaching's feedback
  requirement local. Rules require an existing model step. Examples require a classifier
  or decision agent and a declared finite label. Validate adds, supersedes and pass changes
  before retiring a row or consuming a cap slot. Return a validation error to a manual
  caller and a per-item refusal to apply. Check unknown step, non-model step, wrong kind,
  stale label and a valid example that actually renders.
- Resolve version identity explicitly. Teaching uses the run's pinned bundle, manual/pass
  changes use the current target metadata from 02, publish uses its candidate, and manual
  orphan operations use the latest published source. Recheck identity under the write lock.
  In `persistence/learning/fold.rs` share the rules with `apply_publish_practice_moves_on`.
  Reject archived workflows for both actions and moves from a still-present model step.
  Preserve the distinct retirement of obsolete examples on retained steps. Recheck target
  labels, combined capacity, clearance and older bound classifier limits before mutation.
- In `http/routes/workflows/ui/authoring/editor.rs::editor_body`, stop converting overview
  and skill failures into empty inputs to `analyze_disappearing_practices`. Distinguish an
  unavailable dependency from a successful empty result. Show the failure and a retry path.
  Check `publish` independently so a stale form cannot bypass a failed read. Preserve
  expected revision and publish command replay. Fail each dependency separately and assert
  no publication or move. Then recover and preview the real disappearing rows.

### 4. Correct lifecycle counts and bound history (3.3, 3.8, 3.11)

- In `workflow/learning_steps/gather.rs` under persistence, classify a previous claim from
  its managed decision and linked `workflow_waits` row for the same company and pass.
  Only an expired or cancelled **review** earns a deferral. A failed proposal, ignored or
  refused signal, explicit human decline or cancellation before review cannot simulate an
  expiry. Preserve the refusal requeue policy from 01. At the second qualifying deferral
  transition to dropped with `handled_at`. Only the winning locked transition increments
  the counter. Replay and a competing pass cannot double charge it.
- Split cumulative cap drops at `learning_signals.rs::reserve_pending_on` from review
  deferral drops. Keep last-pass skipped-above-level separate. Update the init schema,
  settings reads, API, page and docs together. Change the existing deferral test that
  manually marks two runs failed into a failure regression. Add real review expiry and
  cancellation, a submit/expiry race and a later quiet pass that preserves both totals.
- In `learning/rows.rs` separate all active rows needed for validation and fold selection
  from a bounded retired query for each scope. Filter by authority before paging and
  counting. Order retired rows by `(retired_at, id)` descending, return a stable next
  cursor and report remaining visible rows. Exercise equal timestamps, a second page,
  restricted rows, polling and the response after a write. Keep 02 source checks on
  every page. Fetch source metadata only for the rows returned.
- Keep the feedback field's existing contract. Tell reviewers how much becomes signal text
  (up to 4,096 UTF-8 bytes) and what reaches the analyst (up to 2,048, possibly less after
  02 budgeting). Distinguish the separate teach note. Confirm multibyte boundary behavior.

### 5. Exercise access and copy through mounted routes (3.9, 3.10, 3.12)

Inventory current handlers in `http/routes/layer_skills.rs::router_for` and the skill library.
Cover list, attach, reorder/move and detach for all three scopes through UI and API, plus
history, diff, restore and where-used. Use real auth and same-origin forms. Exercise owner,
unrelated manager, foreign-company IDs and stale revisions or ordering. Check a 409 where
the API exposes a conflict, visible UI feedback and zero unauthorized database changes.

Use the same reach direction as preparation when predicting withheld attachments on attach,
skill move or desk move. Include currently bound desks for step skills. Construct a restricted
warning before serialization so the inaccessible names **and IDs** are absent in JSON, HTML,
data attributes and links. Verify a visible control case. Compare every 3.12 sentence against
the final writers and projections, including direct edits, approval, activation interval,
retirement actor and reason, inline versus on-demand skills, withholding and quiet passes.
Keep already corrected copy when its behavior still matches.

## Focused checks

With `TEST_DATABASE_URL` pointing to the owned p03 database, export fresh router responses
before running Node. The department filter also matches the live fixture producer. Expect
four ignored fixture tests to run. Use the same shell for both commands.

```sh
export LEARNING_BROWSER_FIXTURES="$(mktemp -d)"
export DEPARTMENT_BROWSER_FIXTURES="$(mktemp -d)"
cargo test --locked --offline --lib -- --ignored dump_learning_browser_fixtures dump_learning_publish_browser_fixtures department_workspace_export_browser_fixtures --test-threads=1
node --test scripts/tests/learning-browser.mjs scripts/tests/departments-browser.mjs
```

Run `cargo test --locked --offline --lib -- learning_ layer_skill department_workspace`,
the new mounted-route and publish tests, `scripts/transport-boundary-check.sh` and
`python3 scripts/check-integration-docs.py`. Check the browser output for skipped cases.

## Results

The production department detail handler generated the pre-fix full Learning page and its
workspace fragments on a separate test database. Chromium verified that the mode POST
arrived, while the returned fragment failed
to replace the section. A real workspace refresh set the hidden revision to 2 while a
focused pristine control still displayed Review. The dirty form likewise posted revision 2
with its Review draft and reason instead of sending revision 1. The pre-fix navigation test
lost the POST response when the user switched tabs. A separate delayed-poll replay also
could not see the successful add response.

The workspace now handles requests to its own root and lets htmx handle nested section
responses. Section exchanges and polls use separate synchronization. Forms carry dirty
values and the revision they were edited against, and workspace refreshes preserve the
add key. A temporary Chromium run using the real pre-fix fixture responses with the
corrected controller and synchronization attributes passed all five department cases.
This isolates the controller signal. Fresh fixtures from the final Rust build are required
before counting it as end-to-end verification.

Manual adds reserve durable receipts under the company and scope locks. The matching
receipt is checked after authority and before caps. Workflow writers and reviewer teaching
share model-step and label validation, and orphan operations use a published source. The
workflow editor shows a refusal when it cannot read the practices it needs for preview and
checks the same dependencies before a UI publish. The review deferral count now uses
unsubmitted expired or cancelled managed reviews, and history uses authority-filtered
keyset pages. Layer attachment warnings omit restricted desk identifiers.

The initial offline `cargo check --locked --offline --tests` passed before the final
channel move integration. The updated init migration applied to the owned UTF-8 test
database `openbot_fr16_p03_author_verify`. The current Rust test build, fresh Chromium
fixtures, targeted database cases and repository checks are pending.

The next test build ran seven focused cases. Six passed, including real simultaneous add
requests for the last slot, the existing review submission/expiry race and expiry followed
by cancellation on the managed workflow. The new history case exposed a negative remaining
count on the last page. The count now subtracts the number of items actually returned.

The broader snapshot check had 242 passes, eight failures and five ignored cases. One
failure was the history count. The other seven were fixtures that wrote rules to missing
or non-model steps, or examples with labels the workflow had never declared. Those test
inputs now describe real model steps and labels, or seed historical rows explicitly when
the case exercises old rows. The model-only example case checks both rejection of a new
invalid write and isolation of a historical row. The worktree is still under verification.

Four fixture producers ran on the compiled candidate. The combined Chromium request
protocols reported 38 passes and one failure. The only failure was the same history count
on the write response. The pristine and dirty revision checks passed, as did each delayed
response test and the wider department workspace and building cases. The final rerun also
covers settings, edit, recent use, inline refusal and switching fold steps.

The corrected focused invocation passed ten cases in 32 s on
`openbot_fr16_p03_author_verify` under the network guard. It included both history pages
at equal timestamps, the single-slot command replay, real-session layer mutations,
competing skill restores, publication with each preview dependency missing, and publication
replay during dependency failure. The failed-pass and two genuine managed-review deferral
cases passed. The room timeline case passed when checked against the persisted omission
status of every message. The expanded fixture and broad replays are still running.

The broad replay finished with 252 passes, one failure and five ignored tests. The
remaining authority fixture still used a step and label absent from its definition.
It now uses the declared `route` step and `billing` label. The expanded Chromium
replay reported 40 passes and one failure. The fold fixture exported its Alpha
page before adding Beta and Gamma, so the selector could not send the interleaved
requests. The fixture producer now populates all three steps before exporting
any page. Both corrections are queued for replay.

The revised authority fixture passed in the Phase 04 focused binary. Four
fresh fixture producers passed. Chromium reported 39 passes and two failures:
the fold test used a fieldset assertion that reported enabled despite the
native `disabled` attribute, and a live Building SSE test timed out. The
fold test now asserts the native attribute, advances to Gamma while Beta is
held, and submits only Gamma's operands. Its one-test Chromium replay passed.
The Building SSE test also passed on isolated replay against the same fixtures.

The final Learning Chromium file passed all nine tests with no skips.
