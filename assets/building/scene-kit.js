// Building view Scene Kit (`plan/building-3d/02A.2`): the single place for models, geometry,
// Chrysler-inspired Art Deco architecture, light/dark palettes, lighting, and figure poses.
// Revising the visual look changes this module alone.
import * as THREE from './three-0.170.0.module.min.js';
import { GLTFLoader } from './GLTFLoader-0.170.0.js';
import * as SkeletonUtils from './SkeletonUtils-0.170.0.js';

export const MODEL_BASE = '/assets/building/models/';
export const MOVING_FIGURE_LIMIT = 40;

// Exact inventory of vendored Polyfork `.glb` files (CC BY 4.0, polyfork.dev).
// Verified 1-to-1 against `assets/building/models/` and `building_assets.rs` by unit tests.
export const SCENE_MODELS = Object.freeze({
  desk: 'office-desk-021eb3.glb',
  chair: 'task-chair-ccd944.glb',
  monitor: 'desk-monitor-32cfce.glb',
  keyboard: 'desk-keyboard-6cd4d9.glb',
  paper: 'paper-stack-713359.glb',
  mug: 'office-mug-8afee0.glb',
  rack: 'small-server-rack-8ae0a4.glb',
  bookcase: 'alcove-bookcase-83894d.glb',
  cabinet: 'filing-cabinet-f8a251.glb',
  plant: 'floor-houseplant-8fad17.glb',
  shrub: 'potted-shrub-43bd21.glb',
  planter: 'acoustic-planter-divider-3e9130.glb',
  art: 'framed-wall-art-d2c8a2.glb',
  whiteboard: 'whiteboard-ea98f7.glb',
  easel: 'flipchart-easel-6d1844.glb',
  lift: 'lift-landing-door-0e2c02.glb',
  sofa: 'sofa-9c0e7e.glb',
  coffeetable: 'coffee-table-acc698.glb',
  teapoint: 'tea-point-counter-module-1ad43e.glb',
  lamp: 'arc-floor-lamp-fa0b5f.glb',
  totem: 'office-directory-totem-619d45.glb',
  robot: 'service-robot-93f82e.glb',
  staffA: 'standing-worker-on-a-8a0f9a.glb',
  staffB: 'seated-office-worker-854671.glb',
  staffC: 'visitor-with-badge-1005a3.glb',
  courier: 'delivery-courier-327e30.glb',
  cleaner: 'clean-room-technician-da290a.glb',
  builder: 'construction-worker-c1ad8c.glb',
  box: 'cardboard-delivery-box-59cc68.glb',
  oak: 'oak-tree-50ee7c.glb',
  rock: 'medium-rock-e08405.glb',
  cloud: 'towering-cloud-2e00f1.glb',
});

export const FLOOR_DIMS = Object.freeze({
  width: 26,
  depth: 15,
  officeWidth: 5.5,
  hallMinZ: 6.5,
  hallMaxZ: 8.5,
  wallHeight: 2.3,
  lowWallHeight: 0.78,
  storeyHeight: 2.4,
});

export const PALETTES = Object.freeze({
  dark: {
    sky: '#181e30',
    fog: '#1c2338',
    ambient: '#9bb4e0',
    ambientIntensity: 0.95,
    sun: '#ffd8a8',
    sunIntensity: 1.35,
    fill: '#6088d0',
    fillIntensity: 0.45,
    slab: '#3b4254',
    wall: '#dcd4c5',
    lowWall: '#cbc2b2',
    hallway: '#c8c0b2',
    hallBorder: '#474f63',
    brass: '#d4af62',
    bronze: '#363b47',
    limestone: '#cfc6b5',
    spandrel: '#2b3346',
    archivedFloor: '#777b84',
    islandRock: '#635354',
    islandGrass: '#669944',
    winLit: '#ffa438',
    winDark: '#2a3347',
    selectHighlight: '#60a5fa',
    agentRing: '#38bdf8',
  },
  light: {
    sky: '#d9e6f6',
    fog: '#e2ebf7',
    ambient: '#ffffff',
    ambientIntensity: 1.15,
    sun: '#fff5e0',
    sunIntensity: 1.45,
    fill: '#a6c4eb',
    fillIntensity: 0.55,
    slab: '#566075',
    wall: '#f2ece0',
    lowWall: '#e5ded0',
    hallway: '#dfd8cb',
    hallBorder: '#697288',
    brass: '#c99e42',
    bronze: '#485060',
    limestone: '#e9e2d4',
    spandrel: '#434d63',
    archivedFloor: '#b5b8be',
    islandRock: '#8b7466',
    islandGrass: '#84c04c',
    winLit: '#f59e0b',
    winDark: '#475569',
    selectHighlight: '#2563eb',
    agentRing: '#0284c7',
  },
});

