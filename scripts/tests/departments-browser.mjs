// The Departments workspace in Chromium, on pages the real handler rendered from a real database
// (exported into `$DEPARTMENT_BROWSER_FIXTURES` by `department_workspace_export_browser_fixtures`,
// and pages with live work into its `live/` folder by `..._export_browser_fixtures_live`;
// `scripts/check.sh` and CI run the exports, then this suite).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync, mkdirSync} from 'node:fs';
import {join} from 'node:path';
import {createServer} from 'node:http';
import {chromium, expect} from '@playwright/test';

const root = new URL('../../', import.meta.url);
const folder = process.env.DEPARTMENT_BROWSER_FIXTURES;
assert.ok(folder, 'Export the fixtures into DEPARTMENT_BROWSER_FIXTURES first');
const read = name => readFileSync(`${folder}/${name}`);
const ids = JSON.parse(read('ids.json'));
const csp = readFileSync(new URL('src/adapters/http/security.rs', root), 'utf8').match(/const CSP: &str = "([^"]+)";/)[1];

// One URL per state, as `Location::url` writes it: defaults and `part` dropped, keys sorted.
// A department's page always names its tab, and carries its own id only in the path.
const DEFAULTS = {view: 'map', window: 'today', sort: 'default', filter: 'open'};
const normalize = value => {
  const url = new URL(value, 'http://127.0.0.1');
  const q = url.searchParams;
  const detail = url.pathname.match(/^\/ui\/departments\/([0-9a-f-]+)$/);
  const view = q.get('view') || 'map';
  q.delete('part');
  for (const [name, fallback] of Object.entries(DEFAULTS)) if (q.get(name) === fallback) q.delete(name);
  if (!detail && q.get('tab') === 'work') q.delete('tab');
  if (detail && q.get('department_id') === detail[1]) q.delete('department_id');
  if (!q.get('q')) q.delete('q');
  if (q.get('limit') === (!detail && (view === 'map' || view === 'building') ? '100' : '50')) q.delete('limit');
  q.sort();
  return `${url.pathname}?${q}`;
};
const pages = new Map(JSON.parse(read('manifest.json')).map(entry => [normalize(entry.url), entry.file]));
// Leads, members, runs and attention items: the live export has its own manifest and ids.
const livePages = new Map(JSON.parse(read('live/manifest.json')).map(entry => [normalize(entry.url), `live/${entry.file}`]));
const liveIds = JSON.parse(read('live/ids.json'));
const asset = name => existsSync(new URL(`assets/${name}`, root)) ? readFileSync(new URL(`assets/${name}`, root)) : null;

