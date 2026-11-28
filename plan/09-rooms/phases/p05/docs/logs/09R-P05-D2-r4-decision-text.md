# Gate 09R-P05-D2 r4 — B2 (05B existing transports and API) decisions

Supersedes r3 (`logs/09R-P05-D2-r3-decision-text.md`, sha256 `2c418573…ad99e8`), answering recheck
`09R-P05-D2-R3` (R3-F1, R3-S1; table "Changes from r3"); r3 answered `09R-P05-D2-R2` (table "Changes from r2"); r2 answered review `09R-P05-D2-R1` (table "Changes from
r1"). Base: p05 B1 accepted at
`7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24. Sources:
`plan/09-rooms/05-ui-transport-and-docs.md` 05B; `logs/investigation-transport.md`. User decisions (TASK "B2 — user
decisions"): room email **follows the turn**; **room members may reply by email** into any thread of their room.

## Changes from r3

| Finding | r4 answer |
| --- | --- |
| R3-F1 schema guards refuse `room_reply_email` | New D2.7: the init migration's three guards are extended, per guard, with the exact shape for `room_reply_email`; the p03 guarantee "a reply in a room stays in the room" (09R-P03-D1 r6 G1, S2) is replaced for emailed turns and its comment rewritten; cross-kind refusals kept; schema cases, database reset, sqlx metadata and a coordination line added. |
| R3-S1 | 1 recorded for B3 docs; 2 the cross-origin deduplication outcome is recorded in TASK at implementation with a case (verification plan). |

## Changes from r2

| Finding | r3 answer |
| --- | --- |
| R2-F1 generic-path room lock vs cancel-and-archive | D2.4: the check takes **no** lock of its own. The final path already holds the room row `FOR SHARE` through its existing authority check, so roster removal serializes there; the generic path is a plain read. Competing case (b) is the final path only. |
| R2-F2 offsets not stored | D2.1: the replay compares the stored facts the ingest keeps, after normalising the request with the ingest's own functions; mentions compare as the stored `mention` addressees in order; offsets are not compared (not stored, not rendered from storage, no effect beyond the addressees). |
| R2-F3 validator and plan shapes | D2.3: one plan shape — a `RoomReplyEmail` route always plans its one delivery; D2.4 is the only eligibility site (cancels before the provider). `channel_reply_publish_plan::{route, matches}` extended with that exact shape. |
| R2-S1 | 1 taken (refusal keyed on the sender target being a room), 2 wording corrected, 3 added to failure modes, 4 recorded as not exercised, 5 and 6 added to the plan. |

## Changes from r1

| Finding | r2 answer |
| --- | --- |
| F1 live state in a frozen route | D2.3: the route is decided from immutable facts only; requester eligibility is a separate check at planning (no delivery if not eligible, the room entry still lands) and at delivery (D2.4). Release evaluation for the room entry is unchanged (in-room = internal). |
| F2 missed path, lock order | D2.4: one check at the single exit of `workflow_delivery_admission_on`, covering final replies, questions and tool/step replies; stated lock order (room row `FOR SHARE` after the run, no roster lock); "admitted before removal" wording; competing tests specified. |
| F3 `message.send` user, foreign source | D2.3: the source must be the run's own room-turn message; D2.5: `message.send` to a `user` destination from a room run is refused. |
| F4 product posts | D2.3 condition 1 is server-forced: room composer, `/ui/compose`, `/ui/reply` and the JSON API run room posts `in_app_only` whatever the form says; only inbound email runs `deliver`. |
| F5 inbound refusals | D2.2: `Unauthorized` stays silent (no bounce); `RoomNotAlone` is decided after authorization over authorized candidates; covered address forms listed; `BounceInfo` gains a cause; standing widened for person principals only (agent relays unchanged); owner handled by the same participate rule. |
| F6 idempotency | D2.1: key lookup and full comparison happen before preflight and again after a concurrent redelivery; SHA-256-derived key with a distinct Message-ID prefix; competing and negative cases; C006 stays p06. |
| F7 From name | D2.3: SMTP keeps lettre's typed `Mailbox`; the Resend builder renders the display name as an RFC 5322 quoted-string instead of dropping it; hostile-name tests on both. |
| F8 verification | Verification plan rewritten with the listed cases. |
| S1 | 1 taken in spirit (one eligibility rule for planning and delivery, the release evaluator's verified-bound-identity rule), 2 recorded, 3 taken, 4 taken, 5 taken. |

## 05B clause map

| 05B clause | Decision |
| --- | --- |
| 1 API: kind, roster, addressed messages, pause; bounds and idempotency; generic endpoints; `_help` | D2.1, D2.6 |
| 2 inbound: binding/namespace, SMTP and webhooks, same rules, forged From, `@agent` = member | D2.2 |
| 2 outbound: reply identifiers, actual author, room address as sender | D2.3 |
| 3 readership not fanout; recipients rechecked at delivery (C004 item 4) | D2.3, D2.4 |
| 4 relay, `channel.call`, `message.send`, quiet | D2.5 |
| C003 item 3 email half, item 6 | D2.3 (question by email, answer correlates), D2.2 (standing) |

## D2.1 JSON API for rooms (05B.1)

One use-case path per operation; the JSON routes are thin adapters over the same `ChannelUseCases` /
`ThreadUseCases` methods the `/ui/rooms` routes call, so authority and refusals are identical (not-found for
anything the caller may not see, including another company's ids and sibling ids under the wrong room).

- `GET /api/companies/{c}/rooms` → `list_room_rows`: `{room, managed, readable, members}`; managed-but-unreadable
  rows carry configuration only, as the page.
- `POST /api/companies/{c}/rooms` → `create_room`: `{name, slug?, description?, department_id, members:
  [principal]}`; `members` at most `MAX_ROOM_MEMBERS` (64). 201 with the room.
- `GET|POST /api/companies/{c}/rooms/{id}/members`, `DELETE /api/companies/{c}/rooms/{id}/members/{principal}` →
  `room_members` / `change_room_roster(Add|Remove)`.
- `POST /api/companies/{c}/rooms/{id}/threads/{thread}/pause|resume` → `pause_room_thread` / `resume_room_thread`.
- `GET /api/companies/{c}/rooms/{id}/threads/{thread}/discussions?limit=` (1–50, default 20) →
  `room_discussions(.., limit)`.
- `POST /api/companies/{c}/rooms/{id}/messages` — `{thread_id?, subject?, text_body, mentions: [{start, end,
  principal}], reply_to_message_id?}`, header `Idempotency-Key` required. Through `ingest_canonical` with
  `TrustedApplication` and delivery `in_app_only` (D2.3 condition 1), mentions as byte offsets of `text_body` as
  received (D1.6). First acceptance answers 201 `{message_id, thread_id}`; a replay answers 200 with the same body.
  - Bounds: request body ≤ 256 KiB (`DefaultBodyLimit`, 413), `text_body` 1–65,536 bytes, `mentions` ≤ 16, subject
    ≤ 998 bytes, key 1–128 visible ASCII (400). No HTTP rate limit exists in the product; this route is bounded by
    the same per-thread turn limit and addressee bound as the composer (recorded for p06 documentation).
  - Key: the application message's RFC Message-ID becomes deterministic,
    `<api.{hex(sha256(company ‖ room ‖ user ‖ key))[0..32]}@{host}>` (SHA-256 via the existing `sha2` dependency; the
    `api.` prefix keeps it apart from the product's own `Uuid::new_v4()` ids; a received Message-ID is
    sender-chosen, so the step (2) lookup matches only application-origin messages posted by this caller into this
    room, and an inbound email carrying the same Message-ID is never answered as a replay; if the ingest's own
    external-key deduplication would merge the two across origins, implementation scopes it by origin and records it), set through a new
    `CanonicalMessageIngress::idempotency` field in place of the `Uuid::new_v4()` in `canonical_email_headers`.
  - Order: (1) authenticate and authorize the caller for the room (participate) — a non-member or removed member gets
    404 before the key is looked at; (2) look up the key's stored message in this room; if found, normalise the request
    with the ingest's own functions (text sanitising, default subject, reply-target resolution — a parent not in the
    thread is dropped as the ingest drops it) and compare with what the ingest stored: thread (an absent `thread_id`
    matches the thread the first request created), stored subject, stored clean text, the stored `mention` addressees
    of `room_message_addressees` in position order (principal only), and the stored reply target — equal → 200
    stored ids, different → 409 ("This key was used for a different message."). Offsets are not compared: they are
    not stored, the pane does not render from them, and two requests with equal text and equal mentioned principals in
    order have the same effect; preflight (mention roster validation, turn limit) is not run for
    a replay; (3) otherwise preflight and ingest. If the ingest reports a redelivery of the external key (a concurrent
    request with the same key won), the same comparison runs against the stored message and answers 200 or 409; the
    redelivery's rebuilt thread is never returned without that comparison.
  - 09R-C006 (identical consecutive posts collapsing) stays with p06; B2's tests use distinct bodies for distinct keys
    and assert 201-then-200, which a collapse cannot produce.
- Generic channel endpoints: `create_channel_json` creates desks only. `update_channel_json` on a room: omitted
  `add_3rd_party` means `false` for a room; everything else stays refused by `check_room_settings` and the schema.
  `GET .../channels/{id}/threads` on a room requires reading the room.
- No JSON read of thread messages (recorded for p06 documentation).

## D2.2 Inbound email into rooms (05B.2, C003 item 6)

- Same binding and namespace: a room's address is its channel email binding.
- Standing: `authorize_thread_injection` (`ingest/routing.rs:719-755`) accepts a room candidate when the sender's
  principal is a **person** that `participant_access` authorized for the room with `participate` (roster membership,
  or whatever that rule already admits for the company owner). Agent principals and relays keep today's behaviour.
  Removed members and non-members are refused at the verdict as `Unauthorized`, which, as today, sends **no bounce**
  (`ingest/policy.rs:104-110`): an outsider learns nothing about the address.
- Mixed destinations: decided **after** authorization, over the authorized candidates only. If the authorized set
  contains a room and any other destination — another room, a desk, a direct person/agent address, any plus-tag form
  resolving to one of them, in To or Cc — the whole message is refused, `IngestRejection::RoomNotAlone(Box<BounceInfo>)`
  with a bounce (SMTP: 550 at the session). An unauthorized room candidate is simply not a candidate (the rest proceeds
  exactly as today), so the refusal never tells a non-member that an address is a room. Reason: quoting is stripped
  once against the first channel's thread (`prepare_channels`, `routing.rs:553-616`), and one canonical message must
  not be both a room entry and desk mail.
- `TooManyAddressees` gains `Box<BounceInfo>`: Resend and SendGrid send a bounce (today a silent drop); SMTP keeps 550.
- `BounceInfo` gains `cause: Option<BounceCause>` (`RoomNotAlone`, `TooManyAddressees`); `bounce_cause`
  (`thread/notices.rs:294-318`) returns "a room takes mail addressed to it alone" / "a room message can address at
  most 16 members" for them, and today's sentences otherwise.
- Unchanged and asserted: DMARC pass required for external transport (`guard_ingress`); neither a display name nor an
  unaligned From header naming a member's address becomes that member; textual `@handle` resolves against the
  roster only; quoted history is not addressing; In-Reply-To maps to the parent for the implicit reply addressee.

## D2.3 Outbound: room email follows the turn (05B.2/05B.3, C003 item 3 email half)

- **Route (immutable facts only).** `reply_target_on` (`persistence/workflow/message.rs:562-643`) returns
  `RouteTarget::RoomReplyEmail { source, thread, target, sender: room inbox, recipient, requester, in_reply_to,
  references, relay }` for a room when all hold, and `ReplyInternal { conversation: true }` otherwise:
  1. `run.delivery_policy == deliver`. Server-forced: every product path that posts into a room (room composer,
     `/ui/compose`, `/ui/reply`, the JSON API) runs `in_app_only` regardless of a submitted `deliver` value
     (`routes/ui.rs:247-249`, `:1111`, `:1278`); only inbound email runs `deliver`. The room composer forms drop the
     toggle.
  2. the source is **this run's room-turn message** (`room_turns.run_id = run AND room_turns.message_id = source`);
     a tool or step reply naming any other message in the thread, and every agent continuation (its turn's message is
     an agent's), is internal.
  3. the source is inbound email (`direction='inbound'`, `audience='external_conversation'`, RFC Message-ID, email
     sender identity) whose sender principal is a person (`requester`).
  None of these change after the run starts (the room inbox address is the binding, as `ReplyEmail`'s sender, with
  the same refusal on change). The frozen route therefore stays equal through approval waits; a requester's level,
  email or roster change never refuses the publication. `project_on` maps the variant to an address-less recipient,
  so release evaluation of the room entry is today's in-room internal clearance (`knowledge_message.sql`).
- **Eligibility (live, one rule).** `room_email_recipient_on(tx, company, room, delivery-or-plan facts)` decides
  whether the requester may receive this copy now: `participant_access` with `participate` for the room (the
  standing rule), an email identity verified and bound to the account whose subject equals the recipient address
  (the release evaluator's `email` receiver rule, `knowledge_message.sql:67-77`), and a reader level that may read
  the message's `access_level`. Applied at delivery only (D2.4); planning does not read it, so the
  frozen artifact has one valid shape.
- **Planning.** `MessageRoute::of` (`message_planner.rs:208-285`) maps `RoomReplyEmail` like `ReplyEmail` (received
  threading, relay continued, `RouteCheck::Source`, purpose `WorkflowReply`) and the planner always adds exactly one
  delivery: From the room address, To the recipient only, no Cc, `In-Reply-To`/`References` from the source. The
  stored message is the room conversation entry (entry kind `Conversation`, the room's structured recipients) with
  audience `external_conversation` and the email correlation (RFC Message-ID recorded in `external_messages` under the
  room's email binding at plan time) — `message_deliveries` requires an `external_conversation` message
  (`message_deliveries_message_audience_check`). Room reads do not key on audience (no audience predicate in the room
  timeline, turns or reads); if implementation finds a room reader or the internal-note link that does, it stops and
  reopens this gate.
- **Publication validator.** `channel_reply_publish_plan::route` (`:92-125`) maps `RoomReplyEmail` to `FinalRoute {
  recipient: Some(recipient), conversation: true, target: sender.target }`, and `matches` (`:36-90`) accepts for it
  exactly the external shape it accepts for `ReplyEmail` today (entry `Conversation`, one email delivery to the route
  recipient, `WorkflowReply`, email correlation, `external_conversation`) plus the room entry's structured recipients.
  `_ => None` stays for every other shape. The question publication's plan check gets the same variant arm.
- **From name.** "{author label} ({room name})". SMTP builds it through lettre's typed `Mailbox` (unchanged). The
  Resend builder (`resend_api/transport.rs:156-162`) renders every display name as an RFC 5322 quoted-string —
  backslash and double quote escaped, CR/LF and other controls removed, empty → no name — instead of dropping names
  that carry a quote or angle bracket (affects desk names too: more are kept, none can change the address).
- **Questions.** `message.ask` reaches the same `reply_target_on`; on an emailed turn the question is emailed the same
  way and its Message-ID mapped. The requester's email answer (`In-Reply-To` the question) maps through `direct_parent`
  to the question and becomes the intent's `reply_to` (`commit.rs:105`), the wait's explicit target: the wait resumes,
  no second turn is admitted.
- **Never:** roster fanout, thread-party fanout, Cc of members, addresses found in bodies, email for a mention or a
  roster add. The requester's address is a delivery fact only; the room view's participants do not show it as `To`.

## D2.4 Delivery-time recipient recheck (05B.3, C004 item 4)

- **The only eligibility site.** `workflow_delivery_admission_on` (`message_receipts.rs:440-530`) is restructured so that both
  its exits — the early return from `channel_reply_delivery::admission_on` (final replies) and the generic path
  (questions, tool/step `message.reply`) — pass through `room_email_refusal_on(db, delivery)` when the admission is
  `Proceed`. For a delivery whose message sits in a room thread it resolves the recipient from the delivery's single
  To address (more than one recipient or any Cc → refused) and applies `room_email_recipient_on`; failure →
  `Refuse(RecipientRevoked)`, cancelled in `begin_part` before any provider call (`cancel_held_delivery_on`); the
  room entry stays.
- **Locks.** The check takes no lock of its own; it reads roster, principal, identity and membership rows in the
  part's transaction. On the final path the existing authority check (`authorize_association` →
  `management.rs:78` / `association.rs:115`) already holds the room row `FOR SHARE`, and roster removal
  (`change_room_roster`: owner prelock → principal → settings gate → room row `FOR UPDATE` → delete, no run or delivery
  lock) therefore serializes with it on that row. The generic path (questions, tool/step replies, whose runs are live)
  adds no channel lock, so it gains no order against cancel-and-archive (`department/archive.rs:116-220`: channel rows
  then runs `FOR UPDATE`); its read sees every removal committed before it. `begin_part` commits before the provider
  call on both paths, so the lock would add nothing observable there.
- **Meaning.** A part whose `begin_part` committed before the removal committed is *admitted before removal* and may
  still be sent; removal does not recall a part already sending. A removal that committed first refuses the part.

## D2.5 Relay, `channel.call`, `message.send`, quiet (05B.4)

- `channel.call` to a room: refusal after the `writable` gate in `decide_target`
  (`application/workflow/channel_call.rs:445-462`), `DeniedCode::Room`, code `channel_call.room_target`, fed by
  `DeskFacts.room` from `desk_state_on`; a caller who may not write gets `target_unavailable`.
- `message.send` to a `user` destination whose sending target (the run's sender channel) is a room: refused at planning,
  `message.room_user_destination` ("A room's agents answer in the room; email follows the turn."). Other
  destinations unchanged.
- Relay into a room, `message.send` to a room, quiet: unchanged and asserted (relays never open turns, cycles are
  `LoopCycle`; send is a non-admitting note; quiet suppresses agent turns only).

## D2.6 `_help` directory by kind (05B.1)

- `AddressDirectoryEntry` gains `kind`; `format_help_email_body` lists "Desks", "Rooms", "Direct" under headings,
  kind-worded copy, a desk example address, and one line "A room takes mail addressed to it alone." Rooms appear only
  for senders the roster authorizes. Bounces that render the directory use the same headings.

## Carried from B1 (optional items, own phase)

- `routes/ui.rs:1121`, `:1291` fallback worded by kind on room panes; `loadMore` clears `loading` when its answer is
  dropped; a deletion test with `responds_to_message_id` filled. Not taken: panel open state across updates.

## D2.7 Schema guards for `room_reply_email` (init migration, edited in place)

`RouteTarget` serialises with a snake-case `kind`, so the variant is `room_reply_email`. In
`migrations/20260817000000_init_schema.sql`:

1. `channel_reply_proposals.route_snapshot` CHECK (`:13331-13333`): the kind set becomes `('reply_email',
   'reply_internal', 'room_reply_email')`.
2. `require_channel_reply_proposal_links` (`:13648-13658`) gains a third arm: kind `room_reply_email` **and** the
   context channel is a room **and** `delivery_policy = 'deliver'` **and** the sender target is the context target
   with a primary alias whose slug is the sender slug (the `reply_email` arm's alias rule) **and** a room turn of this
   run has `message_id` equal to the route source (D2.3 condition 2). The `reply_email` arm keeps `NOT EXISTS (room)`,
   so a room still refuses `reply_email`; the new arm's `EXISTS (room)` makes a desk refuse `room_reply_email`. The
   comment becomes "A room reply is an email only for the emailed turn's requester (09R-P05-D2 D2.3; replaces
   09R-P03-D1 r6 G1, S2 for emailed turns)."
3. `channel_reply_publication_matches` (`:13714-13750`): the delivery arm accepts kind `reply_email` or
   `room_reply_email` with the same delivery facts (pending, unattempted, email, `workflow_reply`, external
   destination = route recipient, prepared parts) and `message.audience = 'external_conversation'`; entry kind stays
   `conversation` for both (the `note` case remains `reply_internal` with `conversation` false). The no-delivery arm
   is unchanged, so a `room_reply_email` proposal published without its delivery is refused at commit (it is chosen
   only under `deliver`, so it has no `in_app_only` shape).

Only final replies are guarded this way; the explicit-message path (questions, tool/step replies) has no such guard
and is covered by D2.3/D2.4. This replaces a p03 gate guarantee, so B2 publishes a coordination line (p03's records
are not edited). The databases are reset after the migration edit (no backfill); sqlx offline metadata is
regenerated if a checked query changes (`cargo sqlx prepare --check -- --lib`).

## Failure modes

- Requester removed, unverified, unbound or lowered: before planning → no delivery; between plan and send →
  `RecipientRevoked`, no provider call; after admission → may be sent (admitted before removal).
- Any of these during an approval wait → the reply is still published in the room (the delivery is cancelled at
  `begin_part`).
- Room address/binding changed during an approval wait → the publication is refused `SourceUnavailable`, as a desk's
  `ReplyEmail` is today; this refusal is new for room replies (r1–r2 rooms were internal only) and is accepted because
  the frozen sender would otherwise send from an address the room no longer has.
- Mixed authorized destinations with a room → whole message refused with a bounce (SMTP 550); unauthorized sender →
  silent refusal as today.
- API: replay → 200 same ids; different body → 409; removed member → 404; concurrent same key → one message.
- `channel.call` at a room → `channel_call.room_target` / `target_unavailable`; `message.send` user from a room run →
  `message.room_user_destination`.

## Affected contracts

`RouteTarget` (new variant; every match incl. `project_on`, publish authority, planner), `MessagePlanner::plan`,
`workflow_delivery_admission_on` (single exit), `IngestRejection` (two variants with bounces; Resend `ignore_reason`,
SendGrid route, SMTP mapping), `BounceInfo`/`bounce_cause`, `CanonicalMessageIngress` (idempotency, delivery mode
forced for rooms), `authorize_thread_injection`, Resend display-name rendering (all senders), `AddressDirectoryEntry`,
`DeniedCode`/`DeskFacts`, the init migration's
`channel_reply_proposals` CHECK, `require_channel_reply_proposal_links`, `channel_reply_publication_matches` (D2.7),
message planning refusal for `user` from rooms, `update_channel_json` defaults, room
composer forms.

## Verification plan (focused; full gate at p06)

`room_transport_` (DB-backed, fake providers, recording delivery provider). Fixture: a room with three person members
with verified bound emails plus an agent, a thread that already has email parties, so fanout would be visible.
- SMTP (`SmtpServer::for_test` + `LocalEmailDns`): member mail accepted, `@handle` addressing, quoted history ignored;
  non-member refused (550 unauthorized path, no bounce row); display-name forgery, an unaligned From of a member's
  address, and an agent's address as From refused; quiet admits no turn; room+desk, two rooms, room+direct → 550; 17 mentions → 550.
- Resend signed webhook (`FakeResendApi`): accepted; same event twice → one message; mixed destinations and too many
  addressees → one bounce each with the cause sentence; a non-member's room+desk → desk accepted, no bounce, no room
  entry; a member not yet party replies into an existing thread → accepted; a removed member → refused, no bounce; a DMARC-failing From of a member's address → refused.
- SendGrid: through the inbound route with the existing signing/auth fixture: mixed destinations and too many
  addressees each queue a bounce.
- Outbound: an emailed request's agent reply whose body contains an email address and a member's `@handle` →
  exactly one delivery, To the requester only, no Cc, From the room
  address with name "{author} ({room})", `In-Reply-To` the request, Message-ID mapped; a product post with a crafted
  `deliver=on` → none; an agent continuation → none; a tool reply naming another member's emailed message → none;
  `message.send` to a user from a room run → refused; a mention alone and a roster add → no email; the room pane does
  not show the requester as `To`; the requester's plain email reply to the agent's emailed reply → one new turn
  addressed to that agent, answered by email again.
- Questions: an emailed turn's question is emailed; the requester's email answer resumes the wait with no second turn.
- Eligibility: requester not cleared at planning → entry plus one delivery, cancelled `RecipientRevoked` at
  `begin_part`, zero provider calls; removal, level drop, identity unverified or
  unbound between plan and send → `RecipientRevoked`, zero provider calls; a level drop during an approval wait →
  reply published, no email.
- Competing (real `change_room_roster(Remove)` vs `begin_part`): (a) removal committed first → `RecipientRevoked`,
  zero provider calls; (b) final path only: admission held in an open transaction (the existing authority check holding
  the room row `FOR SHARE`) while the real removal is spawned → the removal is observed waiting on a lock (`pg_stat_activity.wait_event_type='Lock'`), the
  admission commits `Proceed`, then removal completes; (c) 20 concurrent races → every outcome is `Proceed` or
  `RecipientRevoked`, no `40P01`, provider calls equal the `Proceed` count. Tool-reply and question deliveries each
  get cases (a) and (c); plus a generic-path delivery racing cancel-and-archive of the room's unit → no `40P01`.
- Hostile From names (both transports, parsed back): `A, B`, `"x" <evil@example.com>`, `(c)`, backslash, CRLF,
  non-ASCII → the parsed address is always the room address. Real Resend acceptance of a quoted display name is not
  exercised (fake provider only); recorded as such.
- Schema (D2.7), by direct inserts in a DB test as the existing guard tests do: a desk proposal with
  `room_reply_email` refused; a room proposal with `reply_email` refused; a `room_reply_email` proposal whose source
  is not the run's turn message refused; a `room_reply_email` publication without its delivery refused at commit; the
  accepted shape commits.
- API key across origins: an inbound email carrying the `api.` Message-ID of an earlier API post is not answered as
  a replay and not merged into it; the outcome is recorded in TASK.
- Publication validator: `matches` accepts the one `RoomReplyEmail` shape and refuses it with no delivery, two
  deliveries, a Cc, or internal audience.
- API (`room_api_`): every route through the router with owner, member, manager-not-reader, outsider, another
  company; sibling ids (thread of another room, `reply_to` from another thread, discussion of another thread, member
  of another company) → 404/400; replay 201→200 same ids, one stored message; different thread/text/mentions/reply_to
  → 409; removed-member replay → 404; replay with a now-invalid mention or a full turn limit still → 200; two
  concurrent same-key same-body → one message, both same ids; concurrent same-key different bodies → one 201, one
  409; bounds (65 members, 17 mentions, oversize body, empty/129-byte key) 400/413; room PUT without
  `add_3rd_party` succeeds and cannot open the room; JSON create makes desks only; API posts are `in_app_only`.
- `_help` lists Desks/Rooms/Direct, a room only for its members, the room line; bounce directory headings;
  `channel.call` → `channel_call.room_target`; relay cycle through a room `LoopCycle`; `message.send` to a room
  admits nothing.
- Carried B1 items with their tests; regression families `room_`, `channel_call`, `relay`, `smtp`, `resend`,
  `sendgrid`, `help`, `bounce`, `delivery`, `message_ingress`, `knowledge_message`, `channel_reply`, `ui_direct`,
  `adapters::http::routes`.
