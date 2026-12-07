# Phase p01 Review Record: Declarative OAuth and Connector Registry

## Round Summary

| Round | Note ID | Snapshot Digest | Base Commit | Verdict | Findings (Crit / High / Med / Low) |
| --- | --- | --- | --- | --- | --- |
| `IC-P01-B1-R1` | `IC-P01-B1-R1-N1` | `20314384eff5991d6d6035ec3faead329f78476aa871475f8f345908c64d3e7d` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **CHANGES REQUESTED** | `0 / 0 / 4 / 1` |
| `IC-P01-B1-R2` | `IC-P01-B1-R2-N1` | `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **PASS** | `0 / 0 / 0 / 0` |

---

## Review Note: `IC-P01-B1-R1-N1`

- **Batch:** `IC-P01-B1` (Batches `01A` + `01B` of `plan/05-saas-integration-catalog/01-declarative-oauth-and-connector-registry.md`)
- **Verified Frozen Snapshot Digest:** `20314384eff5991d6d6035ec3faead329f78476aa871475f8f345908c64d3e7d` (verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p01/docs`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p01/docs/logs/IC-P01-B1-R1.evidence.json` (`PASS: 2, FAIL: 0, NOT EXERCISED: 0`; inspected `logs/p01-build-checks.txt` and `logs/p01-focused-tests.txt`)
- **Verdict:** **CHANGES REQUESTED**

### Positive Verification Highlights
- **Zero-trust boundaries & custody:** `scripts/integration-boundary.py` (including 22/22 self-tests) and `application::transport::dependency_tests` pass. No `HOST` types or adapter imports appear in `src/application/integrations/`. Production `OAuthHttpClient` routes all token/identity calls through `guarded_http::client` (pinned DNS, SSRF-blocked, no redirects, no proxies); `reqwest::Client::builder()` is strictly confined to `#[cfg(test)] OAuthHttpClient::scripted` (asserting `http://127.0.0.1`).
- **Closed origin & method/path/capability policy:** `AuthenticatedExecution::validate` enforces `AppTransportPolicy::HttpRules` (`http_request`) prior to `credentials.resolve()`, preventing token refresh or dispatch on disallowed HTTP methods, paths, `%`-encoded traversal attempts, or missing capabilities. `AppTransportPolicy::HttpRules` is serialized into `AppPolicyDigest`.
- **Single-flight renewal & legacy removal:** `RenewalLockRegistry` (weak-referenced, bounded pruning) + `acquire_pg_advisory_xact_lock` preserve deadlock-free lock ordering (`lock_owner(FOR SHARE)` -> `pg_advisory_xact_lock` -> `load_account(FOR UPDATE)`) and pass all existing `StrictRotating` crash-recovery tests plus 8-way `Barrier` competing-claimants tests (`server.calls() == 1`) for both `Reusable` (Gmail) and `StrictRotating` (HubSpot). Legacy `google_*.rs` files are cleanly removed and `migrations/20260817000000_init_schema.sql` adds `'oauth2-v1'` directly without backward-compatibility shims. `output/website-previews/v2-smb-brand-editorial.png` is untouched.

### Numbered Findings

#### F1 [Medium] — `validate_json_schema` does not actually compile/validate preset JSON Schemas
- **Location:** `src/application/integrations/manifests/mod.rs:489-516`
- **Plan Criterion:** `01B-1` / `01-declarative-oauth-and-connector-registry.md` ("ensuring every manifest parses, uses HTTPS-only origins, declares valid JSON Schemas on all presets, and has non-empty approval defaults on mutating operations").
- **Issue:** `validate_json_schema` only checks that the root value is a JSON object with `"type": "object"`, optional `"properties"` object, and that `"required"` names exist in `"properties"`. It never validates property subschemas, JSON Schema keyword types, regex/depth bounds, or external `$ref`s. A malformed or hostile schema such as `{"type": "object", "properties": {"x": {"type": "bogus", "minimum": "not-a-number", "$ref": "https://evil.invalid/schema"}}}` currently passes `ConnectorManifest::validate()`.
- **Required Fix:** Compile each preset's `input_schema` with OpenBots' existing bounded, no-external-ref schema validator (`crate::application::services::tool_schema::compile(&preset.input_schema)`) inside `validate_json_schema` (retaining the root `type == "object"` and `required ⊆ properties` checks), and add a negative test in `manifest_pack_validates_all_eight_first_party_manifests_and_rejects_malformed_definitions` confirming invalid/external-`$ref` schemas are rejected.

