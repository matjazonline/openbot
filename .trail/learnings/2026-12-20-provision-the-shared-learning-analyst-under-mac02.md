---
title: Provision the shared learning analyst under root management
author: Mac02
date: 2026-12-20
branch: review-code
id: l-f9c35279
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/learning/pass.rs
  - src/adapters/persistence/company_agent.rs
  - src/adapters/persistence/workflow/learning_pass_tests.rs
---

## Decided

Use unplaced agent creation for the company default analyst because management follows the agent's home and every department shares this copy. The existing path resolves the root model, places the agent at root, and requires root management. An explicitly selected reachable analyst retains its existing ownership.

## Tried and ruled out

Homing the default in the first department lets its leads edit the analyst used by sibling departments. Expecting both concurrent first enables to return immediately also failed with the database lock timeout while the initial provisioning transaction committed.

## Watch out

Authority and clearance fixtures should provision the shared analyst before changing the pass to run as a department lead. In a first-enable race, retry a bounded lock refusal after the winner commits and verify that both settings refer to the same root agent.

In the code:
- src/adapters/persistence/learning/pass.rs resolves and validates the default analyst.
- src/adapters/persistence/company_agent.rs owns unplaced agent creation and model resolution.
- src/adapters/persistence/workflow/learning_pass_tests.rs drives the competing enables and independent child model case.
