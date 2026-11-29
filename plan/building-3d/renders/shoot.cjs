// Renders the concept scenes in world.js to ../mockups/*.jpg with a headless browser.
// Needs three.js beside the repository's own packages:  npm install --no-save three@0.170.0
// Run from the repository root:  node plan/building-3d/renders/shoot.cjs [scene numbers]
// The models named in world.js are fetched once from polyfork.dev into renders/models/, which is
// not committed (see the README for their licence).
const { chromium } = require('playwright-core');
const http = require('node:http'), fs = require('node:fs'), path = require('node:path');
const dir = __dirname, out = path.join(dir, '..', 'mockups'), models = path.join(dir, 'models');
const three = path.dirname(path.dirname(require.resolve('three')));
const types = { '.html': 'text/html', '.js': 'text/javascript', '.json': 'application/json' };
const names = { 1: '1-growth', 2: '2-pick-a-floor', 3: '3-floor', 4: '4-office', 5: '5-in-the-app' };
const sleep = ms => new Promise(r => setTimeout(r, ms));
async function fetchModels() {
  const block = fs.readFileSync(path.join(dir, 'world.js'), 'utf8').split('const MODELS = {')[1].split('};')[0];
  const ids = [...block.matchAll(/'([a-z0-9-]+-[0-9a-f]{6})'/g)].map(m => m[1]);
  fs.mkdirSync(models, { recursive: true });
  for (const id of ids) {
    const file = path.join(models, id + '.glb');
    if (fs.existsSync(file) && fs.statSync(file).size > 0) continue;
    for (let attempt = 1; ; attempt++) {
      const res = await fetch(`https://polyfork.dev/cdn/${id}.glb`, { headers: { 'user-agent': 'building-3d-render-script/1.0' } });
      if (res.ok) { fs.writeFileSync(file, Buffer.from(await res.arrayBuffer())); console.log('fetched', id); break; }
      if (res.status === 429 && attempt < 4) { await sleep(5000 * attempt); continue; }
      throw new Error(`could not fetch ${id}: HTTP ${res.status}`);
    }
    await sleep(400);
  }
}
(async () => {
  await fetchModels();
  const server = http.createServer((req, res) => {
    const url = decodeURIComponent(req.url.split('?')[0]);
    const base = url.startsWith('/three/') ? three : dir;
    const f = path.join(base, url.startsWith('/three/') ? url.slice('/three'.length) : url);
    if (!f.startsWith(base) || !fs.existsSync(f) || fs.statSync(f).isDirectory()) { res.writeHead(404); return res.end(); }
    res.writeHead(200, { 'content-type': types[path.extname(f)] || 'application/octet-stream' }); fs.createReadStream(f).pipe(res);
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  const port = server.address().port;
  const browser = await chromium.launch({ headless: true });
  const which = process.argv.slice(2).map(Number).filter(Boolean);
  let failed = false;
  for (const k of which.length ? which : [1, 2, 3, 4, 5]) {
    const page = await browser.newPage({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1 });
    page.on('pageerror', e => console.log(`[scene ${k}] pageerror: ${e.message}`));
    await page.goto(`http://127.0.0.1:${port}/render.html?scene=${k}`);
    await page.waitForFunction(() => document.body.dataset.done, null, { timeout: 300000 });
    const state = await page.evaluate(() => [document.body.dataset.done, document.body.dataset.error || '']);
    if (state[0] !== '1') { failed = true; console.log(`[scene ${k}] FAILED: ${state[1].slice(0, 600)}`); await page.close(); continue; }
    await page.waitForTimeout(400);
    await page.screenshot({ path: path.join(out, names[k] + '.jpg'), type: 'jpeg', quality: 90 });
    console.log('wrote', path.relative(process.cwd(), path.join(out, names[k] + '.jpg')));
    await page.close();
  }
  await browser.close(); server.close();
  if (failed) process.exit(1);
})().catch(e => { console.error(e.message); process.exit(1); });
