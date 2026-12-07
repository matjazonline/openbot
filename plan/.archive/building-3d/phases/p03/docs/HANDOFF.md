# Phase p03 Handoff — Live updates and movement (`03-live-updates-and-movement.md`)

- **Status**: `accepted in phase`
- **Accepted round**: `B3D-P03-B1-R2` (PASS from independent Reviewer B `77d970ab-bb35-4112-9012-e970661e5d5c`, killed at phase boundary)
- **Accepted artifact digest (`LC_ALL=C`)**: `5bce1fb1622a9a61c0180f6e9dcea00111aeec2036a22c55af8e4fa3b552b78d`
- **Base commit**: `afdbc381658ca21548440fafa55c839aef8a59a0`
- **Exclusions**: `plan/building-3d/COORDINATION.md`, `plan/building-3d/phases/p01/docs`, `plan/building-3d/phases/p02/docs`, `plan/building-3d/phases/p03/docs`
- **Evidence**: `plan/building-3d/phases/p03/docs/logs/B3D-P03-B1-R2.evidence.json`, `plan/building-3d/phases/p03/docs/logs/p03-b1-r2-focused.txt`

## Delivered in `p03`
- `building_floor_wake_ups` in `src/adapters/http/routes/live_updates.rs` scoped to `(company_id, open-floor inspectable desks)` with lag/`Resync` -> `Wake::Lagged` (4/4 tests PASS).
- `GET /ui/departments/building/events` SSE route in `src/adapters/http/routes/building_events.rs`: team-company membership check (404 for outsiders), subscribe-before-query race safety, unconditional initial `floor` reconciliation on every connect/reconnect, 250 ms coalescing with `FLOOR_RESYNC_AFTER = 20` upgrade to `floor`, double server-side filtering, mid-stream access revocation sending `floor` without work and suppressing subsequent `desk` events, and stream close on company loss (6/6 DB-backed tests PASS).
- Building light legend (`"at work on this desk"`) and `data-dw-building-events` / `data-dw-lift-floor` attributes in `src/adapters/http/pages/department_workspace/building.rs`.
- `assets/building/building-view.js` & `assets/building/scene-kit.js`: strict 2-module split preserved, pure deterministic grid & BFS path-finding exported for Node unit testing (`4/4` PASS in `scripts/tests/building-pathfinding.test.mjs`), SSE client reconnecting on floor changes and driving `#live-update-status`, DOM-API-only `syncFloorDom` for both WebGL and fallback modes (including revocation clearing), errands carrying `box` on hallway/door cells, idle wandering, hallway-only outside workers, static company people, `MOVING_FIGURE_LIMIT = 40` with errand priority, and reduced-motion position freeze + errand flash.
- 19/19 Playwright tests passing under exact unchanged `CSP`, zero changes to other page streams or `application_javascript()`.