async function setup(path, {noAbort = false, clock = false, viewport = {width: 1600, height: 1000}, colorScheme = 'light', reducedMotion = 'no-preference', live = false, disableWebGL = false, towerRestricted = false, memberBuilding = false, assetHook = null} = {}) {
  const state = {hold: false, pending: [], sectionPending: [], reads: [], member: false, fail: false, deny: false, wrongCompany: false, buildingAssets: [], sseClients: [], sseUrls: [], sseTimes: [], sseDrop: false, rewrite: null, assetHook};
  const send = (response, url) => {
    const file = memberBuilding ? 'member-building.html'
      : towerRestricted ? 'tower-restricted.html'
      : state.member ? 'member.html'
      : state.wrongCompany ? pages.get(normalize(`/ui/departments?company_id=${ids.other}`))
      : (live ? livePages : pages).get(normalize(url));
    if (!file) {response.writeHead(404).end(`No exported page for ${normalize(url)}`); return;}
    const html = state.rewrite ? state.rewrite(read(file).toString()) : read(file).toString();
    const body = url.searchParams.has('part') ? html.match(/<main id="department-workspace"[\s\S]*?<\/main>/)[0] : html;
    response.writeHead(200, {'content-type': 'text/html', 'content-security-policy': csp, 'cache-control': 'private, no-store'}).end(body);
  };
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const name = url.pathname.replace(/^\/assets\//, '');
    if (url.pathname.startsWith('/assets/building/')) {
      state.buildingAssets.push(`${url.pathname}${url.search}`);
    }
    if (url.pathname === '/assets/app.js' || url.pathname === '/assets/theme-init.js') {
      response.writeHead(200, {'content-type': 'text/javascript'}).end(read(name)); return;
    }
    if (url.pathname.startsWith('/assets/') && asset(name)) {
      if (state.assetHook) {
        const handled = state.assetHook(url.pathname, request, response, () => asset(name));
        if (handled) return;
      }
      const type = name.endsWith('.css') ? 'text/css'
        : name.endsWith('.js') ? 'text/javascript; charset=utf-8'
        : name.endsWith('.glb') ? 'model/gltf-binary'
        : `image/${name.split('.').at(-1)}`;
      response.writeHead(200, {'content-type': type, 'content-security-policy': csp}).end(asset(name)); return;
    }
    if (url.pathname.startsWith('/assets/') || url.pathname === '/favicon.ico') {response.writeHead(204).end(); return;}
    if (url.pathname === '/ui/departments/building/events') {
      state.sseUrls.push(`${url.pathname}${url.search}`);
      state.sseTimes.push(Date.now());
      if (state.sseDrop) {
        response.writeHead(503, {'content-type': 'text/plain'}).end('Stream unavailable');
        return;
      }
      response.writeHead(200, {
        'content-type': 'text/event-stream',
        'cache-control': 'no-cache',
        'connection': 'keep-alive',
        'content-security-policy': csp,
      });
      response.write(': connected\n\n');
      state.sseClients.push(response);
      request.on('close', () => {
        const idx = state.sseClients.indexOf(response);
        if (idx >= 0) state.sseClients.splice(idx, 1);
      });
      return;
    }
    if (url.pathname === '/ui/departments/test-section') {
      state.sectionPending.push({
        url,
        release: () => response.writeHead(200, {'content-type': 'text/html', 'content-security-policy': csp}).end('<div data-dw-section-loaded="true">Section loaded</div>'),
        response,
      });
      return;
    }
    if (url.pathname === '/ui/departments' || url.pathname.startsWith('/ui/departments/')) {
      if (url.searchParams.has('part')) {
        state.reads.push(url.href);
        if (state.deny) {response.writeHead(404).end('Not found'); return;}
        if (state.fail) {response.writeHead(503).end('Temporary read failure'); return;}
        if (state.hold) {state.pending.push({url, release: () => send(response, url), response}); return;}
      }
      send(response, url); return;
    }
    response.writeHead(200, {'content-type': 'text/html'}).end('<!doctype html><title>Elsewhere</title><main>Another page</main>');
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  // A failed launch (a full disk, a missing browser) must close the server it never reached: a
  // server left listening keeps `node --test` from ever exiting.
  const browser = await chromium.launch().catch(async error => {
    await new Promise(resolve => server.close(resolve));
    throw error;
  });
  const close = async () => {
    for (const item of state.pending) item.response.destroy();
    for (const item of state.sectionPending) item.response.destroy();
    for (const client of state.sseClients) client.destroy();
    state.sseClients.length = 0;
    await browser.close();
    await new Promise(resolve => server.close(resolve));
  };
  const pushSse = (eventName, payload) => {
    const frame = `event: ${eventName}\ndata: ${JSON.stringify(payload)}\n\n`;
    for (const client of [...state.sseClients]) client.write(frame);
  };
  const dropSse = () => {
    state.sseDrop = true;
    for (const client of [...state.sseClients]) client.destroy();
    state.sseClients.length = 0;
  };
  try {
    const page = await browser.newPage({viewport, colorScheme, reducedMotion});
    if (clock) {
      await page.clock.install({time: new Date('2026-11-28T12:00:00Z')});
      await page.clock.pauseAt(new Date('2026-11-28T12:00:01Z'));
    }
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    // Count the workspace's 30 s poll timers, so a duplicate or a leaked one is visible.
    await page.addInitScript(({noAbort, disableWebGL}) => {
      const timers = new Set(), set = window.setTimeout, clear = window.clearTimeout;
      window.__departmentTimers = timers;
      window.__cspViolations = [];
      document.addEventListener('securitypolicyviolation', e => {
        window.__cspViolations.push(`${e.violatedDirective}:${e.blockedURI}`);
      });
      if (disableWebGL) {
        window.__disableWebGL = true;
      }
      const origGetContext = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (type, ...args) {
        if (window.__disableWebGL && (type === 'webgl' || type === 'webgl2' || type === 'experimental-webgl')) return null;
        return origGetContext.call(this, type, ...args);
      };
      window.setTimeout = (callback, delay, ...args) => {
        const handle = set(() => {timers.delete(handle); callback(...args);}, delay);
        if (delay === 30000) timers.add(handle);
        return handle;
      };
      window.clearTimeout = handle => {timers.delete(handle); clear(handle);};
      if (noAbort) XMLHttpRequest.prototype.abort = function () { this.dispatchEvent(new ProgressEvent('abort')); };
    }, {noAbort, disableWebGL});
    await page.goto(`http://127.0.0.1:${server.address().port}${path}`);
    return {page, state, errors, close, pushSse, dropSse};
  } catch (error) {
    await close();
    throw error;
  }
}

const at = (department, extra = '') => `/ui/departments?company_id=${ids.company}&department_id=${ids[department]}${extra}`;
const node = (page, department) => page.locator(`[data-dw-node="${ids[department]}"]`);
const timers = page => page.evaluate(() => window.__departmentTimers.size);

test('department_workspace_map_selection_connectors_zoom_branches_and_menu', async () => {
  const f = await setup(at('support'));
  const {page} = f;
  try {
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    // Operations and Sales under the root, Support under Operations, Billing under Support.
    await expect(page.locator('.dw-connectors path')).toHaveCount(4);
    await expect(node(page, 'support')).toHaveClass(/selected/);
    await expect(page.locator(`[data-dw-key="owned-desks-${ids.support}"]`)).toBeVisible();

    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    await expect(page.locator('[data-dw-zoom-label]')).toHaveText('125%');
    await page.getByRole('button', {name: 'Zoom out', exact: true}).click();
    await expect(page.locator('[data-dw-zoom-label]')).toHaveText('100%');
    await page.getByRole('button', {name: 'Fit', exact: true}).click();
    const zoom = Number((await page.locator('[data-dw-zoom-label]').textContent()).replace('%', ''));
    assert.ok(zoom >= 50 && zoom <= 150 && zoom % 25 === 0, `fit zoom ${zoom}`);

    const branch = page.locator(`[data-dw-key="branch-${ids.support}"] > summary`);
    await branch.click();
    await expect(node(page, 'billing')).toBeHidden();
    await branch.click();
    await node(page, 'billing').locator('.dw-select').click();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Billing team');
    assert.equal(new URL(page.url()).searchParams.get('department_id'), ids.billing);
    await branch.click();
    await expect(node(page, 'billing')).toBeHidden();
    await page.getByRole('button', {name: 'Show selected', exact: true}).click();
    await expect(node(page, 'billing')).toBeInViewport();

    await node(page, 'support').locator('.dw-select').click();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    const settings = node(page, 'support').getByRole('button', {name: 'Settings for Support'});
    await settings.focus();
    await page.keyboard.press('Enter');
    await expect(settings).toHaveAttribute('aria-expanded', 'true');
    const menu = page.locator('.dw-menu:popover-open');
    await expect(menu.getByRole('link', {name: 'Manage members'})).toHaveAttribute('href', /#department-members-card$/);
    const box = await menu.boundingBox();
    assert.ok(box.x >= 0 && box.x + box.width <= 1600, 'the menu is not clipped by the map');
    const pan = await page.locator('.dw-map-scroll').evaluate(scroll => {scroll.scrollLeft = 40; scroll.scrollTop = 10; return {left: scroll.scrollLeft, top: scroll.scrollTop};});
    // A refresh keeps the open menu, the zoom and the pan.
    await page.evaluate(() => document.querySelector('[data-dw-refresh]').click());
    await expect(page.locator('[data-dw-status]')).toContainText('Updated');
    await expect(settings).toHaveAttribute('aria-expanded', 'true');
    await expect(menu).toBeVisible();
    assert.deepEqual(await page.locator('.dw-map-scroll').evaluate(scroll => ({left: scroll.scrollLeft, top: scroll.scrollTop})), pan);
    await page.keyboard.press('Escape');
    await expect(settings).toBeFocused();
    await expect(settings).toHaveAttribute('aria-expanded', 'false');

    await page.getByLabel('Completion period').selectOption('week');
    await expect(page.locator('.dw-summary').first()).toContainText('Done in 7 days');
    assert.equal(new URL(page.url()).searchParams.get('window'), 'week');

    await page.getByRole('link', {name: 'Directory', exact: true}).click();
    await expect(page.locator('.dw-directory')).toBeVisible();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support', {timeout: 5000});
    await page.goBack();
    await expect(page.locator('.dw-map')).toBeVisible();
    assert.deepEqual(f.errors, []);
    assert.equal(await timers(page), 1, 'one poll timer');
  } finally {await f.close();}
});

test('department_workspace_directory_search_sort_paging_and_history', async () => {
  const f = await setup(at('support', '&view=directory'));
  const {page} = f;
  try {
    await expect(page.locator('.dw-directory')).toBeVisible();
    const search = page.getByLabel('Find a department');
    await search.click();
    await search.pressSequentially('Sup', {delay: 20});
    await expect.poll(() => new URL(page.url()).searchParams.get('q')).toBe('Sup');
    await expect(page.locator('.dw-directory tbody tr')).toHaveCount(1);
    await expect(search).toBeFocused();
    await expect(search).toHaveValue('Sup');

    await search.fill('zzz');
    await search.press('Enter');
    await expect(page.getByText('No departments match this search.')).toBeVisible();
    await expect(page.getByText('Selected department is outside this filter.')).toBeVisible();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    await page.getByRole('link', {name: 'Clear filter'}).click();
    await expect(page.locator('.dw-directory tbody tr')).toHaveCount(5);
    await page.getByLabel('Sort departments').selectOption('name');
    await expect.poll(() => new URL(page.url()).searchParams.get('sort')).toBe('name');
    const names = await page.locator('.dw-directory tbody tr th .dw-select').allTextContents();
    assert.deepEqual(names, [...names].sort((a, b) => a.localeCompare(b)), 'sorted by name');

    await page.goto(new URL(at('support', '&view=directory&limit=2'), page.url()).href);
    await expect(page.locator('.dw-directory tbody tr')).toHaveCount(2);
    const first = await page.locator('.dw-directory tbody tr th .dw-select').allTextContents();
    await page.getByRole('link', {name: 'More departments →'}).click();
    await expect.poll(() => new URL(page.url()).searchParams.has('cursor')).toBe(true);
    const second = await page.locator('.dw-directory tbody tr th .dw-select').allTextContents();
    assert.equal(second.filter(name => first.includes(name)).length, 0, 'the next page continues');
    await page.goBack();
    await expect(page.locator('.dw-directory tbody tr th .dw-select')).toHaveText(first);
    await page.goForward();
    await expect(page.locator('.dw-directory tbody tr th .dw-select')).toHaveText(second);
    assert.deepEqual(f.errors, []);
    assert.equal(await timers(page), 1);
  } finally {await f.close();}
});

test('department_workspace_directory_search_ordering', async () => {
  const f = await setup(at('support', '&view=directory'), {clock: true});
  const {page, state} = f;
  try {
    await expect.poll(() => timers(page)).toBe(1);
    const search = page.getByLabel('Find a department');
    await search.click();
    state.hold = true;
    await page.keyboard.type('S');
    await page.clock.runFor(250);
    await expect.poll(() => state.pending.length).toBe(1);
    const prefix = state.pending.pop();
    assert.equal(prefix.url.searchParams.get('q'), 'S');

    // The debounce can expire between keystrokes, and that response can arrive before the next key.
    const response = page.waitForResponse(reply => new URL(reply.url()).search === prefix.url.search);
    state.hold = false;
    prefix.release();
    const served = await response;
    await expect(page.locator('#department-workspace')).not.toHaveAttribute('aria-busy', 'true');
    await page.keyboard.type('up');
    await page.clock.runFor(250);
    await expect.poll(() => new URL(page.url()).searchParams.get('q')).toBe('Sup');
    await expect(page.locator('.dw-directory tbody tr')).toHaveCount(1);
    await expect(search).toBeFocused();
    await expect(search).toHaveValue('Sup');
    assert.equal(served.status(), 200);
    assert.deepEqual(state.reads.map(url => new URL(url).searchParams.get('q')), ['S', 'Sup']);
    assert.equal(await timers(page), 1);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

for (const noAbort of [false, true]) {
  test(`department_workspace_competing_selections_apply_only_the_newest${noAbort ? '_without_abort' : ''}`, async () => {
    const f = await setup(at('support'), {noAbort});
    const {page, state} = f;
    try {
      await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
      state.hold = true;
      await node(page, 'sales').locator('.dw-select').click();
      await node(page, 'operations').locator('.dw-select').click();
      await expect.poll(() => state.pending.length).toBeGreaterThanOrEqual(noAbort ? 2 : 1);
      state.hold = false;
      // Complete the newer read first and the older one last.
      for (const item of [...state.pending].reverse()) item.release();
      state.pending = [];
      await expect(page.locator('.dw-inspector h2')).toHaveText('Operations');
      await page.waitForTimeout(200);
      await expect(page.locator('.dw-inspector h2')).toHaveText('Operations');
      assert.equal(new URL(page.url()).searchParams.get('department_id'), ids.operations);
      await expect(page.locator('#department-workspace')).not.toHaveAttribute('aria-busy', 'true');
      assert.deepEqual(f.errors, []);
    } finally {await f.close();}
  });
}

test('department_workspace_late_poll_after_company_change_and_cleanup', async () => {
  const f = await setup(at('support'), {clock: true});
  const {page, state} = f;
  try {
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    assert.equal(await timers(page), 1);
    state.hold = true;
    await page.clock.runFor(30000);
    await expect.poll(() => state.pending.length).toBe(1);
    const late = state.pending.pop();
    state.hold = false;
    await page.getByLabel('Show departments of').selectOption(ids.other);
    await page.locator('form:has(#dw-company)').getByRole('button', {name: 'Switch'}).click();
    await expect(page.locator('.dw-eyebrow')).toContainText('Globex');
    late.release();
    await page.clock.runFor(1000);
    await expect(page.locator('.dw-eyebrow')).toContainText('Globex');
    assert.equal(await timers(page), 1, 'the new page has its own single timer');

    // Leaving the workspace (the shell's navigation event) stops polling.
    await page.evaluate(() => document.dispatchEvent(new Event('workspace:navigation')));
    assert.equal(await timers(page), 0);
    const reads = state.reads.length;
    await page.clock.runFor(90000);
    assert.equal(state.reads.length, reads, 'no read after leaving');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

test('department_workspace_member_sees_the_restricted_state_without_menus', async () => {
  const f = await setup(`/ui/departments?company_id=${ids.company}`);
  const {page, state} = f;
  try {
    state.member = true;
    await page.reload();
    await expect(page.locator('.dw-restricted').first()).toBeVisible();
    await expect(page.locator('.dw-summary')).toHaveCount(0);
    await expect(page.locator('[popovertarget]')).toHaveCount(0);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

test('department_workspace_failed_refresh_keeps_data_and_retries_then_revocation_closes', async () => {
  const f = await setup(at('support'));
  const {page, state} = f;
  try {
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    const updated = await page.locator('[data-dw-status] time').textContent();
    state.fail = true;
    await page.getByRole('button', {name: 'Refresh', exact: true}).click();
    await expect(page.locator('[data-dw-status]')).toContainText('Could not refresh');
    await expect(page.locator('[data-dw-status]')).toContainText(`Last updated ${updated}`);
    await expect(page.getByRole('button', {name: 'Retry'})).toBeVisible();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    await expect(page.locator('.dw-summary').first()).toBeVisible();
    state.fail = false;
    await page.getByRole('button', {name: 'Retry'}).click();
    await expect(page.locator('[data-dw-status]')).toContainText('Updated');
    await expect(page.getByRole('button', {name: 'Retry'})).toBeHidden();

    state.deny = true;
    await node(page, 'sales').locator('.dw-select').click();
    await expect(page.getByRole('heading', {name: 'Department unavailable'})).toBeFocused();
    await expect(page.getByRole('link', {name: 'Return to Departments'})).toBeVisible();
    assert.equal(await timers(page), 0, 'a revoked workspace stops polling');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

test('department_workspace_response_for_another_company_is_refused_in_place', async () => {
  const f = await setup(at('support'));
  const {page, state} = f;
  try {
    await expect(page.locator('.dw-eyebrow')).toContainText('Acme');
    state.hold = true;
    await page.getByRole('button', {name: 'Refresh', exact: true}).click();
    await expect.poll(() => state.pending.length).toBe(1);
    state.hold = false;
    state.wrongCompany = true;
    state.pending.pop().release();
    await expect(page.locator('[data-dw-status]')).toContainText('Could not refresh. Retry to load current data.');
    await expect(page.locator('.dw-eyebrow')).toContainText('Acme');
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

test('department_workspace_poll_inside_the_search_debounce_keeps_the_search', async () => {
  const f = await setup(at('support', '&view=directory'), {clock: true});
  const {page, state} = f;
  try {
    await expect(page.locator('.dw-directory')).toBeVisible();
    await page.clock.runFor(29900);
    const search = page.getByLabel('Find a department');
    await search.click();
    await search.pressSequentially('Sup');
    // The 30 s poll comes due while the typed search waits for its debounce.
    await page.clock.runFor(200);
    await page.clock.runFor(300);
    await expect.poll(() => new URL(page.url()).searchParams.get('q')).toBe('Sup');
    await expect(page.locator('.dw-directory tbody tr')).toHaveCount(1);
    assert.ok(state.reads.every(read => new URL(read).searchParams.get('q') === 'Sup'), state.reads.join('\n'));
    assert.equal(await timers(page), 1);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

const detailTabs = ['Overview', 'Work', 'Members', 'Desks', 'Activity'];

test('department_workspace_detail_walk_from_map_and_directory_through_every_tab_and_back', async () => {
  const f = await setup(at('support'));
  const {page} = f;
  try {
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');
    await page.getByRole('link', {name: 'Open Support'}).click();
    await expect(page.locator('#dw-detail-title')).toHaveText('Support');
    assert.equal(new URL(page.url()).pathname, `/ui/departments/${ids.support}`);
    await expect(page.locator('.dw-summary').first()).toHaveAttribute('aria-label', 'Support work');
    for (const tab of detailTabs) {
      await page.locator('.dw-detail > .dw-tabs').getByRole('link', {name: tab, exact: true}).click();
      await expect(page.locator('.dw-detail > .dw-tabs [aria-current="page"]')).toHaveText(tab);
      await expect.poll(() => new URL(page.url()).searchParams.get('tab')).toBe(tab.toLowerCase());
      await expect(page.locator('#dw-detail-title')).toHaveText('Support');
    }
    await page.locator('.dw-detail > .dw-tabs').getByRole('link', {name: 'Work', exact: true}).click();
    await expect(page.locator('.dw-detail > .dw-tabs [aria-current="page"]')).toHaveText('Work');
    await page.getByRole('link', {name: 'Needs attention', exact: true}).click();
    await expect.poll(() => new URL(page.url()).searchParams.get('filter')).toBe('attention');
    await page.getByRole('link', {name: 'Failed', exact: true}).click();
    await expect.poll(() => new URL(page.url()).searchParams.get('filter')).toBe('failed');
    await expect(page.getByText('No runs in this view.')).toBeVisible();
    const settings = page.getByRole('button', {name: 'Settings for Support'});
    await settings.click();
    await expect(page.locator('.dw-menu:popover-open').getByRole('link', {name: 'Spend caps'})).toHaveAttribute('href', /#department-budgets$/);
    await page.keyboard.press('Escape');
    await page.getByRole('link', {name: '← Departments'}).click();
    await expect(page.locator('.dw-map')).toBeVisible();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Support');

    await page.getByRole('link', {name: 'Directory', exact: true}).click();
    await expect(page.locator('.dw-directory')).toBeVisible();
    await page.locator(`[data-dw-key="directory-${ids.support}"]`).getByRole('link', {name: 'Open Support'}).click();
    await expect(page.locator('#dw-detail-title')).toHaveText('Support');
    await page.getByRole('link', {name: '← Departments'}).click();
    await expect(page.locator('.dw-directory')).toBeVisible();
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

test('department_workspace_detail_stacks_on_narrow_screens_keeps_focus_and_closes_on_revocation', async () => {
  const f = await setup(`/ui/departments/${ids.support}?company_id=${ids.company}&tab=overview&window=today`);
  const {page, state} = f;
  try {
    await expect(page.locator('#dw-detail-title')).toHaveText('Support');
    const tab = page.locator('.dw-detail > .dw-tabs').getByRole('link', {name: 'Members', exact: true});
    await tab.focus();
    await page.getByRole('button', {name: 'Refresh', exact: true}).evaluate(button => button.click());
    await expect(page.locator('[data-dw-status]')).toContainText('Updated');
    await expect(tab).toBeFocused();

    await page.setViewportSize({width: 600, height: 900});
    const main = await page.locator('.dw-overview-main').boundingBox();
    const side = await page.locator('.dw-overview-side').boundingBox();
    assert.ok(side.y >= main.y + main.height - 1, 'About and desks stack below attention and work');
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= 600), 'no page-wide overflow');

    state.deny = true;
    await tab.click();
    await expect(page.getByRole('heading', {name: 'Department unavailable'})).toBeFocused();
    await expect(page.locator('.dw-overview')).toHaveCount(0);
    await expect(page.locator('#dw-detail-title')).toHaveCount(0);
    assert.equal(await timers(page), 0);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// Plan 04's responsive and theming evidence: the map, directory and department page at the three
// reference sizes and at 200% zoom (1600×1000 at twice the pixel ratio), in both themes. None
// overflows the page width; each field has a visible border; focus moved by Tab is always
// visibly marked. With DEPARTMENT_BROWSER_SCREENSHOTS set, each rendered page is captured there.
test('department_workspace_layouts_themes_and_focus_at_each_size', async () => {
  const shots = process.env.DEPARTMENT_BROWSER_SCREENSHOTS;
  if (shots) mkdirSync(shots, {recursive: true});
  const sizes = [
    ['1600x1000', {width: 1600, height: 1000}],
    ['1024x768', {width: 1024, height: 768}],
    ['390x844', {width: 390, height: 844}],
    ['zoom200', {width: 800, height: 500}],
  ];
  for (const scheme of ['light', 'dark']) {
    for (const [size, viewport] of sizes) {
      const f = await setup(at('support'), {viewport, colorScheme: scheme});
      const {page} = f;
      try {
        const origin = new URL(page.url()).origin;
        const detail = await page.locator('.dw-open').getAttribute('href');
        for (const [view, path, ready] of [
          ['map', at('support'), '.dw-map'],
          ['directory', at('support', '&view=directory'), '.dw-directory'],
          ['detail', detail, '#dw-detail-title'],
        ]) {
          const label = `${view} ${size} ${scheme}`;
          await page.goto(origin + path);
          await expect(page.locator(ready)).toBeVisible();
          assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), scheme, label);
          assert.ok(
            await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
            `${label}: no page-wide overflow`,
          );
          const field = await page.locator('#dw-window').evaluate(select => {
            const style = getComputedStyle(select);
            return {width: parseFloat(style.borderTopWidth), border: style.borderTopColor, background: style.backgroundColor};
          });
          assert.ok(field.width > 0 && field.border !== field.background, `${label}: the period field is outlined ${JSON.stringify(field)}`);
          // Captured before Tab moves focus, which opens the shell's account menu.
          if (shots) await page.screenshot({path: join(shots, `${view}-${size}-${scheme}.png`)});
          for (let step = 0; step < 6; step += 1) {
            await page.keyboard.press('Tab');
            const focus = await page.evaluate(() => {
              const element = document.activeElement;
              if (!element || element === document.body) return null;
              const style = getComputedStyle(element);
              return {
                name: `${element.tagName} ${element.className}`.trim(),
                marked: (style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0) || style.boxShadow !== 'none',
              };
            });
            if (focus) assert.ok(focus.marked, `${label}: focus on ${focus.name} is visible`);
          }
        }
        assert.deepEqual(f.errors, []);
      } finally {await f.close();}
    }
  }
});

// With live work, the counts agree from the company summary to the inspector and the department
// page, attention items offer Review, and the desktop captures show it.
test('department_workspace_live_work_agrees_and_is_captured_at_desktop_sizes', async () => {
  const shots = process.env.DEPARTMENT_BROWSER_SCREENSHOTS;
  if (shots) mkdirSync(shots, {recursive: true});
  const map = `/ui/departments?company_id=${liveIds.company}&department_id=${liveIds.ops}`;
  const count = (page, scope, kind) => page.locator(`${scope} .dw-metric.${kind} strong`).first().textContent();
  for (const scheme of ['light', 'dark']) {
    for (const [size, viewport] of [['1600x1000', {width: 1600, height: 1000}], ['1024x768', {width: 1024, height: 768}]]) {
      for (const [view, path] of [
        ['map', map],
        ['directory', `${map}&view=directory`],
        ['detail', `/ui/departments/${liveIds.ops}?company_id=${liveIds.company}&tab=overview`],
      ]) {
        const label = `live ${view} ${size} ${scheme}`;
        const f = await setup(path, {viewport, colorScheme: scheme, live: true});
        const {page} = f;
        try {
          if (view === 'detail') {
            await expect(page.locator('#dw-detail-title')).toHaveText('Ops');
            assert.deepEqual(
              [await count(page, '[data-dw-key="summary"]', 'running'), await count(page, '[data-dw-key="summary"]', 'attention')],
              ['1', '2'], label);
            await expect(page.locator('.dw-attention-list').first().getByRole('link', {name: /^Review/})).toHaveCount(2);
            await expect(page.locator('.dw-work-list li')).toHaveCount(2);
          } else {
            await expect(page.locator('.dw-inspector h2')).toHaveText('Ops');
            assert.deepEqual(
              [await count(page, '[data-dw-key="summary"]', 'running'), await count(page, '[data-dw-key="summary"]', 'attention')],
              ['2', '3'], `${label}: the company summary`);
            assert.deepEqual(
              [await count(page, '.dw-inspector', 'running'), await count(page, '.dw-inspector', 'attention')],
              ['1', '2'], `${label}: the inspector`);
            await expect(page.locator('.dw-inspector').getByRole('link', {name: /^Review/})).toHaveCount(2);
          }
          if (view === 'map') {
            await expect(page.locator(`[data-dw-node="${liveIds.ops}"]`)).toContainText('2 attention');
            await expect(page.locator(`[data-dw-node="${liveIds.tier2}"]`)).toContainText('AI · Lead');
          }
          assert.ok(
            await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
            `${label}: no page-wide overflow`,
          );
          if (shots) await page.screenshot({path: join(shots, `live-${view}-${size}-${scheme}.png`)});
          assert.deepEqual(f.errors, []);
        } finally {await f.close();}
      }
    }
  }
});

// With reduced motion requested, nothing in the workspace animates or smooth-scrolls.
test('department_workspace_reduced_motion_turns_off_transitions', async () => {
  const f = await setup(at('support'), {reducedMotion: 'reduce'});
  const {page} = f;
  try {
    await expect(page.locator('.dw-map')).toBeVisible();
    const moving = await page.evaluate(() => [...document.querySelectorAll('.dw-workspace *')]
      .map(element => getComputedStyle(element))
      .filter(style => style.scrollBehavior === 'smooth' || style.transitionDuration.split(',').some(value => parseFloat(value) > 0))
      .length);
    assert.equal(moving, 0);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// Building view (`plan/building-3d/02`): proves static + rigged Polyfork GLBs load and draw under
// unchanged CSP, Map loads zero building assets, `scene-kit.js` is fingerprinted, Far/Tower shows
// upper storeys while Middle/Near hides them, slow drag pans without picking, `pointercancel`
// cancels without picking, real 3D canvas clicks pick desks/seats and highlight all seats, refresh
// keeps camera and full selection, lift + Back restore floors, and leaving Building stops the loop.
test('building_view_csp_models_navigation_lift_selection_and_refresh', async () => {
  const f = await setup(`/ui/departments?company_id=${ids.tower}&view=map`);
  const {page} = f;
  const buildingState = () => page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
  try {
    // Map view loads zero three.js or .glb building assets (`02A.1`, `02A.3`).
    await expect(page.locator('.dw-map')).toBeVisible();
    assert.deepEqual(f.state.buildingAssets, [], 'Map view must load no building assets');

    // Switch to Building view via tab.
    await page.getByRole('link', {name: 'Building', exact: true}).click();
    await expect(page.locator('[data-dw-building]')).toBeVisible();
    await expect.poll(async () => (await buildingState()).mounted).toBe(true);
    await expect.poll(async () => (await buildingState()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);

    // building-view.js, scene-kit.js, and layout.js carry the same content fingerprint.
    const viewReq = f.state.buildingAssets.find(u => u.startsWith('/assets/building/building-view.js?v='));
    const kitReq = f.state.buildingAssets.find(u => u.startsWith('/assets/building/scene-kit.js?v='));
    const layoutReq = f.state.buildingAssets.find(u => u.startsWith('/assets/building/layout.js?v='));
    assert.ok(viewReq, 'building-view.js requested with ?v= fingerprint');
    assert.ok(kitReq, 'scene-kit.js requested with ?v= fingerprint');
    assert.ok(layoutReq, 'layout.js requested with ?v= fingerprint');
    assert.equal(new URL(kitReq, 'http://127.0.0.1').search, new URL(viewReq, 'http://127.0.0.1').search);
    assert.equal(new URL(layoutReq, 'http://127.0.0.1').search, new URL(viewReq, 'http://127.0.0.1').search);

    const mounted = await buildingState();
    assert.equal(mounted.webgl, true, 'WebGL mounted');
    assert.equal(mounted.scene_builds, 1, 'incremental model loading uses one build for unchanged structure');
    assert.equal(await page.locator('[data-dw-building]').getAttribute('data-dw-building-state'), null, 'no per-frame JSON state attribute in DOM');
    assert.equal(mounted.models_loaded.static, true, 'static GLB (desk) loaded under unchanged CSP');
    assert.equal(mounted.models_loaded.rigged, true, 'rigged GLB (robot) loaded under unchanged CSP');
    assert.equal(mounted.open_floor, 0, 'root selection from Map opens Lobby (floor 0)');
    assert.deepEqual(await page.evaluate(() => window.__cspViolations), [], 'zero CSP violations');

    // Open floor 1 via the lift to verify all 8 offices on floor 1, grouping, seats count, and cutaway.
    await page.locator('.dw-building-lift-link', {hasText: 'F1'}).click();
    await expect.poll(async () => (await buildingState()).open_floor).toBe(1);
    const floor1 = await buildingState();
    assert.equal(floor1.offices.length, 8);
    assert.equal(floor1.floor_count, 3);
    assert.equal(floor1.upper_storeys_visible, false, 'middle zoom hides upper storeys above open_floor');
    assert.equal(floor1.visible_storeys, 2, 'middle zoom shows floors 0..1 only');
    // Grouping (`04A`): Suite 1's sub-departments sit beside Suite 1 on floor 1, shifting later offices up.
    assert.deepEqual(
      floor1.offices.slice(0, 3),
      [ids.tower_suite1, ids.tower_suite1_deep, ids.tower_suite1_restricted],
      'sub-departments grouped beside their parent on floor 1'
    );
    // Seats (`04A`): one agent bound to two desks counts as 1 agent and 2 seats.
    await expect(page.locator('.dw-building-header')).toContainText('1 agent · 2 seats');
    const floor1Doc = await page.locator('#dw-building-data').evaluate(el => JSON.parse(el.textContent));
    assert.equal(floor1Doc.floor.agents, 1);
    assert.equal(floor1Doc.floor.seats, 2);

    // Optional 3-zoom screenshot evidence (`plan/building-3d/04A`).
    const buildingShots = process.env.BUILDING_SCREENSHOTS;
    if (buildingShots) {
      mkdirSync(buildingShots, {recursive: true});
      await page.waitForTimeout(200);
      await page.screenshot({path: join(buildingShots, 'building-middle.png')});
    }

    // Slow drag (2px increments > 4px total) pans camera without firing a pick (`02B.1`).
    const canvas = page.locator('.dw-building-canvas');
    const box = await canvas.boundingBox();
    assert.ok(box && box.width > 100 && box.height > 100);
    const beforeCam = (await buildingState()).camera;
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    for (let i = 1; i <= 15; i++) {
      await page.mouse.move(cx + i * 2, cy + i * 2);
    }
    await page.mouse.up();
    const afterDrag = (await buildingState()).camera;
    assert.notDeepEqual([afterDrag.x, afterDrag.z], [beforeCam.x, beforeCam.z], 'slow drag pans camera');
    assert.ok(Math.abs(afterDrag.x) <= 16 && Math.abs(afterDrag.z) <= 12, 'pan stays within bounds');

    // pointercancel never fires a pick.
    await page.evaluate(() => {
      const el = document.querySelector('.dw-building-canvas');
      const r = el.getBoundingClientRect();
      el.dispatchEvent(new PointerEvent('pointerdown', {pointerId: 99, pointerType: 'mouse', button: 0, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, bubbles: true}));
      window.dispatchEvent(new PointerEvent('pointercancel', {pointerId: 99, pointerType: 'mouse', button: 0, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, bubbles: true}));
    });
    assert.equal((await buildingState()).selection.desk_id, null, 'pointercancel does not pick');

    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    const zoomedIn = await buildingState();
    assert.ok(zoomedIn.camera.distance < beforeCam.distance && zoomedIn.camera.distance >= 10);
    assert.equal(zoomedIn.camera_range, 'near');
    assert.equal(zoomedIn.upper_storeys_visible, false, 'near zoom keeps upper storeys hidden');
    if (buildingShots) {
      await page.waitForTimeout(200);
      await page.screenshot({path: join(buildingShots, 'building-near.png')});
    }

    // Zooming out to Far ("Tower") shows all storeys including upper storeys (`02B.2`).
    for (let i = 0; i < 12; i++) await page.getByRole('button', {name: 'Zoom out', exact: true}).click();
    const zoomedOut = await buildingState();
    assert.equal(zoomedOut.camera.distance, 66, 'zoom out clamped to max');
    assert.equal(zoomedOut.camera_range, 'far');
    assert.equal(zoomedOut.tower_mode, true);
    assert.equal(zoomedOut.upper_storeys_visible, true, 'far zoom shows upper storeys');
    assert.equal(zoomedOut.visible_storeys, 3, 'far zoom displays all floor_count storeys');
    if (buildingShots) {
      await page.waitForTimeout(200);
      await page.screenshot({path: join(buildingShots, 'building-far.png')});
    }

    await page.getByRole('button', {name: 'Fit', exact: true}).click();
    const fitted = await buildingState();
    assert.equal(fitted.camera_range, 'middle');
    assert.equal(fitted.tower_mode, false);
    assert.equal(fitted.upper_storeys_visible, false, 'Fit returns to cutaway open floor');
    assert.equal(fitted.floor_interior_visible, true, 'Fit restores open-floor interior');
    for (const corner of fitted.floor_corners_screen) {
      assert.ok(corner && corner[0] >= 0 && corner[0] <= 1 && corner[1] >= 0 && corner[1] <= 1, `fitted floor corner in viewport: ${corner}`);
    }

    // Real 3D canvas raycast click on Suite 2's readable desk selects desk + loads inspector (`02B.4`).
    const suite2DeskScreen = fitted.desks[ids.tower_suite2_desk]?.screen;
    assert.ok(suite2DeskScreen, 'Suite 2 desk has projected 3D screen coordinates');
    await page.mouse.click(box.x + suite2DeskScreen[0] * box.width, box.y + suite2DeskScreen[1] * box.height);
    await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 2');
    const afterDeskPick = await buildingState();
    assert.equal(afterDeskPick.selection.desk_id, ids.tower_suite2_desk, '3D click selected readable desk');
    assert.equal(afterDeskPick.selection.department_id, ids.tower_suite2);

    // Real 3D canvas raycast click on shared agent's seat in Suite 1 highlights both seats + loads Suite 1 (`02B.4`).
    const seatKey = `${ids.tower_suite1_desk}:${ids.tower_shared_agent}`;
    const seatScreen = afterDeskPick.seat_points[seatKey];
    assert.ok(seatScreen, 'shared agent seat has projected 3D screen coordinates');
    await page.mouse.click(box.x + seatScreen[0] * box.width, box.y + seatScreen[1] * box.height);
    await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 1');
    const withAgent = await buildingState();
    assert.equal(withAgent.selection.agent_id, ids.tower_shared_agent);
    assert.equal(withAgent.selection.desk_id, ids.tower_suite1_desk);
    assert.equal(withAgent.selection.highlighted_seats, 2, 'shared agent highlights both seats');
    await expect(page.locator('.dw-building-seat.selected')).toHaveCount(2);

    // Zoom before refresh, then refresh and prove camera + full selection (dept, desk, agent, seats) survive (`02B.5`).
    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    const preRefresh = await buildingState();
    await page.evaluate(() => document.querySelector('[data-dw-refresh]').click());
    await expect(page.locator('[data-dw-status]')).toContainText('Updated');
    const postRefresh = await buildingState();
    assert.deepEqual(postRefresh.camera, preRefresh.camera, 'refresh preserves camera');
    assert.equal(postRefresh.selection.department_id, ids.tower_suite1, 'refresh preserves department selection');
    assert.equal(postRefresh.selection.desk_id, ids.tower_suite1_desk, 'refresh preserves desk selection');
    assert.equal(postRefresh.selection.agent_id, ids.tower_shared_agent, 'refresh preserves agent selection');
    assert.equal(postRefresh.selection.highlighted_seats, 2, 'refresh preserves highlighted seats');
    await expect(page.locator('.dw-building-seat.selected')).toHaveCount(2);

    // Lift changes floor and URL (clearing desk/agent selection); Back AND Forward restore floor (`02B.3`, `04A`).
    await page.locator('.dw-building-lift-link', {hasText: 'F2'}).click();
    await expect.poll(() => new URL(page.url()).searchParams.get('floor')).toBe('2');
    await expect.poll(async () => (await buildingState()).open_floor).toBe(2);
    const onFloor2 = await buildingState();
    assert.ok(onFloor2.offices.includes(ids.tower_suite9), '9th office shifted up onto floor 2');
    assert.equal(onFloor2.selection.desk_id, null, 'floor switch clears desk selection');
    assert.equal(onFloor2.selection.agent_id, null, 'floor switch clears agent selection');
    await page.goBack();
    await expect.poll(() => new URL(page.url()).searchParams.get('floor')).toBe('1');
    await expect.poll(async () => (await buildingState()).open_floor).toBe(1);
    await page.goForward();
    await expect.poll(() => new URL(page.url()).searchParams.get('floor')).toBe('2');
    await expect.poll(async () => (await buildingState()).open_floor).toBe(2);
    await page.goBack();
    await expect.poll(async () => (await buildingState()).open_floor).toBe(1);

    // Leaving Building view stops the render loop and releases the canvas (`02B.6`).
    await page.getByRole('link', {name: 'Map', exact: true}).click();
    await expect(page.locator('.dw-map')).toBeVisible();
    await expect(page.locator('.dw-building-canvas')).toHaveCount(0);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// Unreadable desks have no link and WebGL-disabled shows the working list fallback (`02C.1`–`02C.2`).
test('building_view_unreadable_desk_and_webgl_fallback', async () => {
  const f = await setup(`/ui/departments?company_id=${ids.tower}&view=building&floor=1`, {
    disableWebGL: true,
    towerRestricted: true,
  });
  const {page} = f;
  try {
    await expect(page.locator('[data-dw-building-fallback]')).toBeVisible();
    await expect(page.locator('[data-dw-building-fallback]')).toContainText('3D view is unavailable');
    await expect(page.locator(`[data-dw-unreadable-desk="${ids.tower_restricted_desk}"]`)).toBeVisible();
    await expect(page.locator(`a[href*="${ids.tower_restricted_desk}"]`)).toHaveCount(0);
    await expect(page.locator(`a[href*="${ids.tower_suite1_desk}"]`)).toHaveCount(1);
    const st = await page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
    assert.equal(st.webgl, false);
    // Live `floor` SSE events update the visible floor list and lift nav even with WebGL disabled.
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    const fallbackDoc = await page.locator('#dw-building-data').evaluate(el => JSON.parse(el.textContent));
    const suite1Desk = fallbackDoc.floor.units.flatMap(u => u.desks).find(d => d.id === ids.tower_suite1_desk);
    suite1Desk.work = {open_total: 1, queued: 0, working: 1, awaiting_review: 0, needs_attention: 0, origin_desks: []};
    fallbackDoc.building.floors.find(fl => fl.index === 1).working_agents = 1;
    f.pushSse('floor', fallbackDoc);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('1 active');
    await expect(page.locator('[data-dw-lift-work="1"]')).toHaveText('1 working');
    // Fallback list links work cleanly with WebGL disabled (`04A` Fallback).
    const readableLink = page.locator(`a[href*="${ids.tower_suite1_desk}"]`);
    assert.ok((await readableLink.getAttribute('href')).includes(`/ui?company_id=${ids.tower}`));
    await page.locator(`[data-dw-building-office-select="${ids.tower_suite1}"]`).click();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 1');
    assert.deepEqual(await page.evaluate(() => window.__cspViolations), []);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}

  // Growth (`04A`): Acme (4 departments) has 1 office floor (L + F1); plain member sees offices and no work (`04A` Authority).
  const acme = await setup(`/ui/departments?company_id=${ids.company}&view=building&floor=1`);
  try {
    await expect(acme.page.locator('.dw-building-lift-link')).toHaveCount(2);
    await expect(acme.page.locator('.dw-building-lift-link', {hasText: 'F1'})).toBeVisible();
    await expect(acme.page.locator('.dw-building-lift-link', {hasText: 'F2'})).toHaveCount(0);
    assert.deepEqual(acme.errors, []);
  } finally {await acme.close();}

  const member = await setup(`/ui/departments?company_id=${ids.company}&view=building&floor=1`, {
    memberBuilding: true,
    disableWebGL: true,
  });
  try {
    await expect(member.page.locator('[data-dw-building]')).toBeVisible();
    await expect.poll(async () => (await buildingStateOf(member.page)).mounted).toBe(true);
    await expect(member.page.locator('[data-dw-building-fallback]')).toBeVisible();
    const st = await buildingStateOf(member.page);
    assert.equal(st.webgl, false);
    assert.ok(st.offices.length >= 1, 'plain member sees their offices');
    for (const desk of Object.values(st.desks)) {
      assert.equal(desk.open_total, null, 'plain member sees no desk work');
      assert.deepEqual(desk.active_seats, [], 'plain member sees no active seats');
    }
    await expect(member.page.locator('.dw-building-work')).toHaveCount(0);
    assert.deepEqual(member.errors, []);
  } finally {await member.close();}
});

// WebGL with `prefers-reduced-motion: reduce`: models load & render without animation ticks,
// unreadable desks are refused on 3D canvas clicks, and Far/Tower storey lights reflect `open_work`.
test('building_view_webgl_reduced_motion_unreadable_3d_pick_and_storey_open_work', async () => {
  // 1. Restricted viewer with WebGL + reduced motion: unreadable desk refused in 3D, zero mixer ticks.
  const f = await setup(`/ui/departments?company_id=${ids.tower}&view=building&floor=1`, {
    reducedMotion: 'reduce',
    towerRestricted: true,
  });
  const {page} = f;
  const buildingState = () => page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
  try {
    await expect.poll(async () => (await buildingState()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    const initial = await buildingState();
    assert.equal(initial.webgl, true, 'WebGL active under reduced motion');
    assert.equal(initial.reduced_motion, true);
    assert.equal(initial.moving_figures, 0);
    assert.ok(initial.render_count >= 1, 'initial 3D frame rendered');

    // Wait briefly and verify animation mixers never tick under reduced motion.
    await page.waitForTimeout(250);
    const afterWait = await buildingState();
    assert.equal(afterWait.mixer_ticks, 0, 'mixers stay frozen under reduced motion');

    // Clicking the unreadable desk directly on the 3D canvas must be refused (`02B.4`).
    const canvas = page.locator('.dw-building-canvas');
    const box = await canvas.boundingBox();
    const unreadableScreen = afterWait.desks[ids.tower_restricted_desk]?.screen;
    assert.ok(unreadableScreen, 'unreadable desk is drawn in 3D');
    await page.mouse.click(box.x + unreadableScreen[0] * box.width, box.y + unreadableScreen[1] * box.height);
    const afterBadPick = await buildingState();
    assert.equal(afterBadPick.selection.desk_id, null, '3D click on unreadable desk is refused');

    // Zooming still renders cleanly under reduced motion without advancing mixers.
    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    await expect.poll(async () => (await buildingState()).render_count).toBeGreaterThan(afterWait.render_count);
    assert.equal((await buildingState()).mixer_ticks, 0);
    assert.deepEqual(await page.evaluate(() => window.__cspViolations), []);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}

  // 2. Live fixture on floor 0 (Lobby): floor 1 has open work, so Far ("Tower") lights floor 1 windows.
  const live = await setup(`/ui/departments?company_id=${liveIds.company}&department_id=${liveIds.ops}&view=building&floor=0`, {
    live: true,
    reducedMotion: 'reduce',
  });
  const liveState = () => live.page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
  try {
    await expect.poll(async () => (await liveState()).mounted).toBe(true);
    for (let i = 0; i < 12; i++) await live.page.getByRole('button', {name: 'Zoom out', exact: true}).click();
    const tower = await liveState();
    assert.equal(tower.tower_mode, true);
    assert.equal(tower.upper_storeys_visible, true);
    assert.equal(tower.visible_storeys, tower.floor_count);
    assert.ok((tower.storey_lit_windows['1'] ?? 0) > 0, 'floor 1 open_work lights its tower storey windows');
    assert.deepEqual(live.errors, []);
  } finally {await live.close();}
});

// Live SSE events (`plan/building-3d/03`): `desk` flips only that desk/seat and spawns errands
// capped at MOVING_FIGURE_LIMIT (40), `floor` keeps camera and selection, and stream drop/recovery
// drives the shell's `#live-update-status` banner.
test('building_view_live_sse_desk_and_floor_events_cap_and_recovery', async () => {
  const f = await setup(`/ui/departments?company_id=${ids.tower}&view=building&floor=1`);
  const {page} = f;
  const buildingState = () => page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
  try {
    await expect(page.locator('.dw-building-legend')).toContainText('at work on this desk');
    await expect.poll(async () => (await buildingState()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    assert.ok(f.state.sseUrls[0].includes(`company_id=${ids.tower}`) && f.state.sseUrls[0].includes('floor=1'));

    const before = await buildingState();
    assert.equal(before.desks[ids.tower_suite1_desk].open_total, 0);
    assert.equal(before.desks[ids.tower_suite2_desk].open_total, 0);

    // 1. Injected `desk` event flips Suite 1 desk + shared agent seat and leaves Suite 2 untouched.
    f.pushSse('desk', {
      floor: 1,
      desk_id: ids.tower_suite1_desk,
      work: {open_total: 1, queued: 0, working: 1, awaiting_review: 0, needs_attention: 0, origin_desks: [ids.tower_suite2_desk]},
      active_agents: [ids.tower_shared_agent],
      floor_open_work: 1,
      floor_working_agents: 1,
    });
    await expect.poll(async () => (await buildingState()).desks[ids.tower_suite1_desk].working).toBe(1);
    const afterDesk = await buildingState();
    assert.deepEqual(afterDesk.desks[ids.tower_suite1_desk].active_seats, [ids.tower_shared_agent]);
    assert.equal(afterDesk.desks[ids.tower_suite2_desk].open_total, 0, 'other desk untouched');
    assert.deepEqual(afterDesk.desks[ids.tower_suite2_desk].active_seats, [], 'other desk seats untouched');
    assert.ok(afterDesk.errand_count >= 1, 'errand spawned for work gained from origin desk');
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-seat.active`)).toHaveCount(1);

    // 1b. Finishing the run clears desk light/badge and seat active state without a reload (`04A` Live).
    f.pushSse('desk', {
      floor: 1,
      desk_id: ids.tower_suite1_desk,
      work: {open_total: 0, queued: 0, working: 0, awaiting_review: 0, needs_attention: 0, origin_desks: []},
      active_agents: [],
      floor_open_work: 0,
      floor_working_agents: 0,
    });
    await expect.poll(async () => (await buildingState()).desks[ids.tower_suite1_desk].open_total).toBe(0);
    const afterFinish = await buildingState();
    assert.deepEqual(afterFinish.desks[ids.tower_suite1_desk].active_seats, [], 'finishing run clears active seat');
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work`)).toHaveCount(0);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-seat.active`)).toHaveCount(0);

    // 2. Burst of 50 errand triggers respects MOVING_FIGURE_LIMIT (40).
    for (let i = 2; i <= 52; i++) {
      f.pushSse('desk', {
        floor: 1,
        desk_id: ids.tower_suite1_desk,
        work: {open_total: i, queued: 0, working: i, awaiting_review: 0, needs_attention: 0, origin_desks: [ids.tower_suite2_desk]},
        active_agents: [ids.tower_shared_agent],
        floor_open_work: i,
        floor_working_agents: 1,
      });
    }
    await expect.poll(async () => (await buildingState()).desks[ids.tower_suite1_desk].working).toBe(52);
    const crowded = await buildingState();
    assert.ok(crowded.moving_figures <= 40, `moving_figures (${crowded.moving_figures}) must stay <= 40`);

    // 3. Injected `floor` event replaces floor while preserving camera and selection.
    await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    const box = await page.locator('.dw-building-canvas').boundingBox();
    const deskScreen = (await buildingState()).desks[ids.tower_suite1_desk].screen;
    await page.mouse.click(box.x + deskScreen[0] * box.width, box.y + deskScreen[1] * box.height);
    const preFloor = await buildingState();
    assert.equal(preFloor.selection.desk_id, ids.tower_suite1_desk);

    const floorDoc = await page.locator('#dw-building-data').evaluate(el => JSON.parse(el.textContent));
    floorDoc.floor.units[0].desks[0].work = {open_total: 2, queued: 1, working: 1, awaiting_review: 0, needs_attention: 0, origin_desks: []};
    floorDoc.floor.units[0].desks[0].seats[0].active = true;
    floorDoc.building.floors.find(fl => fl.index === 1).working_agents = 1;
    f.pushSse('floor', floorDoc);
    await expect.poll(async () => (await buildingState()).desks[ids.tower_suite1_desk].queued).toBe(1);
    const postFloor = await buildingState();
    assert.deepEqual(postFloor.camera, preFloor.camera, 'floor event preserves camera');
    assert.equal(postFloor.selection.desk_id, preFloor.selection.desk_id, 'floor event preserves desk selection');
    assert.equal(postFloor.selection.department_id, preFloor.selection.department_id, 'floor event preserves department selection');
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('2 active');
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-seat.active`)).toHaveCount(1);
    await expect(page.locator('[data-dw-lift-work="1"]')).toHaveText('1 working');

    // 3b. Revocation `floor` event (`work: null`, `active: null`, `working_agents: null`) clears
    // all visible floor-list badges, active seat labels, and lift counts (`03B` / revocation DOM sync).
    const revokedDoc = structuredClone(floorDoc);
    revokedDoc.floor.units[0].desks[0].work = null;
    revokedDoc.floor.units[0].desks[0].seats[0].active = null;
    revokedDoc.building.floors.find(fl => fl.index === 1).working_agents = null;
    f.pushSse('floor', revokedDoc);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work`)).toHaveCount(0);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-seat.active`)).toHaveCount(0);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-seat`).first()).not.toContainText('at work');
    await expect(page.locator('[data-dw-lift-work="1"]')).toHaveCount(0);

    // 4. Stream drop shows "Live updates paused" and reconnect restores it (`03A`, `04A` recovery).
    f.dropSse();
    await expect(page.locator('#live-update-status')).toBeVisible({timeout: 4000});
    await expect(page.locator('#live-update-status')).toContainText('Live updates paused');
    f.state.sseDrop = false;
    await expect(page.locator('#live-update-status')).toContainText('Live updates restored.', {timeout: 8000});

    // 5. Switching floor via lift reconnects SSE to the new floor URL (`03A.1`).
    await page.locator('.dw-building-lift-link', {hasText: 'F2'}).click();
    await expect.poll(async () => (await buildingState()).open_floor).toBe(2);
    await expect.poll(() => f.state.sseUrls.some(u => u.includes('floor=2'))).toBe(true);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// With `prefers-reduced-motion: reduce`, no figure position changes over time and an errand
// flashes the receiving desk's mark instead of moving a figure (`03C.6`).
test('building_view_reduced_motion_freezes_figure_positions_and_flashes_errand', async () => {
  const f = await setup(`/ui/departments?company_id=${ids.tower}&view=building&floor=1`, {
    reducedMotion: 'reduce',
  });
  const {page} = f;
  const buildingState = () => page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
  try {
    await expect.poll(async () => (await buildingState()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    const before = await buildingState();
    assert.equal(before.reduced_motion, true);
    assert.equal(before.moving_figures, 0);

    // Send a work-gaining desk event -> flashes errand mark, spawns zero moving figures.
    f.pushSse('desk', {
      floor: 1,
      desk_id: ids.tower_suite1_desk,
      work: {open_total: 1, queued: 0, working: 1, awaiting_review: 0, needs_attention: 0, origin_desks: [ids.tower_suite2_desk]},
      active_agents: [ids.tower_shared_agent],
      floor_open_work: 1,
      floor_working_agents: 1,
    });
    await expect.poll(async () => (await buildingState()).errand_flashes).toBe(1);
    await page.waitForTimeout(300);
    const after = await buildingState();
    assert.equal(after.moving_figures, 0, 'zero moving figures under reduced motion');
    assert.equal(after.mixer_ticks, 0, 'zero mixer ticks under reduced motion');
    assert.deepEqual(after.figure_positions, before.figure_positions, 'no figure position changes over time under reduced motion');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// ---- One owner for each piece of state (`plan/building-3d/05B`, gate `B3D-P05-G1` D2) ----

// `plan/building-3d/05` K-2: the browser's structure key is the server's, byte for byte, on the
// documents the export wrote (`department_workspace_export_browser_fixtures`). A missing fixture
// fails here: `read` throws.
test('building_structure_key_matches_the_server_byte_for_byte', async () => {
  const {structureKey} = await import('../../assets/building/building-view.js');
  const cases = JSON.parse(read('building-structure-key.json'));
  assert.ok(cases.length >= 3, 'the export wrote its documents');
  const desks = cases.flatMap(({projection}) => projection.floor.units.flatMap(unit => unit.desks));
  assert.ok(desks.some(desk => desk.work?.open_total > 0 && desk.work.origin_desks.length > 0
      && desk.seats.some(seat => seat.active === true)),
    'one document carries non-zero work, origin desks and an active seat');
  for (const {name, projection, key} of cases) {
    assert.equal(structureKey(projection), key, `${name}: the same bytes as the server's key`);
  }
});

const towerFloor1 = () => `/ui/departments?company_id=${ids.tower}&view=building&floor=1`;
const buildingStateOf = page => page.locator('[data-dw-building]').evaluate(el => el.getBuildingDiagnostics?.() ?? {});
const pageDoc = page => page.locator('#dw-building-data').evaluate(el => JSON.parse(el.textContent));
const work = (fields = {}) => ({queued: 0, working: 0, awaiting_review: 0, needs_attention: 0, waiting: 0, open_total: 0, origin_desks: [], ...fields});
const deskOf = (doc, deskId) => doc.floor.units.flatMap(unit => unit.desks).find(desk => desk.id === deskId);
const setDeskWork = (doc, deskId, fields, active = []) => {
  const desk = deskOf(doc, deskId);
  desk.work = work(fields);
  for (const seat of desk.seats) seat.active = active.includes(seat.agent_id);
  return doc;
};
// The page's embedded document, changed by `mutate`, as the server would embed it.
const withDoc = (html, mutate) => html.replace(
  /(<script type="application\/json" id="dw-building-data">)([\s\S]*?)(<\/script>)/,
  (_, open, json, close) => {
    const doc = JSON.parse(json);
    mutate(doc);
    return open + JSON.stringify(doc).replace(/</g, '\\u003c') + close;
  });
const addPerson = doc => {
  doc.floor.units[0].people.push({
    principal_id: '00000000-0000-4000-8000-0000000000aa', kind: 'person', name: 'New Person', avatar: null, agent_id: null,
  });
  return doc;
};
const deskEvent = (deskId, fields, active, floorOpen, floorWorking) => ({
  floor: 1, desk_id: deskId, work: work(fields), active_agents: active,
  floor_open_work: floorOpen, floor_working_agents: floorWorking,
});
const refresh = page => page.evaluate(() => document.querySelector('[data-dw-refresh]').click());

// The tower's floor 1, its models loaded and its stream live.
async function liveBuilding(options = {}) {
  const f = await setup(towerFloor1(), options);
  const state = () => buildingStateOf(f.page);
  try {
    await expect.poll(async () => (await state()).mounted).toBe(true);
    // A late model load rebuilds the scene: let it finish before anything counts builds.
    await expect.poll(async () => (await state()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    const doc = await pageDoc(f.page);
    f.pushSse('floor', doc);
    await expect.poll(async () => (await state()).live).toBe(true);
    return {f, state, doc};
  } catch (error) {
    await f.close();
    throw error;
  }
}

// B-a: a page update with older work, while live, changes only the selection; the desk and seat
// keep what the `desk` event set, in state and in the re-synced list and lift.
test('building_view_live_stream_keeps_its_work_against_an_older_page', async () => {
  const {f, state} = await liveBuilding();
  const {page} = f;
  try {
    const before = await state();
    const sseUrls = f.state.sseUrls.length;
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: 1, open_total: 1}, [ids.tower_shared_agent], 1, 1));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(1);
    const reads = f.state.reads.length;
    await refresh(page);
    await expect.poll(() => f.state.reads.length).toBe(reads + 1);
    const deskItem = page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"]`);
    await expect(deskItem.locator('.dw-building-work.working')).toHaveText('1 active');
    await expect(deskItem.locator('.dw-building-seat.active')).toHaveCount(1);
    await expect(page.locator('[data-dw-lift-work="1"]')).toHaveText('1 working');
    const after = await state();
    assert.equal(after.desks[ids.tower_suite1_desk].working, 1, 'the event set the desk; the page did not undo it');
    assert.deepEqual(after.desks[ids.tower_suite1_desk].active_seats, [ids.tower_shared_agent]);
    assert.equal(after.scene_builds, before.scene_builds, 'no rebuild');
    assert.equal(after.live, true);
    assert.equal(f.state.sseUrls.length, sseUrls, 'no new stream connection');
    await page.waitForTimeout(500);
    assert.equal(f.state.reads.length, reads + 1, 'no further region request');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-b: a page update before the first frame is adopted; the first frame's desk state then wins.
test('building_view_adopts_a_page_before_the_first_frame_then_the_frame_wins', async () => {
  const f = await setup(towerFloor1());
  const {page} = f;
  const state = () => buildingStateOf(page);
  try {
    await expect.poll(async () => (await state()).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    assert.equal((await state()).live, false, 'no frame yet');
    f.state.rewrite = html => withDoc(html, doc => setDeskWork(doc, ids.tower_suite1_desk, {working: 3, open_total: 3}, [ids.tower_shared_agent]));
    await refresh(page);
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(3);
    const frame = setDeskWork(await pageDoc(page), ids.tower_suite1_desk, {working: 5, open_total: 5}, [ids.tower_shared_agent]);
    f.pushSse('floor', frame);
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(5);
    assert.equal((await state()).live, true);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-c: after the stream errors, Refresh adopts the page's desk state.
test('building_view_adopts_the_page_after_a_stream_error', async () => {
  const {f, state} = await liveBuilding();
  const {page} = f;
  try {
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: 1, open_total: 1}, [ids.tower_shared_agent], 1, 1));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(1);
    f.dropSse();
    await expect.poll(async () => (await state()).live).toBe(false);
    f.state.sseDrop = false;
    f.state.rewrite = html => withDoc(html, doc => setDeskWork(doc, ids.tower_suite1_desk, {working: 7, open_total: 7}, [ids.tower_shared_agent]));
    await refresh(page);
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(7);
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('7 active');
  } finally {await f.close();}
});

// B-d: a page update for another floor, while live, is adopted: the scene is rebuilt and the
// stream moves to the new floor.
test('building_view_adopts_another_floor_while_live_and_moves_the_stream', async () => {
  const {f, state} = await liveBuilding();
  const {page} = f;
  try {
    const before = await state();
    await page.locator('.dw-building-lift-link', {hasText: 'F2'}).click();
    await expect.poll(async () => (await state()).open_floor).toBe(2);
    assert.ok((await state()).scene_builds > before.scene_builds, 'the new floor is built');
    await expect.poll(() => f.state.sseUrls.at(-1)).toContain('floor=2');
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    assert.match((await state()).stream_url, /floor=2/);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-e: the Building view sets no 30 s poll and reads nothing over 35 s; the Map still polls.
// `fastForward` fires each due timer once without rendering every frame in between.
test('building_view_has_no_poll_and_the_map_still_polls', async () => {
  const f = await setup(towerFloor1(), {clock: true});
  const {page} = f;
  try {
    await expect.poll(async () => (await buildingStateOf(page)).mounted).toBe(true);
    assert.equal(await timers(page), 0, 'no poll timer on the Building view');
    const reads = f.state.reads.length;
    await page.clock.fastForward(35000);
    assert.equal(f.state.reads.length, reads, 'no region request over 35 s');
    assert.equal(await timers(page), 0);

    await page.getByRole('link', {name: 'Map', exact: true}).click();
    await expect(page.locator('.dw-map')).toBeVisible();
    await expect.poll(() => timers(page)).toBe(1);
    const mapReads = f.state.reads.length;
    await page.clock.fastForward(30000);
    await expect.poll(() => f.state.reads.length).toBe(mapReads + 1);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-f: a `floor` event with another structure (a person, a desk, the floor index) rebuilds the
// scene and refreshes the region once, and nothing follows over 35 s of page clock.
test('building_view_structure_change_rebuilds_and_refreshes_the_region_once', async () => {
  const {f, state, doc} = await liveBuilding({clock: true});
  const {page} = f;
  try {
    const withDesk = addPerson(structuredClone(doc));
    withDesk.floor.units[1].desks.push({
      id: '00000000-0000-4000-8000-0000000000bb', name: 'New Desk', slug: 'new-desk', readable: true,
      slot: withDesk.floor.units[1].desks.length, seats: [], extra_seats: 0, work: work(),
    });
    const otherIndex = structuredClone(withDesk);
    otherIndex.floor.index = 2;
    for (const [what, frame] of [['a person', addPerson(structuredClone(doc))], ['a desk', withDesk], ['the floor index', otherIndex]]) {
      const builds = (await state()).scene_builds;
      const reads = f.state.reads.length;
      f.pushSse('floor', frame);
      await expect.poll(async () => (await state()).scene_builds, {message: what}).toBeGreaterThan(builds);
      await expect.poll(() => f.state.reads.length, {message: what}).toBe(reads + 1);
      await page.clock.fastForward(35000);
      assert.equal(f.state.reads.length, reads + 1, `${what}: exactly one region request`);
    }
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-g: a structural refresh waits for the navigation in flight, which keeps its selection; the
// refresh follows once, for the navigated URL.
test('building_view_structure_refresh_waits_for_a_navigation', async () => {
  const {f, state, doc} = await liveBuilding();
  const {page} = f;
  try {
    const reads = f.state.reads.length;
    f.state.hold = true;
    await page.locator(`[data-dw-building-office-select="${ids.tower_suite2}"]`).click();
    await expect.poll(() => f.state.pending.length).toBe(1);
    f.pushSse('floor', addPerson(structuredClone(doc)));
    await page.waitForTimeout(300);
    assert.equal(f.state.reads.length, reads + 1, 'the refresh waits; the navigation is not aborted');
    f.state.hold = false;
    f.state.pending.pop().release();
    await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 2');
    await expect.poll(() => f.state.reads.length).toBe(reads + 2);
    assert.equal(new URL(f.state.reads.at(-1)).searchParams.get('department_id'), ids.tower_suite2, 'the refresh reads the navigated URL');
    assert.equal((await state()).selection.department_id, ids.tower_suite2);
    await page.waitForTimeout(500);
    assert.equal(f.state.reads.length, reads + 2, 'several structure frames make one refresh');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-h: a stream refused (503) for longer than the reconnect delay is reconnected by the view; the
// next `floor` frame is applied and the stream is live again, on the same floor. After the
// browser's own retry is refused, the outage's one region refresh reconnects at once; the view's
// own retries then wait 1 s, then 2 s (D2.5), and the first frame resets the delay to 1 s.
test('building_view_reconnects_a_closed_stream_with_backoff', async () => {
  const {f, state, doc} = await liveBuilding();
  // The gap before the request at `index`, in ms of server time.
  const gapBefore = index => f.state.sseTimes[index] - f.state.sseTimes[index - 1];
  try {
    // Every message the shell's notice shows, in order.
    await f.page.evaluate(() => {
      window.__notices = [];
      const text = document.querySelector('#live-update-status span');
      new MutationObserver(() => window.__notices.push(text.textContent)).observe(text, {childList: true, characterData: true, subtree: true});
    });
    const urls = f.state.sseUrls.length;
    f.dropSse();
    // `urls`: the browser's retry; `urls + 1`: the region refresh's reconnect.
    await expect.poll(() => f.state.sseUrls.length, {timeout: 15000}).toBeGreaterThanOrEqual(urls + 2);
    assert.equal((await state()).live, false);
    // A refused retry keeps the shell's notice paused; only an opened stream restores it.
    await expect.poll(() => f.state.sseUrls.length, {timeout: 15000}).toBeGreaterThanOrEqual(urls + 3);
    await expect(f.page.locator('#live-update-status')).toContainText('Live updates paused');
    f.state.sseDrop = false;
    await expect.poll(() => f.state.sseClients.length, {timeout: 15000}).toBe(1);
    assert.equal(f.state.sseUrls.length, urls + 4, 'the browser retry, the refresh, and two view retries');
    const gaps = [gapBefore(urls + 2), gapBefore(urls + 3)];
    assert.ok(gaps[0] >= 950 && gaps[1] >= 1950, `view retries wait 1 s, then 2 s: ${gaps}`);
    await expect(f.page.locator('#live-update-status')).toContainText('Live updates restored.', {timeout: 8000});
    const notices = await f.page.evaluate(() => window.__notices);
    assert.deepEqual(notices.filter(notice => notice.includes('restored')), ['Live updates restored.'], `restored only once, at the end: ${notices.join(' | ')}`);
    assert.ok(notices.at(-1).includes('restored'), notices.join(' | '));
    f.pushSse('floor', setDeskWork(structuredClone(doc), ids.tower_suite1_desk, {working: 2, open_total: 2}, [ids.tower_shared_agent]));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(2);
    const after = await state();
    assert.equal(after.live, true);
    assert.equal(after.open_floor, 1);

    // The first frame reset the delay: the next outage's first view retry waits 1 s again, where
    // the unreset delay would be 4 s.
    const again = f.state.sseUrls.length;
    f.dropSse();
    await expect.poll(() => f.state.sseUrls.length, {timeout: 15000}).toBeGreaterThanOrEqual(again + 3);
    const reset = gapBefore(again + 2);
    assert.ok(reset >= 950 && reset < 3000, `the first frame resets the delay to 1 s: ${reset}`);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-i: a `floor` event with the same structure and every work field changed is applied in place:
// no rebuild, figures kept, no new connection, no region request.
test('building_view_work_only_floor_event_applies_in_place', async () => {
  const {f, state, doc} = await liveBuilding();
  const {page} = f;
  try {
    const before = await state();
    const sseUrls = f.state.sseUrls.length;
    const reads = f.state.reads.length;
    const next = structuredClone(doc);
    for (const desk of next.floor.units.flatMap(unit => unit.desks)) {
      if (desk.work === null) continue;
      desk.work = work({queued: 1, working: 2, awaiting_review: 3, needs_attention: 4, waiting: 5, open_total: 15});
      for (const seat of desk.seats) seat.active = !seat.active;
    }
    for (const counts of [next.floor, next.building, ...next.building.floors]) {
      if (counts.open_work !== null) counts.open_work = 15;
      if (counts.working_agents !== null) counts.working_agents = 2;
    }
    f.pushSse('floor', next);
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].needs_attention).toBe(4);
    const after = await state();
    for (const field of ['queued', 'working', 'awaiting_review', 'needs_attention', 'open_total']) {
      assert.equal(after.desks[ids.tower_suite1_desk][field], deskOf(next, ids.tower_suite1_desk).work[field], field);
    }
    assert.deepEqual(after.desks[ids.tower_suite1_desk].active_seats,
      deskOf(next, ids.tower_suite1_desk).seats.filter(seat => seat.active).map(seat => seat.agent_id));
    assert.equal(after.scene_builds, before.scene_builds, 'no rebuild');
    assert.deepEqual(
      Object.keys(after.figure_positions).filter(key => key.startsWith('seat:')).sort(),
      Object.keys(before.figure_positions).filter(key => key.startsWith('seat:')).sort(),
      'every seated figure stays');
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.attention`)).toHaveText('4 attention');
    await expect(page.locator('[data-dw-lift-work="1"]')).toHaveText('2 working');
    await page.waitForTimeout(500);
    assert.equal(f.state.sseUrls.length, sseUrls, 'no new stream connection');
    assert.equal(f.state.reads.length, reads, 'no region request');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// B-j: a page and stream that disagree on structure settle after one region request and one
// reconnect, whichever is newer; an office selected meanwhile is applied.
for (const newer of ['stream', 'page']) {
  test(`building_view_disagreeing_page_and_stream_settle_once_when_the_${newer}_is_newer`, async () => {
    const {f, state, doc} = await liveBuilding({clock: true});
    const {page} = f;
    try {
      const s2 = setDeskWork(addPerson(structuredClone(doc)), ids.tower_suite1_desk, {working: 2, open_total: 2}, [ids.tower_shared_agent]);
      s2.floor.working_agents = 1;
      s2.building.floors.find(floor => floor.index === 1).working_agents = 1;
      const reads = f.state.reads.length;
      const urls = f.state.sseUrls.length;
      f.pushSse('floor', s2);
      await expect.poll(() => f.state.reads.length).toBe(reads + 1);
      await expect.poll(() => f.state.sseUrls.length).toBe(urls + 1);
      await expect.poll(() => f.state.sseClients.length).toBe(1);
      const builds = (await state()).scene_builds;
      f.pushSse('floor', newer === 'stream' ? s2 : doc);
      await expect.poll(async () => (await state()).live).toBe(true);
      await page.clock.fastForward(35000);
      assert.equal(f.state.reads.length, reads + 1, 'exactly one region request');
      assert.equal(f.state.sseUrls.length, urls + 1, 'exactly one reconnect');
      const deskItem = page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"]`);
      if (newer === 'stream') {
        assert.equal((await state()).desks[ids.tower_suite1_desk].working, 2, 'the stream document stays');
        assert.equal((await state()).scene_builds, builds);
        await expect(deskItem.locator('.dw-building-work.working')).toHaveText('2 active');
        await expect(deskItem.locator('.dw-building-seat.active')).toHaveCount(1);
        await expect(page.locator('[data-dw-lift-work="1"]')).toHaveText('1 working');
      } else {
        assert.equal((await state()).scene_builds, builds + 1, 'the page structure is built');
        assert.equal((await state()).desks[ids.tower_suite1_desk].working, deskOf(doc, ids.tower_suite1_desk).work.working);
      }
      await page.locator(`[data-dw-building-office-select="${ids.tower_suite2}"]`).click();
      await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 2');
      await expect.poll(async () => (await state()).selection.department_id).toBe(ids.tower_suite2);
      assert.equal(f.state.sseUrls.length, urls + 1, 'the selection reconnects nothing');
      assert.deepEqual(f.errors, []);
    } finally {await f.close();}
  });
}

// B-k: a live stream refused with a non-200 asks for one region refresh per outage; a 404 there
// shows the workspace's unavailable state and the view stops reconnecting.
test('building_view_closed_stream_refreshes_once_and_shows_lost_access', async () => {
  const {f} = await liveBuilding();
  const {page} = f;
  try {
    const reads = f.state.reads.length;
    f.state.deny = true;
    f.dropSse();
    await expect(page.getByRole('heading', {name: 'Department unavailable'})).toBeVisible({timeout: 15000});
    assert.equal(f.state.reads.length, reads + 1, 'one region request for the outage');
    const urls = f.state.sseUrls.length;
    await page.waitForTimeout(3000);
    assert.equal(f.state.sseUrls.length, urls, 'a stopped view reconnects nothing');
    assert.equal(f.state.reads.length, reads + 1);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// ---- Improve-3D Batch 1 focused browser proofs (`plan/improve-3d` Items 3, 4, 5, 6a) ----

// Item 3: same-host WebGL recovery, context loss during load + theme change after loss,
// delayed model incremental attachment, and failed robot request keeping a pickable substitute.
test('building_view_webgl_recovery_and_incremental_model_loading', async () => {
  // 1. WebGL disabled on first mount -> re-enabled on same host via visibility hide/show remount.
  const rec = await setup(towerFloor1(), {disableWebGL: true});
  try {
    await expect(rec.page.locator('[data-dw-building-fallback]')).toBeVisible();
    await expect(rec.page.locator('[data-dw-building-stage]')).toBeHidden();
    await expect(rec.page.locator('.dw-building-controls')).toBeHidden();
    assert.equal((await buildingStateOf(rec.page)).webgl, false);

    await rec.page.evaluate(() => {
      window.__disableWebGL = false;
      Object.defineProperty(document, 'hidden', {configurable: true, get: () => true});
      document.dispatchEvent(new Event('visibilitychange'));
      Object.defineProperty(document, 'hidden', {configurable: true, get: () => false});
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect.poll(async () => (await buildingStateOf(rec.page)).webgl).toBe(true);
    await expect(rec.page.locator('[data-dw-building-fallback]')).toBeHidden();
    await expect(rec.page.locator('[data-dw-building-stage]')).toBeVisible();
    await expect(rec.page.locator('.dw-building-controls')).toBeVisible();
    await expect(rec.page.locator('.dw-building-canvas')).toHaveCount(1);
    const stageRect = await rec.page.locator('[data-dw-building-stage]').boundingBox();
    assert.ok(stageRect && stageRect.width > 100 && stageRect.height > 100, 'recovered stage has visible area');

    // 2. Context loss detaches theme observer and cancels renders; live list stays usable; restore recovers once.
    const sseBefore = rec.state.sseUrls.length;
    await rec.page.evaluate(() => {
      const canvas = document.querySelector('.dw-building-canvas');
      canvas.dispatchEvent(new Event('webglcontextlost', {cancelable: true}));
    });
    await expect(rec.page.locator('[data-dw-building-fallback]')).toBeVisible();
    await expect(rec.page.locator('[data-dw-building-stage]')).toBeHidden();
    await expect(rec.page.locator('.dw-building-controls')).toBeHidden();
    const afterLoss = await buildingStateOf(rec.page);
    assert.equal(afterLoss.webgl, false);
    const buildsAfterLoss = afterLoss.scene_builds;
    const rendersAfterLoss = afterLoss.render_count;

    // Theme change while lost must not trigger a scene build or detached render.
    await rec.page.evaluate(() => {
      document.documentElement.dataset.theme = 'dark';
    });
    await rec.page.waitForTimeout(200);
    const afterTheme = await buildingStateOf(rec.page);
    assert.equal(afterTheme.scene_builds, buildsAfterLoss, 'theme change after loss does not rebuild');
    assert.equal(afterTheme.render_count, rendersAfterLoss, 'no detached renders after loss');

    // Live list remains usable while WebGL is lost and stream is not duplicated.
    await expect.poll(() => rec.state.sseClients.length).toBe(1);
    rec.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: 2, open_total: 2}, [ids.tower_shared_agent], 2, 1));
    await expect(rec.page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('2 active');
    assert.equal(rec.state.sseUrls.length, sseBefore, 'context loss does not duplicate SSE stream');

    // Context restoration recovers cleanly once and keeps the latest doc and selection.
    await rec.page.evaluate(() => {
      const canvas = document.querySelector('.dw-building-canvas');
      canvas.dispatchEvent(new Event('webglcontextrestored'));
    });
    await expect.poll(async () => (await buildingStateOf(rec.page)).webgl).toBe(true);
    await expect(rec.page.locator('[data-dw-building-stage]')).toBeVisible();
    await expect(rec.page.locator('[data-dw-building-fallback]')).toBeHidden();
    await expect(rec.page.locator('.dw-building-canvas')).toHaveCount(1);
    const restored = await buildingStateOf(rec.page);
    assert.equal(restored.desks[ids.tower_suite1_desk].working, 2, 'restored WebGL keeps latest SSE work');
    assert.deepEqual(rec.errors, []);
  } finally {await rec.close();}

  // 3. Delayed model + failed robot model: single build (no unconditional second build) and pickable robot substitute.
  let releaseSofa = null;
  const mod = await setup(towerFloor1(), {
    reducedMotion: 'reduce',
    assetHook: (pathname, _req, res, readAsset) => {
      if (pathname.endsWith('service-robot-93f82e.glb')) {
        res.writeHead(500).end('Simulated robot failure');
        return true;
      }
      if (pathname.endsWith('sofa-9c0e7e.glb')) {
        releaseSofa = () => res.writeHead(200, {'content-type': 'model/gltf-binary', 'content-security-policy': csp}).end(readAsset());
        return true;
      }
      return false;
    },
  });
  try {
    await expect.poll(async () => (await buildingStateOf(mod.page)).models_loaded?.settled ?? 0, {timeout: 15000}).toBe(31);
    const mid = await buildingStateOf(mod.page);
    assert.equal(mid.scene_builds, 1, 'cold load builds scene once before delayed model settles');
    assert.equal(mid.models_loaded.failed, 1, 'failed robot recorded');
    assert.equal(mid.models_loaded.rigged, false);

    // Clicking the seat still picks the robot via its substitute / seat hit box.
    const box = await mod.page.locator('.dw-building-canvas').boundingBox();
    const seatKey = `${ids.tower_suite1_desk}:${ids.tower_shared_agent}`;
    const seatScreen = mid.seat_points[seatKey];
    assert.ok(seatScreen, 'failed robot seat still projects on screen');
    await mod.page.mouse.click(box.x + seatScreen[0] * box.width, box.y + seatScreen[1] * box.height);
    await expect.poll(async () => (await buildingStateOf(mod.page)).selection.agent_id).toBe(ids.tower_shared_agent);

    // Releasing the delayed model attaches incrementally without rebuilding the scene.
    assert.ok(releaseSofa, 'delayed sofa request captured');
    releaseSofa();
    await expect.poll(async () => (await buildingStateOf(mod.page)).models_loaded?.settled ?? 0, {timeout: 15000}).toBe(32);
    const done = await buildingStateOf(mod.page);
    assert.equal(done.models_loaded.count, 31);
    assert.equal(done.scene_builds, 1, 'delayed model attaches without a second scene build');
    assert.deepEqual(mod.errors, []);
  } finally {await mod.close();}

  // 4. Context loss while a model request is held in flight detaches stale model callbacks
  //    and recovers cleanly on webglcontextrestored without detached renders.
  let releaseHeldModel = null;
  const lostLoad = await setup(towerFloor1(), {
    reducedMotion: 'reduce',
    assetHook: (pathname, _req, res, readAsset) => {
      if (pathname.endsWith('sofa-9c0e7e.glb') && !releaseHeldModel) {
        releaseHeldModel = () => res.writeHead(200, {'content-type': 'model/gltf-binary', 'content-security-policy': csp}).end(readAsset());
        return true;
      }
      return false;
    },
  });
  try {
    await expect.poll(async () => (await buildingStateOf(lostLoad.page)).models_loaded?.settled ?? 0, {timeout: 15000}).toBe(31);
    assert.ok(releaseHeldModel, 'sofa model request held in flight');
    const beforeLoss = await buildingStateOf(lostLoad.page);
    assert.equal(beforeLoss.models_loaded.count, 31);

    // Trigger context loss while sofa is still in flight.
    await lostLoad.page.evaluate(() => {
      document.querySelector('.dw-building-canvas').dispatchEvent(new Event('webglcontextlost', {cancelable: true}));
    });
    await expect(lostLoad.page.locator('[data-dw-building-fallback]')).toBeVisible();
    await expect(lostLoad.page.locator('[data-dw-building-stage]')).toBeHidden();
    const duringLoss = await buildingStateOf(lostLoad.page);
    assert.equal(duringLoss.webgl, false);
    const rendersAtLoss = duringLoss.render_count;
    const settledAtLoss = duringLoss.models_loaded.settled;

    // Release the held model while lost: stale preloadModels callback must NOT mutate state or render.
    releaseHeldModel();
    await lostLoad.page.waitForTimeout(200);
    const afterStaleResolve = await buildingStateOf(lostLoad.page);
    assert.equal(afterStaleResolve.render_count, rendersAtLoss, 'no detached render when stale model resolves after loss');
    assert.equal(afterStaleResolve.models_loaded.settled, settledAtLoss, 'disposed graphics lifecycle ignores stale preloadModels progress');

    // Restore context: fresh graphics lifecycle picks up the cached model and renders cleanly once.
    await lostLoad.page.evaluate(() => {
      document.querySelector('.dw-building-canvas').dispatchEvent(new Event('webglcontextrestored'));
    });
    await expect.poll(async () => (await buildingStateOf(lostLoad.page)).webgl).toBe(true);
    await expect.poll(async () => (await buildingStateOf(lostLoad.page)).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect(lostLoad.page.locator('[data-dw-building-stage]')).toBeVisible();
    await expect(lostLoad.page.locator('[data-dw-building-fallback]')).toBeHidden();
    assert.deepEqual(lostLoad.errors, []);
  } finally {await lostLoad.close();}
});

test('building_view_tower_entry_frames_the_whole_tall_building', async () => {
  const {f, state, doc} = await liveBuilding({reducedMotion: 'reduce'});
  try {
    f.state.hold = true;
    doc.building.floor_count = 80;
    doc.building.floors = Array.from({length: 80}, (_, index) => ({
      ...doc.building.floors[1], index,
    }));
    f.pushSse('floor', doc);
    await expect.poll(async () => (await state()).floor_count).toBe(80);
    for (let i = 0; i < 6 && !(await state()).tower_mode; i++) {
      await f.page.getByRole('button', {name: 'Zoom out', exact: true}).click();
    }
    const tower = await state();
    assert.ok(tower.tower_mode);
    assert.ok(tower.camera.distance > 100, 'camera backs away on entering a tall tower');
    for (const point of tower.tower_corners_screen) {
      assert.ok(point && point.every(p => p >= 0 && p <= 1), `tower corner clipped: ${point}`);
    }
    await f.page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    await f.page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    assert.equal((await state()).tower_mode, false, 'zooming back in returns to the floor');
  } finally {await f.close();}
});

// Item 4: viewport-aware Fit at narrow & wide sizes, pan preservation across resize, real picking
// after resize/Fit (including unreadable desk refusal), normalized wheel & Tower hysteresis.
test('building_view_fit_resize_wheel_pinch_and_tower_hysteresis', async () => {
  const f = await setup(towerFloor1(), {
    viewport: {width: 420, height: 640},
    reducedMotion: 'reduce',
    towerRestricted: true,
  });
  const {page} = f;
  try {
    await expect.poll(async () => (await buildingStateOf(page)).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    // Shrink stage explicitly to 360x352 and Fit.
    await page.evaluate(() => {
      const stage = document.querySelector('[data-dw-building-stage]');
      stage.style.boxSizing = 'content-box';
      stage.style.width = '360px';
      stage.style.height = '352px';
    });
    await expect.poll(async () => (await buildingStateOf(page)).viewport.width).toBe(360);
    await page.getByRole('button', {name: 'Fit', exact: true}).click();
    const narrowFit = await buildingStateOf(page);
    assert.equal(narrowFit.tower_mode, false, 'narrow Fit never enters Tower mode');
    assert.equal(narrowFit.upper_storeys_visible, false);
    assert.equal(await page.locator('[data-dw-building-range]').textContent(), 'Floor');
    for (const c of narrowFit.floor_corners_screen) {
      assert.ok(c && c[0] >= 0 && c[0] <= 1 && c[1] >= 0 && c[1] <= 1, `narrow Fit corner in viewport: ${c}`);
    }
    for (const [id, d] of Object.entries(narrowFit.desks)) {
      assert.ok(d.screen && d.screen[0] >= 0 && d.screen[0] <= 1 && d.screen[1] >= 0 && d.screen[1] <= 1, `narrow Fit desk ${id} in viewport: ${d.screen}`);
    }
    for (const [key, pt] of Object.entries(narrowFit.seat_points)) {
      assert.ok(pt && pt[0] >= 0 && pt[0] <= 1 && pt[1] >= 0 && pt[1] <= 1, `narrow Fit seat ${key} in viewport: ${pt}`);
    }

    // Pan, then resize to wide viewport -> user pan preserved within bounds.
    const canvas = page.locator('.dw-building-canvas');
    await canvas.scrollIntoViewIfNeeded();
    const narrowBox = await canvas.boundingBox();
    await page.mouse.move(narrowBox.x + narrowBox.width / 2, narrowBox.y + narrowBox.height / 2);
    await page.mouse.down();
    for (let i = 1; i <= 8; i++) {
      await page.mouse.move(narrowBox.x + narrowBox.width / 2 + i * 4, narrowBox.y + narrowBox.height / 2 + i * 3);
    }
    await page.mouse.up();
    const panned = await buildingStateOf(page);
    assert.notDeepEqual([panned.camera.x, panned.camera.z], [0, 0], 'user panned camera');

    await page.setViewportSize({width: 1440, height: 900});
    await page.evaluate(() => {
      const stage = document.querySelector('[data-dw-building-stage]');
      stage.style.boxSizing = '';
      stage.style.width = '';
      stage.style.height = '';
    });
    await expect.poll(async () => (await buildingStateOf(page)).viewport.width).toBeGreaterThan(450);
    const afterResize = await buildingStateOf(page);
    assert.deepEqual([afterResize.camera.x, afterResize.camera.z], [panned.camera.x, panned.camera.z], 'resize preserves user pan');

    // Fit at wide size and validate real 3D picking (readable succeeds, unreadable refused).
    await page.getByRole('button', {name: 'Fit', exact: true}).click();
    const wideFit = await buildingStateOf(page);
    const wideBox = await canvas.boundingBox();
    const unreadable = wideFit.desks[ids.tower_restricted_desk].screen;
    await page.mouse.click(wideBox.x + unreadable[0] * wideBox.width, wideBox.y + unreadable[1] * wideBox.height);
    assert.equal((await buildingStateOf(page)).selection.desk_id, null, 'unreadable desk refused after resize+Fit');
    const readable = wideFit.desks[ids.tower_suite1_desk].screen;
    await page.mouse.click(wideBox.x + readable[0] * wideBox.width, wideBox.y + readable[1] * wideBox.height);
    assert.equal((await buildingStateOf(page)).selection.desk_id, ids.tower_suite1_desk, 'readable desk picked after resize+Fit');

    // Zero wheel delta is ignored (no zoom change, no extra render).
    await page.waitForTimeout(50);
    const beforeZeroWheel = await buildingStateOf(page);
    await page.evaluate(() => {
      document.querySelector('.dw-building-canvas').dispatchEvent(new WheelEvent('wheel', {deltaY: 0, cancelable: true}));
    });
    await page.waitForTimeout(80);
    const afterZeroWheel = await buildingStateOf(page);
    assert.equal(afterZeroWheel.camera.distance, beforeZeroWheel.camera.distance, 'deltaY=0 ignored');
    assert.equal(afterZeroWheel.render_count, beforeZeroWheel.render_count, 'deltaY=0 causes no render');

    // Hysteresis: approach midpoint, oscillate with wheel & pinch, verify no mode chatter.
    const {enter, exit} = afterZeroWheel.tower_thresholds;
    assert.ok(enter > exit, `distinct Tower enter (${enter}) and exit (${exit}) thresholds`);
    while ((await buildingStateOf(page)).camera.distance < enter - 2) {
      await page.evaluate(() => {
        document.querySelector('.dw-building-canvas').dispatchEvent(new WheelEvent('wheel', {deltaY: 50, cancelable: true}));
      });
    }
    assert.equal((await buildingStateOf(page)).tower_mode, false, 'still Floor just below enter threshold');
    // Cross into Tower.
    await page.evaluate(() => {
      document.querySelector('.dw-building-canvas').dispatchEvent(new WheelEvent('wheel', {deltaY: 150, cancelable: true}));
    });
    const inTower = await buildingStateOf(page);
    assert.equal(inTower.tower_mode, true, 'crossed into Tower mode');
    assert.equal(await page.locator('[data-dw-building-range]').textContent(), 'Tower');
    assert.equal(inTower.upper_storeys_visible, true);
    assert.equal(inTower.floor_interior_visible, false);

    // Small inward wheel/pinch inside the hysteresis band must stay in Tower without alternating.
    await page.evaluate(() => {
      const c = document.querySelector('.dw-building-canvas');
      c.dispatchEvent(new WheelEvent('wheel', {deltaY: -40, cancelable: true}));
      c.dispatchEvent(new PointerEvent('pointerdown', {pointerId: 1, pointerType: 'touch', clientX: 100, clientY: 100, bubbles: true}));
      c.dispatchEvent(new PointerEvent('pointerdown', {pointerId: 2, pointerType: 'touch', clientX: 200, clientY: 100, bubbles: true}));
      window.dispatchEvent(new PointerEvent('pointermove', {pointerId: 2, pointerType: 'touch', clientX: 215, clientY: 100, bubbles: true}));
      window.dispatchEvent(new PointerEvent('pointerup', {pointerId: 1, pointerType: 'touch', clientX: 100, clientY: 100, bubbles: true}));
      window.dispatchEvent(new PointerEvent('pointerup', {pointerId: 2, pointerType: 'touch', clientX: 215, clientY: 100, bubbles: true}));
    });
    const midBand = await buildingStateOf(page);
    assert.ok(midBand.camera.distance > exit, 'still above exit threshold');
    assert.equal(midBand.tower_mode, true, 'hysteresis prevents exiting Tower on small oscillation');

    // Zooming past exit threshold leaves Tower cleanly.
    while ((await buildingStateOf(page)).camera.distance > exit) {
      await page.getByRole('button', {name: 'Zoom in', exact: true}).click();
    }
    const backFloor = await buildingStateOf(page);
    assert.equal(backFloor.tower_mode, false, 'exited Tower past exit threshold');
    assert.equal(backFloor.floor_interior_visible, true);
    assert.equal(await page.locator('[data-dw-building-range]').textContent(), 'Floor');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// Item 5: Tower hides interior & stops interior mixer ticks, reconciles live SSE on return,
// quiet reduced-motion frames stay idle, and dragging/bursts publish no DOM JSON attribute.
test('building_view_tower_bounds_draw_calls_and_coalesces_updates', async () => {
  const f = await setup(towerFloor1());
  const {page} = f;
  try {
    await expect.poll(async () => (await buildingStateOf(page)).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    // Let normal animation tick briefly on Floor cutaway.
    await expect.poll(async () => (await buildingStateOf(page)).mixer_ticks, {timeout: 5000}).toBeGreaterThan(0);
    const floorSnap = await buildingStateOf(page);
    assert.equal(floorSnap.floor_interior_visible, true);
    const floorCalls = floorSnap.renderer_info.calls;
    assert.ok(floorCalls > 0);

    // Enter Tower mode: interior hidden, draw calls drop dramatically, and interior mixers stop ticking.
    for (let i = 0; i < 12; i++) await page.getByRole('button', {name: 'Zoom out', exact: true}).click();
    await expect.poll(async () => (await buildingStateOf(page)).tower_mode).toBe(true);
    // Wait one rAF so Tower frame renders and records renderer_info.
    await page.waitForTimeout(80);
    const towerStart = await buildingStateOf(page);
    assert.equal(towerStart.floor_interior_visible, false);
    assert.ok(towerStart.renderer_info.calls < floorCalls, `Tower draw calls (${towerStart.renderer_info.calls}) must drop below Floor cutaway (${floorCalls})`);
    const ticksAtTower = towerStart.mixer_ticks;
    await page.waitForTimeout(250);
    const towerLater = await buildingStateOf(page);
    assert.equal(towerLater.mixer_ticks, ticksAtTower, 'interior mixers receive zero ticks in Tower mode');

    // Live SSE update while in Tower still updates state & list and reconciles on return to Floor.
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: 3, open_total: 3}, [ids.tower_shared_agent], 3, 1));
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('3 active');
    await page.getByRole('button', {name: 'Fit', exact: true}).click();
    await expect.poll(async () => (await buildingStateOf(page)).tower_mode).toBe(false);
    const reconciled = await buildingStateOf(page);
    assert.equal(reconciled.desks[ids.tower_suite1_desk].working, 3);
    assert.deepEqual(reconciled.desks[ids.tower_suite1_desk].active_seats, [ids.tower_shared_agent]);

    // Continuous drag produces zero DOM JSON attribute writes and zero unrequested publications.
    const pubsBefore = reconciled.state_publications;
    const canvas = page.locator('.dw-building-canvas');
    const box = await canvas.boundingBox();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    for (let i = 1; i <= 12; i++) await page.mouse.move(box.x + box.width / 2 + i * 3, box.y + box.height / 2);
    await page.mouse.up();
    assert.equal(await page.locator('[data-dw-building]').getAttribute('data-dw-building-state'), null);
    const pubsAfter = (await buildingStateOf(page)).state_publications;
    assert.equal(pubsAfter, pubsBefore + 1, 'diagnostics published only on explicit demand');

    // 20-desk burst updates cleanly in one pass.
    for (let i = 1; i <= 20; i++) {
      f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: i, open_total: i}, [ids.tower_shared_agent], i, 1));
    }
    await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"] .dw-building-work.working`)).toHaveText('20 active');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// Item 6a: picking a wandering robot at its live position selects its agent, and work recalls it home.
test('building_view_wanderer_pick_and_recall_on_work', async () => {
  const f = await setup(towerFloor1());
  const {page} = f;
  try {
    await expect.poll(async () => (await buildingStateOf(page)).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    const seatKey = `${ids.tower_suite1_desk}:${ids.tower_shared_agent}`;
    const homePos = (await buildingStateOf(page)).figure_positions[`seat:${seatKey}`];
    assert.ok(homePos, 'agent seat has home position');

    // Start wandering and wait until the robot visibly moves away from its home seat.
    const started = await page.locator('[data-dw-building]').evaluate(
      (el, {agentId, deskId}) => el.triggerIdleWander(agentId, deskId),
      {agentId: ids.tower_shared_agent, deskId: ids.tower_suite1_desk}
    );
    assert.equal(started, true, 'idle wanderer spawned along obstacle-free path');
    await expect.poll(async () => {
      const pos = (await buildingStateOf(page)).figure_positions[`seat:${seatKey}`];
      return Math.hypot(pos[0] - homePos[0], pos[1] - homePos[1]);
    }, {timeout: 5000}).toBeGreaterThan(0.5);

    // Pick the wandering robot at its live projected screen position.
    const movingSnap = await buildingStateOf(page);
    const livePt = movingSnap.seat_points[seatKey];
    const box = await page.locator('.dw-building-canvas').boundingBox();
    await page.mouse.click(box.x + livePt[0] * box.width, box.y + livePt[1] * box.height);
    await expect.poll(async () => (await buildingStateOf(page)).selection.agent_id).toBe(ids.tower_shared_agent);

    // Work starting on the agent's desk immediately recalls the wanderer back home.
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {working: 1, open_total: 1}, [ids.tower_shared_agent], 1, 1));
    await expect.poll(async () => (await buildingStateOf(page)).figure_positions[`seat:${seatKey}`]).toEqual(homePos);
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});

// ---- Improve-3D Batch 2 focused browser proofs (`plan/improve-3d` Items 2 & 6b) ----

test('building_view_repeated_floor_frames_respect_the_structural_retry_budget', async () => {
  const {f, doc, state} = await liveBuilding({clock: true, reducedMotion: 'reduce'});
  const retry = f.page.locator('[data-dw-retry]');
  try {
    f.state.fail = true;
    addPerson(doc);
    f.pushSse('floor', doc);
    await expect(retry).toBeVisible();
    const initial = f.state.reads.length;
    for (const [i, delay] of [1000, 2000, 4000, 35000].entries()) {
      f.pushSse('floor', setDeskWork(doc, ids.tower_suite1_desk, {working: i + 1, open_total: i + 1}));
      await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].working).toBe(i + 1);
      await f.page.clock.fastForward(delay - 1);
      assert.equal(f.state.reads.length, initial + i, 'work-only frames cannot restart retries');
      await f.page.clock.fastForward(1);
      await expect.poll(() => f.state.reads.length).toBe(initial + Math.min(i + 1, 3));
      await expect(retry).toBeVisible();
    }
    f.state.fail = false;
    f.state.rewrite = html => withDoc(html, addPerson);
    await retry.click();
    await expect(retry).toBeHidden();
    await expect.poll(async () => (await pageDoc(f.page)).floor.units[0].people.length)
      .toBe(doc.floor.units[0].people.length);
  } finally {await f.close();}
});

test('building_view_stale_list_actions_disappear_even_if_the_html_read_fails', async () => {
  const f = await setup(towerFloor1(), {disableWebGL: true});
  const {page} = f;
  try {
    await expect.poll(() => f.state.sseClients.length).toBe(1);
    const doc = await pageDoc(page);
    const original = setDeskWork(doc, ids.tower_suite1_desk, {working: 1, open_total: 1}, [ids.tower_shared_agent]);
    const desk = page.locator(`[data-dw-building-desk-item="${ids.tower_suite1_desk}"]`);
    const second = page.locator(`[data-dw-building-desk-item="${ids.tower_suite2_desk}"]`);
    f.pushSse('floor', original);
    await expect(desk.locator('.dw-building-work')).toHaveText('1 active');
    f.state.fail = true;
    const changed = structuredClone(original);
    changed.floor.units.find(unit => unit.id === ids.tower_suite1).desks = [];
    Object.assign(deskOf(changed, ids.tower_suite2_desk), {readable: false, seats: [], work: null});
    f.pushSse('floor', changed);
    await expect(page.locator('[data-dw-retry]')).toBeVisible();
    await expect(desk).toBeHidden();
    await expect(desk.locator('.dw-building-work')).toHaveCount(0);
    await expect(second.getByRole('link')).toHaveCount(0);
    await expect(second.getByRole('button')).toHaveCount(0);
    f.pushSse('floor', original);
    await expect(desk.getByRole('link')).toBeVisible();
    await expect(second.getByRole('link')).toBeVisible();
    await expect(second.getByRole('button')).toBeVisible();
  } finally {await f.close();}
});

// Item 2: structural changes confirm real HTML updates (desk add/remove, office rename, selection,
// inspector), deferred section-overlap reads drain automatically without another SSE frame,
// 503 failure keeps retry feedback & recovers via bounded retry, A -> B -> A -> B applies B,
// navigation cancels retries, and both canvas and list-only modes behave identically.
for (const disableWebGL of [false, true]) {
  test(`building_view_structural_sync_updates_html_drains_section_overlap_and_recovers_${disableWebGL ? 'list' : 'canvas'}`, async () => {
    const f = await setup(towerFloor1(), {clock: true, disableWebGL});
    const {page} = f;
    const newDeskId = '00000000-0000-4000-8000-0000000000cc';
    try {
      await expect.poll(async () => (await buildingStateOf(page)).mounted).toBe(true);
      if (!disableWebGL) {
        await expect.poll(async () => (await buildingStateOf(page)).models_loaded?.count ?? 0, {timeout: 15000}).toBe(32);
      }
      await expect.poll(() => f.state.sseClients.length).toBe(1);
      const docA = await pageDoc(page);
      f.pushSse('floor', docA);
      await expect.poll(async () => (await buildingStateOf(page)).live).toBe(true);

      // Select Suite 2 first so we verify selection + inspector survive structural updates.
      await page.locator(`[data-dw-building-office-select="${ids.tower_suite2}"]`).click();
      await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 2');

      // Build structure B: rename Suite 2 -> "Suite 2 Renamed", add newDeskId, remove tower_suite2_desk.
      const docB = structuredClone(docA);
      const suite2B = docB.floor.units.find(u => u.id === ids.tower_suite2);
      suite2B.name = 'Suite 2 Renamed';
      suite2B.desks = [{
        id: newDeskId, name: 'Dispatch Desk', slug: 'dispatch-desk', readable: true,
        slot: 0, seats: [], extra_seats: 0, work: work({working: 1, open_total: 1}),
      }];
      const renderHtmlForB = html => withDoc(html, () => {})
        .replace(
          /(<script type="application\/json" id="dw-building-data">)([\s\S]*?)(<\/script>)/,
          (_, open, _json, close) => open + JSON.stringify(docB).replace(/</g, '\\u003c') + close
        )
        .replaceAll('Suite 2', 'Suite 2 Renamed')
        .replace(
          new RegExp(`<li class="dw-building-desk" data-dw-building-desk-item="${ids.tower_suite2_desk}"[\\s\\S]*?<\\/li>`),
          `<li class="dw-building-desk" data-dw-building-desk-item="${newDeskId}"><div class="dw-building-desk-head"><a href="/ui?company_id=${ids.tower}&amp;channel_id=${newDeskId}">Dispatch Desk</a></div></li>`
        );

      // 1. Section-overlap deferral: hold a structural read while a section request starts and
      //    overlaps it, let the structural read return during the section (so beforeOnLoad discards
      //    and defers it), then release the section and send NO further SSE frames -> deferred
      //    structural read drains automatically and updates the HTML!
      f.state.rewrite = renderHtmlForB;
      f.state.hold = true;
      const readsBeforeOverlap = f.state.reads.length;
      f.pushSse('floor', docB);
      await expect.poll(() => f.state.pending.length).toBe(1);
      assert.equal(f.state.reads.length, readsBeforeOverlap + 1, 'structural read started');

      // Start a real [data-dw-section] htmx request (matching learning.rs `hx-sync="unset"`)
      // overlapping the in-flight structural read.
      await page.evaluate(() => {
        const root = document.getElementById('department-workspace');
        const sec = document.createElement('div');
        sec.setAttribute('data-dw-section', 'true');
        sec.setAttribute('hx-sync', 'unset');
        sec.id = 'test-overlap-section';
        root.append(sec);
        window.htmx.ajax('GET', '/ui/departments/test-section', {source: sec, target: sec, swap: 'innerHTML'});
      });
      await expect.poll(() => f.state.sectionPending.length).toBe(1);

      // Release the structural read while the section is still held -> discarded & deferred, NOT applied.
      f.state.hold = false;
      f.state.pending.pop().release();
      await page.clock.fastForward(100);
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toHaveCount(0);
      assert.equal(f.state.reads.length, readsBeforeOverlap + 1, 'deferred structural read waits for section');

      // Release the section and send NO new SSE frame -> deferred structural refresh drains automatically!
      f.state.sectionPending.pop().release();
      await expect.poll(() => f.state.reads.length).toBe(readsBeforeOverlap + 2);
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toBeVisible();
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toContainText('Dispatch Desk');
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"] .dw-building-work.working`)).toHaveText('1 active');
      await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite2_desk}"]`)).toHaveCount(0);
      await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 2 Renamed');
      assert.equal((await buildingStateOf(page)).selection.department_id, ids.tower_suite2);

      // 2. Repeated A -> B -> A -> B: return to A, then fail 503 on B, preserve Retry button,
      //    and recover automatically on bounded retry advance.
      f.state.rewrite = null;
      f.pushSse('floor', docA);
      await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite2_desk}"]`)).toBeVisible();
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toHaveCount(0);

      // Transition back to B with 503 failure -> Retry feedback stays visible; bounded retry recovers.
      f.state.fail = true;
      f.state.rewrite = renderHtmlForB;
      const readsBefore503 = f.state.reads.length;
      f.pushSse('floor', docB);
      await expect.poll(() => f.state.reads.length).toBe(readsBefore503 + 1);
      await expect(page.locator('[data-dw-retry]')).toBeVisible();
      await expect(page.locator('[data-dw-status]')).toContainText('Could not refresh');

      f.state.fail = false;
      await page.clock.fastForward(1000);
      await expect.poll(() => f.state.reads.length).toBe(readsBefore503 + 2);
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toBeVisible();
      await expect(page.locator('[data-dw-retry]')).toBeHidden();

      // Quiet interval proves no loop once applied.
      const settledReads = f.state.reads.length;
      await page.clock.fastForward(35000);
      assert.equal(f.state.reads.length, settledReads, 'no loop over 35 s after recovery');

      // 2b. Same-floor navigation aborting an in-flight structural refresh (`IMP3D-B2-R1-F1`):
      //     hold a structural refresh for docA, click Suite 1 (which aborts the in-flight
      //     structural XHR via hx-sync:replace) and serve older HTML B on the navigation;
      //     workspace promotes and drains the structural refresh onto the navigated Suite 1 URL!
      f.state.hold = true;
      let servedNavWithB = false;
      f.state.rewrite = html => {
        if (!servedNavWithB) {
          servedNavWithB = true;
          return renderHtmlForB(html);
        }
        return html;
      };
      const readsBeforeAbort = f.state.reads.length;
      f.pushSse('floor', docA);
      await expect.poll(() => f.state.pending.length).toBe(1);
      assert.equal(f.state.reads.length, readsBeforeAbort + 1, 'structural refresh for docA in flight');
      f.state.hold = false;
      await page.locator(`[data-dw-building-office-select="${ids.tower_suite1}"]`).click();
      await expect.poll(() => f.state.reads.length).toBe(readsBeforeAbort + 3);
      await expect(page.locator(`[data-dw-building-desk-item="${ids.tower_suite2_desk}"]`)).toBeVisible();
      await expect(page.locator(`[data-dw-building-desk-item="${newDeskId}"]`)).toHaveCount(0);
      await expect(page.locator('.dw-inspector h2')).toHaveText('Suite 1');
      assert.equal(new URL(f.state.reads.at(-1)).searchParams.get('department_id'), ids.tower_suite1, 'drained refresh targets navigated Suite 1 URL');
      f.state.rewrite = null;

      // 3. Navigation during pending 503 retry discards old floor retry cleanly.
      f.state.fail = true;
      f.state.rewrite = renderHtmlForB;
      const readsBeforeNavFail = f.state.reads.length;
      f.pushSse('floor', docB);
      await expect.poll(() => f.state.reads.length).toBe(readsBeforeNavFail + 1);
      f.state.fail = false;
      f.state.rewrite = null;
      await page.locator('.dw-building-lift-link', {hasText: 'F2'}).click();
      await expect.poll(async () => (await buildingStateOf(page)).open_floor).toBe(2);
      const readsAfterNav = f.state.reads.length;
      await page.clock.fastForward(35000);
      assert.equal(f.state.reads.length, readsAfterNav, 'navigation cancels old-floor structural retry');
      assert.deepEqual(f.errors, []);
    } finally {await f.close();}
  });
}

// Item 6b: unambiguous 0 -> 1 increase uses origin office, ambiguous increases (existing parent +
// unrelated run, multiple origins) use lift, same-count replacement spawns no errand, and full
// floor resyncs / reconnects replay zero errands.
test('building_view_errand_origins_and_no_resync_replay', async () => {
  const {f, state, doc} = await liveBuilding();
  try {
    // 1. 0 -> 1 with single drawn origin in another office -> starts at origin office (Suite 2).
    f.pushSse('desk', deskEvent(
      ids.tower_suite1_desk,
      {working: 1, open_total: 1, origin_desks: [ids.tower_suite2_desk]},
      [ids.tower_shared_agent],
      1,
      1
    ));
    await expect.poll(async () => (await state()).errand_count).toBe(1);
    assert.equal((await state()).last_errand_origin, ids.tower_suite2, 'unambiguous 0->1 uses origin office');

    // 2. Existing parent still open + unrelated new run (1 -> 2) -> ambiguous -> uses lift.
    f.pushSse('desk', deskEvent(
      ids.tower_suite1_desk,
      {working: 2, open_total: 2, origin_desks: [ids.tower_suite2_desk]},
      [ids.tower_shared_agent],
      2,
      1
    ));
    await expect.poll(async () => (await state()).last_errand_origin).toBe('lift');
    assert.equal((await state()).errand_count, 2);

    // 3. Same-count replacement (2 -> 2) -> no new errand spawned.
    f.pushSse('desk', deskEvent(
      ids.tower_suite1_desk,
      {working: 1, queued: 1, open_total: 2, origin_desks: [ids.tower_suite2_desk]},
      [ids.tower_shared_agent],
      2,
      1
    ));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].queued).toBe(1);
    assert.equal((await state()).errand_count, 2, 'same-count replacement spawns no errand');

    // 4. Reset to 0, then 0 -> 1 with multiple origins -> ambiguous -> uses lift.
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {open_total: 0}, [], 0, 0));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].open_total).toBe(0);
    const countBeforeMulti = (await state()).errand_count;
    f.pushSse('desk', deskEvent(
      ids.tower_suite1_desk,
      {working: 1, open_total: 1, origin_desks: [ids.tower_suite2_desk, '00000000-0000-4000-8000-0000000000ee']},
      [ids.tower_shared_agent],
      1,
      1
    ));
    await expect.poll(async () => (await state()).errand_count).toBe(countBeforeMulti + 1);
    assert.equal((await state()).last_errand_origin, 'lift', 'multiple origins use lift');

    // 5. Full `floor` resync carrying increased open work replays zero errands.
    f.pushSse('desk', deskEvent(ids.tower_suite1_desk, {open_total: 0}, [], 0, 0));
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].open_total).toBe(0);
    const countBeforeResync = (await state()).errand_count;
    const resyncDoc = setDeskWork(
      structuredClone(doc),
      ids.tower_suite1_desk,
      {working: 3, open_total: 3, origin_desks: [ids.tower_suite2_desk]},
      [ids.tower_shared_agent]
    );
    f.pushSse('floor', resyncDoc);
    await expect.poll(async () => (await state()).desks[ids.tower_suite1_desk].open_total).toBe(3);
    assert.equal((await state()).errand_count, countBeforeResync, 'full floor resync replays zero errands');
    assert.deepEqual(f.errors, []);
  } finally {await f.close();}
});
