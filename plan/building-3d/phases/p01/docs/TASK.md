# Phase p01: Building model and reads (`plan/building-3d/01-building-model-and-reads.md`)

## Metadata

- **Plan / Phase ID**: `building-3d` / `p01`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Status**: `accepted in phase` (`B3D-P01-B1-R2` PASS for `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`)
- **Record root**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/phases/p01/docs`
- **Authoritative coordination**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md` (last checked rev `1`; applicable notices: `B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1` — acknowledged)
- **Root / Author (A) conversation**: `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` (Gemini 4 Neon (High), confirmed via session settings)
- **Reviewer (B) conversation**: `b54c8aed-c4fb-409b-ae00-39a3c8eafbac` (Gemini 4 Neon (High) via `Model: "inherit"`)
- **Context handling**: Antigravity host-default auto-compaction (no 75% override); durable checkpoints + phase-boundary B reset
- **Worktree / Branch**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Starting commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Review base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Current HEAD**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Frozen snapshot digest (`B3D-P01-B1-R1`)**: `6cf7467addd976866ac24d8e5dc9edd31248b6f8af58c16162fc2ace067a17d5` (FAIL — `F1`–`F4`)
- **Frozen snapshot digest (`B3D-P01-B1-R2`)**: `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`
- **Preserved pre-existing changes**: untracked `.claude/skills/new-test-server/`
- **Snapshot exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`
- **Prerequisites**: `main` at `afdbc381658ca21548440fafa55c839aef8a59a0` (`ui-department` workspace already landed)
- **Resources**: Postgres `postgres://mac02@localhost:5432/open_bots_plan08_ph1` (DB-backed tests use isolated `_test` / `own_database`); local Cargo target dir
- **Original requirements**:
  - `plan/building-3d/README.md`
  - `plan/building-3d/01-building-model-and-reads.md`
- **Applicable instructions**: `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`

## Scope and Design Decisions

Batch `B1` covers all three sub-batches of `01-building-model-and-reads.md`:

- **01A Layout (`src/application/department_workspace/building.rs`)**:
  - Pure function `building_layout(visible: &[Department]) -> BuildingLayout` (no DB, no clock).
  - Depth-first walk of visible departments; siblings ordered by `(created_at, id)` so renames move nothing.
  - Root department is ground floor (index `0`, `lobby`). Non-root departments fill office floors `1..` at `OFFICES_PER_FLOOR` (`8`) offices per floor (4 north, 4 south), named after the top-level visible departments represented on that floor in walk order.
  - Archived visible departments stay in the layout (`ArchivedUnits::Include` for Building view; Map and Directory keep `ArchivedUnits::Exclude`).
  - Hidden departments are absent from `visible` and leave no gap.
  - Decoration (`plant`, `artwork`) is a deterministic FNV-1a 64-bit hash of `(department_id, slot)` mapped to fixed enums.
- **01B Floor projection (`src/application/ports/building.rs`, `src/adapters/persistence/building.rs`, `src/application/department_workspace/building.rs`)**:
  - Cohesive `BuildingReads` port implemented on `PostgresPersistence`.
  - Fixed number of bounded SQL queries per floor read (never per office or per desk):
    1. Building-wide active-binding seat pairs `(department_id, desk_id, agent_id)` + person counts across visible departments (to compute exact distinct agents and seats per floor and building-wide).
    2. Open floor offices' owned desks (`kind = 'desk'`, ordered by `created_at, id`, capped at `OFFICE_DESK_LIMIT = 6` + exact total count for `extra_desks`).
    3. Shown desks' active-binding seats (distinct `(desk_id, agent_id)` from `workflow_bindings` + `workflow_binding_revisions` + `workflow_versions.agent_ids`, ordered by `agent.created_at, agent.id`, capped at `DESK_SEAT_LIMIT = 3` + exact total count for `extra_seats`, with agent name/handle/avatar matching workspace conventions).
    4. Open floor offices' leads, person members (ordered by `member.created_at, principal.id`, capped at `MEMBER_PREVIEW = 5`), and unit props (`knowledge_documents`, `company_mcp_connections`/`workflow_http_connections`/`company_model_connections`, `skills` — all confirmed to have `(company_id, unit_id)` indexes in shipped schema).
    5. Open work on viewer's inspectable desks only (`workflow_runs` filtered by `company_id = $1 AND state IN ('queued', 'running', 'waiting') AND channel_id = ANY($2)` using `workflow_runs_open_by_channel`), returning per-desk `ThreadActivity` counts, active `(desk_id, agent_id)` pairs, and inspectable parent `origin_desks` on the open floor.
  - Plain members and non-inspectable desks receive `work: None` and `active: None` (structure only).
  - Query-plan check added to `dump_run_list_query_shapes` and `scripts/tests/run-list-query-plan.py` (new `building` family / `--building-only` or beside `workspace`).
