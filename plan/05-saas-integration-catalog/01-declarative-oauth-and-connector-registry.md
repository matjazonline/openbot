# 01 — Declarative OAuth and Connector Registry

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Eliminate per-vendor OAuth boilerplate by refactoring `src/adapters/integrations/google_*.rs` into
one **Declarative Connector Registry** + **Generic `OAuthProviderEngine`**, and ship a curated
first-party catalog of high-value business SaaS manifests (Gmail, Google Calendar, Microsoft
Outlook/Graph, HubSpot, Linear, Notion, GitHub, Stripe).

Depends on `src/application/integrations/` and `src/adapters/integrations/`.

## Batch 01A — `ConnectorManifest` model and generic `OAuthProviderEngine`

Refactor `src/application/integrations/registry.rs` and `src/adapters/integrations/`:

- Define a strongly-typed `ConnectorManifest` (embedded static YAML/JSON manifests validated at
  startup and compile-checked in unit tests):
  - `id` (e.g., `gmail`, `google_calendar`, `microsoft_outlook`, `hubspot`, `linear`, `notion`,
    `github`, `stripe`), `display_name`, `category`, `auth_kind` (`OAuth2Pkce`, `ApiKeyHeader`,
    `BearerToken`, `BasicAuth`).
  - `oauth`: `authorize_url`, `token_url`, `revoke_url`, `default_scopes`, `scope_bundles` (e.g.,
    `read_only`, `draft_only`, `send_and_write`), `pkce_required`, `extra_auth_params`,
    `identity_endpoint` (optional subject/account-label extractor).
  - `allowed_origins`: exact HTTPS base origins enforced by `LocalIntegrationGateway` before token
    injection.
  - `path_policies`: allowlisted method + path prefix/template rules per operation tier so a
    `read_only` grant cannot invoke write endpoints even if an agent crafts a path.
  - `presets`: ready-to-bind typed operations (name, description, HTTP method/path template, JSON
    Schema for input parameters, `requires_approval_default` flag for mutating actions like
    `stripe.create_refund` or `gmail.send_message`).
- Replace vendor-specific `google_authorization.rs`, `google_credentials.rs`, and
  `google_renewal.rs` with:
  - `src/adapters/integrations/oauth_engine.rs` (handles PKCE `S256`, signed CSRF `oauth_state`,
    token exchange, account metadata lookup, and encrypted vault persistence for ANY OAuth2
    manifest).
  - `src/adapters/integrations/renewal_lock.rs` (PostgreSQL advisory/row-leased single-flight
    refresh so concurrent runs sharing one account refresh the token exactly once and rotate
    refresh tokens safely).
- Keep `src/infra/config.rs` honest: each first-party OAuth connector activates only when its
  explicit `INTEGRATION_<VENDOR>_CLIENT_ID` and `INTEGRATION_<VENDOR>_CLIENT_SECRET` env vars are
  configured (or company-owned OAuth app credentials where supported).

**Focused checks:** `connector_registry_` and `oauth_engine_` database-backed tests:
- Existing `vault_google_e2e_` and `integration_portability_` suites pass unchanged on the
  refactored Gmail manifest.
- Path policy rejects disallowed HTTP methods/paths before refresh or dispatch.
- Competing-claimants test: 8 concurrent workflow steps hitting an expired OAuth token trigger
  exactly 1 upstream token-refresh HTTP call and all 8 succeed with the fresh token.

## Batch 01B — First-party business SaaS manifest pack

Author and test the initial curated business manifests under
`src/application/integrations/manifests/`:

- **Productivity & Calendar:** `gmail`, `google_calendar`, `microsoft_outlook` (mail + calendar
  via Microsoft Graph — also reused by Plan 08 Meeting Bots).
- **CRM & Revenue:** `hubspot` (contacts, companies, deals, notes), `stripe` (customers, invoices,
  subscriptions, payment links; refunds default `requires_approval = true`).
- **Engineering & Ops:** `github` (read-only default bundle + explicit issue/PR write bundle),
  `linear` (issues, comments, cycles), `notion` (pages, databases, search).
- Add a startup & CI manifest verification test ensuring every manifest parses, uses HTTPS-only
  origins, declares valid JSON Schemas on all presets, and has non-empty approval defaults on
  mutating operations.

**Focused checks:** `manifest_pack_` unit tests + scripted local HTTP fixture tests exercising at
least one read and one approval-gated write preset per manifest through `LocalIntegrationGateway`.
