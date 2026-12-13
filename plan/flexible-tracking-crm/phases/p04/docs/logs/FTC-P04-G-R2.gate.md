# FTC-P04-G-R2 — immutable record of architecture gate text, decision revision r2

Copied verbatim from TASK.md (sha256 8d7fe823c6614234d5cbdea0f7d32f02f32103cc26ea73745c4409f968ef8eae) on 2026-12-09 by reviewer B (full r2 section: G1–G9 and the verification plan). r1 is in logs/FTC-P04-G-R1.gate.md.

## Architecture gate (decision revision r2)

r1 is retained at `logs/TASK.gate-r1.md`. r2 resolves FTC-P04-G-R1-F1..F5 and adopts S2. S1 is answered in G7.
Changes from r1 are marked **(r2)**.

### G1 — Actors
`ActorKind` gains `Recipient` and `Service`.
- **`recipient`** is the person following an unsubscribe link. Its actor id is the unsubscribe token row id. It is allowed in `attribution_audit.actor_kind` (04A.4) and in `attribution_suppressions.actor_kind`, because the entry is the recipient's.
- **`service`** writes `link.clicked` activities. Its actor id is the link id. It is allowed in:
  - `attribution_activities.actor_kind`;
  - `attribution_enrollments.actor_kind` and `attribution_enrollment_stage_changes.actor_kind`, for an implicit enrollment by a click activity (p03 F4 deferred this to p04).
- **Unchanged:** `management_receipts.principal_kind` stays user/merchant, because neither new kind writes receipts.
- **(r2) Contract:** the `actor_kind` enums widen to match the database exactly:
  - `Suppression.actor_kind`: user, merchant, recipient;
  - `Activity.actor_kind`, `Enrollment.actor_kind` and `StageChange.actor_kind` (still nullable): user, merchant, service.

  A contract test checks each enum against the migration's CHECK list, so neither side can drift alone.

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

**(r2) When the unsubscribe is not recorded.** Every failure of `GET` or `POST /u/{token}` is answered with a recipient
HTML page, never the JSON problem body. The handler maps its own errors to recipient pages; the global problem
rewrite is skipped for them through the `SafeError` marker. No page says the request succeeded unless the
transaction committed.

| Case | Status | Page |
| --- | --- | --- |
| Token malformed or unknown | 404 | "This link is not valid"; suggests replying to the message |
| Public slots full | 429 + `retry-after: 1` | "Not recorded, please try again in a moment" |
| Company suspended, deleted, or status not fresh (lifecycle refusal) | 503 + `retry-after: 1` | "Not recorded"; suggests replying to the message |
| Storage error before commit | 503 + `retry-after: 1` | "Not recorded, please try again" |
| Commit acknowledgement lost | 503 + `retry-after: 1` | "We could not confirm your request, please try again". A retry is idempotent. |

- An unsubscribe while the company is suspended or deleted is **not recorded**. The sender's own suppression
  routes are equally unavailable then, so a sender that respects contactability cannot send either.
- The lifecycle refusal uses one status (503) for every lifecycle state. That keeps the page from revealing the
  tenant's state, and 503 tells a one-click mailbox provider to retry rather than give up.
- Tests:
  - an injected suppression insert failure → 503 page, no entry;
  - a stale tenant status → 503 page, no entry;
  - a lost commit acknowledgement (wire proxy) → 503 "could not confirm" page; the entry exists and a retry → 200;
  - a full semaphore → 429 page;
  - every `/u` response is `text/html` with no address.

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
  - An unchanged state → 200 with no audit row (natural retry).
  - A change writes a distinct audit action, `store.prospect_links_on` or `store.prospect_links_off`, with the user actor. **(r2)**
