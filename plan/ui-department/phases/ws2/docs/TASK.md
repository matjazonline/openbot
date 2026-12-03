# UI-DEP ws2 — department workspace on main

- Phase: `ws2` (all four plan batches, sequential). IDs: `UI-DEP-WS2-…` (e.g. `UI-DEP-WS2-D1`,
  `UI-DEP-WS2-B1-R1`, `UI-DEP-WS2-B1-F1`).
- Workflow: `implement-opus-reviewed-2_4` (skill under `.claude/skills/` of this worktree).
- Record root: `/Users/mac02/orca/workspaces/openbot/ui-departments-2/plan/ui-department/phases/ws2/docs`.
- Root/author (A): Claude Opus 5.5. The user authorized root authorship on 2026-11-21 without
  confirming `xhigh` effort; record the actual effort if `/effort status` is reported.
- Reviewer (B): requested Fable / medium, independent context (general-purpose, not fork), spawned
  2026-11-21 for D1-R1; agent ID `a32196d23139f48ce`. Root = A, no separate author agent.
- Context: `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` unset; the user declined adding it. Default
  auto-compaction; no 75% compaction claim.
- Worktree / branch: `/Users/mac02/orca/workspaces/openbot/ui-departments-2`, `ui-departments-2`.
- Starting commit = origin/main at creation: `a1cdb2d56acfa20481f787665258db253c7fc465`.
  No review base or digest yet.
- Pre-existing uncommitted changes made while preparing the phase (preserve):
  `plan/ui-department/**` (copied plan, byte-identical mockups, README revision banner,
  this record directory, COORDINATION.md); `src/main.rs` five plan paths in
  `NO_BACKWARD_COMPATIBILITY_NOTES`; two untracked `.trail/learnings/` files carried from the
  superseded worktree.
- Snapshot exclusions (use unchanged for A, B and root, always with `LC_ALL=C`):
  `plan/ui-department/phases/ws2/docs`, `plan/ui-department/COORDINATION.md`.
- Coordination: `/Users/mac02/orca/workspaces/openbot/ui-departments-2/plan/ui-department/COORDINATION.md`,
  revision 2 (r2 only assigns the ws2 owner), no notices. Last checked 2026-11-21.
- Resources (owned by ws2, disposable, created 2026-11-21 on the shared localhost:5432 PG 18.7
  server, UTF8 / en_US.UTF-8): databases `ui_department_ws2_schema` (migrations + SQLx prepare)
  and `ui_department_ws2_test` (TEST_DATABASE_URL). Build dir: this worktree's `target/`.
  Shell variables: `UI_DEPARTMENT_SCHEMA_DATABASE_URL=postgres://mac02@localhost:5432/ui_department_ws2_schema`,
  `UI_DEPARTMENT_TEST_DATABASE_URL=postgres://mac02@localhost:5432/ui_department_ws2_test`.
- Status: IN PROGRESS (2026-11-21). origin/main fetched: still `a1cdb2d5`, no fast-forward needed.
  Plan re-baseline and gate D1 in progress; no implementation, review or verification yet.

## User product decisions — 2026-11-21 (AskUserQuestion)

| Question | Answer |
| --- | --- |
| Need attention for a non-admin department manager | **Leads see their subtree**: extend team attention to managers for desks in their managed subtree they can view (widens main's admin-only TeamWork within this workspace; new authority rule + tests) |
| Spend vs cap | **Show on detail page**: spend/cap panel on department detail for its managers, reusing main's spend-by-department read, labelled subtree-counted |
| Run metrics | **Direct desks**: count runs on directly owned desks, as the run board's department filter; label it |
| Plan08 goal units | **Integrate when it lands**: build against main; recheck main before each batch |


## Original requirements

`plan/ui-department/README.md` and `01-…` to `04-…`, mockups `plan/ui-department/mockups/`
`map.png`, `directory.png`, `department-detail.png` (byte-identical to
`artifacts/department-ui-mockups/organization-v2/01-…`, `02-…`, `03-…` in the superseded worktree).
They predate Plans 04–07 on main; the re-baseline in HANDOFF.md is step 1.

## Batches

| Batch | Document | Gate | Status |
| --- | --- | --- | --- |
| D1 | Re-baselined plan decisions (read model, authority, metrics, icon) | Architecture gate before B1 | accepted r2 (D1-R2) |
| B1 | 01 read models, metrics, authority, icon, avatars | — | accepted in phase (B1-R4, base `84746971`) |
| B2 | 02 map and directory | — | accepted in phase (B2-R2, digest `d33f419a…`) |
| B3 | 03 department detail and actions | — | accepted in phase (B3-R2 PASS, digest `4b77fbdb…`) |
| B4 | 04 integration and final full gate | — | accepted in phase (B4-R2 PASS, digest `503fda21…7486`); full gate not run (user-narrowed) |
| B5 | User decisions after acceptance: B1-F6 decision links, B1-F8 docs line, B4-F3 log names | — | accepted in phase (B5-R1 PASS, digest `d1c8e7b2…7db7`) |
| B6 | Still-open items: escalation links for non-admin managers | — | accepted in phase (B6-R1 PASS, digest `82992b78…4d5c`); committed and pushed to main |
| B7 | B1-F8 (b): goal filter in the run-list bind-order model (test only) | — | accepted in phase (B7-R1 PASS, digest `fd968c66…8c94`); committed and pushed to main |
| B8 | Full suite (`scripts/check.sh`) and the issues it reported | R1 | accepted in phase; Doop items deferred to the next stage |
| B9 | The Doop stage: the gate's deferred Doop items | — | in review (R1) |
| B10 | Workflow workers chain a run's steps without waiting a poll | — | in review (R1) |

Focused checks per batch are those listed in each document (revised by D1). Final gate:
`scripts/check.sh` including the database-backed suite, `scripts/tests/departments-browser.sh`
(to be ported) and `scripts/stack-budget.sh`.

## Architecture decision UI-DEP-WS2-D1 / revision 1 (gate before B1)

Source of truth: the re-baselined plan README and 01–04 (revised in place 2026-11-21) and
`docs/departments.md` on main. Each item: decision · invariants · failure modes.

1. **Icon persistence.** `departments.icon text NOT NULL DEFAULT 'team'` with CHECK allowlist
   (`building, team, chart, headset, coins, gear`), edited in place in
   `migrations/20260817000000_init_schema.sql`; owned disposable DBs reset, no backfill/decoder.
   Domain `DepartmentIcon` enum on `Department`; optional on `DepartmentWrite`, tri-state-free
   `Option<DepartmentIcon>` on `DepartmentEdit`; carried through `insert_department_on`, edit
   merge, every SELECT mapping, JSON create/PATCH/GET, the create/edit forms. Root bootstrap
   (`company/root.rs::bootstrap_root_on`) inserts `building`. · Every stored row has one known
   icon; edit follows the existing name/charter authority. · Unknown stored value → internal
   error (visible); unknown API/form value → 400/422; CHECK rejects raw SQL writes.
2. **One authorized read path.** New application module `src/application/department_workspace/`
   coordinates existing use cases: `readable_company`; `DepartmentUseCases::visible_departments`
   (structure) and `managed_units` (management); `AttentionUseCases::read_context` (readable desks
   + their departments). **Inspectable desks** = readable desks whose department ∈ managed — the
   batch form of `WorkflowOperation::Inspect` on a desk (`authorization.rs:250-269`). A focused
   workspace read port (Postgres in `adapters/persistence/department_workspace/`) serves only
   structural batch summaries and paged rosters/desks/runs/events. No SQL or authorization in
   HTTP/HTML. · Every operational number is of work the reader could open run-by-run; structure
   follows `GET /departments`. · Selected/foreign/invisible department → 404; infrastructure
   errors propagate, never zeros; hidden ancestors never named (“Parent unavailable” group).
3. **Capabilities.** Move `manages`/`manages_placement`/`assigns_roles`/`manages_members`/
   `manages_root` out of `pages/company_departments.rs` into an application
   `DepartmentCapabilities` (managed set + membership), used by both the Departments tab and the
   workspace; caps and desks follow `manages`. · Links only; each write still checks its target.
   · No behavior change to the existing tab (its tests stay green).
4. **Run metrics.** Reuse `WorkflowReads::run_board_counts(company, RunBoardScope::default(),
   cutoff)`; keep counts whose target is an inspectable desk; map desk → department. Running/
   Waiting/Queued are current; Done = `Succeeded` with `finished_at >= cutoff` where cutoff is UTC
   midnight (Today) or now−7d/−30d. Direct ownership only; summary = Σ visible cards (each counted
   item sits on one inspectable desk); company-associated and direct-address runs excluded and
   labelled. · Top-level only (board's `parent_run_id IS NULL`); no per-card query. · A failed
   count read fails the snapshot.
5. **Attention.** Extract the source relation of `ATTENTION_SQL` into a shared CTE; add a
   grouped-by-desk count over the TeamWork view using the same binding (`company_items=false`,
   `direct_items=false`, inspectable desks). New named entry beside `AttentionUseCases::list` lets
   a non-admin **manager** read TeamWork for inspectable desks only (user decision); `list` itself
   unchanged; owner/admin unchanged; plain member refused (404). Destinations: keep the source
   `href`; B1 proves which kinds a non-root lead's destination accepts and nulls the rest with
   next-action text. · Count equals the listed set for the same scope. · Unavailable destinations
   are explicit, not dead links.
6. **Bounded reads.** Pages default 50, max 100; previews 3 attention / 3 runs / 5 members /
   5 desks; map ≤100 department nodes with explicit continuation; search ≤200 chars; enums and
   cursors validated at the boundary; existing query timeout.
7. **Spend panel.** Detail Overview for managers of the department: `CompanyUseCases::
   unit_budget_states`, read-only, labelled subtree-counted UTC day/month, link to the existing
   caps form. Non-managers: no call, no panel.
8. **Activity.** Paged `workflow_run_events` over the department's inspectable desks (stable
   `(at, run, sequence)` cursor) plus the existing `administration_history` card for managers.
9. **UI.** Existing Rust/htmx shell, `UiSection::Departments`, native SVG/DOM tree, 30 s bounded
   refresh with scope/generation fencing, focus preservation; port the superseded B2/B3 UI and
   browser suite, adapted.

Not gated (routine, batch review only): avatar enrichment, renderer structure, CSS, JS details.

### Contract impact

| Changed contract | Producers / consumers / equivalent surfaces | Disposition | Focused checks |
| --- | --- | --- | --- |
| `departments.icon` + `Department.icon` | init schema; root bootstrap; `insert_department_on`; edit merge; all department SELECT mappings (`trail grep "FROM departments"`); JSON API; Departments-tab forms; 13 test INSERT helpers (column default) | change producers; consumers read the field; fixtures rely on default | DB round-trip, API reject, form tests, `department_` filter |
| `DepartmentWrite`/`DepartmentEdit` | department use cases, HTTP routes (JSON + UI forms), onboarding, Agent Builder/other creators | add optional field; exhaustive literal search for struct literals | all-target compile + existing department tests |
| `DepartmentCapabilities` (moved) | `pages/company_departments.rs`, new workspace pages | move, both callers use it | existing `department_ui_`/`ui_departments_` tests unchanged + new |
| `ATTENTION_SQL` source CTE | `list_attention`, new grouped count | textual extraction; list behavior unchanged | existing attention tests + count==list equivalence |
| Attention manager entry | new; `AttentionUseCases::list` unchanged | additive | child lead / member / admin cases |
| `run_board_counts` | reused as-is | unchanged | board tests unaffected; new DB metric tests |
| Shell rail `UiSection` | mailbox shell, all pages | add variant | rail/page tests, `sse-navigation.mjs` |

### Acceptance mapping (planned, NOT EXERCISED)

| Criterion | Production path / case | Decisive assertion | Planned check | Status |
| --- | --- | --- | --- | --- |
| AC1 icon (01 §5) | schema + use case + API + form | round-trip each value; bad value 400 and CHECK error; root = building | `department_workspace_icon_*` DB/API | NOT EXERCISED |
| AC2 authority (01 §1) | workspace service with real grants | per role: visible set, inspectable desks == per-desk `authorize(Inspect)`, no foreign/hidden ids in output | `department_workspace_authority_*` DB | NOT EXERCISED |
| AC3 metrics (01 §3) | `run_board_counts` + mapping | six states, child excluded, UTC midnight boundary, 7/30d, retry, summary == Σ cards, non-desk excluded | `department_workspace_metrics_*` DB | NOT EXERCISED |
| AC4 attention (01 §3, user) | shared CTE count + manager entry | count == listed items; child lead subtree only; member 404; admin unchanged | `department_workspace_attention_*` DB | NOT EXERCISED |
| AC5 bounds (01 §4) | port paging | caps don't cap totals; stable paging no dup/omit; >100 nodes continuation | `department_workspace_paging_*` DB | NOT EXERCISED |
| AC6 capabilities | moved predicates | identical link sets on Departments tab; workspace menus per Administration table | existing + `department_workspace_menu_*` | NOT EXERCISED |
| AC7 map/directory (02) | routes + HTML + JS | URL state, selection, search/sort/paging, races | route tests + `departments-browser.mjs` | NOT EXERCISED |
| AC8 detail (03) | five tabs, spend, activity, admin history | real links; spend managers only | route + DB + browser | NOT EXERCISED |
| AC9 integration (04) | shell/CSS/CI/docs | full gate green | `scripts/check.sh`, browser suite, stack budget | NOT EXERCISED |

### Acceptance mapping — B1 results (2026-11-22)

| Criterion | Exercised by | Decisive assertion | Status |
| --- | --- | --- | --- |
| AC1 icon | `department_workspace_icon_round_trips_and_the_schema_refuses_unknown_values` (DB), `_icon_json_round_trip_and_unknown_choice` (API), `_icon_form_field_parses_known_choices_only` (form) | every value round-trips; root is `Building`; CHECK refuses an unknown stored value; JSON extractor refuses unknown/cased values (422); form refuses unknown (400); PATCH without icon keeps it | PASS (B1 part; picker UI is B2/B3) |
| AC2 authority | `_authority_inspectable_desks_equal_per_desk_inspect`, `_authority_restricted_states_and_hidden_parents` | inspectable set == per-desk `authorize(Inspect)` for each role; hidden parent shows `parent_unavailable`; member sees no totals; unknown/hidden ids refused | PASS |
| AC3 metrics | `_metrics_states_windows_ownership_and_summary`, unit `_window_cutoffs_are_utc_midnight_and_rolling_days` | six states mapped; 1 ms before UTC midnight excluded from Today; Week/Month rolling; current desk ownership; non-desk runs excluded; summary == Σ cards | PASS, **gap**: desk-bound retried run (stand-in cited above) |
| AC4 attention | `_attention_counts_match_items_and_follow_inspection`, `_attention_delivery_link_only_for_administrators`, `_attention_count_query_plan`, existing `attention` filter (31) | per-desk count == listed items; lead sees subtree only, other department `NotFound`; member `NotFound` on list and counts; admin list unchanged; delivery href only for admins | PASS (realistic-volume plan NOT EXERCISED) |
| AC5 bounds | `_paging_previews_cursors_and_desk_readability`, `_paging_listing_over_the_node_limit`, unit `_cursors_are_scoped_bounded_and_not_forgeable_into_other_lists`, `_request_values_accept_only_known_choices` | previews capped, totals not; members/desks paged without dup/omit; foreign-list cursor refused; >100 nodes continue, summary complete; limits 0/101 refused | PASS |
| AC6 capabilities | existing `department_` (141), `delegated_admin_` (79), `administration_audit_` (10), `unit_budget_usage_page_` (3), `unit_model_default_` (10), `access_mode_ui_` (3) | moved predicates keep the Departments-tab behaviour | PASS (B1 part; workspace menus are B2) |
| AC7–AC9 | — | — | NOT EXERCISED (B2–B4) |

Other B1 checks: `cargo sqlx prepare --check -- --all-targets` vs `ui_department_ws2_schema`
PASS (`logs/b1-sqlx-prepare.txt`, migration installed with matching checksum);
`cargo test --test source_modules` 8 PASS (`logs/b1-source-modules.txt`); `cargo fmt --check` PASS.
After those, refusals in `_attention_counts_match_items_and_follow_inspection` were tightened from
`is_err()` to `Err(AppError::NotFound(_))` (test-only, no query change); rerun
`cargo test --lib department_workspace_` **14 PASS** (`logs/b1-workspace-try8.txt`).

Per-batch focused checks: B1 `cargo test --lib department_workspace_` + `department_` + attention
tests (DB-backed); B2/B3 add route filters and the browser suite; B4 full gate (TASK §Batches).

### D1 r1 gate artifact

Review base = HEAD = `a1cdb2d5`; digest `3f317815617e750dc7bc9e11fd8fa4a47a9eefbeb856059e260fa0a6b62404cd`
(`LC_ALL=C`, GNU coreutils first on PATH, exclusions unchanged). Gate round `UI-DEP-WS2-D1-R1`
assigned to B (Fable/medium) on 2026-11-21.

### Baseline checks (before any implementation edit)

| Command | Result | Log |
| --- | --- | --- |
| `SQLX_OFFLINE=true cargo check --locked --offline --all-targets` (cold, HEAD `a1cdb2d5` + plan-only delta) | PASS, 0 warnings, 5m37s | `logs/cold-check-baseline.txt` |

## Architecture decision UI-DEP-WS2-D1 / revision 2 (corrections for D1-R1)

Revision 2 = revision 1 plus these amendments; where they conflict, revision 2 wins.

- **F1 — single authority derivation.** One application function,
  `DepartmentWorkspace::scope(viewer, company, window)`, derives everything from current state:
  company access, visible departments, managed set, readable desks (`AttentionUseCases::read_context`)
  and `inspectable = readable ∩ {desk | desk.department ∈ managed}`. Callers pass only viewer,
  company, window and optional department/cursor; no caller-supplied desk list exists on any
  public signature. The resulting `WorkspaceScope` is constructible only inside the module (private
  fields). Metrics, attention list, attention count, run previews/Work page and activity all take
  that scope; AC2's `authorize(Inspect)` equality test targets this function. The manager attention
  entry (`AttentionUseCases::managed_team_work(viewer, company, department: Option, cursor, limit)`)
  derives the same intersection itself via shared helper, refuses (404) a reader with no managed
  department, and is the **only** caller of the new grouped count (`AttentionPersistence` method
  is `pub(crate)`-reached solely through it). It binds `company_items=false`, `direct_items=false`.
  `AttentionQuery.manager` = `administers_company()`: for a non-admin manager it is `false`, which
  nulls run-failure / reconciliation / binding-refusal hrefs exactly as main does for
  non-admins; the entry additionally nulls `delivery_failure` hrefs for non-admins (`/ui/deliveries`
  is company administration). Decision and escalation-decision hrefs are kept; their routes
  authorize independently, and B1 tests what a non-root lead gets. A link may be enabled for a
  kind only with a test showing its destination opens for a non-root lead. Nulled items show their
  next-action text with “Open from the run board” unavailable-destination copy.
- **F2 — discriminating cases (added to AC2/AC4/AC3).** (i) A child lead reading the parent's
  desk through the one-step grant without managing it: excluded from inspectable, its runs and
  attention absent. (ii) For a non-admin manager, company-associated and direct-address attention
  items and runs are absent. (iii) The grouped count is exact over the source relation (no working
  set); `count == list` is asserted below the list's working set, and a fixture above a lowered
  working set asserts the count stays exact while the list reports `truncated`. (iv) Per-kind href
  assertions for a non-admin manager: delivery/run/binding null, decision/escalation as tested.
  (v) Summary == Σ visible cards asserted for attention as well as runs.
- **F3 — desk listing.** Desks tab/preview list every owned desk of a visible department
  (`DepartmentDesk`, as main); open links only for readable desks; Configure for managers even on
  unreadable desks. Plan 03 revised accordingly.
- **F4 — inventory.** Icon contract also covers `docs/departments.md` (field table, JSON API rows,
  updated in B4 or B1) and every `Department {…}` / `DepartmentWrite {…}` struct literal in tests
  (exhaustive `trail grep` before editing). HANDOFF corrected.
- **F5 — slow-read signal.** The workspace snapshot records per-phase timings (counts, attention,
  rosters) and logs a warning past the run board's 500 ms threshold, mirroring
  `warn_if_run_board_is_slow`; B1 records EXPLAIN for the 30-day count and grouped attention count.

### D1 r2 recheck artifact

Digest `52a18e8d6231e469aa9c0ac18d431bd9733df25c38eae4787882a870f7a233c1` (same exclusions, `LC_ALL=C`).
Delta from r1 artifact: `plan/ui-department/03-department-detail.md` (F3 desk scope) and the new
untracked learning `.trail/learnings/2026-11-21-department-workspace-shows-managers-their-own-mac02.md`
written by root during R1 (root's trail note; cause of B's end-of-round digest mismatch). It is
in-scope repository content, so it is hashed, not excluded. Recheck round `UI-DEP-WS2-D1-R2`.

## D1 gate accepted — 2026-11-21

`UI-DEP-WS2-D1` revision 2 PASSED by B in round `UI-DEP-WS2-D1-R2` (no new findings; F1–F3 fixed,
F4–F5 adopted) for digest `52a18e8d6231e469aa9c0ac18d431bd9733df25c38eae4787882a870f7a233c1`,
recomputed by root after the pass. Inspection-only gate: the acceptance mapping stays NOT
EXERCISED. B's carried observation for B1: settle the unavailable-destination copy (“Open from
the run board” presumes the run board is reachable) by the non-root lead destination tests.
Coordination r2 rechecked, no notices. B1 implementation started.