- **01C Contract (`src/application/department_workspace/request.rs`, `src/adapters/http/routes/department_workspace.rs`, `src/adapters/http/pages/department_workspace/`)**:
  - Add `DepartmentView::Building` (`"building"`) and `floor: Option<usize>` URL state.
  - Selecting a department on another floor opens that floor; `floor` is preserved in URLs and detail return links so direct load, refresh, and Back/Forward reproduce the same floor.
  - Render `<script type="application/json" id="dw-building-data">` carrying the building summary and open floor projection with IDs, names/counts/dates, and enumerated strings only (no HTML, no CSS colour strings, `<`/`>`/`&` escaped for safe inline JSON).

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| 01A.1 Order / rename stability | `building_layout` DFS by `(created_at, id)` (`src/application/department_workspace/building.rs`) | Renaming a department keeps identical floor/side/slot indices; adding a middle sibling shifts only subsequent offices up; adding a last sibling moves nothing before it | `building_layout_rename_moves_nothing`, `building_layout_last_sibling_preserves_prefix_and_middle_sibling_shifts_later_offices_up` (`logs/p01-b1-focused.txt`) | PASS |
| 01A.2–3 Lobby & 8/floor | `building_layout` root on floor 0, 9th office starts floor 2 | Root placed on floor 0 (`lobby`); 8 non-root offices fill floor 1; 9th starts floor 2; floor name joins top-level visible department names | `building_layout_ninth_office_starts_second_floor_with_top_level_names`, `building_layout_resolve_floor_follows_selection_and_clamps` (`logs/p01-b1-focused.txt`) | PASS |
| 01A.4 Archived stays | `building_layout` + `WorkspaceScope::building_visible` | Archiving a department keeps its exact floor/slot with `archived: true`; Map/Directory still exclude archived | `building_layout_archiving_moves_nothing`, `building_projection_caps_desks_seats_counts_agents_separately_and_keeps_archived_and_props`, `department_workspace_metrics_leave_out_an_archived_unit` (`logs/p01-b1-focused.txt`) | PASS |
| 01A.5 Hidden leaves no gap | `building_layout` + real DB `DepartmentWorkspace::building` on `support_lead` before joining Ops | Removing a hidden department shifts later offices into its slot with no empty gap (`Support` at slot 0) | `building_layout_hidden_department_leaves_no_gap`, `building_projection_authority_plain_member_manager_unreadable_desk_and_foreign_company` (`logs/p01-b1-focused.txt`) | PASS |
| 01A.6–7 Deterministic decoration | `office_decoration(department_id, slot)` | Same department id yields identical plant/artwork enums; 32 ids vary across >4 combinations | `building_layout_decoration_is_deterministic_for_ids` (`logs/p01-b1-focused.txt`) | PASS |
| 01B.1–5 Projection bounds & props | `DepartmentWorkspace::building` + `PostgresPersistence::building_*` | Caps desks at 6 (`extra_desks == 2`), seats at 3 (`extra_seats == 1`), people at `MEMBER_PREVIEW` (5, seeded 7); reports `lead` (`ops_lead`), zero emails in JSON, `knowledge`/`connections`/`skills` props; separate `agents` (4) vs `seats` (5) when 1 agent serves 2 desks; `building_structural_totals` bounded & chunked at `MAX_BUILDING_STRUCTURAL_DEPARTMENTS` (200) | `building_projection_caps_desks_seats_counts_agents_separately_and_keeps_archived_and_props` (`logs/p01-b1-r2-focused.txt`) | PASS |
| 01B.6 Authority on work & desks | `DepartmentWorkspace::building` across `member`, `ops_lead`, `support_lead`, foreign company | Plain member gets structure & `work: None`; `ops_lead` gets `ThreadActivity` counts + `active: Some(true)` AND `active: Some(false)` (idle agent) + `origin_desks` on readable managed desks, and `readable: false`/`work: None` on Tier 2 desk; `support_lead` as plain Ops member gets `readable: true`/`work: None`; foreign company & foreign department return `NotFound` at service and HTTP route layers | `building_projection_authority_plain_member_manager_unreadable_desk_and_foreign_company`, `department_workspace_building_route_floor_state_selection_and_json_contract` (`logs/p01-b1-r2-focused.txt`) | PASS |
| 01B Query plan on `workflow_runs` | `scripts/tests/run-list-query-plan.py --building-only` + `dump_run_list_query_shapes` | All 3 open-run statements (`building_open_run_counts`, `building_active_seats`, `building_errand_origins`) use `Index Scan` on `workflow_runs_open_by_channel` under both `auto` and `force_generic_plan` on 1,096,024-row seed, with `building_errand_origins` executing the `parent` index self-join for 24 loops / 8 distinct rows (14.9–16.2 ms) | `logs/p01-b1-r2-query-plan.txt` | PASS |
| 01C.1–3 URL state & JSON contract | `GET /ui/departments?view=building&floor=N` + `Location` + `encode_building_json` + archived inspector/tab nav | `view=building` and `floor` round-trip in `Location::url` & `detail`; selecting 9th dept on floor 2 while URL has `floor=1` opens floor 2; `floor` refused on `view=map` (400); archived selection renders 200 without `"outside this filter"` or 404 detail links, and Map/Directory tabs drop archived selection (200 OK); non-executable JSON escapes `<`/`>`/`&`, carries no HTML, colours, or user emails | `department_workspace_building_url_and_json_block_contract`, `department_workspace_building_route_floor_state_selection_and_json_contract` (`logs/p01-b1-r2-focused.txt`) | PASS |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `DepartmentView` enum (`request.rs`) | `routes/department_workspace.rs`, `pages/department_workspace/{mod.rs,tests.rs}`, `detail_url`, `default_limit`, `view_tabs`, `workspace` | Add `Building` arm exhaustively in every match; keep `Map` default and `Directory` unchanged | Unit + route tests |
| `WorkspaceRequest` / `WorkspaceQuery` | `routes/department_workspace.rs`, `pages/department_workspace/{mod.rs,tests.rs}` | Add `floor: Option<usize>`; refuse `floor` on non-building views; canonicalize in `Location::url` & `detail_url` | Unit + route tests |
| `WorkspaceScope` (`mod.rs`) | `listing`, `snapshot`, `detail`, `building` | Add `building_visible` (`ArchivedUnits::Include`) while keeping `visible()` active-only (`ArchivedUnits::Exclude`) so Map/Directory metrics and tests remain unchanged | Existing `department_workspace` DB tests |
| `DepartmentWorkspace::new` | `app_state.rs`, `department_workspace_tests.rs`, `routes/department_workspace_tests.rs` | Wire `Arc<dyn BuildingReads>` (implemented by `PostgresPersistence`) at all constructors | Compilation + DB/route tests |
| `dump_run_list_query_shapes` / `run-list-query-plan.py` | `reads_tests.rs`, `scripts/tests/run-list-query-plan.py` | Add building open-run query shapes without breaking existing `list`/`board`/`workspace` measurements | Query-plan script run |

