# Plan 11 p03 — reviewer notes

Owned by reviewer B. One entry per review round; follow-ups are appended.

## 11A-P03-D1-R1-N1 — Gate `11A-P03-D1` revision 1 (requests between units), 2026-12-03

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: architecture gate, round `11A-P03-D1-R1`, decision `11A-P03-D1`
  revision 1; phase `11A-P03`.
- Reviewer: Fable 5.2 (`claude-fable-5-2`), the agent that reviewed p02; effort is set by root and not observable
  from inside.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a5c98fb3`; p01 and p02
  accepted in phase, uncommitted. No p03 code exists. Tree digest with `plan/11-access-rules/phases/p03/docs`
  excluded: `10806a9d018a9282…765fc723` (recorded for identity; it is not an artifact under review).
- Decision text: TASK.md "Gate 11A-P03-D1 (revision 1)" (TASK `ba6ec267…`); copy as reviewed
  `logs/11A-P03-D1-r1-decision-as-reviewed.md` (`348dbd40…`).
- Requirements and inputs: `plan/11-access-rules/README.md` (`a7847939…`), `03-requests-between-units.md`
  (`15c27e75…`), `COORDINATION.md` r4 (`a32a0cff…`; notice `11A-C001` r1 targets p03: request rules enter the
  blueprint document in p03), `plan/agent-workflow-call/phases/p01/docs/logs/AWC-P01-D1-r3-decision.md`
  (`816bc514…`), root `AGENTS.md`.

**Coverage and evidence (inspection only; nothing was run).**
- Relay path, read in full or at the cited spans: `persistence/thread/relay.rs`; `thread/inbound.rs` 86-260 and
  740-777; `thread/inbound_target.rs` 100-160; `use_cases/thread/ingest/relay.rs` 48-228; `ingest/routing.rs`
  150-460, 545-600, 870-945; `ingest/policy.rs` 150-190; `domain/entities/participant.rs` `direct_access`;
  `domain/entities/channel.rs` `participant_access`; the schema's `workflow_message_producer_seals`,
  `message_internal_relays`, `relay_desk_can_participate`, `internal_relay_source`, `guard_message_internal_relay`,
  `check_message_internal_relay_target`, `principal_direct_can_participate`; `persistence/channel_gate.rs`.
- Call path: `workflow/channel_call_target.rs` 1-60, 162-325, 396-536, 655-722; `channel_call_dispatch.rs`
  300-394; `application/workflow/channel_call.rs` (levels, `decide_target`, error type);
  `channel_call_listing.rs`; `channel_call_views.rs:295-305`; `sample_capture.rs` 100-200;
  `action_account_hints.rs` prelock; AWC-P05-D1 r2 (U8).
- Levels: `workflow/knowledge.rs` 15-110, 128-330; `knowledge_release.rs` 60-200; `knowledge_message.sql`;
  `thread/message.rs` stamp; `memory_steps.rs` 205-230; `agent_history/frozen.rs` 135-175; `agent_history/scope.rs`
  `boundary_on`; `agent_history/mod.rs` scope columns; `admission_history.rs` `capture_for`.
- Messaging routes: `workflow/message.rs` 500-720; `application/workflow/message.rs` `RouteTarget`;
  `message_planner.rs` 40-345; `message_writer.rs` route checks; `protocols/email/egress.rs` relay build;
  `docs/inter_channel_agent_communication.md`.
- Writers and locks: `persistence/department.rs` 75-100, 231-275; `company_level_authority.rs` `lock_team`;
  `department_desks.rs` `ELIGIBLE`, `rederive_on`, `prelock_ownership_on`; `workflow/admission.rs` and
  `management.rs` association authority; the schema functions that lock the company row.
- Other: `access_level.rs` `may_assign_level`, `may_assign_connection_level`; the administration events table and
  its shape check; `departments` slug uniqueness; `channels` kind and room constraints.

**Answers to the points root asked me to challenge.**
- *Asking unit for relays.* The producer seal's run is acceptable: it matches 03A.4, and the ceiling needs that run
  anyway. Conditions are in F5 (run row gone) and S1 (live against frozen).
- *D1.6.* The lock does order rule writes against relay commits, but the stated order is incomplete and calls are
  ordered by a different lock (F4).
- *Relay pre-check and the run-as residual.* The pre-check sits behind a release rule that already caps relayed
  content at level 0, and the sending run would not see its refusal (F1).
- *Public-desk exemption.* Dropping it follows 03B.3 and confirmed proposal 1; I do not call it wrong. Its
  consequences, and a second one for explicit grants, are unlisted (F6).
- *Refusal code.* The rename is fine; the views list is named, the error shape change is not (F6).
- *Missed.* Rooms (F2); the reply path and the asked run's audience (F1); a lowered rule (F3); desk listing, sample
  capture and `unit.archived` (F6); two callers of the direct rule and the relay row's details (F5).

**Assumptions challenged.** That a relayed message carries its level (it is stamped level 0, and the release rule
is what keeps that true today). That raising the ceiling lets the asked run read (two audience readers still say
level 0). That a relayed request is answered by a relay (it is not; relays are one-way). That "members-only desk"
excludes rooms in the SQL twin (it does not). That the unit row is the lock that orders calls (the company row is).

**Not covered.** How a relay to another unit's agent is produced in practice (I confirmed the reply and egress
mechanics, not every producer). `room_enqueue_turns` and the intent writers for further company or principal
locks. The unit page and blueprint planner code beyond the budgets field and the authority type. Persistence
`AGENTS.md` beyond its foreign-key rule. I did not verify that a relay commit actually references the rule
writer's principal; F4 asks the author to show it either way.

**Outcome.** **Changes requested** on revision 1: `11A-P03-D1-R1-F1`, `-F2`, `-F3` (medium), `-F4`, `-F5`, `-F6`
(low); optional `-S1`. D1.1 to D1.4 and D1.8 raise no finding beyond the notes in S1.

**Process and instruction feedback.** A gate here was necessary: the schema, the SQL twins and the level rule would
be costly to unwind. The trace section made the review faster and is where F1 starts: it records the admission arm
and stops before release, stamp and audience. Candidate instructions are recorded in F1 and F4.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: gate section of TASK.md hashes to `348dbd40b64bc1e1`; README, `03-requests-between-units.md`, COORDINATION: `a78479396d96 15c27e752ef1 a32a0cff4cfb `; HEAD `a5c98fb3`.

## 11A-P03-D1-R2-N1 — Gate `11A-P03-D1` revision 2 recheck, 2026-12-03

**Identity.**
- Same workflow, phase, reviewer and worktree as `11A-P03-D1-R1-N1`; stage: architecture gate recheck, round
  `11A-P03-D1-R2`, decision `11A-P03-D1` revision 2. HEAD `a5c98fb3`. No p03 implementation exists; the tree digest
  was not recomputed (there is no artifact under review).
- Decision text: TASK.md "Gate 11A-P03-D1 (revision 2)" (TASK `14792de3…`); copy as reviewed
  `logs/11A-P03-D1-r2-decision-as-reviewed.md` (`85fc46fa…`). Revision 1 is kept below it in TASK and equals my
  retained copy apart from one leading blank line.
- Inputs that changed since R1: plan 11 README (`9110ac5f…`, adds "Ruling on relayed message levels"),
  `03-requests-between-units.md` (`c5a76735…`, adds the "Moved" note in 03C), `src/main.rs` (three plan 12 paths in
  `NO_BACKWARD_COMPATIBILITY_NOTES`), new `plan/12-relay-levels/` (README `c824fc49…`, 01 `70388a4c…`, 02
  `d65cddc7…`). COORDINATION r4 unchanged (`a32a0cff…`).

**Recheck by finding ID.** F1 resolved for this gate by the user's ruling and plan 12; F2, F3, F6 resolved; F4
resolved with residual `11A-P03-D1-R2-F1`; F5 resolved with residual `11A-P03-D1-R2-F2`; S1 taken. Details are in
each finding's resolution history.

**Coverage and evidence (inspection only; nothing was run).**
- Read revision 2 in full, the README ruling, the 03 "Moved" note and the rest of 03C/03D and its focused checks,
  the `main.rs` diff, and all three plan 12 documents.
- Rechecked against code: the relay table, `relay_desk_can_participate`, `internal_relay_source`,
  `guard_message_internal_relay` and the deferred target guard (schema 19839-19966); the inbound commit order and
  its error mapping (`thread/inbound.rs:94-185`, `:380-398`); `hold_principal_settings`
  (`thread/inbound_target.rs:100-160`); run admission's source check and company lock
  (`workflow/admission_source.rs:85-110`, `admission.rs:372-373`); the call dispatch, `consume_on` and
  `still_authorized_on` (`channel_call_dispatch.rs:1-60`, `:100-160`, `:300-395`); grant writers and the channel
  gate (`department_desks.rs:270-290`, `channel_gate.rs:1-60`); unit deletion (`department/lifecycle.rs:264-276`,
  `:362-384`, `:435-444`); the composite `ON DELETE SET NULL (column)` form used elsewhere in the schema.
- New this round: `message.send` channel destinations (`workflow/message.rs:521-544`,
  `message_planner.rs:305-342`, `message_writer.rs:112-175`, `docs/custom_tools.md:8-12`,
  `docs/agent-authoring.md:270`, `docs/rooms.md:216-224`), and `docs/inter_channel_agent_communication.md:13-23`.

**Plan 12 sanity check (asked by root; it is a plan, not part of p03).** It carries the no-backward-compatibility
note in all three files, is registered in `main.rs`, has focused checks per batch and a final gate with
`scripts/stack-budget.sh`. Each part of F1's evidence has an item (see F1's resolution history). Two notes for its
own gate are in `11A-P03-D1-R2-S1` (per-leg allowance storage; resolving a relay target at send).

**Assumptions challenged.** That "no new lock" leaves only two orders for a relay commit against a removal (the
deferred guard makes a third). That a referential action can update a relay row (the row guard refuses every
update). That the relay is the only way an agent writes onto another unit's desk (`message.send` does too).

**Not covered.** Whether a database guard narrows `message.send` to a channel by kind or author, and the level of
such a note. The locks a move of an agent's home takes. What the generic database mapping returns for the two
constraint errors. The blueprint planner and the unit page (unchanged from R1). Plan 12 was read for coverage of
F1, not reviewed as a design.

**Outcome.** **Changes requested** on revision 2: `11A-P03-D1-R2-F1`, `-F2`, `-F3` (all low); optional `-S1`. No
medium finding is open.

**Process and instruction feedback.** Taking F1 to the user was the right route: it was a product choice, and a
separate plan keeps p03's gate small. `11A-P03-D1-R2-F3` is a fact I held in R1 and did not raise; my R1 pass
followed the gate's list of check points and did not ask what else writes to a desk. Candidates are recorded in
`11A-P03-D1-R2-F2` and `-F3`.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: gate revision 2 section of TASK.md hashes to `85fc46fa7f332377`; README, 03, COORDINATION, plan 12 README, 01, 02: `9110ac5feea8 c5a767350c1a a32a0cff4cfb c824fc49b7f7 70388a4c27d8 d65cddc78bef `; HEAD `a5c98fb3`.

## 11A-P03-D1-R3-N1 — Gate `11A-P03-D1` revision 3 recheck, 2026-12-03

**Identity.**
- Same workflow, phase, reviewer and worktree; stage: architecture gate recheck, round `11A-P03-D1-R3`, decision
  `11A-P03-D1` revision 3 (a delta on revision 2). HEAD `a5c98fb3`. No p03 implementation exists.
- Decision text: TASK.md "Gate 11A-P03-D1 revision 3 (delta on revision 2)" (TASK `72abe9a5…`); copy as reviewed
  `logs/11A-P03-D1-r3-decision-as-reviewed.md` (`87ecf37c…`). The revision 2 section equals my retained copy.
- Inputs: `03-requests-between-units.md` changed (`c437d056…`, the `request_level_` pointer); README (`9110ac5f…`),
  COORDINATION r4 (`a32a0cff…`) and plan 12 unchanged.

**Recheck by finding ID.** `11A-P03-D1-R2-F1` resolved; `-F2` resolved; `-F3` resolved for the agent tool with
residual `11A-P03-D1-R3-F1`; `-S1` taken.

**Coverage and evidence (inspection only).**
- F1: one relay commit site (`thread/inbound.rs:94-102`); the superseded class is not permanent and is decoded
  again (`application/services/inbound_event_worker.rs:675-684`).
- F2: D1.3's "missing or foreign → NULL"; the persistence foreign-key rule
  (`src/adapters/persistence/AGENTS.md:19-34`).
- F3: both request paths into `message_routes` (`workflow/message.rs:160-268`), `message_author_on` (`:305-383`: a workflow origin has no acting agent),
  `require_workflow_origin` (`workflow/agent_origin.rs:45-60`), `recheck_routes_on`.
- S1: `commit_on` already authenticates before `commit_as_on` (`thread/inbound.rs:107-121`), so the stated order
  is a small change.

**Assumption challenged.** That `send_target_on` is reached by the agent tool only, with an agent author (it also
serves workflow steps, and the author can be the system).

**Not covered.** How often a workflow step sends to a desk of another unit in the shipped definitions and tests.
Whether a database guard narrows such a send. Nothing was run.

**Outcome.** **Changes requested** on revision 3: `11A-P03-D1-R3-F1` (low); optional `-S1`. Everything else in
revisions 2 and 3 is accepted.

**Process and instruction feedback.** A delta section over a kept revision was quick to review. The remaining
finding is three sentences of decision text; a fourth revision can be a delta of the same kind.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: revision 3 section hashes to `87ecf37c30da4aa3`; TASK, README, 03, COORDINATION: `72abe9a52b6e 9110ac5feea8 c437d0562fe9 a32a0cff4cfb `; HEAD `a5c98fb3`.

## 11A-P03-D1-R4-N1 — Gate `11A-P03-D1` revision 4 recheck, 2026-12-03

**Identity.**
- Same workflow, phase, reviewer and worktree; stage: architecture gate recheck, round `11A-P03-D1-R4`, decision
  `11A-P03-D1` revision 4 (a delta on revision 3, itself a delta on revision 2). HEAD `a5c98fb3`. No p03
  implementation exists.
- Decision text: TASK.md "Gate 11A-P03-D1 revision 4 (delta on revision 3)" (TASK `b26ac483…`); copy as reviewed
  `logs/11A-P03-D1-r4-decision-as-reviewed.md` (`6ffd30efed3d8eea`). The revision 3 and revision 2 sections equal my
  retained copies.
- Inputs: `03-requests-between-units.md` changed (`f3091c89…`, the `request_level_` line); README
  (`9110ac5f…`) and COORDINATION r4 (`a32a0cff…`) unchanged.

**Recheck by finding ID.** `11A-P03-D1-R3-F1` resolved; `-S1` taken. No finding of rounds R1 to R3 is open.

**Coverage (inspection only).** Read revision 4 against `send_target_on`, `message_author_on` and
`recheck_routes_on` as read in round R3, and against D1.3 and D1.4 of revision 2. The system-author rule is
consistent with them: a workflow-origin send on a desk run has that desk's unit as its asking unit; on an agent's
direct-address run the author is that agent and the asking unit its home. The NULL sender in D1.3 does not touch
relays: a system relay passes a NULL asking unit, which leaves the relay rules as they are. Checked the 03
document's line in the file.

**Outcome.** **PASS** for gate `11A-P03-D1` revision 4. No new finding.

**Carried to the batch review (not findings).**
- Nothing in the gate was run; every code claim in these rounds is from reading.
- Left unread: whether a database guard already narrows a `message.send` to a channel; the locks a move of an
  agent's home takes; the blueprint planner and the unit page beyond what round R1 lists.
- Behaviour changes a user may notice, beyond the two ends of U2 root already plans to report: a `message.send`
  to another unit's members-only desk now needs a rule, and a system-authored step can no longer send into a room.
- The two notes for plan 12's own gate stay in `11A-P03-D1-R2-S1`.

**Process and instruction feedback.** Four rounds for one gate. Rounds 3 and 4 came from one path
(`message.send`) that I raised a round late and then scoped too narrowly in my own "Required" text; listing the
writers of a desk and each writer's callers in round R1 would have saved two rounds. The delta format kept each
recheck short.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: revision 4 section hashes to `6ffd30efed3d8eea`; TASK, README, 03, COORDINATION: `b26ac4830921 9110ac5feea8 f3091c8903bc a32a0cff4cfb `; HEAD `a5c98fb3`.

## 11A-P03-B1-R1-N1 — Batch review `11A-P03-B1`, 2026-12-03

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: batch review, round `11A-P03-B1-R1`; phase `11A-P03`; reviewer
  Fable 5.2 (`claude-fable-5-2`), effort set by root. Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`,
  HEAD `a5c98fb3`; p01 (`0edf5d38…`) and p02 (`ef7d0ba0…`) accepted in phase, uncommitted, under this batch.
