# 09R-P06 — Integration and final verification

Current state (2026-11-28): registered at coordination r26; B1 (coordination items) in implementation.

## Identity

- Plan/phase: `plan/09-rooms/` phase `p06` (`06-integration-and-final-verification.md`), ID prefix `09R-P06`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p06/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5; root authorship authorized by the user). Reviewer
  B': Opus 5.5/high, agent `a097961f26e553a4b` (substitute while Fable 5.2 `a89138fa98232f545` is rate-limited,
  user "continue now"; it reviewed p05 B2 R3 and B3).
- Worktree/branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, `plan08_ph1`, HEAD `a2884c8d`.
- Starting point: p05 accepted in phase at `ff5ea581364a6632f1182b60a11093661bd720faddaf4dce16e06b6086bf31c2`
  (uncommitted, on p01–p04 on `a2884c8d`). Review base = that artifact.
- Preserved pre-existing changes: the whole p01–p05 diff and their uncommitted learnings.
- Snapshot exclusions: `plan/09-rooms/phases/p06/docs plan/09-rooms/phases/p05/docs plan/09-rooms/phases/p04/docs plan/09-rooms/phases/p03/docs plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`
- Scratch DBs: `openbot_p09p01_mac02`, `openbot_p09p01_mac02_test` (reused; sequential phases); the final gate
  uses fresh disposable databases.
- Authorizations: user "p01 then continue in order"; user (2026-11-28) "when this plan is complete, commit and
  start with next plan" — commit plan 09 after p06 acceptance and `trail check`, then start `plan/10-blueprints/`.

## Coordination

- Authority `plan/09-rooms/COORDINATION.md`, registered at r26.
- Notices targeting p06 (responses pending):
  - 09R-C005 r1 items 2 (archive/inbound lock inversion: decide and test), 3 (branching-cycle test windows),
    4 (watch item: `cloudroom_e2e_cut_points_…` timeouts in the `room_` family).
  - 09R-C006 r2 (an identical body is stripped as quoted history: decide for application posts; test desk and room).
  - 09R-C007 r1 items 1 (multi-`To` routing), 2 (p05 B2 cases owed), 3 (drift guard for `room_email_refusal_on`).

## Requirements

`plan/09-rooms/06-integration-and-final-verification.md` batches 06A (complete journeys and regressions) and 06B
(final full-suite gate, once after integration); README; root/src/persistence AGENTS.md (competing claimants,
raised-limit rule, focused-then-final verification, drift guard by equivalence matrix).

## Batches

- **B1 — coordination items** (C005 2–4, C006 r2, C007 1–3): decisions below, code and tests.
- **B2 — 06A journeys** (`room_journey_` 1–7 plus focused regression filters).
- **B3 — 06B final gate** (fresh migrations, sqlx prepare, `scripts/check.sh`, CI entry-point comparison, full
  DB suite, network isolation, stack/lease budgets, frontend protocols, docs/startup inventory, `trail build`).

No architecture gate: no B1 decision changes a schema, a persistent ownership rule or a concurrency protocol
(C005 item 2 keeps the lock order). The decisions are reviewed in the B1 batch review.

## B1 decisions (2026-11-28)

1. **C006 — application posts are stored as written.** `prepare_channels` strips quoted history against the
   thread's stored bodies for every origin. A `TrustedApplication` post (product composer, room JSON API) is what a
   signed-in author typed into a form: it has no quoted history, so the strip only ever deletes the author's own
   words (a repeated line, a `>` line, an identical second post stored with an empty body). Decision: the strip
   is skipped for a body the product composed. First tried keyed on `IngressOrigin::TrustedApplication`; ruled out
   because the channel simulator (`routes/channel/simulation.rs`, an emailed-shaped form with `in_reply_to`) also
   ingests as `TrustedApplication` and should strip as mail does. Final: a content marker
   `IngressDirectives::is_composed` (beside `is_forwarded`), `true` only from `ingest_canonical` (whose production
   callers are exactly `/ui` create/reply and the room API), checked in `strip_quoted_history`. Email and the
   simulator keep the strip. Tests: the same text posted twice into a
   room thread and into a desk thread stores two messages with the full text; p05's
   `room_api_a_post_the_ingest_shortens_…` flips from "stored shorter" to "stored as submitted".
2. **C005 item 2 — the inversion is accepted, not reordered.** Reordering `lock_team` (principals `FOR NO KEY
   UPDATE`) would stop blocking `KEY SHARE`, which `department.rs`/`department_desks.rs`/`room.rs` rely on to wait
   out a demotion in flight across ten `lock_team` callers; taking gates before principals inverts every
   department write. The collision needs one person to archive a unit while posting into it; one side **or both**
   fail whole (archive `DatabaseTimeout` from its 1 s lock budget, the post aborted as deadlock victim at the
   server's 1 s `deadlock_timeout`; when the victim's abort is late both fire — corrected after
   `09R-P06-B1-R1-F1`), nothing partial commits, and each is retryable (webhook inbound classes a database
   error `Internal`, retryable; the composer shows the error). Test: a competing test posting as the archiving owner, classifying every round's outcome
   and asserting whole outcomes and consistent state.
