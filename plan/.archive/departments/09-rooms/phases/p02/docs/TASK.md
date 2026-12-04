# 09R-P02 — Mentions, replies and notifications

Current state (2026-11-25): **p02 accepted in phase** at digest `a94032b7a3c65d700decb4dc3a8675dac467e49df33d167815fe87a0cb80f275` (B1 + B2; B2-R2 PASS `09R-P02-B2-R2-N1`). Not integrated; nothing committed (no commit authorization).

## Identity

- Plan/phase: `plan/09-rooms/` phase `p02` (`02-mentions-and-addressed-messages.md`), ID prefix `09R-P02`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p02/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5, effort unconfirmed; user authorized root authorship —
  recorded deviation). Reviewer B: Fable/medium, agent `ab215dbe83718a245` (continued from p01) through
  09R-P02-B1-R1. From 09R-P02-B1-R2 on, per the user's instruction "use Opus5.5/xhigh for review" (2026-11-25),
  B is a fresh Opus 5.5/xhigh reviewer, agent `a2fc9db2afe82f398`; the Fable reviewer is retired, not continued.
- Worktree/branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, `plan08_ph1`. HEAD `a2884c8d`.
- Starting point: p01 accepted in phase at digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e`
  (uncommitted working tree on `a2884c8d`). p02 builds on that working tree; p02 review base is that p01 artifact.
- Preserved pre-existing changes: the whole p01 diff (owned by accepted p01) and its uncommitted learnings.
- Snapshot exclusions: `plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`.
- Scratch DBs: `openbot_p09p01_mac02`, `openbot_p09p01_mac02_test` (reused; sequential phases).
- Authorizations: user "p01 then continue in order"; no commit authorization.

## Coordination

- Authority `plan/09-rooms/COORDINATION.md`, checked at revision 6. Notices targeting p02: none.
  09R-C001 r2 and 09R-C002 r1 target p03 (noted; p02 must not contradict them — p02 creates notices for room
  mentions, which 09R-C002 names as a p03 race to cover).

## Requirements

Original: `plan/09-rooms/02-mentions-and-addressed-messages.md` (batches 02A, 02B, 02C) and `plan/09-rooms/README.md`
(Design 3–4, Delivery boundary, verification commands). Criteria IDs used below: 02A.1–4, 02B.1–4, 02C.1–2.

## Investigation (2026-11-25)

Code map (read-only search agent, verified spot checks by A): association table `thread_messages` (4-tuple unique
key `thread_messages_workflow_history_key (company_id, channel_id, thread_id, message_id)`); inbound commit
`commit_as_on` (`src/adapters/persistence/thread/inbound.rs`) writes threads → message → `thread_messages`
(`associate_threads`) → mappings → `workflow_message_intents` (one per association) under shared channel gates and
`verify_channel_settings`; author/role from `InboundAuthor` (relay proof / agent notice), never request fields.
Agent `message.send`/final replies do **not** use `commit_inbound`: they write through
`message::writer::write_destination_on` (workflow message writer). Mention matching today: `body_mentions_slug`
(scan per slug, ASCII slug-token boundaries, case-insensitive) used only by `channel_was_mentioned` on the
quote-stripped body. No authored/quote/signature/code segmentation exists beyond line-based
`quoted_text::strip` (skipped when forwarded or the thread has no history). UI `/ui/compose`, `/ui/reply` have no
mention fields; `/ui/reply` falls back to the thread's latest message as `reply_to` when the form omits it.
Reply waits: `MessageAdmissions::process` consumes a wait answer (`Recorded`/`Duplicate` → intent `matched`, no
binding admission); one-winner in `reply_waits::deliver_on`. Notifications: `notification_events` (identity key
`(company, source_kind, source_id, action_kind, generation)`), `notifications`; direct messages create their event in
an AFTER INSERT trigger on `thread_messages` with the captured membership; `withdraw_unauthorized_notifications`
withdraws any channel-scoped active notification whose recipient fails `notification_principal_can_view`, fired by
grant/policy triggers (so room roster removal already reaches it). A principal slug rename moves
`principals.settings_revision` (address trigger; `rename_person_address`, agent rename `agent.rs:312`).

## Gate 09R-P02-D1 r1 — addressing storage, resolution, origin and notification protocol

Batches: **B1 = 02A + 02B** (storage, structured/text resolution, reply rules, origins, one commit operation),
**B2 = 02C** (notifications). One gate covers both; B2 builds on B1's accepted storage.

### D1.1 Storage: one header and up to 16 addressees per room association

- `room_message_addressing (company_id, channel_id, thread_id, message_id, origin text CHECK human|agent|system,
  mention_source text CHECK structured|text|text_unseparable|none, created_at)`, PK = the 4-tuple,
  FK → `thread_messages (company_id, channel_id, thread_id, message_id)` ON DELETE CASCADE. One row per room
  association: it records the outcome even when nobody is addressed (02A.3 "record that outcome").
- `room_message_addressees (company_id, channel_id, thread_id, message_id, principal_id, position smallint CHECK 0..15,
  reason text CHECK mention|reply, id uuid UNIQUE (company_id, id))`, PK (4-tuple, principal_id), UNIQUE (4-tuple,
  position); FK → header (4-tuple) ON DELETE CASCADE; FK principal (company_id, principal_id) → principals
  ON DELETE CASCADE. ≤ 16 by the position CHECK + unique position; dedup by the PK.
- Guards (DB, backstop for every writer): both tables immutable (UPDATE refused); header insert requires the
  channel to be `kind='room'`; addressee insert locks the live `room_members` row `FOR KEY SHARE` and refuses a
  non-member (`room_message_addressees_member`) — no FK to `room_members`, so a later removal keeps history.
- Deferred constraint trigger on `thread_messages` AFTER INSERT: every association on a room channel has its header
  at commit (`room_message_addressing_required`). This is what makes "one addressed-message commit operation" hold
  for every writer, including the workflow message writer.
- Association-level, not message-level: one canonical email to two rooms gets two headers, each resolved against
  its own roster. Email `To`/`Cc` (`message_participants`) untouched.
- The admission intent is not widened: it references the same 4-tuple, so p03 joins intent → addressees. Both are
  written in the same transaction.

### D1.2 One commit operation

`room_addressing::record_on(tx, key, &RoomAddressing)` in persistence writes header + addressees. Callers:
`commit_as_on` (after `associate_threads`, for each room association) and the workflow message writer when its
destination is a room (agent/system origin, no addressees in p02 — see D1.6). Redelivery (`recognise_redelivery`)
writes nothing new.

### D1.3 Origin from authenticated facts only

Computed inside the commit, never from request data: `InboundAuthor::Relay(Some(agent))` → `agent`;
`Relay(None)`, `AgentNotice` → `system`; otherwise the resolved author principal: a person → `human`, anything
else (external/unknown) → refused on a room by p01's policy anyway. Workflow writer: `WorkflowMessageAuthor::Agent`
→ `agent`, `System` → `system`. Only `human` origin may carry text or structured mentions or implicit reply
addressing; `agent`/`system` headers carry `mention_source='none'` in p02. A request whose resolution data
contradicts the computed origin (e.g. structured mentions on a relay) is refused (`room_origin_`).

### D1.4 Resolution before commit, verified at commit (structured and text)

- The application resolves addressees in `prepare_channels` for each room association from the room roster read
  pre-commit; each resolved addressee carries the principal's `settings_revision` observed at resolution.
- Commit verification, under the room's shared gate already held: `verify_channel_settings` covers roster changes
  (p01 moves the room revision on every roster write and retirement). New: the addressees' principals are locked
  `FOR KEY SHARE` in id order and their `settings_revision` compared; a mismatch is `AppError::Superseded` (the
  transport retries and re-resolves). This closes the rename/rekey race: a slug renamed (or reused by another
  principal) between resolution and commit refuses the commit instead of storing the wrong principal. The DB guard
  (D1.1) is the last backstop for membership.
- Stored identities are principal ids; later renames never retarget (no re-parse anywhere).

Structured (product/API, 02A.2): `CanonicalMessageIngress.mentions: Vec<MentionSpan { start, end, principal }>`
(byte offsets into `text_body`). Server-side checks, all-or-nothing (any failure refuses the write with
`BadRequest` before commit): offsets on UTF-8 char boundaries, in bounds, sorted and non-overlapping; span text equals
`@` + the principal's current slug (ASCII case-insensitive); principal is a current room member. Dedup by principal
in first-span order; > 16 distinct → refused. Only `IngressOrigin::TrustedApplication` with a person author may
supply spans; spans on a desk target are refused. UI forms gain an optional JSON `mentions` field (p05 builds the
picker). Product writes without spans get no text parsing (typed `@x` stays literal; unresolved feedback is p05).

Text (email ingress, 02A.3): `ExternalTransport` human messages to a room. New domain function
`authored_mention_candidates(body) -> AuthoredMentions { Parsed(Vec<token>) | Unseparable }` over the normalized
`body_text` **before** quote stripping: cuts at the first quote/forward marker line (reusing
`quoted_text`'s marker rules, regardless of thread history), drops `>` lines, cuts at a signature delimiter
(`-- ` line), drops fenced code blocks and inline backtick spans (HTML bodies arrive as Markdown, so HTML code and
blockquotes map to these); forwarded or context-only messages → `Unseparable` (header `text_unseparable`, no
addressees). Tokens: one pass, `@` + slug-token chars with `body_mentions_slug`'s boundary rule, at most 64 candidate
tokens (a 65th → **Unseparable**: nothing is guessed from a partial scan), lowercased, matched against the roster's slug map (one map lookup per token, not one scan per member).
Unknown tokens stay text. > 16 distinct resolved members → the message is refused (`IngestRejection` with a new
`TooManyAddressees` reason), never truncated. Attachments and fetched content are never scanned (only `body_text`).

### D1.5 Reply addressing (02B.1–2)

- Explicit reply = the ingress's `reply_to_message_id` (product) or the email's resolved direct parent
  (`direct_parent`), which must be a canonical message in this room thread whose `access_level` the sender may read;
  otherwise the write is refused (existing unresolved-reply rejection; extended with the level check for rooms).
- Human origin, no resolved explicit mentions (structured or text), explicit reply present → address the parent's
  author principal if it is a current room member (reason `reply`, position 0). With mentions → only mentions.
- `/ui/reply` stops falling back to the latest thread message **for rooms**: no form `reply_to` means a plain
  message (no implicit audience). Desks keep the fallback.
- Agent/system origin: never implicit reply addressing (agent non-recursion), even when its message replies.
- Self-addressing (mention of oneself, or replying to one's own message) is visible text but is not stored as an
  addressee (so it starts no turn and no self-notice).

### D1.6 Agent structured recipients (02B.2) — split with p03 (decision for B)

No publication/response type carries recipients today, and no agent can publish a turn into a room before p03's
room response bindings. p02 delivers the commit side: the workflow writer records an `agent`/`system` header for
room destinations; `RoomAddressing` accepts agent-origin structured recipients (principal ids, validated as members,
≤ 16, self dropped) from a typed field so p03 only has to populate it. p02 does **not** add `recipients` to
`ChannelReplyContract`/`MessageArguments` (model-facing contract), because its only producer is p03's room turn
publication; a notice (09R-C003) obliges p03 to add it to the existing contract, render recipients as mentions, and
refuse model prose/tool output as a source. Raw prose from agents is never parsed in p02.

### D1.7 Reply waits (02B.4)

Unchanged behavior: `MessageAdmissions` still consumes a wait answer before any admission (intent outcome
`matched`), and one-winner stays in `reply_waits::deliver_on`. The addressing header/addressees are still recorded
for that message (it is a visible message). Notice 09R-C003 also obliges p03's room turn admission to skip
`matched` intents. p02 checks: the existing reply-wait families as regression; a room-specific double-admission
test needs a run waiting in a room, which needs p03 → recorded NOT EXERCISED with that owner. The composer
indication of wait replies is UI (p05).

### D1.8 Notifications (B2, 02C)

- New pair `source_kind='room_mention'`, `action_kind='room_mention_received'` (CHECKs, Rust
  `NotificationActionKind`, `email_preference` false — no new email preference). Created by an AFTER INSERT trigger
  on `room_message_addressees` for person principals (`kind='person'`, current user), with
  `source_id = addressee.id`, generation 1, `actor_principal_id = message.author`, and the captured root membership
  (`direct_membership_id` reused as "captured membership"), `ON CONFLICT … DO NOTHING`. One row per principal per
  association ⇒ retries, repeated mentions and reply+mention give one notice.
- Projection: `room_mention::source_on` with `visible = notification_principal_can_view(company, room, principal)
  AND captured membership still current AND message.access_level <= membership.access_level` (as
  `direct_message_notification_can_view`); recipient rules reuse `recipient_for_source`. Notification row
  `channel_id = room` so `withdraw_unauthorized_notifications` covers roster removal/retirement; rejoin gets a new
  membership row id ⇒ old notices stay withdrawn.
- No re-entry: notifications are rows only; no thread, no `thread_messages`, no intent, no binding wake.
  Agent addressees get no notice.

### Invariants and failure modes

- I1 Every room association committed by any writer has exactly one header (deferred trigger).
- I2 Stored addressees were members with unchanged settings at commit (revision check + guard); immutable afterwards.
- I3 Origin is derived from authenticated commit facts; request data cannot raise it.
- I4 Structured writes are all-or-nothing; text overflow refuses; nothing truncates.
- I5 One notice per (association, person); withdrawn on loss of view or membership; never revived by rejoin.
- Failure: resolution stale at commit → `Superseded` (retry re-resolves); guard refusal → transaction aborts (no
  message). Lock order addition: principals `FOR KEY SHARE` (id order) after the channel gates — same as
  `hold_principal_settings`; rename takes principal `FOR UPDATE` before its address, so no cycle.

### Contract impact

`CanonicalMessageIngress` (+`mentions`), `ThreadAssociation` or `PreparedChannel`/`InboundCommitRequest`
(+per-association `RoomAddressing`), `IngestRejection` (+`TooManyAddressees`), UI forms (+optional `mentions`),
workflow message writer (room header), `NotificationActionKind`/source kinds (+room mention), notification
projection dispatch. Callers of `ingest_canonical` other than UI (simulation, tests) pass no mentions.
Unchanged: desks, direct messages, email participants, intents, MessageAdmissions.

### Verification plan

- `room_mention_parse_` (unit, domain): boundaries, punctuation, case, Unicode offsets (span checks), duplicates,
  overflow, unknown/ambiguous, each exclusion (quote marker, `>` lines, forwarded, signature, fenced/inline code,
  HTML-as-Markdown blockquote/code), candidate bound.
- `room_addressed_write_` (DB): header for every room association incl. workflow-writer path and a raw insert
  without header refused at commit; FK/tenant/kind/member guards; immutability; redelivery adds nothing; two rooms
  in one email get separate rosters; rename between resolution and commit → `Superseded` (competing test with a held
  gate); roster removal between resolution and commit → `Superseded`; structured all-or-nothing (bad offset,
  non-boundary, wrong handle, non-member, desk target, 17 distinct) leaves no message.
- `room_reply_addressing_`: explicit mentions win; implicit reply addresses a member author; not a removed author;
  plain UI message has none (no fallback); foreign/deleted/unreadable parent refused; agent-origin reply addresses
  nobody; self-reply none.
- `room_origin_`: relay agent → agent header; agent notice → system; structured spans on a relay/agent or external
  transport refused; product write by a person → human.
- `room_reply_wait_`: existing reply-wait families as regression; room-run case NOT EXERCISED → p03 (09R-C003).
- `room_notification_` (B2): exact recipients (persons only, no self/agents), retry and reply+mention dedupe,
  revocation by roster removal and level/membership change, rejoin no revival, no direct-inbox/thread copy,
  agent-notice/system origin creates none, one notice under competing redelivery.
- Each new family: `--list` count > 0 first, then run; plus affected regressions (thread inbound/ingest, ui routes,
  notification families, `body_mentions`, direct message notifications). fmt, clippy, SQLx check per batch.

## Gate 09R-P02-D1 r2 — corrections to r1 (2026-11-25)

r1 stands except where amended here. B's review: `09R-P02-D1-R1-N1` (F1–F5, S1).

### F1 — header requirement scoped to conversation entries; every writer dispositioned

The deferred trigger `room_message_addressing_required` fires only for `thread_messages` rows on a room channel with
`entry_kind='conversation'`. Notes, delegation and system-event entries address nobody and get no header.
Dispositions of the five paths into `insert_thread_association`:

| Path | Entry kind on a room | Header |
| --- | --- | --- |
| `commit_as_on` → `associate_threads` (inbound, all transports) | conversation | `room_addressing::record_on` with resolved facts |
| `insert_message_on` via workflow writer `message_writer.rs:21` | conversation (channel send/reply) or note (internal reply) | conversation: `record_on` (origin agent/system, `mention_source='none'` in p02); note: none |
| `insert_message_on` via `thread/internal_note.rs:193` | note | none (exempt) |
| `insert_message_on` via `workflow/channel_call_note.rs:70` | note | none (exempt) |
| ports `create_message` (`thread/mod.rs:592`) / `associate_message` (`:630`) | any | no production caller (only tests and the unused use-case wrapper); a test writing a room conversation entry through them must write a header or is refused — intended |

New check: `room_addressed_write_internal_note_on_room_thread_commits` (a member's note on a room thread commits,
no header).

### F2 — mention text from the authored rendering, through the real parser

The email adapter (parser) produces the mention source, not the domain function: `MentionBody::Authored(String)` or
`Unseparable`, carried on the envelope (`InboundEnvelope`) and absent for non-email ingress.
- If the mail has an HTML part: render it with `htmd` configured `skip_tags(["pre","code","blockquote","q","script",
  "style","head"])` (code, preformatted, quoted and non-content markup removed before rendering); a conversion error →
  `Unseparable`. The plain-text part is not used for mentions then (it cannot mark HTML code/quotes).
- Text-only mail: the text part.
- Forwarded or context-only mail → `Unseparable`.
- Then the domain cut (D1.4 rules: quote/forward marker lines, `>` lines, `-- ` signature, fenced code ```` ``` ````
  and `~~~`, inline backticks) applies to that string, and tokens are extracted once.
