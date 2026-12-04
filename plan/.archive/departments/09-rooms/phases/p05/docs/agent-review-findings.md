# 09R-P05 agent review findings

Reviewer B findings for phase p05 (plan 09 rooms, "room UI, transport and documentation"), workflow
`implement-opus-reviewed-2_4`. Notes: `agent-review-notes.md`. Round index: `REVIEW.md`.

## 09R-P05-D1-R1-F1 — D1.5 computes mention offsets over CRLF text, but the composer's own submission path sends LF

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; architecture gate `09R-P05-D1-R1` on decision r1
  (`logs/09R-P05-D1-r1-decision-text.md`, sha256
  `c3a8d44a42b97b6d1179fd776ff10b5a034eb6c452ac42185895f53360a2aad6`), base `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`; note `09R-P05-D1-R1-N1`; reviewer Fable 5.2
  (`claude-fable-5-2`), effort high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** actionable, medium. A wire contract the gate exists to fix is stated with a fact that is false
  on the path it applies to; built as written, every room message with a mention after a line break is refused.
- **Evidence:**
  - D1.5: "byte offsets of `text_body` exactly as the server receives it (textarea newlines arrive CRLF)" and "On
    submit the spans … are converted to UTF-8 byte offsets of the CRLF-normalised text". 09R-C003 r3 item 3 carries
    the same parenthesis ("form encoding turns textarea newlines into CRLF").
  - All three composer forms submit through htmx with the default encoding: `pages/mailbox.rs:2424` (`thread_composer`,
    `hx-post="/ui/reply"`), `:2884` (`reply_pane`), `:2830` (`compose_pane`, `hx-post="/ui/compose"`). None has an
    `action`, so there is no native submission.
  - Executed probe (`logs/d1-r1-reviewer-newline-probe.txt`; Chromium 140, the repository's
    `assets/htmx-2.0.4.min.js`, textarea filled with `one<LF>two @zoë`): the htmx urlencoded post carries
    `text_body=one%0Atwo%20%40zo%C3%AB` (LF); an htmx multipart post and a native form post carry CRLF. htmx reads the
    values from `FormData` and encodes them itself, so the newline normalisation of native form encoding never runs.
  - The server is all-or-nothing (`domain/entities/room_addressing.rs:255-291`): a span whose slice is not
    `@handle` refuses the write. With CRLF offsets against LF text each earlier line break moves a span one byte
    right, so the slice no longer matches and the send is refused.
  - Inspected, not executed: the page's delegated `submit` listener is on `document` in the bubble phase
    (`mailbox.rs:1044`), which runs after htmx's own listener on the form has gathered the parameters, so a hidden
    `mentions` input written "on submit" through that path would be sent stale or empty. The existing composer
    handler sends on Enter (`mailbox.rs:550-557`, `data-keydown="composer"`), and D1.5 gives Enter to the listbox.
- **Needed:**
  1. State the client rule as "offsets of the text exactly as this form transmits it" and name the path: with the
     present htmx urlencoded forms that is the textarea value with LF. Remove "CRLF-normalised" from D1.5, and correct
     the parenthesis in the response to 09R-C003 item 3 (the server half, "as received", is right and unchanged).
  2. Say when the hidden `mentions` value is written so that it is in the request (kept current on every input and
     selection, or set in `htmx:configRequest`), and that Enter with the listbox open selects without sending while
     Enter with it closed still sends.
  3. Make the browser check prove it on the real request: intercept the post the page makes through htmx and assert
     that each span's bytes of the transmitted `text_body` equal `@handle`, for a message with a line break and a
     multi-byte character before the mention. A check that compares against offsets the test computes itself does
     not cover this. Add one route test that posts that captured body and is accepted.
- **Instruction lesson:** when a decision fixes a browser-to-server byte contract, capture the bytes from the actual
  submission path before writing the rule; "form encoding" differs between native, htmx urlencoded and multipart.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 (D1.6: offsets of `textarea.value` as the htmx urlencoded form transmits it; `mentions` written in `htmx:configRequest` from `event.detail.parameters.text_body`; Enter selects only with the list open; C003 item 3 response text; browser check on the intercepted request and a route test on the captured body). The `configRequest` path was run with the vendored htmx (`logs/d1-r2-reviewer-browser-probe.txt`): the posted span slices to `@zoë` in the posted `text_body`. Implementation pending.

## 09R-P05-D1-R1-F2 — D1.3's `RoomTurnState` mapping cannot be built from the stored facts it names

- **Context:** as F1 (gate `09R-P05-D1-R1`, decision r1 sha256 `c3a8d44a…aad6`, note `09R-P05-D1-R1-N1`).
- **Classification:** actionable, medium. The read model is one of the four contracts the gate fixes, and two of the
  eight product states in 05A item 4 have no defined source.
- **Evidence:**
  - D1.3: "`active` with run waiting on a decision → `WaitingForReview`, on input → `WaitingForInput`. The join is
    `room_turns.run_id → workflow_runs(state, waiting_reason)`".
  - `workflow_runs.waiting_reason` admits `decision, event, timer, child_run, effect, reconciliation, agent_turn`
    (migration `:6085`; `domain/workflow/state.rs:8-16`). There is no input value. A human-input wait is an `event`
    wait (`workflow_waits.reason`, matched by a later message: `persistence/workflow/room_turns.rs:41-42`,
    `room.wait_answered`), which `waiting_reason` alone does not tell apart from any other event wait.
  - The mapping is not total: `timer`, `effect`, `child_run`, `reconciliation` and `agent_turn` are unassigned, as is
    an `active` turn whose run is `queued`. The existing strip maps `reconciliation` to "needs attention" and the
    rest to a generic "waiting" (`domain/entities/thread_activity.rs:25-35`), so two mappings of the same run would
    disagree on one page.
  - D1.6: "a `WaitingForReview` chip links to [the decision page]". The read model carries no decision id
    (`RoomTurnView { member_label, state, reason }`), and the decision does not say who gets the link. Existing run
    links are shown only to a company administrator who can read the producing channel
    (`persistence/thread_activity.rs:36-80`); a room member who is not the reviewer would follow the link to not
    found. D1.3 also keeps turns on a restricted message, where `project_message` removes run links
    (`use_cases/thread/reads.rs:39-50`).
  - `reason` is passed through as stored. At least 20 codes exist (`room.unavailable`, `room.busy`,
    `room.stale_binding`, `room.actor_unauthorized`, `room.wait_answered`, `room.deadline`, `room.token_limit`,
    `room.turn_limit`, `unit.archived`, `authority_revoked`, …); the decision gives words for discussion stop reasons
    only.
- **Needed:**
  1. A total table from (`room_turns.state`, `reason`, run `state`, run `waiting_reason`, and whatever further fact
     is needed) to the eight product states, naming the stored fact that means "waiting for input" and where every
     other waiting reason lands. Prefer one mapping shared with `ThreadActivity::from_run` over a second one.
  2. For the review link: the id it uses, the query that finds it, who sees a link and who sees a plain chip, and
     no link on a restricted message.
  3. Words for every turn reason a reader can meet, or a stated fallback, with a test that fails on a new code.
  4. In the verification plan: the review and input states read from runs the engine produced (the p03 ask-back
     and reviewed-reply fixtures), not only from rows written by the test.
- **Instruction lesson:** a read-model mapping in a decision should list the stored values it reads; "waiting on
  input" was written from the product wording, not from the column.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: items 1, 2 and 4 resolved in decision r2 (D1.4: total state table over `ThreadActivity::from_run`, the question row for input, the open decision id shown as a link only to listed reviewers and never on a restricted message, engine-produced fixtures). Item 3 partly: the reason table covers the 23 `room.*`/`unit.archived` codes but not the codes admission passes through → `09R-P05-D1-R2-F1`.

## 09R-P05-D1-R1-F3 — D1.1 and D1.7 have no inventory of the surfaces that list or word a channel of either kind

- **Context:** as F1 (challenge (a): keeping `ReadableInbox::Desk` for rooms).
- **Classification:** actionable, low. Keeping one variant is sound for reads; the cost is that every consumer that
  assumed "a channel is a desk" keeps compiling, so the decision has to name them.
- **Evidence:**
  - D1.1 names three desk-only affordances (Simulator, Run locally, the edit pane) and one list (`/ui/channels`).
    `.desk()` is also used for the disabled badge (`mailbox.rs:2005`) and `channel_actions` ("Edit Desk", "New
    Desk": `routes/ui.rs:493`, `mailbox.rs:1910-1935`).
  - Channel lists that do not filter by kind and are not mentioned: the older management page and its
    edit/delete/simulate routes (`routes/channel.rs:54-104`, list at `:349`), schedules (`routes/ui_schedules.rs:259,
    373, 408`), the deliveries filter (`routes/ui_deliveries.rs:282`), the company page (`routes/ui_companies.rs:198`),
    run counts (`routes/ui_run_counts.rs:73`). Hiding the Simulator link does not refuse the simulate routes.
  - Desk-worded strings in components a room thread reuses: `mailbox.rs:1969` ("Start a new thread in this desk"),
    `:2079` ("No threads in this desk yet…"), `:2826` and `:2880` ("The message enters the desk as if it had been
    emailed in…"), `:2225` and `:2624` ("…an agent in another desk"), and `:1794, 1798, 1845, 1847, 1918, 1928, 2019`.
  - D1.7's rule "room pages never say Desk" cannot hold for a whole page: the sidebar D1.1 specifies carries the
    group heading "Desks" on every mailbox page, and the department page lists both kinds.
  - D1.5 says "the room composer textarea" without saying which of the three forms carry the combobox and the hidden
    `mentions` and `reply_to_message_id` inputs; `thread_composer` has neither input today.
- **Needed:** a table in the decision: each consumer above with its rule (desks only; both kinds with a kind label;
  refuses a room; or left to B2 with the reason), each shared string with its room wording, and the forms that carry
  the composer contract. Scope the wording assertion to regions (room pane, room list rows, room settings, room
  compose and reply panes, and their counterparts for desks) and say how the test finds them.
- **Instruction lesson:** when a decision keeps one type for two kinds, the gate text should carry the list of
  existing consumers of that type; "kind-aware" is only checkable against a list.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 (D1.1 consumer inventory and shared-strings table, D1.6 names the three forms, D1.9 region-scoped wording test). Checked against every caller of the channel list use cases; none is missing. One residue (delete on the older page) is in `09R-P05-D1-R2-S1`.

## 09R-P05-D1-R1-F4 — D1.4 states no bound on what each activity wake re-reads and sends, and no check that the new triggers reach the stream

- **Context:** as F1 (challenge (c)).
- **Classification:** actionable, low.
- **Evidence:**
  - "each listed message's turn chips (`#room-turns-{message_id}`), the pause banner and the discussions panel" on
    every `activity` event. The stream does not know which messages the page lists; the existing counterpart is
    bounded by `THREAD_RUN_LIMIT` 50 (`application/thread_activity.rs:52`). A thread page holds up to 200 messages,
    each with up to 16 addressees, and a turn changes state three or four times.
  - The discussions read is the newest 50 with every turn of each, and sums `model_usage_calls` per discussion
    (`persistence/workflow/room_turns.rs:807-833`). Sent on every wake, to every open stream, it repeats that
    aggregate for each run and turn transition in the thread. It also drops older discussions without saying so.
  - Triggers: `room_turns` and `room_threads` have the columns the payload needs. `AFTER UPDATE OF state` fires on
    any statement that sets the column; the existing run trigger adds `WHEN (old.state IS DISTINCT FROM new.state)`
    (migration `:9523`). Not covered: a discussion changing state with no turn changing in the same transaction
    (token exhaustion marks the discussion first, `token_budget.rs:379`), and `allowance_left` moving with each call.
  - Authorization: the stream is per viewer and re-checks `readable_inbox` before each yield (`routes/ui.rs:648`),
    and `room_discussions` re-checks the room itself. That part holds. The decision does not say the fragments are
    built by the same function, from the same read, as the page render; the existing run-chip fragments are read by
    thread and not through the per-message projection (`persistence/thread_activity.rs:110`, against
    `reads.rs:49`), which is the divergence to avoid here.
  - The verification plan names no live-update check except "live revocation ends the stream". Existing stream
    tests publish `MailboxEvent::ActivityChanged` by hand (`routes/ui_stream_tests.rs:376`), which would not show a
    trigger payload that fails to parse as a `ThreadScope`.
- **Needed:** the bound for turn fragments (for example the turns of open discussions plus those changed since the
  last event, capped) and what a reader sees beyond it; whether the discussions panel is sent whole on every wake or
  only its open rows, with a "showing the newest 50" notice; the `WHEN` clause; one function for page and fragment;
  and a database-backed test in which a real turn transition and a real pause reach the stream as an `activity`
  event carrying the room fragments.
- **Instruction lesson:** a decision that adds a producer to an existing wake channel should state the per-wake
  read and its bound next to the trigger.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 (D1.5: `room_thread_parts` bounded at 50 messages with turns and 20 discussions, one render function per part, per-part digest, `WHEN` clauses, `notify_room_activity`, the `room_discussions` trigger, the `room_stream_` database-backed test).

## 09R-P05-D1-R1-F5 — "Surface bounded-history notices" (05A item 4) is absent from the decision and its checks

- **Context:** as F1 (challenge (e), requirement coverage).
- **Classification:** actionable, low. A stated requirement with no decision and no assertion.
- **Evidence:** 05A item 4 ends "Surface bounded-history notices and discussion limit/deadline outcomes." D1.3 covers
  the second half through the discussions panel. Nothing in D1.1–D1.7 or the verification plan mentions the first.
  Two facts could be meant: the page's own window (`mailbox.rs:2347`, "Showing up to {history_limit} newest
  messages…", which exists for every thread), and the history an agent's turn was prepared without (plan 03 item 4
  "record omitted history"; stored as `history.omitted_eligible` in the run's saved preparation,
  `room_budget_history_e2e_tests.rs:130`).
- **Needed:** say which fact 05A means and how it is shown. If it is the per-turn omission, name the read (a count or
  a flag per turn, no prompt content) and add it to `RoomTurnView` and to `room_ui_`. If the existing page notice is
  judged sufficient, record that reading and why, with the test that covers it on a room thread.
- **Instruction lesson:** map each clause of the requirement to a decision item before pinning the text.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 as to coverage (clause map; page-window notice asserted on a room thread; per-turn `history_omitted`). The per-turn copy misnames the unit → `09R-P05-D1-R2-F3`.

## 09R-P05-D1-R1-F6 — The live-revocation browser check has no defined observable and no real responses to replay

- **Context:** as F1 (challenge (e)).
- **Classification:** actionable, low.
- **Evidence:**
  - Plan: "Browser (`room-composer-browser.mjs`, native rendered markup from a `dump_room_browser_fixtures`
    producer …): … live revocation ends the stream." In a browser test the server is a stub, so "the stream ends" is
    the stub's doing. What the page does next is the app's: the SSE extension retries a closed source with backoff,
    and the page shows "Live updates paused. Reconnecting…" (`mailbox.rs:340-355`) with the earlier messages, the
    composer and an open member list still on screen.
  - The decision does not say what a removed member's open page shows, nor what happens to the picker request and
    the send that follow. It also covers only the viewer's removal; a mentioned member removed between selection and
    send is not a "stale span" the client can drop, and the server refuses the whole send
    (`room_addressing.rs:277-279`), re-rendering a pane whose spans are gone.
  - Prior art replays captured handler responses: `scripts/tests/session-revocation-browser.mjs` reads status,
    headers and body dumped by the Rust producer.
