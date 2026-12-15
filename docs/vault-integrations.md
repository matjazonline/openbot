# Private integration accounts, SaaS catalog, and OAuth connectors

Openbot ships `LocalIntegrationGateway`: account custody, consent, renewal, catalog search,
and authenticated HTTP/MCP transports run in the application process. Production methods cover:

- **Static credentials:** `static-bearer`, `static-api-key`, and first-party static manifests
  (`stripe`).
- **Declarative first-party OAuth 2.0 + PKCE connectors:** `gmail`, `google_calendar`,
  `microsoft_outlook`, `hubspot`, `github`, `linear`, and `notion`, compiled as validated
  manifests in `src/application/integrations/manifests/definitions/` with pinned HTTPS origins,
  closed method/path rules, and per-account single-flight token renewal.
- **Public MCP server directory, external connector gateways, & OpenAPI 3.x / GraphQL tool generation:**
  - Optional public MCP directory listing and install (`MCP_DIRECTORY_URL`, disabled by default for
    air-gapped deployments). Unit managers and company administrators can install listed servers
    into a managed unit (`POST /ui/integrations/mcp-directory/install`) in a disabled state with
    zero tool grants, inspect discovered tools, and approve reviewed tools
    (`POST /ui/integrations/mcp-connections/{connection_id}/approve-tools`, defaulting to
    **Require approval**).
  - An optional BYOK external action gateway bridge (`INTEGRATION_GATEWAY_ACTION_URL`, disabled
    by default) speaking OpenBot's own discovery format. Company administrators can connect a
    company gateway using a vault-stored API key, import selected actions into origin-pinned
    HTTP operations (writes default to **Require approval**; only a GET or HEAD action may be
    labelled read-only), and disable & revoke both vault grants and imported operations across
    company administrators. The Composio and Pipedream bridges are not available: their
    discovery and execution do not match those vendors' current APIs, so enabling either stops
    startup.
  - Bounded OpenAPI/GraphQL operation generation, pinned to one HTTPS origin per company HTTP
    connection. Each operation compiles on its own; one the importer cannot compile is listed
    in the preview with the reason, and the rest import.

The workspace OAuth, second Google app and custom API-key app in tests are extension fixtures.
They do not enable unconfigured vendors or Gmail MCP. The registered API-key app permits HTTP
only; MCP consent is rejected before a session opens. Static bearer and separately registered
OAuth MCP app fixtures exercise the same workflow syntax without adding a provider-specific
handler.

## Ownership, `/ui/integrations`, and in-chat connect cards

Open `/ui/integrations` to search connectors by keyword or category, inspect pinned HTTPS
origins and scopes, connect personal accounts, or (for company administrators) manage company
HTTP/MCP connections, import OpenAPI 3.x / GraphQL specifications, and toggle per-operation
**Auto-allow** vs. **Require approval** defaults. Open `/ui/profile/vault` at any time to manage
or revoke your personal credentials and company grants.

The external account can differ from your Openbot login; provider subject and OAuth client
identify its authorization, rather than matching login email. Names and optional addresses are
private metadata. Forms accept credentials over authenticated HTTPS with `Cache-Control: no-store`
and `Referrer-Policy: no-referrer`, never reflect secrets back in HTML, and keep secret inputs
blank. A company administrator cannot browse another user's private accounts or recover their
token.

Each connector's capability bundles are separate apps (for example `github-read_only` and
`github-issue_pr_write`). A connect asks for exactly that app's scopes, the consent page shows
those scopes, and a token that carries fewer or more capability scopes than the app is refused:
at connect with "Required app permissions were not granted" or "The provider granted more
access than this app asks for", and again whenever it is used. Connecting the read-only and the
write app with one provider account creates two accounts, so neither replaces the other's token.
For a provider whose token response does not list scopes (HubSpot), the app's path rules bound
what it can call.

A connect or secret card is never rendered from a message's text: an agent's message is shown as
text even when it looks like a card. In-app cards render only from the trusted structured
`messages.interactive_prompt` payload written by `integration.request_connect` and
`integration.request_secret` workflow steps (filed on the recipient's direct thread and cleared
when a message is restricted). When external delivery is enabled (`delivery_policy != in_app_only`),
those steps also deliver the card to the recipient's verified exclusive Slack and/or Microsoft
Teams direct message bindings. Card links are paths on this application, joined in Slack and Teams
with its public origin (`APP_DOMAIN_NAME`), so no card can point anywhere else.

