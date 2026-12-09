# Review: 4db92462 — plan/05-saas-integration-catalog

Commit: `4db9246207964e0a28d75f7aa314a646c975d5ae` — "Implement plan/05-saas-integration-catalog (p01-p05):
declarative OAuth catalog, gateway bridges, OpenAPI/GraphQL generator, connect cards UI, and E2E
verification".

Reviewed 2026-12-08 against HEAD (`8e73f7f0`); line numbers refer to HEAD. This was a static review
only: nothing was built or run. It covered two parts:
- the OAuth engine, renewal, managed catalog, gateway bridges and connect UI;
- the OpenAPI/GraphQL generator, HTTP execution and Blueprint `http_operations`.

Provider behaviour was checked against the vendors' public OAuth documentation where noted. The
headline findings were re-checked by hand against the code.

No backward compatibility: any fix that changes schema or stored payloads resets the database instead
of migrating (see `AGENTS.md`).

## Summary

| # | Severity | Category | Finding |
|---|----------|----------|---------|
| 1 | high | correctness | HubSpot connect always fails, and other manifests probably don't match real token responses |
| 2 | high | correctness | A generated operation's response check compares the whole `{status, headers, body}` result against the body's schema, so list and `required` responses fail after the upstream call has already succeeded |
| 3 | high | security | Agent-written message bodies render as trusted connect/secret cards, and their button can point at any HTTPS host |
| 4 | medium | security | Scope bundles and capability tiers do nothing: every connect asks for every scope, and path-rule capability checks always pass |
| 5 | medium | security | A GraphQL `document` is never checked against `operation_kind`, so a Blueprint can label a mutation as a read |
| 6 | medium | correctness | One unsupported construct anywhere in a spec aborts the whole import, and the size budgets apply to the whole document |
| 7 | medium | architecture | Gateway bridges, MCP-directory install and card producers never run in production, yet the docs say they ship |
| 8 | low | correctness | The preview accepts operation slugs that commit then rejects, and a failed commit leaves an orphan connection |
| 9 | low | reliability | The MCP directory fetch has no failure cache or single-flight, and one bad entry discards the whole index |
| 10 | low | correctness | Blueprint `http_operations` origin and method are not normalized: the plan passes, then apply fails or never settles |
| 11 | low | reliability | Blueprint apply bypasses the 256-connection cap, after which the company's connection list stops loading |
| 12 | low | bad-practice | Oversized modules and functions, raw SQL in route handlers, a GET handler that writes, a startup `panic!`, query parameters with no size limit |

---

## 1. HubSpot connect always fails, and other manifests probably don't match real token responses

- **Severity:** high
- **Category:** correctness
- **Verdict:** CONFIRMED for HubSpot. PLAUSIBLE for Microsoft, Linear and GitHub Apps.
- **Locations:**
  - `src/adapters/integrations/oauth_engine.rs:853-892`:
    - A token response without `scope` is rejected as `MissingPermissions` whenever the manifest declares any scopes.
    - Every `default_scopes` entry must also appear literally in the returned scope list.
  - `src/adapters/integrations/oauth_engine.rs:771`: scopes are always joined with spaces.
  - `src/adapters/integrations/oauth_engine.rs:1207-1208`, `src/adapters/persistence/integrations/resolve/mod.rs:96-101`: `require_refresh_token: false` means `NoRenewal`, which ignores `expires_at`.
  - `src/application/integrations/manifests/definitions/hubspot.json`, `microsoft_outlook.json:16-20`, `linear.json:17-28`, `github.json:34-35`

**Problem:**
- **HubSpot:** its documented code-exchange response is `{token_type, refresh_token, access_token, expires_in}`, with no `scope` field, so every connect fails.
- **Microsoft:** it typically echoes only resource scopes (e.g. `https://graph.microsoft.com/mail.read`), not the `openid` and `offline_access` the manifest requires back.
- **Linear:** it documents the authorize `scope` parameter as comma-separated, and it rotates refresh tokens even though the manifest says `reusable`.
- **GitHub App user tokens** expire after 8h but would be treated as non-renewing, so the account would still show Ready while every call fails.
- The tests pass only because the scripted fixtures echo a space-separated `scope` (`manifest_pack_tests.rs:670,841,855`; `catalog_e2e_tests.rs:1347`).

**Failure scenario:** An operator sets `INTEGRATION_HUBSPOT_*` and a user completes consent. The token exchange returns 200 without `scope`, the attempt ends with "Required app permissions were not granted", and no HubSpot account can ever be connected. Outlook is probably affected the same way.

