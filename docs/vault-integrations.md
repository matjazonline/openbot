# Private integration accounts, SaaS catalog, and OAuth connectors

Openbot ships `LocalIntegrationGateway`: account custody, consent, renewal, catalog search,
and authenticated HTTP/MCP transports run in the application process. Production methods cover:

- **Static credentials:** `static-bearer`, `static-api-key`, and first-party static manifests
  (`stripe`).
- **Declarative first-party OAuth 2.0 + PKCE HTTP connectors:** `microsoft_outlook`, `hubspot`, `github`, `linear`, and `notion`, compiled as validated
  manifests in `src/application/integrations/manifests/definitions/` with pinned HTTPS origins,
  closed method/path rules, and per-account single-flight token renewal.
- **Google Workspace MCP:** Separately scoped Gmail, Calendar, and Sheets apps use the pinned
  self-mode endpoints with separate vault and operation consent.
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

The workspace OAuth, scripted reusable OAuth and custom API-key apps in tests are extension fixtures. The registered API-key app permits HTTP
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

Use the [Gmail draft and Calendar workflow examples](gmail-workflows.md).
Google MCP approval covers the frozen selection, account, tool and arguments.
Routine access-token renewal preserves approval while changes to consent,
account, operation or membership can invalidate it.

Generic manually registered HTTP model tools, nested model tools and sealed samples cannot
borrow workflow vault grants. Only deterministic, schema-validated, origin-pinned OpenAPI/GraphQL
operations recorded in `http_connection_operations` may bind to a vault-backed company HTTP
connection for published agents (enforced identically at publication, runtime authority check,
and `native_mcp_tool_source_live`). Samples use scripted responses without contacting external
providers. Operation registration remains authoritative.

## Meeting calendar reads

Google Calendar and Outlook register `meeting.calendar.list` and `meeting.calendar.get` as
read-only operations. The meeting scheduler binds an owner-confirmed grant to the selected
provider, account, calendar, and rule revision. The native reader builds the bounded scan window,
validates continuation scope and rechecks the grant for each request. Scheduling and bot creation
require dispatch policy approval. Workflow calls cannot spend a meeting calendar grant.

## Configuration and OAuth setup

Configure secrets through your deployment's secret store, not checked-in files.

| Key read by the application | Behavior |
| --- | --- |
| `GOOGLE_OAUTH_CLIENT_ID`, `GOOGLE_OAUTH_CLIENT_SECRET` | Optional Google sign-in pair. Both nonempty or both absent. A partial pair fails configuration. |
| `INTEGRATION_GOOGLE_MCP_CLIENT_ID`, `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET` | Optional dedicated Google agent pair for the Gmail, Calendar, and Sheets MCP apps. Both nonempty or both absent. A partial pair or reused sign-in client ID fails configuration. |
| `INTEGRATION_GOOGLE_CALENDAR_CLIENT_ID`, `INTEGRATION_GOOGLE_CALENDAR_CLIENT_SECRET` | Optional Google Calendar REST client pair for the meeting calendar reader. Enable the Google Calendar API. The reader requests event access and read-only calendar metadata to verify the primary calendar ID. |
| `INTEGRATION_GOOGLE_PICKER_APP_ID`, `INTEGRATION_GOOGLE_PICKER_API_KEY` | Optional Google Cloud project number and origin-restricted browser API key for owner-side Google Picker spreadsheet selection. Both nonempty or both absent; a partial pair, missing Google MCP pair, or project-number mismatch with `INTEGRATION_GOOGLE_MCP_CLIENT_ID` fails startup. |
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
(for example `/auth/integrations/google/callback`, `/auth/integrations/google-calendar/callback`, `/auth/integrations/microsoft/callback`,
`/auth/integrations/hubspot/callback`, `/auth/integrations/github/callback`,
`/auth/integrations/linear/callback`, `/auth/integrations/notion/callback`). This is distinct
from the login redirect `/auth/google/callback`; register both if using both Google flows.
Development HTTP callbacks are limited to the accepted local hosts. Startup validates pair
completeness and local callback syntax; it does not verify live vendor app registration,
consent-screen publication, or scope approval.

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

## Google MCP configuration

