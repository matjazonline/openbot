// The room composer (09R-P05-D1 r4 D1.6, D1.5) in a real browser over the actual Rust markup,
// the shipped scripts and the real responses `dump_room_browser_fixtures` recorded: the member
// picker, span tracking, the reply target, the request htmx sends (which the Rust route test
// shows the server accepts as is), a refused send's re-rendered pane, the directory and send
// answering not found, and the stream's final `access` event closing it for good.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { chromium, expect } from '@playwright/test';

const directory = process.env.ROOM_BROWSER_FIXTURES;
assert.ok(directory, 'Generate fixtures with the ignored dump_room_browser_fixtures Rust test');
const root = new URL('../../', import.meta.url);
const fixture = name => readFileSync(`${directory}/${name}`, 'utf8');
const json = name => JSON.parse(fixture(name));
const asset = name => readFileSync(new URL(`assets/${name}`, root));
const csp = readFileSync(new URL('src/adapters/http/security.rs', root), 'utf8')
  .match(/const CSP: &str = "([^"]+)";/)[1];
const expected = json('expected.json');
const frame = (event, data) => `event: ${event}\n${data.split('\n').map(line => `data: ${line}`).join('\n')}\n\n`;

test('the room composer picks members, keeps spans honest, sends what the server accepts and loses access cleanly', async () => {
  const sent = [];
  const sentNotes = [];
  const directoryQueries = [];
  const sends = [
    { status: 200, body: fixture('accepted.html') },
    { status: 200, body: fixture('refused.html') },
    json('send-removed.json'),
    { status: 200, body: fixture('accepted.html') },
  ];
  let directoryRemoved = false;
  const directoryDelays = new Map();
  // While set, next-page answers wait for `release()`; `requested` says one is waiting.
  let pageHold = null;
  const holdPages = () => {
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    pageHold = { gate, requested: false };
    return () => { pageHold = null; release(); };
  };
  const streams = [];
  const held = new Set();
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1');
    const html = (status, body) => response.writeHead(status, { 'content-type': 'text/html; charset=utf-8', 'content-security-policy': csp }).end(body);
    if (url.pathname === '/assets/app.js' || url.pathname === '/assets/theme-init.js') {
      response.writeHead(200, { 'content-type': 'text/javascript' }).end(fixture(url.pathname.slice('/assets/'.length)));
      return;
    }
    if (url.pathname === '/assets/app.css') { response.writeHead(200, { 'content-type': 'text/css' }).end(asset('app.css')); return; }
    if (['/assets/htmx-2.0.4.min.js', '/assets/htmx-ext-sse-2.2.3.js'].includes(url.pathname)) {
      response.writeHead(200, { 'content-type': 'text/javascript' }).end(asset(url.pathname.split('/').at(-1)));
      return;
    }
    if (url.pathname.startsWith('/assets/') || url.pathname === '/favicon.ico') { response.writeHead(204).end(); return; }
    if (url.pathname === '/ui/threads/events' || url.pathname === '/ui/events') {
      response.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
      held.add(response);
      request.on('close', () => held.delete(response));
      if (url.pathname === '/ui/events') {
        streams.push(response);
        // A short reconnection delay, so a stream the page failed to close reopens within the wait.
        response.write(`retry: 100\n${frame('activity', fixture('activity.txt'))}`);
      } else {
        response.write(': open\n\n');
      }
      return;
    }
    if (url.pathname.endsWith('/members/directory')) {
      const q = url.searchParams.get('q');
      const after = url.searchParams.get('after');
      directoryQueries.push(after === null ? q : `${q}|after=${after}`);
      const delay = directoryDelays.get(q) ?? 0;
      if (delay) await new Promise(resolve => setTimeout(resolve, delay));
      if (after !== null && pageHold) { pageHold.requested = true; await pageHold.gate; }
      if (directoryRemoved) { const removed = json('directory-removed.json'); response.writeHead(removed.status, { 'content-type': 'text/plain' }).end(removed.body); }
      // A bare `@` and a one-letter query answer with the larger room's pages; longer queries
      // with the helper alone, so answers to different lookups can be told apart.
      else if (q === '') html(200, fixture(after ? 'directory-page-2.html' : 'directory-page-1.html'));
      else if (q === 'h') html(200, fixture('directory-page-1.html'));
      else html(200, fixture('directory.html'));
      return;
    }
    if (request.method === 'POST' && url.pathname === '/ui/reply') {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      sent.push(Buffer.concat(chunks).toString('utf8'));
      const answer = sends.shift();
      if (answer.status === 200) html(200, answer.body);
      else response.writeHead(answer.status, { 'content-type': 'text/plain' }).end(answer.body);
      return;
    }
    if (request.method === 'POST' && url.pathname === '/ui/internal-notes') {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      sentNotes.push(Buffer.concat(chunks).toString('utf8'));
      html(200, fixture('accepted.html'));
      return;
    }
    if (url.pathname === '/ui') { html(200, fixture('page.html')); return; }
    response.writeHead(404).end();
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
    const page = await browser.newPage();
    const errors = []; page.on('pageerror', error => errors.push(error.message));
    const base = `http://127.0.0.1:${server.address().port}`;
    await page.goto(`${base}${expected.thread_path}`);
    await expect.poll(() => streams.length).toBe(1);

    // Found by its field, not its accessible name: note mode swaps the placeholder that names it.
    const composer = page.locator('#thread-composer-form textarea[name="text_body"]');
    await expect(page.getByRole('combobox', { name: /Write a message/ })).toHaveCount(1);
    const members = page.getByRole('listbox', { name: 'Room members' });
    const recipients = page.locator('#thread-composer-form [data-room-recipients]');
    const replyTarget = page.locator('#thread-composer-form [data-room-reply-target]');
    const spans = () => page.evaluate(() => JSON.parse(window.roomComposer.encoded(document.activeElement, document.activeElement.value)));
    const focused = () => page.evaluate(() => document.activeElement && document.activeElement.id);
    const reply = page.locator(`[data-action="room-reply"][data-message-id="${expected.reply_to_message_id}"]`);
    await expect(composer).toHaveAttribute('aria-expanded', 'false');
    await expect(recipients).toHaveText('Posted to the room; nobody is addressed.');

    // The reply target: chosen from a message, cancelled, chosen again.
    await reply.click();
    await expect(replyTarget).toBeVisible();
    await expect(replyTarget).toContainText(`Replying to ${expected.reply_author}`);
    await expect(recipients).toHaveText(`Replying to ${expected.reply_author}`);
    assert.equal(await focused(), 'thread-composer');
    await replyTarget.getByRole('button', { name: 'Cancel reply' }).click();
    await expect(replyTarget).toBeHidden();
    assert.equal(await page.locator('#thread-composer-form [name="reply_to_message_id"]').isDisabled(), true);
    await expect(recipients).toHaveText('Posted to the room; nobody is addressed.');
    await reply.click();

    // The picker opens on `@`, Escape closes it without leaving the box, and typing reopens it.
    await composer.pressSequentially('Line one');
    await page.keyboard.press('Shift+Enter');
    await composer.pressSequentially('Prix é @hel');
    await expect(members).toBeVisible();
    await expect(composer).toHaveAttribute('aria-expanded', 'true');
    const option = members.getByRole('option', { name: new RegExp(`${expected.helper_label}.*@${expected.handle}`) });
    await expect(option).toHaveAttribute('aria-selected', 'true');
    await expect(composer).toHaveAttribute('aria-activedescendant', await option.getAttribute('id'));
    assert.equal(directoryQueries.at(-1), 'hel');
    await page.keyboard.press('Escape');
    await expect(members).toBeHidden();
    await expect(composer).toHaveAttribute('aria-expanded', 'false');
    assert.equal(await focused(), 'thread-composer');
    assert.equal(await composer.inputValue(), 'Line one\nPrix é @hel', 'Escape neither sent nor edited');
    assert.equal(sent.length, 0);
    await composer.pressSequentially('p');
    await expect(members).toBeVisible();
    await page.keyboard.press('ArrowDown');
    await expect(option).toHaveAttribute('aria-selected', 'true');
    // Enter selects while the list is open; it does not send.
    await page.keyboard.press('Enter');
    await expect(members).toBeHidden();
    assert.equal(sent.length, 0);
    assert.equal(await composer.inputValue(), `Line one\nPrix é @${expected.handle} `);
    assert.equal(await focused(), 'thread-composer');
    await expect(recipients).toHaveText(`To: ${expected.helper_label}`);

    // An edit before the span shifts it, and undoing it shifts it back.
    await page.evaluate(() => document.activeElement.setSelectionRange(0, 0));
    await page.keyboard.insertText('X');
    assert.deepEqual((await spans()).map(span => [span.start, span.end]), [[expected.mentions[0].start + 1, expected.mentions[0].end + 1]]);
    await page.keyboard.press('Backspace');
    await page.evaluate(() => { const area = document.activeElement; area.setSelectionRange(area.value.length, area.value.length); });
    await composer.pressSequentially('thanks');
    assert.equal(await composer.inputValue(), expected.text_body);

    // Enter sends once the list is closed: the request carries the text as typed (LF), the
    // span in UTF-8 bytes of exactly that text, and the reply target.
    await page.keyboard.press('Enter');
    await expect.poll(() => sent.length).toBe(1);
    const first = new URLSearchParams(sent[0]);
    assert.equal(first.get('text_body'), expected.text_body);
    assert.ok(sent[0].includes('Line%20one%0APrix') && !sent[0].includes('%0D'), `newlines are sent unnormalised: ${sent[0]}`);
    assert.deepEqual(JSON.parse(first.get('mentions')), expected.mentions);
    assert.equal(first.get('reply_to_message_id'), expected.reply_to_message_id);

    // The accepted pane replaces the thread: a fresh composer, and an edit inside a span drops it.
    await expect(composer).toHaveValue('');
    await expect(replyTarget).toBeHidden();
    await expect.poll(() => streams.length).toBe(2);
    await composer.focus();
    await composer.pressSequentially('@hel');
    await expect(members).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(recipients).toHaveText(`To: ${expected.helper_label}`);
    await page.evaluate(() => document.activeElement.setSelectionRange(3, 3));
    await page.keyboard.insertText('x');
    assert.deepEqual(await spans(), []);
    await expect(recipients).toHaveText('Posted to the room; nobody is addressed. · @hexlper not addressed (pick from the list)');

    // A send naming a member who has just left: the server's refused pane keeps the text and the
    // reply target, keeps no span for them and says why.
    await composer.fill('');
    await composer.pressSequentially('Line one');
    await page.keyboard.press('Shift+Enter');
    await composer.pressSequentially('Prix é @hel');
    await expect(members).toBeVisible();
    await page.keyboard.press('Enter');
    await composer.pressSequentially('thanks');
    await reply.click();
    await page.keyboard.press('Enter');
    await expect.poll(() => sent.length).toBe(2);
    const second = new URLSearchParams(sent[1]);
    assert.equal(second.get('text_body'), expected.text_body);
    assert.deepEqual(JSON.parse(second.get('mentions')), expected.mentions);
    const refused = page.getByRole('combobox', { name: 'Message' });
    await expect(refused).toHaveValue(expected.text_body);
    const pane = page.locator('#detail-pane[data-pane="reply"]');
    await expect(pane.locator('[data-room-reply-target]')).toBeVisible();
    await expect(pane.locator('[data-room-reply-target]')).toContainText(`Replying to ${expected.reply_author}`);
    await expect(pane.locator('[data-room-recipients]')).toHaveText(
      `Replying to ${expected.reply_author} · @${expected.handle} not addressed (pick from the list) · @${expected.handle} is no longer in the room, so it was dropped.`,
    );
    await refused.focus();
    assert.deepEqual(await spans(), []);

    // Removed meanwhile: the directory answers not found, and so does the send.
    directoryRemoved = true;
    await page.evaluate(() => { const area = document.activeElement; area.setSelectionRange(area.value.length, area.value.length); });
    await refused.pressSequentially(' @he');
    const replyMembers = pane.getByRole('listbox', { name: 'Room members' });
    await expect(replyMembers).toBeVisible();
    await expect(replyMembers).toHaveText('Members unavailable.');
    assert.equal(await replyMembers.getByRole('option').count(), 0);
    await page.keyboard.press('Escape');
    await pane.getByRole('button', { name: 'Send' }).click();
    await expect.poll(() => sent.length).toBe(3);
    const toast = page.locator('#request-error-toast');
    await expect(toast).toBeVisible();
    await expect(toast).toContainText(`404 — ${json('send-removed.json').body}`);
    await expect(refused).toHaveValue(`${expected.text_body} @he`);

    // Lookups out of order, paging and a dismissed pending lookup (09R-P05-B1-R1-F1), on a fresh
    // page: only the answer to the token still at the caret is shown.
    await page.goto(`${base}${expected.thread_path}`);
    await expect.poll(() => streams.length).toBe(3);
    directoryRemoved = false;
    await composer.focus();
    directoryDelays.set('h', 700);
    await composer.pressSequentially('@h');
    await expect.poll(() => directoryQueries.at(-1)).toBe('h');
    await composer.pressSequentially('el');
    await expect(members).toBeVisible();
    await expect(members.getByRole('option')).toHaveCount(1);
    await page.waitForTimeout(900);
    await expect(members.getByRole('option')).toHaveCount(1, { timeout: 100 });
    await expect(option).toHaveAttribute('aria-selected', 'true');
    // A space right after the `@token` ends it before its lookup is made.
    await composer.fill('');
    const asked = directoryQueries.length;
    await composer.pressSequentially('hi @a ');
    await page.waitForTimeout(300);
    await expect(members).toBeHidden();
    assert.equal(directoryQueries.length, asked, `no lookup for a finished token: ${directoryQueries.slice(asked)}`);
    // Scrolling the list to its end asks for the next page (the fixture's list does not overflow,
    // so the scroll event is dispatched rather than produced by scrolling).
    const scrolledToEnd = () => members.evaluate(list => { list.scrollTop = list.scrollHeight; list.dispatchEvent(new Event('scroll')); });
    // A new lookup while a next page is on its way: the old page is never appended and moves no
    // selection in the new list.
    let release = holdPages();
    await composer.fill('');
    await composer.pressSequentially('@');
    await expect(members.getByRole('option')).toHaveCount(20);
    for (let step = 0; step < 19; step++) await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await expect.poll(() => pageHold?.requested).toBe(true);
    await composer.fill('');
    await composer.pressSequentially('@h');
    await expect.poll(() => directoryQueries.at(-1)).toBe('h');
    await expect(members.getByRole('option')).toHaveCount(20);
    release();
    await page.waitForTimeout(500);
    // The bare lookup's second page holds members the `h` answers never list.
    const abandoned = [...fixture('directory-page-2.html').toString().matchAll(/data-handle="([^"]+)"/g)].map(match => match[1]);
    assert.ok(abandoned.length > 0, 'the second page fixture lists members');
    const shown = await members.getByRole('option').evaluateAll(items => items.map(item => item.getAttribute('data-handle')));
    assert.ok(!shown.some(handle => abandoned.includes(handle)), `the abandoned page is not appended: ${shown}`);
    await expect(members.getByRole('option').first()).toHaveAttribute('aria-selected', 'true');
    // ArrowUp while the next page is on its way withdraws the waiting ArrowDown: the page is
    // appended and the selection stays where ArrowUp put it.
    release = holdPages();
    await composer.fill('');
    await composer.pressSequentially('@');
    await expect(members.getByRole('option')).toHaveCount(20);
    for (let step = 0; step < 19; step++) await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await expect.poll(() => pageHold?.requested).toBe(true);
    await page.keyboard.press('ArrowUp');
    release();
    await expect(members.getByRole('option')).toHaveCount(22);
    await expect(members.getByRole('option').nth(18)).toHaveAttribute('aria-selected', 'true');
    // Paging: a bare `@` shows the first page; ArrowDown past its last option moves into the next
    // page, and Enter picks that member. Here the page load is started by scrolling to the end
    // first, so the ArrowDown arrives while it is in flight; it is kept for that load, not dropped.
    release = holdPages();
    await composer.fill('');
    await composer.pressSequentially('@');
    await expect(members.getByRole('option')).toHaveCount(20);
    await expect(members.locator('[data-more]')).toHaveText('More members: keep going down.');
    for (let step = 0; step < 19; step++) await page.keyboard.press('ArrowDown');
    await expect(members.getByRole('option').nth(19)).toHaveAttribute('aria-selected', 'true');
    await scrolledToEnd();
    await expect.poll(() => pageHold?.requested).toBe(true);
    assert.equal(directoryQueries.at(-1), `|after=${expected.directory_next}`);
    await page.keyboard.press('ArrowDown');
    release();
    await expect(members.locator('[data-more]')).toHaveCount(0);
    const paged = members.getByRole('option').nth(20);
    await expect(paged).toHaveAttribute('aria-selected', 'true');
    const pagedHandle = await paged.getAttribute('data-handle');
    await page.keyboard.press('Enter');
    await expect(members).toBeHidden();
    assert.equal(await composer.inputValue(), `@${pagedHandle} `);
    // Escape while a lookup is still on its way keeps the list closed, and Enter then sends.
    await composer.fill('');
    directoryDelays.set('he', 500);
    await composer.pressSequentially('@he');
    await expect.poll(() => directoryQueries.at(-1)).toBe('he');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(700);
    await expect(members).toBeHidden();
    await expect(composer).toHaveAttribute('aria-expanded', 'false');
    await page.keyboard.press('Enter');
    await expect.poll(() => sent.length).toBe(4);
    assert.equal(new URLSearchParams(sent[3]).get('text_body'), '@he');
    assert.deepEqual(JSON.parse(new URLSearchParams(sent[3]).get('mentions')), []);
    await expect.poll(() => streams.length).toBe(4);

    // Internal note mode lives in the same composer: toggling it on shows the privacy notice,
    // changes the Send label, hides room addressing, and submits to `/ui/internal-notes`.
    const noteToggle = page.locator('#thread-composer-form [data-action="composer-internal-note"]');
    const noteNotice = page.locator('#thread-composer-form [data-internal-note-notice]');
    const submitLabel = page.locator('#thread-composer-form [data-composer-submit-label]');
    await expect(page.locator('#internal-note-form')).toHaveCount(0);
    await expect(noteNotice).toBeHidden();
    await expect(submitLabel).toHaveText('Send');
    await noteToggle.check();
    await expect(noteNotice).toBeVisible();
    await expect(noteNotice).toHaveText('Private context only. This does not start a run or send anything.');
    await expect(submitLabel).toHaveText('Add note');
    await expect(recipients).toBeHidden();
    await composer.focus();
    await composer.pressSequentially('Private @hel context');
    await page.waitForTimeout(200);
    await expect(members).toBeHidden();
    await page.keyboard.press('Enter');
    await expect.poll(() => sentNotes.length).toBe(1);
    const noteParams = new URLSearchParams(sentNotes[0]);
    assert.equal(noteParams.get('text_body'), 'Private @hel context');
    assert.ok(noteParams.get('command_id'), 'internal note carries an idempotency command_id');
    assert.equal(noteParams.get('mentions'), null);
    assert.equal(noteParams.get('deliver'), null);
    assert.equal(noteParams.get('reply_to_message_id'), null);
    assert.equal(sent.length, 4, 'internal note did not post to /ui/reply');
    await expect.poll(() => streams.length).toBe(5);
    await expect(noteToggle).not.toBeChecked();
    await expect(noteNotice).toBeHidden();
    await expect(submitLabel).toHaveText('Send');

    // fix-review 4.2: a browser restores a checked toggle on reload or back/forward without its
    // change event. The toggle itself decides at send time, so the text still goes to
    // `/ui/internal-notes`, never to `/ui/reply`.
    await noteToggle.evaluate((toggle) => { toggle.checked = true; });
    await composer.focus();
    await composer.pressSequentially('Restored private context');
    await page.keyboard.press('Enter');
    await expect.poll(() => sentNotes.length).toBe(2);
    const restoredParams = new URLSearchParams(sentNotes[1]);
    assert.equal(restoredParams.get('text_body'), 'Restored private context');
    assert.ok(restoredParams.get('command_id'), 'a restored note still carries its command_id');
    assert.equal(restoredParams.get('deliver'), null);
    assert.equal(sent.length, 4, 'a restored note toggle did not post to /ui/reply');
    await expect.poll(() => streams.length).toBe(6);

    // The stream's final `access` event: the composer is replaced, the pause control goes, and the
    // closed stream is not reopened.
    await page.goto(`${base}${expected.thread_path}`);
    await expect.poll(() => streams.length).toBe(7);
    await expect(page.locator('#thread-composer-form')).toHaveAttribute('data-room-form', '');
    const stream = streams.at(-1);
    stream.end(frame('access', fixture('access.txt')));
    await expect(page.locator('#thread-composer-form')).toHaveText('You no longer have access to this room.');
    await expect(page.locator('#thread-composer-form [data-room-composer]')).toHaveCount(0);
    await expect(page.locator('#room-pause')).toHaveCount(0);
    await expect(page.locator('#internal-note-form')).toHaveCount(0);
    await page.waitForTimeout(1500);
    assert.equal(streams.length, 7, 'the closed stream was not reopened');
    assert.deepEqual(errors, []);
  } finally {
    for (const response of held) response.destroy();
    await browser?.close(); server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
});
