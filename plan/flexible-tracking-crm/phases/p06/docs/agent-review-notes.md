# FTC p06 — reviewer notes (B)

## FTC-P06-G1-R1

**Identity.** Review round `FTC-P06-G1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`.
Records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch B1 (06A; 06B and 06C are later batches),
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p06`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch
`resume-interrupted-task`; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; base is the accepted
p05 tree (digest `1b44ddd8…f4b3`, not recomputed: no artifact under review). Gated decisions
G1–G12, RA1–RA5 and the B1 verification plan, decision revision r1; the immutable copy
[logs/FTC-P06-G1-R1.gate.md](logs/FTC-P06-G1-R1.gate.md) was written by A this time (sha256
`a46b298e…`); I confirmed it is identical to TASK.md's gate section. Coordination revision 15
(sha256 `af27234f…`): FTC-I001..I003 r1; FTC-N001 r2, FTC-N002 r1, FTC-N003 r2, FTC-N004 r1, all
with p06 obligations and acknowledged by p06 in r15.

**Coverage and evidence.** Requirements read: `06-…md` batch 06A items 1–6 and its focused
checks (06B/06C read in p02 for context); README D3 (from p01); both AGENTS files. Code read this
round: none in full — the gate was checked against code read in earlier phases
(`retention/{mod,prune}.rs`, `suppress`/`on_suppression`/`stop_domains`, `organization()`,
`update` and `prospect_variant` in enrollments, `record_core`, the members and flow reads) and
against searches for the PostgreSQL version used by CI, the container and topology scripts.
Evidence inspected: `logs/p06-plans-prune-r0.txt` (execution times and index-search counts).
Nothing executed except `SHOW server_version` on the local server (18.7).

Notices checked against the gate:
- FTC-N001: the activity key is not re-added; the idle key goes into the same launchers; the
  startup rule idle ≥ activity is stated; pruning-index evidence is given but thin (F6); running
  the launchers is left to the full gate (B3).
- FTC-N002: deletion order entered → history → enrollments in G6 and purge; history pruning
  removes entered rows no longer backed by retained history (G8); the invariant check is kept —
  but G6's claim about it between batches is wrong (F3).
- FTC-N003: tokens found from identifiers before they are deleted and kept only when the address
  is suppressed (G3 step 3); prospect links lose `profile_id` before the profile row goes (G6
  step 6); `POST /u/{token}` under a suspended company is in the lifecycle tests (G10).
- FTC-N004: p06 adds no history writer; deletion order unchanged.

Points the request asked me to challenge:
- *`active_at` and its writers*: the definition is sound and the idle ⇒ activities-expired
  argument holds (activities only raise `active_at` to their `occurred_at`); the writer list is
  incomplete (F5).
- *Synchronous release in DELETE*: right — bounded (≤ 32 identifiers, ≤ 64 tags), and it is what
  makes resolve create a new profile at once. The flag's inserts bypass p03 for domains (F1).
- *Unreachable readers and aggregates*: reads are covered; two writers are not (F2). Leaving
  store-wide aggregates to include rows until maintenance removes them is acceptable and stated.
- *G6 order and key safety*: the order satisfies every foreign key I know of into profiles
  (identifiers, tags, enrollments, activities, link `profile_id`, member `organization_id`) and
  into enrollments (history, entered rows). The N002 claim is F3.
- *Two-statement history pruning*: correct, and the reason given (a data-modifying CTE's deletes
  are not visible to the outer statement) is right.
- *Index decision*: the history index is evidenced; the activity decision is not (F6).
- *Export bound and streaming*: reading in one bounded transaction and streaming after commit is
  a reasonable reading of "streamed"; the bound is the problem (F4).
- *Verification of G11 and poison tenant*: the plan races DELETE with resolve, activity record,
  enrollment create and a maintenance batch, and proves the second claimant skips; it needs the
  two writers from F2. The poison test (one tenant's batch failing on a held lock, another
  tenant's erasure completing, `maintenance_failure_at` set) is the right shape.

Reviewed lightly: G5, G7, G10, G12 (read once against earlier knowledge of the worker; no code
reopened); 06B/06C not reviewed (later batches).

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P06-G1-R1-F1, F2, F4
(low-medium), F3, F5, F6 (low). Optional: FTC-P06-G1-R1-S1, S2. G5, G7, G8, G10, G12 need no
change beyond the linked findings.

**Process and instruction feedback.** Gate warranted: irreversible deletion, a new maintenance
protocol, four inbound notices. Checking each notice line by line against the gate was quick
because the notices were written as obligations. A wrote the immutable gate copy; the skill
assigns that to B — harmless here because I diffed it, but the copy should be the reviewer's or
be verified by the reviewer each time (candidate, scope: skill wording).

## FTC-P06-G1-R2

**Identity.** Correction recheck `FTC-P06-G1-R2` of [FTC-P06-G1-R1](#ftc-p06-g1-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1
(06A), stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as
assigned. Phase `p06`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`.
Decision revision r2: immutable copy [logs/FTC-P06-G1-R2.gate.md](logs/FTC-P06-G1-R2.gate.md)
(written by A, sha256 `8f32e066…`; I confirmed it equals TASK.md's gate section and diffed it
against the r1 copy). Coordination revision 15 (sha256 `af27234f…`), unchanged.

