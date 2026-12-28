// Pure deterministic layout, elevations, obstacle footprints, and path-finding for the
// 3D Building view (`plan/improve-3d` Items 1 & 6). Shared by `scene-kit.js`, `building-view.js`,
// and Node geometry/pathfinding tests so furniture, hit targets, and walking paths stay aligned.

export const FLOOR_DIMS = Object.freeze({
  width: 26,
  depth: 15,
  officeWidth: 5.5,
  hallMinZ: 6.5,
  hallMaxZ: 8.5,
  wallHeight: 2.3,
  lowWallHeight: 0.78,
  storeyHeight: 2.4,
  slabThickness: 0.45,
  slabOverhang: 0.35,
  trimWidth: 0.03,
  trimHeight: 0.08,
  wallThickness: 0.15,
  lowWallThickness: 0.12,
  dividerThickness: 0.08,
  doorWidth: 1.3,
  eastWingMinX: 22,
});

// Monotonic, non-overlapping elevation bands relative to the open floor top (`y = 0`).
// Every floor surface, tile, trim, wall, sill, and overlay occupies a disjoint Y range or
// disjoint XZ footprint so no two visible coplanar faces of different materials overlap.
export const ELEVATIONS = Object.freeze({
  islandRockBottom: -3.06,
  islandRockHeight: 1.9,
  islandGrassBottom: -1.16,
  islandGrassHeight: 0.7,
  islandTop: -0.46,
  slabBottom: -0.45,
  slabHeight: 0.45,
  trimBottom: -0.08,
  trimHeight: 0.08,
  hallwayBottom: 0,
  hallwayHeight: 0.02,
  hallBorderBottom: 0.02,
  hallBorderHeight: 0.01,
  hallInlayBottom: 0.03,
  hallInlayHeight: 0.01,
  eastWingBottom: 0,
  eastWingHeight: 0.02,
  officeTileBottom: 0,
  officeTileHeight: 0.02,
  doorSillBottom: 0,
  doorSillHeight: 0.025,
  officeHighlightBottom: 0.03,
  officeHighlightHeight: 0.02,
  deskRingY: 0.055,
  seatRingY: 0.06,
  errandMarkY: 0.065,
  wallCapHeight: 0.08,
  storeyCorniceHeight: 0.12,
});

export const GRID_STEP = 0.25;
export const ACTOR_RADIUS = 0.2;

export const CELL_KIND = Object.freeze({
  WALL: 'wall',
  OBSTACLE: 'obstacle',
  HALLWAY: 'hallway',
  DOOR: 'door',
  OFFICE: 'office',
});

export const DESK_HIT_SIZE = Object.freeze({
  width: 1.7,
  depth: 1.0,
  height: 0.95,
});

export const LIFT_WORLD = Object.freeze({ x: 23.75, z: 1.75 });

export const HALLWAY_STOPS = Object.freeze([
  { x: 4.25, z: 7.25 },
  { x: 10.75, z: 7.75 },
  { x: 16.75, z: 7.25 },
  { x: 23.25, z: 7.75 },
  { x: 22.5, z: 10.25 },
]);

// Approach points adjacent to east-wing amenities (outside their furniture footprints).
export const WANDER_TARGETS = Object.freeze([
  { id: 'teapoint', x: 23.5, z: 13.0 },
  { id: 'sofa', x: 22.5, z: 9.75 },
  { id: 'totem', x: 22.75, z: 7.25 },
]);

// East-wing amenity placements and footprints (x, z center; halfW, halfD extent).
export const EAST_WING_AMENITIES = Object.freeze([
  { key: 'lift', x: 23.0, z: 0.8, y: 0, rot: 0, halfW: 0.65, halfD: 0.45 },
  { key: 'lift', x: 24.7, z: 0.8, y: 0, rot: 0, halfW: 0.65, halfD: 0.45 },
  { key: 'totem', x: 22.5, z: FLOOR_DIMS.hallMinZ - 0.8, y: 0, rot: 0, halfW: 0.32, halfD: 0.32 },
  { key: 'sofa', x: 24.1, z: FLOOR_DIMS.hallMaxZ + 1.4, y: 0, rot: Math.PI, halfW: 0.9, halfD: 0.48 },
  { key: 'coffeetable', x: 24.1, z: FLOOR_DIMS.hallMaxZ + 2.8, y: 0, rot: 0, halfW: 0.55, halfD: 0.35 },
  { key: 'teapoint', x: 24.9, z: FLOOR_DIMS.hallMaxZ + 4.8, y: 0, rot: -Math.PI / 2, halfW: 0.55, halfD: 0.7 },
  { key: 'lamp', x: 22.6, z: FLOOR_DIMS.hallMaxZ + 4.9, y: 0, rot: 0, halfW: 0.32, halfD: 0.32 },
]);

