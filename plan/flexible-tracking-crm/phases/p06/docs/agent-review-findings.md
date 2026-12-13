# FTC p06 — reviewer findings (B)

Shared context unless stated: date 2026-12-09; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (06A); stage architecture gate; review round
[FTC-P06-G1-R1](agent-review-notes.md#ftc-p06-g1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p06`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; reviewed object: gate decisions G1–G12,
RA1–RA5 and the B1 verification plan, decision revision r1, immutable text in
[logs/FTC-P06-G1-R1.gate.md](logs/FTC-P06-G1-R1.gate.md) (written by A; identical to TASK.md's
section when reviewed); code context: commit `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the
accepted p01–p05 working tree (digest `1b44ddd8…f4b3`). No p06 code exists. Paths relative to
`services/attribution/` unless they start with `plan/`. All defects here originate in the gated
decision text.

## FTC-P06-G1-R1-F1 — The suppression flag creates domain-wide entries outside the phase 03 protocol

- Classification: actionable defect, low-medium, correctness/cross-phase invariant (G3).
- Evidence: G3 step 2 inserts "one exact suppression entry per identifier". An organization's
  identifiers normally include a `domain`. A suppression entry of kind `domain` is not exact in
  effect: by p01 it suppresses every profile with an email at that domain, and p03 requires that
  such an entry be inserted with `stop_pending` so maintenance stops those profiles' enrollments
  (`suppress` and `on_suppression` in `src/adapters/crm/{postgres,enrollments}.rs`). An insert made
  directly by the DELETE route leaves other profiles at that domain suppressed for contactability
  but with open enrollments, the state p03 exists to prevent, and writes no `suppression.create`
  audit row.
- Also unstated: a repeat DELETE ignores the flag ("202 unchanged"). A first request without the
  flag followed by one with it, or a DELETE with the flag on a profile that idle marking (G7) has
  already set erasing but whose identifiers are still present, silently adds nothing.
- Required: route the flag's inserts through the same code path as `POST /v1/suppressions`
  (pending marker for domain entries, exact stops, audit), or exclude `domain` identifiers from
  the flag and say so; state what the flag does for a profile that is already erasing (honour it
  while identifiers remain, or answer so the caller can tell nothing was added); test an
  organization with a domain identifier and another profile with an email at that domain.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — the flag's inserts go through one helper factored out of `suppress` (pending marker for domain entries, `suppression.create` audit, `on_suppression`), domain identifiers included; an already-erasing profile answers 202 with `suppressions_added: 0` and the contract says the first response reports the entries.

## FTC-P06-G1-R1-F2 — The "unreachable" list misses writers that can attach rows after `erasing_at`

- Classification: actionable defect, low-medium, correctness (G4, G11).
- Evidence: G4 lists the routes that treat an erasing profile as absent. Not on it:
  - `PATCH /v1/enrollments/{id}` (manual stage change, `update` in
    `src/adapters/crm/enrollments.rs`): it would write a history row, an entered row and (G2)
    refresh `active_at` for a profile being erased. G4 says the enrollment *list* may still show
    the row; it does not say the write is refused.
  - A person created or patched with `organization_id` naming an erasing organization
    (`organization()` in `src/adapters/crm/postgres.rs` checks only the kind). A member attached
    after G6 step 7 has run makes step 8 fail on the self-referencing key until a later batch
    clears it again.
  - `prospect_variant` reached for an existing enrollment (covered only if prospect-link creation
    checks the profile first — say so).
  G11's assertion "no row was attached to the profile after `erasing_at`" cannot hold with these
  open.
- Required: one helper that every profile-naming read and write uses for "reachable", the two
  writers above added to the list, and the G11 test extended to race DELETE against a manual
  stage change and against attaching a member.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — one `reachable` helper for every profile-naming read and write; enrollment patch (404) and create/patch with an erasing `organization_id` (400 `organization_invalid`) added; a recorded code search of every profile lookup in `adapters/crm`; the G11 race includes both.

## FTC-P06-G1-R1-F3 — The N002 invariant does not hold between erasure batches as written

- Classification: actionable defect, low, correctness of a stated invariant (G6, FTC-N002).
- Evidence: G6 says the invariant holds between batches "because steps 2–4 remove an
  enrollment's entered rows before its history". FTC-N002's invariant is that an enrollment's
  entered rows are *exactly* the distinct `to_stage` values of its retained history. If a batch
  ends after step 2 for an enrollment, that enrollment has history and no entered rows: the
  invariant is false until a later batch. During that time G4 lets the flow (which reads history)
  and the flow members list (which reads entered rows) still include the enrollment, so the two
  can disagree. The order is right for foreign keys; the claim is not.
- Required: either remove each enrollment's entered rows, history and row in one batch (an
  enrollment at a time, so the invariant really holds between batches), or state the transient
  state, exclude erasing profiles' enrollments from the invariant check, and say in REPORTING.md
  that reports may briefly disagree while a profile is being erased.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — the claim is withdrawn; the transient state between batches is stated, and the invariant check excludes erasing profiles' enrollments until erasure completes. Batch review to confirm REPORTING.md says reports may briefly disagree during an erasure.

## FTC-P06-G1-R1-F4 — Export: bounded by rows, not bytes; no path for a profile over the bound

- Classification: actionable defect, low-medium, failure modes/requirements (G9).
- Evidence: G9 reads up to 10,000 activities and 10,000 history rows in one transaction under the
  tenant lock, assembles the document after commit, and refuses more with 400. An activity's
  properties may be 8 KiB (p02), so the document can approach 80 MB, read under the lock that
  every write of the company waits on, and held in memory per request. And a profile over the
  bound cannot be exported at all, although 06A.5 exists "for an access request" — the gate does
  not say how an operator then answers one. It also does not say what "everything held" leaves
  out (unsubscribe token rows that hold the address, audit rows naming the profile, raw clicks of
  its prospect links).
- Required: bound the export by size as well (measure the encoded size first, in the database,
  as attributes and properties already are), state the worst case and capture its plan and time
  on the volume database; name the fallback for a profile over the bound (the paged timeline and
  history routes) in the 400's contract text and the README; list what the export includes and
  what it deliberately omits, with the reason.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — an 8 MiB bound counted in the database before reading, next to the row bounds; the worst case to be measured in B1; the 400's contract text names the fallback routes; omissions listed with reasons.

## FTC-P06-G1-R1-F5 — `active_at` writer list is incomplete

- Classification: actionable defect, low, requirements (G2, RA1).
- Evidence: G2 counts profile writes, activities, enrollment creation and manual stage changes.
  Actions about a profile that it does not mention: creating a prospect link for it (which may
  also adopt a variant on an existing enrollment, p04), and creating an unsubscribe link for one
  of its addresses — both made by a sender just before contacting the profile. As written, a
  profile at the idle boundary can be erased the day after a link was created for it. The plan's
  words are "no activity and no update", so either reading is possible; the gate should choose.
- Required: list every writer that names a profile and say for each whether it is a sign of life
  (prospect-link creation, variant adoption, unsubscribe-link creation, a recipient's
  unsubscribe, suppression stops), with the idle test covering each "yes".
- Related question, not a defect: an organization is idle on its own activity; active person
  members do not keep it alive, and its erasure clears their `organization_id`. If that is
  intended, state it in the README.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — a table of every writer naming a profile with its decision (link creation and variant changes count; suppression, stops and recipient unsubscribe do not; a resolve that matches counts), one `touch` helper using `greatest`.

## FTC-P06-G1-R1-F6 — The "no new activity index" decision rests on an unstated assumption

- Classification: actionable defect, low, performance evidence (G1, FTC-N001).
- Evidence: activity pruning selects by company and `occurred_at`, served by
  `attribution_activities_store_time (company_id, store_id, occurred_at …)` only through
  PostgreSQL 18's skip scan, one probe per store. The measurement
  (`logs/p06-plans-prune-r0.txt`) is on a database with two stores (1.5–39 ms, 2–3 index
  searches). The same file shows the history statement doing 101 searches and 97 ms across 50
  campaigns, which is why a history index was added; the activity statement has the same shape
  across stores. CI and the container use PostgreSQL 18, so skip scan exists there, but neither
  the version dependency nor the store count is stated.
- Required: measure activity pruning with a store count where it matters (for example 100
  stores, nothing eligible and a full chunk eligible) and apply a stated band as in p05 G7; or
  add `(company_id, occurred_at)` and record its write cost; and state the PostgreSQL 18
  dependency in operations.md.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): fixed in the decision — remeasured on one company with 300 stores and 600,000 activities (`logs/p06-plans-prune-stores.txt`, read by B: 301 index searches, 2.0 ms then 0.3 ms with nothing eligible; 0.08 ms with rows eligible); band stated to 300 stores; the PostgreSQL 18 dependency goes into operations.md.

## Optional suggestions (do not block acceptance)

### FTC-P06-G1-R1-S1 — A durable record of idle erasure
Optional, low. G7 writes no audit row because there is no actor. p04 introduced a `service`
actor kind for activities; an audit row with it (action such as `profile.erase_idle`, the profile
id only) would leave the same trace an API erasure leaves, for as long as audit rows are kept.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): adopted — audit `profile.erase.idle` with actor kind `service`; `attribution_audit.actor_kind` widened.

### FTC-P06-G1-R1-S2 — Order starves later steps while earlier ones have work
Optional, low. Within a batch the 100-row budget goes to domain stops, then erasure, then idle
marking, then pruning. A long erasure (a profile with tens of thousands of activities) holds off
that tenant's idle marking and pruning until it finishes. Bounded and self-ending, as noted for
domain stops in p03; state it in operations.md, or reserve part of the budget for `retained`.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-G1-R2 against decision revision r2 (logs/FTC-P06-G1-R2.gate.md): adopted as a statement in operations.md; no budget reservation.

---

# Batch B1 review (round FTC-P06-B1-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1 (06A); stage batch review; round
[FTC-P06-B1-R1](agent-review-notes.md#ftc-p06-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p06`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`f7a45d12c9186ce3e980c0cffdd6b715c900533fc524fd74285cb243c4a8353c` (exclusion
`plan/flexible-tracking-crm/phases`). Paths relative to `services/attribution/`.

## FTC-P06-B1-F1 — DELETE and export run without the gated 2-second deadline

- Classification: actionable defect, low, conformance to a gated decision / time under the tenant
  lock (implementation; gate G3 and G9 are correct).
- Evidence: gate r2 G3 puts the erasure request in "one transaction under the tenant lock and
  the 2 s deadline", and G9 the export in "one transaction under the tenant lock and 2 s
  deadline". `erase` and `export` in `src/adapters/crm/erasure.rs` call `p.begin` and never set
  the deadline (`deadline()` in `src/adapters/crm/segments.rs`, which the segment, analytics and
  flow reads call; a search of `erasure.rs` finds no `statement_timeout`). They therefore run
  under the session default set in `src/infra/config.rs`: `statement_timeout` 5000 ms. The export
  reads up to 8 MiB in one statement while holding the lock every write of the company waits on,
  so its ceiling is 5 s, not the 2 s every other customer-record read has, and a timeout there
  surfaces as the generic 503 `unavailable` instead of `query_timeout`. TASK's deviation list
  mentions the pool's `lock_timeout` for a waiting DELETE (D-B1-6) but not this.
- Measured by A inside the bound: 0.23–0.31 s, so the difference shows only on a cold or loaded
  server.
- Required: set the deadline in both routes and map its expiry as the other reads do, with one
  assertion that an export held past it answers 503 `query_timeout` and applies nothing; or
  record the 5-second ceiling as a deviation with its reason and state it in REPORTING.md.
- Instruction lesson: observation — a decision expressed as a phrase inside a longer gate
  sentence ("under … the 2 s deadline") was not carried into code or the deviation list.
  Candidate (skill, author's self-audit): before freezing, check each numeric bound named in the
  gate against the code by search.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P06-B1-R2 (digest 9e515d20…4ab6): fixed — `erase` and `export` call `deadline` immediately after `p.begin`, and their own statements map expiry through `timed` to 503 `query_timeout`; the shared helpers they call keep the generic mapping (a deadline reached inside one of them is 503 `unavailable`, still refused whole). The export test holds a table lock and asserts 503 `query_timeout`. Executed by B, pass.

## Optional suggestions (batch B1; do not block acceptance)

### FTC-P06-B1-S1 — An implicit enrollment by a back-dated activity sets `active_at` to now
Optional, low. `create` in `src/adapters/crm/enrollments.rs` calls `touch(…, None)`, and it is
also reached from `advance` when an activity creates the enrollment. A back-dated activity then
moves `active_at` to the present rather than to its `occurred_at`, unlike the G2 table's activity
row. The effect is only that the profile lives longer, and the "idle ⇒ activities expired"
argument still holds. Pass the activity's time through, or note the exception in the G2 table.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-B1-R2 (digest 9e515d20…4ab6): adopted — `create` touches only when no activity made the enrollment; test asserts `active_at` equals the back-dated activity's time. Executed by B, pass.

### FTC-P06-B1-S2 — The last erasure step reports "pending" when exactly one row of budget is left
Optional, low. `step` returns "finished" as `rows < limit`; deleting the profile row with a
budget of 1 gives `1 < 1` false, so `erase_marked` returns pending although the profile is gone.
The next batch finds nothing and corrects it; the only cost is one extra one-second pass.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-B1-R2 (digest 9e515d20…4ab6): adopted — the row deletion runs as the last step outside the pending check and the loop re-selects; the no-progress guard is kept.

---

# Batch B2 review (round FTC-P06-B2-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B2 (06B: documents, contract, log scan); stage batch review; round
[FTC-P06-B2-R1](agent-review-notes.md#ftc-p06-b2-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p06`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`77a2ab0bde30f3d365f9b9ebe73f46a23602267e2d56cde2e2aab443b34d19a4` (exclusion
`plan/flexible-tracking-crm/phases`). Paths relative to `services/attribution/`.

No actionable defect was found in this round.

## Optional suggestions (do not block acceptance)

### FTC-P06-B2-S1 — Add the identifier-in-URL request to the log scan and assert the request line is captured
Optional, low, verification. The run covers resolve, tags (tag text in the path), activities,
contactability, segments, unsubscribe, prospect clicks, export, erasure and maintenance, and
proves capture with three adapter labels. It does not call `GET /v1/profiles?identifier_kind=…&
identifier=…`, the one route that carries an identifier in its URL, and it does not assert that
the HTTP boundary's "request completed" line is in the captured log. Both hold today (the child
process uses a current-thread runtime, so the thread-default subscriber sees the boundary, and
the boundary logs no URL), but those are the two things a later change to request logging would
break. One request and one expected label would pin them.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-B2-R2 (digest eba405ca…7782): adopted — the run now calls the profile list with the identifier in the query string (percent-encoded; the marker fragments would still match if a URL were logged) and requires "request completed" among the captured labels. Executed by B, pass. 2026-12-09 independent recheck FTC-P06-B2-R2b by B′ (Opus 5.5/xhigh), digest eba405ca…7782: confirmed adopted — the request asserts 200 and the person's id, "request completed" occurs only in the boundary line and is required; decisive for URL/query logging by inspection (markers sit in the query string). Executed by B′, pass (`logs/FTC-P06-B2-R2b-reviewer-focused.txt`). Closed. Remaining span-field variant logged separately as FTC-P06-B2-S3 (optional).

### FTC-P06-B2-S2 — Two loose phrases in the guide
Optional, low, documentation. `CUSTOMER-RECORDS.md` says a profile is erased when it shows "no
sign of life (a write that names it)"; do-not-contact entries and a recipient's unsubscribe name
it and do not count (the README's list is exact). It also says "a person can set any stage by
hand"; a key with `profiles:write` can as well. Point the first at the README's list and say
"a permitted caller" in the second.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P06-B2-R2 (digest eba405ca…7782): adopted — the guide lists the signs of life and what is not one, pointing to the README, and names a `links:manage` user or a `profiles:write` key for the manual stage change. 2026-12-09 independent recheck FTC-P06-B2-R2b by B′ (Opus 5.5/xhigh), digest eba405ca…7782: confirmed adopted — the guide's sign-of-life and not-a-sign lists match every `active_at` writer in `src/adapters/crm/` and the README list; the PATCH sentence matches `require(ManageLinks, ProfilesWrite)` in `enrollments::update` and the contract's `x-user-permission`/`x-key-scope`. Closed.

---

# Batch B2 recheck (round FTC-P06-B2-R2b, reviewer B′)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B2 (06B); stage correction recheck of FTC-P06-B2-S1/S2 (round
FTC-P06-B2-R2, performed independently by B′); round note
[FTC-P06-B2-R2b](agent-review-notes.md#ftc-p06-b2-r2b); reviewer **B′ Opus 5.5 / xhigh**
(`claude-opus-5-5`, user-authorized substitute for B); phase `p06`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`eba405ca1f42c95bee1a837bb2d0e8d5a9da511e647f2538add2eb057ade7782` (exclusion
`plan/flexible-tracking-crm/phases`). Paths relative to `services/attribution/`.

No actionable defect was found in this round. FTC-P06-B2-S1 and S2 are adopted as described
(B′'s own verification is in the round note).

## Optional suggestions (do not block acceptance)

### FTC-P06-B2-S3 — The log scan does not see request-span fields for the requests that carry markers in their URL
Optional, low, verification.
- Evidence: the boundary opens `info_span!("attribution_request", request_id, operation)`
  (`src/adapters/http.rs:178`) and logs "request completed" after the span closes (`:195`). The
  test subscriber (`logging_run` in `src/adapters/crm/erasure_tests.rs`) prints span fields only
  on events emitted inside a span. In the run, in-span events come only from the erase, export
  and prospect-click requests (`erasure.rs`, `outreach.rs:407`; maintenance is called directly,
  outside any request span), whose URLs carry UUIDs, a link code and
  `?suppress_identifiers=true`, never a marker. The two requests whose URLs carry markers —
  `GET /v1/profiles?identifier_kind=email&identifier=privatemarker%40…` and
  `PUT …/tags/privatetagmarker` — emit no event inside their span (statement logging is
  disabled, `src/test_support.rs:29`; no tracing call on the list or tag paths). So a later
  change that adds `uri`/`path` to the request span would pass this test, while production's
  JSON subscriber (`src/main.rs`) prints span fields on every in-span event (for example a
  failure warning during such a request). S1 pinned the boundary's own line; this is the
  remaining request-logging variant.
- Suggested: build the test subscriber with
  `.with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)` (span fields are then
  printed once per request) and keep the marker assertions unchanged. Also, the comment "The
  one route that carries an identifier in its URL" is true of the API; the browser page
  `/crm/profiles?identifier=…` (`src/adapters/crm/pages.rs:325`) carries one too, through the
  same boundary and with no tracing of its own, so no extra request is needed — "the one API
  route" would be exact.
- Instruction lesson: none supported beyond B's R1 candidate (pin each logging layer a later
  change could alter); observation only.
- Resolution history: 2026-12-09 open (optional). 2026-12-13 recheck FTC-P06-B3-R1 by B (Gemini 4 Neon (Medium)), digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`: confirmed adopted — `logging_run` in `src/adapters/crm/erasure_tests.rs` adds `.with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)`, asserts `"attribution_request"` is captured alongside `"request completed"` and adapter labels, and updates the comment to "The one API route". Executed by B, pass (`logs/FTC-P06-B3-R1-reviewer-focused.txt`). Closed.

### FTC-P06-B2-S4 — operations.md says the log test runs "every customer-record path"
Optional, low, documentation precision.
- Evidence: `operations.md` "Personal data in customer records" says the test "runs every
  customer-record path with distinctive values" (the test's doc comment says "A representative
  run through every customer-record path"). The plan asks for "a representative run" (06B.4),
  and the run does not call, among others, `PATCH /v1/profiles/{id}`, tag removal, the
  suppression routes directly, `POST`/`PATCH /v1/enrollments`, the timeline,
  activity analytics, the campaign flow, `GET /u/{token}` or the `/crm/…` pages. Today none of
  those paths has a tracing call of its own (B′ searched `tracing::` in `src/adapters/crm/`, the
  shared Postgres/setup/management adapters), so the runtime claim "logs carry no identifier…"
  holds by inspection plus the run; only the description of the test's coverage is overstated,
  and a reader could assume a new route is covered automatically.
- Suggested: "A test (`attribution_profiles_logging_`) runs a representative set of
  customer-record paths (resolve, tags, activities, contactability, profile search, segments,
  unsubscribe and prospect links, export, erasure, maintenance) …", and the same word in the
  doc comment; or extend the run.
- Instruction lesson: cause unknown; observation only.
- Resolution history: 2026-12-09 open (optional). 2026-12-13 recheck FTC-P06-B3-R1 by B (Gemini 4 Neon (Medium)), digest `482f69650ef085cf121dd73c93697186a79a1a5e87afff7010d4ba93a811ab38`: confirmed adopted — `operations.md` ("Personal data in customer records") and `logging_run`'s doc comment now state that `attribution_profiles_logging_` runs a representative set of customer-record paths, and every listed path in `operations.md` was verified exercised in `logging_run`. Closed.
