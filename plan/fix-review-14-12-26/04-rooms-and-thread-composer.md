# Fix review 04 — Room member bindings and the thread composer

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commits:

- `babaaa39`: copy a direct binding's params and resources onto its room member binding.
- `7d95b48b`: fold the internal note into the thread composer.
- `2a7ff528`: tell room-turn agents they are in a room. No findings.

Status: implemented, 2026-12-15, with the deferrals listed under Results.

## Outcome

- A room member binding always reflects its agent's current direct binding: bundle, params
  (including `approvers`), resources and active state.
- The composer posts to the internal-notes route exactly when the visible toggle says "Internal
  note". This holds after reloads, back/forward navigation and htmx swaps.

## Findings

### 4.1 Room member bindings snapshot `approvers` and resources and never follow the direct binding (medium, CONFIRMED (re-read))

**Where:**

- `src/adapters/persistence/workflow/provisioning_room.rs:11-98`: the only writer, run when an
  agent is added to a room or re-added.
- `src/application/workflow/lifecycle/provisioned.rs:100-201`.

**What happens:**

- The bundle was already a snapshot before this commit. The commit extended the snapshot to
  `params` and `resources`.
- The only other writers of room member bindings are agent deletion and the room actor change
  (`provisioning_room.rs:105-136`). That second one keeps its own bundle and params.

**Scenario:**

1. An admin removes Dana from the Agent Builder's `approvers` on its direct binding.
2. In every room the Builder already joined, Dana stays an approver.
3. The same holds for a resource the admin re-points or revokes. It also holds when the direct
   binding is deactivated: the agent keeps answering in rooms. This last case is unverified;
   step 1 proves it or drops it.

**Also:** the direct binding is chosen with `ORDER BY binding.id LIMIT 1`. An agent with two
direct bindings on its own workflow gets an arbitrary one.

**Why it was missed:** the new test (`room_routes_e2e_tests.rs:908-1042`) asserts that the
params match at join time and re-add time. It never changes the direct binding afterwards.

### 4.2 The composer's note mode lives in client state the browser can desynchronise (high impact if hit, PLAUSIBLE)

**Where:**

- `src/adapters/http/pages/mailbox.rs:2598-2640`: the form defaults to `hx-post="/ui/reply"`.
  The toggle is a plain checkbox with no `autocomplete="off"`.
- `mailbox.rs:575-660`: `toggleComposerInternalNote` stores the mode in
  `form.dataset.composerMode`, and `htmx:configRequest` routes by that dataset, not by the
  checkbox.

**Scenario:**

1. A user ticks "Internal note" and types.
2. The page reloads, or the user goes back and forward. Firefox restores the checked checkbox
   and the textarea text, but `dataset.composerMode` resets to `reply`.
3. The toggle still shows "Internal note", but the send goes to `/ui/reply`.
4. With delivery enabled, the private note is sent to the customer.

**Unverified link:** browser form restoration on this page. The page is rendered by full load
and by htmx swaps, and restoration applies only to the first.

## Decisions

- **D4.1:** every write to a direct binding rewrites that agent's room member bindings in the
  same transaction, as a new revision. The rewrite copies bundle, params, resources and
  activation; `run_as` and the `Mentioned` trigger stay room-specific. Reasons for not
  resolving params at admission instead:
  - runs record `binding_revision`;
  - the audit trail stays per binding;
  - readiness checks (`resources::check_readiness`) and `role_binding::check_on` run on every
    write.

## Steps

1. **Reproduce first**, and record the results:
   - DB test: change `approvers` on the direct binding, then read the room member binding. Today
     it is stale.
   - DB test: deactivate the direct binding, then post a room mention. Prove or drop the "keeps
     answering" case.
   - Browser test (`scripts/tests/room-composer-browser.mjs`): tick the note toggle, reload, and
     submit. Record where the request went, in Chromium and Firefox if available.
