# Phase p03: Live updates and movement (`plan/building-3d/03-live-updates-and-movement.md`)

## Metadata

- **Plan / Phase ID**: `building-3d` / `p03`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Status**: `accepted in phase` (`B3D-P03-B1-R2`, digest `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`)
- **Record root**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/phases/p03/docs`
- **Authoritative coordination**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md` (last checked rev `4`; applicable notices: `B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1`, `B3D-P02-B1-R2-S1` — acknowledged)
- **Root / Author (A) conversation**: `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` (Gemini 4 Neon (High))
- **Reviewer (B) conversation**: `77d970ab-bb35-4112-9012-e970661e5d5c` (Gemini 4 Neon (High), killed at phase boundary after `B3D-P03-B1-R2` PASS)
- **Worktree / Branch**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Phase starting commit**: `afdbc381658ca21548440fafa55c839aef8a59a0` (plus accepted uncommitted `p01` + `p02` artifact `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671`)
- **Review base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Prerequisites**: `p01` accepted (`B3D-P01-B1-R2`), `p02` accepted (`B3D-P02-B1-R2`)
- **Preserved pre-existing changes**: untracked `.claude/skills/new-test-server/`
- **Snapshot exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`, `plan/building-3d/phases/p03/docs`
- **Resources**: Postgres `postgres://mac02@localhost:5432/open_bots_plan08_ph1` (`open_bots_plan08_ph1_test`), Playwright Chromium, Node `--test`
- **Original requirements**:
  - `plan/building-3d/README.md`
  - `plan/building-3d/03-live-updates-and-movement.md`
- **Applicable instructions**: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`

## Scope and Design Decisions

- **03A One stream for the building page**:
  - Add `building_floor_wake_ups` in `src/adapters/http/routes/live_updates.rs` beside `run_count_wake_ups`, filtering `WorkflowRunChanged` for `(company_id, desk_id in floor_desks)` and converting lag/`Resync` to `Wake::Lagged`.
  - Add SSE route `GET /ui/departments/building/events?company_id=...&floor=...` in `src/adapters/http/routes/building_events.rs` (mounted in `department_workspace::router()`).
  - Subscribe before initial read (race-safe); establish baseline under viewer's current authority; send `floor` immediately on reconnect (`Last-Event-ID`).
  - Coalesce wakes for 250 ms (`COALESCE_WINDOW`), collapsing > `FLOOR_RESYNC_AFTER` (20) changed desks or any `Wake::Lagged` into one `floor` event.
  - Re-read through Batch 1's `DepartmentWorkspace::building` under the viewer's current authority on every wake (never forward notification payloads); emit `floor` whenever floor desk structure or viewer access changes, emit `desk` only for changed inspectable desks, close stream on company access revocation.
  - Wire `EventSource` in `assets/building/building-view.js`, reconnecting on floor change and reporting connection loss/restore via `htmx:sseError` / `htmx:sseOpen` to the shell's `#live-update-status` banner without modifying any other page's stream or `application_javascript()`.
- **03B Lights & Legend**:
  - Wire live `desk` and `floor` events to update desk `ThreadActivity` visuals, seat active orbs, semantic floor list badges/seat states, lift working-agent count, and Far-zoom storey window lighting (working-agent ratio with open-work fallback).
  - Add legend on the Building view explicitly stating `"at work on this desk"`.
- **03C Movement**:
  - Export pure deterministic grid + BFS path-finding (`buildFloorGrid`, `findFloorPath`, `planErrandPath`, `planHallwayPath`, `CELL_KIND`) directly from `assets/building/building-view.js` (preserving the strict 2-module browser split) and test with `node --test`.
  - Errands: robot carrying `box` (envelope) walks `HALLWAY`/`DOOR` cells from origin office door (or lifts if off-floor/unknown) to target office door when a desk gains work; never crosses walls.
  - Idle wandering: inactive agent occasionally walks to teapoint/plant/lounge and returns without carrying an envelope.
  - Outside workers (`cleaner`, `courier`, `builder`): enter from lifts, walk `HALLWAY` only, pause, leave; never enter offices.
  - Company people never move (stay on `Idle`).
  - Cap at `MOVING_FIGURE_LIMIT` (40) with errands evicting decoration; under reduced motion, no figure moves and errands flash the brief desk mark.
