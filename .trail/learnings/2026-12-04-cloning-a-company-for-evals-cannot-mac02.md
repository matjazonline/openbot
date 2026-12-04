---
title: "Cloning a company for evals cannot rest on a Blueprint alone, and the app has no way to fake time"
author: Mac02
date: 2026-12-04
branch: plan08_ph1
cost: { minutes: 4, tokens: 132273 }
id: l-9369c29b
scope: repo
status: active
src: agent
touches:
  - src/application/blueprint/document/mod.rs
  - src/application/blueprint/parse.rs
  - migrations/20260817000000_init_schema.sql
  - src/application/use_cases/company.rs
  - src/application/ports/administration.rs
  - src/adapters/guarded_http.rs
  - src/adapters/embedding/mod.rs
---

Review of the two proposed eval plans (sandbox companies, company evals), 2026-12-04. These are
review findings checked against the code; the user has not yet accepted or rejected them.

## Decided

Nothing was decided or changed. The review found the concept sound (real runtime in a cloned
company, promotion through Blueprint preview/apply) but not ready to implement as written.

## Tried and ruled out

Nothing was tried; no code or plan file changed.

## Watch out

- A Blueprint is a bounded, lossy document, not a company copy. It leaves out 20 kinds of thing
  (not ten), including binding resources, non-default escalation, run-as, draft procedures and
  company-wide schedules, and it caps one document at 32 units, 64 agents and 64 procedures. A
  plan that says "any company clones cleanly" through it is wrong, and whatever the clone adds
  beyond a Blueprint cannot be promoted back through apply.
- There is no clock abstraction. Time is read directly in roughly 700 places in Rust and 300 in
  the schema, so "simulated timestamp" or "advance the clock" in a plan means a cross-cutting
  refactor. Delay-based escalation and timeout scenarios cannot be tested without it.
- A person principal needs a user, a company needs an owning user, and the UI authorizes the actor
  against rows in that same company. A sandbox that replaces humans with stand-ins while keeping
  normal UI editing has to say who the editor is and how authority comes from the parent company.
- A per-worker "production only" filter fails open for new code. About 20 non-test files build
  network clients, and several background workers are easy to miss (memory delivery, memory
  lifecycle, reply publication, attribution, mailbox listener).
- Workflow capacity is limited per company, so many short-lived companies owned by one tenant get
  many times that tenant's share unless the limit keys on the source company.
- Two links to the company row (channels, principals) do not cascade, so deleting a company needs
  an explicit order.
- Desk endpoints are unique across all companies, so a cloned desk needs a rewritten address that
  is mapped back before any diff against production.
- Knowledge embeddings run on a local CPU model, so retrieval in a sandbox needs no network.

In the code:
- `Omission` enum: src/application/blueprint/document/mod.rs:751
- Blueprint bounds (`MAX_UNITS`, `MAX_AGENTS`, `MAX_PROCEDURES`): src/application/blueprint/parse.rs
- `principals_kind_check`, `principals_shape_check`, `companies.user_id`, `workflow_capacity_policy`,
  `channel_bindings_deployment_endpoint_idx`, `channels_company_id_fkey`, `principals_company_id_fkey`:
  migrations/20260817000000_init_schema.sql
- Authorization entry points: `owned_company` (src/application/use_cases/company.rs:273),
  `require_management` (src/application/ports/administration.rs:116)
- Outbound destination policy: src/adapters/guarded_http.rs (`HttpDestinationPolicy`)
- Local embedder: src/adapters/embedding/mod.rs
- Plans reviewed: plan/01-eval-sandbox-companies/, plan/02-company-evals/
