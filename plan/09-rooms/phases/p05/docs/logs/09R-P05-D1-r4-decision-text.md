# Gate 09R-P05-D1 r4 — B1 (05A lists, settings and conversation) decisions

> **No backward compatibility.** The init migration is edited in place and the database reset.

Revision 4 of the gate, replacing r3 (`logs/09R-P05-D1-r3-decision-text.md`, sha256 `2a725a19…17b2`) in full. r4
changes only what `09R-P05-D1-R3-F1`, `-F2` and `-R3-S1` items 1–3 ask (tags `[R3-F#]` / `[R3-S1.#]`). Earlier: r3
replaced r2 (`logs/09R-P05-D1-r2-decision-text.md`, sha256 `fb82335d…033f`) in full. r2
answered `09R-P05-D1-R1-F1`…`F7` and adopted `-R1-S1` items 1–6 (tags `[F#]` / `[S1.#]`). r3 changes only what
`09R-P05-D1-R2-F1`…`F3` and `-R2-S1` items 1–4 ask; those changes are tagged `[R2-F#]` / `[R2-S1.#]`.

Requirements: `plan/09-rooms/05-ui-transport-and-docs.md` 05A items 1–5 and its focused checks; notices 09R-C003 r3
item 3 (composer half), 09R-C004 r1 items 1–3, 09R-C005 r1 item 1. Investigation: `logs/investigation-ui.md`.
Base: p04 accepted at `727dabd7…5c58`, HEAD `a2884c8d`. Coordination pinned at r23 (sha256 `8669c198…9ead`) [S1.5].

Gated because B1 fixes contracts later work builds on: the room timeline read model, the room routes, the live-update
triggers (schema), and the composer's mention and reply wire contract.

## 05A clause map [F5]

| 05A clause | Decision |
| --- | --- |
| 1 sidebar and lists by kind, unit grouping, goal filter, managed-unreadable config-only | D1.1, D1.8 |
| 2 creation and settings (roster, readiness, actor, archive, actionable refusals) | D1.2 |
| 3 timeline authors, reply linkage, addressees, turn states, review/input | D1.3, D1.4 |
| 4 discussion limit and deadline outcomes; bounded-history notices | D1.3 (panel), D1.4 (turn history note, page window) |
| 4 live updates | D1.5 |
| 5 composer mention picker, recipients, reply action; pause/resume; vocabulary | D1.6, D1.7, D1.8 |
| C005 item 1 archive copy | D1.9 |

## D1.1 One channel model, kind-aware surfaces

- `ReadableInbox` keeps `Desk(Channel)` for both kinds (every thread read already targets `AddressTarget::Desk`) and
  gains `is_room()`. No new inbox variant, so no read path forks.
- Mailbox sidebar: three groups, **Desks**, **Rooms**, **Direct** (`mailbox/inbox.rs` `sidebar_items` splits by
  `channel.kind`); each group's empty state and action are kind-worded.
- `/ui/channels` lists desks only. New `/ui/rooms` lists rooms the viewer may read or whose unit they manage, grouped
  by owning unit (`grouped_by_department`), with one unit filter whose options include goal units (a goal selects the
  rooms in its subtree). A managed-but-unreadable room renders configuration only (name, address, unit, roster count,
  archive status): no preview, unread count or message content (`read_only_entry` shape).
- Every other consumer that lists, links or words a channel has a rule in the inventory below [F3].

### Consumer inventory [F3]

Rules: **desks** (rooms excluded from the list, and the route refuses a room with `BadRequest` "This is a room;
its settings are at /ui/rooms/{id}." or the matching kind wording); **both** (both kinds, each row or option carries
its kind word); **room-aware** (one component, wording chosen by kind); **B2** (left to 05B with the reason).

