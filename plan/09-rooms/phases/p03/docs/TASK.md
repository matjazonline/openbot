# 09R-P03 — Agent turns and durable ordering

Current state (2026-11-26): **p03 accepted in phase** at digest `977fdd1f…033b` (B1 R3 PASS `09R-P03-B1-R3-N1`; B2 R2 PASS `09R-P03-B2-R2-N1`; coordination r18). Not integrated; uncommitted.

## Identity

- Plan/phase: `plan/09-rooms/` phase `p03` (`03-agent-turns-and-ordering.md`), ID prefix `09R-P03`.
- Workflow: implement-opus-reviewed-2_4 (skill dir `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`).
- Record root: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p03/docs/`.
- Agents: root = author A (this Claude Code session, Opus 5.5, effort unconfirmed; user authorized root authorship).
  Reviewer B: Opus 5.5/xhigh, agent `a2fc9db2afe82f398` (per the user's "use Opus5.5/xhigh for review"; continued
  from p02).
- Worktree/branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, `plan08_ph1`. HEAD `a2884c8d`.
- Starting point: p02 accepted in phase at digest `a94032b7a3c65d700decb4dc3a8675dac467e49df33d167815fe87a0cb80f275`
  (uncommitted, on p01's accepted artifact on `a2884c8d`). Review base = that artifact.
- Preserved pre-existing changes: the whole p01 + p02 diff and their uncommitted learnings.
- Snapshot exclusions: `plan/09-rooms/phases/p03/docs plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`.
- Scratch DBs: `openbot_p09p01_mac02`, `openbot_p09p01_mac02_test` (reused; sequential phases).
- Authorizations: user "p01 then continue in order"; no commit authorization.

## Coordination

- Authority `plan/09-rooms/COORDINATION.md`, checked at revision 14 (pinned `logs/coordination-r14.md`).
- Applicable: 09R-C001 r2 (roster deletion disables room bindings, cancels turns/discussions on every deletion path;
  admission/publication recheck the live `room_members` row `FOR KEY SHARE`), 09R-C002 r1 (room-run reviewer
  eligibility, `inspectable_runs`, roster removal racing a room turn delivery), 09R-C003 r3 items 1–5 (agent
  recipients via `record_on`; skip `matched` intents; explicit reply_to wait correlation; `room_reply_wait_`;
  origin cases incl. agent non-recursion and tool-call sends). Responses pending; dispositions are recorded in the
  gate.

## Requirements

`plan/09-rooms/03-agent-turns-and-ordering.md` batches 03A (response bindings and admission), 03B (thread order and
recovery), 03C (discussion limits and pause); README design 5–7, 9; AGENTS.md (competing-claimant tests, stack
budget, focused checks).

## Batches

- **B1 = 03A + 03B** plus the discussion record's identity fields (actor, initiating membership, inheritance):
  member response bindings and settings, provisioning, room actor, turn enqueue/order/busy, turn admission
  worker, lifecycle/slot release, publication with recipients and successors, history, roster deletion,
  09R-C001/C002/C003 items 1–5.
- **B2 = 03C**: turn allowance and deadline enforcement (`room.turn_limit`, `room.deadline`, sweep, closing),
  pause/resume.

## Gate 09R-P03-D1 r1 (2026-11-25)

Scope: every costly-to-unwind decision of p03 (schema, ownership, transactions, concurrency, authorization,
cross-subsystem contracts) for both batches. Basis: the investigation logs (`logs/investigation-*.md`) and the
spans re-read for this gate: `workflow_bindings` (schema :5251, principal-kind FK idiom :20152-20171),
`channel_reply_settings/contexts/runs` (:13002-13254, uniques :20103-20105), `channel_reply_owners` view
(:21614), `workflow_message_intents` (:5790), `room_members` (:16460, `room_members_kind_key`),
`room_message_addressees` (:16625), CANDIDATES (`message_intents.rs:138`), `admission.rs::admit` (`AdmissionClaim`,
`contracts.rs:111`), `check_run_as` (`bindings.rs:221`), `commit_as_on` (`inbound.rs:130-199`),
`write_destination_on` (`message_writer.rs:15`), `history_reader.rs::read_rows`, `history.rs::select`, the
`autonomous-response.yaml` base, p01 D1.6/D1.7/F3.

### D1.1 Room member response bindings (03A.1, 03A.2)

- `workflow_bindings` gains `member_principal_id uuid`. A **member binding** has `channel_id` = a room,
  `member_principal_id` = an agent member, `principal_id` NULL, `thread_id` NULL. The channel stays the single
  association target (03-principal-addresses' exclusive shape is unchanged); the member is the responder, not a
  second target. CHECK: `member_principal_id IS NULL OR (channel_id IS NOT NULL AND principal_id IS NULL AND
  thread_id IS NULL)`.
- Generated `active_member_principal_id = CASE WHEN active THEN member_principal_id END` and `member_kind =
  CASE WHEN member_principal_id IS NOT NULL THEN 'agent' END`, with FK `(company_id, channel_id,
  active_member_principal_id, member_kind) → room_members(company_id, channel_id, principal_id, member_kind)`
  (the existing `room_members_kind_key`) `DEFERRABLE INITIALLY DEFERRED`, no action. An active member binding
  therefore needs a live agent roster row at commit, and an activation racing a roster deletion is serialized
  by the FK's key-share lock (the same idiom as `workflow_bindings_principal_kind_fk`).
- Guard (`guard_room_member_binding`, BEFORE INSERT/UPDATE): a binding on a `kind='room'` channel must be a
  member binding (no observers, schedules, thread-scoped or manual bindings on rooms: one admission route); a
  member binding's channel must be a room; its configuration's workflow must be **owned by the member's agent**
  (`workflow_definitions.owner_agent_id` = the member principal's agent), so the binding cannot run another
  agent's workflow; message trigger `mentioned`. Unique partial index: one active member binding per
  `(company_id, channel_id, member_principal_id)`. The existing 8-binding cap and p01's 8-agent roster cap agree.
- CANDIDATES gains `AND binding.member_principal_id IS NULL`: member bindings never observe intents. Room
  intents then have no candidates (no settings context, no observers) and settle `none` after wait correlation.
  Company-wide bindings already cannot match (CANDIDATES requires exact target equality).

### D1.2 Member response settings (03A.1)

- `channel_reply_settings` gains `member_principal_id uuid`; uniqueness `(company_id, channel_id)` becomes
  `UNIQUE NULLS NOT DISTINCT (company_id, channel_id, member_principal_id)`; `(company_id, principal_id)` stays.
  A member row selects that member's binding (guard: binding's `member_principal_id` matches, room channel); a
  room may hold only member rows, a desk only the member-less row.
- `capture_channel_reply_context`, `guard_channel_reply_context` and the other settings readers (:18941,
  :21572) add `member_principal_id IS NULL`: a room intent never captures an ingress context. Configuration
  reuses `configure_reply_on` (account locks, `authorize_settings`, `validate_reviewers` — reviewers must be
  eligible on the room through `notification_principal_can_view`, 09R-C002 — and `write_settings`) with the
  member in `ConfigureChannelReply`. One responder per desk is unchanged; rooms get one per member, never the
  room's first binding.

### D1.3 Provisioning (03A.2)

- Adding an agent to a room (`add_room_member` and room creation's initial roster) provisions its member binding
  in the same transaction, after the roster insert: the agent's **owned autonomous workflow** (the one its
  direct binding runs; `owner_agent_id` uniqueness is untouched) at its current published version, a new
  binding row with id `ProvisioningKey::room_member(agent, room)`, `run_as` per D1.4, then a member settings row
  via `bootstrap_native_on` with the room contract (D1.8). The direct binding is neither reused as the target
  nor mutated.
- Re-adding an agent reactivates that same binding through a new configuration revision (fresh `run_as`,
  current published version); queued/active work from the old tenure was already cancelled (D1.10) and is not
  revived. An agent without an owned autonomous workflow joins without a binding; its turns are refused
  `room.unavailable` (visible, D1.5).
- Validation is the existing binding writer's (`save_binding_on`: version, resources, `check_run_as`) plus
  D1.1's guard. Provisioning order follows p01 D1.7 (account → company/unit → principals → gate → channel →
  roster) and appends binding → settings, as `create_company_agent_on` already does after its own locks.

### D1.4 Room automation actor (03A.4)

- One actor per room = the `run_as_user_id` of its member bindings' current revisions. A deferred constraint
  trigger on `workflow_bindings` and `workflow_binding_revisions` checks that all **active** member bindings of
  a room agree. No separate actor table.
- A new or reactivated member binding inherits the agreed actor; with no active member binding it takes the
  requester (who manages the unit, as roster edits require). Inheriting the stored actor is not a choice, so
  `check_run_as`'s "only the owner names someone else" rule applies only when the actor is chosen: the room
  command `set_room_agent_actor(room, user)` (persistence + use case here; UI in p05) writes a new revision for
  every member binding and bumps `channels.settings_revision` under the gate `ChangeSettings`, in one
  transaction; the existing rule governs who may name whom.
- Authority at every admission: the existing `authorize_association_on` (actor manages the room's unit) **plus**
  room use — the actor's person principal is a current roster member with a live participate grant, or the actor
  is the company owner. Failure refuses the turn `room.actor_unauthorized`; no actor is ever chosen from mention
  order, the model, or another binding.
- A discussion freezes the actor (D1.9). A turn whose frozen binding revision's `run_as` differs from its
  discussion's actor is refused `room.actor_changed`, so an actor change ends queued and successor work of
  older discussions instead of widening them.

### D1.5 Turns, order and visible outcomes (03A.5, 03B.1)

New tables (company-scoped FKs, reset note, no backfill):

- `room_threads (company_id, channel_id, thread_id) PK` → threads: `next_sequence bigint`, `paused bool`,
  `pause_revision bigint`, `paused_by`/`paused_at`. Created on demand; its row lock is **the thread gate** for
  sequence assignment, pause and successor enqueue.
- `room_discussions`: id, room, thread, root message, `initiator_principal_id`, `initiator_member_id`
  (the person's `room_members.id` tenure; NULL only for the company owner posting without membership),
  `actor_user_id`, `deadline`, `turns_reserved` (≤ `MAX_DISCUSSION_TURNS` 16), state `open | closed |
  expired | cancelled`, stop reason.
- `room_turns`: id, room, thread, `intent_id` (the message × room intent), `addressee_id` (UNIQUE
  `(company_id, addressee_id)` → one logical turn per message association × principal; replays reuse it),
  `member_principal_id`, `member_id` (the agent's tenure, no FK — like `notification_events.room_member_id`),
  `discussion_id` (NULL only for refused-at-acceptance rows), `sequence` (NULL unless queued), frozen
  `binding_id`, `binding_revision`, `settings_revision`, `contract`, `approval_policy`, `pause_revision`;
  state `queued | active | completed | refused | failed | cancelled` with a bounded typed `reason`
  (`room.busy`, `room.paused`, `room.unavailable`, `room.stale_binding`, `room.actor_unauthorized`,
  `room.actor_changed`, `room.member_removed`, `room.initiator_removed`, `room.wait_answered`,
  `room.admission_failed`, `room.turn_limit`, `room.deadline`, `room.no_reply`, `room.replied`,
  `room.publication_failed`, `room.run_failed`, `room.run_cancelled`, or a workflow refusal code ≤ 64 bytes);
  lease columns as on intents (`attempts ≤ 5`, `available_at`, `worker_id`, `claim_generation`,
  `lease_expires_at`) and `run_id` (FK runs) with a state-shape CHECK. **`UNIQUE (company_id, thread_id) WHERE
  state='active'`** is the thread's agent slot.
- **Enqueue at acceptance** (one function, two callers, same transaction as the message):
  (1) `commit_as_on` right after `create_intents`, for a **human-origin** room message whose intent is
  admissible; (2) room-turn publication (D1.8) for the published reply's successor intent. Agent- or
  system-origin room messages from any other path (relay, tool-call `message.send`, workflow writer, notices)
  start no turns and record none (they carry no agent addressees except via D1.8 anyway).
  Under `room_threads FOR UPDATE`: for each agent addressee in p02 position order: no active member binding →
  `refused room.unavailable`; paused → `refused room.paused`; otherwise freeze binding/settings revision,
  contract, policy. If pending (`queued`+`active`) + new queued > `MAX_PENDING_TURNS` (64), **every** would-be
  queued row of this message is written `refused room.busy` instead. Queued rows get consecutive sequences
  from `next_sequence` (first-mention order; later messages append). A human message with ≥ 1 queued turn
  creates its discussion (actor = the agreed actor of those bindings); person addressees get no turn rows.
- The message is always accepted; every outcome is a row (03A.5), read by p05's UI. Workflow refusals never
  become delivery retries.

### D1.6 Turn admission: one transaction, one slot (03A.3, 03B.2)

- `MessageAdmissionWorker::run` gains a room-turn pass using the same pool, lease length, backoff
  (`2·2^(n-1)` s), attempt cap (5) and shutdown. No second worker pool or room runtime.
- **Claim** (lease transaction): a turn is ready when it is `queued`, `available_at <= now`, its lease is absent
  or expired, it has the thread's lowest queued sequence, no turn on the thread is `active`, its intent is
  `done`, and the thread is not paused. `FOR UPDATE SKIP LOCKED`, per-company fair ranking like
  `claim_intents`. A ready turn whose intent outcome is `matched` settles `refused room.wait_answered` here
  without admission (09R-C003 item 2).
- **Admit** through `admission.rs::admit` with a new `AdmissionClaim::RoomTurn`. Inside the one transaction:
  `room_threads FOR SHARE` → the agent tenure `room_members.id FOR KEY SHARE` (missing → `refused
  room.member_removed`) → the discussion initiator tenure `FOR KEY SHARE` (missing → `refused
  room.initiator_removed`) or owner recheck → turn `FOR UPDATE` with the lease fence (`claim_holds`) → state
  and pause revision unchanged → binding active at the frozen revision and settings revision unchanged (else
  `refused room.stale_binding`; no substitution) → actor checks (D1.4) → the ordinary checks already in
  `admit` (archive, resources, readiness, replay, refusal replay, `admission_write::create` with
  `agent_manifest::capture_on` and the history snapshot) → `settle_claim` sets the turn `active` with `run_id`
  and inserts `channel_reply_runs(owner_kind='room_turn', room_turn_id, …)`. Two claimants cannot both commit:
  the lease fence and the partial unique slot index each refuse the second.
- The run is an ordinary message run: `trigger_id` = the turn's intent, source key `['message', message_id]`
  (so `thread_input_proven` and replay keep their meaning), association = the room, binding = the member
  binding at the frozen revision, `run_as` = the discussion actor. Input = the base input plus
  `room_members` (≤ 64 `@handle — Name (kind)` strings, untrusted) so the agent can address members.
- A `WorkflowRole` refusal settles the turn `refused` with that code; transient errors defer (attempts,
  backoff); 5 attempts → `failed room.admission_failed`. Refused/failed turns never held the slot; the next
  queued turn becomes ready.
- `channel_reply_runs` gains `owner_kind 'room_turn'` and `room_turn_id` (owner_id = COALESCE of the three);
  `guard_channel_reply_run` gets a room-turn branch (run matches the turn's binding/revision/room/thread/
  intent/actor, root run, turn active with this run); `channel_reply_owners` gains a third `UNION ALL` arm
  from `room_turns` (source = `channel_reply_source(intent)`). Completion, staging, approvals and the publisher
  read the view and so need no per-owner forks except D1.8.

### D1.7 Turn lifecycle and slot release (03B.3, 03B.5, 03B.6)

One lifecycle owner, in the database, so every path (worker, recovery, cancel, archive, retirement) settles:

- `AFTER INSERT OR UPDATE OF state ON channel_reply_decisions` for room-turn owners: `suppressed` →
  `completed room.no_reply`; `published` → `completed room.replied`; `failed` → `failed
  room.publication_failed`. `pending/claimed` (incl. approval waits) keep the slot.
- `AFTER UPDATE OF state ON workflow_runs` to a non-succeeded terminal state → `failed room.run_failed` /
  `cancelled room.run_cancelled`. A succeeded run always has a decision row (completion writes
  `suppressed|pending` for every owned run); a deferred check refuses a commit that leaves an active turn's
  run succeeded with no decision, so the slot cannot leak silently.
- Settling only moves a turn out of `active`/`queued`; terminal rows are immutable (guard).
- Worker loss: the existing lease recovery re-claims the **same** run (`recover_expired` → `retire_on`), the
  turn stays `active`; nothing admits another. Expired leases consume attempts; exhausted work terminates the
  run (→ trigger). A stale worker's completion is refused by the existing run fence, its publication by the
  decision claim generation, and it cannot release another turn's slot because release is keyed by its own
  run/decision. Retained preparations/proposals are reused as today; exactly-once provider execution across
  ambiguous failures is not claimed.
- Runtime cancellation for turns cancelled by a trigger (D1.10) or the deadline sweep (D1.11): the worker's
  room pass runs `cancel_room_turn_runs_on`, which cancels (via `controls::cancel_tree_on` as the system, like
  `cancel_for_archive_on`) every nonterminal run linked to a `cancelled` turn; pause calls the same function
  inside its own transaction (D1.12).

### D1.8 Publication, recipients and successors (03B.5; 09R-C003 items 1, 5)

- Contract: `ChannelReplyContract` gains optional `recipients: ReplyRecipients::Reference { ref }` validated
  against the output schema as an array of ≤ 16 strings. The room contract = the native contract +
  `recipients → /input/mentions`. The `autonomous-response.yaml` base gains optional input `room_members` and
  optional output `mentions` (array ≤ 16 of handle strings) on the draft and reply steps; the direct contract
  ignores it. Model prose, history and tool output are never a recipient source — only this structured field.
- Staging (`stage_on`) resolves `mentions` against the current roster (p02's handle rules, case-insensitive,
  leading `@` optional): resolved members become `recipients` (principal ids + handles) on the immutable
  proposal, unknown/non-member handles go to a bounded `unresolved_mentions` list (shown to reviewers, never
  addressed), self is dropped. Reviewers see both.
- `write_publication` for a room-turn owner, in this lock order: run (existing `lock_run_on`) →
  `room_threads FOR UPDATE` → turn tenure `FOR KEY SHARE` → recipients' roster rows `FOR KEY SHARE` (sorted) →
  turn `FOR UPDATE`. Refuse (decision fails, no message) unless the turn is `active` with this run, its tenure
  row exists, the thread is not paused at the turn's pause revision. **Author = the turn's member principal**;
  if the run's agent (`message_author_on`, the exchange's agent) is not that member's agent the publication is
  refused as impersonation. Recipients that left since staging are dropped (recorded on the decision).
- The message is written by `write_destination_on` with the author and recipients passed through, which calls
  p02's `room_addressing::record_on` (origin `agent`, `mention_source = structured` when recipients are
  non-empty, else `none`) instead of `record_workflow_message_on`: one header, never a second header or
  addressees under a `none` header. The body is rendered with a leading `@handle` per recipient and structured
  spans at those offsets. Other workflow-writer paths (tool-call `message.send`, non-turn final replies) keep
  `record_workflow_message_on`.
- In the same transaction: a successor intent for the message × room (origin `internal`, continuing the source
  intent's trace with `hop_count + 1`, admissible), then D1.5's enqueue in the turn's discussion (B2 adds the
  allowance/deadline checks), then the decision `published` (→ D1.7 settles the turn and releases the slot).
  Ordering guarantees successors append after already-queued turns and never jump ahead.
- A `no_reply` result releases the slot through the `suppressed` decision with no transcript entry.

### D1.9 Discussions and history (03A.4, 03B.4; schema in B1, bounds in B2)

- A discussion is rooted in one authenticated human message; successors inherit it; a model cannot mint one
  (D1.5 callers). It freezes the actor and the initiator's tenure, which admission rechecks (D1.6).
- History: the cutoff is admission, which happens only when the turn takes the slot, i.e. after every earlier
  turn's reply committed; `admission_history::capture_for` and the reader are reused unchanged. Room messages
  reach the model as `context.history` items with their real `author` labels and roles — data, not chat turns —
  and private agent exchanges stay per agent (`agent_history` selection is by agent), so another agent's public
  reply is never this agent's own assistant output, and direct history is not imported. The addressed request
  is the run input's `message`/`source_message`.

### D1.10 Roster deletion (09R-C001 r2)

`AFTER DELETE ON room_members` (fires for the use case, demotion trigger, root-membership, principal and
channel cascades):

- agent row: deactivate its active member binding (`active=false`, `state_revision+1`; the deferred FK of
  D1.1 then holds), cancel its `queued`/`active` turns (`room.member_removed`); runtime work follows via
  `cancel_room_turn_runs_on`.
- person row: cancel open discussions with `initiator_member_id = OLD.id` (`cancelled room.initiator_removed`)
  and their nonterminal turns.
- Rejoin mints a new tenure; cancelled rows stay terminal; a re-added agent's binding is reactivated only by D1.3.
- Admission and publication recheck the tenure `FOR KEY SHARE` in their own transactions (D1.6, D1.8), so a
  retirement that skips the channel gate (p01 F3) either commits first (then refusal) or waits for them.

### D1.11 Turn allowance and deadline (B2, 03C.1–03C.2)

- `MAX_DISCUSSION_TURNS = 16`, `DISCUSSION_DEADLINE = 15 min` as domain constants. Enqueue in a discussion
  reserves turns atomically under `room_threads FOR UPDATE` + discussion `FOR UPDATE`: targets beyond the
  allowance are written `refused room.turn_limit`, after the deadline `refused room.deadline`; the agent's own
  reply still publishes. Retries consume attempts, not turns. An edit or notification never resets anything.
- The worker's room pass expires discussions past their deadline: `expired`, nonterminal turns `cancelled
  room.deadline`, then `cancel_room_turn_runs_on`. A deferred trigger closes a discussion (`closed`) when its
  last turn settles with nothing nonterminal left.

### D1.12 Pause and resume (B2, 03C.3)

- `pause_room_thread` / `resume_room_thread` (persistence + use case; routes in p05). Authority: a current
  person room participant or the company owner.
- Pause, one transaction: room's gate as a reader → the active turn's run row (read, then locked, then
  re-verified after the next lock) → `room_threads FOR UPDATE` → `paused=true`, `pause_revision+1` → queued and
  active turns `cancelled room.paused` → `cancel_room_turn_runs_on` for the active run → discussions with
  nothing left `cancelled`. The run lock is taken before `room_threads`, matching publication's order.
- Live effects and publication observe the fence: the run is cancelled in the same commit (the worker's
  existing fenced renew/completion stops it); publication refuses on `paused`/turn state. Resume: `paused=false`,
  `pause_revision+1`; old cancelled turns never restart. Reading and human posts continue while paused; new
  addressed agent targets are `refused room.paused`.

### D1.13 Lock order (all new writers)

run → `room_threads` → roster rows (`FOR KEY SHARE`, sorted) → discussion → turns. Admission starts at
`room_threads` (its run does not exist yet) after `admit`'s existing account/company/association locks.
Completion holds the run and touches the turn through the D1.7 trigger (a subsequence). Roster deletion holds the
roster row and then touches turns/bindings, never `room_threads`; the readers' `KEY SHARE` locks conflict only
with it, and none of them waits on a lock it holds, so no cycle. Acceptance enqueue holds the channel gate and
the addressees' `KEY SHARE` (p02) before `room_threads`; only key-share locks precede it.

### Failure modes (summary)

Stale binding/settings → `room.stale_binding`; actor lost authority → `room.actor_unauthorized`; actor changed →
`room.actor_changed`; member/initiator removed → refusal at admission or cancellation via trigger; two workers →
one admission (fence + slot index); worker loss → same run resumes; publication after removal/pause →
refused, no message; poison admission → backoff, 5 attempts, `failed`, next turn proceeds; wait answer →
`room.wait_answered`, no turn; 65th pending → `room.busy` for the whole batch.

### Coordination dispositions

- **09R-C001 r2**: accepted. D1.10 drives binding deactivation, turn and discussion cancellation from the roster
  row deletion on every path; D1.6/D1.8 recheck the tenure `FOR KEY SHARE`. Tests: `room_retirement_*`,
  `room_membership_competing_turn_admission_*`, `…_publication_after_retirement_is_refused`.
- **09R-C002 r1**: accepted. B1 tests on a room run: `workflow_follow_reviewer_eligible` (member / removed member
  / admin), `ThreadActivityReader::inspectable_runs`, and a roster removal racing a room turn's publication.
- **09R-C003 r3**: item 1 — D1.8 (recipients via `record_on`; `record_workflow_message_on` kept only for non-turn
  writers). Item 2 — D1.6 (`matched` → `room.wait_answered`). Item 3 — p03 tests a room wait answered by an explicit
  product reply and by email; the composer half stays with p05. Item 4 — `room_reply_wait_` (double admission,
  competing answers). Item 5 — (a) final reply header `agent`/`structured|none` and a tool-call `message.send`
  header `agent`/`none`; (b) p03 routes no agent notice into a room (notices stay principal-inbox only) — recorded,
  nothing to assert beyond that; (c) non-recursion for a relay, a tool-call send and a final reply naming a person
  member's real `@handle` in prose: `agent` header, no `reply`, no `mention` addressee, no turn.

### Verification plan

Per batch, first `cargo test --locked --offline --lib <filter> -- --list` (nonzero count), then the run with
`TEST_DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02_test` (queues/sweeps under `own_database`).

- **B1 families**: `room_binding_` (provisioning on add/re-add, guards: person/other room/tenant/observer/
  schedule/second active/foreign workflow, actor agreement and change, deferred FK vs concurrent roster
  delete); `room_admission_` (addressed-only, unaddressed agent no turn, stale binding, visible refusals incl.
  no binding/actor unauthorized, actor changed, desk/direct regressions); `room_turn_order_` (two agents in
  order, second's history contains the first's committed reply under its author, private history separate);
  `room_turn_competing_` (two real workers race one thread → one run; stale completion vs reclaim);
  `room_turn_recovery_` (failures before/after admission, after model completion, before/after publication);
  `room_turn_wait_` (human answers a parked turn without the slot; another thread progresses);
  `room_turn_poison_` (two immediate polls do not reclaim an unchanged failure); `room_turn_busy_`;
  `room_reply_wait_`; `room_origin_` (C003.5); `room_retirement_`/`room_membership_competing_` (C001);
  C002 tests. Regression families: `channel_reply`, `message_admission`, `admission`, `relay`, `escalation`,
  `thread::`, the p02 `room_` families, `provisioning`, `bindings`.
- **B2 families**: `room_discussion_limits_` (branching, cycles across 16, deadline, outcomes, close);
  `room_pause_competing_` (pause vs claim, vs a live effect, vs publication; stale output never appears);
  `room_retirement_` (initiator removal).
- Each batch: `cargo fmt --all -- --check`, clippy (offline, `-D warnings`), `cargo sqlx prepare --check`,
  migrations on fresh scratch DBs, the affected-module command, `scripts/stack-budget.sh` on the new families.
  The full suite runs in p06.

## Gate 09R-P03-D1 r2 (2026-11-25) — amendments to r1 for review 09R-P03-D1-R1-N1

r1's text above stays as written; where r2 says "replaces", the r2 wording governs.

### F1 → D1.2 uniqueness (replaces r1's NULLS NOT DISTINCT key)

Drop `UNIQUE (company_id, channel_id)`. Three arbiters, one per target kind:
- desk: `UNIQUE INDEX channel_reply_settings_desk_key (company_id, channel_id) WHERE channel_id IS NOT NULL AND
  member_principal_id IS NULL`;
- room member: `UNIQUE (company_id, channel_id, member_principal_id)` (NULLS DISTINCT, so it does not constrain the other
  kinds);
- direct: the existing `UNIQUE (company_id, principal_id)`.
CHECK `member_principal_id IS NULL OR channel_id IS NOT NULL`. `write_settings` picks the matching arbiter:
`ON CONFLICT (company_id, channel_id) WHERE channel_id IS NOT NULL AND member_principal_id IS NULL`,
`ON CONFLICT (company_id, channel_id, member_principal_id)` or `ON CONFLICT (company_id, principal_id)`.
Verification (`room_binding_settings_keys_`): two direct agents each hold a settings row; a desk configure still upserts;
two members of one room each hold one; a second member-less row on a room and a second row for one member are refused.

### F2 → D1.1 guard split (replaces r1's single BEFORE guard on the head)

- Head, `BEFORE INSERT OR UPDATE ON workflow_bindings` — **shape only**: a binding on a `kind='room'` channel has a
  `member_principal_id`; a member binding's channel is a room, `principal_id`/`thread_id` NULL; `channel_id` and
  `member_principal_id` never change.
- Content, `BEFORE INSERT ON workflow_binding_revisions` joined to its head (`save_binding_on` always writes the head
  first, `bindings.rs:100-102`; revisions are immutable, :11963): for a member binding, the revision's version belongs to
  a workflow whose `owner_agent_id` is the member principal's agent, and `message_trigger = 'mentioned'`. Every later
  revision (re-add, actor change, ordinary edit) passes the same check.
Verification (`room_binding_guards_`): a revision naming another agent's workflow version and one with trigger `any`
are refused through `save_binding_on` and through raw SQL.

### F3 → every settings reader/writer keyed, the view carries the member (replaces "no per-owner forks")

- `channel_reply_owners` gains `member_principal_id` (NULL in the ingress and call arms, the turn's member in the room
  arm). Room arm: `delivery_policy` = the turn's intent's; `actor_id` = the discussion actor, which D1.4 makes equal to
  the frozen revision's `run_as` (otherwise the turn was refused); `settings_revision`, `contract`,
  `approval_policy` = the turn's frozen copies; `source` = `channel_reply_source(intent)`.
- Rust readers/writers and their key after p03:
  - `channel_reply.rs::settings_on` (:53), the port read (:106), `write_settings` (:366): key `(target, member)`;
    `ConfigureChannelReply` gains `member: Option<PrincipalId>` (only with a room target).
  - `channel_reply_completion.rs::policy_current_on` (:127): adds `member_principal_id IS NOT DISTINCT FROM
    root.member_principal_id`.
  - `action_account_hints.rs::call_hint_on` (:435), `agent.rs:683`, HTTP `workflows/channel_replies.rs:50`,
    `ui/authoring/channel_response.rs:59,104`, `ui/runs/mod.rs:366`: desk/direct readers, add `member_principal_id
    IS NULL` (a room has no member-less row, so these show nothing for rooms; p05 adds the room UI).
  - `application/workflow/channel_reply/mod.rs:88` is the `ChannelReplies` port trait (no SQL); its read gains the
    member parameter with the adapter.
- SQL readers: `capture_channel_reply_context` (:13131) and `guard_channel_reply_context` (:13165) add
  `member_principal_id IS NULL`; the call-launch check (:21572) adds it (a room cannot be a call target: it has no
  member-less settings); `guard_channel_reply_settings` (:13079) gains the member/room shape; :18941 is
  principal-keyed and needs nothing.
- The final implementation greps `channel_reply_settings` again and lists every hit in TASK.
Verification (`room_admission_member_policy_`): a room with two agent members under different approval policies:
each completion reviews under its own member's policy (and a policy edit on one member only affects that member's
runs); desk regression `channel_reply` family.

### F4 → readiness waits for a terminal intent (replaces "its intent is `done`")

Ready requires the intent's state ∈ {`done`, `failed`}. Outcome `matched` → `refused room.wait_answered`; state
`failed` → `failed room.intent_failed` at claim, never admitted (wait correlation unknown). Both settle without the
slot, so the next queued turn becomes ready.
Verification (`room_turn_recovery_failed_intent_`): drive the intent to `failed`; the turn settles visibly and the next
agent's queued turn is admitted.

### F5 → the slot is held until the linked run is terminal (amends D1.5, D1.7, D1.10, D1.11)

- New nonterminal state `cancelling`. The slot index becomes `UNIQUE (company_id, thread_id) WHERE state IN
  ('active','cancelling')`; readiness requires no turn on the thread in either state.
- Trigger/sweep cancellation: `queued` → `cancelled` directly; `active` whose run is nonterminal → `cancelling`
  (reason kept); `active` whose run is already terminal (succeeded with a pending/claimed decision) → `cancelled`
  directly, and its publication is refused by the turn-state check (the decision fails; the settle trigger is then a
  no-op on a terminal turn).
- D1.7's run-state trigger finalizes `cancelling` → `cancelled` when the run reaches any terminal state.
- Between the cancelling commit and the runtime cancel (`cancel_room_turn_runs_on`, run by the next worker room
  pass and also invoked right after the removal use case commits), no other turn on the thread is admitted. In that
  window the old run's final publication is refused (turn not `active`), and a `message.send` into the room by a removed
  agent is refused by p02's sender roster check. Other external effects are fenced only by the run's own
  cancellation. That is the existing runtime's guarantee, not a new one.
Verification (`room_retirement_cancelling_holds_the_slot`, B2 `room_discussion_limits_deadline_holds_the_slot`):
with A active and B queued, remove A (or pass the deadline); B is not admitted until A's run is cancelled. A
competing variant races the room pass against A's completion.

### F6 → full lock order; pause, the room pass and the sweep take the company prefix (replaces D1.13 and D1.12's order)

Order for every p03 writer:
account (`users FOR SHARE`, as `management::begin`/`authorize_company`) → company authority → channel row/gate in
shared modes only → run(s) (`lock_run_on`, then the subtree as `cancel_run_on` takes it) → `room_threads` →
roster rows `FOR KEY SHARE` (sorted) → discussion → turns.
- **Admission:** `admit`'s existing prefix (account, company, association) → `room_threads FOR SHARE` → tenures →
  turn. It holds no run lock (the run is new).
- **Completion:** the existing prefix and run → the D1.7 triggers touch the turn and discussion (a subsequence).
- **Publication:** the existing `prelock_with_native` → `authorize_run_with_locks` → `lock_run_on` →
  `recheck_routes_on` (channels `KEY SHARE`, shared) → `room_threads FOR UPDATE` → roster `KEY SHARE` → discussion →
  turn.
- **Pause/resume:** `management::begin` (account) → company `FOR SHARE` → read the active turn's run → lock it
  (`FOR UPDATE`) → `room_threads FOR UPDATE` → re-verify that the active/cancelling run is still the one locked
  (else roll back and retry once, then conflict) → turns → `cancel_room_turn_runs_on`. It takes no channel gate.
- **Room pass and deadline sweep:** per company, company lock `FOR SHARE` (as `archive_department_on` holds for
  `cancel_for_archive_on`) → runs in id order → turns.
- **Roster deletion:** the writer's existing prefix (company, principal, gate exclusive for use-case writers, channel
  `FOR UPDATE`) → roster delete → trigger touches bindings, discussions and turns. It never takes a run or
  `room_threads`. Its exclusive channel/roster locks conflict only with the shared channel and roster locks above.
  Every holder of those shared locks takes them after its run lock and never waits on a roster writer while holding
  a turn or `room_threads`, so no cycle.
- **Acceptance enqueue:** inbound's existing prefix (channel gate, thread-principal `KEY SHARE`, p02 roster `KEY
  SHARE`) → `room_threads FOR UPDATE` → turns. It holds no run.
Verification (`room_pause_competing_`): pause vs completion of the same run, pause vs an operator cancel, the room
pass vs a completion. Each finishes with no deadlock/serialization error surfaced, in both start orders.

### F7 → actor inheritance mechanism (amends D1.3/D1.4)

- `PreparedBinding` for a member binding carries `RunAs::RoomActor`. Under the room's channel row lock the writer
  reads the agreed actor (the `run_as` of the room's active member bindings' current revisions). If there is one, it
  is used and `check_run_as` treats it as **not chosen**: the owner-only rule is skipped, but
  `authorize_association_on(run_as)` (the actor still manages the unit) still applies. If there is none, the actor is
  the requester (a self choice). "Fresh `run_as`" in r1 D1.3 means exactly this value on re-add.
- If the inherited actor fails `authorize_association_on`, the roster add is **refused** with a typed `BadRequest`
  ("The room's automation actor no longer manages its unit; set a new actor first"). Nothing is written.
  `set_room_agent_actor` resolves it; that command keeps the existing choice rule.
Verification (`room_binding_actor_`): a non-owner manager adds an agent to a room whose actor is another manager;
a re-add after an actor change takes the new actor; an inherited actor without unit management refuses the add;
a non-owner naming another user through `set_room_agent_actor` is refused.

### F8 → member bindings are deleted with their agent or empty room (amends D1.3/D1.10)

- **Agent deletion:** `retire_agent_principal_on`'s retained check adds runs of the agent's member bindings ("This
  agent has room runs and cannot be deleted", the direct rule's analogue). Otherwise it clears and deletes the agent's
  member settings rows and member bindings alongside its direct ones.
- `room_turns` reference `(company_id, binding_id, binding_revision)` with `ON DELETE SET NULL (binding_id,
  binding_revision)`; the state CHECK allows NULL only on turns with no run. Queued turns were already cancelled by
  the roster deletion that precedes it (demotion deletes the roster first).
- **Room deletion:** `delete_channel` keeps its retained-history refusal (threads, runs, schedules) but no longer
  counts member bindings. For a room with no threads or runs it deletes the member settings and member bindings
  first, then the channel.
Verification (`room_retirement_agent_deletion_`, `room_retirement_room_deletion_`): delete a product-provisioned
agent after it was added to and removed from a room; delete a room whose only history is an agent's membership;
an agent with a room run is refused.

### F9 → added and named tests

- `room_turn_enqueue_competing_`: two human messages and one successor publication race on a new thread. Expect one
  `room_threads` row, unique consecutive sequences, and the cap honoured with `room.busy` on whole batches (filled to
  63 pending, then racing batches of 2).
- 09R-C003 item 3: `room_reply_wait_explicit_product_reply_answers_the_parked_turn` and
  `room_reply_wait_email_reply_answers_the_parked_turn`. Each asserts the wait resumes, `room.wait_answered` is set on
  the reply's turn, and no second run exists.
- The F1–F8 tests above sit in the families listed with them.

### S1 adopted → settle instead of refusing a succeeded run without a decision (replaces D1.7's deferred refusal)

A deferred constraint trigger on `workflow_runs` runs at commit, after completion has written any decision in the
same transaction (`batch_commit` writes the run state before `commit_on`). If the run succeeded and its turn is still
`active` with no decision row, it settles the turn `failed room.no_decision`, releasing the slot. A test asserts that
the shipped completion paths never reach it (every owned room run gets a decision).

## Gate 09R-P03-D1 r3 (2026-11-25) — amendments for review 09R-P03-D1-R2-N1

r1 and r2 stand, except where r3 says "replaces".

### F10 → no foreign key from turns to binding revisions (replaces r2 F8's `ON DELETE SET NULL`)

- `room_turns.binding_id`/`binding_revision` are frozen copies with **no foreign key**, like
  `notification_events.room_member_id`. Terminal turns therefore never change when a binding is deleted, and the
  immutability guard needs no exemption.
- Admission joins the binding at the frozen revision. If it is missing, inactive or moved on, the turn is `refused
  room.stale_binding`. Every run still has its own binding foreign key, and a member binding with runs cannot be
  deleted (r2 F8's retained check).
- Order correction: `retire_agent_principal_on` (`agent.rs:626`) runs **before** the demotion that deletes roster rows
  (`:628-637`). When it deletes member bindings, the agent's queued turns may still be `queued`. The demotion then
  cancels them through D1.10. A queued turn admitted in between finds no binding and is refused as stale. An
  active/cancelling turn has a run, so its binding is retained and the deletion is refused.
- Verification (`room_retirement_agent_deletion_`): delete an agent that has `room.busy`, refused and cancelled turns,
  and one still-queued turn. Deletion succeeds; the terminal rows are unchanged and the queued one ends `cancelled
  room.member_removed`.

### F11 → a live author check on every agent-authored room write (replaces r2 F5's "p02 sender roster check")

- `record_workflow_message_on` and the room-turn publication's `record_on` call share one check. For a room
  destination whose message role is `agent`, the author principal's `room_members` row is locked `FOR KEY SHARE`; if it
  is absent the write is refused (`Unauthorized`: the action or publication fails, and no message or delivery is
  written). This is the author half of 09R-C001 r2.
- It covers tool-call `message.send`, non-turn final replies and turn publication alike. `system`-role messages
  have no member author and are not checked.
- With it, the `cancelling` window does not let a removed agent post into the room. Other external effects remain
  fenced only by the run's own cancellation, as r2 states.
- Verification (`room_retirement_removed_agent_send_refused`): remove an agent whose turn run is cancelling; its
  `message.send` into the room is refused and leaves no message. Also run the `room_membership_competing_` variant
  where removal races the send.

### F12 → company lock mode for pause, the room pass and the sweep (replaces r2 F6's `FOR SHARE` for these three)

- Pause/resume, the room pass's `cancel_room_turn_runs_on` and the deadline sweep take the company row `FOR NO KEY
  UPDATE`, as `controls::control` and archive do before cancelling runs (`company_level_authority.rs:114`). This
  avoids two `FOR SHARE` holders deadlocking when either later needs a stronger lock. These three writers serialize
  per company with each other and with controls; they are rare and short, and do no model or provider work.
- Pause's room authority is read under that lock: a person room participant (live grant) or the owner. It takes no
  further company lock.
- Admission, completion and publication keep their existing prefixes.
- Verification (`room_pause_competing_`): two pauses on different threads of one company, and a pause racing the
  room pass. Both finish in both start orders.

### Reason list (amends D1.5)

Add `room.intent_failed` (r2 F4) and `room.no_decision` (r2 S1) to the bounded reason set.

## Gate 09R-P03-D1 r4 (2026-11-25) — mid-batch amendment: the turn input stays the message input

**Contradicted assumption (r1 D1.6, last bullet of "The run is an ordinary message run"):** "Input = the base input plus
`room_members`". Admission proves a run's thread input only when its input equals `trigger_input_on(message)` exactly.
`agent_history_sessions.rs::public_input_proven` makes that comparison. Its result becomes `workflow_agent_sessions.thread_input_proven`,
which `agent_history/scope.rs::boundary_on` requires before the agent may use its per-thread conversation; otherwise
the agent falls back to a private session. A roster in the input would either never match, or match only when
the roster did not move between preparation and admission. Either way the agent would lose its thread conversation
on the room thread without any error.

**Change (replaces that clause and r1 D1.8's `room_members` input):**
- A room turn's run input is exactly the message input (`message`, `source_message`, `subject`, `sender`), so the
  thread-input proof and replay equivalence are unchanged.
- `autonomous-response.yaml` gains only the optional output `mentions` (array ≤ 16 strings, each ≤ 160 bytes) on
  the draft and reply steps. No input field is added.
- Staging resolves each `mentions` entry against the current roster: by handle (an address slug, with an optional
  leading `@`), else by an exact case-insensitive display label that matches exactly one member. Anything else goes
  to `unresolved_mentions`. The agent learns names from the conversation it already sees: the request's `@handles`
  and the history items' `author` labels.
- Everything else in D1.8 stands: the field is the only recipient source, recipients are frozen on the proposal,
  and publication rechecks membership.

Verification: `room_turn_order_` asserts that the second agent's run has `thread_input_proven = true`, and that
`@handle` and display-label mentions both resolve; `room_origin_` asserts that an unknown or ambiguous name is recorded
unresolved and not addressed.

## Gate 09R-P03-D1 r5 (2026-11-25) — amendments for review 09R-P03-D1-R4-N1

r4 stands, with these changes:

- **F13 → the proof accepts a room-turn claim.** `agent_history_sessions.rs::public_input_proven` also accepts
  `AdmissionClaim::RoomTurn` when the claim's company is the command's and the turn's `intent_id` equals the run's
  trigger id. The turn's intent is read inside the admission transaction, together with the turn's message equal
  to the trigger message. It then applies the same `input == trigger_input_on(message)` comparison. The `Message`
  branch is unchanged. Every other `AdmissionClaim::Message`-only site is listed in TASK as it is handled:
  `admission.rs::admit` (association re-authorization), `claim_holds`, `settle_claim`, `admission_refusal_claims::settle_on`,
  `admission_source::notice_participation` (escalation notices only; not applicable to rooms),
  `channel_reply::link_run` (ingress only; room turns link in `settle_claim`) and `service.rs::admit`
  (`WorkflowOperation::AdmitMessage`). `room_turn_order_` keeps its `thread_input_proven = true` assertion.
- **Wording:** `mentions` is added to the workflow's top-level `output_schema` (whose `additionalProperties: false`
  requires it) as well as to the draft and reply steps. Each entry is bounded at 160 **characters** (the YAML
  `maxLength`). The contract's `recipients()` checks characters, and an entry over the bound refuses the result
  as invalid, as any other schema violation does.
- **Suggestion (not adopted in B1):** showing `@handle` beside history author labels changes the shared history
  reader for every channel. It is recorded for p05's room UI and documentation work instead.

## Gate 09R-P03-D1 r6 (2026-11-25) — mid-batch amendment: assumptions the B1 runtime contradicted

r1–r5 stand, with these changes. Each was found by the production-engine test
`room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion` (two agents, scripted model).

- **G1 → a reply in a room stays in the room (amends D1.8 and the message route contract).** Contradicted assumption:
  that a turn's final reply routes like a desk reply. `message.rs::reply_target_on` routes by the source's audience,
  and a product-composed room message is stored `external_conversation` with an RFC id, so the first agent's reply
  became an **email** to the asker, and the successor agent's run then failed: its source (the first agent's
  outbound reply) is neither received email nor internal (`only received email or internal messages can be
  answered`). Change: `RouteTarget::ReplyInternal` gains `conversation: bool`. When the source's target is a room,
  every reply (final reply and the explicit `message.reply` tool alike) is `ReplyInternal { conversation: true }`:
  a conversation entry in the room thread, `internal_only`, no delivery. Desks and principal inboxes are unchanged
  (`conversation: false` → note). The planner, the publish-plan matcher, `channel_reply_publication_matches`
  (`entry_kind`) and the proposal guard (`conversation` must equal "the context channel is a room") follow it.
  Email transport out of rooms stays p05's (09R-C003 item 6, `room_transport_`).
- **G2 → the final author comes from the member binding (makes D1.8's author rule concrete).** Contradicted
  assumption: that `message_author_on(Final)` yields the exchange's agent. The autonomous workflow ends on a
  `data.map` step, so the terminal execution has no exchange; on a desk target the author fell back to System and
  the fence refused the publication. Change: for a `Final` author whose run's binding has a `member_principal_id`,
  the author is that member; if the terminal execution's exchange names another agent the route is refused
  (impersonation). The SQL twin `workflow_message_sender` gets the same rule, so `workflow_message_author_matches`
  and the publication linkage check agree with the planner.
- **G3 → the successor intent's `internal` origin is proved by its published decision (amends D1.8).** Contradicted
  assumption: that origin `internal` needs nothing else. `message_internal_relay_proved` requires every `internal`
  intent's message to carry a relay delivery proof. Change: that deferred check also accepts a message that is the
  published reply of a `room_turn`-owned decision (same transaction). The origin stays `internal`, as gated.
- **G4 → room-turn owners are root runs.** `channel_reply_publish_authority::lock_run_on` and
  `agent_preparation.rs` equated "root run" with `owner_kind = 'ingress'`; both now use `owner_kind <> 'call'`.
- **G5 → dropped recipients are recorded on the decision.** D1.8's "recorded on the decision" is
  `channel_reply_decisions.dropped_recipients uuid[]` (NULL, or 1–16 ids and only when `published`).

Verification: the e2e test above (G1–G4), plus `room_reply_recipients_resolve_by_handle_then_unique_label` (unit);
the G1 desk/direct regressions are the existing reply route and publication suites, run in the focused checks.

## Gate 09R-P03-D1 r7 (2026-11-25) — amendments for review 09R-P03-D1-R6-N1

r6 stands, with these changes:

- **F14 → impersonation is checked over every completed exchange of the run (amends r6 G2).** For a `Final`
  author whose run's binding has a `member_principal_id`, `message_author_on` refuses the route when **any**
  completed `agent_history_exchanges` row of the run (not only the terminal execution's) names an agent other than
  the member's. `workflow_message_sender` applies the same rule: for a member run it yields the member only when no
  completed exchange of the run names another agent; otherwise the sender is NULL, so
  `workflow_message_author_matches` fails. Child runs have their own run ids and are not included. D1.1's revision
  guard (the member's own workflow) remains the first line; this is the second.
  Verification: `room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion` ends with
  `assert_foreign_exchange_refuses_authorship`. Positive case: the SQL sender is the member. Then, in a rolled-back
  transaction with triggers off, the run's exchange is re-pointed at the second agent. The SQL sender becomes NULL,
  and `final_reply_route_on` errs.
- **S2 adopted.** The proposal guard's `reply_email` branch now also requires that the context channel is not a
  room, so the database matches G1 until p05 decides email out of rooms.

## B1 implementation status (2026-11-25)

Implemented (compiles; focused tests below):
- Schema (p03 section of the init migration): member bindings, settings keys, `room_threads`, `room_discussions`,
  `room_turns`, enqueue/candidates functions, lifecycle triggers, roster-deletion trigger, agent author check,
  `channel_reply_owners` third arm, `dropped_recipients`, G1/G2/G3 SQL.
- Provisioning on roster add (`provisioning_room.rs`), actor inheritance (`check_room_run_as`),
  `set_room_agent_actor` (port, use case, persistence; `RoomMemberBinding { actor_chosen }`; audited as
  `room_updated`).
- Enqueue at inbound commit; persistence queue `workflow/room_turns.rs` (fair claim, fence, settle, explain, defer,
  reaper `cancel_turn_runs_on`, `reap_company_on` after a roster removal); `RoomTurns` pass inside
  `MessageAdmissionWorker` (`rooms` field; infra wires it).
- Admission claim arms (`claim_holds` incl. D1.4 room-use check, `settle_claim` → `activate_on`, refusal →
  `refuse_on`, F13 proof). Publication: staging resolves `mentions` (`room_reply.rs`), renders `@handle`s, freezes
  `room_recipients` in the integrity document; publication fence `room_reply::fence_on`, `record_on` with structured
  recipients via `write_destination_on(.., room)`, successor intent + `room_enqueue_turns` (`continue_on`).
- F8 deletion paths (agent: room-run retained check + member bindings/settings; room: member bindings removed when
  no history). F11 error mapped to `Forbidden`.

Tests so far (all pass): `rooms::turns::room_binding_roster_add_provisions_a_mentioned_member_binding_and_response`,
`rooms::turns::room_admission_addressed_agent_gets_one_turn_admitted_as_the_room_actor`,
`room_turn_e2e::room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion`.

Update (later 2026-11-25): r7 PASS. `rooms::turns::` now has 16 passing DB tests (isolated databases, since
claims are global): binding, admission, order ×2, busy, recovery ×2, wait (matched stand-in), competing workers,
competing enqueue, retirement ×4 (incl. cancelling holds the slot, reaper, rejoin, initiator), actor (F7 incl.
D1.4 room-use refusal), deletion ×2 (F8). Fix found by the actor test: `channel_reply::bootstrap_on` required the
binding's run_as to equal the requester; for a member row the room actor is checked by the binding writer instead.
The e2e test also covers 09R-C003 5(c) (prose @handle addresses nobody) and F14.

Update (B1 completion, 2026-11-25):
- Regression found by the first full lib run (`logs/b1-lib-suite-run1.txt`: 3442 passed, 1839 failed): the r4/r5
  F13 edit to `agent_history_sessions::public_input_proven` required a message trigger source before looking at
  the claim, so every manual/schedule admission failed `Invalid stored workflow record`. Fixed: a claim that is
  neither a message nor a room-turn claim proves nothing (`Ok(false)`) before the source is required.
  `lease_tests` 632 passed after the fix.
- Second full lib run (`logs/b1-lib-suite-run2.txt`): 5281 passed, 2 failed. (1) the known unrelated
  `doop_agent_current_preparation_reaches_ready_before_model_io` (fails on the base too, recorded since p01);
  (2) `templates::agent_workflow::tests::the_base_composes_to_itself_and_the_reviewed_mode_to_its_template` —
  caused by B1: the base response schema gained `mentions` (r4) but the shipped `reviewed-support.yaml` was not
  updated. Fixed (all five body schemas carry `mentions`); `templates::` 17 passed, and the fixture's consumers
  (`reviewed_delivery`, `authoring`, `fixtures::`, `provisioning`) pass.
- Added tests: `room_binding_guards_…`, `room_turn_poison_…` (persistence), and on the production engine
  `room_reply_wait_…`, `room_origin_tool_call_send_…`, plus the publication-fence check inside the order e2e test.
- Observation recorded by `room_reply_wait_`: which of two competing answers wins a wait is the intent workers'
  race. When the later-sequenced answer wins, its (addressed) turn stays `queued` behind the loser's turn until
  that run ends, then is refused `room.wait_answered`; it never runs and needs no slot. Visible but harmless (it counts toward
  the pending cap meanwhile); B2's D1.11 sweep applies to it like any queued turn. A question asked by a member run's workflow step is a `system` conversation entry
  (only the final reply is the member's, r6 G2).
- A member's own workflow must declare `mentions` in its response schema: the member contract is fixed
  (`room_contract`, recipients `/input/mentions`) and the bootstrap refuses a workflow without it (found while
  building `room_reply_wait_` on the shipped question example).

Verification-plan items without a dedicated test (gaps B1 declared at R1; **status after the B1-R1 corrections, B1-R2-S1:** items 1–3 are now asserted — see the corrections table and the added mapping rows below; item 4's "another thread progresses while one is parked" is asserted inside `room_reply_wait_…` (the plan's `room_turn_wait_` cases live under `room_reply_wait_` and `room_turn_wait_a_matched_intent_…`). Remaining declared gaps: the first agent's private tool output being absent from the second's request is by inspection; a publication failure before commit is by inspection of the single transaction):
- `room_turn_order_`: the second agent's model input containing the first's committed reply under its author, and
  private history kept separate — not asserted (the e2e test proves order, discussion, author and input proof only).
- `room_turn_recovery_`: failures after model completion and before/after publication — covered only by the shared
  channel-reply recovery families (`channel_reply`), not on a room turn.
- `room_turn_competing_`: stale completion vs reclaim — the stale-fence settle refusal is asserted in
  `room_turn_recovery_lost_claims_…`; a real worker completing late is not.
- `room_turn_wait_`: "another thread progresses while one is parked" — implied by the per-thread slot (competing
  workers test: four threads admit independently), not a parked-run scenario.

Remaining B1: snapshot, evidence manifest, batch review 09R-P03-B1-R1.

### B1 verification mapping (actual tests)

DB tests in `src/adapters/persistence/room_turn_tests.rs` (module `department::tests::rooms::turns`; each owns its
database through `own_database`, because the turn claim and the intent claim are global, as in production).
Production-engine test in `src/adapters/persistence/workflow/room_turn_e2e_tests.rs`.

| Criterion / gate item | Test | Decisive assertions |
| --- | --- | --- |
| D1.1/D1.3 member binding on roster add | `room_binding_roster_add_provisions_a_mentioned_member_binding_and_response` | active member binding, trigger `mentioned`, run_as = requester, settings row keyed by member with `recipients=/input/mentions`; no binding for a person |
| D1.4/F7 actor inherited, chosen, room use | `room_binding_actor_is_inherited_and_chosen_only_under_the_run_as_rule` | admin's add inherits owner; non-owner naming another → BadRequest; owner change moves every binding + settings + room revision; pre-change queued turn → `room.stale_binding`; non-member actor → `room.actor_unauthorized`; member actor → run actor = admin |
| D1.5/D1.6 enqueue, admission, input proof | `room_admission_addressed_agent_gets_one_turn_admitted_as_the_room_actor` | only addressed agent queued; discussion actor; waits for intent; admitted run actor/trigger, owner kind `room_turn`, `thread_input_proven` |
| D1.5 order and slot | `room_turn_order_one_slot_per_thread_in_addressee_order` | sequences 1,2 in addressee order, one discussion; second waits for the first run to end (`room.run_cancelled`), then runs |
| D1.5 visible refusals | `room_turn_order_a_paused_thread_and_an_unbound_agent_refuse_visibly` | `room.unavailable` with no sequence; `room.paused` |
| D1.5 cap | `room_turn_busy_refuses_a_whole_batch_past_the_pending_cap` | 63 pending + batch of 2 → both `room.busy`; a single turn still fits to 64 |
| D1.6 lease recovery | `room_turn_recovery_lost_claims_are_reclaimed_then_fail_visibly` | same head reclaimed with attempts 2..5; stale fence cannot settle; fifth lapse → `room.admission_failed`; next agent's head offered |
| r2 F4 failed intent | `room_turn_recovery_failed_intent_settles_and_the_next_turn_runs` | `room.intent_failed`, no run; next turn active |
| C003 item 2 | `room_turn_wait_a_matched_intent_admits_no_turn` | matched intent → `room.wait_answered`, no run (outcome set directly: stand-in for the wait match) |
| Competing admission | `room_turn_competing_workers_admit_each_turn_once` | 4 concurrent passes over 4 threads: exactly one active turn per thread, the head, 4 owner rows |
| Competing enqueue (F9) | `room_turn_enqueue_competing_messages_get_consecutive_sequences` | 6 concurrent writers: one `room_threads` row, sequences 1..10 |
| C001 r2 / D1.10 / r2 F5 | `room_retirement_member_removal_cancels_turns_and_disables_the_binding` | raw roster delete: active → `cancelling` (holds slot, claim empty), queued → `cancelled room.member_removed`, binding inactive; room pass cancels the run; next agent admitted |
| C001 rejoin + reaper | `room_retirement_removal_use_case_reaps_the_run_and_rejoin_revives_nothing` | use-case removal cancels the run at once; rejoin reactivates binding, old turn stays cancelled, new turn runs |
| C001 initiator | `room_retirement_initiator_removal_stops_the_discussion` | turns `room.initiator_removed`, discussion cancelled |
| F8 agent deletion (superseded by the R1-F6 row) | `room_retirement_agent_deletion_takes_its_member_bindings_unless_it_has_room_runs` | room run → Conflict "room runs", binding kept; membership-only agent deletes with bindings gone (or a pre-existing non-room retention reason) |
| F8 room deletion | `room_retirement_room_deletion_with_only_memberships_removes_member_bindings` | no bindings/settings left; a room with a thread still refused |
| C002 | `room_run_reviewer_eligibility_and_inspection_follow_the_room_read_rule` | member eligible; manager outside roster and outsider not; inspectable by owner only; removed member loses eligibility |
| C001 race | `room_membership_competing_removal_and_admission_never_leave_a_removed_member_running` | 4 rounds of pass vs removal: turn always `cancelled`, any run cancelled |
| D1.8 + r4 + r6 G1–G4 + C003 items 1, 5(a final reply), 5(c) | `room_turn_order_reply_addresses_the_next_agent_who_answers_in_the_same_discussion` (e2e) | reply authored by the member, body `@second Over to you`, conversation entry, header `agent`/`structured`, addressee second (label resolution), unresolved name recorded; successor intent `internal` hop+1/+2; second turn seq 2 same discussion, actor owner, `thread_input_proven`; prose `@owner` addresses nobody; F14 forged exchange refused by SQL sender and Rust route |
| D1.1 guards (r2 F2) | `room_binding_guards_refuse_other_triggers_foreign_workflows_and_split_actors` | a member revision with trigger `any` or another agent's version → `workflow_binding_revisions_room_member`; moving one member binding to another actor refused at commit, actor unchanged |
| D1.6 poison | `room_turn_poison_a_deferred_turn_is_not_reclaimed_by_immediate_polls` | after `defer_turn`, two immediate claims return nothing; turn `queued`, no run, `available_at` in the future |
| C003 items 2–4 (`room_reply_wait_`) | `room_reply_wait_an_explicit_answer_resumes_the_turn_and_a_competing_answer_is_ordinary` (e2e) | member's own workflow = shipped question example (+`mentions`); question is a room `conversation` entry (`system`) in the thread; two explicit product replies (`reply_to_message_id`, both addressing the agent): exactly one `matched` to the parked run; its turn has no run (refused `room.wait_answered`, or queued behind the loser); the loser's own turn runs (active, parked on its own question); the answered run succeeds and publishes the winning answer as the member |
| C003 item 3 by email | — | NOT EXERCISED: in a room the question is an internal conversation entry with no email (r6 G1), so there is nothing to answer by email until p05 brings email to rooms → p05 (with 09R-C003 item 6) |
| C003 5(a)/(c) tool call | `room_origin_tool_call_send_is_agent_authored_and_addresses_nobody` (e2e) | a room turn's model calls `message.send` to the room with the owner's real `@handle`: one message by the agent principal, own thread, `conversation`/`agent`/`none`, no addressee, no turn |
| C001 publication after retirement | `assert_retired_publication_is_refused` inside the order e2e test | on the real published proposal (turn forced back to `active`, triggers off, rolled back): fence holds with all present; another author refused; removed recipient → holds with `dropped = [recipient]`, no addressee; removed author → refused. Stand-in: production also reaps the run on removal (retirement tests) |
| D1.8 resolution unit | `room_reply::tests::room_reply_recipients_resolve_by_handle_then_unique_label` | handle/label/ambiguous/self/dedupe, render |
| R1-F1 second agent sees the first | `room_turn_order_reply_addresses_…` → `assert_second_agent_sees_the_first_reply` | captured second model request: two chat messages; `untrusted_history` = person's question + first reply (`agent`, `Assistant`, `@second Over to you`, `conversation`); first agent's raw output absent |
| R1-F2(a) publication retry | `assert_publication_retry_enqueues_nothing` (in the order e2e) | replay of `commit_reply_publication` → stored receipt; successors unchanged (one) |
| R1-F2(b) late worker after reclaim | `room_turn_competing_a_late_worker_after_reclaim_changes_nothing` | stale worker's `process` → turn still active with B's run; one run, one owner row |
| R1-F2(c) another thread while parked | `room_reply_wait_…` (e2e) | second thread's turn runs (active, own run) while the first run is parked |
| R1-F2(d) + R2-F2 removal vs publication | `room_membership_competing_removal_and_publication_never_publish_for_a_removed_member` (e2e) | 4 milestones; every round: ≤1 reply; reply exists ⇔ turn `completed room.replied`; no reply ⇒ `cancelled room.member_removed`; turn and run terminal |
| R1-F4 + R2-F1 lost claim / moved pause | `room_turn_recovery_a_lapsed_lease_is_reclaimed_and_a_moved_pause_is_explained` | lapsed lease → `Ok(false)`, turn queued; reclaimer defers (claim columns NULL) → late `settle_explained` `Ok(false)`, unchanged; reclaimed and run; moved pause → `room.paused` |
| R1-F5 agent without `mentions` | `room_binding_an_agent_that_cannot_answer_rooms_joins_without_a_binding` (e2e) | roster add succeeds, no member binding, turn `refused room.unavailable` |
| R1-F6 agent deletion success | `room_retirement_agent_deletion_takes_its_member_bindings_unless_it_has_room_runs` | bare agent deletes; bindings gone; terminal turns unchanged; queued → `cancelled room.member_removed`; member settings cleared |

## B1-R1 corrections (2026-11-25, review `09R-P03-B1-R1-N1`)

| Finding | Disposition | Change and evidence |
| --- | --- | --- |
| F1 (medium) second agent sees the first | fixed | `room_turn_order_reply_addresses_…` captures the second model request (`ScriptedExchange` check) and asserts via `assert_second_agent_sees_the_first_reply`: exactly two chat messages (no carried input/output pairs); `untrusted_history` holds the person's question and the first reply as `role=agent`, `author="Assistant"`, body `@second Over to you`, `conversation`; the first agent's raw output (`"Nobody Here"`, `"agent SECOND"`) appears nowhere. (`LlmTurn::into_body` made `pub(crate)` for the scenario.) |
| F2 (medium) stand-ins | fixed | (a) publication recovery: `assert_publication_retry_enqueues_nothing` replays `commit_reply_publication` for the real published claim → stored receipt, successor intents and successor turns unchanged (one). (b) `room_turn_competing_a_late_worker_after_reclaim_changes_nothing`: A's lease lapses, B reclaims and admits, A runs `RoomTurns::process` on its stale claim → turn still active with B's run; one run, one owner row. (c) `room_reply_wait_…` now opens a second thread while the first run is parked holding its slot: that turn runs (active, its own run, parks on its own question). (d) `room_membership_competing_removal_and_publication_never_publish_for_a_removed_member` (production engine): the model answer is held at a scenario barrier, released, and the roster removal fires at a milestone of the run — at once / proposal staged / decision exists / reply exists. Observed: rounds 0–2 `cancelled room.member_removed` with no agent message; round 3 published (`completed room.replied`) before the removal. Asserted in every round: at most one reply, any reply created before the removal committed, no `completed` turn without a reply, turn and run terminal. The fence-statement-vs-DELETE interleaving inside one millisecond is not forced; the lock argument (fence `FOR KEY SHARE` on the roster row blocks the DELETE until publication commits) is reviewed, and the commit-time author check (`room_message_addressing_author`) backs it. |
| F3 (low) coordination | fixed | COORDINATION r16: 09R-C003 response amended — item 3's email half handed to p05 with the reason (r6 G1). |
| F4 (low) lapsed lease → permanent refusal | fixed | `settle_explained` → `explain_on`: returns nothing (leave for reclaim) unless the claim still holds the turn with a live lease; then `room.paused` (gate paused or pause revision moved), `room.stale_binding`, `room.actor_unauthorized` (no room use **or no unit management** via `management::association_role_on`), else `room.unavailable`. Tests: `room_turn_recovery_a_lapsed_lease_is_reclaimed_and_a_moved_pause_is_explained` (lapsed → not refused, reclaimed and run; moved pause revision → `room.paused`); the actor test now also removes the member actor's admin role → `room.actor_unauthorized` (was `room.unavailable`). |
| F5 (low) agent without `mentions` | fixed | `provisioning_room`: the agent's own workflow is validated against `room_contract()` first; if it cannot carry `mentions`, the agent joins with no member binding (turns `room.unavailable`). `set_room_actor_on` only rewrites existing member bindings with their own stored, already-valid bundles, so it cannot hit the error. Test (e2e): `room_binding_an_agent_that_cannot_answer_rooms_joins_without_a_binding` (roster add succeeds, no member binding, turn `refused room.unavailable`; before the fix the add itself failed). |
| F6 (low) deletion success path | fixed + disposition | Test rewritten around the fixture's bare, never-published agent (the only kind that deletes; it still gets a member binding): it has a `refused room.wait_answered` turn, a `cancelled room.initiator_removed` turn and a turn still `queued` behind another agent's slot; deletion succeeds; member bindings gone; terminal rows unchanged; the queued turn ends `cancelled room.member_removed` (r3 F10's verification). `room.busy` is not among them (needs 64 pending turns; the busy path is covered by `room_turn_busy_`). The published agent with a room run is refused "room runs". **Disposition of r2 F8's "deletes the member settings rows":** the settings guard (`guard_channel_reply_settings`) refuses deleting a settings row while its principal exists ("clear the responder without deleting its revision"), and agent deletion demotes rather than deletes the principal — so the member settings row is **cleared** (binding/contract nulled, revision+1), exactly as the direct row; the test asserts no selecting row remains. |
| S1 | declined | Settling `matched`/failed turns off the head would change the gated claim (heads only, D1.5/D1.6). The behaviour is accurate and harmless (recorded above); B2's sweep applies. |
| S2 | adopted | `cancel_turn_runs` reaps each run in its own transaction and logs and continues on a failure. |

Noted from B (not a p03 finding): clippy with CI's exact flags (no `-A` allowances) fails on 12 pre-existing lints in 9 files p03 does not touch (`logs/b1-r1-reviewer-clippy-ci-flags.txt`); p03 adds none. For the plan owner.

## B1-R2 freeze (2026-11-25, resumed session)

- Resumed by a fresh root session (Opus 5.5, `/model` reports effort `high`; root authorship as recorded above).
  The previous B (`a2fc9db2afe82f398`) belongs to the earlier session and is not reachable; a fresh B is spawned
  with the same settings (Opus 5.5/xhigh, the user's review preference) and reads the records and originals.
- No source change after the `b1-r2-*` checks (find -newer over src/migrations/.sqlx/plan → nothing outside these records).
- Digest `6e433925491cbdc5c529ba5dd7f1404586c242dc02a1c23942e3986785737f9e` (HEAD `a2884c8d`, same exclusions;
  `logs/b1-r2-snapshot.txt`). Review base remains p02's `a94032b7…f275`; delta for the recheck = B1-R1 corrections
  over `f729a29e…d9f1`.
- Evidence manifest `logs/09R-P03-B1-R2.evidence.json`, validated (PASS 5, FAIL 1). The FAIL is the focused run's one
  failure, `doop_agent_current_preparation_reaches_ready_before_model_io`, the known unrelated failure recorded since p01
  (same assertion, outside room code); the room families pass inside that run.
- Coordination re-checked: revision 16, applicable notices unchanged (09R-C001 r2, 09R-C002 r1, 09R-C003 r3 + r16 response).
- Reviewer change (user, 2026-11-25: "reviewer should be fable5.2/high"): the Opus/xhigh recheck `a4facededc51c4a5f` was
  stopped mid-round (it left an unfinished draft `09R-P03-B1-R2-N1`); B is now Fable 5.2/high, fresh, rechecking the
  same digest `6e433925…737f9e`, note `09R-P03-B1-R2-N2`.

## B1-R2 corrections (2026-11-25, review `09R-P03-B1-R2-N2`, Fable 5.2/high)

| Finding | Disposition | Change and evidence |
| --- | --- | --- |
| R2-F1 (low) NULL `held` | fixed | `explain_on`: `held` is `COALESCE(…, false)`; doc says why. Test: `room_turn_recovery_a_lapsed_lease_…` now has a reclaimer claim then `defer_turn` (claim columns NULL), then the late worker's `settle_explained` → `Ok(false)`, turn `queued` unchanged. Without the fix the test fails with `error occurred while decoding column "held": unexpected null` (`logs/b1-r3-f1-without-fix.txt`, fix restored afterwards); with it, it passes. |
| R2-F2 (low) vacuous commit-order check | fixed | The race test drops the `created_at < removed_at` check (the reply is stamped when planned) and asserts in every round: reply exists ⇔ turn `(completed, room.replied)`; no reply ⇒ `(cancelled, room.member_removed)`. A reply published after the removal would leave the turn cancelled with a reply → fails. Repeated 4× with the lapsed-lease test: 4/4 (`logs/b1-r3-race-and-lapsed-repeat.txt`). |
| R2-S1 records | adopted | Mapping rows added for the R1/R2 tests; R1 gaps list annotated with their status; `logs/coordination-r16.md` pinned (sha256 `434ca48b…89ed`); `settle_explained` trait doc updated (paused, unit, lost claim); manifest split into the room families PASS and the broad focused run with its known unrelated FAIL; HANDOFF counts corrected (22 `rooms::turns`, 5 `room_turn_e2e`, 1 unit). |
| R2-S2 reaper memory | declined for B1 | The page is ordered by run id and each failure is its own transaction; a run whose cancellation fails persistently is a defect to fix, and the warning names it. Memory of failures would add state for a hypothetical. B2's sweep reuses the same reaper; revisit only with evidence. |

Checks on the corrected tree: `logs/b1-r3-room-families.txt` (`rooms::turns room_turn_e2e room_reply::`, 28 passed), `b1-r3-race-and-lapsed-repeat.txt`, `b1-r3-f1-without-fix.txt`, `b1-r3-fmt.txt`, `b1-r3-clippy.txt`, `b1-r3-sqlx-prepare-check.txt`, `b1-r3-stack-budget.txt`. No schema change, so migrations were not rerun (`b1-r2-migrate.txt` holds). The broad focused run `b1-r2-focused-run1.txt` (2017 passed, the one known unrelated failure) predates two test-only edits and the one-expression `explain_on` change; the affected families were rerun.
- B1-R3 freeze: digest `8f4fa3be12d29b6849656694e0eaa87aef0a6625ed2d52c171f2155d5e8016e3` (`logs/b1-r3-snapshot.txt`),
  manifest `logs/09R-P03-B1-R3.evidence.json` validated. Recheck 09R-P03-B1-R3 sent to B.

## B1 acceptance (2026-11-25)

- 09R-P03-B1-R3 (Fable 5.2/high, note `09R-P03-B1-R3-N1`): **PASS** for `8f4fa3be12d29b6849656694e0eaa87aef0a6625ed2d52c171f2155d5e8016e3`.
  Root recomputed the digest (match) and checked the live COORDINATION against the r16 pin (identical) before
  publishing r17. Manifest `logs/09R-P03-B1-R3.evidence.json` validated. No open actionable findings (R1, R2, R3).
- **B1 accepted in phase** (not integrated; uncommitted). R3-S1 (records) applied: first line, superseded F8 row. The
  author's two positive logs predate the deliberate revert/restore of `room_turns.rs`; B's own run and the
  stack-budget run postdate the restore.
- Carried gaps (non-blocking): publication failure before commit on a room turn — inspection; first agent's tool
  output absent from the second's input — inspection; C003 item 3 by email → p05; B2 must show the sweep covers
  queued turns stuck behind the head (R1-S1).

## B2 (03C) implementation (2026-11-25)

Starts on B1's accepted artifact `8f4fa3be…16e3` (review base for B2). Gated decisions applied as written:
D1.11, D1.12, r2 F5 (slot held while a run is live), r2 F6 (lock order), r3 F12 (company `FOR NO KEY UPDATE`).
No gate reopened.

**Schema / SQL (init migration):**
- `room_enqueue_turns`: the inherited discussion is read `FOR UPDATE` with its allowance (`16 - turns_reserved`) and
  `deadline <= clock_timestamp()`. In addressee order, each target not already refused gets a rank: past the deadline
  → `refused room.deadline`; rank beyond the allowance → `refused room.turn_limit`; else the busy cap → `room.busy`.
  `turns_reserved += admitted` (only queued turns reserve). A new discussion has allowance 16 and deadline now + 15
  min, as before. The function comment names the Rust constants.
- `room_discussions_due` partial index on `deadline WHERE state = 'open'` for the sweep.

**Rust:**
- `application/workflow/room_turns.rs`: `MAX_DISCUSSION_TURNS = 16`, `DISCUSSION_DEADLINE = 15 min` (beside
  `MAX_PENDING_TURNS`, which the database also enforces); `RoomTurnQueue::expire_discussions`; the pass runs it before
  the reaper and the claim.
- `adapters/persistence/workflow/room_turns.rs`:
  - `expire_discussions` / `expire_discussion_on`: one transaction per due discussion. Company `FOR NO KEY UPDATE` → its
    active runs `FOR UPDATE` (id order) → discussion `FOR UPDATE`, rechecked open and due → active runs re-read (moved →
    skip, next pass retries) → `cancel_room_turns(…, 'room.deadline')` → `expired`/`room.deadline` →
    `cancel_turn_runs_on`, so a live run is cancelled in the same commit and the slot frees with it.
  - `set_room_thread_paused` / `pause_on`: `management::begin` (account) → company `FOR NO KEY UPDATE`, with the authority
    read under it (owner, or a person `room_members` row with a live `participate` grant; also proves room/thread
    belong together; anyone else → not found) → the slot's run `FOR UPDATE` → `room_threads` (inserted if absent)
    `FOR UPDATE` → slot run re-verified (moved → roll back, retry once, then `Conflict`). Pause: `paused`,
    `pause_revision+1`, `paused_by` (user id), `paused_at`; `cancel_room_turns(…, 'room.paused')`; the thread's open
    discussions `cancelled`/`room.paused`; `cancel_turn_runs_on`. Resume: `paused=false`, revision+1, nothing restarts.
    Same state → no-op.
- Port `ChannelPersistence::set_room_thread_paused` (Postgres + 5 test doubles refuse as their siblings do);
  `ChannelUseCases::pause_room_thread` / `resume_room_thread` (routes are p05's).

**Consumers checked:**
- Publication fence (`room_reply::fence_on`): already refuses on a moved `pause_revision` / non-active turn, so a pause
  or sweep between model answer and publication refuses it.
- Admission (`claim_holds_on`): needs `discussion.state = 'open'` and the current pause revision.
- `explain_on`: reports `room.paused` for a moved revision; returns nothing for a lost claim (R2-F1 COALESCE). Pause and
  the sweep clear a queued turn's claim through `cancel_room_turns`.
- Close trigger: guarded by `state = 'open'`, so expired/cancelled discussions are not re-closed.
- The S1 (R1) turns that wait behind the head are covered: the sweep cancels every queued/active turn of the
  discussion, not just the head (`…deadline_sweep…`, the second turn of discussion 1).
- No Rust reader maps reason strings (the only use is a test); the per-message `room_turns` rows with their reasons are
  the message outcome record p05 renders.

**Derivation, recorded:** 03C.2's "a ninth repetition of an agent may be valid within the shared bound" cannot happen
with 16 turns. In one discussion every agent turn after the first follows another agent's reply, and a message addresses
an agent once, so an agent holds at most ⌈16/2⌉ = 8 turns. The tests show instead that no per-agent cap exists (A's
7 turns are all admitted in a branching cycle) and that the shared total binds.

### B2 verification mapping

| Criterion | Test | Decisive assertions |
| --- | --- | --- |
| 03C.1–2 cycles and branching across the bound; boundary answer published; outcomes visible; fresh request = new discussion (production engine) | `room_turn_e2e::room_discussion_limits_a_branching_cycle_stops_at_the_shared_allowance_and_a_new_request_starts_afresh` | 16 `completed room.replied` (= `MAX_DISCUSSION_TURNS`), A/B/C = 7/5/4; 8 `refused room.turn_limit`; one reply's successors split (one ran, one refused); 16 published; one discussion `closed`, `turns_reserved` 16; same-thread human request → new discussion, runs, `closed` with 1 |
| 03C.2 deadline/allowance at publication's enqueue | `room_turn_e2e::room_discussion_limits_successors_past_the_deadline_or_the_allowance_are_recorded_not_queued` | real successor intent and discussion; replayed `room_enqueue_turns` (rolled back): past deadline → `refused room.deadline`, no sequence, reserved unchanged; reserved 16 → `room.turn_limit`; reserved 15 → queued, reserved 16. **Stand-in:** a direct call, not a publication racing the clock (see gaps) |
| 03C.2 deadline sweep, slot, non-head turns, constants | `rooms::turns::room_discussion_limits_deadline_sweep_expires_the_discussion_and_holds_the_slot_until_its_run_ends` | deadline − created = `DISCUSSION_DEADLINE`; past it, one pass: discussion `expired room.deadline`, head and non-head turn `cancelled room.deadline`, run `cancelled`; discussion 2's turn active only after that, in the same pass; later pass leaves it |
| 03C.2 closing; no record without agent targets | `rooms::turns::room_discussion_limits_a_settled_discussion_closes_and_is_never_swept` | last turn settles → `closed`; a closed discussion past its deadline is not swept; a person-only mention → no turns, no discussion |
| 03C.3 pause/resume semantics and authority | `rooms::turns::room_pause_cancels_queued_and_running_work_and_resume_restarts_nothing` | admin outside the roster, stranger, wrong room → NotFound, revision unchanged; member pause: revision+1, `paused_by`, run `cancelled`, both turns `cancelled room.paused`, discussion `cancelled room.paused`; second pause no-op; human post accepted while paused, agent target `refused room.paused`; owner resume: revision+2, nothing old restarts, a new request runs; pause on a thread without agent work creates its gate |
| 03C.3 pause vs claim/admission (competing) | `rooms::turns::room_pause_competing_pause_and_admission_never_leave_a_turn_running` | 6 rounds, both start orders, real `RoomTurns::pass` vs pause: every turn `cancelled`, no live run |
| r3 F12 two pauses + the sweep in one company (competing) | `rooms::turns::room_pause_competing_pauses_and_the_sweep_in_one_company_all_finish` | 4 rounds, both orders: both pauses commit, the swept discussion `expired`, no live run on any thread (no deadlock) |
| 03C.3 pause vs publication; stale output never appears (production engine) | `room_turn_e2e::room_pause_competing_pause_and_publication_never_publish_past_the_fence` | 4 milestones; every round: ≤1 reply; reply ⇔ `completed room.replied`; no reply ⇒ `cancelled room.paused` |
| 03C.3 pause vs a live effect (production engine) | `room_turn_e2e::room_pause_competing_pause_before_a_tool_call_send_stops_the_effect` | pause commits while the model's `message.send` tool call is held; released afterwards; turn and run `cancelled`; no message by the agent |

Declared gaps (not claimed; status after B2-R1 in "B2-R1 corrections"):
- ~~A real publication committing after the deadline but before the sweep is not raced.~~ Closed by
  `room_discussion_limits_competing_deadline_and_publication_settle_one_way` (B2-R1-F1.3). Original note: Holding the company row to keep
  the sweep off also stalls the run (its own progress takes a company lock; observed), so the publication-time branch
  is a direct replay of `room_enqueue_turns` on a real successor intent.
- Pause vs live effect covers a tool call held before it reaches the runtime. An effect already executing when the pause
  commits relies on the run's cancellation and the existing effect fencing (D1.12: "the existing runtime's guarantee").
- Admission's fence does not test the deadline; the pass sweeps before it claims, so a discussion already due is
  expired first. A deadline passing between that pass's sweep and its claim can admit one turn late, which the next
  pass's sweep cancels (its run with it). Accepted as within D1.11 (the sweep is the gated owner of expiry).
- "Never restart the budget on an edit or notification": nothing in rooms re-enqueues on an edit or notification
  (enqueue's callers are the inbound commit — after `recognise_redelivery` returns early for a redelivered message,
  `thread/inbound.rs:170-196` — and publication's `continue_on`; a turn is unique per addressee row); no dedicated test.

### B2 checks and freeze

- `logs/b2-migrate.txt` (both scratch DBs dropped, recreated, migrated: PASS), `b2-fmt.txt`, `b2-clippy.txt`,
  `b2-sqlx-prepare-check.txt` (PASS), `b2-focused-run1.txt` (2046 passed, 1 failed = the known unrelated
  `doop_agent_current_preparation_reaches_ready_before_model_io`, same `9 vs 7` assertion as `b1-r2-focused-run1.txt`),
  `b2-stack-budget.txt` (`room_`, 244 passed at 2 MiB).
- `src/lib.rs`/`src/main.rs` have later mtimes than the checks: `cargo sqlx prepare` touched them; content equals HEAD.
- Freeze: digest `0001a2b10a827b8e9f618984ad71d17119b3045ca1d78351821a370860243aad` (`logs/b2-snapshot.txt`), same
  exclusions; coordination r17 pinned `logs/coordination-r17.md`; manifest `logs/09R-P03-B2-R1.evidence.json`.
  Batch review 09R-P03-B2-R1 sent to B.

## B2-R1 corrections (2026-11-26, review `09R-P03-B2-R1-N1`, Fable 5.2/high)

| Finding | Disposition | Change and evidence |
| --- | --- | --- |
| F1.1 (low) pause vs completion of the same run (r2 F6) | mapped | `room_pause_competing_pause_and_publication_never_publish_past_the_fence`: rounds 2–3 pause once the run's decision / reply exists, i.e. against the completing run's publication; rounds 0–1 against the run before completion. One start order per milestone: the pause is the second mover by construction, and the run's own completion is the first. |
| F1.2 (low) pause vs an operator cancel (r2 F6) | test added | `rooms::turns::room_pause_competing_pause_and_an_operator_cancel_of_the_same_run_both_finish`: 6 rounds, both start orders, the real `WorkflowRunTransitions::cancel` vs `pause_room_thread`. Each round: pause commits; cancel returns Applied / AlreadyTerminal / RevisionConflict (never an error or a hang); run `cancelled`; turn `cancelled` with `room.paused` or `room.run_cancelled`; gate paused. |
| F1.3 (low) room pass vs a completion; r2 F5's deadline variant | test added | `room_turn_e2e::room_discussion_limits_competing_deadline_and_publication_settle_one_way`: lock-free. The deadline moves into the past at 4 milestones of a real run whose reply addresses a second agent; the worker's sweep and publication race. Each round must be one of three outcomes (asserted exhaustively; anything else panics): sweep won (no reply, turn `cancelled room.deadline`, discussion `expired`, no successor); publication after the deadline (reply, `completed room.replied`, successor `refused room.deadline`, discussion `closed`); publication before (reply, successor queued then `cancelled room.deadline`, `expired`). The successor never runs (its listener takes 0 calls). Observed: rounds 0–1 sweep won, round 2 publication after the deadline, round 3 before. Round 2 is the production publication-time deadline branch, so the stand-in gap for it is closed. The replay test stays as the allowance (`turn_limit`, reserved 15 → queued) check. |
| S1 who paused/resumed | deferred to p05 | `paused_by` is kept while paused and cleared on resume, per the schema's check; the history of pauses and the run-history actor are rendering questions for p05. No B2 change. |
| S2 leftovers | adopted in part | Renamed `…_and_an_expired_one_starts_nothing` → `room_discussion_limits_a_settled_discussion_closes_and_is_never_swept`. `LimitRow` is now a named struct. Gate name `room_discussion_limits_deadline_holds_the_slot` ↔ actual `room_discussion_limits_deadline_sweep_expires_the_discussion_and_holds_the_slot_until_its_run_ends` (recorded here). Removed-member pause: by reading (the participant query requires the live roster row and grant; removal deletes both). File sizes and the 107 s cycle test: kept (a 16-turn bound on the production engine at the workers' poll); splitting the room test files is noted for p06. HANDOFF "Next" refreshed. |

Declared gaps after R1: the deadline at publication is now exercised on the production path (round 2 above); remaining
gaps are those listed under "B2 verification mapping" except the first, which is closed.
- B2-R2 freeze: checks `logs/b2-r2-room-families.txt` (39 passed), `b2-r2-stack-budget.txt` (246), `b2-r2-fmt.txt`,
  `b2-r2-clippy.txt`; digest `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`; manifest
  `logs/09R-P03-B2-R2.evidence.json`. Production code unchanged since R1 (test files and records only).

## p03 acceptance (2026-11-26)

- 09R-P03-B2-R2 (Fable 5.2/high, `09R-P03-B2-R2-N1`): **PASS** for `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`.
  Root recomputed the digest (match), checked COORDINATION against the r17 pin (identical) and validated the manifest
  before publishing r18. No open actionable findings in p03 (gate R1–R7, B1 R1–R3, B2 R1–R2).
- Added mapping rows (B2-R1): pause vs operator cancel → `room_pause_competing_pause_and_an_operator_cancel_of_the_same_run_both_finish`;
  room pass/deadline vs completion → `room_discussion_limits_competing_deadline_and_publication_settle_one_way`.
- **B2 and p03 accepted in phase** (not integrated; uncommitted). Combined effects: B2 was reviewed on B1's accepted
  base, and the B2 runs include every B1 family (room families 39/39, stack budget 246), so no separate combined review.
- Coordination r18: 09R-C001 r2, 09R-C002 r1 satisfied; 09R-C003 r3 remains for p05.
- Carried to later phases: p05 — pause/resume routes and rendering (who paused/resumed, B2-R1-S1), turn reasons as
  message outcomes, C003 item 3 composer/email halves and item 6; p06 — the full lib suite, the test-file split
  (`room_turn_tests.rs`, `room_turn_e2e_tests.rs` near 2,000 lines), the known unrelated
  `doop_agent_current_preparation_reaches_ready_before_model_io` failure.
- Reviewer observation kept: the deadline race's last round could in principle see the successor reach the model if a
  pass straddles the deadline update by milliseconds (the declared "admitted one pass late" case); not seen in 8 runs.
