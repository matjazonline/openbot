---
title: "Portable HTTP and MCP blueprints land first, then agent-authored procedures with one review at blueprint approval"
author: Mac02
date: 2026-12-05
branch: plan08_ph1
cost: { minutes: 9, tokens: 107784 }
id: l-af0e0ab4
scope: repo
status: active
replaces: l-fc83870e
src: agent
touches:
  - plan/blueprint-integration-portability/README.md
  - plan/blueprint-integration-portability/01-http-connection-slugs-and-grants.md
  - plan/blueprint-integration-portability/02-blueprint-slot-bindings-and-operations.md
  - plan/blueprint-integration-portability/03-integration-and-verification.md
  - plan/builder-workflow/README.md
  - plan/builder-workflow/01-company-toggle.md
  - plan/builder-workflow/02-agent-procedure-guardrails-and-paused-bindings.md
  - plan/builder-workflow/03-decision-page-review-and-verification.md
  - src/main.rs
  - plan/01-eval-sandbox-companies/README.md
---

## Decided
- User, 2026-12-05: two plans. blueprint-integration-portability (HTTP slugs, agent HTTP grants, procedure operations and binding resources by slug) lands before builder-workflow and before sandbox clone group 03. Once it lands, those three are promotable in a sandbox clone, not clone-only.
- Saved operation selections have one owner, the shared publish path (`definitions::publish_on`), so editor-published procedures export like blueprint-published ones. Their foreign key is `ON DELETE SET NULL (connection_id)`.
- builder-workflow uses one gate. The blueprint decision page shows each procedure in full, and Approve is disabled otherwise. An agent's apply never turns on a binding for code it publishes. `local_agent.run` is refused through the compiler's refused step kinds.

## Tried and ruled out
- A second review after the apply (a pending-review status on versions): it went to the same managers and needed run checks in several places.

## Watch out
- MCP connections are soft-deleted and their slugs can be reused. Treat a soft-deleted capture connection as missing at export.

In the code: plan/blueprint-integration-portability/, plan/builder-workflow/, plan/01-eval-sandbox-companies/ (README, 03, 04); src/main.rs NO_BACKWARD_COMPATIBILITY_NOTES.