## B1 implementation checkpoint — 2026-11-22

Implemented (compiles, `cargo check --all-targets` clean; tests pending):
- Icon: init schema column + `departments_icon_known`; `DepartmentIcon` (domain); `Department.icon`;
  `DepartmentWrite.icon`/`DepartmentEdit.icon`; insert/update/SELECT mapping; root bootstrap
  `building`; JSON create/PATCH `icon`; Departments-tab form select + parser (400 on unknown).
- `DepartmentPrincipal.avatar` from `PRINCIPAL_CHOICE` (agent/user `avatar_url`, parsed).
- `DepartmentCapabilities` in `use_cases/department.rs`; `company_departments.rs` delegates.
- Attention: `attention_sources!` shared by `ATTENTION_SQL` and `ATTENTION_DESK_COUNTS_SQL`;
  generic `bind_attention`; `AttentionPersistence::attention_desk_counts`;
  `AttentionUseCases::{inspection, managed_team_work, managed_team_work_counts}`, `InspectionContext`.
- `DepartmentPersistence::{summaries, member_page, desk_page}` (Postgres).
- `src/application/department_workspace/` (`mod.rs`, ported `request.rs`, `cursor.rs`):
  `DepartmentWorkspace::{scope, listing, snapshot, members, desks, attention_page}`; metrics from
  `run_board_counts`; work preview from `run_board_cards` with SQL-side inspectable desks.
  Wired as `AppState.department_workspace`.

Focused results so far: schema DB `cargo sqlx migrate run` PASS (`logs/b1-migrate.txt`); existing
`cargo test --lib attention` 28 PASS after the SQL split (`logs/b1-attention-existing.txt`).

### B1 test iterations and a named gap

- try2: 7/7 fixture failures — the root has no `own` desk record (its desks are not created by a
  department command); the fixture now maps only child departments' own desks.
- try4: 9 PASS / 1 FAIL — the metrics test forced `failed → running` with a plain write, which
  `guard_workflow_run_transition` correctly refuses (a retry needs the reopened job and the retry
  receipt). **Gap (stand-in):** a desk-bound *retried* run is not exercised; `retryable_fixture`
  only builds company-associated runs. The workspace counts a run by its current state from
  `run_board_counts`, whose retry behaviour main proves in
  `run_finished_at_clears_on_retry_and_restamps_later` (finished_at cleared, so not "done").
  What that does not prove: the workspace path itself on a retried desk run.
- try6: 10 PASS / 1 FAIL — after Support's only desk moved to Ops the owner saw Support as
  restricted. **Refinement of D1 item 2 (flag for B1 review):** a card's metrics show when the
  reader inspects one of its desks, *or* manages it and it owns no desks (honest zero); otherwise
  restricted (`mod.rs` `build_card`). An ancestor lead without desk grants stays restricted.
- Query plans: `department_workspace_attention_count_query_plan` prints `EXPLAIN (ANALYZE,
  BUFFERS)` of the production `ATTENTION_DESK_COUNTS_SQL` with the production binding (120
  eligible failures on two desks, after `ANALYZE`): 5.2 ms; `run_failure` branch is a seq scan of
  `workflow_runs` at this size (same branch as the existing list statement, which has the same
  shape); open-state branches use `workflow_runs_open_by_channel`. Full plan in
  `logs/b1-workspace-try6.txt`. Fixture size is small; realistic-volume plans are NOT EXERCISED.
  The 30-day run count is main's unchanged `board_counts_query`, whose month-window plans are in
  `docs/performance/run-board-query-plan.txt` (cited, not rerun).
- try7: `cargo test --lib department_workspace_` **11 PASS / 0 FAIL** (`logs/b1-workspace-try7.txt`,
  DB `ui_department_ws2_test`). `cargo fmt --all -- --check` PASS after `cargo fmt --all`.
  Added pure unit tests `department_workspace/tests.rs` (window cutoffs, choice parsing, cursor
  scoping/bounds) — not yet run.
- **Interrupted (2026-11-22):** the background run of `--lib department_` then `--lib attention`
  was stopped by Claude Code because the machine was critically low on memory (not a test
  failure). Per tool guidance it is not restarted without the user's go-ahead. Results: none.
- **Rerun after the user's "go" (2026-11-22)**, sequentially, DB `ui_department_ws2_test`,
  `SQLX_OFFLINE=true`:
  - `cargo test --lib department_` **141 PASS / 0 FAIL** (`logs/b1-department-filter.txt`;
    includes the three `department_workspace/tests.rs` unit tests).
  - `cargo test --lib attention` **31 PASS** (`logs/b1-filter-attention.txt`).
  - Capability-move consumers: `delegated_admin_` **79 PASS**, `administration_audit_` **10 PASS**,
    `unit_budget_usage_page_` **3 PASS**, `unit_model_default_` **10 PASS**, `access_mode_ui_`
    **3 PASS** (`logs/b1-filter-<filter>.txt`).

### B1 remaining before freeze

1. ~~Rerun focused filters~~ — done above.
2. ~~sqlx prepare check, source_modules~~ — PASS (see B1 results).
3. ~~Freeze~~ — done below.

### B1 r1 review artifact (2026-11-22)

Review base = HEAD = `a1cdb2d5` (origin/main unchanged); digest
`a820db65fd585ab6f8ac2df75bc02646d77d81c0d85b301ba58a4ab8845c47d5` (`LC_ALL=C`, GNU coreutils
first on PATH, exclusions unchanged). Coordination revision 2, no notices (rechecked 2026-11-22).
Manifest `logs/UI-DEP-WS2-B1-R1.evidence.json` validated (10 PASS, 1 FAIL retained, 2 NOT
EXERCISED). Round `UI-DEP-WS2-B1-R1` assigned to B (agent `a32196d23139f48ce`) for whole-batch
review; flagged: the `build_card` refinement and the desk-bound retry gap.

### B1 r1 corrections (2026-11-22) — for recheck `UI-DEP-WS2-B1-R2`

B1-R1 returned changes required (B: `agent-review-findings.md`). Every actionable finding is fixed in
this one round:

- **B1-F1** (links for non-admin managers): `AttentionUseCases::managed_team_work` now clears
  *every* item's link for a non-administrator, not only delivery links. Reason: a decision page
  needs the reviewer, an escalation page the recipient, a delivery or run page company
  administration, a binding page company administration; none is implied by managing the
  department. No kind is enabled, so the gate's "only with a test" clause is met by enabling none.
  Test: `department_workspace_attention_counts_match_items_and_follow_inspection` asserts every
  lead item has no link (covers binding refusals and decisions by construction: the loop does not
  look at the kind).
- **B1-F2** (preview not newest above the column cap): `work_preview` now reads `list_runs`
  (newest first, limited in SQL) with two new `RunFilter` fields, `channels` (the inspectable desks;
  `channel_id = ANY`) and `open` (queued/running/waiting), plus `lineage: TopLevel` and the
  department. B3's Work page uses the same filters. Literal sites updated (`ui/runs/mod.rs`,
  `bindings.rs`, `reads_tests.rs`); slow-read log names both. Test:
  `department_workspace_paging_work_preview_is_newest_above_the_board_column_cap` (52 queued on
  one desk, preview == SQL newest three).
- **B1-F3** (coverage):
  1. truncation: same attention test runs the production `managed_query` through
     `attention_page(query, 1)` (truncated) and `attention_desk_counts` (exact 3).
     `managed_desks`/`managed_query` are now `pub(crate)`, `attention_page`
     `pub(in crate::adapters::persistence)`, for this test only.
  2. direct-address: a principal-associated failed run (attention) and running run (metrics) are
     excluded.
  3. child runs: a lineage child (`child_support::lineage_child`, production `children::create_on`)
     of a running Ops run, driven to running, is not counted.
  4. desk paging: Support owns three desks; walking with limit 1 gives own desk first then by slug,
     every desk once.
  5. roster: `department_workspace_roster_names_agent_leads_avatars_and_shared_principals`
     (`department_ui_reads_tests.rs`): agent lead flagged with its avatar (member page and
     `principals_by_id`), account avatar present / NULL / stored-but-refused (`http://`), lead who
     is also a member, one person in two departments counted in both.
  6. several items on one run: **NOT EXERCISED**. Stand-in: the count is
     `COUNT(DISTINCT (source_kind, source_id))` over the same `ranked` CTE the list reads, so two
     items of one run are two identities in both. Unproved: an actual run carrying two sources.
     Identical titles with different identities are exercised (two Ops failures, same title, two
     items).
  7. second tenant: `org.f.foreign()` (another company, same database): its company is not found
     for this owner, its root is not found in this owner's scope or snapshot.
- **B1-F4** (summary vs cards): `listing` derives the summary (and the attention sort) from
  `has_numbers` — the cards' rule over every visible department: inspects a desk, or manages a
  department that owns none. Tests in `_authority_restricted_states_and_hidden_parents`: root-only
  foreign company → root card zero and summary zero; a lead whose only department owns a desk they
  cannot inspect → card and summary restricted.
- **B1-F5** (optional): (a) adopted — `snapshot` logs slow reads too (`warn_if_slow` takes the
  read name; fields `counts_ms`, `rest_ms`). (c) adopted — a missing summary row is an Internal
  error, not zero. (e) adopted — `ANALYZE workflow_runs, channels` only. (f) adopted — comment
  corrected. (b) declined for now: repeated inspection derivation is cost, not exposure; the slow
  log now covers listing and snapshot, and B4 measures it before deciding. (d) recorded: the Work
  page read (`list_runs` with `channels`) and Activity read land in **B3**.
