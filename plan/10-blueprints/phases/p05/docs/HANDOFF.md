# 10B-P05 handoff

- **Phase.** p05 (builder agent and approval), workflow implement-opus-reviewed-2_4, records
  `plan/10-blueprints/phases/p05/docs/`.
- **Agents.** Root = A (Opus 5.5). B = Fable 5.2 `a3953935b8f2e5cc0`, which reports low effort; medium was requested
  and cannot be set.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`, all
  uncommitted.
- **Prerequisite.** p04 accepted at `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`.
- **Coordination r22.**
  - Notices 10B-C001…C005 target p05 (TASK "Coordination").
  - 10B-C006 r5 is p05's own notice: hold 1.25 s / 1.5 s, cost budget 384, archive and restore weights, serial gate
    script.
  - 10B-C007 r6 is p05's notice to p06 and p07: the Builder's tool contract (B2) and, from B3, the `approvers`
    setting, what is fixed at creation, an unplaced copy, and the decision page (items 10–13).
- **Gate.** `10B-P05-D1` passed at r9 (`10B-P05-D1-R9`); r9 governs B3 (TASK "Gate … r8", "Gate … r9").
- **User decisions.**
  - 2026-11-29: a short apply deadline.
  - 2026-11-30: about 8 agents per apply accepted; compile-before-lock is a follow-up outside the plan (README
    decision 9).
  - 2026-11-30: "when tests complete, write handoff and stop" — stopped after B2's checks.
  - 2026-12-01: the Builder's approvers are a named-people setting (binding parameter `approvers`, default the
    creating person, edited by the binding's manager); chosen on the second ask after B's R8-F1.
- **Batches.** B1 = blueprint side; B2 = 05A + 05B tools and approval; B3 = 05C + 05D.
- **B1.** Accepted in phase at `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`
  (`10B-P05-B1-R2`).
- **B2.** Accepted in phase at `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`
  (`10B-P05-B2-R2`, after R1's F1 and F2 were fixed). What carries to B3 and p07 is in TASK "B2 acceptance".
- **B3.** Accepted in phase at `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4`
  (`10B-P05-B3-R3`; TASK "B3 acceptance"). Later edits are records only (COORDINATION r21–r22: C007 r6, p05
  responses satisfied).
- **Phase.** p05 accepted in phase at `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`
  (`10B-P05-PH-R1`; TASK "Phase p05 acceptance"). Carried items for p06 and p07 are listed there.
- **Next.** p06 (`plan/10-blueprints/06-ui-samples-and-docs.md`), own records under `phases/p06/docs/`.
- **Environment.**
  - B2 test DB `openbot_p10p05b2c_mac02_test` (init migration changed in B2, so a fresh DB is needed after any
    further schema edit). DATABASE_URL `openbot_p09p01_mac02`; toolchain 1.95.0.
  - Targets: `scratchpad/target-b3` (debug), `scratchpad/target-rel`.
  - Scratch test DBs created in B2 and left for cleanup: `openbot_p10p05b2_mac02_test`,
    `openbot_p10p05b2b_mac02_test`, `openbot_p10p05b2c_mac02_test` (current).
  - Don't run `scripts/reset-db.sh`.
  - Another session in the `ui-departments-2` worktree runs suites on this machine. Run timing checks only when
    the load is low, and record the load average.
- **No commit of plan 10 without the user's word.** Three untracked trail learnings await the user's yes or no:
  `.trail/learnings/2026-11-29-a-blueprint-s-carried-procedure-is-mac02.md`,
  `2026-11-29-a-size-check-on-a-jsonb-mac02.md`, `2026-11-30-a-hard-time-limit-on-a-mac02.md`.
