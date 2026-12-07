# Phase p02 Task: Managed Catalog and External Gateway Bridges

- **Plan:** `plan/05-saas-integration-catalog/02-managed-catalog-and-external-gateway-bridges.md`
- **Coordination:** Revision 2 (`plan/05-saas-integration-catalog/phases/p02/docs/logs/coordination-rev2.md`)
- **Cross-phase notices acknowledged:** `05IC-C001 / r1` (`ConnectorManifest`, `builtin_manifests()`, `AppTransportPolicy::HttpRules`, `scripts/integration-boundary.py` purity in `src/application/integrations/`).
- **Batch:** `IC-P02-B1` (Batches `02A` + `02B`)
- **Base commit:** `56f108ab3176643562a2a0be45fcd6cd8b8150ec` (building on accepted Phase `p01` snapshot `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61`)
- **Reviewer model selection:** `agy usage --json` checked at `p02` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `45%`, `gemini-5h` = `89%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## Scope & Acceptance Criteria
- **02A-1 (`CatalogSource` port, `CatalogService`, `FirstPartyManifestSource`):**
  - Create `src/application/integrations/catalog/` defining `CatalogSource`, `CatalogEntry` (`source_kind`, `entry_id`, `display_name`, `description`, `category`, `auth_modes`, `capabilities`, `verified_origin`, `install_preview`), `CatalogQuery`, `CatalogService`, and `FirstPartyManifestSource` reading Phase 01's compiled registry.
  - Keep `src/application/integrations/catalog/` 100% pure (zero `HOST`/`PRIVATE`/`adapters::` imports).
- **02A-2 (`McpDirectorySource` & safe MCP directory installation):**
  - Implement `McpDirectorySource` with bounded JSON parsing, TTL caching, and offline/empty fallback when `MCP_DIRECTORY_URL` is unset (never mandatory at startup).
  - Implement `GuardedMcpDirectoryFetcher` + `McpDirectoryInstaller` under `src/adapters/integrations/catalog.rs` reusing `guarded_http::client`, `McpPersistence::create_mcp_connection`, and `McpClient`, pinning HTTPS origins, refusing non-HTTPS / loopback / RFC1918 / link-local / metadata origins, and keeping newly installed MCP connections disabled with zero `tool_grants` until explicit admin review.
- **02B-1 (`ExternalConnectorGateway` bridge for Composio, Pipedream, Action Gateway):**
  - Create `src/adapters/integrations/gateways/` implementing `ExternalConnectorGateway` (supporting `Composio`, `Pipedream`, and `ActionGateway`) as both a `CatalogSource` and an action discovery/import/lifecycle service backed by company-scoped `workflow_http_connections` + `workflow_http_operations` + `LocalIntegrationGateway` (`guarded_http`).
  - Enforce `approval_required = true` by default on every imported non-read action unless an admin explicitly opts into auto-approval.
  - Emit structured non-secret `credential.used` / `tool.call` audit events on dispatch.
  - Cleanly disable/revoke imported operations and connection access when a gateway connection is disabled or removed, and preserve zero-degradation self-hosted operation when no external gateways are configured.
- **02A/02B Verification (`catalog_search_`, `mcp_directory_install_`, `external_gateway_bridge_`):**
  - Offline catalog search & filtering tests, MCP directory install/pinning/SSRF-refusal tests, and DB-backed external gateway bridge tests with a local scripted gateway mock verifying two-company isolation, write approval defaults, `LocalIntegrationGateway` execution, and clean removal on disable.

## Verification Plan
- `cargo fmt --all -- --check`
- `git diff --check`
- `python3 scripts/check-integration-docs.py`
- `python3 scripts/integration-boundary.py` + `python3 scripts/tests/integration-boundary.py`
- `python3 scripts/workflow-sample-boundary.py`
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`
- `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`
- Focused unit + PostgreSQL-backed tests: `catalog_search_`, `mcp_directory_install_`, `external_gateway_bridge_`, `connector_registry_`, `manifest_pack_`, `dependency_tests`.
