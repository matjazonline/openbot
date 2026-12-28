import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";

const fixtures = process.env.MEETINGS_BROWSER_FIXTURES;
assert.ok(fixtures, "Export native meetings fixtures first");
const ids = JSON.parse(readFileSync(join(fixtures, "ids.json")));
const csp = readFileSync("src/adapters/http/security.rs", "utf8").match(/const CSP: &str = "([^"]+)";/)[1];
const routes = new Map(ids.pages.map(([name, path]) => [path, name]));
const origin = "http://127.0.0.1";

async function start(t, opts = {}) {
    const calls = [];
    let finishUpload;
    let panelReads = 0;
    let releaseFirstPanel;
    let finishJoin;
    let finishCalendarSave;
    let calendarSaves = 0;
    let statusReads = 0;
    const recordings = new Map();
    const streamScopes = [];
    const panelScopes = [];
    const chunks = [];
    const peers = new Set();
    const server = createServer(async (req, res) => {
        const url = new URL(req.url, origin);
        const requestPath = url.pathname + url.search;
        if (opts.mailbox && requestPath === opts.mailbox.path) {
            res.writeHead(200, {
                "content-type": "text/html; charset=utf-8", "content-security-policy": csp
            }).end(readFileSync(join(opts.mailbox.fixtures, "page.html")));
            return;
        }
        if (opts.mailbox && requestPath === opts.mailbox.workspace) {
            const html = readFileSync(join(fixtures, "room-fragment.html"), "utf8")
                .replaceAll(ids.company, opts.mailbox.company).replaceAll(ids.room, opts.mailbox.room);
            res.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(html);
            return;
        }
        const file = routes.get(requestPath);
        if (file) {
            let html = readFileSync(join(fixtures, file), "utf8");
            if (file === "recorder.html" && opts.byteLimit) {
                html = html.replace(/data-byte-limit="\d+"/, `data-byte-limit="${opts.byteLimit}"`);
            }
            res.writeHead(200, {
                "content-type": "text/html; charset=utf-8",
                "content-security-policy": csp,
                "cache-control": "no-store"
            }).end(html);
            return;
        }
        if (/^\/assets\/[a-zA-Z0-9._-]+$/.test(url.pathname)) {
            try {
                const type = url.pathname.endsWith(".js") ? "text/javascript" :
                    url.pathname.endsWith(".css") ? "text/css" : "image/png";
                const filename = url.pathname.split("/").at(-1);
                const path = ["app.js", "theme-init.js"].includes(filename)
                    ? join(opts.mailbox?.fixtures || fixtures, filename) : url.pathname.slice(1);
                res.writeHead(200, { "content-type": type }).end(readFileSync(path));
                return;
            } catch (_) {
                res.end();
                return;
            }
        }
        if (url.pathname === "/ui/meetings/events") {
            res.writeHead(200, { "content-type": "text/event-stream" }).write(": connected\n\n");
            peers.add(res);
            streamScopes.push(url.searchParams.get("after_id"));
            if (opts.older) res.write("retry: 10\nevent: meetings\ndata: current\n\n");
            res.on("close", () => peers.delete(res));
            return;
        }
        if (opts.mailbox && ["/ui/events", "/ui/threads/events"].includes(url.pathname)) {
            res.writeHead(200, { "content-type": "text/event-stream" }).write(": connected\n\n");
            return;
        }
        if (url.pathname === "/ui/meetings/panel") {
            panelReads += 1;
            panelScopes.push(url.searchParams.get("after_id"));
            if (opts.older) {
                res.writeHead(200, { "content-type": "text/html" }).end(
                    url.searchParams.has("after_id") ? "<p>Reconciled older page</p>" : "<p>Wrong first page</p>"
                );
            } else if (opts.holdPanel && panelReads === 1) {
                releaseFirstPanel = () => {
                    if (!res.writableEnded && !res.destroyed) res.writeHead(404).end();
                };
            } else {
                res.writeHead(200, { "content-type": "text/html" }).end("<p>Live meetings reconciled</p>");
            }
            return;
        }
        if (url.pathname.startsWith("/api/companies/")) {
            const payload = [];
            for await (const part of req) payload.push(part);
            const bytes = Buffer.concat(payload);
            calls.push([req.method, url.pathname, req.headers["idempotency-key"], bytes]);
            if (opts.calendar && url.pathname.endsWith("/calendar-accounts")) {
                res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify([
                    { id: ids.desk, provider: "google_calendar", label: "Fixture Calendar" },
                    ...(opts.calendarRace ? [{ id: ids.room, provider: "microsoft_outlook", label: "Second Calendar" }] : [])
                ]));
                return;
            }
            if (opts.calendar && /calendar-accounts\/[^/]+\/browse$/.test(url.pathname)) {
                const start = new Date(Date.now() + 3600000).toISOString();
                const account = url.pathname.split("/").at(-2);
                const second = account === ids.room;
                const body = { account, account_authorization: second ? 5 : 2,
                    provider: second ? "microsoft_outlook" : "google_calendar",
                    occurrences: [{ key: "occurrence-a", series: "series-a",
                        title: second ? "Second account" : "Planning <script>", start }],
                    current_rule: { id: second ? ids.meeting : ids.room, revision: second ? 7 : 3, enabled: true,
                        target: { channel_id: second ? ids.room : ids.desk, thread_id: null, access_level: 3 },
                        access_level: 3, selections: [{ kind: "series", key: "other-series" }] }
                };
                res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(body));
                return;
            }
            if (opts.calendar && url.pathname.endsWith("/calendar-rules")) {
                const input = JSON.parse(bytes);
                const finish = () => {
                    if (!res.writableEnded && !res.destroyed) {
                        res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({
                            id: input.id, revision: input.expected_revision + 1, enabled: true
                        }));
                    }
                };
                if (opts.calendarRace && calendarSaves++ === 0) finishCalendarSave = finish;
                else finish();
                return;
            }
            if (opts.holdJoin && req.method === "POST" && url.pathname === `/api/companies/${ids.company}/meetings`) {
                finishJoin = () => res.writeHead(202, { "content-type": "application/json" }).end(JSON.stringify({ id: ids.meeting }));
                return;
            }
            if (opts.refuseJoin && req.method === "POST" && url.pathname === `/api/companies/${ids.company}/meetings`) {
                res.writeHead(503).end();
                return;
            }
            if (url.pathname.endsWith("/recordings")) {
                const key = req.headers["idempotency-key"];
                if (!recordings.has(key)) recordings.set(key, opts.separateCaptures && recordings.size ? ids.room : ids.meeting);
                res.writeHead(202, { "content-type": "application/json" }).end(JSON.stringify({ id: recordings.get(key) }));
            } else if (req.method === "GET") {
                if (opts.rejectStatusOnce && statusReads++ === 0) {
                    res.writeHead(503).end();
                    return;
                }
                const windowMs = opts.deadline || 120000;
                res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({
                    capture_deadline_at: new Date(Date.now() + windowMs).toISOString()
                }));
            } else if (url.pathname.includes("/audio/")) {
                chunks.push(bytes.length);
                if (opts.hold && !finishUpload) {
                    finishUpload = () => {
                        if (!res.writableEnded && !res.destroyed) res.writeHead(200).end();
                    };
                } else {
                    res.writeHead(200).end();
                }
            } else {
                res.writeHead(200).end();
            }
            return;
        }
        res.writeHead(404).end();
    });
    await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
    const base = `${origin}:${server.address().port}`;
    const browser = await chromium.launch({
        executablePath: process.env.CHROME_PATH || undefined,
        args: ["--no-sandbox"]
    });
    const page = await browser.newPage({ viewport: opts.viewport || { width: 410, height: 900 } });
    t.after(async () => {
        for (const stream of peers) stream.end();
        finishUpload?.();
        releaseFirstPanel?.();
        finishCalendarSave?.();
        await browser.close();
        server.closeAllConnections();
        await new Promise(resolve => server.close(resolve));
    });
    return {
        page, base, calls, chunks, release: () => finishUpload?.(),
        subscribers: () => peers.size, reads: () => panelReads,
        releaseFirstPanel: () => releaseFirstPanel?.(),
        releaseJoin: () => finishJoin?.(),
        releaseCalendarSave: () => finishCalendarSave?.(),
        streamScopes, panelScopes,
        disconnect: () => { for (const stream of peers) stream.end(); },
        revokeStream: () => { for (const stream of peers) stream.write("event: access\ndata: \n\n"); },
        notify: () => {
            for (const stream of peers) stream.write("event: meetings\ndata: current\n\n");
        }
    };
}

