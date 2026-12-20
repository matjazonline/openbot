// The department Learning tab in its workspace, the desk Learning
// page and the publish view's removed-step practices, as the real router renders them
// (dump_learning_browser_fixtures, dump_learning_publish_browser_fixtures), served with the
// production CSP, htmx, CSS and application scripts. Rust route tests cover persistence and
// authorization; this covers labels, htmx posts, swaps and the browser's own validation.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { chromium, expect } from '@playwright/test';

const directory = process.env.LEARNING_BROWSER_FIXTURES;
assert.ok(directory, 'Run dump_learning_browser_fixtures and dump_learning_publish_browser_fixtures first');
const fixture = name => readFileSync(`${directory}/${name}`);
const root = new URL('../../', import.meta.url);
const csp = readFileSync(new URL('src/adapters/http/security.rs', root), 'utf8').match(/const CSP: &str = "([^"]+)";/)[1];

async function withPage(page, respond, body, { workspace = false, read } = {}) {
  const posts = [];
  const pageUrl = workspace ? fixture('department-url.txt').toString() : '/learning';
  const baseUrl = new URL(pageUrl, 'http://127.0.0.1');
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (url.pathname.startsWith('/assets/')) {
      const name = url.pathname.split('/').at(-1);
      try {
        const bytes = ['app.js', 'theme-init.js'].includes(name) ? fixture(name) : readFileSync(new URL(url.pathname.slice(1), root));
        response.writeHead(200, { 'content-type': name.endsWith('.css') ? 'text/css' : 'text/javascript' }).end(bytes);
      } catch { response.writeHead(404).end(); }
      return;
    }
    if (request.method === 'POST') {
      const chunks = []; for await (const chunk of request) chunks.push(chunk);
      posts.push({ path: url.pathname, query: Object.fromEntries(url.searchParams), form: Object.fromEntries(new URLSearchParams(Buffer.concat(chunks).toString())) });
      const html = await respond(url.pathname, posts.at(-1).form);
      response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(html);
      return;
    }
    const send = name => response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(fixture(name));
    if (workspace) {
      if (url.searchParams.get('company_id') !== baseUrl.searchParams.get('company_id')) {
        response.writeHead(404).end();
        return;
      }
      const custom = await read?.(url);
      if (custom) { send(custom); return; }
      if (url.pathname === baseUrl.pathname) {
        if (url.searchParams.get('part') === 'workspace') {
          send(url.searchParams.get('tab') === 'overview' ? 'department-overview.html' : 'department-poll.html');
          return;
        }
        send(page);
        return;
      }
      const endpoint = url.pathname.split('/').at(-1);
      const fragments = { skills: 'department-skills.html', fold: 'department-fold.html', usage: 'department-usage.html' };
      if (Object.hasOwn(fragments, endpoint)) { send(fragments[endpoint]); return; }
      response.writeHead(404).end();
      return;
    }
    if (request.headers['hx-request']) {
      const custom = await read?.(url);
      if (custom) { send(custom); return; }
      response.writeHead(200, { 'content-type': 'text/html' }).end('');
      return;
    }
    send(page);
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    const tab = await browser.newPage();
    const errors = []; tab.on('pageerror', error => errors.push(error.message));
    await tab.goto(`http://127.0.0.1:${server.address().port}${pageUrl}`);
    await body(tab, posts);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close(); await new Promise(resolve => server.close(resolve));
  }
}

const unlabelled = locator => locator.evaluate(node =>
  [...node.querySelectorAll('input:not([type=hidden]), select, textarea')].filter(field => field.labels.length === 0 && !field.getAttribute('aria-label')).length);

