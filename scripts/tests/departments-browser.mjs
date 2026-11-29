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
  if (q.get('limit') === (!detail && view === 'map' ? '100' : '50')) q.delete('limit');
  q.sort();
  return `${url.pathname}?${q}`;
};
const pages = new Map(JSON.parse(read('manifest.json')).map(entry => [normalize(entry.url), entry.file]));
// Leads, members, runs and attention items: the live export has its own manifest and ids.
const livePages = new Map(JSON.parse(read('live/manifest.json')).map(entry => [normalize(entry.url), `live/${entry.file}`]));
const liveIds = JSON.parse(read('live/ids.json'));
const asset = name => existsSync(new URL(`assets/${name}`, root)) ? readFileSync(new URL(`assets/${name}`, root)) : null;

async function setup(path, {noAbort = false, clock = false, viewport = {width: 1600, height: 1000}, colorScheme = 'light', reducedMotion = 'no-preference', live = false} = {}) {
  const state = {hold: false, pending: [], reads: [], member: false, fail: false, deny: false, wrongCompany: false};
  const send = (response, url) => {
    const file = state.member ? 'member.html'
      : state.wrongCompany ? pages.get(normalize(`/ui/departments?company_id=${ids.other}`))
      : (live ? livePages : pages).get(normalize(url));
    if (!file) {response.writeHead(404).end(`No exported page for ${normalize(url)}`); return;}
    const html = read(file).toString();
    const body = url.searchParams.has('part') ? html.match(/<main id="department-workspace"[\s\S]*?<\/main>/)[0] : html;
    response.writeHead(200, {'content-type': 'text/html', 'content-security-policy': csp, 'cache-control': 'private, no-store'}).end(body);
  };
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const name = url.pathname.replace(/^\/assets\//, '');
    if (url.pathname === '/assets/app.js' || url.pathname === '/assets/theme-init.js') {
      response.writeHead(200, {'content-type': 'text/javascript'}).end(read(name)); return;
    }
    if (url.pathname.startsWith('/assets/') && asset(name)) {
      const type = name.endsWith('.css') ? 'text/css' : name.endsWith('.js') ? 'text/javascript' : `image/${name.split('.').at(-1)}`;
      response.writeHead(200, {'content-type': type}).end(asset(name)); return;
    }
    if (url.pathname.startsWith('/assets/') || url.pathname === '/favicon.ico') {response.writeHead(204).end(); return;}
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
  const browser = await chromium.launch();
  const close = async () => {
    for (const item of state.pending) item.response.destroy();
    await browser.close();
    await new Promise(resolve => server.close(resolve));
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
    await page.addInitScript(({noAbort}) => {
      const timers = new Set(), set = window.setTimeout, clear = window.clearTimeout;
      window.__departmentTimers = timers;
      window.setTimeout = (callback, delay, ...args) => {
        const handle = set(() => {timers.delete(handle); callback(...args);}, delay);
        if (delay === 30000) timers.add(handle);
        return handle;
      };
      window.clearTimeout = handle => {timers.delete(handle); clear(handle);};
      if (noAbort) XMLHttpRequest.prototype.abort = function () { this.dispatchEvent(new ProgressEvent('abort')); };
    }, {noAbort});
    await page.goto(`http://127.0.0.1:${server.address().port}${path}`);
    return {page, state, errors, close};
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
