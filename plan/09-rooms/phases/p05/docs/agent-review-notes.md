# 09R-P05 agent review notes

Reviewer B notes for phase p05 (plan 09 rooms, "room UI, transport and documentation"), workflow
`implement-opus-reviewed-2_4`. Findings: `agent-review-findings.md`. Round index: `REVIEW.md`.

## 09R-P05-D1-R1-N1 — architecture gate 09R-P05-D1 r1 (B1 = 05A lists, settings and conversation)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; independent of author A (root session). No agents spawned. No project file edited;
  I created the p05 review records and one reviewer log.
- **Decision:** `logs/09R-P05-D1-r1-decision-text.md`, sha256
  `c3a8d44a42b97b6d1179fd776ff10b5a034eb6c452ac42185895f53360a2aad6` at the start and before replying. Branch
  `plan08_ph1`, HEAD `a2884c8d`, tree digest `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58` at
  both points (p04 accepted; no p05 code). The author added `logs/investigation-transport.md` during the round; it
  is outside the digest and outside this gate.
- **Coordination:** revision 23, sha256 `8669c198…9ead` at both points (p05 logs pin r22 only). Notices read:
  09R-C003 r3 items 3 and 6, 09R-C004 r1, 09R-C005 r1 item 1. Proposed dispositions in TASK "Gate 09R-P05-D1" are
  sound as allocations (composer half → D1.5; email half, item 6 and C004 item 4 → B2; C004 items 1–3 → D1.3/D1.6;
  C005 item 1 → D1.7), with one correction to carry in the C003 response: the parenthesis about CRLF (F1).
- **Inputs read:** requirement 05A items 1–5 and focused checks (`plan/09-rooms/05-ui-transport-and-docs.md`); README
  design 1–9; plan 03 item 4; AGENTS.md; `src/adapters/http/pages/AGENTS.md`; decision r1 in full; TASK gate section;
  `logs/investigation-ui.md` in full. Code read for the challenges: `use_cases/thread/inbox.rs` and every `.desk()`
  caller; channel list use cases and their route consumers; `message_view.rs`, `thread/views.rs`, `thread/reads.rs`;
  `thread_activity` (domain, application, persistence, page); `routes/ui.rs` stream and send handlers;
  `routes/live_updates.rs`; `infra/events.rs`; the notify functions and triggers in the migration; `room_turns`,
  `room_threads`, `workflow_runs`, `workflow_waits`, `workflow_decisions` definitions; `room_addressing.rs`
  (domain and persistence); `use_cases/channel.rs` room use cases; `persistence/workflow/room_turns.rs`
  `room_discussions`; `desk_wording_tests.rs`; `scripts/check.sh`, `check-support.sh`,
  `scripts/tests/session-revocation-browser.mjs`, `team-autocomplete-browser.mjs`; the page script's event
  delegation.
- **Executed:** one probe, outside the project tree, with the repository's htmx build and Playwright
  (`logs/d1-r1-reviewer-newline-probe.txt`): an htmx urlencoded post sends a textarea line break as LF; htmx
  multipart and a native form post send CRLF. Catalog read of `workflow_runs.waiting_reason` on the scratch
  database (earlier in the round). No Rust test was run: there is no p05 code.
- **Inspected only:** everything else, including the ordering of the delegated `submit` listener against htmx, the
  SSE extension's retry on a closed source, and the run-chip fragments on restricted messages.
- **By challenge:**
  - (a) One `ReadableInbox::Desk` variant for both kinds is sound for reads: thread targets, scopes and streams are
    kind-neutral, and the three affordances the decision hides are the three `.desk()` page callers that matter.
    What is missing is the list of other consumers and shared wording → `09R-P05-D1-R1-F3`.
  - (b) Batching `room` per page is sound and bounded by the history limit; keeping roster facts on a restricted
    message is a defensible rule and is stated. The state mapping is not buildable as written: no stored value
    means "input", five waiting reasons are unassigned, the review link has no id or audience →
    `09R-P05-D1-R1-F2`.
  - (c) Reusing `thread_activity` is sound: both tables carry company, room and thread, the payload shape parses as
    the existing scope, the stream is per viewer and re-checks access before each yield, and `OF state` keeps lease
    updates from firing. No bound and no end-to-end check → `09R-P05-D1-R1-F4`.
  - (d) The server contract is right. The client rule is wrong about line breaks on the path the composer uses →
    `09R-P05-D1-R1-F1` (medium, with the probe). Directory bounds and authorization are adequate (readable room
    only, roster of at most 64, 20 per page) → small points in `-S1`.
  - (e) `room_ui_`, `room_routes_`, the browser file and its registration, and the wording families are named and
    cover keyboard selection, edits and focus. Gaps: the offsets check must use the transmitted request (F1); the
    engine-produced wait states (F2); wording scope (F3); live updates (F4); bounded-history notices (F5); live
    revocation (F6).
- **Coverage:** D1.1–D1.7, failure modes, affected contracts and the verification plan, against 05A items 1–5 and its
  focused checks.
- **Not verified:** Firefox and WebKit behaviour for the line-break probe (Chromium only; the cause is htmx reading
  `FormData`, which is the specified behaviour in all three); the simulator and schedule paths' behaviour on a room
  (listed in F3 as unstated, not shown broken); whether a room turn's review wait sits on the root run or a child
  run.
- **Outcome:** CHANGES REQUIRED (medium). `-F1`, `-F2` medium; `-F3` to `-F7` low; `-S1` optional.
- **Process feedback:** the request's five challenge points matched where the decision was thin. The investigation
  map was accurate and saved time; two of its "missing" entries (`set_room_agent_actor` route, composer inputs on
  `thread_composer`) did not make it into the decision, which suggests diffing the map's "missing" list against the
  decision items before pinning.

## 09R-P05-D1-R2-N1 — gate recheck 09R-P05-D1 r2 (B1 = 05A)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D1-R1-N1`, no agents spawned. No project file edited; I wrote
  the p05 review records and one reviewer log.
- **Decision:** `logs/09R-P05-D1-r2-decision-text.md`, sha256
  `fb82335d05565984366696ce626a0cdbb6dfb2ed204bfd298cca6c8af263033f` at the start and before replying; r1
  `c3a8d44a…aad6` unchanged. Branch `plan08_ph1`, HEAD `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58` at both points.
- **Coordination:** revision 23, sha256 `8669c198…9ead` at both points; named in the r2 header. The C003 item 3
  response text in D1.6 is accurate.
- **Read:** r2 in full (336 lines), against r1 and the R1 findings. Code and schema checked for what r2 newly names:
  `workflow_channel_questions`, `workflow_decisions` (`wait_id`, `submitted_at`), `workflow_decision_reviewers` and
  its use as the submit authority (`decisions.rs:700`), `agent_history_exchanges.frozen_preparation` and how
  `omitted_eligible` is computed, `MAX_THREAD_RUN_LINKS`, `room_discussions` columns, the vendored SSE extension's
  `sse-close` handling, `readable_inbox` error kinds, every writer of a turn reason (`room_turns` application and
  persistence, `message_admission::classify`, the refusal code functions), every caller of the channel list use
  cases against the D1.1 inventory, `delete_channel`, plan 03 item 2 on schedule bindings.
- **Executed:** one browser probe outside the project tree with the vendored `htmx-2.0.4.min.js` and
  `htmx-ext-sse-2.2.3.js` (`logs/d1-r2-reviewer-browser-probe.txt`): (1) an `htmx:configRequest` listener that writes
  `parameters.mentions` from `parameters.text_body` posts a span that slices to `@zoë` in the posted body, after a
  multi-byte character and a line break; (2) with `sse-close="access"` the final event's out-of-band fragment is
  swapped and the extension connects once in four seconds, against twice without the attribute. No Rust test: there
  is no p05 code.
- **By finding:**
  - `09R-P05-D1-R1-F1` resolved in the decision (D1.6), mechanism confirmed by the probe.
  - `-F2` resolved for the state table, the input fact, the review link and the fixtures; the reason table is not
    total → `09R-P05-D1-R2-F1`.
  - `-F3` resolved; the inventory matches every list caller. One residue in `-R2-S1` item 4.
  - `-F4` resolved (bounds, digest, one render function, `WHEN`, `notify_room_activity`, `room_stream_`).
  - `-F5` resolved as to coverage; the per-turn copy misnames the unit → `09R-P05-D1-R2-F3`.
  - `-F6` resolved, mechanism confirmed by the probe; when the event is sent → `09R-P05-D1-R2-F2`.
  - `-F7` resolved. `-S1` items 1–6 adopted; S1.6 becomes a fix with a test, which also changes desk threads.