- Artifact: root named `b4faddbc3e6a9529e62853208597711f65a04991fb628837813d7368a297c732`. My recomputation at
  the start gave `d35c5d970c000825aa91862dc8d920aa63a0890e1c9d1d88d52accfa979a5482` with the same file list;
  `COORDINATION.md` was written at 12:26:37, the snapshot listing at 12:26:21, and nothing else outside the
  record directory was newer. I reviewed the tree at `d35c5d97…`. Gate `11A-P03-D1` revision 4 (copies in
  `logs/`). COORDINATION log r5 (`1bb0f406…`; its header still says revision 4); notice `11A-C001` r1 answered
  by this phase (blueprint `requests`).
- Mid-round notice from root: the user decided that a public desk is callable without a rule at level 0; gate
  delta r5 and a new digest follow. Root asked me to keep reviewing everything outside the call-allowance path
  and to record findings for the current digest. When this round closed the tree was at `97dd27ab…`
  (`channel_call_target.rs` rewritten at 12:34:06 for r5).

**Coverage and evidence.**
- *Read in full or as p03 diffs:* the schema objects (`unit_request_rules`, its limit trigger,
  `request_allowance`, `run_asking_unit`, both write rules, `internal_relay_source`, the row guard, the deferred
  target guard, the administration event shape); `department/request_rules.rs` and its transaction wrappers;
  `thread/relay.rs`, `thread/inbound.rs`, `thread/inbound_target.rs`, `workflow/admission_source.rs`; routing,
  policy, ports and the test fake; `message.rs` `send_target_on`, `message_writer.rs` `send_admits_on` and
  `recheck_routes_on` with both publication call sites; `channel_call_target.rs`, `channel_call_dispatch.rs`,
  `application/workflow/channel_call.rs`, sample capture (as built for r4); the unit page card, routes and use
  cases; blueprint parse, plan, export, apply dispatch and live reader; every caller of the two SQL rules
  (`grep`); the documents root listed.
