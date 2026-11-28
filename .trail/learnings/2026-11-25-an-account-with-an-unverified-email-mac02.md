---
title: An account with an unverified email still posts as a verified sender; only observed identities are refused on member-only channels
author: Mac02
date: 2026-11-25
branch: plan08_ph1
cost: { minutes: 44, tokens: 329515 }
id: l-a21a55b2
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/room.rs
  - src/adapters/persistence/room_tests.rs
  - src/adapters/persistence/room_competing_tests.rs
---

## Decided
Room tests pin what actually happens: a company member whose account email is unverified still has a `verified` account identity row, so canonical ingest treats them as a verified sender and a room admits their post (and their principal-bound room grant lets them read). What a room refuses is an *observed* identity mapped onto a member's principal. The p01 gate assumed the opposite (unverified account refused); the test was corrected, not the code.

## Tried and ruled out
- Simulating a teammate leaving by deleting their root `department_members` row raw: blocked by `principals_company_user_fk`. Demote the principal instead (`UPDATE principals SET kind='external', user_id=NULL`), which fires the same retirement trigger the product uses.
- Building authorization-matrix desks in a populated unit: department sync adds `department_membership` grants and muddies the comparison. Put matrix desks in an empty unit.

## Watch out
- Address slugs refuse underscores (`addresses_slug_format`), so don't derive test slugs from provenance names like `room_membership`.
- A unit's auto-created desk already owns its slug (e.g. "fallback"); pick distinct slugs for extra desks.

In the code: src/adapters/persistence/room_tests.rs (`room_authorization_ingest_observed_identity_refused_unverified_account_posts`, `room_authorization_equivalence_matrix`, `room_schema_member_pins_the_root_membership_incarnation`); plan/09-rooms/phases/p01/docs/TASK.md "S3 as built".
