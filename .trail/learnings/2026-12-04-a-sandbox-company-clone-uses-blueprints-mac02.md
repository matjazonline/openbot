---
title: "A sandbox company clone uses Blueprints in a clone mode, real operators plus stand-ins, and no simulated time"
author: Mac02
date: 2026-12-04
branch: plan08_ph1
cost: { minutes: 1, tokens: 2327 }
id: l-88d7454b
scope: repo
status: active
replaces: l-9369c29b
src: agent
touches:
  - migrations/20260817000000_init_schema.sql
  - src/application/blueprint/document/mod.rs
  - src/application/blueprint/parse.rs
  - src/adapters/protocols/email/types.rs
---

## Decided

User, 2026-12-04, accepted the review of the two eval plans and had them rewritten:

- A clone sorts setup into promotable (what a Blueprint carries, editable), clone-only (stubs, tool
  grants, HTTP/MCP procedures, skill files; read-only in the sandbox) and omitted (reported). What
  can be edited is what can be promoted, and a promotion ends with a re-export fidelity check.
- People inside a sandbox are real operators (owner or root admin of the parent, checked on every
  request) and stand-ins, a new principal kind with no user.
- The egress wall rests on credential refusal, deny-all destination policy and one claim
  eligibility predicate, plus a CI check that fails on a new outbound path.
- Evals build a live-model slice first; scripted mode is a wiring check only.

## Tried and ruled out

- Keeping production admins as themselves in the sandbox: behavior would depend on who is an admin.
- Patching each worker with a production-only filter: fails open for the next worker.

## Watch out

- Every company needs a real person as root owner at level 9, and the root unit slug must equal the
  company slug, so a sandbox cannot be made of stand-ins only and its root slug differs.
- Blueprint export refuses past 32 units, 64 agents or the byte bound; such a company cannot clone.
- There is no clock abstraction; delay-based escalation and timeouts cannot be tested.
- Desk endpoints are namespaced by company id, so cloned desks do not collide (an earlier note
  said the opposite).

In the code:
- Plans: plan/01-eval-sandbox-companies/, plan/02-company-evals/
- `companies_root_owner_agreement`, `membership_of`: migrations/20260817000000_init_schema.sql
- `Omission`: src/application/blueprint/document/mod.rs:751; bounds: src/application/blueprint/parse.rs
- `EmailEndpointKey::namespace`: src/adapters/protocols/email/types.rs:50
