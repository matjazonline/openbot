# Review Record: `improve-3d`

- **Plan:** `/Users/mac02/dev/openbot/plan/improve-3d/README.md`
- **Phase ID:** `improve-3d`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Coordination:** `/Users/mac02/dev/openbot/plan/improve-3d/COORDINATION.md`
- **Reviewer selection:** `agy usage --json` (2026-12-28T00:08+01:00) reported `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-28T08:52:50Z`), `3p-5h` = `disabled`. Using pre-authorized fallback Gemini 4 Neon (High) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`).

## Rounds

| Round ID | Date | Stage | Reviewer Model | Base / HEAD / Digest | Verdict | Note / Finding IDs |
| --- | --- | --- | --- | --- | --- | --- |
| `IMP3D-B1-R1` | 2026-12-28 | batch review | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `ed291f7d2596bce87afc8844c8850859b8edc87a11ddf138de07821651b6fca8` | CHANGES_REQUESTED | `IMP3D-B1-R1-N1`, `IMP3D-B1-R1-F1`, `IMP3D-B1-R1-S1` |
| `IMP3D-B1-R2` | 2026-12-28 | correction recheck | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017` | PASS | `IMP3D-B1-R2-N1`, `IMP3D-B1-R1-F1` (resolved), `IMP3D-B1-R1-S1` (resolved) |
| `IMP3D-B2-G1` | 2026-12-28 | architecture gate | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017` | CHANGES_REQUESTED | `IMP3D-B2-G1-N1`, `IMP3D-B2-G1-F1`, `IMP3D-B2-G1-F2` |
| `IMP3D-B2-G1-R2` | 2026-12-28 | architecture gate | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017` | PASS | `IMP3D-B2-G1-R2-N1`, `IMP3D-B2-G1-F1` (resolved), `IMP3D-B2-G1-F2` (resolved) |
| `IMP3D-B2-R1` | 2026-12-28 | batch review | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `940f24d5267d0494d8ffd1fc7b00f758c83e2c6fc48aff5956ee4949f8d63af2` | CHANGES_REQUESTED | `IMP3D-B2-R1-N1`, `IMP3D-B2-R1-F1` |
| `IMP3D-B2-R2` | 2026-12-28 | correction recheck | Gemini 4 Neon (High) | `524335bc` / `524335bc` / `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28` | PASS | `IMP3D-B2-R2-N1`, `IMP3D-B2-R1-F1` (resolved) |

## Notes

### `IMP3D-B1-R1-N1`
- **Identity & freshness:** Verified branch `main`, review base/HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, snapshot digest `ed291f7d2596bce87afc8844c8850859b8edc87a11ddf138de07821651b6fca8` (exclusions `plan/improve-3d/phases/improve-3d/docs`, `plan/improve-3d/COORDINATION.md`), and evidence manifest `logs/IMP3D-B1-R1.evidence.json` (6 retained checks valid). Coordination `plan/improve-3d/COORDINATION.md` is at rev `1` matching `logs/IMP3D-B1-R1.coordination.md` with no active notices.
- **Inspected:** Full Batch 1 diff across `assets/building/layout.js`, `assets/building/scene-kit.js`, `assets/building/building-view.js`, `src/adapters/http/routes/building_assets.rs`, `src/adapters/http/pages/department_workspace/workspace.js`, `scripts/tests/building-scene-geometry.test.mjs`, `scripts/tests/building-pathfinding.test.mjs`, `scripts/tests/departments-browser.mjs`, `scripts/check.sh`, and `.github/workflows/ci.yml`, plus callers in `src/adapters/http/pages/department_workspace/building.rs` and `assets/app.css.in`.
- **Executed independently:** `node --test scripts/tests/building-scene-geometry.test.mjs scripts/tests/building-pathfinding.test.mjs` (12/12 PASS), `python3 scripts/tests/check-runner.py` (10/10 PASS), `cargo test --locked --offline --lib building_assets` (2/2 PASS, `logs/review-b1-r1-rust-assets.txt`), `node plan/improve-3d/probe-flicker.mjs` (Chromium 140: 0/200 pan & zoom switches, `builds: 1`), `git diff HEAD --check` (clean). Browser suite (`logs/b1-browser.txt`, 22/22 PASS) and Chrome 159 sweep (`logs/b1-flicker-probe.txt`, `logs/b1-metrics-sweep.txt`) were inspected from retained evidence.
- **Coverage & gaps (PASS / FAIL / NOT EXERCISED):**
  - **PASS:** Item 1a geometry disjointness & CI registration, Item 1b synthetic flicker probe (Chromium 140 & Chrome 159), Item 4a/4b viewport-aware Fit & Tower hysteresis, Item 5a/5b Tower interior hiding / culling / on-demand diagnostics & DOM coalescing, Item 6a single `layout.js` / obstacle-aware pathfinding / wanderer picking & recall.
  - **FAIL:** Item 3a/3b stale `preloadModels` callback detachment on context loss / partial WebGL init cleanup and deterministic loss-during-loading test (`IMP3D-B1-R1-F1`).
  - **NOT EXERCISED (track for final gate or R2):** Item 1b real Departments page multi-theme/DPR flicker sweep (with normal motion, pinch, dense floor, Tower transitions); Item 5 recorded GPU renderer name, mixer-update counts, and main-thread/frame times in the metrics sweep log (currently `logs/b1-metrics-sweep.txt` records browser version, draw calls, and triangles only).