async function devices(page, opts = {}) {
    await page.addInitScript(settings => {
        window.meetingTracksStopped = 0;
        window.meetingPermissionReads = 0;
        window.meetingRecorderStops = 0;
        window.meetingWakeLocksReleased = 0;
        const tracks = [{
            stop() { window.meetingTracksStopped += 1; }
        }];
        Object.defineProperty(navigator, "mediaDevices", {
            value: {
                async getUserMedia() {
                    window.meetingPermissionReads += 1;
                    if (settings.deny || window.meetingPermissionRevoked) throw new DOMException("Permission denied", "NotAllowedError");
                    if (settings.holdPermission) await new Promise(resolve => { window.releaseMeetingPermission = resolve; });
                    return { getTracks: () => tracks };
                }
            }
        });
        Object.defineProperty(navigator, "wakeLock", { value: { request: async () => {
            if (!settings.grantWakeLock) throw new Error("unavailable");
            return { release: async () => { window.meetingWakeLocksReleased += 1; } };
        } } });
        window.MediaRecorder = class extends EventTarget {
            static isTypeSupported() { return !settings.unsupported; }
            start() {
                this.state = "recording";
                window.emitMeetingBlob = size => this.emit(size);
                window.revokeMeetingPermission = () => {
                    window.meetingPermissionRevoked = true;
                    this.dispatchEvent(new Event("error"));
                };
                if (settings.firstSize) queueMicrotask(() => this.emit(settings.firstSize));
            }
            stop() {
                if (this.state !== "recording") throw new Error("duplicate stop");
                window.meetingRecorderStops += 1;
                this.state = "inactive";
                queueMicrotask(() => {
                    this.emit(settings.finalSize ?? 50);
                    this.dispatchEvent(new Event("stop"));
                });
            }
            emit(size) {
                this.dispatchEvent(new MessageEvent("dataavailable", { data: new Blob([new Uint8Array(size)]) }));
            }
        };
    }, opts);
}