| Consumer | Where | Rule |
| --- | --- | --- |
| Mailbox sidebar | `routes/ui.rs:357` `list_readable_channels` → `mailbox/inbox.rs:28` | room-aware: three groups |
| Disabled badge | `pages/mailbox.rs:2005` `inbox.desk()` | both |
| Simulator link | `pages/mailbox.rs:2274` | desks (hidden for a room) |
| Run locally link | `pages/mailbox.rs:2364` | desks (hidden); `/ui/companies/{id}/local-agents?channel=` refuses a room |
| `channel_actions` (Edit / New) | `pages/mailbox.rs:1910-1935`, `routes/ui.rs:493` | room-aware: a room shows "Edit Room" → `/ui/rooms/{id}`; the block shows "New Desk" and "New Room" |
| Reply path `in_room` | `routes/ui.rs:1133` | unchanged (p02) |
| `/ui/channels` workspace | `routes/ui_channels.rs:381` `list_workspace_channels` | desks |
| Desk `update_channel` UI route | `routes/ui_channels.rs` save | desks (refuses a room) |
| Older management pages `/companies/{company_id}/channels[...]` | `routes/channel.rs:54-104`, lists `:349`, `:451`, `:771` | list: both; a room row's actions are "Threads", "Settings" (→ `/ui/rooms/{id}`) and "Delete" [R2-S1.4, R3-F1]; `.../edit` and its save: desks (refuse); `DELETE .../{id}`: both, through `delete_channel` (p01: settings and delete stay on the generic paths), with a kind-worded confirm ("Delete this room and its threads?") [R3-F1]; `.../simulate`, `/simulate/events`, `/simulate/thread`: desks (refuse); `.../threads[...]`: both (reads); `.../cancel`: both |
| JSON API `/api/companies/{company_id}/channels[...]` | `routes/channel.rs` | B2: 05B owns the API surface and its kind field |
| Schedules | `routes/ui_schedules.rs:259, 373, 408` | desks: the target choices exclude rooms and the schedule save refuses a room (a room has no workflow to run on a schedule) |
| Deliveries filter | `routes/ui_deliveries.rs:282` `list_company_channels` | both |
| Company page counts | `routes/ui_companies.rs:198` | both, counted separately ("N desks, M rooms") |
| Run counts | `routes/ui_run_counts.rs:73` | both |
| Department page desks card | `DepartmentDesk` | room-aware: gains `kind`; rooms in their own "Rooms" list |

### Shared strings [F3]

| Where | Desk wording (unchanged) | Room wording |
| --- | --- | --- |
| `mailbox.rs:1794` sidebar header | "Inbound desks and conversations." | "Desks, rooms and conversations." (one header for all groups) |
| `:1798`, `:1847` empty | "No desks yet…" | Rooms group: "No rooms yet. Create one under Rooms." |
| `:1845` placeholder | "Select a desk" | "Select a desk or room" |
| `:1969` new-thread title | "Start a new thread in this desk" | "Start a new thread in this room" |
| `:2019` | "Select a desk to see its threads." | "Select a desk or room to see its threads." |
| `:2079` | "No threads in this desk yet…" | "No threads in this room yet…" |
| `:2225`, `:2624` | "…an agent in another desk" | unchanged: the other channel is a desk (rooms do not open threads elsewhere); kind-chosen if it is a room |
| `:2826` compose pane | "The message enters the desk as if it had been emailed in." | "The message is posted to the room's members." |
| `:2880` reply pane | "…enters the desk as if it had been emailed in, continuing this thread." | "The message is posted to the room, continuing this thread." |

## D1.2 Room creation and settings routes [F7]

Routes (all under `/ui`; the company is the `company_id` query or form field, resolved the same way as
`/ui/channels`, and every mutation re-reads the room by `(company_id, id)` with `is_room()`):

