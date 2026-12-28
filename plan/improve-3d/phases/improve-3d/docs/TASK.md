# Task: Improve the 3D Building and office view (`improve-3d`)

- **Plan:** `/Users/mac02/dev/openbot/plan/improve-3d/README.md` (baseline `e1c8c8e8`, probe `/Users/mac02/dev/openbot/plan/improve-3d/probe-flicker.mjs`)
- **Phase ID:** `improve-3d`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/improve-3d/phases/improve-3d/docs`
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/improve-3d/COORDINATION.md` (last checked rev `1`, applicable notices: `None`)
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit:** `524335bca6dc1622d9de60a35d10f39ebcae50af`
- **Preserved pre-existing changes:** None (clean tree at start)
- **Snapshot exclusions:** `plan/improve-3d/phases/improve-3d/docs`, `plan/improve-3d/COORDINATION.md`
- **Root / Author (A):** Gemini 4 Neon (High), conversation `7885c124-4d45-4e90-b8ae-7e8855ce07e9`
- **Reviewer (B):** Gemini 4 Neon (High) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`, conversation `b6eff2ee-5783-43c1-89a9-db40ddd3f2f7`). Quota check (`agy usage --json` at 2026-12-28T00:08+01:00): `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-28T08:52:50Z`), `3p-5h` = `disabled`; `Gemini Models` `gemini-weekly` = `99%`, `gemini-5h` = `98%`.
- **Context handling:** Antigravity host-default auto-compaction (no 75% override available); durable checkpoints updated at batch boundaries.
- **Prerequisites:** None (self-contained plan on `main`).
- **Resources:** Isolated PostgreSQL test databases via `own_database()` / `TEST_DATABASE_URL` and temp fixture dirs under `mktemp -d` (`DEPARTMENT_BROWSER_FIXTURES`).
- **Status:** `accepted in phase` — Batch 1 (`IMP3D-B1`, `IMP3D-B1-R2` PASS) and Batch 2 (`IMP3D-B2`, `IMP3D-B2-G1` rev 2 PASS, `IMP3D-B2-R2` PASS) accepted in phase at digest `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28`. Final repository gates completed (`logs/final-gates.txt`); unrelated/environment gate gaps recorded separately below.
- **Current base / HEAD / digest:** start `524335bca6dc1622d9de60a35d10f39ebcae50af`, review base `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`, HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, digest `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28` (excludes: `plan/improve-3d/phases/improve-3d/docs`, `plan/improve-3d/COORDINATION.md`).

## Batches

1. **`IMP3D-B1` (Frontend 3D Scene, Shared Layout, Flicker Removal, WebGL Lifecycle, Viewport Fit & Tower Hysteresis, Frame/Update Bounds & Obstacle-Aware Movement — Plan Items 1, 3, 4, 5, 6a):**
   - Owned paths: `assets/building/layout.js` (new), `assets/building/scene-kit.js`, `assets/building/building-view.js`, `src/adapters/http/routes/building_assets.rs`, `src/adapters/http/pages/department_workspace/workspace.js` (only `keepAttr`/morph alignment if needed for controls/diagnostics), `scripts/tests/building-scene-geometry.test.mjs` (new), `scripts/tests/building-pathfinding.test.mjs`, `scripts/tests/departments-browser.mjs`, `scripts/check.sh`, `.github/workflows/ci.yml`.
   - Architecture gate: Not required (no schema/DB transaction/auth/cross-subsystem persistence protocol change; follows existing fingerprinted asset module pattern).
   - Focused checks: `node --test scripts/tests/building-scene-geometry.test.mjs scripts/tests/building-pathfinding.test.mjs`, `cargo test --locked --offline --lib building_assets`, `python3 scripts/tests/check-runner.py`, `node plan/improve-3d/probe-flicker.mjs` (and Chrome sweep), `node --test --test-name-pattern=building scripts/tests/departments-browser.mjs` (with fresh exported fixtures).
2. **`IMP3D-B2` (Structural HTML Sync, Errand Origin Semantics & Wire Cleanup, Consistent Database Work Snapshots — Plan Items 2, 6b, 7 + Final Full Gate):**
   - Owned paths: `src/adapters/http/pages/department_workspace/workspace.js`, `assets/building/building-view.js`, `src/adapters/http/routes/building_events.rs`, `src/adapters/http/routes/building_events_tests.rs`, `src/application/ports/building.rs`, `src/application/department_workspace/building.rs`, `src/application/department_workspace/building_tests.rs`, `src/adapters/persistence/building.rs`, `src/adapters/persistence/workflow/department_workspace_building_tests.rs`, `src/adapters/persistence/workflow/reads_tests.rs`, `scripts/tests/departments-browser.mjs`.
   - Architecture gate: `IMP3D-B2-G1` (required before Batch 2 edits — covers `BuildingReads` single-snapshot `REPEATABLE READ READ ONLY` transaction boundary, `BuildingDeskEvent` origin cleanup, and `workspace.js` <-> `building-view.js` structural refresh acknowledgement/deferral protocol).
   - Focused checks: DB-backed `building_events` and `department_workspace_building` Rust tests, `cargo sqlx prepare --check -- --all-targets`, full `scripts/tests/departments-browser.mjs` (including Map, Directory, and Building), then final `./scripts/check.sh` and multi-theme/DPR real-page flicker sweep.

## Batch 1 (`IMP3D-B1`) — Inventories, Risk Prompts, and Verification Contracts

### Inventories behind universal claims (`IMP3D-B1`)

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every first-party JS module under `assets/building/` is routed and fingerprinted in `building_assets.rs` | `ls assets/building` + `trail skeleton src/adapters/http/routes/building_assets.rs` | `building-view.js`, `scene-kit.js`, vendored Three/Loaders; adding `layout.js` | Add `LAYOUT_JS`, route `/assets/building/layout.js`, include in `fingerprint(&[BUILDING_VIEW_JS, SCENE_KIT_JS, LAYOUT_JS])`, propagate `?v=` search string from `building-view.js` and `scene-kit.js`; extend `building_view_module_url_is_fingerprinted` test. |
| Every consumer of `data-dw-building-state` / `dwBuildingState` is migrated when moving diagnostics on-demand | `grep -rn "dwBuildingState\|dw-building-state" assets/ src/ scripts/ plan/` | `assets/building/building-view.js`, `src/adapters/http/pages/department_workspace/workspace.js:95`, `scripts/tests/departments-browser.mjs` | Keep `view.getState()` and add an on-demand diagnostic hook on the host element (`host.getBuildingDiagnostics()` / `getState()`); stop serializing `data-dw-building-state` on pan/zoom/frame; migrate `departments-browser.mjs` helpers to read on-demand diagnostics; remove dead `data-dw-building-state` attribute write (or keep minimal mounted marker only). |
| Every consumer of `officeOrigin` / `deskCoords` / `FLOOR_DIMS` uses the single pure `layout.js` helper | `trail grep "FLOOR_DIMS"` + `trail grep "officeOrigin"` + `trail grep "deskCoords"` | `assets/building/scene-kit.js`, `assets/building/building-view.js`, `scripts/tests/building-pathfinding.test.mjs` | Move `FLOOR_DIMS`, `ELEVATIONS`, `officeOrigin`, `officeDoorway`, `deskCoords`, `seatCoords`, prop/amenity footprints, and floor grid/pathfinding into `assets/building/layout.js`; re-export from `building-view.js` and `scene-kit.js` for existing test/caller imports. |
| Every script test under `scripts/tests/` is registered in `scripts/check.sh` and CI | `read_file scripts/tests/check-runner.py` + `scripts/check.sh` + `.github/workflows/ci.yml` | Frontend gate in `scripts/check.sh:146-149` and `.github/workflows/ci.yml:115` | Register `scripts/tests/building-scene-geometry.test.mjs` in both `scripts/check.sh` and `.github/workflows/ci.yml`; verify with `python3 scripts/tests/check-runner.py`. |

### Risk prompts (`IMP3D-B1`)

- **Production reach:** `mountBuilding(host)` is dynamically imported by `src/adapters/http/pages/department_workspace/workspace.js:149-174` when `[data-dw-building]` is present on `/ui/departments?view=building`. `building_assets::router()` serves `/assets/building/layout.js`, `scene-kit.js`, and `building-view.js`. Browser tests in `scripts/tests/departments-browser.mjs` enter through real rendered workspace HTML and `workspace.js`.
- **Trust:** Unreadable desks (`desk.readable === false`) must remain non-selectable in 3D picking after Fit/resize and show no link in the list. No untrusted HTML is injected; all text uses `textContent` / DOM properties. CSP (`script-src 'self'`) unchanged; all JS modules are first-party fingerprinted ES modules.
- **Provider contract:** Three.js `0.170.0` (vendored at `assets/building/three-0.170.0.module.min.js`) and WebGL `webglcontextlost` / `webglcontextrestored` standard browser events (`e.preventDefault()` on `webglcontextlost` permits restoration).
- **State:** Graphics lifecycle transitions (`uninitialized` -> `active` | `fallback` -> `lost` -> `active` | `stopped`) explicitly set `stage.hidden`, `controls` disabled/hidden state, and `fallbackNotice.hidden`. On loss/failure, `rafId` is cancelled and all graphics listeners/observers are detached; SSE stream and floor list stay alive. Model loads use generation guard `buildGen` + `disposed` so stale callbacks are no-ops.
- **Bounds:** Preserve `MOVING_FIGURE_LIMIT = 40`, `MODEL_FILE_LIMIT = 64`, `MODEL_BYTES_LIMIT = 16 MiB`, wheel delta normalization/clamping, camera distance/pan clamps, and per-frame coalescing (max 1 render and 0 automatic `JSON.stringify` attribute writes per frame).
- **Concurrency:** Concurrent async GLB loads resolve incrementally into pre-created holders guarded by `buildGen` and `holder.parent`. Coalesced pointer/wheel/SSE updates execute inside the single JS event loop per animation frame.
- **Secrets:** None in frontend 3D scene/layout code.
- **Copy:** Fallback notice ("The 3D view is unavailable in this browser. Use the floor list below.") and range `<output>` (`Office` / `Floor` / `Tower`) match actual WebGL active state and `towerMode` state.

### Acceptance mapping (`IMP3D-B1`)

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| Item 1a: One top face on exposed floor; non-overlapping brass border, lower storey cap, lobby island, walls/sills/rings | `createSceneKit.buildBuilding` on Lobby (`floor=0`) and upper cutaway (`floor=1`, sparse & dense) | Node geometry test verifies zero overlapping visible coplanar same-normal faces of different materials across all meshes (accounting for hidden groups, shared edges, intentional overlays) + negative test proving detector catches old brass overlap; registered in `scripts/check.sh` and `.github/workflows/ci.yml` | `scripts/tests/building-scene-geometry.test.mjs` (4/4 PASS, `logs/b1-node-unit.txt`) + `scripts/tests/check-runner.py` (10/10 PASS, `logs/b1-check-runner.txt`) | PASS |
| Item 1b: Zero pan/zoom material switching on exposed floor | `probe-flicker.mjs` (Chromium 140 & Chrome 159) + multi-theme/DPR sweep (light/dark, DPR 1/2) | 0/200 pan switches, 0/200 zoom switches, 0 rebuilds during drag/scroll, `builds: 1` | `logs/b1-flicker-probe.txt` (0/200 pan & zoom, builds=1 in Chromium 140 & Chrome 159) + `logs/b1-metrics-sweep.txt` (0/200 across light/dark x DPR 1/2). Real Departments page final sweep also scheduled at final gate. | PASS |
| Item 3a: Separate WebGL graphics lifetime & explicit stage/controls/notice visibility | `mountBuilding` + `workspace.js`: WebGL disabled then re-enabled on same host, context loss during loading, theme change after loss, hide/show remount | One visible canvas after recovery, stage/controls unhidden & notice hidden; zero detached renders/rebuilds after loss; live list & single SSE stream preserved throughout | `building_view_webgl_recovery_and_incremental_model_loading` (`logs/b1-browser.txt`, PASS) | PASS |
| Item 3b: Pre-requested incremental model loading with substitute & no unconditional second build | `mountBuilding` + `createSceneKit`: cold load, delayed `sofa` model, failed `robot` request | Holders created on first build; delayed model attaches without rebuild (`scene_builds === 1`); failed `robot` keeps visible & pickable substitute; `building_assets` Rust tests pass | `building_view_webgl_recovery_and_incremental_model_loading` (`logs/b1-browser.txt`, PASS) + `building_assets` (2/2 PASS, `logs/b1-rust-assets.txt`) | PASS |
| Item 4a: Viewport-aware Fit for Floor and Tower; Fit separated from Tower mode | `mountBuilding` `fitCamera` & resize at narrow (360x352) and wide (1440x900) viewports, tall 10-floor tower, after pan | All projected floor corners, desk centers, and seat centers inside `[0, 1]` viewport after Fit; narrow Fit stays in Floor mode (never enters Tower); user pan preserved across resize within bounds; real 3D pick works after resize & Fit (unreadable desk still refused) | `camera_fit_keeps_all_floor_and_tower_bounds_inside_narrow_and_wide_viewports` (`logs/b1-node-unit.txt`) + `building_view_fit_resize_wheel_pinch_and_tower_hysteresis` (`logs/b1-browser.txt`, PASS) | PASS |
| Item 4b: Normalized wheel input & Tower enter/exit hysteresis | Wheel (`deltaY = 0`, pixel/line deltas), pinch, zoom buttons around threshold | `deltaY = 0` produces no zoom/render; small oscillation across midpoint does not alternate Tower mode; range label, picking, and group visibility agree on `towerMode` | `wheel_normalization_ignores_zero_and_tower_hysteresis_prevents_mode_oscillation` (`logs/b1-node-unit.txt`) + `building_view_fit_resize_wheel_pinch_and_tower_hysteresis` (`logs/b1-browser.txt`, PASS) | PASS |
| Item 5a: Tower hides open-floor interior & suspends interior mixers/movement; culling restored | `setTowerMode(true)` on dense 8-office/48-desk/144-seat floor vs sparse lobby | Tower draw calls drop from 1,472 (Floor) to 42 (Tower, vs 40 on sparse lobby); triangles 517,508 -> 3,190; interior `mixer_ticks` stop in Tower; live SSE reconciles on return; static clones have `frustumCulled = true` | `tower_mode_hides_interior_and_visible_mesh_count_is_independent_of_seat_count` (`logs/b1-node-unit.txt`), `logs/b1-metrics-sweep.txt`, `building_view_tower_bounds_draw_calls_and_coalesces_updates` (`logs/b1-browser.txt`, PASS) | PASS |
| Item 5b: Coalesced input/DOM/diagnostics; on-demand snapshots; cached DOM index | Pan/zoom drag, 20-desk burst, full resync, quiet reduced-motion frames | No `data-dw-building-state` attribute in DOM; diagnostics published only on explicit demand; 20-desk burst & continuous drag clean; DOM cache invalidated on morph | `building_view_csp_models_navigation_lift_selection_and_refresh`, `building_view_tower_bounds_draw_calls_and_coalesces_updates` (`logs/b1-browser.txt`, PASS) | PASS |
| Item 6a: Single pure `layout.js` helper, obstacle-aware pathfinding, wanderer picking/separation | `assets/building/layout.js` + `building-pathfinding.test.mjs` + `departments-browser.mjs` | All 144 office seats (server slots 0–3 north & south) and 18 lobby seats route to all 3 wander targets with obstacle clearance >= 0.1m (blocked cell returns null); picking moving wanderer selects agent; work recalls wanderer home | `building-pathfinding.test.mjs` (8/8 PASS, `logs/b1-node-unit.txt`) + `building_view_wanderer_pick_and_recall_on_work` (`logs/b1-browser.txt`, PASS) | PASS |

### Batch 1 (`IMP3D-B1-R1`) Check Summary & Evidence Manifest

- **Manifest:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B1-R1.evidence.json`
- **Coordination extract:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B1-R1.coordination.md` (rev 1, no active notices)
- `cargo fmt --all -- --check` & `git diff HEAD --check`: PASS
- `node --test scripts/tests/building-scene-geometry.test.mjs scripts/tests/building-pathfinding.test.mjs`: 12/12 PASS (`logs/b1-node-unit.txt`)
- `python3 scripts/tests/check-runner.py`: 10/10 PASS (`logs/b1-check-runner.txt`)
- `cargo test --locked --offline --lib building_assets`: 2/2 PASS (`logs/b1-rust-assets.txt`)
- `probe-flicker.mjs` (Playwright Chromium `140.0.7339.186` & Chrome `159.0.8154.113`): 0/200 pan switches, 0/200 zoom switches, `builds: 1` (`logs/b1-flicker-probe.txt`)
- Multi-theme/DPR sweep & dense-floor draw-call metrics (Chrome `159.0.8154.113`): 0/200 switches across light/dark x DPR 1/2; dense 144-seat floor dropped from 1,472 calls / 517,508 triangles (Floor) to 42 calls / 3,190 triangles (Tower) (`logs/b1-metrics-sweep.txt`)
- `node --test --test-name-pattern=building scripts/tests/departments-browser.mjs` (isolated freshly migrated PostgreSQL DB + fresh browser fixture export): 22/22 PASS (`logs/b1-browser.txt`)

### Batch 1 (`IMP3D-B1-R2`) Correction Delta & Evidence Manifest

- **Resolved findings:** `IMP3D-B1-R1-F1` (added `graphicsGen` guard invalidated in `disposeGraphics()` for `preloadModels` progress callbacks; deferred `stage.replaceChildren(canvas)` until after `new THREE.WebGLRenderer(...)` succeeds and cleaned empty `stage` on partial init failure while preserving `existingCanvas` during restore; added deterministic context-loss-during-model-loading browser test in `building_view_webgl_recovery_and_incremental_model_loading`), `IMP3D-B1-R1-S1` (removed unused `host.fitBuildingTower`, simplified `officePersonCoords` in `assets/building/layout.js`).
- **Manifest:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B1-R2.evidence.json` (digest `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`)
- **Coordination extract:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B1-R2.coordination.md` (rev 1, no active notices)
- **Expanded metrics (`logs/b1-r2-metrics-sweep.txt`):** Chrome `159.0.8154.113` on `ANGLE (Apple, ANGLE Metal Renderer: Apple M2 Max)` — dense 144-seat floor: Floor cutaway `1,472` calls / `517,508` tris / `mixerTicksDelta: 10` / `avgFrameMs: 16.18` -> Tower `42` calls / `3,190` tris / `mixerTicksDelta: 0` / `avgFrameMs: 14.46` (`interiorVisible: false`); 0/200 pan & zoom switches across light/dark x DPR 1/2.
- **Browser suite (`logs/b1-r2-browser.txt`):** 22/22 PASS (including context-loss-during-loading check).
- **Node unit (`logs/b1-r2-node-unit.txt`):** 12/12 PASS.
- **Rust `building_assets` (`logs/b1-r2-rust-assets.txt`):** 2/2 PASS.
- **Acceptance:** Batch 1 (`IMP3D-B1`) **accepted in phase** on 2026-12-28 (digest `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017` re-verified by root; `IMP3D-B1-R2` PASS; coordination rev 1 unchanged; real Departments page multi-theme/DPR sweep deferred cleanly to final release gate).

---

## Batch 2 (`IMP3D-B2`) — Architecture Gate `IMP3D-B2-G1` (Revision 1)

Covers Plan Items 2 (Structural HTML Sync), 6b (Errand Origin Semantics & Wire Cleanup), and 7 (Internally Consistent Work Reading).

### Decision `IMP3D-B2-G1-D1`: Single Consistent Work Snapshot Port (`BuildingReads::building_work_snapshot`)
- **Decision:** Replace the two split `BuildingReads` work methods (`building_open_work` and `building_open_work_by_floor`) with one port method:
  ```rust
  pub struct BuildingWorkSnapshot {
      pub floor_work: BuildingOpenWork,
      pub counts: OpenWorkCounts,
  }
  async fn building_work_snapshot(
      &self,
      company: CompanyId,
      open_floor_desks: &[Uuid],
      summary_placements: &[DeskPlacement],
  ) -> AppResult<BuildingWorkSnapshot>;
  ```
- **Invariants:**
  1. `PostgresPersistence::building_work_snapshot` executes `BUILDING_OPEN_RUN_COUNTS_SQL`, `BUILDING_ACTIVE_SEATS_SQL`, `BUILDING_ERRAND_ORIGINS_SQL` (over `open_floor_desks`), and `BUILDING_OPEN_WORK_BY_FLOOR_SQL` (over `summary_placements`) inside a single short PostgreSQL transaction with `SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY` and commits immediately before returning.
  2. When both inputs are empty, it returns `BuildingWorkSnapshot::default()` without acquiring a connection.
  3. `DepartmentWorkspace::building` passes `open_floor_desks = open floor inspectable desks` and `summary_placements = all building inspectable placements`.
  4. `DepartmentWorkspace::building_floor_work` passes `open_floor_desks = open floor inspectable desks` (including undrawn inspectable desks on that floor) and `summary_placements = open floor inspectable desks` — ordinary wakes NEVER query other floors or structural tables.
  5. No transaction is ever held while awaiting SSE events, debouncing, or writing frames.
- **Failure modes:** Read-only repeatable-read queries cannot cause serialization aborts on writers and release their connection on `Err` drop or `commit()`. Scope revocation (`team_scope`) and the 20-desk `FLOOR_RESYNC_AFTER` full-read fallback remain unchanged.
- **Affected contracts:** `BuildingReads` trait (`src/application/ports/building.rs`), `PostgresPersistence` (`src/adapters/persistence/building.rs`), `DepartmentWorkspace::building` & `building_floor_work` (`src/application/department_workspace/building.rs`), `RecordingBuildingReads` & `building_stream_wake_reads_only_the_floors_work_and_records_the_refresh` (`src/adapters/http/routes/building_events_tests.rs` — assert single `building_work_snapshot` call scoped to floor desks). `BUILDING_*_SQL` constants remain unchanged so `dump_run_list_query_shapes` stays valid.

### Decision `IMP3D-B2-G1-D2`: Honest Errand Origin Semantics & Duplicate Wire Field Removal
- **Decision:**
  1. Remove the duplicate top-level `origin_desks: Vec<Uuid>` field from `BuildingDeskEvent` (`src/adapters/http/routes/building_events.rs:90-98,203-229`) since `BuildingDeskEvent.work.origin_desks` already carries the exact list. Remove the JS `payload.origin_desks ||` fallback in `assets/building/building-view.js` in the same change.
  2. Treat errand animations as a hint of increased work rather than inventing run identity from aggregate counts:
     - Only live incremental `desk` events spawn errands (initial connects, reconnects, and full `floor` resyncs via `applyInPlace` / `replaceDocument` suppress errands so retries and resyncs never replay old errands).
     - On a live `desk` event where `nextOpenTotal > prevOpenTotal`:
       - Deduplicate drawn same-floor origin offices different from the target office from `payload.work.origin_desks`.
       - Use that origin office **only** when `prevOpenTotal === 0 && nextOpenTotal === 1 && uniqueOriginUnits.length === 1` (unambiguous single new run from one drawn origin office).
       - In all ambiguous increases (`prevOpenTotal > 0`, `nextOpenTotal - prevOpenTotal > 1`, multiple origin offices, or zero drawn origins), spawn from the **lift** (`originUnitId = null`).
     - When `nextOpenTotal <= prevOpenTotal` (including same-count replacement), spawn no errand.
  3. Reduced motion continues to flash the receiving desk mark without spawning moving figures (on live increases only, not resyncs).
- **Invariants:** Never attributes an unrelated new run to an older open parent run; never replays errands across SSE reconnects or `floor` resyncs; wire format has a single `work.origin_desks` field.
- **Affected contracts:** `BuildingDeskEvent` JSON shape (`src/adapters/http/routes/building_events.rs`, `building_events_tests.rs`), `assets/building/building-view.js` (`applyDeskEvent`, `applyInPlace`, `spawnErrand`), `scripts/tests/departments-browser.mjs`. (`structureKey` and `DeskWork` are unchanged, so server/client `structureKey` byte-for-byte parity is preserved.)

### Decision `IMP3D-B2-G1-D3`: Confirmed Structural HTML Sync Protocol (`workspace.js` <-> `building-view.js`)
- **Decision:** Replace fire-and-forget `refreshedFor` consumption with explicit requested-vs-applied tracking and workspace acknowledgement:
  1. `building-view.js` tracks:
     - `pageKey`: structure key of the last **applied** page document (`#dw-building-data` from mount or `update(nextHost)`).
     - `requestedStructure`: `{ key, requestId }` currently in flight or deferred.
     - `appliedDisagreeingKey`: set **only** when `workspace.js` confirms `outcome === 'applied'` and the newly applied `pageKey` still differs from `heldKey` (retaining the loop guard for a genuine stable page/stream mismatch without consuming keys on deferral, supersession, or failure).
     - Bounded retry state (`structureRetryTimer`, `structureRetryAttempt`, max 3 retries at `1000ms, 2000ms, 4000ms`) cleared on `applied`, matching `pageKey`, floor/navigation change, or `stop()`.
  2. `building-view.js` dispatches `dw:building-structure` with `detail: { key, floor, requestId }`.
  3. `workspace.js` tracks `dw.pendingStructure = { host, key, floor, requestId }` (coalescing to the latest pending change for the same host and floor) and dispatches `dw:building-structure-ack` on `host` with `{ requestId, key, outcome: 'applied' | 'deferred' | 'superseded' | 'failed' }`:
     - If `dw.busy || dw.searchPending || dw.pendingSections > 0`, `workspace.js` holds `dw.pendingStructure` and acknowledges `deferred`.
     - If a `refresh('structure')` response arrives while `dw.pendingSections > 0 || info.sectionGeneration !== dw.sectionGeneration`, `workspace.js` preserves/re-queues `dw.pendingStructure` (latest wins) and acknowledges `deferred` instead of silently dropping it.
     - In `htmx:afterRequest`, whenever `pendingSections` reaches `0` (or the active workspace request ends) and `dw.pendingStructure && !dw.busy && !dw.searchPending`, `workspace.js` immediately drains `dw.pendingStructure` with a fresh `refresh('structure')` — even if no further SSE frames arrive.
     - On navigation (`kind === 'navigate'` or `history` changing URL/floor), `workspace.js` discards any stale `dw.pendingStructure` from the previous generation and acknowledges `superseded`.
     - On non-2xx / status-0 / invalid response, `workspace.js` preserves visible error status and `[data-dw-retry]` button and acknowledges `failed`.
     - On successful morph + `observe()` (`dw.building.update(host)`), `workspace.js` acknowledges `applied`.
  4. When `update(nextHost)` applies morphed HTML while live, `syncFloorDom(state.doc)` preserves newer live work on surviving desks/seats and clears obsolete badges/active-seat indicators/lift counts immediately when the projection loses them.
  5. Same-URL stream reconnect continues to keep the shell's "Live updates paused" notice until the new `EventSource` opens (preserving Mac02's trail learning).
