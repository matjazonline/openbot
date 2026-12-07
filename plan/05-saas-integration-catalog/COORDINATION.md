# Plan coordination: 05-saas-integration-catalog

- Authority: /Users/mac02/dev/openbot/plan/05-saas-integration-catalog/COORDINATION.md
- Writer: Root/Author (conversation `eb148f12-87dd-47bc-9cc6-3455bc9af6aa`, continued from `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, `/Users/mac02/dev/openbot`)
- Revision: 6

## Plan-wide instructions
- **IC-PWI-001 / r1 (No backward compatibility):** Per `/Users/mac02/dev/openbot/AGENTS.md` and `plan/05-saas-integration-catalog/README.md`, do not add data backfills, dual reads/writes, legacy decoders, compatibility shims, or staged rollouts for existing data. Schema updates edit `migrations/20260817000000_init_schema.sql` directly and verify against a fresh disposable PostgreSQL database (`SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`).
- **IC-PWI-002 / r1 (Zero-trust credential custody & strict integration boundaries):** Obey `scripts/integration-boundary.py` and `src/application/transport/dependency_tests.rs` strictly:
  - `src/application/integrations/` and `src/domain/integrations/` must never import `HOST` types (`sqlx`, `PostgresPersistence`, `PgPool`, `Session`, `workflow`, `adapters::persistence`, `entities::session`) or adapter/framework crates (`adapters::`, `axum::`, `reqwest::`, `infra::`).
  - No `Serialize` DTO in `src/application/integrations/` or `src/domain/integrations/` may transitively reference any `PRIVATE` credential/proof type (`SecretString`, `CredentialRecord`, `TypedInjection`, `ResolvedCredential`, `VerifiedOwner`, `ExecutionContext`, etc.) except the four existing command types.
  - `integration_{accounts,use_grants,owner_states,connect_attempts,teardown_intents}` tables may only be queried inside `src/adapters/persistence/integrations/`.
- **IC-PWI-003 / r1 (Closed origin/path policy & guarded HTTP egress):** All outbound provider HTTP requests traverse `src/adapters/guarded_http.rs` (`HttpDestinationPolicy`, pinned HTTPS origins, no redirects/proxies, SSRF-blocked). Disallowed origins, HTTP methods, and path prefixes are refused BEFORE token refresh or HTTP dispatch.
- **IC-PWI-004 / r1 (Preserved pre-existing untracked work):** Never touch, stage, or delete `output/website-previews/v2-smb-brand-editorial.png`.
- **IC-PWI-005 / r1 (UI & CSS hygiene):** For Phase 04+ UI work, obey `src/adapters/http/pages/AGENTS.md`: zero inline `<script>` tags, zero daisyUI v4 `*-bordered` classes, use "desk" (never "channel") in UI text nodes, and use only Tailwind/daisyUI utility classes already compiled into `assets/app.css`.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths | Status |
| --- | --- | --- | --- | --- |
| `p01` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p01/docs/HANDOFF.md` | `accepted in phase` (`IC-P01-B1-R2` PASS, digest `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61`) |
| `p02` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p02/docs/HANDOFF.md` | `accepted in phase` (`IC-P02-B1-R2` PASS, digest `428e0b586f5ef88e0cc94ce0bb16c9cd083d1a868b8c835a7657c66c9a847f51`) |
| `p03` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p03/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p03/docs/HANDOFF.md` | `accepted in phase` (`IC-P03-B1-R2` PASS, digest `22a63f735e8c37f881f3b4a5dab2446701e030088d292531f38577a27d5e5dff`) |
| `p04` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p04/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p04/docs/HANDOFF.md` | `accepted in phase` (`IC-P04-B1-R2` PASS, digest `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e`) |
| `p05` | `eb148f12-87dd-47bc-9cc6-3455bc9af6aa` (Gemini 4 Neon High; continued from `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p05/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/phases/p05/docs/HANDOFF.md` | `accepted in phase` (`IC-P05-B1-R2` PASS, digest `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35`) |

## Cross-phase notices
### 05IC-C001 / r1
- State: active
- Origin: `p01` (`IC-P01-B1-R2` PASS, digest `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61`)
- Targets: `p02`, `p03`, `p04`, `p05`
- Instruction/change: Reuse Phase 01's declarative connector contracts: (1) `ConnectorManifest` + `builtin_manifests()` (`src/application/integrations/manifests/mod.rs`), (2) `AppTransportPolicy::HttpRules` (`destinations.rs`, `execute.rs`), (3) `OAuthProviderEngine` + `OAuthHttpClient` (`src/adapters/integrations/oauth_engine.rs`) + `RenewalLockRegistry` (`renewal_lock.rs`), (4) `IntegrationOAuthConfig` (`src/infra/config.rs`), and (5) `CodeOwnedRegistry::{register_with_manifest, manifest, manifests}`. All new `src/application/integrations/*` code must keep obeying `scripts/integration-boundary.py` (zero `HOST` imports, zero `PRIVATE` types in `Serialize` DTOs).
- Verification: `scripts/integration-boundary.py` + `dependency_tests` + `source_modules`.
- Responses:
  - `p02`: acknowledged (`p02/docs/TASK.md`)
  - `p03`: acknowledged (`p03/docs/TASK.md`)
  - `p04`: acknowledged (`p04/docs/TASK.md`)
  - `p05`: acknowledged and satisfied (`p05/docs/TASK.md`, `IC-P05-B1-R2` PASS)

### 05IC-C002 / r1
- State: active
- Origin: `p02` (`IC-P02-B1-R2` PASS, digest `428e0b586f5ef88e0cc94ce0bb16c9cd083d1a868b8c835a7657c66c9a847f51`)
- Targets: `p03`, `p04`, `p05`
- Instruction/change: Reuse Phase 02's catalog & origin-pinning primitives: (1) `validate_https_public_origin` (`src/application/integrations/catalog/mcp_directory.rs`, aligned bit-for-bit with `EndpointPolicy::blocked`) for SSRF-safe public HTTPS origin validation in Phase 03's spec URL fetcher and Phase 04's UI forms; (2) `CatalogService`, `FirstPartyManifestSource`, `McpDirectorySource`, `GuardedMcpDirectoryFetcher`, `McpDirectoryInstaller`, and `ExternalConnectorGateway` for Phase 04's `/ui/integrations` catalog browser and connect flows; (3) `AuthenticatedExecution::execute` structured non-secret `credential.used` / `tool.call` audit events for Phase 03/05 verification.
- Verification: `scripts/integration-boundary.py` + `dependency_tests` + `source_modules` + Phase 03/04/05 focused suites.
- Responses:
  - `p03`: acknowledged (`p03/docs/TASK.md`)
  - `p04`: acknowledged (`p04/docs/TASK.md`)
  - `p05`: acknowledged and satisfied (`p05/docs/TASK.md`, `IC-P05-B1-R2` PASS)

### 05IC-C003 / r1
- State: active
- Origin: `p03` (`IC-P03-B1-R2` PASS, digest `22a63f735e8c37f881f3b4a5dab2446701e030088d292531f38577a27d5e5dff`)
- Targets: `p04`, `p05`
- Instruction/change: Reuse Phase 03's OpenAPI/GraphQL spec import and persistence primitives in Phase 04's `/ui/integrations` wizard and Phase 05's E2E verification: (1) `parse_spec`, `validate_operation_selection`, `GeneratedConnectionOperation`, `ParsedSpecPreview` (`src/application/integrations/spec_import/`), (2) `GuardedSpecFetcher` (`src/adapters/integrations/spec_import.rs`), and (3) `HttpConnectionOperations::{list_spec_operations, import_spec_operations, revoke_spec_operation}` (`src/application/workflow/http.rs` + `src/adapters/persistence/workflow/http.rs`).
- Verification: `scripts/integration-boundary.py` + `dependency_tests` + `source_modules` + Phase 04/05 focused suites.
- Responses:
  - `p04`: acknowledged (`p04/docs/TASK.md`)
  - `p05`: acknowledged and satisfied (`p05/docs/TASK.md`, `IC-P05-B1-R2` PASS)

### 05IC-C004 / r1
- State: active
- Origin: `p04` (`IC-P04-B1-R2` PASS, digest `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e`)
- Targets: `p05`
- Instruction/change: Phase 04 published `/ui/integrations` catalog + OpenAPI/GraphQL import wizard (`src/adapters/http/routes/ui_integrations.rs`, `src/adapters/http/pages/integrations.rs`), `InteractivePromptKind::RequestSecretCard` + `ConnectAppCard` native `/ui` Mailbox/Rooms & Slack/Teams rendering (`src/domain/entities/transport/interactive.rs`, `src/adapters/http/pages/mailbox.rs`, `src/adapters/protocols/{slack/blocks.rs,teams/cards.rs}`), authenticated `/ui/profile/vault/connect`, `/ui/profile/vault/connect-sessions/{session_id}`, and `/ui/profile/vault/request-secret` consent/resume flows (`src/adapters/http/routes/ui_vault_cards.rs`), and unified `http_connection_operations` custody enforcement across `http_tool` and `native_mcp_tool_source_live`. Phase 05 must verify all four integration verification tracks end-to-end, update operator docs naming ONLY env vars read by `src/infra/config.rs`, and pass the full CI verification gate.
- Verification: `scripts/check-integration-docs.py`, `scripts/integration-boundary.py`, `scripts/check.sh` / full verification suite.
- Responses:
  - `p05`: acknowledged and satisfied (`p05/docs/TASK.md`, `IC-P05-B1-R2` PASS; host-unavailable CI gates explicitly recorded as `NOT EXERCISED`)
