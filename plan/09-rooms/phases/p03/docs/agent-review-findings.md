# 09R-P03 agent review findings

Reviewer B findings for phase p03 (plan 09 rooms), workflow `implement-opus-reviewed-2_4`. Notes: `agent-review-notes.md`.

## 09R-P03-D1-F1 — D1.2's settings uniqueness lets a company hold only one direct-agent settings row

- **Context:** gate 09R-P03-D1 r1, D1.2 (decision text l.38-39); note `09R-P03-D1-R1-N1`.
- **Classification:** actionable; severity **high** (the prescribed constraint breaks existing behaviour for every
  company with two agents); category correctness / schema.
- **Evidence:**
  - D1.2 replaces `UNIQUE (company_id, channel_id)` with `UNIQUE NULLS NOT DISTINCT (company_id, channel_id,
    member_principal_id)`.
  - A direct (agent principal) settings row has `channel_id` NULL (CHECK `num_nonnulls(channel_id, principal_id) =
    1`; uniques `:20103-20105`). It would also have `member_principal_id` NULL.
  - Under NULLS NOT DISTINCT every direct row in a company therefore has the key `(company, NULL, NULL)`, so the
    second agent's direct settings row collides.
  - Probe on a temporary copy of the shape, rolled back
    (`logs/d1-r1-reviewer-settings-uniqueness-probe.txt`): the second direct row fails with `duplicate key value
    violates unique constraint … Key (company_id, channel_id, member_principal_id)=(…, null, null)`.
  - Every product agent gets a direct settings row: `create_company_agent_on` → `provision_agent_workflow_on`
    (`company_agent.rs:91-102`); `agent.rs:683` maintains rows by `principal_id`.
- **Needed in r2:**
  - Use partial uniques, one per owner shape:
    - desk: `(company_id, channel_id) WHERE channel_id IS NOT NULL AND member_principal_id IS NULL`;
    - room member: `(company_id, channel_id, member_principal_id) WHERE member_principal_id IS NOT NULL`;
    - direct: `(company_id, principal_id)`, unchanged.
  - Name the `ON CONFLICT … WHERE …` arbiter each writer uses (see F3).
  - Verification: one company with two direct agents, one desk responder and two room members; each row is written
    and re-configured.
- **Lesson:** when a decision changes a constraint on a table whose rows have several shapes, check the new
  key against every shape, including the shapes that leave the new column NULL.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 (`logs/09R-P03-D1-r2-decision-text.md` "F1"). Recheck `09R-P03-D1-R2-N1`: **resolved in
    decision**.
    - Three arbiters: a desk partial index, a NULLS DISTINCT room-member unique, and the unchanged direct unique.
    - Each `ON CONFLICT … WHERE` target implies its partial index's predicate, so Postgres can infer the arbiter.
    - The CHECK `member_principal_id IS NULL OR channel_id IS NOT NULL` keeps member rows on channels.
    - The direct rows of two agents no longer share a key.
    - Test `room_binding_settings_keys_` named. Implementation pending.

## 09R-P03-D1-F2 — D1.1's binding guard runs on the head before the revision it checks exists

- **Context:** gate r1, D1.1 guard `guard_room_member_binding` (l.26-31), D1.3 re-add and D1.4
  `set_room_agent_actor` (both write new revisions).
- **Classification:** actionable; severity **medium** (as written, the guard either cannot run or can be bypassed by
  a later revision); category correctness / authorization.
