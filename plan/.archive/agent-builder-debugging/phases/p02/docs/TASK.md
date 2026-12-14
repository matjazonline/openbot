# Phase p02 — Show a step's tool calls

## Metadata
- **Phase ID**: `p02`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Record root**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/phases/p02/docs`
- **Root / Author (A)**: conversation `75de420e-595a-45e4-97db-0babcafec1bf`, actual settings: Gemini 4 Neon (High)
- **Reviewer (B)**: conversation `5dfd6a1c-9e7d-400b-8540-026e8d3a1f16`, actual settings: `Model: "inherit"` (Gemini 4 Neon (High))
- **Worktree / branch**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
- **Starting commit**: `72906233e222efa00880cb93fe84410e3c025032`
- **Review base**: `72906233e222efa00880cb93fe84410e3c025032`
- **Current HEAD**: `72906233e222efa00880cb93fe84410e3c025032`
- **Artifact digest (`ABD-P02-B1-R2`)**: `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3` (prior `ABD-P02-B1-R1`: `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`)
- **Snapshot exclusions**: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`
- **Preserved pre-existing changes**: accepted Phase `p01` working-tree edits (8 files, accepted under `ABD-P01-B1-R1`, digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`)
- **Authoritative coordination**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (last checked revision: `1`; pinned extract: `logs/coordination-rev1.md`; applicable plan-wide rules: `ABD-PW001 / r1`, `ABD-PW002 / r1`, `ABD-PW003 / r1`; cross-phase notices: none; status: acknowledged)
- **Prerequisites**: `p01` accepted in phase (`ABD-P01-B1-R1`, digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`); `p03` will reuse `p02`'s `ToolCallTrail` and `step_tool_calls`
- **Owned paths / contracts**:
  - `src/application/workflow/run_views.rs`
  - `src/adapters/persistence/workflow/run_view_calls.rs`
  - `src/adapters/persistence/workflow/run_views.rs`
  - `src/adapters/http/pages/workflow_runs/step.rs`
  - `src/adapters/http/routes/workflows/ui/runs/pages_tests.rs`
  - `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs` (new)
  - `src/adapters/persistence/workflow/lease_tests.rs` (mounts `run_step_tool_calls_tests`)
