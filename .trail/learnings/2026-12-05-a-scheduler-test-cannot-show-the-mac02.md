---
title: "A scheduler test cannot show the spacing limit when debounce equals spacing, so it uses a longer spacing"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 33, tokens: 255013 }
id: l-92410c86
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/routes/live_updates.rs
  - src/adapters/http/routes/building_events.rs
  - assets/building/building-view.js
  - scripts/tests/departments-browser.mjs
---

## Decided
The building stream's timing (debounce 250 ms, spacing 250 ms, recheck 30 s) is pinned by one test that asserts the production constant's values. The test that proves the spacing mechanism runs with spacing raised to 1 s and the production debounce, and asserts each read starts exactly `spacing` after the previous one ends.

## Tried and ruled out
Running the spacing test on the production timing with an exact 250 ms assertion. It failed: the first pass came at 260 ms, because the first wake arrived 10 ms after construction and the debounce bounded the pass. It also could not tell spacing from debounce at all. The scheduler only sees a wake that arrived during a read when the read ends, so it marks that wake pending at the moment the read ends. The next pass is then due `max(end + debounce, end + spacing)`, which is 250 ms either way. With equal values, spacing never binds beyond the debounce in production.

## Watch out
If debounce and spacing ever differ, this changes. Keep a test that uses a spacing longer than the debounce, or a broken spacing goes unnoticed. In the same review round, the browser reconnect backoff skipped its 1 s step: the once-per-outage page refresh reconnected at once and cancelled the 1 s timer after the delay had already been doubled. The delay now doubles only when the view's own timer fires. Only server-side request timestamps showed this; counting reconnects did not.

In the code:
- src/adapters/http/routes/live_updates.rs tests: `the_building_stream_timing_is_the_one_its_limits_list`, `continuous_wakes_never_start_reads_closer_than_spacing` (`RefreshTiming { spacing: 1 s, ..BUILDING_REFRESH }`)
- src/adapters/http/routes/building_events.rs `BUILDING_REFRESH` (pub(super))
- assets/building/building-view.js `scheduleReconnect`, `nextReconnectDelay`; scripts/tests/departments-browser.mjs `state.sseTimes`, B-h
