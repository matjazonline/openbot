---
title: Reuse a published root analyst when a department lead changes the pass
author: Mac02
date: 2026-12-20
branch: review-code
id: l-ea81f2f4
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/learning/pass.rs
  - src/adapters/persistence/agent_publication/mod.rs
  - src/adapters/persistence/workflow/learning_pass_tests.rs
---

## Decided

Learning can reuse an analyst with publication history without requesting agent management authority. A first publication still runs through the normal agent publication transaction and authorizes management before it writes. This lets a local lead manage an enabled pass while root managers control edits to the shared analyst.

## Tried and ruled out

Provisioning the root analyst before transferring pass authority to a local lead was necessary but insufficient. The first-publication helper checks management even when it ultimately writes nothing. Calling it from every pass configuration made the local lead's update fail with Workflow resource not found.

## Watch out

Check publication history for this no-op, not whether an active revision exists. Deactivation must not cause another initial publication. Keep the manage-agent check on actual publication and the existing model reachability and pass authority checks on selection.

In the code:
- src/adapters/persistence/learning/pass.rs checks publication history during managed pass preparation.
- src/adapters/persistence/agent_publication/mod.rs owns first-publication authorization and the history read.
- src/adapters/persistence/workflow/learning_pass_tests.rs exercises the lead's transition from a root-provisioned Review pass to Auto.
