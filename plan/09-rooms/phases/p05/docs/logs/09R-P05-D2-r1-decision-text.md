# Gate 09R-P05-D2 r1 — B2 (05B existing transports and API) decisions

Base: p05 B1 accepted at `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` (coordination r24).
Sources: `plan/09-rooms/05-ui-transport-and-docs.md` 05B; `logs/investigation-transport.md`; the code survey summarised
under each decision (file:line as of that artifact). User decisions (TASK "B2 — user decisions"): room email
**follows the turn**; **room members may reply by email** into any thread of their room.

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
`ThreadUseCases` methods the `/ui/rooms` routes call, so authority and refusals are identical.

- `GET /api/companies/{c}/rooms` → `list_room_rows`: `{room: Channel, managed, readable, members}` (rooms the caller
  may read or whose unit they manage; managed-but-unreadable rows carry configuration only, as the page).
- `POST /api/companies/{c}/rooms` → `create_room`: `{name, slug?, description?, department_id, members: [principal]}`;
  `members` at most `MAX_ROOM_MEMBERS` (64), duplicates collapsed by the use case. 201 with the room.
- `GET|POST /api/companies/{c}/rooms/{id}/members` (`room_members` / `change_room_roster(Add)`), `DELETE
  /api/companies/{c}/rooms/{id}/members/{principal}` (`Remove`).
- `POST /api/companies/{c}/rooms/{id}/threads/{thread}/pause|resume` → `pause_room_thread` / `resume_room_thread`.
- `GET /api/companies/{c}/rooms/{id}/threads/{thread}/discussions?limit=` (1–50, default 20) →
  `ChannelUseCases::room_discussions(.., limit)` (the C004 inspection read, open first).