Checks: `room_mention_parse_` (domain) and new `room_mention_parse_email_` cases through `EmailParser` with
multipart/alternative messages: `@slug` in `<p>` resolves; inside `<code>`, `<pre>`, `<blockquote>` (incl. a
Gmail-style quote container) and the plain part's `>` lines does not; HTML conversion failure → unseparable.

### F3 — notification reuse made explicit

1. `notification_events_direct_membership_check` becomes `(source_kind IN ('direct_message','room_mention')) =
   (direct_membership_id IS NOT NULL)`; the column holds the captured membership for both (comment updated).
2. New `room_mention_notification_can_view(company, addressee_id, principal)`: addressee row exists, captured
   membership row is still the principal's current one, `notification_principal_can_view(company, room, principal)`,
   and `message.access_level <= membership.access_level`. Used by the projection's source snapshot **and** added to
   `notification_recheck_membership` (`OR (source_kind='room_mention' AND NOT room_mention_notification_can_view(…))`),
   so a level drop withdraws. The level test uses a message above the lowered level (built raw or via an
   agent-origin message), since human messages are level 0.
3. Deleted source: AFTER DELETE on `room_message_addressees` (cascade from association/message deletion) marks active
   `room_mention` notifications `resolved`, as `thread_messages_direct_notification_deleted` does for DMs; the
   projection's "no source" disposition for `RoomMention` is `Resolved`, like `DirectMessage`.
