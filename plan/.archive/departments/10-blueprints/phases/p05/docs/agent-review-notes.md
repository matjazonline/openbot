# 10B-P05 — reviewer notes

## `10B-P05-D1-R1-N1` — architecture gate, decision `10B-P05-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested, not controllable).
- Inputs: [logs/10B-P05-D1-R1-inputs.sha256](logs/10B-P05-D1-R1-inputs.sha256), 2 OK (TASK.md
  `57e982f9ca498c12b1b964a360e542e0ba3e31d4a3fc4571b9f74462f13f66da`, COORDINATION r10). HEAD `964626c3`. No p05
  code exists; this is a review of the recorded decisions against the spec and the code they rest on.
- Requirements used: `05-builder-agent-and-approval.md` (05A–05D, focused checks); README decisions and proposals
  (4 read for the "outside address grant"); COORDINATION notices C003 and C005; root and `src/` AGENTS.md.

### Verified against the code

- `decision_approvals.rs` in full: `approved`, `park` (returns `None` on no approval input, exhausted
  continuations, past deadline, an invocation already recorded, unresolved or non-admin reviewers), `approvers`
  (admin or owner only), `submit` (approve reopens; reject calls `fail`), `fail` (http, mcp, messaging families
  only; terminal), `record_choice`, `reopen_job`.
- `action_dispatch.rs` `local` and `authorize_on`: park before effect; marker, effect and receipt in one
  transaction; replay through `existing` and `saved_receipt`; the `WriteBound`.
- `lease.rs` bounds; the production lease; `persistence_bound.rs` timeouts.
- `actions/freeze.rs` and `dispatch.rs`: argument, schema and result bounds; the intent's idempotency key.
- `actions/authorization.rs`: binding OR current authority.
- `ProvisioningActionAuthority::lock_current`: run actor on `AnyUnit`, `approval_required: false`.
- `approval_accounts::action_on`: `Recorded` adds no account today.
- `begin_department_write`, `company_level_authority::lock_team`: what the prefix locks.
- `eligible_reviewer_row`; the event-kind CHECK; the receipts and intents CHECKs; the continuation limit.
- The format's public-access fields and `BuiltinName`; the authoring catalogue's built-ins.

### Not verified

- The trace's T2 site list, T4 run-unit convention, T8 reviewer resolution, T9 `AccountPrefix` internals, T10 to
  T12 (page, composer, library copy). D1.7 was read for consistency only; its costly parts are in B2 and can be
  rechecked there.
- How long a blueprint apply of a given size takes inside an action transaction; `F1` rests on the bounds and
  p03's timings, not on a measurement.
- Whether an agent publication refuses a provisioning built-in somewhere I did not look (`F7`).

### Outcome

**Changes requested for `10B-P05-D1` r1.** Medium: `10B-P05-D1-F1` (the apply inside a two-second action
transaction; stack budget), `10B-P05-D1-F2` (result and argument bounds). Low: `-F3` (agent-origin rules over the
plan; `third_parties`), `-F4` (the non-admin approver rule keyed on `apply_blueprint`), `-F5` (nothing checked
before parking), `-F6` (D1.5 details), `-F7` (granting the new tools). Optional: `-S1`. The approver-as-actor design,
the lock placement and the reopen-on-reject mechanism are sound as designs. Freshness at return: the two pinned
inputs and HEAD unchanged.

## `10B-P05-D1-R2-N1` — gate recheck, decision `10B-P05-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R2-inputs.sha256](logs/10B-P05-D1-R2-inputs.sha256), 2 OK (TASK.md
  `d5fdc87d077741f1177b89ddb4ce856bf8ce02b11f55452868b624a62ea39a96`, COORDINATION r10). HEAD `964626c3`.
- Rechecked by finding against the r2 section. New code read for D1.4a: `application/workflow/lease.rs` (the
  policy and its comment), `application/workflow/supervise.rs` (`supervise_io`, `next_heartbeat`),
  `adapters/persistence/workflow/lease.rs` (`renew_io`, `lock_fence`, `lock_scope`, `lock_lease_company_on`,
  `live_window`). Nothing else re-read; R1's "not verified" list stands.
