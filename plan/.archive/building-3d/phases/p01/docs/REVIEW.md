# Phase p01 Review Record (`building-3d` / `p01`)

Owned by independent Reviewer (B).

## Rounds

| Round | Date | Stage | Model | Base / HEAD / Digest | Verdict | Notes / Findings |
| --- | --- | --- | --- | --- | --- | --- |
| `B3D-P01-B1-R1` | 2026-12-05 | batch review | Gemini 4 Neon (High) | `afdbc381` / `afdbc381` / `6cf7467addd976866ac24d8e5dc9edd31248b6f8af58c16162fc2ace067a17d5` | **FAIL** | `B3D-P01-B1-R1-N1`, `F1`, `F2`, `F3`, `F4`, `S1`, `S2` |
| `B3D-P01-B1-R2` | 2026-12-05 | correction recheck | Gemini 4 Neon (High) | `afdbc381` / `afdbc381` / `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115` | **PASS** | `B3D-P01-B1-R2-N1`; resolved `F1`–`F4`, `S1`–`S2` |

## Notes

### `B3D-P01-B1-R1-N1`

- **Identity**: Round `B3D-P01-B1-R1`, stage `batch review`, branch `plan08_ph1`, base/HEAD `afdbc381658ca21548440fafa55c839aef8a59a0`, verified snapshot digest `6cf7467addd976866ac24d8e5dc9edd31248b6f8af58c16162fc2ace067a17d5` (exclusions `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`). Evidence manifest `B3D-P01-B1-R1.evidence.json` validated (`PASS: 2, FAIL: 0, NOT EXERCISED: 0`).
- **Coordination freshness**: `plan/building-3d/COORDINATION.md` is at rev `1` (`B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1`), matching the pinned extract `logs/B3D-P01-B1-R1.coordination.md` with no newer cross-phase notices. Pre-existing untracked `.claude/skills/new-test-server/` preserved untouched.
- **Inspected**:
  - Requirements: `plan/building-3d/README.md`, `plan/building-3d/01-building-model-and-reads.md`.
  - Instructions: `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/adapters/http/pages/AGENTS.md`.
  - Code & diffs: `src/application/ports/building.rs`, `src/application/department_workspace/{building.rs,building_tests.rs,mod.rs,request.rs,detail.rs}`, `src/adapters/persistence/{building.rs,department.rs,channel.rs,workflow/department_workspace_building_tests.rs,workflow/department_workspace_tests.rs,workflow/reads_tests.rs}`, `src/adapters/http/{routes/department_workspace.rs,routes/department_workspace_tests.rs,pages/department_workspace/{building.rs,mod.rs,inspector.rs,detail.rs,workspace.js,tests.rs},security.rs}`, `scripts/tests/run-list-query-plan.py`, `migrations/20260817000000_init_schema.sql` (unit-resource indexes and table schemas).
  - Retained check logs: `logs/p01-b1-focused.txt`, `logs/p01-b1-query-plan.txt` (reviewer did not re-run cargo/psql because concrete code/test defects already require a fix round).
- **Coverage & status distinctions**:
  - **PASS**: `01A.1`–`01A.7` pure layout (`building_layout` DFS order, rename/archive stability, 8/floor, no gap on hidden units, deterministic FNV-1a+SplitMix64 decoration, `resolve_floor`), `01B.2`–`01B.3` desk/seat caps and separate agent vs seat counts, `01B.6` plain-member / manager / unreadable-desk work isolation, `01B` query plans for `building_open_run_counts` and `building_active_seats`, `01C.1`–`01C.3` core URL state + JSON `<`/`>`/`&` escaping + non-executable `<script type="application/json">`.
  - **FAIL**: `01B` / `01C` person-email PII leakage in `OfficePrincipal.detail` (`F1`), archived-department selection breaking `Map`/`Directory` tabs and inspector detail links (`F2`), single-letter SQL aliases + unbounded `building_structural_totals` + unexercised `parent` join in `building_errand_origins` query-plan check (`F3`).
  - **NOT EXERCISED**: `01B.4` `MEMBER_PREVIEW` people cap and `lead` projection (claimed PASS in `TASK.md`, absent in tests), `01B.6` `seat.active == Some(false)` branch, HTTP-level cross-tenant rejection on `view=building` (`F4`).
- **Outcome**: **FAIL** for `6cf7467addd976866ac24d8e5dc9edd31248b6f8af58c16162fc2ace067a17d5`; 4 actionable defects (`F1`–`F4`) and 2 optional suggestions (`S1`–`S2`).
- **Process lesson**: Cross-checking `TASK.md` acceptance claims directly against test assertions caught an overstated claim (`people at MEMBER_PREVIEW (5)` had zero test assertions), and inspecting the raw `EXPLAIN ANALYZE` lines caught `(never executed)` on the `parent` join of `building_errand_origins`.