**Coverage and evidence.** Recheck by finding ID, by reading every line the r1→r2 diff adds;
unchanged decisions were not re-read. Inspected: `logs/p06-plans-prune-stores.txt` (index-search
counts and execution times). Nothing executed. Dispositions in
[agent-review-findings.md](agent-review-findings.md): F1–F6 fixed, S1 and S2 adopted.

One consequence of the F5 table worth recording (not a finding): a resolve that only matches now
writes `active_at`, so the phase 01 statement "a pure match changes nothing" becomes "changes
nothing but the last-seen time, and writes no audit row"; the p01 test that counts audit rows
still holds, and the README should say it.

**Outcome.** PASS for decision revision r2 (G1–G12, RA1–RA5 and the B1 verification plan as
amended). No open finding. Carried to batch review: the recorded code search behind `reachable`
and that every listed writer uses it; `touch` on every "yes" writer and on none of the "no"
ones; the suppression helper used by both routes; the export's size count before reading and its
measured worst case; plans for the G6/G7/G8 statements; the transient-state sentence in
REPORTING.md; the PostgreSQL 18 statement in operations.md; the matched-resolve wording.

**Process and instruction feedback.** One correction round; the per-finding summary in the
request matched the diff. No new instruction candidate.

## FTC-P06-B1-R1

