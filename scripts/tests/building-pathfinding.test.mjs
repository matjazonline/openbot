// Unit tests for Building view floor grid, obstacle-aware path-finding, camera framing/hysteresis,
// and reconnect backoff (`plan/building-3d/03C`, `plan/building-3d/05` D2.5, `plan/improve-3d` Items 4 & 6).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../../assets/building/three-0.170.0.module.min.js';
import {
  ACTOR_RADIUS,
  CELL_KIND,
  MOVING_FIGURE_LIMIT,
  RECONNECT_MIN_MS,
  buildFloorGrid,
  cellToWorld,
  computeFitDistance,
  nextReconnectDelay,
  nextTowerMode,
  normalizeWheelDelta,
  pathClearance,
  planErrandPath,
  planHallwayPath,
  planWanderPath,
  selectErrandOrigin,
  worldToCell,
} from '../../assets/building/building-view.js';
import {
  FLOOR_DIMS,
  WANDER_TARGETS,
  deskCoords,
  officeOrigin,
  seatCoords,
} from '../../assets/building/layout.js';

// Server emits slots 0..3 for both north and south sides (`building_layout` in Rust).
const FULL_FLOOR_UNITS = [
  { id: 'n0', slot: 0, side: 'north' },
  { id: 'n1', slot: 1, side: 'north' },
  { id: 'n2', slot: 2, side: 'north' },
  { id: 'n3', slot: 3, side: 'north' },
  { id: 's0', slot: 0, side: 'south' },
  { id: 's1', slot: 1, side: 'south' },
  { id: 's2', slot: 2, side: 'south' },
  { id: 's3', slot: 3, side: 'south' },
];

function fullFurnishedUnits(floorKind) {
  if (floorKind === 'lobby') {
    return [{
      id: 'root',
      slot: 0,
      side: 'lobby',
      props: { knowledge: true, connections: true, skills: true },
      decoration: { plant: 'ficus', artwork: 'abstract' },
      desks: Array.from({ length: 6 }, (_, slot) => ({
        id: `lobby-d${slot}`,
        slot,
        seats: Array.from({ length: 3 }, (_, s) => ({ agent_id: `lobby-a-${slot}-${s}`, slot: s })),
      })),
    }];
  }
  return FULL_FLOOR_UNITS.map(u => ({
    ...u,
    props: { knowledge: true, connections: true, skills: true },
    decoration: { plant: 'monstera', artwork: 'botanical' },
    desks: Array.from({ length: 6 }, (_, slot) => ({
      id: `${u.id}-d${slot}`,
      slot,
      seats: Array.from({ length: 3 }, (_, s) => ({ agent_id: `${u.id}-a-${slot}-${s}`, slot: s })),
    })),
  }));
}

test('every_errand_path_between_any_offices_or_lifts_stays_on_hallway_and_door_cells', () => {
  const grid = buildFloorGrid('offices', fullFurnishedUnits('offices'));
  const origins = [null, ...FULL_FLOOR_UNITS.map(u => u.id)];

  for (const from of origins) {
    for (const target of FULL_FLOOR_UNITS) {
      const path = planErrandPath(grid, from, target.id);
      assert.ok(path && path.length >= 2, `path exists from ${from ?? 'lifts'} to ${target.id}`);
      for (let i = 0; i < path.length; i++) {
        const cell = path[i];
        const kind = grid.cells[cell.row][cell.col];
        assert.ok(
          kind === CELL_KIND.HALLWAY || kind === CELL_KIND.DOOR,
          `cell (${cell.col},${cell.row}) on path ${from ?? 'lifts'}->${target.id} must be hallway/door, got ${kind}`
        );
        if (i > 0) {
          const prev = path[i - 1];
          const manhattan = Math.abs(cell.col - prev.col) + Math.abs(cell.row - prev.row);
          assert.equal(manhattan, 1, 'errand steps are 4-connected (no diagonal corner cutting)');
        }
      }
      const last = path[path.length - 1];
      assert.deepEqual(last, grid.doorsByUnit.get(target.id));
      const clearance = pathClearance(grid, path);
      assert.ok(clearance.ok, `errand ${from ?? 'lifts'}->${target.id} clears all obstacles (min=${clearance.minDistance})`);
    }
  }
});

