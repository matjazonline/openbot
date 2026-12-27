// Browser regression for overlapping run reads/writes, using shipped HTMX and the run guard.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { chromium, expect } from '@playwright/test';

const read = path => readFileSync(new URL(`../../${path}`, import.meta.url), 'utf8');
const script = read('src/adapters/http/pages/workflow_runs/mod.rs')
    .split('const WORKFLOW_RUNS_SCRIPT: &str = r#"')[1].split('"#;')[0] +
    '\n' + read('assets/workflow-runs-exploration.js');
const requestErrors = read('src/adapters/http/pages/mailbox.rs')
    .split('const REQUEST_ERROR_SCRIPT: &str = r##"')[1].split('"##;')[0];
const assets = { '/htmx.js': read('assets/htmx-2.0.4.min.js'), '/runs.js': script,
    '/sse.js': read('assets/htmx-ext-sse-2.2.3.js'), '/request-errors.js': requestErrors };
const body = (state, child = 'queued') => `<div id="run-body"><span hidden hx-get="/body" hx-trigger="sse:resync, sse:run-child"
    hx-target="#run-body" hx-swap="outerHTML" hx-sync="#run-body:replace"></span>
    <p id="state">${state}</p><p id="child-state">${child}</p><details id="run-step-finished" hx-preserve="true"><summary>Finished step</summary><p>Output</p></details>
    <details id="run-reconcile" hx-preserve="true"><summary>Record what happened</summary><textarea name="note"></textarea></details>
    <form hx-post="/cancel" hx-target="#run-pane" hx-swap="outerHTML"><button>Cancel</button></form></div>`;