#### F2 [Medium] — `gmail` and `google_calendar` cannot coexist on one Google account (missing incremental authorization)
- **Location:** `src/application/integrations/manifests/definitions/gmail.json:46-49`, `src/application/integrations/manifests/definitions/google_calendar.json:42-45`
- **Plan Criterion:** `01A-2`, `01B-1` (first-party `gmail` and `google_calendar` manifests activated together under `GOOGLE`).
- **Issue:** Both `gmail.json` and `google_calendar.json` share `provider_id: "google"`, `config_id: "google-personal"`, and `credential_schema: "google-v1"`, and `src/infra/integrations.rs` activates both whenever Google OAuth credentials are configured. Because `integration_accounts` enforces `UNIQUE (owner_namespace, owner_subject, provider_id, authorization_key)` where `authorization_key = sha256(sub, client_id)`:
  1. Connecting `google_calendar` as a new account after `gmail` fails with `ConnectStatus::Conflict`.
  2. Reconnecting the existing Google account for `google_calendar` omits `"include_granted_scopes": "true"` in `extra_auth_params`, so Google issues a token carrying only Calendar scopes (dropping `gmail.readonly`/`gmail.send`) and `completion::write` invalidates existing Gmail grants—making it impossible for a user to hold both Gmail and Google Calendar capabilities on the same Google account.
- **Required Fix:** Add `"include_granted_scopes": "true"` to `extra_auth_params` in both `gmail.json` and `google_calendar.json` so Google's OAuth 2.0 incremental authorization preserves previously granted project scopes on reconnect/scope upgrade (matching `RevocationScope::CombinedProject`), and add a focused test verifying `authorization_url` includes `include_granted_scopes=true` and that an account carrying combined Gmail + Calendar scopes passes `validate_use` for both `gmail` and `google_calendar` registrations.

#### F3 [Medium] — `OAuthHttpClient::client_for` bypasses cancellation token and deadline during DNS resolution
- **Location:** `src/adapters/integrations/oauth_engine.rs:107-210`
- **Plan Criterion:** `01A-2` / `IC-PWI-003` (bounded guarded HTTP egress honoring cancellation and request deadlines).
- **Issue:** `post_token_form`, `get_identity`, and `post_identity_graphql` await `self.client_for(endpoint)` *before* entering `self.bounded(req, deadline, cancel)`. Inside `client_for`, `guarded_http::client(&self.policy, &origin)` performs up to a 5-second `tokio::net::lookup_host` without observing `cancel` or `deadline`. An already-cancelled `CancellationToken` or expired/imminent `deadline` still initiates DNS resolution and can return `OAuthHttpError::Unavailable` instead of `OAuthHttpError::Cancelled` (contrast `src/adapters/integrations/execution/http.rs:79-84`, which wraps `guarded_http::client` in `preflight(i.deadline, &c.cancellation, ...)`).
- **Required Fix:** Pass `deadline` and `cancel` into `client_for` and wrap `guarded_http::client(&self.policy, &origin)` in the same `tokio::select!` (`biased; cancel.cancelled() => Err(Cancelled), sleep(remaining) => Err(Unavailable), ...`), checking `cancel`/`deadline` before DNS lookup.

