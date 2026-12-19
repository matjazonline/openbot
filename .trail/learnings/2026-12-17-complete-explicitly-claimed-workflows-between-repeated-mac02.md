---
title: Complete explicitly claimed workflows between repeated harness calls
author: Mac02
date: 2026-12-17
branch: review-code
id: l-22e6f30c
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/layer_skill_tests.rs
  - src/adapters/persistence/workflow/agent_history_thread_tests.rs
  - src/adapters/persistence/workflow/lease_claim.rs
  - src/adapters/persistence/workflow/fairness.rs
---

## Decided

When a history test runs the agent handler directly and then claims another activation, complete the successful activation through `WorkflowCompletion::complete_io` with its original fence and result. This matters because the handler settles the conversation exchange while workflow completion releases the job lease and its dispatch slot.

## Tried and ruled out

The frozen skill replay's first two calls and provider assertions passed, while its third `HistoryThread::next` returned no claim and panicked. The isolated backtrace located the failure at the third claim. Reusing the real workflow completion port fixed the replay with the ordinary capacity policy and no retry loop.

## Watch out

A two-call fixture can pass while leaving both dispatch slots occupied. Prepare and inspect overlapping work only when overlap itself is the behavior being tested. Finish manually claimed jobs through the port before adding more calls to the same company fixture.

In the code: `layer_skill_tests.rs` runs the frozen `read_skill` replay, `agent_history_thread_tests.rs` claims explicit activations, and `lease_claim.rs` consults `fairness.rs` before installing each job lease.
