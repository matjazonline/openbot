// Building view controller (`plan/building-3d/02B`, `02C`, `03A`, `03B`, `03C`):
// reads `#dw-building-data`, mounts the 3D scene via `scene-kit.js`, owns camera pan/zoom/clamping,
// picking, selection, refresh preservation, SSE live updates, grid path-finding, errands, idle
// wandering, outside workers, reduced motion, WebGL fallback, and clean teardown.
import * as THREE from './three-0.170.0.module.min.js';
const {
  createSceneKit,
  preloadModels,
  SCENE_MODELS,
  FLOOR_DIMS,
  MOVING_FIGURE_LIMIT,
} = await import(`./scene-kit.js${new URL(import.meta.url).search}`);

export { MOVING_FIGURE_LIMIT };

export const GRID_STEP = 0.5;
export const CELL_KIND = Object.freeze({
  WALL: 'wall',
  HALLWAY: 'hallway',
  DOOR: 'door',
  OFFICE: 'office',
});

const LIFT_WORLD = Object.freeze({ x: 23.75, z: 1.75 });
const HALLWAY_STOPS = Object.freeze([
  { x: 4.25, z: 7.25 },
  { x: 10.75, z: 7.75 },
  { x: 16.75, z: 7.25 },
  { x: 23.25, z: 7.75 },
  { x: 23.75, z: 10.75 },
]);
const WANDER_TARGETS = Object.freeze([
  { x: 24.25, z: 12.75 }, // teapoint / water cooler
  { x: 23.25, z: 10.25 }, // lounge sofa
  { x: 22.75, z: 7.25 },  // hallway plant / totem
]);
const OUTSIDE_KINDS = Object.freeze(['cleaner', 'courier', 'builder']);

const CAMERA_BOUNDS = Object.freeze({
  minX: -16,
  maxX: 16,
  minZ: -12,
  maxZ: 12,
  minDist: 10,
  maxDist: 66,
  defaultDist: 30,
  nearMax: 20,
  farMin: 46,
});

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

export function worldToCell(x, z, cols = Math.round(FLOOR_DIMS.width / GRID_STEP), rows = Math.round(FLOOR_DIMS.depth / GRID_STEP)) {
  return {
    col: clamp(Math.floor(x / GRID_STEP), 0, cols - 1),
    row: clamp(Math.floor(z / GRID_STEP), 0, rows - 1),
  };
}

export function cellToWorld(cell) {
  return {
    x: (cell.col + 0.5) * GRID_STEP,
    z: (cell.row + 0.5) * GRID_STEP,
  };
}

/**
 * Pure deterministic floor grid for path-finding (`plan/building-3d/03C`).
 * Guarantees solid WALL boundaries between offices and along the hallway except at DOOR cells.
 */
export function buildFloorGrid(floorKind, units = []) {
  const cols = Math.round(FLOOR_DIMS.width / GRID_STEP);
  const rows = Math.round(FLOOR_DIMS.depth / GRID_STEP);
  const cells = Array.from({ length: rows }, () => Array(cols).fill(CELL_KIND.WALL));
  const doorsByUnit = new Map();

  if (floorKind === 'lobby') {
    for (let r = 1; r < rows - 1; r++) {
      for (let c = 1; c < cols - 1; c++) {
        cells[r][c] = CELL_KIND.HALLWAY;
      }
    }
    for (const unit of units) {
      doorsByUnit.set(unit.id, worldToCell(11.25, 7.25, cols, rows));
    }
    return { cols, rows, cells, doorsByUnit, liftCell: worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows) };
  }

  // Central corridor (z in [hallMinZ, hallMaxZ)) and east lift/lounge wing (x in [22, 25.5)).
  for (let r = 1; r < rows - 1; r++) {
    const z = (r + 0.5) * GRID_STEP;
    for (let c = 1; c < cols - 1; c++) {
      const x = (c + 0.5) * GRID_STEP;
      if ((z >= FLOOR_DIMS.hallMinZ && z < FLOOR_DIMS.hallMaxZ) || x >= 22.0) {
        cells[r][c] = CELL_KIND.HALLWAY;
      }
    }
  }

  const northDoorRow = Math.floor((FLOOR_DIMS.hallMinZ - 0.01) / GRID_STEP); // row 12 (z = 6.25)
  const southDoorRow = Math.floor(FLOOR_DIMS.hallMaxZ / GRID_STEP);          // row 17 (z = 8.75)

  for (const unit of units) {
    if (unit.side === 'lobby') continue;
    const originX = (unit.slot % 4) * FLOOR_DIMS.officeWidth;
    const endX = originX + FLOOR_DIMS.officeWidth;
    const startCol = Math.max(1, Math.floor((originX + 0.01) / GRID_STEP));
    const endCol = Math.min(cols - 2, Math.floor((endX - 0.51) / GRID_STEP)); // leaves divider col as WALL
    const doorX = originX + FLOOR_DIMS.officeWidth * 0.5;
    const doorRow = unit.side === 'north' ? northDoorRow : southDoorRow;
    const rowStart = unit.side === 'north' ? 1 : southDoorRow + 1;
    const rowEnd = unit.side === 'north' ? northDoorRow - 1 : rows - 2;

    for (let r = rowStart; r <= rowEnd; r++) {
      for (let c = startCol; c <= endCol; c++) {
        cells[r][c] = CELL_KIND.OFFICE;
      }
    }
    let primaryDoor = null;
    for (let c = startCol; c <= endCol; c++) {
      const x = (c + 0.5) * GRID_STEP;
      if (Math.abs(x - doorX) <= 0.55) {
        cells[doorRow][c] = CELL_KIND.DOOR;
        if (!primaryDoor) primaryDoor = { col: c, row: doorRow };
      }
    }
    if (!primaryDoor) {
      const fallbackCol = clamp(Math.floor(doorX / GRID_STEP), startCol, endCol);
      cells[doorRow][fallbackCol] = CELL_KIND.DOOR;
      primaryDoor = { col: fallbackCol, row: doorRow };
    }
    doorsByUnit.set(unit.id, primaryDoor);
  }

  return {
    cols,
    rows,
    cells,
    doorsByUnit,
    liftCell: worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows),
  };
}

/**
 * 4-connected BFS shortest path restricted strictly to `allowedKinds`.
 * Returns an array of `{ col, row }` cells from `start` to `goal` (inclusive), or `null`.
 */
