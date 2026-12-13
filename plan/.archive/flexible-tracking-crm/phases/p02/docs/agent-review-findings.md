# FTC p02 — reviewer findings (B)

Shared context unless stated: date 2026-12-09; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (02A+02B+02C); stage architecture gate; review
round [FTC-P02-G-R1](agent-review-notes.md#ftc-p02-g-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p02`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; reviewed object: gate decisions G1–G11 and
the verification plan, decision revision r1, immutable text in
[logs/FTC-P02-G-R1.gate.md](logs/FTC-P02-G-R1.gate.md); code context: commit
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the accepted p01 working tree. No p02 code exists.
Paths relative to `services/attribution/` unless they start with `scripts/attribution` or `plan/`.
All defects here originate in the gated decision text.

## FTC-P02-G-F1 — A new required key breaks every launcher G7 does not name

- Classification: actionable defect, medium, contract impact / verification (G7, notice FTC-N001).
- Evidence: G7 makes `ATTRIBUTION_ACTIVITY_RETENTION_DAYS` required with no default and names the
  README table and `config.env.example`. The existing retention keys are also set in
  `src/infra/config.rs` tests, `src/test_support.rs:91-95`, `scripts/browser-sso.py:35-36`,
  `scripts/container-smoke.py:60` and, outside the service, the repository script
  `scripts/attribution/topology.py:147-148`, which CI runs
  (`.github/workflows/attribution-service.yml:159`). `RetentionPolicy::new` also changes signature
  for its callers. Without the key each of these fails at startup. The verification plan lists
  config tests only; the container, browser and topology launchers are not run by p02's focused
  checks, so the break would surface at the p06 full gate or in CI.
- Required: add a contract-impact row for the key listing every launcher and fixture above, update
  them in p02, and say how each is checked now (at least: a search showing every file that sets
  `ATTRIBUTION_AUDIT_RETENTION_DAYS` also sets the new key; container/topology runs reported NOT
  EXERCISED if unavailable). Add the list to FTC-N001 so p06 does not have to rediscover it when it
  adds the idle key.
- The move itself is sound: 02B.4 needs the period, root AGENTS.md requires documentation to name
  keys the application reads, and FTC-N001 correctly leaves pruning, the idle key and the
  idle ≥ activity rule in p06.
- Instruction lesson: observation — second time a changed contract's consumers were listed
  narrowly at gate (p01 `KeyScope`). Candidate (scope: `services/attribution`): "a new required
  configuration key lists every file that sets a sibling key, found by search."
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): fixed in the decision — all seven files named (matches B's own repository search), updated in p02; FTC-N001 r2 carries the list. Running the container/browser/topology launchers is NOT EXERCISED in p02 and carried to the p06 full gate; batch review to confirm each file sets the key and the Python files compile.

## FTC-P02-G-F2 — The fingerprint must not depend on the type declaration

- Classification: actionable defect, low-medium, correctness of the retry protocol (G4, G5).
- Evidence: G4 step 1 computes the fingerprint from "properties with sorted keys and normalized
  values" with "no database access", and step 2 replays "no revalidation against the current
  type". G5 normalizes timestamp properties to UTC, which needs the declaration to know which
  strings are timestamps. If the fingerprint uses declaration-aware normalization it needs the
  type row first, and a retry after an allowed type change (G6 permits adding properties and
  changing `required`/`max_length`) can hash differently from the original and return 409
  `activity_key_conflict` for an identical request — the case safe retries exist for.
- Required: state that the fingerprint is computed over a declaration-independent canonical form
  of the submitted request (sorted keys, values as submitted, `occurred_at` as an instant), and
  that stored property values may be normalized separately. Add a test: record, change the type
  compatibly (and disable it), repeat the identical request → 200 with the stored activity.
- Instruction lesson: hypothesis — two normalizations (for identity, for storage) were described
  with one word. No instruction change supported.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): fixed in the decision — fingerprint over the request as submitted (keys sorted; `occurred_at` as an instant); storage normalization after it; contract states that a retry resends the same values; retry tests after a compatible change and after disable.

## FTC-P02-G-F3 — Store-wide and cross-store activity lists have no index and run under the tenant lock

- Classification: actionable defect, low-medium, architecture/performance (G2, G3, G10).
- Evidence: the two indexes lead with `(company_id,store_id,profile_id,…)` and
  `(company_id,store_id,type_name,…)`. `GET /v1/activities` without a `type` filter orders the
  whole store by `occurred_at DESC` with no serving index, and G3 keeps the p01 rule that a user
  may omit the store, which makes the order span stores where neither index helps. Filters
  `channel` and `suppressed_at_write` have no index either. Every read holds the tenant row lock
  (`Authorized::begin`), so a slow list blocks the company's writes, including public redirects.
  The activity table is the high-volume table of this plan. G10 captures plans "for the two
  indexes" only.
