const assert = require('node:assert/strict');
const http = require('node:http');
const path = require('node:path');
const { readFileSync } = require('node:fs');
const { chromium, expect: assertions } = require('@playwright/test');
const expect = assertions.configure({ timeout: 15000 });
const upstream = 'http://127.0.0.1:53626';
const { WV_TRIAGE_COMPANY: company, WV_TRIAGE_RUN: run, WV_PROOF: out,
    WORKFLOW_TRIAGE_BROWSER_PASSWORD: password } = process.env;

function deferred() {
    let resolve;
    const promise = new Promise(settle => { resolve = settle; });
    return { promise, resolve };
}

const routeTimeout = description => new Promise((_, reject) => {
    setTimeout(() => reject(new Error(`The production ${description} response did not arrive`)), 45000).unref();
});

const streams = new Set();
const proxy = http.createServer((request, response) => {
    const outgoing = http.request(new URL(request.url, upstream), { method: request.method, headers: request.headers }, incoming => {
        response.writeHead(incoming.statusCode, incoming.headers);
        if ((incoming.headers['content-type'] || '').startsWith('text/event-stream')) {
            const stream = { incoming, response };
            streams.add(stream);
            response.on('close', () => { streams.delete(stream); incoming.destroy(); });
        }
        incoming.pipe(response);
    });
    outgoing.on('error', () => response.destroy());
    request.pipe(outgoing);
});

async function login(page, base) {
    await page.addInitScript(() => document.addEventListener('htmx:load', event => {
        if (event.detail.elt === document.body) document.body.dataset.browserHtmxReady = '';
    }));
    await page.goto(base + '/login');
    await expect(page.locator('body')).toHaveAttribute('data-browser-htmx-ready', '');
    await page.locator('[name=email_or_username]').fill('workflow_owner');
    await page.locator('[name=password]').fill(password);
    const pending = page.waitForResponse(response => response.request().method() === 'POST' &&
        new URL(response.url()).pathname === '/api/user/login');
    await page.locator('form[hx-post="/api/user/login"] [type=submit]').click();
    const response = await pending;
    assert(response.ok(), 'fixture owner login succeeded');
    await page.waitForURL(url => !url.pathname.endsWith('/login'));
}

async function refresh(page, active) {
    const old = await active.elementHandle();
    await expect.poll(() => streams.size, { timeout: 15000 }).toBeGreaterThan(0);
    for (const stream of [...streams]) { stream.incoming.destroy(); stream.response.destroy(); }
    await page.waitForFunction(body => !body.isConnected, old, { timeout: 15000 });
    await expect(active).toBeVisible();
}