- **Outcome:** `CHANGES_REQUESTED` — resolve `IMP3D-B1-R1-F1`.

### `IMP3D-B1-R2-N1`
- **Identity & freshness:** Verified branch `main`, review base/HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, snapshot digest `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`, coordination rev `1` (`logs/IMP3D-B1-R2.coordination.md`, no active notices), and evidence manifest `logs/IMP3D-B1-R2.evidence.json` (6/6 retained checks valid).
- **Inspected delta:** `assets/building/building-view.js` (`graphicsGen` generation guard in `disposeGraphics`/`initGraphics`/`preloadModels`, `stage.replaceChildren(canvas)` moved after `WebGLRenderer` construction, orphan cleanup on `!renderer && !keepCanvasForRestore`, removed unused `host.fitBuildingTower`), `assets/building/layout.js` (simplified `officePersonCoords`), `scripts/tests/departments-browser.mjs` (new Case 4 deterministically holding `sofa-9c0e7e.glb` across `webglcontextlost` and `webglcontextrestored`), and `logs/b1-r2-metrics-sweep.txt` (Chrome `159.0.8154.113`, Apple M2 Max ANGLE Metal GPU, `mixerTicksDelta`, `avgFrameMs`/`maxFrameMs`, draw calls/triangles).
- **Executed independently:** `node --test scripts/tests/building-scene-geometry.test.mjs scripts/tests/building-pathfinding.test.mjs` (12/12 PASS), `cargo test --locked --offline --lib building_assets` (2/2 PASS), `git diff HEAD --check` (clean). Browser suite (`logs/b1-r2-browser.txt`, 22/22 PASS) and Chrome 159 metrics sweep (`logs/b1-r2-metrics-sweep.txt`) verified from retained evidence.
- **Coverage & gaps:** `IMP3D-B1-R1-F1` and `IMP3D-B1-R1-S1` resolved. Only `NOT EXERCISED` item remaining from Batch 1 is the real Departments page multi-theme/DPR flicker sweep (Item 1b), explicitly scheduled for the final release gate after Batch 2.
- **Outcome:** `PASS` for Batch 1 (`6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`).

