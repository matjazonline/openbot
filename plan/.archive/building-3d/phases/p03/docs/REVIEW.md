# Phase p03 Review (`plan/building-3d/03-live-updates-and-movement.md`)

## Round `B3D-P03-B1-R1`

- **Reviewer**: Independent Reviewer (B) (`implement-neon-reviewed-2-4`)
- **Review base**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Frozen snapshot digest**: `dabb4bde9cefa4c5617787f938e6e1a6d5af1d65ed71ff0c563cf0aa40e9dfad`
- **Snapshot verification**: **MATCH** (`LC_ALL=C bash .../snapshot.sh` recomputed exact base `afdbc381658ca21548440fafa55c839aef8a59a0` and digest `dabb4bde9cefa4c5617787f938e6e1a6d5af1d65ed71ff0c563cf0aa40e9dfad`; `check-evidence.py` validated `B3D-P03-B1-R1.evidence.json` with `{"FAIL": 0, "NOT EXERCISED": 0, "PASS": 1}`).
- **Independent checks run by Reviewer**:
  - `node --test scripts/tests/building-pathfinding.test.mjs` — **PASS** (4/4)
  - `SQLX_OFFLINE=true cargo test --locked --offline --lib adapters::http::routes::live_updates::tests` — **PASS** (4/4)
  - `DATABASE_URL="postgres://mac02@localhost:5432/open_bots_plan08_ph1" SQLX_OFFLINE=true cargo test --locked --offline --lib adapters::http::routes::building_events::tests` — **PASS** (4/4)
  - `git diff --stat afdbc381658ca21548440fafa55c839aef8a59a0 -- src/adapters/http/routes/ui_run_counts.rs src/adapters/http/pages/mailbox.rs src/adapters/http/pages/mod.rs src/adapters/http/security.rs` — **PASS** (0 changes; existing streams, shell JS, and CSP untouched)
- **Verdict**: **FAIL** (3 blocking findings, 3 non-blocking suggestions)

---

### Blocking Findings

#### `B3D-P03-B1-R1-F1` — Missing connect/idle-reconnect reconciliation and required SSE/cross-tenant tests
- **Files**:
  - `src/adapters/http/routes/building_events.rs:293,341-346`
  - `src/adapters/http/routes/building_events_tests.rs:1-605`
- **Root cause**:
  `building_events_stream` gates emitting `initial_projection` on `let reconnecting = headers.contains_key("last-event-id");` (line 293, 341). This creates two protocol races:
  1. **Render-to-subscribe race**: `workspace_page` renders the initial HTML JSON at $T_0$; the browser then downloads and dynamically imports `building-view.js`, `three-0.170.0.module.min.js`, and `scene-kit.js` before opening `EventSource` at $T_1$ without `Last-Event-ID`. Any workflow run transition between $T_0$ and $T_1$ is missed by the broadcast subscription, read silently as `current` by `read_floor`, and never emitted — leaving the browser stuck on the stale $T_0$ state until an unrelated wake or 30 s refresh.
  2. **Broken idle reconnect**: Because initial connect sends no SSE event (and therefore no `id:` field), per the WHATWG SSE specification `EventSource` does **not** send `Last-Event-ID` when auto-reconnecting after a drop that occurred before any `desk`/`floor` event was ever sent. `reconnecting` remains `false`, so the reconnecting client receives no `floor` reconciliation event even after showing `"Live updates restored."`.
  3. This violates `src/adapters/http/AGENTS.md` (`# Make partial-page updates race-safe`: *"Subscribe before querying, reconcile current state on every connect/reconnect... Tests must cover an event between render and subscribe"*) and diverges from existing streams (`ui_run_counts.rs`, `workflows/ui/runs/events.rs`), both of which reconcile immediately on connect.
  4. `building_events_tests.rs` also lacks a cross-tenant / outsider HTTP 404 test (`src/adapters/http/AGENTS.md` `# Scope the object being used, not a sibling object`: *"Tests must attempt a valid id belonging to another tenant for every new detail, nested, download, and mutation route"*) and a render-to-subscribe / reconnect reconciliation test.
- **Required fix**:
  1. Always emit the initial `floor` reconciliation event (`seq = 1`, with `id("1")`) on every connect (initial connect and reconnect) after `read_floor` completes, removing the `reconnecting` header gate.
  2. Add DB-backed tests in `building_events_tests.rs` proving:
     - an authenticated user who is not a team member of `company_id` (e.g., from another tenant) receives `AppError::NotFound` (404),
     - a run opened between initial render/baseline and stream connect is reconciled immediately on connect via the initial `floor` event, and
     - a wake arriving between subscribe and initial read (or reconnect) is not lost.