- **Evidence:**
  - The guard is `BEFORE INSERT/UPDATE` on `workflow_bindings`. Two of its checks read the revision:
    - the configuration's workflow is owned by the member's agent;
    - the message trigger is `mentioned`.
  - Both facts live on `workflow_binding_revisions` (`version_id`, `message_trigger`).
  - `save_binding_on` writes the head first (`write_head`, `bindings.rs:100`) and the revision afterwards
    (`insert_configuration`, `:102`; the head's `configuration_revision` is a deferred FK). On insert, the guard
    therefore runs before the row it must read exists.
  - Every later revision (D1.3 re-add, D1.4's per-binding actor revision, and any edit through the existing binding
    writer) is inserted after the head UPDATE has already passed the guard. A revision that names another agent's
    workflow version, or the trigger `any`, is never checked.
- **Needed in r2:**
  - Split the guard by what each table can see:
    - **Head, BEFORE INSERT/UPDATE:** shape only. A binding on a room is a member binding, a member binding's
      channel is a room, and the channel and member are immutable.
    - **Content:** either `BEFORE INSERT ON workflow_binding_revisions`, joined to the head (which is always written
      first), or a deferred constraint trigger on both tables, like D1.4's agreement trigger.
  - Verification under `room_binding_`: refusals for a revision that names a foreign workflow version, and for one
    whose trigger is `any`, through `save_binding_on` and through raw SQL.
- **Lesson:** check a cross-table guard against the writer's actual insert order before choosing BEFORE or deferred.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F2". Recheck `09R-P03-D1-R2-N1`: **resolved in decision**.
    - The head trigger checks shape only, and channel and member are immutable.
    - The content check is `BEFORE INSERT ON workflow_binding_revisions`, joined to the head. The head is always
      written first (`bindings.rs:100-102`).
    - Revisions are immutable (`workflow_binding_revision_immutable`, `:11963`), so every revision is checked once at
      insert.
    - Test `room_binding_guards_` named.

## 09R-P03-D1-F3 — "No per-owner forks" is false: settings readers and writers are keyed by channel

- **Context:** gate r1, D1.6 last bullet (l.148-152: "Completion, staging, approvals and the publisher read the view
  and so need no per-owner forks except D1.8") and D1.2 (l.42-46, which lists only the SQL readers :18941/:21572).
- **Classification:** actionable; severity **medium** (completion would apply another member's policy; desk
  configuration would fail); category correctness / contract.
- **Evidence:**
  1. **`policy_current_on`** (`channel_reply_completion.rs:126-136`) re-reads `approval_policy` from
     `channel_reply_settings`:
     - its filter is `channel_id IS NOT DISTINCT FROM root.channel_id AND principal_id IS NOT DISTINCT FROM
       root.principal_id … FOR SHARE`, read with `fetch_optional`;
     - for a room-turn root (channel = room, principal NULL), that filter matches every member row, and the first
       one returned decides;
     - so member A's run is checked against member B's policy.
  2. **The view.** `channel_reply_owners` (`:21614-21629`) has no member column, so no reader that uses it can select
     the member's row.
  3. **`settings_on`** (`channel_reply.rs:45-60`) has the same `(channel, principal)` key.
  4. **The settings writer** uses `ON CONFLICT(company_id,channel_id)` (`channel_reply.rs:361-366`). After D1.2
     there is no arbiter for that target, so every desk configure errors ("no unique or exclusion constraint
     matching the ON CONFLICT specification").
  5. **`call_hint_on`** (`action_account_hints.rs:428-441`) reads settings by `channel_id` alone.
- **Needed in r2:**
  - Add `member_principal_id` to the view: NULL in the ingress and call arms, the turn's member in the room arm.
  - State the room arm's `delivery_policy` (the intent's) and `actor_id` (the discussion actor).
  - List every Rust settings reader and writer, key each on `(channel, principal, member)` with a matching
    `ON CONFLICT … WHERE` arbiter (F1), and drop the "no per-owner forks" claim.
  - Verification: a room with two agent members whose approval policies differ. Each member's completion reviews
    under its own policy, and a desk configure still upserts.
- **Lesson:** before claiming that readers need no change, grep the table's readers and writers rather than the
  view's consumers.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F3". Recheck `09R-P03-D1-R2-N1`: **resolved in decision**.
    - r2's reader/writer list matches my full grep: all 11 non-test `src` hits and SQL `:13079`, `:13131`, `:13165`,
      `:18941`, `:21572`.
    - `:18941` joins on `principal_id`, so member rows (principal NULL) are excluded as claimed.
    - The view carries the member, and the room arm's facts are named.
    - `policy_current_on` is keyed on the member.
    - Test `room_admission_member_policy_` named.

## 09R-P03-D1-F4 — A failed intent leaves its turn never ready and wedges the thread's queue

- **Context:** gate r1, D1.6 claim readiness (l.126-130: "its intent is `done`"), with "the thread's lowest queued
  sequence".
- **Classification:** actionable; severity **medium** (a liveness failure: the thread's agent queue stops for good in
  B1); category correctness / liveness.
- **Evidence:**
  - Intents also end `failed`:
    - `EXPIRE_SET` (`message_intents.rs:169-175`) sets `state='failed'` for a non-admitted intent;
    - `fail_expired_intents` (`:202-210`) applies it once `attempts >= MAX_INTENT_ATTEMPTS` and the lease has
      expired;
    - the claim path bounds attempts the same way (`:285`).
  - D1.1 has room intents settle `none` only when processing succeeds.
  - A queued turn whose intent ends `failed` is therefore never ready. Because readiness also requires the lowest
    queued sequence, every later turn on that thread is blocked behind it. The stuck turns still count toward
    `MAX_PENDING_TURNS`.
  - In B1 nothing settles the turn. B2's deadline sweep clears it only for that discussion, after 15 minutes.
- **Needed in r2:**
  - Readiness should wait for a **terminal** intent, not specifically `done`.
  - A turn whose intent ended `failed` settles at claim with a typed reason (for example `failed
    room.admission_failed`, or a new `room.intent_failed`). It is not admitted: the wait correlation is unknown,
    so admitting could double-handle a wait answer (09R-C003 item 2).
  - Verification under `room_turn_recovery_` or `room_turn_poison_`: drive a turn's intent to `failed`; the turn
    settles visibly, and the next agent's queued turn on the thread is admitted.
- **Lesson:** a readiness predicate that waits on another queue's success must say what happens when that queue
  fails.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F4". Recheck `09R-P03-D1-R2-N1`: **resolved in decision**.
    - Readiness requires the intent state to be `done` or `failed`.
    - `failed` is terminal: both paths back to `pending` start from `claimed` under `FENCE` (`message_intents.rs:398,
      408`).
    - A `failed` intent settles the turn `failed room.intent_failed` without admitting it.
    - Test `room_turn_recovery_failed_intent_` named. Add `room.intent_failed` to D1.5's reason list.
  - 2026-11-25 gate r3 (`logs/09R-P03-D1-r3-decision-text.md` "Reason list") adds `room.intent_failed`. Recheck
    `09R-P03-D1-R3-N1`: closed in decision.

## 09R-P03-D1-F5 — Roster removal and the deadline free the slot while the cancelled run is still live

- **Context:**
  - gate r1, D1.5 slot index `UNIQUE (company_id, thread_id) WHERE state='active'` (l.106-107);
  - D1.6 readiness "no turn on the thread is `active`" (l.127);
  - D1.10 (l.222-224) and D1.11 (l.237-238) cancel turns in the database;
  - D1.7 (l.172-175) leaves runtime cancellation to "the worker's room pass".
- **Classification:** actionable; severity **medium** (two runs at once on one thread; a removed agent keeps acting);
  category concurrency / ordering.
- **Evidence:**
  - The roster trigger and the deadline sweep set an `active` turn to `cancelled` in their own commit. The slot is
    free from then on, and the next queued turn (another agent's) is ready.
  - The cancelled turn's run stops only when a later room pass runs `cancel_room_turn_runs_on`. In between, the next
    turn can be admitted while the old run is still executing.
  - Plan 03B.2-03B.4 (`03-agent-turns-and-ordering.md:59-68`) require:
    - one nonterminal turn on the slot;
    - the slot held until the turn is terminal;
    - the history cutoff taken after earlier replies commit.
  - With the old run still executing:
    - its final publication is refused;
    - its live effects are not: a tool-call `message.send` into the room, or external tools, can land after the
      new turn's history cutoff;
    - for D1.10, those effects come from an agent that has been removed from the room.
  - D1.12 avoids this for pause by cancelling the run in the same transaction. D1.10 and D1.11 do not.
- **Needed in r2:**
  - Keep the slot until the linked run is terminal. For example:
    - cancellation sets a nonterminal `cancelling` state that the slot index includes;
    - D1.7's run-state trigger then finalizes it to `cancelled`.

    Alternatively, readiness requires that no turn on the thread has a nonterminal linked run.
  - State whether a cancelled turn's live effects are fenced in the meantime.
  - Verification under `room_retirement_` and B2 `room_discussion_limits_`: with A active and B queued, remove A (or
    expire the deadline); B is not admitted until A's run is cancelled. Add a competing variant.
- **Lesson:** when a database trigger cancels the owner of a resource that the runtime releases asynchronously,
  release the resource on the runtime's terminal state, not the owner's.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F5". Recheck `09R-P03-D1-R2-N1`: **resolved in decision** (slot).
    - `cancelling` is in the slot index and in readiness, and D1.7's run trigger finalizes it.
    - The window's effects claim is new finding **F11**.

## 09R-P03-D1-F6 — D1.13 omits the account/company prefix that every run mutator takes before the run

- **Context:** gate r1, D1.13 (l.256-261); D1.12 pause order (l.245-248); D1.7 room-pass cancellation "as the system,
  like `cancel_for_archive_on`" (l.172-175); D1.11 deadline sweep.
- **Classification:** actionable; severity **medium** (an inverted order against documented code invariants; any
  deadlock surfaces as aborted pause, sweep or completion transactions); category concurrency / lock order.
- **Evidence:**
  - Existing run mutators take company authority before the run:
    - `controls::control` locks `users FOR SHARE` → `authorize_company` → run `FOR UPDATE`, and says so: "Admission
      takes company authority before its parent run. Inverting this order deadlocks." (`controls.rs:77-90`, comment
      at `:82`);
    - `cancel_for_archive_on` documents "The caller holds the company lock" (`:195-196`), and its only caller,
      `archive_department_on`, does;
    - completion: "Account/company locks precede run locks" (`channel_reply_completion.rs:73`);
    - publication: `prelock_with_native` → `authorize_run_with_locks` → `lock_run_on`.
  - The new writers do not:
    - D1.12 pause goes gate reader → run → `room_threads` → `cancel_room_turn_runs_on` (whose
      `cancel_tree_on`/`cancel_run_on`, `controls.rs:226-296`, lock child runs, executions and jobs) with no company
      lock;
    - D1.7's room pass and D1.11's sweep call the same function "as the system" without the lock that
      `cancel_for_archive_on`'s caller holds.
  - D1.13 states only "run → room_threads → roster → discussion → turns". It does not place the gate:
    - pause takes it before the run;
    - publication touches `channels` after the run (`recheck_routes_on` `FOR KEY SHARE`, `message_writer.rs:143-156`,
      and p02 addressing).
- **Needed in r2:**
  - D1.13 states the full order: account/users → company (`authorize_company` / `authorize_run_with_locks`) → gate
    and channel (position stated, and reconciled with publication) → run → `room_threads` → roster (`KEY SHARE`,
    sorted) → discussion → turns → the run subtree as `cancel_run_on` takes it.
  - Pause, the room pass and the deadline sweep take the company lock before any run lock.
  - Verification: `room_pause_competing_` adds pause vs completion of the same run and pause vs an operator cancel.
    The room pass's cancellation races a completion. Each asserts no deadlock or serialization error surfaces.
- **Lesson:** a lock-order statement for new writers must include the prefix that existing writers on the same
  rows take, not only the new tables.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F6". Recheck `09R-P03-D1-R2-N1`: **resolved in decision** (order).
    - The full prefix is stated. Pause, the room pass and the sweep take company before run.
    - All roster deleters, admission, publication and completion take the company row `FOR NO KEY UPDATE`
      (`authorize_person_with_locks`, `lock_team`, `agent.rs:600`), so they serialize per company.
    - I found no cycle among the shared-mode writers: pause (one run), the room pass (runs by id) and the sweep.
    - The cited lock mode is new finding **F12**.

## 09R-P03-D1-F7 — The inherited actor fails `check_run_as` as written; the mechanism is unspecified

- **Context:** gate r1, D1.3 ("Validation is the existing binding writer's (`save_binding_on`: …, `check_run_as`)",
  l.61-63; "fresh `run_as`" on re-add, l.57) and D1.4 (inheritance "is not a choice", l.70-75).
- **Classification:** actionable; severity **low** (the decision names the intent; only the mechanism and an
  edge case are missing); category authorization / contract.
- **Evidence:**
  - `check_run_as` computes `chosen = current.is_none_or(|previous| previous.configuration.run_as() != run_as)`
    (`bindings.rs:238`), so a new binding always counts as chosen.
  - Example: a non-owner manager adds an agent to a room whose agreed actor is another user. The add is refused
    "Only the company owner may make a binding run as somebody else" (`:242-251`).
  - A re-add whose last revision named an older actor is refused the same way.
  - `check_run_as` also requires `authorize_association_on(run_as, …)` (`:235-237`). If the inherited actor has
    lost unit management, the roster add fails, and the decision does not say whether that is intended.
- **Needed in r2:**
  - Name the mechanism. For example, the prepared binding carries "inherited from room R", and `check_run_as` treats
    `run_as` equal to the room's agreed actor as not chosen.
  - Say what an add does when the inherited actor fails authorization: refuse the add with a typed error, or join
    without a binding and record `room.actor_unauthorized` turns.
  - Reconcile "fresh `run_as`" with "inherits".
  - Verification under `room_binding_`: a non-owner manager adds an agent; a re-add follows an actor change.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F7". Recheck `09R-P03-D1-R2-N1`: **resolved in decision**.
    - `RunAs::RoomActor` is read under the channel lock and is not a "choice"; `authorize_association_on` is kept.
    - An add is refused with a typed error when the inherited actor no longer manages the unit.
    - "Fresh `run_as`" is reconciled with inheritance.
    - Test `room_binding_actor_` named.

## 09R-P03-D1-F8 — Retained member bindings make agents and rooms undeletable; the decision does not say so

- **Context:** gate r1, D1.3 (a member binding per added agent) and D1.10 (removal deactivates and never deletes it);
  09R-C001 lists agent deletion as a retirement path.
- **Classification:** actionable; severity **low** (refusals, not corruption; it changes user-visible behaviour);
  category lifecycle / contract.
- **Evidence:**
  - **Agents.** A member binding's revisions reference the agent-owned workflow version through
    `workflow_binding_revisions_company_id_version_id_fkey` (`:10819`, no action).
    - `DELETE FROM agents` (`agent.rs:639`) cascades owner definitions (`:20429`) and versions (`:11409`).
    - `retire_agent_principal_on` deletes only bindings keyed by `principal_id` (`agent.rs:686`).
    - So deleting any agent that ever joined a room fails through `agent_delete_error` ("referenced by a retained
      workflow binding", `agent.rs:716`), even when the agent has no threads, runs or published agent revisions, which makes it deletable today (agent revisions are written only on publication, `agent_publication/storage.rs:123`).
    - p01's `room_retirement_leaving_and_rejoining_revives_nothing` (`room_tests.rs:1335-1388`) deletes an agent
      after room membership, but its fixture agent has no workflow, so it cannot detect this.
  - **Rooms.** `delete_channel` refuses any channel with `workflow_bindings` (`channel.rs:535`), so a room becomes
    undeletable once a provisioned agent has joined it. `room_retirement_room_unit_and_company_deletion`
    (`room_tests.rs:1394`) covers only person rosters.
- **Needed in r2:**
  - Decide one of:
    - delete the member binding and its settings row on agent retirement (as for direct bindings) and on room
      deletion when nothing retained references them;
    - or state the retention as intended, and the user-facing refusal.
  - Verification: delete a product-provisioned agent after it was added to and removed from a room; delete a room
    whose only history is an agent's membership.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F8". Recheck `09R-P03-D1-R2-N1`: **partly resolved**.
    - Member bindings and their settings are deleted with the agent, or with an empty room.
    - An agent with room runs is refused deletion.
    - The `SET NULL` design conflicts with the turn immutability guard; see new finding **F10**.

## 09R-P03-D1-F9 — The verification plan lacks a competing-enqueue test and named C003 item 3 tests

- **Context:** gate r1, verification plan (l.288-308); AGENTS.md ("When adding or changing a concurrency protocol,
  include a test with competing claimants"); 09R-C003 r3 item 3.
- **Classification:** actionable; severity **low**; category verification.
- **Evidence:**
  - Enqueue (D1.5) is a new concurrency protocol:
    - it creates the `room_threads` row on demand;
    - it assigns `next_sequence` under that row;
    - it applies the 64-turn cap across concurrent writers, the human message path and successor publication.
  - The B1 families test competing admission (`room_turn_competing_`) and the cap (`room_turn_busy_`), but no racing
    enqueuers.
  - The C003 disposition promises a room wait answered by an explicit product reply **and by email**. No family
    names those cases: `room_turn_wait_` and `room_reply_wait_` cover other cases.
- **Needed in r2:**
  - Add `room_turn_enqueue_competing_`: two human messages and one successor publication race on a new thread.
    Expect one `room_threads` row, unique consecutive sequences, and the cap honoured with `room.busy` on whole
    batches.
  - Name the C003 item 3 tests.
  - Map each of F1–F8's tests into the families.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "F9". Recheck `09R-P03-D1-R2-N1`: **resolved in decision**.
    - `room_turn_enqueue_competing_` added: a new thread, 63 pending turns, then racing batches of 2.
    - Both C003 item 3 tests are named.

## 09R-P03-D1-S1 — Settle, rather than refuse to commit, a succeeded turn run without a decision (non-blocking)

- **Context:** gate r1, D1.7 (l.162-164): "a deferred check refuses a commit that leaves an active turn's run succeeded
  with no decision".
- **Classification:** suggestion; non-blocking.
- **Evidence:** `prepare_on` returns `Unowned` unless the run succeeded at its End. If any such path is missed, the
  deferred check rolls back the completion, and the run retries until its leases are exhausted, instead of
  settling the turn.
- **Suggestion:** keep the check as a test assertion. In the schema, let the run-state trigger settle an active turn
  whose run succeeded without a decision as `failed room.no_reply` (or `room.run_failed`), so the slot is released.
- **Resolution history:** 2026-11-25 open (gate r1 review, `09R-P03-D1-R1-N1`).
  - 2026-11-25 gate r2 "S1 adopted". Recheck `09R-P03-D1-R2-N1`: **adopted**.
    - A deferred settle trigger replaces the refusal. It runs after completion's decision write in the same
      transaction.
    - The test asserts that the shipped paths never reach it.
    - Add `room.no_decision` to D1.5's reason list.
  - 2026-11-25 gate r3 "Reason list" adds `room.no_decision`. Recheck `09R-P03-D1-R3-N1`: closed in decision.

## 09R-P03-D1-F10 — r2's `ON DELETE SET NULL` on turns trips r1's terminal-turn immutability guard

- **Context:** gate r2 "F8" (l.126-131): turns reference `(company_id, binding_id, binding_revision)` `ON DELETE SET
  NULL`; the agent's member bindings are deleted in `retire_agent_principal_on`. r1 D1.7 (l.165) makes terminal turn
  rows immutable through a guard.
- **Classification:** actionable; severity **low** (agent deletion fails with an unmapped error, not corruption); category
  correctness / schema.
- **Evidence:**
  - A referential `SET NULL` is executed as an `UPDATE` on the referencing table and fires its BEFORE UPDATE
    triggers. Probe on temporary tables, rolled back (`logs/d1-r2-reviewer-set-null-immutability-probe.txt`):
    deleting the referenced revision fails with `terminal room turns are immutable`, raised from the RI action
    `UPDATE ONLY … SET "binding_id" = NULL, "binding_revision" = NULL`.
  - Terminal turns that keep a frozen binding and have no run are ordinary, so the retained-runs check does not
    exclude them:
    - `room.busy` (D1.5 freezes before the cap);
    - admission refusals;
    - queued turns cancelled `room.member_removed`. r2's own test ("added to and removed from a room") creates these
      as soon as the agent had a queued turn.
  - r2's premise "demotion deletes the roster first" is reversed. In `finish_agent_delete_on`,
    `retire_agent_principal_on` runs at `agent.rs:626`, before the demotion `UPDATE principals` at `:628-637`, which
    fires p01's roster deletion. So at binding-delete time the agent's queued turns are still `queued`.
    - That is harmless: `SET NULL` on a queued turn passes the "no run" CHECK, and the later roster trigger cancels
      it.
    - But the stated reason is wrong.
- **Needed in r3:**
  - Either exempt exactly this transition in the turn guard, following the existing idiom: allow an UPDATE that
    only nulls `(binding_id, binding_revision)` when `pg_trigger_depth() > 1` and the referenced binding is gone,
    like `guard_workflow_publication_snapshot` (`:11940-11953`);
  - or drop the FK and keep the frozen id as a plain value, like `member_id`.
  - Correct the order statement.
  - Verification under `room_retirement_agent_deletion_`: the deleted agent has a cancelled queued turn and a
    `room.busy` refusal.
- **Resolution history:** 2026-11-25 open (gate r2 recheck, `09R-P03-D1-R2-N1`).
  - 2026-11-25 gate r3 "F10". Recheck `09R-P03-D1-R3-N1`: **resolved in decision**.
    - Turns keep `binding_id` and `binding_revision` as frozen copies with no foreign key, so deleting a binding
      changes no turn row and the guard needs no exemption.
    - Admission joins the binding at the frozen revision and refuses a missing one as `room.stale_binding`.
    - A binding with runs stays protected twice: by r2's retained check and by `workflow_runs_binding_revision_fk`
      (`:11385`, no action), which I verified.
    - The order statement now matches `agent.rs:626` → `:628-637`.
    - The test covers terminal turns plus one queued turn.

## 09R-P03-D1-F11 — r2 cites a "p02 sender roster check" for a removed agent's `message.send`; I found none

- **Context:** gate r2 "F5" (l.75-78): "a `message.send` into the room by a removed agent is refused by p02's sender
  roster check".
- **Classification:** actionable; severity **low** (the slot fix stands; this concerns what the window can still
  emit); category authorization / contract (09R-C001).
- **Evidence:** in the workflow-writer path, nothing checks the authoring agent against `room_members`:
  - `message.send` plans a channel destination as a new thread with `RouteCheck::Channel`
    (`message_planner.rs:286-322`);
  - `recheck_routes_on` checks only that the channel exists (`message_writer.rs:103,143-156`);
  - `guard_room_message_addressing` checks **addressees**, not the author (`:16655-16679`);
  - no `thread_messages` trigger checks the author's roster row (triggers at `:8799`, `:8806`, `:13828`, `:16701`,
    `:19058`, `:19758`, `:20243`, `:20302`);
  - the association check covers the run's actor user (`association.rs:130-146`), who is still a member.

  So in the `cancelling` window, a removed agent's live run can still post into the room.
- **Needed in r3:** do one of the following, with a test that pins the chosen behaviour (`room_retirement_`):
  - add the fence: an agent-authored workflow-writer message into a room requires the author's live roster row,
    taken `FOR KEY SHARE` in the writer's transaction, else it is refused. This is cheap and matches 09R-C001 r2's
    "recheck the live `room_members` row";
  - or drop the claim and record the window as accepted.
- **Resolution history:** 2026-11-25 open (gate r2 recheck, `09R-P03-D1-R2-N1`).
  - 2026-11-25 gate r3 "F11". Recheck `09R-P03-D1-R3-N1`: **resolved in decision**.
    - One shared live-author check in `record_workflow_message_on` and in the turn's `record_on`: for agent-role
      messages into a room, `room_members` `FOR KEY SHARE` on `messages.author_principal_id` (`:4185`), refused when
      the row is absent.
    - It covers tool-call `message.send`.
    - The test names a competing variant.
    - Implementation note: apply the check by role and room, not only inside `record_workflow_message_on`'s
      `entry_kind = 'conversation'` filter (`room_addressing.rs:130`).

## 09R-P03-D1-F12 — r2's company `FOR SHARE` prefix cites the wrong precedent and leaves an upgrade hazard open

- **Context:** gate r2 "F6" (l.96-99): pause and the room pass/sweep take "company `FOR SHARE` (as
  `archive_department_on` holds for `cancel_for_archive_on`)".
- **Classification:** actionable; severity **low** (text correction plus one constraint on the implementation);
  category concurrency / lock order.
- **Evidence:**
  - Archive holds the company row `FOR NO KEY UPDATE`:
    `begin_department_write` → `company_level_authority::lock_team` (`company_level_authority.rs:114`).
  - The actual precedent for `FOR SHARE` before a run is `authorize_reviewer_on` (`authority.rs:2-20`), which
    explains why. `FOR SHARE` is therefore acceptable here.
  - However, two holders of `FOR SHARE` (two pauses, or a pause and a room pass) that then request the company row
    in a stronger mode would deadlock on the upgrade.
  - Pause's authority check ("a current person room participant or the company owner") is the likely place: the
    existing helpers `authorize_person_with_locks` / `authorize_company` lock companies `FOR NO KEY UPDATE`
    (`authority.rs:81`).
- **Needed in r3:**
  - Cite `authorize_reviewer_on`.
  - State that no step after the `FOR SHARE` lock in pause, resume, the room pass or the sweep takes the company row
    in a stronger mode. Pause's authority uses a share-mode check like `authorize_reviewer_on`.
  - Alternatively, use `FOR NO KEY UPDATE` like the other run mutators.
  - Verification: `room_pause_competing_` adds two concurrent pauses in one company (different threads).
- **Resolution history:** 2026-11-25 open (gate r2 recheck, `09R-P03-D1-R2-N1`).
  - 2026-11-25 gate r3 "F12". Recheck `09R-P03-D1-R3-N1`: **resolved in decision**.
    - Pause/resume, the room pass and the sweep take the company row `FOR NO KEY UPDATE` first, as `control`
      (`authorize_company` → `authority.rs:81`), archive (`company_level_authority.rs:114`) and run-deadline
      maintenance (`maintenance.rs:13`) do. Nothing later is stronger, so there is no upgrade.
    - Pause reads its authority under that lock.
    - Tests: two pauses in one company, and pause vs the room pass, in both start orders.

## 09R-P03-D1-F13 — r4's "the thread-input proof is unchanged" fails for the `RoomTurn` claim r1 mandates

- **Context:** gate r4 (`logs/09R-P03-D1-r4-decision-text.md`, l.13-14): "A room turn's run input is exactly the message
  input …, so the thread-input proof and replay equivalence are unchanged". r1 D1.6 admits turns "with a new
  `AdmissionClaim::RoomTurn`".
- **Classification:** actionable; severity **medium** (the amendment's central claim is false against the cited code,
  and the failure is the silent fallback r4 exists to prevent); category correctness / contract.
- **Evidence:**
  - `public_input_proven` (`agent_history_sessions.rs:111-130`, unchanged in the worktree) begins
    `let Some(AdmissionClaim::Message(claim)) = command.admission_claim() else { return Ok(false); };`.
    It then requires `claim.intent == command.trigger().trigger_id()` and only after that compares the input with
    `trigger_input_on`.
  - `AdmissionClaim` has only `Message` and `Schedule` (`contracts.rs:111-114`).
  - A `RoomTurn` claim therefore records `thread_input_proven = false` (`:37-38`) whatever the input is. In that case
    `boundary_on` (`agent_history/scope.rs:71-104`) returns `PrivateSession`, and the agent loses its thread
    conversation without an error: the outcome r4 describes for the roster input.
  - r4's own verification asserts `thread_input_proven = true`, so it would fail if implemented as written.
- **Needed in r5:** state the extension. `public_input_proven` accepts `AdmissionClaim::RoomTurn` when:
  - the claim's company is the command's company;
  - the turn's `intent_id` is the run's trigger id;

  It then applies the same `trigger_input_on(message)` equality. Keep `AdmissionClaim::Message` unchanged. Name the
  `room_turn_order_` assertion as the test (already listed).
- **Resolution history:** 2026-11-25 open (gate r4 review, `09R-P03-D1-R4-N1`).
  - 2026-11-25 gate r5 (`logs/09R-P03-D1-r5-decision-text.md`, sha256 `ec392472…f081`). Recheck `09R-P03-D1-R5-N1`:
    **resolved in decision**.
    - `public_input_proven` accepts `AdmissionClaim::RoomTurn` when the company matches and the turn's intent and
      message equal the trigger's, both read in the admission transaction. It then makes the same
      `trigger_input_on` comparison.
    - r5's list of the other `Message`-only sites matches my full grep of non-test `src`: `admission.rs:41`, `:115`,
      `:190`; `admission_refusal_claims.rs:15`; `admission_source.rs:118`; `channel_reply.rs:515`; `service.rs:54`.
      The only other hits are the two constructors.
    - The `room_turn_order_` assertion is kept.

## 09R-P03-D1-F14 — G2's impersonation check reads only the terminal execution, which never has an exchange in the shipped template

- **Context:** gate r6 G2 (`logs/09R-P03-D1-r6-decision-text.md` l.17-23): "if the terminal execution's exchange names
  another agent the route is refused (impersonation)". r1 D1.8 (l.191-193) stated the rule over "the run's agent".
- **Classification:** actionable; severity **low** (defence in depth: D1.1's content guard already pins the member's
  own workflow); category authorization / authorship.
- **Evidence:**
  - Rust `message_author_on` (`workflow/message.rs:313-344`, live tree) and the SQL twin `workflow_message_sender`
    (`:19598-19620`) both read the exchange only for the terminal execution (`execution_id = owner_execution`).
  - `autonomous-response.yaml` ends on `reply: type: data.map` (no exchange); the model runs in `draft` (`agent.run`).
  - So for every provisioned member binding, the actual agent is always NULL, the author is set to the member, and
    the impersonation refusal can never fire. G2 even states the cause ("the terminal execution has no exchange").
  - Whether content written into the room was produced by the member's agent therefore rests entirely on D1.1's
    revision guard (`guard_room_member_binding_revision`, owner agent) plus the authoring rules for agent-owned
    workflows. r6 cites neither.
- **Needed in r7:** choose one.
  - Make the check run-wide, in both the Rust and SQL twins: refuse when any completed `agent_history_exchanges` row
    of this run (child runs have their own run ids) names an agent other than the member's agent.
  - Or state that authorship rests on D1.1's owner guard, and cite the code that confines an agent-owned workflow's
    `agent.run` steps to its owner agent.
  - Test: a member-binding run whose non-terminal `agent.run` exchange names another agent is refused, or that
    workflow cannot be published.
- **Resolution history:** 2026-11-25 open (gate r6 review, `09R-P03-D1-R6-N1`).
  - 2026-11-25 gate r7 (`logs/09R-P03-D1-r7-decision-text.md`, sha256 `d069bde7…3c6e`). Recheck
    `09R-P03-D1-R7-N1`: **resolved** in the decision and in the live code.
    - `message_author_on` refuses when any completed exchange of the run has `agent_id IS DISTINCT FROM` the
      member's agent (`workflow/message.rs:335-349`).
    - The SQL twin `workflow_message_sender` yields the member only under the same `NOT EXISTS`, which also covers
      the terminal exchange the old arm checked.
    - A NULL member agent fails closed in both.
    - `assert_foreign_exchange_refuses_authorship` (`room_turn_e2e_tests.rs:310-375`) re-points the run's
      non-terminal `draft` exchange, so it would have passed the r6 check. The SQL sender goes from the member to
      NULL, and the planner route errs.

## 09R-P03-D1-S2 — Refuse `reply_email` proposals in the database for room contexts (non-blocking)

- **Context:** gate r6 G1: the proposal guard "follows" the rule that every reply in a room is
  `ReplyInternal { conversation: true }`.
- **Classification:** suggestion; non-blocking.
- **Evidence:**
  - `guard_channel_reply_proposal` (`:13636-13644`) ties `conversation` to room-ness inside the `reply_internal`
    branch.
  - Its `reply_email` branch does not exclude room contexts. Rooms keep address aliases, so a writer that bypasses
    the application could insert a `reply_email` proposal for a room context.
  - Publication would still refuse it, because the matcher (`channel_reply_publish_plan.rs:23-60`) compares the
    proposal with a fresh plan, and `reply_target_on` routes rooms to `ReplyInternal`.
- **Suggestion:** add `AND NOT <context channel is a room>` to the `reply_email` branch until p05 decides email out of
  rooms.
- **Resolution history:** 2026-11-25 open (gate r6 review, `09R-P03-D1-R6-N1`).
  - 2026-11-25 gate r7: **adopted**. The `reply_email` branch of `guard_channel_reply_proposal` now requires the context
    channel not to be a room. Recheck `09R-P03-D1-R7-N1`.

## 09R-P03-B1-R1-F1 — "The second agent sees the first" is unverified

- **Context:** batch review 09R-P03-B1-R1, artifact `f729a29e…d9f1`; note `09R-P03-B1-R1-N1`.
- **Classification:** actionable; severity **medium** (a core user-visible requirement and a named focused check
  without a test); category verification.
- **Evidence:**
  - The plan's 03B focused checks require that "`room_turn_order_` proves two agents respond in order **and the
    second sees the first**" (`03-agent-turns-and-ordering.md:82-83`). 03B.4 also requires real authors in the
    shared input and separate private histories; README design 5 says "the next agent sees earlier committed
    replies".
  - TASK "Verification-plan items without a dedicated test" declares this unasserted.
  - The e2e test (`room_turn_e2e_tests.rs:182-303`) asserts order, discussion, author, addressing and the input proof
    only.
  - The code makes the requirement plausible but not proven:
    - the admission capture includes every thread message up to the knowledge ceiling except internal notes
      (`admission_history.rs:40-57`);
    - agent conversations are keyed by `agent_id` (`agent_history_conversations`).

    Nothing checks that the first reply (an `internal_only` agent conversation entry, r6 G1) actually reaches the
    second model call with its author label, or that the first agent's private exchange does not.
- **Needed:** in the order e2e test, assert on the second scripted model request:
  - its `untrusted_history` contains the first reply's body under the first member's label, as history data, not an
    assistant turn;
  - it contains neither the first agent's private exchange nor its tool output.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **fixed** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). `assert_second_agent_sees_the_first_reply` checks the second agent's captured
    model request: two chat messages, the first reply in `untrusted_history` as `role=agent` under its author with
    the published body, the person's question, and none of the first agent's raw output. Passed in my run
    (`logs/b1-r2-reviewer-focused-run.txt`). The first agent's tool output is not exercised (no tool call in the
    script); accepted by inspection of the per-agent exchange store.

## 09R-P03-B1-R1-F2 — Named recovery, competing and wait checks, and C002's removal race, are not exercised on room turns

- **Context:** as F1. Named sources:
  - 03B focused checks (`03-agent-turns-and-ordering.md:82-86`);
  - gate r1 verification plan;
  - 09R-C002 r1 ("a roster removal racing a room notice/turn delivery");
  - 09R-C001 r2 (publication after a competing retirement);
  - AGENTS.md (competing claimants, not sequential mocks, for a new concurrency protocol).
- **Classification:** actionable; severity **medium** (four named obligations rest on stand-ins or are missing, and
  the room-specific publication path is new code); category verification.
- **Evidence (TASK declares all four as gaps):**
  1. `room_turn_recovery_`: no failure is injected after model completion or before/after publication on a **room
     turn**. Room publication adds its own steps inside the decision claim: `fence_on`, `continue_on` (successor
     intent plus enqueue) and `dropped_recipients` (`channel_reply_publish.rs:112-170`, `room_reply.rs:159-312`). The
     shared `channel_reply` families never reach them. Nothing shows that a retried publication enqueues successors
     exactly once.
  2. `room_turn_competing_`: "stale completion against reclaim" is shown only as a stale *fence settle*
     (`room_turn_recovery_lost_claims_…`), not as a real late worker completing after reclaim.
  3. `room_turn_wait_`: "another thread progresses" while one turn is parked on a human wait is only implied by
     the competing-workers test.
  4. **Removal racing publication:** C002 r1 and C001 r2 ask for a race. `assert_retired_publication_is_refused`
     is sequential: the turn is forced back to `active` with triggers off, then rolled back. The tenure
     `FOR KEY SHARE` versus roster delete in `fence_on` is a new concurrency protocol with no competing test.
     Admission versus removal *is* raced (`room_membership_competing_…`).
- **Needed:** add room-turn tests for 1–4:
  - publication fails before commit, then the retry publishes once with one successor batch; a crash after commit
    returns the stored outcome with no second enqueue;
  - a reclaimed run's late completion is refused;
  - a parked turn in thread A while thread B admits and publishes;
  - concurrent publication and roster removal, in both orders, where either the reply publishes before removal or
    the decision fails with no message.

  Any check that truly cannot run must be recorded as unavailable with a reason, not left implied.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **items 1–3 fixed; item 4 not established** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). (1) the replayed publication returns the stored
    receipt with no second successor intent or turn; failure before commit is by inspection of the single
    transaction. (2) `room_turn_competing_a_late_worker_after_reclaim_changes_nothing`. (3) `room_reply_wait_…` runs a
    second thread while the first is parked. (4) the race test exists and ran in both orders, but its commit-order
    assertion cannot fail on a reply published after the removal: continued as `09R-P03-B1-R2-F2`. This finding
    closes when that one does.
  - 2026-11-25 **fixed** (recheck B1-R3, `09R-P03-B1-R3-N1`, artifact `8f4fa3be…16e3`, reviewer Fable 5.2/high): item 4 closed with `09R-P03-B1-R2-F2`; the race test now asserts reply ⇔
    `completed room.replied` in every round.