- **Failure modes:**
  - Section request overlapping structural read -> deferred and drained automatically on section completion.
  - 503 failure -> error status + Retry button stay visible; bounded retry (max 3 attempts) recovers automatically when server heals; manual Retry also works; navigation cancels pending retry.
  - Rapid `A -> B -> A -> B` -> coalesces to latest pending structure key for same host/floor; returning to `A` cancels pending refresh if `A === pageKey`, then `B` requests cleanly again.
  - **Genuine stable mismatch (server HTML keeps returning `A` while stream sends `B`)** -> after `applied` with `pageKey === A !== B`, `appliedDisagreeingKey = B` prevents any refresh loop.

### Architecture Gate `IMP3D-B2-G1` — Revision 2 (resolves `IMP3D-B2-G1-F1` & `IMP3D-B2-G1-F2`)
Preserves Revision 1 above and amends `D1`, `D2`, and `D3` as follows:
- **`D1` amendment:** Inside `PostgresPersistence::building_work_snapshot`, run the 3 floor queries (`BUILDING_OPEN_RUN_COUNTS_SQL`, `BUILDING_ACTIVE_SEATS_SQL`, `BUILDING_ERRAND_ORIGINS_SQL`) only when `!open_floor_desks.is_empty()`, and run `BUILDING_OPEN_WORK_BY_FLOOR_SQL` only when `!summary_placements.is_empty()`, all inside the same `REPEATABLE READ READ ONLY` transaction when either input is non-empty.
- **`D2` amendment:** Treat origin selection as unambiguous only when `prevOpenTotal === 0 && nextOpenTotal === 1` AND `rawOtherOrigins.length === 1` (distinct origin desks != target desk) AND that single origin desk is drawn in another office on the open floor (`uniqueOriginUnits.length === 1`); otherwise (including when an undrawn origin desk exists alongside a drawn one) spawn from the lift (`originUnitId = null`).
- **`D3` amendment (resolves `IMP3D-B2-G1-F1` & `IMP3D-B2-G1-F2`):**
  1. `preserveControls` in `workspace.js` explicitly includes `info.kind === 'structure'`:
     `const preserveControls = info.kind === 'poll' || info.kind === 'refresh' || info.kind === 'structure';`
  2. `observe()` (which calls `dw.building.update(host)` and updates `pageKey`) runs **before** `workspace.js` dispatches `dw:building-structure-ack` with `outcome: 'applied'`.
  3. Navigation handling distinguishes same-host/same-floor selection changes from floor/view/host changes:
     - When a navigation changes floor (`nextHost.dataset.dwFloor !== pending.floor`), leaves Building view (`!nextHost`), replaces the host element (`nextHost !== pending.host`), or changes company, `workspace.js` discards `dw.pendingStructure` and dispatches `outcome: 'superseded'` (on the old host if still connected; `building-view.js` also cancels any retry/pending request on floor change or `stop()`).
     - When a same-floor navigation (e.g., selecting another office `department_id` on the same floor, as in `B-g` `building_view_structure_refresh_waits_for_a_navigation`) finishes: `morph()` + `observe()` runs first; if the newly applied page already satisfies `pendingStructure.key` (verified via `dw.building.getPageStructureKey?.() === pending.key`), `workspace.js` clears `pendingStructure` and acks `applied`; otherwise `dw.pendingStructure` stays queued and drains once against the newly navigated URL in `htmx:afterRequest`!
     - If a `refresh('structure')` is superseded mid-flight by a newer `kind === 'navigate'` (making `info.generation !== dw.generation`), `workspace.js` preserves `info.structureMeta` in `dw.pendingStructure` (unless a newer `pendingStructure` replaced it) so the same-floor rule above decides on navigation completion whether to drain or supersede it; if the newer request is a non-structure `refresh`/`poll` on the same floor that applies a page matching `key`, it clears as `applied`.
  4. Loop-guard reset (`IMP3D-B2-G1-F2`): whenever `heldKey === pageKey` (whether `pageKey` updated from a page morph or the stream returned to match `pageKey`, e.g. `A -> B -> A`), `building-view.js` clears `appliedDisagreeingKey = null`, `requestedStructure = null`, and any `structureRetryTimer`/`structureRetryAttempt`, so a subsequent `A -> B` transition requests cleanly again. Also on `A -> B -> A -> B`, if `A` arrives while `B` is in flight/retrying, returning to `A === pageKey` cancels the pending retry and clears `appliedDisagreeingKey`.

