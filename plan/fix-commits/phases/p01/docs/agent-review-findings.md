# p01 reviewer findings (B)

Common context for every entry below unless stated otherwise: date 2026-12-08; workflow
`implement-opus-reviewed-2_4`; task record `TASK.md`, review record `REVIEW.md` (this directory);
batch B1; stage architecture gate; review round `FC-P01-B1-G1` (see `agent-review-notes.md`);
reviewer Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot` (branch `main`,
HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`); reviewed object = decision revisions D1 r1 / D2 r1
in `TASK.md` (sha256 of the "D1 (gated" .. "Routine decisions" span:
`2d5959c3ab643a43b5d7d2e279516dd3bc7919d406a1399d884d6125397c020b`). All defects originate in the
gated decision text, not in an implementation (none exists yet).

## FC-P01-B1-G1-F1 — D1: the link code is a bearer secret, but the decision lets it be ingested as an ordinary message while the challenge is still open

- **Classification:** actionable defect; severity medium-high; category security / architecture. Decision D1 r1.
- **Evidence:**
  - D1 places redemption "in the transport decoder before the 'unlinked sender' ignore (Slack
    `decode_direct_message`, Teams `decode_personal_dm`)". Both functions run only *after* binding
    routing: `src/adapters/protocols/slack/ingress.rs:389-433` and
    `src/adapters/protocols/teams/ingress.rs:~236-278` call `find_active_binding_by_endpoint` and,
    when the conversation is bound, return `preflight_binding_inbound(...)` before the `im` /
    `personal` branch (slack 438-451, teams 282-297). 1:1 conversations are bindable
    (`slack/oauth.rs:162,183` `DirectMessage`; `teams/oauth.rs:394,440`; schema
    `channel_bindings_conversation_kind_check` allows `direct_message`). In a bound 1:1 conversation
    the code is never redeemed; it becomes a message in the bound desk/room.
  - D1 also says a code sent anywhere other than a 1:1 (a bound channel, e.g. the member pastes
    `LINK-…` in the channel where the bot lives, or `@bot LINK-…`) is "processed as an ordinary
    message", and that a matched-but-refused code ("identity verified to another principal →
    refused, challenge stays open until expiry") falls through to ordinary handling — on WhatsApp
    that is customer ingestion into the bound desk (`whatsapp/ingress.rs:443-474` → `decode_message`).
  - In each case the still-valid code is now readable by every reader of that conversation/desk
    (and any agent on it). Redemption binds *whoever sends the code first* to the challenge
    principal, so a reader who DMs the code within the TTL gets their own chat identity `verified`
    to the challenger's principal: they inherit that member's membership/access level, DM routing,
    and chat approval authority (`persistence/interactive.rs:337-362`). That is the finding #2
    outcome (an identity verified to the wrong person) through a new path, and the victim only sees
    their own attempt fail.
  - The decision's rationale for dropping a confirmation step ("1:1-only acceptance, 10-minute TTL
    and single use already bind the code to the member's session") does not hold: nothing binds the
    code to the sender; it is a bearer code.
- **Required (any equivalent that restores the invariant):** (a) evaluate the code against open
  challenges before binding routing, at least for 1:1 conversations (Slack `im`, Teams `personal`);
  (b) a text that matches an open challenge for that installation is never ingested as a message in
  any context; (c) when such a code is seen outside an acceptable 1:1 context, or is matched but
  refused, the challenge is invalidated (burned) rather than left open; (d) add discriminating
  tests: code in a bound 1:1 conversation, code in a bound channel, matched-but-refused on WhatsApp
  — each asserting no message row and that a later redemption by another identity fails.
  A session-side confirmation naming the sending account would also close it, but is not required
  if (a)-(c) are adopted.
- **Instruction lesson (hypothesis):** when a decision introduces a secret that travels through a
  channel that also persists content, the gate text should state where the secret can land when the
  happy path is not taken. Candidate (scope: skill verification/architecture gate guidance): "for
  any new bearer token/code, list every path that can store or display it and its state after each
  failure mode". Single observation; no instruction change proposed yet.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): FIXED in decision. D1 r2 moves the code check ahead of binding routing for 1:1 messages, turns matched-but-refused into burn + `Ignore(IdentityLinkRefused)` with nothing ingested, and burns any open challenge whose code appears in a stored inbound message inside the storing transaction. Residual recorded as FC-P01-B1-G2-S1 (code seen in a non-1:1 event that is ignored rather than stored is not burned). The single-commit-path claim for `persistence/thread/inbound.rs` and the token-scan/normalization match are to be verified at batch review.

## FC-P01-B1-G1-F2 — D2: the Teams credential probe is tenant-bound only if `TEAMS_TOKEN_URL` contains `{tenant_id}`, which nothing enforces

- **Classification:** actionable defect; severity medium; category security. Decision D2 r1.
- **Evidence:** D2's proof is "a client-credentials token from the token endpoint of the *claimed
  tenant* (`TEAMS_TOKEN_URL` template with `{tenant_id}`)". `TeamsAppConfig::token_url_for_tenant`
  (`src/adapters/protocols/teams/config.rs:135-138`) is a bare
  `self.token_url_template.replace("{tenant_id}", &canonical)`; `from_env` (config.rs:66-67) accepts
  any non-empty `TEAMS_TOKEN_URL`, and no startup check looks for the placeholder (`grep` for
  `{tenant_id}` / `token_url_template` finds only that replace, the default constant and tests).
  A deployment that sets a fixed authority (for example the `botframework.com` tenant endpoint that
  Microsoft documents for multi-tenant bots, or any single tenant) makes the probe succeed for *any*
  claimed `tenant_id` whenever the app/secret pair is valid anywhere, so the caller can again claim
  an arbitrary tenant key (lockout of the real owner; traffic capture is still prevented only by the
  `aud == installation.metadata.app_id` check in `webhooks/teams.rs:149-162`).