## 09R-P03-B1-R1-F3 — C003 item 3's email half moved to p05 without a coordination record

- **Context:** 09R-C003 r3 item 3 ("p03 tests a room wait answered by an explicit product reply and by email"); TASK
  mapping "C003 item 3 by email — NOT EXERCISED → p05"; HANDOFF.
- **Classification:** actionable; severity **low** (records/coordination); category coordination.
- **Evidence:**
  - The deferral is sound on the merits: after r6 G1 a room question is an internal conversation entry with no
    e-mail, so there is nothing to answer by email until p05 brings email to rooms.
  - But COORDINATION r15 still records "p03 -> accepted for items 1–5" (`COORDINATION.md:115`, `:130`). No notice
    revision or response assigns the email case to p05. p05 reads only the notices, so it would not learn of the
    obligation.
- **Needed:** a coordination revision, either C003 r4 or a recorded p03 response, that moves item 3's email case to
  p05 with the G1 rationale, with p05's response pending, and a matching TASK disposition line.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **fixed** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). COORDINATION r16: the 09R-C003 response hands item 3's email half to p05 with the
    r6 G1 reason, p05 pending; TASK's mapping row agrees. A `logs/coordination-r16.md` pin is suggested
    (`09R-P03-B1-R2-S1`).

## 09R-P03-B1-R1-F4 — A lapsed lease or a lost actor authority settles the turn with the wrong permanent reason

