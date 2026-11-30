---
title: "An agent has no single desk: one agent can work at many desks, and a desk can use several agents"
author: Mac02
date: 2026-11-29
branch: ui-departments-2
cost: { minutes: 1, tokens: 15721 }
id: l-78693dcc
scope: repo
status: active
src: agent
---

## Decided
User correction, 29 Nov 2026, while designing the building view: do not derive an agent's state or position from "its desk". Agents and desks are many-to-many, so agent state comes from runs. How the building view draws this (one seat per desk-and-agent pair, or one body that moves) is not decided yet.

## Tried and ruled out
- "Agent state is derived from its desk": wrong. A desk runs a workflow, the workflow can use several agents (and can pick one at run time), and the same agent can be used by many desks' workflows, hold its own inbox, lead a department and belong to several departments.

## Watch out
- An agent can be active in several runs at once, so a single figure cannot always be "at" one desk.
- Run-change events name the desk, not the agent. Whether a cheap read exists for "the agent on a run's current step" was not checked.

In the code: `workflow_bindings` attaches a workflow to a desk, an inbox or the whole company; `workflow_versions.agent_ids` lists the agents a version uses; `workflow_agent_sessions` and `agent_history_conversations` record which agent worked in a run.
