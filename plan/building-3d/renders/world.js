// Low-poly 3D concept renders of the Openbot building view — Chrysler Building Art Deco edition (five scenes, picked with ?scene=N).
import * as THREE from 'three';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import * as SkeletonUtils from 'three/addons/utils/SkeletonUtils.js';

const SC = +new URLSearchParams(location.search).get('scene') || 1;
const VW = 1600, VH = 1000;
const rect = SC === 5 ? { x: 318, y: 62, w: 934, h: 938 } : { x: 0, y: 0, w: VW, h: VH };
const canvas = document.getElementById('c'), ui = document.getElementById('ui'), wires = document.getElementById('wires');
for (const n of [canvas, ui, wires]) Object.assign(n.style, { left: rect.x + 'px', top: rect.y + 'px', width: rect.w + 'px', height: rect.h + 'px' });
wires.setAttribute('viewBox', `0 0 ${rect.w} ${rect.h}`);

function rng(seed) { let a = seed >>> 0; return () => { a = (a + 0x6d2b79f5) | 0; let t = Math.imul(a ^ (a >>> 15), 1 | a); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
let R = rng(SC * 7 + 1);
const C = h => new THREE.Color(h);
const mix = (a, b, t) => '#' + C(a).lerp(C(b), t).getHexString();
const light = c => mix(c, '#fffaf0', 0.45), pale = c => mix(c, '#fffaf0', 0.72), dark = c => mix(c, '#000000', 0.32), tint = c => mix(c, '#f4efe3', 0.50);

const scene = new THREE.Scene();
let cur = scene;
const BOX = new THREE.BoxGeometry(1, 1, 1), mats = new Map();
const TONED = new THREE.MeshStandardMaterial({ vertexColors: true, flatShading: true, roughness: 0.95 });
function mat(color, o = {}) {
  const key = [color, o.e || '', o.ei || 0, o.op ?? 1, o.rough ?? 0.9, o.metal ?? 0].join('|');
  let m = mats.get(key);
  if (!m) {
    m = new THREE.MeshStandardMaterial({
      color,
      flatShading: true,
      roughness: o.rough ?? 0.9,
      metalness: o.metal ?? 0,
      emissive: o.e || '#000000',
      emissiveIntensity: o.ei || 0,
      transparent: (o.op ?? 1) < 1,
      opacity: o.op ?? 1,
    });
    mats.set(key, m);
  }
  return m;
}
// Chrysler Building Art Deco material presets
const DECO = {
  limestone: '#e9e2d4',
  limestoneDark: '#cfc6b5',
  granite: '#252a38',
  spandrel: '#363f52',
  steel: { rough: 0.28, metal: 0.62, e: '#5874a6', ei: 0.08 },
  steelBright: { rough: 0.20, metal: 0.72, e: '#7e9ed0', ei: 0.13 },
  brass: { rough: 0.28, metal: 0.62, e: '#c89434', ei: 0.16 },
  bronze: { rough: 0.42, metal: 0.45 },
  sunburstGlow: { e: '#ffad33', ei: 1.12, rough: 0.18 },
  winLit: { e: '#ffa438', ei: 0.85, rough: 0.2 },
  winDark: { rough: 0.22, metal: 0.25 },
  sconce: { e: '#ffd080', ei: 1.8, rough: 0.2 },
};

// Plan coordinates: x across, yp deep (towards the viewer), zh up. Same convention as the flat sketches.
function bx(x, yp, zh, w, d, h, color, o = {}) {
  const m = new THREE.Mesh(BOX, mat(color, o));
  m.scale.set(w, h, d); m.position.set(x + w / 2, zh + h / 2, yp + d / 2);
  m.castShadow = o.shadow !== false; m.receiveShadow = true; cur.add(m); return m;
}
function cyl(x, yp, zh, rTop, rBot, h, seg, color, o = {}) {
  const m = new THREE.Mesh(new THREE.CylinderGeometry(rTop, rBot, h, seg), mat(color, o));
  m.position.set(x, zh + h / 2, yp); m.castShadow = true; m.receiveShadow = true; cur.add(m); return m;
}
function group(x, yp, zh, rot, fn) {
  const g = new THREE.Group(); g.position.set(x, zh, yp); g.rotation.y = rot || 0;
  const prev = cur; cur.add(g); cur = g; fn(); cur = prev; return g;
}
function jitter(g, amt) {
  const p = g.attributes.position, cache = new Map();
  for (let i = 0; i < p.count; i++) {
    const k = p.getX(i).toFixed(3) + ',' + p.getY(i).toFixed(3) + ',' + p.getZ(i).toFixed(3);
    let o = cache.get(k); if (!o) { o = [(R() - 0.5) * 2 * amt, (R() - 0.5) * 2 * amt, (R() - 0.5) * 2 * amt]; cache.set(k, o); }
    p.setXYZ(i, p.getX(i) + o[0], p.getY(i) + o[1], p.getZ(i) + o[2]);
  }
  return g;
}
// Gives every facet its own shade; `byY` blends two colours from the top of the shape to the bottom.
function tones(g, color, spread, byY) {
  if (g.index) g = g.toNonIndexed();
  const p = g.attributes.position, n = p.count, arr = new Float32Array(n * 3), a = C(color), b = byY ? C(byY) : null;
  g.computeBoundingBox(); const y0 = g.boundingBox.min.y, y1 = g.boundingBox.max.y;
  for (let i = 0; i < n; i += 3) {
    const cy = (p.getY(i) + p.getY(i + 1) + p.getY(i + 2)) / 3, t = (y1 - cy) / Math.max(1e-6, y1 - y0);
    const c = b ? a.clone().lerp(b, t) : a, f = 1 + (R() - 0.5) * 2 * spread;
    for (let j = 0; j < 3; j++) arr.set([c.r * f, c.g * f, c.b * f], (i + j) * 3);
  }
  g.setAttribute('color', new THREE.BufferAttribute(arr, 3)); return g;
}
function blob(x, yp, zh, r, color, o = {}) {
  const g = tones(jitter(new THREE.IcosahedronGeometry(1, o.detail ?? 1), o.jit ?? 0.13), color, o.spread ?? 0.1, o.byY);
  const m = new THREE.Mesh(g, TONED); m.scale.set(r * (o.sx || 1), r * (o.sy || 1), r * (o.sz || 1)); m.position.set(x, zh, yp);
  m.rotation.y = R() * 6; m.castShadow = true; m.receiveShadow = true; cur.add(m); return m;
}
// A floating island: chunky rock that tapers downward, with an optional grass cap whose top sits at `top`.
function island(cx, cz, rx, rz, depth, top, grass = true) {
  let g = new THREE.IcosahedronGeometry(1, 2); const p = g.attributes.position;
  for (let i = 0; i < p.count; i++) {
    const y = p.getY(i);
    if (y > 0) p.setY(i, y * 0.03); else { const t = -y, s = 1 - 0.3 * t; p.setXYZ(i, p.getX(i) * s, -Math.pow(t, 0.85), p.getZ(i) * s); }
  }
  g = jitter(g, 0.075); for (let i = 0; i < g.attributes.position.count; i++) if (g.attributes.position.getY(i) > 0) g.attributes.position.setY(i, 0);
  g = tones(g, '#8b7466', 0.13, '#463a45');
  const rock = new THREE.Mesh(g, TONED); rock.scale.set(rx, depth, rz); rock.position.set(cx, top - (grass ? 0.9 : 0.02), cz); rock.castShadow = true; rock.receiveShadow = true; cur.add(rock);
  if (!grass) return;
  const dirt = new THREE.Mesh(tones(jitter(new THREE.CylinderGeometry(1, 0.95, 1, 18, 1), 0.02), '#7a5a3e', 0.1), TONED);
  dirt.scale.set(rx * 1.0, 0.9, rz * 1.0); dirt.position.set(cx, top - 0.85, cz); dirt.receiveShadow = true; cur.add(dirt);
  const cap = new THREE.Mesh(tones(jitter(new THREE.CylinderGeometry(1, 0.98, 1, 18, 1), 0.025), '#84c04c', 0.07), TONED);
  cap.scale.set(rx * 1.03, 0.5, rz * 1.03); cap.position.set(cx, top - 0.25, cz); cap.receiveShadow = true; cur.add(cap);
}
// ---------- camera, light, sky
const camera = new THREE.PerspectiveCamera(28, rect.w / rect.h, 0.5, 6000);
function frame(t, dist, az, el, fov, shift = [0, 0]) {
  camera.fov = fov; camera.updateProjectionMatrix();
  const a = az * Math.PI / 180, e = el * Math.PI / 180, target = new THREE.Vector3(...t);
  camera.position.copy(target).addScaledVector(new THREE.Vector3(Math.sin(a) * Math.cos(e), Math.sin(e), Math.cos(a) * Math.cos(e)), dist);
  camera.lookAt(target); camera.updateMatrixWorld();
  const off = new THREE.Vector3().setFromMatrixColumn(camera.matrixWorld, 0).multiplyScalar(shift[0]).add(new THREE.Vector3().setFromMatrixColumn(camera.matrixWorld, 1).multiplyScalar(shift[1]));
  camera.position.add(off); camera.lookAt(target.add(off)); camera.updateMatrixWorld();
}
function lights(c, radius, dir = [0.72, 0.95, 0.42]) {
  scene.add(new THREE.HemisphereLight('#b0beff', '#ffb685', 1.3));
  const sun = new THREE.DirectionalLight('#ffd5a4', 3.15), d = new THREE.Vector3(...dir).normalize();
  sun.position.set(c[0] + d.x * radius * 2, c[1] + d.y * radius * 2, c[2] + d.z * radius * 2); sun.target.position.set(...c); scene.add(sun, sun.target);
  sun.castShadow = true; sun.shadow.mapSize.set(4096, 4096);
  Object.assign(sun.shadow.camera, { left: -radius, right: radius, top: radius, bottom: -radius, near: 0.1, far: radius * 5 });
  sun.shadow.bias = -0.0005; sun.shadow.normalBias = 0.03; sun.shadow.radius = 3;
  const fill = new THREE.DirectionalLight('#9398ff', 1.05); fill.position.set(c[0] - radius, c[1] + radius * 0.7, c[2] + radius * 1.1); fill.target.position.set(...c); scene.add(fill, fill.target);
}
function placeAt(nx, ny, dist) {
  const p = new THREE.Vector3(nx, ny, 0.5).unproject(camera), dir = p.sub(camera.position).normalize();
  return camera.position.clone().addScaledVector(dir, dist);
}
function backdrop(sd, rocks = []) {
  const c = document.createElement('canvas'); c.width = 8; c.height = 512; const g = c.getContext('2d'), gr = g.createLinearGradient(0, 0, 0, 512);
  [[0, '#10163a'], [0.3, '#252a63'], [0.56, '#4f4488'], [0.76, '#a8688f'], [0.9, '#e79a80'], [1, '#f9c890']].forEach(s => gr.addColorStop(s[0], s[1]));
  g.fillStyle = gr; g.fillRect(0, 0, 8, 512);
  const t = new THREE.CanvasTexture(c); t.colorSpace = THREE.SRGBColorSpace; scene.background = t;
  scene.fog = new THREE.FogExp2('#c08a96', 0.17 / sd);
  [[-0.98, -0.72, 4.2, 0.6], [-0.62, -0.9, 3.6, 0.42], [-0.22, -0.97, 4.4, 0.5], [0.28, -0.92, 3.8, 0.46], [0.74, -0.82, 4.2, 0.62], [1.02, -0.5, 4.7, 0.52], [-1.03, -0.32, 4.9, 0.5], [0.52, -1.0, 3.2, 0.3], [-0.42, -0.74, 5.0, 0.44]].forEach(m => {
    const pos = placeAt(m[0], m[1] - 0.12, sd * m[2] * 1.5);
    const mesh = new THREE.Mesh(tones(jitter(new THREE.ConeGeometry(1, 1, 7, 2), 0.09), '#6f6aa6', 0.12, '#3b3768'), TONED);
    mesh.scale.set(sd * m[3] * 0.8, sd * m[3] * 1.05, sd * m[3] * 0.8); mesh.position.copy(pos); mesh.rotation.y = R() * 6; scene.add(mesh);
  });
  rocks.forEach(r => {
    const pos = placeAt(r[0], r[1], sd * r[2]), s = sd * r[3];
    const prev = cur; cur = scene;
    blob(pos.x, pos.z, pos.y, s, '#7d6a62', { sy: 1.35, detail: 0, jit: 0.22, byY: '#463a45' });
    const cap = new THREE.Mesh(tones(new THREE.CylinderGeometry(0.8, 0.95, 0.3, 7), '#84c04c', 0.08), TONED); cap.scale.set(s, s, s); cap.position.set(pos.x, pos.y + s * 0.95, pos.z); scene.add(cap);
    if (r[4]) tree(pos.x, pos.z, pos.y + s * 1.05, s * 0.5);
    cur = prev;
  });
}
function draw() {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, preserveDrawingBuffer: true });
  renderer.setPixelRatio(2); renderer.setSize(rect.w, rect.h, false);
  renderer.shadowMap.enabled = true; renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  renderer.toneMapping = THREE.ACESFilmicToneMapping; renderer.toneMappingExposure = 1.16;
  const rt = new THREE.WebGLRenderTarget(rect.w * 2, rect.h * 2, { type: THREE.HalfFloatType, samples: 4 });
  const composer = new EffectComposer(renderer, rt);
  composer.addPass(new RenderPass(scene, camera));
  composer.addPass(new UnrealBloomPass(new THREE.Vector2(rect.w * 2, rect.h * 2), 0.42, 0.7, 1.15));
  composer.addPass(new OutputPass());
  composer.render();
}