- **Context:** D1.6 (transient errors defer; attempts are consumed), D1.4 (`room.actor_unauthorized`).
- **Classification:** actionable; severity **low** (rare timing or authority cases; wrong visible outcome, no
  integrity loss); category correctness.
- **Evidence:**
  - `claim_holds_on` requires `turn.lease_expires_at > clock_timestamp()` (`room_turns.rs:359`).
  - If the lease lapses before the admission transaction reaches it, `admit` returns `Stale`, and
    `RoomTurns::process` calls `settle_explained`.
  - The turn `FENCE` (`room_turns.rs:16-17`) checks only state, worker and generation. The intent `FENCE` also
    requires a live lease (`message_intents.rs:165-167`). So while no other worker has re-claimed it, the expired
    claimant still settles the turn.
  - `settle_explained` finds the binding and actor fine and falls through to `'room.unavailable'`
    (`room_turns.rs:159-186`). The turn is refused for good instead of being reclaimed with an attempt consumed.
  - The same fall-through mislabels two other cases:
    - an actor who lost unit management (`authorize_association_on` → `NotFound` → `Refused("unavailable")`) gets
      `room.unavailable` rather than D1.4's `room.actor_unauthorized`;
    - a pause between claim and admission gets `room.unavailable` rather than `room.paused`.
