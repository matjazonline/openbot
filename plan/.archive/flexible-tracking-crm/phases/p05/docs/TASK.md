# FTC p05 — Segments and activity analytics (TASK)

- **Phase ID:** `p05` (plan `flexible-tracking-crm`, ID prefix `FTC-P05`)
- **Workflow:** `implement-opus-reviewed-2_4`
- **Record root:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/phases/p05/docs`
- **Root/A:** this session (Opus 5.5 / xhigh, confirmed by the user 2026-12-08); root is author.
- **B:** Fable / medium, agent ID a6917b1357a22aaae (continued).
- **Worktree/branch:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, `resume-interrupted-task`. Starting commit `8e73f7f0`; no commits since.
- **Prerequisites:** p01–p04 accepted. p04 was accepted 2026-12-09 at digest `5d91a7d452d68bedf5e63bd3c1d43a4fa1824c55918cc2d534f222f283787d49`; the p05 delta is relative to `../../p04/docs/logs/FTC-P04-B1-R1.snapshot.txt`.
- **Snapshot exclusion:** `plan/flexible-tracking-crm/phases`.
- **Coordination:** revision 11 (p05 row added; revision 10 checked at start). Applicable here:
  - FTC-I001..I003 r1.
  - FTC-N002 r1 (p03 → p05): "ever entered" comes from the entered-stages table, and the flow reads stage history. Both see the same retained history.
  - FTC-N003 r2 (p04 → p05): reports must be able to exclude scanner-suspected `link.clicked` activities.
  - FTC-N001 targets p06 only.
- **Context:** default auto-compaction (user choice).

## Original requirements
- `plan/flexible-tracking-crm/05-segments-and-activity-analytics.md` (05A–05C)
- `plan/flexible-tracking-crm/README.md`
- `services/attribution/REPORTING.md` (report conventions)
- `AGENTS.md`, `services/attribution/AGENTS.md`

## Batches
- **B1 = 05A + 05B:** segments, activity analytics, campaign flow. Architecture gate below: rule compilation, its injection model and the guard, aggregation shapes, and the definitions of variant, rate, funnel and flow.
- **B2 = 05C:** dashboard pages, `automation_link` and the browser journey. Gated briefly at its start if it needs a decision (the `automation_link` config key).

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

## Architecture gate B2 (05C; decision revision r2)
Why a gate:
- a campaign schema and contract change (`automation_link`), including its origin-validation rule;
- the authorization model of the new pages and their only write control;
- the scope decisions that 05C leaves open (H1, H5, H6).

### H1 — Pages and their data
Pages are server-rendered by a new `src/adapters/crm/pages.rs` (with views), following `analytics/dashboard.rs`:
- the session cookie; `identity.service.company(token, company, Permission::Read)`; the admission permit;
- `company_id` and `store_id` query fields (a store is required, as the CRM reads require for users);
- **r2 (S2):**
  - every CRM page has a store selector, populated from the company's stores as on the reports page;
  - the reports page navigation gains a "Customer records" link to `/crm/profiles`;
  - CRM pages link to each other through a shared navigation (Profiles, Segments, Activity types) and from campaign names;
- **r2 (F3) — deadlines and failure:**
  - each database read on a page is its own transaction, with its own tenant lock and its own 2 s deadline;
  - if any read for a page fails, or reaches the deadline (`query_timeout`), the whole page is an error page with the API's status and code. It never shows a partial set of numbers as complete, and the message says which read did not finish and to narrow it;
  - pages with more than one evaluation: the campaign page (stage counts, then the variant report) and a two-variant flow comparison (two flows).
- ordinary GET navigation, sealed cursors, an error page with `role="alert"` and the right status, and empty states.

Pages call the same adapter functions as the JSON routes, so pages and API agree by construction. Pages:
- `/crm/profiles`: identifier and tag filters (the profile-list query), or a segment (the segment-profiles query). A segment together with an identifier or tag is refused with an inline error: the segment route has no such filter, and combining them would page incorrectly.
- `/crm/profiles/{id}`:
  - attributes (key/value text);
  - tags;
  - enrollments (campaign, stage, variant, entered);
  - the activity timeline (cursor-paged).
- `/crm/activity-types`.
- `/crm/segments` and `/crm/segments/{id}`:
  - the list shows names and links;
  - **the count is shown on the segment's own page, not in the list**: each count is a rule evaluation of up to 2 s under the tenant lock, and a list page of 25 could take 50 s;
  - the segment page shows the rule as readable text, the count, and a link to its profiles.
- `/crm/campaigns/{id}`:
  - stage counts: current enrollments per stage, plus `stopped` and no stage. This is a new read that groups enrollments by stage over `attribution_enrollments_campaign_stage`, one campaign, under the tenant lock and deadline. **r2 (F3):** it is added to the G7 measurement set as shape 7: the largest campaign of the G7 volume, with the same decision rule, recorded in plan file 05;
  - the per-variant report: activity analytics by `variant` for the campaign over a chosen period (default the last 30 days), with optional rate and funnel fields;
  - the automation link.
- `/crm/campaigns/{id}/flow`, drawn from the flow function:
  - filters: entry period, one variant or two side by side (two evaluations), and a segment;
  - **diagram (r2, F1):**
    - stages left to right, final stages and `stopped` last;
    - the stage boxes are ordinary, accessible HTML: an ordered list, one item per stage, with its name, entered count, waiting count, median days and drill-down links;
    - only the decorative SVG arrows between boxes are `aria-hidden` and contain nothing focusable;
    - the moves, with enrollments and share, are in the table view and as visible arrow labels;
    - on a narrow screen the list stacks vertically;
  - **table view:** the same numbers as stage and move tables;
  - **drill-down (r2, F2):** each stage box has two keyboard-focusable links, "now here" (its waiting count) and "ever entered" (its entered count), to the page-only `/crm/campaigns/{id}/flow/members?stage&mode=now|ever` plus the flow's own filters (entry period, variant, segment). It lists exactly the flow's cohort:
    - enrollments of the campaign with `entered_at` in the period;
    - optionally the variant;
    - optionally in the segment now;
    - with `e.stage = stage` (now), or with a row in the entered-stages table for that stage (ever; the same history the flow reads, by FTC-N002);
    - paged by `(entered_at DESC, id DESC)` with a sealed cursor bound to the filters;
    - each row links to the profile page.

    This is a page-only read in the reports adapter, reusing the flow's cohort fragments; `GET /v1/enrollments` is unchanged. ~~`stopped` and "no stage" have no drill-down~~ **Note (FTC-P05-G2-R2-F5):** `stopped` is a stored stage value (`application/crm/enrollments.rs` `STOPPED`), with history and entered-stages rows, so its box has both lists, served by the same read. Only "no stage" has no list. A test asserts that each list's length equals its box's number, including `stopped`.

All untrusted text is HTML-escaped by the existing view escaping: attribute values, properties, tag text, names and stage tokens. Nothing untrusted is placed in a script or style context.

### H2 — The one write control, and permission-dependent controls
- On the profile page, users with `links:manage` (the permission `PUT/DELETE /v1/profiles/{id}/tags/{tag}` already requires) see tag add/remove controls.
  - A small `assets/crm.js` calls the existing routes with `X-CSRF-Token`; these writes are naturally idempotent. The token and company id reach the script through `data-csrf` / `data-company` attributes on the control, as `reports.js` receives them.
  - Other users do not get the controls. The server refuses them as it does today (403).
- No other page writes.
- The same rule applies to the automation link: it is set only through the campaign API, never from a page.

### H3 — `automation_link` on campaigns
- **Schema:** `attribution_campaigns.automation_link text NULL`, with `CHECK (octet_length(automation_link) <= 2048)`. The migration is edited in place.
- **API:**
  - optional on `POST /v1/campaigns`;
  - on `PATCH /v1/campaigns/{id}`, absent means unchanged and `null` clears it, like `advertised_product_id`;
  - returned in campaign responses;
  - it takes part in the idempotency fingerprint.
- **Validation:** in `application/catalog.rs`, before storage. It must:
  - parse as an absolute URL;
  - have no user info and no fragment;
  - be at most 2,048 bytes;
  - have an origin exactly equal to the configured `ATTRIBUTION_OPENBOT_ORIGIN`. Startup already requires an HTTPS origin, or HTTP on a loopback host (`infra/config.rs` `origin`). So outside loopback, an accepted link is HTTPS.

  Otherwise → 400 `automation_link_invalid`. **Amended in place at implementation (D-B2-1, accepted in FTC-P05-B2-R1; FTC-P05-B2-S2):** the refusal is 400 `invalid_request`, the catalog's uncoded refusal, as the contract states.
- The configured origin reaches the catalog from the existing identity config. A change of configured origin leaves stored links as they are; the page renders only links whose origin still matches, so a stale link is hidden, not followed.
- **Rendering:** a plain `<a href>` with `rel="noreferrer"`. The service never fetches it.
- **r2 (F4):**
  - The stored and rendered value is the parsed URL's serialization (`Url::as_str`).
  - Before parsing, input with any whitespace or control character is refused. The URL parser would silently strip or encode these.
- **Tests:**
  - a link on another origin;
  - an explicit default port (`https://host:443/x` is accepted and stored without the port);
  - a host that only starts with the configured host (`https://openbot.example.evil.test`);
  - embedded whitespace, a tab and a control character;
  - `http` when the config is HTTPS;
  - user info;
  - over 2,048 bytes;
  - clear and unchanged on PATCH;
  - the stale-origin page case.