async function inspectToolRun(page, base) {
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(`${base}/ui/workflow-runs?company_id=${company}&run_id=${run}`);
    const active = page.locator(`#run-body[data-run-id="${run}"]`);
    await expect(active.locator('[data-workflow-step=task] > summary')).toContainText('done');
    const dependencies = active.locator('[data-run-disclosure=dependencies]');
    await dependencies.locator('summary').click();
    const mapStep = active.locator('[data-workflow-step=task]');
    await mapStep.locator('summary').first().click();
    const link = mapStep.getByRole('link', { name: /Activation .+latest/ });
    const execution = await link.getAttribute('data-workflow-activation');
    await link.click();
    const loader = active.locator(`[data-run-execution="${execution}"] [data-run-step-body]`);
    await expect(loader).toHaveAttribute('data-step-load', 'ready');
    await expect(loader).toContainText('both accepted');
    console.log('PASS the production run is complete and the selected activation shows the saved worker result');
    const argumentsPanels = loader.locator('details[data-run-disclosure^="tool:"][data-run-disclosure$=":arguments"]');
    const resultPanels = loader.locator('details[data-run-disclosure^="tool:"][data-run-disclosure$=":result"]');
    await expect(argumentsPanels).toHaveCount(2);
    await expect(resultPanels).toHaveCount(2);
    await argumentsPanels.first().locator('summary').click();
    await expect(argumentsPanels.first().locator('pre')).toContainText('/first');
    await resultPanels.last().locator('summary').click();
    const historyPanel = loader.locator('details[data-run-disclosure=agent-history]');
    await verifyHistoryListReopen(page, active, loader, historyPanel, execution);
    const inspect = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 2', exact: true });
    await inspect.click();
    const article = historyPanel.locator('[data-run-history-exchange]');
    const exchange = await article.getAttribute('data-run-history-exchange');
    await expect(article).toContainText('Exchange 2');
    const input = article.getByText('Original input', { exact: true });
    await input.click();
    await expect(article.locator('details[open]')).toContainText('current task');
    const attempts = loader.locator('[data-run-disclosure=attempts]');
    const summary = attempts.locator('summary');
    await summary.click();
    await expect(summary).toBeFocused();

    const delayed = [];
    await page.route(url => url.pathname === `/ui/workflow-runs/${run}/steps/${execution}`, async route => {
        const gate = delayed.shift();
        if (!gate) return route.continue();
        const response = await route.fetch();
        gate.arrived.resolve();
        await gate.release.promise;
        await route.fulfill({ response }).catch(() => {});
    });
    const first = { arrived: deferred(), release: deferred() };
    const second = { arrived: deferred(), release: deferred() };
    delayed.push(first, second);
    try {
        await refresh(page, active);
        await expect.poll(() => delayed.length).toBe(1);
        await Promise.race([first.arrived.promise, routeTimeout('first retained activation')]);
        await expect(summary).toHaveCount(0);
        await refresh(page, active);
        await expect.poll(() => delayed.length).toBe(0);
        await Promise.race([second.arrived.promise, routeTimeout('second retained activation')]);
        second.release.resolve();
        await expect(loader).toHaveAttribute('data-step-load', 'ready');
        await expect(summary).toBeFocused();
        await expect(attempts).toHaveAttribute('open', '');
        await expect(dependencies).toHaveAttribute('open', '');
        await expect(argumentsPanels.first()).toHaveAttribute('open', '');
        await expect(argumentsPanels.last()).not.toHaveAttribute('open', '');
        await expect(resultPanels.first()).not.toHaveAttribute('open', '');
        await expect(resultPanels.last()).toHaveAttribute('open', '');
        await expect(historyPanel).toHaveAttribute('open', '');
        await expect(article).toHaveAttribute('data-run-history-exchange', exchange);
        await expect(article.locator('details[open]')).toContainText('current task');
        console.log('PASS production Agent step kept the worker-attempt focus and correct per-call and history disclosures through two real SSE replacements');
        await summary.scrollIntoViewIfNeeded();
        await page.screenshot({ path: path.join(out, 'worker-attempts.png') });
        await input.scrollIntoViewIfNeeded();
        await page.screenshot({ path: path.join(out, 'agent-history.png') });
    } finally {
        first.release.resolve();
        second.release.resolve();
    }
    await expect(summary).toBeFocused();
    await replayHistorySelection(page, active, historyPanel, execution, base);
    await replayRestrictedHistory(page, active, historyPanel, execution, base);
    assert.deepEqual(errors, []);
}