- **Carry-forward (`B3D-P02-B1-R2-S1`)**: Exit `renderLoop` immediately when `!state.webgl`.

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| 03A.1–2 Route & wake filter | `live_updates.rs`, `building_events.rs`, `department_workspace.rs` | Open-floor desk run wakes; other-floor, inbox, and other-company runs do not; lag/`Resync` becomes `Wake::Lagged` | `live_updates::tests` (4/4 PASS) + `building_events::tests` (4/4 PASS) (`logs/p03-b1-focused.txt`) | verified |
| 03A.3–6 Server-side re-read, double filter, coalescing, revocation | `building_events.rs` + `building_events_tests.rs` | 250 ms coalescing; >20 desks -> `floor`; non-inspector never gets work; mid-stream access revocation sends `floor` without work and suppresses later `desk` events; company loss closes stream | `building_events::tests` (4/4 PASS in `logs/p03-b1-focused.txt`) | verified |
| 03A.8 Shell & other streams untouched | `building-view.js`, `pages/tests.rs` | `the_ui_shell_reports_live_update_interruptions_without_replacing_sse_retries` passes; Building connects its own SSE stream and drives `#live-update-status` on drop/restore | Rust shell test (1/1 PASS) + Playwright `building_view_live_sse_desk_and_floor_events_cap_and_recovery` (`logs/p03-b1-focused.txt`) | verified |
| 03B.1–3 Lights & legend | `building.rs`, `scene-kit.js`, `building-view.js` | Legend says `"at work on this desk"`; injected `desk` event flips desk & seat state and nothing else; Far zoom lights storey windows | Playwright 19/19 PASS (`logs/p03-b1-focused.txt`) | verified |
| 03C.1–6 Path-finding, errands, wandering, outside workers, limit, reduced motion | `building-view.js`, `scene-kit.js`, `scripts/tests/building-pathfinding.test.mjs`, `departments-browser.mjs` | Every errand path stays on hallway & door cells; outside workers stay on hallway; crowded floor respects `MOVING_FIGURE_LIMIT` (40) with errand priority; reduced motion freezes all figure positions and flashes errand mark | Node pathfinding tests (4/4 PASS) + Playwright 19/19 PASS (`logs/p03-b1-focused.txt`) | verified |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `GET /ui/departments/building/events` | `building_events.rs`, `department_workspace.rs`, `building.rs`, `building-view.js`, `departments-browser.mjs` | Auth + team-company scope check, race-safe subscribe before initial read, `desk` and `floor` SSE events, clean close on revocation | Rust stream tests + Playwright |
| `building_floor_wake_ups` | `live_updates.rs`, `building_events.rs` | Scoped to `(company_id, open-floor inspectable desks)` + `Wake::Lagged` on lag/`Resync` | Rust `live_updates` unit tests |
| `building-view.js` exports & state | `assets/building/building-view.js`, `scripts/tests/building-pathfinding.test.mjs`, `departments-browser.mjs` | Keep 2-module browser split; export pure grid pathfinder for Node unit tests; wire EventSource + movement + reduced motion | Node unit tests + Playwright |

## Check results

- **Round `B3D-P03-B1-R1`**: FAIL (`B3D-P03-B1-R1-F1`–`F3`, `S1`–`S3`).
- **Frozen round `B3D-P03-B1-R2`** (all `F1`–`F3` & `S1`–`S3` fixed):
  - Artifact digest: `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`
  - Evidence manifest: `logs/B3D-P03-B1-R2.evidence.json` (`logs/p03-b1-r2-focused.txt`, sha256 `10e3024371e413479bd01fc8d8cc398b8ca33fa190c7778630f57b523efd6e1b`)
  - All checks PASS (`EXIT=0`, `BATCH3_R2_ALL_OK`):
    - `npm run check:css` (PASS)
    - `cargo fmt --all -- --check` & `git diff --check` (PASS)
    - `node --test scripts/tests/building-pathfinding.test.mjs` (4/4 PASS)
    - `adapters::http::routes::live_updates::tests` (4/4 PASS)
    - `adapters::http::routes::building_events::tests` (6/6 PASS, including cross-tenant 404 and immediate render-to-subscribe & reconnect `floor` reconciliation)
    - `building_model_inventory_matches_scene_kit_and_limits`, `building_view_module_url_is_fingerprinted`, `rendered_markup_carries_no_inline_javascript`, `the_ui_shell_reports_live_update_interruptions_without_replacing_sse_retries` (4/4 PASS)
    - `adapters::http::pages::department_workspace::tests` (8/8 PASS)
    - `source_modules` (8/8 PASS)
    - `department_workspace_export_browser_fixtures -- --ignored --nocapture` (2/2 PASS)
    - `npm run test:departments` (19/19 Playwright tests PASS under exact `CSP`, including `floor` DOM sync for active work, revocation clearing, WebGL-disabled `floor` sync, and lift floor-switch SSE reconnect)

## Next action

Phase `p03` is `accepted in phase` (`B3D-P03-B1-R2` PASS, 0 findings). Proceed to Phase `p04` (`plan/building-3d/04-integration-and-verification.md`).