### H4 — Browser journey `attribution_profiles_browser_`
- **Files:** `src/adapters/crm/browser_tests.rs`, plus `browser/profiles.mjs` in the style of `browser/reports.mjs`:
  - pinned Playwright 1.65.1 Chromium;
  - fixture role switching through `/fixture/role/{mode}`;
  - `ATTRIBUTION_PLAYWRIGHT_MODULE` support.
- **The journey covers:**
  - role-based tag controls, with a 403 for a hidden control;
  - a script-bearing attribute and tag rendered as text, with `window.injected` undefined;
  - tenant switching, where a foreign company shows nothing;
  - page values agreeing with API fetches made from the page;
  - the flow page and its table matching the flow fixture;
  - keyboard access to the stage drill-down, through to the profile timeline;
  - a narrow viewport with no horizontal overflow, and the stages stacked;
  - the automation link refused on another origin, through the API in the journey and in a Rust test.
- **Wiring:** the prefix goes into `scripts/verify.py`, `.github/workflows/attribution-service.yml`, and any root runner that lists browser prefixes; `node --check browser/profiles.mjs assets/crm.js` goes into verify.py.
- **r2 (F1):** the journey asserts that no focusable element sits inside an `aria-hidden` subtree on the flow page, and that each drill-down list's length equals its box.
- **r2 (S1):** the local Playwright is installed with `npm ci` from a copy of `services/attribution/browser/` (lockfile integrity). The three earlier browser prefixes are also run once, for the p06 record.
- **Local run:** with Playwright installed in the scratchpad (`ATTRIBUTION_PLAYWRIGHT_MODULE`, `PLAYWRIGHT_BROWSERS_PATH`). If that is impossible here, the journey is recorded as NOT EXERCISED and carried to the p06 gate, as earlier phases did.

