---
title: A test that deletes an agent run through retention must first expire its history payload
author: Mac02
date: 2026-12-15
branch: main
cost: { minutes: 147, tokens: 951908 }
id: l-86c155bf
scope: repo
status: active
src: agent
---

## Decided
To prove that rows tied to a run cascade away, delete the run through the production retention path (`retire_tree`), not with a raw DELETE under `session_replication_role = replica` (replica mode disables FK cascades, so such a test proves nothing). For an `agent.run` run, first expire its history payload exactly as `agent_history_retention` does, because retention refuses to retire a run whose history payload is still retained.

## Tried and ruled out
- Raw DELETE of executions in replica mode: cascades never fire; the old p05 test passed while proving nothing.
- `retire_tree` on a fresh agent run: returns `None` (not eligible) because `agent_history_exchanges.payload_retained` pins the source run.
- Setting only `payload_retained = false`: violates the table's CHECKs; expiry must also set `payload_expired_at`, `output = NULL`, `frozen_preparation = NULL`.

## Watch out
Backdating `workflow_runs.finished_at` past 90 days is still needed (replica mode only for that UPDATE). The eligibility SQL (`storage_retention_eligible.sql`) has many other pins (pending jobs, waits, learnings.pass_run_id, skill_revisions.decision_id); a `None` from `retire_tree` means one of them holds.

In the code: `src/adapters/persistence/workflow/storage_retention.rs` (`retire_on`), `storage_retention_eligible.sql`, `agent_history_retention.rs` (payload expiry UPDATE), test `learning_fold_run_practices_matches_prepared_and_recent_use_scoping`.
