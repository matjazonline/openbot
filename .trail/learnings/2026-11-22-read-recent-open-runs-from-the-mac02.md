---
title: "Read recent open runs from the newest-first run list, not the run board's cards"
author: Mac02
date: 2026-11-22
branch: ui-departments-2
cost: { minutes: 149, tokens: 514357 }
id: l-bf2af77a
scope: repo
status: active
src: agent
touches:
  - src/application/department_workspace/mod.rs
  - src/adapters/persistence/workflow/department_workspace_tests.rs
  - src/application/department_workspace/tests.rs
  - plan/ui-department/phases/ws2/docs/TASK.md
  - src/application/workflow/reads.rs
  - src/adapters/persistence/workflow/child_test_support.rs
---

## Decided
A "most recent open work" preview reads the run list (newest first, limited in SQL) filtered to the reader's inspectable desks and open states. Team attention items shown to a manager who is not a company admin carry no links at all: every destination (decision, escalation, delivery, run, binding page) needs a role that managing a department does not give.

## Tried and ruled out
Reusing the run board's card read for a preview: it returns each open column oldest first and stops at 51 cards, so once one state holds more than 51 runs the newest are never read.

## Watch out
Each workflow persistence test fixture gets its own database, so a second Org/fixture is not a second tenant in the same database. Use the fixture's `foreign()` for cross-tenant checks.

In the code: `RunFilter.channels` / `RunFilter.open` in src/application/workflow/reads.rs; `DepartmentWorkspace::work_preview`; `AttentionUseCases::managed_team_work`; `AdmissionFixture::foreign` in src/adapters/persistence/workflow/child_test_support.rs.
