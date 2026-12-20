// Real Rust markup, shipped JS/CSS and HTMX. Rust route tests cover persistence and authorization.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFileSync } from 'node:fs';
import { chromium, expect } from '@playwright/test';

const directory = process.env.SKILL_BUNDLE_BROWSER_FIXTURES;
assert.ok(directory, 'Run dump_skill_bundle_browser_fixtures first');
const fixture = name => readFileSync(`${directory}/${name}`);
const root = new URL('../../', import.meta.url);
const csp = readFileSync(new URL('src/adapters/http/security.rs', root), 'utf8').match(/const CSP: &str = "([^"]+)";/)[1];

test('skill ZIP uploads retain multipart bytes and show progress, success and failure in both themes', async () => {
  const writes = [];
  const pending = new Set();
  let release;
  let outcome = 'success.html';
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    if (request.method === 'POST') {
      const chunks = []; for await (const chunk of request) chunks.push(chunk);
      writes.push({ path: url.pathname, body: Buffer.concat(chunks), type: request.headers['content-type'] });
      pending.add(response);
      await new Promise(resolve => { release = resolve; });
      pending.delete(response);
      response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(fixture(outcome));
      return;
    }
    if (url.pathname.startsWith('/assets/')) {
      const name = url.pathname.split('/').at(-1);
      try {
        const bytes = ['app.js', 'theme-init.js'].includes(name) ? fixture(name) : readFileSync(new URL(url.pathname.slice(1), root));
        response.writeHead(200, { 'content-type': name.endsWith('.css') ? 'text/css' : 'text/javascript' }).end(bytes);
      } catch { response.writeHead(404).end(); }
      return;
    }
    response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp })
      .end(fixture(url.pathname.endsWith('/bundle/files') ? 'files.html' : 'page.html'));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  // Launch inside the try: a failed launch must still close the server, or `node --test` never exits.
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    const page = await browser.newPage();
    const errors = []; page.on('pageerror', error => errors.push(error.message));
    for (const theme of ['dark', 'light']) {
      await page.goto(`http://127.0.0.1:${server.address().port}/skills`);
      await page.evaluate(theme => document.documentElement.setAttribute('data-theme', theme), theme);
      const form = () => page.locator('form[hx-encoding="multipart/form-data"]');
      const button = () => form().locator('button[type=submit]');
      const before = writes.length;
      await button().click();
      assert.equal(writes.length, before, 'invalid native form starts no request');
      await expect(form()).not.toHaveClass(/htmx-request/);
      await expect(page.getByText('scripts/check.py', { exact: false }).last()).toBeVisible();
      for (const result of ['success.html', 'failure.html']) {
        outcome = result;
        await form().locator('input[type=file]').setInputFiles({ name: 'skill.zip', mimeType: 'application/zip', buffer: fixture('skill.zip') });
        await button().click();
        await expect.poll(() => writes.length).toBe(before + (result === 'success.html' ? 1 : 2));
        await expect(form()).toHaveClass(/htmx-request/);
        await expect(button()).toBeDisabled();
        await expect(page.locator('#skill-editor button[type=submit]')).toBeDisabled();
        await expect(button()).toContainText('Importing');
        await expect(button().getByText('Importing…', { exact: true })).toBeVisible();
        const submitted = writes.at(-1);
        assert.match(submitted.type, /^multipart\/form-data; boundary=/);
        assert.ok(submitted.body.includes(fixture('skill.zip')), 'exact ZIP bytes reach multipart body');
        assert.ok(submitted.body.includes(Buffer.from('name="bundle"; filename="skill.zip"')));
        assert.ok(submitted.body.includes(Buffer.from('name="expected_revision_id"')), 'replace form sends expected_revision_id');
        release();
        await expect(page.getByText(result === 'success.html' ? 'Skill directory imported.' : 'Invalid skill ZIP. Choose another file.', { exact: true })).toBeVisible();
        await expect(page.locator('#skill-revision-history')).toBeVisible();
        await expect(page.locator('#skill-where-used')).toBeVisible();
        await expect(form()).not.toHaveClass(/htmx-request/);
        await expect(button()).toBeEnabled();
        await expect(page.locator('#skill-editor button[type=submit]')).toBeEnabled();
      }
    }
    assert.deepEqual(errors, []);
  } finally {
    release?.(); for (const response of pending) response.destroy();
    await browser?.close(); await new Promise(resolve => server.close(resolve));
  }
});

test('skill revision history compares two revisions and restores an older one through htmx', async () => {
  const requests = [];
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
    const chunks = []; for await (const chunk of request) chunks.push(chunk);
    requests.push({ method: request.method, path: url.pathname, query: Object.fromEntries(url.searchParams), form: Object.fromEntries(new URLSearchParams(Buffer.concat(chunks).toString())) });
    const name = url.pathname.endsWith('/diff') ? 'skill-diff.html'
      : url.pathname.endsWith('/restore') ? 'skill-restored.html'
      : url.pathname.endsWith('/bundle/files') ? 'files.html' : 'skill-history.html';
    response.writeHead(200, { 'content-type': 'text/html', 'content-security-policy': csp }).end(fixture(name));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    const page = await browser.newPage();
    const errors = []; page.on('pageerror', error => errors.push(error.message));
    await page.goto(`http://127.0.0.1:${server.address().port}/skills`);
    const history = page.locator('#skill-revision-history');
    await expect(history.getByRole('heading', { name: 'Revision history (2)' })).toBeVisible();
    await expect(history.locator('.badge', { hasText: 'current' })).toHaveCount(1);
    // Only the older revision offers a restore; the current one cannot be restored onto itself.
    await expect(history.getByRole('button', { name: 'Restore' })).toHaveCount(1);
    // The form loads the chosen pair only when comparison is requested.
    await expect(page.locator('#skill-revision-diff')).toBeEmpty();
    const compare = history.locator('form[hx-get$="/diff"]');
    const [from, to] = await compare.locator('select').evaluateAll(selects => selects.map(select => select.value));
    await compare.getByRole('button', { name: 'Compare' }).click();
    await expect(page.locator('#skill-revision-diff')).toContainText('photos');
    await expect.poll(() => requests.filter(request => request.path.endsWith('/diff')).length).toBe(1);
    const diff = requests.find(request => request.path.endsWith('/diff'));
    assert.deepEqual({ from: diff.query.from, to: diff.query.to }, { from, to });
    // Restore posts the revision with the current revision as the expected one and swaps the section.
    await history.getByRole('button', { name: 'Restore' }).click();
    await expect(page.getByText('Skill revision restored.', { exact: true })).toBeVisible();
    const restore = requests.find(request => request.path.endsWith('/restore'));
    assert.equal(restore.method, 'POST');
    assert.match(restore.path, /\/revisions\/[0-9a-f-]+\/restore$/);
    assert.equal(restore.form.expected_revision_id, to, 'the current revision is the expected one');
    const restored = page.locator('#skill-revision-history');
    await expect(restored.getByRole('heading', { name: 'Revision history (3)' })).toBeVisible();
    await expect(restored).toContainText('Restored from Rev #1');
    await expect(restored.getByRole('button', { name: 'Restore' })).toHaveCount(2);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close(); await new Promise(resolve => server.close(resolve));
  }
});
