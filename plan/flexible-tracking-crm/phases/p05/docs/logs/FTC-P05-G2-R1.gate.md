# FTC-P05-G2-R1 — immutable record of architecture gate text (batch B2, 05C), decision revision r1

Copied verbatim from TASK.md (sha256 6d0e3c9d859a7bce21af671a68ec725656d3617d8347c335e025f9d6ccd49e5c) on 2026-12-09 by reviewer B (H1–H6 and the verification plan).

## Architecture gate B2 (05C; decision revision r1)
Why a gate:
- a campaign schema and contract change (`automation_link`), including its origin-validation rule;
- the authorization model of the new pages and their only write control;
- the scope decisions that 05C leaves open (H1, H5, H6).

### H1 — Pages and their data
Pages are server-rendered by a new `src/adapters/crm/pages.rs` (with views), following `analytics/dashboard.rs`:
- the session cookie; `identity.service.company(token, company, Permission::Read)`; the admission permit;
- `company_id` and `store_id` query fields (a store is required, as the CRM reads require for users);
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
  - stage counts: current enrollments per stage, plus `stopped` and no stage. This is a new read that groups enrollments by stage over `attribution_enrollments_campaign_stage`, one campaign, under the tenant lock and deadline;
  - the per-variant report: activity analytics by `variant` for the campaign over a chosen period (default the last 30 days), with optional rate and funnel fields;
  - the automation link.
- `/crm/campaigns/{id}/flow`, drawn from the flow function:
  - filters: entry period, one variant or two side by side (two evaluations), and a segment;
  - **diagram:** stages left to right, final stages and `stopped` last. Each stage is a box with its entered count, waiting count and median days; arrows are inline SVG between boxes, labelled with enrollments and share. On a narrow screen the boxes stack vertically;
  - **table view:** the same numbers as stage and move tables. These are the accessible form; the diagram is `aria-hidden`, with a link to the table;
  - **drill-down:** each stage is a keyboard-focusable link to `/crm/enrollments?campaign_id&stage&mode=now|ever`, which uses the enrollment list's `stage` / `entered_stage` filters. Each row links to the profile page.

All untrusted text is HTML-escaped by the existing view escaping: attribute values, properties, tag text, names and stage tokens. Nothing untrusted is placed in a script or style context.

### H2 — The one write control, and permission-dependent controls
- On the profile page, users with `links:manage` (the permission `PUT/DELETE /v1/profiles/{id}/tags/{tag}` already requires) see tag add/remove controls.
  - A small `assets/crm.js` calls the existing routes with `X-CSRF-Token`; these writes are naturally idempotent.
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
- **Tests:**
  - a link on another origin;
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

