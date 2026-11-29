---
title: "Decision and escalation pages open for anyone who can read the desk, so managers get those links but no run, binding or delivery links"
author: Mac02
date: 2026-11-29
branch: ui-departments-2
cost: { minutes: 12, tokens: 57353 }
id: l-87a7de13
scope: repo
status: active
replaces: l-9755125f
src: agent
touches:
  - ".github/workflows/ci.yml"
  - assets/app.css
  - assets/app.css.in
  - docs/departments.md
  - docs/performance/department-workspace-query-plan.txt
  - docs/performance/run-list.md
  - migrations/20260817000000_init_schema.sql
  - package.json
  - plan/ui-department/01-read-models-and-authority.md
  - plan/ui-department/02-map-and-directory.md
---

## Decided
In the Departments workspace, a manager who is not a company admin gets the link on decision and escalation items in Needs attention, and on nothing else (user's decisions, 2026-11-29). Both pages admit anyone who can read the run's desk. A manager's attention scope only covers desks they can read, and it leaves out company-wide and direct-address items, so every linked page opens for them. Only reviewers or recipients (or admins) can act; everyone else sees it read-only.

## Tried and ruled out
- Assuming that a decision page opens for the desk's managers, or only for its reviewers. A test showed the lead of a child department reading a parent department's decision. They are a member of the child department, which gives them read access to the parent's members-only desk.
- Keeping escalation links off on the belief that an escalation page needs its recipient. Tracing showed the same desk-read check as decisions.

## Watch out
- Run, binding and delivery pages are company administration, so those links stay off for non-admins.
- Attention places an escalation on the same desk that the escalation page checks, `COALESCE(run.channel_id, refusal.channel_id)`. If either side changes, recheck it.
- If the desk-read rule or the inspectable-desk scope changes, recheck that every linked page still opens for its reader.

In the code:
- `AttentionUseCases::managed_team_work` in src/application/attention.rs.
- Decision page: `decisions::page` → `read_decision` → `lock_decision` → `authorize_run_association` → `association::authorize_channel`.
- Escalation page: `read_escalation` → `read_prelocked_on` → `scope_access_on` → `association::authorize_association`.
- Tests: `department_workspace_live_a_lead_opens_a_decision_on_a_managed_desk` and `department_workspace_attention_links_an_escalation_for_a_lead`.
