# FTC p03 — Stages and enrollments (TASK)

- Phase ID: `p03` (plan `flexible-tracking-crm`, ID prefix `FTC-P03`)
- Workflow: `implement-opus-reviewed-2_4`
- Record root: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/phases/p03/docs`
- Root/A: this session (Opus 5.5 / xhigh, confirmed by the user 2026-12-08; root is author)
- B: Fable / medium, agent ID a6917b1357a22aaae (continued)
- Worktree/branch: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, `resume-interrupted-task`; starting commit
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (no commits since)
- Prerequisites: p01 accepted (digest `9bb2802c…349a`), p02 accepted 2026-12-09 (digest
  `bcbbcbf3ccd35cc47acbb0e0f73db23a7c6af6a8a91b01acbdc3f10f38f8cee6`). The p03 diff is relative to the p02 accepted
  file list `../../p02/docs/logs/FTC-P02-B1-R1.snapshot.txt`.
- Snapshot exclusion (adopts FTC-P02-B1-S1): `plan/flexible-tracking-crm/phases` (all phase records, none deliverable).
- Coordination: revision 6 (p03 issued FTC-N002 r1 to p05/p06; revision 5 checked at start, S4); FTC-I001..I003 r1 apply; FTC-N001 r2 targets p06 only.
- Carried: FTC-P02-B1-S2 (service README: the timeline also filters `suppressed_at_write`).
- Context: default auto-compaction (user choice).

## Original requirements

`plan/flexible-tracking-crm/03-stages-and-enrollments.md` (03A, 03B), `plan/flexible-tracking-crm/README.md` (access table:
`profiles:write` enrolls and sets stage; `definitions:write` declares campaign stage lists), `AGENTS.md`,
`services/attribution/AGENTS.md`.

## Batches

One review batch B1 = 03A + 03B. One architecture gate (schema, stage-move protocol inside the activity transaction,
suppression stopping in-transaction and by the maintenance worker, history chain).

## Architecture gate (decision revision r1)

### G1 — Serialization basis
Every tenant write already runs in one transaction that first takes `attribution_tenants … FOR UPDATE`
(`Authorized::begin` → `lock_tenant`; the maintenance `batch` takes the same row). So all writes for one company —
activity records, stage-list changes, enrollments, manual stage changes, suppressions and maintenance — are serialized.
Stage decisions additionally lock the enrollment row (`SELECT … FOR UPDATE`) as 03B.3 requires, so the protocol stays
correct if the tenant lock is ever narrowed. Every stage change compares the locked row's old stage with the new one
and writes history only when they differ (03B.7); no decision uses an upsert's affected-row count.

### G2 — Schema (the single migration, edited in place; database reset, no backfill)
- `attribution_campaigns` gains `stages text[] NOT NULL DEFAULT '{}'` and `final_stages text[] NOT NULL DEFAULT '{}'`,
  with CHECKs: `cardinality(stages) <= 32`, `final_stages <@ stages`, `NOT ('stopped' = ANY(stages))`. Token pattern
  `^[a-z][a-z0-9_]{0,63}$`, distinctness, and ≤32 are validated in the application (precise error codes).
- `attribution_enrollments`: `id`, `company_id`, `store_id`, `campaign_id`, `profile_id`, `ad_id NULL`, `stage text NULL`,
  `stage_changed_at timestamptz NOT NULL`, `entered_at timestamptz NOT NULL DEFAULT clock_timestamp()`,
  `revision bigint NOT NULL DEFAULT 1`, `actor_kind`/`actor_id` (who enrolled; `actor_kind` user/merchant, or `service`
  for implicit enrollment by an activity — it then carries the activity's actor). FKs: campaign `(company,store,campaign)`,
  profile `(company,store,profile)`, ad `(company,store,campaign,ad)` → `attribution_ads(company_id,store_id,campaign_id,id)`
  (the p02 unique key, so a variant provably belongs to the campaign). `UNIQUE(company_id,store_id,campaign_id,profile_id)`,
  `UNIQUE(company_id,store_id,id)`. Indexes: `(company_id,store_id,profile_id)` (suppression and implicit lookups),
  `(company_id,store_id,entered_at DESC,id DESC)` (store list).
- `attribution_enrollment_stage_changes`: `seq bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY` (total order within a
  transaction, where `clock_timestamp()` may tie), `company_id`, `store_id`, `enrollment_id`, `campaign_id`, `profile_id`,
  `from_stage NULL`, `to_stage NULL`, `changed_at DEFAULT clock_timestamp()`, `cause` ∈ {`enrollment`,`activity`,`manual`,
  `suppression`}, `activity_id NULL`, `actor_kind NULL`, `actor_id NULL`. CHECKs: `activity` ⇒ activity_id set;
  `manual`/`enrollment` ⇒ actor set; `suppression` ⇒ neither. FK to the enrollment `(company,store,id)`. `activity_id` has
  **no FK**: activities are pruned by retention independently (p06) while history keeps its row. Indexes:
  `(company_id,store_id,campaign_id,changed_at)` (05 campaign flow, as planned) and `(company_id,store_id,enrollment_id,seq)`
  (chain reads and the `entered_stage` filter).
- `attribution_suppressions` gains `stop_pending boolean NOT NULL DEFAULT false` (domain entries awaiting maintenance),
  with a partial index `(company_id) WHERE stop_pending`.
- Purge order (`prune.rs`): stage changes, then enrollments, before activities/ads/campaigns/profiles.

### G3 — Access and routes (natural retry; no management receipts)
| Route | User permission | Key scope |
| --- | --- | --- |
| `GET /v1/campaigns/{id}/stages` | `read` | `definitions:write` |
| `PUT /v1/campaigns/{id}/stages` `{stages, final_stages}` | `links:manage` | `definitions:write` |
| `POST /v1/enrollments` | `links:manage` | `profiles:write` |
| `GET /v1/enrollments`, `GET /v1/enrollments/{id}`, `GET /v1/enrollments/{id}/history` | `read` | `profiles:read` |
| `PATCH /v1/enrollments/{id}` `{revision, stage}` | `links:manage` | `profiles:write` |

Stage lists get their own route so stage changes need `definitions:write`, not the catalog's campaign scope, and stay
outside the catalog's receipt-based `manage` path. `PUT` is a whole replacement and naturally idempotent; it carries no
revision (competing PUTs are serialized, last writer wins). Audit actions: `campaign.stages`, `enrollment.stage` (manual).
Another store's campaign, enrollment or ad → 404 on its own route; in a body → 400 `campaign_invalid`/`ad_invalid`;
another store's profile → 404 (as in p02). Lists need a store (key's own, or a user's `store_id`, else `store_required`).

### G4 — Stage list changes (03A.1–2)
Validation: ≤32 distinct tokens (`stages_invalid`), `stopped` declared → `stage_reserved`, `final_stages` not a subset
→ `stages_invalid`. Appending, reordering and toggling finality are allowed. A stage dropped from the list while any
enrollment of the campaign currently holds it → 409 `stage_in_use` (EXISTS under the tenant lock). History rows may name
removed stages; they are text, not references.

### G5 — Enrollment creation and variants (03A.3–5)
- Body: `store_id?`, `campaign_id`, `profile_id`, and at most one of `ad_id` (named variant) or `assign_variant: true`;
  both → 400 `variant_invalid`; neither → no variant.
- Idempotent on (campaign, profile): an existing enrollment is returned unchanged with 200, whatever the body asks;
  otherwise 201. `INSERT … ON CONFLICT DO NOTHING RETURNING`, then read; competing enrollments are serialized anyway.
- Named ad must belong to the campaign and be enabled, else 400 `ad_invalid`.
- Assignment: the campaign's enabled ads ordered by id; index `pick(len, r) = r mod len` with `r` = 128 random bits
  (`Uuid::new_v4().as_u128()`, OS randomness; bias ≤ len/2¹²⁸). No enabled ad → no variant. Frozen: stored once.
- Suppressed profile (p01 `SUPPRESSED` expression, identical to contactability) → created at `stopped`; otherwise at
  no stage. `stage_changed_at` = creation time.
- Creation writes one history row `cause=enrollment` (`from` null, `to` the initial stage, null or `stopped`), with
  actor. Every enrollment's first history row is its creation.

### G6 — Movement by activity (03B.1–3, 5)
In `record_core`, only for a newly inserted activity (a replay returns before this point), when the activity names a
campaign and its type has a stage present in that campaign's `stages`:
1. Lock the enrollment `(campaign, profile)` FOR UPDATE; if absent, create it (no variant, actor `service`, at
   `stopped` when the profile is suppressed, else no stage) with its `enrollment` history row.
2. Move only if: current stage is not final (`stopped` or in `final_stages`) **and** (current is null **or**
   `array_position(stages,new) > array_position(stages,current)`). A current stage no longer in the list is treated as
   position 0 (any declared stage is forward). Activities never set `stopped` (it cannot be declared, so no type stage
   can match it).
3. On a move: update stage, `stage_changed_at`, `revision+1`; write one history row `cause=activity` with the activity id.
Movement is decided by list position only, never by `occurred_at`: "a late-arriving older activity" leaves the stage
unchanged because it carries an earlier-or-equal position; one carrying a later stage moves forward like any other (the
plan's competing check: the result is the latest in list order regardless of arrival order). A type whose stage is not
in the list, or an activity with no campaign, has no stage effect.

### G7 — Manual change (03B.4)
`PATCH {revision, stage}`: `stage` is a declared stage, `stopped`, or null; anything else → 400 `stage_invalid`. Locks
the row; stale revision → 409 `stale_revision`. Equal to the current stage → 200 unchanged (no revision bump, no history,
no audit). Otherwise any direction, out of final stages too: update, revision+1, history `cause=manual` with actor, audit
`enrollment.stage`.

### G8 — Do-not-contact stops enrollments (03B.6)
- In the `suppress` transaction, only when the entry is newly inserted: enrollments of profiles holding an identifier that
  equals the entry exactly (`kind`, `value`; this includes a `domain` identifier for a domain entry) and not in a final
  stage → `stopped`, revision+1, one history row each (`cause=suppression`), using `UPDATE … FROM (SELECT … FOR UPDATE)`
  returning the old stage.
- A `domain` entry also matches email identifiers in that domain, possibly many: it is inserted with `stop_pending=true`
  and sets the tenant's `maintenance_due_at` to now. The maintenance `batch` (active companies, before pruning, sharing
  the 100-row budget) stops up to the remaining budget of non-final enrollments of profiles with an email identifier in a
  pending domain (served by the existing `attribution_profile_identifiers_email_domain` index), with history rows; when a
  pass finds fewer than its budget for an entry, it clears `stop_pending`. Work done reschedules the tenant 1 s later
  (existing rule).
- Contactability is unchanged and correct immediately. Lifting an entry reopens nothing (and drops a pending entry with it).
- An enrollment created later for a suppressed profile starts at `stopped` (G5).

### G9 — Reads (03A.6)
`GET /v1/enrollments` filters `campaign_id`, `stage`, `entered_stage` (EXISTS history `to_stage`), `ad_id`, `profile_id`;
ordered `entered_at DESC, id DESC`, sealed keyset cursor bound to company and filter digest (p01/p02 pattern), limit 1–100.
`GET /v1/enrollments/{id}/history`: the chain in `seq` order (bounded, cursor on seq). Enrollment projection includes
`final` (computed from the campaign's current finality).

### Verification plan (focused)
- `attribution_enrollments_`: stage-list validation, final stages, `stopped` refused, removal refused while held and
  allowed once not held, foreign campaign/profile/ad, scope denial, idempotent repeat (different body → unchanged), named
  disabled ad refused, suppressed profile → `stopped`, ≥8 competing enrollments of one profile → one enrollment, one
  variant, one history row; assignment never picks a disabled ad and gives no variant with none enabled (DB); uniformity
  of `pick` over 120,000 draws with a fixed seed (pure unit test, chi-square bound) — the DB path's randomness source is
  OS randomness, not seedable, which the mapping will state.
- `attribution_enrollments_stage_`: forward only, final and `stopped` not left by activities, out-of-order and replayed
  activities, implicit enrollment (and implicit at `stopped` for a suppressed profile), type stage not in list → stored, no
  effect; manual override in any direction and stale revision; exact entry stops in its own transaction (and leaves final
  stages); domain entry stopped by maintenance across >100 profiles over several batches; competing: 8 activities with
  different stages for one enrollment in random arrival → the latest list position; a do-not-contact entry racing an
  activity carrying a final stage → `stopped` unless the activity committed first with a final stage.
- `attribution_enrollments_history_`: each path writes exactly one row, unchanged writes none; every enrollment's chain is
  unbroken (each `from` = previous `to`, first row `cause=enrollment` from null) and ends at its current stage — checked by a
  helper over all enrollments after the competing cases.
- Affected: purge (lifecycle test with enrollments and history), retention batch tests, `suppress` tests from p01,
  activity tests from p02, contract, boundary, foundation gate, full service suite at 2 MiB.

## Architecture gate revision r2 (2026-12-09; supersedes r1 where stated)

- **F1 → G2/G8 (domain stopping resumes and is bounded).** `attribution_suppressions` gains `stop_after text NULL` next
  to `stop_pending`: the last email identifier value examined. The p01 index `attribution_profile_identifiers_email_domain`
  becomes `(company_id,store_id,email_domain,value) WHERE email_domain IS NOT NULL` (edited in place), so one pass is an
  ordered range read. A maintenance pass for one pending entry:
  1. reads at most `K = remaining budget` identifiers `WHERE email_domain=d AND value > coalesce(stop_after,'') ORDER BY value LIMIT K`;
  2. stops the non-final enrollments of those profiles (one per campaign per profile; served by the enrollment profile
     index), with history rows; updated rows count against the budget;
  3. sets `stop_after` to the last value read; when fewer than `K` identifiers were read, clears `stop_pending` and `stop_after`.
  So each pass examines at most K identifiers plus their profiles' enrollments, whatever the domain size, and resumes
  where the last pass stopped. The work done per pass is bounded by K identifiers. A profile's enrollments (at most one
  per campaign in the store) may overshoot the row budget within one pass; this is stated, and the next pass sees a smaller budget.
  At most one pending entry is processed per batch, oldest first, via the partial index `(company_id,created_at) WHERE stop_pending`.
- **F2 → G5/G7/G8 (identifier attached after the entry).** `insert_identifier` is the only path that attaches an
  identifier (resolve and profile update both reach it through `apply`). When it inserts a new identifier, in the same
  transaction it checks that identifier with `suppressed_identifiers` (exact or domain match). If the identifier is
  suppressed, it stops the profile's non-final enrollments with history (`cause=suppression`). G7 adds: while the
  profile is suppressed, a manual change may set only `stopped` or a final stage. Leaving `stopped` for a non-final stage
  or null is 409 `profile_suppressed`; once the entry is lifted, reopening is allowed (03B.4's example).
- **F3 → G2/G4/G9 (read and check paths, with indexes).** The enrollment indexes are:
  - (a) `(company_id,store_id,entered_at DESC,id DESC)` for the store list.
  - (b) `(company_id,store_id,profile_id)` for profile filters, implicit lookup and suppression stopping.
  - (c) `(company_id,store_id,campaign_id,entered_at DESC,id DESC)` for the campaign list and 05's cohort by campaign and entry time.
  - (d) `(company_id,store_id,campaign_id,stage)` for campaign+stage filters and the `stage_in_use` EXISTS. Removal
    then probes the removed token and stops at the first row.
  - The unique `(campaign,profile)` key serves exact lookups.
  
  The history indexes are:
  - `(company_id,store_id,campaign_id,changed_at)` for the 05 flow.
  - `(company_id,store_id,enrollment_id,seq)` for the chain.
  - `(company_id,store_id,campaign_id,to_stage,enrollment_id)` for `entered_stage` as a semijoin.
  
  Before acceptance, `EXPLAIN (ANALYZE, BUFFERS)` is captured on a generated volume (≥300k enrollments in one store,
  many campaigns, history ≥3 rows per enrollment) for these paths:
  - store list;
  - campaign list;
  - campaign+stage;
  - campaign+`entered_stage`;
  - profile filter;
  - `stage_in_use`, held and not held;
  - one domain-stopping pass.
  
  Rule: a path that reads more than one page beyond its limit, or scans a whole campaign or store, gets an index or a
  documented reason. Plans and the decision are recorded in plan file 03.
- **F4 → G2/G5/G6 (actors).** No `service` actor kind. Implicit enrollment stores the activity's real actor (`user` or
  `merchant`, with id). Its creation history row (`cause=enrollment`) also carries the causing `activity_id`. CHECK:
  `enrollment` ⇒ actor set (activity_id optional); `activity` ⇒ activity_id set; `manual` ⇒ actor set; `suppression` ⇒
  neither. p04 adds a service actor when a real service writer exists.
- **F5 → G5 / verification.** Production assignment is
  `assign_variant(tx, company, store, campaign, random: u128) -> Option<AdId>`: it reads the enabled ads in id order and
  calls `pick`. The create path passes `Uuid::new_v4().as_u128()`. The DB test calls `assign_variant` 12,000 times with a
  seeded source against a campaign with 3 enabled and 1 disabled ads, and checks a chi-square bound (2 df) and zero
  picks of the disabled ad. A second campaign whose ads are all disabled must give `None`. The pure `pick` test stays.
  Verification adds:
  - `NATURAL_RETRY` gains `PUT /v1/campaigns/{id}/stages`, `POST /v1/enrollments`, `PATCH /v1/enrollments/{id}`.
  - Deleted company: stages, enrollment and history routes refused; purge removes enrollments and history.
  - `stop_pending`: cleared after the last pass; lifting a pending entry stops further passes, and already-stopped
    enrollments stay stopped.
  - A late identifier attach (exact and domain) stops enrollments in the resolve transaction.
  - Manual move out of `stopped` while suppressed → 409; allowed after the lift.
- **F6 (from FTC-P03-G-R2, amends G8 in place).** A domain pass counts identifiers examined as work, and the batch
  reschedules the tenant 1 second later while any entry is still pending, whether or not it updated rows. So a large
  domain with few open enrollments drains at batch pace, not once a minute. Test: a pending entry over more than K
  addresses with no open enrollments sets the next due time about 1 s ahead and clears after the last pass.
- **S1 adopted.** Campaigns gain `stages_revision bigint NOT NULL DEFAULT 1`. `PUT /v1/campaigns/{id}/stages` requires
  `revision`. A body equal to the stored lists → 200 unchanged, whatever the revision (natural retry). Otherwise a stale
  revision → 409 `stale_revision`, and success bumps the revision.
- **S2 adopted (reason).** An enrollment's variant is what the store will send next. A disabled ad is withdrawn from new
  sends, so naming one is refused (`ad_invalid`). An activity records something that already happened, so p02 accepts
  disabled ads there.
- **S3 adopted.** Manual `PATCH`: if the requested stage equals the current one → 200 unchanged, checked before the
  revision. So a retry after a lost response returns 200, not 409.
- **S4 adopted.** Coordination revision corrected. The contract states that a history row's `activity_id` may name an
  activity that retention has removed.

## Implementation (batch B1, 2026-12-09)

Files:
- `src/application/crm/enrollments.rs`: pure stage lists, `pick`, `advances`, request types.
- `src/adapters/crm/enrollments.rs`: stage lists, `enroll`/`assign_variant`, `advance`, manual `update`, `stop_profiles`, `on_suppression`, `on_identifier`, `stop_domains`, reads.
- `src/adapters/crm/enrollments_tests.rs` (included from `catalog/http_tests.rs`).
- Hooks:
  - `crm/activities.rs` `record_core`: type `stage`, then `advance` after a new insert.
  - `crm/postgres.rs` `insert_identifier` → `on_identifier`.
  - `crm/postgres.rs` `suppress`: `stop_pending` for domain entries → `on_suppression`.
  - `retention/mod.rs` `batch`: `stop_domains` before pruning; reschedules 1 s while pending (F6).
- `crm/http.rs` routes.
- Migration: campaign stage columns, the identifier domain index widened with `value`, suppression `stop_pending`/`stop_after`, three new tables, indexes.
- `prune.rs`: purge order.
- Contract: paths and schemas, `NATURAL_RETRY`.
- Service and contract READMEs, including FTC-P02-B1-S2.
- Plan file 03: query plans section.

### Amendments from measured plans (F3 rule; B to review at batch review)
- **A1 (G2).** The index `attribution_enrollments_campaign_stage` is `(company_id,store_id,campaign_id,stage,entered_at DESC,id DESC)`, not `(…,stage)`. It serves the ordered campaign+stage list (one page) as well as `stage_in_use`.
- **A2 (G9).** `stage` and `entered_stage` filters require `campaign_id` (400 `campaign_required`). Without one, a rare stage walks the store. Stage tokens are per campaign.
- **A3 (G2/G9).** New derived table `attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at)`, PK `(company_id,store_id,enrollment_id,stage)`, index `(company_id,store_id,campaign_id,stage,entered_at DESC,enrollment_id DESC)`. It replaces the planned history index `(campaign_id,to_stage,enrollment_id)`.
  - Every history row with a `to_stage` also writes `(enrollment, stage)` `ON CONFLICT DO NOTHING`, in the same transaction: in `history()`, and as a CTE in `stop_profiles`. `entered_at` is the enrollment's entry time.
  - The `entered_stage` list drives from this index, in the list's own order, so one page reads one page. The keyset cursor is compatible because `x.entered_at = e.entered_at` and `x.enrollment_id = e.id`.
  - Measured: the `EXISTS` form read 6,000 matches (67 ms); the new form takes 4 ms.
  - The invariant is checked after every enrollment test: entered rows = distinct non-null `to_stage` in the enrollment's history.
  - Purged before history and enrollments.

### Verification mapping (criterion → test (`adapters::…::enrollments_tests::` unless noted) → decisive assertion)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 03A.1–2 stage lists, finals, `stopped`, revision, removal, access | `attribution_enrollments_stage_lists_validation_revision_and_removal`; unit `attribution_enrollments_stage_lists_are_validated` | each bad list → its code; finals in list order; identical PUT with old revision → 200 rev unchanged; stale → 409; reorder/append ok; drop held stage → 409 `stage_in_use`, allowed once released; defs key / mode-3 reader GET 200; profiles key 403; reader PUT 403; other store 404; 4 audit rows for 4 changes |
| 03A.3–5 creation, variants, idempotency, suppressed, scope | `attribution_enrollments_creation_variants_idempotency_and_scope` | `variant_invalid`; disabled, sibling-campaign ad → `ad_invalid`; foreign or unknown campaign → `campaign_invalid`; unknown profile 404; 0 rows after refusals; named variant stored; repeat with a different body → 200 identical; no-enabled-ad assign → null; suppressed profile → `stopped`, `final:true`; user manager 201 `actor_kind=user`; defs, activities, reader keys and mode-3 user 403; key naming another store 404; 5 enrollments, 5 creation rows |
| 03A competing enrollment | `attribution_enrollments_competing_enrollments_of_one_profile_end_with_one` | 8 concurrent assign requests: one (id, ad) pair, one 201, 1 row, 1 history row |
| 03A.5 uniform, never disabled (F5) | `attribution_enrollments_variant_assignment_is_uniform_and_skips_disabled`; unit `…_variant_pick_is_uniform_with_fixed_seed` | 12,000 seeded calls of production `assign_variant` against real ads: exactly the 3 enabled ads picked, chi² (2 df) < 13.8; all-disabled campaign → `None` |
| 03A.6 reads (+A2, A3) | `attribution_enrollments_read_filters_cursor_and_scope` | store, campaign, campaign+stage, campaign+entered_stage (an enrollment now at meeting counted for replied), ad, profile counts; `campaign_required` for stage-only filters; entering a stage again stays one entry; cursor pages without duplicates; cursor with other filters → `cursor_invalid`; `stage_invalid`; `store_required`; history paged oldest first; other store 404 on read and history; activities key 403 |
| 03B.1–2, 5 movement by activity (G6) | `attribution_enrollments_stage_moves_forward_by_activity_only`; unit `attribution_enrollments_stage_moves_forward_only` | implicit enrollment (no variant, merchant actor, creation row carries the activity id); earlier, equal, replay (same timestamp → 200), older earlier stage, stage outside the list, no campaign, no-stage type: unchanged with 2 history rows; an older activity with a later stage moves forward; lost (final), then won → stays lost, revision 4; suppressed profile → implicit `stopped`, not left; all 12 activities stored |
| 03B.3 competing activities | `attribution_enrollments_stage_competing_activities_end_at_latest_position` | 4 rounds × 8 concurrent activities with mixed stages in rotated orders → `meeting`; ≤ 4 history rows; one implicit enrollment per profile |
| 03B.4 manual, stale, suppressed (G7, F2, S3) | `attribution_enrollments_stage_manual_override_revision_and_suppression` | final then backwards ok; equal stage with stale revision → 200 unchanged; stale → 409; unknown → `stage_invalid`; missing stage → 400; null and `stopped` ok; while suppressed, non-final and null → 409 `profile_suppressed` but final ok; after the lift, reopening ok; reader 403; other store 404; 6 manual rows with actor = 6 audits |
| 03B.6 exact entry in its transaction | `attribution_enrollments_stage_exact_entry_stops_in_its_transaction` | open → `stopped` rev 2; final `won` kept; other profile untouched; 1 suppression row; repeated entry adds nothing |
| F2 identifier attached later | `attribution_enrollments_stage_identifier_attached_after_the_entry_stops` | exact phone entry, then resolve attaches the phone → `stopped`; domain entry, then resolve attaches an address in the domain → `stopped`; 2 suppression rows |
| 03B.6 domain via maintenance (F1, F6) | `attribution_enrollments_stage_domain_entry_stopped_by_maintenance` | contactability suppressed immediately; maintenance due now; 2 passes for 160 addresses with `stop_after = p099@…` after pass 1; due within 5 s while pending; 120 stopped, 10 finals kept, outsider untouched, 120 history rows; a pending entry with 120 addresses and nothing to stop stays due at batch pace; lifting a pending entry clears pending and reopens nothing |
| 03B competing entry vs activity | `attribution_enrollments_stage_entry_racing_an_activity` | 8 rounds of concurrent exact entry + activity (final or non-final): ends `won` only with history [enrollment, activity], otherwise `stopped` with suppression last |
| 03B.7 history | `attribution_enrollments_history_every_path_writes_exactly_one_row`; `chains_are_unbroken` after every enrollment test | exact rows (enrollment, activity, manual, suppression); none for equal, replay, equal manual, refused move; chain: first row creation from null, each `from` = previous `to`, no no-op rows, ends at current stage; entered stages = distinct history stages |
| Lifecycle / purge | `attribution_enrollments_lifecycle_deleted_company_refused_and_purged` | deleted company: enroll, history and stages refused; purge empties enrollments and history |
| Affected p01/p02/retention | full service suite | 172 pass, including all p01 profile/suppression tests, p02 activity tests and retention tests |
| Plans (F3) | logs `p03-plans.txt`, `p03-plans-revised.txt`, `p03-plans-entered.txt` | table and decisions in plan file 03 |

Not proved:
- The race tests accept either serialization order and do not prove that both orders occurred.
- The DB randomness source (OS) is not itself tested for uniformity; the seeded sample runs through the production function with an injected value.
- Plans use generated data and literal values.

### Checks (B1)

| Check | Command (from `services/attribution`, env FTC-I002) | Result | Log |
| --- | --- | --- | --- |
| Focused families | `cargo test --locked --offline --lib attribution_enrollments_` | 17 pass | superseded by full suite |
| Service suite at 2 MiB | `RUST_MIN_STACK=2097152 SQLX_OFFLINE=true cargo test --locked --offline --all-targets` | 172 pass, 3 ignored | `logs/p03-b1-service-tests.txt` |
| Lint | `cargo clippy --locked --offline --all-targets -- -D warnings` | pass (the first run flagged `map_or` and `vec!`; fixed) | `logs/p03-b1-clippy.txt` |
| Foundation gate | `PYTHON=<venv> bash scripts/verify.sh foundation` | pass | `logs/p03-b1-verify-foundation.txt` |

## Status
- Gate r1: FTC-P03-G-R1 changes required (F1–F5, S1–S4). Gate r2: **FTC-P03-G-R2 PASS** (B). F6 amended in place; B checks it at batch review.
- B1 implemented and checked (amendments A1–A3 above).
- Batch review FTC-P03-B1-R1 (reviewed digest `2dc5c289…3c4b` after the trail learning note was added): changes required, two findings, no code defects.
  - F1 → FTC-N002 r1 issued in COORDINATION.md (revision 6). It records the entered-stages invariant, its deletion order and the expiry semantics for p05 and p06.
  - F2 → evidence manifest reissued as FTC-P03-B1-R2 for the new digest.
  - S1 (a domain pass takes the whole 100-row budget, so pruning waits about 1 s per 100 addresses): accepted as is. Documented in the service README; p06 decides any budget split when it adds activity pruning.
  - S2 (attach-time check also runs for a brand-new profile): not adopted. It costs one indexed lookup per new identifier, and the one-insert-site rule is simpler to keep.
- Recheck FTC-P03-B1-R2: **PASS** (B) for digest `24527d86d6b50615ee1d2c774f58a75c51b8647e41bbecaa43e1beca2d0e7634`;
  root recomputed the same digest. Evidence manifest R2 validated (4 PASS).
- **Accepted in phase 2026-12-09** (not integrated; nothing committed). Note for p06 from B: once history is pruned from the
  oldest end, the chain helper's "first row is the creation" assertion must be relaxed for old enrollments.
- Pre-gate draft (pure; no schema or routes): `src/application/crm/enrollments.rs` holds `StageList::normalize`,
  `pick`, `is_final` and `advances`. Its 3 unit tests pass: `attribution_enrollments_stage_lists_are_validated`,
  `attribution_enrollments_stage_moves_forward_only` and `attribution_enrollments_variant_pick_is_uniform_with_fixed_seed`.
  I will revise them to match the gate outcome.