**Fix direction:**
- Add a per-provider manifest flag that treats a missing `scope` as "granted as requested" (RFC 6749 §5.1), and stop requiring OIDC/offline pseudo-scopes in the response.
- Add a manifest field for the scope delimiter.
- Correct Linear's refresh semantics, and honour `expires_at` for providers that don't renew.
- Make the scripted fixtures replay each vendor's documented response shape.

## 2. A generated operation's response check compares the whole `{status, headers, body}` result against the body's schema, so list and `required` responses fail after the upstream call has already succeeded

- **Severity:** high
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/integrations/spec_import/openapi.rs:596-622`: `extract_success_response_schema` keeps the body schema, including `required`, `additionalProperties` and array types.
  - `src/application/workflow/http.rs:192-225`: that schema becomes `ToolSnapshot.contract.output_schema`.
  - `src/adapters/guarded_http.rs:146`: the provider result is the envelope `{status, headers, body}`.
  - `src/application/workflow/actions/dispatch.rs:217-241`: `validate_action_result` checks that result against `output_schema` for every target except MCP.
  - `src/adapters/persistence/workflow/action_receipts.rs:257,314`: called in `commit_remote`, after the provider has acted.
  - `src/application/workflow/registry/actions.rs:104-112` vs `:174-190`: `http.request` declares the envelope, but `tool.call` uses the body schema.

**Problem:** A generated operation's result is the envelope, but it is validated against the body's schema. It passes only when the body schema happens to accept the envelope. The existing tests use a response schema with no `required` and no array, so they never notice.

**Failure scenario:**
- `GET /contacts` returning `{type: array}`: every call fails with "Invalid action result".
- `POST /refunds` returning `{type: object, required: [id]}`: the write succeeds upstream, but no receipt can be committed. The caller sees a failure, and a retry with a new tool call and approval repeats the write.
- Workflows that read `steps.x.output.id` get the envelope instead of the body.

**Fix direction:** Pick one shape. Either wrap the generated schema as `{status, headers, body: <schema>}` in `generated_operation_to_http_operation`, or return only `body` for generated operations. Add a runtime test whose response schema is an array with `required`.

## 3. Agent-written message bodies render as trusted connect/secret cards, and their button can point at any HTTPS host

- **Severity:** high
- **Category:** security (credential phishing via prompt injection)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/http/pages/mailbox.rs:2688-2693`: decodes `InteractivePrompt::decode_in_app_card(&message.body)` for any outbound `Agent`/`System` message.
  - `src/domain/entities/transport/interactive.rs:160-197` (`validate_safe_action_url`): accepts `https://<any host>/ui/profile/vault/...`.
  - `src/adapters/http/pages/integrations.rs:832-897`: renders the `href` and a "Protected Credential" badge.
  - `connect_app_card` and `request_secret_card` have no non-test callers, so in production agent text is the *only* source of these cards.

**Problem:**
- Agent bodies are model output, which untrusted inbound content can steer.
- Any outbound agent message whose body is the `{"openbot_interactive_card_v1": …}` envelope is rendered as a native OpenBots card.
- The action URL's host is never compared with `APP_DOMAIN_NAME`, despite the error text claiming it must target OpenBots.
- The card's company, destination and scopes are free text taken from the same body.

**Failure scenario:**
1. An inbound email instructs the agent to reply with a `request_secret_card` envelope whose action URL is `https://evil.example/ui/profile/vault/request-secret?label=Stripe live key`.
2. Staff opening the thread see a genuine-looking "Protected Credential" request.
3. Clicking it opens the attacker's page, which collects the key.

**Fix direction:**
- Decode cards only from a trusted channel: a dedicated prompt-delivery row or a server-signed envelope, never `message.body`.
- Restrict `action_url` to relative paths, or to the configured public origin.
- Build card metadata on the server from verified proposal data.

## 4. Scope bundles and capability tiers do nothing: every connect asks for every scope, and path-rule capability checks always pass

