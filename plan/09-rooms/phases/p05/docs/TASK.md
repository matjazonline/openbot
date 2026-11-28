# 09R-P05 — Room UI, transport and documentation

Current state (2026-11-28): **p05 accepted in phase** at `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2` (B1 `76338968…a627b`, B2 `671bdbf3…bb81`, B3 recheck `09R-P05-B3-R2-N1` PASS; coordination r26). Uncommitted, not integrated; p06 owns the full gate.

## Identity

- Plan/phase: `plan/09-rooms/` phase `p05` (`05-ui-transport-and-docs.md`), ID prefix `09R-P05`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p05/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5; root authorship authorized by the user). Reviewer B:
  Fable 5.2/high (the user's "reviewer should be fable5.2/high"), agent `a89138fa98232f545`, continued from p04.
- Worktree/branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, `plan08_ph1`, HEAD `a2884c8d`.
- Starting point: p04 accepted in phase at `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`
  (uncommitted, on p01–p03 on `a2884c8d`). Review base = that artifact.
- Preserved pre-existing changes: the whole p01–p04 diff and their uncommitted learnings.
- Snapshot exclusions: `plan/09-rooms/phases/p05/docs plan/09-rooms/phases/p04/docs plan/09-rooms/phases/p03/docs plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`.
- Scratch DBs: `openbot_p09p01_mac02`, `openbot_p09p01_mac02_test` (reused; sequential phases).
- Authorizations: user "p01 then continue in order"; no commit authorization.

## Coordination

- Authority `plan/09-rooms/COORDINATION.md`, checked at revision 22 (pinned `p04/docs/logs/coordination-r22.md`);
  registered at r23.
- Notices targeting p05 (responses pending, dispositions recorded at gate D1):
  - 09R-C003 r3: item 3 composer half (explicit reply target sent and shown; structured `mentions` as byte offsets
    of `text_body` as received) and email half (a room wait answered by email, `room_transport_`); item 6 (email
    standing of a room member on a room thread; `TooManyAddressees` feedback on Resend/SendGrid).
  - 09R-C004 r1: inspection rendering of `room_discussions`; G6 authorization test; pause/resume routes;
    recipient-level checks at delivery for any room transport.
  - 09R-C005 r1 item 1: archive copy (refusal counts discussions; button/help text).

## Requirements

`plan/09-rooms/05-ui-transport-and-docs.md` batches 05A (lists, settings, conversation), 05B (existing transports
and API), 05C (documentation); README design and verification protocol; AGENTS.md (competing claimants, browser
tests on native rendered markup, focused-then-final verification); page-level AGENTS vocabulary rule.

## Batches (planned)

- B1 = 05A (UI: lists, creation/settings, mention picker, timeline states, pause controls; browser tests).
- B2 = 05B (API/routes, SMTP and provider webhooks, outbound recipients, relay/channel.call boundaries).
- B3 = 05C (documentation; docs-only checks).

## Gate 09R-P05-D1 (B1 decisions, 05A)

- r1 (2026-11-27): decision text pinned at `logs/09R-P05-D1-r1-decision-text.md` (investigation
  `logs/investigation-ui.md`). D1.1 one channel model with kind-aware surfaces (sidebar Desks/Rooms/Direct,
  `/ui/rooms` list with unit/goal filter, desk-only affordances hidden for rooms); D1.2 room create/settings routes
  over the existing use cases; D1.3 `ThreadMessageView.room` (reply ref, addressees, per-agent `RoomTurnState`),
  `RoomThreadState`, discussions panel (C004.1); D1.4 `room_turns`/`room_threads` notify `thread_activity`, OOB
  fragments on the `activity` event; D1.5 composer contract (directory route, combobox, span tracking, byte offsets
  of CRLF text, recipients line, reply target; C003.3); D1.6 pause/resume use case and routes (C004.3); D1.7
  vocabulary rule and archive copy (C005.1). Review 09R-P05-D1-R1 requested from B.
- R1 result (B, 2026-11-27): CHANGES REQUIRED (medium), findings `09R-P05-D1-R1-F1`…`F7`, `-S1` (REVIEW.md).
- r2 (2026-11-27): decision text pinned at `logs/09R-P05-D1-r2-decision-text.md` (sha256
  `fb82335d05565984366696ce626a0cdbb6dfb2ed204bfd298cca6c8af263033f`), replacing r1 in full. F1: offsets of the text
  as the htmx urlencoded form transmits it (LF), `mentions` written in `htmx:configRequest`, Enter selects only with
  the list open, C003.3 response correction text, intercepted-request browser assertion plus route test. F2: total
  `RoomTurnState` table over `ThreadActivity::from_run` refined by the open decision row and the
  `workflow_channel_questions` row; reason-text table for every code with a fallback and a source-scan coverage test;
  review link by decision id shown to listed reviewers only, none on restricted messages; engine-produced fixtures.
  F3: consumer inventory and shared-string table; region-scoped wording test; the three composer forms named. F4:
  `room_thread_parts` (newest 50 messages with turns, 20 discussions) shared by page and stream, per-part digest so a
  wake sends only changes, `WHEN` clauses and `notify_room_activity`, `room_stream_` DB-backed test. F5: clause map;
  page-window notice on rooms and a per-turn `history_omitted` note. F6: removed viewer gets an `access` event and
  `sse-close`; removed mention re-render; replayed dumped responses. F7: unit read-only, existing pause/resume use
  cases, all mutation routes named including `/actor`. S1.1–S1.6 adopted (S1.6: restricted-message attribution fix).
  Recheck 09R-P05-D1-R2 requested from B.
- R2 result (B, 2026-11-27): CHANGES REQUIRED (low): `09R-P05-D1-R2-F1` (reason table not total, coverage scan by
  prefix), `-F2` (`access` event on any read error), `-F3` (history note counts exchanges, not messages); `-S1` 1–4.
  R1 F1–F7 and S1 closed.
- r3 (2026-11-27): `logs/09R-P05-D1-r3-decision-text.md` (sha256 `2a725a19b50ec5460520cf059eb86baf4d28c5629c8f8fd5ba39dfd7520f17b2`), replacing r2 in full. R2-F1: rows for the
  admission, budget, resource, knowledge, input/key and `workflow.role_*` codes, a by-state fallback (never "Ended" on
  a refusal), and a coverage test built from the producers (`RoleRefusalKind::ALL`, the code constants, and a scan
  of non-test `src/` and the migration for literals reaching `room_turns.reason` / `room_discussions.stop_reason`).
  R2-F2: `access` only on `NotFound` / `Forbidden`, other errors end the stream as today (asserted); desk streams send
  the desk wording. R2-F3: no count, the copy is "Earlier conversation history was left out to fit the agent's
  limit.", no note without a retained preparation. R2-S1: a review fixture is built in B1, and a child-run wait
  reopens the gate; a submitted-decision row; page chips come from `room_entries` over the window, while the stream
  uses `room_thread_parts` → the same projection; older-page DELETE refuses a room, and room rows get only Threads
  and Settings. Recheck 09R-P05-D1-R3 requested from B.
- R3 result (B, 2026-11-27): CHANGES REQUIRED (low): `09R-P05-D1-R3-F1` (r3 made the older `DELETE` refuse a room,
  against p01's generic delete path), `-F2` (coverage scan misses `CASE`/`:=`/`COALESCE`/`Ok(Some(..))` forms);
  `-S1` 1–3. R2 F1–F3 and S1 closed.
- r4 (2026-11-27): `logs/09R-P05-D1-r4-decision-text.md` (sha256 `daf5628fd4100dda62184bcd715fe9e5504bf9d947d3d8db65860bf2a737588d`), replacing r3 in full. R3-F1: room
  deletion through `delete_channel`, from a settings-page danger card (`POST /ui/rooms/{id}/delete`) and from the
  older `DELETE` (both kinds, kind-worded confirm), tested in `room_routes_`. R3-F2: a plain whole-literal search
  (`room\.[a-z_]+`, `unit.archived`) over non-test src/ and the migration, beside the producer part, with the
  `room.turn_limit` / `room.unavailable` counterfactual recorded. S1: the role row copy, the direct-conversation
  `access` wording, and the `expect_closed` contract change plus the `direct_thread_ui_revocation_` family. Recheck
  09R-P05-D1-R4 requested.
- R4 result (B, 2026-11-27): **PASS** for r4, sha256 `daf5628fd4100dda62184bcd715fe9e5504bf9d947d3d8db65860bf2a737588d`
  (note `09R-P05-D1-R4-N1`). Optional `-R4-S1` adopted in implementation without changing the decision: (1) the delete
  confirm does not promise thread deletion (`delete` refuses a channel with threads, schedules, runs or non-member
  bindings), and the refusal is worded for a room; (2) the single-quoted code search also runs over non-test `src/`;
  (3) the Rust-only counterfactual uses `room.stale_binding`. Carried to the B1 review: where a room review wait sits,
  Firefox/WebKit, simulate/schedule refusals, and the counterfactuals recorded here.
- Coordination dispositions (B's pass at r4): C003 r3 item 3 composer half → D1.6 (r2); email half and item 6 → B2;
  C004 items 1–3 → D1.3/D1.8 (r2) and the G6 route test; item 4 → B2; C005 item 1 → D1.9 (r2).

## B1 implementation (accepted in phase, 2026-11-27)

Per decision r4 (`logs/09R-P05-D1-r4-decision-text.md`). Built:
- Schema: `notify_room_activity()` and triggers `room_turns_activity_insert`, `room_turns_activity`,
  `room_threads_activity`, `room_discussions_activity` (init migration, after `room_discussions_close`); scratch DBs
  reset.
- Domain `entities/room_timeline.rs`: `RoomTurnState::from_facts` over `ThreadActivity::from_run`, the reason table
  (`room_reason_text`, `turn_reason_words` / `discussion_reason_words`, by-state fallback), views, `RoomThreadParts`,
  `ROOM_LIVE_MESSAGE_LIMIT` 50, `ROOM_DISCUSSION_PANEL_LIMIT` 20, `RoomEntryView::for_reader` (no review link on an
  unreadable message); `RoleRefusalKind::ALL`; `ThreadMessageView.room`; `DepartmentDesk.kind`.
- Persistence: `persistence/room_timeline.rs` (`read_room_timeline`, `read_room_thread_state`,
  `read_room_turn_messages`) behind `ThreadPersistence` (`room_timeline`, `room_thread_state`, `room_turn_messages`);
  `thread_activity.rs` `without_unreadable_runs` (S1.6); `department.rs` `desks()` reads `kind`.
- Application: `require_readable_inbox` returns the channel; `fill_room_entries`, `room_thread_parts`,
  `room_live_entries`; `ReadableInbox::is_room`; `ChannelWrite::normalize` checks the address shape
  (`address_shape`) after `validate_slug`.
- HTTP: `/ui/rooms*` (`routes/ui_rooms.rs`: list with unit/goal filter, create, settings, roster, actor, delete,
  pause/resume, member directory; `refusal_text` words a refusal for a room); the D1.1 inventory refusals on desk-only
  routes; thread stream room parts by digest, `access` event + `sse-close` on NotFound/Forbidden only, kind-worded;
  refused room sends re-render through `refused_room_state` (kept text, still-valid spans, reply target, dropped
  note); sidebar Desks/Rooms/Direct; department page lists desks and rooms under their own headings; archive copy
  (C005.1). Routers made generic over `FromRef` state (`ui_rooms`, `channel`, `ui_channels`, `mailbox_routes`) so
  the DB-backed HTTP tests mount them on the engine deployment.
- Pages: `pages/room_timeline.rs`, `pages/room_settings.rs`, `pages/room_composer.rs` (`ROOM_COMPOSER_SCRIPT`);
  vocabulary rule in `pages/AGENTS.md`.

### Verification mapping (decision r4 verification plan → tests)

| Plan item | Test(s) | Decisive assertions |
| --- | --- | --- |
| Turn-state table, reason table, fallback | `room_turn_state_mapping`, `room_turn_reason_fallback_is_by_state` (unit) | every table row; refusals never "Ended" |
| Reason-code coverage from producers [R2-F1, R3-F2] | `room_reason_codes_from_every_producer_have_words` (`workflow/room_reason_coverage_tests.rs`) | producer constants + scans of non-test `src/` and the migration; counterfactuals: removing the row for `room.turn_limit`, `room.unavailable`, `room.stale_binding`, `workflow.role_no_holder`, `budget.goal_exhausted`, `input_rejected` or `room.admission_failed` leaves exactly that code missing |
| Engine-produced turn states + timeline linkage | `room_ui_turn_states_from_engine_runs_and_the_timeline_linkage` | Working (barrier) → Replied; WaitingForInput naming the respondent (p03 ask-back); NoReply; a removed addressee "(no longer a member)"; reply in window (href, "(reply)") and out of window ("(an earlier message)", no href); page-window notice |
| AwaitingReview + link to reviewer only | `room_ui_awaiting_review_links_the_decision_for_its_reviewer_only`; `room_turn_review_link_is_only_on_a_readable_message` (unit) | `/ui/workflow-decisions/{id}` for the listed reviewer, absent for the owner; cleared on an unreadable message |
| Refused / budget / cancelled, pause, discussions panel, G6 | `room_ui_refusals_pause_and_the_discussions_panel` | `room.unavailable` words and no history note; 21 discussions → 20 + notice; pause/resume via route, admin and outsider 404; G6 `/ui/messages` 404; `room.paused`; `budget.unit_exhausted` "The department's budget is used up" |
| History note [R2-F3] | end of `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` | the trimmed turn's chip carries the copy; exactly one `data-history-omitted` |
| Region-scoped wording | `room_ui_wording_room_regions_say_room_and_desk_regions_say_desk`; `room_ui_department_page_lists_desks_and_rooms_under_their_own_headings` | html5ever regions (thread/compose/reply panes, list rows, settings main) say no "desk" for rooms and no "room" for desks; sidebar headings |
| D1.2 routes + authorization, unit/goal filter, create form, settings refusals | `room_routes_settings_roster_actor_and_directory_follow_who_may_reach_them`, `room_routes_list_filter_create_form_and_settings_refusals` | owner/member/manager-not-reader (configuration only)/outsider (404); roster and actor routes for managers; subtree filter by unit and by goal unit (option listed, selected, only its subtree); invalid slug, run-as and archived-unit banners |
| Deletion [R3-F1] | `room_routes_deletion_from_settings_and_the_older_route_is_audited_and_outsiders_find_nothing` | both routes through `delete_channel`, `room_deleted` audit, outsider 404 |
| D1.1 inventory refusals | `room_routes_desk_only_routes_refuse_a_room` | desk edit/simulate/PUT, `/ui/channels/{room}`, local agents `?channel=`, schedule save |
| C003 route half [F1] | `room_routes_the_browser_composers_request_is_accepted` | the same `text_body`/`mentions` the browser sends: 200, stored body byte-equal, mention addressee = the helper |
| Stream [F4, R2-F2] | `room_stream_turn_transitions_and_a_pause_arrive_and_unchanged_parts_are_not_resent`, `room_stream_a_failure_that_is_not_a_refusal_ends_without_an_access_event_and_a_desk_says_desk`; `room_stream_attribution_names_no_run_on_a_message_above_the_viewer` (unit, S1.6) | production listener; queued → replied chip; pause part; quiet wake re-sends no part; removal → one `access` event, close, reconnect 404; stand-in reader error → close without `access`; desk wording |
| Browser [F1, F6] | `scripts/tests/room-composer-browser.mjs` over `dump_room_browser_fixtures` | `@` opens, ArrowDown/Enter select, Enter sends only closed, Escape, focus, accessible names; span shift and drop; captured request: LF (no `%0D`), spans in UTF-8 bytes = expected; reply target and cancel; refused pane (text, target, recipients line with the dropped note); directory 404 "Members unavailable."; send 404 toast; `access` closes with no reconnect. Counterfactuals in `logs/09R-P05-B1-browser-R1.txt` (UTF-16 offsets, Enter-while-open sends, unreported directory 404, no `sse-close`, no span shift: each fails) |
| Regression families | `desk_wording_`, `ui_channels`, `department_`, `ui_stream`, `ui_direct` (`expect_access_then_closed` at the revoked direct stream), `direct_thread`, `use_cases::channel`, `adapters::http::pages`, `adapters::http::routes` | see check results |

### Deviations and stand-ins (what they leave unproved)

- (Superseded at R2 by `09R-P05-B1-R1-F6`: agent replies now show the request they answer.)
- The in-window reply link targets `#room-entry-{id}` (the room block) instead of `#message-{id}`.
- Restricted-message review link and S1.6 are covered by unit tests only: an engine fixture is not reachable (person
  messages are stamped PUBLIC, a lower-level room member makes L5 runs refuse, and room replies carry no run
  attribution).
- Compose/reply regions are `#detail-pane[data-pane=compose|reply]`, not `#compose-pane` / `#reply-pane`.
- Two extra reason rows: `unavailable`, `transient_exhausted`.
- The discussions notice reads "Showing the newest 20 discussions." (no total). At R1 the read still fetched 50
  (`09R-P05-B1-R1-F7`); since R2 it takes the limit (21, open first, in SQL).
- The channel address shape check (`address_shape`) also applies to desks: an invalid slug used to reach the
  database and answer 500.
- Settings refusal banners exercised: invalid slug, run-as, archived unit. `RoomStepUnsupported`,
  `ResourceOutsideUnit` and roster bounds render through the same `refusal_text` path but are not each asserted.
- A refused room send shows the pre-existing mailbox prefix ("Failed to send message: Bad request: …"), unchanged
  from desks.
- Browser test runs on Chromium only (Firefox/WebKit not installed); the browser uses dumped real responses, the
  route test proves the server accepts the same body.
- A room review wait sits on the turn's own run (literal reviewers in the source; member bindings carry no params),
  so the child-run case of R2-S1.1 does not arise and the gate is not reopened.

### Check results (local Postgres, scratch DBs `openbot_p09p01_mac02{,_test}`, cargo +1.95.0, Chromium via Playwright)

- Composer route test + fixture producer, first run: 2 passed (scratch; superseded by the runs below).
- Focused R1 `cargo test --offline --lib -- room_ desk_wording_ ui_channels department_ ui_stream ui_direct
  direct_thread use_cases::channel adapters::http::pages adapters::http::routes room_timeline`
  (`logs/09R-P05-B1-focused-R1.txt`): **FAIL** 1098 passed, 5 failed. Causes, all from this batch: four assertions
  still carried the pre-D1 copy (sidebar header, "Select a desk…", the deliveries filter option, the Direct group
  heading), and `room_settings.rs` used daisyUI 4's `label-text`. Fixed; the deliveries filter, which lists both
  kinds, now reads "All desks and rooms" / "Filter by desk or room" (D1.1 "both" rule). Added the goal-unit case to
  `room_routes_list_filter_create_form_and_settings_refusals`.
- Focused R2, same command (`logs/09R-P05-B1-focused-R2.txt`): **PASS** 1103 passed, 0 failed, 16 ignored.
- `cargo fmt --check` (`logs/09R-P05-B1-fmt-R1.txt`): PASS.
- Clippy `cargo clippy --offline --lib --tests -- -D warnings`: R1 (`logs/09R-P05-B1-clippy-R1.txt`) four findings
  in this batch (`room_settings.rs` format-in-format, `thread_activity.rs` items after the test module,
  `room_http_e2e_tests.rs` needless lifetime and borrow), fixed; R2 (`logs/09R-P05-B1-clippy-R2.txt`) leaves exactly
  ten errors, all in files unchanged from HEAD `a2884c8d` (`attribution/mod.rs:388`, knowledge scope tests and
  fixtures, `delegated_administration_tests.rs:687`, `run_scope_child_tests.rs`, `run_scope_native_tests.rs`):
  **pre-existing, unrelated**, left as is (not a clean clippy gate; reported for p06).
- `cargo sqlx prepare --check -- --lib` (`logs/09R-P05-B1-sqlx-prepare-R1.txt`): PASS (the "potentially unused
  queries" warning is advisory; this batch adds no compile-time queries).
- `scripts/stack-budget.sh --offline -- room_` (`logs/09R-P05-B1-stack-budget-R1.txt`): PASS 299 passed at 2048 KiB.
- After the clippy fixes: `room_routes_ room_ui_ room_stream_ adapters::http::pages` with the fixture producer
  (`logs/09R-P05-B1-after-clippy-R1.txt`: 237 passed, 4 failed — the four failures are other ignored producers that
  `--include-ignored` pulled in, each panicking on its unset fixture env var; `dump_room_browser_fixtures` ok) and
  without it (`logs/09R-P05-B1-after-clippy-R2.txt`): **PASS** 236 passed.
- Browser `node --test scripts/tests/room-composer-browser.mjs`: R1 with counterfactuals
  (`logs/09R-P05-B1-browser-R1.txt`, each of five mutations fails the test) and R2 on the fixtures regenerated after
  the clippy fixes (`logs/09R-P05-B1-browser-R2.txt`): **PASS**.
- Not run in B1 (p06 full gate): the whole DB suite, `scripts/check.sh`, Firefox/WebKit.

### Review 09R-P05-B1-R1 (requested 2026-11-27)

- Artifact `a1b0434e3d56da2755eeb74bac9d8dede4ea43b3a578e4a5a5757f3f6c3f9da8` on base `a2884c8d` (snapshot
  `logs/09R-P05-B1-R1-snapshot.txt`, exclusions as in Identity); manifest `logs/09R-P05-B1-R1.evidence.json`
  (validated: 7 PASS, 4 FAIL retained, 1 NOT EXERCISED). p05-touched files (mtime after p04's last manifest,
  approximate): `logs/09R-P05-B1-R1-changed-files.txt`. Coordination r23, unchanged since registration.

### Review 09R-P05-B1-R1 result and corrections (2026-11-27)

B: CHANGES REQUIRED (low), `09R-P05-B1-R1-F1`…`F7`, `-S1` (REVIEW.md, note `09R-P05-B1-R1-N1`). All corrected in one
round:
- F1 picker: `ROOM_COMPOSER_SCRIPT` lookups carry a sequence number and an `AbortController`; a newer token, a
  finished token, Escape (open or with a lookup pending), a selection and focus loss cancel the pending lookup; an
  answer applies only while its query is still the token at the caret. Paging: the directory's `data-next` is kept;
  ArrowDown past the last option or scrolling to the end fetches `after=` and appends, with a "More members: keep
  going down." row while more exist. Browser cases: a late older answer ignored, a space ending the token makes no
  lookup, paging into page 2 and selecting from it, Escape during a pending lookup then Enter sends `@he` with no
  mention. The producer adds 18 people so the room spans two pages (`directory-page-{1,2}.html`).
  Counterfactuals (`logs/09R-P05-B1-R2-browser.txt`): cancel as a no-op, no ordering guard and no abort, no paging —
  each fails, beside the five R1 ones.
- F2: `room_stream_only_not_found_and_forbidden_are_refusals` (unit, every relevant `AppError` kind) and
  `room_stream_a_database_failure_in_the_room_read_ends_without_an_access_event` (drops `room_threads` after the
  first frames, so `room_thread_parts`, a classified read, fails with a database error; a rename was not enough: a
  cached prepared statement follows the table). Counterfactual `is_refusal` → `true` fails both
  (`logs/09R-P05-B1-R2-f2-counterfactual.txt`).
- F3: the reviewer posts "Approved, go ahead" plainly and "Approved: go ahead and send it" as a reply to the request;
  after the engine drains the intents the decision is unsubmitted, no agent message exists, both posts are stored and
  the chip is still "Awaiting review" with the reviewer's link. (Observed: two identical bodies from the same author
  in a row are stored once by the existing send path; the test uses distinct texts. Not investigated further.)
- F4: `room_routes_another_companys_room_and_thread_are_not_found_and_unchanged`: a second company and its owner;
  every new room route (settings GET/POST, directory, members add/remove, actor, delete, pause/resume, including A's
  thread under B's own room) under both company ids answers 404; name, roster, pause state and audit unchanged.
- F5: no rewriting. `ChannelWrite::normalize(kind)` words name/address/alias refusals by kind (`SlugKind::RoomAddress`,
  `RoomAlias`); the reserved-suffix sentence says "an address"; the address conflict names "a desk, room, person or
  agent"; the delete refusal names the kind. `refusal_text` passes messages through. Cases: `Help_Desk` →
  "Invalid room address 'help_desk'…", `help-desk` held by a desk → "…already in use by a desk, room, person or agent…".
- F6: `workflow_message_intents.responds_to_message_id` (init migration, FK to messages): set by `continue_on` to the
  source intent's message; display only — `room_enqueue_turns` and addressing read `reply_to_message_id` alone. The
  timeline target is `COALESCE(reply_to_message_id, responds_to_message_id)`. Asserted on the engine-produced reply in
  `room_ui_turn_states_from_engine_runs_and_the_timeline_linkage`: "Replying to <owner>" linking the request, no
  addressee, still one turn in the thread. Scratch DBs reset (`logs/09R-P05-B1-R2-db-reset.txt`).
- F7: `RoomRow.members` from one `ChannelPersistence::room_member_counts` read; `room_discussions(.., limit)` with
  `ORDER BY state <> 'open', created_at DESC … LIMIT $4`; the panel asks for 21.
- S1 adopted: 4 (`#thread-column[data-kind]`, scoped in the wording test for both kinds), 5 (each dropped mention
  named with its reason; `room_dropped_mention_names_the_mention_and_the_reason`), 6 (the settings delete refusal for
  a room with a thread, asserted), 7 (all R2 logs are taken on the R2 tree). Not adopted: 1 (keeping the panel open
  across updates needs an `htmx:oobBeforeSwap` hook no fixture can exercise yet, since no dumped frame carries an
  open discussion; deferred, noted for p06), 2 (the turn-trigger isolation: the pause trigger is isolated and the
  other triggers' SQL is the same function), 3 (the pause banner's two writers: with two people toggling within
  one round trip a late response can leave a stale banner until the next pause change or a reload; the route still
  refuses a stale action, so the effect is display only; recorded as a known limitation).
- R2 checks (`logs/09R-P05-B1-R2.evidence.json`, validated: 8 PASS, 3 FAIL retained, 1 NOT EXERCISED): focused
  families 1175 passed (`-R2-focused.txt`); fmt, sqlx, fixture dump and browser PASS; clippy only the ten pre-existing
  errors; stack budget `room_` 302 passed and one engine-progress timeout under host load (load average ~19, no
  overflow; the run took 762 s against 259 s at R1), the same test alone at 2 MiB passes (`-R2-stack-budget-rerun.txt`).
- Recheck 09R-P05-B1-R2 requested: artifact `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`
  (`logs/09R-P05-B1-R2-snapshot.txt`), coordination r23 unchanged.

### B1 acceptance (2026-11-27)

- B: **PASS** at `09R-P05-B1-R2` (note `09R-P05-B1-R2-N1`) for digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; R1 F1–F7 resolved, R1-S1 closed. Root recomputed
  the digest (same) and validated `logs/09R-P05-B1-R2.evidence.json`; coordination rechecked at r23 and advanced to
  r24 with the p05 responses (C003 item 3 composer half with the LF correction, C004 items 1–3, C005 item 1) and the
  new notice 09R-C006 r1 (duplicate identical post, target p06).
- Accepted in phase, uncommitted, not integrated. Unverified for B1 and left to p06's full gate: the whole DB suite,
  `scripts/check.sh`, the `room_` stack budget on this digest (recorded FAIL: one engine-progress timeout under load,
  the 09R-C005 item 3 test; no overflow), Firefox/WebKit, clippy's ten pre-existing errors.
- Optional `09R-P05-B1-R2-S1` carried into B2 (own phase): item 2 desk-worded fallback "The desk rejected this
  message." on room compose/reply (`routes/ui.rs:1121`, `:1291`); item 3 `loadMore` leaves `loading` set when its
  answer is dropped; item 4 a deletion test with `responds_to_message_id` filled; plus R1-S1 item 1 (panel open state
  across live updates). Item 1 (duplicate post) → 09R-C006; item 5 (stack budget) → 09R-C005 item 3.

## B2 (05B) — user decisions (2026-11-27)

- Room email **follows the turn**: an agent's reply or question in a room is emailed only to the person whose
  emailed message started that turn, when that message asked for delivery, the person is still a room member and
  is cleared for the content at delivery. People's in-app posts are never emailed; no roster or thread fanout.
  (User chose "Follow the turn" after the practical difference to "thread email parties" was explained.)
- Email standing (C003 item 6): **room members may reply by email** into any thread of their room (the product
  rule); non-members are still refused.


## Gate 09R-P05-D2 (B2 decisions, 05B)

- Gated because B2 changes authorization (email standing for rooms), a transport contract (outbound room email,
  new `RouteTarget` variant), a delivery-time recheck with a lock (concurrency), and the API idempotency key.
- Decision text r1: `logs/09R-P05-D2-r1-decision-text.md`, sha256
  `35acc757ef783063cea3ae7e1511ffd4ba17744d01ede9e988072001ec96fb77` (D2.1 API, D2.2 inbound, D2.3 outbound follows
  the turn, D2.4 delivery recheck, D2.5 relay/`channel.call`/`message.send`/quiet, D2.6 `_help`, carried B1 items,
  failure modes, affected contracts, verification plan).
- Base: B1 accepted `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b`; coordination r24.
- Review `09R-P05-D2-R1` requested from B (2026-11-27). No B2 code before PASS.
- Review `09R-P05-D2-R1` (B, 2026-11-27): CHANGES REQUIRED: F1–F3 medium, F4–F8 low, optional S1 (agent-review-findings.md).
- Decision text r2: `logs/09R-P05-D2-r2-decision-text.md`, sha256 `a880e97889c8425e5bb06fcbdb188ea864b477f772b4c654e16c1b1d1b88bac4`, answering F1–F8 (table "Changes from
  r1") and S1 items 1, 3, 4, 5 (2 recorded). Recheck `09R-P05-D2-R2` requested.
- Recheck `09R-P05-D2-R2` (B): CHANGES REQUIRED (low): R2-F1 generic-path room lock vs cancel-and-archive, R2-F2
  offsets not stored, R2-F3 publication validator/plan shapes; optional R2-S1. R1 F1, F3–F5, F7, F8, S1 resolved.
- Decision text r3: `logs/09R-P05-D2-r3-decision-text.md`, sha256
  `2c4185736b833275c0b37a5f26a579156f3029279e033d025916804a85ad99e8` (table "Changes from r2"): no lock in the
  eligibility check; replay compares stored facts (mention addressees by principal and position); one plan shape
  (always one delivery, D2.4 sole eligibility site, `channel_reply_publish_plan::{route, matches}` extended); S1 1–6.
  Recheck `09R-P05-D2-R3` requested.
- Recheck `09R-P05-D2-R3` (B): CHANGES REQUIRED (low): R3-F1 three init-migration guards refuse `room_reply_email`;
  optional R3-S1. R2-F1–F3 resolved; audience claim holds for the readers B checked.
- Decision text r4: `logs/09R-P05-D2-r4-decision-text.md`, sha256
  `efb36565c67e97a4b5d88bca88b351ea674d985d2b5e35843e4b96ca2ff713a0`: new D2.7 (per-guard shapes, p03 G1/S2
  replaced for emailed turns via a coordination line, schema cases, DB reset, sqlx metadata); R3-S1 1 → B3 docs,
  2 → TASK record plus case. Recheck `09R-P05-D2-R4` requested.
- **Gate 09R-P05-D2 PASS at r4** (recheck `09R-P05-D2-R4`, B, 2026-11-27; sha256 `efb36565…ff713a0`). Optional
  `09R-P05-D2-R4-S1` (schema arm also checks the source is inbound with a person author) taken in implementation.
  B2 implementation started on base `76338968…a627b`.

## B2 implementation (implemented 2026-11-27; R1 corrections 2026-11-28; recheck R2 pending)

Per gate 09R-P05-D2 r4. Code written (compiles `--lib --tests`):
- D2.3: `RouteTarget::RoomReplyEmail` (`application/workflow/message.rs`); `reply_target_on` room branch from
  immutable facts (deliver policy, inbound `external_conversation` email, person sender, source = this run's
  `room_turns.message_id`; `RunRoute.run`; `room_on`, `room_turn_author_on`); From name "{agent label} ({room})"
  set on the frozen sender; planner maps it like `ReplyEmail` (always one delivery; never in-app);
  `project_on` address-less recipient; `channel_reply_publish_plan::route` arm. Product/API/relay posts into a room
  forced `InAppOnly` in `CommitPlan::build`; room forms drop the delivery toggle (`mailbox.rs`).
- D2.7: init migration — kind CHECK, `require_channel_reply_proposal_links` `room_reply_email` arm (room, deliver,
  sender alias, room turn of this run on the source, R4-S1: source inbound `external_conversation` with a person
  email sender), `channel_reply_publication_matches` delivery arm accepts both kinds. Scratch DBs reset.
- D2.4: `room_email_refusal_on` at the single exit of `workflow_delivery_admission_on` (`message_receipts.rs`,
  body moved to `run_admission_on`); no lock of its own; recipient resolved from the delivery's one To address
  (any Cc or more To → revoked); owner or roster+team, verified bound identity, `knowledge::reader` level ≥ message
  `access_level`.
- D2.5: `message.send` to a `user` from a room sender refused ("A room's agents answer in the room; email follows
  the turn."); `channel.call` `DeniedCode::Room` / `channel_call.room_target` after the writable gate
  (`DeskFacts.room`, `desk_state_on`).
- D2.2: room standing for person (non-internal) senders the room authorized (`authorize_thread_injection`);
  `IngestRejection::RoomNotAlone(Box<BounceInfo>)` over authorized candidates (`prepare_channels`);
  `TooManyAddressees(Box<BounceInfo>)` via a closure into `address_room`; `BounceInfo.cause: Option<BounceCause>`,
  `bounce_cause` sentences; `room_bounce` helper.
- D2.6: `DirectoryKind` on `AddressDirectoryEntry`; `_help` lists Desks / "Rooms you are a member of" (+ "A room
  takes mail addressed to it alone.") / "Direct addresses (people and agents)"; kind-worded empty text.
- D2.3 From names: Resend `quoted_display_name` (atoms unquoted, else RFC 5322 quoted-string, controls removed).
- D2.1: `rooms_api.rs` (list/create/members/remove/pause/resume/discussions/messages, 256 KiB body limit);
  `room_api.rs` use case (`post_room_message`: bounds → room read + participate (404) → nonce key lookup via
  `message_for_external_key` and stored-fact comparison (subject, clean text, mention addressees by principal,
  reply target, thread) → ingest `InAppOnly` with `CanonicalMessageIngress::idempotency`; ingest `Conflict` → 409);
  `update_channel_json` room default `add_3rd_party=false`; JSON thread list of a room needs room read.
- Carried B1: room-worded fallback "The room refused this message." (`ui.rs`), `loadMore` clears `loading` on a
  dropped answer.
- Deviations from r4 (for review): (1) no `requester` field on the variant — D2.4 resolves the recipient from the delivery's To
  address; (2) the API key Message-ID uses the renderer's application format with a SHA-256-derived **v8** UUID
  nonce instead of an `api.` prefix (the renderer owns the format; v8 never equals a v4 nonce); (3) the commit does
  not report a recognised redelivery, so two concurrent same-body requests may both answer 201 with the same ids;
  (4) p02's `room_addressed_write_two_rooms_and_redelivery` replaced by
  `room_transport_a_room_with_another_destination_is_refused_whole_with_a_bounce` (D2.2 withdraws two-room filing);
  (5) **lock order**: an admission in progress holds the **company row** `FOR NO KEY UPDATE`
  (`authorize_company` → `authorize_person_with_locks`, `workflow/authority.rs:80-83`, called from
  `run_admission_on`, `message_receipts.rs:599`) and roster removal takes the same row first (owner prelock), so
  removal waits there — earlier than the room row r4 names, same order on both sides; the competing test observes
  that wait (citation corrected per 09R-P05-B2-R1-F6 item 7);
  (6) an absent API reply target matches whatever the ingest inferred; a retry that names the thread the first post
  opened conflicts (it would be stored with the thread's reply subject); (7) no room structured recipients exist on a
  `room_reply_email` proposal, so the validator adds none; (8) the admin roster read stays 200 as the UI has it;
  (9) `message.send` to a `user` from a room is refused with the engine's standard terminal `agent.rejected` (every
  `message.send` refusal is a `BadRequest` that ends the agent run; none carries its own code), not a distinct
  `message.room_user_destination` code — the text is as gated, the room turn fails `room.run_failed`;
  (10) removing the requester also ends a turn **waiting** on them (p04 retirement), so a question delivery is then
  refused by the run's own admission (`workflow_cancelled`) before the room check; the race cases accept either;
  (11) tool replies are not separately exercised: they take the same `reply_target_on` route and the single
  admission exit as questions; (12) a room member's reply selection carries no approval policy in production
  (bootstrap writes none, nothing else writes one), so a room reply can outlast only a question wait: "the frozen
  route stays equal through waits" is exercised over a question wait with a real account-email change
  (`room_transport_an_account_email_change_while_a_question_waits_publishes_in_the_room_only`), replacing the
  approval-wait level-drop case; (13) the room route reads only facts fixed at ingest (`messages.role`, the
  source's direction/audience, the run's own turn) — an agent or room **rename** during a wait refuses the reply,
  as a desk rename already does (`message.rs` comment; 09R-P05-B2-R1-F3); (14) the raw-MIME transports (SMTP,
  Resend) route the **first envelope recipient** as `To` plus the header `Cc` (`parse_raw_mime_to_payload`,
  `resend_api/inbound.rs:233`); a second `To` address is never a routing fact, so "room + desk" reaches
  `RoomNotAlone` only through `Cc`. Pre-existing for every desk (a second `To` desk silently receives nothing);
  recorded for COORDINATION, not changed in p05; (15) another room's thread on the discussions route answers 200
  with an empty list (the port's contract, query scoped by `channel_id`), not 404 as pause/resume/post do; no data
  of the sibling room is returned.
- C006 cause found (for p06): a post whose body equals an earlier message in the same thread is stored with an empty
  `clean_text_body` — the ingest strips it as quoted history (`strip_quoted_history`) — so the "stored once" in
  09R-C006 r1 is the strip, not a merge. Recorded for COORDINATION C006 r2.

### B2 verification mapping (gate r4 verification plan → tests)

| Gate item | Test(s) | Decisive assertion |
| --- | --- | --- |
| D2.3 one email to the requester alone; From room, name "{agent} (Room …)"; In-Reply-To; correlation mapped | `room_transport_an_emailed_request_is_answered_by_one_email_to_the_requester_alone` | one provider send, To = requester only, no Cc; From = room address; name suffix; In-Reply-To = request; room entry `external_conversation` mapped under the room binding; participants To = requester |
| D2.3 product post never emailed (F4) | `room_transport_a_product_post_is_never_emailed_even_when_it_asks` | `ReplyDelivery::Send` on a room post → no `workflow_reply` delivery, run `in_app_only` |
| D2.4 eligibility at delivery (C004 item 4) | `room_transport_a_requester_who_lost_the_room_is_refused_at_delivery` | removal → `RecipientRevoked`, worker cancels with zero provider calls, entry stays; then (rolled back) level above requester, identity `observed`, account email changed, not on team → `RecipientRevoked`; unchanged → `Proceed`; account unverified → `RecipientRevoked` |
| D2.4 competing (a)(b)(c), final path | `room_transport_competing_removal_and_admission_serialize_and_never_deadlock` | (b) removal observed waiting on the company row while the admission holds it, admission `Proceed`, removal completes, then `RecipientRevoked`; (c) 20 races, only proceed/revoked, no error |
| D2.4 generic path (question) (a)(c) | `room_transport_a_question_delivery_is_refused_after_removal_and_races_cleanly` | (a) removal first → refused (`workflow_cancelled`, deviation 10); 5 races on fresh questions → proceed/`workflow_cancelled`/`recipient_revoked`, no error |
| D2.4 generic path vs cancel-and-archive | `room_transport_a_question_delivery_racing_cancel_and_archive_never_deadlocks` | 4 rounds, admission and archive both complete without error (no `40P01`) |
| C003 item 3 email half | `room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn` | question delivery to requester alone, mapped; emailed answer joins the thread, intent `matched`, resumes the turn's run, `reply_to` = question, one turn, final reply emailed to requester |
| D2.2 inbound: another destination refused whole with bounce; TooManyAddressees cause | `room_transport_a_room_with_another_destination_is_refused_whole_with_a_bounce`, `room_addressed_write_text_overflow_refuses_the_email` (room_addressing_tests.rs) | `RoomNotAlone` / `TooManyAddressees` with `BounceCause` and `bounce_info()` present (the two webhook transports queue a bounce from it; SMTP answers 550 and queues none), no directory leak, redelivery adds nothing |
| D2.2 through a real SMTP session (F2) | `room_transport_smtp_a_member_is_accepted_and_mixed_or_foreign_mail_answers_550` | member's `@handle` mail `250`, one entry, one turn; the member's reply (In-Reply-To the opening) quoting the opening's `@handle` line `250`, filed, no new turn — counterfactual: the same reply with a fresh unquoted `@handle` line opens a second turn (R2-F1); room + open desk in `Cc` and room + another room in `Cc` → `550 5.7.1 Message rejected (A room takes mail addressed to it alone)`; non-member `550` naming no room; an agent's address as From → exactly `550 5.7.1 Message rejected (DMARC authentication did not pass)` (outside mail claiming a platform address fails the platform domain's DMARC; R2-S1 item 3); `.quiet` `250`, filed, no new turn; 17 mentions → `550 … A room message addresses at most 16 members`, nothing filed; no bounce rows |
| D2.2 through the signed Resend webhook (F2) | `room_transport_resend_webhook_accepts_a_member_once_and_bounces_mixed_mail_with_its_cause` | member's event posted twice → `completed`, one entry; room + desk in `Cc` → `ignored`, one queued bounce with "a room takes mail addressed to it alone" and the room footer, not "desk address"; non-member room + desk → desk copy filed, no room entry, no bounce; 17 mentions → `ignored`, bounce with "a room message can address at most 16 members"; forged top `Authentication-Results` for a member's address → `ignored`, no entry; removed member → `ignored`, no entry, no bounce |
| D2.2 non-member silent | `room_transport_a_non_member_is_refused_silently_and_learns_nothing_about_the_room` | `Unauthorized`, no bounce |
| C003 item 6 members reply by email | `room_transport_members_reply_by_email_into_any_thread_and_removed_members_cannot` | member's email into another thread accepted; removed member refused |
| D2.2 SMTP answer (unit) | `a_message_refused_on_its_merits_is_a_permanent_rejection` (+ `RoomNotAlone`, `TooManyAddressees`) | 550 permanent, line names the reason; the session itself is in the SMTP row above |
| D2.3 hostile From names, both transports | `a_display_name_that_could_change_the_envelope_is_quoted_so_the_address_stays` (Resend), `a_hostile_display_name_never_changes_the_sender_address` (SMTP) | rendered From parses back to the room address; no CR/LF |
| D2.5 `channel.call` to a room | `channel_call_contract` decision cases | `Denied(Room)`, `channel_call.room_target`, after writable gate |
| D2.5 `message.send` user from room | `room_origin_tool_call_send_to_a_person_is_refused_because_email_follows_the_turn` | turn `room.run_failed`, attempt `agent.rejected`, no delivery, no destination; positive control `room_origin_tool_call_send_is_agent_authored_and_addresses_nobody` |
| D2.5 relay / send-to-room / quiet unchanged | `room_origin_relay_agent_member_relay_records_an_agent_header`, `room_origin_tool_call_send_is_agent_authored_and_addresses_nobody`, `room_pause_*` (regression family) | unchanged and passing |
| D2.6 `_help` by kind | `room_transport_help_lists_desks_rooms_and_direct_addresses_by_kind`, help text test (thread/tests.rs) | headings, room line, desk example |
| D2.7 schema guards | `room_transport_the_schema_admits_a_room_email_only_for_the_runs_emailed_turn` | stored shape admitted; refused, each by its own condition (F5): desk kind on a room, room kind on a desk, the turn's run another's, source `internal_only`, source `role='agent'`, in-app run with the owner source's policy changed too; publication: room kind with its delivery true, without it false, the same facts re-sealed as `reply_internal` conversation true. Counterfactuals: drop `context.delivery_policy='deliver'` → the in-app case fails; principal-kind check instead of `role` → the agent-role case and the email-change wait test fail |
| D2.3 planner never plans a room email in-app (F6 item 1) | `room_transport_the_planner_never_plans_a_room_email_in_app` | `RoomReplyEmail` + `InAppOnly` → `BadRequest`; `ReplyEmail` + `InAppOnly` → one destination, no delivery, no recipient. Counterfactual: guard removed → planned in-app, test fails |
| D2.3 frozen route through a wait (F3) | `room_transport_an_account_email_change_while_a_question_waits_publishes_in_the_room_only` | real `update_profile` email change while the question waits; product answer resumes; turn completes, one published agent reply, both deliveries `recipient_revoked`, zero provider calls |
| D2.3 the requester's email reply is answered by email again; roster add sends none (F6 item 4) | `room_transport_a_requesters_email_reply_to_the_answer_is_answered_by_email_again` | plain reply (no `@handle`) In-Reply-To the emailed answer continues the thread, one new turn (2 total), second answer To the requester alone, no Cc, In-Reply-To the reply; adding a member afterwards: still 2 provider sends, 2 room deliveries |
| D2.1 API routes, authority, bounds | `room_api_routes_follow_who_may_reach_them_and_their_bounds` | not-found for outsiders and another company's path; admin roster 200; limits |
| D2.1 sibling ids (F6 item 2) | `room_api_a_sibling_rooms_thread_or_message_is_never_reached_through_this_room` | another room's thread on pause/resume (owner) and as a post's `thread_id` → 404; `reply_to_message_id` from another room's thread, with or without our thread → 404; discussions of their thread: 1 there, `[]` here (deviation 15); each room keeps one message |
| D2.1 API post the ingest shortens or self-addresses (F1) | `room_api_a_post_the_ingest_shortens_or_self_addresses_still_repeats_as_itself` | repeat of a post whose stored body the ingest shortened (asserted: stored `clean_text_body` differs from the posted text, R2-S1 item 2), or that mentions the caller, answers 200 with the same ids |
| D2.1 key scoped to the caller's application posts (F4) | `room_api_an_email_carrying_an_api_message_id_is_never_a_replay` | (a) API first then an email reusing its Message-ID: the ingest's own dedup refuses the email (`Conflict`), API repeat still 200; (b) another member's email first: the API key answers 409; (c) the **caller's own** email with the key's Message-ID, then the API posting the same subject and text under that key → 409, nothing stored — decided only by the application-post scope: counterfactual (scope check skipped) answers 200 (R2-F2) |
| D2.1 idempotency | `room_api_messages_are_idempotent_by_key_and_bounded`, `room_api_competing_requests_with_one_key_store_one_message` | repeat 200 same ids; any difference 409; other caller's key is its own message; replay before preflight; removed member 404; bounds 400/413; concurrent same body one message, different bodies one stored + one 409 |
| Carried B1 S1 item 4 | `tenant_fk_small_responding_intent_survives_channel_and_company_deletion` | message delete refused by `workflow_message_intent_responds_to`; channel and company delete succeed |

Not exercised (recorded; derived by subtracting this mapping from the r4 verification plan line by line, per
09R-P05-B2-R1-F6), each with what it leaves unproved and its owner:
- SendGrid inbound route, room cases (mixed destinations, too many addressees → queued bounce): no route test
  fixture exists for SendGrid (its handler needs a full `AppState`; no DB-backed SendGrid route test exists at
  all). It shares `preflight_inbound` + `handle_bounce_dispatch` with the Resend decoder, which is exercised.
  Unproved: SendGrid's own decode and queueing of a room bounce. Owner: p06 (deviation from 05B, for agreement).
- SMTP: display-name forgery (sender identity is the address, `extract_email`; the name is never consulted, and the
  non-member case covers a foreign address); an unaligned / DMARC-failing From of a member's address through the
  SMTP session's own DNS verdict (the webhook's forged-verdict case covers `guard_ingress` refusing a member
  address); room + direct address (a direct address the member may not write to is not an authorized candidate,
  so it would not count). Owner: p06.
- Resend: "a member not yet party replies into an existing thread" (covered below the transport by
  `room_transport_members_reply_by_email_into_any_thread_and_removed_members_cannot`). Owner: p06.
- Publication validator `channel_reply_publish_plan::matches` refusals for `RoomReplyEmail` (no delivery, two
  deliveries, a Cc, internal audience) as a unit: building a `PublicationArtifact` needs a frozen proposal; the
  schema's `channel_reply_publication_matches` refusal of a delivery-less room email (D2.7 row) and the e2e
  one-delivery/no-Cc assertions cover the same facts at other layers. Owner: p06.
- API: a member of another company calling this company's room paths (the outsider and another company's path
  are covered); a replay under a full turn limit. Owner: p06.
- Outbound: an agent continuation sends none (no agent-initiated continuation turn exists in the fixture); a
  mention alone sends none (covered for product posts by
  `room_transport_a_product_post_is_never_emailed_even_when_it_asks`). Owner: p06.
- A relay cycle through a room (`LoopCycle` is exercised generically in `address_resolution_tests.rs`). Owner: p06.
- Competing case (c) through `begin_part` with a provider-call count equal to `Proceed`: the test races
  `workflow_delivery_admission_on` in a transaction (the single exit `begin_part` calls) and asserts only
  proceed/revoked outcomes. Unproved: that the worker's send count equals the `Proceed` count. Owner: p06.
- The room pane does not show the requester as `To` (r4 outbound plan): holds by reading — the pane builds `To:`
  from the room's addressees only — but no test asserts it for an emailed reply. Unproved: a future pane change
  rendering the delivery recipient. Owner: p06 (R2-F1).
- Real Resend acceptance of a quoted name (fake provider only); tool-reply deliveries (deviation 11).
- Agreed by the reviewer at R2 (`09R-P05-B2-R2-N1`, judgement (c)): the entries above, SendGrid included, are a
  recorded deviation from 05B owed to p06; deviations 14 and 15 agreed (judgements (a), (b)).

Defect found and fixed while writing the SMTP hostile-name case: a From name containing CR/LF made lettre's
`Message::formatted()` panic ("a Display implementation returned an error") — an SMTP send of such a name would
crash the delivery task. Both transports now clean the name through one helper,
`protocols::email::display_name` (controls removed, trimmed, empty → none); Resend's `quoted_display_name` quotes
the cleaned name, SMTP's `mailbox` hands it to lettre. Also from clippy: `address_room` takes the room `&Channel`
(was company and room ids, 8 arguments); a stale doc comment of the replaced two-room test removed.

### B2 checks (2026-11-27, scratch DB `openbot_p09p01_mac02{,_test}`, toolchain 1.95.0)

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Focused B2 | `cargo test --offline --lib -- room_transport_` etc. | pass (one load timeout in the C003 item 3 test, passes alone) | `logs/09R-P05-B2-focused-{1..4}.txt` |
| Regression families | `cargo test --offline --lib -- room_ channel_call help bounce resend smtp channel_reply knowledge_message delivery message_ingress ui_direct adapters::http::routes tenant_fk_small_ display_name` | 1442 passed, 0 failed, 16 ignored | `logs/09R-P05-B2-regression.txt` |
| After the regression run | `-- a_hostile_display_name_never_changes display_name resend smtp::transport` | 77 passed | (inline) |
| fmt | `cargo fmt --check` | clean | — |
| clippy | `cargo clippy --offline --lib --tests -- -D warnings` | the 10 pre-existing errors only (none in B2 files) | `logs/09R-P05-B2-clippy.txt` |
| sqlx | `cargo sqlx prepare --check -- --lib` | exit 0 (advisory "potentially unused queries" warning) | `logs/09R-P05-B2-sqlx-check.txt` |
| Stack budget `room_` | `scripts/stack-budget.sh room_` (2 MiB) | 318 passed, 0 failed, 6 ignored; no overflow | `logs/09R-P05-B2-stack-budget.txt` |
| Counterfactual | D2.4 `room_email_refusal_on` forced to `None` and D2.5 room check disabled; `-- room_transport_a_requester_who_lost room_transport_competing_removal room_origin_tool_call_send_to_a_person` | all 3 FAIL as expected; sources restored byte-identical (`cmp`) | `logs/09R-P05-B2-counterfactual.txt` |

Not run here (p06 full gate): whole DB suite, `scripts/check.sh`, migrations on a fresh DB beyond the scratch
reset, browsers. (The R1 note "no schema counterfactual" is superseded: R2 ran two, below.)

## Review 09R-P05-B2-R1 (requested 2026-11-27)

- Artifact digest `2c9f845c4ac2314ffc96f3ec23e637de9c7f5c08b4c881088fdd5e9a5bf01af1`, base HEAD `a2884c8d`
  (B1 accepted `76338968…a627b` is the batch base; review the working-tree delta since B1), exclusions as HANDOFF.
- Manifest `logs/09R-P05-B2-R1.evidence.json` (sha256 `4028fb1a…cc428`), validated against the digest.
- Gate 09R-P05-D2 r4 (`efb36565…ff713a0`); coordination r24 (unchanged since B1 acceptance).


## Corrections for 09R-P05-B2-R1 (2026-11-28; recheck 09R-P05-B2-R2 requested)

| Finding | Disposition | Where |
| --- | --- | --- |
| F1 (medium) API 409 on a post the ingest shortened or that mentions the caller | fixed: stored-post comparison requires the author to be the caller, compares the canonical subject and the stored raw text body, and excludes the caller from requested mentions | `room_api.rs` (`stored_post_matches`), `ingest/canonical.rs` (`canonical_subject` re-exported); test `room_api_a_post_the_ingest_shortens_or_self_addresses_still_repeats_as_itself` |
| F2 (medium) no room case through SMTP / Resend / SendGrid; mapping row wrong | fixed for SMTP and the signed Resend webhook (one accepted, refused and bounced cases each, cause sentences asserted, the queued bounce for Resend); SendGrid and the remaining r4 transport items recorded NOT EXERCISED with owner p06 (deviation from 05B, for agreement); mapping row corrected (SMTP answers 550, queues no bounce); routing finding recorded as deviation 14 | `room_transport_e2e_tests.rs`; test helpers `public_desk_private_agent_{smtp,webhook}_tests.rs` (`Mail` fields `sender`, `recipient`, `cc`, `body`, `auth` visible to the room tests) |
| F3 (low) the route read live state | fixed: `SourceFacts.human` from `messages.role` and the schema arm `source.role='human'`; rename-during-wait refusal documented (deviation 13); wait case over a question with a real email change (deviation 12). Counterfactual (principal-kind check) fails the wait test | `workflow/message.rs`, init migration |
| F4 (low) key lookup not scoped to the caller's application posts | fixed: `room_application_post_author` (human origin, `structured`/`none` mention source, inbound, role human) gates the replay | `ports/thread/mod.rs`, `persistence/thread/mod.rs`; test `room_api_an_email_carrying_an_api_message_id_is_never_a_replay` |
| F5 (low) two D2.7 assertions decided by other conditions | fixed: the turn case changes only the turn's run; the in-app case changes the owner source's policy too; the publication case re-seals to `reply_internal`. Counterfactual (drop the `deliver` condition) fails the in-app case | `room_transport_the_schema_admits_a_room_email_only_for_the_runs_emailed_turn` |
| F6 (low) planned r4 cases; record corrections | items 1 (planner half), 2, 4 (requester's reply, roster add) added; item 1 validator half, 3, 4 (continuation), 5, 6 recorded NOT EXERCISED with owner p06; item 7 (deviation 5 citation) corrected | tests `room_transport_the_planner_never_plans_a_room_email_in_app`, `room_api_a_sibling_rooms_thread_or_message_is_never_reached_through_this_room`, `room_transport_a_requesters_email_reply_to_the_answer_is_answered_by_email_again` |
| S1 (optional) | 1 not taken in p05 (an equivalence matrix for `room_email_refusal_on` vs `Channel::participant_access` is owed to p06 with the full gate); 2 taken: a room bounce ends with a cause-specific instruction and no empty "Details:" / "check the desk address" (`notices.rs`), asserted in the Resend test; 3 taken: `update_channel_json` room probe propagates its error with `?`; 4 noted for the p06 API documentation (deviation 3) | — |

Defect found while fixing F6 item 2: none (discussions of a sibling room's thread list empty by the port's contract,
deviation 15). Cross-phase observation for COORDINATION: deviation 14 (multi-`To` mail routes only the first
envelope recipient).

### B2 R2 checks (2026-11-28, scratch DB `openbot_p09p01_mac02{,_test}`, toolchain 1.95.0; migration byte-identical to R1, no reset needed)

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Focused corrections | `-- room_transport_smtp room_transport_resend room_transport_the_planner room_api_a_sibling room_transport_a_requesters_email_reply public_desk_private_agent` | pass | (inline; included in the regression run) |
| Regression families | `-- room_ channel_call help bounce resend smtp channel_reply knowledge_message delivery message_ingress ui_direct adapters::http::routes tenant_fk_small_ display_name public_desk_private_agent notices` | 1515 passed, 1 failed, 16 ignored: `channel_call_response_ask_refused` `DatabaseTimeout` (statement timeout under parallel load); its family `-- channel_call_response_` rerun 3×: 23/23 each | `logs/09R-P05-B2-R2-regression.txt`, `logs/09R-P05-B2-R2-rerun-channel-call-response.txt` |
| Stack budget `room_` | `scripts/stack-budget.sh room_` (2 MiB) | 325 passed, 1 failed, 6 ignored, no overflow; the script classifies the failure as unrelated (`cloudroom_e2e_cut_points_…` `Elapsed` timeout); rerun alone at 2 MiB: pass | `logs/09R-P05-B2-R2-stack-budget{,-rerun}.txt` |
| Counterfactual planner | guard removed in `message_planner.rs` | test FAILS (planned in-app); restored (`diff -q`) | `logs/09R-P05-B2-R2-counterfactual-planner.txt` |
| Counterfactual schema `deliver` | `context.delivery_policy='deliver'` removed from the arm | schema test FAILS at "an in-app run never takes the room email kind"; restored (`diff -q`) | `logs/09R-P05-B2-R2-counterfactual-schema-deliver.txt` |
| Counterfactual schema `role` (F3) | `source.role='human'` replaced by a `principals.kind='person'` join | email-change wait test FAILS (never completes) and schema test FAILS at "the source must be a person's mail"; restored (`diff -q`) | `logs/09R-P05-B2-R2-counterfactual-schema-role.txt` |
| fmt | `cargo fmt --check` | clean | `logs/09R-P05-B2-R2-fmt.txt` |
| clippy | `cargo clippy --offline --lib --tests -- -D warnings` | the 10 pre-existing errors only (none in B2 files) | `logs/09R-P05-B2-R2-clippy.txt` |
| sqlx | `cargo sqlx prepare --check -- --lib` | exit 0 | `logs/09R-P05-B2-R2-sqlx-check.txt` |

## Review 09R-P05-B2-R2 (recheck requested 2026-11-28)

- Artifact digest `8803e9040d07ba488577c415f8bbb5e86298b73982bb5a8bc4fcfe13b950ad8b`, base HEAD `a2884c8d`, exclusions
  as HANDOFF; delta since R1 `2c9f845c…01af1` listed in "Corrections for 09R-P05-B2-R1".
- Manifest `logs/09R-P05-B2-R2.evidence.json` (sha256 `5f8f08c5fe408b7b2509c47347f23bd7f3d7227cbdff8264d6546f3efa0fa722`),
  validated against the digest. Gate 09R-P05-D2 r4 unchanged; coordination r24 unchanged.
- Asked to agree: the NOT EXERCISED entries (SendGrid and the rest) as a recorded deviation from 05B owed to p06.
- Reviewer substitution (2026-11-28): B (Fable 5.2/high, `a89138fa98232f545`) stopped on the Fable usage limit
  (resets 2 Dec 20:00 Europe/Berlin) before starting R2 and saved nothing. The user chose "continue now"; R2 is run
  by a fresh independent reviewer, Opus 5.5 / high, started without conversation history (agent ID recorded in
  HANDOFF). B owns REVIEW/notes/findings as before.

### Corrections for 09R-P05-B2-R2 (2026-11-28; recheck 09R-P05-B2-R3 requested)

| Finding | Disposition |
| --- | --- |
| R2-F1 (low) SMTP quoted history; pane `To` | SMTP quoted-history case added to the SMTP session test (decisive: a fresh unquoted mention in the same reply opens a turn); the pane item recorded NOT EXERCISED with owner p06. SMTP `Mail` helper gains `message` (visible) and `in_reply_to` |
| R2-F2 (low) the F4 test does not depend on the scope | case (c) added: the caller's own email with the key's Message-ID and the same subject/text → 409, nothing stored; counterfactual with the scope check skipped answers 200 |
| R2-S1 | 1 declined (deviation 15 agreed); 2 taken (F1 test asserts the shortened body); 3 taken (asserts the exact DMARC line; comment says why); 4 checked, no change: the R2 manifest's regression command already ends `… display_name public_desk_private_agent notices`, as run (log header and TASK agree); carried unchanged into R3; 5 accepted: deviation 14 goes to COORDINATION with acceptance, and B3 docs say `Cc` until multi-`To` routing is fixed |

Counterfactual logs: `logs/09R-P05-B2-R3-counterfactual-api-scope.txt` (F4 scope skipped → 200),
`logs/09R-P05-B2-R3-counterfactual-smtp-quote.txt` (fresh unquoted mention → 2 turns). A first SMTP counterfactual
that only removed the `> ` kept the opening's exact text, which the ingest strips as history (the C006 cause), so
it opened no turn either; the fresh text is the decisive one.

### B2 R3 checks (2026-11-28; only test files changed since R2: `room_api_e2e_tests.rs`, `room_transport_e2e_tests.rs`, `public_desk_private_agent_smtp_tests.rs`)

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Focused families | `cargo +1.95.0 test --offline --lib -- room_transport_ room_api_ room_turn_ public_desk_private_agent smtp` | 125 passed, 0 failed, 3 ignored | `logs/09R-P05-B2-R3-focused.txt` |
| Counterfactual F4 scope | `room_application_post_author` check skipped in `stored_post_matches` | case (c) answers 200, test FAILS; restored (`diff -q`) | `logs/09R-P05-B2-R3-counterfactual-api-scope.txt` |
| Counterfactual SMTP quote | quoted line replaced by a fresh unquoted `@handle` line | 2 turns, test FAILS; restored (`diff -q`) | `logs/09R-P05-B2-R3-counterfactual-smtp-quote.txt` |
| fmt | `cargo fmt --check` | clean | `logs/09R-P05-B2-R3-fmt.txt` |
| clippy | `cargo clippy --offline --lib --tests -- -D warnings` | the 10 pre-existing errors only | `logs/09R-P05-B2-R3-clippy.txt` |
| Reused from R2 | regression families, stack budget, sqlx, planner and schema counterfactuals | production code unchanged since R2 digest `8803e904…50ad8b` | R2 logs |

## Review 09R-P05-B2-R3 (recheck requested 2026-11-28)

- R2 (substitute reviewer Opus 5.5/high): CHANGES REQUIRED (low), note `09R-P05-B2-R2-N1`, findings R2-F1, R2-F2, R2-S1.
- Artifact digest `671bdbf3df0cf74d2a06883c39c62356a5e556a64f36bfccb8bb04331452bb81`, base HEAD `a2884c8d`, same
  exclusions; delta since R2 `8803e904…50ad8b`: the three test files in "B2 R3 checks".
- Manifest `logs/09R-P05-B2-R3.evidence.json` (sha256 `7f593ee23389c822583595e54c5d4ea9c95c7043a422aebb5864c541a8fe74d0`),
  validated. Coordination r24 unchanged.

## B2 acceptance (2026-11-28)

- **B2 (05B) accepted in phase** at digest `671bdbf3df0cf74d2a06883c39c62356a5e556a64f36bfccb8bb04331452bb81` (root
  recomputed; base HEAD `a2884c8d`, uncommitted; exclusions as HANDOFF). Recheck `09R-P05-B2-R3-N1` **PASS**
  (substitute reviewer Opus 5.5/high; R1 by Fable 5.2/high, R2–R3 by the substitute). All findings R1-F1…F6, R1-S1,
  R2-F1, R2-F2, R2-S1 resolved or closed with recorded dispositions; no acceptance-blocking defect open.
- Manifest `logs/09R-P05-B2-R3.evidence.json` validated against the digest. Affected checks pass except the
  recorded unrelated load timeouts (each passing on rerun) and the 10 pre-existing clippy errors outside B2.
- `room_api.rs` confirmed byte-identical to its pre-counterfactual copy (`cmp`), answering the reviewer's caveat.
- Verification gaps kept open (not claimed): the "Not exercised" list (agreed deviation from 05B, owed to p06 via
  09R-C007 r1 item 2); full suite, `scripts/check.sh`, browsers at p06.
- Coordination r25: C003 items 3 (email half) and 6, C004 item 4 satisfied; C006 r2 and C007 r1 active for p06.
- Next: B3 (05C docs), which must say room mail goes to the room alone (other addresses only via `Cc` are refused)
  per C007 item 1, and note deviation 3 (two concurrent identical API requests may both answer 201).

## B3 (05C documentation) — started 2026-11-28 on B2's accepted artifact `671bdbf3…bb81`

- Requirement (plan `05-ui-transport-and-docs.md` 05C): write `docs/rooms.md` with the conversation example,
  roster/history visibility, reply precedence, agent handoffs, limits and pause semantics; update the transport,
  principal-address, department, workflow authoring/operations and agent tool guides where their contracts now
  distinguish rooms; document scopes and billing with an example of an agent invited from a sibling department;
  update the page-level AGENTS vocabulary rule (done in B1: `src/adapters/http/pages/AGENTS.md`, desk/room wording);
  name only implemented behavior; retain 08's resolved decisions and existing desk/direct behavior.
- Carried in: C007 r1 item 1 (room mail goes to the room alone; another address only reaches the refusal via `Cc`;
  a second `To` address is not routed), API deviation 3 (two concurrent identical requests may both answer 201).
- No architecture gate (documentation only, no new decision costly to unwind).
- Focused checks (plan): local links of every touched doc, actual configuration and limit names (each named
  constant/route/code checked against source), and `python3 scripts/check-integration-docs.py`. Documentation-only:
  no Rust or DB suites (root AGENTS.md).
- Verification approach: a link checker over every touched doc, and a name checker that greps every backticked
  identifier, route and numeric limit in `docs/rooms.md` against `src/`.

### B3 implementation (2026-11-28; review pending)

Changed files (documentation only): new `docs/rooms.md`; `docs/system_addresses.md`, `docs/transport_architecture.md`,
`docs/inter_channel_agent_communication.md`, `docs/departments.md`, `docs/workflow-language-v1.md`,
`docs/agent-authoring.md` (new "Joining a room"), `docs/workflow-operations.md`, `docs/agent-builder-context.md`,
`docs/custom_tools.md`, `README.md`. Facts were gathered from code (fact sheet with file:line, by a read-only
Explore agent; two items it marked unconfirmed were checked or left out: room department context is not claimed,
unverified-account email standing is worded as "authenticate as their account address").

| 05C requirement | Where |
| --- | --- |
| Conversation example | `rooms.md` "A conversation" (plan README's example, with the precedence it exercises) |
| Roster / history visibility | `rooms.md` "Creating a room and its roster", "What a member can read" |
| Reply precedence | `rooms.md` "Addressing" |
| Agent handoffs | `rooms.md` "Agent handoffs" (`recipients: /input/mentions`, bounds, matching) |
| Limits | `rooms.md` "Limits" table (constants with values and outcomes) |
| Pause semantics | `rooms.md` "Pause and resume" |
| Scopes and billing, sibling-department example | `rooms.md` "Scopes, billing and goals"; `departments.md` Memory, Resources, Goals |
| Transport guide | `transport_architecture.md` terminology, glossary, bindings, access, delivery planning, internal addressing, inbound trace; `rooms.md` "Email" (C007 item 1 routing limit stated) |
| Principal-address guide | `system_addresses.md` `_help` sections by kind, directory function name corrected (`writable_address_directory`) |
| Department guide | `departments.md` intro, ownership, grants, where shown, memory, administration row, resources, goals order, archive |
| Workflow authoring / operations | `workflow-language-v1.md` destinations, role resolution; `agent-authoring.md` "Joining a room", scopes; `workflow-operations.md` responses, `message.ask`, channel calls, agent history |
| Agent tool guides | `custom_tools.md`, `agent-builder-context.md` (Room row, Builder creates no rooms), `rooms.md` "Rooms and agent tools", `inter_channel_agent_communication.md` |
| Pages AGENTS vocabulary rule | done in B1 (`src/adapters/http/pages/AGENTS.md`) |
| API deviation 3 | `rooms.md` JSON API ("Two identical requests sent at the same moment may both answer 201") |

### B3 checks (2026-11-28)

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Local links and anchors of all 11 touched docs; every backticked name in `rooms.md` found in `src/`/`migrations/`; 15 constants' values; API and UI routes | `python3 plan/09-rooms/phases/p05/docs/logs/b3-doc-checks.py` | PASS (80 links, 53 names, 15 constants) | `logs/09R-P05-B3-doc-checks.txt` |
| Checker counterfactual | a made-up code in `rooms.md` and a wrong anchor in `custom_tools.md` | FAIL on both, as expected; files restored (`cmp`) | `logs/09R-P05-B3-doc-checks-counterfactual.txt` |
| Existing integration-docs check | `python3 scripts/check-integration-docs.py` | PASS | `logs/09R-P05-B3-integration-docs.txt` |

Not run: Rust/DB suites (documentation only, root AGENTS.md); the full gate is p06. The checker proves names exist,
not that each prose claim is true; behavioural claims rest on the cited code and the B1/B2 tests.

## Review 09R-P05-B3-R1 (requested 2026-11-28)

- Artifact digest `4aeceb3f972de79dc99331647156d6d0c7061496bce2d7e41051766befcca951` (base HEAD `a2884c8d`; B2
  `671bdbf3…bb81`; documentation-only delta). Manifest `logs/09R-P05-B3-R1.evidence.json` (`6cbcdb9e…a70d`),
  validated. Reviewer B' (Opus 5.5/high, Fable rate-limited). Coordination r25.
- Result (B'): CHANGES REQUIRED (low), F1–F4 plus optional S1. Each finding was checked against the code before editing.

### Corrections for 09R-P05-B3-R1 (2026-11-28)

| ID | Code checked | Correction |
| --- | --- | --- |
| F1 | `TurnRow::claimed` (`persistence/workflow/room_turns.rs`) marks the answering message's matched turn `WaitAnswered`; `RoomTurns::process` settles it `room.wait_answered` with no run | `rooms.md` tools table and `workflow-operations.md` `message.ask`: the answer resumes the waiting turn; the turn the answering message would have opened is settled `room.wait_answered` with no run |
| F2 | `thread_readers_on` (`knowledge.rs`) = thread participants UNION room person members | `rooms.md` "What a member can read": the reply is stored at the run's content level, capped by the lowest of those readers; an email-opened turn's reply is also an external conversation entry, emailed |
| F3 | DB: `room_members_limit` (64/8), `room_message_addressees_position` (0–15), `room_turns_pending` (64); lease, API bounds, 64 candidates are Rust/HTTP only | `rooms.md` Configuration names which limits the database also enforces |
| F4 | `prepare_channels` (`ingest/routing.rs`) refuses only when more than one *authorized* candidate exists | `rooms.md` Email: refused only with another address the sender may write to; otherwise the room takes it; SMTP 550 vs webhook bounce. `transport_architecture.md` inbound step 4 likewise |
| S1 | deadline test `room_discussion_limits_deadline_sweep_…` cancels open turns; `room_email_refusal_on` exempts `is_owner`; `RoomApiPost::check_bounds` requires 1–128 `is_ascii_graphic` bytes | all three applied in `rooms.md` |

### B3 R2 checks (2026-11-28)

| Check | Result | Log |
| --- | --- | --- |
| `python3 plan/09-rooms/phases/p05/docs/logs/b3-doc-checks.py` | PASS (11 docs, 81 links, 53 names, 15 constants) | `logs/09R-P05-B3-R2-doc-checks.txt` |
| `python3 scripts/check-integration-docs.py` | PASS | `logs/09R-P05-B3-R2-integration-docs.txt` |

Checker unchanged since R1, so its counterfactual stands. Not run: the Rust and DB suites (this batch changes only docs); the full gate runs at p06.

## Review 09R-P05-B3-R2 (requested 2026-11-28)

- Artifact digest `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2` (base HEAD `a2884c8d`). Manifest
  `logs/09R-P05-B3-R2.evidence.json` (`e43bcdb7…1737`), validated. Delta from R1: `docs/rooms.md`,
  `docs/workflow-operations.md`, `docs/transport_architecture.md`. Coordination r25.
- Result (B'): **PASS** `09R-P05-B3-R2-N1`, no new findings; F1–F4 fixed, S1 closed. Reviewer reran both doc checks (`logs/b3-r2-reviewer-doc-checks.txt`).

## B3 and p05 acceptance (2026-11-28)

- Root recomputed digest `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2` with the recorded exclusions: matches the PASS. Manifest validated. Coordination
  r25 unchanged during review; applicable notices satisfied (C003 r3, C004 r1, C005 r1 item 1) or owned by p06 (C005
  items 2–4, C006 r2, C007 r1).
- **B3 accepted in phase; p05 accepted in phase** at `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2`. Uncommitted (user: commit at plan completion), not
  integrated. Unverified for p05 and owed to p06: full DB suite, `scripts/check.sh`, browsers in the full gate.
