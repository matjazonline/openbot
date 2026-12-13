# Attribution service

Independent Rust/Axum/PostgreSQL application. Run all commands in this directory.
It has its own Cargo workspace, lockfile, SQLx metadata, migrations and embedded
assets. No Openbot crate, private source, session secrets or database are used.
The service API is store-neutral; native store adapters are deferred. Contracts
for the Openbot login bridge and merchant API are in [contract/](contract/README.md).

The service exposes its own login, company selector and settings shell,
`GET /v1/session`, `GET /v1/companies`, authenticated lifecycle ingress,
`GET /healthz`, `GET /readyz`, and embedded assets. Health returns 204 without database access; readiness
returns 204 when the database identity marker is accessible, otherwise 503.
Merchant setup and scoped API keys are available at `/v1/stores`, `/v1/domains`,
`/v1/installations` and `/v1/credentials`, and in the company settings page.
Campaigns, ads and links are available at `/v1/campaigns`, `/v1/ads`, `/v1/links`
and in the same settings page. `GET /r/{code}` records and redirects clicks.
Website observations, the consent-gated browser SDK and merchant checkout freeze are
available; see [website integration](WEBSITE.md). Merchant `POST /v1/conversions`
durably ingests payments, refunds and cancellations. Scoped user APIs expose paid
orders, applied refunds and safe event diagnostics at `/v1/orders` and
`/v1/merchant-events`; administrators can retry unresolved events. See the
[commerce contract](contract/README.md) for exact money, attribution, retry and
reconciliation semantics. Customer records (people and businesses, their
identifiers and tags, and do-not-contact entries) are at `/v1/profiles`, `/v1/tags`,
`/v1/suppressions` and `/v1/contactability`; declared activity types and the activity
log are at `/v1/activity-types` and `/v1/activities`; campaign funnels and enrollments
are at `/v1/campaigns/{id}/stages` and `/v1/enrollments`; segments, activity analytics
and campaign flows are at `/v1/segments`, `/v1/activity-analytics` and
`/v1/campaigns/{id}/flow`; a profile is erased with `DELETE /v1/profiles/{id}` and
exported with `GET /v1/profiles/{id}/export`. The [customer-records guide](CUSTOMER-RECORDS.md)
explains the model end to end. Reports and CSV exports are available at `/v1/analytics`
and `/v1/analytics/export`, with the independent dashboard at `/reports`. Signed-in users
browse profiles, segments and campaign flows from **Customer records** (`/crm/profiles`). See
[reporting](REPORTING.md) for filters, financial clocks and limits.

## Configure and run

Rust 1.95.0 and PostgreSQL 18 are used in CI. Set environment variables explicitly;
the application does **not** load `.env` files. [config.env.example](config.env.example)
documents the actual keys. Provide credentials via your secret manager.

