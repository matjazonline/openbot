---
title: "Idempotency keys for MCP writes must come from the business operation, because a rerun gets a new run id"
author: Mac03
date: 2026-12-14
branch: main
cost: { minutes: 1, tokens: 1047 }
id: l-1a92d0de
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/mcp_runtime.rs
  - src/application/workflow/actions/service.rs
  - src/adapters/persistence/workflow/actions.rs
  - docs/rig.md
---

## Decided
Found while reviewing the bizi44 Meta ads remarks (2026-12-14). A workflow that writes to an
external MCP server and needs dedupe across retries should key each write on what the write is
about (idea id + variant number, variant id, ad id + action + schedule slot), not on `run.id`.

## Tried and ruled out
`<run id>:<step>:<n>` as a client key: rerunning a failed run creates a NEW run linked to the
original, with a new `run.id`, so every rerun sends fresh keys and duplicates the writes. Within
one run, openbot already never re-sends an uncertain call, so a run-id key adds almost nothing.

## Watch out
- openbot's own action key (`workflow-action:v1:<operation digest>`) is scoped to one run
  execution and is never sent to the MCP server; forwarding it as-is would not stop rerun
  duplicates.
- Inside `agent.run` the model sees at most 16,384 characters of each tool result (64 KiB
  stored); `mcp.call` results can be up to 1 MiB. Large reads belong in `mcp.call` steps whose
  output is passed to the agent as context.
- `mcp.call` strips binary content from results, so images must travel as URLs.

In the code:
- src/adapters/persistence/workflow/rerun_tests.rs:52 (rerun links a new run to its original)
- src/application/workflow/actions/service.rs:75 (internal idempotency key)
- src/adapters/persistence/workflow/actions.rs:92 (intent lookup scoped by run + execution)
- src/application/workflow/mcp_runtime.rs:231 (omit_binary_content)
- docs/rig.md:141-143, :193 (agent tool-result caps; MCP call limits)
