# Agent Review Findings — `agent-builder-debugging` Phase `p03`

## ABD-P03-B1-F1

- **ID and context:**
  - Finding ID: `ABD-P03-B1-F1`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md)
  - Batch / stage: `B1` / batch review (`ABD-P03-B1-R1`)
  - Review-round note ID: `ABD-P03-B1-R1`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree / commit / digest: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, base/HEAD `72906233e222efa00880cb93fe84410e3c025032`, digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
- **Classification:**
  - Kind: **Actionable defect**
  - Severity: **High**
  - Category: **Security / Correctness**
- **Evidence:**
  - Files/lines: `src/adapters/persistence/workflow/run_diagnostics.rs:126-161`
  - Observed vs required behavior:
    `read_run_diagnostics` executes in PostgreSQL's default `READ COMMITTED` isolation. It reads `target.content_level` and `target.content_exact` once in `resolve_target_on` (`:127`), checks `target_level <= max_readable` (`:140`), calls `absorb_content_on` (`:148`), and only afterward calls `load_diagnostics_on` (`:156`), which queries `workflow_executions`, `task_attempts`, and `task_harness_runs.checkpoint` (`step_tool_calls_on`) under fresh `READ COMMITTED` statement snapshots without re-checking the target run's `content_level` / `content_exact` or the caller's `destination_level_on`.
    Because `DiagnosticsQuery::ById` admits live (`running` / `waiting`) runs in the unit subtree, a target run that concurrently raises `workflow_runs.content_level` (e.g. `L0 -> L5`) or lowers `content_exact` (`true -> false`) and commits its checkpoint tool result between `:127` and `:156` will have its higher-level / unaccounted tool call trail returned to a lower-level caller while bypassing `knowledge.audience_below_content` and leaving the caller's `content_level` / `content_exact` stale. Similarly, a lower-clearance human joining the caller's thread between `:134` and `:158` is not re-checked before returning diagnostics.
    Compare with Phase `p02`'s `step_view` (`src/adapters/persistence/workflow/run_views.rs:536-625`), which explicitly checks `run_levels_on` both before and after `step_tool_calls`, and `src/AGENTS.md` ("Claims need proof; labels need enforcement": *"A check made on a value holds only for that value. Re-reading it afterwards needs the check again; otherwise use the checked copy."*).
  - Impact: Knowledge-level boundary bypass and stale caller `content_level` / `content_exact` watermark when diagnosing an active target run.
  - Direction and verification gap:
    Keep the initial pre-check before `load_diagnostics_on` (so disallowed targets do not touch `task_harness_runs`), then re-read the target run's `(content_level, content_exact)` and re-compute `destination_level_on` **after** `load_diagnostics_on` inside the same transaction, refuse with `knowledge.audience_below_content` (and roll back) if `destination < caller_levels.content()` or `post_target_level > caller_levels.ceiling().min(destination)`, and call `absorb_content_on` using the post-read `(post_target_level, post_target_exact)` before committing. Because every producer updates `workflow_runs.(content_level, content_exact)` before or in the same transaction as `task_harness_runs.checkpoint` and both columns are monotonic, the post-read check bounds every tool call returned by `load_diagnostics_on`. Add a DB-backed regression test covering a live target whose `content_level` rises / `content_exact` lowers across the read window.
- **Instruction lesson:**
  - Violated guidance: `src/AGENTS.md` ("Claims need proof; labels need enforcement" — re-check monotonic visibility after reading child payloads under `READ COMMITTED`, matching `p02`'s `step_view`).
  - Candidate improvement: No new repository rule needed; existing `src/AGENTS.md` rule directly covers this.
- **Resolution history:**
  - `2026-12-13` (`ABD-P03-B1-R1`): Opened against digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`.
  - `2026-12-13` (`ABD-P03-B1-R2`): **Fixed** in digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`. `src/adapters/persistence/workflow/run_diagnostics.rs:216-250` retains the pre-read visibility check before `load_diagnostics_on`, re-reads target `(content_level, content_exact)` and re-evaluates `target_visible_on` (including `destination_level_on`) after `load_diagnostics_on` inside the same transaction, rolls back with `knowledge.audience_below_content` if disallowed, and absorbs the post-read `(post_level, post_exact)` before commit. Independently verified via `run_diagnostics_tool_post_read_recheck_blocks_concurrent_level_rise_and_absorbs_allowed_rise` ([logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt)).

---

## ABD-P03-B1-F2

- **ID and context:**
  - Finding ID: `ABD-P03-B1-F2`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md)
  - Batch / stage: `B1` / batch review (`ABD-P03-B1-R1`)
  - Review-round note ID: `ABD-P03-B1-R1`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree / commit / digest: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, base/HEAD `72906233e222efa00880cb93fe84410e3c025032`, digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