- *Tests read:* `request_relay_tests.rs`, `request_send_tests.rs`, `request_level_tests.rs`, the allowance matrix
  in `request_rule_tests.rs`, the converted fixtures (`room_addressing_reply_tests.rs`, the escalation relay test,
  `channel_call_support.rs` rule helpers).
- *Run by me (fixture: toolchain 1.95.0, target `scratchpad/target-b3`, tests DB `openbot_p11p03_mac02_test`):*
  `cargo +1.95.0 test --locked --offline --lib -- request_ channel_call_authority channel_call_resume room_origin
  escalation_origin relay_identity blueprint_plan_requests blueprint_apply_requests blueprint_docs_fields`: 121
  passed, 0 failed (`logs/11A-P03-B1-R1-reviewer-focused.txt`); `... -- workflow_action_dispatch_delayed_first_poll
  department_archive channel_call_authoring channel_call_sample channel_call_views_db channel_call_integration
  address_tests inbound_tests department_schema`: 122 passed, 0 failed
  (`logs/11A-P03-B1-R1-reviewer-focused-2.txt`; the binary was the one built for the first run, so it is the
  `d35c5d97…` tree); `scripts/check-css.sh`: clean (the card adds no class the stylesheet lacks).
- *Root's logs read:* `11A-P03-focused-2.txt` (611 passed, 1 failed, the converted room fixture), the three
  mutation logs (each shows the named test failing), `11A-P03-clippy.txt` (10 warnings, none in p03 code by file).

