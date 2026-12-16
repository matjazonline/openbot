// Feedback learning (plan/.archive/feedback-learning 06): the department Learning section, the desk Learning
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

/// Serves `page` for every GET and the response named by `respond(path)` for every POST.
async function withPage(page, respond, body) {
  const posts = [];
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
      response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(respond(url.pathname));
      return;
    }
    // Lazy panels (layer skills, recent use) are out of scope here.
    if (request.headers['hx-request']) { response.writeHead(200, { 'content-type': 'text/html' }).end(''); return; }
    response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(fixture(page));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    const tab = await browser.newPage();
    const errors = []; tab.on('pageerror', error => errors.push(error.message));
    await tab.goto(`http://127.0.0.1:${server.address().port}/learning`);
    await body(tab, posts);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close(); await new Promise(resolve => server.close(resolve));
  }
}

const unlabelled = locator => locator.evaluate(node =>
  [...node.querySelectorAll('input:not([type=hidden]), select, textarea')].filter(field => field.labels.length === 0 && !field.getAttribute('aria-label')).length);

test('department Learning section: mode needs a reason, rules are added and retired, status is shown', async () => {
  await withPage('department.html', path =>
    fixture(path.endsWith('/learning-mode') ? 'department-mode.html' : path.endsWith('/retire') ? 'department-retired.html' : 'department-added.html'),
  async (page, posts) => {
    const section = () => page.locator('#department-learning-section');
    await expect(section()).toContainText('public desks always review');
    await expect(section()).toContainText('Active learnings still apply regardless of mode');
    await expect(section()).toContainText('No analysis pass has run yet. Skipped above level: 0 · Dropped signals: 0');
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

    // Add a department rule.
    await page.locator('#dept-new-learning-text').fill('Quote prices in EUR.');
    await page.getByRole('button', { name: 'Add rule' }).click();
    await expect.poll(() => posts.length).toBe(2);
    assert.match(posts[1].path, /^\/ui\/departments\/[0-9a-f-]+\/learnings$/);
    assert.deepEqual({ text: posts[1].form.text, level: posts[1].form.access_level }, { text: 'Quote prices in EUR.', level: '0' });
    await expect(section().locator('li', { hasText: 'Quote prices in EUR.' })).toBeVisible();

    // Retire the seeded rule; it moves to the retired history.
    const seeded = section().locator('li', { hasText: 'Confirm the order number before refunding.' });
    await seeded.getByRole('button', { name: 'Retire' }).click();
    await expect.poll(() => posts.length).toBe(3);
    assert.match(posts[2].path, /^\/ui\/departments\/[0-9a-f-]+\/learnings\/[0-9a-f-]+\/retire$/);
    await expect(section().getByText('Retired history (1)')).toBeVisible();
    await expect(section().locator('li', { hasText: 'Confirm the order number before refunding.' }).getByRole('button', { name: 'Retire' })).toHaveCount(0);
  });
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
