# Phase p05: Review fixes (`plan/building-3d/05-review-fixes.md`)

## Metadata

- **Plan / Phase ID**: `building-3d` / `p05`
- **Workflow**: `implement-opus-reviewed-2_4` (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`)
- **Status**: architecture gate `B3D-P05-G1` **passed** on r4. Batch B1 implemented and reviewed in `B3D-P05-B1-R1` (artifact `6bb990ad…`): changes required, three Low findings F1–F3 plus optional S1/S2. All five are corrected (B1-R1 corrections below), focused checks PASS, and the corrected artifact is frozen for recheck `B3D-P05-B1-R2` at digest `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882` (re-frozen after a `.trail/learnings` note was added; previously `203f7e3b…`, no code delta) (base `afdbc381`, exclusions below; evidence `logs/B3D-P05-B1-R2.evidence.json`). B passed `B3D-P05-B1-R2` at `07b03e44…`. Final gate run (see Final gate under Check results): all affected checks PASS; unrelated failures recorded. A concurrent writer's out-of-scope edits moved the digest to `78598571…`; B passed the delta recheck `B3D-P05-B1-R3` at `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`; root recomputed the digest (match), coordination rev 7 unchanged → **accepted in phase** (2026-12-06), COORDINATION rev 8. Not committed; not integrated beyond this worktree.
- **Record root**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/phases/p05/docs`
- **Authoritative coordination**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md`, writer = this root (handoff recorded in rev 6). Last checked rev `7` (2026-12-05, before the B1 review; sha256 `eecf5b13…`, pinned `logs/B3D-P05-B1-R1.coordination.md`). Applicable plan-wide instructions: `B3D-G02/r1` (acknowledged: 05D.3 returns `.claude/skills/new-test-server/` to untracked), `B3D-G03/r1` (acknowledged: `live_updates.rs` and `DepartmentWorkspace` change only under gate `B3D-P05-G1`), `B3D-G04/r1` (this phase's authorization). `B3D-G01/r1` covers p01–p04 only (not applicable). No cross-phase notices target p05.
- **Root / Author (A)**: root session `607e9a`, Claude Code, Opus 5.5 / xhigh (set by the user's `/model` in this session; root acts as A)
- **Reviewer (B)**: first `abf9c3cd5a27d4be4` (Fable / medium), failed on the Fable rate limit before reviewing (see Decisions log). Replacement: `a68dcb0c8ce5ba7e5`, Opus 5.5 / xhigh (Agent tool `model: "opus"`, `effort: "xhigh"`, `general-purpose`, fresh context), user-authorized, spawned 2026-12-05 for `B3D-P05-G1` against coordination rev 7
- **Worktree / Branch**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Phase starting commit**: `afdbc381658ca21548440fafa55c839aef8a59a0` (HEAD; nothing committed since)
- **Phase starting artifact**: digest `c699a50bd6c80ccdb96b83cb289c1bb8f2eeceb846be84943782756303d70263` (exclusions below). It contains the accepted uncommitted p01–p04 artifact (`78a164c3…`), plus the plan document `05-review-fixes.md`, its README row and `NO_BACKWARD_COMPATIBILITY_NOTES` entry, and the trail learning `.trail/learnings/2026-12-05-a-coalescing-sse-stream-must-diff-mac02.md` (written by this root during the review that produced the plan).
- **Review base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`; review the working-tree delta against the starting artifact (p01–p04 work is preserved, not under review except where p05 changes it).
- **Preserved pre-existing changes**: everything in the starting artifact. `.claude/skills/new-test-server/SKILL.md` is staged on entry; 05D.3 unstages it, leaving the file on disk.
- **Snapshot exclusions (exact)**: `plan/building-3d/COORDINATION.md plan/building-3d/phases/p01/docs plan/building-3d/phases/p02/docs plan/building-3d/phases/p03/docs plan/building-3d/phases/p04/docs plan/building-3d/phases/p05/docs`
- **Resources**: Postgres from `.env` `DATABASE_URL` (tests redirect to its `_test` sibling `open_bots_plan08_ph1_test`), single phase, no concurrent phases; Playwright Chromium; browser fixtures exported to `/Users/mac02/.claude/jobs/3c1cfd17/tmp/departments-browser`; default `target/`.
- **Original requirements**: `plan/building-3d/05-review-fixes.md` (F1–F9, 05A–05D), with `plan/building-3d/README.md`, `03-live-updates-and-movement.md`, `04-integration-and-verification.md` for context.
- **Applicable instructions**: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/application/AGENTS.md` and `src/adapters/persistence/AGENTS.md` where present.

## Batches

One review batch, `B1` = 05A + 05C + 05B + 05D (records only; the final gate runs after acceptance of the code). They share the stream contract and its reads, so they are reviewed together. Order of implementation: 05A → 05C → 05B → 05D.

## Architecture gate `B3D-P05-G1` — decision revision r4 (2026-12-05)

Gated because D1 changes a concurrency protocol (stream read/emit), D2 changes state ownership across server and browser, and D3 changes a port contract and its SQL. Everything else in the plan (05C.4–6, 05D) is routine and reviewed in the batch review.

r1–r3 are preserved at `logs/B3D-P05-G1-r1.decisions.md`, `-r2` and `-r3`. r4 (answers round `B3D-P05-G1-R3`) states the selection and list/lift re-sync once for every live same-floor page branch (R3-F1). It adds a selection assertion to B-j, and moves K-2 into the departments browser step, after the fixture export, failing when the fixture is missing (R3-F2). R3-S1 is declined; see the Decisions log. r3 changed only D2.2 (memoized reconnect and refresh), D2.4 (the no-loop argument), D2.5 (one refresh when the stream closes; adopts R2-S1), and the browser's `applyDeskEvent` writing the floor counts (D1.1). It also adds mapping rows B-a/B-i assertions, B-j, B-k, K-1 and K-2, and updates the Contract impact table (answers R2-F1). r2 answered round `B3D-P05-G1-R1`:

| Finding | Answered by |
| --- | --- |
| F1 | D1.3, D1.4 |
| F2 | D1.2, D2.2 (one structure key) |
| F3 | D2.5 |
| F4 | D2.4 |
| F5 | the structure key includes the floor index |
| F6 | mapping rows B-a…B-h |
| F7 | D3.2 and mapping row C-2 |
| S1 | D1.1 mirror; adopted |
| S2 | D3 named result types; adopted |

### D1 Stream protocol

- **D1.1 Mirror.** The stream keeps `mirror: BuildingProjection`, the exact document the browser holds. A `floor` event replaces it. A `desk` event patches it exactly as `applyDeskEvent` does in the browser:
  - the desk's `work`;
  - each of its drawn seats' `active` (`Some(agent ∈ active_agents)` when `work` is `Some`, else `None`);
  - the open floor's `building.floors[open].open_work` / `working_agents`;
  - `floor.open_work` / `working_agents`.

  The browser's `applyDeskEvent` writes the same fields, including `floor.open_work` / `working_agents`, which it does not today. The mirror changes only when the matching event is emitted. The stream also keeps `access: FloorAccessKey`, recorded at every read: the resolved floor index; the floor's `(department id, archived)` list in layout order; the set of inspectable desks owned by the floor's departments; and the readable subset of the mirror's drawn desks.
- **D1.2 One structure key**, used identically on the server and in the browser (D2.2). It is the `BuildingProjection` with work reduced to presence:
  - each `desk.work` → `Some(DeskWork::default())` or `None`;
  - each `seat.active` → `Some(false)` or `None`;
  - each `open_work` / `working_agents` (floor projection, every floor summary, building totals) → `Some(0)` or `None`.

  Everything else is structure: floor index, kind and name; every office field (people, lead, props, decoration, archived, inspects, extra desks); desks (name, slug, readable, slot, extra seats); seats; and the building's floor list and structural counts. A full read compares the new projection against the mirror:
  - the structure key differs → `floor`;
  - more than `FLOOR_RESYNC_AFTER` (20) drawn desks differ in work or active seats → `floor`;
  - patching the mirror with the differing desks and the open floor's counts still leaves it unequal to the new projection (other floors' counts, building totals) → `floor`;
  - otherwise one `desk` event per differing desk.

  Wakes carry no desk set; `Coalescer` and `record_wake`'s set are removed.
- **D1.3 Scheduler.** `RefreshScheduler` moves to `live_updates.rs` with `RefreshTiming {debounce, spacing, recheck}`. `next()` returns `Option<Pass { resync: bool, recheck: bool }>`:
  - `resync`: a `Wake::Lagged` (broadcast lag or `Resync`) arrived since the last pass;
  - `recheck`: the recheck tick fired since the last pass.

  A pass starts at the later of `debounce` after the first wake of a batch and `spacing` after `finished()`. The two timings:
  - **Run counts:** `(0, 5 s, 60 s)`, constructed pending, as today. Run counts ignore the pass contents. Its behaviour and the timing assertions in `ui_run_counts_tests.rs` are unchanged; only the constructor and the `Option` return at call sites change.
  - **Building:** `(250 ms, 250 ms, 30 s)`, constructed after the handler's initial read: not pending, `eligible = now + spacing`, first recheck at `now + 30 s`. The recheck interval is injected through `StreamContext` for tests.
- **D1.4 Reads and what each sends.**

  | Pass | Read | Sends |
  | --- | --- | --- |
  | First frame | full `building()` | `floor` (mirror := it) |
  | `resync` | full | `floor`, unconditionally (03A.4; the three existing tests: Resync, broadcast lag, non-inspector Resync) |
  | `recheck` (no `resync`) | full | by D1.2 |
  | wake only | **work read** (below) | `desk` events, or escalates |

  The **work read** is `scope()`, then `DepartmentWorkspace::building_floor_work(scope, floor, drawn_desks)`.
  - It computes the pure layout of `scope.building_visible()` and resolves the floor with the same clamp as `building()`.
  - It reads per-desk open work (the existing three open-run statements) for every inspectable desk owned by the floor's departments, drawn or not.
  - It returns the `FloorAccessKey`, per-desk `DeskWork`, the active `(desk, agent)` pairs and the floor counts (`Some` only when the viewer inspects a desk on the floor). The floor counts come from the same function the full read uses for the open floor.
  - No structural or building-wide statement runs.

  After a work read:
  - access key ≠ stored key → full read with the same scope, compared by D1.2. This covers access granted or revoked, the department set or archive state changing, and the floor index clamping differently.
  - otherwise compare drawn desks with the mirror. More than 20 differ → full read, sending `floor`. 1–20 differ → `desk` events, each carrying the new floor counts; patch the mirror. None differ → nothing; changed floor counts alone wait for the recheck's full read (≤ 30 s).
- **D1.5 Wake filter** stays `building_floor_wake_ups` over the mirror's drawn inspectable desks (`work.is_some()`), updated after every pass. Undrawn desks, other floors and structure changes (people, lead, props, new desks and seats, 03A.7) reach the browser through the 30 s recheck.
- **D1.6 Access from the scope.** The handler's first check and every pass use `scope()` (which refuses someone who is nothing to the company) and `scope.access().membership.is_team()`.
  - Initial: not found or not team → 404 (the existing refusal test).
  - Later: not found or not team → end the stream.
  - Other errors → warn and end the stream.

  `has_team_company_access` and its `list_accessible_companies` call are removed.
- **D1.7 Metric** `building_stream_refresh_duration_seconds`, labels `outcome ∈ {unchanged, desk, floor, error}` and `read ∈ {work, full}`, recorded through `AppState.monitoring`.
- **Failure modes:**
  - a change observed in another desk's read (F1 of the review) is sent by D1.2/D1.4;
  - continuous wakes are rate-bounded by `spacing`;
  - revocation without a run event is caught by the recheck, and with a run event by the access key;
  - lag or `Resync` always sends `floor`;
  - read errors end the stream, and the browser reconnects (D2.5);
  - if the building shrinks, the access key changes, a full read runs and a `floor` event carries the new index.

### D2 Browser ownership

- **D2.1 Live.** The stream is live from its first `floor` frame after a (re)connect until its next `error`. `desk` events are applied whether live or not.
- **D2.2 One adopt path.** `adoptDocument(next, source)` handles both page updates (`source = page`) and `floor` events (`source = stream`). `structureKey(doc)` is D1.2's reduction, computed in JS over the server's JSON in serde field order and compared with `JSON.stringify`.

  The view keeps `pageKey` (the key of the page's embedded document, `readData(host)`, refreshed after every morph) and two memos: `refreshedFor` (the last stream key it asked a region refresh for) and `reconnectedFor` (the last page key it reconnected for).

  **Stream `floor` event** (sets live):
  - key differs from `state.doc` → adopt and `rebuildScene()`.
  - key equal → adopt and apply each desk in place through the `desk` event path (errands on `open_total` rises), plus storey and lift counts. No actor reset.
  - then, in either case, if the key differs from `pageKey` and from `refreshedFor` → request one region refresh (D2.4) and set `refreshedFor`. This includes a floor-index change (F5).

  **Page update:**
  - not live, or a different floor → adopt (rebuild if the key or floor differs, else in place).
  - live and same floor → keep `state.doc`, apply the page's selection (`data-dw-selected`, with the usual desk/agent reset when the department changes), and re-sync the list and lift DOM from `state.doc` (the morph replaced them). This holds for all three branches below; they differ only in the stream action:
    - key equal to `state.doc`'s → no stream action;
    - key differs and ≠ `reconnectedFor` → set `reconnectedFor` and reconnect the stream, so a fresh first frame decides;
    - key differs and = `reconnectedFor` → no stream action; the stream already answered for this page document.

  The state attribute gains `scene_builds` and `live`.
- **D2.3 No poll on Building.** `schedule()` sets no 30 s timer while the region holds `[data-dw-building]`. Map and Directory are unchanged. Returning to the tab still remounts and refreshes once.
- **D2.4 Structural refresh, queued.** The view dispatches `dw:building-structure` on the host. `workspace.js` answers with `refresh('refresh')` of the then-current URL:
  - if a region request is in flight (`dw.busy`) or a search is pending, it sets `dw.structureRefresh` and refreshes once, from `htmx:afterRequest`, after that request completes, so a user's navigation is never aborted (F4);
  - several dispatches before the refresh collapse into one.

  It cannot loop, by construction rather than by timing: each distinct stream key triggers at most one region refresh (`refreshedFor`), and each distinct page key at most one reconnect (`reconnectedFor`). With a page that disagrees for good (stream S2, page S1), the sequence is: frame S2 → refresh → page S1 → reconnect → frame S2 → nothing. Further actions need a new key, which needs a new database change. The memos are only sound if work never changes a key. K-1 and K-2 test that, and that the Rust and JS reductions are byte-identical.
- **D2.5 Recovery.** On `error` with `readyState === CLOSED` (a non-200 or a wrong content type on reconnect), the view schedules a reconnect with bounded backoff: 1 s, doubling to 30 s, reset by the first frame. `connectStream(url)` replaces a `CLOSED` source even for the same URL, so a page update or Refresh also reconnects at once. The shell's `htmx:sseError` / `htmx:sseOpen` notices keep their meaning. On the first `CLOSED` after the stream was live (once per outage, reset by the next first frame), the view also requests one region refresh through D2.4. The workspace's existing 401/404 handling then shows lost access, which the stream cannot see (adopts R2-S1).

### D3 Counts in SQL and the read port

Named result types are used throughout (`src/AGENTS.md`, "Name your tuples").

- **D3.1 Structural counts.** `building_structural_totals(company, placements: &[DepartmentPlacement { department, floor }]) -> BuildingStructuralCounts { floors: Vec<FloorStructuralCount { floor, agents, seats, people }>, building: StructuralCount { agents, seats, people } }`.
  - Two statements over `unnest($2::uuid[], $3::bigint[])`, each with `GROUP BY GROUPING SETS ((floor), ())`. Seats are distinct `(desk, agent)` pairs from the shared active-seat source; people are distinct person principals.
  - No chunking. The input is the viewer's visible departments, the same bound as the `visible_departments` read that produces them.
  - `BuildingSeatPair`, `BuildingPersonMembership` and `MAX_BUILDING_STRUCTURAL_DEPARTMENTS` are removed.
- **D3.2 Per-floor open work.** `building_open_work_by_floor(company, placements: &[DeskPlacement { desk, floor }]) -> OpenWorkCounts { floors: Vec<FloorOpenWork { floor, open_runs, working_agents }>, building: OpenWorkTotals { open_runs, working_agents } }`, over the viewer's inspectable desks.
  - One statement with two independent aggregates over the open runs `('queued','running','waiting')` of those desks. They are full-joined on the grouping row and served by `workflow_runs_open_by_channel`:
    - `open_runs` counts runs, never multiplied by agents and never dropping a version with empty `agent_ids`;
    - `working_agents` counts distinct agents of the distinct `(floor, version)` pairs.
  - Added to `dump_run_list_query_shapes` / `run-list-query-plan.py`.
  - Which floors the viewer inspects is computed in Rust from the placements, so a floor with inspectable desks and no runs reports `Some(0)`.
  - Per-desk open work (the existing three statements) is read only for the open floor's inspectable desks, in both reads.
- **D3.3 One active-seat source.** One SQL fragment (active binding, current revision, the version's agents, each agent joined with its `principals` row of kind `agent`) feeds both the drawn-seat read and the seat count.
- **D3.4 Bounds.** `OFFICES_PER_FLOOR` is defined in `ports/building.rs` and re-exported by the layout; the floor-read guard uses it. Guard violations are `AppError::Internal`.
- **Consistency.** Both paths count the same open runs and the same distinct version agents, so for one database state the work read's floor counts equal the full read's open-floor summary. Mapping row C-2 tests this with a two-agent version, an empty-agent version and an undrawn desk.

## Acceptance mapping (actual tests, 2026-12-05)

| ID | Criterion | Production path and case | Decisive assertion | Check | Status |
| --- | --- | --- | --- | --- | --- |
| A-1 | F1 / 05A.1 | stream; B changes, A wakes, body drained, B wakes | `desk` event for B arrives (fails on the starting artifact) | `building_events_tests` new | PASS `building_events::tests::building_stream_sends_a_change_seen_in_another_desks_read` (old-code failure not re-run; see 05A results) |
| A-2 | 05A competing writers | two tasks commit runs on two desks concurrently with wakes | mirror built from received events == fresh `building()` for those desks | `building_events_tests` new | PASS `building_stream_with_competing_writers_converges_on_a_fresh_read` (two concurrent writers × 4 rounds; test-side `apply_frame`, independent of the mirror) |
| A-3 | D1.4 resync | Resync; broadcast lag; non-inspector Resync | each sends `floor` | existing `building_stream_resync_and_broadcast_lag_send_floor_event`, `..._non_inspector_gets_no_work_and_revocation_...` | PASS existing `building_stream_resync_and_broadcast_lag_send_floor_event`, `building_stream_non_inspector_gets_no_work_and_revocation_sends_floor_then_suppresses_desks` |
| A-4 | F3 / 05A.2; 04 Limits (B1-R1-F3) | scheduler on the production `BUILDING_REFRESH` | `BUILDING_REFRESH` == {250 ms, 250 ms, 30 s}; burst pass exactly 250 ms after its first wake; recheck pass exactly 30.25 s after construction; reads exactly `spacing` apart under continuous wakes; `resync`/`recheck` flags; run-counts tests unchanged | unit tests in `live_updates.rs`; `ui_run_counts_tests` | PASS `live_updates::tests::{the_building_stream_timing_is_the_one_its_limits_list, the_debounce_holds_a_burst_in_one_pass_and_records_lag_and_recheck, continuous_wakes_never_start_reads_closer_than_spacing, the_scheduler_ends_with_its_wakes}` (the spacing test uses `{spacing: 1 s, ..BUILDING_REFRESH}`: a wake during a read is seen only when the read ends, so equal debounce and spacing cannot be told apart); `FAST_RECHECK` = `{recheck: 400 ms, ..BUILDING_REFRESH}`; `ui_run_counts_tests` 3 timing tests unchanged apart from constructor/`Option` |
| A-5 | F3 / 05A.3 | desk wake → work read | recording `BuildingReads` fake: no structural/building-wide call | unit test | PASS `building_stream_wake_reads_only_the_floors_work_and_records_the_refresh` (DB-backed recording decorator `RecordingBuildingReads` over Postgres, not a pure fake: calls == [`building_open_work`, `building_open_work_by_floor`]) |
| A-6 | F6 / 05A.5 | recheck, no wakes: run on undrawn 7th desk; run on floor 2 | `floor` event with changed counts | DB stream test, injected recheck | PASS `building_stream_recheck_sends_counts_of_undrawn_desks_and_other_floors` (`FAST_RECHECK` 400 ms) |
| A-7 | 05A.5 revocation | recheck, no wake, lead role removed | `floor` without that desk's work; no later `desk` | DB stream test, injected recheck | PASS `building_stream_recheck_revokes_work_without_any_wake` |
| A-8 | F2-review / D1.2 | recheck, no wake: member added / lead changed | `floor` event whose office carries the change | DB stream test, injected recheck | PASS `building_stream_recheck_sends_people_and_lead_changes` |
| A-9 | 05A.4 | non-member / non-team | 404 initially; stream ends later | existing refusal test; existing membership-removal close | PASS existing `building_stream_refuses_non_member_on_valid_company_with_not_found`; membership removal close in the non-inspector test |
| A-10 | 05A.6 | metric | histogram sample with outcome label | stream test with `InMemoryMonitor` | PASS same test as A-5: histogram `building_stream_refresh_duration_seconds{outcome=desk,read=work}` count 1 |
| B-a | F2 / 05B.1 | page update with older work while live | desk/seat keep event state; `scene_builds` unchanged; no new SSE connection; no further region request | browser | PASS `building_view_live_stream_keeps_its_work_against_an_older_page` (state + list badge, active seat, lift DOM) |
| B-b | F6(b) | page update before first frame; then first frame | page adopted; then frame's desk state wins | browser | PASS `building_view_adopts_a_page_before_the_first_frame_then_the_frame_wins` |
| B-c | F6(a) | after injected stream error, Refresh | page's desk state adopted | browser | PASS `building_view_adopts_the_page_after_a_stream_error` |
| B-d | F6 | page update for another floor while live | adopted; scene rebuilt; stream URL switches | browser (lift) | PASS `building_view_adopts_another_floor_while_live_and_moves_the_stream` |
| B-e | 05B.3 | Building, 35 s page clock | no 30 s timer, no region request; Map still polls | browser | PASS `building_view_has_no_poll_and_the_map_still_polls` (`clock.fastForward`) |
| B-f | 05B.4 / F5 / F6(c) | stream `floor` with changed structure (added desk / person; changed floor index) | `scene_builds` +1; exactly one region request over ≥ 35 s page clock | browser | PASS `building_view_structure_change_rebuilds_and_refreshes_the_region_once` (person, desk, floor index) |
| B-g | F4 | navigation held; structural `floor` pushed; navigation released | navigation's selection applied; one queued refresh after it | browser | PASS `building_view_structure_refresh_waits_for_a_navigation` |
| B-h | F3 / D2.5 | SSE answers 503 longer than the reconnect delay, then recovers | view reconnects without floor change; next `floor` frame applied; `live` true | browser | PASS `building_view_reconnects_a_closed_stream_with_backoff` (also: shell notice stays paused across refused same-URL retries). B1-R1-F1: server-side request times show the view's own retries ≥ 950 ms then ≥ 1950 ms apart after the outage refresh's immediate reconnect, and a second outage's first view retry in [950, 3000) ms (reset; unreset would be 4 s). No-doubling, no-reset and immediate-retry mutations each fail it (`logs/p05-r2-backoff-mutations.txt`). The 30 s cap: `stream_reconnect_backoff_doubles_from_one_second_to_a_thirty_second_cap` (node unit test) |
| B-i | D2.2 in-place | `floor` event, same key, every work field changed (all `DeskWork` counts, `seat.active`, floor, every floor summary and building `open_work`/`working_agents`) | `scene_builds` unchanged; desk state updated; figures persist; no new SSE connection; no region request | browser | PASS `building_view_work_only_floor_event_applies_in_place` |
| B-j | R2-F1 / D2.2 reconnect | live; stream frame S2 differs from page S1. (1) Older page: after the auto refresh, page S1 → reconnect; the new connection sends S2 again. (2) Newer page: same, but the new connection sends S1. | (1) exactly one region request and one reconnect over ≥ 35 s; state S2; (2) exactly one region request and one reconnect; S1 adopted with `scene_builds` +1; in both, the selection carried by the page update (an office selected while the structures disagree) is applied (`selection.department_id`) | browser | PASS `building_view_disagreeing_page_and_stream_settle_once_when_the_stream_is_newer` and `…_when_the_page_is_newer` (DOM re-sync asserted in the stream-newer case) |
| B-k | R2-S1 / D2.5 | live stream closes with a non-200 (fixture 503); region refresh answered 404 | exactly one region request per outage; the workspace shows its revocation/unavailable state | browser | PASS `building_view_closed_stream_refreshes_once_and_shows_lost_access` |
| K-1 | R2-F1 / D1.2 | Rust `structure_key` | projections differing only in work fields → equal keys; any structural field (person, lead, prop, desk, seat, floor index, floor name) → different keys | unit test | PASS `building_tests::structure_key_ignores_work_and_keeps_structure` |
| K-2 | R2-F1 / D1.2 parity | exported fixture `building-structure-key.json` `{projection, key}`, written by `department_workspace_export_browser_fixtures` | JS `structureKey(projection)` serializes byte-identically to the Rust key; a missing fixture fails (no skip) | a node-level test inside `scripts/tests/departments-browser.mjs`, which CI (`ci.yml` Departments workspace browser protocol) and `scripts/check.sh` run after the export | PASS `building_structure_key_matches_the_server_byte_for_byte` (fixture is an array of `{name, projection, key}`: restricted lead, owner, and since B1-R1-S2 the K-1 document "every work value"; the test asserts one document carries non-zero work, origin desks and an active seat) |
| C-1 | F4 / 05C.1 | counts per floor and building | 1 agent on 2 desks = 1 agent / 2 seats; people distinct | `department_workspace_building_tests` | PASS extended `building_projection_caps_desks_seats_counts_agents_separately_and_keeps_archived_and_props` (a second membership adds no person; floor row == projection) |
| C-2 | F7 / 05C.2 | `building_floor_work` vs `building` open-floor summary; versions with 2 agents and 0 agents; run on undrawn desk | counts equal; open runs not multiplied or dropped | DB test + `run-list-query-plan.py` | PASS `building_floor_work_matches_the_full_read_and_counts_only_drawable_agents` + `logs/p05-query-plan.txt` |
| C-3 | 05C.3 | agent without principal | neither drawn nor counted | DB test | PASS same test as C-2 (orphan agent neither drawn nor counted) |
| C-4 | F5 / 05C.4 | `DeskWork` JSON | no `failed` field/badge/mark | page + unit tests, grep | PASS `department_workspace_building_list_fallback_renders_readable_unreadable_and_extra_desks` (no `failed` badge/field); `failed` removed from scene-kit, view, CSS, test payloads |
| C-5 | F7 / 05C.5 | archived inspector via shared snapshot | rendered inspector unchanged | existing archived inspector tests | PASS `department_workspace_building_route_floor_state_selection_and_json_contract` (archived inspector) |
| C-6 | F8 / 05C.6 | fingerprint / constant / Internal / set | inventory + fingerprint tests; guard returns Internal | unit tests | PASS `routes::assets`/`routes::building_assets` tests; `building_floor_read_past_one_floor_of_offices_is_an_internal_error`; `is_inspectable_desk` is a map lookup |
| D-1 | F9 / 05D.3 | git index | `new-test-server` untracked, file on disk | `git status` log | PASS `logs/p05-d1-git-index.txt` (`?? .claude/skills/new-test-server/`, `SKILL.md` on disk) |
| D-2 | 05D.1–2 | docs/plan amendments | docs check PASS; 04 Limits rows name tests that reference the production constants; the removed coalesced-window row is retired (B1-R1-F3, S1) | `scripts/check-integration-docs.py` | PASS `logs/p05-docs-check.txt` (R1), `logs/p05-r2-docs-check.txt` (R2) |

## Contract impact (planned; actual dispositions updated 2026-12-05)

| Changed contract | Producers / consumers / equivalents | Disposition | Focused checks |
| --- | --- | --- | --- |
| SSE `desk`/`floor` emission rule | `building_events.rs`; `building-view.js` `applyDeskEvent`/`adoptDocument` (replaces `applyFloorEvent`, also in the returned API); browser tests; `docs/departments.md` | payload shapes unchanged except `DeskWork.failed`. Emission follows the D1.1 mirror and D1.2/D1.4 (resync always `floor`; recheck/access → compare; wake → desk events) | A-1…A-8, browser |
| Stream mirror (`current` → `mirror: BuildingProjection`) and `FloorAccessKey` | `building_events.rs`; browser `applyDeskEvent` (must write the same fields, incl. `floor.open_work`/`working_agents`) | new; patch rules identical on both sides | A-1, A-2, B-i |
| Structure key in two languages | Rust `structure_key` (application layer, used by the stream); JS `structureKey` (`building-view.js`, used by `adoptDocument`) | one reduction; parity via the exported fixture | K-1, K-2 |
| `dw:building-structure` DOM event | dispatched by `building-view.js`; handled by `workspace.js` (queued `refresh('refresh')`) | new | B-f, B-g, B-j, B-k |
| State attribute `live`, `scene_builds` | `building-view.js` `writeStateAttribute`; browser tests | new fields | B-a…B-k |
| Stream recovery (D2.5) | `building-view.js` `connectStream`/`onerror`/`scheduleReconnect`, exports `RECONNECT_MIN_MS`/`nextReconnectDelay` (unit test); shell notices (`htmx:sseError`/`htmx:sseOpen`) | backoff reconnect, doubled only when the view's own timer fires (a page update that reconnects first leaves the delay); `CLOSED` replaced for the same URL; one refresh per outage; a same-URL reconnect after an error keeps the paused notice until the new source opens (no `htmx:sseOpen` from `closeStream`) | B-h, B-k, backoff unit test, existing live SSE recovery test |
| `RefreshScheduler` | `ui_run_counts.rs` (+ tests), `building_events.rs` (`BUILDING_REFRESH`, `pub(super)` for the scheduler tests) | moved to `live_updates.rs`, parameterized; run counts timing unchanged | run-counts tests, scheduler tests |
| `BuildingReads` port | `persistence/building.rs`; `DepartmentWorkspace::building`, new `building_floor_work`; test fakes | structural totals → per-floor counts; new per-floor open work; constants consolidated; the three `GROUPING SETS` statements decode into named `FromRow` rows (B1-R1-F2) | `building_tests`, `department_workspace_building_tests` |
| `DeskWork` JSON (`failed` removed) | `pages/.../building.rs` badge, `building-view.js` `formatWorkBadge`/state attribute, `scene-kit.js` failed mark, browser tests, Rust tests/fixtures | removed everywhere | page tests, browser tests, `rg failed assets/building src/adapters/http/pages/department_workspace` |
| `snapshot` / `building_snapshot`, `members` / `desks` | `routes/department_workspace.rs` `workspace_page`; detail tabs | one shared body `snapshot_of`; public `members`/`desks` validate visibility and delegate to private `member_page`/`desk_page`; outputs unchanged | existing inspector/archived tests (C-5) |
| `WorkspaceScope` inspectable lookup | `inspects`, `inspectable_department`, `is_inspectable_desk` | `inspectable` is now a `HashMap<Uuid, DepartmentId>` (no Vec); `inspectable_desks` order is unspecified (its only uses are SQL `ANY` filters); `inspectable_all` returns the map | department workspace tests, building tests |
| `workspace.js` poll schedule | browser tests counting 30 s timers | none on Building | browser tests |
| asset `fingerprint` | `assets.rs`, `building_assets.rs` | one function over byte slices | asset tests |
| SSE test helper | `ui_stream_tests.rs` `Frames` | added `next_within(quiet)`; existing methods unchanged | stream tests |

## Focused checks per batch

- 05A: `cargo test --lib building_events`, `live_updates`, `ui_run_counts` (DB env from `.env`), `cargo fmt --check`.
- 05C: `cargo test --lib department_workspace`, `building`, `assets`; `cargo test --lib dump_run_list_query_shapes -- --ignored` then `python3 scripts/tests/run-list-query-plan.py <test DB>`.
- 05B: export fixtures (`DEPARTMENT_BROWSER_FIXTURES=… cargo test --lib department_workspace_export_browser_fixtures -- --ignored`), `npm run test:departments`, `node --test scripts/tests/building-pathfinding.test.mjs`, `npm run check:css` if classes change.
- Test inventory: `logs/p05-tests-before.txt` (5766 lib tests); compare after.

## Final gate (after acceptance of B1)

The plan's 05D final gate:

1. `cargo fmt --check`; `SQLX_OFFLINE=true cargo check --all-targets`; clippy `-D warnings`.
2. Fresh-DB migrations (none added).
3. The DB-backed suite and `scripts/stack-budget.sh`.
4. `npm run check:css`, `npm run test:departments`, `npm run test:run-counts`, and the pathfinding test.
5. The query-plan check, `scripts/check-integration-docs.py`, and the content-policy tests.
6. `scripts/check.sh` where it covers these. Unrelated external-service gates are reported separately.

## Check results

Environment: macOS (Darwin 27.2.0), local Postgres `open_bots_plan08_ph1` from `.env` (migrated), `SQLX_OFFLINE=true`.

### 05C (author, 2026-12-05)

- `SQLX_OFFLINE=true cargo check --lib --tests`: PASS (no warnings).
- `cargo test --lib -- building_tests`: 10 passed (incl. new `building_floor_work_matches_the_full_read_and_counts_only_drawable_agents`, C-2/C-3; extended `building_projection_caps_…` C-1 people-distinct and floor-row parity).
- `cargo test --lib -- building_floor_read_past_one_floor_of_offices_is_an_internal_error`: PASS (C-6 guard).
- `cargo test --lib -- department_workspace_building_list_fallback routes::assets routes::building_assets archived`: 45 passed (C-4 no `failed` badge/field; C-5 archived; C-6 fingerprint/inventory).
- `cargo test --lib -- department_workspace_building_route_floor_state_selection_and_json_contract`: PASS (C-5 archived inspector route).
- `python3 scripts/tests/run-list-query-plan.py $DATABASE_URL --building-only` (dumps shapes itself): exit 0, no `ERROR`; `building_open_work_by_floor` uses `workflow_runs_company_id_channel_id_state_idx` (the temp copy of `workflow_runs_open_by_channel`, 56,337 open-run entries) in `auto` and `force_generic_plan`, 16–20 ms on the 1,096,043-row seed vs 14–16 ms for `building_open_run_counts`. Log: `logs/p05-query-plan.txt`.

### 05A (author, 2026-12-05)

- `cargo test --lib -- building_events live_updates ui_run_counts`: 26 passed (log `logs/p05-05a-focused.txt`). New: `building_stream_sends_a_change_seen_in_another_desks_read` (A-1), `building_stream_with_competing_writers_converges_on_a_fresh_read` (A-2), `building_stream_wake_reads_only_the_floors_work_and_records_the_refresh` (A-5, A-10), `building_stream_recheck_sends_counts_of_undrawn_desks_and_other_floors` (A-6), `building_stream_recheck_revokes_work_without_any_wake` (A-7), `building_stream_recheck_sends_people_and_lead_changes` (A-8); scheduler `the_debounce_holds_a_burst_in_one_pass_and_records_lag_and_recheck`, `continuous_wakes_never_start_reads_closer_than_spacing`, `the_scheduler_ends_with_its_wakes` (A-4). Existing stream tests (A-3, A-9) and the three run-count timing tests pass with only the constructor/`Option` call-site change. Removed: `coalescer_collapses_burst_and_upgrades_over_limit_or_lag_to_floor` (the `Coalescer` is gone; its burst behaviour is covered by `building_stream_wakes_for_open_floor_desk_…` and the debounce test).
- `cargo test --lib -- building_events` repeated 3×: 11/11 each time (timing-based tests stable).
- A-1 on the starting artifact: not re-run against the old stream (the test uses the new `open_stream` entry point); the bug on the starting artifact was reproduced during the review that produced this plan (temporary repro test, removed). Unproved by this suite: that A-1 fails on the old code.
- `cargo test --lib -- structure_key_ignores_work_and_keeps_structure`: PASS (K-1).

### 05B (author, 2026-12-05)

- Fixtures: `DEPARTMENT_BROWSER_FIXTURES=$CLAUDE_JOB_DIR/tmp/departments-browser cargo test --lib department_workspace_export_browser_fixtures -- --ignored`: 2 passed; writes `building-structure-key.json` (restricted lead and owner documents).
- `node --test scripts/tests/departments-browser.mjs`: 32 passed (19 existing unchanged apart from dropping `failed: 0` from injected payloads; 13 new: K-2 `building_structure_key_matches_the_server_byte_for_byte`; B-a `building_view_live_stream_keeps_its_work_against_an_older_page`; B-b `building_view_adopts_a_page_before_the_first_frame_then_the_frame_wins`; B-c `building_view_adopts_the_page_after_a_stream_error`; B-d `building_view_adopts_another_floor_while_live_and_moves_the_stream`; B-e `building_view_has_no_poll_and_the_map_still_polls`; B-f `building_view_structure_change_rebuilds_and_refreshes_the_region_once`; B-g `building_view_structure_refresh_waits_for_a_navigation`; B-h `building_view_reconnects_a_closed_stream_with_backoff`; B-i `building_view_work_only_floor_event_applies_in_place`; B-j `building_view_disagreeing_page_and_stream_settle_once_when_the_{stream,page}_is_newer`; B-k `building_view_closed_stream_refreshes_once_and_shows_lost_access`). Log `logs/p05-05b-browser.txt`.
- Clock tests use `page.clock.fastForward(35000)`: it fires each due timer once (a 30 s poll would fire) without rendering every fake animation frame (`runFor` took ~75 s per 35 s). Unproved by fastForward: a loop driven by repeated short timers inside the window; the loop bound is structural (D2.4 memos), and the reconnect backoff starts at 1 s.
- `node --test scripts/tests/building-pathfinding.test.mjs`: 4 passed. `npm run check:css`: PASS (the `.dw-building-work.failed` rule was removed from `assets/app.css.in`; `assets/app.css` rebuilt with `npm run build:css`).
- Added after the 05B run: `building_stream_sends_one_floor_event_when_more_than_twenty_desks_change` (04 Limits row "changed desks per read"), PASS.

### B1-R1 corrections (author, 2026-12-05)

DB env from `.env`; fixtures in `$CLAUDE_JOB_DIR/tmp/departments-browser`.

- `cargo fmt --check`: PASS (`logs/p05-r2-fmt.txt`, empty).
- `cargo test --lib -- building_events live_updates ui_run_counts`: 28 passed (27 + `the_building_stream_timing_is_the_one_its_limits_list`) (`logs/p05-r2-stream.txt`). A first run with the spacing test on production timing failed (260 ms vs 250 ms; see Decisions log) and was corrected before this run.
- `cargo test --lib -- department_workspace building`: 76 passed, 2 ignored (C-1, C-2, C-6, K-1 through the named rows) (`logs/p05-r2-building.txt`).
- `python3 scripts/tests/run-list-query-plan.py postgres:///open_bots_plan08_ph1_test`: exit 0 (`logs/p05-r2-query-plan.txt`; SQL text unchanged by F2).
- Fixture export: 2 passed; `building-structure-key.json` has 3 cases. `npm run test:departments`: 32 passed. `node --test scripts/tests/building-pathfinding.test.mjs`: 5 passed (4 + the backoff unit test) (`logs/p05-r2-browser.txt`).
- B-h mutations: no doubling, no reset and immediate retry each fail B-h; unmutated passes (`logs/p05-r2-backoff-mutations.txt`).
- `cargo fmt --check`, `git diff HEAD --check` (only the two pre-existing p01 logs), `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`, clippy `-D warnings`: PASS (`logs/p05-r2-static.txt`). `scripts/check-integration-docs.py`: PASS (`logs/p05-r2-docs-check.txt`).
- Test inventory: 5779 lib tests (`logs/p05-r2-tests-after.txt`); diff vs before (`logs/p05-r2-tests-diff.txt`): one removed (the `Coalescer` test, replaced as recorded), 14 added. R1's inventory files stay as pinned by its manifest.
- Evidence: `logs/B3D-P05-B1-R2.evidence.json` (10 PASS, validated), coordination pinned `logs/B3D-P05-B1-R2.coordination.md` (rev 7, `eecf5b13…`, unchanged since R1).

### Final gate (author, 2026-12-05 → 2026-12-06)

Command: `scripts/check.sh` minus its eight external-service gates (knowledge image, memory suites/images, attribution, managed Doop), run as a copy (`logs/p05-final-check-script.sh`; diff from `check.sh`: `ROOT_DIR` fixed and those gates replaced by NOT RUN lines) on a fresh owned database. Log `logs/p05-final-check.txt`; evidence `logs/B3D-P05-FINAL.evidence.json` (10 PASS, 7 FAIL, 1 NOT EXERCISED; validated against `78598571…`).

- PASS: formatting, fetch locked, offline compilation, clippy `-D warnings`, fresh-DB migrations, SQLx metadata matches the migrated schema, compile tests, integration conformance inventory, generated CSS current, Frontend protocols 33/33 (incl. `run-counts.mjs`, `building-pathfinding.test.mjs`), integration boundary and docs checks, evidence validator fixtures, runner coverage, local plugin guards, deployment script tests, Doop runner/probe tests.
- PASS: DB-backed suite (isolated network): 5740 lib + 6 bin + 8 `source_modules`, 0 failed. Ignored browser fixture producers 11 passed. Stack budget: 5740 passed at 2048 KiB. Lease budget: 139 passed.
- Browser protocols (15 files incl. `departments-browser.mjs`): FAIL in the gate. 10 departments tests failed at `browserType.launch` with ENOSPC (disk full, now 414 GiB free); each left its test server listening, so the file hung ~6 h until I stopped it. **Rerun PASS**: same 15 files and command on the gate's own exported fixtures (copied before the gate's cleanup): 52/52, departments 32/32 (`logs/p05-final-browser-rerun.txt`). One of the failed tests also passed alone on those fixtures before the rerun.
- Query plan: PASS (`logs/p05-final-query-plan.txt`, full shape set).
- Unrelated failures, each with evidence that p05 did not cause it:
  - Blueprint hold budget: `blueprint_apply_timing_each_kind_stays_under_its_cost_budget`, "Removals" 9.05 ms (gate) and 8.10 ms (rerun) per unit against the 8 ms debug budget. It fails the same way at HEAD `afdbc381` in a clean temporary worktree (9.59 ms; `logs/p05-final-blueprint-head.txt`). Outside the Building feature, the uncommitted diff touches only module declarations, one `p.clone()` wiring line and the startup notice list; no blueprint/department persistence code and no migration changed.
  - Patch whitespace: only the two p01 logs staged before p05.
  - Retained workflow evidence: hash mismatch in archived `plan/.archive/departments/11-access-rules/phases/p02` (committed in `e5a4d66a`, unchanged).
  - Transport abstraction boundary: `rg` is not installed as a binary on this machine (the script requires it); scripts unchanged.
  - Query statistics prerequisites: local Postgres does not preload `pg_stat_statements`.
  - Reproducible plugin package: local Node v26.13.1 vs required v24.21.0.