| Route | Use case |
| --- | --- |
| `GET /ui/rooms`, `GET /ui/rooms/new`, `GET /ui/rooms/{id}` | lists (D1.1), create form, settings page |
| `POST /ui/rooms` | `ChannelUseCases::create_room` |
| `POST /ui/rooms/{id}/settings` | `update_channel` with room-safe fields (name, address, enabled) |
| `POST /ui/rooms/{id}/members` (`principal_id`), `POST /ui/rooms/{id}/members/remove` (`principal_id`) | `change_room_roster(Add|Remove)` |
| `POST /ui/rooms/{id}/actor` (`run_as`) | `set_room_agent_actor` |
| `POST /ui/rooms/{id}/delete` | `ChannelUseCases::delete_channel` (the p01 path, its `room_deleted` audit and refusals) [R3-F1] |
| `GET /ui/rooms/{id}/members/directory` | D1.7 |
| `POST /ui/rooms/{room}/threads/{thread}/pause`, `/resume` | `pause_room_thread`, `resume_room_thread` (D1.8) |

- Create form fields: name, address (slug), owning unit (the desk `department_fields` managed-unit select), members
  (checkbox multi-select over `principal_choices`, people and agents, with its truncation note). Copy says invited
  members see existing history within their access level and that the owner keeps access.
- Settings page: name, address and enabled are editable; the owning unit is shown read-only with "A room stays in the
  department it was created in." (`check_room_settings` refuses a change). Roster card with add and remove. Per-agent
  **response readiness**: bound and active, or "cannot answer in rooms" (from the binding p03 creates). The automation
  actor: the current actor and a select of the people the viewer may name (owner: any company person; a unit manager:
  themself), saved through `/actor`. The archive status badge. A "Delete room" control in a danger card, with a
  confirm naming the room and saying its threads are deleted; a refusal from `delete_channel` re-renders the page with
  `form_error_banner`, and success redirects to `/ui/rooms` [R3-F1].
- Refusals (`ResourceOutsideUnit`, `RoomStepUnsupported`, `UnitArchived`, roster bounds, run-as refusals) re-render
  the form with `form_error_banner` naming the setting, never a connection secret.

## D1.3 Room read model for the timeline (application layer)

- `ThreadMessageView` gains `room: Option<RoomEntryView>`, filled only on room threads, in one batched read over the
  page's message ids (bounded by `THREAD_HISTORY_LIMIT`):
  - `reply_to: Option<RoomReplyRef { message_id, author_label, in_window: bool }>`. A target inside the page's
    window links to its bubble (`#message-{id}`); one older than the window shows "Replying to <author> (an earlier
    message)" with no link [S1.4];
  - `addressees: Vec<RoomAddresseeView { principal_id, label, kind, via: Mention | Reply, removed: bool }>` from
    `room_message_addressees`; a principal no longer on the roster is shown with "(no longer a member)" [F6];
  - `turns: Vec<RoomTurnView>` for the turns this message started (D1.4).
- A restricted (redacted) message keeps its addressees and turn states (roster facts every room reader may see);
  body, attachments, run links and the review link are removed (D1.4).
- `RoomThreadState { paused, paused_by_label, paused_at }` from `room_threads`.
- Discussions panel from `ChannelUseCases::room_discussions` (09R-C004 item 1), limited to the newest 20 discussions,
  open ones first, with "Showing the newest 20 of N discussions." when more exist [F4]: state, stop reason in words
  (D1.4 table), deadline, turns used and left, and `allowance_left` labelled as the discussion's remaining allowance
  with the C004 note. One read (`room_discussions` gains a `limit`) serves page and stream.

## D1.4 Turn states, reasons, review link and history note [F2, F5]

`RoomTurnView { member_label, state: RoomTurnState, reason: Option<String>, reason_text, review: Option<DecisionId>,
respondent_label: Option<String>, history_omitted: bool }`.

Stored facts read, in one query joined by `room_turns.run_id`: `room_turns(state, reason)`,
`workflow_runs(state, waiting_reason)`, the run's open wait `workflow_waits(state = 'waiting')`, a
`workflow_channel_questions` row on that wait, an unsubmitted `workflow_decisions` row on that wait
(`submitted_at IS NULL`), and the latest `agent_history_exchanges.frozen_preparation -> history -> omitted_eligible`
for the run (a number only, no prompt content).

**Mapping (total).** For `queued` and `active` turns the run part reuses `ThreadActivity::from_run` so the strip and
the chips cannot disagree; the room states refine it only where a stored fact says more:

| `room_turns.state` | run | further fact | `RoomTurnState` | Chip text |
| --- | --- | --- | --- | --- |
| `queued` | — | — | `Queued` | "Queued" |
| `active` | `queued` | — | `Queued` | "Queued" (`from_run` Queued) |
| `active` | `running` | — | `Working` | "Agent working…" |
| `active` | `waiting` / `decision` | open decision on the wait | `AwaitingReview` | "Awaiting review" (link per below) |
| `active` | `waiting` / `decision` | no unsubmitted decision (submitted, run not yet resumed) | `AwaitingReview` | "Awaiting review", no link [R2-S1.2] |
| `active` | `waiting` / `event` | open wait has a `workflow_channel_questions` row | `WaitingForInput` | "Waiting for an answer from <respondent>" |
| `active` | `waiting` / `reconciliation` | — | `NeedsAttention` | "Needs attention" |
| `active` | `waiting` / `event` (no question), `timer`, `child_run`, `effect`, `agent_turn` | — | `Waiting` | "Waiting" |
| `active` | `succeeded` | (turn not yet settled) | `Replying` | "Replying…" |
| `active` | `failed` | — | `Failed` | "Run failed" |
| `active` | `cancelled` | — | `Cancelling` | "Stopping…" |
| `cancelling` | any | — | `Cancelling` | "Stopping…" |
| `completed` | — | `room.replied` | `Replied` | "Replied" |
| `completed` | — | `room.no_reply` | `NoReply` | "No reply" |
| `completed` | — | other reason | `Ended` | reason text |
| `refused` | — | reason | `Refused` | reason text |
| `failed` | — | reason | `Failed` | reason text |
| `cancelled` | — | reason | `Cancelled` | reason text |

`ThreadActivity` itself is not changed; the room function calls `from_run` and then applies the two refinements
(the review link needs the open decision row; `WaitingForInput` needs the question row). An `active` turn whose run
is missing is an internal error, as in `thread_runs`.