test('outside_worker_paths_stay_strictly_on_hallway_cells_and_never_enter_offices', () => {
  const grid = buildFloorGrid('offices', fullFurnishedUnits('offices'));
  const stops = [
    worldToCell(4.25, 7.25, grid.cols, grid.rows),
    worldToCell(10.75, 7.75, grid.cols, grid.rows),
    worldToCell(16.75, 7.25, grid.cols, grid.rows),
    worldToCell(22.5, 10.25, grid.cols, grid.rows),
  ];
  for (const stop of stops) {
    const path = planHallwayPath(grid, grid.liftCell, stop);
    assert.ok(path && path.length >= 2, 'hallway path exists from lifts to hallway stop');
    for (const cell of path) {
      assert.equal(
        grid.cells[cell.row][cell.col],
        CELL_KIND.HALLWAY,
        `outside worker cell (${cell.col},${cell.row}) must be hallway only`
      );
    }
    assert.ok(pathClearance(grid, path).ok, 'outside worker clears east-wing amenities');
  }
  const insideOffice = worldToCell(2.75, 2.35, grid.cols, grid.rows);
  assert.equal(grid.cells[insideOffice.row][insideOffice.col], CELL_KIND.OFFICE);
  assert.equal(planHallwayPath(grid, grid.liftCell, insideOffice), null);
});

test('idle_wander_path_exits_office_through_its_door_and_never_crosses_walls', () => {
  const units = fullFurnishedUnits('offices');
  const grid = buildFloorGrid('offices', units);
  const origin = officeOrigin(units[0]);
  const seatPos = seatCoords(deskCoords(origin, 0, false), 0);
  const seatCell = worldToCell(seatPos.x, seatPos.z, grid.cols, grid.rows);
  const teapointCell = worldToCell(WANDER_TARGETS[0].x, WANDER_TARGETS[0].z, grid.cols, grid.rows);
  const path = planWanderPath(grid, seatCell, teapointCell);
  assert.ok(path && path.length > 10, 'wander path from office seat to teapoint exists');
  let crossedDoor = false;
  for (const cell of path) {
    const kind = grid.cells[cell.row][cell.col];
    assert.notEqual(kind, CELL_KIND.WALL, 'wander path must never cross a wall');
    assert.notEqual(kind, CELL_KIND.OBSTACLE, 'wander path must never cross an obstacle');
    if (kind === CELL_KIND.DOOR) crossedDoor = true;
  }
  assert.ok(crossedDoor, 'wander path must pass through the office doorway');
  assert.ok(pathClearance(grid, path).ok, 'wander path keeps clearance from desks and props');
  assert.equal(MOVING_FIGURE_LIMIT, 40);
});

test('all_144_office_seats_and_all_lobby_seats_route_with_obstacle_clearance_to_every_target', () => {
  // Dense upper floor: 8 offices (server slots 0..3 north & south) x 6 desks x 3 seats = 144 homes.
  const officeUnits = fullFurnishedUnits('offices');
  const officeGrid = buildFloorGrid('offices', officeUnits);
  let checkedOfficePaths = 0;
  for (const unit of officeUnits) {
    const origin = officeOrigin(unit);
    for (const desk of unit.desks) {
      const dPos = deskCoords(origin, desk.slot, false);
      for (const seat of desk.seats) {
        const sPos = seatCoords(dPos, seat.slot);
        const startCell = worldToCell(sPos.x, sPos.z, officeGrid.cols, officeGrid.rows);
        for (const target of WANDER_TARGETS) {
          const goalCell = worldToCell(target.x, target.z, officeGrid.cols, officeGrid.rows);
          const path = planWanderPath(officeGrid, startCell, goalCell);
          assert.ok(path && path.length >= 2, `path exists for ${unit.id} desk ${desk.slot} seat ${seat.slot} -> ${target.id}`);
          const clearance = pathClearance(officeGrid, path, ACTOR_RADIUS * 0.5);
          assert.ok(
            clearance.ok,
            `${unit.id} d${desk.slot} s${seat.slot} -> ${target.id} hit ${clearance.obstacle?.kind} (min=${clearance.minDistance})`
          );
          checkedOfficePaths++;
        }
      }
    }
  }
  assert.equal(checkedOfficePaths, 144 * WANDER_TARGETS.length);

  // Furnished lobby: 6 desks x 3 seats = 18 homes to every target.
  const lobbyUnits = fullFurnishedUnits('lobby');
  const lobbyGrid = buildFloorGrid('lobby', lobbyUnits);
  let checkedLobbyPaths = 0;
  const lobbyOrigin = officeOrigin(lobbyUnits[0]);
  for (const desk of lobbyUnits[0].desks) {
    const dPos = deskCoords(lobbyOrigin, desk.slot, true);
    for (const seat of desk.seats) {
      const sPos = seatCoords(dPos, seat.slot);
      const startCell = worldToCell(sPos.x, sPos.z, lobbyGrid.cols, lobbyGrid.rows);
      for (const target of WANDER_TARGETS) {
        const goalCell = worldToCell(target.x, target.z, lobbyGrid.cols, lobbyGrid.rows);
        const path = planWanderPath(lobbyGrid, startCell, goalCell);
        assert.ok(path && path.length >= 2, `lobby path exists for d${desk.slot} s${seat.slot} -> ${target.id}`);
        const clearance = pathClearance(lobbyGrid, path, ACTOR_RADIUS * 0.5);
        assert.ok(clearance.ok, `lobby d${desk.slot} s${seat.slot} -> ${target.id} clears obstacles (min=${clearance.minDistance})`);
        checkedLobbyPaths++;
      }
    }
  }
  assert.equal(checkedLobbyPaths, 18 * WANDER_TARGETS.length);

  // Blocked cell safely returns null so decorative walks skip cleanly.
  const deskCenter = deskCoords(officeOrigin(officeUnits[0]), 0, false);
  const blockedCell = worldToCell(deskCenter.x, deskCenter.z, officeGrid.cols, officeGrid.rows);
  assert.equal(officeGrid.cells[blockedCell.row][blockedCell.col], CELL_KIND.OBSTACLE);
  assert.equal(
    planWanderPath(officeGrid, blockedCell, worldToCell(WANDER_TARGETS[0].x, WANDER_TARGETS[0].z, officeGrid.cols, officeGrid.rows)),
    null
  );
});