### H5 — Rust page tests
`attribution_crm_pages_` (database-backed, HTML parsed):
- every page renders for a reader;
- a foreign company or store gives an error page;
- escaping of hostile attribute, tag, segment and stage text;
- pages agree with the JSON routes for the same fixture;
- the segment-with-tag refusal;
- stage counts reconcile by hand;
- the flow table equals the flow JSON;
- drill-down rows (now and ever);
- tag controls present only with `links:manage`;
- a stale automation link is hidden.

### Resolved ambiguities B2 (r2, F4)
- **RA7 — "segments with their count":** the count is on each segment's page, not in the list. Each count is a rule evaluation of up to 2 s under the tenant lock.
- **RA8 — Profile filters:** a segment is not combined with identifier or tag filters. The combination is refused on the page.
- **RA9 — Page writes:** the only write a page offers is tag add/remove on the profile page. The automation link is set through the campaign API.
- **RA10 — "an HTTPS URL":** the rule is "the configured Openbot origin". It is HTTPS wherever that origin is (startup requires it outside loopback). It differs from the plan's wording only on a loopback deployment, where it is the only workable rule.
- **RA11 — Drill-down scope:** the lists are the flow's cohort (F2). Every stage box has both lists, including `stopped` (F5); only "no stage" has none.

### H6 — Carried from B1 (B's optional suggestions)
- **S1:** the contract states that an empty `contains` operand is refused.
- **S2:** `operations.md` names parallel query (`max_parallel_workers_per_gather` ≥ 2) as a deployment requirement for the report bounds.

### Verification plan B2
- **Focused:** `attribution_crm_pages_`, `attribution_campaigns_automation_link_` (catalog), the p05 B1 prefixes, the affected catalog campaign tests, contract, boundary and `node --check`.
- **Browser:** `attribution_profiles_browser_` (H4).
- **Affected:**
  - catalog campaign create/patch/idempotency tests;
  - the dashboard browser and page tests, because the CSS/JS assets are shared;
  - the full service suite once at the end of the batch.

## Implementation B1 (05A + 05B)
**Changed** (services/attribution unless noted):
- `migrations/202611150001_foundation.sql`:
  - `attribution_segments`;
  - r3: enrollments `UNIQUE(company_id,store_id,campaign_id,id)`, the covering `attribution_enrollments_campaign_time`, the campaign-carrying history FK, and `attribution_stage_changes_campaign_enrollment`.