**Answers to the five points root asked me to challenge.**
1. *Retired producer.* Accepted. The run tree retires 90 days after it finishes, so the reachable case is a
   dead-lettered relay reopened after that; it fails closed and the relay document says so. A stored hop still
   starts its run after the producer retires.
2. *Converted tests.* Sound. A production relay's writer is always an agent (`internal_relay_source`), and a
   room's `participate` grants are its roster by constraint (`channel_grants_room_provenance`), so the room
   fixture now tests what production can produce. The call fixtures' default rule at level 0 reproduces the old
   allowance, and each refusal test clears it explicitly. The fixture's `asking_unit: None` shows a difference
   from the gate text (F2).
3. *Deferred guard.* The gap is real and harmless: on the relay path every error that is not a definite refusal
   is retried, so the mapping changes the label only (S1, with a cheap proof).
4. *Publication recheck.* The plan comes from the production planner and routes, and the call is the production
   `recheck_routes_on`; both publication call sites pass the run. It does not go through the approval path end to
   end, which I accept.
5. *Documents.* Accurate against the code as built, except the direct-address sentence (F1). The call sections
   will change with r5.

**Assumptions challenged.** That routing replacing the Rust room check with the SQL grant check widens a room
(it does not: room grants are roster grants by constraint). That the 16-level ancestor walk can miss a rule (the
tree is at most 8 deep). That an agent's home subquery can return two rows (unique per agent). That a referential
or missed caller still uses the old three-argument rules (none does).

