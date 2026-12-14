# Phase p01 — Tell the model the blueprint format

## Metadata
- **Phase ID**: `p01`
- **Workflow**: `implement-neon-reviewed-2-4`
- **Record root**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/phases/p01/docs`
- **Root / Author (A)**: conversation `75de420e-595a-45e4-97db-0babcafec1bf`, actual settings: Gemini 4 Neon (High)
- **Reviewer (B)**: conversation `0cd04c56-c9c3-4c5f-a71e-45fb72b4b8a9`, actual settings: `Model: "inherit"` (Gemini 4 Neon (High))
- **Worktree / branch**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`, branch `main`
- **Starting commit**: `72906233e222efa00880cb93fe84410e3c025032`
- **Review base**: `72906233e222efa00880cb93fe84410e3c025032`
- **Current HEAD**: `72906233e222efa00880cb93fe84410e3c025032`
- **Artifact digest (`ABD-P01-B1-R1`)**: `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`
- **Snapshot exclusions**: `plan/agent-builder-debugging/COORDINATION.md`, `plan/agent-builder-debugging/phases/p01/docs`
- **Preserved pre-existing changes**: none
- **Authoritative coordination**: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md` (last checked revision: `1`; pinned extract: `logs/coordination-rev1.md`; applicable plan-wide rules: `ABD-PW001 / r1`, `ABD-PW002 / r1`, `ABD-PW003 / r1`; cross-phase notices: none; status: acknowledged)
- **Prerequisites**: none (`p01` stands alone and ships first)
- **Owned paths / contracts**:
  - `src/application/blueprint/model_format.rs` (new)
  - `src/application/blueprint/mod.rs`
  - `src/application/blueprint/parse.rs`
  - `src/application/workflow/provisioning.rs`
  - `src/application/workflow/agent_context.rs`
  - `src/application/workflow/agent_department_tests.rs`
  - `src/application/use_cases/builtin_agent_library.rs`
  - `src/adapters/persistence/blueprint_plan_tests.rs`
- **Resources**: temporary Postgres test DB `open_bots_builder_format_p01` (created and dropped cleanly after test run)
- **Status**: `accepted in phase` (`ABD-P01-B1-R1` PASS for digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`; optional suggestion `ABD-P01-B1-F1` recorded and not applied)
- **Architecture gate**: Not required (no schema/migration, persistent ownership, transaction boundary, concurrency protocol, or authorization model changes; tool snapshots and `is_trusted_provisioning_snapshot` remain unchanged).

## Requirements
- [plan/agent-builder-debugging/README.md](../../../README.md)
- [plan/agent-builder-debugging/01-blueprint-format-for-the-model.md](../../../01-blueprint-format-for-the-model.md)
- Applicable guides: `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`

## Acceptance mapping

