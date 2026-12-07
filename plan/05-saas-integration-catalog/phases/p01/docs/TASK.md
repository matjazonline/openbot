# Phase p01 Task: Declarative OAuth and Connector Registry

- **Plan:** `plan/05-saas-integration-catalog/01-declarative-oauth-and-connector-registry.md`
- **Coordination:** Revision 1 (`plan/05-saas-integration-catalog/phases/p01/docs/logs/coordination-rev1.md`)
- **Batch:** `IC-P01-B1` (Batches `01A` + `01B`)
- **Base commit:** `56f108ab3176643562a2a0be45fcd6cd8b8150ec`
- **Reviewer model selection:** `agy usage --json` checked at `p01` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `49%`, `gemini-5h` = `79%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## Scope & Acceptance Criteria
- **01A-1 (`ConnectorManifest` model & `AppTransportPolicy` method+path+capability rules):**
  - Define strongly-typed `ConnectorManifest` under `src/application/integrations/manifests/` (`id`, `display_name`, `description`, `category`, `auth_kind` [`OAuth2Pkce`, `ApiKeyHeader`, `BearerToken`, `BasicAuth`], `oauth`, `allowed_origins`, `path_policies`, `capabilities`, `presets` with JSON Schema & `requires_approval_default`).
  - Extend `AppTransportPolicy` (`src/application/integrations/destinations.rs`) and `AuthenticatedExecution` (`src/application/integrations/execute.rs`) so HTTP method + path prefix/exact + capability rules are enforced BEFORE credential resolution, token refresh, or outbound HTTP dispatch.
  - Support `BasicAuth` (`InjectionMethod::Basic` + `guarded_http::HttpAuthentication::Basic`) alongside `Bearer` and `ApiKeyHeader`.
- **01A-2 (Generic `OAuthProviderEngine` & `RenewalLock` replacing `google_*.rs`):**
  - Replace vendor-specific `src/adapters/integrations/{google_authorization,google_credentials,google_http,google_renewal}.rs` with generic `src/adapters/integrations/oauth_engine.rs` (PKCE `S256`, signed CSRF `oauth_state`, token exchange, configurable identity lookup, encrypted vault persistence, reusable & strict-rotating renewal, guarded HTTP client) and `src/adapters/integrations/renewal_lock.rs` (single-flight account renewal lock + PostgreSQL advisory/row-lease coordination).
  - Update `src/infra/config.rs` and `src/infra/integrations.rs` so each OAuth connector activates only when its explicit `INTEGRATION_<VENDOR>_CLIENT_ID` and `INTEGRATION_<VENDOR>_CLIENT_SECRET` env vars are configured (preserving `GOOGLE_OAUTH_CLIENT_ID`/`GOOGLE_OAUTH_CLIENT_SECRET` fallback for Google and fail-closed half-configured startup checks).
- **01A-3 (Compatibility with existing vault/Google/portability suites & concurrency):**
  - Existing `vault_google_e2e_`, `integration_portability_`, `integration_connect_`, `integration_renewal_`, and `integration_gateway_` tests pass unchanged on the refactored Gmail manifest.
  - Path policy rejects disallowed HTTP methods/paths (and read-only grants attempting write methods) before refresh or dispatch.
  - Competing-claimants test: 8 concurrent tasks hitting an expired OAuth token trigger **exactly 1** upstream token-refresh HTTP call and all 8 succeed with the fresh token (verified for both reusable and strict-rotating renewal).
- **01B-1 (Curated first-party business SaaS manifest pack):**
  - Ship embedded, startup-validated manifests under `src/application/integrations/manifests/` for all 8 business connectors: `gmail`, `google_calendar`, `microsoft_outlook`, `hubspot`, `stripe`, `github`, `linear`, `notion`.
  - Verify every manifest parses, uses HTTPS-only origins and OAuth URLs, declares valid JSON Schemas on all presets, matches declared `path_policies`, and sets `requires_approval_default = true` on all mutating presets.
- **01B-2 (End-to-end preset execution through `LocalIntegrationGateway`):**
  - Scripted local HTTP fixture tests exercise at least one read preset and one approval-gated write preset per manifest (all 8 manifests) through `LocalIntegrationGateway`.

## Verification Plan
- `cargo fmt --all -- --check`
- `git diff --check`
- `python3 scripts/check-integration-docs.py`
- `python3 scripts/integration-boundary.py`
- `python3 scripts/tests/integration-boundary.py`
- `python3 scripts/workflow-sample-boundary.py`
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`
- `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`
- Focused unit + PostgreSQL-backed tests: `connector_registry_`, `oauth_engine_`, `manifest_pack_`, `vault_google_e2e_`, `integration_portability_`, `integration_connect_`, `integration_renewal_`, `integration_gateway_`, `integration_contract_`, `dependency_tests`.