test('department Learning section: mode needs a reason, rules are added and retired, status is shown', async () => {
  await withPage('department.html', path => {
    const endpoint = path.split('/').at(-1);
    const fragments = {
      'learning-mode': 'department-mode.html',
      'learning-pass': 'department-pass.html',
      learnings: 'department-added.html',
      supersede: 'department-edited.html',
      retire: 'department-retired.html',
    };
    return fixture(fragments[endpoint]);
  },
  async (page, posts) => {
    const section = () => page.locator('#department-learning-section');
    const workspace = page.locator('#department-workspace');
    await expect(workspace).toBeVisible();
    await expect(section()).toContainText('public desks always review');
    await expect(section()).toContainText('Active learnings still apply regardless of mode');
    await expect(section()).toContainText('No analysis pass has run yet. Skipped above level: 0');
    assert.equal(await unlabelled(section()), 0, 'every field is labelled');
    // The label wraps the select, so its accessible name includes the options; address it by id.
    const mode = page.locator('#dept-learning-mode');
    assert.deepEqual(await mode.locator('option').evaluateAll(options => options.map(option => option.value)), ['off', 'review', 'auto']);

    // The reason is required: the browser refuses the form before htmx posts it.
    await mode.selectOption('review');
    await page.getByRole('button', { name: 'Save mode' }).click();
    assert.equal(posts.length, 0);
    await page.locator('#dept-learning-reason').fill('Pilot learning');
    await page.getByRole('button', { name: 'Save mode' }).click();
    await expect.poll(() => posts.length).toBe(1);
    assert.match(posts[0].path, /^\/ui\/departments\/[0-9a-f-]+\/learning-mode$/);
    assert.equal(posts[0].form.mode, 'review');
    assert.equal(posts[0].form.reason, 'Pilot learning');
    assert.match(posts[0].form.expected_revision, /^\d+$/);
    // Wait for the swapped section before typing into it: the swap replaces every field.
    await expect(section().getByRole('status')).toContainText('Learning mode saved.');
    await expect(page.locator('#dept-learning-mode')).toHaveValue('review');
    await expect(section()).toContainText('Pass interval');

    await section().locator('#dept-learning-interval').selectOption('21600');
    await section().getByRole('button', { name: 'Save pass settings' }).click();
    await expect.poll(() => posts.length).toBe(2);
    assert.equal(posts[1].form.interval_seconds, '21600');
    await expect(section().getByRole('status')).toContainText('Learning pass configuration saved.');

    // Add a department rule.
    await page.locator('#dept-new-learning-text').fill('Quote prices in EUR.');
    await page.getByRole('button', { name: 'Add rule' }).click();
    await expect.poll(() => posts.length).toBe(3);
    assert.match(posts[2].path, /^\/ui\/departments\/[0-9a-f-]+\/learnings$/);
    assert.deepEqual({ text: posts[2].form.text, level: posts[2].form.access_level }, { text: 'Quote prices in EUR.', level: '0' });
    await expect(section().locator('li', { hasText: 'Quote prices in EUR.' })).toBeVisible();

    const added = section().locator('li', { hasText: 'Quote prices in EUR.' });
    await added.getByText('Edit', { exact: true }).click();
    await added.locator('textarea').fill('Confirm prices in EUR.');
    await added.getByRole('button', { name: 'Save revision' }).click();
    await expect.poll(() => posts.length).toBe(4);
    await expect(section()).toContainText('Confirm prices in EUR.');

    // Retire the seeded rule; it moves to the retired history.
    const seeded = section().locator('li', { hasText: 'Confirm the order number before refunding.' });
    await seeded.getByText('Recent runs', { exact: true }).click();
    await expect(seeded).toContainText('Used in 0 runs.');
    await seeded.getByRole('button', { name: 'Retire' }).click();
    await expect.poll(() => posts.length).toBe(5);
    assert.match(posts[4].path, /^\/ui\/departments\/[0-9a-f-]+\/learnings\/[0-9a-f-]+\/retire$/);
    await expect(section().getByText('Retired history (2)')).toBeVisible();
    await expect(section().locator('li', { hasText: 'Confirm the order number before refunding.' }).getByRole('button', { name: 'Retire' })).toHaveCount(0);
    await expect(section().locator('#department-layer-skills')).not.toContainText('Loading department skills');
    await section().getByRole('link', { name: 'Fold into a skill' }).click();
    await expect(section().getByRole('button', { name: 'Fold into skill', exact: true })).toBeVisible();
  }, { workspace: true });
});

test('department Learning tab shows clearance and cap refusals inline', async () => {
  await withPage('department.html', (_, form) =>
    fixture(form.access_level === '9' ? 'department-clearance.html' : 'department-cap.html'),
  async page => {
    const section = page.locator('#department-learning-section');
    await section.locator('#dept-new-learning-text').fill('Restricted rule');
    await section.locator('#dept-new-learning-level').selectOption('9');
    await section.getByRole('button', { name: 'Add rule' }).click();
    await expect(section.getByRole('alert')).toContainText('below level 9');
    await section.locator('#dept-new-learning-text').fill('Beyond the cap');
    await section.locator('#dept-new-learning-level').selectOption('0');
    await section.getByRole('button', { name: 'Add rule' }).click();
    await expect(section.getByRole('alert')).toContainText('cap');
    await expect(section.getByRole('alert').getByRole('link', { name: 'Fold learnings into a skill' })).toBeVisible();
  }, { workspace: true });
});

