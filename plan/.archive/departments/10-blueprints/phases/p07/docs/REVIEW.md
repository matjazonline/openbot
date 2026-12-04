# Plan 10 p07 — review index

Notes: [agent-review-notes.md](agent-review-notes.md). Findings: [agent-review-findings.md](agent-review-findings.md).

## Round `10B-P07-B1-R1` (batch B1, 07A journeys and regressions)

- Digest `4d9712fc0cd1d0e7904c2c6463de29b19f4f2b140bbdab325170f56411022753`. Note entry `10B-P07-B1-R1-N1`.
- Outcome: changes requested.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `10B-P07-B1-R1-F1` | actionable | low | The `list_company_agents` regression filter matched no test, and the earlier suite has no log | closed at R2 |
| `10B-P07-B1-R1-S1` | optional | - | One application row not asserted; two framing gaps in journeys 1 and 5; alias case of `check_person`; the load failure's disposition | open (optional) |

## Round `10B-P07-B1-R2` (recheck)

- Digest `fed9f58528bea091f1906c88e50cb314f0c52d2c82a1963c9ed65da07126b44a`. Note entry `10B-P07-B1-R2-N1`.
- Outcome: **PASS**. `10B-P07-B1-R1-F1` closed; no new findings.

## Round `10B-P07-B2-R1` (batch B2, 07B final gate, and the phase result)

- Digest `6db7345990e3235f30d5306af80adb963488c47ad09deb753a9eecfea075b3e4`. Note entry `10B-P07-B2-R1-N1`.
- Outcome: changes requested.

| Finding | Kind | Severity | Summary | State |
| --- | --- | --- | --- | --- |
| `10B-P07-B2-R1-F1` | actionable | low | Transport boundary and two memory gates are runnable here, and the attribution browser test failed; all are recorded as unavailable | closed at R2 |
| `10B-P07-B2-R1-S1` | optional | - | Release drift of Removals; the hold budget's in-gate failure; wording for C006 item 12 | open (optional) |

## Round `10B-P07-B2-R2` (recheck)

- Digest `3a2f2ada0b0f2301c410ecf7e9894fa6f11f6222186e7b4372f40f8975fe45d0`. Note entry `10B-P07-B2-R2-N1`.
- Outcome: **PASS**. `10B-P07-B2-R1-F1` closed; no new findings.
