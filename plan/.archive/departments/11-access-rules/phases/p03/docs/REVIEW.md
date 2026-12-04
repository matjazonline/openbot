# Plan 11 p03 — review record

Reviewer B (Fable 5.2). Notes: [agent-review-notes.md](agent-review-notes.md). Findings:
[agent-review-findings.md](agent-review-findings.md).

## Round `11A-P03-D1-R1` (architecture gate `11A-P03-D1`, revision 1)

- Note entry `11A-P03-D1-R1-N1`. Decision text as reviewed: `logs/11A-P03-D1-r1-decision-as-reviewed.md`
  (`348dbd40…`). Inspection only; no p03 code exists. Outcome: **changes requested** on revision 1.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P03-D1-R1-F1` | actionable | medium | D1.7 relay levels: the sender's release rule caps relayed content at level 0, the stored copy is stamped level 0, and the asked run's history and memory audience stay level 0; a relayed request has no answer path | resolved (R2): moved to plan 12 by the user's ruling |
| `11A-P03-D1-R1-F2` | actionable | medium | The allowance arm for a members-only desk would admit a non-roster agent into a room through `relay_desk_can_participate` | resolved (R2) |
| `11A-P03-D1-R1-F3` | actionable | medium | A lowered rule leaves a running call untouched; 03B.4 makes it a loss of caller access | resolved (R2) |
| `11A-P03-D1-R1-F4` | actionable | low | D1.6 lock order is incomplete: the writer's principal and membership locks, the company row that already orders calls, the statement boundary, the earlier evaluation, which unit is locked | resolved (R2); residual `11A-P03-D1-R2-F1` |
| `11A-P03-D1-R1-F5` | actionable | low | Relay design: two more callers of the direct rule, the asking unit at commit, one allowance per message, the row guard, a missing producer run, deletion of the asking unit, the refusal kind | resolved (R2); residual `11A-P03-D1-R2-F2` |
| `11A-P03-D1-R1-F6` | actionable | low | Call design: desk listing candidates and count, the two ends of U2, `unit.archived` unreachable, sample capture without a run, the error shape | resolved (R2) |
| `11A-P03-D1-R1-S1` | optional | - | Asking unit live or frozen; relay asking-unit source accepted; arm 2 against the desk grants; blueprint details; lowering a rule; record nits | taken (R2) |

## Round `11A-P03-D1-R2` (architecture gate `11A-P03-D1`, revision 2)

- Note entry `11A-P03-D1-R2-N1`. Decision text as reviewed: `logs/11A-P03-D1-r2-decision-as-reviewed.md`
  (`85fc46fa…`). Inspection only. Round R1's findings are rechecked by ID above. Outcome: **changes requested** on
  revision 2 (three low findings; no medium finding is open).

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P03-D1-R2-F1` | actionable | low | A rule removed between the relay commit's check and its deferred guard fails the commit with an unmapped constraint error; the order is missing from D1.6 and `request_competing_` | resolved (R3) |
| `11A-P03-D1-R2-F2` | actionable | low | `ON DELETE SET NULL` on `asking_unit_id` meets a row guard that refuses every update, so a unit that ever relayed cannot be deleted; `docs/inter_channel_agent_communication.md` is missing from D1.8 | resolved (R3) |
| `11A-P03-D1-R2-F3` | actionable | low | `message.send` with a channel destination writes to any desk of the company with an existence check only; no disposition against 03B.2 and the gate's invariant | resolved (R3) for the agent tool; residual `11A-P03-D1-R3-F1` |
| `11A-P03-D1-R2-S1` | optional | - | Launch wording; order of the settings hold and authentication; NULL asking unit; D1.2 level bound; a moved clause in 03's checks; two notes for plan 12 | taken (R3) |

## Round `11A-P03-D1-R3` (architecture gate `11A-P03-D1`, revision 3, a delta on revision 2)