- `src/adapters/retention/prune.rs`: segments purged before stores.
- `src/application/crm/{mod,segments,reports}.rs`: pure grammar, queries and `flow_order`; `Status::Unavailable` → 503.
- `src/adapters/crm/{segments,reports}.rs`: compiler, routes, statements; `analytics_sql`/`flow_sql` build the measured text.
- `src/adapters/crm/http.rs`: 7 routes.
- `postgres.rs`: `projection()` is `pub(crate)`.
- `src/adapters/analytics/{mod,export}.rs`: `export::text` is `pub(crate)`.
- Tests:
  - `src/adapters/crm/{segments,reports}_tests.rs`, registered in `src/adapters/catalog/http_tests.rs`;
  - `scripts/test_boundary.py`;
  - `contract/test_contracts.py`.
- Contract: `contract/attribution.openapi.json` and 3 examples.
- Docs:
  - `README.md` "Segments";
  - `contract/README.md`;
  - `REPORTING.md` "Customer-record reports" (measured bounds, and the parallel-query assumption, S2);
  - plan file 05, 05B.6 "Measured".

**Implementation decisions** (within the gate):
- **Contact-status leaf:** reuses the profile projection's `SUPPRESSED` fragment from `postgres.rs`. It correlates through `si.company_id=p.company_id AND si.store_id=p.store_id`, which a unit test asserts.
- **Access:**
  - segment writes: key `definitions:write` or user `links:manage`;
  - segment reads: key `profiles:read` or user `read`;
  - analytics and flow: key `analytics:read` or user `read`.
- **Caller values:** bound as text and cast inside the fragment, so none reaches SQL text. Placeholders are renumbered from the host statement's offset.
- **Group key:** an empty key in the statement is the `null` group in JSON. Pages order by `k COLLATE "C"`.
- **Flow statistics:** computed in SQL; the stage order and the unlisted cap (`flow_order`) are applied in Rust.

**Verification mapping** (criterion → test, decisive assertion):

`attribution_segments_` (fixture: two companies, two stores; P1–P5 with typed attributes, tags, activities and enrollments):
- **Each leaf and node; typed comparisons (G2, F2)** — `attribution_segments_each_leaf_and_node_matches_by_hand`. About 60 rules, each compared with a hand-written membership:
  - `"5"` vs `5`;
  - stored `1.0` matching `eq 1`;
  - `neq` vs `not eq`;
  - arrays, missing keys, every operator;
  - tags (a foreign tag matches nothing);
  - kind and contact status;
  - activity `min_count`, `within_days` at its edge, campaign, suspected `link.clicked` ignored;
  - enrollment stage and variant;
  - nested `all`/`any`/`not`.
- **Depth, leaf, size, child and string bounds; names** — `attribution_segments_rules_refuse_bad_shapes_and_bounds`, `…_rules_parse_every_node_and_leaf`, `…_names_are_bounded` (pure).
- **Hostile keys and values never reach SQL; sequential placeholders** — `attribution_segments_compiled_sql_carries_no_caller_text`.
- **Fragments that read tables are guard-visible and scoped** — `attribution_segments_fragments_that_read_tables_are_guard_visible`; `test_attribution_boundary_compiled_rule_fragments_are_scanned` (guard fixture).
- **Foreign campaign/type/ad/stage → 400; natural retry, `segment_exists`, `stale_revision`, unchanged PATCH, audit** — `attribution_segments_writes_refuse_foreign_references_and_retry_naturally`.
- **Permissions, store scope, count = paged length, cursor bound to segment and revision** — `attribution_segments_access_store_scope_and_cursor_binding`.
- **Concurrency (competing claimants)** — `attribution_segments_competing_creations_store_one_segment`.
- **Timeout through the route (G7)** — `attribution_segments_deadline_refuses_whole_and_releases_the_lock`:
  - a second connection holds ACCESS EXCLUSIVE on activities;
  - the call gives 503 `query_timeout` after ≥ 1.9 s;
  - a tag write succeeds right afterwards;
  - after release the call gives 200 with count 3.
- **Purge** — `attribution_segments_lifecycle_deleted_company_refused_and_purged` (reads refused, then 0 rows after retention).

`attribution_activity_analytics_` (a ledger of 21 activities; totals computed independently in the test):
- **Overall, type, channel, campaign; day in Europe/Berlin across DST; segment; filters; variant; adopted variant (RA1)** — `attribution_activity_analytics_reconcile_with_the_ledger`.
- **Rates; null for a zero denominator; funnels per variant; out-of-order steps (RA2); adoption; segment; contract conformance** — `…_rates_and_funnels_by_variant`.
- **Refusals (RA4 channel/direction, `store_required`, foreign segment, `rate_*`/`funnel_*`); access; paging; CSV equals JSON** — `…_refusals_access_paging_and_export`.
- **Export over 10,000 rows → 400 `export_too_large`** — `…_export_refuses_more_than_ten_thousand_rows`.
- **Query conventions and ambiguity refusals** (pure) — `…_queries_follow_the_report_conventions`, `…_refuse_ambiguous_rates_and_funnels`.
- **Guard visibility** — `…_fragments_that_read_tables_are_guard_visible`.

