# Agent Review Notes — `agent-builder-debugging` Phase `p03`

## ABD-P03-B1-R1

- **Identity:**
  - Review-round ID: `ABD-P03-B1-R1`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` / batch review
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Review-base commit: `72906233e222efa00880cb93fe84410e3c025032`
  - HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467` (confirmed via `snapshot.sh` before review and again before returning; exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`)
  - Gated decision IDs: N/A (no architecture gate held)
  - Authoritative plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (revision `1`; applicable plan-wide notices `ABD-PW001..003 / r1`; cross-phase notices: none; pinned evidence [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness rechecked before returning — byte-identical)

- **Coverage and evidence:**
  - Original requirements inspected: `plan/agent-builder-debugging/README.md`, `plan/agent-builder-debugging/03-run-diagnostics-tool.md`, and applicable guides (`AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/adapters/http/pages/AGENTS.md`).
  - Full diff inspected across all 30 `p03`-touched files (including the 3 new files `src/application/workflow/run_diagnostics.rs`, `src/adapters/persistence/workflow/run_diagnostics.rs`, `src/adapters/persistence/workflow/run_diagnostics_tests.rs`, plus shared files `builtin_agent_library.rs`, `provisioning.rs`, `agent_context.rs`, `run_view_calls.rs`, and `migrations/20260817000000_init_schema.sql`).
  - Exhaustive wiring audit performed: grepped all occurrences of `GoalStatus`, `goal.status`, `goal_status`, `AgentBuiltinTool::`, `ToolKind::`, `AgentActionTools::new`, `APPLY_BLUEPRINT`, `agent_builder_definition`, `workflow_run_scopes`, `workflow_history_consumptions`, `absorb_content_on`, `destination_level_on`, `tool_accounting`, and `lock_fence`. Every `GoalStatus` wiring site has a matching `ReadRunDiagnostics` / `RunDiagnostics` counterpart, and `src/infra/workflow.rs:278` wires `.with_run_diagnostics(...)` in production.
  - Knowledge-level and schema mechanism audited against `src/adapters/persistence/workflow/knowledge.rs`, `history_reader.rs`, `knowledge_checkpoint.rs`, `memory_tool_checkpoint.rs`, `channel_call_dispatch.rs`, `agent_history/frozen.rs`, `agent_history/checkpoint.rs`, `checkpoint_updates.rs`, `lease.rs`, `run_scopes.rs`, `run_views.rs`, and `migrations/20260817000000_init_schema.sql`.
    - Confirmed `unit_reaches(company, target_unit, caller_unit)` argument order matches `target_unit` at or below `caller_unit`.
    - Confirmed `workflow_history_consumptions` is attempt-scoped for `context.history` and that `workflow_runs.(content_level, content_exact)` via `knowledge::absorb_content_on` is the authoritative run-level consumption watermark propagated to `agent_history_exchanges` and outbound release gates.
    - Challenged `READ COMMITTED` snapshot consistency between `resolve_target_on` and `load_diagnostics_on` -> found **TOCTOU knowledge-level/exactness leak** on active target runs (`ABD-P03-B1-F1`).
    - Challenged `RunDiagnostics::failure_code` derivation against `workflow_run_terminal_execution_shape` -> found **stale failure code reported on succeeded/running runs and misattributed on truncated failed runs** (`ABD-P03-B1-F2`).
    - Challenged transaction locking/timeout against sibling fenced writers -> found **missing `lease::lock_fence` and unbounded transaction timeout** (`ABD-P03-B1-F3`).
  - Evidence manifest & acceptance mapping checked:
    - `check-evidence.py` validated [logs/ABD-P03-B1-R1.evidence.json](logs/ABD-P03-B1-R1.evidence.json) against digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467` (`PASS: 3, NOT EXERCISED: 1, FAIL: 0`).
    - Inspected author logs: [logs/p03-b1-r1-lib-tests.txt](logs/p03-b1-r1-lib-tests.txt) (`24 passed`), [logs/p03-b1-r1-sqlx-check.txt](logs/p03-b1-r1-sqlx-check.txt), [logs/p03-b1-r1-source-modules.txt](logs/p03-b1-r1-source-modules.txt) (`8 passed`).
    - Independently executed by Reviewer (B):
      - `cargo fmt --all -- --check`: **PASS**
      - `git diff HEAD --check`: **PASS**
      - `python3 scripts/workflow-sample-boundary.py`: **PASS**
      - Focused DB-backed suite against fresh temporary database `open_bots_review_p03` (created and dropped cleanly), covering `run_diagnostics_tool_`, `p02`'s `run_step_tool_calls_` (verifying the shared `step_tool_calls_on` extraction), `agent_builder_is_granted`, `library_builder_copy_keeps_its_grants_on_an_explicit_model`, `library_builder_copy_parks_its_apply_for_the_copier_and_applies_as_them`, `autonomous_agent_authoring_catalog_builtin_choices`, and `exactness`: **PASS** (`28 passed; 0 failed`, log: [logs/p03-b1-r1-reviewer-tests.txt](logs/p03-b1-r1-reviewer-tests.txt)).
    - Unrelated failure observed during `python3 scripts/check-workflow-evidence.py --available-manifests`: failed on an archived manifest outside `p03` (`evidence hash mismatch: logs/11A-P02-mutation.txt` under `plan/.archive/departments/11-access-rules/...`); left unchanged and not treated as acceptance-blocking for `p03`.
    - Remaining unexercised / gap items:
      - `P03-MANUAL` (live dev-server Builder Q&A) is `NOT EXERCISED` in offline automated runs (properly labeled in `TASK.md` and evidence manifest).
      - No tests yet cover the live-target TOCTOU post-read check (`ABD-P03-B1-F1`), succeeded-run-after-retry `failure_code` (`ABD-P03-B1-F2`), or expired-fence `OwnershipLost` (`ABD-P03-B1-F3`).
      - Minor stand-in / doc-accuracy gaps noted in `ABD-P03-B1-F4` (desk-only fixtures vs direct-address Builder, foreign-company claim in test module doc comment).
  - Parts reviewed lightly: none; all `p03` files and direct callers were reviewed thoroughly.

- **Outcome:**
  - **Changes required** for digest `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`.
  - Actionable defects: [ABD-P03-B1-F1](agent-review-findings.md#abd-p03-b1-f1) (High), [ABD-P03-B1-F2](agent-review-findings.md#abd-p03-b1-f2) (Medium), [ABD-P03-B1-F3](agent-review-findings.md#abd-p03-b1-f3) (Medium).
  - Optional suggestions: [ABD-P03-B1-F4](agent-review-findings.md#abd-p03-b1-f4) (Low).

- **Process and instruction feedback:**
  - Batch size (`B1` covering all of `p03` end-to-end) was well-scoped and thoroughly reviewable in a single pass. Skipping an architecture gate was appropriate since the phase reuses established built-in, unit-reach, knowledge-absorption, and `p02` trail patterns.
  - The `GoalStatus` wiring audit and `TASK.md` acceptance/impact tables were clear and accurate, except the test doc comment on foreign-company runs (`ABD-P03-B1-F4`).
  - No new repository instruction change is supported; existing `src/AGENTS.md` rules ("Claims need proof; labels need enforcement" and "Bound work at every external boundary") already address `ABD-P03-B1-F1` and `ABD-P03-B1-F3`.

---

## ABD-P03-B1-R2

- **Identity:**
  - Review-round ID: `ABD-P03-B1-R2`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` / correction recheck (addressing `ABD-P03-B1-F1..F4`)
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
  - Phase ID: `p03`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Review-base commit: `72906233e222efa00880cb93fe84410e3c025032`
  - HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b` (confirmed via `snapshot.sh` before review and again before returning; exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`)
  - Gated decision IDs: N/A
  - Authoritative plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (revision `1`; applicable plan-wide notices `ABD-PW001..003 / r1`; cross-phase notices: none; pinned evidence [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness rechecked before returning — byte-identical)

- **Coverage and evidence:**
  - Rechecked all three files changed since `ABD-P03-B1-R1`:
    - `src/adapters/persistence/workflow/run_diagnostics.rs` (lines 1–531): verified `WriteBound` + `lease::lock_fence` + pre/post `require_live_fence` (`ABD-P03-B1-F3`), pre-read and post-read `(content_level, content_exact)` + `target_visible_on` (`destination_level_on`) before `absorb_content_on` (`ABD-P03-B1-F1`), and `target.state == "failed"` + `TERMINAL_FAILURE_CODE_SQL` (`ABD-P03-B1-F2`).
    - `src/application/workflow/run_diagnostics.rs` (lines 1–457): verified extracted pure helpers (`encode_diagnostics`, `omit_results`, `omit_arguments`, `omit_error_messages`, `trim_oldest_to_fit`) preserve exact stage-1/2/3 truncation behavior (`ABD-P03-B1-F4`).
    - `src/adapters/persistence/workflow/run_diagnostics_tests.rs` (lines 470–1200): verified all 4 new/extended regression tests exercise production persistence paths with decisive assertions for `ABD-P03-B1-F1..F4`.
  - Reused unaffected `ABD-P03-B1-R1` coverage for the 27 unchanged `p03` wiring/schema/catalog/runtime/sample-boundary files (`GoalStatus` counterpart audit, `scripts/workflow-sample-boundary.py`).
  - Evidence manifest & logs inspected:
    - `check-evidence.py` validated [logs/ABD-P03-B1-R2.evidence.json](logs/ABD-P03-B1-R2.evidence.json) against digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b` (`PASS: 3, NOT EXERCISED: 1, FAIL: 0`).
    - Inspected author logs: [logs/p03-b1-r2-lib-tests.txt](logs/p03-b1-r2-lib-tests.txt) (`19 passed`), [logs/p03-b1-r2-sqlx-check.txt](logs/p03-b1-r2-sqlx-check.txt), [logs/p03-b1-r2-source-modules.txt](logs/p03-b1-r2-source-modules.txt) (`8 passed`).
  - Independently executed by Reviewer (B):
    - `cargo fmt --all -- --check`: **PASS**
    - `git diff HEAD --check`: **PASS**
    - Focused DB-backed suite against fresh temporary database `open_bots_review_p03_r2` (created and dropped cleanly): **PASS** (`20 passed; 0 failed`, log: [logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt)), exercising all 11 `run_diagnostics_tool_` tests (including the 4 new R2 tests), all 5 `p02` `run_step_tool_calls_` tests, `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`, `library_builder_copy_keeps_its_grants_on_an_explicit_model`, `autonomous_agent_authoring_catalog_builtin_choices_do_not_offer_builder_or_slots`, and `memory_access_level_every_step_kind_and_tool_target_is_classified`.
  - Remaining non-automated item: `P03-MANUAL` (live dev-server Builder Q&A) remains `NOT EXERCISED` in offline automated verification (explicitly recorded in `TASK.md` and `ABD-P03-B1-R2.evidence.json`).

- **Outcome:**
  - **PASS** for artifact digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`.
  - All actionable findings (`ABD-P03-B1-F1`, `ABD-P03-B1-F2`, `ABD-P03-B1-F3`) and optional suggestion (`ABD-P03-B1-F4`) are verified fixed; no open defects remain.

- **Process and instruction feedback:**
  - Single-round correction cleanly addressed every actionable finding and optional polish with targeted, deterministic DB-backed regression tests. No new instruction change supported.