function clamp(v, lo, hi) {
  return Math.max(lo, Math.min(hi, v));
}

/**
 * Office bounding rectangle on the floor (`x, z` top-left, `w, d` extents).
 * Accepts server slots `0..3` for both north and south sides (and `% 4` for compatibility).
 */
export function officeOrigin(unit) {
  const { width, depth, officeWidth, hallMinZ, hallMaxZ, eastWingMinX } = FLOOR_DIMS;
  if (unit.side === 'lobby') {
    return { x: 0, z: 0, w: eastWingMinX, d: depth };
  }
  const slot = ((unit.slot ?? 0) % 4 + 4) % 4;
  const x = slot * officeWidth;
  if (unit.side === 'north') {
    return { x, z: 0, w: officeWidth, d: hallMinZ };
  }
  return { x, z: hallMaxZ, w: officeWidth, d: depth - hallMaxZ };
}

/**
 * Non-overlapping interior floor tile bounds, partition wall coordinates, doorway gap,
 * and side divider coordinates for an office unit.
 */
export function officeArchitecture(unit) {
  const origin = officeOrigin(unit);
  const isLobby = unit.side === 'lobby';
  if (isLobby) {
    return {
      origin,
      isLobby: true,
      tile: { x: origin.x + 0.04, z: origin.z + 0.04, w: origin.w - 0.08, d: origin.d - 0.08 },
      door: { x: 11.0, z: 7.5, left: 10.35, right: 11.65, wallZ: null },
      divider: null,
    };
  }
  const { hallMinZ, hallMaxZ, lowWallThickness, dividerThickness, doorWidth } = FLOOR_DIMS;
  const isNorth = unit.side === 'north';
  const wallZ = isNorth ? hallMinZ - lowWallThickness : hallMaxZ;
  const doorX = origin.x + origin.w * 0.5;
  const doorLeft = doorX - doorWidth * 0.5;
  const doorRight = doorX + doorWidth * 0.5;
  const dividerZ = isNorth ? origin.z : hallMaxZ + lowWallThickness;
  const dividerD = origin.d - lowWallThickness;
  const tileZ = isNorth ? origin.z + 0.04 : hallMaxZ + lowWallThickness + 0.04;
  const tileD = origin.d - lowWallThickness - 0.08;
  return {
    origin,
    isLobby: false,
    tile: {
      x: origin.x + 0.04,
      z: tileZ,
      w: origin.w - dividerThickness - 0.08,
      d: tileD,
    },
    door: {
      x: doorX,
      z: isNorth ? hallMinZ : hallMaxZ,
      left: doorLeft,
      right: doorRight,
      wallZ,
    },
    divider: {
      x: origin.x + origin.w - dividerThickness,
      z: dividerZ,
      w: dividerThickness,
      d: dividerD,
    },
  };
}

/**
 * Desk center coordinates within an office.
 * Leaves a 0.70m central aisle aligned with the doorway (x = origin.x + 2.75) and >= 0.80m
 * horizontal aisles between desk rows so seated robots can exit cleanly around every desk.
 */
export function deskCoords(origin, deskSlot, isLobby) {
  const cols = isLobby ? 3 : 2;
  const col = deskSlot % cols;
  const row = Math.floor(deskSlot / cols);
  if (isLobby) {
    return {
      x: origin.x + 3.2 + col * 5.2,
      z: origin.z + 2.4 + row * 3.8,
    };
  }
  return {
    x: origin.x + 1.55 + col * 2.4,
    z: origin.z + 1.45 + row * 1.8,
  };
}

