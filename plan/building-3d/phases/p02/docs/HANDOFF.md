# Phase p02 Handoff — Scene and navigation (`02-scene-and-navigation.md`)

- **Status**: `accepted in phase`
- **Accepted round**: `B3D-P02-B1-R2` (PASS from independent Reviewer B `a60213b8-6bfe-4917-90f8-eb048db39397`, killed at phase boundary)
- **Accepted artifact digest (`LC_ALL=C`)**: `31d122c13d5fa375d1e2706143dc2797b98177424fe77619f48b81a0f596c671`
- **Base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`
- **Evidence**: `plan/building-3d/phases/p02/docs/logs/B3D-P02-B1-R2.evidence.json`, `plan/building-3d/phases/p02/docs/logs/p02-b1-r2-focused.txt`

## Delivered in `p02`
- Vendored `three@0.170.0` ES modules (`three-0.170.0.module.min.js`, `GLTFLoader-0.170.0.js`, `BufferGeometryUtils-0.170.0.js`, `SkeletonUtils-0.170.0.js`) and 32 Polyfork `.glb` models (6.46 MiB) under `assets/building/`, served embedded via `src/adapters/http/routes/building_assets.rs` with 1-to-1 inventory/limit tests and fingerprinted `building-view.js` + `scene-kit.js`.
- Two-module JS architecture: `assets/building/scene-kit.js` (single place for Chrysler Art Deco look, light/dark palettes, models, upper-storey tower mode, `open_work` window lights, desk work visuals, seat rings, `actorsLayer` + `placeModel` + `applyDeskWork` + `applyStoreyOpenWork` + `flashErrandMark` hooks) and `assets/building/building-view.js` (camera pan/zoom/clamping, Far/Middle/Near ranges, 3D raycast picking with unreadable desk refusal, multi-seat agent highlight, refresh persistence, reduced motion, WebGL fallback, clean teardown).
- Server-rendered semantic floor list fallback, lift with working counts, and `#dw-building-data` JSON block in `src/adapters/http/pages/department_workspace/building.rs`; Building lifecycle & morph preservation in `workspace.js`; styling in `assets/app.css.in` / `assets/app.css`.
- 17/17 Playwright tests in `scripts/tests/departments-browser.mjs` passing under exact unchanged `CSP` (0 violations).

## Carry-forward for `p03`
- Fold `B3D-P02-B1-R2-S1` into `building-view.js` (`renderLoop` returns early when `!state.webgl`).
- Wire Batch 3 SSE stream (`/ui/departments/building/events`), live lights/legend, grid path-finding, errands, idle wandering, and outside workers onto the `actorsLayer`, `applyDeskWork`, `applyStoreyOpenWork`, `flashErrandMark`, `applyDeskEvent`, and `applyFloorEvent` hooks already prepared in `scene-kit.js` and `building-view.js`.