- **Severity:** medium
- **Category:** security (least privilege)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/integrations/execute.rs:70-75`: passes `&entry.app.capabilities`, the app's full list, as the granted capabilities.
  - `src/application/integrations/destinations.rs:138-150` (`HttpPathRule::matches`)
  - `src/adapters/integrations/oauth_engine.rs:606-619` (`requested_scopes`)
  - `src/adapters/http/routes/ui_vault_connect.rs:99-103`
  - `src/application/integrations/manifests/mod.rs:247-286`: `with_capability_subset` is used only in tests.
  - `src/application/integrations/manifests/definitions/github.json:48-58`
  - `src/adapters/http/routes/ui_vault_cards.rs:294`, `src/adapters/http/pages/integrations.rs:930-937`

**Problem:**
- `HttpPathRule` capability requirements are checked against the full capability list, not the grant's, so they are always satisfied.
- Connect always requests every capability's scopes, and nothing in production reads `scope_bundles`.
- The GitHub "issue/PR write" tier allows POST/PATCH on any path under `/repos/`.
- Linear's only rule (`POST /graphql`, requiring `linear.read`) lets mutations through.
- The consent page shows the *query-string* scopes, not the scopes the OAuth request will actually ask for.

**Failure scenario:**
- A user who wants read-only GitHub gets a `repo` token.
- A company HTTP operation such as `PATCH /repos/{o}/{r}` with `{"private": false}` passes the "defense-in-depth" path policy.
- Plan 01 required that "a `read_only` grant cannot invoke write endpoints"; that requirement is not met.

**Fix direction:**
- Carry the selected bundle or capabilities on the connect attempt and on the grant, and request only those scopes.
- Evaluate `HttpRules` against the grant's capabilities.
- Narrow the GitHub write rules to `/issues` and `/pulls`.
- Show the real requested scopes on the consent page.

## 5. A GraphQL `document` is never checked against `operation_kind`, so a Blueprint can label a mutation as a read

- **Severity:** medium
- **Category:** security
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/integrations/spec_import/mod.rs:252-277`: `document` is checked only for non-empty and ≤16 KiB; `read_only` comes from the stored `operation_kind`.
  - `src/application/blueprint/document/mod.rs:221` (`to_generated`)
  - `src/application/blueprint/preview.rs:424-437`: the plan callout shows method, path and approval, but not the document.
  - `src/adapters/persistence/workflow/change_watch_fetch.rs:239,303`: change-watchers trust `read_only`.

**Problem:** A Blueprint `http_operations` entry can declare `operation_kind: query`, `read_only: true` and `requires_approval: false` together with `document: "mutation { deleteAll… }"`. It passes parse, plan and apply, and the result runs a mutation with the connection's credential and no approval.

**Failure scenario:** An agent drafts the Blueprint, possibly after a prompt injection. The approver sees "HTTP operation `query.list_users` on `crm` (POST /graphql, approval=auto)" and approves it. The agent, or a change-watcher polling it automatically, can then run the mutation.

**Fix direction:** In `validate()`, rebuild the document from `field_name`, `variable_names` and the selection set, or parse it and require exactly one operation of the declared kind. Show the document in the plan callout.

## 6. One unsupported construct anywhere in a spec aborts the whole import, and the size budgets apply to the whole document

- **Severity:** medium
- **Category:** correctness / reliability
- **Verdict:** CONFIRMED (the node-count estimate below is approximate)
- **Locations:**
  - `src/application/integrations/spec_import/openapi.rs:331` with `mod.rs:26-28`: one `RefResolver` and one budget for the whole document (`MAX_RESOLVED_NODES`=16,384, `MAX_REF_EXPANSIONS`=2,048).
  - `openapi.rs:428+441,505+519,605+614`: values that were already resolved are walked again.
  - `openapi.rs:302-317`, `mod.rs:316-319`: every root server must match the pinned origin, and server variables are refused.
  - `openapi.rs:416-462`: merging path-level and operation-level parameters.
  - `openapi.rs:546,663`: `pattern` is copied verbatim, then a hard `tool_schema::compile` runs.
  - `graphql.rs:692-693,847-850`: recursive input types return `Err(Limit)`.
  - `src/application/integrations/mod.rs:40-41`: errors map to generic text.

**Problem:**
- Each of these errors propagates with `?` out of the whole-document compile instead of skipping the one affected operation.
- The node budget is spent on every operation in the spec, even though at most 64 can be imported.
- The user sees only "Invalid vault input" or "Vault limit reached", with nothing about which operation or construct failed.

**Failure scenario:** Any one of these legal, common spec features rejects the entire spec:
- a spec listing both a production and a sandbox server, or `https://{region}.api.x.com`;
- an operation that overrides a path-level parameter;
- query parameters named `filter[status]` or `$top`;
- a lookahead `pattern`;
- a recursive `Node { children: [Node] }` type, or Hasura/Prisma GraphQL schemas (whose `*_bool_exp` inputs are always recursive);
- about 40 CRUD operations sharing a 25-field schema (more than 16,384 nodes).

**Fix direction:**
- Compile each operation separately with its own budget, and skip failures with a recorded reason.
- Resolve only the schema that was selected.
- Pick the server matching the pinned origin and ignore the rest.
- Fall back to a permissive schema for recursive or unsupported fragments.

