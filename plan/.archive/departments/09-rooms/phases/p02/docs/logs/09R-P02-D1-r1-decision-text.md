# 09R-P02 — Mentions, replies and notifications

Current state (2026-11-25): gate 09R-P02-D1 r1 written, sent to B. Not implemented, not reviewed, not accepted.

## Identity

- Plan/phase: `plan/09-rooms/` phase `p02` (`02-mentions-and-addressed-messages.md`), ID prefix `09R-P02`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p02/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5, effort unconfirmed; user authorized root authorship —
  recorded deviation). Reviewer B: Fable/medium, agent `ab215dbe83718a245` (continued from p01).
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
