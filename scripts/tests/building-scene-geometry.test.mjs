// Scene geometry & Tower-isolation unit tests (`plan/improve-3d` Items 1 & 5).
// Verifies that no two visible, coplanar, same-normal faces of different materials overlap in
// area across Lobby, upper cutaway (sparse & dense, light & dark, with selection), and Tower mode,
// and verifies Tower mode hides interior geometry so draw-set size is independent of seat count.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../../assets/building/three-0.170.0.module.min.js';
import { createSceneKit, ELEVATIONS, FLOOR_DIMS } from '../../assets/building/scene-kit.js';

const PLANE_EPS = 1e-4;
const AREA_EPS = 1e-5;

function makeDenseUnits(floorKind) {
  if (floorKind === 'lobby') {
    const desks = Array.from({ length: 6 }, (_, d) => ({
      id: `lobby-d${d}`,
      slot: d,
      readable: d !== 5,
      work: d === 0 ? { working: 1, queued: 0, awaiting_review: 1, needs_attention: 1, waiting: 0, open_total: 3, origin_desks: [] } : null,
      seats: Array.from({ length: 3 }, (_, s) => ({
        agent_id: `lobby-a-${d}-${s}`,
        slot: s,
        active: d === 0 && s === 0,
      })),
    }));
    return [{
      id: 'root',
      top_level_id: 'root',
      side: 'lobby',
      slot: 0,
      archived: false,
      props: { knowledge: true, connections: true, skills: true },
      decoration: { plant: 'ficus', artwork: 'landscape' },
      lead: { kind: 'agent' },
      people: [{ id: 'p0' }, { id: 'p1' }],
      desks,
    }];
  }
  const units = [];
  for (const side of ['north', 'south']) {
    for (let slot = 0; slot < 4; slot++) {
      const id = `${side}-${slot}`;
      const desks = Array.from({ length: 6 }, (_, d) => ({
        id: `${id}-d${d}`,
        slot: d,
        readable: d !== 5,
        work: d === 0 ? { working: 1, queued: 0, awaiting_review: 1, needs_attention: 1, waiting: 0, open_total: 3, origin_desks: [] } : null,
        seats: Array.from({ length: 3 }, (_, s) => ({
          agent_id: `${id}-a-${d}-${s}`,
          slot: s,
          active: d === 0 && s === 0,
        })),
      }));
      units.push({
        id,
        top_level_id: id,
        side,
        slot,
        archived: slot === 3,
        props: { knowledge: true, connections: true, skills: true },
        decoration: { plant: slot % 2 === 0 ? 'fern' : 'monstera', artwork: slot % 2 === 0 ? 'botanical' : 'abstract' },
        lead: { kind: slot % 2 === 0 ? 'agent' : 'person' },
        people: [{ id: `${id}-p0` }],
        desks,
      });
    }
  }
  return units;
}

function makeDoc(openIndex, units, floorCount = 3) {
  const floors = Array.from({ length: floorCount }, (_, index) => ({
    index,
    kind: index === 0 ? 'lobby' : 'offices',
    offices: index === 0 ? 1 : 8,
    agents: 24,
    open_work: index === 1 ? 4 : 0,
    working_agents: index === 1 ? 2 : 0,
  }));
  const floor = {
    ...floors[openIndex],
    units,
  };
  return {
    building: { floor_count: floorCount, floors },
    floor,
  };
}

function isEffectivelyVisible(obj) {
  for (let cur = obj; cur; cur = cur.parent) {
    if (!cur.visible) return false;
  }
  return true;
}

/**
 * Extract world-space axis-aligned rectangular faces for visible BoxGeometry and RingGeometry
 * meshes. Each face records its outward axis (`+x`, `-x`, `+y`, `-y`, `+z`, `-z`), plane coord,
 * 2D bounds `[u0, u1] x [v0, v1]`, material identity, and mesh name.
 */
