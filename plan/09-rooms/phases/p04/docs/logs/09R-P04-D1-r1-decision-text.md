# Gate 09R-P04-D1 r1 — decisions for B1 (04A scope/audience + 04B limits/attribution)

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
(`Reach::Agent(agent)` | `Reach::Unit(unit)`), and the closure calls them once per start; the room start comes
from `Closure.context_department_id` with a closure flag set when the admission claim is `RoomTurn` (desks keep
today's single check, so `unit_resource_selection_admission_agent_two_placements_reach_both_on_any_desk`
stays valid). Failure: `AppError::ResourceOutsideUnit` → turn `refused` with the existing classified code
(`admission.resource_outside_unit`/`…model…`), no fallback model, credential or direct run. Workflow slot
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
- Addition of a lower-level person after preparation: frozen input is unchanged (ceiling frozen); the next
  model call whose consumed content exceeds the new audience is refused `KnowledgeRelease` before the provider
  is called; memory recall uses `min(ceiling, live)`; a reply already produced is stored at its content level.
- Publication: kept as today — an internal room entry is not a release (`knowledge_message.sql:33-37`); every
  reader path filters by the viewer's live level (UI redaction `thread/reads.rs`, notification guard, agent
  history, retrieval). So a lower-level member added between the last call and publication sees a restricted
  entry and gets no notification body; no over-level content appears. (Alternative rejected: making internal
  room publication a release check against the live audience — changes desk semantics and adds a refusal path
  with no extra protection.)
- Removal: live as today (grants deleted, notices withdrawn, UI grant check, author tenure fence); a removed
  lower member raises the audience only for later admissions (the frozen ceiling never widens mid-run).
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
- Value: `DISCUSSION_TOKEN_ALLOWANCE = 32_000` (plan default) total input+output tokens per discussion, a Rust
  constant mirrored by one SQL function (as `MAX_DISCUSSION_TURNS`/16), with a test asserting they agree.
- Accounting is derived, not counted: a discussion's use = Σ over `model_usage_calls` whose `root_run_id` is a
  run of one of its turns (`room_turns.run_id`; each room turn is its own root, children and channel-call
  children share it) of settled `input_tokens+output_tokens` plus unsettled `reserved_input+reserved_output` —
  exactly the root reader's rule (`token_budget::read_scope`). Crash recovery and retries need nothing new: an
  unsettled reservation stays charged at its reserved amount, and a retry makes a new reservation. One SQL
  function `room_discussion_token_use(company, discussion)` is the single owner, read by enqueue, reserve,
  Jev admission and inspection. New index `model_usage_calls(company_id, root_run_id)`.
- Check: in `checkpoint_models::reserve_on` right after `token_budget::lock_on`, and in Jev `admit_on` right
  after its root check, `token_budget::discussion_on(tx, fence)` locks the discussion of the run's root
  (`workflow_run_budgets` → `room_turns.run_id = root` → `room_discussions` `FOR NO KEY UPDATE`; none → no
  discussion bound) and refuses when `use + reservation > allowance`. Refusal is final (no approval park):
  new `Admission::RoomTokenLimit` / `JevAdmissionResult::RoomTokenLimit`, committed with
  `room_discussions.stop_reason = COALESCE(stop_reason, 'room.token_limit')`, mapped to run failure codes
  `agent.room_token_limit` / `jev.room_token_limit`; the turn then settles `failed`/`room.run_failed` by the
  existing run trigger. The provider is never called for a refused reservation.
