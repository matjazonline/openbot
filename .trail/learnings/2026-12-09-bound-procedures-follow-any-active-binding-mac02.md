---
title: Bound procedures follow any active binding unit manager
author: Mac02
date: 2026-12-09
branch: main
id: l-ae7ee000
scope: repo
status: active
replaces: l-cfa5b983
src: agent
touches:
  - src/adapters/persistence/administration.rs
  - src/adapters/persistence/workflow/definitions.rs
  - src/adapters/http/routes/workflows/definitions.rs
---

## Decided

The user resolved the Plan06 README/01B.4 conflict: a procedure with active bindings
is managed by managers of ANY unit with a current active binding. The recorded
creating department governs only when no active binding exists. Publishing does
not require authority over every existing binding; creating/moving a binding still
requires authority over its actual target unit.

Creation commands retain the destination workflow identity. If that same-company
definition already exists, its current management authority applies before any
collision or replay result. Only actual absence uses the creating unit.

## Tried and ruled out

Always using the recorded department contradicts the user's chosen binding rule.
Identity-free creation authority exposes another unit's existing definition via
conflicts or repeated template-copy keys; independent D3 review found that gap.

## Watch out

Use the current binding configuration/version, excluding inactive and historical
revisions. Recheck current target authority on template-copy conflict replay, even
when the original creator still manages its former department. Keep configuration
management separate from conversation View and current authenticated provenance.

In the code: plan/06-delegated-administration/README.md decision3;
src/adapters/persistence/administration.rs and workflow/definitions.rs;
src/adapters/http/routes/workflows/definitions.rs; p01 D3/r4 review records.
