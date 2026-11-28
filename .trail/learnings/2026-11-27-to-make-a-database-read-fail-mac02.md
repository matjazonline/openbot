---
title: "To make a database read fail in a test, drop the table; renaming it does not break cached queries"
author: Mac02
date: 2026-11-27
branch: plan08_ph1
cost: { minutes: 255, tokens: 2210598 }
id: l-f62d42e3
scope: repo
status: active
src: agent
touches:
  - plan/09-rooms/phases/p05/docs/logs/09R-P05-D1-r1-decision-text.md
  - plan/09-rooms/phases/p05/docs/logs/09R-P05-D1-r2-decision-text.md
  - migrations/20260817000000_init_schema.sql
  - src/domain/entities/department.rs
  - src/domain/entities/room_timeline.rs
  - src/domain/entities/room_timeline_tests.rs
  - src/domain/entities/message_view.rs
  - src/adapters/persistence/room_timeline.rs
  - src/adapters/http/pages/room_timeline.rs
  - src/adapters/http/routes/ui_room_stream.rs
---

## Decided
A DB-backed test that needs a real `AppError::Database` from a production read (not a stand-in reader) drops the table the read uses (`DROP TABLE room_threads CASCADE`) after the stream or handler has started. Each test runs in its own database, so the drop is contained.

## Tried and ruled out
`ALTER TABLE room_threads RENAME TO …` left the read working: sqlx caches prepared statements per pooled connection, and a Postgres prepared plan refers to the table by OID, so a connection that already ran the query keeps reading the renamed table. The stream test stayed green with the classifier never reached.

## Watch out
A stand-in that fails an unclassified read proves nothing about the branch you meant. Name the read whose error you need, and keep a counterfactual (here `is_refusal` → `true` must fail the test). The thread stream also sends the thread's existing messages after its first `activity` frame; drain them before injecting the failure, or `expect_closed` sees a message frame.

In the code: `src/adapters/persistence/workflow/room_stream_e2e_tests.rs` `room_stream_a_database_failure_in_the_room_read_ends_without_an_access_event`; `src/adapters/http/routes/ui_room_stream.rs` `is_refusal`; p05 finding `09R-P05-B1-R1-F2`.