- Not measured: how often a heartbeat lands in an apply; the argument is from the lock set and the bounds.

### Outcome

**Changes requested for `10B-P05-D1` r2.** Medium: `10B-P05-D1-R2-F1` (the 10 s bound is defeated by the worker's
own lease renewal; `10B-P05-D1-F1` stays open), `10B-P05-D1-R2-F2` (the same mechanism makes p03's 10 s hold stop
other running steps; needs a notice to p07). Low: `10B-P05-D1-R2-F3` (D1.8 must skip recorded invocations).
`F2`–`F7` and `S1` of R1 are closed. Freshness at return: the two pinned inputs and HEAD unchanged.

## `10B-P05-D1-R3-N1` — gate recheck, decision `10B-P05-D1` r3 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R3-inputs.sha256](logs/10B-P05-D1-R3-inputs.sha256), 3 OK (TASK.md
  `d7942a09976f139fe6438165a1840888f5b2284eb2e6506a0bb068bfad79c594`, COORDINATION r11, README). HEAD `964626c3`.
- Read: TASK.md "User decision" and "Gate r3"; notice `10B-C006`; README decision 9. Code:
  `blueprint_apply/mod.rs` (`apply`, `apply_on`, `run_on`), `company_level_authority.rs` `bound_statements_on`,
  `channel_edit.rs` `EditBudget`, `blueprint_apply/channels.rs:159`, `workflow/persistence_bound.rs` (`WriteBound`,
  `set_server_timeouts`). Tests: every use of `APPLY_DEADLINE` and `MAX_PLAN_OPERATIONS`, the 300-member tests.
- Not done: no test was run (timing figures are from p04's records); I did not trace which rows each step locks
  outside the company lock, only the bounds a step is allowed; agent publication's own timeout values not read.

### Outcome

**Changes requested for `10B-P05-D1` r3**: `10B-P05-D1-R3-F1` medium (a step's own lock and statement bounds let
the hold pass 2 s; needs a hard end), `10B-P05-D1-R3-F2` low (the p03 timing test fails at 1.5 s; 512 does not fit
the deadline), `10B-P05-D1-R3-S1` optional. `R2-F3` closed; `R2-F1` and `R2-F2` closed in direction, remainder in
`R3-F1`. Freshness at return: three pinned inputs and HEAD unchanged.

## `10B-P05-D1-R4-N1` — gate recheck, decision `10B-P05-D1` r4 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R4-inputs.sha256](logs/10B-P05-D1-R4-inputs.sha256), 3 OK (TASK.md
  `a71104b1855c0376d6125c748de6f7ae7a29be28db43db01cf2c04b2d9b201c0`, COORDINATION r12, README). HEAD `964626c3`.
- Read: TASK.md "Gate r4", notice `10B-C006` r2, README decision 9. No code re-read; r4 was checked against the
  evidence of R2 and R3. No test run.
- Carried to the B1 review: the list of every owner that sets timeouts with its cap; that a statement timeout at
  `H` inside an owner's nested savepoint still ends as a clean refusal; the measured cap; tests (a) and (b)
  actually holding to `H`; R1's unverified trace items (T2, T4, T8, T9, T10–T12).

### Outcome

**PASS for decision `10B-P05-D1` r4.** No open actionable finding from R1–R3. One optional entry,
`10B-P05-D1-R4-S1`. Freshness at return: three pinned inputs and HEAD unchanged.

## `10B-P05-D1-R5-N1` — gate recheck, decision `10B-P05-D1` r5 (2026-11-29/30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Interrupted once by a usage limit and
  resumed; inputs rechecked after.
- Inputs: [logs/10B-P05-D1-R5-inputs.sha256](logs/10B-P05-D1-R5-inputs.sha256), 3 OK (TASK.md
  `d855e718c0cc052229271008679fba0acb9974812f9050e09c8939f54629512a`, COORDINATION r13, README). HEAD `964626c3`.
- Read: TASK "Gate result and batch split", "B1 implementation progress", "Gate r5"; `10B-C006` r3;
  `logs/10B-P05-B1-measure-release.txt` (three runs; figures match the table: 2.0 ms, 5.3 to 6.2 ms, 33 to 41 ms
  per operation for the agent trio); the `Operation` kinds in `operation.rs` (28); `.github/workflows/ci.yml` step
  list; `scripts/lease-budget.sh` header; where `ProvisioningDeployment::new` is called.
