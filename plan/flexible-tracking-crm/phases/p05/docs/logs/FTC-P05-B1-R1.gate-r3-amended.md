# FTC-P05-B1-R1 — gate text as reviewed at batch review (decision revision r3 with the post-pass amendment to G2's activity leaf)

Copied verbatim from TASK.md (sha256 afc5de00bfc30db6b8ff353ec7d2dac0931c27516dd65d4beeeea90679efcf18) on 2026-12-09 by reviewer B. Differs from logs/FTC-P05-G1-R3.gate.md only in the set-wise activity leaf (S1 adopted), the remeasured segment rows, the serial-query note and the log list.

## Architecture gate B1 (decision revision r3)
r1 is retained at `logs/TASK.gate-r1.md`. r2 answers FTC-P05-G1-R1-F1..F3 and adopts S1 and S2:
- F1: G4 requires a store, and G7 adds the volume, the worst shapes, a decision rule and the timeout response.
- F2: G2 gets a typed table for each operator.
- F3: the resolved ambiguities are recorded (RA1–RA6), and rates and funnels refuse the channel and direction filters.

### G1 — Segments: storage, routes, retry
**Table** `attribution_segments`:
- Columns: `id`, `company_id`, `store_id`, `name` (1–120 characters), `rule jsonb`, `revision`, `created_at`, `updated_at`.
- `UNIQUE(company_id, store_id, name)`; FK to the store.
- Purged before stores.

**Routes:**
- `POST /v1/segments` and `PATCH /v1/segments/{id}`: key `definitions:write` or user `links:manage`.
- `GET /v1/segments`, `GET /v1/segments/{id}`, `GET /v1/segments/{id}/profiles`, `GET /v1/segments/{id}/count`: key `profiles:read` or user `read`.
- No delete route; the plan names none.

**Natural retry:**
- `POST` with an existing name and an identical normalized rule → 200 existing; with a different rule → 409 `segment_exists`.
- `PATCH {revision, name?, rule?}`: equal to the stored state → 200 unchanged before the revision check; otherwise a stale revision → 409 `stale_revision`. A name clash → 409 `segment_exists`.
- Each change writes an audit row.

**Evaluation:**
- Segments are evaluated on demand under the tenant lock with `SET LOCAL statement_timeout='2s'` (as reports). They are never stored as membership.
- `/profiles` uses the existing profile projection and the `(id)` order, with sealed cursors (purpose `segment-cursor`, bound to company, segment, revision and the limit-independent filter).
- `/count` → `{count}`.

### G2 — Rule grammar (validated at write; pure module `application/crm/segments.rs`)
The rule is a JSON object with exactly one key.

**Inner nodes:** `{"all": [..]}`, `{"any": [..]}` (1–32 children) and `{"not": node}`.

**Leaves:**
- `{"attribute": {"key": K, "op": OP, "value"?: V}}`:
  - K is the profile attribute-key token (≤64).
  - OP is one of `eq`, `neq`, `lt`, `lte`, `gt`, `gte`, `in`, `contains` or `exists`.
  - V by operator:
    - `eq` and `neq`: a string ≤2,000 bytes, a finite number or a boolean;
    - ordering operators: a finite number;
    - `in`: 1–32 such scalars;
    - `contains`: a string;
    - `exists`: no value.
- `{"tag": T}`: a tag token.
- `{"kind": "person" | "organization"}`.
- `{"contact_status": "allowed" | "suppressed"}`. It embeds the p01 `SUPPRESSED` expression itself (a `&'static str`), so segments and profile reads cannot drift (S2).
- `{"activity": {"type": NAME, "min_count": 1..1000, "within_days"?: 1..3650, "campaign_id"?: UUID}}`.
- `{"enrollment": {"campaign_id": UUID, "stage"?: TOKEN | "stopped", "ad_id"?: UUID}}`.

