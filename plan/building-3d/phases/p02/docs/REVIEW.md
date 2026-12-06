# Phase p02 Review Record (`building-3d` / `p02`)

Owned by independent Reviewer (B).

## Rounds

| Round | Date | Stage | Model | Base / HEAD / Digest | Verdict | Notes / Findings |
| --- | --- | --- | --- | --- | --- | --- |
| `B3D-P02-B1-R1` | 2026-12-05 | Batch 02 (`02A`–`02C`) | Gemini 4 Neon (High) | Base `afdbc381658ca21548440fafa55c839aef8a59a0` / Digest `6adbd0d31054a92a56c11f80e002689bcbd9f9f208c348b86337a2233e216302` | **FAIL** | 4 blocking findings (`F1`–`F4`), 3 non-blocking suggestions (`S1`–`S3`) |
| `B3D-P02-B1-R2` | 2026-12-05 | Batch 02 (`02A`–`02C`, correction round) | Gemini 4 Neon (High) | Base `afdbc381658ca21548440fafa55c839aef8a59a0` / Digest `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671` | **PASS** | All 4 blocking findings (`F1`–`F4`) and 3 suggestions (`S1`–`S3`) resolved and verified; 17/17 Playwright + all Rust/CSP/CSS checks PASS |

## Notes

### Round `B3D-P02-B1-R2` (Recheck — PASS)
- **Snapshot verification**:
  - Command: `LC_ALL=C bash "/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh" plan/building-3d/COORDINATION.md plan/building-3d/phases/p01/docs plan/building-3d/phases/p02/docs`
  - Base: `afdbc381658ca21548440fafa55c839aef8a59a0` (MATCH)
  - Digest: `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671` (MATCH)
  - `check-evidence.py`: `retained evidence valid {"FAIL": 0, "NOT EXERCISED": 0, "PASS": 1}`
- **Resolution verification**:
  - `B3D-P02-B1-R1-F1`: **RESOLVED**. `assets/building/building-view.js:5-7` imports `./scene-kit.js${new URL(import.meta.url).search}` via top-level `await import(...)`; `building_assets.rs:315-335` asserts the hash tracks `SCENE_KIT_JS` bytes and prohibits unversioned static import; Playwright (`departments-browser.mjs:584-589`) verifies both `building-view.js?v=` and `scene-kit.js?v=` are requested with the identical content fingerprint.
  - `B3D-P02-B1-R1-F2`: **RESOLVED**. `assets/building/scene-kit.js:177-181, 485-527, 831-859` builds `upperStoreysGroup` (open-floor shell + storeys `> openIndex` + Art Deco crown) toggled by `setTowerMode(cameraRange(distance) === 'far')` in `building-view.js:90`, blocks open-floor picking while `upperStoreysGroup.visible` (`building-view.js:239`), and lights storey windows from `fl.open_work` via `storeyLitCount`. Playwright (`departments-browser.mjs:601-605, 640-654, 768-783`) proves cutaway (`middle`/`near`) hides upper storeys, `far` ("Tower") shows all `floor_count` storeys, and live `open_work` lights floor 1 windows.
  - `B3D-P02-B1-R1-F3`: **RESOLVED**. `building-view.js:255-256` refuses unreadable 3D desk picks (`if (!data.readable) return;`); `triggerDepartmentSelect` skips redundant reloads when already selected; list seat clicks trigger department selection; `syncSeatButtons()` runs in both `updateSelection()` and `rebuildScene()`; `update(nextHost)` syncs `departmentId` (`|| null`), clears `deskId`/`agentId` on floor or department changes, and preserves full selection on same-department refreshes. Playwright (`departments-browser.mjs:655-688, 751-758`) exercises real `<canvas>` raycast clicks on a readable desk, a shared-agent seat (highlighting both seats + loading inspector), and an unreadable desk (refused).
  - `B3D-P02-B1-R1-F4`: **RESOLVED**. `building-view.js:296-363` tracks `downX`/`downY` total drag distance (`> 4px`), ignores non-primary mouse buttons, and separates `pointercancel` from `onPointerUp`; `scene-kit.js:140-171, 244-266, 290-345, 900-911` caches `resolvedModels` synchronously, invokes `onRenderNeeded`, guards async placements with `disposed || gen !== buildGen`, stops swallowing attach errors, and disposes `SkinnedMesh` skeletons + mixers + timers in `clearWorldRoot()`/`dispose()`; `workspace.js:5-11, 120-145` increments `dw.buildingToken` in `stopBuilding()` and guards `document.hidden` before and after `import(modUrl)`; Playwright (`departments-browser.mjs:607-631, 730-766`) verifies slow drag, `pointercancel`, and WebGL-enabled `prefers-reduced-motion: reduce` (`webgl: true`, `models_loaded.count === 32`, `render_count >= 1`, `mixer_ticks === 0`).
  - `B3D-P02-B1-R1-S1`/`S2`/`S3`: All three suggestions addressed (`building.rs` split into helpers under 55 lines each; `hitBoxMat` uses `opacity: 0, depthWrite: false, colorWrite: false`; `webglcontextlost` handled; `flashErrandMark` timers tracked + trigger render; refresh test asserts full selection + `.dw-building-seat.selected`).