async function recorder(page, base) {
    await page.goto(`${base}/ui/meetings/recorder?company_id=${ids.company}&channel_id=${ids.desk}`);
    await page.getByLabel("Meeting title").fill("Browser recording");
    await page.getByRole("checkbox", { name: /Everyone present has been told/ }).check();
}

test("meetings native Desk and Room pages reconcile live state in both themes", async t => {
    const { page, base, notify, subscribers } = await start(t);
    for (const [channel, theme] of [[ids.desk, "light"], [ids.room, "dark"]]) {
        await page.emulateMedia({ colorScheme: theme });
        await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${channel}`);
        const documentRoot = page.locator("html");
        await expect(documentRoot).toHaveAttribute("data-theme", theme);
        await expect(documentRoot).toHaveCSS("color-scheme", theme);
        await expect(page.getByRole("heading", { name: "Meetings", exact: true })).toBeVisible();
        await expect(page.getByRole("link", { name: "Record in person" })).toBeVisible();
        await expect.poll(subscribers).toBe(1);
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
        if (process.env.MEETINGS_BROWSER_SCREENSHOTS) await page.screenshot({
            path: join(process.env.MEETINGS_BROWSER_SCREENSHOTS, `meetings-${theme}.png`)
        });
        notify();
        await expect(page.getByText("Live meetings reconciled")).toBeVisible();
    }
});

test("recorder stops the device and drains the final event in sequence before finishing", async t => {
    const { page, base, calls, release, chunks } = await start(t, { hold: true });
    await devices(page, { firstSize: 1024 * 1024 + 30, grantWakeLock: true });
    await recorder(page, base);
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect(page.getByText("Recording", { exact: true })).toBeVisible();
    await expect.poll(() => chunks.length).toBe(1);
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    assert.equal(await page.evaluate(() => meetingTracksStopped), 1);
    assert.equal(await page.evaluate(() => meetingWakeLocksReleased), 1);
    assert.equal(calls.some(([, path]) => path.endsWith("/finish")), false);
    release();
    await expect.poll(() => calls.some(([, path]) => path.endsWith("/finish"))).toBe(true);
    assert.deepEqual(chunks, [1024 * 1024, 30, 50]);
    const payload = calls.find(([, path]) => path.endsWith("/finish"))[3];
    assert.deepEqual(JSON.parse(payload), { last_sequence: 2, total_bytes: 1024 * 1024 + 80 });
});

test("recorder releases a stalled microphone at the deadline", async t => {
    const { page, base, chunks, release } = await start(t, { hold: true, deadline: 1200 });
    await devices(page, { firstSize: 200 });
    await recorder(page, base);
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect.poll(() => chunks.length).toBe(1);
    await expect.poll(() => page.evaluate(() => meetingTracksStopped)).toBe(1);
    assert.equal(await page.evaluate(() => meetingRecorderStops), 1);
    release();
});

test("permission failure makes no capture requests", async t => {
    const { page, base, calls } = await start(t);
    await devices(page, { deny: true });
    await recorder(page, base);
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect(page.getByText("Microphone permission was denied.")).toBeVisible();
    assert.equal(calls.length, 0);
});

test("native transcript renders hostile text literally and filters current turns", async t => {
    const { page, base } = await start(t);
    await page.goto(`${base}/ui/meetings/${ids.meeting}?company_id=${ids.company}`);
    await expect(page.getByText("Fixture transcript <script>")).toBeVisible();
    await expect(page.getByText("Speakers were not separated.")).toBeVisible();
    await page.getByLabel("Search transcript").fill("no matching phrase");
    await expect(page.locator("[data-transcript-turn]")).toBeHidden();
});


test("recorder stops the device at its byte cap during a stalled upload", async t => {
    const { page, base, calls, chunks, release } = await start(t, { hold: true, byteLimit: 256 });
    await devices(page, { firstSize: 200, finalSize: 55 });
    await recorder(page, base);
    await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect.poll(() => chunks.length).toBe(1);
    await page.evaluate(() => emitMeetingBlob(56));
    await expect.poll(() => page.evaluate(() => meetingTracksStopped)).toBe(1);
    assert.deepEqual(chunks, [200]);
    assert.equal(calls.some(([, path]) => path.endsWith("/finish")), false);
    release();
    await expect(page.getByText("The recording stopped at its upload limit.", { exact: false })).toBeVisible();
    assert.deepEqual(chunks, [200, 56]);
    assert.equal(calls.some(([, path]) => path.endsWith("/finish")), false);
});

test("navigation while permission is pending releases the late device and never creates capture", async t => {
    const { page, base, calls } = await start(t);
    await devices(page, { holdPermission: true });
    await recorder(page, base);
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect.poll(() => page.evaluate(() => meetingPermissionReads)).toBe(1);
    await page.evaluate(() => {
        dispatchEvent(new PageTransitionEvent("pagehide"));
        releaseMeetingPermission();
    });
    await expect.poll(() => page.evaluate(() => meetingTracksStopped)).toBe(1);
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}`);
    assert.equal(calls.length, 0);
});