`attribution_campaign_flow_`:
- **Stays, moves (RA3), medians, shares, `stopped`, unlisted, `no_stage`, waiting, variant, segment, interval and time zone, reconciled by hand** — `attribution_campaign_flow_reconciles_stays_moves_and_filters_by_hand`.
- **Stage order** — `…_orders_listed_final_stopped_then_unlisted` (pure).

Contract and query plans:
- **Contract:** `test_attribution_contract_segment_rules_reject_more_than_one_node_and_unknown_leaves`, `…_reports_never_offer_percentages_or_unbounded_pages`; the real responses of the analytics tests are checked against the schemas.
- **Query plans (G7):** G7 r3 above, with logs.

**Affected pre-existing:**
- CRM, retention, analytics and dashboard export: `logs/p05-pre-existing-affected.txt` and, after r3, `logs/p05-affected-r3.txt` (97 passed);
- the whole service suite, foundation gate, clippy and fmt: see "Commands B1".

**Gaps:**
- The query-plan first runs are partly cold. The server is shared, so it was not restarted.
- The volume is generated, since no pilot data exists. The laptop configuration is stated with the numbers.
- CSV formula neutralization goes through `export::text`. A dangerous prefix cannot occur in an id, a type name or a date, so it is exercised only by the existing analytics export tests.
- The contract examples are hand-written. Real responses are what is tested for conformance.
- B2 (dashboard and browser) is not in this batch.

**Commands B1** (after the last source change; env `CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false SQLX_OFFLINE=true ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`):
- `cargo fmt --check` → pass (`logs/p05-fmt.txt`);
- `cargo clippy --locked --offline --all-targets -- -D warnings` → pass (`logs/p05-clippy.txt`);
- `RUST_MIN_STACK=2097152 cargo test --locked --offline --all-targets` → 208 passed, 3 ignored, 0 failed (`logs/p05-b1-service-tests.txt`);
- focused `attribution_segments_ attribution_activity_analytics_ attribution_campaign_flow_` → 20 passed (`logs/p05-focused.txt`);
- `scripts/verify.sh foundation` (migration, sqlx offline, boundary + 13 boundary tests, 19 contract tests) → pass (`logs/p05-foundation.txt`);
- query plans → G7 r3. The report plans predate S1, but their segment has no activity leaf, so S1 does not change them.