- **Evidence assessment (`logs/p02-b1-r2-focused.txt` & `B3D-P02-B1-R2.evidence.json`)**:
  - **PASS**: All criteria `02A.1`–`02A.4`, `02B.1`–`02B.6`, `02C.1`–`02C.3`, `css-check`, and `F1`–`F4`/`S1`–`S3` are genuinely exercised and proven (`17/17` Playwright tests under exact `CSP`, all Rust unit/route/CSP/source_modules tests, `npm run check:css`, `cargo fmt`, `git diff --check`).
  - Minor non-blocking note (`B3D-P02-B1-R2-S1`): `renderLoop` in `building-view.js:405` could also exit early when `!state.webgl` so `webglcontextlost` cancels further rAF ticks immediately.

### Round `B3D-P02-B1-R1`
- **Snapshot verification**:
  - Command: `LC_ALL=C bash "/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh" plan/building-3d/COORDINATION.md plan/building-3d/phases/p01/docs plan/building-3d/phases/p02/docs`
  - Base: `afdbc381658ca21548440fafa55c839aef8a59a0` (MATCH)
  - Digest: `6adbd0d31054a92a56c11f80e002689bcbd9f9f208c348b86337a2233e216302` (MATCH)
  - `check-evidence.py`: `retained evidence valid {"FAIL": 0, "NOT EXERCISED": 0, "PASS": 1}`
- **What passed cleanly**:
  - Vendored `three@0.170.0` + `GLTFLoader-0.170.0.js` + `BufferGeometryUtils-0.170.0.js` + `SkeletonUtils-0.170.0.js` have zero bare `'three'` imports and zero external CDN/runtime fetches; `src/adapters/http/security.rs` (`CSP`) is untouched.
  - Strict 2-module split (`scene-kit.js` holds models, geometry, Chrysler Art Deco look, light/dark palettes, lights, poses with zero DOM access; `building-view.js` holds state, camera, picking, selection, fallback, lifecycle with zero visual/model literals).
  - Model inventory verified: 32 `.glb` files, valid `glTF` headers, `6,778,820` bytes (6.46 MiB) — within `MODEL_FILE_LIMIT` (64) and `MODEL_BYTES_LIMIT` (16 MiB); `SCENE_MODELS` == `BUILDING_MODELS` == disk files; `model_asset` performs exact static-slice lookup with no filesystem path traversal.
  - Map/Directory views load zero `/assets/building/*` assets.
  - HTML/JSON escaping in `src/adapters/http/pages/department_workspace/building.rs` is clean (`encode_building_json` escapes `&`, `<`, `>`; all names/URLs use `text()`/`attr()`; JS uses zero `innerHTML`).
  - CSS in `assets/app.css.in` / `assets/app.css` uses daisyUI 5 theme tokens cleanly and passes `npm run check:css`.
  - Server-rendered semantic floor list fallback covers offices, readable desk links, plain-text unreadable desks, `extra_desks` Desks-tab link (and plain text on archived offices), seat buttons, `extra_seats`, and WebGL-unavailable notice.
