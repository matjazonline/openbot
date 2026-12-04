# Review log — phase 10B-P03 (Apply)

## 10B-P03-D1-R1 — architecture gate, decision `10B-P03-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `4016905d3eb5237dcb5a9455cbc0644154b86d2a7a65d2dcbcd641b585120d34`; snapshot digest excluding the p03 docs `3bddce0b1839ee59442e93385cc3cb6632c9fe4467dcacd788aa77a84b29fcfd`; coordination r5. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P03-D1-R1`.
- Outcome: **changes requested.**

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P03-D1-R1-F1` | actionable | medium | Plan marks `UpdateUnit` with the unit's authority; the owner requires the parent's, so preview and apply disagree | open |
| `10B-P03-D1-R1-F2` | actionable | medium | No bound on the apply's hold of the company lock; owner-set timeouts and waiter behaviour undecided | open |
| `10B-P03-D1-R1-F3` | actionable | low | `CreateAgent` owner (`create_agent_on`) cannot be called as written: invocation key, visibility, refusal mapping, provisioned desk | open |
| `10B-P03-D1-R1-F4` | actionable | low | "Every writer takes the company lock" is false for person address renames; correct the fact and the argument | open |
| `10B-P03-D1-R1-F5` | actionable | low | Empty-plan record departs from 03's "writes nothing" without a recorded correction; D1.7 overstates what the plan guarantees | open |
| `10B-P03-D1-R1-S1` | optional | low | Say which step errors are refusals and which propagate | open |
| `10B-P03-D1-R1-S2` | optional | low | Publication publishes the whole draft; the operation-id setting outlives the savepoint | open |
| `10B-P03-D1-R1-S3` | optional | low | Pin kept-binding ids in a test | open |

## 10B-P03-D1-R2 — architecture-gate recheck, decision `10B-P03-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `7a01a25a1d2ebca57fdf221e16c4fa5d38d405a79a1722066755fdbb37661119`; coordination r6 (notice `10B-C002` r2). Note: [agent-review-notes.md](agent-review-notes.md) entry
  `10B-P03-D1-R2`.
- Outcome: **PASS for `10B-P03-D1` r2.**
- Dispositions: `10B-P03-D1-R1-F1`…`-F5` fixed as decisions; `-S1`…`-S3` taken. No new findings.

## 10B-P03-B1-R1 — batch review, plan and diff, 03A–03E (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; artifact digest
  `feb08398d60e7c2fd4dfa3b943cb6e6a5cb3dc3c29921f4d59a4becc35bba46f`. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P03-B1-R1-N1`. Reviewer tests: 78
  passed ([log](logs/10B-P03-B1-R1-reviewer-tests.txt)).
- Outcome: **changes requested.**

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P03-B1-F1` | actionable | medium | Apply makes a desk public without the product's spam interlock (channel use-case validation skipped) | open |
| `10B-P03-B1-F2` | actionable | low | `apply_step` is 270 lines with an 84 KiB frame; the file is 1,183 lines | open |
| `10B-P03-B1-F3` | actionable | low | `channel_on` reads by id with no company predicate | open |
| `10B-P03-B1-F4` | actionable | low | Permitted-matches test covers 3 step kinds, not each; the busy-then-replay case of r2.2 is missing | open |
| `10B-P03-B1-S1` | optional | low | A lock timeout inside a step can come back as an operation refusal (p05) | open |
| `10B-P03-B1-S2` | optional | low | Recheck target management before the plan read in `apply_on` | open |

## 10B-P03-B1-R2 — batch recheck (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; artifact digest
  `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5`. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P03-B1-R2-N1`. Reviewer tests: 81
  passed ([log](logs/10B-P03-B1-R2-reviewer-tests.txt)).
- Outcome: **PASS for batch B1.**
- Dispositions: `10B-P03-B1-F1`…`-F4` fixed; `-S1`, `-S2` taken. No new findings.