### `B3D-P01-B1-R2-N1`

- **Identity**: Round `B3D-P01-B1-R2`, stage `correction recheck`, branch `plan08_ph1`, base/HEAD `afdbc381658ca21548440fafa55c839aef8a59a0`, verified snapshot digest `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115` (exclusions `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`). Evidence manifest `B3D-P01-B1-R2.evidence.json` validated (`PASS: 2, FAIL: 0, NOT EXERCISED: 0`).
- **Coordination freshness**: `plan/building-3d/COORDINATION.md` remains rev `1` (`B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1`), matching `logs/B3D-P01-B1-R2.coordination.md`. Pre-existing `.claude/skills/new-test-server/` preserved untouched.
- **Inspected delta**:
  - `src/application/ports/building.rs`, `src/adapters/persistence/building.rs`, `src/application/department_workspace/building.rs`, `src/adapters/http/routes/department_workspace.rs`, `src/adapters/http/pages/department_workspace/{mod.rs,inspector.rs}`, `scripts/tests/run-list-query-plan.py`, `src/adapters/persistence/workflow/department_workspace_building_tests.rs`, `src/adapters/http/routes/department_workspace_tests.rs`.
  - Retained evidence logs: `logs/p01-b1-r2-focused.txt` (`cargo fmt --check`, `git diff --check`, 27/27 focused Rust unit/DB/route/module tests), `logs/p01-b1-r2-query-plan.txt` (1,096,024-row seed with 24 open errand child runs exercising `building_errand_origins` `parent` index self-join for 24/12/3 loops in both `auto` and `force_generic_plan`).
  - Reused unaffected R1 inspection of `01A` layout, `Location` URL encoding, CSP, and schema indexes.
- **Coverage & status**: All Batch 01 criteria (`01A.1`–`01A.7`, `01B.1`–`01B.7`, `01B-query-plan`, `01C.1`–`01C.3`) and R1 findings (`F1`–`F4`, `S1`–`S2`) are now exercised with decisive assertions and **PASS**. Note: full workspace-wide test suite is deferred to the final phase gate per repo verification policy (`NOT EXERCISED` here by design).
- **Outcome**: **PASS** for `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`.

## Findings

### `B3D-P01-B1-R1-F1` — Actionable defect | Severity: High | Category: Security / Privacy & Data Contract
- **Evidence**:
  - Observed: `src/adapters/persistence/building.rs:373` (`floor_leads`) and `src/adapters/persistence/building.rs:422` (`floor_people`) select `account.email::text AS detail`, and `src/application/department_workspace/building.rs:373,831,843` serialize `OfficePrincipal.detail` into the embedded JSON block (`<script type="application/json" id="dw-building-data">`).
  - Required: Existing workspace views (`src/adapters/http/pages/department_workspace/mod.rs:216-228`, `inspector.rs:177-193`, `detail.rs:395-408`) never render `principal.detail` (user email) to viewers; `01-building-model-and-reads.md` (`01B.3`–`01B.4`, `01C.3`) asks for name/avatar matching workspace members and minimal IDs/enums, not user emails.
- **Impact**: Every viewer of `view=building` (including plain members) receives raw email addresses of leads and person members in the page's JSON data block.
- **Fix**: Drop `detail` (email) from `OfficePrincipal` in the Building projection JSON (and stop selecting `account.email` in `floor_leads`/`floor_people`), keeping only what the workspace already shows (ids, kind, name, avatar). Verify in tests that user email addresses do not appear in the Building JSON block.
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): removed `detail` from `OfficePrincipal` (`application/department_workspace/building.rs:369-375`), stopped selecting `account.email` in `floor_leads`/`floor_people` (`adapters/persistence/building.rs:378-382,425-445`), and asserted zero email leakage in both DB projection and HTTP route tests.

