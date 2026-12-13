# FTC-P02-G-R1 — immutable record of architecture gate text, decision revision r1

Copied verbatim from TASK.md (sha256 97d35821bac932e69b3d36ad4c2a420d1eed1cdd6960e300ad5f684fc87d3b34) on 2026-12-09 by reviewer B (G1–G11 and the verification plan).

## Architecture gate (decision revision r1)

### G1 — Layout
`application/crm/activities.rs` (name/channel/declaration/property validation, fingerprint input, pure);
`adapters/crm/activities.rs` (SQL and transactions); routes added to `adapters/crm/http.rs`; DB tests in
`adapters/crm/activities_tests.rs`, included from `catalog/http_tests.rs` like `crm_tests` (reusing `Crm` helpers and
`wire_proxy`).

### G2 — Schema (one migration, edited in place)
- `attribution_activity_types`: `id uuid PK`, `company_id`, `store_id` (FK store), `name` CHECK
  `^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){1,3}$` and length ≤ 128, `channel` CHECK `^[a-z][a-z0-9_]{0,31}$`,
  `direction` CHECK IN (`outbound`,`inbound`,`internal`), `properties jsonb` CHECK array, length ≤ 32 and
  `octet_length(properties::text) ≤ 16384`, `stage text NULL` CHECK token `^[a-z][a-z0-9_]{0,63}$`, `enabled`,
  `revision bigint ≥ 1`, `created_at`, `updated_at`; `UNIQUE(company_id,store_id,name)`, `UNIQUE(company_id,store_id,id)`.
  The declaration's inner shape is validated in the application (G5); the database bounds size and cardinality.
- `attribution_ads` gains `UNIQUE(company_id,store_id,campaign_id,id)` so an activity's ad is proved to belong to its
  campaign by a foreign key (no data change: migration edited in place, database reset).
- `attribution_activities`: `id uuid PK`, `company_id`, `store_id`, `profile_id` (FK profiles composite),
  `type_id` (FK types composite), `type_name`, `type_revision bigint`, `channel`, `direction` (frozen copies, same
  CHECKs), `occurred_at timestamptz`, `received_at timestamptz DEFAULT clock_timestamp()`, `campaign_id`/`campaign_name`,
  `ad_id`/`ad_name` (nullable; FK `(company,store,campaign_id)` → campaigns and `(company,store,campaign_id,ad_id)` →
  ads(company,store,campaign_id,id); CHECK ad ⇒ campaign; CHECK each name present iff its id present),
  `properties jsonb` CHECK object and `octet_length(properties::text) ≤ 8192`, `actor_kind` IN (`user`,`merchant`),
  `actor_id uuid NOT NULL`, `activity_key text` CHECK `^[\x21-\x7e]{1,128}$`, `fingerprint bytea` CHECK length 32,
  `suppressed_at_write boolean NOT NULL`; `UNIQUE(company_id,store_id,activity_key)`.
  (p04 may widen `actor_kind` for service-created `link.clicked`; it edits this CHECK in place.)
- Indexes (02C.3, only these two before plans are inspected):
  `(company_id,store_id,profile_id,occurred_at DESC,id DESC)` and `(company_id,store_id,type_name,occurred_at DESC,id DESC)`.
- Purge: `attribution_activities` first in `OTHER` (before clicks/links/ads/campaigns and profiles);
  `attribution_activity_types` after `attribution_profiles`. No self-reference.
- Failure modes: every CHECK/FK has an application refusal in front (4xx), as in p01 F5.

### G3 — Access
| Route | User permission | Key scope |
| --- | --- | --- |
| `POST /v1/activity-types` | `links:manage` | `definitions:write` |
| `GET /v1/activity-types`, `GET /v1/activity-types/{id}` | `read` | `definitions:write` |
| `PATCH /v1/activity-types/{id}` | `links:manage` | `definitions:write` |
| `POST /v1/activities` | `links:manage` | `activities:write` |
| `GET /v1/activities`, `GET /v1/profiles/{id}/activities` | `read` | `profiles:read` |

