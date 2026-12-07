# Phase p03 Review Ledger

| Round | Review Note | Snapshot Digest | Verdict | Reviewer |
| --- | --- | --- | --- | --- |
| `WM-P03-B1-R1` | `WM-P03-B1-R1-N1` | `246fea347e5f359d09a2dd2aaf8553345076d3c7a6a2564189dad3ebc7988d24` | **CHANGES REQUESTED** | `dbb3203c-8fc4-4217-b6ec-f43de16fa6ab` (`gemini-4-neon-high`, pre-authorized fallback) |
| `WM-P03-B1-R2` | `WM-P03-B1-R2-N1` | `97f45ce59dc77b04a70be960d83a1aa3673b2331c2af2cd862865ce6dfd3ea14` | **PASS** | `dbb3203c-8fc4-4217-b6ec-f43de16fa6ab` (`gemini-4-neon-high`, pre-authorized fallback) |

---

## `WM-P03-B1-R1-N1` — CHANGES REQUESTED

- **Verified Snapshot Digest:** `246fea347e5f359d09a2dd2aaf8553345076d3c7a6a2564189dad3ebc7988d24` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p03/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p03/docs/logs/WM-P03-B1-R1.evidence.json` validated cleanly (`PASS: 2`, `NOT EXERCISED: 1`, `FAIL: 0`).
- **Verdict:** **CHANGES REQUESTED**

### Positive Verification Highlights
- **Zero raw `reqwest::Client`:** Every outbound call (OpenID metadata, JWKS, Entra OAuth token, Bot Connector `POST`/`PUT`/`GET`) flows strictly through `ChatHttpClient` (`guarded_http`).
- **Pre-parse JWT gate:** `TeamsWebhookVerifier::verify` validates `Authorization: Bearer <jwt>` (RS256 signature, `iss`, `exp`, `nbf`, unknown-`kid` cooldown) before parsing untrusted JSON or querying Postgres.
- **`serviceUrl` re-validation:** `validate_teams_service_url` enforces HTTPS-only, rejects IP literals, userinfo, query/fragment, and suffix spoofing in production, and is re-checked on every outbound Bot Connector call (`post_activity`, `update_activity`, `list_recent_activities`).
- **Membership-first identity linking & immutable `aadObjectId`:** Both `/ui/profile/identities/teams` and `link_member_teams_identity` enforce active company team membership FIRST before touching installations; ingress requires UUID `from.aadObjectId` without falling back to mutable display name or email.
- **Layering & untracked preservation:** Zero Teams/Bot Framework symbols leaked into `src/domain/` or `src/application/`; `output/website-previews/v2-smb-brand-editorial.png` is untouched.

---

### Blocking Findings

#### `WM-P03-B1-R1-F1` [High] — Fail-open JWT audience (`aud`) check in `TeamsWebhookVerifier::verify` when `TEAMS_APP_ID` is unset
- **Location:** `src/adapters/http/routes/webhooks/teams.rs:91-99`, `src/adapters/http/routes/webhooks/teams.rs:143-151`, `src/adapters/protocols/teams/jwt.rs:113-117`
- **Failure scenario:**
  - When `TEAMS_APP_ID` is not configured (`self.config.app_id == None`, explicitly supported as per-installation app ID mode per `jwt.rs:89-92`), `verify_authorization_header` disables JWT `aud` validation (`validation.validate_aud = false`).
  - Downstream in `webhooks/teams.rs:143-151`, the per-installation audience check uses `if let Some(pinned_app_id) = installation.metadata.get("app_id").and_then(Value::as_str).filter(|s| !s.is_empty()) && claims.aud != pinned_app_id`.
  - If an installation row lacks `metadata.app_id` (or holds a whitespace/non-string value), the check **fails open** and admits the webhook without validating `claims.aud` against anything. Any attacker with their own Azure Bot registration can present a legitimately Microsoft-signed RS256 Bot Framework JWT (`aud = attacker_app_id`) paired with the victim's `channelData.tenant.id` and inject forged `message` or `invoke` activities into the victim company's inbox.
- **Minimal fix:**
  - Fail closed in `src/adapters/http/routes/webhooks/teams.rs:143-151`:
    ```rust
    let pinned_app_id = installation
        .metadata
        .get("app_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| WebhookRejection::unauthorized("missing_pinned_app_id"))?;
    if claims.aud != pinned_app_id {
        return Err(WebhookRejection::unauthorized("audience_mismatch"));
    }
    ```
  - Add a DB-backed test in `teams_adapter_tests.rs` with `config.app_id = None` proving matching `aud` admits, mismatched `aud` returns `401`, and missing/blank `metadata.app_id` fails closed with `401`.

#### `WM-P03-B1-R1-F2` [High] — Unvalidated `tenant_id` interpolated into Entra token URL allows path/query/fragment injection and UUID case-mismatch rejections
- **Location:** `src/adapters/protocols/teams/oauth.rs:211-233`, `src/adapters/protocols/teams/config.rs:128-130`, `src/adapters/protocols/teams/client.rs:159-165`
- **Failure scenario:**
  - `connect_installation` only validates `tenant_id` via `ExternalTenantKey::parse`, which permits any non-control string up to 255 bytes (including `/`, `..`, `?`, `#`, `%`, spaces, and uppercase characters).
  - `TeamsAppConfig::token_url_for_tenant` performs raw string replacement (`self.token_url_template.replace("{tenant_id}", tenant_id)`), and `acquire_token` passes the result directly to `split_url_origin_and_path` + `send_form`.
  - A caller supplying `tenant_id = "x/../../arbitrary/path?foo=1#"` passes `connect_installation`; during `acquire_token`, `Url::parse` resolves `..`, retains `?foo=1`, and truncates `#/oauth2/v2.0/token`, causing `client_id` and `client_secret` to be POSTed to an injected path/query on `login.microsoftonline.com`.
  - Separately, an uppercase Entra Tenant UUID (e.g., `"AAAAAAAA-1111-2222-3333-BBBBBBBBBBBB"`) is stored uncanonicalized (unlike `aadObjectId` in `oauth.rs:481-486`), causing exact-string tenant pinning in `webhooks/teams.rs:137` and `ingress.rs:438` to reject every lowercase `channelData.tenant.id` webhook as `403 unpinned_tenant`.
- **Minimal fix:**
  - Parse and canonicalize `tenant_id` as a lowercase UUID via `Uuid::parse_str` in `connect_installation` (and canonicalize/parse UUID `tenant_id` in `webhooks/teams.rs` and `ingress.rs` if case differences occur).
  - Make `token_url_for_tenant(&self, tenant_id: &str) -> Result<String, String>` validate that `tenant_id` is a valid UUID (or strictly `[A-Za-z0-9-]+` with no path/query/fragment characters) before substituting into `token_url_template`.
  - Add focused tests rejecting path-traversal/query-injection `tenant_id` values and verifying canonical UUID normalization.

#### `WM-P03-B1-R1-F3` [High] — `TeamsEgressClient::send_part` permanently dead-letters deliveries on HTTP `401` instead of refreshing the invalidated OAuth token and retrying once
- **Location:** `src/adapters/protocols/teams/egress.rs:607-623`, `src/adapters/protocols/teams/egress.rs:626-670`, `src/adapters/protocols/teams/client.rs:231-235`
- **Failure scenario:**
  - `client.rs:231` documents `invalidate_token` as `"Evicts any cached OAuth token for an installation (on disconnect or 401 retry)"`, yet `egress.rs:612-621` invalidates the cached token on HTTP `401` and immediately returns `ProviderSendOutcome::Terminal { class: FailureClass::Authentication, .. }`.
  - Whenever a cached OAuth token expires early (clock skew, Entra signing key rotation, or server-side revocation) while `OauthClientSecret` is still valid, `DeliveryWorker` permanently fails (`terminal_failure`) the Teams message or Adaptive Card refresh instead of acquiring a fresh token and retrying.
  - Additionally, unconditional `invalidate_token` on `401` can evict a fresh token already populated by a concurrent caller unless compared against the stale token that failed; and `reconcile_part` (`egress.rs:668`) swallows `401` without evicting the stale cached token.
- **Minimal fix:**
  - Add token-matched invalidation (e.g., `invalidate_token_if_matches(installation_id, &stale_token)` using constant-time or secret equality) and, on HTTP `401` from `post_activity` / `update_activity`, invalidate the stale token, re-acquire a fresh token once via `resolve_connection`, and replay the request once. Return `ProviderSendOutcome::Terminal { class: FailureClass::Authentication, .. }` only if token re-acquisition fails with `Authentication` or the retry also returns `401`.
  - In `reconcile_part`, evict a stale token on `401` before returning `StillUnknown` so the subsequent probe refreshes cleanly.
  - Add a focused test in `teams_adapter_tests.rs` where the mock returns `401` once against a stale cached token, asserting token re-acquisition and successful delivery without terminal failure.

#### `WM-P03-B1-R1-F4` [Medium] — Entra admin consent route `/install` redirects to unmounted `/api/integrations/teams/callback` (`404`) leaving `TeamsConsentStateCodec::verify` unreachable
- **Location:** `src/adapters/protocols/teams/config.rs:81-92`, `src/adapters/protocols/teams/oauth.rs:78-95, 177-203`, `src/adapters/http/routes/teams_oauth.rs:31-53`
- **Failure scenario:**
  - `GET /api/companies/{company_id}/integrations/teams/install` issues a signed CSRF `state` (`TeamsConsentStateCodec::issue`) and returns an Entra ID `admin_consent_url` whose default `redirect_uri` is `https://{host}/api/integrations/teams/callback` (`config.rs:90`).
  - However, `/api/integrations/teams/callback` is never mounted in `teams_oauth::router()` and `TeamsConsentStateCodec::verify` has zero callers anywhere in `src/`. Any admin completing Entra admin consent hits an immediate `404 Not Found` and the signed CSRF state is never verified.
- **Minimal fix:**
  - Mount authenticated `GET /api/integrations/teams/callback` in `src/adapters/http/routes/teams_oauth.rs` that verifies the signed `state` via `TeamsConsentStateCodec::verify` (enforcing `state.user_id == user.id`, active company admin role, and `admin_consent == "True"`), validates the returned `tenant` UUID, and either completes installation using configured deployment credentials (`TEAMS_APP_ID` + `TEAMS_CLIENT_SECRET`, when available) or returns the verified `{ company_id, tenant_id, admin_consent: true }` result for finalizing `/connect`.
  - Add focused tests covering valid callback verification plus tampered, expired, and cross-user `state` rejections.

#### `WM-P03-B1-R1-F5` [Low] — `TeamsJwtVerifier::fetch_jwks` does not validate `metadata.jwks_uri` origin/scheme and `strip_teams_at_mentions` misses `<at ...>` tags with attributes
- **Location:** `src/adapters/protocols/teams/jwt.rs:218-235`, `src/adapters/protocols/teams/ingress.rs:474-495`
- **Failure scenario:**
  1. `fetch_jwks` accepts any `metadata.jwks_uri` returned by the OpenID discovery JSON and fetches it via `ChatHttpClient`. Because `guarded_http` permits public HTTPS origins, a misconfigured or compromised `TEAMS_OPENID_CONFIG_URL` response could redirect JWKS fetching to an arbitrary public host or embed userinfo.
  2. `strip_teams_at_mentions` only searches for literal lowercase `"<at>"`, leaving Teams tags with attributes such as `<at id="0">Triage</at>` or uppercase `<AT>Triage</AT>` unstripped, which breaks `@slug` mention normalization and room/DM addressing.
- **Minimal fix:**
  1. In `fetch_jwks`, validate `metadata.jwks_uri` has no embedded credentials/userinfo, uses HTTPS (unless `allow_insecure_http_for_tests`), and matches `oid_origin` (or an allowlisted Microsoft identity host suffix such as `botframework.com`, `microsoftonline.com`, `microsoft.com`).
  2. In `strip_teams_at_mentions`, parse `<at>` / `<at ...>` and `</at>` case-insensitively (matching `<at` followed by `>` or whitespace up to `>`), and add a unit test covering `<at id="0">Triage Bot</at>`.

---

### Non-Blocking Suggestions
- **`S1` (`src/adapters/protocols/teams/client.rs:49-53, 198-203`):** `acquire_token` discards the parsed `retry_after` duration from `ChatHttpError::RateLimited { retry_after, detail }` and substitutes `MIN_RETRY_AFTER` (1s). Forwarding `RateLimited` via `TeamsApiError::Http(other)` preserves the provider's clamped `Retry-After` on token endpoint throttling.
- **`S2` (`src/adapters/protocols/teams/egress.rs:504-510`):** Include `PacingScope::Conversation` alongside `PacingScope::Installation` for `InteractiveCardRefreshPayload` when `refresh.external_thread_key` is present, matching `TeamsWirePayload::UpdateActivity`.
- **`S3` (`src/adapters/protocols/teams/config.rs:193-239`):** Harden `validate_teams_service_url` edge cases: reject leading-dot domains (`host_str.starts_with('.')`), reject percent-encoded traversal (`%2e%2e`) in `path`, restrict production ports to `None | Some(443)` when `!allow_insecure_http`, and bracket IPv6 literals (`[{host_str}]`) when `allow_insecure_http == true`.
- **`S4` (`src/adapters/protocols/teams/jwt.rs:166`):** Refresh `let now = Instant::now();` inside the `refresh_lock` block in `resolve_decoding_key` rather than reusing the timestamp captured prior to awaiting the mutex.

---

### Evidence & Test Quality Assessment
- **Build/lint/migration gate (`logs/p03-build-checks.txt`):** Verified fresh-DB migration, `cargo fmt --check`, `git diff --check`, `cargo sqlx prepare --check -- --all-targets`, offline `cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, and `source_modules` (8/8 PASS).
- **Focused suite (`logs/p03-focused-tests.txt`):** 14/14 PASS (`dependency_tests` 6/6, unit tests 3/3, DB-backed `teams_adapter_tests` 5/5). Existing assertions in `teams_adapter_tests.rs` are genuine (real Postgres + `DecisionFixture` + real RS256 JWKS + local axum Bot Connector mock + 8-way concurrent `Barrier` test).
- **`scripts/transport-boundary-check.sh`:** Honestly reported `NOT EXERCISED` (`rg` absent on PATH); independently verified zero Teams/Bot Framework leakage in `src/domain/` and `src/application/` via `git grep` alongside passing Rust `dependency_tests`.
- **Missing test coverage required for R2:** Add focused tests for `F1` (`config.app_id = None` + missing `metadata.app_id` fail-closed), `F2` (path-traversal/query-injection and uppercase `tenant_id`), `F3` (`401` token invalidation + refresh + retry recovery), `F4` (admin consent callback verification & CSRF rejection), and `F5` (`<at id="0">` + untrusted `jwks_uri` rejection).

---

## `WM-P03-B1-R2-N1` — PASS

- **Verified Snapshot Digest:** `97f45ce59dc77b04a70be960d83a1aa3673b2331c2af2cd862865ce6dfd3ea14` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p03/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p03/docs/logs/WM-P03-B1-R2.evidence.json` validated cleanly (`PASS: 2`, `NOT EXERCISED: 1`, `FAIL: 0`).
- **Verdict:** **PASS** (**ACCEPTED IN PHASE**)

### Resolution Audit (`WM-P03-B1-R1-F1` – `F5` and `S1` – `S4`)
- **`WM-P03-B1-R1-F1` [High] — RESOLVED:** `src/adapters/http/routes/webhooks/teams.rs:147-161` now fails closed (`401 missing_pinned_app_id`) when `config.app_id` is `None` and `installation.metadata["app_id"]` is absent/blank, while strictly enforcing `claims.aud == expected_app_id` whenever pinned. Verified by DB-backed regression test (`teams_adapter_tests.rs:939-994`).
- **`WM-P03-B1-R1-F2` [High] — RESOLVED:** `canonical_teams_tenant_id` (`config.rs:281-286`) strictly parses and lowercase-canonicalizes Entra UUIDs across `connect_installation` (`oauth.rs:251-252`), `verify_admin_consent_callback` (`oauth.rs:236-237`), `token_url_for_tenant` (`config.rs:129-132`, fallible `Result`), `webhooks/teams.rs:134-136`, and `TeamsInboundDecoder::decode` (`ingress.rs:438-445`). Verified by path-injection refusal and uppercase UUID admission tests (`config.rs:467-471`, `teams_adapter_tests.rs:447-463, 538-555, 908-937`).
- **`WM-P03-B1-R1-F3` [High] — RESOLVED:** `TeamsBotConnectorClient::invalidate_token_if_matches` (`client.rs:239-251`) performs token-matched cache eviction, and both `TeamsEgressClient::send_part` (`egress.rs:535-645`) and `reconcile_part` (`egress.rs:662-708`) refresh once and retry on HTTP `401` before failing terminally. Verified by DB-backed 401 refresh-and-deliver test (`teams_adapter_tests.rs:2068-2134`).
- **`WM-P03-B1-R1-F4` [Medium] — RESOLVED:** Authenticated `GET /api/integrations/teams/callback` mounted in `src/adapters/http/routes/teams_oauth.rs:37-40, 152-166`, verifying signed state via `TeamsInstallationService::verify_admin_consent_callback` (`oauth.rs:217-243`: signature, purpose, expiry, `state.user_id == user.id`, `admin_consent == "True"`, canonical tenant UUID) and enforcing `require_company_admin`. Verified with valid, cross-user, expired, and tampered state assertions (`teams_adapter_tests.rs:465-534`).
- **`WM-P03-B1-R1-F5` [Low] — RESOLVED:** `validate_teams_jwks_uri` (`config.rs:297-338`, invoked in `jwt.rs:218-221`) pins `jwks_uri` scheme, userinfo, fragment, and OpenID/Microsoft identity host; `strip_teams_at_mentions` (`ingress.rs:478-543`) strips `<at ...>...</at>` case-insensitively with UTF-8-safe byte boundaries. Verified by unit tests (`config.rs:442-466`, `ingress.rs:759-762`).
- **`S1`–`S4` — ALL RESOLVED:** Entra `429 Retry-After` preserved via `TeamsApiError::Http` (`client.rs:204`), `PacingScope::Conversation` added for `InteractiveCardRefreshPayload` (`egress.rs:510-515`), `validate_teams_service_url` hardened for leading dots / pre-parse traversal / non-443 ports / IPv6 brackets (`config.rs:191-268`), and `Instant::now()` refreshed inside `refresh_lock` (`jwt.rs:164`).

### Invariants & Evidence Confirmation
- **Zero raw `reqwest::Client::new()`** across all Teams files; **zero Teams leakage** in `src/domain/` or `src/application/`; `output/website-previews/v2-smb-brand-editorial.png` untouched.
- **Retained R2 logs verified:** `logs/p03-r2-build-checks.txt` (fresh-DB migration, `fmt`, `git diff --check`, `sqlx prepare --check`, offline `check`, `clippy -D warnings`, `source_modules` 8/8 PASS) and `logs/p03-r2-focused-tests.txt` (14/14 PASS covering all R1 + R2 regressions).
- **Outcome:** **PASS — ACCEPTED IN PHASE.**
