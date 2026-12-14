# Persistent Review Notes — Phase `p02` (`agent-builder-debugging`)

---

## ABD-P02-B1-R1

- **Identity**:
  - Review round ID: `ABD-P02-B1-R1`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` (full Phase `p02`) / `batch review`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`)
  - Phase ID: `p02`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Review-base commit: `72906233e222efa00880cb93fe84410e3c025032`
  - HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`
  - Snapshot exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`
  - Gated decision IDs: none (architecture gate N/A)
  - Authoritative plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (Revision `1`, pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); applicable plan-wide rules: `ABD-PW001 / r1`, `ABD-PW002 / r1`, `ABD-PW003 / r1`; cross-phase notices: none; freshness confirmed before and at end of review)
  - Retained evidence inspected: [logs/ABD-P02-B1-R1.evidence.json](logs/ABD-P02-B1-R1.evidence.json), [logs/p02-b1-r1-lib-tests.txt](logs/p02-b1-r1-lib-tests.txt), [logs/p02-b1-r1-sqlx-check.txt](logs/p02-b1-r1-sqlx-check.txt), [logs/p02-b1-r1-source-modules.txt](logs/p02-b1-r1-source-modules.txt), and independent reviewer run [logs/p02-b1-r1-reviewer-lib-tests.txt](logs/p02-b1-r1-reviewer-lib-tests.txt)

- **Coverage and evidence**:
  - **Requirements & guides verified**: `plan/agent-builder-debugging/README.md`, `plan/agent-builder-debugging/02-step-tool-calls.md`, `plan/agent-builder-debugging/03-run-diagnostics-tool.md` (downstream reuse contract), `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/adapters/http/pages/AGENTS.md`.
  - **All 7 Phase `p02` files reviewed in full** (preserved `p01` files excluded from scope):
    - `src/application/workflow/run_views.rs`: `MAX_TOOL_CALL_FIELD_BYTES` (4096), `ToolCallEntry`, `ToolCallTrail` (with `serde::Serialize` for `p03`), `StepView.tool_calls`, `StepView::project` clearing `tool_calls` and `truncated`.
    - `src/adapters/persistence/workflow/run_view_calls.rs`: `step_tool_calls`, `STEP_TOOL_CALLS_SQL`, `ToolCallRow::into_entry`, `truncate_utf8_bytes`, and `#[cfg(test)]` per-execution query counter. Verified SQL style (`AS` table aliases, word aliases, explicit column list, bound parameters `$1`..`$5`, tenant/run/execution scope), unique index `task_harness_runs_workflow_execution` (`migrations/20260817000000_init_schema.sql:11853`), `RunCheckpoint` / `SavedInvocation` schema (`src/application/services/harness/runs/state.rs`, `mod.rs`), multi-byte UTF-8 boundary behavior (`left(..., $4)` + `octet_length(...) > $4` in SQL + `truncate_utf8_bytes` in Rust), and error extraction from `result->'error'`.
    - `src/adapters/persistence/workflow/run_views.rs`: `step_view` pre-check via `run_levels_on`, conditional skipping of `step_tool_calls` when `!initial_visibility.is_visible()`, post-read `run_levels_on` + `view.project(visibility)` (fail-closed on mid-read demotion or content-level raise; note: mid-read promotion between `initial_levels` and `levels` would transiently return empty `tool_calls` matching pre-promotion visibility, which is fail-closed and benign).
    - `src/adapters/http/pages/workflow_runs/step.rs`: "Tool calls" section after "Output", `tool_calls_section`, `tool_call_row`, `json_text_preview`, HTML escaping (`escape_html_text` on `tool_id`, `state`, `error_code`, `error_message`, raw JSON; `json_preview` reuse for uncut JSON), CSS classes verified present in `assets/app.css`. Identified defect `ABD-P02-B1-F1` at `step.rs:201-206` where `step.truncated` still renders `"Some lists here are cut at 50 entries."` even when only a tool call payload was cut at 4 KiB.
    - `src/adapters/http/routes/workflows/ui/runs/pages_tests.rs`, `src/adapters/persistence/workflow/lease_tests.rs`, `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs`: verified all 5 `run_step_tool_calls_` DB-backed tests (using `OwnDatabase`-isolated `Fixture`), HTML escaping assertions, and no removed/renamed pre-existing tests.
  - **Callers & equivalent surfaces verified** via `trail grep`: `StepView`, `step_view` (HTTP routes `src/adapters/http/routes/workflows/ui/runs/mod.rs:933` and `history.rs:12`, plus tests), `json_preview` (`src/adapters/http/pages/workflow_runs/detail.rs:13`), `run_levels_on` (`src/adapters/persistence/view_visibility.rs:39`), `reader_level` (`src/adapters/persistence/participant.rs:540`), and `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs:215`.
  - **Checks executed independently by Reviewer (B)**:
    - `bash snapshot.sh ...` — PASS (digest `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869` matched before and after review).
    - `python3 check-evidence.py .../ABD-P02-B1-R1.evidence.json --expect-artifact 3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869` — PASS (`{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 3}`).
    - `cargo fmt --check` — PASS.
    - `git diff HEAD --check` — PASS.
    - Verified all 20 Tailwind/daisyUI classes added in `step.rs` already exist in `assets/app.css` (`missing: []`).
    - Dedicated temporary DB `open_bots_step_tool_calls_p02_rev` (created and dropped cleanly): `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- run_step_tool_calls_ workflow_runs:: knowledge_view_ reconciliation_is_offered_as_an_annotation_and_a_step_shows_usage_and_receipts` — PASS (`25 passed; 0 failed`; log: [logs/p02-b1-r1-reviewer-lib-tests.txt](logs/p02-b1-r1-reviewer-lib-tests.txt)).
  - **Author logs inspected (not re-executed by Reviewer)**: `logs/p02-b1-r1-sqlx-check.txt` (`cargo sqlx prepare --check -- --all-targets`, PASS) and `logs/p02-b1-r1-source-modules.txt` (`cargo test --locked --offline --test source_modules`, 8 passed).
  - **Unexercised / unavailable checks**:
    - `P02-MANUAL` (manual browser verification against a live dev server with the historical failed Builder run): `NOT EXERCISED` (documented honestly in `ABD-P02-B1-R1.evidence.json` and `TASK.md`).
    - `generated_css_is_current` (`node_modules/.bin/tailwindcss`): binary not installed in this checkout; mitigated by verifying every added class in `step.rs` is already present in `assets/app.css`.