async function harness(render = body) {
    const pending = [];
    const detailReads = [];
    const historyReads = [];
    const runPane = (state, run = 'first') => `<section id="run-pane">${render(state, undefined, run)}</section>`;
    const streams = new Set();
    let connections = 0;
    const server = createServer((request, response) => {
        if (assets[request.url]) {
            response.setHeader('Content-Type', 'text/javascript');
            return response.end(assets[request.url]);
        }
        if (request.url === '/events') {
            response.writeHead(200, { 'Content-Type': 'text/event-stream' });
            response.write('retry: 100\n\nevent: resync\ndata: {}\n\n');
            connections++;
            streams.add(response);
            response.on('close', () => streams.delete(response));
            return;
        }
        if (request.url === '/body') { pending.push(response); return; }
        if (request.url.startsWith('/step/')) { detailReads.push(response); return; }
        if (request.url.startsWith('/history')) { historyReads.push({ url: request.url, response }); return; }
        response.setHeader('Content-Type', 'text/html');
        if (request.url === '/cancel') return response.end(runPane('cancelled'));
        if (request.url === '/other') return response.end(runPane('other run', 'other'));
        response.end(`<!doctype html><html><head><script src="/htmx.js"></script>
            <script src="/sse.js"></script><script defer src="/runs.js"></script></head><body>
            <main hx-ext="sse" sse-connect="/events">${runPane('waiting')}
            <a id="other" hx-get="/other" hx-target="#run-pane" hx-swap="outerHTML" hx-sync="#run-pane:replace">Other run</a>
            </main></body></html>`);
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const errors = [];
    let browser, page;
    try {
        browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
        page = await browser.newPage();
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await expect.poll(() => pending.length).toBe(1);
    } catch (error) {
        // A failed start must close what it opened: a server left listening keeps `node --test` from exiting.
        await browser?.close();
        server.closeAllConnections();
        await new Promise(resolve => server.close(resolve));
        throw error;
    }
    return { page, pending, detailReads, historyReads, streams, connections: () => connections,
        async respond(state, child) {
            await expect.poll(() => pending.length).toBeGreaterThan(0);
            const response = pending.shift();
            response.end(render(state, child));
            await page.waitForTimeout(150);
        },
        async close() {
            await browser.close();
            for (const response of [...streams, ...pending, ...detailReads, ...historyReads.map(read => read.response)]) response.destroy();
            server.closeAllConnections();
            await new Promise(resolve => server.close(resolve));
            assert.deepEqual(errors, []);
        },
    };
}

test('a late body read cannot remove preserved steps after a cancel or navigation', async () => {
    for (const action of ['Cancel', 'Other run']) {
        const h = await harness();
        try {
            // The initial resync GET is held while another response replaces its entire pane.
            await h.page.getByText(action, { exact: true }).click();
            const state = action === 'Cancel' ? 'cancelled' : 'other run';
            await expect(h.page.locator('#state')).toHaveText(state);
            await h.respond('stale waiting');
            await expect(h.page.locator('#state')).toHaveText(state);
            await expect(h.page.locator('#run-step-finished')).toHaveCount(1);
            await expect(h.page.locator('#run-reconcile')).toHaveCount(1);
            assert.equal(h.connections(), 1, 'the event-stream owner remains mounted');
            await expect(h.page.locator('#--htmx-preserve-pantry--')).toHaveCount(0);
        } finally { await h.close(); }
    }
});

test('an actual SSE disconnect reconciles and preserves an unfinished note and disclosure', async () => {
    const h = await harness();
    try {
        await h.respond('waiting');
        await h.page.getByText('Record what happened', { exact: true }).click();
        await h.page.locator('[name=note]').fill('Vendor has not confirmed the result.');
        for (const response of h.streams) response.destroy();
        await expect.poll(h.connections).toBe(2);
        await h.respond('waiting after reconnect');
        await expect(h.page.locator('#state')).toHaveText('waiting after reconnect');
        await expect(h.page.locator('[name=note]')).toHaveValue('Vendor has not confirmed the result.');
        await expect(h.page.locator('#run-reconcile')).toHaveAttribute('open', '');
    } finally { await h.close(); }
});


test('a waiting parent refreshes a child badge on the child wakeup without reconnecting', async () => {
    const h = await harness();
    try {
        await h.respond('waiting for child');
        await expect(h.page.locator('#child-state')).toHaveText('queued');
        for (const response of h.streams) response.write('event: run-child\ndata: child\n\n');
        await h.respond('waiting for child', 'waiting for a decision');
        await expect(h.page.locator('#state')).toHaveText('waiting for child');
        await expect(h.page.locator('#child-state')).toHaveText('waiting for a decision');
        assert.equal(h.connections(), 1);
    } finally { await h.close(); }
});

// The board's region as `run_board` renders it (`board_view_tests.rs` pins these attributes): a
// reload leaf on the toolbar's replace group that reads whatever the toolbar's form holds, a
// filter form that replaces the region, and a card that opens the pane. The server answers what
// it is asked, so the columns name the window and agent the request carried.
const options = (values, chosen) => values.map(value =>
    `<option value="${value}"${value === chosen ? ' selected' : ''}>${value || 'any'}</option>`).join('');
const boardRegion = (window, agent = '', version = 0) => `<div id="run-board">
    <span hidden data-board-wake hx-get="/board" hx-vals='{"reload": "columns"}' hx-trigger="sse:runs, sse:resync, sse:tick, run-selected from:body, board-wake"
        hx-target="#run-board-columns" hx-select="#run-board-columns > section" hx-swap="innerHTML"
        hx-sync="#run-board:replace" hx-include="#run-selected, #run-board-filters"></span>
    <form id="run-board-filters" hx-get="/board" hx-target="#run-board" hx-swap="outerHTML" hx-trigger="change"
        hx-sync="#run-board:replace" hx-include="#run-selected" data-busy="#run-board">
        <input type="hidden" name="part" value="columns">
        <select name="agent_id">${options(['', 'a1'], agent)}</select>
        <select id="run-board-window" name="window">${options(['day', 'week', 'month'], window)}</select>
    </form>
    <div id="run-board-columns"><section><p id="columns-window">${window}</p><p id="columns-agent">${agent}</p><p id="columns-version">${version}</p>
        <a id="card" href="/?run_id=r1" hx-get="/pane" hx-target="#run-pane" hx-swap="outerHTML" hx-sync="#run-pane:replace"
            hx-push-url="/?run_id=r1" data-busy="#run-pane">Card</a></section></div></div>`;

/** `sse`: the page owns a run event stream; `live`: the server answers every board read with the
 * `state.version` it saw when the read arrived, after `delay` ms, recording when each read arrived
 * and whether it was aborted. */
async function boardHarness({ sse = false, live = false, delay = 0 } = {}) {
    const reads = [];
    const panes = [];
    const streams = new Set();
    const state = { version: 0 };
    const server = createServer((request, response) => {
        const url = new URL(request.url, 'http://board');
        if (assets[url.pathname]) {
            response.setHeader('Content-Type', 'text/javascript');
            return response.end(assets[url.pathname]);
        }
        if (url.pathname === '/events') {
            response.writeHead(200, { 'Content-Type': 'text/event-stream' });
            response.write('retry: 100\n\nevent: resync\ndata: {}\n\n');
            streams.add(response);
            response.on('close', () => streams.delete(response));
            return;
        }
        response.setHeader('Content-Type', 'text/html');
        if (url.pathname === '/board') {
            const read = { window: url.searchParams.get('window'), agent: url.searchParams.get('agent_id') || '',
                part: url.searchParams.getAll('part'), reload: url.searchParams.get('reload'),
                at: Date.now(), response, aborted: false };
            request.on('close', () => { read.aborted = !response.writableEnded; });
            reads.push(read);
            if (live) {
                const seen = state.version;
                setTimeout(() => {
                    if (!read.aborted && !response.writableEnded) response.end(boardRegion(read.window, read.agent, seen));
                }, delay);
            }
            return;
        }
        if (url.pathname === '/pane') { panes.push(response); return; }
        const owner = sse ? ' hx-ext="sse" sse-connect="/events"' : '';
        response.end(`<!doctype html><html><head><script src="/htmx.js"></script><script src="/sse.js"></script><script defer src="/runs.js"></script></head>
            <body><main${owner}>${boardRegion('week')}<div id="run-pane"></div></main></body></html>`);
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const errors = [];
    let browser, page;
    try {
        browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
        page = await browser.newPage();
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await page.waitForFunction(() => window.htmx);
    } catch (error) {
        // A failed start must close what it opened: a server left listening keeps `node --test` from exiting.
        await browser?.close();
        server.closeAllConnections();
        await new Promise(resolve => server.close(resolve));
        throw error;
    }
    return { page, reads, state,
        /** Send `name` on every open stream. */
        wake(name = 'runs') {
            for (const response of streams) response.write(`event: ${name}\ndata: {}\n\n`);
        },
        /** Answer the oldest held read that is still open with the region for its own window. */
        async answer(read, version = 0) {
            if (!read.aborted && !read.response.writableEnded) read.response.end(boardRegion(read.window, read.agent, version));
            await page.waitForTimeout(150);
        },
        /** Answer the held pane read, telling the board another run is open. */
        async openPane() {
            await expect.poll(() => panes.length).toBeGreaterThan(0);
            const response = panes.shift();
            response.setHeader('HX-Trigger-After-Settle', 'run-selected');
            response.end('<section id="run-pane"><input type="hidden" id="run-selected" name="run_id" value="r1"><p id="pane">r1</p></section>');
        },
        async close() {
            await browser.close();
            for (const read of reads) read.response.destroy();
            for (const response of [...panes, ...streams]) response.destroy();
            server.closeAllConnections();
            await new Promise(resolve => server.close(resolve));
            assert.deepEqual(errors, []);
        },
    };
}

test('board: two window reads completing out of order show the later choice', async () => {
    const h = await boardHarness();
    try {
        await h.page.locator('#run-board-window').selectOption('day');
        await expect.poll(() => h.reads.length).toBe(1);
        await expect(h.page.locator('#run-board')).toHaveAttribute('aria-busy', 'true');
        await h.page.locator('#run-board-window').selectOption('month');
        await expect.poll(() => h.reads.length).toBe(2);
        await h.answer(h.reads[1]);
        await h.answer(h.reads[0]);
        await expect(h.page.locator('#columns-window')).toHaveText('month');
        await expect(h.page.locator('#run-board-window')).toHaveValue('month');
        await expect(h.page.locator('[aria-busy]')).toHaveCount(0);
    } finally { await h.close(); }
});

test('board: opening a run while a filter read is in flight keeps the chosen filters', async () => {
    const h = await boardHarness();
    try {
        await h.page.locator('[name=agent_id]').selectOption('a1');
        await expect.poll(() => h.reads.length).toBe(1);
        await h.answer(h.reads[0]);
        await h.page.locator('#run-board-window').selectOption('day');
        await expect.poll(() => h.reads.length).toBe(2);
        await h.page.locator('#card').click();
        await expect(h.page.locator('#card')).toHaveAttribute('aria-busy', 'true');
        await h.openPane();
        // The pane's settle wakes the leaf; it waits for the filter read rather than cancel it,
        // then reads what the toolbar holds now, once.
        await h.page.waitForTimeout(300);
        assert.equal(h.reads.length, 2, 'the filter read is not cancelled');
        await h.answer(h.reads[1]);
        await expect.poll(() => h.reads.length).toBe(3);
        assert.deepEqual([h.reads[2].window, h.reads[2].agent, h.reads[2].part], ['day', 'a1', ['columns']]);
        for (const read of [...h.reads]) await h.answer(read);
        await expect(h.page.locator('#columns-window')).toHaveText('day');
        await expect(h.page.locator('#columns-agent')).toHaveText('a1');
        await expect(h.page.locator('#run-board-window')).toHaveValue('day');
        await expect(h.page.locator('#pane')).toHaveText('r1');
        await expect(h.page.locator('[aria-busy]')).toHaveCount(0);
        // Back restores the snapshot taken before the pane swapped in, with no busy mark in it.
        await h.page.goBack();
        await expect(h.page.locator('#run-board')).toHaveCount(1);
        await expect(h.page.locator('[aria-busy]')).toHaveCount(0);
    } finally { await h.close(); }
});

// The list's region as `run_list` renders it (`board_view_tests.rs` pins the leaf): a reload leaf
// and a filter form on one replace group, the leaf reading the form as it is now.
const listRegion = workflow => `<div id="run-list">
    <span hidden hx-get="/list?part=entries" hx-trigger="run-selected from:body"
        hx-target="#run-list-entries" hx-swap="innerHTML" hx-sync="#run-list:replace"
        hx-include="#run-list-shown, #run-selected, #run-list-filters"></span>
    <input type="hidden" id="run-list-shown" name="shown" value="1">
    <form id="run-list-filters" hx-get="/list" hx-target="#run-list" hx-swap="outerHTML" hx-trigger="change"
        hx-sync="#run-list:replace" hx-include="#run-selected">
        <select name="workflow_id">${options(['', 'w1'], workflow)}</select>
    </form>
    <ul id="run-list-entries"><li id="entries-workflow">${workflow}</li></ul></div>`;

test('list: a wake-up during a filter read reads the new filter instead of undoing it', async () => {
    const reads = [];
    const server = createServer((request, response) => {
        const url = new URL(request.url, 'http://list');
        if (assets[url.pathname]) {
            response.setHeader('Content-Type', 'text/javascript');
            return response.end(assets[url.pathname]);
        }
        response.setHeader('Content-Type', 'text/html');
        if (url.pathname === '/list') {
            reads.push({ workflow: url.searchParams.get('workflow_id') || '',
                entries: url.searchParams.get('part') === 'entries', response });
            return;
        }
        response.end(`<!doctype html><html><head><script src="/htmx.js"></script><script defer src="/runs.js"></script></head>
            <body><main>${listRegion('')}</main></body></html>`);
    });
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    const errors = [];
    let browser, page;
    const answer = async read => {
        if (!read.response.writableEnded) {
            read.response.end(read.entries ? `<li id="entries-workflow">${read.workflow}</li>` : listRegion(read.workflow));
        }
        await page.waitForTimeout(150);
    };
    // Launch inside the try: a failed launch must still close the server, or `node --test` never exits.
    try {
        browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
        page = await browser.newPage();
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await page.waitForFunction(() => window.htmx);
        await page.locator('[name=workflow_id]').selectOption('w1');
        await expect.poll(() => reads.length).toBe(1);
        // A run changes while the filter read is held: the wake-up replaces it.
        await page.evaluate(() => htmx.trigger(document.body, 'run-selected'));
        await expect.poll(() => reads.length).toBe(2);
        assert.deepEqual([reads[1].entries, reads[1].workflow], [true, 'w1']);
        for (const read of [...reads]) await answer(read);
        await expect(page.locator('#entries-workflow')).toHaveText('w1');
        await expect(page.locator('[name=workflow_id]')).toHaveValue('w1');
        // And the next wake-up keeps it.
        await page.evaluate(() => htmx.trigger(document.body, 'run-selected'));
        await expect.poll(() => reads.length).toBe(3);
        assert.equal(reads[2].workflow, 'w1');
        await answer(reads[2]);
        await expect(page.locator('#entries-workflow')).toHaveText('w1');
        assert.deepEqual(errors, []);
    } finally {
        await browser?.close();
        for (const read of reads) read.response.destroy();
        server.closeAllConnections();
        await new Promise(resolve => server.close(resolve));
    }
});

test('board: a filter change while a wake-up read is in flight wins', async () => {
    const h = await boardHarness({ sse: true });
    try {
        // The stream's first `resync` wakes the leaf; its read is held.
        await expect.poll(() => h.reads.length).toBe(1);
        assert.equal(h.reads[0].reload, 'columns');
        await h.page.locator('#run-board-window').selectOption('day');
        await expect.poll(() => h.reads.length).toBe(2);
        h.state.version = 1;
        await h.answer(h.reads[1]);
        // The wake-up's late answer, for the old window, must not land on the new board.
        if (!h.reads[0].aborted) h.reads[0].response.end(boardRegion('week', '', 0));
        await h.page.waitForTimeout(200);
        await expect(h.page.locator('#columns-window')).toHaveText('day');
        await expect(h.page.locator('#run-board-window')).toHaveValue('day');
    } finally { await h.close(); }
});

test('board: a burst of run events reads at most once per two seconds and shows the final state', async () => {
    const h = await boardHarness({ sse: true, live: true });
    try {
        await expect.poll(() => h.reads.length).toBe(1);
        await h.page.waitForTimeout(2100);
        const start = Date.now();
        // Thirty changes in 1.5 s: one read at once, one after the burst.
        for (let version = 1; version <= 30; version++) {
            h.state.version = version;
            h.wake('runs');
            await h.page.waitForTimeout(50);
        }
        await expect(h.page.locator('#columns-version')).toHaveText('30', { timeout: 5000 });
        await h.page.waitForTimeout(2500);
        const burst = h.reads.filter(read => read.at >= start);
        assert.ok(burst.length <= 2, `${burst.length} reads for one burst`);
        assert.ok(burst.at(-1).at >= start + 1500, 'the last read follows the last event');
    } finally { await h.close(); }
});

test('board: constant change still reads every two seconds and never starves', async () => {
    const h = await boardHarness({ sse: true, live: true });
    try {
        await expect.poll(() => h.reads.length).toBe(1);
        await h.page.waitForTimeout(2100);
        const start = Date.now();
        for (let version = 1; version <= 60; version++) {
            h.state.version = version;
            h.wake(version % 2 ? 'runs' : 'tick');
            await h.page.waitForTimeout(100);
        }
        await h.page.waitForTimeout(2500);
        await expect(h.page.locator('#columns-version')).toHaveText('60');
        const reads = h.reads.filter(read => read.at >= start).map(read => read.at);
        // About six seconds of change and the trailing read: at least one read per interval.
        assert.ok(reads.length >= 3 && reads.length <= 5, `${reads.length} reads`);
        for (let i = 1; i < reads.length; i++) {
            assert.ok(reads[i] - reads[i - 1] >= 1900, `reads ${reads[i] - reads[i - 1]} ms apart`);
        }
    } finally { await h.close(); }
});

// The shell's phone-pane handler as `mailbox.rs` ships it: from `setRailOpen` to the end of the
// `htmx:beforeSwap` listener that moves the reader to a pane opened in `.ui-pane-detail`.
const shellPane = (() => {
    const mailbox = read('src/adapters/http/pages/mailbox.rs');
    const start = mailbox.indexOf('function setRailOpen(open)');
    const end = mailbox.indexOf('});', mailbox.indexOf("setMobilePane(empty ? 'list' : 'detail');")) + 3;
    return mailbox.slice(start, end);
})();

test('phone: a stream-driven or polled pane reload leaves the reader on the list; opening a run still moves them', async () => {
    const streams = new Set();
    let bodies = 0;
    let polls = 0;
    const server = createServer((request, response) => {
        const url = new URL(request.url, 'http://phone');
        if (url.pathname === '/shell.js') {
            response.setHeader('Content-Type', 'text/javascript');
            return response.end(shellPane);
        }
        if (assets[url.pathname]) {
            response.setHeader('Content-Type', 'text/javascript');
            return response.end(assets[url.pathname]);
        }
        if (url.pathname === '/events') {
            response.writeHead(200, { 'Content-Type': 'text/event-stream' });
            response.write('retry: 100\n\n');
            streams.add(response);
            response.on('close', () => streams.delete(response));
            return;
        }
        response.setHeader('Content-Type', 'text/html');
        if (url.pathname === '/body') { bodies++; return response.end(`<p id="body">body ${bodies}</p>`); }
        if (url.pathname === '/poll') {
            polls++;
            return response.end('<span hidden hx-get="/poll" hx-trigger="every 300ms" hx-target="#poll" hx-swap="innerHTML"></span>');
        }
        if (url.pathname === '/pane') return response.end(paneSection('r2'));
        response.end(`<!doctype html><html><head><script src="/htmx.js"></script><script src="/sse.js"></script></head>
            <body><main hx-ext="sse" sse-connect="/events">
            <div class="ui-pane-list"><a id="open" hx-get="/pane" hx-target="#run-pane" hx-swap="outerHTML">Open</a></div>
            ${paneSection('r1')}</main><script src="/shell.js"></script></body></html>`);
    });
    const paneSection = run => `<section id="run-pane" class="ui-pane-detail"><div id="run-body">
        <span hidden hx-get="/body" hx-trigger="sse:tick" hx-target="#run-body" hx-swap="innerHTML"></span><p>${run}</p></div>
        <div id="poll"><span hidden hx-get="/poll" hx-trigger="every 300ms" hx-target="#poll" hx-swap="innerHTML"></span></div></section>`;
    await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
    // Launch inside the try: a failed launch must still close the server, or `node --test` never exits.
    let browser;
    try {
        browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
        const page = await browser.newPage();
        const errors = [];
        page.on('pageerror', error => errors.push(error.message));
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await expect.poll(() => streams.size).toBe(1);
        // A run is open (the deep link), and the reader goes back to the list.
        await expect.poll(() => page.evaluate(() => document.body.dataset.pane)).toBe('detail');
        await page.evaluate(() => { document.body.dataset.pane = 'list'; });
        for (const response of streams) response.write('event: tick\ndata: {}\n\n');
        await expect.poll(() => bodies).toBe(1);
        const polled = polls;
        await expect.poll(() => polls).toBeGreaterThan(polled + 1);
        assert.equal(await page.evaluate(() => document.body.dataset.pane), 'list', 'a wake-up or a poll is not navigation');
        // The reader opening a run is.
        await page.locator('#open').click();
        await expect.poll(() => page.evaluate(() => document.body.dataset.pane)).toBe('detail');
        assert.deepEqual(errors, []);
    } finally {
        await browser?.close();
        for (const response of streams) response.destroy();
        server.closeAllConnections();
        await new Promise(resolve => server.close(resolve));
    }
});

test('board: reads slower than the interval never overlap and keep landing under constant change', async () => {
    const h = await boardHarness({ sse: true, live: true, delay: 2500 });
    try {
        await expect(h.page.locator('#columns-version')).toHaveText('0', { timeout: 5000 });
        const start = Date.now();
        let landed = 0;
        for (let version = 1; version <= 80; version++) {
            h.state.version = version;
            h.wake('runs');
            await h.page.waitForTimeout(100);
            if (Number(await h.page.locator('#columns-version').textContent()) > 0) landed++;
        }
        assert.ok(landed > 0, 'the board moved while runs kept changing');
        await expect(h.page.locator('#columns-version')).toHaveText('80', { timeout: 10000 });
        const reads = h.reads.filter(read => read.at >= start);
        assert.deepEqual(reads.filter(read => read.aborted).length, 0, 'no read cancelled another');
        for (let i = 1; i < reads.length; i++) {
            // Each read starts only after the previous one settled (2.5 s) and the interval passed.
            assert.ok(reads[i].at - reads[i - 1].at >= 4400, `reads ${reads[i].at - reads[i - 1].at} ms apart`);
        }
    } finally { await h.close(); }
});

test('board: a run change during a filter read is read again after it, on the new leaf', async () => {
    const h = await boardHarness({ sse: true });
    try {
        await expect.poll(() => h.reads.length).toBe(1);
        await h.answer(h.reads[0]);
        await h.page.waitForTimeout(2100);
        await h.page.locator('#run-board-window').selectOption('day');
        await expect.poll(() => h.reads.length).toBe(2);
        // The run changes while the filter read is out; the read had already taken its snapshot.
        h.wake('runs');
        await h.page.waitForTimeout(100);
        assert.equal(h.reads.length, 2, 'held while the board is being read');
        await h.answer(h.reads[1], 0);
        await expect.poll(() => h.reads.length, { timeout: 4000 }).toBe(3);
        assert.equal(h.reads[2].window, 'day');
        await h.answer(h.reads[2], 1);
        await expect(h.page.locator('#columns-version')).toHaveText('1');
        await expect(h.page.locator('#columns-window')).toHaveText('day');
    } finally { await h.close(); }
});

test('board: two quick filter changes do not leave the coalescer waiting for ever', async () => {
    const h = await boardHarness({ sse: true });
    try {
        await expect.poll(() => h.reads.length).toBe(1);
        await h.answer(h.reads[0]);
        await h.page.locator('#run-board-window').selectOption('day');
        await expect.poll(() => h.reads.length).toBe(2);
        await h.page.locator('#run-board-window').selectOption('month');
        await expect.poll(() => h.reads.length).toBe(3);
        await h.answer(h.reads[2]);
        await h.page.waitForTimeout(2100);
        h.wake('runs');
        await expect.poll(() => h.reads.length, { timeout: 4000 }).toBe(4);
        assert.equal(h.reads[3].window, 'month');
    } finally { await h.close(); }
});

test('map modes keep the opened stage, step and scroll, and details load once with a local retry', async () => {
    const browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    try {
        const page = await browser.newPage();
        let requests = 0;
        let release;
        const blocked = new Promise(resolve => { release = resolve; });
        await page.route('http://workflow-map.test/**', async route => {
            const path = new URL(route.request().url()).pathname;
            if (assets[path]) {
                return route.fulfill({ contentType: 'text/javascript', body: assets[path] });
            }
            if (path === '/workspace-error') {
                return route.fulfill({ status: 503, body: 'Workspace unavailable' });
            }
            if (path === '/step') {
                requests++;
                if (requests === 1) {
                    await blocked;
                    return route.fulfill({ status: 503, body: '' });
                }
                return route.fulfill({ contentType: 'text/html', body: '<p>Saved output</p>' });
            }
            await route.fulfill({ contentType: 'text/html', body: `<!doctype html>
                <script src="/htmx.js"></script><script defer src="/runs.js"></script>
                <script defer src="/request-errors.js"></script>
                <div id="request-error-toast" class="hidden"><p id="request-error-message"></p></div>
                <button type="button" hx-get="/workspace-error">Another operation</button>
                <div id="run-body" style="overflow:auto;height:300px">
                <div style="height:120px"></div>
                <div data-workflow-map data-workflow-view="run">
                    <button data-workflow-mode="run" aria-pressed="true">This run</button>
                    <button data-workflow-mode="workflow" aria-pressed="false">Workflow</button>
                    <details open><summary>Outline</summary>
                    <details data-workflow-stage="prepare"><summary>Preparation stage</summary>
                        <details data-workflow-step="prepare-end"><summary>Prepare end</summary>
                            <a data-workflow-activation="latest" href="/step">Activation 2</a>
                        </details>
                    </details>
                    <button data-workflow-reveal="prepare-end">Reveal prepare-end</button></details>
                </div>
                <div style="height:380px"></div>
                <details data-run-execution="latest"><summary>Latest step detail</summary>
                    <div data-run-step-body data-request-error="local" hx-get="/step" hx-trigger="load-run-step" hx-sync="this:drop">
                        <p data-run-step-status role="status">Loading step details…</p>
                        <button data-run-step-retry hidden>Retry</button>
                    </div>
                </details></div>` });
        });
        await page.goto('http://workflow-map.test/');
        const map = page.locator('[data-workflow-map]');
        const stage = map.locator('[data-workflow-stage]');
        const step = stage.locator('[data-workflow-step]');
        await map.getByRole('button', { name: 'Reveal prepare-end' }).click();
        await expect(stage).toHaveAttribute('open', '');
        await expect(step).toHaveAttribute('open', '');
        await expect(step.locator('summary')).toBeFocused();
        const scroller = page.locator('#run-body');
        await scroller.evaluate(element => { element.scrollTop = 90; });
        await map.getByRole('button', { name: 'Workflow', exact: true }).click();
        await expect(map).toHaveAttribute('data-workflow-view', 'workflow');
        await expect(map.getByRole('button', { name: 'Workflow', exact: true })).toHaveAttribute('aria-pressed', 'true');
        await map.getByRole('button', { name: 'This run', exact: true }).click();
        await expect(map).toHaveAttribute('data-workflow-view', 'run');
        assert.equal(await scroller.evaluate(element => element.scrollTop), 90);
        await expect(stage).toHaveAttribute('open', '');
        await expect(step).toHaveAttribute('open', '');
        assert.equal(requests, 0);
        await step.getByRole('link', { name: 'Activation 2' }).click();
        const row = page.locator('[data-run-execution="latest"]');
        const body = row.locator('[data-run-step-body]');
        await expect(body).toHaveAttribute('aria-busy', 'true');
        await expect(row.locator('summary')).toBeFocused();
        release();
        await expect(body.getByRole('status')).toHaveText('Step details are unavailable.');
        await expect(page.locator('#request-error-toast')).toHaveClass('hidden');
        await expect(body).not.toHaveAttribute('aria-busy', 'true');
        await body.getByRole('button', { name: 'Retry' }).click();
        await expect(body.getByText('Saved output')).toBeVisible();
        await row.locator('summary').click();
        await row.locator('summary').click();
        await expect(body.getByText('Saved output')).toBeVisible();
        assert.equal(requests, 2);
        await page.getByRole('button', { name: 'Another operation' }).click();
        await expect(page.locator('#request-error-toast')).not.toHaveClass('hidden');
        await expect(page.locator('#request-error-message')).toContainText('Workspace unavailable');
    } finally { await browser.close(); }
});

const explorationBody = (state, visibility = 'visible', run = 'first') => `<div id="run-body" data-run-id="${run}" data-run-company="our-company" data-run-visibility="${visibility}">
    <span hidden hx-get="/body" hx-trigger="sse:resync, sse:run-child" hx-target="#run-body" hx-swap="outerHTML" hx-sync="#run-body:replace"></span>
    <p id="state">${state}</p>
    <div data-run-scroll>
        ${state === 'cancelled' ? '' : '<form hx-post="/cancel" hx-target="#run-pane" hx-swap="outerHTML"><button data-run-control="cancel">Cancel run</button></form>'}
        <details data-run-disclosure="dependencies"><summary>Agent revisions and workflow versions</summary><p>Current dependencies</p></details>
        <div data-workflow-map data-workflow-view="run">
            <button type="button" data-workflow-mode="run" aria-pressed="true">This run</button>
            <button type="button" data-workflow-mode="workflow" aria-pressed="false">Workflow</button>
            <details open data-run-disclosure="outline"><summary>Outline</summary>
                <details data-workflow-stage="prepare"><summary>Preparation stage</summary>
                    <details data-workflow-step="prepare-end"><summary>Prepare end</summary>
                        <a data-workflow-activation="saved" href="/step/${run}">Activation 2</a>
                    </details>
                </details>
            </details>
        </div>
        <details data-run-execution="saved"><summary>Saved step</summary>
            <button type="button" data-run-map-back hidden>Back to map</button>
            <div data-run-step-body hx-get="/step/${run}" hx-trigger="load-run-step" hx-sync="this:drop">
                <p data-run-step-status role="status">Loading step details…</p>
                <button data-run-step-retry hidden>Retry</button>
            </div>
        </details>
        <details data-run-disclosure="inputs"><summary>Input and parameters</summary><p>Current input</p></details>
    </div></div>`;

function stepResult(text) {
    return `<details data-run-disclosure="attempts"><summary>Worker attempts</summary><p>${text}</p></details>`;
}

async function replyStep(h, text) {
    await expect.poll(() => h.detailReads.length).toBe(1);
    h.detailReads.shift().end(stepResult(text));
}

function wake(h) {
    for (const stream of h.streams) stream.write('event: run-child\ndata: {}\n\n');
}

test('a second same-run refresh carries an open attempt and its focus past an interrupted reread', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        await h.page.getByText('Saved step', { exact: true }).click();
        await replyStep(h, 'Initial attempt payload');
        const summary = h.page.getByText('Worker attempts', { exact: true });
        await summary.click();
        await expect(summary).toBeFocused();
        wake(h);
        await h.respond('refresh 1');
        await expect.poll(() => h.detailReads.length).toBe(1);
        const stale = h.detailReads.shift();
        await expect(h.page.getByText('Initial attempt payload')).toHaveCount(0);
        wake(h);
        await h.respond('refresh 2');
        await replyStep(h, 'New attempt payload');
        stale.end(stepResult('Old attempt payload'));
        await expect(h.page.getByText('New attempt payload')).toBeVisible();
        await expect(h.page.getByText('Old attempt payload')).toHaveCount(0);
        await expect(summary).toBeFocused();
    } finally { await h.close(); }
});

test('an interrupted restore does not reclaim newer focus or reopen a step the viewer closed', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        const row = h.page.getByText('Saved step', { exact: true });
        await row.click();
        await replyStep(h, 'Initial attempt payload');
        await h.page.getByText('Worker attempts', { exact: true }).click();
        wake(h);
        await h.respond('fresh body');
        const unrelated = h.page.getByRole('button', { name: 'Cancel run' });
        await unrelated.focus();
        await unrelated.blur();
        await replyStep(h, 'Refreshed attempt payload');
        await expect(h.page.getByText('Refreshed attempt payload')).toBeVisible();
        await expect(h.page.locator('body')).toBeFocused();

        wake(h);
        await h.respond('restore before closing');
        await expect.poll(() => h.detailReads.length).toBe(1);
        const closedRead = h.detailReads.shift();
        await row.click();
        wake(h);
        await h.respond('still closed');
        closedRead.end(stepResult('Payload for closed step'));
        await expect(h.page.locator('[data-run-execution=saved]')).not.toHaveAttribute('open', '');
        await expect(h.page.getByText('Payload for closed step')).toHaveCount(0);
        assert.equal(h.detailReads.length, 0);
    } finally { await h.close(); }
});