- `POST /api/companies/{c}/rooms/{id}/messages` — the addressed-message operation: `{thread_id?, subject?,
  text_body, mentions: [{start, end, principal}], reply_to_message_id?}`, header `Idempotency-Key` required.
  Through `ingest_canonical` with `TrustedApplication`, exactly as `/ui/compose` / `/ui/reply` (mentions are byte
  offsets of `text_body` as received, as D1.6). Response 201 `{message_id, thread_id}`; a refusal answers 400/404
  with the refusal text.
  - Bounds at the boundary: request body ≤ 256 KiB (`DefaultBodyLimit` on these routes), `text_body` 1–65,536
    bytes, `mentions` ≤ 16 entries (the addressee bound), subject ≤ 998 bytes, key 1–128 visible ASCII.
  - Idempotency: the application message key becomes deterministic — UUIDv5 over `(company, room, caller user,
    key)` instead of `Uuid::new_v4()` in `canonical_email_headers` (`ingest/canonical.rs:162-165`) via a new
    `CanonicalMessageIngress::idempotency` field. A retry with the same key reaches the existing external-key
    deduplication and answers with the stored message (200, same ids). Authority is checked before the key is
    looked at and again at commit (the ingest's roster recheck), so a removed member replaying a key gets 404,
    not the stored message. A retry whose body differs from the stored one answers 409 ("This key was used for a
    different message."), comparing the stored clean text and mentions.
- Generic channel endpoints: `create_channel_json` keeps creating desks only (no kind input; rooms only via
  `/rooms`). `update_channel_json` on a room: an omitted `add_3rd_party` means `false` for a room (today it
  defaults to `true` and the room check refuses every PUT that omits it); everything else stays refused by
  `check_room_settings` and the schema (no allowlist, no public intake, no third parties, unit fixed).
  `GET .../channels/{id}/threads` on a room requires reading the room (a manager who cannot read gets 404, the D1.1
  configuration-only rule).
- No JSON read of thread messages is added: the view types are not serializable and no 05B clause needs one;
  recorded for p06 documentation.

## D2.2 Inbound email into rooms (05B.2, C003 item 6)

- Same binding and namespace: a room's address is its channel email binding (unchanged since p01).
- Standing (user decision): `authorize_thread_injection` (`ingest/routing.rs:719-755`) accepts a room candidate:
  a room candidate only exists after `participant_access` authorized the sender through the roster (rooms have no
  thread-party fallback, `routing.rs:395-401`), so roster membership with `participate` is the standing. Removed
  members and non-members stay refused at the verdict (`Unauthorized`), with today's bounce.
- Mixed destinations: an email addressed to a room together with any other inbox (To/Cc) is refused whole with a
  bounce, `IngestRejection::RoomNotAlone(Box<BounceInfo>)` ("A room takes mail addressed to it alone."). Reason:
  quoting is stripped once against the first channel's thread (`prepare_channels`, `routing.rs:553-616`), so a
  room second in line would read quoted history as fresh mentions; and one canonical message filed in a room and a
  desk would mix a room conversation entry with desk mail.
- `TooManyAddressees` gets a bounce on every transport: it carries `Box<BounceInfo>` and `bounce()` returns it, so
  Resend and SendGrid send the sender a bounce (today a silent drop) while SMTP keeps its 550 at the session (no
  bounce mail there, as other SMTP-time refusals). Copy: "A room message can address at most 16 members."
- Unchanged and asserted: DMARC pass required for external transport (`guard_ingress`); a display name or forged
  From never becomes a person or agent principal (an unknown address is an external observed principal, which the
  roster refuses); textual `@handle` resolves against the roster only (`address_human_message`), never to the
  member's direct inbox; quoted history is not addressing; In-Reply-To maps to the parent for the implicit reply
  addressee.

## D2.3 Outbound: room email follows the turn (05B.2/05B.3, C003 item 3 email half)

- Decision point: `reply_target_on` (`persistence/workflow/message.rs:562-643`). For a room it returns a new
  `RouteTarget::RoomReplyEmail { source, thread, target, sender: room inbox, recipient, recipient_principal,
  in_reply_to, references, relay }` when **all** hold, and `ReplyInternal { conversation: true }` otherwise:
  1. `run.delivery_policy == deliver` (email ingress always asks for delivery; the product composer's toggle is
     removed from room forms, since a product post is never emailed);
  2. the source message is inbound email (`direction='inbound'`, an RFC Message-ID and an email sender identity);
  3. the source author principal is a person on the room's roster now, whose email identity is verified and bound
     to their account (the knowledge release rule, `knowledge_message.sql:67-77`), at a level that may read the
     reply's content level.
  Agent-to-agent continuations (source = an agent message) and product posts therefore never send email: the email
  follows the human's emailed request only.
- Planning (`plan_room_email`, beside `plan_email`): the stored message is the same room conversation entry as
  today (entry kind conversation, structured recipients, in-room release), additionally carrying the email
  correlation (`MessageCorrelation::Email`, RFC Message-ID recorded in `external_messages` under the room's email
  binding at plan time, `thread/message.rs:701-770`) and exactly one delivery: From the room address, From name
  "<actual author label> (<room name>)", To the requester only, no Cc, `In-Reply-To`/`References` from the source,
  purpose `WorkflowReply`.
- Questions: `message.ask` reaches the same `reply_target_on`, so an agent's question on an emailed turn is emailed
  the same way, and its Message-ID is mapped. The requester's email answer (`In-Reply-To` the question) maps through
  `direct_parent` to the question message and becomes the intent's `reply_to` (`commit.rs:105`), which is the
  explicit target the room wait correlates on (C003 item 3): the wait resumes, no second turn is admitted.
- Never: roster fanout, thread-party fanout, Cc of members, addresses found in bodies.

## D2.4 Delivery-time recipient recheck (05B.3, C004 item 4)

- One check, `room_email_refusal_on(tx, delivery)`, used by both admission points the delivery worker passes in
  `begin_part` (`delivery/queue.rs:195-272`) under the part's transaction: `channel_reply_delivery::admission_on`
  (final replies; it returns first, `message_receipts.rs:444-456`) and `questions::delivery_refusal_on` (questions).
  For a delivery whose destination thread is in a room it refuses with `DeliveryCancellationReason::RecipientRevoked`
  unless the recipient principal is still on the roster with `participate`, its identity still verified and bound,
  and its live level may read the message's `access_level`. Refused deliveries are cancelled before any provider
  call (`cancel_held_delivery_on`); the room entry stays.
- Concurrency: the check reads the roster row `FOR KEY SHARE` inside the part's transaction, so a competing removal
  either commits first (refused) or waits (sent before removal). Competing test in both orders.

## D2.5 Relay, `channel.call`, `message.send`, quiet (05B.4)

- `channel.call` to a room: an explicit refusal after the `writable` gate in `decide_target`
  (`application/workflow/channel_call.rs:445-462`), new `DeniedCode::Room`, code `channel_call.room_target`
  ("A room is not a desk: channel.call targets a desk's responder."), fed by a `DeskFacts.room` flag from
  `desk_state_on` (`channel_call_target.rs:426-466`). A caller who may not write to the room still gets
  `target_unavailable` (no existence leak). Today a roster agent gets `no_responder`, others `target_unavailable`.
- Relay into a room: unchanged and asserted — relays never open turns (`room_enqueue_turns` needs `origin='human'`),
  trace/loop checks unchanged (a cycle through a room is `LoopCycle`).
- `message.send` to a room: unchanged and asserted — non-admitting note (`plan_channel`, no intent).
- Quiet (suffix/header/prefix): unchanged and asserted — `admissible=false` suppresses agent turns on a room; the
  message is a note; people's addressing and mention notifications are kept (05B.4 names agent admission only).

## D2.6 `_help` directory by kind (05B.1)

- `AddressDirectoryEntry` gains `kind` (desk, room, direct); `format_help_email_body` lists "Desks", "Rooms" and
  "Direct" under their own headings, "participant of any desk" becomes kind-worded, and the example address is
  taken from a desk. Rooms appear only for senders the roster authorizes (`participant_access`, unchanged).

## Carried from B1 (optional items, own phase)

- `routes/ui.rs:1121`, `:1291`: the fallback "The desk rejected this message." is worded by kind on room panes.
- `ROOM_COMPOSER_SCRIPT` `loadMore`: `loading` cleared when its answer is dropped.
- A deletion test with `responds_to_message_id` filled (the sibling FK's message deletion case).
- Not taken: the discussions panel's open state (still no fixture with an open discussion on a stream frame).

## Failure modes

- Room member removed or lowered between plan and send → delivery cancelled `RecipientRevoked`, no provider call.
- Requester's email identity unbound/unverified → no email planned (internal entry only); same at delivery.
- Mixed To/Cc with a room → whole message refused with a bounce (SMTP: 550).
- API retry with the same key → same message; different body → 409; removed member replay → 404.
- `channel.call` at a room → `channel_call.room_target` (writable caller) or `target_unavailable`.

## Affected contracts

`RouteTarget` (new variant; every match), `MessagePlanner::plan`, `workflow_delivery_admission_on` callers,
`IngestRejection` (two variants with bounces; every match incl. Resend `ignore_reason`, SendGrid, SMTP mapping,
`bounce_cause`), `CanonicalMessageIngress` (idempotency), `AddressDirectoryEntry`, `DeniedCode`/`DeskFacts`,
`update_channel_json` defaults, room composer forms (no delivery toggle).

## Verification plan (focused; full gate at p06)

`room_transport_` (DB-backed, fake providers; an internal-only relay test is not sufficient):
- SMTP (`SmtpServer::for_test` + `LocalEmailDns`): a member's mail accepted with `@handle` addressing and quoted
  history ignored; a non-member and a forged display name refused; quiet mail admits no turn; room+desk mixed → 550;
  more than 16 mentions → 550.
- Resend signed webhook (`FakeResendApi`, Svix): accepted; the same event delivered twice stores one message;
  `TooManyAddressees` and mixed destinations send a bounce; standing: a member not yet party replies by email into a
  thread → accepted; a removed member → refused with bounce.
- SendGrid: the same two bounces at the route (signature fixture) or decoder level, whichever the existing tests
  reach (no DB e2e for SendGrid exists).
- Outbound (recording delivery provider): an emailed request's agent reply is one delivery To the requester only,
  From the room address and the author's label, `In-Reply-To` the request; a product-posted request and an agent
  continuation send none; a question on an emailed turn is emailed and the requester's email answer resumes the wait
  with no second turn (C003 item 3); removal or level drop between plan and send cancels with `RecipientRevoked` and
  no provider call; competing removal vs `begin_part` in both orders.
- API (`room_api_`): every route through the router with owner, member, manager-not-reader, outsider and another
  company; idempotent replay (same ids, one stored message), different body 409, removed-member replay 404; bounds
  (65 members, 17 mentions, oversize body) 400/413; room PUT without `add_3rd_party` succeeds and cannot open the
  room; JSON create makes desks only.
- `_help` lists Desks/Rooms/Direct by kind, a room only for its members; `channel.call` → `channel_call.room_target`;
  relay cycle through a room `LoopCycle`; `message.send` to a room admits nothing.
- Carried B1 items with their tests; regression families `room_`, `channel_call`, `relay`, `smtp`, `resend`,
  `sendgrid`, `help`, `delivery`, `message_ingress`, `ui_direct`, `adapters::http::routes`.
