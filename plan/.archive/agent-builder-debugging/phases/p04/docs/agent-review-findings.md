# Phase p04 — Durable Reviewer Findings

## ABD-P04-B1-F1

- **ID and context**:
  - Finding ID: `ABD-P04-B1-F1`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Task record: [TASK.md](TASK.md)
  - Review record: [REVIEW.md](REVIEW.md)
  - Review-round note ID: `ABD-P04-B1-R1` ([agent-review-notes.md](agent-review-notes.md))
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Classification**: Actionable defect | Severity: **Critical** | Category: Correctness / Database constraint regression
- **Evidence**:
  - Files / lines:
    - `src/adapters/persistence/workflow/run_failure_note.rs:204-213`
    - `src/adapters/persistence/workflow/escalations.rs:106`
    - `migrations/20260817000000_init_schema.sql:19653-19667` (`check_private_agent_notice_message` / `private_agent_notice_message_guard`)
  - Observed vs required:
    - `run_failure_note::file_on` inserts the failure note via `MessageWrite::internal(facts.thread_id, MessageAuthorWrite::Platform, ..., MessageDirection::Inbound, MessageRole::System, ...)`.
    - On any direct thread targeting a private agent (`workflow_runs.principal_id IS NOT NULL`, `channel_id IS NULL`, `thread_id IS NOT NULL`, `target.kind = 'agent' AND NOT target.open_to_public`), inserting a `thread_messages` row whose message has `author.kind = 'system'` and `message.direction = 'inbound'` without a `workflow_escalation_agent_receipts` row trips the deferred `AFTER INSERT ON public.thread_messages` constraint trigger `private_agent_notice_message_guard`, raising `ERRCODE '23514': private direct system ingress requires its authenticated notice receipt`.
    - Required: Failing a root run attached to a thread (including private-agent direct threads and escalation-handling threads) must commit cleanly and leave one `system_event` failure note without violating database ingress guards.
  - Impact: Every failure transition on a private-agent direct thread (both ordinary user threads with private agents and escalation-handling runs) rolls back at `COMMIT`, preventing runs from transitioning to `failed` and breaking existing escalation handling.
  - Reproduction / log: Reproduced live in reviewer focused DB test run ([logs/p04-b1-r1-reviewer-focused.txt](logs/p04-b1-r1-reviewer-focused.txt)):
    - Existing test `adapters::persistence::workflow::tests::admission_tests::role_snapshot_tests::reviewer_tests::escalation_recipients::agent_notices::binding_tests::terminal_tests::workflow_escalation_agent_competing_terminal_owners_fail_original_recipient_without_recursion` panicked at `src/adapters/persistence/workflow/escalation_agent_terminal_tests.rs:132:23` with `Database("error returned from database: private direct system ingress requires its authenticated notice receipt")`.
    - Missing verification: `run_failure_note_tests.rs` only exercised desk threads (`channel_id IS NOT NULL`), never a direct thread to a private agent (`principal_id IS NOT NULL`, `open_to_public = false`), and the author's focused test filter (`run_failure_note_ workflow::recovery`) did not run `workflow_escalation_agent_` or persistence `recovery_tests`.
  - Note on direction: A platform failure note is a status/system event emitted in response to a run failing, not inbound system ingress to an agent (check `MessageDirection::Outbound` vs `Inbound` — also inspect `ThreadMessageView::is_agent` in `src/domain/entities/message_view.rs:124` and `mailbox.rs:2843` — and verify no unintended trigger or UI regressions).
- **Instruction lesson**:
  - Observation: Violated `src/AGENTS.md` ("Prove 'every' by searching, not by following one path") and `references/verification-contracts.md` ("Follow producers, consumers, wrappers and equivalent surfaces"): `insert_message_on` triggers on `thread_messages` (`private_agent_notice_message_guard`) were not checked across all thread association variants (desk vs room vs direct private-agent thread), and focused checks omitted existing persistence escalation/recovery tests.
  - Candidate improvement (scope: `src/adapters/persistence/AGENTS.md`): When adding a new `insert_message_on` writer on `thread_messages`, check all `AFTER INSERT ON thread_messages` triggers in `migrations/20260817000000_init_schema.sql` and test both desk threads and private-agent direct threads.