Use a dedicated Google Auth Platform **Web application** client with **Use this
client for an AI-powered agent** enabled. Register the exact integration
redirect derived from `APP_DOMAIN_NAME`, such as
`https://openbot.example/auth/integrations/google/callback`. Google sign-in has
its own client and `/auth/google/callback`. Enable each relevant Workspace API
and its MCP API. Personal Gmail accounts need an External audience. For an
External app in Testing, add approved test users and plan for expiring refresh
grants. Arrange Workspace administrator consent and Google's applicable
verification and data-handling approvals for the intended audience. These are
operator prerequisites. Startup validates the local pair and callback syntax.

The five Google MCP apps below (four Gmail and Calendar bundles plus
`sheets_mcp`) ask for `openid` and `email` plus their product scopes. Product
scope names have the prefix `https://www.googleapis.com/auth/`.
The verified provider subject and email may differ from the OpenBot login.
OpenBot requires the exact scope set in the connect response. It accepts
`https://www.googleapis.com/auth/userinfo.email` as `email` and compares scope
case exactly. A renewal response can omit scopes and retain the recorded set.
An explicit renewal scope set must still match. Each app authorizes a separate
private vault entry. The agent pair makes all five apps connectable in Vault.
For `sheets_mcp`, the account owner connects a personal Google account and
verifies selected spreadsheet IDs via Google Picker
(`/ui/profile/vault/{entry_id}/sheets-picker`), and unit managers can install
a disabled Google Sheets connection in Integrations, review the four supported
tools and per-file `(spreadsheet_id, tool)` grants (writes defaulting to
**Require approval**), and request revisioned owner consent carrying an
immutable policy digest. Business calls require an explicit `google-sheets-v1`
workflow selection and live department reach.

| App | Product scope suffixes | Reviewed tool names |
| --- | --- | --- |
| `gmail_mcp-read_only` | `gmail.messages.readonly` | `search_threads`, `get_thread`, `get_message` |
| `gmail_mcp-reply_draft` | `gmail.messages.readonly`, `gmail.drafts.create` | `search_threads`, `get_thread`, `get_message`, `create_draft` |
| `calendar_mcp-read_only` | `calendar.events.readonly`, `calendar.events.freebusy` | `list_events`, `get_event`, `suggest_time` |
| `calendar_mcp-create_event` | `calendar.events` | `list_events`, `get_event`, `suggest_time`, `create_event` |
| `sheets_mcp` | `drive.file` | `get_spreadsheet`, `get_values`, `append_values`, `update_values` |

Gmail uses `https://gmailmcp.googleapis.com/mcp/v1self`, Calendar uses
`https://calendarmcp.googleapis.com/mcp/v1self`, and Sheets uses
`https://sheetsmcp.googleapis.com/mcp/v1self`. Calendar checks the connected
verified primary email against current Google userinfo before availability and
at the guarded create boundary, including cached and renewed credentials.
A missing or changed identity stops use. Google can change account or
availability state after the final check, so the checks cannot guarantee an
atomic booking with Google. Calendar creation always requires separate approval.

Disconnecting erases usable local credentials and disables associated company
grants. Removing a company grant stops that company's use. Withdrawing the
upstream Google grant can affect all authorizations for the same project.

### Local screening for Google MCP

