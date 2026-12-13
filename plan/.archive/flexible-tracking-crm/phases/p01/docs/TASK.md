# FTC p01 — Profiles, identifiers and tags (TASK)

- Phase ID: `p01` (plan `flexible-tracking-crm`, ID prefix `FTC-P01`)
- Workflow: `implement-opus-reviewed-2_4`
- Record root: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/phases/p01/docs`
- Root/A: this session (Opus 5.5, effort confirmed xhigh by the user on 2026-12-08; root acts as author)
- B: Fable / medium reviewer subagent, agent ID a6917b1357a22aaae
- Worktree/branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`
- Starting commit: `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (clean tree)
- Preserved pre-existing changes: none at start. Foreign change observed 2026-12-08 ~20:14
  (not made by this phase or its workers): all 19 files under `plan/slack-integration/` deleted in
  the working tree. Left untouched; it is inside the snapshot digest; not part of this phase's
  review scope. Reported to the user. Plan-record edits by root (README decision answers,
  COORDINATION.md, phase records) are workflow records, not implementation.
- Coordination: authority `plan/flexible-tracking-crm/COORDINATION.md`, revision 1 checked;
  applicable FTC-I001 r1, FTC-I002 r1, FTC-I003 r1 — acknowledged. No notices.
- Prerequisites: the implemented attribution service at the starting commit; D1, D2 approved.
- Context compaction: user chose default auto-compaction (75% override not set).

## Original requirements

- `plan/flexible-tracking-crm/README.md` (rules, access, decisions)
- `plan/flexible-tracking-crm/01-profiles-identifiers-and-tags.md` (batches 01A, 01B, 01C)
- `AGENTS.md` (root), `services/attribution/AGENTS.md`

## Batches

One review batch: all of 01A + 01B + 01C (records, scopes, resolve/read/update/tags, do-not-contact).

## Architecture gate (decision revision r1)

These decisions also set the shape later phases build on.

**G1 Module layout.** New `src/application/crm/` (pure validation, normalization, wire types,
error model) and `src/adapters/crm/` (`http.rs` routing/parsing, `postgres.rs` SQL and
transactions, tests). Existing modules change only where the plan requires: `KeyScope`, the merchant
authenticator (any-of scopes), the router merge, the purge order, the key admin page, contract.

**G2 Schema (one migration, edited in place).** Tables `attribution_profiles`,
`attribution_profile_identifiers`, `attribution_profile_tags`, `attribution_suppressions`, each with
`company_id`, `store_id`, composite FK to `attribution_stores(company_id,id)`, and
`UNIQUE(company_id,store_id,id)` where children reference them.
- profiles: `kind IN ('person','organization')`, `display_name` 1–200 chars, nullable
  `organization_id` with composite FK `(company_id,store_id,organization_id)` → profiles, CHECK
  `kind='person' OR organization_id IS NULL` (only a person belongs to an organization; the target
  being an organization is checked in the application under the tenant lock), `attributes jsonb`
  CHECK object and `octet_length(attributes::text) <= 16384`, `revision bigint > 0`,
  `created_at`, `updated_at`.
- identifiers: `kind IN ('email','phone','domain','external')`, `value` 1–254 bytes, `profile_id`
  composite FK, `UNIQUE(company_id,store_id,kind,value)`, `email_domain` STORED generated column
  (`split_part(value,'@',2)` for email, else NULL) with index `(company_id,store_id,email_domain)`,
  index `(company_id,store_id,profile_id)`.
- tags: `UNIQUE(company_id,store_id,profile_id,tag)`, tag CHECK `^[a-z0-9][a-z0-9_-]{0,63}$`,
  index `(company_id,store_id,tag)`.
- suppressions: kind/value as identifiers, `reason IN ('asked','bounced','complaint','operator')`,
  `created_at`, `actor_kind`, `actor_id`, `UNIQUE(company_id,store_id,kind,value)`; no profile FK.
- A `domain` suppression matches a profile with that domain identifier and every profile with an
  email at exactly that domain (no subdomain matching).

**G3 Authorization.** Merchant keys: `SetupPostgres::merchant` gains an any-of variant: the request
names the accepted scopes (e.g. `profiles:write` or none-other); the first scope the key holds
becomes `required` and is re-checked under the tenant lock by `begin_merchant` as today. Users:
`read` for reads, `links:manage` for profile/tag/suppression-add writes, `integrations:manage`
for suppression list and delete (user session only; a key is refused 403 before the body).
Store scope (D1): a key always acts in its own store; a submitted `store_id` that differs is 404.
Users name the store in the body (`store_id`, required on resolve, suppression add and
contactability) and may filter lists by store; reads by profile id are company-scoped then
store-filtered. All writes use CSRF for users as the catalog does.

**G4 Resolve protocol.** One transaction under the existing tenant row lock (`lock_tenant`,
already taken by every tenant write). Steps: normalize and de-duplicate identifiers; select the
distinct owning profiles of the given (kind,value) pairs. Two or more → 409
`identifier_conflict` with both (all, max 8) profile ids, nothing written. None → insert profile,
then each identifier `INSERT … ON CONFLICT (company_id,store_id,kind,value) DO NOTHING RETURNING`;
if any insert returns nothing (lost to a concurrent writer — unreachable while the tenant lock
holds, kept as the arbiter) roll back to a savepoint taken before the profile insert and repeat the
lookup once; a second loss is 503 retryable. One → insert missing identifiers the same way, an
identifier owned by another profile at insert time becomes the 409 conflict. No lock is held
across the request; the unique constraint remains the arbiter.

**G5 Error model.** `application::crm::Error` = `Failure(Failure)` | `Rejected{status, code}` |
`IdentifierConflict(Vec<ProfileId>)`, where status ∈ Invalid(400), Conflict(409), NotFound(404),
Forbidden(403). HTTP renders the existing problem shape `{code,message,correlation_id}` plus
`profile_ids` for the conflict. Specific codes used in p01: `identifier_invalid`,
`attributes_invalid`, `attributes_too_large`, `kind_required`, `organization_invalid`,
`stale_revision`, `tag_invalid`, `tag_limit`, `identifier_conflict`.

**G6 Retries without management receipts.** CRM routes do not use `attribution_management_receipts`
(which would copy identifiers and attributes into a 48-hour table that profile erasure cannot find).
They rely on the natural idempotency the plan specifies: resolve returns the existing profile, PATCH
needs the current revision, tag PUT/DELETE and suppression add are idempotent. The contract marks
these operations `x-retry-identity: natural`; `contract/test_contracts.py` keeps requiring
`management-receipt` for every other session mutation and requires 409 on natural ones.

**G7 Audit and logs.** Every CRM write inserts one `attribution_audit` row (existing actor kinds,
action such as `profile.create`, `profile.update`, `profile.tag`, `profile.untag`,
`suppression.create`, `suppression.delete`; `resource_id` = profile id, or the suppression row id).
No identifier, attribute or tag text in audit rows or tracing fields.

**G8 Contact status.** Computed on read, never stored:
`EXISTS` over the profile's identifiers joined to suppressions on `(kind,value)` or
(`s.kind='domain'` and `i.email_domain=s.value`) or (`s.kind='domain'` and `i.kind='domain'`).
Contactability normalizes each submitted identifier and answers per identifier with the same
predicate (exact entry, or a domain entry for the email's domain), never touching profiles.

**G9 Normalization (one function per kind).** Email: trim, lowercase, one `@`, local part 1–64
visible ASCII without whitespace, domain through `canonical_host` (IDNA → punycode, reserved TLDs
refused), total ≤ 254. Phone: remove spaces, `-`, `.`, `(`, `)`; must then be `+` and 8–15 digits
with a nonzero first digit (E.164; no national-number inference). Domain: `canonical_host`.
External: `namespace:value`, namespace `^[a-z][a-z0-9_]{0,31}$`, value 1–200 bytes of visible
ASCII. All kinds refuse control characters; a secret-shaped value is refused: known token
prefixes (`ak_`, `sk_`, `sk-`, `pk_`, `rk_`, `ghp_`, `gho_`, `github_pat_`, `xox`, `AKIA`, `eyJ`,
`Bearer`), or any run of ≥ 40 characters from `[A-Za-z0-9_+/=-]` mixing upper case, lower case
and digits.

**G10 Tenant lifecycle and purge.** New routes go through `Authorized::begin` → `lock_tenant`
(suspended/deleted refused at once). Purge order inserts, after `attribution_campaigns`:
`attribution_profile_tags`, `attribution_profile_identifiers`, `attribution_profiles` (predicate:
no remaining person references it, like credential rotation chains), `attribution_suppressions`.
Later phases insert their tables before `attribution_links`/`attribution_ads` where FKs require.

Invariants: one identifier → one profile (DB constraint); no cross-store or cross-company row is
readable or writable; suppression rows have no profile FK; personal data never in audit or logs.
Failure modes: lost insert race → savepoint retry then 503; oversized attributes measured by
`octet_length(($1::jsonb)::text)` in the database before write → 400 `attributes_too_large`.

## Architecture gate revision r2 (2026-12-08; supersedes r1 where stated)

r1 text is preserved verbatim in `logs/FTC-P01-G-R1.gate.md`. Changes, by finding:

- **F1 → G2/G10.** Add index `attribution_profiles_organization (company_id,store_id,organization_id)
  WHERE organization_id IS NOT NULL`. Purge test: an organization with members and a small row
  budget resumes across chunks and removes everything.
- **F2 → G9.** No generic "long mixed-case run" rule (it refuses long Google place IDs). The secret
  check applies to the *normalized* value of `external` identifiers (the part after the namespace)
  and to the local part of `email` identifiers only; domain and phone values cannot carry a token
  (their character sets exclude `_` and the prefixes below need it or are matched only at those
  segments). Refused prefixes, anchored at segment start and case-sensitive: `sk_live_`,
  `sk_test_`, `pk_live_`, `pk_test_`, `rk_live_`, `sk-proj-`, `sk-ant-`, `ghp_`, `gho_`, `ghs_`,
  `github_pat_`, `xoxb-`, `xoxp-`, `xoxa-`, `xoxs-`, `eyJhbGci`, `eyJ0eXAi`, `AKIA` followed by
  ≥ 16 upper-case letters/digits, and this service's own key shape `ak_` with ≥ 40 characters.
  Tests include accepted counter-examples (`xoxo@`, `sk-design@`, `eyjolfur@`, a 120-character
  place ID, `sk-shop.com` domain).
- **F3 → G6.** `contract/test_contracts.py` gets an explicit allow-list `NATURAL_RETRY` of
  (path, method) → basis; every session-authenticated `/v1/` mutation not on it must still use
  `management-receipt`, and every operation marked `natural` must be on it. Bases:
  `POST /v1/profiles/resolve` existing-profile return (409 on identifier conflict);
  `PATCH /v1/profiles/{id}` required revision (409 stale); `PUT|DELETE /v1/profiles/{id}/tags/{tag}`
  idempotent set membership; `POST /v1/suppressions` idempotent per identifier;
  `DELETE /v1/suppressions/{id}` idempotent removal (204 also when already absent);
  `POST /v1/contactability` read-only, no state change. 409 is required only where the basis names
  it. README's "Stores, approved domains and merchant credentials" retry paragraph gets a sentence
  naming the customer-record routes as the exception, with their basis.
- **F5 → G3/G5.** A user-supplied `store_id` is checked with `enabled_store` under the tenant lock
  (unknown/foreign → 404, disabled → 403), exactly as catalog creates. Every table constraint has an
  application refusal in front of it: identifiers/tags/display names/reasons validated before SQL,
  attribute strings and keys refuse `\u0000` (`attributes_invalid`) because jsonb cannot store it,
  attribute size measured in the database before the write. A remaining CHECK or FK violation maps
  to 503 only as a defect signal; tests cover every refusal reaching its 4xx code.
- **F4 → G8.** The predicate is exactly two clauses: same `(kind,value)`, or `s.kind='domain'` and
  `i.kind='email'` and `i.email_domain=s.value`. (A domain identifier is covered by the first
  clause.) Negative case: a domain entry for another domain does not suppress.
- **F6 → G4 and mapping.** The resolve core is split into `lookup` and `apply`; `apply` reports a
  lost identifier insert and the core retries once from a savepoint. A test commits a competing
  identifier row from a second connection between a stale `lookup` and `apply` (no tenant lock in
  that harness), asserting the loss is detected and the retry returns the winner. The eight
  competing HTTP resolves still run (they prove the end state under the production lock path).
  Mapping rows added below.
- **Optional adopted.** S1: at most 32 identifiers per profile (`identifier_limit`, 409). S2: an
  audit row only when a request changed something (a resolve that only matched writes none).
  S3: ASCII-only email local part, documented in the contract and tested. S4: `kind` is immutable
  after creation (not in PATCH). S5: deferred to 06B operations.md (identifier and tag text appear
  in request paths/queries seen by outer proxies; the service traces no URL) — recorded here so 06B
  carries it.
- **Answers to B's questions.** `kind` cannot change. A second suppression DELETE returns 204.

## Acceptance mapping (actual, batch B1)

DB tests live in `services/attribution/src/adapters/crm/http_tests.rs` (compiled through `catalog/http_tests.rs` → `crm_tests`); they run the
production router with real sessions/keys against a per-test PostgreSQL database. Unit tests are in
`services/attribution/src/application/crm/profiles.rs`.

| Criterion | Production path and case | Decisive assertion | Test | Status |
| --- | --- | --- | --- | --- |
| 01A.1/2 schema constraints | migration on real PostgreSQL | foreign store / foreign company FK fail; `[1]` and 18 KB attributes CHECK fail; organization-in-organization and cross-company organization fail; duplicate identifier unique-violation; `email_domain` generated; suppression reason CHECK and unique | `attribution_profiles_schema_constraints_hold_in_postgres` | pass |
| 01A.3 normalization | `profiles::normalize`, `secret_shaped`, `tag`, attributes | canonical email/phone/domain/external; secret prefixes refused only in email local part / external value; NUL/control refused | `attribution_profiles_normalize_*` (5 unit) | pass |
| 01A.4 scopes | `KeyScope`, credential CHECK 1..9, `KEY_SCOPES`, setup page | key with all 9 scopes issued; duplicate scope 400; page has all 9 `value=` checkboxes | `attribution_profiles_scopes_issue_all_nine_and_admin_page_lists_them` | pass |
| 01A.5 lifecycle/purge | `lock_tenant` refusal, `retention::batch` → `prune::purge` | deleted company: user GET 403, key resolve not 2xx; 151 profiles + 150 member identifiers + tag + suppression purged in ≥4 resumable chunks of ≤100 rows; four tables empty | `attribution_profiles_lifecycle_deleted_company_refused_and_purged` | pass |
| 01B.1/2 resolve | `POST /v1/profiles/resolve` | 201 create (normalized, trimmed name); pure match 200 with no audit row; add identifier +1 audit; join attempt 409 `identifier_conflict` naming both IDs, no identifiers written; `kind_required`; `organization_invalid` (other person / organization kind); secret external 400; 33rd identifier 409 `identifier_limit` | `attribution_profiles_resolve_creates_matches_adds_and_refuses_joins` | pass |
| 01B.1 competing writers incl. overlapping sets (F7) | 8 concurrent identical resolves; 8 concurrent `{shared, own_i}` | one profile, exactly one 201; overlapping: one profile owning all 9 identifiers, all 2xx | `attribution_profiles_resolve_competing_writers_end_with_one_profile` | pass |
| 01B.2 lost-insert retry | `resolve_core` with a committed competitor injected between lookup and apply (harness tx without tenant lock) | retry returns the winner `(id,false,false)`; one profile, one identifier (no orphan) | `attribution_profiles_resolve_lost_insert_retries_from_savepoint` | pass |
| 01B.2 second loss | competitor injected twice | `Failure::Unavailable` (→ 503), hook called twice, only competitors exist | `attribution_profiles_resolve_lost_insert_twice_is_unavailable` | pass |
| 01B.3–4 read/update | GET/PATCH `/v1/profiles/{id}` | revision increments; stale 409 `stale_revision`; null removes key; NUL / bad key → `attributes_invalid`; `kind` → `body_invalid`; unknown org → `organization_invalid`; 60×`1e300` → `attributes_too_large` (database-measured) without revision change; person joins and leaves organization | `attribution_profiles_read_update_attributes_and_stale_revision` | pass |
| 01B.5 tags | PUT/DELETE tag, `GET /v1/tags` | PUT twice = one row, one audit; DELETE twice = 0 rows, one audit; `No Booking` 400 `tag_invalid`; 65th 409 `tag_limit`; paged distinct tags with counts | `attribution_profiles_tags_are_idempotent_bounded_and_listed` | pass |
| 01B.3 list | `GET /v1/profiles` | 5 profiles over 3 pages with no duplicates; cursor reused with another filter → `cursor_invalid`; tag/kind/identifier filters (identifier normalized); identifier without kind, limit 101, unknown param → 400; user list | `attribution_profiles_list_pages_filters_and_binds_cursors` | pass |
| 01B per-route denial | every new route | read-only user (mode 3): writes+admin 403, reads+contactability 200; link manager (mode 8): admin 403, tag 204; user POST without CSRF 403; read key 403 on writes; links key 403 everywhere; write key 403 on admin routes; suppression count unchanged | `attribution_profiles_denial_per_route_for_roles_and_scopes` | pass |
| 01B store scope | key B on store-A profile; user store selection | GET/PATCH/PUT 404; list empty; key naming other store 404; same identifier in store B creates new profile; user without store `store_required`; unknown store 404; disabled store 403 | `attribution_profiles_store_scope_keys_and_users_stay_in_their_store` | pass |
| 01B.6 audit | `attribution_audit` | create/update/tag/suppression.create present; no row contains domain, attribute value, tag or email | `attribution_profiles_audit_rows_carry_no_personal_data` | pass |
| 01C suppression + contactability | suppression routes, `SUPPRESSED`, contactability | 201 then 200 same id, value not echoed; normalized equality; domain entry covers domain + exact-domain emails, not subdomain/neighbour; contactability statuses in order, unknown vs known-unsuppressed identical keys; 33 → 400; admin list paged with values; DELETE 204 twice; status back to allowed; audit create,create,delete | `attribution_suppressions_entries_domains_contactability_and_removal` | pass |
| 01C competing suppress + resolve | concurrent suppression and resolve of the same email ×4 | profile always `suppressed` | `attribution_suppressions_competing_with_resolve_end_suppressed` | pass |
| contract | OpenAPI + examples + `NATURAL_RETRY` both ways | 15 contract tests pass | `scripts/check-contracts.sh` | pass |

Not proved by these stand-ins: the competing tests run on one tokio task with concurrent futures
(real separate connections, real lock contention), not separate processes; the lost-insert tests use
a harness transaction without the tenant lock because the lock otherwise serializes the race away.
The setup browser test (`attribution_setup_browser_real_forms_and_postgres`) could not run
(Playwright not installed); the page change is covered only by the `include_str!` assertion.

## Contract impact (actual)

| Changed contract | Producers/consumers | Disposition | Checks |
| --- | --- | --- | --- |
| `KeyScope` enum + credential CHECK 1..9 | `KEY_SCOPES`, `CreateCredential` normalization, setup page, OpenAPI `KeyScope`/`CredentialWrite`/`Credential` maxItems 9 | updated | full service suite (credential tests), scopes test, contract |
| merchant authenticator any-of | catalog/analytics/commerce `merchant` callers | **not changed in p01** (single required scope suffices); deferred to p04 | — |
| purge order + profile leaf predicate | `prune::purge` `OTHER` (16 entries) | extended; predicate binds company and store | lifecycle test + full suite (retention tests) |
| router | `adapters::http::router` | CRM router merged after catalog | all CRM route tests |
| contract retry identity | `test_contracts.py` `NATURAL_RETRY` | 7 routes `natural`; enforced both ways | contract checks |
| boundary checker | `scripts/boundary.py` | `FUNCTIONS={unnest}` exempt only as `FROM|JOIN unnest(`; tests prove `INTO unnest (`, bare `FROM unnest`, `unnested(`, `dblink(`, `INTO companies(` still rejected | `test_boundary.py` (12) |
| migration CHECK text | `attribution_profiles` | `organization_id <> id` (NULL passes, same meaning as `IS DISTINCT FROM`; the old text tripped the boundary regex) | schema test |

## Status

- Gate r1: FTC-P01-G-R1 changes required (F1–F6). Gate r2: FTC-P01-G-R2 PASS (2026-12-08). F7 (mapping row) corrected above.
- Carried to batch review from R2: purge predicate binds store_id; lost-insert test runs the real savepoint retry and asserts no orphan profile; second-loss 503 NOT EXERCISED unless tested; contactability requires CSRF for users (POST, like every session POST); draft aligned to r2 G9 (done).
- Batch B1 implemented (all carried R2 items addressed: purge predicate binds store; lost-insert retry and second-loss 503 tested; contactability CSRF tested). Frozen for review FTC-P01-B1-R1: base `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, digest
  `632e011bd89974ee4ce8483f33f7d6022b5544746fe9b1f4e2ff8f773b1699de`, exclusion `plan/flexible-tracking-crm/phases/p01/docs`
  (file list `logs/FTC-P01-B1-R1.snapshot.txt`; includes the foreign `plan/slack-integration/` deletion, out of scope).
  Evidence manifest `logs/FTC-P01-B1-R1.evidence.json` validated (4 PASS, 1 NOT EXERCISED: setup browser). Batch review requested from B.

## Batch B1 implementation and checks (2026-12-08)

Implementation: all of 01A+01B+01C per gate r2. Files: migration (4 tables, scopes), `application/crm/{mod,profiles}.rs`,
`adapters/crm/{mod,http,postgres,http_tests}.rs`, `adapters/http.rs` merge, `adapters/retention/prune.rs`,
`application/setup.rs` scopes, `assets/setup.html`, identity fixture mode 8, contract JSON/README/tests/examples,
service README, `scripts/boundary.py` + `test_boundary.py`.

Environment: macOS Darwin 27.2, Rust 1.95.0, local PostgreSQL via `ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`;
`CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false` (FTC-I002, sqlx-macros dlopen workaround).
Python: system 3.9.6 lacks `tomllib`; boundary/verify ran under the scratchpad contracts venv with a scratchpad-only
`tomllib.py` shim re-exporting `tomli` (API-identical). No repo change for this.
Incident: the external volume dropped and remounted (EIO) mid-batch; all files were re-verified afterwards.

| Check | Command (from `services/attribution`) | Result | Log |
| --- | --- | --- | --- |
| focused p01 | `cargo test --locked --offline --all-targets attribution_profiles_` / `attribution_suppressions_` | 18 + 2 pass | — |
| fmt | `cargo fmt --check` | pass | `logs/p01-b1-fmt.txt` |
| clippy | `cargo clippy --locked --offline --all-targets -- -D warnings` | pass (after fixing 2 lints) | `logs/p01-b1-clippy.txt` |
| boundary | `scripts/boundary.py`; `scripts/test_boundary.py` | pass; 12 tests OK | `logs/p01-b1-boundary.txt`, `logs/p01-b1-test-boundary.txt` |
| foundation gate | `scripts/verify.sh foundation` (migrate, `sqlx prepare --check`, fmt, check, boundary, startup/storage tests, contracts) | pass | `logs/p01-b1-verify-foundation.txt` |
| service suite (shared infra changed) | `RUST_MIN_STACK=2097152 SQLX_OFFLINE=true cargo test --locked --offline --all-targets` | 140 pass, 3 ignored (browser) | `logs/p01-b1-service-tests.txt` |
| contracts | `scripts/check-contracts.sh` | 15 OK | in foundation log |
| setup browser | `cargo test --lib attribution_setup_browser_ -- --ignored` | **UNAVAILABLE**: Playwright package not installed | `logs/p01-b1-setup-browser.txt` |

Full gate (`verify.sh` full, network isolation, container, root `check.sh`) is the p06 final gate, not run here.

## Corrections for FTC-P01-B1-R1 (2026-12-08)

| ID | Disposition |
| --- | --- |
| F1 (digest moved by `.trail/learnings/…boundary-check…md`, a repo learning saved after the freeze) | Re-frozen below; the learning is a deliverable and stays inside the digest. |
| F2 (default display name from a long identifier → 400) | Fixed: `profiles::default_display_name` = first normalized identifier (kind, value order) cut to `MAX_DISPLAY_NAME` (200); identifiers are ASCII after normalization, so char truncation is exact. Contract `ProfileResolve` description states the default. Test: 204-char external reference without a name → 201, name = first 200 chars (in `attribution_profiles_resolve_creates_matches_adds_and_refuses_joins`). |
| S1 (suspended refusal by inspection) | Adopted as mapping note: suspended/deleted refusal on CRM routes comes from the shared `lock_tenant` branch; only the deleted state is exercised (lifecycle test). |
| S2 (cursor > 512 with long filters) | Not reachable for identifier filters (≤1 match ⇒ no cursor), but adopted anyway: profile cursor binds a SHA-256 of the filters instead of the filters. Test: 64-char tag filter pages, cursor ≤512, second page differs (in `attribution_profiles_list_pages_filters_and_binds_cursors`). |
| S3 (list cost under tenant lock) | Deferred to p05 (segments/analytics measures list cost); recorded as an open item. |
| S4 (413 for non-empty body on empty-body routes; `organization_id: null` on organizations; 403 vs 401 for bad key on user-only routes) | Not changed: 413 is the shared body-limit response; null is the declared nullable field; user-only routes refuse any key before authenticating it, which is intentional (no key oracle). |

Checks after correction (logs): `p01-b1r2-clippy.txt` pass; `p01-b1r2-service-tests.txt` 140 pass / 3 ignored at 2 MiB;
`p01-b1r2-verify-foundation.txt` pass (incl. contracts and boundary). Setup browser still NOT EXERCISED (Playwright).

## Acceptance (2026-12-08)

**Accepted in phase** (not integrated, not committed): B PASS FTC-P01-B1-R2 for digest
`9bb2802c3cbad14db9ebd6a2359ca904100ddfdba5dd45800ac68f3ef6b3349a`. Root recomputed the digest (match) and validated the
manifest `logs/FTC-P01-B1-R2.evidence.json` (3 PASS, 1 NOT EXERCISED). Review notes, findings, and REVIEW entries are saved.
Coordination revision 1 rechecked; no notices. Open items: the setup browser test is NOT EXERCISED (Playwright missing);
S3 list cost is deferred to p05; the merchant any-of scope is deferred to p04.