**Not covered.** The call-allowance rule for public desks (superseded). The unit page in a browser. Blueprint
plan and apply beyond the request-rule paths, and their tests' assertions. `department_ui_tests` and
`ui_departments_tests` were run, not read. The full lib suite, `scripts/stack-budget.sh`, fmt and clippy were not
run by me. No evidence file for this batch exists; I did not run `check-evidence.py`.

**Outcome.** **Changes requested**: `11A-P03-B1-R1-F1`, `-F2` (both low); optional `-S1`. No PASS for any digest:
the findings are open, the artifact root named did not reproduce, and the tree has moved for r5.

**Process and instruction feedback.** The verification mapping table made the test review fast. Two process
points: a coordination file outside the record directory was edited after the snapshot, so the digest was stale
on arrival (take the snapshot last, or keep COORDINATION edits before it); and a user decision changing a gated
rule arrived mid-review, so this round's verdict covers a tree that no longer exists.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: tree now digest: 97dd27ab3a0e8ddb63aebf5b8d7370dd8611fe1f643e5745af60f5ab3e102027 (not the reviewed `d35c5d97…`: root's r5 work is in progress); TASK `a8cbc25bb963`; HEAD `a5c98fb3`.

## 11A-P03-B1-R2-N1 — Batch recheck `11A-P03-B1-R2` and gate `11A-P03-D1` revision 5, 2026-12-03

