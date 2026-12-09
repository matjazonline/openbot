# p01 — Fix findings for 56f108ab (workplace messaging)

No backward compatibility: schema or payload changes reset the database instead of migrating
(see `AGENTS.md`).

## Identity

- Phase ID: `p01` (plan `fix-commits`, ID prefix `FC-P01`)
- Workflow: `implement-opus-reviewed-2_4`; skill dir `/Users/mac02/dev/openbot/.claude/skills/implement-opus-reviewed-2_4`
- Record root: `/Users/mac02/dev/openbot/plan/fix-commits/phases/p01/docs/`
- Root = author A: this Claude Code session (7dcc85ef-2916-486b-9ade-38f927e11b22), Opus 5.5; user
  confirmed root authors on 2026-12-08 (effort xhigh per user's choice; settings `modelSettings.claude-opus-5-5.effortLevel=xhigh`).
- Reviewer B: Fable / medium, agent ID recorded in REVIEW.md once spawned.
- Compaction: user chose default auto-compaction (CLAUDE_AUTOCOMPACT_PCT_OVERRIDE unset); 75% target NOT in effect.
- Worktree/branch: `/Users/mac02/dev/openbot`, `main`; starting commit `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`.
- Preserved pre-existing changes: untracked `plan/fix-commits/` (findings files = requirements, COORDINATION.md).
- Snapshot exclusions: `plan/fix-commits/phases/p01/docs` `plan/fix-commits/COORDINATION.md`
- Coordination: `/Users/mac02/dev/openbot/plan/fix-commits/COORDINATION.md` revision 1 checked
  2026-12-08; applicable: FC-I1..FC-I5 r1 (acknowledged). No notices.
- Resources: author test DB `openbot_fc_p01_author`, reviewer test DB `openbot_fc_p01_review`
  (local Postgres, created from `DATABASE_URL` server; never the shared DB).
- Commits: none without user confirmation (FC-I4).

## Requirements

Source: `/Users/mac02/dev/openbot/plan/fix-commits/01-56f108ab-workplace-messaging.md` findings
#1–#12 (all in scope). Plus FC-I3 (register the three findings files in
`NO_BACKWARD_COMPATIBILITY_NOTES`).

Acceptance criteria (per finding): the failure scenario in the findings file no longer occurs, the
fix direction (or a recorded equivalent) is implemented, and a focused test discriminates the fixed
behavior from the demonstrated failure.

## Batches

| Batch | Findings | Gate | Status |
| --- | --- | --- | --- |
| B1 inbound trust & ingress | #2, #3, #5, #8, #9, #10, #11, #12, FC-I3 | D1 r2, D2 r2 (PASS FC-P01-B1-G2) | accepted in phase 2026-12-08: digest 0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb, FC-P01-B1-R2 PASS, evidence logs/FC-P01-B1-R2.evidence.json |
| B2 outbound delivery | #4 (explicit email-mirror recipients), #6, #7; 01 #1 plan under plan/fix-connections (FC-I6); F7 via FC-I7 | D3–D5 r2 (PASS FC-P01-B2-G2) | accepted in phase 2026-12-08: digest 8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0, FC-P01-B2-R2 PASS (R1 2de250dc… CHANGES REQUIRED: F7), evidence logs/FC-P01-B2-R1.evidence.json + logs/FC-P01-B2-R2.evidence.json |

## B1 decisions

### D1 (gated, r1 — SUPERSEDED by r2 after FC-P01-B1-G1) — Identity linking requires proof of control (finding #2)

Decision:
- Remove every free-text identity link path: `link_member_slack_identity`,
  `link_member_teams_identity`, `link_member_whatsapp_identity`, the JSON routes in
  `slack_oauth.rs`/`teams_oauth.rs`/`whatsapp_admin.rs`, and `ParticipantIdentityLinker::link_verified_identity`
  with arbitrary subjects.
- New flow, "inbound link code": an active member picks an active installation on
  `/ui/integrations/messaging` and POSTs `identities/link`. The server creates a single-use
  challenge and shows a one-time code once (format `LINK-XXXXX-XXXXX`, 10 Crockford-base32 chars
  ≈ 50 bits, TTL 10 minutes). The member sends that code, alone, from the chat account to the bot
  in a 1:1 conversation: Slack `im`, Teams `personal`, or a WhatsApp message to the bound business
  number. The provider-authenticated inbound event proves control of the sending identity.
- New table `chat_identity_link_challenges` (company_id, id, principal_id, installation_id,
  transport, code_digest = sha256(normalized code), expires_at, consumed_at, consumed_identity_id,
  created_at; composite FKs to principals/installations; one open challenge per
  (company, principal, installation): starting a new one deletes the old unconsumed one).
  Only the digest is stored.
- Redemption runs in the transport decoder before the "unlinked sender" ignore
  (Slack `decode_direct_message`, Teams `decode_personal_dm`) and before WhatsApp customer
  ingestion, only when the trimmed text matches the code format. Persistence
  `redeem_identity_link_code(company, installation, identity, code, display_label)` in one
  transaction: `SELECT … FOR UPDATE` the challenge by (company, installation, digest), require
  unconsumed and unexpired, require the challenge principal to still be an active member
  (`membership_of`), lock the identity key, refuse if the identity is already `verified` to a
  different principal, upsert the identity as `verified` to the challenge principal, re-attribute
  that identity's past messages (now proven), and mark the challenge consumed. The decoder then
  returns `Ignore(IdentityLinked)` (new ignore reason): the code is never ingested as a message.
  A code-shaped text that matches no open challenge is processed as an ordinary message (DM paths
  keep ignoring unlinked senders).
- Redemption is idempotent under redelivery: a consumed challenge redeemed again by the same
  identity is a no-op `Ignore(IdentityLinked)`; by a different identity it is refused.

Invariants: an identity becomes `verified` to a principal only through a provider-authenticated
inbound message carrying a code that principal obtained in an authenticated session; never by
typed subject. Authorship rewrite happens only on that proven link. A challenge links at most one
identity.

Failure modes: expired/unknown/consumed code → message handled as before (unlinked DM ignored;
WhatsApp customer message ingested). Identity verified to another principal → refused, challenge
stays open until expiry. Challenge principal no longer a member → refused. Storage error →
inbound event retried (existing `retry_storage`).

Alternative rejected: outbound OTP sent by the bot (Slack `im:write`, Teams proactive message,
WhatsApp template outside the 24h window) — needs extra scopes/templates and conversation
references; inbound proof works uniformly. A second "confirm this account" click was considered;
the 1:1-only acceptance, 10-minute TTL and single use already bind the code to the member's
session, so it was left out (simplest complete).

Contracts affected: `ParticipantIdentityLinker` port (method replaced), the three decoders,
`/ui/integrations/messaging` page + route, removed JSON routes, init schema (new table),
`InboundEventIgnoreReason` (new variant; check every exhaustive match and any SQL CHECK on stored
ignore reasons).

### D2 (gated, r1 — SUPERSEDED by r2 after FC-P01-B1-G1) — Installations require proof; revoked rows release the tenant key (finding #3)