### Inventories behind universal claims (`IMP3D-B2`)

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every `BuildingReads` implementation and caller is updated for `building_work_snapshot` | `trail grep "BuildingReads" --in src/` + `trail grep "building_open_work" --in src/` | `src/application/ports/building.rs`, `src/adapters/persistence/building.rs`, `src/application/department_workspace/building.rs`, `src/adapters/http/routes/building_events_tests.rs`, `src/adapters/persistence/workflow/department_workspace_building_tests.rs` | Replace split work methods with `building_work_snapshot` on trait + both impls (`PostgresPersistence`, `RecordingBuildingReads`) + both workspace callers (`building`, `building_floor_work`); update call-name assertion in `building_events_tests.rs`. |
| Every producer and consumer of `BuildingDeskEvent.origin_desks` is updated together | `trail grep "origin_desks"` | `src/adapters/http/routes/building_events.rs:95,216`, `assets/building/building-view.js:911,967`, `scripts/tests/departments-browser.mjs` (lines 955, 973, 990, 1070, 1128), `DeskWork.origin_desks` (kept) | Remove top-level `origin_desks` from `BuildingDeskEvent` struct & constructor, remove JS `payload.origin_desks \|\|` fallback, update browser test event builders to rely on `work.origin_desks` only. |
| Every `dw:building-structure` producer and listener uses the new ack/deferral protocol | `trail grep "building-structure"` + `grep -rn "building-structure" src/ assets/ scripts/` | `assets/building/building-view.js`, `src/adapters/http/pages/department_workspace/workspace.js` | Add `{ key, floor, requestId }` payload and `dw:building-structure-ack` listener on `host` in `building-view.js`, handled cleanly by `workspace.js` in both canvas and list-only modes. |