- **Needed:**
  - Require a live lease in the turn `FENCE`, as intents do.
  - On a `Stale` caused by a lapsed lease, leave the turn for reclaim.
  - In `settle_explained`, add the unit-management check (`room.actor_unauthorized`) and the pause check
    (`room.paused`).
  - Test: a lapsed claim is reclaimed rather than refused; an actor who lost unit management gives
    `room.actor_unauthorized`.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **fixed** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). `explain_on` returns nothing for a claim that no longer holds with a live lease and
    explains `room.paused`, `room.stale_binding`, `room.actor_unauthorized` (room use or unit management) before
    `room.unavailable`; tests `room_turn_recovery_a_lapsed_lease_…` and the actor test's lost-admin step pass. The
    `FENCE` itself still has no lease condition; no remaining wrong outcome found. The fix introduced a separate low
    defect, `09R-P03-B1-R2-F1` (NULL `held` on a queued, unclaimed turn).

## 09R-P03-B1-R1-F5 — Adding an agent whose own workflow lacks `mentions` fails the whole roster add

- **Context:** D1.3 ("an agent without an owned autonomous workflow joins without a binding; its turns are refused
  `room.unavailable`"); TASK B1 completion note ("the bootstrap refuses a workflow without it").
- **Classification:** actionable; severity **low** (user-facing failure on the roster path; the shipped templates
  carry `mentions`); category correctness / UX.
- **Evidence:**
  - `provision_room_member_on` runs inside the roster transaction (`provisioning_room.rs:11-81`) and propagates
    `bootstrap_member_on`'s error.
  - With the fixed room contract (`recipients=/input/mentions`, `channel_reply.rs` `room_contract`),
    `ChannelReplyContract::validate` refuses a workflow whose output schema lacks `mentions`. The error is
    `BadRequest("Invalid channel response contract or result; …")` (`contract.rs:188-213,252-254`).
  - So adding such an agent, or calling `set_room_agent_actor` for a room containing one, fails as a whole with an
    error that names neither the agent nor its workflow.
  - Agents can run a picked workflow; the shipped question example needed `mentions` added for `room_reply_wait_`.
- **Needed:** decide and test one of:
  - such an agent joins without a member binding, and its turns are refused `room.unavailable`, consistent with D1.3;
  - or a typed refusal names the agent and the missing `mentions` output.

  In either case, `set_room_agent_actor` must not fail for the whole room because of one member.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **fixed** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). The roster add pre-validates the agent's workflow against `room_contract()` with
    the same schema source `selected_on` uses and joins the agent without a member binding when it fails;
    `room_binding_an_agent_that_cannot_answer_rooms_joins_without_a_binding` passes. `set_room_actor_on` touches
    only existing active member bindings (inspection).

## 09R-P03-B1-R1-F6 — The F8/F10 agent-deletion success path is never shown to run

