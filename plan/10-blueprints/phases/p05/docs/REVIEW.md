# 10B-P05 — review record

Reviewer B's rounds for plan 10 phase p05. Notes: [agent-review-notes.md](agent-review-notes.md). Findings:
[agent-review-findings.md](agent-review-findings.md).

## 10B-P05-D1-R1 — architecture gate, decision `10B-P05-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `57e982f9ca498c12b1b964a360e542e0ba3e31d4a3fc4571b9f74462f13f66da`; coordination r10. Note entry
  `10B-P05-D1-R1-N1`.
- Outcome: **changes requested**, two medium and five low findings.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-F1` | actionable | medium | `apply_on` inside the action transaction has 2 s (attempt bound), against a 10 s apply; approved proposals of ordinary size cannot commit; stack budget missing from the checks | open |
| `10B-P05-D1-F2` | actionable | medium | D1.6's 262,144-byte result exceeds the action result bound (65,536); arguments are bounded the same, so agent documents are under 64 KiB; `document`'s form undecided | open |
| `10B-P05-D1-F3` | actionable | low | Agent-origin rules stated over the document, not the plan; `third_parties` and `allowlist` not named | open |
| `10B-P05-D1-F4` | actionable | low | Non-admin approvers admitted for "a provisioning action"; key it on `apply_blueprint` | open |
| `10B-P05-D1-F5` | actionable | low | Nothing is validated before parking; any run, including mail-origin, can ask reviewers about a document that cannot apply | open |
| `10B-P05-D1-F6` | actionable | low | D1.5: audit kind not in the CHECK as written; identical re-proposal returns the saved rejection; exhaustion indistinguishable; receipt schema | open |
| `10B-P05-D1-F7` | actionable | low | A document can grant the new built-ins; undecided for agent origin; format v1 gains names | open |
| `10B-P05-D1-S1` | optional | — | trust-check wording; `run_as` on the page; command key; unverified run-unit convention | open |

## 10B-P05-D1-R2 — gate recheck, decision `10B-P05-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `d5fdc87d077741f1177b89ddb4ce856bf8ce02b11f55452868b624a62ea39a96`; coordination r10. Note entry
  `10B-P05-D1-R2-N1`.
- Outcome: **changes requested**, two medium and one low finding.
- Dispositions: `10B-P05-D1-F2`…`-F7`, `-S1` fixed; `-F1` open (see `-R2-F1`).

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R2-F1` | actionable | medium | A 10 s action transaction holds the company, run and job rows its own 2 s lease renewal needs; a failed renewal stops the handler and aborts the apply | open |
| `10B-P05-D1-R2-F2` | actionable | medium | Same mechanism in the accepted p03 apply: a company-row hold over ~2 s stops the company's running steps; record for p07 and decide | open |
| `10B-P05-D1-R2-F3` | actionable | low | D1.8's pre-check must not run for an invocation with a decision or dispatch, or replays lose the saved receipt | open |

## 10B-P05-D1-R3 — gate recheck, decision `10B-P05-D1` r3 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `d7942a09976f139fe6438165a1840888f5b2284eb2e6506a0bb068bfad79c594`; coordination r11. Note entry
  `10B-P05-D1-R3-N1`.
- Outcome: **changes requested**, one medium, one low, one optional.
- Dispositions: `10B-P05-D1-R2-F3` fixed; `-R2-F1`, `-R2-F2` fixed in direction (remainder `-R3-F1`).

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R3-F1` | actionable | medium | The deadline is checked between steps, but a step may wait 1 s on a lock (2 s for a channel) or 5 s on a statement, so the hold is not bounded under the renewal's 2 s | open |
| `10B-P05-D1-R3-F2` | actionable | low | The 300-member timing test cannot pass at 1.5 s under suite load; 512 operations need about 2.2 s at best | open |
| `10B-P05-D1-R3-S1` | optional | - | Queued company writers ahead of a renewal; a deadline refusal spends the approval | open |

## 10B-P05-D1-R4 — gate recheck, decision `10B-P05-D1` r4 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `a71104b1855c0376d6125c748de6f7ae7a29be28db43db01cf2c04b2d9b201c0`; coordination r12. Note entry
  `10B-P05-D1-R4-N1`.