**Bounds:**
- Depth ≤4: a leaf at the root has depth 1.
- ≤32 leaves.
- Encoded rule ≤16 KiB.
- Anything else → 400 `rule_invalid`.

**References are checked at write, in the segment's store:**
- campaign → `campaign_invalid`;
- activity type → `type_unknown`;
- ad in the campaign → `ad_invalid`;
- stage in the campaign's list or `stopped` → `stage_invalid`.

Tags are free tokens; a tag of another store simply matches nothing. Later definition changes do not invalidate a stored rule: evaluation matches by value.

**Typed semantics (05A.4, r2).** A stored attribute is a string, number, boolean, or array of strings (p01 `validate_attributes`). Every operator except `exists` first checks the stored type with `jsonb_typeof`. Any other type is false, never an error. A missing key is false for every operator except `exists`, so it matches only `not exists`.

| Operator | Operand | Matches when the stored value is… | Array stored | Other type stored |
| --- | --- | --- | --- | --- |
| `eq` | string, number or boolean | the same type and equal | false | false |
| `neq` | string, number or boolean | the same type and not equal | false | false |
| `lt`, `lte`, `gt`, `gte` | number | a number that compares as stated (`CASE jsonb_typeof(v) WHEN 'number' THEN v::numeric < $n::numeric ELSE false END`; the `CASE` keeps the cast to numbers) | false | false |
| `in` | 1–32 scalars | a scalar (string, number or boolean) equal to one element: `jsonb_typeof(v) IN ('string','number','boolean') AND $n::jsonb @> jsonb_build_array(v)` | false | — |
| `contains` | string | a string with the operand as a substring (`strpos`, no wildcards), or an array of strings with the operand as one element (`v @> jsonb_build_array($n::text)`) | element match | false |
| `exists` | none | present, any type | true | true |

Two consequences are stated in REPORTING.md:
- `neq "x"` does not match `5`, an array or a missing key; `not {eq "x"}` matches all three.
- Number equality is numeric (`1` = `1.0`).

Key presence is tested with `jsonb_exists(p.attributes, $n)`, not the `?` operator (S1).
- `activity` (05A.2):
  - counts the profile's activities of the type, optionally within `within_days` and in one campaign;
  - matches when the count ≥ `min_count`;
  - `link.clicked` counts only rows with `properties->>'scanner_suspected' = 'false'`;
  - the window is measured from `now()`, the transaction clock at evaluation;
  - ~~the subquery stops at `min_count` rows (`LIMIT`)~~ **r3 (S1 of FTC-P05-G1-R3, adopted after the PASS):** compiled set-wise as `p.id IN (SELECT a.profile_id … GROUP BY a.profile_id HAVING count(*) >= min_count)`, read once through `attribution_activities_type_time`; the same membership (the hand-computed segment tests are unchanged and pass).
- `enrollment`: an enrollment in the campaign, optionally at the stage (now) and with the variant.

### G3 — Compilation and the injection model (05A.3, 05A.6)
- `adapters/crm/segments.rs` compiles a validated rule into a boolean SQL expression over the alias `p` (`attribution_profiles`).
- **Parameters:**
  - Every caller value is a bound parameter: keys, tags, type names, values, ids, stages and numbers.
  - They are bound as text and cast in the fragment (`$n::uuid`, `::int`, `::numeric`, `::jsonb`).
  - `$1` and `$2` are always company and store. Numbering continues from a host offset, so the expression can be embedded in other statements (analytics, flow).
- **Fragments:**
  - The only SQL text is `&'static str` literals in that adapter: `"("`, `" AND "`, `" OR "`, `"NOT ("`, and leaf templates whose parameter slots are `$?`. The compiler replaces each `$?` with the next number.
  - No caller text is ever concatenated.
  - Every leaf that reads a table is a literal beginning with `SELECT`, which the compiler wraps in `EXISTS(..)` or a count comparison. The independence guard (`scripts/boundary.py`) scans only string literals that start with a SQL verb, so these literals are scanned and checked against the owned tables.
