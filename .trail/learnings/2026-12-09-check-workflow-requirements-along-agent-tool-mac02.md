---
title: Check workflow requirements along agent tool edges before a run starts
author: Mac02
date: 2026-12-09
branch: main
id: l-281cdc4f
scope: repo
status: active
replaces: l-9091bbc9
src: agent
touches:
  - src/adapters/persistence/workflow/agent_manifest/mod.rs
  - src/adapters/persistence/workflow/agent_manifest/capture.rs
  - src/application/workflow/memory.rs
  - src/adapters/persistence/workflow/autonomous_memory_scope_tests.rs
---

## Decided
Validate each reachable workflow's local-unit requirement in the bounded admission dependency closure, using the already resolved base department. Ordinary published children and workflows reached through selected agents' workflow tools share this preflight boundary.

## Tried and ruled out
Checking only the root PublishedBundle and its children missed agent-tool workflow edges. A real regression test admitted a company-wide root with an own-unit memory tool descendant; the guard would otherwise fail only when that descendant executed, after earlier effects could occur.

## Watch out
A scope_unavailable refusal at the eventual memory step protects access but does not establish admission-before-effects behavior. Keep the negative root-admission test and real desk positive case, including unchanged run/job/delivery counts and zero provider calls for the refusal.

In the code: src/adapters/persistence/workflow/agent_manifest/{mod,capture}.rs stores the resolved department and checks each workflow node; src/application/workflow/memory.rs::needs_local_unit handles the published bundle portion. Tests: src/adapters/persistence/workflow/autonomous_memory_scope_tests.rs. Evidence: plan/05-scopes/phases/p02/docs/logs/B1-R2-own-preflight-red-r2.txt (Created before correction), B1-R2-focused-r1.txt (both negative and positive pass).
