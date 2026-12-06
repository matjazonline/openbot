# Phase p02: Scene and navigation (`plan/building-3d/02-scene-and-navigation.md`)

## Metadata

- **Plan / Phase ID**: `building-3d` / `p02`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Status**: `accepted in phase` (`B3D-P02-B1-R2`, digest `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671`)
- **Record root**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/phases/p02/docs`
- **Authoritative coordination**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md` (last checked rev `3`; applicable notices: `B3D-G01/r1`, `B3D-G02/r1`, `B3D-G03/r1` — acknowledged)
- **Root / Author (A) conversation**: `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` (Gemini 4 Neon (High))
- **Reviewer (B) conversation**: `a60213b8-6bfe-4917-90f8-eb048db39397` (Gemini 4 Neon (High), killed at phase boundary after `B3D-P02-B1-R2` PASS)
- **Worktree / Branch**: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
- **Phase starting commit**: `afdbc381658ca21548440fafa55c839aef8a59a0` (plus accepted uncommitted `p01` artifact `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`)
- **Review base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Prerequisites**: `p01` accepted in phase (`B3D-P01-B1-R2`, digest `44e752116ddab561ab4d88d93d211e29396aca51eef6b442a0edb00e46449115`)
- **Preserved pre-existing changes**: untracked `.claude/skills/new-test-server/`
- **Snapshot exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`
- **Resources**: Postgres `postgres://mac02@localhost:5432/open_bots_plan08_ph1` (`open_bots_plan08_ph1_test`), Playwright Chromium (`@playwright/test`), Tailwind CSS CLI (`npm run build:css` / `npm run check:css`)
- **Original requirements**:
  - `plan/building-3d/README.md`
  - `plan/building-3d/02-scene-and-navigation.md`
- **Applicable instructions**: `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`

## Scope and Design Decisions

- **02A The library and the look**:
  - Vendor pinned `three@0.170.0` ES modules (`three-0.170.0.module.min.js`, `GLTFLoader-0.170.0.js`, `BufferGeometryUtils-0.170.0.js`, `SkeletonUtils-0.170.0.js`) under `assets/building/`, rewriting bare `'three'` imports to relative `'./three-0.170.0.module.min.js'` so no inline importmap is needed under `script-src 'self'`.
  - Split browser code into two modules under `assets/building/`: `scene-kit.js` (single place for models, shapes, Art Deco Chrysler-style geometry, light/dark palettes, lights, sizes) and `building-view.js` (JSON reader, camera/pan/zoom, picking, selection, agent multi-seat highlight, refresh preservation, reduced motion, WebGL fallback, state attribute).
  - Vendor 32 Polyfork `.glb` models from `plan/building-3d/renders/models/` into `assets/building/models/` (~6.6 MiB, well under 64 files / 16 MiB). Serve all building JS and `.glb` assets embedded via `src/adapters/http/routes/building_assets.rs` (matching single-binary `Dockerfile`), loaded ONLY on the Building view via dynamic ES module import from `workspace.js`.
  - Prove in Chromium under unchanged `CSP` (`src/adapters/http/security.rs`) that one static `.glb` (`office-desk-021eb3.glb`) and one rigged `.glb` (`service-robot-93f82e.glb`) load and draw with zero CSP or page errors.
- **02B Navigation**:
  - Drag pans, wheel/pinch zoom, Zoom in/out/Fit buttons, clamped camera bounds, 3 zoom ranges (`far`, `middle`, `near`).
  - Lift UI with floor names and working-agent counts; choosing a floor updates URL and opens that floor (hiding floors above, keeping floors below as plain storeys).
  - Picking office/desk/seat selects and highlights it in 3D (highlighting all seats of a selected agent on the floor) and loads the inspector; unreadable desks cannot be opened.
  - Camera, open floor, and selection survive workspace refreshes (`workspace.js` preserves the canvas host element across `morph` and pushes updated JSON to the live controller).
  - Clean `stop()` releases render loop and WebGL context on view switch, region cleanup, `pagehide`, or tab hide.
