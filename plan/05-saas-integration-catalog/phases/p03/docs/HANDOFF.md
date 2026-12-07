# Phase p03 Handoff: OpenAPI and GraphQL Tool Generator

- **Status:** Accepted in phase (`IC-P03-B1-R2-N1` PASS)
- **Coordination:** Revision 3 (`plan/05-saas-integration-catalog/phases/p03/docs/logs/coordination-rev3.md`)
- **Active batch:** `IC-P03-B1` (Batches `03A` + `03B`)
- **Frozen review snapshot:** `22a63f735e8c37f881f3b4a5dab2446701e030088d292531f38577a27d5e5dff` (computed via `snapshot.sh plan/05-saas-integration-catalog/phases/p03/docs`)
- **Evidence bundle:** `plan/05-saas-integration-catalog/phases/p03/docs/logs/IC-P03-B1-R2.evidence.json`
- **Reviewer model selection:** `agy usage --json` checked at `p03` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `44%`, `gemini-5h` = `83%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## R2 Remediations Addressing `IC-P03-B1-R1` (`F1`–`F6`)
- **`F1` [High] — Blueprint cross-unit HTTP ownership & disabled slug collision:**
  - Added `enabled: bool` on `HttpConnectionRecord` (`ports/blueprint.rs`) and loaded matching HTTP connections regardless of `enabled` in `blueprint_plan.rs`, while keeping `Index::http`/`http_by_id` filtered to `enabled` for agent/procedure binding grants and exposing `Index::all_http` for `Planner::http_operation`.
  - Updated `Planner::http_operation` (`plan/units.rs`) to refuse with `RefusalCode::Conflict` when an existing connection is disabled, owned by a different unit (`*unit != UnitRef::Existing(existing.unit.as_uuid())`), or pinned to a different origin; tracked `(unit, origin)` in `ensured_http_connections` to refuse cross-unit slug claims within the same Blueprint.
  - Hardened `blueprint_apply/http_operations.rs::upsert_operation` to lock and verify `WHERE company_id = $1 AND id = $2 AND unit_id = $3 AND origin = $4 AND enabled = true FOR UPDATE` before upserting.
  - Added negative tests in `blueprint_spec_operations_...` proving cross-unit hijack refusal and disabled-connection slug conflict refusal.
- **`F2` [High] — Terminating slug deduplication, `RefResolver` ref/node depth separation + node budget, and `PathItem.servers` pinning:**
  - Added bounded, guaranteed-terminating `disambiguate_slug` (`spec_import/mod.rs`) reserving space for `_{suffix}` inside `MAX_OPERATION_SLUG_LEN` (64), used by both `openapi.rs` and `graphql.rs`.
  - Separated `ref_depth` (`<= MAX_SPEC_REF_DEPTH = 12`) from `node_depth` (`<= MAX_SPEC_DOCUMENT_NESTING = 64`), added `MAX_RESOLVED_NODES = 16_384` budget, added `resolve_shallow_ref` for `PathItem` top-level `$ref`s (avoiding eager expansion of unused `examples`/error responses), and pinned `PathItem.servers` via `verify_spec_origin_pinned`.
  - Added parser tests for duplicate 64-char `operationId`s, 4-level nested OpenAPI schemas with 0 `$ref`s, 13-hop `$ref` chain refusal, `$ref` DAG billion-laughs refusal, and `PathItem.servers` escape refusal.
- **`F3` [High] — Safe header allowlist alignment, parameter collision rejection, GraphQL Spec 5.3.3 selection sets, and UTF-8 SDL decoding:**
  - Aligned `validate_header_param_name` (`spec_import/mod.rs`) with the runtime safe-header allowlist (`accept`, `content-type`, `if-match`, `if-none-match`) and rejected cross-location parameter name collisions (`path`/`query`/`header`/`body`) in `openapi.rs`.
  - Captured field return types in both `parse_graphql_sdl` and `parse_graphql_introspection`, generating deterministic leaf selection sets (e.g., `{ id email }`, falling back to `{ __typename }`) for Object/Interface/Union return types; rejected `{`/`}` in GraphQL `endpoint_path`; fixed UTF-8 double-quoted string decoding in `tokenize_sdl`.
  - Verified allowlisted `If-None-Match` execution, cross-location collision refusal, GraphQL selection sets, UTF-8 descriptions, and `{param}` endpoint rejection in tests.
- **`F4` [Medium] — Model-call-scoped `frozen_snapshot_on` and real end-to-end Agent execution:**
  - Scoped `frozen_snapshot_on(..., model_call: Option<&ModelToolCallId>)` (`integration_authority.rs`) via `workflow_action_model_calls` for `ToolCallOrigin::Agent(_)` calls (`http_tool_request`), reverted unneeded `(BindingKind::Mcp, ToolCallOrigin::Agent(_))` arm, and added `spec_import_runtime_agent_repeated_vault_calls_and_bearer_template_approval_invalidation` executing a real `WorkflowAgentRuntime` `agent.run` making **3 consecutive vault-backed calls** to `crm__get_contact` through `HttpRuntime::with_integrations` -> `LocalIntegrationGateway` with zero secret exposure in the LLM transcript.
- **`F5` [Medium] — Wire template binding into `policy_revision` and `register_http_operation` cleanup:**
  - Derived deterministic non-zero `policy_revision` in `generated_operation_to_http_operation` (`application/workflow/http.rs`) from SHA-256 of `(method, path_template, protocol, input_schema, output_schema, read_only)`, moved spec compilation atomically into `PostgresPersistence::http_for_action_with_request` (`adapters/persistence/workflow/http.rs` + `adapters/workflow_http/mod.rs`), and revoked active `http_connection_operations` rows in `register_http_operation`.
  - Verified both invariants in `spec_import_runtime_agent_repeated_vault_calls_and_bearer_template_approval_invalidation`.
- **`F6` [Low] — Origin-only path validation, single end-to-end fetch deadline + chunked >2 MiB test, and explicit export cap:**
  - Enforced origin-only `path == "/"` in `verify_spec_origin_pinned` (`spec_import/mod.rs`) and `validate_http_operation` (`blueprint/parse.rs`).
  - Replaced per-chunk timeout with a single end-to-end `timeout_at(deadline, ...)` in `GuardedSpecFetcher::fetch_bytes` (`adapters/integrations/spec_import.rs`) and added a chunked streaming >2 MiB test (no `Content-Length`) in `spec_import_ssrf_...`.
  - Added explicit `rows.len() > 512` `blueprint.too_large` check in `http_connection_operations_for_units` (`adapters/persistence/blueprint.rs`).

## Verification Summary (`R2`)
- `cargo fmt --all -- --check`, `git diff --check`, `scripts/check-integration-docs.py`, `scripts/integration-boundary.py`, `scripts/tests/integration-boundary.py` (22/22), `scripts/workflow-sample-boundary.py`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`: **PASS** (`logs/p03-r2-build-checks.txt`).
- `cargo test --test source_modules` (8/8) + 31/31 focused & regression tests (`spec_import_parser_`, `spec_import_ssrf_`, `spec_import_runtime_`, `blueprint_spec_operations_`, `blueprint_http_grant_`, `blueprint_plan_references_an_export_`, `blueprint_document_digest_`, `vault_dispatch_authority_`, `dependency_tests`): **PASS** (`logs/p03-r2-focused-tests.txt`).
- `trail build`: graph refreshed cleanly.
