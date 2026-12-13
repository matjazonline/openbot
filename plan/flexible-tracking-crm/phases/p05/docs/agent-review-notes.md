# FTC p05 — reviewer notes (B)

## FTC-P05-G1-R1

**Identity.** Review round `FTC-P05-G1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`.
Records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch B1 (05A+05B; 05C is a later batch),
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p05`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch
`resume-interrupted-task`; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; base is the accepted
p04 tree (digest `5d91a7d4…7d49`, not recomputed: no artifact under review). Gated decisions G1–G6
and the B1 verification plan, decision revision r1; immutable copy
[logs/FTC-P05-G1-R1.gate.md](logs/FTC-P05-G1-R1.gate.md), diffed against TASK.md before returning.
Coordination revision 11 (sha256 `a909cfc3…`): FTC-I001..I003 r1; FTC-N001 r2 (p06); FTC-N002 r1
and FTC-N003 r2 apply to p05 and were read.

**Coverage and evidence.** Requirements read: `05-segments-and-activity-analytics.md` in full
(05C only for context); both AGENTS files. REPORTING.md was not re-read; its conventions were
taken from the existing report code. Code read this round (inspection only):
`scripts/boundary.py` literal selection and table check; `src/adapters/analytics/postgres.rs`
`report` (lock, 2-second timeout, cursor binding, optional store); `src/application/analytics.rs`
`Query::validate`. Reused from earlier reviews: profile list and projection, `SUPPRESSED`,
`seal`/`open`, `validate_attributes`, the activity, enrollment and history indexes and their
measured plans. One check executed: jsonb containment semantics on the local PostgreSQL
(`logs/FTC-P05-G1-R1-reviewer-jsonb-containment.txt`), no table touched.

Points the request asked me to challenge:
1. *G3 injection*: sound. Fragments are static literals; values are bound as text and cast; the
   placeholder renumbering touches only compiler-owned text; each table-reading leaf is a literal
   starting with `SELECT`, which is exactly what the guard selects and checks; every subquery
   repeats company and store. The planned proofs (hostile values absent from the SQL text,
   hostile data matched as data, a foreign table in a fragment caught) are the right three.
2. *G2 typed semantics*: `neq` only when the key exists — consistent and stated; ordering under
   `CASE` on `jsonb_typeof` is safe (the cast is not a constant expression); `contains` by
   `strpos`/containment is fine with a type guard. `in` leaks across types (F2).
3. *G4 variant*: correct reading (F3 asks for it to be recorded).
4. *G4 rate/funnel rules and counts*: refusals are reasonable but incomplete for channel and
   direction (F3); the two count treatments are defensible.
5. *G5 flow*: stays, entered-once, backward moves, no-stage and unlisted stages follow 05B.8;
   distinct-enrollment move counts are a recorded-needed choice (F3); FTC-N002 is respected.
6. *Tenant-lock cost*: the promised plans are not enough as written (F1).
7. *Omissions*: none found in 05A/05B beyond the findings; permissions, bounds, retry identities,
   export limits and notices map to decisions.

Reviewed lightly: REPORTING.md, `query.rs`, `export.rs` (not opened this round); phase 06.

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P05-G1-R1-F1
(low-medium), F2, F3 (low). Optional: FTC-P05-G1-R1-S1, S2. All in
[agent-review-findings.md](agent-review-findings.md). G3 and G6 need no change.

**Process and instruction feedback.** Gate warranted (generated SQL, report definitions). The
read-path gap recurs for the fourth phase; the candidate instruction (a gate that adds a read
path names its volume, index and decision rule, and the failure response) now has evidence from
every phase and is the strongest candidate for adoption from this plan.

## FTC-P05-G1-R2

**Identity.** Correction recheck `FTC-P05-G1-R2` of [FTC-P05-G1-R1](#ftc-p05-g1-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1,
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p05`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision
revision r2 (full rewritten section): immutable copy
[logs/FTC-P05-G1-R2.gate.md](logs/FTC-P05-G1-R2.gate.md). The author's retained r1 matches my r1
copy. Coordination revision 11 (sha256 `a909cfc3…`), unchanged.