- Outcome: **PASS** for r4. `10B-P05-D1-F1`…`-F7`, `-R2-F1`…`-F3`, `-R3-F1`, `-R3-F2` closed at the gate.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R4-S1` | optional | - | B1 points: timing test must not require success under parallel load; test (a) serial; return if the measured cap is below about 64; replace 512 in `10B-C006` | open (optional) |

## 10B-P05-D1-R5 — gate recheck, decision `10B-P05-D1` r5 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `d855e718c0cc052229271008679fba0acb9974812f9050e09c8939f54629512a`; coordination r13. Note entry
  `10B-P05-D1-R5-N1`.
- Outcome: **PASS** for r5; three low findings carried to the B1 batch review.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R5-F1` | actionable | low | `HoldLimits::SUITE` only under `cfg(test)`; production constructions cannot pass it | open, due at B1 review |
| `10B-P05-D1-R5-F2` | actionable | low | Hold tests (a), (b) serial; measure the renewal's margin after `H` (lease-budget records 310 ms of renew work against 250 ms left); B2 agent-path tests in debug | open, due at B1 review |
| `10B-P05-D1-R5-F3` | actionable | low | The user chose at 512 operations; the result is about 8 agents per apply; confirm, and record compile-outside-the-hold as the lever | open, due at B1 review |
| `10B-P05-D1-R5-S1` | optional | - | Unmeasured weight-20 kinds and `ArchiveUnit`; release CI step cost and a debug alternative; wording | open (optional) |

## 10B-P05-D1-R6 — gate recheck, decision `10B-P05-D1` r6 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `e3404d511b914d7f9f3b81ffa17e59d6f3fc8232eb6e5220dfbc8dd3c8e10a74`; coordination r14. Note entry
  `10B-P05-D1-R6-N1`.
- Outcome: **changes requested**, one medium, one low, one optional. `-R5-F1`, `-R5-F3` taken; `-R5-F2` debug
  figure recorded, release figure due with B1.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R6-F1` | actionable | medium | A single cancel at `H` is discarded while the backend is idle (compiling), and the step's later statements then run past `H`; simpler: `timeout_at(H)` and an in-line cancel | open |
| `10B-P05-D1-R6-F2` | actionable | low | A dropped apply leaves the watchdog armed; its cancel reaches the connection's next user (watchdog form only) | open |
| `10B-P05-D1-R6-S1` | optional | - | Fail-closed reasoning; cancel connection from the same pool; role and proxy assumptions | open (optional) |

## 10B-P05-D1-R7 — gate recheck, decision `10B-P05-D1` r7 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `ec9b22f5…` (pinned); coordination r14. Note entry `10B-P05-D1-R7-N1`.
- Outcome: **PASS** for r7; two low findings carried to the B1 batch review. `-R6-F1`, `-R6-F2` closed.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R7-F1` | actionable | low | A single cancel can miss a statement still unflushed or not yet begun; settle as cancel plus bounded `ping`, repeated | open, due at B1 review |
| `10B-P05-D1-R7-F2` | actionable | low | Cancel, settle and rollback after `H` must fit the renewal's margin; test (b)'s `released < 2 s` leaves the renewal nothing; action-path budget for B2 | open, due at B1 review |
| `10B-P05-D1-R7-S1` | optional | - | `SetUpOwnDesk` to about 12; descendant units in the archive surcharge; other company-row holders; reuse test with a fresh statement | open (optional) |

## 10B-P05-B1-R1 — batch review, B1 at gate r7 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `84a231d6affdbc05e90c4fb432b3989daf00fd0d63f7c56d3bd43855874eec33`. Note entry `10B-P05-B1-R1-N1`.
- Outcome: **changes requested**, four low findings. `10B-P05-D1-R5-F1`, `-R5-F2` (B1 half), `-R7-F1`, `-R7-F2`
  fixed; `-R5-S1`, `-R7-S1` taken.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B1-R1-F1` | actionable | low | A cancel abandoned at its 50 ms bound can be delivered later to the same pid in another statement or request; condition it on the transaction's start | open |
| `10B-P05-B1-R1-F2` | actionable | low | `blueprint-hold-budget.sh` passes with zero tests or skipped tests; check its own output | open |
| `10B-P05-B1-R1-F3` | actionable | low | `CreateUnit` with a selected agent as lead, and `ArchiveUnit` of the run's unit, are not `blueprint.self_change` | open |
| `10B-P05-B1-R1-F4` | actionable | low | Test (a) holds to 1.5 s while (b), (b2) allow 1.69 s; (b2) does not check "no statement after `H`" | open |
| `10B-P05-B1-R1-S1` | optional | - | For B2: timeouts kept after the savepoint's release; `proposer_label` bound; time after `H` on the action path | open (optional) |

## 10B-P05-B1-R2 — correction recheck, B1 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`. Note entry `10B-P05-B1-R2-N1`.
- Outcome: **PASS**. `10B-P05-B1-R1-F1`…`-F4` fixed; `-S1` taken in part, rest carried to B2.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B1-R2-S1` | optional | - | Say why a child unit's archive holding a selected agent is accepted; late-cancel test's 50 ms bound in the parallel suite | open (optional) |

## 10B-P05-B2-R1 — batch review, B2 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `d77d3c2a4209b0e5c6863e03d8fcdaa9752f6dedde8ab4beda19bd3830515bac`. Note entry `10B-P05-B2-R1-N1`.
- Outcome: **changes requested**, two low findings; no trust-boundary defect found.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B2-R1-F1` | actionable | low | The hold's end on the action path (stop, bound reset, `Deadline` receipt, commit inside `ACTION_TAIL`, row release) is never run by a test | open |
| `10B-P05-B2-R1-F2` | actionable | low | An approved apply that used its hold waiting for locks commits `Deadline` and spends the approval; return busy before the first step | open |
| `10B-P05-B2-R1-S1` | optional | - | Pre-check result has no receipt; reject at the continuation limit; READ COMMITTED and two result codes for `10B-C007` | open (optional) |

