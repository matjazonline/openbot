---
title: Reconnecting the Building stream to the same URL must keep the live-updates paused notice until the new connection opens
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 135, tokens: 1265325 }
id: l-cc301060
scope: repo
status: active
src: agent
touches:
  - plan/building-3d/05-review-fixes.md
  - plan/building-3d/phases/p05/docs/TASK.md
  - src/adapters/http/routes/building_events.rs
  - assets/building/building-view.js
  - scripts/tests/departments-browser.mjs
  - src/adapters/http/pages/mailbox.rs
  - plan/building-3d/COORDINATION.md
---

## Decided
Closing an errored SSE stream only clears the shell's "Live updates paused" notice (by dispatching `htmx:sseOpen`) when the view abandons that stream: a floor switch, or leaving the view. Any reconnect to the same URL counts as a retry: the notice stays until the new EventSource's own `onopen` fires.

## Tried and ruled out
A `retrying` flag passed only from the backoff timer. It missed the second same-URL reconnect path. When a closed stream asks for one region refresh per outage, the page update that follows calls `connectStream` on the CLOSED source. That path still went through the notice-clearing close, so "restored" flashed mid-outage. Working out the retry from "errored and same URL" covers both paths.

## Watch out
The shell keys interrupted streams by `source.url`, so a same-URL `htmx:sseOpen` from the view wipes the paused state even though nothing reconnected. A test that only polls for "paused" passes either way, because the next failed retry shows "paused" again. Record every notice change with a MutationObserver and assert "restored" appears once, at the end.

In the code:
- assets/building/building-view.js `connectStream` (`errored = streamErrored && state.streamUrl === url`), `closeStream({ retrying })`, `scheduleReconnect`
- scripts/tests/departments-browser.mjs `building_view_reconnects_a_closed_stream_with_backoff` (`window.__notices`)
- shell handlers: src/adapters/http/pages/mailbox.rs `htmx:sseError` / `htmx:sseOpen`
