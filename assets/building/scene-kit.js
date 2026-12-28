// Building view Scene Kit (`plan/building-3d/02A.2`, `plan/improve-3d` Items 1, 3, 5, 6):
// the single place for models, geometry, Art Deco architecture, light/dark palettes, lighting,
// and figure poses. Elevations and footprints come from `./layout.js`.
import * as THREE from './three-0.170.0.module.min.js';
import { GLTFLoader } from './GLTFLoader-0.170.0.js';
import * as SkeletonUtils from './SkeletonUtils-0.170.0.js';

const {
  FLOOR_DIMS,
  ELEVATIONS,
  DESK_HIT_SIZE,
  EAST_WING_AMENITIES,
  officeArchitecture,
  deskCoords,
  seatCoords,
  officePropPlacements,
  officeLeadCoords,
  officePersonCoords,
} = await import(`./layout.js${new URL(import.meta.url).search}`);

export { FLOOR_DIMS, ELEVATIONS };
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

// Simple visible fallback silhouettes for essential models while loading or on fetch failure.
const SUBSTITUTE_SHAPES = Object.freeze({
  desk: { w: 1.5, d: 0.85, h: 0.74, color: '#9a8b7a' },
  chair: { w: 0.45, d: 0.45, h: 0.8, color: '#5c6678' },
  robot: { w: 0.42, d: 0.42, h: 1.35, color: '#6b9bd2' },
  staffA: { w: 0.4, d: 0.4, h: 1.55, color: '#7a8a9e' },
  staffB: { w: 0.4, d: 0.4, h: 1.35, color: '#7a8a9e' },
  staffC: { w: 0.4, d: 0.4, h: 1.55, color: '#7a8a9e' },
  courier: { w: 0.4, d: 0.4, h: 1.55, color: '#b48a56' },
  cleaner: { w: 0.4, d: 0.4, h: 1.55, color: '#6ca69e' },
  builder: { w: 0.4, d: 0.4, h: 1.55, color: '#d49a44' },
  lift: { w: 1.2, d: 0.16, h: 2.0, color: '#8e8474' },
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

/**
 * Start loading all requested models and notify `onProgress` as each resolves or fails.
 */
export function preloadModels(keys = Object.keys(SCENE_MODELS), onProgress = null) {
  const loaded = new Set();
  const failed = new Set();
  const total = keys.length;
  const report = () => {
    if (!onProgress) return;
    onProgress({
      static: loaded.has('desk'),
      rigged: loaded.has('robot'),
      count: loaded.size,
      failed: failed.size,
      settled: loaded.size + failed.size,
      total,
    });
  };
  const promises = keys.map(key =>
    loadModel(key).then(
      () => {
        loaded.add(key);
        report();
        return { key, ok: true };
      },
      () => {
        failed.add(key);
        report();
        return { key, ok: false };
      }
    )
  );
  return Promise.all(promises).then(() => ({
    loaded: [...loaded],
    failed: [...failed],
    static: loaded.has('desk'),
    rigged: loaded.has('robot'),
    count: loaded.size,
    settled: loaded.size + failed.size,
    total,
  }));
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

export function createSceneKit(themeName = 'dark', { onRenderNeeded, loadModels = true } = {}) {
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
    scene.fog = new THREE.Fog(palette.fog, 55, 160);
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
    if (opts.name) mesh.name = opts.name;
    parent.add(mesh);
    return mesh;
  }

  function attachSubstitute(holder, key, opts) {
    const shape = SUBSTITUTE_SHAPES[key];
    if (!shape) return null;
    const color = opts.tint || shape.color;
    const mesh = new THREE.Mesh(boxGeom, mat(color, { rough: 0.78 }));
    mesh.scale.set(shape.w, shape.h, shape.d);
    mesh.position.set(0, shape.h * 0.5, 0);
    mesh.userData = { ...(opts.userData || {}), isSubstitute: true, modelKey: key };
    holder.add(mesh);
    return mesh;
  }

  function removeSubstitutes(holder) {
    for (let i = holder.children.length - 1; i >= 0; i--) {
      if (holder.children[i].userData?.isSubstitute) {
        holder.remove(holder.children[i]);
      }
    }
  }

  function placeModel(parent, key, x, z, y = 0, rot = 0, opts = {}) {
    if (!SCENE_MODELS[key]) return null;
    const holder = new THREE.Group();
    holder.position.set(x, y, z);
    holder.rotation.y = rot;
    if (opts.scale) holder.scale.setScalar(opts.scale);
    holder.userData = { ...(opts.userData || {}), modelKey: key };
    parent.add(holder);

    if (!loadModels) {
      return holder;
    }

    const attachGltf = gltf => {
      removeSubstitutes(holder);
      const rigged = gltf.animations && gltf.animations.length > 0;
      const obj = rigged ? SkeletonUtils.clone(gltf.scene) : gltf.scene.clone(true);
      obj.traverse(node => {
        if (node.isMesh) {
          // Restore frustum culling for static clones; skinned meshes keep frustumCulled = false
          // because bone deformation can move animated vertices beyond their bind-pose sphere.
          if (node.isSkinnedMesh) {
            node.frustumCulled = false;
          } else {
            node.frustumCulled = true;
            if (!node.geometry.boundingSphere) node.geometry.computeBoundingSphere();
          }
          if (opts.tint && node.material) {
            node.material = tintedMaterial(node.material, opts.tint);
          }
          if (opts.userData) node.userData = { ...opts.userData };
        }
      });
      holder.add(obj);
      holder.userData.modelAttached = true;
      holder.userData.modelFailed = false;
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
          if (holder.userData.pendingPose && holder.userData.pendingPose !== opts.pose) {
            setActorPose(holder, holder.userData.pendingPose);
          }
        }
      }
      if (opts.onReady) opts.onReady(holder, obj, rigged);
      onRenderNeeded?.();
    };

    const resolved = resolvedModels.get(key);
    if (resolved) {
      attachGltf(resolved);
    } else {
      attachSubstitute(holder, key, opts);
      const gen = buildGen;
      const promise = loadModel(key);
      promise.then(
        gltf => {
          if (disposed || gen !== buildGen || !holder.parent) return;
          attachGltf(gltf);
        },
        () => {
          if (disposed || gen !== buildGen || !holder.parent) return;
          holder.userData.modelFailed = true;
          // Visible substitute remains attached when an essential model fails to load.
          onRenderNeeded?.();
        }
      );
    }

    return holder;
  }

  function setActorPose(holder, poseName) {
    if (!holder) return;
    holder.userData.pendingPose = poseName;
    if (!holder.userData?.mixer || !holder.userData.clips) return;
    const clip = holder.userData.clips.find(a => a.name === poseName) || holder.userData.clips[0];
    if (!clip) return;
    if (holder.userData.action?.getClip?.() === clip) return;
    holder.userData.action?.stop();
    const action = holder.userData.mixer.clipAction(clip);
    action.reset().play();
    holder.userData.action = action;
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
    errandMark.position.set(0, ELEVATIONS.errandMarkY, 0);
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
    const {
      width,
      depth,
      hallMinZ,
      hallMaxZ,
      wallHeight,
      lowWallHeight,
      storeyHeight,
      slabThickness,
      slabOverhang,
      trimWidth,
      wallThickness,
      lowWallThickness,
      eastWingMinX,
    } = FLOOR_DIMS;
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

    // Floating island foundation strictly below the lobby slab underside (y <= -0.46).
    addBox(root, -4.5, -3.5, ELEVATIONS.islandRockBottom, width + 9, depth + 7, ELEVATIONS.islandRockHeight, palette.islandRock, { name: 'island-rock' });
    addBox(root, -4.8, -3.8, ELEVATIONS.islandGrassBottom, width + 9.6, depth + 7.6, ELEVATIONS.islandGrassHeight, palette.islandGrass, { name: 'island-grass' });
    placeModel(root, 'oak', -2.6, -1.8, ELEVATIONS.islandTop, 0.4, { scale: 0.5 });
    placeModel(root, 'oak', width + 2.4, depth + 1.5, ELEVATIONS.islandTop, 1.8, { scale: 0.48 });
    placeModel(root, 'rock', -3.0, depth + 1.2, ELEVATIONS.islandTop, 0.9, { scale: 0.9 });
    placeModel(root, 'cloud', -8, -7, baseY + 11, 0.2, { scale: 1.2 });
    placeModel(root, 'cloud', width + 7, -6, baseY + 13, 1.1, { scale: 1.0 });

    const windowMatLit = () => mat(palette.winLit, { e: palette.winLit, ei: 0.9, rough: 0.2 });
    const windowMatDark = () => mat(palette.winDark, { rough: 0.25, metal: 0.2 });

    function buildStorey(parent, fl, heightOverride = storeyHeight) {
      const y0 = fl.index * storeyHeight;
      const corniceH = ELEVATIONS.storeyCorniceHeight;
      const bodyH = Math.max(0.2, heightOverride - corniceH);
      addBox(parent, -slabOverhang, -slabOverhang, y0, width + slabOverhang * 2, depth + slabOverhang * 2, bodyH, palette.limestone, { name: `storey-${fl.index}-body` });
      addBox(parent, -slabOverhang - trimWidth, -slabOverhang - trimWidth, y0 + bodyH, width + (slabOverhang + trimWidth) * 2, depth + (slabOverhang + trimWidth) * 2, corniceH, palette.brass, { rough: 0.3, metal: 0.55, name: `storey-${fl.index}-cornice` });
      const litCount = storeyLitCount(fl.open_work, fl.offices, fl.working_agents, fl.agents);
      const windows = [];
      for (let w = 0; w < 8; w++) {
        const isLit = w < litCount;
        const win = addBox(
          parent,
          1.2 + w * 3.0,
          depth + slabOverhang + 0.01,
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

    // Lower storeys (0 .. openIndex - 1) stay visible below the open floor. The storey directly
    // beneath the open floor ends cleanly at the slab underside (`baseY - slabThickness`) so its
    // cap never competes with the open floor slab; a collar in `upperStoreysGroup` fills that
    // band only when Tower mode hides `floorGroup`.
    const upperStoreysGroup = new THREE.Group();
    upperStoreysGroup.visible = false;
    root.add(upperStoreysGroup);

    for (const fl of doc.building.floors) {
      if (fl.index < openIndex) {
        const h = fl.index === openIndex - 1 ? storeyHeight - slabThickness : storeyHeight;
        buildStorey(root, fl, h);
      } else {
        buildStorey(upperStoreysGroup, fl, storeyHeight);
      }
    }
    if (openIndex > 0) {
      const collarY = baseY - slabThickness;
      const corniceH = ELEVATIONS.storeyCorniceHeight;
      addBox(upperStoreysGroup, -slabOverhang, -slabOverhang, collarY, width + slabOverhang * 2, depth + slabOverhang * 2, slabThickness - corniceH, palette.limestone, { name: 'tower-open-floor-collar' });
      addBox(upperStoreysGroup, -slabOverhang - trimWidth, -slabOverhang - trimWidth, baseY - corniceH, width + (slabOverhang + trimWidth) * 2, depth + (slabOverhang + trimWidth) * 2, corniceH, palette.brass, { rough: 0.3, metal: 0.55, name: 'tower-open-floor-collar-cornice' });
    }
    const crownY = doc.building.floors.length * storeyHeight;
    addBox(upperStoreysGroup, 1.5, 1.2, crownY, width - 3, depth - 2.4, 0.9, palette.limestone);
    addBox(upperStoreysGroup, 4.5, 2.8, crownY + 0.9, width - 9, depth - 5.6, 1.1, palette.brass, { rough: 0.3, metal: 0.55 });
    addBox(upperStoreysGroup, cx - 0.35, cz - 0.35, crownY + 2.0, 0.7, 0.7, 2.8, palette.brass, { rough: 0.25, metal: 0.65 });

    // Open floor interior (`floorGroup`) — hidden in Tower mode to bound GPU draw calls.
    const floorGroup = new THREE.Group();
    floorGroup.position.set(0, baseY, 0);
    root.add(floorGroup);

    // Single exposed floor slab (top face at y = 0; scale 26.7 x 0.45 x 15.7).
    addBox(
      floorGroup,
      -slabOverhang,
      -slabOverhang,
      ELEVATIONS.slabBottom,
      width + slabOverhang * 2,
      depth + slabOverhang * 2,
      ELEVATIONS.slabHeight,
      palette.slab,
      { name: 'open-floor-slab' }
    );

    // Non-overlapping Art Deco brass perimeter border: four edge strips outside the slab footprint.
    const trimOpts = { rough: 0.3, metal: 0.55 };
    const outerMin = -slabOverhang - trimWidth;
    const outerW = width + (slabOverhang + trimWidth) * 2;
    const innerD = depth + slabOverhang * 2;
    addBox(floorGroup, outerMin, outerMin, ELEVATIONS.trimBottom, outerW, trimWidth, ELEVATIONS.trimHeight, palette.brass, { ...trimOpts, name: 'slab-trim-north' });
    addBox(floorGroup, outerMin, depth + slabOverhang, ELEVATIONS.trimBottom, outerW, trimWidth, ELEVATIONS.trimHeight, palette.brass, { ...trimOpts, name: 'slab-trim-south' });
    addBox(floorGroup, outerMin, -slabOverhang, ELEVATIONS.trimBottom, trimWidth, innerD, ELEVATIONS.trimHeight, palette.brass, { ...trimOpts, name: 'slab-trim-west' });
    addBox(floorGroup, width + slabOverhang, -slabOverhang, ELEVATIONS.trimBottom, trimWidth, innerD, ELEVATIONS.trimHeight, palette.brass, { ...trimOpts, name: 'slab-trim-east' });

    // Back perimeter walls (North & West) with exact non-overlapping brass caps.
    addBox(floorGroup, -wallThickness, -wallThickness, 0, width + wallThickness * 2, wallThickness, wallHeight, palette.wall, { name: 'wall-north' });
    addBox(floorGroup, -wallThickness, -wallThickness, wallHeight, width + wallThickness * 2, wallThickness, ELEVATIONS.wallCapHeight, palette.brass, { ...trimOpts, name: 'wall-north-cap' });
    addBox(floorGroup, -wallThickness, 0, 0, wallThickness, depth, wallHeight, palette.wall, { name: 'wall-west' });
    addBox(floorGroup, -wallThickness, 0, wallHeight, wallThickness, depth, ELEVATIONS.wallCapHeight, palette.brass, { ...trimOpts, name: 'wall-west-cap' });

    // Hallway & east lift/lounge wing (strictly disjoint footprints on y = 0..0.02).
    if (doc.floor.kind === 'offices') {
      addBox(floorGroup, 0, hallMinZ, ELEVATIONS.hallwayBottom, width, hallMaxZ - hallMinZ, ELEVATIONS.hallwayHeight, palette.hallway, { name: 'hallway-floor' });
      addBox(floorGroup, 0.5, hallMinZ + 0.42, ELEVATIONS.hallBorderBottom, 21.2, 1.16, ELEVATIONS.hallBorderHeight, palette.hallBorder, { name: 'hallway-border' });
      addBox(floorGroup, 0.8, hallMinZ + 0.94, ELEVATIONS.hallInlayBottom, 20.6, 0.12, ELEVATIONS.hallInlayHeight, palette.brass, { ...trimOpts, name: 'hallway-inlay' });
    }
    addBox(floorGroup, eastWingMinX, 0, ELEVATIONS.eastWingBottom, width - eastWingMinX, hallMinZ, ELEVATIONS.eastWingHeight, mixHex(palette.wall, palette.brass, 0.15), { name: 'east-lift-floor' });
    addBox(floorGroup, eastWingMinX, hallMaxZ, ELEVATIONS.eastWingBottom, width - eastWingMinX, depth - hallMaxZ, ELEVATIONS.eastWingHeight, mixHex(palette.wall, palette.hallBorder, 0.12), { name: 'east-lounge-floor' });
    for (const amenity of EAST_WING_AMENITIES) {
      placeModel(floorGroup, amenity.key, amenity.x, amenity.z, amenity.y, amenity.rot);
    }

    // Offices / lobby units
    for (const unit of doc.floor.units) {
      const arch = officeArchitecture(unit);
      const { origin, isLobby, tile, door, divider } = arch;
      const accent = departmentColor(unit.top_level_id);
      const floorTint = unit.archived
        ? palette.archivedFloor
        : mixHex(accent, palette.wall, 0.65);

      const floorMesh = addBox(
        floorGroup,
        tile.x,
        tile.z,
        ELEVATIONS.officeTileBottom,
        tile.w,
        tile.d,
        ELEVATIONS.officeTileHeight,
        floorTint,
        { userData: { kind: 'office', departmentId: unit.id }, name: `office-tile-${unit.id}` }
      );
      pickables.push(floorMesh);

      // Office selection highlight outline (strictly above floor tile)
      const selHighlight = addBox(
        floorGroup,
        tile.x + 0.02,
        tile.z + 0.02,
        ELEVATIONS.officeHighlightBottom,
        tile.w - 0.04,
        tile.d - 0.04,
        ELEVATIONS.officeHighlightHeight,
        palette.selectHighlight,
        { e: palette.selectHighlight, ei: 0.8, op: 0.25, name: `office-highlight-${unit.id}` }
      );
      selHighlight.visible = false;

      // Low partition wall along hallway with doorway gap + non-overlapping brass sill + divider.
      if (!isLobby) {
        addBox(floorGroup, origin.x, door.wallZ, 0, door.left - origin.x, lowWallThickness, lowWallHeight, palette.lowWall, { name: `office-wall-left-${unit.id}` });
        addBox(floorGroup, door.right, door.wallZ, 0, origin.x + origin.w - door.right, lowWallThickness, lowWallHeight, palette.lowWall, { name: `office-wall-right-${unit.id}` });
        addBox(floorGroup, door.left, door.wallZ, ELEVATIONS.doorSillBottom, door.right - door.left, lowWallThickness, ELEVATIONS.doorSillHeight, palette.brass, { ...trimOpts, name: `office-sill-${unit.id}` });
        addBox(floorGroup, divider.x, divider.z, 0, divider.w, divider.d, lowWallHeight + 0.4, palette.lowWall, { name: `office-divider-${unit.id}` });
      }

      // Deterministic decorations and resource props from shared layout helper.
      for (const prop of officePropPlacements(unit)) {
        placeModel(floorGroup, prop.key, prop.x, prop.z, prop.y, prop.rot, { scale: prop.scale });
      }

      // Lead standing at head position
      if (unit.lead) {
        const { x: lx, z: lz } = officeLeadCoords(unit);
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

      // Standing company people (never walk the hallway)
      const staffModels = ['staffA', 'staffB', 'staffC'];
      (unit.people || []).forEach((person, pIdx) => {
        const { x: px, z: pz } = officePersonCoords(unit, pIdx);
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
          dx - DESK_HIT_SIZE.width * 0.5,
          dz - DESK_HIT_SIZE.depth * 0.5,
          0.02,
          DESK_HIT_SIZE.width,
          DESK_HIT_SIZE.depth,
          DESK_HIT_SIZE.height,
          accent,
          { hitBox: true, userData: deskUserData }
        );
        pickables.push(hitBox);

        const deskHighlight = new THREE.Mesh(
          ringGeom,
          mat(palette.selectHighlight, { e: palette.selectHighlight, ei: 1.6, rough: 0.2 })
        );
        deskHighlight.scale.setScalar(1.9);
        deskHighlight.position.set(dx, ELEVATIONS.deskRingY, dz);
        deskHighlight.visible = false;
        floorGroup.add(deskHighlight);

        placeModel(floorGroup, 'desk', dx, dz, 0, 0, {
          tint: desk.readable ? undefined : '#8a92a0',
          userData: deskUserData,
        });
        placeModel(floorGroup, 'monitor', dx - 0.28, dz + 0.08, 0.75, Math.PI);
        placeModel(floorGroup, 'keyboard', dx + 0.18, dz - 0.08, 0.75, Math.PI);
        placeModel(floorGroup, 'chair', dx - 0.35, dz - 0.78, 0, 0.4);
        if (desk.slot % 2 === 0) {
          placeModel(floorGroup, 'mug', dx + 0.52, dz - 0.16, 0.75, 0.6, { scale: 1.3 });
        }

        const workDecor = createDeskWorkDecor(floorGroup, dx, dz);
        workDecor.apply(desk.work);

        const seatRefs = [];
        for (const seat of desk.seats || []) {
          const { x: sx, z: sz } = seatCoords({ x: dx, z: dz }, seat.slot);
          const seatUserData = {
            kind: 'seat',
            departmentId: unit.id,
            deskId: desk.id,
            agentId: seat.agent_id,
          };

          // Group robot, hit target, active orb, and selection ring together so picking and
          // highlighting stay locked to the visible robot while wandering.
          const actorGroup = new THREE.Group();
          actorGroup.position.set(sx, 0, sz);
          floorGroup.add(actorGroup);

          const seatHit = addBox(
            actorGroup,
            -0.25,
            -0.25,
            0.05,
            0.5,
            0.5,
            1.6,
            accent,
            { hitBox: true, userData: seatUserData }
          );
          pickables.push(seatHit);

          const robotHolder = placeModel(actorGroup, 'robot', 0, 0, 0, 0.25, {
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
          activeOrb.position.set(0, 2.05, 0);
          activeOrb.visible = seat.active === true;
          actorGroup.add(activeOrb);

          const selectRing = new THREE.Mesh(
            ringGeom,
            mat(palette.agentRing, { e: palette.agentRing, ei: 1.8, rough: 0.2 })
          );
          selectRing.position.set(0, ELEVATIONS.seatRingY, 0);
          selectRing.visible = false;
          actorGroup.add(selectRing);

          const seatEntry = {
            agentId: seat.agent_id,
            deskId: desk.id,
            departmentId: unit.id,
            homeX: sx,
            homeZ: sz,
            actorGroup,
            robotHolder,
            activeOrb,
            selectRing,
            active: seat.active === true,
            getWorldPos() {
              return new THREE.Vector3(actorGroup.position.x - cx, 0.85, actorGroup.position.z - cz);
            },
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
          doorX: door.x,
          doorZ: isLobby ? dz : door.z,
          workDecor,
          highlight: deskHighlight,
          seats: seatRefs,
        });
      }

      officesById.set(unit.id, {
        id: unit.id,
        origin,
        worldPos: new THREE.Vector3(origin.x + origin.w * 0.5 - cx, 0.04, origin.z + origin.d * 0.5 - cz),
        doorX: door.x,
        doorZ: door.z,
        highlight: selHighlight,
      });
    }

    // Dynamic actors layer for errands and outside workers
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
      const changed = upperStoreysGroup.visible !== next || floorGroup.visible === next;
      upperStoreysGroup.visible = next;
      floorGroup.visible = !next;
      if (changed) onRenderNeeded?.();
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

    const crownTopY = crownY + 4.8;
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
      baseY,
      crownTopY,
      placeModel: (key, x, z, y, rot, opts) => placeModel(actorsLayer, key, x, z, y, rot, { ...opts, mixers }),
      setActorPose,
      removeActor,
      setTowerMode,
      isUpperStoreysVisible: () => upperStoreysGroup.visible,
      isFloorInteriorVisible: () => floorGroup.visible,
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
