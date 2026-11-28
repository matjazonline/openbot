# 09R-P04 — Scopes, budgets and goal lifecycle

Current state (2026-11-26): p04 accepted in phase at `727dabd7…5c58` (B2-R2 PASS); coordination r22.

## Identity

- Plan/phase: `plan/09-rooms/` phase `p04` (`04-scopes-budgets-and-lifecycle.md`), ID prefix `09R-P04`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p04/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5, `/model` reports effort `high`; root authorship
  authorized by the user). Reviewer B: Fable 5.2/high (the user's "reviewer should be fable5.2/high"), agent
  `a89138fa98232f545`, continued from p03.
- Worktree/branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, `plan08_ph1`, HEAD `a2884c8d`.
- Starting point: p03 accepted in phase at `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`
  (uncommitted, on p01+p02 on `a2884c8d`). Review base = that artifact.
- Preserved pre-existing changes: the whole p01 + p02 + p03 diff and their uncommitted learnings.
- Snapshot exclusions: `plan/09-rooms/phases/p04/docs plan/09-rooms/phases/p03/docs plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`.
- Scratch DBs: `openbot_p09p01_mac02`, `openbot_p09p01_mac02_test` (reused; sequential phases).
- Authorizations: user "p01 then continue in order"; no commit authorization.

## Coordination

- Authority `plan/09-rooms/COORDINATION.md`, checked at revision 18 (pinned `logs/coordination-r18.md`); registered at r19.
- Notices targeting p04: none. Plan-wide r1 instructions apply. 09R-C003 r3 targets p03/p05 only.

## Requirements

`plan/09-rooms/04-scopes-budgets-and-lifecycle.md` batches 04A (scope and audience), 04B (shared limits and cost
attribution), 04C (goals, archive and deletion); README design and verification protocol; AGENTS.md (competing
claimants, stack budget, focused-then-final verification).

## Batches (planned)

- B1 = 04A + 04B (scopes, resources, audience; unit attribution and the discussion token allowance).
- B2 = 04C (goals, archive, lifecycle).

## Gate 09R-P04-D1 (B1 decisions)

- r1 (2026-11-26): decision text pinned at `logs/09R-P04-D1-r1-decision-text.md` (D1.1 scopes unchanged; D1.2 room
  reach for agent-owned resources; D1.3 roster-aware thread audience; D1.4 channel.call unchanged; D1.5
  attribution unchanged; D1.6 derived discussion token allowance 32,000, rig/Jev refusal, 4,096 room output cap,
  enqueue `room.token_limit`, local-agent refusal, lock order; D1.7 inspection read). Sent to B for the gate.
- 04C decisions get gate 09R-P04-D2 before B2.
- r1 review: `09R-P04-D1-R1-N1` CHANGES REQUIRED — F1 (high: input unbounded), F2, F3 (medium), F4, F5 (low); S1, S2.
- User decision (2026-11-26): discussion allowance **128,000** tokens ("128,000 (Recommended)"), replacing the plan's
  proposed 32,000, after B's reservation measurement (`logs/d1-r1-reviewer-reservation-sizes.txt`).
- r2 (2026-11-26): `logs/09R-P04-D1-r2-decision-text.md` — F1 room call bound (input 24,576 / output 4,096 via
  `policy()`, history trimmed, mandatory overflow `agent.budget`); F2 token refusal stops the discussion (queued
  turns refused, turn reason `room.token_limit`, enqueue agrees via the minimum reservation, stop_reason meaning
  defined); F3 `jev.evaluate`/`local_agent.run` refused at admission under a room root (`room.step_unsupported`),
  runtime backstops kept; F4 claims corrected; F5 verification additions; S1 adopted (separate statements, check
  before park, company-row lock reasoning, trace required); S2 adopted (resolved room bound, no model code, I5).
- r2 review: `09R-P04-D1-R2-N1` CHANGES REQUIRED — R2-F1 (medium: the 24,576 bound leaves ~8 KB effective, the
  learning and the user's choice used the wrong figure), R2-F2 (low: stop mechanism inconsistent), R2-S1.
- User decisions (2026-11-26), after the R2-F1 correction was put to them: no room-specific per-call cap ("why we
  need max per room - our limitation is model/agent context and if we have more messages we take last few and
  later we can create compaction"; then "no room cap, history trimmed to fit..."); allowance stays 128,000.
  A `max_context_tokens` field on the model config was discussed and left as a possible later change (not p04).
- r3 (2026-11-26): `logs/09R-P04-D1-r3-decision-text.md` — calls use the agent's ordinary limits; history trimmed
  to `min(model limit, remaining allowance)` frozen at preparation; token refusal stops the discussion through
  `cancel_room_turns` + new state `exhausted` (no `stop_reason` inference; enqueue writes no stop_reason and no
  token pre-check); Jev supported with the same check; `local_agent.run` refused at admission; `RoomCapture` enum;
  R2-S1 verification items adopted.
- r3 review: `09R-P04-D1-R3-N1` CHANGES REQUIRED — R3-F1 (medium: stop at preparation on an estimate), R3-F2 (low:
  `room_tokens_left` must be restored, not re-read), R3-S1.
- r4 (2026-11-26): `logs/09R-P04-D1-r4-decision-text.md` — `request_limit = min(policy, max(left, mandatory +
  output))` so preparation never fails or stops on the allowance; reservation check is the single stop site;
  `room_tokens_left` read once before the recall plan, carried on the history section, overlaid by `restore_on`;
  only history steps carry it; enqueue fallback `room.discussion_closed`; D1.7 shows `exhausted` and labels
  remaining allowance; test assertion guidance from R3-S1.
- **r4 PASS** (`09R-P04-D1-R4-N1`, sha256 `f6810a7f…2a50`). R4-S1 adopted for implementation: drop "read by enqueue"
  from the accounting claim; add the floor test (left between the doubled estimate and the actual reservation:
  the call runs); saturating `allowance − use`; one trimming test with a memory-binding agent.
- Carried to the B1 review by B: the lock trace (incl. whether run completion takes the company row), whether
  the two-reserver race is real or a declared stand-in, real request sizes under trimming.

## B1 implementation (04A + 04B)

Status: started 2026-11-26 on gate r4.

### B1 implementation record (2026-11-26)

Changes (on p03's artifact):
- Migration: `room_discussions.state` + `exhausted`; index `model_usage_calls_root`; functions
  `room_discussion_token_allowance()` (128,000), `room_discussion_of_run`, `room_discussion_token_use`;
  `room_enqueue_turns` refuses targets of a non-open discussion with `COALESCE(stop_reason,'room.discussion_closed')`;
  `agent_history_preparation_valid` accepts `room_tokens_left` exactly for runs under a room root and checks
  `request_limit = LEAST(131072, left)` or the empty-history floor (this strict SQL reader rejected the first cut:
  every room agent.run failed `agent.unresolved` "invalid or changed frozen agent preparation").
- D1.2: `unit_resources::ReachFrom {Agent, Unit}`; `CaptureScope.room: Option<RoomCapture {Turn, UnderRoot}>`
  (admission from the `RoomTurn` claim; channel.call child from `room_under_root_on`); agent_edges checks the
  agent start and, for `Turn`, the room unit start.
- D1.3: `knowledge::thread_readers_on` unions current person `room_members` for the thread's channel.
- D1.6: `token_budget::{discussion_on, room_tokens_left_on, DiscussionTokens}` (lock discussion of the run's root
  `FOR NO KEY UPDATE`, sum in a second statement, stop via `cancel_room_turns(...,'room.token_limit')` + state
  `exhausted`); called in `checkpoint_models::reserve_on` (after the root refusal branch, before exhaustion/park/
  charge) → `WorkflowModelAdmission::RoomTokenLimit` → `ExecutionFailure::RoomTokenLimit` → `agent.room_token_limit`;
  in Jev `admit_on` → `JevAdmissionResult::RoomTokenLimit` → `jev.room_token_limit`. `PreparedAgent.room_tokens_left`
  (serialized only when set), `with_room_tokens_left`, `history_budget` limit `min(policy, max(left, floor))` with
  floor = mandatory + empty-seed history + output; set in `candidate_on` for history steps under a room root;
  `restore_on` overlays the saved value. Implementation note vs gate r4 "read once before the recall plan": the
  value is read in `candidate_on`, which the recall plan and the freeze both call in separate transactions; the
  freeze's read is what is frozen and later entries restore it. Between the two reads only the same root's
  reservations can lower it; the floor keeps preparation from failing, so a recall pack sized on the earlier read
  can only shorten history. Recorded for B.
- `AppError::RoomStepUnsupported` (`room.step_unsupported`; classify → Refused, HTTP 400, channel.call
  destination refusal, inbound/publication mappings); closure refuses a reachable `local_agent.run` when `room` is
  set; dispatch backstop in `local_agents/admission.rs::run_on`.
- D1.7: `RoomDiscussion`/`RoomDiscussionTurn` entities, `ChannelRepository::room_discussions` (+5 doubles),
  `room_turns::room_discussions` read, `ChannelUseCases::room_discussions` (room readers only).
- Environment: disk full mid-batch ("No space left on device"); removed this worktree's `target/debug/incremental`
  (34 GB build cache) to continue.

Tests added (all pass, logs under `logs/b1/`):
- unit: `room_budget_history_is_trimmed_to_what_the_discussion_has_left`,
  `room_budget_a_remainder_below_the_mandatory_estimate_still_prepares_with_empty_history` (floor),
  `room_budget_only_a_room_agent_run_carries_the_remainder_in_its_preparation`,
  `message_admission_classifies_by_producing_condition` (+ `room.step_unsupported`).
- DB: `room_budget_a_local_agent_step_is_refused_under_a_room_discussion` (closure, Turn and UnderRoot).
- e2e (production engine): `room_budget_a_call_that_cannot_fit_stops_the_discussion_before_its_provider`,
  `room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit` (also unit attribution),
  `room_resources_an_agent_resource_the_room_cannot_reach_refuses_the_turn`,
  `room_audience_a_lower_level_member_who_never_posted_bounds_the_turn`,
  `room_budget_competing_reservers_for_the_last_allowance_admit_exactly_one` (declared stand-in).

### B1 verification mapping (criterion → test, decisive assertion) and gaps

- 04A.1 scopes / memory write unit = room unit → `room_scopes_one_agent_in_rooms_of_two_units_works_in_each_rooms_unit`
  (each run's only `write` scope is its room's unit; `personal` = agent). Stand-in: scope rows, not a memory write/
  search against the memory service (that path reads exactly these rows, `rows_on`/`knowledge_units_on`).
- 04A.2 / D1.2 → `room_resources_an_agent_resource_the_room_cannot_reach_refuses_the_turn` (skill in the agent's
  placement unit, a sibling of the room's: turn `refused`/`admission.resource_outside_unit`, no run; moved to root →
  next turn completes). Desk behaviour: existing `unit_resource_selection_admission_agent_two_placements_reach_both_on_any_desk`
  (regression run). Model-connection variant of the same check: shares the code path (`ReachFrom`), not separately tested.
- 04A.3 / D1.3 roster-aware audience → `room_audience_a_lower_level_member_who_never_posted_bounds_the_turn`
  (ceiling 2 with the never-posting L2 member, 9 without).
- D1.6 allowance stop (rig) → `room_budget_a_call_that_cannot_fit_stops_the_discussion_before_its_provider`
  (second provider saw 0 requests; turn `cancelled`/`room.token_limit`; discussion `exhausted`/`room.token_limit`;
  D1.7 read: turns 2/14, settled ≥ 120,001, reserved 0, left = 128,000 − settled; new human request → new
  discussion, answered, `closed`).
- D1.6 history trimming + floor + field presence → the three unit tests above (exact-fit limit, one-less refuses
  the exchange, floor for remainders below the mandatory estimate, recall share below `MIN_RECALL_TOKENS`, field
  absent off rooms, refused on tool-free steps).
- D1.6 local agents → `room_budget_a_local_agent_step_is_refused_under_a_room_discussion` (Turn and UnderRoot refuse
  `RoomStepUnsupported`, None does not) + classify maps it to `room.step_unsupported`.
- D1.6 competing claimants → `room_budget_competing_reservers_for_the_last_allowance_admit_exactly_one` (declared
  stand-in: production `discussion_on` + a reservation row per transaction; second waits on the row, then
  `Refused`; one unsettled row; `exhausted`; an unsettled reservation stays charged so a later 1-token call is refused).
- 04B.1 unit attribution → `room_scopes_…` (`model_usage_calls.unit_id` = room unit for both rooms).

Declared gaps for the B1 review (not yet exercised):
- G1 audience after preparation: a lower-level member added mid-run (next `agent.run` call refused
  `KnowledgeRelease` before the provider), removal after preparation, and `room_audience_competing_*` races with
  publication / notification / file delivery. Mechanism is the existing `audience_on`/reader paths over the now
  roster-aware reader set; no new test yet.
- G2 Jev under a room root (`jev.room_token_limit`) — code path added, no test.
- G3 nested model work (`workflow.call`/`channel.call` children under a room root count toward the allowance) — by
  construction (sum over `root_run_id`), no test; `channel.call` delegation return-only (D1.4) — no new test.
- G4 local-agent dispatch backstop and native MCP not startable from a room run — no test.
- G5 enqueue onto a non-open discussion (`room.discussion_closed` / stop_reason) — no test.
- G6 inspection use-case authorization (non-reader gets not found) — no test.
- G7 stack budget run (the SQL/Rust allowance agreement is now asserted in the competing test).

### B1 checks and freeze (2026-11-26)

- Scratch DBs dropped, recreated, migrated: `logs/b1/migrate.txt` PASS. `sqlx prepare --check -- --lib`: PASS.
  `fmt --check`: PASS.
- clippy `--all-targets -D warnings`: 12 pre-existing errors in 9 files p04 does not touch (p03's recorded set);
  p04's own two (type complexity, auto-deref in `room_budget_e2e_tests.rs`) fixed. Lib-only: 1 pre-existing
  (`http/attribution/mod.rs`).
- Regression (11 families, 998 tests): run 1 hit the stale shared test DB (`VersionMismatch`, 57); reset; run 2: 997
  passed, 1 known unrelated (`doop_agent_current_preparation_reaches_ready_before_model_io`).
- Stack budget `room_` at 2 MiB on the final tree: 255 passed.
- Freeze: `snapshot.sh` with the recorded exclusions → base `a2884c8d`, digest
  `ca7bcc2ce9853d11e78b2e163ba65f415ec8cfbc55700def541c7065d465adc1` (`logs/b1-snapshot.txt`). Coordination r20
  pinned `logs/coordination-r20.md` (sha256 `a6971f61…2004`). Manifest `logs/09R-P04-B1-R1.evidence.json` validated
  (6 PASS, 4 FAIL as explained). Review 09R-P04-B1-R1 requested from B.

### B1-R1 corrections (round 2, 2026-11-26) — for recheck 09R-P04-B1-R2

Review 09R-P04-B1-R1 (note N1): F1 (medium, test gaps) and S1 (optional). All addressed in one round.
Author: root as A (Opus 5.5); the G1 audience tests were written by a fork of root (same role, same context).

**Code changes**
- S1 "a non-token stop is reported as the token limit": `token_budget::DiscussionTokens::Stopped` — a discussion
  that is not open and whose `stop_reason` is not `room.token_limit` (deadline, pause, cancellation). Rig
  `reserve_on` → `End::Rollback(Admission::OwnershipLost)`; Jev `admit_on` → `Err(Execution(OwnershipLost))`.
  Only an allowance stop (`Refused`) gives `agent.room_token_limit` / `jev.room_token_limit`. `TOKEN_LIMIT`
  const replaces the two literals.
- **D1.3 implementation correction (defect found by the new tests; decision unchanged).** D1.3 rests on "an
  internal room entry is not a release (`knowledge_message.sql:33-37`)". That premise was false: room-turn runs
  inherit `delivery_policy = deliver` from the posting intent and room messages have audience
  `external_conversation`, so a room reply was judged as a `reply` release (sender email + thread parties),
  and the completion's second check against the frozen `ReplyInternal` recipient (no address) matched no
  principal → PUBLIC. Any room reply from a run whose content was above public failed
  `knowledge.audience_below_content` (turn `failed`/`room.run_failed`), whoever the members were (control test
  below). Fix in the one owner, `knowledge_message.sql`: a `reply` whose source association is on a
  `kind='room'` channel is `internal` clearance (destination = content), never `email`/`thread`. This makes D1.3
  true as decided: the room's readers see the entry through their live levels (UI redaction, notice guard).
  Rejected: admitting room-turn runs `in_app_only` (broke the reply-proposal guard "channel response proposal
  requires its exact action and approval": the frozen action carries the intent's policy; all room families
  stalled). Regression of every release consumer: `logs/b1r2/release-regression.txt`.
- Test fixture: `Deployment` always seals credentials (`CredentialCipher::for_test`), as production does (Jev
  admission opens the connection; before, only the memory variant had a cipher).
- Test helpers (no behaviour): `own_workflow` (generalised from `ask_back_workflow`), `room_ready_output`,
  `agent_with_tools` (`scripted_agent`/`sending_agent` call it), `Deployment::publish_company_workflow`
  (extracted from `bind_source`), `room_turns::expire_discussion_on` made `pub(super)` for the race test.
  `ScopeRow` is now a `FromRow` struct (S1).

**New / extended tests → F1 items** (decisive assertions)
1. G1 audience after preparation (`room_audience_e2e_tests.rs`):
   - `room_audience_a_lower_level_member_added_after_preparation_refuses_the_next_call` — held tool call; content
     → L5 and an L2 member joins (`change_room_roster`); provider sees 1 request; attempt
     `knowledge.audience_below_content` with levels (5, 2); nothing published; ceiling stays frozen.
   - `room_audience_a_reply_prepared_before_a_lower_member_joined_is_restricted_to_them` — reply published with
     `messages.access_level` 5; restricted (empty body/attachments) in the L2 member's `get_thread_history`, full
     for the owner; `room_mention_notification_can_view` false for the member (no notification body).
   - `room_audience_a_reply_above_public_in_an_owner_only_room_is_published` — control for the D1.3 correction.
   - `room_audience_a_member_removed_after_preparation_reads_nothing_and_their_notice_is_withdrawn` — removal mid-
     run: ceiling unchanged, mention no longer resolves, read errors; removal after an addressed reply: notice
     visibility true → false, roster row gone.
   - `room_audience_an_over_level_attachment_is_neither_in_the_room_runs_context_nor_delivered_to_the_lower_member`
     — L5 agent entry with an attachment: absent (body and filename) from the captured request; restricted with no
     attachments for the L2 member; the owner still gets the file.
   - `room_audience_competing_membership_and_publication_keep_every_message_to_its_readers` — four milestones
     (provider held / proposal / decision / published), L2 member added at each on its own connection; every
     over-level message restricted for them and no notice viewable. (c) file delivery: no producer — no workflow
     output carries files (`grep attachment src/application/workflow/` → only `jev_assets.rs`, Jev input).
2. G2 Jev → `room_budget_a_jev_desk_child_under_a_room_root_is_refused_before_its_provider`. An agent's own
   workflow is provisioned and may not declare resource slots ("A provisioned workflow cannot declare resource
   slots"), so Jev reaches a room only via a desk child: no invocation, no reservation for the child; turn
   `cancelled`/`room.token_limit`; `exhausted`; child attempt code `jev.room_token_limit` (observed 3/3).
3. G3 nested + model-only (`room_budget_steps_e2e_tests.rs`):
   - `room_budget_model_only_steps_under_a_room_root_count_toward_and_are_refused_by_the_allowance` (`ai.classify`,
     `decision.agent`): counted (one usage row on the root = inspection `tokens_settled`), then refused (provider
     0, `cancelled`/`room.token_limit`, `exhausted`).
   - `room_budget_a_workflow_call_child_under_a_room_root_counts_toward_and_is_refused_by_the_allowance`: the
     child's usage row is on the root with `run_id ≠ root`; refusal happens in the child.
   - `room_budget_a_channel_call_child_under_a_room_root_counts_toward_and_is_refused_by_the_allowance`: desk child
     (UnderRoot capture) charged to the root (3 rows, 1 the child's) and counted; with 115,000 reported by the
     caller the desk child's call is refused (desk provider 0) and its attempt records `agent.room_token_limit`
     (3/3); also D1.4 (the caller's next request carries the desk's answer, not the desk's system prompt) and the
     second entry (`child_parked` then re-entry with the frozen `room_tokens_left`).
4. History (`room_budget_history_e2e_tests.rs`):
   - `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` — 5 long answers, then
     ~65,000 left: `request_limit = room_tokens_left`, seed > 0 and `omitted_eligible` > 0, newest kept and oldest
     absent in the captured request, real reservation ≤ left.
   - `room_budget_a_remainder_between_the_real_reservation_and_the_estimate_still_runs_the_call` — band case:
     `request_limit` (floor) > left, empty seed, call runs, real reservation ≤ left.
   - second entry restore: in the channel.call test (above); `message.send` does not park the step, a desk call does.
5. Races, crash/retry (`room_budget_race_e2e_tests.rs`, declared stand-in: production `discussion_on` behind the
   company row on a reopened discussion; the sweep/pause are the production functions):
   - `room_budget_competing_refusal_and_deadline_sweep_end_the_discussion_once` — both orders on two connections;
     refusal first → sweep waits, finds nothing; sweep first → reserver waits, gets `Stopped`, state
     `expired`/`room.deadline`.
   - `room_budget_competing_refusal_and_pause_end_the_discussion_once` — refusal first → pause waits then commits,
     discussion stays `exhausted`; pause first → `cancelled`/`room.paused`, reserver `Stopped`, never rewritten.
   - `room_budget_a_crashed_reservation_stays_charged_and_a_retry_reserves_anew` — left drops by exactly the crashed
     30,000, then by the retry's 40,000; one token over refuses and stops; a refusal reserves nothing.
   - The stand-in's misleading crash comment (`:561`) is replaced; the test now uses the shared `reopened` fixture.
6. Run codes: `room_budget_a_room_token_refusal_fails_the_agent_step_with_its_own_code` (rig mapping, unit) plus
   the engine child codes in items 2 and 3 (`jev.room_token_limit`, `agent.room_token_limit`).
7. Attribution: `room_resources_…` asserts the turn of an agent placed in `billing` is charged to the room's
   `support`; `room_scopes_…` asserts `goal_unit_id` NULL (no goal in B1; 04C freezes the discussion goal) and the
   ancestor roll-up (`unit_spend` day rows: each unit its own room's tokens, root = both). Ancestor *cap*
   enforcement reads these rows (Plan07 unit-budget families); not re-tested here.
8. Resources: `room_resources_…` now also moves the skill back out → next turn refused
   `admission.resource_outside_unit`; new `room_resources_a_model_connection_the_room_cannot_reach_refuses_the_turn`
   (model connection in `billing` with the agent placed there: support room refused with no run, billing room
   answers).

**Dispositions (non-blocking)**
- D1.4 delegation return-only: asserted in the channel.call test (item 3).
- G4 dispatch backstop (`local_agents/admission.rs` `run_on`): unreachable while capture refuses every
  `local_agent.run` under a room root (`room_budget_a_local_agent_step_is_refused_under_a_room_discussion`, Turn and
  UnderRoot); a direct call needs a room-rooted local-agent run that capture prevents creating. Kept as defence in
  depth, untested. Native MCP: a local-agent capability, so unreachable for the same reason.
- G5 enqueue onto a non-open discussion: added to
  `room_discussion_limits_successors_past_the_deadline_or_the_allowance_are_recorded_not_queued` — inherited
  `exhausted`/`room.token_limit` → successor `refused`/`room.token_limit`; `closed` with no stop reason →
  `refused`/`room.discussion_closed`.
- G6 inspection use-case authorization: carried to p05 with the D1.7 rendering notice (the use case gets its first
  caller there; the non-reader test goes with it).
- G7: not a gap — `logs/b1/stack-budget.txt` (255 passed) ran on the B1 tree.
- S1 implementation note: the freeze's read of `room_tokens_left` is the one kept (the recall plan may size on an
  earlier read; a lower second read only shortens history). Contract wording amended here.
- S1 record wording: clippy has 10 pre-existing lint sites in 9 files (not 12); `regression-2` predated the last
  source writes — superseded by this round's runs.

**B1-R2 checks and freeze (2026-11-26)** — logs `logs/b1r2/`
- `room_` family: 272 passed (`room-family-1.txt`); new/changed tests twice more, 26/26 each; changed G5/channel.call
  tests after the last edit: PASS; stack budget `room_` at 2 MiB: 272 passed.
- Release consumers (knowledge, channel_reply, message_, release): 1069 passed, 1 known unrelated
  (`doop_agent_current_preparation_reaches_ready_before_model_io`).
- Deployment users (role, provisioning, schedule, delegated, public desk, relay, unit archive, agent_history, Jev,
  local agent, memory, token budget): 970 passed; the known unrelated one; and
  `agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor` once under
  load (its worker subprocess exited before ready) — passes alone 3/3 (`process-crash-rerun.txt`); recorded as an
  intermittent under parallel load, not shown to be related.
- `check --offline --all-targets`: 0 warnings. `sqlx prepare --check -- --lib`: exit 0 (same unused-query warning as
  B1). `fmt --check`: PASS. clippy `--all-targets`: only the 10 pre-existing sites in 9 files. Migration unchanged
  this round.
- Freeze: base `a2884c8d`, digest `6543a6214045b10d756d3656c6eae0414af6768e0fb163ec0706f187cb81c265`
  (`logs/b1r2-snapshot.txt`), same exclusions; coordination r20 unchanged (sha256 `a6971f61…2004`). Manifest
  `logs/09R-P04-B1-R2.evidence.json` validated (8 PASS, 3 FAIL as explained). Recheck 09R-P04-B1-R2 requested.
- New learning (uncommitted): `.trail/learnings/2026-11-26-a-reply-into-a-room-thread-mac02.md` (l-6533fcf5).

### B1 acceptance (2026-11-26)

- Recheck `09R-P04-B1-R2` PASS (`09R-P04-B1-R2-N1`) for digest
  `6543a6214045b10d756d3656c6eae0414af6768e0fb163ec0706f187cb81c265`; root recomputed the same digest with the
  recorded exclusions. `-R1-F1` resolved, `-R1-S1` adopted; no actionable finding open. The D1.3 correction was
  judged within the decision (gate not reopened).
- **B1 accepted in phase** (uncommitted, base `a2884c8d`). Coordination r21 (`logs/coordination-r21.md`, sha256
  `1e2432ba…959b`): 09R-C004 r1 to p05 (inspection rendering, G6 test, pause routes, recipient-level checks for room
  transport).
- `09R-P04-B1-R2-S1` (optional) dispositions, done in B2's batch so they are reviewed with it: fix the two stale
  comments in `room_audience_e2e_tests.rs` (control test, `verify_owner`); assert each raced reply's
  `access_level = 5`; make the run-code assertions at `room_budget_steps_e2e_tests.rs` require a non-empty list
  where observed deterministic (3/3) or keep them observational with the R3-S1 reason; name the
  `attempt_failures`/`outcomes` tuples. A level change racing a reply and the removed-poster case
  (`room_audience_*` "removal of a member who had posted keeps lowering that thread's audience") are added in B2.
  The memory-binding trimming engine test from the r4 plan is carried to p06's final gate as a declared gap (the
  recall share is covered by the unit test `room_budget_history_is_trimmed_to_what_the_discussion_has_left`).

## Gate 09R-P04-D2 (B2 decisions, 04C)

- r1 (2026-11-26): decision text pinned at `logs/09R-P04-D2-r1-decision-text.md`. D2.1 `room_discussions.goal_unit_id`
  set once by the first admitted turn that records a goal (live/fixed triggers reused), inherited ahead of thread and
  chain via a new `GoalSources.discussion`; D2.2 open work adds open discussions on subtree rooms and open discussions
  on a subtree goal (elsewhere = not cancellable), no new lock (company row / channel gate already order every room
  writer); D2.3 cancel-and-archive cancels runs, then subtree room turns and discussions `unit.archived`; D2.4
  `room_enqueue_turns` refuses `unit.archived`, `pause_on` refuses `UnitArchived`; D2.5 restore never replays and keeps
  pause; D2.6 retirement/delete/teardown unchanged. Review 09R-P04-D2-R1 requested from B.
- B2 batch scope also carries the `09R-P04-B1-R2-S1` dispositions listed under B1 acceptance.
- r2 (2026-11-26): review `09R-P04-D2-R1` CHANGES REQUIRED (low): `-F1` cancel order lost `unit.archived` on the
  working turn; `-F2` lock trace missing from the text, no stopper pairs, inbound race not on the real commit, batch
  checks unlisted; `-S1` optional. r2 at `logs/09R-P04-D2-r2-decision-text.md`: D2.3 turns before runs (three turn
  shapes, pending reply refused, lock-order argument); D2.2 publication trace and stop-path wording; D2.1 BEFORE
  INSERT guard, delete guard names discussions, two-goal case accepted as 08's rule (S1 freeze-none declined, reason
  in text); `open_work_text` copy; verification adds real-inbound race, sweep/pause pairs, batch checks. S1
  "elsewhere blocks ≤15 min" accepted as 08's shape. Recheck 09R-P04-D2-R2 requested.
- r2 PASS (`09R-P04-D2-R2-N1`, sha256 `eb2649df…e4ab`, coordination r21). `09R-P04-D2-R2-S1` dispositions: (1)
  correction adopted — the pending reply after cancel-and-archive is refused by the room fence (turn no longer
  `active`, `room_reply.rs:229-243` → `RoomFence::Refused`, decision `failed`/`AuthorityRevoked`,
  `channel_reply_publish.rs:122-124`), not by an archived-unit check on publication; no such check is added (08 desk
  replies still publish after an archive); the held-reply test asserts the fence refusal. [Superseded at B2-R1-F1: no B2 test reached a
  publication then; the fence refusal is asserted by the milestone rounds of
  `room_archive_competing_admission_and_publication_…` since B2-R2.] (2) adopted — archive locks
  the cancel set's runs `FOR UPDATE` before marking turns, giving the run-then-turn order of pause and the sweep.
  (3) adopted — a `room_goal_` case for "none, then a goal after a tree change".
- Tree note: the `09R-P04-B1-R2-S1` test dispositions (independent of the gate) were edited in
  `room_audience_e2e_tests.rs` and `room_budget_steps_e2e_tests.rs` during R1; they are reviewed with the B2 batch.

## B2 implementation (04C + B1-R2-S1 dispositions)

### B1-R2-S1 dispositions (2026-11-26, independent of gate D2)

- `room_audience_e2e_tests.rs`: `verify_owner` and control-test comments rewritten to the fixed behavior (internal
  room entry; the control guards against evaluating room replies as email releases); `attempt_failures` returns the
  named `AttemptFailure`; new `stamp_of`; the competing race is now six rounds (`AudienceChange::Join` at four
  milestones, `AudienceChange::Lower` — an L5 member lowered to L2 through `set_member_access_level` — after the
  answer and after publication) and asserts every published reply is stored at L5; new
  `room_audience_a_removed_member_who_took_part_keeps_lowering_that_threads_audience` (party thread ceilings
  `[2, 2]` after removal; a thread they never joined rises above 2; declared stand-in: the `thread_principals` party
  row is inserted as ingress writes it for a poster).
- `room_budget_steps_e2e_tests.rs`: `outcomes` returns named `TurnOutcome` (built by `ended`); the rig and Jev
  run-code checks now assert "the code, or the child run `cancelled` with no attempt code" (new `run_state`).
- Check: `cargo +1.95.0 test --offline --lib -- room_audience_ room_budget_` → 24 passed, 0 failed
  (`logs/b2/s1-audience-budget.txt`). `check --offline --tests` clean.

### B2 implementation record (2026-11-26, gate D2 r2)

- Schema (`migrations/20260817000000_init_schema.sql`, init edited in place; scratch DBs reset,
  `logs/b2/db-reset-1.txt`): `room_discussions.goal_unit_id` + `room_discussions_goal_fk` (RESTRICT) + partial index
  `room_discussions_goal_idx` (open, with goal); triggers `room_discussions_goal_live` (BEFORE INSERT),
  `room_discussions_goal_set` (BEFORE UPDATE OF goal_unit_id WHEN OLD IS NULL) → `guard_goal_unit_insert`,
  `room_discussions_goal_fixed` (WHEN OLD IS NOT NULL) → `guard_goal_unit_fixed`. `room_enqueue_turns`: plain read of
  the room's unit; archived → `closed_why := 'unit.archived'` (inbound: refused turns, no discussion; successor: the
  inherited branch keeps it unless the discussion is already stopped).
- Goals: `application/workflow/goals.rs` `GoalSources.discussion` (rerun → parent → discussion → thread → chain);
  persistence `goals.rs` `GoalOrigin.discussion`, read with the other inherited goals and share-locked with the
  candidate units; `admission_write.rs` fills it from the room-turn claim's `room_turns.discussion_id` and, after the
  run insert, freezes `room_discussions.goal_unit_id` when NULL and a goal was recorded. `children.rs` keeps
  `discussion: None` (Default).
- Archive (`department/archive.rs`): `open_work_on` adds open discussions on subtree rooms or with a subtree goal;
  `goal_discussions_elsewhere_on` adds to `elsewhere`; `cancel_room_work_on` (cancel path only) locks the cancel set's
  runs `FOR UPDATE` in cancel order, then `cancel_room_turns(…, 'unit.archived')` over subtree rooms' queued/active
  turns, then their open discussions → `cancelled`/`unit.archived`; runs cancelled after; recheck unchanged.
- Refusals: `room_turns.rs` `pause_on` → `AppError::UnitArchived` after the authorization check.
  `department/lifecycle.rs` delete guard names `room_discussions`. `app_error.rs` `open_work_text` copy "unfinished
  run(s) or agent discussion(s) … desks and rooms".
- Test support: `room_turn_e2e_tests.rs` `ask_in` now delegates to `try_ask_in` (returns the ingest outcome).

### B2 verification mapping (criterion → test, decisive assertion)

- 04C.1 discussion lineage, model/mention cannot choose, new request resolves afresh →
  `room_goal_a_discussion_keeps_its_first_goal_and_a_new_request_resolves_afresh` (run goals `[launch, launch,
  expansion]` after `team` moved under `expansion` mid-turn; discussion goals `[launch, expansion]`; rewrite refused
  `goal_unit_fixed`; rollup `runs_counted` 2/1 with `team` as working unit; rollup text carries no message body;
  `model_usage_calls.goal_unit_id` per run). Two-goal case (D2-R2-S1.3) →
  `room_goal_a_discussion_with_no_goal_takes_the_first_goal_a_later_turn_resolves` (`[None, team]`). Unit:
  `goal_of_discussion_comes_after_parent_and_before_thread_and_desk`, `goal_of_discussion_goal_no_longer_live_falls_through`.
- 04C.2 open work, cancel-and-archive, terminal discussions don't block →
  `room_lifecycle_cancel_and_archive_ends_every_turn_shape_and_restore_replays_nothing` (Refuse `(3, 0, true)` and
  nothing changed; Cancel: working + queued turns `cancelled/unit.archived`, unpublished-reply turn
  `cancelled/unit.archived`, discussions `cancelled/unit.archived`, run `cancelled`, the held answer not published);
  `room_lifecycle_a_goal_discussion_in_another_department_is_not_cancellable` (`(1, 1, false)` for Refuse and
  Cancel; closed discussion then archives).
- Serialization (competing claimants) → `room_archive_competing_inbound_request_and_archive_never_leave_work_on_an_archived_room`
  (held archive: the real ingest waits, returns `Superseded`, re-routed and refused, no turns; ingest first: counted
  `(1, 0, true)` then cancelled; 6 concurrent rounds: archived ⇒ nothing pending);
  `room_archive_competing_admission_and_publication_never_queue_work_on_an_archived_room` (4 publication + 4
  admission rounds at staggered offsets: nothing pending and no turn created after `archived_at`);
  `room_archive_competing_cancel_and_the_sweep_or_a_pause_end_the_discussion_once` (both orders each: one reason,
  held side proven blocked; pause after archive → `UnitArchived`).
- 04C.3 archived unit refuses messages, roster, pause/resume; restore no replay, keeps pause; teardown → lifecycle
  test above (ingest `accepted == false`, `set_paused` both ways `UnitArchived`, roster change `Err`, `quiet` still
  paused after restore, old turns still `cancelled`, a fresh request answers, `DELETE FROM companies` succeeds).
- Declared stand-ins: the unpublished-reply turn shape (no hook holds a publication between run success and its
  job: the finished turn is set back to `active` with triggers bypassed for one statement); the elsewhere and
  sweep/pause tests reopen a discussion over a finished turn (B1 protocol fixture); the elsewhere test moves `team`
  by SQL. [Superseded at B2-R1-F1: the held answer's run was cancelled with no decision, so the fence was never asked;
  the fence refusal is asserted by the milestone rounds since B2-R2.] Settings and member-reply-config refusals on
  an archived room are 08/p01 behaviour, not re-tested here.

### B2 checks (2026-11-26; logs `logs/b2/`)

- DB reset after the init-migration edit: both scratch DBs dropped, created and migrated (`db-reset-1.txt`, exit 0).
- New: `room_goal_ room_lifecycle_ room_archive_competing_ goal_of_` → 20 passed / 2 failed on run 1 (`new-1.txt`:
  test-setup defects — the stand-in UPDATE hit `room_turns_settled`, and `ingest_canonical` returns
  `AppError::Superseded` for the caller to route again); fixed (stand-in bypasses triggers for its one statement;
  `request` routes once more on `Superseded`, as a transport does) → `new-2.txt` 8/8.
- Archive/goal regression `unit_archive_ department_archive_ goal_ archive` → 120 passed, 0 failed
  (`regress-archive-goal-1.txt`).
- `room_` family run 1 → 279 passed, 1 failed (`room-family-1.txt`):
  `room_discussion_limits_a_branching_cycle_…` hit a 30 s `run_until` window with the engine idle and no lock waits.
  Load: average 13–15 from another project's cargo test (`bizi44`), the family took 652 s against 241 s at B1. The
  test takes 107 s alone at p03 (pre-B2, `p03/docs/logs/b2-dev-cycle-run3.txt`) and 117 s now; alone 2/3 then 2/3
  (`branching-alone.txt`, `branching-fail.txt`). It passed in the stack-budget run below. Load-sensitive window,
  not a B2 behaviour change; stays a watch item for p06's gate.
- `scripts/stack-budget.sh --offline -- room_` run 1 → exit 101, "unrelated to the stack budget" (`stack-budget.txt`):
  `cloudroom_e2e_cut_points_…` (local agent, untouched; `Elapsed`), `room_budget_history_with_little_left_…`
  (engine window under load), and `room_archive_competing_inbound_request_…`: the cancel-and-archive in the
  concurrent rounds got `DatabaseTimeout` (lock timeout). Cause: the department write's 1 s lock budget
  (`company_level_authority::start`); archive locks the owner's principal (`lock_team`, `FOR UPDATE`) before the
  room's gate, and the owner's concurrent message holds the gate shared and checks its author key. The archive fails
  whole and retriable (08's budget, same for desks). The test now accepts that outcome, asserts the unit was not
  archived, and retries. Rerun of the three alone → 11/11 (`rerun-after-stack.txt`).
- `scripts/stack-budget.sh --offline -- room_` run 2 → 280 passed, 0 failed at 2048 KiB, exit 0 (`stack-budget-2.txt`).
- `department_ admission_ goal_` → 1354 passed, 0 failed (`regress-dept-admission.txt`).
- `fmt --check` exit 0 (`fmt.txt`); `check --offline --all-targets` 0 warnings (`check-all-targets.txt`); clippy
  `--all-targets` only the 10 pre-existing sites, none in B2 files (`clippy.txt`); `sqlx prepare --check -- --lib`
  exit 0 with the known unused-query warning (`sqlx-prepare-check.txt`).
- Re-run after the last test edit: `fmt --check` exit 0 (`fmt-2.txt`), clippy `--all-targets` 10 pre-existing sites
  (`clippy-2.txt`).

### B2 freeze (2026-11-26)

- Base `a2884c8d`, digest `f782d9282469ac3c67509d679ae4fb7ee46f987139a7607ac28e11eac5bf4312` (`logs/b2-snapshot.txt`),
  same exclusions as B1. Review base = B1 artifact `6543a621…c265`. Coordination r21 unchanged (sha256
  `1e2432ba…959b`). Manifest `logs/09R-P04-B2-R1.evidence.json` validated (12 PASS, 4 FAIL as explained above).
- B2 files: `migrations/20260817000000_init_schema.sql`; `src/application/workflow/goals.rs`, `goals_tests.rs`;
  `src/application/app_error.rs`; `src/adapters/persistence/workflow/{goals.rs, admission_write.rs, room_turns.rs}`;
  `src/adapters/persistence/department/{archive.rs, lifecycle.rs}`; tests
  `src/adapters/persistence/workflow/{room_goal_e2e_tests.rs (new), room_lifecycle_e2e_tests.rs (new),
  room_turn_e2e_tests.rs, room_budget_e2e_tests.rs, room_audience_e2e_tests.rs, room_budget_steps_e2e_tests.rs}`.
- Review 09R-P04-B2-R1 requested from B.

### B2-R1 corrections (round 2, 2026-11-26) — for recheck 09R-P04-B2-R2

Review `09R-P04-B2-R1` CHANGES REQUIRED (medium; no production defect). By finding:

- **F1 (publication after an archive unproven):** `room_archive_competing_admission_and_publication_…` rewritten.
  The publication half now archives at milestones of the reply's path, as p03's pause race does: proposal staged,
  decision written, reply published, successor queued. Each round asserts one of two outcomes:
  - Reply published: the turn is `completed`/`room.replied`, and every successor is `cancelled`/`unit.archived` or
    completed.
  - Otherwise: the turn is `cancelled`/`unit.archived`, any decision is `failed`/`authority_revoked` (the room fence),
    and there is no successor.
  Every round also asserts no turn queued and no agent message stored after `archived_at`. Per-round outcomes are
  printed. Run `logs/b2r2/new-1.txt`: rounds 0–1 hit the fence (`failed`/`authority_revoked`), rounds 2–3 had
  published with the successor `cancelled`/`unit.archived`, so both orders occurred. The TASK mapping claim about the
  held answer is corrected: the lifecycle test proves end states and counts only.
- **F2 (lock inversion):** recorded as a lock inversion with both possible outcomes, not a budget:
  - Archive (`lock_team`) takes its actor's principal `FOR UPDATE`, then the room gate. Inbound takes the gate shared,
    then the author-key check on that principal.
  - Either side can fail whole: the archive by lock timeout, or the inbound by deadlock. The order predates B2 and
    desks share it.
  - The concurrent rounds now post as a second person (`person`, a verified L5 member). The timeout arm is removed,
    and a stored message's author is asserted to be that person.
  - All six rounds were superseded and refused; the ingest-first order is the sequential half.
  - Carried to p06 via a coordination notice at acceptance. No `lock_team` change in 04C.
- **F3 (unexercised code and claims):**
  1. New `room_lifecycle_enqueue_on_an_archived_unit_refuses_a_request_and_a_successor`. It calls
     `room_enqueue_turns` directly in a rolled-back transaction with the unit archived. Results: request `refused`/
     `unit.archived` with no discussion opened; successor in an open discussion `refused`/`unit.archived`; successor
     in an `exhausted` discussion `refused`/`room.token_limit`, so the `ELSE closed_why` branch is exercised. Declared
     stand-in: earlier turn rows are deleted with triggers off for that one statement only.
  2. New `room_lifecycle_a_goal_recorded_by_a_discussion_cannot_be_deleted`: the guard's `Conflict` message, with zero
     runs recording the goal.
  3. Company teardown with goal-bearing discussions is added at the end of
     `room_goal_a_discussion_keeps_its_first_goal_…`. The lifecycle test's comment is corrected.
  4. Membership retirement is carried by p03's `room_membership_competing_removal_and_publication_…` and the D1.10
     trigger tests (`room_member_left_agent_work`). B2 does not change them.
  5. The non-member goal-viewer claim is dropped. The rollup carries no message text (read as the owner); who may see
     a goal is 08's rule, tested by `room_goal_visibility_not_from_room_roster`.
- **F4 (branching-cycle cause):**
  - Cause recorded: the test ends a `run_until` window once three turns complete, and shutdown drops the room pass
    mid-admission. The orphaned claim's lease is 60 s and the next window is 30 s, so the next queued turn can wait
    past it. Host load widens the race.
  - Not a B2 change. The test fix is carried to p06 in the same notice. The unexplained 10 s failure in
    `branching-alone.txt` run 3 kept no output and stays noted.
- **S1:**
  - `goals.rs` inherited goals use the named `InheritedGoals` in resolution order.
  - `room_discussions_goal_idx` is now `WHERE goal_unit_id IS NOT NULL`, as `threads_goal_idx` is (migration
    edited, DBs reset: `logs/b2r2/db-reset.txt`).
  - The roster refusal is asserted as `AppError::UnitArchived`.
  - The "Cancel open runs and archive" button copy goes to p05 in the notice.
  - `check-all-targets` is rerun.
- Tests: `room_goal_ room_lifecycle_ room_archive_competing_ goal_of_` → 24 passed (`logs/b2r2/new-1.txt`).
- Checks (`logs/b2r2/`): archive/goal regression 129 passed (`regress-archive-goal.txt`); stack budget `room_` 281
  passed, 1 failed — `cloudroom_e2e_cut_points_…` (local agents, untouched by B2; 15 s inner timeout, >60 s under
  the family run) — alone 1/1 in 32.7 s (`cloudroom-alone.txt`). Corrected per `09R-P04-B2-R2-S1`: it failed in
  three of the four 2 MiB family runs since B2 began (`b2/stack-budget.txt`, this run, the reviewer's
  `b2-r2-reviewer-stack-budget.txt`) against none of B1's five family logs, and passes alone each time; cause not
  isolated (likely family load). Carried to p06 in 09R-C005 item 4 with these counts; every D2 test passed
  at 2 MiB; fmt, check `--all-targets` (0 warnings), clippy (10 pre-existing), `sqlx prepare --check` all exit 0.
- Freeze: base `a2884c8d`, digest `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`
  (`logs/b2r2-snapshot.txt`), same exclusions; coordination r21 unchanged. Manifest
  `logs/09R-P04-B2-R2.evidence.json` validated (9 PASS, 1 FAIL as explained). Recheck 09R-P04-B2-R2 requested.

### B2 acceptance (2026-11-26)

- Recheck `09R-P04-B2-R2` PASS (`09R-P04-B2-R2-N1`) for digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`. B2-R1 F1–F4 resolved, S1 closed.
- `09R-P04-B2-R2-S1` dispositions: (1) the local-agent sentence corrected above and the counts carried in 09R-C005
  item 4; (2) 09R-C005 issued at r22; (3) the two superseded claims marked; (4) declined — printing the admission
  rounds and asserting `successors.len() == 1` would change the artifact after its PASS; the successor list was
  non-empty in every published round observed (author and reviewer runs).
- **B2 accepted in phase; p04 accepted in phase** (uncommitted, base `a2884c8d`). Coordination r22 issues 09R-C005
  r1 (p05: archive copy; p06: lock inversion, branching-cycle test fix, local-agent family timeout).