// ---------- overlay: glass panels and glowing wires, positioned from 3D anchors
function toScreen(x, yp, zh) { const v = new THREE.Vector3(x, zh, yp).project(camera); return [(v.x * 0.5 + 0.5) * rect.w, (-v.y * 0.5 + 0.5) * rect.h]; }
function el(cls, html, x, y) { const d = document.createElement('div'); d.className = cls; d.innerHTML = html; if (x != null) { d.style.left = x + 'px'; d.style.top = y + 'px'; } ui.appendChild(d); return d; }
const dot = c => `<i class="dot" style="background:${c};box-shadow:0 0 10px ${c}"></i>`;
function pill(x, yp, zh, text, c) { const [sx, sy] = toScreen(x, yp, zh); return el('glass pill', dot(c) + text, sx, sy); }
function wire(from, to, vertical) {
  const [x1, y1] = from, [x2, y2] = to, mid = x1 + (x2 - x1) * 0.45;
  const path = vertical ? `M${x1},${y1} V${y1 + (y2 - y1) * 0.45} H${x2} V${y2}` : `M${x1},${y1} H${mid} V${y2} H${x2}`;
  wires.insertAdjacentHTML('beforeend', `<path d="${path}"/><circle class="halo" cx="${x2}" cy="${y2}" r="9"/><circle cx="${x2}" cy="${y2}" r="4.5"/>`);
}
function callout(anchor, at, html, cls = '', vertical = false) {
  const d = el('glass ' + cls, html, at[0], at[1]), a = toScreen(...anchor), w = d.offsetWidth, h = d.offsetHeight;
  if (vertical) wire([at[0], a[1] > at[1] ? at[1] + h / 2 : at[1] - h / 2], a, true);
  else wire([a[0] > at[0] ? at[0] + w / 2 : at[0] - w / 2, at[1]], a); return d;
}

// ---------- models: free low-poly GLB files from polyfork.dev, cached in ./models (see README)
const MODELS = {
  desk: 'office-desk-021eb3', chair: 'task-chair-ccd944', monitor: 'desk-monitor-32cfce', keyboard: 'desk-keyboard-6cd4d9', paper: 'paper-stack-713359', mug: 'office-mug-8afee0',
  rack: 'small-server-rack-8ae0a4', bookcase: 'alcove-bookcase-83894d', whiteboard: 'whiteboard-ea98f7', easel: 'flipchart-easel-6d1844', plant: 'floor-houseplant-8fad17', shrub: 'potted-shrub-43bd21',
  art: 'framed-wall-art-d2c8a2', sofa: 'sofa-9c0e7e', coffeetable: 'coffee-table-acc698', boardroom: 'boardroom-table-d5d666', mchair: 'meeting-chair-731ce0', lift: 'lift-landing-door-0e2c02',
  teapoint: 'tea-point-counter-module-1ad43e', printer: 'multifunction-printer-3aa70b', bin: 'wastepaper-bin-8f76b5', rug: 'area-rug-5c56e2', cabinet: 'filing-cabinet-f8a251', box: 'cardboard-delivery-box-59cc68',
  lamp: 'arc-floor-lamp-fa0b5f', planter: 'acoustic-planter-divider-3e9130', totem: 'office-directory-totem-619d45', robot: 'service-robot-93f82e',
  staffA: 'standing-worker-on-a-8a0f9a', staffB: 'seated-office-worker-854671', staffC: 'visitor-with-badge-1005a3', courier: 'delivery-courier-327e30', builder: 'construction-worker-c1ad8c',
  ground: 'groundworker-083f5c', cleaner: 'clean-room-technician-da290a', cart: 'housekeeping-cart-4df085', mop: 'mop-bucket-trolley-ed94e7', ladder: 'rolling-warehouse-step-ladder-9ed8b2', cage: 'roll-cage-trolley-0ccae7',
  cranetop: 'tower-crane-top-d8d9c9', cranemast: 'tower-crane-mast-1784a3', oak: 'oak-tree-50ee7c', apple: 'apple-tree-ef0ba0', rock: 'medium-rock-e08405', boulder: 'large-boulder-a29b99', cloud: 'towering-cloud-2e00f1',
};
const LIB = {}, tints = new Map();
async function preload() {
  const loader = new GLTFLoader();
  await Promise.all(Object.entries(MODELS).map(async ([k, id]) => { LIB[k] = await loader.loadAsync(`./models/${id}.glb`); }));
}
function tinted(m, c) { const k = m.uuid + c; if (!tints.has(k)) { const t = m.clone(); t.color = C(c); tints.set(k, t); } return tints.get(k); }
// Places a model with its base centre at (x, yp) and height zh. `pose` plays one frame of a named clip.
function put(name, x, yp, zh = 0, rot = 0, o = {}) {
  const src = LIB[name], obj = src.animations.length ? SkeletonUtils.clone(src.scene) : src.scene.clone(true);
  obj.traverse(n => { if (n.isMesh) { n.castShadow = true; n.receiveShadow = true; n.frustumCulled = false; if (o.tint) n.material = tinted(n.material, o.tint); } });
  if (o.pose) { const clip = src.animations.find(a => a.name === o.pose); if (clip) { const mixer = new THREE.AnimationMixer(obj); mixer.clipAction(clip).play(); mixer.setTime(o.t ?? 0.4); } }
  const g = new THREE.Group(); g.add(obj); g.position.set(x, zh, yp); g.rotation.y = rot; if (o.s) g.scale.setScalar(o.s); cur.add(g); return g;
}
function tree(x, yp, zh, s = 1) { put(R() < 0.5 ? 'oak' : 'apple', x, yp, zh, R() * 6, { s: s * 0.42 }); }
function stone(x, yp, zh, r) { put(R() < 0.5 ? 'rock' : 'boulder', x, yp, zh - 0.1, R() * 6, { s: r * 1.4 }); }

