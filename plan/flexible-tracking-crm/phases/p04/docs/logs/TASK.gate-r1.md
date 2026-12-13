# FTC p04 — Prospect links and unsubscribe (TASK)

- **Phase ID:** `p04` (plan `flexible-tracking-crm`, ID prefix `FTC-P04`)
- **Workflow:** `implement-opus-reviewed-2_4`
- **Record root:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead/plan/flexible-tracking-crm/phases/p04/docs`
- **Root/A:** this session (Opus 5.5 / xhigh, confirmed by the user 2026-12-08); root is author.
- **B:** Fable / medium, agent ID a6917b1357a22aaae (continued).
- **Worktree/branch:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, `resume-interrupted-task`. Starting commit `8e73f7f0`; no commits since.
- **Prerequisites:** p01, p02, and p03 accepted 2026-12-09 at digest `24527d86d6b50615ee1d2c774f58a75c51b8647e41bbecaa43e1beca2d0e7634`.
  - The p04 diff is relative to `../../p03/docs/logs/FTC-P03-B1-R2.snapshot.txt`.
  - The SSD disconnected on 2026-12-09 while these records were first being written. After the reconnect, the p03 digest was reproduced exactly with the only post-acceptance edit undone: `COORDINATION.md` going from revision 6 to 7 for the p03 acceptance row.
- **Snapshot exclusion:** `plan/flexible-tracking-crm/phases`.
- **Coordination:** revision 8 (p04 row added; revision 7 checked at start).
  - FTC-I001..I003 r1 apply.
  - FTC-N001 r2 and FTC-N002 r1 target p05/p06, not p04.
- **Decisions:** D5 (prospect links for organizations only) and D6 (per-store legal acknowledgement, off by default) are the plan defaults. D5 was approved 2026-12-08. D6 stays open as a legal decision; the setting implements its mechanism.
- **Context:** default auto-compaction (user choice).

## Original requirements
- `plan/flexible-tracking-crm/04-prospect-links-and-unsubscribe.md` (04A–04C)
- `plan/flexible-tracking-crm/README.md` (access table, D5, D6)
- `AGENTS.md`
- `services/attribution/AGENTS.md`

## Batches
One review batch, B1 = 04A + 04B + 04C, with one architecture gate before implementation. The batch changes the public redirect hot path and adds:
- public recipient routes;
- actor kinds;
- any-of key scopes;
- a store setting;
- a nested savepoint protocol.

## Architecture gate (decision revision r1)

### G1 — Actors
`ActorKind` gains `Recipient` and `Service`.
- **`recipient`** is the person following an unsubscribe link. Its actor id is the unsubscribe token row id. It is allowed in `attribution_audit.actor_kind` (04A.4) and in `attribution_suppressions.actor_kind`, because the entry is the recipient's.
- **`service`** writes `link.clicked` activities. Its actor id is the link id. It is allowed in:
  - `attribution_activities.actor_kind`;
  - `attribution_enrollments.actor_kind` and `attribution_enrollment_stage_changes.actor_kind`, for an implicit enrollment by a click activity (p03 F4 deferred this to p04).
- **Unchanged:** `management_receipts.principal_kind` stays user/merchant, because neither new kind writes receipts.

### G2 — Any-of key scopes (p02 F4 deferred this)
- `SetupPostgres::merchant` takes `&[KeyScope]`. The key's `required` scope becomes the first listed scope it holds; if it holds none → 403.
- `begin_merchant` re-checks that scope under the tenant lock as today, so a revoke race is still caught.
- `Authorized::require_any(permission, &[KeyScope])` serves adapters. Single-scope routes pass one element, so they are unchanged.
- Used by `POST /v1/unsubscribe-links`: key `activities:write` or `profiles:write`, user `links:manage`.

### G3 — Unsubscribe tokens (04A.1–2)
**Table** `attribution_unsubscribe_tokens`:
- Columns: `id`, `company_id`, `store_id`, `kind` (CHECK email|phone), `value`, `token` (CHECK `~ '^[A-Za-z0-9_-]{43}$'`, UNIQUE), `created_at`.
- `UNIQUE(company_id, store_id, kind, value)`.
- Foreign key to the store only, so a token can outlive a profile.
- The token is 32 random bytes in unpadded base64url, from `oauth2::CsrfToken::new_random_len(32)` (the generator link codes already use).
- Purged with the company, before stores.

**Route** `POST /v1/unsubscribe-links {store_id?, profile_id, identifier: {kind, value}}`:
- **Checks, in order:**
  1. Normalize the identifier. A kind other than email/phone → 400 `identifier_invalid`.
  2. A profile not in the store → 404.
  3. An identifier that isn't the profile's → 400 `identifier_unknown`.
  4. A suppressed identifier (exact or domain, via `suppressed_identifiers`) → 409 `suppressed`.
- **Write:** `INSERT … ON CONFLICT (company, store, kind, value) DO NOTHING`, then read the token. Created → 201; repeat → 200 with the same link.
- **Response:** `{url: "<ATTRIBUTION_PUBLIC_ORIGIN>/u/<token>", headers: {"List-Unsubscribe": "<url>", "List-Unsubscribe-Post": "List-Unsubscribe=One-Click"}}`.
- **Retry:** natural; no receipt.

### G4 — Public `/u/{token}` (04A.3–5)
**Before any work:**
- A token that isn't 43 base64url characters gets the "not valid" page without any database access.
- A separate public semaphore with 16 slots (as for `/r/`) → 429 when full.
- The scope is read by token outside a tenant transaction (as in `redirect_scope`), then tenant admission and the lifecycle ticket apply.
- The body limit is 1 KiB.

**`GET`** (and the implicit `HEAD`):
- Returns a small page with one form: a `POST` to the same path, carrying a hidden `List-Unsubscribe=One-Click` field and an Unsubscribe button.
- It checks only that the token exists and changes nothing.
- An unknown token → 404 "This link is not valid; reply to the message to ask to be removed" page. It carries the `SafeError` marker through a new recipient-page constructor in `html.rs`, which has no "choose a company" link.

**`POST`:**
- No session, no CSRF, no cookie. The body is bounded and ignored, so the button and an RFC 8058 one-click request are the same request.
- One tenant transaction:
  1. `lock_tenant`.
  2. Read the token row.
  3. Insert the suppression (`reason='asked'`, actor recipient with the token id) `ON CONFLICT DO NOTHING`.
  4. Only if newly inserted: audit `suppression.create` (recipient) and run the p03 `on_suppression` exact stop.
  5. Return 200 with a plain confirmation page.
- A repeat writes nothing.
- A disabled store is still honoured; the tenant lifecycle still applies.

**Applies to every `/u` response:**
- No address, no profile data, and no sign of whether a profile exists.
- The global `secure` headers apply: no-store, no-referrer, CSP `form-action 'self'`.
- No `Set-Cookie`.

### G5 — The store's prospect-link setting (04B)
**Column:** `attribution_stores.prospect_links boolean NOT NULL DEFAULT false`.

**Routes:**
- `GET /v1/stores/{id}/prospect-links` → `{enabled}`. Users with `read`; keys refused.
- `PUT /v1/stores/{id}/prospect-links {enabled, acknowledge_legal_basis?}`:
  - Needs a signed-in user with `integrations:manage`. Any `Authorization` header → 403.
  - Enabling needs `acknowledge_legal_basis: true`, else 400 `acknowledgement_required`.
  - An unchanged state → 200 with no audit row (natural retry). A change writes audit `store.prospect_links` with the user actor.

**The `link.clicked` type:**
- The first enable inserts it `ON CONFLICT (company, store, name) DO NOTHING`: channel `link`, direction `inbound`, no stage, enabled.
- Its properties are `link_id` (string), `scanner_rule` (number) and `scanner_suspected` (boolean), all required.
- Turning the setting off and on again never recreates or alters it.
- Competing first enables are serialized by the tenant lock: one type, one audit row.
- `PATCH /v1/activity-types/{id}` for `link.clicked` may change only `stage` and `enabled`. Changing channel, direction or properties → 400 `type_reserved`.
- Creating it, or recording it through `POST /v1/activities`, stays refused with `type_reserved`. That refusal moves from `record_core` to the HTTP-facing `record`, so the service can write the type.

### G6 — Prospect links (04C.1–2)
**`attribution_links` gains:**
- `profile_id uuid NULL`, with FK `(company_id, store_id, profile_id)` → profiles;
- a partial index `(company_id, store_id, profile_id) WHERE profile_id IS NOT NULL`;
- `created_at timestamptz NOT NULL DEFAULT clock_timestamp()`, needed by the scanner rule.

The catalog link projection and the contract's `Link` schema gain a nullable `profile_id`.

**Route** `POST /v1/prospect-links {store_id?, profile_id, ad_id, destination, placement}` (key `links:write` or user `links:manage`). Checks, in order:
1. Setting off → 409 `prospect_links_off`.
2. Profile not in the store → 404.
3. A person → 400 `profile_kind_invalid` (D5).
4. Suppressed → 409 `suppressed`.
5. Ad not in the store → 400 `ad_invalid`.
6. Ad or its campaign disabled → 409 `ad_disabled`.
7. The destination is validated exactly as for catalog links (`destination` and `approved_destination`).
8. An existing prospect link for (profile, ad, destination) → 200 with that link. The lookup runs under the tenant lock, so a plain index suffices, and a catalog `PATCH` of the destination cannot hit a uniqueness error.
9. Enrollment in the ad's campaign:
   - none → created with this ad as variant (p03 `create`; actor = caller; history row);
   - exists with this ad → fine;
   - any other variant, **including no variant** → 409 `variant_conflict`. A variant is frozen, and mixing in traffic without a variant would muddy the comparison.
10. Insert the link with a new 24-character code → 201.

Catalog `PATCH /v1/links/{id}` works on prospect links as on any other link, and prospect links appear in `/v1/links`.

### G7 — Prospect clicks in the redirect (04C.3–6)
The redirect transaction already takes the tenant lock. Its link query also reads `l.profile_id`, `l.created_at` and the store's `prospect_links`.

**Prospect link, setting off:**
- 302 to the approved destination with no `ob_click`, no click row, nothing stored.
- Destination checks run as today; HEAD returns 204 as today.

**Setting on, or an ordinary link:** the click is stored as today. For a prospect link whose click is neither bot nor prefetch, in the same transaction:
1. `SAVEPOINT prospect_activity`.
2. Apply scanner rule v1 (`SCANNER_RULE_VERSION = 1`). A click is suspected when either:
   - `clock_timestamp() - link.created_at <= 120 s`; or
   - another prospect link of the same profile has a click with `clicked_at >= clock_timestamp() - 5 s`. This check uses a new index `attribution_clicks_link_time(company_id, store_id, link_id, clicked_at)`, reached through the links profile index.
3. Call `record_core` with:
   - actor `service` (the link id);
   - `activity_key = "click:<click uuid>"`;
   - type `link.clicked` and `occurred_at` = database time;
   - the link's campaign and ad;
   - properties `{link_id, scanner_suspected, scanner_rule: 1}`.

   A new parameter `move_stage = !suspected` ensures a suspected click never moves a stage.
4. Outcome:
   - Any error → `ROLLBACK TO SAVEPOINT`, keep the click, redirect, and log `operation=prospect_click, outcome=activity_failed`.
   - The type disabled by the store → `outcome=activity_disabled`.
   - Success → `outcome=activity_recorded`.

**Concurrency:** the setting is read under the tenant lock, which its `PUT` also takes. So a click that races the setting being turned off is either fully tracked (click and activity) or untracked (no click).

**04C.6:** the visitor-cookie plan is not implemented here; no `ob_visitor` code exists.
- The redirect sets no cookie, and a test asserts no `Set-Cookie` on prospect redirects.
- No profile order view exists yet, so "orders not shown" has nothing to apply to.
- Both points go to FTC-N003 (G9).

### G8 — Contract
- **New paths:**
  - `/v1/unsubscribe-links`
  - `/u/{token}` (GET, POST; HTML)
  - `/v1/stores/{id}/prospect-links` (GET, PUT)
  - `/v1/prospect-links`
- **Schema change:** `Link.profile_id`.
- **`NATURAL_RETRY` additions:** `POST /v1/unsubscribe-links`, `PUT /v1/stores/{id}/prospect-links`, `POST /v1/prospect-links`.
- **Statements:**
  - Senders create a prospect link just before sending; clicks within 120 s of creation are flagged as scanner-suspected.
  - The reserved-type restrictions.
  - `GET /u` never unsubscribes.
- **Examples:** the unsubscribe-link response and a prospect-link request.

### G9 — Cross-phase notice FTC-N003 r1
Addressed to p05, p06 and the owner of the attribution-cookie plan:
- **p06:** unsubscribe tokens hold an address with no profile foreign key, so erasure must decide whether a profile's tokens go. Proposal: keep them, like suppression entries.
- **p05:** `link.clicked` activities carry `scanner_suspected`, which reports should be able to exclude.
- **Cookie plan:** prospect redirects must neither read nor set `ob_visitor`, and orders attributed to prospect clicks are not shown on profiles.

### Verification plan (focused)
**`attribution_unsubscribe_`:**
- Creation:
  - any-of scopes: activities-only, profiles-only and both → 201/200; links-only → 403;
  - refusals: foreign or unknown profile; identifier not on the profile; kind `domain`; suppressed → 409;
  - a repeat returns the same url; the headers are exact.
- Public routes:
  - GET changes nothing: no suppressions, enrollment unchanged;
  - the form POST and the one-click POST both work, and repeats are idempotent: one entry, one audit row with `recipient`;
  - unknown and malformed tokens → page without the address;
  - the entry stops enrollments in the same transaction.
- No `Set-Cookie`, and no address or profile id in any `/u` body or header. A full semaphore → 429.
- Competing claimants:
  - 8 simultaneous one-click POSTs → one entry, one audit row;
  - an unsubscribe racing an activity → `stopped`, unless the activity committed a final stage first.

**`attribution_prospect_settings_`:**
- Enabling without the acknowledgement → 400; with it → an audit row naming the user. Key → 403; reader → 403.
- An unchanged PUT writes no audit row.
- 8 competing first enables → one type, one audit row, setting on. Off and on again → no second type.
- On the reserved type: PATCH of channel or properties → 400 `type_reserved`; of stage or enabled → 200. `POST /v1/activities` with `link.clicked` → 400.

**`attribution_prospect_links_`:**
- Creation:
  - every refusal: setting off, person, suppressed, foreign profile (404), foreign ad, disabled ad, bad destination, `variant_conflict` (with another variant and with no variant);
  - implicit enrollment with the variant; an idempotent repeat.
- Redirect:
  - setting off → 302 without `ob_click`, no click, no activity;
  - setting on → click and activity in one transaction (key derived from the click id; campaign and ad set);
  - bot and prefetch → click stored, no activity;
  - an injected activity failure (a CHECK rejecting `link.clicked` rows) → click stored, 302, no activity;
  - a disabled type → click stored, no activity.
- Scanner rule:
  - boundaries: link created 119 s / 121 s ago; another link clicked 4 s / 6 s ago (times set by SQL);
  - a stage moves only for unsuspected clicks.
- No `Set-Cookie`.
- Competing claimants:
  - 8 simultaneous clicks on one link → 8 clicks, 8 activities;
  - the setting toggled off during clicks → every stored click has its activity, and an untracked click stores nothing.

**Affected areas:**
- Catalog link tests: the projection gains `profile_id`; the redirect for ordinary links is unchanged.
- Activity tests: the reserved refusal moved.
- Merchant scope tests.
- The p03 enrollment tests and purge.
- Contract and boundary checks; the full suite at 2 MiB.

## Status
- Gate r1 drafted; awaiting B (FTC-P04-G-R1).
