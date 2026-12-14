# Reviewer Notes — Phase p01 (`agent-builder-debugging`)

## ABD-P01-B1-R1 — Batch 1 review (full Phase p01)

- **Identity:**
  - **Review-round ID:** `ABD-P01-B1-R1`
  - **Date:** `2026-12-13`
  - **Workflow:** `implement-neon-reviewed-2-4`
  - **Records:** [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-findings.md](agent-review-findings.md)
  - **Batch / Stage:** Batch 1 (full Phase `p01`) / batch review
  - **Reviewer model/effort:** `Model: "inherit"` (Gemini 4 Neon (High))
  - **Phase ID / Worktree / Branch:** `p01` / `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` / `main`
  - **Review base / HEAD:** `72906233e222efa00880cb93fe84410e3c025032` / `72906233e222efa00880cb93fe84410e3c025032`
  - **Artifact digest:** `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`
  - **Snapshot exclusions:** `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`
  - **Gated decision IDs:** None (architecture gate not required for `p01`)
  - **Plan coordination:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (revision `1`; pinned extract [logs/coordination-rev1.md](logs/coordination-rev1.md); applicable plan-wide rules: `ABD-PW001 / r1`, `ABD-PW002 / r1`, `ABD-PW003 / r1`; cross-phase notices: none). Freshness checked before review and rechecked before returning: unchanged at revision `1`.
  - **Evidence manifest:** [logs/ABD-P01-B1-R1.evidence.json](logs/ABD-P01-B1-R1.evidence.json) — validated cleanly via `check-evidence.py --expect-artifact 15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248` (`{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 2}`).

