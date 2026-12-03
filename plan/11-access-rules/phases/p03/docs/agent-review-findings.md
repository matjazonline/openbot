# Plan 11 p03 — reviewer findings

Owned by reviewer B. Findings are recorded against the decision revision or artifact examined; resolutions are appended.

# Gate review `11A-P03-D1-R1` (decision `11A-P03-D1` revision 1), 2026-12-03

Context for every finding below: workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) section "Gate 11A-P03-D1
(revision 1)" (the text as reviewed is retained at `logs/11A-P03-D1-r1-decision-as-reviewed.md`, sha256
`348dbd40…`); [REVIEW.md](REVIEW.md); stage architecture gate; round note `11A-P03-D1-R1-N1`; reviewer Fable 5.2
(`claude-fable-5-2`), effort set by root; phase `11A-P03`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`,
HEAD `a5c98fb3` with p01 and p02 accepted in phase and uncommitted; no p03 code exists. Each finding is a defect in
the decision text. Paths are under `src/` unless they start with `migrations/`, `docs/` or `plan/`.

## 11A-P03-D1-R1-F1 — D1.7's relay half cannot work as written: relayed content is capped at level 0 by the sender's release rule, the copy is stamped level 0, and the asked run's audience stays level 0

- **Classification:** actionable defect · **medium** · architecture / data flow (levels, 03C.1–03C.3).
- **Evidence:**
  - *Sender side.* A relay is an email delivery to a platform address. Its release destination is the lowest of the
    email recipient and the people on the thread (`adapters/persistence/workflow/knowledge_message.sql`, receivers
    `email` and `thread`). A platform address has no person account, so both resolve to no reader, and
    `destination()` returns `PUBLIC` for that (`workflow/knowledge_release.rs:92-117`). Content above level 0 is
    refused there with `KnowledgeRelease` (`:208`) before any delivery exists. So D1.7's check in routing
    ("content level exceeds min(sender_ceiling, allowance or 0)") can never see content above 0, and a sending run
    that read anything is refused with today's release error, not `request.above_level`.
  - *The hop.* The relayed copy is stored with `MessageStampSource::Public` (`persistence/thread/inbound.rs:759`),
    and `admission_levels_on` takes the trigger's content from that row (`workflow/knowledge.rs:154-166`). The relay
    carries no level today (`InternalRelayMail`, `internal_relay_source`). D1.7 lists neither a level on the relay
    nor a stamp from the source message. If the release rule is loosened without it, level-5 text arrives in the
    asked unit labelled level 0, against decision 4 (level is the label that travels).
  - *The asked run.* D1.7 raises the run's ceiling in `admission_levels_on`. A relay-admitted run is a root run on a
    thread, so its conversation boundary is `Thread` (`workflow/agent_history/scope.rs:71-101`). Its history
    audience is `thread_audience_on` (`agent_history/frozen.rs:152-155`), and its memory read ceiling is
    `min(ceiling, destination_level_on)` (`workflow/memory_steps.rs:210-230`). Both are `PUBLIC` on a thread with no
    person (`knowledge.rs:50-60`, `:255-262`); only a call child has the exception (`call_ceiling_on`,
    `knowledge.rs:259`, added for AWC finding F2). So once the asked run reads knowledge above level 0, its agent
    step and its memory tools fail with `KnowledgeRelease`. 03C.1's "a thread with only agents on it is then no
    longer level 0" is not reached by changing the ceiling alone.
  - *The answer.* D1.7 says "a relayed reply arrives as a message at its level". A reply to a relayed message is an
    internal entry on the asked desk, never a relay: the relayed copy must be `internal_only`
    (`guard_message_internal_relay`, `migrations/20260817000000_init_schema.sql:19938`), and such a source routes to
    `ReplyInternal` (`workflow/message.rs:680-687`). A relay back along the chain is refused as a cycle
    (`use_cases/thread/ingest/routing.rs:388-392`; `docs/inter_channel_agent_communication.md` "Loop protection").
    So a relayed request has no answer path; 03C.3 is met by `channel.call` only.
  - *Placement.* A refusal in routing is recorded as a delivery failure after the sending action has completed, so
    the sending run does not receive the code 03C.2 says it can act on. The sender's release check is where a
    synchronous `request.above_level` can be returned.
- **Required:** decide and write one of:
  - (a) relayed request content stays at level 0 (release rule unchanged); only the asked run's ceiling and audience
    rise. Then drop the routing pre-check, and say that `request.above_level` on this path is the sender's release
    refusal renamed; or
  - (b) content up to min(sender ceiling, allowance) may be relayed. Then specify the release destination for a
    platform-address recipient, the level and exactness carried on the relay and proved by the row guard, and the
    stamp of the stored copy.
  - In both: give the relay-admitted run the audience exception a call child has (in `destination_level_on` and the
    history audience), keyed on the relay row; state that a relay is one-way and the answer path is `channel.call`;
    and add to the plan an end-to-end case in which the asked run on an agent-only thread reads knowledge above level
    0, runs an agent step, uses a memory tool and replies.
- **Instruction lesson:** hypothesis — the plan's "Where it stands" was read, not run, and the gate's trace followed
  the admission arm but not the release, stamp and audience readers of the same levels. Candidate (scope:
  architecture gates that change a level rule): trace every reader of the level on both sides of the hop (release,
  stamp, ceiling, destination audience, history audience). Supported by this finding and by AWC-P01-D1-R1-F2.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved for this gate by the user's ruling** (option c: relayed messages carry their level, as plan 12). Revision 2 makes D1.7 call-only and keeps relays at level 0; the ruling is in the plan 11 README and a "Moved" note in 03C. `plan/12-relay-levels/` carries each part of the evidence above: release destination (01A.1), synchronous refusal at send (01A.2), carried level and row guard (01B.1–2), stamp (01B.3), admission ceiling and the history and memory audience (01C.1–2), one-way (README), the end-to-end case (`relay_level_run_`). Notes on plan 12 are in `11A-P03-D1-R2-S1`.

## 11A-P03-D1-R1-F2 — The allowance arm for a "members-only desk" would also admit an agent into a room

- **Classification:** actionable defect · **medium** · security / requirements (README "What does not change":
  rooms).
- **Evidence:**
  - A room is a channel with `access_mode = 'members'` (`channels_room_access`, init schema line 939). The SQL twin
    D1.5 extends, `relay_desk_can_participate` (schema 19859-19873), does not read `kind`: today a room admits a
    relay only through the agent's `participate` grant, which for a room comes from its roster alone
    (`persistence/department_desks.rs:255-256`).
  - D1.5: "listed, or the allowance for the desk's unit is not NULL … Same in `relay_desk_can_participate` and the
    guard." Applied as written, an agent that is in the room's unit, one step from it, or covered by a rule posts
    room entries without being on the roster. The Rust side has a separate room branch
    (`domain/entities/channel.rs:255-261`, `room_participant_authorized`), so the two sides would also disagree.
  - README: "Rooms from 09: the roster stays explicit and a request rule adds nobody to a room."
- **Required:** state that the allowance arm applies to `kind = 'desk'` only, in routing, in
  `relay_desk_can_participate` and in the deferred guard; add to `request_relay_` an agent with a non-NULL allowance
  for a room's unit, not on its roster, refused by routing and by the SQL twin.
- **Instruction lesson:** none new; verification-contracts' "equivalent surfaces" covers it. Cause unknown.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved.** D1.5 limits the rule arm to `kind = 'desk'` in routing, `relay_desk_can_participate` and the guard; `request_relay_` has the room case; the mutation list drops the `kind='desk'` guard.

## 11A-P03-D1-R1-F3 — A lowered rule leaves a running call untouched, where 03B.4 makes it a loss of caller access

- **Classification:** actionable defect · **medium** · requirements (03B.4).
- **Evidence:**
  - 03B.4: "A rule that is removed or lowered refuses new requests. For a call already running it is the loss of
    caller access that agent-workflow-call 01 Batch B.4 describes: no further protected effects and no result
    disclosure."
  - D1.5: "a removed rule ends the call as lost caller access, AWC B.4; a lowered rule does not re-ceiling a
    launched child, whose ceiling is frozen at launch". So after the asked unit's manager lowers a rule from 5 to 2,
    a child launched before it keeps reading to 5 and its result, labelled up to 5, is disclosed to the caller. A
    reviewed desk can hold a call open for a long time (`still_authorized_on` runs at consume,
    `workflow/channel_call_dispatch.rs:323`).
  - The gate does not record this as a deviation from the plan.
- **Required:** either settle a call as revoked at launch/consume when the current allowance is below the child's
  frozen ceiling (or below the result's content level), or record the deviation with its reason and have the user
  confirm it. Add the case to `channel_call_authority_`.
- **Instruction lesson:** none; cause unknown.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved.** D1.5 settles a call as lost caller access when the current allowance is NULL or below the child's frozen ceiling; a child reads no higher than its ceiling, so a result can no longer be above the current allowance. `channel_call_authority_` has both the lowered-below and the lowered-but-above cases.

## 11A-P03-D1-R1-F4 — D1.6's lock order is stated for one path and is incomplete for the others

- **Classification:** actionable defect · **low** · architecture / concurrency.
- **Evidence:**
  - *Writers hold more than "company → asked unit".* `begin_department_write` runs `lock_team`
    (`persistence/company_level_authority.rs:130-164`): company `FOR NO KEY UPDATE`, then the actor's `principals`
    rows `FOR UPDATE` and `department_members` rows `FOR UPDATE`, and only then the unit row.
  - *Calls are already ordered by the company row.* Call start and consume run under `prelock_channel_call_on` →
    `authorize_run_with_locks` → `companies … FOR NO KEY UPDATE` (`workflow/action_account_hints.rs:400-426`,
    `:496`; `channel_call_target.rs:4-17`; `channel_call_dispatch.rs:320-322`). A rule writer cannot interleave
    with them at all; the unit row adds nothing there.
  - *Relay commits are the path the unit row orders.* The inbound commit holds `companies FOR KEY SHARE` only
    (`thread/inbound.rs:146-150`), which does not conflict with the writer. It then takes the channel gates, the
    target principals `FOR SHARE` (`thread/inbound_target.rs:108-113`) and, after the proposed unit `FOR SHARE`,
    key-share locks on principals through its inserts. A writer holds its own principal `FOR UPDATE` before it asks
    for the unit row. The gate does not show that no relay commit references the writer's principal after taking
    the unit row. This codebase has two recorded inversions of this kind (learnings of 2026-11-25, retirement
    against the channel gate, and 2026-11-26, archive against a post by the archiving person).
  - *New conflicts with every unit writer.* Other department writes take the unit row `FOR UPDATE`
    (`persistence/department.rs:245-260`). A `FOR SHARE` in every relay commit into that unit conflicts with all of
    them, not only with rule writes.
  - *Statement boundary.* The share lock orders the read only when the allowance is evaluated in a later
    statement; a `STABLE` function called in the locking statement reads the snapshot taken before the wait
    (`persistence/channel_gate.rs:20-22` states the same rule for the gate). D1.6 says "first" but not this.
  - *Earlier evaluation.* `hold_principal_settings` evaluates `principal_direct_can_participate` for a relay writer
    before `validate_targets_on` (`thread/inbound.rs:150-162`, `inbound_target.rs:138-151`), so one evaluation of
    the rule happens before the unit lock.
  - *Which unit.* The reader must learn the asked unit (the desk's department, the target agent's home) before it
    can lock it; D1.6 does not say the unit is re-read after the lock.
- **Required:** state the order per reader (call start, consume, relay commit, deferred guard) with every lock each
  path already holds; name the lock that orders each path (company row for calls, unit row for relay commits); say
  that the lock and the allowance are separate statements and that the target's unit is read under the lock; and
  either show that a relay commit takes no lock a rule writer holds after the unit row, or add that interleaving
  to `request_competing_` (the writer is a party the commit references) with the accepted outcome.
- **Instruction lesson:** hypothesis — the order was written from the new locks only. Candidate (scope: gates that
  add a row lock in this repository): list the locks each path holds before and after the new one, from the code.
  Supported by this finding and by `11A-P02-D2-R2-F1`.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved, with one residual logged as `11A-P03-D1-R2-F1`.** D1.6 is written per reader with no new lock. I confirmed the claims in the code: calls under the company row; relay commit under `companies FOR KEY SHARE` with no lock added on either side; run admission under `companies FOR NO KEY UPDATE` (`workflow/admission.rs:372-373`) with a live recheck of the direct rule (`admission_source.rs:96-108`). The residual is the window between the commit's check and its deferred guard.

## 11A-P03-D1-R1-F5 — The relay design leaves producers and consumers of the changed rule and row without a disposition

- **Classification:** actionable defect · **low** · architecture (contract impact of D1.5).
- **Evidence and required additions:**
  - *Two more callers of the direct rule for a relay writer.* `hold_principal_settings`
    (`thread/inbound_target.rs:138-151`) and workflow admission of a message on an agent's direct binding
    (`workflow/admission_source.rs:96-108`) both call `principal_direct_can_participate(company, target, writer)`.
    D1.5 names only the commit twin and the deferred guard. Say for each whether it applies the request rule and
    where it gets the asking unit. The admission caller decides whether a relay stored before a rule was removed
    still starts a run; D1.7 freezes the allowance on the row, and that caller is live.
  - *The asking unit at commit.* `validate_targets_on` runs before the relay row is inserted
    (`thread/inbound.rs:156-180`), so it cannot read "the asking unit from the relay row"; the value from
    `authenticate_on` has to be passed. The two SQL functions then need a new parameter, and every caller above
    changes with them.
  - *One allowance per message.* The row is keyed by message, while `validate_targets_on` checks every intent's
    target (`thread/relay.rs:104-119`). State that a relay has exactly one target, or key the allowance by target.
  - *The row guard.* `guard_message_internal_relay` re-derives the sender from `internal_relay_source` and compares
    it (schema 19937-19945). Say that it also proves `asking_unit_id` and `sender_ceiling`.
  - *Missing producer run.* The producer seal has no foreign key to the run and "does not pin source run
    retention" (schema 19350-19351). State the outcome when the run row is gone (refused, as an unauthenticated
    relay).
  - *Deleting the asking unit.* Give `asking_unit_id` a foreign-key rule. `CASCADE` would delete relay proofs,
    `SET NULL` contradicts "required for an agent sender", and no key leaves a dangling id the deferred guard reads
    on a later `thread_messages` insert.
  - *Refusal kind.* A refused agent sender on a members-only desk is `IngestRejection::Unauthorized`
    (`ingest/routing.rs:416-419`), not the unknown-slug bounce "Failure modes" names; that bounce is the direct
    address case only.
- **Instruction lesson:** none new; verification-contracts "Contract impact" asks for every producer and consumer.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved, with residuals logged as `11A-P03-D1-R2-F2`.** Every caller is listed with its asking unit; the row stores `asking_unit_id` only and the allowance is computed per target; a missing producer run is unauthenticated; the refusal kinds are corrected. The residuals are the `ON DELETE SET NULL` against the row guard and one document.

## 11A-P03-D1-R1-F6 — The call design changes four contracts that "Affected contracts" does not list

- **Classification:** actionable defect · **low** · architecture (contract impact of D1.3 and D1.5 for calls).
- **Evidence and required additions:**
  - *Desk listing.* `desk_listing_on` takes its candidates from public desks only and counts public desks past the
    40-candidate window as callable (`workflow/channel_call_target.rs:676-716`; user decision U8,
    `plan/agent-workflow-call/phases/p05/docs/logs/AWC-P05-D1-r2-decision.md:15-17`). With public desks no longer
    callable by default, the window may hold no askable desk while askable ones lie beyond it, and "unjudged" desks
    can no longer be counted. Say how candidates are selected (askable public desks, in SQL) and what the count
    means. U8 itself (members-only desks are never listed) can stand.
  - *U2 ends in two ways, not one.* Public desks lose the exemption, and so does an agent the desk's manager listed
    explicitly: a `participate` grant admitted a call under U2 (`channel_call_target.rs:473-482`), and D1.5 keeps
    grants for relays only. Both follow 03B.3 and confirmed proposal 1, so I raise neither as wrong. Record both as
    consequences, update `docs/workflow-operations.md:286-287`, and tell the user that U2's "any public desk" has
    ended: after this phase an agent can still message a public desk of an unrelated unit but cannot call it.
  - *`unit.archived` becomes unreachable for calls.* D1.3 returns NULL for an archived asked unit, and
    `decide_target` tests `writable` first (`application/workflow/channel_call.rs:452-464`), so the denied closure
    AWC D1.1 step 5 defines ("archived writable gives `unit.archived`") turns into `target_unavailable`. Either keep
    the asked unit's archive out of the call's allowance so the closure stays, or list the change and its tests.
  - *Sample capture has no run.* `call_targets_on` freezes which of a definition's agents may call each declared
    desk (`workflow/sample_capture.rs:112-160`); there is no run, so `run_asking_unit(company, run, agent)` has no
    input. Define the asking unit of a sample.
  - *Error shape.* `request.above_level` "carrying `content_level` and `ceiling`" adds fields to the tool error
    AWC D2 fixes as `{code, message}` (`channel_call.rs:393-418`). List it.
- **Instruction lesson:** none new.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R2`: **resolved.** The consequences are recorded (U2 ends twice and the user is told; listing candidates and count; `unit.archived` removed from the call's decision); the error keeps `{code, message}`; a sample's asking unit is the agent's home.

## 11A-P03-D1-R1-S1 — Optional notes

- **Classification:** optional suggestions.
- *Asking unit, live or frozen.* `run_asking_unit` reads the desk's unit and the agent's home now. A desk can move
  (`persistence/department_desks.rs:355`) and so can an agent's home, while the run's scopes are frozen at admission
  (`workflow_run_scopes`). Say that the asking unit is live and why (current permission, as grants are); the
  alternative is the run's frozen own-unit row.
- *Asking unit source for relays.* The run from the producer seal matches 03A.4, and the ceiling needs that run in
  any case. The relay's proven source address gives the same unit except for a run with no channel that replies on
  a desk thread (the address is the desk, the run's unit is the agent's home). I have no objection to the run.
- *Arm 2 and the desk grants.* Decision 3 wants "asking a desk and seeing a desk cannot disagree". Add to
  `request_allowance_` a role holder who is not a head, and an assertion that every agent `ELIGIBLE` grants gets
  level 9; say whether a head of an archived child counts (`ELIGIBLE` has no archive filter).
- *Blueprints.* `from` should resolve to a unit of the target company or one the same document creates, ordered
  after unit creation; the planner needs the viewer's level for "plus the level bound".
- *Lowering a rule above one's level.* `may_assign_connection_level` refuses any change to a rule above the
  writer's level, while removal needs management only, so a lowering is two steps. Bounding the requested level
  alone would be simpler.
- *Records.* TASK's header still says COORDINATION r3; the file is r4. The trace's "only the rule arm adds access"
  leaves out the same-unit arm for an agent that staffs a desk outside its home.
- **Resolution history:** 2026-12-03 `11A-P03-D1-R2`: taken. The asking unit is live (D1.4), arm 2 mirrors `ELIGIBLE` with the matrix additions, blueprint `from` resolution and ordering are stated, the level bound is on the requested level, the records are fixed.

# Gate recheck `11A-P03-D1-R2` (decision `11A-P03-D1` revision 2), 2026-12-03

Context for every finding below: as for round R1, except: decision revision 2 (text as reviewed retained at
`logs/11A-P03-D1-r2-decision-as-reviewed.md`, sha256 `85fc46fa…`); round note `11A-P03-D1-R2-N1`. Each finding is a
defect in the decision text; none was run.

## 11A-P03-D1-R2-F1 — A rule removed between the relay commit's check and its deferred guard fails the commit with an unclassified database error

- **Classification:** actionable defect · **low** · concurrency (residual of `11A-P03-D1-R1-F4`).
- **Evidence:**
  - D1.6: "A commit whose read precedes a removal's commit is stored, which is the serial order 'relay, then
    removal'." There are three orders, not two. The commit checks the target in `validate_targets_on`
    (`persistence/thread/inbound.rs:156-162`) and checks it again in the deferred
    `message_internal_relay_target_guard`, which runs at `COMMIT` and reads what is committed then
    (`migrations/20260817000000_init_schema.sql:19952-19966`).
  - Today no legitimate race reaches that guard. Desk grant writers take the channel gate for `ChangeSettings`
    (`persistence/department_desks.rs:281-287`) and the commit holds it shared; principal settings are held by the
    row lock and revision check in `hold_principal_settings`. Revision 2 adds a predicate, the allowance, that no
    lock orders (by design), so a removal or an archive of the asking unit that commits inside that window makes
    the guard raise (a move of the target agent's home may too; I did not read its locks).
  - The raise surfaces at `tx.commit()` as `AppError::from` of the database error (`thread/inbound.rs:100`). Only
    the row guard's constraint is mapped to a refusal (`thread/inbound.rs:395`); `message_internal_relay_target_guard`
    is mapped nowhere under `src/`.
  - `request_competing_` lists "relay commit then admission, in both orders", which leaves this order out.
- **Required:** state the third order and its outcome. The fitting one is the outcome the gate protocol already
  gives a changed setting: the commit is refused as superseded and the relay is routed again, where it is refused
  cleanly. Map the constraint at commit to that, and add the order to `request_competing_` (a second connection
  removes the rule after `commit_on` returns and before the transaction commits).
- **Instruction lesson:** none new; the candidate recorded under `11A-P03-D1-R1-F4` covers it (list what each
  path reads after the new check, as well as what it locks).
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R3`: **resolved.** Revision 3 states the third order, maps `message_internal_relay_target_guard` at commit to the superseded outcome and adds the order to `request_competing_`. Checked: the relay path has one commit site (`thread/inbound.rs:100`), and a superseded inbound event is decoded and routed again (`application/services/inbound_event_worker.rs:677-678`).

## 11A-P03-D1-R2-F2 — `ON DELETE SET NULL` on the relay row meets a guard that refuses every update, so a unit that ever relayed cannot be deleted; one document is missing from the list

- **Classification:** actionable defect · **low** · architecture / schema (residual of `11A-P03-D1-R1-F5`).
- **Evidence:**
  - D1.5: `asking_unit_id` with "FK `(company_id, asking_unit_id) → departments ON DELETE SET NULL`" and "the row
    guard proves it equals `internal_relay_source`'s value".
  - `message_internal_relay_guard` fires `BEFORE INSERT OR UPDATE OR DELETE` (schema 19950). Its function returns
    only for a delete whose parent is gone and for a proven insert; every update falls through to `RAISE … 'is
    immutable'` with `ERRCODE 23514` (schema 19919-19949). The referential action is an update of the relay row, so
    it fires this trigger and raises.
  - Deleting a unit is a production path (`persistence/department/lifecycle.rs:362-384`). Relay rows live as long
    as their messages. So once an agent run on a unit's desk, or an agent homed in it, has relayed, deleting that
    unit fails; `delete_error` gives the "still referenced" conflict for foreign-key violations only, so this
    one takes the generic database mapping (`lifecycle.rs:435-444`; I did not trace what that returns).
  - The gate's own case "a deleted asking unit refuses" would meet this at implementation; the design should not
    leave it to be found there.
  - *One document.* `docs/inter_channel_agent_communication.md:13-20` states the two admission rules D1.5 changes
    ("current principal grants decide admission to a Members desk"; "Agent direct addresses accept company senders
    and authenticated internal agents"). D1.8's docs list omits it.
- **Required:** say how the guard admits the referential action: an update branch that accepts exactly
  `asking_unit_id` becoming NULL with every other column unchanged, when that unit no longer exists (the delete
  branch already uses the same test for a cascade); the column list form `ON DELETE SET NULL (asking_unit_id)`, as
  the schema's other composite keys use (for example schema 9660). Add "delete a unit that has relayed" to
  `request_relay_`. Add the document to D1.8.
- **Instruction lesson:** hypothesis — the key rule was chosen from the table definition without its triggers.
  Candidate (scope: schema gates in this repository): when a gate adds a referential action to a table, read the
  table's row triggers, because most guarded tables here refuse updates. One occurrence.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R3`: **resolved.** `asking_unit_id` has no foreign key, so no referential action touches the guarded row; a missing unit gives a NULL allowance (D1.3) and the later use refuses; the unit-deletion test is added; the document joins D1.8. The tenant is then proven by the row guard alone; see `11A-P03-D1-R3-S1` for the matching test.

## 11A-P03-D1-R2-F3 — `message.send` with a channel destination writes to any desk of the company and has no disposition

- **Classification:** actionable defect · **low** · requirements (03B.2) / contract inventory. I held this fact in
  round R1 and did not raise it; it should have been raised then.
- **Evidence:**
  - 03B.2: "An agent writes to a members-only desk. Accepted when the sender holds a grant, as today, or when the
    allowance for the desk's unit is not nothing." The gate's invariant: "an agent reaches another unit's agent or
    members-only desk, or calls any desk, only through the allowance; rooms only through their roster."
  - `message.send` is a built-in agent tool (`docs/custom_tools.md:10-12`). For a destination of kind `channel`,
    `send_target_on` checks only that the channel exists in the company
    (`adapters/persistence/workflow/message.rs:528-544`); `plan_channel` opens a new thread on that channel and
    stores the message there, authored by the agent or the system (`application/workflow/message_planner.rs:305-342`,
    `message.rs:270-273`); publication rechecks existence only (`workflow/message_writer.rs:112-126`, `:165-175`).
    The documents describe it: a note that "does not start that desk's work" (`docs/agent-authoring.md:270`), and
    for a room "an in-app conversation entry on a new thread of that room" (`docs/rooms.md:221`).
  - So after p03 an agent with this tool still places a message on another unit's members-only desk with no grant
    and no rule. It starts no run and reads nothing there. The plan's "Where it stands", the trace and D1.5 do not
    mention the path.
  - Not verified: whether a database guard narrows it by channel kind or by author, and how the release rule
    levels such a note (I expect level 0 on a thread with no person).
- **Required:** give the path a disposition in D1.5. Either the same predicate applies (public desk, listed, or
  allowance not NULL for a desk; a room by its roster) in `send_target_on` and the publication recheck, with a
  `request_relay_` case; or it is recorded as outside 03B.2 with the reason (a note that starts no work) and the
  invariant is reworded to match, with the user's word, since 03B.2's text covers "writes to a members-only desk".
- **Instruction lesson:** hypothesis — the plan's trace started from the relay's readers and did not ask what
  else writes a message onto a desk. Candidate (scope: gates that restrict who may write to a resource): list the
  writers of the resource (`trail callers` on the store function), not only the callers of the rule being changed.
  One occurrence; it is also my own miss in R1.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R3`: **resolved for the agent tool, with a residual logged as `11A-P03-D1-R3-F1`.** Revision 3 puts the relay's write predicate on a channel destination with the run's asking unit, rooms by roster, with tests. The residual is the same function's other caller and author, and the publication recheck.

## 11A-P03-D1-R2-S1 — Optional notes

- **Classification:** optional suggestions.
- *"At launch and at consume".* `still_authorized_on` has one caller, `consume_on`
  (`workflow/channel_call_dispatch.rs:140`). Launch is the start transaction, where the allowance is read to
  compute the ceiling, so the comparison with the frozen ceiling belongs to consume only. The rule is right; the
  sentence names a call site that does not exist.
- *`hold_principal_settings` runs before `authenticate_on`* in the commit (`thread/inbound.rs:155-162`). To pass it
  "the asking unit from `authenticate_on`'s result", the commit re-authenticates first, or the hold takes the
  routing-time value from `InboundAuthor::Relay`. Say which.
- *A NULL asking unit.* "NULL … makes the guard and admission refuse a later use for an agent sender" and the
  predicate "`open_to_public` or the allowance is not NULL" differ for an open agent, a public desk and a listed
  sender. Say whether NULL refuses outright or only fails the rule arm.
- *D1.2 level bound.* "The requested level is at most the actor's own; lowering … needs management only" can be
  read two ways for a level-5 manager lowering a rule from 9 to 7. The invariant ("no rule raised above its
  writer's level") allows it; the first clause refuses it. Say which, and test it.
- *03's focused checks.* `request_level_` in `03-requests-between-units.md` still lists "an agent-only thread reads
  above level 0 when the relay carries a ceiling". The "Moved" note covers items 1 and 2 of 03C; mark this clause
  moved too, so that p05 does not look for it.
- *Plan 12, for its own gate.* 01B.1 puts `allowance` on the relay row, which is keyed by message, while 01B.4
  wants one allowance per leg; the two need one storage decision. 01A.1 needs the release rule to know that a
  recipient is an internal relay target and which unit it belongs to at send time; that resolution is not traced
  in the plan. Neither affects p03.
- **Resolution history:** 2026-12-03 `11A-P03-D1-R3`: taken (consume-only wording; the commit authenticates first; a
  missing asking unit refuses outright; the bound is on the requested level whatever the current one; the 03
  document's `request_level_` line carries the plan 12 pointer). The two plan 12 notes stay with plan 12.

# Gate recheck `11A-P03-D1-R3` (decision `11A-P03-D1` revision 3, a delta on revision 2), 2026-12-03

Context: as for round R2, except: decision revision 3 (text as reviewed retained at
`logs/11A-P03-D1-r3-decision-as-reviewed.md`, sha256 `87ecf37c…`); round note `11A-P03-D1-R3-N1`. Not run.

## 11A-P03-D1-R3-F1 — The `message.send` predicate is stated for "the agent tool" only; the workflow step, the system author and the publication recheck are left open

- **Classification:** actionable defect · **low** · requirements / authorization (residual of `11A-P03-D1-R2-F3`).
- **Evidence:**
  - Revision 3: "The agent tool `message.send` with a channel destination (`send_target_on` …) applies the same
    write predicate as a relay from that agent, with the run's asking unit."
  - `send_target_on` serves two origins. `message.send` is also a workflow step: the step request
    (`adapters/persistence/workflow/message.rs:176-207`) and the tool request with a workflow origin
    (`:240-246`, `require_workflow_origin`) reach the same `message_routes` and `send_target_on` (`:249-268`).
  - The author is not always an agent. For a workflow origin `message_author_on` takes no acting agent
    (`message.rs:313-320`): the author is the agent whose direct address the run is on, else
    `WorkflowMessageAuthor::System` (`:356-383`). So a step on an agent's direct-address run writes as that agent,
    and a step on a desk run writes as the system.
  - Read narrowly ("the agent tool"), a step-origin send keeps today's existence check, and a note, agent-authored
    on a direct-address run, still reaches another unit's members-only desk through a step. Read broadly, the implementer has to invent
    the predicate for a system author: the relay rule for a system sender admits public desks only
    (`relay_desk_can_participate`, a NULL actor), which would also refuse a workflow posting a note on its own
    unit's members-only desk.
  - `recheck_routes_on` rechecks a channel destination by existence only when the message is published
    (`workflow/message_writer.rs:112-126`). A reviewed message can wait for approval between the two. Round R2
    asked for the recheck's disposition; revision 3 names `send_target_on` only.
- **Required:** three sentences in the D1.5 addition.
  - The predicate is in `send_target_on` for every origin (tool and step).
  - The sender is the author when it is an agent. For a system author there is no sender: a public desk, or for
    `kind='desk'` a non-NULL `request_allowance` with a NULL sender (the same-unit and rule arms; say that D1.3
    accepts a NULL sender), and a room is refused; or name another rule.
  - Whether `RouteCheck::Channel` rechecks the predicate at publication, or the send is judged when it is planned
    (as a relay stored on a desk is).
  - Add to `request_relay_`: a step-origin send, and a system-authored send to the run's own unit's members-only
    desk (accepted) and to another unit's (refused without a rule).
- **Instruction lesson:** none new; the candidate under `11A-P03-D1-R2-F3` (list the writers and their callers)
  covers it.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-D1-R4`: **resolved.** Revision 4 puts the predicate in `send_target_on` for every origin; the sender is the author when it is an agent; a system author reaches a public desk, or a desk whose unit gives a non-NULL `request_allowance` with a NULL sender and the run's asking unit, and no room; D1.3 accepts the NULL sender; `RouteCheck::Channel` rechecks the predicate at publication; the four test cases are added.

## 11A-P03-D1-R3-S1 — Optional notes

- **Classification:** optional suggestions.
- *The guard is now the only tenant proof of `asking_unit_id`.* `src/adapters/persistence/AGENTS.md:20-34` asks
  for a constraint and a test that an invalid cross-tenant row is rejected. Add to `request_relay_` a relay row
  inserted with a forged asking unit (another unit of the company, and a unit of another company), refused by
  `message_internal_relay_guard`.
- *Documents.* `docs/rooms.md:221` ("`message.send` to a room … posts an in-app conversation entry") and
  `docs/agent-authoring.md:270` describe the send that revision 3 restricts; add them to D1.8.
- *The 03 document.* The `request_level_` line now says its relay parts moved and still lists them; deleting the
  clause "an agent-only thread reads above level 0 when the relay carries a ceiling" would leave one reading.
- **Resolution history:** 2026-12-03 `11A-P03-D1-R4`: taken. The forged `asking_unit_id` case is in `request_relay_`; `docs/rooms.md` and `docs/agent-authoring.md` are in D1.8; the 03 document's `request_level_` line names only the call parts (checked in the file).

# Batch review `11A-P03-B1-R1`, 2026-12-03

Context for every finding below: workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) "Implementation (batch
11A-P03-B1, per gate r4)"; [REVIEW.md](REVIEW.md); stage batch review; round note `11A-P03-B1-R1-N1`; reviewer
Fable 5.2 (`claude-fable-5-2`), effort set by root; phase `11A-P03`; worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a5c98fb3`. Artifact as reviewed: tree digest
`d35c5d970c000825aa91862dc8d920aa63a0890e1c9d1d88d52accfa979a5482` (exclusion
`plan/11-access-rules/phases/p03/docs`). The digest root named, `b4faddbc…`, could not be reproduced: the file
lists are equal and `plan/11-access-rules/COORDINATION.md` was written 16 seconds after the snapshot. Gate
`11A-P03-D1` revision 4. The call-allowance rule for public desks is superseded by the user's decision of
2026-12-03 (gate delta r5 pending) and is outside these findings.

## 11A-P03-B1-R1-F1 — Three documents say another agent writes to an agent's direct address "only when" its department may ask; an address open to external messages takes any agent

- **Classification:** actionable defect · **low** · documentation accuracy (gate D1.5; root `AGENTS.md` on
  documentation).
- **Evidence:**
  - The rule: `principal_direct_can_participate` admits an agent writer when
    `recipient.open_to_public OR actor.id = recipient.id OR request_allowance(...) IS NOT NULL`
    (`migrations/20260817000000_init_schema.sql:17497-17516`, the agent arm at 17501). Gate D1.5 states the same first arm ("the target is
    `open_to_public` or the allowance … is not NULL").
  - `docs/departments.md`, "Agents' direct addresses": "Another agent may write to the direct address only when
    its department may ask the addressed agent's home". The paragraph's first sentence is about the **Allow
    external messages** setting and does not say it also opens the address to every agent of the company.
  - `docs/agent-authoring.md` (the direct-address paragraph): "Another agent writes to the direct address only
    when its department may ask this agent's home".
  - `docs/inter_channel_agent_communication.md`: "An authenticated internal agent is accepted when its department
    may ask the addressed agent's home … Outside senders need that agent's **Allow external messages** setting",
    which reads as two separate groups.
  - No test relays from an unrelated unit's agent to an open address without a rule (`request_relay_tests.rs`
    uses `Receiver::PrivateAgent` only), so the arm is also unproved.
- **Required:** say in the three places that an address with **Allow external messages** on takes any agent's
  relay without a rule (as a public desk does), and add that case to
  `request_relay_another_units_agent_address_needs_a_rule` or beside it.
- **Instruction lesson:** none new; cause unknown.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-B1-R2` (artifact `0b8320c6…`): **resolved.** The three documents name the open-address arm (`docs/departments.md:122-125`, `docs/agent-authoring.md:76-78`, `docs/inter_channel_agent_communication.md:24-26`), and `request_relay_another_units_agent_address_needs_a_rule` has the (no rule, `open_to_public`) case, admitted by the SQL rule and delivered; it passed in my run.

## 11A-P03-B1-R1-F2 — Two differences between the SQL write rules and the gate text are not recorded

- **Classification:** actionable defect · **low** · records / gate conformance.
- **Evidence:**
  - *A missing asking unit.* Gate r3, R2-S1: "A NULL or missing asking unit for an agent sender refuses outright
    …, including the principal arms." As built, a missing or NULL asking unit fails only the rule arm:
    `relay_desk_can_participate` still admits a public desk and a `participate` grant (schema 19966 onward), and
    `principal_direct_can_participate` still admits an open address and the agent's own. The converted room
    fixture depends on this: it relays as a rostered agent with `asking_unit: None`
    (`adapters/persistence/room_addressing_reply_tests.rs:241-252`), and
    `relay_identity_tests.rs:326,357` and `department_archive_tests.rs:848` call the desk rule with a NULL asking
    unit for agent writers. `request_relay_another_units_members_desk_needs_a_rule` asserts the missing unit on the
    rule arm only. I think the built rule is the better one (a public desk takes anyone); the gate text and the
    code should agree.
  - *The own-address arm.* `actor.id = recipient.id` in `principal_direct_can_participate` (schema 17501) and the
    comment in `workflow/admission_source.rs:99-100` ("only the open and own-address arms admit it") add an arm
    the gate does not name. It is needed once an agent author without a relay row no longer passes as a team
    member, and it is harmless, but it is a new authorization arm and TASK "Risks and deviations" does not
    list it.
- **Required:** record both in TASK "Risks and deviations" with the reason (or build the outright refusal and
  change the three fixtures). If the own-address arm stays, name the producer it serves.
- **Instruction lesson:** none new; the workflow already asks for deviations to be recorded.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-B1-R2`: **resolved.** Both differences are recorded in TASK "Risks and deviations" with their reasons and stand as built.

## 11A-P03-B1-R1-S1 — Optional notes

- **Classification:** optional suggestions.
- *The superseded mapping.* On the relay path the mapping changes the label, not the outcome: the delivery
  sender treats every relay error that is not a definite refusal as retryable
  (`adapters/protocols/email/egress.rs:549-553`; only `Forbidden` becomes a refusal,
  `use_cases/thread/ingest/relay.rs`), so an unmapped constraint error would be retried and then refused by
  routing as well. The declared proof gap is therefore acceptable. A cheap proof exists: move the `match` into a
  function and call it on the error `request_competing_rule_removed_before_relay_commit_fails_the_deferred_guard`
  already holds.
- *Retired producer.* Accepted as recorded. The reachable case is a dead-lettered relay delivery reopened after
  its run tree retired (90 days after finishing, `workflow/storage_retention.rs:17-21`); it fails closed, and
  `docs/inter_channel_agent_communication.md` says so. A stored hop still starts its run after the producer
  retires, which the converted escalation test keeps proving.
- *Unrecorded flake.* `logs/11A-P03-workflow-1.txt` has
  `workflow_action_dispatch_delayed_first_poll_checks_monotonic_window ... FAILED`; TASK names a doop test and a
  shared-memory test only. It passed alone in my run (`logs/11A-P03-B1-R1-reviewer-focused-2.txt`). Name it in
  TASK.
- *Records.* `COORDINATION.md` logs r5 under a header that still says "Revision: 4", and it changed after the
  snapshot, which is why the digest did not reproduce. No `11A-P03-B1` evidence file was supplied; I read the logs
  directly.
- *Allowance matrix.* The gate's "every agent `ELIGIBLE` grants gets 9" is covered arm by arm
  (`request_allowance_sql_matrix`), not as a comparison with the grants `ELIGIBLE` derives. Enough for me.
- *The rule form.* `save_request_rule` accepts any unit id of the company as `asking`, not only the ones the
  card offers; the saved row then shows that unit's name on the card. Harmless if every member sees the unit
  tree; worth a line if some do not.
- **Resolution history:** 2026-12-03 `11A-P03-B1-R2`: taken. The flake and the form's disposition are recorded in
  TASK; the mapping is `thread::inbound::commit_error`, asserted on the real commit error in
  `request_competing_rule_removed_before_relay_commit_fails_the_deferred_guard`.

# Batch recheck `11A-P03-B1-R2` and gate `11A-P03-D1` revision 5, 2026-12-03

Context: as for round B1-R1, except: artifact `0b8320c6d1715a2c3c738587e3ee5e4359b9a02e1db33ea0876a80fa3d7ec686`
(reproduced); gate `11A-P03-D1` revision 5, a delta on revision 4 recording a user decision (text as reviewed
retained at `logs/11A-P03-D1-r5-decision-as-reviewed.md`, sha256 `8fec39879288b062…`); round note `11A-P03-B1-R2-N1`.

## 11A-P03-B1-R2-F1 — The plan's own documents still state the rule the user changed

- **Classification:** actionable defect · **low** · records / requirements traceability.
- **Evidence:**
  - Gate r5 records the user's decision of 2026-12-03: a public desk is callable without a request rule at level
    0, chosen "over the confirmed proposal 1's 'the request rule is the only way in'".
  - `plan/11-access-rules/README.md:81` (proposal 1) still reads "The request rule is the only way in; no actor
    is exempt, the owner included", and the README (`4c8cbb2a…`, last written 12:22, before the decision) has no
    ruling on it. Its two other rulings of this phase are there ("Ruling on relayed message levels", the
    Builder's reach).
  - `plan/11-access-rules/03-requests-between-units.md` (`f3091c89…`, unchanged since gate r4) item 03B.3 still
    reads "The call is admitted only when the allowance for the destination desk's unit is not nothing", and its
    `channel_call_authority_` check line has no public-desk case. The relay-level decision got a "Moved" note in
    this file.
  - So the code, its tests and the user documents say one thing and the requirement documents p05 verifies
    against say another; only TASK holds the decision.
- **Required:** a ruling paragraph in the README beside the other two (the decision, its reason, what stays: a
  `participate` grant and the owner's run admit no call on a members-only desk), and a note at 03B.3 and on the
  `channel_call_authority_` check line. No code or test change.
- **Instruction lesson:** hypothesis — the ruling went into the gate delta because it arrived during a review,
  and the README step was skipped. Candidate (scope: this workflow, user decisions that change a requirement):
  write the ruling into the requirement document in the same edit as the gate delta. Two earlier rulings in this
  phase did so; one occurrence of the miss.
- **Resolution history:** 2026-12-03 open. 2026-12-03 `11A-P03-B1-R3` (artifact `1a89331e…`): **resolved.** The README has "Ruling on calls to public desks" beside the other two rulings, saying that it narrows proposal 1 and what stays (a `participate` grant and the owner's run admit no call on a members-only desk); 03B.3 carries the amendment and the `channel_call_authority_` check line names the public-desk case.

## 11A-P03-B1-R2-S1 — Optional notes

- **Classification:** optional suggestions.
- `docs/departments.md`, "Requests between departments": the opening says each request "is admitted only when
  the asking department may ask the asked department", and the list below says a call, relay or send to a public
  desk needs no rule. One clause in the opening ("a public desk aside") would remove the apparent conflict.
- `docs/workflow-operations.md`: "A caller who may not write to the room gets `channel_call.target_unavailable`"
  is now a caller whose department may not ask the room's department; and "agents call them by an id from their
  instructions, under a request rule" leaves out the same-department and neighbouring arms.
- `COORDINATION.md`: bump the header to revision 5 with the next entry (p03's acceptance). It is inside the
  digest, so not now.
- No evidence file exists for this batch; I read root's logs directly in both rounds.
- **Resolution history:** 2026-12-03 `11A-P03-B1-R3`: taken. The departments opener excepts targets open to anyone; the two workflow-operations sentences are corrected; the COORDINATION header waits for the acceptance entry; the evidence-file note stands as process feedback.