test("unsupported recording format refuses capture and file upload uses no microphone", async t => {
    const { page, base, calls, chunks } = await start(t);
    await devices(page, { unsupported: true });
    await recorder(page, base);
    await page.getByRole("button", { name: "Start recording" }).click();
    await expect(page.getByText("This browser cannot record a supported audio format.")).toBeVisible();
    assert.equal(calls.length, 0);
    assert.equal(await page.evaluate(() => meetingPermissionReads), 0);
    await page.getByLabel("Upload a file instead").setInputFiles({
        name: "recorded.wav", mimeType: "audio/wav", buffer: Buffer.from("RIFF fixture WAVE")
    });
    await page.getByRole("checkbox", { name: /Everyone present has been told/ }).check();
    await page.getByRole("button", { name: "Upload audio" }).click();
    await expect.poll(() => calls.some(([, path]) => path.endsWith("/finish"))).toBe(true);
    assert.equal(calls.filter(([, path]) => path.endsWith("/recordings")).length, 1);
    assert.deepEqual(JSON.parse(calls.find(([, path]) => path.endsWith("/recordings"))[3]), {
        title: "Browser recording", target: { channel_id: null, thread_id: null, access_level: 0 },
        consent_confirmed: true, capture: { mode: "file", bytes: 17 }
    });
    assert.deepEqual(chunks, [17]);
});

