---
title: "A browser test must not send the page anything while its own server holds the page's navigation open"
author: Mac02
date: 2026-11-30
branch: ui-departments-2
cost: { minutes: 1, tokens: 2532 }
id: l-534729c3
scope: repo
status: active
src: agent
touches:
  - scripts/tests/knowledge-browser.mjs
---

## Decided
Browser tests that hold a native form POST open on purpose (to observe the busy state) must not await any Playwright call on that page until they release it. Anything the page should do during that interval, such as a duplicate submit, is armed in the page beforehand and reported back through an exposed binding; the test waits only on Node-side counters (`expect.poll`). Found on 30 Nov 2026, when the full gate hung for about 16 hours.

In the code: `scripts/tests/knowledge-browser.mjs` arms a one-shot `submit` listener that calls `requestSubmit()` from a `setTimeout`, instead of `page.evaluate(() => form.requestSubmit())` after the click.

## Tried and ruled out
- Blaming the headless shell: full Chromium in new headless mode hangs far more often (21 of 24 copies at 8-way load, against 4 of 16).
- Deferring the submit inside the evaluated function: the `page.evaluate` call itself still never returns.
- Waiting for Playwright's new context: in a hung process the main and utility contexts exist and are resolved; the protocol call simply gets no answer while the navigation is pending.

## Watch out
- `page.evaluate` has no timeout and `node --test` has none by default, so this shows up as a hang, not a failure. Reproduce with eight copies in parallel; alone it passes every time.
- `click()` on a link returns at commit, before an end-of-body `<script>` such as `app.js` has run. A listener registered right after it runs before the app's own handler; call `page.waitForLoadState()` first.
