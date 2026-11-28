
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
