# ESC p02 independent review

No backward compatibility. We will reset the database when needed.

## ESC-P02-B1-AR1

**Changes required** on 2026-12-26 for [ESC-P02-B1-D1](logs/ESC-P02-B1-D1.txt), SHA-256 452bbe75612bb5d7363cfdebf1b9bdc49bed1344fc43ad52c721c4b3cae23818. Independent B reviewed [inventory](logs/ESC-P02-B1-D1-inventory.txt), [TASK map](TASK.md#d1-verification-contracts), [coordination r7](logs/coordination-r7.txt) ESC-C001 r2 and original 01B, 02A/B, relevant 05 against accepted p01 R2. [Round note, identity, checks and scope](agent-review-notes.md#esc-p02-b1-ar1).

- [ESC-P02-B1-F1](agent-review-findings.md#esc-p02-b1-f1) high. An expired room lease can be counted as free during uncommitted activation.
- [ESC-P02-B1-F2](agent-review-findings.md#esc-p02-b1-f2) high. Stand-in run-as identity remains unresolved across user-bound reply, room and child-run contracts.

Both require a revised decision and verification map before dependent implementation. No optional suggestions.

## ESC-P02-B1-AR2

**PASS** on 2026-12-26 for [ESC-P02-B1-D2](logs/ESC-P02-B1-D2.txt), SHA-256 6d75a079a15ac112e427a491a72d0091c25d267e739ac1e79f53333e8708f432, incorporating the unchanged D1 scope. [ESC-P02-B1-F1](agent-review-findings.md#esc-p02-b1-f1) and [ESC-P02-B1-F2](agent-review-findings.md#esc-p02-b1-f2) are [resolved at the architecture gate](agent-review-findings.md#esc-p02-b1-ar2-dispositions). Reviewed room occupancy across promotion and rollback, typed binding and execution identity, proposed ESC-C002 r1, current ESC-C001 r2 and mapped checks. [Round note](agent-review-notes.md#esc-p02-b1-ar2). Implementation and runtime evidence remain pending.

## ESC-P02-B1-AR3

**PASS** on 2026-12-26 for [ESC-P02-B1-D3](logs/ESC-P02-B1-D3.txt), SHA-256 1f11fc2bd8fb2b9b3c7481e2ab87419703dca87055ff029fce7245c84dcdb534. Reviewed the creation-only setup authority, source and transaction witness, scoped binding/activation audit, p03 consumer obligations and [mapped tests](TASK.md#esc-p02-b1-d3-creating-company-binding-authorization). [Coordination r10](logs/coordination-r10.txt) includes active ESC-C001 r2 and ESC-C002 r1 and proposed ESC-C002 r2. [Round note](agent-review-notes.md#esc-p02-b1-ar3) and [dispositions](agent-review-findings.md#esc-p02-b1-ar3-dispositions). Implementation review is pending.

## ESC-P02-B1-AR4

**PASS** on 2026-12-26 for [ESC-P02-B1-D4](logs/ESC-P02-B1-D4.txt), SHA-256 60264660d72580a70d235b357b44ce698abe75f7c753032a21f1f67c06cae19f. Reviewed automatic and approved learning mutations, seat and reviewer authority, attribution and room roster audit against [coordination r11](logs/coordination-r11.txt) and the [mapped cases](TASK.md#runtime-diagnoses-and-esc-p02-b1-d4). [Round note](agent-review-notes.md#esc-p02-b1-ar4) and [dispositions](agent-review-findings.md#esc-p02-b1-ar4-dispositions). Runtime replay and implementation review remain pending.

## ESC-P02-B1-R1

**Changes required** on 2026-12-27 for [snapshot](logs/ESC-P02-B1-R1.snapshot.txt) 7550ce507679e9484eee7dc2d3aefacb706381763f2d84aee93c1a53d039f7f5. Independent B reviewed the full p02 change inventory against 01B, 02A–B, relevant 05, D1–D4 and [coordination r12](logs/coordination-r12.txt). The [round note](agent-review-notes.md#esc-p02-b1-r1) covers test inventory, evidence limits and [final identity check](logs/ESC-P02-B1-R1-B-check.txt). [A’s manifest](logs/ESC-P02-B1-R1.evidence.json), [B’s evidence audit](logs/ESC-P02-B1-R1-B-evidence.txt), [33 independent cases](logs/ESC-P02-B1-R1-B-tests.txt), [handler check](logs/ESC-P02-B1-R1-B-handler.txt), [boundary reproduction](logs/ESC-P02-B1-R1-B-boundary.txt).

All seven findings are high and actionable.

- [ESC-P02-B1-F3](agent-review-findings.md#esc-p02-b1-f3) covers unclassified production constructors missed by CI.
- [ESC-P02-B1-F4](agent-review-findings.md#esc-p02-b1-f4) covers accepted schedule fires left pending after deferral or interruption.
- [ESC-P02-B1-F5](agent-review-findings.md#esc-p02-b1-f5) covers the simulated reviewer's own current access.
- [ESC-P02-B1-F6](agent-review-findings.md#esc-p02-b1-f6) covers the independent MCP and business destination policy.
- [ESC-P02-B1-F7](agent-review-findings.md#esc-p02-b1-f7) covers integration-backed fixture matching and dispatch.
- [ESC-P02-B1-F8](agent-review-findings.md#esc-p02-b1-f8) covers production lease handoff when sandbox cleanup blocks or fails.
- [ESC-P02-B1-F9](agent-review-findings.md#esc-p02-b1-f9) covers the unexercised production polling claim under saturated sandbox demand.

## ESC-P02-B1-AR5

**PASS** on 2026-12-27 for [ESC-P02-B1-D5](logs/ESC-P02-B1-D5.txt) SHA-256 cb4d3778e8e39e37470f3185d41c6bf032eaaba604a825e2a8a6036f08fdd834. Reviewed the proposed bounded sandbox claim settlement and handoff of committed production leases on both queues against D2, 02B.4 and [coordination r12](logs/coordination-r12.txt). [Round note](agent-review-notes.md#esc-p02-b1-ar5), [disposition](agent-review-findings.md#esc-p02-b1-ar5-disposition), [final identity check](logs/ESC-P02-B1-AR5-check.txt). [F8](agent-review-findings.md#esc-p02-b1-f8) remains open pending implementation and replay.

## ESC-P02-B1-AR6

**PASS** on 2026-12-27 for [ESC-P02-B1-D6](logs/ESC-P02-B1-D6.txt) SHA-256 33b102869a8307463d59d4749c014f97ac6f93d9723fb544de01e22338441380 and proposed ESC-C004 r1 in [coordination r13](logs/coordination-r13.txt). Reviewed keyless integration classification, immutable action and fixture identity and the p03 installer handoff. [Round note and reserved-origin dependency](agent-review-notes.md#esc-p02-b1-ar6), [disposition](agent-review-findings.md#esc-p02-b1-ar6-disposition), [final identity check](logs/ESC-P02-B1-AR6-check.txt). [F7](agent-review-findings.md#esc-p02-b1-f7) remains open pending implementation and replay.

## ESC-P02-B1-R2

**Changes required** on 2026-12-27 for [snapshot](logs/ESC-P02-B1-R2.snapshot.txt) 79b73712685edeb9a59c4886b618442050cc1eedba7834aa26787495aba6e6b2. [Round note](agent-review-notes.md#esc-p02-b1-r2), [R2 dispositions](agent-review-findings.md#esc-p02-b1-r2-dispositions), [evidence audit](logs/ESC-P02-B1-R2-B-evidence.txt), [15 independent passes](logs/ESC-P02-B1-R2-B-tests.txt) and [final identity check](logs/ESC-P02-B1-R2-B-check.txt).

- [ESC-P02-B1-F3](agent-review-findings.md#esc-p02-b1-f3-recheck) remains high. An unclassified direct UDP constructor and send passed the [independent boundary fixture](logs/ESC-P02-B1-R2-B-boundary.txt).
- [ESC-P02-B1-F6](agent-review-findings.md#esc-p02-b1-f6-recheck) remains high. MCP now has a tenant destination gate. Integration HTTP and watcher HTTP still rely on upstream checks and shared transport policy.

Fixed on this digest [F4](agent-review-findings.md#esc-p02-b1-f4-recheck), [F5](agent-review-findings.md#esc-p02-b1-f5-recheck), [F7](agent-review-findings.md#esc-p02-b1-f7-recheck), [F8](agent-review-findings.md#esc-p02-b1-f8-recheck) and [F9](agent-review-findings.md#esc-p02-b1-f9-recheck). No p02 acceptance.

## ESC-P02-B1-R3

**PASS** on 2026-12-27 for [snapshot](logs/ESC-P02-B1-R3.snapshot.txt) 7c71867a33654d7c137eea8d0ec7d7fdb4161f6f2959a8f12d4c1ad6e67a152e. [F3](agent-review-findings.md#esc-p02-b1-f3-r3-resolution) and [F6](agent-review-findings.md#esc-p02-b1-f6-r3-resolution) fixed. R2 dispositions stand. [Round note](agent-review-notes.md#esc-p02-b1-r3), [scanner checks](logs/ESC-P02-B1-R3-B-boundary.txt), [independent cases](logs/ESC-P02-B1-R3-B-tests.txt), [evidence audit](logs/ESC-P02-B1-R3-B-evidence.txt), [final identity check](logs/ESC-P02-B1-R3-B-check.txt). The same two-thread trace assertion failed independently on accepted p01 and R3. Serial controls passed on both. The six Trail reports, partial checker coverage and downstream verification limits remain documented in the note.
