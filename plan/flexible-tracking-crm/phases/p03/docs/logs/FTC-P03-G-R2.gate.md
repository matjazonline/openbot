# FTC-P03-G-R2 — immutable record of architecture gate text, decision revision r2

Copied verbatim from TASK.md (sha256 5488c46022f8367c6be40d8579f38a99e427fe69d1a70279d5b6422b6ca9dab8) on 2026-12-09 by reviewer B. r2 amends r1 (logs/FTC-P03-G-R1.gate.md).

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

