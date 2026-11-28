---
title: "A room discussion gets 128,000 tokens, not the plan's 32,000, because reservations count request bytes"
author: Mac02
date: 2026-11-26
branch: plan08_ph1
cost: { minutes: 15, tokens: 356029 }
id: l-1689aca4
scope: repo
status: active
src: agent
touches:
  - src/adapters/harness/rig/execution.rs
  - src/application/workflow/agent.rs
  - src/application/workflow/agent_context.rs
---

## Decided
Each room discussion (all agent turns that follow one human request) shares a token allowance of 128,000 total input+output tokens. The user chose this over the plan's proposed 32,000. Every room model call is also bounded: at most 24,576 tokens of request (history trimmed to fit) and 4,096 tokens of output.

## Tried and ruled out
- 32,000 (the plan's default): a call reserves its request JSON bytes (1 byte = 1 token) plus its maximum output before it runs. The model's maximum output defaults to 16,384, and history fills up to a 131,072-token request limit. Measured on the p03 branching-cycle test, reserved input reached 20,162 bytes by turn 16 and 25,749 on the next discussion's first turn. Long threads would get about 2–4 turns, then permanent refusals.
- 64,000: a middle ground; it still lets the token limit bind before the 16-turn limit on ordinary long threads.
- Capping only the output (4,096) without bounding input: input alone still grows past the allowance.

## Watch out
- The allowance is derived from model_usage_calls by the turns' root runs (settled actual plus unsettled reserved), so the per-call bound decides how many calls fit, not real usage.
- If a call's mandatory input (system prompt, tools, current message, memory) alone exceeds the room bound, the run fails with agent.budget.

In the code: gate text plan/09-rooms/phases/p04/docs/logs/09R-P04-D1-r2-decision-text.md (D1.6); reviewer measurement logs/d1-r1-reviewer-reservation-sizes.txt; reservation = request bytes + policy.request_output_tokens (src/adapters/harness/rig/execution.rs); policy() in src/application/workflow/agent.rs; history budget in src/application/workflow/agent_context.rs.
