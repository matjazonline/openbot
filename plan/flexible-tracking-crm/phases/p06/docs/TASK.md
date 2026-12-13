# FTC p06 TASK — Retention, erasure and final verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data. The migration is edited in place.

- **Phase:** `p06`; workflow `implement-opus-reviewed-2_4`; records `plan/flexible-tracking-crm/phases/p06/docs/`.
- **Worktree:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`, start commit `8e73f7f0` plus the accepted p01–p05 working tree (p05 B2 digest `1b44ddd8…f4b3`). Nothing committed.
- **Roles:** root is author A (Opus 5.5 / xhigh, confirmed by the user). Reviewer B: Fable/medium, agent `a6917b1357a22aaae`.
- **Prerequisites:** p01–p05 accepted in phase (COORDINATION r14).
- **Coordination:** authoritative `plan/flexible-tracking-crm/COORDINATION.md`, checked at r14. Notices for p06: FTC-N001 r2, FTC-N002 r1, FTC-N003 r2, FTC-N004 r1 — dispositions under "Coordination dispositions". FTC-I001–I003 apply (D3 test values are not policy).
- **Snapshot exclusion:** `plan/flexible-tracking-crm/phases`.
- **Environment:** FTC-I002 (`CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false`, `ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`, `SQLX_OFFLINE=true`); contract Python venv + tomllib shim and Playwright in the session scratchpad (see p05 HANDOFF).

## Original requirements
Plan file `plan/flexible-tracking-crm/06-retention-erasure-and-final-verification.md`: batch 06A (items 1–6 and its focused checks), 06B (items 1–4), 06C (final full-suite gate). Decisions D3 (retention values; open — test values only), D4 and D6 (open; production prerequisites, not implementation).

## Batches
- **B1 = 06A** lifetimes, idle erasure, erasure and export routes, purge completeness. Architecture gate (schema, maintenance protocol, erasure concurrency, new routes).
- **B2 = 06B** documents, contract completeness, log scan. No gate (no new decision costly to unwind); batch review only.
- **B3 = 06C** final full-suite gate: verification only; fixes reopen affected review.

## Coordination dispositions
- **FTC-N001 r2:** acknowledged. The activity key exists; p06 adds pruning (G8), `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` with idle ≥ activity (G1), set in every launcher N001 lists. Launchers run in B3.
- **FTC-N002 r1:** acknowledged. Erasure deletes entered stages, then history, then enrollments (G6); history pruning maintains the entered table in the same transaction (G8); the invariant check is kept in p06 tests.
- **FTC-N003 r2:** acknowledged. Tokens are found from identifiers before identifiers go and kept when the address is suppressed (G3, G6); prospect links lose `profile_id` before the profile row goes (G6); purge order already has tokens before stores and links/clicks before profiles (G10 proves it); a suspended-company fixture includes `POST /u/{token}` (G10).
- **FTC-N004 r1:** acknowledged. No new history writer; deletion order unchanged; pruning uses a new `(company_id, changed_at)` index (G1, measured).
- **FTC-P05-B2-S1 (optional, carried from p05):** not adopted (per-store 100-item lookups on pages); disclosed in REPORTING by B2 of this phase.

## Architecture gate B1 (decision revision r2)

r1 is retained in `logs/FTC-P06-G1-R1.gate.md`. r2 answers FTC-P06-G1-R1-F1..F6 and adopts S1 and S2; changed text is marked **r2**.

### G1 — Schema and configuration
- `attribution_profiles` gains:
  - `erasing_at timestamptz` — NULL while reachable; set once, never cleared (G3, G7);
  - `active_at timestamptz NOT NULL DEFAULT clock_timestamp()` — the profile's last sign of life (G2).
- Indexes:
  - `attribution_profiles_erasing (company_id, erasing_at, id) WHERE erasing_at IS NOT NULL` — erasure work list;
  - `attribution_profiles_idle (company_id, active_at, id) WHERE erasing_at IS NULL` — idle detection;
  - `attribution_stage_changes_time (company_id, changed_at)` — history pruning. Measured (`logs/p06-plans-prune-r0.txt`, p05 volume database): with existing indexes, "nothing eligible" history pruning skip-scans every campaign (101 index searches, 97 ms) and grows with the campaign count. Activity pruning uses the existing `attribution_activities_store_time` by PostgreSQL 18 skip scan over stores (1.5–39 ms with 2 stores). **r2 (F6):** remeasured for a company of 300 stores and 600,000 activities (`logs/p06-plans-prune-stores.txt`): nothing eligible 2.0 ms cold / 0.3 ms warm (301 index searches), some eligible 0.08 ms. Band: the selection stays under 50 ms up to 300 stores; no new activity index. operations.md states that pruning relies on PostgreSQL 18's skip scan (the service already requires 18).
- **r2 (S1):** `attribution_audit.actor_kind` also allows `service` (idle erasure, G7).
- Config: required `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` (1–10000), startup refuses a value below `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`; `RetentionPolicy.profiles_idle`. Set in every launcher of FTC-N001 (`test_support.rs`, `infra/config.rs` tests, `browser-sso.py`, `container-smoke.py`, `config.env.example`, `README.md`, `scripts/attribution/topology.py`) and in `deploy/` examples if they list the activity key.

### G2 — `active_at`: what keeps a profile alive
- **r2 (F5) — every writer that names a profile, decided:**

| Writer | Counts? | Value |
| --- | --- | --- |
| profile create (resolve creating, API create) | yes | default `clock_timestamp()` |
| resolve matching an existing profile (with or without new identifiers) | yes — the merchant saw the contact again | `clock_timestamp()` |
| profile patch, tag put/delete (where `updated_at` is set today) | yes | `clock_timestamp()` |
| activity record (API) and the prospect-click `link.clicked` activity | yes | `greatest(active_at, occurred_at)` |
| enrollment create, enrollment patch (stage or variant), by user or merchant | yes | `clock_timestamp()` |
| unsubscribe-link and prospect-link creation | yes — outreach being prepared for the contact | `clock_timestamp()` |
| suppression create/delete, `stop_profiles`, `stop_domains`, recipient unsubscribe | no — not a sign of life | — |
| reads, export, DELETE | no | — |

- Each "yes" writer sets it in the transaction that makes the change, through one helper `touch(tx, company, store, profile, at)` (`greatest(active_at, $at)`), so a later sign of life never lowers it.
- Idle: `active_at < transaction_timestamp() - idle days` (strict, like every other cutoff). Since idle ≥ activity retention and an activity's `occurred_at` is no older than activity retention when written, an idle profile's activities are all already past their own lifetime.

### G3 — `DELETE /v1/profiles/{id}` (erasure request)
- Users with `integrations:manage` only (`require(p, ManageIntegrations, None)`): keys are 403.
- Query flag `suppress_identifiers=true|false` (default false); anything else 400.
- One transaction under the tenant lock and the 2 s deadline:
  1. lock the profile `FOR UPDATE`; absent → 404; already erasing → **202 unchanged**. **r2 (F1):** the flag is then not applied (its identifiers are already released, or are being released by idle erasure), and the response says so with `"suppressions_added": 0`; a lost-response retry of the request that started the erasure therefore sees 0 as well — the contract states that the first response is the one that reports the entries;
  2. if the flag is set: **r2 (F1)** for each identifier (domain included), the same path as `POST /v1/suppressions` — one helper factored out of `suppress`: insert with `stop_pending = (kind='domain')`, the `suppression.create` audit row, and `enrollments::on_suppression` — reason `asked`, actor the user; an existing entry is left as it is;
  3. **release identifiers** (shared helper, also used by G6): delete the profile's unsubscribe tokens whose `(store, kind, value)` is not suppressed (exact entry, or a domain entry for an email) — found from the identifiers before they go; then delete its identifiers (≤ 32) and tags (≤ 64);
  4. set `erasing_at = clock_timestamp()`; write an audit row (profile id, flag; no identifier values);
  5. set the tenant's `maintenance_due_at = clock_timestamp()` so erasure starts on the next pass.
- Response 202 `{"id", "store_id", "state": "erasing", "erasing_at", "suppressions_added"}`.
- Bounded: ≤ 32 identifiers, ≤ 64 tags, ≤ 32 suppression inserts.

### G4 — Unreachable at once
A profile with `erasing_at` set is treated as absent by every route that names it and by every profile list:
- not found (404): profile read, patch, tag put/delete, timeline, export, activity record by `profile_id`, enrollment create, unsubscribe-link and prospect-link creation, the pages;
- excluded: profile list, segment profiles and count, the segment CTE of analytics and flow, contactability (its identifiers are already gone);
- resolve: its identifiers are released at once, so a later resolve with the same identifiers creates a new profile;
- a prospect click on one of its links records only the anonymous click (no `link.clicked` activity).

**r2 (F2):** every profile-naming read *and write* goes through one helper, `reachable(tx, company, store?, profile, lock)` (`… AND erasing_at IS NULL`, optionally `FOR UPDATE`), and the lists through the shared projection/segment base with the same predicate. The writers on it, beyond the reads above: profile patch and tag writes; resolve's owner lock; activity record; enrollment create **and enrollment patch** (stage or variant: the enrollment's profile must be reachable, else 404); **profile create or patch with `organization_id`** (an erasing organization is refused exactly like an absent one: 400 `organization_invalid`); unsubscribe-link and prospect-link creation. A code search for every `FROM attribution_profiles` / profile-id lookup in `adapters/crm` is recorded in TASK with its disposition. Store-wide lists and aggregates that do not read profiles (activity list, enrollment list, activity analytics without a segment, flow without a segment) still include its activities and enrollments until maintenance removes them — normally within seconds (G5 cadence). REPORTING and the contract say so.

### G5 — Maintenance: one worker, same bounds
Unchanged: `claim` takes at most 8 due tenants `FOR UPDATE SKIP LOCKED` and pushes each due time 60 s; one transaction per tenant with `statement_timeout 2s` under a 5 s batch deadline; the tenant row locked `FOR UPDATE` (so maintenance serializes with every CRM write of the tenant); `BATCH_ROWS = 100` shared by all steps; a failed batch records `maintenance_failure_at` and other tenants proceed; a batch that changed rows or has work pending is due again in 1 s.

New order within a non-deleted tenant's batch: `stop_domains` (existing) → **erasure (G6)** → **idle marking (G7)** → `retained` with **activity and history pruning (G8)**. A deleted tenant still runs only `purge`.

### G6 — Erasure steps (per erasing profile, oldest `erasing_at` first)
Each step is a bounded delete or update charged to the batch budget; when the budget is spent, the batch commits and the next batch resumes at the first step with work (all steps are idempotent):
1. release identifiers (G3 step 3; no-op for an API erasure);
2. entered-stage rows of its enrollments; 3. stage history of its enrollments; 4. its enrollments;
5. its activities (timeline index);
6. its prospect links: `profile_id = NULL` (links stay as ordinary links of their ad; their clicks stay anonymous);
7. member profiles of an erased organization: `organization_id = NULL`, `revision + 1`;
8. the profile row, once no child row remains.

Suppression entries stay. A batch interrupted at any point rolls back as a whole; the profile stays erasing and unreachable. **r2 (F3):** the order 2→3→4 is what the foreign keys need; it does **not** keep N002's invariant between batches: an enrollment of an erasing profile can be left with history but no entered rows, so for those seconds the flow (history) and the members list (entered rows) can disagree about it, as G4 already allows aggregates to include erasing rows. The invariant check in p06 tests excludes enrollments of erasing profiles and is asserted in full once erasure completes.

### G7 — Idle marking
`UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE id IN (SELECT id … WHERE company_id=$1 AND erasing_at IS NULL AND active_at < transaction_timestamp()-make_interval(days=>$idle) ORDER BY active_at,id LIMIT $remaining FOR UPDATE)`, charged to the budget, through the idle index. Marked profiles are then erased by G6 like an API erasure (identifiers and tokens released in step 1). **r2 (S1):** each marked profile gets an audit row `profile.erase.idle` with actor kind `service` and actor id the profile's, so idle and API erasure leave the same trace (the API's is `profile.erase`).
- **r2 (S2):** erasure runs first in a batch, so a tenant with a large erasure defers its own idle marking and pruning until the erasure finishes (1 s cadence while pending); operations.md states it. No budget reservation.

### G8 — Activity and history pruning (in `retained`)
- Activities: `occurred_at < transaction_timestamp() - activities days`.
- History: `changed_at < transaction_timestamp() - activities days` (FTC-N001: history follows the activity lifetime). The delete returns the affected enrollment ids; a second statement in the same transaction deletes each affected enrollment's entered rows whose stage is no longer a `to_stage` among its retained history (FTC-N002). Enrollment rows and current stages are untouched, so an old cohort's flow shrinks as its history expires.
- Two statements because a data-modifying CTE's deletions are invisible to its outer statement.

### G9 — `GET /v1/profiles/{id}/export`
- Users with `integrations:manage` only; keys 403; erasing or absent → 404.
- One transaction under the tenant lock and 2 s deadline reads: the profile (projection), identifiers, tags, the suppression entries that match its identifiers, enrollments (with campaign name) and their retained history, activities, and its prospect links (id, ad, created_at; no token or secret).
- Bound **r2 (F4)**: counted first, in the same transaction: at most 10,000 activities, 10,000 history rows, **and 8 MiB** of stored JSON text (`sum(octet_length(properties::text))` of the activities plus the profile's attributes, plus a fixed 512 bytes per row for the other columns); more → 400 `export_too_large` before anything else is read. Worst case inside the bound is measured in B1 (about 8 MiB in memory once, after commit). The 400's contract text names the fallback for a larger profile: `GET /v1/profiles/{id}`, the paged timeline `GET /v1/profiles/{id}/activities`, `GET /v1/enrollments?profile_id=` and `GET /v1/enrollments/{id}/history`.
- Deliberately omitted, and listed in the contract: unsubscribe tokens (bearer secrets), audit rows (actors, not the person), anonymous clicks and orders (not linked to the profile), and other profiles (organization members are named by id only).
- The document is assembled after commit and streamed as `application/json` with `Content-Disposition: attachment` and `Cache-Control: no-store`. An audit row records the export (profile id; no values).

### G10 — Lifecycle and purge completeness
- The two new routes use the existing `p.begin` path, so a suspended or deleted company is refused like every CRM route; tests cover every route added by phases 01–06 (including `POST /u/{token}` under a suspended company, FTC-N003 r2).
- Purge: a static test lists every table with a `company_id` column from `information_schema` and requires it in `FINANCIAL ∪ OTHER` (or `attribution_tenants`); a dynamic test fills every CRM table for a company, deletes the company, runs batches until purged, and finds no row of it in any of those tables.

### G11 — Concurrency (competing claimants)
- All CRM writes and maintenance take the tenant row lock, so DELETE, resolve, activity record, enrollment create and a maintenance batch for one tenant are serialized; the protocol's correctness is the order of their effects.
- Test: DELETE races, via `join_all`, with resolve (same identifiers), activity record, enrollment create, **enrollment patch, and creating a person whose `organization_id` is the profile being erased (r2, F2)**, and with a maintenance batch. Asserted after maintenance completes: no row references the profile; every competitor either succeeded before the erasure (its rows were then erased) or got 404; no row was attached to the profile after `erasing_at`; a resolve after DELETE yields a new profile id; N002 invariant holds.
- Two concurrent maintenance claimants on one tenant: one claims, the other skips (existing `SKIP LOCKED`), proved again with erasure work.

### G12 — Failure behavior
- Timeout or failure in any step rolls back the batch; erasure resumes next batch; `maintenance_failure_at` set; other tenants unaffected (poison test: one tenant's batch made to fail by a held lock on its profiles, another tenant's erasure completes).
- DELETE failure (deadline, unavailable) changes nothing; retry is safe (202 unchanged once applied).

### Resolved ambiguities (r1)
- **RA1 "no update":** `active_at` (G2) — profile writes, activities and manual enrollment changes; suppressions are not signs of life.
- **RA2 permission for keys:** plan says "needs `integrations:manage`", a user permission; keys have no such scope, so both routes refuse keys.
- **RA3 suppression flag:** query parameter on DELETE; exact entries per identifier, reason `asked`.
- **RA4 "streamed":** read in one bounded transaction, streamed after commit (no transaction held while the client reads).
- **RA5 unreachable vs. aggregates:** G4's last paragraph.

### Verification plan B1
- `attribution_profile_retention_`: exact activity and history cutoffs (one second either side, `transaction_timestamp` fixed); history expiry keeps current stages and the N002 invariant; idle detection exact (`active_at` boundary) and each G2 writer resetting it; erasure of a profile with enrollments, history, activities, tags, identifiers, tokens (suppressed and not), prospect links and organization members, across several batches; interruption (a batch cancelled by deadline mid-erasure) and restart; suppression surviving; G11 races; poison tenant.
- `attribution_profile_lifecycle_`: every 01–06 route under suspended and deleted companies; purge completeness (static and dynamic).
- Routes: DELETE (permission, keys 403, flag, 202 repeat, 404, token kept when suppressed, `/u/{token}` of a released token → not-valid page) and export (content, bound, 404 for erasing, keys 403).
- Plans on `p05_plans` for G7 and G8 statements and G6 per-profile steps (`logs/p06-plans-*`).
- Affected: `attribution_profiles_`, `attribution_activit`, `attribution_enrollments_`, `attribution_segments_`, `attribution_activity_analytics_`, `attribution_campaign_flow_`, `attribution_unsubscribe_`, `attribution_prospect_`, retention cutoff tests, `attribution_crm_pages_`, contract and boundary. Full suite once at the end of B1; the full gate in B3.

## Status
- 2026-12-09: p06 started from COORDINATION r14; gate B1 r1 written; review FTC-P06-G1-R1 requested.
- Gate B1 r1: B returned FTC-P06-G1-R1-F1..F6 (changes required) and S1, S2. **Gate B1 r2** written: F1–F6 addressed, S1 and S2 adopted; F6 remeasured (300 stores). Recheck FTC-P06-G1-R2 requested.
- **Gate B1 r2: PASS** (B, FTC-P06-G1-R2), no open finding. Carried to batch review: the `reachable` code search, `touch` on exactly the yes-writers, the shared suppression helper, the export size count and worst case, plans for erasure/idle/pruning statements, the REPORTING transient-state sentence and the operations.md PostgreSQL 18 statement; README: a pure resolve match now writes only the last-seen time and no audit row. B1 implementation started.

## Implementation B1 (06A)

Implemented against gate B1 r2. Base: HEAD `8e73f7f0` plus the uncommitted work of p01–p05 (preserved, not committed). Coordination: r15, unchanged since the gate.

### Changed files
- Schema and config: `migrations/202611150001_foundation.sql` (profiles `active_at`, `erasing_at`; indexes `attribution_profiles_erasing`, `attribution_profiles_idle`, `attribution_stage_changes_time`; audit actor `service`), `src/application/retention.rs` (`profiles_idle`, refused below `activities`), `src/infra/config.rs` (+ test), launchers `src/test_support.rs`, `scripts/browser-sso.py`, `scripts/container-smoke.py`, `config.env.example`, `../../scripts/attribution/topology.py`, `README.md` (`deploy/` does not list the activity key: no change).
- Profiles: `src/adapters/crm/postgres.rs` — `touch`, `reachable`, `release`, `add_suppression` (factored out of `suppress`, which now calls it); `lookup` releases an erasing owner's identifiers; every profile read/lock carries `erasing_at IS NULL`; writers set `active_at`.
- `src/adapters/crm/activities.rs`, `enrollments.rs`, `outreach.rs`, `segments.rs`, `reports.rs` — reachability predicates and `touch` per the G2 table.
- New `src/adapters/crm/erasure.rs` — `erase` (G3), `export` (G9), `erase_marked` (G6), `mark_idle` (G7); routes in `src/adapters/crm/http.rs`.
- Maintenance: `src/adapters/retention/mod.rs` (order stop_domains → erasure → idle → retained), `src/adapters/retention/prune.rs` (activity pruning; history pruning with the entered follow-up; `FINANCIAL`/`OTHER` visible to tests).
- Contract: `contract/attribution.openapi.json` (`erase_profile`, `export_profile`, schemas `ProfileErasure`, `ProfileExport`; G4 sentences on lists, analytics, flow, resolve), `contract/test_contracts.py` (DELETE is naturally retried).
- Docs: `README.md` (resolve match, erase repeat), `REPORTING.md` (transient state, history expiry), `operations.md` (customer-record retention, idle erasure, PostgreSQL 18 skip scan, batch order).
- Tests: new `src/adapters/crm/erasure_tests.rs` (registered in `catalog/http_tests.rs`), two tests in `src/adapters/retention/cutoff_tests.rs`; `outreach_tests.rs` fixture and `pages_tests::page` made `pub(crate)`.

### Deviations and decisions within the gate
- **D-B1-1 (G4 helper):** reachability is the predicate `erasing_at IS NULL` written into each statement that reads or locks a profile, plus `reachable()` for a route with no lookup of its own (export). One extra lookup per write was avoided; the code search below is the completeness argument.
- **D-B1-2 (idle window):** an idle-marked profile keeps its identifiers until the next batch's step 1. In that window `lookup` (resolve) releases an erasing owner's identifiers itself before matching, so the contact resolves to a new profile, as G4 requires for API erasure.
- **D-B1-3:** the API erasure's audit action carries the flag: `profile.erase` or `profile.erase.suppress` (the audit row has no detail column; no identifier values).
- **D-B1-4:** step 6 increments the link's `revision`; step 7 also sets the member's `updated_at` (not `active_at`).
- **D-B1-5:** a prospect click on an erasing profile's link logs outcome `activity_profile_unreachable` (instead of `activity_failed`); the click is kept, no activity.
- **D-B1-6 (G12):** a DELETE waiting on a locked profile row ends at the pool's `lock_timeout` (2 s) as 503 `unavailable`, not `query_timeout`; nothing is applied and a retry succeeds (tested).
- **D-B1-7 (budget):** each erasure step and idle marking is `LIMIT remaining`; the history follow-up deletes entered rows of at most `remaining` enrollments (unbounded only by their stage count); the budget saturates at 0, so `Progress.rows ≤ 100` holds.
- **D-B1-8:** `erase_marked` refuses (503-class failure, batch rolled back) if a selected erasing profile made no progress, instead of looping.
- **D-B1-9:** export document: `format` = `attribution.profile-export.v1`, `exported_at`, `profile` (the usual projection), `suppressions` (with value), `enrollments` (+ `campaign_name`, `history` with cause and activity id), `activities`, `prospect_links` (id, ad, created_at). Filename `profile-{id}.json`.
- **D-B1-10:** the lifecycle test sets the tenant row directly (suspended v2; deleted v3 with name cleared and purge requested, per the table CHECK) rather than through the authority fixture; every route then refuses at the tenant lock.

### G4 code search (`attribution_profiles` in non-test `src/adapters`)
| Site | Disposition |
| --- | --- |
| `postgres.rs` `touch` UPDATE | runs only after the caller's reachable read/lock in the same transaction (all callers listed under G2) |
| `postgres.rs` `reachable` (2 statements) | `erasing_at IS NULL` |
| `postgres.rs` `projection()` | used by `profile_value` (predicate), `list` (predicate), segment profiles (predicate) |
| `postgres.rs` `lock_profile` (patch, tags) | predicate |
| `postgres.rs` `organization` (create/patch `organization_id`) | predicate → 400 `organization_invalid` |
| `postgres.rs` `lookup` | joins profiles; erasing owners are released and skipped (D-B1-2) |
| `postgres.rs` INSERT (resolve create) | new row |
| `postgres.rs` resolve owner lock | predicate |
| `postgres.rs` identifier-add / tag / patch UPDATEs | after `lock_profile` or the owner lock |
| `activities.rs` record (`SUPPRESSED` read), timeline scope | predicate |
| `enrollments.rs` enroll (`SUPPRESSED` read), patch (`EXISTS … erasing_at IS NULL`) | predicate |
| `outreach.rs` unsubscribe-link, prospect-link | predicate |
| `segments.rs` count head, profiles page | predicate |
| `reports.rs` segment CTE | predicate |
| `erasure.rs` | erasure itself (reads erasing state on purpose); export after `reachable` |
| `retention/prune.rs` purge | deleted tenant only |
Not profile reads (identifier- or row-based, allowed by G4/RA5): contactability (identifiers), activity and enrollment lists, analytics and flow without a segment, flow members (entered rows). Callers of `create` (enrollment insert): `enroll` (checked), `prospect_variant` ← prospect-link creation (checked), `advance` ← `record_core` (checked).

### Criterion → test mapping
| Criterion | Test (decisive assertion) |
| --- | --- |
| G1 config | `infra::config::tests::attribution_retention_config_requires_explicit_protocol_safe_horizons` (idle required, below activity refused, 365/10000 accepted) |
| G2 writers | `attribution_profile_retention_each_writer_sets_last_sign_of_life` (each yes-writer moves `active_at`; activity sets it to `occurred_at` and never back; reads, export, suppression leave it) |
| G3 route | `attribution_profile_erasure_route_access_flag_repeat_and_tokens` (keys and readers 403; bad flag 400; 404; 202 body; repeat 0 entries same `erasing_at`; entry reason `asked` actor user; audit rows; tokens kept only when suppressed; released token → `/u` not valid) |
| G4 | same test (404 on read, patch, tag put/delete, timeline, export, enrollment create and patch, activity, unsubscribe and prospect links, profile page; list excludes; resolve → new suppressed profile; erasing organization → 400 `organization_invalid`; click → no activity, click kept) |
| G5/G6 | `attribution_profile_retention_erasure_completes_across_batches` (≥2 batches, each ≤100 rows; invariant for reachable profiles after every batch; no reference left; entry, link (profile NULL, rev 2) and 150 members (org NULL, rev 2) stay; other enrollments untouched) |
| G7/G8 exact | `retention::cutoff_tests::attribution_profile_retention_exact_activity_history_and_idle_cutoffs` (1 µs either side for idle, activity, history; entered rows follow history; current stage stays; `profile.erase.idle` by `service`; budget charge 5) |
| G9 | `attribution_profile_export_content_headers_bound_and_access` (headers; content incl. history and suppression; no token/code/key/actor; audit; 10,001 activities → 400; 9,000 × 500 B → 400 by bytes; 7,500 × 500 B → 200, measured; erasing and absent 404); keys/readers 403 in the G3 test |
| G10 | `attribution_profile_lifecycle_every_crm_route_refused_then_purged` (all 40 API routes as user and as an all-scope key, 8 pages, suspended and deleted → 403; `POST /u/{token}` → 503 "Not recorded"; no row written; every CRM table purged); `attribution_profile_lifecycle_purge_lists_every_company_table` (static) |
| G11 | `attribution_profile_retention_erasure_races_every_writer_and_maintenance` (4 rounds, DELETE at positions 0–3 among resolve, activity, enrollment create, enrollment patch, member create, maintenance batch; outcomes success/404/`organization_invalid`/`stale_revision`; nothing attached after `erasing_at`; all references gone; resolve after → new id; invariant); `attribution_profile_retention_competing_claimants_take_a_tenant_once` |
| G12 | `attribution_profile_retention_interrupted_batch_rolls_back_and_poison_tenant_isolated` (late DELETE → 503, nothing applied, retry 202; held row → batch Err and rolled back while the other tenant's erasure completes concurrently; resumes after release) |
Not proved by these tests: `maintenance_failure_at` recording on a failed batch is the existing `iteration` path (unchanged; its existing tests cover it); the browser journeys were not rerun in B1 (pages code unchanged; B3 runs them).

### Measurements (`logs/p06-plans-b1.{sql,txt}`, p05 volume database, B1 indexes applied there)
- G7 idle marking: 100 eligible 1.4 ms via `attribution_profiles_idle`; none eligible 0.01 ms. G6 work list 0.01 ms via `attribution_profiles_erasing`.
- G6 steps for the profile with most activities (10 activities, 3 enrollments, 9 history rows): every step ≤ 1.9 ms by index (entered by PK, history by `attribution_stage_changes_enrollment`, enrollments by `attribution_enrollments_profile` with FK checks 1.9 ms, activities by timeline); profile row with six FK checks 0.27 ms. Tokens and links tables are empty in this database (plans on empty tables).
- G8 history: 100 eligible 0.15 ms; none eligible 0.26 ms via `attribution_stage_changes_time`; entered follow-up for 100 enrollments 42 ms cold (index paths).
- G9 export worst case inside the bound (7,500 activities × 500 property bytes): 6.2 MB document, 0.23–0.31 s end to end in the test.

### Commands and results (B1)
- `cargo fmt`; `cargo clippy --locked --offline --all-targets -- -D warnings`: clean.
- Focused: `cargo test --locked --offline --lib -- attribution_profile attribution_activit attribution_enrollment attribution_segment attribution_unsubscribe attribution_prospect attribution_retention attribution_crm attribution_campaign_flow attribution_suppress attribution_contactab --nocapture` → 108 passed, 1 ignored (`logs/p06-b1-focused.txt`).
- Full: `cargo test --locked --offline` → 224 passed, 4 ignored (browser journeys) (`logs/p06-b1-full-suite.txt`).
- Foundation gate `scripts/verify.sh foundation` → pass (`logs/p06-b1-foundation.txt`); contract tests 19 OK and boundary pass (`logs/p06-b1-contract-boundary.txt`).
- Environment: `CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false SQLX_OFFLINE=true ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`; PostgreSQL 18.7, Rust 1.95.0, macOS.
- B1 implemented and verified (above). Frozen: base `8e73f7f0`, digest `f7a45d12c9186ce3e980c0cffdd6b715c900533fc524fd74285cb243c4a8353c`, exclusion `plan/flexible-tracking-crm/phases`. Manifest `logs/FTC-P06-B1-R1.evidence.json` (5 PASS, validated). Batch review FTC-P06-B1-R1 requested.

### Correction for FTC-P06-B1-R1
- **F1 (fixed):** `erase` and `export` set the 2 s statement deadline (`segments::deadline`) right after `p.begin`, and their own statements map expiry through `segments::timed` → 503 `query_timeout` (the shared helpers `add_suppression`/`release`/`profile_value` still map to `unavailable`). Test: `attribution_profile_export_content_headers_bound_and_access` now holds an ACCESS EXCLUSIVE lock on activities and asserts 503 `query_timeout` in under 3.5 s.
- **S1 (adopted):** `enrollments::create` touches only when no activity made the enrollment; an activity-made enrollment counts at the activity's time, recorded by `record_core`. Test: `attribution_profile_retention_each_writer_sets_last_sign_of_life` (back-dated activity creating an enrollment leaves `active_at` at the activity's time).
- **S2 (adopted):** `erase_marked` runs the row deletion as the last step without reporting pending; the loop then asks whether another erasing profile waits. The no-progress guard is kept.
- Checks: clippy and fmt clean; `attribution_profile_` + `attribution_retention` 16 passed; full suite 224 passed, 4 ignored (`logs/p06-b1-r2-full-suite.txt`). Contract, boundary, foundation and plan evidence are carried from R1 (no contract, migration, or SQL text of the measured statements changed).
- Frozen: digest `9e515d204d5c5800823d8b2539d7b6fb82abd5b7fdbd63755bf0fd48ce964ab6`; manifest `logs/FTC-P06-B1-R2.evidence.json`. Recheck FTC-P06-B1-R2 requested.
- **B1 accepted in phase** (root, 2026-12-09): B's PASS FTC-P06-B1-R2 for digest `9e515d204d5c5800823d8b2539d7b6fb82abd5b7fdbd63755bf0fd48ce964ab6`, recomputed by root; manifest revalidated (5 PASS); coordination r15 unchanged; no open finding. Not integrated or committed. Next: B2 (06B).

## Implementation B2 (06B) — documents, contract, log scan

Root/A, 2026-12-09. Coordination r16 checked; no notice targets p06 beyond FTC-N001–N004 (acknowledged).

Changed files (B2 delta on top of the accepted B1 artifact `9e515d20…`):
- `services/attribution/README.md`: intro names `/v1/segments`, `/v1/activity-analytics`, `/v1/campaigns/{id}/flow`, the erase/export routes and links the new guide; key scopes list adds `profiles:read`, `profiles:write`, `activities:write`, `definitions:write`; suppression paragraph points to erasure; new section "Retention, erasure and export" (sign-of-life list, startup refusal idle < activities, erase semantics and repeat, where identifiers remain, export bounds/omissions, 2 s deadline, focused test prefixes). Config table already named both retention keys (B1).
- `services/attribution/CUSTOMER-RECORDS.md` (new guide beside WEBSITE.md/REPORTING.md): model; records-not-sends statement; `activity_key` retries; contactability; unsubscribe links with the two header values; prospect links and scanner rule 1; rule language; stages and how the flow counts; retention/erasure summary.
- `services/attribution/REPORTING.md`: discloses FTC-P05-B2-S1 (pages read the first 100 stores/ads/segments; a variant URL still works; use the API beyond).
- `services/attribution/operations.md`: new section "Personal data in customer records" (what is personal data; an erased contact's identifier remains only in do-not-contact entries and the unsubscribe token of a suppressed address, plus backups taken earlier, with restore guidance; logs carry no identifier/name/tag/attribute/property, with the test name).
- `contract/attribution.openapi.json`: erase and export descriptions state the 2 s deadline (503 `query_timeout`, lock wait 503 `unavailable`, retry-safe); export `Cache-Control` uses `{"const":"no-store"}` like the other routes. **The file is re-serialized as canonical `json.dumps(indent=2, ensure_ascii=False)`, the same form as HEAD `8e73f7f0`** (p01–p05 had added compact sections); the large line diff is formatting only, no other semantic change.
- `contract/examples/profile-erasure.json`, `profile-export.json`, `crm-key-scopes.json` (new).
- `contract/test_contracts.py`: examples validated against `ProfileErasure`/`ProfileExport`; new `test_attribution_contract_crm_key_scopes_each_permit_one_route_and_deny_another` (one permitted route and one denial per CRM scope, scopes in the `KeyScope` enum, session-only routes accept no key, the 403 body validates as `Error` with code `forbidden`); new `test_attribution_contract_profile_erasure_and_export_are_bounded_and_admin_only`.
- `src/adapters/crm/erasure_tests.rs`: new `attribution_profiles_logging_carries_no_identifier_attribute_or_property` (own child process via `in_log_fixture_process`, DEBUG subscriber; resolve, conflict, tag, activity type with a string property, activity and key conflict, funnel activity, contactability, segment on the attribute + count, unsubscribe token + one-click POST, prospect link + click, export, erase with flag, org erase, maintenance; asserts the run is captured (`profile_erase`, `profile_export`, `prospect_click`) and that none of the email, its local part/domain, org domain, phone digits, name, attribute, property or tag appears); export and erase tests now check real responses against the contract schemas (`conforms`, nested items and history rows included).

Decisions:
- D-B2-1: scope cases are an example file checked against the contract; the runtime denial path for each scope is already exercised by earlier phases' route tests (exact-scope `Authorized::require`, write does not imply read).
- D-B2-2: the log-scan expected-label list omits `retention`: that label comes from the worker loop, and the test drives `batch` directly (as B1 tests do).

Criterion → evidence:
| 06B item | Evidence |
| --- | --- |
| 1 README routes/scopes/keys/startup validation | README diff; keys verified against `src/infra/config.rs` (both required, idle ≥ activities refused) |
| 2 guide | `CUSTOMER-RECORDS.md`; claims checked against code (`activity_key` required, 201/200 via `created()`) |
| 3 contract + tests | `scripts/check-contracts.sh` 21 OK; Rust `conforms` on real erase/export |
| 4 operations + log scan | operations.md section; `attribution_profiles_logging_` PASS |

Checks (logs in `logs/`):
- `p06-b2-focused.txt`: `cargo test --locked --offline --lib attribution_profile` 29 passed, 1 ignored (browser); `attribution_suppressions_` 2 passed; `attribution_unsubscribe_` 6 passed.
- `p06-b2-contract-boundary.txt`: check-contracts 21 OK; boundary passed; clippy `--all-targets -D warnings` clean; fmt clean.
- Full suite deferred to 06C (final gate) per plan.
- **B2 frozen** (root): base `8e73f7f0`, digest `77a2ab0bde30f3d365f9b9ebe73f46a23602267e2d56cde2e2aab443b34d19a4`, exclude `plan/flexible-tracking-crm/phases`; manifest `logs/FTC-P06-B2-R1.evidence.json`. Batch review FTC-P06-B2-R1 requested from B.
- **Correction for FTC-P06-B2-R1** (root/A): B returned PASS at `77a2ab0b…` with optional S1/S2; both adopted. S1: the log run also calls `GET /v1/profiles?identifier_kind=email&identifier=<the marker email>` (asserting it finds the person) and asserts the boundary's `request completed` line is captured. S2: CUSTOMER-RECORDS.md lists signs of life exactly (and what is not one) and says a `links:manage` user or a `profiles:write` key sets stages by PATCH. Checks: `logs/p06-b2-r2-focused.txt` (`attribution_profile` 29 passed/1 ignored incl. the log scan; clippy, fmt clean); contract and boundary carried (files unchanged). Refrozen: digest `eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`; manifest `logs/FTC-P06-B2-R2.evidence.json`. Recheck FTC-P06-B2-R2 requested.
- **Reviewer substitution** (2026-12-09): B (`a6917b1357a22aaae`, Fable/medium) stopped with a usage-limit error (HTTP 429, resets Dec 14 21:00 Europe/Berlin) before completing recheck FTC-P06-B2-R2. The user authorized a fresh independent reviewer **B′ at Opus 5.5 / xhigh** (AskUserQuestion answer: "fresh independent opus5.5/xhigh"). B′ takes over B's role and records (REVIEW.md, notes, findings) for B2-R2 and the 06C final integration review; B's R1 PASS (digest `77a2ab0b…`) stands as recorded.

- **B2 accepted in phase** (root, 2026-12-09): B′ (Opus 5.5/xhigh substitute) PASS FTC-P06-B2-R2b for digest `eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`, recomputed by root; manifest `FTC-P06-B2-R2.evidence.json` revalidated (3 PASS); coordination r16 unchanged. A Fable-attributed FTC-P06-B2-R2 PASS entry (16:12) also exists in B's records, written before its reply was lost to the 429; acceptance relies on R2b. Optional FTC-P06-B2-S3 (span events in the log-scan subscriber) and S4 (operations.md "every path" overstates the run) are taken into 06C as a correction delta, reviewed in the final integration review. Not committed.

## 06C final gate (in progress)

- `scripts/verify.sh` (full: fmt, sqlx prepare --check, clippy, boundary, `cargo test` 225 passed / 4 ignored, contracts, then each browser prefix under the network guard: setup, checkout handoff, dashboard, profiles — 1 passed each) → **exit 0**, `logs/p06-c-verify-full.txt`. Run on the B2-R2 tree (digest `eba405ca…`). Env: strip flags, SQLX_OFFLINE, ATTRIBUTION_TEST_ADMIN_URL, venv Python with toml shim, scratch Playwright module and Chromium.
- Docker is not installed on this host: the image build and `container-smoke.py` (attribution CI workflow) cannot run here — **not run**.
- `python3 scripts/extracted-build.py` (copy with no parent files; runs verify in the copy) → **exit 0, "standalone service copy passed"**, `logs/p06-c-extracted-build.txt`.
- Root `./scripts/check.sh` → **incomplete**, `logs/p06-c-root-check.txt` (8135 lines, last write 20:32). The external SSD disconnected while the "Stack budget" gate was running; the attribution gates that come after it (extracted service and contracts, attribution browser integration, attribution production image) were not reached by this run. Results of the gates it did reach:
  - Passed: runner coverage, plugin tests, plugin package, CSS, deployment, knowledge, doop, formatting, whitespace, transport/workflow/integration boundaries and docs, workflow evidence, fetch, offline compilation, Clippy, migrations, SQLx metadata, compile tests, query statistics, conformance registration, ignored browser fixture producers (11 passed).
  - Failed, **environment, unrelated to this plan** (Openbot source unchanged: `git status` shows no `src/` change outside `services/attribution`): "Frontend protocols" 5 of 17 Node tests and "Browser protocols using native markup" 15 of 15, all `ERR_MODULE_NOT_FOUND: '@playwright/test'` (the worktree has no `node_modules`). The database-backed suite ran 5870 passed, 8 failed, 39 ignored; the 8 failures are all Openbot `cloudroom_*` local-agent tests that need the Node peer ("Node wire proof failed: ERR_MODULE_NOT_FOUND", "build the counted Node e2e peer before Rust tests").
  - Not completed: Stack budget (Openbot crate; interrupted by the disconnect).
- Docker is unavailable on this host: the attribution image build and `container-smoke.py` were not run.
- **Not claimed:** full verification. Outstanding to finish 06C: install root Node dependencies (`npm ci` at the repository root) and rerun `./scripts/check.sh` with the SSD attached, or at least its Stack budget gate and the three attribution gates; run the image and container checks on a host with Docker (or rely on CI).
- **Checkpoint (2026-12-09, user asked to stop here):** S3/S4 are not adopted and the final integration review has not started.
- **Digest at checkpoint:** `b8978640a6564bd56cb33412b3b490090ff1676c2c9b90e6d7db6270373d7195`. It differs from the accepted B2 digest `eba405ca…` only by the COORDINATION.md r17 status update, which lies outside the snapshot exclusion. Proof: with the r16 text temporarily restored, the snapshot gave exactly `eba405ca…`; r17 was then restored byte-identical (checked with `cmp`). Root and attribution `src/lib.rs`/`main.rs` have newer mtimes from the gate builds, but their content is unchanged (no `git status` entry).

### Resumed 06C completion (2026-12-13, `implement-neon-reviewed-2-4`)
- **Session transfer & authorizations:** Resumed in Antigravity conversation `ab46be1f-6121-442e-9021-33f1fce49a7a` under `implement-neon-reviewed-2-4`. Root runs **Gemini 4 Neon (Medium)** (skill requests Gemini 4 Neon (High); `invoke_subagent` `Model: "inherit"` inherits root's model). User explicitly authorized **Gemini 4 Neon (Medium)** for both Author (root) and the fresh independent Reviewer subagent (B). Antigravity host-default auto-compaction disclosed (no 75% override). Coordination checked at r17 (immutable extract `logs/FTC-P06-B3-R1.coordination.md`, sha256 `aea71d4e…`); no new notices beyond FTC-N001–N004.
- **S3 & S4 adopted:**
  - **FTC-P06-B2-S3:** `services/attribution/src/adapters/crm/erasure_tests.rs` (`logging_run`) adds `.with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)` to the test subscriber, asserts `"attribution_request"` is captured alongside `"request completed"` and the adapter labels, and updates the comment to "The one API route".
  - **FTC-P06-B2-S4:** `services/attribution/operations.md` ("Personal data in customer records") and `logging_run`'s doc comment now state that `attribution_profiles_logging_` runs a representative set of customer-record paths (listing them) rather than "every customer-record path".
- **Checks on frozen 06C tree (`482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, base `8e73f7f0`, exclusion `plan/flexible-tracking-crm/phases`):**
  - S3/S4 focused (`logs/p06-c-s3s4-focused.txt`): `cargo fmt --all -- --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline --lib attribution_profiles_logging_ -- --nocapture` → **PASS** (1 passed, 0 failed).
  - Full service gate (`logs/p06-c-verify-full-r2.txt`): `scripts/verify.py full` (migrations, `sqlx prepare --check`, fmt, check, clippy, boundary + 13 tests, 225 passed / 4 ignored Rust tests under network isolation, 21 contract tests, 10 JS/MJS syntax checks, 4 Chromium browser journeys under network isolation: setup, checkout handoff, dashboard, profiles — 1 passed each) → **PASS** (exit 0).
  - Extracted standalone copy (`logs/p06-c-extracted-build-r2.txt`): `python3 scripts/extracted-build.py` → **PASS** (`standalone service copy passed`, exit 0).
  - Root attribution gates (`logs/p06-c-root-attribution-gates.txt`): root `npm ci` installed; migrations on fresh owned DB, `cargo fmt --all -- --check`, `git diff HEAD --check`, `scripts/check-integration-docs.py` (3 link sets, 264 startup reset notices, config & CI inventory PASS), `check_attribution_browser` (`attribution_setup_browser_` 1 PASS, `attribution_checkout_handoff_browser_` 1 PASS, OpenBot `attribution_sso_browser_` 1 PASS with 8 SSO checks), OpenBot `RUST_MIN_STACK=2097152 cargo test --locked --offline --lib attribution_` (27 passed, 0 failed, 1 ignored) → **PASS**.
  - **NOT EXERCISED (unavailable / unrelated):**
    - Docker-dependent checks (`docker build services/attribution`, `container-smoke.py`, `scripts/attribution/topology.py`): Docker is not installed on this host (CI-only).
    - Unrelated OpenBot root `check.sh` gates (full OpenBot `Stack budget`, root `Frontend protocols` / `Browser protocols` needing root Playwright 1.55.1 Chromium v1193, and 8 `cloudroom_*` tests needing the unbuilt Node e2e peer): OpenBot `src/` is completely unchanged by this plan (`git status --short src/` is empty).
