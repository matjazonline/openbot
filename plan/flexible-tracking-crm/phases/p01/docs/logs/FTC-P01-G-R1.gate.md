# FTC-P01-G-R1 — immutable record of architecture gate text, decision revision r1

Copied verbatim from TASK.md (sha256 8a25b65ded887362408028e88a0af55005fc77f43da377f9cf377edbece0f394) on 2026-12-08 by reviewer B. Includes the acceptance mapping and contract impact tables as reviewed.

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

## Acceptance mapping (planned; actual tests filled after implementation)

| Criterion | Production path and case | Decisive assertion | Check | Status |
| --- | --- | --- | --- | --- |
| 01A.1/2 schema constraints | migration on real PostgreSQL | foreign store/company FK fails; non-object/oversize attributes CHECK fails; duplicate identifier unique fails; cross-store organization FK fails | `attribution_profiles_schema_*` | planned |
| 01A.3 normalization | `application::crm` normalize fns | Unicode/case/whitespace canonical outputs; secret-shaped and control chars refused | `attribution_profiles_normalize_*` | planned |
| 01A.4 scopes | `KeyScope`, credential CHECK, admin page | key with new scopes issued; 9 scopes accepted; unknown refused | `attribution_profiles_scopes_*` | planned |
| 01A.5 purge/lifecycle | `prune::purge`, `lock_tenant` | deleted company purges all four tables; suspended refused on routes | `attribution_profiles_lifecycle_*` | planned |
| 01B.1/2 resolve | `POST /v1/profiles/resolve` | create/match/add/409 naming both; 8 competing resolves → 1 profile, all identifiers kept | `attribution_profiles_resolve_*` | planned |
| 01B.3–5 read/update/tags | GET/PATCH/PUT/DELETE routes | pagination cursors scope-bound; stale revision 409; null removes key; tag idempotency/limit | `attribution_profiles_*` | planned |
| 01B.6 audit | audit table | rows exist, contain no identifier/attribute/tag text | `attribution_profiles_audit_*` | planned |
| 01C suppression | suppression routes, contactability, profile read | idempotent add; domain match; key cannot delete; competing suppress+resolve ends suppressed | `attribution_suppressions_*` | planned |
| contract | OpenAPI + examples | contract tests pass with new routes | `scripts/check-contracts.sh` | planned |

## Contract impact (planned)

| Changed contract | Producers/consumers | Disposition | Focused checks |
| --- | --- | --- | --- |
| `KeyScope` enum + credential CHECK cardinality 1..9 | `Mutation::normalize` (len ≤ 5 → ≤ 9), `merchant`, setup page, contract `KeyScope` schema, credential tests | update all | setup credential tests `attribution_setup_*credential*`, contract |
| merchant authenticator any-of | catalog, analytics, commerce callers of `merchant` | old single-scope signature kept as wrapper; behavior unchanged | `attribution_links_`, `attribution_analytics_` key tests |
| purge order | `prune::purge`, retention tests | extend order | `attribution_retention_*` purge tests + new lifecycle test |
| router | `adapters::http::router` | merge CRM router under setup | route tests |
| contract retry identity rule | `test_contracts.py` | add `natural` | contract checks |

