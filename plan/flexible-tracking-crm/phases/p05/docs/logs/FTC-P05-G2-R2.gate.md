# FTC-P05-G2-R2 — immutable record of architecture gate text (batch B2, 05C), decision revision r2

Copied verbatim from TASK.md (sha256 a64d0b84c464797351fae25085fd6cdff62f2e6de31741ab1b4fe9d6256d3576) on 2026-12-09 by reviewer B (full r2 section: H1–H6, RA7–RA11, verification plan). r1 is in logs/FTC-P05-G2-R1.gate.md.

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

    This is a page-only read in the reports adapter, reusing the flow's cohort fragments; `GET /v1/enrollments` is unchanged. `stopped` and "no stage" have no drill-down, because they are not stages an enrollment is in. A test asserts that each list's length equals the box's number.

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

  Otherwise → 400 `automation_link_invalid`.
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
- **RA11 — Drill-down scope:** the lists are the flow's cohort (F2). `stopped` and "no stage" have no list.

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

