---
title: "A decision page opens for anyone who can read its desk, so managers get decision links but no other attention links"
author: Mac02
date: 2026-11-29
branch: ui-departments-2
cost: { minutes: 245, tokens: 1681481 }
id: l-9755125f
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/pages/department_workspace/mod.rs
  - src/adapters/http/pages/department_workspace/map.rs
  - src/adapters/http/pages/department_workspace/directory.rs
  - src/adapters/http/pages/department_workspace/inspector.rs
  - src/adapters/http/routes/department_workspace.rs
  - src/adapters/http/routes/department_workspace_tests.rs
  - src/adapters/http/pages/department_workspace/tests.rs
  - scripts/tests/departments-browser.mjs
  - src/application/attention.rs
  - src/application/department_workspace/detail.rs
---

## Decided
In the Departments workspace, a manager who is not a company admin gets a Review link on decision items in Needs attention, and on nothing else (user's decision, 2026-11-29). The link is safe because a manager's attention scope only covers desks they can read, and a desk-bound decision page admits anyone who can read the desk. Only listed reviewers can submit; everyone else sees it read-only.

## Tried and ruled out
Assuming that a decision page opens for the desk's managers, or only for its reviewers. A test showed the lead of a child department reading a parent department's decision. They are a member of the child department, which gives them read access to the parent's members-only desk.

## Watch out
- Run, binding and delivery pages are company administration, so those links stay off for non-admins.
- Escalation pages need their recipient. That path was not traced, so escalation links stay off too.
- If the desk-read rule or the inspectable-desk scope changes, recheck that every linked decision still opens for its reader.

In the code: `AttentionUseCases::managed_team_work` (src/application/attention.rs); the page's check runs `decisions::page` → `read_decision` → `lock_decision` → `authorize_run_association` → `association::authorize_channel` (src/adapters/persistence/workflow/association.rs). Test: `department_workspace_live_a_lead_opens_a_decision_on_a_managed_desk`.