- **Classification:**
  - Kind: **Actionable defect**
  - Severity: **Medium**
  - Category: **Correctness**
- **Evidence:**
  - Files/lines: `src/adapters/persistence/workflow/run_diagnostics.rs:320-343, 401-410`
  - Observed vs required behavior:
    `load_diagnostics_on` collects `terminal_failure_code` from any attempt on `target.terminal_execution_id` and `fallback_failure_code` from any attempt on any step, and unconditionally sets `RunDiagnostics::failure_code = terminal_failure_code.or(fallback_failure_code)` regardless of `target.state`:
    1. By schema constraint `workflow_run_terminal_execution_shape` (`migrations/20260817000000_init_schema.sql:6184`), a **succeeded** run also has `terminal_execution_id IS NOT NULL`. If its terminal step failed attempt 1 with a retryable error (e.g. `workflow.operation_deadline`) and succeeded on attempt 2, `read_run_diagnostics` reports `state: "succeeded"` alongside a non-null top-level `failure_code: "workflow.operation_deadline"`.
    2. A `running` or `waiting` run with a prior retried attempt similarly reports a top-level `failure_code` via `fallback_failure_code`.
    3. On a `failed` run with > `MAX_STEP_ITEMS` (50) steps where `terminal_execution_id` is truncated out of `step_rows`, or whose terminal step has no `workflow_failure_code`, `fallback_failure_code` substitutes an unrelated earlier step's retried failure code as the run's failure code.
  - Impact: Directly contradicts `03-run-diagnostics-tool.md` §Tool ("run state, finish time and failure code") and §2 ("report only what the diagnostics say") by reporting stale retryable failures as top-level failure codes on succeeded/running runs or misattributing failures on failed runs.
  - Direction and verification gap:
    Set top-level `RunDiagnostics::failure_code` only when `target.state == "failed"`, derived strictly from the latest failed attempt of `target.terminal_execution_id` (querying `target.terminal_execution_id`'s latest failed attempt directly if `step_rows` did not include it due to truncation, instead of falling back to an unrelated step). Add a DB-backed test verifying that a succeeded run with a retried failed attempt reports `failure_code: None` at the run level while retaining the attempt-level failure record.
- **Instruction lesson:**
  - Cause: Assumed `terminal_execution_id` is set only for failed runs and treated any attempt failure code as a run-level failure code.
  - Candidate improvement: No repository instruction change supported.
- **Resolution history:**
  - `2026-12-13` (`ABD-P03-B1-R1`): Opened against digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`.
  - `2026-12-13` (`ABD-P03-B1-R2`): **Fixed** in digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`. `src/adapters/persistence/workflow/run_diagnostics.rs:403-414, 506-520` now populates top-level `RunDiagnostics::failure_code` only when `target.state == "failed"`, querying `TERMINAL_FAILURE_CODE_SQL` directly against `target.terminal_execution_id` (unaffected by step/attempt truncation or earlier retried attempts). Independently verified via `run_diagnostics_tool_succeeded_run_with_retried_failure_has_no_top_level_failure_code` ([logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt)).

---

## ABD-P03-B1-F3

- **ID and context:**
  - Finding ID: `ABD-P03-B1-F3`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md)
  - Batch / stage: `B1` / batch review (`ABD-P03-B1-R1`)
  - Review-round note ID: `ABD-P03-B1-R1`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree / commit / digest: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, base/HEAD `72906233e222efa00880cb93fe84410e3c025032`, digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
- **Classification:**
  - Kind: **Actionable defect**
  - Severity: **Medium**
  - Category: **Concurrency / Reliability**
- **Evidence:**
  - Files/lines: `src/adapters/persistence/workflow/run_diagnostics.rs:90-162`
  - Observed vs required behavior:
    Unlike every other persistence writer that mutates `workflow_runs` under a live fence (`history_reader.rs`, `memory_steps.rs`, `knowledge_checkpoint.rs`, `memory_tool_checkpoint.rs`, `workflow_tool_calls.rs`, `channel_call_dispatch.rs`), `read_run_diagnostics`:
    1. Does not call `lease::lock_fence` (which enforces the canonical `companies -> workflow_runs -> workflow_executions -> background_tasks` lock order, verifies `matches_fence`, and installs PostgreSQL `lock_timeout` / `statement_timeout` via `set_server_timeouts`).
    2. Has no outer transaction timeout (`WriteBound` or `tokio::time::timeout`), leaving its `FOR UPDATE` lock wait and multi-step diagnostics queries unbounded at the persistence boundary (`src/AGENTS.md`: *"Bound work at every external boundary"*).
    3. Has no test exercising a stale/expired fence (`OwnershipLost`).
  - Impact: An un-timed `FOR UPDATE` or heavy checkpoint read can stall indefinitely without PostgreSQL server-side `lock_timeout` / `statement_timeout`, and diverges from the repository's canonical fenced-writer protocol.
  - Direction and verification gap:
    Wrap `read_run_diagnostics`'s transaction in a bounded timeout (e.g. `WriteBound` or `tokio::time::timeout` + `lease::lock_fence` with a bounded server timeout) and check `require_live_fence` before committing. Add a focused test confirming a stale/expired fence returns `OwnershipLost` without raising `content_level`.
