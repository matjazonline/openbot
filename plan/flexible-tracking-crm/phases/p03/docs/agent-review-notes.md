# FTC p03 — reviewer notes (B)

## FTC-P03-G-R1

**Identity.** Review round `FTC-P03-G-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`.
Records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch B1 (03A+03B), stage architecture gate.
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p03`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`; HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; base is the accepted p02 tree (digest
`bcbbcbf3…8cee6`, not recomputed: this round reviews decisions). Gated decisions G1–G9 and the
verification plan, decision revision r1; immutable copy
[logs/FTC-P03-G-R1.gate.md](logs/FTC-P03-G-R1.gate.md), diffed against TASK.md before returning.
Coordination `plan/flexible-tracking-crm/COORDINATION.md` revision 5 (sha256 `2e066d45…54fda7`):
FTC-I001..I003 r1 present and unchanged, FTC-N001 r2 (targets p06), p03 row added. TASK.md cites
revision 4 (S4).

**Coverage and evidence.** Requirements read: `03-stages-and-enrollments.md` in full; the README
access table (from p01); both AGENTS files. Later phases searched for what they need from this
layout: 04 (public unsubscribe stops enrollments; a click enrolls with a variant through the
service), 05 (cohort by campaign and `entered_at`; flow from history), 06 (history and activities
expire independently; erasure removes enrollments and history). Code read this round (inspection
only; nothing executed): `src/adapters/retention/mod.rs` (`claim`, `batch`, timeouts, budget), the
catalog router's campaign routes. Reused from p01/p02 reviews: `record_core`, `suppress`,
`SUPPRESSED`, `Authorized::begin`/`lock_tenant` on every write path, the purge loop, the
`attribution_ads` campaign-scoped key, the `email_domain` index, `NATURAL_RETRY`.

Decisions challenged, as asked:
- *G1 tenant lock plus row lock*: holds. Every write path takes the tenant row; the maintenance
  batch takes the same row itself. The extra enrollment lock costs nothing and satisfies 03B.3.
- *G6 list position only*: accepted as the correct reading. The plan's competing check ("the
  latest in list order regardless of arrival order") is only satisfiable if movement is the
  maximum list position; comparing `occurred_at` would make the result depend on arrival. The
  "position 0" rule for a stage no longer in the list is unreachable while removal is refused.
- *G5 implicit enrollment at `stopped`*: consistent with 03A.4. The `service` kind is not (F4).
- *G8 marker and budget*: the marker lacks a resume position (F1); a later-attached identifier is
  uncovered (F2). Sharing the budget and running before pruning is fine once each pass is bounded.
- *G2 no foreign key on `activity_id`*: sound; a key would either block activity pruning or need
  SET NULL against the cause CHECK (S4 for the contract wording).
- *G3 separate route*: sound; no route conflict with the catalog (`/v1/campaigns/{id}` only), it
  lets a key with `definitions:write` in while catalog campaigns stay user-only, and keeps receipts
  out. Lost-update risk noted (S1).