- **Context:** r2 F8 and r3 F10 verification ("delete an agent that has `room.busy`, refused and cancelled turns,
  and one still-queued turn. Deletion succeeds; the terminal rows are unchanged and the queued one ends `cancelled
  room.member_removed`"). TASK mapping: "membership-only agent deletes with bindings gone".
- **Classification:** actionable; severity **low** (evidence accuracy; production risk is low); category
  verification / records.
- **Evidence:**
  - `room_retirement_agent_deletion_…` (`room_turn_tests.rs:968-1026`) accepts either outcome for the
    membership-only agent: `Ok` (bindings gone) or `Err(Conflict)` without "room".
  - Its agents come from `company_agent` (`department_tests.rs:75-115`), which creates published product agents.
    The neighbouring fixture comment says "only an unpublished agent deletes" (`:117-120`).
  - So the `Err` branch is the expected one, and the member-binding deletion in `retire_agent_principal_on`
    (`agent.rs:681-708`) is not exercised.
  - Neither are r3 F10's named cases: terminal turns stay unchanged, and the queued turn is cancelled in the same
    transaction.
- **Needed:** either build the case (an agent that is deletable yet holds a provisioned member binding, if any
  product path allows it) and assert the `Ok` branch deterministically, or record that agents holding member bindings
  are never deletable in production. In the second case, mark the F8/F10 agent branch as unreachable, and correct the
  mapping and HANDOFF.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **fixed; disposition accepted** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high). The rewritten test asserts the `Ok` deletion with refused,
    cancelled and queued turns (terminal rows unchanged, queued one `cancelled room.member_removed`) and the
    retained agent with room runs. Member settings rows are cleared, not deleted, as the settings guard requires
    while the principal exists; accepted as a non-material departure from r2 F8's wording. The old mapping row is
    still stale (`09R-P03-B1-R2-S1`).

## 09R-P03-B1-R1-S1 — Settle `matched` and failed-intent turns without waiting for the head (non-blocking)

- **Context:** TASK observation from `room_reply_wait_`: a winning answer's turn stays `queued` behind the loser's
  active (parked) turn until that run ends, then is refused `room.wait_answered`.
- **Classification:** suggestion; non-blocking. The observation is accurate and harmless: no run and no slot, and B2's
  sweep bounds it. It still shows a turn as queued that will never run, and it counts toward the 64-turn cap.
- **Suggestion:** turns whose intent is `matched` or `failed` need no slot. Settle them in the claim pass wherever
  they sit in the queue: the predicate depends only on the intent.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **declined by A; accepted** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high): the gated claim offers heads only (D1.5/D1.6); the turn needs no
    slot and is bounded by the head's run. To confirm in B2 that the D1.11 sweep covers it.

## 09R-P03-B1-R1-S2 — One failing cancellation at the head of the room pass's reaper page blocks the runs behind it (non-blocking)

- **Context:** `cancel_turn_runs` (`room_turns.rs:206-224`).
- **Classification:** suggestion; non-blocking.
- **Evidence:** the pass takes a fixed `ORDER BY company_id, run_id LIMIT 16` page and returns on the first error.
  A run whose cancellation keeps failing therefore stays at the head of every page. The runs after it are never
  cancelled, and their turns stay `cancelling`, holding their threads' slots.
- **Suggestion:** continue past per-run errors, logging them, or order by a retry/backoff column.
- **Resolution history:** 2026-11-25 open (batch review B1-R1, `09R-P03-B1-R1-N1`).
  - 2026-11-25 **adopted; verified by inspection** (recheck B1-R2, `09R-P03-B1-R2-N2`, artifact `6e433925…737f9e`, reviewer Fable 5.2/high): one transaction per run, a failure is logged and the loop
    continues. Residual (a whole page of persistently failing runs) noted as `09R-P03-B1-R2-S2`.

## 09R-P03-B1-R2-F1 — `explain_on` errors instead of returning "claim lost" when the turn is queued and unclaimed

- **Context:** 2026-11-25; workflow `implement-opus-reviewed-2_4`; correction recheck 09R-P03-B1-R2 of p03 B1; note
  `09R-P03-B1-R2-N2`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p03, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; artifact `6e433925…737f9e` (HEAD `a2884c8d`). Records:
  `TASK.md` "B1-R1 corrections" (F4 row), `REVIEW.md`. The defect is in the correction for `09R-P03-B1-R1-F4`, not in
  a gated decision.
- **Classification:** actionable defect; severity **low** (rare race; a spurious error and warning, no wrong durable
  state); category correctness.
- **Evidence:**
  - `explain_on` selects `(turn.state = 'queued' AND turn.worker_id = $3 AND turn.claim_generation = $4 AND
    turn.lease_expires_at > clock_timestamp()) AS held` and decodes it into `held: bool`
    (`src/adapters/persistence/workflow/room_turns.rs:282-298`).
  - `worker_id`, `claim_generation` and `lease_expires_at` are nullable and are NULL on every queued turn that no
    worker holds (never claimed, deferred by `defer_turn`, `:167-181`). For such a row the expression is
    `TRUE AND NULL AND NULL AND NULL` = **NULL**, not `false`. Probe on the scratch database:
    `SELECT ('queued'='queued' AND NULL::uuid = gen_random_uuid() AND NULL::uuid = gen_random_uuid() AND
    NULL::timestamptz > clock_timestamp())` returns NULL; the same with `'active'='queued'` returns `false`.
  - sqlx refuses NULL for a non-`Option` column: `Row::try_get` calls `bool::decode`, whose `as_bytes()` returns
    `UnexpectedNullError` (sqlx-core 0.8.6 `row.rs` `try_get`; sqlx-postgres 0.8.6 `types/bool.rs:28-30`,
    `value.rs:64-68`). So the `query_as::<_, Explanation>` fetch fails with `Error::ColumnDecode`. Read in the
    sources, not reproduced at runtime (it needs a test in the project). `settle_explained` then returns `Err`, `RoomTurns::process` propagates it
    (`src/application/workflow/room_turns.rs:158-160`) and the pass logs "Room turn processing failed; its lease will
    expire" for a claim that is simply lost.
  - **Reachable case:** worker A claims a head turn and its lease lapses; worker B reclaims it and hits a transient
    admission error, so `defer_turn` clears the claim columns (the turn is `queued`, unclaimed, backing off). A's
    late admission returns `Stale` (`claim_holds_on` finds no row), and A calls `settle_explained`.
  - **Required** (the function's own contract, `:292-294`, and TASK's F4 row): "`None` while the claim no longer
    holds the turn". **Observed by inspection:** an error. Nothing is written, so the turn is still reclaimed
    correctly; the cost is a misleading warning and an `Err` on a normal lost-claim path.
  - Not covered by a test: `room_turn_recovery_a_lapsed_lease_…` lapses the lease under the same worker and
    generation (`TRUE AND TRUE AND TRUE AND FALSE` = false), and in `room_turn_competing_a_late_worker_…` the
    reclaimer admits, so the state is `active` (`FALSE AND …` = false).
- **Needed:** make `held` total, for example `COALESCE(…, false)` or `(…) IS TRUE`, and add the deferred-by-the-
  reclaimer case to one of the two tests: `settle_explained` on the stale claim returns `Ok(false)` and the turn is
  unchanged.
- **Instruction lesson:** observation: a boolean projection over nullable claim columns was decoded as non-null
  `bool`. Candidate (scope `src/adapters/persistence/AGENTS.md`): "a SQL boolean computed from nullable columns is
  NULL-able; wrap it in `COALESCE`/`IS TRUE` or decode `Option<bool>`, and test the all-NULL row". One occurrence;
  cause otherwise unknown.
- **Resolution history:** 2026-11-25 open (correction recheck B1-R2, `09R-P03-B1-R2-N2`).
  - 2026-11-25 **fixed** (recheck B1-R3, `09R-P03-B1-R3-N1`, artifact `8f4fa3be…16e3`, reviewer Fable 5.2/high). `held` is `COALESCE(…, false)` (`room_turns.rs:298-299`). The lapsed-lease test now
    has a reclaimer claim and `defer_turn`, then the late worker's `settle_explained` returns `Ok(false)` with the
    turn `queued` and unchanged. The author's run with the fix reverted fails exactly as the finding predicted
    (`logs/b1-r3-f1-without-fix.txt`: `decoding column "held": unexpected null`), which also reproduces the defect
    at runtime. With the fix it passes: my run of the 28 room-turn tests and four repeats
    (`logs/b1-r3-reviewer-focused-run.txt`, `logs/b1-r3-reviewer-race-and-lapsed-repeat.txt`).

## 09R-P03-B1-R2-F2 — The removal-versus-publication race test cannot fail when a reply is published after the removal

- **Context:** as F1. It concerns the correction for `09R-P03-B1-R1-F2` item 4 (09R-C001 r2 "a turn … published
  after a competing retirement is refused"; 09R-C002 r1 "a roster removal racing a room … turn delivery"; AGENTS.md
  competing-claimant rule). Test: `room_membership_competing_removal_and_publication_never_publish_for_a_removed_member`
  (`src/adapters/persistence/workflow/room_turn_e2e_tests.rs:1161-1303`). TASK "B1-R1 corrections", F2 row (d).
- **Classification:** actionable defect; severity **low** (verification: the protocol itself reads sound and both
  orders were observed with correct outcomes; the assertion that should pin them does not); category verification.