export function findFloorPath(grid, start, goal, allowedKinds) {
  if (!grid || !start || !goal) return null;
  const inBounds = (c, r) => c >= 0 && c < grid.cols && r >= 0 && r < grid.rows;
  if (!inBounds(start.col, start.row) || !inBounds(goal.col, goal.row)) return null;
  if (!allowedKinds.has(grid.cells[start.row][start.col])) return null;
  if (!allowedKinds.has(grid.cells[goal.row][goal.col])) return null;

  const key = (c, r) => r * grid.cols + c;
  const startKey = key(start.col, start.row);
  const goalKey = key(goal.col, goal.row);
  if (startKey === goalKey) return [{ col: start.col, row: start.row }];

  const visited = new Uint8Array(grid.cols * grid.rows);
  const parent = new Int32Array(grid.cols * grid.rows).fill(-1);
  const queue = [startKey];
  visited[startKey] = 1;
  const dirs = [[1, 0], [-1, 0], [0, 1], [0, -1]];

  let head = 0;
  while (head < queue.length) {
    const cur = queue[head++];
    if (cur === goalKey) break;
    const cc = cur % grid.cols;
    const cr = (cur - cc) / grid.cols;
    for (const [dc, dr] of dirs) {
      const nc = cc + dc;
      const nr = cr + dr;
      if (!inBounds(nc, nr)) continue;
      const nk = key(nc, nr);
      if (visited[nk]) continue;
      if (!allowedKinds.has(grid.cells[nr][nc])) continue;
      visited[nk] = 1;
      parent[nk] = cur;
      queue.push(nk);
    }
  }

  if (!visited[goalKey]) return null;
  const path = [];
  for (let cur = goalKey; cur !== -1; cur = parent[cur]) {
    const c = cur % grid.cols;
    const r = (cur - c) / grid.cols;
    path.push({ col: c, row: r });
  }
  path.reverse();
  return path;
}

const ERRAND_ALLOWED = new Set([CELL_KIND.HALLWAY, CELL_KIND.DOOR]);
const HALLWAY_ALLOWED = new Set([CELL_KIND.HALLWAY]);
const WANDER_ALLOWED = new Set([CELL_KIND.OFFICE, CELL_KIND.DOOR, CELL_KIND.HALLWAY]);

/**
 * Plan an errand path from `originUnitId` (or the lifts if `originUnitId` is null/off-floor/same
 * office) to `targetUnitId`. Every returned cell is strictly `HALLWAY` or `DOOR`.
 */
export function planErrandPath(grid, originUnitId, targetUnitId) {
  const targetDoor = grid.doorsByUnit.get(targetUnitId);
  if (!targetDoor) return null;
  const originDoor = originUnitId && originUnitId !== targetUnitId
    ? grid.doorsByUnit.get(originUnitId)
    : null;
  const start = originDoor || grid.liftCell;
  return findFloorPath(grid, start, targetDoor, ERRAND_ALLOWED);
}

/**
 * Plan an outside-worker path strictly along `HALLWAY` cells (never enters any office or doorway).
 */
export function planHallwayPath(grid, startCell, goalCell) {
  return findFloorPath(grid, startCell, goalCell, HALLWAY_ALLOWED);
}

/**
 * Plan an idle-wandering path for an inactive agent from its office seat to a hallway target.
 */
export function planWanderPath(grid, startCell, goalCell) {
  return findFloorPath(grid, startCell, goalCell, WANDER_ALLOWED);
}

function cameraRange(distance) {
  if (distance >= CAMERA_BOUNDS.farMin) return 'far';
  if (distance <= CAMERA_BOUNDS.nearMax) return 'near';
  return 'middle';
}