- **Needed:** define both cases as page behaviour (what is shown, what stops working, what feedback the sender
  gets); have the producer dump the real responses for a removed member (stream reconnect, directory, send) and for
  a send naming a removed member, and replay those; keep the server half (stream ends, reconnect not found) as the
  `room_routes_` assertion it already is.
- **Instruction lesson:** for a browser check against fixtures, the plan should name which side each assertion
  proves and where the stub's responses come from.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 (final `access` event with `sse-close`, the removed-mention re-render, dumped responses replayed). The mechanism was run with the vendored extension (`logs/d1-r2-reviewer-browser-probe.txt`): the fragment is swapped and there is one connect, against two without `sse-close`. A new point on when the event is sent → `09R-P05-D1-R2-F2`.

## 09R-P05-D1-R1-F7 — D1.2 and D1.6 misstate three existing contracts

- **Context:** as F1.
- **Classification:** actionable, low (corrections to the text; each is small).
- **Evidence and needed:**
  1. D1.2 lists the owning unit among the editable settings ("name/address/unit (room-safe `update_channel` fields
     only)"). `check_room_settings` refuses a change of unit ("A room stays in the department it was created in.",
     `use_cases/channel.rs:112-117`). Show the unit read-only, or say the field is offered and always refused.
  2. D1.6 adds `ChannelUseCases::set_room_thread_paused(viewer, company, room, thread, paused)`. The use cases
     exist: `pause_room_thread` and `resume_room_thread` (`use_cases/channel.rs:589-627`), over the persistence
     operation of that name. Route to those, or say why a third entry point is needed.
  3. D1.1 says the desk `update_channel` route refuses a room, D1.2 saves room settings through `update_channel`,
     and the routes listed are `GET /ui/rooms/new`, `POST /ui/rooms`, `GET /ui/rooms/{id}` only. The gate is said to
     fix "the room routes", and the verification plan tests "settings/roster" through the router. Name the routes
     that save settings and change the roster, how each learns the company, and whether the settings page sets the
     room's automation actor (`set_room_agent_actor` has no route; the investigation map lists it as missing, and
     05A item 2 asks for actor refusals to be actionable).
- **Instruction lesson:** check each use case a decision names against the code on the day the text is pinned.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: resolved in decision r2 (D1.2: unit read-only, every mutation route named with its use case and how the company is found, `/actor`; D1.8 reuses `pause_room_thread` and `resume_room_thread`).

## 09R-P05-D1-R1-S1 — Smaller points on decision r1 (non-blocking)

- **Context:** as F1.
- **Classification:** optional.
- **Suggestions:**
  1. Directory route: bound the length of `q`, and say the cursor is the handle or principal id of the last row.
     With a roster of at most 64 the 20-per-page bound is met by three requests; fine as stated.
  2. A send refused by the server re-renders the pane with the text and no spans. Either re-emit the spans that
     validated or let the recipients line say that the addressing was cleared.
  3. A `room_discussions` state trigger would close the short window in F4 where the panel shows `open` after the
     allowance is spent; state the reason if it is left out.
  4. The reply reference (`RoomReplyRef`) can point at a message older than the 200-message window; say what the
     link does then.
  5. p05's logs pin coordination r22 only; the round was requested at r23 (sha256 `8669c198…9ead`). Pin r23.
  6. Outside this gate, seen while reading: the existing activity event re-adds run chips to a restricted message's
     bubble, because `message_runs` is read by thread while the page render clears `run_ids`. Inspected, not run.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R1`. 2026-11-27 `09R-P05-D1-R2`: all six adopted in decision r2 (S1.1 D1.7; S1.2 D1.6; S1.3 D1.5; S1.4 D1.3; S1.5 header; S1.6 D1.5 with a test). Closed.

## 09R-P05-D1-R2-F1 — The reason table is not total: admission passes fourteen more codes onto a turn, and the coverage scan cannot see where codes are written

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D1-R2` on decision r2
  (`logs/09R-P05-D1-r2-decision-text.md`, sha256
  `fb82335d05565984366696ce626a0cdbb6dfb2ed204bfd298cca6c8af263033f`), base `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`; note `09R-P05-D1-R2-N1`; reviewer Fable 5.2
  (`claude-fable-5-2`), effort high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. Remainder of
  `09R-P05-D1-R1-F2` item 3.
- **Classification:** actionable, low. The two refusals the plan most wants shown (budget, resource outside the
  unit) would render as a raw code.
- **Evidence:**
  - D1.4: "for every code a reader can meet … The list is the codes the schema and persistence write". The 23 rows
    match every `room.*` literal and `unit.archived` in the tree (checked by grep).
  - A turn's reason also comes from admission. `application/workflow/room_turns.rs:171-186` settles a turn with
    `BindingOutcome::Refused(reason)`, `RoleRefused(refusal).kind.code()` and `Failed(reason)`, and
    `message_admission.rs:450-497` produces: `input_rejected`, `key_conflict`, `admission.resource_outside_unit`
    (`app_error.rs:214-220`), `budget.unit_exhausted`, `budget.goal_exhausted` (`:252-265`),
    `knowledge.trigger_above_ceiling` (`:297`), and eight `workflow.role_*` codes (`domain/entities/department.rs:
    228-239`). None has a row, so each renders "Ended (<code>)" on a refused turn.
  - README design 7 ("Unit and goal budget checks also apply") and 8 ("An agent whose published dependencies are
    unavailable here cannot run; show the refusal") make the budget and resource refusals reader-facing.
  - The coverage test scans the migration and `persistence/workflow/room_*.rs` for `room.` and `unit.archived`. Codes
    are also written from `application/workflow/room_turns.rs:155-157, 192`, `persistence/workflow/token_budget.rs:336`,
    `persistence/department/archive.rs:135, 143` and `application/app_error.rs:269-270`, and the admission codes have
    other prefixes. A code added in any of those would pass the test and fall to the fallback.
- **Needed:** rows for the admission codes (the budget pair and the resource refusal in plain words; the role
  refusals may share one row), a fallback that does not say "Ended" on a refused turn, and a coverage test built on
  the producers: the `classify` outcomes and the code functions above, and a scan of `src/` and the migration, not
  one directory and one prefix.
- **Instruction lesson:** to list "every code", start from the functions that write the column and follow their
  arguments; a prefix search finds only the codes named after the feature.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R2`. 2026-11-27 `09R-P05-D1-R3`: rows, the by-state fallback and the role set resolved in decision r3 (D1.4; all 23 + 14 codes now have text). The coverage test's scan was replaced by a pattern list that misses existing writes → `09R-P05-D1-R3-F2`.

## 09R-P05-D1-R2-F2 — The final `access` event is sent on any `readable_inbox` failure, and `sse-close` then stops the page for good

- **Context:** as `09R-P05-D1-R2-F1`. New in r2 (answer to `09R-P05-D1-R1-F6`).
- **Classification:** actionable, low. One sentence in the decision and one assertion.
- **Evidence:** "at the next wake `readable_inbox` fails; the stream sends one final `access` event … so the page does
  not reconnect". `readable_inbox` returns not found for a lost grant and also passes through any persistence error
  (`use_cases/thread/inbox.rs:114-128`, the `?` on both reads); the stream tests only `is_err()` (`routes/ui.rs:648`).
  Today a transient failure ends the stream and the browser reconnects, which is the recovery the handler's comments
  rely on. With r2 as written the same failure tells a member "You are no longer a member of this room.", removes
  the composer and, through `sse-close` (run: one connect, no retry, `logs/d1-r2-reviewer-browser-probe.txt`), never
  reconnects.
- **Needed:** send `access` only for the definite refusals (`NotFound`, `Forbidden`); end the stream without it for
  any other error, as today. Add to `room_stream_`: a failing read that is not a refusal ends the stream with no
  `access` event. Say whether a desk thread's stream sends the event too, and with what wording.
- **Instruction lesson:** when a decision turns "the stream ends" into a terminal signal, name the error kinds that
  earn it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R2`. 2026-11-27 `09R-P05-D1-R3`: resolved in decision r3 (failure modes: `access` only on `NotFound`/`Forbidden`, any other error ends the stream as today; asserted in `room_stream_` with a failing reader; desk wording stated).

## 09R-P05-D1-R2-F3 — The per-turn history note counts exchanges, and the copy says messages

- **Context:** as `09R-P05-D1-R2-F1`. New in r2 (answer to `09R-P05-D1-R1-F5`).
- **Classification:** actionable, low (copy and one field comment).
- **Evidence:** D1.4: "Answered from recent history; N earlier messages were left out." with N =
  `frozen_preparation.history.omitted_eligible`. That number is the agent's eligible history exchanges minus the
  selected ones (`persistence/workflow/agent_history/selection.rs:96-99`: `count - selected.len()`), each an
  input/output pair of that agent's own history, not a count of room messages. `frozen_preparation` is nullable and
  its payload can expire (`payload_retained`, `payload_expired_at`, migration `:14704-14706`), so the count can be
  absent for an older turn.
- **Needed:** word the note without a message count ("earlier history was left out", or "N earlier exchanges"), and
  state that an absent preparation shows no note. Keep the fixture (the p04 history test) and assert the copy.
- **Instruction lesson:** read how a stored number is computed before putting its unit in user copy.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R2`. 2026-11-27 `09R-P05-D1-R3`: resolved in decision r3 (D1.4: no count, `history_omitted: bool`, no note without a retained preparation, both asserted).

## 09R-P05-D1-R2-S1 — Smaller points on decision r2 (non-blocking)

- **Context:** as `09R-P05-D1-R2-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. No engine fixture puts a room run on a review wait today (no room test reads `workflow_decisions`); my R1 text
     wrongly implied one exists. It has to be built. If the open decision then sits on a child of the turn's run,
     the `child_run` row would show "Waiting" and hide it: say that this outcome reopens the table.
  2. The table has no row for `waiting`/`decision` with no unsubmitted decision (the moment after submission). State
     it (`AwaitingReview` without a link, from `from_run`), so the per-row unit test covers it.
  3. D1.3 fills bubble chips from a batch over the page's 200 messages; D1.5 says page and stream both call
     `room_thread_parts` (newest 50 with turns). Say which read fills the bubbles at page render.
  4. The older management page lists both kinds, and its `DELETE` route and row actions have no rule: say whether a
     room row offers delete, and that its edit goes to `/ui/rooms/{id}` with no simulate action.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R2`. 2026-11-27 `09R-P05-D1-R3`: items 1–3 adopted in decision r3 (review fixture built in B1 with a reopen rule; the submitted-decision row; `room_entries` as the one projection). Item 4 answered by refusing `DELETE` for a room, which contradicts p01 → `09R-P05-D1-R3-F1`. Closed.

## 09R-P05-D1-R3-F1 — r3 makes the delete route refuse a room; p01 accepted room deletion on that path

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D1-R3` on decision r3
  (`logs/09R-P05-D1-r3-decision-text.md`, sha256
  `2a725a19b50ec5460520cf059eb86baf4d28c5629c8f8fd5ba39dfd7520f17b2`), base `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`; note `09R-P05-D1-R3-N1`; reviewer Fable 5.2
  (`claude-fable-5-2`), effort high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. New in r3 (answer
  to `09R-P05-D1-R2-S1` item 4).
- **Classification:** actionable, low. One inventory cell; as written it removes an accepted operation from the
  product and adds a guard in the route only.
- **Evidence:**
  - r3 inventory: "`DELETE .../{id}`: desks (refuses a room; room deletion is not part of 05A, a room ends with its
    unit's archive)".
  - Plan 01 item 2: "Creation, roster edits, settings and deletion use 06's `manages_unit` on the owning unit … Use
    ordinary channel use cases/ports with room-specific commands rather than HTTP-only guards." Item 5: "Deletion
    remains conservative when messages, runs or bindings are retained".
  - p01 as accepted (`phases/p01/docs/TASK.md:194-197`): "Settings and delete stay on the generic `update_channel` /
    `delete_channel` paths … Delete keeps the conservative retained-history refusal; roster and grants cascade", with
    the audit transition `room_deleted` and tests (`room_tests.rs:1396`, `room_turn_tests.rs:1216`).
    `delete_channel` (`use_cases/channel.rs:686-712`) accepts either kind.
  - That route is the only place the product deletes a channel today, so after B1 a room could not be deleted from
    the UI at all, and the stated reason ("a room ends with its unit's archive") is not what the plan says.
- **Needed:** keep deletion for a room through `delete_channel`. Either the room settings page carries the control
  (a `DELETE` or `POST …/delete` under `/ui/rooms/{id}`, room wording in the confirm, the conservative refusal shown
  as a form error) and the older page's room row links to settings, or the older route stays "both" for `DELETE`
  with a kind-worded confirm. Add the route to D1.2 and to `room_routes_`.
- **Instruction lesson:** before a decision refuses an operation for one kind, check whether an earlier phase
  accepted that operation for it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R3`. 2026-11-27 `09R-P05-D1-R4`: resolved in decision r4 (inventory: `DELETE …/{id}` serves both kinds through `delete_channel` with a kind-worded confirm, room rows carry Delete; D1.2 `POST /ui/rooms/{id}/delete` from the settings page; `room_routes_` covers both paths with the `room_deleted` audit and the outsider refusal). Copy point in `09R-P05-D1-R4-S1` item 1. Implementation pending.

## 09R-P05-D1-R3-F2 — The coverage scan's pattern list misses most of the forms reason codes are written in

- **Context:** as `09R-P05-D1-R3-F1`. Remainder of `09R-P05-D1-R2-F1`.
- **Classification:** actionable, low. The table is complete today; the guard that is meant to keep it complete is
  narrower than the sentence that describes it.
- **Evidence:**
  - r3: the scan looks for "`BindingOutcome::Refused("…")` / `Failed("…")`, `TurnPrecondition` reasons, the third
    argument of `settle_turn` / `cancel_room_turns`, and SQL `reason = '…'`, `stop_reason = '…'` and
    `cancel_room_turns(…, '…')` literals", and concludes "a code added by any producer has to be worded".
  - Writes those patterns do not match, all present today:
    - migration `:22188-22190` (`CASE WHEN paused THEN 'room.paused' … THEN 'room.unavailable' END`), `:22263`
      (`closed_why := 'unit.archived'`), `:22283` (`COALESCE(discussion.stop_reason, 'room.discussion_closed')`),
      `:22322-22324` (`why := CASE … 'room.deadline' … 'room.turn_limit' … 'room.busy'`), `:22352-22353`
      (`reason = CASE NEW.state WHEN … THEN 'room.no_reply' … 'room.replied' ELSE 'room.publication_failed'`),
      `:22368` (`… 'room.run_failed' ELSE 'room.run_cancelled'`), and `:22159`, `:22167` where the code is an argument
      on its own line;
    - `persistence/workflow/room_turns.rs:589-609` (`settle_explained`: `return Ok(Some("room.stale_binding"))`,
      `"room.actor_unauthorized"`, `"room.unavailable"`, `"room.paused"`).
  - Eleven of the 23 `room.*` codes are written only in those forms (`unavailable`, `discussion_closed`, `turn_limit`,
    `busy`, `no_reply`, `replied`, `publication_failed`, `run_failed`, `run_cancelled`, `stale_binding`,
    `actor_unauthorized`), so deleting any of their rows would leave the test green.
  - r2's plain literal search found all of these; r3 dropped it.
- **Needed:** the union. Keep the producer part (the role set, the named constants, the `classify` and `settle_turn`
  arguments) and add back a plain search of every non-test `src/**/*.rs` file and the migration for quoted
  code-shaped literals (`room.<word>`, `unit.archived`), so every form is covered without listing syntax. State one
  counterfactual in the plan: removing the row of a code written only in a `CASE` fails the test.
- **Instruction lesson:** a source scan is as good as the forms it lists; prefer the widest literal search and narrow
  by the table, not by syntax.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R3`. 2026-11-27 `09R-P05-D1-R4`: resolved in decision r4 (the producer part kept, plus a whole-literal search of non-test `src/` and of single-quoted literals in the migration, with two named counterfactuals). Checked: each of the 23 codes is found by at least one part, and no other whole-value `room.*` literal exists in non-test `src/`. Two refinements in `09R-P05-D1-R4-S1` items 2 and 3.

## 09R-P05-D1-R3-S1 — Smaller points on decision r3 (non-blocking)

- **Context:** as `09R-P05-D1-R3-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. The shared role row says "No one in the department can fill a role the workflow needs". That is wrong for
     `role_ambiguous`, `role_too_many`, `role_depth_bound` and `role_wrong_kind`. "A role the workflow needs could
     not be filled" is true of all eight.
  2. The stream handler also serves direct conversations; give the `access` wording for that case, so a direct
     thread does not say "desk".
  3. The shared `access` event changes existing behaviour: `ui_stream_tests.rs:105-109` asserts that a revoked stream
     yields nothing more before closing, and the `direct_thread_ui_revocation_` family covers the same handler. Add
     that family to the regression list and say the existing assertion becomes "one `access` event, then closed".
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R3`. 2026-11-27 `09R-P05-D1-R4`: items 1–3 adopted in decision r4 (role row reworded; direct-conversation wording; the `expect_closed` contract change stated and the direct revocation family added). Closed.

## 09R-P05-D1-R4-S1 — Points on decision r4 for the build (non-blocking)

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D1-R4` on decision r4
  (`logs/09R-P05-D1-r4-decision-text.md`, sha256
  `daf5628fd4100dda62184bcd715fe9e5504bf9d947d3d8db65860bf2a737588d`), base `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`; note `09R-P05-D1-R4-N1`; reviewer Fable 5.2
  (`claude-fable-5-2`), effort high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** optional for the gate; none changes a contract. I will look at item 1 at the B1 review.
- **Suggestions:**
  1. The delete confirm says the room's threads are deleted ("Delete this room and its threads?"). `delete` refuses a
     channel that has any thread, schedule, run or non-member binding (`persistence/channel.rs:533-547`), so a room
     with a thread is never deleted and the confirm promises what cannot happen (the desk confirm at
     `pages/channel_settings.rs:353` has the same flaw today). Word it as "Delete this room? A room with
     conversations cannot be deleted." or similar. The refusal text reads "This channel has retained conversations
     …"; on a room page it should say room, and `room_routes_` should cover the refusal for a room with a thread.
  2. The whole-literal search covers Rust literals in `src/` and single-quoted literals in the migration. A code
     written inside a SQL string in a Rust file in a `CASE` would be seen by neither. None exists today (the seven
     SQL-embedded codes in `src/` are all `reason =`, `stop_reason =` or `cancel_room_turns` arguments). Running the
     single-quoted search over non-test `src/` as well closes it.
  3. `room.unavailable` is also written in the migration (`:22190`), so it is not "written only in
     `settle_explained`". For a Rust-only counterfactual use `room.stale_binding` or `room.actor_unauthorized`.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D1-R4`.

## 09R-P05-B1-R1-F1 — The member picker shows late answers: a dismissed list reopens, Enter is swallowed or picks a member, and no second page is ever asked for

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; batch review `09R-P05-B1-R1` of p05 B1 (05A),
  artifact digest `a1b0434e3d56da2755eeb74bac9d8dede4ea43b3a578e4a5a5757f3f6c3f9da8`, base HEAD `a2884c8d`, review
  base p04 `727dabd7…5c58`; gate decision r4 (`logs/09R-P05-D1-r4-decision-text.md`, sha256 `daf5628f…588d`);
  coordination r23 (`8669c198…9ead`); note `09R-P05-B1-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort
  high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** actionable, low. Reproduced in a browser; needs a slow answer or fast typing, and the result is
  visible before a send.
- **Evidence:**
  - `src/adapters/http/pages/room_composer.rs:203-225` (`lookup`): each `input` arms a 100 ms timer and then
    `fetch`es; nothing ties an answer to the lookup that is current. The early return at `:205` (no `@token`) closes
    the list but does not clear the armed timer; `closeList` (`:165`) and `choose` (`:226`) do not cancel a pending
    lookup; every answer ends with `list.hidden = false` (`:219`). The request is
    `area.dataset.directory + '&q=' + …` (`:208`): `after` is never sent and `data-next`
    (`pages/room_timeline.rs:308`) is never read.
  - Probe on the dumped fixtures of this digest, Chromium (`logs/b1-r1-reviewer-picker-probe.txt`, script included):
    1. two lookups answered out of order (`@h` after 700 ms, `@hel` at once): the list first shows the `hel`
       answer, then is replaced by the late `h` answer while the box says `@hel`;
    2. Escape while a lookup is in flight: the list was not yet open, the late answer opens it, and the next Enter
       inserts `@helper ` instead of sending (`sendsAfterOneEnter: 0`);
    3. `hi @a` and a space within the 100 ms debounce: the directory is still asked for `a`, the list opens with no
       `@token` in the box, the first Enter does nothing visible but close it, the second sends;
    4. no request carried `after` in any case.
  - Requirements: 05A item 3 ("a bounded, paginated member picker… Keyboard navigation, accessible names, focus,
    escape and selection must work"); D1.6 ("with it closed, Enter still sends as today", "Escape closes");
    `src/adapters/http/AGENTS.md` ("Tests must cover… two reads completing out of order whenever a new live or
    partial-page update protocol is introduced"). A room holds up to 64 members (`MAX_ROOM_MEMBERS`) and a page is 20,
    so a bare `@` in a larger room lists 20 with nothing saying more exist.
  - `scripts/tests/room-composer-browser.mjs` answers every directory request at once with one body, so none of
    this can fail there.
- **Needed:** make an answer apply only if it belongs to the newest lookup and the `@token` it was asked for is
  still at the caret (a sequence number or `AbortController`); cancel the timer and the pending lookup when the
  token goes, on Escape and on selection. Reach later pages (fetch `after=data-next` when the last option is
  reached or scrolled to, or a "More…" row). Add browser cases: a late older answer is ignored; Escape during a
  pending lookup stays closed and Enter then sends; a second page is requested and its options are selectable.
- **Instruction lesson:** a client that fetches on input needs the same ordering test as a server-pushed fragment;
  the repository rule covers "partial-page update protocol", and the gate's browser list did not name it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2` (digest `76338968…a627b`): resolved. `lookup` now cancels the pending lookup first (sequence number, timer, `AbortController`), an answer applies only while its query is still the token at the caret (`stillAsked`), Escape, selection and focus loss cancel, and `fetchPage`/`loadMore` request `after=` from `data-next` on ArrowDown past the last option or on scroll. Checked: my R1 probe on the R2 fixtures shows all three cases gone (`logs/b1-r2-reviewer-browser-run.txt`); the browser test has the late-answer, finished-token, paging and Escape-while-pending cases and passes in my run; A recorded four counterfactuals for them (`logs/09R-P05-B1-R2-browser.txt`).

## 09R-P05-B1-R1-F2 — The "failure that is not a refusal" stream test never reaches the code that tells a refusal from a failure

- **Context:** as `09R-P05-B1-R1-F1`. Implementation check of `09R-P05-D1-R2-F2`.
- **Classification:** actionable, low. The production code reads correctly; the assertion the gate promised does not
  constrain it.
- **Evidence:**
  - Gate r4 verification plan: "a `readable_inbox` failure that is not a refusal (a stand-in reader returning a
    database error) ends the stream with no `access` event [R2-F2]".
  - The test `room_stream_a_failure_that_is_not_a_refusal_ends_without_an_access_event_and_a_desk_says_desk`
    (`src/adapters/persistence/workflow/room_stream_e2e_tests.rs:231-246`) installs `FailingActivity` (`:200-229`),
    a `ThreadActivityReader` whose `thread_runs` fails.
  - In `thread_message_stream` that error lands in `Err(_) => { warn!(…"Thread activity query failed"); return; }`
    (`src/adapters/http/routes/ui.rs:759-762`), which never calls `is_refusal`. The four places that do
    (`ui.rs:742`, `:750`, `:778`, `:807`: the room parts, `readable_inbox` twice, the messages read) are reached
    only with refusals in every test (`NotFound` after a roster or company removal).
  - So changing `is_refusal` (`routes/ui_room_stream.rs:16-18`) to return `true` for every error, the defect R2-F2
    described, leaves all tests green. There is no unit test of `is_refusal` either (searched `src/`).