- **Evidence:**
  - TASK claims the test asserts, in every round, "any reply created before the removal committed". The assertion is
    `message.created_at < removed_at` (`:1279-1284`), where `removed_at` is `clock_timestamp()` read after
    `change_room_roster` returned (`:1245-1249`).
  - `messages.created_at` is not the publication's commit time. It is `MessageWrite::new`'s `Utc::now()`
    (`src/application/ports/thread/message_write.rs:148`), bound by the writer
    (`src/adapters/persistence/thread/message.rs:818-835`): the time the reply was **planned**, before the publication
    transaction and before `fence_on` runs. `removed_at` is also taken after the removal's post-commit reaper
    (`src/adapters/persistence/channel.rs:619-628`).
  - So the violating interleaving — the reply is planned, the removal commits, then the publication commits anyway —
    gives `created_at < removed_at` and the assertion holds. In that outcome the turn was moved to `cancelling` by
    the roster trigger and ends `cancelled`; `settle_room_turn_from_decision` only completes `active` turns
    (migration `:22284-22295`). The remaining assertions also hold: at most one reply (`:1278`), "no reply ⇒ not
    completed" (`:1293-1298`, the converse is not asserted), terminal turn and run. **The test passes.**
  - The discriminating fact is available and already observed: a legitimate reply commits in the same transaction
    that completes its turn (the fence holds the turn `active` under `FOR UPDATE`), so "a reply exists ⇒ the turn is
    `completed room.replied`". Both runs printed exactly that (author's and mine,
    `logs/b1-r2-reviewer-focused-run.txt:34`: rounds 0–2 no reply, `cancelled room.member_removed`; round 3 one
    reply, `completed room.replied`), but it is only an `eprintln!`.
  - What still supports the protocol (inspection, and a sequential test): `fence_on` takes the member's roster row
    `FOR KEY SHARE` and requires the turn `active` for this run (`room_reply.rs:207-236`); a committed delete leaves
    no row and a `cancelling` turn, either of which refuses; `assert_retired_publication_is_refused` shows the
    refusal sequentially; the commit-time author check backs it. None of this is the competing check the notices ask
    for.
- **Needed:** in every round assert the equivalence, not the timestamp: a reply by the removed member exists **iff**
  the turn is `completed` with `room.replied`; and when there is none, the turn's decision is absent or not
  `published`. Drop or keep the timestamp comparison as informational. Correct the TASK row's wording.
- **Instruction lesson:** observation: a commit-order claim was asserted through a row timestamp that is assigned
  before the transaction it is meant to order. Candidate (scope: workflow verification-contracts reference, or
  `src/AGENTS.md` test rules): "to assert which of two racing transactions won, compare states only the winner can
  produce, not application- or statement-time timestamps". One occurrence.
- **Resolution history:** 2026-11-25 open (correction recheck B1-R2, `09R-P03-B1-R2-N2`).
  - 2026-11-25 **fixed** (recheck B1-R3, `09R-P03-B1-R3-N1`, artifact `8f4fa3be…16e3`, reviewer Fable 5.2/high). The timestamp comparison and its plumbing are gone. Every round asserts that a reply
    by the removed member exists iff the turn is `(completed, room.replied)`, and that without a reply the turn is
    `(cancelled, room.member_removed)` (`room_turn_e2e_tests.rs:1284-1296`). A reply published after the removal
    would leave a cancelled turn with a reply and fail the first assertion. A published decision writes its message
    in the same transaction, so "no reply" also covers "no published decision". Passed 5/5 in my runs with the same
    outcomes as before (rounds 0–2 removal first, round 3 publication first).

## 09R-P03-B1-R2-S1 — Records left behind by the corrections (non-blocking)

- **Context:** as F1; TASK "B1 verification mapping (actual tests)", HANDOFF, `logs/09R-P03-B1-R2.evidence.json`,
  `src/application/workflow/room_turns.rs:85-88`.
- **Classification:** optional suggestion; category records.
- **Evidence and suggestion:**
  - The mapping row "F8 agent deletion" still reads "membership-only agent deletes with bindings gone (or a
    pre-existing non-room retention reason)"; the rewritten test now asserts the `Ok` branch and r3 F10's cases
    (R1-F6 asked for the mapping to be corrected). The four "gaps B1 declares" above the table are closed by the
    corrections table but still read as open. The new tests (`room_turn_recovery_a_lapsed_lease_…`,
    `room_turn_competing_a_late_worker_…`, `room_membership_competing_removal_and_publication_…`,
    `room_binding_an_agent_that_cannot_answer_rooms_…`) have no mapping rows. Fold them in, or mark the old rows
    superseded.
  - HANDOFF counts "`rooms::turns` 23, `room_turn_e2e` 6, `room_reply::` 1"; the run has 22, 5 and 1 (28).
  - The R2 manifest's only entry carrying the 03A/03B criteria and "B1-R1 F1–F6, S2" is declared FAIL because one
    unrelated test failed in the same command. R1 kept the criteria run (PASS) and the regression run (declared
    FAIL) apart; do the same in the next manifest so the criteria carry a PASS.
  - `RoomTurnQueue::settle_explained`'s doc does not mention `room.paused` or that it returns `false` without
    settling when the lease lapsed.
  - COORDINATION r16 has no pin beside `logs/coordination-r14.md` and `-r15.md`; add `logs/coordination-r16.md`
    (sha256 of the file at this review: `434ca48b5faccc837bb6f247966692c9b12c4eaf77f4bbb3f1291cf970e789ed`).
  - The plan names `room_turn_wait_` for "another thread progresses"; the test that now shows it is
    `room_reply_wait_…`. A `room_turn_wait_` filter runs only the matched-intent stand-in. Say so in the mapping, or
    add a `room_turn_wait_`-named case.
- **Resolution history:** 2026-11-25 open (correction recheck B1-R2, `09R-P03-B1-R2-N2`).
  - 2026-11-25 **adopted; verified** (recheck B1-R3, `09R-P03-B1-R3-N1`, artifact `8f4fa3be…16e3`, reviewer Fable 5.2/high): mapping rows added for the R1/R2 tests, the gaps list annotated,
    `logs/coordination-r16.md` pinned (identical to the live file), `settle_explained` doc updated, manifest split
    (criteria PASS, broad run declared FAIL for the one unrelated test), HANDOFF counts 22/5/1. Two leftovers are in
    `09R-P03-B1-R3-S1`.

## 09R-P03-B1-R2-S2 — The reaper page can still be filled by runs whose cancellation keeps failing (non-blocking)

- **Context:** as F1; the adopted `09R-P03-B1-R1-S2` (`cancel_turn_runs`, `room_turns.rs:183-212`).
- **Classification:** optional suggestion; category robustness.
- **Evidence:** each run is now cancelled in its own transaction and a failure moves on, which resolves R1-S2 as
  stated. The page is still `ORDER BY company_id, run_id LIMIT 16` with no memory of failures, so sixteen
  persistently failing runs at the head would starve the rest. Far less likely than one; noted for completeness.
- **Suggestion:** if it ever matters, order by the turn's `updated_at` and touch it on a failed attempt, or page past
  failures within one pass.
- **Resolution history:** 2026-11-25 open (correction recheck B1-R2, `09R-P03-B1-R2-N2`).
  - 2026-11-25 **declined by A for B1; accepted** (recheck B1-R3, `09R-P03-B1-R3-N1`, artifact `8f4fa3be…16e3`, reviewer Fable 5.2/high): a persistently failing cancellation is itself a defect the
    warning names, and failure memory would add state for a hypothetical. Revisit only with evidence.

## 09R-P03-B1-R3-S1 — Small record leftovers after the R2 corrections (non-blocking)

- **Context:** 2026-11-25; workflow `implement-opus-reviewed-2_4`; correction recheck 09R-P03-B1-R3 of p03 B1; note
  `09R-P03-B1-R3-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p03, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; artifact `8f4fa3be…16e3` (HEAD `a2884c8d`). Records: `TASK.md`,
  `logs/09R-P03-B1-R3.evidence.json`.
- **Classification:** optional suggestion; category records.
- **Evidence and suggestion:**
  - TASK's first line still reads "re-frozen at `6e433925…737f9e`; recheck 09R-P03-B1-R2 pending".
  - The old mapping row "F8 agent deletion" keeps "(or a pre-existing non-room retention reason)"; the new R1-F6 row
    below it is right. Mark the old one superseded.
  - `logs/b1-r3-room-families.txt` (22:23:48) and `b1-r3-race-and-lapsed-repeat.txt` (22:25:13) were produced before
    the deliberate revert and restore of `room_turns.rs` (last written 22:26:38). The restored content is the fix
    (read), the later stack-budget run passes every `room_` test on the final tree, and my own run after the restore
    passes all 28, so nothing is unverified. For future negative runs: do the revert first, or rerun the positive
    check after restoring, so the PASS log postdates the final source.
- **Instruction lesson:** candidate (verification-contracts, retained evidence): "after a deliberate fail-without-
  the-fix run, the PASS evidence for the same check is produced after the fix is restored". One occurrence, no harm
  here.
- **Resolution history:** 2026-11-25 open (correction recheck B1-R3, `09R-P03-B1-R3-N1`).

## 09R-P03-B2-R1-F1 — Competing checks the gate promised for pause and the deadline are neither run nor dispositioned

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; batch review 09R-P03-B2-R1 of p03 B2 (03C); note
  `09R-P03-B2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p03, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; artifact `0001a2b1…3aad` (HEAD `a2884c8d`, base B1
  `8f4fa3be…16e3`). Gate 09R-P03-D1 r2 F5 and r2 F6 "Verification" lines
  (`logs/09R-P03-D1-r2-decision-text.md:79-81`, `:107-108`; TASK `:432-434`, `:460-461`); r3 F12
  (`logs/09R-P03-D1-r3-decision-text.md:36-46`); TASK "B2 verification mapping" and "Declared gaps"; AGENTS.md
  competing-claimant rule.
