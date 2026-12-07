# Phase p03 Task: OpenAPI and GraphQL Tool Generator

- **Plan source:** `plan/05-saas-integration-catalog/03-openapi-and-graphql-tool-generator.md`
- **Coordination:** Revision 3 (`plan/05-saas-integration-catalog/phases/p03/docs/logs/coordination-rev3.md`)
- **Acknowledged notices:** `IC-PWI-001/r1`–`IC-PWI-005/r1`, `05IC-C001/r1`, `05IC-C002/r1`
- **Reviewer model selection:** `agy usage --json` checked at `p03` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `44%`, `gemini-5h` = `83%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## Acceptance Criteria (`IC-P03-B1`)
- **`03A-1` Bounded pure OpenAPI 3.0/3.1 (YAML & JSON) & GraphQL (SDL & Introspection JSON) parser/compiler:**
  - Pure Rust module under `src/application/integrations/spec_import/` with zero network access and zero `HOST`/`PRIVATE`/`adapters::` imports (passes `scripts/integration-boundary.py` & `dependency_tests`).
  - Hard limits: `MAX_SPEC_IMPORT_BYTES = 2 MiB`, `MAX_SPEC_REF_DEPTH = 12` with cycle detection and expansion budget (defeating billion-laughs `$ref` DAGs and YAML anchor/alias bombs), `MAX_SPEC_OPERATIONS_PER_CONNECTION = 64`.
  - Deterministic operation compiler extracting `operationId`, HTTP method, templated path, typed parameter/body JSON Schema (validated with `tool_schema::compile`), `read_only` vs `mutating` classification (`GET`/`HEAD` & GraphQL `Query` -> read-only; `POST`/`PUT`/`PATCH`/`DELETE` & GraphQL `Mutation` -> mutating with `requires_approval = true` by default).
  - Enforces origin pinning against the company's approved `http_connections.origin` and rejects path traversal (`..`, `@`, scheme injection, control chars, encoded traversal).
  - Pure runtime request compiler validating caller arguments against `input_schema` and strictly RFC 3986 URL-encoding path/query parameters (and rendering GraphQL `{query, variables}` payloads).
- **`03A-2` SSRF-safe HTTPS spec URL fetcher adapter:**
  - `src/adapters/integrations/spec_import.rs` fetches OpenAPI/GraphQL specs from public HTTPS URLs via `guarded_http` + `validate_https_public_origin`, refusing non-HTTPS, private IPs, redirects, and responses exceeding `MAX_SPEC_IMPORT_BYTES`.
- **`03B-1` Persistence, runtime dispatch, and Agent/Workflow reuse:**
  - `http_connection_operations` table in `migrations/20260817000000_init_schema.sql` keyed by `(company_id, http_connection_id, operation_slug)`, synchronized transactionally with `workflow_http_operations`.
  - Workflow steps (`tool.call` and `http.request` referencing `connection` + `operation`) and Agents execute generated operations through existing `ActionService` + `HttpRuntime` + `LocalIntegrationGateway`, validating typed inputs, strictly URL-encoding path/query params, enforcing `requires_approval`, and injecting vault credentials without exposing secrets to the LLM.
- **`03B-2` Blueprint portability:**
  - Extend Blueprint export/parse/canonical/plan/preview/apply so `http_connection_operations` (slugs, origin, method/path templates, protocol, schemas, approval flags—never secrets) export, diff, and apply cleanly across companies, creating unbound credential slots (`secret_set = false`, `integration_grant_id = None`) in a second company without carrying credentials.

## Focused Checks
- `cargo fmt --all -- --check`, `git diff --check`, `scripts/check-integration-docs.py`, `scripts/integration-boundary.py` + `scripts/tests/integration-boundary.py`, `scripts/workflow-sample-boundary.py`
- Fresh DB migration & `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `SQLX_OFFLINE=true cargo check --all-targets` & `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`
- `cargo test --test source_modules`
- Focused tests: `spec_import_parser_`, `spec_import_ssrf_`, `spec_import_runtime_`, `blueprint_spec_operations_` + regression tests (`blueprint_http_grant_`, `blueprint_document_digest_`, `vault_dispatch_authority_`, `dependency_tests`).
