# Plan 10 p07 — reviewer notes

## 10B-P07-B1-R1-N1 — Batch B1 (07A journeys and regressions), 2026-12-01

- Digest `4d9712fc0cd1d0e7904c2c6463de29b19f4f2b140bbdab325170f56411022753`, HEAD `964626c3`, five pinned inputs OK.
- Requirements read: 07A items 1 to 7; COORDINATION 10B-C007 item 16; TASK "B1 progress" as a claim.
- Read in full: `plan/agent_rules.rs` and its call site in `plan/mod.rs`; `workflow/blueprint_journey_tests.rs`;
  journey 3 in `blueprint_journey_documents_tests.rs`, the other document journeys by their assertions.
- Item 15 decision: `check_person` uses the same `grants_provisioning` as the agent rule, and the tool set
  (`is_provisioning`, six tools) is the one the agent save refuses to add, so plan now refuses what apply
  already refused; keeping a held tool plans nothing.
- Journey 5 and item 6 mapping: every named test exists (14 checked by name). Bodies were not re-read; they
  were reviewed in p03 and p05.
- Deviations: second desk in journey 1, the admin not named in journey 3 (root membership is not written),
  hold timing tests not exercised until B2's serial gate: all three accepted as recorded.
- Ran at load about 7 to 12: `blueprint_journey_ blueprint_plan_agent_rules_ blueprint_apply_by_a_person`,
  12 passed (`logs/10B-P07-B1-R1-reviewer-focused.txt`).
- Not covered: the helper split in `blueprint_tests.rs`; the docs changes beyond locating them; the
  concurrency and regression suites (author's logs only); fmt and clippy (author's logs only).
- Outcome: **changes requested** (one low finding). Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.

## 10B-P07-B1-R2-N1 — Recheck of B1 corrections (2026-12-01)

- Digest `fed9f58528bea091f1906c88e50cb314f0c52d2c82a1963c9ed65da07126b44a`, HEAD `964626c3`, five pinned inputs OK.
- Read: the changed `grants_provisioning`, the one-row assertion in journey 1, the list-agents log by test name.
- Ran at load about 8 to 11: `blueprint_plan_agent_rules_ blueprint_journey_build blueprint_apply_by_a_person`,
  9 passed, including the new alias test and journey 1 (`logs/10B-P07-B1-R2-reviewer-focused.txt`).
- Not covered: apply's `assignments` in `blueprint_apply/agents.rs` was not re-read; the new test's body; fmt.
- Outcome: **PASS**. No new findings. Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.

## 10B-P07-B2-R1-N1 — Batch B2 (07B final gate) and the phase result, 2026-12-02

- Digest `6db7345990e3235f30d5306af80adb963488c47ad09deb753a9eecfea075b3e4`, HEAD `964626c3`, six pinned inputs OK.
- Requirements read: 07B items 1 to 6 and the completion record; TASK "B2 progress" as a claim.
- Guard fix: correct. `rendered_markup_carries_no_inline_javascript` is unchanged; the two hostile inputs are
  built with `concat!("<script>", …)`, which is the guard's own convention and yields the same string at run
  time, so the escape tests still test the same input.
- Triage checked: the Doop test file is unchanged and expects 7 while `PREPARED_AGENT_VERSION` is 9 at HEAD
  (plan 10's edit to `workflow/agent.rs` does not touch it); the nine stable-clippy offenders are in eight files,
  all unmodified; the gate summary in the check log matches TASK's table; the stack-budget rerun shows 5563
  passed, 1 failed (the Doop test), no overflow; the hold-budget rerun shows 5 passed; the release log holds
  three runs with Removals at 0.94 to 1.00 s. The focused fix log is red only because it includes the Doop test
  by name, as the evidence manifest says.
- Ran: transport boundary gate with ripgrep on PATH, both scripts pass; `cargo +1.95.0 fmt --all -- --check`
  passes on the artifact; the eight plan paths occur once each in `src/main.rs`.
- Not covered: I did not rerun `scripts/check.sh`, the suite, the hold budget or the release measurement; the
  default-stack suite was not rerun by anyone after the guard fix (the 2 MiB rerun is the same suite); the CI
  step comparison, link log and `trail build` log were not opened; no browser check of the department page.
- Outcome: **changes requested** (one low finding on the record's accuracy). Model as run: Fable 5.2
  (`claude-fable-5-2`), low effort.

## 10B-P07-B2-R2-N1 — Recheck of B2 corrections (2026-12-02)

- Digest `3a2f2ada0b0f2301c410ecf7e9894fa6f11f6222186e7b4372f40f8975fe45d0`, HEAD `964626c3`, six pinned inputs OK.
- Records-only delta. Read the changed triage rows in TASK, the two completion-record rows, and the result
  lines of the transport-boundary and memory-gate logs. Nothing rerun by me this round.
- Not covered: the full memory log beyond its result lines; COORDINATION's p07 responses, which are set at
  acceptance.
- Outcome: **PASS**. No new findings. Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.