function toolAndHistory(text, includeSecondResult = true) {
    return `<details data-run-disclosure="tool:0:0:arguments"><summary>Arguments</summary><p>${text} first arguments</p></details>
        <details data-run-disclosure="tool:0:0:result"><summary>Result</summary><p>${text} first result</p></details>
        <details data-run-disclosure="tool:0:1:arguments"><summary>Arguments</summary><p>${text} second arguments</p></details>
        ${includeSecondResult ? `<details data-run-disclosure="tool:0:1:result"><summary>Result</summary><p>${text} second result</p></details>` : ''}
        <details data-run-disclosure="agent-history"><summary>Agent history</summary>
            <section id="agent-history-saved" data-run-history-loader hx-get="/history" hx-trigger="intersect once"
                hx-target="this" hx-swap="outerHTML" hx-sync="#agent-history-saved:replace"><p role="status">Loading agent history…</p></section>
        </details>`;
}

const historyPage = `<section id="agent-history-saved" data-run-history-page="/history">
    <ol><li data-history-order="1"><button hx-get="/history?exchange=first" hx-target="#agent-history-saved-detail" hx-swap="outerHTML" hx-sync="#agent-history-saved:replace" hx-disabled-elt="this">Inspect exchange 1</button></li>
    <li data-history-order="2"><button hx-get="/history?exchange=second" hx-target="#agent-history-saved-detail" hx-swap="outerHTML" hx-sync="#agent-history-saved:replace" hx-disabled-elt="this">Inspect exchange 2</button></li></ol>
    <button hx-get="/history" hx-target="#agent-history-saved" hx-swap="outerHTML" hx-sync="#agent-history-saved:replace" hx-disabled-elt="this">Latest exchanges</button>
    <div id="agent-history-saved-detail" data-run-history-inspection></div></section>`;

