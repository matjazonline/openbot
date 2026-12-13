# Reports and dashboard

Open **Reports** after choosing a company. Owners, administrators and members can
read. Tracking setup, links, installation instructions and credential management
remain in **Tracking setup and keys**; account/company membership is managed in
Openbot. The service owns every report page, stylesheet and script.

`GET /v1/analytics` requires a live session plus `X-Company-ID`, or a server key
with `analytics:read` scoped to its store. Public installation IDs cannot read.
Provide RFC3339 `start` and `end`, with an IANA `timezone` (for example,
`Europe/Berlin`). The half-open interval includes start and excludes end, at most
93 elapsed days. Local dashboard date fields convert midnight in the selected
zone; DST days can be 23 or 25 hours. Ambiguous midnight uses the earliest instant;
a nonexistent midnight is an error. The page shows the resulting UTC interval.

Optional filters are `store_id`, `ad_id`, `campaign_id`, `advertised_product_id`,
`sold_product_id` and `currency`. UUID objects must belong to the selected company
and key store even when the user belongs to both companies. Group with `group_by`
`day`, `ad`, `campaign`, `advertised_product` or `sold_product`; omit for overall
totals. Groups use frozen identifiers, not current names. The suggestions contain
at most 100 current catalog choices; paste another reference from setup if needed.

Pagination defaults to 25 groups, maximum 100, using scope/filter-bound opaque
cursors. Analytics cursors allow 1024 ASCII bytes to accommodate 128-character
Unicode product keys; other API cursors remain capped at 512. Changing filters
invalidates a cursor; changing page size does not. Unknown/duplicate query fields
are rejected.

Counts have different clocks: raw and heuristic bot/prefetch-filtered clicks use
click time; image loads, landing-page loads and continuous viewport observations
use observation time; paid orders, units and merchandise use paid time; refunds
and returns use refund occurrence time. Order creation determines attribution
eligibility. Blocked tracking and unobserved social impressions are not measured.

Each currency is separate. Merchandise is after discounts, tax and shipping are
separate, and net merchandise is merchandise minus period refunds. Refunds from
older paid orders can make a period's net negative. Every paid order/refund counts
once before line aggregation; duplicate deliveries never add financial facts.
Period conversion = attributed paid orders / eligible clicks in the same period.
It is not a cohort rate, may exceed 100%, and is null with zero eligible clicks.

Advertised products filter frozen ad dimensions. Purchased-product filters and
groups use matching order/refund lines and omit conversion rates. Clicks and
observations describe the surrounding company/store/ad/campaign/advertised-product
scope, not the purchased product. Those contextual counts repeat in product groups.
Order/refund counts and whole-order tax/shipping can overlap across purchased
products; do not add those groups to get overall totals. Use Overview without a
purchased-product filter for independently aggregated overall totals.

`GET /v1/analytics/export` takes the same filters/grouping, without `limit` or
`cursor`, and returns CSV. It rejects more than 10,000 data rows rather than
truncating. Group counts/reasons/rates appear once, on the first currency row;
subsequent currency rows leave those fields blank. All per-currency measures have
unique `currency_` column names, including `currency_attributed_paid_orders`, while
`attributed_paid_orders` is the group-wide numerator. Every row carries `group_by`,
`click_observation_basis`, `financial_basis` and `nonadditive_measures`; purchased-
product exports explicitly warn against adding contextual counts, overlapping
order/refund counts or whole-order tax/shipping across product groups.
Money is integer minor units,
not formatted decimal currency. Text cells are quoted and spreadsheet formula
prefixes neutralized. CSV carries no secrets, raw envelopes or customer fields.

All report SQL has a two-second statement deadline. Amount/count aggregates
outside the published ±9,000,000,000,000 bound return 400; narrow the interval or
filters. Query/storage failure returns retryable 503. These are implementation
bounds, not approved production load targets. Historical financial dimensions
survive source changes; raw counts remain subject to configured retention.

**Orders and refunds** shows scoped immutable details and applied refunds.
**Merchant events** shows safe delivery status, reason and retry timing. Owners
and administrators can retry unresolved events; retries use CSRF and durable
idempotency metadata. Report filters use ordinary document navigation. A completed
write remains durable when its response or subsequent navigation is interrupted.