Decision:
- Teams: `connect_installation` proves the submitted credentials before `install`: it requests a
  client-credentials token from the token endpoint of the *claimed tenant*
  (`TEAMS_TOKEN_URL` template with `{tenant_id}`, the same request egress uses, uncached), with the
  submitted `app_id`/`client_secret`. Entra issues it only when the app exists in that tenant and
  the secret is valid, so claiming tenant T requires holding the secret of an app consented in T.
  Any failure → `BadRequest` (no installation, no stored secret). The admin-consent callback stays
  a UX step; it is not treated as proof.
- WhatsApp: `connect_installation` calls Graph `GET /{waba_id}/phone_numbers?fields=id,display_phone_number`
  with the submitted access token and requires `phone_number_id` in the result before `install`.
  Failure → `BadRequest`. The Graph-reported `display_phone_number` is stored when present.
- Revoked rows release the key: replace `UNIQUE (transport, external_tenant_key)` with a partial
  unique index `WHERE status <> 'revoked'`; `install` uses that index as its conflict target
  (same-company refresh unchanged; a different company's live row still → `Conflict`); a revoked
  row of any company no longer blocks a new row. `find_installation_by_tenant` returns only the
  non-revoked row. Revoked rows stay as history (bindings, threads keep their FKs).

Invariants: at most one non-revoked installation per (transport, external tenant key); creating
one requires credentials that the provider accepts for that tenant/account.

Failure modes: provider unreachable during connect → `ServiceUnavailable`, nothing stored;
concurrent installs of the same key by two companies → the partial unique index admits one, the
other gets `Conflict`.

Contracts affected: `TeamsInstallationService::connect_installation`, `TeamsBotConnectorClient`
(new uncached credential probe), `WhatsAppInstallationService::connect_installation` + a Graph
probe in the WhatsApp client, `InstallationPersistence::install` / `find_installation_by_tenant`,
init schema constraint, every caller of `find_installation_by_tenant` (Slack/Teams/WhatsApp
webhooks and OAuth callbacks).

### D1 r2 (gated) — Identity linking by inbound link code; codes never stored redeemable

Changes from r1 (answers FC-P01-B1-G1-F1, F4, S1):
- Code shape: `LINK-XXXXX-XXXXX` (Crockford base32, case-insensitive, 50 bits), TTL 10 minutes,
  digest-only storage, single use. Starting a new challenge deletes every other challenge row of
  that (company, principal, installation), so rows stay bounded.
- Redemption point: each chat decoder (Slack, Teams, WhatsApp) checks *first*, right after the
  author identity is parsed and before any binding routing, whether the message is a 1:1
  conversation (Slack `channel_type == "im"`, Teams `conversationType == "personal"`, every
  WhatsApp message) whose trimmed text is exactly one code token. Only then it calls
  `redeem_identity_link_code(company, installation, identity, code, label)`:
  - `Linked` / `AlreadyLinkedBySameIdentity` (consumed earlier by this same identity; checked
    before expiry so a retried event stays idempotent) → `Ignore(IdentityLinked)`; nothing ingested.
  - `Refused` (wrong installation, identity verified to another principal, challenger no longer
    an active member, consumed by another identity) → the challenge is burned in the same
    transaction and the event is `Ignore(IdentityLinkRefused)`; nothing ingested.
  - `NoOpenChallenge` (unknown or expired) → ordinary processing (it cannot be redeemed).
- Exposure burn: the inbound commit (`adapters/persistence/thread/inbound.rs`, the one
  transaction that stores every inbound message from every transport, email included) scans the
  message text for code tokens and burns every open challenge of that company whose digest
  matches, in the same transaction that stores the message. So a code posted anywhere it gets
  stored (bound DM, channel, email, WhatsApp text that was not redeemed) is dead before any reader
  can see it, and no stored message carries a redeemable code.
- UI shows the member's linked chat accounts (label + subject) so a wrong link is visible.

Invariants (in addition to r1): no stored inbound message contains a code of an open challenge;
a challenge ends consumed (linked) or burned, never redeemable twice.

Tests added to the plan: bound-DM / channel / email exposure burns the challenge (later redemption
from another identity fails); refused redemption burns; redelivered redemption event is idempotent;
competing redeemers (two identities, one code) → one link.

### D2 r2 (gated) — Installations require proof; revoked rows release the key

Changes from r1 (answers FC-P01-B1-G1-F2, F3, F4, F5, S1):
- Teams tenant binding of the probe: `TeamsAppConfig::token_url_for_tenant` refuses a template
  without `{tenant_id}` (so the probe, and egress, fail closed), startup asserts that a set
  `TEAMS_TOKEN_URL` contains `{tenant_id}`, and docs say so. A test asserts the probe request path
  carries the claimed tenant.
- Shared-app mode: when `TEAMS_APP_ID` is set, `connect_installation` refuses an `app_id` that is
  not equal to it (such an installation could never receive traffic but would hold the key).
- Recorded limitation: when `TEAMS_APP_ID` is unset (per-installation apps), a tenant user able
  to get a service principal for their own app into tenant T (user consent) can still create an
  installation for T and hold its key; it receives no traffic for other apps. Accepted: fixing it
  needs a per-app key (`tenant:app_id`) across the Teams adapter, which is out of proportion for
  the per-installation mode.
- WhatsApp probe follows Graph paging: `GET /{waba_id}/phone_numbers?fields=id,display_phone_number&limit=100`,
  following `paging.cursors.after` for at most 5 pages; not found after that → `BadRequest`.
- `set_installation_status` refuses to move a `revoked` row to any other status
  (`Conflict`), so the partial index can never be violated by un-revoking.
- Consumers added to the inventory: raw `ON CONFLICT (transport, external_tenant_key)` in
  `adapters/persistence/thread/test_support.rs:173`, the reinstall test in
  `adapters/persistence/integration/tests.rs:548-601`, the installations list/picker on the
  messaging page (must hide or label revoked rows as before).
- Tests added to the plan: positive connect (Teams, WhatsApp), provider unreachable →
  `ServiceUnavailable` with nothing stored, same-company reinstall after revoke (new active row,
  old row stays revoked), competing installs of one key by two companies → exactly one active row.

### Routine decisions (not gated)

- #5: default `TEAMS_ALLOWED_SERVICE_HOSTS` adds `smba.trafficmanager.net` and
  `teams.microsoft.us` (suffix match on a label boundary, so `evil.trafficmanager.net` stays
  rejected); fix the test that asserted rejection; update `docs/deploy.md`.
- #8: JWKS cache keeps the last good key set; after TTL a failed refresh falls back to it for a
  bounded stale grace (24h past TTL); every refresh attempt (success or failure) stamps the
  cooldown so concurrent/unknown-`kid` requests do not each refetch; key-set unavailability maps
  to a dependency failure → HTTP 503 (Teams retries) instead of 401.
- #9: Teams event key becomes `teams:{type}:{sha256(conversation.id) prefix}:{activity.id}`.
- #10: `InboundDraft`/`InboundEnvelope` carry `sent_at` (WhatsApp `timestamp`); the commit stamps
  the window with `min(sent_at, commit time)`, falling back to the commit time when absent.
- #11: (a) `WebhookAdmissionGuard` bounds unauthenticated work process-wide: reading + verifying
  a body holds one of 64 permits (static semaphore); with none free → 503 before the body is read
  (providers retry). A per-source failure limiter was rejected: behind a proxy without
  `AUTH_TRUSTED_PROXY_IPS` every request shares one source, and shared provider IPs would let one
  misconfigured tenant throttle others. (b) Slack: the per-installation signing-secret fallback was
  dead (the stored value was always a copy of `SLACK_SIGNING_SECRET`, written only when it was
  set), so it is removed: the webhook verifies the app secret before any parse or lookup, installs
  no longer store a copy, and startup refuses `SLACK_CLIENT_ID` without `SLACK_SIGNING_SECRET`.
  (c) Teams and Slack docs describe actual behaviour.
- #12: Teams `invoke` activities are answered after persistence with
  `{"statusCode":200,"type":"application/vnd.microsoft.activity.message","value":"…"}`.
- FC-I3: add the three findings files to `NO_BACKWARD_COMPATIBILITY_NOTES`.

## Verification plan (B1)

### Acceptance mapping

| Criterion | Production path and case | Decisive assertion | Check | Status |
| --- | --- | --- | --- | --- |
| #2 no typed-subject link | removed routes/methods | routes 404/absent; no caller of free-text link | compile + route test | planned |
| #2 code proves control | Slack DM decoder, unlinked sender sends valid code | identity verified to challenger; event ignored as IdentityLinked; no message row | slack adapter DB test | planned |
| #2 code rules | redeem expired / wrong installation / consumed / verified-to-other | no link; challenge state as specified | persistence DB tests | planned |
| #2 single use under race | two identities redeem the same code concurrently | exactly one linked | competing-claimant DB test | planned |
| #2 Teams/WhatsApp paths | Teams personal DM / WhatsApp message with code | identity verified | adapter DB tests | planned |
| #3 Teams proof | connect with credentials the token endpoint rejects | BadRequest, no installation row, no credential | adapter test with scripted token endpoint | planned |
| #3 WhatsApp proof | phone_number_id not in WABA's phone numbers / Graph 401 | BadRequest, no row | adapter test with scripted Graph | planned |
| #3 revoked release | company A revoked row, company B installs same key | B gets active row; webhook lookup resolves B | persistence DB test | planned |
| #5 | default config validates `https://smba.trafficmanager.net/amer/` | Ok; `evil.trafficmanager.net` Err | unit test | planned |
| #8 | refresh fails after TTL | stale key verifies; second failure within cooldown does not refetch; no keys → 503 | jwt unit tests | planned |
| #9 | same activity id, two conversations | two distinct event keys / both stored | webhook unit/DB test | planned |
| #10 | WhatsApp message timestamp earlier than receipt | `last_inbound_customer_message_at` = message time | DB test | planned |
| #11 | source exceeds auth-failure budget | 429 without body read; verified traffic unaffected | guard unit test; config test | planned |
| #12 | Teams invoke activity | 200 with invoke response JSON | webhook test | planned |

### Focused checks (B1)

- `cargo test --locked --offline --lib <filters>` for teams/slack/whatsapp/identity/guard tests
  against `TEST_DATABASE_URL=openbot_fc_p01_author` after `cargo sqlx migrate run` on it.
- `cargo test --locked --offline --test source_modules` if files are added/moved.
- `cargo fmt --check`, `cargo clippy` on touched crates (warnings as configured).

Final gate (phase end): fmt, offline compile of all targets, migrations on a fresh DB, and the
DB-backed tests for affected modules (transport, persistence/integration, webhooks, messaging UI).

## B1 implementation notes (author)

- D1 r2 refinement found by testing: starting a new challenge deletes the member's *open*
  challenges on that installation and settled ones older than a day (not every row), so a retried
  redemption still finds the challenge it consumed and stays idempotent. Rows stay bounded.
- G2-S1 adopted: decoders also burn codes they see in shared conversations even when the event is
  then ignored (`screen_link_codes`), and the scan and the redemption share one parser
  (`IdentityLinkCode::scan`/`sole`). Lock order is challenge row → identity key on both paths; the
  commit-level burn runs first in `commit_on`, before any identity lock.
- Exposure scan covers the message subject and body text; attachment names are not scanned.
- Single commit path: every transport inbound message is stored through
  `persistence/thread/inbound.rs::commit_on` (email, Slack, Teams, WhatsApp, relays);
  `inbound_notice.rs` agent notices are internal and not scanned.
- #11 Slack: the per-installation signing-secret path was dead (stored copy == app secret, written
  only when set) and was removed with the `WebhookSigningSecret` copy on install.
