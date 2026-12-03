# Plan coordination: ui-department

- Authority: /Users/mac02/orca/workspaces/openbot/ui-departments-2/plan/ui-department/COORDINATION.md
- Writer: the root of the session that owns phase ws2, in /Users/mac02/orca/workspaces/openbot/ui-departments-2
- Revision: 3 (2026-11-28: Plan08 landed and was integrated; phase base `84746971`)

## Plan-wide instructions

One sequential phase, `ws2`, rebuilt from origin/main `a1cdb2d5`. It replaces the earlier phase
`workspace` (worktree `/Users/mac02/orca/workspaces/openbot/ui-departments`, base `2df562d6`),
which is superseded, kept unmerged as reference, and must not be edited from this phase.
Preserve the copied mockups. No commits, pushes, deployment, production database reset or
external messages unless the user authorizes them in the session.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| ws2 | root session resumed 2026-11-21 (Claude Opus 5.5) | /Users/mac02/orca/workspaces/openbot/ui-departments-2 | phases/ws2/docs/TASK.md and HANDOFF.md |
| workspace (superseded) | none | /Users/mac02/orca/workspaces/openbot/ui-departments | phases/workspace/docs/HANDOFF.md there |

## Cross-phase notices

None. Plan08 (goals: temporary units) landed on main (`5e363a06`, Plan08 p04) and was
integrated into ws2 on 2026-11-28 together with the rest of origin/main at `84746971`, which is
the phase's new base (TASK.md `UI-DEP-WS2-M1`). Before each later batch, fetch origin and
integrate whatever main has gained.