- *G7 equal PATCH returns 200 without a bump*: consistent with 03B.7 ("an unchanged stage writes
  none"). Ordering note S3.
- *Uniformity test*: F5.
- Read paths vs indexes: F3.

Verification plan compared with the plan's three focused-check lists: all named cases present;
gaps in F5.

Reviewed lightly: phases 04–06 (search only); the catalog adapter beyond its router; no contract
file opened.

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P03-G-F1 (medium),
FTC-P03-G-F2, FTC-P03-G-F3 (low-medium), FTC-P03-G-F4, FTC-P03-G-F5 (low). Optional:
FTC-P03-G-S1…S4. All in [agent-review-findings.md](agent-review-findings.md). G1, G4, G6, G7 and
G9 need no change beyond the linked findings.

**Process and instruction feedback.** Gate warranted and well sized; the list of decisions to
challenge in the request was useful. Recurring gate defect across three phases: a query or
maintenance path without a serving index and a bound per pass (FTC-P01-G-F1, FTC-P02-G-F3,
FTC-P03-G-F1, F3). Candidate instruction (scope `services/attribution`, not adopted): a gate that
adds a table or a maintenance step lists every query path with its index and states what bounds
one pass.

## FTC-P03-G-R2

**Identity.** Correction recheck `FTC-P03-G-R2` of [FTC-P03-G-R1](#ftc-p03-g-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1,
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p03`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision
revision r2 (amends r1): immutable copy [logs/FTC-P03-G-R2.gate.md](logs/FTC-P03-G-R2.gate.md).
The r1 section of TASK.md still matches `logs/FTC-P03-G-R1.gate.md`. Coordination revision 5
(sha256 `2e066d45…54fda7`), unchanged: FTC-I001..I003 r1, FTC-N001 r2.

**Coverage and evidence.** Recheck by finding ID; inspection only. One code check made: a search
of `services/attribution/src` shows one statement inserting into
`attribution_profile_identifiers` (`insert_identifier`, `src/adapters/crm/postgres.rs:209-216`)
with two callers, both in `apply` — the claim F2's fix rests on. R1 evidence reused. The pre-gate
draft `src/application/crm/enrollments.rs` was not reviewed. Dispositions in
[agent-review-findings.md](agent-review-findings.md): F1–F5 fixed, S1–S4 adopted. One new
low-severity point from the F1 answer: FTC-P03-G-F6 (a pending entry that stops nothing waits 60
seconds between passes).

**Outcome.** PASS for decision revision r2 (G1–G9 and the verification plan as amended).
FTC-P03-G-F6 (low) stays open: it refines the reschedule rule inside G8 without changing the
protocol, schema or contracts, so A settles it in the implementation (amending the G8 text in
place as a recorded note) and B checks it at batch review. Carried to batch review: the captured
plans and index decision (F3); the attach-time stop covers both callers and rolls back with the
savepoint on a lost insert; the seeded sample runs through `assign_variant`; `stop_after`
ordering uses the same collation as the index; overshoot of the row budget is as stated; draft
aligned to r2.

**Process and instruction feedback.** One correction round. The F1 fix introduced a smaller
liveness gap (F6): a fix that bounds work per pass should also say what schedules the next pass.
No new instruction candidate beyond the one recorded in R1.

## FTC-P03-B1-R1

**Identity.** Batch review `FTC-P03-B1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation (batch B1)"), [REVIEW.md](REVIEW.md); batch B1 = whole
phase (03A+03B). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p03`,
worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`;
git base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted; phase start
is the accepted p02 tree. Artifact: the request named digest `60bcf311…1507`; my first
recomputation gave `2dc5c289a216d20b0fa2318a2cd717e8b7314149b7dd4228ac5fe79b15bf3c4b`, and the
coordinator then confirmed that digest (one learning file added, no code change). I reviewed
`2dc5c289…3c4b`, exclusion `plan/flexible-tracking-crm/phases`, and reproduced it again after my
checks. The p03 delta is the file-list difference from `../../p02/docs/logs/FTC-P02-B1-R1.snapshot.txt`
plus the stage/enrollment parts of files changed in both phases (no commit boundary). Gate
decisions r1+r2 and the in-place F6 amendment (`logs/FTC-P03-G-R1.gate.md`,
`logs/FTC-P03-G-R2.gate.md`); amendments A1–A3 are outside the gated text and were reviewed here.
Coordination revision 5 (sha256 `2e066d45…54fda7`), unchanged: FTC-I001..I003 r1, FTC-N001 r2.
Evidence manifest: valid for the superseded digest only (FTC-P03-B1-F2).

**Coverage and evidence.** Read in full: `src/application/crm/enrollments.rs` (code),
`src/adapters/crm/enrollments.rs`, the three hooks (`record_core` stage hand-off,
`insert_identifier` → `on_identifier`, `suppress` → `on_suppression`), the maintenance `batch`,
the migration's campaign columns, widened identifier index, suppression columns, three new tables
and their indexes, the purge order, the query-plan section of plan file 03, the new learning
file. Tests read line by line: the chain/entered-stages helper and the domain-maintenance test;
others taken from the mapping (stage lists, creation, competing enrollments, uniform assignment,
reads, movement, manual, exact entry, late attach, competing activities, entry vs activity,
history, lifecycle). Contract: the seven new operations inspected by script; three statements
located (campaign required for stage filters, `profile_suppressed`, `activity_id` after
retention); schemas not read; no structural diff against the p02 contract was possible.

Executed by me (FTC-I002 environment, 2 MiB stack, per-test databases;
`logs/FTC-P03-B1-R1-reviewer-focused.txt`): `attribution_enrollments_` 17 passed; and the p01/p02
families the hooks touch — `attribution_suppressions_` 2, `attribution_profiles_resolve` 4,
`attribution_activit` 15, `attribution_retention` 6 — all passed. `contract/test_contracts.py`
15 OK and `scripts/boundary.py` passed (`logs/FTC-P03-B1-R1-reviewer-contract-boundary.txt`).
Not executed by me: full suite (A's log: 172 passed, 3 ignored), clippy, `verify.sh foundation`.

Items the request asked for:
- A1 (campaign-stage index widened with the list order): accepted; one index serves the ordered
  list and the removal check, and the recorded plans show both.
- A2 (`stage` and `entered_stage` require `campaign_id`): accepted; stage tokens are per campaign
  and the contract states it.
- A3 (derived entered-stages table): acceptable on the measurements, written idempotently in the
  history transaction and in the stop statement, purged first; but it needs a notice (F1).
- Attach-time stop: one insert site, both `apply` callers go through it, inside the resolve
  savepoint (a lost insert rolls the stop back with everything else — by inspection; not tested).
- `stop_after`: plain text comparison against the index column, no COLLATE on either side.
- Indexes: every enrollment and history index has a recorded plan that uses it; sizes recorded.
- `enrollments.rs` (application) matches r2: no `service` kind, equality before revision,
  `advances` by list position.
- F6: fixed and tested (see the finding's history).
Also confirmed: stage movement happens only after a new activity insert; implicit enrollment
carries the activity's actor and the creation row its `activity_id`; a suppressed profile is
enrolled at `stopped` on both paths; manual changes out of `stopped` are refused while suppressed;
every statement repeats company and store; a key's store is authoritative; history is written
only when the locked row's old and new stage differ; no new log line carries data.

**Outcome.** Changes required, neither in code: FTC-P03-B1-F1 (low-medium, notice for the derived
table) and FTC-P03-B1-F2 (low, manifest bound to the old digest). Optional: FTC-P03-B1-S1, S2.
FTC-P03-G-F6 closed. No defect found in the stage protocol, stopping, history, authorization or
scoping. Recheck scope: the notice text, the new digest and manifest; the code review stands if no
service file changes.

**Process and instruction feedback.** Batch size fine (about 2,500 new lines). The digest moved
after the freeze for the second time because a learning was saved late (FTC-P01-B1-F1); the
candidate instruction recorded there now has two instances. New candidate from F1: an amendment to
gated schema made during implementation lists the later phases that must maintain it and issues
its notice before review.

## FTC-P03-B1-R2

**Identity.** Correction recheck `FTC-P03-B1-R2` of [FTC-P03-B1-R1](#ftc-p03-b1-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1.
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p03`, same worktree and
branch; base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Artifact digest
`24527d86d6b50615ee1d2c774f58a75c51b8647e41bbecaa43e1beca2d0e7634`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced by me; file list equals
`logs/FTC-P03-B1-R2.snapshot.txt` and the list I reviewed in R1. Coordination revision 6 (sha256
`7fa443aa…`): FTC-I001..I003 r1 unchanged, FTC-N001 r2, new FTC-N002 r1 (p03 → p05, p06).
Manifest `logs/FTC-P03-B1-R2.evidence.json` validated against the digest (4 PASS).

**Coverage and evidence.** Delta only. Files newer than my R1 test log, outside the phase records
and the Trail cache: `plan/flexible-tracking-crm/COORDINATION.md` and
`services/attribution/README.md` — nothing else, so no service source, test, migration or
contract file changed and the R1 code review and my R1 test runs still apply. Read: the full text
of FTC-N002 r1 and the added README sentence. Nothing executed this round.

**Outcome.** PASS for digest `24527d86…7634`. FTC-P03-B1-F1 and F2 fixed; S1 accepted as is with
the README statement; S2 not adopted with a recorded reason. No open finding for p03.

**Process and instruction feedback.** Small recheck; the request listed exactly what changed and
it matched. No new instruction candidate.