function extractVisibleFaces(scene) {
  scene.updateMatrixWorld(true);
  const faces = [];
  const box = new THREE.Box3();
  const min = new THREE.Vector3();
  const max = new THREE.Vector3();

  scene.traverse(node => {
    if (!node.isMesh || !isEffectivelyVisible(node)) return;
    const mat = node.material;
    if (!mat || mat.colorWrite === false || mat.opacity === 0) return;

    const geomType = node.geometry?.type;
    if (geomType === 'BoxGeometry') {
      if (!node.geometry.boundingBox) node.geometry.computeBoundingBox();
      box.copy(node.geometry.boundingBox).applyMatrix4(node.matrixWorld);
      min.copy(box.min);
      max.copy(box.max);
      const label = node.name || `box@${min.x.toFixed(2)},${min.y.toFixed(2)},${min.z.toFixed(2)}`;
      faces.push(
        { axis: '+y', plane: max.y, u0: min.x, u1: max.x, v0: min.z, v1: max.z, matUuid: mat.uuid, label },
        { axis: '-y', plane: min.y, u0: min.x, u1: max.x, v0: min.z, v1: max.z, matUuid: mat.uuid, label },
        { axis: '+x', plane: max.x, u0: min.y, u1: max.y, v0: min.z, v1: max.z, matUuid: mat.uuid, label },
        { axis: '-x', plane: min.x, u0: min.y, u1: max.y, v0: min.z, v1: max.z, matUuid: mat.uuid, label },
        { axis: '+z', plane: max.z, u0: min.x, u1: max.x, v0: min.y, v1: max.y, matUuid: mat.uuid, label },
        { axis: '-z', plane: min.z, u0: min.x, u1: max.x, v0: min.y, v1: max.y, matUuid: mat.uuid, label }
      );
    } else if (geomType === 'RingGeometry') {
      if (!node.geometry.boundingBox) node.geometry.computeBoundingBox();
      box.copy(node.geometry.boundingBox).applyMatrix4(node.matrixWorld);
      min.copy(box.min);
      max.copy(box.max);
      const label = node.name || `ring@${min.x.toFixed(2)},${max.y.toFixed(2)},${min.z.toFixed(2)}`;
      faces.push({
        axis: '+y',
        plane: max.y,
        u0: min.x,
        u1: max.x,
        v0: min.z,
        v1: max.z,
        matUuid: mat.uuid,
        label,
      });
    }
  });
  return faces;
}

function findCoplanarOverlaps(faces) {
  const overlaps = [];
  for (let i = 0; i < faces.length; i++) {
    const a = faces[i];
    for (let j = i + 1; j < faces.length; j++) {
      const b = faces[j];
      if (a.axis !== b.axis) continue;
      if (a.matUuid === b.matUuid) continue;
      if (Math.abs(a.plane - b.plane) > PLANE_EPS) continue;
      const du = Math.min(a.u1, b.u1) - Math.max(a.u0, b.u0);
      const dv = Math.min(a.v1, b.v1) - Math.max(a.v0, b.v0);
      if (du > 1e-4 && dv > 1e-4 && du * dv > AREA_EPS) {
        overlaps.push({
          axis: a.axis,
          plane: Number(a.plane.toFixed(4)),
          area: Number((du * dv).toFixed(5)),
          a: a.label,
          b: b.label,
        });
      }
    }
  }
  return overlaps;
}

test('scene_geometry_detector_catches_overlapping_coplanar_faces_of_different_materials', () => {
  const scene = new THREE.Scene();
  const box = new THREE.BoxGeometry(1, 1, 1);
  const slab = new THREE.Mesh(box, new THREE.MeshStandardMaterial({ color: '#566075' }));
  slab.name = 'slab';
  slab.scale.set(26.7, 0.45, 15.7);
  slab.position.set(0, -0.225, 0);
  const badTrim = new THREE.Mesh(box, new THREE.MeshStandardMaterial({ color: '#c99e42' }));
  badTrim.name = 'overlapping-brass-box';
  badTrim.scale.set(26.76, 0.08, 15.76);
  badTrim.position.set(0, -0.04, 0);
  scene.add(slab, badTrim);

  const overlaps = findCoplanarOverlaps(extractVisibleFaces(scene));
  assert.ok(overlaps.length >= 1, 'detector must report coplanar slab/trim overlap');
  assert.equal(overlaps[0].axis, '+y');
  assert.equal(overlaps[0].plane, 0);
});

