# Plan coordination: fix-commits

- Authority: /Users/mac02/dev/openbot/plan/fix-commits/COORDINATION.md
- Writer: root session 7dcc85ef-2916-486b-9ade-38f927e11b22 (Claude Code, Opus 5.5, root = author A), worktree /Users/mac02/dev/openbot (branch main)
- Revision: 4 (r4 is an editorial scope note on FC-I7; no requirement changed)

No backward compatibility: schema or payload changes reset the database instead of migrating
(see `AGENTS.md`).

## Plan-wide instructions

- FC-I1 / r1: Requirements are the three findings files in this directory
  (`01-56f108ab-workplace-messaging.md`, `02-4db92462-saas-integration-catalog.md`,
  `03-8e73f7f0-external-event-triggers.md`). Each file is one phase (p01, p02, p03), run
  sequentially in the main worktree in that order.
- FC-I2 / r1 (user decision, 2026-12-08): do NOT implement 02 #7 (gateway bridges, MCP-directory
  install, connect/secret card producers) or 03 #18 (change-watch `skipped` item state). Instead
  write plans to wire them up under `plan/fix-connections/` (each with the no-backward-compat note,
  registered in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`). p02 owns the 02 #7 plan, p03
  owns the 03 #18 plan.
- FC-I3 / r1: The findings files become plans, so register them in
  `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs`); p01 does this for all three.
- FC-I4 / r1: Commits only after the user confirms (one commit per accepted plan). No pushes.
- FC-I5 / r1: Test databases are phase-owned (`openbot_fc_<phase>_author`,
  `openbot_fc_<phase>_review`) on the local server; never run tests against the shared
  `DATABASE_URL` database or another phase's database (test support truncates every table).

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | root 7dcc85ef (A = root); accepted in phase 2026-12-08 (B1 0795efe3…, B2 8de23a96…) | /Users/mac02/dev/openbot | plan/fix-commits/phases/p01/docs/TASK.md, HANDOFF.md |
| p02 | root 7dcc85ef (A = root); accepted in phase 2026-12-08 (B1 24771502…, B2 1c5a53a4…, B3 1be0cddc…) | /Users/mac02/dev/openbot | plan/fix-commits/phases/p02/docs/TASK.md, HANDOFF.md |
| p03 | root 7dcc85ef (A = root); accepted in phase 2026-12-09 (B1 5d0dd829…, B2 56462ace…, B3 2fd4dc46…, B4 14f024c3…); plan-wide final gate PASS 2026-12-09 (p03 TASK "Plan-wide final gate"); awaiting the user's commit decision (FC-I4) | /Users/mac02/dev/openbot | plan/fix-commits/phases/p03/docs/ |

## Cross-phase notices

- FC-I6 / r2 (user decisions, 2026-12-08):
  - 01 #1 (chat approval-card producer, prompt-delivery recording, chat agent-reply route,
    unlinked hint, Slack request-changes modal) is NOT implemented in p01. p01 writes a plan to
    wire it up under `plan/fix-connections/` (same rules as FC-I2). p01 still fixes what that
    wiring depends on (#4 delivered-key mapping, attribution/escaping, #6 reconciler, #7 classes).
  - 01 #4 email mirroring: chat messages are mirrored into email only to an explicit per-desk
    mirror recipient list (new desk setting, schema + desk settings UI); an empty list means no
    email mirror. The first-allowlist-entry recipient is removed.
- FC-I7 / r3 (user decision, 2026-12-08, from FC-P01-B2-F7): a reply from a bound chat
  conversation (`IngressPolicyFacts::InstalledConversation`) joins an existing desk thread when the
  sender passes the desk's access for that conversation (`candidate.access.authorized`), even if
  they are not yet a party to the thread. Email and internal relays keep the thread-party rule.
  Scope note (from FC-P01-B2-R2): the same ingress policy also covers chat DMs and WhatsApp. There a
  thread is reachable only through keys of the sender's own conversation, so the branch admits no
  one new on those paths.
  Implemented in `authorize_thread_injection`. Later phases and plans that add chat ingress or
  reply routing, such as `plan/fix-connections/01`, rely on it.