- The plan forbids a third index before plans are inspected (02C.3); it does not forbid deciding
  the shape of the unindexed query. Required: (a) require a store for activity lists by users, as
  `GET /v1/tags` already does; (b) capture the plan of the unfiltered store list and of a
  `channel`/`suppressed_at_write` filter at the stated volume next to the two indexed plans, and
  record the decision that follows (bounded time window, required `type`, or a third index
  justified by the plan); (c) use `type_name`, not `type_id`, in the G6 `EXISTS` check so the
  second index serves it — by `type_id` a type with no activities scans the store's activities
  under the lock.
- Instruction lesson: observation — same class as FTC-P01-G-F1 and FTC-P01-B1-S3 (query paths not
  matched to indexes at gate). Candidate recorded there.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): fixed in the decision — store required for activity lists; in-use check by `type_name`; six plans captured with a stated rule for a third index. Batch review to read the captured plans and the recorded decision.

## FTC-P02-G-F4 — G3 changes the plan's permission for reading types without saying so

- Classification: actionable defect, low, requirements (G3).
- Evidence: 02A.4 says `POST`, `GET`, `PATCH /v1/activity-types` need `definitions:write` or
  `links:manage`. G3 gives user `GET` to `read`. The README access section says `read` views
  everything here, so G3's choice is defensible, but the gate presents it as following the plan.
  Required: record it as a resolved conflict between 02A.4 and the README, with the reason, and
  test that a read-only user can list types and cannot create or change them.
- Related question, not a defect: a key holding only `activities:write` cannot read the
  declarations it must satisfy (key `GET` needs `definitions:write`, per the plan). If that is
  intended, say so in the contract; if not, it is a plan question for the owner, not a p02 change.
- Instruction lesson: no change supported.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): fixed — conflict recorded with the governing source for users and for keys; tests named; question answered (an `activities:write`-only key cannot read declarations; the contract says so).

## FTC-P02-G-F5 — Verification plan gaps

- Classification: actionable defect, low, verification.
- Evidence: (a) the type `POST` and `PATCH` are session mutations, so the contract test selects
  them; G4 adds only the activity route to `NATURAL_RETRY`. State all three with their basis
  (same-definition return / revision / `activity_key`). (b) No case writes an activity for a
  profile, campaign or type that belongs to another store or company, or uses a key of another
  store on the type routes; "foreign profile ids" is listed for reads only. (c) "failed
  transaction then retry" does not say how the failure is produced; name the production path it
  goes through. (d) Deleted-company refusal on the new routes is not listed (purge is).
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): fixed in the plan — three `NATURAL_RETRY` entries with basis; cross-store/company write cases; failed transaction through `record_core` rolled back after the insert (a stand-in for a mid-transaction failure: it proves no row survives a rollback and the later delivery stores one; it does not prove behavior of a failure inside a production request); deleted-company refusal and purge added.

## Optional suggestions (do not block acceptance)

### FTC-P02-G-S1 — Reserve `link.clicked` for writes too
Optional, low. G5 refuses a caller creating the type. Once phase 04 has created it in a store, a
caller could post activities of that type. Phase 04 owns the rule; leave a hook now (refuse a
caller-written activity whose type name is reserved) or record it for the p04 gate.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): adopted in r2.

### FTC-P02-G-S2 — Say what "identical definition" compares
Optional, low. G6's idempotent `POST` compares definitions. State whether property order matters
and that defaults (`max_length` 2000, `required` false) are applied before comparing, so a repeat
that spells a default out is not a 409. Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): adopted in r2.

### FTC-P02-G-S3 — Tell p06 what p02 leaves behind
Optional, low. Add to FTC-N001: p02 enforces the retention period only at write; nothing is pruned
until p06, and p06 pruning by `occurred_at` across a company has no serving index yet.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P02-G-R2 against decision revision r2 (logs/FTC-P02-G-R2.gate.md): adopted in FTC-N001 r2.

---

# Batch B1 review (round FTC-P02-B1-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1 (02A+02B+02C); stage batch review; round
[FTC-P02-B1-R1](agent-review-notes.md#ftc-p02-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p02`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`bcbbcbf3ccd35cc47acbb0e0f73db23a7c6af6a8a91b01acbdc3f10f38f8cee6`.

No actionable defect was found in this round.

## Optional suggestions (do not block acceptance)

### FTC-P02-B1-S1 — The p01 record directory is inside the p02 digest
Optional, low, process. The exclusion is `plan/flexible-tracking-crm/phases/p02/docs` only, so the
p02 file list contains every p01 record and log. Any later append to a p01 record (a linked
follow-up note, for example, which the workflow asks for when a later defect traces back) changes
the p02 digest. Either keep p01 records untouched while p02 is frozen (I did), or exclude the
whole `phases/` record tree from the next phase's snapshot and say so at its start.
Resolution history: 2026-12-09 open (optional).

### FTC-P02-B1-S2 — Say that the timeline also accepts `suppressed_at_write`
Optional, low. Gate G9 named the filter for the store list; the code and contract accept it on
`GET /v1/profiles/{id}/activities` as well (shared query type). Harmless and already in the
contract; the service README could mention it in one place rather than leave the gate text as the
only description. Resolution history: 2026-12-09 open (optional).