| Criterion/source revision | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| P01-AC1 (`01-blueprint-format-for-the-model.md` §1) | `PreparedTool::declaration` for `read_unit_blueprint`, `plan_blueprint`, `apply_blueprint` (`agent_context.rs`); `is_trusted_provisioning_snapshot` unchanged | Declarations return `READ_UNIT_BLUEPRINT_DESCRIPTION`, `PLAN_BLUEPRINT_DESCRIPTION`, `APPLY_BLUEPRINT_DESCRIPTION` instead of `"Workflow tool ..."`; `is_trusted_provisioning_snapshot` returns `Ok(true)` for all three snapshots | `application::workflow::publication::tests::agent_tests::department::builder_blueprint_format_tool_declarations_and_trusted_snapshots`, `application::workflow::provisioning::tests::only_the_exact_name_only_built_in_is_trusted` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC2 (`01-blueprint-format-for-the-model.md` §2-3) | `PLAN_BLUEPRINT_DESCRIPTION` embeds `model_format::EXAMPLE_DOCUMENT` and compact outline within 2 KiB | Description length <= 2048 bytes, contains every outline line and exact `EXAMPLE_DOCUMENT` text, and `parse` + `canonical::canonical_json` round-trips cleanly with identical bytes & digest | `application::blueprint::model_format::tests::builder_blueprint_format_description_stays_under_size_bound`, `builder_blueprint_format_example_parses_and_round_trips_canonical` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC3 (`01-blueprint-format-for-the-model.md` §Focused checks) | `EXAMPLE_DOCUMENT` planned against DB fixture company with `openai`/`gpt-4o` via `BlueprintUseCases::preview` (`Origin::Person`) and `plan::plan` (`Origin::Agent`) | Zero refusals, `plan_digest` present, planned operations contain `create_unit`, `create_agent`, `create_desk`, `create_binding` | `adapters::persistence::department::tests::blueprint_plan::builder_blueprint_format_example_plans_with_no_refusals` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC4 (`01-blueprint-format-for-the-model.md` §Focused checks) | Every field named in the outline checked against serde's unknown-field refusal (`docs_fields_tests.rs` method) | Every field extracted from `DOCUMENT_SHAPE`, `DESK_SHAPE`, `BINDING_SHAPE`, `RESPONDER_SHAPE`, `TEMPLATE_SHAPE`, `PROCEDURE_SHAPE` is accepted by the corresponding serde struct, and named enum variants deserialize cleanly | `application::blueprint::model_format::tests::builder_blueprint_format_outline_fields_are_all_accepted_by_parser`, `application::blueprint::docs_fields_tests::blueprint_docs_fields_match_the_parser_both_ways` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC5 (`01-blueprint-format-for-the-model.md` §4 & Focused checks) | `parse::parse` on all 5 failed-run documents (`desks[0].agent`, `bindings[0].agent`, `responder: "date-teller"`, `responder` missing `reply`, `template: "autonomous-response"`, plus `responder`+`template` together, invalid `procedure`, and own `unit.desk.agent`) | Each refusal is `blueprint.invalid: <path>:` and includes the expected shape from `model_format`; `responder`+`template` together states `"exactly one of"` + `BINDING_SHAPE` | `application::blueprint::model_format::tests::builder_blueprint_format_failed_run_documents_refuse_with_expected_shape`, `application::blueprint::document_tests::bindings::blueprint_binding_parse_enforces_one_form_builder_steps_the_cap_and_one_key` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC6 (`01-blueprint-format-for-the-model.md` §5) | `AGENT_BUILDER_PROMPT` in `builtin_agent_library.rs` | Contains `"Write the document in the shape plan_blueprint describes, and reference templates as {\"template\": {\"name\": \"<id>\"}}."`; preserves all existing clauses and desk wording | `application::use_cases::builtin_agent_library::tests::agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`, `desk_wording_agent_builder_prompt_says_desk` (`logs/p01-b1-r1-lib-tests.txt`) | PASS |
| P01-AC7 (`AGENTS.md` source modules gate) | Adding new Rust module `src/application/blueprint/model_format.rs` | `every_rust_source_is_connected_to_a_cargo_target` and all 8 `source_modules` checks pass | `logs/p01-b1-r1-source-modules.txt` | PASS |
| P01-MANUAL (`01-blueprint-format-for-the-model.md` §Focused checks) | Live dev server Builder conversation check | Manual check with live LLM (1–2 `plan_blueprint` calls) | Unavailable in offline automated run; recorded in `logs/ABD-P01-B1-R1.evidence.json` | NOT EXERCISED |

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `PreparedTool::declaration` description for `read_unit_blueprint`, `plan_blueprint`, `apply_blueprint` | `PreparedTool::declaration` (`src/application/workflow/agent_context.rs`), consumed by agent runner tool catalog and `tool_catalogue_fingerprint` (`src/application/services/harness/runs/state.rs:808`) | Snapshot (`builtin_provisioning_snapshot`) and `is_trusted_provisioning_snapshot` remain unchanged so published bundles stay valid; in-flight run fingerprint mismatch across deploy is explicitly accepted per plan | `builder_blueprint_format_tool_declarations_and_trusted_snapshots`, `only_the_exact_name_only_built_in_is_trusted` |
| `parse::parse` refusal message format (`blueprint.invalid: <path>: <msg>`) | All callers of `blueprint::parse::parse`: `BlueprintUseCases::preview`, `BlueprintUseCases::apply`, `provisioning_blueprint` tool dispatch, `document_tests.rs`, `document_bindings_tests.rs` | Preserves `blueprint.invalid: <path>:` prefix and existing phrases (`exactly one of`); appends expected shape hint for desk/binding/`responder`/`template`/`procedure` paths | `builder_blueprint_format_failed_run_documents_refuse_with_expected_shape`, `blueprint::document_tests::` |
| `AGENT_BUILDER_PROMPT` in `builtin_agent_library.rs` | `agent_builder_definition()`, `install_builtin_agent_library()`, `builtin_agent_library::tests` | Preserves all existing clauses and no-"channel" wording rule | `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`, `desk_wording_agent_builder_prompt_says_desk` |