- **Outcome**:
  - **Changes required** for artifact digest `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`.
  - Actionable defects: `ABD-P02-B1-F1` (medium, `step.rs:201-206` misleading truncation copy when only a tool call payload is cut at 4 KiB).
  - Optional suggestions: `ABD-P02-B1-F2` (low, `MAX_STEP_ITEMS` constant interpolation in `step.rs:219` and HTML order assertion in `run_step_tool_calls_renders_ordered_trail_and_inline_errors`).

- **Process and instruction feedback**:
  - Batch size (`B1` covering all of Phase `p02`, 7 files) was cohesive and fully reviewable in one pass without light areas.
  - Omitting an architecture gate was appropriate: the phase adds a bounded read over existing `task_harness_runs.checkpoint` using the existing `run_levels_on` / `payload_restricted` mechanism without schema, transaction, or permission model changes.
  - `TASK.md`'s acceptance mapping, contract impact, decisions (especially `ABD-P02-D3` explaining why the `#[cfg(test)]` query counter is used instead of a table lock), and `ABD-P02-B1-R1.evidence.json` were clear and matched actual code.
  - Candidate instruction change: none supported; root `AGENTS.md` ("Docs and UI copy state what is enforced") already covers `ABD-P02-B1-F1`.

---

## ABD-P02-B1-R2