[R2-S1.1] No engine fixture puts a room turn's run on a review wait today; B1 builds one (a room agent whose workflow
asks for review before its reply). The table assumes the decision's wait is on the turn's own run. If the fixture
shows it on a child run (the turn's run then shows `waiting` / `child_run`), that reopens this gate: the table and
the review query change to follow the child, and B1 stops for a gate revision before building on it.

**Reason wording [R2-F1].** One table, `room_reason_text(code) -> Option<&'static str>`, for every code a reader can
meet on a turn (`room_turns.reason`) or a discussion (`room_discussions.stop_reason`):

| Code | Text |
| --- | --- |
| `room.replied` | Replied |
| `room.no_reply` | Chose not to reply |
| `room.publication_failed` | The reply could not be posted |
| `room.no_decision` | Ended without a reply decision |
| `room.run_failed` | The agent's run failed |
| `room.run_cancelled` | The agent's run was cancelled |
| `room.paused` | Agent work in this thread was paused |
| `room.deadline` | The discussion reached its deadline |
| `room.turn_limit` | The discussion reached its turn limit |
| `room.token_limit` | The discussion used its allowance |
| `room.busy` | The agent was busy elsewhere |
| `room.unavailable` | The agent cannot answer in rooms |
| `room.discussion_closed` | The discussion had already ended |
| `room.member_removed` | The agent is no longer a member |
| `room.initiator_removed` | The person who asked is no longer a member |
| `room.admission_failed` | The agent's run could not start |
| `room.intent_failed` | The request could not be prepared |
| `room.stale_binding` | The agent's room settings changed |
| `room.step_unsupported` | The agent's workflow cannot answer in rooms |
| `room.actor_changed` | The room's automation actor changed |
| `room.actor_unauthorized` | The automation actor may not run this agent |
| `room.wait_answered` | Answered while waiting |
| `unit.archived` | The department was archived |
| `budget.unit_exhausted` | The department's budget is used up |
| `budget.goal_exhausted` | The goal's budget is used up |
| `admission.resource_outside_unit` | The agent uses something its department may not reach |
| `knowledge.trigger_above_ceiling` | The message is above the access level this agent may read |
| `input_rejected` | The agent's workflow could not accept the request |
| `key_conflict` | The request could not be started (it clashed with an earlier one) |
| `workflow.role_*` (the eight `RoleRefusalKind` codes) | A role the agent's workflow needs could not be filled [R3-S1.1] |

The `workflow.role_*` codes share one row, matched as a set built from `RoleRefusalKind`, not by prefix. A code with
no row renders by state, never as "Ended": a refused turn "Refused (<code>)", a failed one "Failed (<code>)", a
cancelled one "Cancelled (<code>)", a completed one "Ended (<code>)", a discussion "Stopped (<code>)".

Coverage test, built from the producers, not a prefix:
- `RoleRefusalKind` gains `ALL` (its eight variants); the test maps each `code()`;
- the constants and functions that name a refusal code in `application/app_error.rs` (`UnitCheckStage::Admission`
  code, `BudgetExhausted::CODE` / `GOAL_CODE`, `UNIT_ARCHIVED`, `ROOM_STEP_UNSUPPORTED`,
  `KNOWLEDGE_TRIGGER_ABOVE_CEILING`) and `persistence/workflow/token_budget.rs` `TOKEN_LIMIT`, referenced by name;
- a scan of every non-test `src/**/*.rs` file and the init migration for the literals that reach the two columns:
  `BindingOutcome::Refused("…")` / `Failed("…")`, `TurnPrecondition` reasons, the third argument of `settle_turn` /
  `cancel_room_turns`, and SQL `reason = '…'`, `stop_reason = '…'` and `cancel_room_turns(…, '…')` literals. A literal
  found by the scan and missing from the table fails the test;
- [R3-F2] a plain search, kept beside the producer part, for every quoted literal that is exactly a room code: a
  Rust string literal whose whole value matches `room\.[a-z_]+` or is `unit.archived`, and a SQL single-quoted
  literal of the same shape anywhere in the init migration (so `CASE … THEN '…'`, `:=` assignments,
  `COALESCE(…, '…')` and `Ok(Some("…"))` in `settle_explained` are all found; column references such as
  `room.department_id` are unquoted and do not match). Every literal found must have a row.

Counterfactual, asserted while writing the test and recorded in TASK: removing the `room.turn_limit` row (written
only in a `CASE` in the migration) fails the test, and so does removing the `room.unavailable` row (written only in
`settle_explained`'s `Ok(Some(…))`). So a code added by any producer has to be worded.

The discussions panel uses the same table.

**Review link.** `review` is the open decision's id (`workflow_decisions.id` on the run's waiting wait, unsubmitted).
The chip links to `/ui/workflow-decisions/{id}` only when the viewer's principal is listed in
`workflow_decision_reviewers` for that decision (one batched check over the page's decision ids, bounded like
`MAX_THREAD_RUN_LINKS`); everyone else sees the plain "Awaiting review" chip. `read_decision` stays the authority for
the page itself. No link on a restricted message. No room message settles a decision (asserted).

**History note [F5].** 05A's "bounded-history notices" covers two facts, both shown:
- the page window: the existing "Showing up to {history_limit} newest messages…" line renders on room threads too
  (asserted on a room thread);
- per turn [R2-F3]: when the turn's run kept a preparation and its `history.omitted_eligible > 0` (the agent's own
  earlier history exchanges left out to fit its context, not room messages), the chip carries "Earlier conversation
  history was left out to fit the agent's limit." with no count. `history_omitted` is a `bool`. A run with no retained
  preparation (`frozen_preparation` null or expired) shows no note.

## D1.5 Live updates [F4]