const restrictedHistoryPage = historyPage.replace(/<button hx-get="[^"]+exchange=.*?<\/button>/g, '');
const restrictedHistoryArticle = '<article id="agent-history-saved-detail" class="space-y-3" aria-live="polite" tabindex="-1" data-run-history-exchange=""><h4>Exchange 2 · Restricted exchange (completed)</h4></article>';

function historyInspection(text, exchange = 'second') {
    return `<article id="agent-history-saved-detail" data-run-history-exchange="${exchange}">
        <details data-run-disclosure="history:${exchange}:input"><summary>Original input</summary><p>${text}</p></details></article>`;
}

async function takeHistory(h, url) {
    await expect.poll(() => h.historyReads.length).toBe(1);
    const read = h.historyReads.shift();
    assert.equal(read.url, url);
    return read.response;
}

async function replyToolStep(h, text, includeSecondResult) {
    await expect.poll(() => h.detailReads.length).toBe(1);
    h.detailReads.shift().end(toolAndHistory(text, includeSecondResult));
}

const inspectExchange = (h, order) => h.page.getByRole('button', { name: `Inspect exchange ${order}` });
const inspectedExchange = h => h.page.locator('[data-run-history-exchange]');

async function openFirstExchange(h) {
    await h.respond('waiting');
    await h.page.getByText('Saved step', { exact: true }).click();
    await replyToolStep(h, 'Initial tools');
    await h.page.getByText('Agent history', { exact: true }).click();
    (await takeHistory(h, '/history')).end(historyPage);
    await inspectExchange(h, 1).click();
    (await takeHistory(h, '/history?exchange=first')).end(historyInspection('Earlier history payload', 'first'));
    await h.page.getByText('Original input', { exact: true }).click();
}

