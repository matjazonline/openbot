# UI department workspace on main (phase ws2) — handoff

## Current state and next action

**B1–B5 are integrated: commit `b1540d4b`, pushed to `origin main` on 2026-11-29.**

| Batch | Accepted round | Digest |
| --- | --- | --- |
| B1 | R4 | `e23ad85b…` |
| B2 | R2 | `d33f419a…` |
| B3 | R2 | `4b77fbdb…c974` |
| B4 | R2 | `503fda21…7486` |
| B5 | R1 | `d1c8e7b2…7db7` |
| B6 | R1 | `82992b78…4d5c` |
| B7 | R1 | `fd968c66…8c94` |

**B6 and B7 are accepted in phase and pushed to main (2026-11-29).** B6 (`82992b78…4d5c`) adds escalation links for non-admin managers. B7 (`fd968c66…8c94`) adds the goal filter to the run-list bind-order model.

**B9 and B10 are accepted in phase (2026-11-30) and integrated: pushed to main as `ce466f17` on
2026-12-01 at the user's instruction, with the database suite and stack budget still red from load
timeouts (TASK.md "Idle-machine rerun").**

- **B9 (Doop stage):** B9-R1/R2 PASS.
- **B10 (worker chains a run's steps):** R2 PASS, R3 PASS; `UI-DEP-WS2-B10-F3` closed as not caused
  by B10 (alternating A/B under load, `logs/b10-r3-load/`).
- **Red gates, owed on a quiet machine:** database suite (7 load-sensitive failures,
  `logs/b10-r3-suites.txt`) and stack budget (`logs/b10-full-check.txt` failed on a timeout; rerun
  stopped). Check `uptime` and other cargo processes before rerunning.
- **Quiet-machine rerun (2026-12-01): both gates red again** (suite 9, stack 7 failures, all
  timeouts; load rose to 11–17 when other sessions' `company_access` tests resumed;
  `logs/b10-quiet-gates.txt`). The Doop document tests alone under load 12–18 failed 12/38
  (`logs/b10-r4-doop-documents-under-load.txt`).
- **B11 (2026-12-01, user "yes"): a step survives a renewal that is not confirmed while its
  confirmed lease still holds.** Gate G1 PASS at D1 r2; review R2 PASS at digest `75b8468b…`;
  accepted in phase for AC1–AC5, uncommitted on top of `51b379f3`. AC6 (full gates) ran red under
  load 10–51 from other sessions: suite 3 and stack 8 failures, all test wall-clock budgets. No step
  was interrupted, and 16 unconfirmed renewals were all tolerated (TASK.md "B11 review result and
  full gates"). Pushed to main as `dccbe6a1` on 2026-12-01 at the user's instruction ("push to main"), with AC6 red from load.
- **Quiet-machine full `scripts/check.sh` rerun (2026-12-03): AC6 PASS (44/45 gates green on first pass; 1 browser test flake fixed and re-verified).**
  - Database-backed test suite (isolated network): **PASS** (`5,266 passed, 0 failed, 33 ignored` in 2196 s).
  - Stack budget (2048 KiB): **PASS** (`5,266 passed, 0 failed, 33 ignored` in 2185 s).
  - Lease budget (310 s), Knowledge (349 s), Memory (all 6 gates), Attribution (all 3 gates), and Managed Doop (733 s): **PASS**.
  - Only failure was a race in `scripts/tests/workflow-agent-picker-browser.mjs` (clicking `Use reviewer` before HTMX finished `htmx:afterSettle` after `selectOption`/`Refresh choices`). Fixed to wait for `htmx:afterSettle` and no active `.htmx-added`/`.htmx-settling`/`.htmx-request` nodes; passed 10/10 consecutive runs and in the browser protocol rerun.
- **Idle-machine rerun (2026-12-01): red again** (suite 7 failures in 3555 s, stack 7 in 3742 s;
  `logs/b10-idle-gates.txt`). The full suite passed the Doop agent tests only at normal speed
  (`b10-full-check`, 2327 s). Next: a gated batch making lease renewal tolerate one missed bound,
  if the user wants these gates green on a shared machine.
- **Digest** `f98a36563ca33dd1c1ccb3b92dd12922dd0c0749e39d1d6dcd89e960f88ff788` (accepted artifact).
- **Follow-up outside this batch:** an I/O step outliving its first heartbeat is interrupted when one
  renewal misses its 2.5 s bound (TASK.md "F3 investigation").
- **Do not apply** `$S/doop-pending.patch` (rejected trial).
- **User instruction in force:** push to main when everything is resolved; merges of main go through
  a Fable/xhigh sub-agent; commits end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- **Reviewer B** is agent `a32196d23139f48ce` (Fable/medium); idle, no request pending.
- **Local resources** (session scratchpad `env/`): Postgres 18 cluster on 55432 (`env/pg`), colima
  VM `ui-dep-ws2`, `TMPDIR=/Users/mac02/.cache/ws2-check`, `tmp/attribution-contract-env`,
  `services/attribution/browser/node_modules`. Leave `openbot-plan04` and
  `as-attribution-integration` colima profiles alone.
  Still running at the stop: the cluster (databases `openbot_b10`, `openbot_b9_doop`,
  `openbot_b8_profile`, and 13 `open_bots_own_*` left by the stopped suite) and colima `ui-dep-ws2`.
  The env script `env/check-env.sh` is in the session scratchpad; a new session needs its own.

- **Cleaned up on 2026-11-29.**
  - The superseded worktree `ui-departments` and its branch are deleted. The branch tip
    `2df562d6` is on main.
  - Backups are in the session scratchpad (`ui-departments-superseded.diff`,
    `ui-departments-superseded-untracked.tgz`).
  - The `…_20261116` databases are dropped. The `/tmp` cluster and the baseline worktree were
    already gone.
- **AC9.** `scripts/check.sh` ran twice in B8 (logs `b8-full-check.txt`, `b8-r1-full-check-rerun.txt`):
  formatting, offline compilation, migrations and the database suite (5241 passed, 0 failed) pass.
  It is not fully green until the Doop stage closes; run it again after that.

Reviewer B is agent `a32196d23139f48ce`.

- `npm ci` was run in this worktree (`node_modules/`, gitignored). Use Node 24. The browser
  fixture export is in the session scratchpad at `dw-fixtures/`.

- Worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`
  (B1–B5 committed as `b1540d4b`, pushed to main). Backups of the
  pre-merge state are `ws2-tracked.patch`, `ws2-tracked-files.tgz` and `ws2-untracked.tgz` in the
  session scratchpad
  `/private/tmp/claude-501/-Users-mac02-orca-workspaces-openbot-ui-departments-2/4cbf4ef6-8d0f-4a46-8db3-7faf1c05e1e5/scratchpad/`.
- DBs `ui_department_ws2_schema` and `_test` were recreated empty on 2026-11-28 (the init schema
  changed).
- Coordination is at r3 with no notices. Before each batch, fetch origin and integrate main.
  Authorized: root authors, Fable/medium reviewer, integrating main, and (2026-11-29) commit and
  push to main. Not authorized: deployment, production reset, external messages.
- Open gap recorded: a desk-bound retried run is not exercised (TASK.md cites the stand-in).

## What main changed in this plan

The plan was written at `2df562d6`. Main now has Plans 04 (root unit), 05 (scopes),
06 (delegated administration) and 07 (unit resources, spend caps) implemented; the plan READMEs'
"Status: proposed" lines for 06/07 are stale — `docs/departments.md` describes what main does.

| Plan statement (old) | Main now | Revision needed |
| --- | --- | --- |
| README, 01 §1, 03: company card is a presentation grouping, not a department; do not implement 04-root-unit | Every company has exactly one root department; company membership is root membership; only the root has no parent | The company node **is** the root department: real id, charter, lead, members, desks. Drop "Parent unavailable"-to-company fallback wording accordingly |
| README, 01 §3, 04: desks may have no department; explicit "No department" / unassigned remainder | Every desk belongs to a department (root by default); explicit null refused | Remove the unassigned-desk remainder. Re-check whether any run/attention source can still lack a department (e.g. archived usage "No department", principal-address threads with no desk) and define only those remainders |
| README, 01 §1 table: owner/admin vs ordinary member | A person *manages* a department as owner, root admin, or `lead` on it or an ancestor; managing grants no conversation access; agents administer nothing | Rebuild the authority table on the manages predicate: managers see operational screens for their managed subtree, limited by desk grants for conversation/run content; plain members unchanged |
| 01 §1: visible set = `visible_departments` | `visible_departments`: belongs to or holds a role in, plus every department managed (all for owner/admin). Filters and headings elsewhere also name the department of each readable desk (`desk_departments`), but the workspace structure uses `visible_departments` (D1) | Reuse `visible_departments` / `visible_department` (`src/application/use_cases/department.rs:410`, `:431`), `managed_units` (`:369`), `managed`/`administering` (`:163`, `:184`) — do not re-derive |
| 02/03 settings entry points: owner/admin only | Admin table in `docs/departments.md` → Administration: name/slug/charter by parent's manager, members by the department's manager, roles by the parent's manager | Every settings/menu link follows that table; reuse `company_departments.rs` `manages`/`manages_members` (`:99`, `:130`) semantics through the application layer |
| README scope: no budgets | Units carry daily/monthly spend caps over their subtree; usage groups spend by department; dashboard "Spend by department" | Open product question: show spend vs cap on cards/detail? Mockups don't show it. Default: out of scope, but don't contradict it (subtree vs direct counting must be labelled) |
| 01 §3: direct-ownership counts only | Caps and managers operate on subtrees | Keep direct ownership for run/attention counts unless the user chooses subtree rollups; label it on cards |
| 03 Activity: workflow events | Each department has an append-only *Recent administration* history (`administration_history`, `:552`) shown to managers | Consider reusing it in Activity for managers |
| 01 §5 icon: new `DepartmentIcon` | Not on main | Still needed; edit init schema in place (no backfill) |
| Old B4 scope extension: MCP cancellation/cleanup repair, sample fixture relocation | Main has its own `src/adapters/mcp/cleanup_tests.rs` and registration support; Plan07's final gate on main passed 4948 tests with only a deferred Doop failure | Do **not** port these repairs. Only if the final gate here reproduces those failures, treat them as a new, separately authorized item |

Open questions were answered on 2026-11-21 (TASK.md "User product decisions"). Plan08 landed on main and was integrated on 2026-11-28 (M1).

## Reuse from the superseded phase

The superseded worktree `/Users/mac02/orca/workspaces/openbot/ui-departments` (base `2df562d6`,
uncommitted, frozen digest `831aaa97…` under `LC_ALL=C`) is reference only — read, never edit,
never merge wholesale. It passed review for B1–B3 against the *old* model; port selectively
and re-review everything here.

Worth porting after D1 (adapt to the root/manages model):

- UI: `src/adapters/http/pages/department_workspace/` (`cards.rs`, `directory.rs`,
  `inspector.rs`, `detail.rs`, `workspace.js`, `mod.rs`), `assets/app.css.in` additions
  (regenerate `assets/app.css`), `src/adapters/http/pages/icon.rs` icons, rail entry in
  `mailbox.rs`, routes `src/adapters/http/routes/department_workspace.rs`.
- Application: `src/application/department_workspace/` (`request.rs`, `cursor.rs`,
  `snapshot.rs`, `detail.rs`) — typed requests, cursors, bounds; re-derive authority.
- Persistence: `src/adapters/persistence/department_workspace/` (`mod.rs`, `rows.rs`,
  `query_plan_tests.rs`) — grouped counts and shared attention eligibility; schema changed
  heavily on main, so rewrite SQL against it.
- Browser proof: `scripts/tests/departments-browser.{sh,mjs}`, browser fixtures
  (`department_workspace/browser_fixtures.rs`, `detail_browser_fixtures*`), and the
  `package.json` / `scripts/check.sh` / `.github/workflows/ci.yml` / `sse-navigation.mjs` hooks.
- Tests as behavior inventory: `*department_workspace*_tests.rs`,
  `department_detail_read_tests.rs`, `department_attention_portraits_tests.rs`.
- Review history as a defect checklist (not requirements):
  `plan/ui-department/phases/workspace/docs/{REVIEW,agent-review-findings}.md` there.

## Verification lessons from the superseded phase

- Default-parallel full MCP consumer runs were flaky there (91/15 FAIL); serial
  `RUST_TEST_THREADS=1` was used for unrelated heavy cases. Re-measure on main before assuming.
- Serialize `cargo sqlx prepare` with offline builds and let it finish (repo learning).
- Snapshot digests depend on sort locale: always run `snapshot.sh` with `LC_ALL=C` (repo learning).
- Use Node 24 (`/opt/homebrew/opt/node@24/bin`) for Playwright (personal learning).
- `fsync=off` disposable clusters prove nothing about durability; state that if reused.

## Resources

This phase owns none yet. Choose new disposable DB names (e.g. `ui_department_ws2_schema`,
`ui_department_ws2_test`) and record them in TASK.md before first use.

The superseded phase's resources were all removed on 2026-11-29 (see above).
