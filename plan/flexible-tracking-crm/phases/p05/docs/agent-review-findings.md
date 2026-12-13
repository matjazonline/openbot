# FTC p05 — reviewer findings (B)

Shared context unless stated: date 2026-12-09; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (05A+05B); stage architecture gate; review round
[FTC-P05-G1-R1](agent-review-notes.md#ftc-p05-g1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p05`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; reviewed object: gate decisions G1–G6 and the
verification plan for B1, decision revision r1, immutable text in
[logs/FTC-P05-G1-R1.gate.md](logs/FTC-P05-G1-R1.gate.md); code context: commit
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the accepted p01–p04 working tree (digest
`5d91a7d4…7d49`). No p05 code exists. Paths relative to `services/attribution/` unless they start
with `plan/`. All defects here originate in the gated decision text.

## FTC-P05-G1-R1-F1 — Unbounded reads under the tenant lock: no stated volume, rule or failure behavior

- Classification: actionable defect, low-medium, architecture/performance and failure modes
  (G1, G4, G5, verification plan).
- Evidence: segment evaluation, activity analytics and flow each run one statement under the
  tenant row lock with a 2-second timeout. Their cost grows with data the gate does not bound:
  - `/count`, and `/profiles` for a selective rule, read every profile of the store (attribute
    leaves have no index; an activity or enrollment leaf adds a probe per profile). The same scan
    runs inside analytics and flow whenever `segment_id` is given (the materialized CTE).
  - `GET /v1/activity-analytics` keeps `store_id` optional. The activity indexes lead with
    `(company_id, store_id, …)`, so without a store the interval cannot bound the scan — the case
    p02 closed for activity lists by requiring a store (FTC-P02-G-F3).
  - Flow aggregates the whole cohort and all its history; it is not paginated and the cohort has
    no size bound.
  The verification plan promises three plans "on the p02/p03 pilot volume". That volume has no
  profile attributes or tags, and no rule says what result changes the design, unlike the rules
  used in p02 and p03. The gate also does not say what a caller receives when the statement times
  out, although a rule or cohort that is too large will time out on every attempt while holding
  the lock that every write of the company waits on, public redirects included.
- Required: (a) require a store for activity analytics, or show the plan without one and decide;
  (b) state the generated volume (profiles with attributes and tags, activities, enrollments,
  history) and capture plans for the worst shapes — a count with a non-selective attribute leaf
  plus an activity leaf, a deep page of a selective rule, analytics with a segment, flow for the
  largest cohort — with a decision rule (as p02/p03: what reading beyond one page or beyond a
  stated time leads to); (c) state the timeout response (status and code, no partial result) and
  test it once.
- Instruction lesson: fourth phase with the same gate gap (FTC-P01-G-F1, FTC-P02-G-F3,
  FTC-P03-G-F1/F3). Candidate recorded in p02/p03 notes; evidence now spans every phase that added
  a read path.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G1-R2 against decision revision r2 (logs/FTC-P05-G1-R2.gate.md): fixed in the decision — a store is required for activity analytics; new G7 states what bounds each read, the timeout response (SQLSTATE 57014 → 503 `query_timeout`, no partial result, lock released, with a competing-lock test), a generated volume with attributes, tags, 1M activities and 300k enrollments per store, the five worst shapes, and a three-band decision rule that reopens the gate at 1.5 s. Batch review reads the five plans and the decision taken.

## FTC-P05-G1-R1-F2 — `in` matches array-valued attributes through containment

- Classification: actionable defect, low, correctness of typed semantics (G2).
- Evidence: G2 evaluates `in` as "jsonb containment of the stored scalar in the bound array".
  Profile attributes may be arrays of strings (p01 `validate_attributes`). Array containment is
  true when every element of the stored array is in the list, so a stored `["a"]` matches
  `in ["a","b"]`, although the gate's own rule is that a comparison against a different stored
  type is false. Checked on the local PostgreSQL
  (`logs/FTC-P05-G1-R1-reviewer-jsonb-containment.txt`): `'["a","b"]'::jsonb @> '["a"]'::jsonb` is
  true, as is the scalar case the gate intends.
- Required: guard `in` (and `eq`/`neq` by statement, though jsonb equality already separates
  types) with the stored value's type, state for every operator what an array-valued attribute
  does, and add an array-valued attribute to the typed-comparison tests for each operator.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G1-R2 against decision revision r2 (logs/FTC-P05-G1-R2.gate.md): fixed in the decision — a per-operator table with stored-type guards; `in` is guarded to scalars and compares through `jsonb_build_array(v)`; an array-valued attribute is false for every operator except `contains` (element match) and `exists`; tests cover every operator against string, number, boolean, array and missing.

## FTC-P05-G1-R1-F3 — Readings of the plan that the gate adopts without recording them, and one filter gap

- Classification: actionable defect, low, requirements (G4, G5).
- Evidence and assessment:
  - *Variant = the enrollment's frozen variant, needing `campaign_id`.* I agree with this
    reading: phase 03 defines the variant as the enrollment's `ad_id`, the segment leaf and the
    flow use it that way, and grouping replies by the activity's own `ad_id` would leave most of
    them without a variant. But 05B.2 says "groups use frozen identifiers", which can also be read
    as the activity's frozen `ad_id`, and p04 lets an enrollment adopt a variant later, so earlier
    activities then count under it. Record the resolution and that consequence.
  - *Funnel.* 05B.4 compares step k only with step k−1's first activity. The gate adds "and who
    reached step k−1", a chain. Sensible (the literal reading allows a later step to exceed an
    earlier one) but it is a change; record it.
  - *Move count.* 05B.8 says "its count"; the gate counts distinct enrollments so that the share
    stays within 0–1. Record it.
  - *Filters with a rate or funnel.* The gate refuses a `type` filter because it "would remove
    its own types". `channel` and `direction` filters do the same thing — a rate of an inbound
    type over an outbound type under `direction=outbound` has a numerator of zero and returns a
    rate of 0, the meaningful-looking zero 05B.3 warns about. Refuse them too, or exempt the rate
    and funnel types from those filters.
  - *Counts.* Suppressed outbound inside `activities` and suspected clicks outside it are both
    defensible; say so in REPORTING.md with the reason for the difference.
