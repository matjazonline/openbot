# Gate 09R-P04-D1 r2 — decisions for B1 (04A scope/audience + 04B limits/attribution)

r2 (2026-11-26) answers 09R-P04-D1-R1-F1..F5 and adopts S1, S2; the user chose the 128,000 allowance
("128,000 (Recommended)"). Changed: D1.2 carrier, D1.3 claims, D1.6 (bounds, stop semantics, step refusal at
admission, lock reasoning), I5, verification. Unchanged: D1.1, D1.4, D1.5, D1.7.

Scope: B1 only. 04C (goals, archive, lifecycle) gets its own gate 09R-P04-D2 before B2.
Evidence: `logs/investigation-scopes.md`, `investigation-tokens.md`, `investigation-audience-locks.md`,
`investigation-goals-archive.md`, plus A's reading of `checkpoint_models.rs:14-143`, `token_budget.rs:1-160`,
`jev_runtime.rs:171-235`, `harness/runs/state.rs:17-62,545-581`, `application/workflow/agent.rs:390-398`,
`rig/execution.rs` (reservation = request JSON bytes + `policy.request_output_tokens`),
`workflow/knowledge.rs:50-90,226-260`, `agent_history/frozen.rs:126-160`, migration `room_discussions`/settle triggers.

## D1.1 Run scopes (04A.1): no change
Room-turn admission already resolves `run_scopes` from the room's unit (desk branch with desk = room channel):
base and write unit = room unit, personal row = agent principal, lead reads from lead roles. Memory default
write unit = room unit. B1 only adds `room_scopes_` tests (one agent in two rooms of different units: distinct
memory writes and knowledge searches; same agent on a desk of a third unit stays separate).

## D1.2 Agent-owned resources are judged from the room as well (04A.2)
Today the agent's own model connection, tools' connections and skills are checked with `agent_reaches` (the
agent's placements), at admission only (`agent_manifest/capture.rs:88-108` → `unit_resources.rs:323-421`).
Decision: for a run admitted for a room turn (admission claim `RoomTurn`), each agent in the captured closure
must ALSO reach each such resource from the room's unit: `unit_reaches(company, room_unit, resource_unit)`.
The agent-placement check stays (07 decision d); the room check is added, so the effective set is the
intersection. One owner: `check_agent_model_reach_on` / `check_agent_reach_on` take a reach start
(`Reach::Agent(agent)` | `Reach::Unit(unit)`), and the closure calls them once per start. Carrier (S2): the
capture scope carries a resolved `room: Option<RoomBound { unit }>` — for a room-turn admission resolved from the
claim's turn row (its channel's unit, equal to the context unit), for any other capture resolved from the
proposed run's root (`room_turns.run_id = root`); desks resolve `None` and keep today's single check, so
`unit_resource_selection_admission_agent_two_placements_reach_both_on_any_desk` stays valid. D1.2's room-unit
check applies only to the room turn's own closure (its unit is the room); a `channel.call` child under a room
root is a separate delegation judged in its destination unit (D1.4) and only gets D1.6's step refusal.
Failure: `AppError::ResourceOutsideUnit` → turn `refused` with the existing classified code
`admission.resource_outside_unit` (there is no separate model code), no fallback model, credential or direct run. Workflow slot
connections already use the run's unit (`check_readiness` reach = context unit). Use-time rechecks keep the
existing protocol (sealed scope rows for unslotted HTTP; native rechecks; no new use-time check). An ownership
move after admission affects the next admission (tested); a move during a run follows the existing per-resource
protocol unchanged.

## D1.3 Room readership is the thread audience (04A.3)
Gap: thread readers = `thread_principals` only, so a room's low-level members who never posted in a thread do
not lower its audience; agents then retrieve and answer above what the room can read (entries show redacted).
Decision: `knowledge::thread_readers_on` (the one owner of reader facts) unions, for a thread on a room channel,
the current person members of `room_members` with their live membership levels (same `ReaderFact` shape, same
DISTINCT/`MAX_READER_FACTS` bound, one MVCC statement). Because the admission ceiling
(`admission_levels_on`), the per-call history recheck (`agent_history::audience_on` in `reserve_on`), memory
recall's live destination (`destination_level_on`) and knowledge search's frozen ceiling all read it, the
roster now constrains context, retrieval and model calls at admission and live:
- Addition of a lower-level person after preparation: frozen input is unchanged (ceiling frozen). For an
  `agent.run` step with frozen history, the next model call whose consumed content exceeds the new audience is
  refused `KnowledgeRelease` before the provider is called; memory recall uses `min(ceiling, live)`. Other model
  steps (`ai.classify`, `decision.agent`; Jev is refused in rooms by D1.6) have no per-call recheck and keep the
  admission ceiling, which already included the roster at admission. Any output is stored at its content level
  and protected by the reader paths below (F4).