- **New in r2, challenged:** the per-part digest (sound: per connection, at most 52 digests, correct on reconnect
  because a new connection sends all parts); the `access` event (F2); `history_omitted` (F3); the reviewer-only link
  (matches the submit authority; administrators who are not reviewers get a plain chip, which is the narrower
  choice); schedules refuse a room (supported by plan 03 item 2); `enabled` as a room setting (accepted by
  `check_room_settings`).
- **Not verified:** whether a room turn's review wait sits on the turn's run or on a child (no fixture exists; S1
  item 1); Firefox and WebKit for either probe; the simulate and schedule routes' present behaviour on a room.
- **Outcome:** CHANGES REQUIRED (low). `-R2-F1`, `-R2-F2`, `-R2-F3` low, each a short change to the text and one
  check; `-R2-S1` optional. Nothing from R1 remains open beyond these.
- **Process feedback:** the `[F#]` tags and the clause map made the delta quick to check. Two of the three new
  findings come from text written to answer R1 without reading the producer (reason writers, the count's unit);
  a one-line "source read" note beside each new stored fact would have caught both.

## 09R-P05-D1-R3-N1 — gate recheck 09R-P05-D1 r3 (B1 = 05A)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D1-R2-N1`, no agents spawned. No project file edited; I wrote
  the p05 review records only.
- **Decision:** `logs/09R-P05-D1-r3-decision-text.md`, sha256
  `2a725a19b50ec5460520cf059eb86baf4d28c5629c8f8fd5ba39dfd7520f17b2` at the start and before replying; r2
  `fb82335d…033f` and r1 `c3a8d44a…aad6` unchanged. Branch `plan08_ph1`, HEAD `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58` at both points. Coordination revision 23,
  sha256 `8669c198…9ead`.
- **Delta read:** the whole `diff` of r2 against r3 (16 hunks); every hunk carries an `[R2-…]` tag or is the header.
  Nothing else changed.
- **Checked against the tree (inspected; nothing executed this round):** every literal that reaches
  `room_turns.reason` or `room_discussions.stop_reason` in the migration and non-test `src/`, by form, against the
  r3 scan patterns; the code functions r3 names (`ResourceOutsideUnit::code`, `BudgetExhausted`, `RoleRefusalKind`,
  `KNOWLEDGE_TRIGGER_ABOVE_CEILING`); plan 01 items 2 and 5 and p01 TASK on deletion, `delete_channel`, the room
  deletion tests; `ui_stream_tests.rs` `expect_closed` and the direct revocation family against the shared `access`
  event.
- **By finding:**
  - `09R-P05-D1-R2-F1`: rows, fallback and role set resolved; all 37 codes have text. The scan is narrower than r2's
    and than its own claim → `09R-P05-D1-R3-F2`.
  - `-R2-F2` resolved. `-R2-F3` resolved.
  - `-R2-S1` items 1–3 adopted as asked. Item 4 was answered by refusing `DELETE` for a room, against p01 →
    `09R-P05-D1-R3-F1`.
- **Outcome:** CHANGES REQUIRED (low). `-R3-F1` and `-R3-F2` low, each one cell or one paragraph of the text;
  `-R3-S1` optional. Everything else in r3 stands as read in R2.
- **Process feedback:** R3-F1 came from my own optional item being answered with a new rule; an optional item that
  needs a product choice is better returned as "undecided, left as is" than decided inside a recheck. For round 4,
  a diff limited to the inventory cell, D1.2's route table, the coverage paragraph and the verification lines will
  be enough to close.

## 09R-P05-D1-R4-N1 — gate recheck 09R-P05-D1 r4 (B1 = 05A)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D1-R3-N1`, no agents spawned. No project file edited; I wrote
  the p05 review records only.
- **Decision:** `logs/09R-P05-D1-r4-decision-text.md`, sha256
  `daf5628fd4100dda62184bcd715fe9e5504bf9d947d3d8db65860bf2a737588d` at the start and before replying; r3
  `2a725a19…17b2` unchanged. Branch `plan08_ph1`, HEAD `a2884c8d`, tree digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58` at both points. Coordination revision 23,
  sha256 `8669c198…9ead`.
- **Delta read:** the whole `diff` of r3 against r4 (10 hunks); every hunk carries an `[R3-…]` tag or is the header.
- **Checked against the tree (inspected; nothing executed this round):** `delete_channel` and the persistence
  delete's refusals; the existing delete confirms; every room code literal in non-test `src/` and the migration
  against the two parts of the coverage test (each of the 23 is found by at least one part; no stray whole-value
  `room.*` literal in non-test `src/`); the two named counterfactuals.
- **By finding:** `09R-P05-D1-R3-F1` resolved; `-R3-F2` resolved; `-R3-S1` items 1–3 adopted.
- **State of the gate:** all findings of R1 (`F1`–`F7`, `S1`), R2 (`F1`–`F3`, `S1`) and R3 (`F1`, `F2`, `S1`) are
  resolved or closed at decision level; implementation is pending for all of them. Executed evidence behind the
  decision: the line-break probe (R1), the `configRequest` and `sse-close` probe (R2).
- **Carried to the B1 review (not verified at the gate):** where a room turn's review wait sits (the fixture B1
  builds; a child-run result reopens the gate per D1.4); Firefox and WebKit for the composer; the simulate and
  schedule routes' behaviour on a room; the counterfactuals for the coverage test, to be recorded in TASK.
- **Outcome:** PASS for r4. `09R-P05-D1-R4-S1` optional (delete confirm copy; two refinements of the coverage test).
- **Process feedback:** four rounds; rounds 2–4 were each one or two short items, and two of them (R2-F3, R3-F1)
  came from answers written without reading the producer or the earlier phase's accepted contract. Tagged diffs kept
  each recheck small.

## 09R-P05-B1-R1-N1 — batch review of p05 B1 (05A room lists, settings and conversation)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the gate rounds `09R-P05-D1-R1`…`R4`, no agents spawned. No project
  file edited; I wrote the p05 review records and reviewer logs only.
- **Artifact:** branch `plan08_ph1`, base HEAD `a2884c8d`, frozen digest
  `a1b0434e3d56da2755eeb74bac9d8dede4ea43b3a578e4a5a5757f3f6c3f9da8` at the start, after my checks and before
  replying (snapshot command as assigned). Review base: p04 accepted `727dabd7…5c58`. Gate decision r4, sha256
  `daf5628f…588d`. Coordination revision 23, sha256 `8669c198…9ead`, at both points.
- **Requirements read from the originals:** `plan/09-rooms/05-ui-transport-and-docs.md` 05A items 1–5 and focused
  checks; decision r4 in full, including its verification plan; root `AGENTS.md`; `src/adapters/http/AGENTS.md`,
  `src/adapters/http/pages/AGENTS.md`, `src/adapters/persistence/AGENTS.md` (the rules that apply);
  COORDINATION r23 notices 09R-C003 r3 item 3, 09R-C004 r1 items 1–3, 09R-C005 r1 item 1; 02B item 2 for reply
  linkage. A's TASK "B1 implementation" was read as claims.
- **Executed by me on the frozen digest:**
  - `cargo +1.95.0 test --locked --offline --lib -- room_ui_ room_routes_ room_stream_ room_timeline room_reason
    room_turn_ room_http`: 69 passed, 0 failed, 1 ignored (`logs/b1-r1-reviewer-focused-run.txt`).
  - A's family command plus `thread_activity`, with `--locked`: 1104 passed, 0 failed, 16 ignored, 419 s
    (`logs/b1-r1-reviewer-families-run.txt`). Reproduces A's 1103 (`09R-P05-B1-focused-R2.txt`), which predates the
    clippy edits.
  - `dump_room_browser_fixtures` then `node --test scripts/tests/room-composer-browser.mjs`: producer ok, 1 pass,
    Chromium (`logs/b1-r1-reviewer-browser-run.txt`; its two "exit=" lines are blank because zsh has no
    `PIPESTATUS`, the result lines stand).
  - A browser probe of late and out-of-order directory answers on those fixtures
    (`logs/b1-r1-reviewer-picker-probe.txt`): the source of `09R-P05-B1-R1-F1`.
  - `cargo +1.95.0 fmt --check` exit 0; `cargo +1.95.0 sqlx prepare --check -- --lib` exit 0
    (`logs/b1-r1-reviewer-fmt-sqlx.txt`).
  - `check-evidence.py … --expect-artifact a1b0434e…9da8`: manifest valid (7 PASS, 4 FAIL retained, 1 NOT
    EXERCISED). The ten clippy errors of `09R-P05-B1-clippy-R2.txt` are in nine files with an empty
    `git diff HEAD` (the set p03 and p04 recorded).
- **Inspected (read in full unless a range is given):** `entities/room_timeline.rs`; `persistence/room_timeline.rs`;
  `routes/ui_rooms.rs`; `routes/ui_room_stream.rs`; `routes/ui.rs` (stream handler, `refused_room_state`);
  `use_cases/thread/reads.rs:1-420`; `use_cases/channel.rs` room functions and `address_shape`;
  `pages/room_composer.rs` with its script; `pages/room_timeline.rs`; `pages/room_settings.rs`;
  `pages/mailbox.rs` thread pane and kind wording; `pages/mailbox/inbox.rs`; `pages/channels.rs` row actions;
  `persistence/thread_activity.rs` (attribution projection and its unit test); the `notify_room_activity` triggers;
  `routes/channel.rs` `desk_only` and every call site, `ui_channels.rs`, `ui_schedules.rs`,
  `persistence/workflow/schedules.rs`, `ui_local_agents.rs`, `ui_companies.rs`; department page lists and archive
  copy; the CI, `check.sh` and `check-support.sh` registrations; the tests `room_ui_e2e_tests.rs`,
  `room_routes_e2e_tests.rs`, `room_stream_e2e_tests.rs`, `room_reason_coverage_tests.rs`,
  `room_http_e2e_tests.rs` (site and producer), `room_budget_history_e2e_tests.rs:100-180`,
  `scripts/tests/room-composer-browser.mjs`; A's logs and manifest.
- **Coverage by 05A clause (criterion → assertion I followed):**
  - 1 lists: sidebar groups, `/ui/rooms` grouping and unit/goal filter, configuration-only row for a manager who
    cannot read, desk list excludes rooms, D1.1 refusals through the router (edit, simulate GET, PUT,
    `/ui/channels/{room}`, local agents) — PASS. Schedule save: use-case level and the persistence guard — PASS;
    not requested through the schedule route. `POST …/simulate/events` and `/simulate/thread` share
    `simulation_scope` with the tested GET — inspected.
  - 2 creation and settings: form copy, roster, readiness, actor, read-only unit, archive badge, deletion by both
    routes with the `room_deleted` audit — PASS. Refusal banners: invalid address, run-as, archived unit asserted;
    `RoomStepUnsupported`, `ResourceOutsideUnit`, roster bounds NOT EXERCISED (recorded by A, same code path).
    Banner text defect: `-F5`. Cross-company attempt: NOT EXERCISED, `-F4`.
  - 3 composer: picker, keyboard, focus, accessible names, spans across edits, UTF-8 offsets of the sent text (LF),
    reply target, refused send, removed viewer — PASS in Chromium with five recorded counterfactuals
    (`09R-P05-B1-browser-R1.txt`); the same body accepted by the route test — PASS. Late answers and paging: FAIL,
    `-F1`. Firefox and WebKit: NOT EXERCISED (not installed; the offsets rest on `textarea.value`, which the HTML
    standard gives with LF in every browser).
  - 4 timeline: authors, a person's reply linkage in and out of the window, addressees with a removed member,
    engine-produced Working, Replied, No reply, Waiting for input, Awaiting review (link for the listed reviewer
    only), refused, budget refusal, cancelled by pause; every mapping row and the by-state fallback (unit); reason
    coverage with seven in-test counterfactuals; history note from a run that dropped history, and none elsewhere;
    page-window notice; discussions panel and its notice; G6 — PASS. Agent reply linkage: absent, `-F6`. Review
    link and run attribution on a restricted message: unit tests only (recorded by A; no engine fixture reaches it).
  - 4 live updates: production listener; connect sends every part; a quiet wake sends none; replied chip; pause
    banner; removal → one `access` event, close, reconnect not found; desk and direct wording — PASS. The
    non-refusal branch: NOT EXERCISED, `-F2`.
  - 5 pause and resume through the routes, authorization, banner copy; vocabulary regions; archive copy — PASS.
    "A room message cannot settle a review": NOT EXERCISED, `-F3`.
- **Carried items from R4:** the review wait sits on the turn's own run (the engine fixture shows
  `awaiting_review` with the decision joined on the turn's run; no child run), so the gate is not reopened.
  Firefox/WebKit not exercised. Simulate and schedule refusals as above. Counterfactuals: seven inside the coverage
  test, five browser mutations in A's log; I did not repeat them.
- **Not verified:** the whole database suite, `scripts/check.sh`, the stack budget on the frozen digest (A's run is
  older than the last edits), each `room_turns` / `room_discussions` trigger in isolation (`-S1` item 2), and the
  items marked NOT EXERCISED above.
- **Outcome:** CHANGES REQUIRED (low). Actionable: `09R-P05-B1-R1-F1`…`F7`. Optional: `09R-P05-B1-R1-S1`.
- **Process feedback:** the mapping table made the assertions quick to follow. Three of the seven findings are
  assertions the gate promised that have no test behind them (F2, F3) or a repository test rule the plan did not
  restate (F4); a mapping row per promised assertion would have shown them before freeze. Evidence files should
  be re-run, or marked, when the tree changes after them.

## 09R-P05-B1-R2-N1 — recheck of p05 B1 (05A) after the R1 corrections

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-B1-R1-N1`, no agents spawned. No project file edited; I
  wrote the p05 review records and reviewer logs only. The round was interrupted once by a usage limit and resumed
  on the same artifact (identity rechecked on resuming).
- **Artifact:** branch `plan08_ph1`, base HEAD `a2884c8d`, frozen digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` at the start, on resuming and before replying.
  Coordination revision 23, sha256 `8669c198…9ead`, unchanged. Gate decision r4 unchanged (`daf5628f…588d`).
- **Read:** TASK "Review 09R-P05-B1-R1 result and corrections" and the updated deviations list, as claims; the
  corrected code and tests for each finding (below); A's R2 logs and manifest
  (`logs/09R-P05-B1-R2.evidence.json`: valid, 8 PASS, 3 FAIL retained, 1 NOT EXERCISED).
- **Executed by me on this digest:**
  - `cargo +1.95.0 test --locked --offline --lib -- room_ui_ room_routes_ room_stream_ room_timeline room_reason
    room_http room_dropped use_cases::channel ui_channels desk_wording_`: 51 passed, 0 failed
    (`logs/b1-r2-reviewer-focused-run.txt`); every test added or changed for F2–F7 and S1 is in it.
  - A's family command plus `thread_activity`, with `--locked`: 1108 passed, 0 failed, 16 ignored, 405 s
    (`logs/b1-r2-reviewer-families-run.txt`); the two filters A added at R2, `provisioning onboarding`: 81 passed,
    0 failed, 1 ignored (`logs/b1-r2-reviewer-provisioning-run.txt`). Together they reproduce A's 1175
    (`09R-P05-B1-R2-focused.txt`).
  - `dump_room_browser_fixtures`, then `node --test scripts/tests/room-composer-browser.mjs`: producer ok, 1 pass,
    Chromium; then my R1 picker probe on the new fixtures: the late answer is ignored, Escape during a pending
    lookup stays closed and one Enter sends, a finished token makes no directory request
    (`logs/b1-r2-reviewer-browser-run.txt`).
  - `tenant_fk room_retirement room_reply schema_`: 142 passed, 0 failed; `cargo +1.95.0 fmt --check` exit 0;
    `cargo +1.95.0 sqlx prepare --check -- --lib` exit 0 (`logs/b1-r2-reviewer-schema-fmt-sqlx.txt`).
- **By finding (all resolved; details in each finding's resolution history):**
  - `09R-P05-B1-R1-F1` picker: `room_composer.rs` `lookup`, `cancelLookup`, `stillAsked`, `fetchPage`, `loadMore`,
    `move`, the Escape, scroll and focus handlers read in full; browser stage and its four new counterfactuals.
  - `-F2` stream: the new stream test reaches the classifier (A's counterfactual fails it at `expect_closed`); unit
    test over the error kinds.
  - `-F3` review: the approval posts leave the decision open, nothing published, chip and link unchanged.
  - `-F4` cross-company: all nine new routes under both company ids, plus A's thread under B's room; unchanged state.
  - `-F5` refusal text: worded by kind where built; `room_words` removed; the two quoting messages asserted with
    `desk` in the typed address; no test left asserting the old copy.
  - `-F6` reply linkage: built (`responds_to_message_id`, display only); asserted on an engine reply with no
    addressee and no extra turn; both writers of the table use column lists; FK shaped as its sibling.
  - `-F7` reads: one count read for the list; the discussions limit is in SQL and the panel asks for 21.
  - `-S1`: items 4–7 adopted and checked; items 1–3 declined with reasons I accept as optional.
- **New in R2, challenged:** the picker rewrite (one small leftover, `-R2-S1` item 3); the schema change (writers
  swept, sibling FK test read, `tenant_fk` family run); the shared desk copy changed by F5 (families run); the
  `room_discussions` signature (callers and doubles compile, families run).
- **Coverage after R2:** every 05A clause has a followed assertion, as listed in `09R-P05-B1-R1-N1`, with these
  changes: late answers and paging PASS; the non-refusal stream branch PASS; "a room message cannot settle a
  review" PASS; cross-company attempts PASS; agent reply linkage PASS; delete refusal for a room in use PASS.
  Still NOT EXERCISED: Firefox and WebKit; the settings banners for `RoomStepUnsupported`, `ResourceOutsideUnit`
  and roster bounds; the review link and run attribution on a restricted message beyond unit tests; each
  `room_turns` / `room_discussions` trigger in isolation.
- **Not verified:** the whole database suite and `scripts/check.sh` (p06). The stack budget for `room_` on this
  digest is a recorded FAIL (one engine-progress timeout in the 09R-C005 item 3 test under host load; it passes
  alone at 2 MiB; no overflow) and I did not re-run it. Clippy shows the same ten sites as R1, in files unchanged
  from HEAD. A's duplicate-post observation is unexplained (`-R2-S1` item 1).
- **Outcome:** PASS for digest `76338968…a627b`. No actionable finding. Optional: `09R-P05-B1-R2-S1` (item 1 needs
  an owner before the final gate).
- **Process feedback:** one correction round closed seven findings, each with a test and, where it mattered, a
  recorded counterfactual. Reporting the duplicate-post observation instead of working around it silently was the
  right call; it should become a coordination item rather than a line in TASK.

## 09R-P05-D2-R1-N1 — gate review 09R-P05-D2 r1 (B2 = 05B existing transports and API)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; no agents spawned. No project file edited; I wrote the p05 review records only.
  The round spanned a context continuation; identity was rechecked on resuming and before replying.
- **Decision:** `logs/09R-P05-D2-r1-decision-text.md`, sha256
  `35acc757ef783063cea3ae7e1511ffd4ba17744d01ede9e988072001ec96fb77`, at the start, on resuming and before replying.
  Branch `plan08_ph1`, HEAD `a2884c8d`; worktree digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` (B1 accepted; no B2 code). Coordination
  revision 24, sha256 `e368e1b9…67b2`.
- **Read:** `plan/09-rooms/05-ui-transport-and-docs.md` 05B (clauses 1–4 and the focused checks);
  `logs/investigation-transport.md`; COORDINATION r24 (09R-C003 r3 items 2, 3, 6; 09R-C004 r1 item 4; 09R-C006 r1);
  TASK "B2 (05B) — user decisions" and "Gate 09R-P05-D2" as claims; root `AGENTS.md`, `src/AGENTS.md`,
  `src/adapters/http/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/smtp/AGENTS.md`, the headings and lock
  text of `src/adapters/persistence/AGENTS.md`.
- **Executed:** nothing; no B2 code exists. Hashes, digest and `git` identity only.
- **Inspected (code at the cited spans and their callers):** inbound: `ingest/routing.rs` (`resolve_addresses`,
  `authorize_channel`, `prepare_channels`, `prepare_channel`, `authorize_thread_injection`, `direct_parent`),
  `ingest/policy.rs` (`IngestRejection`, `bounce`), `ingest/canonical.rs` (`canonical_email_headers`),
  `ingest/commit.rs`, `thread/notices.rs` (bounce dispatch, `BounceInfo`, `bounce_cause`, directory and `_help`
  bodies), `smtp/server.rs` (`for_ingest`), `resend_api/inbound.rs`, `routes/webhooks/sendgrid.rs`,
  `domain/entities/channel.rs` (`participant_access`), `persistence/thread/inbound.rs` (`commit_as_on`,
  `recognise_redelivery`), `persistence/thread/message.rs` (`canonical_message_hash`, `store_email_correlated`).
  Outbound: `persistence/workflow/message.rs` (`message_routes`, `send_target_on`, `reply_target_on`,
  `final_reply_route_on`, `address_route_on`), `application/workflow/message_planner.rs`,
  `workflow/knowledge_message.sql`, `knowledge_release.rs`, `channel_reply_publish_authority.rs`,
  `channel_reply_completion.rs`, `channel_reply_delivery.rs`, `message_receipts.rs`
  (`workflow_delivery_admission_on`), `channel_questions.rs` (`delivery_refusal_on`), `channel_question_replies.rs`,
  `reply_waits.rs`, `room_reply.rs` (`continue_on`), `delivery/queue.rs` (`begin_part`), `persistence/room.rs`
  (roster removal), the `room_members` delete trigger, `workflow/management.rs` and `association.rs` (row locks),
  `protocols/email/egress.rs`, `smtp/transport.rs`, `resend_api/transport.rs`. Other: `routes/ui.rs` (delivery
  flag), `routes/channel.rs` (JSON routes, `update_channel_json`), `use_cases/channel.rs` (`check_room_settings`),
  `application/workflow/channel_call.rs` (`decide_target`), `workflow/channel_call_target.rs` (`desk_state_on`),
  `Cargo.toml`, `Cargo.lock`.
- **By challenge:**
  - Completeness against 05B and coordination: clause map checked line by line. Gaps: outbound paths other than
    the reply (F3); 05B.3 negatives and several focused-check words without a case (F8). C003 item 3 email half:
    the mechanism is sound by reading (question message id mapped under the room binding at planning;
    `direct_parent` → intent `reply_to`; `channel_question_replies::deliver_on` matches on question message,
    thread and respondent); item 6 decided, with a wrong "today's bounce" (F5). C004 item 4: covered for final
    replies and questions, not for tool-call replies (F2). C006 not addressed (F6).
  - Authorization and standing: roster standing through `participant_access` is sound for a room, whose members
    read every thread; no thread-party fallback, so a removed member is refused at the verdict. Cross-company and
    non-member 404 are planned on every API route. Open: `RoomNotAlone` can disclose a room to a non-member
    depending on where it is decided; the owner off the roster; relays (F5). Forged From has only a display-name
    case (F8).
  - Idempotency: key namespace (company, room, caller, key) is right and authority precedes the lookup. The 409
    comparison, the order against preflight checks, the competing case and a negative that isolates the key are
    open (F6).
  - Outbound correlation: Message-ID mapping under the room binding follows the desk path
    (`store_email_correlated`). The route itself is the problem: live recipient state in a frozen, compared route
    (F1); product posts match condition 2 (F4); From name construction (F7).
  - Delivery recheck and locking: `FOR KEY SHARE` does serialize against the roster `DELETE`. The check misses
    tool-call replies, its lock position can invert against the room row lock, and "sent before removal"
    overstates (F2).
  - Mixed To/Cc and `TooManyAddressees` across transports: SMTP 550 follows the SMTP guide; Resend and SendGrid
    reach `handle_bounce_dispatch`, which queues durably. The bounce text has no carrier and the SendGrid check is
    not decisive (F5, F8).
  - `channel.call`: `decide_target` filters on `writable` first, so a refusal placed after it leaks nothing; span
    and behaviour as described. `message.send` to a room channel and quiet: unchanged paths, cases planned.
- **Coverage:** every decision D2.1–D2.6, the failure modes, affected contracts and verification plan were read
  against the code named above.
- **Not verified:** nothing was run. `_help` entry selection (`routing.rs:840-952`) was not re-read beyond the
  formatter. The `user`-destination path from a room run (F3) and the lock inversion (F2) are conclusions from
  reading, not reproductions. Whether a room binding grants `message.send` in practice was not checked.
- **Outcome:** CHANGES REQUIRED (medium). Actionable: `09R-P05-D2-R1-F1` (medium), `-F2` (medium), `-F3` (medium),
  `-F4` (low), `-F5` (low), `-F6` (low), `-F7` (low), `-F8` (low). Optional: `-S1`. No PASS for r1.
- **Process feedback:** the decision cites spans accurately and its clause map made the completeness check quick.
  The gaps came from callers and siblings of the functions it changes (the route comparison, the third reply
  publication, the user destination), which a "who else reads or produces this" pass per changed function would
  have found.

## 09R-P05-D2-R2-N1 — gate recheck 09R-P05-D2 r2 (B2 = 05B existing transports and API)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D2-R1-N1`, no agents spawned. No project file edited; I
  wrote the p05 review records only.
- **Decision:** `logs/09R-P05-D2-r2-decision-text.md`, sha256
  `a880e97889c8425e5bb06fcbdb188ea864b477f772b4c654e16c1b1d1b88bac4`, at the start and before replying; r1
  unchanged (`35acc757…fb77`). Branch `plan08_ph1`, HEAD `a2884c8d`; worktree digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` (no B2 code). Coordination revision 24,
  sha256 `e368e1b9…67b2`.
- **Read:** decision r2 in full, its "Changes from r1" table as claims; my R1 findings; 05B and the coordination
  items again where a change touched them (C005 item 2, C006).
- **Executed:** nothing; no B2 code exists.
- **Inspected (new for this round):** `room_turns` and the room addressing tables in the schema;
  `persistence/thread/inbound.rs` (`message_write`: audience and entry kind of inbound messages);
  `application/workflow/message.rs` (`MessageSender`, `RouteTarget`) and every non-test `RouteTarget::` site;
  `workflow/channel_reply_completion.rs` (`project_on`), `channel_reply_publish.rs` (`publish_final_reply`),
  `channel_reply_publish_plan.rs` (`matches`, `route`), `message_writer.rs` (`recheck_routes_on`);
  `persistence/room.rs` (`begin_room_write`, `lock_principals_on`, `change_room_roster` whole);
  `persistence/channel_gate.rs` and every caller of the gate; `persistence/department/archive.rs` (subtree,
  `supersede_routing_on`, `cancel_room_work_on`, `CANCEL_SET`); every writer that locks or updates a `channels`
  row; every caller that sets the reply delivery mode and every caller of `ingest_canonical`;
  `ingest/mod.rs` (default delivery mode).
- **By claim:**
  - D2.3 route from immutable facts: holds. Delivery policy, `room_turns.run_id`/`message_id` and the source's
    stored direction, audience, Message-ID and sender identity do not change after the run starts; inbound
    human messages that open turns are stored `external_conversation` (`thread/inbound.rs:1063-1067`). Release
    evaluation stays internal for a room reply whatever the recipient (`knowledge_message.sql`, the `in_room`
    arm). Left open: the plan validator at publication (R2-F3).
  - D2.4 single exit: holds; both exits of `workflow_delivery_admission_on` are covered, and a tool or step reply
    reaches the generic exit. Lock order against `change_room_roster`: holds as written (owner prelock,
    principal `FOR KEY SHARE`, settings gate, room row `FOR UPDATE`, delete; the trigger reads runs unlocked; the
    delivery path never takes the gate). Not considered: cancel-and-archive, which takes the room row and then
    the run (R2-F1). The three competing cases are decisive for the roster writer.
  - Server-forced `in_app_only`: holds as a design; the ingress default is `Send`, and the two product callers
    plus the API all pass through `ingest_canonical`. Cases planned.
  - D2.2: holds. `RoomNotAlone` over authorized candidates cannot disclose a room; `Unauthorized` has no bounce in
    the code and none is asserted; person-only standing leaves relays as they are; `BounceInfo.cause` carries the
    sentence.
  - D2.1 order and key: the order is sound and the concurrent case is handled by the second comparison. The
    comparison itself names offsets that are not stored and no normalisation (R2-F2). SHA-256 over three
    fixed-length ids and the key is unambiguous; `sha2` is in the lockfile.
  - Resend quoted-string: sound; covers every sender and is listed as such.
  - Verification plan: the R1 gaps are planned, with fixtures that would show fanout. Remaining small gaps are
    optional (R2-S1 items 4–6).
- **By finding:** R1 F1, F3, F4, F5, F7, F8 and S1 resolved or closed in the decision; F2 resolved except the lock
  on the generic path (R2-F1); F6 resolved except the comparison (R2-F2). Each has a dated resolution entry.
- **Coverage:** every changed paragraph of r2 against the code named above and in `09R-P05-D2-R1-N1`.
- **Not verified:** nothing was run. The archive inversion (R2-F1) is a conclusion from reading lock modes and
  order, not a reproduction. `_help` entry selection was again not re-read beyond the formatter.
- **Outcome:** CHANGES REQUIRED (low). Actionable: `09R-P05-D2-R2-F1` (low), `-F2` (low), `-F3` (low). Optional:
  `-S1`. No PASS for r2.
- **Process feedback:** r2 answered every finding with a concrete change and kept the clause map. The three new
  points are each one paragraph to settle; the lock one would have surfaced from listing the writers of the
  `channels` row.

## 09R-P05-D2-R3-N1 — gate recheck 09R-P05-D2 r3 (B2 = 05B existing transports and API)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D2-R2-N1`, no agents spawned. No project file edited; I
  wrote the p05 review records only.
- **Decision:** `logs/09R-P05-D2-r3-decision-text.md`, sha256
  `2c4185736b833275c0b37a5f26a579156f3029279e033d025916804a85ad99e8`, at the start and before replying; r2
  unchanged (`a880e978…bac4`). Branch `plan08_ph1`, HEAD `a2884c8d`; worktree digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` (no B2 code). Coordination revision 24,
  sha256 `e368e1b9…67b2`.
- **Read:** the full diff of r3 against r2 (every changed paragraph), the "Changes from r2" table as claims.
- **Executed:** nothing; no B2 code exists.
- **Inspected (new for this round):** every non-test use of message audience in `src` and every use in the
  migration: the pane (`pages/mailbox.rs:2662-2663`, footer and attribute), thread views
  (`persistence/thread/views.rs:583` and the selects), the message store (`thread/message.rs:572-576` note link,
  `:610-645` attachment sources), `workflow/channel_call_target.rs:720-735`, `workflow/history_reader.rs` and
  `application/workflow/history.rs`, `knowledge_message.sql`, `delivery/enqueue.rs:30`; the schema's audience
  guards (`:1584`, `:13738-13742`, `:19117`, `:19835`), `message_deliveries_message_audience_check`, the route
  kind CHECK and guards on `channel_reply_proposals` and `channel_reply_decisions`, the room addressing guards,
  `workflow_message_destinations_check`, the question guard and the in-app destination guard; scripts and tests
  for `data-audience`.
- **By finding:**
  - R2-F1: resolved. No lock of the check's own; the final path's existing room row `FOR SHARE` orders it against
    `change_room_roster`; the generic path has no channel lock, so no order against cancel-and-archive is
    created. Case (b) is limited to the final path and an archive race is planned.
  - R2-F2: resolved. Each compared field is read from stored state, with the request normalised by the ingest's
    functions; offsets are left out with a reason that holds (a span must spell the handle). The origin the
    lookup is scoped by is stored (`workflow_message_intents.origin`).
  - R2-F3: resolved for the Rust validator. One plan shape; `matches` already requires `deliver`, a delivery to
    the route's recipient and `external_conversation` for an email route, and no destination principal, which
    fits D2.4 resolving the recipient from the To address. The schema's twins are not named (R3-F1).
  - Audience claim ("no room reader keys on audience"): holds for what I read. The pane's note styling and the
    note link both need entry kind `Note`; the one view predicate on audience is for inbound mail; the
    channel-call tree check already sees `external_conversation` human posts in any room thread; history passes
    the value through as a label; `reply_target_on` and the release evaluator test the room first; a later turn
    whose source is the emailed reply fails condition 3 on direction. Visible effect: the footer label (R3-S1).
  - Room-binding change during an approval wait: listed as a new refusal with its reason.
  - R2-S1: items 1, 2, 3, 5, 6 adopted in the text and plan; item 4 recorded as not exercised.
- **Coverage:** every paragraph r3 changed, against the code above and in the two earlier notes.
- **Not verified:** nothing was run. The audience claim was checked by reading the audience-keyed sites, not by
  rendering a room thread with such an entry; the decision's own stop rule covers a reader I did not find.
- **Outcome:** CHANGES REQUIRED (low). Actionable: `09R-P05-D2-R3-F1` (low). Optional: `-S1`. No PASS for r3.
- **Process feedback:** r3 is precise and small. The remaining point is the same kind as R2-F3 one layer down:
  the route's serialised kind is checked in three places in the migration.

## 09R-P05-D2-R4-N1 — gate recheck 09R-P05-D2 r4 (B2 = 05B existing transports and API)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P05-D2-R3-N1`, no agents spawned. No project file edited; I
  wrote the p05 review records only.
- **Decision:** `logs/09R-P05-D2-r4-decision-text.md`, sha256
  `efb36565c67e97a4b5d88bca88b351ea674d985d2b5e35843e4b96ca2ff713a0`, at the start and before replying; r3
  unchanged (`2c418573…99e8`). Branch `plan08_ph1`, HEAD `a2884c8d`; worktree digest
  `7633896819a4d1fdcc0ae63f350c35ce542972c2d2e66fd3c57c62e72f5a627b` (no B2 code). Coordination revision 24,
  sha256 `e368e1b9…67b2`.
- **Read:** the full diff of r4 against r3: the "Changes from r3" table, new section D2.7, the affected-contracts
  entry and the two added verification cases. Nothing else changed.
- **Executed:** nothing; no B2 code exists.
- **Inspected:** `migrations/20260817000000_init_schema.sql` at `:13331-13333` (kind CHECK), `:13640-13662`
  (`require_channel_reply_proposal_links`: the generic source, thread, policy, correlation and slug conditions and
  the two kind arms) and `:13714-13750` (`channel_reply_publication_matches`: entry kind, the no-delivery and
  delivery arms); every use of `route_snapshot` in the migration (also `:13365`, the integrity document equality,
  which is kind-neutral); the publication immutability triggers (`:13872-13893`), which do not key on kind; the
  room-area functions for any delivery or email-metadata guard (none).
- **By finding:**
  - R3-F1: resolved. (1) the CHECK admits the new kind. (2) the new arm needs a room, `deliver`, the sender
    target with its primary alias slug and a room turn of this run on the route source; the existing arm keeps
    `NOT EXISTS (room)`, so each kind is refused on the other channel kind. The generic conditions above the arms
    already pin source, thread and policy to the owner context. (3) the delivery arm accepts both email kinds
    with the same delivery facts and `external_conversation`; the no-delivery arm still names only
    `reply_internal` and in-app `reply_email`, so a `room_reply_email` publication without a delivery fails at
    commit. Entry kind stays `conversation` by the existing CASE. The p03 guarantee is replaced by name, with a
    coordination line; reset, sqlx step and five schema cases are planned; the guards are listed as affected.
  - R3-S1: closed (docs note recorded; cross-origin key case planned with a TASK record).
- **Gate state:** every actionable finding of R1 (F1–F8), R2 (F1–F3) and R3 (F1) is resolved at decision level,
  each with a dated resolution entry. Open optional items: `09R-P05-D2-R4-S1`.
- **Coverage:** D2.1–D2.7, failure modes, affected contracts and the verification plan of r4, across four rounds,
  against the code named in `09R-P05-D2-R1-N1` to this note.
- **Not verified:** nothing was run; this pass accepts the decisions and the verification plan, not their
  execution. Conclusions about lock order, the audience readers and the schema guards are from reading. `_help`
  entry selection (`ingest/routing.rs:840-952`) was not re-read beyond the formatter. Real Resend acceptance of a
  quoted display name is recorded by the decision as not exercised.
- **Outcome:** PASS for decision r4, sha256
  `efb36565c67e97a4b5d88bca88b351ea674d985d2b5e35843e4b96ca2ff713a0`. Optional: `09R-P05-D2-R4-S1`.
- **Process feedback:** four rounds; rounds 2 to 4 each found one more place that reads the route (the Rust plan
  validator, then its schema twins). A search for the changed type's serialised names across `src` and the
  migration before r1 would have put them in one round.

## 09R-P05-B2-R1-N1 — batch review of p05 B2 (05B rooms transport and API)

- **Identity:** 2026-11-27. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the 09R-P05-D2 gate rounds, continued across a context
  compaction; no agents spawned. No project file edited; I wrote the p05 review records and one reviewer log.
- **Artifact:** branch `plan08_ph1`, HEAD `a2884c8d`, worktree digest
  `2c9f845c4ac2314ffc96f3ec23e637de9c7f5c08b4c881088fdd5e9a5bf01af1`, checked at the start and again before
  replying (unchanged; a `trail skeleton` call refreshed `.trail/cache/` in between and did not move it). Batch
  base B1 `76338968…a627b`. Manifest `logs/09R-P05-B2-R1.evidence.json`, sha256 `4028fb1a…c428`, validates
  against the digest (FAIL 5, PASS 5, NOT EXERCISED 1). Coordination r24, sha256 `e368e1b9…67b2`. Gate
  09R-P05-D2 r4, sha256 `efb36565…13a0`.
- **Read:** `plan/09-rooms/05-ui-transport-and-docs.md` 05B; `logs/09R-P05-D2-r4-decision-text.md` with its
  verification plan; TASK "B2 (05B) — user decisions", "B2 implementation", deviations 1–12, "B2 verification
  mapping", "B2 checks"; `AGENTS.md` (root, `src/`, `src/adapters/persistence/`, `src/adapters/smtp/`, http
  pages); the changed-file list.