The `/ui/profile/vault/connect` and `/ui/profile/vault/request-secret` pages connect an account
or save a secret over authenticated HTTPS. They never collect secrets inside Slack, Teams, chat
transcripts or model context. When opened from a workflow card step, they enforce recipient-only
access (`recipient_user_id`), exact matching against every pinned wait parameter (`app`,
`destination`, `proposal_id`, `secret_key`, `correlation`), and single resume on
`integration.connected` or `integration.secret_saved` with a strictly non-secret event payload.
If a card wait expires before completion, the wait transitions cleanly to `expired`
(`workflow.wait_deadline`).

`integration.request_connect` requires a `proposal_id`: a company binding proposal that a
manager made for the connection. The card installs the recipient's account on that connection.
Parking the card extends the proposal to the card's deadline. A proposal that has expired or
was already used fails the step with `integration.proposal_unavailable`. A submit that fails
part-way can be retried: the person who confirmed the proposal can confirm it again with the
same account, and the card's event is recorded once.

Connecting an account grants no company access. In an HTTP/MCP connection's
credential-source page (or a verified binding proposal), choose the app, review the company and
exact destination, and confirm use with your own account. The grant is constrained by the
registered app and connection operations. Review the selection again after a connection or
account authorization changes. One account can support several consented connections and
companies without copying its credential.

Use [the Gmail read/prepare and reviewed-send examples](gmail-workflows.md).
The read operation and separately protected send operation should be narrowly
registered before consent. Business approval covers the frozen operation,
arguments and account authorization; routine access-token renewal preserves that
approval. Changing consent, account, operation or membership does not.

Generic manually registered HTTP model tools, nested model tools and sealed samples cannot
borrow workflow vault grants. Only deterministic, schema-validated, origin-pinned OpenAPI/GraphQL
operations recorded in `http_connection_operations` may bind to a vault-backed company HTTP
connection for published agents (enforced identically at publication, runtime authority check,
and `native_mcp_tool_source_live`). Samples use scripted responses without contacting external
providers. Operation registration remains authoritative.

## Configuration and OAuth setup

Configure secrets through your deployment's secret store, not checked-in files.