**Coverage and evidence.** Recheck by finding ID, by diffing r2 against my r1 copy and reading
every changed or added line (G2 typed table, G4 store and filter rules, new G7, resolved
ambiguities, verification plan). G1, G3, G5 and G6 are unchanged by the diff and were not
re-read. Inspection only; R1 evidence reused (including the containment check, which the `in`
guard now avoids by wrapping the stored value in an array and requiring a scalar). Dispositions in
[agent-review-findings.md](agent-review-findings.md): F1–F3 fixed, S1 and S2 adopted.

**Outcome.** PASS for decision revision r2 (G1–G7, RA1–RA6 and the B1 verification plan). No open
finding. Carried to batch review: the five recorded plans and which band each fell in (and the
gate reopened if any reached 1.5 s); the timeout test really reaching SQLSTATE 57014 through the
route and the write succeeding afterwards; the typed table implemented operator by operator; RA
tests present with hand-computed expectations; the guard fixture test; REPORTING.md and contract
statements for RA1–RA6.

**Process and instruction feedback.** One correction round. The decision rule with a band that
reopens the gate is the first time a read-path gate states its own stopping condition; worth
keeping as the model for the candidate instruction recorded in R1.

## FTC-P05-G1-R3

**Identity.** Gate recheck `FTC-P05-G1-R3`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1, stage architecture gate (reopened by
the G7 decision rule after shape 4 measured 2,075 ms). Reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned. Phase `p05`, same worktree and branch; HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision revision r3: "G7 r3" plus the r3 amendments
in G4 and G5; immutable copy of the whole gate section
[logs/FTC-P05-G1-R3.gate.md](logs/FTC-P05-G1-R3.gate.md). The r3 code and migration changes were
made before this recheck (disclosed by A) and were read as part of it; no digest applies.
Coordination revision 11 (sha256 `a909cfc3…`), unchanged.

