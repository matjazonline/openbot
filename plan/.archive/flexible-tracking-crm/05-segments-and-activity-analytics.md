# 05 — Segments and activity analytics

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [04](04-prospect-links-and-unsubscribe.md). A saved rule selects profiles by attributes, tags,
activities and stage. Counts, rates and funnels over activities can be grouped by variant and
limited to a segment, a campaign's flow from stage to stage can be read and drawn, and the
dashboard shows profiles, timelines and these reports.

## Batch 05A — Segment rules and evaluation

1. Add `attribution_segments`, scoped by company and store: name, the rule, `revision`. Writing
   one needs `definitions:write` or `links:manage`.
2. A rule is a bounded JSON tree. Inner nodes are `all`, `any` and `not`. Leaves are:
   - attribute: a key with `eq`, `neq`, `lt`, `lte`, `gt`, `gte`, `in`, `contains` or `exists`;
   - tag: has the tag;
   - kind and contact status;
   - activity: had at least `min_count` activities of a type, optionally within the last N days
     and optionally in one campaign;
   - enrollment: is in a campaign, optionally at a stage (`stopped` included) or with a
     variant.
   An activity leaf on `link.clicked` counts only clicks not suspected of being mail scanners.
   Depth is at most 4 and a rule has at most 32 leaves. Reject anything else at write time.
3. Compile a rule to one parameterized SQL statement. Attribute keys, tags, type names and values
   are bound parameters; no caller text is ever concatenated into SQL. Every subquery repeats the
   company and store predicate.
4. Comparison is typed: a number operator on a string value does not match and does not error.
   "Within the last N days" is measured from the database clock at evaluation.
5. `GET /v1/segments/{id}/profiles` returns matching profiles with bounded pagination;
   `GET /v1/segments/{id}/count` returns the number. Both need `profiles:read` or `read`. Segments
   are evaluated on demand and never stored as membership.
6. The existing independence guard checks SQL text for owned tables. Generated SQL must stay
   inside statements it can read; keep the fragments as literals in the PostgreSQL adapter.

Focused checks: `attribution_segments_` with a fixed dataset of two companies and two stores,
checking each leaf and each inner node by hand-computed membership, the bounds, typed
comparisons, and foreign campaign, tag and type references. Include hostile keys and values
(quotes, comment markers, very long strings) and assert they are data. Capture query plans for a
representative three-leaf rule on the pilot volume.

## Batch 05B — Counts, rates and funnels

1. Add `GET /v1/activity-analytics`, needing `analytics:read` or `read`. It follows the existing
   report conventions in [REPORTING.md](../../../services/attribution/REPORTING.md): RFC3339 `start`
   and `end` as a half-open interval of at most 93 days, an IANA `timezone`, scope-bound cursors,
   and rejection of unknown query fields. Activities are counted by `occurred_at`.
2. Filters: type, channel, direction, campaign, variant and `segment_id`. Grouping: `day`,
   `type`, `channel`, `campaign` or `variant`. Each group returns the activity count and the
   number of distinct profiles. Groups use frozen identifiers, not current names.
3. A rate takes a numerator type and a denominator type and returns distinct profiles with the
   numerator divided by distinct profiles with the denominator in the same group. It is null when
   the denominator is zero; never return a meaningful-looking zero. Label it as a period rate.
4. A funnel takes 2–8 ordered types. Step *k* counts distinct profiles whose first activity of
   step *k* in the interval is at or after their first activity of step *k−1*. Return each step's
   count; do not return percentages the reader could mistake for significance.
5. Grouping by variant is the A/B comparison. Report counts and rates only. Report outbound
   activities written for suppressed profiles as their own count, and `link.clicked` activities
   suspected of being mail scanners as their own count; rates and funnels use only unsuspected
   clicks.
6. Aggregate before joining, so a profile with many activities cannot multiply another measure.
   Start with indexed queries and inspect plans; add pre-aggregation only on measured need.

   **Measured (p05, gate B1 r3).** Volume per store: 100,000 profiles, 1,000,000 activities over
   90 days, 50 campaigns of 6,000 enrollments, plus a second store of the same size. The query
   plans are in `phases/p05/docs/logs/p05-plans-*`. The first statement read a whole store by
   day in 2.1 s. The statement now inlines the interval, counts in two levels in parallel, and
   reads the funnel per page row. The flow now uses covering, campaign-led indexes. A segment's
   activity leaf now selects its matching profiles once, rather than probing each profile.
   Times are first run / repeat, with two parallel workers and a cache that is partly warm:

   | Read | ms |
   | --- | --- |
   | Whole store by day | 962 / 958 |
   | Same, with a rate | 1,029 / 1,111 |
   | By campaign, with a rate | 605 / 581 |
   | Segment count with a 50% attribute, an activity leaf over 30 days, and a tag | 946 / 9 |
   | Every other worst shape | under 500 |

   Each of the four reads above is projected to reach the 2 s deadline at a stated size:
   - **Whole-store analytics:** about 1.8 million activities in one store's 93-day interval,
     about 19,000 a day.
   - **A segment activity leaf:** about 70,000 activities of its type in its window, on a
     first run.

   No pre-aggregation was added. Distinct-profile counts, rates and funnels do not sum across
   days, so a rollup would need rows per day, key and profile, close to the activity volume.
   No new activity index was added either. Including `profile_id` in the type-and-time index was
   measured and gives no index-only scan, because the scanner check reads the row.