- **Evidence assessment (`logs/p02-b1-focused.txt` & `B3D-P02-B1-R1.evidence.json`)**:
  - **PASS (genuinely proven)**: `02A.1` (vendored modules, zero assets on Map), `02A.3` (inventory 1-to-1 + file/byte limits), `02B.3` (lift floor switching, URL update, browser Back), `02C.1` (server-rendered list fallback, readable vs unreadable desk links, `extra_desks`/`extra_seats`), `02C.2` (WebGL-disabled fallback notice + working list), `css-check`.
  - **FAIL / INSUFFICIENT PROOF**:
    - `02A.2` / immutable asset caching: `scene-kit.js` is imported unversioned despite `IMMUTABLE_CACHE` (`F1`), and `state.buildingAssets` only logs `url.pathname` without checking `?v=` query strings.
    - `02A.4` (CSP static + rigged load & draw): `placeModel` runs in a microtask after `renderer.render(...)` and silently swallows errors via `.catch(() => {})` (`F4`).
    - `02B.1` (drag pan): fast mouse drag tested, but slow drag (≤3 px/event) fails to pan and fires false picks; `pointercancel` triggers pick (`F4`).
    - `02B.2` (three zoom ranges): `far` range ("Tower") never displays upper storeys above `open_floor` (`F2`).
    - `02B.4` (3D picking & unreadable desk): `handlePick` is **NOT EXERCISED** by any test, ignores `data.readable` on 3D desk clicks, list seat clicks do not load the inspector, and refresh wipes list seat highlight (`F3`).
    - `02B.6` (stop on tab hide): tab-hide race during dynamic `import(modUrl)` is not guarded or tested (`F4`).
    - `02C.3` (reduced motion): **NOT EXERCISED WITH WEBGL** — the only test with `reducedMotion: 'reduce'` also sets `disableWebGL: true`, masking the missing `needsRender` on async model attachment (`F4`).

## Findings

### Blocking Findings (`B3D-P02-B1-R1`)

#### `B3D-P02-B1-R1-F1` — Stale-cache trap: `/assets/building/scene-kit.js` is served `immutable` on an unversioned URL
- **Status**: RESOLVED in `B3D-P02-B1-R2`
- **Files**: `src/adapters/http/routes/building_assets.rs:20, 180-185, 210-217`; `assets/building/building-view.js:5`
- **Root cause**: `building_assets.rs` serves `/assets/building/scene-kit.js` with `Cache-Control: public, max-age=31536000, immutable` (`serve()`), and its module doc claims both `scene-kit.js` and `building-view.js` are fingerprinted so rebuilds invalidate cached copies. However, only `building-view.js` receives `?v=<hash>` (`BUILDING_VIEW_JS_URL`), while `assets/building/building-view.js:5` statically imports `'./scene-kit.js'` with no version or query fingerprint. On any deploy that modifies `scene-kit.js` (including the planned look revision in README decision 5 or Batch 3 animation hooks), returning browsers load the new `building-view.js?v=<new>` which resolves `./scene-kit.js` from the 1-year `immutable` HTTP cache, serving stale visuals or throwing runtime/module-export errors.
- **Required fix**: Ensure `scene-kit.js` is always fetched with a content-derived fingerprint/version when served with `IMMUTABLE_CACHE` (for example, dynamically import `./scene-kit.js${new URL(import.meta.url).search}` or pass a fingerprinted `scene_kit_js_url()` via `data-dw-scene-kit-module`, or rewrite the import specifier in `building_assets.rs` to `./scene-kit.js?v=<scene_kit_hash>` — keeping `departments-browser.mjs` consistent). Add a Rust + browser test asserting that `scene-kit.js` is requested with a content fingerprint that tracks `scene-kit.js` bytes.

#### `B3D-P02-B1-R1-F2` — Far zoom ("Tower") does not render floors above `open_floor`, and storey lights ignore `open_work`
- **Status**: RESOLVED in `B3D-P02-B1-R2`
- **Files**: `assets/building/scene-kit.js:427-456`; `assets/building/building-view.js:108-111, 176-186`
- **Root cause**: `plan/building-3d/02-scene-and-navigation.md` `02B.2` requires *"Far: the whole tower, each storey lit by its open work. Middle: the open floor from above. Near: one office"*, and `02B.3` requires *"Choosing a floor changes the URL, opens that floor and hides the floors above it. Floors below stay as storeys."*
  1. `scene-kit.js:430` unconditionally skips every floor with `fl.index >= openIndex` (`if (fl.index >= openIndex) continue;`), and `building-view.js` never informs `built` when `cameraRange(distance)` transitions to/from `'far'`. Zooming out to `far` ("Tower") never shows floors above `openIndex`, and when `openIndex === 0` (Lobby) shows zero storeys at all.
  2. `scene-kit.js:434-438` lights storey windows solely from `fl.working_agents / fl.agents`, ignoring `fl.open_work`. A floor with queued, awaiting-review, or needs-attention open work (`open_work > 0`, `working_agents == 0`) stays completely dark.