- **Needed:** fail one of the four classified reads with a non-refusal error and assert the stream closes with no
  `access` frame: for example a `ThreadUseCases` built over a persistence stand-in whose inbox or roster read
  returns `AppError::Database` after the first frame. Record the counterfactual (`is_refusal` → `true` fails it).
  A unit test of `is_refusal` over each `AppError` kind is a cheap addition, not a replacement.
- **Instruction lesson:** when a stand-in is chosen, name the branch it enters; "a stand-in reader" fitted two
  different readers and only one of them reaches the classifier.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved. `room_stream_a_database_failure_in_the_room_read_ends_without_an_access_event` drops `room_threads` after the first frames, so `room_thread_parts` (a classified read) fails with a database error and the stream closes with no frame; `room_stream_only_not_found_and_forbidden_are_refusals` pins the classifier. Both pass in my run; A's counterfactual (`is_refusal` → `true`) fails both, the stream test at `expect_closed`, which shows the classifier is reached (`logs/09R-P05-B1-R2-f2-counterfactual.txt`).

## 09R-P05-B1-R1-F3 — Nothing asserts that a room message cannot settle a review

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** actionable, low. No path that would do it was found by reading; the criterion has no
  assertion.
- **Evidence:** 05A item 5: "Review/approval uses the existing decision UI and cannot be settled merely by writing
  an approval-sounding room message." Gate r4 D1.4: "No room message settles a decision (asserted)."
  `room_ui_awaiting_review_links_the_decision_for_its_reviewer_only`
  (`src/adapters/persistence/workflow/room_ui_e2e_tests.rs:328-393`) ends after reading the chips; no test posts
  into the thread while the decision is open (searched the `room_*` test files for a post after the decision and
  for `submitted_at`). TASK's mapping has no row for it.
- **Needed:** in that fixture, have the reviewer post "Approved, go ahead" into the thread (plain, and as a reply
  to the request); let the engine run; assert the decision is still unsubmitted, the turn still shows "Awaiting
  review" with the reviewer's link, and no reply was published.
- **Instruction lesson:** a "(asserted)" in a decision needs its own row in the acceptance mapping, or it is lost.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved. The reviewer posts an approval plainly and as a reply to the request through `/ui/reply`; after the intents drain the decision is unsubmitted, the agent published nothing, both posts are stored and the chip still links the decision for the reviewer. Passes in my run. A's side observation (two identical bodies stored once) is `09R-P05-B1-R2-S1` item 1.

## 09R-P05-B1-R1-F4 — No test reaches the new room routes with another company's room

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** actionable, low. By reading, every route loads the room by `(company_id, id)` after
  `readable_company`, so I expect not found; the repository rule asks for the test.
- **Evidence:** `src/adapters/http/AGENTS.md:25-26`: "Tests must attempt a valid id belonging to another tenant
  for every new detail, nested, download, and mutation route." The test site has one company:
  `room_http_e2e_tests.rs:163-169` creates `member`, `admin` and `outsider` all with
  `account(pool, company, …)`, and `outsider` is "a plain company member on no roster" (`:90-91`). No `room_*`
  test creates a second company (searched for a company insert or `create_company`).
  New routes with a caller-supplied room or thread id: `GET /ui/rooms/{id}`, `POST …/settings`, `…/members`,
  `…/members/remove`, `…/actor`, `…/delete`, `GET …/members/directory`,
  `POST /ui/rooms/{room}/threads/{thread}/pause` and `/resume`.
- **Needed:** one `room_routes_` case with a second company and its owner: each route above with company A's room
  id, once under the caller's own `company_id` and once under A's, answers not found (or the existing refusal for
  a company the caller cannot read) and changes nothing; pause and resume also with A's thread id under B's room.
- **Instruction lesson:** "outsider" in a verification plan should say whether it means outside the room or
  outside the company; the rule needs the second.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved. `room_routes_another_companys_room_and_thread_are_not_found_and_unchanged` builds a second company and owner and requests every new route with company A's room (and A's thread under B's own room) under both company ids: 404 each, name, roster, pause state and audit unchanged. Passes in my run.

## 09R-P05-B1-R1-F5 — Room refusal banners rewrite the person's own input ("help-desk" becomes "help-room")

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** actionable, low. Wrong text on a refusal the person has to act on.
- **Evidence:** `src/adapters/http/routes/ui_rooms.rs:265-279`: `refusal_text` passes every `BadRequest` and
  `Conflict` message through `room_words`, which replaces the substrings `channel`, `desk` and `Desk` with room
  anywhere in the text. Two of those messages quote what the person typed:
  - `use_cases/channel.rs:875-878`: "Invalid desk address '{slug}': use lowercase letters, digits and inner
    hyphens." → for `Help_Desk` the banner reads "Invalid room address 'Help_Room': …";
  - `persistence/channel.rs:187-189`: "Address '{slug}' is already in use by a desk, person or agent in this
    company." → creating a room at `help-desk` when a desk holds that address reads "Address 'help-room' is
    already in use by a room, person or agent in this company." The address is not the one typed, and the holder
    is named a room when it is a desk.
  Used by create (`:433`), every settings refusal (`:245`), delete (`:593`) and pause (`:678`). The tested case
  (`room_routes_e2e_tests.rs:208`, slug `not-a-slug!`) contains none of the three substrings.
- **Needed:** do not rewrite finished text. Word the shared messages by kind at the source (the validators already
  take a `SlugKind`; the address conflict can say "is already in use in this company" or name desks and rooms), and
  keep `refusal_text` to choosing words for the typed variants. Add a case with `desk` in the typed address.
- **Instruction lesson:** kind-wording belongs where the sentence is built; a substring replace on a sentence that
  quotes input changes the input.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved. `room_words` is gone; `ChannelWrite::normalize(kind)` words the refusals by kind (`SlugKind::RoomAddress`, `RoomAlias`), the address conflict names "a desk, room, person or agent", the delete refusal names the kind, and `refusal_text` shows messages as written. Cases asserted: `Help_Desk` → "Invalid room address 'help_desk'…", and `help-desk` held by a desk echoed unchanged. No test still asserts the old copy (searched). Passes in my run with `use_cases::channel`, `ui_channels`, `desk_wording_`.

## 09R-P05-B1-R1-F6 — An agent's reply shows no reply linkage; recorded as a deviation, with no agreed disposition

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** actionable, low: a decision is needed (build it, or have the limitation agreed and
  documented), not necessarily code in B1.
