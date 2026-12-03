// Low-poly 3D concept renders of the Openbot building view (five scenes, picked with ?scene=N).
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
const light = c => mix(c, '#ffffff', 0.45), pale = c => mix(c, '#ffffff', 0.72), dark = c => mix(c, '#000000', 0.32), tint = c => mix(c, '#ffffff', 0.46);

const scene = new THREE.Scene();
let cur = scene;
const BOX = new THREE.BoxGeometry(1, 1, 1), mats = new Map();
const TONED = new THREE.MeshStandardMaterial({ vertexColors: true, flatShading: true, roughness: 0.95 });
function mat(color, o = {}) {
  const key = [color, o.e || '', o.ei || 0, o.op ?? 1, o.rough ?? 0.9].join('|');
  let m = mats.get(key);
  if (!m) { m = new THREE.MeshStandardMaterial({ color, flatShading: true, roughness: o.rough ?? 0.9, emissive: o.e || '#000000', emissiveIntensity: o.ei || 0, transparent: (o.op ?? 1) < 1, opacity: o.op ?? 1 }); mats.set(key, m); }
  return m;
}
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
  scene.add(new THREE.HemisphereLight('#aab6ff', '#ffb080', 1.25));
  const sun = new THREE.DirectionalLight('#ffd0a0', 3.1), d = new THREE.Vector3(...dir).normalize();
  sun.position.set(c[0] + d.x * radius * 2, c[1] + d.y * radius * 2, c[2] + d.z * radius * 2); sun.target.position.set(...c); scene.add(sun, sun.target);
  sun.castShadow = true; sun.shadow.mapSize.set(4096, 4096);
  Object.assign(sun.shadow.camera, { left: -radius, right: radius, top: radius, bottom: -radius, near: 0.1, far: radius * 5 });
  sun.shadow.bias = -0.0005; sun.shadow.normalBias = 0.03; sun.shadow.radius = 3;
  const fill = new THREE.DirectionalLight('#8d8aff', 0.95); fill.position.set(c[0] - radius, c[1] + radius * 0.7, c[2] + radius * 1.1); fill.target.position.set(...c); scene.add(fill, fill.target);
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

// ---------- furniture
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
const GLASS = { e: '#8ec5ff', ei: 0.55, rough: 0.15 };
function winZ(x, z, w, h) { bx(x, 0, z, w, 0.05, h, '#dfe5ee'); bx(x + 0.07, 0.03, z + 0.07, w / 2 - 0.1, 0.04, h - 0.14, '#a8d6f7', GLASS); bx(x + w / 2 + 0.03, 0.03, z + 0.07, w / 2 - 0.1, 0.04, h - 0.14, '#a8d6f7', GLASS); }
function winX(y, z, w, h) { bx(0, y, z, 0.05, w, h, '#dfe5ee'); bx(0.03, y + 0.07, z + 0.07, 0.04, w / 2 - 0.1, h - 0.14, '#a8d6f7', GLASS); bx(0.03, y + w / 2 + 0.03, z + 0.07, 0.04, w / 2 - 0.1, h - 0.14, '#a8d6f7', GLASS); }
function bookshelfX(y, len) { put('bookcase', 0.2, y + 0.5, 0, Math.PI / 2); if (len > 1.4) put('cabinet', 0.32, y + 1.35, 0, Math.PI / 2); }
function rackX(y) { put('rack', 0.4, y + 0.3, 0, Math.PI / 2, { s: 1.25 }); }
function whiteboardZ(x, y, z, w, h) { put('whiteboard', x + w / 2, y + 0.08, 0, 0, { s: 1.2 }); }
function sofa(x, y, w, c) { put('sofa', x + w / 2, y + 0.5, 0, 0, { tint: mix(c, '#ffffff', 0.35) }); }
function cooler(x, y) { put('teapoint', x + 0.8, y + 0.42, 0, 0); }
function table(x, y, w, d) { put('boardroom', x + w / 2, y + d / 2, 0, 0, { s: w / 2.4 }); }
function elevator(x, y) { put('lift', x + 0.85, y + 0.78, 0, 0); put('lift', x + 2.55, y + 0.78, 0, 0); }
function dashes(pts, color) {
  for (let i = 0; i < pts.length - 1; i++) {
    const [x0, y0] = pts[i], [x1, y1] = pts[i + 1], len = Math.hypot(x1 - x0, y1 - y0), n = Math.floor(len / 0.45), alongX = Math.abs(x1 - x0) > Math.abs(y1 - y0);
    for (let k = 0; k <= n; k++) { const t = n ? k / n : 0, x = x0 + (x1 - x0) * t, y = y0 + (y1 - y0) * t; bx(x - (alongX ? 0.13 : 0.04), y - (alongX ? 0.04 : 0.13), 0.035, alongX ? 0.26 : 0.08, alongX ? 0.08 : 0.26, 0.02, color, { e: color, ei: 2.2, shadow: false }); }
  }
}

