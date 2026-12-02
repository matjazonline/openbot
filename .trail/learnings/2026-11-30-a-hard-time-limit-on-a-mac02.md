---
title: "A hard time limit on a Postgres transaction needs a client timeout and a fenced cancel, not lock or statement timeouts"
author: Mac02
date: 2026-11-30
branch: plan08_ph1
cost: { minutes: 255, tokens: 2262894 }
id: l-b2b978f3
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/blueprint_hold_tests.rs
  - src/application/blueprint/plan/agent_rules.rs
  - src/adapters/persistence/blueprint_apply/hold.rs
  - plan/10-blueprints/phases/p05/docs/HANDOFF.md
  - src/adapters/persistence/department/archive.rs
---

## Decided
A blueprint apply must free the company row by a hard end (renewals wait on it with a 2 s bound). The end is enforced by the client: the apply's work runs under `tokio::time::timeout_at(end)`; on elapse the work is dropped wherever it is (in a statement or in application code such as a workflow compile), the statement it left running is cancelled from a second pool connection, and the connection is drained before the savepoint rolls back.

## Tried and ruled out
- Setting `lock_timeout`/`statement_timeout` to the time remaining at each step's start: both count from each statement's own start, so a step with several statements ran 150 ms past the end in a test that blocked its second statement.
- A watchdog that calls `pg_cancel_backend` at the end: costly steps spend their time compiling in Rust with the backend idle, and Postgres discards a cancel that reaches an idle backend, so nothing stops.
- `transaction_timeout`: it terminates the session, so no refusal can be returned.

## Watch out
- Fence the cancel to the transaction: `SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE pid = $1 AND xact_start = $2`. A cancel abandoned at its own bound can arrive later and would otherwise hit the next transaction on that pooled connection.
- sqlx 0.8 after a dropped query: every call starts with `wait_until_ready`, which returns the drained error response once and keeps the pending count; call `ping()` until it answers without a database error before the rollback.
- `SET LOCAL` timeouts set inside a savepoint outlive its release; restore the caller's bounds after a successful apply.
- Timing tests for this are meaningless under parallel load; they run serially in a gate script that also checks it measured something.

In the code: `src/adapters/persistence/blueprint_apply/hold.rs` (`Backend::stop_on`, `settle`), `apply_on` in `blueprint_apply/mod.rs`, `scripts/blueprint-hold-budget.sh`, tests in `blueprint_hold_tests.rs` and `workflow/blueprint_hold_renewal_tests.rs`.