const DEPT_COLOURS = [
  '#3b82f6', '#10b981', '#f59e0b', '#ec4899',
  '#6366f1', '#14b8a6', '#f97316', '#8b5cf6',
];

const STATUS_COLORS = Object.freeze({
  working: '#4f8dff',
  queued: '#60a5fa',
  awaiting_review: '#ffb020',
  needs_attention: '#ef4444',
});

function hashUuid(id) {
  let h = 2166136261 >>> 0;
  for (let i = 0; i < id.length; i++) {
    h ^= id.charCodeAt(i);
    h = Math.imul(h, 16777619) >>> 0;
  }
  return h;
}

export function departmentColor(topLevelId) {
  return DEPT_COLOURS[hashUuid(String(topLevelId || '')) % DEPT_COLOURS.length];
}

// Module-level GLB cache: each model file is fetched once across the page lifetime.
const loader = new GLTFLoader();
const modelCache = new Map();
const resolvedModels = new Map();

export function loadModel(key) {
  const filename = SCENE_MODELS[key];
  if (!filename) return Promise.reject(new Error(`Unknown scene model: ${key}`));
  if (!modelCache.has(key)) {
    modelCache.set(
      key,
      loader.loadAsync(`${MODEL_BASE}${filename}`).then(gltf => {
        resolvedModels.set(key, gltf);
        return gltf;
      }).catch(err => {
        modelCache.delete(key);
        resolvedModels.delete(key);
        throw err;
      })
    );
  }
  return modelCache.get(key);
}

export async function preloadModels(keys = Object.keys(SCENE_MODELS)) {
  const results = await Promise.allSettled(keys.map(k => loadModel(k)));
  const loaded = [];
  for (let i = 0; i < keys.length; i++) {
    if (results[i].status === 'fulfilled') loaded.push(keys[i]);
  }
  return loaded;
}

function mixHex(a, b, t) {
  return '#' + new THREE.Color(a).lerp(new THREE.Color(b), t).getHexString();
}

function storeyLitCount(openWork, offices, workingAgents = null, agents = 0) {
  if (workingAgents != null && workingAgents > 0 && agents > 0) {
    return Math.min(8, Math.max(1, Math.round((Math.min(workingAgents, agents) / agents) * 8)));
  }
  if (openWork == null || openWork <= 0) return 0;
  const scale = Math.max(4, (offices || 1) * 2);
  return Math.min(8, Math.max(1, Math.ceil((Math.min(openWork, scale) / scale) * 8)));
}