/**
 * Seat home position behind a desk, clearing the desk's 1.7 x 1.0 hit box by >= 0.25m.
 */
export function seatCoords(deskPos, seatSlot) {
  return {
    x: deskPos.x - 0.55 + seatSlot * 0.55,
    z: deskPos.z - 0.85,
  };
}

/**
 * Axis-aligned desk obstacle box in floor coordinates.
 */
export function deskFootprint(deskPos) {
  const hw = DESK_HIT_SIZE.width * 0.5;
  const hd = DESK_HIT_SIZE.depth * 0.5;
  return {
    minX: deskPos.x - hw,
    maxX: deskPos.x + hw,
    minZ: deskPos.z - hd,
    maxZ: deskPos.z + hd,
  };
}

/**
 * Office decoration and resource prop placements and obstacle footprints.
 */
export function officePropPlacements(unit) {
  const origin = officeOrigin(unit);
  const props = [];
  const plantKey = unit.decoration?.plant === 'fern'
    ? 'shrub'
    : unit.decoration?.plant === 'monstera'
      ? 'planter'
      : 'plant';
  props.push({
    kind: 'plant',
    key: plantKey,
    x: origin.x + 0.35,
    z: origin.z + 0.35,
    y: 0,
    rot: 0.5,
    scale: plantKey === 'shrub' ? 0.65 : 0.9,
    halfW: 0.22,
    halfD: 0.22,
  });

  const artKey = unit.decoration?.artwork === 'botanical'
    ? 'whiteboard'
    : unit.decoration?.artwork === 'abstract'
      ? 'easel'
      : 'art';
  props.push({
    kind: 'art',
    key: artKey,
    x: origin.x + origin.w - 0.45,
    z: origin.z + 0.25,
    y: artKey === 'art' ? 1.15 : 0,
    rot: 0,
    scale: 0.95,
    halfW: artKey === 'art' ? 0 : 0.22,
    halfD: artKey === 'art' ? 0 : 0.18,
  });

  if (unit.props?.knowledge) {
    props.push({
      kind: 'knowledge',
      key: 'bookcase',
      x: origin.x + 0.3,
      z: origin.z + 1.85,
      y: 0,
      rot: Math.PI / 2,
      scale: 0.85,
      halfW: 0.2,
      halfD: 0.42,
    });
  }
  if (unit.props?.connections) {
    props.push({
      kind: 'connections',
      key: 'rack',
      x: origin.x + 0.3,
      z: origin.z + 3.4,
      y: 0,
      rot: Math.PI / 2,
      scale: 1.0,
      halfW: 0.22,
      halfD: 0.3,
    });
  }
  if (unit.props?.skills) {
    props.push({
      kind: 'skills',
      key: 'cabinet',
      x: origin.x + 0.3,
      z: origin.z + 4.8,
      y: 0,
      rot: Math.PI / 2,
      scale: 0.85,
      halfW: 0.2,
      halfD: 0.28,
    });
  }
  return props;
}

/**
 * Lead and static person positions inside an office (outside desk footprints and central aisle).
 */
export function officeLeadCoords(unit) {
  const origin = officeOrigin(unit);
  return {
    x: origin.x + origin.w - 0.55,
    z: unit.side === 'south' ? origin.z + origin.d - 0.55 : origin.z + 0.45,
  };
}

export function officePersonCoords(unit, index) {
  const origin = officeOrigin(unit);
  const isLobby = unit.side === 'lobby';
  if (isLobby) {
    return {
      x: origin.x + 1.2 + (index % 5) * 3.8,
      z: origin.z + origin.d - 1.2 - Math.floor(index / 5) * 1.1,
    };
  }
  return {
    x: origin.x + 0.95 + (index % 3) * 1.5,
    z: origin.z + origin.d - 0.55 - Math.floor(index / 3) * 0.65,
  };
}

