# FTC p02 — reviewer notes (B)

## FTC-P02-G-R1

**Identity.** Review round `FTC-P02-G-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`.
Records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch B1 (02A+02B+02C), stage architecture gate.
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p02`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`. HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; review base is the accepted p01 working tree (digest
`9bb2802c…3349a`, not recomputed in this round — a gate reviews decisions, and no p02 code exists).
Gated decisions G1–G11 and the verification plan, decision revision r1; immutable copy
[logs/FTC-P02-G-R1.gate.md](logs/FTC-P02-G-R1.gate.md). TASK.md changed once during the round;
the gate section was diffed against the copy and is identical. Coordination
`plan/flexible-tracking-crm/COORDINATION.md` revision 2 (sha256 `24ba8f21…870cc9`, same at start
and end): FTC-I001..I003 r1 and notice FTC-N001 r1 (p02 → p06).

**Coverage and evidence.** Requirements read: `02-activity-types-and-activities.md` in full, the
README rules/access/decisions (read in p01, re-checked for scopes and D3), `06` item 1 and its
batches B/C, both AGENTS files. Later phases checked for what they need from this layout: `03`
(type `stage`, stage changes citing an activity id), `04` (`link.clicked` written by the service).
Code read for this round (inspection only; nothing executed): `src/application/retention.rs`,
retention keys in `src/infra/config.rs`, `snapshot`/`LINK_PROJECTION` in
`src/adapters/catalog/postgres.rs`, the head of `src/adapters/catalog/wire_proxy.rs` and its two
uses, plus a repository-wide search for files that set the retention keys. p01 knowledge reused:
every write path takes `lock_tenant`; `Authorized::begin`; `SUPPRESSED`; the purge loop and its
2-second, 100-row chunks; the contract test's `NATURAL_RETRY`.

Assumptions challenged:
- *G6 concurrency rests on `lock_tenant`*: holds; the type change and the activity insert both
  enter through `Authorized::begin`, verified for all write paths in p01. A competing test is
  planned.
- *G4 retry under the lock*: lookup-then-insert in one locked transaction is correct; a lost
  COMMIT acknowledgement leaves a committed row that the retry finds by key; the unique constraint
  backs it. The wire proxy observes a real COMMIT, so the planned test is a real one. The time
  bound also stops a retry from re-inserting an activity that p06 has pruned. Open point:
  fingerprint normalization (F2).
- *G2 new UNIQUE on `attribution_ads`*: adds an index and no behavior; with MATCH SIMPLE and the
  `ad ⇒ campaign` CHECK the pair of foreign keys proves ad-in-campaign. Purge order is valid
  (activities before clicks/links/ads/campaigns/profiles; types after). Foreign-key checks at
  purge are served by the `(company_id,store_id,…)` index prefixes. Phase 03 can place stage
  changes before activities.
- *G7 moving the key*: sound in itself; consumers under-listed (F1). Notice FTC-N001 is sound and
  should carry the launcher list (F1) and the no-pruning note (S3).
- *G3*: single-scope authenticator suffices for every p02 route; one unstated plan deviation (F4).
- *Read paths vs indexes*: F3.

Verification plan compared with the plan's four focused-check lists: gaps in F5. A gate pass
would accept the plan, not its execution.

Reviewed lightly: phases 03–05 (targeted search only); `wire_proxy.rs` beyond its header; the
OpenAPI document (not opened this round).

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P02-G-F1 (medium),
FTC-P02-G-F2, FTC-P02-G-F3 (low-medium), FTC-P02-G-F4, FTC-P02-G-F5 (low). Optional:
FTC-P02-G-S1…S3. All in [agent-review-findings.md](agent-review-findings.md). G1, G8, G9, G11 need
no change. Question for A: is a key with only `activities:write` meant to be unable to read type
declarations (F4)?

