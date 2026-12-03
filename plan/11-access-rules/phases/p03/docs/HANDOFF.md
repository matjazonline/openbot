# 11A-P03 handoff

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p03 (requests between units) of plan 11, workflow implement-opus-reviewed-2_4, records
  `plan/11-access-rules/phases/p03/docs/`.
- **Agents.** Root = A (Opus 5.5, xhigh). B = Fable 5.2 at high effort, agent `a5d8041a0d7a0f611`.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, base `a5c98fb3`, with p01
  (`0edf5d38…`) and p02 (`ef7d0ba0…`) accepted in phase (uncommitted).
- **Coordination.** `plan/11-access-rules/COORDINATION.md` r4; notice `11A-C001` → included in p03 (TASK).
- **Environment.** TEST_DATABASE_URL `openbot_p11p02b_mac02_test`; toolchain 1.95.0; target `scratchpad/target-b3`.
- **User answers (2026-12-03).** Builder's reach: option (a). U2's replacement accepted. Stale test DBs dropped.
  Learning `l-3045b61f` stays uncommitted. Nothing open with the user.
- **Status.** Gate `11A-P03-D1` r4 PASS (B `D1-R4`, 2026-12-03). Implementation and focused tests done. Batch review `11A-P03-B1` requested from B on digest
  `b4faddbc3e6a9529e62853208597711f65a04991fb628837813d7368a297c732` (exclusion `plan/11-access-rules/phases/p03/docs`).
  Next: B's verdict → corrections in one round → recheck → accept; then p04.
- **Tell the user.** AWC U2 ends twice; `message.send` to another unit's members-only desk needs a rule; a system-authored step cannot send into a room.
- **Next.** Implement 03A–03D (TASK gate r2 + r3 + r4); focused checks; snapshot; batch review `11A-P03-B1`.
