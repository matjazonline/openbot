---
title: A consumed reconciliation proof can still be returned to its own attempt
author: Mac02
date: 2026-12-28
branch: main
id: l-03e89719
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/action_reconciliation_prior_bounds_tests.rs
  - src/adapters/persistence/workflow/action_snapshot_support.rs
---

## Decided
Select the unrelated remote entry by its invocation and attempt number before testing proof refusal. The attempt that consumed the last proof can still see that proof when excluded from the lookup. A refusal test must identify a different attempt.

## Tried and ruled out
The first JSON snapshot row looked like a stable old entry. The full suite returned a real proof there while the focused replay passed. Snapshot ordering compares serialized rows, so generated IDs can put the consuming entry first. Tightening production lookup would break legitimate recovery.

## Watch out
Keep both the positive lookup for the consumer and the negative lookup for the earlier entry. A green rerun alone says little because most row orders already pass.

In the code: src/adapters/persistence/workflow/action_reconciliation_prior_bounds_tests.rs (scheduled_128, consume_128, refuse_129), src/adapters/persistence/workflow/action_snapshot_support.rs (relation_rows).