- **Required fix**: Build plain upper storeys (one box + lit-window pattern per floor above `openIndex`, keeping within Bounds) in an upper-storeys group toggled visible when `camera_range === 'far'` (whole tower) and hidden in `middle`/`near` (open-floor cutaway), and wire range updates from `building-view.js`. Compute storey window lighting from `fl.open_work` (combining/falling back cleanly when `open_work` is present vs `null` for restricted viewers). Report visible storey count / upper-storey visibility in `data-dw-building-state` and verify in Playwright that `far` range shows all `floor_count` storeys while `middle`/`near` hides floors above `open_floor`.

#### `B3D-P02-B1-R1-F3` — 3D picking ignores `desk.readable`, selection drifts across 3D/list/refresh/floor switches, and 3D picking is untested
- **Status**: RESOLVED in `B3D-P02-B1-R2`
- **Files**: `assets/building/building-view.js:137-174, 196-220, 359-370, 407-421`; `scripts/tests/departments-browser.mjs:568-681`
- **Root cause**:
  1. **Unreadable desks selectable in 3D**: `handlePick` (`building-view.js:213-215`) never checks `data.readable` on `kind === 'desk'`, selecting/highlighting unreadable desks and triggering department selection despite `02B.4` (*"A desk the viewer cannot read is drawn and cannot be opened"*).
  2. **List seat click skips inspector load**: `onHostClick` (`building-view.js:359-369`) updates `state.selection.departmentId` locally without calling `triggerDepartmentSelect(deptId)`, so clicking a seat in the list neither loads that department's inspector nor updates the URL (and snaps back on refresh).
  3. **Refresh wipes list seat highlight**: When `state.webgl` is true, `update(nextHost)` calls `rebuildScene()` (`building-view.js:419`), which never re-applies `.selected` to `[data-dw-building-seat]` buttons after `morph()` replaces the list DOM.
  4. **Stale selection on floor/office transitions**: `update(nextHost)` (`building-view.js:411-418`) does not clear `agentId` when `floorChanged` is true, does not clear `departmentId` when `nextHost.dataset.dwSelected` is absent (empty floor), and does not clear `deskId` when the selected department changes to a different office.
  5. **3D picking not exercised**: `departments-browser.mjs` only clicks DOM list elements and never clicks the 3D canvas to verify raycast picking of an office, readable desk, unreadable desk (refused), or agent seat.
- **Required fix**:
  - In `handlePick`: refuse opening/selecting unreadable desks (`if (!data.readable) return;`); guard `triggerDepartmentSelect` against redundant reloads when `host.dataset.dwSelected === departmentId`.
  - In `onHostClick` for `[data-dw-building-seat]`: trigger department selection when the seat belongs to a different department so the inspector loads.
  - Sync `.selected` on `[data-dw-building-seat]` DOM controls in both `updateSelection()` and `rebuildScene()`.
  - In `update(nextHost)`: set `departmentId = nextHost?.dataset.dwSelected || null`, clear `deskId` and `agentId` on `floorChanged`, and clear `deskId` when `departmentId` switches to a different department while preserving full selection on same-floor/same-department refreshes.
  - Add Playwright assertions clicking the 3D canvas to test raycast picking (office/desk/seat + refusing unreadable desk in 3D).