#### F4 [Medium] — Missing negative/wire test coverage for `OAuthProviderEngine` strict rotation, `HttpAuthentication::Basic`, and `IntegrationOAuthConfig`
- **Location:** `src/adapters/persistence/workflow/vault_tests/manifest_pack_tests.rs`, `src/infra/config.rs`, `src/infra/integrations.rs`
- **Plan Criterion:** `01A-1`, `01A-2`, `01A-3`, `01B-2` (strict rotation safety, `BasicAuth` transport injection + redaction, honest env activation).
- **Issue:** Three security-relevant code paths added in `IC-P01-B1` lack direct test assertions:
  1. `OAuthProviderEngine::renew` under `OAuthRefreshPolicy::StrictRotating` (e.g., HubSpot/Microsoft) is only tested when the provider *does* return a replacement `refresh_token`; no test asserts that omitting `refresh_token` in a `StrictRotating` renewal response fails closed (`RenewalFailure::Malformed` / keeps `Pending` without reusing the old refresh token).
  2. `BasicAuth` is tested only with `ScriptedTransport`, never exercising `guarded_http::HttpAuthentication::Basic` (`src/adapters/guarded_http.rs:98-101` + `src/adapters/integrations/execution/http.rs:114-116`) to verify the wire `Authorization: Basic <base64>` header and echo redaction.
  3. `IntegrationOAuthConfig::from_env()` (`src/infra/config.rs:346-366`) has no unit test verifying fail-closed panic on half-configured `INTEGRATION_<VENDOR>_CLIENT_ID`/`_SECRET`, nor asserting that `IntegrationOAuthConfig::VENDOR_PREFIXES` covers every `oauth.env_prefix` in `builtin_manifests()`.
- **Required Fix:** Add focused unit/fixture tests covering all three paths (for `IntegrationOAuthConfig`, factor a pure `from_lookup` helper like `ResendApiConfig::from_values` so half-configured panic tests do not mutate process env).

#### F5 [Low] — Defense-in-depth hardening in secret `Debug`, registry binding, manifest validation, and raw `BasicAuth` parsing
- **Locations:**
  1. `src/infra/config.rs:320-324`: `IntegrationOAuthCredentials` stores `pub client_secret: String` with `#[derive(Debug, Clone)]`, which would print the raw OAuth client secret if ever formatted with `{:?}`. Store `SecretString` (or implement manual `Debug` redacting `client_secret`).
  2. `src/application/integrations/registry.rs:42-52`: `CodeOwnedRegistry::register_with_manifest` does not verify `manifest.app_id()? == entry.app.id`, allowing a manifest to be indexed under a different `AppId`.
  3. `src/application/integrations/manifests/mod.rs:374-379` & `404-487`: `ConnectorManifest::validate` matches each preset's sample path against `&all_caps` instead of the preset's own parsed `required_capabilities` (missing a preset/policy capability mismatch), and `validate_oauth_config` does not reject reserved OAuth keys (`client_id`, `redirect_uri`, `response_type`, `scope`, `state`, `code_challenge`, `code_challenge_method`) in `extra_auth_params`.
  4. `src/application/integrations/registry.rs:295`: `StaticCredentialAdapter::secret` for `StaticSecretMode::BasicAuth` raw `user:pass` format only checks `!raw.contains(':')`, permitting empty username `":password"` unlike the JSON branch (`username.is_empty()`).
- **Required Fix:** Address these four small guards alongside F1–F4.

### Re-Review Instructions
After addressing F1–F5, re-run the build/boundary/migration checks and focused test suites (including the new tests), capture updated evidence under `logs/IC-P01-B1-R2.evidence.json`, freeze a new snapshot digest via `snapshot.sh`, update `HANDOFF.md`, and request `IC-P01-B1-R2`.

---

## Review Note: `IC-P01-B1-R2-N1`