- **Scope:** every subquery repeats `x.company_id=$1 AND x.store_id=$2` itself rather than relying on the outer `p`.
- **Proof:**
  - a unit test asserts the compiled SQL of a hostile rule contains none of its values;
  - database tests use hostile keys and values (quotes, `--`, `/* */`, `;`, 2,000-byte strings) and assert they are matched as data;
  - a boundary test feeds `boundary.check` a fixture literal with a foreign table, proving the fragment form is scanned.

### G4 — Activity analytics (05B.1–7)
**Route** `GET /v1/activity-analytics` (key `analytics:read`, user `read`) and `/export` (CSV).

**Query:**
- `start`, `end`, `timezone` (half-open interval ≤93 days, as `analytics::Query`), and `store_id`. A store is required (F1a): a user must give `store_id` (else 400 `store_required`); a key uses its own store, and another store is refused as elsewhere. The activity indexes lead with the store, so the interval always bounds the scan;
- filters `type?`, `channel?`, `direction?`, `campaign_id?`, `ad_id?` (variant), `segment_id?`;
- `group_by?` = `day` | `type` | `channel` | `campaign` | `variant`;
- `rate_numerator?` + `rate_denominator?` (both or neither);
- `funnel?` (2–8 comma-separated type names);
- `limit`, `cursor`.

Unknown or duplicate fields → 400. Counted by `occurred_at`; `day` uses `occurred_at AT TIME ZONE tz`.

**Variant is the enrollment's frozen variant (decision):**
- `group_by=variant` and the `ad_id` filter need `campaign_id` (400 `campaign_required`).
- The variant of an activity is `ad_id` of the profile's enrollment in that campaign. Activities without an enrollment group under `null`.
- Why: the A/B unit is the enrolled profile. A reply or review rarely names an ad, but the enrollment's variant is frozen (p03). Grouping by the activity's own `ad_id` would split one profile's funnel across groups.

**Per group:**
- `activities` and `profiles` (distinct) count every activity except scanner-suspected `link.clicked`.
- `suppressed_outbound` counts outbound activities with `suppressed_at_write`. They are also included in `activities`, because the message was sent.
- `suspected_clicks` counts scanner-suspected `link.clicked`.
- **Rate (05B.3):** `{numerator_profiles, denominator_profiles, period_rate}`. `period_rate` is null when the denominator is 0.
  - Allowed with `group_by` none, `day`, `campaign` or `variant`; otherwise 400 `rate_grouping`.
  - Refused with a `type`, `channel` or `direction` filter (400 `rate_filter`). Each can remove the rate's own types and turn a missing numerator into a meaningful-looking 0 (F3).
- **Funnel (05B.4):** `[{type, profiles}]` in order, no percentages.
  - Step k counts profiles whose first unsuspected activity of type k in the interval is ≥ their first of step k−1, and who reached step k−1.
  - Allowed with `group_by` none, `campaign` or `variant` (else 400 `funnel_grouping`); refused with a `type`, `channel` or `direction` filter (400 `funnel_filter`).

**Aggregation (05B.6):**
- One statement:
  1. `base` selects the interval's activities with filters (a segment is evaluated once as a `MATERIALIZED` CTE of profile ids). **r3:** `base` and `keyed` are `NOT MATERIALIZED`, so each measure reads activities directly, in parallel;
  2. **r3:** counts and the rate are one measure, aggregated in two levels (per key and profile, then per key: `profiles` = profiles with a non-suspected activity, rate numerator/denominator = profiles with one of that type). The funnel aggregates per group and profile of first times per step;
  3. measures are joined only by group key. **r3:** the page reads `counts` once; a funnel's steps are a per-row subquery over `reached`, zero for a step nobody reached.
- No join multiplies another measure.
- Paginated by group key with sealed cursors (purpose `activity-analytics-cursor`, bound to company and a filter digest).
- Statement timeout 2 s, as reports.