// ---------- characters
const STATUS = { work: '#4f8dff', review: '#ffb020', done: '#34d399' };
function orb(x, yp, zh, r, color, ei = 2.4) { const m = new THREE.Mesh(new THREE.IcosahedronGeometry(r, 1), mat(color, { e: color, ei })); m.position.set(x, zh, yp); cur.add(m); }
// An agent: the same robot everywhere, tinted with its department's colour.
function bot(x, yp, zh, color, o = {}) {
  const rot = o.rot ?? 0.4, walk = o.walk || o.mail;
  put('robot', x, yp, zh, rot, { pose: walk ? 'Walk' : 'Idle', t: R() * 1.2, tint: mix(color, '#ffffff', 0.45) });
  if (o.status) orb(x, yp, zh + 2.12, 0.18, STATUS[o.status], 2.3);
  if (o.mail) put('box', x + Math.sin(rot) * 0.42, yp + Math.cos(rot) * 0.42, zh + 0.95, rot, { s: 0.62 });
}
// A company person: stands in an office, never walks the hallway.
function person(x, yp, zh, k = 0, rot = 0.4) { put(['staffA', 'staffB', 'staffC'][k % 3], x, yp, zh, rot, { pose: 'Idle', t: R() * 2 }); }
// Outside workers: they keep to the hallways and are not part of the company.
function worker(x, yp, kind, rot = Math.PI / 2) {
  const fx = Math.sin(rot), fz = Math.cos(rot);
  if (kind === 'courier') { put('courier', x, yp, 0, rot, { pose: 'Walk', t: 0.5 }); put('cage', x + fx * 0.95, yp + fz * 0.95, 0, rot); put('box', x + fx * 0.95, yp + fz * 0.95, 0.2, rot + 0.3, { s: 0.9 }); }
  if (kind === 'cleaner') { put('cleaner', x, yp, 0, rot, { pose: 'Idle', t: 0.6 }); put('cart', x + fx * 1.15, yp + fz * 1.15, 0, rot); put('mop', x - fz * 0.75, yp + fx * 0.75, 0, rot); }
  if (kind === 'ladder') { put('builder', x, yp, 0, rot, { pose: 'Idle', t: 0.2 }); put('ladder', x + fx * 0.95, yp + fz * 0.95, 0, rot + Math.PI, { s: 0.8 }); }
  if (kind === 'toolbox') put('ground', x, yp, 0, rot, { pose: 'Walk', t: 0.9 });
}

// ---------- Art Deco furniture & interior details
function desk(x, y, o = {}) {
  const cx = x + 0.75, cz = y + 0.375;
  put('desk', cx, cz, 0, 0, o.monitor === false ? { tint: '#aab2bd' } : {});
  if (o.monitor !== false) {
    put('monitor', cx - 0.32, cz + 0.12, 0.75, Math.PI); put('keyboard', cx + 0.22, cz - 0.08, 0.75, Math.PI); put('chair', cx - 0.42, y - 0.5, 0, 0.5);
    if (R() < 0.5) put('mug', cx + 0.58, cz - 0.2, 0.75, R() * 6, { s: 1.5 });
  }
  for (let i = 0; i < (o.papers || 0); i++) put('paper', cx + 0.42, cz + 0.16, 0.75 + i * 0.07, (i % 2) * 0.25);
  if (o.who === 'person') person(cx + 0.32, y - 0.5, 0, o.k || 0, 0.35);
  else if (o.who === 'bot') bot(cx + 0.32, y - 0.5, 0, o.color, { status: o.status, rot: 0.35 });
}
function plant(x, y, big) { big ? put('plant', x, y, 0, R() * 6) : put('shrub', x, y, 0, R() * 6, { s: 0.6 }); }
function artZ(x, z, w, h) { put('art', x + w / 2, 0.05, z - 1.25, 0, { s: 1.35 }); }
function artX(y, z, w, h) { put('art', 0.05, y + w / 2, z - 1.25, Math.PI / 2, { s: 1.35 }); }
const GLASS = { e: '#96ccff', ei: 0.52, rough: 0.14 };
// Art Deco bronze-and-brass multi-pane tall windows with stepped transom
function winZ(x, z, w, h) {
  bx(x, 0, z, w, 0.06, h, '#2c3242', DECO.bronze);
  bx(x - 0.04, 0, z + h, w + 0.08, 0.09, 0.08, '#d4af62', DECO.brass);
  bx(x + w * 0.16, 0, z + h + 0.08, w * 0.68, 0.07, 0.06, '#d4af62', DECO.brass);
  const panes = 3, pw = (w - 0.16) / panes;
  for (let k = 0; k < panes; k++) {
    bx(x + 0.08 + k * pw + 0.02, 0.03, z + 0.07, pw - 0.04, 0.04, h - 0.28, '#a8d6f7', GLASS);
    bx(x + 0.08 + k * pw + 0.02, 0.03, z + h - 0.17, pw - 0.04, 0.04, 0.11, '#ffe4a8', { e: '#ffb850', ei: 0.55, rough: 0.15 });
  }
  bx(x + 0.06, 0.04, z + h - 0.21, w - 0.12, 0.04, 0.04, '#d4af62', DECO.brass);
}
function winX(y, z, w, h) {
  bx(0, y, z, 0.06, w, h, '#2c3242', DECO.bronze);
  bx(0, y - 0.04, z + h, 0.09, w + 0.08, 0.08, '#d4af62', DECO.brass);
  bx(0, y + w * 0.16, z + h + 0.08, 0.07, w * 0.68, 0.06, '#d4af62', DECO.brass);
  const panes = 3, pw = (w - 0.16) / panes;
  for (let k = 0; k < panes; k++) {
    bx(0.03, y + 0.08 + k * pw + 0.02, z + 0.07, 0.04, pw - 0.04, h - 0.28, '#a8d6f7', GLASS);
    bx(0.03, y + 0.08 + k * pw + 0.02, z + h - 0.17, 0.04, pw - 0.04, 0.11, '#ffe4a8', { e: '#ffb850', ei: 0.55, rough: 0.15 });
  }
  bx(0.04, y + 0.06, z + h - 0.21, 0.04, w - 0.12, 0.04, '#d4af62', DECO.brass);
}
// Art Deco stepped brass wall sconce
function sconceZ(x, z) {
  bx(x - 0.07, 0.01, z, 0.14, 0.06, 0.34, '#d4af62', DECO.brass);
  bx(x - 0.04, 0.05, z + 0.06, 0.08, 0.05, 0.22, '#fff1c8', DECO.sconce);
}
function sconceX(y, z) {
  bx(0.01, y - 0.07, z, 0.06, 0.14, 0.34, '#d4af62', DECO.brass);
  bx(0.05, y - 0.04, z + 0.06, 0.05, 0.08, 0.22, '#fff1c8', DECO.sconce);
}
function bookshelfX(y, len) { put('bookcase', 0.2, y + 0.5, 0, Math.PI / 2); if (len > 1.4) put('cabinet', 0.32, y + 1.35, 0, Math.PI / 2); }
function rackX(y) { put('rack', 0.4, y + 0.3, 0, Math.PI / 2, { s: 1.25 }); }
function whiteboardZ(x, y, z, w, h) { put('whiteboard', x + w / 2, y + 0.08, 0, 0, { s: 1.2 }); }
function sofa(x, y, w, c) { put('sofa', x + w / 2, y + 0.5, 0, 0, { tint: mix(c, '#ffffff', 0.35) }); }
function cooler(x, y) { put('teapoint', x + 0.8, y + 0.42, 0, 0); }
function table(x, y, w, d) { put('boardroom', x + w / 2, y + d / 2, 0, 0, { s: w / 2.4 }); }
// Chrysler Building's signature inlaid mahogany & gleaming brass sunburst elevator bank
function elevator(x, y) {
  bx(x - 0.2, y + 0.01, 0, 3.8, 0.12, TALL - 0.08, '#5a2425', { rough: 0.45 });
  bx(x - 0.24, y + 0.02, TALL - 0.14, 3.88, 0.16, 0.12, '#d8b464', DECO.brass);
  for (const dx of [x + 0.85, x + 2.55]) {
    put('lift', dx, y + 0.78, 0, 0);
    // Brass pilasters & stepped Art Deco sunburst fan over each lift door
    bx(dx - 0.72, y + 0.08, 0, 0.10, 0.10, TALL - 0.15, '#d8b464', DECO.brass);
    bx(dx + 0.62, y + 0.08, 0, 0.10, 0.10, TALL - 0.15, '#d8b464', DECO.brass);
    for (let s = 0; s < 3; s++) {
      bx(dx - (0.62 - s * 0.18), y + 0.10, 1.98 + s * 0.09, (0.62 - s * 0.18) * 2, 0.08, 0.07, s === 1 ? '#ffe4a2' : '#d8b464', s === 1 ? DECO.sconce : DECO.brass);
    }
  }
  sconceZ(x - 0.05, 1.45); sconceZ(x + 1.7, 1.45); sconceZ(x + 3.45, 1.45);
}
function dashes(pts, color) {
  for (let i = 0; i < pts.length - 1; i++) {
    const [x0, y0] = pts[i], [x1, y1] = pts[i + 1], len = Math.hypot(x1 - x0, y1 - y0), n = Math.floor(len / 0.45), alongX = Math.abs(x1 - x0) > Math.abs(y1 - y0);
    for (let k = 0; k <= n; k++) { const t = n ? k / n : 0, x = x0 + (x1 - x0) * t, y = y0 + (y1 - y0) * t; bx(x - (alongX ? 0.13 : 0.04), y - (alongX ? 0.04 : 0.13), 0.035, alongX ? 0.26 : 0.08, alongX ? 0.08 : 0.26, 0.02, color, { e: color, ei: 2.2, shadow: false }); }
  }
}