- **Resolution history**:
  - `2026-12-14`: **Open** (identified in `ABD-P04-B1-R1` against digest `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`).
  - `2026-12-14`: **Fixed** (verified in `ABD-P04-B1-R2` against digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`): `run_failure_note::file_on` now writes `MessageDirection::Outbound` (`src/adapters/persistence/workflow/run_failure_note.rs:173-185`), preserving `private_agent_notice_message_guard` without tripping on private-agent direct threads. Verified live in reviewer recheck ([logs/p04-b1-r2-reviewer-recheck.txt](logs/p04-b1-r2-reviewer-recheck.txt)) and author's widened suite ([logs/p04-b1-r2-lib-tests.txt](logs/p04-b1-r2-lib-tests.txt)) via `run_failure_note_private_agent_direct_thread_commits_outbound_system_event` and `workflow_escalation_agent_competing_terminal_owners_fail_original_recipient_without_recursion`.

---

## ABD-P04-B1-F2

- **ID and context**:
  - Finding ID: `ABD-P04-B1-F2`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Task record: [TASK.md](TASK.md)
  - Review record: [REVIEW.md](REVIEW.md)
  - Review-round note ID: `ABD-P04-B1-R1` ([agent-review-notes.md](agent-review-notes.md))
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Classification**: Actionable defect | Severity: **High** | Category: Correctness / Requirements
- **Evidence**:
  - Files / lines:
    - `src/adapters/persistence/workflow/escalations.rs:101-106`
    - `src/adapters/persistence/workflow/recovery.rs:78-96, 312-345, 425-443`
    - `src/adapters/persistence/workflow/batch_commit.rs:95-99`
    - `src/adapters/persistence/workflow/pending_recovery.rs:114-150`
    - `src/adapters/persistence/workflow/wait_commit.rs:294-296, 309-313, 332-336`
    - `src/adapters/persistence/workflow/child_waits.rs:364-366`
    - `src/adapters/persistence/workflow/decision_approvals.rs:315-317`
    - `src/adapters/persistence/workflow/channel_reply_refusal.rs:65-73`
    - `src/adapters/persistence/workflow/local_agents/continuation.rs:114-125`
  - Observed vs required:
    - Required (`04-failure-note-in-thread.md` §1): Leave one `system_event` failure note in the same transaction whenever a root run with a `thread_id` transitions to `workflow_runs.state = 'failed'`.
    - Observed: `run_failure_note::file_on` is only invoked from `escalations::run_failed_on`. However, when a failing step declares an authored `final_error: $end` (`TransitionTarget::End`), `recovery::route_failure` (`recovery.rs:320-345`) builds `PureCompletion { state: RunState::Failed, target: TransitionTarget::End, route: RouteSelection::FinalError, .. }`, calls `batch_commit::complete` (which updates `workflow_runs SET state = 'failed', terminal_execution_id = $4`), and returns `Ok(true)` (`routed = true`). Every caller deliberately skips `escalations::run_failed_on` when `routed == true` because an authored `final_error: $end` route suppresses the escalation ladder (verified by `escalation_decision_deadline_tests.rs:79`). Consequently, `run_failure_note::file_on` never runs on `final_error: $end` failures.
    - Also contradicts `TASK.md` Contract Impact, which claimed `escalations::run_failed_on` covers "ALL 14 production failure-transition call sites" without accounting for `batch_commit::complete` (`RunState::Failed`).
  - Impact: Any root run on a thread whose failing step declares `final_error: $end` transitions to `failed` with zero failure note written to the thread.
  - Missing verification: No test exercises a root run on a thread failing via `final_error: $end` (and verifying 1 failure note is written while escalation suppression still holds). Note also that `recovery::route_pending_failure` (`recovery.rs:380-385`) constructs a synthetic `"workflow.pending_failure"` code rather than receiving `PendingFailure::code()` — verify the failure code reported if invoking `run_failure_note::file_on` through `route_failure`.
- **Instruction lesson**:
  - Observation: Violated `src/AGENTS.md` ("Prove 'every' by searching, not by following one path"): searching `run_failed_on` callers instead of every `UPDATE workflow_runs` / `RunState::Failed` writer missed `batch_commit::complete` via `route_failure` (`TransitionTarget::End`).
  - Candidate improvement: Existing `src/AGENTS.md` guidance ("Prove 'every' by searching") already covers this; no new rule needed.
- **Resolution history**:
  - `2026-12-14`: **Open** (identified in `ABD-P04-B1-R1` against digest `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`).
  - `2026-12-14`: **Fixed** (verified in `ABD-P04-B1-R2` against digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`): `recovery::route_failure` (`src/adapters/persistence/workflow/recovery.rs:345-350`) invokes `Box::pin(super::run_failure_note::file_on(db, scope, failure.code())).await?` when `completion.state == RunState::Failed`, and `pending_recovery::route` forwards `PendingFailure::code()` into `recovery::route_pending_failure` (`pending_recovery.rs:154-166`, `recovery.rs:364, 387-388`). Verified live via `run_failure_note_final_error_end_route_writes_note_without_escalation`, `workflow_escalation_trigger_decision_authored_handler_suppresses_ladder_even_at_end`, and `workflow_failure_terminal_routes_or_fails_without_reexecuting` ([logs/p04-b1-r2-reviewer-recheck.txt](logs/p04-b1-r2-reviewer-recheck.txt)).