test('lobby_and_upper_cutaway_have_zero_coplanar_different_material_overlaps', () => {
  const scenarios = [
    { name: 'lobby-sparse-light', theme: 'light', open: 0, units: [{ id: 'root', top_level_id: 'root', side: 'lobby', slot: 0, desks: [] }], sel: {}, tower: false },
    { name: 'lobby-dense-dark-selected', theme: 'dark', open: 0, units: makeDenseUnits('lobby'), sel: { departmentId: 'root', deskId: 'lobby-d0', agentId: 'lobby-a-0-0' }, tower: false },
    { name: 'upper-sparse-light', theme: 'light', open: 1, units: [{ id: 'u', top_level_id: 'u', side: 'north', slot: 0, desks: [] }], sel: {}, tower: false },
    { name: 'upper-dense-light-selected', theme: 'light', open: 1, units: makeDenseUnits('offices'), sel: { departmentId: 'north-0', deskId: 'north-0-d0', agentId: 'north-0-a-0-0' }, tower: false },
    { name: 'upper-dense-dark-selected', theme: 'dark', open: 2, units: makeDenseUnits('offices'), sel: { departmentId: 'south-3', deskId: 'south-3-d0', agentId: 'south-3-a-0-0' }, tower: false },
    { name: 'tower-from-lobby', theme: 'light', open: 0, units: makeDenseUnits('lobby'), sel: {}, tower: true },
    { name: 'tower-from-upper', theme: 'dark', open: 1, units: makeDenseUnits('offices'), sel: { departmentId: 'north-0', deskId: 'north-0-d0', agentId: 'north-0-a-0-0' }, tower: true },
  ];

  for (const s of scenarios) {
    const kit = createSceneKit(s.theme, { loadModels: false });
    try {
      const built = kit.buildBuilding(makeDoc(s.open, s.units), s.sel);
      if (s.tower) built.setTowerMode(true);
      const overlaps = findCoplanarOverlaps(extractVisibleFaces(kit.scene));
      assert.deepEqual(overlaps, [], `${s.name}: found overlapping coplanar faces: ${JSON.stringify(overlaps)}`);
    } finally {
      kit.dispose();
    }
  }
});

test('tower_mode_hides_interior_and_visible_mesh_count_is_independent_of_seat_count', () => {
  const countVisibleMeshes = scene => {
    let count = 0;
    scene.traverse(node => {
      if (node.isMesh && isEffectivelyVisible(node) && node.material?.colorWrite !== false) count++;
    });
    return count;
  };

  const sparseKit = createSceneKit('light', { loadModels: false });
  const denseKit = createSceneKit('light', { loadModels: false });
  try {
    const sparseBuilt = sparseKit.buildBuilding(makeDoc(1, [{ id: 'u', top_level_id: 'u', side: 'north', slot: 0, desks: [] }]));
    const denseBuilt = denseKit.buildBuilding(makeDoc(1, makeDenseUnits('offices')));

    assert.equal(sparseBuilt.isFloorInteriorVisible(), true);
    assert.equal(denseBuilt.isFloorInteriorVisible(), true);
    assert.ok(countVisibleMeshes(denseKit.scene) > countVisibleMeshes(sparseKit.scene), 'cutaway dense floor has more meshes than sparse');

    sparseBuilt.setTowerMode(true);
    denseBuilt.setTowerMode(true);

    assert.equal(sparseBuilt.isFloorInteriorVisible(), false, 'Tower hides open-floor interior');
    assert.equal(denseBuilt.isFloorInteriorVisible(), false, 'Tower hides open-floor interior');
    assert.equal(
      countVisibleMeshes(denseKit.scene),
      countVisibleMeshes(sparseKit.scene),
      'Tower visible mesh count must be independent of interior desk/seat count'
    );
  } finally {
    sparseKit.dispose();
    denseKit.dispose();
  }
});

test('elevation_bands_are_monotonic_and_island_sits_below_lobby_slab', () => {
  assert.ok(ELEVATIONS.islandTop < ELEVATIONS.slabBottom, 'lobby island grass must end below lobby slab underside');
  assert.equal(ELEVATIONS.slabBottom + ELEVATIONS.slabHeight, 0, 'slab top sits at y = 0');
  assert.equal(ELEVATIONS.trimBottom + ELEVATIONS.trimHeight, 0, 'trim top sits flush at y = 0 outside slab');
  assert.ok(ELEVATIONS.officeHighlightBottom > ELEVATIONS.officeTileBottom + ELEVATIONS.officeTileHeight);
  assert.ok(ELEVATIONS.deskRingY > ELEVATIONS.officeHighlightBottom + ELEVATIONS.officeHighlightHeight);
  assert.ok(ELEVATIONS.seatRingY > ELEVATIONS.deskRingY);
  assert.ok(ELEVATIONS.errandMarkY > ELEVATIONS.seatRingY);
  assert.equal(FLOOR_DIMS.slabThickness, 0.45);
});
