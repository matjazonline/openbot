---
title: "A blueprint's carried procedure is compared with its publication before its compile counts, and may run agents the same document creates"
author: Mac02
date: 2026-11-29
branch: plan08_ph1
cost: { minutes: 140, tokens: 1027472 }
id: l-ee88cec9
scope: repo
status: active
src: agent
touches:
  - src/application/blueprint/plan/procedures.rs
  - src/application/blueprint/plan/schedules.rs
  - src/adapters/persistence/blueprint_carried_tests.rs
  - src/application/blueprint/plan/bindings.rs
  - src/adapters/persistence/workflow/agent_publication.rs
  - src/adapters/persistence/workflow/schedules.rs
  - src/application/workflow/lifecycle/definitions.rs
  - src/adapters/persistence/workflow/definitions.rs
---

## Decided
- A carried procedure equal to its live publication (title, description, source) plans nothing, whatever the plan read's compile says. The read compiles without HTTP/MCP selections and with the deployment's refused step kinds (memory), so comparing first is what lets a unit's export always re-plan to nothing in its own company.
- A carried source may name an agent the same document creates: the plan read passes the document's agent slugs as "assumed", and the agent capture gives an agent the company has no row for a preview identity. Apply creates the agent (CreateAgent runs before Procedure), publishes its first revision as a responder's agent is published, then compiles with nothing assumed, so the version captures the real id.
- Export degrades rather than refuses when procedures do not fit (more than MAX_PROCEDURES, or past the byte bound): the document is written without them, each listed as `procedure_left_out`.

## Tried and ruled out
- Refusing an export whose procedures do not fit: a unit with many or large procedures could not be exported at all, though it exported before procedures travelled.
- Splitting the apply dispatch (`apply_step`) to meet the function-length rule: it is one exhaustive match of single-call arms; a split needs an `unreachable!()` arm and loses compile-time exhaustiveness. Reviewer accepted keeping it.

## Watch out
- Still refused for a new or changed source: HTTP/MCP operation selections, memory steps, and child procedures pinned by a version id from another company (plan 10 COORDINATION notice 10B-C005).
- The preview identity must be non-nil: publication preflight refuses a nil agent id.

In the code: src/application/blueprint/plan/procedures.rs (disposition, live_disposition); src/adapters/persistence/workflow/agent_publication.rs (capture_agents_on `assumed`, ASSUMED_AGENT); src/adapters/persistence/workflow/provisioning_blueprint.rs (publish_created_agents_on); src/application/blueprint/export.rs (document, write_procedures).
