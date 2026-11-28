---
title: "A reply into a room thread is an internal entry, not an email release"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 198, tokens: 1559200 }
id: l-6533fcf5
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/room_budget_race_e2e_tests.rs
  - src/adapters/persistence/workflow/room_budget_steps_e2e_tests.rs
  - src/adapters/persistence/workflow/room_budget_history_e2e_tests.rs
  - src/adapters/persistence/workflow/knowledge_message.sql
---

## Decided
A workflow reply whose source message sits in a room thread is judged as an internal room entry by the
release check: destination level = content level. The room's readers see it through their live levels
(the UI redacts over-level entries per viewer; the room mention notice guard compares the message level
with the recipient's). This is gate 09R-P04-D1 D1.3 ("an internal room entry is not a release").

## Tried and ruled out
- Leaving it as a `reply` release: room-turn runs inherit `delivery_policy = deliver` from the posting
  intent and room messages have audience `external_conversation`, so the reply was checked as an email +
  thread release. The completion's second check against the frozen in-app recipient (no address) matched
  no principal, which reads as PUBLIC, so every room reply from a run that read anything above public failed
  `knowledge.audience_below_content` whoever the members were. p03's tests never saw it because their runs
  stayed at content level 0.
- Admitting room-turn runs `in_app_only` instead: the reply-proposal guard ("channel response proposal
  requires its exact action and approval") ties the frozen action to the intent's policy, and every room
  family stalled.

## Watch out
A room test that never raises the run's content level cannot catch release regressions; keep the control
test `room_audience_a_reply_above_public_in_an_owner_only_room_is_published`.

In the code: `src/adapters/persistence/workflow/knowledge_message.sql` (`in_room` on the reply's source
association → `internal` clearance, excluded from `email`/`thread`); evaluated by
`knowledge_release::evaluate_on` for both current and frozen recipients.