- Required: a "resolved ambiguities" list in the gate for the first three, the filter rule fixed,
  and each stated in REPORTING.md and the contract, with a test per item (adoption after
  activities; a profile with steps out of order at step 3; a repeated move; the channel/direction
  case).
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G1-R2 against decision revision r2 (logs/FTC-P05-G1-R2.gate.md): fixed in the decision — RA1–RA6 recorded (variant with later adoption and the null group, funnel chain, distinct move count, rate/funnel filter refusals extended to channel and direction, the counts rationale, typed `neq`), each with a named test and a place in REPORTING.md and the contract.

## Optional suggestions (do not block acceptance)

### FTC-P05-G1-R1-S1 — Keep `?` out of the fragments
Optional, low. The compiler substitutes `$?` in leaf templates. Use `jsonb_exists(…)` rather than
the jsonb `?` operator for `exists`, so no template contains a second meaning of `?`.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P05-G1-R2 against decision revision r2 (logs/FTC-P05-G1-R2.gate.md): adopted in r2 (`jsonb_exists`).

### FTC-P05-G1-R1-S2 — One predicate for contact status
Optional, low. Say that the `contact_status` leaf embeds the p01 `SUPPRESSED` expression itself
(with its alias), so segments, profile reads and enrollment decisions cannot drift apart.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P05-G1-R2 against decision revision r2 (logs/FTC-P05-G1-R2.gate.md): adopted in r2 (the leaf embeds `SUPPRESSED`).

---

