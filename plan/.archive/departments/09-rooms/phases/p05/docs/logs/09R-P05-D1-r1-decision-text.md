# Gate 09R-P05-D1 r1 — B1 (05A lists, settings and conversation) decisions

> **No backward compatibility.** The init migration is edited in place and the database reset.

Requirements: `plan/09-rooms/05-ui-transport-and-docs.md` 05A items 1–5 and its focused checks; notices 09R-C003 r3
item 3 (composer half), 09R-C004 r1 items 1–3, 09R-C005 r1 item 1. Investigation: `logs/investigation-ui.md`.
Base: p04 accepted at `727dabd7…5c58`.

Gated because B1 fixes contracts later work builds on: the read model a room timeline renders from, the room
routes, the live-update triggers (schema), and the composer's mention/reply wire contract.

## D1.1 One channel model, kind-aware surfaces

- `ReadableInbox` keeps `Desk(Channel)` for both kinds (every thread read already targets `AddressTarget::Desk`),
  and gains `is_room()`. No new inbox variant, so no read path forks.
- Mailbox sidebar: three groups, **Desks**, **Rooms**, **Direct** (`mailbox/inbox.rs` `sidebar_items` splits by
  `channel.kind`); empty-state and actions are kind-worded ("New Room").
- Configuration lists: `/ui/channels` lists desks only. New `/ui/rooms` lists rooms the viewer may read or whose
  unit they manage, grouped by owning unit (`grouped_by_department`), with one unit filter whose options include goal
  units (a goal filter selects rooms in that goal's subtree). A managed-but-unreadable room renders configuration
  only (name, address, unit, roster count, archive status): no preview, unread count or message content
  (`read_only_entry` shape).
- Desk-only affordances are hidden for rooms: Simulator, Run locally, the desk edit pane (a room's settings link goes
  to `/ui/rooms/{id}`; the desk `update_channel` route refuses a room with a pointer to room settings). The
  department page's desks card shows rooms in their own "Rooms" list (`DepartmentDesk` gains `kind`).

## D1.2 Room creation and settings routes

- `GET /ui/rooms/new`, `POST /ui/rooms` → `ChannelUseCases::create_room` (existing). Fields: name, address (slug),
  owning unit (the desk `department_fields` managed-unit select), members (checkbox multi-select over
  `principal_choices`, people and agents, with the existing truncation note). Copy states that invited members see
  existing history within their access level and that the owner keeps access.
- `GET /ui/rooms/{id}` settings: name/address/unit (room-safe `update_channel` fields only); roster card (add/remove →
  `change_room_roster`); per-agent **response readiness** (bound and active for rooms, or "cannot answer in rooms",
  from the binding p03 creates); archive status badge. Refusals (`ResourceOutsideUnit`, `RoomStepUnsupported`,
  `UnitArchived`, roster bounds) render as `form_error_banner` configuration errors naming the setting, never a
  connection secret.

## D1.3 Room read model for the timeline (application layer)

- `ThreadMessageView` gains `room: Option<RoomEntryView>`, filled only on room threads, in one batched read over the
  page's message ids (bounded by the history limit):
  - `reply_to: Option<RoomReplyRef { message_id, author_label }>` (the stored reply target);
  - `addressees: Vec<RoomAddresseeView { principal_id, label, kind, via: Mention | Reply }>` from
    `room_message_addressees`;
  - `turns: Vec<RoomTurnView { member_label, state: RoomTurnState, reason }>` for the turns this message started.
- `RoomTurnState` maps the stored facts to the product states: `queued`; `active` with its run running → `Working`;
  `active` with run waiting on a decision → `WaitingForReview`, on input → `WaitingForInput`; `completed` +
  `room.replied` → `Replied`; `completed` + `room.no_reply` → `NoReply`; `refused` / `failed` / `cancelled` /
  `cancelling` with reason. The join is `room_turns.run_id → workflow_runs(state, waiting_reason)`; no run internals,
  prompts or step output are exposed.
- A restricted (redacted) message keeps its `room` facts: addressees and turns are roster facts every room reader
  may see; only body and attachments are redacted, as today.
- `RoomThreadState { paused, paused_by_label, paused_at }` from `room_threads`, and the thread's discussions from
  `ChannelUseCases::room_discussions` (09R-C004 item 1), rendered as a compact "Agent discussions" panel: state, stop
  reason in words, deadline, turns used/left, `allowance_left` labelled as the discussion's remaining allowance with
  the C004 note.

## D1.4 Live updates

- Schema: `room_turns` `AFTER INSERT OR UPDATE OF state` and `room_threads` `AFTER UPDATE OF paused` notify
  `thread_activity` with the same payload shape as `notify_thread_activity` (`target` kind `desk`, the room id), so
  `is_activity_in_thread` wakes the existing stream; no new channel or event type.
- The `activity` SSE event re-renders the strip and carries `hx-swap-oob` fragments for the room parts: each listed
  message's turn chips (`#room-turns-{message_id}`), the pause banner and the discussions panel. Every wake re-reads
  through `readable_inbox` as today, so a removed member's stream ends (live revocation).

## D1.5 Composer wire contract (mentions and replies)

- Server, unchanged contract (09R-C003 item 3): `mentions` = JSON `[{start, end, principal}]`, byte offsets of
  `text_body` exactly as the server receives it (textarea newlines arrive CRLF); `reply_to_message_id` explicit.
- Member directory: `GET /ui/rooms/{id}/members?q=&after=` → HTML fragment of `role="option"` items (kind, label,
  distinct `@handle`), at most 20 per page with a cursor, from a new `ChannelUseCases::room_member_directory`
  (readable room only; roster ∩ current principals, handles as `room_roster_handles` resolves them).
- Client (vanilla JS in `application_javascript()`, `data-*` delegation): a combobox on the room composer textarea
  (`role="combobox"`, `aria-controls`, `aria-expanded`, `aria-autocomplete="list"`, `aria-activedescendant`); typing
  `@` + text opens the listbox; ArrowUp/Down move, Enter/Tab select, Escape closes, focus stays in the textarea. A
  selection inserts `@handle ` and records a span by character index and principal. On every input the spans are
  re-validated: an edit before a span shifts it, an edit inside it drops it. On submit the spans still matching
  `@handle` are converted to UTF-8 byte offsets of the CRLF-normalised text and written to the hidden `mentions`.
- A recipients line under the composer shows exactly who will be addressed: the structured mentions plus the implicit
  reply recipient ("Replying to <author>"); a typed `@token` with no span shows "not addressed (pick from the list)".
  Ordinary posts need no mention. Each room message has a Reply action that sets `reply_to_message_id` and shows the
  target with a cancel control.

## D1.6 Pause and resume

- `ChannelUseCases::set_room_thread_paused(viewer, company, room, thread, paused)` wraps the existing persistence
  operation (authorization stays there: owner, or a person room participant with `participate`).
- `POST /ui/rooms/{room}/threads/{thread}/pause` and `/resume` (09R-C004 item 3). The banner explains that pausing
  cancels queued and active agent work and that resuming accepts new requests; the composer stays enabled while
  paused or while a run waits.
- Review/approval stays on the existing decision page: a `WaitingForReview` chip links to it; no room message settles
  a decision (asserted).

## D1.7 Vocabulary and archive copy

- `src/adapters/http/pages/AGENTS.md`: "The product word for a channel is desk, and room for a room-kind channel;
  identifiers keep channel." `desk_wording_tests` gains: desk-kind pages never say Room, room pages never say Desk.
- 09R-C005 item 1: the department lifecycle button "Cancel open work and archive", its confirm and help text name
  agent discussions; `open_work_refusal` says "runs or agent discussions".

## Failure modes

- A viewer who cannot read the room: `/ui/rooms/{id}`, the directory and pause/resume answer not found (G6 test for
  `room_discussions` through the thread view).
- A member removed mid-stream: the next wake's `readable_inbox` fails and the stream ends (existing), now asserted
  for a room.
- Stale spans: dropped client-side; the server re-validates every span against the text and the roster anyway.

## Affected contracts

`ReadableInbox` (+`is_room`); `ThreadMessageView` (+`room`, all constructors); `DepartmentDesk` (+`kind`);
`ChannelUseCases` (+`room_member_directory`, `set_room_thread_paused`); schema notify triggers; `app.js`; page
vocabulary rule and wording tests; department archive copy and its tests.

## Verification plan (focused; full gate at p06)

- `room_ui_` (page markup from real handlers): sidebar groups; `/ui/rooms` grouping and goal filter; unreadable
  managed room shows configuration only; creation form copy and member picker; settings roster/readiness/archive;
  timeline real authors, reply linkage, addressees, every turn state; discussions panel; pause banner.
- `room_routes_`: create/settings/roster/pause/resume/directory through the router with authorization (owner,
  member, manager-not-reader, outsider → not found); desk edit route refuses a room; G6.
- Browser (`room-composer-browser.mjs`, native rendered markup from a `dump_room_browser_fixtures` producer, registered
  in `check-support.sh`): `@` opens the picker, keyboard selection, Escape, focus stays, accessible names; spans
  survive an edit before them and drop on an edit inside; submitted byte offsets with a multi-byte name and a
  newline; reply target display/cancel; live revocation ends the stream.
- Wording tests updated; archive copy tests updated; regression families `desk_wording_`, `ui_channels`,
  `department_archive_ui`, `room_` (nonzero counts).