3. **C005 item 3 — test fix.** The window loop of `room_discussion_limits_a_branching_cycle_…` expires the lease of
   a claim orphaned by a window's shutdown (`queued` turn still holding a worker) before the next window: the lease
   passing, in test time. Production keeps its 60 s recoverable lease.
4. **C007 item 1 — the limit is recorded, not changed.** Routing every envelope recipient means one message across
   several tenants and new To/Cc role rules for every desk on three transports: a transport redesign outside plan
   09. B3 documented the limit (`rooms.md` Email, `transport_architecture.md` inbound step 4). Tests pin it: SMTP
   with two `RCPT TO` desks files the message in the first only; Resend with two `received_for` likewise.
   Recorded as a residual risk for the user: a second envelope recipient is accepted and silently not delivered.
5. **C007 item 3 — one rule.** `room_participant_authorized(membership, listed)` in `entities::channel` becomes the
   room admission rule used by `Channel::participant_access` and `room_email_refusal_on`; the SQL keeps only facts.
   An equivalence matrix (roles owner/admin/member/stranger × on/off roster) compares the delivery recheck's
   standing with `participant_access` on the loaded channel.
6. **C007 item 2 — owed cases**, each a test or a recorded disposition (mapping below).

## B1 implementation (2026-11-28)

| Item | Change | Files |
| --- | --- | --- |
| C006 | `IngressDirectives::is_composed`; set by `canonical_directives`; `strip_quoted_history` keeps a composed body whole | `application/transport/ingress.rs`, `thread/ingest/canonical.rs`, `thread/ingest/relay.rs`, `thread/support.rs`, `adapters/protocols/email/ingress.rs` |
| C007.3 | `entities::channel::room_participant_authorized(membership, listed)` used by `Channel::participant_access` (room branch) and the delivery recheck; recheck split into `room_email_receiver_on` (facts) + `RoomEmailReceiver::authorized` | `domain/entities/channel.rs`, `persistence/workflow/message_receipts.rs` |
| C005.3 | window loop expires a claim orphaned by the previous window's shutdown before the next window | `room_turn_e2e_tests.rs` |
| C005.2 | no code change (decision 2); competing test | `room_lifecycle_e2e_tests.rs` |
| C007.1 | no code change (decision 4); SMTP/Resend helpers gain `also_to` (extra envelope recipients, also in `To`) | `public_desk_private_agent_{smtp,webhook}_tests.rs` |
| C007.2 | tests below; `rooms.md`: unknown address refuses as undeliverable; `GET /rooms` row corrected (any signed-in caller, empty otherwise) | `room_transport_e2e_tests.rs`, `room_api_e2e_tests.rs`, `docs/rooms.md` |

Test renamed: `room_api_a_post_the_ingest_shortens_or_self_addresses_still_repeats_as_itself` →
`room_api_a_repeated_line_a_quote_or_a_self_mention_repeats_as_itself_and_is_stored_as_written` (same cases; the
"stored shorter" assertion flipped to "stored as written"). No test removed.

