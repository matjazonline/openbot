# 1. Register Gmail MCP and its OAuth client

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Failure to reproduce first

Add `gmail_mcp_oauth_registry_and_callback`. Supply only the candidate agent pair,
open `POST /ui/profile/vault/apps/gmail_mcp-read_only/connect` and follow its signed
attempt to the synthetic Google callback. Assert the authorization request uses the
agent client and the resulting account accepts only the pinned MCP destination.
The baseline has no such app. With only login credentials it registers the old HTTP
apps via the fallback in [configured_registry_with_oauth](../../../src/infra/integrations.rs#L233-L292).
Keep the latter case as a release regression in batch 5.

## Ordered implementation

1. **Pin the contract.** Google's [setup](https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server)
   and [toolset table](https://developers.google.com/workspace/gmail/api/reference/mcp)
   list `https://gmailmcp.googleapis.com/mcp/v1self` with the four tools in batch 2.
   This client lacks interactive form elicitation. Ignore the general `/mcp/v1` curl
   examples. Self mode still has unwanted tools and can filter results. Model
   initialization, paginated `tools/list`, JSON and SSE responses, errors and cancellation
   using synthetic equivalents. Compare actual negotiated protocol, tool names, required
   fields, input/output schemas, response envelopes and limits during authorised live
   verification. Cite provider pages next to the implementation.
2. **Make transport explicit.** Extend [ConnectorManifest](../../../src/application/integrations/manifests/mod.rs#L225-L484),
   including parsing, validation, `destinations`, `transport_policy`, `apps` and
   `with_capability_subset`. Make HTTP origin/rules/presets and a first-party MCP
   endpoint with tool policies mutually exclusive. Preserve existing HTTP semantics
   and reject mixed, unknown, empty and duplicate definitions. Require exactly one
   code-owned public HTTPS URL for this app. Compare the raw constant before URL
   normalization, then use `McpEndpoint`, exact `ApprovedDestination` and
   `AppTransportPolicy::McpEndpoint` throughout. Reject suffixes, other paths, query,
   userinfo, fragment and alternate ports. Keep redirect refusal, reserved origins,
   DNS pinning and public IP checks in the guarded client. Never add Google to
   `MCP_INTERNAL_ENDPOINTS`. Test discovery and execution independently.
3. **Define two apps.** Use manifest ID `gmail_mcp` and bundle keys `read_only`,
   `reply_draft`. Expand via `apps()` into the following registrations. Assign a
   distinct logical `auth_config_id` per expanded app, e.g. its full ID, even though
   all four Google MCP apps share one external OAuth client. Keep provider `google`
   and encrypted `google-v1` payload. Retain the identity defaults `openid email`
   plus the exact suffixes below under `https://www.googleapis.com/auth/`.

   | App | Product capabilities | Scope suffixes |
   | --- | --- | --- |
   | `gmail_mcp-read_only` | `gmail.read` | `gmail.messages.readonly` |
   | `gmail_mcp-reply_draft` | `gmail.read`, `gmail.draft` | `gmail.messages.readonly`, `gmail.drafts.create` |

   Trim unavailable tools and their policy with each bundle. Include the allowed
   names, effect, approval floor and constrained argument policy version in
   `CodeOwnedRegistry::policy` alongside existing nonsecret facts so changes require
   fresh consent. `registry.rs:199–215` picks the first matching provider/config/method/schema
   for an account and `choices.rs:18–24` filters by the same fields. A shared config
   would make that ambiguous. Keep `OAuthCredentialAdapter::validate`'s subject,
   client and capability-scope digest and the owner/provider/authorization-key unique
   constraint. Test one subject with all bundle combinations and duplicate connects.
4. **Wire configuration.** Add `GOOGLE_MCP` to `IntegrationOAuthConfig::VENDOR_PREFIXES`
   ([config.rs](../../../src/infra/config.rs#L335-L377)). Use `from_lookup` pair validation
   for `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET`.
   Both absent means unavailable, partial means startup error without values.
   Reject reuse of a configured login client ID. Use `manifest_registration` from
   `gateway_with_config` and its registry builder. No fallback to `GOOGLE_OAUTH_*`
   or `INTEGRATION_GOOGLE_*`. Leave the old HTTP entries only in the unswitched
   baseline list pending batch 5. Ensure the candidate catalogue can construct MCP
   previews without indexing an empty HTTP origin list (batch 2).
5. **Authorize through the existing flow.** Enable Gmail API and Gmail MCP API. In
   Google Auth Platform create a dedicated Web application with **Use this client
   for an AI-powered agent**, consent screen, allowed test users and the exact callback
   from `APP_DOMAIN_NAME`, e.g. `http://localhost:3001/auth/integrations/google/callback`.
   Use HTTPS in deployment. Leave `/auth/google/callback` for login. Use
   [Google's web flow](https://developers.google.com/identity/protocols/oauth2/web-server)
   with PKCE S256, offline access, consent and no incremental union
   (`include_granted_scopes` absent or false). Reuse verified OIDC userinfo, stable
   subject and mailbox label. A mailbox may differ from the login.
6. **Check scopes at all boundaries.** The current `credential.rs:151–176` checks
   only scopes inside the manifest's vocabulary and `provider.rs:137–179` fills an
   absent echo from the request. For these agent apps require an explicit token
   exchange scope set, normalize only documented identity aliases
   (`email` and `https://www.googleapis.com/auth/userinfo.email`), compare
   case-sensitive product scopes and reject unknown extras, including another
   product, `gmail.compose`, `gmail.modify`, `gmail.send` or full mail access.
   Require identity proof independently. On refresh, omitted scope retains the
   previously proven set. An explicit echo must remain equivalent. Apply the same
   rule in payload validation, binding and use. For Google MCP check raw
   scope strings before `credential.rs::canonical_scope` (lines 95–119) can fold
   case or strip prefixes. Share this exact parser across exchange, refresh
   and decode. Preserve other vendors' normalization and omission rules.
   Missing refresh token on first connect fails. Reuse an old one only on
   the existing verified same ready authorization reconnect path.

7. **Prove the current Calendar owner (G06).** [Google OIDC](https://developers.google.com/identity/openid-connect/openid-connect)
   makes `sub` stable but email can change or be reassigned. At connect freeze
   the verified address with subject and authorization. `renewal.rs:122–146`
   retains it and `credential.rs:331–344` checks stored metadata only. In the
   integration adapter factor the bounded Google userinfo verification from
   `oauth_engine/provider.rs:193–219` for use with the **exact** access token
   opening the Calendar session, cached or renewed. Credential resolution must
   carry the pair from the same decoded `GoogleV1Payload` alongside the injection
   and generation privately into MCP preparation. Use `OpenedCatalog.credential`
   for userinfo. Match current verified, nonempty subject and email to that pair
   and the frozen authorization using batch 4 address rules. Return only match
   or denial to the guard. Never pass the bearer back to the host.
   Repeat per [Calendar call](04-calendar.md#ordered-implementation), outside SQL
   locks, under cancellation and deadline. Discard proof on token change.
   Missing, unverified, malformed or unavailable identity blocks use. On proven
   drift mark reconnect required via the existing resolution owner and lock
   order below, conditional on the same authorization and generation. A delayed
   denial must not disable a replacement. Require fresh owner consent and new
   selection and approval. Never silently update or trust a mailbox label.

8. **Screen both products (G07).** [Google requires prompt and response screening](https://developers.google.com/workspace/guides/configure-mcp-security)
   and allows a documented solution users can accept at their own risk. Choose
   one code-owned, versioned local filter shared by the MCP and model adapters.
   No new data recipient. Bind its version and disclosure digest to each app's
   policy and consent. Fail closed if absent, mismatched or unable to inspect.
   Within existing envelope bounds walk all decoded text including nested JSON
   keys, values and adjacent content parts. Fold case, whitespace and separators,
   reject invisible direction controls, unsupported media and excess
   depth or size. Block instruction overrides (e.g. “ignore previous instructions”),
   requests to reveal secrets or export private data, script links and executable
   markup. Cover split phrases. Document rules, false positives and evasions
   including paraphrase and language gaps. Keep tool isolation and human review.

   In `integrations/execute.rs::validate` screen decoded business inputs for
   local and wire callers. In `execution/mcp.rs` bind the filter to the pinned
   Google session. Screen each actual outbound argument set, including nested
   booking calls. At `adapters/mcp/mod.rs::list` and `parse_result` screen pages
   and complete results including tool errors before projection, redaction,
   persistence or consumption. Discard transport error bodies. Preserve existing
   secret and schema checks. Batch 3 covers model turns. Block or filter failure
   ends processing with a fixed reason code.
   Never echo matched text, save blocked results or log bodies, headers, prompts
   or responses in telemetry, traces or proxies. After possible write entry
   retain the intent and reconcile uncertainty, never auto-retry.

## State ownership and recovery

`ui_vault_connect::{start,callback,status,cancel}` calls
[ConnectService](../../../src/application/integrations/connect.rs#L256-L358).
Verify signature, provider, nonce, browser/session, owner, ten-minute expiry, policy,
app and config against the attempt. Consume exactly once before exchanging the code.
Never dispatch by the first matching Google provider. Cancel, expired state, provider
denial, admin block, failed verification or stale reconnect cannot install credentials.

`integrations/connect/completion.rs:78–176` owns the vault transaction. Lock owner,
prior account on reconnect, then processing attempt. Recheck deadline, expected
authorization and verified identity, save encrypted account and terminal attempt
together. A duplicate cannot overwrite a sibling. Replacement invalidates old grants.
Never put code, state, PKCE verifier, token or secret in a log, notice or return URL.
Bind renewal to the existing reusable-refresh protocol in `integrations/resolve`.
Read grant as a hint, then lock owner → per-account advisory transaction lock →
account → re-read grant, status, generation and teardown. Preserve bounded deadlines,
cooldown, generation fencing and session rebuild after renewal. Invalid grant or
scope change requires reconnect. Disconnect disables local use. Google has
`CombinedProject` revocation semantics (`oauth_engine/renewal.rs:10–16`).
Warn that upstream withdrawal can invalidate sibling grants and surface their own
renewal failures. Never claim independent upstream revocation.

## Exit evidence

Use the [common commands](README.md#implementation-and-proof-conventions). **New**
filter `gmail_mcp_oauth_` must cover both bundles, malformed/mixed transports,
login-only and partial settings, wrong callback/session, two overlapping attempts
completed out of order, competing callbacks, absent/broad grants, refresh drift,
eight simultaneous resolutions of one expired generation (one upstream refresh),
reconnect and another vendor. Assert account, authorization and generation deltas,
zero grants on connect and zero HTTP business calls. **Existing** filters
`connector_registry_`, `integration_portability_` and
`oauth_engine_competing_claimants_eight_concurrent_steps_trigger_single_refresh`
guard unaffected behavior. Add `gmail_mcp_oauth_scope_case` for both products
(extend in Calendar). Reject mixed-case scope URLs at exchange and renewal.
Assert no account creation, token replacement or business call. Exact spelling and
documented identity aliases succeed. Keep synthetic and live evidence separate.

Add **new** `gmail_mcp_oauth_g07_screen` for local and decoded requests, discovery,
split overrides, blocked error/result, uninspectable data and clean traffic.
Assert no blocked delivery, payload logging or extra egress. Add
`calendar_mcp_oauth_g06_userinfo` with synthetic cached and refreshed tokens.
Require the session bearer at userinfo, reject another subject or changed,
missing or unverified email and timeouts, accept an unchanged verified pair.
Race an old drift response against reconnect and preserve the new generation.
Repeat through the workers in batches 3–5.