**Process and instruction feedback.** The gate was warranted (schema, retry protocol, a required
configuration key, a cross-phase notice) and well sized. Recurring pattern across p01 and p02:
consumers of a changed contract and query paths against indexes are listed narrowly at gate
(FTC-P01-G-F1, FTC-P01-B1-S3, FTC-P02-G-F1, FTC-P02-G-F3). Candidate instruction (scope:
`services/attribution`, not adopted): a gate that adds a table lists each query path with the
index that serves it, and a gate that adds a required key lists every file setting a sibling key.

## FTC-P02-G-R2

**Identity.** Correction recheck `FTC-P02-G-R2` of [FTC-P02-G-R1](#ftc-p02-g-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1,
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p02`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision revision
r2 (amends r1): immutable copy [logs/FTC-P02-G-R2.gate.md](logs/FTC-P02-G-R2.gate.md), which also
holds notice FTC-N001 r2 as reviewed. Coordination revision 3 (sha256 `64180f4b…183ef0`):
FTC-I001..I003 r1 unchanged, FTC-N001 r2 replaces r1. The r1 section of TASK.md still matches
`logs/FTC-P02-G-R1.gate.md`.

**Coverage and evidence.** Recheck by finding ID of the r2 text and the notice; inspection only,
nothing executed. R1 evidence reused. The F1 file list equals the result of my repository search
in R1. The pre-gate draft `src/application/crm/activities.rs` was not reviewed. Dispositions in
[agent-review-findings.md](agent-review-findings.md): F1–F5 fixed in the decision/plan, S1–S3
adopted. FTC-N001 r2 is sound: it names the files, says p02 enforces at write only and prunes
nothing, leaves pruning (with its index question), the idle key and the idle ≥ activity rule to
p06, and tells p06 to set the idle key in the same launchers.

**Outcome.** PASS for decision revision r2 (G1–G11 and the verification plan as amended). No open
finding. Carried to batch review: every launcher sets the key (and what was NOT EXERCISED); the
six captured plans and the index decision; the fingerprint hashes submitted values and the two
retry tests exist; what the rolled-back `record_core` test does and does not prove; the three
`NATURAL_RETRY` entries; draft aligned to r2.

**Process and instruction feedback.** One correction round; answers by finding ID kept it short.
No new instruction candidate.

## FTC-P02-B1-R1

**Identity.** Batch review `FTC-P02-B1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation (batch B1)"), [REVIEW.md](REVIEW.md); batch B1 = whole
phase (02A+02B+02C). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p02`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch
`resume-interrupted-task`. Phase start = accepted p01 working tree (digest `9bb2802c…3349a`);
git base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted. Artifact
digest `bcbbcbf3ccd35cc47acbb0e0f73db23a7c6af6a8a91b01acbdc3f10f38f8cee6` (exclusion
`plan/flexible-tracking-crm/phases/p02/docs`), reproduced at the start and after my checks. The
p02 delta was identified by comparing `logs/FTC-P02-B1-R1.snapshot.txt` with the p01 list
(`../../p01/docs/logs/FTC-P01-B1-R2.snapshot.txt`) and, for files changed in both phases, by
reading their activity-related parts; there is no commit boundary between the phases. Gate
decisions r1+r2 (`logs/FTC-P02-G-R1.gate.md`, `logs/FTC-P02-G-R2.gate.md`). Coordination revision
3 (sha256 `64180f4b…183ef0`, unchanged): FTC-I001..I003 r1, FTC-N001 r2. Evidence manifest
`logs/FTC-P02-B1-R1.evidence.json` validated against the digest (4 PASS, 1 NOT EXERCISED).

**Coverage and evidence.** Read in full: `src/application/crm/activities.rs` (code),
`src/adapters/crm/activities.rs`, the migration's new tables and indexes and the `attribution_ads`
key, `prune.rs` order, the diffs of `application/retention.rs`, `infra/config.rs`,
`infra/startup.rs`, `adapters/setup/{http,postgres}.rs`, `test_support.rs`, `config.env.example`
and the three launchers, the `NATURAL_RETRY` set, and the query-plan section of the plan file.
Route handlers checked for permission, key scope and body bound by search. Tests read line by
line: competing identical/conflicting deliveries with the two retry cases, the failed-transaction
stand-in, the lost-commit test, the concurrent removal-PATCH vs write rounds. Read in part or
taken from the mapping: the validation/scope test, the refusals test (its fixture set-up read,
the 16-case table not line by line), the read/cursor test, the suppression test, the lifecycle
test, the unit tests. OpenAPI: the seven new operations inspected by script (security, bounds,
retry identity, responses, parameters) and the three contract statements located by search; the
schemas were not read. No structural diff against the p01 contract was possible (no saved p01
copy), so unintended changes to p01 paths were not checked beyond the contract tests passing.

Executed by me (FTC-I002 environment, 2 MiB stack, per-test `as_test_*` databases):
- `cargo test --locked --offline --all-targets attribution_activit` → 15 passed;
  `… attribution_retention_config` → 1 passed; `… attribution_profiles_lifecycle` → 1 passed
  (`logs/FTC-P02-B1-R1-reviewer-focused.txt`).
- `contract/test_contracts.py` → 15 OK; `scripts/boundary.py` → passed; `scripts/test_boundary.py`
  → 12 OK (`logs/FTC-P02-B1-R1-reviewer-contract-boundary.txt`; scratch venv and tomllib shim).
- A probe in a throwaway database (created and dropped by me) of the one thing the author's
  literal-value plans could not show: whether a prepared statement with `suppressed_at_write` as
  a bound parameter keeps using the partial index after PostgreSQL may switch to a generic plan.
  300,000 rows, no violations, executions 1, 6 and 7 all used the partial index
  (`logs/FTC-P02-B1-R1-reviewer-generic-plan.txt`). Reduced table, same index shapes; it supports
  the index decision, it is not the production query.
Not executed by me: full suite (A's log: 155 passed, 3 ignored), clippy, `verify.sh foundation`.
NOT EXERCISED by anyone: container smoke, browser SSO, topology launchers — I confirmed by search
that each sets the new key exactly once; carried to p06 by FTC-N001 r2.

Items the request asked me to check:
- Index decision: the store-time index follows the gate rule (unfiltered list scanned and sorted
  the store, 379 ms at the stated volume). The partial violations index was not named at the gate;
  the recorded reason (an 88 ms walk of the store under the tenant lock when violations are rare)
  and its size (64 kB, only flagged rows are indexed) justify it, and my probe shows it is used
  with bound parameters. Accepted. The plan file states the generated volume and that no pilot
  data exists.
- Failed-transaction test: a stand-in, described accurately in the mapping.
- Fingerprint: declaration-independent; replay happens before the type is read; both retry tests
  exist and pass. A unit test pins the sorted-map assumption it relies on.
- Time bound: one statement against `clock_timestamp()` with the configured days; the key is
  required, bounded 1–10000, with missing/0/10001 refused in the config test.
- Removal-PATCH vs write: both enter through `Authorized::begin`; the in-use check is by
  `type_name`; six concurrent rounds assert exactly one side wins with the expected code.
Also confirmed: every statement repeats company and store; a key's store is authoritative and a
user must name an enabled store for writes and lists; the ad is looked up within the named
campaign and the foreign key backs it; `link.clicked` is refused for both the type and an
activity; no property, key or name is logged (two new traces, neither carries data); purge order
places activities first and types after profiles.

**Outcome.** PASS for digest `bcbbcbf3…8cee6`. No actionable finding. Optional: FTC-P02-B1-S1,
FTC-P02-B1-S2. Open verification gap, disclosed and carried: the three launchers.

**Process and instruction feedback.** One whole-phase batch (about 2,000 new lines) was reviewable
in one pass. Both gate rounds paid off: the retry protocol, index paths and launcher list arrived
correct. Without a commit or saved copy at phase boundaries, the per-phase delta in shared files
(contract, migration, READMEs) can only be approximated; candidate instruction (skill, sequential
phases in one uncommitted tree): at acceptance, save a copy of each shared file that the next
phase will edit, or a patch against HEAD, so the next review can diff. Evidence: this round's
contract coverage note above.
