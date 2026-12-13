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