# Gate B1 recheck at decision revision r3 (round FTC-P05-G1-R3)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1; stage architecture gate, reopened by its own decision rule;
round [FTC-P05-G1-R3](agent-review-notes.md#ftc-p05-g1-r3); reviewer Fable 5.2
(`claude-fable-5-2`), effort medium as assigned; phase `p05`; same worktree; decision revision r3,
immutable text in [logs/FTC-P05-G1-R3.gate.md](logs/FTC-P05-G1-R3.gate.md); HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the working tree (the r3 code already exists; no
artifact digest in this round).

No actionable defect was found in the r3 decision.

## Optional suggestions (do not block acceptance)

### FTC-P05-G1-R3-S1 — A set-wise form of the activity leaf was not among the alternatives
Optional, low-medium, performance. Shape 1b (an activity leaf reached by 50,000 profiles) took
1,426 ms on a first run that the gate itself describes as only partly cold — 95% of the 1.5 s
threshold, the smallest margin in the table — because the leaf is probed once per profile through
the timeline index. The alternatives recorded are a new activity index (rejected for its write
cost) and nothing else. A third form needs no index: evaluate the leaf once as a set
(`p.id IN (SELECT profile_id FROM attribution_activities WHERE company, store, type_name=…,
occurred_at>=… GROUP BY profile_id HAVING count(*)>=min_count)`), a single range over the existing
type-and-time index joined by hash, whose cost follows the number of activities of that type in
the window instead of the number of profiles reaching the leaf. It keeps the literal-fragment and
bound-parameter model. Worth measuring before batch review, or recording as considered. If it is
not adopted, REPORTING.md's limit for this shape should give the first-run figure (about 50,000 to
70,000 profiles reaching an activity leaf) rather than only the repeat-run one.
Resolution history: 2026-12-09 open (optional). 2026-12-09 FTC-P05-B1-R1 (digest d0009c09…ae02): adopted by A after the gate pass as an amendment to G2 (set-wise leaf through the type-and-time index) and confirmed by B at batch review. A's remeasurement: shape 1b 1,426/390 ms → 80/31 ms; shape 1 175/25 → 946/9 ms (first run reads the type's 30-day activities from disk). B's own comparison on the plan database (`logs/FTC-P05-B1-R1-reviewer-setwise-vs-probe.txt`): the set-wise form costs about 25 ms repeated / 80–90 ms first per 100,000 activities of the type whatever the rest of the rule or the page size, where the per-profile form took 8–16 ms for a selective rule or a page; so selective rules and pages pay a little more and the non-selective worst case is removed. Trade-off accepted; REPORTING.md states the limit in activities of one type in the window.

### FTC-P05-G1-R3-S2 — Say what the measurements assume
Optional, low. The bands were applied to runs on a shared server without a restart, with two
parallel workers and `work_mem` 4 MB. That is acceptable evidence for the rule as written (it is
disclosed, both runs are given, and pages touched are in the logs), but the projections in
REPORTING.md depend on it: state the worker count and that a cold cache is slower, so an operator
with parallel query disabled does not read 1.8 million activities as a guarantee.
Resolution history: 2026-12-09 open (optional). 2026-12-09 FTC-P05-B1-R1 (digest d0009c09…ae02): adopted — REPORTING.md states the two-worker and partly-warm-cache assumptions; a serial run of shape 4 (2,856/1,712 ms) is recorded in the gate and logs.

---

# Batch B1 review (round FTC-P05-B1-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1 (05A+05B); stage batch review; round
[FTC-P05-B1-R1](agent-review-notes.md#ftc-p05-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p05`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`d0009c09d25ac03ac1cd94d0ec9f50b84ed93a61b197bb8ed7b1c9b13151ae02` (exclusion
`plan/flexible-tracking-crm/phases`).

No actionable defect was found in this round.

## Optional suggestions (do not block acceptance)

### FTC-P05-B1-S1 — An empty `contains` operand
Optional, low. `strpos(text, '')` is 1, so `contains ""` would match every string value. The
grammar test list includes an empty operand among its refused shapes; keep that refusal stated in
the contract next to the operator table so a later relaxation is a deliberate change.
Resolution history: 2026-12-09 open (optional).