### Risk prompts (`IMP3D-B2`)

- **Production reach:** `DepartmentWorkspace::building` serves `/ui/departments?view=building`; `DepartmentWorkspace::building_floor_work` serves `/ui/departments/building/events` SSE wakes; `workspace.js` and `building-view.js` run on the real Departments workspace page.
- **Trust:** `team_scope` and `inspectable_desks` / `inspectable_placements` authorization filtering remain identical; `building_work_snapshot` only queries caller-authorized `company` + `open_floor_desks` + `summary_placements`.
- **Provider contract:** PostgreSQL `SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY` guarantees a single MVCC snapshot across all SELECT statements in the transaction (PostgreSQL docs: Transaction Isolation — Repeatable Read Isolation Level).
- **State:** Non-terminal `pendingStructure` exits via `applied`, `superseded` (navigation/floor switch/stop), or bounded retry exhaustion (leaving Retry button visible). `appliedDisagreeingKey` resets whenever `pageKey` changes or floor changes.
- **Bounds:** Structural retry bounded to 3 attempts (`1s, 2s, 4s`); `FLOOR_RESYNC_AFTER = 20`; `MOVING_FIGURE_LIMIT = 40`; `REPEATABLE READ` tx executes at most 4 index-backed queries and commits immediately.
- **Concurrency:** Competing PostgreSQL writers starting/finishing runs while `building_work_snapshot`, `DepartmentWorkspace::building`, and `building_events` stream read concurrently; controlled transition between `BUILDING_OPEN_RUN_COUNTS_SQL` and `BUILDING_ACTIVE_SEATS_SQL` tests isolation directly. Browser section requests competing with structural refresh requests are serialized via `pendingSections` + `sectionGeneration` deferral and drain.
- **Secrets:** None introduced.
- **Copy:** Retry error notice ("Could not refresh. Showing the last successful reading.") and shell "Live updates paused" / "Live updates restored." copy continue to reflect enforced invariants.