**Identity.**
- Same workflow, phase, reviewer and worktree; stage: batch recheck plus a gate verdict on revision 5. HEAD
  `a5c98fb3`. Artifact `0b8320c6d1715a2c3c738587e3ee5e4359b9a02e1db33ea0876a80fa3d7ec686`, reproduced at the
  start (`logs/11A-P03-B1-R2-snapshot.txt` agrees). TASK `1f4a8d3c…`; gate r5 text
  `8fec39879288b062…`; revision 4 equals my retained copy. README `4c8cbb2a…`, 03 `f3091c89…`, COORDINATION `1bb0f406…`
  (log r5; header says 4).

**Gate revision 5.** PASS. It records a user decision, so the choice itself is not mine to review. The decision
is stated with its reason; the allowance is one SQL fragment for launch, consume, sample capture and the listing;
the level formula and the consume rule are unchanged in form; the room case is closed by `channels_room_access`;
the consequences replace "U2 ends twice". An archived asking unit still reaches a public desk at level 0, which
follows from the decision (a public desk answers anyone).

**Recheck by finding ID.** `11A-P03-B1-R1-F1` resolved; `-F2` resolved (recorded, as built); `-S1` taken.

**Coverage and evidence.**
- *Changed files since `d35c5d97…`, found by modification time and read:* `channel_call_target.rs`
  (`CALL_ALLOWANCE`, `call_allowance_on`, the listing), `thread/inbound.rs` and `thread/mod.rs`
  (`commit_error` and its test-only re-export), `request_relay_tests.rs` (open address case, mapping
  assertion), `request_level_tests.rs` (two r5 tests), `channel_call_support.rs` (`public` helper), and the
  six documents. The four other changed test files were run, not read.
- *Concurrency of the public arm:* the fragment reads `desk.access_mode` after `desk_state_on` and
  `still_authorized_on` have taken the desk row `FOR SHARE`, which a settings edit's `FOR UPDATE` waits on,
  so a public-to-members switch is ordered with launch and consume as other desk settings are.
- *Run by me (same fixture):* `cargo +1.95.0 test --locked --offline --lib -- request_ channel_call_authority
  channel_call_resume channel_call_target_facts channel_call_launch channel_call_views channel_call_sample
  channel_call_authoring channel_call_integration channel_call_snapshot room_origin relay_identity`: 167 passed, 0
  failed (`logs/11A-P03-B1-R2-reviewer-focused.txt`); `... -- escalation_origin`: 15 passed, 0 failed, including
  the test that timed out in root's `focused-3` (`logs/11A-P03-B1-R2-reviewer-focused-2.txt`);
  `scripts/check-css.sh`: clean.