async function refreshHistory(h, state) {
    wake(h);
    await h.respond(state);
    await replyToolStep(h, state);
    (await takeHistory(h, '/history')).end(historyPage);
}

test('agent history loads within the run pane while the outer window stays still', async () => {
    const render = (...args) => explorationBody(...args).replace('<div data-run-scroll>',
        '<div data-run-scroll style="height: 240px; overflow-y: auto">');
    const h = await harness(render);
    try {
        await h.respond('waiting');
        await h.page.getByText('Saved step', { exact: true }).click();
        await expect.poll(() => h.detailReads.length).toBe(1);
        h.detailReads.shift().end(toolAndHistory('Nested tools').replace('<details data-run-disclosure="agent-history">',
            '<div style="height: 760px">Saved tool output</div><details data-run-disclosure="agent-history">'));
        const history = h.page.locator('[data-run-disclosure="agent-history"]');
        await expect(history).not.toHaveAttribute('open', '');
        await history.evaluate(details => { details.open = true; });
        const loader = history.locator('[data-run-history-loader]');
        const before = await loader.evaluate(node => ({
            windowY: window.scrollY,
            clipped: node.getBoundingClientRect().top > node.closest('[data-run-scroll]').getBoundingClientRect().bottom,
        }));
        assert.equal(before.clipped, true);
        assert.equal(h.historyReads.length, 0);
        await loader.scrollIntoViewIfNeeded();
        (await takeHistory(h, '/history')).end(historyPage);
        await expect(inspectExchange(h, 1)).toBeVisible();
        assert.equal(await h.page.evaluate(() => window.scrollY), before.windowY);
        assert.equal(h.historyReads.length, 0);
    } finally { await h.close(); }
});

