# 02 — Managed Catalog and External Gateway Bridges

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Give businesses access to hundreds of SaaS apps without requiring OpenBots to maintain hundreds of
OAuth client registrations by introducing a pluggable **`CatalogSource` port** that aggregates:
(1) first-party manifests from Step 01, (2) a searchable public MCP server directory, and (3)
optional self-hosted/BYOK external connector gateways (Composio, Pipedream, DigitalOcean Action
Gateway).

Depends on [01 — Declarative OAuth and connector registry](01-declarative-oauth-and-connector-registry.md).

## Batch 02A — `CatalogSource` port and public MCP server directory

Create `src/application/integrations/catalog/`:

- Define `CatalogSource` trait returning normalized `CatalogEntry` descriptors (`source_kind`,
  `entry_id`, `display_name`, `category`, `auth_modes`, `capabilities`, `verified_origin`,
  `install_preview`).
- Implement `FirstPartyManifestSource` (reads Step 01's compiled registry).
- Implement `McpDirectorySource`:
  - Fetches and caches a configured MCP server directory index (configurable URL with offline/empty
    fallback for air-gapped deployments; never mandatory at startup).
  - Installing an MCP directory entry creates a standard OpenBots `mcp_connections` row (reusing
    existing `src/adapters/workflow_mcp/` and `LocalIntegrationGateway` MCP consent checks),
    pinning the HTTPS origin and requiring explicit admin review of discovered tools before
    enabling them on agents or workflows.

**Focused checks:** `catalog_search_` and `mcp_directory_install_` tests verifying offline behavior
when no directory URL is configured, tool-discovery pinning, and refusal of non-HTTPS or private-IP
MCP origins.

## Batch 02B — Optional external connector gateway bridges (Composio / Pipedream / Action Gateway)

Create `src/adapters/integrations/gateways/`:

- Define a thin `ExternalConnectorGateway` adapter implementing `CatalogSource` + tool execution
  routing through existing `LocalIntegrationGateway`:
  - Company admin connects their own **Composio**, **Pipedream Connect**, or **Action Gateway**
    account (storing the encrypted gateway API key in the company vault, scoped to one company).
  - Tool discovery imports selected app actions as typed OpenBots connection operations with
    explicit `requires_approval` toggles per action (defaulting to approval-required for any
    non-read action until an admin explicitly marks it auto-approved).
  - Execution dispatches via `guarded_http` / remote MCP through `LocalIntegrationGateway` under
    the company's workflow lease and emits `credential.used` / `tool.call` audit records (Plan 04).
- **No vendor lock-in:** External gateways are strictly optional adapters; self-hosted deployments
  with zero external gateway keys continue to use first-party manifests, direct MCP, and Step 03's
  OpenAPI importer with zero degraded UX.

**Focused checks:** `external_gateway_bridge_` database-backed tests with a local scripted gateway
mock verifying company isolation, approval-default enforcement on imported write actions, and
clean removal when a gateway connection is disabled.