### `IMP3D-B2-G1-N1`
- **Identity & freshness:** Verified branch `main`, base/HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, unchanged Batch 1 digest `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`, and coordination `plan/improve-3d/COORDINATION.md` rev `1` (no active notices).
- **Inspected:** Gate `IMP3D-B2-G1` rev 1 in `TASK.md` (`D1`–`D3`, inventories, risk prompts, acceptance mapping) against `plan/improve-3d/README.md` (Items 2, 6b, 7), `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, and live source (`src/application/ports/building.rs`, `src/adapters/persistence/building.rs`, `src/application/department_workspace/building.rs`, `src/adapters/http/routes/building_events.rs`, `src/adapters/http/pages/department_workspace/workspace.js`, `assets/building/building-view.js`, `scripts/tests/departments-browser.mjs:960-1456`). Independently verified all three inventories with `trail grep`.
- **Assessment by decision:**
  - `IMP3D-B2-G1-D1` (`BuildingReads::building_work_snapshot` with `REPEATABLE READ READ ONLY` tx): Sound; preserves port direction, index-backed SQL constants, and floor-scoped wakes (ensure adapter skips floor queries when `open_floor_desks.is_empty()` while still running summary query when `!summary_placements.is_empty()`).
  - `IMP3D-B2-G1-D2` (Honest errand origin semantics + duplicate `BuildingDeskEvent.origin_desks` removal): Sound; aligns with existing browser tests and plan requirements (optionally also check `rawOtherOrigins.length === 1` alongside `uniqueOriginUnits.length === 1`).
  - `IMP3D-B2-G1-D3` (Confirmed structural HTML sync protocol): Two protocol edge cases need tightening before coding (`IMP3D-B2-G1-F1`, `IMP3D-B2-G1-F2`).
- **Outcome:** `CHANGES_REQUESTED` on `IMP3D-B2-G1` revision 1.

### `IMP3D-B2-G1-R2-N1`
- **Identity & freshness:** Coordination `plan/improve-3d/COORDINATION.md` unchanged at rev `1` (no active notices); worktree unchanged at accepted Batch 1 digest `6e7d13bc5836897240c10b159a192a03fe9c261a29b3a0964bbf1b622b00c017`.
- **Inspected delta:** Revision 2 amendments in `TASK.md:155-171` for `D1`, `D2`, and `D3`.
- **Verification:** `D3` now includes `info.kind === 'structure'` in `preserveControls`, runs `observe()`/`building.update(host)` before dispatching `applied`, distinguishes same-host/same-floor selection navigation (preserving `B-g` and avoiding redundant reads when already satisfied) from cross-floor/cross-view/host-replacing navigation (`superseded`), and resets `appliedDisagreeingKey` / `requestedStructure` / retry state whenever `heldKey === pageKey` (`A -> B -> A -> B`). `D1` and `D2` amendments also incorporated cleanly.
- **Outcome:** `PASS` for `IMP3D-B2-G1` revision 2.

### `IMP3D-B2-R1-N1`
- **Identity & freshness:** Verified branch `main`, base/HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, snapshot digest `940f24d5267d0494d8ffd1fc7b00f758c83e2c6fc48aff5956ee4949f8d63af2`, coordination rev `1` (`logs/IMP3D-B2-R1.coordination.md`, no active notices), and evidence manifest `logs/IMP3D-B2-R1.evidence.json` (8/8 retained checks valid).
- **Inspected:** Full Batch 2 diff across `src/application/ports/building.rs`, `src/adapters/persistence/building.rs`, `src/application/department_workspace/building.rs`, `src/adapters/http/routes/building_events.rs`, `src/adapters/http/routes/building_events_tests.rs`, `src/adapters/persistence/workflow/department_workspace_building_tests.rs`, `src/adapters/http/pages/department_workspace/workspace.js`, `assets/building/building-view.js`, `scripts/tests/building-pathfinding.test.mjs`, and `scripts/tests/departments-browser.mjs`.
- **Executed independently:** `cargo fmt --all -- --check`, `git diff HEAD --check`, `node --test scripts/tests/building-pathfinding.test.mjs scripts/tests/building-scene-geometry.test.mjs` (13/13 PASS), `cargo test --locked --offline --lib building_assets` (2/2 PASS). Retained DB-backed Rust tests (`logs/b2-rust-events.txt` 13/13, `logs/b2-rust-building.txt` 13/13, `logs/b2-rust-dw-building.txt` 3/3), `sqlx prepare --check` (`logs/b2-sqlx-check.txt`), full 40/40 browser suite (`logs/b2-browser-full.txt`), and Chrome 159 real Departments page sweep (`logs/b2-real-page-sweep.txt`) inspected and verified against assertions.
- **Coverage & gaps (PASS / FAIL / NOT EXERCISED):**
  - **PASS:** Item 7 (`BuildingReads::building_work_snapshot` `REPEATABLE READ READ ONLY` tx, deterministic unisolated vs isolated replay, competing writers on real page + SSE stream, floor-scoped wakes), Item 6b (duplicate `BuildingDeskEvent.origin_desks` removed, `selectErrandOrigin` honest lift fallback & same-count skip, zero resync replay), Item 1b real Departments page multi-theme/DPR sweep.
  - **FAIL:** Item 2 structural refresh aborted in flight by a same-floor navigation (`IMP3D-B2-R1-F1`).
  - **NOT EXERCISED:** Final full `./scripts/check.sh` release gate (scheduled after Batch 2 passes).
- **Outcome:** `CHANGES_REQUESTED` — resolve `IMP3D-B2-R1-F1`.

### `IMP3D-B2-R2-N1`
- **Identity & freshness:** Verified branch `main`, base/HEAD `524335bca6dc1622d9de60a35d10f39ebcae50af`, snapshot digest `232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28`, coordination rev `1` (`logs/IMP3D-B2-R2.coordination.md`, no active notices), and evidence manifest `logs/IMP3D-B2-R2.evidence.json` (8/8 retained checks valid).
- **Inspected delta:** `src/adapters/http/pages/department_workspace/workspace.js` (capture-phase `htmx:abort` listener marking `abortedRequests` and promoting `dw.activeStructure` into `dw.pendingStructure` with `'deferred'` ack, plus promotion in `htmx:beforeRequest`/`htmx:afterRequest` and abort-aware `status === 0` handling so an `hx-sync:replace` abort never triggers a false network error or drops `structureMeta`) and `scripts/tests/departments-browser.mjs:1968-1994` (step `2b` regression test holding an in-flight structural refresh, aborting it with a same-floor Suite 1 click returning stale HTML, and verifying automatic drain onto the navigated URL in both canvas and list-only modes).
- **Executed & verified:** `git diff HEAD --check` clean; full 40/40 browser suite verified via `logs/b2-r2-browser-full.txt` (including both `canvas` and `list` variants of step `2b`), reusing unchanged Batch 2 Rust/Node/sweep checks from `IMP3D-B2-R1`.
- **Coverage & gaps:** `IMP3D-B2-R1-F1` resolved. Only remaining `NOT EXERCISED` gate for the phase is the final full `./scripts/check.sh` run.
- **Outcome:** `PASS` for Batch 2 (`232939d72888f4d7dcc09e2528b901f92cf3c1bab2059edde34e9dbc13a73f28`).

## Findings

### `IMP3D-B1-R1-F1`
- **Classification:** Actionable defect · **Severity:** Medium · **Category:** WebGL lifecycle / stale callback & test coverage (Plan Item 3)
- **Evidence (observed vs required):**
  - `assets/building/building-view.js:1265-1297,1445-1452`: `disposeGraphics()` does not invalidate a graphics-lifetime generation token, and `initGraphics()` passes a `preloadModels(...)` progress callback guarded only by `if (state.stopped) return;`. If `webglcontextlost` fires while models are still loading and `webglcontextrestored` calls `initGraphics(canvas)`, two `preloadModels` progress callbacks run concurrently; the disposed callback continues mutating `state.modelsLoaded` and can overwrite the restored attempt's counts/flags (for example, clobbering a retried model's success with stale `failed: 1` / `rigged: false`).
  - `assets/building/building-view.js:1316-1321`: `stage.replaceChildren(canvas)` executes before `new THREE.WebGLRenderer(...)`. If `WebGLRenderer` construction throws (partial initialization failure), `renderer` is still `null`, so `disposeGraphics()` in the `catch` block does not remove the inserted `<canvas>` from `stage`.
  - `scripts/tests/departments-browser.mjs:1478-1585` (`building_view_webgl_recovery_and_incremental_model_loading`): Context loss is dispatched in the `rec` fixture with no held model request, and the delayed-model `mod` fixture never triggers `webglcontextlost` while `sofa-9c0e7e.glb` is held in flight, so context loss during loading is not deterministically exercised.
  - **Required (`plan/improve-3d/README.md:118-127`):** *"On loss or partial initialization failure, cancel frames and detach graphics listeners, observers and stale model callbacks."* and *"Extend the existing WebGL fallback tests with loss during loading, theme change after loss, same-host hide/show, a delayed model and a failed robot request."*
- **Impact:** Context loss during model loading can leave stale `preloadModels` callbacks mutating `state.modelsLoaded` across a restore, and partial `WebGLRenderer` initialization failure can leave an orphan canvas in `stage`.
- **Resolution history:** Open (`IMP3D-B1-R1`) → Resolved (`IMP3D-B1-R2`: `graphicsGen` guards `preloadModels` progress callbacks in `assets/building/building-view.js:256,1330,1364,1520-1524`; `stage.replaceChildren(canvas)` moved after `WebGLRenderer` construction at line `1384` with fallback stage clear at lines `1356-1358`; deterministic held-model context-loss/restore test added in `scripts/tests/departments-browser.mjs:1586-1635` and passed in `logs/b1-r2-browser.txt`).

### `IMP3D-B1-R1-S1`
- **Classification:** Optional suggestion · **Severity:** Low · **Category:** Code hygiene
- **Evidence:**
  - `assets/building/building-view.js:1619,1658`: `host.fitBuildingTower = () => fitCamera({ tower: true })` is attached and deleted on `host` but never called in production or tests (remove it or use it in a browser tall-tower Fit check).
  - `assets/building/layout.js:281-284`: `officePersonCoords` has identical true/false branches in `unit.side === 'south' ? ... : ...`.
- **Resolution history:** Open (`IMP3D-B1-R1`) → Resolved (`IMP3D-B1-R2`: removed unused `host.fitBuildingTower` in `assets/building/building-view.js` and simplified `officePersonCoords` in `assets/building/layout.js:322-326`).

### `IMP3D-B2-G1-F1`
- **Classification:** Actionable gate defect · **Severity:** High · **Category:** Protocol contract conflict (`IMP3D-B2-G1-D3` / Plan Item 2)
- **Evidence (observed vs required):**
  - `TASK.md` (`IMP3D-B2-G1-D3` bullet 3): *"On navigation (`kind === 'navigate'` or `history` changing URL/floor), `workspace.js` discards any stale `dw.pendingStructure` from the previous generation and acknowledges `superseded`."*
  - Existing browser contract `B-g` (`scripts/tests/departments-browser.mjs:1299-1324`, `building_view_structure_refresh_waits_for_a_navigation`) holds a same-floor office-selection navigation (`kind === 'navigate'`, adding `department_id=...` on the same `floor=1` host), pushes a structural SSE frame while that navigation is in flight, releases the navigation (whose older HTML still lacks the new structure), and asserts that the deferred structural refresh follows once against the navigated URL (`reads === reads + 2`, `department_id === tower_suite2`).
  - Additionally, `src/adapters/http/pages/department_workspace/workspace.js:255` defines `const preserveControls = info.kind === 'poll' || info.kind === 'refresh';`; `D3` introduces `refresh('structure')` (`info.kind === 'structure'`) without explicitly specifying that `preserveControls` must include `'structure'` so overlapping section requests defer it and dirty form inputs survive morphing.
- **Required fix in `D3`:**
  1. Distinguish **same-host/same-floor** navigation (e.g., selecting an office on the same open floor) from **cross-floor / cross-view / host-replacing** navigation: when navigation keeps the same Building host and floor, retain `dw.pendingStructure` if the navigated HTML's `pageKey` still differs from `pending.key` (and clear/ack `applied` if the navigated HTML already carries `pending.key`, avoiding a redundant read); discard `dw.pendingStructure` and ack `superseded` when navigation changes floor, leaves Building view, or replaces the host (and cancel any pending retry timer in `building-view.js` on floor change, stop, or successful page apply).
  2. Explicitly include `info.kind === 'structure'` in `preserveControls` (`workspace.js:255`) and state that `observe()` (`dw.building.update(host)`) runs before dispatching the `applied` ack.
- **Resolution history:** Open (`IMP3D-B2-G1`) → Resolved (`IMP3D-B2-G1-R2`: `TASK.md` Revision 2 `D3` items 1–3 add `'structure'` to `preserveControls`, order `observe()` before `applied` ack, and distinguish same-host/same-floor navigation from cross-floor/cross-view/host-replacing navigation).

### `IMP3D-B2-G1-F2`
- **Classification:** Actionable gate defect · **Severity:** Medium · **Category:** State-machine edge case (`IMP3D-B2-G1-D3` / Plan Item 2)
- **Evidence (observed vs required):**
  - `TASK.md` (`IMP3D-B2-G1` Risk Prompts — State): *"`appliedDisagreeingKey` resets whenever `pageKey` changes or floor changes."*
  - If the page is at `A`, stream sends `B`, the structural refresh briefly receives stale HTML `A` (`applied`, setting `appliedDisagreeingKey = B`), stream then reverts to `A` (`heldKey === A === pageKey` — `pageKey` did **not** change), and later stream changes to `B` again (`A -> B -> A -> B`), retaining `appliedDisagreeingKey = B` silently suppresses the second `B` refresh.
- **Required fix in `D3`:** Reset `appliedDisagreeingKey = null` whenever stream and page agree (`heldKey === pageKey`), in addition to when `pageKey` changes or the floor changes, and clear any stale `requestedStructure` / `structureRetryTimer` when stream returns to `pageKey`.
- **Resolution history:** Open (`IMP3D-B2-G1`) → Resolved (`IMP3D-B2-G1-R2`: `TASK.md` Revision 2 `D3` item 4 clears `appliedDisagreeingKey`, `requestedStructure`, and retry state whenever `heldKey === pageKey`).

### `IMP3D-B2-R1-F1`
- **Classification:** Actionable defect · **Severity:** High · **Category:** Structural sync race on XHR abort (`IMP3D-B2-G1-D3` / Plan Item 2)
- **Evidence (observed vs required):**
  - `src/adapters/http/pages/department_workspace/workspace.js:244-251,338-341`: When a `refresh('structure')` request (`xhr1`, `generation = 1`, carrying `info.structureMeta`) is in flight (`dw.pendingStructure` already cleared to `null` at line `365` / `47`) and a user navigation (e.g., selecting an office on the same floor, `generation = 2`) aborts `xhr1` via HTMX `hx-sync="#department-workspace:replace"`, an aborted XHR does **not** fire `htmx:beforeOnLoad` — only `htmx:afterRequest` fires. Line `340` returns early on `info.generation !== dw.generation` without restoring `info.structureMeta` into `dw.pendingStructure` or sending any `dw:building-structure-ack`.
  - Meanwhile, `assets/building/building-view.js:1213-1215,1291` still holds `requestedStructure = { key: B, requestId: 1 }` and suppresses further `dw:building-structure` requests while `requestedStructure?.key === currentHeldKey`. If the superseding same-floor navigation returns older HTML `A`, `dw.pendingStructure` is `null` (so `afterRequest` does not drain a structural refresh for `B`) and even a subsequent SSE `floor` frame for `B` is silently ignored because `requestedStructure.key === B` never cleared.
  - **Required (`IMP3D-B2-G1` Revision 2 `D3` item 3 & `plan/improve-3d/README.md` Item 2):** A `refresh('structure')` superseded/aborted in flight by a newer request must preserve its `structureMeta` in `dw.pendingStructure` (acked `'deferred'`) so a same-floor navigation drains it once finished (or clears it as `'applied'` / `'superseded'` on completion), and `requestedStructure` must never remain permanently wedged.
- **Impact:** Clicking an office on the same floor while a structural refresh is in flight can silently drop the structural refresh and wedge future refreshes for that structure key, leaving the HTML list and inspector permanently behind the scene.
- **Resolution history:** Open (`IMP3D-B2-R1`) → Resolved (`IMP3D-B2-R2`: `src/adapters/http/pages/department_workspace/workspace.js` tracks `dw.activeXhr`/`dw.activeStructure` + `abortedRequests` with a capture-phase `htmx:abort` listener and `beforeRequest`/`afterRequest` promotion so aborted structural refreshes are deferred without false failure notices and drained after same-floor navigation; verified by step `2b` in both canvas and list-only modes in `scripts/tests/departments-browser.mjs:1968-1994`, 40/40 PASS in `logs/b2-r2-browser-full.txt`).