- **Identity**:
  - Review round ID: `ABD-P02-B1-R2`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
  - Batch / stage: `B1` / `correction recheck` (for `ABD-P02-B1-F1`, `ABD-P02-B1-F2`)
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`)
  - Phase ID: `p02`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Review-base commit: `72906233e222efa00880cb93fe84410e3c025032`
  - HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Artifact digest: `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`
  - Snapshot exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`
  - Gated decision IDs: none (architecture gate N/A)
  - Authoritative plan coordination: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (Revision `1`, pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); freshness confirmed before and after recheck)
  - Retained evidence inspected: [logs/ABD-P02-B1-R2.evidence.json](logs/ABD-P02-B1-R2.evidence.json), [logs/p02-b1-r2-lib-tests.txt](logs/p02-b1-r2-lib-tests.txt), independent reviewer run [logs/p02-b1-r2-reviewer-lib-tests.txt](logs/p02-b1-r2-reviewer-lib-tests.txt), plus reused unaffected R1 evidence (`logs/p02-b1-r1-sqlx-check.txt`, `logs/p02-b1-r1-source-modules.txt`, `logs/p02-b1-r1-reviewer-lib-tests.txt`)

- **Coverage and evidence**:
  - **Correction delta reviewed in full**:
    - `src/adapters/http/pages/workflow_runs/step.rs`: verified `truncation_footer` (lines 213-238) across all 4 truth-table cases (`payload_cut`, `step.tool_calls.truncated`, `other_list_at_cap`) — no branch makes a false claim about list truncation when only tool call payloads are cut, and `tool_calls_section` (line 243) now interpolates `MAX_STEP_ITEMS`. No new Tailwind classes introduced.
    - `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs`: verified new decisive assertions in `run_step_tool_calls_renders_ordered_trail_and_inline_errors` (`read_at < plan_at && plan_at < apply_at`) and `run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql` (asserts `"Some tool call payloads here are cut at 4 KiB."` and `!html.contains("Some lists here are cut at 50 entries.")`).
  - **Reused unaffected R1 evidence**: no SQL queries, persistence logic, `StepView` contract, or module tree changed between R1 and R2, so R1 inspection of `src/application/workflow/run_views.rs`, `src/adapters/persistence/workflow/run_view_calls.rs`, `src/adapters/persistence/workflow/run_views.rs`, `src/adapters/http/routes/workflows/ui/runs/pages_tests.rs`, `src/adapters/persistence/workflow/lease_tests.rs`, `logs/p02-b1-r1-sqlx-check.txt`, `logs/p02-b1-r1-source-modules.txt`, and `knowledge_view_` tests (`logs/p02-b1-r1-reviewer-lib-tests.txt`) remains valid.
  - **Checks executed independently by Reviewer (B)**:
    - `bash snapshot.sh ...` — PASS (digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3` matched before and after recheck).
    - `python3 check-evidence.py .../ABD-P02-B1-R2.evidence.json --expect-artifact 4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3` — PASS (`{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 3}`).
    - `cargo fmt --check && git diff HEAD --check` — PASS.
    - Dedicated temporary DB `open_bots_step_tool_calls_p02_rev` (created and dropped cleanly): `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- run_step_tool_calls_ workflow_runs:: reconciliation_is_offered_as_an_annotation_and_a_step_shows_usage_and_receipts` — PASS (`8 passed; 0 failed`; log: [logs/p02-b1-r2-reviewer-lib-tests.txt](logs/p02-b1-r2-reviewer-lib-tests.txt)).
  - **Unexercised / unavailable checks**:
    - `P02-MANUAL` (manual browser check on historical failed run's `draft` step): remains `NOT EXERCISED` in offline run (recorded in `ABD-P02-B1-R2.evidence.json`).
    - `generated_css_is_current` (`node_modules/.bin/tailwindcss`): binary unavailable locally; no new CSS classes added in R2.

- **Outcome**:
  - **PASS** for artifact digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`.
  - Resolved findings: `ABD-P02-B1-F1` (fixed), `ABD-P02-B1-F2` (fixed). No open actionable defects or optional suggestions remain.

- **Process and instruction feedback**:
  - Single-round correction recheck was crisp, minimal, and fast (reuse of compiled lib test binary and unaffected R1 checks worked cleanly). No additional instruction changes supported.