Google requires [screening of MCP requests and responses](https://developers.google.com/workspace/guides/configure-mcp-security). OpenBot screens Google MCP content locally for common instruction overrides, requests to disclose private data, and executable links or markup. This filter can block legitimate content and miss paraphrases, obfuscation, and other languages. It sends nothing to an additional screening service. Review all proposed effects and treat provider and model content as untrusted.

The filter inspects JSON keys and strings, including adjacent text parts. It folds case and common
separators and refuses direction controls, media and inputs that exceed inspection limits. Forwarded
security notices or discussions about disclosure can match these rules. Translations, paraphrases,
encoded content and more elaborate changes to the text can evade them. Google receives authorized
MCP arguments. The local filter adds no recipient. Provider errors and screening denials surface
without the remote text. A failure after possible provider write entry requires reconciliation.

### Google MCP setup and consent

The Gmail and Calendar apps each offer read-only and separately scoped write access.
A unit manager installs a disabled company connection from Integrations. The
account owner connects a private Google account and separately authorizes tool
discovery. Only the owner can list tools for that request. The connection stays
disabled during discovery and manager review. After review, the same owner
authorizes the selected tools for that company connection. Resetting setup clears
the review and disables the connection. Discovery and workflow execution have
separate vault grants. Revoking tool discovery leaves separately approved workflow
access in place. Revoking workflow access stops use of the reviewed tools. When
workflow consent is revoked or becomes stale after reconnect or a screening change,
the credential source page asks the manager to reset setup. Changing the connection's
access level or owning unit returns setup to disabled. An interrupted or expired discovery
requires a new owner confirmation. The manager can reset setup from the credential
source page before requesting consent again.

Generic HTTP connection setup, specification imports, Blueprints and destination-pinned
static credential forms reject the reserved `gmailmcp.googleapis.com`,
`calendarmcp.googleapis.com`, and `sheetsmcp.googleapis.com` hosts regardless of port,
host casing or a terminal DNS dot.

Google MCP workflow cards show the scopes from the configured app and the reviewed
tools requiring final consent. Only the addressed account owner can confirm a live
card with the private account used for discovery. Final consent and workflow
continuation commit together.

Google MCP setup asks the account owner to accept local screening before OAuth
and before each company consent. OpenBot screens tool metadata, arguments and
responses for common instruction overrides, private-data disclosure requests
and executable links or markup. Google receives OAuth and tool requests.
Workflow recipients and configured model providers may receive reviewed results
when a workflow passes them on. Screening sends nothing to an additional
service. It can block legitimate content and miss paraphrases, obfuscation and
other languages.

Runners also accept the current disclosure at manual start. A stale acceptance
requires a new confirmation. Keep each product unavailable until separate live
acceptance, approved screening and model data handling are established.

### Google Sheets: four separate decisions and recovery

Google Sheets access separates four independent decisions so personal files are never broadly exposed to a company:

1. **Personal account connection (Vault):** the account owner connects a personal Google account to `sheets_mcp` (`openid`, `email`, `drive.file`, with `include_granted_scopes=false`). This is independent of Gmail and Calendar connections.
2. **Owner file selection (Vault Picker):** the owner selects and verifies individual spreadsheet IDs via Google Picker (`/ui/profile/vault/{entry_id}/sheets-picker`). OpenBot verifies metadata with `get_spreadsheet` (`includeGridData: false`) and stores only `(spreadsheet_id, title)` in vault custody.
3. **Department grant (Integrations):** a unit manager installs a department-scoped `sheets_mcp` connection, selects which verified spreadsheets and supported tools (`get_spreadsheet`, `get_values`, `append_values`, `update_values`, up to 32 files / 128 `(spreadsheet_id, tool)` pairs; writes default to **Require approval**) that department may use, and the account owner confirms the exact policy digest. Editing grants later requires fresh owner confirmation and atomically invalidates the prior policy revision.
4. **Workflow binding (Workflows):** an authorized author binds a published `google-sheets-v1` workflow slot to a reachable active connection. Workflow drafts and company templates carry no grants; inaccessible files are reported without revealing another owner's private metadata.

**Common Google Sheets recovery steps:**

- **Deleted file or removed Drive access:** Google returns a tool error (`mcp.tool_error`) or authorization failure; verify the file in Google Drive, remove or replace the spreadsheet ID in the workflow, publish a new version, and re-grant the replacement file if needed.
- **Renamed tab or invalid range:** `get_values`, `append_values`, and `update_values` fail with terminal `mcp.tool_error` and zero retries. Update the literal A1 range in the workflow draft and publish a new version.
- **Revoked or disconnected account:** pre-dispatch checks fail closed with `mcp.authentication_rejected` and zero provider calls. Reconnect the personal Google account in Vault, re-verify selected files if authorization revision changed, and reset/reconfirm the company connection.
- **Google interactive confirmation required (`-32021` / `mcp.interaction_required`):** Google reported `MissingRequiredClientCapability`. OpenBot stops without retrying, auto-accepting, or switching endpoints. OpenBot approval and Google's own sharing/confirmation policy are independent: private owner-only edits typically run unattended, while files shared with other Google accounts can trigger interactive prompts. Inspect the file's Google sharing list and access in Google Drive/Sheets before trying again.
- **Uncertain append (`waiting (reconciliation)` / `mcp.unresolved`):** if a response is lost after a write could have reached Google, OpenBot enters reconciliation and never automatically reappends. Inspect the target Google Sheet (using the stable business reference such as `lead_id`) before recording a reconciliation note or starting a fresh run so rows are not duplicated.