- **Instruction lesson:**
  - Violated guidance: `src/AGENTS.md` ("Bound work at every external boundary") and `src/adapters/persistence/AGENTS.md` ("Preserve the existing correctness guards").
  - Candidate improvement: No new rule needed; existing `src/AGENTS.md` and `src/adapters/persistence/AGENTS.md` rules cover this.
- **Resolution history:**
  - `2026-12-13` (`ABD-P03-B1-R1`): Opened against digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`.
  - `2026-12-13` (`ABD-P03-B1-R2`): **Fixed** in digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`. `src/adapters/persistence/workflow/run_diagnostics.rs:140-176, 248-250` wraps the transaction in `WriteBound::start("workflow.run_diagnostics", LeasePolicy::new(Duration::from_secs(6))?)`, acquires the canonical fence via `lease::lock_fence(tx, fence, bound.server_timeout())` (installing server `lock_timeout`/`statement_timeout`), checks `require_live_fence` before and after loading diagnostics, and fails closed on `Attempt::Ambiguous`. Independently verified via `run_diagnostics_tool_stale_fence_returns_ownership_lost_without_raising_level` ([logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt)).

---

## ABD-P03-B1-F4

- **ID and context:**
  - Finding ID: `ABD-P03-B1-F4`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md)
  - Batch / stage: `B1` / batch review (`ABD-P03-B1-R1`)
  - Review-round note ID: `ABD-P03-B1-R1`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree / commit / digest: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, base/HEAD `72906233e222efa00880cb93fe84410e3c025032`, digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
- **Classification:**
  - Kind: **Optional suggestion**
  - Severity: **Low**
  - Category: **Verification / Maintainability**
- **Evidence:**
  - Files/lines:
    - `src/adapters/persistence/workflow/run_diagnostics_tests.rs:5, 472-541`
    - `src/adapters/persistence/workflow/run_diagnostics.rs:76-162, 303-411`
    - `src/application/workflow/run_diagnostics.rs:242-325`
  - Observed vs preferred:
    1. `run_diagnostics_tests.rs:5` doc comment states *"sibling, parent, foreign-company, and missing runs return identical uniform refusals"*, whereas `run_diagnostics_tool_refuses_sibling_parent_and_missing_runs_identically` tests sibling, parent, and missing runs only (no foreign-company run). Adding a foreign-company run assertion (or trimming the comment) keeps test claims accurate.
    2. All `run_diagnostics_tests.rs` fixtures attach runs to a desk (`RelatedAssociation::Channel` / `on_thread(desk, thread)`), not to an agent's direct address (`channel_id IS NULL, principal_id = Some(...)`), which is how the shipped Agent Builder is reached in production. Adding a direct-address `latest_failed` check would strengthen production-surface coverage.
    3. `serialize_bounded` (84 lines, 4 levels of nesting), `read_run_diagnostics` (87 lines), and `load_diagnostics_on` (109 lines) slightly exceed `src/AGENTS.md`'s ~80-line guideline; extracting pure helpers (`omit_results`, `omit_arguments`, `build_attempt_diagnostics`) would improve readability without adding async frames.
- **Instruction lesson:**
  - Observation: Minor doc/fixture accuracy and function-size polish. No instruction change supported.
- **Resolution history:**
  - `2026-12-13` (`ABD-P03-B1-R1`): Opened (optional suggestion; non-blocking) against digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`.
  - `2026-12-13` (`ABD-P03-B1-R2`): **Fixed** in digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`. Added foreign-company run assertion to `run_diagnostics_tool_refuses_sibling_parent_and_missing_runs_identically` (`run_diagnostics_tests.rs:521-579`), added direct-address Builder test `run_diagnostics_tool_latest_failed_works_on_direct_address_builder_runs` (`:1165-1200`), and extracted pure helpers (`encode_diagnostics`, `omit_results`, `omit_arguments`, `omit_error_messages`, `trim_oldest_to_fit`, `target_visible_on`, `build_attempt_diagnostics`). Independently verified in [logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt).