- *Root's logs read:* `11A-P03-r5-call.txt` (183 passed), `11A-P03-focused-3.txt` (315 passed, 1 failed: a 10 s
  advisory-barrier timeout in `escalation_origin_race_tests.rs:40`, which I accept as load, having passed it
  here), `mutation1-r5.log` (5 failures, both r5 authority tests among them), `11A-P03-clippy-2.txt`.

**Not covered.** As in round B1-R1: the page in a browser, blueprint paths beyond request rules, the full lib
suite, `scripts/stack-budget.sh`, fmt and clippy by my own run. `check-evidence.py` was not run (no evidence
file).

**Outcome.** Gate `11A-P03-D1` revision 5: **PASS**. Batch: **changes requested**, `11A-P03-B1-R2-F1` (low, two
plan documents); optional `-S1`. The code, tests and user documents raise no finding at `0b8320c6…`.

**Process and instruction feedback.** The snapshot reproduced this time. The remaining finding is the third user
ruling of this phase and the only one not written into the README; a candidate instruction is in the finding.
The next recheck can be a diff of two plan documents against a new digest.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: tree digest `0b8320c6d1715a2c3c738587e3ee5e4359b9a02e1db33ea0876a80fa3d7ec686`; TASK `1f4a8d3c89c0`; HEAD `a5c98fb3`.

## 11A-P03-B1-R3-N1 — Batch recheck `11A-P03-B1-R3` (text only), 2026-12-03

**Identity.** Same workflow, phase, reviewer and worktree; stage: batch recheck of `11A-P03-B1-R2-F1` and `-S1`.
HEAD `a5c98fb3`. Artifact `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e`, reproduced
(`logs/11A-P03-B1-R3-snapshot.txt` agrees; the file list equals round B1-R2's). Gate `11A-P03-D1` revision 5.

**What changed since `0b8320c6…`.** Four text files, by modification time against my last B1-R2 log:
`plan/11-access-rules/README.md`, `plan/11-access-rules/03-requests-between-units.md`, `docs/departments.md`,
`docs/workflow-operations.md`. No file under `src/` or `migrations/` is newer, and `cargo test` reused the
B1-R2 test binary without compiling (`Finished … in 0.87s`), so the code and tests are the ones reviewed and run
in rounds B1-R1 and B1-R2.

**Recheck by finding ID.** `11A-P03-B1-R2-F1` resolved: README ruling "Ruling on calls to public desks" (lines
125-129) states the decision, its reason and what stays; 03B.3 and the `channel_call_authority_` check line carry
it. `11A-P03-B1-R2-S1` taken: the departments opener and the two workflow-operations sentences read correctly
against `CALL_ALLOWANCE` and `decide_target`.

**Run by me.** `cargo +1.95.0 test --locked --offline --lib -- blueprint_docs_fields request_allowance_sql_matrix
channel_call_authority_public`: 5 passed, 0 failed (`logs/11A-P03-B1-R3-reviewer-focused.txt`), chiefly to show
that nothing recompiled.

**Outcome.** **PASS** for batch `11A-P03-B1` at `1a89331e…`, gate `11A-P03-D1` revision 5. No new finding.

**Carried to p05 (not findings).**
- By my own run only focused sets were exercised across the three rounds (121 + 122, 167 + 15, 5 tests). The
  full lib suite, `scripts/stack-budget.sh`, fmt and clippy at this digest rest on root's logs or on the plan's
  final gate; root's last broad run had one load timeout that passed alone.
- Declared proof gaps: the worker's retry after a superseded relay commit; the publication recheck through the
  approval path end to end.
- Not reviewed: the unit page in a browser; blueprint plan and apply beyond the request-rule paths; four call
  test files changed for r5 were run, not read.
- Records: COORDINATION header to revision 5 with the acceptance entry; no evidence file was produced for this
  batch.
- Plan 12 owns relay levels; its two notes are in `11A-P03-D1-R2-S1`.

**Process and instruction feedback.** Five gate rounds and three batch rounds. The batch rounds were short
because the gate had settled the design; two of the three batch findings were about records, and the third was a
sentence in three documents. The mid-review user decision cost one extra round and would have cost none had it
landed before the snapshot.

**Freshness.** Rechecked before returning; result on the next line.
- Freshness result, 2026-12-03: tree digest `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e`; HEAD `a5c98fb3`.