- Not done: no test run; B1 source is being edited and was not reviewed (that is the batch review); I did not
  read each owner to confirm which kinds compile, only the list against the stated rule.

### Outcome

**PASS for decision `10B-P05-D1` r5**, with three low actionable findings to be shown at the B1 batch review
(`10B-P05-D1-R5-F1` suite limits unreachable in production, `-F2` hold tests serial and the renewal margin
measured, `-F3` the eight-agent figure put to the user) and one optional entry (`-S1`). Freshness at return:
three pinned inputs and HEAD unchanged.

## `10B-P05-D1-R6-N1` — gate recheck, decision `10B-P05-D1` r6 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R6-inputs.sha256](logs/10B-P05-D1-R6-inputs.sha256), 3 OK (TASK.md
  `e3404d511b914d7f9f3b81ffa17e59d6f3fc8232eb6e5220dfbc8dd3c8e10a74`, COORDINATION r14, hold log). HEAD `964626c3`.
- Read: TASK "Gate r6"; `logs/10B-P05-B1-hold-debug.txt` (4 tests pass; blocked step gave up at 1.899 s of a
  1.75 s end; renewal done at 1.763 s with 237 ms left); `10B-C006` r4 items 8 and 9. The working tree has no
  watchdog code yet (searched `blueprint_apply/` and the hold tests), so this is a review of the decision only.
- Reasoned, not tested: Postgres's handling of a cancel while idle in a transaction; sqlx's behaviour when a
  query future is dropped. No test run, no code of B1 reviewed.

### Outcome

**Changes requested for `10B-P05-D1` r6.** `10B-P05-D1-R6-F1` medium (a single cancel at `H` is discarded when
the backend is idle, which is where the time goes; simpler bound named: `timeout_at(H)` then an in-line cancel),
`-R6-F2` low (a dropped apply leaves an armed watchdog; only if the watchdog form is kept), `-R6-S1` optional.
Freshness at return: three pinned inputs and HEAD unchanged.

## `10B-P05-D1-R7-N1` — gate recheck, decision `10B-P05-D1` r7 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R7-inputs.sha256](logs/10B-P05-D1-R7-inputs.sha256), 5 OK (TASK.md `ec9b22f5…`,
  COORDINATION r14, hold log, two cost logs). HEAD `964626c3`.
- Read: TASK "Gate r7"; the two cost logs (figures match the table; the release runs are noisy, run 3 several
  times slower, and the gate test fails in them as expected under that load); sqlx-postgres 0.8.6
  `connection/mod.rs` (`wait_until_ready`, `ping`) and `transaction.rs` (`start_rollback`, the `Rollback` guard).
- Not done: no test run; B1 code not reviewed; sqlx's prepare path and read buffer under a dropped future were
  not read; Postgres's discard of a cancel while reading a command is from knowledge of its main loop, untested.

### Outcome