test('closing the history or activation during its first list read still allows reopening', async () => {
    for (const closeHistory of [true, false]) {
        const h = await harness(explorationBody);
        try {
            await h.respond('waiting');
            const step = h.page.getByText('Saved step', { exact: true });
            const history = h.page.getByText('Agent history', { exact: true });
            await step.click();
            await replyToolStep(h, 'Initial tools');
            await history.click();
            const request = await takeHistory(h, '/history');
            const summary = closeHistory ? history : step;
            await summary.click();
            await expect(summary.locator('..')).not.toHaveAttribute('open', '');
            assert.equal(request.destroyed, false);

            if (closeHistory) {
                request.end(historyPage);
                const hiddenInspect = h.page.locator('button[hx-get="/history?exchange=first"]');
                await expect(hiddenInspect).toHaveCount(1);
                await expect(hiddenInspect).toBeHidden();
                await summary.click();
            } else {
                await summary.click();
                request.end(historyPage);
            }
            await expect(inspectExchange(h, 1)).toBeVisible();
            assert.equal(h.historyReads.length, 0);
            await inspectExchange(h, 1).click();
            (await takeHistory(h, '/history?exchange=first')).end(historyInspection('Loaded after reopening', 'first'));
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'first');
        } finally { await h.close(); }
    }
});

test('reopening retries a failed initial history list and accepts a successful empty history', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        await h.page.getByText('Saved step', { exact: true }).click();
        await replyToolStep(h, 'Initial tools');
        const summary = h.page.getByText('Agent history', { exact: true });
        await summary.click();
        (await takeHistory(h, '/history')).writeHead(500).end('Unavailable');
        await expect(h.page.getByRole('status')).toContainText('Reopen Agent history to retry');
        await summary.click();
        await summary.click();
        (await takeHistory(h, '/history')).end('<section id="agent-history-saved"><p>This step has no recorded agent exchange.</p></section>');
        await expect(h.page.getByText('This step has no recorded agent exchange.')).toBeVisible();
        await summary.click();
        await summary.click();
        await expect(h.page.getByText('This step has no recorded agent exchange.')).toBeVisible();
        assert.equal(h.historyReads.length, 0);
    } finally { await h.close(); }
});

test('a restricted 200 clears both explicit and restored selections through later clearance changes', async () => {
    for (const explicit of [true, false]) {
        const h = await harness(explorationBody);
        try {
            await openFirstExchange(h);
            if (explicit) await inspectExchange(h, 2).click();
            else {
                wake(h);
                await h.respond('restricted now');
                await replyToolStep(h, 'fresh authorised activation');
                (await takeHistory(h, '/history')).end(restrictedHistoryPage);
            }
            (await takeHistory(h, explicit ? '/history?exchange=second' : '/history?exchange=first')).end(restrictedHistoryArticle);
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', '');
            await expect(h.page.getByText('Earlier history payload')).toHaveCount(0);
            wake(h);
            await h.respond('still restricted');
            await replyToolStep(h, 'newest authorised activation');
            (await takeHistory(h, '/history')).end(restrictedHistoryPage);
            await expect(h.page.getByRole('button', { name: 'Latest exchanges' })).toBeVisible();
            await expect(inspectedExchange(h)).toHaveCount(0);
            assert.equal(h.historyReads.length, 0);

            await refreshHistory(h, 'clearance restored');
            await expect(inspectExchange(h, 1)).toBeVisible();
            await expect(inspectedExchange(h)).toHaveCount(0);
            assert.equal(h.historyReads.length, 0);
            await inspectExchange(h, 1).click();
            (await takeHistory(h, '/history?exchange=first')).end(historyInspection('New explicit choice after restored clearance', 'first'));
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'first');
        } finally { await h.close(); }
    }
});

test('empty fresh history forgets the previous exchange selection', async () => {
    const emptySections = [
        '<section id="agent-history-saved"><p>This step has no recorded agent exchange.</p></section>',
        '<section id="agent-history-saved" data-run-history-page="/history"><ol><li>No inspectable exchanges in this page.</li></ol><div data-run-history-inspection></div></section>',
    ];
    for (const section of emptySections) {
        const h = await harness(explorationBody);
        try {
            await openFirstExchange(h);
            wake(h);
            await h.respond('history emptied');
            await replyToolStep(h, 'fresh step');
            (await takeHistory(h, '/history')).end(section);
            await expect(h.page.getByText(/This step has no recorded agent exchange|No inspectable exchanges/)).toBeVisible();
            await expect(inspectedExchange(h)).toHaveCount(0);
            assert.equal(h.historyReads.length, 0);
            await refreshHistory(h, 'history available again');
            await expect(inspectExchange(h, 1)).toBeVisible();
            await expect(inspectedExchange(h)).toHaveCount(0);
            assert.equal(h.historyReads.length, 0);
        } finally { await h.close(); }
    }
});