### Acceptance mapping (`IMP3D-B2`)

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| Item 2a: Structural changes update real HTML (desks added/removed, names, selection, inspector) | `departments-browser.mjs`: stream emits desk addition/removal/rename + server HTML returns updated markup | Assert actual DOM desk addition/removal, updated names, preserved selection & inspector HTML (in both canvas & list-only WebGL-disabled modes) | `building_view_structural_sync_updates_html_drains_section_overlap_and_recovers_canvas` & `_list` (`logs/b2-browser-full.txt`, PASS) | PASS |
| Item 2b: Deferred section overlap drains automatically without another SSE frame | `departments-browser.mjs`: hold a structural read while a real `[data-dw-section]` (`hx-sync="unset"`) request overlaps it, let structural read return during section, release section & send NO new SSE frame | Overlapping structural read is deferred (not applied during section), drains automatically when section finishes, and updates desk/inspector HTML without any further SSE event | `building_view_structural_sync_updates_html_drains_section_overlap_and_recovers_canvas` & `_list` (`logs/b2-browser-full.txt`, PASS) | PASS |
| Item 2c: 503 failure keeps retry UI & recovers via bounded retry; `A -> B -> A -> B`; navigation during retry; stable mismatch settles without loop | `departments-browser.mjs` with `page.clock` (`fastForward(35000)` + individual retry clock advances) | 503 keeps Retry visible & recovers when 200 resumes; `A -> B -> A -> B` applies final `B`; navigation cancels retry; stable mismatch settles after 1 applied read without looping; same-URL paused notice preserved until replacement stream opens | `building_view_structural_sync_updates_html_drains_section_overlap_and_recovers_*`, `building_view_disagreeing_page_and_stream_settle_once_*`, `building_view_reconnects_a_closed_stream_with_backoff` (`logs/b2-browser-full.txt`, 40/40 PASS) | PASS |
| Item 6b: Honest errand origin selection, no resync replay, duplicate wire field removed | `building_events_tests.rs` + `building-pathfinding.test.mjs` + `departments-browser.mjs` | Single new run from 1 origin uses origin office; existing parent + unrelated increase uses lift; multiple origins / undrawn origin use lift; same-count replacement spawns no errand; retries & full `floor` resyncs replay 0 errands; `BuildingDeskEvent` omits top-level `origin_desks`; reduced motion flashes on live increase only | `errand_origin_selection_uses_lift_for_ambiguous_increases_and_skips_same_count` (`logs/b2-node-unit.txt`), `building_stream_wake_reads_only_the_floors_work_and_records_the_refresh` (`logs/b2-rust-events.txt`), `building_view_errand_origins_and_no_resync_replay` (`logs/b2-browser-full.txt`, PASS) | PASS |
| Item 7a: Deterministic failing replay (unisolated) vs consistent `REPEATABLE READ` snapshot (production) | `src/adapters/persistence/workflow/department_workspace_building_tests.rs` | Controlled run transition between count query and active-seat query yields mixed state without tx, and consistent single-snapshot state inside `building_work_snapshot` | `building_work_snapshot_is_consistent_when_a_run_completes_between_reads` (`logs/b2-rust-building.txt`, 13/13 PASS) | PASS |
| Item 7b: Competing writers on real page + SSE stream; convergence, revocation, 20-desk cutoff, no building-wide query on wakes | `building_events_tests.rs` + `department_workspace_building_tests.rs` | Concurrent writers starting/finishing runs while reading page & consuming stream never emit mixed `(desk_work, active_seats, floor_counts)` frame for a known run/agent; converges to fresh read; revocation & 20-desk cutoff pass; ordinary wake calls only `building_work_snapshot` scoped to open floor `[1]` | `building_stream_and_page_stay_internally_consistent_under_competing_writers` + all 13 `building_events` tests (`logs/b2-rust-events.txt`, 13/13 PASS) + `logs/b2-sqlx-check.txt` PASS | PASS |
| Item 1b real-page sweep: real Departments page multi-theme/DPR/normal-motion/pinch/dense-floor/Tower sweep | Chrome `159.0.8154.113` on real exported `/ui/departments?view=building&floor=1` (8 offices) | 0 rebuilds during drag/scroll/pinch/Tower transitions (`buildsBefore: 1, buildsAfter: 1`), `towerCalls: 42`, `errors: 0` across light/dark x DPR 1/2 x reduced/normal motion | `logs/b2-real-page-sweep.txt` (PASS) | PASS |
| Final release gate: `./scripts/check.sh` / full repository gates | Full repository verification script & core gates (`logs/final-gates.txt`, `logs/final-check-sh.txt`) | Every affected gate passes (fmt, whitespace, CSS, all 9 frontend suites, `check-runner.py`, boundary/docs checks, offline `cargo check`, `clippy -D warnings`, fresh DB migrations, `sqlx prepare --check`, `source_modules`, DB-backed `department_workspace` + `building_events` + `building_assets`, 40/40 `departments-browser.mjs`, `lease-budget`, `blueprint-hold-budget`, and 6,463/6,470 Rust tests passing at 2 MiB stack with 0 stack overflows). Unrelated/environment gates recorded separately (`cloudroom-plugin` hang, missing `rg`, archived `11A-P02-clippy.txt` hash mismatch, 7 unrelated `local_agent_tests`/timeout failures in full stack-budget run, and independent Docker/service gates not executed). | `logs/final-gates.txt`, `logs/final-check-sh.txt` | PASS (affected scope); unrelated/unavailable gates reported separately |

