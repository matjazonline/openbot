# Phase p04 — Persistent Review Notes

## ABD-P04-B1-R1

- **Identity**:
  - Review-round ID: `ABD-P04-B1-R1`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md) | [REVIEW.md](REVIEW.md) | [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Phase start / review base / HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e` (exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`, `plan/agent-builder-debugging/phases/p04/docs`; verified via `snapshot.sh` before review and again before returning)
  - Gated decision IDs: `N/A`
  - Plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md`, revision `1`, applicable plan-wide rules `ABD-PW001..003 / r1`, cross-phase notices `none`, pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness rechecked before returning (still rev `1`, unchanged).

- **Coverage and evidence**:
  - Original requirements checked: `plan/agent-builder-debugging/README.md`, `plan/agent-builder-debugging/04-failure-note-in-thread.md` (§1–5 and Focused checks), plus `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`.
  - Files and diffs inspected thoroughly:
    - `src/application/workflow/run_failure_note.rs` (new, pure formatter + UTF-8 1 KiB truncation + unit tests — clean, no adapter imports, UTF-8 boundary safe)
    - `src/application/workflow/mod.rs` (diff)
    - `src/adapters/persistence/workflow/run_failure_note.rs` (new, SQL queries + `file_on` + `last_tool_error_on`)
    - `src/adapters/persistence/workflow/escalations.rs` (diff + full `run_failed_on`)
    - `src/adapters/persistence/workflow/mod.rs` and `src/adapters/persistence/workflow/message_tests.rs` (diffs)
    - `src/adapters/persistence/workflow/run_failure_note_tests.rs` (full 801 lines)
  - Production paths, callers, and database triggers independently traced:
    - Exhaustive search of all production `UPDATE workflow_runs`, `RunState::Failed`, and `run_failed_on` callers (`recovery.rs`, `batch_commit.rs`, `pending_recovery.rs`, `maintenance.rs`, `guard_failure.rs`, `wait_commit.rs`, `child_waits.rs`, `decision_approvals.rs`, `decision_tokens.rs`, `channel_reply_refusal.rs`, `local_agents/continuation.rs`, `controls.rs`, `control_retry.rs`).
    - Exhaustive check of all `AFTER INSERT ON public.messages` and `AFTER INSERT ON public.thread_messages` triggers in `migrations/20260817000000_init_schema.sql` (`room_message_addressing_required`, `private_agent_notice_message_guard`, `workflow_message_producer_complete`, `message_internal_relay_target_guard`, `thread_messages_direct_notification`).
    - Inspected `checkpoints.rs`, `rig/workflow.rs`, `run_view_calls.rs`, `knowledge.rs`, `domain/entities/access_level.rs`, `thread/message.rs` (`insert_message_on`), `ports/thread/message_write.rs`, `agent_history/selection_candidates.sql`, `admission_history.rs`, `history_reader.rs`, and `http/pages/mailbox.rs` + `domain/entities/message_view.rs`.
    - Confirmed `ABD-P04-D2` (history decision per `04-failure-note-in-thread.md` §4): `selection_candidates.sql` indeed reads only `agent_history_exchanges WHERE state = 'completed'`, while `admission_history.rs` / `history_reader.rs` (`context.history`) and `mailbox.rs` render `system_event` entries (bounded by `access_level`). Keeping `agent_history_exchanges` strictly for completed turns is well-founded.
    - Confirmed `ABD-P04-D4` (knowledge level & stamp): `knowledge::thread_audience_on` + `content_level <= audience` check before querying `task_harness_runs`, and `MessageStampSource::Relay { level: content_level, exact: false }` vs `Public` properly protect tool error text without triggering `workflow_message_producer_seals` destination requirements.
  - Checks executed and inspected:
    - Validated author's evidence manifest [logs/ABD-P04-B1-R1.evidence.json](logs/ABD-P04-B1-R1.evidence.json) with `check-evidence.py --expect-artifact 00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e` (schema/hashes valid; noted author's `workflow::recovery` filter only matched 6 domain unit tests, not persistence `recovery_tests`).
    - Executed focused reviewer DB-backed suite on an isolated temporary database `open_bots_review_p04` (created and dropped around the run):
      `cargo test --locked --offline --no-fail-fast --lib -- run_failure_note_ recovery_tests workflow_escalation_agent_ workflow_escalation_default_ workflow_guard_tests`
      Result: **81 passed, 1 FAILED** ([logs/p04-b1-r1-reviewer-focused.txt](logs/p04-b1-r1-reviewer-focused.txt)).
      The 1 failure (`workflow_escalation_agent_competing_terminal_owners_fail_original_recipient_without_recursion`) is a direct regression caused by `p04` (`ABD-P04-B1-F1`), reproducing `private_agent_notice_message_guard` aborting failure settlement on private-agent direct threads.
  - Coverage gaps / light areas: None within `p04` scope; full-suite gate (`./scripts/check.sh`, `./scripts/stack-budget.sh`) is deferred per plan until after `p04` acceptance.

- **Outcome**: **CHANGES REQUIRED**
  - Actionable defects (blocking): `ABD-P04-B1-F1` (Critical), `ABD-P04-B1-F2` (High), `ABD-P04-B1-F3` (High), `ABD-P04-B1-F4` (Medium).
  - Optional suggestions (non-blocking): `ABD-P04-B1-F5` (Low).
  - Detailed evidence and dispositions are recorded in [agent-review-findings.md](agent-review-findings.md).

- **Process and instruction feedback**:
  - Batch size: Appropriate; the entire `p04` feature and its DB tests were reviewable thoroughly in one round.
  - Architecture gate: Not required (routine reuse of existing persistence primitives), though an exhaustive trigger/writer inventory during implementation would have caught `ABD-P04-B1-F1` and `ABD-P04-B1-F2` before review.
  - Author records / verification gap: `TASK.md` Contract Impact listed only callers of `escalations::run_failed_on` (missing `batch_commit::complete` via `route_failure`), and the focused test filter `workflow::recovery` missed persistence `recovery_tests` and `workflow_escalation_agent_` tests; running those sibling persistence tests caught the Critical `private_agent_notice_message_guard` regression immediately.
  - Candidate instruction (scope: `src/adapters/persistence/AGENTS.md`, supported by `ABD-P04-B1-F1`): When adding a new `insert_message_on` writer on `thread_messages`, inspect all `AFTER INSERT ON thread_messages` triggers in `migrations/20260817000000_init_schema.sql` and test desk, room, and private-agent direct threads as applicable.

---

## ABD-P04-B1-R2

- **Identity**:
  - Review-round ID: `ABD-P04-B1-R2`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md) | [REVIEW.md](REVIEW.md) | [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` / correction recheck
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p04`
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Phase start / review base / HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3` (exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`, `plan/agent-builder-debugging/phases/p04/docs`; verified via `snapshot.sh` before review and before returning)
  - Gated decision IDs: `N/A`
  - Plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md`, revision `1`, applicable plan-wide rules `ABD-PW001..003 / r1`, cross-phase notices `none`, pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness rechecked before returning (still rev `1`, unchanged).

- **Coverage and evidence**:
  - Correction delta inspected thoroughly by finding ID:
    - `ABD-P04-B1-F1`: verified `MessageDirection::Outbound` in `src/adapters/persistence/workflow/run_failure_note.rs:173-185` against all `messages` / `thread_messages` triggers and UI rendering, plus new test `run_failure_note_private_agent_direct_thread_commits_outbound_system_event` and existing `workflow_escalation_agent_competing_terminal_owners_fail_original_recipient_without_recursion`.
    - `ABD-P04-B1-F2`: verified `recovery::route_failure` (`src/adapters/persistence/workflow/recovery.rs:345-350`) calling `run_failure_note::file_on` on `completion.state == RunState::Failed` and `pending_recovery::route` forwarding `PendingFailure::code()` into `recovery::route_pending_failure` (`pending_recovery.rs:154-166`, `recovery.rs:364, 387-388`), plus no double-write across `routed` / `!routed` branches and new test `run_failure_note_final_error_end_route_writes_note_without_escalation`.
    - `ABD-P04-B1-F3`: verified removal of `ATTEMPT_FAILURE_CODE_SQL` in `src/adapters/persistence/workflow/run_failure_note.rs:143-146` in favor of authoritative `reason.as_str()`, plus new test `run_failure_note_pending_expiry_after_retryable_attempt_uses_terminal_code`.
    - `ABD-P04-B1-F4`: verified removal of `workflow_attempt = MAX(attempt_number)` predicate in `LAST_TOOL_ERROR_SQL` (`src/adapters/persistence/workflow/run_failure_note.rs:73-82`), matching the 1:1 execution checkpoint index and `run_view_calls.rs`, plus updated retry test `run_failure_note_retry_failing_again_writes_second_note_and_retry_succeeding_keeps_first`.
    - `ABD-P04-B1-F5`: verified `Box::pin` stack-budget comments (`escalations.rs:106`, `recovery.rs:348`), removal of unused `thread_restricted` in `run_failure_note_tests.rs`, and widened focused suite.
  - Reused unchanged `ABD-P04-B1-R1` coverage: `src/application/workflow/run_failure_note.rs` (pure formatter/truncation), `ABD-P04-D2` (history confirmation), `ABD-P04-D4` (knowledge-level gate and stamp), and `source_modules` wiring.
  - Checks executed and inspected:
    - Validated author's evidence manifest [logs/ABD-P04-B1-R2.evidence.json](logs/ABD-P04-B1-R2.evidence.json) with `check-evidence.py --expect-artifact 099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3` (`PASS: 3, FAIL: 0, NOT EXERCISED: 0`), inspecting [logs/p04-b1-r2-lib-tests.txt](logs/p04-b1-r2-lib-tests.txt) (`82 passed; 0 failed`), [logs/p04-b1-r2-sqlx-check.txt](logs/p04-b1-r2-sqlx-check.txt), and [logs/p04-b1-r2-source-modules.txt](logs/p04-b1-r2-source-modules.txt) (`8 passed; 0 failed`).
    - Executed independent focused reviewer DB recheck on an isolated temporary database `open_bots_review_p04_r2` (created and dropped around run):
      `cargo test --locked --offline --no-fail-fast --lib -- run_failure_note_ workflow_escalation_agent_competing_terminal_owners workflow_escalation_trigger_decision_authored_handler workflow_failure_terminal_routes_or_fails_without_reexecuting`
      Result: **13 passed; 0 failed** ([logs/p04-b1-r2-reviewer-recheck.txt](logs/p04-b1-r2-reviewer-recheck.txt)).
  - Remaining verification scope outside `p04` batch review: final full-suite gate (`./scripts/check.sh`, `./scripts/stack-budget.sh`) scheduled per `plan/agent-builder-debugging/README.md` once after `p04` acceptance.

- **Outcome**: **PASS** for digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`.
  - All findings `ABD-P04-B1-F1..F5` verified **Fixed** in [agent-review-findings.md](agent-review-findings.md). No open actionable defects or new findings.

- **Process and instruction feedback**:
  - One clean correction round resolved all 4 actionable defects and the optional hygiene item with direct DB-backed regression tests for each finding and a widened focused check suite. No additional instruction changes beyond the candidate already recorded in `ABD-P04-B1-R1`.

---

## ABD-FINAL-R1

- **Identity**:
  - Review-round ID: `ABD-FINAL-R1`
  - Date: `2026-12-14`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md) | [REVIEW.md](REVIEW.md) | [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `p01`–`p04` combined / final integration review
  - Reviewer model/effort: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - Phase ID: `p01`–`p04` (recorded under `p04/docs` per assignment)
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (`main`)
  - Phase start / review base / HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `69003ea7a4d1e0b21cad23acaaada4aa8b630baf9cc80f4383d2557e8febb46c` (exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`, `plan/agent-builder-debugging/phases/p04/docs`; verified via `snapshot.sh` before review, after host volume remount, and again before returning)
  - Gated decision IDs: `N/A`
  - Prior accepted phase reviews reused: `ABD-P01-B1-R1` (`p01`), `ABD-P02-B1-R2` (`p02`), `ABD-P03-B1-R2` (`p03`), `ABD-P04-B1-R2` (`p04`)
  - Plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md`, revision `1`, applicable plan-wide rules `ABD-PW001..003 / r1`, cross-phase notices `none`, pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness rechecked before returning (still rev `1`, unchanged).

- **Coverage and evidence**:
  - Original requirements checked: `plan/agent-builder-debugging/README.md` (including "Not in scope" and "Verification"), `01-blueprint-format-for-the-model.md`, `02-step-tool-calls.md`, `03-run-diagnostics-tool.md`, `04-failure-note-in-thread.md`, plus `AGENTS.md` and `src/AGENTS.md`.
  - Combined `p01`–`p04` integration inspected against full `git diff HEAD` across all 41 modified and 8 new non-plan files:
    - `p01` + `p03`: confirmed `src/application/use_cases/builtin_agent_library.rs` carries both blueprint-shape and `read_run_diagnostics` clauses cleanly, `AGENT_BUILDER_TOOLS` includes all 7 built-ins, `PreparedTool::declaration` (`agent_context.rs`) dispatches all 3 blueprint descriptions and `RunDiagnostics` without shadowing, `is_reserved_tool_name` (`provisioning.rs`) covers `read_run_diagnostics`, and trusted snapshot checks remain intact. Confirmed `ABD-PW002 / r1` / `README.md#not-in-scope`: no `model_calls` or deadline increases, no full JSON Schema added to `document`, and no backward-compatibility shims or backfills.
    - `p01` + `p02` + `p03` + `p04` checkpoint error schema alignment: verified `plan_blueprint` refusals (`{"error": {"code": "blueprint.invalid", "message": "..."}}`) match the exact JSON path extracted by both `STEP_TOOL_CALLS_SQL` (`run_view_calls.rs:331-340`, shared by `p02` and `p03`) and `LAST_TOOL_ERROR_SQL` (`run_failure_note.rs:100-109`, `p04`).
    - `p02` + `p03` access boundaries: verified `step_view` (`run_views.rs:536-625`) gates `step_tool_calls` pre-query (`initial_visibility.is_visible()`), post-query (`view.project(visibility)`), and at render (`step.rs:21`); verified `read_run_diagnostics` (`run_diagnostics.rs:172-251`) enforces `lock_fence`, unit reach, pre- and post-read `content_level <= destination`, and `absorb_content_on`.
    - `p03` + `p04` thread interaction: verified `p04`'s `MessageDirection::Outbound` + `MessageRole::System` (`system_event`, `producer_run_id = NULL`, `Relay`/`Public` stamp) does not interfere with `p03`'s `latest_failed` target lookup or leak elevated tool errors.
  - All 3 post-`p04` final-gate edits inspected in full context:
    1. `src/application/blueprint/model_format.rs:232`: `.split(|c| c == ',' || c == ' ')` -> `.split([',', ' '])` — semantically identical Clippy `manual-pattern-char-comparison` fix.
    2. `src/adapters/persistence/workflow/channel_call_views_db_tests.rs:189-199`: keeps `!caller_page.contains(SECRET)` and scopes the step-page check to `!call_row(&step_page, record.call_id).contains(SECRET)`. Preserves the original `Calls`-section exclusion invariant while reconciling with `p02`'s intentional "Tool calls" disclosure to authorized (`payload_restricted == false`) viewers; restricted viewers remain covered by `run_step_tool_calls_restricted_viewer_gets_no_trail_and_skips_query`.
    3. `src/adapters/persistence/workflow/channel_question_final_tests.rs:139-167`: excludes `thread_messages.entry_kind = 'system_event'` from the outbound non-system count (`canonical == 1`) and asserts `failure_notes == 1` across all `thread_messages WHERE entry_kind = 'system_event'` in the company. Preserves and strengthens the original invariant (1 declared question, 0 final replies, 0 extra private notices, 1 expected `p04` failure note).
  - Final-gate evidence manifests and logs validated and audited:
    - Validated all 8 `plan/agent-builder-debugging` manifests (including [logs/ABD-FINAL-R1.evidence.json](logs/ABD-FINAL-R1.evidence.json) against digest `69003ea7a4d1e0b21cad23acaaada4aa8b630baf9cc80f4383d2557e8febb46c`) via `check-evidence.py`.
    - Audited [logs/final-clippy.txt](logs/final-clippy.txt), [logs/final-clean.txt](logs/final-clean.txt), [logs/final-check.txt](logs/final-check.txt), [logs/final-recheck2.txt](logs/final-recheck2.txt), and [logs/final-blueprint-hold.txt](logs/final-blueprint-hold.txt).
    - Confirmed classification of every non-passing gate/test in `final-check.txt`:
      - Environment-unavailable (host lacks `tsc`, pinned Node `v24.21.0`, `tailwindcss`, `@playwright/test`, `zod`/Node e2e peer causing all 8 `cloudroom_*` Rust tests + frontend/browser/plugin gates to fail, `rg` causing `transport-boundary-check.sh` exit 2, `pg_stat_statements.track`, Docker, `DOOP_TEST_UI_CHROME`, offline sub-service deps/dylib): accurately classified as `NOT EXERCISED` / unavailable locally; must run in CI.
      - Pre-existing unrelated failures (zero diff overlap with `p01`–`p04`): archived `plan/.archive/departments/11-access-rules/.../logs/11A-P02-mutation.txt` hash mismatch; `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` (pre-existing on `main` across unrelated commits `2a7ff528`/`7d95b48b`, zero touched files on its execution path); `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` (`Removals: 9.916ms/unit` host-calibrated timing budget; `blueprint_apply` untouched).
      - Load-sensitive failures under 6,051-test parallel execution: `blueprint_journey_build_for_a_goal`, `doop_agent_observe_policy_keeps_error_observation_available_to_the_model`, and `integration_service_contract_mcp_deadline_cancels_preparation_and_closes_without_dispatch` passed in [logs/final-recheck2.txt](logs/final-recheck2.txt); `doop_agent_human_edit_conflict_stops_without_blind_retry_or_false_completion` passed in the Stack Budget run; and the remaining two (`doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas` and `agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor`) were independently executed and verified **PASS** by Reviewer (B) below.
  - Independent reviewer verification executed on isolated temporary DB `open_bots_review_final` (created and dropped cleanly, `RUST_MIN_STACK=2097152`, log: [logs/final-r1-reviewer-checks.txt](logs/final-r1-reviewer-checks.txt)):
    - `cargo fmt --all -- --check` — **PASS**
    - `git diff HEAD --check` — **PASS**
    - `python3 scripts/workflow-sample-boundary.py`, `python3 scripts/integration-boundary.py`, `python3 scripts/check-integration-docs.py` — **PASS**
    - `cargo test --locked --offline --lib -- --test-threads=4 builder_blueprint_format_ channel_call_views_caller_and_child channel_reply_final_approval_question_rejection_publishes_no_final doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor` — **10 passed; 0 failed** (at stock 2 MiB thread stack).
  - Remaining explicitly `NOT EXERCISED` gaps (accurately disclosed): live dev-server manual checks (`p01`–`p03`) and local host-unavailable non-Rust/Docker/Node/`rg`/`pg_stat_statements` gates in `./scripts/check.sh`.

- **Outcome**: **PASS** for digest `69003ea7a4d1e0b21cad23acaaada4aa8b630baf9cc80f4383d2557e8febb46c`.
  - Zero new findings; all prior findings across `p01`–`p04` are resolved. Combined `p01`–`p04` integration and all 3 post-`p04` edits are verified and accepted.

- **Process and instruction feedback**:
  - Running `./scripts/check.sh` once after `p04` caught 3 real cross-phase/clippy items (`model_format.rs:232`, `channel_call_views_caller_and_child`, `channel_reply_final_approval_question_rejection_publishes_no_final`) without premature full-suite churn between phases, validating the workflow cadence.
  - Minor observation: `final-recheck2.txt` rechecked 3 of the 5 load-sensitive failures from `final-check.txt` (`blueprint_journey_build_for_a_goal`, `doop_agent_observe_policy_*`, `integration_service_contract_mcp_deadline_*`) but omitted `doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas` and `agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor`; Reviewer (B) closed that gap directly in [logs/final-r1-reviewer-checks.txt](logs/final-r1-reviewer-checks.txt). No new repository instruction change is supported beyond the candidate recorded in `ABD-P04-B1-R1`.
