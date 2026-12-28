// Building view controller (`plan/building-3d/02B`–`05`, `plan/improve-3d` Items 1, 3, 4, 5, 6):
// reads `#dw-building-data`, mounts the 3D scene via `scene-kit.js`, owns camera framing/pan/zoom,
// Tower hysteresis, picking, selection, SSE live updates, obstacle-aware path-finding, reduced
// motion, disposable WebGL lifecycle & recovery, and on-demand diagnostics.
import * as THREE from './three-0.170.0.module.min.js';

const {
  FLOOR_DIMS,
  GRID_STEP,
  ACTOR_RADIUS,
  CELL_KIND,
  LIFT_WORLD,
  HALLWAY_STOPS,
  WANDER_TARGETS,
  worldToCell,
  cellToWorld,
  buildFloorGrid,
  findFloorPath,
  planErrandPath,
  planHallwayPath,
  planWanderPath,
  pathClearance,
} = await import(`./layout.js${new URL(import.meta.url).search}`);

const {
  createSceneKit,
  preloadModels,
  SCENE_MODELS,
  MOVING_FIGURE_LIMIT,
} = await import(`./scene-kit.js${new URL(import.meta.url).search}`);

export {
  MOVING_FIGURE_LIMIT,
  GRID_STEP,
  ACTOR_RADIUS,
  CELL_KIND,
  worldToCell,
  cellToWorld,
  buildFloorGrid,
  findFloorPath,
  planErrandPath,
  planHallwayPath,
  planWanderPath,
  pathClearance,
};

const OUTSIDE_KINDS = Object.freeze(['cleaner', 'courier', 'builder']);

const CAMERA_ELEV = 0.62;
const CAMERA_AZ = 0.58;
const CAMERA_FOV = 34;

export const CAMERA_BOUNDS = Object.freeze({
  minX: -16,
  maxX: 16,
  minZ: -12,
  maxZ: 12,
  minDist: 10,
  maxDist: 66,
  defaultDist: 30,
  nearMax: 20,
  defaultEnterTower: 48,
  hysteresisGap: 6,
});

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

function cameraBasis() {
  const dir = new THREE.Vector3(
    Math.sin(CAMERA_AZ) * Math.cos(CAMERA_ELEV),
    Math.sin(CAMERA_ELEV),
    Math.cos(CAMERA_AZ) * Math.cos(CAMERA_ELEV)
  ).normalize();
  const worldUp = new THREE.Vector3(0, 1, 0);
  // Look direction is `-dir` (from camera toward target); camera right is `(-dir) x worldUp`.
  const lookDir = dir.clone().negate();
  const right = new THREE.Vector3().crossVectors(lookDir, worldUp).normalize();
  const up = new THREE.Vector3().crossVectors(right, lookDir).normalize();
  return { dir, right, up };
}

/**
 * Pure distance calculation so every point in `points` projects inside `[padding, 1 - padding]`
 * of a perspective viewport with `aspect` and vertical `fovDeg`, looking at `lookAt`.
 */
export function computeFitDistance(points, lookAt, aspect, fovDeg = CAMERA_FOV, padding = 0.08) {
  const safeAspect = Math.max(0.25, aspect || 1);
  const tanHalfV = Math.tan((fovDeg * Math.PI) / 360);
  const tanHalfH = tanHalfV * safeAspect;
  const fill = Math.max(0.2, 1 - padding * 2);
  const { dir, right, up } = cameraBasis();
  const target = new THREE.Vector3(lookAt.x, lookAt.y, lookAt.z);

  let required = CAMERA_BOUNDS.minDist;
  for (const pt of points) {
    const rel = new THREE.Vector3(pt.x - target.x, pt.y - target.y, pt.z - target.z);
    const along = rel.dot(dir);
    const rx = Math.abs(rel.dot(right));
    const ry = Math.abs(rel.dot(up));
    const dist = along + Math.max(rx / (fill * tanHalfH), ry / (fill * tanHalfV));
    if (dist > required) required = dist;
  }
  return required;
}

/**
 * Normalize browser WheelEvent delta across pixel/line/page modes; 0 stays 0.
 */
export function normalizeWheelDelta(deltaY, deltaMode = 0) {
  if (!Number.isFinite(deltaY) || deltaY === 0) return 0;
  const px = deltaMode === 1 ? deltaY * 16 : deltaMode === 2 ? deltaY * 400 : deltaY;
  const scaled = (px / 100) * 4;
  const mag = clamp(Math.abs(scaled), 0.25, 6);
  return Math.sign(px) * mag;
}

/**
 * Hysteresis transition for Tower mode: distinct enter and exit distances prevent mode chatter.
 */