// ---------- one floor: eight offices on an Art Deco hallway, mahogany/brass lift lounge, meeting room
const OFFICES = [
  { name: 'Inbound leads', c: '#3b82f6' }, { name: 'Outbound', c: '#10b981' }, { name: 'Renewals', c: '#f59e0b' }, { name: 'Partnerships', c: '#ec4899' },
  { name: 'Enterprise', c: '#6366f1' }, { name: 'Sales ops', c: '#14b8a6' }, { name: 'Launch Q1 · goal', c: '#f97316', goal: true }, { name: 'EMEA · archived', c: '#94a3b8', dark: true },
];
const FW = 26, FD = 15, OW = 5.5, H0 = 6.5, H1 = 8.5, TALL = 2.3, LOW = 0.75, T = 0.15, WALL = '#efe9dc', LOWC = '#e1d9ca';
function lowX(x0, x1, yp, gaps = []) {
  let x = x0;
  for (const g of [...gaps].sort((a, b) => a[0] - b[0])) {
    if (g[0] > x) {
      bx(x, yp, 0, g[0] - x, T, LOW, LOWC);
      bx(x, yp - 0.01, LOW, g[0] - x, T + 0.02, 0.06, '#363b47', DECO.bronze);
      bx(x, yp, LOW + 0.06, g[0] - x, T, 0.03, '#d4af62', DECO.brass);
    }
    // Brass Art Deco doorway threshold strip
    bx(g[0], yp, 0.02, g[1] - g[0], T, 0.015, '#d4af62', DECO.brass);
    x = Math.max(x, g[1]);
  }
  if (x < x1) {
    bx(x, yp, 0, x1 - x, T, LOW, LOWC);
    bx(x, yp - 0.01, LOW, x1 - x, T + 0.02, 0.06, '#363b47', DECO.bronze);
    bx(x, yp, LOW + 0.06, x1 - x, T, 0.03, '#d4af62', DECO.brass);
  }
}
function decoWallCapZ(x, y, len) {
  bx(x, y - 0.02, TALL, len, T + 0.04, 0.07, '#343946', DECO.bronze);
  bx(x, y, TALL + 0.07, len, T, 0.04, '#d8b464', DECO.brass);
}
function decoWallCapX(x, y, len) {
  bx(x - 0.02, y, TALL, T + 0.04, len, 0.07, '#343946', DECO.bronze);
  bx(x, y, TALL + 0.07, T, len, 0.04, '#d8b464', DECO.brass);
}
function buildFloor() {
  R = rng(11);
  // Warm limestone & granite floor slab with brass perimeter reveal
  bx(-0.35, -0.35, -0.5, FW + 0.7, FD + 0.7, 0.5, '#3b4254');
  bx(-0.38, -0.38, -0.1, FW + 0.76, FD + 0.76, 0.1, '#d8b464', DECO.brass);
  OFFICES.forEach((of, i) => { const far = i < 4, x0 = (i % 4) * OW; bx(x0, far ? 0 : H1, 0, OW, far ? H0 : FD - H1, 0.02, of.dark ? '#aba8a2' : tint(of.c)); });
  bx(22, 0, 0, FW - 22, H0, 0.02, '#e8dcc6'); bx(22, H1, 0, FW - 22, FD - H1, 0.02, '#d9dfec'); bx(0, H0, 0, FW, H1 - H0, 0.02, '#d5cec2');
  // Chrysler terrazzo hallway with dark slate border and brass geometric Art Deco inlay
  bx(0.5, H0 + 0.42, 0.02, 21.2, 1.16, 0.010, '#505768');
  bx(0.7, H0 + 0.52, 0.024, 20.8, 0.96, 0.010, '#c8c0b2');
  bx(0.9, H0 + 0.94, 0.028, 20.4, 0.12, 0.010, '#d4af62', DECO.brass);
  for (let k = 0; k < 10; k++) {
    bx(1.4 + k * 2.1, H0 + 0.68, 0.030, 0.42, 0.64, 0.008, '#d4af62', DECO.brass);
    bx(1.5 + k * 2.1, H0 + 0.78, 0.032, 0.22, 0.44, 0.008, '#4a5264');
  }
  bx(-T, -T, 0, FW + T, T, TALL, WALL); bx(-T, 0, 0, T, FD, TALL, WALL);
  decoWallCapZ(-T, -T, FW + T); decoWallCapX(-T, 0, FD);
  // Stepped Art Deco pilasters along the tall walls
  for (let k = 0; k <= 4; k++) bx(k * OW - 0.14, -0.02, 0, 0.28, 0.12, TALL, '#e3dac8');
  for (const py of [0, H0, H1, FD - 0.2]) bx(-0.02, py, 0, 0.12, 0.26, TALL, '#e3dac8');
  const doors = [0, 1, 2, 3].map(i => [i * OW + 2.1, i * OW + 3.4]);
  lowX(0, 22, H0 - T, doors); lowX(0, FW, H1, [...doors, [22.5, 23.7]]);
  for (let k = 1; k <= 4; k++) {
    bx(k * OW - T / 2, 0, 0, T, H0 - T, LOW, LOWC);
    bx(k * OW - T / 2 - 0.01, 0, LOW, T + 0.02, H0 - T, 0.06, '#363b47', DECO.bronze);
    bx(k * OW - T / 2, 0, LOW + 0.06, T, H0 - T, 0.03, '#d4af62', DECO.brass);
    bx(k * OW - T / 2, H1 + T, 0, T, FD - H1 - T, LOW, LOWC);
    bx(k * OW - T / 2 - 0.01, H1 + T, LOW, T + 0.02, FD - H1 - T, 0.06, '#363b47', DECO.bronze);
    bx(k * OW - T / 2, H1 + T, LOW + 0.06, T, FD - H1 - T, 0.03, '#d4af62', DECO.brass);
  }
  bx(0, FD, 0, FW + T, T, 0.22, '#dcd4c4'); bx(0, FD, 0.22, FW + T, T, 0.04, '#d4af62', DECO.brass);
  bx(FW, 0, 0, T, FD, 0.22, '#dcd4c4'); bx(FW, 0, 0.22, T, FD, 0.04, '#d4af62', DECO.brass);
  winX(1.5, 0.90, 2.0, 1.15); artX(6.85, 1.0, 1.3, 0.9); winX(10.2, 0.90, 2.2, 1.15); artX(13.2, 1.05, 1.1, 0.8);
  sconceX(5.4, 1.45); sconceX(9.3, 1.45);
  OFFICES.forEach((of, i) => {
    const far = i < 4, x0 = (i % 4) * OW, yA = far ? 1.2 : 9.95, yB = far ? 3.3 : 12.05;
    if (far) { winZ(x0 + 0.5, 0.90, 1.7, 1.15); artZ(x0 + 2.9, 1.05, 1.1, 0.8); sconceZ(x0 + 4.55, 1.45); }
    const slots = [[x0 + 0.45, yA], [x0 + 2.35, yA], [x0 + 0.45, yB], [x0 + 2.35, yB]];
    if (of.goal) {
      table(x0 + 0.9, yA + 0.5, 2.3, 1.1);
      [[1.4, 0.2, 'bot'], [2.6, 0.2, 'person'], [0.5, 1.05, 'bot'], [3.6, 1.05, 'bot'], [2.05, 2.0, 'bot']].forEach((q, k) => q[2] === 'bot' ? bot(x0 + q[0], yA + q[1], 0, of.c, { status: k === 0 ? 'work' : null }) : person(x0 + q[0], yA + q[1], 0, k));
      put('easel', x0 + 1.3, yB + 1.7, 0, 0.3); put('easel', x0 + 2.9, yB + 1.8, 0, -0.3);
      return;
    }
    const n = of.dark ? 3 : 3 + (R() < 0.6 ? 1 : 0);
    slots.slice(0, n).forEach((q, k) => {
      if (of.dark) { desk(q[0], q[1], { monitor: false }); put('box', q[0] + 0.5 + k * 0.2, q[1] + 1.3, 0, k * 0.7); if (k === 1) put('box', q[0] + 0.75, q[1] + 1.3, 0.43, 0.4, { s: 0.8 }); return; }
      const r = R(), who = R() < 0.22 ? 'person' : 'bot', away = k === 2 && R() < 0.5, status = r < 0.5 ? 'work' : r < 0.68 ? 'review' : r < 0.8 ? 'done' : null;
      desk(q[0], q[1], { who: away ? null : who, color: of.c, k: Math.floor(R() * 5), status: away || who === 'person' ? null : status, papers: status === 'review' ? 4 : R() < 0.3 ? 1 : 0 });
    });
    if (!of.dark) plant(x0 + 0.5, far ? 4.75 : 14.2, R() < 0.5);
    if (!far && !of.dark && i % 2 === 0) sofa(x0 + 1.5, 13.55, 1.8, light(of.c));
  });
  elevator(22.6, 0); put('totem', 22.5, 1.5, 0, 0); put('rug', 24.0, 4.3, 0, 0, { s: 1.5 }); sofa(23.0, 3.3, 2.0, '#8fa3bf'); put('coffeetable', 24.0, 4.75, 0, 0); plant(25.5, 2.2, true); put('lamp', 22.6, 3.6, 0, 0.6);
  table(22.95, 10.8, 2.2, 1.2);
  for (const cx of [23.3, 24.05, 24.8]) { put('mchair', cx, 10.45, 0, 0); put('mchair', cx, 12.35, 0, Math.PI); }
  [[23.3, 9.85, 'person', 2, 0.2], [24.8, 9.85, 'bot', 0, -0.2], [22.45, 11.4, 'bot', 4, 1.4], [25.6, 11.4, 'person', 3, -1.4], [24.05, 13.0, 'bot', 5, 3.0]].forEach(q => q[2] === 'bot' ? bot(q[0], q[1], 0, OFFICES[q[3]].c, { rot: q[4] }) : person(q[0], q[1], 0, q[3], q[4]));
  plant(25.5, 14.3, true);
  for (let k = 0; k < 4; k++) plant(k * OW + 1.2, H0 + 0.35, k % 2 === 0);
  put('planter', 10.2, H0 + 0.3, 0, 0); put('printer', 20.9, H0 + 0.5, 0, 0); put('bin', 21.6, H0 + 0.3, 0, 0); put('bin', 4.6, H1 - 0.3, 0, 0);
  // Hallway life: agents on errands, and outside workers who never leave the hallway.
  bot(3.6, 7.8, 0, OFFICES[0].c, { rot: Math.PI / 2, walk: true }); bot(12.7, 7.85, 0, OFFICES[2].c, { mail: true, rot: Math.PI / 2 }); bot(17.6, 7.15, 0, OFFICES[5].c, { rot: -Math.PI / 2, walk: true }); bot(23.4, 7.5, 0, OFFICES[1].c, { mail: true, rot: Math.PI / 2 });
  worker(1.55, 7.5, 'ladder', -Math.PI / 2); worker(8.2, 7.2, 'toolbox', Math.PI / 2); worker(14.6, 7.15, 'cleaner', Math.PI / 2); worker(19.9, 7.85, 'courier', -Math.PI / 2);
}
function floorPills(y0 = 0) {
  OFFICES.forEach((of, i) => { const far = i < 4, x0 = (i % 4) * OW; far ? pill(x0 + OW / 2, -T, y0 + TALL + 0.5, of.name, of.c) : pill(x0 + OW / 2, FD + 0.9, y0 + 0.1, of.name, of.c); });
  pill(24, -T, y0 + TALL + 0.5, 'Lounge · lifts', '#cbd5e1'); pill(24, FD + 0.9, y0 + 0.1, 'Room · Product launch', '#cbd5e1');
}