- **Executed:** `cargo +1.95.0 test --locked --offline --lib -- room_transport_ room_api_` on the scratch
  databases: **PASS**, 15 passed, 0 failed, 15.74 s (`logs/b2-r1-reviewer-focused-run.txt`). The evidence
  validator and the snapshot script. Nothing else was run: the regression families, stack budget, fmt, clippy
  and sqlx results are the author's logs, read but not repeated.
- **Inspected (production):** `use_cases/thread/room_api.rs` and `http/routes/rooms_api.rs` in full, router
  mounting under `require_auth` (`routes/mod.rs:136-150`); `ingest/canonical.rs`, `ingest/mod.rs` preflight,
  `ingest/routing.rs` (`prepare_channels`, `authorize_thread_injection`, `room_bounce`, the too-many site),
  `ingest/commit.rs:66-92`, `ingest/policy.rs`, `notices.rs` (bounce dispatch, cause sentences),
  `domain/entities/{quoted_text,room_addressing,channel}.rs`; `persistence/workflow/message.rs`
  (`send_target_on`, `reply_target_on`, `room_turn_author_on`, `final_reply_route_on`),
  `message_planner.rs`, `channel_reply_publish_plan.rs`, `channel_reply_publish_authority.rs`,
  `channel_reply_completion.rs`, `message_receipts.rs` (`workflow_delivery_admission_on`,
  `room_email_refusal_on`, `run_admission_on`), `workflow/authority.rs`, `department_desks.rs` locks,
  `account_identity.rs:125-180`; the migration's kind CHECK, `require_channel_reply_proposal_links`,
  `channel_reply_publication_matches`, `room_turn_source`, `channel_reply_owners`, `channel_reply_source`, the
  integrity CHECKs; `smtp/server.rs` answer mapping, `resend_api/inbound.rs`, `webhooks/sendgrid.rs`;
  `protocols/email/mail.rs` `display_name`, Resend `quoted_display_name`, SMTP `mailbox`; `channel_call.rs`
  room denial; `routes/channel.rs` diff.