**PASS for decision `10B-P05-D1` r7**, with two low actionable findings due at the B1 batch review
(`10B-P05-D1-R7-F1` cancel until the connection answers, `-R7-F2` the budget after `H` and test (b)'s assertion)
and one optional entry (`-R7-S1`, including the answer on `SetUpOwnDesk`). Freshness at return: five pinned
inputs and HEAD unchanged.

## `10B-P05-B1-R1-N1` — batch review, B1 at gate r7 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Interrupted once by a usage limit;
  the findings had been written before it, this entry and the REVIEW row after. Digest, HEAD and inputs rechecked
  on resuming.
- Artifact: base `964626c3`, snapshot digest
  `84a231d6affdbc05e90c4fb432b3989daf00fd0d63f7c56d3bd43855874eec33` (recomputed, equal). Inputs:
  [logs/10B-P05-B1-R1-inputs.sha256](logs/10B-P05-B1-R1-inputs.sha256), 5 OK.
- Read in full: `blueprint_apply/hold.rs`, `blueprint_apply/record.rs`, `plan/cost.rs`, `plan/agent_rules.rs`,
  `scripts/blueprint-hold-budget.sh`. Read in the parts that changed: `blueprint_apply/mod.rs` (`apply`,
  `apply_on`, `planned_on`, `run_on`), `channels.rs:158-161` and `channel_edit.rs` (`EditBudget::within`,
  `update_channel_on`), `Operation::cost` and `MAX_PLAN_COST`, the budget check in `plan/mod.rs`,
  `archive_contents` in `blueprint_plan.rs`, `ApplyOrigin` and `AgentProposal` in the port, `HoldLimits` on
  `ProvisioningDeployment`, the migration's `blueprint_applications`, the hold, timing and renewal tests, the CI
  step and the `check.sh` gate, `10B-C006` items 10 to 13, TASK's change list, mapping and checks.
- Checked against callers: every construction of the hold limits and of `ApplyOrigin` (`application/blueprint/
  mod.rs:189` is the only production one, `Person`); the other timeout setters under `agent_publication/` and
  `agent_manifest/` are in entry points that open their own transaction or in run admission (`capture_on`), not
  in what a step calls, as TASK says.
- Run by me, own target directory, same database, 11 tests, all pass
  ([logs/10B-P05-B1-R1-reviewer-focused.txt](logs/10B-P05-B1-R1-reviewer-focused.txt)): the five
  `blueprint_plan_agent_rules_*`, `blueprint_plan_an_archive_costs_its_subtree`,
  `blueprint_plan_refuses_a_plan_over_the_cost_budget`, the two `blueprint_apply_origin_*`,
  `blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step`,
  `blueprint_preview_an_archive_costs_the_subtree_it_walks`.
- Not done: the serial hold gate (timed; the author's two runs are in the logs and I did not repeat them beside
  other sessions); the full suite, clippy, fmt, stack budget (author's logs only, not re-run); `preview.rs` and
  the page that shows the cost; the test files other than those named; whether each owner's weight class is
  right beyond the measurements recorded; the evidence manifest's contents (its hash is pinned, I did not
  re-validate it). Postgres's discard of a cancel at an idle backend remains reasoned, not tested.

### Outcome

**Changes requested**, four low actionable findings and one optional entry:
`10B-P05-B1-R1-F1` (an abandoned cancel can arrive late; tie it to the transaction), `-F2` (the hold gate passes
empty), `-F3` (`CreateUnit` with a selected lead and `ArchiveUnit` are not `self_change`), `-F4` (test (a) holds
1.5 s where (b) allows 1.69 s; (b2)'s stated check not built), `-S1` (notes for B2). Everything due from the
gate rounds is closed or reduced to these. Freshness at return: digest, HEAD and the five inputs unchanged.

## `10B-P05-B1-R2-N1` — correction recheck, B1 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`
  (recomputed, equal). Inputs: [logs/10B-P05-B1-R2-inputs.sha256](logs/10B-P05-B1-R2-inputs.sha256), 4 OK.
- Rechecked by finding: `hold.rs` (`Backend`, `cancel`, `after_end`, the new test), `agent_rules.rs`
  (`changes_selected`, `archives_own_unit`), `scripts/blueprint-hold-budget.sh`, `mod.rs` (the bounds restored
  after a success), the renewal test's hold, TASK "Corrections after `10B-P05-B1-R1`" and "Not proved", the gate
  log and its negative run.
- Run by me, 7 tests, all pass
  ([logs/10B-P05-B1-R2-reviewer-focused.txt](logs/10B-P05-B1-R2-reviewer-focused.txt)): the six
  `blueprint_plan_agent_rules_*` and `blueprint_apply_hold_a_late_cancel_spares_the_next_transaction`.
- Not done: the serial gate (author's log read: 4 passed, 12 timings), the full `blueprint_` set, fmt, clippy,
  stack budget; nothing outside the delta was re-read; the evidence manifest's contents not re-validated.

### Outcome

**PASS** for B1 at digest `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`. No actionable
finding open on B1. Optional: `10B-P05-B1-R2-S1`. Carried to B2: `10B-P05-D1-R5-F2` (agent-path tests in debug),
`10B-P05-D1-R7-F2` second half and `10B-P05-B1-R1-S1` (the action path's time after `H`, its bounds after
`apply_on`, `proposer_label`), and R1's unverified trace items. Carried to p07: release figures re-measured
alone; the `blueprint.hold_cancel_unavailable` count. Freshness at return: digest, HEAD and inputs unchanged.

## `10B-P05-B2-R1-N1` — batch review, B2 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `d77d3c2a4209b0e5c6863e03d8fcdaa9752f6dedde8ab4beda19bd3830515bac`
  (recomputed before and after, equal). Inputs: [logs/10B-P05-B2-R1-inputs.sha256](logs/10B-P05-B2-R1-inputs.sha256),
  4 OK. Evidence manifest validates: 4 PASS, 4 FAIL.
- Read: `workflow/provisioning_blueprint_tools.rs` (all but the middle of `available_on`), `action_dispatch.rs`
  `local`, the diffs of `decision_approvals.rs`, `approval_accounts.rs`, `decisions.rs` (submit gate in context),
  `agent_authority.rs` (in context), `agent_publication/tools.rs`, `action_account_hints.rs`,
  `persistence_bound.rs`, the two signature-only consumers; `Hold::within` and `ACTION_TAIL`;
  `application/workflow/provisioning.rs` `call_tool`; the migration diff (reopen guard, event-kind CHECK,
  escalation reasons, binding names); `begin_department_write` against the action path's locks; notice
  `10B-C007`; TASK "B2 implementation" in full.
- Trust boundaries, as read: approval comes from the trusted registration on both sides and a frozen flag that
  differs is refused; the effect needs an `approve` decision for the same invocation, argument and operation
  digests with a current member as submitter, else `blueprint.no_approver`; the approver's management of the
  target is rechecked under `lock_team`, and each owner rechecks; the target's place under the run's unit is
  rechecked by the plan under the lock; member approvers apply only to `Local`/`provisioning`/`apply_blueprint`,
  in `park` and in `submit_on` alike; a workflow-origin call has no proposer and is refused before parking.
- Run by me, shared target as asked, test DB `openbot_p10p05b2c_mac02_test`, 4 threads: 15 passed
  ([logs/10B-P05-B2-R1-reviewer-focused.txt](logs/10B-P05-B2-R1-reviewer-focused.txt)): the nine DB-backed
  `blueprint_tool_*`/`blueprint_approval_*`, the five unit tests, the extended audit-kind test.
- The FAIL classification: I agree as far as I checked. `doop_agent_current_preparation_reaches_ready_before_model_io`
  asserts 7 in a file with no diff from HEAD while the constant is elsewhere, so it is pre-existing. The author's
  two-thread rerun passes the escalation, provisioning-dispatch and history tests that failed in the 51-minute
  parallel run. I did not rerun the doop tests; two of them remain red in every unscaled run on record, and that
  is carried to p07 as unproven-green, not as proven-unrelated.
- Not done: full suite, clippy, fmt, stack budget (author's logs); `provisioning_blueprint.rs` result builders
  beyond the constants and the tests' names; `blueprint.rs` changes; `workflow_provisioning/mod.rs`,
  `workflow_http/mod.rs`, `infra/workflow.rs` composition; the test harness changes; the hint path's behaviour
  if an approval lands between the hint read and the locks (reasoned safe: the job reopens only after the
  approval commits).

### Outcome

**Changes requested**, two low actionable findings: `10B-P05-B2-R1-F1` (the action path's hold end has no test;
`ACTION_TAIL` unmeasured), `10B-P05-B2-R1-F2` (an apply that only waited commits `Deadline` and spends the
approval). Optional: `10B-P05-B2-R1-S1`. No trust-boundary defect found. Freshness at return: digest, HEAD and
inputs unchanged.

## `10B-P05-B2-R2-N1` — correction recheck, B2 (2026-11-30)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`
  (recomputed before and after, equal). Inputs: [logs/10B-P05-B2-R2-inputs.sha256](logs/10B-P05-B2-R2-inputs.sha256), 4 OK.
- Rechecked: `EffectWindow.locked` and where `local` sets it, `Hold::within`, the busy return in
  `apply_blueprint_on`, the gate script's required tests, TASK "Corrections after `10B-P05-B2-R1`", the serial
  gate log (5 passed, the action-path figure present).
- Run by me, load 6.7, 4 threads: `blueprint_tool_ blueprint_approval_`, 15 passed
  ([logs/10B-P05-B2-R2-reviewer-focused.txt](logs/10B-P05-B2-R2-reviewer-focused.txt)).
- Not done: the serial gate and the new serial test (author's log only); the new test's body and helpers
  (`runtime_with`, `frozen_call`, `applications`) not read; `10B-C007` r2 items 7 to 9 not compared line by line;
  the evidence manifest's contents not re-validated; full suite, clippy, fmt, stack budget from the author's logs.

### Outcome

**PASS** for B2 at digest `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`. No actionable
finding open. Optional: `10B-P05-B2-R2-S1`. Carried to p07: the doop tests without a green unscaled run, the
timing-sensitive p03 competing test, release and production-limit figures. Freshness at return: digest, HEAD and
inputs unchanged.

## `10B-P05-D1-R8-N1` — gate review, decision `10B-P05-D1` r8 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R8-inputs.sha256](logs/10B-P05-D1-R8-inputs.sha256), 2 OK (TASK.md `a7b206090a57b6c1b3e630f164a748f5c1573c940f4340d2c8c51c3dc14d0816`,
  COORDINATION). HEAD `964626c3`; source digest `976594aa…892f` recomputed, unchanged.
- Read: TASK "Gate r8" and D1.7 r1; spec 05C, 05D and focused checks. Code: `reviewer_resolution.rs:1-70`,
  `agent_manifest/roles.rs` (`load_facts_on`, `load_context_on`, `role_edges_on`, `finish_roles_on`),
  `application/workflow/roles.rs:120-182`, `role_binding.rs` `context_on`, the SQL function
  `workflow_target_departments`, callers of `provision_agent_workflow_on` and `create_company_agent_on`,
  `provisioning_builder.rs` `builder_on`, `workflow/provisioning.rs` `agent_write`,
  `AgentBuiltinTool::is_provisioning`, `is_builtin_provisioning_tool`.
- Not done: `compiler/roles.rs` and `publication/role_tests.rs` (the author's evidence for literals, taken as
  stated); how an admission refusal is shown to the sender; whether a company's root normally has a human lead;
  the decision page code; no test run.

### Outcome

**Changes requested for `10B-P05-D1` r8**: `10B-P05-D1-R8-F1` medium (an unresolved literal role refuses the
run at admission; r8 says the call answers `approval_unavailable`; needs the user), `-R8-F2` low (four focused
checks unplanned), `-R8-S1` optional. Freshness at return: inputs, HEAD and source digest unchanged.
- Correction to the freshness line above (`10B-P05-D1-R8-N1`): at return the source digest was
  `46b2b5be35f7df3c71632db15b5d60057e16cbfaed4c0b7eca7c0d22de1844b5`, not `976594aa…892f` as at the start. Two
  test files changed during the round (`workflow/agent_runtime_tests.rs`, `workflow/blueprint_tool_runtime_tests.rs`),
  not by me. The pinned inputs (TASK.md, COORDINATION) and HEAD are unchanged, and every file cited in the
  findings is older than the round, so the gate findings stand; the tree is no longer B2's accepted artifact.

## `10B-P05-D1-R9-N1` — gate recheck, decision `10B-P05-D1` r9 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: [logs/10B-P05-D1-R9-inputs.sha256](logs/10B-P05-D1-R9-inputs.sha256), 2 OK (TASK.md `dbbe5e856bf5d0c7705cf7006a89d232c6ca115cae2aa96a59bdc54f5cb75559`,
  COORDINATION). HEAD `964626c3`. The source tree is B3 work in progress; no artifact digest applies to a gate.
- Read: TASK "Gate r9"; `compiler/roles.rs:40-100`; `decision_approvals.rs` `park` (to the resolution) and
  `approvers_by`; `routes/workflows/bindings.rs` `configure_binding` (it passes the params to the binding
  command, whose doc says it validates them; I did not read the command itself).
- Not done: the binding command's validation against `parameter_schema` (taken from the doc comment and the
  author); the three tests named as written (not read, not run); the stand-in tests' bodies; no test run.

### Outcome

**PASS for decision `10B-P05-D1` r9.** No actionable finding. Optional: `10B-P05-D1-R9-S1`. Due at the B3
batch review: that the binding command rejects an `approvers` value outside the schema, and the list of writers
of an agent's direct binding. Freshness at return: inputs and HEAD unchanged.

## `10B-P05-B3-R1-N1` — batch review, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `c4858512b95f675a70c48650c8d430e0d0700ab197a274b41da7b1df123c5e14`
  (recomputed before and after). Inputs: [logs/10B-P05-B3-R1-inputs.sha256](logs/10B-P05-B3-R1-inputs.sha256), 4 OK.
- Read: TASK "B3 implementation" in full; `review_on` and the `review` entry in
  `provisioning_blueprint_tools.rs`; `routes/workflows/decisions.rs` `review` and its callers' shape;
  `provisioning_blueprint_review.rs` `review` (the loop, `detail`, sizes); `binding/mod.rs:45-62`.
- Run by me, shared target, 4 threads: 56 passed
  ([logs/10B-P05-B3-R1-reviewer-focused.txt](logs/10B-P05-B3-R1-reviewer-focused.txt)): `blueprint_review_`,
  `blueprint_plan_` (page and plan tests), the composer test, `library_builder_copy*`, the approver-gone test.
- Not done, and so not covered by this review: `agent_workflow.rs` and its schema text, `provisioning_native.rs`
  and `company_agent.rs` changes (`holds_an_approved_builtin`, `provision_binding_on`), the Builder's prompt in
  `builtin_agent_library.rs`, the page renderer and `forms.rs`, `archived_agents_on`, `infra/workflow/services.rs`,
  `10B-C007` r3 items 10 to 13 against the code, the desk and room binding writers of the trace, the evidence
  manifest's contents; full suite, clippy, fmt, stack budget, serial gate (author's logs).

### Outcome

**Changes requested**, two low actionable findings: `10B-P05-B3-R1-F1` (live state shown to a reviewer who does
not manage the unit), `10B-P05-B3-R1-F2` (no test of the route's gate or of the omitted path). Optional:
`10B-P05-B3-R1-S1`. The coverage above is partial; the unread files are named so the coordinator can decide
whether a second pass is wanted before phase acceptance. Freshness at return: digest, HEAD and inputs unchanged.

## `10B-P05-B3-R2-N1` — correction recheck and second pass, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Interrupted once by a usage limit and
  resumed; digest and inputs rechecked after.
- Artifact: base `964626c3`, digest `3234c6079575229b5e4967a092777bb1a60ded2f375ce9348cb0e095ebfd3986`
  (recomputed before and after). Inputs: [logs/10B-P05-B3-R2-inputs.sha256](logs/10B-P05-B3-R2-inputs.sha256), 4 OK.
- Recheck: `review` and `group` in `provisioning_blueprint_review.rs`; `shows_blueprint_review`; TASK
  "Corrections after `10B-P05-B3-R1`".
- Second pass, read as diffs against HEAD: `templates/agent_workflow.rs` (`approving`, `approve_calls`,
  `with_approvers`, `with_parameter`); `workflow/provisioning_native.rs` (`composed_source`, `reply_params_on`,
  `person_principal_on`, the `approvers` default); `company_agent.rs` (`holds_an_approved_builtin`) and, against
  it, `blueprint_apply/agents.rs` `create`; the Builder's prompt and grant list; the page's `blueprint_plan`
  (to the operation list), `pretty` (escapes), the disabled button in `forms.rs`; `archived_agents_on`;
  `infra/workflow/services.rs` `blueprint_review`; `10B-C007` r4 items 10 to 13 against the code (10 and 11
  contradicted by `-R2-F1`; 12 and 13 agree with what I read).
- Run by me, shared target, 4 threads: 60 passed
  ([logs/10B-P05-B3-R2-reviewer-focused.txt](logs/10B-P05-B3-R2-reviewer-focused.txt)): `blueprint_review_`,
  `blueprint_plan_`, the composer test, `library_builder_copy*`, `builtin_agent_library`.
- Not done: the bodies of `library_builder_copy_parks…` and the `agent_api_tests` case (run, not read line by
  line); the rest of `blueprint_plan` after the operation list; the onboarding path's write (whether its
  `tool_bindings` are set at creation, as the library copy's are); full suite, clippy, fmt, stack budget, serial
  gate (author's logs); evidence manifest contents.

### Outcome

**Changes requested**, one low actionable finding: `10B-P05-B3-R2-F1` (a blueprint-created agent holding
`apply_blueprint` is not approving; r9 and C007 say it is). `10B-P05-B3-R1-F1`, `-F2` fixed, `-S1` taken.
Optional: `10B-P05-B3-R2-S1`. With this pass B3's changed files have been read except as listed. Freshness at
return: digest, HEAD and inputs unchanged.

## `10B-P05-B3-R3-N1` — correction recheck, B3 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4`
  (recomputed before and after). Inputs: [logs/10B-P05-B3-R3-inputs.sha256](logs/10B-P05-B3-R3-inputs.sha256), 4 OK.
- Rechecked: the refusal's source (`agent_authoring/choices.rs:40`), the new test's body, the doc comment in
  `company_agent.rs`, `10B-C007` r5 items 10 and 11, that the three files of the reverted attempt carry no B3-R3
  diff (`git diff --stat` empty for them against HEAD apart from earlier phases' accepted changes was not
  separated; I checked only that the stat printed nothing).
- Run by me: `blueprint_apply_by_a_person_cannot_grant…`, `builtin_agent_library`, `library_builder_copy*`
  ([logs/10B-P05-B3-R3-reviewer-focused.txt](logs/10B-P05-B3-R3-reviewer-focused.txt)); result in the log.
- Not done: the prompt's new wording read only through the passing prompt test; TASK "Corrections after
  `10B-P05-B3-R2`" not read line by line; full suite, clippy, fmt (author's logs); evidence manifest contents.

### Outcome

**PASS** for B3 at digest `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4`. No actionable
finding open on B3. Optional and carried to p07: `10B-P05-B3-R3-S1`. Freshness at return: digest, HEAD and
inputs unchanged.

## `10B-P05-PH-R1-N1` — phase combined check, p05 (2026-12-01)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Interrupted once by a usage limit and
  resumed.
- Artifact: base `964626c3`, digest `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`
  (recomputed at start and at return). No pinned-inputs file was named for this round; none checked.
- Point 1, cross-batch. The page's read path takes no row lock (no `FOR …` clause in the three plan and export
  read files; `begin_http`, rolled back), so it does not meet B1's hold or an approved apply. B3's approving
  workflow gives B2's `park` what it already reads: `approval` on the step's frozen inputs with selectors from
  `/params/approvers`; the library-copy test (run by me at B3-R2 and B3-R3) goes through park, approve and the
  apply as the copier. A blueprint cannot write an agent's direct binding (blueprint bindings are desk bindings),
  so B1's agent rules need no rule for `approvers`. B2's member-approver predicate and B3's page use the same
  `approves_as_actor`.
- Point 2, coordination. `10B-C007` r6: header and items 1 to 3 read now; items 4 to 13 were checked against
  code in the B2 and B3 rounds; items 14 and 15 are my `B3-R3-S1` carried forward. `10B-C006`: implemented in B1
  as reviewed. `10B-C001` to `C005` set to satisfied: I did not recheck them item by item in this round; their
  substance (documents through the p01 types, origin and refusal codes, carried procedures) was exercised in the
  B1 and B2 reviews, and I found nothing against them.
- Point 3: see `10B-P05-PH-R1-S1`.
- Not done: no test run this round; the combined-run logs not read beyond TASK's summary; C001 to C005 not
  rechecked line by line; TASK "B3 acceptance" not read.

### Outcome

**PASS** for phase p05's combined check at digest
`e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`. Optional: `10B-P05-PH-R1-S1`. Open for p07
from this phase: the timing-sensitive tests (the two doop tests, p03's competing holder test, the
`provisioning_dispatch_tests` pair), release and production-limit figures, the preview/apply mismatch on a new
provisioning grant, the `blueprint.hold_cancel_unavailable` count.