test('a newer explicit exchange wins over an automatic reread in both arrival orders', async () => {
    for (const obsoleteFirst of [true, false]) {
        const h = await harness(explorationBody);
        try {
            await openFirstExchange(h);
            await refreshHistory(h, 'fresh history list');
            const obsolete = await takeHistory(h, '/history?exchange=first');
            await inspectExchange(h, 2).click();
            const latest = await takeHistory(h, '/history?exchange=second');
            await expect.poll(() => obsolete.destroyed).toBe(true);
            if (obsoleteFirst) {
                obsolete.end(historyInspection('Obsolete automatic article', 'first'));
                await expect(inspectedExchange(h)).toHaveCount(0);
            }
            latest.end(historyInspection('Latest explicit article'));
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'second');
            if (!obsoleteFirst) obsolete.end(historyInspection('Obsolete automatic article', 'first'));
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'second');
            await expect(h.page.getByText('Obsolete automatic article')).toHaveCount(0);
        } finally { await h.close(); }
    }
});

test('pending explicit history selection survives repeated refreshes with the current authority', async () => {
    const h = await harness(explorationBody);
    try {
        await openFirstExchange(h);
        await inspectExchange(h, 2).click();
        const pending = await takeHistory(h, '/history?exchange=second');
        await expect(inspectExchange(h, 2)).toBeDisabled();
        await expect(h.page.locator('body')).toBeFocused();
        await refreshHistory(h, 'first fresh body');
        const replaced = await takeHistory(h, '/history?exchange=second');
        await refreshHistory(h, 'second fresh body');
        const newest = await takeHistory(h, '/history?exchange=second');
        pending.end(historyInspection('Detached explicit article'));
        replaced.end(historyInspection('Detached automatic article'));
        await expect(inspectedExchange(h)).toHaveCount(0);
        newest.end(historyInspection('Current authorised article'));
        await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'second');
        await expect(inspectExchange(h, 2)).toBeFocused();
        await expect(h.page.getByText('Detached explicit article')).toHaveCount(0);

        await inspectExchange(h, 1).click();
        const removed = await takeHistory(h, '/history?exchange=first');
        await refreshHistory(h, 'selected exchange now denied');
        (await takeHistory(h, '/history?exchange=first')).writeHead(404).end('Unavailable');
        removed.end(historyInspection('Previously authorised article', 'first'));
        await expect(inspectedExchange(h)).toHaveCount(0);
        await refreshHistory(h, 'denied exchange stays cleared');
        await expect(inspectExchange(h, 1)).toBeVisible();
        assert.equal(h.historyReads.length, 0);
        await expect(inspectedExchange(h)).toHaveCount(0);
    } finally { await h.close(); }
});

test('pending history does not reclaim focus after a newer action, explicit blur or background click', async () => {
    for (const change of ['new focus', 'blur', 'background']) {
        const h = await harness(explorationBody);
        try {
            await openFirstExchange(h);
            await inspectExchange(h, 2).click();
            const pending = await takeHistory(h, '/history?exchange=second');
            await expect(inspectExchange(h, 2)).toBeDisabled();
            const other = h.page.getByRole('button', { name: 'Cancel run' });
            if (change === 'background') await h.page.locator('#state').click();
            else {
                await other.focus();
                if (change === 'blur') await other.blur();
            }
            await refreshHistory(h, 'fresh history after new focus');
            (await takeHistory(h, '/history?exchange=second')).end(historyInspection('Current authorised article'));
            pending.end(historyInspection('Detached explicit article'));
            await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', 'second');
            const expected = change === 'new focus' ? other : h.page.locator('body');
            await expect(expected).toBeFocused();
        } finally { await h.close(); }
    }
});

test('a fresh history response cannot restore focus to a withdrawn Inspect button', async () => {
    const h = await harness(explorationBody);
    try {
        await openFirstExchange(h);
        await inspectExchange(h, 2).click();
        const pending = await takeHistory(h, '/history?exchange=second');
        await expect(inspectExchange(h, 2)).toBeDisabled();
        wake(h);
        await h.respond('exchange access withdrawn');
        await replyToolStep(h, 'fresh step');
        (await takeHistory(h, '/history')).end(restrictedHistoryPage);
        (await takeHistory(h, '/history?exchange=second')).end(restrictedHistoryArticle);
        pending.end(historyInspection('Detached explicit article'));
        await expect(inspectedExchange(h)).toHaveAttribute('data-run-history-exchange', '');
        await expect(inspectExchange(h, 2)).toHaveCount(0);
        await expect(h.page.locator('body')).toBeFocused();
    } finally { await h.close(); }
});

test('closing history, leaving a run or choosing the history list discards a pending inspection', async () => {
    for (const transition of ['close', 'navigate', 'list', 'deny']) {
        const h = await harness(explorationBody);
        try {
            await openFirstExchange(h);
            await inspectExchange(h, 2).click();
            const old = await takeHistory(h, '/history?exchange=second');
            const title = h.page.getByText('Agent history', { exact: true });
            if (transition === 'navigate') {
                await h.page.locator('#other').click();
                await expect(h.page.locator('#run-body')).toHaveAttribute('data-run-id', 'other');
            } else if (transition === 'close') {
                await title.click();
                wake(h);
                await h.respond('fresh closed history');
                await replyToolStep(h, 'fresh closed step');
                await expect(title.locator('..')).not.toHaveAttribute('open', '');
            } else if (transition === 'list') {
                await h.page.getByRole('button', { name: 'Latest exchanges' }).click();
                const oldPage = await takeHistory(h, '/history');
                await refreshHistory(h, 'fresh list');
                oldPage.end(historyPage);
            } else {
                old.writeHead(403).end('Unavailable');
                await expect(inspectedExchange(h)).toHaveCount(0);
                await refreshHistory(h, 'revoked access');
            }
            if (transition !== 'deny') old.end(historyInspection('Discarded response'));
            await expect(h.page.getByText('Discarded response')).toHaveCount(0);
            await expect(inspectedExchange(h)).toHaveCount(0);
            assert.equal(h.historyReads.length, 0);
        } finally { await h.close(); }
    }
});