- **Inspected (tests):** `room_transport_e2e_tests.rs` and `room_api_e2e_tests.rs` in full; the four inbound
  cases in `room_addressing_tests.rs:776-960`; the SMTP hostile-name test and answer table; the author's
  clippy, regression and counterfactual logs.
- **By request item:**
  - D2.1 API: routes, authority (404 for the unseen), bounds, body limit and the order of checks are as gated.
    The comparison is not: `09R-P05-B2-R1-F1` (false 409 after a store), `-F4` (lookup scope). Competing-key
    test is a real two-claimant test through the router.
  - D2.2 inbound: person-only room standing, `RoomNotAlone` over authorized candidates and `TooManyAddressees`
    both arise inside preflight, so the Resend and SendGrid paths reach `handle_bounce_dispatch`; SMTP answers
    550 with the reason. Read as correct. Not exercised at any transport entry point: `-F2`.
  - D2.3 route and From name: one plan shape, one delivery, forced in-app for product and API posts at one
    place. Two inputs are still live: `-F3`.
  - D2.4 recheck and locks: single exit, covers final, question and explicit paths; takes no lock. Both sides
    take the company row, the admission through `authorize_company` in `FOR NO KEY UPDATE` mode; the competing
    test observes the removal waiting on that row with the admission open, on the final path. Deviation 5's
    substance is right, its citation is not (`-F6` item 7). The SQL copy of the room rule: `-S1` item 1.
  - D2.5: `channel.call` room denial after the writable gate and the `message.send` user refusal read as gated;
    the counterfactual log shows both the D2.4 and D2.5 tests fail with the checks disabled.
  - D2.6: read at the formatter level only; the help test passes in my run.
  - D2.7 guards: the three guards read as gated. Test strength: `-F5`. The seal question is answered there: a
    broken seal fails a table CHECK and panics the helper, so it cannot produce a refusal.
  - `display_name`: one helper, used by both transports before their own quoting; SMTP no longer panics on
    CR/LF (author's test, 77 passed in the author's log).
  - Deviations: 1, 4, 6, 7, 8, 9, 10 acceptable as recorded. 2 acceptable for separating product nonces, but it
    drops the origin scope (`-F4`). 3 acceptable (`-S1` item 4); F1's fix may remove it. 5 see above. 11 and 12
    are recorded NOT EXERCISED; 12's case is where `-F3` would show.
  - Manifest FAIL entries: pre-B2 baseline, focused iterations 1–2 and the family run with a load timeout are
    superseded by later passing runs and by my own 15/15; the counterfactual is an expected failure (3 of 3);
    clippy fails on ten errors in files outside B2, the same ten recorded at B1. NOT EXERCISED: full database
    suite, `scripts/check.sh`, browsers, real Resend, schema counterfactual (p06).