- **Required:** make the tenant binding unconditional — refuse to start (or refuse `connect`) when
  the template has no `{tenant_id}` placeholder, and document it in `docs/deploy.md`
  (repository rule: docs must not promise validation that startup does not perform). Add a test
  whose scripted token endpoint asserts the request path carries the *claimed* tenant (a rejection-
  only test does not discriminate tenant binding).
- **Instruction lesson:** cause unknown; the proof inherited an existing configurable template
  without re-examining its inputs.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): FIXED in decision. `token_url_for_tenant` refuses a template without `{tenant_id}`, startup asserts it, docs updated, and a test asserts the probe path carries the claimed tenant.

## FC-P01-B1-G1-F3 — D2: in shared-app mode the submitted `app_id` is not pinned to `TEAMS_APP_ID`, so a tenant key can still be occupied by an installation that can never receive traffic

- **Classification:** actionable defect; severity low-medium; category security / requirements. Decision D2 r1.
- **Evidence:** finding #3's scenario includes lockout ("Company A then gets 'already installed by
  another company'"). Under D2 the probe proves "caller holds a secret for *some* application that
  has a principal in tenant T". By default any ordinary user of T can register an application in T
  (or consent a multi-tenant app into T), so this is weaker than control of T or of the deployment's
  bot. When `TEAMS_APP_ID` is set, `webhooks/teams.rs:93-101` validates `aud` against it and then
  requires `claims.aud == installation.metadata.app_id` (149-162): an installation whose `app_id`
  differs from `TEAMS_APP_ID` rejects every activity (`audience_mismatch`) yet holds T's unique
  key, so the real owner gets `Conflict` and T's traffic is refused until that company disconnects.
  D2 keeps `app_id` free text in `connect_installation` (`teams/oauth.rs:247-262`).