| Key read by the application | Behavior |
| --- | --- |
| `GOOGLE_OAUTH_CLIENT_ID`, `GOOGLE_OAUTH_CLIENT_SECRET` | Both nonempty or both absent; a partial pair fails configuration. Reused for Google login and Google integration authorization (`gmail`, `google_calendar`) unless overridden by `INTEGRATION_GOOGLE_*`. Absence leaves Google OAuth connection unavailable. |
| `INTEGRATION_GOOGLE_CLIENT_ID`, `INTEGRATION_GOOGLE_CLIENT_SECRET` | Optional pair for Google connectors (`gmail`, `google_calendar`). Both nonempty or both absent; a partial pair stops startup with an error. |
| `INTEGRATION_MICROSOFT_CLIENT_ID`, `INTEGRATION_MICROSOFT_CLIENT_SECRET` | Optional pair for `microsoft_outlook`. Both nonempty or both absent; a partial pair stops startup with an error. |
| `INTEGRATION_HUBSPOT_CLIENT_ID`, `INTEGRATION_HUBSPOT_CLIENT_SECRET` | Optional pair for `hubspot`. Both nonempty or both absent; a partial pair stops startup with an error. |
| `INTEGRATION_LINEAR_CLIENT_ID`, `INTEGRATION_LINEAR_CLIENT_SECRET` | Optional pair for `linear`. Both nonempty or both absent; a partial pair stops startup with an error. |
| `INTEGRATION_NOTION_CLIENT_ID`, `INTEGRATION_NOTION_CLIENT_SECRET` | Optional pair for `notion`. Both nonempty or both absent; a partial pair stops startup with an error. |
| `INTEGRATION_GITHUB_CLIENT_ID`, `INTEGRATION_GITHUB_CLIENT_SECRET` | Optional pair for `github`. Both nonempty or both absent; a partial pair stops startup with an error. |
| `MCP_DIRECTORY_URL` | Optional public HTTPS URL for a remote MCP server directory index listed and installable in `/ui/integrations` (installed servers remain disabled with zero tool grants until reviewed and approved). Omitted by default, so air-gapped deployments make no outbound catalog fetches. A fetch gives up after 5 seconds, a failure is remembered for 60 seconds, and an invalid entry is skipped. |
| `INTEGRATION_GATEWAY_COMPOSIO_ENABLED`, `INTEGRATION_GATEWAY_COMPOSIO_API_KEY`, `INTEGRATION_GATEWAY_PIPEDREAM_ENABLED`, `INTEGRATION_GATEWAY_PIPEDREAM_API_KEY` | Not available. These bridges do not match the vendors' current APIs (Composio's v1 actions endpoint is retired; Pipedream's needs a project id and a run endpoint), so `ENABLED=true` or any API key stops startup. `ENABLED=false` alone is accepted. |
| `INTEGRATION_GATEWAY_ACTION_URL`, `INTEGRATION_GATEWAY_ACTION_API_KEY` | Optional self-hosted/custom external action gateway bridge. `URL` must be a public HTTPS origin (validated at startup); omitting `URL` leaves the bridge disabled, and setting `API_KEY` without `URL` fails startup. |
| `APP_DOMAIN_NAME` | Integration callback base. An explicit URL is used as supplied; otherwise local hosts use HTTP and other hosts HTTPS. Startup rejects an unsafe integration callback URL. |
| `CREDENTIAL_ENCRYPTION_KEYS` | Comma-separated positive `version:base64-key` entries; each key must decode to 32 bytes. Empty entries, duplicate versions and invalid keys fail loading. |
| `CREDENTIAL_ENCRYPTION_ACTIVE_VERSION` | Positive version present in that key ring; new encryption uses it. |
| `AUTH_ATTEMPT_SECRET` | Independent authentication-attempt signing secret, at least 32 bytes and different from `JWT_SECRET`. Keep it stable when rotating session signing keys. |
| `RUST_LOG` | Application tracing filter. Native MCP SDK targets are additionally suppressed to prevent raw protocol debug records from exposing peer content. |

For a deployment with `APP_DOMAIN_NAME=https://openbot.example`, register the exact redirect
`https://openbot.example/auth/integrations/<provider>/callback` on each configured OAuth client
(for example `/auth/integrations/google/callback`, `/auth/integrations/microsoft/callback`,
`/auth/integrations/hubspot/callback`, `/auth/integrations/github/callback`,
`/auth/integrations/linear/callback`, `/auth/integrations/notion/callback`). This is distinct
from the login redirect `/auth/google/callback`; register both if using both Google flows.
Development HTTP callbacks are limited to the accepted local hosts. Startup validates pair
completeness and local callback syntax; it does not verify live vendor app registration,
consent-screen publication, or scope approval.

Enable the Gmail API and configure the consent screen with the requested scopes
and approved test users. The Gmail app maps `gmail.read` to `gmail.readonly` and
`gmail.send` to `gmail.send`, alongside identity scopes. Missing consent is shown
as missing permissions; reconnect explicitly to request it. Cache renewal cannot
silently broaden scopes. Workspace administrators may block the OAuth client or
requested access; arrange approval through the organization's app-access controls.

