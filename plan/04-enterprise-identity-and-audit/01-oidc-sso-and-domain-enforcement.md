# 01 — OIDC SSO and Domain Enforcement

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Refactor OpenBots' OAuth login plumbing into a reusable, company-scoped **OpenID Connect (OIDC)**
Single Sign-On engine supporting Okta, Microsoft Entra ID, Google Workspace, and any standard OIDC
issuer, with DNS-verified domain routing and optional password-disable (`sso_only`) enforcement.

Depends on `src/adapters/http/auth.rs`, `src/adapters/http/auth_admission.rs`,
`src/application/session.rs`, and `src/adapters/crypto/`.

## Batch 01A — Schema, verified domains, and company OIDC configuration

Extend `migrations/20260817000000_init_schema.sql` (regenerate `.sqlx` offline metadata):

- `company_sso_providers`:
  - `(id, company_id, slug, display_name, issuer_url, client_id, encrypted_client_secret, scopes, enabled, enforce_sso_only, jit_provision_members, default_access_level, created_at, updated_at)`
  - Encrypted client secret uses the existing versioned AES-256-GCM envelope
    (`CREDENTIAL_ENCRYPTION_KEYS`).
  - Unique `(company_id, slug)` and HTTPS-only `issuer_url` check.
- `company_verified_domains`:
  - `(id, company_id, domain, verification_token, verified_at, sso_provider_id)`
  - Unique `(domain)` once verified (one company claims a domain for IdP discovery; TXT record
    verification `_openbots-verify.<domain>` via bounded DNS resolver before activation).
- `user_sso_identities`:
  - `(id, company_id, sso_provider_id, user_id, external_subject, email_at_link, last_login_at)`
  - Unique `(sso_provider_id, external_subject)` — binds login to the immutable OIDC `sub` claim,
    never mutable email alone.
- Extend `user_sessions` (or session payload) with optional `sso_provider_id` and `auth_method`
  (`password`, `apple_oauth`, `oidc_sso`) so disabling an SSO provider or revoking IdP access can
  immediately invalidate SSO-minted sessions.

**Focused checks:** `sso_config_persistence_` database-backed tests verifying encrypted secret
storage, domain uniqueness, and cross-company FK enforcement.

## Batch 01B — Reusable OIDC engine, PKCE/nonce validation, and `sso_only` gate

Create `src/application/auth/oidc.rs` and `src/adapters/auth/oidc_client.rs` (sharing JWKS caching
with Plan 03's Teams JWT verifier where appropriate via a small `src/adapters/auth/jwks.rs` cache):

1. **OIDC discovery & JWKS verification (`OidcClient`):**
   - Fetches `.well-known/openid-configuration` and JWKS through `src/adapters/guarded_http.rs`
     (blocking RFC1918/link-local/metadata IPs to prevent admin-configured SSRF).
   - Enforces Authorization Code flow + **PKCE (`S256`)** + signed single-use `state` and `nonce`
     cookies (reusing the auth admission rate-limit bucket in `auth_admission.rs`).
   - Validates ID token `iss` (exact match to configured `issuer_url`), `aud` (contains `client_id`),
     `exp`, `nbf`, `nonce`, signature against pinned JWKS, and `email_verified = true`.
2. **Account binding & JIT provisioning:**
   - Matches `(sso_provider_id, sub)` first.
   - On first login for an existing OpenBots user whose verified email matches a verified domain on
     that company, links `(sso_provider_id, sub)` cleanly without creating duplicate users.
   - When `jit_provision_members = true`, creates the `users` row + company `person` principal at
     `default_access_level` atomically inside one transaction.
3. **`sso_only` enforcement choke point:**
   - In `AuthService::login_with_password` and password-reset routes: if the normalized email
     domain belongs to a company with `enforce_sso_only = true` and active `company_sso_providers`,
     reject password authentication with a clean redirect hint (`Continue with SSO`), while still
     enforcing constant-time rate-limit accounting in `auth_admission.rs`.
   - When a user belongs to multiple companies and one enforces `sso_only`, accessing that
     company's routes requires a session authenticated via that company's `sso_provider_id`
     (session-level step-up check in the company auth middleware).

**Focused checks:** `oidc_login_` and `sso_enforcement_` database-backed tests with a local
scripted OIDC IdP + JWKS server:
- Full PKCE + nonce authorization-code round-trip succeeds and binds `sub`.
- Replayed `state`/`nonce`, mismatched `iss`/`aud`, unverified email, or SSRF `issuer_url`
  (`http://169.254.169.254/...`) are rejected.
- `sso_only` blocks password login and rejects password-authenticated sessions trying to access an
  SSO-enforced company.