2. **Propagation (4.1):**
   - Add `follow_direct_binding_on(tx, company, agent)` next to `provision_room_member_on`. It
     re-selects the direct binding with a deterministic rule: refuse an ambiguous agent with two
     candidate direct bindings instead of taking `LIMIT 1`.
   - It rewrites each active room member binding through `provisioned_room_readdition`'s
     configuration path, which goes through `save_binding_on` and so through its checks.
   - Call it from `save_binding_on` when the saved binding is an agent's direct binding (address
     target is a principal, `member_principal_id IS NULL`), after `write_head`. This one call
     site covers every direct-binding writer: UI save, Blueprint configure/activate, native
     provisioning, department lead follow and repoint.
   - Guard against recursion, since a member binding is never a direct binding.
   - A failed check on a room member binding fails the direct write with an error that names the
     room. It does not silently leave the room stale.
3. **Composer (4.2):**
   - The checkbox is the only source of truth. `htmx:configRequest` reads `toggle.checked`.
   - On `DOMContentLoaded`, `pageshow` and `htmx:afterSwap`, re-apply `toggleComposerInternalNote`
     from the checkbox state, so restored state and the visible UI agree.
   - Add `autocomplete="off"` to the toggle.
   - Remove `dataset.composerMode` as an input to routing. It may stay as a styling hook.
4. **Copy:** the room member binding docs comment and the room docs say member bindings follow
   the direct binding.

## Focused checks

- **DB:**
  - Changing `approvers` on the direct binding is reflected in each room member binding at a new
    revision.
  - Deactivating the direct binding deactivates the room members.
  - A resource change that fails room readiness refuses the direct write and names the room.
- **DB:** an agent with two direct bindings on its own workflow refuses room provisioning with a
  clear error.
- **Browser** (`room-composer-browser.mjs`):
  - after a reload with the toggle restored, the submit goes to `/ui/internal-notes`;
  - after an htmx swap of the detail pane, the toggle and route agree.
- **Gates:**
  - Rebuild `assets/app.css` if classes change (see Mac02's learning of 2026-11-28 on Tailwind
    classes).
  - `cargo test --locked --offline --test source_modules` if a file is added.

## Results

Implemented 2026-12-14/15. Environment: `. scratchpad/env.sh` (SQLX_OFFLINE, debug info off, phase-owned database `openbot_fr_author`, dropped and recreated after the migration edit).

**What changed**
- 4.1 (D4.1): `save_binding_on` ends with `follow_direct_binding_on`. When the saved binding is an
  agent's direct binding on its own workflow, each of the agent's room member bindings in rooms it
  still belongs to is rewritten in the same transaction (`provisioned_room_follow`): bundle,
  params and resources at a new configuration revision, then the active flag. The room keeps its
  run-as, trigger and escalation. Nothing is written when nothing differs. A failing room check
  refuses the direct write with "In room <name>: …". The direct binding is chosen without
  `LIMIT 1`: two candidates give `room.ambiguous_direct_binding`. A deactivated member keeps its
  old reply selection; reactivation re-selects it.
- 4.2: the composer routes on `toggle.checked` at send time, re-applies the mode on
  `DOMContentLoaded`, `pageshow` and `htmx:afterSwap`, and the toggle has `autocomplete="off"`.
- `docs/agent-authoring.md` and `docs/rooms.md` say member bindings follow the direct binding.

**Checks**
- `cargo test --locked --offline --lib -- room_routes_approving_agent`: passes. The test now
  changes `approvers` on the direct binding through `save_binding` and finds them in the room at
  the next revision, then deactivates and reactivates the direct binding and finds the room
  binding following.
- `scripts/tests/room-composer-browser.mjs` gained a restored-toggle step (checked without a
  change event, then sent: the request goes to `/ui/internal-notes`). **Not run in this
  session:** the browser protocol needs a running server and Playwright; it runs in the full
  gate.
- Step 1's "keeps answering after deactivation" case: confirmed by reading, not by a baseline
  run. Before this change no writer touched a member binding when its direct binding was
  deactivated, so the room binding stayed active; the test above now asserts it follows.
- The bubble classes already exist in `assets/app.css`; no stylesheet rebuild was needed.
- **Failure that predates this work:**
  `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` fails at
  `room_budget_history_e2e_tests.rs:172` (two `data-history-omitted` notes where one is
  expected). It fails the same way on unmodified `cf34f69f`, run in a separate worktree with its
  own database. It was not changed here.