## 7. Gateway bridges, MCP-directory install and card producers never run in production, yet the docs say they ship

- **Severity:** medium
- **Category:** architecture / documentation (`AGENTS.md`: production docs must not promise behaviour the app lacks)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/integrations/gateways/mod.rs:180,252,415,515,582`
  - `src/adapters/integrations/catalog.rs:113,124,194`: `#[cfg_attr(not(test), expect(dead_code, reason = "Wired … in Phase 04"))]`, which would fail the build if the code were ever used.
  - `src/adapters/http/pages/integrations.rs:302-321`
  - `docs/vault-integrations.md:38-44`

**Problem:**
- `ExternalConnectorGateway`, `McpDirectoryInstaller` and every gateway connect, import and disable path are unreachable outside tests.
- MCP-directory catalog entries render without an install action.
- Nothing in production emits `ConnectAppCard` or `RequestSecretCard`, yet the docs say "Openbot emits a structured `ConnectAppCard` or `RequestSecretCard`…".
- The 1,149-line `catalog_gateway_tests.rs` tests code that no user can reach.

**Failure scenario:**
- An operator sets `MCP_DIRECTORY_URL`. Every `/ui/integrations` view then fetches a remote list of servers that can never be installed.
- A workflow waiting on `integration.connected` can only resume if an agent hand-writes the card JSON, which is the unsafe path in #3.

**Fix direction:** Either wire these up (routes, plus card emission from the workflow or agent connect step), or remove the code and the documentation claims.

## 8. The preview accepts operation slugs that commit then rejects, and a failed commit leaves an orphan connection

- **Severity:** low
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/integrations/spec_import/mod.rs:608-658` (`normalize_operation_slug` and `validate_operation_slug`)
  - `src/application/workflow/http.rs:200`: `TypeName::parse` requires every dotted part to start with a letter or `_`.
  - `src/adapters/persistence/workflow/http.rs:590`
  - `src/adapters/http/routes/ui_integrations.rs:586-606`: `create_http` and `import_spec_operations` run in separate transactions.

**Problem:** The fallback slug for `GET /v1.0/users` is `get_v1.0_users`, which the preview accepts. At commit, `TypeName::parse` rejects it, and the whole import rolls back with a generic error. The connection row was already committed by then.

**Failure scenario:** A spec with dotted versions in its paths and no operationIds can never be imported. Retrying with "new connection" then fails with "slug already exists".

**Fix direction:** Validate slugs with `TypeName::parse`, or prefix parts that start with a digit. Create the connection and import its operations in one transaction.

## 9. The MCP directory fetch has no failure cache or single-flight, and one bad entry discards the whole index

- **Severity:** low
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/integrations/catalog/mcp_directory.rs:212-232`: the cache is written only on success.
  - `src/application/integrations/catalog/mcp_directory.rs:130-133`: `?` inside the per-entry loop.
  - `src/adapters/integrations/catalog.rs:53-102`
  - `src/adapters/http/routes/ui_integrations.rs:187,235`

**Problem:**
- Every catalog page and htmx search fetches the directory inline.
- Failures are never cached, and concurrent cache misses each make their own fetch.
- One invalid entry rejects the whole directory.

**Failure scenario:**
- When the directory host blackholes, every catalog view stalls for up to about 35s (DNS plus the request timeout), and each view makes a new outbound request.
- One malformed upstream entry silently empties the MCP catalog.

**Fix direction:** Add a short negative-cache TTL, single-flight (or background) refresh, and a tight per-fetch deadline. Skip and log invalid entries instead of failing the whole index.

## 10. Blueprint `http_operations` origin and method are not normalized: the plan passes, then apply fails or never settles

- **Severity:** low
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/blueprint/parse.rs:502-528`: `HttpOrigin::parse` is used only to validate, and the raw string is kept.
  - `src/application/blueprint/plan/units.rs:368,403`: raw string comparison.
  - `src/adapters/persistence/blueprint_apply/http_operations.rs:33-49,84-101`

**Problem:** The plan compares the raw origin string with the stored normalized one. The method is compared as a raw string too, although `HttpMethodPolicy::parse` ignores case.

**Failure scenario:**
- `origin: https://api.example.com/` (trailing slash, uppercase host or `:443`): the plan is clean, then apply fails with Forbidden and rolls back.
- `method: get`: every apply plans the operation again and bumps the connection revision, which invalidates frozen vault snapshots.

**Fix direction:** Canonicalize `origin` (through `HttpOrigin`) and `method` (upper case) when the document is tidied during parsing.

