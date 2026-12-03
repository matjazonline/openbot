# 11A-P01 — Unit head

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p01 of plan 11 (`plan/11-access-rules/01-unit-head.md`), workflow implement-opus-reviewed-2_4, records
  `plan/11-access-rules/phases/p01/docs/`.
- **Roles.** Root = A: Opus 5.5 (`claude-opus-5-5`), effort xhigh as confirmed for this session. B = Fable 5.2 agent
  `a3953935b8f2e5cc0` (reports low effort; medium requested, not controllable), continued via SendMessage.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, starting commit `a5c98fb3`
  (plan 10 committed); clean at start.
- **Prerequisites.** Part 02 of 08-goals (committed). Proposals 2–8 ruled 2026-12-02 (README).
- **Coordination.** `plan/11-access-rules/COORDINATION.md` r1 (checked 2026-12-02): no notice targets p01.
- **Environment.** DATABASE_URL `openbot_p09p01_mac02`; tests on a disposable `TEST_DATABASE_URL`
  (`openbot_p11p01_mac02_test`, created for this phase); toolchain 1.95.0; target `scratchpad/target-b3`. Don't run
  `scripts/reset-db.sh`.

## Batch

One batch, 01A–01C (small and cohesive; one review). No architecture gate: decision 5 is the user's, the plan
prescribes the function and its callers, and the re-derivation sites already run in the role write's transaction
(traced below); the competing test covers the one concurrency question.

## Trace (re-anchored at `a5c98fb3`)

- The rule `lead OR (sponsor AND decider)` is written in `unit_management_role`, `any_unit_management_role` and
  `resource_default_unit` (init schema ~15978, ~16013, ~16260). No other SQL or Rust copy decides management; plan
  10's blueprint code and the other consumers call these functions.
- Lead-only sites: `ELIGIBLE` (`department_desks.rs:122`, parent and child arms bound to `'lead'`),
  `knowledge/permissions.rs:139`, `workflow/run_scopes.rs:149`.
- Stay with the lead (unchanged): `follow_lead_on`, `escalation_hops.rs`, `department_roster.rs` lead display,
  `goal_rollup.rs` display.
- Role writers and their grant sync: `write_placement_on` with a role syncs `role_reach_on` (the unit, its parent and
  children); `clear_department_role_on` (including a sponsor successor via `clear_sponsor_on` → `assign_sponsor_on`)
  syncs the reach in the same transaction; goal sponsor edits go through `update_department_on`, which syncs its
  reach; demotion deletes the principal's derived grants in its trigger. So a decider move already re-derives the
  unit, its parent's and its children's desks in one transaction; 01B.2 needs no new call (to be proved by
  `unit_head_desk_`).
- Holder kinds: person or agent (`guard_department_principal_kind`); an agent may be a deciding sponsor.

## Implementation (01A–01C)

- **01A.** `public.heads_unit(holder public.department_roles)` added to the init schema before
  `unit_management_role`: lead (any kind) or sponsor+decider whose principal is a person; it reads the kind itself.
  `unit_management_role`, `any_unit_management_role` and `resource_default_unit` call it in place of their copies
  (comments updated). No Rust copy.
- **01B.** `ELIGIBLE` (`department_desks.rs`): the parent and child arms use `heads_unit` (aliases `parent_head`,
  `child_head`; the `'lead'` bind and the `DepartmentRole` import removed). `knowledge/permissions.rs` and
  `workflow/run_scopes.rs` direct-children reads use `heads_unit`. 01B.2: no call added — every role writer already
  syncs the unit, its parent and children in its transaction (Trace); proved by `unit_head_desk_follows_the_deciding_sponsor`
  (flag move and successor naming) and the competing test. Comments naming "parent lead"/"child lead" for the grants
  now say head (`department.rs` `role_reach_on`, `lifecycle.rs` reparent and delete).
- **01C.** `docs/departments.md`: "head" defined once in Administration; the intro, the desk one-step list, the
  knowledge read/upload lines and Administration use it; what stays with the lead is named.

## Verification mapping

