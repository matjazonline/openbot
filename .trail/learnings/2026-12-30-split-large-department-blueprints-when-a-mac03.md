---
title: Split large department blueprints when a valid preview exceeds the apply deadline
author: Mac03
date: 2026-12-30
branch: main
id: l-5a6061b6
scope: repo
status: active
src: agent
---

## Decided
Ship independent imports for the parent department and each child. Preview, apply, then preview again against the same parent on fresh PostgreSQL with the production hold limits. This proves an install fits the actual write window.

## Tried and ruled out
A single document creating four departments, four desks and twelve agents passed the pure planner and the database preview at 300 of 384 cost units but returned Deadline during apply in a debug build. The separate imports all applied and replayed with zero proposed changes. Increasing the hold would interfere with workflow lease renewal.

## Watch out
In the code: src/adapters/persistence/blueprint_apply/hold.rs distinguishes production deadlines from test suite holds. Follow plan/next-level/19-runtime-setup.md and use the new parent as the target for each child.
