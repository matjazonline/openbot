---
title: "Department workspace shows managers their own subtree's work and attention, limited to desks they can view"
author: Mac02
date: 2026-11-21
branch: ui-departments-2
cost: { minutes: 18, tokens: 245567 }
id: l-81dab914
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/authorization.rs
  - src/application/attention.rs
---

## Decided
In the department workspace (plan ui-department, phase ws2), operational numbers (runs, attention, activity) cover only "inspectable desks": desks the reader can view AND whose department they manage (owner, root admin, or lead of it or an ancestor). This is the batch form of main's rule for opening a run on a desk, so the workspace never shows work the reader could not already open run by run. The user chose (2026-11-21) to extend the team attention queue, which main keeps for owners and root admins, to department managers for exactly those desks, via a new named entry rather than loosening the existing one. Other choices made then: run counts cover only desks a department owns directly (not its subtree); the detail page shows spend against caps to managers, labelled as counted over the subtree; Plan08 goal units are integrated when that plan lands.

## Tried and ruled out
- Keeping team attention admin-only (main's rule) with a restricted slot for leads: the user preferred leads seeing their subtree.
- Subtree run rollups: rejected for direct ownership, which matches the run board's department filter and makes the company summary equal the sum of the visible cards.
- A "No department" remainder: every desk now has a department; work not on a desk (company-associated runs, agents' direct addresses) is left to the run board.

## Watch out
A grandparent-level lead manages a grandchild department but may lack the view grant on its members-only desk; that desk's work must stay out of their numbers. Prove the inspectable set equals per-desk Inspect authorization in a test.

In the code: src/application/workflow/authorization.rs:250-269 (desk view + ManagementTarget::Unit), src/application/attention.rs list (TeamWork admin-only), WorkflowReads::run_board_counts, CompanyUseCases::unit_budget_states; decision UI-DEP-WS2-D1 in plan/ui-department/phases/ws2/docs/TASK.md.