### `B3D-P01-B1-R1-F2` — Actionable defect | Severity: High | Category: Correctness / Navigation
- **Evidence**:
  - Observed:
    - `src/adapters/http/routes/department_workspace.rs:220-229` defaults `request.selected` to `projection.floor.units.first()` when `department_id` is omitted, which can be an archived department (and clicking an archived office also selects it).
    - `src/adapters/http/pages/department_workspace/mod.rs:490-510` (`view_tabs`) clears `floor`, `branch`, and `sort` when switching from `Building` to `Map` or `Directory`, but retains `next.request.selected`. Navigating to `view=map&department_id=<archived_id>` fails in `DepartmentWorkspace::listing` -> `scope.department(id)?` (`src/application/department_workspace/mod.rs:372`) with **404 NotFound**.
    - `src/adapters/http/pages/department_workspace/inspector.rs:38-54` checks `view.listing.cards.items.iter().any(|card| card.department.id == id)`, which is always false for an archived department (or any Building unit past `MAP_NODE_LIMIT`), rendering a misleading `"Selected department is outside this filter. Clear filter"` banner whose link cannot clear it.
    - `src/adapters/http/pages/department_workspace/inspector.rs:74,87,121-126,199-205,239-245` emits `Open {name}`, `View all members →`, and `View all desks →` links to `/ui/departments/{archived_id}?...`, which fails in `DepartmentWorkspace::detail` -> `scope.department(department)?` (`src/application/department_workspace/detail.rs:85`) with **404 NotFound**.
  - Required: `01A.4` keeps archived departments visible on floors in the Building view without breaking workspace navigation (`01C.1`).
- **Impact**: Opening a floor whose first office is archived, or selecting any archived office in Building view, breaks the `Map`/`Directory` tabs and inspector action links with 404s and displays a false filter warning.
- **Fix**:
  - In `view_tabs` (`pages/department_workspace/mod.rs`), clear `next.request.selected` when switching to `Map`/`Directory` if the selected department is archived (`view.scope.department(id).is_err()`).
  - In `inspector.rs`, suppress the `"outside this filter"` notice on `DepartmentView::Building` (or archived departments) and avoid emitting 404-producing `/ui/departments/{id}` links for archived departments (or support read-only archived detail reads consistently). Add a route test covering Building view with an archived department selected.
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): `resolve_workspace_selection` prefers active offices by default (`routes/department_workspace.rs:168-189`), `view_tabs` clears archived `selected` when switching away from Building (`pages/department_workspace/mod.rs:503-512`), `inspector.rs` suppresses `"outside this filter"` on Building/archived and omits 404 detail links (`inspector.rs:38-45,75-91,106-109,214-216,257-259`), verified by route test (`routes/department_workspace_tests.rs:1213-1255`).

### `B3D-P01-B1-R1-F3` — Actionable defect | Severity: Medium | Category: Persistence Rules, Bounds & Query-Plan Evidence
- **Evidence**:
  - Observed:
    - `src/adapters/persistence/building.rs:468-480` (`floor_props`) uses single-letter table aliases `d`, `k`, `m`, `h`, `c`, `s`, and line 52 (`BUILDING_ACTIVE_SEATS_SQL`) uses initial `av`. `src/adapters/persistence/AGENTS.md:435-440` requires "**Alias to a word, not an initial**".
    - `src/application/ports/building.rs:129-133` / `src/adapters/persistence/building.rs:86-93` (`building_structural_totals`) accepts an unbounded `&[DepartmentId]` slice without enforcing or chunking a per-call limit (unlike `building_floor_details` with `MAX_BUILDING_FLOOR_DEPARTMENTS` and `DepartmentPersistence::summaries` with `MAX_DEPARTMENT_SUMMARIES = 101`; see `src/AGENTS.md:189-195`).
    - `plan/building-3d/phases/p01/docs/logs/p01-b1-query-plan.txt:521-736`: every `building_errand_origins` execution (`auto` and `force_generic_plan`) yields `rows=0.00` on `run` (`Rows Removed by Filter: 6250`) and `(never executed)` (`Index Searches: 0`) on the `JOIN workflow_runs AS parent` arm because `SEED` in `scripts/tests/run-list-query-plan.py` has no open child runs (`parent_run_id IS NOT NULL`) on `ACTIVITY_DESKS`.
  - Required: Full-word SQL aliases (`src/adapters/persistence/AGENTS.md`), bounded persistence calls (`src/AGENTS.md`), and representative `EXPLAIN (ANALYZE, BUFFERS)` execution for every new `workflow_runs` statement (`01B`, `src/adapters/persistence/AGENTS.md:172-185`).