## Customer-record reports

These follow the conventions above: RFC3339 `start` and `end` as a half-open interval
of at most 93 days, an IANA `timezone`, sealed cursors bound to the company and the
filters, and rejection of unknown or repeated query fields. Each runs as one statement
under the two-second deadline. A read that reaches it is refused whole with 503
`query_timeout`, with no partial result. Repeating the identical read will time out
again: narrow the interval, filters or rule. Like every report, a read holds the
company's tenant lock while it runs, so a slow read briefly delays the company's
writes.

A profile being erased (`DELETE /v1/profiles/{id}`, or idle past
`ATTRIBUTION_PROFILE_IDLE_RETENTION_DAYS`) disappears from profile lists, segments and
the pages at once. Reports that do not read profiles (the activity analytics and the
campaign flow without a segment) still count its activities and enrollments until
maintenance removes them, normally within seconds. While its erasure spans several
maintenance batches, the flow's history counts and its member lists can briefly
disagree about that one profile; both agree again once erasure completes.

Activities and stage history are kept for `ATTRIBUTION_ACTIVITY_RETENTION_DAYS`. As an
old cohort's history expires, the campaign flow over an old period shrinks: an
enrollment keeps its current stage, but stages it entered only in expired history no
longer count as entered.

Measured on a generated store (100,000 profiles, one million activities over 90 days, 50
campaigns of 6,000 enrollments), the slowest reads take about one second. These figures
assume PostgreSQL's parallel query (two workers) and a partly warm cache. Without parallel
query, the same whole-store read by day took 1.7 to 2.9 seconds and can reach the deadline
at this volume. Treat these figures as estimates, not guarantees.

- **Whole store, by day:** about one second, a little more with a rate. It reaches the
  deadline at about 1.8 million activities in the 93-day interval. A narrower interval, or a type or
  campaign filter, brings it back under the deadline.
- **A segment with an activity leaf:** the leaf selects its matching profiles once, so its
  cost follows the number of activities of that type in its window. It reaches the deadline
  on a first read at about 70,000 such activities. A shorter `within_days` keeps it fast.
- **Campaign flow:** a cohort reads one contiguous index range, so it is far below the
  deadline.
- **Campaign page and flow drill-downs:** current enrollments by stage and one page of a
  stage's enrollments each read one campaign's index range; at 6,000 enrollments per
  campaign they took under 20 ms.

**Segments.** `GET /v1/segments/{id}/profiles` and `/count` evaluate the saved rule
when called. Comparisons are typed: every operator except `exists` first checks the
stored type, and a different type, an array or a missing key is false. So `neq "x"`
matches only other strings, while `not {eq "x"}` also matches numbers, arrays and
profiles without the key. Number equality is numeric (`1` equals `1.0`). An array
attribute matches only `contains` (one of its elements) and `exists`. `contains` needs
a non-empty string; an empty one is refused, since it would match every string. "Within the last
N days" is measured from the database clock at evaluation. An activity leaf on
`link.clicked` counts only clicks not suspected of being mail scanners.

**Activity analytics.** `GET /v1/activity-analytics` needs `analytics:read` or `read`
and one store: a user names it with `store_id` (400 `store_required` otherwise), and a
key uses its own. Activities are counted by `occurred_at`, and `day` groups use the
time zone, so a day across a daylight-saving change has 23 or 25 hours. Filters are
`type`, `channel`, `direction`, `campaign_id`, `ad_id` and `segment_id` (a segment of
the same store, evaluated now). Groups (`group_by`: `day`, `type`, `channel`,
`campaign` or `variant`) carry frozen identifiers, never current names.

- `activities` and `profiles` (distinct) leave out clicks suspected of being mail
  scanners, which most likely were not made by a person; `suspected_clicks` shows
  them. `suppressed_outbound` counts outbound activities recorded for suppressed
  profiles. Those messages were recorded as sent, so they are also in `activities`.
