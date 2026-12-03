---
title: Plan README status lines are not kept up to date after implementation
author: Mac02
date: 2026-11-21
branch: ui-departments-2
id: l-27170d8a
scope: repo
status: active
src: agent
touches:
  - src/main.rs
---

## Decided
To learn whether an organization plan has landed, read the user docs under docs/ and the plan's final integration document or completion record, not the status line at the top of its README. Implementation sessions update the final integration document and docs/, and often leave the README's opening "Status: proposed" line as it was.

## Tried and ruled out
Using README status lines to decide what a new plan may depend on. A UI plan written that way assumed the company was not a department and that desks could lack a department, after main had changed both.

## Watch out
Before writing a plan that touches departments, read docs/departments.md (Administration, Resources, Spend caps) and trace the current authority functions. Don't infer the model from older plans.

In the code:
plan/NN-*/README.md status lines vs plan/NN-*/NN-integration-and-final-verification.md completion records; docs/departments.md; src/application/use_cases/department.rs (visible_departments, managed_units).