- **Batch:** `IC-P01-B1` (Batches `01A` + `01B` — remediation of `IC-P01-B1-R1-N1` findings `F1`–`F5`)
- **Verified Frozen Snapshot Digest:** `ab7ae1c95647300cd5baa79f40c1467d349c4035fee270d928d4721de586ea61` (verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p01/docs`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p01/docs/logs/IC-P01-B1-R2.evidence.json` (`PASS: 2, FAIL: 0, NOT EXERCISED: 0`; inspected `logs/p01-r2-build-checks.txt` and `logs/p01-r2-focused-tests.txt`)
- **Verdict:** **PASS**

### Disposition of Prior Findings (`IC-P01-B1-R1-N1`)
- **F1 [Medium] — RESOLVED:** `validate_json_schema` (`src/application/integrations/manifests/mod.rs:512-541`) now compiles every preset `input_schema` via `crate::application::services::tool_schema::compile`, enforcing JSON Schema validity, depth/node/regex budgets, and `NoExternalReferences`. Negative tests (`manifest_pack_tests.rs:327-342`) confirm invalid property types and external `$ref`s are rejected.
- **F2 [Medium] — RESOLVED:** Both `gmail.json` (`:48`) and `google_calendar.json` (`:44`) declare `"include_granted_scopes": "true"` in `extra_auth_params`. `oauth_engine_google_incremental_scopes_coexist_across_gmail_and_calendar` (`manifest_pack_tests.rs:1271-1327`) verifies `include_granted_scopes=true` on both authorization URLs and shared multi-scope `validate_use` across both apps in one registry.
- **F3 [Medium] — RESOLVED:** `OAuthHttpClient::bounded_client_for` (`src/adapters/integrations/oauth_engine.rs:123-138`) bounds `client_for` (DNS resolution + `guarded_http::client`) with `tokio::select!` (`biased;`) against `cancel.cancelled()` and remaining `deadline`, and is used by `post_token_form`, `get_identity`, and `post_identity_graphql`.
- **F4 [Medium] — RESOLVED:** All three previously uncovered security paths now have direct regression tests:
  - `oauth_engine_strict_rotating_omitted_refresh_token_fails_closed_preserving_pending` (`manifest_pack_tests.rs:1330-1411`) proves HubSpot omitted `refresh_token` returns `IntegrationError::Credential`, keeps `Pending` (`RetryReason::Pending` on subsequent resolve), and makes exactly 1 upstream call.
  - `oauth_engine_basic_auth_sends_wire_header_and_redacts_response_echo` (`manifest_pack_tests.rs:1414-1465`) verifies real wire `Authorization: Basic <base64>` delivery and response echo redaction through `guarded_http::send_authenticated`.
  - `src/infra/integrations.rs:299-327` verifies `IntegrationOAuthConfig::VENDOR_PREFIXES` covers all builtin OAuth manifests and that half-configured ID-only or secret-only vendor env vars panic closed via `IntegrationOAuthConfig::from_lookup`.
- **F5 [Low] — RESOLVED:** `IntegrationOAuthCredentials.client_secret` is wrapped in `secrecy::SecretString` (`src/infra/config.rs:323`, Debug redaction asserted at `src/infra/integrations.rs:271-274`); `CodeOwnedRegistry::register_with_manifest` enforces `manifest.app_id()? == entry.app.id` (`src/application/integrations/registry.rs:48-50`); `ConnectorManifest::validate` checks presets against their own `required_capabilities` and rejects reserved OAuth query keys in `extra_auth_params` (`src/application/integrations/manifests/mod.rs:368-381,488-508`); and raw `BasicAuth` rejects empty usernames (`src/application/integrations/registry.rs:296-303`). All four guards have direct unit tests.

### Clean Pass Verification
- All build, lint (`clippy -D warnings`), docs, integration boundary (`scripts/integration-boundary.py` + 22/22 self-tests), `sqlx prepare --check -- --all-targets`, `source_modules` (8/8), and 90/90 focused + existing vault/Google/portability/renewal/connect/gateway/contract/dependency tests pass on the frozen snapshot.
- No new issues identified. Phase `p01` (`IC-P01-B1`) is approved to close.