- **Coverage and evidence:**
  - **Requirements examined:** [README.md](../../../README.md), [01-blueprint-format-for-the-model.md](../../../01-blueprint-format-for-the-model.md), `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, and `COORDINATION.md`.
  - **Full diff and callers inspected (no parts reviewed lightly):**
    - `src/application/blueprint/model_format.rs` (new, 410 lines): single-source outline constants (`DOCUMENT_SHAPE`, `DESK_SHAPE`, `BINDING_SHAPE`, `RESPONDER_SHAPE`, `TEMPLATE_SHAPE`, `PROCEDURE_SHAPE`), `EXAMPLE_DOCUMENT`, `MAX_PLAN_DESCRIPTION_BYTES` (2048), `plan_blueprint_description()`, `shape_hint()`, and unit tests.
    - `src/application/blueprint/mod.rs`: exposes `pub mod model_format;`.
    - `src/application/blueprint/parse.rs`: `typed_error` appends `; expected <hint>` when `shape_hint` matches; `validate_bindings` appends `; expected <BINDING_SHAPE>` to its existing `"exactly one of `responder`, `template` and `procedure`"` refusal (confirmed already enforced and tested in `document_bindings_tests.rs`).
    - `src/application/workflow/provisioning.rs`: adds `READ_UNIT_BLUEPRINT_DESCRIPTION`, `PLAN_BLUEPRINT_DESCRIPTION` (`LazyLock<String>`), `APPLY_BLUEPRINT_DESCRIPTION` beside `LIST_COMPANY_AGENTS_DESCRIPTION`. Verified against actual tool runtime behavior in `src/application/workflow/provisioning_blueprint.rs` and `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` (`read_result` `too_large` shape, `available_on` fields, `plan_digest`, approval behavior). Verified `builtin_provisioning_snapshot`, `provisioning_tool_schemas`, and `is_trusted_provisioning_snapshot` are untouched.
    - `src/application/workflow/agent_context.rs`: matches all three blueprint provisioning tools in `PreparedTool::declaration`; verified via `trail grep "AgentToolDeclaration"` and `trail grep "Workflow tool "` that `PreparedTool::declaration` is the single site building tool declarations.
    - `src/application/use_cases/builtin_agent_library.rs`: adds the single requested sentence to `AGENT_BUILDER_PROMPT` and asserts it in `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules` while preserving all existing rules and desk wording.
    - `src/application/workflow/agent_department_tests.rs`: `builder_blueprint_format_tool_declarations_and_trusted_snapshots` exercises `PreparedAgent::new` + `PreparedTool::declaration` + `is_trusted_provisioning_snapshot` for all three blueprint tools.
    - `src/adapters/persistence/blueprint_plan_tests.rs`: `builder_blueprint_format_example_plans_with_no_refusals` verifies `PLAN_BLUEPRINT_DESCRIPTION` embeds `EXAMPLE_DOCUMENT`, runs DB-backed `BlueprintUseCases::preview` (`Origin::Person`) asserting zero refusals, `plan_digest.is_some()`, and `create_unit`/`create_agent`/`create_desk`/`create_binding` operations, and runs `plan::plan` under `Origin::Agent` asserting `Ok`.
  - **Assumptions challenged:**
    - Checked whether `Omission` or any other blueprint document struct reuses `"desk"`, `"desks"`, or `"bindings"` with a different type: found `Omission::*::desk` (`ChannelSlug` string), logged as optional suggestion `ABD-P01-B1-F1`.
    - Checked whether `BlueprintReads::plan_inputs` (`agent_origin: false`) omits any check that `plan_on` (`agent_origin: true`) runs: confirmed `scope.agent_origin` in `blueprint_plan.rs` only affects carried `procedures[]`, which `EXAMPLE_DOCUMENT` does not contain, while `plan::plan` enforces `Origin::Agent` rules.
    - Checked whether `extract_shape_object` / `extract_brace_fields` in `builder_blueprint_format_outline_fields_are_all_accepted_by_parser` truly reads accepted fields from serde's unknown-field refusal (matching `docs_fields_tests.rs`) and would fail loudly on a field rename or malformed outline fragment: confirmed.
    - Checked whether changing tool descriptions breaks any existing blueprint tool runtime or `tool_catalogue_fingerprint` test: confirmed via `trail grep` and running `blueprint_tool_read_and_plan_answer_within_the_run_unit`.
  - **Checks inspected and independently executed:**
    - Inspected author logs [logs/p01-b1-r1-lib-tests.txt](logs/p01-b1-r1-lib-tests.txt) (`72 passed; 0 failed; 1 ignored` [live Doop Docker test matched by broad `document_tests::` filter]) and [logs/p01-b1-r1-source-modules.txt](logs/p01-b1-r1-source-modules.txt) (`8 passed; 0 failed`).
    - Independently executed:
      - `cargo fmt --check` — PASS
      - `git diff HEAD --check` — PASS
      - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`)
      - Isolated DB `open_bots_builder_format_p01_rev` (created and dropped cleanly): `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- builder_blueprint_format_ blueprint_docs_fields_ application::blueprint::document_tests:: agent_builder_ desk_wording_agent_builder_prompt_says_desk only_the_exact_name_only_built_in_is_trusted blueprint_tool_read_and_plan_answer_within_the_run_unit blueprint_tool_plan_result_ blueprint_tool_read_result_ blueprint_tool_refusals_ blueprint_tool_results_match_` — PASS (`45 passed; 0 failed; 0 ignored`; log: [logs/p01-b1-r1-reviewer-checks.txt](logs/p01-b1-r1-reviewer-checks.txt))
      - `check-evidence.py` on `logs/ABD-P01-B1-R1.evidence.json --expect-artifact 15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248` — PASS (`retained evidence valid {"FAIL": 0, "NOT EXERCISED": 1, "PASS": 2}`)
  - **Unexercised / gaps:**
    - `P01-MANUAL` (manual live-LLM dev-server conversation check targeting 1–2 `plan_blueprint` calls) is explicitly recorded as `NOT EXERCISED` in `TASK.md` and `logs/ABD-P01-B1-R1.evidence.json` (unavailable in offline automated verification).
  - **Confirmed unrelated failure (reported separately, non-blocking):**
    - Running repo-wide `python3 scripts/check-workflow-evidence.py --available-manifests` failed on a pre-existing archived file outside `p01`: `evidence hash mismatch: logs/11A-P02-mutation.txt` under `plan/.archive/departments/11-access-rules/`. Left untouched; `p01`'s own manifest validates cleanly.

- **Outcome:**
  - **Verdict:** **PASS** for artifact digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`.
  - **Actionable defects:** None.
  - **Optional suggestions:** `ABD-P01-B1-F1` (Low, non-blocking).
  - **Unresolved questions:** None.

- **Process and instruction feedback:**
  - Batch size (full Phase `p01`, 8 files) was well-sized and completely reviewable in one pass; skipping an architecture gate was appropriate since no schema, persistence ownership, transaction, concurrency, or authorization boundaries changed.
  - Minor process observation: in `TASK.md` / `logs/p01-b1-r1-lib-tests.txt`, the author's `cargo test --lib` filter `document_tests::` unintentionally matched 30+ unrelated `adapters::persistence::workflow::tests::mcp_tests::doop_setup_tests::document_tests::*` tests (including an ignored live-Doop test), adding ~155 seconds of unrelated runtime. Scoping to `application::blueprint::document_tests::` ran all targeted unit + DB checks (plus `blueprint_tool_read_and_plan_answer_within_the_run_unit`) in 3.3s. No instruction edit is needed; `AGENTS.md` already recommends focused filters.