export function createSceneKit(themeName = 'dark', { onRenderNeeded } = {}) {
  const scene = new THREE.Scene();
  const boxGeom = new THREE.BoxGeometry(1, 1, 1);
  const orbGeom = new THREE.IcosahedronGeometry(0.16, 1);
  const ringGeom = new THREE.RingGeometry(0.38, 0.52, 20);
  ringGeom.rotateX(-Math.PI / 2);

  const materials = new Map();
  const tintedMats = new Map();
  const hitBoxMat = new THREE.MeshBasicMaterial({
    transparent: true,
    opacity: 0,
    depthWrite: false,
    colorWrite: false,
  });

  function mat(color, opts = {}) {
    if (opts.hitBox) return hitBoxMat;
    const key = [
      color, opts.e || '', opts.ei || 0, opts.op ?? 1,
      opts.rough ?? 0.88, opts.metal ?? 0,
    ].join('|');
    let m = materials.get(key);
    if (!m) {
      m = new THREE.MeshStandardMaterial({
        color,
        flatShading: true,
        roughness: opts.rough ?? 0.88,
        metalness: opts.metal ?? 0,
        emissive: opts.e || '#000000',
        emissiveIntensity: opts.ei || 0,
        transparent: (opts.op ?? 1) < 1,
        opacity: opts.op ?? 1,
      });
      materials.set(key, m);
    }
    return m;
  }

  function tintedMaterial(baseMat, hex) {
    const key = `${baseMat.uuid}|${hex}`;
    let m = tintedMats.get(key);
    if (!m) {
      m = baseMat.clone();
      m.color = new THREE.Color(hex);
      tintedMats.set(key, m);
    }
    return m;
  }

  const ambient = new THREE.AmbientLight('#ffffff', 1);
  const sun = new THREE.DirectionalLight('#fff5e0', 1.35);
  sun.position.set(22, 34, 24);
  const fill = new THREE.DirectionalLight('#6088d0', 0.45);
  fill.position.set(-18, 14, -16);
  scene.add(ambient, sun, fill);

  let palette = PALETTES[themeName] || PALETTES.dark;
  const worldRoot = new THREE.Group();
  scene.add(worldRoot);

  let buildGen = 0;
  let disposed = false;
  let activeMixers = [];
  const activeTimers = new Set();

  function clearWorldRoot() {
    buildGen++;
    for (const timer of activeTimers) clearTimeout(timer);
    activeTimers.clear();
    for (const mixer of activeMixers) {
      mixer.stopAllAction();
      mixer.uncacheRoot(mixer.getRoot());
    }
    activeMixers = [];
    worldRoot.traverse(node => {
      if (node.isSkinnedMesh && node.skeleton) {
        node.skeleton.dispose();
      }
    });
    while (worldRoot.children.length > 0) {
      worldRoot.remove(worldRoot.children[0]);
    }
  }

  function setTheme(name) {
    palette = PALETTES[name] || PALETTES.dark;
    scene.background = new THREE.Color(palette.sky);
    scene.fog = new THREE.Fog(palette.fog, 55, 130);
    ambient.color.set(palette.ambient);
    ambient.intensity = palette.ambientIntensity;
    sun.color.set(palette.sun);
    sun.intensity = palette.sunIntensity;
    fill.color.set(palette.fill);
    fill.intensity = palette.fillIntensity;
  }
  setTheme(themeName);

  function addBox(parent, x, z, y, w, d, h, color, opts = {}) {
    const mesh = new THREE.Mesh(boxGeom, mat(color, opts));
    mesh.scale.set(w, h, d);
    mesh.position.set(x + w / 2, y + h / 2, z + d / 2);
    if (opts.userData) mesh.userData = opts.userData;
    parent.add(mesh);
    return mesh;
  }

  function placeModel(parent, key, x, z, y = 0, rot = 0, opts = {}) {
    const resolved = resolvedModels.get(key);
    const promise = modelCache.get(key);
    if (!resolved && !promise) return null;
    const holder = new THREE.Group();
    holder.position.set(x, y, z);
    holder.rotation.y = rot;
    if (opts.scale) holder.scale.setScalar(opts.scale);
    if (opts.userData) holder.userData = opts.userData;
    parent.add(holder);

    const attachGltf = gltf => {
      const rigged = gltf.animations && gltf.animations.length > 0;
      const obj = rigged ? SkeletonUtils.clone(gltf.scene) : gltf.scene.clone(true);
      obj.traverse(node => {
        if (node.isMesh) {
          node.frustumCulled = false;
          if (opts.tint && node.material) {
            node.material = tintedMaterial(node.material, opts.tint);
          }
          if (opts.userData) node.userData = opts.userData;
        }
      });
      holder.add(obj);
      if (opts.carryBox) {
        placeModel(holder, 'box', 0, 0.36, 0.96, 0, { scale: 0.42 });
      }
      if (rigged && opts.pose && opts.mixers) {
        const clip = gltf.animations.find(a => a.name === opts.pose) || gltf.animations[0];
        if (clip) {
          const mixer = new THREE.AnimationMixer(obj);
          const action = mixer.clipAction(clip);
          action.play();
          mixer.setTime(opts.phase || 0.25);
          opts.mixers.push(mixer);
          holder.userData.mixer = mixer;
          holder.userData.clips = gltf.animations;
          holder.userData.action = action;
        }
      }
      if (opts.onReady) opts.onReady(holder, obj, rigged);
      onRenderNeeded?.();
    };

    if (resolved) {
      attachGltf(resolved);
    } else {
      const gen = buildGen;
      promise.then(
        gltf => {
          if (disposed || gen !== buildGen || !holder.parent) return;
          attachGltf(gltf);
        },
        () => {}
      );
    }

    return holder;
  }

  function officeOrigin(unit) {
    const { width, depth, officeWidth, hallMinZ, hallMaxZ } = FLOOR_DIMS;
    if (unit.side === 'lobby') {
      return { x: 0, z: 0, w: width - 4, d: depth };
    }
    const x = (unit.slot % 4) * officeWidth;
    if (unit.side === 'north') {
      return { x, z: 0, w: officeWidth, d: hallMinZ };
    }
    return { x, z: hallMaxZ, w: officeWidth, d: depth - hallMaxZ };
  }

  function deskCoords(origin, deskSlot, isLobby) {
    const cols = isLobby ? 3 : 2;
    const col = deskSlot % cols;
    const row = Math.floor(deskSlot / cols);
    const padX = isLobby ? 3.2 : 1.05;
    const stepX = isLobby ? 5.2 : 2.25;
    const padZ = isLobby ? 2.4 : 1.35;
    const stepZ = isLobby ? 3.8 : 1.65;
    return {
      x: origin.x + padX + col * stepX,
      z: origin.z + padZ + row * stepZ,
    };
  }

  function createDeskWorkDecor(parent, x, z) {
    const group = new THREE.Group();
    group.position.set(x, 0, z);
    // Screen glow bar (queued / working)
    const screenGlow = new THREE.Mesh(
      boxGeom,
      mat(STATUS_COLORS.working, { e: STATUS_COLORS.working, ei: 1.4, rough: 0.2 })
    );
    screenGlow.scale.set(0.56, 0.34, 0.08);
    screenGlow.position.set(-0.22, 1.05, 0.05);
    screenGlow.visible = false;
    group.add(screenGlow);

    // Amber orb + paper stack (awaiting_review)
    const reviewOrb = new THREE.Mesh(
      orbGeom,
      mat(STATUS_COLORS.awaiting_review, { e: STATUS_COLORS.awaiting_review, ei: 2.0, rough: 0.2 })
    );
    reviewOrb.position.set(0.35, 1.38, 0.12);
    reviewOrb.visible = false;
    group.add(reviewOrb);

    const paperHolder = new THREE.Group();
    paperHolder.visible = false;
    placeModel(paperHolder, 'paper', 0.38, 0.14, 0.76, 0.15);
    group.add(paperHolder);

    // Red orb (needs_attention)
    const attentionOrb = new THREE.Mesh(
      orbGeom,
      mat(STATUS_COLORS.needs_attention, { e: STATUS_COLORS.needs_attention, ei: 2.2, rough: 0.2 })
    );
    attentionOrb.position.set(0.0, 1.56, 0.0);
    attentionOrb.visible = false;
    group.add(attentionOrb);

    // Errand pulse ring (used in reduced motion / batch 3)
    const errandMark = new THREE.Mesh(
      ringGeom,
      mat(STATUS_COLORS.working, { e: STATUS_COLORS.working, ei: 2.0, rough: 0.2 })
    );
    errandMark.position.set(0, 0.06, 0);
    errandMark.visible = false;
    group.add(errandMark);

    parent.add(group);
    return {
      group,
      screenGlow,
      reviewOrb,
      paperHolder,
      attentionOrb,
      errandMark,
      apply(work) {
        const w = work || {};
        const lit = (w.working || 0) > 0 || (w.queued || 0) > 0;
        const review = (w.awaiting_review || 0) > 0;
        const attention = (w.needs_attention || 0) > 0;
        screenGlow.visible = lit;
        reviewOrb.visible = review;
        paperHolder.visible = review;
        attentionOrb.visible = attention;
      },
    };
  }

  function buildBuilding(doc, currentSelection = {}) {
    clearWorldRoot();
    const { width, depth, officeWidth, hallMinZ, hallMaxZ, wallHeight, lowWallHeight, storeyHeight } = FLOOR_DIMS;
    const cx = width / 2;
    const cz = depth / 2;
    const openIndex = doc.floor.index;
    const baseY = openIndex * storeyHeight;

    const root = new THREE.Group();
    root.position.set(-cx, -baseY, -cz);
    worldRoot.add(root);

    const pickables = [];
    const mixers = [];
    activeMixers = mixers;
    const officesById = new Map();
    const desksById = new Map();
    const seatsByAgent = new Map();
    const seatsByDeskAgent = new Map();
    const storeyLights = new Map();

    // Floating island foundation under ground floor
    addBox(root, -4.5, -3.5, -2.6, width + 9, depth + 7, 1.9, palette.islandRock);
    addBox(root, -4.8, -3.8, -0.7, width + 9.6, depth + 7.6, 0.7, palette.islandGrass);
    placeModel(root, 'oak', -2.6, -1.8, 0, 0.4, { scale: 0.5 });
    placeModel(root, 'oak', width + 2.4, depth + 1.5, 0, 1.8, { scale: 0.48 });
    placeModel(root, 'rock', -3.0, depth + 1.2, 0, 0.9, { scale: 0.9 });
    placeModel(root, 'cloud', -8, -7, baseY + 11, 0.2, { scale: 1.2 });
    placeModel(root, 'cloud', width + 7, -6, baseY + 13, 1.1, { scale: 1.0 });

    const windowMatLit = () => mat(palette.winLit, { e: palette.winLit, ei: 0.9, rough: 0.2 });
    const windowMatDark = () => mat(palette.winDark, { rough: 0.25, metal: 0.2 });

    function buildStorey(parent, fl) {
      const y0 = fl.index * storeyHeight;
      addBox(parent, -0.35, -0.35, y0, width + 0.7, depth + 0.7, storeyHeight - 0.12, palette.limestone);
      addBox(parent, -0.38, -0.38, y0 + storeyHeight - 0.12, width + 0.76, depth + 0.76, 0.12, palette.brass, { rough: 0.3, metal: 0.55 });
      const litCount = storeyLitCount(fl.open_work, fl.offices, fl.working_agents, fl.agents);
      const windows = [];
      for (let w = 0; w < 8; w++) {
        const isLit = w < litCount;
        const win = addBox(
          parent,
          1.2 + w * 3.0,
          depth + 0.36,
          y0 + 0.55,
          1.8,
          0.06,
          1.15,
          isLit ? palette.winLit : palette.winDark,
          isLit ? { e: palette.winLit, ei: 0.9, rough: 0.2 } : { rough: 0.25, metal: 0.2 }
        );
        windows.push(win);
      }
      storeyLights.set(fl.index, { windows, offices: fl.offices, agents: fl.agents, litCount });
    }

    // Lower storeys (0 .. openIndex - 1) stay visible as plain storeys below the open floor.
    // The open-floor facade + upper storeys (> openIndex) + Art Deco crown live in
    // `upperStoreysGroup`, which shows in Far ("Tower") zoom and hides in Middle/Near cutaway.
    const upperStoreysGroup = new THREE.Group();
    upperStoreysGroup.visible = false;
    root.add(upperStoreysGroup);

    for (const fl of doc.building.floors) {
      if (fl.index < openIndex) {
        buildStorey(root, fl);
      } else {
        buildStorey(upperStoreysGroup, fl);
      }
    }
    const crownY = doc.building.floors.length * storeyHeight;
    addBox(upperStoreysGroup, 1.5, 1.2, crownY, width - 3, depth - 2.4, 0.9, palette.limestone);
    addBox(upperStoreysGroup, 4.5, 2.8, crownY + 0.9, width - 9, depth - 5.6, 1.1, palette.brass, { rough: 0.3, metal: 0.55 });
    addBox(upperStoreysGroup, cx - 0.35, cz - 0.35, crownY + 2.0, 0.7, 0.7, 2.8, palette.brass, { rough: 0.25, metal: 0.65 });

    // Open floor slab + Art Deco brass perimeter trim + central terrazzo hallway
    const floorGroup = new THREE.Group();
    floorGroup.position.set(0, baseY, 0);
    root.add(floorGroup);

    addBox(floorGroup, -0.35, -0.35, -0.45, width + 0.7, depth + 0.7, 0.45, palette.slab);
    addBox(floorGroup, -0.38, -0.38, -0.08, width + 0.76, depth + 0.76, 0.08, palette.brass, { rough: 0.3, metal: 0.55 });

    // Back perimeter walls (North & West) with Art Deco bronze & brass caps
    addBox(floorGroup, -0.15, -0.15, 0, width + 0.3, 0.15, wallHeight, palette.wall);
    addBox(floorGroup, -0.15, -0.15, wallHeight, width + 0.3, 0.17, 0.08, palette.brass, { rough: 0.3, metal: 0.55 });
    addBox(floorGroup, -0.15, 0, 0, 0.15, depth, wallHeight, palette.wall);
    addBox(floorGroup, -0.15, 0, wallHeight, 0.17, depth, 0.08, palette.brass, { rough: 0.3, metal: 0.55 });

    // Hallway & lounge (East end: x = 22..26)
    if (doc.floor.kind === 'offices') {
      addBox(floorGroup, 0, hallMinZ, 0, width, hallMaxZ - hallMinZ, 0.02, palette.hallway);
      addBox(floorGroup, 0.5, hallMinZ + 0.42, 0.02, 21.2, 1.16, 0.01, palette.hallBorder);
      addBox(floorGroup, 0.8, hallMinZ + 0.94, 0.03, 20.6, 0.12, 0.01, palette.brass, { rough: 0.3, metal: 0.55 });
    }
    // Lift bank & lounge at east end (x = 22..26)
    addBox(floorGroup, 22, 0, 0, width - 22, hallMinZ, 0.02, mixHex(palette.wall, palette.brass, 0.15));
    addBox(floorGroup, 22, hallMaxZ, 0, width - 22, depth - hallMaxZ, 0.02, mixHex(palette.wall, palette.hallBorder, 0.12));
    placeModel(floorGroup, 'lift', 23.0, 0.8, 0, 0);
    placeModel(floorGroup, 'lift', 24.7, 0.8, 0, 0);
    placeModel(floorGroup, 'totem', 22.5, hallMinZ - 0.8, 0, 0);
    placeModel(floorGroup, 'sofa', 23.8, hallMaxZ + 1.4, 0, Math.PI);
    placeModel(floorGroup, 'coffeetable', 23.8, hallMaxZ + 2.8, 0, 0);
    placeModel(floorGroup, 'teapoint', 24.5, hallMaxZ + 4.8, 0, -Math.PI / 2);
    placeModel(floorGroup, 'lamp', 22.6, hallMaxZ + 4.9, 0, 0);

    // Offices / lobby units
    for (const unit of doc.floor.units) {
      const origin = officeOrigin(unit);
      const isLobby = unit.side === 'lobby';
      const accent = departmentColor(unit.top_level_id);
      const floorTint = unit.archived
        ? palette.archivedFloor
        : mixHex(accent, palette.wall, 0.65);

      const floorMesh = addBox(
        floorGroup,
        origin.x + 0.04,
        origin.z + 0.04,
        0.01,
        origin.w - 0.08,
        origin.d - 0.08,
        0.02,
        floorTint,
        { userData: { kind: 'office', departmentId: unit.id } }
      );
      pickables.push(floorMesh);

      // Office selection highlight outline
      const selHighlight = addBox(
        floorGroup,
        origin.x + 0.06,
        origin.z + 0.06,
        0.035,
        origin.w - 0.12,
        origin.d - 0.12,
        0.03,
        palette.selectHighlight,
        { e: palette.selectHighlight, ei: 0.8, op: 0.25 }
      );
      selHighlight.visible = false;

      // Low partition wall along hallway with doorway gap in the middle (for non-lobby offices)
      if (!isLobby) {
        const wallZ = unit.side === 'north' ? hallMinZ - 0.12 : hallMaxZ;
        const doorLeft = origin.x + origin.w * 0.5 - 0.65;
        const doorRight = origin.x + origin.w * 0.5 + 0.65;
        addBox(floorGroup, origin.x, wallZ, 0, doorLeft - origin.x, 0.12, lowWallHeight, palette.lowWall);
        addBox(floorGroup, doorRight, wallZ, 0, origin.x + origin.w - doorRight, 0.12, lowWallHeight, palette.lowWall);
        addBox(floorGroup, doorLeft, wallZ, 0.02, doorRight - doorLeft, 0.12, 0.015, palette.brass, { rough: 0.3, metal: 0.55 });
        // Side divider wall
        addBox(floorGroup, origin.x + origin.w - 0.08, origin.z, 0, 0.08, origin.d, lowWallHeight + 0.4, palette.lowWall);
      }

      // Deterministic decorations (`01A.7`)
      const plantKey = unit.decoration?.plant === 'fern'
        ? 'shrub'
        : unit.decoration?.plant === 'monstera'
          ? 'planter'
          : 'plant';
      placeModel(floorGroup, plantKey, origin.x + 0.55, origin.z + 0.55, 0, 0.5, { scale: plantKey === 'shrub' ? 0.65 : 0.9 });

      const artKey = unit.decoration?.artwork === 'botanical'
        ? 'whiteboard'
        : unit.decoration?.artwork === 'abstract'
          ? 'easel'
          : 'art';
      placeModel(floorGroup, artKey, origin.x + origin.w - 0.85, origin.z + 0.3, artKey === 'art' ? 1.15 : 0, 0, { scale: 0.95 });

      // Unit resource props (`01B.5`)
      if (unit.props?.knowledge) {
        placeModel(floorGroup, 'bookcase', origin.x + 0.35, origin.z + 2.0, 0, Math.PI / 2, { scale: 0.85 });
      }
      if (unit.props?.connections) {
        placeModel(floorGroup, 'rack', origin.x + 0.4, origin.z + 3.4, 0, Math.PI / 2, { scale: 1.0 });
      }
      if (unit.props?.skills) {
        placeModel(floorGroup, 'cabinet', origin.x + 0.35, origin.z + 4.6, 0, Math.PI / 2, { scale: 0.85 });
      }

      // Lead standing at head position
      if (unit.lead) {
        const lx = origin.x + origin.w * 0.5;
        const lz = unit.side === 'south' ? origin.z + origin.d - 0.9 : origin.z + 0.85;
        if (unit.lead.kind === 'agent') {
          placeModel(floorGroup, 'robot', lx, lz, 0, 0.2, {
            tint: mixHex(accent, '#ffffff', 0.45),
            pose: 'Idle',
            phase: 0.3,
            mixers,
          });
        } else {
          placeModel(floorGroup, 'staffA', lx, lz, 0, 0.2, { pose: 'Idle', phase: 0.2, mixers });
        }
      }

      // Standing company people (never walk the hallway — decision 3)
      const staffModels = ['staffA', 'staffB', 'staffC'];
      (unit.people || []).forEach((person, pIdx) => {
        const px = origin.x + 1.0 + (pIdx % 3) * 1.4;
        const pz = origin.z + origin.d - 1.1 - Math.floor(pIdx / 3) * 0.9;
        placeModel(floorGroup, staffModels[pIdx % staffModels.length], px, pz, 0, 0.4 + pIdx * 0.3, {
          pose: 'Idle',
          phase: 0.15 * (pIdx + 1),
          mixers,
        });
      });

      // Desks and seats
      for (const desk of unit.desks || []) {
        const { x: dx, z: dz } = deskCoords(origin, desk.slot, isLobby);
        const deskUserData = {
          kind: 'desk',
          departmentId: unit.id,
          deskId: desk.id,
          readable: desk.readable,
        };
        const hitBox = addBox(
          floorGroup,
          dx - 0.85,
          dz - 0.5,
          0.02,
          1.7,
          1.0,
          0.95,
          accent,
          { hitBox: true, userData: deskUserData }
        );
        pickables.push(hitBox);

        const deskHighlight = new THREE.Mesh(
          ringGeom,
          mat(palette.selectHighlight, { e: palette.selectHighlight, ei: 1.6, rough: 0.2 })
        );
        deskHighlight.scale.setScalar(1.9);
        deskHighlight.position.set(dx, 0.05, dz);
        deskHighlight.visible = false;
        floorGroup.add(deskHighlight);

        placeModel(floorGroup, 'desk', dx, dz, 0, 0, {
          tint: desk.readable ? undefined : '#8a92a0',
          userData: deskUserData,
        });
        placeModel(floorGroup, 'monitor', dx - 0.28, dz + 0.08, 0.75, Math.PI);
        placeModel(floorGroup, 'keyboard', dx + 0.18, dz - 0.08, 0.75, Math.PI);
        placeModel(floorGroup, 'chair', dx - 0.35, dz - 0.65, 0, 0.4);
        if (desk.slot % 2 === 0) {
          placeModel(floorGroup, 'mug', dx + 0.52, dz - 0.16, 0.75, 0.6, { scale: 1.3 });
        }

        const workDecor = createDeskWorkDecor(floorGroup, dx, dz);
        workDecor.apply(desk.work);

        const seatRefs = [];
        for (const seat of desk.seats || []) {
          const sx = dx - 0.55 + seat.slot * 0.55;
          const sz = dz - 0.72;
          const seatUserData = {
            kind: 'seat',
            departmentId: unit.id,
            deskId: desk.id,
            agentId: seat.agent_id,
          };
          const seatHit = addBox(
            floorGroup,
            sx - 0.25,
            sz - 0.25,
            0.05,
            0.5,
            0.5,
            1.6,
            accent,
            { hitBox: true, userData: seatUserData }
          );
          pickables.push(seatHit);

          const robotHolder = placeModel(floorGroup, 'robot', sx, sz, 0, 0.25, {
            tint: mixHex(accent, '#ffffff', 0.42),
            pose: 'Idle',
            phase: 0.2 * (seat.slot + 1),
            mixers,
            userData: seatUserData,
          });

          const activeOrb = new THREE.Mesh(
            orbGeom,
            mat(STATUS_COLORS.working, { e: STATUS_COLORS.working, ei: 2.2, rough: 0.2 })
          );
          activeOrb.position.set(sx, 2.05, sz);
          activeOrb.visible = seat.active === true;
          floorGroup.add(activeOrb);

          const selectRing = new THREE.Mesh(
            ringGeom,
            mat(palette.agentRing, { e: palette.agentRing, ei: 1.8, rough: 0.2 })
          );
          selectRing.position.set(sx, 0.055, sz);
          selectRing.visible = false;
          floorGroup.add(selectRing);

          const seatEntry = {
            agentId: seat.agent_id,
            deskId: desk.id,
            departmentId: unit.id,
            homeX: sx,
            homeZ: sz,
            worldPos: new THREE.Vector3(sx - cx, 0.85, sz - cz),
            robotHolder,
            activeOrb,
            selectRing,
            active: seat.active === true,
          };
          seatRefs.push(seatEntry);
          if (!seatsByAgent.has(seat.agent_id)) seatsByAgent.set(seat.agent_id, []);
          seatsByAgent.get(seat.agent_id).push(seatEntry);
          seatsByDeskAgent.set(`${desk.id}:${seat.agent_id}`, seatEntry);
        }

        desksById.set(desk.id, {
          id: desk.id,
          departmentId: unit.id,
          readable: desk.readable,
          x: dx,
          z: dz,
          worldPos: new THREE.Vector3(dx - cx, 0.45, dz - cz),
          doorX: origin.x + origin.w * 0.5,
          doorZ: isLobby ? dz : (unit.side === 'north' ? hallMinZ : hallMaxZ),
          workDecor,
          highlight: deskHighlight,
          seats: seatRefs,
        });
      }

      officesById.set(unit.id, {
        id: unit.id,
        origin,
        worldPos: new THREE.Vector3(origin.x + origin.w * 0.5 - cx, 0.04, origin.z + origin.d * 0.5 - cz),
        doorX: origin.x + origin.w * 0.5,
        doorZ: isLobby ? origin.z + origin.d * 0.5 : (unit.side === 'north' ? hallMinZ : hallMaxZ),
        highlight: selHighlight,
      });
    }

    // Dynamic actors layer for Batch 3 errands, idle wandering, and outside workers
    const actorsLayer = new THREE.Group();
    floorGroup.add(actorsLayer);

    function updateSelection(sel = {}) {
      for (const office of officesById.values()) {
        office.highlight.visible = sel.departmentId === office.id;
      }
      for (const desk of desksById.values()) {
        desk.highlight.visible = sel.deskId === desk.id;
      }
      let highlightedSeats = 0;
      for (const [agentId, list] of seatsByAgent.entries()) {
        const match = Boolean(sel.agentId && sel.agentId === agentId);
        for (const s of list) {
          s.selectRing.visible = match;
          if (match) highlightedSeats++;
        }
      }
      return highlightedSeats;
    }

    function applyDeskWork(deskId, work, activeAgentIds) {
      const entry = desksById.get(deskId);
      if (!entry) return false;
      entry.workDecor.apply(work);
      const activeSet = new Set(activeAgentIds || []);
      for (const seat of entry.seats) {
        const isActive = work ? activeSet.has(seat.agentId) : false;
        seat.active = isActive;
        seat.activeOrb.visible = isActive;
      }
      return true;
    }

    function setTowerMode(isFar) {
      const next = Boolean(isFar);
      if (upperStoreysGroup.visible !== next) {
        upperStoreysGroup.visible = next;
        onRenderNeeded?.();
      }
    }

    function applyStoreyOpenWork(floorIndex, openWork, workingAgents = null) {
      const entry = storeyLights.get(floorIndex);
      if (!entry) return 0;
      const litCount = storeyLitCount(openWork, entry.offices, workingAgents, entry.agents);
      entry.litCount = litCount;
      const litMat = windowMatLit();
      const darkMat = windowMatDark();
      entry.windows.forEach((win, idx) => {
        win.material = idx < litCount ? litMat : darkMat;
      });
      onRenderNeeded?.();
      return litCount;
    }

    function setActorPose(holder, poseName) {
      if (!holder?.userData?.mixer || !holder.userData.clips) return;
      const clip = holder.userData.clips.find(a => a.name === poseName) || holder.userData.clips[0];
      if (!clip) return;
      if (holder.userData.action?.getClip?.() === clip) return;
      holder.userData.action?.stop();
      const action = holder.userData.mixer.clipAction(clip);
      action.reset().play();
      holder.userData.action = action;
    }

    function removeActor(holder) {
      if (!holder) return;
      const mixer = holder.userData?.mixer;
      if (mixer) {
        mixer.stopAllAction();
        mixer.uncacheRoot(mixer.getRoot());
        const idx = mixers.indexOf(mixer);
        if (idx >= 0) mixers.splice(idx, 1);
      }
      holder.traverse(node => {
        if (node.isSkinnedMesh && node.skeleton) node.skeleton.dispose();
      });
      holder.parent?.remove(holder);
      onRenderNeeded?.();
    }

    function storeyLitWindows() {
      const out = {};
      for (const [idx, entry] of storeyLights.entries()) {
        out[idx] = entry.litCount;
      }
      return out;
    }

    function flashErrandMark(deskId) {
      const entry = desksById.get(deskId);
      if (!entry) return;
      entry.workDecor.errandMark.visible = true;
      onRenderNeeded?.();
      const gen = buildGen;
      const timer = setTimeout(() => {
        activeTimers.delete(timer);
        if (disposed || gen !== buildGen) return;
        if (entry.workDecor.errandMark) entry.workDecor.errandMark.visible = false;
        onRenderNeeded?.();
      }, 1200);
      activeTimers.add(timer);
    }

    updateSelection(currentSelection);

    return {
      floorGroup,
      actorsLayer,
      upperStoreysGroup,
      pickables,
      mixers,
      officesById,
      desksById,
      seatsByAgent,
      seatsByDeskAgent,
      storeyLights,
      placeModel: (key, x, z, y, rot, opts) => placeModel(actorsLayer, key, x, z, y, rot, { ...opts, mixers }),
      setActorPose,
      removeActor,
      setTowerMode,
      isUpperStoreysVisible: () => upperStoreysGroup.visible,
      applyStoreyOpenWork,
      storeyLitWindows,
      updateSelection,
      applyDeskWork,
      flashErrandMark,
    };
  }

  function dispose() {
    disposed = true;
    clearWorldRoot();
    boxGeom.dispose();
    orbGeom.dispose();
    ringGeom.dispose();
    hitBoxMat.dispose();
    for (const m of materials.values()) m.dispose();
    for (const m of tintedMats.values()) m.dispose();
    materials.clear();
    tintedMats.clear();
  }

  return { scene, setTheme, buildBuilding, dispose };
}