### FTC-P05-B1-S2 — With parallel query off the largest report is over the deadline
Optional, low. The recorded serial run of shape 4 is 2,856 ms first / 1,712 ms repeated: on a
server without parallel workers a whole-store report by day at the stated volume returns 503
`query_timeout` on a first read. REPORTING.md states the assumption; operations.md should carry
it as a deployment requirement (or the limit for a serial server), since it is a server setting
rather than something a report reader can change.
Resolution history: 2026-12-09 open (optional).

---

# Gate B2 (05C), decision revision r1 (round FTC-P05-G2-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B2 (05C); stage architecture gate; round
[FTC-P05-G2-R1](agent-review-notes.md#ftc-p05-g2-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p05`; same worktree; reviewed object: decisions H1–H6 and the B2
verification plan, decision revision r1, immutable text in
[logs/FTC-P05-G2-R1.gate.md](logs/FTC-P05-G2-R1.gate.md); code context: HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the accepted p05 B1 tree (digest `d0009c09…ae02`).
No B2 code exists. All defects here originate in the gated decision text.

## FTC-P05-G2-R1-F1 — Focusable stage links inside an `aria-hidden` diagram

- Classification: actionable defect, low-medium, accessibility/internal contradiction (H1).
- Evidence: H1 makes each stage in the diagram "a keyboard-focusable link" for the drill-down and
  also makes the diagram `aria-hidden`. Focusable content inside an `aria-hidden` region is
  reachable by keyboard while absent from the accessibility tree: a screen-reader user tabs onto
  links that announce nothing. 05C.2 asks that the same numbers be offered as a table "which
  screen readers and narrow screens use", and the focused checks ask for "keyboard access to the
  stage drill-down"; neither asks for the stage boxes to be hidden.
- Required: decide one consistent structure. The simplest that meets the plan: the stage boxes
  are ordinary HTML (an ordered list of stages, each with its link and numbers) and stay in the
  accessibility tree; only the decorative SVG arrows are `aria-hidden`, with the moves given in
  the table. Or keep the diagram hidden and take its links out of the tab order, with the
  drill-down links in the table. State which, and have the browser journey assert that no
  focusable element sits inside an `aria-hidden` subtree and that the drill-down is reachable by
  keyboard.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): fixed in the decision — stage boxes are an accessible ordered list with their links and numbers; only the SVG arrows are `aria-hidden` and hold nothing focusable; the journey asserts no focusable element inside an `aria-hidden` subtree.

## FTC-P05-G2-R1-F2 — The drill-down list is not limited to the flow's cohort

- Classification: actionable defect, low-medium, requirements/consistency (H1).
- Evidence: the flow page shows a cohort — enrollments that entered within the chosen period,
  optionally one variant and one segment (05B.8). H1 links each stage to
  `/crm/enrollments?campaign_id&stage&mode=now|ever`, which uses the enrollment list's `stage` and
  `entered_stage` filters. That list has no entry-period filter and no segment filter
  (`EnrollmentQuery` in `src/adapters/crm/enrollments.rs`: campaign, stage, entered_stage, ad,
  profile). A box saying 40 entered opens a list of every enrollment of the campaign that ever
  entered the stage. 05C.2 says "clicking a stage lists its enrollments", and the focused checks
  ask the pages to agree with the fixtures.
- Required: carry the flow's entry period and variant into the drill-down (an entry-time range on
  the enrollment list is served by the existing `(…, campaign_id, stage, entered_at DESC, id
  DESC)` and entered-stages indexes), and either apply the segment or say on the page that the
  list is not limited to it. State whether the new filter is page-only or also on
  `GET /v1/enrollments` (a contract change), and test that the list length equals the box's
  number for the fixture.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): fixed in the decision — a page-only members read carrying the flow's period, variant and segment (now: `e.stage`; ever: the entered-stages table), sealed keyset paging, `GET /v1/enrollments` unchanged, list length asserted equal to the box. One gap split out as FTC-P05-G2-R2-F5 (`stopped` has no list).

