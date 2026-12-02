# 10B-P01 — Review record

## 10B-P01-D1-R1 — architecture gate, decision `10B-P01-D1` r1 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`, no code; coordination
  revision 1, no notices. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P01-D1-R1`.
- Outcome: **changes required**. No pass for r1.
- Findings ([agent-review-findings.md](agent-review-findings.md)):

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P01-D1-R1-F1` | actionable | medium | HTTP tool grant references a connection by origin, which is not unique per company | open |
| `10B-P01-D1-R1-F2` | actionable | medium | `default_model` has no stated plan/apply meaning; not appliable on a unit the document creates | open |
| `10B-P01-D1-R1-F3` | actionable | medium | Export's byte bound undecided; a subtree inside the count bounds can exceed 262,144 bytes | open |
| `10B-P01-D1-R1-F4` | actionable | low to medium | Depth is checked after a recursive parse; the stack check uses only a depth-8 document | open |
| `10B-P01-D1-R1-F5` | actionable | low | Explicit `null` and clearing a field have no decided meaning | open |
| `10B-P01-D1-R1-F6` | actionable | low | `own: true` versus slug identity, and the own desk of a unit being created, undecided | open |
| `10B-P01-D1-R1-S1` | optional | — | Digest pin, YAML pre-scan cases, text normalization, agent-actor path, two undecided export cases | open, optional |

## 10B-P01-D1-R2 — architecture-gate recheck, decision `10B-P01-D1` r2 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested). HEAD `964626c3`, no
  code; coordination revision 1, no notices. Note: [agent-review-notes.md](agent-review-notes.md) entry
  `10B-P01-D1-R2`.
- Outcome: **changes required**. No pass for r2.
- R1 dispositions: `10B-P01-D1-R1-F1`, `-F2`, `-F4`, `-F5`, `-F6` fixed as decisions; `-F3` fixed for JSON (rest in
  `R2-F2`); `-S1` taken except item 4, dismissed with an accepted reason.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P01-D1-R2-F1` | actionable | medium | A stated `tools` list is authoritative, but HTTP and workflow bindings are left out of it: re-applying an export would strip them | open |
| `10B-P01-D1-R2-F2` | actionable | low | A YAML export can exceed the raw-byte bound its own import applies | open |
| `10B-P01-D1-R2-S1` | optional | — | Put the r2 departures from 01A.3, 03C and 04A.2 in a COORDINATION notice; bound `omitted` on input | open, optional |

## 10B-P01-D1-R3 — architecture-gate recheck, decision `10B-P01-D1` r3 (2026-11-28)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`, no code; coordination
  revision 2, notice `10B-C001` r1. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P01-D1-R3`.
- Outcome: **PASS for `10B-P01-D1` r3.**
- Dispositions: `10B-P01-D1-R2-F1` fixed; `10B-P01-D1-R2-F2` fixed; `10B-P01-D1-R2-S1` taken.
- Open, optional: `10B-P01-D1-R3-S1` — say that export keeps `omitted` within its 256-entry input bound.

## 10B-P01-B1-R1 — batch review of B1 (01A–01D), 2026-11-28

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Artifact
  `e77f4dc970818922a66b8c51721bfac04ddcb06617ac9072eec61fc1444dd000` on base and HEAD `964626c3` (recomputed at start
  and before returning); gate `10B-P01-D1` r3; coordination revision 2, notice `10B-C001` r1. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P01-B1-R1`. Reviewer run of the test family:
  [logs/10B-P01-B1-R1-reviewer-tests.txt](logs/10B-P01-B1-R1-reviewer-tests.txt) (26 passed).
- Outcome: **changes required**. No pass for this digest.
- `10B-P01-D1-R3-S1`: taken.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P01-B1-R1-F1` | actionable | low to medium | The stack-budget set never makes the typed parser recurse to the depth the pre-scan admits (about 23 nested units) | open |
| `10B-P01-B1-R1-F2` | actionable | low | The no-secret test stores a secret only on the model connection; MCP and HTTP credential tables are empty | open |
| `10B-P01-B1-R1-F3` | actionable | low | `validate_unit` and `Context::unit` are past the ~80-line split threshold of `src/AGENTS.md` | open |
| `10B-P01-B1-R1-S1` | optional | — | Notice update for the post-gate format refinements, and six smaller items | open, optional |

## 10B-P01-B1-R2 — correction recheck of B1, 2026-11-28

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Artifact
  `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82` on base and HEAD `964626c3` (recomputed at start
  and before returning); coordination revision 3, notice `10B-C001` r2. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P01-B1-R2`. Reviewer run:
  [logs/10B-P01-B1-R2-reviewer-tests.txt](logs/10B-P01-B1-R2-reviewer-tests.txt) (27 passed).
- Outcome: **PASS for this digest.**
- Dispositions: `10B-P01-B1-R1-F1` fixed; `10B-P01-B1-R1-F2` fixed; `10B-P01-B1-R1-F3` fixed; `10B-P01-B1-R1-S1`
  items 1 and 4 taken, items 2, 3, 5, 6, 7 dismissed with reasons (optional). No new finding.
