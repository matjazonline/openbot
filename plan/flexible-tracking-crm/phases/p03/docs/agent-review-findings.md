# FTC p03 — reviewer findings (B)

Shared context unless stated: date 2026-12-09; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (03A+03B); stage architecture gate; review round
[FTC-P03-G-R1](agent-review-notes.md#ftc-p03-g-r1); reviewer Fable 5.2 (`claude-fable-5-2`), effort
medium as assigned; phase `p03`; worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`;
reviewed object: gate decisions G1–G9 and the verification plan, decision revision r1, immutable
text in [logs/FTC-P03-G-R1.gate.md](logs/FTC-P03-G-R1.gate.md); code context: commit
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the accepted p01+p02 working tree (digest
`bcbbcbf3…8cee6`). No p03 code exists. Paths relative to `services/attribution/`. All defects here
originate in the gated decision text.

## FTC-P03-G-F1 — Domain stopping has no resume position; a large domain makes maintenance fail

- Classification: actionable defect, medium, architecture/recovery (G2, G8).
- Evidence: G8 marks a domain entry `stop_pending` and each maintenance pass "stops up to the
  remaining budget of non-final enrollments of profiles with an email identifier in a pending
  domain", clearing the flag when a pass finds fewer than its budget. The marker is a boolean, so
  every pass starts from the beginning of the domain. Once most profiles of the domain are
  stopped, final, or not enrolled, a pass must walk every email identifier of the domain to find
  the few that remain, and the last pass always walks all of them. The batch runs with
  `SET LOCAL statement_timeout='2s'` (`src/adapters/retention/mod.rs:70`) in one transaction that
  also holds the tenant lock and, per G8, runs before pruning. For a domain with enough addresses
  the statement exceeds 2 s on every pass: the batch fails, `stop_pending` is never cleared, and
  the tenant's retention pruning in the same transaction never runs either. The plan asks for
  "bounded batches" (03B.6) and phase 06 for "a poison tenant not blocking others" and bounded
  per-tenant work.
- Required: bound the work per pass by identifiers examined, not by enrollments changed, and
  record where the pass stopped: a resume position on the entry (for example the last profile id
  examined) with an index that serves `(company_id,store_id,email_domain, <position column>)`,
  cleared with the flag when the domain is exhausted. Say what happens to an address added to the
  domain behind the position (see F2). Test: a domain with more email identifiers than one pass
  examines, most of them without an open enrollment, completes in several passes and each pass
  examines a bounded number; pruning still runs for the tenant while stops are pending.
- Instruction lesson: observation — third instance of a query path not matched to an index and a
  bound (FTC-P01-G-F1, FTC-P02-G-F3). Candidate recorded in p02 notes.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): fixed in the decision — `stop_after` resume position, identifier index widened to `(company_id,store_id,email_domain,value)`, each pass reads at most K identifiers in value order, one entry per batch, flag cleared when a pass reads fewer than K. An address added behind the position is covered by F2's attach-time stop. Remaining liveness point split out as FTC-P03-G-F6.

## FTC-P03-G-F2 — Enrollments are not stopped when a suppressed identifier is attached later

- Classification: actionable defect, low-medium, requirements/invariant (G5, G8).
- Evidence: G8 stops enrollments when an entry is added (in the transaction or by maintenance) and
  G5 starts a new enrollment at `stopped` for a suppressed profile. Nothing covers the third
  order: the entry exists first, the profile is already enrolled and open, and then resolve
  (p01, `src/adapters/crm/postgres.rs` `apply`, one-owner branch) attaches the suppressed
  identifier — or an address in a suppressed domain — to that profile. The profile's
  `contact_status` becomes `suppressed` at once, but its enrollments stay open and keep appearing
  in "who to contact next" lists, which is the one thing `stopped` exists to prevent (03B.6). The
  plan lists only the two triggers, so this is a gap the gate should close or state, not silently
  inherit.
- Required: either stop the profile's open enrollments in the resolve transaction when it adds an
  identifier and the profile is then suppressed (same helper as G8, `cause=suppression`), or record
  the limitation in the gate, the contract and the README with the reason. Whichever is chosen,
  test it.
- Related, same class: G7 lets a manual PATCH move an enrollment out of `stopped` while the
  profile is still suppressed. The plan's example is reopening *after* the entry was lifted. State
  whether that is refused (409) or allowed, and test the stated behavior.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): fixed in the decision — attach-time stop in `insert_identifier` (B confirmed by search that it is the only statement inserting into `attribution_profile_identifiers`, called twice from `apply`); manual move out of `stopped` while suppressed is 409 `profile_suppressed`; tests named.

## FTC-P03-G-F3 — Enrollment read and check paths are not matched to indexes

- Classification: actionable defect, low-medium, architecture/performance (G2, G4, G9).
- Evidence: G2 indexes enrollments by `(company_id,store_id,profile_id)` and
  `(company_id,store_id,entered_at DESC,id DESC)`, plus the unique
  `(company_id,store_id,campaign_id,profile_id)`. The main list in the plan is by campaign and
  stage ("who to contact next"); ordered by `entered_at` it walks the store's enrollments with a
  filter, or sorts a campaign. The G4 `stage_in_use` check (`EXISTS … campaign AND stage`) scans
  the whole campaign when no enrollment holds the stage, which is the case in which removal is
  allowed. Phase 05's cohort view selects enrollments of one campaign by `entered_at`. All run
  under the tenant lock.
- Required, as in p02: list each query path with the index that serves it, and either add an
  index led by `(company_id,store_id,campaign_id,…)` that serves the campaign list, the in-use
  check and the phase 05 cohort, or capture plans at a stated volume with a decision rule before
  adding one. Include the `entered_stage` filter and the G8 statements.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): fixed in the decision — every path listed with its index (enrollments a–d, three history indexes), plans to be captured at a stated volume with a rule. Batch review to read the plans and the recorded decision, including whether all four enrollment indexes earned their place.

## FTC-P03-G-F4 — `service` actor kind with another actor's id

- Classification: actionable defect, low, schema clarity (G2, G5, G6).
- Evidence: G2 stores `actor_kind = service` for an implicit enrollment and says "it then carries
  the activity's actor". An `actor_id` whose kind says `service` but whose value is a user or key
  id cannot be interpreted. The history row for that creation (`cause=enrollment`, actor required)
  inherits the same ambiguity, and nothing links the implicit enrollment to the activity that
  caused it. Phase 04 adds a true service writer (a click) with no user or key at all.
- Required: store the activity's real actor kind and id, and mark the origin separately — for
  example allow `activity_id` on the `cause=enrollment` history row for implicit creation, or add
  an origin column. Leave `service` (with its own rule for `actor_id`) to phase 04, where a real
  service actor exists.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): fixed in the decision — no `service` kind; the activity's real actor is stored; the creation history row carries the causing `activity_id`; CHECK restated.

## FTC-P03-G-F5 — The uniformity test does not run the production assignment

- Classification: actionable defect, low, verification (G5, verification plan).
- Evidence: the plan asks to "check the assignment is close to uniform over a large sample with a
  fixed test seed". The plan tests the pure `pick(len, r)` with a seeded generator while the
  database path draws `r` from `Uuid::new_v4()`. That proves modulo arithmetic, not the
  assignment. (Also: a version-4 UUID has 122 random bits, six are fixed; the bias claim should say
  so. It remains negligible.)
- Required: make the random source a parameter of the production assignment function (as p01 did
  with the `between` seam in `resolve_core`), pass OS randomness in production, and run the large
  seeded sample through that function against real enabled/disabled ads, so the same code selects
  the candidates and picks. Keep the mapping note about what the seed does not cover.
- Also for the verification plan: name the three `NATURAL_RETRY` additions (`PUT` stages, `POST`
  and `PATCH` enrollments) with their basis; add deleted-company refusal on the new routes;
  `stop_pending` cleared after the last pass and dropped by a lift; a suspended company's pending
  stops resume after reactivation or are stated as by inspection.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): fixed in the plan — `assign_variant` takes the random value as a parameter and the seeded sample runs through it against real ads in the database; the verification additions are named.

## Optional suggestions (do not block acceptance)

### FTC-P03-G-S1 — A precondition on the stage-list `PUT`
Optional, low. G3 makes `PUT` a whole replacement with last writer wins. Two agents that each read
the list and append one stage lose one append silently. Types and profiles carry a revision; a
`revision` (or the previous list) on this `PUT` costs one column now and a contract change later.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): adopted in r2 (`stages_revision`, equality first).

### FTC-P03-G-S2 — Named disabled ad
Optional, low. G5 refuses a named variant that is disabled. The plan restricts *assignment* to
enabled ads; phase 02 accepts disabled campaigns and ads on activities because they record the
past. Either is defensible; say which and why in the contract.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): adopted in r2 (reason recorded).

### FTC-P03-G-S3 — A retry of a manual change
Optional, low. With the G7 order (revision first, then equality), a retry after a lost response
returns 409 although the stage already equals the request. Checking equality first (equal → 200
whatever the revision) would make the retry return its original outcome and changes nothing else.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): adopted in r2.

### FTC-P03-G-S4 — Record housekeeping
Optional, low. TASK.md says coordination revision 4 was checked; the authority is at revision 5
(p03 row added, no rule change). The contract should say that a history row's `activity_id` may
name an activity that retention has already removed (G2, no foreign key — the decision itself is
sound). Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-G-R2 against decision revision r2 (logs/FTC-P03-G-R2.gate.md): adopted in r2.

## FTC-P03-G-F6 — A pending domain entry that stops nothing is revisited only every 60 seconds

- Context: as the header, except review round
  [FTC-P03-G-R2](agent-review-notes.md#ftc-p03-g-r2), correction recheck, decision revision r2
  ([logs/FTC-P03-G-R2.gate.md](logs/FTC-P03-G-R2.gate.md)). Introduced by the r2 answer to F1.
- Classification: actionable defect, low, liveness (G8). Does not block the gate pass; to be
  settled in the implementation and checked at batch review.
- Evidence: r2 bounds a pass by K identifiers read, and says "updated rows count against the
  budget". The batch reschedules a tenant after 1 second only when the budget was used
  (`remaining<BATCH_ROWS`, `src/adapters/retention/mod.rs:94-95`); otherwise after 60 seconds. A
  pass over 100 addresses with no open enrollment updates nothing, so a domain with many addresses
  and few open enrollments advances 100 addresses per minute: 100,000 addresses take about 17
  hours, during which open enrollments further along stay in "who to contact next" lists.
  Contactability is correct throughout.
- Required: while an entry is pending, the batch reports work (or sets the 1-second schedule
  directly), and say which. Test: a pending domain whose first pass stops nothing leaves the
  tenant due again within about a second, and the domain finishes in consecutive passes.
- Resolution history: 2026-12-09 open. 2026-12-09 FTC-P03-B1-R1 (digest 2dc5c289…3c4b): fixed — `stop_domains` counts identifiers examined and enrollments stopped against the budget and returns whether an entry is still pending; `batch` reschedules after 1 second when the budget was used or an entry is pending (`src/adapters/retention/mod.rs`); the domain test asserts a pending entry with nothing to stop stays due within seconds. Executed by B, pass.

---

# Batch B1 review (round FTC-P03-B1-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1 (03A+03B); stage batch review; round
[FTC-P03-B1-R1](agent-review-notes.md#ftc-p03-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p03`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; reviewed artifact digest
`2dc5c289a216d20b0fa2318a2cd717e8b7314149b7dd4228ac5fe79b15bf3c4b` (exclusion
`plan/flexible-tracking-crm/phases`). Paths relative to `services/attribution/`.

## FTC-P03-B1-F1 — The new derived table has no notice to the phases that must maintain it

- Classification: actionable defect, low-medium, cross-phase contract (amendment A3; not in the
  gated text — introduced during implementation under the F3 rule).
- Evidence: A3 adds `attribution_enrollment_stages_entered`, written with every history row, and
  the tests assert the invariant "entered rows = distinct non-null `to_stage` in the enrollment's
  history". `plan/flexible-tracking-crm/COORDINATION.md` (revision 5) carries no notice about it.
  Phase 06 as written (`06-…md`, items 1 and 3) expires stage-history rows by `changed_at` and
  erases a profile's "enrollments, stage history and activities": it does not know the table.
  Consequences if p06 is built from the plan alone: profile erasure fails on the foreign key from
  the table to enrollments (or leaves rows behind if deleted in the wrong order); after history
  expires the `entered_stage` filter keeps answering from rows whose history is gone, while the
  phase 05 flow built from history shrinks — the two disagree, and the invariant the p03 tests
  check stops holding. The table stores the enrollment's entry time, not when the stage was
  entered, so p06 cannot expire its rows by the history's own clock without a decision.
- The table itself is acceptable: the measured alternative read every match in the campaign
  (67 ms at 6,000; it grows with the campaign) under the tenant lock, and the write is one
  idempotent insert in the same transaction as the history row. Purge already handles it.
- Required: a cross-phase notice to p06 (and p05 if it reads `entered_stage`) stating: the table
  and its invariant; that erasure must delete its rows before enrollments; and the decided
  retention meaning — either "ever entered" outlives history (then say the invariant becomes
  "superset" after expiry and document it for users), or rows expire with history (then say what
  p06 needs, for example a stage-entry time column added now). Adding the notice changes the
  snapshot (COORDINATION.md is inside it); a recheck of the new digest is small.
- Instruction lesson: observation — a schema element added after the gate needs the same
  consumer check the gate gives. Candidate (skill): "an amendment to a gated schema during
  implementation lists the later phases that must maintain it and issues a notice before review."
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-B1-R2 (digest 24527d86…7634): fixed — notice FTC-N002 r1 (coordination revision 6) to p05 and p06 states the table, its key and index, the invariant and its two writers, the decision that "ever entered" expires with retained history, the deletion order, what p06 history pruning and erasure must do, and that p06 keeps the invariant check. Note for p06 (not a defect here): once history is pruned from the oldest end, the p03 chain helper's "first row is the creation" assertion no longer holds for old enrollments; p06 must adjust that check when it reuses the helper.

## FTC-P03-B1-F2 — The evidence manifest is bound to the superseded digest

- Classification: actionable defect, low, process/verification.
- Evidence: `logs/FTC-P03-B1-R1.evidence.json` validates against `60bcf311…1507` and fails
  against the current `2dc5c289…3c4b` ("artifact does not match the reviewed snapshot"). The only
  difference between the two artifacts is the added learning file
  `.trail/learnings/2026-12-09-attribution-crm-tests-must-use-real-mac03.md` (read by B: a fixture
  note consistent with the code; no service file is newer than the snapshot record). Same cause as
  FTC-P01-B1-F1.
- Required: issue the manifest for the digest that is accepted (after F1 it will be a third one),
  and save learnings before the freeze.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P03-B1-R2 (digest 24527d86…7634): fixed — `logs/FTC-P03-B1-R2.evidence.json` validates against the new digest (4 PASS); it reuses the R1 logs, which is supported because only COORDINATION.md and README prose changed since they were produced.

## Optional suggestions (batch B1; do not block acceptance)

### FTC-P03-B1-S1 — Pruning gets no budget while a domain entry is pending
Optional, low. A full pass uses the whole 100-row budget on identifiers examined, so
`prune::retained` runs with nothing left until the domain is finished (about one second per 100
addresses). Bounded and self-ending; reserving part of the budget for pruning, or stating the
delay in operations.md, would make it explicit. The batch also runs stops for a suspended company
(the gate said active); harmless. Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-B1-R2 (digest 24527d86…7634): accepted as is by A; the delay is now stated in the service README; any budget split left to p06.

### FTC-P03-B1-S2 — Attach-time check on a profile that was just created
Optional, low. `insert_identifier` now runs the suppression check for every inserted identifier,
including those of a profile created in the same call, which cannot have enrollments yet. Up to
eight extra statements per resolve under the tenant lock; skip when the profile is new if resolve
volume matters. Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P03-B1-R2 (digest 24527d86…7634): not adopted, reason recorded by A in TASK Status; accepted (optional).
