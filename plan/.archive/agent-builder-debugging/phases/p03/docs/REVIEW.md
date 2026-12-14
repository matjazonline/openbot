# Phase `p03` Review Record (`read_run_diagnostics` for the Builder)

## Summary
- **Phase ID**: `p03`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Status**: `PASS` (`ABD-P03-B1-R2`, digest `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`)
- **Authoritative coordination**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (revision `1`; pinned [logs/coordination-rev1.md](logs/coordination-rev1.md); applicable notices `ABD-PW001..003 / r1`; no cross-phase notices)

## Review Rounds

### `ABD-P03-B1-R1` — Batch `B1` review (`2026-12-13`)
- **Outcome**: **CHANGES REQUIRED**
- **Reviewer (B)**: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
- **Artifact identity**:
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
  - Review base / HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Digest: `8a26d5977fbce67d49ff4ecca80fb734739bff6a5202b8e41058de1d5ff3e467`
  - Exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`
- **Evidence**:
  - Review note: [ABD-P03-B1-R1](agent-review-notes.md#abd-p03-b1-r1)
  - Author manifest: [logs/ABD-P03-B1-R1.evidence.json](logs/ABD-P03-B1-R1.evidence.json) (validated against digest; `PASS: 3, NOT EXERCISED: 1, FAIL: 0`)
  - Reviewer focused check log: [logs/p03-b1-r1-reviewer-tests.txt](logs/p03-b1-r1-reviewer-tests.txt) (`28 passed; 0 failed` against temporary DB `open_bots_review_p03`, plus `cargo fmt --check`, `git diff HEAD --check`, `scripts/workflow-sample-boundary.py`)
  - Unrelated failure (not blocking `p03`): `scripts/check-workflow-evidence.py --available-manifests` reported `evidence hash mismatch: logs/11A-P02-mutation.txt` in archived plan `plan/.archive/departments/11-access-rules/`.
- **Actionable findings (open)**:
  - [ABD-P03-B1-F1](agent-review-findings.md#abd-p03-b1-f1) (**High**, Security/Correctness): TOCTOU knowledge-level and exactness leak on live target runs between `resolve_target_on` and `load_diagnostics_on` under `READ COMMITTED`.
  - [ABD-P03-B1-F2](agent-review-findings.md#abd-p03-b1-f2) (**Medium**, Correctness): `RunDiagnostics::failure_code` reports prior retryable attempt errors on succeeded/running runs and can misattribute failures on failed runs with truncated steps.
  - [ABD-P03-B1-F3](agent-review-findings.md#abd-p03-b1-f3) (**Medium**, Concurrency/Reliability): `read_run_diagnostics` mutates `workflow_runs` without `lease::lock_fence` or server/client transaction timeout bounds (and lacks a stale-fence test).
- **Optional suggestions (non-blocking)**:
  - [ABD-P03-B1-F4](agent-review-findings.md#abd-p03-b1-f4) (**Low**, Verification/Maintainability): Align `run_diagnostics_tests.rs` doc comment / add foreign-company & direct-address Builder checks; optionally extract pure helpers to keep functions <= 80 lines.

### `ABD-P03-B1-R2` — Correction recheck (`2026-12-13`)
- **Outcome**: **PASS**
- **Reviewer (B)**: Gemini 4 Neon (High) (`Model: "inherit"`, independent reviewer subagent)
- **Artifact identity**:
  - Worktree / branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
  - Review base / HEAD: `72906233e222efa00880cb93fe84410e3c025032`
  - Digest: `5b6055390c4753a94bd169faa92caf0658c7a26c3494262129ab898072ca233b`
  - Exclusions: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`, `plan/agent-builder-debugging/phases/p02/docs`, `plan/agent-builder-debugging/phases/p03/docs`
- **Evidence**:
  - Review note: [ABD-P03-B1-R2](agent-review-notes.md#abd-p03-b1-r2)
  - Author manifest: [logs/ABD-P03-B1-R2.evidence.json](logs/ABD-P03-B1-R2.evidence.json) (validated against digest; `PASS: 3, NOT EXERCISED: 1, FAIL: 0`)
  - Author logs: [logs/p03-b1-r2-lib-tests.txt](logs/p03-b1-r2-lib-tests.txt) (`19 passed`), [logs/p03-b1-r2-sqlx-check.txt](logs/p03-b1-r2-sqlx-check.txt), [logs/p03-b1-r2-source-modules.txt](logs/p03-b1-r2-source-modules.txt) (`8 passed`)
  - Reviewer focused check log: [logs/p03-b1-r2-reviewer-tests.txt](logs/p03-b1-r2-reviewer-tests.txt) (`20 passed; 0 failed` against temp DB `open_bots_review_p03_r2`, plus `cargo fmt --all -- --check` and `git diff HEAD --check`)
  - Reused unaffected `ABD-P03-B1-R1` coverage for unchanged `p03` wiring/schema/catalog/runtime/sample-boundary files.
- **Finding dispositions (all resolved)**:
  - [ABD-P03-B1-F1](agent-review-findings.md#abd-p03-b1-f1): **Fixed** (post-read target level/exactness and destination re-check before `absorb_content_on` + commit; verified by `run_diagnostics_tool_post_read_recheck_blocks_concurrent_level_rise_and_absorbs_allowed_rise`).
  - [ABD-P03-B1-F2](agent-review-findings.md#abd-p03-b1-f2): **Fixed** (top-level `failure_code` populated only when `target.state == "failed"` from `TERMINAL_FAILURE_CODE_SQL` on `target.terminal_execution_id`; verified by `run_diagnostics_tool_succeeded_run_with_retried_failure_has_no_top_level_failure_code`).
  - [ABD-P03-B1-F3](agent-review-findings.md#abd-p03-b1-f3): **Fixed** (`WriteBound` + `lease::lock_fence` + pre/post `require_live_fence`; verified by `run_diagnostics_tool_stale_fence_returns_ownership_lost_without_raising_level`).
  - [ABD-P03-B1-F4](agent-review-findings.md#abd-p03-b1-f4): **Fixed** (foreign-company refusal check, direct-address Builder `latest_failed` test, and extracted pure helpers).
- **Remaining non-automated note**: `P03-MANUAL` (live dev-server Builder Q&A) remains `NOT EXERCISED` in offline automated runs.
