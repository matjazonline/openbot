---
title: Classify reruns against the original and the current binding
author: Mac02
date: 2026-12-23
branch: gmail
id: l-9c8e98f1
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/reads.rs
  - src/adapters/http/pages/workflow_runs/detail.rs
  - src/adapters/http/routes/workflows/ui/runs/controls.rs
---

## Decided

Classify rerun eligibility from both the original run's pinned program and the current binding, because a rebind can change the next effect without changing what the first run already applied. Reconciliation copy still describes the original effect. The run-pane read and the rerun POST share the decision, and the selection page and submit recheck it after the redirect.

## Tried and ruled out

The original-write flag alone correctly hid rerun for a historical write after rebinding to a plain workflow. The reverse transition exposed a Rerun button and redirected a previously read-only run into a draft selection, despite locked admission refusing the write. A second gap came from the independent Actions annotation form repeating generic cancellation and rerun instructions under an uncertain historical draft.

## Watch out

A Gmail read selection produced before a rebind must continue to carry its expected configuration revision. The GET corroborates the read version, and the submitted revision and admission's locked candidate checks still handle changes after the presentation read.

In the code: src/adapters/persistence/workflow/reads.rs run_rerun_mode. src/adapters/http/pages/workflow_runs/detail.rs reconciliation_recovery. src/adapters/http/routes/workflows/ui/runs/gmail.rs require_read_rerun.