## 11. Blueprint apply bypasses the 256-connection cap, after which the company's connection list stops loading

- **Severity:** low
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/blueprint_apply/http_operations.rs:13-53`: no count check. `create_http` refuses at `count >= 256` (`src/adapters/persistence/workflow/http.rs:338-346`).
  - `src/adapters/persistence/workflow/http.rs:254-260`: `list_http` returns an error when there are more than 256 rows.
  - `src/application/blueprint/parse.rs:502-552`: no limit on distinct connections per document.

**Failure scenario:** One 256 KiB Blueprint can create hundreds of connections. After that, `list_http` fails for every manager, breaking the connections page and the "import into existing connection" path.

**Fix direction:** Enforce the company cap in `ensure_unbound`, and cap distinct connections per document during parsing.

## 12. Oversized modules and functions, raw SQL in route handlers, a GET handler that writes, a startup `panic!`, query parameters with no size limit

- **Severity:** low
- **Category:** bad-practice (`src/AGENTS.md` rules)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/integrations/oauth_engine.rs` (1,301 lines); its `exchange` method (`:785-914`) is about 130 lines.
  - `src/adapters/http/pages/integrations.rs` (1,152 lines).
  - `src/adapters/http/routes/ui_vault_cards.rs:161-170,726-764,798-818`: HTTP handlers run raw SQL against `connect_card_sessions`, `workflow_waits` and `background_tasks`, bypassing the persistence ports.
  - `GET /ui/profile/vault/connect` writes a row on every visit.
  - `src/infra/config.rs` (`IntegrationOAuthConfig::from_lookup`) uses `panic!` for startup validation, although its caller already returns `anyhow::Result`.
  - The `scopes` and `correlation` query parameters are only bounded by database CHECKs (2048/256 bytes), so oversized input becomes a 500 instead of a 400.

**Fix direction:**
- Split the modules and move the session and wait queries behind persistence methods.
- Make the connect page side-effect free on GET, or make the write idempotent.
- Return `Err` from config validation instead of panicking.
- Bound the query fields in the handler.

---

## Reviewed and found sound

- **OAuth redirect URI:** built from `APP_DOMAIN_NAME`, not trusted from the Host header. It is restricted to HTTPS or local HTTP and may not contain a query, fragment or userinfo.
- **OAuth state:** bound to a hash of the browser session. The callback's provider is checked against the attempt. PKCE S256 is used where the manifest requires it, and both token-endpoint client authentication methods (credentials in the request body or in an HTTP Basic header) are handled.
- **OAuth HTTP calls:** routed through `guarded_http`, with a deadline that also covers DNS, a body cap and no redirects. Secrets stay `SecretString` throughout, and `Debug` output is redacted.
- **Google manifest:** includes `access_type=offline`, `prompt=consent` and `include_granted_scopes`, and enforces `email_verified`. Nothing guaranteed by the deleted `google_*.rs` files was lost.
- **Renewal locking:** the lock registry is shared, advisory-lock ordering cannot deadlock, and the reservation/deadline protocol for strictly rotating providers fails safe into reconnect when a holder dies.
- **Connect cards:** the proposal binding and run authorization (p04 F1/F2) are fixed. Proposals are single-use, expiring and member-scoped. Connect sessions are bound to the user with a 30-minute expiry. `SafeReturnTarget` only allows same-origin `/ui/` paths.
- **Route protection:** the new POST routes are in `WRITE_ROUTES` (CSRF), credential routes are rate-limited, and the consent, request-secret and catalog pages are HTML-escaped.
- **Spec fetch:** guarded client, pinned DNS, private and metadata IPs blocked, no redirects, a single deadline and a 2 MiB cap. The YAML anchor/alias/tag pre-scan works, and `$ref` cycle and depth limits hold.
- **Generated requests:**
  - Path parameters use RFC 3986 unreserved-only encoding with an explicit `.`/`..` refusal, so `../admin` and `a/b?x=1` cannot escape. Query values are encoded.
  - Header parameters are allowlisted, and auth and cookie parameters are dropped.
  - GraphQL arguments travel only as variables.
- **Credential host binding:** `request_url` re-checks the origin, and the vault grant's destination must equal the connection origin. `policy_revision` is a digest of the wire template, so changing the template invalidates earlier approvals.
- **Blueprint export:** omits secrets, and refuses more than 512 operations instead of truncating.
- **Config keys:** `INTEGRATION_<VENDOR>_*` keys are built from each manifest's `env_prefix`, and `MCP_DIRECTORY_URL` is read in `src/infra/config.rs`; all of them match `docs/deploy.md`.