7. `GET /v1/activity-analytics/export` returns the same rows as CSV, with the existing 10,000-row
   refusal and spreadsheet-formula protection.
8. Add `GET /v1/campaigns/{id}/flow`, with the same permissions and query conventions. It is a
   cohort view: the enrollments that entered the campaign within the interval, optionally limited
   to one variant or to a segment (evaluated now). From the stage history it returns, for each
   stage in list order followed by the final stages and `stopped`: how many enrollments ever
   entered it, how many are there now, and the median days spent there, separately for stays
   that ended and for stays still waiting; and every observed move between two stages with its
   count and its share of those who entered the stage it left. An enrollment that enters a stage
   twice counts once as entered and adds each stay to the time measures; backward moves appear
   as their own arrows. Enrollments that never had a stage are counted on their own. The answer
   is bounded by the stage limit, so it is not paginated.

Focused checks: `attribution_activity_analytics_` against a fixed ledger with two variants, a
segment, zero-denominator groups, out-of-order activities, time zone and daylight-saving
boundaries and a foreign segment id. Reconcile every figure with independently computed totals.
`attribution_campaign_flow_` against a fixed history with skipped stages, a backward manual
move, a re-entered stage, final stages, `stopped`, two variants, a segment filter, enrollments
with no stage, waiting stays, and interval and time-zone boundaries; reconcile every count,
share and median by hand, and capture the query plan.

## Batch 05C — Dashboard pages

1. Add to the service's own frontend: a profile list with identifier, tag and segment filters; a
   profile page with attributes, tags, enrollments and the activity timeline; activity types;
   segments with their count; and a campaign page with stage counts and the per-variant report.
2. Add a campaign flow page drawn from the flow route: stages left to right, final stages and
   `stopped` at the end, arrows labelled with counts and shares, and under each stage the waiting
   count and median days. Filters choose the entry period, one variant or two side by side, and
   a segment. Clicking a stage lists its enrollments, now there or ever entered, and each opens
   the profile's timeline. The same numbers are offered as a table, which screen readers and
   narrow screens use; on a phone the stages stack vertically.
3. Add an optional `automation_link` to campaigns: an HTTPS URL whose origin is the configured
   `ATTRIBUTION_OPENBOT_ORIGIN`, at most 2,048 bytes, such as Openbot's runs board filtered to
   the campaign's workflow. The campaign page shows it as a plain navigation link; the service
   never fetches it.
4. Follow the existing pages: ordinary refresh and filter navigation, CSRF on every write, escaped
   output, keyboard focus, empty and error states. Attribute values, properties and tag text are
   untrusted and must render as text.
5. Hide controls the user's permission does not allow, and enforce the same rule on the server.
6. Add the browser journey to `scripts/verify.py` beside the existing three, and to the CI
   workflow and the root runner wherever they list browser prefixes.

Focused checks: `attribution_profiles_browser_` for role-based controls, a script-bearing
attribute and tag rendered as text, tenant switching, agreement between the pages and the API
fixtures, the flow page and its table view matching the flow fixture, keyboard access to the
stage drill-down, and an automation link on another origin refused.

Completion: a person can find a group of profiles, read what happened with each, compare
variants, and see how a campaign flows from stage to stage. Record commands, counts, results and query plans here; update the contract and
REPORTING.md. Full-suite gate: [06](06-retention-erasure-and-final-verification.md).

Recorded (p05, batch B2). Pages at `/crm/profiles`, `/crm/profiles/{id}`, `/crm/activity-types`,
`/crm/segments`, `/crm/segments/{id}`, `/crm/campaigns/{id}`, `/crm/campaigns/{id}/flow` and
`/crm/campaigns/{id}/flow/members`; two page-only reads (stage counts, and a stage's enrollments
now or ever). Measured on the G7 volume (one campaign of 6,000 enrollments; first run / repeat,
`EXPLAIN (ANALYZE, BUFFERS)`, plans in `phases/p05/docs/logs/p05-plans-shape7-8.txt`):

| Shape | Read | ms |
| --- | --- | --- |
| 7 | current enrollments by stage | 17 cold (r1 run) / 2.2 / 1.3 |
| 8a | a stage now, 93-day entry period, first page (51 rows) | 0.09 / 0.03 (index-only scan) |
| 8b | a stage ever entered, first page (51 rows) | 2.0 / 1.9 |
| 8c | a stage now, one variant | 0.04 / 0.05 |
| 8d | a stage ever entered, deep cursor | 4.7 / 4.3 |
| 8e | a stage no enrollment is in (whole range scanned) | 0.6 / 0.5 |

The first run (`p05-plans-shape7-8-r1.txt`) found the ever-entered list reading the store's
whole entered-stages index (60,000 rows, 179 ms cold) because its `EXISTS` had no campaign
predicate; `x.campaign_id=$3` was added and the shapes remeasured (`p05-plans-shape7-8.txt`).

Checks: `attribution_crm_pages_` (4 tests), `attribution_campaigns_automation_link_` (unit and
route), `attribution_profiles_browser_` (Chromium), and the full service suite.