export function nextTowerMode(currentTower, distance, delta, enterDist, exitDist) {
  if (delta === 0) return Boolean(currentTower);
  if (!currentTower && delta > 0 && distance >= enterDist) return true;
  if (currentTower && delta < 0 && distance <= exitDist) return false;
  return Boolean(currentTower);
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

/**
 * Honest errand origin decision (`plan/improve-3d` Item 6b / `IMP3D-B2-G1-D2`):
 * treats errands as a hint of increased work and uses the lift (`originUnitId = null`) whenever
 * the increase is ambiguous (prior open runs, jump > 1, multiple origins, or undrawn origin).
 */
export function selectErrandOrigin(
  prevOpenTotal,
  nextOpenTotal,
  rawOriginDesks,
  targetDeskId,
  targetDeptId,
  resolveDeskUnit
) {
  const prev = prevOpenTotal || 0;
  const next = nextOpenTotal || 0;
  if (next <= prev) return { shouldSpawn: false, originUnitId: null };
  if (prev === 0 && next === 1) {
    const rawOtherOrigins = [...new Set((rawOriginDesks || []).filter(id => id && id !== targetDeskId))];
    if (rawOtherOrigins.length === 1) {
      const originUnitId = resolveDeskUnit(rawOtherOrigins[0]);
      if (originUnitId && originUnitId !== targetDeptId) {
        return { shouldSpawn: true, originUnitId };
      }
    }
  }
  return { shouldSpawn: true, originUnitId: null };
}

// A closed stream is retried after 1 s, doubling to 30 s (`plan/building-3d/05` D2.5).
export const RECONNECT_MIN_MS = 1000;
const RECONNECT_MAX_MS = 30000;
const STRUCTURE_RETRY_DELAYS_MS = Object.freeze([1000, 2000, 4000]);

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
  const controls = host.querySelector('.dw-building-controls');
  const rangeLabel = host.querySelector('[data-dw-building-range]');
  const motionQuery = window.matchMedia?.('(prefers-reduced-motion: reduce)');

  const state = {
    doc: readData(host),
    camera: { x: 0, z: 0, distance: CAMERA_BOUNDS.defaultDist },
    towerMode: false,
    selection: {
      departmentId: host.dataset.dwSelected || null,
      deskId: null,
      agentId: null,
      highlightedSeats: 0,
    },
    webgl: false,
    reducedMotion: Boolean(motionQuery?.matches),
    modelsLoaded: {
      static: false,
      rigged: false,
      count: 0,
      failed: 0,
      settled: 0,
      total: Object.keys(SCENE_MODELS).length,
    },
    movingFigures: 0,
    errandCount: 0,
    errandFlashes: 0,
    lastErrandOrigin: null,
    streamUrl: null,
    // The stream owns the open floor from its first `floor` frame until its next error (D2.1).
    live: false,
    sceneBuilds: 0,
    stopped: false,
  };

  // Disposable graphics lifetime — completely separate from the stream & floor list.
  let renderer = null;
  let camera = null;
  let kit = null;
  let built = null;
  let floorGrid = null;
  let rafId = 0;
  let rafScheduled = false;
  let lastFrameTime = 0;
  let needsRender = false;
  let cameraDirty = false;
  let interiorDirty = false;
  let hasInitialFit = false;
  let renderCount = 0;
  let mixerTicks = 0;
  let statePublications = 0;
  let lastRenderInfo = { calls: 0, triangles: 0 };
  let graphicsCleanups = [];
  let restoreCleanup = null;
  let graphicsGen = 0;
  let stageWidth = 800;
  let stageHeight = 460;

  // Stream & structural-sync lifecycle state (`IMP3D-B2-G1-D3`)
  let eventSource = null;
  let streamErrored = false;
  let pageKey = structureKey(state.doc);
  let requestedStructure = null;
  let appliedDisagreeingKey = null;
  let structureRequestSeq = 0;
  let structureRetryTimer = 0;
  let structureRetryAttempt = 0;
  let reconnectedFor = null;
  let reconnectDelay = RECONNECT_MIN_MS;
  let reconnectTimer = 0;
  let everLive = false;
  let outageRefreshed = false;

  // Actors
  let actorSeq = 0;
  let outsideCooldown = 2.0;
  let wanderCooldown = 4.5;
  const errands = [];
  const outsideWorkers = [];
  const wanderers = [];
  const hostCleanups = [];

  // Coalesced DOM cache & dirty queues (invalidated on workspace morph).
  let domCache = null;
  const dirtyDeskIds = new Set();
  const dirtyFloorIndices = new Set();
  let fullDomDirty = false;
  let selectionDomDirty = false;
  let domFlushQueued = false;

  function invalidateDomCache() {
    domCache = null;
  }

  function ensureDomCache() {
    if (domCache) return domCache;
    const desks = new Map();
    for (const el of host.querySelectorAll('[data-dw-building-desk-item]')) {
      const link = el.querySelector('.dw-building-desk-head a');
      desks.set(el.dataset.dwBuildingDeskItem, { el, link, href: link?.getAttribute('href') });
    }
    const liftWork = new Map();
    for (const el of host.querySelectorAll('[data-dw-lift-work]')) {
      liftWork.set(el.dataset.dwLiftWork, el);
    }
    const liftItems = new Map();
    for (const el of host.querySelectorAll('[data-dw-lift-floor]')) {
      liftItems.set(el.dataset.dwLiftFloor, el);
    }
    const seatButtons = [...host.querySelectorAll('[data-dw-building-seat]')];
    domCache = { desks, liftWork, liftItems, seatButtons };
    return domCache;
  }

  function syncGraphicsVisibility(active) {
    if (stage) stage.hidden = !active;
    if (fallbackNotice) fallbackNotice.hidden = active;
    if (controls) controls.hidden = !active;
  }

  function cameraRange() {
    if (state.towerMode) return 'far';
    if (state.camera.distance <= CAMERA_BOUNDS.nearMax) return 'near';
    return 'middle';
  }

  function syncRangeLabel() {
    const range = cameraRange();
    const text = range === 'far' ? 'Tower' : range === 'near' ? 'Office' : 'Floor';
    if (rangeLabel && rangeLabel.textContent !== text) {
      rangeLabel.textContent = text;
    }
  }

  function boundsCorners(bottom, top) {
    const overhang = FLOOR_DIMS.slabOverhang + FLOOR_DIMS.trimWidth;
    const x = FLOOR_DIMS.width / 2 + overhang;
    const z = FLOOR_DIMS.depth / 2 + overhang;
    return [bottom, top].flatMap(y => [
      { x: -x, y, z: -z }, { x, y, z: -z }, { x: -x, y, z }, { x, y, z },
    ]);
  }

  // The slab and wall bounds contain every desk and seat. Only a rebuild or resize
  // changes the projection used for fitting, so wheel and pinch events can reuse it.
  const floorCorners = boundsCorners(0, FLOOR_DIMS.wallHeight + 0.1);
  let framing = measureFraming();

  function measureFraming() {
    const aspect = stageWidth / stageHeight;
    const fit = (points, y) => computeFitDistance(points, { x: 0, y, z: 0 }, aspect, CAMERA_FOV, 0.06);
    const floor = fit(floorCorners, 0.8);
    const enter = Math.max(CAMERA_BOUNDS.defaultEnterTower, Math.ceil(floor + 8));
    const exit = Math.max(CAMERA_BOUNDS.nearMax + 4, enter - CAMERA_BOUNDS.hysteresisGap);
    const bottom = -(built?.baseY ?? 0);
    const height = built?.crownTopY ?? 0;
    const centerY = bottom + height / 2;
    const towerCorners = boundsCorners(bottom, bottom + height);
    const towerEntry = Math.max(enter, fit(towerCorners, centerY));
    // Keep input on the floor scale so returning from a tall tower takes the same gesture.
    const offset = towerEntry - enter;
    const maxDist = Math.max(CAMERA_BOUNDS.maxDist, Math.ceil(towerEntry * 1.15)) - offset;
    return { floor, enter, exit, centerY, towerCorners, offset, maxDist };
  }

  function cameraDistance() {
    return state.camera.distance + (state.towerMode ? framing.offset : 0);
  }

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
    if (w.seat?.actorGroup) {
      w.seat.actorGroup.position.set(w.seat.homeX, 0, w.seat.homeZ);
    }
    if (w.seat?.robotHolder) {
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

  function spawnErrand(targetDeskId, originUnitId = null) {
    if (!built || !floorGrid) return;
    if (state.towerMode) return;
    if (state.reducedMotion) {
      built.flashErrandMark(targetDeskId);
      state.errandFlashes++;
      state.lastErrandOrigin = originUnitId || 'lift';
      requestRender();
      return;
    }
    const targetDesk = built.desksById.get(targetDeskId);
    if (!targetDesk) return;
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
      origin: originUnitId || 'lift',
      points,
      index: 0,
      x: start.x,
      z: start.z,
      pauseLeft: 0,
    });
    state.errandCount = errands.length;
    state.lastErrandOrigin = originUnitId || 'lift';
    state.movingFigures = totalMovingFigures();
    requestRender();
  }

  function spawnOutsideWorker() {
    if (!built || !floorGrid || state.reducedMotion || state.towerMode) return;
    if (state.doc?.floor?.kind !== 'offices') return;
    if (outsideWorkers.length >= 3 || totalMovingFigures() >= MOVING_FIGURE_LIMIT) return;
    const stop = HALLWAY_STOPS[Math.floor(Math.random() * HALLWAY_STOPS.length)];
    const goalCell = worldToCell(stop.x, stop.z, floorGrid.cols, floorGrid.rows);
    const outPath = planHallwayPath(floorGrid, floorGrid.liftCell, goalCell);
    if (!outPath || outPath.length < 2) return;
    if (!pathClearance(floorGrid, outPath).ok) return;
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
    requestRender();
  }

  function spawnIdleWanderer(preferredAgentId = null, preferredDeskId = null) {
    if (!built || !floorGrid || state.reducedMotion || state.towerMode) return false;
    if (wanderers.length >= 2 || totalMovingFigures() >= MOVING_FIGURE_LIMIT) return false;
    const activeWandering = new Set(wanderers.map(w => w.seat));
    const candidates = [];
    for (const [agentId, seats] of built.seatsByAgent.entries()) {
      if (seats.some(s => s.active)) continue;
      if (preferredAgentId && agentId !== preferredAgentId) continue;
      for (const seat of seats) {
        if (preferredDeskId && seat.deskId !== preferredDeskId) continue;
        if (seat.actorGroup && !activeWandering.has(seat)) candidates.push({ agentId, seat });
      }
    }
    if (candidates.length === 0) return false;
    const pick = candidates[Math.floor(Math.random() * candidates.length)];
    const target = WANDER_TARGETS[Math.floor(Math.random() * WANDER_TARGETS.length)];
    const startCell = worldToCell(pick.seat.homeX, pick.seat.homeZ, floorGrid.cols, floorGrid.rows);
    const goalCell = worldToCell(target.x, target.z, floorGrid.cols, floorGrid.rows);
    const cellPath = planWanderPath(floorGrid, startCell, goalCell);
    if (!cellPath || cellPath.length < 2) return false;
    // Skip decorative walk if obstacle clearance cannot be guaranteed.
    if (!pathClearance(floorGrid, cellPath).ok) return false;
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
    requestRender();
    return true;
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

  function advanceAlongPoints(actor, mover, rotTarget, speed, dt) {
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
    if (mover) {
      mover.position.x = actor.x;
      mover.position.z = actor.z;
    }
    if (rotTarget && dist > 0.001) {
      rotTarget.rotation.y = Math.atan2(dx, dz);
    }
    return actor.index >= actor.points.length - 1 ? 'arrived' : 'moving';
  }

  function tickMovement(dt) {
    if (state.reducedMotion || state.towerMode || !built || !floorGrid) return;
    let movedAny = false;

    for (let i = errands.length - 1; i >= 0; i--) {
      const e = errands[i];
      const res = advanceAlongPoints(e, e.holder, e.holder, 3.1, dt);
      if (res === 'moving') movedAny = true;
      else if (res === 'arrived') {
        built.removeActor(e.holder);
        errands.splice(i, 1);
        movedAny = true;
      }
    }

    for (let i = outsideWorkers.length - 1; i >= 0; i--) {
      const w = outsideWorkers[i];
      const res = advanceAlongPoints(w, w.holder, w.holder, 1.85, dt);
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
      const res = advanceAlongPoints(w, w.seat?.actorGroup, w.seat?.robotHolder, 1.7, dt);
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

  function reconcileInterior() {
    if (!built || !state.doc) return;
    for (const unit of state.doc.floor?.units || []) {
      for (const desk of unit.desks || []) {
        const activeAgents = (desk.seats || [])
          .filter(s => s.active === true)
          .map(s => s.agent_id);
        built.applyDeskWork(desk.id, desk.work || null, activeAgents);
        recallWanderersForAgents(activeAgents);
      }
    }
    state.selection.highlightedSeats = built.updateSelection(state.selection);
    interiorDirty = false;
  }

  function applyTowerMode(next) {
    const target = Boolean(next);
    const changed = state.towerMode !== target;
    state.towerMode = target;
    syncRangeLabel();
    if (built) {
      if (target && changed) {
        // Expire transient errands/decorative walks when hiding the interior in Tower mode.
        resetActors();
      }
      built.setTowerMode(target);
      if (!target && (changed || interiorDirty)) {
        reconcileInterior();
      }
    }
    if (changed) {
      cameraDirty = true;
      needsRender = true;
    }
  }

  function syncCamera() {
    if (!camera) return;
    const { x, z } = state.camera;
    const distance = cameraDistance();
    // Include the lowest storey even when viewing a tall building from its upper floors.
    const far = Math.max(260, distance + (built?.crownTopY ?? 0) + FLOOR_DIMS.width + FLOOR_DIMS.depth);
    if (camera.far !== far) {
      camera.far = far;
      camera.updateProjectionMatrix();
    }
    const horiz = Math.cos(CAMERA_ELEV) * distance;
    const lookY = state.towerMode ? framing.centerY : 0.8;
    camera.position.set(
      x + Math.sin(CAMERA_AZ) * horiz,
      lookY + Math.sin(CAMERA_ELEV) * distance,
      z + Math.cos(CAMERA_AZ) * horiz
    );
    camera.lookAt(x, lookY, z);
    camera.updateMatrixWorld();
    if (built) built.setTowerMode(state.towerMode);
    syncRangeLabel();
    cameraDirty = false;
    needsRender = true;
  }

  function flushCamera() {
    if (cameraDirty && camera) syncCamera();
  }

  function scheduleFrame() {
    if (rafScheduled || state.stopped || !state.webgl || !renderer || !camera || !kit) return;
    rafScheduled = true;
    rafId = requestAnimationFrame(renderLoop);
  }

  function requestRender() {
    needsRender = true;
    scheduleFrame();
  }

  function scheduleDomFlush() {
    if (state.stopped || domFlushQueued) return;
    domFlushQueued = true;
    queueMicrotask(() => {
      domFlushQueued = false;
      if (!state.stopped) flushDirtyDom();
    });
  }

  function projectToCanvas(worldPos) {
    if (!camera || !worldPos) return null;
    flushCamera();
    const projected = worldPos.clone().project(camera);
    const u = (projected.x + 1) * 0.5;
    const v = (1 - projected.y) * 0.5;
    if (projected.z < -1 || projected.z > 1) return null;
    return [Number(u.toFixed(3)), Number(v.toFixed(3))];
  }

  function syncSeatButtonsNow() {
    const cache = ensureDomCache();
    for (const el of cache.seatButtons) {
      el.classList.toggle(
        'selected',
        Boolean(state.selection.agentId && el.dataset.dwBuildingSeat === state.selection.agentId)
      );
    }
  }

  function syncLiftWorkDomNow(floorIndex, workingAgents) {
    if (floorIndex == null) return;
    const cache = ensureDomCache();
    const key = String(floorIndex);
    const badge = cache.liftWork.get(key) || null;
    if (workingAgents == null) {
      if (badge) {
        badge.remove();
        cache.liftWork.delete(key);
      }
      return;
    }
    if (badge) {
      badge.textContent = `${workingAgents} working`;
      return;
    }
    const liftItem = cache.liftItems.get(key);
    const link = liftItem?.querySelector('.dw-building-lift-link');
    if (link) {
      const span = document.createElement('span');
      span.className = 'dw-building-lift-work';
      span.dataset.dwLiftWork = key;
      span.textContent = `${workingAgents} working`;
      link.append(span);
      cache.liftWork.set(key, span);
    }
  }

  function syncListDeskDomNow(row, desk) {
    const { el: deskItem, link, href } = row;
    // Keep the server-rendered row reversible if the stream changes back before HTML arrives.
    deskItem.hidden = !desk;
    if (link && href) {
      if (desk?.readable) link.setAttribute('href', href);
      else link.removeAttribute('href');
    }
    const work = desk?.work;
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
    for (const btn of deskItem.querySelectorAll('[data-dw-building-seat]')) {
      const seat = desk?.seats?.find(s => s.agent_id === btn.dataset.dwBuildingSeat);
      btn.hidden = btn.disabled = !seat;
      const isActive = Boolean(work && seat?.active);
      btn.classList.toggle('active', isActive);
      const baseName = btn.textContent.replace(/ · at work$/, '');
      btn.textContent = isActive ? `${baseName} · at work` : baseName;
    }
  }

  function flushDirtyDom() {
    if (!state.doc) return;
    if (fullDomDirty || dirtyDeskIds.size) {
      const cache = ensureDomCache();
      const units = state.doc.floor?.units || [];
      const byId = new Map();
      for (const unit of units) {
        for (const desk of unit.desks || []) byId.set(desk.id, desk);
      }
      // Walk the HTML on full updates so removed desks and offices lose their actions too.
      if (fullDomDirty) {
        for (const item of host.querySelectorAll('[data-dw-building-office]')) {
          item.hidden = !units.some(unit => unit.id === item.dataset.dwBuildingOffice);
        }
      }
      for (const id of fullDomDirty ? cache.desks.keys() : dirtyDeskIds) {
        const row = cache.desks.get(id);
        if (row) syncListDeskDomNow(row, byId.get(id));
      }
      dirtyDeskIds.clear();
    }
    if (fullDomDirty || dirtyFloorIndices.size) {
      const floors = state.doc.building?.floors || [];
      if (fullDomDirty) {
        const byIndex = new Map(floors.map(floor => [String(floor.index), floor]));
        for (const [index, item] of ensureDomCache().liftItems) {
          const floor = byIndex.get(index);
          item.hidden = !floor;
          syncLiftWorkDomNow(index, floor?.working_agents);
        }
      } else {
        for (const index of dirtyFloorIndices) {
          const floor = floors.find(f => f.index === index);
          syncLiftWorkDomNow(index, floor?.working_agents);
        }
      }
      dirtyFloorIndices.clear();
    }
    fullDomDirty = false;
    if (selectionDomDirty) {
      syncSeatButtonsNow();
      selectionDomDirty = false;
    }
    syncRangeLabel();
  }

  function figurePositionsSnapshot() {
    const out = {};
    if (built) {
      for (const [key, seat] of built.seatsByDeskAgent.entries()) {
        const pos = seat.actorGroup?.position;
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

  /**
   * On-demand diagnostic snapshot (never serialized into DOM attributes per pan/zoom/frame).
   */
  function buildDiagnostics() {
    flushCamera();
    flushDirtyDom();
    statePublications++;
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
              seatPoints[`${desk.id}:${seat.agent_id}`] = projectToCanvas(builtSeat.getWorldPos());
            }
          }
        }
      }
    }
    const floorCornersScreen = camera
      ? floorCorners.slice(0, 4).map(pt => projectToCanvas(new THREE.Vector3(pt.x, pt.y, pt.z)))
      : [];
    const range = cameraRange();
    const floorCount = doc?.building?.floor_count ?? 0;
    const openFloor = doc?.floor?.index ?? null;
    const upperVisible = Boolean(built?.isUpperStoreysVisible());
    const floorInteriorVisible = Boolean(built?.isFloorInteriorVisible());
    return {
      mounted: !state.stopped,
      webgl: state.webgl,
      open_floor: openFloor,
      floor_count: floorCount,
      camera_range: range,
      tower_mode: state.towerMode,
      upper_storeys_visible: upperVisible,
      floor_interior_visible: floorInteriorVisible,
      visible_storeys: upperVisible ? floorCount : (openFloor != null ? openFloor + 1 : 0),
      storey_lit_windows: built ? built.storeyLitWindows() : {},
      camera: {
        x: Number(state.camera.x.toFixed(2)),
        z: Number(state.camera.z.toFixed(2)),
        distance: Number(cameraDistance().toFixed(2)),
      },
      tower_thresholds: { enter: framing.enter, exit: framing.exit },
      floor_corners_screen: floorCornersScreen,
      tower_corners_screen: camera && built && state.towerMode
        ? framing.towerCorners.map(pt => projectToCanvas(new THREE.Vector3(pt.x, pt.y, pt.z)))
        : [],
      viewport: { width: stageWidth, height: stageHeight },
      selection: {
        department_id: state.selection.departmentId,
        desk_id: state.selection.deskId,
        agent_id: state.selection.agentId,
        highlighted_seats: state.selection.highlightedSeats,
      },
      offices: (doc?.floor?.units || []).map(u => u.id),
      desks,
      seat_points: seatPoints,
      models_loaded: { ...state.modelsLoaded },
      reduced_motion: state.reducedMotion,
      moving_figures: state.movingFigures,
      errand_count: state.errandCount,
      errand_flashes: state.errandFlashes,
      last_errand_origin: state.lastErrandOrigin,
      stream_url: state.streamUrl,
      live: state.live,
      scene_builds: state.sceneBuilds,
      figure_positions: figurePositionsSnapshot(),
      render_count: renderCount,
      mixer_ticks: mixerTicks,
      state_publications: statePublications,
      renderer_info: { ...lastRenderInfo },
    };
  }

  function updateSelection(next) {
    state.selection = { ...state.selection, ...next };
    if (built) {
      state.selection.highlightedSeats = built.updateSelection(state.selection);
      if (!state.towerMode) requestRender();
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
    selectionDomDirty = true;
    scheduleDomFlush();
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
    framing = measureFraming();
    state.sceneBuilds++;
    state.selection.highlightedSeats = built.updateSelection(state.selection);
    if (!hasInitialFit) {
      hasInitialFit = true;
      state.towerMode = false;
      state.camera = {
        x: 0,
        z: 0,
        distance: clamp(framing.floor, CAMERA_BOUNDS.minDist, framing.maxDist),
      };
    }
    built.setTowerMode(state.towerMode);
    cameraDirty = true;
    syncCamera();
    selectionDomDirty = true;
    scheduleDomFlush();
    requestRender();
  }

  function applyDeskEvent(payload, { deferDom = false, suppressErrands = false } = {}) {
    if (state.stopped || !state.doc || !payload) return;
    let prevOpenTotal = 0;
    let targetUnitId = null;
    let found = false;
    for (const unit of state.doc.floor?.units || []) {
      for (const desk of unit.desks || []) {
        if (desk.id === payload.desk_id) {
          found = true;
          targetUnitId = unit.id;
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
    const floorIndex = payload.floor ?? state.doc.floor.index;
    const counted = [state.doc.building?.floors?.find(f => f.index === floorIndex)];
    if (state.doc.floor?.index === floorIndex) counted.push(state.doc.floor);
    for (const counts of counted) {
      if (!counts) continue;
      if (payload.floor_open_work !== undefined) counts.open_work = payload.floor_open_work;
      if (payload.floor_working_agents !== undefined) counts.working_agents = payload.floor_working_agents;
    }
    if (built) {
      if (payload.floor_open_work !== undefined || payload.floor_working_agents !== undefined) {
        built.applyStoreyOpenWork(floorIndex, payload.floor_open_work, payload.floor_working_agents);
      }
      if (state.towerMode) {
        interiorDirty = true;
        requestRender();
      } else {
        built.applyDeskWork(payload.desk_id, payload.work, payload.active_agents);
        recallWanderersForAgents(payload.active_agents);
        if (!suppressErrands) {
          const decision = selectErrandOrigin(
            prevOpenTotal,
            payload.work?.open_total || 0,
            payload.work?.origin_desks || [],
            payload.desk_id,
            targetUnitId,
            deskId => built.desksById.get(deskId)?.departmentId || null
          );
          if (decision.shouldSpawn) {
            spawnErrand(payload.desk_id, decision.originUnitId);
          }
        }
        requestRender();
      }
    }
    dirtyDeskIds.add(payload.desk_id);
    if (payload.floor_working_agents !== undefined) dirtyFloorIndices.add(floorIndex);
    if (!deferDom) scheduleDomFlush();
  }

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

    fullDomDirty = true;
    scheduleDomFlush();
    if (state.webgl) rebuildScene();
    else updateSelection(state.selection);
  }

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
          floor_open_work: nextDoc.floor.open_work,
          floor_working_agents: nextDoc.floor.working_agents,
        }, { deferDom: true, suppressErrands: true });
      }
    }
    state.doc = nextDoc;
    if (built) {
      for (const fl of nextDoc.building?.floors || []) {
        built.applyStoreyOpenWork(fl.index, fl.open_work, fl.working_agents);
      }
      if (state.towerMode) interiorDirty = true;
      requestRender();
    }
    fullDomDirty = true;
    updateSelection(state.selection);
    scheduleDomFlush();
  }

  function clearStructureRetry() {
    clearTimeout(structureRetryTimer);
    structureRetryTimer = 0;
  }

  function clearStructureSyncState() {
    clearStructureRetry();
    structureRetryAttempt = 0;
    requestedStructure = null;
    appliedDisagreeingKey = null;
  }

  function requestStructureRefresh(key = null) {
    if (state.stopped) return;
    clearStructureRetry();
    const requestId = ++structureRequestSeq;
    const floor = String(host.dataset.dwFloor ?? state.doc?.floor?.index ?? '');
    if (key != null) {
      requestedStructure = { key, requestId };
    }
    host.dispatchEvent(new CustomEvent('dw:building-structure', {
      bubbles: true,
      detail: { key, floor, requestId },
    }));
  }

  function scheduleStructureRetry(expectedKey) {
    clearStructureRetry();
    if (state.stopped || structureRetryAttempt >= STRUCTURE_RETRY_DELAYS_MS.length) return;
    const delay = STRUCTURE_RETRY_DELAYS_MS[structureRetryAttempt++];
    structureRetryTimer = setTimeout(() => {
      structureRetryTimer = 0;
      if (state.stopped) return;
      const heldKey = structureKey(state.doc);
      if (heldKey !== expectedKey || heldKey === pageKey || heldKey === appliedDisagreeingKey) return;
      requestStructureRefresh(heldKey);
    }, delay);
  }

  const onStructureAck = event => {
    if (state.stopped) return;
    const { requestId, key, outcome } = event.detail || {};
    if (requestedStructure && requestId != null && requestId !== requestedStructure.requestId) {
      if (outcome !== 'applied') return;
    }
    const heldKey = structureKey(state.doc);
    if (outcome === 'deferred') {
      return;
    }
    if (outcome === 'applied') {
      clearStructureRetry();
      structureRetryAttempt = 0;
      requestedStructure = null;
      if (heldKey === pageKey) {
        appliedDisagreeingKey = null;
      } else if (key && heldKey === key) {
        appliedDisagreeingKey = heldKey;
      } else if (heldKey && heldKey !== pageKey && heldKey !== appliedDisagreeingKey) {
        requestStructureRefresh(heldKey);
      }
      return;
    }
    if (outcome === 'superseded') {
      clearStructureRetry();
      requestedStructure = null;
      return;
    }
    if (outcome === 'failed') {
      // Retain the requested key through backoff and exhaustion. A work-only frame for
      // the same structure must not spend another request or reset the retry budget.
      if (key && heldKey === key && heldKey !== pageKey && heldKey !== appliedDisagreeingKey) {
        scheduleStructureRetry(heldKey);
      } else {
        requestedStructure = null;
      }
    }
  };
  host.addEventListener('dw:building-structure-ack', onStructureAck);
  hostCleanups.push(() => host.removeEventListener('dw:building-structure-ack', onStructureAck));

  function adoptDocument(nextDoc, source) {
    if (state.stopped || !nextDoc) return;
    const nextKey = structureKey(nextDoc);
    const heldKey = structureKey(state.doc);
    if (source === 'page') {
      pageKey = nextKey;
      if (state.live && state.doc?.floor?.index === nextDoc.floor?.index) {
        fullDomDirty = true;
        updateSelection(state.selection);
        scheduleDomFlush();
        if (nextKey === heldKey) {
          clearStructureSyncState();
        } else if (nextKey !== reconnectedFor) {
          reconnectedFor = nextKey;
          connectStream(state.streamUrl, { force: true });
        }
        return;
      }
    }
    if (nextKey === heldKey) applyInPlace(nextDoc);
    else replaceDocument(nextDoc);
    const currentHeldKey = structureKey(state.doc);
    if (currentHeldKey === pageKey) {
      // Stream and applied page agree: reset loop guard and any pending retry (`IMP3D-B2-G1-F2`).
      clearStructureSyncState();
      return;
    }
    if (source === 'stream' && currentHeldKey !== pageKey && currentHeldKey !== appliedDisagreeingKey) {
      if (requestedStructure?.key === currentHeldKey) return;
      structureRetryAttempt = 0;
      requestStructureRefresh(currentHeldKey);
    }
  }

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
        if (everLive && !outageRefreshed) {
          outageRefreshed = true;
          requestStructureRefresh();
        }
        scheduleReconnect(es, url);
      }
    };
  }

  function stepZoom(delta) {
    if (!Number.isFinite(delta) || delta === 0) return;
    const maxDist = framing.maxDist;
    state.camera.distance = clamp(state.camera.distance + delta, CAMERA_BOUNDS.minDist, maxDist);
    const { enter, exit } = framing;
    const nextTower = nextTowerMode(state.towerMode, state.camera.distance, delta, enter, exit);
    applyTowerMode(nextTower);
    cameraDirty = true;
    requestRender();
  }

  function fitCamera({ tower = false } = {}) {
    applyTowerMode(Boolean(tower));
    const targetDist = tower ? framing.enter : framing.floor;
    state.camera = {
      x: 0,
      z: 0,
      distance: clamp(targetDist, CAMERA_BOUNDS.minDist, framing.maxDist),
    };
    cameraDirty = true;
    requestRender();
  }

  function panBy(dxPx, dyPx) {
    if (!dxPx && !dyPx) return;
    const scale = cameraDistance() * 0.0022;
    state.camera.x = clamp(state.camera.x - dxPx * scale, CAMERA_BOUNDS.minX, CAMERA_BOUNDS.maxX);
    state.camera.z = clamp(state.camera.z - dyPx * scale, CAMERA_BOUNDS.minZ, CAMERA_BOUNDS.maxZ);
    cameraDirty = true;
    requestRender();
  }

  function handlePick(clientX, clientY) {
    if (!renderer || !camera || !built || state.towerMode) return;
    flushCamera();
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

  function detachRestoreListener() {
    if (restoreCleanup) {
      restoreCleanup();
      restoreCleanup = null;
    }
  }

  function disposeGraphics({ keepCanvasForRestore = false } = {}) {
    graphicsGen++;
    cancelAnimationFrame(rafId);
    rafId = 0;
    rafScheduled = false;
    lastFrameTime = 0;
    needsRender = false;
    cameraDirty = false;
    resetActors();
    for (const fn of graphicsCleanups) fn();
    graphicsCleanups.length = 0;
    if (!keepCanvasForRestore) detachRestoreListener();
    if (kit) {
      kit.dispose();
      kit = null;
    }
    built = null;
    floorGrid = null;
    camera = null;
    if (renderer) {
      const domEl = renderer.domElement;
      renderer.dispose();
      if (!keepCanvasForRestore) {
        renderer.forceContextLoss?.();
        domEl?.remove();
      }
      renderer = null;
    } else if (!keepCanvasForRestore && stage) {
      stage.replaceChildren();
    }
    state.webgl = false;
  }

  function initGraphics(existingCanvas = null) {
    if (!stage || state.stopped) return false;
    disposeGraphics({ keepCanvasForRestore: Boolean(existingCanvas) });
    const myGraphicsGen = ++graphicsGen;
    // Unhide stage before measuring layout so clientWidth/clientHeight reflect real dimensions.
    syncGraphicsVisibility(true);
    try {
      const canvas = existingCanvas || document.createElement('canvas');
      canvas.className = 'dw-building-canvas';
      canvas.setAttribute('aria-hidden', 'true');
      const gl = canvas.getContext('webgl2', { antialias: true }) || canvas.getContext('webgl', { antialias: true });
      if (!gl) {
        syncGraphicsVisibility(false);
        return false;
      }

      const w = stage.clientWidth > 0 ? stage.clientWidth : 800;
      const h = stage.clientHeight > 0 ? stage.clientHeight : 460;
      stageWidth = w;
      stageHeight = h;

      renderer = new THREE.WebGLRenderer({ canvas, context: gl, antialias: true, powerPreference: 'default' });
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
      renderer.setSize(w, h, false);
      if (canvas.parentElement !== stage) stage.replaceChildren(canvas);

      camera = new THREE.PerspectiveCamera(CAMERA_FOV, w / h, 0.5, 260);
      kit = createSceneKit(currentTheme(), { onRenderNeeded: requestRender });
      state.webgl = true;

      const onContextLost = e => {
        e.preventDefault();
        if (state.stopped) return;
        disposeGraphics({ keepCanvasForRestore: true });
        syncGraphicsVisibility(false);
        const onContextRestored = () => {
          detachRestoreListener();
          if (state.stopped || !host.isConnected || state.webgl) return;
          initGraphics(canvas);
        };
        canvas.addEventListener('webglcontextrestored', onContextRestored, { once: true });
        restoreCleanup = () => canvas.removeEventListener('webglcontextrestored', onContextRestored);
      };
      canvas.addEventListener('webglcontextlost', onContextLost);
      graphicsCleanups.push(() => canvas.removeEventListener('webglcontextlost', onContextLost));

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
        const delta = normalizeWheelDelta(e.deltaY, e.deltaMode);
        if (delta !== 0) stepZoom(delta);
      };

      canvas.addEventListener('pointerdown', onPointerDown);
      window.addEventListener('pointermove', onPointerMove);
      window.addEventListener('pointerup', onPointerUp);
      window.addEventListener('pointercancel', onPointerCancel);
      canvas.addEventListener('wheel', onWheel, { passive: false });
      graphicsCleanups.push(() => {
        canvas.removeEventListener('pointerdown', onPointerDown);
        window.removeEventListener('pointermove', onPointerMove);
        window.removeEventListener('pointerup', onPointerUp);
        window.removeEventListener('pointercancel', onPointerCancel);
        canvas.removeEventListener('wheel', onWheel);
      });

      const ro = new ResizeObserver(() => {
        if (!renderer || !camera || state.stopped || !state.webgl) return;
        const nw = stage.clientWidth;
        const nh = stage.clientHeight;
        if (nw <= 0 || nh <= 0) return;
        if (nw === stageWidth && nh === stageHeight) return;
        stageWidth = nw;
        stageHeight = nh;
        renderer.setSize(nw, nh, false);
        camera.aspect = nw / nh;
        camera.updateProjectionMatrix();
        const previous = framing;
        framing = measureFraming();
        if (state.towerMode) state.camera.distance += framing.enter - previous.enter;
        // Preserve user pan within visible bounds across resize.
        state.camera.x = clamp(state.camera.x, CAMERA_BOUNDS.minX, CAMERA_BOUNDS.maxX);
        state.camera.z = clamp(state.camera.z, CAMERA_BOUNDS.minZ, CAMERA_BOUNDS.maxZ);
        state.camera.distance = clamp(state.camera.distance, CAMERA_BOUNDS.minDist, framing.maxDist);
        cameraDirty = true;
        requestRender();
      });
      ro.observe(stage);
      graphicsCleanups.push(() => ro.disconnect());

      const themeObserver = new MutationObserver(() => {
        if (!kit || state.stopped || !state.webgl) return;
        kit.setTheme(currentTheme());
        rebuildScene();
      });
      themeObserver.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
      graphicsCleanups.push(() => themeObserver.disconnect());

      // Start model requests before placement so the single initial build creates every holder
      // and attaches models incrementally as each promise settles — no unconditional second build.
      // Guarded by `myGraphicsGen` so disposed/lost graphics lifetimes never mutate state.
      preloadModels(Object.keys(SCENE_MODELS), progress => {
        if (state.stopped || myGraphicsGen !== graphicsGen) return;
        state.modelsLoaded = progress;
        if (state.webgl) requestRender();
      });

      rebuildScene();
      return true;
    } catch {
      disposeGraphics();
      syncGraphicsVisibility(false);
      return false;
    }
  }

  function needsContinuousAnimation() {
    if (state.reducedMotion || state.towerMode || !built) return false;
    return built.mixers.length > 0 || totalMovingFigures() > 0 || Boolean(floorGrid);
  }

  function renderLoop(ts) {
    rafScheduled = false;
    rafId = 0;
    if (state.stopped || !state.webgl || !renderer || !camera || !kit) return;
    const dt = lastFrameTime ? Math.min(0.1, (ts - lastFrameTime) / 1000) : 0.016;
    lastFrameTime = ts;

    flushCamera();
    flushDirtyDom();

    if (!state.reducedMotion && !state.towerMode) {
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
      lastRenderInfo = {
        calls: renderer.info.render.calls,
        triangles: renderer.info.render.triangles,
      };
      needsRender = false;
    }

    if (needsContinuousAnimation() || needsRender || cameraDirty) {
      scheduleFrame();
    } else {
      lastFrameTime = 0;
    }
  }

  const onHostClick = e => {
    const zoomBtn = e.target.closest('[data-dw-building-zoom]');
    if (zoomBtn) {
      const action = zoomBtn.dataset.dwBuildingZoom;
      const step = Math.max(6, Math.ceil(framing.floor * 0.28));
      if (action === 'in') stepZoom(-step);
      else if (action === 'out') stepZoom(step);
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
  hostCleanups.push(() => host.removeEventListener('click', onHostClick));

  if (motionQuery) {
    const onMotion = e => {
      state.reducedMotion = e.matches;
      if (state.reducedMotion) resetActors();
      requestRender();
    };
    motionQuery.addEventListener?.('change', onMotion);
    hostCleanups.push(() => motionQuery.removeEventListener?.('change', onMotion));
  }

  host.dataset.dwBuildingMounted = 'true';
  host.getBuildingDiagnostics = buildDiagnostics;
  host.triggerIdleWander = (agentId, deskId) => spawnIdleWanderer(agentId || null, deskId || null);

  initGraphics();
  connectStream(host.dataset.dwBuildingEvents);
  syncRangeLabel();

  return {
    update(nextHost) {
      if (state.stopped) return;
      invalidateDomCache();
      const source = nextHost || host;
      const nextDoc = readData(source);
      if (!nextDoc) return;
      const floorChanged = state.doc?.floor?.index !== nextDoc.floor?.index;
      const prevDept = state.selection.departmentId;
      const nextDept = source.dataset.dwSelected || null;
      state.selection.departmentId = nextDept;
      if (floorChanged) {
        clearStructureSyncState();
      }
      if (floorChanged || nextDept !== prevDept) {
        state.selection.deskId = null;
        state.selection.agentId = null;
      }
      adoptDocument(nextDoc, 'page');
      connectStream(source.dataset.dwBuildingEvents);
    },
    applyDeskEvent,
    adoptDocument,
    fitCamera,
    getPageStructureKey: () => pageKey,
    getState: buildDiagnostics,
    getDiagnostics: buildDiagnostics,
    stop() {
      if (state.stopped) return;
      state.stopped = true;
      clearStructureSyncState();
      closeStream();
      disposeGraphics();
      for (const fn of hostCleanups) fn();
      hostCleanups.length = 0;
      invalidateDomCache();
      host.dataset.dwBuildingMounted = 'false';
      delete host.getBuildingDiagnostics;
      delete host.triggerIdleWander;
    },
  };
}
