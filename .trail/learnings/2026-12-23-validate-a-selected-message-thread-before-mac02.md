---
title: Validate a selected message thread before settling its receipt
author: Mac02
date: 2026-12-23
branch: gmail
id: l-b670458a
scope: repo
status: active
src: agent
touches:
  - src/adapters/integrations/workflow_dispatch.rs
  - src/adapters/persistence/workflow/completion.rs
---

## Decided

Freeze the optional selected thread as local Gmail action evidence because the wire get-message operation accepts a message ID and message format, while the workflow's selected thread is a separate constraint. Compare the returned thread before settling the read receipt and again before committing workflow progression.

## Tried and ruled out

Checking only in the agent or draft proof left standalone reads open. The actual worker accepted message B from thread U despite pinned thread T, saved a receipt and committed U from the successor projection.

## Watch out

Omitting thread selection still permits a valid response for the requested message. An invalid result after provider entry retains the established reconciliation state, because the remote marker has no settled receipt; it cannot become a successful read or successor.

In the code: src/adapters/persistence/workflow/gmail_runtime.rs prove_on. src/adapters/integrations/workflow_dispatch.rs NativeCall. src/application/workflow/gmail.rs message and check_result. src/adapters/persistence/workflow/completion.rs prepare_result.