- **Evidence:**
  - 05A item 4: "Timeline entries show the actual author, reply linkage, mentions and per-agent state". 02B item 2
    (`plan/09-rooms/02-mentions-and-addressed-messages.md:46-47`): "An agent's response naturally replies to its
    triggering message; this never implicitly wakes the prior author."
  - The read takes the target only from `workflow_message_intents.reply_to_message_id`
    (`src/adapters/persistence/room_timeline.rs:67-83`). An agent reply's intent is written with that column
    `NULL` (`persistence/workflow/room_reply.rs:281-292`), so the most common reply in a room, the agent's, renders
    with no "Replying to". With two requests open in one thread a reader cannot tell from the reply bubble which it
    answers; the only pointer is the "Replied" chip under the request.
  - TASK "Deviations and stand-ins" records it ("Agent replies store none, so an agent reply shows no 'Replying
    to'"); gate r4 D1.3 does not exclude agent replies, and COORDINATION r23 carries no notice about it.
  - The trigger is known where the reply is published (`continue_on` reads the source intent, whose `message_id`
    is the request), so the fact can be stored without making the reply a request for a turn.
- **Needed:** either store the trigger on the agent reply (a display-only fact that `room_enqueue_turns` does not
  treat as addressing; the 02B sentence already says it must not wake the prior author) and render it with a test
  on an engine-produced reply; or record an agreed limitation in COORDINATION for p06's documentation, with the
  plan sentence it leaves unmet.
- **Instruction lesson:** a deviation from a plan sentence recorded only in TASK is still an open gap until the
  owning scope accepts it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved by building it. `workflow_message_intents.responds_to_message_id` (init migration, deferred NO ACTION FK like its sibling) is set by `continue_on` to the source intent's message; the timeline target is `COALESCE(reply_to_message_id, responds_to_message_id)`; `room_enqueue_turns` and addressing still read `reply_to_message_id` only. Asserted on an engine-produced reply: "Replying to <owner>" linking the request, no addressee, no extra turn. Both writers of the table use column lists (swept). Passes in my run.

## 09R-P05-B1-R1-F7 — Two reads are wider than the gate and the persistence rule say

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** actionable, low. Small today; one is a stated repository rule, the other a stated bound that
  TASK reports as met.
- **Evidence:**
  - `GET /ui/rooms` (`src/adapters/http/routes/ui_rooms.rs:302-311`) calls `ChannelUseCases::room_members` once per
    listed room to count members; each call re-authorizes the viewer (`get_readable_channel`, then
    `get_company_channel` for a manager, `use_cases/channel.rs:706-734`) and reads the roster. The list has no page
    size. `src/adapters/persistence/AGENTS.md:183`: "Replace per-parent query loops with bounded batch reads."
  - Gate r4 D1.3 and D1.5: "`room_discussions` gains a `limit`", "a wake reads at most … 20 discussions".
    `room_thread_parts` (`use_cases/thread/reads.rs:228-235`) still calls the unchanged read
    (`persistence/workflow/room_turns.rs:779-818`: usage aggregate over the thread's discussions, `LIMIT 50`, then
    the turns of all 50) on every wake and on every page, and truncates to 20 in memory. TASK says "the read stops
    at the limit"; it stops at 50.
- **Needed:** one batched read of roster counts for the listed rooms (the list read can carry the count); pass the
  panel limit into `room_discussions` (limit + 1 to keep the "newest 20" notice), or record why 50 is kept and
  correct the TASK line.
- **Instruction lesson:** when a decision names a bound, the mapping should name where the bound is applied.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: resolved. `list_room_rows` fills `RoomRow.members` from one `room_member_counts` read; `room_discussions` takes a limit applied in SQL (`ORDER BY state <> 'open', created_at DESC … LIMIT $4`) and the panel asks for 21. TASK corrected.

## 09R-P05-B1-R1-S1 — Smaller points on B1 (non-blocking)

- **Context:** as `09R-P05-B1-R1-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. The discussions panel is a `<details>` that the stream replaces whole (`outerHTML`, out of band) whenever its
     text changes, so a panel a reader opened closes itself on the next update. Keep `open` (swap the inner list,
     or carry the state).
  2. The stream test's turn transition is also announced by the run's own trigger and the message commit, so it
     does not show the `room_turns` or `room_discussions` triggers working alone; only `room_threads_activity`
     (the pause) is isolated. A turn refused with no run (`room.unavailable`) arriving on an open stream would
     isolate the `room_turns` triggers.
  3. The pause banner has two writers on one element: the route's response and the stream's fragment. With two
     people toggling within one round trip, a late response can leave a stale banner that the per-connection digest
     then does not correct. Letting the stream be the only writer (`hx-swap="none"` on the form, errors aside)
     removes the case.
  4. The thread-list column's room strings ("No threads in this room yet…", "Start a new thread in this room",
     "Edit Room") sit outside every region the wording test scopes. I checked the dumped room page by hand: "desk"
     appears only in the sidebar group and "New Desk". A `data-kind` on that column would bring it under the test.
  5. `refused_room_state` (`routes/ui.rs:230-236`) says "that member is no longer in the room" for every span that
     fails, including one whose offsets no longer match the text; and the gate's copy named the handle.
  6. The delete refusal for a room that has a thread is not requested through the settings route
     (`09R-P05-D1-R4-S1` item 1, last sentence).
  7. Evidence identity: `09R-P05-B1-focused-R2.txt`, `-fmt-R1.txt`, `-sqlx-prepare-R1.txt` and
     `-stack-budget-R1.txt` are older than the clippy edits (`-clippy-R2.txt`), while the manifest names the frozen
     digest for all of them. My runs on the frozen digest reproduce the families, fmt and sqlx results; the stack
     budget was not re-run by me.
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R1`. 2026-11-27 `09R-P05-B1-R2`: closed. Items 4, 5, 6, 7 adopted (thread column under the wording test for both kinds; each dropped mention named with its reason; the delete refusal for a room with a thread asserted; R2 logs taken on the R2 tree). Items 1, 2, 3 not adopted, with reasons in TASK; item 3 is recorded as a known display-only limitation. Accepted as optional.

## 09R-P05-B1-R2-S1 — Points from the recheck (non-blocking)

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; recheck `09R-P05-B1-R2` of p05 B1 (05A), artifact
  digest `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`, base HEAD `a2884c8d`; coordination r23
  (`8669c198…9ead`); note `09R-P05-B1-R2-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** optional for B1. Item 1 needs an owner before the final gate.
- **Suggestions:**
  1. A's observation while writing the F3 test: two posts with the same text by the same author, one plain and one
     as a reply, were stored once and both answered 200. I could not explain it by reading and did not reproduce it
     (that needs a test in the tree). What I ruled out: each application send gets a fresh key
     (`use_cases/thread/ingest/canonical.rs:165`, `Uuid::new_v4()`); a redelivery is recognised only by the same
     provider key (`persistence/thread/inbound.rs:170`, `:524-539`); no unique constraint on `messages`,
     `thread_messages` or `workflow_message_intents` involves content; `ingest/policy.rs` has no content guard. The
     store path predates B1 and desks use it too. If it is real, a person's second identical post is lost behind a
     success response, so p06 should pin it: post the same text twice through `/ui/reply` in a room and in a desk
     and assert two stored messages, or find what merged them. A coordination item for p06 would keep it from being
     lost.
  2. `send_reply` and the compose handler fall back to "The desk rejected this message." when an ingest returns no
     thread and no reason (`routes/ui.rs:1121`, `:1291`); on a room pane that says desk. Use `inbox_kind_word`.
  3. `loadMore` sets `loading` and returns without clearing it when its answer is dropped because the caret moved
     (`pages/room_composer.rs`, `loadMore`, the `if (!page) return;` line); no further page loads until the next
     keystroke. Clearing `loading` before that return fixes it.
  4. The new `workflow_message_intent_responds_to` key has the same shape as `workflow_message_intent_reply_to`
     (deferred, NO ACTION), whose deletion behaviour `tenant_fk_small_settled_reply_intent_survives_channel_and_company_deletion`
     pins. No test deletes a channel or company holding an agent reply with `responds_to_message_id` set; the same
     test with that column filled would cover the sibling.
  5. The stack budget for `room_` on this digest is a FAIL in the manifest: one engine-progress timeout in
     `room_discussion_limits_a_branching_cycle…`, the test 09R-C005 item 3 already names for p06; it passes alone at
     2 MiB. Not an overflow. p06 should not inherit it as "passed".
- **Resolution history:** 2026-11-27 raised at `09R-P05-B1-R2`.

## 09R-P05-D2-R1-F1 — The room email route depends on live recipient state, but the final reply's route is frozen and compared

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate review `09R-P05-D2-R1` of decision r1
  (`logs/09R-P05-D2-r1-decision-text.md`, sha256
  `35acc757ef783063cea3ae7e1511ffd4ba17744d01ede9e988072001ec96fb77`); base HEAD `a2884c8d`, artifact digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24 (`e368e1b9…67b2`); note
  `09R-P05-D2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. No B2 code exists; evidence is by reading.
- **Classification:** actionable, medium. A new way to lose a room reply, and the delivery recheck's stated reason
  is not the one the code would give.
- **Evidence:**
  - D2.3 puts condition 3 (requester on the roster now, email identity verified and bound, level sufficient) inside
    `reply_target_on`, which then returns `RoomReplyEmail` or `ReplyInternal`.
  - A final reply's route is frozen when the proposal is staged (`persistence/workflow/channel_reply_completion.rs:314`,
    `route_snapshot`) and re-derived and compared in `validate_on`
    (`persistence/workflow/channel_reply_publish_authority.rs:76-87`: `final_reply_route_on` → `reply_target_on`;
    any difference is `SourceUnavailable`). `validate_on` has two callers: `publish_final_reply`
    (`channel_reply_publish.rs:96`) and `admission_on` (`channel_reply_delivery.rs:60`).
  - So, with condition 3 in the route: (a) between staging and publication (an approval wait can be long) a level
    change, an email change or a verification change of the requester, in either direction, makes the routes
    differ and the publication is refused. The room loses the reply for every member; the decision's failure mode
    says "no email planned (internal entry only)". Today a room route is constant, so this failure does not
    exist. (b) At delivery, a removed or lowered requester makes the re-derived route `ReplyInternal`, so
    `admission_on` refuses through `refused()` = `WorkflowRevoked` (`channel_reply_delivery.rs:82-90`) before a
    check placed after `validate_on` is reached. D2.4 and the verification plan state `RecipientRevoked`.
  - "Affected contracts" lists `RouteTarget` "every match" but not the snapshot comparison.