// ---------- one floor: eight offices on a hallway, a lounge with the lifts, a meeting room
const OFFICES = [
  { name: 'Inbound leads', c: '#3b82f6' }, { name: 'Outbound', c: '#10b981' }, { name: 'Renewals', c: '#f59e0b' }, { name: 'Partnerships', c: '#ec4899' },
  { name: 'Enterprise', c: '#6366f1' }, { name: 'Sales ops', c: '#14b8a6' }, { name: 'Launch Q1 · goal', c: '#f97316', goal: true }, { name: 'EMEA · archived', c: '#94a3b8', dark: true },
];
const FW = 26, FD = 15, OW = 5.5, H0 = 6.5, H1 = 8.5, TALL = 2.3, LOW = 0.75, T = 0.15, WALL = '#eef0f5', LOWC = '#dfe3ea';
function lowX(x0, x1, yp, gaps = []) {
  let x = x0;
  for (const g of [...gaps].sort((a, b) => a[0] - b[0])) { if (g[0] > x) bx(x, yp, 0, g[0] - x, T, LOW, LOWC); x = Math.max(x, g[1]); }
  if (x < x1) bx(x, yp, 0, x1 - x, T, LOW, LOWC);
}
function buildFloor() {
  R = rng(11);
  bx(-0.35, -0.35, -0.5, FW + 0.7, FD + 0.7, 0.5, '#b3bbc8');
  OFFICES.forEach((of, i) => { const far = i < 4, x0 = (i % 4) * OW; bx(x0, far ? 0 : H1, 0, OW, far ? H0 : FD - H1, 0.02, of.dark ? '#a7aeb9' : tint(of.c)); });
  bx(22, 0, 0, FW - 22, H0, 0.02, '#e6dcc8'); bx(22, H1, 0, FW - 22, FD - H1, 0.02, '#d3dcf0'); bx(0, H0, 0, FW, H1 - H0, 0.02, '#c3cad6');
  bx(0.8, H0 + 0.6, 0.02, 20.6, 0.8, 0.012, '#8f9db3');
  bx(-T, -T, 0, FW + T, T, TALL, WALL); bx(-T, 0, 0, T, FD, TALL, WALL);
  const doors = [0, 1, 2, 3].map(i => [i * OW + 2.1, i * OW + 3.4]);
  lowX(0, 22, H0 - T, doors); lowX(0, FW, H1, [...doors, [22.5, 23.7]]);
  for (let k = 1; k <= 4; k++) { bx(k * OW - T / 2, 0, 0, T, H0 - T, LOW, LOWC); bx(k * OW - T / 2, H1 + T, 0, T, FD - H1 - T, LOW, LOWC); }
  bx(0, FD, 0, FW + T, T, 0.2, '#c9d0da'); bx(FW, 0, 0, T, FD, 0.2, '#c9d0da');
  winX(1.5, 0.95, 2.0, 1.1); artX(6.85, 1.0, 1.3, 0.9); winX(10.2, 0.95, 2.2, 1.1); artX(13.2, 1.05, 1.1, 0.8);
  OFFICES.forEach((of, i) => {
    const far = i < 4, x0 = (i % 4) * OW, yA = far ? 1.2 : 9.95, yB = far ? 3.3 : 12.05;
    if (far) { winZ(x0 + 0.5, 0.95, 1.7, 1.1); artZ(x0 + 2.9, 1.05, 1.1, 0.8); }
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

const BLOCKS = [
  { name: 'Lobby', from: 0, to: 0, c: '#94a3b8' }, { name: 'Sales', from: 1, to: 7, c: '#3b82f6' }, { name: 'Support', from: 8, to: 13, c: '#10b981' },
  { name: 'Engineering', from: 14, to: 25, c: '#6366f1' }, { name: 'Research', from: 26, to: 30, c: '#14b8a6' }, { name: 'Finance', from: 31, to: 32, c: '#f59e0b' },
];
const blockOf = f => BLOCKS.find(b => f >= b.from && f <= b.to);
function storeys(w, d, n, fh, bandOf, cols, rows) {
  for (let f = 0; f < n; f++) {
    const z = f * fh, lobby = f === 0, band = bandOf(f);
    bx(0, 0, z, w, d, fh * 0.76, lobby ? '#56698a' : '#394a69');
    bx(-0.14, -0.14, z + fh * 0.76, w + 0.28, d + 0.28, fh * 0.24, band, { e: band, ei: 1.1 });
    const lit = 0.22 + (f % 5) * 0.07, ww = (w - 0.5) / cols, dw = (d - 0.5) / rows;
    for (let k = 0; k < cols; k++) { const on = lobby || R() < lit; bx(0.25 + k * ww + ww * 0.14, d, z + fh * 0.16, ww * 0.72, 0.05, fh * 0.52, on ? '#e9b660' : '#6f8db4', on ? { e: '#ff9a2e', ei: 0.75 } : { rough: 0.25 }); }
    for (let k = 0; k < rows; k++) { const on = lobby || R() < lit; bx(w, 0.25 + k * dw + dw * 0.14, z + fh * 0.16, 0.05, dw * 0.72, fh * 0.52, on ? '#e9b660' : '#6f8db4', on ? { e: '#ff9a2e', ei: 0.75 } : { rough: 0.25 }); }
  }
}

// ---------- scenes
function scene1() {
  const FP = 7, FH = 0.95;
  const sites = [
    { cx: -34, cz: 5, top: -4, r: 9, depth: 9, floors: 3, band: f => ['#94a3b8', '#3b82f6', '#10b981'][f], t: 'Small team', n: '12 offices · 3 floors' },
    { cx: -10, cz: -3, top: 0, r: 10.5, depth: 11, floors: 9, band: f => f === 0 ? '#94a3b8' : f < 4 ? '#3b82f6' : f < 6 ? '#10b981' : '#6366f1', t: 'Growing', n: '60 offices · 9 floors' },
    { cx: 17, cz: 0, top: -6, r: 12.5, depth: 14, floors: 33, band: f => blockOf(f).c, t: 'Large company', n: '256 offices · 33 floors' },
  ];
  frame([-3, 6.5, 0], 138, 27, 13, 28);
  lights([-6, 8, 0], 62, [0.8, 0.75, 0.5]);
  backdrop(138, [[-0.86, 0.62, 1.05, 0.016, 1], [-0.6, 0.86, 1.2, 0.012], [0.32, 0.9, 1.25, 0.012], [-0.96, -0.16, 0.9, 0.012], [-0.3, 0.42, 1.1, 0.009]]);
  for (const q of [[-52, -30, 13, 0.9], [44, -42, 24, 1.1], [-8, -55, 33, 0.75], [-70, -20, 30, 0.6]]) put('cloud', q[0], q[1], q[2] - 9 * q[3], q[0], { s: q[3] });
  for (const s of sites) {
    island(s.cx, s.cz, s.r, s.r * 0.86, s.depth, s.top);
    const g = group(s.cx - FP / 2, s.cz - FP / 2, s.top, 0, () => {
      bx(-1.2, -1.2, 0, FP + 2.4, FP + 2.4, 0.08, '#cfd5dd'); bx(FP / 2 - 0.9, FP + 1.2, 0, 1.8, s.r * 0.5, 0.06, '#cfd5dd');
      storeys(FP, FP, s.floors, FH, s.band, 6, 6);
      const z = s.floors * FH; bx(-0.14, -0.14, z, FP + 0.28, FP + 0.28, 0.08, '#dde3ea');
      bx(FP / 2 - 0.6, FP, 0, 1.2, 0.08, 0.7, '#f8fafc', { e: '#ffe2a8', ei: 1.5 });
      if (s.floors === 3) { bx(0.8, 0.8, z + 0.08, FP - 1.6, FP - 1.6, 0.12, '#84c04c'); tree(2.2, 4.8, z + 0.2, 0.55); tree(4.9, 2.4, z + 0.2, 0.5); }
      if (s.floors === 9) { bx(3.9, 0.9, z + 0.08, 2.1, 2.1, 1.0, '#aab4c2'); bx(0.7, 3.7, z + 0.08, 2.8, 2.6, 0.12, '#84c04c'); tree(2.0, 5.0, z + 0.2, 0.5); }
      if (s.floors === 33) {
        for (const c of [[0.2, 0.2], [FP - 0.45, 0.2], [0.2, FP - 0.45], [FP - 0.45, FP - 0.45], [FP / 2 - 0.12, FP - 0.45], [FP - 0.45, FP / 2 - 0.12]]) bx(c[0], c[1], z + 0.08, 0.25, 0.25, 0.95, '#cbd5e1');
        bx(0.1, 0.1, z + 1.03, FP * 0.55, FP - 0.2, 0.12, '#e2e8f0');
        put('cranemast', 5.4, 1.4, z + 0.08, 0, { s: 0.3 }); put('cranetop', 5.4, 1.4, z + 4.58, 0, { s: 0.3 });
      }
    });
    g.rotation.y = 0;
    for (const q of [[-0.72, 0.35, 1], [0.7, 0.5, 0.8], [-0.55, -0.6, 0.7], [0.75, -0.35, 0.9]]) tree(s.cx + q[0] * s.r, s.cz + q[1] * s.r * 0.86, s.top, q[2]);
    stone(s.cx + s.r * 0.35, s.cz + s.r * 0.66, s.top + 0.1, 0.6); stone(s.cx - s.r * 0.28, s.cz + s.r * 0.7, s.top + 0.08, 0.4);
    put('robot', s.cx + 1.4, s.cz + FP / 2 + 2.6, s.top, 0.4, { pose: 'Idle', s: 0.5, tint: '#a9c6ff' }); put('ground', s.cx - 1.0, s.cz + FP / 2 + 3.4, s.top, 0.5, { pose: 'Walk', s: 0.5 }); put('courier', s.cx + 0.2, s.cz + FP / 2 + 1.6, s.top, -0.6, { pose: 'Walk', s: 0.5 });
  }
  draw();
  sites.forEach((s, i) => { const [x, y] = i === 2 ? toScreen(s.cx - s.r * 1.25, s.cz, s.top - s.depth * 0.55) : toScreen(s.cx, s.cz + s.r * 0.6, s.top - s.depth * 0.9); el('glass title', `<b>${s.t}</b><span>${s.n}</span>`, i === 2 ? x + 24 : x, i === 2 ? y + 112 : y + 26); });
  const t = sites[2], x0 = t.cx - FP / 2, z0 = t.cz - FP / 2;
  [...BLOCKS].reverse().forEach((b, i) => {
    const name = b.from === b.to ? b.name : `${b.name} <span>floors ${b.from + 1}–${b.to + 1}</span>`;
    callout([x0 + FP + 0.2, z0 + FP * 0.45, t.top + ((b.from + b.to + 1) / 2) * FH], [1410, 300 + i * 84], dot(b.c) + name, 'chip');
  });
  callout([x0 + 1.2, z0 + 1.4, t.top + 33 * FH + 5.5], [1300, 70], dot('#f59e0b') + 'A floor is added when the top one fills', 'chip');
}
function scene2() {
  const FH = 1.3, N = 4;
  frame([13, 3, 7.5], 74, 37, 33, 27, [7.5, -1.5]);
  lights([13, 2, 7.5], 30);
  backdrop(74, [[-0.9, 0.7, 1.1, 0.03, 1], [-0.93, -0.3, 0.92, 0.022], [0.38, 0.9, 1.25, 0.02]]);
  island(13, 7.5, 23, 15, 15, 0);
  for (const q of [[-5.5, 4, 1.4], [-4.5, 13, 1.1], [3, 21, 1.2], [30.5, 17, 1.1], [31, -1, 1.3], [16, -5, 1.2]]) tree(q[0], q[1], 0, q[2]);
  stone(8, 20.5, 0.15, 0.9); stone(29, 12, 0.1, 0.6);
  R = rng(21); storeys(FW, FD, N, FH, f => blockOf(f).c, 17, 10);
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
  bx(-0.3, -0.3, -0.5, FX + 0.6, HY + 0.6, 0.5, '#b3bbc8');
  bx(0, 0, 0, OX, OY, 0.02, tint(c)); bx(OX, 0, 0, FX - OX, OY, 0.02, tint('#f59e0b')); bx(0, OY, 0, FX, HY - OY, 0.02, '#c3cad6'); bx(4.75, 0.35, 0.02, 2.25, 2.25, 0.012, light(c));
  bx(-T, -T, 0, FX + T, T, TALL, WALL); bx(-T, 0, 0, T, HY, TALL, WALL);
  lowX(0, FX, OY - T, [[3.1, 4.5]]); bx(OX - T / 2, 0, 0, T, OY - T, LOW, LOWC); bx(0, HY, 0, FX + T, T, 0.2, '#c9d0da'); bx(FX, 0, 0, T, HY, 0.2, '#c9d0da');
  winZ(0.5, 0.95, 1.9, 1.1); artZ(2.9, 1.05, 1.2, 0.85); whiteboardZ(4.7, 0, 0.9, 2.3, 1.05);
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