- NOT EXERCISED: the eight external-service gates (CI runs them).

**Concurrent writer.** While the gate ran, another session in this worktree (peer `plan08-ph1-ad`, idle now) added new plans and learnings outside building-3d (`plan/blueprint-integration-portability/`, `plan/builder-workflow/`, edits under `plan/01-eval-sandbox-companies/`, three `.trail/learnings` notes). It also added their eight paths to `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs` (2026-12-05 23:31); p05's own entry is intact. The artifact digest moved from `07b03e44…` (B's R2 PASS) to `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`. p05's implementation is unchanged. Rerun for the delta: fmt, clippy, bin tests 6/6, docs check (229 startup reset notices) — PASS (`logs/p05-final-foreign-delta.txt`). The DB suite and bin tests in the gate ran before the `main.rs` edit; the edit adds list entries only. These changes are preserved and are not p05 work. Affected recheck requested from B as `B3D-P05-B1-R3`.

## Decisions log

- 2026-12-05: one review batch for 05A–05D; architecture gate `B3D-P05-G1` r1 (D1–D3) before dependent edits.
- 2026-12-05: reviewer `abf9c3cd5a27d4be4` (Fable / medium) terminated before writing any record: API rate limit, HTTP 429, "You've hit your Fable limit · resets Dec 9 at 8pm (Europe/Berlin)" (request `req_011ChiSy3Xjn24x1hxS6F8ne`). The gate has no review yet. Fable/medium is unavailable; asked the user for an authorized alternative before substituting.
- 2026-12-05: the user authorized an Opus 5.5 / xhigh reviewer in a fresh context (AskUserQuestion answer "Opus 5.5 / xhigh (Recommended)"). Workflow stays `implement-opus-reviewed-2_4`; only B's model/effort changes. The replacement B is spawned with `model: "opus"`, `effort: "xhigh"`.
- 2026-12-05: round `B3D-P05-G1-R1` (reviewer `a68dcb0c8ce5ba7e5`): changes required, F1–F7 plus S1/S2. Decision revision r2 answers all seven and adopts S1/S2 (table at the top of the gate section). r1 is preserved in `logs/B3D-P05-G1-r1.decisions.md`; r2 is in `logs/B3D-P05-G1-r2.decisions.md`.
- 2026-12-05: round `B3D-P05-G1-R2`: F1–F7 fixed; one Low finding `B3D-P05-G1-R2-F1` (test-plan rows and the Contract impact table) and an optional `R2-S1`. Revision r3 adds the rows (B-a/B-i assertions, B-j, B-k, K-1, K-2) and updates Contract impact. It makes the no-loop argument structural (memoized `refreshedFor`/`reconnectedFor` in D2.2/D2.4), adopts R2-S1 in D2.5, and states the browser `applyDeskEvent` floor-count write in D1.1 (the reviewer's implementation note). Pinned as `logs/B3D-P05-G1-r3.decisions.md`.
- 2026-12-05: round `B3D-P05-G1-R3`: R2-F1 fixed; new Low findings R3-F1 (selection and re-sync in all live same-floor branches) and R3-F2 (K-2 ran before its fixture). Revision r4 fixes both (`logs/B3D-P05-G1-r4.decisions.md`). Optional R3-S1 (clear `refreshedFor` on reconnect) is declined: it guards only against a structure change reverting within one round trip, it would add a second region refresh to every permanent disagreement, and the user's next action, Refresh or a selection, still restores the HTML. Keeping one refresh per stream key keeps the bound simple and tested by B-j(1).
- 2026-12-05: round `B3D-P05-G1-R4`: **PASS** for `B3D-P05-G1` r4 (`logs/B3D-P05-G1-r4.decisions.md`, sha256 `1c968bce…`). Optional R4-S1 adopted: B-a and B-j also assert the re-synced list work badges, active seat buttons and lift counts in the DOM, not only the state attribute. Implementation of B1 starts; order 05C ports/SQL + work read + structure key → 05A stream → 05B browser → 05D docs.
- 2026-12-05 (implementation, within gate r4): K-2's fixture is an array of `{name, projection, key}` (two documents) rather than one object; written by hand because `serde_json::Value` would sort keys. Browser clock tests use `page.clock.fastForward` (fires each due timer once) instead of `runFor`, which rendered every fake frame (~75 s per 35 s). A-5 uses a DB-backed recording decorator through the stream instead of a pure fake. The over-20 limit, previously covered by the removed `Coalescer` test, gets `building_stream_sends_one_floor_event_when_more_than_twenty_desks_change`. `Frames::next_within` added to the SSE test helper. The building scheduler is built after the initial read, so wakes queued between subscribe and that read cost one redundant work read 250 ms later (harmless, never a lost update).
- 2026-12-05 (implementation, D2.5 detail): a reconnect to the same URL after an error keeps the shell's "Live updates paused" notice until the new source opens; only abandoning a stream (floor switch, leaving the view) clears it. Found in self-audit: backoff retries and the outage refresh's reconnect had dispatched `htmx:sseOpen` through `closeStream`. B-h now records every notice and asserts "restored" appears once, at the end (it failed on the partial fix).
- 2026-12-05: round `B3D-P05-B1-R1` (artifact `6bb990ad…`): changes required, three Low findings and two optional suggestions, all taken up in one correction round.
  - F1 (backoff unasserted): fixture records `state.sseTimes`; B-h asserts the gaps and the reset; a node unit test pins the sequence to the 30 s cap through the exported `nextReconnectDelay`. Measuring the gaps showed the 1 s step never ran after a live outage: the outage refresh's reconnect cancelled the 1 s timer after `scheduleReconnect` had already doubled the delay. The delay now doubles when the view's timer fires, so retries wait 1 s, 2 s, … as D2.5 states. A page update that reconnects first leaves the delay unchanged; this cannot loop, because page updates come only from the user or the once-per-outage refresh (no Building poll).
  - F2: `SeatCountRow`, `PeopleCountRow`, `OpenWorkCountRow` (`sqlx::FromRow`, column names as in the SQL).
  - F3: `BUILDING_REFRESH` is `pub(super)`. `the_building_stream_timing_is_the_one_its_limits_list` asserts its three values. The debounce and recheck behavior tests run on it (exact 250 ms and 30.25 s). The spacing mechanism test keeps a 1 s spacing built from it, because the scheduler sees a wake that arrived during a read only when the read ends: with debounce == spacing the gap is 250 ms either way (measured 260 ms on the first pass, which the debounce bounds). `FAST_RECHECK` derives from it. 04 Limits rows name these tests.
  - S1 adopted: the coalesced-window row is retired with an amendment note.
  - S2 adopted with the K-1 document rather than seeded runs: the K-2 export adds it as a third case ("every work value"; `building_tests` and `keyed_projection` are `pub(crate)` under `cfg(test)`). Parity is a pure function of the document, so its source does not matter, and the K-1 document already holds every work value. K-2 now asserts some document has non-zero work, origin desks and an active seat.
- 2026-12-05: round `B3D-P05-B1-R2`: **PASS** for batch B1 at artifact `07b03e44437762bfeba28b1f9d21666b42b26f3d5bafa5ed1e2fff99dd626882` (reviewer recomputed the digest; coordination rev 7 equals the R2 pin; R2 manifest valid). F1–F3 fixed, S1/S2 adopted, no new findings. Reviewer's own runs: focused Rust 32 passed, pathfinding/backoff 5, departments browser 32 (`logs/B3D-P05-B1-R2.review-{rust,browser}.txt`). Not covered by the PASS: the 05D final gate, which runs next (`live_updates.rs` is shared code). A records nit (the last entry "repeats its S1/S2 bullets") was checked: each bullet appears once; no change.
- 2026-12-06: round `B3D-P05-B1-R3`: **PASS** at `78598571d333fa99b340f2060c3eb29baf1557187a2a2dee8a46177256516364`. The delta is another session's out-of-scope work, and none of p05's own files changed. The reviewer confirmed the final-gate classification against the logs. Optional `R3-S1`: `departments-browser.mjs` `setup()` should close its test server when `chromium.launch()` throws; that missing close is what made the disk-full failure hang about 6 h. **Declined in p05**: the fault predates p05 (HEAD has the same code), it lies outside 05's scope, and adopting it would change the artifact after acceptance. It is recorded as a follow-up. Root acceptance: digest recomputed and it matches, coordination rev 7 unchanged, both R2 and FINAL evidence manifests valid, no open blocking findings, every affected check PASS. **p05 accepted in phase.** Commit note from the reviewer: a p05 commit must leave out the other session's files and its eight `main.rs` entries, which share a hunk with p05's entry. The staged p01 logs' trailing blank lines fail `git diff --check`.
- 2026-12-06: the user asked to look into the test fix (`R3-S1`) and to include the concurrent session's files in the commit. The p05 acceptance is reopened for one test-harness file. `scripts/tests/departments-browser.mjs` `setup()` now closes its server when `chromium.launch()` rejects. Proof (`logs/p05-r4-launch-failure.txt`): with launches forced to fail, the fixed file exits at once; with the fix reverted, the same run hangs until a 180 s timeout. Suite 32/32 (`logs/p05-r4-departments.txt`). Artifact `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`; evidence `logs/B3D-P05-B1-R4.evidence.json`; recheck `B3D-P05-B1-R4` requested. The same latent hang exists in nine other suites outside p05 (agent-history, local-agents ×2, skill-bundle, workflow-decisions, workflow-conversations ×2, workflow-runs ×4, workflow-samples ×2), where a server is listening before an unguarded launch. It is reported to the user and not changed here.
- 2026-12-06: round `B3D-P05-B1-R4`: **PASS** at `4aa793ad68fc0d309c6b5bc1ad3156d6dc70422de4f37851158f2ea3f5d8ba34`, no open findings. Root acceptance: digest recomputed and matching; coordination rev 8 equals the R4 pin and is restamped as rev 9; the R4 evidence is valid. **p05 accepted in phase.** At the user's instruction, the commit includes the concurrent session's files. The two staged p01 logs' trailing blank lines do not affect CI, whose `git diff --check` compares the working tree with the index. They also stay unchanged because p01's evidence pins their hashes.
