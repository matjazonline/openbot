# 09R-P04 agent review findings

Reviewer B findings for phase p04 (plan 09 rooms, "scopes, budgets and goal lifecycle"), workflow
`implement-opus-reviewed-2_4`. Notes: `agent-review-notes.md`. Round index: `REVIEW.md`.

## 09R-P04-D1-R1-F1 — D1.6 bounds the output of a room call but not its input, so a thread with modest history can never fit a call

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; architecture gate 09R-P04-D1 r1
  (`logs/09R-P04-D1-r1-decision-text.md`, sha256 `18b104bc…3a5b`), D1.6 "Reservation size" and invariant I3; note
  `09R-P04-D1-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a2884c8d`, tree = p03 accepted `977fdd1f…033b`.
  Requirement: plan 04B.2 ("each call reserving its bounded input and maximum output … Refuse if no reservation
  fits").
- **Classification:** actionable; severity **high** (as decided, agents stop answering in any room thread after a
  few dozen short messages, permanently, for every later human request); category design / correctness.
- **Evidence:**
  - A rig call reserves the request's JSON byte length as input plus `request_output_tokens`
    (`src/adapters/harness/rig/execution.rs:191-201`). D1.6 caps the output part at 4,096 for room runs and leaves
    the input part alone.
  - The input is bounded only by `request_input_tokens = 131_072`
    (`src/application/services/harness/runs/state.rs:27-38`), and history selection fills up to that same limit:
    `AgentHistoryBudget { request_limit: policy.request_input_tokens, reserved_output_tokens:
    policy.request_output_tokens, … }` (`src/application/workflow/agent_context.rs:31-47`), validated as
    `mandatory + history + output ≤ request_limit` (`agent_history/selection.rs:27-38`). Lowering the output cap
    leaves the history more room, not less.
  - Measured on the accepted tree with the production engine (`logs/d1-r1-reviewer-reservation-sizes.txt`): in
    p03's branching-cycle e2e the reserved input is 1,769 bytes on the first turn, 20,162 on the sixteenth and
    25,749 on the first turn of the next discussion in the same thread. The messages are one word long and the
    agents have no tools.
  - With D1.6 that seventeenth call reserves 25,749 + 4,096 = 29,845 of 32,000. A few more messages in the thread
    and the first call of every new discussion exceeds the allowance on its own. A new human request "starts a
    new discussion with a fresh allowance", but the thread's history comes with it, so the refusal repeats forever.
    A real agent (tool declarations, skills, a memory pack) starts far above 1,769 bytes and reaches the wall
    sooner; one whose mandatory input alone exceeds about 28 KB can never answer in a room.
  - The settled figure is the provider's reported tokens, roughly a quarter of the bytes, so a discussion's use
    after settlement is small; it is the unsettled reservation that has to fit, and it is sized by bytes.
  - p03's regression families stay green only by margin: the cycle test's last call sits 7% under the allowance.
- **Needed in r2:** bound the input of a room-root call in the frozen preparation, as the plan's "bounded input"
  asks, and show the arithmetic. One existing lever is the per-request input ceiling, which the history budget
  already obeys, so a lower ceiling for room roots trims history instead of failing. State:
  - the largest reservation one room call can make (input bound + 4,096) and how it relates to 32,000;
  - what happens when the mandatory input alone exceeds the bound (a refusal that names the cause, at preparation);
  - whether the cap and the bound apply to every run under a room root (nested workflows, channel-call children) —
    they must, since those calls draw on the same allowance;
  - a `room_budget_` test with a thread long enough to hit the bound: the turn still runs with trimmed history,
    and the request the scripted model receives is within the bound.
  If the bound cannot be made to work with 32,000, say so and record the changed default as a plan deviation
  rather than leaving the plan's "proposed default" in place.
- **Instruction lesson:** candidate (gate decisions that add a quota): "state the size of the smallest and the
  largest single charge against the quota, measured or derived from the code, next to the quota". One occurrence.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **resolved in part.** The user set the allowance to 128,000, and room-root runs get a call bound
    (input 24,576, output 4,096) through `policy()`, frozen in the preparation, with history trimmed by the
    existing selector; it covers children and channel-call runs; a long-thread test is planned. The permanent
    refusal is gone. What remains — the bound's effective size and the arithmetic sentence — is
    `09R-P04-D1-R2-F1`.

## 09R-P04-D1-R1-F2 — After a token refusal the discussion keeps admitting turns that cannot run, and the message outcome does not name the limit

- **Context:** as F1; D1.6 "Check", "Enqueue" and invariant I4; plan 04B.2 ("Refuse if no reservation fits"), 04B.3
  ("Say precisely which limit stopped work"), 04B.4 (inspection shows the stop reason), 03C.2 (limits "visible in
  message outcomes", remaining turns settled "through the same lifecycle owner").
- **Classification:** actionable; severity **medium**; category design / observable behaviour.
- **Evidence:**
  - D1.6 refuses at two points: a reservation that does not fit (`use + reservation > allowance`), and enqueue
    when `use ≥ allowance`. These are different conditions. After a refusal the settled use is normally well
    below 32,000 (the reservation was the large part), so `use ≥ allowance` is false.
  - Turns already queued in the discussion (the other addressees of the same message) are still claimed and
    admitted: the claim and `claim_holds_on` read `discussion.state = 'open'` and the pause revision
    (`src/adapters/persistence/workflow/room_turns.rs:664`), nothing about tokens. Each gets a run, a scope
    capture, a frozen preparation and then fails at its first reservation. Up to fifteen admissions per
    discussion are spent this way.
  - Each such turn ends `failed room.run_failed` through `settle_room_turn_from_run`
    (migration `:22315-22326`). The per-message outcome p05 renders is the turn row; it says "run failed", not
    which limit. The limit is on the discussion (`stop_reason`) and in the run's failure code, which has no single
    column (investigation D).
  - `stop_reason = 'room.token_limit'` is written while the discussion is `open`, and the discussion can then
    continue: a later, smaller call fits, a reply is published, successors are queued. A discussion that ends
    `closed` with stop reason `room.token_limit` after more work ran is not "the limit that stopped work".
  - The turn and deadline bounds do not have this split: p03 records the limit on the turn that was not run, and
    the deadline ends the discussion and its remaining turns in one commit.
- **Needed in r2:** decide what a token refusal means for the discussion and make the three records agree. Either
  it stops the discussion (remaining queued turns settle with `room.token_limit` without being admitted, and
  enqueue refuses successors once it has stopped), or it is a per-call refusal (then `stop_reason` must not be
  set by it, and the outcome of the refused turn still has to say `room.token_limit`). In both cases the turn row
  of a turn that failed for tokens names the token limit, and enqueue's condition matches "no reservation can
  fit" rather than `use ≥ allowance`. Add the case to `room_budget_`: one message addressing three agents where
  the first exhausts the allowance; assert the other two turns' states, reasons and that no run was created (or
  whichever outcome r2 decides).
- **Instruction lesson:** none new; the same shape as 03C (a limit is recorded where the reader of the outcome
  looks).
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **resolved in substance.** A token refusal now stops the discussion in the refusing commit: queued
    turns are settled, enqueue refuses successors, the turn of the refused run is labelled `room.token_limit`, and
    the meaning of `stop_reason` is defined. Residual contradictions in the mechanism are `09R-P04-D1-R2-F2`.

## 09R-P04-D1-R1-F3 — Jev can never fit the allowance, and both it and `local_agent.run` are refused only after the turn has started work

- **Context:** as F1; D1.6 "Reservation size" (last sentence) and "Backends that cannot enforce it"; plan 04B.3
  ("a backend that cannot enforce the allowance must refuse room execution, not bypass it"), 04A.2 ("Missing
  dependencies are a visible refusal").
- **Classification:** actionable; severity **medium**; category design / claims.
- **Evidence:**
  - A Jev request reserves its body bytes plus image pixels as input and `MAX_RESPONSE_BYTES = 65_536` as output
    (`src/application/workflow/jev_runtime.rs:114-119`, `registry/jev.rs:10`). 65,536 > 32,000, so "Jev requests
    keep their own bounded reservation and are refused if it does not fit" means every `jev.evaluate` step under
    a room root is refused, always. The decision reads as if some would fit, and the verification plan's
    "allowance refusal before provider on … Jev paths" would pass without proving anything about the allowance.
  - `local_agent.run` is refused at dispatch (`local_agents/admission.rs::run_on`). By then the turn is admitted
    and `active`, earlier steps of the workflow have run (messages sent, HTTP and MCP calls, model calls that drew
    on the allowance), and the turn ends `failed room.run_failed` with the cause in a run failure code.
  - Both step kinds are in the workflow bundle and known before any work: the capture closure already walks every
    reachable bundle and refuses on a static property of its steps (`needs_local_unit`,
    `src/adapters/persistence/workflow/agent_manifest/capture.rs:34-38`, `application/workflow/memory.rs:27-45`).
    A refusal there gives the turn `refused` with a classified reason before a run exists, which is what 04A.2
    and 04B.3 describe. p03 also has the roster-add precedent for an agent whose workflow cannot answer rooms.
  - An agent whose workflow contains such a step stays on the roster and fails every time it is addressed.
- **Needed in r2:** say plainly that `jev.evaluate` and `local_agent.run` are not available under a room root, and
  where each is refused. Preferably refuse at admission from the captured closure (keep the dispatch and Jev
  admission checks as the runtime backstop), or record why a refusal after partial work is acceptable and what
  the turn outcome then says. If Jev is meant to work in rooms, give it a room output bound as the rig path gets.
  Tests: a member workflow with each step kind, asserting the turn's state and reason, that no provider or local
  runner is entered, and what side effects of earlier steps exist.
- **Instruction lesson:** candidate: "when a decision says a path is refused 'if it does not fit', check whether
  any request on that path can fit". One occurrence.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **resolved in decision.** `jev.evaluate` and `local_agent.run` are declared unavailable under a room
    root and refused from the capture closure with `room.step_unsupported` before activation, for the room turn
    and for any child capture under a room root; the Jev admission and local-agent dispatch checks stay as
    backstops; tests named. Implementation pending.

## 09R-P04-D1-R1-F4 — Two D1.3 claims do not match the code they rest on

- **Context:** as F1; D1.3 "Removal" and the first "Addition" bullet, invariant I2; plan 04A.3.
- **Classification:** actionable; severity **low** (both err on the safe side; the decision and its tests would
  assert something the code does not do); category claims / precision.
- **Evidence:**
  - "A removed lower member raises the audience only for later admissions." D1.3 unions the roster with
    `thread_principals`. Removing a room member deletes the roster row and grants, not the thread party rows
    (the only delete of `thread_principals` is account-identity removal,
    `src/adapters/persistence/account_identity.rs:271`). A removed member who posted or was addressed in the
    thread keeps lowering its audience for every later admission, although they can no longer read the room
    (a room grants access through its roster only, migration `:16606-16626`).
  - "The next model call whose consumed content exceeds the new audience is refused `KnowledgeRelease` before the
    provider is called." `agent_history::audience_on` returns without checking when the execution has no frozen
    history (`agent_history/frozen.rs:131-136`); only `agent.run` steps carry one (`with_history`,
    `application/workflow/agent.rs:368-376`). `ai.classify` and `decision.agent` calls, and Jev, are not rechecked.
    Their output still reaches readers only through level-filtered paths, so nothing leaks; the claim is wider
    than the mechanism.
- **Needed in r2:** for room channels, either take the readers from the current roster alone (the people who can
  read) or keep the union and correct the removal sentence and I2; test removal of a member who had posted.
  Narrow the per-call sentence to the steps it covers and say what protects the others.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **resolved in decision.** The removal sentence now says a removed member who is a thread party still
    lowers the audience (the union errs low), consistent with I2. The per-call sentence is limited to `agent.run`
    steps with frozen history and says what protects the other steps. A removal test for a member who had posted
    is not named (`09R-P04-D1-R2-S1`).

## 09R-P04-D1-R1-F5 — The verification plan leaves out parts of the plan's focused checks

- **Context:** as F1; "Verification plan (B1 focused)"; plan 04A and 04B "Focused checks"; AGENTS.md verification
  and competing-claimant rules.
- **Classification:** actionable; severity **low**; category verification.
- **Evidence and what is missing:**
  - 04A: "`room_audience_competing_` races membership/level changes with prepared output and **file**/notification
    delivery". The plan lists publication and notification delivery only. The attachment route is level-filtered
    today (`project_message` clears attachments; `ui_attachments.rs`), so the race is testable.
  - 04A: "Use scripted models to inspect exact context". No audience or scope check says it asserts the request
    the scripted model received (for instance: a low-level roster member who never posted, and the over-level
    history and knowledge entries absent from the request).
  - 04B: "`room_budget_` checks … all model execution paths". Listed: rig, Jev, `local_agent`. Not listed: a
    nested run under the room root (a `workflow.call` child and a `channel.call` child) whose call is counted
    against the discussion, capped, and refused when it does not fit; and the `ai.classify` / `decision.agent`
    model steps, which share the rig owner but not the history path.
  - 04B: "Keep existing stack and lease limits unchanged". The plan names no batch checks (fmt, clippy, sqlx
    prepare, migrations, `scripts/stack-budget.sh` on the new families), which p03's gate did.
  - D1.6's two-reserver race needs two live reservers in one discussion, which the one-slot rule normally
    prevents. Say how the test builds them (parallel executions of one run, a child with its parent, or two roots
    of one discussion), or it will be a sequential test with a competing name.
  - F1's long-thread case, F2's multi-addressee case and F3's step-kind cases, once decided.
- **Needed in r2:** add these rows, with the test family each belongs to.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **resolved in decision.** Added: the file-delivery race, captured-request inspection, nested model
    work under a room root, batch checks, how the two live reservers are built (with a declared stand-in
    fallback), the long-thread, multi-addressee and step-kind cases. Leftovers in `09R-P04-D1-R2-S1`.

## 09R-P04-D1-R1-S1 — Rest the lock-order argument on the company lock, and take the lock and the sum in separate statements (non-blocking)

- **Context:** as F1; D1.6 "Check" and "Lock order".
- **Classification:** optional suggestion; category concurrency.
- **Evidence and suggestion:**
  - The order as written is not the one the code takes: `prepare_on` locks the root usage row before the run
    fence (`checkpoint_model_accounts.rs:157-159`), `reserve_on` then locks the fence and the root row again, and
    `charge` re-locks the run inside the receipt trigger (migration `debit_workflow_budget_receipt`). The discussion
    would come after all of these, which is consistent with p03's run → discussion.
  - What makes it safe is that every path I traced that holds a run or root-usage lock together with a discussion
    lock first holds the company row `FOR NO KEY UPDATE`: rig reservation (`management::authorize_run_with_locks`),
    Jev admission (`jev_authorization.rs:110`), publication, pause, the sweep, the reaper, controls and roster
    writers. Inbound acceptance does not, and it only inserts a new discussion. I did not confirm the company
    lock for run completion; the trace D1.6 promises should state it for each locker rather than a pairwise rule
    between the discussion and the root row.
  - Lock the discussion in one statement and compute `room_discussion_token_use` in the next. Under READ COMMITTED
    a sum in the locking statement uses a snapshot taken before the lock wait and would let the second of two
    reservers pass. The root reader already does it this way (`token_budget.rs:125-146`).
  - Check the discussion before the root's approval park, so nobody is asked to approve a request the discussion
    cannot admit.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **adopted.** The lock reasoning now rests on the company row, the trace must cover run completion,
    and a path that locks the discussion and then root usage without the company row reopens the decision. Lock
    and sum are separate statements; the check precedes the approval park.

## 09R-P04-D1-R1-S2 — Carry the room reach as a fact, not a flag beside a nullable unit (non-blocking)

- **Context:** as F1; D1.2.
- **Classification:** optional suggestion; category design.
- **Evidence and suggestion:**
  - The intersection (agent placements and the room's unit) is the right rule for 04A.2 and leaves desks on
    decision d. A flag set from the `RoomTurn` claim works today because only room turns run on room channels.
  - It duplicates a fact the closure already has: the association's channel is a room. A flag plus
    `context_department_id: Option<_>` also allows "room, no unit". Carrying `room_reach: Option<DepartmentId>`
    (resolved once from the association in `context_department_on`) removes both, and a later admission path onto
    a room channel cannot forget to set it.
  - The decision cites a code "`admission.resource_outside_unit`/`…model…`". There is one code per stage
    (`app_error.rs:207-214`); the resource kind is in the message, not the code. The turn reason will be
    `admission.resource_outside_unit` for a model connection too.
  - The 4,096 cap also applies to a desk run reached by `channel.call` from a room; I5 ("desk behaviour
    unchanged") should say so.
- **Resolution history:** 2026-11-26 open (gate r1 review, `09R-P04-D1-R1-N1`).
  - 2026-11-26 gate r2 (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`). Recheck `09R-P04-D1-R2-N1`: **adopted.** A resolved `room` bound replaces the flag; the model code is corrected; I5 names the
    channel-call exception. The bound now serves two rules with different reach (`09R-P04-D1-R2-F2`, last item).

## 09R-P04-D1-R2-F1 — The room call bound is about a third of what r2 states, and its arithmetic sentence does not follow

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; gate recheck 09R-P04-D1 r2
  (`logs/09R-P04-D1-r2-decision-text.md`, sha256 `2f8f81fd…a6d7`), D1.6 "Per-call bound (F1)"; note
  `09R-P04-D1-R2-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a2884c8d`, tree = p03 accepted `977fdd1f…033b`. Follows
  `09R-P04-D1-R1-F1`. Also the recorded learning
  `.trail/learnings/2026-11-26-a-room-discussion-gets-128-000-mac02.md` and TASK "Gate 09R-P04-D1".
- **Classification:** actionable; severity **medium** (the bound is safe, but the decision, the task record and the
  learning give the user a figure three times the real ceiling, and at the real ceiling an ordinary tooled agent
  cannot answer in a room); category design / claims.
- **Evidence:**
  - The history budget counts every byte twice and adds a fixed 4,096: `mandatory_tokens = bytes × 2 + 4096`,
    `history_tokens = bytes × 2 + pairs × 256` (`src/application/workflow/agent_context.rs:31-46`), validated as
    `mandatory + history + reserved_output ≤ request_limit` (`agent_history/selection.rs:27-38`). The selector
    first requires the mandatory input to fit with an empty seed, then adds exchanges while the budget holds
    (`src/adapters/persistence/workflow/agent_history/selection.rs:51`, `:71`).
  - With `request_limit = 24,576` and output 4,096: `2m + 4096 + 2h + 256p + 4096 ≤ 24,576`, so
    **`m + h + 128p ≤ 8,192` bytes**. System prompt, response-contract preamble, tool declarations, the current
    message, the memory pack and all history together get about 8 KB. Mandatory input over 8,192 bytes fails the
    run. r2 names 24,576 as "the bound" that mandatory input must exceed to fail.
  - Sizes on this tree: a tool-less scripted agent's first request is 1,769 bytes; one tool declaration adds about
    700 (`logs/d1-r2-reviewer-tool-request-sizes.txt`). An agent with a real system prompt, a handful of tools
    (MCP schemas are larger than this one) and a recalled memory pack passes 8 KB. In p03's cycle test the history
    alone was about 18 KB by the sixteenth turn; under the bound an agent with 2 KB of mandatory input sees
    roughly the last four exchanges.
  - Later calls of the same run are checked as `input + output ≤ 24,576` for history runs
    (`src/adapters/harness/rig/workflow.rs:84-96`), so the request may grow to 20,480 bytes. A tool result of
    about 11 KB (a knowledge search, an HTTP or MCP response) fails the run with `agent.budget` after its earlier
    effects. r2 does not mention this case.
  - "~13+ full-size reserved-and-settled calls even if a provider reported its whole reservation": a full-size
    reservation is 24,576 (history run) or 28,672, and 128,000 holds five of the first or four of the second.
    Thirteen is about 128,000 divided by a 9 KB request, which is the effective input size without the output.
  - The learning says "at most 24,576 tokens of request (history trimmed to fit)". The user chose 128,000 with
    that figure in front of them.
- **Needed in r3:** state the effective numbers (bytes of mandatory input + history a room call may carry, the
  mandatory ceiling, the growth allowed within a run, the worst-case and the typical number of calls per
  discussion), and decide the bound with them. With 128,000 there is room for a larger one: for a limit `L` the
  largest history-run reservation is about `L / 2`. If about 8 KB is intended, say so and confirm it with the
  user, since the allowance was chosen on the other figure; correct the learning and TASK either way. Tests: a
  mandatory input just over the real ceiling fails `agent.budget` before the provider, and one just under runs; a
  tool result that pushes a later call over the limit, with the turn outcome asserted.
- **Instruction lesson:** second occurrence of R1-F1's lesson in a narrower form: a bound stated in the units of a
  constant, where the code applies a multiplier before comparing. Candidate: "a decision that sets a numeric bound
  quotes the comparison the code makes, not only the constant".
- **Resolution history:** 2026-11-26 open (gate r2 recheck, `09R-P04-D1-R2-N1`).
  - 2026-11-26 gate r3 (`logs/09R-P04-D1-r3-decision-text.md`, sha256 `f683958d…9163`). Recheck `09R-P04-D1-R3-N1`: **resolved by user decision.** There is no room-specific call cap; calls keep the agent's ordinary
    limits and history is trimmed to `min(model limit, remaining allowance)`. The 24,576 figure, the "13+ calls"
    sentence and the first learning are superseded (a replacement learning states the real reason). Tests assert
    against the effective budget. The new trimming contract has its own issues: `09R-P04-D1-R3-F1`, `-F2`.

## 09R-P04-D1-R2-F2 — r2's stop mechanism contradicts itself in four places

- **Context:** as R2-F1; D1.6 "Check", "Stop semantics (F2)" and D1.2 "Carrier (S2)". Follows
  `09R-P04-D1-R1-F2` and `-S2`.
- **Classification:** actionable; severity **low** (the intent is clear and sound; an implementer following the
  text literally gets a mislabelled turn or a broken delegation); category decision consistency.
- **Evidence:**
  - **Informational versus terminal `room.token_limit`.** r2 lets enqueue record `room.token_limit` on an open
    discussion "informationally … the discussion continues running its already-queued turns". The reservation
    check "refuses when the discussion is already token-stopped", and the run trigger labels a failed active turn
    `room.token_limit` "when the discussion's stop_reason is `room.token_limit`". Both read the same column. So
    after enqueue records it, the queued siblings do not continue: each is admitted and refused at its first
    call. And a sibling whose run fails for another reason before any model call (mandatory input over the bound,
    a provider error) is labelled `room.token_limit`.
  - **"Settled `refused` … through the existing turn-settling owner."** The existing owner is
    `cancel_room_turns`, which settles queued turns `cancelled` with the given reason (migration `:22102-22114`),
    as pause and the deadline do. The verification row also says "queued turns refused". One of the two has to
    change.
  - **Off by one.** A reservation is refused when `use + reservation > allowance`; the smallest reservation is
    4,097; enqueue refuses when `use + 4,097 ≥ allowance`. At equality enqueue refuses a successor whose call
    would fit. "Enqueue and reservation agree" needs `>`.
  - **One `room` bound, two rules.** `room: Option<RoomBound { unit }>` is `Some` for a channel-call child under a
    room root (so the step refusal applies) and the same paragraph says D1.2's unit check must not apply to that
    child (it is judged in its destination unit, D1.4). The type as written cannot tell the two cases apart.
    Applied literally, a desk agent reached from a room is refused for resources its own unit owns.
- **Needed in r3:**
  - Make a token stop one thing. The plainest form is the one the deadline already uses: in the refusing commit
    call the shared owner on the discussion's queued turns and its active turn with `room.token_limit`. The active
    turn goes `cancelling` and ends `cancelled room.token_limit` when its run ends, with no inference from
    `stop_reason` in the run trigger and no successor publication from a stopped discussion. Enqueue then either
    performs the same stop when it finds no reservation can fit, or records nothing on the discussion. If r3
    keeps the trigger approach, give the terminal stop a fact enqueue cannot set.
  - State the queued turns' final state as the code will write it, and align the verification row.
  - Use `>` in enqueue's condition.
  - Give the carrier two shapes (the room turn's own closure with its unit; a descendant of a room root), and name
    which rule reads which.
- **Resolution history:** 2026-11-26 open (gate r2 recheck, `09R-P04-D1-R2-N1`).
  - 2026-11-26 gate r3 (`logs/09R-P04-D1-r3-decision-text.md`, sha256 `f683958d…9163`). Recheck `09R-P04-D1-R3-N1`: **resolved in decision.** All four items: the stop goes through `cancel_room_turns` on the queued and
    active turns and a new terminal state `exhausted`, with no inference from `stop_reason`, which only terminal
    stops now set; queued turns end `cancelled`, and the verification row agrees; enqueue's token pre-check and
    its off-by-one are gone; the carrier is `RoomCapture::{Turn { unit }, UnderRoot}` with each rule's reader
    named.

## 09R-P04-D1-R2-S1 — Verification leftovers in r2 (non-blocking)

- **Context:** as R2-F1; "Verification plan (B1 focused)" and "Batch checks".
- **Classification:** optional suggestion; category verification.
- **Evidence and suggestion:**
  - Batch checks run the new tests with `RUST_MIN_STACK=2097152` and leave `scripts/stack-budget.sh` to p06. Root
    `AGENTS.md` says that variable covers libtest's threads only and the runtime's own threads have a separate
    setting; the script is what p03 ran per batch on the `room_` families (about four minutes). Use it here too.
  - p03's batch checks ran clippy with `-D warnings`; r2 names `cargo check`. Keep clippy.
  - `ai.classify` and `decision.agent` under a room root (no history, reservation up to 28,672) are counted and
    bounded by the same owner but have no row.
  - `ROOM_MIN_RESERVATION` and the 4,096 output bound will exist in Rust and in `room_enqueue_turns`; include them
    in the "SQL/Rust constants agree" test.
  - A removal test for a member who had posted in the thread would pin the "union errs low" statement.
  - The long-thread test's assertion "the request stays ≤ 24,576" cannot fail once history is trimmed to about
    8 KB; assert the trimmed size against the effective bound, and that older exchanges are the ones omitted.
- **Resolution history:** 2026-11-26 open (gate r2 recheck, `09R-P04-D1-R2-N1`).
  - 2026-11-26 gate r3 (`logs/09R-P04-D1-r3-decision-text.md`, sha256 `f683958d…9163`). Recheck `09R-P04-D1-R3-N1`: **adopted** in full: `scripts/stack-budget.sh` per batch, clippy `-D warnings`, rows for
    `ai.classify` / `decision.agent` and for removal of a member who had posted, the trimming assertion against
    the effective budget. The minimum-reservation constant no longer exists.

## 09R-P04-D1-R3-F1 — r3 stops a discussion at preparation on an estimate, from places that cannot perform a stop

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; gate recheck 09R-P04-D1 r3
  (`logs/09R-P04-D1-r3-decision-text.md`, sha256 `f683958d…9163`), D1.6 "Call sizing", the sentence "mandatory
  input + output that fits the model but not `room_tokens_left` … stops the discussion `room.token_limit` (same
  owner as below) before any provider call"; note `09R-P04-D1-R3-N1`; reviewer Fable 5.2 (`claude-fable-5-2`),
  effort high; phase p04, worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a2884c8d`, tree = p03
  accepted `977fdd1f…033b`. Plan 04B.2 ("Refuse if no reservation fits"), 04B.3 ("Say precisely which limit
  stopped work").
- **Classification:** actionable; severity **medium** (the case is ordinary — it is the last part of every
  allowance — and as written it either ends a discussion that could still run or surfaces as `agent.budget`
  without stopping it); category design / underspecified mechanism.
- **Evidence:**
  - **It is an estimate.** `history_budget` counts mandatory input as `bytes × 2 + 4096`
    (`src/application/workflow/agent_context.rs:31-46`); the reservation is the request's actual bytes plus
    output (`src/adapters/harness/rig/execution.rs:191-201`). For 10 KB of mandatory input and the default
    16,384 output the budget needs about 40,500 and the reservation about 27,000. With between those two left,
    r3 ends the discussion although the call fits. r3 removed enqueue's token pre-check for exactly this reason
    ("the reservation is the one place that knows a call's size") and calls the reservation check authoritative.
  - **It is decided on a plain read.** `room_tokens_left` is read without the discussion lock. A terminal stop
    would be taken on a figure that an in-flight call's settlement can change.
  - **The budget error has three sources, and "over the model limit" and "over the allowance" look the same
    there.** `recall_tokens()` calls `history_budget` and propagates its error
    (`src/application/workflow/agent_memory.rs:177-184`), from the recall plan that runs before the freeze
    transaction (`src/adapters/persistence/workflow/agent_history/recall.rs:148`); the selector checks the
    mandatory input first (`agent_history/selection.rs:51`); `with_frozen_history` recomputes it
    (`agent_context.rs:51-59`). All three return `ExecutionFailure::Budget`, today's `agent.budget`.
  - **A stop is a write** (turns cancelled, discussion `exhausted`, committed while the step fails). r3 gives the
    lock prefix and the committed outcome for the reservation path only. For preparation it names no transaction,
    no lock order, no `Preparation` outcome and no failure code; "Affected contracts" lists `room_tokens_left`
    and `history_budget` only. `Preparation` has `Ready`, `Parked`, `AtCapacity`
    (`agent_history/preparation.rs:19-23`).
  - Implemented as the code stands, a step near the end of the allowance fails `agent.budget`, the discussion
    stays open, and each queued sibling is admitted to fail the same way: R1-F2's behaviour, in the band where
    less than `2 × mandatory + 4096 + output` is left. With the default output that band starts around 30–40 K
    below the allowance.
- **Needed in r4:** keep one stop site. The smallest change: never let the allowance fail the budget — use
  `request_limit = min(policy.request_input_tokens, max(room_tokens_left, mandatory_tokens +
  reserved_output_tokens))`, so with too little left the history is empty, recall is skipped, the step prepares,
  and the reservation check (actual size, discussion locked, company row held) refuses and stops the discussion.
  `agent.budget` then keeps its one meaning, over the model or server limit. If r4 keeps a stop at preparation
  instead, name for each of the three sites the transaction, its locks, the committed outcome and the run code,
  and justify stopping on the doubled estimate. Tests: with less left than the estimate but more than the actual
  reservation, the call runs; with less than the actual reservation, the discussion stops `room.token_limit`
  with no provider call; the same for an agent that binds memory (the recall-plan path).
- **Instruction lesson:** candidate: "when a decision routes a new outcome through an existing error, list every
  place that error is raised". One occurrence.
- **Resolution history:** 2026-11-26 open (gate r3 recheck, `09R-P04-D1-R3-N1`).
  - 2026-11-26 gate r4 (`logs/09R-P04-D1-r4-decision-text.md`, sha256 `f6810a7f…2a50`). Recheck `09R-P04-D1-R4-N1`: **resolved in decision.** `request_limit = min(policy.request_input_tokens, max(room_tokens_left,
    mandatory_tokens + reserved_output_tokens))`: a low remainder empties history and the recall share, the
    budget validates with an empty seed by construction, and `agent.budget` keeps its one meaning. Nothing at
    preparation stops a discussion or writes; the reservation check, on the actual reservation and under the
    discussion lock, is the single stop site. `recall_tokens` cannot fail for the allowance any more, so the
    recall-plan path needs no handling. Implementation pending.

## 09R-P04-D1-R3-F2 — "Frozen in the preparation" is not enough for `room_tokens_left`: re-entry recomputes the preparation and compares it

- **Context:** as R3-F1; D1.6 "Call sizing", the sentences "the preparation freezes `room_tokens_left` … (a plain
  read …)" and "The value is frozen in the preparation, so `with_frozen_history` recomputes the same budget".
- **Classification:** actionable; severity **low** (a p03 tool-call e2e would catch the first case; the decision
  should not leave it to be found that way); category design precision.
- **Evidence:**
  - Every later entry of a step rebuilds the candidate preparation from live facts and then restores the frozen
    one: `restore_on` overlays the saved capture flag, memory pack, desk listing, department, scope context and
    history onto the fresh candidate and requires the result to equal the saved document, else `Conflict("Frozen
    agent preparation changed")` (`src/adapters/persistence/workflow/agent_history/frozen.rs:15-62`). The
    department is overlaid first for the stated reason that it changes the budget the frozen history was sized
    with (`:34-37`).
  - A candidate that reads `room_tokens_left` afresh differs from the saved one as soon as the discussion's use
    moves, which the step's own first call does. Without an overlay of the saved value, the second entry of every
    room step (after a tool call, a wait, a retry) fails in `with_frozen_history` ("Frozen history differs from
    the prepared request", `agent_context.rs:51-59`) or in the equality check.
  - Steps without history have no frozen document, and the preparation's JSON is hashed into the checkpoint's
    identity (`capability_fingerprint`, `src/application/workflow/agent.rs:412-416`). If `ai.classify` and
    `decision.agent` preparations under a room root carry a freshly read `room_tokens_left`, their identity
    changes between entries. r3 says these steps are not trimmed, so they need no such field.
  - The recall plan is sized from a candidate built before the freeze transaction (`recall.rs:148`), so the value
    is read twice before it is frozen.
- **Needed in r4:** say that `restore_on` overlays the saved `room_tokens_left` before the history, as it does the
  department; that only history-bearing steps carry the field; and which read sizes the recall. Test: a room step
  that makes a second call after a tool result re-enters with its frozen preparation (one of p03's tool-call e2e
  cases, with allowance use asserted to have moved in between).
- **Resolution history:** 2026-11-26 open (gate r3 recheck, `09R-P04-D1-R3-N1`).
  - 2026-11-26 gate r4 (`logs/09R-P04-D1-r4-decision-text.md`, sha256 `f6810a7f…2a50`). Recheck `09R-P04-D1-R4-N1`: **resolved in decision.** The value is read once when the candidate is first built, before the
    recall plan, carried on the history section and persisted; `restore_on` overlays the saved value before the
    history and equality check, as it does the department; steps without a history exchange carry no field, so
    their checkpoint identity is unaffected. A second-entry test is named. Implementation pending.

## 09R-P04-D1-R3-S1 — Notes on the r3 stop and on what "tokens left" means (non-blocking)

- **Context:** as R3-F1; D1.6 "Stop owner", "Backends", D1.7, verification.
- **Classification:** optional suggestion; category tests / records.
- **Evidence and suggestion:**
  - The refusing run fails with `agent.room_token_limit`, and in the same commit its turn becomes `cancelling`,
    which makes it a target of the worker pass's `cancel_turn_runs`. On the production engine the two race, so
    the run can end `cancelled` by the reaper before its worker records the failure. Assert the run code in a
    test that does not run the room pass, or accept either terminal run state in the e2e and assert the turn and
    discussion, which are deterministic.
  - "Enqueue refuses any target of a discussion that is not `open` with that discussion's `stop_reason`": a
    `closed` discussion has none. Name the fallback reason, even though the case is unreachable.
  - With no output cap a call needs its request bytes plus up to 16,384 of headroom, and Jev needs its body plus
    65,536. D1.7's "tokens left" can therefore show tens of thousands while nothing fits. Say so in the notice
    to p05, so the page does not read as a bug.
  - D1.7's states now include `exhausted`.
- **Resolution history:** 2026-11-26 open (gate r3 recheck, `09R-P04-D1-R3-N1`).
  - 2026-11-26 gate r4 (`logs/09R-P04-D1-r4-decision-text.md`, sha256 `f6810a7f…2a50`). Recheck `09R-P04-D1-R4-N1`: **adopted:** run codes asserted without the room worker pass and turn/discussion outcomes on the
    production engine; fallback reason `room.discussion_closed`; D1.7 shows `exhausted` and labels the remainder,
    with the p05 notice saying a remainder may fit no call.

## 09R-P04-D1-R4-S1 — Leftovers in the r4 text (non-blocking)

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; gate recheck 09R-P04-D1 r4
  (`logs/09R-P04-D1-r4-decision-text.md`, sha256 `f6810a7f…2a50`), D1.6 "Accounting", "Call sizing" and the
  verification plan; note `09R-P04-D1-R4-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04,
  worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a2884c8d`.
- **Classification:** optional suggestion; category records / tests.
- **Evidence and suggestion:**
  - "Accounting" still says `room_discussion_token_use` is "read by enqueue, reserve and inspection". Since r3
    enqueue reads no tokens; the readers are preparation (plain read), the reservation check and inspection.
  - The verification row for a low remainder covers "below mandatory + output … the reservation check stops the
    discussion". The case the floor exists for is the one in between: less left than the doubled estimate but
    more than the actual reservation, where the call must run. Add it; it is the only test that fails if someone
    later removes the `max`.
  - Use a saturating subtraction for `allowance − use`; use can exceed the allowance by a settlement above its
    reservation.
  - An agent that binds memory takes the recall-plan path before the freeze; one of the trimming tests should use
    such an agent so "read once, before the recall plan" is exercised.
- **Resolution history:** 2026-11-26 open (gate r4 recheck, `09R-P04-D1-R4-N1`).

## 09R-P04-B1-R1-F1 — New B1 behaviour that the plan and the gate require tests for has no executed evidence

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; batch review `09R-P04-B1-R1` of p04 B1 (04A + 04B),
  artifact HEAD `a2884c8d`, digest `ca7bcc2ce9853d11e78b2e163ba65f415ec8cfbc55700def541c7065d465adc1`; note
  `09R-P04-B1-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`. Requirements: `plan/09-rooms/04-scopes-budgets-and-lifecycle.md`
  04A and 04B with their "Focused checks", gate `logs/09R-P04-D1-r4-decision-text.md` "Verification plan", `AGENTS.md`
  (competing claimants for a concurrency protocol).
- **Classification:** actionable; severity medium; category verification (missing tests on new code paths). No
  code defect was found in the paths below by reading; none of them has been run.
- **Evidence:** `grep -rn -E "fn (room_scopes|room_resources|room_audience|room_delegation|room_budget)"` finds ten
  tests: three budget-arithmetic unit tests, one closure test seam, five engine tests and one declared stand-in. Read
  against the plan and gate, these parts are NOT EXERCISED (the author's `TASK.md` declares G1–G6; items marked
  "undeclared" are not in that list):
  1. **Audience after preparation (G1).** Plan 04A.3: "Test both addition of a lower-level person and removal after
     preparation"; focused check `room_audience_competing_` "races membership/level changes with prepared output and
     file/notification delivery". Present: one test of the ceiling at admission
     (`room_audience_a_lower_level_member_who_never_posted_bounds_the_turn`). Absent: a lower-level member added after
     preparation (next `agent.run` call refused before the provider), removal after preparation, the attachment case,
     and every `room_audience_competing_*` race. D1.3 changed who is a reader (`knowledge.rs:76-82`, the roster
     union), so the per-call recheck with a member who never posted is new behaviour, not a regression family.
  2. **Jev under a room root (G2).** `jev_runtime.rs:210-216` (the `discussion_on` call in `admit_on`) and
     `application/workflow/jev_runtime.rs:315-317` (`jev.room_token_limit`) are executed by no test. Plan 04B focused
     check: "`room_budget_` checks ... all model execution paths"; "Assert every call is refused before invoking a
     fake provider when its reservation cannot fit".
  3. **Nested model work (G3, allowance part).** Plan 04B.3: "Include native/local execution and nested model work".
     No test runs a `workflow.call` child or a `channel.call` child under a room root, so
     `children.rs:334` (`room_under_root_on`, the only producer of `RoomCapture::UnderRoot`) never returns a room, and
     no test shows a child's call counted or refused. Undeclared: `ai.classify` and `decision.agent` under a room root
     (gate verification plan) are not run either.
  4. **History trimming on the engine (undeclared).** The user's decision ("no room cap, history trimmed to fit")
     rests on three unit tests of `history_budget` arithmetic. My samples
     (`logs/b1-r1-reviewer-request-sizes.txt`) show the two SQL-reader branches each ran once — the floor
     (`left=7999`, `request_limit 24200 = 7812 + 4 + 16384`, empty seed) and `LEAST` (`request_limit = left` on all
     16 turns of the cycle) — but the remainder never shortened a history: the largest
     mandatory + history + output in any run is 66,338 against a limit near 128,000. Absent from the gate's list: a
     captured request that carries only the newest exchanges that fit, with its reservation fitting
     `room_tokens_left`; a long thread still running the first call of a new discussion; a second entry of a step
     restoring the saved `room_tokens_left`; the band case of `09R-P04-D1-R4-S1` (less left than the doubled estimate
     but more than the real reservation, where the call must run — the only test that fails if the `max` is removed).
  5. **The stop racing the sweep and a pause; crash and retry (undeclared).** Gate: "Also a refusal racing the
     deadline sweep and a pause (each finishes; one terminal state wins), crash (unsettled kept at reserved) + retry
     accounting". Plan: `room_budget_competing_` "verifies reserve/settle, crash recovery and retry accounting".
     `discussion_on` is a new writer of discussion and turn state beside the sweep and the pause, so `AGENTS.md`
     asks for competing claimants. Present: the two-reserver stand-in only. Its "crashed call stays charged"
     assertion (`room_budget_e2e_tests.rs:561-566`) is refused because the discussion is no longer open
     (`token_budget.rs:353-355`), not because of the unsettled row; only the last line (`left < want`) reads the
     unsettled reservation.
  6. **Run failure codes (undeclared).** No test asserts `agent.room_token_limit` (gate: "assert run codes in tests
     without the room worker pass"); the engine test accepts `failed` or `cancelled` with no code. My one sample
     recorded `terminal:agent.room_token_limit`.
  7. **Attribution (undeclared).** Plan 04B.1: "Agent membership in another unit does not move billing there"; focused
     check "`room_budget_` checks unit/goal attribution". `room_scopes_…` asserts `unit_id` for an agent with no
     placement; the test that places the agent elsewhere (`room_resources_…`, lead of `billing`, room in `support`)
     asserts no usage row. Goal attribution and unit ancestor caps under a room turn are not asserted.
  8. **Resources (partly declared).** Plan 04A focused check: "`room_resources_` refuses sibling resources and an
     ownership move". The one test refuses a sibling skill and then moves it into reach, so the next turn runs. No
     test moves a resource out of the room's reach and sees the next turn refused, and the room-unit start of the
     model-connection check (`unit_resources.rs:339-371`, its own SQL) and of an HTTP or MCP tool connection never
     runs with a refusing outcome. The author's mapping declares the model-connection variant as sharing the code
     path; the move-out case is not declared.
- **Which declared gaps block acceptance:**
  - Blocking: G1, G2, G3 (allowance over nested work), and the undeclared items 4 (one engine trimming test, the
    second-entry restore and the band case), 5 (stop against sweep and pause, on two connections with a barrier),
    6, 7 and 8 (each is one or two assertions, or one more step in an existing test).
  - Not blocking, each needs a recorded disposition: G3's D1.4 part (delegation return-only: code unchanged; name the
    existing test that proves it or carry `room_delegation_*` to a named phase); G4 (dispatch backstop by direct
    call — ten new lines at `local_agents/admission.rs:22-33`; native MCP by a stated reason); G5 (enqueue onto a
    non-open discussion: new SQL branch at migration `:22259-22266`, reachable only when a publication passes the
    fence of a stopped discussion; a direct SQL call covers it); G6 (the use case has no caller until p05; carry the
    non-reader test with notice 09R-C004 or add it with the existing doubles).
  - G7 is not a gap: `logs/b1/stack-budget.txt` shows the run (255 passed, 5 ignored, on the final tree). The record
    should say so.
- **Needed:** add the blocking tests with nonzero counts and map each to its decisive assertion; for the stand-in keep
  the declaration and fix the comment at `:561`; record a disposition for each non-blocking gap.
- **Instruction lesson:** a declared-gap list should be generated from the gate's verification plan line by line; five
  promised checks were missing from both the tests and the gap list.
- **Resolution history:**
  - 2026-11-26 open (batch review, `09R-P04-B1-R1-N1`).
  - 2026-11-26 **resolved** at recheck `09R-P04-B1-R2` (digest `6543a621…c265`, note `09R-P04-B1-R2-N1`). By item:
    1 resolved — five `room_audience_*` engine tests and one `room_audience_competing_*` race
    (`room_audience_e2e_tests.rs`); the tests also found that a room reply above level 0 could not publish, fixed in
    `knowledge_message.sql` (judged in the note). 2 resolved — Jev through a desk child, the only way Jev reaches a
    room. 3 resolved — `ai.classify`, `decision.agent`, a `workflow.call` child and a `channel.call` child, each
    counted and refused. 4 resolved — engine trimming test, the band case, and the second entry inside the
    `channel.call` test. 5 resolved as a declared stand-in — the production check against the production sweep and
    pause on two connections in both orders, and crash/retry arithmetic; limits recorded in the note. 6 resolved in
    substance — rig mapping unit test plus engine observation (both codes seen in my run); the engine assertion
    passes on an empty list. 7 resolved — a `billing`-placed agent is charged to the room's `support`, no goal,
    ancestor roll-up rows; cap enforcement not rerun (unchanged code). 8 resolved — move out of reach refused, model
    connection refused; an HTTP or MCP tool connection not run (same function as skills). Dispositions accepted:
    D1.4 asserted in the `channel.call` test; G4 kept untested as defence in depth; G5 covered by a direct SQL
    replay; G6 carried to p05, which needs the coordination notice at acceptance; G7 recorded as run. Leftovers are
    in `09R-P04-B1-R2-S1`.

## 09R-P04-B1-R1-S1 — Smaller points on the B1 code and records (non-blocking)

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; batch review `09R-P04-B1-R1`, artifact HEAD
  `a2884c8d`, digest `ca7bcc2c…adc1`; note `09R-P04-B1-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high;
  phase p04, worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** optional suggestions; categories contract wording, failure labels, style, records.
- **Evidence and suggestion:**
  - **Two reads of `room_tokens_left` (the implementation note).** Gate r4 says the value is read once before the
    recall plan. `candidate_on` (`agent_history/preparation.rs:279-295`) reads it on every call, so the recall plan
    (`recall.rs:148`) sizes its pack on one read and the freeze stores a later one. This cannot fail a step:
    `with_memory` does not check the pack against `recall_tokens()` (`agent_memory.rs:118-129`), and the floor in
    `history_budget` (`agent_context.rs:41-52`) is computed from the mandatory input including the pack, so a lower
    second read only shortens history. `restore_on` overlays the saved value before the history
    (`frozen.rs:53-62`). Accepted as implemented; amend the decision record so the contract says "the freeze's read
    is the one that is kept".
  - **A non-token stop is reported as the token limit.** `discussion_on` returns `Refused` for any discussion that
    is not open (`token_budget.rs:353-355`), and both callers turn that into `agent.room_token_limit` /
    `jev.room_token_limit`. A run that reserves after the deadline sweep or a pause stopped its discussion, and
    before its own cancellation lands, fails with the token code while its turn says `room.deadline` or
    `room.paused`. Invariant I4 says every stop names its limit. Return the stop reason (or a distinct outcome for a
    discussion stopped by something else) so the run code matches.
  - **Tuple alias.** `type ScopeRow = (Option<Uuid>, Option<Uuid>, Option<Uuid>, String)`
    (`room_budget_e2e_tests.rs:227`) is a four-element tuple with three same-typed fields; `src/AGENTS.md` "Name
    your tuples" asks for a struct (`TurnRun` just above it is the model).
  - **Record wording.** "12 pre-existing errors in 9 files" counts two "could not compile" lines; the lint sites
    are 10 in 9 files, the same set as p03. G7 reads as a gap but its run exists. The gate's batch check
    `cargo check --offline --all-targets` has no log of its own; mine is
    `logs/b1-r1-reviewer-check-all-targets.txt` (finished, no warnings). `logs/b1/regression-2.txt` (10:32:42)
    predates the last source writes, one of them to a production file (`agent_manifest/mod.rs` 10:35:59,
    `room_budget_e2e_tests.rs` 10:36:24); the manifest says only "before the two clippy-only test edits". My rerun
    of the same command on the frozen tree gives the same result (997 passed, the one known unrelated failure;
    `logs/b1-r1-reviewer-regression-final-tree.txt`), so the record can cite it.
- **Resolution history:**
  - 2026-11-26 open (batch review, `09R-P04-B1-R1-N1`).
  - 2026-11-26 **adopted** at recheck `09R-P04-B1-R2` (note `09R-P04-B1-R2-N1`): `DiscussionTokens::Stopped`
    separates a stop by deadline, pause or cancellation from the allowance (`token_budget.rs:360-365`), mapped to a
    lost-ownership retry in rig (`checkpoint_models.rs:117-119`) and Jev (`jev_runtime.rs:217-221`); `ScopeRow` is a
    struct; the record wording is corrected in TASK; the two-reads contract is restated in TASK (the pinned r4 text
    is unchanged, as it should be).

## 09R-P04-B1-R2-S1 — Leftovers after the B1 corrections (non-blocking)

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; recheck `09R-P04-B1-R2` of p04 B1, artifact HEAD
  `a2884c8d`, digest `6543a6214045b10d756d3656c6eae0414af6768e0fb163ec0706f187cb81c265`; note `09R-P04-B1-R2-N1`;
  reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04, worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** optional suggestions; categories test documentation, test strength, records, style. None
  changes the outcome for the digest.
- **Evidence and suggestion:**
  - **Two test comments describe the code before the fix.** `room_audience_e2e_tests.rs:394-401` documents the
    control test with "FAILS today: the completion's second release check …"; it passes now, and the learning tells
    people to keep this test. `:40-42` says a room reply "is released to its sender (`knowledge_message.sql`'s
    `email` clearance)", which the fix removed. Rewrite both to say what the test guards (a room reply above level 0
    publishes because it is an internal entry), and drop `verify_owner` from the three callers if it is no longer
    needed.
  - **The audience race does not pin the stamp.** `room_audience_competing_…` asserts
    `restricted == (access_level > 2)` for each listed message (`:787-793`). That is the read rule itself; it would
    also hold for a reply stamped below its content. Rounds 1–3 address nobody (my run:
    `[(0, 1, 1), (1, 1, 0), (2, 1, 0), (3, 1, 0)]`), so only round 0 has a second check. Assert
    `messages.access_level = 5` for each published reply, as the non-race test does.
  - **Two gate items still unrun, with no disposition.** A level change racing the reply (plan 04A focused check:
    "races membership/level changes"), and "removal of a member who had posted keeps lowering that thread's
    audience". Both rest on unchanged live reads; add a round to the race or record why not.
  - **Run-code assertions pass on an empty list.** `room_budget_steps_e2e_tests.rs:422` and `:590` use
    `codes.iter().all(..)`. Both codes appeared in my run and the author's three, and the rig mapping has its unit
    test, so this is evidence by observation. A Jev counterpart of the rig mapping test, or asserting "the code, or
    the run was cancelled with no attempt code", would make it an assertion.
  - **New tuples.** `attempt_failures` returns `Vec<(String, Option<i16>, Option<i16>)>`
    (`room_audience_e2e_tests.rs:206`) and `outcomes` returns `Vec<(Uuid, &str, Option<&str>)>`
    (`room_budget_steps_e2e_tests.rs:82`); `src/AGENTS.md` "Name your tuples" asks for structs at three elements.
  - **What the p05 notice should carry.** G6's non-reader test for `ChannelUseCases::room_discussions`; and a
    warning that the release check now treats every reply into a room as internal, so any room transport p05 adds
    (email or other delivery of room entries) must check each recipient's level at delivery. Coordination r20 has no
    09R-C004 yet; the carry exists only in TASK and HANDOFF until it does.
  - **Adopted at gate r4, not done:** a trimming test with a memory-binding agent (`09R-P04-D1-R4-S1`). The two
    reads were accepted by reading the code; say in TASK that this one is dropped or carried.
- **Resolution history:** 2026-11-26 open (recheck, `09R-P04-B1-R2-N1`). 2026-11-26 **closed** at the B2 batch review
  (`09R-P04-B2-R1-N1`): comments rewritten; each raced reply's stamp asserted (`stamp_of`, 5); two `Lower` rounds and
  the removed-party test added; run-code checks now assert "the code, or the child `cancelled` with no code";
  `AttemptFailure` and `TurnOutcome` named; the p05 carry is 09R-C004 r1; the memory-binding trimming test is a
  declared gap for p06. My run: 24 passed, race `[(0, 1, 1), (1, 1, 0), (2, 1, 0), (3, 1, 0), (4, 1, 1), (5, 1, 1)]`,
  both codes observed (`logs/b2-r1-reviewer-s1-run.txt`).

## 09R-P04-D2-R1-F1 — D2.3's cancel order ends an archived turn as `room.run_cancelled`, not `unit.archived`

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; architecture gate 09R-P04-D2 r1
  (`logs/09R-P04-D2-r1-decision-text.md`, sha256 `38bd7a21…8432`), section D2.3 and the `room_lifecycle_` row of the
  verification plan; note `09R-P04-D2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04,
  worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a2884c8d`, tree `6543a621…c265`.
- **Classification:** actionable; severity low; category decision contradicts existing code (stop reason, order of
  writes inside the archive transaction).
- **Evidence:** D2.3 cancels the runs first, "then the subtree rooms' turns still `queued`/`active` with
  `cancel_room_turns(…, 'unit.archived')` (after the runs, so an active turn whose run is now terminal goes straight
  to `cancelled`)". A run cancelled by the archive is made terminal in the archive transaction
  (`controls.rs:199-224`, the `UPDATE workflow_runs SET state='cancelled'` at `:285`), and that update fires
  `settle_room_turn_from_run` (migration `:22339-22349`), which settles the run's `active` turn as
  `cancelled` / `room.run_cancelled` at once. When `cancel_room_turns` runs afterwards that turn is no longer
  `active`, so it keeps `room.run_cancelled`. Only queued turns, and active turns whose run had already succeeded,
  get `unit.archived`. The turn that was actually working when the unit was archived is the one that does not name
  the archive, while its discussion says `unit.archived`. The verification row "cancel-and-archive cancels
  queued/active turns and discussions (`unit.archived`) and runs" cannot hold for it.
  The existing owners do it the other way round: pause and the deadline sweep first mark the turns
  (`active` → `cancelling` with the reason), then cancel the run, whose trigger finishes `cancelling` → `cancelled`
  and keeps the reason (`room_turns.rs:400-420`, `:488-520`; `cancel_turn_runs_on` calls the same
  `cancel_for_archive_on`).
- **Needed:** in D2.3, either mark the subtree rooms' turns `unit.archived` before the runs are cancelled, as pause
  and the sweep do, and say which rows are locked in which order (today's pause order is company → the active run →
  `room_threads` → turns; a turns-then-runs order is new and needs one sentence on why the company row makes it
  safe), or decide that `room.run_cancelled` is the intended reason and write that in D2.3 and in the test row. In
  both cases state the three shapes separately: a queued turn, an active turn with a live run, and an active turn
  whose run succeeded and whose reply is not yet published (including what its pending reply decision becomes when
  publication is later refused at the fence).
- **Instruction lesson:** when a decision adds a writer to rows that already have triggers, name the trigger outcome
  for each step in the stated order.
- **Resolution history:** 2026-11-26 open (gate r1, `09R-P04-D2-R1-N1`). 2026-11-26 **resolved** at r2
  (`09R-P04-D2-R2-N1`): D2.3 marks turns before runs; the three shapes each end `unit.archived` by the named
  functions; lock order argued and checked. The stated mechanism for the pending reply is wrong though the outcome
  holds (`09R-P04-D2-R2-S1` item 1).

## 09R-P04-D2-R1-F2 — The lock claim contradicts the evidence it cites, and the competing tests leave out the new writer's peers

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; gate 09R-P04-D2 r1 (sha256 `38bd7a21…8432`),
  D2.2 "Serialization" and the verification plan; note `09R-P04-D2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`),
  effort high; phase p04, HEAD `a2884c8d`, tree `6543a621…c265`.
- **Classification:** actionable; severity low; category evidence and verification plan. The lock claim itself is
  true in the code I traced.
- **Evidence:**
  1. D2.2 rests on "publication (successor enqueue in `room_reply::continue_on`) … take the company row". The
     investigation the decision names as its evidence says the opposite in bold: "Successor enqueue
     (`room_reply.rs:280-313` `continue_on`, from `channel_reply_publish.rs:157`) takes none of the archive's locks"
     (`logs/investigation-goals-archive.md`). The code agrees with the decision, but only through a chain the text
     does not give: `publish_final_reply` → `lock_run_on` (`channel_reply_publish.rs:78`) → `prelock_reply_on`
     (`channel_reply_publish_authority.rs:22`) → `prelock` → `authorize_run_with_locks`
     (`action_account_hints.rs:496`) → `authorize_person_with_locks`, which takes
     `companies … FOR NO KEY UPDATE` (`authority.rs:80-82`). `continue_on` and the fence take none themselves. A
     reader checking the claim against the cited evidence finds it refuted.
  2. D2.3 makes the archive a new writer of turn and discussion state, beside the deadline sweep, a pause and the
     token refusal. The plan's `room_archive_competing_` list has three pairs, all "archive against a writer of new
     work". There is no pair "cancel-and-archive against another stopper" (sweep or pause). B1 was sent back for
     the same omission (`09R-P04-B1-R1-F1` item 5); `AGENTS.md` asks for competing claimants when a concurrency
     protocol changes.
  3. "Archive vs inbound human enqueue" does not say which entry it drives. The protection for that pair is the
     inbound commit's own gate and revision recheck (`thread/inbound.rs:153`, `:239`, `:252-285`): an inbound that
     loses gets `Superseded` and is routed again, and never reaches `room_enqueue_turns`. A test that calls
     `room_enqueue_turns` directly would exercise only the new plain unit read, which is the backstop.
  4. The plan lists regression families and the stack budget but not the batch checks the D1 gate listed (fmt,
     `check --all-targets`, clippy, sqlx prepare, migration on a reset database).
- **Needed:** give the lock trace in D2.2 and mark the investigation sentence as superseded; add one both-orders
  pair of cancel-and-archive against the deadline sweep or a pause, asserting one terminal state and reason per
  turn and discussion; say that the inbound pair runs the real inbound commit and asserts its outcome (stored and
  counted, or `Superseded` then refused on re-routing); list the batch checks.
- **Resolution history:** 2026-11-26 open (gate r1, `09R-P04-D2-R1-N1`). 2026-11-26 **resolved** at r2
  (`09R-P04-D2-R2-N1`): trace in D2.2; sweep and pause pairs planned; inbound pair on `ingest_canonical` in both
  orders with an invariant loop; batch checks listed. The tests themselves are checked at the batch review.

## 09R-P04-D2-R1-S1 — Smaller points on D2 r1 (non-blocking)

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; gate 09R-P04-D2 r1 (sha256 `38bd7a21…8432`);
  note `09R-P04-D2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; phase p04.
- **Classification:** optional suggestions; categories wording, user-facing copy, schema guards.
- **Evidence and suggestion:**
  - **The refusal text will miscount.** `open_work_text` says "{count} unfinished run(s) …"
    (`app_error.rs:310-320`) and D2 says "UI copy unchanged". With D2.2 the count adds open discussions, so a
    discussion with one live run reads as two runs, and a discussion waiting on a reply reads as a run that does
    not exist. Count runs and discussions separately, or change the wording.
  - **"No goal" is not frozen.** A discussion whose first turn found no live goal stays NULL, and a later turn can
    freeze one if the tree changed in between. That matches 08 for a thread without a goal, and no model or mention
    can cause it, but D2.1 reads as if the lineage were fixed from the first turn. After a goal → standing change
    the same discussion's later runs may record a different goal through the chain, so one discussion can appear
    under two goals in rollups. Say both.
  - **Delete guard.** `lifecycle.rs:290-303` refuses deleting a goal with recorded runs or threads with a clear
    message; D2.6 relies on "runs record it whenever a discussion does" plus the new key. A discussion row can
    outlive its turns' rows only in odd cases, but adding `room_discussions` to that one query costs nothing and
    keeps the refusal a message instead of a foreign-key error. A `BEFORE INSERT` use of `guard_goal_unit_insert`
    on the new column would also hold "inserted NULL or live" without relying on the one inserter.
  - **D2.2's parenthesis is loose.** Removing an agent member cancels that member's turns, not the discussion's
    (`room_member_left_agent_work`). The invariant still holds, through the close trigger and the unfinished run;
    the sentence should say so.
  - **A goal discussion elsewhere blocks without a cancel path** for up to the 15-minute deadline. The refusal
    should tell the manager that, as the "other departments" wording does for runs.
- **Resolution history:** 2026-11-26 open (gate r1, `09R-P04-D2-R1-N1`). 2026-11-26 **closed** at r2
  (`09R-P04-D2-R2-N1`): copy, insert guard, delete guard and stop-path wording adopted; freezing "none" declined
  with a reason I accept; the 15-minute block accepted as 08's shape.

## 09R-P04-D2-R2-S1 — Points on D2 r2 (non-blocking)

- **Context:** gate recheck `09R-P04-D2-R2`, decision r2 (`eb2649df…e4ab`), sections D2.3, D2.1 and the
  verification plan.
- **Classification:** optional. Item 1 is a factual correction (the outcome it describes is right and nothing new
  has to be built, so it does not block); items 2 and 3 are suggestions.
- **Evidence:**
  1. D2.3 says the pending publication "finds the room's unit archived and is refused as an archived desk's is
     (routing/`takes_traffic`)". No such check exists on the publication path. `takes_traffic` is read only by
     inbound routing (`src/application/use_cases/thread/ingest/relay.rs:193`, `routing.rs:862, 1077`), and
     `publish_final_reply` (`workflow/channel_reply_publish.rs:62-128`), `lock_run_on`, `validate_on`
     (`channel_reply_publish_authority.rs:18-103`) and `recheck_routes_on` (`workflow/message_writer.rs:112-163`)
     never read `archived_at`. What refuses the reply is the room fence: the turn is no longer `active`
     (`workflow/room_reply.rs:229-243`) → `RoomFence::Refused` → `refuse(…, AuthorityRevoked)`
     (`channel_reply_publish.rs:122-124`) → decision `failed` (`channel_reply_publication.rs:126-131`); the decision
     trigger then touches only `active` turns. An 08 desk's finished reply is, as far as the code shows, still
     published after an archive.
  2. Archive is the first room stopper to take turn rows before run rows. It is safe under the company row (checked
     in `09R-P04-D2-R2-N1`), but pause and the sweep avoid needing the argument by locking the runs first
     (`workflow/room_turns.rs:361`, `:259-262`).
  3. The declined "freeze none" case is now decided behaviour (a discussion whose first turns resolved no goal
     records the first goal a later turn resolves) and has no planned test; `room_goal_` covers only the frozen
     direction.
- **Needed (optional):**
  1. Record the correction in TASK when B2 starts, and have the `room_lifecycle_` held-reply test assert what
     actually happens: decision `failed` with the authority-revoked diagnostic, turn `cancelled`/`unit.archived`, no
     message, no successor. Do not add an archived-unit check to publication to make the sentence true unless that
     is decided separately; it would change 08 desks.
  2. Either lock the cancel set's runs `FOR UPDATE` (in the existing `kind, id` order) before step 1, which gives
     archive the same run-then-turn order as pause and the sweep, or keep r2's order and say so in the code comment.
  3. One `room_goal_` case for "none, then a goal after a tree change", so the accepted two-goal behaviour is pinned.
- **Instruction lesson:** when a decision says existing code already refuses something, cite the refusing line. Two
  statements of that kind in this phase (D1.3's audience sentence, this one) were written from memory and were
  wrong; both times the outcome survived only because another mechanism covered it.
- **Resolution history:** 2026-11-26 open (gate r2, `09R-P04-D2-R2-N1`).

## 09R-P04-B2-R1-F1 — No B2 test reaches a publication after an archive, though the records say one does

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; batch review `09R-P04-B2-R1` of p04 B2 (04C),
  base `a2884c8d`, digest `f782d9282469ac3c67509d679ae4fb7ee46f987139a7607ac28e11eac5bf4312`; note
  `09R-P04-B2-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** actionable, **medium**; category test evidence for a concurrency protocol (AGENTS.md
  "competing claimants"), and records. No code defect found.
- **Evidence:** the gate plan (D2 r2, verification) requires `room_archive_competing_` "archive vs successor
  publication" in both orders and `room_lifecycle_` "the held reply is not published and queues no successor";
  TASK (`09R-P04-D2-R2-S1` disposition 1) says "the held-reply test asserts the fence refusal", and the B2 mapping
  says the fence refusal "is asserted by outcome (held answer not published)". Three places could show it; none
  does. I sampled each test's database while the tests ran (`logs/b2-r1-reviewer-race-end-states.txt`, run
  `logs/b2-r1-reviewer-focused-run.txt`):
  1. **The stand-in** (`room_lifecycle_e2e_tests.rs:155-175`) puts a *completed* turn back to `active`. Its reply
     decision is already `published` (sampled: `cancelled | unit.archived | … | succeeded | published`). Nothing is
     left to publish, so it shows `cancel_room_turns`' branch for a finished run and the open-work count, and
     nothing about publication.
  2. **The held answer** in the same test belongs to the working turn, whose run the archive cancelled before the
     model answered (sampled: run `cancelled`, no decision row). No publication is attempted; the room fence is
     never asked.
  3. **`room_archive_competing_admission_and_publication_…`** releases the model answer and archives 0, 5, 10 and
     15 ms later (`:631`). A turn needs far longer than that to reach its decision, so in all four rounds the
     archive met a running run: `pub-0…3` each ended `cancelled | unit.archived`, run `cancelled`, no decision, no
     successor turn. Neither order of "publication against archive" occurred: no round published first and had its
     successor counted or cancelled, and no round archived between the run's success and its publication. The test
     prints no outcomes, so its log cannot show which side won.
  The mechanism itself is exercised by p03 for a pause (`room_pause_competing_pause_and_publication_…`, round 2 in
  its recorded outcomes: paused once the decision existed, 0 published), and `cancel_room_turns` leaves the same
  turn state, so I expect the behaviour to hold. It is unproven for the archive, and the records say otherwise.
  The admission half does reach both orders (`adm-0` cancelled before admission, `adm-1`, `adm-2` admitted then
  cancelled), again unrecorded by the test.
- **Needed:**
  1. Race the archive at milestones, as the p03 pause test does (`room_turn_e2e_tests.rs:1687-1700`): once the
     turn's decision row exists and has no message (the real third shape, no trigger bypass needed), and once the
     successor turn exists. Assert for the first: decision `failed` with the authority-revoked diagnostic, turn
     `cancelled`/`unit.archived`, no agent message, no successor. For the second: the successor ends
     `cancelled`/`unit.archived` (or the archive refused with it counted), nothing queued after `archived_at`.
  2. Print each round's outcome and record that both sides of each pair occurred, for publication and admission.
  3. Correct TASK: what the stand-in and the held answer show today, and which test asserts the fence refusal.
- **Instruction lesson:** a race test must show it reached the step it races. Record per-round outcomes and check
  both sides appear; a fixed delay shorter than the path to the contested step tests the same side every time.
- **Resolution history:** 2026-11-26 open (batch review, `09R-P04-B2-R1-N1`). 2026-11-26 **resolved** at recheck
  (`09R-P04-B2-R2-N1`, digest `727dabd7…5c58`): the publication half archives at four milestones and asserts each
  outcome; outcomes are printed. My run: rounds 0–1 decision `failed`/`authority_revoked`, turn
  `cancelled`/`unit.archived`, no successor; rounds 2–3 published, successor `cancelled`/`unit.archived`; the
  publisher logged "Final reply refused … authority_revoked" twice. Admission rounds still print nothing
  (`09R-P04-B2-R2-S1`).

## 09R-P04-B2-R1-F2 — Archive and its actor's own message take two locks in opposite orders; the record calls it a budget and the test accepts one of the two victims

- **Context:** as `09R-P04-B2-R1-F1`; coordinator's question 1.
- **Classification:** actionable, **low**; categories concurrency record, test robustness. The inversion predates
  B2 (08's archive on `lock_team`, and the inbound commit's gate-then-message order); B2's test found it and B2's record describes it wrongly.
- **Evidence:**
  - The shape. Archive: company row, then the actor's principal `FOR UPDATE`
    (`company_level_authority.rs:124-131`), then every subtree channel's gate exclusively
    (`department/archive.rs` `supersede_routing_on`). Inbound commit: the gate shared (`thread/inbound.rs:153` →
    `hold_channel_settings`), then the message insert, whose `messages_author_principal_fk` takes `KEY SHARE` on the
    author's principal. When the author is the archiving person these are two locks in opposite orders: a
    deadlock, not a slow peer. TASK records it as "the department write's 1 s lock budget … can run out".
  - Which side loses depends on who started waiting first, because the archive's `lock_timeout` (1000 ms) and the
    server's `deadlock_timeout` (1 s) are equal. I ran the shape in a throwaway database
    (`logs/b2-r1-reviewer-lock-probe.txt`): archive waiting first → archive `canceling statement due to lock
    timeout` (the failure in `logs/b2/stack-budget.txt`); inbound waiting first → inbound `deadlock detected`
    (40P01) and the archive proceeds. I did not reproduce the second on the application path.
  - The test accepts only the first. `request` unwraps every error but `Superseded`
    (`room_lifecycle_e2e_tests.rs:19-25`), so an inbound that is the victim panics the test: the flake is half
    fixed. `From<sqlx::Error>` classifies 55P03 and 57014 only (`adapters/persistence/mod.rs:172-180`), so on the
    application path that inbound surfaces as a plain database error, not a retry.
  - The acceptance also hides a real signal: any future lock conflict between archive and inbound now passes as
    long as the retried archive succeeds (`:553-563`).
  - Outcome when it happens: one side fails whole and nothing is half-written (the test asserts the unit was not
    archived). The exposure is one person archiving a unit while their own message is being admitted to one of its
    channels; desks have it too, by the same code.
- **Needed:**
  1. In the six concurrent rounds post as a second person (a room member who is not the archiving actor). No lock
     is then shared out of order, the `DatabaseTimeout` arm can go, and a timeout fails the test again.
  2. Record the inversion as what it is, with both outcomes, where it will be decided: TASK, and a coordination
     item or learning for the owner of `lock_team`/the 08 archive (p06 at the latest). Changing `lock_team` or the
     inbound error mapping is outside 04C and I do not ask for it here.
  3. If the same-person case is kept as a test, make it its own case that accepts either victim and asserts that
     nothing was stored or archived by the side that failed.
- **Instruction lesson:** when a competing test starts failing with a timeout, write down the lock each side holds
  and the lock each side waits for before accepting the timeout. A cycle is a finding even when a budget breaks it.
- **Resolution history:** 2026-11-26 open (batch review, `09R-P04-B2-R1-N1`). 2026-11-26 **resolved for B2** at recheck
  (`09R-P04-B2-R2-N1`): the concurrent rounds post as a second person, the timeout arm is gone, outcomes are
  printed (six superseded and refused in the author's run and in mine); TASK records the inversion with both
  outcomes. The inversion itself stays open and is to reach p06 through notice 09R-C005, which coordination r21 does
  not yet contain.

## 09R-P04-B2-R1-F3 — New code and planned checks with no executed evidence

- **Context:** as `09R-P04-B2-R1-F1`; coordinator's question 4 is item 1.
- **Classification:** actionable, **low**; category test evidence. Each item is correct by reading.
- **Evidence:**
  1. **`room_enqueue_turns` on an archived unit** (migration `:22257-22264`, `:22284`). No test calls it there. The
     lifecycle test's refused message stops at routing (`accepted == false`) and a successor stops at the fence, so
     neither reaches the function; both branches are backstops that only a direct call can reach, as the D1.6
     test does (`room_turn_e2e_tests.rs:1642`). The gate plan lists "archived room refuses enqueue, successor".
     The `ELSE closed_why` reads the variable's earlier value and then assigns it; I confirmed the PL/pgSQL
     semantics with a `DO` block (open discussion → `unit.archived`, stopped discussion → its own reason, live unit
     unchanged), not on the function.
  2. **Goal delete refused for a discussion goal** (`department/lifecycle.rs:289-303`, planned under
     `room_lifecycle_`). No test; no test in the tree asserts this guard's message for any arm.
  3. **Teardown with a goal-bearing discussion.** The lifecycle test's comment says "(with their goal references)"
     (`:393`), but its room has no goal above it (sampled: `has_goal = f` on every row). By the catalog it is safe:
     the company's row-level cascades to `room_threads` and `room_discussions` fire before the statement trigger
     `companies_delete_tree` deletes departments. Unexercised.
  4. **Membership retirement.** The requirement's focused checks name it under `room_lifecycle_`; B2 has no such
     case and the mapping does not say that p03's `room_membership_*` tests carry it.
  5. **"A goal viewer who is not a room member"** (gate plan). The rollup is read as the owner, who is a member
     (`room_goal_e2e_tests.rs:205-212`), and the assertion is on a structure that holds no text. Goal visibility
     does not depend on the roster (`goal_rollup.rs:41-50`), so the claim is sound; the test does not show it.
- **Needed:** a direct-call case for item 1 (inbound: refused turns `unit.archived`, no discussion; inherited with
  an open discussion: refused `unit.archived`); for 2 and 3, end `room_goal_…keeps_its_first_goal…` by asserting the
  goal's delete is refused and then deleting the company; for 4 and 5, either a case or a line in the mapping
  saying what carries it.
- **Instruction lesson:** when a planned check is dropped or carried by an older test, the mapping says so; a
  planned check missing from the mapping reads as done.
- **Resolution history:** 2026-11-26 open (batch review, `09R-P04-B2-R1-N1`). 2026-11-26 **resolved** at recheck
  (`09R-P04-B2-R2-N1`): items 1–3 have tests that I ran (direct enqueue on an archived unit, three cases; goal
  delete refused with no run recording the goal; teardown with goal-bearing discussions); item 4 declared as
  carried by p03; item 5's claim dropped in favour of `room_goal_visibility_not_from_room_roster`.

## 09R-P04-B2-R1-F4 — The branching-cycle failure is a claim orphaned at a window boundary; "load" is only what widens it

- **Context:** as `09R-P04-B2-R1-F1`; coordinator's question 3.
- **Classification:** actionable, **low**; category records (a watch item handed to p06 with the wrong cause). I
  agree it is not a B2 behaviour change.
- **Evidence:**
  - Both captured failures stall on the first queued turn after a window boundary, with one spent attempt and no
    run, an idle engine and no warning: sequence 4 after three completed (`logs/b2/room-family-1.txt`), sequence 10
    after nine (`logs/b2/branching-fail.txt`). The test ends a window as soon as three more turns completed
    (`room_turn_e2e_tests.rs:1439-1445`).
  - Shutdown drops the room pass mid-flight (`application/workflow/message_admission.rs:583-586`, `select!` on the
    token). A claim that committed keeps its lease (`ROOM_TURN_LEASE` 60 s, `application/workflow/room_turns.rs:27`),
    and the next window is 30 s (`message_ingress_tests.rs:298`), so that window cannot progress.
  - Load makes admission slower and the gap between claim and admission wider; it is not the mechanism. My three
    solo runs at load 5–6 passed in 109–111 s (`logs/b2-r1-reviewer-branching-runs.txt`).
  - `logs/b2/branching-alone.txt` keeps only result lines; its third run failed in 10.04 s, which a 30 s window
    cannot produce, and nothing explains it. The recorded tally is two passes and two failures alone.
- **Needed:** state this cause in TASK and in the p06 watch item; say that the 10 s failure is unexplained (or
  explain it). Fixing the test (end a window only once the head turn is admitted, or wait out the lease) can be
  B2 or p06, but should be assigned.
- **Instruction lesson:** a flake disposition names the stalled row and why nothing could move it; "load" is a
  condition, not a cause, and a failure whose output was not kept is not evidence of anything.
- **Resolution history:** 2026-11-26 open (batch review, `09R-P04-B2-R1-N1`). 2026-11-26 **resolved for B2** at recheck
  (`09R-P04-B2-R2-N1`): TASK states the mechanism and that the 10 s failure is unexplained; the test fix goes to p06
  in 09R-C005 (not yet issued).

## 09R-P04-B2-R1-S1 — Smaller points on B2 (non-blocking)

- **Context:** as `09R-P04-B2-R1-F1`.
- **Classification:** optional; categories repository rule, performance, test strength, copy.
- **Evidence and suggestion:**
  - **A four-element tuple of one type.** `workflow/goals.rs:52` reads the inherited goals into
    `(Option<Uuid>, Option<Uuid>, Option<Uuid>, Option<Uuid>)`, and the discussion is `.3` while the thread is `.2`,
    against the resolution order. `src/AGENTS.md` "Name your tuples" asks for a struct; B2 extended the tuple.
  - **The goal index does not serve the foreign key.** `room_discussions_goal_idx` is partial on
    `state = 'open'` (migration `:22002-22003`), so the `RESTRICT` check on every department delete and the delete
    guard's `EXISTS` scan `room_discussions`, which grows by one row per human request. 08's `threads_goal_idx` is
    partial on `goal_unit_id IS NOT NULL` only; the same predicate here would serve all three readers.
  - **The roster refusal is asserted as `is_err()`** (`room_lifecycle_e2e_tests.rs:347-361`); name the error.
  - **The button still says "Cancel open runs and archive"** (`pages/company_departments.rs:861-864`) while the
    refusal now counts discussions. The gate left UI copy unchanged; noting it for p05.
  - **`logs/b2/check-all-targets.txt` (20:05) predates the last test edit (20:23).** `clippy-2.txt` (22:52) covers
    compilation of all targets, so nothing is missing; the manifest row could cite it.
- **Resolution history:** 2026-11-26 open (batch review, `09R-P04-B2-R1-N1`). 2026-11-26 **closed** at recheck
  (`09R-P04-B2-R2-N1`): `InheritedGoals` in resolution order; the index predicate is `goal_unit_id IS NOT NULL`;
  the roster refusal asserts `UnitArchived`; the button copy goes to p05 in 09R-C005; `check --all-targets` rerun.

## 09R-P04-B2-R2-S1 — Points on the B2 corrections (non-blocking)

- **Context:** 2026-11-26; workflow `implement-opus-reviewed-2_4`; recheck `09R-P04-B2-R2` of p04 B2, base
  `a2884c8d`, digest `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58`; note `09R-P04-B2-R2-N1`;
  reviewer Fable 5.2 (`claude-fable-5-2`), effort high; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`.
- **Classification:** optional for the digest. Item 1 is a factual correction and a carry to make at acceptance;
  it changes no source file. Items 2–4 are suggestions.
- **Evidence and suggestion:**
  1. **The local-agent timeout in the 2 MiB room family is not a one-off, and TASK says it is.** TASK: "passed in
     every earlier p04 run". It failed in `logs/b2/stack-budget.txt` (B2-R1 run 1) as well as in
     `logs/b2r2/stack-budget.txt`, and it failed again in my run at this digest
     (`logs/b2-r2-reviewer-stack-budget.txt`: 281 passed, 1 failed, the same `Elapsed` at
     `local_agent_e2e_tests.rs:282`, the 15 s `ready` wait). That is three of the four stack-budget family runs
     since B2 began, against none of B1's five family logs. Alone at 2 MiB it passes in 34.6 s (same log), and
     nothing overflowed, so the stack property holds for all 281 others including every D2 test; the command
     itself has no passing run at this digest. The likeliest cause is the family's load, which B2's engine tests
     raised; I did not isolate it. Correct the sentence, and put the item in 09R-C005 for p06 with these counts:
     p06's full gate runs the whole suite at 2 MiB and will meet it.
  2. **09R-C005 does not exist yet** (coordination is still revision 21). Three things now depend on it: the
     archive/inbound lock inversion with both outcomes, the branching-cycle cause and test fix, and the
     archive-button copy for p05. Until it is issued they live only in TASK.
  3. **The superseded statements are still in TASK above the corrections**: "the held-reply test asserts the fence
     refusal" (the `09R-P04-D2-R2-S1` disposition) and "asserted by outcome (held answer not published)" (the B2
     mapping). A reader of those sections alone gets the old claim; mark them superseded.
  4. **Two small test points.** The admission rounds still record no outcome, so the log cannot show that both
     orders occurred (in my B2-R1 sampling they did). In the published branch `successors.iter().all(..)` passes on
     an empty list; a published reply that mentions the second agent always queues one, so `len() == 1` can be
     asserted.
- **Instruction lesson:** before writing "passed in every earlier run", grep the earlier logs for the test's name.
- **Resolution history:** 2026-11-26 open (recheck, `09R-P04-B2-R2-N1`).