**Identity.** Batch review `FTC-P06-B1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation B1 (06A)"), [REVIEW.md](REVIEW.md); batch B1 (06A).
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p06`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`; git base
and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted; baseline is the
accepted p05 tree (digest `1b44ddd8…f4b3`). Artifact digest
`f7a45d12c9186ce3e980c0cffdd6b715c900533fc524fd74285cb243c4a8353c`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced at the start and after my checks. Delta against
my p05 B2 file list: three added paths plus the B1 parts of files already in the tree (from
TASK's "Changed files"). Gate B1 decision revision r2 (`logs/FTC-P06-G1-R2.gate.md`).
Coordination revision 15 (sha256 `af27234f…`, unchanged). Manifest
`logs/FTC-P06-B1-R1.evidence.json` validated against the digest (5 PASS).

**Coverage and evidence.** Read in full: `src/adapters/crm/erasure.rs`; the maintenance `batch`
in `src/adapters/retention/mod.rs`; the history-pruning and purge-list changes in `prune.rs`;
`touch`, `reachable`, `release`, `lookup` in `src/adapters/crm/postgres.rs`; the session timeout
settings in `src/infra/config.rs`. Checked by search: every statement naming
`attribution_profiles` in non-test adapter code against TASK's G4 table (my own search lists nine
statements without the predicate, each accounted for there: `touch`, the projection used with
the predicate by its callers, `lookup` reading the erasing state on purpose, the insert, and
updates that follow a predicated lock); every caller of `touch` against the G2 table; the
launchers and documents for the idle key and the carried statements. Not read:
`add_suppression` body, the reachability edits in `activities.rs`, `enrollments.rs`,
`outreach.rs`, `segments.rs`, `reports.rs` beyond the search, the contract, and both test files
— covered by execution and the mapping.

Executed by me (FTC-I002 environment, 2 MiB stack; `logs/FTC-P06-B1-R1-reviewer-focused.txt`):
`attribution_profile_` and `attribution_retention` → 16 passed (all ten new tests among them);
affected earlier families (`attribution_profiles_`, `attribution_activit`,
`attribution_enrollments_`, `attribution_segments_`, `attribution_unsubscribe_`,
`attribution_prospect_`, `attribution_suppressions_`, `attribution_crm_pages_`,
`attribution_campaign_flow_`, `attribution_activity_analytics_`) → 92 passed, 1 ignored.
`contract/test_contracts.py` → 19 OK; `scripts/boundary.py` → passed
(`logs/FTC-P06-B1-R1-reviewer-contract-boundary.txt`). Not executed by me: full suite (A's log:
224 passed, 4 ignored), clippy, fmt, `verify.sh foundation`, the plan measurements (read).

Deviations judged: D-B1-1 (predicate per statement instead of one helper) accepted on the
strength of the search, which I repeated; D-B1-2 (resolve releases an idle-marked owner's
identifiers) accepted — it closes a window the gate did not describe and runs inside the resolve
savepoint; D-B1-3 to D-B1-5, D-B1-7 to D-B1-10 accepted as described; D-B1-6 accepted for the
waiting DELETE, but it does not cover the missing deadline (F1).

Carried items: code search present and verified; `touch` is called by the yes-writers only
(unsubscribe-link and prospect-link creation, a matching resolve, enrollment create and patch,
activity record, plus the profile patch and tag statements that set it inline) — one nuance in
S1; one suppression helper serves both routes (by A's description and the passing route test;
body not read); the export counts size before reading and the worst case is measured (6.2 MB,
0.23–0.31 s); plans recorded; REPORTING.md has the transient-state sentence, operations.md the
PostgreSQL 18 and batch-order sentences, README the matched-resolve wording; the idle key is in
all launchers.

Erasure steps checked against foreign keys: tokens (found through identifiers) → identifiers →
tags → entered rows → history → enrollments → activities → links' `profile_id` → members'
`organization_id` → the profile row; each step is bounded by the remaining budget and the loop
returns "pending" when a step is not finished, so a later step never runs with children left.
History pruning returns the affected enrollments and removes entered rows no longer backed by
retained history in a second statement.

**Outcome.** Changes required: FTC-P06-B1-F1 (low; the gated 2-second deadline is missing from
DELETE and export). Optional: FTC-P06-B1-S1, S2. No defect found in the erasure protocol,
reachability, pruning, purge coverage or the export bound. Recheck scope: the F1 change (or the
recorded deviation) and the new digest; the rest of this review stands if no other file changes.

**Process and instruction feedback.** Batch reviewable in one pass. The G4 code-search table
made the completeness claim checkable in one command — a good pattern for any "every reader"
rule. The one finding is a numeric bound stated inside a gate sentence and not carried into the
code or the deviation list (candidate recorded in F1).

## FTC-P06-B1-R2

**Identity.** Correction recheck `FTC-P06-B1-R2` of [FTC-P06-B1-R1](#ftc-p06-b1-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md) ("Correction for
FTC-P06-B1-R1"), [REVIEW.md](REVIEW.md); batch B1 (06A). Reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned. Phase `p06`, same worktree and branch; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Artifact digest
`9e515d204d5c5800823d8b2539d7b6fb82abd5b7fdbd63755bf0fd48ce964ab6`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced by me; file list identical to the R1 list.
Coordination revision 15 (sha256 `af27234f…`), unchanged. Manifest
`logs/FTC-P06-B1-R2.evidence.json` validated against the digest (5 PASS); it carries the
contract, boundary, foundation and plan evidence from R1.

**Coverage and evidence.** Delta only. Files newer than my R1 test log outside the phase
records: `src/adapters/crm/erasure.rs`, `src/adapters/crm/erasure_tests.rs`,
`src/adapters/crm/enrollments.rs` — nothing else, so no contract, migration, document or
measured statement changed and the carried evidence is supported. Read: the deadline and error
mapping lines in `erase` and `export`, the rewritten `erase_marked` loop, the conditional `touch`
in `create`. Executed by me (`logs/FTC-P06-B1-R2-reviewer-focused.txt`, FTC-I002 environment,
2 MiB stack): `attribution_profile_`, `attribution_retention`, `attribution_enrollments_`,
`attribution_activit`, `attribution_prospect_` → all passed (count in the log). Not executed:
full suite (A's log: 224 passed, 4 ignored), clippy, fmt.

Loop check for S2: steps before the last still return "pending" when a step is unfinished or
the budget is spent, so the row deletion is reached only with budget left and no child rows;
after it the loop re-selects, and the no-progress guard still fires if nothing changed.

**Outcome.** PASS for digest `9e515d20…4ab6`. FTC-P06-B1-F1 fixed; S1 and S2 adopted. No open
finding for B1.

**Process and instruction feedback.** Small recheck; the request's file list matched what
changed. No new instruction candidate.

## FTC-P06-B2-R1

**Identity.** Batch review `FTC-P06-B2-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation B2 (06B)"), [REVIEW.md](REVIEW.md); batch B2 (06B).
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p06`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`; git base
and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted; baseline is the
accepted B1 tree (digest `9e515d20…4ab6`). Artifact digest
`77a2ab0bde30f3d365f9b9ebe73f46a23602267e2d56cde2e2aab443b34d19a4`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced at the start and after my checks. Delta: four
added paths against my B1 R2 list; files newer than my B1 R2 test log are exactly the ten named
in the request plus `COORDINATION.md`. No gate applies to this batch (documents and tests).
Coordination revision 16 (sha256 `7c171793…`): status rows only, notices FTC-N001 r2, N002 r1,
N003 r2, N004 r1 unchanged and acknowledged. Manifest `logs/FTC-P06-B2-R1.evidence.json`
validated against the digest (2 PASS).