async function replayHistorySelection(page, active, historyPanel, execution, base) {
    const article = historyPanel.locator('[data-run-history-exchange]');
    const first = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 1', exact: true });
    const second = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 2', exact: true });
    const firstId = new URL(await first.getAttribute('hx-get'), base).searchParams.get('exchange');
    const secondId = new URL(await second.getAttribute('hx-get'), base).searchParams.get('exchange');
    assert(firstId && secondId && firstId !== secondId, 'two real exchange identities');
    const needed = new Map();
    const gates = [];
    await page.route(url => url.pathname === `/ui/workflow-runs/${run}/steps/${execution}/history` &&
        url.searchParams.has('exchange'), async route => {
        const exchange = new URL(route.request().url()).searchParams.get('exchange');
        const queue = needed.get(exchange);
        const gate = queue?.shift();
        if (!gate) return route.continue();
        const response = await route.fetch();
        gate.arrived.resolve(response.status());
        await gate.release.promise;
        await route.fulfill({ response }).catch(() => {});
    });
    function hold(exchange) {
        const gate = { arrived: deferred(), release: deferred() };
        if (!needed.has(exchange)) needed.set(exchange, []);
        needed.get(exchange).push(gate);
        gates.push(gate);
        return gate;
    }
    async function authorised(gate) {
        assert.equal(await Promise.race([gate.arrived.promise, routeTimeout('authorised exchange')]), 200);
    }
    try {
        for (const obsoleteFirst of [true, false]) {
            await first.click();
            await expect(article).toHaveAttribute('data-run-history-exchange', firstId);
            const old = hold(firstId);
            await refresh(page, active);
            await authorised(old);
            const chosen = hold(secondId);
            await second.click();
            await authorised(chosen);
            if (obsoleteFirst) {
                old.release.resolve();
                await expect(article).toHaveCount(0);
            }
            chosen.release.resolve();
            await expect(article).toHaveAttribute('data-run-history-exchange', secondId);
            if (!obsoleteFirst) old.release.resolve();
            await expect(article).toHaveAttribute('data-run-history-exchange', secondId);
        }
        console.log('PASS a new explicit exchange wins in both delivery orders on the real authorised history route');
        await first.click();
        await expect(article).toHaveAttribute('data-run-history-exchange', firstId);
        const original = hold(secondId);
        await second.focus();
        await page.keyboard.press('Enter');
        await authorised(original);
        await expect(second).toBeDisabled();
        await expect(page.locator('body')).toBeFocused();
        const reread = hold(secondId);
        await refresh(page, active);
        await authorised(reread);
        const current = hold(secondId);
        await refresh(page, active);
        await authorised(current);
        original.release.resolve();
        reread.release.resolve();
        await expect(article).toHaveCount(0);
        current.release.resolve();
        await expect(article).toHaveAttribute('data-run-history-exchange', secondId);
        await expect(second).toBeFocused();
        console.log('PASS explicit exchange selection and its keyboard focus survive two real same-run SSE refreshes');
        await article.scrollIntoViewIfNeeded();
        await page.screenshot({ path: path.join(out, 'selected-exchange.png') });
    } finally {
        for (const gate of gates) gate.release.resolve();
    }
}

async function verifyHistoryListReopen(page, active, loader, historyPanel, execution) {
    const queue = [];
    await page.route(url => url.pathname === `/ui/workflow-runs/${run}/steps/${execution}/history` &&
        !url.searchParams.has('exchange'), async route => {
        const gate = queue.shift();
        if (!gate) return route.continue();
        const response = await route.fetch();
        gate.arrived.resolve(response.status());
        await gate.release.promise;
        await route.fulfill({ response }).catch(() => {});
    });
    const gates = Array.from({ length: 2 }, () => ({ arrived: deferred(), release: deferred() }));
    const inspect = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 1', exact: true });
    const historySummary = historyPanel.locator('summary').first();
    const initialLoader = historyPanel.locator('[data-run-history-loader]');
    await expect(initialLoader).toHaveAttribute('hx-trigger', 'intersect once');
    try {
        queue.push(gates[0]);
        await historySummary.click();
        await initialLoader.scrollIntoViewIfNeeded();
        assert.equal(await Promise.race([gates[0].arrived.promise, routeTimeout('first history list')]), 200);
        console.log('PASS the first real history list arrived while its display was held');
        await historySummary.click();
        await expect(historyPanel).not.toHaveAttribute('open', '');
        gates[0].release.resolve();
        await expect(historyPanel.locator('[data-run-history-page]')).toHaveCount(1);
        await expect(inspect).toBeHidden();
        await historySummary.click();
        await expect(inspect).toBeVisible();

        queue.push(gates[1]);
        await refresh(page, active);
        assert.equal(await Promise.race([gates[1].arrived.promise, routeTimeout('history list after activation refresh')]), 200);
        const row = loader.locator('..');
        const stepSummary = row.locator(':scope > summary');
        await stepSummary.click();
        await expect(row).not.toHaveAttribute('open', '');
        await stepSummary.click();
        gates[1].release.resolve();
        await expect(inspect).toBeVisible();
        console.log('PASS the real first history list remains usable after closing history and after closing the activation');
    } finally {
        for (const gate of gates) gate.release.resolve();
    }
}

