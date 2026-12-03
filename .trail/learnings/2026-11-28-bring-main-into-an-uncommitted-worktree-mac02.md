---
title: "Bring main into an uncommitted worktree with a three-way checkout, not a stash or a commit"
author: Mac02
date: 2026-11-28
branch: ui-departments-2
cost: { minutes: 48, tokens: 272986 }
id: l-eb692b26
scope: repo
status: active
src: agent
touches:
  - plan/flexible-tracking-crm/03-stages-and-enrollments.md
  - plan/flexible-tracking-crm/05-segments-and-activity-analytics.md
  - plan/flexible-tracking-crm/06-retention-erasure-and-final-verification.md
  - plan/flexible-tracking-crm/README.md
  - plan/attribution-cookie/01-tracking-host-and-consent-settings.md
  - plan/attribution-cookie/02-visitor-cookie-and-consent.md
  - plan/attribution-cookie/03-reports-retention-and-final-verification.md
  - plan/attribution-cookie/README.md
  - plan/flexible-tracking-crm/01-profiles-identifiers-and-tags.md
  - plan/flexible-tracking-crm/02-activity-types-and-activities.md
---

## Decided
When a phase worktree carries only uncommitted work and main moves, run `git checkout -m --detach main`. It three-way merges the working tree, leaves conflict markers, and needs no stash (the stash stack is shared across worktrees) and no commit (often not authorized). After resolving: `git reset -q`, `git branch -f <branch> main`, `git symbolic-ref HEAD refs/heads/<branch>`. Take a patch and tarball backup first.

## Tried and ruled out
Applying our base→local diff onto main's file with `patch` rejected more hunks than git's merge. `git merge-file --diff-algorithm` doesn't exist on macOS's git 2.39.

## Watch out
When both sides appended tests at the same spot, git splits them into misaligned hunks. Resolve each region as main's whole text, then ours, and check the closing brace between them. An archived unit's desks stay inspectable to the managers of its ancestors (`managed_units` includes archived units), so a view that hides archived units must narrow its own desk set too.

In the code: src/application/department_workspace/mod.rs `WorkspaceScope.inspectable`.
