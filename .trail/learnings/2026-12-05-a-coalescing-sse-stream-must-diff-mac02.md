---
title: "A coalescing SSE stream must diff its whole re-read, and a test only reproduces cross-batch races if it keeps reading the body"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 9, tokens: 185661 }
id: l-677c738d
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/routes/building_events.rs
  - src/adapters/http/routes/building_events_tests.rs
---

## Decided
Nothing decided yet; this is what a review of the staged Building view stream (plan building-3d, batch 03A) found.

## Watch out
- A stream that wakes on a set of keys, re-reads a full snapshot, emits only the woken keys, and then stores the whole snapshot as "current" loses updates. A change to key B that lands in the re-read for key A is stored silently; when B's own wake arrives, B looks unchanged and is never sent. Diff every key of the new snapshot against the previous one and treat the wake set only as the trigger.
- SSE bodies built with `async_stream::stream!` run only while the test polls the response body. A test that publishes one wake, sleeps, then publishes another without reading the body in between gets both wakes in one coalesced batch and cannot reproduce the race. Poll the body (for example a `tokio::time::timeout` on the next chunk) between the two publishes.

In the code: `src/adapters/http/routes/building_events.rs` (`build_event_stream`, the `current = next` after the desk loop); test harness `src/adapters/http/routes/building_events_tests.rs`, `Frames` in `ui_stream_tests.rs`.