**Export:** the same rows as CSV, refused over 10,000 rows (400), with formula neutralization; `export::text` becomes `pub(crate)`.

**Segment reference:** a segment of another company or store → 400 `segment_invalid`. It must belong to the required store.

### G5 — Campaign flow (05B.8)
**Route** `GET /v1/campaigns/{id}/flow?start&end&timezone&ad_id?&segment_id?`, with the same permissions and conventions (the timezone is validated and echoed; durations are elapsed time).

**Cohort:** enrollments of the campaign with `entered_at` in [start, end), optionally with the variant and in the segment now.
- Served by `attribution_enrollments_campaign_time`. **r3:** that index covers the cohort (`INCLUDE (profile_id, ad_id, stage)`).
- **r3:** history is read per cohort enrollment through the new covering index `attribution_stage_changes_campaign_enrollment (company_id, store_id, campaign_id, enrollment_id, seq) INCLUDE (to_stage, changed_at)`, with `h.campaign_id = $3`. The history foreign key becomes `(company_id, store_id, campaign_id, enrollment_id) → attribution_enrollments(company_id, store_id, campaign_id, id)` (new `UNIQUE` on enrollments), so a history row's campaign is its enrollment's by constraint, and the predicate cannot drop rows. FTC-N002: the same retained history that "ever entered" uses.

**Stays:** each history row with a non-null `to_stage` starts a stay at `changed_at`. It ends at the next history row's `changed_at` (ended), or is waiting until now (the transaction clock).

**Per stage**, in order: listed non-final stages in list order, then final stages in list order, then `stopped`, then stages seen in history but no longer listed (`listed:false`, at most 32 in token order, `unlisted_truncated` flag):
- `entered`: distinct enrollments with a stay;
- `now`: current stage;
- `median_days_ended` and `median_days_waiting`: `percentile_cont(0.5)` of stay seconds / 86,400; null when there are none. A re-entered stage adds each stay but counts once in `entered`.

**Moves:** for each consecutive pair of history rows with both stages non-null, `{from, to, enrollments, share}`.
- `enrollments`: distinct enrollments that made that move at least once.
- `share` = `enrollments / entered(from)`, between 0 and 1.
- Backward moves appear as their own pairs.

**Other output:** `no_stage` (cohort enrollments whose history has no non-null `to_stage`) and `cohort` (the total). Not paginated; at most (32 + 1 + 32) stages and their pairs.

### G7 — Bounds, volume and the timeout response (r2, F1)
Every read takes the tenant lock (FOR UPDATE), so a slow read delays the company's writes, public redirects included. Existing reports accept the same 2-second ceiling.

**What bounds each read:**
- **Segments:** one store, by construction.
- **Activity analytics:** one store (G4) and ≤93 days of `occurred_at`.
- **Flow:** one campaign, entries within ≤93 days, plus the cohort's history.