#### `B3D-P03-B1-R1-F2` — `applyFloorEvent` does not synchronize the semantic floor list DOM or lift nav DOM
- **File**: `assets/building/building-view.js:806-825` (and `725-753`)
- **Root cause**:
  `applyDeskEvent` updates the semantic floor list (`.dw-building-work` badge, `[data-dw-building-seat].active`, `" · at work"` label) and lift count (`[data-dw-lift-work]`) via `syncListDeskDom`. By contrast, `applyFloorEvent` only updates `state.doc`, trims `state.selection`, and calls `rebuildScene()` (or `updateSelection()` when `!state.webgl`) — never updating the floor list or lift DOM.
  This causes two defects:
  1. **Mid-stream access revocation DOM leak**: When a viewer's inspection access is revoked mid-stream, the server sends a `floor` event with `desk.work: null`, `seat.active: null`, and `floor.working_agents: null`. While the 3D scene clears lights, the visible semantic floor list continues displaying the revoked work badge (e.g. `"1 active"`) and `"· at work"` seat state, and the lift nav continues displaying `"1 working"`.
  2. **Broken WebGL-disabled live updates**: When WebGL is unavailable (`!state.webgl`) or for screen-reader/keyboard users relying on the semantic list, every `floor` event (connect reconciliation, reconnect, lag/`Resync`, > 20-desk burst, or revocation) leaves the visible floor list and lift nav completely stale.
- **Required fix**:
  1. Add a safe DOM synchronization helper (using `textContent` / DOM APIs, never `innerHTML`) invoked from `applyFloorEvent` in both WebGL and non-WebGL modes that:
     - updates every desk in `nextDoc.floor.units` (adding/updating/removing `.dw-building-work` and toggling `.active` / `" · at work"` on `[data-dw-building-seat]`), and clears badges/active states when `desk.work` is `null`,
     - synchronizes every floor's `[data-dw-lift-work]` element from `nextDoc.building.floors` (updating text when `working_agents != null`, removing the badge when `working_agents == null`, and creating it if newly non-null).
  2. Add Playwright assertions in `scripts/tests/departments-browser.mjs` verifying that a `floor` event updates the visible floor-list desk badge, seat active state, and lift working count — including clearing them when `work` / `working_agents` become `null` (revocation) and in WebGL-disabled mode.

#### `B3D-P03-B1-R1-F3` — Unnamed 4-tuple with duplicate `bool` fields and flag/9-arg function in `building_events.rs`
- **File**: `src/adapters/http/routes/building_events.rs:92,321-332`
- **Root cause**:
  1. `UnitStructureKey::desks` is typed `Vec<(Uuid, bool, bool, Vec<Uuid>)>` — a 4-element tuple with two same-typed `bool` elements (`readable`, `inspectable`), directly violating `src/AGENTS.md` (`# Name your tuples`: *"Any tuple with 3+ elements, or with two same-typed elements, becomes a struct with named fields"*).
  2. `build_event_stream` takes 9 positional arguments (suppressed with `#[allow(clippy::too_many_arguments)]`) including the `reconnecting: bool` flag parameter (`src/AGENTS.md` `# No flag parameters`).
- **Required fix**:
  Replace `(Uuid, bool, bool, Vec<Uuid>)` with a named `DeskStructureKey` struct (`id`, `readable`, `inspectable`, `seat_agents`), remove `reconnecting: bool` (with `F1`), derive `current` from `initial_projection` or group stream inputs cleanly, and remove `#[allow(clippy::too_many_arguments)]`.

---

### Non-Blocking Suggestions

#### `B3D-P03-B1-R1-S1` — Short-circuit `record_wake` on `force_floor` and log stream DB errors
- **File**: `src/adapters/http/routes/building_events.rs:201-214,349-354`
- **Detail**:
  1. In `record_wake`, returning immediately when `*force_floor` is already `true` guarantees `desks` stays strictly bounded at `<= FLOOR_RESYNC_AFTER + 1` even during a flood while `floor_desks` is `None`.
  2. In `build_event_stream`, log `tracing::warn!` on `Err(err)` from `has_team_company_access` or `read_floor` (matching `ui_run_counts.rs:128` and `src/AGENTS.md` `# Don't collapse errors into defaults on authorization paths`) rather than silently breaking.

#### `B3D-P03-B1-R1-S2` — Guard detached actor holders on async GLB load and escape selector IDs
- **Files**: `assets/building/scene-kit.js:341-345`, `assets/building/building-view.js:726`
- **Detail**:
  1. In `scene-kit.js` `placeModel`, check `if (disposed || gen !== buildGen || !holder.parent) return;` in the async `promise.then` callback so an errand or outside worker removed via `removeActor(holder)` before its model finishes loading cannot attach an orphaned skeleton or leak a mixer into `mixers`.
  2. In `building-view.js` `syncListDeskDom`, use `CSS.escape(String(deskId))` (or iterate/match `dataset`) rather than interpolating `deskId` raw into `querySelector`.