**Coverage and evidence.** Read in full: `CUSTOMER-RECORDS.md`; the README section "Retention,
erasure and export" and its scope sentences; the operations.md section "Personal data in
customer records"; the log-scan test and the child-process fixture it uses; the scope test, the
erase/export contract test and `examples/crm-key-scopes.json`. Checked each document claim
against code read in earlier rounds (scopes per route, the sign-of-life list against the `touch`
callers, startup refusal of idle below activity in `RetentionPolicy`, erase and export semantics,
bounds and deadline, where an erased identifier remains, scanner rule, flow definitions,
unsubscribe behavior under suspension). Not read: REPORTING.md's added paragraph (found by
search in B1), the two other example files, the rest of `test_contracts.py`.

Contract file: A re-serialized it. I have no saved copy of the B1 contract, so "formatting only
apart from the erase/export text and the export Cache-Control schema" is **not verified by
diff**. What I did check: a structural comparison with HEAD shows only the additions and the
handful of changes earlier phases made on purpose (scope enum and `maxItems`, `Link` and
`Campaign` required fields, `CampaignUpdate` replacing `DimensionUpdate`), with nothing else
removed or changed among the pre-existing keys; a listing of every customer-record operation's
declared key scope and security agrees with the code as reviewed (40 operations; no key route
without a declared scope; five session-only routes); all 21 contract tests pass.

Executed by me (FTC-I002 environment, 2 MiB stack; `logs/FTC-P06-B2-R1-reviewer-focused.txt`):
`attribution_profiles_logging_carries_no_identifier_attribute_or_property` and the erasure,
export and retention tests → 9 passed. `python -m unittest contract/test_contracts.py` → 21 OK;
`scripts/boundary.py` → passed (`logs/FTC-P06-B2-R1-reviewer-contract-boundary.txt`). Not
executed: full suite (deferred by the plan to 06C), clippy, fmt.

Items the request asked for:
- *Document claims against code*: no false claim found. Two loose phrases in the guide (S2).
  The README names only keys the application reads, and the startup validation it states (both
  keys required, idle not below activity) is what `RetentionPolicy::new` enforces.
- *Log scan*: representative of the customer-record paths and decisive for what it runs — it
  drives real routes with distinctive values in a child process under a DEBUG subscriber, asserts
  three labels were captured, then asserts ten markers are absent, including fragments of the
  email and the phone digits. One route and one label would make it cover request logging
  explicitly (S1).
- *Item 3, one example per new scope and a denial*: met by the scope example and its test
  (an allowed and a denied route per scope checked against the contract's declared scopes, the
  session-only routes, and a 403 body validated against `Error`). The test checks the contract
  against itself; the runtime denials are the earlier phases' route tests, as A says (D-B2-1).

