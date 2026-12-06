---
title: "Gating which workflow versions may run means changing three separate version checks, and only binding activation starts runs"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 6, tokens: 148796 }
id: l-0091eee0
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/definitions.rs
  - src/adapters/persistence/workflow/child_publication.rs
  - src/adapters/persistence/workflow/workflow_tools.rs
  - src/application/workflow/manual.rs
  - src/application/blueprint/plan/bindings.rs
  - src/adapters/http/routes/workflows/definitions.rs
  - src/adapters/persistence/workflow/http_publication.rs
  - src/application/blueprint/plan/agent_rules.rs
---

## Decided
- Nothing decided yet. This came out of reviewing plan/builder-workflow (2026-12-05). The user has still to choose between one approval gate (blueprint approval plus bindings forced paused) and two (a new review status on versions).

## Watch out
- Manual runs, schedules and inbound messages all start from an active binding. Refusing activation (and refusing a re-point of an active binding) already stops them, so a check at run creation adds nothing.
- The "may this version be used" rule is written three times, and a new gate has to change all three or merge them into one: the binding lifecycle check, child-workflow pinning, and workflow-tool pins. An agent granted a workflow tool runs the pinned version, which is easy to miss.
- Bindings point at a specific version. A blueprint that updates a carried procedure moves every binding the document lists onto the new version, active bindings included.
- The workflow editor sends HTTP/MCP operation selections with each publish and stores none of them. The frozen tool snapshot keeps only the slot name, not the connection, so export can't rebuild the selections unless they are saved in the shared publish path.
- For an agent's blueprint, `agent_rules::check` does not refuse `mcp` tool grants. Gating procedures without gating those grants leaves a wider route open.

In the code:
- src/adapters/persistence/workflow/definitions.rs `selectable_version_on`
- src/adapters/persistence/workflow/child_publication.rs (selectable query, ~L76)
- src/adapters/persistence/workflow/workflow_tools.rs `selectable_bundle`, `selectable_bundle_with_locks`
- src/application/workflow/manual.rs (manual start = active binding)
- src/application/blueprint/plan/bindings.rs `form_changes` (version re-point)
- src/adapters/http/routes/workflows/definitions.rs `selections`; src/adapters/persistence/workflow/http_publication.rs `capture_on` (overwrites contract.connection with slot)
- src/application/blueprint/plan/agent_rules.rs `check`
