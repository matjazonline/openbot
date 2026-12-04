# 10B-P02 — Review record

## 10B-P02-D1-R1 — architecture gate, decision `10B-P02-D1` r1 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; snapshot digest
  `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3`; no p02 code; coordination revision 4, notice
  `10B-C001` r2. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P02-D1-R1`.
- Outcome: **changes required**. No pass for r1.
- Findings ([agent-review-findings.md](agent-review-findings.md)):

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P02-D1-R1-F1` | actionable | medium to high | Live state is the p01 read cut at the document bounds; a plan over a larger subtree would use a truncated state | open |
| `10B-P02-D1-R1-F2` | actionable | medium | Models resolved company-wide, but the owner checks the agent's reach | open |
| `10B-P02-D1-R1-F3` | actionable | medium | Role operations do not match the role owner: decider change by clear-then-assign is refused; unreachable sponsor sets not refused at plan | open |
| `10B-P02-D1-R1-F4` | actionable | low | A document that archives a unit cannot be planned a second time | open |
| `10B-P02-D1-R1-S1` | optional | — | Roles count as placements; `permitted` outside the digest; MCP version on re-plan; refusal wording; spam interlock | open, optional |

## 10B-P02-D1-R2 — architecture-gate recheck, decision `10B-P02-D1` r2 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; snapshot digest
  `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3`; TASK.md `c236f433…fba97c`; coordination revision
  4, notice `10B-C001` r2. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P02-D1-R2`.
- Outcome: **changes required**. No pass for r2.
- R1 dispositions: `10B-P02-D1-R1-F1`, `-F2`, `-F3`, `-F4` fixed as decisions (F1 and F3 each leave one remainder
  below); `-S1` taken.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P02-D1-R2-F1` | actionable | low | Every list of a named unit is read and bounded even when unstated; a root's members are the whole company | open |
| `10B-P02-D1-R2-F2` | actionable | low | A sponsor set stated in part (`decider` or `informed` alone) has no decided meaning | open |

## 10B-P02-D1-R3 — architecture-gate recheck, decision `10B-P02-D1` r3 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; snapshot digest
  `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3`; TASK.md `e3f2c655…7bf2869`; coordination revision
  4, notice `10B-C001` r2. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P02-D1-R3`.
- Outcome: **PASS for `10B-P02-D1` r3.**
- Dispositions: `10B-P02-D1-R2-F1` fixed; `10B-P02-D1-R2-F2` fixed.
- Open, optional: `10B-P02-D1-R3-S1` — promoting a live informed sponsor with `informed` unstated is refused as
  written; suggest it plan.

## 10B-P02-B1-R1 — batch review, plan and diff, 02A–02D (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; artifact digest
  `6d337a91b6710e1a53821edd237751a65c3377de5a4c489fcc1f45ab5b8f354a`. Note: [agent-review-notes.md](agent-review-notes.md) entry
  `10B-P02-B1-R1`. Reviewer tests: 59 passed ([log](logs/10B-P02-B1-R1-reviewer-tests.txt)).
- Outcome: **changes requested.**
- Disposition: `10B-P02-D1-R3-S1` taken (refinement 1), closed.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P02-B1-R1-F1` | actionable | medium | A `desks` entry or other entity at a unit's own-desk address is not refused | open |
| `10B-P02-B1-R1-F2` | actionable | low | Final reach check skips kept HTTP/workflow bindings and an unstated model | open |
| `10B-P02-B1-R1-F3` | actionable | low | Plan read cuts named agents, skills, channels at the bound instead of `blueprint.too_large` | open |
| `10B-P02-B1-R1-F4` | actionable | low | Resolved tool aliases are not checked for duplicates | open |
| `10B-P02-B1-R1-S1` | optional | low | Sponsor additions before removals can meet the owner's limit of 16 | open |
| `10B-P02-B1-R1-S2` | optional | low | `CreateRoom` carries no roster, unlike the gate text; record for p03 | open |

## 10B-P02-B1-R2 — batch recheck (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; artifact digest
  `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc`. Note: [agent-review-notes.md](agent-review-notes.md) entry
  `10B-P02-B1-R2`. Reviewer tests: 63 passed ([log](logs/10B-P02-B1-R2-reviewer-tests.txt)).
- Outcome: **PASS for batch B1.**
- Dispositions: `10B-P02-B1-R1-F1`, `-F2`, `-F3`, `-F4` fixed; `-S1`, `-S2` deferred to p03 (recorded in
  TASK.md). No new findings.
