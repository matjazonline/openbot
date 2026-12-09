---
title: "A new column on delivery parts must be added to the owned-part guard's allowlist, and the reconcile schedule follows status through a trigger"
author: Mac02
date: 2026-12-08
branch: main
cost: { minutes: 1, tokens: 1475 }
id: l-54cabfc3
scope: repo
status: active
src: agent
touches:
  - migrations/20260817000000_init_schema.sql
---

## Decided
- Chat parts that enter `outcome_unknown` are scheduled for the reconcile sweep by one BEFORE trigger on every status transition, because several writers set part status (delivery queue, reaper, evidence, cancellation, workflow receipts) and a missed one would leave a part unscheduled for ever. Exits clear the schedule and the lease. CHECKs make a missed case fail loudly instead.

## Watch out
- Parts of workflow-owned deliveries are guarded by `guard_owned_delivery_part`, which fails with 23514 ("owned delivery part payload and terminal truth are immutable") when any column outside its allowlist changes. A new column that a trigger or writer sets on a part must go into both allowlist arrays, otherwise every workflow delivery reaching that state breaks at runtime.
- BEFORE triggers on that table fire in name order, so the schedule trigger runs before the guard and the guard sees its changes.

In the code:
- migrations/20260817000000_init_schema.sql: `message_delivery_parts_reconcile_schedule` (function and trigger), `guard_owned_delivery_part` allowlist.
