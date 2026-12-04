# Review log — phase 10B-P04 (Procedures, bindings and schedules)

## 10B-P04-D1-R1 — architecture gate, decision `10B-P04-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `456013ff20d32b8114e9d3454c2c2d4280d20eb9936ed98aa70f738a6faf3871`; coordination r7. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-D1-R1-N1`.
- Outcome: **changes requested.**

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-D1-F1` | actionable | medium | A template copy is classified by `template_origin` alone; an edited copy exports as the pristine template | open |
| `10B-P04-D1-F2` | actionable | medium | A binding's `resources` and `escalation` are in neither the format nor the omissions | open |
| `10B-P04-D1-F3` | actionable | low | `save_binding_on` lacks `selectable_version`'s broker exclusion and the run-as readiness check of `configure` | open |
| `10B-P04-D1-F4` | actionable | low | `Authority::RunAs` does not match `check_run_as`; a step has one authority | open |
| `10B-P04-D1-F5` | actionable | low | Plan-time role check differs from admission: need from `mode`, child bundles, holder bound | open |
| `10B-P04-D1-F6` | actionable | low | Schedule identity, one-offs and company-wide bindings undecided | open |
| `10B-P04-D1-F7` | actionable | low | A carried procedure overwrites an unpublished draft the digest does not cover; archived id; one unit per company | open |
| `10B-P04-D1-F8` | actionable | low | D1.1 narrows README design 4 without recording it for later phases | open |

## 10B-P04-D1-R2 — architecture-gate recheck, decision `10B-P04-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md reviewed at
  `b8232873…f34406` (pin mismatch, R2-F2); coordination r8 (notice `10B-C004` r1). Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-D1-R2-N1`.
- Outcome: **changes requested**, two low findings.
- Dispositions: `10B-P04-D1-F1`…`-F5`, `-F7`, `-F8` fixed; `-F6` fixed except the past one-off.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-D1-R2-F1` | actionable | low | A one-off schedule whose time has passed is created and fires; where `validate_write`'s checks live | open |
| `10B-P04-D1-R2-F2` | actionable | low | Pinned TASK.md hash does not match the file reviewed | open |

## 10B-P04-D1-R3 — architecture-gate recheck, decision `10B-P04-D1` r2 (r2.1–r2.9) (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `106279e8126a76363fb0a94d20c09bd16108039fd33d25c446029b6064f74575`; coordination r8. Note: [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-D1-R3-N1`.
- Outcome: **PASS for `10B-P04-D1` r2 (r2.1–r2.9).**
- Dispositions: `10B-P04-D1-R2-F1` fixed as a decision (also closes the rest of `-F6`); `-R2-F2` fixed.

## 10B-P04-B1-R1 — batch review, B1 desk bindings, role templates, role check (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `9d43762fb8dd6b2cb3778a2f600a5f670e3bfa2c28c5ed0a0a880f9d7029fd10`. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B1-R1-N1`. Findings:
  [agent-review-findings.md](agent-review-findings.md).
- Outcome: **changes requested**, two medium and four low findings.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-B1-R1-F1` | actionable | medium | A responder applied with stated `steps` reads back as edited; the same document is then refused and export drops it | open |
| `10B-P04-B1-R1-F2` | actionable | medium | Template copy authorized by the actor's creating department, not the desk's unit; preview mark differs from apply | open |
| `10B-P04-B1-R1-F3` | actionable | low | Plan digest names the acting person for a reviewed responder | open |
| `10B-P04-B1-R1-F4` | actionable | low | `republish_responder_on` saves and publishes a definition without `authorize_target_on(Definition)` | open |
| `10B-P04-B1-R1-F5` | actionable | low | D1.8 B1 checks claimed PASS but not exercised (admission harness, run_as default, version); manifest disagrees with TASK.md | open |
| `10B-P04-B1-R1-F6` | actionable | low | `update_binding` is 100 lines | open |
| `10B-P04-B1-R1-S1` | optional | — | run_as of a same-plan lead; responder trigger on export; unindexed record match; flaky-test wording | open |

## 10B-P04-B1-R2 — recheck of the B1 corrections (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `57b6dd5ff2339c714a3a3c9c958574ef1dc6c8df4ba201492e4bbf222865b77d`. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B1-R2-N1`.
- Outcome: **changes requested, narrowly** (one low finding).
- Dispositions: `10B-P04-B1-R1-F1`…`-F6` fixed; `-S1` accepted.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-B1-R2-F1` | actionable | low | Steps bounded at 3072 compact bytes, but the record's 4096 limit is on `jsonb` text; a dense document inside the bound fails apply on the check constraint | open |
| `10B-P04-B1-R2-S1` | optional | — | p03 timing test is load-sensitive; not a B1 regression; settle at p07 without raising the deadline | open |

## 10B-P04-B1-R3 — recheck of the `R2-F1` correction (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `632fda4885c1e8eac49ebc94a3681785b4ccfc65c5ca2a23f4dcb5dfa5315234`. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B1-R3-N1`.
- Outcome: **changes requested, narrowly** (one low finding).
- Dispositions: `10B-P04-B1-R2-F1` fixed for separators; `-R2-S1` left for p07.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-B1-R3-F1` | actionable | low | `jsonb` renders exponent numbers in full (`1e300` is 301 bytes), so the 1.5× reasoning behind the 2048 bound does not hold; check the rendered size at the write | open |

## 10B-P04-B1-R4 — recheck of the `R3-F1` correction (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `14d7f041ed79ed457fdf53b5e1e1d2fc97acbd5903e4357fda644ef57199319d`. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B1-R4-N1`.
- Outcome: **PASS for p04 B1 at this digest.** No open finding from rounds R1–R4.
- Dispositions: `10B-P04-B1-R3-F1` fixed.
- Carried: admission harness test (`R1-F5`) to B2; load-sensitive p03 timing test (`R2-S1`) to p07.

## 10B-P04-B2-R1 — batch review, B2 carried procedures, binding schedules, round trip (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `8dbbaf898afecddfb14f052f06b79bb3a1959f1f87933d9fd7af90784d9774d9`. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B2-R1-N1`. Findings:
  [agent-review-findings.md](agent-review-findings.md).
- Outcome: **changes requested**, two medium and three low findings.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P04-B2-F1` | actionable | medium | An unchanged carried procedure is compiled (without selections, memory refused) before it is compared; an export with such a procedure is refused in its own company | open |
| `10B-P04-B2-F2` | actionable | medium | A carried procedure cannot name an agent the same document creates (nor a child procedure); the spec's Outcome is unmet and the limit is recorded only in the phase records | open |
| `10B-P04-B2-F3` | actionable | low | `every` accepted up to `i64::MAX`; `first_run` panics adding it to the clock | open |
| `10B-P04-B2-F4` | actionable | low | Export fails whole when procedures exceed 64 or the document bound, where it exported before B2 | open |
| `10B-P04-B2-F5` | actionable | low | Functions and files over the length rules in this batch | open |
| `10B-P04-B2-S1` | optional | — | competing and archived tests show less than their names; preview-only notes | open |

## 10B-P04-B2-R2 — recheck of the B2 corrections (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`; coordination r9. Note:
  [agent-review-notes.md](agent-review-notes.md) entry `10B-P04-B2-R2-N1`.
- Outcome: **PASS for p04 B2 at this digest.** No new finding.
- Dispositions: `10B-P04-B2-F1`…`-F5` fixed (`apply_step` kept, reason accepted; `-F2` by design decision recorded
  in README decision 8 and notice `10B-C005` r1); `-S1` accepted.
- Carried to p07: the p03 timing test; `plan_tests.rs` size.