- **Impact**: Violates persistence style and boundary rules, and leaves the `parent` self-join plan of `BUILDING_ERRAND_ORIGINS_SQL` unverified under actual open child runs.
- **Fix**:
  - Rename aliases to full words (`department`, `doc`, `mcp`, `http`, `model`, `skill`, `active_version`).
  - Bound `building_structural_totals` (e.g. enforce `MAX_DEPARTMENT_SUMMARIES` at the port boundary and chunk in `DepartmentWorkspace::building`, matching `summaries`).
  - Seed representative open child runs across `ACTIVITY_DESKS` in `building_measurements` of `scripts/tests/run-list-query-plan.py` so `building_errand_origins` executes its `parent` join in both `auto` and `force_generic_plan` modes, and re-capture `logs/p01-b1-query-plan.txt`.
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): replaced all single-letter/initial aliases in `adapters/persistence/building.rs` with full-word aliases, enforced `MAX_BUILDING_STRUCTURAL_DEPARTMENTS = 200` with caller chunking (`ports/building.rs:18`, `persistence/building.rs:91-95`, `application/department_workspace/building.rs:465-473`), and added `BUILDING_ERRAND_SEED` in `scripts/tests/run-list-query-plan.py:459-473` so `building_errand_origins` executes its indexed `parent` self-join for 24/12/3 loops across both plan modes (`logs/p01-b1-r2-query-plan.txt:528-724`).

### `B3D-P01-B1-R1-F4` — Actionable defect | Severity: Medium | Category: Test Coverage & Evidence Integrity
- **Evidence**:
  - Observed:
    - `TASK.md:62` marks `01B.1–5` as `PASS` claiming `"people at MEMBER_PREVIEW (5)"` is asserted by `building_projection_caps_desks_seats_counts_agents_separately_and_keeps_archived_and_props`, but `src/adapters/persistence/workflow/department_workspace_building_tests.rs:395-515` never seeds >5 person members and contains zero assertions on `people` or `lead`.
    - `building_projection_authority_...` (`department_workspace_building_tests.rs:194-392`) tests `seat.active == Some(true)` and `seat.active == None`, but never tests `seat.active == Some(false)` (an inspectable desk where an agent seat has no open run using its version).
    - `department_workspace_building_route_floor_state_selection_and_json_contract` (`src/adapters/http/routes/department_workspace_tests.rs:1098-1190`) does not attempt another tenant's `company_id` or `department_id` on `view=building` (required by `src/adapters/http/AGENTS.md:25-26`).
  - Required: Every claimed acceptance criterion in `TASK.md` must have an exercised production path and decisive assertion; HTTP routes must test cross-tenant IDs.
- **Impact**: `01B.4` (`MEMBER_PREVIEW` cap and `lead` projection), the `active == Some(false)` branch of `01B.6`, and HTTP-level cross-tenant refusal on `view=building` are `NOT EXERCISED`.
- **Fix**: Add assertions covering >`MEMBER_PREVIEW` people capping and `lead` projection, `seat.active == Some(false)` on an inspectable desk, and HTTP `view=building` refusal (404) for foreign `company_id` and foreign `department_id` (plus archived selection per `F2`).
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): added 7 person members + `MEMBER_PREVIEW` cap + `lead` + no-email assertions (`department_workspace_building_tests.rs:487-541`), added idle-seat `active == Some(false)` assertion alongside `Some(true)` (`department_workspace_building_tests.rs:201-212,317-332`), and added HTTP foreign `company_id`/`department_id` 404 + archived-selection tests (`routes/department_workspace_tests.rs:1191-1255`).

### `B3D-P01-B1-R1-S1` — Optional suggestion | Severity: Low | Category: Correctness Hygiene
- **Evidence**: `src/adapters/persistence/building.rs:98-101` (`building_structural_totals`) and `src/adapters/persistence/building.rs:328-330` (`floor_seats`) filter `binding.active` without `AND binding.thread_id IS NULL`. `workflow_bindings` allows thread-scoped bindings (`thread_id IS NOT NULL`, see `migrations/20260817000000_init_schema.sql:5275` and `src/adapters/persistence/workflow/schedules.rs:795`).
- **Suggestion**: Add `AND binding.thread_id IS NULL` so thread-scoped bindings are never counted as desk-level seats.
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): added `AND binding.thread_id IS NULL` in `building_structural_totals` and `floor_seats` (`adapters/persistence/building.rs:107,337`).

### `B3D-P01-B1-R1-S2` — Optional suggestion | Severity: Low | Category: Maintainability
- **Evidence**: `workspace_page` (`src/adapters/http/routes/department_workspace.rs:170-268`, ~98 lines) and `build_building_summary` (`src/application/department_workspace/building.rs:683-769`, 86 lines with 8 `let mut` accumulators) slightly exceed the `src/AGENTS.md:41-43` split guidelines (~80 lines / ~6 `let mut` accumulators).
- **Suggestion**: Extract a synchronous helper for Building view request/selection resolution or summary accumulation when next touching these functions.
- **Resolution**: Open (`B3D-P01-B1-R1`) -> **Resolved** (`B3D-P01-B1-R2`): extracted `resolve_workspace_selection` (`routes/department_workspace.rs:168-189`) and `accumulate_floor_work` (`application/department_workspace/building.rs:695-725`).