test('department Learning tab refreshes a pristine focused mode with its revision', async () => {
  await withPage('department-review.html', () => '', async page => {
    const mode = page.locator('#dept-learning-mode');
    const revision = page.locator('form:has(#dept-learning-mode) input[name=expected_revision]');
    const before = Number(await revision.inputValue());
    await expect(mode).toHaveValue('review');
    await mode.focus();
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await expect(revision).toHaveValue(String(before + 1));
    await expect(mode).toHaveValue('auto');
  }, {
    workspace: true,
    read: url => url.searchParams.get('part') === 'workspace' && 'department-poll-auto.html',
  });
});

test('department Learning tab posts a dirty mode against its original revision', async () => {
  await withPage('department-review.html', () => fixture('department-conflict.html'), async (page, posts) => {
    const form = page.locator('form:has(#dept-learning-mode)');
    const revision = form.locator('input[name=expected_revision]');
    const before = await revision.inputValue();
    await form.locator('#dept-learning-reason').fill('Manager draft');
    const polled = page.waitForResponse(response => new URL(response.url()).searchParams.get('part') === 'workspace');
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await polled;
    await expect(page.locator('#department-workspace')).not.toHaveAttribute('aria-busy', 'true');
    await expect(form.locator('#dept-learning-mode')).toHaveValue('review');
    await expect(form.locator('#dept-learning-reason')).toHaveValue('Manager draft');
    await form.getByRole('button', { name: 'Save mode' }).click();
    await expect.poll(() => posts.length).toBe(1);
    assert.deepEqual(posts[0].form, { expected_revision: before, mode: 'review', reason: 'Manager draft' });
    await expect(page.locator('#department-learning-section').getByRole('alert')).toBeVisible();
    await expect(form.locator('#dept-learning-mode')).toHaveValue('auto');
  }, {
    workspace: true,
    read: url => url.searchParams.get('part') === 'workspace' && 'department-poll-auto.html',
  });
});

test('a late poll keeps a completed Learning write on screen', async () => {
  const poll = Promise.withResolvers();
  await withPage('department.html', () => fixture('department-added.html'), async page => {
    const requested = page.waitForRequest(request => new URL(request.url()).searchParams.get('part') === 'workspace');
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await requested;
    const section = page.locator('#department-learning-section');
    await section.locator('#dept-new-learning-text').fill('Quote prices in EUR.');
    await section.getByRole('button', { name: 'Add rule' }).click();
    try {
      await expect(section).toContainText('Rule added.');
    } finally {
      poll.resolve('department-poll.html');
    }
    await expect(page.locator('#department-workspace')).not.toHaveAttribute('aria-busy', 'true');
    await expect(section).toContainText('Rule added.');
    await expect(section).toContainText('Quote prices in EUR.');
  }, { workspace: true, read: url => url.searchParams.get('part') === 'workspace' && poll.promise });
});

test('leaving the Learning tab lets an accepted write finish', async () => {
  const write = Promise.withResolvers();
  await withPage('department.html', () => write.promise, async (page, posts) => {
    const section = page.locator('#department-learning-section');
    await section.locator('#dept-new-learning-text').fill('Quote prices in EUR.');
    await section.getByRole('button', { name: 'Add rule' }).click();
    await expect.poll(() => posts.length).toBe(1);
    const finished = page.waitForResponse(response => response.request().method() === 'POST');
    try {
      await page.getByRole('navigation', { name: 'Department tabs' }).getByRole('link', { name: 'Overview' }).click();
      await expect(page.locator('.dw-overview')).toBeVisible();
    } finally {
      write.resolve(fixture('department-added.html'));
    }
    const response = await finished;
    assert.equal(response.status(), 200);
    await expect(section).toHaveCount(0);
    await expect(page.locator('.dw-overview')).toBeVisible();
  }, { workspace: true });
});