---

## ABD-P04-B1-F3

- **ID and context**:
  - Finding ID: `ABD-P04-B1-F3`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Task record: [TASK.md](TASK.md)
  - Review record: [REVIEW.md](REVIEW.md)
  - Review-round note ID: `ABD-P04-B1-R1` ([agent-review-notes.md](agent-review-notes.md))
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Classification**: Actionable defect | Severity: **High** | Category: Correctness
- **Evidence**:
  - Files / lines:
    - `src/adapters/persistence/workflow/run_failure_note.rs:73-88, 169-176`
    - `src/adapters/persistence/workflow/maintenance.rs:45-62, 85-94`
    - `src/adapters/persistence/workflow/pending_recovery.rs:127-150`
    - `src/adapters/persistence/workflow/guard_failure.rs:83-114`
  - Observed vs required:
    - `file_on` runs `ATTEMPT_FAILURE_CODE_SQL` (selecting `attempt.workflow_failure_code` for `MAX(attempt_number)` where `workflow_failure_code IS NOT NULL`) and prefers that result over the `reason: &FailureCode` passed by the terminal writer (`attempt_code.as_deref().unwrap_or(reason.as_str())`).
    - When attempt 1 fails with a **retryable** error (e.g. `workflow.operation_deadline`), `close_attempt` sets `task_attempts.workflow_failure_code = 'workflow.operation_deadline'` on attempt 1 and `finish_job` returns the job to `status = 'pending'`.
    - If the run then transitions to `failed` while that job is still `pending` — via `maintenance::expire_on` (`reason = "workflow.run_deadline"`, where `retire_jobs` only updates `task_attempts` for `job.status = 'processing'`), `pending_recovery::settle` (`TokenRefused` / `AttemptsExhausted` / `RootBudgetExhausted` / `KnowledgeRefused`, which creates no attempt row), or `guard_failure::fail_on` on a pending job (`reason = "workflow.guard_violation"`) — `MAX(attempt_number)` is still attempt 1, so `ATTEMPT_FAILURE_CODE_SQL` returns `'workflow.operation_deadline'` and **silently overrides** the actual terminal `reason`.
    - Meanwhile, all 14 callers of `escalations::run_failed_on(db, scope, reason)` already pass the authoritative terminal `FailureCode` (including `recovery::retire_on`, which passes the exact `report.failure.code()` that `close_attempt` wrote into `task_attempts.workflow_failure_code`).
    - Required (`04-failure-note-in-thread.md` §2): Report the actual failure code that made the run fail.
  - Impact: Failure notes written on pending-job deadline expiry, pending token/budget refusal, or pending guard failure after an earlier retryable attempt display the stale retryable code instead of the true terminal failure code.
  - Missing verification: No test covers a retryable attempt 1 (`workflow.operation_deadline`) followed by a pending-state terminal failure (`maintenance::expire_on` or `pending_recovery::settle`) asserting the note carries the terminal failure code (`workflow.run_deadline`, etc.).