- **Resources**: temporary Postgres test DB `open_bots_step_tool_calls_p02` (created and dropped cleanly after run)
- **Status**: `accepted in phase` (`ABD-P02-B1-R2` PASS for digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`; `ABD-P02-B1-F1` and `ABD-P02-B1-F2` fixed and verified)
- **Architecture gate**: Not required (read-only view over existing `task_harness_runs.checkpoint` table using existing `payload_restricted` / `run_levels_on` authorization; no schema, transaction, or permission model change).

## Requirements
- [plan/agent-builder-debugging/README.md](../../../README.md)
- [plan/agent-builder-debugging/02-step-tool-calls.md](../../../02-step-tool-calls.md)
- Applicable guides: `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, `src/adapters/http/pages/AGENTS.md`

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| P02-AC1 (`02-step-tool-calls.md` §1, §4, Focused checks) | `PostgresPersistence::step_view` + `run_step_body` on multi-turn checkpoint with completed calls and `blueprint.invalid` error result (with hostile `<script>` markup) | Entries returned in `(turn, ordinal)` oldest-first order; `error_code` & `error_message` extracted; HTML renders "Tool calls" after "Output", error code/message visible before `<details>`, hostile markup escaped | `run_step_tool_calls_renders_ordered_trail_and_inline_errors`, `reconciliation_is_offered_as_an_annotation_and_a_step_shows_usage_and_receipts` (`logs/p02-b1-r1-lib-tests.txt`) | PASS |
| P02-AC2 (`02-step-tool-calls.md` §1, Focused checks) | Checkpoint call with `state = "prepared"` (`result: null`) and a saved turn call not yet in `invocations[]` (`state = "pending"`) | `result == None`, `result_truncated == false`, states preserved (`prepared`, `pending`); HTML renders both states and `"No result recorded yet."` | `run_step_tool_calls_without_result_shows_state` (`logs/p02-b1-r1-lib-tests.txt`) | PASS |
| P02-AC3 (`02-step-tool-calls.md` §2, Focused checks) | Call with >4 KiB ASCII `arguments` and >4 KiB multi-byte UTF-8 error `result` | Cut in SQL before leaving DB; Rust strings <= `MAX_TOOL_CALL_FIELD_BYTES` (4096), `arguments_truncated`/`result_truncated` true, `StepView.truncated == true`, `error_code`/`error_message` preserved, HTML shows `"Arguments (prefix)"`, `"Result (prefix)"`, `"Prefix shown (cut at 4 KiB)."` | `run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql` (`logs/p02-b1-r1-lib-tests.txt`) | PASS |
| P02-AC4 (`02-step-tool-calls.md` §2, Focused checks) | Checkpoint with 52 calls across 4 turns (> `MAX_STEP_ITEMS = 50`) | Returns oldest 50 entries (`tool_00`..`tool_49`), sets `tool_calls.truncated == true` and `StepView.truncated == true`, HTML states `"Tool calls cut at 50 entries."` | `run_step_tool_calls_over_max_step_items_sets_truncated` (`logs/p02-b1-r1-lib-tests.txt`) | PASS |
| P02-AC5 (`02-step-tool-calls.md` §3, Focused checks) | Restricted member (`access_level = 0`, run `content_level = L5`) vs owner calling `step_view`, plus `StepView::project` mid-read demotion | Per-execution `step_tool_calls_query_count` stays unchanged (`0` delta) for restricted viewer (proving `step_tool_calls` query is not run), `payload_restricted == true`, `tool_calls` empty, HTML hides classified payloads; owner increments counter (`+1`) and loads trail; `StepView::project` clears `tool_calls` | `run_step_tool_calls_restricted_viewer_gets_no_trail_and_skips_query`, `knowledge_view_current_run_and_step_stamp_controls_payloads`, `knowledge_view_competing_readers_demotion_and_content_raise_use_final_facts` (`logs/p02-b1-r1-lib-tests.txt`) | PASS |
| P02-AC6 (`AGENTS.md` gates) | New test module `run_step_tool_calls_tests.rs` + SQL offline cache check | `cargo sqlx prepare --check -- --all-targets` and all 8 `source_modules` checks pass | `logs/p02-b1-r1-sqlx-check.txt`, `logs/p02-b1-r1-source-modules.txt` | PASS |
| P02-MANUAL (`02-step-tool-calls.md` §Focused checks) | Live dev server step page check on failed run's `draft` step | Manual browser verification on historical failed run | Unavailable in offline run; recorded in `logs/ABD-P02-B1-R1.evidence.json` | NOT EXERCISED |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `StepView` struct (`src/application/workflow/run_views.rs`) | Produced by `PostgresPersistence::step_view`; projected by `StepView::project`; rendered by `run_step_body`; constructed in `pages_tests.rs` | `StepView::project` clears `tool_calls` when `!visibility.is_visible()`; `pages_tests.rs` updated; `p03` reuses `ToolCallTrail` and `step_tool_calls` | `run_step_tool_calls_`, `workflow_runs::`, `knowledge_view_` |
| `step_view` visibility check ordering (`src/adapters/persistence/workflow/run_views.rs`) | `PostgresPersistence::step_view`, `knowledge_view_tests.rs` | Pre-check `run_levels_on` skips `step_tool_calls` when already restricted; post-read `run_levels_on` + `view.project(visibility)` remains intact for mid-read demotion/content-raise races | `run_step_tool_calls_`, `knowledge_view_` |

## Decisions
- **ABD-P02-D1**: Add `ToolCallTrail`, `ToolCallEntry`, and `MAX_TOOL_CALL_FIELD_BYTES = 4096` in `src/application/workflow/run_views.rs` with `serde::Serialize` for Phase `p03` reuse.
- **ABD-P02-D2**: Cut `arguments` and `result` in SQL (`STEP_TOOL_CALLS_SQL` in `src/adapters/persistence/workflow/run_view_calls.rs`) using `left(..., $4)` + `octet_length(...) > $4`, enforce exact UTF-8 byte boundary truncation in Rust, and extract bounded `error_code` (128 chars) / `error_message` (512 chars) from JSONB `result->'error'` in SQL so error summaries survive 4 KiB result truncation.
- **ABD-P02-D3**: In `step_view`, pre-check `run_levels_on` after loading `workflow_executions` and skip `step_tool_calls` whenever `!initial_visibility.is_visible()`, while keeping the post-read `run_levels_on` + `view.project(visibility)` guard intact. Note: a `#[cfg(test)]` per-execution query counter in `run_view_calls.rs` proves `step_tool_calls` is skipped for restricted viewers (needed because `step_view`'s unconditional `channel_call_page` references `task_harness_runs` in a correlated `EXISTS`, so a table lock cannot isolate `step_tool_calls` from `channel_call_page`).

## Verification runs
- **2026-12-13 (`ABD-P02-B1-R1`)**:
  - `cargo fmt` — PASS
  - `createdb open_bots_step_tool_calls_p02` + `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- run_step_tool_calls_ workflow_runs:: knowledge_view_ reconciliation_is_offered_as_an_annotation_and_a_step_shows_usage_and_receipts` — PASS (`25 passed; 0 failed`; log: `logs/p02-b1-r1-lib-tests.txt`)
  - `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` + `dropdb` — PASS (`logs/p02-b1-r1-sqlx-check.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p02-b1-r1-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P02-B1-R1.evidence.json`
- **2026-12-13 (`ABD-P02-B1-R2` — correction for `ABD-P02-B1-F1` and `ABD-P02-B1-F2`)**:
  - Updated `src/adapters/http/pages/workflow_runs/step.rs` (`truncation_footer` distinguishes list-only, payload-only, and combined truncation truthfully; interpolates `MAX_STEP_ITEMS` instead of literal `50`) and `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs` (decisive assertions on footer copy and rendered HTML chronological order).
  - `cargo fmt` + `createdb open_bots_step_tool_calls_p02_r2` + `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- run_step_tool_calls_ workflow_runs:: reconciliation_is_offered_as_an_annotation_and_a_step_shows_usage_and_receipts` + `dropdb` — PASS (`8 passed; 0 failed`; log: `logs/p02-b1-r2-lib-tests.txt`).
  - Evidence manifest: `logs/ABD-P02-B1-R2.evidence.json`

## Next action
Phase `p02` is `accepted in phase` (`ABD-P02-B1-R2` PASS for digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`; `P02-MANUAL` recorded as unexercised). Proceed to Phase `p03` (`03-run-diagnostics-tool.md`).