- **(r2) Durable acknowledgement.** `attribution_stores` gains `prospect_links_acknowledged_by uuid` and
  `prospect_links_acknowledged_at timestamptz`, with `CHECK ((acknowledged_by IS NULL) = (acknowledged_at IS NULL))` and
  `CHECK (NOT prospect_links OR acknowledged_at IS NOT NULL)`.
  - Each enable overwrites both columns with the acknowledging user and database time.
  - Disabling leaves them as a record of the last acknowledgement.
  - They are not audit rows, so audit retention does not remove them. They live as long as the store.
  - `GET` returns `{enabled, acknowledged_by, acknowledged_at}`.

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
   **(r2, S2)** A catalog `PATCH` can leave two matches, so the lookup takes the oldest (`ORDER BY created_at, id LIMIT 1`).
9. Enrollment in the ad's campaign:
   - none → created with this ad as variant (p03 `create`; actor = caller; history row);
   - exists with this ad → fine;
   - another ad as variant → 409 `variant_conflict`;
   - **(r2) no variant** → the enrollment takes this ad as its variant in the same transaction (`ad_id` set, `revision` +1, audit `enrollment.variant` with the caller actor).

   **(r2) Resolved ambiguity.** The plan refuses only "another variant". An enrollment without one has not been
   in any comparison, and p03 creates such enrollments implicitly whenever an activity naming the campaign
   arrives first: the README flow "review activity, then prospect link". Refusing would be permanent, because
   no route sets a variant later. Adopting the ad keeps the comparison clean from the first tracked link on.
   - The guard is `UPDATE … WHERE ad_id IS NULL` on the locked row.
   - A stopped or final enrollment also adopts. Suppressed profiles are already refused at step 4.
   - Tests: an enrollment created by an activity, then a prospect link → variant = the ad, revision +1; a second
     prospect link with another ad of the campaign → `variant_conflict`.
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

   **(r2, S1)** The rule counts **every** click, including bot and prefetch clicks. Those carry no activity, so
   reading the profile's `link.clicked` activities would miss exactly the scanner traffic the rule is about.
   - The clicks index stays.
   - Its write cost on every click is measured: insert timing for 100,000 clicks with and without the index, plus
     `EXPLAIN (ANALYZE, BUFFERS)` of the 5 s probe for a profile with 20 prospect links, against 300,000 clicks per
     store.
   - Both are recorded in the plan file with the decision.
   - If the measured insert cost is material, the fallback is a partial index (clicks of prospect links, by denormalizing `profile_id` onto the click), raised at batch review.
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
- **Schema changes:** `Link.profile_id`; the actor-kind enums (G1, r2); `ProspectLinkSetting` with the acknowledgement fields (G5, r2).
- **`NATURAL_RETRY` additions:** `POST /v1/unsubscribe-links`, `PUT /v1/stores/{id}/prospect-links`, `POST /v1/prospect-links`.
- **Statements:**
  - Senders create a prospect link just before sending; clicks within 120 s of creation are flagged as scanner-suspected.
  - The reserved-type restrictions.
  - `GET /u` never unsubscribes.
- **Examples:** the unsubscribe-link response and a prospect-link request.

### G9 — Cross-phase notice FTC-N003 r1
Addressed to p05, p06 and the owner of the attribution-cookie plan:
- **p06 (r2, per plan 06 item 3):**
  - **Token deletion.** A profile's unsubscribe tokens are deleted unless the address is suppressed. Tokens have no
    profile foreign key, so they must be found by (store, kind, value) from the profile's identifiers **before** those
    identifiers are deleted, in the same bounded batch or an earlier one. A domain suppression counts as "suppressed"
    when deciding to keep a token.
  - **Prospect links.** They get `profile_id = NULL` (they become ordinary links) before the profile row is deleted, or the FK refuses the delete.
  - **Purge order.** In company purge, `attribution_unsubscribe_tokens` sits among the store-scoped tables before
    `attribution_stores`. `attribution_links.profile_id` makes links depend on profiles, so links (and their clicks)
    are purged before profiles.
  - **Actor kinds.** `recipient` (suppressions, audit) and `service` (activities, enrollments, stage changes) are new
    values. Erasure must not assume a user or merchant actor, and the "first history row is creation" chain helper
    must accept a `service` creator.
  - **Store columns.** The acknowledgement columns on stores are not personal data of a recipient; they name a user.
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