- Correction test iterations: first run 2 FAIL (its log `logs/b1r2-department_.txt` was later
  overwritten by the passing rerun of the same filter; the failure text is kept here): a binding on a
  person's direct address is refused ("Workflow bindings require an agent's direct address");
  the direct-address runs now use the fixture's company binding with a `Principal` association,
  as `direct_workflow_read_tests` does (a manual run in a person's private inbox). Rerun
  `department_workspace_` 16 PASS (`logs/b1r2-workspace.txt`).
- `reads_tests.rs`: new `run_list_query_binds_the_desk_filters_in_placeholder_order` (department +
  channels + open, with and without an agent; `open` appears once per page branch). Kept out of
  `shapes()` on purpose: `dump_run_list_query_shapes` feeds `scripts/tests/run-list-query-plan.py`,
  whose fixture has no desks and whose value table has no `department`/`channels` roles. The
  department filter's bind order is now modelled in `parameters` too.

### B1 r2 recheck artifact (2026-11-22)

Review base = HEAD = `a1cdb2d5` (origin/main unchanged); digest
`f71d7da91f5a62b1d6b30fb461fd6c5be9b0078fbe16681a6e8beca01b632cd8` (same exclusions, `LC_ALL=C`).
Coordination revision 2, no notices. Final reruns: `department_` 143, `attention` 31,
`workflow::reads::tests` 6 (+1 ignored dump), `run_lineage_tests` 5, `ui::runs` 28,
`run_filter_tests` 7, `tenancy_tests` 2, `cargo check --all-targets` clean, fmt clean. Manifest
`logs/UI-DEP-WS2-B1-R2.evidence.json` validated (9 PASS, 4 NOT EXERCISED). sqlx prepare and
`source_modules` not rerun: the delta adds no compile-time query macro and no new source file.
Recheck `UI-DEP-WS2-B1-R2` assigned to B (agent `a32196d23139f48ce`).

### B1 accepted in phase (2026-11-22)

Root recomputed digest `f71d7da91f5a62b1d6b30fb461fd6c5be9b0078fbe16681a6e8beca01b632cd8` (matches),
manifest `UI-DEP-WS2-B1-R2` validated, B's explicit PASS recorded in REVIEW.md, coordination r2 with
no notices. **B1 accepted in phase** (not integrated; nothing committed). Accepted gaps: several
attention sources on one run, desk-bound retried run, realistic-volume plans (B4); clippy, full
suite and stack budget are B4 gate items.

Carried into B2 (optional `UI-DEP-WS2-B1-F6`): stale comment above `managed_team_work`; test in B3
whether decision/escalation pages open for a non-reviewer lead and enable those links if so; the
user is told that leads see their subtree's attention without links to act on it.

## Main integration before B2 — 2026-11-28 (`UI-DEP-WS2-M1`)

User decision 2026-11-21 "integrate Plan08 when it lands"; the user asked on 2026-11-28 to check
origin/main too. `git fetch origin`: origin/main = local main = `84746971` (13 commits after
`a1cdb2d5`, including Plan08 p02–p04 `fe7791d3`…`5e363a06` and agent-workflow-call `358e662a`).

- Method (no commit, no stash): backups of all changes in the session scratchpad
  (`ws2-tracked.patch`, `ws2-tracked-files.tgz`, `ws2-untracked.tgz`); `git checkout -m --detach
  main` (3-way merge of the working tree, 21 files / 31 hunks conflicted); hunks resolved by hand;
  `git reset -q` (index = HEAD, working tree untouched); `git branch -f ui-departments-2 84746971`;
  `git symbolic-ref HEAD refs/heads/ui-departments-2`. The branch still has no commits of its own;
  all phase work is uncommitted on top of `84746971`, which is the **new phase base**.
- Resolutions: kept both sides everywhere (Plan08 `escalation`/`archived`/`kind`/`target_date`
  beside our `icon`; Plan08 goal trait methods/types beside our `summaries`/`member_page`/
  `desk_page`; `RunFilter.goal` beside `channels`/`open`; plan paths for both in
  `NO_BACKWARD_COMPATIBILITY_NOTES`; schema constraints `departments_icon_known` plus Plan08's;
  docs API rows carry `icon` inside Plan08's rows). INSERT now binds `icon` as $8 before
  `created_by`…`target_date` ($9–$12); UPDATE binds `icon` as $11 after Plan08's $8–$10.
- Main's archived-unit rules moved with our refactor: `DepartmentCapabilities`
  (`src/application/use_cases/department.rs`) now refuses placement/role/member forms for an
  archived unit and gains `manages_lifecycle`; `company_departments.rs` delegates to it.
- Decision M1-a: the workspace scope reads `visible_departments(…, ArchivedUnits::Exclude)` —
  the map is of active units (archiving archives the subtree, so no active unit has an archived
  parent). `managed_units` still includes archived units (main's choice), so a manager's
  inspectable desks can include an archived unit's desks; attention/metrics on those are history.
  Revisit in B2 review. Goal units (`kind = goal`) are departments and appear on the map.
- Plan08's `assign_role` takes `DepartmentRoleAssignment`; four ws2 test call sites updated
  (`decider: false`).
- ws2 databases `ui_department_ws2_schema` and `_test` were dropped and recreated empty (the init
  migration changed in place; tests run `sqlx::migrate!`).
- B1's acceptance at `f71d7da9…` was against base `a1cdb2d5`; the merge changes the artifact, so
  B1 needs an affected recheck (`UI-DEP-WS2-B1-R3`, merge resolution) before B2 builds on it.

### M1 checks and B1 r3 recheck artifact (2026-11-28)

`SQLX_OFFLINE=true TEST_DATABASE_URL=postgres://mac02@localhost:5432/ui_department_ws2_test`, one
cargo run at a time. Logs `logs/merge-main-*.txt`; manifest `logs/UI-DEP-WS2-B1-R3.evidence.json`
(validated: 12 PASS, 2 NOT EXERCISED = B4 items).

| Check | Result |
| --- | --- |
| `cargo check --all-targets` | exit 0, 0 diagnostics |
| `cargo test --lib department_` | 158 passed (143 before; Plan08 added tests) |
| `attention` / `workflow::reads::tests` / `run_lineage_tests` | 31 / 6 (+1 ignored) / 5 passed |
| `ui::runs` / `run_filter_tests` / `tenancy_tests` | 29 / 7 / 2 passed |
| `goal` / `archive` / `departments` (Plan08 and the merged UI tests) | 46 (+1 ignored) / 76 / 31 passed |
| `cargo fmt --check` | clean |

Artifact: HEAD = base `84746971d5a597803c52cc854317beaeec221b3e`, digest
`98763282b5a7b354f0f928f5e79853c59d5e65f890b5fafb72d9fbfe5cd34579` (`LC_ALL=C`, exclusions unchanged).
Review request `UI-DEP-WS2-B1-R3`: merge-resolution recheck of B1 (scope: the 21 conflicted files,
`DepartmentCapabilities` archived rules, decision M1-a, the `assign_role` test updates; B1 behavior
otherwise re-evidenced by the focused runs above).

### B1 r3 corrections (2026-11-28) — for recheck `UI-DEP-WS2-B1-R4`

- `UI-DEP-WS2-B1-F7` (medium) fixed. Decision M1-a revised: an archived unit is not on the map **and
  its work is counted nowhere in the workspace**. `WorkspaceScope` (`src/application/department_workspace/mod.rs`)
  now holds `inspectable`, which is `InspectionContext::inspectable()` narrowed to visible (active)
  departments, built in `scope()`. `operational`, `inspects`, `inspectable_department` (the
  attribution behind metrics and attention counts), the work preview's channels and the slow log
  all read it. `InspectionContext` is unchanged, so it still equals `authorize(Inspect)`.
  `attention_page` already refuses a department outside `visible` (`NotFound`).
- New test `department_workspace_metrics_leave_out_an_archived_unit`. Tier 2 gets a succeeded and
  a failed run; before archiving, its card reads done 1 / attention 1. Tier 2 is then archived via
  `archive_department(…, OpenWork::Refuse)`. For the owner and the Ops lead (who manages Tier 2's
  ancestor): no card, summary = Σ cards, total done and attention 0, and Tier 2's attention page
  is NotFound.
- `UI-DEP-WS2-B1-F8` (optional) carried into B2: say on the card or in the docs that a goal card
  counts only its own desks' work (runs recorded for the goal elsewhere count where they ran). The
  `desk_parameters` modelling note in `reads_tests.rs` has no shape that combines goal with
  channels today, so it was left as is.
- Checks: `cargo fmt --check` clean; `cargo check --all-targets` 0 diagnostics
  (`logs/b1r3fix-check.txt`); `cargo test --lib department_workspace_` 17 passed
  (`logs/b1r3fix-workspace.txt`, rerun after formatting).

Artifact for `UI-DEP-WS2-B1-R4`: HEAD `84746971`, digest `e23ad85b60dca16aa4f18de4e2b55d90cf22c08338f181c52976debb11517b16`; manifest `logs/UI-DEP-WS2-B1-R4.evidence.json`.

### B1 re-accepted in phase on base `84746971` (2026-11-28)

Root recomputed digest `e23ad85b60dca16aa4f18de4e2b55d90cf22c08338f181c52976debb11517b16` (matches),
manifest `UI-DEP-WS2-B1-R4` validated, B's explicit PASS recorded in REVIEW.md (R3 changes required,
F7 fixed; R4 PASS), coordination r3 with no notices. **B1 accepted in phase** on the merged base
(not integrated; nothing committed). New untested-by-design notes from R4 carried into B2/B3: a
reader whose only inspectable desks are archived units' gets a restricted summary (by reading);
`managed_team_work(None)` still lists archived units' items, so the workspace must keep to the
per-department call. Optional `UI-DEP-WS2-B1-F6` and `-F8` carried into B2.

## B2 implementation — map and directory (2026-11-28)

origin/main fetched before starting: still `84746971`. Coordination r3, no notices.

### What changed

- **Application** (`src/application/department_workspace/mod.rs`): the work preview now returns
  `WorkRow { summary, title }`. Workflow titles come from `RunViews::workflow_titles`, the run
  list's own read; `DepartmentWorkspace::new` takes `titles: Arc<dyn RunViews>` (wired in
  `src/infra/setup.rs`).
- **Pages** (`src/adapters/http/pages/department_workspace/`):
  - `mod.rs`: `Location` (canonical URL, defaults omitted), `WorkspaceView`, header, summary
    strip, view tabs, company switcher (only with ≥2 team companies), period form, the settings
    menu from `DepartmentCapabilities`, and paging notes.
  - `map.rs`: the root node, real parent edges, the parent-unavailable group, owned-desk chips,
    zoom/Fit/Show selected, branch toggle/focus, and the empty tree.
  - `directory.rs`: search, sort, a table with depth indentation, and no-results states.
  - `inspector.rs`: Work/Members/Desks previews and the restricted state.
  - `workspace.js`: ported from the superseded phase (morphing refresh, generation fence, 30 s
    poll, menus, zoom). Only change: it no longer compares `data-dw-manager`.
- **Wiring**:
  - the `UiSection::Departments` rail entry for team members, after Mailbox;
  - the script in `application_javascript()`, and `closeLiveStreams()` now dispatches
    `workspace:navigation`;
  - icons `Team`, `Headset` and `Coins`;
  - CSS ported to `assets/app.css.in` and regenerated (`npm ci` was run in this worktree; Node 24).
- **Route** (`src/adapters/http/routes/department_workspace.rs`): `GET /ui/departments` with
  `deny_unknown_fields`. Inspector tabs are limited to work, members and desks; the default limit
  is the view's (map 100, directory 50). A company that is not one of the reader's team companies
  is 404. Responses are `private, no-store`, and `part=workspace` returns only the region.
- **Departments tab**: stable anchors `department-members-card` and `department-desks-card`. The
  existing list ids render only for non-empty lists.
- **F6 (optional)**: the comment above `managed_team_work` is corrected. The B3 test of the
  decision and escalation pages is still to do.
- **F8 (optional)**: goal cards and rows carry a "Goal" badge, titled "counts this goal's own
  desks…". The summary caption says each department counts its own desks, not sub-departments'.

### Decisions (routine, for batch review)

- B2-a: the summary caption reads "Work on department desks" for company administrators and
  "Work on desks you can inspect" otherwise.
- B2-b: the Work preview is attention items first, then open runs, at most 3. A run links to its
  page only for a company administrator (run pages are company administration, as in F6).
- B2-c: the settings menu shows:
  - Edit (`manages_placement`) → `#department-edit`;
  - Members (`manages_members`) → `#department-members-card`;
  - Roles (`assigns_roles`) → `#department-lead`;
  - Desks and Spend caps (`manages`) → `#department-desks-card` and `#department-budgets`;
  - Company settings (owner, root only).
  There is no button with nothing to show.
- B2-d: links to `/ui/departments/{id}` (Open, View work, View all) point at **B3's** detail
  route, which does not exist yet. B2 is not shippable without B3, and B4's gate covers the pair.
- B2-e: the browser fixtures are exported by an ignored DB test through the real handler. One hop
  of every `data-dw-url` from each seed is crawled (≈93 pages). The mjs normalizes URLs the way
  `Location::url` does.
- B2-f: the `package.json`, `scripts/check.sh` and `ci.yml` hooks for the browser suite are moved
  to B4. The suite now needs a database, so its check.sh gate must follow `create_check_database`.

### Acceptance mapping — B2 (AC7)

| Requirement (02) | Test | Decisive assertion |
| --- | --- | --- |
| URL state, defaults, full page vs fragment, no-store | `department_workspace_map_is_the_default_view_with_the_root_selected` | root selected by default; real `data-dw-parent` edges; rail link; fragment starts at `<main id="department-workspace"` with no shell; selection kept across views; canonical `data-dw-current`; `limit=1` shows "1 of 3", not the empty tree |
| refusals | `_refuses_bad_urls_and_foreign_selections` | unknown parameter, view, tab, window, sort, part, limit 0/101, bad cursor and >200-char search → 400; foreign department, foreign company or non-team reader → 404 |
| restricted and empty states | `_member_sees_the_restricted_and_empty_states` | member: no `dw-summary`, no menus, no attention sort (option absent, 400 if forced), no New department; owner has all of them |
| escaping | `_escapes_names_charters_and_search` | script/img/quote in name, charter and q are escaped in text and attributes; outside-filter notice; no-results text |
| inspector tabs, paging | `_inspector_tabs_and_directory_paging` | members kind label and View-all URL; readable desk link; "No current work."; member restricted; cursor continues and is refused under another sort |
| settings destinations | `_settings_menu_links_the_departments_tab_anchors` + `ui_departments::tests::department_workspace_settings_anchors_exist_on_the_departments_tab` | the owner's menu links all five anchors; the Departments tab renders each id |
| canonical URLs, icons, link escaping | pages unit tests `department_workspace_location_urls_are_canonical`, `_icons_are_distinct_per_choice`, `_read_links_escape_their_url` | one URL per state; six distinct glyphs; one escape of href/hx-get |
| browser protocol | `scripts/tests/departments-browser.mjs` (6 tests) | map: 4 connectors, zoom 125/100, Fit in [50,150] on 25% steps, branch collapse and Show selected, keyboard menu (Enter, in viewport, survives Refresh with pan kept, Escape restores focus); period form; directory search debounce keeps focus and value; no-results and outside-filter; clear; sort by name; paging with Back/Forward; competing selections released in reverse order (with and without XHR abort) → newest wins; late poll after company switch ignored, one timer per page, `workspace:navigation` stops polling (0 timers, no reads in 90 s); member page restricted with no menus; no page errors |

Not exercised in B2: the attention sort over real attention items (B1 covers ordering); narrow-
screen layout (CSS only, B4 browser pass); `/ui/departments/{id}` (B3).

### B2 checks (2026-11-28)

`SQLX_OFFLINE=true TEST_DATABASE_URL=…ui_department_ws2_test`, Node 24; logs under `logs/b2-*`.

| Check | Result |
| --- | --- |
| `cargo fmt --check` / `cargo check --all-targets` | clean / 0 diagnostics |
| `cargo test --lib department_workspace_` | 27 passed, 1 ignored (the exporter), final source |
| `ui_departments` / `department_ui` / `rail` | 16 / 24 / 23 passed (before the map empty-tree fix, which touches only the workspace map) |
| `cargo test --test source_modules` | 8 passed |
| `scripts/check-css.sh` | fresh |
| `node --test scripts/tests/sse-navigation.mjs` | 5 passed |
| `scripts/tests/departments-browser.sh` | 6/6 passed (final), plus 3 repeat runs of 6/6 on the previous fixtures |

First runs that failed, all fixed in the tests or markup:
- the URL unit test used the application default tab (Overview);
- `#department-members` is absent for an empty list, so the stable card anchor was added;
- the rail href carries `?company_id`;
- the browser label "Company" clashed with the shell's, so the switcher is now "Show departments
  of".

### B2 r1 review artifact

HEAD = base `84746971`, digest `8385095d2789043e059311c97de811c07d1df593a4ca8ccd5ae936cdd160ff3d` (`LC_ALL=C`, exclusions unchanged); manifest `logs/UI-DEP-WS2-B2-R1.evidence.json` (11 PASS, 3 NOT EXERCISED). Fixture export kept at the session scratchpad `dw-fixtures/` (93 pages).

### B2 r1 corrections (2026-11-28) — for recheck `UI-DEP-WS2-B2-R2`

- `UI-DEP-WS2-B2-F1` fixed: `snapshot` fills attention and work whenever the card has metrics
  (`card.metrics.is_some()`, the card's rule). A manager of a deskless department gets empty
  previews, not the restricted state. Asserted in
  `department_workspace_metrics_states_windows_ownership_and_summary`: after Support's desk moves
  away, its snapshot has `attention` = `Some(empty)` and `work` = `Some(empty)`.
- `UI-DEP-WS2-B2-F2` fixed. Decision B2-a is revised: `WorkspaceListing.narrowed` (inspected desks <
  Σ desks owned by the visible departments) chooses the caption. `listing` now reads every visible
  department's summary once, chunked by 101. Those summaries feed the cards, `has_numbers` (now a
  pure function over them) and `narrowed`. Test
  `department_workspace_captions_and_menus_follow_each_reader`: owner → "department desks"; root
  admin with members-only desks it holds no grant on → "you can inspect"; after every desk is made
  public the admin → "department desks", while the Managed lead still → "you can inspect".
- `UI-DEP-WS2-B2-F3` fixed in `workspace.js`: a pending search debounce sets `searchPending`. A
  poll skips while it is set (the search's read schedules the next poll), and only a navigate
  clears the debounce. Browser test
  `department_workspace_poll_inside_the_search_debounce_keeps_the_search` (fake clock: the poll
  falls due inside the debounce; the URL gets `q=Sup`, every read carries `q=Sup`, one timer).
- `UI-DEP-WS2-B2-F4` fixed:
  - Menus for each role, in the same route test, against the Administration table:
    - owner on root: all six entries;
    - root admin on root: Edit, Members, Desks, Caps;
    - root admin on Managed: all five;
    - child lead on root: no button;
    - child lead on Managed: Members, Desks, Caps;
    - child lead on Sub: all five;
    - root lead on root: Edit, Desks, Caps.
  - Browser tests:
    - `_failed_refresh_keeps_data_and_retries_then_revocation_closes`: 503 keeps data and shows
      "Could not refresh… Last updated HH:MM:SS UTC" with Retry, Retry recovers, and a 404 shows
      the focused "Department unavailable" with polling stopped;
    - `_response_for_another_company_is_refused_in_place`: the script's company fence keeps
      Acme's data and states the refusal.
  - Decision B2-b is unit-tested: `inspector::run_row` is now a pure function of its parts, and
    `department_workspace_run_rows_link_only_for_administrators` checks it.
- `UI-DEP-WS2-B2-F5` (optional), partly taken:
  - a failed status keeps the last successful time;
  - `.dw-map-scroll` gets `role="region"`.
  Left as is: map paging replaces the tree (more than 100 nodes; explicit "More departments", per
  the plan's continuation rule), and New department stays in the empty tree only (the plan asks
  for it there; the Departments tab owns creation). B2-d stays a sequencing constraint (B3).
- Checks:
  - `cargo fmt --check` clean;
  - `cargo check --all-targets` 0 diagnostics;
  - `cargo test --lib department_workspace_`: 29 passed, 1 ignored;
  - `scripts/tests/departments-browser.sh`: 9/9 passed, plus 2 repeats of 9/9;
  - `sse-navigation.mjs`: 5/5.
  - Logs `logs/b2r2-*`.
  - First run of the new route test failed on my expectation for the root admin's root menu: I had
    left out Desks and Caps, which the department's manager holds, and a root admin manages the
    root. The expectation was corrected; the code was unchanged.

Artifact for `UI-DEP-WS2-B2-R2`: HEAD `84746971`, digest `d33f419ad1a809888caaa1c07ac97118f48a8b4930fe587efaeb56d84ed16435`; manifest `logs/UI-DEP-WS2-B2-R2.evidence.json`.

### B2 accepted in phase (2026-11-28)

Root recomputed digest `d33f419ad1a809888caaa1c07ac97118f48a8b4930fe587efaeb56d84ed16435` (matches),
manifest `UI-DEP-WS2-B2-R2` validated, B's explicit PASS recorded in REVIEW.md (R1 changes
required, F1–F4 fixed, F5 closed; R2 PASS with no new findings), coordination r3 with no notices,
origin/main still `84746971`. **B2 accepted in phase** (not integrated; nothing committed).

Carried forward:
- B3 must provide `/ui/departments/{id}` (B2-d), and test the decision and escalation pages for a
  non-reviewer lead (optional B1-F6);
- optional B1-F8 is addressed by the badge and caption, pending B's closure;
- B4: narrow-screen browser pass, the browser-suite hooks in check.sh/ci/package.json (after
  `create_check_database`), clippy, the full suite and the stack budget;
- likeness to the mockups was not reviewed. Root to compare in B4 or ask the user.

## B3 implementation — department detail (2026-11-28)

origin/main fetched before starting: still `84746971`. Coordination r3, no notices. D1 r2 items 7
(spend) and 8 (activity) cover the new reads, so no new gate.

### What changed

- **Workflow reads** (`application/workflow/reads.rs`, `adapters/persistence/workflow/reads.rs`):
  `WorkflowReads` gains two methods.
  - `run_agents(company, runs)`: names of the agents on each run's activated, unfinished steps,
    via `agent_history_exchanges`. One read, at most `MAX_ROLLUP_PARENTS` runs.
  - `channel_activity(company, channels, after, limit)`: run events on those desks, newest first
    by `(created_at, run_id, sequence)`, with no payload columns.
  - New types `ActivityPosition` and `ActivityEvent`.
  - Init schema: index `workflow_run_events_newest (company_id, created_at DESC, run_id DESC,
    sequence DESC)`. The ws2 DBs were reset again.
- **Application** (`application/department_workspace/detail.rs`): `DepartmentWorkspace::detail(scope,
  department, request)` returns `DepartmentDetail { card, parent: ParentLabel, content }`.
  - The card is `build_card`, so it agrees with the workspace's card.
  - Overview: attention 3, work 3, members 6, desks 3, plus spend for the department's managers via
    `CompanyUseCases::unit_budget_states` (new dependency `budgets`).
  - Work: all six states plus Open via `list_runs` (`state`, `channels`, `TopLevel`); cursors are
    scoped to the filter. Attention is `attention_page`, never a run state.
  - Members, Desks: paged as in B2.
  - Activity: `channel_activity` over inspectable desks, plus `administration_history` for managers.
  - Restricted readers (card without metrics) get `None` / `Restricted`.
  - `WorkRow` now carries `desk` and `agents`; the inspector preview uses the same `work_rows`.
- **Pages** (`pages/department_workspace/detail.rs`):
  - breadcrumb back to the workspace state the page came from (`Location::workspace_return`, from
    validated query fields only);
  - header with icon, name, description/charter, lead, counts and the detail settings menu;
  - the department-scoped summary ("{name} work", own desks), period form and freshness;
  - five URL-backed tabs, Work filters and paging.
  - Owner labels read Unassigned, `AI · {name}` or Multiple agents. Runs link for administrators
    only. Desks open only when readable, and Configure (`/ui/channels?channel_id=`) shows for the
    department's manager.
  - Members tab links to the existing forms (Manage members / Manage roles under the
    Administration rules). The lead is named separately and not added to the roster.
  - Activity is labelled as workflow activity, not an audit.
  - Spend panel: "Counted for this department and everything below it (UTC day / month)".
  - `Location::detail_url` carries the back state (view, sort, q, branch) plus tab, filter and
    page. CSS for detail ported.
- **Route** `GET /ui/departments/{department}` (`routes/department_workspace.rs`):
  - `detail_request` refuses a `department_id` other than the path's (404), a filter outside the
    Work tab (400) and unknown values;
  - the company must be one of the reader's team companies;
  - `parse` now enforces the 200-character search limit for both routes, and the workspace
    refuses `filter` (400).
- **B1-F6 (optional)**: by reading, the decision page (`decisions/read.rs` → `lock_decision`) needs
  only team membership and the run association (desk view), not the reviewer role. A lead who
  inspects the desk could open it read-only. Not proven by test: the existing `DecisionFixture` run
  is company-associated, so a desk-bound decision fixture would be needed. Links stay off for
  non-admin managers (B1 behaviour). This is raised to the user as a product follow-up. Escalation
  reads were not traced to the end.

### Acceptance mapping — B3 (AC8)

| Requirement (03) | Test | Decisive assertion |
| --- | --- | --- |
| direct loads, tabs, refusals, back state | route `department_workspace_detail_tabs_load_directly_and_refuse_bad_urls` | all five tabs 200 with the shell, current tab marked, department summary; fragment for `part`; Back keeps `view=directory&q=Sup` and the selection; unknown tab, filter or filter-on-Members → 400; mismatched `department_id`, foreign company or department, stranger → 404; missing company → 400; workspace with `filter` → 400 |
| restrictions, parents, spend, history | route `_detail_member_restrictions_parents_spend_and_history` | member: restricted Overview, Work and Activity, no filters (no way into runs), no spend, no history; root says it has no parent; owner: Needs attention, spend label and caps link, Recent administration, empty-activity text; a lead below a hidden department sees "Parent unavailable" with the name absent, and the hidden page is 404 |
| desks | route `_detail_desks_open_only_where_readable_and_configure_for_managers` | own-desk marker; an unreadable members-only desk has no open link but has Configure for the manager; a member has no Configure |
| Work states, paging, attention view, card agreement, Activity | DB `department_workspace_detail_work_filters_activity_and_card_agreement` | each of six states shows exactly that state's top-level runs newest first (Running includes the parent, not its child); Open paged 1 at a time → 4 runs; a cursor under another filter → 400; Attention view lists the failed run's item; detail card metrics == workspace card metrics; Activity paged 2 at a time returns every stored event of Ops's desk exactly once, newest first by (time, run, sequence), none from Support; managers get history |
| owner labels | unit `department_workspace_run_owner_names_the_agents_on_it` | [] → Unassigned, one → AI · name, two → Multiple agents |
| browser | `departments-browser.mjs` (11 tests, +2 new) | map → inspector → Open Support → every tab (URL `tab` and current mark) → Work → attention and failed filters → detail menu's Spend caps anchor → Back to the map with Support selected; directory row Open → detail → Back to the directory; focus kept on a tab link across Refresh; at 600 px the side column stacks below the main column with no page-wide overflow; a 404 removes the detail content and stops polling |

Not exercised:
- run agents with real agent exchanges (the DB test covers only no agent; the label logic is
  unit-tested) — gap;
- several attention items per run and null-href items in the detail Overview (B1 covers the
  queue's own cases);
- member form success/failure feedback (the forms stay on the Departments tab, reached by link,
  and their tests are `department_ui_`);
- activity retention (no retention job is in scope);
- realistic-volume plans for `channel_activity` (B4).

### B3 checks (2026-11-28)

| Check | Result |
| --- | --- |
| `cargo fmt --check` / `cargo check --all-targets` | clean / 0 diagnostics |
| `cargo test --lib department_workspace_` | 34 passed, 1 ignored (after DB reset; the first run hit `VersionMismatch` from the new index, as expected) |
| `department_ui_` / `department_views_` / `ui_departments` | 12 / 15 / 16 passed |
| `workflow::reads::tests` / `run_filter_tests` | 6 (+1 ignored) / 7 passed |
| `scripts/check-css.sh` | fresh |
| `scripts/tests/departments-browser.sh` | 11 tests: the first run failed 1 on my URL read racing navigation (fixed with `expect.poll`), then 3 repeat runs passed 11/11 |
| `sqlx migrate run` (ws2 schema DB) then `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` | applied; check exit 0, `.sqlx` unchanged |

### B3 r1 review artifact

HEAD = base `84746971`, digest `43e932c6351aa0198fa21690c7b1aa0ac78722d41da0b8d1af163365884ecc80`; manifest `logs/UI-DEP-WS2-B3-R1.evidence.json` (8 PASS, 1 FAIL retained, 3 NOT EXERCISED).

### B3 r1 corrections (2026-11-28) — for recheck `UI-DEP-WS2-B3-R2`

- `UI-DEP-WS2-B3-F1` fixed by removal:
  - `workflow_run_events_newest` is out of the init schema, so no index was added without plan
    evidence. `channel_activity` runs on the existing indexes. Its plan at realistic volume is a
    B4 gate item, whose candidates include an events index and driving from the desks' runs; any
    index is decided from that `EXPLAIN (ANALYZE, BUFFERS)`.
  - `detail` now logs past `SNAPSHOT_WARN_THRESHOLD` through `warn_if_slow(scope, "detail", …)`.
  - The ws2 DBs were reset again and the schema DB re-migrated.
- `UI-DEP-WS2-B3-F2` fixed:
  - New `RunFilter.finished_since` (`AND finished_at >= $`, logged as a flag in the run-list
    slow log). `work_page` sets it to `scope.cutoff()` for Succeeded only; the plan says only
    the completion metric follows the window.
  - The Work filter reads "Succeeded today / in 7 days / in 30 days".
  - A department's four indicators are links to its Work tab: Running, Waiting, Attention, and
    Done → Succeeded, keeping the window. They are htmx read links on the detail page and plain
    links in the inspector. The company summary has no single list, so it stays plain.
  - Explicit `RunFilter` initializers in `bindings.rs`, `ui/runs/mod.rs` and `reads_tests.rs`
    gained `finished_since: None`.
- `UI-DEP-WS2-B3-F3` fixed with three tests:
  - `department_workspace_run_agents_name_the_agents_on_open_steps` (HistoryThread fixture,
    real `prepare_agent` exchange). A claimed step names "History"; a second claimed run with no
    exchange is absent; once the step completes (completed_at plus committed_output, as the
    schema requires), none.
  - `department_workspace_detail_narrows_work_and_activity_to_readable_desks`. `ops_lead`
    manages Tier 2 and has no grant on its members-only desk; a second Tier 2 desk is public.
    The card counts running = 1; Work Open lists only the public desk's run; every Activity
    event is that run's; history is present; Desks lists both, readable = (false, true).
  - `department_workspace_configure_opens_the_managed_desk_settings` (in `ui_channels_tests`,
    real `channels_page`). The Delegation lead and the grantless admin each get the desk's own
    pane (`value="managed-desk"`), not the empty selection.
- `UI-DEP-WS2-B3-F4` (optional), period change keeps the filter: by reading, `context_fields`
  already carries `filter`. Now asserted in `department_workspace_indicators_open_the_list_they_count`,
  whose hidden `filter=failed` sits inside the window form. Not changed: B1-F6 (with the user),
  actor username (as the run page), `desk_names` per page (one bounded roster read).
- Clippy (first run in ws2) found two B3 defects, both fixed: `ParentLabel::Visible` is now
  boxed (large_enum_variant), and the activity test uses `sort_by_key(Reverse)`. The other nine
  errors are `redundant_field_names` in nine test files identical to main (`git diff main` is
  empty for each). They are pre-existing under rustc 1.99.1 and unrelated, so they are left
  unchanged and reported for B4.
- New tests:
  - DB: `department_workspace_detail_succeeded_lists_what_done_counts`. Today lists [done-today]
    and Week [done-today, done-yesterday], each equal to the card's `done`.
  - Route: `department_workspace_indicators_open_the_list_they_count`. The inspector and the
    detail page each carry the four `…&tab=work&window=week&filter=…` hrefs as
    `<a class="dw-metric`; the company summary has four `<div class="dw-metric`.

### B3 r2 review artifact

- HEAD is base `84746971`; origin/main is unchanged. Coordination is r3.
- Digest `4b77fbdbbdef8690be6c3f9872ee6d22fde26024462c74bb60cbde5e8fa1c974`, excluding the phase
  docs and `plan/ui-department/COORDINATION.md`.
- Manifest `logs/UI-DEP-WS2-B3-R2.evidence.json` is valid: 7 PASS; 1 FAIL retained, the
  main-only clippy lint; 2 NOT EXERCISED.
- Final-tree checks:
  - `department_workspace_` 39 passed, 1 ignored;
  - browser 11/11;
  - clippy clean except the pre-existing `redundant_field_names` errors on main;
  - fmt, css and sqlx prepare check pass.

### B3 accepted in phase on base `84746971` (2026-11-28)

- **Gate passed.** B returned PASS for `UI-DEP-WS2-B3-R2` with no new findings, closing B3-F1–F3
  as fixed and F4 as closed. Root recomputed digest
  `4b77fbdbbdef8690be6c3f9872ee6d22fde26024462c74bb60cbde5e8fa1c974`, and the manifest
  validates (7 PASS, 1 FAIL retained, 2 NOT EXERCISED). HEAD and origin/main are `84746971`;
  coordination is r3 with no notices.
- **Clippy files.** The eight files behind the retained clippy FAIL are tracked and identical to
  main (`git diff --quiet main`).
- **Carried to B4:**
  - the `channel_activity` plan at realistic volume and any index decision;
  - reporting main's clippy `redundant_field_names` errors;
  - B1-F6 (with the user) and B1-F8;
  - the full suite, stack budget and CI hooks;
  - narrow-screen and mockup-likeness review.

## B4 implementation — integration and verification (2026-11-28)

Origin/main is still `84746971` (fetched before the batch), so there was nothing to integrate.
Coordination is r3.

### What changed

- **Browser suite wired into the local gate and CI.**
  - `scripts/check.sh` exports `DEPARTMENT_BROWSER_FIXTURES`.
  - `check_browser_fixtures` (`scripts/check-support.sh`) runs
    `department_workspace_export_browser_fixtures` with the other ignored producers, so its
    registration is checked by name.
  - `scripts/tests/departments-browser.mjs` joins the "Browser protocols using native markup"
    gate.
  - `.github/workflows/ci.yml` has a "Departments workspace browser protocol" step (export, then
    node).
  - `package.json` has `test:departments`.
  - The ad-hoc wrapper `scripts/tests/departments-browser.sh` is removed. It would otherwise be
    an unregistered suite; `scripts/tests/check-runner.py` passes.
- **Read-only department links.** The agent settings' department names now open
  `/ui/departments/{id}`; the "edited on the Departments tab" pointer still goes to the form.
  `department_ui_agent_settings_show_its_direct_address_and_departments` is updated. Other
  references to the Departments tab are management destinations (forms, tabs, spend caps) and
  are kept.
- **`docs/departments.md`:** a new "The Departments workspace" section covering:
  - routes and parameters, refusals;
  - direct ownership vs company totals, work on no desk;
  - indicator overlap and links, UTC periods;
  - inspectable desks, managers' attention and links, Configure, the settings menu, the spend
    panel and history;
  - refresh, limits, and the slow-read log.
- **Browser evidence** (`departments-browser.mjs`, now 13 tests):
  - `department_workspace_layouts_themes_and_focus_at_each_size`: map, directory and
    detail at 1600×1000, 1024×768, 390×844 and 200% zoom (800×500), in light and dark. Each
    has the theme applied, no page-wide overflow, an outlined period field, and visible focus on
    six successive Tab stops. With `DEPARTMENT_BROWSER_SCREENSHOTS` set, each is captured before
    focus moves: 24 PNGs in `logs/b4-screenshots/`.
  - `department_workspace_reduced_motion_turns_off_transitions`: with reduced motion, no
    workspace element has a transition or smooth scrolling.
- **Scale test.** `department_workspace_paging_deepest_tree_lists_in_order_with_depths`:
  - the chain is filled to `MAX_DEPARTMENT_DEPTH` (8), and a ninth level is refused;
  - the listing is in tree order with depths 0..7;
  - Support's lead sees their branch down to the bottom.
  More than 100 departments was already covered (`_paging_listing_over_the_node_limit`).
- **Query plans at volume (UI-DEP-WS2-B3-F1, carried).**
  - `scripts/tests/run-list-query-plan.py` gains `--workspace-only` and a workspace section,
    fed by `dump_run_list_query_shapes`:
    - new `workspace_open` and `workspace_succeeded` shapes, from `run_list_query`;
    - `workspace_activity`, from the new `CHANNEL_ACTIVITY_SQL`;
    - `parameters` binds `finished_since`, and `run_list_query_binds_…` covers the new shapes.
  - Findings are in `docs/performance/run-list.md` ("Departments workspace") and
    `docs/performance/department-workspace-query-plan.txt` (copy of
    `logs/b4-workspace-query-plan.txt`).
  - **Decision:** `workflow_run_events_newest (company_id, created_at DESC, run_id DESC,
    sequence DESC)` goes back into the init schema, now with evidence: Activity's busy first page
    is 0.7 ms with it and 683 ms without; a quiet desk is 30 ms either way.
  - **Decision:** `channel_activity` runs unprepared (`persistent(false)`). Generic plans took
    520–580 ms with or without the index.
  - **Decision:** no Work-tab index. The runs-by-desk candidate was measured and rejected: some
    Succeeded pages were slower, 0.9 → 116 ms.
  - **Deviation:** the shared local server was loaded by another session's tests. The tool's own
    run timed out in its 120 s seed three times, so the final measurement ran the same script,
    assembled from the tool's functions, with only the seed timeout raised (scratch runner
    `workspace_plan.py`). Times are noisy within about a factor of two.
- **Query count.** By reading:
  - a listing is a fixed number of statements whatever the number of departments: scope, run
    counts, attention counts, roster/summaries chunked by 101, budgets;
  - a detail page adds one per tab read: runs, titles, agents, desks; or events, titles, desks.
  No per-department loop. Not measured with statement statistics.

### B4 checks (2026-11-28)

The user stopped the full `scripts/check.sh` (`logs/b4-check.txt`, partial) and asked for a
narrower gate, then for targeted tests only. The narrowed script is `logs/b4-narrow-check.sh.txt`:
`check.sh` with only the gates below, against its own run database under network isolation.
Output is in `logs/b4-narrow-check.txt`. It started at 2026-11-28T18:25:34Z, with the shared
machine's load average around 8–10.

| Gate | Result |
| --- | --- |
| Runner coverage, generated CSS, formatting, patch whitespace, locked fetch, offline compilation | PASS |
| Frontend protocols | PASS (28/28) |
| Migrations, SQLx metadata matches migrated schema, compile tests | PASS |
| Ignored browser fixture producers (includes departments) | PASS |
| Browser protocols using native markup | PASS (32/32; all 13 departments tests ran) |
| Clippy | FAIL: 9 `redundant_field_names` errors, in 8 files identical to main |
| Database-backed suite | FAIL: 5227 passed, 10 failed, 32 ignored |
| Stack budget (2 MiB) | FAIL: 5223 passed, 14 failed (the same tests plus 4 Doop timeouts); no overflow |

- `rendered_markup_carries_no_inline_javascript` and
  `department_workspace_escapes_names_charters_and_search` pass in both runs. These were the full
  run's failure, fixed by building the hostile literals from parts.
- **Disposition of every failure. None is a regression.**
  - `doop_agent_current_preparation_reaches_ready_before_model_io` is pre-existing. Main sets
    `PREPARED_AGENT_VERSION` to 9 and the test asserts 7; plan 08 p02 and p03 record the same.
  - 8 cloudroom tests (`cloudroom_e2e_*`, `cloudroom_lifecycle_real_server_plugin_retention_…`,
    and two `wire_tests` `*_rust_node_*`) failed on a missing prerequisite. The plugin's
    `node_modules` was never installed in this worktree, so the test peers were not built
    (`ERR_MODULE_NOT_FOUND: zod`). After `npm ci`, the plugin typecheck, tests and guards passed
    and all 8 passed (`logs/b4-narrow-failure-rerun.txt`).
  - The Doop document tests (`doop_agent_*`, `doop_recovery_create_call_timeout_…`) time out
    under load. Their whole document has 5 s + 3 s per step of wall clock. In the parallel rerun
    4 still timed out. Serially (`--exact --test-threads=1`), all 6 passed at load 10.3
    (`logs/b4-doop-serial-rerun.txt`). Plan 02 p05 recorded the same.
- **Not run, at the user's request:**
  - plugin package, deployment scripts, knowledge preparation, Doop runner and probe;
  - the transport, workflow-sample and integration boundaries, the integration docs and the
    workflow evidence checks;
  - query statistics prerequisites and the conformance inventory;
  - lease budget;
  - the knowledge, memory and attribution services and images;
  - the managed Doop service.
  This branch touches none of their sources. CI runs them; they remain unverified locally.
- Linux network-isolation scope: not exercised on macOS (CI only).

- **Fixes after the narrowed gate** (found in the retaken screenshots, run as targeted tests
  only, at the user's request):
  - Counts agree with their nouns. The detail header read "1 desks", and team labels read
    "1 AI agents" and "1 people". A `counted` helper in `pages/department_workspace/mod.rs` now
    serves `team()` and the detail's desk count.
    - New `department_workspace_counts_agree_with_their_nouns` (unit).
    - `department_workspace_detail_desks_open_only_where_readable_and_configure_for_managers`
      asserts the whole identity line, "0 AI agents · 0 people · 2 desks".
  - The exporter's `#[ignore]` reason no longer names the deleted `departments-browser.sh`.
  - Reruns:
    - `department_workspace_`: 41 passed, 1 ignored (`logs/b4-workspace.txt`).
    - Agent settings link, query-shape binds and the inline-script scan: 4 passed
      (`logs/b4-affected.txt`).
    - Departments browser suite after a fresh export: 13/13
      (`logs/b4-departments-browser.txt`). The 24 screenshots were retaken after this fix; the
      Support fixture reads "1 desk".
  - The narrowed gate ran before these two edits. They change rendered labels, one test
    assertion and an ignore string only; the targeted reruns above cover them.
- **Trail** (`logs/b4-trail.txt`): `trail build` exit 0. `trail check` exit 1, with 5 hard
  matches, all keyword overlaps with unrelated learnings:
  - the minified `assets/app.css` line;
  - two route-table rows in `docs/departments.md` (227, 232);
  - an import list in `pages/company_departments.rs`.
  None revives a ruled-out approach. The other matches are advisory ("can't fail the check").
- **Known gaps:**
  - The reference four-department visual fixture with live counts is not built: the HTTP
    fixture seeds no runs, so the screenshots show zero counts.
  - The query count is established by reading, not statement statistics.
  - Main's 9 Clippy errors remain.
  - The gates above were not run at the user's request.

### B4 r1 corrections (2026-11-28) — for recheck `UI-DEP-WS2-B4-R2`

- **UI-DEP-WS2-B4-F1 (no page rendered live work).** The live work now renders through the real
  handlers.
  - **Test-only entry point.**
    - `routes/department_workspace.rs` gains `serve`, which runs the real `Query` extractor,
      then `workspace_page` or `department_page`, and returns status, `Cache-Control` and body.
    - The route tests' `get`/`get_detail` now use it.
    - `serve_for_tests` is re-exported as `routes::department_workspace_get`, under
      `cfg(test)`, for the persistence tests that can seed runs.
  - **The `Live` fixture** (`persistence/workflow/department_workspace_live_tests.rs`, built on
    `Org`):
    - People lead Ops and Support; a published company agent (`company_agent`, now visible in
      the persistence tests) leads Tier 2 and is a Support member with a person.
    - Ops has running, waiting, two failed and one succeeded run; Support has running, queued
      and failed.
  - **`department_workspace_live_pages_show_work_attention_leads_and_members`** asserts on the
    rendered pages:
    - **Counts agree.** The Ops card (1 running, 1 waiting, 2 attention), the inspector, and the
      Ops page's summary (1/1/2/1) match; the company summary is 2 running and 3 attention.
    - **Leads.** The card shows the person lead "dana.lee · Person · Lead", and the Tier 2 card
      shows "Agent triage · AI · Lead".
    - **Inspector.** It shows both failures' Review links and the newest open run.
    - **Administrator's view.** On the Ops page, each failed run has a Review link to its run
      page. Running and waiting rows show the linked workflow, "Unassigned · Ops" and their
      state.
    - **The Ops lead (not an administrator)** sees the same 2 items with "no page to open from
      here", no Review link and no run links.
    - **Activity.** Each Ops run has an admitted event, linked, with desk and actor.
    - **Support members.** "Members · 1 AI agent · 1 person", with the person lead, the person
      member and the AI member.
  - **Exporter `department_workspace_export_browser_fixtures_live`** (ignored) writes those
    pages to `$DEPARTMENT_BROWSER_FIXTURES/live/`. It is registered in `check_browser_fixtures`;
    CI's `department_workspace_export_browser_fixtures` filter already matches it by substring.
  - **New browser test
    `department_workspace_live_work_agrees_and_is_captured_at_desktop_sizes`.** The map,
    directory and Ops page at 1600×1000 and 1024×768, light and dark, with:
    - the company summary at 2/3 and the inspector or page at 1/2;
    - 2 Review links, and 2 work rows on the page;
    - the agent lead on the map;
    - no overflow and no page errors.
    It writes 12 `live-*.png` captures (36 PNGs in all in `logs/b4-screenshots/`).
- **Found while reading the live pages:** Activity rows nested `<time>` inside `<time>`. They now
  use `<small>`, and the live test asserts that no nested `<time>` remains.
- **Checks (targeted, final tree):**
  - `cargo fmt --check` and `git diff HEAD --check`: clean.
  - `cargo test --lib -- department_workspace_ rendered_markup_carries_no_inline_javascript
    department_ui_agent_settings_… run_list_query_binds`: 46 passed, 2 ignored (the exporters)
    (`logs/b4-workspace.txt`).
  - Both exporters, then `npm run test:departments`: 14/14 (`logs/b4-departments-browser.txt`).
  - `cargo clippy --all-targets -- -D warnings -A clippy::redundant_field_names`: exit 0
    (`logs/b4-clippy-allow-main-lint.txt`).
- **B4-F2 (optional) disposition.** Recorded:
  - The DB suite and stack budget predate the last edits. The targeted reruns cover the changed
    paths; no full suite is rerun, at the user's request.
  - The Work-tab Succeeded generic plans (147–470 ms) are noted in `docs/performance/run-list.md`
    as the revisit signal.
- **AC9.** "Full gate green" is not met: the user narrowed the gate. `scripts/check.sh` remains
  the command to run for full verification.
- **Evidence note.** The R2 reruns overwrote `logs/b4-workspace.txt`,
  `logs/b4-departments-browser.txt` and `logs/b4-screenshots/`, so
  `UI-DEP-WS2-B4-R1.evidence.json`'s hashes for those files are stale. R1 is superseded. The R2
  manifest (`logs/UI-DEP-WS2-B4-R2.evidence.json`, digest `503fda21…7486`) hashes the current
  files and carries R1's gate logs, which are unchanged, labelled as run on the earlier tree.

### B4 accepted in phase on base `84746971` (2026-11-28)

- **Reviewer verdict.** B returned **PASS** for `UI-DEP-WS2-B4-R2` at digest
  `503fda2155becd89e331e964f6aef7d73a1f71031496c6fd0b4beab7ebd17486`:
  - `-F1` fixed and `-F2` closed;
  - `-F3` is new and optional: the R1 logs were overwritten; name logs per round.
- **Root's checks.**
  - The recomputed digest matches.
  - `check-evidence.py` validates the R2 manifest.
  - HEAD and origin/main are both `84746971`.
  - Coordination is r3, with no notices.
- **Phase ws2 status.** All four batches are accepted in phase: B1-R4, B2-R2, B3-R2, B4-R2. The
  phase is **not integrated**: nothing is committed, since commits are not authorized.
- **AC9 limit.** "Full gate green" is not met. The user stopped `scripts/check.sh` and narrowed
  the gate, then asked for targeted tests only. The remaining command is `scripts/check.sh`, run
  once after `npm ci` in `integrations/cloudroom-plugin` (now done here).
- **Expected failures in that run, all outside this branch:**
  - main's 9 Clippy `redundant_field_names` errors;
  - `doop_agent_current_preparation_reaches_ready_before_model_io` (asserts 7 against main's 9);
  - Doop document timeouts under load.
- **Open, optional or with the user:**
  - `UI-DEP-WS2-B1-F6`: decision links for non-admin managers, a product decision.
  - `UI-DEP-WS2-B1-F8`: a goal-unit label or docs line, and the bind-order modelling note.
  - `UI-DEP-WS2-B4-F3`: per-round log names (a process note).

## B5 — user decisions after acceptance (2026-11-29)

The user's answers of 2026-11-29 to the B4 report:

1. Commit and push to main. For merging main, use a Fable/xhigh sub-agent.
2. `UI-DEP-WS2-B1-F6`: turn on decision links for non-admin managers, with a test.
3. Delete the superseded `ui-departments` worktree.
4. Clean up the retained resources.
5. "B1-F3 explain in docs", read as `UI-DEP-WS2-B1-F8` (a), the goal-card docs line that the
   report offered. B1-F3 is closed.
6. `UI-DEP-WS2-B4-F3`: yes, name logs per round.

Root settings now: Opus 5.5 (the user switched back via `/model`), effort high (`/effort`).
Root authors B5. B is unchanged.

### What changed

- `AttentionUseCases::managed_team_work` (`src/application/attention.rs`): a non-administrator
  keeps the link on a `Decision` item. Every other kind is still cleared. The comment and doc
  now give the reason.
- **The page rule, traced.** `decisions::page` → `read_decision` → `lock_decision` →
  `authorize_run_association` → `association::authorize_association` → `authorize_channel`.
  - For a desk-bound run, the decision page opens for anyone who can **read the desk**.
  - That is not the same as managing it. I first assumed it was, and the first test run
    disproved that: the Support lead read an Ops decision. Log:
    `logs/b5-r1-targeted-first-fail.txt`.
  - The manager's scope is `InspectionContext::inspectable`, built from the visible desks of
    managed departments. So every linked decision sits on a desk the reader can read.
  - Company-associated decisions need `privileged` and never reach this list
    (`company_items: false`).
  - Submitting stays with reviewers: `can_submit` is false for a non-reviewer.
- **Escalations stay unlinked.** The user's question covered decision links. An escalation's
  page needs its recipient, which was not traced further.
- **Test fixture.** `decision_source(principals)` was extracted in `decision_tests.rs`, and
  `DecisionFixture::configured` uses it, so it is one definition. `Org::deciding()` is
  `Org::new` with that workflow, the owner being the only reviewer. `Org::new` now delegates to
  `Org::admitting(f)`.
- **New test** in `department_workspace_live_tests.rs`:
  `department_workspace_live_a_lead_opens_a_decision_on_a_managed_desk`.
  - It parks a production decision (`park_decision`) on the Ops desk.
  - The Ops lead's Overview, through the real route, shows
    `<a class="btn btn-primary btn-sm" href="/ui/workflow-decisions/{id}">Review`.
  - `read_decision` admits the Ops lead and the Support lead (a child-department member who
    reads the members-only Ops desk), both with `can_submit == false`.
  - It refuses a member outside Ops with `NotFound`.
  - `Live::get` now delegates to a free `page(org, user, url)`.
- **Docs** (`docs/departments.md`, "The Departments workspace"):
  - "What the numbers count" gains the goal-card line (B1-F8 a): a goal's card counts its own
    desks, and the goal's status counts every run for it.
  - "Who sees what" now says other managers get links on decisions only, and why.
- **B4-F3.** From B5 on, logs are named `b5-r<round>-*`, and a failing run keeps its own file
  rather than being overwritten.

### Checks (B5 r1)

- `cargo test --lib -- department_workspace_ attention_ workflow::tests::admission_tests::decision_tests message_delivery_tests::managed`
  - The first run failed: 99 passed, 1 failed. The cause was the test's wrong "Support lead is
    refused" assumption, corrected as above. Log: `logs/b5-r1-targeted-first-fail.txt`.
  - The final run gives **100 passed, 0 failed**, 2 ignored. Log: `logs/b5-r1-targeted.txt`.
  - That run covers the new test, `department_workspace_live_pages_…` (the lead's run-failure
    items still unlinked), `…_attention_counts_match_items_and_follow_inspection`,
    `…_attention_delivery_link_only_for_administrators`, `attention_lists_a_decision_…` and
    the `decision_tests` that use the extracted source.
- **The test discriminates.** With links forced off
  (`… != Decision || true`), the new test fails at the Review-link assertion. Log:
  `logs/b5-r1-without-change.txt`. The code was then restored.
- `cargo fmt --check`: clean.
- `cargo clippy --all-targets -- -D warnings`: only main's 9 `redundant_field_names` errors,
  none in B5 files. Log: `logs/b5-r1-clippy.txt`.
- **Not run.** The browser suite (no markup or CSS change; the exported pages are the owner's)
  and the full gate (the user asked for targeted tests only).

### B5 accepted in phase on base `84746971` (2026-11-29)

- **Reviewer verdict.** B returned **PASS** for `UI-DEP-WS2-B5-R1` at digest
  `d1c8e7b26c132813aa227aec3167af55e2781dad7931c5fa04990f7ae4087db7`, with no new findings.
  - `B1-F6` is resolved for decisions. Escalation links stay off and remain untraced.
  - `B1-F8` (a) is fixed; (b) is unchanged.
  - `B4-F3` is adopted.
  - B's own run of 57 tests passed: `logs/b5-r1-reviewer-targeted.txt`.
- **Root's checks.**
  - The recomputed digest matches.
  - The manifest validates.
  - origin/main is still `84746971`, so nothing needed merging.
  - Coordination is r3, with no notices.
- **Not exercised.**
  - The full gate (the user asked for targeted tests only).
  - Decision subject kinds other than a business decision; B checked them by reading.

### B5 integrated (2026-11-29)

B1–B5 were committed as `b1540d4b` and pushed to `origin main` (`84746971..b1540d4b`), as a
fast-forward. Main had not moved, so no merge was needed and no merge sub-agent was used.
`trail check`'s keyword overlaps are explained in the commit message. `gh` is not installed,
so the CI run was not observed.

## B6 — still-open items (2026-11-29)

The user's instruction was "finish still open", after the B5 report. That report listed two
open items: escalation links for non-admin managers, and the stale handoff.

### What changed

- **The escalation page rule, traced.** `escalations::page` → `read_escalation` →
  `read_prelocked_on` → `scope_access_on`.
  - `scope_access_on` applies the decision page's rules: `authorize_reviewer_on` (a company
    person), a company association needs `privileged`, and then
    `association::authorize_association` (desk read).
  - Payload redaction is by `payload_access_on`.
  - Acting (`can_acknowledge`, `can_reassign`, cancel) needs a recipient or an admin.
  - Attention places the item on the same desk the page checks,
    `COALESCE(run.channel_id, refusal.channel_id)`.
  - The managed query leaves out company-wide and direct-address items.
  - So the escalation page opens for every manager the item is listed for.
- **`AttentionUseCases::managed_team_work`.** A non-administrator keeps links on `Decision`
  and `EscalationDecision` items. The comment and doc are updated.
- **Shared test helpers.** `attention_use_cases`, `verified_viewer` and `company_person` moved
  into `adapters::persistence::test_support`. They replace the copies in
  `department_workspace_tests.rs` (imported under their old local names) and in
  `message_delivery_tests.rs`. The new test would otherwise have been a third copy.
- **New test** in `escalation_attention_tests.rs`:
  `department_workspace_attention_links_an_escalation_for_a_lead`.
  - It opens a real escalation (`pending(1)`) on the Team desk, then makes a non-admin person
    lead of Team.
  - The lead's `managed_team_work` lists the escalation with
    `/ui/workflow-decisions/escalations/{id}`.
  - `read_escalation` lets the recipient act. It opens read-only for the lead (no acknowledge,
    reassign or cancel) and refuses a member who cannot read the desk with `NotFound`.
- **Docs.** In `docs/departments.md` "Who sees what", other managers now get links on
  decisions and escalations, and acting stays with reviewers or recipients.
- **Learning.** The B5 learning is replaced by `2026-11-29-decision-and-escalation-pages-open-for-mac02.md`.
- **HANDOFF.** Updated to the integrated state.

### Checks (B6 r1)

- `cargo test --lib -- department_workspace_ attention_ workflow::tests::admission_tests::decision_tests`
  - **101 passed, 0 failed**, 2 ignored. Log: `logs/b6-r1-targeted.txt`.
  - That run includes the new test, the escalation attention tests, the delivery-link test
    (now on the shared helpers), the B5 decision test and all workspace tests.
- **The test discriminates.** With `EscalationDecision` removed from the kept kinds, the new
  test fails at the href assertion. Log: `logs/b6-r1-without-change.txt`. The code was then
  restored exactly.
- `cargo fmt --check`: clean.
- `cargo clippy --all-targets -- -D warnings`: only main's 9 `redundant_field_names` errors.
  Log: `logs/b6-r1-clippy.txt`.
- **Not run.** The full gate (the user asked for targeted tests only) and the browser suite (no
  markup change).

### B6 accepted and integrated (2026-11-29)

- **Reviewer verdict.** B returned **PASS** for `UI-DEP-WS2-B6-R1` at digest
  `82992b785657fe3f0335f0a4d138fddc2b44261b0695f42263cb993b65734d5c`, with no new findings.
  `UI-DEP-WS2-B1-F6` is closed. B's own run of 58 tests passed:
  `logs/b6-r1-reviewer-targeted.txt`.
- **Root's checks.**
  - The recomputed digest matches.
  - The manifest validates.
  - origin/main is still `b1540d4b`, so nothing needed merging.
- **Integration.** Committed and pushed to `origin main` as a fast-forward.
- **Not exercised.**
  - The full gate (the user asked for targeted tests only).
  - The rendering of a restricted escalation payload, which B noted as unchecked.

## B7 — B1-F8 (b), the goal filter in the bind-order model (2026-11-29)

The user's instructions of 2026-11-29: "drop them" (the ws2 test databases), then "yes, do it
and push to main" for B1-F8 (b), then "after that run full test suite and resolve any issues".

- **Databases.** `ui_department_ws2_schema` and `ui_department_ws2_test` were dropped on
  2026-11-29. The full suite will need a database again; see the full-gate section when it is
  written.
- **The gap.** `push_run_page` (`src/adapters/persistence/workflow/reads.rs`) binds department,
  then goal, then channels. The test model `desk_parameters`
  (`src/adapters/persistence/workflow/reads_tests.rs`) had no goal entry, so no shape with a
  goal was checked. The runs board's goal filter is a production query.
- **The change (test only).**
  - `desk_parameters` gains `goal` → `" AND goal_unit_id = "` between department and channels.
  - `run_list_query_binds_the_desk_filters_in_placeholder_order` gains two shapes: `goal`
    (goal alone with a cursor, as the runs board sends it) and `goal_department_desks` (goal
    with department, channels and `finished_since`, which pins the order).
  - They are not in `shapes()`, because that list feeds `scripts/tests/run-list-query-plan.py`,
    whose fixture has no goals.

### Checks (B7 r1)

- `cargo test --lib -- run_list_query_binds_`: **2 passed, 0 failed**. No database is needed.
  Log: `logs/b7-r1-targeted.txt`.
- **The test discriminates.** With the model's goal entry removed, the `goal` shape fails
  (`cursor_created` expected at `$2`). Log: `logs/b7-r1-without-change.txt`. The file was then
  restored.
- `cargo fmt --check`: clean.

### B7 accepted and integrated (2026-11-29)

- **Reviewer verdict.** B returned **PASS** for `UI-DEP-WS2-B7-R1` at digest
  `fd968c66eefe8d951038f4f2cbbb4f44cc29578e36534b4952d9c624f6fd8c94`, with no new findings.
  `UI-DEP-WS2-B1-F8` is closed, and no reviewer finding of this phase remains open.
- **Stale binary, the author's slip.** The forced-failure run restored `reads_tests.rs` with an
  older modification time (`mv` of a copy), so Cargo did not rebuild.
  - B's first run therefore failed on the stale binary: `logs/b7-r1-reviewer-targeted.txt`.
  - B ran `cargo clean -p open_bots --profile test` and reran: 2 passed,
    `logs/b7-r1-reviewer-targeted-rebuilt.txt`.
  - Lesson: after a forced-failure check, restore by editing in place (new mtime), then rerun
    the passing check and keep that log.
- **Root's checks.** The recomputed digest matches, and origin/main is still `3fab05bb`.
- **Integration.** Committed and pushed to `origin main` as a fast-forward.
- **Next.** The user asked for the full suite (`scripts/check.sh`) and for any issues to be
  resolved.

## B8 — the full suite and what it reported (2026-11-29)

The user asked: "after that run full test suite and resolve any issues". This is the AC9 gate that
B4 left unrun.

### First run (HEAD `b2b7c6c9`, shared Postgres on 5432)

Log: `logs/b8-full-check.txt` (started `logs/b8-full-check-started.txt`). 26 gates passed and 17
failed. The database suite ran **5238 passed, 3 failed, 33 ignored**.

| Failed gate | Cause | Kind |
| --- | --- | --- |
| Clippy | nine `redundant_field_names` in test files (already on main) | code |
| Database-backed test suite | the version assertion below, plus two reconciliation tests under load | code, load |
| Stack budget | the same version assertion only (5240 passed, 1 failed); no stack overflow | code |
| Retained workflow evidence | `UI-DEP-WS2-B4-R1.evidence.json` hashed two outputs that the R2 reruns overwrote | **this phase** |
| Reproducible plugin package | Node 24.22.3 instead of the pinned 24.21.0; then `npm ci` through the `/var` symlink | environment, runner |
| Transport abstraction boundary | no `rg` on `PATH` | environment |
| Query statistics prerequisites | the shared server does not preload `pg_stat_statements` | environment |
| Memory extracted suite, Memory standalone journey, Attribution extracted service | system Python 3.9 has no `tomllib` | environment |
| Attribution browser integration | the service's pinned Playwright 1.65.1 was not installed, so 1.55.1 was used | environment |
| Knowledge, Memory, Attribution production images | no Docker daemon | environment |
| Managed Doop service | `DOOP_TEST_UI_CHROME` unset | environment |

### What changed in the repository

- **Clippy.** `principal: principal` → `principal` (eight places) and `role: role` → `role` (one)
  in nine test-only initialisers across eight files.
- **Preparation version assertion.**
  `doop_agent_current_preparation_reaches_ready_before_model_io` asserted version `7`. It now
  asserts `PREPARED_AGENT_VERSION` (9), as its sibling tests do.
  - This is the "deferred Doop assertion" that Plans 05 and 06 and agent-workflow-call left red
    (05SC-C001: "we'll check doop separately"). The constant was bumped while Doop tests were
    filtered out, so the literal went stale.
  - Root read "resolve any issues" as covering it and told the user so. Reverting is one line.
- **`UI-DEP-WS2-B4-R1.evidence.json`.** Checks 1 and 3 (the `department_workspace_` run and the
  browser run with its screenshots) are now `NOT EXERCISED`, with the reason that their retained
  output was overwritten in R2. B4-R2's manifest hashes the current files. This manifest went to
  main stale in `b1540d4b`; the gate was red on main because of it.
- **`scripts/check.sh`.** The work directory is resolved to its physical path. `npm ci` refuses a
  package directory reached through a symlink ("Missing: plugin@0.2.0 from lock file"), and both
  macOS's default `TMPDIR` and `/tmp` are symlinks.
- **`scripts/transport-boundary-check.sh`.** It exits 2 with "ripgrep (rg) is required" when `rg`
  is missing. Before, every rule read the failed `rg` as "no match" and the check passed.
- **`README.md` (Running Checks).** Prerequisites now name Python 3.11 or later and ripgrep, and
  a note covers `TMPDIR` and `docker` for the Doop gate.

### Local prerequisites (nothing installed system-wide)

All under the session scratchpad's `env/` unless noted. `env/check-env.sh` exports them.

- Node 24.21.0 with npm 11.19.0 (official tarball, checksum verified), ripgrep 14.1.1 (release
  tarball, checksum verified), and a `python3` link to Homebrew's Python 3.13.
- A disposable PostgreSQL 18 cluster on port 55432 (`env/pg`, locale `en_US.UTF-8`, `fsync` on)
  with `pg_stat_statements` preloaded and the four settings the README names. The shared server on
  5432 was not reconfigured. Nothing else uses this cluster.
- A colima VM `ui-dep-ws2` (6 CPU, 12 GiB, 40 GiB). Docker is reached through `DOCKER_HOST`, a
  private `DOCKER_CONFIG` carrying the buildx plugin, and a `docker` wrapper on `PATH` for the
  Doop gate's stripped environment. The global Docker context is unchanged.
  - Slip: root first ran a bare `colima start`, which created a `default` profile and switched
    the global context. Root deleted that profile and restored the context within two minutes.
    The `openbot-plan04` profile was never touched.
- `services/attribution/browser/node_modules` and `tmp/attribution-contract-env` (both
  git-ignored), and both pinned Chromium builds, as the README instructs.
- `DOOP_TEST_UI_CHROME` set to the installed Google Chrome (158.0.8127.37).
- `TMPDIR=/Users/mac02/.cache/ws2-check`: short enough for Unix sockets and shared with the VM.

### Reruns of the failed gates (r1)

- **Clippy**, all targets: exit 0. `logs/b8-r1-clippy.txt`.
- **The three failing tests**, alone on the dedicated cluster: 3 passed.
  `logs/b8-r1-targeted.txt`.
- **Retained workflow evidence**: 253 manifests validated, exit 0.
- **Twelve environment gates** through a gate-filtered copy of `check.sh` (since deleted): plugin
  package, transport boundary, query statistics, the three production images, both memory gates
  and all three attribution gates **PASS**. `logs/b8-r1-subset.txt`.

### Managed Doop gate: still red, not fixed here

Four separate things were found. The first two are environment and are solved above.

1. **Socket path length.** Doop's test server (`tsx`) opens a Unix socket under the gate's
   `TMPDIR`. Under macOS's default it is 117 bytes against a 103-byte limit, so the server dies
   before binding ("server did not bind port"). `logs/b8-r1-doop.txt`.
2. **Docker in a stripped environment.** The gate runs Doop's tools with only `PATH` and `HOME`,
   and the storage fixture bind-mounts a directory beside the checkout. With that solved,
   `privateMediaStorage` and `privatePdfRendering` pass (2 files, 11 tests, run alone). These are
   the two files Plan 06 recorded as the deferred Doop failures.
3. **Chrome 158, upstream Doop — open.** Ten tests in `tests/elementPanelBrowser.test.ts` time
   out, alone as well as in the suite. `logs/b8-r1-doop-shared-tmp.txt`: 2692 passed, 10 failed
   (plus `privateMediaStorage` in that run, at fixture setup).
   - Instrumented once in a disposable checkout: the click lands on "Align children bottom
     right", the inline style becomes `align-items: flex-end; justify-content: flex-end`, and the
     children do sit at the bottom right.
   - But `getComputedStyle` reports `flow-end` for both, so Doop's inspector never matches
     `flex-end`, the button never shows as pressed, and the wait times out.
   - The code is upstream Doop (`src/components/FlexLayoutControls.tsx`), which `managed.patch`
     does not touch. Fixing it means patching Doop or pinning Chrome. Left alone under the
     standing Doop deferral.
4. **Acceptance under colima — open, cause not established.** `check-doop.py` stops at the
   service suite, so root ran its later steps by hand. The helper compiled and the Doop image
   built, but acceptance failed with "Local Doop image readiness exceeded 90 seconds".
   `logs/b8-r1-doop-after-suite.txt`.
   - Ruled out: the image itself. Started by hand with the same hardening flags, it answers
     `/healthz` through a loopback-published port, and the runtime check script passes (non-root,
     no capabilities, Chromium sandbox present).
   - Not examined: the harness's relay, its Docker network and the seed-metadata read. Its
     readiness loop swallows `OSError` and `ValueError`, so the log does not say which failed.

### Verification mapping (B8)

| Criterion | Evidence |
| --- | --- |
| AC9: formatting, offline compilation, migrations, database-backed suite | full rerun (below): all four PASS, suite 5241 passed / 0 failed |
| The version test follows the constant | `logs/b8-r1-targeted.txt`; the first run shows it failing at 7 |
| Clippy is clean on all targets | `logs/b8-r1-clippy.txt`; PASS again in the full rerun |
| Retained evidence validates | PASS in the full rerun |
| `check.sh` survives a symlinked `TMPDIR` | the plugin package gate in the full rerun (`TMPDIR` is under `$HOME`, not a symlink) and in `logs/b8-r1-subset.txt` (default `TMPDIR`, a symlink) |
| The boundary check refuses to run without `rg` | `logs/b8-r1-boundary-without-rg.txt` (exit 2) |
| The knowledge browser test cannot deadlock on a held navigation and still catches an unblocked duplicate | `logs/b8-r1-knowledge-browser-stress.txt` |
| The attribution lifecycle test captures its log lines reliably and still fails when they are missing | `logs/b8-r1-attribution-log-capture.txt` |

### Full rerun (HEAD `b2b7c6c9` plus the changes above, cluster on 55432)

Log: `logs/b8-r1-full-check-rerun.txt` (started `logs/b8-r1-full-check-rerun-started.txt`). 39 gates
passed and 5 failed. The database-backed suite: **5241 passed, 0 failed, 33 ignored**. Every gate
that failed in the first run for code or environment reasons passed, except as listed.

| Failed gate | Cause | Disposition |
| --- | --- | --- |
| Browser protocols using native markup | `knowledge-browser.mjs` hung ~16 h at line 89 (32 passed, 1 failed once root stopped its Chromium) | **fixed, below** |
| Attribution extracted service | `attribution_company_lifecycle_operator_signal_survives_restart_and_repair` missed one log line | **fixed, below** |
| Stack budget | 5240 passed, 1 failed: a Doop document agent test timed out; the script reports "unrelated to the stack budget" | Doop stage |
| Doop runner boundaries | `test_tls_ingress_…` fails under Python 3.13 ("Missing Authority Key Identifier") | Doop stage |
| Managed Doop service | as above, plus the open items 3 and 4 | Doop stage |

### Further fixes (r1)

- **`scripts/tests/knowledge-browser.mjs` (from Plan 05, not this phase).** While the test server
  holds the upload's native POST navigation, the test sent `page.evaluate(() => requestSubmit())`.
  Chromium can leave a protocol call to that page unanswered until the navigation commits, and the
  server releases it only after the test's checks: a deadlock, and `page.evaluate` has no timeout.
  - Evidence: a hung copy inspected through the Node inspector had Playwright's main and utility
    contexts present and resolved, one pending `evaluateExpression`, and a pending document for
    the held `POST /ui/knowledge/upload`. Deferring `requestSubmit` inside the page still hung, so
    any protocol call there can hang. Full Chromium (new headless) hung 21 of 24 copies; the
    gate's headless shell 4 of 16 under 8-way load; alone it passed 20 of 20.
  - Fix: the duplicate submit is armed in the page (a one-shot `submit` listener added before the
    first click), so nothing is sent to the page while its navigation is held. The test asserts
    the same two snapshots and `submissions === 1`.
  - Second race found by the same stress: after the "Move document" and "Back to library" link
    clicks, `click()` returns at commit, before `app.js` (a plain script at the end of `<body>`) has
    registered its submit handler. `watchSubmit()` then ran first and recorded the form before it
    was busy (`busy: null, label: "Move document"`). Fix: `page.waitForLoadState()` after both clicks.
  - After: 64 of 64 on the headless shell and 24 of 24 on full Chromium, 8-way. A mutant fixture
    whose busy-once handler no longer prevents the duplicate fails at line 95 in 0.7 s.
- **Attribution log capture (`services/attribution`, not this phase).** The test captures logs with
  a thread-local `tracing` subscriber. Callsite interest is process-global, so a parallel test can
  disable the `info!` "company status healthy" event for it; it failed 1 of 6 full lib runs on a
  quiet machine. A sibling test (`retention/http_tests.rs`) already runs its body in a child test
  process for exactly this reason. That scaffolding is now one helper, `in_log_fixture_process`
  in `http_boundary_tests.rs`, used by both tests. After: 12 of 12 full lib runs; with the expected
  text broken on purpose the parent fails with the child's assertion. `cargo fmt --check` and
  `cargo clippy --all-targets -D warnings` pass in the service.

### Deferred to the Doop stage (user, 2026-11-30: resolve the rest, push, then Doop)

- **Doop document agent tests at their ~60 s bounds** (the stack-budget failure). They take 48–70 s
  alone on this machine against `5 + 3 × steps` ≈ 56 s in `Document::drive` and a 60 s scripted
  model lifetime; the `workflow_run_events_newest` index added in this phase was ruled out (with
  48–55 s, without 53–60 s). Plain steps take ~2 polls; each wait resumption costs another ~3 s
  that the bound does not count. A bound counting waits was tried and is not adopted: the group
  still failed 2 of 3 runs under load. `logs/b8-r1-doop-document-timing.txt`.
- **Python 3.13 and the run-local certificates.** `scripts/doop-test/ingress.py` issues
  certificates without key identifiers; Python 3.13 rejects them. This is also why acceptance's
  HTTPS readiness probe (item 4 above) never succeeded: the loop swallows the `OSError`. A fix is
  drafted outside the tree.
- **Chrome 158 alignment** (item 3): upstream Doop fixed it on 2026-11-24 (`3f1bd4e6`); the backport
  goes through `doop-test.py package`.

### Main integrated (2026-11-30)

`origin/main` moved to `d2152d1b` (three building-view plan commits, plus five
`NO_BACKWARD_COMPATIBILITY_NOTES` entries in `src/main.rs`). A Fable/xhigh sub-agent fast-forwarded
the branch, as the user requires for merges of main; the working-tree diff hash was identical
before and after. The three untracked building-view learnings in `.trail/learnings/` come from
another session in this worktree; the user asked for them to be committed with this batch.


### B8 accepted in phase on base `d2152d1b` (2026-11-30)

- **Review.** B returned PASS for `UI-DEP-WS2-B8-R1` at digest `fd39f7c4…195f`, "as non-Doop issues
  resolved, not as a green gate". B reran the knowledge browser test (real and mutant fixtures) and
  the attribution lib suite: `logs/b8-r1-reviewer-knowledge-browser.txt`,
  `logs/b8-r1-reviewer-attribution.txt`.
- **`UI-DEP-WS2-B8-F1` (low, optional).** The B4-R1 manifest amendment is accepted by B; the
  knowledge browser and attribution gates have been seen to pass only in focused runs, not inside
  `check.sh`. Disposition: one full `scripts/check.sh` run when the Doop stage closes, kept as the
  AC9 evidence.
- **Root's checks.** The recomputed digest matches; origin/main is still `d2152d1b`; no files
  other than this batch's and the three learnings the user asked to include.
- **Next.** Commit and push to main, then the Doop stage.

## B9 — the Doop stage (2026-11-30)

B8 is committed and pushed (`6781cde2`). The user: "merge/push to main before starting doop issues",
earlier "when others are resolved you continue with Doop". Items, from B8's deferral:

### 1. Run-local certificates under Python 3.13 (fixed)

- **Cause.** `scripts/doop-test/ingress.py` issued its CA and server certificate without key
  identifiers. Python 3.13 verifies with `VERIFY_X509_STRICT`, so the client rejected them ("Missing
  Authority Key Identifier"). That failed `test_tls_ingress_…` (the "Doop runner boundaries" gate) and
  is why acceptance's HTTPS readiness probe never succeeded: the loop swallows `OSError` and reports
  "image readiness exceeded 90 seconds" (B8 open item 4).
- **Fix.** Subject key identifiers on both certificates, the authority key identifier on the leaf, and
  `VERIFY_X509_STRICT` set on the client explicitly, as the attribution topology fixture already
  does (learning 2026-11-16 "Include key identifiers in temporary TLS certificates"). CI runs
  Python 3.12 on OpenSSL 3 (ubuntu-24.04), which does not set the flag by default; that is why CI
  never saw this.
- **Checks.** `scripts/tests/doop-test.py`: 46 passed on Python 3.13; the TLS tests pass on the
  system Python 3.9 (LibreSSL). With the identifiers removed, `openssl verify -x509_strict` rejects
  the pair ("Missing Authority Key Identifier", "Missing Subject Key Identifier") and plain verify
  accepts it. The system 3.9 cannot show this: LibreSSL's strict mode has no such check.

### 2. Chrome 158 alignment (backported)

- **Cause.** Chrome 158 computes `flex-start`/`flex-end` as `flow-start`/`flow-end`, so the inspector
  never showed "Align children bottom right" as pressed; ten `tests/elementPanelBrowser.test.ts`
  cases timed out.
- **Fix.** Upstream Doop's `3f1bd4e6` (2026-11-24), alignment hunks only: `flexAlignment()` maps the
  values back where the frame runtime reads `justifyContent` and `alignItems`, and one test wait
  accepts either name. The pinned revision keeps the runtime in `src/lib/frameRuntime.ts` (a template
  string), so the hunk is ported by hand (`logs/b9-backport-chrome158.py`). The commit's other two
  fixes (typed-value drafts, font post-back) target other flaky tests and are not taken.
- **Package.** Regenerated with `doop-test.py package` from a fresh pinned setup: fingerprint
  `351a2180…` → `c93447f6…ef3f`, patch `b50dcb46…` → `b677e149…ad60`. The patch delta is exactly the
  two hunks.
- **Checks.** In the setup's managed source with the gate's service environment:
  `elementPanelBrowser.test.ts` 10 failed / 46 passed before, 56 passed after
  (`logs/b9-doop-element-panel-before.txt`, `logs/b9-doop-element-panel-after.txt`).

### Doop gate, attempt r1 (fingerprint `c93447f6…`)

`logs/b9-doop-gate-r1.txt`, service test output `logs/b9-doop-gate-r1-service-test.txt`. Formatting,
type checking, lint and doc-lint passed; the service suite ran **2710 passed, 1 failed, 17 skipped**
(the 17 need the shared macOS clipboard, as before). The element panel tests and both private
storage files passed inside the gate.

- **The one failure, `tests/runnerQueue.test.ts` "works the oldest card first…".** Three cards queued
  back to back can share a millisecond, and a tie goes to the newest scanned. Upstream fixed the test
  in `c306a992` (2026-11-06, after the pinned revision): the first two cards are made 2 and 1 ms older.
  Backported unchanged (`logs/b9-doop-upstream-c306a992.patch`); test-only.
- **Checks.** `runnerQueue` and `elementPanelBrowser` together: 65 passed; `runnerQueue` alone 15 of
  15. Repackaged: fingerprint `65d20501…17cc`, patch `586479ba…b21f`.

### Doop gate, attempt r2 (fingerprint `65d20501…`): PASS

`logs/b9-doop-gate.txt` (started `logs/b9-doop-gate-started.txt`), evidence in `logs/b9-doop-gate-r2/`
(acceptance summary, the four run reports, image identity, runtime check, service test output).
`scripts/check-doop.py` exited 0: setup; formatting, type checking, lint, doc-lint; **2711 service
tests passed, 17 skipped** (shared macOS clipboard); build; the OpenBot helper; the image; and all
four private acceptance runs (disk and bucket × `all` and `e2e`), 92 PASS lines, 0 FAIL. B8's open
items 3 (Chrome 158) and 4 (acceptance readiness) are closed by items 1 and 2 above.

- **Documentation.** `integrations/doop/README.md` gains "Changes since the retained image": the
  identities and figures above it describe the retained image; the current package (`65d20501…`,
  patch `586479ba…`) adds the 2026-11-11 test-fixture change and the two backports, passed the gate
  with a freshly built local image, and needs a new retained image before deployment.
  `docs/doop-operations.md` points there. `check-integration-docs.py` and
  `integration-boundary.py` pass.

### 3. Doop document agent tests at their ~60 s bounds (moved to B10)

See B8's deferral and `logs/b8-r1-doop-document-timing.txt`. Within a run, nothing wakes the
workflow workers when a step completes (`worker_wakeups` is notified only on admission), so each
step waits for the next one-second poll; that is production behaviour.

## B10 — workflow workers chain a run's steps without waiting a poll (2026-11-30)

**User decision (2026-11-30).** Asked how the Doop document agent tests should stop failing their
~60 s limits, the user chose "Wake worker on step done": when a step completes and the run's next
step is ready, a worker takes it at once instead of at the next poll. Production behaviour changes
(roughly a second saved per step); the tests' bounds stay as they are.

### What the code does today

- `WorkflowWorker::run` (`src/application/workflow/worker.rs:88`): poll one fair page, process its
  candidates, then sleep until the next `PollPolicy` interval (1 s, `src/infra/workflow.rs:73`)
  unless `wakeup` fires, with a 50 ms floor ("a storm cannot exceed one scan per 50ms").
- `worker_wakeups` is notified only by message admission and the schedule materializer (a new run).
- Fair polling (`src/adapters/persistence/workflow/fair_polling.rs:55`) keeps a per-worker,
  per-company cursor with a *horizon*: jobs created after it stay invisible until the cursor wraps
  ("Strict horizon excludes timestamp ties/new arrivals until the next epoch"). A successor job
  created by a completion is therefore found on the **second** scan after it: one scan finishes the
  pass (empty page, cursor wraps, horizon = now), the next sees the job. Measured: plain steps take
  ~2 s (`logs/b8-r1-doop-document-timing.txt`).
- `process_once` returns `WorkDisposition::Done` after every successful port call, including calls
  that may change nothing (e.g. a wait that is not yet resumable). `Done` alone is not evidence that
  rows left the claimable set.

### Decision D1, revision 1 — changes required

B's gate `UI-DEP-WS2-B10-D1` r1 (findings F1–F4 in `agent-review-findings.md`): two early rescans
reach a successor only with one company at the end of its pass (F1); "Advanced" meant "something
committed", not "a next step is ready", although the ports already name the successor (F2); simpler
alternatives were not weighed, and the delay comes from the cursor horizon (F3); the planned tests
would not show the change or its limits (F4). Revision 1 is withdrawn. Its full text: `logs/b10-d1-r1.md`; revision 2's: `logs/b10-d1-r2.md`
(F7).

### Decision D1, revision 3 (for the gate)

Revision 2 drew F5 (continuation results and the per-page bound) and F6 (the pure-batch source
not tied to a committed step); both are folded in below (points 2–4 and the tests).

1. **Continue on the reported successor.** When processing a candidate commits a step and
   persistence names the run's next activation, the same worker processes that activation at once
   as `PollCandidate { scope: successor, work: PollWork::Job }`, through the unchanged `process()`
   path (claims, fences, guards, leases). No rescan, no wakeup, no cursor change.
2. **Where the successor comes from** (existing result types only):
   - I/O step: `complete_io` → `Some(CommittedWorkflowStep { disposition: Committed, successor })`.
     `Replayed`, `None` (refusal or settled failure) and every error: no continuation.
   - Pure steps: `advance_pure` → `BatchResult.continuation` **only when `completed > 0`**, i.e. this
     call committed at least one pure step (`Yielded`, or `Boundary` after progress). `Replay`
     (`completed: 0`, successor of an already completed execution), `Boundary` with `completed: 0`
     (the requested job itself), `Completed` (no next), `Failed` and `Deferred`: no continuation
     (`src/adapters/persistence/workflow/batch.rs:259`, `:345`, `:420`).
   - Waits: `resume_wait` → `Completed(step)` with `Committed` → `step.successor`; `Continued` (a
     parked agent job reopened after its tool-call delivery settled; `reopen_job` sets that same job
     pending, due now) → the same job's scope. Both call sites: the `PollWork::Wait` branch and the
     park-then-resume branches of `PollWork::Job` (`wait.*`, `workflow.call`/`flow.repeat`,
     `decision.human`).
   - Everything else — `Pending`, `Expired`, `Failed`, `Refused`, `NextRound` (the child's first job
     is not known here), run expiry, lease retirement, receipts, finalization, guard failures,
     `Deferred`, `Unsupported` — no continuation; polling handles them as today.
3. **A continuation's result only decides the chain.** The page reactions in `run` — `Deferred`
   breaks out of the page, `Unsupported` with a sticky page withdraws `page.demand`, an error is
   logged — apply to the **polled candidate's** result only, exactly as today. For a continuation,
   anything other than `Done` with a further named successor ends the chain and nothing else: a
   successor that is held by another worker, not due, or refused capacity (`claim_io` → `Deferred`)
   just ends the chain and the page goes on; `Unsupported` never withdraws the polled candidate's
   demand; an error is logged with the continuation's run and ends the chain.
4. **Bounds, per page.** Continuations share one budget per polled page: at most `page_size` (16)
   continuations and at most one poll interval of continuation time across the whole page, checked
   before each continuation, plus shutdown. So a page holds a worker at most one poll interval
   longer than today before it scans again; a long step (e.g. a model call) exhausts the time budget
   and ends chaining for the rest of that page.
5. **Unchanged.** Fair polling (cursor, horizon, company round-robin), the 50 ms floor, `PollPolicy`,
   `worker_wakeups`, claims and fencing. The continuation decision is synchronous; the extra loop
   sits in `run` around the existing `Box::pin(self.process(..))`, adding no async level.

### Why this and not the alternatives (F3)

- **Early rescans (r1).** Pays scans per committed step, depends on company count and cursor
  position, and needs a "progress" notion wider than the successor (F1, F2).
- **Notify `worker_wakeups` on completion.** Buys only the wrap scan; with the horizon the successor
  is still seen a scan later, and every worker wakes.
- **Re-query once after an empty wrap inside `discover`.** Would halve the delay for successors and
  for new runs alike, but changes the fairness protocol for all work; not needed for "a run's next
  step", and admissions are outside the user's request. Left as a separate idea.
- **Sticky demand.** `workflow_dispatch_demand` is the I/O retry channel; reusing it for successors
  would mix retries with progress.

### Invariants and failure modes

- Continuation needs a committed step **and** a named successor, i.e. rows left the claimable set and
  new work exists (`src/application/AGENTS.md`). A failing handler, refusal or replay never
  continues, so a poison candidate keeps today's pace.
- A successor another worker already holds is refused by its claim, as when two workers poll the same
  job today; the chain ends there.
- Lease loss, shutdown and cancellation are handled inside `process()` exactly as for a polled
  candidate; the chain checks shutdown before each continuation.

### Verification plan (F4)

- Application unit tests, scripted port, paused time:
  - an I/O step whose completion names a successor → the successor is processed with no further
    poll (count `poll_fair` calls); a pure batch continuation and a `Continued` wait likewise;
  - `Replayed`, `None`, errors, `NextRound`, `Failed`, and pure `Replay` / `Boundary` with
    `completed: 0`: no continuation;
  - a continuation returning `Deferred` ends the chain but the rest of the page is still processed;
    a continuation returning `Unsupported` does not withdraw the page's demand ticket;
  - the per-page count (16) and time (one interval) budgets end chaining for the rest of the page;
    shutdown mid-chain stops it;
  - **poison batch**: a full page of failing handlers, two iterations without advancing time → no
    continuation and no extra processing.
- Database-backed, production workers: an I/O step followed by an I/O step, and an agent job
  reopened by `Continued`, each finish with no poll interval between them; two worker groups on the
  same run execute each step exactly once (handler call counts), and a second company's run still
  progresses while the first chains.
- The Doop document agent tests, bounds unchanged: before 48–70 s, after measured.
- Focused suites: `application::workflow::worker` tests, `adapters::persistence::workflow` polling,
  lease and completion tests, the Doop document tests, and the stack budget for the worker chain.

### Process note

B noted that this changes workflow workers for every plan while sitting in the ui-department phase.
It stays here because the user chose it to resolve this phase's suite; the records name it as a
workflow-engine change so later readers find it.

### Gate result

B passed `UI-DEP-WS2-B10-D1` **revision 3** (2026-11-30): F1–F6 resolved; F7 (low, records) fixed by
keeping revisions 1 and 2 in `logs/b10-d1-r1.md` and `logs/b10-d1-r2.md`. Left for the batch review to
establish in code: no committed completion names a successor with a future due time (or `Deferred`
then ends the chain), a run whose deadline passes mid-chain, the Doop document timings before and
after, and the stack budget with the new loop.

### Implementation (r1)

- `src/application/workflow/worker.rs`:
  - `process` keeps its signature for its callers (about fifteen tests); it now maps the result of
    a private `process_step`, which returns `Processed { disposition, successor }`.
  - Successors come only from three synchronous helpers, one rule each from D1 r3:
    `committed_successor` (`Committed` only), `batch_successor` (`completed > 0`) and
    `wait_successor` (`Completed` → committed successor; `Continued` → the job itself; else none).
    `process_once`'s three park-then-resume branches now share one `resume_wait` call.
  - `run`: after the polled candidate's own reactions, a `while let` loop processes successors
    through `process_step` (boxed, as the polled candidate is), gated by `ChainBudget` (per page:
    `page_size` successors, one `interval` of their time). A successor's `Deferred`/`Unsupported`
    ends the chain only; its error is logged as "Workflow successor failed".
- Tests:
  - unit (`worker.rs` `tests`): the three helpers' rules, including replay and boundary-at-zero, and
    both budget limits;
  - database (`src/adapters/persistence/workflow/chain_tests.rs`, mounted in `polling_tests.rs`;
    workers poll every 10 s, so finishing within 5 s means chaining): three I/O steps in one pass;
    a one-candidate page stops after one successor; two workers run each step exactly once; a step
    that fails validation names no successor; a resumed wait continues on its pure successor.

### Checks (B10 r1)

All on a fresh migrated database `openbot_b10` on the session cluster (localhost:55432).

- `cargo test --locked --offline --lib -- workflow::worker::tests polling_tests`: **36 passed**
  (the 4 unit tests, the 5 chain tests and the existing polling tests). `logs/b10-r1-focused.txt`.
- **The chain tests discriminate.** With `ChainBudget::admits` forced to `false` (restored in place
  afterwards), 4 of the 5 chain tests fail; the failed-step test passes either way, as it asserts
  that nothing continues. `logs/b10-r1-forced-no-chain.txt`. Rerun after restoring: 5 passed.
- **Doop document tests at a 2 MiB stack** (`doop_setup_tests::document_tests`, 38 tests), three
  runs: **37 passed, 1 ignored, each run**, 157 s per run (before the change: 264–281 s, failures
  in two of three runs). `logs/b10-r1-doop-documents-{1,2,3}.txt`.
- **The two tests that failed the stack budget, alone:** `observe_policy` 30.1 s (before 59.7 s),
  `published_editor` 30.0 s (before 69.4 s), against unchanged ~56–60 s bounds.
  `logs/b10-r1-doop-agent-alone.txt`. What remains is mostly decision and effect waits, which are
  resumed from outside the run and still found by polling, as D1 intends.
- `cargo fmt --all` applied; Clippy and the stack budget run with the final full `check.sh` (B8-F1).

### B10 r1 review and corrections (for recheck `UI-DEP-WS2-B10-R2`)

B passed B9-R1 (no findings) and required changes on B10-R1: `UI-DEP-WS2-B10-F1` (medium) — most of
the accepted test plan was missing and not recorded as dropped; `UI-DEP-WS2-B10-F2` (optional) — no
signal when a budget ends a chain, and an expected deadline expiry mid-chain logs at `warn`.

- **F1, fixed.** `src/application/workflow/worker_chain_tests.rs` (mounted from `worker.rs`) runs
  `WorkflowWorker::run` against a scripted port (pure batches, refused I/O claims, unknown kinds,
  waits; every unscripted port method panics) under paused time. Eight tests:
  - a successor returning `Deferred` ends its chain and the rest of the page still runs, in one poll;
  - a successor returning `Unsupported` does not withdraw the page's demand ticket, while a polled
    candidate's own `Unsupported` still does;
  - **poison page**: a page of failing candidates, twice: each runs once per page, nothing chains,
    and consecutive polls are a full interval apart;
  - the time budget inside `run`: 400 ms successors with a 1 s interval stop after three;
  - shutdown during a successor's step stops the chain;
  - a second company's job in the same page runs after the first run's 16 successors, in one poll;
  - a `Continued` wait runs the reopened job in the same poll;
  - a pure `Replay` (completed 0, a named successor) and an error never continue.
  The I/O-completion replay is covered by `committed_successor`'s unit test; the scripted port
  refuses every I/O claim, so no handler or supervision runs there.
  - Discrimination: with `ChainBudget::admits` forced to `true` (restored in place), the time-budget,
    other-company and budget unit tests fail (`logs/b10-r2-forced-no-budget.txt`).
- **F2, partly taken.** A `debug` line, "Workflow successor chain reached its page budget", now
  marks each chain a budget ends: the tuning signal. A successor's error stays at `warn`, as a polled
  candidate's does today: a run past its deadline is refused the same way on both paths, and that
  path's logging is unchanged by this batch.
- **Checks.** `cargo test --lib -- workflow::worker:: polling_tests` on `openbot_b10`: **44 passed**
  (`logs/b10-r2-focused.txt`); fmt, Clippy (all targets) and `git diff --check` clean
  (`logs/b10-r2-static.txt`). The linker warning "__eh_frame section too large" predates B10 (13
  times in each B8 full run).

### Final full gate (B8-F1) and what it found (2026-11-30)

`scripts/check.sh` on digest `795716d2…b76c` (`logs/b10-full-check.txt`, started
`logs/b10-full-check-started.txt`): **43 of 45 gates passed**, including the browser protocols (the
knowledge test no longer hangs), every attribution gate, the lease budget and the managed Doop gate
(791 s). The two suite gates each had one failure, a different test in each, and each test passed in
the other suite run:

- **Database suite: `provisioning_losing_an_address_race_is_a_conflict_refusal`** ("the actual
  address INSERT must have competed after pre-check"). The test waited with
  `wait_until_backends_are_blocked(pool, 1)`, which counts *every* lock-waiting backend in the shared
  database, then counted its own `INSERT INTO addresses` waiters once. Under full-suite load another
  test's lock wait can satisfy the first count before this INSERT blocks. The test does not use the
  worker loop. **Fixed in the test:** it now waits (same 5 s bound) for its own INSERT, the exact
  query its assertion counts; a regression in which the INSERT never competes still fails with the
  same message. The helper itself (69 callers) is unchanged. `provisioning_dispatch_tests`: 5 of 5
  runs, 29 passed each (`logs/b10-r3-provisioning-race.txt`).
- **Stack budget: `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry`**
  timed out in `ready()` (15 s waiting for a local-agent call outcome). It does run
  `WorkflowWorker::run`. It passed in all four B8 suite runs and in this run's database suite; alone
  5 of 5 (22–24 s, `logs/b10-r2-cloudroom-e2e-alone.txt`); with its module and the provisioning module
  in parallel, 3 of 3 (`logs/b10-r2-failing-modules.txt`). B8's first run already showed it past 60 s.
  Chaining only takes a successor earlier than a poll would, by at most about one interval per page.
  Treated as load-sensitive, not caused by B10, pending the rerun below.
- **Rerun of both suite gates** on the final tree: `logs/b10-r3-suites.txt`.

### Rerun result and stop (2026-11-30, user: "at safe checkpoint, write handoff and stop")

`logs/b10-r3-suites.txt` (started 17:35:44Z, final tree incl. the provisioning test fix):
- **Database suite: FAILED, 5251 passed, 7 failed, 3947 s** (B8's runs and today's first run took
  about 2330 s). Machine was heavily loaded: load average 13–14 on 12 cores, another checkout
  (`bizi44/accounting02`) compiling, colima `openbot-plan04` running. Failures:
  - five `doop_setup_tests::document_tests::agent_tests::doop_agent_*` "document timed out" (the
    tests B10 sped up; at B10 r1 they passed 3/3 at 2 MiB, ~157 s per module run, on a quiet machine);
  - `gateway_tests::wire_tests::integration_service_contract_mcp_deadline_cancels_preparation_and_closes_without_dispatch`
    (`left: (0, 0, 0)`);
  - `agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor`:
    the child (`agent_history_process_driver.rs:117`, calls `WorkflowWorker::process` once) returned
    without reaching its crash barrier. `process` now delegates to `process_step`; by reading it is
    the former body, so a claim refused under load (`Deferred`) is the likely path, **not established**.
  - `provisioning_losing_an_address_race…` and `cloudroom_e2e_cut_points…` **passed** in this run.
- **Stack budget: stopped by the user's checkpoint request** after ~45 min; no result.

**Status: B10 is NOT accepted and nothing is committed or pushed.** B's `UI-DEP-WS2-B10-F3`
(verification gap) stays open and now covers these seven failures too. B9 is accepted in review
(B9-R2 PASS) but is committed together with B10, so it is not pushed either.

**Next action (to decide whether B10 causes these):** on a quiet machine (check `uptime` and other
`cargo`/`rustc` processes first), with one cargo command at a time:
1. Run the seven failing tests' modules with B10 as is, and again with `ChainBudget::admits` forced
   to `false` (chaining off, restored after), several times each, at the default stack and at
   `RUST_MIN_STACK=2097152`. Same failures with chaining off → load, not B10.
2. If chaining-off is clean and chaining-on fails, treat it as a B10 defect: start from the
   agent-history crash child (a single `process` call) and the Doop agent tests.
3. Then rerun both suite gates (database suite and `scripts/stack-budget.sh`), get B's R3 closure of
   F3, `trail check` (three known word-match false positives, see below), commit and push to main
   (the user asked to push once everything is resolved).
- `trail check` exits 1 on three word-match false positives: TASK.md:1486 and :1506 and
  agent-review-notes.md:969 match learnings about the run board's card read and the browser's named
  events; none touch those. Say so in the commit message.

### F3 investigation: the failures are load, not chaining (2026-11-30, after "continue")

- **First A/B** (`logs/b10-r3-ab.txt`, three failing modules, 2 MiB stack, load 12–27): chaining on
  4 and 5 Doop agent failures, off 0 and 2. The agent-history crash child and the MCP deadline test
  passed in all four runs. The agent-history child calls `process` once (no successor loop): its
  3 s crash lease meets load; lease supervision is unchanged by B10.
- **Diagnosis**, with a temporary dump of the run's attempts in the timeout panic and temporary
  `WKTRACE` lines in `run` (both removed; the digest returned to `f98a3656…`). Every timed-out run
  shows the same thing: the agent `edit` step's attempt 1 ends `workflow.interrupted` (released,
  retry-safe, no stop reason) at **12.3–12.6 s**, and attempt 2 is still processing at the test's
  timeout. 12.5 s = the first heartbeat (30 s lease / 3) + the renewal's supervision guard: the
  first `renew_io` (job row lock, then the global capacity row, 2 s attempt bound) does not finish
  in time, supervision stops with `Persistence`, and the step is retried too late for the test's
  budget. In the traced run the `edit` job was polled, not chained.
  (`logs/b10-r3-load/trace-run-0dd05da0.txt`.)
- **Alternating A/B with that dump** (`logs/b10-r3-load/alternating-summary.txt`, same module, 2 MiB):
  chaining **on** 5, 5, 4 of 7 failed; **off** 5, 6, 7 of 7 failed; same signature both ways. Load
  was 12–27 on 12 cores, from other sessions (`bizi44/accounting02` cargo runs) and colima
  `openbot-plan04`. The first A/B's 9-against-2 was noise.
- **Disposition:** the seven failures of `logs/b10-r3-suites.txt` and the stack-budget failure of
  `logs/b10-full-check.txt` are load-sensitive tests on an overloaded machine, not caused by B10.
  The suite gates have **not** passed on the final tree; they need a run on a quiet machine.
  Observed, out of scope: an agent step that outlives its first heartbeat on a slow database is
  interrupted when the renewal misses its 2 s bound; worth its own look if production shows it.

### Acceptance (2026-11-30)

B closed `UI-DEP-WS2-B10-F3` as not caused by B10 and found B10 acceptable for commit (round
`UI-DEP-WS2-B10-R3`, digest `f98a3656…`). **B9 and B10: accepted in phase.** Recorded gate status on
the final tree: **database suite FAIL** (7 load-sensitive failures, `logs/b10-r3-suites.txt`),
**stack budget not passed** (one run failed on the cloudroom timeout, `logs/b10-full-check.txt`; the
rerun was stopped). Owed: both gates green on a quiet machine. B's limits: the first A/B leaned the
other way (explained as noise, not refuted by a quiet run); the cloudroom timeout itself was not
diagnosed. Follow-up outside this batch: an I/O step that outlives its first heartbeat is
interrupted when one renewal misses its 2.5 s bound.

### Quiet-machine rerun (2026-11-30/12-01, user: "Rerun on quiet machine, then push")

The waiter started the gates at 22:58Z after five minutes below load 6 (`5.19 6.11 8.76`); other
sessions' `cargo test --test company_access` runs resumed during the run. Load was 11–15 after the
database suite and 14.7–16.6 after the stack budget. Log: `logs/b10-quiet-gates.txt`.

- **Database suite: FAIL**, 5249 passed, 9 failed (4194 s). Failures: four Doop agent "document
  timed out" (stuck at `edit`) or `failed`; cloudroom e2e `Elapsed`; Google refresh `lease.claim
  not applied: persistence bound elapsed`; `channel_call_response_steps_require_owner` and the
  agent-history crash driver with "Workflow lease transaction timed out"; one channel-reply e2e
  "engine never reached".
- **Stack budget: FAIL**, 5251 passed, 7 failed (5129 s). Five Doop agent/recovery timeouts, the
  agent-history crash driver, and `ui_run_counts::unchanged_pass_is_suppressed…` (1 vs 2).
- **Doop document tests alone at 2 MiB, load 12–18** (`logs/b10-r4-doop-documents-under-load.txt`):
  25 passed, 12 failed, 236 s. The same tests passed 37/37 three times during B10 r1 (157 s each).
  Eleven failures are "document timed out"; the twelfth is `Internal("Invalid immutable run
  provenance")`, which `run_dependencies` returns when its own 5 s read timeout elapses
  (`run_provenance/mod.rs:150`, `.map_err(|_| invalid_provenance())`), so it is also a slow read.
  Follow-up outside this batch: that mapping hides a timeout as corruption.

Every failure is a timeout or a deadline-bound miss. None is an assertion on chaining behavior,
and the failing set moves between runs. This matches the F3 A/B, where chaining off failed as often
as chaining on. **Both gates are still red, so nothing is pushed.** A green run needs the machine
to stay quiet for about 2.5 hours, which the other sessions' test runs have not allowed.

### Idle-machine rerun (2026-12-01, user: "push to main now and wait other sessions")

`ce466f17` was pushed to main first (fast-forward from `6781cde2`). The waiter then held the gates
until 15 minutes without any cargo or rustc process and load below 6. It started at 09:56Z after
waiting 50 minutes, at load `4.65 4.94 6.19`. Log `logs/b10-idle-gates.txt`; load every 5 minutes in
`logs/b10-idle-gates-load.txt`: 6–19, falling to 6–8 only between 11:11Z and 11:21Z.

- **Database suite: FAIL**, 5251 passed, 7 failed, 3555 s. Three Doop agent tests (`edit` ends
  `workflow.interrupted`); two agent-history tests with `agent.unresolved`; one `lease.claim not
  applied: persistence bound elapsed`; the agent-history crash driver.
- **Stack budget: FAIL**, 5251 passed, 7 failed, 3742 s. Six Doop agent/recovery timeouts and one
  policy test.

**Suite duration shows the load.** The one full run at normal speed, `b10-full-check` (B10 code,
2327 s), passed every Doop agent test. The B8 green rerun took 2512 s. Every run since then has taken
3555–5129 s, and in each the same Doop agent tests stop at `edit`, the F3 mechanism: one renewal
misses its 2.5 s guard and the step is interrupted. The "no other cargo" condition does not make the
machine quiet: the other load is not all cargo, and the suite's own load on 12 cores is part of it.

**Status: pushed with both gates red.** Making these gates green on a shared machine needs the
follow-up outside B10: an I/O step whose lease renewal misses one bound is interrupted rather than
tolerated. That change is a concurrency-protocol change and needs its own gated batch.

## B11: a step survives a renewal that fails while its lease still holds (2026-12-01)

User request (after the idle-machine rerun): "yes" to starting a gated batch so that one late lease
renewal no longer ends a running step. Base: `51b379f3` (= origin/main). COORDINATION.md revision
3, no notices for ws2. Root acts as A (Opus 5.5); reviewer B `a32196d23139f48ce` (Fable/medium).

**Problem (evidence: F3 trace `logs/b10-r3-load/trace-run-0dd05da0.txt`; `logs/b10-idle-gates.txt`
lines 5461, 10988).** `supervise_io` (`src/application/workflow/supervise.rs:47-66`) renews at the
first heartbeat (production: 10 s into a 30 s lease). If that one renewal returns an error or misses
its supervision guard (3.5 s), the step stops at once with `StopReason::Persistence`. That releases
the attempt (`StorageFailure`) and records `workflow.interrupted`, even though the expiry the
database last confirmed is still about 17 s away. Under load this cuts the Doop `edit` agent step at
12.3–12.6 s, and the run cannot finish inside the test budget.

### Decision UI-DEP-WS2-B11-D1 (for the architecture gate)

1. **A failed renewal keeps the confirmed window.** On `Err` from `renew_io` or the guard timeout,
   supervision keeps `expires` from the last confirmed window (the claim or the last successful
   renewal). It schedules the next renewal with the unchanged `next_heartbeat(now, window,
   policy)`: no later than one full persistence deadline before that expiry.
2. **Stop when no renewal can land.** If after a failure `now >= expires − persistence_deadline`
   (or the subtraction underflows), stop with `StopReason::Persistence` as today. The other stops
   are unchanged and stay biased first: cancel, the operation/run deadline, `expires` →
   `LeaseLost`. `Ok(None)` (refused) stays an immediate `LeaseLost`. The guard on suspension
   confirmation and on `validate_io` is unchanged.
3. **Each tolerated failure is logged** with `tracing::warn!` (company, run, job; the error or
   "guard elapsed"; remaining window). Raising the tolerance must not hide a sick database
   (AGENTS.md "A raised limit must leave something that fails"). The step still stops when the
   window cannot be extended, and the unit tests pin that stop and its timing.

**Invariants.**
- Ownership is never assumed past an expiry the database confirmed. `renew_owned`
  (`adapters/persistence/workflow/lease.rs:524-535`) only sets `lock_expires_at =
  LEAST(now + duration, run.deadline)` on an unexpired fenced row. No production path changes a run
  deadline (only tests do, verified by grep), so a renewal never shortens the window.
- An unapplied or unresolved renewal leaves the database expiry at or after the local `expires`.
  Windows are anchored before the request (`LeaseWindow` doc), so the local value stays a
  conservative lower bound. Another claimant can take the job only after the database expiry, and
  by then this worker has stopped with `LeaseLost` at the latest.
- The completion transaction still rechecks the fence (`complete_io`), and `validate_io` still runs
  before `Ready`. Correctness of the result does not depend on this change.
- Lock holding: each retry is one bounded `renew_io` (attempt ≤ 2 s holding the job row and global
  capacity row). Retries keep heartbeat spacing and at most two more fit in a 30 s lease
  (≈ 23 s and 27 s), so a sick database sees no burst.

**Failure modes.**
- The database stays down: two or three failed renewals and warnings, then `Persistence` (released,
  retry-safe) no later than the old expiry. Before this change it stopped at the first failure.
- An ambiguous renewal that really applied: the database expiry is later than the local one, and
  the worker stops at its local expiry. That is safe, and it is no worse than today.
- Cancellation while renewals fail: the cancel arm is still first in both selects, so it is
  unchanged.
- The handler future is not polled while a renewal is in flight (existing behavior, unchanged).
  Retries add at most one more such pause per heartbeat.

**Affected contracts.** `supervise_io`, used only by `WorkflowWorker::execute_io`
(`worker.rs:301`) and by tests. Database tests that assert stops (`jev_runtime_recovery_tests`
LeaseLost, `control_tests`, `agent_recovery_tests`, `recovery_tests` HandlerFailed) do not depend
on the first-failure stop. `supervise_tests::workflow_io_supervision_drops_actual_future_on_every_stop`
keeps its `Error`/`Hang` → `Persistence` cases: with a 3 s lease the retry lands at
`expires − 1.5 s`, and the second failure stops.

**Verification plan.**
- Unit tests (paused time, `supervise_tests.rs`):
  - an error then success → the step continues to `Ready`, exactly two renewals, the second at the
    rescheduled heartbeat;
  - repeated errors → renewal instants match `next_heartbeat` against the unchanged window, the
    stop is `Persistence` before `expires`, and release happens after the future is dropped;
  - a hung renewal → the guard elapses, then a retry if one fits, else `Persistence`;
  - refusal is still an immediate `LeaseLost` after one renewal.
- Database test (competing claimant): stall one renewal past its guard with the existing `Gate`
  (`lease_resolution_tests` helpers). The supervised step continues, a second worker's `claim_io`
  gets `None` while the confirmed window holds, and the next renewal succeeds and the step
  completes with one attempt row.
- Then the Doop document tests alone at 2 MiB, and the full database suite and stack budget,
  recording load and duration.

### Decision UI-DEP-WS2-B11-D1 revision 2 (answers gate R1 findings F1–F4)

Revision 1 above stays for the record. Revision 2 replaces its points 1–3 and its verification plan.

1. **Only an unconfirmed renewal is tolerated (F2).** Supervision keeps the confirmed window in two
   cases: `renew_io` returns `AppError::DatabaseTimeout(_)`, or the supervision guard elapses.
   - `DatabaseTimeout` is the bound's "not applied" (`persistence_bound.rs:360-365`) and a server
     lock or statement timeout (`adapters/persistence/mod.rs:171-177`).
   - The adapter's `renew_io` now also reports an unresolved ambiguous renewal (today
     `Conflict("Workflow lease.renew commit outcome unknown")`) as
     `DatabaseTimeout("Workflow lease.renew not confirmed: …")`. For a renewal, "unknown" and "not
     applied" mean the same thing: the database expiry is at or after the confirmed one. The
     `WorkflowLeases::renew_io` doc states this contract. No test asserts the old error for
     `lease.renew` (grep).
   - Every other error stops at once with `Persistence`, as today. That includes `Database(_)`
     (connection loss, decoding), `WorkflowGuard`, `Conflict` from an in-transaction refusal and
     `Internal`.
2. **Retry spacing (F1).** After a tolerated failure, the next renewal is at
   `min(now + policy.retry_delay(), expires − persistence_deadline)`, where `retry_delay` is the
   existing 2 s. It is not a full heartbeat, so once the database answers again, a revocation is
   seen within about 2 s. A renewal takes the global capacity row only after acquiring a connection
   and the job row, and each attempt is bounded by `attempt_bound` (2 s). So one worker holds that
   row for at most half of the failing interval, and a 30 s lease fits at most about four retries.
3. **Stop rule.** After a tolerated failure, if `now >= expires − persistence_deadline`, stop with
   `Persistence`. Otherwise retry as in point 2. A retry started at the last moment may still be
   in flight when `expires` fires; the stop is then `LeaseLost` (F3). Both are released as retryable
   `workflow.interrupted` (`recovery.rs:208-220`). They differ only in the recorded
   `stop_reason` (`lease_lost` vs none, `recovery.rs:249`), so either is acceptable, and the tests
   pin which one occurs.
4. **Each tolerated failure logs a warning** (company, run, job, error or guard elapse, time left
   on the window). A metrics counter is not added: the repository has no metrics facility, and
   adding one is outside this batch. The check that fails early in CI is the set of unit tests that
   pin the stop and its timing (AGENTS.md "raised limit").

**Revocation while renewals fail (F1).** A renewal is also how supervision learns of a revocation:
`Ok(None)` when the run was cancelled or expired, or the job was retired, completed or reopened.
With D1, a revoked step whose renewals keep failing runs on until the confirmed window ends:
at most `lease − heartbeat` after the first failed renewal, about 20 s for 30 s and 40 s at the
60 s maximum. Today a healthy database already learns of a revocation up to one heartbeat late
(10 s / 20 s). Nothing the revoked handler does in that interval can take effect:
- Every effect with external or durable consequence is prepared in a transaction that locks and
  rechecks the live execution fence first. Examples: action dispatch and receipts
  (`action_dispatch.rs`, `action_receipts.rs`), workflow tool calls (`workflow_tool_calls.rs:155`
  `lease::lock_fence`), message intents and publishing, memory steps, and JEV runtime/assets.
  A revoked fence refuses the write.
- With the database unreachable, that preparation cannot commit at all.
- The result itself is fenced twice, by `validate_io` before `Ready` and by `complete_io`.
- What can continue is unfenced local work and a model provider stream, which cost tokens but have
  no business effect, the same as during a heartbeat interval today.
- A failed renewal followed by a refusal stops at the refusal with `LeaseLost`. A unit test pins
  this.

**Verification plan (revision 2; F4).**
- Unit tests (paused time):
  - (a) `DatabaseTimeout`, then success: `Ready`, renewals at 1 s and 1 s + `retry_delay` capped at
    `expires − deadline` (3 s lease → 1.5 s). Also with a 12 s lease, where the cap is not reached.
  - (b) `DatabaseTimeout` repeated: exact renewal instants, then `Persistence` before `expires`;
    the future is dropped before release.
  - (c) A hung renewal: the guard elapses, then a retry; the last-moment hang ends `LeaseLost`.
  - (d) `Database(_)` and `Conflict` refusals: one renewal, then an immediate `Persistence`, as
    today.
  - (e) `DatabaseTimeout`, then `Ok(None)`: `LeaseLost` at the second renewal.
  - The existing every-stop table keeps `Error` → `Persistence`; `Hang` stays `Persistence` for the
    3 s lease (failure at 2.75 s ≥ 1.5 s).
- Database tests with real competing backends (`lease_resolution_gate` helpers, 12 s lease:
  heartbeat 4 s, deadline 3 s):
  - (f) All renewals fail: every renewal `UPDATE` is stalled. Supervision stops no later than the
    local expiry, and the handler is dropped before its release. A competitor's `claim_io` started
    during the stall gets no claim before the database expiry, and once the stall is released with
    the renewals aborted, it claims attempt 2. A completion under the old fence is then refused.
  - (g) One renewal fails, then the next lands: the step completes with exactly one attempt row.
  - (h) The run is cancelled (`cancel_run_on`) while a renewal is stalled. After the stall is
    released with that renewal aborted, the next renewal returns `Ok(None)`, the handler is dropped
    with `LeaseLost`, and nothing is completed.
- Then the Doop document tests alone, the full database suite and the stack budget, recording load
  and duration.

### Gate result and implementation (B11)

Gate `UI-DEP-WS2-B11-G1`: R1 required changes (F1–F4); **R2 PASS for D1 revision 2**. Optional
F5: the repository does have `MonitoringService::increment_counter` (`src/domain/monitoring.rs:63`),
so revision 2's "no metrics facility" was wrong. **Declined:** `supervise_io` does not receive the
monitor, and passing it would add a parameter to every caller (one production caller and nine
tests). The fail-early signal is the unit tests pinning the stop and its timing, plus the warning.

Changes:
- `src/application/workflow/supervise.rs`: implements D1 r2 points 1–4. The tolerated outcomes
  are `DatabaseTimeout` and guard elapse; retries run at `min(now + retry_delay, expires −
  persistence_deadline)`; a warning is logged for each tolerated failure.
- `src/adapters/persistence/workflow/lease.rs` `renew_io`: an unresolved ambiguous renewal
  returns `DatabaseTimeout("Workflow lease.renew not confirmed: commit outcome unknown")`. Every
  error out of `resolve` here is `unresolved()` (`persistence_bound.rs:316-331`). Note for review:
  elsewhere `DatabaseTimeout` means a definite not-applied (the `repoll` doc in `lease_tests.rs`).
  For a renewal, the outcome is either a later expiry or no change; both leave the caller's
  confirmed window valid, so re-asking is safe.
- `src/application/workflow/lease.rs`: the `WorkflowLeases::renew_io` doc states the contract.
- Tests:
  - `supervise_tests.rs`: scripted renewal outcomes and `Timeout`/`Conflict` variants. Plan items
    (a)–(e), as `workflow_io_supervision_unconfirmed_renewal_keeps_the_window_and_retries`,
    `…_stops_when_no_renewal_can_land_before_expiry` (renewals at 4/6/8/9 s, then `Persistence`),
    `…_hung_renewal_retries_then_loses_the_lease_at_expiry` (4/9 s, then `LeaseLost`),
    `…_other_renewal_errors_stop_at_once` and
    `…_refusal_after_an_unconfirmed_renewal_loses_the_lease`.
  - New `lease_unconfirmed_tests.rs` (mounted in `lease_tests.rs`): (f), (g) and (h) against real
    backends, with every renewal COMMIT stalled on the resolution gate.

Checks: supervision unit tests, 12 passed (paused time). DB tests (f)(g)(h): 3 passed in 17 s at
load about 10.

### B11 acceptance criteria and verification mapping (finding F6)

| Criterion | Decisive assertions | Evidence |
| --- | --- | --- |
| B11-AC1: an unconfirmed renewal while the confirmed window holds does not end the step | unit (a) `…unconfirmed_renewal_keeps_the_window_and_retries` (`Ready`; renewals at 4/6 s and 1/1.5 s); DB (g) `…then_landed_renewal_completes_one_attempt` (`Ready`, completion commits, one `completed` attempt row) | `b11-focused.txt`, `b11-db-unconfirmed.txt` |
| B11-AC2: ownership never outlives the confirmed expiry; a competitor gets the job only afterwards | DB (f) `…renewals_stop_by_expiry_before_any_competitor_claims` (handler dropped at or before local expiry; competitor gets nothing during the window; claim of attempt 2 only at or after expiry; old-fence completion `Ok(None)`); unit (b) (4/6/8/9 s then `Persistence`), unit (c) (4/9 s then `LeaseLost`) | same |
| B11-AC3: refusals and other errors stop as before | unit (d) `…other_renewal_errors_stop_at_once` (one renewal, then `Persistence`); unit (e) and DB (h) (an unconfirmed renewal, then a refusal or a cancelled run → `LeaseLost`, nothing completed) | same |
| B11-AC4: tolerance leaves a signal that fails early | exact stop timings in units (b) and (c); a warning per tolerated failure (`supervise.rs`) | same |
| B11-AC5: callers of `supervise_io` and the lease adapter are unaffected | focused run, 1115 passed, 0 failed | `b11-focused.txt` |
| B11-AC6: the full gates (the Doop document tests alone, the database suite, the stack budget) | not yet run | — |

The tests discriminate. With HEAD's `supervise.rs` restored temporarily, unit tests (a) and (e)
and DB tests (f), (g) and (h) fail (`b11-old-supervision-discrimination.txt`). The two passing
tests in that log are unrelated tests the name filter `unconfirmed` also matched (B's correction;
my earlier note to B called them the unchanged-behaviour tests, which was wrong). Units (b), (c)
and (d) were not in that run. (b) and (c) assert retries that the old code never makes, so they
discriminate by construction; (d) pins behaviour that did not change.

F7 (optional, applied): test (h)'s comment now says the run is cancelled after the unconfirmed
renewal and before the retry. That is a comment-only change, so the digest moves from
`fb607353…` to `75b8468b…`. F7's convention point (`DatabaseTimeout` for `lease.renew` covers
"not confirmed") is accepted as stated in the port doc.

### B11 review result and full gates

`UI-DEP-WS2-B11-R1` PASS at `fb607353…` (F6 required, F7 optional); `UI-DEP-WS2-B11-R2` **PASS at
`75b8468bd6cb30eb9743d618966f4cedf5e641de6e7771618af8efa1960f9946`**, with no open B11 findings.
**B11 is accepted in phase for AC1–AC5; AC6 (full gates) is pending.**

- **Doop document tests alone at 2 MiB** (`logs/b11-doop-documents.txt`): 37 passed, 1 ignored,
  188 s, load 5.6–9.9. No renewal went unconfirmed in that run, so it shows no regression; it does
  not exercise the new path.
- **Full database suite and stack budget:** started after one quiet minute on a fresh database
  `openbot_b11_gates` (`$S/b11-gates.sh`). Log `logs/b11-gates.txt`, load samples in
  `logs/b11-gates-load.txt`.

**Full gates with B11 (2026-12-01 18:03–19:48Z, `logs/b11-gates.txt`; load `logs/b11-gates-load.txt`):**
the gates started at load 4.2 after 76 minutes of waiting, and other sessions then pushed load to
10–51 (peak 51.2 at 18:43Z).
- **Database suite: FAIL**, 5263 passed, 3 failed, 2724 s. All three are Doop agent tests,
  "document timed out" (test budget `5 + 3 × steps` s) with the run still `running` at `edit`.
- **Stack budget: FAIL**, 5258 passed, 8 failed, 3524 s. Seven Doop agent tests time out the same
  way or wait on `reconciliation`/`effect`, and one agent-history crash driver.
- **The B11 mechanism engaged and held.** 16 renewals went unconfirmed (all "lease.renew not
  applied: persistence bound elapsed", 9.4–17.6 s of window left), and no step was interrupted. The
  B10 idle rerun had 3 `workflow.interrupted` steps and 7 suite failures at lower load (6–19).
  What remains is the tests' own wall-clock budgets on a machine at 2–4× its 12 cores.

AC6 stays **red**. It is a load symptom, not a B11 defect: no failure has a lease interruption as
its cause.

### Quiet-machine full `scripts/check.sh` rerun (2026-12-03)

Ran the full `./scripts/check.sh` (all 45 gates) on the quiet machine (load average ~2.1 at start,
~4.8–5.2 during Rust suites):
- **44/45 gates PASS**, including:
  - Database-backed test suite (isolated network): **PASS** (`5,266 passed, 0 failed, 33 ignored`, 2196 s).
  - Stack budget (2048 KiB): **PASS** (`5,266 passed, 0 failed, 33 ignored`, 2185 s).
  - Lease budget: **PASS** (310 s).
  - Knowledge production image: **PASS** (349 s).
  - Memory (model prep, extracted suite, backup/restore, standalone journey, OpenBot integration, image): **PASS**.
  - Attribution (extracted service & contracts, browser integration, image): **PASS**.
  - Managed Doop service and private integration: **PASS** (733 s).
- **1/45 gate FAIL**: `Browser protocols using native markup` failed 1 of 33 tests:
  `scripts/tests/workflow-agent-picker-browser.mjs` (`reviewer roles and people update unsaved
  source with visible progress and stale-response protection`, line 209 `expect.poll(() => typeof
  release).toBe('function')`).
  - **Root cause:** `selectOption('role:reviewer')` triggered an HTMX `outerHTML` swap on
    `#workflow-reviewer-picker`, and Playwright clicked `Use reviewer` during HTMX 2.0.4's 20 ms
    `settleDelay` window (after DOM insertion enabled the button, before `settle` ran `processNode`).
    The reviewer test also lacked the `ready()` settling wait used in the agent-picker test.
  - **Fix:** Added `afterPickerSettle` (waits for `htmx:afterSettle` on the replaced picker) and
    `ready()` (`.htmx-added, .htmx-settling, .htmx-request` count 0) around picker swaps in
    `scripts/tests/workflow-agent-picker-browser.mjs`.
  - **Re-verification:** `workflow-agent-picker-browser.mjs` passed 10/10 consecutive runs; the
    re-exported browser protocol suites (`31/31` with `workflow-agent-picker-browser.mjs` passing
    2/2), `scripts/tests/check-runner.py` (10/10), and `git diff HEAD --check` all passed.
- **AC6 is now PASS.**
