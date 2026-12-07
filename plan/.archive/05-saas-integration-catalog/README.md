# 05 — One-Click SaaS Integration Catalog & OpenAPI/MCP Auto-Connectors

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06. Nothing in this plan is implemented beyond the
existing `LocalIntegrationGateway` (`docs/vault-integrations.md`) and portable connection-slug
work in [plan/.archive/blueprint-integration-portability](../blueprint-integration-portability/README.md).

Transform OpenBots' manual HTTP/MCP integration setup into a **plug-and-play SaaS integration
platform** while preserving OpenBots' core zero-trust invariant (agents never see raw API keys or
OAuth tokens):

1. **Declarative OAuth & Connector Manifest Registry:** Refactor hardcoded Google/Gmail OAuth code
   (`src/adapters/integrations/google_*.rs`) into one data-driven `ConnectorManifest` +
   `OAuthProviderEngine` so adding HubSpot, Google Calendar, Microsoft Outlook/Graph, Linear,
   Notion, GitHub, and Stripe requires a reviewed manifest rather than bespoke Rust adapters.
2. **Unified App Catalog & External Gateway Bridges:** Expose first-party connectors, public MCP
   server directory entries, and optional managed integration gateways (Composio, Pipedream,
   Action Gateway) behind one `CatalogSource` port.
3. **SSRF-Safe OpenAPI 3.x & GraphQL Tool Generator:** Import an OpenAPI/GraphQL schema, let an
   admin select allowed operations, and compile them into typed, schema-validated `tool` /
   `http.request` actions bound to a company connection slug—fully portable across Blueprints.
4. **In-Chat Connect Cards:** Let workflows or agents request a missing app connection via a
   transport-neutral `InteractivePromptKind::ConnectAppCard` (shared with Plan 03) that opens a
   one-click OAuth / vault-grant consent flow without leaking secrets into chat history.

### Architectural strategy: refactor `LocalIntegrationGateway`, keep one execution choke point

```text
Catalog Sources (First-Party Manifests | Public MCP Directory | Optional Composio/Pipedream Bridge | OpenAPI/GraphQL Import)
  ──> CatalogService (search, inspect capabilities, install into company)
  ──> Company Connection (slug, allowed origins/paths, generated typed tool schemas)
  ──> Existing LocalIntegrationGateway (src/application/integrations/gateway.rs)
        ├── Generic OAuthProviderEngine (replaces google-only auth/refresh logic)
        ├── Personal/Company Encrypted Vault (AES-256-GCM, explicit grant review)
        ├── Single-flight Token Renewal + Destination/Path Policy Guard
        └── guarded_http / MCP Transport (zero secrets in LLM context; emits AuditLog credential.used)
```

### Integration with existing OpenBots code

- **Refactors:** `src/adapters/integrations/{google_authorization,google_credentials,google_http,google_renewal}.rs`
  into generic `oauth_provider.rs` + declarative manifest descriptors (keeping Gmail HTTP as the
  first manifest so zero behavior regresses).
- **Extends:** `src/application/integrations/{registry,connect,discovery,grants,renewal,gateway}.rs`
  and `src/adapters/workflow_http/` / `src/adapters/workflow_mcp/`.
- **Reuses:**
  - Connection-slug portability from [plan/.archive/blueprint-integration-portability](../blueprint-integration-portability/README.md)
    so imported catalog apps and OpenAPI-generated operations travel cleanly in Blueprints without
    carrying credentials.
  - `InteractivePrompt` from [plan/.archive/03-workplace-messaging](../03-workplace-messaging/01-chat-transport-kit-and-interactive-cards.md)
    for in-chat "Connect App" consent cards.
  - `AuditLogPort` (`credential.used`, `credential.grant.changed`) from
    [plan/04-enterprise-identity-and-audit](../../04-enterprise-identity-and-audit/03-unified-organization-audit-log.md).

## Non-negotiable invariants

1. **Zero-trust credential boundary.** Secrets, OAuth tokens, and refresh tokens live exclusively in
   the encrypted vault and are injected only by `LocalIntegrationGateway` at outbound dispatch time;
   they never appear in workflow state, agent prompts, chat transcripts, or Blueprint exports.
2. **Closed origin & path policy per connector.** Every catalog manifest and OpenAPI import pins
   exact HTTPS origins and allowed path/method templates. Arbitrary URL redirection or SSRF to
   RFC1918/metadata hosts is refused before token refresh or HTTP dispatch.
3. **Explicit user/company grant custody.** Connecting an account to a user's personal vault never
   silently grants a company access; an explicit grant review binds `(vault_account, company,
   connection_slug, allowed_operations)`.
4. **Deterministic single-flight OAuth refresh.** Concurrent workflow steps sharing an expiring
   OAuth token synchronize on one PostgreSQL-leased refresh per account, preventing refresh-token
   revocation storms (e.g., rotating refresh tokens in HubSpot/Microsoft/Google).
5. **Bounded schema ingestion.** OpenAPI/GraphQL imports enforce strict document byte caps,
   `$ref` cycle/depth caps, and operation count caps to prevent parser DoS.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Declarative OAuth and connector registry](01-declarative-oauth-and-connector-registry.md) | `ConnectorManifest` schema, generic `OAuthProviderEngine` refactoring `google_*`, single-flight token renewal, first-party manifests (Gmail, Calendar, Outlook, HubSpot, Linear, Notion, GitHub, Stripe) | Existing `LocalIntegrationGateway` (`src/application/integrations/`) |
| [02 — Managed catalog and external gateway bridges](02-managed-catalog-and-external-gateway-bridges.md) | `CatalogSource` port, searchable catalog service, public MCP server directory browser, pluggable Composio / Pipedream / Action Gateway bridge | 01 |
| [03 — OpenAPI and GraphQL tool generator](03-openapi-and-graphql-tool-generator.md) | Bounded SSRF-safe OpenAPI 3.x / GraphQL importer, operation allowlist selector, typed tool/workflow schema compiler, Blueprint slug integration | 01 and `plan/blueprint-integration-portability` |
| [04 — In-chat connect cards and authoring UI](04-in-chat-connect-cards-and-authoring-ui.md) | `/ui/integrations` searchable catalog & OAuth setup wizard, reusable secret request card, in-chat `ConnectAppCard` flow | 01–03 (and optional Plan 03 chat adapters) |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Zero-trust leakage proofs, OAuth refresh concurrency tests, hostile OpenAPI/SSRF fuzzing, Blueprint portability round-trip, final full CI gate | 01–04 |

## Verification contract

Each batch defines focused unit and PostgreSQL-backed tests (including competing-claimant OAuth
refresh tests). Run focused checks per batch and execute `./scripts/check.sh` once in Step 05.