- **Coverage:** D2.1–D2.7 production code and the mapped tests' decisive assertions; deviations 1–12; the lock
  claim; the migration guards.
- **Not verified:** F1, F3 and F4 are from reading, not reproduced. The UI changes (`mailbox.rs`, composer
  toggle, `loadMore`), `_help` entry selection, bounce directory headings, `tenant_fk_small_` and
  `room_turn_e2e_tests.rs` were not read. Regression families, stack budget, fmt, clippy and sqlx were not
  rerun. No browser run. Team-membership or level changes racing an admission were not analysed beyond roster
  removal.
- **Outcome:** CHANGES REQUIRED (medium) for digest
  `2c9f845c4ac2314ffc96f3ec23e637de9c7f5c08b4c881088fdd5e9a5bf01af1`. Actionable: `09R-P05-B2-R1-F1` (medium),
  `-F2` (medium), `-F3`, `-F4`, `-F5`, `-F6` (low). Optional: `-S1`.
- **Process feedback:** the mapping table reads as complete, but several lines of the r4 verification plan have
  no row and no NOT EXERCISED entry; a line-by-line subtraction of the mapping from the plan before the review
  request would have surfaced F2 and F6. The test comment that avoids the quote strip was the pointer to F1.

## 09R-P05-B2-R2-N1 — correction recheck of p05 B2 (05B rooms transport and API) after the R1 corrections

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, started without
  conversation history because Fable 5.2 hit its usage limit before R2 (TASK "Reviewer substitution"); workflow
  `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote only these p05 review records
  and two reviewer logs. Phase p05, worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Artifact:** phase start and HEAD `a2884c8d`; review base B1 `76338968…a627b`; R1 digest `2c9f845c…01af1`;
  this digest `8803e9040d07ba488577c415f8bbb5e86298b73982bb5a8bc4fcfe13b950ad8b`, computed with the agreed exclusion
  list at the start and again before replying (unchanged). Manifest `logs/09R-P05-B2-R2.evidence.json`, sha256
  `5f8f08c5fe408b7b2509c47347f23bd7f3d7227cbdff8264d6546f3efa0fa722`, validates against the digest (FAIL 6, PASS 5,
  NOT EXERCISED 2). Gate 09R-P05-D2 r4 `efb36565…13a0` (sha256 checked). Coordination `plan/09-rooms/COORDINATION.md`
  revision 24, sha256 `e368e1b9…67b2`, checked at start and end; applicable notices 09R-C003 r3 items 3 and 6,
  09R-C004 r1 item 4, 09R-C005 r1 item 1, 09R-C006 r1 — C003.3 (emailed question resumes the turn) and C003.6 (members
  reply by email) are covered by tests that pass in my run; C004.4 by the delivery-time recheck tests; C005.1 by the
  stack-budget run in the author's log (no overflow; one unrelated timeout rerun green); C006: the author records
  the strip cause for C006 r2, and the API no longer conflates it (F1).
- **Read:** 05B section and focused checks of `plan/09-rooms/05-ui-transport-and-docs.md`; the r4 decision text
  including its verification plan; TASK user decisions, "B2 implementation" deviations 1–15, the mapping, "Not
  exercised", "Corrections for 09R-P05-B2-R1", "B2 R2 checks", "Review 09R-P05-B2-R2"; the R1 note and findings;
  `AGENTS.md` (root).
- **Executed:** `cargo +1.95.0 test --locked --offline --lib -- room_transport_ room_api_ room_turn_
  public_desk_private_agent` on scratch DB `openbot_p09p01_mac02` (each test its own database): **PASS**, 97 passed,
  0 failed, 1 ignored (the browser fixture dump), 184.7 s (`logs/b2-r2-reviewer-focused-run.txt`, sha256
  `c84e9792…e7c1`); it contains every R2-added test. `-- bounce help adapters::http::routes::channel`: **PASS**, 36
  passed (`logs/b2-r2-reviewer-notices-run.txt`, sha256 `3aa9c808…2738`). The evidence validator and snapshot. Not
  rerun: the 1516-test regression families, stack budget, counterfactuals, fmt, clippy, sqlx — read in the author's
  logs (the counterfactual logs fail at the claimed lines `:1397`, `:922`, `:909` and `message_ingress_tests.rs:318`).
- **Inspected (production):** `room_api.rs` `post_room_message`/`stored_post_matches` in full; `ingest/canonical.rs`
  diff (shared `canonical_subject`, idempotency nonce, raw body kept); `sanitized_mention_spans`,
  `resolve_mention_spans`, `address_human_message`, `explicit_mentions` (span order, de-dup, author filter, emails
  always text mentions); `room_application_post_author` port and SQL; `persistence/thread/inbound.rs` role
  assignment; `workflow/message.rs` `reply_target_on`, `room_turn_author_on`, `SourceFacts`; the
  `room_reply_email` arm and `channel_reply_publication_matches` in the init migration; `channel_reply.rs` member
  settings writers (approval policy); `notices.rs` diff; `routes/channel.rs` diff and `update_channel`;
  `parse_raw_mime_to_payload`, SMTP, Resend and SendGrid recipient selection; SendGrid route; `room_discussions`.
- **Inspected (tests):** the SMTP, Resend, planner, schema, email-change-wait and requester-reply cases in
  `room_transport_e2e_tests.rs`; the F1, F4 and sibling cases in `room_api_e2e_tests.rs`; the helper diffs in
  `public_desk_private_agent_{smtp,webhook}_tests.rs`.
- **By finding:** F1 fixed; F2 fixed for SMTP and Resend, SendGrid deferred with agreement; F3 fixed; F4 fixed in
  code, unproved by its test (`09R-P05-B2-R2-F2`); F5 fixed; F6 fixed or recorded, two clauses still unrecorded
  (`09R-P05-B2-R2-F1`); S1 closed. Details in each R1 finding's resolution history.
- **Asked judgements:** (a) deviation 14 — agree: pre-existing, all three raw-MIME entries (SMTP, Resend, SendGrid)
  route one envelope recipient plus header `Cc`; D2.2's "never both a room entry and desk mail" still holds; a
  COORDINATION notice (not a p05 fix) is the right disposition, to be filed before p06's final gate
  (`-S1` item 5). (b) deviation 15 — agree, no data or existence leak (`-S1` item 1). (c) the NOT EXERCISED
  entries — agree as a recorded deviation from 05B owed to p06: 05B's "signed provider-webhook acceptance" is met
  by the Resend case, SendGrid's code is unchanged and shares the exercised parse, preflight and bounce path; the
  other entries each state what they leave unproved. This agreement covers the listed entries only, not the two
  clauses in `-F1`; root should record the user's/root's agreement with the deviation.
- **Coverage:** the R1→R2 correction delta and its callers, by finding. **Reused from R1 without re-review:**
  D2.4 recheck and locks, D2.5, D2.6, D2.7 guards' text, the API routes, Resend display-name rendering, the UI
  changes. **Not verified:** the R1 note's unread items (`mailbox.rs`, composer toggle, `loadMore`,
  `tenant_fk_small_`) remain unread by me; `room_turn_e2e_tests.rs` (untracked, no R1 copy to diff) was run, not
  read; no browser run; no counterfactual of my own.
- **Outcome:** CHANGES REQUIRED (low) for digest `8803e9040d07ba488577c415f8bbb5e86298b73982bb5a8bc4fcfe13b950ad8b`.
  Actionable: `09R-P05-B2-R2-F1` (low), `09R-P05-B2-R2-F2` (low). Optional: `09R-P05-B2-R2-S1`. All R1 findings
  resolved or agreed-deferred except as carried into these two.
- **Process feedback:** the corrections were complete and well recorded per finding; the recheck was cheap because
  TASK mapped each finding to its file and test. Both new findings are test-shape gaps of the kind R1's lessons
  named (clause subtraction; a negative case the old code already refused). Candidate instruction (scope: the
  verification-contracts reference, author side): for each new guard, name the pre-guard condition that would have
  answered the negative fixture the same way, and change the fixture until there is none. Reviewer substitution
  worked from the records alone; no record was missing for that.

## 09R-P05-B2-R3-N1 — correction recheck of p05 B2 (05B) after the R2 corrections

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, the same agent as
  `09R-P05-B2-R2-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote
  only these review records and one reviewer log. Phase p05, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Artifact:** HEAD `a2884c8d`; base B1 `76338968…a627b`; R2 digest `8803e904…ad8b`; this digest
  `671bdbf3df0cf74d2a06883c39c62356a5e556a64f36bfccb8bb04331452bb81`, computed with the agreed exclusion list at the
  start and again before replying (unchanged). Manifest `logs/09R-P05-B2-R3.evidence.json`, sha256
  `7f593ee23389c822583595e54c5d4ea9c95c7043a422aebb5864c541a8fe74d0`, validates (FAIL 8 — the expected
  counterfactuals, pre-existing clippy errors and failures carried over from R2 —, PASS 6, NOT EXERCISED 2).
  Gate 09R-P05-D2 r4 `efb36565…13a0`. Coordination r24, sha256 `e368e1b9…67b2`, at start and end; applicable
  notices as in `09R-P05-B2-R2-N1`, no change.