## Decisions
- **ABD-P01-D1**: Single-source outline constants, `EXAMPLE_DOCUMENT`, and `shape_hint(path, message)` live in `src/application/blueprint/model_format.rs`. `READ_UNIT_BLUEPRINT_DESCRIPTION`, `PLAN_BLUEPRINT_DESCRIPTION` (`LazyLock<String>` formatting the outline and `EXAMPLE_DOCUMENT`), and `APPLY_BLUEPRINT_DESCRIPTION` live in `src/application/workflow/provisioning.rs` beside `LIST_COMPANY_AGENTS_DESCRIPTION`.
- **ABD-P01-D2**: `EXAMPLE_DOCUMENT` represents a new child standing unit (`kind: "standing"`, `slug: "ops"`) with one agent (`triage`, pinned to `openai`/`gpt-4o`) and one desk (`ops-desk`, `access: "members"`) with one autonomous responder binding. Because `plan/units.rs` places a document whose root unit does not yet exist as a new child of `target`, this unmodified JSON string plans cleanly against any target unit in a company that has `openai`/`gpt-4o`.
- **ABD-P01-D3**: `serde_path_to_error` appends the rejected field name to `path` on `unknown field` errors (e.g. `unit.units[0].desks[0].agent`). `shape_hint(path, message)` strips that final segment when `message.starts_with("unknown field ")` so unknown fields on a desk, binding, `responder`, `template`, or `procedure` receive the enclosing struct's expected shape without firing on known-field value errors. `validate_bindings` appends `BINDING_SHAPE` to its existing `"exactly one of"` refusal.

## Verification runs
- **2026-12-13 (`ABD-P01-B1-R1`)**:
  - `cargo fmt` — PASS
  - `createdb open_bots_builder_format_p01` + `SQLX_OFFLINE=true TEST_DATABASE_URL=... cargo test --locked --offline --lib -- builder_blueprint_format_ blueprint_docs_fields_ document_tests:: agent_builder_is_granted desk_wording_agent_builder_prompt_says_desk only_the_exact_name_only_built_in_is_trusted` + `dropdb` — PASS (`72 passed; 0 failed; 1 ignored` [explicit live-Doop Docker test matched by `document_tests::`]; log: `logs/p01-b1-r1-lib-tests.txt`)
  - `cargo test --locked --offline --test source_modules` — PASS (`8 passed; 0 failed`; log: `logs/p01-b1-r1-source-modules.txt`)
  - Evidence manifest: `logs/ABD-P01-B1-R1.evidence.json`

## Next action
Phase `p01` is `accepted in phase` (digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`, review `ABD-P01-B1-R1` PASS, `P01-MANUAL` recorded as unexercised). Proceed to Phase `p02` (`02-step-tool-calls.md`).