// ---------- Chrysler Building Art Deco exterior architecture
const BLOCKS = [
  { name: 'Lobby', from: 0, to: 0, c: '#94a3b8' }, { name: 'Sales', from: 1, to: 7, c: '#3b82f6' }, { name: 'Support', from: 8, to: 13, c: '#10b981' },
  { name: 'Engineering', from: 14, to: 25, c: '#6366f1' }, { name: 'Research', from: 26, to: 30, c: '#14b8a6' }, { name: 'Finance', from: 31, to: 32, c: '#f59e0b' },
];
const blockOf = f => BLOCKS.find(b => f >= b.from && f <= b.to);

// Builds a single Art Deco Chrysler storey centered at (cx, cz) with width w, depth d, base height z, floor height fh.
function chryslerStorey(cx, cz, z, w, d, fh, f, band, cols, rows, o = {}) {
  const x0 = cx - w / 2, y0 = cz - d / 2, lobby = f === 0;
  const bodyColor = lobby ? DECO.granite : DECO.limestone;
  const bodyOpt = lobby ? { rough: 0.35, metal: 0.2 } : { rough: 0.85 };
  // Main core + dark Art Deco horizontal spandrel + crisp glowing department band rib
  bx(x0, y0, z, w, d, fh * 0.74, bodyColor, bodyOpt);
  bx(x0 - 0.05, y0 - 0.05, z + fh * 0.74, w + 0.10, d + 0.10, fh * 0.08, DECO.spandrel, { rough: 0.75 });
  bx(x0 - 0.13, y0 - 0.13, z + fh * 0.82, w + 0.26, d + 0.26, fh * 0.18, band, { e: band, ei: 1.25, rough: 0.38 });

  // Vertical Art Deco corner piers & intermediate fluted pilasters (gives the soaring Chrysler verticality)
  const pierW = Math.max(0.24, Math.min(0.45, w * 0.055));
  const pierCol = lobby ? '#d4af62' : '#f2ece0', pierOpt = lobby ? DECO.brass : { rough: 0.78 };
  for (const px of [x0 - 0.04, x0 + w - pierW + 0.04]) {
    for (const py of [y0 - 0.04, y0 + d - pierW + 0.04]) {
      bx(px, py, z, pierW, pierW, fh * 0.96, pierCol, pierOpt);
    }
  }
  const lit = 0.26 + (f % 5) * 0.07;
  const ww = (w - pierW * 2.2) / cols, dw = (d - pierW * 2.2) / rows;
  // Front (+Z) windows & vertical piers
  for (let k = 0; k < cols; k++) {
    const wx = x0 + pierW * 1.1 + k * ww;
    const on = lobby || R() < lit;
    // Recessed dark spandrel backing + lit/dark glass pane
    bx(wx + ww * 0.10, y0 + d - 0.02, z + fh * 0.12, ww * 0.80, 0.06, fh * 0.62, '#222836', { rough: 0.5 });
    bx(wx + ww * 0.16, y0 + d + 0.01, z + fh * 0.15, ww * 0.68, 0.05, fh * 0.55, on ? '#f0c068' : '#637fa8', on ? DECO.winLit : DECO.winDark);
    if (k > 0) bx(wx - 0.05, y0 + d - 0.02, z, 0.10, 0.10, fh * 0.82, pierCol, pierOpt);
  }
  // Right (+X) windows & vertical piers
  for (let k = 0; k < rows; k++) {
    const wy = y0 + pierW * 1.1 + k * dw;
    const on = lobby || R() < lit;
    bx(x0 + w - 0.02, wy + dw * 0.10, z + fh * 0.12, 0.06, dw * 0.80, fh * 0.62, '#222836', { rough: 0.5 });
    bx(x0 + w + 0.01, wy + dw * 0.16, z + fh * 0.15, 0.05, dw * 0.68, fh * 0.55, on ? '#f0c068' : '#637fa8', on ? DECO.winLit : DECO.winDark);
    if (k > 0) bx(x0 + w - 0.02, wy - 0.05, z, 0.10, 0.10, fh * 0.82, pierCol, pierOpt);
  }
  // Also light subtle windows on -X / -Z sides so angled reflections stay rich
  if (o.allSides) {
    for (let k = 0; k < cols; k++) {
      const wx = x0 + pierW * 1.1 + k * ww, on = lobby || R() < lit;
      bx(wx + ww * 0.16, y0 - 0.05, z + fh * 0.15, ww * 0.68, 0.05, fh * 0.55, on ? '#f0c068' : '#637fa8', on ? DECO.winLit : DECO.winDark);
    }
    for (let k = 0; k < rows; k++) {
      const wy = y0 + pierW * 1.1 + k * dw, on = lobby || R() < lit;
      bx(x0 - 0.05, wy + dw * 0.16, z + fh * 0.15, 0.05, dw * 0.68, fh * 0.55, on ? '#f0c068' : '#637fa8', on ? DECO.winLit : DECO.winDark);
    }
  }
}

// Art Deco grand stepped brass-and-granite entrance portal (centered on +Z front face)
function decoPortal(cx, zFront, zBase, pw, ph) {
  // Stepped dark granite surround
  bx(cx - pw * 0.74, zFront - 0.04, zBase, pw * 1.48, 0.26, ph * 1.18, '#1d2230', { rough: 0.3, metal: 0.25 });
  // Stepped gleaming brass Art Deco arch frame
  for (let s = 0; s < 3; s++) {
    const sw = pw * (1.30 - s * 0.16), sh = ph * (1.06 + s * 0.09);
    bx(cx - sw / 2, zFront + 0.06 + s * 0.05, zBase, sw, 0.12, sh, '#d8b464', DECO.brass);
  }
  // Projecting Art Deco stepped brass marquee canopy
  bx(cx - pw * 0.68, zFront + 0.12, zBase + ph * 0.88, pw * 1.36, 0.46, 0.12, '#222838', { rough: 0.35 });
  bx(cx - pw * 0.72, zFront + 0.14, zBase + ph * 0.98, pw * 1.44, 0.50, 0.08, '#e0bc6c', DECO.brass);
  // Warm golden illuminated lobby doorway + brass revolving-door divider
  bx(cx - pw * 0.44, zFront + 0.21, zBase, pw * 0.88, 0.09, ph * 0.88, '#fff4cf', { e: '#ffca6a', ei: 1.75, rough: 0.15 });
  bx(cx - 0.04, zFront + 0.26, zBase, 0.08, 0.06, ph * 0.88, '#3a342c', DECO.bronze);
  bx(cx - pw * 0.46, zFront + 0.26, zBase + ph * 0.58, pw * 0.92, 0.06, 0.06, '#d8b464', DECO.brass);
}

// Stepped Art Deco setback parapet with black-and-white geometric Chrysler frieze (hollow center when openTop=true)
function decoParapet(cx, cz, z, w, d, h = 0.32, openTop = false) {
  const x0 = cx - w / 2, y0 = cz - d / 2;
  if (!openTop) {
    bx(x0 - 0.12, y0 - 0.12, z, w + 0.24, d + 0.24, h * 0.45, DECO.limestone, { rough: 0.8 });
    bx(x0 - 0.15, y0 - 0.15, z + h * 0.45, w + 0.30, d + 0.30, h * 0.28, '#262c3a', { rough: 0.45 });
    bx(x0 - 0.17, y0 - 0.17, z + h * 0.73, w + 0.34, d + 0.34, h * 0.27, '#cdd8ea', DECO.steel);
  } else {
    const rim = 0.34;
    bx(x0 - 0.10, y0 - 0.10, z, w + 0.20, d + 0.20, 0.08, '#cfc7b8');
    // Four perimeter Art Deco parapet walls
    for (const [rx, ry, rw, rd] of [
      [x0 - 0.12, y0 - 0.12, w + 0.24, rim],
      [x0 - 0.12, y0 + d - rim + 0.12, w + 0.24, rim],
      [x0 - 0.12, y0 - 0.12, rim, d + 0.24],
      [x0 + w - rim + 0.12, y0 - 0.12, rim, d + 0.24],
    ]) {
      bx(rx, ry, z, rw, rd, h * 0.55, DECO.limestone, { rough: 0.8 });
      bx(rx, ry, z + h * 0.55, rw, rd, h * 0.22, '#262c3a', { rough: 0.45 });
      bx(rx, ry, z + h * 0.77, rw, rd, h * 0.23, '#d4af62', DECO.brass);
    }
  }
  // Subtle Art Deco corner merlons
  const m = Math.max(0.28, w * 0.075);
  for (const px of [x0 - 0.12, x0 + w - m + 0.12]) {
    for (const py of [y0 - 0.12, y0 + d - m + 0.12]) {
      bx(px, py, z + h, m, m, h * 0.75, DECO.limestone, { rough: 0.75 });
      bx(px + m * 0.18, py + m * 0.18, z + h * 1.75, m * 0.64, m * 0.64, h * 0.45, '#cdd8ea', DECO.steel);
    }
  }
}

// Iconic Chrysler Building stainless-steel eagle gargoyles / radiator-cap wings at the 4 setback corners
function decoEagles(cx, cz, z, w, d, scale = 1) {
  const hw = w / 2, hd = d / 2;
  const corners = [
    [cx + hw, cz + hd, Math.PI * 0.25],
    [cx - hw, cz + hd, -Math.PI * 0.25],
    [cx + hw, cz - hd, Math.PI * 0.75],
    [cx - hw, cz - hd, -Math.PI * 0.75],
  ];
  for (const [ex, ez, rot] of corners) {
    group(ex, ez, z, rot, () => {
      // Swept forward prow / eagle head
      const prow = new THREE.Mesh(new THREE.ConeGeometry(0.22 * scale, 1.35 * scale, 4), mat('#e4edf9', DECO.steelBright));
      prow.rotation.x = Math.PI / 2 - 0.18;
      prow.rotation.z = Math.PI / 4;
      prow.position.set(0, 0.14 * scale, 0.56 * scale);
      prow.castShadow = true; cur.add(prow);
      // Stepped Art Deco swept wings on left & right of prow
      bx(-0.34 * scale, -0.10 * scale, 0.02 * scale, 0.68 * scale, 0.48 * scale, 0.14 * scale, '#dce6f4', DECO.steel);
      bx(-0.22 * scale, 0.18 * scale, 0.12 * scale, 0.44 * scale, 0.42 * scale, 0.12 * scale, '#e6eefb', DECO.steelBright);
    });
  }
}