**Outcome.** PASS for digest `77a2ab0b…19a4`. No actionable finding. Optional: FTC-P06-B2-S1, S2.
Stated limit: the contract re-serialization is supported by structure checks and tests, not by a
diff against the B1 file.

**Process and instruction feedback.** A batch of documents is quick to review when the code was
reviewed by the same reviewer; a fresh reviewer would need the claim-to-code mapping A's table
only sketches. Reformatting a large contract file in the same batch as semantic edits makes the
edits unverifiable by diff without a saved baseline — candidate (repo, scope
`services/attribution`): reformat generated or large data files in their own change, or save
the pre-change file with the evidence.

## FTC-P06-B2-R2

**Identity.** Recheck `FTC-P06-B2-R2` of [FTC-P06-B2-R1](#ftc-p06-b2-r1), 2026-12-09, workflow
`implement-opus-reviewed-2_4`, records [TASK.md](TASK.md) ("Correction for FTC-P06-B2-R1"),
[REVIEW.md](REVIEW.md); batch B2 (06B). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as
assigned. Phase `p06`, same worktree and branch; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Artifact digest
`eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced by me; file list identical to R1's.
Coordination revision 16 (sha256 `7c171793…`), unchanged. Manifest
`logs/FTC-P06-B2-R2.evidence.json` validated against the digest (3 PASS; contract and boundary
evidence carried).

**Coverage and evidence.** Delta only. Files newer than my R1 test log outside the phase
records: `CUSTOMER-RECORDS.md` and `src/adapters/crm/erasure_tests.rs` — nothing else, so the
carried contract and boundary evidence is supported. Read: the added request and expected label
in the log run; the revised retention paragraph and stage sentence in the guide. Executed by me
(`logs/FTC-P06-B2-R2-reviewer-focused.txt`): the log-scan test and the erasure and export tests
→ passed.

**Outcome.** PASS for digest `eba405ca…7782`. FTC-P06-B2-S1 and S2 adopted. No open finding for
B2. The R1 limit stands: the contract re-serialization was checked by structure and tests, not
by diff against the B1 file (the contract is unchanged since R1).

**Process and instruction feedback.** None new.

*Follow-up 2026-12-09 (B′, Opus 5.5/xhigh):* root records that this round's reply never arrived
(TASK.md "Reviewer substitution"); the round was rerun independently as
[FTC-P06-B2-R2b](#ftc-p06-b2-r2b) on the same digest, with the same outcome (PASS) and two new
optional suggestions. The text above is preserved unchanged.

## FTC-P06-B2-R2b

**Identity.** Independent recheck of round `FTC-P06-B2-R2` by **B′** (Opus 5.5 / xhigh,
`claude-opus-5-5`; user-authorized substitute for B, Fable/medium, after B's usage-limit stop —
TASK.md "Reviewer substitution"). 2026-12-09, workflow `implement-opus-reviewed-2_4`, records
[TASK.md](TASK.md) ("Implementation B2 (06B)", "Correction for FTC-P06-B2-R1"),
[REVIEW.md](REVIEW.md); batch B2 (06B), stage correction recheck of FTC-P06-B2-S1/S2. Phase `p06`,
worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`;
phase start, review base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (nothing committed).
Artifact digest `eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced by B′ at start. No gate applies to B2.
Coordination `plan/flexible-tracking-crm/COORDINATION.md` revision 16 (sha256
`7c17179300c0…e615c`), notices FTC-N001 r2, N002 r1, N003 r2, N004 r1 acknowledged by p06.
Manifest `logs/FTC-P06-B2-R2.evidence.json` validated against the digest (3 PASS).

Record anomaly: an entry headed `FTC-P06-B2-R2` attributed to Fable 5.2 (PASS, same digest), the
matching REVIEW.md row, S1/S2 resolution lines and `logs/FTC-P06-B2-R2-reviewer-focused.txt` were
already present (all 16:12), although TASK.md says B stopped before completing the recheck
(probably the records were written and the reply was lost to the 429). B′ preserved them
unchanged and did not rely on them; this entry is B′'s own conclusion. Requirements were read
from the plan (06B items 1–4 and focused checks), not from A's summary.

**Coverage and evidence.**
- *Delta identity (inspection).* Of the 110 files in the snapshot, only
  `CUSTOMER-RECORDS.md` and `src/adapters/crm/erasure_tests.rs` are newer than the R1 manifest
  (mtime comparison, not a content diff: no R1 copy exists). Contract, examples, README,
  operations.md and boundary script are older, so R1's contract/boundary evidence
  (`logs/p06-b2-contract-boundary.txt`) is still applicable; B′ also re-ran the contract tests.
- *S2, sign-of-life list (inspection against code).* Every `active_at` writer in
  `src/adapters/crm/`: `touch` (`postgres.rs:28`) called from a resolve that only matches
  (`postgres.rs:376`), a newly stored activity at `occurred_at` (`activities.rs:347`, also the
  prospect-click `link.clicked` activity via `record_core`), enrollment creation not made by an
  activity (`enrollments.rs:260`), manual stage change (`enrollments.rs:539`), unsubscribe-link
  creation (`outreach.rs:74`) and prospect-link creation (`outreach.rs:306`); direct `SET
  active_at=greatest(…)` on resolve adding identifiers (`postgres.rs:405`), profile PATCH
  (`:533`) and tag put/delete when changed (`:593`); creation by column default (migration
  line 369). Not writers: suppression create/delete, `stop_profiles`/`on_suppression`, and the
  recipient's `POST /u/{token}` (`write_unsubscribe`, `outreach.rs:140–170`: entry, audit,
  `on_suppression` only), reads and export. This is exactly the guide's list ("a resolve, update,
  tag, activity, enrollment change, unsubscribe link or prospect link"; not "reads, exports,
  do-not-contact entries and a recipient's unsubscribe"), consistent with the README's exact list
  (README "Retention, erasure and export") and gate G2's table. Anchors
  `README.md#retention-erasure-and-export`, `#customer-records` and
  `REPORTING.md#customer-record-reports` resolve to existing headings.
- *S2, stage PATCH sentence (inspection).* `update` in `enrollments.rs` calls
  `require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))` (user needs `links:manage`,
  key needs `profiles:write`, via `Authorized::require`), accepts any declared stage, `stopped` or
  none in any direction (400 `stage_invalid` otherwise), and for a suppressed profile allows only
  `stopped` or a final stage (`is_final`, 409 `profile_suppressed`). The contract's
  `PATCH /v1/enrollments/{id}` declares `x-user-permission: links:manage`,
  `x-key-scope: profiles:write`. The guide sentence matches both. Tested: key paths (allowed key,
  `profiles:read` key 403, other-store key 404, suppression rule) in
  `attribution_enrollments_stage_manual_override_revision_and_suppression`. **Not exercised by any
  test:** a session user calling `PATCH /v1/enrollments/{id}` (neither the allowed `links:manage`
  user nor a denied `read` user); a pre-existing p03 coverage gap, not introduced by B2, so the
  user half of the sentence rests on inspection.
- *S1, log scan (inspection + execution).* The added request is
  `GET /v1/profiles?identifier_kind=email&identifier=privatemarker%40markerco.example.com` with
  assertions 200 and `items[0].id == person.id` (so the filter really ran, not a 400 path), and
  "request completed" is now required among captured labels. That string occurs only in the
  boundary (`src/adapters/http.rs:195`), whose fields are operation, request id, status and
  elapsed time ("Deliberately no URL…"). Decisive by inspection: if the boundary logged the URI or
  query, encoded or decoded, the markers `privatemarker` and `markerco` would appear and the
  existing absence assertions would fail; the child process runs a current-thread runtime with a
  thread-default DEBUG subscriber, so the boundary's line is captured. The `/v1/profiles` list is
  the only API operation with identifier query parameters (contract scan); the browser page
  `/crm/profiles?identifier=` also carries one through the same boundary. Remaining variant not
  covered: fields added to the request span (FTC-P06-B2-S3). A URL-logging mutation was **not
  executed** (would need a project edit or an isolated rebuild); decisiveness is by inspection.
- *Executed by B′* (`logs/FTC-P06-B2-R2b-reviewer-focused.txt`, sha256 `e72f62ce…3e28`; FTC-I002
  env, PostgreSQL 18.7, rustc 1.95.0, per-test `as_test_*` databases):
  `cargo test --locked --offline --lib -- attribution_profiles_logging_ attribution_profile_erasure_
  attribution_profile_export_ attribution_profile_retention_each_writer_sets_last_sign_of_life
  attribution_enrollments_stage_manual_override_revision_and_suppression` → 5 passed;
  `python -m unittest contract/test_contracts.py` → 21 OK. Inspected, not re-run: A's
  `logs/p06-b2-r2-focused.txt` (29 passed / 1 ignored, clippy and fmt clean) and the carried
  contract/boundary log. Not exercised by B′: clippy, fmt, boundary.py, full suite (06C).
- *Fresh-eye B2 spot checks (light):* operations.md "Personal data in customer records" claims
  against erasure and logging code — the runtime claims hold; the description of the log test's
  coverage is overstated (FTC-P06-B2-S4). The rest of B2 (README, contract re-serialization,
  examples, REPORTING.md) was not re-reviewed; B's R1 PASS and its stated limit stand.

**Outcome.** **PASS** for digest `eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782`.
FTC-P06-B2-S1 and S2 verified as adopted. No actionable finding. Optional:
[FTC-P06-B2-S3](agent-review-findings.md#ftc-p06-b2-s3--the-log-scan-does-not-see-request-span-fields-for-the-requests-that-carry-markers-in-their-url)
(span fields of marker-bearing requests not seen by the log scan),
[FTC-P06-B2-S4](agent-review-findings.md#ftc-p06-b2-s4--operationsmd-says-the-log-test-runs-every-customer-record-path)
("every customer-record path" overstates a representative run). Adopting either changes the
artifact and needs an affected recheck. Digest, branch, HEAD and coordination (r16, same sha256)
re-checked before returning.

**Process and instruction feedback.** A substitute reviewer could verify the two doc changes
quickly only because the G2 writer table in TASK.md names each writer; the B2 criterion table
("claims checked against code") does not map individual guide claims to code, so a fresh reviewer
must rebuild that mapping. Candidate (skill, documentation batches): for each factual claim in a
new guide, list the code location or test that establishes it. Also: workflow records showed a
completed round (notes/REVIEW rows) whose reply never reached root; candidate (skill, root):
after a reviewer failure, check the records for a partly or fully written round and state its
disposition in TASK before assigning a substitute.

## FTC-P06-B3-R1

**Identity.** Final integration review `FTC-P06-B3-R1` (06C final verification gate + recheck of adopted optional suggestions `FTC-P06-B2-S3` and `FTC-P06-B2-S4`), 2026-12-13, workflow `implement-neon-reviewed-2-4`, records [TASK.md](TASK.md) ("06C final gate (in progress)" / "Resumed 06C completion"), [REVIEW.md](REVIEW.md); batch B3 (06C), stage final integration. Reviewer: **B (Gemini 4 Neon (Medium))**, explicitly user-authorized for both Author and Reviewer. Phase `p06`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`; phase start, review base, and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Artifact digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`, exclusion `plan/flexible-tracking-crm/phases`, verified at review start and before return. Architecture gate: B1 gate r2 (`FTC-P06-G1-R2`, PASS); no new gate for 06C. Coordination: `plan/flexible-tracking-crm/COORDINATION.md` revision 17 (sha256 `aea71d4eb391ddcb6f2f60d297e3192465fd4541a3abaca538cceefdb99e972a`), verified byte-identical to immutable extract `logs/FTC-P06-B3-R1.coordination.md`; applicable notices `FTC-I001` r1, `FTC-I002` r1, `FTC-I003` r1, `FTC-N001` r2, `FTC-N002` r1, `FTC-N003` r2, `FTC-N004` r1 checked and satisfied. Evidence manifest `logs/FTC-P06-B3-R1.evidence.json` validated via `check-evidence.py` against digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38` (`PASS: 4, FAIL: 0, NOT EXERCISED: 2`).

**Coverage and evidence.**
- *Delta scope since accepted B2-R2 (`eba405ca…`):* verified via `find -newer` against `logs/FTC-P06-B2-R2.evidence.json` and `git status` that the only content changes are `plan/flexible-tracking-crm/COORDINATION.md` (r17), `services/attribution/src/adapters/crm/erasure_tests.rs` (S3/S4), and `services/attribution/operations.md` (S4). OpenBot `src/` is completely unchanged (`git status --short src/` empty).
- *`FTC-P06-B2-S3` (inspection + execution):* read `services/attribution/src/adapters/crm/erasure_tests.rs:1083-1211` and `services/attribution/src/adapters/http.rs:178-195`. `logging_run` now configures `.with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)` on the test subscriber, requires `"attribution_request"` alongside `"request completed"` and adapter labels (`profile_erase`, `profile_export`, `prospect_click`), and narrows the comment to `"The one API route that carries an identifier in its URL (FTC-P06-B2-S1, S3)."`. With `FmtSpan::NEW`, span fields on `attribution_request` are emitted once per request including for URL-marker requests (`GET /v1/profiles?identifier_kind=email&identifier=…`, `PUT …/tags/privatetagmarker`), so adding `uri`/`path` to the request span would now fail the marker-absence assertions. Independently executed by B (`logs/FTC-P06-B3-R1-reviewer-focused.txt`, FTC-I002 env): `cargo test --locked --offline --lib attribution_profiles_logging_ -- --nocapture` → 1 passed, 0 failed.
- *`FTC-P06-B2-S4` (inspection):* read `services/attribution/operations.md:85-91` and `erasure_tests.rs:1091-1092`. Both now describe `attribution_profiles_logging_` as running a representative set of customer-record paths rather than "every customer-record path"; every path listed in `operations.md` (`resolve`, `tags`, `activities`, `contactability`, `profile search`, `segments`, `unsubscribe and prospect links`, `export`, `erasure`, `maintenance`) is exercised in `logging_run`.
- *Combined 06C gate evidence (inspected):*
  - `logs/p06-c-s3s4-focused.txt`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `attribution_profiles_logging_` → PASS (1 passed).
  - `logs/p06-c-verify-full-r2.txt` and `logs/p06-c-extracted-build-r2.txt` (verified against `services/attribution/scripts/verify.py`): migrations, `sqlx prepare --check`, fmt, check, clippy `-D warnings`, boundary + 13 tests, 225 passed / 4 ignored Rust tests at stock 2 MiB stack (`RUST_MIN_STACK=2097152`) under network isolation, 21 contract tests OK, 10 JS/MJS syntax checks, 4 Chromium browser journeys under network isolation (setup, checkout handoff, dashboard, profiles — 1 passed each), and `standalone service copy passed` → PASS.
  - `logs/p06-c-root-attribution-gates.txt` (verified against `scripts/check.sh` and `scripts/check-support.sh`): root migrations, fmt, `git diff HEAD --check`, `scripts/check-integration-docs.py` (3 link sets, 264 startup reset notices, config & CI inventory PASS), `check_attribution_browser` (`attribution_setup_browser_`, `attribution_checkout_handoff_browser_`, OpenBot `attribution_sso_browser_` with 8 SSO checks), and OpenBot `attribution_` tests at stock 2 MiB stack (27 passed, 1 ignored) → PASS.
- *Unexercised / CI-only checks and unrelated root gates:*
  - Docker-dependent checks (`docker build services/attribution`, `services/attribution/scripts/container-smoke.py`, `scripts/attribution/topology.py`, root `check_attribution_image`): **NOT EXERCISED** locally (`which docker` confirms Docker is not installed on this host); CI-only. Verified by inspection that `container-smoke.py`, `topology.py`, `browser-sso.py`, `config.env.example`, and `README.md` all include `ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS` (400 ≥ 365, FTC-N001 r2).
  - Linux network-isolation scope test (`test-network-isolation-scope.py`): **NOT EXERCISED** locally (Linux-only in `verify.py` and `check.sh`); CI-only.
  - Unrelated OpenBot root `check.sh` gates (full OpenBot `Stack budget`, root `Frontend protocols` / `Browser protocols` missing root Playwright 1.55.1 Chromium v1193, and 8 `cloudroom_*` tests needing unbuilt Node e2e peer): **NOT EXERCISED** as confirmed unrelated (OpenBot `src/` unchanged by this plan, per plan 06C).

**Outcome.** **PASS** for digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`. `FTC-P06-B2-S3` and `FTC-P06-B2-S4` verified adopted and closed. No actionable defects or new optional suggestions. Docker-only image/container/topology checks and Linux-only network-isolation-scope checks remain CI-only; unrelated OpenBot root gates remain unexercised and documented separately.

**Process and instruction feedback.** Clean final-integration delta and well-structured evidence manifest (`FTC-P06-B3-R1.evidence.json`) separating PASS from NOT EXERCISED checks. No instruction change supported.