The plan lets type routes use `definitions:write` *or* `links:manage`: that is one key scope or one user permission, so
the single-scope authenticator suffices (any-of keys still deferred to p04). Store scope exactly as p01
(`store_scope`/`read_filter`/`enabled_store`; a key's own store, a user names an enabled store).

### G4 — `activity_key` retry protocol (02B.3, safe retries)
Inside one tenant-locked transaction (`Authorized::begin`, `FOR UPDATE` on the tenant row):
1. Parse and normalize the request (no database access); compute `fingerprint = SHA-256` of a canonical JSON of the
   normalized request: store, profile id, type name, `occurred_at` normalized to UTC microseconds, campaign id, ad id,
   and properties with sorted keys and normalized values. Actor is excluded (the key names the operation).
2. `SELECT` by `(company, store, activity_key)`. Found: equal fingerprint → 200 with the stored activity (no
   revalidation against the current type, so a retry after a type is disabled still returns the original); different
   fingerprint → 409 `activity_key_conflict`.
3. Not found: validate (G5–G7), `INSERT … ON CONFLICT (company_id,store_id,activity_key) DO NOTHING RETURNING id` → 201.
   No row returned is unreachable under the tenant lock; it is logged and returns 503 (retry replays per step 2).
- Lost commit acknowledgement: the client sees 503; its retry with the same key and request returns 200 with the stored
  row. A failed transaction leaves no row; the retry inserts once.
- Competing deliveries of one key are serialized by the tenant lock; the unique constraint is the backstop.
- Natural retry identity (`x-retry-identity: natural`), added to `NATURAL_RETRY` in the contract test.

### G5 — Declarations and property validation
- Declaration: ≤ 32 properties, unique names matching the attribute-key token (`^[a-z][a-z0-9_]{0,63}$`), type in
  `string|number|boolean|timestamp`, `required` boolean, `max_length` 1–2000 bytes for strings only (default 2000).
- Activity properties: object; each key declared (`property_undeclared`), each required present
  (`property_required`), each value of its declared type (`property_invalid`): string ≤ `max_length` bytes without NUL;
  finite number; boolean; timestamp as RFC 3339, stored normalized to UTC. Encoded size ≤ 8 KiB measured by the database
  (`properties_too_large`). All 400.
- Unknown type name → 400 `type_unknown`; disabled → 409 `type_disabled`.
- `link.clicked` is reserved: a caller creating it → 400 `type_reserved` (p04 creates it through the service).

### G6 — Type creation and changes (02A.4) under concurrency
- `POST` is naturally idempotent: an existing type with the same name and identical definition → 200 with it;
  a different definition → 409 `type_exists`. Two competing creations end with one type (tenant lock + unique).
- `PATCH /v1/activity-types/{id}` `{revision, channel?, direction?, stage?, enabled?, properties?}`; name immutable;
  stale revision → 409 `stale_revision`; any change bumps `revision`.
- Replacing `properties`: if any existing property is removed or its `type` changed, and an activity of this type exists
  (`EXISTS` under the same tenant lock), → 409 `type_in_use`. Adding properties, changing `required` or `max_length`, and
  changing channel/direction/stage are allowed (activities freeze channel/direction and record the revision they were
  validated against). Never deleted (no DELETE route); disable with `enabled:false`.
- Race: a type change and an activity insert of that type both take the tenant lock, so the `EXISTS` check cannot miss
  a concurrently inserted activity. Test with competing claimants.
- Audit: `activity_type.create` / `activity_type.update` with the type id; no names or declarations in audit.
  Activities themselves write no audit rows (they are the log).

### G7 — Time bounds and the retention key (02B.4; D3)
- `occurred_at` ≤ database `clock_timestamp() + 30 s` and ≥ `clock_timestamp() − activity retention days`, else 400
  `occurred_at_invalid`. `received_at` is the database clock.
- The bound needs the activity retention period now, so the required key **`ATTRIBUTION_ACTIVITY_RETENTION_DAYS`**
  (1–10000, validated at startup in `RetentionPolicy`, no default) moves forward from p06 to p02, documented in the
  README configuration table and `config.env.example` (example value marked as not policy, D3). p06 keeps activity
  pruning, the idle-profile key and the rule idle ≥ activity retention: notice FTC-N001 to p06.

### G8 — Campaign/ad and frozen names (02B.5)
Supplied `campaign_id` must exist in the store (else 400 `campaign_invalid`); `ad_id` requires `campaign_id` and must
belong to it (else 400 `ad_invalid`). Disabled campaigns/ads are accepted (activities record the past). Names are copied
into the activity at write time; later renames do not change it.

### G9 — Suppression flag (02B.6)
For `direction = outbound`, `suppressed_at_write` = the p01 `SUPPRESSED` predicate for the profile, evaluated in the
insert transaction under the tenant lock; otherwise false. The write is never refused for it. Returned on the activity
and filterable (`suppressed_at_write=true`) on `GET /v1/activities` for diagnostics; report counting is p05. The contract
states that senders must call contactability before sending.

### G10 — Reads (02C)
Newest first by `(occurred_at DESC, id DESC)`; keyset cursor `(occurred_at, id)` sealed with the company and a SHA-256
of the filters (p01 pattern), limit 1–100. Filters: `type`, `channel`, `campaign_id`, `from`, `to` (and
`suppressed_at_write` on the store list). New activities with later timestamps never shift a page boundary; equal
timestamps are ordered by id. Foreign or other-store profile id → 404. Query plans for the two indexes captured with
`EXPLAIN` on a generated volume (no pilot data exists here; volume stated) and recorded in the 02 plan file.

### G11 — Contract and logs
New paths/schemas in OpenAPI; starter types (email, call, chat, review, appointment) as an example validated against the
type schema; no built-in types shipped. Logs never carry properties, keys or names.

### Verification plan (focused, per batch)
- `attribution_activity_types_`: name/channel/declaration validation, bounds, reserved name, scope/permission denial,
  natural-idempotent create, two competing creations → one type, stale revision, refused incompatible change once used,
  allowed compatible change, competing PATCH vs activity insert.
- `attribution_activities_`: every refusal code, type revision recorded, frozen names after rename, foreign
  campaign/ad, time bounds, suppression flag, key-scope denial, retention key startup validation.
- `attribution_activities_idempotency_`: identical and conflicting competing deliveries of one key → one row; failed
  transaction then retry → one row; lost COMMIT acknowledgement (wire proxy) → 503 then 200 → one row.
- `attribution_activities_read_`: ordering under equal timestamps, cursor stability with new arrivals, filter
  combinations, foreign profile ids, scope denial.
- Affected: config tests (`infra::config`), retention purge (lifecycle test extended to activities/types), contract
  checks, boundary, `verify.sh prepare`/foundation.