- **Instruction lesson**:
  - Observation: Re-reading a secondary column (`task_attempts.workflow_failure_code`) and giving it precedence over the caller's authoritative typed `reason: &FailureCode` introduced state-drift across retryable-then-pending failure sequences.
  - Candidate improvement: None beyond existing `src/adapters/persistence/AGENTS.md` guidance ("Audited state transitions carry typed reason and actor data explicitly").
- **Resolution history**:
  - `2026-12-14`: **Open** (identified in `ABD-P04-B1-R1` against digest `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`).
  - `2026-12-14`: **Fixed** (verified in `ABD-P04-B1-R2` against digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`): removed `ATTEMPT_FAILURE_CODE_SQL` and used the caller's authoritative `reason.as_str()` directly (`src/adapters/persistence/workflow/run_failure_note.rs:143-146`). Verified live via `run_failure_note_pending_expiry_after_retryable_attempt_uses_terminal_code` ([logs/p04-b1-r2-reviewer-recheck.txt](logs/p04-b1-r2-reviewer-recheck.txt)).

---

## ABD-P04-B1-F4

- **ID and context**:
  - Finding ID: `ABD-P04-B1-F4`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Task record: [TASK.md](TASK.md)
  - Review record: [REVIEW.md](REVIEW.md)
  - Review-round note ID: `ABD-P04-B1-R1` ([agent-review-notes.md](agent-review-notes.md))
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Classification**: Actionable defect | Severity: **Medium** | Category: Correctness / Verification
- **Evidence**:
  - Files / lines:
    - `src/adapters/persistence/workflow/run_failure_note.rs:90-108` (`LAST_TOOL_ERROR_SQL`)
    - `migrations/20260817000000_init_schema.sql:11853-11854` (`task_harness_runs_workflow_execution` unique index)
    - `src/adapters/persistence/workflow/checkpoints.rs:472-482, 519-522, 581-592`
    - `src/adapters/harness/rig/workflow.rs:400-429`
    - `src/adapters/persistence/workflow/run_failure_note_tests.rs:641-677`
  - Observed vs required:
    - `task_harness_runs` has `UNIQUE (company_id, workflow_execution_id)` — one shared checkpoint row per execution resumed across attempts (as Phase 2's `STEP_TOOL_CALLS_SQL` in `run_view_calls.rs:297-306` relies on).
    - `open_workflow_checkpoint` (`checkpoints.rs:472-482`) returns `AlreadyApplied` without modifying `workflow_attempt`; `workflow_attempt` is only updated later by `persist_on` (`checkpoints.rs:582`).
    - Because `LAST_TOOL_ERROR_SQL` filters `AND harness.workflow_attempt = (SELECT MAX(latest.attempt_number) FROM task_attempts AS latest WHERE latest.task_id = job.id)`, whenever attempt 1 records tool errors in the checkpoint (`workflow_attempt = 1`) and attempt 2 (`MAX(attempt_number) = 2`) fails before `persist_on` succeeds (e.g., `CheckpointDenied` when checkpoint state is `budget_exceeded` / `invalid_output`, deadline hit before `reserve_workflow_execution`, `validate_mcp_results` error, lease expiry, or run-deadline/guard failure), `harness.workflow_attempt (1) != MAX(attempt_number) (2)` causes `LAST_TOOL_ERROR_SQL` to return `None` and drop the checkpoint's last tool error.
    - Conversely, in `run_failure_note_tests.rs:641-677`, attempt 2 only passed the assertion `"second failure note must not reuse attempt 1's stale tool error"` because the test skipped `reserve_workflow_execution` (leaving `workflow_attempt = 1`); in production, calling `reserve_workflow_execution` updates `workflow_attempt = 2` on the shared checkpoint row while retaining attempt 1's `turns`/`invocations`, so the `workflow_attempt = MAX(attempt_number)` predicate fails to enforce `ABD-P04-D3` in production while breaking resumed-checkpoint failures.
    - Required (`04-failure-note-in-thread.md` §2 & §5): Read "the last error result in the step's checkpoint" (consistent with `run_view_calls.rs`), and ensure tests accurately reflect the production checkpoint resume/retry path (or, if attempt-scoped tool-error isolation on retry is still desired, scope by checkpoint `executions`/turns rather than relying on `workflow_attempt` staying stale).
  - Impact: Resumed-attempt failures occurring before `persist_on` silently omit the checkpoint's last tool error from the failure note, and the retry test verifies stand-in behavior that diverges from production checkpoint resumption.
- **Instruction lesson**:
  - Observation: Testing retry by calling `claim_io` -> `release_terminal_failure` without checking how `open_workflow_checkpoint` / `reserve_workflow_execution` mutate `task_harness_runs.workflow_attempt` produced a test that passed only due to the stand-in omitting `persist_on`.
  - Candidate improvement: Existing `references/verification-contracts.md` rule ("Name what a stand-in does not prove") already covers this; no new rule needed.
- **Resolution history**:
  - `2026-12-14`: **Open** (identified in `ABD-P04-B1-R1` against digest `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`).
  - `2026-12-14`: **Fixed** (verified in `ABD-P04-B1-R2` against digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`): removed the `workflow_attempt = MAX(attempt_number)` filter from `LAST_TOOL_ERROR_SQL` (`src/adapters/persistence/workflow/run_failure_note.rs:73-82`), querying the 1:1 execution checkpoint row by `(company_id, workflow_run_id, workflow_execution_id)` consistent with `run_view_calls.rs`. Verified live via `run_failure_note_retry_failing_again_writes_second_note_and_retry_succeeding_keeps_first` ([logs/p04-b1-r2-reviewer-recheck.txt](logs/p04-b1-r2-reviewer-recheck.txt)).