export function worldToCell(
  x,
  z,
  cols = Math.round(FLOOR_DIMS.width / GRID_STEP),
  rows = Math.round(FLOOR_DIMS.depth / GRID_STEP)
) {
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
 * Distance from a 2D segment AB to an axis-aligned rectangle `[minX, maxX] x [minZ, maxZ]`.
 */
export function segmentRectDistance(ax, az, bx, bz, rect) {
  // Check exact intersection (Liang-Barsky) first.
  const dx = bx - ax;
  const dz = bz - az;
  let t0 = 0;
  let t1 = 1;
  const checks = [
    [-dx, ax - rect.minX],
    [dx, rect.maxX - ax],
    [-dz, az - rect.minZ],
    [dz, rect.maxZ - az],
  ];
  let intersects = true;
  for (const [p, q] of checks) {
    if (p === 0) {
      if (q < 0) { intersects = false; break; }
    } else {
      const r = q / p;
      if (p < 0) {
        if (r > t1) { intersects = false; break; }
        if (r > t0) t0 = r;
      } else {
        if (r < t0) { intersects = false; break; }
        if (r < t1) t1 = r;
      }
    }
  }
  if (intersects) return 0;

  // Otherwise minimum distance occurs at an endpoint or a rectangle corner projected onto AB.
  const pointRectDist = (px, pz) => {
    const cx = clamp(px, rect.minX, rect.maxX);
    const cz = clamp(pz, rect.minZ, rect.maxZ);
    return Math.hypot(px - cx, pz - cz);
  };
  const segLenSq = dx * dx + dz * dz;
  const pointSegDist = (px, pz) => {
    if (segLenSq === 0) return Math.hypot(px - ax, pz - az);
    const t = clamp(((px - ax) * dx + (pz - az) * dz) / segLenSq, 0, 1);
    return Math.hypot(px - (ax + t * dx), pz - (az + t * dz));
  };
  return Math.min(
    pointRectDist(ax, az),
    pointRectDist(bx, bz),
    pointSegDist(rect.minX, rect.minZ),
    pointSegDist(rect.maxX, rect.minZ),
    pointSegDist(rect.minX, rect.maxZ),
    pointSegDist(rect.maxX, rect.maxZ)
  );
}

function markObstacleRect(cells, cols, rows, rect, clearance) {
  const minX = rect.minX - clearance;
  const maxX = rect.maxX + clearance;
  const minZ = rect.minZ - clearance;
  const maxZ = rect.maxZ + clearance;
  const c0 = clamp(Math.floor(minX / GRID_STEP), 0, cols - 1);
  const c1 = clamp(Math.floor(maxX / GRID_STEP), 0, cols - 1);
  const r0 = clamp(Math.floor(minZ / GRID_STEP), 0, rows - 1);
  const r1 = clamp(Math.floor(maxZ / GRID_STEP), 0, rows - 1);
  for (let r = r0; r <= r1; r++) {
    const cz = (r + 0.5) * GRID_STEP;
    if (cz < minZ || cz > maxZ) continue;
    for (let c = c0; c <= c1; c++) {
      const cx = (c + 0.5) * GRID_STEP;
      if (cx < minX || cx > maxX) continue;
      if (cells[r][c] === CELL_KIND.OFFICE || cells[r][c] === CELL_KIND.HALLWAY) {
        cells[r][c] = CELL_KIND.OBSTACLE;
      }
    }
  }
}

/**
 * Pure deterministic floor grid for path-finding (`plan/building-3d/03C` + `plan/improve-3d` Item 6).
 * Guarantees solid WALL boundaries between offices and along the hallway except at DOOR cells,
 * and marks desk, prop, and east-wing amenity footprints inflated by actor clearance as OBSTACLE.
 */
export function buildFloorGrid(floorKind, units = []) {
  const cols = Math.round(FLOOR_DIMS.width / GRID_STEP);
  const rows = Math.round(FLOOR_DIMS.depth / GRID_STEP);
  const cells = Array.from({ length: rows }, () => Array(cols).fill(CELL_KIND.WALL));
  const doorsByUnit = new Map();
  const obstacles = [];

  if (floorKind === 'lobby') {
    for (let r = 1; r < rows - 1; r++) {
      for (let c = 1; c < cols - 1; c++) {
        cells[r][c] = CELL_KIND.HALLWAY;
      }
    }
    for (const amenity of EAST_WING_AMENITIES) {
      const rect = {
        minX: amenity.x - amenity.halfW,
        maxX: amenity.x + amenity.halfW,
        minZ: amenity.z - amenity.halfD,
        maxZ: amenity.z + amenity.halfD,
      };
      obstacles.push({ kind: amenity.key, ...rect });
      markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
    }
    for (const unit of units) {
      const origin = officeOrigin(unit);
      for (const prop of officePropPlacements(unit)) {
        if (prop.halfW <= 0 || prop.halfD <= 0) continue;
        const rect = {
          minX: prop.x - prop.halfW,
          maxX: prop.x + prop.halfW,
          minZ: prop.z - prop.halfD,
          maxZ: prop.z + prop.halfD,
        };
        obstacles.push({ kind: prop.kind, ...rect });
        markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
      }
      for (const desk of unit.desks || []) {
        const pos = deskCoords(origin, desk.slot, true);
        const rect = deskFootprint(pos);
        obstacles.push({ kind: 'desk', deskId: desk.id, ...rect });
        markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
      }
      const preferred = worldToCell(11.0, 7.5, cols, rows);
      const target = findNearestWalkableCell(cells, cols, rows, preferred, new Set([CELL_KIND.HALLWAY])) || preferred;
      doorsByUnit.set(unit.id, target);
    }
    const liftCell = findNearestWalkableCell(
      cells,
      cols,
      rows,
      worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows),
      new Set([CELL_KIND.HALLWAY])
    ) || worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows);
    return { cols, rows, cells, doorsByUnit, obstacles, liftCell };
  }

  // Central corridor (z in [hallMinZ, hallMaxZ)) and east lift/lounge wing (x in [22, 25.75)).
  for (let r = 1; r < rows - 1; r++) {
    const z = (r + 0.5) * GRID_STEP;
    for (let c = 1; c < cols - 1; c++) {
      const x = (c + 0.5) * GRID_STEP;
      if ((z >= FLOOR_DIMS.hallMinZ && z < FLOOR_DIMS.hallMaxZ) || x >= FLOOR_DIMS.eastWingMinX) {
        cells[r][c] = CELL_KIND.HALLWAY;
      }
    }
  }

  for (const amenity of EAST_WING_AMENITIES) {
    const rect = {
      minX: amenity.x - amenity.halfW,
      maxX: amenity.x + amenity.halfW,
      minZ: amenity.z - amenity.halfD,
      maxZ: amenity.z + amenity.halfD,
    };
    obstacles.push({ kind: amenity.key, ...rect });
    markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
  }

  const northDoorRow = Math.floor((FLOOR_DIMS.hallMinZ - 0.01) / GRID_STEP); // z = 6.375
  const southDoorRow = Math.floor(FLOOR_DIMS.hallMaxZ / GRID_STEP);          // z = 8.625

  for (const unit of units) {
    if (unit.side === 'lobby') continue;
    const arch = officeArchitecture(unit);
    const { origin, door } = arch;
    const startCol = Math.max(1, Math.floor((origin.x + 0.01) / GRID_STEP));
    // Leave at least one WALL column at the divider between adjacent offices.
    const endCol = Math.min(cols - 2, Math.floor((origin.x + origin.w - GRID_STEP - 0.01) / GRID_STEP));
    const doorRow = unit.side === 'north' ? northDoorRow : southDoorRow;
    const rowStart = unit.side === 'north' ? 1 : southDoorRow + 1;
    const rowEnd = unit.side === 'north' ? northDoorRow - 1 : rows - 2;

    for (let r = rowStart; r <= rowEnd; r++) {
      for (let c = startCol; c <= endCol; c++) {
        cells[r][c] = CELL_KIND.OFFICE;
      }
    }
    let primaryDoor = null;
    let bestDoorDist = Infinity;
    for (let c = startCol; c <= endCol; c++) {
      const x = (c + 0.5) * GRID_STEP;
      if (x >= door.left + 0.15 && x <= door.right - 0.15) {
        cells[doorRow][c] = CELL_KIND.DOOR;
        const d = Math.abs(x - door.x);
        if (d < bestDoorDist) {
          bestDoorDist = d;
          primaryDoor = { col: c, row: doorRow };
        }
      }
    }
    if (!primaryDoor) {
      const fallbackCol = clamp(Math.floor(door.x / GRID_STEP), startCol, endCol);
      cells[doorRow][fallbackCol] = CELL_KIND.DOOR;
      primaryDoor = { col: fallbackCol, row: doorRow };
    }
    doorsByUnit.set(unit.id, primaryDoor);

    for (const prop of officePropPlacements(unit)) {
      if (prop.halfW <= 0 || prop.halfD <= 0) continue;
      const rect = {
        minX: prop.x - prop.halfW,
        maxX: prop.x + prop.halfW,
        minZ: prop.z - prop.halfD,
        maxZ: prop.z + prop.halfD,
      };
      obstacles.push({ kind: prop.kind, unitId: unit.id, ...rect });
      markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
    }
    for (const desk of unit.desks || []) {
      const pos = deskCoords(origin, desk.slot, false);
      const rect = deskFootprint(pos);
      obstacles.push({ kind: 'desk', unitId: unit.id, deskId: desk.id, ...rect });
      markObstacleRect(cells, cols, rows, rect, ACTOR_RADIUS);
    }
  }

  const liftCell = findNearestWalkableCell(
    cells,
    cols,
    rows,
    worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows),
    new Set([CELL_KIND.HALLWAY])
  ) || worldToCell(LIFT_WORLD.x, LIFT_WORLD.z, cols, rows);

  return {
    cols,
    rows,
    cells,
    doorsByUnit,
    obstacles,
    liftCell,
  };
}