// Builds a single 2D Art Deco pointed-arch shape for the Chrysler crown
function archShape(hw, h, segs = 12) {
  const s = new THREE.Shape();
  s.moveTo(-hw, 0);
  for (let i = 0; i <= segs; i++) {
    const a = Math.PI * (1 - i / segs);
    const x = hw * Math.cos(a);
    // Slightly pointed Chrysler ogive profile
    const y = h * Math.pow(Math.sin(a), 0.82);
    s.lineTo(x, y);
  }
  s.lineTo(-hw, 0);
  return s;
}

// Builds one triangular sunburst window prism pointing radially outward from the arch center
function triWindowMesh(baseW, triH, depth, color, o) {
  const s = new THREE.Shape();
  s.moveTo(-baseW / 2, 0);
  s.lineTo(baseW / 2, 0);
  s.lineTo(0, triH);
  s.closePath();
  const geo = new THREE.ExtrudeGeometry(s, { depth, bevelEnabled: false });
  geo.translate(0, 0, -depth / 2);
  const m = new THREE.Mesh(geo, mat(color, o));
  m.castShadow = false; m.receiveShadow = false;
  return m;
}

// The iconic Chrysler Building terraced Nirosta stainless-steel sunburst crown + needle spire!
function chryslerCrown(cx, cz, zBase, baseW, tiers = 7, crownH = 8.4, spireH = 7.2) {
  group(cx, cz, zBase, 0, () => {
    // Sleek stainless-steel & dark-steel base collar transitioning from the top attic floor
    bx(-baseW * 0.52, -baseW * 0.52, 0, baseW * 1.04, baseW * 1.04, 0.24, '#293040', { rough: 0.4 });
    bx(-baseW * 0.50, -baseW * 0.50, 0.24, baseW, baseW, 0.22, '#dce6f4', DECO.steel);

    let yCur = 0.40;
    const stepBase = crownH / (tiers * 0.78 + 0.55);

    for (let t = 0; t < tiers; t++) {
      const frac = t / tiers;
      const hw = (baseW * 0.50) * Math.pow(1 - frac * 0.80, 0.90);
      const archH = Math.max(0.95, hw * 1.28);
      const extDepth = hw * 1.90;

      // Cruciform intersecting arched stainless-steel vaults (front/back + left/right)
      const shape = archShape(hw, archH, 12);
      const geoZ = new THREE.ExtrudeGeometry(shape, { depth: extDepth, bevelEnabled: true, bevelThickness: 0.04, bevelSize: 0.03, bevelSegments: 1 });
      geoZ.translate(0, 0, -extDepth / 2);
      const steelTone = t % 2 === 0 ? '#cdd8eb' : '#b7c7df';
      const meshZ = new THREE.Mesh(geoZ, mat(steelTone, t % 2 === 0 ? DECO.steelBright : DECO.steel));
      meshZ.position.set(0, yCur, 0);
      meshZ.castShadow = true; meshZ.receiveShadow = true;
      cur.add(meshZ);

      const meshX = new THREE.Mesh(geoZ, mat(steelTone, t % 2 === 0 ? DECO.steelBright : DECO.steel));
      meshX.position.set(0, yCur, 0);
      meshX.rotation.y = Math.PI / 2;
      meshX.castShadow = true; meshX.receiveShadow = true;
      cur.add(meshX);

      // Stepped metallic rib ring framing the outer rim of each arch (catches dusk highlights!)
      const ribShape = archShape(hw + 0.04, archH + 0.04, 12);
      const ribGeo = new THREE.ExtrudeGeometry(ribShape, { depth: 0.09, bevelEnabled: false });
      ribGeo.translate(0, 0, -0.045);
      for (const [rx, rz, ry] of [
        [0, extDepth / 2 + 0.01, 0],
        [0, -extDepth / 2 - 0.01, 0],
        [extDepth / 2 + 0.01, 0, Math.PI / 2],
        [-extDepth / 2 - 0.01, 0, Math.PI / 2],
      ]) {
        const rib = new THREE.Mesh(ribGeo, mat('#dfe9f8', DECO.steelBright));
        rib.position.set(rx, yCur, rz);
        rib.rotation.y = ry;
        cur.add(rib);
      }

      // Radiating triangular sunburst windows on all 4 arched faces!
      const nWins = t === 0 ? 7 : t < 3 ? 7 : t < 5 ? 5 : 3;
      const winR_x = hw * 0.66, winR_y = archH * 0.64;
      const triW = Math.max(0.14, hw * (nWins === 7 ? 0.22 : nWins === 5 ? 0.28 : 0.34));
      const triH = Math.max(0.22, archH * 0.26);

      const faceConfigs = [
        { rotY: 0, offset: extDepth / 2 + 0.055 },
        { rotY: Math.PI / 2, offset: extDepth / 2 + 0.055 },
        { rotY: Math.PI, offset: extDepth / 2 + 0.055 },
        { rotY: -Math.PI / 2, offset: extDepth / 2 + 0.055 },
      ];
      for (const fc of faceConfigs) {
        const fg = new THREE.Group();
        fg.position.set(0, yCur, 0);
        fg.rotation.y = fc.rotY;
        for (let k = 0; k < nWins; k++) {
          const u = nWins === 1 ? 0.5 : k / (nWins - 1);
          const ang = (0.14 + u * 0.72) * Math.PI; // fan across arch from ~25° to ~155°
          const wx = Math.cos(ang) * winR_x;
          const wy = Math.pow(Math.sin(ang), 0.85) * winR_y;
          // Bold dark steel frame behind glowing triangular slit
          const frameTri = triWindowMesh(triW * 1.38, triH * 1.30, 0.045, '#151c2c', { rough: 0.45 });
          frameTri.position.set(wx, wy, fc.offset - 0.008);
          frameTri.rotation.z = ang - Math.PI / 2;
          fg.add(frameTri);
          // Warm champagne-gold glowing sunburst triangle
          const glowTri = triWindowMesh(triW * 0.94, triH * 0.94, 0.05, '#ffe599', DECO.sunburstGlow);
          glowTri.position.set(wx, wy, fc.offset + 0.018);
          glowTri.rotation.z = ang - Math.PI / 2;
          fg.add(glowTri);
        }
        cur.add(fg);
      }

      // Advance vertical origin for the next nested tier
      yCur += Math.max(0.55, stepBase * (0.98 - frac * 0.32));
    }

    // Apex stainless steel pedestal + soaring faceted Chrysler Vertex needle spire!
    const apexY = yCur + 0.32;
    const collar = new THREE.Mesh(new THREE.CylinderGeometry(baseW * 0.075, baseW * 0.13, 0.9, 8), mat('#e8f0fc', DECO.steelBright));
    collar.position.set(0, apexY + 0.15, 0); collar.castShadow = true; cur.add(collar);

    if (spireH > 0) {
      // Faceted 4-sided Nirosta needle spire (rotated 45° so crisp edges catch the dusk sun)
      const spire = new THREE.Mesh(new THREE.CylinderGeometry(0.025, baseW * 0.075, spireH, 4), mat('#eef5ff', DECO.steelBright));
      spire.position.set(0, apexY + 0.55 + spireH / 2, 0);
      spire.rotation.y = Math.PI / 4;
      spire.castShadow = true; cur.add(spire);
      // Decorative Art Deco stainless bands near spire base
      for (const hOff of [0.65, 1.35]) {
        const ring = new THREE.Mesh(new THREE.CylinderGeometry(baseW * 0.095, baseW * 0.095, 0.10, 4), mat('#f5f9ff', DECO.steelBright));
        ring.position.set(0, apexY + hOff, 0); ring.rotation.y = Math.PI / 4; cur.add(ring);
      }
      // Subtle gleaming beacon at the very tip
      orb(0, 0, apexY + 0.55 + spireH + 0.12, 0.12, '#ffe8a6', 2.2);
    }
  });
}

// Scene 2 lower storeys (wide rectangular footprint, Chrysler Art Deco granite lobby + cream limestone piers)
function storeys(w, d, n, fh, bandOf, cols, rows) {
  for (let f = 0; f < n; f++) {
    chryslerStorey(w / 2, d / 2, f * fh, w, d, fh, f, bandOf(f), cols, rows);
  }
  // Grand Art Deco brass & granite entrance portal on the Lobby front face
  decoPortal(w * 0.5, d, 0, 2.8, fh * 0.96);
  // Subtle corner brass medallions right below the cutaway floor
  for (const [px, py] of [[-0.08, -0.08], [w - 0.32, -0.08], [-0.08, d - 0.32], [w - 0.32, d - 0.32]]) {
    bx(px, py, n * fh - 0.16, 0.40, 0.40, 0.16, '#d8b464', DECO.brass);
  }
}