- Reservation size: a rig call reserves request-JSON bytes + `request_output_tokens` (= model max output,
  default 16,384), which alone leaves room for about one call under 32,000. Decision: room-turn runs (root is a
  room turn) cap `request_output_tokens` at `ROOM_TURN_OUTPUT_TOKENS = 4_096` (min with the model's maximum),
  carried in the agent preparation so it is part of the frozen request and sent as `max_tokens`. Jev requests
  keep their own bounded reservation and are refused if it does not fit.
- Enqueue: `room_enqueue_turns` (already holding the discussion `FOR UPDATE`) refuses every successor with
  `room.token_limit` when `use ≥ allowance`; reason precedence deadline → token_limit → turn_limit → busy, and
  the first limit reason it records is stored as the discussion's `stop_reason` (COALESCE), likewise
  `room.turn_limit` / `room.deadline`. A new human request starts a new discussion with a fresh allowance
  (subject to company capacity, rate limits and unit/goal budgets, unchanged).
- Backends that cannot enforce it: `local_agent.run` reserves no tokens, so a local-agent dispatch whose run's
  root is a room turn is refused in `local_agents/admission.rs::run_on` before `prepare_on` (BadRequest →
  `local_agent.refused`, reason text names the room token allowance); native local agents go through the same
  dispatch. Native MCP ingress is a separate root and cannot be launched from a room run (asserted by test).
  Admission-only spend caps (07/08) are unchanged; no monetary claim is made from tokens.
- Lock order (extends p03's): account → company → run/checkpoint (authority) → root usage `FOR UPDATE` →
  discussion. Enqueue/publication, pause and the sweep take the discussion without the root usage row; no path
  may hold the discussion and then request root usage — B1 records the trace of every discussion locker
  (publication fence, enqueue, pause, sweep, cancel, deferred close trigger, settle/run-finish) and of every
  root-usage locker, and adds the competing tests below.

## D1.7 Discussion inspection (04B.4)
A read `room_discussions_of_thread(actor, company, room, thread)` on the channel port + use case, authorized as a
room thread read: per discussion state, stop_reason, deadline, turns used/left (16 − turns_reserved), tokens
settled/reserved/left, and its turns (member, state, reason). No prompt content or credentials. p05 renders it
(notice 09R-C004 to p05 with the pause/resume routes).

## Invariants
I1 A room run never uses an agent resource the room's unit cannot reach. I2 A room thread's audience is never
above its lowest current human room member or thread party. I3 A discussion's use (settled actual + unsettled reserved) never exceeds 32,000 when a reservation commits; no
call is sent whose reservation did not fit; an unsettled reservation stays charged at its reserved amount. I4 Every
stop names its limit (turn reason, discussion stop_reason, run failure code). I5 Desk behaviour unchanged.

## Failure modes
Lost discussion row (cascade delete) → no bound found means the run is not a room run only if no `room_turns`
row names its root; a deleted discussion deletes its turns and their runs are cancelled by teardown (existing).
Ambiguous provider failure → stays charged. Concurrent reservers of one discussion serialize on the root row
(one active turn per thread) and on the discussion row (independent of that invariant).

## Affected contracts
`CaptureScope`/`Closure` (flag), `unit_resources` reach checks (start parameter), `thread_readers_on` (all
audience readers), `WorkflowModelAdmission` + rig `admit` mapping, `JevAdmissionResult` + failure mapping,
agent preparation `policy()`, `room_enqueue_turns`, local-agent dispatch, channel port (+ 5 test doubles),
migration (functions, index). No change to `run_scopes`, `attribute_model_usage`, unit/goal caps.

## Verification plan (B1 focused)
`room_scopes_*` (D1.1); `room_resources_*`: sibling model/connection/skill refused, agent placed elsewhere
refused, ownership move then next turn refused, desk unchanged (D1.2); `room_audience_*` + `room_audience_competing_*`:
lower-level member added after preparation (next call refused before provider; publication shows restricted;
no notification body), removal after preparation (no read, notice withdrawn), race of membership/level change
with publication and notification delivery, roster-aware ceiling at admission (D1.3); `room_delegation_*`
channel.call return only (D1.4); `room_budget_*`: unit/goal attribution with agent placed elsewhere, unit
ancestor caps, allowance refusal before provider on rig and Jev paths, local_agent refused, output cap sent as
max_tokens, enqueue `room.token_limit`, stop_reason precedence, inspection read, SQL/Rust constants agree;
`room_budget_competing_*`: two reservers for the last allowance (exactly one admitted, the other sees its
unsettled row), reservation vs successor enqueue, crash (unsettled) + retry accounting, pause/sweep vs reserve
finish (lock order). Regression: p03 `room_turn`/`room_discussion_limits`/`room_pause` families,
`unit_resource_selection_*`, `memory_scope_admission_*`, token budget/Jev/local-agent families touched, with the
README nonzero-count protocol. Full suite at p06.
