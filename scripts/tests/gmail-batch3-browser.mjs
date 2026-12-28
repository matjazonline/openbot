// The Rust fixture starts the production browser handlers, authenticated session, and real worker.
import assert from 'node:assert/strict';
import { chromium, expect } from '@playwright/test';

const origin = process.env.GMAIL_BROWSER_ORIGIN;
const theme = process.env.GMAIL_BROWSER_THEME;
const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH });
try {
  const page = await browser.newPage({ colorScheme: theme });
  const session = process.env.GMAIL_BROWSER_COOKIE.replace(/^session=/, '');
  await page.context().addCookies([{ name: 'session', value: session, url: origin }]);
  await page.addInitScript(theme => {
    localStorage.setItem('ui_theme', theme);
    document.addEventListener('DOMContentLoaded', () => document.documentElement.dataset.theme = theme);
  }, theme);
  await page.route('**/*', route => route.request().url().startsWith(origin) ? route.continue() : route.abort());

  const runBody = page.locator('#run-body');
  async function awaitState(state) {
    await expect.poll(async () => {
      await page.reload();
      return await runBody.locator(".badge").first().innerText();
    }, { timeout: 12000 }).toContain(state);
  }
  async function openStep(name) {
    await runBody.locator('details[data-run-execution] > summary')
      .filter({ has: page.getByText(name, { exact: true }) }).click();
  }
  async function start(label = 'Start', confirm = false) {
    const previous = page.url();
    const form = page.getByRole('button', { name: label, exact: true }).locator('xpath=ancestor::form');
    if (confirm) await form.getByLabel('Confirm recipient').check();
    await form.getByLabel('I accept Gmail MCP screening').check();
    await Promise.all([
      page.waitForURL(url => url.href !== previous && url.searchParams.has('run_id')),
      form.getByRole('button', { name: label, exact: true }).click(),
    ]);
  }
  async function openSearch() {
    await page.goto(origin + process.env.GMAIL_BROWSER_BINDING_RUNS);
    await page.getByRole('link', { name: 'Start Gmail workflow' }).click();
  }
  async function insertQuery(length) {
    const query = page.getByLabel('Gmail query');
    const text = '😀'.repeat(length);
    await query.focus();
    await page.keyboard.insertText(text);
    assert.ok(await query.inputValue() === text, `Query must retain all ${length} Unicode scalars`);
  }

  await openSearch();
  await insertQuery(256);
  await start();
  await awaitState('succeeded');
  await openStep('search');
  await page.getByRole('link', { name: /Next search page/ }).click();
  await start();
  await awaitState('succeeded');

  await openSearch();
  await insertQuery(257);
  await page.getByLabel('I accept Gmail MCP screening').check();
  const rejected = page.waitForResponse(response =>
    response.request().method() === 'POST'
    && new URL(response.url()).pathname === '/ui/workflow-runs/gmail-selection');
  await page.getByRole('button', { name: 'Start', exact: true }).click();
  const refusal = await rejected;
  assert.equal(refusal.status(), 400);
  assert.equal(refusal.headers().location, undefined);

  await openSearch();
  await page.getByLabel('Gmail query').fill('subject:Thursday');
  await start();
  await awaitState('succeeded');
  await openStep('search');
  await page.getByRole('link', { name: /Next search page/ }).click();
  await start();
  await awaitState('succeeded');
  await openStep('search');
  await expect(page.getByRole('link', { name: /Choose a thread/ })).toHaveCount(1);
  await expect(runBody.locator(`a[href*="binding_id=${process.env.GMAIL_BROWSER_OTHER_THREAD}"]`)).toHaveCount(0);
  await page.getByRole('link', { name: /Choose a thread/ }).click();
  await expect(page.getByRole('heading', { name: 'Open thread T' })).toBeVisible();
  await start();
  await awaitState('succeeded');
  const threadUrl = page.url();
  await openStep('thread');
  await expect(page.getByRole('link', { name: /Choose a message to reply to/ })).toHaveCount(1);
  await expect(runBody.locator(`a[href*="binding_id=${process.env.GMAIL_BROWSER_OTHER_DRAFT}"]`)).toHaveCount(0);
  await page.getByRole('link', { name: /Choose a message to reply to/ }).click();
  const choice = page.locator('form').filter({ has: page.getByRole('heading', { name: /Message B · ben@example.test/ }) });
  await choice.getByLabel('Confirm recipient').check();
  await choice.getByLabel('I accept Gmail MCP screening').check();
  const replay = await choice.evaluate(form => ({
    url: form.action,
    body: new URLSearchParams(new FormData(form)).toString(),
  }));
  await choice.getByRole('button', { name: 'Start', exact: true }).click();
  await awaitState('waiting');
  const replyUrl = page.url();
  const replayUrl = await page.evaluate(async ({url, body}) => {
    const result = await fetch(url, { method: 'POST', headers: {'Content-Type': 'application/x-www-form-urlencoded'}, body });
    return result.url;
  }, replay);
  assert.equal(replayUrl, replyUrl);
  const review = runBody.locator('a[href^="/ui/workflow-decisions/"]').first();
  try {
    await review.click({ timeout: 5000 });
  } catch {
    throw new Error(`Waiting run does not expose a decision link: ${await runBody.innerText()}`);
  }
  const decisionUrl = page.url();
  await expect(page.locator('#workflow-decision')).toContainText('Canary reply body for Thursday');
  await expect(page.locator('#workflow-decision')).toContainText('ben@example.test');
  await expect(page.locator('#workflow-decision pre')).toHaveText('Canary reply body for Thursday <soon>');
  await expect(page.locator('#workflow-decision soon')).toHaveCount(0);
  await expect(page.locator('#workflow-decision dt').filter({ hasText: /^Connection$/ }).locator('xpath=following-sibling::dd[1]')).toHaveText(process.env.GMAIL_BROWSER_CONNECTION);
  await expect(page.locator('#workflow-decision')).toHaveAttribute('hx-history', 'false');
  await page.getByRole('button', { name: 'Submit decision: approve', exact: true }).click();
  await expect(page.locator('#workflow-decision')).toContainText('Decision submitted');
  await page.goto(replyUrl);
  await awaitState('succeeded');
  await openStep('save');
  await expect(runBody).toContainText('Draft saved');
  await expect(runBody).toContainText('draft-1');
  await expect(runBody).toHaveAttribute('hx-history', 'false');

  const path = new URL(threadUrl).pathname + new URL(threadUrl).search;
  // Reproduce the original HTMX policy against the same production markup in an isolated tab.
  const baseline = await browser.newPage({ colorScheme: theme });
  try {
    await baseline.context().addCookies([{ name: 'session', value: session, url: origin }]);
    await baseline.route('**/*', route => route.request().url().startsWith(origin) ? route.continue() : route.abort());
    await baseline.goto(replyUrl);
    const oldBody = baseline.locator('#run-body');
    await oldBody.locator('details[data-run-execution] > summary')
      .filter({ has: baseline.getByText('save', { exact: true }) }).click();
    await expect(oldBody).toContainText('Canary reply body for Thursday');
    await baseline.evaluate(() => {
      for (const element of document.querySelectorAll('[hx-history="false"]')) {
        element.removeAttribute('hx-history');
      }
    });
    await baseline.locator(`a[href="${path}"][hx-push-url]`).first().click();
    await baseline.waitForURL(threadUrl);
    await expect.poll(() => baseline.evaluate(() => localStorage.getItem('htmx-history-cache') || ''))
      .toContain('Canary reply body for Thursday');
  } finally {
    await baseline.close();
  }
  const otherRun = page.locator(`a[href="${path}"][hx-push-url]`).first();
  await otherRun.click();
  await page.waitForURL(threadUrl);
  const run = new URL(replyUrl).searchParams.get('run_id');
  const changed = await page.request.post(`${origin}/__fixture/clearance/${run}`);
  assert.equal(changed.status(), 204);
  await page.goBack();
  await expect(runBody).toContainText('Restricted run content');
  await expect(runBody).not.toContainText('Canary reply body for Thursday');
  assert.ok(!(await page.evaluate(() => localStorage.getItem('htmx-history-cache') || '')).includes('Canary reply body for Thursday'));
  const company = new URL(replyUrl).searchParams.get('company_id');
  const summary = await page.request.get(`${origin}/api/companies/${company}/workflow-runs/${run}`);
  assert.equal(summary.status(), 200);
  const exported = await summary.text();
  assert.ok(!exported.includes('Canary reply body for Thursday') && !exported.includes('draft-1'));
  const protectedPage = await page.goto(decisionUrl);
  assert.match(protectedPage.headers()['cache-control'] ?? '', /no-store/);
  await expect(page.locator('#workflow-decision')).toContainText('Restricted run content');
  await expect(page.locator('#workflow-decision')).not.toContainText('Canary reply body for Thursday');
  await page.goto(threadUrl);
  const oldThread = new URL(threadUrl).searchParams.get('run_id');
  await runBody.getByRole('button', { name: 'Rerun', exact: true }).click();
  await page.waitForURL(url => url.searchParams.get('rerun_of') === oldThread);
  await page.getByLabel('Thread ID', { exact: true }).fill('T');
  await start();
  await awaitState('succeeded');
  console.log(`Gmail ${theme} browser scalar limits, workflow, history, and fresh read rerun passed`);
} finally {
  await browser.close();
}