- Schema: `room_turns` `AFTER INSERT OR UPDATE OF state … FOR EACH ROW WHEN (TG_OP = 'INSERT' OR OLD.state IS
  DISTINCT FROM NEW.state)` (two triggers, as Postgres allows no `OLD` in an insert's `WHEN`), `room_threads` `AFTER
  UPDATE OF paused WHEN (OLD.paused IS DISTINCT FROM NEW.paused)`, and `room_discussions` `AFTER UPDATE OF state WHEN
  (OLD.state IS DISTINCT FROM NEW.state)` [S1.3] call a new `notify_room_activity()` that sends the
  `notify_thread_activity` payload shape (`target` kind `desk`, the room id; the existing function reads
  `NEW.principal_id`, which these tables lack). Run state changes already wake the stream through the run trigger.
  `allowance_left` between state changes is shown as of the last wake (stated in the panel note).
- One projection, `room_entries(viewer, company, room, message_ids) -> RoomEntryView` per message, builds the
  addressees and `RoomTurnView`s. The page render calls it once over the window's message ids (up to
  `THREAD_HISTORY_LIMIT`, D1.3), so every bubble on the page has its chips [R2-S1.3]. The stream calls
  `room_thread_parts(viewer, company, room, thread)`, which picks the newest 50 messages that started turns and calls
  the same `room_entries`, plus the pause state and the panel. One render function per part (`room_turn_chips(entry)`,
  `room_pause_banner`, `room_discussions_panel`) produces the page markup and the out-of-band fragment.
- Per wake (wakes already coalesce through `pending_activity`): after `readable_inbox` passes, the stream calls
  `room_thread_parts` and sends, with the existing strip, an `hx-swap-oob` fragment for each part whose rendered HTML
  differs from what this connection last sent (the stream keeps one digest per part). So a wake reads at most 50
  messages × 16 addressees and 20 discussions, and sends only what changed; a new connection sends all parts once,
  which is what makes it correct after a reconnect. A message older than the newest 50 with turns updates on reload;
  the strip says "Older agent turns update when you reload." when the thread has more.
- [S1.6] The existing `thread_run_attribution_updates` fragments are read by thread (`message_runs`) and re-add run
  chips to a restricted message's bubble. B1 fixes this pre-existing leak on the path it changes: the attribution
  fragments drop restricted messages' runs, the same projection the page render applies (`reads.rs:39-50`), with a
  test.

## D1.6 Composer wire contract (mentions and replies) [F1, F3]

- Forms: the room variants of `thread_composer` (`mailbox.rs:2418`, `hx-post="/ui/reply"`), `reply_pane` (`:2874`)
  and `compose_pane` (`:2820`, `hx-post="/ui/compose"`) carry the combobox, a hidden `mentions` input and, for the two
  reply forms, a hidden `reply_to_message_id`. Desk variants are unchanged.
- Server, unchanged contract (09R-C003 item 3): `mentions` = JSON `[{start, end, principal}]`, UTF-8 byte offsets of
  `text_body` exactly as the server receives it; all-or-nothing validation (`resolve_mention_spans`).
- Client rule: offsets are computed on the text exactly as this form transmits it. These forms post through htmx
  urlencoded encoding, which sends the textarea value as is (LF newlines; reviewer probe
  `logs/d1-r1-reviewer-newline-probe.txt`), so the offsets are UTF-8 byte offsets of `textarea.value` at send. No
  newline normalisation. (A native or multipart post would send CRLF; these forms use neither, and the browser test
  pins the encoding.)
- When it is written: the spans are kept by character index and re-validated on every `input` (an edit before a span
  shifts it, an edit inside it drops it); the hidden `mentions` value is set in an `htmx:configRequest` listener for
  these forms, which writes `event.detail.parameters.mentions` from the live spans and the value htmx is about to send
  (`event.detail.parameters.text_body`), so the posted pair always agrees. Not in the delegated `submit` listener,
  which runs after htmx has gathered the parameters.
- Keyboard: with the listbox open, ArrowUp/Down move, Enter and Tab select without sending, Escape closes; with it
  closed, Enter still sends as today (`data-keydown="composer"`). Focus stays in the textarea. ARIA: `role="combobox"`,
  `aria-controls`, `aria-expanded`, `aria-autocomplete="list"`, `aria-activedescendant`.
- Recipients line under the composer: the structured mentions and the implicit reply recipient ("Replying to
  <author>"); a typed `@token` with no span shows "not addressed (pick from the list)". Ordinary posts need no
  mention. Each room message has a Reply action that sets `reply_to_message_id` and shows the target with a cancel
  control.
- A send the server refuses re-renders the pane with the text, the reply target and the spans that still validate
  against the current roster; the recipients line names any mention that was dropped and why ("@x is no longer a
  member") [S1.2, F6].
- 09R-C003 item 3 response (written to COORDINATION at B1 acceptance): "p05 sends offsets of `text_body` as the form
  transmits it; the room composer posts through htmx urlencoded, which keeps LF, so the r3 parenthesis 'form encoding
  turns textarea newlines into CRLF' does not hold for this path. The server half (offsets as received) is unchanged."

## D1.7 Member directory [S1.1]

`GET /ui/rooms/{id}/members/directory?company_id=&q=&after=` → HTML fragment of `role="option"` items (kind, label,
distinct `@handle`), at most 20 per page, ordered by handle, `after` = the last row's handle; `q` is at most 64
characters (longer is `BadRequest`). From a new `ChannelUseCases::room_member_directory` (readable room only; roster ∩
current principals, handles as `room_roster_handles` resolves them). Not found for a viewer who cannot read the room.

## D1.8 Pause and resume [F7]

- Routes call the existing `pause_room_thread` / `resume_room_thread` (authorization in persistence: owner, or a
  person room participant). No new use case.
- The banner explains that pausing cancels queued and active agent work and that resuming accepts new requests; the
  composer stays enabled while paused or while a run waits. A refusal (`UnitArchived` after p04) re-renders the
  banner with the reason.

## D1.9 Vocabulary and archive copy

- `src/adapters/http/pages/AGENTS.md`: "The product word for a channel is desk, and room for a room-kind channel;
  identifiers keep channel."
- Wording test, scoped by region [F3]: the room regions are found by element ids and `data-kind` attributes the
  markup sets (`#detail-pane[data-kind]`, `#compose-pane[data-kind]`, `#reply-pane[data-kind]`, room list rows
  `[data-kind="room"]`, the `/ui/rooms/{id}` settings `main`). Inside a room region the words desk/Desk never appear;
  inside a desk region room/Room never appear. Sidebar group headings and the department page, which list both kinds,
  are outside the scoped regions and asserted to carry both group headings.