- #11 guard: `MAX_CONCURRENT_UNVERIFIED = 64` permits (process static, injectable in tests).
- Removed (no callers left): JSON routes `POST …/slack/identity`, `…/teams/identity`,
  `…/whatsapp/identity` (handlers `link_profile_*_identity`), service methods
  `link_member_{slack,teams,whatsapp}_identity`, port method `link_verified_identity`, unused
  `participant_access`/`identities` fields on the three installation services.
- WhatsApp connect now prefers Graph's `display_phone_number` over the typed one.

## B1 corrections after FC-P01-B1-R1 (author)

- F1 (#11): `UNVERIFIED_WORK_DEADLINE = 10s` bounds the whole read-and-verify section that holds a
  permit (body read plus verification, including a Teams wait on a JWKS refresh); on expiry the
  request gets `503` (`unverified_work_timeout`) and the permit is dropped. Test
  `webhooks::guard::tests::a_stalled_body_gives_its_permit_back_at_the_deadline` (paused clock;
  body stream that never yields; asserts elapsed == deadline, verifier never called, permit back,
  next request verified).
- F2 (#9): Teams personal-chat message and parent keys are `teams-personal:{conversation}:{id}`;
  channel keys unchanged. Test `teams::ingress::tests::teams_personal_chat_message_keys_carry_the_conversation`.
- F3 (#2): codes are burned in every stored text, not only inbound: `insert_canonical_message`
  (the only production `INSERT INTO messages`; covers composer posts, agent messages, internal
  notes via `insert_message_on`), decision feedback (`submit` UPDATE) and decision comments. The
  inbound commit keeps its early burn for lock order; the insert-level burn then matches only
  settled rows (no lock wait). UI copy now says what is enforced ("if it appears in a message, a
  channel or a comment here, it stops working"). Test: tail of
  `inbound_tests::a_stored_inbound_message_burns_any_link_code_it_carries` (internal message via
  `create_message`).
- S1 dispositions:
  - one open challenge: partial unique index on `(company_id, principal_id, installation_id)
    WHERE state='open'`; `start_on` upserts on it (newer code replaces the open one), and deletes
    only settled rows older than a day — adopted.
  - challenge state parsed into `ChallengeState` (unknown → `Internal`) — adopted.
  - glued codes: `IdentityLinkCode::scan` now finds every `LINK-` 16-char window anywhere —
    adopted; test `scan_finds_codes_glued_to_other_text`.
  - edits: Slack `message_changed` (`event.message.text`) and Teams `messageUpdate` text are
    burned (`burn_seen_link_codes`), never redeemed — adopted; Slack test step 3b. (Teams edit path
    covered by inspection only.)
  - WhatsApp namespace by installation: documented in `transport_architecture.md` (members re-link
    after a WhatsApp disconnect) — disposition, no code change.
  - Teams stale-key waiters on `refresh_lock`: now bounded by F1's deadline; not changed.
  - `slack/config.rs` comment — fixed.
  - redelivery: Slack test step 3c redelivers the linking event (inbox dedupe; linked set
    unchanged). Graph paging beyond one page remains not exercised (declared).

## User decisions recorded 2026-12-08 (COORDINATION FC-I6 r2)

- 01 #1 → plan under `plan/fix-connections/` (p01 owns it); not implemented here.
- 01 #4 email mirror → explicit per-desk mirror recipient list (schema + desk settings UI); empty
  list = no email mirror.

## B2 architecture gate — decisions D3–D5 (r1, author; gate FC-P01-B2-G1 requested)

Carried from FC-P01-B1-R2-S1 into B2: add the guard residual to `docs/deploy.md` (a proxy that
buffers request bodies removes it); the 01 #1 plan must strip the `teams-personal:` prefix when it
turns an inbound key into Teams `replyToId`.

Scope (FC-I6): #4 (with explicit email-mirror recipients), #6, #7. 01 #1 becomes a plan under
`plan/fix-connections/` (written after B1 acceptance); it inherits outbound chat thread placement
(later mirrors posted as thread replies) and the chat reply route.

### D3 (#4) — mirror attribution, escaping, email recipients, delivered-key mapping

- D3.1 Attribution. `InboundDraft` gains `author_display: Option<String>` (decoders set it where the
  provider says it: Teams `from.name`, WhatsApp `contacts[0].profile.name`; Slack leaves it
  `None`). The mirror's `author_label` is: the sender's member name when the identity is verified
  to a member; else `author_display`; else the identity subject — bounded (≤80 chars, control
  chars removed) and always suffixed `(via <Transport>)`. Every chat renderer (Slack, Teams) and the
  email mirror render it ahead of the body; no mirrored post appears as the bot's own words.
- D3.2 Escaping. Slack: all text the renderer emits from content (body, attribution, card text)
  has `&`, `<`, `>` escaped, so `<!channel>`, `<@U…>` and `<url|label>` arrive as literal text;
  markdown links `[label](url)` render as `label (url)` — no hidden link targets. Teams mirror
  posts use `textFormat: "plain"` (no markdown links or formatting from untrusted text).
- D3.3 Email mirror recipients (user decision FC-I6). New column
  `channels.chat_mirror_emails text[] NOT NULL DEFAULT '{}'` (≤10 entries, each a valid address,
  unique case-insensitively, `@public` refused), part of `ChannelWrite`, edited in the desk
  settings form by whoever may edit `participant_emails`. The email mirror goes To the first,
  Cc the rest; an empty list means no email mirror. The first-`participant_emails` fallback is
  removed. Invariant: an email copy of a chat message is only ever sent to an address a desk
  editor listed for exactly that purpose.
- D3.4 Delivered-key mapping. In the transaction that records a chat part `delivered` with a
  provider key (`complete_part`; `settle_unknown_part` already does), insert
  `external_messages(destination_binding_id, provider_message_key) → message_id`
  `ON CONFLICT (binding_id, external_message_key) DO NOTHING`, for deliveries with a message and a
  destination binding on a chat transport. A reply posted under a mirror in the destination then
  resolves to the canonical thread through the existing reply-message-key lookup. Failure mode:
  the insert fails → the whole completion rolls back and the part stays `sending` under the
  lease, exactly as a failed completion does today (late completion path).
- Affected contracts: `InboundDraft`/`InboundEnvelope` literals; `ChatDeliveryContext.author_label`
  producers (mirror only); Slack `blocks.rs` text conversion (also used by card renderers);
  Teams message payload format; `ChannelWrite`/channel rows/desk settings form and handler;
  `complete_part`.
- Verification: renderer unit tests (escaping, links, attribution); a DB test that a WhatsApp →
  Slack mirror posts attributed, escaped text and that a Slack reply under the mirror lands in the
  same canonical thread; email mirror goes only to `chat_mirror_emails` (none when empty); desk
  settings validation tests.

### D4 (#6) — leased reconcile sweep for `outcome_unknown` chat parts

- Schema: `message_delivery_parts` gains `next_reconcile_at timestamptz`,
  `reconcile_lease_owner uuid`, `reconcile_lease_until timestamptz` (CHECK owner/until both null
  or both set). A part entering `outcome_unknown` gets `next_reconcile_at = now() + 30s`.
- Claim: one statement updates up to N parts
  `WHERE status='outcome_unknown' AND next_reconcile_at <= now() AND (lease null OR expired)`
  of non-workflow-owned chat deliveries, chosen `FOR UPDATE SKIP LOCKED`, setting a fresh owner
  and `lease_until = now() + 2 min`; it commits before any provider call.
- Probe: the transport's `ChatEgressClient::reconcile_part`, now given the part's
  `request_started_at`. Absence is proven only over a window that covers the send: Slack pages
  `conversations.history`/`replies` with `oldest = request_started_at - 60s` (cursor, ≤5 pages);
  a remaining cursor → `StillUnknown`. Teams returns `ConfirmedNotApplied` only when the listing
  contains an activity older than `request_started_at - 60s`; otherwise `StillUnknown`.
  WhatsApp stays `StillUnknown` (status webhooks settle it).
- Settle: `settle_unknown_part` takes the lease owner and refuses (no change) when the part's
  owner differs or the lease expired; `StillUnknown` sets
  `next_reconcile_at = now() + 30s·2^attempts` and clears the lease; exhaustion keeps today's
  dead-letter. Lock order stays parent → parts in settle; the claim touches only part rows and
  commits first.
- Worker: `ChatReconcileWorker` (setup alongside the delivery workers), every 30s, batch 16,
  dispatching by transport to the registered egress engines.
- Failure modes: worker crash → lease expires, another claims; two workers → disjoint claims;
  a stale worker's settle after lease expiry → refused.
- Verification: competing-claimants DB test (two concurrent claims are disjoint; a stale owner's
  settle is refused; the owner's settles once); Slack probe tests with a paging mock (match on
  page 2 → delivered; window exhausted with cursor → still unknown; full window, no match → not
  applied); an end-to-end test that a timed-out Slack part is reconciled by the worker and the
  delivery completes.

### D5 (#7) — failure classes before anything was sent

- `ChatHttpClient`: a send error with `is_connect()` (connect/TLS/refused, nothing left the host)
  → `Retryable`; timeouts and errors after the request was written stay `OutcomeUnknown`.
- Guarded HTTP policy: DNS failure or resolver timeout is a new `Unreachable` (retryable) kind,
  distinct from `PolicyRefused` (still terminal `DestinationUnavailable`, only for real policy
  denials).
- Teams: Entra token acquisition before posting — credentials rejected (400/401
  `invalid_client` and similar) → terminal `Authentication`; network/5xx/timeout → `Retryable`;
  never `OutcomeUnknown`.
- Slack: `ok:false` with an unknown code → `Retryable` (nothing was posted); known permanent
  codes stay terminal.
- Credential reads: storage/decryption errors → `Retryable`; a missing credential stays terminal.
- Affected contracts: `ChatHttpError` variants and their `ProviderSendOutcome` mapping (all three
  egress clients, Teams token client, MCP policy consumers of the guarded client).
- Verification: unit tests per mapping (connect refused → retryable; DNS failure → retryable,
  not policy; Entra 401 → terminal auth, Entra 503 → retryable; Slack unknown `ok:false` →
  retryable; credential store error → retryable).

## B2 gate — D3–D5 r2 (author, answers FC-P01-B2-G1 F1–F6 and S1)

r2 amends r1 above; where they differ, r2 governs.

- **D3.1 attribution (F5).** A verified member renders as `Maya Chen (member, via Slack)`. Any
  other sender renders its identity subject first, and a sender-chosen display name only after
  it, quoted: `+14155550123 “Maya Chen” (via WhatsApp)`, `U0ABC (via Slack)`. A name an outsider
  chooses therefore never looks like a member's.
- **D3.4 key form (F3).**
  - Rule: an egress client reports `provider_key` in the destination ingress's key form, so the
    mapping stored at completion is exactly the key a reply quoting that post carries.
  - Slack: inbound keys in bound conversations are bare `ts`, and so are the reported keys.
  - Teams: one shared function `teams_message_key(conversation, personal, activity_id)` is used by
    ingress (`extract_teams_keys`) and by egress (send and reconcile). The renderer puts
    `personal` in the wire payload from a new `ChatDeliveryContext.conversation_kind`, which the
    producer copies from the destination binding's access grant.
  - WhatsApp: `wamid` both ways.
  - Email: the RFC Message-ID both ways. The email mirror is therefore in scope: the completing
    transaction maps its Message-ID in the email binding.
  - Plain replies in a flat Teams personal-chat binding correlate by that binding's conversation
    thread key, as every message there does today; no new mapping is needed. Recorded as a
    limitation.
  - Card refresh and replies that reuse a stored Teams personal key strip it through the same
    function. That code is unwired today; the 01 #1 plan notes it.
  - The mapping insert stays in the completing transaction, with no savepoint: it is
    `ON CONFLICT DO NOTHING`, and its only failure is a foreign key, which cascades with the
    delivery itself. A failure leaves the part `sending`, to be recovered by D4.
- **D4 writers and the CHECK (F2).**
  - The parts CHECK is
    `(status = 'outcome_unknown') = (next_reconcile_at IS NOT NULL)`, with the lease pair
    allowed only while `outcome_unknown`. Every writer is then forced to comply.
  - Named writers that set the column and reset `reconcile_attempts = 0` on entry:
    - `complete_part` (ambiguous outcome);
    - the stranded-lease sweep (a crash mid-send);
    - `expire_reopened_part_on`.
  - Every exit from `outcome_unknown` clears the column and the lease: `complete_part` never
    exits it; `settle_unknown_part`; the receipt path; cancellation settlement.
  - Test: a part stranded by an expired delivery lease becomes `outcome_unknown` with
    `next_reconcile_at` set, and the sweep claims and settles it.
- **D4 lease and receipts (F1).**
  - `settle_unknown_part` takes an authority:
    - `ProviderReceipt` (WhatsApp status webhooks) settles regardless of any lease, because a
      receipt is the provider's own statement.
    - `Sweep { owner }` settles only while `reconcile_lease_owner = owner AND
      reconcile_lease_until > now()`; otherwise it returns `LeaseLost` and changes nothing.
  - Test: a receipt arriving while a worker holds the lease settles the part, and the worker's
    later settle is refused, unchanged.
- **D4 transports with no probe (F6).** `ChatEgressClient::probes_history()` is false for
  WhatsApp.
  - The sweep never probes such parts and never counts attempts for them.
  - It claims them once at `request_started_at + 24h` (the receipt window) and dead-letters them as
    exhausted only if no receipt settled them by then.
  - Their `next_reconcile_at` is set to that deadline on entry.
  - Test: a WhatsApp part whose receipt arrives after five sweep passes is still settled by the
    receipt.
- **D4 sizing (S1).** Batch 8; probes run concurrently within a batch (bounded by the batch);
  lease 5 min. A refused settle changes nothing and the part is claimable again after its lease.
- **D5 Slack (F4).** `ok:false` with `internal_error`, `fatal_error` or `service_unavailable`
  stays `OutcomeUnknown` and is resolved by D4. Other unknown codes are `Retryable`; known
  permanent codes stay terminal.
- **Slack escaping scope (S1).** Escaping applies to every Slack text rendered from content:
  mirrors, cards, and later agent replies. Workflow-supplied card text can carry untrusted data,
  so that is intended.
- **Copies (S1).** Desk copies (blueprints, sandbox clones) do not carry `chat_mirror_emails`; the
  field defaults to empty. Implementation checks every `ChannelWrite` producer.
- **Teams window rule (S1).** A unit test with a mock listing covers both outcomes:
  - the listing covers the send time and has no match → `ConfirmedNotApplied`;
  - the listing does not reach back to the send time → `StillUnknown`.
  An unsupported listing endpoint (any error) stays `StillUnknown` and ends in the exhausted
  dead-letter.

## B2 implementation notes (author)

Implementation choices within D3–D5 r2, for the batch review:
- D3.1: `InboundDraft.author_display` is set by Teams (`from.name`) and WhatsApp
  (`contacts[0].profile.name`). `mirror_author_label` resolves membership through
  `access_context_for_identity` plus `principal_by_id`. Members render as
  `Name (member, via T)`; anyone else as `subject “name” (via T)` or `subject (via T)`.
  `mirror_label_text` strips control characters and quote characters and caps the label at 60
  chars. Email mirrors carry the label in the From name (`label — desk`) and as a body prefix
  (`label wrote:`).
- D3.2: `escape_slack_text` is applied to all mrkdwn produced from content, including fenced code,
  card key/value lines and the settled summary. Markdown links render as `label (url)`. Teams
  `PostActivity` gains `plain_text` (set for attributed mirrors → `textFormat: "plain"`) and
  `personal`.
- D3.3: the recipients do not go through `ChannelWrite`, by design. They are a column
  `channels.chat_mirror_emails` (CHECK ≤ 10) with its own path:
  - read/write through new `ChannelPersistence::{chat_mirror_recipients,
    set_chat_mirror_recipients}` (all 5 impls);
  - `ChannelUseCases::{chat_mirror_recipients, set_chat_mirror_recipients}`, gated by the same
    unit-manager check as desk settings;
  - parsed by `parse_chat_mirror_recipients` (plain mailboxes, deduplicated case-insensitively,
    ≤10, `@public` refused);
  - a lazy card on desk settings at `GET/PUT /ui/channels/{id}/chat-mirror`.

  The reason: no other `ChannelWrite` producer (JSON API, blueprints, sandbox clones) can carry
  the list or wipe it. A save bumps `settings_revision`.
- D3.4: `queue::map_delivered_key_on` runs in `complete_part` for every delivered part with a
  provider key. `settle_unknown_part` uses the same helper. The email mirror's Message-ID form
  matches inbound `In-Reply-To` (both are the bracketed `MessageId` string).
- D4 writers: instead of editing each writer, a BEFORE INSERT OR UPDATE trigger
  `message_delivery_parts_reconcile_schedule` does it on every transition:
  - into `outcome_unknown`: `next_reconcile_at = now()+30s`, `reconcile_attempts = 0`, lease
    cleared;
  - out of it: schedule and lease cleared.

  The CHECKs enforce the result. This covers every writer, including the unnamed ones in
  G2-S1. `guard_owned_delivery_part`'s allowlist gains the three schedule columns.
- D4 code:
  - New `ChatReconcileQueue` (Postgres: `claim_unknown_parts` as one UPDATE … `FOR UPDATE OF
    candidate SKIP LOCKED`; `defer_unknown_part` guarded by owner and live lease).
  - `ReconcileAuthority::{ProviderStatement, Sweep{owner}}` and
    `ChatReconcileSettlement::LeaseLost`.
  - `ChatReconcileOutcome::Unresolvable` for a no-probe part past its receipt window.
  - `UnknownPartProber`, implemented by `ChatDeliveryEngine`.
  - `ChatReconcileWorker`, spawned in `main.rs` with the engines from `mail::transports`.
  - Slack paging: `SlackHistoryWindow`/`SlackHistoryPage`, `oldest` = start − 60s, ≤5 pages of
    200; `has_more` without a cursor → `StillUnknown`.
  - Teams: `listing_absence`.
  - WhatsApp: `probes_history() = false`.
- D5:
  - `guarded_http::resolve_client` tells `Refused` from `Unresolved`. MCP policy DNS failures
    are now `ServiceUnavailable`; `guarded_http::client` and MCP callers map both cases as
    before.
  - `ChatHttpError::Unsent` (connect/TLS/DNS) → `Retryable`.
  - Slack `SlackApiError::NotApplied` for unknown `ok:false` codes.
  - Teams `token_failure` and `TokenAcquisitionFailed` mapping (never `OutcomeUnknown`).
  - Credential read errors → `Retryable{Internal}`.
- B1 escape found in B2's run: the B1 link-code copy ("a channel") violated
  `desk_wording_page_sources_keep_channel_out_of_text_nodes`, which was not in B1's focused set.
  Fixed: "if it shows up in any chat message, email or comment, it stops working".
- Non-gated additions:
  - plan `plan/fix-connections/01-chat-approval-cards-and-agent-replies.md` (registered in
    `NO_BACKWARD_COMPATIBILITY_NOTES`);
  - the `docs/deploy.md` guard-residual paragraph.

## B2 corrections after FC-P01-B2-R1 (author)

- **F7 (user decision 2026-12-08, COORDINATION FC-I7 r3).** "Conversation access admits":
  - The rule: `authorize_thread_injection` (`ingest/routing.rs`) admits a sender into an existing
    thread when the draft's policy is `InstalledConversation`, `candidate.access.authorized`
    holds, and the origin is not internal. This sits beside the room-roster rule.
  - Why it is narrow: thread lookup is scoped to the candidate's binding keys and desk
    (`resolve_thread` plus `thread.belongs_to`), so a chat reply can reach a thread only under a
    post that conversation can see. Email keeps the thread-party rule;
    `use_cases::thread::tests::test_sender_verification_refuses_strangers_replying_into_a_thread`
    still pins it.
  - Test, on the gated scenario: `cross_transport_tests::workplace_messaging_multi_transport_
    mirroring_without_echo_loops` step 3. Alice, an outside sender, has her Slack message mirrored
    to Teams. A linked member who is not on her thread answers in Teams under her mirror, and the
    answer's thread equals Alice's thread, distinct from the member's own. The same reply was
    refused (`ThreadInjection`) before the change, which the earlier diagnostic run showed.
- **S1 (optional; four of five taken).**
  - The claim is a `WITH candidate AS MATERIALIZED (… LIMIT … FOR UPDATE SKIP LOCKED) UPDATE …
    FROM candidate`, so the limit is exact.
  - A row the sweep cannot decode is pushed a day out, with its lease cleared, instead of being
    re-leased every lease period.
  - A no-probe part with no `request_started_at` settles `Unresolvable` (dead, for a person)
    instead of being deferred forever.
  - The worker logs a settlement that was not applied (`LeaseLost`, `NotOutcomeUnknown`).
  - Not taken: an end-to-end test with Slack as a mirror destination plus a reply. Slack
    destination rendering is covered by egress step 1b, and replies by the Teams reply above.

## Acceptance mapping (B2, actual)

| Criterion | Test (decisive assertion) | Notes / what stand-ins leave unproved |
| --- | --- | --- |
| D3.1 outsider attribution | `cross_transport_tests::workplace_messaging_multi_transport_mirroring_without_echo_loops`: Teams mirror text starts `U_HUMAN_ALICE (via Slack):\n`, `textFormat: "plain"`; email body has `U_HUMAN_ALICE (via Slack) wrote:` | Slack source, unlinked sender |
| D3.1 member attribution | same test, step 3: a linked owner's Slack message mirrors as `… (member, via Slack):` and never shows `U_HUMAN_OWNER` | |
| D3.1 chosen display name cannot pose as a member | `ingest::mirror_label_tests::outsider_mirror_labels_quote_a_chosen_name_after_the_authenticated_identity` (`+1… “Maya” (via WhatsApp)`; `Dana” (member, via Slack)\n…` stays inside the quotes; quote/control stripping; 60-char bound) | Pure formatter; WhatsApp ingress setting `author_display` from `contacts[0].profile.name` is covered only by inspection |
| D3.2 Slack escaping and links | `slack::blocks::tests::slack_mrkdwn_escapes_control_sequences_and_shows_link_targets`; `slack_adapter_tests::slack_egress_…` step 1b: exact posted text `*+14155550123 “&lt;!here&gt; Maya” (via WhatsApp)*\n&lt;!channel&gt; see the runbook (https://evil.example/x) &amp; &lt;@U_ADMIN&gt;` | Slack as a mirror destination through the real renderer and engine |
| D3.3 email copy only to listed recipients | mirror test: the email part payload has both listed addresses; after the list is emptied, the member's message plans no email delivery (`count = 1`) and sends none | |
| D3.3 recipient list editing and authorization | `use_cases::channel::tests::chat_mirror_recipients_are_plain_bounded_mailboxes`; `ui_channels::tests::chat_mirror_recipients_are_set_by_the_desks_managers_only` (the unit lead saves the list lowercased; a display-name entry is refused with the typed text kept and nothing changed; a sibling unit's lead can neither read nor write) | |
| D3.4 delivered-key mapping and reply threading | mirror test: `external_messages` maps the delivered Teams mirror to the canonical message; step 3: a colleague who is not on the thread answers in Teams under an outside sender's mirror, and the answer joins that sender's thread (FC-I7) | The gate planned WhatsApp→Slack with a Slack reply. Slack→Teams with a Teams reply runs the same `complete_part` mapping and the same ingress reply-key lookup. Found on the way and corrected as F7: the thread-party rule dropped such replies; FC-I7 admits senders the bound conversation authorizes |
| D3.4 Teams key form | `teams::egress::tests::teams_reports_delivered_keys_in_the_ingress_form` (personal → `teams-personal:{conv}:{id}`, channel bare) | |
| D4 schedule on entry (any writer) | `delivery::tests::a_reaped_lease_retries_only_what_never_reached_the_provider`: a reaped part is `outcome_unknown` with `next_reconcile_at` set and `reconcile_attempts = 0`; sweep test asserts entry schedules in the future | Trigger plus CHECKs; 790-test regression run (`logs/b2-focused-run1.txt`) found no writer violating them |
| D4 competing claimants | `chat_kit_tests::chat_reconcile_sweep_claims_disjointly_fences_settlement_and_yields_to_receipts` step 1: two concurrent claims are disjoint and together take exactly the 3 due parts (own database) | |
| D4 lease fencing | same test: a stranger's settle → `LeaseLost` and changes nothing; the holder's `StillUnknown` backs off (attempts 1, lease cleared, future schedule); a lapsed lease → `LeaseLost` | |
| D4 receipt wins over a held lease | same test step 3: `ProviderStatement` settles a leased part `delivered`; the sweeper's later settle → `NotOutcomeUnknown` | |
| D4 no-probe transports | same test step 6: five sweeps over a WhatsApp part probe nothing, count nothing, defer; a late receipt still settles it; a part past 24h with no receipt → `dead` | |
| D4 worker end to end with the real engine | `slack_adapter_tests::slack_egress_…`: an ambiguous 502 leaves the part `outcome_unknown` and scheduled; `ChatReconcileWorker::sweep_once` with the real Slack engine claims 1, finds the posted message, the delivery ends `delivered`, `post_calls` unchanged | |
| D4 Slack paging probe | same test: match beyond page 2 → `ConfirmedDelivered`; more pages than the probe reads → `StillUnknown`; full window, no match → `ConfirmedNotApplied`; no send time → `StillUnknown` | |
| D4 Teams window rule | `teams::egress::tests::teams_listing_proves_absence_only_over_a_window_covering_the_send` | |
| D5 mappings | `chat_kit::http` tests `a_refused_connection_is_retryable_not_unknown`, `an_unresolvable_host_is_retryable_not_a_policy_refusal`; `slack::client` `slack_ok_false_is_retryable_unless_slack_may_have_acted`; `teams::client` `entra_token_failures_are_terminal_or_retryable_never_unknown` | Credential-read error → `Retryable{Internal}` is covered by inspection only (no store fault injection) |

Test-isolation note: the sweep and Slack worker tests call unscoped claims, and both run on their
own database (`Fixture::new` / `own_database`), per `src/adapters/persistence/AGENTS.md`. Shared-DB
tests that leave chat parts `outcome_unknown` are not swept by any shared-DB test.

## Contract impact (B2)

- `InboundDraft.author_display`: every literal sets it (13 sites). Only the mirror label reads it.
- `ChatDeliveryContext.conversation_kind`: set by the mirror; read by the Teams renderer (`personal`).
- `ChatEgressClient::reconcile_part(…, sent_at)` and `probes_history()`: all three clients plus the
  test mocks.
- `ChatDeliveryReconciler::settle_unknown_part(…, authority)`: Postgres; the receipt path passes
  `ProviderStatement`; the sweep passes `Sweep`.
- `ChannelPersistence` gains two methods (Postgres plus 4 mocks). `ChannelWrite` is unchanged.
- `TeamsWirePayload::PostActivity` gains `plain_text` and `personal` (serde default false). Old
  frozen parts are not compatible: DB reset, per the no-backward-compatibility rule.
- `EndpointPolicy::client`: a DNS failure or timeout now returns `ServiceUnavailable`, where it
  used to return `BadRequest` ("prohibited or unavailable").
  - Callers that see no change: `mcp/connection.rs` maps every policy error to
    `Failure::Unavailable`; `guarded_http::client` (workflow HTTP, change watch, catalog, OAuth,
    gateways, spec import) maps every refusal to `failed()`.
  - Only `chat_kit/http.rs`, through the new `guarded_http::resolve_client`, treats the two
    differently.
- Schema: `channels.chat_mirror_emails`; part reconcile columns, CHECKs and trigger; owned-part
  guard allowlist. Reset only.

## Acceptance mapping (B1, actual)

| Criterion | Decisive assertion | Test (evidence `logs/b1-focused-final.txt`) | Status |
| --- | --- | --- | --- |
| #2 code from DM links; never stored | identity verified; event `ignored/identity_linked`; no message with the code | `slack_adapter_tests::slack_link_code_redeems_only_from_a_dm_and_is_burned_when_exposed` (1) | PASS |
| #2 retry idempotent / other identity refused | `Linked` again for same identity, `Refused` for another | same test (1) | PASS |
| #2 shared-channel exposure burns | reader's later DM redemption links nobody; challenge `burned` | same test (2) | PASS |
| #2 code inside a sentence | not redeemed; burned | same test (3) | PASS |
| #2 competing redeemers | exactly one `Linked` | same test (4) | PASS |
| #2 stored message burns (email backstop) | challenge `burned`; redemption `Refused` | `inbound_tests::a_stored_inbound_message_burns_any_link_code_it_carries` | PASS |
| #2 Teams personal chat path | identity verified; no stored `LINK-` text | `teams_adapter_tests::teams_ingress_at_mentions_aad_object_id_thread_correlation_and_members_desk_non_override` (tail) | PASS |
| #2 WhatsApp path | number verified; binding message count unchanged | `whatsapp_adapter_tests::whatsapp_ingress_hmac_challenge_dedup_media_cap_and_customer_window_tracking` | PASS |
| #2 identity verified to another member refused | `Conflict` from helper (redemption `Refused`) | `slack_adapter_tests::slack_binding_identity_linking_and_profile_claim_never_auto_merges` | PASS |
| #2 non-member cannot start | `Forbidden` | same Slack test; `teams_installation_…`; `whatsapp_ingress_…`; UI test | PASS |
| #2 UI shows code once, no-store, hx-history=false | headers + markup | `ui_messaging::tests::ui_messaging_enforces_tenancy_consent_xss_escaping_and_member_identity_linking` | PASS |
| #3 Teams proof (wrong secret / app not in tenant / foreign app) | `BadRequest`, no installation | `teams_adapter_tests::teams_installation_tenant_pinning_…` (1d) | PASS |
| #3 Teams probe hits claimed tenant | mock recorded tenant == claimed | same test (2) | PASS |
| #3 Teams Entra unreachable | `ServiceUnavailable`, nothing stored | same test (1d) | PASS |
| #3 Teams placeholder required | `token_url_for_tenant` Err without `{tenant_id}` | `teams::config::tests::teams_token_url_requires_the_tenant_placeholder` | PASS |
| #3 WhatsApp proof (foreign token / number not in WABA / cross-company hijack) | `BadRequest`, nothing stored | `whatsapp_ingress_…` | PASS |
| #3 revoked key released; cannot un-revoke; same-company reinstall | new active row; lookup resolves it; `Conflict` on reopen | `integration::tests::a_revoked_installation_releases_its_key_and_stays_revoked` | PASS |
| #3 competing installs | exactly one live row | `integration::tests::competing_installs_of_one_account_leave_one_live_installation` | PASS |
| #5 trafficmanager accepted, other TM profiles refused | Ok / Err | `teams::config::tests::teams_service_url_allowlist_…` | PASS |
| #8 stale keys + cooldown + 503 | stale verifies; one fetch in cooldown; `is_unavailable` | `teams::jwt::tests::*` (2) | PASS |
| #9 conversation-scoped key | distinct keys across conversations | `webhooks::teams::tests::teams_event_key_is_scoped_to_the_conversation` | PASS |
| #10 window from message time | window == customer timestamp (2h old) | `whatsapp_ingress_…` | PASS |
| #11 saturated guard refuses before verify | 503, verifier not called, permit returned | `webhooks::guard::tests::a_saturated_guard_refuses_before_reading_or_verifying` | PASS |
| #11 Slack startup check | panics with message | `slack::config::tests::*` (2) | PASS |
| #11 Slack verifies before parse | forged non-app signature → 401 | `cross_transport_tests::workplace_messaging_two_company_tenant_isolation_and_access_boundaries` | PASS |
| #12 invoke response | body `statusCode:200`, message type | `teams_adapter_tests::teams_adaptive_card_execute_…` | PASS |
| FC-I3 | three files + COORDINATION listed | inspection (`src/main.rs`) | inspection |

Stand-in limits: Entra and Graph are local mocks modelled on documented behaviour (token endpoint
per tenant; `phone_numbers` edge with cursor paging — paging beyond one page is not exercised);
the htmx history behaviour is asserted by markup only.

## Contract impact (B1)

| Changed contract/value | Producers, consumers, equivalent surfaces | Disposition | Focused checks |
| --- | --- | --- | --- |
| `ParticipantIdentityLinker` (−`link_verified_identity`, +start/redeem/burn) | persistence impl; decoders; UI route; test helper | all updated | adapter + UI tests |
| `InboundEventIgnoreReason` +2 | stored_enum, SQL `valid_inbound_event_ignore_reason` | both updated | slack link test reads stored reason |
| `chat_identity_link_challenges` table | link_code.rs only | new | link tests |
| `integration_installations_tenant_key` → partial unique index | `install` conflict target, `find_installation_by_tenant`, `set_installation_status`, thread test_support raw insert, reinstall test | all updated | integration tests |
| `SlackWebhookVerifier::new` (−credentials) | route + 4 test files | updated | Slack/cross-transport tests |
| Slack install no longer stores `WebhookSigningSecret` | webhook verify (only reader) | reader removed | Slack tests |
| `WhatsAppInstallationService::new` (+client, −2), `WhatsAppInboundDecoder::new` (+identities) | setup + tests | updated | WhatsApp/cross tests |
| `Teams/SlackInstallationService::new` (−unused) | setup + tests | updated | compile |
| `InboundDraft`/`InboundEnvelope` +`sent_at` | 19 literals; WhatsApp sets it; commit reads it | updated | WhatsApp window test |
| `VerifiedWebhookEvent::AdmitThenRespond`, `WebhookRejection::unavailable` | guard; Teams verifier | new | guard/Teams tests |
| `TeamsAppConfig::token_url_for_tenant` refuses missing placeholder; `from_env` asserts | egress token + connect proof | both fail closed | config test |
| `DEFAULT_TEAMS_ALLOWED_SERVICE_HOSTS` | config default, docs | updated | config test |
| `MessagingIntegrationsPage` (+link_code, +linked_accounts) | one renderer | updated | UI test |
| docs (`deploy.md` Slack/Teams/WhatsApp rows, `transport_architecture.md`) | — | updated | inspection |

## Check results (B2, author)

All runs used `openbot_fc_p01_author`, dropped, recreated and migrated for the gate.

- Earlier focused runs:
  - `logs/b2-focused-run1.txt`, before the new tests: 790 passed, 2 failed. Both were fixed: the
    B1 link-code copy, and the mirror test's old email expectation.
  - `run2`: 69 passed, 1 failed (the Teams reply was refused under the thread-party rule; the
    test was reworked).
  - `run3`: 186 passed.
- Gate:
  - migrate: OK;
  - `b2-focused.txt`: 846 passed, 0 failed;
  - `b2-adapters.txt`: 20 passed, 0 failed. Its first run failed the Slack egress test, because
    step 1b drained the per-conversation bucket; the test now uses a roomy limiter, since pacing
    has its own test;
  - `source_modules`: 8 passed;
  - `fmt --check`: clean;
  - clippy `-D warnings`: clean;
  - transport boundary: passed.
- Every new or changed B2 test name was checked against the gate logs.
- Not exercised: WhatsApp `author_display` ingress read, and credential-read fault mapping
  (inspection only).

## Phase p01 status

Accepted in phase on 2026-12-08: B1 (0795efe3…) and B2 (8de23a96…), with nothing integrated or
committed. Combined integration: B2's whole-artifact runs on both databases included the B1
filters (identity_link, webhooks::, integration::tests, ui_messaging, inbound, cross_transport):
846 passed on A's database and on B's. So the interaction between B1 and B2 is covered, and no
separate combined round is needed. The plan-wide final gate (full suite) runs after p03.

## Check results (B2 corrections, author)

- Frozen for FC-P01-B2-R2: digest 8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0
  (same base and exclusions). Coordination is now r3, adding FC-I7.
- Focused run over chat ingress, `thread::`, `room`, the sweep and the adapters
  (`logs/b2-r2-focused-with-cloudroom.txt`): 624 passed, 8 failed. All 8 are `cloudroom`
  local-agent e2e tests matched by the `room` filter. They panic at
  `local_agent_e2e_tests.rs:127` and in the retention tests with "build the counted Node e2e peer /
  plugin test entries before Rust tests": a build prerequisite missing from this environment,
  with no dependency on thread ingest. They are unrelated and not exercised. A rerun with
  `--skip cloudroom` is `logs/b2-r2-focused.txt`.
- These pass: `workplace_messaging_multi_transport_mirroring_without_echo_loops`,
  `chat_reconcile_sweep_claims_disjointly_…`, `slack_egress_chunks_…`,
  `test_sender_verification_refuses_strangers_replying_into_a_thread`, and 100 room tests.
- `fmt --check`, clippy `-D warnings` and the transport boundary are clean.

## Check results (B1, author)

- `cargo test --locked --offline --lib -- <B1 filters>` on `openbot_fc_p01_author`: 190 passed
  (`logs/b1-focused-final.txt`); earlier iterations in `logs/b1-focused-run*.txt` (failures fixed:
  UI heading text, Slack event key format, Teams test insecure flag, WhatsApp mock registration,
  settled-challenge retention).
- `cargo test --locked --offline --test source_modules`: 8 passed (`logs/b1-source-modules.txt`).
- `cargo fmt --check`: clean (`logs/b1-fmt.txt`); `cargo clippy --locked --offline --all-targets -- -D warnings`: clean (`logs/b1-clippy.txt`).
- `scripts/transport-boundary-check.sh` with a real ripgrep on PATH: passed (`logs/b1-transport-boundary.txt`).
- Migrations: `cargo sqlx migrate run` on a fresh `openbot_fc_p01_author`: applied.

## Candidate instruction improvements

- (B2) A cargo test name filter matches by substring of the module path, so `slack::` does not
  select `…::slack_adapter_tests::…`. B2's first gate run passed 846 tests without the Slack
  egress DB test, which was failing: the new step exhausted the per-conversation bucket of 3. It
  was caught only by checking every new or changed test name against the run log. Candidate rule:
  before recording a focused run as evidence, grep its log for each new or changed test name.

(none yet)