function currentTheme() {
  const explicit = document.documentElement.dataset.theme;
  if (explicit === 'dark' || explicit === 'night' || explicit === 'business') return 'dark';
  if (explicit === 'light' || explicit === 'corporate') return 'light';
  return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function readData(host) {
  const script = host.querySelector('#dw-building-data');
  if (!script) return null;
  try {
    return JSON.parse(script.textContent || '{}');
  } catch {
    return null;
  }
}

// A desk's work reduced to presence, in `DeskWork`'s serde field order.
const NO_WORK = Object.freeze({
  queued: 0,
  working: 0,
  awaiting_review: 0,
  needs_attention: 0,
  waiting: 0,
  open_total: 0,
  origin_desks: [],
});

// The document's structure: everything but its work (`plan/building-3d/05` D1.2). Work is reduced
// to presence, exactly as the server's `structure_key` does: a shown desk's work becomes `NO_WORK`,
// a shown seat state `false`, and every shown open-work or working-agent count `0`. Two documents
// with equal keys differ only in work. The browser fixture export checks this string is byte for
// byte the server's.
export function structureKey(doc) {
  if (!doc) return null;
  const key = JSON.parse(JSON.stringify(doc));
  const presence = (counts) => {
    if (!counts) return;
    if (counts.open_work != null) counts.open_work = 0;
    if (counts.working_agents != null) counts.working_agents = 0;
  };
  presence(key.building);
  for (const floor of key.building?.floors || []) presence(floor);
  presence(key.floor);
  for (const unit of key.floor?.units || []) {
    for (const desk of unit.desks || []) {
      if (desk.work != null) desk.work = { ...NO_WORK, origin_desks: [] };
      for (const seat of desk.seats || []) {
        if (seat.active != null) seat.active = false;
      }
    }
  }
  return JSON.stringify(key);
}

// A closed stream is retried after 1 s, doubling to 30 s (`plan/building-3d/05` D2.5).
export const RECONNECT_MIN_MS = 1000;
const RECONNECT_MAX_MS = 30000;

export function nextReconnectDelay(delay) {
  return Math.min(delay * 2, RECONNECT_MAX_MS);
}

function formatWorkBadge(work) {
  if (!work) return null;
  if (work.needs_attention > 0) return { cls: 'attention', text: `${work.needs_attention} attention` };
  if (work.awaiting_review > 0) return { cls: 'review', text: `${work.awaiting_review} review` };
  if (work.working > 0 || work.queued > 0) return { cls: 'working', text: `${work.working + work.queued} active` };
  return null;
}

export function mountBuilding(host) {
  const stage = host.querySelector('[data-dw-building-stage]');
  const fallbackNotice = host.querySelector('[data-dw-building-fallback]');
  const rangeLabel = host.querySelector('[data-dw-building-range]');
  const motionQuery = window.matchMedia?.('(prefers-reduced-motion: reduce)');

  const state = {
    doc: readData(host),
    camera: { x: 0, z: 0, distance: CAMERA_BOUNDS.defaultDist },
    selection: {
      departmentId: host.dataset.dwSelected || null,
      deskId: null,
      agentId: null,
      highlightedSeats: 0,
    },
    webgl: false,
    reducedMotion: Boolean(motionQuery?.matches),
    modelsLoaded: { static: false, rigged: false, count: 0 },
    movingFigures: 0,
    errandCount: 0,
    errandFlashes: 0,
    streamUrl: null,
    // The stream owns the open floor from its first `floor` frame until its next error (D2.1).
    live: false,
    sceneBuilds: 0,
    stopped: false,
  };

  let renderer = null;
  let camera = null;
  let kit = null;
  let built = null;
  let floorGrid = null;
  let rafId = 0;
  let lastFrameTime = 0;
  let needsRender = true;
  let renderCount = 0;
  let mixerTicks = 0;
  let eventSource = null;
  let streamErrored = false;
  // The structure key of the page's embedded document, and the keys the view last asked a region
  // refresh for (a stream frame) and last reconnected for (a page document): each distinct key
  // acts at most once, so a page and stream that disagree cannot loop (D2.2, D2.4).
  let pageKey = structureKey(state.doc);
  let refreshedFor = null;
  let reconnectedFor = null;
  let reconnectDelay = RECONNECT_MIN_MS;
  let reconnectTimer = 0;
  let everLive = false;
  let outageRefreshed = false;
  let actorSeq = 0;
  let outsideCooldown = 2.0;
  let wanderCooldown = 4.5;
  const errands = [];
  const outsideWorkers = [];
  const wanderers = [];
  const cleanups = [];

  function totalMovingFigures() {
    return errands.length + outsideWorkers.length + wanderers.length;
  }

  function clearActorList(list) {
    while (list.length > 0) {
      const actor = list.pop();
      if (actor.holder) built?.removeActor(actor.holder);
    }
  }

  function restoreWanderer(w) {
    if (w.seat?.robotHolder) {
      w.seat.robotHolder.position.set(w.seat.homeX, 0, w.seat.homeZ);
      w.seat.robotHolder.rotation.y = 0.25;
      built?.setActorPose(w.seat.robotHolder, 'Idle');
    }
  }

  function resetActors() {
    clearActorList(errands);
    clearActorList(outsideWorkers);
    while (wanderers.length > 0) restoreWanderer(wanderers.pop());
    state.movingFigures = 0;
    state.errandCount = 0;
  }

  function evictDecorativeActor() {
    if (outsideWorkers.length > 0) {
      const removed = outsideWorkers.pop();
      if (removed.holder) built?.removeActor(removed.holder);
      return true;
    }
    if (wanderers.length > 0) {
      restoreWanderer(wanderers.pop());
      return true;
    }
    return false;
  }

  function spawnErrand(targetDeskId, originDeskIds = []) {
    if (!built || !floorGrid) return;
    if (state.reducedMotion) {
      built.flashErrandMark(targetDeskId);
      state.errandFlashes++;
      needsRender = true;
      return;
    }
    const targetDesk = built.desksById.get(targetDeskId);
    if (!targetDesk) return;
    let originUnitId = null;
    for (const oid of originDeskIds || []) {
      const originDesk = built.desksById.get(oid);
      if (originDesk && originDesk.departmentId !== targetDesk.departmentId) {
        originUnitId = originDesk.departmentId;
        break;
      }
    }
    const cellPath = planErrandPath(floorGrid, originUnitId, targetDesk.departmentId);
    if (!cellPath || cellPath.length === 0) return;

    while (totalMovingFigures() >= MOVING_FIGURE_LIMIT) {
      if (!evictDecorativeActor()) return;
    }
    const points = cellPath.map(cellToWorld);
    const start = points[0];
    const holder = built.placeModel('robot', start.x, start.z, 0, 0, {
      pose: 'Walk',
      carryBox: true,
    });
    if (!holder) return;
    errands.push({
      id: `errand-${++actorSeq}`,
      holder,
      points,
      index: 0,
      x: start.x,
      z: start.z,
      pauseLeft: 0,
    });
    state.errandCount = errands.length;
    state.movingFigures = totalMovingFigures();
    needsRender = true;
  }

  function spawnOutsideWorker() {
    if (!built || !floorGrid || state.reducedMotion) return;
    if (state.doc?.floor?.kind !== 'offices') return;
    if (outsideWorkers.length >= 3 || totalMovingFigures() >= MOVING_FIGURE_LIMIT) return;
    const stop = HALLWAY_STOPS[Math.floor(Math.random() * HALLWAY_STOPS.length)];
    const goalCell = worldToCell(stop.x, stop.z, floorGrid.cols, floorGrid.rows);
    const outPath = planHallwayPath(floorGrid, floorGrid.liftCell, goalCell);
    if (!outPath || outPath.length < 2) return;
    const points = outPath.map(cellToWorld);
    const start = points[0];
    const modelKey = OUTSIDE_KINDS[actorSeq % OUTSIDE_KINDS.length];
    const holder = built.placeModel(modelKey, start.x, start.z, 0, 0, { pose: 'Walk' });
    if (!holder) return;
    outsideWorkers.push({
      id: `outside-${++actorSeq}`,
      holder,
      points,
      index: 0,
      x: start.x,
      z: start.z,
      pauseLeft: 0,
      returning: false,
    });
    state.movingFigures = totalMovingFigures();
    needsRender = true;
  }

  function spawnIdleWanderer() {
    if (!built || !floorGrid || state.reducedMotion) return;
    if (wanderers.length >= 2 || totalMovingFigures() >= MOVING_FIGURE_LIMIT) return;
    const activeWandering = new Set(wanderers.map(w => w.seat));
    const candidates = [];
    for (const [agentId, seats] of built.seatsByAgent.entries()) {
      if (seats.some(s => s.active)) continue;
      for (const seat of seats) {
        if (seat.robotHolder && !activeWandering.has(seat)) candidates.push({ agentId, seat });
      }
    }
    if (candidates.length === 0) return;
    const pick = candidates[Math.floor(Math.random() * candidates.length)];
    const target = WANDER_TARGETS[Math.floor(Math.random() * WANDER_TARGETS.length)];
    const startCell = worldToCell(pick.seat.homeX, pick.seat.homeZ, floorGrid.cols, floorGrid.rows);
    const goalCell = worldToCell(target.x, target.z, floorGrid.cols, floorGrid.rows);
    const cellPath = planWanderPath(floorGrid, startCell, goalCell);
    if (!cellPath || cellPath.length < 2) return;
    const points = cellPath.map(cellToWorld);
    built.setActorPose(pick.seat.robotHolder, 'Walk');
    wanderers.push({
      id: `wander-${++actorSeq}`,
      agentId: pick.agentId,
      seat: pick.seat,
      points,
      index: 0,
      x: pick.seat.homeX,
      z: pick.seat.homeZ,
      pauseLeft: 0,
      returning: false,
    });
    state.movingFigures = totalMovingFigures();
    needsRender = true;
  }

  function recallWanderersForAgents(agentIds) {
    if (!agentIds?.length || wanderers.length === 0) return;
    const busy = new Set(agentIds);
    for (let i = wanderers.length - 1; i >= 0; i--) {
      if (busy.has(wanderers[i].agentId)) {
        restoreWanderer(wanderers[i]);
        wanderers.splice(i, 1);
      }
    }
    state.movingFigures = totalMovingFigures();
  }

  function advanceAlongPoints(actor, holder, speed, dt) {
    if (actor.pauseLeft > 0) {
      actor.pauseLeft = Math.max(0, actor.pauseLeft - dt);
      return actor.pauseLeft === 0 ? 'paused_done' : 'pausing';
    }
    const target = actor.points[actor.index + 1];
    if (!target) return 'arrived';
    const dx = target.x - actor.x;
    const dz = target.z - actor.z;
    const dist = Math.hypot(dx, dz);
    const step = speed * dt;
    if (dist <= step) {
      actor.x = target.x;
      actor.z = target.z;
      actor.index++;
    } else {
      actor.x += (dx / dist) * step;
      actor.z += (dz / dist) * step;
    }
    if (holder) {
      holder.position.x = actor.x;
      holder.position.z = actor.z;
      if (dist > 0.001) holder.rotation.y = Math.atan2(dx, dz);
    }
    return actor.index >= actor.points.length - 1 ? 'arrived' : 'moving';
  }

  function tickMovement(dt) {
    if (state.reducedMotion || !built || !floorGrid) return;
    let movedAny = false;

    for (let i = errands.length - 1; i >= 0; i--) {
      const e = errands[i];
      const res = advanceAlongPoints(e, e.holder, 3.1, dt);
      if (res === 'moving') movedAny = true;
      else if (res === 'arrived') {
        built.removeActor(e.holder);
        errands.splice(i, 1);
        movedAny = true;
      }
    }

    for (let i = outsideWorkers.length - 1; i >= 0; i--) {
      const w = outsideWorkers[i];
      const res = advanceAlongPoints(w, w.holder, 1.85, dt);
      if (res === 'moving') movedAny = true;
      else if (res === 'arrived') {
        if (!w.returning) {
          w.returning = true;
          w.pauseLeft = 2.0;
          w.points = [...w.points].reverse();
          w.index = 0;
          built.setActorPose(w.holder, 'Idle');
        } else {
          built.removeActor(w.holder);
          outsideWorkers.splice(i, 1);
        }
        movedAny = true;
      } else if (res === 'paused_done') {
        built.setActorPose(w.holder, 'Walk');
      }
    }

    for (let i = wanderers.length - 1; i >= 0; i--) {
      const w = wanderers[i];
      const res = advanceAlongPoints(w, w.seat?.robotHolder, 1.7, dt);
      if (res === 'moving') movedAny = true;
      else if (res === 'arrived') {
        if (!w.returning) {
          w.returning = true;
          w.pauseLeft = 2.2;
          w.points = [...w.points].reverse();
          w.index = 0;
          built.setActorPose(w.seat?.robotHolder, 'Idle');
        } else {
          restoreWanderer(w);
          wanderers.splice(i, 1);
        }
        movedAny = true;
      } else if (res === 'paused_done') {
        built.setActorPose(w.seat?.robotHolder, 'Walk');
      }
    }

    outsideCooldown -= dt;
    if (outsideCooldown <= 0) {
      outsideCooldown = 4.5 + Math.random() * 2.5;
      spawnOutsideWorker();
    }
    wanderCooldown -= dt;
    if (wanderCooldown <= 0) {
      wanderCooldown = 5.5 + Math.random() * 3.5;
      spawnIdleWanderer();
    }

    state.errandCount = errands.length;
    state.movingFigures = totalMovingFigures();
    if (movedAny) needsRender = true;
  }

  function syncCamera() {
    if (!camera) return;
    const { x, z, distance } = state.camera;
    const elev = 0.62;
    const az = 0.58;
    const horiz = Math.cos(elev) * distance;
    camera.position.set(x + Math.sin(az) * horiz, Math.sin(elev) * distance, z + Math.cos(az) * horiz);
    camera.lookAt(x, 0.8, z);
    camera.updateMatrixWorld();
    if (built) built.setTowerMode(cameraRange(distance) === 'far');
    needsRender = true;
  }

  function projectToCanvas(worldPos) {
    if (!camera || !worldPos) return null;
    const projected = worldPos.clone().project(camera);
    const u = (projected.x + 1) * 0.5;
    const v = (1 - projected.y) * 0.5;
    if (projected.z < -1 || projected.z > 1) return null;
    return [Number(u.toFixed(3)), Number(v.toFixed(3))];
  }

  function syncSeatButtons() {
    for (const el of host.querySelectorAll('[data-dw-building-seat]')) {
      el.classList.toggle(
        'selected',
        Boolean(state.selection.agentId && el.dataset.dwBuildingSeat === state.selection.agentId)
      );
    }
  }

  function figurePositionsSnapshot() {
    const out = {};
    if (built) {
      for (const [key, seat] of built.seatsByDeskAgent.entries()) {
        const pos = seat.robotHolder?.position;
        out[`seat:${key}`] = [
          Number((pos ? pos.x : seat.homeX).toFixed(2)),
          Number((pos ? pos.z : seat.homeZ).toFixed(2)),
        ];
      }
    }
    for (const e of errands) out[e.id] = [Number(e.x.toFixed(2)), Number(e.z.toFixed(2))];
    for (const w of outsideWorkers) out[w.id] = [Number(w.x.toFixed(2)), Number(w.z.toFixed(2))];
    return out;
  }

  function writeStateAttribute() {
    const doc = state.doc;
    const desks = {};
    const seatPoints = {};
    if (doc?.floor?.units) {
      for (const unit of doc.floor.units) {
        for (const desk of unit.desks || []) {
          const builtDesk = built?.desksById.get(desk.id);
          desks[desk.id] = {
            department_id: unit.id,
            readable: desk.readable,
            open_total: desk.work ? desk.work.open_total : null,
            queued: desk.work ? desk.work.queued : null,
            working: desk.work ? desk.work.working : null,
            awaiting_review: desk.work ? desk.work.awaiting_review : null,
            needs_attention: desk.work ? desk.work.needs_attention : null,
            active_seats: (desk.seats || []).filter(s => s.active === true).map(s => s.agent_id),
            screen: builtDesk ? projectToCanvas(builtDesk.worldPos) : null,
          };
          for (const seat of desk.seats || []) {
            const builtSeat = built?.seatsByDeskAgent.get(`${desk.id}:${seat.agent_id}`);
            if (builtSeat) {
              seatPoints[`${desk.id}:${seat.agent_id}`] = projectToCanvas(builtSeat.worldPos);
            }
          }
        }
      }
    }
    const range = cameraRange(state.camera.distance);
    if (rangeLabel) {
      rangeLabel.textContent = range === 'far' ? 'Tower' : range === 'near' ? 'Office' : 'Floor';
    }
    const floorCount = doc?.building?.floor_count ?? 0;
    const openFloor = doc?.floor?.index ?? null;
    const upperVisible = Boolean(built?.isUpperStoreysVisible());
    host.dataset.dwBuildingState = JSON.stringify({
      mounted: !state.stopped,
      webgl: state.webgl,
      open_floor: openFloor,
      floor_count: floorCount,
      camera_range: range,
      tower_mode: range === 'far',
      upper_storeys_visible: upperVisible,
      visible_storeys: upperVisible ? floorCount : (openFloor != null ? openFloor + 1 : 0),
      storey_lit_windows: built ? built.storeyLitWindows() : {},
      camera: {
        x: Number(state.camera.x.toFixed(2)),
        z: Number(state.camera.z.toFixed(2)),
        distance: Number(state.camera.distance.toFixed(2)),
      },
      selection: {
        department_id: state.selection.departmentId,
        desk_id: state.selection.deskId,
        agent_id: state.selection.agentId,
        highlighted_seats: state.selection.highlightedSeats,
      },
      offices: (doc?.floor?.units || []).map(u => u.id),
      desks,
      seat_points: seatPoints,
      models_loaded: state.modelsLoaded,
      reduced_motion: state.reducedMotion,
      moving_figures: state.movingFigures,
      errand_count: state.errandCount,
      errand_flashes: state.errandFlashes,
      stream_url: state.streamUrl,
      live: state.live,
      scene_builds: state.sceneBuilds,
      figure_positions: figurePositionsSnapshot(),
      render_count: renderCount,
      mixer_ticks: mixerTicks,
    });
  }

  function updateSelection(next) {
    state.selection = { ...state.selection, ...next };
    if (built) {
      state.selection.highlightedSeats = built.updateSelection(state.selection);
      needsRender = true;
    } else if (state.selection.agentId && state.doc?.floor?.units) {
      let count = 0;
      for (const unit of state.doc.floor.units) {
        for (const desk of unit.desks || []) {
          for (const seat of desk.seats || []) {
            if (seat.agent_id === state.selection.agentId) count++;
          }
        }
      }
      state.selection.highlightedSeats = count;
    } else {
      state.selection.highlightedSeats = 0;
    }
    syncSeatButtons();
    writeStateAttribute();
  }

  function triggerDepartmentSelect(departmentId) {
    if (!departmentId || host.dataset.dwSelected === departmentId) return;
    const link = host.querySelector(`[data-dw-building-office-select="${departmentId}"]`);
    if (link) link.click();
  }

  function rebuildScene() {
    if (!kit || !state.doc) return;
    resetActors();
    floorGrid = buildFloorGrid(state.doc.floor?.kind || 'offices', state.doc.floor?.units || []);
    built = kit.buildBuilding(state.doc, state.selection);
    state.sceneBuilds++;
    state.selection.highlightedSeats = built.updateSelection(state.selection);
    syncCamera();
    syncSeatButtons();
    needsRender = true;
    writeStateAttribute();
  }

  function findDeskItem(deskId) {
    const target = String(deskId);
    for (const el of host.querySelectorAll('[data-dw-building-desk-item]')) {
      if (el.dataset.dwBuildingDeskItem === target) return el;
    }
    return null;
  }

  function syncLiftWorkDom(floorIndex, workingAgents) {
    if (floorIndex == null) return;
    const key = String(floorIndex);
    let badge = null;
    for (const el of host.querySelectorAll('[data-dw-lift-work]')) {
      if (el.dataset.dwLiftWork === key) {
        badge = el;
        break;
      }
    }
    if (workingAgents == null) {
      if (badge) badge.remove();
      return;
    }
    if (badge) {
      badge.textContent = `${workingAgents} working`;
      return;
    }
    let liftItem = null;
    for (const li of host.querySelectorAll('[data-dw-lift-floor]')) {
      if (li.dataset.dwLiftFloor === key) {
        liftItem = li;
        break;
      }
    }
    const link = liftItem?.querySelector('.dw-building-lift-link');
    if (link) {
      const span = document.createElement('span');
      span.className = 'dw-building-lift-work';
      span.dataset.dwLiftWork = key;
      span.textContent = `${workingAgents} working`;
      link.append(span);
    }
  }

  function syncListDeskDom(deskId, work, activeAgentIds, floorIndex, floorWorkingAgents) {
    const deskItem = findDeskItem(deskId);
    if (deskItem) {
      const head = deskItem.querySelector('.dw-building-desk-head');
      if (head) {
        const existing = head.querySelector('.dw-building-work');
        const badge = formatWorkBadge(work);
        if (badge) {
          const span = existing || document.createElement('span');
          span.className = `dw-building-work ${badge.cls}`;
          span.textContent = badge.text;
          if (!existing) head.append(span);
        } else if (existing) {
          existing.remove();
        }
      }
      const activeSet = new Set(activeAgentIds || []);
      for (const btn of deskItem.querySelectorAll('[data-dw-building-seat]')) {
        const isActive = Boolean(work && activeSet.has(btn.dataset.dwBuildingSeat));
        btn.classList.toggle('active', isActive);
        const baseName = btn.textContent.replace(/ · at work$/, '');
        btn.textContent = isActive ? `${baseName} · at work` : baseName;
      }
    }
    if (floorIndex !== undefined && floorWorkingAgents !== undefined) {
      syncLiftWorkDom(floorIndex, floorWorkingAgents);
    }
  }

  function syncFloorDom(doc) {
    if (!doc) return;
    for (const unit of doc.floor?.units || []) {
      for (const desk of unit.desks || []) {
        const activeAgents = (desk.seats || [])
          .filter(s => s.active === true)
          .map(s => s.agent_id);
        syncListDeskDom(desk.id, desk.work || null, activeAgents);
      }
    }
    for (const fl of doc.building?.floors || []) {
      syncLiftWorkDom(fl.index, fl.working_agents ?? null);
    }
  }

  function applyDeskEvent(payload) {
    if (state.stopped || !state.doc || !payload) return;
    let prevOpenTotal = 0;
    let found = false;
    for (const unit of state.doc.floor?.units || []) {
      for (const desk of unit.desks || []) {
        if (desk.id === payload.desk_id) {
          found = true;
          prevOpenTotal = desk.work?.open_total || 0;
          desk.work = payload.work;
          const activeSet = new Set(payload.active_agents || []);
          for (const seat of desk.seats || []) {
            seat.active = payload.work ? activeSet.has(seat.agent_id) : null;
          }
        }
      }
    }
    if (!found) return;
    // The same fields the server's mirror patches (D1.1): the open floor's summary and projection.
    const floorIndex = payload.floor ?? state.doc.floor.index;
    const counted = [state.doc.building?.floors?.find(f => f.index === floorIndex)];
    if (state.doc.floor?.index === floorIndex) counted.push(state.doc.floor);
    for (const counts of counted) {
      if (!counts) continue;
      if (payload.floor_open_work !== undefined) counts.open_work = payload.floor_open_work;
      if (payload.floor_working_agents !== undefined) counts.working_agents = payload.floor_working_agents;
    }
    if (built) {
      built.applyDeskWork(payload.desk_id, payload.work, payload.active_agents);
      if (payload.floor_open_work !== undefined || payload.floor_working_agents !== undefined) {
        built.applyStoreyOpenWork(
          payload.floor ?? state.doc.floor.index,
          payload.floor_open_work,
          payload.floor_working_agents
        );
      }
      recallWanderersForAgents(payload.active_agents);
      const nextOpenTotal = payload.work?.open_total || 0;
      if (nextOpenTotal > prevOpenTotal) {
        spawnErrand(payload.desk_id, payload.origin_desks || payload.work?.origin_desks || []);
      }
      needsRender = true;
    }
    syncListDeskDom(
      payload.desk_id,
      payload.work,
      payload.active_agents,
      payload.floor ?? state.doc.floor.index,
      payload.floor_working_agents
    );
    writeStateAttribute();
  }

  // A document with a new structure or floor: replace it and rebuild the scene, keeping camera
  // and any selection still present (`03 Focused checks`).
  function replaceDocument(nextDoc) {
    state.doc = nextDoc;
    const units = nextDoc.floor?.units || [];
    if (state.selection.departmentId && !units.some(u => u.id === state.selection.departmentId)) {
      state.selection.departmentId = null;
    }
    const deskStillPresent = state.selection.deskId && units.some(u =>
      (u.desks || []).some(d => d.id === state.selection.deskId && d.readable)
    );
    if (!deskStillPresent) state.selection.deskId = null;
    const agentStillPresent = state.selection.agentId && units.some(u =>
      (u.desks || []).some(d => (d.seats || []).some(s => s.agent_id === state.selection.agentId))
    );
    if (!agentStillPresent) state.selection.agentId = null;

    syncFloorDom(nextDoc);
    if (state.webgl) rebuildScene();
    else updateSelection(state.selection);
  }

  // A document with the same structure: apply each changed desk through the `desk` event path, so
  // figures keep moving and rising work sends errands, then the storey and lift counts.
  function applyInPlace(nextDoc) {
    const floorIndex = nextDoc.floor?.index;
    const held = new Map();
    for (const unit of state.doc?.floor?.units || []) {
      for (const desk of unit.desks || []) held.set(desk.id, desk);
    }
    const activeOf = desk => (desk.seats || []).filter(s => s.active === true).map(s => s.agent_id);
    for (const unit of nextDoc.floor?.units || []) {
      for (const desk of unit.desks || []) {
        const before = held.get(desk.id);
        if (!desk.work || !before) continue;
        if (JSON.stringify(before.work) === JSON.stringify(desk.work)
          && JSON.stringify(activeOf(before)) === JSON.stringify(activeOf(desk))) continue;
        applyDeskEvent({
          floor: floorIndex,
          desk_id: desk.id,
          work: desk.work,
          active_agents: activeOf(desk),
          origin_desks: desk.work.origin_desks || [],
          floor_open_work: nextDoc.floor.open_work,
          floor_working_agents: nextDoc.floor.working_agents,
        });
      }
    }
    state.doc = nextDoc;
    if (built) {
      for (const fl of nextDoc.building?.floors || []) {
        built.applyStoreyOpenWork(fl.index, fl.open_work, fl.working_agents);
      }
      needsRender = true;
    }
    syncFloorDom(nextDoc);
    updateSelection(state.selection);
  }

  function requestStructureRefresh() {
    host.dispatchEvent(new CustomEvent('dw:building-structure', { bubbles: true }));
  }

  // The one way a document is taken, from the page (`source = 'page'`) or a `floor` event
  // (`source = 'stream'`), by `plan/building-3d/05` D2.2.
  function adoptDocument(nextDoc, source) {
    if (state.stopped || !nextDoc) return;
    const nextKey = structureKey(nextDoc);
    const heldKey = structureKey(state.doc);
    if (source === 'page') {
      pageKey = nextKey;
      if (state.live && state.doc?.floor?.index === nextDoc.floor?.index) {
        // The live stream owns this floor: keep its document, and restore the list and lift the
        // page swap just replaced with server HTML.
        syncFloorDom(state.doc);
        updateSelection(state.selection);
        if (nextKey !== heldKey && nextKey !== reconnectedFor) {
          // The page saw another structure: let a fresh first frame decide.
          reconnectedFor = nextKey;
          connectStream(state.streamUrl, { force: true });
        }
        return;
      }
    }
    if (nextKey === heldKey) applyInPlace(nextDoc);
    else replaceDocument(nextDoc);
    if (source === 'stream' && nextKey !== pageKey && nextKey !== refreshedFor) {
      // The list, lift names and inspector are server HTML: refresh the region once per key.
      refreshedFor = nextKey;
      requestStructureRefresh();
    }
  }

  // Closing an errored stream clears the shell's paused notice, unless the view is reconnecting the
  // same URL: then the notice stays until the new source opens.
  function closeStream({ retrying = false } = {}) {
    clearTimeout(reconnectTimer);
    reconnectTimer = 0;
    state.live = false;
    if (!eventSource) return;
    const closing = eventSource;
    eventSource = null;
    state.streamUrl = null;
    closing.close();
    if (streamErrored && !retrying) {
      streamErrored = false;
      host.dispatchEvent(new CustomEvent('htmx:sseOpen', { bubbles: true, detail: { source: closing } }));
    }
  }

  // A closed stream (a non-200 or a wrong content type on reconnect) is retried after 1 s,
  // doubling to 30 s; the first frame resets the delay (D2.5). Only a retry this timer makes
  // doubles it: a page update that reconnects first leaves the next retry at the same delay.
  function scheduleReconnect(es, url) {
    clearTimeout(reconnectTimer);
    const delay = reconnectDelay;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = 0;
      if (state.stopped || eventSource !== es) return;
      reconnectDelay = nextReconnectDelay(delay);
      connectStream(url, { force: true });
    }, delay);
  }

  function connectStream(url, { force = false } = {}) {
    if (state.stopped || !url || typeof EventSource === 'undefined') return;
    if (!force && eventSource && state.streamUrl === url && eventSource.readyState !== EventSource.CLOSED) return;
    const errored = streamErrored && state.streamUrl === url;
    closeStream({ retrying: errored });
    const es = new EventSource(url);
    eventSource = es;
    state.streamUrl = url;
    streamErrored = errored;
    let first = true;
    es.addEventListener('desk', event => {
      if (state.stopped || eventSource !== es) return;
      try {
        applyDeskEvent(JSON.parse(event.data));
      } catch { /* ignore malformed frame */ }
    });
    es.addEventListener('floor', event => {
      if (state.stopped || eventSource !== es) return;
      let doc;
      try {
        doc = JSON.parse(event.data);
      } catch {
        return;
      }
      if (first) {
        first = false;
        state.live = true;
        everLive = true;
        outageRefreshed = false;
        reconnectDelay = RECONNECT_MIN_MS;
      }
      adoptDocument(doc, 'stream');
    });
    es.onopen = () => {
      if (state.stopped || eventSource !== es) return;
      streamErrored = false;
      host.dispatchEvent(new CustomEvent('htmx:sseOpen', { bubbles: true, detail: { source: es } }));
    };
    es.onerror = () => {
      if (state.stopped || eventSource !== es) return;
      streamErrored = true;
      state.live = false;
      first = true;
      host.dispatchEvent(new CustomEvent('htmx:sseError', { bubbles: true, detail: { source: es } }));
      if (es.readyState === EventSource.CLOSED) {
        // Lost access shows only in the workspace's own 401/404 handling: ask it once per outage.
        if (everLive && !outageRefreshed) {
          outageRefreshed = true;
          requestStructureRefresh();
        }
        scheduleReconnect(es, url);
      }
      writeStateAttribute();
    };
    writeStateAttribute();
  }

  function stepZoom(delta) {
    state.camera.distance = clamp(state.camera.distance + delta, CAMERA_BOUNDS.minDist, CAMERA_BOUNDS.maxDist);
    syncCamera();
    writeStateAttribute();
  }

  function fitCamera() {
    state.camera = { x: 0, z: 0, distance: CAMERA_BOUNDS.defaultDist };
    syncCamera();
    writeStateAttribute();
  }

  function panBy(dxPx, dyPx) {
    const scale = state.camera.distance * 0.0022;
    state.camera.x = clamp(state.camera.x - dxPx * scale, CAMERA_BOUNDS.minX, CAMERA_BOUNDS.maxX);
    state.camera.z = clamp(state.camera.z - dyPx * scale, CAMERA_BOUNDS.minZ, CAMERA_BOUNDS.maxZ);
    syncCamera();
    writeStateAttribute();
  }

  function handlePick(clientX, clientY) {
    if (!renderer || !camera || !built || built.isUpperStoreysVisible()) return;
    const rect = renderer.domElement.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const ndc = new THREE.Vector2(
      ((clientX - rect.left) / rect.width) * 2 - 1,
      -((clientY - rect.top) / rect.height) * 2 + 1
    );
    const raycaster = new THREE.Raycaster();
    raycaster.setFromCamera(ndc, camera);
    const hits = raycaster.intersectObjects(built.pickables, true);
    const hit = hits.find(h => h.object?.userData?.kind);
    if (!hit) return;
    const data = hit.object.userData;
    if (data.kind === 'seat') {
      updateSelection({ departmentId: data.departmentId, deskId: data.deskId, agentId: data.agentId });
      triggerDepartmentSelect(data.departmentId);
    } else if (data.kind === 'desk') {
      if (!data.readable) return;
      updateSelection({ departmentId: data.departmentId, deskId: data.deskId, agentId: null });
      triggerDepartmentSelect(data.departmentId);
    } else if (data.kind === 'office') {
      updateSelection({ departmentId: data.departmentId, deskId: null, agentId: null });
      triggerDepartmentSelect(data.departmentId);
    }
  }

  function initWebGL() {
    if (!stage) return false;
    try {
      const canvas = document.createElement('canvas');
      canvas.className = 'dw-building-canvas';
      canvas.setAttribute('aria-hidden', 'true');
      const gl = canvas.getContext('webgl2', { antialias: true }) || canvas.getContext('webgl', { antialias: true });
      if (!gl) return false;

      renderer = new THREE.WebGLRenderer({ canvas, context: gl, antialias: true, powerPreference: 'default' });
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
      const w = Math.max(320, stage.clientWidth || 800);
      const h = Math.max(260, stage.clientHeight || 460);
      renderer.setSize(w, h, false);
      stage.replaceChildren(canvas);

      camera = new THREE.PerspectiveCamera(34, w / h, 0.5, 220);
      kit = createSceneKit(currentTheme(), { onRenderNeeded: () => { needsRender = true; } });
      state.webgl = true;
      if (fallbackNotice) fallbackNotice.hidden = true;

      const onContextLost = e => {
        e.preventDefault();
        state.webgl = false;
        cancelAnimationFrame(rafId);
        if (stage) stage.hidden = true;
        if (fallbackNotice) fallbackNotice.hidden = false;
        writeStateAttribute();
      };
      canvas.addEventListener('webglcontextlost', onContextLost);
      cleanups.push(() => canvas.removeEventListener('webglcontextlost', onContextLost));

      let dragging = false;
      let moved = false;
      let downX = 0;
      let downY = 0;
      let lastX = 0;
      let lastY = 0;
      const activePointers = new Map();
      let lastPinchDist = null;

      const onPointerDown = e => {
        if (e.pointerType === 'mouse' && e.button !== 0) return;
        activePointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (activePointers.size === 1) {
          dragging = true;
          moved = false;
          downX = e.clientX;
          downY = e.clientY;
          lastX = e.clientX;
          lastY = e.clientY;
        } else {
          dragging = false;
          moved = true;
          lastPinchDist = null;
        }
      };
      const onPointerMove = e => {
        if (!activePointers.has(e.pointerId)) return;
        activePointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
        if (activePointers.size === 2) {
          const [a, b] = [...activePointers.values()];
          const dist = Math.hypot(a.x - b.x, a.y - b.y);
          if (lastPinchDist != null) stepZoom((lastPinchDist - dist) * 0.08);
          lastPinchDist = dist;
          moved = true;
          return;
        }
        if (!dragging) return;
        const dx = e.clientX - lastX;
        const dy = e.clientY - lastY;
        lastX = e.clientX;
        lastY = e.clientY;
        if (!moved && Math.hypot(e.clientX - downX, e.clientY - downY) > 4) {
          moved = true;
        }
        if (moved) panBy(dx, dy);
      };
      const onPointerUp = e => {
        if (!activePointers.has(e.pointerId)) return;
        const wasClick = dragging && !moved && activePointers.size === 1;
        activePointers.delete(e.pointerId);
        if (activePointers.size < 2) lastPinchDist = null;
        if (activePointers.size === 0) dragging = false;
        if (wasClick) handlePick(e.clientX, e.clientY);
      };
      const onPointerCancel = e => {
        activePointers.delete(e.pointerId);
        if (activePointers.size < 2) lastPinchDist = null;
        if (activePointers.size === 0) {
          dragging = false;
          moved = true;
        }
      };
      const onWheel = e => {
        e.preventDefault();
        stepZoom(e.deltaY > 0 ? 4 : -4);
      };

      canvas.addEventListener('pointerdown', onPointerDown);
      window.addEventListener('pointermove', onPointerMove);
      window.addEventListener('pointerup', onPointerUp);
      window.addEventListener('pointercancel', onPointerCancel);
      canvas.addEventListener('wheel', onWheel, { passive: false });
      cleanups.push(() => {
        canvas.removeEventListener('pointerdown', onPointerDown);
        window.removeEventListener('pointermove', onPointerMove);
        window.removeEventListener('pointerup', onPointerUp);
        window.removeEventListener('pointercancel', onPointerCancel);
        canvas.removeEventListener('wheel', onWheel);
      });

      const ro = new ResizeObserver(() => {
        if (!renderer || !camera || state.stopped) return;
        const nw = Math.max(320, stage.clientWidth || 800);
        const nh = Math.max(260, stage.clientHeight || 460);
        renderer.setSize(nw, nh, false);
        camera.aspect = nw / nh;
        camera.updateProjectionMatrix();
        needsRender = true;
      });
      ro.observe(stage);
      cleanups.push(() => ro.disconnect());

      const themeObserver = new MutationObserver(() => {
        if (!kit || state.stopped) return;
        kit.setTheme(currentTheme());
        rebuildScene();
      });
      themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
      cleanups.push(() => themeObserver.disconnect());

      return true;
    } catch {
      state.webgl = false;
      return false;
    }
  }

  function renderLoop(ts) {
    if (state.stopped || !state.webgl || !renderer || !camera || !kit) return;
    const dt = lastFrameTime ? Math.min(0.1, (ts - lastFrameTime) / 1000) : 0.016;
    lastFrameTime = ts;
    if (!state.reducedMotion) {
      tickMovement(dt);
      if (built?.mixers?.length) {
        for (const mixer of built.mixers) mixer.update(dt);
        mixerTicks++;
        needsRender = true;
      }
    }
    if (needsRender) {
      renderer.render(kit.scene, camera);
      renderCount++;
      needsRender = false;
      if (state.reducedMotion || renderCount <= 2) {
        writeStateAttribute();
      }
    }
    rafId = requestAnimationFrame(renderLoop);
  }

  const onHostClick = e => {
    const zoomBtn = e.target.closest('[data-dw-building-zoom]');
    if (zoomBtn) {
      const action = zoomBtn.dataset.dwBuildingZoom;
      if (action === 'in') stepZoom(-6);
      else if (action === 'out') stepZoom(6);
      else if (action === 'fit') fitCamera();
      return;
    }
    const officeLink = e.target.closest('[data-dw-building-office-select]');
    if (officeLink && e.isTrusted) {
      updateSelection({
        departmentId: officeLink.dataset.dwBuildingOfficeSelect || null,
        deskId: null,
        agentId: null,
      });
      return;
    }
    const seatBtn = e.target.closest('[data-dw-building-seat]');
    if (seatBtn) {
      const agentId = seatBtn.dataset.dwBuildingSeat;
      const deskId = seatBtn.dataset.dwBuildingDesk || null;
      const deptId = seatBtn.dataset.dwBuildingDept || state.selection.departmentId;
      const nextAgent = state.selection.agentId === agentId ? null : agentId;
      updateSelection({
        departmentId: deptId,
        deskId: nextAgent ? deskId : null,
        agentId: nextAgent,
      });
      if (deptId) triggerDepartmentSelect(deptId);
    }
  };
  host.addEventListener('click', onHostClick);
  cleanups.push(() => host.removeEventListener('click', onHostClick));

  if (motionQuery) {
    const onMotion = e => {
      state.reducedMotion = e.matches;
      if (state.reducedMotion) resetActors();
      needsRender = true;
      writeStateAttribute();
    };
    motionQuery.addEventListener?.('change', onMotion);
    cleanups.push(() => motionQuery.removeEventListener?.('change', onMotion));
  }

  const webglOk = initWebGL();
  connectStream(host.dataset.dwBuildingEvents);
  if (!webglOk) {
    if (stage) stage.hidden = true;
    if (fallbackNotice) fallbackNotice.hidden = false;
    writeStateAttribute();
  } else {
    rebuildScene();
    rafId = requestAnimationFrame(renderLoop);
    preloadModels(Object.keys(SCENE_MODELS)).then(loaded => {
      if (state.stopped) return;
      state.modelsLoaded = {
        static: loaded.includes('desk'),
        rigged: loaded.includes('robot'),
        count: loaded.length,
      };
      rebuildScene();
      if (renderer && camera && kit) {
        renderer.render(kit.scene, camera);
        renderCount++;
        needsRender = false;
      }
      writeStateAttribute();
    });
  }

  return {
    update(nextHost) {
      if (state.stopped) return;
      const source = nextHost || host;
      const nextDoc = readData(source);
      if (!nextDoc) return;
      const floorChanged = state.doc?.floor?.index !== nextDoc.floor?.index;
      const prevDept = state.selection.departmentId;
      const nextDept = source.dataset.dwSelected || null;
      state.selection.departmentId = nextDept;
      if (floorChanged || nextDept !== prevDept) {
        state.selection.deskId = null;
        state.selection.agentId = null;
      }
      adoptDocument(nextDoc, 'page');
      connectStream(source.dataset.dwBuildingEvents);
    },
    applyDeskEvent,
    adoptDocument,
    getState() {
      return JSON.parse(host.dataset.dwBuildingState || '{}');
    },
    stop() {
      if (state.stopped) return;
      state.stopped = true;
      closeStream();
      resetActors();
      cancelAnimationFrame(rafId);
      for (const fn of cleanups) fn();
      cleanups.length = 0;
      if (kit) kit.dispose();
      if (renderer) {
        renderer.dispose();
        renderer.forceContextLoss?.();
        renderer.domElement?.remove();
      }
      renderer = null;
      camera = null;
      kit = null;
      built = null;
      floorGrid = null;
      writeStateAttribute();
    },
  };
}