- Publication: kept as today — an internal room entry is not a release (`knowledge_message.sql:33-37`); every
  reader path filters by the viewer's live level (UI redaction `thread/reads.rs`, notification guard, agent
  history, retrieval). So a lower-level member added between the last call and publication sees a restricted
  entry and gets no notification body; no over-level content appears. (Alternative rejected: making internal
  room publication a release check against the live audience — changes desk semantics and adds a refusal path
  with no extra protection.)
- Removal: live as today (grants deleted, notices withdrawn, UI grant check, author tenure fence). A removed
  member leaves the roster term; if they were a thread party they still lower that thread's audience (the
  union errs low, never high). The frozen ceiling never widens mid-run (F4).
- Agents and system principals still read nothing; files (Jev image attachments) come from messages already
  filtered at context build — tested, no change unless the test shows otherwise (then reopen).

## D1.4 channel.call from a room run (04A.4): no change
A room-turn run's `channel.call` is the existing separate delegation in the destination unit (own authority,
destination cap, reviewed return); only the allowed return enters the room run. Tested, not changed.

## D1.5 Unit and goal attribution (04B.1): no change
`attribute_model_usage` charges `model_usage_calls.unit_id` to the run's base write unit (room unit) and
`goal_unit_id` to the run's goal; `charge_unit_spend` rolls unit + ancestors. Tested with an agent placed in
another unit; unit pages/goal rollups read the ordinary rows.

## D1.6 Discussion token allowance (04B.2–3)
- Value: `DISCUSSION_TOKEN_ALLOWANCE = 128_000` total input+output tokens per discussion (user's choice over the
  plan's proposed 32,000, after B's measurement `logs/d1-r1-reviewer-reservation-sizes.txt`), a Rust constant
  mirrored by one SQL function (as `MAX_DISCUSSION_TURNS`/16), with a test asserting they agree.
- Accounting is derived, not counted: a discussion's use = Σ over `model_usage_calls` whose `root_run_id` is a
  run of one of its turns (`room_turns.run_id`; each room turn is its own root; `workflow.call` and
  `channel.call` children share it) of settled `input_tokens+output_tokens` plus unsettled
  `reserved_input+reserved_output` — the root reader's rule (`token_budget::read_scope`). Crash recovery and
  retries need nothing new: an unsettled reservation stays charged at its reserved amount and a retry makes a new
  reservation. One SQL function `room_discussion_token_use(company, discussion)` owns the sum, read by enqueue,
  reserve and inspection. New index `model_usage_calls(company_id, root_run_id)`.
- Per-call bound (F1): `RigExecutionPolicy` for any agent preparation whose run's root is a room turn (resolved
  from the run's root at preparation and frozen in the preparation, so it is part of the request) is
  `min(default/model, ROOM_CALL)` with `request_input_tokens = 24_576` and `request_output_tokens = 4_096`
  (`policy()` is the one owner; history selection already fills `request_limit = request_input_tokens` minus
  mandatory input and reserved output, so history is trimmed to fit, oldest first, per the existing selector).
  Arithmetic: a history run's reservation is request bytes + output and must be ≤ 24,576 (`rig/workflow.rs:84-96`);
  a run without history reserves ≤ 24,576 + 4,096 = 28,672. Each call fits a fresh discussion; a call fits while
  settled use ≤ 128,000 − its reservation (≥ 99,328), i.e. ~13+ full-size reserved-and-settled calls even if a
  provider reported its whole reservation, and many more with real reported usage. Mandatory input (system
  prompt, tools, current message, memory pack) that alone exceeds the bound fails the run before any provider
  call with the existing `agent.budget` (budget validation / `ExecutionFailure::Budget`), turn
  `failed`/`room.run_failed`; it does not stop the discussion. The bound also applies to a desk workflow run
  reached by `channel.call` from a room (it shares the room root and its allowance) — see I5. Long-thread test
  required (below).
