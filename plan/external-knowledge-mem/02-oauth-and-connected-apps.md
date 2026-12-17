# 02 — Browser authorization, OAuth and connected apps

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [01](01-authority-and-policy.md). Follow the [common checks](README.md).
Implement a narrow public-client profile of [MCP authorization](https://modelcontextprotocol.io/specification/latest/basic/authorization)
and [native app OAuth](https://www.rfc-editor.org/rfc/rfc8252). Use maintained protocol and
crypto primitives. The root `oauth2` dependency implements a client. Existing Google, Apple
and integration logins do not issue MCP tokens.

## A. Registration, discovery and admission

Use `AppConfig::public_base_url()` as issuer. Validate an absolute HTTPS origin, with HTTP
only on loopback for local testing. Reject userinfo, paths beyond /, query and fragment.
Build all endpoints and the exact resource URI `{issuer}/mcp` from that origin. Request
headers must never determine issuer or callback. With an unusable origin keep external
authorization unavailable and expose a setup error to admins.

| Route | Contract |
| --- | --- |
| `GET /.well-known/oauth-protected-resource/mcp` | RFC 9728 resource, authorization_servers, bearer_methods_supported containing header, implemented scopes |
| `GET /.well-known/oauth-authorization-server` | RFC 8414 issuer, endpoints, scopes, code response, code/refresh grants, token endpoint auth method none, S256 and `authorization_response_iss_parameter_supported: true` |
| `GET /oauth/authorize` | Validate a public-client request, start or resume browser consent |
| `POST /ui/external-apps/consent` | Verified session and same-origin approval or denial |
| `POST /oauth/token`, `POST /oauth/revoke` | Bounded form-encoded OAuth requests independent of browser cookies |
| `POST /mcp` | In 03, missing/invalid token returns 401 with `WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource/mcp"` |

Pre-register `openbot-codex` as a public client with `http://127.0.0.1/callback`. Allow
only the native loopback port to vary per authorization. Match the literal IPv4 host and
path, including spelling, rejecting encoded aliases, userinfo, fragments, extra path/query,
multiple redirect values and other hosts. Store the exact redirect string and compare it
byte-for-byte at exchange. Return `iss` as advertised on all authorization redirects,
including errors. Test the actual callback emitted by [Codex](https://developers.openai.com/codex/mcp/).
Additional harness registrations need their own declared ID, audited callback and test.
Keep the registry local. Omit dynamic registration, arbitrary metadata URL fetching,
client secrets in desktop config, implicit grants and password grants.

Wire public and cookie-protected routes separately in `src/adapters/http/routes/mod.rs`.
Preserve `src/infra/app.rs` security, trace and CORS layers. Add authorization and token
requests to the bounded admission logic in `src/adapters/http/auth_admission.rs`. Limit
query/form to 8 KiB, state to 512 bytes, and reject duplicate security parameters before
mapping to structs. Never log query strings, form bodies, Location, cookies or credentials.
Use `Cache-Control: no-store` and `Referrer-Policy: no-referrer` on sensitive responses.

**Check A** — `external_mcp_discovery_` through `create_app`. Assert canonical metadata,
host spoof resistance, strict redirect matching including ephemeral ports, 413 and 429 behavior,
and unchanged existing sign-in and outbound OAuth routes.

## B. Bind the browser to the request

Use three small Postgres relations. Keep browser requests separate from grants because a
logged-out visitor has no verified user or company yet.

| Record | Data and transitions |
| --- | --- |
| Authorization request | Handle digest, browser binding digest, validated client/redirect/state/challenge/resource and requested scopes, expiry, nullable displayed session and form nonce digest. Replace the nonce on render. Consume once on consent or denial. |
| Authorization code | Unique code digest, company and grant ID, exact redirect, S256 challenge, expires_at, consumed_at. Grant supplies immutable client and resource. Lock and revalidate the row during exchange. |
| Token | Unique token digest, kind, company and grant ID, generation, issued/expiry times, consumed/revoked times. Unique (grant, generation, kind). The grant is the token family. |

Use the grant's current generation to reject stale access tokens. Start at zero before code
exchange, issue generation one on success and increment under the grant lock on refresh.
Bind all artifact lookups to the grant and company even if a digest is globally unique.
Index expiry. Delete expired abandoned requests and unexchanged grants in the bounded sweep.
Keep consumed code witnesses through their replay window and spend no token-row budget on
invalid requests. Never persist the raw verifier, bearer, code or browser binding.

1. Require `response_type=code`, known client, approved redirect, nonempty state, exact
   resource and a valid S256 challenge. Validate scopes as an unordered set, reject unknown
   permissions, never silently widen them. Default an omitted scope to `knowledge.read`.
   Use `knowledge.read` for 03, `memory.personal.read` and `memory.department.read` for 04,
   `memory.personal.write` for 05 and `memory.department.propose` for 06. Require the
   corresponding read permission for each write. Identity is implicit in a valid grant.
2. Persist an expiring pending request (10 minutes) with the validated fields. Use a random
   one-use handle bound to an HttpOnly, SameSite=Lax, Secure-in-production browser cookie.
   Keep the original OAuth state distinct from the server's consent nonce. Before the
   registered redirect has been validated show errors locally. Afterwards return standard OAuth
   errors, preserving state exactly once. No user-controlled login return URLs.
3. Reuse normal OpenBot login. `auth.rs` currently redirects to `/login` without a resume
   target. Add a fixed local resume path for pending consent across each supported login
   completion, preserving unrelated sign-ins. Bind the displayed form to the live
   `VerifiedSession`, account, pending request and a fresh one-use nonce. A second tab or
   account change must cause a mismatch or fresh confirmation, never approve another request.
4. Render registered app name, signed-in identity, company selector limited to eligible
   memberships, checked read permissions, separate unchecked write choices if requested,
   optional eligible department, editable maximum and session expiry. Explain desktop data
   retention, possible external models and which memories become visible. Offer decline.
   Recompute eligible choices server-side after changing company and on final POST.
5. On approval require a nonempty subset of requested scopes, enforce dependencies and
   `0 <= approved <= min(member,policy)`. Require memory enabled for any memory permission.
   Atomically consume the pending request, persist the exact consent witnesses, create a
   single-use 60-second authorization code and record the event. Only activate a usable grant
   on exchange. Clean up abandoned consents. Denial burns the request and creates no grant.

**Check B** — `external_mcp_consent_`. Exercise already signed in, signed out and resumed,
two tabs, account switch, denied consent, stale form, revoked session, disabled company,
forged level/scope/department, and two concurrent approval POSTs. Only one code may issue.

## C. Exchange, rotation and disconnection

Use opaque random 32-byte values from `ring::rand::SystemRandom`, base64url without padding.
Store only domain-separated SHA-256 digests of codes, access and refresh tokens. Keep distinct
token kinds, unique digest indexes, grant and generation, expiry, consumed/revoked timestamps.
Treat verifier and bearer values as secrets. Validate verifier syntax and S256 per RFC 7636.
Issue a 10-minute bearer token and a rotating refresh token whose absolute lifetime is the
earlier of 30 days or the source session expiry. Cap access lifetime likewise. Return the
actually granted scope string, token type and seconds remaining. Send OAuth errors, never HTML.

- On code exchange require the same client, redirect, resource and verifier. Check current
  identity and policy and consume the code once under lock. Issue both tokens atomically.
  Wrong, expired or reused codes fail with `invalid_grant`. Revoke tokens derived from a
  detected replay of a validly bound consumed code. No second successful exchange.
- Refresh locks the grant then token, rechecks 01, validates client and bound resource,
  rotates exactly once and retires the previous access token. Accept omitted refresh
  scope or an identical set. Reject scope changes. If resource is omitted on refresh,
  retain the single bound resource. Refuse any different resource. Retain spent refresh
  digests until family expiry. Reuse of a spent refresh token revokes the family, including
  the winning pair of a concurrent refresh. **Commit revocation before returning the error.**
  A lost rotation response can require reconnection. Advertise this in operations docs.
- Implement RFC 7009 revocation for this client's tokens, with an indistinguishable success
  response for unknown tokens. Disconnect the whole grant. Never let a foreign client
  revoke another client's grant. Permit normal sign-out and session cleanup to invalidate
  access immediately through the live join. Bound cleanup of codes, tokens and requests.

Add `/ui/external-apps` linked from the profile. Show the person's connections with company,
client, authorized scopes, memory destination, approved and current ceilings, last use, expiry
and disconnect. Company admins may list and revoke grants in that company and see paginated
metadata events. Match ownership/company on each POST. Show no secrets, query text or memory
content. Record disconnects and reuse revocations transactionally. This UI is also the home
for write status and review links in 05–06.

**Check C** — `external_mcp_oauth_` and existing `security_session_` tests. Race code exchange
and refresh separately. Verify a refresh replay still revokes after a fresh DB connection,
wrong resource/client/verifier, expired records, logout, policy cycling, redacted error logs,
cross-company revocation and cleanup. Add `scripts/tests/external-mcp-browser.mjs` with
production-rendered fixtures, following the session revocation browser suite. Register fixtures
and browser command in `scripts/check.sh` and CI. Exercise keyboard consent, denial, disconnect
and the 01 panel. Run `node --test scripts/tests/external-mcp-browser.mjs` after fixture generation.
