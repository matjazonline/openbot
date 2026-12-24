---
title: Screen the authored response contract before keeping a model checkpoint
author: Mac02
date: 2026-12-23
branch: gmail
id: l-9716fd39
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/agent.rs
  - src/adapters/persistence/workflow/checkpoints.rs
  - src/adapters/harness/rig/workflow.rs
---

## Decided

For screened Gmail model runs, screen the complete final-answer preamble using the same builder the model turn uses, because authored schema descriptions are part of the final instructions. Repeat the check at restore and have the checkpoint owner verify the identity contract as well as the prepared data before inserting the checkpoint.

## Tried and ruled out

Screening the base instructions and then screening the eventual provider request left a gap. The provider adapter appends schema descriptions to the preamble. A schema could therefore be rejected before the first model call while its blocked text already existed in the durable checkpoint.

## Watch out

A schema that passes structural validation may still contain prose. Check both the serialized preparation and the response contract that the checkpoint will carry. Keep the tests checking for zero stored blocked data, as well as zero outbound model calls.

In the code: the shared final-answer preamble screen in src/application/workflow/agent.rs, the durable gate in src/adapters/persistence/workflow/checkpoints.rs, and the restore check in src/adapters/harness/rig/workflow.rs.