- **Classification:** actionable; severity **low** (verification gap: I found no defect in the protocol by reading,
  and the checks that do exist pass repeatedly); category verification / gate-promised evidence.
- **Evidence:**
  - r2 F6 promises under `room_pause_competing_`: "pause vs completion of the same run, pause vs an operator cancel,
    the room pass vs a completion. Each finishes with no deadlock/serialization error surfaced, in both start
    orders." r2 F5 promises for B2 a deadline check "and a competing variant [that] races the room pass against A's
    completion". r3 F12 changes the company lock mode for pause, the pass and the sweep and adds two checks (two
    pauses in one company; a pause racing the room pass). It does not withdraw r2's list.
  - The B2 mapping has nine rows. The competing ones are pause vs admission, two pauses + the sweep, pause vs
    publication, pause vs a held tool call. No row and no declared gap mentions an operator cancel or a pass racing
    a completion. Neither room test file calls the controls cancel port (`grep CancelCommand|controls::cancel` → 0
    in `room_turn_tests.rs` and `room_turn_e2e_tests.rs`); `cancel_for_archive_on` is used sequentially only
    (`room_turn_tests.rs:400`, `:1000`).
  - Status of each promised check:
    1. **Pause vs completion of the same run** — in substance exercised by
       `room_pause_competing_pause_and_publication_never_publish_past_the_fence`: milestone 0 pauses right after the
       model answer is released, while the run is completing, and `.expect("the pause commits")` would surface a
       deadlock or timeout. One start order. The mapping does not tie it to r2 F6.
    2. **Pause vs an operator cancel** — NOT EXERCISED, not dispositioned. By reading, both take account → company
       `FOR NO KEY UPDATE` → run (`controls.rs:85-87`; `room_turns.rs:327-357`), so they serialize and the turn ends
       `cancelled room.run_cancelled` or `cancelled room.paused` (migration `:22315-22326`). Inspection only.
    3. **The room pass vs a completion**, and r2 F5's deadline variant — NOT EXERCISED. The sweep's only competing
       test (`room_pause_competing_pauses_and_the_sweep_in_one_company_all_finish`) races it with pauses on two other
       threads; nothing races the sweep or the reaper against the completion or publication of the run they are
       cancelling. `room_discussion_limits_deadline_sweep_…` is sequential. The declared gap covers a neighbouring
       case (a publication after the deadline but before the sweep) with a direct-call stand-in, and gives a reason
       that applies to one method only (holding the company row stalls the run).
  - The deadline race is reachable without holding any lock, the way the pause race already works: at a milestone
    of the turn's run, backdate `room_discussions.deadline` (no guard forbids it; `…deadline_sweep…` does the same)
    and let the production worker's pass sweep. Only the winner can produce each state: a reply exists ⇔ the turn is
    `completed room.replied`; otherwise the turn is `cancelled room.deadline` and the discussion `expired`. If the
    reply addresses a second agent, a round where publication wins after the backdating also produces
    `refused room.deadline` from the real publication path, which is the branch the stand-in replays.
- **Needed:** for each of the three, either a test or an explicit disposition in the B2 mapping (who serializes it,
  and what evidence stands in). My reading supports dispositions for 1 (map the existing e2e) and 2 (serialized on
  the company lock since r3 F12; a small DB race on the existing pause harness would be cheap). For 3, add the
  deadline-versus-publication race described above, or record why it is not exercised and keep it NOT EXERCISED in
  the manifest. Any disposition that narrows a gate-promised check should be visible to the coordinator.
- **Instruction lesson:** observation, second occurrence (`09R-P03-B1-R1-F2` was the same class): checks named in a
  gate's "Verification" lines were not carried into the batch mapping after later gate rounds amended the same
  decision. Candidate (scope: workflow verification-contracts): "the batch mapping lists every check named in the
  pinned gate decisions for that batch, each with its test or an explicit disposition; a later gate round that
  changes a mechanism states which earlier promised checks it withdraws".
- **Resolution history:** 2026-11-26 open (batch review B2-R1, `09R-P03-B2-R1-N1`).
  - 2026-11-26 **fixed** (recheck B2-R2, `09R-P03-B2-R2-N1`, artifact `977fdd1f…033b`, reviewer Fable 5.2/high). Item 1 mapped: the pause-versus-publication e2e is
    recorded against r2 F6, with the reason for its single start order (the pause is the second mover by
    construction); accepted. Item 2: `room_pause_competing_pause_and_an_operator_cancel_of_the_same_run_both_finish`
    (`room_turn_tests.rs`) races the real `WorkflowRunTransitions::cancel` with a pause over 6 rounds in both start
    orders; every round the pause commits, the cancel returns a result rather than an error, the run is `cancelled`,
    the turn is `cancelled` with `room.paused` or `room.run_cancelled`, and the gate is paused. Item 3:
    `room_discussion_limits_competing_deadline_and_publication_settle_one_way` (`room_turn_e2e_tests.rs`) backdates
    the deadline at four run milestones with nothing held and matches each round against three outcomes, panicking
    on anything else; a reply after the sweep, a successor that runs, or a discussion left open all fail it. In my
    seven runs every outcome occurred (sweep won; publication after the deadline with the successor
    `refused room.deadline` from the real publication path; publication before it with the successor swept), and
    the split between the first two varied run to run, so the race is real. The stand-in gap for the deadline at
    publication is closed by the second outcome.

## 09R-P03-B2-R1-S1 — After a resume nothing records who paused, and the run history names the run's own actor (non-blocking)

- **Context:** as F1; `pause_on` (`src/adapters/persistence/workflow/room_turns.rs:389-390`), `cancel_turn_runs_on`
  (`:487-520`), `room_threads` CHECK (migration `:21950`); plan 05 renders pause state and outcomes.
- **Classification:** optional suggestion; category design / consumer (p05).
- **Evidence:** `paused_by` and `paused_at` are cleared on resume, and the CHECK ties them to `paused`. The run a
  pause or the sweep cancels gets a `control_cancel` event whose actor is the run's own actor (B1's accepted
  `cancel_turn_runs_on`; D1.7 worded it "as the system"). So while paused the gate names the person; after a resume
  neither the gate, the turns (`room.paused`) nor the run history says who paused or who resumed. 03C.3 and D1.12
  ask for no such record; it is a question for p05's rendering, not a B2 defect.
- **Suggestion:** hand it to p05 as an open question ("does the thread show who paused/resumed, and from what
  record?"). If the answer is yes, a pause event row is cheaper to add before p05 reads the gate than after.
- **Resolution history:** 2026-11-26 open (batch review B2-R1, `09R-P03-B2-R1-N1`).
  - 2026-11-26 **deferred to p05 by A; accepted** (recheck B2-R2, `09R-P03-B2-R2-N1`, artifact `977fdd1f…033b`, reviewer Fable 5.2/high): no B2 change; the question
    is recorded in TASK "B2-R1 corrections" for p05's rendering.

## 09R-P03-B2-R1-S2 — Small test and record leftovers in B2 (non-blocking)

- **Context:** as F1; `src/adapters/persistence/room_turn_tests.rs`,
  `src/adapters/persistence/workflow/room_turn_e2e_tests.rs`, TASK "B2 verification mapping", HANDOFF.
- **Classification:** optional suggestion; category tests / records.
- **Evidence and suggestion:**
  - `room_discussion_limits_a_settled_discussion_closes_and_an_expired_one_starts_nothing`: the body shows closing,
    that a closed discussion is not swept, and that a person-only mention creates no discussion. Nothing in it is
    about an expired discussion starting nothing. Rename it, or add the assertion.
  - The gate names the deadline check `room_discussion_limits_deadline_holds_the_slot`; the test is
    `room_discussion_limits_deadline_sweep_expires_the_discussion_and_holds_the_slot_until_its_run_ends`. Say so in
    the mapping row, as B1 did for renamed checks.
  - Pause authority is tested for an admin outside the roster, a stranger and a wrong room. A person removed from the
    roster (the "current participant" half of 03C.3) is read-only evidence: the authority query joins the live
    `room_members` row and grant. One more `NotFound` case in `room_pause_cancels_…` would pin it.
  - `LimitRow = (Uuid, String, Option<String>, Option<Uuid>, Uuid)` (`room_turn_e2e_tests.rs:1314`) is a five-field
    tuple; `src/AGENTS.md` "Name your tuples" asks for a struct from three fields.
  - Both test files are new in this phase and are now 1,971 and 1,838 lines against the ~1,000-line guidance
    (`src/AGENTS.md:159`). The B2 families (from `:1598` and `:1311`) are natural modules of their own.
  - The branching-cycle test takes about 107 s on its own (`logs/b2-r1-reviewer-focused-run.txt`), and it is in the
    stack-budget family run. Fine for now; worth knowing when p06 times the full suite.
  - HANDOFF "Next" step 1 still reads "Implement B2 …".
- **Resolution history:** 2026-11-26 open (batch review B2-R1, `09R-P03-B2-R1-N1`).
  - 2026-11-26 **adopted in part; accepted** (recheck B2-R2, `09R-P03-B2-R2-N1`, artifact `977fdd1f…033b`, reviewer Fable 5.2/high): test renamed to
    `…_closes_and_is_never_swept`; `LimitRow` is a struct; the gate's test name is tied to the actual one in TASK;
    HANDOFF "Next" refreshed. Removed-member pause stays read-only evidence; file sizes (now 2,032 and 2,038 lines)
    and the long cycle test are noted for p06. Nothing further required for B2.