## Check results

- Round `B3D-P01-B1-R1` (`6cf7467addd976866ac24d8e5dc9edd31248b6f8af58c16162fc2ace067a17d5`):
  - `cargo fmt --all -- --check`: PASS (`logs/p01-b1-focused.txt`)
  - `git diff --check`: PASS (`logs/p01-b1-focused.txt`)
  - `cargo test --locked --offline --lib building_layout`: PASS (7 passed, 0 failed) (`logs/p01-b1-focused.txt`)
  - `cargo test --locked --offline --lib department_workspace_building`: PASS (2 passed, 0 failed) (`logs/p01-b1-focused.txt`)
  - `cargo test --locked --offline --lib building_projection_`: PASS (2 passed, 0 failed) (`logs/p01-b1-focused.txt`)
  - `cargo test --locked --offline --lib department_workspace_metrics_leave_out_an_archived_unit`: PASS (1 passed, 0 failed) (`logs/p01-b1-focused.txt`)
  - `cargo test --locked --offline --test source_modules`: PASS (8 passed, 0 failed) (`logs/p01-b1-focused.txt`)
  - `python3 scripts/tests/run-list-query-plan.py ... --building-only`: PASS (`logs/p01-b1-query-plan.txt`)
  - `trail check`: PASS (no conflicts)
  - Evidence manifest: `logs/B3D-P01-B1-R1.evidence.json`
- Round `B3D-P01-B1-R2` (`44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`) — fixes `F1`–`F4` and `S1`–`S2`:
  - `cargo fmt --all -- --check` & `git diff --check`: PASS (`logs/p01-b1-r2-focused.txt`)
  - Focused tests (`building_layout` 7, `department_workspace_building` 2, `building_projection_` 2, `department_workspace_metrics_leave_out_an_archived_unit` 1, `pages::department_workspace::tests` 7, `source_modules` 8): PASS (27/27) (`logs/p01-b1-r2-focused.txt`)
  - `python3 scripts/tests/run-list-query-plan.py ... --building-only`: PASS (`logs/p01-b1-r2-query-plan.txt`)
  - Evidence manifest: `logs/B3D-P01-B1-R2.evidence.json`

## Next action

Accepted in phase `p01` (`44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`). Proceeding to Phase `p02` (`02-scene-and-navigation.md`).