## 10B-P05-B2-R2 — correction recheck, B2 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`. Note entry `10B-P05-B2-R2-N1`.
- Outcome: **PASS**. `10B-P05-B2-R1-F1`, `-F2` fixed; `-S1` taken.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B2-R2-S1` | optional | - | Production-limit action-path figure inferred; gate load-sensitive; one more timing-sensitive p03 test for p07 | open (optional) |

## 10B-P05-D1-R8 — gate review, decision `10B-P05-D1` r8 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `a7b206090a57b6c1b3e630f164a748f5c1573c940f4340d2c8c51c3dc14d0816`. Note entry `10B-P05-D1-R8-N1`.
- Outcome: **changes requested**, one medium, one low, one optional.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R8-F1` | actionable | medium | A literal role with no human holder, an unplaced or doubly placed agent, or a sponsor without one decider refuses the whole run at admission; r8 promises `approval_unavailable` on the call | open |
| `10B-P05-D1-R8-F2` | actionable | low | Spec focused checks not planned: mail-origin and child run matrix, stale after approval, worker lost after approval, agent-origin rules through the tool | open |
| `10B-P05-D1-R8-S1` | optional | - | Callers confirmed; `create_agent` cannot grant the tools; C007 notes; page plan bounds and origin | open (optional) |

## 10B-P05-D1-R9 — gate recheck, decision `10B-P05-D1` r9 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. HEAD `964626c3`; TASK.md
  `dbbe5e856bf5d0c7705cf7006a89d232c6ca115cae2aa96a59bdc54f5cb75559`. Note entry `10B-P05-D1-R9-N1`.
- Outcome: **PASS** for r9. `10B-P05-D1-R8-F1`, `-F2` closed at the gate; `-S1` taken.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-D1-R9-S1` | optional | - | One ineligible approver disables the list; other writers of the direct binding must keep `approvers`; membership checked only at park; onboarding's default approver | open (optional) |

## 10B-P05-B3-R1 — batch review, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `c4858512b95f675a70c48650c8d430e0d0700ab197a274b41da7b1df123c5e14`. Note entry `10B-P05-B3-R1-N1`.
- Outcome: **changes requested**, two low findings; coverage partial (see the note).

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B3-R1-F1` | actionable | low | The page's plan skips the management check and shows `from` values and affected agents to a listed reviewer who does not manage the unit | open |
| `10B-P05-B3-R1-F2` | actionable | low | No test of the route's gate (restricted viewer, settled decision) or of the `omitted` path that disables Approve | open |
| `10B-P05-B3-R1-S1` | optional | - | One predicate for the proposal; disabled button is advisory; page reads per view | open (optional) |

## 10B-P05-B3-R2 — correction recheck and second pass, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `3234c6079575229b5e4967a092777bb1a60ded2f375ce9348cb0e095ebfd3986`. Note entry `10B-P05-B3-R2-N1`.
- Outcome: **changes requested**, one low finding from the second pass. `10B-P05-B3-R1-F1`, `-F2` fixed.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B3-R2-F1` | actionable | low | A blueprint creates agents with no tools and grants them afterwards, so `holds_an_approved_builtin` is false: such an agent is never approving, against r9 item 2 and C007 items 10 and 11 | open |
| `10B-P05-B3-R2-S1` | optional | - | Prompt wording on `too_large`; small second-pass notes | open (optional) |

## 10B-P05-B3-R3 — correction recheck, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4`. Note entry `10B-P05-B3-R3-N1`.
- Outcome: **PASS**. `10B-P05-B3-R2-F1` resolved as a record correction backed by a test; `-R2-S1` taken in part.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-B3-R3-S1` | optional | - | Preview accepts a new provisioning grant that apply refuses (p07); a Builder unit's export is not portable; C007 item 11 wording | open (optional, p07) |

## 10B-P05-PH-R1 — phase p05 combined check (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Base `964626c3`; digest
  `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`. Note entry `10B-P05-PH-R1-N1`.
- Outcome: **PASS**. No actionable finding.

| ID | Kind | Severity | Summary | Status |
| --- | --- | --- | --- | --- |
| `10B-P05-PH-R1-S1` | optional | - | The flaky builder test: no B3 cause seen, baseline at base under load for p07; the page's read takes no locks | open (optional, p07) |
