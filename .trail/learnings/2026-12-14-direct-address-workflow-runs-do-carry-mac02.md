---
title: Direct-address workflow runs do carry a thread id; the create-table check that forbids it is dropped later in the init schema
author: Mac02
date: 2026-12-14
branch: review-code
cost: { minutes: 33, tokens: 483937 }
id: l-1e1bcbbf
scope: repo
status: active
src: agent
touches:
  - migrations/20260817000000_init_schema.sql
---

## Decided
When reasoning about which conversation a workflow run belongs to, treat `workflow_runs.thread_id` as set for both desk runs (`channel_id`) and an agent's direct-address runs (`principal_id`). Run-scoped readers (diagnostics, failure notes, follow eligibility) can filter direct runs by thread.

## Tried and ruled out
Reading the `CREATE TABLE public.workflow_runs` block alone: its `workflow_runs_check CHECK (thread_id IS NULL OR channel_id IS NOT NULL)` suggests direct runs never have a thread. That led to a wrong conclusion during the 2026-12-14 review, which was corrected before the plan was written.

## Watch out
The init schema adds and drops constraints far below a table's definition. Grep `ALTER TABLE public.<table>` across the whole migration before trusting a constraint you saw in the CREATE TABLE block.

In the code:
- `migrations/20260817000000_init_schema.sql`, around line 6199: the original check.
- Around line 20860: `workflow_runs_principal_thread_key` is added.
- Around line 20863: `DROP CONSTRAINT workflow_runs_check`.
- Around line 20915: `workflow_admission_refusals` adds a foreign key on `(company_id, principal_id, thread_id)` to threads.