### Batch 2 (`IMP3D-B2-R1`) Check Summary & Evidence Manifest

- **Manifest:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B2-R1.evidence.json` (digest `940f24d5267d0494d8ffd1fc7b00f758c83e2c6fc48aff5956ee4949f8d63af2`)
- **Coordination extract:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B2-R1.coordination.md` (rev 1, no active notices)
- `cargo fmt --all -- --check` & `git diff HEAD --check`: PASS
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS (`logs/b2-sqlx-check.txt`)
- `node --test scripts/tests/building-pathfinding.test.mjs scripts/tests/building-scene-geometry.test.mjs`: 13/13 PASS (`logs/b2-node-unit.txt`)
- `cargo test --locked --offline --lib building_events`: 13/13 PASS (`logs/b2-rust-events.txt`)
- `cargo test --locked --offline --lib building_tests`: 13/13 PASS (`logs/b2-rust-building.txt`)
- `cargo test --locked --offline --lib department_workspace_building`: 3/3 PASS (`logs/b2-rust-dw-building.txt`)
- `cargo test --locked --offline --lib building_assets`: 2/2 PASS (`logs/b2-rust-assets.txt`)
- `node --test scripts/tests/departments-browser.mjs` (full suite: Map, Directory, Section nav, Building): 40/40 PASS (`logs/b2-browser-full.txt`)
- Real Departments page sweep (Chrome 159, light/dark x DPR 1/2 x reduced/normal motion, pinch, 8-office dense floor, Tower): PASS (`logs/b2-real-page-sweep.txt`)

