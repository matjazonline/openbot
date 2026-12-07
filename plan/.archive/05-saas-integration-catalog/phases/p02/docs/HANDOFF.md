# Phase p02 Handoff: Managed Catalog and External Gateway Bridges

- **Status:** Accepted in phase (`IC-P02-B1-R2-N1` PASS)
- **Coordination:** Revision 2 (`plan/05-saas-integration-catalog/phases/p02/docs/logs/coordination-rev2.md`)
- **Active batch:** `IC-P02-B1` (Batches `02A` + `02B`)
- **Frozen review snapshot:** `428e0b586f5ef88e0cc94ce0bb16c9cd083d1a868b8c835a7657c66c9a847f51` (computed via `snapshot.sh plan/05-saas-integration-catalog/phases/p02/docs`)
- **Evidence bundle:** `plan/05-saas-integration-catalog/phases/p02/docs/logs/IC-P02-B1-R2.evidence.json`
- **Reviewer model selection:** `agy usage --json` checked at `p02` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `45%`, `gemini-5h` = `89%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## R2 Remediations Addressing `IC-P02-B1-R1` (`F1`–`F5`)
- **F1 [High] — Route external gateway connections & imported actions end-to-end through `LocalIntegrationGateway` (`AuthenticatedExecution`):**
  - Refactored `src/adapters/integrations/gateways/mod.rs` so `connect_company_gateway` creates a pinned `workflow_http_connections` row with `bearer: false` and binds it via `IntegrationGateway::create_static_account` + `IntegrationBindings::{propose, confirm}` to an encrypted vault account (`static-api-key` for Composio `X-API-Key`, `static-bearer` for Pipedream / Action Gateway `Authorization: Bearer`).
  - Updated `import_selected_actions` so every imported `HttpOperation`'s `input_schema` is directly executable by `http.request` (`method` and `path` pinned via `enum: [exact]`, action arguments validated under `body`).
  - Added structured non-secret `credential.used` and `tool.call` `tracing::info!` audit records inside `AuthenticatedExecution::execute` (`src/application/integrations/execute.rs`) alongside `credential.grant.changed` on gateway connect/revoke.
  - Expanded `external_gateway_bridge_company_isolation_approval_defaults_execution_and_clean_removal` in `src/adapters/persistence/workflow/vault_tests/catalog_gateway_tests.rs` to execute an imported read action, verify approval gating on an imported write action, execute an admin auto-approved write action, and prove post-revocation refusal end-to-end through `HttpRuntime::with_integrations` + `LocalIntegrationGateway` + `ScriptedTransport` (verifying `X-API-Key` wire injection and zero secret echo).
- **F2 [Medium] — Align IP blocklist with `EndpointPolicy::blocked`:**
  - Updated `is_non_public_ip` in `src/application/integrations/catalog/mcp_directory.rs` to match `src/adapters/mcp/policy.rs:145-176` bit-for-bit (including `0.0.0.0/8`, `192.0.0.0/24`, `192.0.2.0/24`, `198.18.0.0/15`, `198.51.100.0/24`, `203.0.113.0/24`, `240.0.0.0/4`, `255.255.255.255`, IPv6 `documentation`, `multicast`, `unspecified`, IPv4-mapped `::ffff:0:0/96`, and NAT64 `64:ff9b::/96`).
- **F3 [Medium] — Graceful source degradation, `source_kind` enforcement, and uncapped `CatalogService::get`:**
  - Updated `CatalogService::search` (`src/application/integrations/catalog/mod.rs`) to degrade gracefully when an optional remote source errors (preserving remaining sources and emitting structured warnings) while filtering out any spoofed entry whose `entry.source_kind != source.source_kind()`.
  - Updated `CatalogService::get` to scan sources without the 200-entry search display cap.
- **F4 [Medium] — Origin consistency & fail-closed revoke ordering:**
  - Updated `McpDirectoryInstaller::install_pending_review` (`src/adapters/integrations/catalog.rs`) to call `entry.validate()` and reject any entry whose `verified_origin` does not match the parsed pinned endpoint origin.
  - Updated `ExternalConnectorGateway::disable_and_revoke_gateway` (`src/adapters/integrations/gateways/mod.rs`) to verify `connection.origin == self.origin` and execute fail-closed ordering: `set_http_enabled(false)` first, then `revoke_use_grant` (vault grant revocation), then revoking imported `workflow_http_operations`.
- **F5 [Low] — Blank slug filtering & negative boundary coverage:**
  - Updated `ExternalConnectorGateway::discover_actions` to skip empty/blank `app.slug` values before building `entry_id`.
  - Added dedicated assertions in `catalog_gateway_tests.rs` covering `MAX_MCP_DIRECTORY_BYTES`, `MAX_MCP_DIRECTORY_ENTRIES`, `MAX_GATEWAY_ACTIONS_PER_IMPORT`, `ExternalGatewayAction::validate`, spoofed `source_kind`, failing optional source graceful degradation, `CatalogService::get` beyond 200 entries, extended IPv4/IPv6 blocklist, and `verified_origin` mismatch refusal.

## Verification Summary (`R2`)
- `cargo fmt --all -- --check`, `git diff --check`, `scripts/check-integration-docs.py`, `scripts/integration-boundary.py`, `scripts/tests/integration-boundary.py` (22/22), `scripts/workflow-sample-boundary.py`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`: **PASS** (`logs/p02-r2-build-checks.txt`).
- `cargo test --test source_modules` (8/8) + 21/21 focused & regression tests (`catalog_search_`, `mcp_directory_install_`, `external_gateway_bridge_`, `connector_registry_`, `manifest_pack_`, `dependency_tests`): **PASS** (`logs/p02-r2-focused-tests.txt`).
- `trail build`: graph refreshed cleanly.