**Artifact:** base `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, digest `d0009c09d25ac03ac1cd94d0ec9f50b84ed93a61b197bb8ed7b1c9b13151ae02`. Exclusion: `plan/flexible-tracking-crm/phases`. Manifest `logs/FTC-P05-B1-R1.evidence.json`: 6 PASS, validated.

## Implementation B2 (05C)
**Changed** (services/attribution unless noted):
- `migrations/202611150001_foundation.sql`: `attribution_campaigns.automation_link text CHECK (octet_length(automation_link) <= 2048)` (edited in place).
- `src/application/catalog.rs`: `CampaignWrite.automation_link`; `CampaignUpdate` (replaces `DimensionUpdate`; `automation_link` absent = unchanged, `null` = clear); `Mutation::with_openbot`; `automation_link()` and `automation_link_current()`; unit test.
- `src/adapters/catalog/{postgres,http}.rs`: projection, insert, `CASE WHEN` update; the rule applied before storage with the configured origin.
- `src/adapters/crm/reports.rs`:
  - `campaign_in` (the flow's campaign checks, shared by the three campaign reads; `flow` now calls it);
  - `stage_counts` (`STAGE_COUNTS`, G7 shape 7);
  - `flow_members` (`MEMBERS_OPEN/MEMBERS/MEMBERS_CLOSE`, the flow's cohort fragments; page size 50; sealed cursor `flow-members-cursor` bound to company, campaign and a digest of period, variant, segment, stage and mode); 4 fragments added to `FRAGMENTS`.
- `src/adapters/crm/pages.rs` (new): 8 page routes plus `/assets/crm.js` and `/assets/crm.css`; mounted in `crm/http.rs`.
- `src/adapters/analytics/views.rs`: "Customer records" in the reports navigation.
- `assets/crm.js`, `assets/crm.css`, `browser/profiles.mjs` (new).
- Tests: `src/adapters/crm/pages_tests.rs` and `src/adapters/crm/browser_tests.rs` (new; registered in `catalog/http_tests.rs`); `catalog/http_tests.rs` route test extended (tab, control character, over 2,048 bytes; `Campaign` schema conformance).
- Contract: `Campaign`/`CampaignWrite` gain `automation_link`; `CampaignUpdate` replaces `DimensionUpdate` on `PATCH /v1/campaigns/{id}`; `SegmentAttributeLeaf` states the empty-`contains` refusal (H6 S1).
- Docs: `README.md` (pages, four browser journeys, the origin key), `REPORTING.md` ("Customer-record pages", page read bounds, `contains`), `operations.md` (parallel query as a deployment requirement, H6 S2; effect of changing the Openbot origin on stored links).
- Wiring: `scripts/verify.py` (`node --check assets/crm.js browser/profiles.mjs`; prefix `attribution_profiles_browser_`), `.github/workflows/attribution-service.yml` (new step). No root runner lists browser prefixes (searched the repository outside `plan/`).
- Plan file 05: "Recorded (p05, batch B2)" under 05C with shapes 7 and 8.

**Implementation decisions and deviations from gate r2** (for B to judge):
- **D-B2-1 `automation_link` refusal code.** The gate says 400 `automation_link_invalid`; the implementation returns 400 `invalid_request`. The catalog's refusals are all identity `Failure::Invalid` (no coded catalog failures exist); a code for one field would add a coded error path through the catalog adapter. The contract states 400 `invalid_request`. If B requires the gate's code, it is a contained change in `catalog/http.rs`.
- **D-B2-2 segment with identifier or tag.** Refused as a whole-page 400 error (`role="alert"`, the message names the combination), not an inline error beside the form. The HTTP boundary replaces every non-JSON error body that lacks the `SafeError` marker, and `html.rs` documents that only its escaped constructor mints it; a second minter was tried and reverted to keep that invariant.
- **D-B2-3 store selection.** The gate says a store is required; a page without `store_id` uses the company's first listed store, so the reports-navigation link (company only) lands on a page. Every CRM read still receives an explicit store, and a `store_id` the user cannot list is 404.
- **D-B2-4 bounded lookups.** Campaign and variant labels, the flow's variant and segment selectors, and the profile page's enrollment list read the first 100 items of the store (the list routes' maximum page). Beyond that, labels fall back to IDs and selectors omit items. Not paged further in this batch.
- **D-B2-5 untrusted text.** Tags (`^[a-z0-9][a-z0-9_-]{0,63}$`) and stages (`^[a-z][a-z0-9_]{0,63}$`) are tokens by CHECK constraint, so hostile text cannot be stored there; they are still escaped. The hostile-text tests use display names, attribute values, activity properties and segment names.
- **D-B2-6 arrow labels.** Visible arrows join adjacent boxes in display order and carry that move's count and share; every move, including skips and backward moves, is in the moves table.
- **D-B2-7 members statement.** The ever-entered `EXISTS` carries `x.campaign_id=$3`: the first measurement found it reading the store's whole entered-stages index (60,000 rows, 179 ms cold); with the predicate it reads the campaign's range (shape 8b: 2.0 / 1.9 ms, 51 rows).
- **D-B2-8 shared campaign checks.** `campaign_in` is the flow's former inline code (campaign row with the caller's store scope, enabled store for users, `check_campaign` for the variant). `flow`'s behavior is unchanged; its tests pass.

**Verification mapping B2** (criterion → test → decisive assertion):
- 05C.1, H1 (profiles, filters, profile page, activity types, segments, campaign page) → `attribution_crm_pages_profiles_profile_tags_and_escaping`: list rows 4, tag filter 2, identifier filter 1, segment 2; profile page shows attributes, enrollment (`won`), timeline (`email.sent`); profile display name and tags equal `GET /v1/profiles/{id}`; segment page count 2 equals `GET /v1/segments/{id}/count`, list page shows no count (RA7); activity types row. `attribution_crm_pages_campaign_flow_members_and_automation_link`: stage rows `new 1`, `won (final) 1`, `stopped 1`, `(no stage) 1` by hand; variant row equals `GET /v1/activity-analytics?group_by=variant` (one group, the ad, 1 activity).
- 05C.2, H1 diagram/F1/F2/F5 → same test: cohort 4; boxes are `<ol class="crm-stages">` items, count equals the API's stages; `aria-hidden` count equals arrow count and no arrow holds a link or button; each stage-table row (entered, now, both medians) equals the flow JSON; every API move appears as a table row; drill-down links number 2 × stages, include `stage=stopped`, and each list's row count equals the number on its link; now/ever lists by hand (`new` now {P1}, ever {P0,P1,P2}; `stopped` now and ever {P2}); segment narrows ever-`new` to {P0,P2}; unknown variant refused; `New` → 400 `stage_invalid`; 51 entries page 50 + 1 with P1 last; a cursor reused under another mode → 400 `cursor_invalid`.
- 05C.3, H3 → `attribution_campaigns_automation_link_rule_is_the_configured_origin` (unit: default port stored without it, case, prefix host, path-embedded origin, http, other port, user info, fragment, whitespace, tab, BEL, relative, empty, over 2,048, percent-encoding expansion, `automation_link_current`); `attribution_campaigns_automation_link_origin_bound_and_cleared` (route: create, 10 refused links → 400 `invalid_request`, absent keeps, `null` clears, set, read; every body conforms to `Campaign`); page test: current link rendered with `rel="noreferrer"`, link on another origin hidden.
- 05C.4, H2 (CSRF, escaping, focus, empty/error states) → page tests: escaped display name, attribute, property, segment name; `failed_read_is_a_whole_page_error`: `attribution_enrollments` locked → 503 page with `role="alert"`, `query_timeout`, no stage table and no variant section, then 200 once released (F3); browser: tag add/remove through `crm.js` with the CSRF token, keyboard throughout.
- 05C.5, H2 → page test: controls and `data-csrf` for a link manager; none for a reader (mode 3), and `PUT …/tags/vip` → 403. Browser: the same, with the hidden control's write refused (403) from the page.
- 05C.6, H4 → `attribution_profiles_browser_pages_tags_flow_and_drill_down` PASS (Chromium 159 headless shell, Playwright 1.65.1): reports-nav link; escaped attribute and segment text with `window.injected` undefined; page equals API (profile, flow table); keyboard tag add/remove and the stored result checked in Rust (`["kept"]`); reader without controls, 403; segment count; stage counts; off-origin link → 400 through the API in the journey and not stored (checked in Rust); no focusable element under `aria-hidden`; drill-down lengths; keyboard drill-down to the profile timeline; 390 px viewport without horizontal overflow and with stacked boxes; mode 7 foreign company shows only its own store and profile, and this company's profile is an error there.
- H5 → `attribution_crm_pages_every_page_renders_for_a_reader_and_not_for_a_foreign_company`: all 8 pages 200 without an alert for a reader; all 8 with a foreign `company_id` → 4xx alert without this company's data; record pages under another store of the company → 404 alert.
- H6 → contract `SegmentAttributeLeaf` text; `operations.md` paragraph; REPORTING sentence.
- RA8 → segment + tag → 400 alert, no list (D-B2-2). RA9 → only tag controls write (code: `pages.rs` has no other write; `crm.js` only PUT/DELETE tags). RA10 → unit test. RA11 → drill-down assertions above.
- G7 shape 7 and the members read → `logs/p05-plans-shape7-8.txt` (r1: `-r1.txt`), recorded in plan file 05.

**Unproved by these stand-ins:** the browser runs here lack `test-network-isolation.sh` (p06 `verify.py full` adds it); CI's Linux Chromium was not run.

**Commands B2** (from `services/attribution`, env `CARGO_PROFILE_DEV_STRIP=false CARGO_PROFILE_TEST_STRIP=false SQLX_OFFLINE=true ATTRIBUTION_TEST_ADMIN_URL=postgres://mac03@127.0.0.1/postgres`):
- `cargo test --locked --offline --all-targets` → 214 passed, 0 failed, 4 ignored (browser) — `logs/p05-b2-service-tests.txt`.
- focused `cargo test --locked --offline --lib -- attribution_crm_pages_ attribution_campaigns_ attribution_segments_ attribution_activity_analytics_ attribution_campaign_flow_ attribution_dashboard_pages_` → 27 passed — `logs/p05-b2-focused.txt`.
- browser (`ATTRIBUTION_PLAYWRIGHT_MODULE`, `PLAYWRIGHT_BROWSERS_PATH` in the scratchpad) `cargo test --locked --offline --lib <prefix> -- --ignored --nocapture` for `attribution_profiles_browser_`, `attribution_dashboard_browser_`, `attribution_setup_browser_`, `attribution_checkout_handoff_browser_` → all PASS — `logs/p05-b2-browser-<prefix>.txt` (the last three ran before D-B2-7's predicate, which they do not exercise).
- `cargo fmt --all -- --check`, `cargo clippy --locked --offline --all-targets -- -D warnings` → clean — `logs/p05-b2-{fmt,clippy}.txt`.
- `bash scripts/verify.sh foundation` (venv Python, toml shim) → exit 0 — `logs/p05-b2-foundation.txt` (migration, SQLx offline, boundary guard, contract tests).
- `node --check assets/crm.js browser/profiles.mjs` → ok.
- `psql -d p05_plans -f logs/p05-plans-shape7-8.sql` → `logs/p05-plans-shape7-8.txt`.

## Status
- Gate B1 r1: B returned FTC-P05-G1-R1-F1..F3 (changes required) and S1, S2.
- Gate B1 r2 revised (F1–F3 addressed; S1 and S2 adopted); recheck FTC-P05-G1-R2 requested.
- **Gate B1 r2: PASS** (B, FTC-P05-G1-R2), with no open finding. Carried to the batch review: the plan bands, a timeout test through the route, the typed table against the code, the guard fixture, and the RA statements.
- B1 implementation complete; G7 measured: shape 4 over 1.5 s on the r2 statement → **gate B1 reopened at r3** (G7 r3; G4 and G5 amended). Recheck FTC-P05-G1-R3 requested.
- **Gate B1 r3: PASS** (B, FTC-P05-G1-R3). Optional suggestions:
  - S1 adopted: set-wise activity leaf, remeasured;
  - S2 adopted: REPORTING states the parallel-query and cache assumptions, with a measured serial figure.
- Batch review **FTC-P05-B1-R1** requested on digest `d0009c09…ae02`.
- **B1 accepted in phase (2026-12-09)**: B PASS FTC-P05-B1-R1 for digest `d0009c09d25ac03ac1cd94d0ec9f50b84ed93a61b197bb8ed7b1c9b13151ae02`. Root recomputed the same digest (base `8e73f7f0`, exclusion `plan/flexible-tracking-crm/phases`); manifest valid (6 PASS); coordination r12. The set-wise amendment to G2 is confirmed by B. No open finding.
- Carried to B2 (optional, change the artifact): FTC-P05-B1-S1 (state the empty-`contains` refusal in the contract) and FTC-P05-B1-S2 (parallel query as a deployment requirement in operations.md).
- Next: batch B2 (05C).
- Gate B2 r1 written (H1–H6); review FTC-P05-G2-R1 requested.
- Gate B2 r1: B returned FTC-P05-G2-R1-F1..F4 (changes required) and S1, S2. **Gate B2 r2** revised: F1–F4 addressed, S1 and S2 adopted. Recheck FTC-P05-G2-R2 requested. r1 is retained in `logs/TASK.gate-b2-r1.md`.
- **Local browser runs available (2026-12-09).** Pinned Playwright 1.65.1 and Chromium headless shell 159.0.8154.6 are installed in the session scratchpad, not globally and not in the repo. Run browser tests with `ATTRIBUTION_PLAYWRIGHT_MODULE=<scratchpad>/pwci/node_modules/playwright/index.mjs PLAYWRIGHT_BROWSERS_PATH=<scratchpad>/pw/browsers cargo test --locked --offline --lib <prefix> -- --ignored --nocapture`. Baseline: `attribution_dashboard_browser_` passes (`logs/p05-baseline-dashboard-browser.txt`). The scratchpad can be cleared, in which case reinstall with `npm ci` in a copy of `services/attribution/browser/` (lockfile integrity, S1 of FTC-P05-G2-R1) and `npx playwright install chromium`.
- **Earlier browser journeys run once (S1 of FTC-P05-G2-R1, 2026-12-09):** on the current working tree, with Chromium in the scratchpad and without the `test-network-isolation.sh` wrapper that `verify.py full` adds:
  - `attribution_setup_browser_` PASS (12 checks);
  - `attribution_checkout_handoff_browser_` PASS;
  - `attribution_dashboard_browser_` PASS.

  Logs: `logs/p05-existing-browser-<prefix>.txt`. This closes, for this tree, the NOT EXERCISED browser items recorded by p01 and p02. The p06 gate reruns them through `verify.py full`.
- **Gate B2 r2: PASS** (B, FTC-P05-G2-R2). FTC-P05-G2-R2-F5 (`stopped` gets its drill-down lists) is fixed in the gate text as a recorded note; B checks it at batch review. B2 implementation started.
- B2 implemented (05C, H1–H6); focused, full service suite, four browser journeys and the foundation gate pass. Deviations D-B2-1..8 recorded under "Implementation B2". Batch review FTC-P05-B2-R1 next.
- Batch review **FTC-P05-B2-R1: PASS** (B) for digest `1b44ddd8f58fc297dfd3cc69d9eca85631a1b8b8dee02aa8bcf75f643c80f4b3`; D-B2-1..8 accepted; FTC-P05-G2-R2-F5 closed. Optional: FTC-P05-B2-S2 adopted (H3 refusal code amended in the gate text above; records only); FTC-P05-B2-S1 (lookups are per store, first 100: a campaign's variants can be missing from the flow selector on a store with more than 100 ads, and a store beyond the first 100 is 404 on the pages) not adopted in p05 — disclosed in D-B2-4, carried to p06 as an optional item.
- **p05 accepted in phase (2026-12-09)**: root recomputed digest `1b44ddd8…f4b3` (base `8e73f7f0`, exclusion `plan/flexible-tracking-crm/phases`); manifest FTC-P05-B2-R1 valid (7 PASS); no open finding; coordination r14. B1 (`d0009c09…ae02`) and B2 accepted; not integrated (nothing committed).