test('lobby_errand_path_from_lifts_stays_on_hallway_cells', () => {
  const grid = buildFloorGrid('lobby', fullFurnishedUnits('lobby'));
  const path = planErrandPath(grid, null, 'root');
  assert.ok(path && path.length >= 2);
  for (const cell of path) {
    assert.equal(grid.cells[cell.row][cell.col], CELL_KIND.HALLWAY);
  }
  assert.ok(pathClearance(grid, path).ok, 'lobby errand clears desks and amenities');
});

test('camera_fit_keeps_all_floor_and_tower_bounds_inside_narrow_and_wide_viewports', () => {
  const cx = FLOOR_DIMS.width / 2;
  const cz = FLOOR_DIMS.depth / 2;
  const floorPts = [];
  for (const x of [-cx - 0.38, cx + 0.38]) {
    for (const z of [-cz - 0.38, cz + 0.38]) {
      for (const y of [0, FLOOR_DIMS.wallHeight + 0.1]) floorPts.push({ x, y, z });
    }
  }
  for (const unit of fullFurnishedUnits('offices')) {
    const origin = officeOrigin(unit);
    for (const desk of unit.desks) {
      const d = deskCoords(origin, desk.slot, false);
      floorPts.push({ x: d.x - cx, y: 0.45, z: d.z - cz });
      for (const seat of desk.seats) {
        const s = seatCoords(d, seat.slot);
        floorPts.push({ x: s.x - cx, y: 0.85, z: s.z - cz });
      }
    }
  }

  for (const [label, w, h] of [['narrow 360x352', 360, 352], ['wide 1280x720', 1280, 720]]) {
    const aspect = w / h;
    const dist = computeFitDistance(floorPts, { x: 0, y: 0.8, z: 0 }, aspect, 34, 0.06);
    const cam = new THREE.PerspectiveCamera(34, aspect, 0.5, 260);
    const horiz = Math.cos(0.62) * dist;
    cam.position.set(Math.sin(0.58) * horiz, 0.8 + Math.sin(0.62) * dist, Math.cos(0.58) * horiz);
    cam.lookAt(0, 0.8, 0);
    cam.updateMatrixWorld();
    for (const pt of floorPts) {
      const p = new THREE.Vector3(pt.x, pt.y, pt.z).project(cam);
      assert.ok(Math.abs(p.x) <= 0.99 && Math.abs(p.y) <= 0.99, `${label}: point (${pt.x},${pt.y},${pt.z}) outside viewport (${p.x},${p.y})`);
    }
  }

  // Tall 10-floor tower fit centers on whole building height.
  const floorCount = 10;
  const openIndex = 1;
  const baseY = openIndex * FLOOR_DIMS.storeyHeight;
  const maxY = floorCount * FLOOR_DIMS.storeyHeight + 4.8 - baseY;
  const minY = -baseY;
  const centerY = (minY + maxY) * 0.5;
  const towerPts = [];
  for (const x of [-cx - 0.38, cx + 0.38]) {
    for (const z of [-cz - 0.38, cz + 0.38]) {
      for (const y of [minY, maxY]) towerPts.push({ x, y, z });
    }
  }
  const tDist = computeFitDistance(towerPts, { x: 0, y: centerY, z: 0 }, 900 / 480, 34, 0.06);
  const tCam = new THREE.PerspectiveCamera(34, 900 / 480, 0.5, 260);
  const tHoriz = Math.cos(0.62) * tDist;
  tCam.position.set(Math.sin(0.58) * tHoriz, centerY + Math.sin(0.62) * tDist, Math.cos(0.58) * tHoriz);
  tCam.lookAt(0, centerY, 0);
  tCam.updateMatrixWorld();
  for (const pt of towerPts) {
    const p = new THREE.Vector3(pt.x, pt.y, pt.z).project(tCam);
    assert.ok(Math.abs(p.x) <= 0.99 && Math.abs(p.y) <= 0.99, `tall tower corner outside viewport (${p.x},${p.y})`);
  }
});