test("the latest authorized panel wins when two stream refreshes complete out of order", async t => {
    const { page, base, notify, subscribers, reads, releaseFirstPanel } = await start(t, { holdPanel: true });
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.room}`);
    await expect.poll(subscribers).toBe(1);
    notify();
    await expect.poll(reads).toBe(1);
    notify();
    await expect(page.getByText("Live meetings reconciled")).toBeVisible();
    releaseFirstPanel();
    await expect.poll(reads).toBe(2);
    await expect(page.getByText("Live meetings reconciled")).toBeVisible();
});


test("native Room Mailbox loads its meeting workspace and subscribes inside the thread column", async t => {
    const roomFixtures = process.env.ROOM_BROWSER_FIXTURES;
    assert.ok(roomFixtures, "Export the native Room Mailbox fixtures first");
    const expected = JSON.parse(readFileSync(join(roomFixtures, "expected.json")));
    const current = new URL(expected.thread_path, origin);
    const company = current.searchParams.get("company_id");
    const room = current.searchParams.get("channel_id");
    const workspace = `/ui/meetings/workspace?company_id=${company}&channel_id=${room}`;
    const mailbox = { fixtures: roomFixtures, path: expected.thread_path, company, room, workspace };
    const { page, base, notify, subscribers } = await start(t, { mailbox, viewport: { width: 1400, height: 900 } });
    await page.goto(`${base}${mailbox.path}`);
    const panel = page.locator("#thread-column [data-mailbox-meetings]");
    await expect.poll(subscribers).toBe(0);
    await page.locator(`#thread-column summary[hx-get="${workspace}"]`).click();
    await expect(panel.getByRole("heading", { name: "Meetings", exact: true })).toBeVisible();
    await expect(panel.getByRole("link", { name: "Record in person" }))
        .toHaveAttribute("href", `/ui/meetings/recorder?company_id=${company}&channel_id=${room}`);
    await expect.poll(subscribers).toBe(1);
    notify();
    await expect(panel.getByText("Live meetings reconciled")).toBeVisible();
});


test("join retries the same target once and requires fresh consent for a changed target", async t => {
    const { page, base, calls } = await start(t, { refuseJoin: true });
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.desk}`);
    await page.locator("summary", { hasText: "Join meeting" }).click();
    const form = page.locator("[data-meeting-create]");
    await form.getByLabel("Meeting title").fill("Design review");
    await form.getByLabel("Meeting link").fill("https://meet.google.com/abc-defg-hij");
    await form.getByLabel("Visibility").selectOption(ids.desk);
    const consent = form.getByRole("checkbox", { name: /Everyone has been told/ });
    await consent.check();
    const button = form.getByRole("button", { name: "Join meeting" });
    await button.evaluate(element => { element.click(); element.click(); });
    await expect(form.getByRole("status")).toHaveText("This action could not be completed.");
    assert.equal(calls.length, 1);
    await button.click();
    await expect.poll(() => calls.length).toBe(2);
    await expect(button).toBeEnabled();
    assert.equal(calls[0][2], calls[1][2]);
    assert.deepEqual(JSON.parse(calls[0][3]).target, { channel_id: ids.desk, thread_id: null, access_level: 0 });
    await form.getByLabel("Visibility").selectOption("");
    await expect(consent).not.toBeChecked();
    await button.click();
    assert.equal(calls.length, 2);
    await consent.check();
    await button.click();
    await expect.poll(() => calls.length).toBe(3);
    assert.notEqual(calls[2][2], calls[0][2]);
    assert.deepEqual(JSON.parse(calls[2][3]).target, { channel_id: null, thread_id: null, access_level: 0 });
    await page.evaluate(() => dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
    await expect(consent).not.toBeChecked();
});


test("calendar selection saves a series and occurrence exclusion with current revision and retains off-page rules", async t => {
    const { page, base, calls } = await start(t, { calendar: true });
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.desk}`);
    await page.locator("summary", { hasText: "Calendar Auto-Join" }).click();
    const form = page.locator("[data-meeting-calendar] form");
    await form.getByLabel("Connected calendar").selectOption(ids.desk);
    await form.getByRole("button", { name: "Show upcoming meetings" }).click();
    await expect(form.getByText("Recurring series · Planning <script>")).toBeVisible();
    assert.equal(await form.locator("script").count(), 0);
    await form.getByRole("checkbox", { name: /^Recurring series/ }).check();
    await form.getByRole("checkbox", { name: /^Skip this occurrence/ }).check();
    await expect(form.getByLabel("Visibility")).toHaveValue(ids.desk);
    await form.getByRole("checkbox", { name: /confirm recording consent/ }).check();
    await form.getByRole("button", { name: "Save Auto-Join" }).click();
    await expect(form.getByRole("status")).toHaveText("Auto-Join saved.");
    const body = JSON.parse(calls.find(([, path]) => path.endsWith("/calendar-rules"))[3]);
    assert.equal(body.expected_revision, 3);
    assert.equal(body.account_authorization, 2);
    assert.deepEqual(body.target, { channel_id: ids.desk, thread_id: null, access_level: 3 });
    assert.deepEqual(body.selections, [
        { kind: "exclude_occurrence", key: "occurrence-a" },
        { kind: "series", key: "series-a" },
        { kind: "series", key: "other-series" }
    ]);
});

