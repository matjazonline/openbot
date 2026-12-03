---
title: "Workflow workers run a committed step's successor at once, and load, not chaining, times out long steps"
author: Mac02
date: 2026-11-30
branch: ui-departments-2
cost: { minutes: 123, tokens: 1161202 }
id: l-b7e42f7f
scope: repo
status: active
src: agent
touches:
  - README.md
  - plan/ui-department/phases/ws2/docs/HANDOFF.md
  - plan/ui-department/phases/ws2/docs/REVIEW.md
  - plan/ui-department/phases/ws2/docs/TASK.md
  - plan/ui-department/phases/ws2/docs/agent-review-findings.md
  - plan/ui-department/phases/ws2/docs/agent-review-notes.md
  - plan/ui-department/phases/ws2/docs/logs/UI-DEP-WS2-B4-R1.evidence.json
  - plan/ui-department/phases/ws2/docs/logs/UI-DEP-WS2-B8-R1.evidence.json
  - plan/ui-department/phases/ws2/docs/logs/b8-full-check-started.txt
  - plan/ui-department/phases/ws2/docs/logs/b8-full-check.txt
---

## Decided
A workflow worker takes the successor that its own committed step names straight away, instead of
waiting for the next fair poll (about 2 s per step before). Only a committed I/O completion, a pure
batch that committed at least one step, or a resumed wait names a successor; a replay, refusal,
error or deferral never does. A page buys at most one page of successors and one poll interval of
successor time, and a successor's own result ends only its chain, never the page's reactions.

## Tried and ruled out
- Faster rescans after progress (two early polls): persistence cannot tell progress from a no-op
  for every call, and the cursor horizon still costs a scan.
- Blaming the chain for Doop agent test timeouts on a loaded machine: with chaining forced off the
  same module failed as often (5, 6, 7 of 7 against 5, 5, 4), with the same signature.

## Watch out
- Doop agent document tests and other long I/O steps time out on an overloaded machine (load above
  the core count) because the first lease renewal, at 10 s of a 30 s lease, misses its 2.5 s bound;
  the step is interrupted at about 12.5 s and its retry comes too late. Check `uptime` and other
  cargo runs before reading a red full suite as a regression.
- A single early A/B on a loaded machine can point the wrong way; alternate the variants.

In the code: src/application/workflow/worker.rs (`run` successor loop, `ChainBudget`,
`committed_successor`, `batch_successor`, `wait_successor`); src/application/workflow/supervise.rs
(renewal stop); src/application/workflow/lease.rs (`heartbeat`, `supervision_guard`).