4. Other discriminators:
   - `notifications.member_recipient_user_id`: `room_mention` joins `direct_message` (NULL → no
     `notifications_recipient_member_fk` cascade); its lifecycle is the captured membership, withdrawn/resolved rows
     stay as history like DMs.
   - Kind CHECKs at schema `:18490-18497` and `:18592-18598`: add the pair.
   - `guard_direct_message_notification`: sibling `guard_room_mention_notification` (identity immutable; recipient
     principal = addressee principal; channel_id = room).
   - Rust: `projection_lock.rs:43` (lock the addressee row `FOR SHARE`), `projection.rs:52` (no-source → Resolved),
     `projection.rs:159` (dispatch to `room_mention::source_on`), `notification.rs:114` and `:401`
     (`RoomMentionReceived` → `email_preference` false; test table extended).

### F4 — one ordered principal acquisition

Addressee principals join `hold_principal_settings`'s id list (direct targets, relay principals, addressees), taken
in one ordered `FOR KEY SHARE` statement before binding/provider/thread locks; their `settings_revision` is compared
there (mismatch → `Superseded`). No second principal-lock statement exists.

### F5 — rules stated once

1. Commit-time author not a person on a room (retirement between routing and commit) → `AppError::Superseded`.
2. `mention_source` by origin (CHECK `room_message_addressing_source`): `system` → `none`; `agent` → `structured` or
   `none`; `human` → any of `structured|text|text_unseparable|none`. Agent recipients (p03) are `structured`.
3. Reply parent per transport:
   - Product (`TrustedApplication`): an explicit `reply_to` that is unknown, deleted, in another thread/room, or above
     the sender's level → the write is refused (existing `UnknownRecipient` path, extended with the level check for
     rooms).
   - Email: an unresolved, foreign or above-level `In-Reply-To` → message accepted as plain (no implicit addressee),
     as today's `direct_parent` behaves.
4. Guard refusals at commit (`room_message_addressees_member`, header kind guard) map to `AppError::Superseded`
   (the roster moved outside the gate; retry re-resolves), not `Internal`.
5. 09R-C003 published as **proposed** in `COORDINATION.md` (revision 8) with full content, incl. wait correlation for
   product replies in rooms.

