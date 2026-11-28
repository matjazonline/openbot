---
title: "The local-agent cut-points e2e test times out under suite load, and the room_ test filter also selects it"
author: Mac02
date: 2026-11-28
branch: plan08_ph1
cost: { minutes: 1, tokens: 3280 }
id: l-bec9cd04
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/local_agent_e2e_tests.rs
---

## Decided
Treat an `Elapsed` failure of `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry` under full-suite or family load as a known load timeout, not a regression of the change under test, provided it passes alone. Plan 09 p06 left its waits (15 s per stage while spawning Node peers and restarting a TLS server, across 8 cuts) unchanged because the cause lies outside the rooms work.

## Tried and ruled out
- Plugin reconnect backoff piling up across the server restart: ruled out, `Peer::reopen` spawns a fresh peer after the restart.
- Blaming plan 09: the same `Elapsed` at `local_agent_e2e_tests.rs:282` is in logs from plan 03 p04 (R5-final-check3), plan 06 p01 (M1-merge-lib-tests) and agent-workflow-call p02, all before plan 09.

## Watch out
- `cargo test -- room_` also matches `cloudroom_` tests, so this test runs among the heavy room e2e tests in any room-family run.
- The stall is in the ready wait after the peer reconnects; making it load-tolerant means finding why that wait slows, not only lengthening the 15 s bound.

In the code: src/adapters/persistence/workflow/local_agent_e2e_tests.rs (`ready`, `Peer::event`, `state`); plan/09-rooms/COORDINATION.md 09R-C005 item 4.