- **02C Without the canvas**:
  - Server-rendered semantic floor list under the canvas: each office (select link, archived state), owned desks (readable link vs plain text unreadable + `extra_desks` link to Desks tab), seats (agent name + highlight control + `extra_seats`).
  - WebGL unavailable fallback displays the list + visible status line without errors; Map/Directory unaffected.
  - Reduced motion freezes motion while still updating lights/counts.

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| 02A.1–3 Vendored three.js, 2-module split, model inventory & limits | `assets/building/*`, `src/adapters/http/routes/building_assets.rs` | `SCENE_MODELS` in `scene-kit.js` == disk files in `assets/building/models/` == embedded routes; <= 64 files, <= 16 MiB (32 files, 6.46 MiB); Map/Directory load zero building assets | `building_model_inventory_matches_scene_kit_and_limits` (1/1 PASS), `building_view_module_url_is_fingerprinted` (1/1 PASS), `npm run test:departments` (`logs/p02-b1-focused.txt`) | verified |
| 02A.4 Unchanged CSP model proof | Real Chromium under exact `CSP` from `security.rs` | Static `office-desk-021eb3.glb` and rigged `service-robot-93f82e.glb` load via `GLTFLoader` and draw in WebGL with 0 CSP/page errors; `rendered_markup_carries_no_inline_javascript` passes | `rendered_markup_carries_no_inline_javascript` (1/1 PASS) + Playwright `building_view_csp_models_navigation_lift_selection_and_refresh` (`logs/p02-b1-focused.txt`) | verified |
| 02B.1–6 Pan, zoom, lift, selection, refresh persistence, stop | `building-view.js`, `scene-kit.js`, `workspace.js`, `departments-browser.mjs` | View mounts & reports floor offices; drag & zoom buttons change camera within bounds across ranges; lift changes floor & URL; Back restores floor; selecting desk via list loads inspector; unreadable desk has no link; agent seat selection highlights all its seats; refresh keeps camera & selection; leaving Building stops loop | Playwright `building_view_csp_models_navigation_lift_selection_and_refresh` & `building_view_unreadable_desk_webgl_fallback_and_reduced_motion` (16/16 PASS in `logs/p02-b1-focused.txt`) | verified |
| 02C.1–3 List fallback, WebGL unavailable, reduced motion | `pages/department_workspace/building.rs`, `building-view.js` | Server-rendered list has offices, readable links, unreadable plain text, `extra_desks` Desks-tab link; disabling WebGL shows fallback message + working list; reduced motion sets `reduced_motion: true` and stops animation loop motion | `adapters::http::pages::department_workspace::tests` (8/8 PASS) + `department_workspace_building` (3/3 PASS) + Playwright (`logs/p02-b1-focused.txt`) | verified |
| CSS check | `assets/app.css.in` -> `assets/app.css` | `npm run check:css` passes after rebuilding CSS | `npm run check:css` PASS (`logs/p02-b1-focused.txt`) | verified |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `/assets/building/*` routes | `routes/assets.rs`, `routes/building_assets.rs`, `departments-browser.mjs` | Embedded assets with immutable cache headers & fingerprinted JS URLs; browser test harness serves `assets/building/*` | Rust asset tests + Playwright |
| `workspace.js` morph & lifecycle | `pages/department_workspace/workspace.js` | Preserve `[data-dw-building-stage]` across `morph`; dynamically load `building-view.js` only when `[data-dw-building]` is mounted; stop cleanly on leave/hide | Existing + new Playwright `test:departments` |
| `pages/department_workspace/building.rs` | `routes/department_workspace.rs`, `pages/department_workspace/tests.rs` | Server-render canvas host, controls, lift with working counts, semantic office/desk/seat list fallback, and `#dw-building-data` JSON block | Rust page/route tests + Playwright |

## Check results

- **Round `B3D-P02-B1-R1`**: FAIL (`B3D-P02-B1-R1-F1`–`F4`, `S1`–`S3`).
- **Frozen round `B3D-P02-B1-R2`** (all `F1`–`F4` & `S1`–`S3` fixed):
  - Artifact digest: `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671`
  - Evidence manifest: `logs/B3D-P02-B1-R2.evidence.json` (`logs/p02-b1-r2-focused.txt`, sha256 `f8c006dffe2ac3c721db24f6d6af2c8c347e9d7a5a42a9831ad7e169ce72d28a`)
  - All checks PASS (`EXIT=0`, `BATCH2_R2_ALL_OK`):
    - `npm run check:css` (PASS)
    - `cargo fmt --all -- --check` & `git diff --check` (PASS)
    - `building_model_inventory_matches_scene_kit_and_limits` (1/1 PASS)
    - `building_view_module_url_is_fingerprinted` (1/1 PASS, verifying dynamic fingerprinted `./scene-kit.js${new URL(import.meta.url).search}` import and fingerprint sensitivity to `SCENE_KIT_JS`)
    - `rendered_markup_carries_no_inline_javascript` (1/1 PASS)
    - `adapters::http::pages::department_workspace::tests` (8/8 PASS)
    - `department_workspace_building` (3/3 PASS)
    - `source_modules` (8/8 PASS)
    - `department_workspace_export_browser_fixtures -- --ignored --nocapture` (2/2 PASS, including `live` Building view exports)
    - `npm run test:departments` (17/17 Playwright tests PASS under exact `CSP`, 0 violations — proving fingerprinted `scene-kit.js`, Far/Tower upper storeys + `open_work` storey window lights, slow 2px drag & `pointercancel`, real 3D canvas raycast picking of desk/seat + refusal of unreadable desk in 3D, full selection refresh persistence, and WebGL-enabled reduced motion with 0 mixer ticks)

## Next action

Phase `p02` is `accepted in phase` (`B3D-P02-B1-R2` PASS). Proceed to Phase `p03` (`plan/building-3d/03-live-updates-and-movement.md`), carrying forward non-blocking note `B3D-P02-B1-R2-S1` (`renderLoop` exits early on `!state.webgl`).
