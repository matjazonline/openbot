# Reviewer notes — ui-department phase ws2

Owner: Reviewer B. One entry per review round; follow-ups are appended.

## UI-DEP-WS2-D1-R1 — architecture gate, decision UI-DEP-WS2-D1 revision 1 — 2026-11-21

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md); review [REVIEW.md](REVIEW.md);
  batch D1, stage architecture gate (pre-implementation); phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`.
- Reviewer: claude-fable-5-2 (independent context). Effort: requested medium; the reviewer cannot
  observe the setting it was launched with.
- Phase start = review base = HEAD = `a1cdb2d56acfa20481f787665258db253c7fc465`; `origin/main`
  fetched during the round, still `a1cdb2d5`.
- Gated decision: `UI-DEP-WS2-D1` revision 1 (TASK.md, with Contract impact and Acceptance
  mapping).
- Coordination: `plan/ui-department/COORDINATION.md` revision 2, no cross-phase notices; read at
  the start and again before returning, unchanged. Plan08 is another plan, noted there as
  concurrent.
- Artifact digest (`LC_ALL=C`, GNU coreutils, exclusions `plan/ui-department/phases/ws2/docs` and
  `plan/ui-department/COORDINATION.md`): `3f317815617e750dc7bc9e11fd8fa4a47a9eefbeb856059e260fa0a6b62404cd`
  at the start, matching the assignment.
- **Freshness check failed at the end:** the same command returned
  `61e84e90092508ed3aa84c46aec09a7a6ce117f37690d77120266da1e1d1eec9`. The only difference is a
  new untracked file, `.trail/learnings/2026-11-21-department-workspace-shows-managers-their-own-mac02.md`
  (written 23:38:40, not by the reviewer); with that one path also excluded the digest is again
  `3f317815…04cd`, so the plan text, mockups and `src/main.rs` are unchanged. Root must re-freeze
  and record the new digest. The file restates D1; it adds no requirement.

### Coverage and evidence

Everything below is inspection of code and text. No test or database check was run: the gate has
no implementation, and the acceptance mapping is planned / NOT EXERCISED. No evidence manifest
applies to this stage.

Read: plan README and 01–04 (re-baselined), TASK.md, HANDOFF.md, COORDINATION.md,
`docs/departments.md` (whole), `AGENTS.md`, `src/AGENTS.md` (relevant sections),
`src/application/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/adapters/persistence/AGENTS.md`
(migration, performance, trait-impl, fixture sections). Mockups and the superseded worktree's
pre-revision text were not opened; `pages/AGENTS.md` not read (renderer work is not gated).

| Challenge | Result | Evidence |
| --- | --- | --- |
| (a) inspectable desks == desk `Inspect` | Holds | `authorization.rs:226-270`: access context exists, desk in company, `channel.viewer_access(context)` (Inspect requires human view), then `require_management(Unit(channel.department_id))`. `readable_channels` (`use_cases/channel.rs:152-167`) filters with the same `viewer_access` on the same `access_context_for_user`; `managed_units` (`persistence/administration.rs:115-125`) uses the same `unit_management_role` SQL function as `management_role(Unit)`. A thread association adds only the thread-in-desk check. The run board already authorizes per desk this way (`routes/workflows/board.rs:132-162`). |
| (b) manager attention exposure | Safe as scoped; enforcement point unspecified (F1) | On main any member already sees unassigned reconciliation, failure and delivery items for readable desks in the Unassigned view. The entry adds decisions, escalation decisions, assigned failures/deliveries and binding refusals, all on desks the manager both reads and manages, whose runs, decisions and bindings `Inspect` already opens. Titles are workflow titles or message subjects of a readable desk. Empty desk set with both item flags false yields no rows. `/ui/deliveries` stays admin-only, so that href must be nulled (F2). |
| (c) summary == Σ visible cards; non-desk work excluded | Holds | Inspectable ⇒ managed ⇒ visible (`visible_set`, `department.rs:202-220`), so every counted desk's department has a card. With `company_items=false`, `direct_items=false` every attention row carries a desk in `$2`; team-work rows are unique per `(source_kind, source_id)`. Exclusion of company and direct-address work matches README, 01 §3 and the user's "direct desks" decision. Attention half of the Σ assertion is missing from the mapping (F2). |
| (d) `run_board_counts` semantics | Confirmed | `board_reads.rs:95-121`: top-level only, open states always, any finished state with `finished_at >= cutoff`, grouped by state, desk, principal. `workflow_run_finished_shape` (init schema :6065) makes the two halves disjoint, and the transition trigger clears `finished_at` on reopening, so a retried run is not counted as done. No slow-read signal on the new path (F5). |
| (e) icon inventory | Complete for production code | Two production INSERTs (`department/lifecycle.rs:100`, `company/root.rs:68`), no SQL function inserts departments; one row mapping (`DEPARTMENT_COLUMNS` / `DepartmentDb`, `department.rs:119-141`) is the only non-test builder of `Department`; one UPDATE (`lifecycle.rs:168`); `DepartmentWrite` literals in routes and `onboarding.rs:347`. Docs rows and test literals not listed (F4). |
| (f) plan vs main | One contradiction (F3) | Authority table, Administration-table menu rules, capability predicates (`pages/company_departments.rs:95-136`), spend read (manager-checked in persistence), administration history (manager-only) and README line references agree with main. Desk listing scope does not. |

Also checked: `visible_departments` gives all departments only to owner/admin and a root lead gets
all through `managed_units`; the root is visible to every member through root membership
(`list_for_user`).

Not verified: query cost of the grouped attention count and of the 30-day board count; the
feasibility of sharing `ATTENTION_SQL`'s source relation textually; anything in decision items 6
and 9 beyond consistency with the plan (bounds, UI) — read lightly.

### Outcome

Changes required. No pass for `UI-DEP-WS2-D1` revision 1.
Actionable: `UI-DEP-WS2-D1-F1` (medium), `-F2` (low), `-F3` (low). Optional: `-F4`, `-F5`.
Details in [agent-review-findings.md](agent-review-findings.md). The core authority model, metric
contract and schema decision stand; the corrections are to the decision text and mapping.

### Process and instruction feedback

- The gate was warranted and the right size: authority, metric and schema decisions in one read.
- TASK.md's decision list with invariants and failure modes, and the README's seam table with
  line references, made the code checks fast; all cited lines were accurate.
- The artifact was not frozen during review: a learning note was written into the snapshot
  scope mid-round. Candidate (scope: this workflow in repositories that keep learning notes in
  the worktree): either exclude that directory from gate snapshots by an agreed rule or write
  the notes before freezing. Evidence: the digest mismatch above.
- Candidate from F1 recorded there. No other instruction change supported.

## UI-DEP-WS2-D1-R2 — correction recheck, decision UI-DEP-WS2-D1 revision 2 — 2026-11-21

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md); review [REVIEW.md](REVIEW.md);
  batch D1, stage architecture-gate correction recheck; phase `ws2`; same worktree and branch.
- Reviewer: claude-fable-5-2, same context as R1. Effort: requested medium, not observable.
- Review base = HEAD = `a1cdb2d56acfa20481f787665258db253c7fc465`.
- Decision: `UI-DEP-WS2-D1` revision 2 (TASK.md "revision 2 (corrections for D1-R1)", amending
  revision 1). Revision 1 text is preserved above it in TASK.md.
- Digest `52a18e8d6231e469aa9c0ac18d431bd9733df25c38eae4787882a870f7a233c1` (`LC_ALL=C`, GNU
  coreutils, unchanged exclusions), confirmed at the start and again after saving these records.
  The R1 end-of-round mismatch is explained: root's own learning note, now hashed.
- Coordination: `plan/ui-department/COORDINATION.md` revision 2, no notices, unchanged.

### Coverage and evidence

Inspection only; nothing executed, no evidence manifest for this stage. Rechecked by finding ID:
the revision 2 amendments, the changed Desks text in `03-department-detail.md` (tab table,
Overview item 4, Desks section), the corrected HANDOFF lines, and the 500 ms threshold claim
against `routes/workflows/board.rs:23`. R1's evidence for challenges (a), (c), (d), (e) is reused:
no source changed and the amendments do not alter those contracts. The F3 change widens the desk
list to what main's `department_view` already returns to anyone who sees the department, so it
adds no disclosure; operational numbers stay on inspectable desks.

Observation, not a finding: the unavailable-destination copy "Open from the run board" assumes
the reader can reach the run board; B1's destination tests should settle the wording for a
non-root lead.

### Outcome

**PASS** for `UI-DEP-WS2-D1` revision 2. `UI-DEP-WS2-D1-F1`, `-F2`, `-F3` fixed; `-F4`, `-F5`
adopted. No new findings. The pass accepts the decision and the verification plan, not the
execution of the planned tests (all still NOT EXERCISED).

### Process and instruction feedback

One correction round resolved everything; the amendments answered each finding by ID, which made
the recheck short. No instruction change supported beyond the R1 candidates.

## UI-DEP-WS2-B1-R1 — batch review, B1 read models and authority — 2026-11-22

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md); review [REVIEW.md](REVIEW.md);
  batch B1, stage batch review; phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`.
- Reviewer: claude-fable-5-2, same context as the D1 rounds. Effort: requested medium, not
  observable.
- Phase start = review base = HEAD = `a1cdb2d56acfa20481f787665258db253c7fc465`; the batch is
  entirely working-tree changes.
- Digest `a820db65fd585ab6f8ac2df75bc02646d77d81c0d85b301ba58a4ab8845c47d5` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gated decision checked against: `UI-DEP-WS2-D1` revision 2.
- Coordination: `plan/ui-department/COORDINATION.md` revision 2, no notices, unchanged.
- Evidence manifest `logs/UI-DEP-WS2-B1-R1.evidence.json`: validated with `check-evidence.py`
  against the digest (10 PASS, 1 FAIL retained, 2 NOT EXERCISED).

### Coverage and evidence

Executed by the reviewer: `cargo test --locked --offline --lib department_workspace_` with
`SQLX_OFFLINE=true` on `ui_department_ws2_test` — 14 passed, 0 failed
(`logs/b1-r1-reviewer-workspace.txt`). Inspected, not rerun: the author's logs for
`department_` (141), `attention` (31), `delegated_admin_` (79), `administration_audit_` (10),
`unit_budget_usage_page_` (3), `unit_model_default_` (10), `access_mode_ui_` (3), sqlx prepare
check and `source_modules`. Not run: clippy, the full suite, stack budget (final gate, B4).

