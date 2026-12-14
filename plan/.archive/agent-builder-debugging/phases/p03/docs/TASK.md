# Phase p03 — `read_run_diagnostics` for the Builder

## Metadata
- **Phase ID**: `p03`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Record root**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/phases/p03/docs`
- **Root / Author (A)**: conversation `75de420e-595a-45e4-97db-0babcafec1bf`, actual settings: Gemini 4 Neon (High)
- **Reviewer (B)**: `e1920aa9-e3c5-4d98-a893-07579b7f9748`, actual settings: Gemini 4 Neon (High) (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
- **Worktree / branch**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
- **Starting commit / review base / HEAD**: `72906233e222efa00880cb93fe84410e3c025032`
- **Artifact digest (`ABD-P03-B1-R1`)**: `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
- **Artifact digest (`ABD-P03-B1-R2`)**: `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`
- **Snapshot exclusions**: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`
- **Preserved pre-existing changes**: accepted Phase `p01` (`ABD-P01-B1-R1`, digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`) and Phase `p02` (`ABD-P02-B1-R2`, digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`) working-tree edits
- **Authoritative coordination**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (last checked revision: `1`; pinned extract: `logs/coordination-rev1.md`; applicable plan-wide rules: `ABD-PW001 / r1`, `ABD-PW002 / r1`, `ABD-PW003 / r1`; cross-phase notices: none; status: acknowledged)
- **Prerequisites**: Phase `p02` accepted in phase (`ABD-P02-B1-R2`, digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`)
- **Owned paths / contracts**:
  - `migrations/20260817000000_init_schema.sql` (`agent_binding_target_shape` and `agent_binding_reserved_alias` allow `'read_run_diagnostics'`)
  - `src/domain/entities/agent_capability.rs`
  - `src/application/workflow/run_diagnostics.rs` (new)
  - `src/application/workflow/mod.rs`
  - `src/application/workflow/provisioning.rs`
  - `src/application/workflow/publication/types.rs`
  - `src/application/workflow/agent.rs`
  - `src/application/workflow/agent_context.rs`
  - `src/application/workflow/agent_contract.rs`
  - `src/application/workflow/exactness.rs` & `exactness_tests.rs`
  - `src/application/workflow/sample/tools.rs`
  - `src/application/use_cases/builtin_agent_library.rs`
  - `src/adapters/persistence/agent_publication/tools.rs`
  - `src/adapters/persistence/agent_authoring/catalog.rs`
  - `src/adapters/persistence/workflow/authority.rs` & `resources.rs`
  - `src/adapters/persistence/workflow/provisioning.rs` & `provisioning_blueprint_tools.rs` (expose `run_unit_on` to sibling `run_diagnostics`)
  - `src/adapters/persistence/workflow/run_view_calls.rs` (`step_tool_calls_on` shared with `step_view`)
  - `src/adapters/persistence/workflow/run_diagnostics.rs` (new)
  - `src/adapters/persistence/workflow/mod.rs`
  - `src/adapters/persistence/workflow/workflow_tool_support.rs`
  - `src/adapters/persistence/workflow/run_diagnostics_tests.rs` (new) & `message_tests.rs`
  - `src/adapters/workflow_agent/mod.rs`
  - `src/infra/workflow.rs`
  - `src/adapters/http/pages/workflow_authoring/preview.rs`
  - `src/adapters/http/routes/agent_api_tests.rs` & `src/adapters/http/routes/ui_agents/authoring/catalog_tests.rs`
