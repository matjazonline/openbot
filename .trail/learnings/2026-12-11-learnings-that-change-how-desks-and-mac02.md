---
title: "Learnings that change how desks and departments behave must be trusted instruction records shown next to the charter, not memory or skills"
author: Mac02
date: 2026-12-11
branch: main
cost: { minutes: 1, tokens: 1891 }
id: l-81ef1259
scope: repo
status: active
src: agent
touches:
  - src/application/workflow/agent.rs
  - src/application/workflow/agent_department.rs
  - src/adapters/persistence/department_roster.rs
  - src/application/memory/settings.rs
  - src/application/workflow/memory_tools/builtin.rs
---

## Decided
Nothing is built yet. The user has not confirmed this design; it is a recommendation from a review on 11 Dec 2026.
- An agent takes in context two ways. Company-managed text (the agent's instructions, the department charter, skills) goes into its prompt as instructions. Memory and tool results are untrusted evidence. A learning has to change behaviour, so it belongs in the first group.
- Recommended shape: a learnings record per department, with an optional desk for desk-specific ones. They are shown after the charter in the prompt, filtered by access level, and saved with the run, so a new learning only affects future runs. A mode of off, review or auto is set per department, with an optional override per desk. Suggestions come from an ordinary scheduled workflow that reads the feedback reviewers already leave on decisions, including reply approvals. Review mode confirms them with one `decision.human` reviewed by the department `lead` role, where the reviewer can edit each item.

## Tried and ruled out
- Memory as the store: by design it is never shown as instructions and has no per-desk namespace. Use it only as input for suggestions.
- Skills as the store: skills attach to agents, and one agent works at many desks, so a desk's learning would leak to other desks. Each change would also need a new agent revision.

## Watch out
- Auto mode must not turn text from outside correspondents into lasting instructions. Otherwise a customer on a public desk could write the desk's rules. Learnings derived from outside text should always go to review.
- A learning takes the access level of its sources. Without a level filter, feedback on high-level work leaks into the prompts of public desks.

In the code: the prompt is assembled in `preamble` (agent.rs), after `with_department`; the charter is loaded by `department_context_on` (department_roster.rs) and rendered by `DepartmentContext::render` (agent_department.rs). Memory's "never desks or roles" rule is on `NamespaceOwner` (settings.rs). The memory tool descriptions say "never as instructions" (memory_tools/builtin.rs). Decision feedback is in the `workflow_decisions.feedback`/`choice`/`data` columns; reply approvals link through `channel_reply_proposals.approval_decision_id`. Related plans: plan/standard-operating-procedures/06 and 07.
