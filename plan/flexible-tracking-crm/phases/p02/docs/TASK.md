# FTC p02 — Activity types and activities (TASK)

- Phase ID: `p02` (plan `flexible-tracking-crm`, ID prefix `FTC-P02`)
- Workflow: `implement-opus-reviewed-2_4`
- Record root: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/phases/p02/docs`
- Root/A: this session (Opus 5.5 / xhigh confirmed by the user 2026-12-08; root acts as author)
- B: Fable / medium, agent ID a6917b1357a22aaae (same reviewer as p01, continued with SendMessage)
- Worktree/branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`
- Starting commit: `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (no commits since)
- Preserved pre-existing work: all p01 changes (accepted in phase at digest
  `9bb2802c3cbad14db9ebd6a2359ca904100ddfdba5dd45800ac68f3ef6b3349a`; verified intact 2026-12-09 after the SSD
  reconnect by reproducing that digest and rerunning the suite, 140 pass). Foreign `plan/slack-integration/`
  deletion still present and out of scope.
- Review base: p01 accepted working tree. The p02 batch diff is everything changed relative to the p01 acceptance
  state; B identifies it with the p01 snapshot file list (`../../p01/docs/logs/FTC-P01-B1-R2.snapshot.txt`).
- Coordination: `plan/flexible-tracking-crm/COORDINATION.md` revision 3 checked (FTC-I001..I003 r1; notice
  FTC-N001 r2 issued by p02 to p06).
- Context compaction: default auto-compaction (user choice).

## Original requirements

- `plan/flexible-tracking-crm/README.md` (rules, access, decisions D3)
- `plan/flexible-tracking-crm/02-activity-types-and-activities.md` (batches 02A, 02B, 02C)
- `AGENTS.md` (root), `services/attribution/AGENTS.md`

## Batches

One review batch B1: 02A + 02B + 02C. One architecture gate before implementation (schema, retry protocol,
type-change concurrency, retention key moved forward).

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

## Architecture gate revision r2 (2026-12-09; supersedes r1 where stated)

- **F1 → G7.** Adding the required `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` changes every launcher that sets the existing
  retention keys. Updated in p02, all of them: `services/attribution/src/test_support.rs`, `src/infra/config.rs` (config
  tests: present, missing, 0 and 10001 refused), `scripts/browser-sso.py`, `scripts/container-smoke.py`,
  `config.env.example`, `README.md` (configuration table), and the repository script `scripts/attribution/topology.py`
  (run by CI). Found by `grep -rl ATTRIBUTION_AUDIT_RETENTION_DAYS` over the repository (excluding target/.git and
  archived plans). Checks: config unit tests, full service suite, `python3 -m py_compile` of the three Python launchers;
  running the container/browser/topology launchers here is not possible (Playwright/containers unavailable) → NOT
  EXERCISED, carried to the p06 full gate. FTC-N001 r2 lists these files.
- **F2 → G4/G5.** The fingerprint is declaration-independent: it hashes the submitted request — store, profile, type
  name, `occurred_at` normalized to a UTC-microsecond instant (needs no declaration), campaign, ad, and the properties
  exactly as submitted (JSON values, keys sorted). Property normalization for storage (timestamps to UTC) happens only
  after the fingerprint and only on insert. Consequence, stated in the contract: a retry must resend the same values;
  the same timestamp property written in another offset is a different request (409). Tests: an exact retry after a
  compatible type change (a new required property added) → 200 stored; an exact retry after the type is disabled → 200.
- **F3 → G3/G10.** `GET /v1/activities` requires a store: a key's own store; a user must name `store_id`
  (`store_required` otherwise). No cross-store activity list exists. The G6 in-use check is
  `EXISTS(… WHERE company_id, store_id, type_name = name)`, served by the type-and-time index. Before adding any third
  index, capture `EXPLAIN (ANALYZE, BUFFERS)` on a generated volume for: per-profile timeline, type filter, unfiltered
  store list, `channel` filter, `suppressed_at_write=true` filter, and the in-use `EXISTS`. Decision rule recorded with
  the plans: if the unfiltered store list sorts or scans more than one page's worth beyond the limit at the volume,
  add `(company_id,store_id,occurred_at DESC,id DESC)` (which then also serves channel/suppressed filters as a bounded
  index scan with filter) and record why; otherwise record why not.
- **F4 → G3.** Resolved conflict, recorded: 02A.4 lists `definitions:write` or `links:manage` for type `GET`; the plan
  README access table says `read` views everything here. For signed-in users the README governs: `GET` type routes need
  `read`. For keys, 02A.4 governs: `definitions:write`. Answer to B's question: yes, an `activities:write`-only key cannot
  read declarations; the contract says senders get declarations from the integration owner or hold a key with both
  scopes (any-of keys remain p04's decision). Tests: mode-3 reader `GET` 200; `activities:write` key `GET` 403.
- **F5 → verification plan.**
  - `NATURAL_RETRY` gains `POST /v1/activity-types` (identical definition → 200), `PATCH /v1/activity-types/{id}`
    (revision), `POST /v1/activities` (`activity_key`).
  - Cross-scope writes: an activity naming a profile of another store or company → 404; a campaign/ad of another store →
    400 `campaign_invalid`/`ad_invalid`; a type that exists only in another store → 400 `type_unknown`; a type `PATCH`
    with another store's key → 404.
  - Failed transaction: the adapter exposes `record_core(tx, company, store, actor, &Activity)`; the test runs it in a
    pool transaction (with the tenant lock taken by the same SQL as production), then rolls the transaction back — a
    failure after the insert and before commit — and asserts zero rows; the same request over HTTP then stores one row
    (201) and its retry returns 200.
  - Deleted company: the lifecycle test extends to type and activity routes (refused) and to the purge of
    `attribution_activities` and `attribution_activity_types`.
- **S1 adopted.** `POST /v1/activities` with type `link.clicked` → 400 `type_reserved` (before lookup). p04 revisits it
  when the service writes those activities itself.
- **S2 adopted.** "Identical definition" compares the normalized definitions: channel, direction, stage, and
  properties sorted by name with string `max_length` defaulted to 2000. `enabled` and `revision` are not compared; a
  matching disabled type is returned as it is (200, `enabled:false`).
- **S3 adopted.** FTC-N001 r2 adds: p02 enforces the period only at write and prunes nothing; p06 pruning by
  `occurred_at` needs its own serving index or plan evidence.

## Implementation (batch B1, 2026-12-09)

Files: `src/application/crm/activities.rs` (pure validation, fingerprint), `src/adapters/crm/activities.rs` (SQL:
types, `record_core`, lists), `src/adapters/crm/http.rs` (routes), `src/adapters/crm/activities_tests.rs` (DB tests,
included from `catalog/http_tests.rs`), migration (two tables, `attribution_ads` campaign-scoped unique key, four
activity indexes), `prune.rs` (purge order), `application/retention.rs` + `infra/config.rs` (retention key),
`adapters/setup/{http,postgres}.rs` + `infra/startup.rs` (setup carries the period), launchers (F1 list), contract
(OpenAPI paths/schemas, `NATURAL_RETRY`, examples `activity-types-starter.json` and `activity.json`), service and
contract READMEs, plan file `02-…md` (query plans section).

Index decision (F3 rule): met. Added `attribution_activities_store_time` and partial `attribution_activities_violations`
(beyond the gate's named candidate: the suppressed filter walked all 300k entries when a store has no violations;
recorded in the plan file with numbers). Plans on a generated 900k-row volume, logs `p02-plans-*.txt`.

### Verification mapping (criterion → test → decisive assertion)

| Criterion | Test (`adapters::…::activities_tests::` unless noted) | Decisive assertion |
| --- | --- | --- |
| 02A.1–3 names, channels, declarations, bounds, reserved | `attribution_activity_types_validation_scope_and_natural_retry`; unit `attribution_activity_types_names_channels_and_declarations` | each invalid body → 400 with its code (name depth/format, channel, 33 properties, `max_length` on number, stage, reserved `link.clicked`, bad direction); properties sorted, string bound defaulted to 2000 |
| 02A.4 access (F4) | same | defs key GET 200; `activities:write` key GET 403; mode-3 reader GET list/one 200, POST 403; user list without store → `store_required`; other store's key GET/PATCH 404 |
| 02A.4 natural retry (S2) | same | reordered identical definition → 200 same id; changed channel → 409 `type_exists`; 4 audit rows for 4 creates, none for retry |
| 02A competing creation | `attribution_activity_types_competing_creations_end_with_one_type` | 8 concurrent POSTs: all success, one id, exactly one 201, one row |
| 02A.4 change rules + concurrency (G6) | `attribution_activity_types_changes_refused_once_used_and_serialized`; unit `…_incompatible_changes_are_detected` | unused removal 200; stale revision 409; after use: removal and retype → 409 `type_in_use`; add/relax/channel/stage 200 rev 3; disable → write 409 `type_disabled`; 6 rounds of concurrent removal-PATCH vs write: exactly one succeeds, loser gets `property_undeclared` or `type_in_use` |
| 02A.5 starter set | `attribution_activity_types_contract_starter_set_is_accepted`; contract test validates the example against `ActivityTypeWrite` | all 5 → 201 through the production router |
| 02B.2 refusals; 8 KiB | `attribution_activities_refusals_and_recorded_facts`; unit `attribution_activities_properties_are_checked_against_the_declaration` | 16 refusal bodies each → its code (type unknown/other-store/reserved, undeclared, required, wrong type, over `max_length`, 5×2000 B → `properties_too_large`, +5 min and −366 d and unparsable time, bad key, foreign profile 404, foreign campaign, ad without campaign, ad of sibling campaign); activity count stays 0 |
| 02B.1 recorded facts, 02B.5 frozen names | same | 201 with type_revision 1, channel/direction, timestamp property normalized to UTC; after campaign/ad rename and type channel change, timeline shows original names and channel |
| 02B.2 access | same | user manager 201 `actor_kind=user`; mode-3 reader 403; `profiles:read`, `definitions:write`, `links:write`, management keys 403; key naming another store 404 |
| 02B.4 time bounds | same (+5 min, −366 d) | 400 `occurred_at_invalid`; uses `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`=365 from test config |
| 02B.6 suppression flag | `attribution_activities_suppression_flag_is_recorded_not_refused` | suppressed profile: outbound 201 flag true, inbound 201 flag false; `suppressed_at_write=true` list returns only the outbound |
| 02B.3 idempotency, competing | `attribution_activities_idempotency_competing_identical_and_conflicting_deliveries`; unit `attribution_activities_keys_times_and_fingerprints_are_canonical` | 8 identical concurrent → 1 id, one 201; 8 conflicting concurrent → one 201, seven 409 `activity_key_conflict`; exact retry after added required property → 200 same id; after disable → 200; same instant in +01:00 → 200; changed property → 409; 2 rows total |
| 02B.3 failed transaction (**stand-in**) | `attribution_activities_idempotency_failed_transaction_then_retry_stores_one` | tenant-lock SQL + `record_core` in a pool transaction then rollback → 0 rows; HTTP 201; retry 200; 1 row. Stand-in: rollback after the production write path, not a fault injected inside a real request; it does not prove the HTTP handler's error path rolls back (sqlx drops an uncommitted transaction, covered generally by p01). |
| 02B.3 lost commit acknowledgement | `attribution_activities_idempotency_lost_commit_acknowledgement_retry_returns_stored` | wire proxy drops COMMIT ack → 503; 1 row; retry → 200 with the stored id |
| 02C.1–2 reads | `attribution_activities_read_ordering_cursors_filters_and_scope` | 5 equal timestamps ordered by id desc across 2-item pages; a new activity mid-pagination neither duplicates nor shifts (6 seen); type/channel/campaign/from/to and combinations; `/v1/activities` filters; bad type/time/limit/store_id on timeline → 400; cursor reused with other filters → `cursor_invalid`; other store's key 404; unknown profile 404; `activities:write` key 403; user without store → `store_required`; user with store 200 |
| 02C.3 indexes and plans | `EXPLAIN (ANALYZE, BUFFERS)` logs `p02-plans-two-indexes.txt`, `…-three-indexes.txt`, `…-cursor.txt`, `…-violations.txt` | recorded table in plan file 02 |
| G7 retention key (F1) | unit `infra::config::tests::attribution_retention_config_requires_explicit_protocol_safe_horizons` | missing, 0, 10001 refused; 1 and 10000 accepted |
| Lifecycle / purge | `attribution_activities_lifecycle_deleted_company_refused_and_purged` | deleted company: record, declare, list refused; retention batch purges both tables to 0 |

Not proved by these tests: the launchers (container smoke, browser SSO, topology) were only parsed and grepped for the
key, **NOT EXERCISED** (no containers/Playwright here) → p06 gate. Query plans use literal values and a generated
distribution, not pilot data (none exists).

### Checks (B1, frozen tree)

| Check | Command (from `services/attribution`, env FTC-I002) | Result | Log |
| --- | --- | --- | --- |
| Focused activity families | `cargo test --locked --offline --all-targets attribution_activit` | 14 pass (before starter test was added) | superseded by full suite |
| Service suite at 2 MiB | `RUST_MIN_STACK=2097152 SQLX_OFFLINE=true cargo test --locked --offline --all-targets` | 155 pass, 3 ignored (browser/container) | `logs/p02-b1-service-tests.txt` |
| Lint | `cargo clippy --locked --offline --all-targets -- -D warnings` | pass | `logs/p02-b1-clippy.txt` |
| Foundation gate (fmt, migrate, sqlx prepare --check, contract, boundary, startup/storage) | `PYTHON=<venv> bash scripts/verify.sh foundation` | pass (first run failed: boundary read the word "measured" in a migration comment as a table name; comment reworded, rerun passed) | `logs/p02-b1-verify-foundation.txt`, `…-failed-comment.txt` |
| Launchers | Python AST parse + grep of the key | parsed, key present in each; NOT EXERCISED | `logs/p02-b1-launchers.txt` |

## Status

- Gate: FTC-P02-G-R2 PASS (B).
- B1 implemented and checked. Batch review FTC-P02-B1-R1: **PASS** (B) for digest
  `bcbbcbf3ccd35cc47acbb0e0f73db23a7c6af6a8a91b01acbdc3f10f38f8cee6`; root recomputed the same digest.
- **Accepted in phase 2026-12-09** (not integrated; nothing committed). Evidence manifest validated (4 PASS, 1 NOT EXERCISED:
  launchers → p06 via FTC-N001 r2). Optional suggestions: S1 adopted for p03 (the p03 snapshot excludes the whole
  `plan/flexible-tracking-crm/phases` record tree, so earlier phases' records do not move its digest); S2 (README line for
  the timeline's `suppressed_at_write` filter) deferred to the p03 batch, where B reviews it with the README changes.
