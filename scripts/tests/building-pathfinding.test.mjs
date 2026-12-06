// Unit tests for Building view floor grid and path-finding (`plan/building-3d/03C`).
// Proves every errand path stays strictly on hallway and door cells, outside workers stay on
// hallway cells only, and idle wandering leaves an office only via its doorway. Also pins the
// stream reconnect backoff (`plan/building-3d/05` D2.5).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  CELL_KIND,
  MOVING_FIGURE_LIMIT,
  RECONNECT_MIN_MS,
  buildFloorGrid,
  nextReconnectDelay,
  planErrandPath,
  planHallwayPath,
  planWanderPath,
  worldToCell,
} from '../../assets/building/building-view.js';

const FULL_FLOOR_UNITS = [
  { id: 'n0', slot: 0, side: 'north' },
  { id: 'n1', slot: 1, side: 'north' },
  { id: 'n2', slot: 2, side: 'north' },
  { id: 'n3', slot: 3, side: 'north' },
  { id: 's0', slot: 4, side: 'south' },
  { id: 's1', slot: 5, side: 'south' },
  { id: 's2', slot: 6, side: 'south' },
  { id: 's3', slot: 7, side: 'south' },
];

test('every_errand_path_between_any_offices_or_lifts_stays_on_hallway_and_door_cells', () => {
  const grid = buildFloorGrid('offices', FULL_FLOOR_UNITS);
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
      // First cell is either lift or origin door; last cell is target door.
      const last = path[path.length - 1];
      assert.deepEqual(last, grid.doorsByUnit.get(target.id));
    }
  }
});

test('outside_worker_paths_stay_strictly_on_hallway_cells_and_never_enter_offices', () => {
  const grid = buildFloorGrid('offices', FULL_FLOOR_UNITS);
  const stops = [
    worldToCell(4.25, 7.25, grid.cols, grid.rows),
    worldToCell(10.75, 7.75, grid.cols, grid.rows),
    worldToCell(16.75, 7.25, grid.cols, grid.rows),
    worldToCell(23.75, 10.75, grid.cols, grid.rows),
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
  }
  // An office interior cell is unreachable for outside workers.
  const insideOffice = worldToCell(2.5, 2.5, grid.cols, grid.rows);
  assert.equal(grid.cells[insideOffice.row][insideOffice.col], CELL_KIND.OFFICE);
  assert.equal(planHallwayPath(grid, grid.liftCell, insideOffice), null);
});

test('idle_wander_path_exits_office_through_its_door_and_never_crosses_walls', () => {
  const grid = buildFloorGrid('offices', FULL_FLOOR_UNITS);
  const seatCell = worldToCell(2.0, 2.5, grid.cols, grid.rows);
  const teapointCell = worldToCell(24.25, 12.75, grid.cols, grid.rows);
  const path = planWanderPath(grid, seatCell, teapointCell);
  assert.ok(path && path.length > 10, 'wander path from office seat to teapoint exists');
  let crossedDoor = false;
  for (const cell of path) {
    const kind = grid.cells[cell.row][cell.col];
    assert.notEqual(kind, CELL_KIND.WALL, 'wander path must never cross a wall');
    if (kind === CELL_KIND.DOOR) crossedDoor = true;
  }
  assert.ok(crossedDoor, 'wander path must pass through the office doorway');
  assert.equal(MOVING_FIGURE_LIMIT, 40);
});

test('lobby_errand_path_from_lifts_stays_on_hallway_cells', () => {
  const grid = buildFloorGrid('lobby', [{ id: 'root', slot: 0, side: 'lobby' }]);
  const path = planErrandPath(grid, null, 'root');
  assert.ok(path && path.length >= 2);
  for (const cell of path) {
    assert.equal(grid.cells[cell.row][cell.col], CELL_KIND.HALLWAY);
  }
});

// D2.5: a closed stream is retried after 1 s, doubling to 30 s and staying there. The browser test
// `building_view_reconnects_a_closed_stream_with_backoff` proves the view waits these delays.
test('stream_reconnect_backoff_doubles_from_one_second_to_a_thirty_second_cap', () => {
  const delays = [RECONNECT_MIN_MS];
  while (delays.length < 8) delays.push(nextReconnectDelay(delays.at(-1)));
  assert.deepEqual(delays, [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
});