// ---------- scenes
function scene1() {
  const FH_SM = 0.95, FH_MD = 0.92, FH_LG = 0.80;
  const sites = [
    { cx: -35, cz: 5, top: -5, r: 9.2, depth: 9, floors: 3, fh: FH_SM, band: f => ['#94a3b8', '#3b82f6', '#10b981'][f], t: 'Small team', n: '12 offices · 3 floors' },
    { cx: -11, cz: -3, top: -1, r: 10.8, depth: 11, floors: 9, fh: FH_MD, band: f => f === 0 ? '#94a3b8' : f < 4 ? '#3b82f6' : f < 6 ? '#10b981' : '#6366f1', t: 'Growing', n: '60 offices · 9 floors' },
    { cx: 16.5, cz: 0, top: -7.5, r: 13.0, depth: 14, floors: 33, fh: FH_LG, band: f => blockOf(f).c, t: 'Large company', n: '256 offices · 33 floors' },
  ];
  frame([-2.5, 9.8, 0], 144, 27, 12.5, 28.5);
  lights([-5, 11, 0], 68, [0.82, 0.72, 0.52]);
  backdrop(144, [[-0.86, 0.62, 1.05, 0.016, 1], [-0.6, 0.86, 1.2, 0.012], [0.34, 0.9, 1.25, 0.012], [-0.96, -0.16, 0.9, 0.012], [-0.3, 0.42, 1.1, 0.009]]);
  for (const q of [[-54, -30, 14, 0.9], [48, -42, 26, 1.1], [-9, -56, 35, 0.75], [-72, -20, 32, 0.6]]) put('cloud', q[0], q[1], q[2] - 9 * q[3], q[0], { s: q[3] });

  // Helper to return exact width at floor f for the 33-floor Chrysler Building tower
  const towerW = f => f < 4 ? 8.2 : f < 10 ? 7.1 : f < 21 ? 6.1 : f < 28 ? 5.1 : 4.2;
  const towerCols = f => f < 4 ? 6 : f < 10 ? 5 : f < 21 ? 5 : f < 28 ? 4 : 3;

  for (const s of sites) {
    island(s.cx, s.cz, s.r, s.r * 0.86, s.depth, s.top);
    const baseFoot = s.floors === 33 ? 8.2 : s.floors === 9 ? 7.4 : 7.0;
    group(s.cx, s.cz, s.top, 0, () => {
      // Art Deco limestone plaza & walkway
      bx(-baseFoot / 2 - 1.2, -baseFoot / 2 - 1.2, 0, baseFoot + 2.4, baseFoot + 2.4, 0.09, '#d8d2c6');
      bx(-baseFoot / 2 - 1.25, -baseFoot / 2 - 1.25, 0.08, baseFoot + 2.5, baseFoot + 2.5, 0.03, '#d4af62', DECO.brass);
      bx(-0.95, baseFoot / 2 + 1.2, 0, 1.9, s.r * 0.45, 0.07, '#d8d2c6');

      if (s.floors === 3) {
        // Small team: Chrysler Art Deco granite & limestone base pavilion with hollow stepped parapet & rooftop garden
        for (let f = 0; f < 3; f++) chryslerStorey(0, 0, f * s.fh, 7.0, 7.0, s.fh, f, s.band(f), 5, 5, { allSides: true });
        decoPortal(0, 3.5, 0, 1.55, s.fh * 0.92);
        const z = 3 * s.fh;
        decoParapet(0, 0, z, 7.0, 7.0, 0.34, true);
        bx(-2.8, -2.8, z + 0.08, 5.6, 5.6, 0.14, '#84c04c');
        tree(-1.2, 1.3, z + 0.22, 0.58); tree(1.4, -1.1, z + 0.22, 0.52);
      } else if (s.floors === 9) {
        // Growing: stepped Art Deco mid-rise with lower podium, setback fins, and sleek 4-tier sunburst crown
        for (let f = 0; f < 9; f++) {
          const w = f < 4 ? 7.4 : 6.0, c = f < 4 ? 6 : 5;
          chryslerStorey(0, 0, f * s.fh, w, w, s.fh, f, s.band(f), c, c, { allSides: true });
          if (f === 3) {
            decoParapet(0, 0, 4 * s.fh, 7.4, 7.4, 0.26);
            decoEagles(0, 0, 4 * s.fh + 0.14, 7.4, 7.4, 0.72);
          }
        }
        decoPortal(0, 3.7, 0, 1.65, s.fh * 0.94);
        const z = 9 * s.fh;
        decoParapet(0, 0, z, 6.0, 6.0, 0.26);
        // Sleek 4-tier Art Deco stainless-steel crown cap
        chryslerCrown(0, 0, z + 0.20, 3.8, 4, 3.2, 2.2);
      } else {
        // Large company: Full 33-floor Chrysler Building skyscraper!
        for (let f = 0; f < 33; f++) {
          const w = towerW(f), c = towerCols(f);
          chryslerStorey(0, 0, f * s.fh, w, w, s.fh, f, s.band(f), c, c, { allSides: true });
          if (f === 3) decoParapet(0, 0, 4 * s.fh, 8.2, 8.2, 0.28);
          if (f === 9) {
            decoParapet(0, 0, 10 * s.fh, 7.1, 7.1, 0.26);
            decoEagles(0, 0, 10 * s.fh + 0.12, 7.1, 7.1, 0.95);
          }
          if (f === 20) {
            decoParapet(0, 0, 21 * s.fh, 6.1, 6.1, 0.26);
            decoEagles(0, 0, 21 * s.fh + 0.14, 6.1, 6.1, 1.20);
          }
          if (f === 27) {
            decoParapet(0, 0, 28 * s.fh, 5.1, 5.1, 0.26);
            decoEagles(0, 0, 28 * s.fh + 0.14, 5.1, 5.1, 1.38);
          }
        }
        decoPortal(0, 4.1, 0, 1.85, s.fh * 1.15);
        const zTop = 33 * s.fh;
        // Iconic 7-tier Nirosta stainless steel sunburst crown + soaring needle spire
        chryslerCrown(0, 0, zTop, 4.2, 7, 7.6, 6.6);
        // Tower crane perched cleanly on the right setback shoulder (floor 28 terrace) so its callout never crosses the spire
        const zCrane = 28 * s.fh + 0.22;
        put('cranemast', 2.35, -1.65, zCrane, 0, { s: 0.26 });
        put('cranemast', 2.35, -1.65, zCrane + 3.85, 0, { s: 0.26 });
        put('cranetop', 2.35, -1.65, zCrane + 7.70, Math.PI * 0.85, { s: 0.26 });
      }
    });
    for (const q of [[-0.72, 0.35, 1], [0.7, 0.5, 0.8], [-0.55, -0.6, 0.7], [0.75, -0.35, 0.9]]) tree(s.cx + q[0] * s.r, s.cz + q[1] * s.r * 0.86, s.top, q[2]);
    stone(s.cx + s.r * 0.35, s.cz + s.r * 0.66, s.top + 0.1, 0.6); stone(s.cx - s.r * 0.28, s.cz + s.r * 0.7, s.top + 0.08, 0.4);
    put('robot', s.cx + 1.4, s.cz + baseFoot / 2 + 2.3, s.top, 0.4, { pose: 'Idle', s: 0.5, tint: '#a9c6ff' });
    put('ground', s.cx - 1.0, s.cz + baseFoot / 2 + 3.0, s.top, 0.5, { pose: 'Walk', s: 0.5 });
    put('courier', s.cx + 0.2, s.cz + baseFoot / 2 + 1.5, s.top, -0.6, { pose: 'Walk', s: 0.5 });
  }
  draw();
  sites.forEach((s, i) => {
    const [x, y] = i === 2 ? toScreen(s.cx - s.r * 1.25, s.cz, s.top - s.depth * 0.55) : toScreen(s.cx, s.cz + s.r * 0.6, s.top - s.depth * 0.9);
    el('glass title', `<b>${s.t}</b><span>${s.n}</span>`, i === 2 ? x + 28 : x, i === 2 ? y + 106 : y + 26);
  });
  const t = sites[2];
  [...BLOCKS].reverse().forEach((b, i) => {
    const midF = (b.from + b.to) / 2, wAtF = towerW(Math.round(midF));
    const name = b.from === b.to ? b.name : `${b.name} <span>floors ${b.from + 1}–${b.to + 1}</span>`;
    callout([t.cx + wAtF / 2 + 0.2, t.cz, t.top + (midF + 0.5) * t.fh], [1410, 355 + i * 82], dot(b.c) + name, 'chip');
  });
  callout([t.cx + 3.8, t.cz - 1.2, t.top + 28 * t.fh + 8.3], [1330, 118], dot('#f59e0b') + 'A floor is added when the top one fills', 'chip', true);
}