test("acknowledged recorder start failure and a no-audio cancellation require fresh consent and keys", async t => {
    const { page, base, calls } = await start(t, { rejectStatusOnce: true, separateCaptures: true });
    await devices(page, { finalSize: 0 });
    await recorder(page, base);
    const startButton = page.getByRole("button", { name: "Start recording" });
    const consent = page.getByRole("checkbox", { name: /Everyone present has been told/ });
    await startButton.click();
    await expect.poll(() => calls.some(([, path]) => path.endsWith(`/${ids.meeting}/cancel`))).toBe(true);
    await expect(startButton).toBeEnabled();
    await expect(consent).not.toBeChecked();
    await consent.check();
    await startButton.click();
    await expect(page.getByText("Recording in progress.")).toBeVisible();
    await page.getByRole("button", { name: "Stop" }).click();
    await expect(page.getByText("No audio was received. The recording was cancelled.")).toBeVisible();
    await expect(consent).not.toBeChecked();
    const starts = calls.filter(([, path]) => path.endsWith("/recordings"));
    assert.equal(starts.length, 2);
    assert.notEqual(starts[0][2], starts[1][2]);
    assert.ok(calls.some(([, path]) => path.endsWith(`/${ids.room}/cancel`)));
    assert.equal(await page.evaluate(() => window.meetingTracksStopped), 2);
});

test("restoring a recorder after navigation during PUT starts a fresh capture", async t => {
    const { page, base, calls, release } = await start(t, { hold: true, separateCaptures: true });
    await devices(page, { firstSize: 20 });
    await recorder(page, base);
    const consent = page.getByRole("checkbox", { name: /Everyone present has been told/ });
    const startButton = page.getByRole("button", { name: "Start recording" });
    await startButton.click();
    await expect.poll(() => calls.some(([, path]) => path.endsWith(`/${ids.meeting}/audio/0`))).toBe(true);
    await page.evaluate(() => {
        dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }));
        dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true }));
    });
    release();
    await expect(startButton).toBeEnabled();
    await expect(consent).not.toBeChecked();
    await expect.poll(() => calls.some(([, path]) => path.endsWith(`/${ids.meeting}/cancel`))).toBe(true);
    await consent.check();
    await startButton.click();
    await expect.poll(() => calls.some(([, path]) => path.endsWith(`/${ids.room}/audio/0`))).toBe(true);
    const starts = calls.filter(([, path]) => path.endsWith("/recordings"));
    assert.notEqual(starts[0][2], starts[1][2]);
    assert.equal(calls.filter(([, path]) => path.endsWith("/finish")).length, 0);
});

