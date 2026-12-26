---
title: "A run's lineage root is set by an insert trigger, so tests that turn triggers off must copy it"
author: Mac03
date: 2026-12-15
branch: main
cost: { minutes: 1, tokens: 2031 }
id: l-f94eb595
scope: repo
status: active
src: agent
touches:
  - migrations/20260817000000_init_schema.sql
  - src/adapters/persistence/workflow/relay_level_carry_tests.rs
---

## Decided
`workflow_runs.lineage_root_run_id` (the rerun lineage the MCP provider idempotency key is scoped to) is written only by the BEFORE INSERT trigger `workflow_lineage_root`. Admission code never sets it, so every insert site, including test fixtures, gets it from one place. When the parent or rerun original is not found, the trigger falls back to the row's own id instead of raising. A missing or foreign parent/original is then refused by the immediate FKs `workflow_parent_execution_fk` / `workflow_rerun_original_fk`, so tests asserting those constraint names and SQLSTATE 23503 still hold. No committed row can keep the fallback.

The provider key is computed at dispatch (`provider_on`), not stored on the intent. Its inputs (lineage root, workflow, step, frozen action) are immutable. The intent table has many raw writers, and its key column is bound to the intent key by constraint.

## Tried and ruled out
Raising 23514 from the trigger when the lineage origin is missing. A BEFORE trigger runs before FK checks, so it masked the FK refusals that the rerun-schema and wakeup-parent guard tests assert.

## Watch out
Setting `session_replication_role = replica` disables this trigger. Any hand-written INSERT into `workflow_runs` under that role must copy `lineage_root_run_id` itself (a child copies its parent's), or it fails NOT NULL.

In the code: migrations/20260817000000_init_schema.sql (set_workflow_lineage_root, workflow_lineage_root trigger, preserve_workflow_parent), src/application/workflow/actions/provider_key.rs, src/adapters/persistence/workflow/action_receipts.rs (provider_on), src/adapters/persistence/workflow/relay_level_carry_tests.rs.