- 09R-C005 item 1: the department lifecycle button "Cancel open work and archive", its confirm and help text name
  agent discussions; `open_work_refusal` says "runs or agent discussions".

## Failure modes

- A viewer who cannot read the room: `/ui/rooms/{id}`, the directory and pause/resume answer not found (G6 test for
  `room_discussions` through the thread view). A manager who cannot read sees configuration only.
- The viewer removed from the roster while the page is open [F6, R2-F2]: at the next wake `readable_inbox` refuses
  with `NotFound` or `Forbidden` (a definite refusal); the stream then sends one final `access` event whose
  out-of-band fragment replaces the composer with "You no longer have access to this room." and marks the pane, and
  ends. The thread's `sse-connect` element carries `sse-close="access"` (the vendored `htmx-ext-sse-2.2.3.js` supports
  it, reviewer probe `logs/d1-r2-reviewer-browser-probe.txt`), so the page does not reconnect and does not show "Live
  updates paused. Reconnecting…". Any other error (a persistence failure) ends the stream with no `access` event, as
  today, and the browser reconnects. The handler is shared, so a desk thread's stream does the same, worded "You no
  longer have access to this desk.", and a direct conversation's, "You no longer have access to this conversation."
  [R3-S1.2]. This changes the existing revoked-stream contract (`ui_stream_tests.rs` `expect_closed`: a revoked
  stream yields nothing before closing); that helper and its callers are updated to expect exactly one `access` event
  and then the close [R3-S1.3]. A directory request answers not found and the listbox shows "Members
  unavailable."; a send answers not found and the existing error feedback shows. Earlier messages stay on screen until
  the viewer leaves.