#### `B3D-P02-B1-R1-F4` — Slow-drag pan & `pointercancel` pick bugs; async `placeModel` render/error/leak defects; tab-hide import race; reduced motion untested with WebGL
- **Status**: RESOLVED in `B3D-P02-B1-R2`
- **Files**: `assets/building/building-view.js:244-298, 334-347, 389-404`; `assets/building/scene-kit.js:140-166, 248-289, 396-399, 786-794`; `src/adapters/http/pages/department_workspace/workspace.js:5-10, 119-144`; `scripts/tests/departments-browser.mjs:661-681`
- **Root cause**:
  1. **Pointer drag/click bugs** (`building-view.js:275-297`): `moved` checks per-event `Math.abs(dx) > 3 || Math.abs(dy) > 3` while overwriting `lastX`/`lastY` on every move; slow drags (≤3 px/event) never set `moved = true`, never pan, and fire `handlePick` on `pointerup`. In addition, `pointercancel` invokes `onPointerUp` and can fire `handlePick`, and non-primary mouse buttons are not ignored.
  2. **Async `placeModel` defects** (`scene-kit.js:258-286, 397-399`; `building-view.js:334-347, 398-401`):
     - `promise.then(...)` runs asynchronously *after* `building-view.js:400` calls `renderer.render(kit.scene, camera)` and never marks `needsRender = true`, so under `prefers-reduced-motion: reduce` (or on floors without animated figures) loaded GLBs can fail to render until interaction.
     - `.catch(() => {})` at `scene-kit.js:286` silently swallows runtime errors during `SkeletonUtils.clone` / `AnimationMixer` / material tinting, undermining the `02A.4` proof.
     - `if (!holder.parent) return;` (`scene-kit.js:259`) is always false after `worldRoot.remove(root)` because `holder.parent` is still `floorGroup`, allowing orphaned clones/mixers on rebuild; and `SkinnedMesh` `skeleton.dispose()` is never called on rebuild or `dispose()`, leaking WebGL `boneTexture`s across 30 s poll rebuilds.
  3. **Tab-hide race during dynamic `import(modUrl)`** (`workspace.js:5-10, 136-139`): `stopBuilding()` does not increment `dw.buildingToken` and `.then(...)` does not check `document.hidden`, allowing `mountBuilding(host)` to start the render loop while the tab is already hidden (`02B.6`).
  4. **Reduced motion never exercised with WebGL**: `building_view_unreadable_desk_webgl_fallback_and_reduced_motion` enables both `disableWebGL: true` and `reducedMotion: 'reduce'`, leaving `02C.3` (frozen scene motion with WebGL rendering + live light/count updates) untested.
- **Required fix**:
  - Track `downX`/`downY` from `pointerdown` for drag threshold (`Math.hypot(e.clientX - downX, e.clientY - downY) > 4`); ignore non-primary mouse buttons; split `pointercancel` so it never calls `handlePick`.
  - Store resolved GLTFs synchronously alongside `modelCache` so post-preload `placeModel` attaches synchronously, AND invoke a `requestRender` callback when any async placement completes; guard async placements with a `buildGen` + `disposed` flag; do not silently swallow clone/mixer exceptions (log/rethrow or surface failure); dispose `SkinnedMesh` skeletons and stop mixers on rebuild and `dispose()`.
  - Increment `dw.buildingToken` in `stopBuilding()` and guard `if (document.hidden)` before calling `mod.mountBuilding(host)` in `workspace.js`.
  - Add a Playwright test exercising `reducedMotion: 'reduce'` with WebGL enabled (verifying `webgl: true`, `reduced_motion: true`, static+rigged models loaded/drawn, and live light/state updates without animation advancing).

### Non-Blocking Suggestions (`B3D-P02-B1-R1`)

- **`B3D-P02-B1-R1-S1`** (`src/adapters/http/pages/department_workspace/building.rs:90-209`): `floor_list_with_location` is 120 lines with 3 nested `.iter().map(...)` closures, crossing `src/AGENTS.md`'s ~80-line / 3-nesting-level split trigger. Extract `office_card`, `desk_item`, and `seat_item` helpers.
- **`B3D-P02-B1-R1-S2`** (`assets/building/scene-kit.js:600-611, 646-657, 758-765`; `assets/building/building-view.js`):
  - Give raycast hitboxes a dedicated material with `transparent: true, opacity: 0, depthWrite: false, colorWrite: false` so they don't write depth over transparent selection highlights.
  - Handle `webglcontextlost` on the canvas (`e.preventDefault()`, stop loop, show fallback notice) and clean up the listener in `cleanups`.
  - Track `flashErrandMark`'s `setTimeout` for cleanup on rebuild/dispose and notify `requestRender` when hiding the mark.
- **`B3D-P02-B1-R1-S3`** (`scripts/tests/departments-browser.mjs:634-642`): Also assert that `desk_id` / `agent_id` / `highlighted_seats` survive refresh alongside `camera` and `department_id`.
