# 09R-P06 agent review findings

Reviewer B findings for phase p06 (plan 09 rooms, "integration and final verification"), workflow
`implement-opus-reviewed-2_4`. Notes: `agent-review-notes.md`. Round index: `REVIEW.md`.

## 09R-P06-B1-R1-F1 — The owner-post-versus-archive race can fail both sides; the competing test flakes and decision 2 says it cannot

- **Context:** 2026-11-28; workflow `implement-opus-reviewed-2_4`; batch review `09R-P06-B1-R1` of p06 B1
  (coordination items); note `09R-P06-B1-R1-N1`; reviewer Opus 5.5 (`claude-opus-5-5`), effort high, substituting for
  Fable; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a2884c8d`, base p05 `ff5ea581…31c2`, digest
  `7a97a4268ff6ae0cfc45c240c136a429ef85779e70157fdb91d27ba5ba8b890f`; manifest `logs/09R-P06-B1-R1.evidence.json`
  (`c9ae519d…d7ca`); coordination `plan/09-rooms/COORDINATION.md` (log at r26, header still "Revision: 25"; sha256
  `d29562bb…ffef`). **Executed.**
- **Classification:** actionable, **medium**; concurrency / verification. It is the C005 item 2 decision's own
  competing test, it will flake in the final gate's full suite, and the accepted protocol is described wrongly.
- **Evidence:**
  1. Decision 2 (TASK "B1 decisions"): "one side fails whole (archive `DatabaseTimeout`, or the post's transaction
     aborted by deadlock detection) … never both"; the test
     `room_archive_competing_post_by_the_archiving_owner_fails_one_side_whole_or_neither`
     (`src/adapters/persistence/workflow/room_lifecycle_e2e_tests.rs`, panic arm at `:729`) treats both failing as a
     defect.
  2. Reproduced: with a parallel `room_budget_ room_lifecycle room_audience_` run on the host (load average ≈ 5), the
     test failed 3 of 20 runs, each in a forced round, with **both** sides failed:
     `round 1: both failed or an unexpected error: (Err(Database("… deadlock detected")), Err(DatabaseTimeout("… canceling
     statement due to lock timeout")))` (also round 0). Logs `logs/b1-r1-reviewer-owner-race-under-load.txt` (1 of 3),
     `…-2.txt` (0 of 5), `…-3.txt` (2 of 12). Alone it passed in my focused run and in the author's log.
  3. Mechanism (reading): the archive's lock budget is `lock_timeout = 1000ms` (`company_level_authority.rs:93`),
     the same magnitude as PostgreSQL's default `deadlock_timeout` (1 s) that picks the post as the victim; when the
     victim's abort is late, the archive's wait on the gate the post held also expires. Both fail whole, so nothing
     partial commits — but neither the decision nor the test admits that outcome, and the assertions on stored rows
     and pending work are never reached in those rounds.
  4. The forced order relies on `sleep(150 ms)` / `sleep(400 ms)` rather than an observed lock wait, so the order it
     claims to force is also timing-dependent; the archive-only-times-out outcome the decision cites is never
     observed (forced rounds always pick the post; unforced rounds never collided) and is not recorded as unexercised.
- **Needed:** decide whether "both fail whole" is acceptable (it is still whole and retryable) and state it in
  decision 2 and `HANDOFF`/the C005 response; make the test accept that outcome with the same state checks
  (not archived, nothing stored, nothing pending), or change the budgets so it cannot happen. Synchronise the forced
  rounds on observed waits (`pg_stat_activity.wait_event_type = 'Lock'` for the archive, then for the post), as p05's
  competing tests do. Record the archive-timeout-only branch as exercised or not. Rerun it under load (repeated, or
  in the `room_` family) and keep that log.
- **Instruction lesson:** a competing test passing alone is not evidence for a load-sensitive interleaving; this
  plan has three such cases (C005 items 3, 4, and this). Candidate for `src/adapters/persistence/AGENTS.md`:
  competing tests force order by observed lock waits, not sleeps, and are run repeated under parallel load before
  review.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B1-R2` (note `09R-P06-B1-R2-N1`, Opus 5.5/high, digest `7c64f408…9d09`): **fixed.** Decision 2 now states "one side or both fail whole" with the timer explanation. The test (`room_archive_competing_post_by_the_archiving_owner_fails_only_whole`) asserts every failure whole — a failed post is a deadlock with nothing stored, a failed archive is `DatabaseTimeout` with nothing archived, archived ⇒ nothing pending — both failing included; forced rounds 0–3 now wait on observed lock waits (`waiting_on`: `pg_stat_activity.wait_event_type='Lock'` with `pg_blocking_pids` naming the blocker, then the post behind blocker or archive), and both single-failure branches are observed (rounds 0–1 archive timed out, 2–3 post deadlocked). My run: 15/15 PASS beside a parallel room-family load, two rounds "both failed" and passed (`logs/b1-r2-reviewer-owner-race-under-load.txt`, `b16081a2…6002`); the author's 20 runs printed the outcome line, which is written only after every assertion.

## 09R-P06-B1-R1-S1 — Optional points on B1 (non-blocking)

- **Context:** as `09R-P06-B1-R1-F1`.
- **Classification:** optional.
- **Points:**
  1. C007.2 `begin_part` disposition reads "unchanged from p05". Say in the final record that it stays unproved at
     plan completion (the worker's send count against the `Proceed` count) and which reading supports it, so the
     completion table does not read as satisfied.
  2. `COORDINATION.md` carries an r26 log line and TASK says "registered at r26", but the header still says
     "Revision: 25"; bump it when next written.
  3. C006: the simulator's kept strip is argued but not pinned by a test (email's is, by
     `test_quote_stripping_rules_for_first_in_thread_and_forwarded_emails`); a one-line simulator reply case would
     pin `is_composed = false` there.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B1-R2` (note `09R-P06-B1-R2-N1`, Opus 5.5/high, digest `7c64f408…9d09`): item 1 accepted as a commitment for the final completion record (to be checked there); item 2 done (header "Revision: 26"); item 3 taken (`authentication_comes_from_the_caller_and_never_from_the_message` asserts `!is_composed` on the application-trust email path). Closed.

## 09R-P06-B2-R1-F1 — Journey 3's "attachment mentions start nothing" has no test; the mapping says `room_mention_parse_*` covers it

- **Context:** 2026-11-28; workflow `implement-opus-reviewed-2_4`; batch review `09R-P06-B2-R1` of p06 B2 (06A
  journeys, test-only); note `09R-P06-B2-R1-N1`; reviewer Opus 5.5 (`claude-opus-5-5`), effort high, substituting for
  Fable; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a2884c8d`, base B1 `7c64f408…9d09`, digest
  `af2a6a1915450588aca41868d2ea4f732d2165acbbce299afb6217f45652e8ea`; manifest `logs/09R-P06-B2-R1.evidence.json`
  (`32466eb0…3fdd`); coordination r26 (`15f060fe…7617`). **Inspected** (searched, no test found).
- **Classification:** actionable, **low**; verification coverage / record accuracy.
- **Evidence:**
  1. 06A.3: "Quoted/email/code/attachment mentions and raw tool output start nothing"; 02A.3 lists attachments among
     the excluded sources; README principle 4 and the README delivery paragraph ("An attachment or quoted mention
     cannot start work").
  2. TASK "B2 mapping" row 3 maps attachment mentions to `room_mention_parse_*` (13), `room_origin_*` (7) and the SMTP
     quoted case. None of the 13 domain cases (`src/domain/entities/room_addressing_tests.rs`), the two email cases
     (`src/adapters/persistence/room_addressing_tests.rs:681`, `:967`) or the origin cases contains an attachment.
     No room test builds a MIME part with `Content-Disposition: attachment` or a product post with attachment
     metadata naming a handle (`grep -rniE "content-disposition"` hits only HTTP upload tests).
  3. The path is not trivially safe by construction: email bodies come from `mail-parser`'s `body_text(0)` /
     `body_html(0)` (`adapters/protocols/email/authentication.rs:158-159`), so whether a `text/plain` attachment part
     can become the "authored" body depends on the library's part classification, which no room test pins.
- **Needed:** a focused test — e.g. room mail whose `text/plain` attachment part (and filename) carries `@handle` of a
  member, plus a product post with an attachment named `@handle…`, asserting no addressees and no turn — or record the
  clause as NOT EXERCISED with the reason; correct mapping row 3 either way.
- **Instruction lesson:** none beyond the process note in `-N1` (fill the decisive-assertion column per clause).
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B2-R2` (note `09R-P06-B2-R2-N1`, Opus 5.5/high, digest `2fa4d9bb…f7b1`): **fixed.** `room_transport_an_at_handle_inside_an_attachment_opens_no_turn` runs a raw `multipart/mixed` message (body "Notes attached.", a `Content-Disposition: attachment` `text/plain` part reading `@handle please answer`) through `parse_raw_mime_to_payload`, the parser SMTP, SendGrid and Resend use; asserts 1 attachment, the handle absent from the body, the message filed, 0 addressees, 0 turns; the control (handle in the body) opens 1 turn immediately, so the 0 is not a timing artefact (turns are queued in the ingest commit). The product-post variant is not needed: product mentions come only from structured spans over the stored body. Passes in my run.

## 09R-P06-B2-R1-F2 — Journey 6's "existing unit/goal admission caps remain separate and effective": no goal-cap test for room turns, and the unit-cap coverage is mis-cited

- **Context:** as `09R-P06-B2-R1-F1`. **Inspected + Executed** (the unit-cap test, `logs/b2-r1-reviewer-unmapped.txt`).
- **Classification:** actionable, **low**; verification coverage / record accuracy.
- **Evidence:**
  1. 06A.6: "Existing unit/goal admission caps remain separate and effective"; 04B.1 "apply 07's ancestor caps.
     Preserve 08's implemented goal attribution/caps separately"; 04B.3 "A later human request … remains subject to …
     unit/goal budgets".
  2. Mapping row 6 cites `room_budget_*_child_under_a_room_root_*`; those assert the discussion's token allowance
     (`room.token_limit`), not 07/08 spend caps.
  3. A unit cap refusing a room turn is asserted, but elsewhere: `room_ui_refusals_pause_and_the_discussions_panel`
     (`room_ui_e2e_tests.rs:510`, `set_unit_budget` at `:629`, refused `budget.unit_exhausted`). It passes (my run).
  4. No room test reaches `budget.goal_exhausted` for a room turn (`grep` over every file defining `fn room_`: only
     the reason-coverage table names `BudgetExhausted::GOAL_CODE`). 08's `goal_budget_total_cap_refuses_admission_…`
     covers desks and call replies. This matters for rooms specifically: a room turn's goal is the discussion's frozen
     goal (learning "A room discussion records one goal…"), which can differ from the room unit's current chain, so
     which goal's cap a room admission applies is untested.
- **Needed:** a focused test in which a room whose unit serves a goal with a reached `total` cap refuses the next room
  turn `budget.goal_exhausted` (and, if decided, which goal applies when the discussion's frozen goal differs from the
  chain), or a NOT EXERCISED record with the reason; cite `room_ui_refusals_pause_and_the_discussions_panel` for the
  unit cap in row 6.
- **Instruction lesson:** none.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B2-R2` (note `09R-P06-B2-R2-N1`, Opus 5.5/high, digest `2fa4d9bb…f7b1`): **fixed.** `room_budget_a_spent_goal_cap_refuses_the_room_turn_before_its_provider`: room in a standing unit under a goal with a `total` cap of 1 µ$ and 5 µ$ spent; the turn is `refused` `budget.goal_exhausted` and the empty scripted provider saw 0 calls (a skipped goal check would run the turn and fail it on the provider instead). The unit-cap test is cited in the corrections. The frozen-goal-differs-from-chain case stays unexercised; it was optional ("if decided"). Passes in my run.

## 09R-P06-B2-R1-F3 — Journey 5's "authorized delegated work appears in 08's rollup" has no test for a room root

- **Context:** as `09R-P06-B2-R1-F1`. **Inspected.**
- **Classification:** actionable, **low**; verification coverage.
- **Evidence:**
  1. 06A.5: "A goal room's runs and authorized delegated work appear in 08's rollup"; 04A.4 makes an authorized
     `channel.call` a separate delegation in the destination unit.
  2. The only room rollup assertion, `room_goal_a_discussion_keeps_its_first_goal_and_a_new_request_resolves_afresh`
     (`room_goal_e2e_tests.rs:205-228`), counts the room's own turn runs (`runs_counted`, the team unit's
     `succeeded`). The delegated `channel.call` child under a room root
     (`room_budget_a_channel_call_child_under_a_room_root_…`, `room_budget_steps_e2e_tests.rs:308`) asserts allowance
     accounting only — no goal attribution, no rollup. No room test reads `goal_rollup` otherwise.
- **Needed:** extend the goal-room test (or the call-child test with the room's unit under a goal) so the rollup
  shows the delegated desk's unit work under the room's goal and carries no destination-thread text; or record NOT
  EXERCISED with the reason (e.g. 08's own call-child rollup tests, named).
- **Instruction lesson:** none.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B2-R2` (note `09R-P06-B2-R2-N1`, Opus 5.5/high, digest `2fa4d9bb…f7b1`): **fixed.** `room_budget_delegated_desk_work_from_a_goal_room_appears_in_the_goal_rollup`: a goal room's agent `channel.call`s a desk; the turn completes `room.replied`; the root and its child run both record the goal; `goal_rollup` counts 2 runs, the team and the desk's unit 1 succeeded each, `calls.done` 1; the caller's model saw 2 calls. Destination-thread text in the rollup is not asserted here (the rollup carries counts; `room_goal_a_discussion_keeps_…` checks no text). Passes in my run.

## 09R-P06-B2-R1-S1 — Optional points on B2 (non-blocking)

- **Context:** as `09R-P06-B2-R1-F1`.
- **Classification:** optional.
- **Points:**
  1. Mapping row 5 omits `room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit` and the two
     `room_resources_…_refuses_the_turn` tests, which are the actual proofs of "cross-unit members work under room
     scopes and charge its unit; unavailable resources refuse" (`room_budget_*` does not match them as a prefix). Row
     3 can also cite the model-prose case (`room_turn_e2e_tests.rs:243`) for "raw model prose … cannot mint
     recipients". All pass (my run).
  2. "Ordinary agent reply provenance starts no extra turn" is decisively proved by journey 1 (Writer's first reply
     responds to Researcher's message and the turn list is exactly R, W, W), not journey 2, whose replies respond to
     the owner's message. Move the attribution in the mapping.
  3. "Another thread runs while this one waits for review" is exercised for a question wait only. Either add a
     review-wait (approval-policy) case, or state the argument: both waits hold the same per-thread slot
     (`room_turns_slot` unique on `(company_id, thread_id)`), so another thread's claim is unaffected.
  4. `filed_elsewhere` catches the same message ids filed in another channel, not a copy written as a new message into
     a direct thread, though TASK "B2 plan" promised "`thread_principals`/direct threads unchanged". A
     thread-count check like `room_notification_exact_recipients_dedupe_and_no_direct_copy`'s
     (`threads_after == threads_before + 1`) would close it in both journeys.
  5. Journey 7 deferral accepted; B3's record should list each journey-7 family (desk responders, public desk /
     private agent, direct person privacy, agent direct bindings, workflow approvals, transport delivery, account
     teardown) with its filter and nonzero count, not only the full-suite total.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B2-R2` (note `09R-P06-B2-R2-N1`): **closed.** Items 1, 2 and 5 taken in TASK "Corrections for 09R-P06-B2-R1" (names verified; the model-prose line `room_turn_e2e_tests.rs:243` is inside `room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion`); item 3 taken as the stated argument (slot held by the active turn whatever parks its run), not exercised, and recorded so; item 4 taken: `filed_elsewhere` also counts any message filed into another thread since the journey's first message.

## 09R-P06-B3-R1-F1 — The completion record omits the open verification items TASK records

- **Context:** 2026-11-28; workflow `implement-opus-reviewed-2_4`; batch review `09R-P06-B3-R1` of p06 B3 (06B final
  gate); note `09R-P06-B3-R1-N1`; reviewer Opus 5.5 (`claude-opus-5-5`), effort high, substituting for Fable;
  worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a2884c8d`, base B2-R2 `2fa4d9bb…f7b1`, digest
  `9f656e95f494017d7f69ca2c80aaa103a4a4d07c3928106d65b89c8453efff62`; manifest `logs/09R-P06-B3-R1.evidence.json`
  (`db9ce4a2…865c`); coordination r26. **Inspected.**
- **Classification:** actionable, **medium**; verification record honesty (06B.4 "Do not claim complete verification
  with required gates missing or failing"; AGENTS.md "do not claim full verification when required checks could not
  run").
- **Evidence:** `plan/09-rooms/06-integration-and-final-verification.md` Completion record against TASK "B3 checks":
  1. The room-history test's `room.token_limit` failure, which TASK calls an "**Unresolved verification gap**", is
     absent; the DB-suite row lists only the final run's 3 failures.
  2. Row 05 reads "14-file browser set 20/20" with no mention that `knowledge-browser.mjs` hung twice in 14-file runs
     and is flagged open for a separate session.
  3. C005 item 4 is not mentioned (row 04 cites items 2–3 only); the coordination item asked to isolate the cause or
     fix the waits, and the disposition is neither (pre-existing, left unchanged).
  4. The unproved items (S1.3 review-wait half; `begin_part` send count vs `Proceed`, B1-R1-S1.1) are absent, though
     B1-R1-S1.1 was taken as a commitment to list it in the final record.
  5. "Final code 5391/5394" is from the code before the composer fix (TASK says so; the record does not).
- **Needed:** add those five points to the completion record (an "Open items" row or column is enough), and record
  C005 item 4's disposition in the coordination response.
- **Instruction lesson:** when filling a completion record from a gate table, carry every unresolved / flagged /
  not-exercised line across verbatim (`-N1` process feedback).
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B3-R2` (note `09R-P06-B3-R2-N1`, Opus 5.5/high, digest `356f6c9b…46b3`): **fixed.** The completion record now names all five: the room-history open gap (DB-suite row, bold), the knowledge-browser hang flagged (row 05), C005 item 4 (cause not isolated, waits unchanged, also before plan 09), the unexercised review-wait and `begin_part` items (journeys row), and that 5391/5394 predates the composer-script fix.

## 09R-P06-B3-R1-F2 — The room-history `token_limit` flake is plan 09's own and its failure dump cannot explain it

- **Context:** as `09R-P06-B3-R1-F1`. **Inspected** (check.sh failure dump, `logs/b3-check-sh.txt:7440-7995`).
- **Classification:** actionable, **low**; verification / diagnosability. Not blocking acceptance if recorded, but it
  will recur in CI's database-backed suite.
- **Evidence:**
  1. `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` failed in check.sh's suite:
     turn 7 `cancelled` `room.token_limit`, its run `failed`; rounds ~8 s apart (heavy load). Passing runs leave a wide
     margin (TASK: 38,120 reserved of 65,000 left).
  2. The dump prints turns, runs, intents, step outputs and sessions, but no `model_usage_calls` rows (reserved,
     settled, per run and attempt) and no step attempt counts — the data that would show which reservation exceeded
     the remainder. The temporary diagnostics were removed.
  3. A lead consistent with D1.6 ("an unsettled reservation stays charged … a retry makes a new reservation"): under
     load a lapsed step lease retried turn 7's (or turn 6's) call would charge a second reservation while the first
     stays charged, so a call that fits once refuses on retry. Not confirmed; if true it is designed behaviour and the
     test, not the code, needs to tolerate or prevent it.
- **Needed:** make the failure explain itself — add the discussion's `model_usage_calls` rows and step attempt counts
  to that test's failure diagnostics permanently — and record the open gap in the completion record (`-F1`) and as a
  carried-forward item; or isolate the cause now.
- **Instruction lesson:** none.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B3-R2` (note `09R-P06-B3-R2-N1`, Opus 5.5/high, digest `356f6c9b…46b3`): **fixed** (as an open gap carried forward). `Deployment::diagnostics` (`message_ingress_tests.rs`), printed by every scripted-engine wait failure including this test's, now adds every `model_usage_calls` row (root, run, execution, request, reserved and settled input/output, requested/settled times), so a second reservation by a retried attempt would show as a second row for the run. Every column exists in the schema and the query plans on a migrated database (my `EXPLAIN`); it falls back to `diagnostics_unavailable` only on error. Completion record carries the gap.

## 09R-P06-B3-R1-F3 — The composer paging fix is tested only when the race happens to occur

- **Context:** as `09R-P06-B3-R1-F1`. **Inspected** (`src/adapters/http/pages/room_composer.rs:181-330`,
  `scripts/tests/room-composer-browser.mjs:245-258`).
- **Classification:** actionable, **low**; test coverage for an async ordering (AGENTS.md: a changed concurrency
  protocol needs a test with the competing order).
- **Evidence:**
  1. The fix keeps an ArrowDown that arrives while a scroll-started `loadMore` is in flight (`activateFirst` on the
     lookup state). The protocol presses ArrowDown 19 times then once more; the fixture server answers the
     `after=` page with no delay (`directoryDelays` is keyed by `q` only, and `''` would also delay page 1). If the
     scroll-started load finishes before the 20th key, `move()` takes the ordinary path and the fix is not exercised;
     both orders pass after the fix, so a regression would show only intermittently.
  2. The new reset paths — `activateFirst` cleared by `cancelLookup` and by a failed page load — have no browser
     case (no test reaches "More members unavailable.").
- **Needed:** delay the `after=` page (key the delay by `q|after`), press ArrowDown while it is pending and assert the
  first new option is selected; add a case where Escape or a new `@token` during such a load leaves the next lookup's
  first option active. Rerun the protocol.
- **Instruction lesson:** none.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B3-R2` (note `09R-P06-B3-R2-N1`, Opus 5.5/high, digest `356f6c9b…46b3`): **fixed.** The stub holds `after=` answers until released (`holdPages`, `requested` polled), so each case's order is forced: (a) a new `@h` lookup during a held page — the abandoned page's handles never appear and the new list's first option stays selected (covers cancel resetting the waiting activation); (b) ArrowUp during a held page — 22 options, selection stays at option 19; (c) scroll-started load, then ArrowDown while held — option 21 selected. The pre-fix script fails at (c) (`b3-r2-composer-browser-prefix.txt:17-29`). My runs on freshly dumped fixtures: 5/5 PASS (`logs/b3-r2-reviewer-composer-runs.txt`). The failed-page-load reset is still not browser-tested; it is a two-line branch read correct and was not in "Needed".

## 09R-P06-B3-R1-S1 — Optional points on B3 (non-blocking)

- **Context:** as `09R-P06-B3-R1-F1`.
- **Classification:** optional.
- **Points:**
  1. Within one lookup, ArrowDown on the last option during a load followed by ArrowUp still jumps into the new page
     when it arrives (`moveInto` ignores the later move). Clearing `activateFirst` in `move()` for any other move
     would keep the latest key authoritative.
  2. Attribution SSO: running the same test at `a2884c8d` in a clean worktree would turn "not plan 09" into evidence;
     the failing stage checks cookie separation between two `127.0.0.1` origins, which is environment-sensitive.
  3. check.sh's "Browser protocols using native markup" `node --test` call has no `--test-timeout`, which let the
     knowledge hang run 2.5 h; a timeout there would turn the next hang into a failure (separate session).
  4. The `room_` filter also selects `cloudroom_` local-agent tests, so "room family" load includes them; C005 item 4's
     "fails in the room family" observation is partly that artefact.
- **Resolution history:** 2026-11-28 opened (R1).
  2026-11-28 recheck `09R-P06-B3-R2` (note `09R-P06-B3-R2-N1`): item 1 **taken** (`move` clears `activateFirst` on a backward move; case (b) proves it); item 2 not taken (stays inference, recorded); items 3–4 recorded for the separate knowledge-browser session. **Closed.**
