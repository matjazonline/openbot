---
title: History-free workflow generation must stay history-free at checkpoint entry
author: Mac02
date: 2026-12-23
branch: gmail
id: l-2bec3f40
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/agent_history/preparation.rs
  - src/adapters/persistence/workflow/agent_history/checkpoint.rs
  - src/adapters/persistence/workflow/agent_history/mod.rs
---

## Decided

Derive Gmail reply preparation's history-free eligibility from the saved, validated workflow. Use that same distinction when preparing the agent, attaching the checkpoint, and rechecking the checkpoint's authority. The model still receives one durable checkpoint with the normal fence and usage accounting.

## Tried and ruled out

Preparing an empty history was insufficient. Checkpoint attachment treated every agent.run as conversation-backed, so a valid tool-free Gmail run failed before the model could return or park a draft approval.

## Watch out

An empty tool list does not imply a history-free run. Generic agent.run retains its conversation checks. Prove the change with the authenticated synthetic Gmail worker journey, which reads the selected message, reaches the model and parks the exact draft proposal.

In the code: the history-free preparation and checkpoint paths in src/adapters/persistence/workflow/agent_history/preparation.rs, src/adapters/persistence/workflow/agent_history/checkpoint.rs, and src/adapters/persistence/workflow/agent_history/mod.rs. Run cargo test --locked --offline --lib gmail_mcp_reply_middle_message_through_worker with a disposable TEST_DATABASE_URL.
