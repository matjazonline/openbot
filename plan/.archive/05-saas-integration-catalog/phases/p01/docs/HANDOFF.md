# Phase p01 Handoff: Declarative OAuth and Connector Registry

- **Status:** Accepted in phase (`IC-P01-B1-R2-N1` PASS — verified snapshot `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61`)
- **Coordination:** Revision 1 (`plan/05-saas-integration-catalog/phases/p01/docs/logs/coordination-rev1.md`)
- **Active batch:** `IC-P01-B1` (Batches `01A` + `01B` — R2 remediation of `IC-P01-B1-R1-N1` findings `F1`–`F5`)
- **Frozen review snapshot:** `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61` (computed via `snapshot.sh plan/05-saas-integration-catalog/phases/p01/docs`)
- **Evidence bundle:** `plan/05-saas-integration-catalog/phases/p01/docs/logs/IC-P01-B1-R2.evidence.json`
- **Reviewer model selection:** `agy usage --json` checked at `p01` start (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `49%`, `gemini-5h` = `79%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## R2 Remediation Summary (`IC-P01-B1-R1-N1` -> `IC-P01-B1-R2`)
- **F1 [Medium] — Full JSON Schema compilation on manifest presets:**
  - Updated `validate_json_schema` in `src/application/integrations/manifests/mod.rs` to compile every preset `input_schema` through `crate::application::services::tool_schema::compile` (enforcing JSON Schema syntax, depth/node budgets, regex limits, and `NoExternalReferences`).
  - Added negative tests in `manifest_pack_tests.rs` proving invalid property types and external `$ref`s are rejected.
- **F2 [Medium] — Google incremental scopes (`include_granted_scopes=true`):**
  - Added `"include_granted_scopes": "true"` to `extra_auth_params` in both `gmail.json` and `google_calendar.json`.
  - Added `oauth_engine_google_incremental_scopes_coexist_across_gmail_and_calendar` verifying `include_granted_scopes=true` on both authorization URLs and shared multi-scope validation across `gmail` and `google_calendar`.
- **F3 [Medium] — Deadline & cancellation bounding on `OAuthHttpClient::client_for`:**
  - Added `OAuthHttpClient::bounded_client_for` in `src/adapters/integrations/oauth_engine.rs` wrapping `client_for` (DNS lookup + `guarded_http::client`) inside `tokio::select!` against `cancel.cancelled()` and remaining `deadline` across `post_token_form`, `get_identity`, and `post_identity_graphql`.
- **F4 [Medium] — Direct regression tests for strict rotation, wire BasicAuth, and half-configured env vars:**
  - Added `oauth_engine_strict_rotating_omitted_refresh_token_fails_closed_preserving_pending` (HubSpot omitted `refresh_token` -> `IntegrationError::Credential`, preserved `pending`, `RetryReason::Pending` on next resolve, `server.calls() == 1`).
  - Added `oauth_engine_basic_auth_sends_wire_header_and_redacts_response_echo` (real loopback server verifying `Authorization: Basic <b64>` on the wire AND redaction of echoed Base64 credential in response body).
  - Added `connector_registry_env_prefixes_cover_every_builtin_oauth_manifest`, `connector_registry_half_configured_oauth_vendor_panics_closed`, and `connector_registry_half_configured_secret_only_panics_closed` in `src/infra/integrations.rs`.
- **F5 [Low] — Defense-in-depth hardening:**
  - Wrapped `IntegrationOAuthCredentials.client_secret` in `secrecy::SecretString` in `src/infra/config.rs` (asserted redacted in `Debug` output).
  - Enforced `manifest.app_id()? == entry.app.id` in `CodeOwnedRegistry::register_with_manifest` (`src/application/integrations/registry.rs`).
  - Matched preset paths against the preset's own `required_capabilities` and forbade reserved OAuth query keys in `extra_auth_params` (`src/application/integrations/manifests/mod.rs`).
  - Rejected empty username (`":pass"`) in raw `BasicAuth` payloads (`src/application/integrations/registry.rs`).

## Verification Summary (`R2`)
- Build, lint, docs, boundary, and SQLx offline checks (`logs/p01-r2-build-checks.txt`): `cargo fmt --all -- --check`, `git diff --check`, `scripts/check-integration-docs.py`, `scripts/integration-boundary.py` + `scripts/tests/integration-boundary.py` (22/22), `scripts/workflow-sample-boundary.py`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`, `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`: **PASS**.
- Focused + regression tests (`logs/p01-r2-focused-tests.txt`): `source_modules` (8/8) + 90/90 lib tests (`connector_registry_`, `oauth_engine_`, `manifest_pack_`, `vault_google_e2e_`, `integration_portability_`, `integration_connect_`, `integration_renewal_`, `integration_gateway_`, `integration_contract_`, `dependency_tests`): **PASS**.
- `trail build`: graph rebuilt cleanly.