### Batch 2 (`IMP3D-B2-R2`) Correction Delta & Evidence Manifest

- **Resolved findings:** `IMP3D-B2-R1-F1` — tracked `dw.activeXhr` and `dw.activeStructure` plus an `abortedRequests` WeakSet and capture-phase `htmx:abort` listener in `src/adapters/http/pages/department_workspace/workspace.js` so `hx-sync="#department-workspace:replace"` aborts promote the in-flight structural refresh to `dw.pendingStructure` (with `'deferred'` ack and no false failure) and drain onto the navigated URL after a same-floor navigation finishes (or supersede on floor/view change); added deterministic same-floor navigation abort regression case (`2b`) in `scripts/tests/departments-browser.mjs` for both canvas and list-only modes.
- **Manifest:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B2-R2.evidence.json` (digest `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28`)
- **Coordination extract:** `plan/improve-3d/phases/improve-3d/docs/logs/IMP3D-B2-R2.coordination.md` (rev 1, no active notices)
- **Full browser suite (`logs/b2-r2-browser-full.txt`):** 40/40 PASS (including `2b` same-floor navigation abort in canvas and list-only modes).
- **Acceptance:** Batch 2 (`IMP3D-B2`) **accepted in phase** on 2026-12-28 (digest `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28` re-verified by root; `IMP3D-B2-R2` PASS, `IMP3D-B2-R2-N1`; coordination rev 1 unchanged; Reviewer B terminated at phase completion).

### Final Repository Verification Gate Summary (`logs/final-gates.txt`, `logs/final-check-sh.txt`)

- **PASS:**
  - `Runner test coverage` (`python3 scripts/tests/check-runner.py`): PASS
  - `Generated CSS is current`: PASS
  - `Frontend protocols` (all 9 suites including `building-pathfinding.test.mjs` and `building-scene-geometry.test.mjs`): PASS
  - `Formatting` (`cargo fmt --all -- --check`) & `Patch whitespace` (`git diff HEAD --check`): PASS
  - `Workflow sample boundary` & `Integration boundary & docs`: PASS
  - `Offline compilation` (`cargo check --locked --offline --all-targets`) & `Clippy` (`-D warnings`): PASS
  - `Migrations` (fresh isolated DB) & `SQLx metadata matches migrated schema` (`cargo sqlx prepare --check -- --all-targets`): PASS
  - `source_modules test`: PASS
  - `Database-backed Rust building & workspace tests` (`department_workspace`, `building_events`, `building_assets`): PASS
  - `Export department browser fixtures` & `Departments browser protocols` (`40/40` tests): PASS
  - `Lease budget` & `Blueprint hold budget`: PASS
- **Confirmed unrelated / environment failures (left untouched, reported separately):**
  - `Local-agent plugin tests and guards` (`./scripts/check.sh` Gate #2, `logs/final-check-sh.txt`): hung inside unrelated `integrations/cloudroom-plugin/test/run.mjs` after 3 `bundle-transport.test.ts` TLS failures; cancelled so remaining gates could run.
  - `Transport abstraction boundary`: environment lacks `rg` (`ripgrep (rg) is required`).
  - `Workflow evidence validator & retained manifests`: all 12 validator unit tests and all 4 `IMP3D-*` manifests passed; failed only on unrelated pre-existing archived file `plan/.archive/departments/11-access-rules/phases/p02/docs/logs/11A-P02-clippy.txt` hash mismatch.
  - `Stack budget` (`scripts/stack-budget.sh --offline`): 6,463/6,470 tests passed at stock 2 MiB stack with **zero stack overflows** (`tests failed for a reason unrelated to the stack budget`); the 7 failures were 6 unrelated `local_agent_tests` (`cloudroom_e2e_*` / `cloudroom_lifecycle_real_server_plugin_retention_*`) and 1 `workflow_cutover_reviewed_email_delivers_exact_accepted_artifact` `DatabaseTimeout` under parallel load.
  - `Trail learnings check`: 5 purely lexical false-positive overlaps on untouched/honored learnings (same-URL paused notice, `page.clock.fastForward(35000)`, flicker probe); no actual conflicts.
  - **Not exercised:** independent Docker/service gates in `check.sh` (`Knowledge/Memory/Attribution` container images and `Doop` service gate), plus non-Departments browser suites outside `departments-browser.mjs`.

### Contract impact (`IMP3D-B1`)

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| New browser ES module `/assets/building/layout.js` | `building_assets.rs` (route + shared fingerprint), `scene-kit.js`, `building-view.js`, `building-pathfinding.test.mjs`, `departments-browser.mjs` (test route mock!) | Must be served with `IMMUTABLE_CACHE`, included in `BUILDING_VIEW_JS_URL` fingerprint, imported with forwarded `?v=` query string, and allowed in `departments-browser.mjs` and `probe-flicker.mjs` local asset routes | `cargo test --locked --offline --lib building_assets`, `departments-browser.mjs`, `probe-flicker.mjs` |
| Diagnostic state contract (`data-dw-building-state` -> on-demand `getState()` / `host.getBuildingDiagnostics()`) | `building-view.js`, `workspace.js` (morph `keepAttr`), `departments-browser.mjs`, `probe-flicker.mjs` | Migrate `departments-browser.mjs` in the same change; preserve `view.getState()` for `probe-flicker.mjs`; keep `<output data-dw-building-range>` and ARIA live in DOM | `departments-browser.mjs`, `probe-flicker.mjs` |
| Scene geometry elevations (`scene-kit.js` + `layout.js`) | `scene-kit.js`, `probe-flicker.mjs` (control slab selector!), `building-scene-geometry.test.mjs` | Keep hit targets aligned with desks/seats/offices; document any control selector change for `probe-flicker.mjs` | `building-scene-geometry.test.mjs`, `probe-flicker.mjs`, `departments-browser.mjs` |
| Floor grid & pathfinding (`layout.js` re-exported from `building-view.js`) | `building-view.js`, `scripts/tests/building-pathfinding.test.mjs` | Keep exported symbols (`CELL_KIND`, `MOVING_FIGURE_LIMIT`, `buildFloorGrid`, `planErrandPath`, `planHallwayPath`, `planWanderPath`, `worldToCell`, `cellToWorld`, etc.) working while adding obstacle footprints and server slot 0–3 coverage | `building-pathfinding.test.mjs` |