- **Resources**: temporary Postgres test DB `open_bots_run_diagnostics_p03` (created and dropped cleanly after run)
- **Status**: `awaiting review` (`ABD-P03-B1-R1`)
- **Architecture gate**: Not required (reuses existing `GoalStatus` built-in wiring, `run_unit_on`/`unit_reaches` reach check, `knowledge::destination_level_on`/`absorb_content_on`, and `p02`'s `step_tool_calls_on`; schema edit adds the new built-in enum string to the existing `agent_binding_target_shape` / `agent_binding_reserved_alias` CHECK lists in the single pre-release init migration).

## Requirements
- [plan/agent-builder-debugging/README.md](../../../README.md)
- [plan/agent-builder-debugging/03-run-diagnostics-tool.md](../../../03-run-diagnostics-tool.md)
- Applicable guides: `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| P03-AC1 (`03-run-diagnostics-tool.md` §Tool, §1, Focused checks) | Full `WorkflowAgentRuntime` + `scripted_llm` calling `read_run_diagnostics` with `{"run_id": uuid}` on failed runs in own unit and child unit | Tool offered with `DESCRIPTION`; returns `state`, `finished_at`, `failure_code`, ordered steps with `attempts` (`terminal: agent.budget`), and Phase `p02`'s `tool_calls` trail (`plan_blueprint`, `blueprint.invalid`, message) for both own unit and child unit | `run_diagnostics_tool_reads_failed_run_in_unit_and_child_unit_through_runtime` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC2 (`03-run-diagnostics-tool.md` §Tool, Focused checks) | `{"latest_failed": true}` with earlier failed run in caller's own thread and newer failed run on another thread of the same desk | Caller in thread A receives thread A's failed run (preferring thread over newer desk run); caller in thread C (no failed run in thread) falls back to newest failed run on the desk | `run_diagnostics_tool_latest_failed_prefers_thread_then_desk` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC3 (`03-run-diagnostics-tool.md` §3, Focused checks) | Target run in sibling unit, parent unit, and missing random UUID | All three return identical `{"error": {"code": "run_diagnostics.not_found", "message": "No accessible run found"}}` | `run_diagnostics_tool_refuses_sibling_parent_and_missing_runs_identically` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC4 (`03-run-diagnostics-tool.md` §4, Focused checks) | Thread with L2 reader; target at L5 (above destination) vs target at L2 (`content_exact = false`) | L5 target refused with `knowledge.audience_below_content` without raising caller's `content_level` (stays L0); L2 target succeeds and raises caller's `content_level` to L2 and sets `content_exact = false` atomically | `run_diagnostics_tool_enforces_knowledge_level_and_raises_caller_content_level` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC5 (`03-run-diagnostics-tool.md` §Tool, Focused checks) | Oversized diagnostics payload exceeding byte cap | `serialize_bounded` drops tool `result` first (`results_omitted: true`, arguments preserved), then drops `arguments` (`arguments_omitted: true`), sets `truncated: true`, stays <= cap | `run_diagnostics_tool_budget_drops_results_first_then_arguments`, `run_diagnostics_tool_request_parser_accepts_only_valid_selectors` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC6 (`03-run-diagnostics-tool.md` §1-2, Focused checks) | Agent without grant calling `read_run_diagnostics` through runtime; Builder definition & copy API; authoring catalog; exactness matrix | Un-granted agent is not offered `read_run_diagnostics` and receives an unknown-tool error without diagnostics; Builder grants include `read_run_diagnostics` and prompt instructs Builder to read it; authoring catalog lists `read_run_diagnostics`; `exactness` passes with 15 targets (`RaisingRead`) | `run_diagnostics_tool_without_grant_cannot_call_it`, `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`, `library_builder_copy_keeps_its_grants_on_an_explicit_model`, `autonomous_agent_authoring_catalog_builtin_choices_do_not_offer_builder_or_slots`, `memory_access_level_every_step_kind_and_tool_target_is_classified` (`logs/p03-b1-r1-lib-tests.txt`) | PASS |
| P03-AC7 (`AGENTS.md` gates) | New Rust modules + init schema constraint edit + SQL offline cache | `cargo sqlx prepare --check -- --all-targets` and all 8 `source_modules` checks pass | `logs/p03-b1-r1-sqlx-check.txt`, `logs/p03-b1-r1-source-modules.txt` | PASS |
| P03-MANUAL (`03-run-diagnostics-tool.md` §Focused checks) | Live dev-server Builder reply to "why did that fail?" | Manual live-LLM conversation check | Unavailable in offline run; recorded in `logs/ABD-P03-B1-R1.evidence.json` | NOT EXERCISED |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `AgentBuiltinTool::ReadRunDiagnostics`, `ToolKind::RunDiagnostics`, `AgentToolTarget::RunDiagnostics`, `agent_binding_target_shape` / `agent_binding_reserved_alias` | Domain, application, persistence, authoring catalog, HTTP preview, sample runner, exactness (`RaisingRead`), `AgentActionTools`, production `infra::workflow::compose_tools`, `is_reserved_tool_name`, init schema CHECKs | All exhaustive matches wired; production worker composes `.with_run_diagnostics(...)`; init migration updated in place per no-backward-compatibility rule | `run_diagnostics_tool_`, `exactness`, `goal_rollup_status_tool_through_the_agent_runtime`, `autonomous_agent_authoring_catalog_builtin_choices` |
| `agent_builder_definition()` grants & prompt | `builtin_agent_library.rs`, `agent_api_tests.rs` | Builder grants include `read_run_diagnostics` and prompt tells Builder to call it before answering why a run failed; desk wording preserved | `agent_builder_is_granted`, `desk_wording_agent_builder_prompt_says_desk`, `library_builder_copy_keeps_its_grants_on_an_explicit_model` |
| `step_tool_calls_on` (`src/adapters/persistence/workflow/run_view_calls.rs`) | Shared between `step_view` (`p02`) and `read_run_diagnostics` (`p03`) | `step_tool_calls` delegates to `step_tool_calls_on` with unchanged SQL, bounds, and `#[cfg(test)]` counter | `run_diagnostics_tool_` (plus `run_step_tool_calls_` in final gate) |

## Decisions
- **ABD-P03-D1**: Enforce knowledge consumption with `knowledge::destination_level_on` + `caller.knowledge_ceiling` (refuse with `knowledge.audience_below_content` when `target.content_level > max_readable` or `destination < caller.content_level`), and record consumption atomically with `knowledge::absorb_content_on` under the live fence (`lease::live_window` + `workflow_runs FOR UPDATE`), matching `channel.call` and workflow tools (`workflow_history_consumptions` has a once-per-attempt immutable PK for thread-history seed loads). Classify `AgentToolTarget::RunDiagnostics` as `ToolAccounting::RaisingRead` in `exactness.rs`.
- **ABD-P03-D2**: Use uniform refusal `run_diagnostics.not_found` for missing runs, foreign-company runs, runs without an own unit, and runs outside `unit_reaches(company, target_unit, caller_own_unit)` so run existence is never leaked across units or tenants.
- **ABD-P03-D3**: Edit `migrations/20260817000000_init_schema.sql` in place (`agent_binding_target_shape` and `agent_binding_reserved_alias`) to admit `'read_run_diagnostics'`, following root `AGENTS.md` (no backward compatibility / single init migration).
- **ABD-P03-D4**: Share Phase `p02`'s SQL trail query via `run_view_calls::step_tool_calls_on(&mut PgConnection, ...)` so `read_run_diagnostics` reads tool trails inside the same transaction as its reach and knowledge-level checks.

## Verification runs
- **2026-12-13 (`ABD-P03-B1-R1`)**:
  - `cargo fmt` — PASS
  - `createdb open_bots_run_diagnostics_p03` + `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- run_diagnostics_tool_ goal_status goal_rollup_status_tool_through_the_agent_runtime agent_builder_is_granted desk_wording_agent_builder_prompt_says_desk library_builder_copy_keeps_its_grants_on_an_explicit_model autonomous_agent_authoring_catalog_builtin_choices exactness` — PASS (`24 passed; 0 failed`; log: `logs/p03-b1-r1-lib-tests.txt`)
  - `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` + `dropdb` — PASS (`logs/p03-b1-r1-sqlx-check.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p03-b1-r1-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P03-B1-R1.evidence.json`

- **2026-12-13 (`ABD-P03-B1-R2`, fixing `ABD-P03-B1-F1..F4`)**:
  - `ABD-P03-B1-F1` (post-read TOCTOU): kept pre-check before `load_diagnostics_on`, added post-read re-read of target `(content_level, content_exact)` and `target_visible_on` (re-evaluating `destination_level_on`) before `absorb_content_on` + commit; verified by `run_diagnostics_tool_post_read_recheck_blocks_concurrent_level_rise_and_absorbs_allowed_rise`.
  - `ABD-P03-B1-F2` (top-level `failure_code`): restricted top-level `RunDiagnostics::failure_code` to `target.state == "failed"` using `TERMINAL_FAILURE_CODE_SQL` against `target.terminal_execution_id` (removing `fallback_failure_code`); verified by `run_diagnostics_tool_succeeded_run_with_retried_failure_has_no_top_level_failure_code`.
  - `ABD-P03-B1-F3` (fence + timeout bounds): wrapped transaction in `WriteBound::start("workflow.run_diagnostics", LeasePolicy::new(Duration::from_secs(6))?)` + `lease::lock_fence` + `require_live_fence` before and after load; verified by `run_diagnostics_tool_stale_fence_returns_ownership_lost_without_raising_level`.
  - `ABD-P03-B1-F4` (optional polish): added foreign-company run refusal check, direct-address `latest_failed` check (`run_diagnostics_tool_latest_failed_works_on_direct_address_builder_runs`), and extracted pure helpers (`omit_results`, `omit_arguments`, `omit_error_messages`, `trim_oldest_to_fit`, `build_attempt_diagnostics`, `target_visible_on`).
  - `cargo fmt --all` — PASS
  - `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` (`open_bots_run_diagnostics_p03_r2`, dropped) — PASS (`logs/p03-b1-r2-sqlx-check.txt`)
  - `cargo test --locked --offline --lib -- run_diagnostics_tool_ run_diagnostics::tests run_step_tool_calls_ builtin_agent_library exactness_tests` — PASS (`19 passed; 0 failed`; log: `logs/p03-b1-r2-lib-tests.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p03-b1-r2-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P03-B1-R2.evidence.json`

## Status
- **Accepted in phase** (`ABD-P03-B1-R2` PASS, digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`, Reviewer (B) `e1920aa9-e3c5-4d98-a893-07579b7f9748` closed cleanly). All findings (`ABD-P03-B1-F1..F4`) resolved and verified. `P03-MANUAL` remains `NOT EXERCISED`. Full-suite final gate (`./scripts/check.sh`, `./scripts/stack-budget.sh`) runs once after `p04` acceptance.

## Next action
Proceed to Phase `p04` (`04-failure-note-in-thread.md`).