#### `B3D-P03-B1-R1-S3` — Assert SSE reconnect on floor switch in Playwright
- **File**: `scripts/tests/departments-browser.mjs:820-893`
- **Detail**:
  `building_view_live_sse_desk_and_floor_events_cap_and_recovery` verifies the initial SSE URL (`floor=1`) and drop/recovery, but does not explicitly assert that clicking lift `F2` closes the `floor=1` stream and connects a new stream for `floor=2` (`03A.1`). Adding that assertion strengthens browser regression coverage.

---

### Evidence & Criteria Assessment

| Area / Criterion | Status | Notes |
| --- | --- | --- |
| `03A.1` SSE route + floor URL reconnect | **PARTIAL / FAIL** | Route auth, query validation, and JS floor-change reconnect are wired; blocked by `F1` (missing initial connect & idle reconnect reconciliation + missing cross-tenant 404 test). |
| `03A.2` `building_floor_wake_ups` filter | **PASS** | Correctly scopes to `(company_id, open-floor inspectable desks)` and converts lag/`Resync` to `Wake::Lagged`. Independently verified (4/4 unit tests pass). |
| `03A.3`–`03A.4` Server-side re-read, double filter, `desk`/`floor` events | **PARTIAL / FAIL** | Server-side re-read through `DepartmentWorkspace::building` and revocation suppression work properly (4/4 DB tests pass); blocked by `F1` (connect/reconnect race) and `F2` (`floor` event DOM sync). |
| `03A.5` Coalescing (250 ms, `FLOOR_RESYNC_AFTER = 20`) | **PASS** | Verified in `Coalescer` and `coalescer_collapses_burst_and_upgrades_over_limit_or_lag_to_floor` (`start_paused = true`). |
| `03A.6`–`03A.8` Non-inspector, revocation, untouched shell/other streams | **PASS** | Verified by `building_events::tests`, `the_ui_shell_reports_live_update_interruptions_without_replacing_sse_retries`, and empty `git diff` on `ui_run_counts.rs`, `mailbox.rs`, `security.rs`. |
| `03B.1`–`03B.3` Desk lights, seat lights & `"at work on this desk"` legend, Far zoom storey windows | **PARTIAL / FAIL** | 3D desk `ThreadActivity` visuals, seat active orbs, legend wording (`"at work on this desk"`), and Far-zoom storey lighting are implemented accurately; blocked by `F2` for `floor`-event DOM/fallback sync. |
| `03C.1`–`03C.6` Grid path-finding, errands, wandering, outside workers, `MOVING_FIGURE_LIMIT = 40`, reduced motion | **PASS** | Verified geometrically against `scene-kit.js` walls/doors across all 8 office slots + Lobby; 2-module JS split preserved; company people stay `Idle`; only errands carry `box`; errands evict decoration at cap 40; reduced motion freezes all figures and flashes desk mark; `B3D-P02-B1-R2-S1` (`!state.webgl` early exit) fixed. |
| Repo rules (`src/AGENTS.md`, `src/adapters/http/AGENTS.md`) | **FAIL** | Blocked by `F1` (connect/reconnect reconciliation + missing cross-tenant/race tests) and `F3` (unnamed 4-tuple + flag/9-arg function). |

---

## Round `B3D-P03-B1-R2`

- **Reviewer**: Independent Reviewer (B) (`implement-neon-reviewed-2-4`)
- **Review base**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Frozen snapshot digest**: `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`
- **Snapshot verification**: **MATCH** (`LC_ALL=C bash .../snapshot.sh` recomputed exact base `afdbc381658ca21548440fafa55c839aef8a59a0` and digest `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`; `check-evidence.py` validated `B3D-P03-B1-R2.evidence.json` with `{"FAIL": 0, "NOT EXERCISED": 0, "PASS": 1}`).
- **Independent checks run by Reviewer**:
  - `node --test scripts/tests/building-pathfinding.test.mjs` — **PASS** (4/4)
  - `DATABASE_URL="postgres://mac02@localhost:5432/open_bots_plan08_ph1" SQLX_OFFLINE=true cargo test --locked --offline --lib adapters::http::routes::live_updates::tests` — **PASS** (4/4)
  - `DATABASE_URL="postgres://mac02@localhost:5432/open_bots_plan08_ph1" SQLX_OFFLINE=true cargo test --locked --offline --lib adapters::http::routes::building_events::tests` — **PASS** (6/6)
  - `git diff --stat afdbc381658ca21548440fafa55c839aef8a59a0 -- src/adapters/http/routes/ui_run_counts.rs src/adapters/http/pages/mailbox.rs src/adapters/http/pages/mod.rs src/adapters/http/security.rs` — **PASS** (0 changes)