- Check (rig): in `checkpoint_models::reserve_on` after `token_budget::lock_on` and its `refusal` branch, and
  before the model-call exhaustion, approval park and charge (S1), `token_budget::discussion_on(tx, fence)` locks
  the discussion of the run's root (`workflow_run_budgets` → `room_turns.run_id = root` → `room_discussions`
  `FOR NO KEY UPDATE`, one statement), then reads `room_discussion_token_use` in a separate statement (S1).
  None → no discussion bound. It refuses when the discussion is already token-stopped or
  `use + reservation > allowance`.
- Stop semantics (F2): a token refusal stops the discussion. In the same committed transaction: discussion
  `stop_reason = 'room.token_limit'` (overrides an earlier informational limit reason), and every `queued` turn
  of the discussion is settled `refused`/`room.token_limit` through the existing turn-settling owner (same
  claim rules as pause's queued cancellation, so a claimed queued turn's worker sees a lost claim). The run fails
  with the new `Admission::RoomTokenLimit` → `ExecutionFailure` → run code `agent.room_token_limit`; the run
  trigger settles its active turn with reason `room.token_limit` when the discussion's stop_reason is
  `room.token_limit` (only that turn can be active: one slot per thread, and no later turn is admitted), else
  `room.run_failed` as today. The discussion then closes by the existing deferred close. Enqueue refuses every
  successor with `room.token_limit` when the discussion is token-stopped or `use + ROOM_MIN_RESERVATION ≥
  allowance`, where `ROOM_MIN_RESERVATION` is the smallest reservation any call can make under the bound
  (output 4,096 + 1); so enqueue and reservation agree up to the unknown request size, and the reservation check
  is authoritative. `stop_reason` meaning: the limit that ended or first constrained the discussion — set
  terminal by deadline sweep, pause, initiator removal and token refusal; set informationally (COALESCE, the
  discussion continues running its already-queued turns) by enqueue for `room.turn_limit`/`room.deadline`/
  `room.token_limit`. Reason precedence at enqueue: deadline → token_limit → turn_limit → busy. The refused
  call's provider is never invoked. A new human request starts a new discussion with a fresh allowance (company
  capacity, rate limits and unit/goal budgets unchanged).
- Backends that cannot enforce it (F3): `jev.evaluate` reserves 65,536 output per request (never fits the room
  call bound) and `local_agent.run` reserves no tokens, so neither is available under a room root. Refusal at
  admission: the capture closure refuses any reachable workflow containing either step kind when the capture's
  `room` is set (room-turn admission, and any `channel.call`/child capture whose root is a room turn), the same
  way it refuses other static step properties, with a new code `room.step_unsupported` → turn `refused` before
  activation (or the child call refused). Runtime backstops stay: Jev `admit_on` returns
  `JevAdmissionResult::RoomTokenLimit` (`jev.room_token_limit`) under a room root, and local-agent dispatch
  (`local_agents/admission.rs::run_on`, before `prepare_on`) refuses with `local_agent.refused` naming the room.
  Native local agents use the same dispatch. Native MCP ingress is a separate root and cannot be started from a
  room run (asserted). Admission-only spend caps (07/08) are unchanged; no monetary claim is made from tokens.
- Lock reasoning (S1): every path that holds a run/checkpoint or root-usage lock before the discussion
  (reserve) first holds the company row through account/authority preparation, as do publication/enqueue,
  pause, the sweep and the reaper (company `FOR NO KEY UPDATE`); so discussion-row conflicts between them are
  serialized behind the company row rather than by the stated order alone. B1 records the trace of every
  discussion locker and root-usage locker, including run completion/settlement (whether it takes the company
  row), and adds the competing tests below; any path found to lock the discussion and then root usage without
  the company row reopens this decision.

## D1.7 Discussion inspection (04B.4)
A read `room_discussions_of_thread(actor, company, room, thread)` on the channel port + use case, authorized as a
room thread read: per discussion state, stop_reason, deadline, turns used/left (16 − turns_reserved), tokens
settled/reserved/left, and its turns (member, state, reason). No prompt content or credentials. p05 renders it
(notice 09R-C004 to p05 with the pause/resume routes).

## Invariants
I1 A room run never uses an agent resource the room's unit cannot reach. I2 A room thread's audience is never
above its lowest current human room member or thread party. I3 A discussion's use (settled actual + unsettled reserved) never exceeds 128,000 when a reservation commits; no
call is sent whose reservation did not fit; an unsettled reservation stays charged at its reserved amount. I4 Every
stop names its limit (turn reason, discussion stop_reason, run failure code). I5 Desk behaviour unchanged, except that a desk run reached by `channel.call` from a
room run shares the room root, so it gets the room call bound, the allowance and the step refusal.