## FTC-P05-G2-R1-F3 — New and repeated reads under the tenant lock without the G7 treatment

- Classification: actionable defect, low, performance/failure modes (H1).
- Evidence: gate B1 G7 set the rule for every read under the tenant lock: what bounds it, a
  measurement at the stated volume with the decision bands, and the timeout response. H1 adds a
  read G7 does not cover — current enrollments per stage for a whole campaign, with no interval —
  and pages that run several bounded reads per request (the campaign page: stage counts plus the
  variant report; the flow page with two variants: two flow evaluations; the segment page: a
  count). The gate does not say whether each read is its own transaction (releasing the lock
  between them), what a page shows when one of them returns `query_timeout`, or how the page's
  total relates to the 10-second request limit in `src/adapters/http.rs`.
- Required: state that each read is a separate transaction with its own deadline; give the page's
  behavior on `query_timeout` (an error state for that section or the page, with the right
  status, never partial numbers presented as complete); add the stage-count read to the G7
  measurement set with its band.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): fixed in the decision — each page read is its own transaction with its own lock and deadline; any failure or timeout makes the whole page an error page with the API's status and code; the stage-count read is G7 shape 7 under the same rule.

## FTC-P05-G2-R1-F4 — Scope decisions and the link rule need to be recorded as such

- Classification: actionable defect, low, requirements (H1, H3).
- Evidence and assessment of the choices:
  - *Count on the segment page only.* 05C.1 says "segments with their count". Keeping counts out
    of the list is right — each is a rule evaluation under the lock — but it reads the plan
    narrowly; record it as a resolved ambiguity.
  - *A segment combined with an identifier or tag filter is refused.* Reasonable (the segment
    query has no such filter and filtering a page after the fact would break paging); record it.
  - *The only page write is tag add/remove.* Fine: it gives the role-based control 05C.5 and the
    browser check need, and reuses naturally idempotent routes with the CSRF token delivered the
    way `assets/setup.js` and `reports.js` already receive it. Say how the token reaches
    `crm.js` (a data attribute, as there).
  - *`automation_link`.* 05C.3 says "an HTTPS URL whose origin is the configured
    `ATTRIBUTION_OPENBOT_ORIGIN`". H3 accepts any link whose origin equals the configured one,
    which admits `http` when the configured origin is loopback. That is the only workable rule on
    a loopback deployment, but it differs from the plan's words; record it. Also state that the
    stored and rendered value is the parsed URL's serialization (not the submitted text), that
    comparison uses the parsed origin (scheme, host and port), and that the page re-checks the
    origin at render time (H3 says so) — and add cases for a default port written explicitly, a
    host that only starts with the configured host, and embedded whitespace or control
    characters.
- Required: a short "resolved ambiguities" list for B2 with these four, each stated in the README
  or contract and covered by a named test.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): fixed in the decision — RA7–RA11 recorded; stored and rendered value is `Url::as_str`; whitespace and control characters refused before parsing; three test cases added; the CSRF token reaches `crm.js` through data attributes.

## Optional suggestions (do not block acceptance)

### FTC-P05-G2-R1-S1 — Install Playwright from the repository's lockfile, and use it for the older gaps
Optional, low-medium, verification. Installing the pinned Playwright 1.65.1 and Chromium inside
the scratchpad is fine. Do it with `npm ci` against a copy of `services/attribution/browser/`
(`package.json` and `package-lock.json`), as CI does, so the lockfile's integrity hashes are
honoured rather than a fresh resolution. If it works, also run the three browser tests that every
earlier phase recorded as NOT EXERCISED — in particular `attribution_setup_browser_`, since p01
changed the setup page's scope checkboxes and that change has only a string assertion behind it.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): adopted — `npm ci` from a copy of `browser/`; the three earlier browser prefixes to be run once for the p06 record; A reports the dashboard browser baseline passing (`logs/p05-baseline-dashboard-browser.txt`, not inspected by B this round).