test('fresh scoped tool and history reads restore only matching open disclosures', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        await h.page.getByText('Saved step', { exact: true }).click();
        await replyToolStep(h, 'Old');
        const disclosure = key => h.page.locator(`details[data-run-disclosure="${key}"]`);
        await disclosure('tool:0:0:arguments').locator('summary').click();
        await disclosure('tool:0:1:result').locator('summary').click();
        await disclosure('agent-history').locator('summary').click();
        (await takeHistory(h, '/history')).end(historyPage);
        await h.page.getByRole('button', { name: 'Inspect exchange 2' }).click();
        (await takeHistory(h, '/history?exchange=second')).end(historyInspection('Previous history payload'));
        const historySummary = disclosure('history:second:input').locator('summary');
        await historySummary.click();

        wake(h);
        await h.respond('refresh with fresh calls');
        await replyToolStep(h, 'Fresh', false);
        const staleHistory = await takeHistory(h, '/history');
        await expect(h.page.getByText('Fresh first arguments')).toBeVisible();
        await expect(disclosure('tool:0:1:result')).toHaveCount(0);
        await expect(disclosure('tool:0:0:result')).not.toHaveAttribute('open', '');
        await expect(disclosure('tool:0:1:arguments')).not.toHaveAttribute('open', '');
        await expect(disclosure('agent-history')).toHaveAttribute('open', '');
        await expect(h.page.getByText('Previous history payload')).toHaveCount(0);

        wake(h);
        await h.respond('refresh while history is loading');
        await replyToolStep(h, 'Newest');
        (await takeHistory(h, '/history')).end(historyPage);
        (await takeHistory(h, '/history?exchange=second')).end(historyInspection('Newest history payload'));
        staleHistory.end(historyPage);
        await expect(h.page.getByText('Newest history payload')).toBeVisible();
        await expect(historySummary).toBeFocused();
        await expect(disclosure('tool:0:1:result')).not.toHaveAttribute('open', '');

        wake(h);
        await h.respond('fresh history authorization');
        await replyToolStep(h, 'Revoked');
        (await takeHistory(h, '/history')).end(historyPage);
        (await takeHistory(h, '/history?exchange=second')).writeHead(404).end('Unavailable');
        await expect(disclosure('history:second:input')).toHaveCount(0);
        await expect(h.page.getByText('Newest history payload')).toHaveCount(0);
        await h.page.getByRole('button', { name: 'Inspect exchange 1' }).click();
        (await takeHistory(h, '/history?exchange=first')).end(historyInspection('Different authorised exchange', 'first'));
        await expect(disclosure('history:first:input')).not.toHaveAttribute('open', '');

        wake(h);
        await h.respond('history restoration before a new choice');
        await replyToolStep(h, 'New choice');
        (await takeHistory(h, '/history')).end(historyPage);
        const superseded = await takeHistory(h, '/history?exchange=first');
        await h.page.getByRole('button', { name: 'Inspect exchange 2' }).click();
        (await takeHistory(h, '/history?exchange=second')).end(historyInspection('Viewer-selected exchange'));
        superseded.end(historyInspection('Superseded exchange', 'first'));
        await expect(disclosure('history:second:input')).toHaveCount(1);
        await expect(disclosure('history:first:input')).toHaveCount(0);
    } finally { await h.close(); }
});

test('resync keeps authorised dependencies and cancel focus without submitting the action', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        await h.page.getByText('Agent revisions and workflow versions').click();
        const cancel = h.page.getByRole('button', { name: 'Cancel run' });
        const cancelPosts = [];
        h.page.on('request', request => { if (request.method() === 'POST') cancelPosts.push(request.url()); });
        await cancel.focus();
        wake(h);
        await h.respond('still waiting');
        await expect(h.page.getByText('Current dependencies')).toBeVisible();
        await expect(cancel).toBeFocused();
        assert.equal(cancelPosts.length, 0);
        wake(h);
        await h.respond('cancelled');
        await expect(cancel).toHaveCount(0);
        await expect(h.page.locator('body')).toBeFocused();
        assert.equal(cancelPosts.length, 0);
    } finally { await h.close(); }
});

test('reconnect restores an open map and attempt from fresh same-run markup and clears restricted details', async () => {
    const h = await harness(explorationBody);
    try {
        await expect(h.page.locator('#state')).toHaveText('waiting');
        await h.respond('changed before subscription');
        await expect(h.page.locator('#state')).toHaveText('changed before subscription');
        await h.page.getByRole('button', { name: 'Workflow', exact: true }).click();
        await h.page.getByText('Preparation stage', { exact: true }).click();
        await h.page.getByText('Prepare end', { exact: true }).click();
        await h.page.getByRole('link', { name: 'Activation 2' }).click();
        await replyStep(h, 'Old attempt payload');
        await h.page.getByText('Worker attempts', { exact: true }).click();
        const inputs = h.page.locator('[data-run-disclosure="inputs"]');
        await inputs.locator('summary').click();
        const otherFocus = h.page.locator('#other');
        await otherFocus.evaluate(node => node.tabIndex = 0);
        await otherFocus.focus();

        for (const stream of h.streams) stream.destroy();
        await expect.poll(h.connections).toBe(2);
        await h.respond('resolved while disconnected');
        await expect(h.page.locator('#state')).toHaveText('resolved while disconnected');
        await expect(h.page.getByRole('button', { name: 'Workflow', exact: true })).toHaveAttribute('aria-pressed', 'true');
        await expect(h.page.locator('[data-workflow-stage="prepare"]')).toHaveAttribute('open', '');
        await expect(h.page.locator('[data-workflow-step="prepare-end"]')).toHaveAttribute('open', '');
        await expect(inputs).toHaveAttribute('open', '');
        await expect(otherFocus).toBeFocused();
        await expect(h.page.getByText('Old attempt payload')).toHaveCount(0);
        await replyStep(h, 'Fresh attempt payload');
        await expect(h.page.getByText('Fresh attempt payload')).toBeVisible();
        const back = h.page.getByRole('button', { name: 'Back to map', exact: true });
        await expect(back).toBeVisible();
        await back.focus();
        await h.page.keyboard.press('Enter');
        await expect(h.page.getByRole('link', { name: 'Activation 2' })).toBeFocused();

        wake(h);
        await h.respond('restricted now', 'restricted');
        await expect(h.page.locator('#state')).toHaveText('restricted now');
        await expect(h.page.locator('[data-run-execution="saved"]')).not.toHaveAttribute('open', '');
        await expect(h.page.getByText('Fresh attempt payload')).toHaveCount(0);
        assert.equal(h.detailReads.length, 0);
        wake(h);
        await expect.poll(() => h.pending.length).toBe(1);
        h.pending.shift().writeHead(404).end('Unavailable');
        await expect(h.page.getByRole('status')).toHaveText('This run is unavailable.');
        await expect(h.page.locator('[data-workflow-map]')).toHaveCount(0);
    } finally { await h.close(); }
});

test('out-of-order updates and a late detail read cannot move exploration to another run', async () => {
    const h = await harness(explorationBody);
    try {
        await h.respond('waiting');
        await h.page.getByRole('button', { name: 'Workflow', exact: true }).click();
        await h.page.getByText('Preparation stage', { exact: true }).click();
        await h.page.getByText('Saved step', { exact: true }).click();
        await expect.poll(() => h.detailReads.length).toBe(1);
        const firstDetail = h.detailReads.shift();

        wake(h);
        await expect.poll(() => h.pending.length).toBe(1);
        const older = h.pending.shift();
        wake(h);
        await h.respond('latest body');
        older.end(explorationBody('old body'));
        await expect(h.page.locator('#state')).toHaveText('latest body');
        await expect(h.page.locator('[data-workflow-stage="prepare"]')).toHaveAttribute('open', '');
        await expect(h.page.getByRole('button', { name: 'Workflow', exact: true })).toHaveAttribute('aria-pressed', 'true');
        const restored = h.page.locator('[data-run-execution="saved"]');
        await expect(restored).toHaveAttribute('open', '');
        await expect(restored.locator('[data-run-step-body]')).toHaveAttribute('data-step-load', 'loading');
        await expect.poll(() => h.detailReads.length).toBe(1);
        const pending = h.detailReads.shift();

        await h.page.locator('#other').click();
        await expect(h.page.locator('#state')).toHaveText('other run');
        firstDetail.end(stepResult('Old detail'));
        pending.end(stepResult('Late detail'));
        await expect(h.page.locator('[data-workflow-stage="prepare"]')).not.toHaveAttribute('open', '');
        await expect(h.page.getByRole('button', { name: 'This run', exact: true })).toHaveAttribute('aria-pressed', 'true');
        await expect(h.page.locator('[data-run-execution="saved"]')).not.toHaveAttribute('open', '');
        await expect(h.page.getByText('Late detail')).toHaveCount(0);
        await expect(h.page.getByText('Old detail')).toHaveCount(0);
    } finally { await h.close(); }
});