Read in full: `src/application/department_workspace/{mod,cursor,request}.rs`, the diffs of
`application/attention.rs`, `adapters/persistence/attention.rs`, `adapters/persistence/department.rs`,
`department/lifecycle.rs`, `company/root.rs`, `application/ports/department.rs`,
`use_cases/department.rs`, `domain/entities/department.rs`, both department routes,
`pages/company_departments.rs`, `infra/setup.rs`, the init schema and `docs/departments.md`
changes, and `department_workspace_tests.rs` with the delivery, API and form tests. Read lightly:
`department_workspace/tests.rs` (unit tests, by name and result only) and the mechanical struct
literal edits in other test files.

| Area | Result |
| --- | --- |
| Single authority derivation (D1 r2 F1) | Conforms. `AttentionUseCases::inspection` is the one derivation; `InspectionContext` and `WorkspaceScope` have private fields; no public signature takes a desk list; `managed_team_work*` re-derive and refuse with not-found; counts are intersected with the scope again. The equality test compares that function with per-desk `authorize(Inspect)` for five readers and asserts both discriminating cases. |
| Manager attention | Scope and refusals conform and are tested (child lead reading the parent's desk gets neither its runs nor its items). Link rule not met for decisions and escalations (F1). |
| Shared attention SQL | `attention_sources!` is a textual split; the list statement is unchanged apart from concatenation; the count binds the same parameters. Existing attention tests pass in the author's log. |
| Run metrics | Conforms: `run_board_counts` unscoped, desk targets only, inspectable desks only, succeeded only for done; UTC-midnight boundary tested at 1 ms. |
| Card refinement (author's flag 1) | Accepted: a manager of a deskless department sees zero, an ancestor lead without grants stays restricted; both tested. The summary does not follow the same rule (F4). |
| Retry gap (author's flag 2) | Accepted as a declared gap; see F3. |
| Work preview | Wrong above the board's column cap (F2). |
| Icon | Conforms: schema default and CHECK, both production inserts, the one row mapping, update merge, JSON and form parsing, docs; unknown stored value is an internal error. |
| Capability move | Pure delegation; predicates unchanged line for line. |
| Desk listing (D1 r2 F3) | Conforms: every owned desk with a `readable` flag; tested for a manager who cannot read the desk. |
| Bounds | Limits, search length, cursor scoping and node cap conform; desk continuation untested (F3). |
| Verification mapping | Overstated for AC3–AC5 (F3). |

Not verified: realistic-volume plans (declared NOT EXERCISED by the author); whether the decision
and escalation pages open for a non-reviewing lead — the code path was followed only as far as
`lock_decision` and `scope_access_on`, which is why F1 asks for the test rather than asserting a
dead link.

### Outcome

Changes required. No pass for digest `a820db65…47d5`.
Actionable: `UI-DEP-WS2-B1-F1` (medium), `-F2` (low to medium), `-F3` (low), `-F4` (low).
Optional: `-F5`. Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

- Batch size was reviewable in one pass; the authority core is small and well isolated.
- The author's iteration log, the retained failing run and the flagged judgement items were
  useful and accurate.
- The gate's F2 list of discriminating cases was only partly carried into tests, and the mapping
  did not show which were dropped. Candidate recorded under F1.
- No defect found in the gated decision itself.

## UI-DEP-WS2-B1-R2 — correction recheck, B1 — 2026-11-22

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md); review [REVIEW.md](REVIEW.md);
  batch B1, stage correction recheck for `UI-DEP-WS2-B1-F1`…`-F5`; phase `ws2`; same worktree and
  branch. Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `a1cdb2d56acfa20481f787665258db253c7fc465`.
- Digest `f71d7da91f5a62b1d6b30fb461fd6c5be9b0078fbe16681a6e8beca01b632cd8` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate: `UI-DEP-WS2-D1` revision 2. Coordination revision 2, no notices, unchanged.
- Manifest `logs/UI-DEP-WS2-B1-R2.evidence.json` validated with `check-evidence.py` against the
  digest (9 PASS, 4 NOT EXERCISED). Three retained logs match zero tests
  (`b1r2-agent_history_department`, `b1r2-reads_tests`, `b1r2-routes__workflows__bindings`); the
  manifest does not cite them as evidence.

### Coverage and evidence

Executed by the reviewer: `cargo test --locked --offline --lib department_` with
`SQLX_OFFLINE=true` on `ui_department_ws2_test` — 143 passed, 0 failed, including the 16
`department_workspace_` tests (`logs/b1-r2-reviewer-department.txt`). Inspected, not rerun: the
author's `attention` (31), `workflow::reads::tests` (6), `run_lineage_tests` (5), `ui::runs` (28),
`run_filter_tests` (7), `tenancy_tests` (2) and `cargo check` logs. Not rerun by anyone in this
round: the capability-move filters (unchanged by the delta; B1-R1 logs reused), sqlx prepare and
`source_modules` (no new compile-time query or source file — accepted on inspection).

Rechecked by finding ID against the code and the corrected tests; see the resolution histories.
Broadened for the changed contract: `RunFilter` gained `channels` and `open`. Every literal was
listed; the two production producers pass `None` and `false`, so existing callers' SQL is
unchanged; the one consumer is `push_run_page`, shared by every page branch; an empty list
matches nothing; the slow-read log names both fields. `managed_desks` and `managed_query` became
`pub(crate)` and `attention_page` visible inside persistence for the truncation test: the query
still needs an `InspectionContext`, which only `inspection` builds, and the persistence port was
always callable with any query, so no authority moved.

Read lightly: the new roster test and the placeholder-order test (by name, description and
result).

### Outcome

**PASS** for batch B1 at digest
`f71d7da91f5a62b1d6b30fb461fd6c5be9b0078fbe16681a6e8beca01b632cd8`.
`UI-DEP-WS2-B1-F1`…`-F4` fixed, `-F5` closed. One new optional suggestion, `UI-DEP-WS2-B1-F6`.
Declared gaps accepted, not verified: several attention sources on one run; a desk-bound retried
run; realistic-volume query plans (B4). Clippy, the full suite and the stack budget remain for
the B4 gate.

### Process and instruction feedback

Corrections arrived in one round and were mapped by finding ID. A failing run's log was
overwritten by its rerun; candidate (scope: this workflow's evidence rules): name logs per
attempt so a FAIL can be retained in the manifest. No other change supported.

## UI-DEP-WS2-B1-R3 — affected recheck of B1 after merging main (Plan08) — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) sections `UI-DEP-WS2-M1` and
  "M1 checks and B1 r3 recheck artifact"; review [REVIEW.md](REVIEW.md); batch B1, stage affected
  recheck (merge resolution and Plan08 interaction); phase `ws2`; same worktree and branch.
- Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Phase base = review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e` (= `origin/main`);
  previous base `a1cdb2d5`. All ws2 work is uncommitted on top.
- Digest `98763282b5a7b354f0f928f5e79853c59d5e65f890b5fafb72d9fbfe5cd34579` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2. Coordination revision 3 (Plan08 integrated, no notices), read
  at the start.
- Manifest `logs/UI-DEP-WS2-B1-R3.evidence.json` validated against the digest (12 PASS, 2 NOT
  EXERCISED).

### Coverage and evidence

Executed by the reviewer: `cargo test --locked --offline --lib department_workspace_`,
`SQLX_OFFLINE=true`, `ui_department_ws2_test` — 16 passed (`logs/b1-r3-reviewer-workspace.txt`).
The author's other runs (`department_` 158, `attention`, reads, runs, `goal`, `archive`,
`departments`, `cargo check`) were taken from TASK.md and the validated manifest, not rerun and
their logs not opened.

Merge correctness, by reading `git diff 84746971` (the ws2 delta on main) for
`department/lifecycle.rs`, `department.rs` (columns, row struct, mapping, principal columns),
the init schema, `company/root.rs`, `ports/department.rs`, `workflow/reads.rs` (application and
persistence), `use_cases/department.rs`, `pages/company_departments.rs`, `docs/departments.md`
and `src/main.rs`: both sides are present once. INSERT lists twelve columns with `icon` as `$8`
and the binds follow in the same order; UPDATE sets `icon = $11` with its bind last;
`DEPARTMENT_COLUMNS`, `DepartmentDb` and the mapping each carry `icon` beside Plan08's fields;
the schema has `departments_icon_known` beside Plan08's constraints; the port has Plan08's goal
methods and ours; `RunFilter` has `goal`, `channels`, `open`, bound goal → channels with `open`
unbound. Not compared file by file against `a1cdb2d5`; the other eleven conflicted files (tests,
routes, pages, attention) were checked only through the diff stat and the passing runs.

`DepartmentCapabilities`: the archived-unit conditions and `manages_lifecycle` are main's
page-level bodies moved verbatim; the page delegates. For the workspace the archived branches are
unreachable while the scope excludes archived units.

Plan08 and B1's authority: `unit_management_role` now also returns a deciding sponsor and skips
archived ancestors' role holders. `managed_units` and `authorize(Inspect)` both use it, so the
inspection equality holds by construction, and its test passes. Attention SQL and
`board_counts_query` were not changed by Plan08 except for the goal scope.

### Outcome

Changes required: `UI-DEP-WS2-B1-F7` (medium), from decision M1-a. Optional: `UI-DEP-WS2-B1-F8`.
The merge resolution itself shows no dropped or duplicated change in the files read. No pass for
digest `98763282…4579`. Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

The integration record (method, resolutions, an explicit named decision) made an affected recheck
possible without re-reviewing B1. Candidate recorded under F7.

## UI-DEP-WS2-B1-R4 — correction recheck for UI-DEP-WS2-B1-F7 — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) section "B1 r3 corrections";
  review [REVIEW.md](REVIEW.md); batch B1, stage correction recheck; phase `ws2`; same worktree
  and branch. Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`.
- Digest `e23ad85b60dca16aa4f18de4e2b55d90cf22c08338f181c52976debb11517b16` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices, unchanged.
- Manifest `logs/UI-DEP-WS2-B1-R4.evidence.json` validated against the digest (4 PASS, 2 NOT
  EXERCISED).

### Coverage and evidence

Executed by the reviewer: `cargo test --locked --offline --lib department_workspace_`,
`SQLX_OFFLINE=true`, `ui_department_ws2_test` — 17 passed, including the new archived-unit test
(`logs/b1-r4-reviewer-workspace.txt`). Read: `scope()` and every use of the inspectable set in
`department_workspace/mod.rs`, and the new test. The author's `cargo check` and fmt results were
not rerun. R3's merge-correctness evidence is reused; nothing else changed.

Not covered by a test: a reader whose only inspectable desks belong to archived units (the
`has_numbers` consequence of F7). By reading, `operational()` is now false for them, so the
summary is restricted unless they manage a deskless active department.
`AttentionUseCases::managed_team_work(…, None, …)` still lists archived units' items; the
workspace never calls it without a department.

### Outcome

**PASS** for batch B1 at digest
`e23ad85b60dca16aa4f18de4e2b55d90cf22c08338f181c52976debb11517b16`. `UI-DEP-WS2-B1-F7` fixed;
`UI-DEP-WS2-B1-F8` stays open as optional, carried into B2. Earlier accepted gaps and the B4 items
(clippy, full suite, stack budget, realistic-volume plans) are unchanged.

### Process and instruction feedback

Nothing new; the R3 candidate stands.

## UI-DEP-WS2-B2-R1 — batch review, B2 map and directory — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B2 implementation — map and
  directory (2026-11-28)"; review [REVIEW.md](REVIEW.md); batch B2, stage batch review; phase
  `ws2`; worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch
  `ui-departments-2`. Reviewer claude-fable-5-2, same context; effort requested medium, not
  observable. The round was interrupted once by a usage limit and resumed on the same artifact.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`; B1 accepted at `e23ad85b…` on
  this base.
- Digest `8385095d2789043e059311c97de811c07d1df593a4ca8ccd5ae936cdd160ff3d` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B2-R1.evidence.json` validated against the digest (11 PASS, 3 NOT
  EXERCISED).

### Coverage and evidence

Executed by the reviewer: `cargo test --locked --offline --lib department_workspace_`,
`SQLX_OFFLINE=true`, `ui_department_ws2_test` — 27 passed, 1 ignored (the exporter)
(`logs/b2-r1-reviewer-workspace.txt`). Not run by the reviewer: the browser suite,
`sse-navigation.mjs`, the CSS check, `ui_departments`/`department_ui`/`rail` filters; their
results are the author's, taken from TASK.md and the validated manifest, logs not opened.

Read in full: `routes/department_workspace.rs`, `pages/department_workspace/{mod,map,inspector,
directory}.rs`, `workspace.js`, `scripts/tests/departments-browser.{sh,mjs}`, the rail and script
wiring in `pages/mailbox.rs`, the exporter, the member and menu route tests, and the test
harness. Read lightly or not at all: the other route tests (by the mapping only), the pages unit
tests, CSS, `icon.rs`, the `WorkRow` title change, `sse-navigation.mjs`, the mockups (not
opened: visual likeness is not assessed), and the superseded phase's review history (not
consulted).

| Area | Result |
| --- | --- |
| Authorization and visibility | Conforms. The route admits only the reader's team companies (404 otherwise), every read goes through `scope`; selection and branch are checked against the visible set; a hidden parent is neither named nor given an edge; unreadable desks are listed without a link, as main lists them; attention links come from the manager entry. |
| Menu gating | Follows `DepartmentCapabilities` and the Administration table by reading; under-tested (F4). |
| Restricted states | Member case tested. Deskless managed department inconsistent (F1); caption (F2). |
| Escaping | Text and attribute encoders used at every sink read; hostile name, charter and search tested by the author's route test. |
| URL parsing | `deny_unknown_fields`, known enums, limits and cursor shape refused with 400; one canonical URL per state. |
| Refresh, races, cleanup | Generation fence, company check, poll skipped while busy, timer cleared when hidden, stop on shell navigation and pagehide, state kept by keyed morph. One defect (F3); failure and revocation paths untested (F4). |
| Browser suite | Runs on pages the real handler rendered from the database, served with the shipped script and CSP; selection, connectors, zoom, branch, keyboard menu, search, sort, paging, history and reversed responses are decisive. The company-change case is not (F4). |
| Accessibility basics | Separate link and button targets, named menu buttons with expanded state, Escape restores focus, table headers scoped; one note (F5). |
| B2-d | Accepted as a sequencing constraint (F5 d). |

### Outcome

Changes required. No pass for digest `8385095d…ff3d`.
Actionable, all low: `UI-DEP-WS2-B2-F1`, `-F2`, `-F3`, `-F4`. Optional: `-F5`.
Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

The batch was reviewable in one pass. The fixture exporter through the real handler is the
useful part of the browser evidence. The planned mapping's `department_workspace_menu_*` checks
were replaced by a single owner case without the mapping saying so; same pattern as B1-F3, no
new candidate.

## UI-DEP-WS2-B2-R2 — correction recheck, B2 — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B2 r1 corrections"; review
  [REVIEW.md](REVIEW.md); batch B2, stage correction recheck for `UI-DEP-WS2-B2-F1`…`-F5`; phase
  `ws2`; same worktree and branch. Reviewer claude-fable-5-2, same context; effort requested
  medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`.
- Digest `d33f419ad1a809888caaa1c07ac97118f48a8b4930fe587efaeb56d84ed16435` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B2-R2.evidence.json` validated against the digest (6 PASS, 3 NOT
  EXERCISED).

### Coverage and evidence

Executed by the reviewer, on `ui_department_ws2_test`, `SQLX_OFFLINE=true`:
- `cargo test --locked --offline --lib department_workspace_` — 29 passed, 1 ignored
  (`logs/b2-r2-reviewer-workspace.txt`);
- `scripts/tests/departments-browser.sh` with Node 24 on a fresh export into the session
  scratchpad — 9 of 9 passed (`logs/b2-r2-reviewer-browser.txt`).
Not run: `sse-navigation.mjs`, the CSS check, `cargo check`/fmt (author's results).

Read: `listing`, `has_numbers`, `narrowed` and `snapshot` in
`application/department_workspace/mod.rs`; the changed lines of `workspace.js`; the caption use;
the new route test in full; the three new browser tests. The `run_row` unit test and the F1
assertions were taken by name and result.

The listing refactor: all visible departments' summaries are read once (chunks of 101) before
the metrics; `has_numbers` is the same rule over them; cards, total, cursor and selection are
computed as before; the attention sort is still refused when there are no numbers. The B1 tests
for cards, totals, paging over the node limit and the refusal pass unchanged.

### Outcome

**PASS** for batch B2 at digest
`d33f419ad1a809888caaa1c07ac97118f48a8b4930fe587efaeb56d84ed16435`.
`UI-DEP-WS2-B2-F1`…`-F4` fixed, `-F5` closed. No new findings. Standing constraints: B2 links to
`/ui/departments/{id}`, which B3 must provide; `UI-DEP-WS2-B1-F6` and `-F8` remain open as
optional; narrow-screen layout, the suite's CI and check.sh hooks, clippy, the full suite and the
stack budget are B4 items. Visual likeness to the mockups was not assessed in either B2 round.

### Process and instruction feedback

Corrections answered by finding ID with a test each; one round sufficed. Nothing new.

## UI-DEP-WS2-B3-R1 — batch review, B3 department detail — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B3 implementation — department
  detail (2026-11-28)"; review [REVIEW.md](REVIEW.md); batch B3, stage batch review; phase `ws2`;
  worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`.
  Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`; B2 accepted at `d33f419a…`.
- Digest `43e932c6351aa0198fa21690c7b1aa0ac78722d41da0b8d1af163365884ecc80` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2 (items 5–8); coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B3-R1.evidence.json` validated against the digest (8 PASS, 1 FAIL
  retained, 3 NOT EXERCISED).

### Coverage and evidence

Executed by the reviewer, `ui_department_ws2_test`, `SQLX_OFFLINE=true`:
- `cargo test --locked --offline --lib department_workspace_` — 34 passed, 1 ignored
  (`logs/b3-r1-reviewer-workspace.txt`);
- `scripts/tests/departments-browser.sh`, Node 24, fresh export — 11 of 11 passed
  (`logs/b3-r1-reviewer-browser.txt`).
Not run: `department_ui_`, `department_views_`, `ui_departments`, reads and filter tests, CSS
check, sqlx prepare check (author's results, logs not opened).

Read in full: `application/department_workspace/detail.rs`, `pages/department_workspace/detail.rs`,
the route (`detail_request`, `parse`, `department_page`), `Location::detail_url` and
`workspace_return`, `run_agents` and `channel_activity` with their types, the new index and the
events table, and most of the detail DB test. Not read: the three route tests and the two new
browser tests (taken from the mapping and their passing), CSS, `infra/setup.rs`; the mockup was
not opened and visual likeness is not assessed.

| Area | Result |
| --- | --- |
| Authorization of new reads | Conforms by reading: the page needs a team company and a visible department; Work and Activity read only `scope.inspectable_desks(department)`; attention goes through the manager entry; spend and administration history are requested only when the reader manages the department and each use case checks again; run links only for company administrators; Configure only for the department's managers; open links only for readable desks. Discriminating tests missing for Activity and Work (F3). |
| Activity payload | Kind, time, run, workflow, desk and actor name only; no payload column is selected; everything is text-escaped. |
| Cursors | Scoped by company, principal, window, department and, for Work, filter; a cursor under another filter is refused (tested). |
| URL and back state | Unknown parameters and values 400; a `department_id` other than the path's 404; the back link is built from parsed fields only, no return URL is accepted. |
| Card agreement | The detail card is `build_card` over the same metrics; asserted equal to the workspace card. |
| Bounds and index | Pages 1–100, previews fixed; index added without plan evidence (F1). |
| Indicators vs Work tab | Succeeded is not windowed and indicators are not links (F2). |
| Revocation | A 404 clears the detail content and stops polling (reviewer's browser run). |

### Outcome

Changes required. No pass for digest `43e932c6…cc80`.
Actionable: `UI-DEP-WS2-B3-F1` (medium), `-F2` (low), `-F3` (low). Optional: `-F4`.
Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

Reviewable in one pass. The declared gaps were accurate, which made F3 quick to scope. F1 is a
case of existing guidance (persistence guide, plan 01 §4) not being applied when a schema change
was made outside a gate; no new instruction supported.

## UI-DEP-WS2-B3-R2 — correction recheck, B3 — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B3 r1 corrections" and "B3 r2
  review artifact"; review [REVIEW.md](REVIEW.md); batch B3, stage correction recheck for
  `UI-DEP-WS2-B3-F1`…`-F4`; phase `ws2`; same worktree and branch. Reviewer claude-fable-5-2, same
  context; effort requested medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`.
- Digest `4b77fbdbbdef8690be6c3f9872ee6d22fde26024462c74bb60cbde5e8fa1c974` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B3-R2.evidence.json` validated against the digest (7 PASS, 1 FAIL
  retained, 2 NOT EXERCISED).

### Coverage and evidence

Executed by the reviewer, `ui_department_ws2_test`, `SQLX_OFFLINE=true`:
- `cargo test --locked --offline --lib department_workspace_` — 39 passed, 1 ignored
  (`logs/b3-r2-reviewer-workspace.txt`);
- `scripts/tests/departments-browser.sh`, Node 24, fresh export — 11 of 11 passed
  (`logs/b3-r2-reviewer-browser.txt`).
Not run: clippy, the other test filters, sqlx prepare check, fmt, CSS (author's results). The
author reports nine clippy `redundant_field_names` errors in test files identical to main,
retained as FAIL; the reviewer did not run clippy and did not verify that they are pre-existing.
Several of the author's filter runs predate the `ParentLabel` boxing; accepted, since the
workspace filter and the browser suite ran on the final tree.

Read: the schema delta, the `finished_since` clause and its producers, the head of `metrics`,
and the assertions of the narrowing and run-agent tests. The indicator, Succeeded and Configure
tests were taken by name and result. The `Destination` rendering and the CSS were not read.

Changed contract: `RunFilter.finished_since`. Producers `ui/runs/mod.rs` and `bindings.rs` pass
`None`; `work_page` sets it for Succeeded only; one consumer, `push_run_page`.

### Outcome

**PASS** for batch B3 at digest
`4b77fbdbbdef8690be6c3f9872ee6d22fde26024462c74bb60cbde5e8fa1c974`.
`UI-DEP-WS2-B3-F1`…`-F3` fixed, `-F4` closed. No new findings. For B4: the `channel_activity`
plan at realistic volume and the index decision; the clippy errors reported as pre-existing;
`UI-DEP-WS2-B1-F6` (user) and `-F8`; the full suite, stack budget and CI hooks. Visual likeness
to the mockup was not assessed.

### Process and instruction feedback

One optional observation of mine in R1 (F4 a) was wrong; the author's test shows it. Nothing
else new.

## UI-DEP-WS2-B4-R1 — batch review, B4 integration and verification — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B4 implementation" and "B4
  checks"; review [REVIEW.md](REVIEW.md); batch B4 (AC9), stage batch review; phase `ws2`;
  worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`.
  Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`; B3 accepted at `4b77fbdb…`.
- Digest `fa477a6046453cca72c1e787af73d60025b3926b5cece8323fc8999db45024de` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B4-R1.evidence.json` validated against the digest (5 PASS, 4 FAIL,
  8 NOT EXERCISED).
- Verification scope narrowed by the user to focused checks; no full suite was run by the
  reviewer.

### Coverage and evidence

Executed by the reviewer (one cargo command at a time, `SQLX_OFFLINE=true`,
`ui_department_ws2_test`):
- `cargo clippy --locked --offline --all-targets -- -D warnings -A clippy::redundant_field_names`
  — exit 0 (`logs/b4-r1-reviewer-clippy.txt`);
- `cargo test --locked --offline --lib department_workspace_` — 41 passed, 1 ignored
  (`logs/b4-r1-reviewer-workspace.txt`);
- the fixture exporter, then `node --test scripts/tests/departments-browser.mjs` (Node 24) —
  13 of 13 (`logs/b4-r1-reviewer-browser.txt`).

Inspected: the narrowed gate's log (gate summary, every failing test name, the clippy errors),
the failure rerun and serial Doop logs, `git diff HEAD` of the eight clippy files and the Doop
version test (identical to main), the gate wiring diffs (`check.sh`, `check-support.sh`,
`ci.yml`, `package.json`), the "Departments workspace" section of
`docs/performance/run-list.md`, the unprepared `CHANNEL_ACTIVITY_SQL`, the tail of the trail
log, three captures (detail and map at 1600×1000 light) against the detail mockup.

Not read or run: `docs/departments.md`'s new section (72 added lines, existence only), the new
browser tests' bodies, the deepest-tree test, the query-plan tool changes and full plan output,
the reads-test shape changes, the agent-settings test, the other 21 captures, dark theme and
small sizes by eye, the full `scripts/check.sh`.

| Question | Judgement |
| --- | --- |
| Failure dispositions | Supported by logs and tree (F2 item 1). |
| Index decision (`UI-DEP-WS2-B3-F1`) | Now evidenced: with and without figures at volume, an unprepared statement with the reason, a rejected candidate, a revisit signal. Accepted. |
| Suite wiring | Present in the local gate, CI and `package.json`; the exporter is checked by name. |
| No live-count fixture | Acceptance-blocking as it stands, because it also leaves the rendered work, attention, lead and member rows unasserted (F1). |
| Query count by reading | Acceptable as an inspection claim; not measured. |
| Skipped gates | Acceptable given the user's instruction; AC9's full gate is not met and must be reported so. |
| Main's clippy errors | Unrelated and pre-existing; the branch is clean without that lint. |

### Outcome

Changes required. No pass for digest `fa477a60…24de`.
Actionable: `UI-DEP-WS2-B4-F1` (medium). Optional: `UI-DEP-WS2-B4-F2`.
Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

This is the first round in which the reviewer opened the mockup and captures; earlier rounds
said visual likeness was not assessed, and F1 could have been raised at B2 or B3 had the route
fixtures been checked for live rows then. That is a miss of the earlier B2 and B3 passes as much
as of the batch; linked here for later evaluation. Candidate (scope: UI batches in this
workflow): at the first UI batch, check that at least one handler-level fixture renders every
repeated row type non-empty.

Follow-up to `UI-DEP-WS2-B2-R2` and `UI-DEP-WS2-B3-R2` (2026-11-28): `UI-DEP-WS2-B4-F1` shows that
no handler-level fixture in those batches rendered a live work, attention, lead or member row.
Those passes stand as recorded; their coverage statements did not name this gap.

## UI-DEP-WS2-B4-R2 — correction recheck, B4 — 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B4 r1 corrections"; review
  [REVIEW.md](REVIEW.md); batch B4 (AC9), stage correction recheck for `UI-DEP-WS2-B4-F1`; phase
  `ws2`; same worktree and branch. Reviewer claude-fable-5-2, same context; effort requested
  medium, not observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`.
- Digest `503fda2155becd89e331e964f6aef7d73a1f71031496c6fd0b4beab7ebd17486` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-D1` revision 2; coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B4-R2.evidence.json` validated against the digest (5 PASS, 4 FAIL,
  8 NOT EXERCISED). The R1 manifest is stale by the author's own note (`UI-DEP-WS2-B4-F3`).

### Coverage and evidence

Executed by the reviewer (focused only, `SQLX_OFFLINE=true`, `ui_department_ws2_test`):
- `cargo test --locked --offline --lib department_workspace_` — 42 passed, 2 ignored
  (`logs/b4-r2-reviewer-workspace.txt`);
- both exporters, then `node --test scripts/tests/departments-browser.mjs` (Node 24) — 14 of 14
  (`logs/b4-r2-reviewer-browser.txt`).
Not rerun: clippy on this tree (author's exit 0; the reviewer's run was on the R1 tree), fmt, the
other named tests, any full gate.

Read: the live route test in full and the exporter; the test-only `serve` entry and its
`cfg(test)` re-export by location only. Looked at `live-detail-1600x1000-light.png` and
`live-map-1600x1000-light.png` against the detail mockup: the header, four indicators, tabs,
attention and work panels on the left, About and desks on the right, map card with lead and
counts and the shared inspector are the reference's arrangement, in the product's own shell and
palette. The other ten live captures, the fixture builder and the new browser test's body were
not opened. Not shown in any capture: an avatar picture (initials only), a description or
charter, more than one child department on the live map.

### Outcome

**PASS** for batch B4 at digest
`503fda2155becd89e331e964f6aef7d73a1f71031496c6fd0b4beab7ebd17486`, with these limits, which are
the author's own statements and the reviewer's: AC9's full gate is **not** green and was not run
in full on the final tree (narrowed by the user); the narrowed gate's clippy, database suite and
stack budget ended FAIL for reasons the logs show to be pre-existing, a missing local
prerequisite, or load; eight groups of gates are NOT EXERCISED locally; the query count is by
inspection. `UI-DEP-WS2-B4-F1` fixed, `-F2` closed, new optional `-F3`. Still open and optional
from earlier batches: `UI-DEP-WS2-B1-F6` (with the user), `-F8`.

### Process and instruction feedback

The correction addressed the finding at the level asked (handler-rendered rows) rather than only
retaking pictures. Evidence overwriting recurred; candidate recorded under F3.

## UI-DEP-WS2-B5-R1 — batch review, B5 user decisions after acceptance — 2026-11-29

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B5 — user decisions after
  acceptance (2026-11-29)"; review [REVIEW.md](REVIEW.md); batch B5, stage batch review; phase
  `ws2`; worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch
  `ui-departments-2`. Reviewer claude-fable-5-2, same context; effort requested medium, not
  observable.
- Review base = HEAD = `84746971d5a597803c52cc854317beaeec221b3e`; B4 accepted at `503fda21…`.
- Digest `d1c8e7b26c132813aa227aec3167af55e2781dad7931c5fa04990f7ae4087db7` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Requirements: the user's answers of 2026-11-29 as quoted in the assignment and TASK.md, and
  findings `UI-DEP-WS2-B1-F6`, `-F8`, `UI-DEP-WS2-B4-F3`. No gated decision changes: the inspectable
  set and the manager entry's scope are untouched; only which listed items keep a link.
- Coordination revision 3, no notices. Manifest `logs/UI-DEP-WS2-B5-R1.evidence.json` validated
  against the digest (1 PASS, 3 FAIL retained, 1 NOT EXERCISED).

### Coverage and evidence

Executed by the reviewer (targeted only, `SQLX_OFFLINE=true`, `ui_department_ws2_test`):
`cargo test --locked --offline --lib -- department_workspace_ attention_` — 57 passed, 2 ignored,
including the new test (`logs/b5-r1-reviewer-targeted.txt`). Inspected: the tail of
`logs/b5-r1-without-change.txt` (the new test fails with the link forced off). Not run: the
decision tests that use the extracted source, clippy, fmt, the browser suite, any full gate.

Read: `managed_team_work`; `authorize_run_association`, `authorize_association_with_locks`,
`authorize_channel`, `authorize_reviewer_on`, `account_purpose_on`, the assembly of the decision
view and `visibility::project_on`; the new test in full; the two changed docs passages. Not
read: the `decision_source` extraction and the `Org::deciding` / `admitting` fixtures.

1. Page authorization against the listed set: equal by reading (see the `UI-DEP-WS2-B1-F6`
   resolution). Thread associations add only a thread-in-desk check the run's foreign keys
   already hold. Archived units: `authorize_channel` has no archive condition, and the workspace
   lists none of their items.
2. Subject kinds and payload: a read is the viewer path whatever the kind; payload and history
   are redacted by run level for a viewer below it; submission needs a listed reviewer. Reading
   only: the test parks a business decision; action approvals, token allowances and reply
   approvals were not exercised. What a desk reader sees on the page is main's existing rule; the
   change adds the link, not the access.
3. The test discriminates and matches the docs: link rendered through the route for the Ops
   lead; the page's read admits the Ops lead and the Support lead read-only and refuses an
   outside member. It calls `read_decision`, the page handler's one authorization, not the HTTP
   handler itself.
4. Docs: both passages agree with the code.

### Outcome

**PASS** for batch B5 at digest
`d1c8e7b26c132813aa227aec3167af55e2781dad7931c5fa04990f7ae4087db7`. No new findings.
`UI-DEP-WS2-B1-F6` resolved for decisions (escalation links remain off), `-F8` (a) fixed,
`UI-DEP-WS2-B4-F3` adopted. Unchanged from B4: the full gate has not been run on this tree.

### Process and instruction feedback

The author's first assumption about the page rule was wrong and the first test run caught it;
the failing log was kept under its own name this time. Nothing new to propose.

## UI-DEP-WS2-B6-R1 — batch review, B6 escalation links for managers — 2026-11-29

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B5 integrated" and "B6 —
  still-open items"; review [REVIEW.md](REVIEW.md); batch B6, stage batch review; phase `ws2`;
  worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`. Reviewer claude-fable-5-2,
  same context; effort requested medium, not observable.
- Review base = HEAD = `b1540d4b07887fd3c471d0a0f92d1754294e572d` (= `origin/main`; B1–B5 are
  committed there). The batch is the working tree on top.
- Digest `82992b785657fe3f0335f0a4d138fddc2b44261b0695f42263cb993b65734d5c` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Requirement: the user's "finish still open" after the B5 report; finding `UI-DEP-WS2-B1-F6`.
  The inspectable set and the entry's scope are unchanged; no gated decision moves.
- Coordination revision 3, no notices. Manifest `logs/UI-DEP-WS2-B6-R1.evidence.json` validated
  against the digest.

### Coverage and evidence

Executed by the reviewer (targeted only, `SQLX_OFFLINE=true`, `ui_department_ws2_test`):
`cargo test --locked --offline --lib -- department_workspace_ attention_` — 58 passed, 2 ignored,
including the new test and the delivery-link test on the hoisted helpers
(`logs/b6-r1-reviewer-targeted.txt`). Inspected: `logs/b6-r1-without-change.txt` (new test fails
with the kind removed). Not run: the decision tests, clippy, fmt, browser suite, any full gate.

Read: the `attention.rs` and docs diffs; `scope_access_on`, `case_scope_on`,
`payload_access_on`, the tail of `read_prelocked_on`; the refusal table's constraints; the
hoisted helpers; the new test's assertions (by extract, not in full). Not read: the changes to
the two test files that now import the helpers, the trail learning, HANDOFF.

1. Authorization: the page admits exactly a company member who can read the case's desk; the
   case's desk, principal and thread are the same `COALESCE(run, refusal)` values the list
   filters on, so every escalation listed for a manager opens for them. A refusal's thread is
   held in its desk by foreign key, so the thread check cannot fail for a listed item.
2. Disclosure and actions: the view carries the recipients' labels and delivery states and the
   case; payload is `Visible`, `Restricted` or `Unavailable` by the viewer's level, and
   `inspect_run` needs a privileged viewer. Acknowledge, reassign, the assignment options and
   cancel need a recipient or an owner/admin. This is what any reader of the desk could already
   open with the link; the change adds the link. What the page renders when the payload is
   restricted was not opened.
3. The test discriminates; the hoisted helpers are the former local ones (same constructor
   arguments, verified email, root member at the public level).
4. The docs sentence agrees with the code.

### Outcome

**PASS** for batch B6 at digest
`82992b785657fe3f0335f0a4d138fddc2b44261b0695f42263cb993b65734d5c`. No new findings;
`UI-DEP-WS2-B1-F6` closed. The full gate has still not been run on this tree.

### Process and instruction feedback

Nothing new.

## UI-DEP-WS2-B7-R1 — batch review, B7 goal filter in the bind-order model — 2026-11-29

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B7 — B1-F8 (b)…"; review
  [REVIEW.md](REVIEW.md); batch B7 (test-only), stage batch review; phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`. Reviewer claude-fable-5-2, same
  context; effort requested medium, not observable.
- Review base = HEAD = `3fab05bb16278940e7f53fc7a26153d1935ddbb6` (= `origin/main`).
- Digest `fd968c66eefe8d951038f4f2cbbb4f44cc29578e36534b4952d9c624f6fd8c94` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Requirement: the user's "yes, do it and push to main" to the proposal quoted in the
  assignment; finding `UI-DEP-WS2-B1-F8` (b). Coordination revision 3, no notices. Manifest
  `logs/UI-DEP-WS2-B7-R1.evidence.json` validated against the digest (1 PASS, 1 FAIL retained).

### Coverage and evidence

Executed by the reviewer: `SQLX_OFFLINE=true cargo test --locked --offline --lib --
run_list_query_binds_`, no database needed.
- First run: 1 passed, **1 failed** (`logs/b7-r1-reviewer-targeted.txt`), with the same message
  as the author's forced-off run. Cause: a stale test binary. The author's forced-off build
  finished about 10:42 and the test file was restored with its earlier modification time
  (10:38:37), so cargo did not rebuild (`Finished … in 2.35s`, no `Compiling`). The tree's
  content is correct; the build output was not.
- The reviewer then ran `cargo clean -p open_bots --profile test` (build output only; it removed
  19,437 files, 148 GiB, of this crate's accumulated test-profile artifacts) and reran: the
  crate recompiled and **2 passed** (`logs/b7-r1-reviewer-targeted-rebuilt.txt`).
Inspected: `logs/b7-r1-without-change.txt` (the `goal` shape fails without the model entry).
The outcome below was first written before the first run's result was read and stands only on
the rebuilt run.

Read: the whole diff (one test file); the bind order of `push_run_page` (binding, workflow,
state, department's two binds, goal, channels, finished-since, cursor, limit); `parameters`,
which calls `desk_parameters` once for the plain statement and again for the agent statement,
each of which is built by `push_run_page`; every reader of `shapes()` and `desk_parameters`.
`shapes()` and `workspace_shapes()` are unchanged, so `dump_run_list_query_shapes` and
`scripts/tests/run-list-query-plan.py` see the same list. No shape combines an agent with a
goal; the agent statement's second call is exercised by the existing `agent_desks_open` shape
and shares the helper.

### Outcome

**PASS** for batch B7 at digest
`fd968c66eefe8d951038f4f2cbbb4f44cc29578e36534b4952d9c624f6fd8c94`. No new findings;
`UI-DEP-WS2-B1-F8` closed. No reviewer finding of this phase remains open.

### Process and instruction feedback

A discriminating run that edits a file and then restores it with its old modification time
leaves a stale binary that later runs trust. Candidate (scope: this workflow's forced-failure
checks): after restoring, rebuild and rerun the passing check, and keep that log as the
evidence. Evidence: the two reviewer logs of this round. The reviewer also wrote this round's
pass into the records before reading its own first run's result, and corrected it here.

## UI-DEP-WS2-B8-R1 — batch review, B8 the full suite and the issues it reported — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B8 — the full suite and what it
  reported"; HANDOFF.md "Current state"; review [REVIEW.md](REVIEW.md); batch B8, stage batch
  review; phase `ws2`; worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`. Reviewer
  claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `d2152d1b2cec45cd75bc2454310a542432a1f606`. The batch is the working tree
  on top; main's three incoming commits are not part of it.
- Digest: assigned `415cd805…b595`, confirmed at the start; replaced during the round by
  `fd39f7c404fc0a57024dde08b631866c21ccd479bfb95d7b92489425b2bc195f` (one added learning file),
  confirmed after the update and again after saving these records. The reviewer's reading and
  checks of everything else were done on the first digest; the stated delta is that one file,
  which was read.
- Requirements: the user's "after that run full test suite and resolve any issues" and, on
  2026-11-30, resolve the non-Doop issues, commit and push, then Doop separately.
- Coordination revision 3, no notices, rechecked. Manifest `logs/UI-DEP-WS2-B8-R1.evidence.json`
  validated against the final digest (7 PASS, 4 FAIL retained).

### Coverage and evidence

Executed by the reviewer (author's environment file; no project edits; `scripts/check.sh` not
run):
- `node --test scripts/tests/knowledge-browser.mjs` on the real fixtures — pass; on the mutant
  fixtures (only `app.js` differs) — fails at line 95, the duplicate-prevented assertion
  (`logs/b8-r1-reviewer-knowledge-browser.txt`);
- `services/attribution`: `cargo test --locked --offline --lib` — 120 passed, 3 ignored,
  including both child-process tests (`logs/b8-r1-reviewer-attribution.txt`).
Inspected: the gate summary of `logs/b8-r1-full-check-rerun.txt` (39 PASS, 5 FAIL, the five
named in TASK.md). Not run or opened: clippy, the three formerly failing tests, the subset log,
the stress logs, the boundary-without-rg log, the first full run, the Doop logs.

Read: every source and script diff of the batch; the amended B4-R1 manifest's changed entries;
the new learning in full and one of the three other-session learnings in full, the other two by
header and a secret-pattern search only (no credential, URL or address found; their content is
another session's and was not checked for truth).

| Change | Judgement |
| --- | --- |
| Clippy edits | Nine field-init shorthands, nothing else. |
| Version assertion → `PREPARED_AGENT_VERSION` | Asserts the current preparation carries the current version, as the test's name says; a literal would go stale again at the next bump. Recorded in TASK.md as told to the user and as one line to revert. |
| B4-R1 manifest | Honest repair of a stale manifest; see `UI-DEP-WS2-B8-F1`. |
| `check.sh` physical work directory | Harmless elsewhere; reason documented in place. |
| Boundary check without `rg` | Now refuses (exit 2) where it silently passed; this closes a false green. |
| README | Matches what the gates need. |
| Knowledge browser test | Not weakened: the duplicate submit still happens while the first is pending, both snapshots and the single accepted submission are still asserted, and the mutant fails. The duplicate now follows the first submit by a timer tick instead of a later protocol call. `waitForLoadState` only orders the test's listener after the app's. |
| Attribution helper | The existing child-process scaffold moved into one helper; both tests pass through it. |
| New learning | Agrees with TASK.md's figures and with the test as written. |
| Doop deferral | Recorded item by item with causes found, what was ruled out and what is open; not presented as fixed. |

### Outcome

**PASS** for batch B8 at digest
`fd39f7c404fc0a57024dde08b631866c21ccd479bfb95d7b92489425b2bc195f`, as "non-Doop issues
resolved", **not** as a green gate: the last full run had five failing gates, two of which were
fixed afterwards and verified by focused runs only, and three are the deferred Doop items. One
optional finding, `UI-DEP-WS2-B8-F1`.

### Process and instruction feedback

The digest changed during the round again, by a learning note written after freezing (as in
D1-R1); the candidate recorded there stands. Nothing else new.

## UI-DEP-WS2-B10-D1-R1 — architecture gate, decision UI-DEP-WS2-B10-D1 revision 1 — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B10 — workflow workers chain a
  run's steps without waiting a poll"; review [REVIEW.md](REVIEW.md); batch B10, stage
  architecture gate (nothing implemented); phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`. Reviewer claude-fable-5-2, same
  context; effort requested medium, not observable.
- HEAD `6781cde21e5519ab91500edbf7b82e4a76a24949`. No digest was assigned for this gate and none
  was computed: a Doop gate run was writing in the worktree, and the review is of the decision
  text in TASK.md (a record file) against code at HEAD.
- Gated decision: `UI-DEP-WS2-B10-D1` revision 1. Requirement: the user's choice of 2026-11-30,
  "Wake worker on step done", as quoted in TASK.md.
- Coordination revision 3, no notices.

### Coverage and evidence

Read-only inspection; nothing executed (cargo was excluded by the assignment). Read:
`src/application/workflow/worker.rs` lines 1–340 (`run`, `process`, `process_once`, `execute_io`,
`complete_confirmed`, `fail_on_guard`, `WorkDisposition`); `fair_polling.rs` in full;
the head of `CANDIDATES_SQL`; the signatures and result types of `expire_run`, `resume_wait`
(`WaitProgress`), `park_*`, `advance_pure` (`BatchResult`, `BatchDisposition`), `complete_io`
(`CommittedWorkflowStep`), `retire_*`, `consume_message_receipts`; `src/application/AGENTS.md`
(read in D1-R1 of this phase) for the zero-delay and poison-batch rules. Not read: the
persistence implementations of those ports, `supervise_io`, how a failed handler result is
retried and when its job becomes claimable again, what creates `workflow_dispatch_demand`,
`src/infra/workflow.rs`, any existing worker tests. Statements about retry timing in
`UI-DEP-WS2-B10-D1-F2` are therefore questions the decision must answer, not established facts.

Holds: the 50 ms floor and one-scan-per-loop structure make any early-rescan scheme bounded;
`next_delay` as a pure function adds no async frame; claims and fencing are untouched, so a
rescan that finds a job another worker took is refused as today. Does not hold as written: that
two rescans reach the successor (F1), that `Advanced` means a next step is ready (F2).

### Outcome

Changes required. No pass for `UI-DEP-WS2-B10-D1` revision 1.
Actionable: `UI-DEP-WS2-B10-D1-F1` (medium), `-F2` (medium), `-F3` (low to medium), `-F4` (low).
Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

The gate was warranted (a concurrency pacing change in shared infrastructure) and the decision
text was specific enough to check against code. It sits in the ui-department phase although it
changes workflow workers for every plan; a separate plan or phase would give it its own records.
No instruction change proposed.

## UI-DEP-WS2-B10-D1-R2 — architecture gate recheck, decision UI-DEP-WS2-B10-D1 revision 2 — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "Decision D1, revision 2 (for
  the gate)" to the end of the file (revision 1 is kept above it, marked withdrawn); review
  [REVIEW.md](REVIEW.md); batch B10, stage architecture gate recheck; phase `ws2`; same worktree.
  Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- HEAD `6781cde21e5519ab91500edbf7b82e4a76a24949`; no digest (decision text against code; a Doop
  gate was writing in the worktree). Nothing implemented. Coordination revision 3, no notices.

### Coverage and evidence

Read-only; nothing executed. In addition to R1's reading: `lease_claim.rs` around the due-time
check, `batch.rs` (every place `continuation` is set, the eligibility query, the dispositions),
the three producers of `WaitProgress::Continued` (`agent_history/turn_waits.rs`,
`wait_commit.rs`, `workflow_tool_calls.rs`) and `reopen_job`. Still not read: `complete_io`'s
persistence and how the successor job row is created, `supervise_io`, the capacity and demand
code behind `claim_io`, `resume_finalization`.

Answers to the four challenges:
- (a) `Continued` → the candidate's own scope: **yes**. Each producer ends with
  `reopen_job(db, scope)`, which sets that job (`scope.job`, `scope.execution`) pending with
  `run_at = clock_timestamp()` and counts a continuation against the job's limit.
- (b) Successor as `PollWork::Job`: valid by reading. A fresh successor is a pending job with no
  wait; the `Job` branch resolves its kind and routes pure, wait, child, decision and I/O kinds
  as for a polled job. The poll's other classifications (deadline, expired lease, exhausted,
  receipt, wait) are snapshots the ports re-check: `claim_io` returns `None` for a job that is
  processing, exhausted or not due, and the pure batch checks eligibility under a row lock. A
  run whose deadline passes mid-chain reaches the ports' own deadline checks rather than
  `expire_run`; this rests on `process`'s documented re-run rule and was not traced.
- (c) A named successor that is not yet claimable: `claim_io` checks `run_at <= now` and returns
  `None`, so the handler does not run; the worker sees `Deferred`. What `Deferred` then does is
  `UI-DEP-WS2-B10-D1-F5`. Whether a committed completion can create a successor with a future
  due time was not established (creation code not read).
- (d) Fairness: per chain the bound is sound; per page it is not stated (F5).

### Outcome

Changes required, narrowly. No pass for `UI-DEP-WS2-B10-D1` revision 2.
`UI-DEP-WS2-B10-D1-F1`, `-F3` resolved; `-F2` resolved except the pure source; `-F4` resolved in
the plan. New: `UI-DEP-WS2-B10-D1-F5` (low to medium), `-F6` (low). The approach itself — continue
on the named successor through the unchanged `process()` — is sound and the reviewer has no
objection to it.

### Process and instruction feedback

Revision 2 answered each finding by ID and kept revision 1 in place, which made the recheck
direct. Nothing new.

## UI-DEP-WS2-B10-D1-R3 — architecture gate recheck, decision UI-DEP-WS2-B10-D1 revision 3 — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "Decision D1, revision 3 (for
  the gate)" to the end of the file; review [REVIEW.md](REVIEW.md); batch B10, stage architecture
  gate recheck; phase `ws2`; same worktree. Reviewer claude-fable-5-2, same context; effort
  requested medium, not observable.
- HEAD `6781cde21e5519ab91500edbf7b82e4a76a24949`; no digest (decision text against code).
  Nothing implemented. Coordination revision 3, no notices.

### Coverage and evidence

Read-only; nothing executed. Read revision 3 in full and, for F6, the replay result
(`batch.rs:398-432`) and `progression_result` (`:335-360`). Everything else reuses the reading
of R1 and R2; the same parts remain unread (successor job creation in `complete_io`,
`supervise_io`, capacity and demand behind `claim_io`, `resume_finalization`, the deadline path
when a run expires mid-chain).

Revision 3 against the findings: F5 and F6 are answered point by point (see their resolution
histories); points 1, 2 (I/O and waits), 5, the alternatives and the invariants are revision 2's,
already reviewed.

### Outcome

**PASS** for decision `UI-DEP-WS2-B10-D1` revision 3. `UI-DEP-WS2-B10-D1-F1`…`-F6` resolved in the
decision text; new optional `-F7` (records). The pass accepts the design and the verification
plan, not the tests, all of which are NOT EXERCISED. For the batch review to establish in code:
that a committed completion never names a successor with a future due time, or that `Deferred`
then ends the chain as stated; what happens to a run whose deadline passes mid-chain; the
measured before/after of the Doop document tests; and the stack budget with the loop in `run`.

### Process and instruction feedback

Three revisions in one sitting, each answering findings by ID. The earlier revisions' texts were
not kept (F7). Nothing else.

## UI-DEP-WS2-B9-R1 and UI-DEP-WS2-B10-R1 — batch reviews on one artifact — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B9 — the Doop stage" and "B10 —
  workflow workers chain a run's steps…"; review [REVIEW.md](REVIEW.md); batches B9 and B10, stage
  batch review; phase `ws2`; worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2`.
  Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `6781cde21e5519ab91500edbf7b82e4a76a24949`; one artifact for both rounds,
  digest `b138fbcb11622a089c276edf2e1e48bc2aef965165d9e74fa6a0998b4df82f99` (`LC_ALL=C`, GNU
  coreutils, exclusions unchanged), confirmed at the start and after saving these records.
- Gate for B10: `UI-DEP-WS2-B10-D1` revision 3. Coordination revision 3, no notices.
- Manifests validated against the digest: B9 (3 PASS, 1 FAIL retained), B10 (4 PASS, 1 NOT
  EXERCISED: the stack budget and whole suite, deferred to the final `scripts/check.sh`).

### B9 — coverage and evidence

Inspection only; `check-doop.py` and `check.sh` not run. Read the diffs of
`scripts/doop-test/ingress.py`, `integrations/doop/source.json`, `integrations/doop/README.md`,
`docs/doop-operations.md` and the changed lines of `integrations/doop/managed.patch`. Checked:
the patch file's SHA-256 equals `patch_sha256` in `source.json`; the patch delta is the
`flexAlignment` helper with its two read sites, one test wait and the `runnerQueue` test ages,
plus shifted hunk headers and index lines; the gate log ends `exit 0`; the retained service-test
output reads 2711 passed, 17 skipped; four acceptance reports are retained. Not done: comparing
the backports with upstream commits `3f1bd4e6` and `c306a992` (no access was attempted), counting
the acceptance PASS lines, running `doop-test.py`, the element-panel before/after logs.

The README section says what the retained image is, what the current package adds, that one of
the backports changes production bytes, and that a new image must be built and retained before
deploying; `docs/doop-operations.md` points to it. Nothing claims the retained image contains
the changes.

### B10 — coverage and evidence

Executed by the reviewer (author's environment, database `openbot_b10`):
`cargo test --locked --offline --lib -- workflow_chain_ workflow::worker::tests` — 9 passed
(`logs/b10-r1-reviewer-focused.txt`). Inspected: the tail of one Doop document run (37 passed, 1
ignored, 157.7 s). Not run: the forced-no-chain run, the Doop document tests, clippy, stack
budget, any full gate.

Read: the whole `worker.rs` diff; the outline of `chain_tests.rs` (helper and test names, not
bodies); the deadline checks in `batch_commit.rs` and `lease_claim.rs`.

Against decision revision 3: successors come only from the three helpers with the decided rules;
both `resume_wait` sites feed `wait_successor`; the polled candidate's page reactions are
unchanged and run before its chain; a successor's `Deferred` or `Unsupported` ends the chain
only and an error is logged; one `ChainBudget` per page is checked before each successor and
charged the successor's elapsed time; shutdown is selected around each successor; the loop is in
`run` and `process_step` is boxed as before, so no async level is added. The refactor of the
three park-then-resume branches keeps their behaviour.

The gate's four open points: a successor that is not due → `claim_io` gives `None`, the worker
sees `Deferred` and the chain ends (code read; whether such a successor can be created was not
established); a deadline passing mid-chain → refused by the ports, logged, expired by the next
poll (`UI-DEP-WS2-B10-F2`); timings → recorded by the author, one log's summary seen; stack
budget → NOT EXERCISED, deferred to the final full check.

### Outcome

- **`UI-DEP-WS2-B9-R1`: PASS** at digest
  `b138fbcb11622a089c276edf2e1e48bc2aef965165d9e74fa6a0998b4df82f99`. No findings.
- **`UI-DEP-WS2-B10-R1`: changes required.** The implementation matches the gated decision by
  reading; the verification does not match the plan the gate accepted. Actionable
  `UI-DEP-WS2-B10-F1` (medium); optional `UI-DEP-WS2-B10-F2`. `UI-DEP-WS2-B10-D1-F7` fixed.

### Process and instruction feedback

One artifact for two rounds worked because the two batches touch disjoint files; a correction to
B10 will change the digest B9 passed on, so B9's pass must be restated on the new digest (its
files unchanged). Candidate recorded under `UI-DEP-WS2-B10-F1`.

## UI-DEP-WS2-B10-R2 and UI-DEP-WS2-B9-R2 — correction recheck and restated pass — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B10 r1 review and corrections
  (for recheck `UI-DEP-WS2-B10-R2`)"; review [REVIEW.md](REVIEW.md); batches B10 (correction
  recheck for `UI-DEP-WS2-B10-F1`, `-F2`) and B9 (pass restated on the new digest); phase `ws2`;
  same worktree. Reviewer claude-fable-5-2, same context; effort requested medium, not
  observable.
- Review base = HEAD = `6781cde21e5519ab91500edbf7b82e4a76a24949`. Digest
  `795716d23e855f139c23d3efc5473b3b7d4baab1db890ebb4e5242008281b76c` (`LC_ALL=C`, GNU coreutils,
  exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-B10-D1` revision 3. Coordination revision 3, no notices. Manifests validated
  against the digest: B10-R2 (6 PASS, 1 NOT EXERCISED), B9-R2 (3 PASS, 1 FAIL retained).

### Coverage and evidence

Executed by the reviewer (author's environment, `openbot_b10`): `cargo test --locked --offline
--lib -- workflow::worker:: workflow_chain_` — 17 passed: the 8 new scripted-port tests, the 4
helper unit tests and the 5 database tests (`logs/b10-r2-reviewer-focused.txt`). Inspected: the
summary of `logs/b10-r2-forced-no-budget.txt` (three budget-dependent tests fail with the budget
forced open). Not run: clippy, fmt, the Doop document tests, the stack budget, any full gate.

Read: the eight test bodies in `worker_chain_tests.rs` (the scripted port above them by use
only), the one added `debug` line in `run`. The rest of `worker.rs` is as reviewed in R1.

B9: its five files have the same diff size as at R1, and the patch's SHA-256 is still
`586479ba…b21f`; nothing of B9 was reread.

### Outcome

- **`UI-DEP-WS2-B10-R2`: PASS** at digest
  `795716d23e855f139c23d3efc5473b3b7d4baab1db890ebb4e5242008281b76c`. `UI-DEP-WS2-B10-F1` fixed,
  `-F2` closed. No new findings. Not exercised and stated as such: the stack budget and the whole
  suite with the worker change, deferred to the final `scripts/check.sh`.
- **`UI-DEP-WS2-B9-R2`: PASS** restated on the same digest; B9's files unchanged since R1.

### Process and instruction feedback

Nothing new. The stale-binary risk noted at B7 did not recur here: the forced run's restore was
followed by a rebuild (the reviewer's run compiled the new tests).

## UI-DEP-WS2-B10-R3 — recheck after the final full gate — 2026-11-30

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "Final full gate (B8-F1) and what
  it found (2026-11-30)"; review [REVIEW.md](REVIEW.md); batch B10, stage recheck of one
  test-only change and one failure disposition; phase `ws2`; same worktree. Reviewer
  claude-fable-5-2, same context; effort requested medium, not observable.
- Review base = HEAD = `6781cde21e5519ab91500edbf7b82e4a76a24949`. Digest
  `f98a36563ca33dd1c1ccb3b92dd12922dd0c0749e39d1d6dcd89e960f88ff788` (`LC_ALL=C`, GNU coreutils,
  exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-B10-D1` revision 3. Coordination revision 3, no notices.

### Coverage and evidence

Read-only; no cargo (both suite gates were running in the worktree). Read: the diff of
`provisioning_dispatch_tests.rs` and the assertion after it; `wait_until_backends_are_blocked`
(`test_support.rs:746`); `Workers::start` and `ready()` in `local_agent_e2e_tests.rs`; the
failing test's two result lines and the gate summary lines of `logs/b10-full-check.txt`. Not
read: the cut-point test's body, the local-agent handler, `logs/b10-r3-provisioning-race.txt`,
the unfinished `logs/b10-r3-suites.txt`. No manifest was named for this round and none was
validated.

1. `provisioning_losing_an_address_race_is_a_conflict_refusal`: the cause holds. The shared
   helper returns when any backend of the shared test database waits on a lock; the test then
   counted its own `INSERT INTO addresses` waiters once and could read zero. The change polls
   that own count with the helper's bound (500 × 10 ms) and keeps the assertion `waiting > 0`
   and everything after it. It does not weaken the test; it removes a way to pass the wait
   without the condition the assertion needs.
2. The cloudroom timeout: retained as `UI-DEP-WS2-B10-F3`, an unresolved verification gap.

### Outcome

**PASS** for the R3 delta at digest
`f98a36563ca33dd1c1ccb3b92dd12922dd0c0749e39d1d6dcd89e960f88ff788`, **conditional** for the batch:
the worker change's acceptance now also depends on `UI-DEP-WS2-B10-F3` closing, that is on the
rerun of both suite gates with the cloudroom test passing in the stack-budget run. Until then
the stack budget with the worker change is FAIL in the one run that exercised it, not PASS.

### Process and instruction feedback

Nothing new.

Follow-up to `UI-DEP-WS2-B10-R3` (2026-11-30, same digest `f98a3656…f788`, recomputed; read-only):
the author's load investigation was reviewed (TASK.md "Rerun result and stop" and "F3
investigation", `logs/b10-r3-ab.txt`, `logs/b10-r3-load/alternating-summary.txt`, the head of
`ab2-off-3.txt` and of `trace-run-0dd05da0.txt`, `supervise.rs:40-70`, the heartbeat and guard
in `lease.rs`). `UI-DEP-WS2-B10-F3` is closed as not caused by B10, with the limits written in
its resolution history. Reviewer's position on acceptance: B10 is acceptable for commit on the
reviewed evidence (decision, code, focused tests, the A/B), with the database suite and the
stack budget recorded as **not passed on the final tree** because of machine load — FAIL and
stopped, not PASS and not "environment only" without the A/B reference. That is this
workflow's rule for confirmed unrelated failures; it is not a green gate, and whether to push
to main with the gate red is the user's decision ("push once everything is resolved"), not the
reviewer's or the author's. Separately worth its own item, outside this batch: an I/O step that
outlives its first heartbeat is interrupted when one renewal misses a 2.5 s bound.

## UI-DEP-WS2-B11-G1-R1 — architecture gate, decision UI-DEP-WS2-B11-D1 revision 1 — 2026-12-01

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B11: a step survives a renewal
  that fails while its lease still holds (2026-12-01)"; review [REVIEW.md](REVIEW.md); batch B11,
  stage architecture gate `UI-DEP-WS2-B11-G1` (nothing implemented); phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, branch `ui-departments-2`. Reviewer
  claude-fable-5-2, same context; effort requested medium, not observable.
- HEAD `51b379f3` (= `origin/main`). No digest was assigned or computed: the review is of the
  decision text against code at HEAD.
- Gated decision `UI-DEP-WS2-B11-D1` revision 1. Requirement: the user's "yes" to "Fix it in the
  worker so one late lease renewal doesn't end a running step…".
- Coordination revision 3, no notices for ws2.

### Coverage and evidence

Read-only; nothing executed. Read: `src/application/workflow/supervise.rs` in full;
`LeasePolicy` and `LeaseWindow` in `src/application/workflow/lease.rs`; `renew_io`, `renew_owned`
and `live_window` in `src/adapters/persistence/workflow/lease.rs`; the attempt and resolve
outcomes in `persistence_bound.rs`; which adapter files clear or set `lock_expires_at`; that no
non-test code updates a run's deadline. `execute_io` was read at B10. Not read:
`supervise_tests.rs`, `claim_io` and the capacity accounting beyond what the comments in
`renew_io` say, `release_io` and how each release cause is charged, the `Gate` helpers, the
evidence logs. Root `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md` and
`src/adapters/persistence/AGENTS.md` were read earlier in this phase and not reread.

Holds: the local `expires` is a lower bound on the database expiry after any failed or unresolved
renewal; retries keep heartbeat spacing, so at most two more renewals fit in a 30 s lease (10 s,
about 20 s, 27 s for fast errors); the 3 s lease keeps its present behaviour (retry at 1.5 s,
then stop); cancellation and the operation deadline stay first in both selects; the handler is
not polled during a renewal, as today. Does not hold or is not stated: F1–F4.

### Outcome

Changes required. No pass for `UI-DEP-WS2-B11-D1` revision 1.
Actionable: `UI-DEP-WS2-B11-F1` (medium), `-F2` (low to medium), `-F3` (low), `-F4` (low to
medium). Details in [agent-review-findings.md](agent-review-findings.md). The direction — keep
the confirmed window, stop when no renewal can land — is sound.

### Process and instruction feedback

The decision cites lines and bounds precisely, which made the arithmetic checkable. As with B10,
this is a workflow-engine change recorded under the ui-department phase. No instruction change
proposed.

## UI-DEP-WS2-B11-G1-R2 — architecture gate recheck, decision UI-DEP-WS2-B11-D1 revision 2 — 2026-12-01

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "Decision UI-DEP-WS2-B11-D1
  revision 2 (answers gate R1 findings F1–F4)" (revision 1 is kept above it); review
  [REVIEW.md](REVIEW.md); batch B11, stage architecture gate recheck; phase `ws2`; same worktree.
  Reviewer claude-fable-5-2, same context; effort requested medium, not observable.
- HEAD `51b379f3`; no digest (decision text against code); nothing implemented. Coordination
  revision 3, no notices for ws2.

### Coverage and evidence

Read-only; nothing executed. Verified against code: the `DatabaseTimeout` sources
(`persistence_bound.rs:334-366`, `adapters/persistence/mod.rs:168-176`); the failure recording
(`recovery.rs:204-222`, `:249`); the fence check in `workflow_tool_calls.rs:148-157`; the list of
files that call `lease::lock_fence`; `MonitoringService` in `domain/monitoring.rs`. R1's reading
of `supervise.rs`, `LeasePolicy` and `renew_io` is reused. Not read: the bodies of the other
fenced preparation paths, message publishing, `claim_io` and capacity accounting,
`release_io`, `supervise_tests.rs`, the gate helpers.

Arithmetic for a 30 s lease with 2 s retries capped at 27 s: a renewal that takes its whole
attempt bound gives retries at about 14, 18, 22 and 26 s and a stop at 28 s; timeouts that return
sooner give a few more. Each attempt holds the capacity row for at most its 2 s bound.

### Outcome

**PASS** for decision `UI-DEP-WS2-B11-D1` revision 2. `UI-DEP-WS2-B11-F1`…`-F4` resolved in the
decision text and plan; new optional `-F5`. The pass accepts the design and the verification
plan; every test is NOT EXERCISED. For the batch review: that the adapter maps only the
unresolved outcome to `DatabaseTimeout`; that the port doc states it; the bodies of tests (f) and
(h); and whether message publishing is fenced as the decision says.

### Process and instruction feedback

Revision 1 was kept in place this time. Nothing new.

## UI-DEP-WS2-B11-R1 — batch review, B11 lease supervision tolerates an unconfirmed renewal — 2026-12-01

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "Gate result and implementation
  (B11)"; review [REVIEW.md](REVIEW.md); batch B11, stage batch review; phase `ws2`; worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2`. Reviewer claude-fable-5-2, same
  context; effort requested medium, not observable.
- Review base = HEAD = `51b379f3` (= `origin/main`); the batch is the working tree on top. Digest
  `fb607353c32872ca04f6592977bf372d9317d3bd8ad4c4216285ac1643b59d72` (`LC_ALL=C`, GNU coreutils,
  exclusions unchanged), confirmed at the start and after saving these records.
- Gate `UI-DEP-WS2-B11-D1` revision 2. Requirement: the user's "yes" to fixing the worker so one
  late lease renewal does not end a running step. Coordination revision 3, no notices.
- No evidence manifest exists for this round (`UI-DEP-WS2-B11-F6`).

### Coverage and evidence

Nothing executed by the reviewer: the author's Doop document test run held cargo in this
worktree during the review. Inspected: the summary lines of `logs/b11-focused.txt` (1115 passed,
0 failed, 1 ignored) and `logs/b11-old-supervision-discrimination.txt` (5 failed, 2 passed with
HEAD's `supervise.rs`).

Read in full: the diffs of `supervise.rs`, both `lease.rs` files and `lease_tests.rs`; the new
`lease_unconfirmed_tests.rs`; the added unit tests. Checked: `supervise_io` is the only
production caller of `renew_io`; `message_publish.rs` carries the fence in its writes (grep of
the fence uses, not a full read). Not read: `resolution_gate` helpers, `cancel_run_on`,
`release_io`, the unchanged parts of `supervise_tests.rs`.

Against decision revision 2:
- Tolerated: `DatabaseTimeout` and a guard elapse; any other error stops at once with
  `Persistence`; a refusal stops with `LeaseLost`; success `continue`s with the new window.
- Retry at `min(now + retry_delay, expires − persistence_deadline)`; stop when `now` is not
  before that latest instant or the subtraction underflows. The cancel, deadline and expiry arms
  are unchanged and first.
- The adapter maps only the error out of the ambiguous attempt's `resolve` to `DatabaseTimeout`;
  that error is always the unresolved one or the already-timeout not-applied. `Attempt::Failed`
  errors pass through unchanged. The port doc states the contract.
- A warning per tolerated failure with company, run, job, the error and the time left.

Tests against their claims:
- Unit, paused time, 12 s lease: renewals at exactly 4 and 6 s then `Ready`; 4, 6, 8, 9 s then
  `Persistence`; a hang gives 4 and 9 s then `LeaseLost` at expiry; other errors one renewal then
  `Persistence`; a timeout then a refusal gives `LeaseLost` at 6 s; the 3 s lease retries at
  1.5 s. The instants are asserted exactly, so a change of spacing or of the stop rule fails.
- (f) real backends: the first renewal is unconfirmed and the handler still alive; a competitor's
  claim during the window gets nothing; supervision stops and the handler's drop instant is at
  or before the local expiry; after the stalled renewals abort, a claim succeeds only at or after
  that expiry, as attempt 2; a completion under the old fence returns `Ok(None)`; two attempt
  rows, one processing. This is the no-overlap property.
- (g) unconfirmed, then a window, then `Ready` and one completed attempt.
- (h) unconfirmed, cancel, then a refused renewal, `LeaseLost`, handler dropped before expiry,
  nothing completed (wording note in `UI-DEP-WS2-B11-F7`).

### Outcome

**PASS** for the code at digest
`fb607353c32872ca04f6592977bf372d9317d3bd8ad4c4216285ac1643b59d72`, by inspection and the
author's retained runs; the reviewer ran nothing. Before acceptance: `UI-DEP-WS2-B11-F6` (the
manifest), and the three checks the author lists as still to run — the Doop document tests, the
full database suite and the stack budget — which are NOT EXERCISED. Optional
`UI-DEP-WS2-B11-F7`. `UI-DEP-WS2-B11-F5` closed.

### Process and instruction feedback

Gate, two revisions, implementation and a discrimination run in one day; the gate's "for the
batch review" list was answered point by point. The manifest was skipped for the first time in
this phase. No instruction change proposed.

Follow-up to `UI-DEP-WS2-B11-R1` (2026-12-01, same digest): in
`logs/b11-old-supervision-discrimination.txt` the two passing tests are unrelated ones the name
filter also matched (`delivery_pane_distinguishes_an_unconfirmed_outcome…`,
`direct_public_settings_unconfirmed_create…`), not "the two unit tests that keep today's
behaviour" as TASK.md says. The run shows unit tests (a) and (e) and database tests (f), (g), (h)
failing against HEAD's `supervise.rs`; unit tests (b), (c) and (d) were not in that run, so their
discrimination is by reading only ((b) and (c) assert renewal instants the old code cannot
produce; (d) is today's behaviour). To be corrected with `UI-DEP-WS2-B11-F6`.

## UI-DEP-WS2-B11-R2 — correction recheck, B11 — 2026-12-01

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md) "B11 acceptance criteria and
  verification mapping (finding F6)"; review [REVIEW.md](REVIEW.md); batch B11, stage correction
  recheck for `UI-DEP-WS2-B11-F6`, `-F7`; phase `ws2`; same worktree. Reviewer claude-fable-5-2,
  same context; effort requested medium, not observable.
- Review base = HEAD = `51b379f3`. Digest
  `75b8468bd6cb30eb9743d618966f4cedf5e641de6e7771618af8efa1960f9946` (`LC_ALL=C`, GNU coreutils,
  exclusions unchanged), confirmed at the start and after saving these records. Gate
  `UI-DEP-WS2-B11-D1` revision 2. Coordination revision 3, no notices.
- Manifest `logs/UI-DEP-WS2-B11-R2.evidence.json` validated against the digest (4 PASS, 1 NOT
  EXERCISED).

### Coverage and evidence

Nothing executed by the reviewer. Checked: the code delta since `fb607353…` is test (h)'s doc
comment (the other files' diff sizes are as at R1); the mapping table and the corrected
discrimination account in TASK.md; the manifest entries; the summary of
`logs/b11-db-unconfirmed.txt` (3 passed, 17 s). `logs/b11-static.txt` holds a cached Clippy rerun
taken before the comment edit; fmt on the final tree was not re-established by a retained run
after it, which for a doc comment the reviewer accepts.

### Outcome

**PASS** at digest `75b8468bd6cb30eb9743d618966f4cedf5e641de6e7771618af8efa1960f9946`.
`UI-DEP-WS2-B11-F6` fixed, `-F7` closed; no open reviewer finding in B11. B11-AC6 — the Doop
document tests alone, the full database suite and the stack budget — is NOT EXERCISED; those
results are later evidence against this digest and are not covered by this pass. The reviewer
ran no test in either B11 batch round.

### Process and instruction feedback

Nothing new.