test('desk Learning page: a members-only desk may choose auto, a public desk may not', async () => {
  await withPage('desk-public.html', () => '', async page => {
    const options = await page.locator('select[name=mode]').locator('option').evaluateAll(list => list.map(option => option.value));
    assert.deepEqual(options, ['', 'off', 'review'], 'public desks always review');
  });
  await withPage('desk.html', () => fixture('desk-mode.html'), async (page, posts) => {
    const card = page.locator('#channel-learning-card');
    assert.equal(await unlabelled(card), 0, 'every field is labelled');
    const mode = card.locator('select[name=mode]');
    assert.deepEqual(await mode.locator('option').evaluateAll(list => list.map(option => option.value)), ['', 'off', 'review', 'auto']);
    await mode.selectOption('auto');
    await card.locator('input[name=reason]').fill('Trusted desk');
    await card.locator('form:has(select[name=mode]) button[type=submit]').click();
    await expect.poll(() => posts.length).toBe(1);
    assert.match(posts[0].path, /^\/ui\/channels\/[0-9a-f-]+\/learning-mode$/);
    assert.deepEqual({ mode: posts[0].form.mode, reason: posts[0].form.reason }, { mode: 'auto', reason: 'Trusted desk' });
    await expect(page.locator('#channel-learning-card select[name=mode]')).toHaveValue('auto');
  });
});

test('workflow fold changes the eligible operands with the selected step', async () => {
  const waitForBeta = Promise.withResolvers();
  await withPage('workflow-fold.html', () => fixture('workflow-fold-gamma.html'), async (page, posts) => {
    const panel = page.locator('#workflow-learnings-panel');
    const selector = panel.locator('#fold-step-key');
    const operands = panel.locator('#fold-operands');
    await expect(operands).toContainText('Visible rule for alpha');
    const beta = page.waitForRequest(request => new URL(request.url()).searchParams.get('step_key') === 'beta');
    await selector.selectOption('beta');
    await beta;
    try {
      await expect(operands).toHaveAttribute('disabled', '');
      await selector.selectOption('gamma');
      await expect(operands).toContainText('Visible rule for gamma');
    } finally {
      waitForBeta.resolve('workflow-fold-beta.html');
    }
    await expect(selector).toHaveValue('gamma');
    await expect(panel.locator('form input[name=step_key]')).toHaveValue('gamma');
    await expect(operands).not.toContainText('Visible rule for beta');
    await expect(operands).not.toContainText('Visible rule for alpha');
    await operands.locator('input[type=checkbox]').first().check();
    await operands.locator('#fold-new-slug').fill('fold-gamma');
    await operands.locator('#fold-new-name').fill('Fold gamma');
    await operands.locator('#fold-instructions').fill('Visible rule for gamma');
    await operands.getByRole('button', { name: 'Fold into skill', exact: true }).click();
    await expect.poll(() => posts.length).toBe(1);
    assert.equal(posts[0].form.step_key, 'gamma');
  }, {
    read: url => {
      const step = url.searchParams.get('step_key');
      if (step === 'beta') return waitForBeta.promise;
      return step === 'gamma' && 'workflow-fold-gamma.html';
    },
  });
});

test('publish view: learnings of a removed step can be moved to the replacement step', async () => {
  const removed = fixture('publish-step.txt').toString();
  await withPage('publish.html', () => '<div id="workflow-pane"><p>Published version 1.</p></div>', async (page, posts) => {
    const block = page.locator('#publish-disappearing-practices');
    await expect(block).toContainText('Steps or labels removed in this version');
    await expect(block).toContainText(`${removed} · 1 rule(s), 0 example(s), 0 step skill(s) — step removed`);
    const choice = block.getByLabel(`Action for step ${removed}`);
    await expect(choice).toHaveValue('');
    assert.deepEqual(
      await choice.locator('option').evaluateAll(list => list.map(option => option.value)),
      ['', 'move:compose', 'retire'],
    );
    await choice.selectOption('move:compose');
    await page.locator('#workflow-preview form[hx-post*="/publish"] button[type=submit]').first().click();
    // Other editor panels post on their own triggers; only the publish request matters here.
    const published = () => posts.filter(post => post.path.endsWith('/publish'));
    await expect.poll(() => published().length).toBe(1);
    assert.match(published()[0].path, /^\/ui\/workflows\/[0-9a-f-]+\/publish$/);
    assert.equal(published()[0].form[`practice_move:${removed}`], 'move:compose');
    await expect(page.locator('#workflow-pane', { hasText: 'Published version 1.' }).first()).toBeVisible();
  });
});