## Failure modes
Lost discussion row (cascade delete) → no bound found means the run is not a room run only if no `room_turns`
row names its root; a deleted discussion deletes its turns and their runs are cancelled by teardown (existing).
Ambiguous provider failure → stays charged. Concurrent reservers of one discussion serialize on the root row
(one active turn per thread) and on the discussion row (independent of that invariant).

## Affected contracts
`CaptureScope`/`Closure` (resolved `room` bound; step-kind refusal), `unit_resources` reach checks (start parameter), `thread_readers_on` (all
audience readers), `WorkflowModelAdmission` + rig `admit` mapping, `JevAdmissionResult` + failure mapping,
agent preparation `policy()`, `room_enqueue_turns`, local-agent dispatch, channel port (+ 5 test doubles),
migration (functions, index). No change to `run_scopes`, `attribute_model_usage`, unit/goal caps.

## Verification plan (B1 focused)
Model inspection uses the scripted model's captured request bodies (exact messages, tools and `max_tokens`).
- `room_scopes_*` (D1.1): one agent in two rooms of different units — distinct memory writes and knowledge
  searches; the same agent on a desk of a third unit stays separate.
- `room_resources_*` (D1.2): sibling model/connection/skill refused `admission.resource_outside_unit`, agent placed
  elsewhere refused, ownership move then next turn refused, desk two-placement test unchanged.
- `room_audience_*` (D1.3): roster-aware ceiling at admission (a never-posting low member lowers it; exact
  context asserted); lower-level member added after preparation — next `agent.run` call refused before the
  provider (provider request count unchanged), publication shows restricted to that member, no notification
  body; removal after preparation — no read, notice withdrawn; files: an attachment on an over-level message
  is neither in the room run's context nor delivered to the lower member.
- `room_audience_competing_*`: membership/level change racing (a) publication, (b) notification delivery, (c)
  file/attachment delivery, each with a barrier on two connections; every interleaving is checked against the
  per-message visibility rule.
- `room_delegation_*` (D1.4): channel.call return only quoted; destination history/tool transcripts absent from the
  room run's captured request.
- `room_budget_*` (D1.5–D1.7): unit/goal attribution with the agent placed elsewhere; unit ancestor caps;
  rig refusal before provider (request count asserted) with turn reason `room.token_limit`, run code
  `agent.room_token_limit`, queued turns refused, discussion closed with stop_reason; enqueue `room.token_limit`;
  stop_reason precedence; room call bound sent as `max_tokens = 4096` and history trimmed; long-thread test —
  a thread whose history exceeds the bound still admits the first call of a new discussion and the request stays
  ≤ 24,576; mandatory input over the bound fails `agent.budget` before the provider; nested model work — a
  `workflow.call` child and a `channel.call` child under a room root count toward and are refused by the
  allowance; `jev.evaluate`/`local_agent.run` reachable under a room root refused `room.step_unsupported` at
  admission (and the runtime backstops by direct call); inspection read; SQL/Rust constants agree.
- `room_budget_competing_*`: two live reservers of one discussion — a room-turn run and its `workflow.call`
  child (both with checkpoints, sharing the root), each calling `checkpoint_models::reserve` on its own
  connection behind a barrier, with remaining allowance fitting one: exactly one `New`, the other
  `RoomTokenLimit`, one usage row; if that fixture proves infeasible, a stand-in of two transactions running
  `discussion_on` + reservation insert is used and recorded as such. Also reservation vs successor enqueue,
  crash (unsettled kept at reserved) + retry accounting, and pause/sweep racing a reservation (both finish).
- Regression: p03 `room_turn`/`room_discussion_limits`/`room_pause` families, `unit_resource_selection_*`,
  `memory_scope_admission_*`, `agent_history`/knowledge audience families, token budget, Jev and local-agent
  families touched, README nonzero-count protocol.
- Batch checks: `cargo +1.95.0 fmt --check`, `cargo +1.95.0 check --offline --all-targets`, `cargo sqlx prepare
  --check` equivalent used in p03, migration applied to a reset DB, the focused families above with
  nonzero counts, and the new room tests also run at the stock 2 MiB stack (`RUST_MIN_STACK=2097152`). Full suite
  and `scripts/stack-budget.sh` at p06.
