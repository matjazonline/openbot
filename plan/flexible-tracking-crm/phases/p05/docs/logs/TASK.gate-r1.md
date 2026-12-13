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

## Architecture gate B1 (decision revision r1)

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
- `{"contact_status": "allowed" | "suppressed"}`.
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

**Typed semantics (05A.4).** A comparison whose stored type differs from the operator's type is false, never an error.
- `eq`: jsonb equality, so `1` ≠ `"1"`.
- `neq`: the key exists **and** is not equal.
- Ordering operators: only when the stored value is a number. Evaluated with `CASE jsonb_typeof(..) WHEN 'number' THEN (..)::numeric < $n::numeric ELSE false END`; `CASE` guarantees the cast only runs on numbers.
- `in`: jsonb containment of the stored scalar in the bound array.
- `contains`:
  - a stored string → substring by `strpos` (no `LIKE` wildcards);
  - a stored array of strings → element containment.
- A missing key matches only `not exists`.
- `activity` (05A.2):
  - counts the profile's activities of the type, optionally within `within_days` and in one campaign;
  - matches when the count ≥ `min_count`;
  - `link.clicked` counts only rows with `properties->>'scanner_suspected' = 'false'`;
  - the window is measured from `now()`, the transaction clock at evaluation;
  - the subquery stops at `min_count` rows (`LIMIT`).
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
- `start`, `end`, `timezone` (half-open interval ≤93 days, as `analytics::Query`), `store_id?`;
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
  - Refused with a `type` filter (400 `rate_filter`), which would remove its own types.
- **Funnel (05B.4):** `[{type, profiles}]` in order, no percentages.
  - Step k counts profiles whose first unsuspected activity of type k in the interval is ≥ their first of step k−1, and who reached step k−1.
  - Allowed with `group_by` none, `campaign` or `variant` (else 400 `funnel_grouping`); refused with a `type` filter (400 `funnel_filter`).

**Aggregation (05B.6):**
- One statement:
  1. `base` selects the interval's activities with filters (a segment is evaluated once as a `MATERIALIZED` CTE of profile ids);
  2. each measure aggregates `base` on its own (counts; rate per group of distinct profiles; funnel per group and profile of first times per step);
  3. measures are joined only by group key.
- No join multiplies another measure.
- Paginated by group key with sealed cursors (purpose `activity-analytics-cursor`, bound to company and a filter digest).
- Statement timeout 2 s, as reports.

**Export:** the same rows as CSV, refused over 10,000 rows (400), with formula neutralization; `export::text` becomes `pub(crate)`.

**Segment reference:** a segment of another company or store → 400 `segment_invalid`. A key uses its own store; a user filtering by segment without `store_id` gets the segment's store.

### G5 — Campaign flow (05B.8)
**Route** `GET /v1/campaigns/{id}/flow?start&end&timezone&ad_id?&segment_id?`, with the same permissions and conventions (the timezone is validated and echoed; durations are elapsed time).

**Cohort:** enrollments of the campaign with `entered_at` in [start, end), optionally with the variant and in the segment now.
- Served by `attribution_enrollments_campaign_time`.
- History is read per cohort enrollment through `attribution_stage_changes_enrollment (…, enrollment_id, seq)`. FTC-N002: the same retained history that "ever entered" uses.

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
- typed comparisons (a number operator on a string, `"1"` vs `1`, missing keys and `neq`);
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
- the grouping and filter refusals; cursor paging; CSV equals the JSON rows and is refused over the limit.
- Every figure is reconciled with totals computed independently in the test from the fixture list.

**`attribution_campaign_flow_`** (fixed history built through the API, with SQL back-dating):
- skipped stages; a backward manual move; a re-entered stage;
- final stages; `stopped` (suppression); unlisted stages;
- two variants; a segment filter; no-stage enrollments; waiting stays;
- interval and time-zone boundaries.
- Every count, share and median is reconciled by hand.

**Query plans:** a representative three-leaf segment (count and page), activity analytics grouped by variant with a rate and a funnel, and flow, each on the p02/p03 pilot volume, recorded in plan file 05.

**Affected:** the analytics export helper, purge, contract, boundary.

## Status
- Gate B1 r1 drafted; awaiting B (FTC-P05-G1-R1).