- **Required:** when `config.app_id` is `Some`, require the submitted `app_id` to equal it before the
  probe (then claiming any tenant needs the deployment's own secret). Record the remaining
  per-installation-app limitation explicitly in D2 (any holder of an app credential in T can occupy
  T's key until revoked) as an accepted residual, or choose a key that includes the app.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): FIXED in decision. `app_id` must equal `TEAMS_APP_ID` when set; the per-installation-app residual is recorded as an accepted limitation in D2 r2.

## FC-P01-B1-G1-F4 — Verification plan (B1) does not discriminate several behaviours D1/D2 promise

- **Classification:** actionable defect; severity low; category verification. Decisions D1 r1, D2 r1.
- **Evidence (TASK.md "Verification plan (B1)"):**
  - D2 changes the arbiter of the install race from a table constraint to a partial unique index
    and names "concurrent installs of the same key by two companies" as a failure mode, but the only
    row is the sequential "revoked release" test. Root `AGENTS.md` requires a competing-claimant
    test when a concurrency protocol changes.
  - D1 claims idempotency under redelivery (same identity re-redeeming a consumed challenge is a
    no-op `IdentityLinked`, including after `expires_at`), but the "code rules" row lists only
    "consumed → no link". The retry path (`retry_storage`, worker crash between commit and marking
    the event ignored) is the production path that needs it.
  - No positive Teams/WhatsApp connect case (probe accepted → row + credential stored, Graph
    `display_phone_number` stored), no "provider unreachable → ServiceUnavailable, nothing stored",
    and no same-company reinstall after revoke (new row; `find_installation_by_tenant` resolves the
    live one while the revoked row still exists — the case that makes the lookup's non-revoked
    filter load-bearing).
  - Consumers not named in D2's "Contracts affected": raw `ON CONFLICT (transport,
    external_tenant_key)` in `src/adapters/persistence/thread/test_support.rs:173` (fails to infer
    once the constraint becomes a partial index), the existing test
    `a_workspace_can_be_reinstalled_but_never_adopted_by_a_second_company`
    (`persistence/integration/tests.rs:548-601`), and
    `pages/messaging_integrations.rs` (will list two rows for one tenant; the link-code picker must
    offer only active installations).
- **Required:** add the rows/tests above to the mapping before implementation relies on it.
- **Instruction lesson:** existing guidance (root `AGENTS.md` competing-claimant rule; verification
  contracts "select discriminating cases") covers this; no new instruction proposed.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): FIXED in substance. D1 r2 / D2 r2 name the missing tests (redelivery idempotency, competing redeemers, exposure/refusal burns, positive connects, provider unreachable, same-company reinstall, competing installs, probe-path) and the missing consumers. The "Acceptance mapping" table itself still shows the r1 rows; it must carry these with actual test names by batch review (see FC-P01-B1-G2-S1).

## FC-P01-B1-G1-F5 — D2: WhatsApp membership check must handle a paginated `phone_numbers` edge

- **Classification:** actionable defect; severity low; category correctness. Decision D2 r1.
- **Evidence:** D2 requires `phone_number_id` "in the result" of
  `GET /{waba_id}/phone_numbers?fields=id,display_phone_number`. Graph edges are cursor-paginated
  (default page size is small, 25 by Graph convention — not verified against a live account in this
  review), so a business account with more numbers than one page can be wrongly refused. The proof
  itself is sound: reading that edge needs a token with management access to the WABA, and the
  membership test ties the number to it.
- **Required:** follow `paging.next` within a bound, or request an explicit `limit` and treat a
  truncated listing as "not proven → follow/deny with a clear message"; state which in D2.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): FIXED in decision. `limit=100`, cursor paging via `paging.cursors.after`, at most 5 pages, then `BadRequest`.

## FC-P01-B1-G1-S1 — optional suggestions (not blocking)

- **Classification:** optional suggestions; category design.
- D1: the member gets no feedback in chat (event is ignored) — show the linked account label on
  `/ui/integrations/messaging` after redemption so a wrong link is visible and can be unlinked.
- D1: specify check order in `redeem_identity_link_code` (consumed-by-same-identity before expiry)
  and a retention rule for consumed/expired challenge rows.
- D2: `set_installation_status` (`integration/installation.rs:143-174`) can move a revoked row back
  to a live status; today only disconnect calls it, but with the partial index that transition would
  hit a unique violation if another live row exists — refuse leaving `revoked` there.
- D2: `connect_installation` installs and then stores credentials in separate statements
  (pre-existing); a failed store leaves a live row holding the key without a secret.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P01-B1-G2` against D1 r2 / D2 r2 (TASK.md span "### D1 r2" .. "### Routine decisions", sha256 `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`; decision text only, no implementation): dispositions in r2 — adopted: linked-account display, consumed-before-expiry check order, bounded challenge rows, `set_installation_status` refuses leaving `revoked`. Not addressed (pre-existing, non-blocking): install and credential store are separate statements.

## FC-P01-B1-G2-S1 — optional suggestions from the gate recheck (not blocking)

- **ID and context:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; batch B1; stage
  architecture gate recheck; round `FC-P01-B1-G2`; reviewer Fable 5.2 / medium; phase `p01`;
  worktree `/Users/mac02/dev/openbot`; decisions D1 r2 / D2 r2 (sha256 above).
- **Classification:** optional suggestions; severity low; category security / verification.
- **Evidence and suggestion:**
  - D1 r2 burns an exposed code only when the message is *stored*. A code in a non-1:1 event the
    decoder sees but ignores (bot present in an unbound Slack/Teams channel, `InactiveBinding`) is
    visible to that channel's members in the provider and stays redeemable until expiry. The decoder
    already has the text; burning there as well is cheap. A channel the bot is not in can never be
    covered, so this is a residual of bearer codes either way; record it if not implemented.
  - The exposure scan must recognise every spelling the redemption normaliser accepts (case,
    Crockford I/L/O aliases, surrounding markup), otherwise a redeemable variant is stored unburned.
  - Lock order: redemption takes challenge row then identity key; the inbound commit may hold the
    author identity lock before burning a challenge. A deadlock abort must surface as a retryable
    storage error on both paths.
  - Fold the tests listed in D1 r2 / D2 r2 into the "Acceptance mapping" table (new ignore reason
    `IdentityLinkRefused` included) so batch review maps criterion → assertion from one place.
- **Instruction lesson:** none.
- **Resolution history:** 2026-12-08 recorded.

## Batch review FC-P01-B1-R1 — common context

Date 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review `REVIEW.md`; batch
B1; stage batch review; round `FC-P01-B1-R1`; reviewer Fable 5.2 / medium; phase `p01`; worktree
`/Users/mac02/dev/openbot` (branch `main`; phase start = review base = HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, nothing committed); artifact digest
`dd0b1fabb0e5aecc77f2ea648f58119ad78f9e4d1773b9c2f36f53911f2645e2` (exclusions
`plan/fix-commits/phases/p01/docs`, `plan/fix-commits/COORDINATION.md`). Applies to F1..F3 and S1
below.

## FC-P01-B1-F1 — #11 guard: a permit is held across an untimed body read, so 64 slow connections refuse every chat webhook

- **Classification:** actionable defect; severity medium; category security / reliability
  (implementation of routine decision #11a, not a gated decision).
- **Evidence:** `src/adapters/http/routes/webhooks/guard.rs` `admit_at` takes one of
  `MAX_CONCURRENT_UNVERIFIED = 64` permits from a process-wide static shared by Slack, Teams and
  WhatsApp, then `read_and_verify` awaits `to_bytes(body, 1 MiB)` with no deadline while holding
  it. The server is a plain `axum::serve` (`src/main.rs:580`) with no request/body timeout layer
  (no `TimeoutLayer`/header or body timeout found). An unauthenticated client that opens 64
  connections and sends bodies slowly (or never finishes them) holds every permit; every real
  provider delivery on all three transports then gets `503 unverified_work_saturated` for as long
  as the connections stay open. Before this change slow bodies cost only sockets; the fix for a
  low-severity finding adds a cheap, complete denial of chat ingress (and providers stop retrying
  or disable the subscription after sustained failures). The same permit is also held while a
  Teams request waits on `refresh_lock` behind an in-flight JWKS fetch
  (`teams/jwt.rs` `resolve_decoding_key`), so a slow key host can consume the shared pool too.
  The house pattern already exists: `src/adapters/http/auth_admission.rs:397-398` wraps the body
  read in `tokio::time::timeout(admission.body_timeout, …)`.
  The mapped test (`a_saturated_guard_refuses_before_reading_or_verifying`) proves the refusal
  when saturated; nothing proves a held permit is ever given back by a stalled sender.
- **Required:** bound how long unauthenticated work may hold a permit (deadline on the body read,
  preferably on the whole read-and-verify section), and add a test in which a body that never
  completes releases its permit so a later request is verified.
- **Instruction lesson (hypothesis):** root `AGENTS.md` "A raised limit must leave something that
  fails…" covers raising bounds; there is no matching prompt for *adding* a bound: "a new
  admission bound must state what can hold its slots and for how long". Single observation.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-R2` against digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`: FIXED. `admit_at` wraps the whole read-and-verify section in `tokio::time::timeout(UNVERIFIED_WORK_DEADLINE = 10s)`; the permit is a local of that block, so both the timeout arm and the dropped inner future release it. Test `a_stalled_body_gives_its_permit_back_at_the_deadline` (never-yielding body, paused clock) asserts 503 at the deadline, verifier not called, permit back, next request verified; passed in my run. Residual recorded as FC-P01-B1-R2-S1 (a sustained ~6.4 slow requests/s can still keep 64 permits busy where no proxy buffers bodies).

## FC-P01-B1-F2 — #9 is half done: Teams personal-chat message keys are still unqualified

- **Classification:** actionable defect; severity low; category requirements / correctness.
- **Evidence:** finding #9's fix direction has two parts: scope the event key by conversation
  (done, `webhooks/teams.rs` `teams_event_key`, test present) "and qualify Teams personal-DM keys
  the way Slack's `slack-im:` keys are". `teams/ingress.rs` `extract_teams_keys` (≈646-705) still
  sets `message_key = activity.id` for every conversation type, and `decode_personal_dm` routes
  unbound personal chats to an addressed target with that bare key, whereas Slack uses
  `slack-im:{channel}:{ts}` (`slack/ingress.rs` `decode_direct_message`). Stored message keys are
  unique per `(binding_id, external_message_key)` (`external_messages_binding_key_key`), so two
  members' personal chats that resolve to the same target share one key space for
  millisecond-timestamp IDs — the collision class #9 describes, one layer down. TASK.md's routine
  #9 decision and mapping mention only the event key; no disposition for the second part is
  recorded. Not exercised by any test.
- **Required:** qualify the personal-chat message (and parent) keys by conversation, with a test,
  or record a reasoned disposition showing the collision cannot occur for the binding those
  messages are stored under.
- **Instruction lesson:** existing guidance (derive from the original fix direction; record a
  disposition for each part) covers it; none proposed.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-R2` against digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`: FIXED. `extract_teams_keys` qualifies personal-chat message and parent keys as `teams-personal:{conversation}:{id}`; channel keys unchanged; unit test `teams_personal_chat_message_keys_carry_the_conversation` passed in my run. No production code sets `reply_to_message_key` today, so the prefixed key does not reach the Teams API (note for B2 in FC-P01-B1-R2-S1).

## FC-P01-B1-F3 — the UI promises "Posting it anywhere else cancels it", but only inbound transport messages burn a code

- **Classification:** actionable defect; severity low; category security / documentation accuracy.
- **Evidence:** `pages/messaging_integrations.rs` `render_link_code` tells the member the code is
  cancelled when posted anywhere else. The burn runs in `persistence/thread/inbound.rs::commit_on`
  and in the chat decoders only. A code the member pastes into the product's own composer (a room
  or thread on the web UI — the surface they are on when the code is shown), an approval note
  (`InteractiveCallback.note`), or a chat the bot is not in is stored or visible with the
  challenge still open for the rest of its ten minutes; any reader who then DMs it gets their chat
  account verified as that member (the G1-F1 outcome through a path D1 r2's "no stored *inbound*
  message" invariant does not cover). All message rows are inserted through
  `persistence/thread/message.rs`, so the app-side part is cheap to cover.
- **Required:** either burn on every stored message text (not only inbound commits), or correct
  the copy to what is guaranteed and record the residual in TASK.md.
- **Instruction lesson:** user-facing copy that states a security guarantee should be checked
  against the invariant actually enforced. Single observation; no change proposed.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B1-R2` against digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`: FIXED. `insert_canonical_message` (the only production `INSERT INTO messages`), decision feedback and decision comments burn codes in the same transaction; the UI copy now states what is enforced. Test: tail of `a_stored_inbound_message_burns_any_link_code_it_carries` (internal message) passed in my run. Lock order by inspection: the burn updates only open rows whose digest matches; on the inbound path the early burn has already settled them; on other paths a wait on a redeemer can only cycle if that transaction holds the redeemer's chat identity key, which those paths do not take, and a deadlock abort would fail one request safely.

## FC-P01-B1-S1 — optional suggestions from the batch review (not blocking)

- **Classification:** optional suggestions; severity low.
- `link_code.rs::start_on`: delete-then-insert has no unique guard, so two concurrent starts by
  one member leave two open challenges (D1 said one). A partial unique index on
  `(company_id, principal_id, installation_id) WHERE state = 'open'` would settle it.
- `redeem_on` matches `state` as strings with a `_ => {}` arm treating anything unknown as open;
  `src/AGENTS.md` asks for stored statuses to be parsed into an enum at the boundary.
- `IdentityLinkCode::scan` tokenises on non-`[A-Za-z0-9-]`, so a code glued to another hyphenated
  run (`code-LINK-…`, trailing `-`) is readable by a person but not burned.
- Slack `message_changed` edits are dropped as `UnsupportedSubtype` before `screen_link_codes`, so
  a code edited into a channel message is seen but not burned.
- WhatsApp identities use the installation ID as namespace; with D2 a same-company reconnect
  creates a new installation row, so members' WhatsApp links (and customer identity continuity) do
  not carry over. Worth a line in the docs or UI. (Not raised at the gate; linked follow-up added
  to note FC-P01-B1-G1.)
- `teams/jwt.rs`: requests with a usable stale key set still queue on `refresh_lock` behind an
  in-flight fetch; they could be answered from the held set without waiting.
- `slack/config.rs:38` comment still mentions a per-installation `WebhookSigningSecret` override.
- Mapping gaps declared or minor: Graph paging beyond one page is not exercised (declared);
  redelivery idempotency is asserted by a direct second `redeem` call, not a redelivered event, and
  not after expiry.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P01-B1-R2` against digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`: dispositions — adopted: partial unique index on open challenges with upsert in `start_on`; `ChallengeState` parse; window-based `scan` (test `scan_finds_codes_glued_to_other_text`); Slack `message_changed` and Teams `messageUpdate` burns (Slack tested as step 3b, Teams by inspection only); Slack comment; redelivery through the guard and worker (step 3c). Documented, no code change: WhatsApp links do not survive a reconnect. Unchanged: Teams stale-key waiters (now bounded by the F1 deadline); Graph paging beyond one page still not exercised (declared).

## FC-P01-B1-R2-S1 — optional notes from the correction recheck (not blocking)

- **ID and context:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; batch B1; stage correction
  recheck; round `FC-P01-B1-R2`; reviewer Fable 5.2 / medium; phase `p01`; worktree
  `/Users/mac02/dev/openbot`; digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`.
- **Classification:** optional suggestions; severity low; category reliability / follow-up.
- **Evidence and suggestion:**
  - Guard residual: with a 10s deadline, about 6.4 never-finishing requests per second keep all 64
    permits busy on a deployment whose proxy does not buffer request bodies. Any process-wide
    bound has such a rate; worth a line in `docs/deploy.md` (buffering proxy, or a shorter body
    deadline than the verification deadline).
  - B2: `teams/egress.rs:145-148` sends `reply_to_message_key` verbatim as `replyToId`. Nothing in
    production sets it today, but if B2 wires it from the inbound key, personal-chat keys now carry
    the `teams-personal:{conversation}:` prefix and must be stripped.
  - Teams `messageUpdate` burn has no test (declared by the author as inspection only).
- **Instruction lesson:** none.
- **Resolution history:** 2026-12-08 recorded.

## Architecture gate FC-P01-B2-G1 — common context

Date 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md` (section "B2 architecture
gate — decisions D3–D5 (r1 …)"), review `REVIEW.md`; batch B2; stage architecture gate; round
`FC-P01-B2-G1`; reviewer Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot`
(branch `main`, HEAD `8e73f7f0`, working tree = accepted B1 state, digest 0795efe3…); reviewed
object = decision revision D3–D5 r1 (sha256 of the TASK.md span "### D3" .. "## Acceptance mapping
(B1": `7d461c83faa69e61a71b215a1ee8f8bd0ae069e6691d1d7f46bbfabb96e9a067`). Coordination revision 2
(FC-I6 r2). All defects below originate in the gated decision text; no B2 code exists.

## FC-P01-B2-F1 — D4: a lease-fenced `settle_unknown_part` is undefined for provider status receipts, its only production caller today

- **Classification:** actionable defect; severity medium; category architecture / concurrency.
- **Evidence:** D4: "`settle_unknown_part` takes the lease owner and refuses (no change) when the
  part's owner differs or the lease expired". `apply_provider_status_receipt`
  (`persistence/delivery/reconcile.rs` ≈425-520) calls `settle_unknown_part` for a part in
  `outcome_unknown` with the provider's own verdict and holds no reconcile lease. Under D4 as
  written a WhatsApp receipt for an unleased part is refused (owner differs from "none"), and one
  arriving while the sweep holds the lease is refused too — the authoritative signal is dropped
  and the part waits for a probe that for WhatsApp always answers `StillUnknown`. D4 does not say
  how receipts settle, nor that leaving `outcome_unknown` clears the lease columns.
- **Required:** state the protocol for both settlers: provider receipts settle regardless of the
  reconcile lease (they are evidence, not a probe) under the existing parent→parts locks and status
  check; a sweep settle requires its own live lease; every exit from `outcome_unknown` clears
  `reconcile_lease_*` and `next_reconcile_at` (add a CHECK tying them to the status). Add a test:
  receipt arrives while a worker holds the lease → receipt settles, worker's later settle is a
  no-op.
- **Instruction lesson:** when a decision adds a fence to a shared function, list every existing
  caller and its authority (contract-impact rule already says this; it was not applied at gate
  time). No new instruction proposed.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. `settle_unknown_part` takes an authority: `ProviderReceipt` settles regardless of a lease; `Sweep { owner }` only under its own live lease, else `LeaseLost`. Exits clear the lease. Test named (receipt while a worker holds the lease).

## FC-P01-B2-F2 — D4: `next_reconcile_at` is only useful if every writer of `outcome_unknown` sets it; two of three are not named and NULL is never claimed

- **Classification:** actionable defect; severity low-medium; category correctness / schema.
- **Evidence:** parts enter `outcome_unknown` in three places: `complete_part`
  (`delivery/queue.rs:275-339`), the stranded-lease sweep (`queue.rs` ≈680-692, the crash case #6
  most needs) and `expire_reopened_part_on` (≈745-760). D4 says only "a part entering
  `outcome_unknown` gets `next_reconcile_at = now() + 30s`" and claims
  `WHERE … next_reconcile_at <= now()`, which never matches NULL
  (`src/adapters/persistence/AGENTS.md`, "Encode queue state machines as constraints", warns about
  exactly this predicate).
- **Required:** name all writers in D4 and make the state machine a constraint
  (`status = 'outcome_unknown'` ⇒ `next_reconcile_at IS NOT NULL`, lease columns NULL otherwise),
  or make the claim tolerate NULL; add a test that a part stranded by lease expiry is picked up by
  the sweep.
- **Instruction lesson:** existing persistence guidance covers it.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. CHECK `(status = 'outcome_unknown') = (next_reconcile_at IS NOT NULL)` with the lease pair allowed only in that status; the three entering writers are named and reset `reconcile_attempts`; test for a lease-stranded part named. Watch item in FC-P01-B2-G2-S1 (other exit writers not named).

## FC-P01-B2-F3 — D3.4: the mapping is written in the provider's key form, not the inbound key form, and leaves two destinations of finding #4 without a disposition

- **Classification:** actionable defect; severity low-medium; category correctness / requirements.
- **Evidence:** replies correlate through `thread_for_message_keys(binding_id, keys)`
  (`thread/external.rs` ≈318-345) using the inbound decoder's `reply_message_keys`. For Slack
  channels and Teams channels the parent key equals the provider's returned id, so D3.4 works
  there (checked against `slack/ingress.rs` and `teams/ingress.rs::extract_teams_keys`).
  (a) Teams personal chats: since B1 (FC-P01-B1-F2) inbound message and parent keys are
  `teams-personal:{conversation}:{id}`, while the delivered key is the bare `resp.id`
  (`teams/egress.rs` ≈620); a personal conversation is a bindable destination
  (`teams/oauth.rs:394,440`), so a mapping stored bare never matches. Their thread key is the
  conversation itself, so a plain answer (no `replyToId`) is correlated only by an
  `external_threads` row — finding #4 asks for "the external thread/message mappings".
  (b) Email: D3.4 limits the insert to chat transports; finding #4 lists the email mirror's
  Message-ID among the keys never mapped, and no disposition is recorded for replies to an email
  mirror.
- **Required:** store the key in the destination transport's inbound form (one function shared
  with the decoder), decide and record what happens for personal-chat destinations (thread
  mapping when the conversation has none) and for the email mirror (map its Message-ID, or state
  why replies already thread), and add a test for each destination kind kept in scope.
- **Instruction lesson:** a key written by one side and read by another needs one constructor;
  candidate for `src/AGENTS.md` newtypes section. Evidence: this and FC-P01-B1-R2-S1. Not proposed
  yet.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. Egress reports `provider_key` in the destination ingress key form; one shared `teams_message_key` for ingress and egress; email mirror Message-ID is mapped; the flat Teams personal-chat case is recorded as a limitation. Facts confirmed in code: Teams `DirectMessage` bindings exist (`teams/oauth.rs:394,440`); Slack bound conversations use bare `ts` (`slack-im:` only in `decode_direct_message`); `ChannelBinding.access_grant.external_conversation_kind` exists (the grant is `Option`, absent for email bindings).

## FC-P01-B2-F4 — D5: not every Slack `ok:false` is known-unsent

- **Classification:** actionable defect; severity low; category correctness.
- **Evidence:** D5: "Slack `ok:false` with an unknown code → `Retryable` (nothing was posted)".
  Slack documents `internal_error` and `fatal_error` as errors after which "it's possible some
  aspect of the operation succeeded" (from Slack's Web API error reference; not re-fetched in this
  review). Classing them retryable re-sends without a probe and can duplicate a post; with D4 an
  `OutcomeUnknown` for those two is now cheap to resolve.
- **Required:** keep `internal_error` / `fatal_error` (and any code Slack marks as possibly
  applied) ambiguous; unknown codes otherwise retryable; test both.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. `internal_error`, `fatal_error`, `service_unavailable` stay `OutcomeUnknown`; other unknown codes retryable.

## FC-P01-B2-F5 — D3.1: a provider display name is rendered exactly like a verified member's name

- **Classification:** actionable defect; severity low; category security.
- **Evidence:** D3.1 labels a mirror `<member name | author_display | subject> (via <Transport>)`.
  `author_display` is chosen by the sender (WhatsApp profile name, Teams `from.name`). An outside
  WhatsApp sender whose profile name is a manager's name is shown in Slack as
  `That Manager (via WhatsApp)`, the same string a linked member would get — the phishing case of
  finding #4 with attribution now lending it credibility.
- **Required:** make the unverified case visibly different and anchored to the identity (for
  example quote the claimed name and append the subject, or mark it unverified); test both forms.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. Members render `Name (member, via T)`; everyone else renders the identity subject first and any sender-chosen name quoted after it.

## FC-P01-B2-F6 — D4: WhatsApp parts in the sweep dead-letter after five empty probes, and a later receipt cannot revive them

- **Classification:** actionable defect; severity low; category correctness.
- **Evidence:** D4: "WhatsApp stays `StillUnknown` (status webhooks settle it)" and "exhaustion
  keeps today's dead-letter". With `MAX_RECONCILE_PROBES = 5` and 30s·2^n backoff the part is
  `dead` (`timeout`) after about 15 minutes; `apply_provider_status_receipt` only settles parts
  still in `outcome_unknown`, so a `delivered` or `failed` receipt after that is recorded as
  telemetry and the delivery stays dead-lettered or is never retried. Today such a part waits
  for its receipt indefinitely.
- **Required:** state the rule — exclude transports without a probe from the sweep's attempt
  count (with a separate age limit), or let a receipt settle a part dead-lettered by probe
  exhaustion — and test it.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): FIXED in decision. Transports without a probe are never probed or counted; they are claimed once at `request_started_at + 24h` and dead-lettered only if no receipt settled them. Test named.

## FC-P01-B2-S1 — optional suggestions from the B2 gate (not blocking)

- **Classification:** optional suggestions; severity low.
- D4: a batch of 16 sequential probes (Slack up to 5 pages each) can outlast the 2-minute lease;
  a refused settle does not back off, so the part is re-claimed and re-probed. Bound probe time per
  part below the lease or claim fewer.
- D4: `reconcile_attempts` carries over if a part returns to `outcome_unknown` after a retry; say
  whether it resets.
- D4 Teams: `GET /v3/conversations/{id}/activities` may not be served by the Teams connector at
  all; then every Teams part ends `StillUnknown` → dead-letter, which is honest but worth stating.
  The verification list has Slack probe tests only; add one for the Teams window rule.
- D3.4: on a mapping-insert failure the completion rolls back and a delivered part becomes
  ambiguous; a savepoint around the insert would keep the delivery result.
- D3.2: the same Slack conversion serves agent replies and cards, so `[label](url)` loses link
  formatting there too; confirm that is intended.
- D3.3: check channel copy paths (blueprints, clones) so a copied desk does not inherit mirror
  recipients unnoticed.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P01-B2-G2` against D3–D5 r2 (TASK.md section "B2 gate — D3–D5 r2", sha256 `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`; decision text only): dispositions in r2 — adopted: batch 8 with concurrent probes and a 5-minute lease; attempts reset on entry; Teams window unit test; copies do not carry `chat_mirror_emails`; Slack escaping scope confirmed as intended. Declined with reason: no savepoint around the mapping insert (only an FK can fail, and it cascades with the delivery).

## FC-P01-B2-G2-S1 — optional notes from the B2 gate recheck (not blocking)

- **ID and context:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; batch B2; stage
  architecture gate recheck; round `FC-P01-B2-G2`; reviewer Fable 5.2 / medium; phase `p01`;
  worktree `/Users/mac02/dev/openbot`; decisions D3–D5 r2 (sha256 above).
- **Classification:** optional; severity low; watch items for the B2 batch review.
- **Evidence and suggestion:**
  - The new parts CHECK binds every writer of `message_delivery_parts.status`, including ones r2
    does not name: `delivery/evidence.rs`, `delivery/cancellation.rs`,
    `workflow/message_receipts.rs`, `workflow/action_reconciliation/delivery.rs`, and the part
    triggers in the init schema that compare column lists. A missed one fails loudly, so this is a
    completeness check for the contract-impact table, not a design gap.
  - D3.1: strip or replace quote characters in a sender-chosen name before quoting it, so the
    quoted part cannot be closed early.
  - D3.4: `access_grant` is `Option` (email bindings have none); `conversation_kind` must have a
    defined value for those. Confirm at implementation that the email sender's reported key and the
    inbound `In-Reply-To` key have the same spelling (angle brackets, case).
- **Instruction lesson:** none.
- **Resolution history:** 2026-12-08 recorded.

## Batch review FC-P01-B2-R1 — common context

Date 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md` (B2 sections), review
`REVIEW.md`; batch B2; stage batch review; round `FC-P01-B2-R1`; reviewer Fable 5.2 / medium; phase
`p01`; worktree `/Users/mac02/dev/openbot` (branch `main`; phase start = review base = HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, nothing committed); artifact digest
`2de250dcc8afbb4497301d06a908f7af751ff96bc96c204da6e93be00ea5768a` (same two exclusions). Finding
numbers continue after the gate's F1–F6 to keep IDs unique.

## FC-P01-B2-F7 — D3.4 as built: a reply under a mirror from anyone who is not already a party to the thread is silently dropped, and the gated acceptance case was replaced by one that avoids this

- **Classification:** actionable defect; severity medium; category requirements / correctness.
  Originates in gated decision D3.4 (r1/r2) — the interaction was not seen at the gate
  (FC-P01-B2-G1/G2, follow-up appended to those notes) — and surfaces in the implementation's
  acceptance evidence.
- **Evidence:**
  - With the delivered-key mapping (`delivery/queue.rs::map_delivered_key_on`), a reply posted
    under a mirror now resolves to the mirrored message's canonical thread
    (`ingest/routing.rs::find_ancestor_thread`). `prepare_channel` then applies
    `authorize_thread_injection` (routing.rs ≈921-965): on a desk, a sender who is not a principal
    of that thread is refused with `IngestRejection::ThreadInjection`. Chat decoders map that to
    `Ignore(NotMessage)` (`slack/ingress.rs::map_rejection_to_ignore`, same in Teams): nothing is
    stored and nobody is told.
  - The case finding #4 and gate D3 name — an outside WhatsApp customer's message mirrored into
    Slack, a colleague answering in the Slack thread — is exactly a non-party reply. Before B2 it
    opened a new canonical thread (the reported defect); now it is dropped. The same holds for the
    original sender answering from another transport under a different identity.
  - TASK.md "Acceptance mapping (B2, actual)" records the substitution: the gated test
    "WhatsApp → Slack mirror … a Slack reply under the mirror lands in the same canonical thread"
    became Slack→Teams with the *same linked member* replying under the mirror of their own
    message, "so step 3 uses a member's own thread"; the test comment
    (`transport/cross_transport_tests.rs:1117-1121`) says the thread-party rule would refuse the
    other case. So the gated criterion is not demonstrated for its own scenario, and the
    demonstrated one is the least likely use.
  - The thread-party rule itself predates this plan (a second person replying in a Slack thread of
    a bound desk channel is refused the same way today); what B2 changes is that mirror replies now
    reach it.
- **Required:** a recorded disposition before acceptance, with the behaviour tested for the gated
  scenario (outsider's message mirrored, a different member replies under it). Options: (a) a
  non-party's reply under a mirror falls back to what happened before (new thread) or is admitted
  for desk staff; (b) keep the refusal but make it visible (distinct ignore reason, and the
  sender hint the 01 #1 plan already lists) and record it as the accepted behaviour; either may
  need the user's decision, since it sets who may answer a desk thread from chat. The acceptance
  mapping must state which.
- **Instruction lesson:** when a gated verification case is replaced because the original would
  not pass, that is a contradicted assumption and the workflow asks the author to pause for the
  reviewer ("A pauses for B mid-batch only when … an assumption it relied on is contradicted");
  here it was recorded as a mapping note instead. Candidate (scope: skill, implementation step):
  "a gated test that is substituted needs the reviewer's agreement before the batch is frozen".
  Evidence: this finding. Not proposed for adoption from one case.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P01-B2-R2` against digest `8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0` (coordination r3, FC-I7): FIXED. The user decided "conversation access admits" (COORDINATION FC-I7 r3). `authorize_thread_injection` (`ingest/routing.rs` ≈950-963) admits a non-party when `draft.policy` is `InstalledConversation`, `candidate.access.authorized` holds and the origin is not internal; email and relays keep the thread-party rule. `authorized` comes from the desk ACL or, on a desk that is not members-only, from a `ConversationMembersReadAndParticipate` binding (routing.rs ≈318-335). The gated scenario is now tested (`cross_transport_tests.rs` step 3: an outsider's Slack message mirrored to Teams, a linked member not on her thread answers under the mirror; the answer's thread equals hers and differs from the member's own); passed in my run. Observation, not a defect: `InstalledConversation` is also set on the unbound-DM and WhatsApp paths; there a thread is reachable only through keys of the sender's own conversation, so the branch admits nobody new by inspection.

## FC-P01-B2-R1-S1 — optional suggestions from the B2 batch review (not blocking)

- **Classification:** optional; severity low.
- `chat_kit/reconcile_worker.rs::reconcile` discards the settlement. A claimed part whose settle
  returns `NotOutcomeUnknown` (parent not in `outcome_unknown`) or `WorkflowOwnedRequiresEvidence`
  is neither deferred nor counted, so it is re-leased and re-probed every lease period. I found no
  writer that leaves a part unknown under a parent in another status, so this is a guard, not a
  known path.
- No-probe transports: `request_started_at.unwrap_or_else(Utc::now) + 24h` never expires for a
  part with no start time; such a part is deferred forever. Current writers always set the start
  before a part can become unknown.
- `claim_unknown_parts` leaves a row it cannot decode leased and returns to it every lease period;
  a bounded attempt count or dead-letter would stop the loop.
- `claim_unknown_parts` uses `id IN (SELECT … LIMIT … FOR UPDATE SKIP LOCKED)`; if the planner
  re-evaluates the subquery more than `limit` rows can be claimed. Disjointness is unaffected; a
  CTE would make the bound exact.
- D3.3 deviates from the gate text (own column/path instead of `ChannelWrite`); the reason is sound
  and recorded. D4's no-probe schedule is "defer to the deadline on first claim" rather than "set
  on entry"; equivalent in effect.
- Stand-ins declared by the author and confirmed by inspection only: WhatsApp ingress sets
  `author_display` (`whatsapp/ingress.rs:287`); credential read errors map to
  `Retryable{Internal}` in all three egress clients. Slack as a mirror *destination with a reply*
  is not exercised end to end (the reply test uses Teams).
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P01-B2-R2` against digest `8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0` (coordination r3, FC-I7): dispositions — adopted: materialised locking CTE for the claim; an undecodable row is pushed a day ahead with its lease cleared inside the claim transaction; a no-probe part without a start time settles `Unresolvable`; an unapplied settlement is logged. Not taken, with a recorded reason: the Slack-destination-with-reply end-to-end test.