- **Delta check:** files newer than the R2 snapshot log: the three test files named, plus
  `src/application/use_cases/thread/room_api.rs` (mtime 01:22, the F4 scope counterfactual, recorded restored with
  `diff -q`). I re-read `post_room_message` and `stored_post_matches` (lines 100–309) against my R2 reading: the
  same text, 309 lines; lines 1–99 were not compared line by line. The snapshot file lists are identical to R2's.
  So the delta is test-only as claimed, with that caveat.
- **Executed:** `cargo +1.95.0 test --locked --offline --lib -- room_transport_ room_api_ public_desk_private_agent`
  on scratch DB `openbot_p09p01_mac02`: **PASS**, 28 passed, 0 failed, including the three changed tests
  (`logs/b2-r3-reviewer-focused-run.txt`, sha256 `490c4b20…69b4`). The validator and the snapshot. Read: the
  author's R3 focused log (125 passed), both counterfactual logs (fail at `room_api_e2e_tests.rs:712`, 200 vs
  409, and at `room_transport_e2e_tests.rs:1163`, 2 turns vs 1). Reused from R2 (production unchanged): regression
  families, stack budget, sqlx, schema and planner counterfactuals, my R2 runs.
- **Inspected:** the new SMTP quoted-reply and DMARC assertions; F4 case (c) and the F1 shortening assertions; the
  `Mail` helper's `message`/`in_reply_to`; TASK "Corrections for 09R-P05-B2-R2", the mapping rows, the new "Not
  exercised" entry for the pane `To` and the recorded agreement line (which I confirm, including the new entry).
