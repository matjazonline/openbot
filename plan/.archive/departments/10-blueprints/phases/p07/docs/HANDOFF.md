# 10B-P07 handoff

- **Phase.** p07 (integration and final verification), workflow implement-opus-reviewed-2_4, records
  `plan/10-blueprints/phases/p07/docs/`.
- **Agents.** Root = A (Opus 5.5). B = Fable 5.2 `a3953935b8f2e5cc0` (low effort reported).
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`, uncommitted.
- **Prerequisite.** p06 accepted at `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`.
- **Coordination r24.** C005, C006 r5, C007 r6 (item 15) target p07 (TASK "Coordination").
- **Environment.** DATABASE_URL `openbot_p09p01_mac02`, TEST_DATABASE_URL `openbot_p10p05b2c_mac02_test`, toolchain
  1.95.0, target `scratchpad/target-b3`. Final gate needs a fresh disposable database. Don't run `scripts/reset-db.sh`.
- **No commit of plan 10 without the user's word.** Pending user questions: commit the 3 untracked trail learnings;
  drop scratch DBs `openbot_p10p05b2_mac02_test`, `openbot_p10p05b2b_mac02_test`, `openbot_p10p05b2c_mac02_test`.
- **B1 (07A).** Accepted in phase at `fed9f58528bea091f1906c88e50cb314f0c52d2c82a1963c9ed65da07126b44a` (R2 PASS).
- **B2 (07B).** Accepted (R2 PASS). **p07 accepted in phase** at `3a2f2ada0b0f2301c410ecf7e9894fa6f11f6222186e7b4372f40f8975fe45d0`;
  coordination r26. Remaining red/unavailable gates are outside plan 10 (TASK "Phase p07 acceptance").
- **Next.** `trail check`; ask the user before committing plan 10; then plan 11 per the standing authorization.