A segment inside analytics or flow is evaluated once (a `MATERIALIZED` CTE over the store's profiles).

**Timeout response.**
- A statement that reaches the 2 s deadline (SQLSTATE `57014`) returns **503 `query_timeout`**, the same retryable class existing reports use.
- There is no partial result: the transaction rolls back and the tenant lock is released.
- REPORTING.md says that repeating an identical query will time out again, and to narrow the interval, filters or rule.
- Other database failures keep their existing 503.
- Test (once, competing claimant): a second connection holds `ACCESS EXCLUSIVE` on `attribution_activities` while `/v1/segments/{id}/count` with an activity leaf runs. That call → 503 `query_timeout` after about 2 s, and a company write immediately afterwards succeeds. After the lock is released, the same call → 200.

**Generated volume** (throwaway database, as p02/p03; no pilot data exists):
- 1 company and 2 stores. The second store holds the same volume, to show the store predicate prunes.
- Per store:
  - 100,000 profiles, each with 8 attributes (2 strings, one with 10 values and one unique; 2 numbers; 1 boolean; 1 array of 1–3 strings from 20; 2 sparse keys on 10%), and 0–3 tags from 50;
  - 10 activity types, including `link.clicked` with `scanner_suspected` set on 10%;
  - 1,000,000 activities over 90 days, 1 in 1,000 `suppressed_at_write`, campaign set on half;
  - 50 campaigns with stages `s1…s5, gone` (`s5` final) and 2 variants each;
  - 300,000 enrollments (6,000 per campaign), with 3 history rows each plus their entered rows.

**Worst shapes**, captured with `EXPLAIN (ANALYZE, BUFFERS)` and retained in `logs/p05-plans-*.txt`:
1. Count of a non-selective three-leaf rule (an attribute matching about 50%, plus an activity leaf of at least 3 within 30 days, plus a tag).
2. A page deep in a selective rule (about 0.1% match, cursor near the end).
3. Analytics for 93 days, one campaign, grouped by variant, with a rate, a funnel and a segment.
4. Analytics for 93 days over the whole store, grouped by day, with no other filter (the largest activity scan).
5. Flow for the largest cohort (6,000 enrollments) with a segment.

**Decision rule**, per shape at this volume:
- **< 500 ms:** keep.
- **500 ms to 1.5 s:** keep. Record in plan file 05 and REPORTING.md the projected store size at which the shape reaches the 2 s deadline, and the index or pre-aggregation considered.
- **≥ 1.5 s:** stop and reopen this gate before the batch review with a design change. Candidates: an index for the leaf, a narrower required filter, or pre-aggregation (05B.6: "add pre-aggregation only on measured need").

The measurements and the decision taken go to plan file 05 and the batch evidence.

### G7 r3 — Measured result and the design change (decision revision r3)
**Trigger.** On the G7 volume the r2 statement for shape 4 took **2,075 ms / 2,049 ms** (first / repeat): `base AS MATERIALIZED` wrote the 1,000,000-row interval to disk (80 MB) and sorted it again for the distinct count. A whole-store query with no grouping took 1,927 / 821 ms; there, a distinct count cannot aggregate in parallel, and the planner chose an index range over half the table. Shape 5 (flow) took 1,493–1,656 ms on a first run (≈14,000 random heap reads for 6,000 enrollments and their history) and 60–70 ms repeated. Per the decision rule, this reopens the gate.

**Design change** (code done; each step remeasured, logs below):
1. `base`/`keyed` inlined (`NOT MATERIALIZED`) — G4 item 1.
2. Two-level counts with the rate in the same pass — G4 item 2. Compared per grouping against the distinct count (`logs/p05-plans-aggregation-compare.txt`): faster for none/type/channel/campaign/funnel, ≈10% slower by day (915 vs 845 ms), both in the keep band. One form for all groupings.
3. Funnel steps per page row, so `counts` is read once and stays inlined — G4 item 3.
4. Covering indexes for the flow, and the history foreign key that carries the campaign — G5. Migration edited in place (no backward compatibility).

**Invariants unchanged:** every count and the definitions in G4/G5 and RA1–RA6 (the 9 analytics/flow tests reconcile to the same hand values); one statement per report; the 2 s deadline and 503 `query_timeout`; the tenant lock.

**Failure modes:** a history insert whose campaign differs from its enrollment's now fails by foreign key (no writer does this; the enrollment, activity, prospect, unsubscribe and retention suites pass, 97 tests, `logs/p05-affected-r3.txt`). Write cost: one more index on history, one more unique index on enrollments, a wider campaign-time index (enrollment stage updates were already non-HOT through `attribution_enrollments_campaign_stage`).

**Measured after r3** (ms, first run / repeat; PostgreSQL 18.7 on an Apple-silicon laptop, `shared_buffers` 128 MB, `work_mem` 4 MB, 2 parallel workers; a server restart to empty caches was not done, because the server is shared — the first run follows other statements and is partly cold; pages touched are in the logs):

| Shape | r3 | Band |
| --- | --- | --- |
| 1. count, 50% attribute + activity ≥3/30 d + tag | per-profile leaf 175 / 25; **set-wise 946 / 9** | 500–1,500 |
| 1b. same without the tag | per-profile leaf 1,426 / 390 (50,000 probes); **set-wise 80 / 31** | < 500 |
| 1c. 50% attribute + activity ≥1, no window | set-wise 149 / 40 | < 500 |
| 1d. `not` activity ≥1 (90,000 match) | set-wise 145 / 28 | < 500 |
| 2. deep page, 0.1% rule | 13 / 7 | < 500 |
| 3. one campaign by variant, rate, funnel, segment | 90 / 84 | < 500 |
| 4. whole store by day | 962 / 958 | 500–1,500 |
| 4 + rate | 1,029 / 1,111 | 500–1,500 |
| 5. flow, 6,000 cohort, 50% segment | 74 / 64 | < 500 |
| whole store, no grouping, rate | 261 / 270 | < 500 |
| by type / by channel | 441 / 490, 468 / 461 | < 500 |
| by campaign + rate | 605 / 581 | 500–1,500 |
| whole store, rate + funnel + 50% segment | 481 / 462 | < 500 |
| whole store, funnel | 397 / 423 | < 500 |

**Keep-band records** (plan file 05 and REPORTING.md):
- **Analytics over a whole store:** time is linear in the interval's activities (≈0.96 µs each by day, ≈1.1 µs with a rate). The deadline is reached at about **1.8 million activities in the 93-day interval of one store** (≈19,000 a day). Considered and not added: pre-aggregation (distinct-profile counts, rates and funnels do not sum across days, so a rollup needs per day, key and profile rows, close to the activity volume — 05B.6 "only on measured need"); a covering index (the read is already a parallel sequential scan of the interval; activity properties are needed for the suspected flag). A narrower interval or a type/campaign filter is the remedy the 503 text gives.
- **Segment activity leaf (set-wise, after S1):** cost follows the activities of the type in the window, not the profiles reaching the leaf: shape 1 read the 33,000 `email.sent` activities of 30 days with ≈10,500 heap reads on its first run (≈28 µs per activity), 9 ms repeated. The deadline is reached on a first run at about **70,000 activities of one type in the leaf's window** in one store. Considered and not added: `INCLUDE (profile_id)` on `attribution_activities_type_time` (measured: no index-only scan, because the scanner-suspected filter reads `type_name` and `properties` from the row; `logs/p05-plans-segments-include.txt`); an index `(company_id, store_id, profile_id, type_name, occurred_at)` for the per-profile form, which S1 replaced.

With parallel query off (S2), shape 4 took 2,856 / 1,712 ms (`logs/p05-plans-reports-serial.{sql,txt}`); REPORTING.md states the parallel-query and cache assumptions.

Logs: `logs/p05-plans-volume.sql` (generator), `logs/p05-plans-segments-setwise.{sql,txt}` (hand-edited comparison), `logs/p05-plans-segments-include.txt`, `logs/p05-plans-{segments,reports}-final.{sql,txt}`, `logs/p05-plans-segments-shape1b.{sql,txt}`, the r2 measurement `logs/p05-plans-{segments,reports}-{cold,warm}.txt`, the steps `logs/p05-plans-reports-r3.txt`, `-r4.txt`, `logs/p05-plans-flow-covering.txt`, `logs/p05-plans-aggregation-compare.txt`.

### Resolved ambiguities (r2, F3)
- **RA1 — Variant.** Grouping or filtering by variant uses the variant of the profile's enrollment in `campaign_id`, which is required. Activities counted are those whose own `campaign_id` is that campaign. Activities of profiles without an enrollment in it group under `null`.
  - Consequence: when an enrollment adopts a variant later (p04 `prospect_variant`), earlier activities of that campaign count under it from then on.
  - "Frozen identifiers" (05B.2) is read as: groups carry ids, never current names.
- **RA2 — Funnel chain.** Step k counts a profile only if it reached step k−1 and its first step-k activity is at or after its first step-(k−1) activity, so no step can exceed the one before. Read literally, 05B.4 compares only adjacent steps, which would let step 3 count a profile that skipped step 2.
- **RA3 — Move count.** A move counts distinct enrollments that made it at least once, so its share of `entered(from)` stays within 0–1. A repeated move does not add.
- **RA4 — Rate and funnel filters.** Rates and funnels refuse `type`, `channel` and `direction` filters (G4).
- **RA5 — Counts.**
  - Suppressed outbound activities count in `activities` because the message was recorded as sent; `suppressed_outbound` shows them separately.
  - Scanner-suspected clicks are left out of `activities`, `profiles`, rates, funnels and segment activity leaves because they were most likely not made by a person; `suspected_clicks` shows them.
- **RA6 — Typed `neq`.** `neq` matches only the same stored type (G2).

Each RA is stated in REPORTING.md and the contract descriptions, and each has a test (see the verification plan).

### G6 — Contract, docs, guard
- **Contract:**
  - new paths, schemas and examples (a segment rule, an analytics response, a flow response);
  - `NATURAL_RETRY` gains `POST /v1/segments` and `PATCH /v1/segments/{id}`.
- **REPORTING.md:** activity analytics, variant, rate, funnel, flow definitions, and the "period rate" wording.
- **Guard:** the boundary fixture test (G3).

### Verification plan B1 (focused)
**`attribution_segments_`** (fixed dataset: two companies, two stores each; profiles with typed attributes, tags, activities and enrollments):
- each leaf and each inner node against hand-computed membership;
- depth, leaf, size and child bounds;
- typed comparisons for every operator against a string, a number, a boolean, an array-valued attribute and a missing key (F2), including `"1"` vs `1`, `1` vs `1.0`, and `neq` vs `not eq`;
- foreign campaign, type and ad → 400; a foreign tag matches nothing;
- a `link.clicked` leaf ignores suspected clicks; `within_days` at its edge;
- hostile keys and values;
- count equals the length of the paginated list; cursors are bound;
- permissions and scope; natural retry and stale revision.

**Concurrency:** two competing creations of one name end with one segment.

**`attribution_activity_analytics_`** (fixed ledger):
- two variants through enrollments; a segment; zero-denominator groups (rate null);
- out-of-order activities for the funnel (step 2 before step 1 → not counted); the funnel chain;
- `day` grouping across a DST change (`Europe/Berlin`) and the time-zone edge;
- a foreign segment id; suppressed-outbound and suspected-click counts;
- RA1: a variant adopted after earlier activities moves them under it; activities without an enrollment group under `null`;
- RA2: a profile whose step-3 activity comes before step 2, or with no step 2, is not counted at step 3;
- RA4: `channel` and `direction` with a rate or funnel → 400; a user without `store_id` → 400 `store_required`;
- the grouping and filter refusals; cursor paging; CSV equals the JSON rows and is refused over the limit.
- Every figure is reconciled with totals computed independently in the test from the fixture list.

**`attribution_campaign_flow_`** (fixed history built through the API, with SQL back-dating):
- skipped stages; a backward manual move; a re-entered stage;
- final stages; `stopped` (suppression); unlisted stages;
- two variants; a segment filter; no-stage enrollments; waiting stays;
- interval and time-zone boundaries;
- RA3: a repeated move (s1→s2, back, then s1→s2 again) counts the enrollment once.
- Every count, share and median is reconciled by hand.

**Timeout (G7):** the competing-lock test.

**Query plans:** the five worst shapes of G7 on its generated volume, with the decision rule applied, recorded in plan file 05.

**Affected:** the analytics export helper, purge, contract, boundary.