| Key | Behavior |
| --- | --- |
| `ATTRIBUTION_DATABASE_URL` | Required PostgreSQL connection URL; dedicated nonprivileged database owner |
| `ATTRIBUTION_PUBLIC_ORIGIN` | Required HTTPS origin, no credentials/path/query/fragment; HTTP allowed only on loopback |
| `ATTRIBUTION_BIND_ADDR` | Socket address, default `127.0.0.1:8091`; image default `0.0.0.0:8091` |
| `ATTRIBUTION_DB_MAX_CONNECTIONS` | Pool size 1–32, default 5 |
| `ATTRIBUTION_EVENT_MAX_AGE_DAYS` | Required integer 1–3650; original event and paid time delivery horizon |
| `ATTRIBUTION_REFUND_WINDOW_DAYS` | Required integer 1–3650; maximum refund occurrence age relative to payment |
| `ATTRIBUTION_CLICK_RETENTION_DAYS` | Required 1–10000; at least 30 + event delivery days + 1; also checkout receipt lifetime |
| `ATTRIBUTION_OBSERVATION_RETENTION_DAYS` | Required 2–10000; measured from receipt |
| `ATTRIBUTION_FINANCIAL_RETENTION_DAYS` | Required 1–10000; at least refund window + event delivery days + 1 |
| `ATTRIBUTION_EVENT_RETENTION_DAYS` | Required 1–10000; at least event delivery days + 1; unresolved/pending work remains protected |
| `ATTRIBUTION_AUDIT_RETENTION_DAYS` | Required 1–10000; measured from creation |
| `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` | Required 1–10000, no default (owner decision); an activity older than this is refused when written, and activities and stage history older than this are removed by maintenance |
| `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` | Required 1–10000, no default (owner decision); startup refuses a value below `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`. A profile with no sign of life for this many days is erased by maintenance |
| `ATTRIBUTION_OPENBOT_ORIGIN` | Required for serve; registered Openbot HTTPS origin (loopback HTTP for tests). A campaign's `automation_link` must have exactly this origin, and the campaign page shows a stored link only while it still does |
| `ATTRIBUTION_CLIENT_SECRET` | Required for serve; unpadded base64url of 32 random bytes, registered with Openbot |
| `ATTRIBUTION_LIFECYCLE_SECRET` | Required for serve; distinct 32-byte secret for lifecycle delivery only |
| `ATTRIBUTION_SESSION_KEYS` | Required for serve; JSON `{"active":1,"keys":[{"version":1,"key":"base64url"}]}`; 1–4 unique positive versions, each a 32-byte key |
| `ATTRIBUTION_PREVIOUS_LIFECYCLE_SECRET` / `ATTRIBUTION_PREVIOUS_LIFECYCLE_SECRET_EXPIRES_AT` | Optional pair; previous delivery secret accepted until a specified RFC3339 expiry within 24 hours at startup |
| `RUST_LOG` | Tracing filter, default `attribution_service=info` |