- **Variant** is the A/B comparison. It is the variant of the profile's enrollment in
  `campaign_id`, which grouping or filtering by variant requires, and it counts the
  activities that name that campaign. Activities of profiles without an enrollment
  in it group under `null`. A variant adopted later counts the campaign's earlier
  activities under it.
- A **rate** (`rate_numerator`, `rate_denominator`) is a period rate: distinct
  profiles with the numerator type over distinct profiles with the denominator type,
  in the same group and interval. It is not a cohort rate, may exceed 1, and is null
  when the denominator is 0. A rate is refused with `group_by` `type` or `channel`, and
  with a `type`, `channel` or `direction` filter, any of which could remove the
  rate's own types and turn a missing count into a meaningful-looking zero.
- A **funnel** (2–8 distinct types) returns counts only. Step *k* counts a profile
  that reached step *k−1* and whose first step-*k* activity in the interval is at or
  after its first step-*(k−1)* activity, so no step exceeds the one before. It is
  allowed without grouping or by `campaign` or `variant`, and is refused with a
  `type`, `channel` or `direction` filter.
- Every measure is aggregated on its own before groups are joined, so a profile with
  many activities cannot multiply another measure.

`GET /v1/activity-analytics/export` takes the same query without `limit` or `cursor`
and returns the same rows as CSV, rejecting more than 10,000 rows (400
`export_too_large`) rather than truncating. Text cells are quoted with spreadsheet
formula prefixes neutralized.

**Campaign flow.** `GET /v1/campaigns/{id}/flow` (the same permissions) is a cohort
view of the enrollments that entered the campaign within the interval, optionally of
one variant (`ad_id`) or in a segment evaluated now. It reads the retained stage
history, the same history the `entered_stage` filter uses, so both expire together.

- Stages come in order: listed stages that are not final, the final stages, `stopped`,
  then up to 32 stages seen in history but no longer listed (`listed: false`).
- For each stage, `entered` is how many enrollments ever entered it, counting an
  enrollment once however often it re-entered, and `now` is how many are there now.
- A stay starts when an enrollment enters a stage and ends when it next changes stage.
  `median_days_ended` and `median_days_waiting` are elapsed days of stays that ended
  and of stays still waiting, and each stay of a re-entered stage counts.
- A move counts the enrollments that made it at least once. Its `share` is that
  number over `entered` for the stage it left, so it stays between 0 and 1. Backward
  moves are their own entries.
- `no_stage` counts enrollments whose retained history has no stage.
- The answer is bounded by the stage limit, so it is not paginated.

### Customer-record pages

Signed-in users with read access open these pages from **Customer records** in the reports
navigation. Each page shows one store of the company; the store selector switches it.

- **Profiles** lists profiles by identifier, tag or segment. A segment cannot be combined
  with an identifier or tag filter. A profile's page shows its attributes, tags,
  enrollments and activity timeline. Users who can manage links can add and remove tags
  there; other users see the tags without controls.
- **Activity types** and **Segments** list the store's definitions. A segment's own page
  shows how many profiles match it now, because each count evaluates the rule.
- A **campaign** page shows current enrollments by stage and the activity analytics grouped
  by variant for a period (the last 30 days by default), with optional rate and funnel
  types. It links to the campaign's automation in Openbot only while the stored link's
  origin is still the configured Openbot origin.
- The **campaign flow** page draws the flow for an entry period, optionally of one variant,
  side by side with a second variant, or within a segment. Each stage box links to the
  enrollments of the same cohort that are in that stage now and that ever entered it,
  including `stopped`, 50 per page, newest entry first. A table repeats every figure in
  the diagram.

The pages read at most 100 items for their labels and selectors: the store selector lists
the company's first 100 stores (a later store's pages answer 404, although the API serves
it), and the variant and segment selectors list the store's first 100 ads and segments, so
on a store with more ads a campaign's own variants can be missing from the flow page's
selector; a page URL that names such a variant still works. Use the API for
stores, ads or segments beyond the first 100.

Every figure on a page comes from its own read with the API's 2-second deadline. If any
read fails, the whole page is an error naming the failed read, for example
`query_timeout`, and no figures are shown: a partial page would look complete.