- **By finding:** R2-F1 fixed; R2-F2 fixed; R2-S1 closed (item 4 was my own misreading, recorded as dismissed). All
  R1 and R2 findings are now fixed, closed or agreed-deferred to p06.
- **Outcome:** **PASS** for digest `671bdbf3df0cf74d2a06883c39c62356a5e556a64f36bfccb8bb04331452bb81`. No new
  findings. Still owed elsewhere, not blocking B2: the deviation 14 COORDINATION notice before p06's final gate,
  and the NOT EXERCISED entries owed to p06.
- **Process feedback:** both corrections came with a counterfactual showing the fixture is decisive, and the
  author recorded a first counterfactual that was not decisive and why — useful, and the direct answer to the
  R2 lesson. Reviewer lesson (mine): print manifest fields in full before calling one wrong; the R2-S1 item 4 claim
  came from a 200-character truncation.

## 09R-P05-B3-R1-N1 — batch review of p05 B3 (05C documentation)

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, the same agent as
  `09R-P05-B2-R2-N1`/`-R3-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I
  wrote only these review records and one reviewer log. Phase p05, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`; batch base B2 accepted
  `671bdbf3…bb81`; digest `4aeceb3f972de79dc99331647156d6d0c7061496bce2d7e41051766befcca951` at start and end. No
  architecture gate (documentation only; agreed). Manifest `logs/09R-P05-B3-R1.evidence.json`, sha256
  `6cbcdb9e…a70d`, validates (PASS 3, FAIL 1 = the checker counterfactual, NOT EXERCISED 1 = Rust/DB suites).
  Coordination `plan/09-rooms/COORDINATION.md` r25, sha256 `b35eba08fb3be4e61dadb90509c40a0e427358f259df3ae32a33c9e0499c3d0e`;
  applicable: 09R-C007 r1 item 1 (state the multi-`To` limit) — satisfied by `rooms.md` "Email" and
  `transport_architecture.md` inbound trace step 4.
