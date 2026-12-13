# FTC-P03-G-R1 — immutable record of architecture gate text, decision revision r1

Copied verbatim from TASK.md (sha256 9015d816fe306db38a993a2918c43c121d1c5fd5b064ca8bbf7888d8477c33b6) on 2026-12-09 by reviewer B (G1–G9 and the verification plan).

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

