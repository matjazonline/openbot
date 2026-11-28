---
title: "A room discussion shares 128,000 tokens and trims history to fit, with no per-call room cap"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 2, tokens: 21002 }
id: l-ab28fa1b
scope: repo
status: active
replaces: l-1689aca4
src: agent
touches:
  - src/adapters/persistence/workflow/agent_history/selection.rs
  - src/application/workflow/agent_context.rs
  - src/adapters/harness/rig/execution.rs
---

## Decided
All agent turns that follow one human request in a room (a discussion) share 128,000 input+output tokens; the user chose it over the plan's proposed 32,000. Room calls keep the agent's ordinary limits (server ceiling, the model's max output). History is instead trimmed: newest exchanges that fit both the model's limit and what is left of the discussion allowance, frozen when the step is prepared. Later, compaction can replace trimming in the same selector. Running out of allowance stops the whole discussion (queued and active turns cancelled with room.token_limit, discussion state exhausted).

## Tried and ruled out
- 32,000: a call reserves its request bytes (1 byte = 1 token) plus the model's maximum output (default 16,384) before it runs, and history grows (measured 25,749 bytes on the first call of a later discussion in one thread), so long threads were refused permanently.
- A fixed room per-call cap (first 4,096 output, then a 24,576 total): the history planner counts bytes twice plus about 8 KB of fixed overhead, so 24,576 left only about 8 KB for prompt, tools and history. The user rejected a room cap: the real limit is the model/agent context, and old messages should be dropped instead.

## Watch out
- The allowance is derived from model_usage_calls by the turns' root runs (settled actual plus unsettled reserved); the reservation check at call time is authoritative, and trimming only makes the first call of a step fit.
- Tool results can still grow a later call past what is left; that stops the discussion with room.token_limit.

In the code: gate text plan/09-rooms/phases/p04/docs/logs/09R-P04-D1-r3-decision-text.md (D1.6); history selector src/adapters/persistence/workflow/agent_history/selection.rs; budget src/application/workflow/agent_context.rs (history_budget, request_limit); reservation = request bytes + policy.request_output_tokens in src/adapters/harness/rig/execution.rs.
