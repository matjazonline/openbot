---
title: Sandbox lifecycle and stand-in provenance must survive row replacement attempts
author: Mac03
date: 2026-12-26
branch: main
id: l-0caf0758
scope: repo
status: active
src: agent
touches:
  - "migrations/20260817000000_init_schema.sql#guard_sandbox_lifecycle_removal"
  - "migrations/20260817000000_init_schema.sql#guard_sandbox_standin_removal"
---

Decided: The sandbox lifecycle exists for the life of its owning company. The stand-in's provenance exists for the life of its principal. The database refuses orphaned deletions while preserving legitimate company and principal teardown.

Ruled out: Checking the immutable fields only on UPDATE. A DELETE followed by an INSERT under the same key reset the published ceiling over a retained level-three document, or replaced the source identity while the simulated roles stayed attached. Both attempts passed the reciprocal and tenant checks with deferred constraints forced.

In the code: The lifecycle removal trigger runs before DELETE and checks that the company is gone. The stand-in removal constraint is deferred because teardown can cascade through lifecycle and principals in either order. The source-principal foreign key may clear the live witness when that source is physically deleted, while the original principal ID remains available.

Watch out: Replay a deletion and replacement together, force deferred constraints, reread the retained facts, and exercise an actual cascade as the positive control. A constraint that only proves a final row exists does not prove that the row retained its identity or published limits.