---

## ABD-P04-B1-F5

- **ID and context**:
  - Finding ID: `ABD-P04-B1-F5`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Task record: [TASK.md](TASK.md)
  - Review record: [REVIEW.md](REVIEW.md)
  - Review-round note ID: `ABD-P04-B1-R1` ([agent-review-notes.md](agent-review-notes.md))
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Classification**: Optional suggestion | Severity: **Low** | Category: Maintainability / Verification hygiene
- **Evidence**:
  - Files / lines:
    - `src/adapters/persistence/workflow/escalations.rs:106`: `Box::pin(super::run_failure_note::file_on(db, scope, reason)).await?;` lacks a brief comment stating why the future is boxed (`src/AGENTS.md` "Keep `async fn` chains shallow": "Say why in a comment — these read as noise and get tidied away otherwise").
    - `src/adapters/persistence/workflow/run_failure_note_tests.rs:427,429`: `thread_restricted` is created and populated with a reader but never referenced (lines 478-527 create `thread_join` instead).
    - `plan/agent-builder-debugging/phases/p04/docs/logs/p04-b1-r1-lib-tests.txt`: `cargo test --locked --offline --lib -- run_failure_note_ workflow::recovery` only matched `domain::workflow::recovery::tests` (6 unit tests) and did not execute persistence `recovery_tests` or `workflow_escalation_agent_` tests; widening the focused test filter on correction recheck will cover persistence recovery and escalation regressions directly.
- **Instruction lesson**:
  - Observation: Minor hygiene items; non-blocking on their own.
- **Resolution history**:
  - `2026-12-14`: **Open** (optional suggestion recorded in `ABD-P04-B1-R1` against digest `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`).
  - `2026-12-14`: **Fixed** (verified in `ABD-P04-B1-R2` against digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`): added `Box::pin` stack-budget rationale comments (`escalations.rs:106`, `recovery.rs:348`), removed unused `thread_restricted` in `run_failure_note_tests.rs`, and widened the focused check suite to 82 tests including `recovery_tests`, `workflow_escalation_agent_`, and `workflow_escalation_trigger_decision_authored_handler` ([logs/p04-b1-r2-lib-tests.txt](logs/p04-b1-r2-lib-tests.txt)).
