---
title: "Agent-authored procedures get one review, at blueprint approval, and their new bindings start paused"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 7, tokens: 80662 }
id: l-fc83870e
scope: repo
status: active
replaces: l-0091eee0
src: agent
touches:
  - plan/builder-workflow/README.md
  - plan/builder-workflow/01-http-slugs-and-company-toggle.md
  - plan/builder-workflow/02-blueprint-slot-bindings-and-operations.md
  - plan/builder-workflow/03-agent-procedure-guardrails-and-review-lifecycle.md
  - plan/builder-workflow/04-review-ui-and-verification.md
  - src/adapters/persistence/workflow/definitions.rs
  - src/adapters/persistence/mcp.rs
  - src/application/blueprint/plan/bindings.rs
---

## Decided
- User, 2026-12-05 (plan/builder-workflow): one gate. The blueprint decision page shows every carried procedure in full (audit, YAML, diff). Approve is disabled if a procedure can't be shown in full. Approval publishes an ordinary version, with no review status on versions. An agent's apply never turns on a binding for code it publishes in that apply. A live binding that the document moves to the new version stays live, and the page calls it out.
- Saved publish-time selections reference their connection with `ON DELETE SET NULL (connection_id)`, never RESTRICT, so a published version never blocks deleting a connection.

## Tried and ruled out
- A separate review after the apply (a pending-review status on versions plus its own screen): it went to the same managers who approve the blueprint and needed new run checks in several places.

## Watch out
- MCP connections are soft-deleted and their slug can be reused, so the foreign key never fires for them. Export must treat a selection whose connection is soft-deleted as missing.
- Version gating, if ever needed, lives in three separate checks: binding lifecycle, child pinning, and workflow-tool pins. Runs start only from active bindings.

In the code: src/adapters/persistence/workflow/definitions.rs `selectable_version_on`; child_publication.rs; workflow_tools.rs `selectable_bundle`; src/adapters/persistence/mcp.rs `delete_mcp_connection`; src/application/blueprint/plan/bindings.rs `form_changes`.