- Note entry `11A-P03-D1-R3-N1`. Decision text as reviewed: `logs/11A-P03-D1-r3-decision-as-reviewed.md`
  (`87ecf37c…`); revision 2 is unchanged below it. Inspection only. Outcome: **changes requested** on revision 3
  (one low finding).

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P03-D1-R3-F1` | actionable | low | The `message.send` predicate is stated for the agent tool only; the workflow step, the system author and the publication recheck are open | resolved (R4) |
| `11A-P03-D1-R3-S1` | optional | - | A forged-asking-unit guard test; two documents for D1.8; one clause in the 03 document | taken (R4) |

## Round `11A-P03-D1-R4` (architecture gate `11A-P03-D1`, revision 4, a delta on revision 3)

- Note entry `11A-P03-D1-R4-N1`. Decision text as reviewed: `logs/11A-P03-D1-r4-decision-as-reviewed.md`;
  revisions 3 and 2 are unchanged below it. Inspection only.
- Outcome: **PASS** for gate `11A-P03-D1` revision 4 (revision 2 as amended by the revision 3 and revision 4
  deltas). No finding of any round is open. No new finding.

## Round `11A-P03-B1-R1` (batch review, gate `11A-P03-D1` revision 4)

- Note entry `11A-P03-B1-R1-N1`. Artifact as reviewed: `d35c5d970c000825aa91862dc8d920aa63a0890e1c9d1d88d52accfa979a5482`
  at HEAD `a5c98fb3` (root's `b4faddbc…` did not reproduce; `COORDINATION.md` changed after the snapshot). Inputs:
  `logs/11A-P03-B1-R1-inputs.sha256`. Reviewer runs: `logs/11A-P03-B1-R1-reviewer-focused.txt` (121 passed),
  `logs/11A-P03-B1-R1-reviewer-focused-2.txt` (122 passed), `scripts/check-css.sh` (clean).
- Scope: the whole batch against gate r4. The call-allowance rule for public desks is superseded by the user's
  decision of 2026-12-03 (gate delta r5 pending); the tree has already moved for it (`97dd27ab…` when this round
  closed).
- Outcome: **changes requested** (two low findings). Not a PASS for any digest.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P03-B1-R1-F1` | actionable | low | Three documents say an agent's direct address takes another agent "only when" its department may ask; an address open to external messages takes any agent, and no test covers that arm | resolved (B1-R2) |
| `11A-P03-B1-R1-F2` | actionable | low | Two unrecorded differences from the gate text: a missing asking unit fails only the rule arm (gate r3 says refuse outright), and the own-address arm | resolved (B1-R2): recorded, as built |
| `11A-P03-B1-R1-S1` | optional | - | The superseded mapping and a cheap proof; retired producer accepted; an unrecorded flake; record nits; matrix and form notes | taken (B1-R2) |

## Round `11A-P03-B1-R2` (batch recheck) and gate `11A-P03-D1` revision 5

- Note entry `11A-P03-B1-R2-N1`. Artifact: `0b8320c6d1715a2c3c738587e3ee5e4359b9a02e1db33ea0876a80fa3d7ec686`
  at HEAD `a5c98fb3`, reproduced. Inputs: `logs/11A-P03-B1-R2-inputs.sha256`. Gate text as reviewed:
  `logs/11A-P03-D1-r5-decision-as-reviewed.md` (`8fec39879288b062…`); revision 4 unchanged below it. Reviewer runs:
  `logs/11A-P03-B1-R2-reviewer-focused.txt` (167 passed), `logs/11A-P03-B1-R2-reviewer-focused-2.txt` (15 passed),
  `scripts/check-css.sh` (clean).
- Gate verdict: **PASS** for gate `11A-P03-D1` revision 5 (revision 2 as amended by the revision 3, 4 and 5
  deltas).
- Batch outcome: **changes requested**, one low finding in two plan documents. The code, tests and user documents
  of the batch raise no finding at this digest.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `11A-P03-B1-R2-F1` | actionable | low | Plan 11 README (proposal 1) and 03B.3 still state "the request rule is the only way in" for calls; the user's decision on public desks is recorded in TASK only | resolved (B1-R3) |
| `11A-P03-B1-R2-S1` | optional | - | Two wording points in the user documents; COORDINATION header; no evidence file | taken (B1-R3) |

## Round `11A-P03-B1-R3` (batch recheck, text only)

- Note entry `11A-P03-B1-R3-N1`. Artifact: `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e`
  at HEAD `a5c98fb3`, reproduced at the start and before replying. Inputs: `logs/11A-P03-B1-R3-inputs.sha256`.
  Reviewer run: `logs/11A-P03-B1-R3-reviewer-focused.txt` (5 passed; no recompilation, so the Rust sources are those
  of round B1-R2).
- Outcome: **PASS** for batch `11A-P03-B1` at `1a89331e…`, gate `11A-P03-D1` revision 5. No finding of any p03
  round is open. No new finding.

