---
title: "Archiving a unit while the archiving person posts into it can fail one side, so race tests post as someone else"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 120, tokens: 823440 }
id: l-6dc95053
scope: repo
status: active
src: agent
touches:
  - plan/09-rooms/phases/p04/docs/logs/09R-P04-D2-r1-decision-text.md
  - src/adapters/persistence/workflow/room_goal_e2e_tests.rs
  - src/adapters/persistence/workflow/room_lifecycle_e2e_tests.rs
  - plan/09-rooms/phases/p04/docs/logs/09R-C005-draft.md
  - src/adapters/persistence/company_level_authority.rs
  - src/adapters/persistence/department/archive.rs
---

## Decided
Concurrent archive-vs-inbound tests post as a second person, not as the owner who archives. Archive takes its actor's principal row FOR UPDATE (lock_team) before the subtree channels' gates, while an inbound message takes its channel gate shared and then checks its author key against that same principal. When one person does both at once, one side fails whole: the archive by its 1 s department-write lock budget (DatabaseTimeout), or the inbound by deadlock detected. The outcome is safe but spurious, it predates rooms and desks share the same order. No reorder was made in Plan 09 p04; it is carried to p06 as notice 09R-C005 item 2.

## Tried and ruled out
Accepting DatabaseTimeout in the race test and retrying: it hid the inversion and left the deadlock side unhandled.

## Watch out
ingest_canonical returns AppError::Superseded ("route it again") when an archive bumped the channel's settings revision mid-routing; the caller routes again and then gets the archived refusal. Tests must retry once, as a transport does.

In the code: src/adapters/persistence/company_level_authority.rs lock_team and start (lock_timeout 1000ms); src/adapters/persistence/department/archive.rs supersede_routing_on; room_lifecycle_e2e_tests.rs request/person helpers.