Provision distinct roles and databases for Openbot and attribution. Revoke PUBLIC
access to **both** databases and do not grant either role membership in the other.
For example, as the database administrator (set each role's password separately):

```sql
CREATE ROLE attribution LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
CREATE DATABASE attribution OWNER attribution;
REVOKE ALL ON DATABASE attribution FROM PUBLIC;
-- Apply the same PUBLIC revocation to the independently provisioned Openbot DB.
-- Do not grant cross-application CONNECT, schema/table access or role membership.
```

Startup checks the current role is the database's nonprivileged owner. It refuses
to initialize a database with foreign public tables, validates its own identity
marker when present, and runs its own migrations before listening. It does not
audit the other application's database grants; operators must provision both
boundaries. Use PostgreSQL TLS settings in the connection URL for remote databases.
The HTTP listener expects an HTTPS reverse proxy in production.

```sh
cargo fetch --locked
cargo run --locked --offline -- migrate
cargo run --locked --offline -- serve
```

No backward compatibility: incompatible schemas require an operator-managed
database reset. Startup never drops or resets existing data automatically.

Fixed safety budgets: 64 accepted connections, 32 concurrent non-health requests,
256 KiB request body, 10 s handler deadline, 15 s connection idle deadline and
120 s connection lifetime. Saturation returns retryable 429 for request admission;
connection admission waits for an available slot. SQL statements time out after
5 s and locks after 2 s; pool acquisition is bounded to 2 s. Shutdown stops
acceptance, drains for 5 s, closes remaining IO (1 s), cancels and joins
reconciliation (5 s maximum), then closes the pool (2 s).
Runtime and test thread stacks use the stock 2 MiB budget. These are implementation
bounds, not approved production traffic/retention targets.

Errors and request traces omit URLs, query strings, bodies, peer addresses and
credentials. Responses include a UUID request ID, no-store, CSP, nosniff,
no-referrer and framing restrictions; HTTPS origins add HSTS.

## Verify independently

Install SQLx CLI 0.8.6, PostgreSQL 18 client tools (`psql`, `pg_dump`, `pg_restore`),
Node 24, Python 3.11+, and the contract environment described
in [contract/README.md](contract/README.md). Supply
`ATTRIBUTION_TEST_ADMIN_URL` naming the `postgres` maintenance database on a
disposable test server. This admin must create/drop roles and databases. Never use
a production server. Tests allocate UUID-named `as_test_*`/`as_verify_*` resources
and clean only resources they created. Missing database access fails the checks.

```sh
cargo fetch --locked
npm ci --prefix browser
browser/node_modules/.bin/playwright install chromium
scripts/verify.sh foundation     # focused foundation checks
scripts/verify.sh                # entire service gate
scripts/verify.sh prepare        # regenerate .sqlx after intentional SQL changes
python3 scripts/extracted-build.py
```

`ATTRIBUTION_CONTRACT_PYTHON` can name the prepared contract Python interpreter;
`PYTHON` selects the Python interpreter for `verify.sh`. `CARGO_TARGET_DIR` can
name an isolated build cache. The verification gate migrates a fresh owned DB,
checks SQLx metadata against it, checks formatting, compiles offline, runs Clippy,
checks the resolved dependency boundary, and inventories nonzero tests. The full gate
executes database tests and four browser journeys with external network access denied,
validates asset syntax and OpenAPI contracts, and exercises real backup restoration and
representative load bounds. Linux requires sudo plus iptables/ip6tables for the network
guard, plus standard Linux group-management and setpriv tools. The guard scopes rules to
a temporary command group so the CI supervisor keeps its network access; a real socket
regression checks this on Linux. macOS uses sandbox-exec. Extraction copies only this directory and runs the same
gate without parent Cargo configuration. Browser and Python tools remain explicitly
installed dependencies: `ATTRIBUTION_PLAYWRIGHT_MODULE` may point to the installed
Playwright module; extraction supplies the source service's installed module by default.

The boundary checker enforces a single local package with targets under `src/`;
local wrapper crates/custom targets outside that audited layout are rejected. It
rejects outside path dependencies even through wrappers,
Openbot imports/configuration, outside source/assets and literal SQL references
outside service migrations and an explicit PostgreSQL catalog list. This is a
source regression guard; database permissions enforce access at runtime.

```sh
docker build --tag attribution-service-ci .
python3 scripts/container-smoke.py
```

The image runs as UID 10001 on port 8091 with its assets embedded in the binary.
The smoke check uses only its own containers/network; it exercises read-only,
unprivileged startup, migrations, assets, database loss and graceful shutdown.
`ATTRIBUTION_TEST_IMAGE` optionally names the image under test.


## Openbot login and company authority

Configure Openbot with `OPENBOT_ATTRIBUTION_ORIGIN` (this service's exact origin),
`OPENBOT_ATTRIBUTION_CLIENT_SECRET`, and `OPENBOT_ATTRIBUTION_LIFECYCLE_SECRET`.
The callback and delivery paths are fixed by the published contract. Optional
`OPENBOT_ATTRIBUTION_PREVIOUS_CLIENT_SECRET` and
`OPENBOT_ATTRIBUTION_PREVIOUS_CLIENT_SECRET_EXPIRES_AT` support a maximum 24-hour
rotation overlap. These settings are optional as a group in Openbot; incomplete
registration fails startup. Both applications reject reuse of client and lifecycle
secrets across credential classes, including rotation keys. Openbot retains its
existing account/session authority.

Recoverable grants and PKCE verifiers use versioned XChaCha20-Poly1305 envelopes
bound to purpose and record ID. Keep prior decryption keys while their sessions
remain live (maximum eight hours). Browser cookies are host-only, Secure/HttpOnly,
SameSite=Lax; no shared parent-domain cookie or browser-visible provider grant exists.
Sign-out revokes locally before a bounded best-effort upstream revoke, then clears
the cookie and redirects to `/`. A same-target retry validates CSRF against the
retained session record and completes the same redirect. Expired/revoked HTML
sessions return to a sign-in page; APIs retain 401 and authority outages retain 503.

Every user operation checks live Openbot identity and relevant membership. Owner/admin
permissions are read/manage; member permission is read. Authority transport is bounded
to two seconds and 128 KiB per response, does not follow redirects, and returns
retryable 503 on outage. The schema-derived maximum-company-page regression fails
at 80% of that response budget, before another wire-format increase exhausts it.
Tenant ingestion additionally needs active local lifecycle state and a status
observation no older than five monotonic minutes from request start. Restarted
instances and evicted observations must refresh before serving that tenant. Database
wall-clock rollback cannot extend this interval. A notification cannot refresh it.

Openbot commits lifecycle transitions and an immutable outbox entry together,
including direct company deletion and owner-account deletion. Delivery has four
concurrent slots, two-second HTTP deadlines, 30-second fenced leases, twelve maximum
attempts and at most 60-second retry backoff. Exhausted rows remain in durable failed
state. Service reconciliation uses four slots and fenced 30-second leases; successful
reads schedule another read in two minutes, failures back off to 60 seconds. Suspension
blocks tenant operations; deletion is terminal and leaves a minimal tombstone plus
purge request. Commerce purge and operational views are added with those owners.

Both supervised workers probe durable operational state on startup and every 30
seconds, with a two-second probe deadline. Their structured operator-log events are:

| `component` | Alert fields |
| --- | --- |
| `attribution_lifecycle_health` (Openbot) | `undelivered=true` for pending/in-flight changes; `failed=true` for exhausted deliveries |
| `attribution_company_status_health` (attribution) | `expired=true` for active tenants without current durable status; `reconciliation_failed=true` for unresolved refresh failures |

An affected probe emits WARN; a healthy probe emits INFO with those fields false,
so successful repair clears the signal. `available=false` emits WARN if storage or
the probe deadline prevents observation. Configure the operator log monitor to
alert on these fields (and missing probe events for process liveness), and use the
all-false event for recovery. These are persisted-state probes, not process-local
counters; restart does not clear an outstanding failure. They expose no global
monitoring route to company users and include no credentials or company names.
These signals do not configure a hosted paging destination; operator-log access
and alert routing belong to the deployment.

Startup validates local configuration and storage, but does not probe Openbot or
promise an available upstream login. `/readyz` currently reports storage readiness.
Production region, retention and load targets remain deployment decisions.

The real-browser integration fixture is separate from standalone unit checks. Install
`npm ci --prefix browser` and `npx --prefix browser playwright install chromium`, build
the service binary, then run the owning Openbot test with `--ignored --nocapture`:
`attribution_sso_browser_real_openbot_password_and_existing_session`.
It requires `ATTRIBUTION_TEST_BINARY`, the service maintenance fixture URL and the
Openbot test database configuration. `ATTRIBUTION_PLAYWRIGHT_MODULE` may select an
isolated installed Playwright module; otherwise it uses `browser/node_modules`.
The fixture exercises the real password form and session authority across two origins,
then existing-login continuation, cookie separation, rotation and upstream revocation.

## Stores, approved domains and merchant credentials

Company owners/admins manage setup; members can read it. Every user request checks
live Openbot membership. Select the company with `X-Company-ID`; mutations also
require the session CSRF token, exact Origin, `Idempotency-Key` UUID and the original
`Idempotency-Created-At` RFC3339 time. Keep key/time/payload unchanged on retry. The
24-hour retry window, future skew of 30 seconds and metadata-only secret replay are
specified in the network contract. Receipts and audit records commit with the change;
receipts are retained at least 48 hours. A lost secret response must be recovered by
revoking the returned credential and issuing a new one with a new operation identity.
Customer-record routes are the exception: they keep no receipt and need no
`Idempotency-Key`, because repeating one reproduces its outcome from stored state.
Resolve matches by identifier (a resolve that only matches changes nothing but the
profile's last sign of life, and writes no audit row), an update names its revision
(409 when stale), tag and do-not-contact changes are set membership (removing an
absent entry is 204), erasing a profile repeats as 202 with the same state, and
contactability changes nothing.

A store uses an IANA timezone and exact domain approvals. Add the DNS hostname,
then publish the returned `_attribution.<host>` TXT value. Verification checks that
value and all returned A/AAAA addresses through fixed Cloudflare public recursive
DNS servers, with a two-second total deadline and no system search suffixes or hosts
file. DNS access must be permitted from the deployment. The service never fetches a
submitted destination. Both address families must resolve successfully or explicitly
have no records; a timeout in one family cannot be hidden by a public answer in the
other. Private, special-purpose and tunnel address ranges are rejected.

Domains are normalized with IDNA, matched exactly and limited to 240 ASCII bytes so
the challenge name fits DNS's 253-byte bound. IP literals, local/special hostnames,
userinfo, non-HTTPS destinations and ports other than 443 are rejected. Approval
expires after 30 days; keep the TXT record and reverify before expiry. Revocation is
terminal for that domain record. Re-add requires a new proof and installation.
Existing installations fail closed when their store/domain is disabled, expired or
revoked. DNS proofs are public configuration, not merchant secrets.

Public installation IDs enable only `image_load`, `landing_page_load` and
`visible_placement` observations. They never authorize sales, refunds, reports or
configuration. API keys stay on the merchant server. They carry one company/store
and explicit scopes: `conversions:write`, `checkouts:write`, `links:read`,
`links:write`, `analytics:read`, and for customer records `profiles:read`,
`profiles:write`, `activities:write` and `definitions:write`. Keys use 256 random bits and are stored only as
SHA-256 verifiers; listing, receipts and audits contain no recoverable secret.

Creation accepts optional expiry. Rotation copies scopes/label/original expiry to
a replacement and caps the old key's expiry at the requested overlap (0–86400
seconds). A credential can rotate once. Retrying that same operation returns the
replacement metadata without extending overlap; revoking the replacement does not
restore the original. Key metadata exposes creation, expiry, revocation and last
committed use. An administrator's live user session can always issue a replacement.

Merchant requests authenticate before reading the body, use local credentials and
cached company freshness, then recheck key/store/company under the tenant lock in
the mutation transaction. Last use commits with that mutation. A write already
holding the lock may finish before revocation; after revocation commits, no later
write can use that key. The same lock orders store changes and lifecycle updates.
A stale authority observation returns 503. Setup and merchant admission allow eight
concurrent requests per tenant, in addition to the existing process bounds. The
registry retains only active requests and has a 1024-tenant hard bound.

Run phase-four checks with PostgreSQL and the pinned browser tooling:

```sh
cargo test --locked --offline --lib setup
cargo test --locked --offline --lib attribution_setup_browser_ -- --ignored --nocapture
```

The second command requires Playwright Chromium. It exercises the real setup forms,
HTTP/session boundary, PostgreSQL, and a local DNS server; its upstream identity
provider is a fixture. The separate Openbot browser test verifies the actual login
bridge. These fixtures do not establish public DNS availability or deployment policy.

## Links and durable redirects

Owners/admins manage campaigns, ads and placement links; members can inspect them.
Merchant keys use `links:read`/`links:write` only within their store. Campaign/ad
management uses the live user session. The management retry contract above applies
including to link updates. Campaign/ad names and advertised product references can
be edited; each click retains its original dimension and destination snapshot.
Omitting `advertised_product_id` in an ad update leaves it unchanged; `null` clears it.

Links use a random 24-character code, separate from ad and per-request click UUIDs.
Destinations must match an active, exact approved store domain at creation, update
and redirect. The reserved decoded query key `ob_click` is rejected. A successful
redirect adds one fresh click UUID while preserving other query pairs and fragments.
Disabled campaigns, ads or links prevent new clicks and retain existing history.

Each GET commits its own raw click before returning 302 with no-store/no-referrer.
A storage error or uncertain commit acknowledgement returns retryable 503 without
Location. The database can retain a committed click when that response is lost;
a repeated GET is a new raw click. HEAD returns 204 for an eligible link and creates
no click or Location. CDN/proxy configuration must bypass caching for `/r/` and
preserve these response headers.

Only booleans `is_bot`, `is_prefetch` and classifier version 1 are retained with the
click. Classification inspects at most 512 bytes of User-Agent for `bot`, `crawler`,
`spider`, `headless`, `preview`, `curl/`, `wget/`, and Purpose/Sec-Purpose for
`prefetch`, case-insensitively. These are heuristics, not human verification; raw
counts include every accepted GET. No raw user agent, referrer or IP is stored,
and forwarded IP headers confer no authority. There are 16 public redirect slots
and 8 shared operations per tenant, within the global limits above; overload is 429.

Focused tests use `cargo test --locked --offline --lib catalog`. They include a
PostgreSQL wire relay that discards an actual successful COMMIT acknowledgement,
a real HTTP client disconnect, competing writes and a local 100-request concurrency-8
latency fixture with p95 below 1000 ms. This is a regression budget, not a production
SLO. The ignored `attribution_setup_browser_real_forms_and_postgres` test also covers
catalog forms, response-loss retry and navigation to a local HTTPS merchant fixture
(requires `openssl` to generate an ephemeral test certificate);
the redirect and click commit run through the real service and PostgreSQL.

## Customer records

A profile is a person or an organization in one store; a person may belong to one
organization in the same store. Identifiers (email, phone, domain, `namespace:value`
external references) are normalized on write and each names at most one profile;
a profile has at most 32 identifiers, 64 tags and 16 KiB of attributes as stored.
`POST /v1/profiles/resolve` returns the profile matching any submitted identifier,
creates one (201) when none matches, and adds new identifiers to a match. It never
joins two profiles: identifiers owned by different profiles return 409
`identifier_conflict` with their IDs. Values shaped like credentials are refused.

Members read records; owners/admins (`links:manage`) write them. Store keys need
`profiles:read` or `profiles:write` and stay within their store; a user names the
store with `store_id`. Audit rows record actions and profile IDs, never identifiers,
names, tags or attribute values.

A do-not-contact entry (`/v1/suppressions`) covers an identifier; a domain entry
also covers email addresses at exactly that domain. A writer adds entries and sees
`contact_status`, and `POST /v1/contactability` checks up to 32 identifiers without
revealing whether a profile exists. Only integration administrators list entries
with their values or lift them, never a store key. Entries have no link to a
profile and outlive it, so an erased contact stays suppressed (see erasure below).
Purging a deleted company removes profiles, identifiers, tags and entries in
resumable chunks.

Focused tests use `cargo test --locked --offline attribution_profiles_` and
`attribution_suppressions_`, including competing resolves and a lost-insert retry.

### Activity types and activities

A store declares the kinds of happening it tracks at `/v1/activity-types`: a dotted
name (`email.sent`), a channel, a direction (`outbound`, `inbound`, `internal`), up to
32 typed properties and an optional stage token. No types are built in; the contract
example `activity-types-starter.json` is a starter set a store can post. Repeating an
identical definition returns the existing type. Types are disabled, never deleted;
once an activity of a type exists, a change that removes or retypes a property is
refused (409 `type_in_use`). `link.clicked` is reserved for the service.

`POST /v1/activities` records an activity against a profile. Unknown, disabled or
undeclared types and properties are refused. `occurred_at` may be at most 30 seconds
ahead and no older than `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`. A caller-supplied
`activity_key` makes retries safe: the same key with the same request returns the
stored activity, a different request under the key is 409, and competing or retried
deliveries (including one whose commit acknowledgement was lost) store one row.
Campaign and ad names, channel, direction and type revision are frozen with the
activity. Activities are never edited. Senders must check contactability before
sending; an outbound activity for a suppressed profile is stored with
`suppressed_at_write=true` as a violation, never refused.

`GET /v1/profiles/{id}/activities` is a profile's timeline and `GET /v1/activities`
lists one store; both are newest first with type, channel, campaign, time and
`suppressed_at_write` filters.
Definitions need `definitions:write` (key) or `links:manage` (user) to change, and
`read` (user) or `definitions:write` (key) to read; recording needs `activities:write`
or `links:manage`; reading activities needs `profiles:read` or `read`. Focused tests
use `attribution_activity_types_` and `attribution_activities_`.

### Stages and enrollments

A campaign's funnel is an ordered list of up to 32 stage tokens with a subset marked
final, at `/v1/campaigns/{id}/stages` (`definitions:write` or `links:manage`; a
revision guards changes, and dropping a stage an enrollment holds is refused). Every
campaign also has the implicit final stage `stopped`.

`POST /v1/enrollments` places a profile in a campaign once (a repeat returns it
unchanged), with a named variant (an enabled ad of the campaign), a variant picked
uniformly among enabled ads, or none; the variant never changes. A suppressed profile
is enrolled at `stopped`. An activity whose type carries a stage listed by the
activity's campaign moves the enrollment forward by list position in the activity's
transaction, enrolling the profile if needed; it never leaves a final stage or
`stopped`. `PATCH /v1/enrollments/{id}` sets any stage by hand with the current
revision, except that a suppressed profile can only be stopped or set to a final stage.

A do-not-contact entry stops enrollments that are not final: an exact entry, or an
identifier attached to a profile later, in the same transaction; email addresses under
a domain entry through the maintenance worker in bounded, resumable passes shortly
after (about a second per 100 addresses; that tenant's retention pruning waits
meanwhile). Contactability is correct at once in all cases, and lifting an entry reopens
nothing. Every stage change writes one append-only row, read at
`/v1/enrollments/{id}/history`. `GET /v1/enrollments` filters by campaign, current
stage, a stage ever entered (both need the campaign), variant and profile. Focused
tests use `attribution_enrollments_`.

### Unsubscribe links

`POST /v1/unsubscribe-links` (a key with `activities:write` or `profiles:write`, or
`links:manage`) returns one link per store and address for one of a profile's email or
phone identifiers, with the two header values for the message:
`List-Unsubscribe: <link>` and `List-Unsubscribe-Post: List-Unsubscribe=One-Click`. A
repeat returns the same link; an address that is already suppressed is refused (409
`suppressed`). The link is served at `ATTRIBUTION_PUBLIC_ORIGIN/u/{token}`, so the proxy
must route `/u/` to the service and bypass caching for it, as for `/r/`.

`GET /u/{token}` shows one Unsubscribe button and changes nothing, because mail
security filters open links on delivery. `POST /u/{token}`, from the button or a
mailbox provider's one-click request, needs no session or cookie: it adds a
do-not-contact entry (reason `asked`, audit actor `recipient`) and stops the address's
enrollments in the same transaction, for every agent at once, and a repeat changes
nothing. It is honoured while the store is disabled. **While the company is suspended
or deleted an unsubscribe is not recorded**: the page says so with 503 and the person
can retry or reply to the message; the sender's own suppression routes are unavailable
then too. Every response is a small HTML page with no address, profile or company and
no cookie; only a committed entry is confirmed, and a lost commit acknowledgement shows
"could not confirm" (a retry is safe). There are 16 public slots. Focused tests use
`attribution_unsubscribe_`.

### Prospect links

Per-organization tracked links are off by default. A signed-in user with
`integrations:manage` turns them on per store at `/v1/stores/{id}/prospect-links`,
acknowledging that the store has a legal basis for per-recipient tracking (decision
D6); the user and time are kept on the store, and a store key can neither read nor
change the setting. The first enable creates the reserved activity type `link.clicked`,
of which a store may change only the stage and whether it is enabled.

`POST /v1/prospect-links` (`links:write` or `links:manage`) takes an organization
profile (never a person, decision D5), an ad, a destination and a placement, and
validates the destination as for any link. It enrolls the organization in the ad's
campaign with that ad as its variant (an enrollment without a variant adopts it; one
with another variant is refused with 409 `variant_conflict`), and a repeat returns the
existing link. Prospect links appear in `/v1/links` with their `profile_id`.

While the setting is on, a prospect-link click is stored as any click and, in the same
transaction, a `link.clicked` activity is recorded on the organization with the link's
campaign and ad. Bot and prefetch clicks get no activity, and if the activity fails the
click is kept and the redirect proceeds (log `operation=prospect_click`). Scanner rule 1
marks a click `scanner_suspected` when it comes within 120 seconds of the link's
creation, or within 5 seconds of a click on another prospect link of the same
organization; senders must create the link just before sending. A suspected click
never moves a stage. While the setting is off, prospect links redirect without
`ob_click` and store nothing. Prospect redirects set no cookie. Focused tests use
`attribution_prospect_settings_` and `attribution_prospect_links_`.

### Segments

A segment is a saved rule over a store's profiles: attributes, tags, kind, contact
status, activities and enrollments, combined with `all`, `any` and `not` (depth at
most 4, at most 32 leaves). `POST /v1/segments` and `PATCH /v1/segments/{id}` need
`definitions:write` or `links:manage`; campaigns, ads, stages and activity types a rule
names must exist in its store. `GET /v1/segments/{id}/profiles` and `/count` need
`profiles:read` or `read` and evaluate the rule when called; membership is never
stored. A rule compiles to one parameterized statement: no caller text becomes SQL.
Comparisons are typed, so a number operator never matches a string and an array
attribute matches only `contains` and `exists`. Reports and timeouts follow
[REPORTING.md](REPORTING.md). Focused tests use `attribution_segments_`.

### Retention, erasure and export

Activities and stage history are kept for `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`
(measured from `occurred_at` and `changed_at`); an enrollment keeps its current stage
when its history expires. A profile with no sign of life for
`ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` is erased. A sign of life is a write that names
it: resolve (also a resolve that only matches), update, tag, activity (at its
`occurred_at`), enrollment create or change, or an unsubscribe or prospect link made for
it. Reads, exports and do-not-contact entries are not. Startup refuses an idle value
below the activity value and both keys are required. Cleanup runs in the maintenance
worker's bounded batches; these are minimum lifetimes, not deletion deadlines.

`DELETE /v1/profiles/{id}` (a signed-in integration administrator, never a store key)
erases a profile: in one transaction it optionally adds a do-not-contact entry for each
identifier (`?suppress_identifiers=true`, reason `asked`), releases the identifiers, tags
and unsubscribe tokens, and makes the profile unreachable on every route; it answers 202
with `state: "erasing"`. Maintenance then removes its enrollments, stage history and
activities and the profile row, turns its prospect links into ordinary links of their ad
and clears `organization_id` of its members, usually within seconds. A repeat answers
202 with `suppressions_added: 0`. A later resolve with the same identifiers creates a new
profile. After erasure an identifier of the contact remains only in a do-not-contact
entry and, for a suppressed address, in its unsubscribe token (so the recipient's earlier
link keeps working). Store-wide lists and reports that do not read profiles count the
profile's rows until maintenance removes them.

`GET /v1/profiles/{id}/export` (integration administrators only) returns everything
stored about the person as a JSON attachment: the profile, matching do-not-contact
entries, enrollments with history, activities and prospect links. It is bounded to
10,000 activities, 10,000 history rows and 8 MiB (400 `export_too_large` names the paged
routes to use instead) and omits unsubscribe tokens, audit rows, anonymous clicks and
orders. Both routes run under the two-second report deadline and are audited without
identifier values. Focused tests use `attribution_profile_retention_`,
`attribution_profile_erasure_`, `attribution_profile_export_` and
`attribution_profile_lifecycle_`.

Operations, independent backup/restore, secret provisioning and network deployment are documented in [operations.md](operations.md).