| Criterion | Test / evidence | Decisive assertion |
| --- | --- | --- |
| 01A one definition, results unchanged | `unit_head_matrix_over_holders_and_archived_units` | `heads_unit` per holder kind (lead person/agent true; decider person true, agent false; informed, reviewer false); `unit_management_role` on the unit and below, `any_unit_management_role`, `resource_default_unit` for each person; after archiving, row answers unchanged and management/default none |
| 01A no behavior change elsewhere | existing `manages_unit_` (5), `delegated_admin_` (79), `department_` (98), `goal_` (49), `workflow_role_` (65), `blueprint_` (172) | unchanged pass |
| 01B one-step desk view follows the head | `unit_head_desk_follows_the_deciding_sponsor` | parent decider sees child's and sibling's desks; child decider sees parent's, not sibling's; informed sponsor and agent decider not; flag move and successor naming move the grants in that commit |
| 01B concurrency | `unit_head_desk_competing_decider_move_and_desk_edit_agree` (own database) | both queue orders behind the company lock: the child desk's grants match the committed decider |
| 01B tests detect the change | mutation: arms reverted to `'lead'` → both desk tests fail (`logs/11A-P01-mutation.txt`) | — |
| 01B.3 reads unchanged | `knowledge_scope_` (26), `run_scopes_` (4), `access_mode_grants_` (12), `department_lead_desk_` (14) | unchanged pass |

## Checks (p01)

- `cargo +1.95.0 test --locked --offline --lib -- unit_head_` → 3 passed (`logs/11A-P01-unit-head.txt`).
- Mutation run (`logs/11A-P01-mutation.txt`): 2 failed as expected; code restored.
- `… -- unit_head_ manages_unit_ delegated_admin_ access_mode_grants_ department_ knowledge_scope_ run_scopes_ goal_ workflow_role_ blueprint_ unit_resources_`
  → 549 passed, 0 failed, 7 ignored, load ~4 (`logs/11A-P01-focused.txt`; per-family counts above; `unit_resources_`
  matches no test name and is not a family).
- `cargo +1.95.0 fmt --all -- --check` PASS; `git diff --check` PASS. TEST_DATABASE_URL `openbot_p11p01_mac02_test`
  (fresh, migrated by the test binary).

## Corrections (R1 → R2)

- **11A-P01-B1-R1-F1** (a person who leads and decides for a unit matched two role rows, so each direct child counted
  twice against the 256-unit read bound): `SELECT DISTINCT` in `knowledge/permissions.rs` and
  `workflow/run_scopes.rs` direct-children reads. Test `knowledge_scope_a_lead_who_also_decides_counts_each_child_once`
  (130 children; lead + deciding sponsor; `store.list` succeeds). Mutation: without DISTINCT it fails with
  `knowledge.scope_limit_exceeded` (`logs/11A-P01-R2-mutation.txt`), reproducing the finding; restored.
- **11A-P01-B1-R1-S1** taken: the desk section points to the one definition under Administration.
- B's optional point 4 (assert which writer committed first) not taken: the test queues each writer behind the
  company lock by waiting for the first to block before spawning the second; recorded as resting on the lock queue.
- **Checks.** `… -- knowledge_scope_a_lead_who_also_decides unit_head_` 4 passed (`logs/11A-P01-R2-focused.txt`);
  `… -- knowledge_ run_scopes_ unit_head_ access_mode_grants_` 256 passed (`logs/11A-P01-R2-families.txt`); fmt PASS.

## Phase p01 acceptance

- **Accepted in phase** at `0edf5d38930f37beac3fa0371a6a50b55ca1b8733db46f1899dd3a435e6bb31c` (root recomputed
  2026-12-02): B's PASS `11A-P01-B1-R2` (note `11A-P01-B1-R2-N1`); `11A-P01-B1-R1-F1` closed, S1 taken, the optional
  order assertion recorded as not taken. Evidence R2 valid (4 PASS). Coordination r2.

## Status

- 2026-12-02: p01 started; records created.
- 2026-12-02: batch 01A–01C frozen at `2b872d49…`; review `11A-P01-B1-R1` requested.
- 2026-12-02: R2 PASS; p01 accepted at `0edf5d38…`.