**Coverage and evidence.** Read: the G7 r3 section and the r3 lines of G4/G5;
`services/attribution/src/adapters/crm/reports.rs` in full (all fragments, `analytics_sql`,
`flow_sql`, `activity_analytics`, `flow`, the fragment guard test); the migration lines for the
enrollment unique key, the covering campaign-time index, the history foreign key and the new
history index; both statements that insert stage history. Logs inspected (execution times
compared with the gate's table, not every plan read): `p05-plans-reports-final.txt`,
`p05-plans-segments-final.txt`, `p05-plans-segments-shape1b.txt`, `p05-plans-reports-cold.txt`
(the 2,049 ms baseline), `p05-affected-r3.txt` (97 passed). Not read: the generator SQL, the
intermediate step logs, the aggregation comparison log beyond its existence. Nothing executed by
me this round; the measurements were not repeated.

Points the request asked me to challenge:
- (a) *Two-level aggregation equals the r2 definitions*: yes, by reading the SQL. Per (key,
  profile): `a` counts non-suspected activities, so `sum(a)` is `activities` and
  `count(*) FILTER (WHERE a>0)` is the number of distinct profiles with a non-suspected activity —
  a profile with only suspected clicks contributes to `suspected_clicks` and to nothing else. The
  rate flags are `bool_or(type = numerator/denominator AND NOT suspected)` per (key, profile),
  counted per key: distinct profiles with a non-suspected activity of that type, in the same
  group. The enrollment join in `base` matches at most one row (unique campaign and profile), so
  nothing is multiplied. The funnel carries each step's first time forward and requires the next
  step's first time to be at or after it (RA2). The `suspected` expression is never null.
- (b) *History foreign key and `h.campaign_id=$3`*: sound. Stage history is inserted in two
  places, both in `src/adapters/crm/enrollments.rs` (`history()` and the `stop_profiles`
  statement), and both take the campaign from the enrollment itself; an enrollment's campaign is
  never updated; retention only deletes. The constraint now enforces what the writers already
  did, so the predicate cannot drop a cohort enrollment's rows.
- (c) *Bands applied without a server restart*: acceptable for the rule as written, because it is
  disclosed and both runs are reported; it is not a cold-cache measurement, and the two shapes
  with little margin (4 and 1b) are the ones the projections must describe honestly (S1, S2).
- (d) *Projections and alternatives*: the whole-store projection (linear in the interval's
  activities, about 1.8 million) follows from the measurements, and rejecting a rollup is
  consistent with 05B.6 because distinct-profile figures do not sum. For the segment activity
  leaf one alternative is missing (S1).
FTC-N002 is unaffected: the flow still reads retained history, and the deletion order (entered
stages, history, enrollments) is unchanged by the new key.

**Outcome.** PASS for decision revision r3. No actionable finding. Optional: FTC-P05-G1-R3-S1,
S2. Carried to batch review (in addition to the R2 list): the nine analytics/flow tests reconcile
to hand-computed values under the new statement; the fragment guard test covers every fragment;
plan file 05 and REPORTING.md carry the measured table and the keep-band limits.

**Process and instruction feedback.** The decision rule did what it was written for: it stopped
the batch and forced a design change before review. Code was changed before the recheck because
each candidate had to be measured; the disclosure made that reviewable. Candidate for the skill:
when a gate's own rule requires measurement of alternatives, say in the gate that exploratory
code may precede the recheck and must be disclosed and revertible.

## FTC-P05-B1-R1

**Identity.** Batch review `FTC-P05-B1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation B1"), [REVIEW.md](REVIEW.md); batch B1 (05A+05B; the
dashboard batch B2 is separate). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as
assigned. Phase `p05`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch
`resume-interrupted-task`; git base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`,
everything uncommitted; phase start is the accepted p04 tree (digest `5d91a7d4…7d49`). Artifact
digest `d0009c09d25ac03ac1cd94d0ec9f50b84ed93a61b197bb8ed7b1c9b13151ae02`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced at the start and after my checks. Delta: thirteen
added paths against `../../p04/docs/logs/FTC-P04-B1-R1.snapshot.txt` plus the p05 parts of files
changed in several phases (identified from TASK's "Changed" list and by reading). Gate: decision
revision r3 passed in FTC-P05-G1-R3, **amended after that pass** in G2's activity leaf (set-wise
form); the text as reviewed here is saved in `logs/FTC-P05-B1-R1.gate-r3-amended.md` and the
amendment is confirmed in this round. Coordination revision 12 (sha256 `cc3c5af9…`, same at start
and end): FTC-I001..I003 r1; FTC-N002 r1 acknowledged by p05; FTC-N003 r2; new FTC-N004 r1
(p05 → p06). Manifest `logs/FTC-P05-B1-R1.evidence.json` validated against the digest (6 PASS).

**Coverage and evidence.** Read in full: `src/adapters/crm/segments.rs` (fragments, compiler,
deadline and timeout mapping, evaluation routes; the write routes only in outline),
`src/adapters/crm/reports.rs` (read in FTC-P05-G1-R3; unchanged parts not re-read), FTC-N004, the
amended gate lines. Read in part: `src/application/crm/segments.rs` (value and bound checks),
the timeout test, the head of the analytics ledger test and the flow expectations, REPORTING.md
by search for each required statement. Not read: `src/application/crm/reports.rs`, the route
wiring in `http.rs`, the contract file, the remaining tests — covered by execution and the
mapping. The read paths were therefore reviewed more closely than the write paths in this batch.

Executed by me (FTC-I002 environment, 2 MiB stack, per-test databases;
`logs/FTC-P05-B1-R1-reviewer-focused.txt`): `attribution_segments_`,
`attribution_activity_analytics_`, `attribution_campaign_flow_` → 20 passed; affected earlier
families (`attribution_enrollments_`, `attribution_analytics`, `attribution_retention`,
`attribution_profiles_list`, `attribution_profiles_lifecycle`) → 33 passed.
`contract/test_contracts.py` → 19 OK; `scripts/boundary.py` → passed; `scripts/test_boundary.py`
→ 13 OK (`logs/FTC-P05-B1-R1-reviewer-contract-boundary.txt`). On the author's plan database
`p05_plans` (read-only `EXPLAIN ANALYZE`): set-wise against per-profile activity leaf for a page
and for a selective rule, first and repeat runs
(`logs/FTC-P05-B1-R1-reviewer-setwise-vs-probe.txt`). Not executed by me: full suite (A's log: 208
passed, 3 ignored), clippy, fmt, `verify.sh foundation`; A's plan measurements were not repeated.

Carried items:
- *S1 amendment (changes a gated decision)*: confirmed. Same membership (the hand-computed leaf
  test is unchanged and passes). Cost moves from "profiles reaching the leaf" to "activities of
  the type in the window": my comparison shows the cost the suggestion did not state — a
  selective rule or a page no longer benefits from the rest of the rule (about 25 ms repeated,
  80–90 ms first, per 100,000 activities, against 8–16 ms before) — and A's shows the gain
  (1,426 → 80 ms for the non-selective count). Every measured shape stays inside the bands; the
  limit is documented.
- *Plan bands*: the recorded table matches the logs I compared in the gate round; shapes in the
  500–1,500 ms band have their projected limits in plan file 05 and REPORTING.md.
- *Timeout through the route*: the test holds a table lock from a second connection, asserts 503
  `query_timeout` after at least 1.9 s with no count in the body, then a write through the API
  succeeding while the blocker is still held, then 200 after release.
- *Typed table against the code*: each operator's fragment matches the table — type guard first,
  `COALESCE(…, false)` around every attribute leaf so a missing key is false and `not` stays
  two-valued, `in` on scalars through `jsonb_build_array`, `contains` by `strpos` or element
  containment, `jsonb_exists` for presence. Every non-attribute leaf is an `EXISTS`, an `IN` over
  a non-null column or a comparison on a non-null column, so no leaf can be NULL under `not`.
- *Injection model*: `frag` writes only compiler text and `$n`; values go to `binds`; arity is
  asserted. NUL is refused in rule strings before they can reach a text parameter.
- *Guard*: both fragment tests and the boundary fixture test exist and pass.
- *RA statements and S2*: present in REPORTING.md (variant and adoption, chain, distinct moves,
  filter refusals, typed `neq`, parallel-query and cache assumptions, both limits).
- *Reconciliation*: the analytics tests compare against a model computed in the test from the
  ledger; the flow test against hand-written expectations including RA3.
- FTC-N004 states the key change and what p06 must keep; deletion order unchanged.

**Outcome.** PASS for digest `d0009c09…ae02`, including the post-pass amendment to G2. No
actionable finding. Optional: FTC-P05-B1-S1, S2. Disclosed gaps unchanged (partly cold first
runs, generated volume, hand-written examples).

**Process and instruction feedback.** My gate suggestion S1 named only its benefit; the author
measured it and I measured the other side at batch review. Lesson for the reviewer role
(candidate, scope: reviewer reference): a performance suggestion should state the case it makes
worse, or be marked unmeasured. Batch size fine; notices issued before the freeze again kept the
digest stable.

## FTC-P05-G2-R1

**Identity.** Review round `FTC-P05-G2-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B2 (05C, dashboard pages), stage
architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p05`,
same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; base is the accepted B1
tree (digest `d0009c09…ae02`, not recomputed: no artifact under review). Decisions H1–H6 and the
B2 verification plan, decision revision r1; immutable copy
[logs/FTC-P05-G2-R1.gate.md](logs/FTC-P05-G2-R1.gate.md), diffed against TASK.md before
returning. Coordination revision 12 (sha256 `f2ed04a8…` at the start of this round — the file was
edited after FTC-P05-B1-R1, where it was `cc3c5af9…`; the revision number is unchanged, so I
re-read the notices list: FTC-N001 r2, N002 r1, N003 r2, N004 r1, no new notice).

**Coverage and evidence.** Requirements read: 05C items 1–6 and its focused checks (read in full
in the B1 gate round and re-checked item by item against H1–H6). Code inspected (by search, not
read through): `src/adapters/analytics/views.rs` (store selector, table regions, CSRF in data
attributes), the `assets/*.js` CSRF pattern, `browser/package.json` (Playwright 1.65.1),
`scripts/verify.py` browser prefixes, `CampaignWrite` in `src/application/catalog.rs`,
`origin` in `src/infra/config.rs`. Reused: the enrollment list's filters and indexes (p03), the
flow definition (B1), `normalize_error` and the request limit. Nothing executed.

Points the request asked me to challenge:
1. *Count only on the segment page*: right decision; record it (F4).
2. *Segment with identifier or tag refused*: reasonable; record it (F4).
3. *Tag add/remove as the only page write; link API-only*: fine (F4 for how the CSRF token
   reaches the script).
4. *`automation_link` rule and stale-origin behavior*: sound — parsed-origin equality, no user
   info or fragment, render-time re-check hides a stale link; wording differs from the plan for a
   loopback origin, and three more test cases are worth having (F4).
5. *New stage-count read*: acceptable as a page read; needs the G7 treatment (F3).
6. *`aria-hidden` diagram*: contradicts the focusable drill-down links (F1).
7. *Playwright in the scratchpad*: fine; use the lockfile and cover the older gaps too (S1).
Also found: the drill-down does not match the cohort it is opened from (F2).

Reviewed lightly: `dashboard.rs`, `browser_tests.rs`, `reports.mjs`, the CI workflow (not opened
this round; the existing pattern was taken from earlier phases' records and the searches above).

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P05-G2-R1-F1, F2
(low-medium), F3, F4 (low). Optional: FTC-P05-G2-R1-S1, S2. H2, H4, H5 and H6 need no change
beyond the linked findings.

**Process and instruction feedback.** A gate for a UI batch is unusual under the skill's
criteria; it was justified here by the campaign schema/contract change and paid off on two
page-level contradictions that would have been costly in a browser journey. COORDINATION.md
changed content without a revision bump between two of my rounds; candidate (plan coordination
rules): any edit to the coordination file bumps its revision, including status acknowledgements.

## FTC-P05-G2-R2

**Identity.** Correction recheck `FTC-P05-G2-R2` of [FTC-P05-G2-R1](#ftc-p05-g2-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B2
(05C), stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as
assigned. Phase `p05`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`.
Decision revision r2 (full rewritten section with changes marked): immutable copy
[logs/FTC-P05-G2-R2.gate.md](logs/FTC-P05-G2-R2.gate.md). The author's retained r1
(`logs/TASK.gate-b2-r1.md`) matches my r1 copy. Coordination revision 13 (sha256 `6a14bd7a…`): the
bump records the p05 row status only; notices unchanged (FTC-N001 r2, N002 r1, N003 r2, N004 r1).

**Coverage and evidence.** Recheck by finding ID, by diffing r2 against my r1 copy and reading
every added line; unchanged lines were not re-read. Inspection only; nothing executed; the
browser baseline log A mentions was not opened. Dispositions in
[agent-review-findings.md](agent-review-findings.md): F1–F4 fixed, S1 and S2 adopted. One new
low-severity point from the F2 answer: FTC-P05-G2-R2-F5 (`stopped` is excluded from the member
lists on a reason that holds only for "no stage").

**Outcome.** PASS for decision revision r2 (H1–H6, RA7–RA11 and the B2 verification plan).
FTC-P05-G2-R2-F5 (low) stays open: it changes no schema, contract or authorization decision, so A
settles it in the implementation, corrects RA11 in place as a recorded note, and B checks it at
batch review. Carried to batch review: shape 7's measurement and band; the error-page behavior on
`query_timeout` for multi-read pages; the members list equal to each box (including `stopped`);
the accessibility assertion; the `automation_link` cases; which browser prefixes actually ran and
which remain NOT EXERCISED.

**Process and instruction feedback.** One correction round. As in p03 (FTC-P03-G-F6), the fix
for a finding introduced a smaller gap in the same place; rechecking the reasoning sentence, not
only the mechanism, caught it. No new instruction candidate.

## FTC-P05-B2-R1

**Identity.** Batch review `FTC-P05-B2-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation B2 (05C)"), [REVIEW.md](REVIEW.md); batch B2 (05C,
dashboard pages). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p05`,
worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`;
git base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted; baseline is
the accepted B1 tree (digest `d0009c09…ae02`). Artifact digest
`1b44ddd8f58fc297dfd3cc69d9eca85631a1b8b8dee02aa8bcf75f643c80f4b3`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced at the start and after my checks. Delta against
my B1 file list: twelve added paths plus the B2 parts of files already in the tree (migration,
`reports.rs`, catalog adapter, contract, documents), taken from TASK's "Changed" list. Gate B2
decision revision r2 (`logs/FTC-P05-G2-R2.gate.md`) with FTC-P05-G2-R2-F5 open. Coordination
revision 13 (sha256 `6a14bd7a…`, same at start and end); no notice changed for B2. Manifest
`logs/FTC-P05-B2-R1.evidence.json` validated against the digest (7 PASS).

**Coverage and evidence.** Read: `assets/crm.js` in full; `automation_link`,
`automation_link_current` and `with_openbot` in `src/application/catalog.rs` and their call site
in `catalog/http.rs`; in `src/adapters/crm/pages.rs` the `Page::open` authorization and store
selection, `render`, the failure and error-page helpers, the escaping helpers, the profile-list
and timeline rendering, the rule description, the automation-link rendering and the flow
diagram's list and arrow markup (about a third of the file, chosen for authorization, escaping
and the gated structures; the rest not read); in `reports.rs` the stage-count statement, the
members statement and `flow_members`; the plan file's recorded B2 measurements. Checked by
search: verify.py and CI wiring, the operations.md and contract statements. Not read:
`pages_tests.rs`, `browser_tests.rs`, `profiles.mjs`, `crm.css`, the contract schemas — covered
by execution and the mapping.

Executed by me (FTC-I002 environment, 2 MiB stack, runs serialized):
- `attribution_crm_pages_`, `attribution_campaigns_`, `attribution_segments_`,
  `attribution_activity_analytics_`, `attribution_campaign_flow_`, `attribution_dashboard_pages_`,
  `attribution_links` → 33 passed (`logs/FTC-P05-B2-R1-reviewer-focused.txt`);
- browser, with the scratchpad Playwright 1.65.1 and Chromium:
  `attribution_profiles_browser_pages_tags_flow_and_drill_down` → passed, and
  `attribution_setup_browser_real_forms_and_postgres` → passed
  (`logs/FTC-P05-B2-R1-reviewer-browser.txt`). The second closes, by my own run, the p01 gap for
  the setup page's scope checkboxes (FTC-P01-B1-R1, "setup browser test NOT EXERCISED");
- `contract/test_contracts.py` → 19 OK; `scripts/boundary.py` → passed
  (`logs/FTC-P05-B2-R1-reviewer-contract-boundary.txt`).
Not executed by me: full suite (A's log: 214 passed, 4 ignored), clippy, fmt, `verify.sh
foundation`, the dashboard and checkout browser journeys (A reports both passing), the shape 7/8
measurements (read: 0.03–4.7 ms, all in the lowest band).

Deviations judged:
- D-B2-1 (`invalid_request` instead of `automation_link_invalid`): accepted. Every catalog
  refusal is the uncoded `Failure::Invalid`; the contract states what is returned; a coded path
  for one field would be the only one in that adapter (S2 for the gate text).
- D-B2-2 (segment with tag as a whole-page 400): accepted; it keeps the single place that marks
  an HTML error as safe.
- D-B2-3 (first listed store when none is named): accepted; the store is still explicit in every
  read and must be one the user can list.
- D-B2-4 (100-item lookups): accepted as disclosed (S1).
- D-B2-5 to D-B2-8: accepted; D-B2-7's campaign predicate is a real improvement found by
  measuring, D-B2-8 leaves the flow's checks unchanged (its tests pass).

Carried items: F5 fixed (see its history). Shape 7 measured and recorded. A failed or timed-out
read is a whole-page error through `html::error` with the API's status and code (test named in
the mapping; code path read). Accessibility structure as gated: stage boxes are `<ol>` items,
arrows are `aria-hidden` items holding only an SVG with `focusable="false"`; the journey's
assertion passed in my run. `automation_link`: parsed-origin equality, user info and fragment
refused, whitespace and control characters refused before parsing, stored as the serialization,
re-checked at render time. All four browser prefixes are wired in verify.py and CI.
Authorization: pages require a session with `read` for the named company, the tag controls and
their token are rendered only for `links:manage`, and the write routes are unchanged.

**Outcome.** PASS for digest `1b44ddd8…f4b3`. No actionable finding. Optional: FTC-P05-B2-S1, S2.
Disclosed gaps unchanged: browser runs here are outside the network-isolation script and on
macOS Chromium only; both go to the p06 gate.

**Process and instruction feedback.** Listing deviations by number with a reason each made them
quick to judge; worth making standard for batches after a gate. About two thirds of `pages.rs`
and all test sources were not read; this pass rests there on execution (including a real browser
run by the reviewer) and the mapping.