test("microphone permission revoked during a recording requires a fresh capture", async t => {
    const { page, base, calls } = await start(t, { separateCaptures: true });
    await devices(page, { finalSize: 0 });
    await recorder(page, base);
    const startButton = page.getByRole("button", { name: "Start recording" });
    const consent = page.getByRole("checkbox", { name: /Everyone present has been told/ });
    await startButton.click();
    await expect(page.getByText("Recording in progress.")).toBeVisible();
    await page.evaluate(() => window.revokeMeetingPermission());
    await expect(page.getByText("No audio was received. The recording was cancelled.")).toBeVisible();
    await expect(consent).not.toBeChecked();
    await expect.poll(() => calls.some(([, path]) => path.endsWith(`/${ids.meeting}/cancel`))).toBe(true);
    assert.equal(await page.evaluate(() => window.meetingTracksStopped), 1);

    await consent.check();
    await startButton.click();
    await expect(page.getByText("Microphone permission was denied.")).toBeVisible();
    assert.equal(calls.filter(([, path]) => path.endsWith("/recordings")).length, 1);

    await page.evaluate(() => { window.meetingPermissionRevoked = false; });
    await consent.check();
    await startButton.click();
    await expect(page.getByText("Recording in progress.")).toBeVisible();
    const starts = calls.filter(([, path]) => path.endsWith("/recordings"));
    assert.equal(starts.length, 2);
    assert.notEqual(starts[0][2], starts[1][2]);
    assert.equal(calls.filter(([, path]) => path.endsWith("/finish")).length, 0);
});

test("an accepted join response from a detached workspace does not navigate", async t => {
    const { page, base, calls, releaseJoin } = await start(t, { holdJoin: true });
    const url = `${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.desk}`;
    await page.goto(url);
    await page.locator("summary", { hasText: "Join meeting" }).click();
    const form = page.locator("[data-meeting-create]");
    await form.getByLabel("Meeting title").fill("Detached meeting");
    await form.getByLabel("Meeting link").fill("https://meet.google.com/abc-defg-hij");
    await form.getByRole("checkbox", { name: /Everyone has been told/ }).check();
    await form.getByRole("button", { name: "Join meeting" }).click();
    await expect.poll(() => calls.length).toBe(1);
    await form.evaluate(element => element.closest("[data-meeting-workspace]").remove());
    const response = page.waitForResponse(item => item.url().endsWith("/meetings") && item.status() === 202);
    releaseJoin();
    await response;
    await expect(page).toHaveURL(url);
});

