# Phase p04 — Leave a failure note in the thread

## Metadata
- **Phase ID**: `p04`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Record root**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/phases/p04/docs`
- **Root / Author (A)**: conversation `75de420e-595a-45e4-97db-0babcafec1bf`, actual settings: Gemini 4 Neon (High)
- **Reviewer (B)**: `3c5184b4-0e9a-4947-a0de-8ec8e4150866`, actual settings: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
- **Worktree / branch**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
- **Starting commit / review base / HEAD**: `72906233e222efa00880cb93fe84410e3c025032`
- **Artifact digest (`ABD-P04-B1-R1`)**: `00f7bd48ee9aadd62c8f6597e95e967e145f372085f79546619c38ca256f781e`
- **Artifact digest (`ABD-P04-B1-R2`)**: `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`
- **Snapshot exclusions**: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`, `plan/agent-builder-debugging/phases/p04/docs`
- **Preserved pre-existing changes**: accepted Phases `p01` (`ABD-P01-B1-R1`), `p02` (`ABD-P02-B1-R2`), and `p03` (`ABD-P03-B1-R2`, digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`)
- **Authoritative coordination**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (last checked revision: `1`; pinned extract: `logs/coordination-rev1.md`; applicable plan-wide rules: `ABD-PW001..003 / r1`; cross-phase notices: none; status: acknowledged)
- **Prerequisites**: Phases `p01`, `p02`, `p03` accepted in phase
- **Owned paths / contracts**:
  - `src/application/workflow/run_failure_note.rs` (new)
  - `src/application/workflow/mod.rs`
  - `src/adapters/persistence/workflow/run_failure_note.rs` (new)
  - `src/adapters/persistence/workflow/escalations.rs`
  - `src/adapters/persistence/workflow/recovery.rs`
  - `src/adapters/persistence/workflow/pending_recovery.rs`
  - `src/adapters/persistence/workflow/mod.rs`
  - `src/adapters/persistence/workflow/run_failure_note_tests.rs` (new)
  - `src/adapters/persistence/workflow/message_tests.rs`

## Acceptance mapping

| Criterion ID | Scenario / exercise | Expected assertion | Verification command / log | Status |
| --- | --- | --- | --- | --- |
| P04-AC1 (`04-failure-note-in-thread.md` §1-2, Focused checks) | Root run with a `thread_id` fails through `release_io` | Exactly one `system_event` (`role = system`, `audience = internal_only`, `entry_kind = system_event`) naming the failing step and failure code | `run_failure_note_root_run_with_thread_writes_one_system_event_with_step_and_code` (`logs/p04-b1-r1-lib-tests.txt`) | PASS |
| P04-AC2 (`04-failure-note-in-thread.md` §2-3, Focused checks) | Root run with tool error in checkpoint: audience >= `content_level` vs audience < `content_level` (including lower reader joining before failure) | Audience >= `content_level` includes ONLY the last tool error (bounded <= 1 KiB) and stamps `access_level = content_level`; audience < `content_level` omits tool error, stamps `access_level = 0`, and skips `task_harness_runs` query (`checkpoint_query_count == 0`); unit tests verify UTF-8 1 KiB bound | `run_failure_note_includes_last_tool_error_when_audience_allows_and_omits_otherwise`, `run_failure_note_format_*` (`logs/p04-b1-r1-lib-tests.txt`) | PASS |
| P04-AC3 (`04-failure-note-in-thread.md` §1, Focused checks) | Run without `thread_id`, and failed `channel.call` child run (`parent_run_id IS NOT NULL`, `thread_id IS NOT NULL`) | Zero `system_event` entries written for either | `run_failure_note_skips_run_without_thread_and_failed_child_run` (`logs/p04-b1-r1-lib-tests.txt`) | PASS |
| P04-AC4 (`04-failure-note-in-thread.md` §5, Focused checks) | Root run fails (attempt 1 with tool error), retried via `WorkflowRunTransitions::retry`, fails again (attempt 2 without tool error), retried again and succeeds | 1 note after attempt 1; 2 notes after attempt 2 (without stale attempt-1 tool error); still 2 notes after attempt 3 succeeds | `run_failure_note_retry_failing_again_writes_second_note_and_retry_succeeding_keeps_first` (`logs/p04-b1-r1-lib-tests.txt`) | PASS |
| P04-AC5 (`04-failure-note-in-thread.md` §1, Focused checks; `AGENTS.md` competing claimants) | Concurrent failure settlement vs cancellation (`Barrier::new(2)`) and competing failure settlements (`release_io` vs `expire_on`) | Failed winner -> 1 note, cancelled winner -> 0 notes; competing failure settlements -> strictly 1 note | `run_failure_note_competing_failure_settlement_and_cancellation_write_at_most_one_note` (`logs/p04-b1-r1-lib-tests.txt`) | PASS |
| P04-AC6 (`04-failure-note-in-thread.md` §4) | History confirmation (`agent_history` vs `context.history`) | Confirmed and recorded in Decisions (`ABD-P04-D2`) | Code inspection of `selection_candidates.sql` + `admission_history.rs` | PASS |
| P04-AC7 (`AGENTS.md` gates) | New Rust modules + SQL offline cache + `workflow::recovery` regression check | `cargo test --locked --offline --lib -- run_failure_note_ workflow::recovery`, `cargo sqlx prepare --check -- --all-targets`, `cargo test --locked --offline --test source_modules` | `logs/p04-b1-r1-lib-tests.txt`, `logs/p04-b1-r1-sqlx-check.txt`, `logs/p04-b1-r1-source-modules.txt` | PASS |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `escalations::run_failed_on` and `recovery::route_failure` (`final_error: $end`) | Unrouted failures funnel through `escalations::run_failed_on`; authored `final_error: $end` failures funnel through `recovery::route_failure` -> `batch_commit::complete` (`RunState::Failed`), skipping escalation ladders while still filing the thread failure note (with `route_pending_failure` passing the real `PendingFailure::code()`) | Every production path that transitions `workflow_runs.state` to `'failed'` invokes `Box::pin(super::run_failure_note::file_on(db, scope, reason)).await?` exactly once in the same transaction | `run_failure_note_`, `recovery_tests`, `workflow_escalation_agent_`, `workflow_escalation_trigger_decision_authored_handler` |
| `MessageWrite::internal(..., MessageDirection::Outbound, MessageRole::System, ...)` + `insert_message_on` | `thread/message_write.rs` maps `MessageRole::System` to `ThreadEntryKind::SystemEvent`; `MessageDirection::Outbound` identifies platform feedback out to the thread rather than inbound system ingress to a private agent (so `private_agent_notice_message_guard` never trips); `thread/message.rs` stamps `access_level` via `MessageStampSource::Relay` (when tool error included at `content_level > L0`) or `Public` | `producer_run_id` stays `NULL`; private-agent direct threads, desk threads, and room threads commit cleanly; stored `access_level` protects tool error text if a lower-clearance reader later joins | `run_failure_note_private_agent_direct_thread_commits_outbound_system_event`, `workflow_escalation_agent_` |

## Decisions
- **ABD-P04-D1 (Transaction entry points)**: Call `Box::pin(super::run_failure_note::file_on(db, scope, reason)).await?` at the top of `escalations::run_failed_on` (for all unrouted failure transitions) AND in `recovery::route_failure` after `batch_commit::complete` when `completion.state == RunState::Failed` (`TransitionTarget::End`, passing `failure.code()`, with `route_pending_failure` receiving `PendingFailure::code()`). Guard `FAILED_ROOT_RUN_SQL` on `run.state = 'failed' AND run.terminal_execution_id = $3 AND run.parent_run_id IS NULL AND run.thread_id IS NOT NULL`.
- **ABD-P04-D2 (History confirmation per `04-failure-note-in-thread.md` §4)**: Confirmed that `src/adapters/persistence/workflow/agent_history/selection_candidates.sql` selects strictly from `agent_history_exchanges WHERE state = 'completed'` (completed `agent.run` turns) and does NOT read `thread_messages` / `system_event` entries; by contrast, workflow thread-history (`context.history`, `admission_history.rs` + `history_reader.rs`) DOES include `system_event` entries (bounded by `message.access_level <= run.knowledge_ceiling`), and the thread UI renders `system_event` entries directly for the person. Decision: keep `agent_history_exchanges` strictly for completed agent exchanges (do not synthesize fake exchanges for failed runs); the person-facing `system_event` note ships and is visible in the thread UI and `context.history`, while the Agent Builder reads failed runs on demand via Phase `p03`'s `read_run_diagnostics`.
- **ABD-P04-D3 (Authoritative failure code & 1:1 execution checkpoint)**: Use the caller's authoritative `reason: &FailureCode` directly (eliminating stale retryable-attempt shadowing when a pending job later expires or hits guard/budget failure), and query the 1:1 execution checkpoint row in `task_harness_runs` by `(company_id, workflow_run_id, workflow_execution_id)` (matching `run_view_calls.rs`) so resumed attempts failing before `persist_on` still report the step checkpoint's last tool error.
- **ABD-P04-D4 (Direction & knowledge-level stamp)**: Emit `MessageDirection::Outbound` (platform feedback out to the thread, never inbound system ingress to a private agent) so `private_agent_notice_message_guard` is preserved without regression. Check `knowledge::thread_audience_on` before querying `task_harness_runs`; skip the checkpoint query entirely when `content_level > audience`. Stamp `MessageStampSource::Relay { level: content_level, exact: false }` when tool error text is included at `content_level > L0`, and `MessageStampSource::Public` otherwise.

## Verification runs
- **2026-12-14 (`ABD-P04-B1-R1`)**:
  - `cargo fmt --all` — PASS
  - `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` (`open_bots_failure_note_p04`, dropped) — PASS (`logs/p04-b1-r1-sqlx-check.txt`)
  - `cargo test --locked --offline --lib -- run_failure_note_ workflow::recovery` — PASS (`13 passed; 0 failed`; log: `logs/p04-b1-r1-lib-tests.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p04-b1-r1-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P04-B1-R1.evidence.json`

- **2026-12-14 (`ABD-P04-B1-R2`, fixing `ABD-P04-B1-F1..F5`)**:
  - `ABD-P04-B1-F1` (Critical): switched failure note to `MessageDirection::Outbound`; verified by `run_failure_note_private_agent_direct_thread_commits_outbound_system_event` and `workflow_escalation_agent_competing_terminal_owners_fail_original_recipient_without_recursion`.
  - `ABD-P04-B1-F2` (High): wired `run_failure_note::file_on` into `recovery::route_failure` on `RunState::Failed` (`TransitionTarget::End`) and passed `PendingFailure::code()` into `route_pending_failure`; verified by `run_failure_note_final_error_end_route_writes_note_without_escalation` and `workflow_escalation_trigger_decision_authored_handler_suppresses_ladder_even_at_end`.
  - `ABD-P04-B1-F3` (High): removed `ATTEMPT_FAILURE_CODE_SQL` and used authoritative `reason.as_str()`; verified by `run_failure_note_pending_expiry_after_retryable_attempt_uses_terminal_code`.
  - `ABD-P04-B1-F4` (Medium): removed `workflow_attempt = MAX(attempt_number)` predicate from `LAST_TOOL_ERROR_SQL` to match the 1:1 execution checkpoint model; verified by `run_failure_note_retry_failing_again_writes_second_note_and_retry_succeeding_keeps_first`.
  - `ABD-P04-B1-F5` (Low): added `Box::pin` stack-budget rationale comments, removed unused `thread_restricted`, and widened focused check suite.
  - `cargo fmt --all` — PASS
  - `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` (`open_bots_failure_note_p04_r2`, dropped) — PASS (`logs/p04-b1-r2-sqlx-check.txt`)
  - `cargo test --locked --offline --lib -- run_failure_note_ workflow::recovery recovery_tests workflow_escalation_agent_ workflow_escalation_trigger_decision_authored_handler` — PASS (`82 passed; 0 failed`; log: `logs/p04-b1-r2-lib-tests.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p04-b1-r2-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P04-B1-R2.evidence.json`

## Status
- **Accepted in phase** (`ABD-P04-B1-R2` PASS, digest `099e02cf0af514835b190f843acd4cd09fa2bdd3ce3b3bbb2bc9f2ef410c82c3`, Reviewer (B) `3c5184b4-0e9a-4947-a0de-8ec8e4150866` closed cleanly). All findings (`ABD-P04-B1-F1..F5`) resolved and verified.

- **2026-12-14 (`ABD-FINAL-R1`, final full-suite gate & combined-integration fixes, digest `69003ea7a4d1e0b21cad23acaaada4aa8b630baf9cc80f4383d2557e8febb46c`)**:
  - `./scripts/check.sh` ran across all 6,012 lib tests (`logs/final-check.txt`): `5,996 passed`, `0 stack overflows` under 2 MiB `scripts/stack-budget.sh --offline`, `Lease budget` PASS, `Migrations` PASS, `SQLx metadata` PASS, `Formatting` PASS, `Patch whitespace` PASS, `Workflow sample boundary` PASS, `Integration boundary` & `Integration documentation` PASS.
  - Resolved the 3 real combined-integration findings exposed by the full suite:
    1. Clippy (`clippy::manual-pattern-char-comparison`) in `src/application/blueprint/model_format.rs:232` -> `.split([',', ' '])`.
    2. `channel_call_views_caller_and_child` (`src/adapters/persistence/workflow/channel_call_views_db_tests.rs:189-198`) -> scoped step-page check to `call_row(&step_page, record.call_id)` (preserving the `Calls` row invariant while allowing `p02`'s "Tool calls" section for authorized viewers).
    3. `channel_reply_final_approval_question_rejection_publishes_no_final` (`src/adapters/persistence/workflow/channel_question_final_tests.rs:139-167`) -> excluded `thread_messages.entry_kind = 'system_event'` from the outbound non-system reply count and asserted `failure_notes == 1`.
  - Clean final verification pass (`logs/final-clippy.txt`, `logs/final-clean.txt`): `cargo fmt --all -- --check` PASS, `git diff HEAD --check` PASS, `cargo clippy --locked --offline --all-targets -- -D warnings` PASS (0 warnings), `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` PASS, 34/34 combined `p01`–`p04` + integration tests PASS at stock 2 MiB stack (`RUST_MIN_STACK=2097152`), 8/8 `source_modules` PASS.
  - Sequential recheck (`logs/final-recheck2.txt`) confirmed 5 load-sensitive tests (`blueprint_journey_build_for_a_goal`, `doop_agent_observe_policy_*`, `integration_service_contract_mcp_deadline_*`, `channel_call_views_caller_and_child`, `channel_reply_final_approval_question_rejection_publishes_no_final`) PASS.
  - Confirmed pre-existing / environment-unavailable failures (left unchanged, recorded separately): `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` (zero diff overlap; pre-existing commits `2a7ff528`/`7d95b48b`), `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` (`Removals: 9.9ms/unit` local host calibration; `blueprint_apply` untouched), 8 `cloudroom_*` tests & Node/CSS/Playwright/Doop/Memory/Attribution Docker gates (no `node_modules`/`tailwindcss`/`rg`/Docker in local environment), and archived `plan/.archive/departments/11-access-rules/.../logs/11A-P02-mutation.txt` hash mismatch.
  - Evidence manifest: `logs/ABD-FINAL-R1.evidence.json`.

## Final integration status
- **Accepted (`ABD-FINAL-R1` PASS)**: combined `p01`–`p04` digest `69003ea7a4d1e0b21cad23acaaada4aa8b630baf9cc80f4383d2557e8febb46c`, Independent Final Reviewer (B) `3bb5232d-11e6-43ae-adf3-bea66a5a0013` closed cleanly, 0 open findings. No commit/push performed (awaiting user authorization).
