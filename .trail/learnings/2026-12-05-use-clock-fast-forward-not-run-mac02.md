---
title: "Use clock fast-forward, not run-for, to check timers on the 3D Building view in browser tests"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 135, tokens: 1265325 }
id: l-0386e0c3
scope: repo
status: active
src: agent
touches:
  - plan/building-3d/05-review-fixes.md
  - plan/building-3d/phases/p05/docs/TASK.md
  - src/adapters/http/routes/building_events.rs
  - scripts/tests/departments-browser.mjs
  - plan/building-3d/COORDINATION.md
---

## Decided
Browser tests that check "no 30 s poll" or "nothing else follows" on the Building view advance Playwright's fake clock with `page.clock.fastForward(ms)`. It fires each due timer once, which is enough to catch a 30 s poll timer.

## Tried and ruled out
`page.clock.runFor(35000)` steps through every fake animation frame, so the WebGL render loop draws about 2,000 frames. Each 35 s step took about 75 s of real time, and one test with three steps took four minutes. With `fastForward` the same tests take about 1 s.

## Watch out
`fastForward` does not run a loop of short repeated timers inside the jumped window. Do not use it to prove a timer-driven loop is bounded; prove that structurally or with `runFor` on a page without the render loop.

In the code:
- scripts/tests/departments-browser.mjs: `building_view_has_no_poll_and_the_map_still_polls`, `building_view_structure_change_rebuilds_and_refreshes_the_region_once`, `building_view_disagreeing_page_and_stream_settle_once_when_the_*_is_newer`