### B1 mapping

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| C006: identical/repeated/`>` product posts stored whole, room and desk | `room_integration_an_identical_product_post_is_stored_whole_in_a_room_and_a_desk` | stored bodies equal the four posted texts in both channels; counterfactual (check removed) gives `["…", "", "", ""]` (`logs/b1-c006-counterfactual.txt`) |
| C006: API repeats unaffected | `room_api_a_repeated_line_a_quote_or_a_self_mention_repeats_as_itself_and_is_stored_as_written` | stored == submitted; 201 then 200 per key |
| C007.3: recheck ≡ admission | `room_integration_the_room_email_recheck_and_room_admission_agree_over_roles_and_roster` | owner/admin/member × on/off roster + a member who left: recheck == `participant_access().authorized` in all 7, expected table, every current member found |
| C005.3: windows survive an orphaned claim | `room_discussion_limits_a_branching_cycle_stops_at_the_shared_allowance_and_a_new_request_starts_afresh` | unchanged assertions; passes alone (117.6 s, `logs/b1-branching-cycle.txt`); load proof is the final gate's `room_` stack-budget run |
| C005.2: owner's own post vs archive | `room_archive_competing_post_by_the_archiving_owner_fails_one_side_whole_or_neither` | 8 rounds; rounds 0–1 forced (third tx holds the principal; archive queued first): `post deadlocked`, nothing stored, archive committed, nothing pending; others `neither failed`; never both fail (`logs/b1-owner-post-race.txt`) |
| C007.1: second `To` not routed | `room_transport_a_second_to_address_is_not_routed_over_smtp_or_resend` | SMTP and Resend, room-first and desk-first: only the first recipient files |
| C007.2 room + another address (SMTP) | `room_transport_smtp_a_room_and_another_address_is_refused_only_when_the_sender_may_write_there` | agent direct → 550 room alone; unknown → 550 not found; a room the sender is not on → 250, first room files, other nothing |
| C007.2 API member of another company | `room_api_routes_follow_who_may_reach_them_and_their_bounds` (extended) | another company's owner: roster/post 404, nothing stored; list `[]` as for a non-existent company |
| C007.2 pane does not show the requester as `To` | `room_transport_a_requesters_email_reply_to_the_answer_is_answered_by_email_again` (extended) | every emailed answer has 0 `room_message_addressees` rows (the pane's only `To:` source, `pages::room_timeline::room_entry`) |

C007.2 dispositions without a new test (each with what stays unproved):
- SendGrid room cases: still no SendGrid route fixture (needs a full `AppState`); its decoder builds the same
  `RawInboundPayload` and shares `preflight_inbound`/`handle_bounce_dispatch`, exercised by Resend and by the new
  routing test. Unproved: SendGrid's own envelope parsing of a room bounce.
- SMTP display-name forgery: identity is the address (`extract_email`); the foreign-sender case covers a foreign
  address. Unproved: none beyond that.
- SMTP unaligned member From via the session's DNS verdict: the SMTP test's agent-as-From case is refused by the
  session's own DMARC verdict (`550 … DMARC authentication did not pass`). Unproved: an external member domain
  with its own DMARC record.
- Publication validator `RoomReplyEmail` refusals as a unit: schema `channel_reply_publication_matches` and the e2e
  one-delivery/no-Cc assertions. Unproved: each Rust refusal branch alone.
- API replay under a full turn limit: a replay is answered before preflight (the replay-with-agent-removed case).
- Agent continuation sends no email: rooms have no agent-initiated continuation; successor turns are in-room only
  (`RoomReplyEmail` is proposed only for a turn opened by a person's received email).
- Relay cycle through a room: cannot form — `message.send` to a room addresses nobody and opens no turn
  (`room_origin_tool_call_send_is_agent_authored_and_addresses_nobody`), `channel.call` to a room is denied
  (`channel_call.room_target`).
- `begin_part` send count equal to `Proceed`: unchanged from p05 (admission raced in a transaction).

C005 item 4 (watch item): measured in the final gate's `room_` family; decision there.

### B1 checks (2026-11-28)

| Check | Result | Log |
| --- | --- | --- |
| Focused families `room_ use_cases::thread routes::ui public_desk private_agent quoted channel_reply simulation pages::` | PASS 1079, 12 ignored | `logs/b1-focused.txt` |
| C006 counterfactual (`is_composed` check removed) | FAIL as expected (both tests), restored | `logs/b1-c006-counterfactual.txt` |
| C007.3 counterfactual (recheck ignores roster) | FAIL as expected ("admin, listed false"), restored | `logs/b1-drift-counterfactual.txt` |
| Branching cycle alone | PASS (117.6 s) | `logs/b1-branching-cycle.txt` |
| Owner post vs archive | PASS; forced rounds `post deadlocked` | `logs/b1-owner-post-race.txt` |
| `cargo fmt --check` | PASS (after `cargo fmt`; formatting only, run after the test logs) | — |
| clippy `-D warnings` | the 10 pre-existing errors only, none in B1 files | `logs/b1-clippy.txt` |

Not run in B1: full DB suite, fresh migrations, `scripts/check.sh`, stack budget under load — the B3 final gate.

## Review 09R-P06-B1-R1 (requested 2026-11-28)

- Artifact digest `7a97a4268ff6ae0cfc45c240c136a429ef85779e70157fdb91d27ba5ba8b890f` (base HEAD `a2884c8d`; base
  artifact p05 `ff5ea581…31c2`). Manifest `logs/09R-P06-B1-R1.evidence.json` (`c9ae519d…d7ca`), validated.
  Reviewer B' (Opus 5.5/high). Coordination r26.

## B2 plan (06A journeys; starts after B1 acceptance)

New `room_journey_` tests where no existing test composes the journey; existing focused tests carry the rest
(each journey's clauses mapped to named tests in the B2 mapping, run under the `room_` family):

1. `room_journey_two_people_and_two_agents_share_one_thread` (new): a person mentions Researcher; Researcher's
   reply addresses Writer; Writer's request shows Researcher's reply; the second person replies to Writer's
   message without a mention (reply addressing) and Writer answers again; all in one thread with correct
   authors; no direct-inbox copy (`thread_principals`/direct threads unchanged); an unmentioned third agent never
   runs.
2. `room_journey_one_message_mentioning_two_agents_runs_them_in_order` (new): one message mentions both; one turn
   each, sequential; the second request shows the first reply; the replies' provenance opens no extra turn;
   another thread's turn runs while this thread waits on a review/question. Competing two-worker claims and
   delivery retries: `room_turn_` competing tests and `room_notification_redelivery_and_competing_deliveries_notify_once`.
3. Quoted/email/code/attachment mentions and tool output start nothing (`room_mention_parse_*`,
   `room_origin_*`, `room_transport_smtp_…` quoted case); notice dedupe (`room_notification_*`); a consumed reply
   resumes its wait once (`room_reply_wait_…`, `room_turn_wait_a_matched_intent_admits_no_turn`).
4. Pause/removal/retirement races (`room_pause_competing_*`, `room_membership_competing_*`, `room_retirement_*`);
   worker loss/poison/deadline (`room_turn_` recovery, `room_discussion_limits_deadline_sweep_*`).
5. Scopes/billing/audience/goals/archive (`room_audience_*`, `room_budget_*`, `room_goal_*`, `room_archive_competing_*`).
6. Cycles/branching/last allowance (`room_discussion_limits_*`, `room_budget_competing_reservers_*`).
7. Desk/direct/approval/transport/teardown regressions: their own families in the final gate's full suite.
- Result (B'): CHANGES REQUIRED (medium), `09R-P06-B1-R1-F1` + optional S1.

### Corrections for 09R-P06-B1-R1 (2026-11-28)

| ID | Correction |
| --- | --- |
| F1 | Decision 2 now accepts "both fail whole". Test renamed `room_archive_competing_post_by_the_archiving_owner_fails_one_side_whole_or_neither` → `room_archive_competing_post_by_the_archiving_owner_fails_only_whole`: any failure must be whole (post: "deadlock" and nothing stored; archive: `DatabaseTimeout` and not archived; archived ⇒ nothing pending), including both. Forced rounds ordered on observed lock waits (`waiting_on`: the archive blocked by the principal holder, then the post blocked by holder or archive) instead of sleeps; rounds 0–1 release at once, rounds 2–3 hold 400 ms. Both single-failure branches observed: `archive timed out` (0–1) and `post deadlocked` (2–3). 20/20 runs under a parallel `room_budget_` load (load ~6) pass, 4 of them with a `both failed` round (`logs/b1-r2-owner-race-under-load.txt`). |
| S1.1 | taken: the final completion record will list `begin_part` send count = `Proceed` as unproved |
| S1.2 | taken: `COORDINATION.md` header revision 26 |
| S1.3 | taken: `authentication_comes_from_the_caller_and_never_from_the_message` asserts the application-trust email path (the simulator's) leaves `is_composed` false |

### B1 R2 checks

| Check | Result | Log |
| --- | --- | --- |
| owner race alone | PASS; outcomes archive timed out ×2, post deadlocked ×2, neither ×4 | `logs/b1-r2-owner-race.txt` |
| owner race ×20 under load | 20/20 PASS | `logs/b1-r2-owner-race-under-load.txt` |
| `protocols::email::ingress` | PASS 8 | — |
| `cargo fmt --check` | PASS | — |

## Review 09R-P06-B1-R2 (requested 2026-11-28)

- Artifact digest `7c64f408e1de0fc3d14e9a9f338b3d50c66fb7f1765a78678a5d675ded709d09` (HEAD `a2884c8d`; R1
  `7a97a426…890f`). Manifest `logs/09R-P06-B1-R2.evidence.json` (`37c6df0e…2da8`), validated. Delta from R1:
  `room_lifecycle_e2e_tests.rs` (race test), `adapters/protocols/email/ingress.rs` (test assertion);
  `COORDINATION.md` header (excluded). Coordination r26.
- Result (B'): **PASS** `09R-P06-B1-R2-N1`, no new findings.

## B1 acceptance (2026-11-28)

- Root recomputed `7c64f408e1de0fc3d14e9a9f338b3d50c66fb7f1765a78678a5d675ded709d09`: matches the PASS. Manifest
  validated. **B1 accepted in phase** (uncommitted). C005 items 2–3, C006 r2 and C007 r1 items 1–3 satisfied with the
  dispositions recorded; C005 item 4 and the load proof of item 3 owed to B3. B2 starts on this artifact.

## B2 implementation (2026-11-28)

New file `src/adapters/persistence/workflow/room_journey_e2e_tests.rs` (module `journey` under `room_turn_e2e`);
`verified_person` in `room_integration_e2e_tests.rs` widened to `pub(super)`. Test-only batch.

### B2 mapping (06A)

| Journey clause | Test | Decisive assertion |
| --- | --- | --- |
| 1: person mentions Researcher; Researcher addresses Writer; Writer sees findings; second person replies to Writer without a mention; one thread, correct authors; no direct copies; unmentioned agent idle | `room_journey_two_people_and_two_agents_share_one_thread` | authors/roles in order (owner, Researcher, Writer, colleague, Writer); reply addresses `[(Writer, reply)]`; turns R, W, W completed; Writer's two requests carry the findings and the reply; 0 copies outside the room; bystander model 0 calls |
| 2: one message mentions both; one turn each in order; second sees first; no extra turn | `room_journey_one_message_mentioning_two_agents_runs_them_in_order` | turns exactly [(R, completed), (W, completed)], one discussion; Writer's request carries Researcher's reply; 0 copies |
| 2: competing workers / delivery retries; another thread runs while one waits | `room_turn_competing_workers_admit_each_turn_once`, `room_turn_competing_a_late_worker_after_reclaim_changes_nothing`, `room_notification_redelivery_and_competing_deliveries_notify_once`, `room_reply_wait_an_explicit_answer_resumes_the_turn_and_a_competing_answer_is_ordinary` | (existing) |
| 3: quoted/email/code/attachment/tool-output mentions start nothing; notice dedupe; consumed reply resumes its wait once | `room_mention_parse_*` (13), `room_origin_*` (7), `room_transport_smtp_a_member_is_accepted_…` (quoted reply), `room_notification_exact_recipients_dedupe_and_no_direct_copy`, `room_reply_wait_…`, `room_turn_wait_a_matched_intent_admits_no_turn` | (existing) |
| 4: pause/removal/retirement races; worker loss, poison, deadline | `room_pause_competing_*` (5), `room_membership_competing_*` (8), `room_retirement_*` (8), `room_turn_recovery_*` (3), `room_turn_poison_…`, `room_discussion_limits_deadline_sweep_…`, `room_discussion_limits_competing_deadline_and_publication_settle_one_way` | (existing) |
| 5: cross-unit scopes and billing; lower-level invitee; goal rollup; archive with competing enqueue | `room_budget_*`, `room_audience_*` (8), `room_goal_*` (3), `room_archive_competing_*` (4), `room_lifecycle_*` | (existing) |
| 6: cycles/branching exhaust shared allowance; last-allowance race; unit caps separate | `room_discussion_limits_a_branching_cycle_…`, `room_discussion_limits_successors_past_…`, `room_budget_competing_reservers_for_the_last_allowance_admit_exactly_one`, `room_budget_*_child_under_a_room_root_*` | (existing) |
| 7: desk responders, public desk/private agent, direct privacy, agent direct bindings, approvals, transport, teardown | their families in the B3 full suite | B3 |

### B2 checks (2026-11-28)

| Check | Result | Log |
| --- | --- | --- |
| `room_journey_` | PASS 2 | `logs/b2-journeys.txt` |
| `room_` family (journeys 3–6 mapped tests, B1 tests) | PASS 333, 6 ignored (284.8 s) | `logs/b2-room-family.txt` |
| `cargo fmt --check` | PASS | — |

## Review 09R-P06-B2-R1 (requested 2026-11-28)

- Artifact digest `af2a6a1915450588aca41868d2ea4f732d2165acbbce299afb6217f45652e8ea` (HEAD `a2884c8d`; base B1 `7c64f408…9d09`; test-only delta). Manifest
  `logs/09R-P06-B2-R1.evidence.json`, validated. Coordination r26.
- Result (B'): CHANGES REQUIRED (low), `09R-P06-B2-R1-F1`…`F3` + S1.

### Corrections for 09R-P06-B2-R1 (2026-11-28)

| ID | Correction | Test |
| --- | --- | --- |
| F1 | journey 3 attachment clause now tested: raw multipart through `parse_raw_mime_to_payload` (one attachment, body without the handle), filed, 0 addressees, 0 turns; control (handle in body) opens 1 | `room_transport_an_at_handle_inside_an_attachment_opens_no_turn` |
| F2 | journey 6 goal cap tested: room in a unit under a goal whose total cap is spent → turn `refused` `budget.goal_exhausted`, 0 provider calls. Unit cap: `room_ui_refusals_pause_and_the_discussions_panel` (mapping corrected) | `room_budget_a_spent_goal_cap_refuses_the_room_turn_before_its_provider` |
| F3 | journey 5 delegated work in 08's rollup tested: goal room's agent `channel.call`s a desk; both runs record the goal; `goal_rollup` counts 2 runs, the room's unit and the desk's unit 1 succeeded each, `calls.done` 1 | `room_budget_delegated_desk_work_from_a_goal_room_appears_in_the_goal_rollup` |
| S1.1 | mapping adds `room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit`, the `room_resources_…_refuses_the_turn` tests (journey 5) and the model-prose case in `room_turn_order_reply_addresses_the_next_agent_…` (journey 3) | — |
| S1.2 | the "reply provenance starts no extra turn" clause is credited to journey 1 (Writer's reply answers Researcher's message; exact turn list R, W, W) | — |
| S1.3 | review wait: a room turn stays `active` holding its thread's slot until its run ends, whatever parks the run (question, review); the other-thread case is the question wait in `room_reply_wait_…`. Not separately exercised for a review wait | — |
| S1.4 | `filed_elsewhere` also counts any message filed into another thread since the journey began | journeys |
| S1.5 | journey 7: B3 records each family with its filter and nonzero count | B3 |

### B2 R2 checks

| Check | Result | Log |
| --- | --- | --- |
| `room_` family | PASS 336, 6 ignored | `logs/b2-r2-room-family.txt` |
| `cargo fmt --check` | PASS | — |

## Review 09R-P06-B2-R2 (requested 2026-11-28)

- Artifact digest `2fa4d9bb09ee5d83dbc622bf3e233d177172ad2651995c190d2ceb04178ff7b1`; delta from R1: `room_journey_e2e_tests.rs`, `room_budget_steps_e2e_tests.rs` (two tests),
  `room_transport_e2e_tests.rs` (one test). Manifest `logs/09R-P06-B2-R2.evidence.json`, validated.
- Result (B'): **PASS** `09R-P06-B2-R2-N1`, no new findings (after one transient 502 retry).

## B2 acceptance (2026-11-28)

- Root recomputed `2fa4d9bb09ee5d83dbc622bf3e233d177172ad2651995c190d2ceb04178ff7b1`: matches the PASS. **B2 accepted
  in phase** (uncommitted). B3 (final gate) starts on this artifact.

## B3 implementation (2026-11-28, final gate 06B)

Edits made during the gate (each found by a gate, none changes production behavior except the stylesheet):

| Edit | Found by | File |
| --- | --- | --- |
| Help-text and refusal wording now names rooms (plan 09 regression in two address tests) | DB suite | `address_tests.rs:195`, `address_tests/validation.rs:150`, `pages/profile.rs:185` |
| `fields.truncate(0)` → `fields.clear()`; drop an unneeded `mut` (plan 09 test code) | Clippy | `room_routes_e2e_tests.rs:603`, `room_budget_steps_e2e_tests.rs:681` |
| `assets/app.css` rebuilt (`npm run build:css`): room UI classes `kbd`, `max-h-56`, `max-h-72`, `my-3`, `p-1`, `sm:grid-cols-8` were missing, so parts of the room UI rendered unstyled | Generated CSS is current | `assets/app.css` |
| Goal-cap test doc comment trimmed | — | `room_budget_steps_e2e_tests.rs` |
| `cargo fmt` of the wording fix | Formatting | `address_tests/validation.rs` |
| Member list paging: an ArrowDown past the last option while a scroll-started page load is in flight now moves into that page (`activateFirst` kept on the lookup state, cleared on cancel and on failure). The rebuilt stylesheet's `max-h-*` made the list scroll, so reaching the last option started the load first and the ArrowDown was dropped | Room composer browser protocol (on the rebuilt CSS) | `pages/room_composer.rs` (`loadMore`, `cancelLookup`, `lookupState`) |

Temporary diagnostics were added to `room_budget_history_with_little_left_…` for one suite rerun and then removed
(file restored byte-for-byte from the pre-diagnostic copy).

### B3 checks (2026-11-28)

`scripts/check.sh` with `DATABASE_URL=postgres://mac02@localhost:5432/postgres` (log `logs/b3-check-sh.txt`), then
targeted reruns on the edited code. Toolchain: check.sh's `cargo` (stable) plus `cargo +1.95.0` for focused runs.

| Gate | check.sh | Rerun / disposition |
| --- | --- | --- |
| Formatting, patch whitespace, workflow-sample/integration boundaries and docs, evidence validator, retained evidence, locked fetch, offline compilation, migrations, SQLx metadata, compile tests, conformance inventory, fixture producers, lease budget, memory model preparation, memory backup/restore, OpenBot+memory integration, Doop runner/probe, frontend protocols, deployment and runner tests, local-agent plugin tests | PASS | — |
| Transport abstraction boundary | FAIL | Environmental: `rg` is not on PATH, so the gate's self-test saw a planted violation accepted. With ripgrep 14.1.1 on PATH: self-test and `scripts/transport-boundary-check.sh` PASS |
| Clippy (`-D warnings`) | FAIL, 11 | 2 were plan 09 test code (fixed above). 9 `redundant field names` in files plan 09 never touched (knowledge/scope/delegated-administration tests), pre-existing. `cargo +1.95.0 clippy` also reports `attribution/mod.rs:388` (untouched; toolchain difference). After the fixes: only those 10 remain |
| Generated CSS is current | FAIL | Plan 09 regression, fixed (stylesheet rebuilt); `npm run check:css` PASS |
| Query statistics prerequisites | FAIL | Environmental: this Postgres does not preload `pg_stat_statements` (`unrecognized configuration parameter "pg_stat_statements.track"`) |
| Database-backed suite (isolated network) | FAIL 5389/5 | 2 address tests: plan 09 wording (fixed). `doop_agent_current_preparation_reaches_ready_before_model_io`: pre-existing (HEAD has `PREPARED_AGENT_VERSION` 9, test expects 7). `room_budget_history_with_little_left_…` and `doop_agent_published_editor_approvals_…`: passed alone (`logs/b3-failures-rerun.txt`) |
| Browser protocols using native markup | FAIL 19/1 | `knowledge-browser.mjs` hung 2.5 h at `page.evaluate` during a pending native navigation (no timeout; killed). Plan 09 changed no knowledge page, fixture or test; 3 of 3 PASS alone in seconds |
| Stack budget (2 MiB) | FAIL 5374/20 | No stack overflow ("unrelated to the stack budget"). 13 environmental (`too many clients`, `out of shared memory`: root's own load runs overlapped it on a Postgres shared with another project — a root error, not repeated); 2 address tests from a binary built before the wording fix; 1 pre-existing doop; 4 load timeouts (crash barrier, observer gate, worker ready, reconciliation bound) |
| Stack budget rerun on edited code, nothing else on the database | — | 5392 passed, 2 failed: the pre-existing doop test and `cloudroom_e2e_cut_points_…` (C005 item 4, below). Log `logs/b3-suite-rerun.txt` |
| Memory extracted service suite, memory standalone journey | FAIL | Environmental: system Python 3.9 lacks `tomllib`. With Python 3.13: both PASS (`logs/b3-service-gates-py313.txt`) |
| Attribution extracted service and contracts | FAIL | Environmental: with Python 3.13, fails only on the missing `jsonschema` module. Plan 09 changed nothing under `services/` |
| Attribution browser integration | FAIL | `attribution_sso_browser_real_openbot_password_and_existing_session` fails at stage "independent secure cookies" (the attribution service's own `__Host-attribution` cookie). Plan 09 changed no session, cookie, login or attribution code. Not caused by plan 09; root cause not confirmed |
| Knowledge, memory and attribution production images | FAIL | Unavailable: no Docker daemon |
| Reproducible plugin package | FAIL | Environmental: the package pins its Node runtime; this shell has Node 26.13.1 |
| Managed Doop service | FAIL | Environmental: `DOOP_TEST_UI_CHROME` must name a sandboxed system Chrome |

Room-history flake (`room_budget_history_with_little_left_…`, full suite only): the failing run's diagnostics show turn 7
`cancelled` `room.token_limit` (not a timeout). A passing run's numbers: turn 6 settled 63,000, turn 7 reserved
21,736 + 16,384 = 38,120 of 65,000 left — a wide margin, so a refusal means its preparation saw a different remainder
than the call. Discussions are per human request (`room_enqueue_turns`), the frozen restore is keyed by execution, and
settlement precedes the reply that queues turn 7, so no mechanism was found. Under load it passed 2 of 2 (2 further
copies hit `out of shared memory` at setup), passed in the `room_` family run and in the full rerun with diagnostics
in place. **Unresolved verification gap**: cause not isolated; recorded for review.

C005 item 4 (`cloudroom_e2e_cut_points_…`): the `room_` filter matches `cloudroom_`, so the test runs among ~340 heavy
room tests with 15 s per-wait deadlines while spawning Node peers. It failed with `Elapsed` in the room-family load run
and in the rerun suite, passed in check.sh's suite and alone. The same `Elapsed` failure is in full-suite logs from
before plan 09 (`plan/03-principal-addresses/phases/p04/docs/logs/R5-final-check3.txt`,
`plan/06-delegated-administration/phases/p01/docs/logs/M1-merge-lib-tests.txt`,
`plan/agent-workflow-call/phases/p02/docs/logs/AWC-P02-B1-affected.txt`). Plan 09's only edits on its path are the
room-discussion backstop query in `local_agents/admission.rs` and the `ReachFrom` rename. Disposition: pre-existing
load-sensitive timeout, left unchanged (outside plan 09).

CI entry points: `.github/workflows/ci.yml` and `scripts/check.sh` both add the room composer browser protocol and
`dump_room_browser_fixtures` (also in `check-support.sh`'s fixture list); no other plan 09 entry point differs.

Journey 7 families (S1.5), filter and count in the final-code binary (5,426 tests):

| Family | Filter | Tests |
| --- | --- | --- |
| Desk responders | `channel_reply_binding` | 19 |
| Public desk / private agent | `public_desk_private_agent` | 5 |
| Direct person privacy | `direct_thread` | 40 |
| Agent direct bindings | `agent_direct` | 11 |
| Workflow approvals | `approval_` | 80 |
| Transport delivery | `transport` | 109 |
| Account teardown | `account_teardown` | 4 |
| Room journeys | `room_journey_` | 2 |

Final-code reruns after the edits above (logs in `logs/`):

| Check | Result | Log |
| --- | --- | --- |
| Frontend protocols | PASS 28/28 | `b3-final-suite.txt` |
| DB suite, isolated network, browser fixtures written (code before the composer fix) | 5391 passed, 3 failed: pre-existing doop test; `agent_address_create_competing_builder_claimants_make_one_direct_binding` ("persistence bound elapsed before commit") and `workflow_escalation_origin_native_message_keeps_origin_after_actual_producer_retention`, both load (another worktree's full suite shared the Postgres) and both PASS alone with `room_budget_history_with_little_left_…` | `b3-final-suite.txt`, `b3-final-failures-rerun.txt` |
| Ignored browser fixture producers | PASS | `b3-final-suite.txt` |
| Room UI focused (`room_composer`, `room_ui`, `room_http`) after the composer fix | PASS 5 | `b3-composer-fix-focused.txt` |
| `room-composer-browser.mjs` alone, fresh fixtures | before the fix FAIL (option 21 not selected after paging); after PASS 3/3 | — |
| All 14 browser protocol files, final-run fixtures with fresh room fixtures | PASS 20/20 | `b3-browser-protocols.txt` |
| Generated CSS is current; `npm run check:css` | PASS | — |
| `cargo fmt --check`, `git diff --check` | PASS | — |
| Clippy | only the 10 pre-existing errors in untouched files | — |

The composer fix changes only the script embedded in one page; the DB suite was not rerun after it (the page's
render tests, its browser protocol and the full browser set cover it).

`knowledge-browser.mjs` hang (flagged, per user 2026-11-28 "if it's unrelated we can flag and continue, we'll fix in
separate session"): it hung at `page.evaluate(... requestSubmit())` during a pending native navigation twice, each
time inside the 14-file parallel browser run (check.sh, then the final rerun with a 15 min per-test timeout). It passed
alone 6 of 6, paired with the room composer test 3 of 3 on current fixtures, and in the last full 14-file run.
Plan 09 changed no knowledge page, fixture or test. Unrelated, intermittent, open for a separate session.

Unproved by tests (stated, not exercised): the review-wait half of S1.3 (a room turn holding its thread's slot while
its run waits for a review; the question-wait case is tested), and the B1-R1 S1.1 note on `begin_part`'s send count
versus `Proceed`. The room-history load failure above remains an unresolved verification gap.

## Review 09R-P06-B3-R1 (requested 2026-11-28)

- Artifact digest `9f656e95f494017d7f69ca2c80aaa103a4a4d07c3928106d65b89c8453efff62` (base `a2884c8d`, uncommitted;
  exclusions: phase docs p01–p06, `COORDINATION.md`, `.trail/learnings`). Delta from B2-R2: B3 edits table above.
  Manifest `logs/09R-P06-B3-R1.evidence.json`, validated (PASS 4, FAIL 5 with dispositions, NOT EXERCISED 1).
  Coordination r26. Root's build cache `target-b3/` moved out of the worktree before freezing (not part of the
  artifact).
- Result (B'): CHANGES REQUIRED (medium), `09R-P06-B3-R1-F1`…`F3` + S1; note `09R-P06-B3-R1-N1`.

### Corrections for 09R-P06-B3-R1 (2026-11-28)

| ID | Correction | Evidence |
| --- | --- | --- |
| F1 | Completion record now names the room-history open gap, the knowledge-browser flag, C005 item 4's disposition (cause not isolated, waits unchanged), the unexercised review-wait and `begin_part` items, and that 5391/5394 predates the composer fix | `06-integration-and-final-verification.md` |
| F2 | The engine-wait failure dump (`Deployment::diagnostics`, shared by every scripted engine test) now lists every `model_usage_calls` row: root, run, execution, request, reserved input/output, settled input/output, requested and settled times. A repeat shows a lapsed attempt's second reservation, if any. SQL checked against the migrated schema; 69 `room_budget_history`/`room_turn_e2e` tests PASS. The flake stays an open gap | `message_ingress_tests.rs` `diagnostics`; `logs/b3-r2-history-focused.txt` |
| F3 | Composer browser test made deterministic: the stub server holds next-page answers until the test releases them. Three cases: (a) a new `@h` lookup during a held page — the abandoned page's members never appear and the new list's first option stays selected; (b) ArrowUp during a held page — the page is appended and the selection stays at option 19; (c) a page load started by scrolling to the end, then ArrowDown during it — the selection moves into the page. PASS 3/3; against the pre-fix composer script it FAILS at (c) (option 21 not selected) | `logs/b3-r2-composer-browser.txt`, `logs/b3-r2-composer-browser-prefix.txt` |
| S1.1 | ArrowUp now withdraws a waiting ArrowDown (`move` clears `activateFirst`), tested by case (b) | `room_composer.rs` `move` |
| S1.2 | Not done: the attribution SSO test was not run at `a2884c8d` in a clean worktree; "not plan 09" stays an inference | — |
| S1.3, S1.4 | Recorded for the separate knowledge-browser session: check.sh's browser `node --test` has no timeout; the `room_` filter also selects `cloudroom_` tests | — |

The fixture's member list does not overflow (20 options in 144 px), so a programmatic scroll produces no scroll event;
case (c) dispatches the event after setting `scrollTop`. A first page replacing a scrolled list can itself fire a
scroll event that starts the new lookup's next page (seen with `@h`): legitimate paging for that lookup, not asserted
against.

### B3 R2 checks

| Check | Result | Log |
| --- | --- | --- |
| `room-composer-browser.mjs` (fresh fixtures), 3 runs | PASS 3/3 | `b3-r2-composer-browser.txt` |
| Same test against the pre-fix composer script | FAIL at the kept ArrowDown (expected) | `b3-r2-composer-browser-prefix.txt` |
| Room UI focused (`room_composer`, `room_ui`, `room_http`) | PASS 5 | `b3-r2-composer-focused.txt` |
| `room_budget_history`, `room_turn_e2e` | PASS 69 | `b3-r2-history-focused.txt` |
| `cargo fmt --check`, `git diff --check` | PASS | — |
| All 14 browser protocol files, fresh room fixtures | PASS 20/20 | `b3-r2-browser-protocols.txt` |

## Review 09R-P06-B3-R2 (requested 2026-11-28)

- Artifact digest `356f6c9ba75723dc2395ca8f7683d570a564392b8cceb7b50807b6cb349c46b3`; delta from R1:
  `room_composer.rs` (`move`), `room-composer-browser.mjs` (held pages, three cases), `message_ingress_tests.rs`
  (`diagnostics` model usage), `06-integration-and-final-verification.md` (completion record). Manifest
  `logs/09R-P06-B3-R2.evidence.json`, validated. Coordination r26.
- Result (B'): **PASS** `09R-P06-B3-R2-N1`, no new findings (reviewer reran the composer test 5/5,
  `logs/b3-r2-reviewer-composer-runs.txt`; the R2 composer log holds one run of the three root ran).

## B3 acceptance and p06 acceptance (2026-11-28)

- Root recomputed `356f6c9ba75723dc2395ca8f7683d570a564392b8cceb7b50807b6cb349c46b3`: matches the PASS. **B3 accepted
  in phase; p06 accepted in phase** (uncommitted). Coordination r27: C005 items 2–4, C006 r1/r2, C007 r1 answered.
- Open and recorded (not blocking): room-history `room.token_limit` flake (diagnostics now in the failure dump);
  knowledge-browser hang (user: flag, fix in a separate session); pre-existing cloudroom timeout; attribution SSO
  browser failure (cause unconfirmed); failed-page-load reset has no browser test; gates unavailable here (Docker images,
  `pg_stat_statements`, Doop Chrome, pinned plugin Node, attribution `jsonschema`).
- Next: `trail check`, commit plan 09 on `plan08_ph1`, then start `plan/10-blueprints/`.