- **Needed:** decide the route variant from facts that cannot change after the source is stored (source message
  facts and the run's delivery policy) and evaluate condition 3 where it may change the outcome without failing
  the reply: at planning (delivery row or none) and at delivery. Or keep the design and state what a route change
  between staging and publication does, and why that is wanted. State the cancellation reason each order gives on
  the final path. Add to the verification plan: requester's level lowered (and separately raised into eligibility)
  while a reply awaits approval → the reply is published in the room; email sent only if eligible at delivery.
- **Instruction lesson:** when a decision adds a condition to a function, list the function's callers and what
  each compares or stores from its result.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2. The route uses delivery policy, the run's own turn message (`room_turns.run_id`/`message_id`) and stored source facts; eligibility is a separate live rule at planning and delivery; an approval-wait case is planned. The validator that compares the plan with the frozen route is not named → `09R-P05-D2-R2-F3`.

## 09R-P05-D2-R1-F2 — The delivery recheck misses tool-call replies, and its lock position decides whether it deadlocks

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** actionable, medium. Authorization at an effect boundary and a new lock in a concurrent path.
- **Evidence:**
  - Coverage. Three publications reach `reply_target_on`: the final reply (`final_reply_route_on`), `message.ask`,
    and a tool or step `message.reply` (`message_routes`, `persistence/workflow/message.rs:273-275`). D2.4 names two
    admission points. A tool-call reply's delivery passes neither: `admission_on` returns `None` for a delivery
    with no published `channel_reply_decisions` row (`channel_reply_delivery.rs:27-39`), and
    `questions::delivery_refusal_on` returns `None` when the delivery is not a question
    (`channel_questions.rs:224-226`). The generic path rechecks a recipient only for `kind == "user"`
    (`workflow/message_receipts.rs:517-528`). A removed or lowered requester would still be emailed that reply.
    C004 item 4 asks for the level check on any room transport.
  - Lock position. Roster removal locks the room row `FOR UPDATE` and then deletes the roster row
    (`persistence/room.rs:263`, then the `DELETE`). The final path of `begin_part` locks the same room row
    `FOR SHARE` inside `validate_on` → `authorize_source_on` → `authorize_association_on`
    (`workflow/management.rs:78`, `workflow/association.rs:115`). If the roster row is locked `FOR KEY SHARE`
    before those (for example to answer `RecipientRevoked` ahead of the route comparison in F1), the two
    transactions take room row and roster row in opposite orders: `begin_part` holds the roster row and waits for
    the room row, removal holds the room row and waits for the roster row. Locked after them, the room row already
    orders the two and the roster lock adds nothing on that path. The generic path takes no room row lock, so
    there the roster lock is the only ordering. The removal's trigger writes `room_turns`, `room_discussions` and
    the membership grants (`migrations/20260817000000_init_schema.sql:22144-22186`); I found no `begin_part` lock on
    those, but the decision does not say so.
  - Wording. `begin_part` marks the part `sending` and commits before the provider call
    (`persistence/delivery/queue.rs:195-272`). A removal that waited proceeds at that commit, so the mail can leave
    after the removal committed. The guarantee is "admitted before the removal committed", not "sent before".
  - Test. "Competing removal vs `begin_part` in both orders" does not say how each order is forced with the real
    `begin_part` and the real `change_room_roster(Remove)`, nor what is asserted.
- **Needed:** one check reached by every delivery whose destination thread is in a room (final, question, tool or
  step reply), with a tool-call reply case in the plan. State the lock order (room row before roster row, as the
  removal takes them) and where the check sits in each path. Reword the guarantee. For the competing test, name
  the mechanism that forces each order and assert per order: cancellation reason and provider call count (removal
  first: `recipient_revoked`, zero calls; admission first: one call, removal completes), and that neither side
  ends in a deadlock or lock timeout.
- **Instruction lesson:** a decision that adds a row lock names the locks already held on that path and the order
  the competing writer takes.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: coverage, wording and competing cases resolved in decision r2 (one check behind both exits of `workflow_delivery_admission_on`; "admitted before removal"; cases a–c with tool-reply and question deliveries). The lock argument holds against `change_room_roster` (checked: `persistence/room.rs:224-300`, no run or delivery lock; the delivery path takes no settings gate). The room row lock on the generic path inverts against cancel-and-archive → `09R-P05-D2-R2-F1`.

## 09R-P05-D2-R1-F3 — Two outbound email paths from a room run do not follow the turn and are not in the decision

- **Context:** as `09R-P05-D2-R1-F1`. Read only; not executed.
- **Classification:** actionable, medium. The user decision ("emailed only to the person whose emailed message
  started that turn … no roster or thread fanout") and 05B.3 ("recipients are rechecked against current room
  membership and content policy").
- **Evidence:**
  - `message.send` with a `user` destination. `send_target_on` (`persistence/workflow/message.rs:506-523`) takes
    the run's own inbox as sender and any current company member as recipient; nothing excludes a room. The
    planner emails it whenever the run's policy is `deliver` (`application/workflow/message_planner.rs:68-83`),
    From the room address, and opens a new thread in the run's channel, the room (`EmailPlan::of`, `:216-232`).
    Email ingress always sets `deliver`, and continuation runs copy it (`workflow/room_reply.rs:276-300`). So on an
    emailed turn an agent with `message.send` can email a company member who is not on the roster, from the room
    address. The release evaluator checks that member's level, not the roster. D2.5 covers only the channel
    destination ("`message.send` to a room"). Neither the investigation nor the decision mentions the user
    destination.
  - A reply to a different source. `reply_target_on` accepts any source "in this run's scope"
    (`message.rs:568-573`), and condition 1 reads the run's policy, not the source's. A tool-call `message.reply`
    or `message.ask` naming another member's earlier emailed message in the same thread would email that member,
    who did not start the turn and may have asked for nothing.
- **Needed:** decide and state both: for a room run, refuse the user destination, or keep it in-app, or restrict
  it to the requester under the same check as D2.4; and require the reply source to be the run's own source
  message (`channel_reply_owners.message_id`) for an email, or say that email follows the answered message and
  under whose delivery choice. Add a test for each (an emailed turn; a non-roster member as `user` destination; a
  reply naming another member's emailed message; assert the deliveries).
- **Instruction lesson:** for "no fanout" decisions, list every route variant a run in that channel can produce,
  not only the one being added.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2 (condition 2: the source is the run's own turn message; `message.send` to a user from a room run refused; a case for each). Wording of the guard → `09R-P05-D2-R2-S1` item 1.

## 09R-P05-D2-R1-F4 — Nothing but the delivery flag separates an emailed request from a product post, and the flag is caller-supplied

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** actionable, low. The recipient is the poster's own verified address, so no disclosure; it
  contradicts "People's in-app posts are never emailed" and the decision's "product posts therefore never send
  email".
- **Evidence:** a product post is stored as an inbound message with an RFC Message-ID and an email sender identity
  (`use_cases/thread/ingest/canonical.rs:155-190`), so condition 2 holds for it. Condition 1 is then the only
  difference. `/ui/compose` and `/ui/reply` read `deliver` from the form (`adapters/http/routes/ui.rs:1080`,
  `:1239`, `delivery_requested` `:247-249`) and pass it on (`:1111`, `:1278`). Removing the toggle from room forms
  leaves a hand-made or stale `deliver=on` accepted. D2.1 does not say which delivery mode the API post uses.
- **Needed:** force in-app delivery for a room target on the server, in one place the three callers share
  (compose, reply, API), or store what the message arrived through and decide on that. Add a case: a product post
  and an API post with `deliver=on` supplied → no delivery.
- **Instruction lesson:** a condition meant to tell two origins apart is checked against what each origin stores.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2. Delivery is forced `in_app_only` for room posts on the shared ingress (`CanonicalMessageIngress`; its default is `Send`, `ingest/mod.rs:110`, and only `/ui/compose` and `/ui/reply` call `ingest_canonical` today); crafted `deliver=on` and API cases planned.

## 09R-P05-D2-R1-F5 — Inbound refusals: one claim does not match the code, and the two new bounces are underspecified

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** actionable, low. One item touches existence disclosure.
- **Evidence:**
  1. D2.2: removed members and non-members are refused `Unauthorized` "with today's bounce"; the plan asserts "a
     removed member → refused with bounce". `IngestRejection::bounce()` returns a bounce only for `Undeliverable`
     and `ThreadInjection` (`use_cases/thread/ingest/policy.rs:104-110`). Today `Unauthorized` is a 550 on SMTP and
     silence on Resend (`resend_api/inbound.rs:303-316`, `NotMessage`) and SendGrid (`processed: false`).
  2. `RoomNotAlone` has no stated position. `resolve_addresses` (`ingest/routing.rs:153-257`) builds candidates
     only from channels that authorized the sender; an unauthorized channel only raises a counter. Decided over
     the raw addresses, a non-member who mails a desk and copies a room address receives "A room takes mail
     addressed to it alone." and learns that the address is a room; today the desk takes the mail and the room
     says nothing. Not stated either: a single pipeline address `room+desk@` (the investigation names it as a
     gap), two rooms, a room with a person's or agent's address, an internal relay.
  3. Bounce text. `BounceInfo` (`use_cases/thread/notices.rs:102-130`) has no reason field and `bounce_cause`
     (`:294-318`) derives the sentence from the slug lists; with none it says "the message could not be routed".
     The decision gives the two sentences and lists `bounce_cause` as affected, but not how the reason reaches
     the queued bounce (its delivery key is a hash of the serialized `BounceInfo`).
  4. Standing. D2.2 says roster membership is the standing. `participant_access` also admits the company owner
     who is not on the roster (`domain/entities/channel.rs:243-252`); D2.3 condition 3 then gives that owner no
     email reply. The widened `authorize_thread_injection` also applies to an internal relay from a roster agent.
- **Needed:** correct item 1 and choose (bounce or not for a removed member; the assertion follows). Decide
  `RoomNotAlone` over authorized candidates, list the address forms it covers, and add a case: a non-member mails
  desk and room → the desk accepts, nothing discloses the room. Say how the reason is carried and assert the
  bounce body's sentence and that no directory is listed. Say what the owner gets, and whether relays are meant.
- **Instruction lesson:** "unchanged" and "today's" claims in a decision cite the line that shows it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2. `Unauthorized` stays silent with no-bounce assertions; `RoomNotAlone` is decided over authorized candidates with the address forms listed and a non-member desk+room case; `BounceInfo.cause`; standing for person principals through `participant_access`, the same rule as eligibility, so the owner is treated consistently.

## 09R-P05-D2-R1-F6 — The idempotency design leaves the comparison, the order and the proof open

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** actionable, low.
- **Evidence:**
  1. Comparison. The existing redelivery check compares `canonical_message_hash`
     (`persistence/thread/message.rs:401-450`): author, participants, subject, bodies, reply headers. It does not
     cover mentions. `recognise_redelivery` rebuilds the write with the stored thread
     (`persistence/thread/inbound.rs:312-317`), so the same key with a different `thread_id` and the same text is
     a duplicate and answers with the other thread's ids. The decision compares "the stored clean text and
     mentions" and does not say where.
  2. Order. Preflight runs before the commit sees the key: roster validation of mentions, the addressee bound and
     the thread turn limit (`ingest/routing.rs:620-715`). A retry after the hour's limit was reached, or after a
     mentioned member left, is refused instead of answered with the stored message.
  3. No competing case: two simultaneous posts with one key (root `AGENTS.md`, competing claimants).
  4. The planned assertion "same ids, one stored message" cannot tell the key from the unexplained collapse of
     identical posts on this same path (09R-C006). The decision does not say whether B2 takes C006.
  5. `uuid` is built with `serde`, `v4`, `v7` (`Cargo.toml:24`); `v5` needs `sha1_smol`, which is not in
     `Cargo.lock`. `sha2` is already a dependency.
- **Needed:** name the fingerprint (`thread_id`, `subject`, `reply_to_message_id`, `text_body`, `mentions`) and
  compare it inside the commit, under the key's lock. State the order: authority, then key lookup, then the
  checks that only a new message needs. Add: same key with a different thread → 409; two concurrent posts with one
  key → one message, both answered with it; two different keys with the same body → two messages. Say what
  happens to C006. Either list the lockfile change or derive the key with `sha2`.
- **Instruction lesson:** an idempotency decision states the fingerprint, the lookup's place in the order of
  checks, and a negative case that fails without the key.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: order, competing cases, `sha2` key and C006 disposition resolved in decision r2 (the 409 cases show the key's effect; C006 stays p06). The comparison names mention offsets, which are not stored → `09R-P05-D2-R2-F2`.

## 09R-P05-D2-R1-F7 — The From name is two free-text names joined with parentheses

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** actionable, low. 05B.2 actual-author presentation; `src/adapters/smtp/AGENTS.md:56-57`.
- **Evidence:** D2.3 sets the From name to "<actual author label> (<room name>)". The SMTP transport builds the
  mailbox through the mail library (`adapters/smtp/transport.rs:131-139`). The Resend transport writes
  `{name} <{address}>` unquoted and drops the whole name when it contains a quote, an angle bracket or a line
  break (`adapters/resend_api/transport.rs:156-162`). In an unquoted phrase a parenthesised part is a comment, and
  a comma in either name splits the header into two addresses. Both names are set by members.
- **Needed:** say how the name is built on each transport (quoted through a typed constructor, or a separator that
  needs no quoting) and what happens when it cannot be used (the author must not silently disappear). Test names
  with a comma, parentheses, a quote and a line break on the SMTP and Resend builders.
- **Instruction lesson:** a new header value built from user text names the constructor that escapes it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2 (quoted-string on Resend for every sender, typed `Mailbox` on SMTP, hostile names parsed back on both). Real-provider acceptance → `09R-P05-D2-R2-S1` item 4.

## 09R-P05-D2-R1-F8 — The verification plan leaves 05B checks without a decisive assertion

- **Context:** as `09R-P05-D2-R1-F1`. A gate pass accepts the plan, so the gaps are listed against the plan.
- **Classification:** actionable, low.
- **Evidence and needed, per item:**
  1. SendGrid: "at the route … or decoder level, whichever the existing tests reach". The bounce is queued in the
     route (`adapters/http/routes/webhooks/sendgrid.rs:93-103`); a decoder test cannot show it. Plan a signed
     request through the route that asserts the queued bounce for both new refusals, or record NOT EXERCISED.
  2. 05B.3 negatives are absent: adding a roster member creates no delivery; a mention alone creates the
     notification and no delivery. The "one delivery To the requester only" fixture should hold what could fan
     out: other roster members with verified emails, an earlier email party in the thread, a member mentioned in
     the reply, an email address in the reply body.
  3. Reply correlation is planned for a question only. Add: the requester replies by email to the agent's emailed
     reply → same thread through the mapped Message-ID, the agent is the implicit addressee, the next reply is
     emailed.
  4. Forged From: the plan has a forged display name. Add a member's address that fails DMARC on SMTP and on a
     webhook (nothing stored), and an agent's platform address as From from outside.
  5. Sibling ids on the new routes (`src/adapters/http/AGENTS.md`, "Scope the object being used"): a thread of
     another room in the same company on post, pause, resume and discussions; `reply_to_message_id` from another
     thread; a principal of another company on member delete.
  6. Failure modes without a case: identity unverified or unbound between plan and send; requester not cleared at
     planning → the entry stays, no delivery.
  7. The address directory is shared: `push_address_directory` (`use_cases/thread/notices.rs:187-232`) serves
     bounces and `_help`. Assert kind headings and the members-only room listing on a bounce directory too.
- **Instruction lesson:** each focused-check word in the plan section maps to a named case with its assertion.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: resolved in decision r2 (items 1–3, 5–7 planned as asked). Item 4 partly: forged display name and unaligned From on SMTP only → `09R-P05-D2-R2-S1` item 5.

## 09R-P05-D2-R1-S1 — Smaller points on decision r1 (non-blocking)

- **Context:** as `09R-P05-D2-R1-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. D2.4 adds a second place that decides "may this person receive this content by email". The release evaluator
     already has that rule (`workflow/knowledge_message.sql`, the `email` receiver: verified, bound identity and
     level) and already runs at freeze, publication and delivery; its header says "One evaluator". For a room
     reply it is switched off by `in_room`. Consider giving the room email its `email` receiver there and adding
     only the roster fact, instead of a parallel check that can drift.
  2. The new post route can open up to 16 turns per request and a new thread per request without `thread_id`.
     `src/adapters/http/AGENTS.md` asks for endpoint and tenant limits before database fan-out. No HTTP rate limit
     exists in the application; the thread turn limit and the discussion budgets bound an existing thread only.
     Name the bound that covers the API, or record the gap for p06.
  3. `_help` still teaches `desk+billing@` ("Send to both desks"). With `RoomNotAlone` a room in that form is
     refused; one line in the Rooms section would say so.
  4. The stored reply carries the requester's email address as a `To` participant
     (`message_planner.rs:195-205` for the desk path). Check the room thread view does not show it to the roster.
  5. The API key's Message-ID lives in the same key space as Message-IDs of mail received on the room binding. A
     member who knows another member's user id and guesses a key can pre-occupy it by email and cause a 409.
     Negligible; a distinct key prefix would remove it.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R1`. 2026-11-27 `09R-P05-D2-R2`: closed. Items 3–5 adopted, 2 recorded for p06, 1 taken as one eligibility rule for planning and delivery.

## 09R-P05-D2-R2-F1 — The room row lock on the generic delivery path inverts against cancel-and-archive

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D2-R2` of decision r2
  (`logs/09R-P05-D2-r2-decision-text.md`, sha256
  `a880e97889c8425e5bb06fcbdb188ea864b477f772b4c654e16c1b1d1b88bac4`); base HEAD `a2884c8d`, artifact digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24 (`e368e1b9…67b2`); note
  `09R-P05-D2-R2-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. No B2 code exists; evidence is by reading.
- **Classification:** actionable, low. One side fails and is retried; nothing is sent wrongly. It is a new lock
  order, and the decision says "no cycle exists".
- **Evidence:**
  - D2.4 r2: on the generic path (questions, tool or step replies) the check runs after the run `FOR SHARE`
    (`workflow/message_receipts.rs:487-493`) and takes the room's `channels` row `FOR SHARE`. That path takes no
    channel lock today.
  - Cancel-and-archive (`persistence/department/archive.rs`, `archive_department_on`) first bumps
    `settings_revision` on every channel of the subtree, rooms included (`supersede_routing_on` `:174-200`,
    `desks_of_on` `:156-168` has no kind filter). That update holds each row in a mode that conflicts with
    `FOR SHARE`. It then locks the subtree's unfinished runs `FOR UPDATE` (`cancel_room_work_on` `:116-130`,
    `CANCEL_SET` `:208-220`).
  - So: delivery holds the run and waits for the room row; archive holds the room row and waits for the run. A
    question or tool reply belongs to a live run, which is in the cancel set. The final path does not meet this:
    its run has finished and archive does not lock it.
  - The lock argument in D2.4 covers `change_room_roster` only. Against that writer it holds.
  - The lock buys nothing observable on this path. `begin_part` commits before the provider call, so with or
    without the lock a part admitted while a removal is in flight is sent just after the removal commits. Level,
    identity and membership are already read without locks under the same "admitted before" meaning.
- **Needed:** either take no room row lock on the generic path (read the roster as the other facts are read, and
  restate competing case (b) for the final path only, where the room row is already held), or keep the lock,
  name the archive order and add a competing case with cancel-and-archive that states which side fails and how
  it recovers.
- **Instruction lesson:** a lock-order argument lists every writer of the newly locked row, not only the one the
  lock is meant for.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R2`. 2026-11-27 `09R-P05-D2-R3`: resolved in decision r3. The check takes no lock; the final path keeps the room row `FOR SHARE` its authority check already takes; the generic path reads plainly; case (b) is final-path only and a generic-path race with cancel-and-archive is planned.

## 09R-P05-D2-R2-F2 — The replay comparison names mention offsets, which are not stored

- **Context:** as `09R-P05-D2-R2-F1`.
- **Classification:** actionable, low. Not implementable as written without a schema change the decision does
  not list.
- **Evidence:** D2.1 r2 compares a replay with "the key's stored message": thread, subject, clean text, mentions
  "(principal and offsets, in order)" and `reply_to_message_id`. A stored room message keeps its addressees as
  principal, position and reason (`room_message_addressees`, `migrations/20260817000000_init_schema.sql:16701-16722`)
  and a `mention_source` (`room_message_addressing`, `:16682-16699`). No table keeps offsets. The stored text is
  the sanitised one (the server moves spans across its sanitisation, `sanitized_mention_spans`), the stored
  subject may be a default when the request gave none, and an explicit reply target is kept only when the parent
  is in the thread (`ingest/routing.rs:760-788`). The decision does not say how the request is brought to the
  stored form before comparing.
- **Needed:** say what is compared. Either store a digest of the normalised request with the message and compare
  digests (list the column under affected contracts), or compare what exists: sanitised text, thread, subject
  under the stated default, reply target, and the stored `mention` addressees in position order, and say that
  offsets are not compared and why that is enough (a span must spell the member's handle, so equal text and equal
  principals fix the addressing). The planned "different mentions → 409" case then has a defined answer.
- **Instruction lesson:** a comparison against stored state names the column each compared field is read from.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R2`. 2026-11-27 `09R-P05-D2-R3`: resolved in decision r3. The request is normalised with the ingest's functions and compared with stored facts; mentions as the stored `mention` addressees by principal in position order; offsets not compared, with the reason stated. The lookup is scoped to application-origin messages of the caller in the room (`workflow_message_intents.origin` stores it).

## 09R-P05-D2-R2-F3 — The validator of the frozen final plan is not named, and it now has two valid shapes

- **Context:** as `09R-P05-D2-R2-F1`.
- **Classification:** actionable, low. It is the check that keeps a published reply equal to what was approved.
- **Evidence:** `publish_final_reply` refuses `InvalidProposal` unless `channel_reply_publish_plan::matches`
  accepts the plan against the frozen artifact (`workflow/channel_reply_publish.rs:106-108`). `route()` there
  ends in `_ => None` (`channel_reply_publish_plan.rs:92-124`), so a new variant compiles and every room email
  reply is refused until it is extended. For an email route `matches` requires a delivery to the route's
  recipient; for an internal route it requires none (`:61-68`). With r2's planning-time eligibility a
  `RoomReplyEmail` route has two valid plans (entry with one delivery; entry with none), chosen by live state
  that is not in the artifact. The decision lists "publish authority" under affected contracts but neither this
  validator nor the shapes it must accept. It also does not say how the planner, which runs outside the
  publication transaction, reads eligibility; that answer cannot travel in `MessageRoutes`, which is the
  compared snapshot (`channel_reply_publish_authority.rs:76-87`).
- **Needed:** name `channel_reply_publish_plan::matches` and state the accepted shapes for the variant exactly
  (entry kind, audience, email correlation; no delivery, or one delivery whose To is the route's recipient, From
  the room, no Cc, purpose `WorkflowReply`). Say where planning reads eligibility. A simpler alternative: always
  plan the delivery for a `RoomReplyEmail` route and let D2.4 cancel it; then there is one shape and one place
  where eligibility is decided.
- **Instruction lesson:** when a variant is added to an enum, list the `_ =>` arms over it as well as the
  exhaustive matches.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R2`. 2026-11-27 `09R-P05-D2-R3`: resolved for the Rust validator in decision r3 (one plan shape, D2.4 the only eligibility site, `route` and `matches` extended, refusal cases planned). The audience claim holds for the readers I checked (see `09R-P05-D2-R3-N1`). The schema's own copies of this validator are not named → `09R-P05-D2-R3-F1`.

## 09R-P05-D2-R2-S1 — Smaller points on decision r2 (non-blocking)

- **Context:** as `09R-P05-D2-R2-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. D2.5 refuses the `user` destination for "a run whose association is a room thread". `send_target_on` takes
     the sender from `run.association.target()` (`workflow/message.rs:508-514`); keying the refusal on that
     target being a room covers any room-associated run, thread or not.
  2. "The `api.` prefix cannot collide with received mail": a received Message-ID is chosen by its sender. The
     prefix separates the key from `Uuid::new_v4()` ids; a collision by mail needs the digest to be guessed.
  3. The route still carries the room's name and address (`MessageSender`), so a room rename during an approval
     wait refuses an emailed turn's reply, as on a desk. The decision says so in D2.3; list it under failure
     modes, since a room reply did not have this before.
  4. The quoted-string display name is checked against a fake Resend API and a local parser. Record the real
     provider's acceptance as not exercised.
  5. Forged From is planned on SMTP only. A webhook case with a failed authentication verdict and a case with an
     agent's platform address as From would complete 05B.2.
  6. Put an email address and a member's handle in the agent's reply body in the "exactly one delivery" case.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R2`. 2026-11-27 `09R-P05-D2-R3`: closed. Items 1, 2, 3, 5, 6 adopted; item 4 recorded as not exercised.

## 09R-P05-D2-R3-F1 — Three schema guards refuse the new final-reply route, and the migration is not in the decision

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D2-R3` of decision r3
  (`logs/09R-P05-D2-r3-decision-text.md`, sha256
  `2c4185736b833275c0b37a5f26a579156f3029279e033d025916804a85ad99e8`); base HEAD `a2884c8d`, artifact digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24 (`e368e1b9…67b2`); note
  `09R-P05-D2-R3-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. No B2 code exists; evidence is by reading.
- **Classification:** actionable, low. The design is sound; as written no emailed turn's final reply can be
  staged or published, and one of the guards is an earlier gate's stated guarantee.
- **Evidence** (`migrations/20260817000000_init_schema.sql`; `RouteTarget` serialises with a snake-case `kind`
  tag, `application/workflow/message.rs:306`, so the new variant is `room_reply_email`):
  1. `channel_reply_proposals.route_snapshot` has a CHECK that the kind is `reply_email` or `reply_internal`
     (`:13331-13333`). Staging a `room_reply_email` route fails it.
  2. `require_channel_reply_proposal_links` (constraint trigger `channel_reply_proposal_links`, `:13648-13658`)
     accepts `reply_internal` with `conversation` equal to "the channel is a room", or `reply_email` only when
     the channel is **not** a room, with the comment "A reply in a room stays in the room (09R-P03-D1 r6 G1,
     S2)". It also checks the sender target and primary slug for the email kind.
  3. `channel_reply_publication_matches` (`:13714-13750`), which `require_channel_reply_publication` and the
     decision guard call at commit, accepts a delivery only for kind `reply_email` with `deliver` and an
     `external_conversation` message whose delivery goes to the snapshot's recipient; without a delivery it
     requires `internal_only`.
  - Decision r3 extends `channel_reply_publish_plan::{route, matches}` and names the
    `message_deliveries_message_audience_check`, but lists no migration under affected contracts and does not
    say what the three guards accept for the new kind. The explicit-message path (questions, tool or step
    replies) has no such guard (`workflow_message_destinations_check` `:5735` already allows a `reply` with a
    delivery), so only final replies are affected.
- **Needed:** list the migration under affected contracts and state, per guard, the shape accepted for
  `room_reply_email`: allowed in the kind CHECK; in the proposal guard only when the owner's channel is a room,
  with the same sender target and slug proof as `reply_email` (a desk must still refuse it, and a room must
  still refuse `reply_email`); in the publication guard exactly the delivery shape `reply_email` has today.
  Say that this replaces the p03 guarantee for emailed turns and update its comment. Add schema cases (the two
  cross-kind refusals; a room email reply without a delivery refused at commit), the database reset note, the
  sqlx metadata step if a query changes, and a line for coordination, since every phase so far recorded its
  schema changes there.
- **Instruction lesson:** when a Rust validator has a twin in the schema, the decision names both. Searching the
  migration for the serialised names of the changed type finds them.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R3`. 2026-11-27 `09R-P05-D2-R4`: resolved in decision r4 (D2.7). The kind CHECK admits `room_reply_email`; the proposal guard gains an arm that needs a room, `deliver`, the `reply_email` sender and alias proof and a room turn of the run whose message is the route source, while the `reply_email` arm keeps `NOT EXISTS (room)`; the publication guard's delivery arm accepts both email kinds and its no-delivery arm is unchanged, so the new kind cannot commit without its delivery. The p03 guarantee is replaced by name with a coordination line; schema cases, reset and the sqlx step are planned; the three guards are under affected contracts. No other schema reader of the route kind exists (every `route_snapshot` use is at `:13331-13365`, `:13643-13659`, `:13731-13745`).

## 09R-P05-D2-R3-S1 — Smaller points on decision r3 (non-blocking)

- **Context:** as `09R-P05-D2-R3-F1`.
- **Classification:** optional.
- **Suggestions:**
  1. The pane prints the audience in each bubble's footer and in `data-audience`
     (`adapters/http/pages/mailbox.rs:2687`, `:2707-2711`), and the agent's history lists it per message
     (`application/workflow/history.rs:64`). An emailed turn's reply will read `external_conversation /
     conversation` where other agent replies read `internal_only / conversation`. Nothing keys on it; a page
     test asserts the footer text for a note only (`pages/tests.rs:1958`). Worth one sentence in the docs batch.
  2. D2.1 leaves one outcome open ("if the ingest's own external-key deduplication would merge the two across
     origins, implementation scopes it by origin and records it"). Record in TASK which way it went and add the
     case to the API tests then.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R3`. 2026-11-27 `09R-P05-D2-R4`: closed. Item 1 recorded for the docs batch; item 2 has a planned case and a TASK record.

## 09R-P05-D2-R4-S1 — One point on decision r4 (non-blocking)

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; gate recheck `09R-P05-D2-R4` of decision r4
  (`logs/09R-P05-D2-r4-decision-text.md`, sha256
  `efb36565c67e97a4b5d88bca88b351ea674d985d2b5e35843e4b96ca2ff713a0`); base HEAD `a2884c8d`, artifact digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24 (`e368e1b9…67b2`); note
  `09R-P05-D2-R4-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high.
- **Classification:** optional.
- **Suggestion:** the new arm of `require_channel_reply_proposal_links` proves the room, the policy, the sender
  and D2.3 condition 2. Condition 3 (the source is an inbound message from a person) is left to the Rust route
  comparison. The guard already joins the context; one more predicate on the source message
  (`direction = 'inbound'` and a person author) would let the schema refuse an email route for a turn that an
  agent's message started, at no extra read.
- **Resolution history:** 2026-11-27 raised at `09R-P05-D2-R4`.

## 09R-P05-B2-R1-F1 — The API answers 409 for a message it has just stored, and for every retry of it

- **Context:** 2026-11-27; workflow `implement-opus-reviewed-2_4`; batch review `09R-P05-B2-R1` of p05 B2 (05B);
  artifact digest `2c9f845c4ac2314ffc96f3ec23e637de9c7f5c08b4c881088fdd5e9a5bf01af1`, base HEAD `a2884c8d`;
  manifest `logs/09R-P05-B2-R1.evidence.json` (sha256 `4028fb1a…c428`); gate 09R-P05-D2 r4 (`efb36565…13a0`);
  coordination r24 (`e368e1b9…67b2`); note `09R-P05-B2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort
  high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. Evidence is by reading; not executed (a
  reproducing test needs a tree edit, which the reviewer does not make).
- **Classification:** actionable, medium. Ordinary input gets an error answer after a durable write, and the
  key can never be answered 2xx again, so a client retries or re-posts under a new key.
- **Evidence:**
  1. `post_room_message` compares the stored message with the request after the ingest as well as on replay
     (`src/application/use_cases/thread/room_api.rs:197-204`), and `stored_post_matches` compares
     `message.clean_text_body` with `CanonicalContent::parse(subject, post.text_body)` (`:249-253`).
  2. The ingest does not store the request text. `prepare_channels` replaces the body with
     `strip_quoted_history(draft, &history)` against the existing thread
     (`src/application/use_cases/thread/ingest/routing.rs:553+`, `support.rs:154-167`), and `CommitPlan::build`
     stores that (`ingest/commit.rs:66-92`). `quoted_text::strip` cuts at the first `>` or "On … wrote:" line and
     at the first non-empty line that equals, trimmed, any line of any earlier message in the thread
     (`src/domain/entities/quoted_text.rs:53-76`).
  3. So a post into an existing thread whose text has a `>` line, or any line already present in the thread
     ("Thanks", "ok", a repeated question, a pasted earlier sentence), is stored shortened or empty; the
     comparison at `:199` then returns `key_reused()` — 409 "This key was used for a different message." — with
     the message, its addressees and its turns already committed. Every retry finds the stored message and
     conflicts again at `:151-156`.
  4. The same false conflict for a mention of the caller's own principal: `address_human_message` drops the
     author from the addressees (`src/domain/entities/room_addressing.rs:413-416`), the comparison keeps it in
     `requested` (`room_api.rs:272-279`).
  5. The author knows the strip: TASK "C006 cause found", and the test steps round it — "Its text differs from
     the first: an identical body in the same thread is stripped as quoted history"
     (`src/adapters/persistence/workflow/room_api_e2e_tests.rs:351-353`). No case posts a repeated line, a `>`
     line or a self-mention.
  6. The default subject is a second copy of the private `canonical_subject`
     (`ingest/canonical.rs:203-210` against `room_api.rs:238-248`). r4 D2.1 says the request is normalised
     "with the ingest's own functions"; `src/AGENTS.md` "One decision, one place".
- **Needed:** compare the request with what the ingest would store for it, using the ingest's own code: either
  compare against the stored submitted body (the canonical ingest keeps it in the email metadata's raw body,
  `canonical.rs:175-176`) and the submitted mention principals, or have the commit report what it stored and
  whether it recognised a redelivery (which also settles deviation 3). Reuse `canonical_subject`. Cases through
  the router: a reply into a thread that repeats an earlier line, one with a `>` line, and a self-mention each
  answer 201 then 200 with one stored message. Whether a room post should be quote-stripped at all stays with
  09R-C006; this finding is only that the API must not report a conflict for its own accepted message.
- **Instruction lesson:** when a comparison is specified against "what the ingest stored", list every transform
  between the request and the stored row before writing it; a test that avoids a known transform is the place
  the defect is.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed.** `stored_post_matches` compares the submitted raw text body kept in the email metadata (`raw_bodies(Some(body))`, `ingest/canonical.rs`), the subject through the ingest's own `canonical_subject` (now shared), and mentions with the caller removed, in the same span order and de-duplication as `resolve_mention_spans`/`address_human_message`; it runs after an author check. Router case `room_api_a_post_the_ingest_shortens_or_self_addresses_still_repeats_as_itself` (repeated line, `>` line, self-mention: 201 then 200, one message each) passes in my run and fails on the R1 comparison by reading. Optional strengthening: `09R-P05-B2-R2-S1` item 2.

## 09R-P05-B2-R1-F2 — No room case runs through the SMTP server, the signed Resend webhook or the SendGrid route

- **Context:** as `09R-P05-B2-R1-F1`. Evidence by reading and grep.
- **Classification:** actionable, medium. 05B's focused checks make this the batch's acceptance evidence, and
  the gap is not recorded as a deviation or under "Not exercised".
- **Evidence:**
  1. `plan/09-rooms/05-ui-transport-and-docs.md` 05B focused checks: "`room_transport_` exercises in-product,
     SMTP and signed provider-webhook acceptance, deduplication, quoted mentions, quiet messages, reply
     correlation, actual authors and outbound recipient revocation. Use fake delivery/providers; an
     internal-only relay test is insufficient." Gate r4's verification plan lists the SMTP
     (`SmtpServer::for_test` + `LocalEmailDns`), Resend (`FakeResendApi`, signed webhook) and SendGrid cases one
     by one (`logs/09R-P05-D2-r4-decision-text.md:266-276`).
  2. Every inbound room test enters below the transports: `mail(...)` → `ThreadUseCases::ingest` in
     `src/adapters/persistence/room_addressing_tests.rs:776-960`, and `Deployment::email` →
     `ingest_test_email` (`workflow/message_ingress_tests.rs:285-292`) in `room_transport_e2e_tests.rs`. No file
     under `src/adapters/smtp`, `src/adapters/resend_api`, `src/adapters/sendgrid` or
     `src/adapters/http/routes/webhooks` has a room case; the SMTP entry in the mapping is the unit table
     `a_message_refused_on_its_merits_is_a_permanent_rejection` (`smtp/server.rs:940-968`), which builds the
     rejection by hand.
  3. Not exercised as a result: a queued bounce for `RoomNotAlone` and `TooManyAddressees`
     (`handle_bounce_dispatch` is called by `resend_api/inbound.rs:183-186` and `webhooks/sendgrid.rs:96-98`
     only; the tests assert `bounce_info()` and the sentence, not a queued delivery or its text); the same
     provider event twice; a forged display name, an unaligned or DMARC-failing From of a member's address and
     an agent's address as From at a room; a quiet message; the 550 line of a real SMTP session.
  4. The mapping row says "`bounce_info()` present (SMTP and SendGrid both dispatch from it)". SMTP dispatches
     no bounce (it answers 550, `smtp/server.rs:814-842`); Resend and SendGrid do.
- **Needed:** the r4 SMTP, Resend and SendGrid room cases, or a recorded NOT EXERCISED entry per case with what
  it leaves unproved and where it is owed (p06), agreed as a deviation from 05B. At least one accepted and one
  bounced room message per transport entry point, asserting the queued bounce and its cause sentence for the
  two webhook transports. Correct the mapping row.
- **Instruction lesson:** map each plan-level focused check to the entry point it names; a use-case test is
  not a transport test, and the plan said so.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed** for SMTP and Resend; SendGrid **deferred to p06** as a recorded deviation, which I agree with (`09R-P05-B2-R2-N1`, ask c): SendGrid's code is unchanged in B2 and reaches the same `parse_raw_mime_to_payload` → `preflight_inbound` → `handle_bounce_dispatch` path the Resend case exercises. Real SMTP session (250, 550 lines with the cause, no bounce rows) and signed Resend webhook (queued bounce with the cause sentence and room footer, duplicate post, forged verdict, removed member) read and pass in my run. Mapping row corrected. Remaining unrecorded r4 clauses → `09R-P05-B2-R2-F1`.

## 09R-P05-B2-R1-F3 — The room email route still reads live state, so an account email change or an agent rename during an approval wait loses the reply

- **Context:** as `09R-P05-B2-R1-F1`. By reading; not executed.
- **Classification:** actionable, low. Rare, but it is the defect class gate R1-F1 removed, and r4 states the
  opposite.
- **Evidence:**
  1. r4 D2.3: "The frozen route therefore stays equal through approval waits; a requester's level, email or
     roster change never refuses the publication" (`logs/09R-P05-D2-r4-decision-text.md:137-138`).
  2. `reply_target_on` takes `sender_is_person` from the identity's current principal
     (`participant_identities.principal_id → principals.kind`, `src/adapters/persistence/workflow/message.rs:
     629-640`, used at `:655-661`), and the From name from the member's current `display_label`
     (`room_turn_author_on`, `:467-483`, `:666`).
  3. An account email change moves the old identity to a new `external` principal
     (`src/adapters/persistence/account_identity.rs:147-178`). After it the route re-derives as `ReplyInternal`.
     An agent rename changes `sender.name`.
  4. `validate_on` re-derives the route and refuses on any difference from the snapshot:
     `channel_reply_publish_authority.rs:75-87` → `SourceUnavailable`. The room entry is not published either.
  5. The delivery test stands in for an email change with `UPDATE users SET email` under
     `session_replication_role = replica` at admission (`room_transport_e2e_tests.rs`, eligibility cases), which
     does not rebind the identity and does not pass through the approval recheck. Deviation 12 leaves the
     approval-wait case unexercised.
- **Needed:** decide the person fact from something fixed at ingest (for example that this run's room turn
  exists for the inbound message, which room standing already limits to people, or a stored fact on the
  message), and either freeze the author label or state that a rename refuses, as r4 does for a room address
  change. One approval-wait case with a real account email change: the reply is published in the room and no
  email is sent.
- **Instruction lesson:** "immutable facts only" needs each joined table checked for writers, not only each
  column named in the decision.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed.** The person fact is `messages.role='human'` (set once at ingest, `persistence/thread/inbound.rs:1057-1062`) in both `reply_target_on` and the schema arm; the recipient is the stored sender identity subject, so an account email change no longer changes the route and is refused at delivery instead. Rename refusal stated (deviation 13). The wait case is over a question (deviation 12); I checked that a room member's selection has no approval policy in production (`bootstrap_member_on` writes `None` and re-selection carries the current one, `workflow/channel_reply.rs:92-130,172`). Test `room_transport_an_account_email_change_while_a_question_waits_publishes_in_the_room_only` passes in my run; the author's principal-kind counterfactual fails it.

## 09R-P05-B2-R1-F4 — The key lookup is not limited to the caller's application posts; the planned cross-origin case and record are missing

- **Context:** as `09R-P05-B2-R1-F1`. By reading.
- **Classification:** actionable, low. Exploiting it needs the caller's ids and a guessed key; the gate still
  required the scope, a case and a recorded outcome.
- **Evidence:** r4 D2.1: "the step (2) lookup matches only application-origin messages posted by this caller
  into this room, and an inbound email carrying the same Message-ID is never answered as a replay; if the
  ingest's own external-key deduplication would merge the two across origins, implementation scopes it by origin
  and records it"; verification plan "API key across origins … the outcome is recorded in TASK"
  (`logs/09R-P05-D2-r4-decision-text.md:74-78`, `:302-303`). The lookup is
  `correlation_store.message_for_external_key(binding, &key)` (`room_api.rs:141-145`) and `stored_post_matches`
  checks neither author nor origin. Deviation 2 replaces the `api.` prefix by a v8 nonce in the renderer's
  format, which separates the key from product nonces but not from a received, sender-chosen Message-ID. No
  test sends an email carrying an API post's Message-ID, and TASK records no outcome.
- **Needed:** require the stored message to be an application-origin message authored by the caller before
  comparing (else treat the key as unused or conflicting, stated), add the planned case in both orders (API
  first then email; email first then API), and record the ingest's behaviour for the shared external key.
- **Instruction lesson:** a deviation that drops a mechanism should say which of the mechanism's guarantees it
  still provides.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed in code** (`room_application_post_author`: room header `origin='human'`, `mention_source IN ('structured','none')`, inbound, `role='human'`, author = caller), and the ingest's cross-origin behaviour is recorded (an email reusing the key is refused `Conflict`). The test does not discriminate the new scope → `09R-P05-B2-R2-F2`.

## 09R-P05-B2-R1-F5 — Two decisive assertions of the D2.7 schema test are decided by other conditions

- **Context:** as `09R-P05-B2-R1-F1`. By reading the test and the migration.
- **Classification:** actionable, low (test strength; the guards read correctly).
- **Evidence** (`src/adapters/persistence/workflow/room_transport_e2e_tests.rs:743-936`,
  `migrations/20260817000000_init_schema.sql`):
  1. Asked: can a refusal come from a broken seal? No, for the seal itself: the integrity digest and document
     equalities are table CHECKs (`:13362-13371`), so a bad seal fails the INSERT and the helper panics on
     `unwrap`; it cannot return `false`. The unchanged row passes through the same path. The refusals for the
     desk kind on a room, the room kind on a desk, a turn of another run (the owner view joins the turn by id,
     `:22508-22515`, so the context still resolves), a source that is not a received email and a sender that is
     not a person each change one fact that only the kind arms read.
  2. "an in-app run never takes the room email kind" is not decided by the arm. The test sets the intent's
     `delivery_policy` to `in_app_only`; `context.source` is `channel_reply_source(intent)`, which keeps
     `delivery_policy` (`:13139-13143`), so `NEW.integrity_document->'source'=context.source` (`:13638`) fails
     first. Deleting `AND context.delivery_policy='deliver'` from the arm (`:13666`) leaves the test green.
  3. "publication match … false without" calls `channel_reply_publication_matches(…, NULL)` on the published
     row. That is false through `message.audience='internal_only'` and through the other-delivery `NOT EXISTS`
     (`:13756-13759`) whatever the no-delivery arm says about `room_reply_email`. r4 planned "a
     `room_reply_email` publication without its delivery refused at commit".
  4. TASK: no schema counterfactual was run.
- **Needed:** for 2, also set `integrity_document.source.delivery_policy` before the re-seal so only the arm's
  condition differs; for 3, a publication attempt of a room email reply as an internal entry without a delivery
  that the guard refuses at commit, or record it as not exercised. A one-line counterfactual per arm condition
  on a scratch database would settle both.
- **Instruction lesson:** when one error message covers a whole conjunction, show for each negative case which
  conjunct is the only one that changed.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed.** The in-app case now changes the sealed source policy and the intent row together, so only the arm's `deliver` condition differs (author's counterfactual fails at `:922`); the turn case changes only the turn's run; the publication case compares the same facts as `room_reply_email` (false) and re-sealed as `reply_internal` (true), which isolates the no-delivery arm's kind condition. Checked by the function the commit-time guards call (`init_schema.sql:13578`, `:13780`), not by a commit attempt; accepted.

## 09R-P05-B2-R1-F6 — Planned r4 cases with no test and no record; two record corrections

- **Context:** as `09R-P05-B2-R1-F1`. By reading and grep.
- **Classification:** actionable, low. Each item is either a missing case or a missing NOT EXERCISED record.
- **Evidence:** TASK "Not exercised (recorded)" names three items (real Resend, tool replies, approval-wait
  level drop). These r4 verification-plan items are also absent:
  1. Publication validator and planner: no test references `RoomReplyEmail` (`grep -rn RoomReplyEmail src`:
     production files only). Planned: `matches` refuses no delivery, two deliveries, a Cc, internal audience;
     the planner's `InAppOnly` refusal (`message_planner.rs:69`) is also unexercised.
  2. API sibling ids: a thread of another room on pause, resume, discussions and messages; `reply_to` from
     another thread; a member of another company. The mapping row claims "wrong room"; the test has another
     company's path and an outsider only (`room_api_e2e_tests.rs:126-149`, `:236-262`).
  3. API replay under a full turn limit (the now-invalid mention half is covered).
  4. Outbound: an agent continuation sends none; a mention alone and a roster add send none; the requester's
     plain email reply to the emailed reply opens one new turn answered by email again.
  5. A relay cycle through a room (`LoopCycle` appears in tests only in `address_resolution_tests.rs`).
  6. Competing case (c) runs `workflow_delivery_admission_on` in a transaction, not `begin_part`, and counts no
     provider calls (`room_transport_e2e_tests.rs:153-187`); r4 asked for provider calls equal to the `Proceed`
     count.
  Record corrections:
  7. Deviation 5 cites "`FOR SHARE` (`authorize_company`, `workflow/authority.rs:16`)". Line 16 is
     `authorize_reviewer_on`. `authorize_company` → `authorize_person_with_locks` takes the company row
     `FOR NO KEY UPDATE` (`authority.rs:80-83`), called from `run_admission_on`
     (`message_receipts.rs:599`). The substance holds: removal's company lock conflicts and waits, and the test
     observes exactly that query.
- **Needed:** add the cases or record each as NOT EXERCISED with its owner; correct the mapping row and
  deviation 5.
- **Instruction lesson:** the "Not exercised" list is derived by subtracting the mapping from the gate's
  verification plan, line by line.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): **fixed / recorded.** Items 1 (planner half, with counterfactual), 2 and 4 have tests that pass in my run; items 1 (validator half), 3, 4 (continuation), 5, 6 are recorded NOT EXERCISED with owner p06, which I accept; item 7 citation verified (`workflow/authority.rs:80-83`, `message_receipts.rs:599`). The subtraction still misses two clauses → `09R-P05-B2-R2-F1`.

## 09R-P05-B2-R1-S1 — Optional points on B2 (non-blocking)

- **Context:** as `09R-P05-B2-R1-F1`.
- **Classification:** optional.
- **Points:**
  1. `room_email_refusal_on` (`message_receipts.rs:464-558`) restates `Channel::participant_access` and the
     email-receiver rule in SQL: a `room_members` row instead of the participate grant, and literal roles
     `owner|admin|member` instead of `is_team()`. `src/AGENTS.md` "One decision, one place". A test that pins
     the two to the same answer over the role and roster matrix, or loading the room and context and calling
     the domain method, would stop drift.
  2. A room bounce ends "Please check the desk address and try sending your email again." under an empty
     "Details:" (`notices.rs`, `format_bounce_email_body`); the sender did address the room correctly.
  3. `update_channel_json` treats a failed room probe as "not a room" (`routes/channel.rs`, `matches!(… Ok(Some
     (ref channel)) if channel.is_room())`). It fails closed, because the later settings check refuses; a `?`
     would be plainer.
  4. Deviation 3 (two concurrent identical requests may both answer 201) is acceptable; say so in the p06 API
     documentation.
- **Resolution history:** 2026-11-27 opened (R1).
  2026-11-28 recheck `09R-P05-B2-R2` (note `09R-P05-B2-R2-N1`, Opus 5.5/high, digest `8803e904…ad8b`): item 1 not taken (owed to p06, accepted); item 2 taken (`format_bounce_email_body` returns after a cause-specific instruction, asserted in the Resend case); item 3 taken (the probe propagates its error; the earlier `verify_unit_manager` call is the same one `update_channel` makes first, so desk answers are unchanged); item 4 noted for p06 docs. Closed.

## 09R-P05-B2-R2-F1 — Two r4 verification-plan lines are neither tested nor in the "Not exercised" list

- **Context:** 2026-11-28; workflow `implement-opus-reviewed-2_4`; correction recheck `09R-P05-B2-R2` of p05 B2
  (05B); note `09R-P05-B2-R2-N1`; reviewer Opus 5.5 (`claude-opus-5-5`), effort high, substituting for Fable;
  worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a2884c8d`, base B1 `76338968…a627b`, artifact
  digest `8803e9040d07ba488577c415f8bbb5e86298b73982bb5a8bc4fcfe13b950ad8b`; manifest
  `logs/09R-P05-B2-R2.evidence.json` (sha256 `5f8f08c5…a722`); gate 09R-P05-D2 r4 (`efb36565…13a0`); coordination
  r24 (`e368e1b9…67b2`). By reading the r4 plan, the TASK mapping and "Not exercised" list, and grep.
- **Classification:** actionable, low; verification/records. Recurrence of `09R-P05-B2-R1-F6` (the same
  subtraction, now claimed done).
- **Evidence:**
  1. TASK "Not exercised" says it is "derived by subtracting this mapping from the r4 verification plan line by
     line, per 09R-P05-B2-R1-F6".
  2. r4 verification plan, SMTP line: "member mail accepted, `@handle` addressing, **quoted history ignored**"
     (`logs/09R-P05-D2-r4-decision-text.md:269-270`). `room_transport_smtp_a_member_is_accepted_and_mixed_or_foreign_mail_answers_550`
     sends a single-line body `@{handle} please answer` (`room_transport_e2e_tests.rs:1138`); no transport case
     quotes a mention, and the item is not in the SMTP entry of "Not exercised" (which lists display-name forgery,
     the unaligned From and room + direct only). Below the transport, p02's
     `room_mention_parse_email_outlook_replies_cut_the_quoted_original` and the blockquote case
     (`room_addressing_tests.rs:696`, `:964-967`) cover the parser.
  3. r4 Outbound line: "the room pane does not show the requester as `To`" (`:281-282`). No test asserts it and no
     record names it. By reading it holds: the pane's `To:` line is built from room addressees only
     (`src/adapters/http/pages/room_timeline.rs:16-60`), and an agent reply addresses nobody, while the message's
     `message_participants` `to` row is the requester (`room_transport_e2e_tests.rs:308-319`), so a later change
     that renders participants would show it.
- **Needed:** for each, a case (SMTP: a member's reply quoting an earlier `@handle` line opens no turn for the
  quoted member; the room pane of the emailed answer has no `To:` naming the requester) or a "Not exercised" entry
  with what it leaves unproved and its owner (p06).
- **Instruction lesson:** observation: the subtraction was done against the mapping's own row names rather than
  the plan's clauses; a clause inside a listed line ("quoted history ignored" inside the SMTP line) was dropped.
  Candidate: subtract clause by clause, not line by line, and quote each remaining clause in the record.
- **Resolution history:** 2026-11-28 opened (R2).
  2026-11-28 recheck `09R-P05-B2-R3` (note `09R-P05-B2-R3-N1`, Opus 5.5/high, digest `671bdbf3…bb81`): **fixed.** The SMTP session case now sends a member's reply (In-Reply-To the opening, whose author is the sender, so no reply addressee) quoting the opening's `@handle` line under "On … wrote:": 250, filed, still one turn (`room_transport_e2e_tests.rs:1145-1163`). Decisive: the author's counterfactual with a fresh unquoted `@handle` line fails at `:1163` (2 turns), and the note on the first, non-decisive counterfactual is recorded. The pane `To` item is recorded NOT EXERCISED with owner p06, which I accept. Passes in my run.

## 09R-P05-B2-R2-F2 — The cross-origin API test does not depend on the new origin scope

- **Context:** as `09R-P05-B2-R2-F1`. By reading the test, `room_api.rs` and the R1 comparison it replaced; not
  executed as a counterfactual (that needs a source edit, which the reviewer does not make).
- **Classification:** actionable, low; verification. The scope fix reads correctly; only its proof is missing.
- **Evidence:**
  1. The fix: `stored_post_matches` now requires `room_application_post_author(...) == Some(caller)`
     (`src/application/use_cases/thread/room_api.rs:239-245`), whose SQL admits a message only with a room header of
     `origin='human'`, `mention_source IN ('structured','none')`, `direction='inbound'`, `role='human'`
     (`src/adapters/persistence/thread/mod.rs:556-579`). An email always records `text`/`text_unseparable`
     (`ingest/room_addressing.rs:85-99`), so by reading an email is never a replay. Correct.
  2. The test `room_api_an_email_carrying_an_api_message_id_is_never_a_replay` (`room_api_e2e_tests.rs:599-683`)
     does not reach that check in a way that distinguishes it. (a) API first: the email is refused by the
     ingest's own key deduplication (`Conflict`), so it is never stored and the API repeat finds its own message.
     (b) Email first: the email is from another member (`emailer`, not the caller) with subject `By email`, while
     the API post sends no subject (`New conversation`) — so the stored-post comparison already returned false at
     R1 on the subject alone, and now also on the author. Removing `room_application_post_author`, or dropping its
     `origin`/`mention_source` conditions, leaves both cases green.
  3. The mapping row "D2.1 key scoped to the caller's application posts (F4)" therefore rests on inspection.
- **Needed:** a case where only the origin differs: the **caller** emails the room with the Message-ID key `k`
  would produce, and the API then posts under `k` the same subject and text with no mentions; the API answers 409
  and stores nothing. Optionally, the origin counterfactual (the helper returning the message author without the
  header conditions) fails it.
- **Instruction lesson:** a negative case for a new guard must be one that the code before the guard would have
  answered differently; check it by naming which earlier condition already refuses the fixture.
- **Resolution history:** 2026-11-28 opened (R2).
  2026-11-28 recheck `09R-P05-B2-R3` (note `09R-P05-B2-R3-N1`, Opus 5.5/high, digest `671bdbf3…bb81`): **fixed.** Case (c): the caller's own verified email carries the Message-ID key `o-3` yields, with the subject and text the API then posts; the API answers 409 and stores nothing. Author, thread, subject, raw body and mentions all match, so only `room_application_post_author` refuses it; the author's counterfactual (scope check skipped) answers 200 and fails at `room_api_e2e_tests.rs:712`. Passes in my run.

## 09R-P05-B2-R2-S1 — Optional points on the B2 corrections (non-blocking)

- **Context:** as `09R-P05-B2-R2-F1`.
- **Classification:** optional.
- **Points:**
  1. Deviation 15 (asked, b): agreed. `room_discussions` checks the named room's readability and then reads by
     `channel_id` (`src/application/use_cases/channel.rs:703-721`), so a sibling or nonexistent thread lists `[]`
     and nothing of the other room is returned; there is no existence oracle. r4 planned 404/400 for "discussion of
     another thread"; a 404 when the thread is not in the room would match pause, resume and post, but is not
     needed for safety.
  2. The F1 test (`room_api_a_post_the_ingest_shortens_or_self_addresses_still_repeats_as_itself`) does not
     assert that the ingest shortened the `Thanks` and `>` posts. It discriminates the R1 defect today; asserting
     the stored `clean_text_body` differs from the submitted text keeps it from passing vacuously if the strip
     changes.
  3. SMTP "an agent's address as From" asserts only `550 ` (`room_transport_e2e_tests.rs:1168-1175`); the refusal
     may come from the fixture DNS (no SPF/DKIM for the company domain) rather than room standing. Asserting the
     reason, or that nothing reached `authorize_thread_injection`, would say which.
  4. The manifest's regression command omits `public_desk_private_agent notices`, which TASK lists for the same
     run and whose tests the log contains; the command field should be the one actually run.
  5. Deviation 14 (asked, a): agreed as pre-existing and outside 05B. All three raw-MIME entries route one
     envelope recipient (`parse_raw_mime_to_payload` ignores `_all_rcpts`, `src/adapters/protocols/email/authentication.rs:127-150`;
     SMTP `session.rcpts.first()`, `smtp/server.rs:569-573`; Resend `received_for.first()`, `resend_api/inbound.rs:233-237`;
     SendGrid the envelope `to`, `sendgrid/inbound.rs:75-88`), plus the header `Cc`. D2.2's invariant — one
     canonical message is never both a room entry and desk mail — still holds; what is lost is that a sender with a
     second `To` is not told. File the COORDINATION notice before p06's final gate, and have the B3 docs say "Cc"
     rather than "To or Cc" until it is fixed.
- **Resolution history:** 2026-11-28 opened (R2).
  2026-11-28 recheck `09R-P05-B2-R3` (note `09R-P05-B2-R3-N1`, Opus 5.5/high, digest `671bdbf3…bb81`): item 1 declined (agreed); item 2 taken (the F1 test asserts the stored `clean_text_body` differs for s-2 and s-3); item 3 taken (exact `550 5.7.1 Message rejected (DMARC authentication did not pass)`, so the refusal is DMARC, not room standing, as the comment says); item 4 **dismissed as a reviewer error**: the R2 manifest command does end `… public_desk_private_agent notices` — my R2 listing truncated the field at 200 characters; item 5 accepted (COORDINATION notice, B3 docs say `Cc`). Closed.

## 09R-P05-B3-R1-F1 — `room.wait_answered` is documented as the waiting turn's outcome; it is the answering message's own turn

- **Context:** 2026-11-28; workflow `implement-opus-reviewed-2_4`; batch review `09R-P05-B3-R1` of p05 B3 (05C
  documentation); note `09R-P05-B3-R1-N1`; reviewer Opus 5.5 (`claude-opus-5-5`), effort high, substituting for
  Fable; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a2884c8d`, base B2 `671bdbf3…bb81`, digest
  `4aeceb3f972de79dc99331647156d6d0c7061496bce2d7e41051766befcca951`; manifest `logs/09R-P05-B3-R1.evidence.json`
  (`6cbcdb9e…a70d`); coordination r25 (`b35eba08…3d0e`). By reading code and tests.
- **Classification:** actionable, low; requirements (05C "name only implemented behavior").
- **Evidence:**
  1. `docs/rooms.md:220`: "A wait answered by a member's message settles the turn `room.wait_answered`".
     `docs/workflow-operations.md:236-238`: "a member's message that answers the wait settles the waiting turn
     `room.wait_answered` and opens no second turn".
  2. Code: a turn whose **own** message's intent was consumed by a wait (`intent_outcome='matched'`) gets the
     precondition `WaitAnswered` at claim (`src/adapters/persistence/workflow/room_turns.rs:40-48`) and is settled
     refused `room.wait_answered` with no run (`src/application/workflow/room_turns.rs:152-161`). The waiting turn is
     resumed by the answer and completes normally.
  3. Tests: `room_turn_wait_a_matched_intent_admits_no_turn` asserts the answering message's turn is
     `("refused", "room.wait_answered", run None)` (`src/adapters/persistence/room_turn_tests.rs:609-640`); the
     competing case asserts the winner's own turn is refused `room.wait_answered` or still queued
     (`workflow/room_turn_e2e_tests.rs:846-856`); the B2 email case asserts the original turn's run resumed.
     A reader following the docs would look for the waiting turn under that code and not find it.
- **Needed:** say that the waiting turn resumes and completes; an answering message that also addresses the agent
  gets no second turn (its queued turn is refused `room.wait_answered`), in both places.
- **Instruction lesson:** a refusal code in user documentation names whose row carries it; check the writer of the
  code, not only that the string exists (the name checker passed this).
- **Resolution history:** 2026-11-28 opened (B3-R1).
  2026-11-28 recheck `09R-P05-B3-R2` (note `09R-P05-B3-R2-N1`, Opus 5.5/high, digest `ff5ea581…31c2`): **fixed.** `rooms.md:223` and `workflow-operations.md:236-238` now say the waiting turn resumes and the turn the answering message would have opened is settled `room.wait_answered` with no run — matches `room_turns.rs` (claim precondition, settle) and `room_turn_wait_a_matched_intent_admits_no_turn`.

## 09R-P05-B3-R1-F2 — The level of an agent's room reply is not "the lowest level among the room's current person members"

- **Context:** as `09R-P05-B3-R1-F1`.
- **Classification:** actionable, low; requirements / accuracy of a security-relevant statement.
- **Evidence:**
  1. `docs/rooms.md:64-65`: "An agent reply in a room is released as an internal room entry at the lowest level
     among the room's current person members."
  2. The published reply's level is the run's **content level** (what the run read): the publication guard requires
     `message.access_level=run.content_level` (`migrations/20260817000000_init_schema.sql:13751`). The lowest reader
     bounds what the run may read: `destination_level_on` is the thread's lowest human reader, and for a room the
     readers are the thread's parties **plus** the room's person members (`src/adapters/persistence/workflow/knowledge.rs:63-90`,
     `:230-262`). So the reply is at most that level, usually below it, and the parties of the thread count too.
  3. "Released as an internal room entry" is true of the release check (`knowledge_message.sql:22-25`, `in_room` →
     `internal`), but the reply of an emailed turn is also stored `external_conversation` and emailed
     (`room_transport_e2e_tests.rs:291-305`); the sentence reads as if room replies were never external.
- **Needed:** state it as implemented: a room turn reads no higher than the least-cleared person who can read the
  thread (its current person members and the thread's parties); its reply carries the level of what it read and is
  checked as an internal room entry; the answer to an emailed turn is also emailed under the "Email" rules.
- **Instruction lesson:** cause unknown; a doc sentence that compresses two mechanisms (read bound and stored level)
  into one needs both writers checked.
- **Resolution history:** 2026-11-28 opened (B3-R1).
  2026-11-28 recheck `09R-P05-B3-R2` (note `09R-P05-B3-R2-N1`, Opus 5.5/high, digest `ff5ea581…31c2`): **fixed.** `rooms.md:64-67`: stored at the run's content level (publication guard `:13751`), capped by the lowest of the thread's readers, named as its human parties plus the room's current person members (`knowledge.rs:63-90`); the emailed-turn reply is stated as external and emailed.

## 09R-P05-B3-R1-F3 — "Every limit above is … enforced by the database with the same numbers" is not true

- **Context:** as `09R-P05-B3-R1-F1`.
- **Classification:** actionable, low; requirements (05C "actual configuration/limit names", "name only implemented
  behavior").
- **Evidence:** `docs/rooms.md:255-256`. Several limits on the page have no database counterpart:
  `ROOM_TURN_LEASE` is a bound parameter (`make_interval(secs => $5)`, `workflow/room_turns.rs:121`); the API bounds
  (`text_body` 65,536, `subject` 998, key 128, at most 16 mentions) are checked only in `RoomApiPost::check_bounds`
  (`src/application/use_cases/thread/room_api.rs:49-79`) and the 256 KiB body by the HTTP layer
  (`routes/rooms_api.rs:27`, `:68`); `MAX_MENTION_CANDIDATES` applies in the email parser and span resolution
  (`src/domain/entities/room_addressing.rs:133`, `:260`, `:301`). Others are mirrored (`attempts BETWEEN 0 AND 5`,
  roster 64/8, pending 64, turn allowance 16, `room_discussion_token_allowance()`). The b3 checker verifies the Rust
  values only.
- **Needed:** keep "no configuration keys or environment variables" (true) and either drop the database claim or name
  the limits the schema mirrors.
- **Instruction lesson:** root `AGENTS.md` already says docs "must not promise validation that startup does not
  perform"; the same applies to database enforcement. No new instruction supported.
- **Resolution history:** 2026-11-28 opened (B3-R1).
  2026-11-28 recheck `09R-P05-B3-R2` (note `09R-P05-B3-R2-N1`, Opus 5.5/high, digest `ff5ea581…31c2`): **fixed.** Configuration now names what the schema mirrors — roster 64/8 (guard `:16623`), addressees 16 (`room_message_addressees_position` 0–15, `:16738`), pending 64 (`:22339`) — and that the lease, API bounds and 64 mention candidates are application-only. True; not exhaustive (attempts and the turn allowance are also mirrored), which the sentence does not claim.

## 09R-P05-B3-R1-F4 — "Mail to a room and another address is refused whole" overstates the rule, and the transport guide says SMTP bounces

- **Context:** as `09R-P05-B3-R1-F1`.
- **Classification:** actionable, low; requirements (accuracy of the email contract).
- **Evidence:**
  1. `docs/rooms.md:193-196`: "Mail to a room and another address is refused whole, with a bounce". Gate r4 D2.2
     and the code decide `RoomNotAlone` **over the authorized candidates only**: an address the sender may not write
     to is not a candidate, so a member's mail to the room plus such an address is taken by the room
     (`logs/09R-P05-D2-r4-decision-text.md:106-111`; TASK "Not exercised", SMTP entry: "a direct address the member
     may not write to is not an authorized candidate, so it would not count"). A non-member's room + open desk files
     the desk copy (Resend case in `room_transport_e2e_tests.rs`).
  2. `docs/transport_architecture.md:651-656`: "two refusals bounce the whole message". SMTP answers 550 in the
     session and queues no bounce (`room_transport_smtp_…` asserts no bounce rows); only the webhook transports
     queue one. `rooms.md` itself states this correctly.
- **Needed:** "Mail to the room and another address you may write to is refused whole"; in the transport guide,
  "refuse the whole message (a bounce on the webhook transports, 550 over SMTP)".
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 opened (B3-R1).
  2026-11-28 recheck `09R-P05-B3-R2` (note `09R-P05-B3-R2-N1`, Opus 5.5/high, digest `ff5ea581…31c2`): **fixed.** `rooms.md` "The room alone" limits the refusal to another address the sender may write to and says other addresses are passed over; `transport_architecture.md` step 4 says SMTP answers 550 and the webhook transports bounce, with the same candidate qualifier. Matches r4 D2.2 and the B2 transport cases.

## 09R-P05-B3-R1-S1 — Optional points on B3 (non-blocking)

- **Context:** as `09R-P05-B3-R1-F1`.
- **Classification:** optional.
- **Points:**
  1. Limits table, deadline row (`rooms.md:131`): the deadline also cancels the discussion's queued and running turns
     (`workflow/room_turns.rs:277-293`), as the token row says for its case.
  2. "Email follows the turn" (`rooms.md:203-205`): the delivery recheck also admits the company owner off the
     roster (`room_email_refusal_on`, `message_receipts.rs:538-540`); "still be a member" omits that.
  3. JSON API idempotency: the key is 1–128 visible ASCII characters (`room_api.rs:50-58`), not only "at most 128
     bytes".
- **Resolution history:** 2026-11-28 opened (B3-R1).
  2026-11-28 recheck `09R-P05-B3-R2` (note `09R-P05-B3-R2-N1`, Opus 5.5/high, digest `ff5ea581…31c2`): all three taken: deadline row adds "its open turns are cancelled" (`room_turns.rs:277-293`); delivery recheck says "(or the company owner)" (`message_receipts.rs:540`); key "1 to 128 visible ASCII characters" (`room_api.rs:50-58`). Closed.
