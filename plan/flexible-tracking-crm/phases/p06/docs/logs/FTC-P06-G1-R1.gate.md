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

## Architecture gate B1 (decision revision r1)

### G1 — Schema and configuration
- `attribution_profiles` gains:
  - `erasing_at timestamptz` — NULL while reachable; set once, never cleared (G3, G7);
  - `active_at timestamptz NOT NULL DEFAULT clock_timestamp()` — the profile's last sign of life (G2).
- Indexes:
  - `attribution_profiles_erasing (company_id, erasing_at, id) WHERE erasing_at IS NOT NULL` — erasure work list;
  - `attribution_profiles_idle (company_id, active_at, id) WHERE erasing_at IS NULL` — idle detection;
  - `attribution_stage_changes_time (company_id, changed_at)` — history pruning. Measured (`logs/p06-plans-prune-r0.txt`, p05 volume database): with existing indexes, "nothing eligible" history pruning skip-scans every campaign (101 index searches, 97 ms) and grows with the campaign count. Activity pruning uses the existing `attribution_activities_store_time` by skip scan over stores (1.5–39 ms); no new activity index.
- Config: required `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` (1–10000), startup refuses a value below `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`; `RetentionPolicy.profiles_idle`. Set in every launcher of FTC-N001 (`test_support.rs`, `infra/config.rs` tests, `browser-sso.py`, `container-smoke.py`, `config.env.example`, `README.md`, `scripts/attribution/topology.py`) and in `deploy/` examples if they list the activity key.

### G2 — `active_at`: what keeps a profile alive
- Set to `clock_timestamp()` in the same statement wherever `updated_at` is set today (profile patch, identifier added by resolve, tag change) and at creation (default).
- Activity record (API and the prospect-click `link.clicked` writer): `active_at = greatest(active_at, occurred_at)` in the same transaction.
- Enrollment create and manual stage change (user or merchant): `clock_timestamp()`. Service stops (`stop_profiles`, `stop_domains`) do not count: a suppression is not a sign of life.
- Idle: `active_at < transaction_timestamp() - idle days` (strict, like every other cutoff). Since idle ≥ activity retention and an activity's `occurred_at` is no older than activity retention when written, an idle profile's activities are all already past their own lifetime.

### G3 — `DELETE /v1/profiles/{id}` (erasure request)
- Users with `integrations:manage` only (`require(p, ManageIntegrations, None)`): keys are 403.
- Query flag `suppress_identifiers=true|false` (default false); anything else 400.
- One transaction under the tenant lock and the 2 s deadline:
  1. lock the profile `FOR UPDATE`; absent → 404; already erasing → **202 unchanged** (the flag is ignored: a repeat or lost-response retry has no further effect);
  2. if the flag is set: insert one exact suppression entry per identifier (reason `asked`, actor the user), `ON CONFLICT DO NOTHING`;
  3. **release identifiers** (shared helper, also used by G6): delete the profile's unsubscribe tokens whose `(store, kind, value)` is not suppressed (exact entry, or a domain entry for an email) — found from the identifiers before they go; then delete its identifiers (≤ 32) and tags (≤ 64);
  4. set `erasing_at = clock_timestamp()`; write an audit row (profile id, flag; no identifier values);
  5. set the tenant's `maintenance_due_at = clock_timestamp()` so erasure starts on the next pass.
- Response 202 `{"id", "store_id", "state": "erasing", "erasing_at"}`.
- Bounded: ≤ 32 identifiers, ≤ 64 tags, ≤ 32 suppression inserts.

### G4 — Unreachable at once
A profile with `erasing_at` set is treated as absent by every route that names it and by every profile list:
- not found (404): profile read, patch, tag put/delete, timeline, export, activity record by `profile_id`, enrollment create, unsubscribe-link and prospect-link creation, the pages;
- excluded: profile list, segment profiles and count, the segment CTE of analytics and flow, contactability (its identifiers are already gone);
- resolve: its identifiers are released at once, so a later resolve with the same identifiers creates a new profile;
- a prospect click on one of its links records only the anonymous click (no `link.clicked` activity).

Each reader gains `AND p.erasing_at IS NULL` (or the projection's equivalent). Store-wide lists and aggregates that do not read profiles (activity list, enrollment list, activity analytics without a segment, flow without a segment) still include its activities and enrollments until maintenance removes them — normally within seconds (G5 cadence). REPORTING and the contract say so.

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

Suppression entries stay. A batch interrupted at any point rolls back as a whole; the profile stays erasing and unreachable, and N002's invariant holds between batches because steps 2–4 remove an enrollment's entered rows before its history and its history before the enrollment.

### G7 — Idle marking
`UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE id IN (SELECT id … WHERE company_id=$1 AND erasing_at IS NULL AND active_at < transaction_timestamp()-make_interval(days=>$idle) ORDER BY active_at,id LIMIT $remaining FOR UPDATE)`, charged to the budget, through the idle index. Marked profiles are then erased by G6 like an API erasure (identifiers and tokens released in step 1). No audit row (no actor); the count is in the maintenance log line.

### G8 — Activity and history pruning (in `retained`)
- Activities: `occurred_at < transaction_timestamp() - activities days`.
- History: `changed_at < transaction_timestamp() - activities days` (FTC-N001: history follows the activity lifetime). The delete returns the affected enrollment ids; a second statement in the same transaction deletes each affected enrollment's entered rows whose stage is no longer a `to_stage` among its retained history (FTC-N002). Enrollment rows and current stages are untouched, so an old cohort's flow shrinks as its history expires.
- Two statements because a data-modifying CTE's deletions are invisible to its outer statement.

### G9 — `GET /v1/profiles/{id}/export`
- Users with `integrations:manage` only; keys 403; erasing or absent → 404.
- One transaction under the tenant lock and 2 s deadline reads: the profile (projection), identifiers, tags, the suppression entries that match its identifiers, enrollments (with campaign name) and their retained history, activities, and its prospect links (id, ad, created_at; no token or secret).
- Bound: at most 10,000 activities and 10,000 history rows (`MAX_EXPORT_ROWS`), counted first; more → 400 `export_too_large` before any body.
- The document is assembled after commit and streamed as `application/json` with `Content-Disposition: attachment` and `Cache-Control: no-store`. An audit row records the export (profile id; no values).

### G10 — Lifecycle and purge completeness
- The two new routes use the existing `p.begin` path, so a suspended or deleted company is refused like every CRM route; tests cover every route added by phases 01–06 (including `POST /u/{token}` under a suspended company, FTC-N003 r2).
- Purge: a static test lists every table with a `company_id` column from `information_schema` and requires it in `FINANCIAL ∪ OTHER` (or `attribution_tenants`); a dynamic test fills every CRM table for a company, deletes the company, runs batches until purged, and finds no row of it in any of those tables.

### G11 — Concurrency (competing claimants)
- All CRM writes and maintenance take the tenant row lock, so DELETE, resolve, activity record, enrollment create and a maintenance batch for one tenant are serialized; the protocol's correctness is the order of their effects.
- Test: DELETE races, via `join_all`, with resolve (same identifiers), activity record, and enrollment create for the same profile, and with a maintenance batch. Asserted after maintenance completes: no row references the profile; every competitor either succeeded before the erasure (its rows were then erased) or got 404; no row was attached to the profile after `erasing_at`; a resolve after DELETE yields a new profile id; N002 invariant holds.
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