function scene2() {
  const FH = 1.3, N = 4;
  frame([13, 3, 7.5], 74, 37, 33, 27, [7.5, -1.5]);
  lights([13, 2, 7.5], 30);
  backdrop(74, [[-0.9, 0.7, 1.1, 0.03, 1], [-0.93, -0.3, 0.92, 0.022], [0.38, 0.9, 1.25, 0.02]]);
  island(13, 7.5, 23, 15, 15, 0);
  for (const q of [[-5.5, 4, 1.4], [-4.5, 13, 1.1], [3, 21, 1.2], [30.5, 17, 1.1], [31, -1, 1.3], [16, -5, 1.2]]) tree(q[0], q[1], 0, q[2]);
  stone(8, 20.5, 0.15, 0.9); stone(29, 12, 0.1, 0.6);
  // Art Deco plaza apron under the Chrysler Building base
  bx(-1.2, -1.2, 0, FW + 2.4, FD + 2.4, 0.10, '#d8d2c6');
  bx(FW / 2 - 2.0, FD + 1.2, 0, 4.0, 5.2, 0.08, '#d8d2c6');
  R = rng(21); storeys(FW, FD, N, FH, f => blockOf(f).c, 16, 10);
  group(0, 0, N * FH, 0, buildFloor);
  draw();
  floorPills(N * FH);
  let rows = '';
  for (let f = 32; f >= 0; f--) rows += `<i class="${f === 4 ? 'on' : f > 4 ? 'off' : ''}" style="background:${blockOf(f).c}"></i>`;
  const lift = el('glass lift', `<b>Lift</b><span>33 floors</span><div class="bars">${rows}</div><span>Floors above are<br>hidden while you<br>look inside</span>`, 1432, 500);
  const on = lift.querySelector('.on').getBoundingClientRect(), a = toScreen(FW + 0.4, 4, N * FH);
  el('glass chip', dot('#3b82f6') + 'Floor 5 <span>Sales</span>', 1205, on.top + on.height / 2);
  wire([1130, on.top + on.height / 2], a);
}
function scene3() {
  frame([13, 0.5, 7.5], 56, 37, 39, 27, [0, 0.6]);
  lights([13, 1, 7.5], 24);
  backdrop(56, [[-0.9, 0.72, 1.1, 0.03, 1], [0.9, -0.55, 0.9, 0.024], [-0.92, -0.5, 0.9, 0.02], [0.2, 0.93, 1.25, 0.018]]);
  island(13, 7.5, 17.5, 10.5, 9, -0.5, false);
  buildFloor(); draw(); floorPills();
  el('glass legend', `<b>Who is who</b>
    <p>${dot('#3b82f6')}Agents sit at their desks and run errands</p>
    <p>${dot('#f43f5e')}Company people stay in their office</p>
    <p>${dot('#f97316')}Outside workers keep to the hallways</p>
    <b>Lights over an agent</b>
    <p>${dot(STATUS.work)}Working ${dot(STATUS.review)}Waiting for review ${dot(STATUS.done)}Finished</p>`, 1370, 150);
}
function scene4() {
  const c = '#3b82f6', OX = 7.5, FX = 9, OY = 6, HY = 8.4;
  frame([4.3, 0.6, 4.2], 27, 37, 33, 27, [0, 0.3]);
  lights([4.5, 1, 4], 10);
  backdrop(27, [[-0.9, 0.78, 1.15, 0.03], [0.93, -0.72, 0.9, 0.028, 1], [-0.95, -0.62, 0.92, 0.02]]);
  island(4.5, 4.2, 7.4, 6.6, 6, -0.5, false);
  R = rng(4);
  bx(-0.3, -0.3, -0.5, FX + 0.6, HY + 0.6, 0.5, '#3b4254');
  bx(-0.33, -0.33, -0.1, FX + 0.66, HY + 0.66, 0.1, '#d8b464', DECO.brass);
  bx(0, 0, 0, OX, OY, 0.02, tint(c)); bx(OX, 0, 0, FX - OX, OY, 0.02, tint('#f59e0b')); bx(0, OY, 0, FX, HY - OY, 0.02, '#d5cec2'); bx(4.75, 0.35, 0.02, 2.25, 2.25, 0.012, light(c));
  // Art Deco hallway inlay in close-up office view (narrow enough that errand paths pop cleanly)
  bx(0.2, OY + 0.84, 0.02, FX - 0.4, 0.72, 0.010, '#505768');
  bx(0.35, OY + 0.92, 0.024, FX - 0.7, 0.56, 0.010, '#cfc7ba');
  bx(0.5, OY + 1.16, 0.028, FX - 1.0, 0.08, 0.010, '#d4af62', DECO.brass);
  bx(-T, -T, 0, FX + T, T, TALL, WALL); bx(-T, 0, 0, T, HY, TALL, WALL);
  decoWallCapZ(-T, -T, FX + T); decoWallCapX(-T, 0, HY);
  // Stepped Art Deco pilasters
  bx(-0.02, -0.02, 0, 0.24, 0.24, TALL, '#e3dac8');
  bx(OX - 0.14, -0.02, 0, 0.28, 0.12, TALL, '#e3dac8');
  bx(-0.02, OY - 0.14, 0, 0.12, 0.28, TALL, '#e3dac8');
  lowX(0, FX, OY - T, [[3.1, 4.5]]);
  bx(OX - T / 2, 0, 0, T, OY - T, LOW, LOWC);
  bx(OX - T / 2 - 0.01, 0, LOW, T + 0.02, OY - T, 0.06, '#363b47', DECO.bronze);
  bx(OX - T / 2, 0, LOW + 0.06, T, OY - T, 0.03, '#d4af62', DECO.brass);
  bx(0, HY, 0, FX + T, T, 0.22, '#dcd4c4'); bx(0, HY, 0.22, FX + T, T, 0.04, '#d4af62', DECO.brass);
  bx(FX, 0, 0, T, HY, 0.22, '#dcd4c4'); bx(FX, 0, 0.22, T, HY, 0.04, '#d4af62', DECO.brass);
  winZ(0.5, 0.90, 1.9, 1.15); artZ(2.9, 1.05, 1.2, 0.85); whiteboardZ(4.7, 0, 0.9, 2.3, 1.05);
  sconceZ(2.62, 1.45); sconceX(5.6, 1.45);
  bookshelfX(0.5, 1.7); rackX(2.75); artX(4.0, 1.05, 1.3, 0.85);
  desk(1.2, 1.3, { who: 'bot', color: c, status: 'work' }); desk(3.2, 1.3, { who: 'bot', color: c, status: 'review', papers: 6 }); desk(5.2, 1.3, { who: 'person', k: 1 });
  desk(1.2, 3.5, { who: 'bot', color: c, status: 'done' }); desk(3.2, 3.5, {}); desk(5.2, 3.5, { who: 'bot', color: c, status: 'work', papers: 1 });
  plant(7.0, 0.5, true); plant(0.5, 5.3, false); put('teapoint', 1.0, 6.5, 0, 0); put('planter', 5.5, OY + 0.3, 0, 0); plant(2.4, OY + 0.45, true); put('bin', 0.5, 4.5, 0, 0);
  dashes([[4.27, 2.95], [4.85, 2.95], [4.85, 5.2], [3.8, 5.2], [3.8, 7.45], [1.8, 7.45]], '#cbd5e1');
  dashes([[3.8, 7.6], [8.7, 7.6]], '#4f8dff');
  bot(1.15, 7.45, 0, c, { rot: Math.PI }); bot(5.6, 7.6, 0, c, { mail: true, rot: Math.PI / 2 });
  worker(7.0, 6.6, 'cleaner', Math.PI / 2); worker(2.9, 8.0, 'toolbox', Math.PI / 2);
  draw();
  callout([0.3, 1.0, 2.2], [190, 250], dot('#f59e0b') + 'Knowledge', 'chip');
  callout([0.45, 3.05, 1.5], [170, 345], dot('#34d399') + 'Connections', 'chip');
  callout([2.27, 0.8, 2.08], [560, 56], dot(STATUS.work) + 'Agent working', 'chip', true);
  callout([4.27, 0.8, 2.08], [1040, 56], dot(STATUS.review) + 'Waiting for review <span>papers stack up</span>', 'chip', true);
  callout([6.3, 0.1, 2.05], [1380, 200], dot('#fde68a') + 'Goal board', 'chip');
  callout([6.27, 0.8, 1.65], [1385, 420], dot('#f43f5e') + 'Company person <span>stays in the office</span>', 'chip');
  callout([7.0, 6.6, 1.75], [1400, 640], dot('#f97316') + 'Outside worker <span>hallway only</span>', 'chip');
  callout([5.6, 7.6, 0.05], [1020, 940], dot('#4f8dff') + 'Request carried to Billing', 'chip', true);
  callout([1.15, 7.45, 1.7], [215, 720], dot('#cbd5e1') + 'Idle agent <span>wanders from its desk</span>', 'chip');
}
function scene5() {
  frame([8.2, 0.6, 5.2], 37, 37, 38, 27);
  lights([13, 1, 7.5], 24);
  backdrop(37, []);
  island(13, 7.5, 17.5, 10.5, 9, -0.5, false);
  buildFloor();
  const ring = new THREE.Mesh(new THREE.TorusGeometry(1.3, 0.07, 6, 48), mat('#9cc2ff', { e: '#4f8dff', ei: 6 })); ring.rotation.x = Math.PI / 2; ring.position.set(1.2, 0.08, 1.45); scene.add(ring);
  const pin = new THREE.Mesh(new THREE.ConeGeometry(0.28, 0.6, 4), mat('#9cc2ff', { e: '#4f8dff', ei: 5 })); pin.rotation.x = Math.PI; pin.position.set(1.2, 3.0, 1.45); scene.add(pin);
  draw(); floorPills();
  const rows = [['9', 'Engineering', '#6366f1', 5], ['8', 'Engineering', '#6366f1', 5], ['7', 'Engineering', '#6366f1', 2], ['6', 'Support', '#10b981', 4], ['5', 'Sales', '#3b82f6', 5], ['4', 'Sales', '#3b82f6', 3], ['3', 'Sales', '#3b82f6', 1], ['2', 'Sales', '#3b82f6', 4], ['1', 'Lobby', '#94a3b8', 0]];
  document.getElementById('app').innerHTML = `
    <nav class="rail"><i class="logo"></i>${[0, 1, 2, 3, 4, 5].map(i => `<i class="${i === 2 ? 'on' : ''}"></i>`).join('')}</nav>
    <header class="top"><b>Departments</b><span>Acme Robotics</span><div class="seg"><i>Map</i><i>Directory</i><i class="on">Building</i></div></header>
    <aside class="floors"><h4>Floors <span>9</span></h4>${rows.map(r => `<div class="row ${r[0] === '5' ? 'on' : ''}"><u style="background:${r[2]}"></u><b>${r[0]}</b><span>${r[1]}</span><em>${'<i></i>'.repeat(r[3])}</em></div>`).join('')}<p>Dots: agents working now</p></aside>
    <aside class="inspect"><h5>Desk</h5><h3>New enquiries</h3><p>Inbound leads · Floor 5</p>
      <div class="agent"><i></i><div><b>Lead qualifier</b><span>Agent · working now</span></div></div>
      ${[['Open work', '3'], ['Waiting for review', '1'], ['Finished today', '14'], ['Last activity', '2 min ago']].map(r => `<div class="kv"><span>${r[0]}</span><b>${r[1]}</b></div>`).join('')}
      <button class="primary">Open desk</button><button>View work</button>
      <h5>On this floor</h5><div class="tiles">${[['8', 'Offices'], ['21', 'Agents'], ['6', 'People'], ['14', 'Open work']].map(r => `<div><b>${r[0]}</b><span>${r[1]}</span></div>`).join('')}</div></aside>`;
  el('glass chip here', dot('#3b82f6') + 'Floor 5 <span>Sales</span>', 110, 44);
  el('glass hint', 'Drag to move · scroll or pinch to zoom', 190, rect.h - 44);
  el('glass zoom', '<b>+</b><b>−</b><span>Fit</span>', rect.w - 52, rect.h - 110);
}

try { await preload(); ({ 1: scene1, 2: scene2, 3: scene3, 4: scene4, 5: scene5 })[SC](); document.body.dataset.done = '1'; }
catch (e) { document.body.dataset.done = 'error'; document.body.dataset.error = String(e && e.stack || e); }
