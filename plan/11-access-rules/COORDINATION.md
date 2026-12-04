# Plan coordination: 11-access-rules

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- Authority: /Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md
- Writer: Antigravity root session `6a21cbca-1662-469c-b4a4-8c64e563e096` (Gemini 4 Neon (High)) in
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`), workflow `implement-neon-reviewed-2-4`
  (ownership handed off from Claude Code root session after p03 push, 2026-12-03).
- Revision: 10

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
| p04 | root (`6a21cbca-1662-469c-b4a4-8c64e563e096`) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, starting from merged `2e68653f`, accepted at `76660f8e…` | `plan/11-access-rules/phases/p04/docs/TASK.md`, `HANDOFF.md` |
| p05 | root (`6a21cbca-1662-469c-b4a4-8c64e563e096`) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, starting from p04 accepted at `76660f8e…`, accepted at `93ee988c…` | `plan/11-access-rules/phases/p05/docs/TASK.md`, `HANDOFF.md` |

## Notices

### 11A-C001 / r1
- State: satisfied
- Origin: plan start (README "Effect on plans that are not implemented yet").
- Targets: p03 (requests between units), p05 (integration).
- Contract: plan 10 (blueprints) landed before this plan, so its README's note applies here: "a unit's request
  rules are part of its setup. Adding them to the document is that plan's work if it lands after this one."
  p03 decides whether request rules enter the blueprint document (field reference, export, plan, apply, the
  `blueprint_docs_fields_` test) or are recorded as a follow-up with the user's word; p05 verifies the outcome.
- Responses: p03 -> included in p03 (2026-12-03; TASK of p03 records the disposition); p05 -> satisfied (2026-12-04; verified in 11A-P05-B1-R1 PASS).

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
r7 (2026-12-03): Writer ownership handed off to Antigravity root session `6a21cbca-1662-469c-b4a4-8c64e563e096`
(`implement-neon-reviewed-2-4`). p04 (authority corrections, proposals 3–8 as ruled 2026-12-02) registered, starting
from merged commit `2e68653f`. No active notice targets p04 (`11A-C001` r1 targets p03 and p05).
r8 (2026-12-04): p04 accepted in phase at `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1` (B
`11A-P04-B1-R3` PASS; gate `11A-P04-D1` r2; 3 findings `F1`–`F3` all resolved and verified). p05 (integration,
documentation, carried items from p03, and final full-suite gate) registered; notice `11A-C001` r1 targets p05.
r9 (2026-12-04): p05 submitted for review (`11A-P05-B1-R1` at `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19`);
notice `11A-C001` verified (`docs/blueprints.md` `requests` field, `blueprint_docs_fields_`, `blueprint_plan_roundtrip_carries_request_rules`).
r10 (2026-12-04): p05 accepted in phase at `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` (B
`11A-P05-B1-R1` PASS; 0 open findings). Notice `11A-C001` r1 is satisfied. All five phases of Plan 11 (`p01`–`p05`) are
accepted; `p04` + `p05` remain uncommitted awaiting explicit user confirmation (and Plan 12 is not started).