- **Read:** 05C in `plan/09-rooms/05-ui-transport-and-docs.md`; TASK "B3 (05C documentation)", "B3 implementation",
  "B3 checks"; `docs/rooms.md` in full; the diffs of the ten other docs and `README.md`.
- **Executed:** `python3 -I plan/09-rooms/phases/p05/docs/logs/b3-doc-checks.py` — PASS (11 docs, 80 links, 53
  names, 15 constants); `python3 -I scripts/check-integration-docs.py` — PASS
  (`logs/b3-r1-reviewer-doc-checks.txt`). No Rust/DB suites (documentation only, root `AGENTS.md`).
- **Claims checked against code (not only names):** owner and roster access (`Channel::participant_access`, team
  requirement); roster removal (`room_member_left_agent_work`: binding off, `room.member_removed`, initiator's
  discussions `cancelled` `room.initiator_removed`); roster caps 64/8 (DB guard); handoff matching, drops and the
  `@handle` prefix (`room_reply.rs` `resolve`, `render`); retry and `room.admission_failed`; member binding and
  `room.unavailable`/`room.step_unsupported`; discussion states and stop reasons (`closed`, `exhausted`,
  `expired`, `cancelled` for pause/archive/initiator); token, turn, pending and deadline outcomes; email candidate
  cap; API bounds, header, fields, `managed`/`readable`; `channel.call` order (writable gate before room denial);
  `message.send` into a room (new thread, addresses nobody); room run scopes and billing
  (`room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit`); goals order; archive; UI strings
  ("Restricted message", "Configuration only", the history note, "Waiting for an answer"); `_help` sections.
- **Outcome:** CHANGES REQUIRED (low) for digest `4aeceb3f…a951`. Actionable: `09R-P05-B3-R1-F1` (`room.wait_answered`
  attributed to the waiting turn), `-F2` (reply level sentence), `-F3` (database-enforcement claim), `-F4` ("refused
  whole" overstated; transport guide says SMTP bounces). Optional `-S1`. Everything else in the list above read as
  accurate; desk and direct text read as unchanged in substance.
- **Lightly reviewed:** the goals order and `departments.md` archive text (checked against the p04 wording, not
  re-derived); `README.md` and `agent-builder-context.md` lines (short, cross-references only); the "single model
  call reserves up to the model's maximum output" sentence (consistent with p04's reservation, not re-traced).
- **Process feedback:** the name checker is useful but proved only existence; all four findings passed it. The
  coordinator's request to check each prose claim against the code was the right instruction; a fact sheet with
  file:line per sentence (TASK mentions one, not retained in logs) would make this cheaper to review. Candidate
  (scope: docs batches in this workflow): retain the fact sheet as evidence and map each behavioural sentence to
  its line.

## 09R-P05-B3-R2-N1 — correction recheck of p05 B3 (05C documentation)

- **Identity:** 2026-11-28. Reviewer B (substitute): Opus 5.5 (`claude-opus-5-5`), effort high, same agent as
  `09R-P05-B3-R1-N1`; workflow `implement-opus-reviewed-2_4`; no agents spawned; no project file edited; I wrote only
  these review records and one reviewer log. Phase p05, worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`,
  HEAD `a2884c8d`; base B2 `671bdbf3…bb81`; R1 digest `4aeceb3f…a951`; this digest
  `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2` at start and end. Manifest
  `logs/09R-P05-B3-R2.evidence.json`, sha256 `e43bcdb7b927f842e9d14baee00c2220aa9e2cbc9c4e36ea8407b5be82481737`,
  validates (PASS 3, FAIL 1 = checker counterfactual, NOT EXERCISED 1 = Rust/DB suites). Coordination r25,
  sha256 `b35eba08…3d0e`, unchanged; 09R-C007 r1 item 1 still satisfied.
- **Delta check:** the only files under `src/`, `migrations/`, `scripts/`, `docs/` and `README.md` newer than the
  R1 manifest are `docs/rooms.md`, `docs/workflow-operations.md` and `docs/transport_architecture.md`, as claimed.
- **Executed:** `b3-doc-checks.py` PASS (11 docs, 81 links, 53 names, 15 constants) and
  `scripts/check-integration-docs.py` PASS (`logs/b3-r2-reviewer-doc-checks.txt`, sha256 `839ee80a…ce68`).
- **By finding (checked against code, not the TASK table):** F1, F2, F3, F4 fixed; S1 closed — details and code
  references in each finding's resolution history. No new defect in the changed sentences.
- **Outcome:** **PASS** for digest `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2`. Coverage: the
  R1→R2 delta in the three docs, re-derived from the code paths named in the findings; the rest of B3 reused from
  R1 (unchanged files).
- **Process feedback:** the corrections were exact and confined to the cited sentences; nothing to add.