test('wheel_normalization_ignores_zero_and_tower_hysteresis_prevents_mode_oscillation', () => {
  assert.equal(normalizeWheelDelta(0, 0), 0);
  assert.equal(normalizeWheelDelta(-0, 1), 0);
  assert.equal(normalizeWheelDelta(Number.NaN, 0), 0);
  assert.ok(normalizeWheelDelta(120, 0) > 0 && normalizeWheelDelta(120, 0) <= 6);
  assert.ok(normalizeWheelDelta(-3, 1) < 0 && normalizeWheelDelta(-3, 1) >= -6);

  // Hysteresis band [42, 48]: oscillating across midpoint 45 never alternates modes.
  let mode = false;
  for (const [dist, delta] of [[44, 1], [46, 2], [45, -1], [47, 2], [44, -3]]) {
    mode = nextTowerMode(mode, dist, delta, 48, 42);
    assert.equal(mode, false, 'stays in floor mode below enter threshold');
  }
  mode = nextTowerMode(mode, 48, 2, 48, 42);
  assert.equal(mode, true, 'enters tower mode at enter threshold');
  for (const [dist, delta] of [[47, -1], [44, -3], [46, 2], [43, -3]]) {
    mode = nextTowerMode(mode, dist, delta, 48, 42);
    assert.equal(mode, true, 'stays in tower mode above exit threshold');
  }
  mode = nextTowerMode(mode, 42, -1, 48, 42);
  assert.equal(mode, false, 'exits tower mode at exit threshold');
});

// D2.5: a closed stream is retried after 1 s, doubling to 30 s and staying there. The browser test
// `building_view_reconnects_a_closed_stream_with_backoff` proves the view waits these delays.
test('stream_reconnect_backoff_doubles_from_one_second_to_a_thirty_second_cap', () => {
  const delays = [RECONNECT_MIN_MS];
  while (delays.length < 8) delays.push(nextReconnectDelay(delays.at(-1)));
  assert.deepEqual(delays, [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
});

// Item 6b (`IMP3D-B2-G1-D2`): honest errand origin selection — only unambiguous 0 -> 1 increases
// with a single drawn origin in another office use that origin; ambiguous increases use the lift.
test('errand_origin_selection_uses_lift_for_ambiguous_increases_and_skips_same_count', () => {
  const deskToUnit = new Map([
    ['desk-a', 'unit-a'],
    ['desk-b', 'unit-b'],
    ['desk-c', 'unit-c'],
  ]);
  const resolve = id => deskToUnit.get(id) || null;

  // 0 -> 1 with a single drawn origin in another office -> origin office.
  assert.deepEqual(
    selectErrandOrigin(0, 1, ['desk-b'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: true, originUnitId: 'unit-b' }
  );
  // Existing parent open (1 -> 2) with unrelated new run -> ambiguous -> lift (null).
  assert.deepEqual(
    selectErrandOrigin(1, 2, ['desk-b'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: true, originUnitId: null }
  );
  // Multiple distinct origins on 0 -> 1 -> ambiguous -> lift (null).
  assert.deepEqual(
    selectErrandOrigin(0, 1, ['desk-b', 'desk-c'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: true, originUnitId: null }
  );
  // One drawn + one undrawn origin on 0 -> 1 -> ambiguous -> lift (null).
  assert.deepEqual(
    selectErrandOrigin(0, 1, ['desk-b', 'desk-undrawn'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: true, originUnitId: null }
  );
  // Jump > 1 (0 -> 2) -> ambiguous -> lift (null).
  assert.deepEqual(
    selectErrandOrigin(0, 2, ['desk-b'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: true, originUnitId: null }
  );
  // Same-count replacement (1 -> 1) -> no errand.
  assert.deepEqual(
    selectErrandOrigin(1, 1, ['desk-b'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: false, originUnitId: null }
  );
  // Work decrease (2 -> 1) -> no errand.
  assert.deepEqual(
    selectErrandOrigin(2, 1, ['desk-b'], 'desk-a', 'unit-a', resolve),
    { shouldSpawn: false, originUnitId: null }
  );
});