test("switching calendar accounts discards a late save and requires an explicit current target", async t => {
    const { page, base, calls, releaseCalendarSave } = await start(t, { calendar: true, calendarRace: true });
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.desk}`);
    await page.locator("summary", { hasText: "Calendar Auto-Join" }).click();
    const form = page.locator("[data-meeting-calendar] form");
    const account = form.getByLabel("Connected calendar");
    const destination = form.getByLabel("Visibility");
    const consent = form.getByRole("checkbox", { name: /confirm recording consent/ });
    const load = form.getByRole("button", { name: "Show upcoming meetings" });
    const save = form.getByRole("button", { name: "Save Auto-Join" });
    await account.selectOption(ids.desk);
    await load.click();
    await expect(form.getByText("Recurring series · Planning <script>")).toBeVisible();
    await consent.check();
    await form.getByRole("checkbox", { name: /^Recurring series/ }).check();
    await expect(consent).not.toBeChecked();
    await consent.check();
    await save.click();
    await expect.poll(() => calls.filter(([, path]) => path.endsWith("/calendar-rules")).length).toBe(1);
    await account.selectOption(ids.room);
    await load.click();
    await expect(form.getByText("Recurring series · Second account")).toBeVisible();
    releaseCalendarSave();
    await expect(save).toBeDisabled();
    await expect(form.getByRole("status")).toContainText("Choose a destination");
    await destination.selectOption("");
    await expect(consent).not.toBeChecked();
    await consent.check();
    await save.click();
    await expect(form.getByRole("status")).toHaveText("Auto-Join saved.");
    const updates = calls.filter(([, path]) => path.endsWith("/calendar-rules")).map(([, , , body]) => JSON.parse(body));
    assert.deepEqual(updates.map(update => [update.account_id, update.expected_revision, update.target.access_level]),
        [[ids.desk, 3, 3], [ids.room, 7, 3]]);
    assert.equal(updates[1].target.channel_id, null);

    await account.evaluate((control, value) => { control.value = value; }, ids.desk);
    await consent.check();
    await save.click();
    await expect(form.getByRole("status")).toHaveText("Show upcoming meetings for the selected account first.");
    await expect(consent).not.toBeChecked();
    assert.equal(calls.filter(([, path]) => path.endsWith("/calendar-rules")).length, 2);

    await account.selectOption(ids.room);
    await load.click();
    await expect(form.getByText("Recurring series · Second account")).toBeVisible();
    await account.evaluate((control, value) => { control.value = value; }, ids.desk);
    await form.getByRole("button", { name: "Turn off Auto-Join" }).click();
    await expect(form.getByRole("status")).toHaveText("Show upcoming meetings for the selected account first.");
    assert.equal(calls.filter(([, path]) => path.endsWith("/revoke")).length, 0);
});

test("calendar consent saves both live visibility restorations and refuses a missing choice", async t => {
    const { page, base, calls } = await start(t, { calendar: true });
    await page.goto(`${base}/ui/meetings?company_id=${ids.company}&channel_id=${ids.desk}`);
    await page.locator("summary", { hasText: "Calendar Auto-Join" }).click();
    const form = page.locator("[data-meeting-calendar] form");
    const destination = form.getByLabel("Visibility");
    const consent = form.getByRole("checkbox", { name: /confirm recording consent/ });
    const save = form.getByRole("button", { name: "Save Auto-Join" });
    const updates = () => calls.filter(([, path]) => path.endsWith("/calendar-rules"))
        .map(([, , , body]) => JSON.parse(body));
    await form.getByLabel("Connected calendar").selectOption(ids.desk);
    await form.getByRole("button", { name: "Show upcoming meetings" }).click();
    await expect(destination).toHaveValue(ids.desk);

    // Restore form values without dispatching a change event, as happens on page restoration.
    for (const [liveValue, savedChannel, revision] of [["", null, 3], [ids.desk, ids.desk, 4]]) {
        await destination.evaluate((control, value) => { control.value = value; }, liveValue);
        await consent.check();
        await save.click();
        await expect(form.getByRole("status")).toHaveText("Auto-Join saved.");
        const update = updates().at(-1);
        assert.equal(update.expected_revision, revision);
        assert.equal(update.target.channel_id, savedChannel);
        assert.equal(update.target.access_level, 3);
    }

    await destination.evaluate(control => { control.selectedIndex = -1; });
    await consent.check();
    await expect(save).toBeEnabled();
    await save.click();
    await expect(form.getByRole("status")).toHaveText("Choose a destination and confirm consent.");
    await expect(save).toBeDisabled();
    await expect(consent).not.toBeChecked();
    assert.equal(updates().length, 2);
});

test("the mounted older page keeps its cursor through first reconciliation, reconnect and access loss", async t => {
    const { page, base, streamScopes, panelScopes, disconnect, revokeStream } = await start(t, { older: true });
    assert.ok(ids.older_path, "Export the native older-page fixture");
    const cursor = new URL(ids.older_path, base).searchParams.get("after_id");
    await page.goto(`${base}${ids.older_path}`);
    await expect(page.getByText("Reconciled older page")).toBeVisible();
    assert.deepEqual(streamScopes, [cursor]);
    assert.deepEqual(panelScopes, [cursor]);
    disconnect();
    await expect.poll(() => panelScopes.length).toBe(2);
    assert.deepEqual(streamScopes, [cursor, cursor]);
    assert.deepEqual(panelScopes, [cursor, cursor]);
    revokeStream();
    await expect(page.getByText("Meetings are unavailable.")).toBeVisible();
    await expect(page.getByText("Reconciled older page")).toHaveCount(0);
    await expect(page.getByText("Wrong first page")).toHaveCount(0);
});

test("search finds escaped results beyond the first native transcript page", async t => {
    const { page, base } = await start(t);
    await page.goto(`${base}${ids.paged_path}`);
    await expect(page.getByText("Second page <script> canary")).toHaveCount(0);
    await page.getByRole("link", { name: "Next" }).click();
    await expect(page.getByText("Second page <script> canary")).toBeVisible();
    await expect(page.getByText("Analyst <script>")).toBeVisible();
    await expect(page.getByText("First page fixture turn")).toHaveCount(0);
    await expect(page.locator("[data-transcript-turn] script")).toHaveCount(0);
    await page.goto(`${base}${ids.paged_path}`);
    await page.getByRole("searchbox", { name: "Search transcript" }).fill("Second page");
    await page.getByRole("button", { name: "Search all turns" }).click();
    await expect(page.getByText("Second page <script> canary")).toBeVisible();
    await expect(page.getByText("First page fixture turn")).toHaveCount(0);
});