### FTC-P05-G2-R1-S2 — Getting to the pages
Optional, low. The pages need `company_id` and `store_id`. The existing reports page has a store
selector and the dashboard has navigation; say where the new pages are linked from and how a
person picks the store, so the pages are reachable without typing ids.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P05-G2-R2 against decision revision r2 (logs/FTC-P05-G2-R2.gate.md): adopted — store selector on every CRM page, a link from the reports page, shared navigation.

## FTC-P05-G2-R2-F5 — `stopped` is a stage on the flow page but gets no member list

- Context: as the B2 gate header above, except review round
  [FTC-P05-G2-R2](agent-review-notes.md#ftc-p05-g2-r2), correction recheck, decision revision r2
  ([logs/FTC-P05-G2-R2.gate.md](logs/FTC-P05-G2-R2.gate.md)). Introduced by the r2 answer to F2.
- Classification: actionable defect, low, requirements (H1, RA11). Does not block the gate pass;
  to be settled in the implementation and checked at batch review.
- Evidence: r2 says "`stopped` and "no stage" have no drill-down, because they are not stages an
  enrollment is in". For "no stage" that holds. `stopped` is a stage an enrollment is in: p03
  stores it in `attribution_enrollments.stage`, writes a history row and an entered-stages row
  for it, and the flow page shows it as the last box with its own entered and now counts. 05C.2
  says "clicking a stage lists its enrollments, now there or ever entered" for the stages on the
  page, "final stages and `stopped` at the end". The members read as designed (`e.stage = stage`
  for now, the entered-stages table for ever) already answers it for `stopped` with no extra
  query, and "who was stopped" is the list an operator most needs after a do-not-contact entry.
- Required: give `stopped` its two lists like any other stage, with the same length assertion;
  keep "no stage" without one (or list `e.stage IS NULL` for "now" if cheap) and correct RA11.
- Resolution history: 2026-12-09 open. 2026-12-09 FTC-P05-B2-R1 (digest 1b44ddd8…f4b3): fixed — the members read accepts `stopped` (stage token check, `e.stage` for now, the entered-stages table for ever); the page test asserts two drill-down links per stage including `stage=stopped`, each list's length equal to its link's number, and `stopped` now and ever by hand. Executed by B, pass.

---

# Batch B2 review (round FTC-P05-B2-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B2 (05C); stage batch review; round
[FTC-P05-B2-R1](agent-review-notes.md#ftc-p05-b2-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p05`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`1b44ddd8f58fc297dfd3cc69d9eca85631a1b8b8dee02aa8bcf75f643c80f4b3` (exclusion
`plan/flexible-tracking-crm/phases`).

No actionable defect was found in this round. Deviations D-B2-1 to D-B2-8 are accepted; see the
review note for each.

## Optional suggestions (do not block acceptance)

### FTC-P05-B2-S1 — The 100-item lookups are per store, not per campaign
Optional, low. D-B2-4 reads the store's first 100 ads and segments for labels and selectors, and
the store selector lists the company's first 100 stores (a store beyond them is answered 404 by
the page although the API serves it). On a store with more than 100 ads, a campaign's own
variants can be missing from the flow page's variant selector; the URL still works. Where the
list route can filter by campaign, use it for the variant selector, and say in the README that
the pages show the first 100 stores.
Resolution history: 2026-12-09 open (optional).

### FTC-P05-B2-S2 — Amend the gate text for the refusal code
Optional, low. The gate (H3) names 400 `automation_link_invalid`; the implementation and the
contract use the catalog's uncoded 400 `invalid_request` (D-B2-1, accepted). Mark the H3 line as
amended in place so the gate text and the contract do not disagree for a later reader.
Resolution history: 2026-12-09 open (optional).
