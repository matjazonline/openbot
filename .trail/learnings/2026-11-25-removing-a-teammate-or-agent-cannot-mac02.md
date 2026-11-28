---
title: "Removing a teammate or agent cannot take the channel gate, so its access revocation races in-flight inbound mail"
author: Mac02
date: 2026-11-25
branch: plan08_ph1
cost: { minutes: 12, tokens: 288980 }
id: l-cb67fea8
scope: repo
status: active
src: agent
touches:
  - plan/09-rooms/COORDINATION.md
  - plan/09-rooms/phases/p01/docs/TASK.md
  - plan/09-rooms/phases/p01/docs/HANDOFF.md
  - src/adapters/persistence/company/member_retirement.rs
  - migrations/20260817000000_init_schema.sql
  - src/adapters/persistence/thread/inbound.rs
  - src/application/use_cases/thread/ingest/routing.rs
  - src/adapters/persistence/channel_gate.rs
---

## Decided
Principal retirement (removing a teammate, deleting an agent or an account) revokes channel access through the principal demotion trigger, without taking the channel gate. Plan 09 p01 keeps it that way and accepts the window, as desks already do: the trigger bumps the channel's settings revision, so an inbound commit that checks the revision afterwards is refused as superseded; one that checked before blocks on the principal row and commits just after the removal, under the old authority.

## Tried and ruled out
Taking the channel gates inside retirement. Retirement already holds the company lock and the principal FOR UPDATE before it reaches the channels; ingress takes the shared gate first and then KEY SHARE on principals through its thread-principal foreign keys. Gating retirement would reverse that order and deadlock.

## Watch out
- Anything that must not act for a removed member (room turn admission, publication) has to recheck the live membership row in its own transaction; the gate and revision alone do not cover retirement.
- Ingress admits a sender the channel policy refuses if they are already a party to the thread. For rooms this fallback must be off, or a removed member keeps replying.

In the code:
- src/adapters/persistence/company/member_retirement.rs: retire_member_on (principal FOR UPDATE, then demotion UPDATE)
- migrations/20260817000000_init_schema.sql: department_principal_demoted (deletes grants, bumps settings_revision without the gate)
- src/adapters/persistence/thread/inbound.rs: verify_channel_settings (plain revision read after the shared gate)
- src/application/use_cases/thread/ingest/routing.rs: authorize_channel / thread_access_for (thread-party fallback)
- src/adapters/persistence/channel_gate.rs: gate protocol
