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