Google external apps in Testing mode normally receive refresh tokens that expire
after seven days for these Gmail permissions. Expiry, revocation and provider
policy can require reconnect; this is not a permanent grant.
[Google token lifecycle](https://developers.google.com/identity/protocols/oauth2#expiration).

Gmail readonly is restricted and send is sensitive. Public launch must satisfy
Google's applicable OAuth verification and, for server handling of restricted
data, security-assessment requirements. These are provider prerequisites, not
checks performed by Openbot startup.
[Gmail scope requirements](https://developers.google.com/workspace/gmail/api/auth/scopes).

Startup validates local configuration and registered policy. It does not prove
Google client ownership, consent-screen publication, Workspace admin approval,
scope verification or live provider availability. Scripted CI acceptance proves
none of those external approvals. A live smoke check requires separate
authorization, test mailboxes and explicitly approved recipients; record only
sanitized provider acceptance IDs. No live-account check is needed for CI.

## Recovery and observations

Owner pages expose bounded states such as ready, disconnected and reconnect
required. Callback failures distinguish denial, expiry, missing permissions,
missing refresh access, identity mismatch, configuration and admin blocking;
provider error bodies are not displayed. Retry a temporary failure after its
cooldown. For reconnect-required accounts, reconnect the intended mailbox and
explicitly confirm new connection use when the old authorization was invalidated.
An already consumed callback must start a new connect attempt.

Disconnect removes local usable credentials and invalidates use grants. It does
not call Google's revocation endpoint or remove access from other applications.
Revoke access in the Google account's connected-app controls when that is the
intended outcome, then reconnect explicitly if needed. A local deletion removes
the private account and dependent use grants; it does not retract a message that
was already sent. Company/member teardown first denies host authority and records
durable cleanup intent so interrupted cleanup can resume.

Tracing target `open_bots::integrations` emits only fixed `event`/`outcome` labels:
`cache_hit`, `refresh_attempt`, `refresh_outcome`, `lock_timeout`, `grant_revoked`,
`reconnect_required`, and `resolution_failed`. Refresh `response_received` means
only that a response was validated far enough to continue; `committed` is emitted
after the local write is confirmed. Neither acknowledges business dispatch.
Outcomes include cancellation, cooldown, pending rotation and ambiguous commit.
There are no account/provider dimensions, token bytes, ciphertext, full requests,
mailbox contents or arbitrary provider errors in these lifecycle observations.
Do not turn HTTP/MCP wire logging on to diagnose a credential failure.

Refresh coordination uses the private account lock across gateway pools. Strict
rotating providers additionally commit pending state before exchange: an uncertain
response never licenses reuse of a potentially consumed refresh token. Reconnect
may be required after interrupted rotation. A lost business response is an
uncertain effect; inspect the native action receipt and reconciliation state
before considering another send. Request IDs do not supply provider idempotency.

## Data custody, model processing and retention

Credential envelopes are encrypted with immutable account/owner/provider/schema
context. Keep key escrow separate from database backups and restrict operator
access to both. The application must decrypt at dispatch time; database
encryption does not prevent a privileged process/key custodian from doing so.

Mailbox data returned by a workflow is ordinary workflow output, not a vault
secret. In the read/prepare example only the selected first message snippet and
IDs are bound to the configured agent; tokens never enter its prompt. Broader
workflow bindings can disclose more mailbox content to that model provider.
Review those bindings and the provider's data-use terms before authorizing a
mailbox. Use Workspace data only for disclosed, consented user-facing features;
do not use it to train general-purpose models, sell it or use it for advertising.
Meet applicable access, security, deletion and Limited Use requirements.
[Workspace user-data policy](https://developers.google.com/workspace/workspace-api-user-data-developer-policy).

Run outputs, action results, conversation/history records and database backups
may retain the selected content after execution. Disconnecting or deleting a
vault account does not purge those host records. This feature adds no automatic
mailbox-output TTL or provider-side deletion. Operators must document their
retention window, model-provider handling, access restrictions, backup expiry
and deletion procedure, and apply authorized deletion to host records as well as
private accounts. Do not promise that revoking a token deletes prior model input.

For key rotation, distribute old and new key versions to every writer, activate
the new version, run `open_bots credentials rotate`, then require
`open_bots credentials status --require-version NEW_VERSION` to succeed. Resolve
unavailable/malformed rows and CAS conflicts before retirement. Retain old keys
for the backup/recovery window, then verify before and after removing them. See
[the existing rotation helper](../scripts/credential-key-rotation.sh); it deploys
Fly Machines and must only be invoked with deployment authorization. Status and
rotation include private integration accounts through their module inventory.

## Adding a provider or app

Implement a typed credential adapter with schema/payload validation, injection
policy, capability checks and the required cache-update validator. Define an
authorization identity key appropriate to its client/workspace/installation;
do not require email when the provider does not. Register provider, auth config,
app capabilities, destinations, injection and renewal/session/revocation policy
together. Select reusable or strict rotating renewal from the provider's actual
contract. New consent facts require explicit authorization, not cache updates.

Add malformed-method/schema/destination, scope drift, foreign-owner, redaction,
real competing-resolver, cancellation and ambiguous-response tests. Exercise
HTTP/MCP through the same gateway and syntax. Expose only registered sanitized
metadata in owner UI; never add a token-return API or provider branches to shared
workflow handlers. The extension fixtures demonstrate custom scopes, a workspace
identity with no email, different client namespaces and a fixed non-Authorization
API-key header. They remain test-only.

## Service extraction gate

The bounded version-1 in-memory wire proof is not a deployed remote service.
Its 128 KiB frame limit can reject a larger locally valid catalog/page; callers
receive an explicit limit failure. It serializes no verified owner, host lease,
Tokio cancellation token or credential-resolution result. Trusted local adapters
retain authority and cancellation context; decoding identifiers never grants it.

Before enabling a production `RemoteIntegrationGateway`:

1. Move private account/grant/attempt persistence, cipher/rotation, registry,
   renewal and authenticated HTTP/MCP sessions/transports together. Keep login,
   company/workflow/action/approval state in Openbot. Replace only host gateway
   composition after conformance passes.
2. Authenticate service clients and bind owner namespaces. Specify bounded
   protocol versions, TLS, limits, key custody, operator access and request/result
   retention. Never bridge the split by exporting tokens.
3. Implement a required remote `DispatchAuthority` adapter against live host
   state, bound to exact action/request/grant versions. Define dispatch
   linearization and revocation acknowledgement under partitions and racing
   membership changes. Cached membership or long-lived tickets do not replace
   live checks; outages deny pre-dispatch work. An entered effect may complete.
4. Make grant updates and user/company/member teardown explicit idempotent
   commands. Add recoverable outbox/inbox coordination across databases and test
   denial while cleanup is pending. Shared foreign keys and distributed
   transactions are not the protocol.
5. Preserve action reservation, cancellation/lease loss and receipt
   reconciliation across the network. Persist/reconcile dispatch identities and
   observed outcomes; bound cancellation acknowledgement and session cleanup.
   A lost response must not cause an unsafe second send or an exactly-once claim.
6. Pass actual multi-process, partition and competing-dispatch tests before
   enabling remote composition. Provision a non-root service image and CI gates
   for both processes. Reset affected schemas/payloads when needed; do not add
   backfills, compatibility decoders, dual writes or token-export bridges.

## Implemented verification commands

Run with explicit disposable `DATABASE_URL` and `TEST_DATABASE_URL`,
`SQLX_OFFLINE=true`, and `ALLOW_MISSING_DATABASE_URL` unset. Never aim tests at a
development/production database. The plan's [database setup and command inventory](../plan/.archive/vault-google/07-integration-verification-and-operations.md)
and [CI](../.github/workflows/ci.yml) cover provisioning and broader checks.

```sh
python3 scripts/tests/integration-boundary.py
python3 scripts/integration-boundary.py
cargo test --locked --offline --lib integration_portability_ -- --list
cargo test --locked --offline --lib integration_service_contract_ -- --list
cargo test --locked --offline --lib vault_google_e2e_ -- --list
cargo test --locked --offline --lib catalog_e2e_ -- --list
scripts/test-network-isolation.sh cargo test --locked --offline --lib integration_portability_
scripts/test-network-isolation.sh cargo test --locked --offline --lib integration_service_contract_
scripts/test-network-isolation.sh cargo test --locked --offline --lib vault_google_e2e_
scripts/test-network-isolation.sh cargo test --locked --offline --lib catalog_e2e_
```

The source gate walks production modules, checks custody table access and public
DTO dependencies, and rejects serializable private results/runtime proofs or
their inclusion in gateway replies. Mutation tests exercise its rejection paths;
runtime sentinel tests separately cover actual provider replies, receipts and
logs. CI lists the new families before executing its database-backed suite.
The Vault browser fixture command and actual browser script are registered in CI.
Consult phase evidence for commands actually run and gaps; documentation does
not assert that a full suite or live provider acceptance has passed.