- **Frozen for final integration review (FTC-P06-B3-R1):** base `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, exclusion `plan/flexible-tracking-crm/phases`, manifest `logs/FTC-P06-B3-R1.evidence.json`. Final integration review FTC-P06-B3-R1 requested from fresh independent Reviewer (B, Gemini 4 Neon (Medium), conversation `d759960a-a1e1-43cd-aeb2-0f4ed1cdf0fa`).
- **p06 accepted in phase (2026-12-13, root):** B (`d759960a-a1e1-43cd-aeb2-0f4ed1cdf0fa`, Gemini 4 Neon (Medium)) returned **PASS** (`FTC-P06-B3-R1`) for digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, recomputed by root; manifest `logs/FTC-P06-B3-R1.evidence.json` revalidated (`PASS: 4, FAIL: 0, NOT EXERCISED: 2`); coordination r17 unchanged during review, then updated to r18 marking p06 accepted in phase. `FTC-P06-B2-S3` and `FTC-P06-B2-S4` verified adopted and closed; no open findings. Reviewer subagent stopped. Docker-only (`docker build`, `container-smoke.py`, `topology.py`, `check_attribution_image`) and Linux-only (`test-network-isolation-scope.py`) checks remain CI-only; unrelated OpenBot root `check.sh` gates were not re-run (OpenBot `src/` unchanged). Not committed or integrated.
