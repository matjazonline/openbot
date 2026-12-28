---
title: Load Agent history when the run pane scrolls
author: Mac03
date: 2026-12-26
branch: workflow-viz
id: l-aca69420
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/pages/workflow_runs/history.rs
  - scripts/tests/workflow-runs.mjs
---

Use `intersect once` for the native Agent history loader in a workflow run. Match it with the `intersect` event when a fresh authorised step restores an already-open history disclosure. Keep initial loading lazy, preserve the current list read when its disclosure closes, and retry a failed list through the same GET when the reader reopens it.

The pinned HTMX `revealed` trigger listens for window scroll and resize. The run pane scrolls inside its own container. Waiting longer, opening the history summary and scrolling its loader into view in the container still left a processed, visible loader showing “Loading agent history…” without making a request. The nested-pane Chrome regression scrolls only that container and keeps the window offset fixed. The real completed-agent tool replay on the final served asset verified the first authorised history list and closing/reopening both its history and activation while the list was pending. The separately generated native history browser fixtures exercise ordinary keyboard pagination and retry.