async function replayRestrictedHistory(page, active, historyPanel, execution, base) {
    const article = historyPanel.locator('[data-run-history-exchange]');
    const first = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 1', exact: true });
    const second = historyPanel.locator('[data-run-history-page] > ol').getByRole('button', { name: 'Inspect exchange 2', exact: true });
    const firstId = new URL(await first.getAttribute('hx-get'), base).searchParams.get('exchange');
    const secondId = new URL(await second.getAttribute('hx-get'), base).searchParams.get('exchange');
    const historyPath = `/ui/workflow-runs/${run}/steps/${execution}/history`;
    const inspections = [];
    let nextRestricted;
    page.on('request', request => {
        const url = new URL(request.url());
        if (url.pathname === historyPath && url.searchParams.has('exchange')) inspections.push(url.searchParams.get('exchange'));
    });
    await page.route(url => url.pathname === historyPath && url.searchParams.has('exchange'), async route => {
        const requested = new URL(route.request().url()).searchParams.get('exchange');
        if (requested !== nextRestricted) return route.fallback();
        nextRestricted = undefined;
        const response = await route.fetch();
        assert.equal(response.status(), 200);
        const actual = await response.text();
        const id = actual.match(/<article id="([^"]+)"/)?.[1];
        assert(id, 'use the real authorised route and its existing inspection target');
        // Supply the production restricted projection at the browser boundary. The focused Rust
        // authority fixture separately verifies the backend projection after a member demotion.
        const restricted = `<article id="${id}" class="space-y-3" aria-live="polite" tabindex="-1" data-run-history-exchange=""><h4 class="font-semibold">Exchange 2 · Restricted exchange (completed)</h4></article>`;
        await route.fulfill({ status: 200, contentType: 'text/html', body: restricted });
    });
    for (const explicit of [true, false]) {
        await first.click();
        await expect(article).toHaveAttribute('data-run-history-exchange', firstId);
        if (explicit) {
            nextRestricted = secondId;
            await second.click();
        } else {
            await second.click();
            await expect(article).toHaveAttribute('data-run-history-exchange', secondId);
            nextRestricted = secondId;
            await refresh(page, active);
        }
        await expect(article).toHaveAttribute('data-run-history-exchange', '');
        await expect(article).toContainText('Restricted exchange (completed)');
        const previous = inspections.length;
        await refresh(page, active);
        await expect(second).toBeVisible();
        await expect(article).toHaveCount(0);
        assert.equal(inspections.length, previous, 'a successful restricted projection clears the selected exchange');
    }
    await second.click();
    await expect(article).toHaveAttribute('data-run-history-exchange', secondId);
    console.log('PASS the real run page clears explicit and restored history selections after a restricted HTTP 200 fixture, then accepts a fresh explicit choice');
}

(async () => {
    await new Promise(resolve => proxy.listen(0, '127.0.0.1', resolve));
    const base = `http://127.0.0.1:${proxy.address().port}`;
    const browser = await chromium.launch({ channel: 'chrome', headless: true });
    let assertionsPassed = false;
    try {
        const page = await browser.newPage({ viewport: { width: 1400, height: 950 } });
        await login(page, base);
        const served = await page.request.get(base + '/assets/app.js');
        assert(served.ok());
        assert((await served.body()).includes(readFileSync('assets/workflow-runs-exploration.js')));
        console.log('PASS the real tool run uses the final shipped exploration script byte-for-byte');
        try {
            await inspectToolRun(page, base);
            assertionsPassed = true;
        } catch (error) {
            await page.screenshot({path: path.join(out, 'failed-stage.png')}).catch(() => {});
            throw error;
        }
    } finally {
        for (const stream of [...streams]) { stream.incoming.destroy(); stream.response.destroy(); }
        proxy.closeAllConnections();
        proxy.close();
        let shutdownTimer;
        const shutdownTimedOut = new Promise(resolve => { shutdownTimer = setTimeout(() => resolve(true), 5000); });
        const timedOut = await Promise.race([browser.close().then(() => false), shutdownTimedOut]);
        clearTimeout(shutdownTimer);
        if (timedOut && assertionsPassed) {
            console.log('All assertions passed. The closed HTTP proxy is detached, and the disposable Chrome shutdown reached its five-second bound.');
            process.exit(0);
        }
        if (timedOut) process.exit(1);
        console.log('The browser and disposable HTTP proxy closed cleanly.');
    }
})().catch(error => { console.error(error); process.exitCode = 1; });
