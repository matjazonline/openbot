---
title: "Long room-turn engine tests need fresh scripted listeners per window, and cannot hold the company row to keep the sweep away"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 160, tokens: 801935 }
id: l-2d701a33
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/room_turn_tests.rs
  - src/application/use_cases/channel.rs
  - src/application/services/test_support/scenario.rs
  - src/adapters/persistence/workflow/message_ingress_tests.rs
  - src/application/workflow/message_admission.rs
  - src/adapters/harness/rig/workflow.rs
---

## Decided
Race the room deadline sweep against a publication without holding any lock: move the discussion's deadline into the
past at a milestone of the run and assert every outcome the race allows (sweep won / published after the deadline /
published before). Run engine tests that need many sequential turns in several `run_until` windows, each requiring
progress, and register a fresh scripted listener per agent before each window with the answers it still owes.

## Tried and ruled out
- Holding `companies FOR SHARE` in the test to keep the worker's sweep (which takes the company `FOR NO KEY UPDATE`)
  from running: the run itself then stalls (its own progress takes a company lock), so the reply never publishes.
  The only visible lock waiter was the sweep; the run's writers hit their 1 s lock_timeout and retried out of sight.
- One `run_until` for a 16-turn discussion: each room turn takes about 7 s at the workers' poll, the window is 30 s,
  and a scripted model listener lives only 60 s, so later calls fail as the generic retryable `agent.unresolved`.

## Watch out
`agent.unresolved` in a scripted engine test usually means the scripted listener is gone or out of answers, not a
product bug. The room pass runs inside the message-intent worker loop, so anything that blocks the sweep blocks intent
admission too.

In the code:
- `src/application/services/test_support/scenario.rs` (listener lifetime 60 s, `WAIT` 10 s)
- `src/adapters/persistence/workflow/message_ingress_tests.rs` `Deployment::run_until` (30 s window)
- `src/application/workflow/message_admission.rs` `MessageAdmissionWorker::run` (room pass in the intent loop)
- `src/adapters/harness/rig/workflow.rs` `failure` (catch-all → `agent.unresolved`)
- Examples: `room_turn_e2e_tests.rs` `room_discussion_limits_a_branching_cycle_…`, `room_discussion_limits_competing_deadline_and_publication_settle_one_way`
