// Diagnostic for the reviewed geometry. All changes to the control scene die with the browser.
import {chromium} from '@playwright/test';
import {fileURLToPath} from 'node:url';

const browser = await chromium.launch({channel: process.env.BROWSER_CHANNEL || undefined});
try {
  const page = await browser.newPage({colorScheme: 'light', reducedMotion: 'reduce'});
  page.setDefaultTimeout(15000);
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.route('**/*', route => {
    const {pathname} = new URL(route.request().url());
    if (pathname === '/') {
      return route.fulfill({contentType: 'text/html', body: `
        <section data-dw-building>
          <div style="width:900px;height:480px" data-dw-building-stage></div>
          <button data-dw-building-zoom="fit">Fit</button>
          <script type="application/json" id="dw-building-data"></script>
        </section>`});
    }
    if (!/^\/assets\/building\/(models\/)?[\w.-]+\.(js|glb)$/.test(pathname)) return route.abort();
    return route.fulfill({
      path: fileURLToPath(new URL('../..' + pathname, import.meta.url)),
      contentType: pathname.endsWith('.glb') ? 'model/gltf-binary' : 'text/javascript',
    });
  });
  await page.goto('http://building.test/');
  await page.evaluate(async () => {
    const {mountBuilding} = await import('/assets/building/building-view.js');
    const floor = {index: 1, kind: 'offices', offices: 1, agents: 0, open_work: 0, working_agents: 0};
    document.querySelector('#dw-building-data').textContent = JSON.stringify({
      building: {floor_count: 2, floors: [{index: 0, kind: 'lobby', offices: 1, agents: 0}, floor]},
      floor: {...floor, units: [{id: 'u', top_level_id: 'u', side: 'north', slot: 0, desks: []}]},
    });
    window.view = mountBuilding(document.querySelector('section'));
    if (!window.view.getState().webgl) throw new Error('WebGL is unavailable');
  });
  await page.waitForFunction(() => window.view.getState().models_loaded.count === 32);
  const result = await page.evaluate(async () => {
    const THREE = await import('/assets/building/three-0.170.0.module.min.js');
    const canvas = document.querySelector('canvas');
    const points = [];
    // Sample exposed floor away from edges, props and hall markings. Reproject on each frame.
    for (let i = 0; i < 20; i++) {
      for (let j = 0; j < 10; j++) {
        points.push(new THREE.Vector3(10 + i * 0.3 - 13, 0, 10 + j * 0.3 - 7.5));
      }
    }
    let scene, pending;
    const original = THREE.Scene.prototype.onAfterRender;
    THREE.Scene.prototype.onAfterRender = function (renderer, currentScene, camera) {
      if (!pending) return;
      scene = this;
      const gl = renderer.getContext();
      const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
      const pixels = new Uint8Array(w * h * 4);
      gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      if (gl.getError() !== gl.NO_ERROR) throw new Error('WebGL readback failed');
      pending(points.map(point => {
        const {x, y, z} = point.clone().project(camera);
        if (Math.max(Math.abs(x), Math.abs(y), Math.abs(z)) >= 1) return null;
        const offset = 4 * (Math.floor((1 + y) * h / 2) * w + Math.floor((1 + x) * w / 2));
        return pixels[offset] - pixels[offset + 2];
      }));
      pending = null;
    };
    const sample = move => new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('No frame after camera input')), 5000);
      pending = values => {clearTimeout(timer); resolve(values);};
      move();
    });
    const fit = () => document.querySelector('button').click();
    const pointer = (type, x) => canvas.dispatchEvent(new PointerEvent(type, {
      bubbles: true, clientX: x, clientY: 120, pointerId: 1, pointerType: 'mouse', button: 0,
    }));
    function switches(frames) {
      return points.filter((_, i) => {
        const values = frames.map(frame => frame[i]);
        if (values.includes(null)) throw new Error('Sample outside viewport');
        return Math.max(...values) > 20 && Math.min(...values) < -10;
      }).length;
    }
    async function sweep() {
      const pan = [await sample(fit)];
      pointer('pointerdown', 100);
      for (let i = 0; i < 12; i++) pan.push(await sample(() => pointer('pointermove', 105 + 2 * i)));
      pointer('pointerup', 127);
      const zoom = [await sample(fit)];
      for (const deltaY of [1, 1, 1, -1, -1, -1, -1, -1]) {
        zoom.push(await sample(() => canvas.dispatchEvent(new WheelEvent('wheel', {deltaY}))));
      }
      return {pan: switches(pan), zoom: switches(zoom), builds: window.view.getState().scene_builds};
    }
    try {
      const baseline = await sweep();
      const slabs = [];
      scene.traverse(node => {
        if (node.isMesh && node.scale.x === 26.7 && node.scale.y === 0.45) slabs.push(node);
      });
      if (slabs.length !== 1) throw new Error('Reviewed slab geometry changed. Recheck the control.');
      slabs[0].position.y += 0.005;
      return {points: points.length, baseline, raisedSlab: await sweep()};
    } finally {
      THREE.Scene.prototype.onAfterRender = original;
      window.view.stop();
    }
  });
  if (errors.length) throw new Error(errors.join('\n'));
  console.log({browser: browser.version(), ...result});
} finally {
  await browser.close();
}