function findNearestWalkableCell(cells, cols, rows, origin, allowedKinds, maxRadius = 4) {
  if (allowedKinds.has(cells[origin.row]?.[origin.col])) return origin;
  for (let rad = 1; rad <= maxRadius; rad++) {
    let best = null;
    let bestDist = Infinity;
    for (let dr = -rad; dr <= rad; dr++) {
      for (let dc = -rad; dc <= rad; dc++) {
        if (Math.max(Math.abs(dr), Math.abs(dc)) !== rad) continue;
        const r = origin.row + dr;
        const c = origin.col + dc;
        if (r < 0 || r >= rows || c < 0 || c >= cols) continue;
        if (!allowedKinds.has(cells[r][c])) continue;
        const dist = dr * dr + dc * dc;
        if (dist < bestDist) {
          bestDist = dist;
          best = { col: c, row: r };
        }
      }
    }
    if (best) return best;
  }
  return null;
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

export function planErrandPath(grid, originUnitId, targetUnitId) {
  const targetDoor = grid.doorsByUnit.get(targetUnitId);
  if (!targetDoor) return null;
  const originDoor = originUnitId && originUnitId !== targetUnitId
    ? grid.doorsByUnit.get(originUnitId)
    : null;
  const start = originDoor || grid.liftCell;
  return findFloorPath(grid, start, targetDoor, ERRAND_ALLOWED);
}

export function planHallwayPath(grid, startCell, goalCell) {
  return findFloorPath(grid, startCell, goalCell, HALLWAY_ALLOWED);
}

export function planWanderPath(grid, startCell, goalCell) {
  return findFloorPath(grid, startCell, goalCell, WANDER_ALLOWED);
}

/**
 * Verify every segment of a cell path clears all obstacles in `grid.obstacles` by at least
 * `minClearance` meters. Returns `{ ok, minDistance }` so callers can safely skip unsafe walks.
 */
export function pathClearance(grid, cellPath, minClearance = ACTOR_RADIUS * 0.5) {
  if (!grid || !cellPath || cellPath.length === 0) return { ok: false, minDistance: 0 };
  const pts = cellPath.map(cellToWorld);
  let minDistance = Infinity;
  for (const obs of grid.obstacles || []) {
    for (let i = 0; i < pts.length; i++) {
      const a = pts[i];
      const b = pts[Math.min(i + 1, pts.length - 1)];
      const d = segmentRectDistance(a.x, a.z, b.x, b.z, obs);
      if (d < minDistance) minDistance = d;
      if (d < minClearance) return { ok: false, minDistance: d, obstacle: obs };
    }
  }
  return { ok: true, minDistance };
}