- A mentioned member removed between selection and send: the server refuses ("A mentioned principal is not a member
  of this room."); the pane re-renders as in D1.6 without that span and the recipients line says why.
- Stale spans: dropped client-side; the server re-validates every span against the text and the roster anyway.

## Affected contracts

`ReadableInbox` (+`is_room`); `ThreadMessageView` (+`room`, all constructors); `DepartmentDesk` (+`kind`);
`ChannelUseCases` (+`room_member_directory`, `room_thread_parts`, `room_discussions` limit); the consumers in the
D1.1 inventory; schema triggers and `notify_room_activity`; the thread stream's activity event (+room parts, `access`
event, attribution projection fix); `app.js` (combobox, `htmx:configRequest` writer); page vocabulary rule and wording
tests; department archive copy and its tests.

## Verification plan (focused; full gate at p06)

- `room_ui_` (page markup from real handlers, engine-produced rows): sidebar groups; `/ui/rooms` grouping and goal
  filter; unreadable managed room shows configuration only; creation form copy and member picker; settings roster,
  readiness, actor, read-only unit, archive badge and each refusal banner; timeline authors, reply linkage (in and
  out of window), addressees (one removed); discussions panel (limit notice); pause banner; page-window notice on a
  room thread; per-turn history note copy from a run that omitted history (the p04 history fixture) and no note for a
  turn whose preparation is absent [R2-F3].
- Turn states from runs the engine produced [F2]: the p03 ask-back fixture (`WaitingForInput` with the respondent),
  a reviewed-reply fixture built in B1 (`AwaitingReview`, link shown to the reviewer and absent for a non-reviewer
  member and on a restricted message; where the wait sits decides R2-S1.1), a working run, a replied, a no-reply, a
  refused (`room.unavailable`), a budget refusal (`budget.unit_exhausted`, from the p04 budget fixture) and a
  cancelled (`room.paused`) turn; a `room_turn_state_mapping` unit test over every row of the table; the producer-built
  reason-code coverage test and the by-state fallback [R2-F1].
- `room_routes_`: every D1.2 route through the router with authorization (owner, member, manager-not-reader,
  outsider → not found); the D1.1 inventory refusals (desk edit, older edit and simulate routes, schedule save,
  local-agents) for a room; room deletion from the settings page and from the older `DELETE` route through
  `delete_channel` (owner succeeds with the `room_deleted` audit; outsider not found) [R3-F1]; G6; the C003 route test posting the body the browser test captured (accepted) [F1].
- `room_stream_` (database-backed) [F4]: open the thread stream as a member; a real turn transition (engine) and a real
  pause (route) each arrive as an `activity` event carrying the changed room fragment, and an unchanged part is not
  re-sent; removing the member ends the stream with the `access` event and a reconnect answers not found; a
  `readable_inbox` failure that is not a refusal (a stand-in reader returning a database error) ends the stream with
  no `access` event [R2-F2]; a desk thread's stream sends the desk wording on a lost grant; the restricted-message
  attribution fix.
- Browser (`room-composer-browser.mjs`, native rendered markup and real responses dumped by a
  `dump_room_browser_fixtures` producer, registered in `scripts/check-support.sh`) [F1, F6]: `@` opens the picker,
  keyboard selection, Enter selects with the list open and sends with it closed, Escape, focus stays, accessible
  names; spans survive an edit before them and drop on an edit inside; the intercepted htmx request (urlencoded) for a
  message with a line break and a multi-byte character before the mention: each span's bytes of the request's own
  `text_body` equal `@handle`; reply target display and cancel; replaying the dumped responses for a removed viewer
  (the `access` event, then no reconnect request; directory not found; send not found) and for a send naming a removed
  member (the re-rendered pane and recipients line).
- Wording tests (region-scoped), archive copy tests; regression families `desk_wording_`, `ui_channels`,
  `department_archive_ui`, `ui_stream`, `direct_thread_ui_revocation_` [R3-S1.3], `room_` (nonzero counts).