- **Verdict**: **PASS** (0 blocking findings, 0 open suggestions)

### Resolution of `B3D-P03-B1-R1` Findings & Suggestions

- **`B3D-P03-B1-R1-F1` — RESOLVED**: `building_events_stream` (`src/adapters/http/routes/building_events.rs:307-357`) now subscribes before `read_floor` and unconditionally yields the initial `floor` reconciliation event (`seq = 1`, `id("1")`) on every connect and reconnect, eliminating the render-to-subscribe race and idle-reconnect gap. DB-backed tests `building_stream_refuses_non_member_on_valid_company_with_not_found` (404 for outsider on valid `company_id`) and `building_stream_reconciles_render_to_subscribe_gap_and_reconnect_immediately` pass (`6/6` in `building_events::tests`).
- **`B3D-P03-B1-R1-F2` — RESOLVED**: `building.rs:44` adds `data-dw-lift-floor="{index}"`; `building-view.js:725-889` adds DOM-API-only `syncLiftWorkDom` and `syncFloorDom` invoked on every `applyFloorEvent` (both WebGL and WebGL-disabled paths), syncing desk work badges, seat `.active` / `" · at work"` text, and lift working counts — cleanly removing them on `null` revocation and creating lift count badges when newly non-null, with an `unchanged` short-circuit avoiding unnecessary 3D scene rebuilds when the initial connect snapshot matches `#dw-building-data`. Playwright verifies active `floor` DOM sync, revocation clearing (`work: null`, `active: null`, `working_agents: null`), and WebGL-disabled `floor` DOM sync (`19/19` PASS in `logs/p03-b1-r2-focused.txt`).
- **`B3D-P03-B1-R1-F3` — RESOLVED**: Replaced `Vec<(Uuid, bool, bool, Vec<Uuid>)>` with named `DeskStructureKey` (`building_events.rs:88-94`), grouped stream parameters into `StreamContext` (`building_events.rs:299-305`), removed `reconnecting: bool`, and removed `#[allow(clippy::too_many_arguments)]`.
- **`B3D-P03-B1-R1-S1` — RESOLVED**: `record_wake` (`building_events.rs:214-217`) short-circuits when `*force_floor` is true; `build_event_stream` (`building_events.rs:363-373`) logs structured `tracing::warn!` on access-check or floor-read `Err`.
- **`B3D-P03-B1-R1-S2` — RESOLVED**: `scene-kit.js:343` guards `!holder.parent` on async GLB load; `building-view.js:725-757` uses dataset iteration (`findDeskItem`, `syncLiftWorkDom`) rather than raw selector interpolation.
- **`B3D-P03-B1-R1-S3` — RESOLVED**: `departments-browser.mjs:918-922` verifies lift `F1 -> F2` switches floor, reconnects SSE to `floor=2`, and keeps exactly one active SSE client.

### Final Evidence Assessment (`B3D-P03-B1-R2`)

| Area / Criterion | Status | Evidence |
| --- | --- | --- |
| `03A.1`–`03A.8` Building SSE stream, wake filter, server-side re-read, double filter, 250 ms coalescing, revocation, untouched shell/other streams | **PASS** | `live_updates::tests` (4/4), `building_events::tests` (6/6), `the_ui_shell_reports_live_update_interruptions_without_replacing_sse_retries` (1/1), `departments-browser.mjs` (19/19), 0 diff on existing streams/CSP. |
| `03B.1`–`03B.3` Desk lights (`ThreadActivity`), seat lights & `"at work on this desk"` legend, Far zoom storey windows, floor-list/lift DOM sync | **PASS** | `building.rs`, `scene-kit.js`, `building-view.js`, `department_workspace::tests` (8/8), `departments-browser.mjs` (19/19 including WebGL-disabled and revocation `floor` sync). |
| `03C.1`–`03C.6` Grid path-finding, errands, idle wandering, outside workers, stationary company people, `MOVING_FIGURE_LIMIT = 40`, reduced motion, `B3D-P02-B1-R2-S1` | **PASS** | `building-pathfinding.test.mjs` (4/4), `departments-browser.mjs` (19/19), `building_assets::tests` (2/2), `source_modules` (8/8), `npm run check:css`, `cargo fmt --check`, `git diff --check`. |
| Repo rules (`AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`) | **PASS** | Named structs over tuples, no flag parameters or `too_many_arguments`, race-safe connect/reconnect reconciliation, cross-tenant 404 test, XSS-safe DOM updates, untouched CSP. |
