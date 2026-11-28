---
title: "A room discussion records one goal, set by its first turn that resolves one, and later turns inherit it before the room's unit chain"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 120, tokens: 823440 }
id: l-6aac67e8
scope: repo
status: active
src: agent
touches:
  - plan/09-rooms/phases/p04/docs/logs/09R-P04-D2-r1-decision-text.md
  - src/adapters/persistence/workflow/room_goal_e2e_tests.rs
  - src/adapters/persistence/workflow/room_lifecycle_e2e_tests.rs
  - plan/09-rooms/phases/p04/docs/logs/09R-C005-draft.md
  - src/application/workflow/goals.rs
  - src/adapters/persistence/workflow/goals.rs
---

## Decided
room_discussions.goal_unit_id is NULL at creation and set once, by the first admitted turn whose run records a goal; triggers keep it a live goal when set and fixed afterwards. goal_of reads it after the parent and before the thread and the unit chain, with 08's fall-through: an archived or no-longer-goal discussion goal counts as none. Gate 09R-P04-D2 r2, Plan 09 p04.

## Tried and ruled out
Freezing "no goal" as authoritative: it needs a second column and makes room runs the one place a live goal above the desk is ignored. Resolving the goal when the inbound request opens the discussion: the inbound path holds the room's gate and must not take unit locks, which archive takes before gates.

## Watch out
A discussion's runs can record two goals only after the tree changed mid-discussion (a unit made a goal, the room's unit moved), at most within its 15-minute deadline. An open discussion with a goal counts as open work for archiving that goal, even from a room outside the subtree, and then the archive is not cancellable.

In the code: src/application/workflow/goals.rs goal_of; src/adapters/persistence/workflow/goals.rs resolve_on; admission_write.rs (freeze after the run insert); department/archive.rs open_work_on, goal_discussions_elsewhere_on.
