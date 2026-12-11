---
title: "Feedback learning is planned as trusted learning records per layer, captured at feedback time and analysed in per-department passes"
author: Mac02
date: 2026-12-11
branch: main
cost: { minutes: 17, tokens: 222614 }
id: l-81fe08f3
scope: repo
status: active
replaces: l-81ef1259
src: agent
touches:
  - plan/feedback-learning/README.md
  - src/application/workflow/agent.rs
  - src/adapters/persistence/workflow/agent_history/preparation.rs
  - src/application/memory/settings.rs
---

## Decided
User, 11 Dec 2026 (plan/feedback-learning):
- Learnings are their own records, rendered as instructions next to the charter. The layers are company (root), each department down the chain, desk, and workflow step.
- Classifier and `decision.agent` steps get only their own step's rules and corrected examples.
- Feedback is captured as a signal in the same transaction as the feedback. A scheduled pass per department analyses the signals; it ends without a model call when nothing is new.
- Modes are off, review or auto. Auto only when no source run answered an outsider. Public desks always review.
- Agents may suggest learnings (`propose_learning`) but never apply them.
- Skills get revisions and can be attached to departments, desks and steps. Learnings at a cap must be folded into a skill revision, which is always reviewed.
- This replaces SOP plan 02's guidance-in-workflow-version, 06's debriefs and backlog, and 07 for guidance changes.

## Tried and ruled out
- Memory as the store: the model is told never to obey it, recall is by relevance and can be skipped, and memory is never kept per desk.
- Agent skills as the store: an agent works at many desks.
- An analysis step at the end of every run: a model call on every run, it can't tell a one-off from a pattern, and it sits inside the business run.

## Watch out
- Rendering practices changes the prepared agent format. Bump PREPARED_AGENT_VERSION together with the SQL reader agent_history_preparation_valid and the checkpoint readers.
- `learning.apply` must read the approving decision from the database by step name, never trust its input values.

In the code: preamble and with_department in src/application/workflow/agent.rs; candidate_on in agent_history/preparation.rs; answers_external_on in channel_call_target.rs (to be shared); NamespaceOwner in src/application/memory/settings.rs.
