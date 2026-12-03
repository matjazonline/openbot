# Plan coordination: 11-access-rules

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- Authority: /Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md
- Writer: Claude Code root session in `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`),
  workflow implement-opus-reviewed-2_4, started 2026-12-02.
- Revision: 6

## Plan-wide instructions

r1 (2026-12-02): Plan 10 is committed as `a5c98fb3`, the starting commit of this plan. The user's standing
authorization ("when this plan is complete, commit and start with next plan") continues: nothing in this plan is
committed until its final phase is accepted and the user confirms. Phases run sequentially in this worktree, p01
through p05, each starting from the accepted artifact of the one before. Proposal 1 was confirmed on 2026-11-22;
proposals 2–8 were ruled on 2026-12-02 (README "Rulings on proposals 2–8"): all confirmed, 7 for desks only.
Anchors in the plan documents date from `42bc327e` (2026-11-22); plans 08 (part 02 onward), 09 and 10 have landed
since, so every anchor is re-traced before use.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/11-access-rules/phases/p01/docs/TASK.md`, `HANDOFF.md` |
| p02 | root (this session) | same worktree, after p01 accepted at `0edf5d38…` | `plan/11-access-rules/phases/p02/docs/TASK.md`, `HANDOFF.md` |
| p03 | root (this session) | same worktree, after p02 accepted at `ef7d0ba0…` | `plan/11-access-rules/phases/p03/docs/TASK.md`, `HANDOFF.md` |

## Notices

### 11A-C001 / r1
- State: active
- Origin: plan start (README "Effect on plans that are not implemented yet").
- Targets: p03 (requests between units), p05 (integration).
- Contract: plan 10 (blueprints) landed before this plan, so its README's note applies here: "a unit's request
  rules are part of its setup. Adding them to the document is that plan's work if it lands after this one."
  p03 decides whether request rules enter the blueprint document (field reference, export, plan, apply, the
  `blueprint_docs_fields_` test) or are recorded as a follow-up with the user's word; p05 verifies the outcome.
- Responses: p03 -> included in p03 (2026-12-03; TASK of p03 records the disposition); p05 -> pending.

## Log

r1 (2026-12-02): file established; p01 registered; notice 11A-C001 r1 (request rules and the blueprint document)
targets p03 and p05.
r2 (2026-12-02): p01 accepted in phase at `0edf5d38…` (B1 `11A-P01-B1-R2`); p02 registered.
r3 (2026-12-03): p02 accepted in phase at `ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8` (B
`11A-P02-B1-R3` PASS; gate D2 r3 adds a per-agent private-memory setting, user ruling in README). p02 changed the
init migration (`memory_agent_privacy`): test databases created before it fail with `VersionMismatch`; use a fresh
one. Open with the user: the Builder's reach (recommended option recorded). p03 registered.
r4 (2026-12-03): p03 responds to 11A-C001: request rules enter the blueprint document in p03.
r5 (2026-12-03): the user chose the recommended option for the Builder's reach (README ruling updated); nothing
from p02 is open with the user.
r6 (2026-12-03): p03 accepted in phase at `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e` (B
`11A-P03-B1-R3` PASS; gate `11A-P03-D1` r5, which adds the user's ruling on calls to public desks, README). 11A-C001
satisfied for p03 (request rules in the blueprint document); p05 verifies. The user asked to push p01–p03 to main
after p03 and stop: p04 and p05 are not started.
