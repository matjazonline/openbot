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