### S1 — adopted

Not recognized by the authored-text cut, pinned by tests as intended behavior: signatures without the `-- `
delimiter, indented (4-space) code blocks, quotes without a marker line or `>` prefix. `~~~` fences are recognized.

## Gate 09R-P02-D1 r3 — correction to r2 (2026-11-25)

r2 stands except: **F6** (`09R-P02-D1-R2-N1`) — the single ordered principal acquisition stays `FOR SHARE`
(as `hold_principal_settings` takes it today, `inbound_target.rs:96-98`), for the whole id list (direct targets,
relay principals, addressees). A principal's `settings_revision` moves through non-key updates (agent rename
`agent.rs:310-316`, the address trigger), which `FOR KEY SHARE` would not block; `FOR SHARE` holds every compared
revision still until commit. Ordering against the address trigger's id-ordered `FOR UPDATE` loop is unchanged (one
statement, id order), so no cycle. Wherever r1/r2 say "`FOR KEY SHARE`" for principals in the commit, read
`FOR SHARE`. (The addressee guard's `room_members` row lock stays `FOR KEY SHARE`: it only needs the row to exist.)

## B1 implementation (02A + 02B), 2026-11-25

### What changed

- **Schema:** `room_message_addressing` (header per room association; origin/source CHECKs incl.
  `room_message_addressing_source`), `room_message_addressees` (≤16 by position CHECK + unique position; reason;
  `id` for B2's notification key), guard `guard_room_message_addressing` (immutable; header needs a room;
  addressee needs a live `room_members` row `FOR KEY SHARE`), deferred `room_message_addressing_required` on
  `thread_messages` conversation entries.
- **Domain** `entities/room_addressing.rs`: origins/sources/reasons, `MentionBody`, `authored_mention_tokens`
  (quote markers via `quoted_text`, multi-line `From:`/`Sent:` header block, `>` lines, `-- ` signature, ``` and ~~~
  fences, CommonMark inline code runs, 64-candidate bound), `MentionSpan` + `resolve_mention_spans`
  (all-or-nothing), `address_human_message` (mentions > reply, self dropped, ≤16).
- **Email adapter:** `ParsedEmail::mention_body()` (HTML part rendered by `htmd` with
  `skip_tags(pre, code, blockquote, q, script, style, head)`; text part for text-only; forwarded/context-only →
  unseparable), carried on `EmailMessageMetadata.mention_body` (`#[serde(skip)]`, transient).
- **Ingress/application:** `IngressDirectives.mentions`, `CanonicalMessageIngress::with_mentions`;
  `ThreadPersistence::room_roster_handles`; routing `address_room` per room channel (Internal origin → none and
  spans refused; product → structured spans, explicit `reply_to_message_id` only; email → text tokens from the
  adapter's mention body, `direct_parent`); `IngestRejection::TooManyAddressees`; `PreparedChannel` /
  `ThreadAssociation.room_addressing`.
- **Commit:** addressee principals join `hold_principal_settings`' single ordered `FOR SHARE` acquisition with
  their revisions compared (mismatch → `Superseded`); `record_room_addressing` after `associate_threads` derives
  origin from `InboundAuthor` + author kind (non-person observed author → `Superseded`), refuses addressing on a
  non-human origin, writes via `room_addressing::record_on` (guard refusals → `Superseded`).
- **Workflow writer:** `record_workflow_message_on` after `insert_message_on` writes the agent/system header for
  room conversation entries (role-derived, `mention_source='none'`).
- **UI:** `ComposeForm`/`ReplyForm.mentions` (JSON spans; unreadable → refused); `/ui/reply` latest-message
  fallback kept for desks only.
- Fixtures: `room_addressing: None` on 15 literals, `mentions: None/Vec::new()` on 5.

### Finding during B1 (recorded for B)

Canonical product ingress threads every product message onto the thread's latest message (RFC headers), so
`direct_parent` resolves a parent even without an explicit reply. For product writes, only
`directives.reply_to_message_id` now counts as an explicit reply (D1.5 intent); the UI test caught it, and the DB
plain-message case was moved after another member's message so it is no longer vacuous.

### Verification mapping (actual, B1)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 02A.1 storage/constraints | `room_addressed_write_schema_guards` | non-member `room_message_addressees_member`; position 16 `…_position`; UPDATE `…_immutable` ×2; header on desk `…_room`; agent/text and system/structured `…_source`; room conversation entry without header refused at COMMIT `…_required` |
| 02A.1 per-association rosters, redelivery | `room_addressed_write_two_rooms_and_redelivery` | two headers; addressee only in the room where the handle is a member; redelivery adds no header |
| 02A.2 structured | `room_addressed_write_structured_mentions_store_header_and_ordered_addressees`, `room_addressed_write_structured_refusals_store_nothing`, `room_mention_parse_structured_spans_all_or_nothing` | header structured; order+dedupe; short span/wrong principal/non-member/out-of-bounds → `BadRequest`, zero room messages; spans on a desk refused; boundary/order/overlap refusals |
| 02A.2/D1.4 rename & retirement races | `room_addressed_write_rename_between_routing_and_commit_supersedes`, `room_addressed_write_mentioned_member_retired_before_commit_supersedes` | commit held at the room gate; rename / company removal → `Superseded`, nothing stored; re-route refuses the stale span |
| 02A.3 text | `room_mention_parse_*` (10 unit), `room_mention_parse_email_multipart_reads_the_html_rendering` | real `EmailIngressAdapter`: `<p>` resolves, `<pre>`/`<code>`/`<blockquote>` do not although the plain part shows them bare; `>`/signature excluded; forwarded → `text_unseparable` |
| 02A.2/3 overflow | `room_mention_parse_overflow_refuses_never_truncates`, `room_addressed_write_text_overflow_refuses_the_email` | 17 → error / `TooManyAddressees`, nothing stored |
| 02A.4 unknown handles | `room_mention_parse_unknown_handles_stay_text_and_self_is_dropped` | unknown token ignored, self dropped |
| 02B.1 reply | `room_reply_addressing_explicit_reply_mentions_and_removed_author`, `room_reply_addressing_foreign_and_unreadable_parents_are_refused`, `room_reply_addressing_ui_reply_without_a_target_has_no_implicit_audience`, `room_mention_parse_mentions_take_precedence_over_reply` | plain after another's message → none; reply → parent author `reply`; mentions win; self-reply none; removed author none; foreign parent refused; level-5 parent → `UnknownRecipient`; UI reply without target none, with target addressed |
| 02B.2/3 origin | `room_origin_person_messages_are_human`, schema guard `…_source` | product and mail → `human`; agent/system cannot carry text/structured (schema) |
| 02B.2/3 origin, writers (R1-F1 a) | `room_origin_workflow_writer_send_into_a_room_records_a_header_addressing_nobody` | real workflow `message.send` into a room: one header, stored role `system` → origin `system`, `none`, 0 addressees |
| 02B.2/3 origin, relay (R1-F1 b) | `room_origin_relay_agent_member_relay_records_an_agent_header` | real relay delivery into a room by an agent member: delivered, author = agent, header `(agent, none, 0)` |
| 02B.3 spans only from the product (R1-F1 c) | `room_origin_structured_spans_on_email_and_relay_ingress_are_refused` | spans forged into a real email's directives → `Forbidden` "structured mentions"; same with an `Internal` relay origin (member principal, matching source) → `Forbidden` "structured mentions"; zero room messages |
| r2 F5.1 sender recheck (R1-F1 d) | `room_origin_sender_retired_before_commit_supersedes` | competing claimant: commit held at the room gate (`ChangeSettings`), sender removed from the company → `Superseded`, zero room messages |
| F1 note | `room_addressed_write_plain_message_and_internal_note` | note commits, one header only |

Not exercised in B1 (stand-ins / owners): an **agent-authored** workflow-writer message into a room (needs an
agent tool call or a room run's final reply; the writer's `role = 'agent'` branch of `record_workflow_message_on`)
and any agent notice reaching a room (notices target a principal inbox only, `agent_notice_message.rs:100`) →
p03 under **09R-C003 r2 item 5**; room-run reply waits (`room_reply_wait_`) → p03 (09R-C003.4); existing reply-wait
families run as regression in the affected run.

### B1 checks (author, 2026-11-25)

Fixture: dev DB `openbot_p09p01_mac02` and test DB `openbot_p09p01_mac02_test`, both dropped/recreated/migrated after
the schema edit (`logs/b1-db-reset-1.txt`). Logs under `logs/`.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Parse unit (dev) | `cargo test --locked --offline --lib -- room_mention_parse_` | run1 1 fail (double-backtick span), run2 1 fail (multi-line Outlook header), run3 10 passed | `b1-dev-parse-run1..3.txt` |
| New DB families (dev) | `… -- room_mention_parse room_addressed_write_ room_reply_addressing_ room_origin_` (`--list`: 22, later 23) | run1 21/22 (test asserted the wrong guard), run2 fixed; UI test run1 failed (product threading parent counted as reply → routing fix), run3 23 passed | `b1-dev-db-run1..3.txt`, `b1-dev-ui-run1.txt` |
| Affected families | `… -- thread:: ui:: protocols::email notification address relay message channel_reply internal_note direct_ escalation tests::rooms smtp sendgrid resend simulation body_mentions` (`--list`: 1614) | 1607 passed, 1 failed (`doop_agent_current_preparation_reaches_ready_before_model_io`, pre-existing, version 9 vs 7, unrelated), 6 ignored | `b1-dev-affected-run1.txt` |
| Format | `cargo fmt --all --check` | pass | `b1-fmt-run1.txt`, `b1-fmt-run2.txt` |
| Clippy | `cargo +1.95.0 clippy --offline --locked --all-targets -- -D warnings -A clippy::redundant_field_names -A clippy::nonminimal_bool` | run1 1 lint (test), run2 pass | `b1-clippy-run1..2.txt` |
| SQLx | `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` (fresh dev DB) | exit 0 | `b1-sqlx-prepare-check-run1.txt` |
| Focused final | `… -- room_mention_parse room_addressed_write_ room_reply_addressing_ room_origin_ tests::rooms::` (`--list`: 48) | 48 passed | `b1-focused-final-run1.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- room_addressed_write_ room_reply_addressing_ room_origin_ room_mention_parse` | 23 passed at 2 MiB | `b1-stack-budget-run1.txt` |

No test removed or renamed. Full suite not run (plan final gate, p06).

## B1-R1 corrections (2026-11-25)

`09R-P02-B1-R1-F1` (medium, verification). Tests only; no production change.

- (a) `room_origin_workflow_writer_send_into_a_room_records_a_header_addressing_nobody` (`message_thread_tests.rs`;
  `conversation_into(…, room: true)`, `message_test_support::new_room`). Asserts the `system` branch exactly; the
  internal-reply note is exempt by the trigger scope (`room_addressed_write_plain_message_and_internal_note`). The
  agent-author branch is unreachable with p02 fixtures → 09R-C003 r2 item 5 (coordination r10, pinned
  `logs/coordination-r10.md`).
- (b) `room_origin_relay_agent_member_relay_records_an_agent_header` (`relay_identity_tests.rs`, `Receiver::Room`).
  Agent notice → room: not reachable (principal inbox only) → 09R-C003 r2 item 5(b).
- (c) `room_origin_structured_spans_on_email_and_relay_ingress_are_refused`: both `address_room` refusals
  (`routing.rs` internal and external branches), asserted by message; the real relay builds no spans (`relay.rs`).
- (d) `room_origin_sender_retired_before_commit_supersedes`: competing claimant at the room gate.
- Renamed `room_origin_person_messages_are_human_and_structured_mentions_need_the_product` →
  `room_origin_person_messages_are_human` (asserts only that). Helper split: `mail` → `mail_message` + `mail`.

Discovered test names: +4 new (`room_origin_workflow_writer_…`, `room_origin_relay_…`, `room_origin_structured_…`,
`room_origin_sender_retired_…`), 1 renamed (above); none removed.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Writer / relay (dev) | `… -- room_origin_workflow_writer` / `… -- room_origin_relay` | 1 / 1 passed | `b1-r2-writer-run1.txt`, `b1-r2-relay-run1.txt` |
| Focused | `cargo test --locked --offline --lib -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse_ relay_identity message_thread` | run1 49 passed; run2 failed to build (disk full, `No space left on device`; removed this worktree's `target/debug/incremental`), rerun 49 passed | `b1-r2-focused-run1.txt`, `b1-r2-focused-run2.txt` |
| Spans relay case (dev) | `… -- room_origin_structured` | run1 `InternalSourceMismatch` (test lacked matching `source_target`), run2 `Unauthorized` (relay without a member principal never reaches addressing), run3 passed | (console) |
| Focused final | `… -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse_ relay_identity message_thread tests::rooms::` | 74 passed | `b1-r2-focused-run3.txt` |
| Format | `cargo fmt --all -- --check` | pass | `b1-r2-fmt-run1.txt` |
| Clippy | `cargo +1.95.0 clippy … -D warnings …` | console run `let_and_return` (test helper), fixed; logged run pass | `b1-r2-clippy-run1.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- room_origin_ room_addressed_write_ room_reply_addressing_ room_mention_parse` | 27 passed at 2 MiB | `b1-r2-stack-budget-run1.txt` |

Not rerun (unaffected: no production, schema or SQL change since R1): affected-family run, `sqlx prepare --check`.

## B1-R2 corrections (2026-11-25)

Reviewer B1-R2: Opus 5.5/xhigh `a2fc9db2afe82f398` (note `09R-P02-B1-R2-N1`); R1-F1 confirmed fixed.

- **F1 (Outlook HTML quotes).** `room_addressing::authored_mention_tokens` now normalises Markdown emphasis on
  header-field lines (`unemphasized_field`: `**From:**`/`__Sent:__` → `From:`/`Sent:`, fields
  `from/sent/date/to/cc/subject`) before the shared quote-marker cut and the multi-line header-block rule; other
  lines are untouched (`**Fromage**`, `**To do:**` keep their mentions). `ParsedEmail::mention_body` also skips
  `kbd`, `samp`, `tt`. Mention source (HTML rendering) unchanged, so no gate reopen.
- **F2 (spans vs sanitized body).** New pure `room_addressing::sanitized_mention_spans(submitted, spans)`: the
  sanitiser only removes characters, so each offset moves left by the bytes removed before it (one pass, binary
  search); an offset off a char boundary of the submitted text is refused. `ingest/canonical.rs` applies it to
  `ingress.mentions` against the submitted `text_body` before building directives (`BadRequest` on refusal).
  Contract unchanged (offsets of the submitted body); 09R-C003 r3 item 3 tells p05 about CRLF form encoding.
- **F3 (discriminating checks).** (1) The writer and relay origin tests now run in rooms with a person member whose
  real handle is in the body (asserted present in the stored body), still `(system|agent, none, 0)`; the
  reply half of agent non-recursion needs an agent message answering a room message → 09R-C003 r3 item 5(c).
  (2) `room_reply_addressing_email_in_reply_to`: `In-Reply-To` a member's room mail → `reply` addressee; another
  room's message → accepted, `text` header, nobody; an above-level message of the thread reachable by its mail key
  → accepted, nobody. Found: a room member's email reply into a thread they are not yet a party of is refused as
  `ThreadInjection` (thread parties, not roster) → 09R-C003 r3 item 6 (p05, 05B.2); the test makes the member a
  party via a product message first. (3) `room_addressed_write_schema_guards` adds: header for a message the
  room thread does not hold → `room_message_addressing_association_fk`; header under another real company →
  `room_message_addressing_room`; another company's principal as addressee → `room_message_addressees_member`;
  addressee without its header → `room_message_addressees_header_fk`.
- **S1** → 09R-C003 r3 item 6 (p05). **S2** recorded: the workflow writer's header uses
  `record_workflow_message_on`, a deviation from D1.2's single `record_on` (equivalent while agent/system headers
  carry nothing); 09R-C003 r3 item 1 tells p03 to replace it, not add to it. **S3**: `outside_code_spans` is now
  linear (runs indexed once, next same-length run found in one backward pass); the doc states the `>` cut as
  implemented and `room_mention_parse_known_limits_…` pins the interleaved-reply cut; code-like tags skipped (F1).
  **S4**: mapping relabelled (below); `address_room` moved with `email_mention_body` to
  `ingest/room_addressing.rs` and split (`explicit_mentions`, `refuse_structured`, synchronous), `routing.rs`
  back to 1,098 lines (1,069 at base); the DB test file split (`room_addressing_reply_tests.rs` holds the
  `room_reply_addressing_`/`room_origin_` tests). No route-level `mentions` form test (the form parser feeds the
  same `with_mentions` the DB tests drive; recorded gap).

Mapping changes (supersede the rows above where they differ):

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 02A.3 Outlook quotes | `room_mention_parse_excludes_quotes_signatures_and_code` (OWA/desktop renderings, emphasis-only lines kept), `room_mention_parse_email_outlook_replies_cut_the_quoted_original` | real adapter, OWA (`<hr>` + `divRplyFwdMsg`), desktop (`MsoNormal`, border-top div), `kbd/samp/tt`: only the authored `@owner` addressed, quoted/code `@carol` not |
| 02A.2 spans vs stored body | `room_mention_parse_structured_spans_follow_the_stored_body`, `room_addressed_write_structured_spans_survive_emoji_before_the_mention` | ❤️ / ⚠️ / ZWJ before the mention: raw spans fail on the stored body, remapped resolve; offset inside a char refused; product write stores the `mention` addressee |
| 02B.2 agent non-recursion (mentions) | `room_origin_relay_agent_member_relay_records_an_agent_header`, `room_origin_workflow_writer_send_into_a_room_records_a_header_addressing_nobody` | person member's handle present in the stored body; header `(agent|system, none, 0)`; reply half → 09R-C003 r3 item 5(c) |
| 02B.1 email replies | `room_reply_addressing_email_in_reply_to` | parent author `reply`; foreign / above-level parent accepted, nobody addressed |
| 02A.1 tenant/thread keys | `room_addressed_write_schema_guards` | `…_association_fk`, `…_room` (other company), `…_member` (other company principal), `…_header_fk` |
| D1.4 sender retirement race | `room_origin_sender_retired_before_commit_supersedes` | supersession reached through the room's settings revision moved by the retirement (the F5.1 author-kind branch is the fallback behind it, not separately reached) |

B1-R2 correction checks (fixture: same scratch DBs, schema unchanged since R1; disk freed by deleting stale
`target/debug/deps/open_bots-*.rcgu.o` after a second `No space left on device`):

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Dev DB families | `… -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse_` | run1 build failed (disk full); run2 30/31 (`ThreadInjection`: member not a party → test makes them one, item 6 to p05); then passed | `b1-r3-dev-run1.txt` |
| Focused final | `… -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse_ relay_identity message_thread tests::rooms::` | 78 passed | `b1-r3-focused-run1.txt` |
| Affected families | same command as B1 "Affected families" | 1615 passed, 1 failed (`doop_agent_current_preparation_reaches_ready_before_model_io`, 9 vs 7, pre-existing, unrelated), 6 ignored | `b1-r3-affected-run1.txt` |
| Format | `cargo fmt --all -- --check` | pass | `b1-r3-fmt-run1.txt` |
| Clippy | `cargo +1.95.0 clippy … -D warnings …` | pass | `b1-r3-clippy-run1.txt` |
| SQLx | `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` | exit 0 | `b1-r3-sqlx-prepare-check-run1.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- room_origin_ room_addressed_write_ room_reply_addressing_ room_mention_parse` | 31 passed at 2 MiB | `b1-r3-stack-budget-run1.txt` |

Test names: +4 (`room_mention_parse_structured_spans_follow_the_stored_body`,
`room_mention_parse_email_outlook_replies_cut_the_quoted_original`,
`room_addressed_write_structured_spans_survive_emoji_before_the_mention`, `room_reply_addressing_email_in_reply_to`;
the three DB ones under `…::addressing::` / `…::addressing::replies::`); five tests moved module
(`…::addressing::` → `…::addressing::replies::`, same names); none removed.

## B1 acceptance (root, 2026-11-25)

- B1-R3 **PASS** by B (Opus 5.5/xhigh `a2fc9db2afe82f398`) for digest
  `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`, HEAD `a2884c8d`, coordination r11. Root
  recomputed the digest (match) and validated `logs/09R-P02-B1-R3.evidence.json` (6 PASS, 1 FAIL = the known
  pre-existing `doop_agent_current_preparation_reaches_ready_before_model_io`, unrelated). No open blocking findings.
- Correction to the record above: five tests moved to `…::addressing::replies::` (B counted against discovery), not six.
- `09R-P02-B1-R3-S5` (optional) dispositions: (a) localized Outlook HTML header blocks (German `Von:`/`Gesendet:`)
  and a `<b>From</b>:` shape still read quoted mentions — known limit alongside the English-only shared marker
  rules; recorded for p05's transport documentation (05C) rather than changed in p02. (b) the email above-level
  sub-case's parent author is not on the roster, so the level rule is not what decides it — fixture fix (an
  above-level parent by a roster member) taken into B2's batch, where it is reviewed.
- Status: B1 accepted in phase; not integrated; nothing committed (no commit authorization).


## B2 implementation (02C notifications), 2026-11-25

Implements gate D1.8 with r2 F3 (no gate change). Starts on accepted B1 `1da09267…37cd`.

### What changed

- **Schema** (`migrations/20260817000000_init_schema.sql`, scratch DBs recreated, `logs/b2-db-reset-1.txt`):
  `notification_events_direct_membership_check` → `source_kind IN ('direct_message','room_mention')`;
  `notifications.member_recipient_user_id` NULL for both (no member-FK cascade; lifecycle is the captured
  membership); kind CHECKs on both tables add `room_mention`/`room_mention_received`/generation 1. New after the DM
  section: `room_mention_notification_can_view(tenant, addressee_id, viewer)` (addressee + event exist, viewer is
  the addressee person with `historical_person_user_id`, captured membership is current, `notification_principal_
  can_view(room)`, `message.access_level <= membership.access_level`); `guard_room_mention_event` (BEFORE INSERT on
  events: exact addressee, person, current membership, actor = message author → `room_mention_event_source`);
  `notification_from_room_mention` AFTER INSERT on `room_message_addressees` (persons only, `ON CONFLICT DO
  NOTHING`); `guard_room_mention_notification` (identity immutable, recipient cleared only by principal deletion,
  active/insert row must be the addressee with `channel_id = room`, `principal_id NULL`, visible →
  `room_mention_notification_identity` / `_recipient`); AFTER DELETE on addressees resolves active notices.
  `notification_recheck_membership` adds the `room_mention` level/membership recheck; the principals kind/user
  withdrawal trigger (`withdraw_direct_message_notifications`) also withdraws room mentions. Roster removal
  withdraws through the existing channel-grant path (`withdraw_unauthorized_notifications`, notice `channel_id` =
  room, room grants have `room_membership` provenance).
- **Rust:** `NotificationSourceKind::RoomMention`, `NotificationActionKind::RoomMentionReceived` (label "A room
  message addressed to you", `email_preference` false, `ALL` 7), `NotificationTarget::RoomThread { room_id,
  thread_id }` → `/ui?company_id=…&channel_id=…&thread_id=…`. New `notification/room_mention.rs` (`source_on`:
  inbox `Desk(room)`, responsible = addressee, lifecycle from the can-view function; `lock_source_on`: target
  principal `FOR SHARE`, then addressee + message `FOR SHARE`, the DM order). `projection.rs`: no-source →
  `Resolved` for room mentions; dispatch. `projection_lock.rs`: dispatch. List query filters
  `room_mention_notification_can_view` like DMs.
- **B1 carry-over:** `09R-P02-B1-R3-S5`(b): the email above-level parent's author (agent) is now on the roster.

### Verification mapping (B2)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 02C.1 exact recipients | `room_notification_exact_recipients_dedupe_and_no_direct_copy` | addressed persons only (owner, carol, member); no event for the agent addressee, an unaddressed member (dave) or the author's self-mention |
| 02C.1 dedupe (repeat, reply+mention) | same | `@owner` twice → one; reply to member's message that also mentions them → one event for member |
| 02C.1 retry / competing deliveries | `room_notification_redelivery_and_competing_deliveries_notify_once` | two concurrent ingests + a redelivery of one email → 1 event, 1 active notice |
| 02C.1 revocation: roster | `room_notification_roster_and_company_removal_withdraw_without_revival` | removal withdraws active; pending notice projects not active; re-add does not revive; list shows none active |
| 02C.1 revocation: membership | same | company removal withdraws |
| 02C.1 revocation: level | `room_notification_level_drop_withdraws` | level-3 addressed message (raw, agent origin) active at level 5, withdrawn at level 1 |
| 02C.2 no re-entry / no direct copy | `room_notification_exact_recipients_dedupe_and_no_direct_copy` | no `thread_messages` with `principal_id`; only the room thread created; open → room thread href |
| F3 guards / deleted source | `room_notification_deleted_source_resolves_and_guards_refuse_forgeries` | `room_mention_event_source`, `room_mention_notification_recipient`, `room_mention_notification_identity`; deleting the association → `resolved` |
| 02C.2 no email preference | `workflow_reviewer_follow_notification_taxonomy_uses_only_its_own_preference` (extended) | `RoomMentionReceived` → false for every preference; round-trips |

Not exercised in B2: agent-origin addressed messages (p03, 09R-C003 item 1); notices for system/agent-notice
origin — those headers carry no addressees by construction (schema `room_message_addressing_source`).

### B2 checks (author, 2026-11-25)

Fixture: both scratch DBs recreated + migrated after the schema edit (`logs/b2-db-reset-1.txt`); notification tests
use `own_database` (the worker drains every pending event it sees).

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| New family (dev) | `… -- room_notification_ room_reply_addressing_email` | 6 passed (5 `room_notification_` + email-reply fixture fix) | `b2-dev-run1.txt` |
| Focused | `… -- room_notification_ room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse_ relay_identity message_thread tests::rooms:: notification_taxonomy` | 84 passed | `b2-focused-run1.txt` |
| Affected families | B1 affected command (incl. `notification`, `direct_`, `address`) | 1620 passed, 1 failed (known pre-existing `doop_agent_current_preparation_reaches_ready_before_model_io`, 9 vs 7), 6 ignored | `b2-affected-run1.txt` |
| Format | `cargo fmt --all -- --check` | pass | `b2-fmt-run1.txt` |
| Clippy | `cargo +1.95.0 clippy … -D warnings …` | pass | `b2-clippy-run1.txt` |
| SQLx | `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` | exit 0 | `b2-sqlx-prepare-check-run1.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- room_notification_ room_origin_ room_addressed_write_ room_reply_addressing_ room_mention_parse` | 36 passed at 2 MiB | `b2-stack-budget-run1.txt` |

Test names: +5 `room_notification_*` (under `…::addressing::notifications::`); none removed or renamed. Full suite
not run (plan final gate, p06).
## Gate 09R-P02-D1 r4 — room-mention notices bound to the roster tenure (amends D1.8 / r2 F3), 2026-11-25

Origin: `09R-P02-B2-R1-F1`. D1.8 bound a notice to the captured *company* membership and relied on the channel-grant
withdrawal for roster removal. That misses (a) owners, who pass `notification_principal_can_view` for every room,
and (b) an event pending across remove → re-add, since the company membership does not change. Invariant I5 and
01B.3 require the notice to end with the roster membership it was addressed under.

Decision (replaces the D1.8 visibility/withdrawal bullets; everything else in D1.8 and r2 F3 stands):

1. **Roster tenure identity.** `room_members` gains `id uuid NOT NULL DEFAULT gen_random_uuid()` with
   `UNIQUE (company_id, id)`. Rows are already insert/delete only (rewrites refused), so a re-add is a new row and a
   new id: the id names one tenure on the roster.
2. **Captured tenure on the event.** `notification_events` gains `room_member_id uuid` with
   `CHECK ((source_kind = 'room_mention') = (room_member_id IS NOT NULL))` (named
   `notification_events_room_member_check`). `notification_from_room_mention` captures the addressee's current
   roster row id (the addressee guard already holds that row `FOR KEY SHARE`); `guard_room_mention_event`
   requires `room_member_id` to be the addressee's current roster row in that room. `direct_membership_id` keeps the
   captured company membership (level and rejoin semantics unchanged).
3. **Visibility.** `room_mention_notification_can_view` additionally requires that roster row to still exist
   (`room_members.id = event.room_member_id` for the same company/room/principal). `notification_principal_can_view`
   stays (grant and verification policy). So an owner removed from the roster, and a member re-added after removal,
   no longer see the old notice; a pending event projects `Withdrawn`.
4. **Withdrawal.** New AFTER DELETE trigger on `room_members` withdraws the removed principal's active
   `room_mention` notices for that room that are no longer viewable (covers owners, direct deletes and the cascade
   from a deleted root membership). The grant-path withdrawal remains as is.
5. **Locks.** Unchanged: roster changes and projection both take `companies FOR NO KEY UPDATE` first (B2-R1-N1
   trace); `room_mention::lock_source_on` additionally takes the captured roster row `FOR KEY SHARE` after the
   addressee/message rows so projection and open see a stable tenure under the race test (`09R-P02-B2-R1-F2`).

Failure modes: a forged event naming another tenure → `room_mention_event_source`; a notice for a deleted tenure →
`room_mention_notification_recipient` on insert/reactivation. No backward compatibility: scratch DBs are recreated.

Verification: `room_notification_roster_…` extended with an owner addressee removed from the roster (withdrawn) and
an event left pending across remove → re-add (projects withdrawn, never active); competing projection/open vs roster
removal in both lock orders (F2); the competing-delivery test forced to overlap at the room gate (F3).

## Gate 09R-P02-D1 r5 (2026-11-25) — `09R-P02-D1-F7` incorporated (B: "start the edits with F7's three additions")

6. `guard_notification_event_identity` includes `room_member_id` in the immutable identity tuple.
7. `guard_room_member` mints the tenure id on insert (`NEW.id := gen_random_uuid()`); a supplied id is ignored.
8. `room_member_id` has no foreign key (as `direct_membership_id`): a dangling id is how an ended tenure shows; a
   cascade would delete events/notices instead of withdrawing them, and `SET NULL` would break the CHECK.
9. Tests: an event naming another tenure → `room_mention_event_source`; rewriting `room_member_id` →
   `guard_notification_event_identity`; reactivating a notice whose tenure ended → `room_mention_notification_recipient`;
   a re-inserted roster row gets a fresh id.


## B2-R1 corrections (2026-11-25)

Review `09R-P02-B2-R1-N1` (Opus 5.5/xhigh). Gate r4 (`09R-P02-D1-R4-N1`: sound; start with F7) + r5 (F7 items).

- **F1 (medium) → gate r4/r5.** Schema: `room_members.id` (guard-minted, `UNIQUE (company_id, id)`);
  `notification_events.room_member_id` + `notification_events_room_member_check`; event identity guard includes it;
  `notification_from_room_mention` captures the addressee's roster row; `guard_room_mention_event` requires it to be
  the current row; `room_mention_notification_can_view` requires the captured tenure to still exist; new AFTER DELETE
  `room_members_mention_notifications` withdraws. Rust: `room_mention::lock_source_on` takes the captured roster row
  `FOR KEY SHARE` last. Scratch DBs recreated (`logs/b2-db-reset-2.txt`).
- **F2 (medium).** `room_notification_competing_projection_and_roster_removal_finish_in_both_lock_orders`,
  `room_notification_competing_open_and_roster_removal_finish_in_both_lock_orders` (new
  `room_notification_race_tests.rs`, from the DM template): a company-row barrier holds both production contenders
  (projection commit or open vs `ChannelUseCases::change_room_roster` Remove) until both wait on locks, in both
  orders; projection Applied/Stale, open href/refusal, no deadlock, the removed member ends with no active notice
  (and a stale projection re-run projects nothing active).
- **F3 (low).** The competing-delivery test now holds the room gate until both deliveries wait
  (`wait_until_backends_are_blocked(…, 2)`), releases, and asserts both report the one stored message (or the loser
  is `Superseded`), then one room message, one event, one active notice after a further redelivery.
- **S1.** (a) mapping wording fixed below; (b) principal kind/user withdrawal clause: not separately tested (the
  roster/company paths withdraw first; recorded gap); (c) the recipients test asserts message/association/intent
  counts unchanged across projection; (d) `notification_recheck_root_role` passing NULL channel is pre-plan-09
  behaviour, out of scope (recorded, no change).

Mapping changes (supersede B2 rows where they differ):

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| I5 / 01B.3 roster tenure | `room_notification_roster_and_company_removal_withdraw_without_revival` | owner addressee removed from the roster → withdrawn; event pending across remove → re-add → 2 events, only the old withdrawn row, never active; a mention under the new tenure is active; company removal withdraws it |
| F7 guards | `room_notification_deleted_source_resolves_and_guards_refuse_forgeries` | other tenure → `room_mention_event_source`; `room_member_id` rewrite → `guard_notification_event_identity`; re-inserted roster row gets a fresh id; reactivating an ended tenure's notice → `room_mention_notification_recipient`; deleted association resolves an active notice |
| Concurrency (F2) | `room_notification_competing_*_and_roster_removal_finish_in_both_lock_orders` | both orders complete; Applied/Stale; href/NotFound-or-Conflict; no active notice remains |
| Competing delivery (F3) | `room_notification_redelivery_and_competing_deliveries_notify_once` | forced overlap at the room gate; one stored message; one event; one active notice |
| 02C.2 no re-entry | `room_notification_exact_recipients_dedupe_and_no_direct_copy` | counts of messages, thread_messages and workflow_message_intents unchanged by projection |
| No notices for system/agent headers | (Rust commit check `record_room_addressing` refuses addressing on non-human origin; `room_origin_` tests) | schema CHECK only pins `system → none` |

B2-R1 correction checks (DBs recreated, `logs/b2-db-reset-2.txt`):

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Notification family (dev) | `… -- room_notification_` | run1 7 passed (before r4 schema); run2 7 passed (after r4/r5) | `b2-r2-dev-run1.txt`, `b2-r2-dev-run2.txt` |
| Focused | B2 focused command | 86 passed | `b2-r2-focused-run1.txt` |
| Affected families | B1/B2 affected command | 1622 passed, 1 failed (known pre-existing `doop_…`, 9 vs 7), 6 ignored | `b2-r2-affected-run1.txt` |
| Format / Clippy / SQLx | as before | pass / pass / exit 0 | `b2-r2-fmt-run1.txt`, `b2-r2-clippy-run1.txt`, `b2-r2-sqlx-prepare-check-run1.txt` |
| Stack budget | `… -- room_notification_ room_origin_ room_addressed_write_ room_reply_addressing_ room_mention_parse` | 38 passed at 2 MiB | `b2-r2-stack-budget-run1.txt` |

Test names: +2 (`room_notification_competing_projection_…`, `room_notification_competing_open_…` under
`…::notifications::races::`); none removed or renamed.

## p02 acceptance (root, 2026-11-25)

- B2-R2 **PASS** (Opus 5.5/xhigh `a2fc9db2afe82f398`, `09R-P02-B2-R2-N1`) for digest
  `a94032b7a3c65d700decb4dc3a8675dac467e49df33d167815fe87a0cb80f275`, HEAD `a2884c8d`, coordination r12. Root
  recomputed the digest (match) and validated `logs/09R-P02-B2-R2.evidence.json` (7 PASS, 1 FAIL = known
  pre-existing `doop_agent_current_preparation_reaches_ready_before_model_io`, unrelated).
- Coordination: no notice targets p02; p02 owns 09R-C003 r3 (targets p03, p05; responses pending).
- Open, non-blocking: recorded gaps (route-level `mentions` form test; principal kind/user withdrawal clause test;
  localized Outlook HTML header blocks → p05 docs); NOT EXERCISED items owned by p03/p05 via 09R-C003 r3.
- Status: **p02 accepted in phase** (02A + 02B + 02C). Not integrated; nothing committed. Final full-suite gate is p06.

