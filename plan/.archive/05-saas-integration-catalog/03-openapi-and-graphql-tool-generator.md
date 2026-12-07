# 03 — OpenAPI and GraphQL Tool Generator

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Allow any business to connect an internal REST/GraphQL API or niche B2B SaaS in minutes by
importing an **OpenAPI 3.0/3.1** specification or **GraphQL introspection/SDL** schema and
compiling selected operations into typed, schema-validated, Blueprint-portable OpenBots tools.

Depends on [01 — Declarative OAuth and connector registry](01-declarative-oauth-and-connector-registry.md)
and [plan/.archive/blueprint-integration-portability](../blueprint-integration-portability/README.md).

## Batch 03A — Bounded, SSRF-safe OpenAPI 3.x & GraphQL parser/compiler

Create `src/application/integrations/spec_import/` (pure Rust, zero network access inside the
parser itself):

- **Hard parser limits:**
  - Max spec size: `2 MiB` (`MAX_SPEC_IMPORT_BYTES`).
  - Max `$ref` resolution depth: `12`; cycle detection rejects recursive pointer loops cleanly.
  - Max imported operations per connection: `64`.
- **Two safe input modes:**
  - Direct upload/paste of YAML/JSON OpenAPI 3.x or GraphQL SDL.
  - Fetch from HTTPS URL through `src/adapters/guarded_http.rs` (blocking private IPs, redirects
    to non-HTTPS/private targets, and oversized responses).
- **Deterministic operation compiler:**
  - Extracts `operationId`, HTTP method, templated path, query/path/header/body JSON Schema, and
    recommended `read_only` vs. `mutating` classification (`GET`/`HEAD` vs. `POST`/`PUT`/`PATCH`/`DELETE`;
    GraphQL `Query` vs. `Mutation`).
  - Produces validated `GeneratedConnectionOperation` records stored on the company's
    `http_connections` row (or companion `http_connection_operations` table keyed by
    `(company_id, http_connection_id, operation_slug)`).
  - Enforces **origin pinning**: the imported base server URL must match the `http_connections.origin`
    approved by the company admin; relative paths cannot escape the origin (`..`, `@`, scheme
    injection rejected).

**Focused checks:** `spec_import_parser_` and `spec_import_ssrf_` unit tests:
- Valid OpenAPI 3.0/3.1 (YAML & JSON) and GraphQL SDL compile into accurate parameter JSON Schemas.
- Path traversal (`../../admin`), `$ref` billion-laughs/cycles, >2 MiB payloads, and private-IP
  spec URLs are cleanly rejected.

## Batch 03B — Runtime dispatch, workflow/agent binding, and Blueprint portability

Wire `http_connection_operations` into existing workflow and Blueprint layers without duplicating
HTTP execution:

- **Execution via existing `workflow_http` + `LocalIntegrationGateway`:**
  - Invoking a generated operation validates input JSON against the compiled JSON Schema, expands
    path/query parameters with strict URL-encoding, renders the body, enforces the connection's
    approval policy (`requires_approval`), and delegates outbound execution to the existing
    `ActionService` -> `LocalIntegrationGateway` HTTP handler.
- **Agent & workflow reuse:**
  - Generated operations appear as selectable tools on Agents (`docs/agent-authoring.md`) and as
    named operation targets in workflow steps (`http.request` referencing `connection_slug` +
    `operation_slug`), eliminating copy-pasted URLs and headers across workflows.
- **Blueprint portability (`src/application/blueprint/`):**
  - Extend Blueprint export/plan/apply so company `http_connection_operations` definitions (slugs,
    method/path templates, schemas, approval flags—never secrets) export and diff cleanly alongside
    connection slots.

**Focused checks:** `spec_import_runtime_` and `blueprint_spec_operations_` database-backed tests:
- Agent/workflow calling a generated operation validates inputs, encodes path params safely,
  respects `requires_approval`, and injects vault credentials without exposing them to the LLM.
- Blueprint export -> import into a second company reproduces the generated operations cleanly with
  unbound credential slots.
