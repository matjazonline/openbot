# 09R-P04 agent review notes

Reviewer B notes for phase p04 (plan 09 rooms, "scopes, budgets and goal lifecycle"), workflow
`implement-opus-reviewed-2_4`. Findings: `agent-review-findings.md`. Round index: `REVIEW.md`.

## 09R-P04-D1-R1-N1 — architecture gate 09R-P04-D1 r1 (B1 = 04A + 04B)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; agent continued from p03, no agents spawned. I edited no project source; I wrote
  only the p04 review records and my own logs.
- **Decision under review:** `logs/09R-P04-D1-r1-decision-text.md`, sha256
  `18b104bc4d0473073b8b022c920eaaaab66e8b463cc96d9d9bbeec1da1a63a5b` (recomputed, matches). Scope: B1 only (04C
  has its own gate).
- **Tree:** branch `plan08_ph1`, HEAD `a2884c8d`; the snapshot with p04's exclusions is
  `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`, the p03 accepted artifact, at the start and
  again before replying. No p04 source exists.
- **Coordination:** revision 19; pin `logs/coordination-r18.md` plus the r19 registration; no notice targets p04.
  Rechecked before replying.
- **Requirements, read from the originals:** `plan/09-rooms/04-scopes-budgets-and-lifecycle.md` 04A.1–4, 04B.1–4
  and their focused checks; root `AGENTS.md`; `src/AGENTS.md` (flag parameters, one decision one place). The
  author's four `investigation-*.md` files were used as pointers and checked against the code where a finding or
  an acceptance rests on them.
- **Code read:** `token_budget.rs`, `checkpoint_models.rs`, `checkpoint_model_accounts.rs`, persistence
  `jev_runtime.rs` and `jev_authorization.rs`, application `jev_runtime.rs` (reservation sizes, failure mapping),
  `rig/execution.rs` (reservation), `rig/workflow.rs` (admission mapping), `harness/runs/state.rs` (policy),
  `agent.rs` / `agent_context.rs` (policy and history budget), `agent_history/selection.rs` and `frozen.rs`,
  `knowledge.rs` (reader facts, ceiling, destination), `agent_manifest/capture.rs` and `mod.rs`,
  `unit_resources.rs` reach checks, `local_agents/admission.rs`, `message_admission.rs` classification, application
  `room_turns.rs` settlement, the room roster/grant triggers, `room_discussions` / `room_turns` schema, the usage
  ledger and its guards, `debit_workflow_budget_receipt`, `workflow_target_departments`, channel read rule.
- **Check executed:** one measurement, read-only against a test's own database
  (`logs/d1-r1-reviewer-reservation-sizes.txt`): p03's branching-cycle e2e on the accepted tree, sampling
  `model_usage_calls` per discussion. Reserved input per call 1,769 → 20,162 bytes over sixteen turns, 25,749 on
  the next discussion's first turn; reserved output 16,384. The test passed (1 passed, 116 s). No other checks
  apply to a decision text.
- **By decision:**
  - **D1.1 no change — accepted.** A room channel takes the desk branch of `workflow_target_departments` (its
    `department_id`), so base and write unit are the room's unit. Proof is left to `room_scopes_`.
  - **D1.2 — accepted** (question a). Intersecting agent placement with the room's unit is what 04A.2 asks and
    keeps decision d for desks. Admission-only matches the existing protocol: agent-owned resources are checked at
    publication and admission today, and the binding stage checks workflow slots only. On the carrier see S2: a
    flag from the claim works; a resolved room reach is sturdier.
  - **D1.3 — accepted in substance** (question b), with F4. A room grants access through its roster only, and the
    owner is exempt at the top level, so roster persons are the readership. Human messages are stamped PUBLIC, so
    a lower ceiling cannot refuse a human trigger; an agent reply above a lowered ceiling refuses its successor
    with the existing `KnowledgeTrigger` code, which is the intended outcome. Keeping internal publication as
    read-time redaction is sound: the release check never bound for internal entries on desks either, and UI,
    attachment, notification, history and retrieval readers filter per message.
  - **D1.4, D1.5 no change — accepted,** to be shown by tests.
  - **D1.6 — not accepted as written** (question c):
    - derived use: sound. The ledger is the single source, crash and retry need nothing new, and the lookup
      root → `room_turns.run_id` → discussion holds because every turn is its own root and children copy it;
    - lock placement: sound, with S1's notes (separate statements; before the approval park);
    - lock order: safe as far as I traced, because of the company lock rather than the order stated (S1);
    - final refusal with `stop_reason`: see F2;
    - 4,096 output cap: necessary but not sufficient, see F1;
    - `local_agent.run` at dispatch only, and Jev: see F3.
  - **D1.7 — accepted.** No finding.
- **Missing model paths (question d):** none beyond those named. Model calls are the rig owner (`agent.run`,
  `ai.classify`, `decision.agent`, final-response repair), Jev, and `local_agent.run`. Embeddings are local; the
  rig text classifier is the prompt generator, outside runs. Recovery: an unsettled reservation stays charged and
  nothing settles it later, so one crashed call can end a discussion's allowance; that is the plan's conservative
  charge and I accept it.
- **Verification plan (question e):** see F5.
- **Not verified:** that run completion takes the company lock (S1); the p03 claim paths under the new discussion
  lock (no code yet); real-provider token counts (the scripted model reports 1 + 1).
- **Outcome: CHANGES REQUIRED** for decision revision r1. Actionable: `09R-P04-D1-R1-F1` (high), `-F2`, `-F3`
  (medium), `-F4`, `-F5` (low). Suggestions, non-blocking: `-S1`, `-S2`.
- **Process and instruction feedback:** the investigation files made the gate quick to check and were accurate
  where I tested them. The one thing they did not carry was a number: the size of a real reservation. A quota
  decision should come with a measured charge (F1's lesson). I also made one avoidable error in the previous
  round, running a database-backed check without the database variables; the assignment could carry the exact
  environment line for reviewer checks.

## 09R-P04-D1-R2-N1 — gate recheck 09R-P04-D1 r2

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P04-D1-R1-N1`, no agents spawned. No project source edited;
  I wrote only the p04 review records and one log.
- **Decision under review:** `logs/09R-P04-D1-r2-decision-text.md`, sha256
  `2f8f81fdf8b649bc1a46b3d26118e37b9093685d49fe0f3f379a6bc53a94a6d7` (recomputed, matches); r1 text unchanged
  (`18b104bc…3a5b`). User decision recorded in TASK: allowance 128,000.
- **Tree and coordination:** branch `plan08_ph1`, HEAD `a2884c8d`; snapshot `977fdd1f…033b` (p03 accepted) at
  the start and before replying; no p04 source. Coordination revision 19, no notice for p04; rechecked.
- **Read:** the whole r2 text against r1 (changed: D1.2 carrier, D1.3 claims, D1.6, I5, verification; D1.1, D1.4,
  D1.5, D1.7 identical). Code read for this round: the history budget and selector
  (`agent_context.rs`, both `agent_history/selection.rs`), the rig reservation check (`rig/workflow.rs:84-96`),
  `guard_room_turn` and `cancel_room_turns`, the run settle trigger. The rest is reused from r1 (no code changed).
- **Check executed:** one read-only measurement on a p03 room e2e whose agent has a tool
  (`logs/d1-r2-reviewer-tool-request-sizes.txt`): first request 2,479 bytes, 3,205 after one tool call; 3 tests
  passed.
- **Recheck by finding:**
  - **R1-F1 (high) — resolved in part.** A call bound now exists, applies to every run under a room root and is
    frozen in the preparation; the permanent refusal on long threads is gone, and 128,000 is the user's choice.
    Open: the bound's effective size is about 8 KB of prompt, tools, message, memory and history, not 24,576, and
    the "13+ full-size calls" sentence does not follow → `09R-P04-D1-R2-F1` (medium).
  - **R1-F2 (medium) — resolved in substance.** A refusal stops the discussion, settles queued turns in the same
    commit, labels the refused turn, and enqueue agrees. Four contradictions in the mechanism →
    `09R-P04-D1-R2-F2` (low).
  - **R1-F3 (medium) — resolved in decision.** Refusal from the capture closure with `room.step_unsupported`,
    for the room turn and any child capture under a room root; runtime backstops kept.
  - **R1-F4 (low) — resolved in decision.**
  - **R1-F5 (low) — resolved in decision;** leftovers in `09R-P04-D1-R2-S1`.
  - **R1-S1, R1-S2 — adopted.** The carrier's two uses are in R2-F2.
- **Broadened where a change touched an accepted part:**
  - The stop transaction adds turn updates inside `reserve_on`. It holds the company row, the run fence and the
    discussion before the turns, which is p03's order; a queued turn being admitted concurrently loses its claim,
    as with pause. No new concern.
  - The step refusal reaches `channel.call` children (D1.4, accepted as unchanged in r1). I5 now says so, and the
    reach rule is explicitly kept off the child; only the carrier's type is unclear (R2-F2).
  - The run trigger change touches p03's settle owner; see R2-F2 for the mislabel it allows.
- **Not verified:** real-provider token counts; mandatory input sizes of this product's actual agents (I measured
  scripted ones and reasoned from tool-declaration size); that run completion takes the company row (r2 makes
  the B1 trace responsible for it).
- **Outcome: CHANGES REQUIRED** for decision revision r2. Open: `09R-P04-D1-R2-F1` (medium), `09R-P04-D1-R2-F2`
  (low). Suggestion, non-blocking: `09R-P04-D1-R2-S1`. Of r1's findings, F3, F4 and F5 are closed at gate level;
  F1 and F2 continue in the two new IDs.
- **Process and instruction feedback:** r2 answered each finding under its own label, which made the recheck
  direct. The remaining high-value item is again a number: the bound was written from the constant rather than
  from the comparison the code makes. A user decision was also taken between rounds on that figure; when a gate
  finding leads to a user choice, the options put to the user should quote the reviewed arithmetic.

## 09R-P04-D1-R3-N1 — gate recheck 09R-P04-D1 r3

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the r1 and r2 notes, no agents spawned. No project source edited;
  I wrote only the p04 review records.
- **Decision under review:** `logs/09R-P04-D1-r3-decision-text.md`, sha256
  `f683958d0a722e1d035856aeebdb212b881365fea7abf47f6f53a74ee8e09163` (recomputed, matches); r1 `18b104bc…3a5b`
  and r2 `2f8f81fd…a6d7` unchanged. User decisions recorded in TASK: no room-specific per-call cap; allowance
  stays 128,000.
- **Tree and coordination:** branch `plan08_ph1`, HEAD `a2884c8d`; snapshot `977fdd1f…033b` (p03 accepted) at
  the start and before replying; no p04 source. Coordination revision 19, no notice for p04; rechecked.
- **Read:** the r3 text against r2 by diff (changed: D1.2 carrier, D1.6 call sizing, check, stop owner, backends,
  I5, affected contracts, verification, batch checks). Code read for the new trimming contract, as asked:
  `agent_history/selection.rs` (persistence, the selector), `agent_context.rs::history_budget` and
  `with_frozen_history`, `agent_memory.rs::recall_tokens` and its caller `agent_history/recall.rs:148`,
  `agent_history/preparation.rs` (the preparation transactions and `Preparation`), `agent_history/frozen.rs`
  (`restore_on`, `freeze_on`), the checkpoint identity in `agent.rs`. Also the replacement learning and TASK.
  No check was executed this round; nothing in r3 called for a new measurement.
- **Recheck by finding:**
  - **R2-F1 (medium) — resolved by user decision.** No room cap; ordinary limits; history trimmed to the smaller
    of the model limit and what the discussion has left. The misstatements are gone and the replacement learning
    is accurate about why.
  - **R2-F2 (low) — resolved in decision,** all four items.
  - **R2-S1 — adopted** in full.
- **The new trimming contract against the code:**
  - It fits the selector as claimed: the selector checks the mandatory input with an empty seed, then adds the
    newest exchanges while the budget validates and stops at the first that does not; lowering `request_limit`
    trims history and shrinks the recall share (`recall_tokens` takes a quarter of what is left after mandatory
    input and output).
  - The claim that the first call fits what was left at preparation holds: the budget counts bytes twice plus
    framing, the reservation counts them once, and both add the same output.
  - Two things do not fit, both in how the frozen value and the "nothing left" case are handled:
    `09R-P04-D1-R3-F1` (medium) and `09R-P04-D1-R3-F2` (low).
- **Broadened where a change touched accepted parts:**
  - **Stop owner.** `cancel_room_turns` on queued and active turns in the refusing commit keeps p03's lock order
    (company, run fence, discussion, turns). The active turn goes `cancelling` and ends `cancelled` by the
    existing run trigger; its publication is refused by the p03 fence; the deferred close is guarded by `open`
    and does nothing to an `exhausted` discussion; `closed_at` satisfies the table's check. p03's readers of the
    discussion state (claim, `claim_holds_on`, sweep, pause, close) all test `open`, so the new state needs no
    change in them. Sound.
  - **Jev supported.** Consistent with "no room cap": it fits while its body plus 65,536 is left, and a refusal
    stops the discussion like any other. R1-F3's admission refusal now covers `local_agent.run` only, which is
    the backend that cannot be accounted. Sound.
  - **Enqueue without a token pre-check.** At most one successor is admitted to find the allowance spent, and its
    refusal cancels the rest. Acceptable.
  - **Carrier.** `RoomCapture::UnderRoot` gets the step refusal only; D1.4 is intact.
- **Not verified:** which locks the preparation and recall-plan transactions hold (it matters only if r4 keeps a
  stop at preparation); real-provider token counts.
- **Outcome: CHANGES REQUIRED** for decision revision r3. Open: `09R-P04-D1-R3-F1` (medium),
  `09R-P04-D1-R3-F2` (low). Suggestion, non-blocking: `09R-P04-D1-R3-S1`. Everything from r1 and r2 is closed at
  gate level.
- **Process and instruction feedback:** the user's question ("why do we need a max per room") removed a
  constraint both author and reviewer had taken as given; the r2 round argued about the size of a cap that was
  not needed. When a finding is about a number, the round should first ask whether the constraint the number
  serves is required. The remaining issues are small and local to one paragraph of D1.6.

## 09R-P04-D1-R4-N1 — gate recheck 09R-P04-D1 r4

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the r1–r3 notes, no agents spawned. No project source edited; I
  wrote only the p04 review records.
- **Decision under review:** `logs/09R-P04-D1-r4-decision-text.md`, sha256
  `f6810a7ff5d38f9cd32ff11acb6dcf782a65caf3ec57e18284b7dba4c8c12a50` (recomputed, matches); r1 `18b104bc…3a5b`,
  r2 `2f8f81fd…a6d7`, r3 `f683958d…9163` unchanged.
- **Tree and coordination:** branch `plan08_ph1`, HEAD `a2884c8d`; snapshot `977fdd1f…033b` (p03 accepted) at
  the start and before replying; no p04 source. Coordination revision 19, no notice for p04; rechecked.
- **Read:** the r4 text against r3 by full diff. Changed: the header, D1.6 "Call sizing" (rewritten as four
  bullets), the enqueue fallback reason, a paragraph on D1.7, three verification clauses. Everything else is
  byte-identical to r3. I also reread the unchanged D1.6 bullets for statements the change made stale (one found,
  S1). Code reused from the r3 round: the selector, `history_budget`, `with_frozen_history`, `recall_tokens` and
  its caller, `restore_on` / `freeze_on`, the preparation transactions. No check executed.
- **Recheck by finding:**
  - **R3-F1 (medium) — resolved in decision.** With the floor the budget validates for an empty seed whenever the
    mandatory input fits the model limit, so none of the three budget sites can fail for the allowance. Trimming
    works through the existing selector, and a remainder below the floor leaves recall with zero tokens, which
    the existing minimum skips. The reservation check is the only stop site, with the locks and the outcome r3
    already specified.
  - **R3-F2 (low) — resolved in decision.** One read before the recall plan, persisted with the frozen
    preparation, overlaid by `restore_on` before the comparison, absent from steps without history.
  - **R3-S1 — adopted.**
- **Whole-decision view at r4:** D1.1, D1.4, D1.5 unchanged since r1 and accepted. D1.2 (intersection, `RoomCapture`
  enum), D1.3 (roster union, corrected claims), D1.6 (derived use, 128,000 by user decision, no room cap, history
  trimmed with a floor, single stop site through the shared owner, `exhausted`, Jev checked like rig,
  `local_agent.run` refused at admission, lock reasoning on the company row with a required trace), D1.7 and the
  verification plan are consistent with each other and with the code I read. Deviation from the plan's proposed
  default (32,000 → 128,000) is recorded as a user decision in TASK and in the learning.
- **Carried to B1's review (not gate issues):** the lock trace D1.6 promises, including whether run completion
  takes the company row; that the two-reserver race is a real race or a declared stand-in; real request sizes
  under trimming; the items in `09R-P04-D1-R4-S1`.
- **Outcome: PASS** for decision revision r4 (sha256
  `f6810a7ff5d38f9cd32ff11acb6dcf782a65caf3ec57e18284b7dba4c8c12a50`). No open actionable finding from r1–r4.
  Suggestion, non-blocking: `09R-P04-D1-R4-S1`.
- **Process and instruction feedback:** four rounds for one gate, three of them on D1.6. Rounds 2 and 3 each
  fixed the previous finding and introduced a smaller one in the replacement mechanism. A fix that replaces a
  mechanism rather than adjusting it deserves the same code check as a first decision before it is sent; r4,
  which adopted a formula already checked against the code, passed at once.

## 09R-P04-B1-R1-N1 — batch review of p04 B1 (04A + 04B)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the gate notes, no agents spawned. No project source edited; I wrote
  only the p04 review records and the `b1-r1-reviewer-*` logs.
- **Artifact:** branch `plan08_ph1`, HEAD `a2884c8d`, snapshot digest
  `ca7bcc2ce9853d11e78b2e163ba65f415ec8cfbc55700def541c7065d465adc1` with the recorded exclusions, confirmed at the
  start, midway and before replying. Review base: p03 accepted `977fdd1f…033b`. There is no git baseline for the p04
  delta (p01–p04 are uncommitted), so I read the delta by its new identifiers and by file modification time.
- **Coordination:** revision 20, identical to the pin `logs/coordination-r20.md` (sha256 `a6971f61…2004`) at the
  start and before replying.
- **Inputs:** `plan/09-rooms/04-scopes-budgets-and-lifecycle.md` 04A and 04B with their focused checks;
  `logs/09R-P04-D1-r4-decision-text.md`; `plan/09-rooms/README.md`; `AGENTS.md`, `src/AGENTS.md`; the author's B1
  implementation record, verification mapping, gaps G1–G7 and checks in `TASK.md`; `logs/b1/*.txt` and the manifest
  `logs/09R-P04-B1-R1.evidence.json` (validates; 6 PASS, 4 FAIL as described).
- **Code read (inspected, not executed):** migration: `agent_history_preparation_valid` (`:15094-15118`),
  `room_enqueue_turns` (`:22204-22322`), `cancel_room_turns`, the three settle/close triggers, the three new
  functions, the `exhausted` state and the usage index. Rust: `token_budget.rs` (`discussion_on`,
  `room_tokens_left_on`), `checkpoint_models.rs::reserve_on`, persistence and application `jev_runtime.rs`,
  `rig/workflow.rs` mappings, `agent_history/{preparation,frozen}.rs`, `agent_context.rs::history_budget`,
  `agent.rs::with_room_tokens_left`, `agent_memory.rs`, `agent_manifest/{mod,capture}.rs`, `unit_resources.rs`
  (`ReachFrom`), `children.rs:328-335`, `knowledge.rs::thread_readers_on`, `local_agents/admission.rs`,
  `room_turns.rs::room_discussions`, `use_cases/channel.rs::room_discussions`, the `RoomStepUnsupported` mappings
  (classification, inbound worker, destination refusal, HTTP), and every new test body.
- **Checks executed (all on the frozen tree, scratch databases, sequential):**
  - `room_budget_ room_scopes_ room_resources_ room_audience_ message_admission_classifies`: 10 passed
    (`logs/b1-r1-reviewer-focused-run.txt`); the competing-reservers test five more times, 5/5.
  - The author's regression command (11 families): 997 passed, 1 failed, 7 ignored
    (`logs/b1-r1-reviewer-regression-final-tree.txt`). The failure is
    `doop_agent_current_preparation_reaches_ready_before_model_io` (`9` vs `7`), recorded as unrelated since p01.
  - `SQLX_OFFLINE=true cargo +1.95.0 check --locked --offline --all-targets`: finished, no warnings
    (`logs/b1-r1-reviewer-check-all-targets.txt`).
  - Read-only sampling of three engine tests' own databases while they ran
    (`logs/b1-r1-reviewer-request-sizes.txt`).
  - Not rerun by me: fmt, clippy, sqlx prepare, migration, stack budget. Their logs postdate the last source write
    (10:36:24) and I inspected them; clippy's 10 lint sites are in the 9 files p03 recorded, none touched by p04.
- **The implementation note (two reads of `room_tokens_left`):** accepted. A later, lower read at the freeze can only
  shorten history, because the floor is computed from the mandatory input including the recall pack and
  `with_memory` does not recheck the pack size. The overlay in `restore_on` is as r4 specified. Detail and the
  record change in `09R-P04-B1-R1-S1`.
- **The three carried items:**
  - *Lock trace.* Run completion does take the company row: `complete_on` calls `accounts::prelock_on`
    (`completion.rs:138`), which locks it at `completion_accounts.rs:110` before the run row. So do lease operations
    that retire work (`lease.rs:300`), operator cancel (`controls.rs:85`), maintenance (`maintenance.rs:13`) and
    guard failure (`guard_failure.rs:58`). The reservation takes it in `prepare_on` (rig) and
    `authorize_company` (Jev) before the fence, the root usage row and then `discussion_on`, which locks the
    discussion with `FOR NO KEY UPDATE` and sums in a second statement (`token_budget.rs:341-356`); both callers
    commit the stop (`End::Commit`). The order company → run → usage → discussion → turns adds no edge against the
    sweep or the pause, which also start at the company row. Not traced to their company lock: the failing writes in
    `wait_commit.rs:454,561` and `decision_tokens.rs:153-160`. A cycle there would be reported by Postgres as a
    deadlock and abort one transaction; it is the same exposure the p03 sweep already has.
  - *Two-reserver race.* A declared stand-in, as the gate allows. It runs the production `discussion_on` on two
    connections and proves the wait on the discussion row, one reservation written and the stop. It does not run
    two live model steps, where the second reserver would wait earlier (company row, root usage row). Its last
    block does not prove what its comment says (`09R-P04-B1-R1-F1` item 5).
  - *Request sizes under trimming.* Measured. The floor branch: `left=7999` gives `request_limit 24200` with an empty
    seed, and the call is refused at reservation with `agent.room_token_limit`. The `LEAST` branch: `request_limit`
    equals the remainder on all 16 turns of the cycle. In no run does the remainder shorten a history
    (`09R-P04-B1-R1-F1` item 4).
- **Coverage by criterion (PASS = executed and asserted; NOT EXERCISED = no executed evidence):**
  - 04A.1 scopes: PASS on scope rows (stand-in for a memory write and a search, declared). 04A.2 / D1.2: PASS for a
    sibling skill and a move into reach; NOT EXERCISED for a move out of reach, model and tool connections refused
    from the room unit. 04A.3 / D1.3: PASS for the ceiling at admission; NOT EXERCISED for addition and removal
    after preparation, files, and all competing races. 04A.4 / D1.4: NOT EXERCISED (code unchanged).
  - 04B.1: PASS for `unit_id` with an unplaced agent; NOT EXERCISED with the agent placed elsewhere, goal
    attribution, ancestor caps. 04B.2 / D1.6: PASS for the rig stop before the provider, turn and discussion
    outcomes, a fresh discussion afterwards, the budget arithmetic, the allowance constant agreement; NOT EXERCISED
    for Jev, classify and decide steps, nested children, trimming on the engine, second-entry restore, the stop
    against sweep and pause, crash and retry on the real path, run codes. 04B.3: PASS for the closure refusal of
    `local_agent.run` through a test seam and for its classification; NOT EXERCISED for the dispatch backstop and
    enqueue onto a non-open discussion. 04B.4 / D1.7: PASS for the persistence read; NOT EXERCISED for the use
    case's authorization.
- **Not verified:** the items above marked NOT EXERCISED; the two lock paths named under the lock trace; whether a
  step's second model call re-enters `restore_on` in the tool-call test I sampled; `desk_listing_on` for desks a
  room root would refuse.
- **Outcome: CHANGES REQUIRED** for digest `ca7bcc2c…adc1`. Actionable: `09R-P04-B1-R1-F1` (medium). Optional:
  `09R-P04-B1-R1-S1`. No code defect found; the implementation matches gate r4 where I could read or run it.
- **Process and instruction feedback:** the author's gap list was honest about six gaps but was not built from the
  gate's verification plan, so five promised checks appear in neither the tests nor the list. The timing of
  `regression-2.txt` against the last source write was visible only from file times; a manifest entry should carry
  the time of the newest source file it covers. My first sampler was still polling when the next test started and
  wrote samples for it under the wrong prefix; I rebuilt the log from the per-database files and it now cites the
  right ones. One `trail callers` call refreshed the git-ignored `.trail/cache`; the digest is unchanged.

## 09R-P04-B1-R2-N1 — recheck of p04 B1 after the R1 corrections

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P04-B1-R1-N1`, no agents spawned. No project source edited; I
  wrote only the p04 review records and the `b1-r2-reviewer-*` logs.
- **Artifact:** branch `plan08_ph1`, HEAD `a2884c8d`, snapshot digest
  `6543a6214045b10d756d3656c6eae0414af6768e0fb163ec0706f187cb81c265` with the recorded exclusions, confirmed at the
  start and before replying. Previous artifact `ca7bcc2c…adc1`.
- **Coordination:** revision 20, identical to the pin (sha256 `a6971f61…2004`) at the start and before replying.
- **Inputs:** TASK "B1-R1 corrections (round 2)" and "B1-R2 checks and freeze"; `HANDOFF.md`; manifest
  `logs/09R-P04-B1-R2.evidence.json` (every file hash recomputed and matching; 8 PASS, 3 FAIL as explained);
  `logs/b1r2/*.txt`; gate text `logs/09R-P04-D1-r4-decision-text.md` (sha256 `f6810a7f…2a50`, unchanged); the
  learning `.trail/learnings/2026-11-26-a-reply-into-a-room-thread-mac02.md`.
- **Delta read:** by modification time since the R1 freeze. Production: `token_budget.rs`, `checkpoint_models.rs`,
  persistence `jev_runtime.rs` (13:22), `knowledge_message.sql` (14:20, full diff against HEAD), `room_turns.rs`
  (`expire_discussion_on` made `pub(super)`), the mapping test in `rig/workflow.rs`. Tests: all of
  `room_audience_e2e_tests.rs`, `room_budget_race_e2e_tests.rs`, `room_budget_steps_e2e_tests.rs`,
  `room_budget_history_e2e_tests.rs`; the changed parts of `room_budget_e2e_tests.rs` and `room_turn_e2e_tests.rs`
  (G5 matrix, `reopened` fixture); the cipher change in `message_ingress_tests.rs:105-111`. Supporting code read
  for item 1: `message.rs:562-640` (`reply_target_on`), `knowledge_release.rs:60-150`,
  `channel_reply_completion.rs` header. The migration is unchanged.
- **Item 1 — the D1.3 correction does not reopen the gate.** r4 decided that publication into a room is not a
  release and that readers are protected at read time, and rejected a live-audience release check for room entries.
  That is what the code now does. What was false in r4 is one description of existing code ("kept as today",
  citing the internal branch): room messages are `external_conversation` and room runs carry `deliver`, so the
  reply never reached that branch. I passed that sentence at r1–r4 having checked that the branch exists, not that
  a room reply reaches it. The fix is in the one owner and is narrow: the diff adds `in_room` (source association
  on a `kind='room'` channel) to the internal receiver and removes the same rows from `email` and `thread`; for a
  reply outside a room all three predicates are unchanged, and a reply with no source still yields no receiver. It
  mirrors the route owner, which already sends every room reply as `ReplyInternal`
  (`message.rs:595-612`), so route and release can no longer disagree. Before the fix the error was a refusal, not
  a leak. The rejected alternative (`in_app_only` admission) and its reason are recorded. Protection after the fix
  is asserted on the engine: stamp 5, restricted body and attachments for the L2 member, no viewable notice, the
  over-level entry absent from the next turn's request.
- **Item 2 — `Stopped`.** A discussion that is not open and was not stopped by the allowance gives `Stopped`; rig
  rolls back with `OwnershipLost` (retryable `agent.interrupted`), Jev returns the same error (`jev.storage`,
  retryable, as its other ownership losses). I checked that a retry cannot spin: in each such state the run's turn
  is already `cancelling` or `cancelled` and the worker pass cancels the run; a normally `closed` discussion has no
  live run, because the terminal completion writer is the only producer of reply decisions. `Refused` still commits
  the stop. The verdict is asserted in both race tests; the two caller arms are read, not run.
- **Item 3 — fixture cipher.** `Deployment` now always seals credentials. The author's run over Deployment users is
  970 passed with the known unrelated failure and one failure of
  `agent_history_e2e_process_crash_before_successor_wakeup…`, a subprocess test that does not use `Deployment` and
  whose files p04 does not touch; it passed in my run and 3/3 alone.
- **Item 4 — stand-ins.** The race tests run the production check against the production sweep and pause on two
  connections with one side's transaction held, in both orders, and show the wait on the company row and one
  terminal state. On a reopened discussion the turn is already completed, so neither side cancels a turn or a run
  there; the turn reason under the stop is covered by the engine tests instead. The "crash" is an unsettled row
  written by the test; it proves the arithmetic of the derived use, not the engine's recovery path. Run codes:
  observed, not strictly asserted (`09R-P04-B1-R2-S1`).
- **Checks executed (frozen tree, scratch databases, sequential):**
  - `room_audience_ room_budget_ room_resources_ room_scopes_ room_discussion_limits_successors --nocapture`:
    27 passed (`logs/b1-r2-reviewer-focused-run.txt`). Printed: `jev.room_token_limit`, `agent.room_token_limit`,
    race outcomes `[(0, 1, 1), (1, 1, 0), (2, 1, 0), (3, 1, 0)]`.
  - `release channel_reply audience agent_history_e2e_process_crash_before_successor_wakeup`: 381 passed, 0 failed
    (`logs/b1-r2-reviewer-release-run.txt`).
  - Not rerun: the full `room_` family, the two broad regressions, stack budget, fmt, clippy, sqlx prepare,
    `check --all-targets`. I inspected their logs; each postdates the last production write (14:27), and the
    `room_` family and stack budget postdate the last test write (18:11) or are covered by `changed-tests.txt`.
- **Recheck by finding:** `09R-P04-B1-R1-F1` resolved, item by item in its resolution history; dispositions for
  D1.4, G4, G5, G6, G7 accepted. `09R-P04-B1-R1-S1` adopted.
- **Not verified:** the two caller arms for `Stopped` by execution; an HTTP or MCP tool connection refused from the
  room unit; unit cap enforcement under a room turn; a level change racing a reply; the removed-poster case; the
  dispatch backstop; the inspection use case's authorization (carried to p05).
- **Outcome: PASS** for digest `6543a6214045b10d756d3656c6eae0414af6768e0fb163ec0706f187cb81c265`. No open
  actionable finding. Optional: `09R-P04-B1-R2-S1`. Condition outside the digest: the p05 notice named in TASK and
  HANDOFF has to exist when B1 is accepted.
- **Process and instruction feedback:** the false premise in D1.3 survived four gate rounds because both sides
  checked a cited branch instead of tracing the new subject to it; a "no change needed" claim in a decision should
  name the test or trace that reaches the branch with the new input. p03's room tests all ran at content level 0,
  which is why a reply above public was never tried; the new control test closes that. Writing tests from the
  gate's verification plan line by line, as this round did, found a real defect that review by reading had missed.

## 09R-P04-D2-R1-N1 — architecture gate 09R-P04-D2 r1 (B2 = 04C goals, archive and deletion)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the B1 notes, no agents spawned. No project source edited; I wrote
  only the p04 review records. No check was executed; this round is reading and tracing.
- **Decision under review:** `logs/09R-P04-D2-r1-decision-text.md`, sha256
  `38bd7a21ff514631053f721d3c5d2fddaca45cdf834c0a7483bec4a90d168432` (recomputed, matches).
- **Tree and coordination:** branch `plan08_ph1`, HEAD `a2884c8d`. Snapshot `6543a621…c265` (B1 accepted) at the
  start. **Before replying it was `e5b26f141346b59c13eafaaeaded4827f468d16f1eac8bf3de28161efbc311d6`:** two test
  files were written at 19:04:53 while I was reading, `room_audience_e2e_tests.rs` and
  `room_budget_steps_e2e_tests.rs` (stamp assertion, named structs, rewritten comments — the `09R-P04-B1-R2-S1`
  dispositions TASK schedules for B2). No production file, migration or the decision text changed (nothing else
  under `src/` or `migrations/` is newer than 18:40; decision sha256 identical at both checks), so every trace in
  this note is against unchanged code and the conclusions stand. The request said no code had changed since B1;
  that is no longer true of the tree, and I report it rather than treat `6543a621…c265` as the current base.
  Coordination revision 21, identical to the pin
  `logs/coordination-r21.md` (sha256 `1e2432ba…959b`); 09R-C004 r1 is active for p05, nothing targets p04.
- **Inputs:** `plan/09-rooms/04-scopes-budgets-and-lifecycle.md` batch 04C and its focused checks; README rows on
  goals; `AGENTS.md`; TASK "Gate 09R-P04-D2"; `logs/investigation-goals-archive.md`.
- **Code read:** `application/workflow/goals.rs`; persistence `workflow/goals.rs`; `admission_write.rs:1-50`;
  `department/archive.rs` whole; `department/lifecycle.rs:270-305`; `company_level_authority.rs::lock_team`;
  `workflow/channel_reply_publish.rs:60-170`, `channel_reply_publish_authority.rs:1-80`,
  `action_account_hints.rs:383-525`, `authority.rs:72-102`; `workflow/room_reply.rs:150-313`;
  `workflow/room_turns.rs:296-420`, `:488-520`; `workflow/controls.rs:195-290`; `thread/inbound.rs:100-285`;
  migration: goal guards (`:21768-21812`), `room_threads`/`room_discussions`/`room_turns`, `cancel_room_turns`,
  `room_member_left_agent_work`, `room_turn_candidates`, `room_enqueue_turns`, the settle and close triggers.
- **The five challenges:**
  - **(a) Pending turns imply an open discussion or an unfinished run — holds.** `queued`: every writer that makes a
    discussion non-open cancels its queued turns in the same transaction (sweep, token stop, pause by thread,
    initiator removal), the close trigger requires no queued, active or cancelling turn, and an inherited enqueue
    locks the discussion and refuses a non-open one. I checked the one interleaving that could break it, a close
    racing an inherited enqueue under READ COMMITTED: an inherited enqueue only runs while its own publishing turn
    is committed `active`, so the close's snapshot always sees an open turn. `active`: every stop turns it into
    `cancelling` or `cancelled`. `cancelling`: set only while the run is live, under the company row, and the run's
    terminal write finishes it; the run is a root on the room's channel, so item 1 counts it. D2.2 needs no turn
    count.
  - **(b) Lock order — holds.** Archive: company row (`lock_team`) → subtree units `FOR UPDATE` → every subtree
    channel gate exclusive with a revision bump (`archive.rs:206`) → the open-work read as its own statement
    (`:207`). Turn admission, pause (`room_turns.rs:347`), the sweep (`:255`) and the token refusal take the company
    row; so does publication, through `lock_run_on` (trace in `09R-P04-D2-R1-F2`). The inbound commit takes the
    channel gate shared and rechecks the revision in a statement of its own before it enqueues in the same
    transaction (`inbound.rs:153`, `:192`, `:252-285`). The plain unit read in `room_enqueue_turns` is exact for
    the successor caller and a backstop for the inbound caller, which cannot reach it on stale routing; plpgsql
    takes a new snapshot per statement, so it reads after whatever it waited for. It must stay a plain read:
    archive locks units before gates.
  - **(c) Fall-through — acceptable.** A room turn's association is always the room desk, so the chain is the
    room's unit and its ancestors; neither the mention (which picks the agent) nor model output enters
    `GoalOrigin`. A discussion goal can stop being live only by a kind change, since an archive is refused or
    cancels the discussion; the insert guard would refuse recording it anyway. Wording points in S1.
  - **(d) Cancel order — finding F1.** The recheck itself is sound: after the runs, turns and discussions are
    ended nothing of items 1–3 remains, and what cannot be cancelled (more than 64 runs, a native call, anything
    elsewhere) is refused before any write.
  - **(e) Competing tests — finding F2.**
- **Also checked:** the two-trigger design sets the column once, to a live goal, and never back to NULL
  (`guard_goal_unit_fixed` compares with `IS DISTINCT FROM`); the freeze cannot race, by the company row and the
  one slot per thread; company teardown removes discussions with their threads before the unit tree, the same
  dependence on order 08 has for runs and threads, and the plan tests it; restore touches neither turns nor
  `room_threads`; refusing pause and resume on an archived unit is what keeps the pause state through a restore.
- **Not verified:** that a move of a unit under an archived parent is refused (D2.5 assumes no live room can end
  up below an archived unit); retention deleting a run while its discussion row remains.
- **Outcome: CHANGES REQUIRED** for decision r1 (sha256 `38bd7a21…8432`). Actionable: `09R-P04-D2-R1-F1` (low),
  `09R-P04-D2-R1-F2` (low). Optional: `09R-P04-D2-R1-S1`. D2.1, D2.2, D2.4, D2.5 and D2.6 are accepted as written,
  subject to the wording in S1.
- **Process and instruction feedback:** the decision's central lock claim was right while its own investigation
  said the opposite; an investigation line that a later trace overturns should be struck when the decision is
  written. The D1.3 lesson applied here: I traced each "already takes the company row" claim to the statement that
  takes it instead of accepting the citation.

## 09R-P04-D2-R2-N1 — gate recheck 09R-P04-D2 r2 (B2 = 04C goals, archive and deletion)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P04-D2-R1-N1`, no agents spawned. No project source edited; I
  wrote only the p04 review records. No check was executed; this round is reading and tracing.
- **Decision under review:** `logs/09R-P04-D2-r2-decision-text.md`, sha256
  `eb2649dfa7889c5c3b7225e922e876d177f82cd6ef871196847e57c122a3e4ab` (recomputed, matches). r1 is unchanged beside
  it (`38bd7a21…8432`); I read r2 whole and compared it with r1.
- **Tree and coordination:** branch `plan08_ph1`, HEAD `a2884c8d`, snapshot
  `e5b26f141346b59c13eafaaeaded4827f468d16f1eac8bf3de28161efbc311d6` at the start and before replying (the value
  reported at R1; the two test files written at 19:04:53 are still the only files under `src/` or `migrations/`
  newer than 18:40). TASK records them as the `09R-P04-B1-R2-S1` dispositions, to be reviewed with the B2 batch; I
  did not review them here, as asked. Coordination revision 21, identical to the pin (sha256 `1e2432ba…959b`).
- **Inputs:** requirements 04C items 1–3 and focused checks; TASK "Gate 09R-P04-D2" r2 entry; my R1 findings.
- **Code read this round (inspected, not executed):** migration `guard_goal_unit_insert`/`guard_goal_unit_fixed`
  (`:21785-21815`), `room_discussions`/`room_turns` (`:21976-22040`), `cancel_room_turns` (`:22121-22133`),
  `room_member_left_agent_work` (`:22137-22163`), the settle and close triggers (`:22326-22385`);
  `workflow/channel_reply_publish.rs:60-205`; `channel_reply_publish_authority.rs:1-103, 159-171`;
  `channel_reply_publication.rs:121-141`; `workflow/room_reply.rs:150-243`; `workflow/message_writer.rs:112-163`;
  `channel_reply_completion.rs:88-116`; `workflow/room_turns.rs:250-290, 340-420`; `department/archive.rs:1-262`;
  `department/lifecycle.rs:215-225`; `room.rs:225-300`; every `takes_traffic` and every `archived` reference in
  production code under `src/adapters/persistence/workflow` and `src/application/use_cases/thread/ingest`.
- **By finding:**
  - **`09R-P04-D2-R1-F1` — resolved.** D2.3 marks turns first. I checked each shape against the functions it
    names. `queued` → `cancelled`/`unit.archived` (`cancel_room_turns`, first statement). `active` with a live run →
    `cancelling`/`unit.archived` (second statement's CASE); the run cancel then fires `settle_room_turn_from_run`,
    whose first statement moves `cancelling` → `cancelled` and sets no reason, so the reason is kept. `active` with a
    succeeded run → `cancelled`/`unit.archived` (the CASE's ELSE). An `active` turn with any other terminal run does
    not exist (the run and decision triggers settle it in the writer's transaction), so the three shapes are
    complete; a turn already `cancelling` for another reason is not touched and keeps that reason. Cancellability
    (`native`, the 64 limit, `elsewhere`) is still decided before any mutation and every refusal is an `Err`, so a
    refused archive leaves no turn marked. Room turn runs are roots on the room channel, so `CANCEL_SET` reaches
    them.
  - **Pending reply decision — outcome right, stated mechanism wrong (`09R-P04-D2-R2-S1` item 1).** After the
    archive, the publication does end `failed`, writes no message and queues no successor, but through the room
    fence, not through an archived-unit check: `fence_on` requires the turn `active` with this run
    (`room_reply.rs:229-243`), returns `RoomFence::Refused`, and `publish_final_reply` settles
    `Terminal(AuthorityRevoked)` (`channel_reply_publish.rs:122-124`, `channel_reply_publication.rs:126-131`). No
    step of reply publication reads the unit's archived state: `takes_traffic` is consulted only by inbound routing
    (`ingest/relay.rs:193`, `ingest/routing.rs:862, 1077`), and no production file on the publication path mentions
    `archived`. So "refused as an archived desk's is (routing/`takes_traffic`)" describes code that does not exist;
    an 08 desk's finished reply is not refused by an archive at all. The decision needs nothing new built, which is
    why this does not block.
  - **Lock order (new in r2) — holds.** Archive now takes turn rows, then discussions, then runs; pause and the
    sweep lock the runs first (`room_turns.rs:361`, `:260`). I re-walked the writers that take a run and then a
    turn or discussion: completion, lease operations, guard failure, operator cancel, maintenance, pause, sweep and
    reply publication all hold the company row first (traced at R1). Writers without the company row take only one
    side: a turn claim touches the turn alone; the inbound commit touches `room_threads`, discussion and turns but
    is behind the channel gate the archive holds exclusively; roster removal holds the company lock
    (`room.rs:233`) and its trigger locks turns and discussions, never runs. `cancel_room_turns` reads the run
    state without locking the run, which is stable for the same reason. Turn-then-discussion is also pause's order
    (`room_turns.rs:402-412`).
  - **`09R-P04-D2-R1-F2` — resolved.** (1) The publication trace is in D2.2 and matches what I traced at R1. (2)
    Stopper pairs are planned; "the archive commits either way" is right for both (pause cancels its runs in its
    own transaction; after the archive pause is refused by D2.4 and the sweep finds nothing open). (3) The inbound
    pair names `ThreadUseCases::ingest_canonical` (`ingest/canonical.rs:19`), both orders, plus an invariant loop.
    (4) Batch checks listed. All four are plan statements; the tests themselves are for the batch review.
  - **`09R-P04-D2-R1-S1` — dispositions accepted.** Copy, insert guard, delete guard and stop-path wording adopted.
    The insert guard returns before any lock when the goal is NULL (`:21788-21790`), so the inbound insert still
    takes no unit lock. Freezing "none" declined: the requirement forbids the model and the mention payload from
    choosing a goal, and this case needs an administrator's tree change, as an 08 child's does. The 15-minute block
    is accepted as 08's shape. Both "not verified" items are answered and I checked the first
    (`lifecycle.rs:220-224`).
- **Not verified:** how the tests will hold the archive open "after its gates"; whether `ingest_canonical` itself
  re-routes after `Superseded` or the test must call it again; the wording of the delete-guard message. These are
  batch-review items.
- **Outcome:** **PASS** for decision r2 (`eb2649df…e4ab`), with `09R-P04-D2-R2-S1` (non-blocking; item 1 is a
  factual correction to carry into TASK and the test, items 2–3 are suggestions).
- **Process feedback:** the one wrong statement in r2 is again a description of existing code written from memory
  (as the D1.3 audience sentence was). A decision that says "X is refused as Y is" should cite the line that
  refuses Y; I asked for the trace at R1 for the lock claim and it would have caught this one too.

## 09R-P04-B2-R1-N1 — batch review of p04 B2 (04C goals, archive and deletion) and the B1-R2-S1 dispositions

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as the gate notes, no agents spawned. No project file edited; I wrote the
  p04 review records and reviewer logs under `logs/`.
- **Artifact:** branch `plan08_ph1`, base and HEAD `a2884c8d` (nothing committed), digest
  `f782d9282469ac3c67509d679ae4fb7ee46f987139a7607ac28e11eac5bf4312` at the start and before replying. Review base:
  the B1 artifact `6543a621…c265`. `git diff` gives B2's whole change for the files B1 had not touched (`archive.rs`,
  `lifecycle.rs`, `admission_write.rs`, both `goals.rs`, `goals_tests.rs`); for the migration, `room_turns.rs`,
  `app_error.rs` and the shared test files I read the B2 parts named in TASK.
- **Coordination:** revision 21, identical to the pin (sha256 `1e2432ba…959b`). Gate decision r2
  `eb2649df…e4ab` unchanged.
- **Inputs:** requirement 04C and its focused checks; decision r2 and the TASK dispositions of `09R-P04-D2-R2-S1`;
  TASK "B2 implementation", "record", "verification mapping", "checks", "freeze"; manifest
  `logs/09R-P04-B2-R1.evidence.json`; `logs/b2/`.
- **Executed (sequential, scratch databases `openbot_p09p01_mac02{,_test}`, load average 5–6):**
  - `room_goal_ room_lifecycle_ room_archive_competing_ goal_of_` → 22 passed, 0 failed
    (`logs/b2-r1-reviewer-focused-run.txt`), with a sampler reading each test's database every 0.3 s
    (`logs/b2-r1-reviewer-race-end-states.txt`).
  - `room_discussion_limits_a_branching_cycle` alone, three times → 3 passed, 109–111 s
    (`logs/b2-r1-reviewer-branching-runs.txt`).
  - `room_audience_ room_budget_` → 24 passed (`logs/b2-r1-reviewer-s1-run.txt`).
  - A two-session lock probe in a throwaway database, dropped afterwards (`logs/b2-r1-reviewer-lock-probe.txt`);
    a `DO` block for the `SELECT … ELSE closed_why … INTO closed_why` semantics; catalog reads of the scratch test
    database for the company-delete cascade order and the references to `principals` and `departments`.
  - Not run by me: fmt, check, clippy, sqlx prepare, the stack budget, the 08 regression families. I read their
    logs and compared times with the files: every B2 source file is older than `stack-budget-2.txt` (20:39, 280
    passed at 2048 KiB), `regress-dept-admission.txt` (21:16), `fmt-2.txt` and `clippy-2.txt` (22:51–22:52).
- **Inspected:** the code listed in TASK "B2 freeze", whole or at the B2 parts; `company_level_authority.rs`
  (`start`, `lock_team`); `channel_gate.rs`; `thread/inbound.rs:140-250`, `inbound_target.rs:60-116`;
  `application/workflow/room_turns.rs:170-230` and `message_admission.rs:560-600`; `message_ingress_tests.rs`
  `run_until`; the p03 pause race for its milestone technique and recorded outcomes.
- **The five questions:**
  1. **Archive against the owner's own message.** Not a budget running out against a slow peer: two locks in
     opposite orders (actor's principal then gate; gate then the author's principal key), broken by whichever
     timer fires first. The probe shows both victims; the test accepts one. Pre-B2 in origin, acceptable in
     outcome, wrong in the record, and the acceptance hides future conflicts → `09R-P04-B2-R1-F2`.
  2. **The unpublished-reply stand-in.** Bypassing triggers for one statement is a practice the suite already has
     and it is declared. But the turn it rewinds has a `published` decision, so it proves the turn's end state and
     the count, not the publication outcome; and no other B2 test reaches a publication after an archive →
     `09R-P04-B2-R1-F1`.
  3. **The branching-cycle flake.** Not a B2 change; I agree. The cause is a turn claim orphaned when a test window
     ends mid-admission (60 s lease, 30 s window), which load makes likelier → `09R-P04-B2-R1-F4`.
  4. **`ELSE closed_why`.** Correct: the statement reads the earlier value, and a stopped discussion's own reason
     wins. It is unreachable through production callers after an archive (routing and the fence stop them first)
     and no test calls it directly → `09R-P04-B2-R1-F3` item 1.
  5. **Goal freeze and `resolve_on`.** Correct. A room-turn admission reads its turn's discussion, resolves with
     the discussion ahead of thread and chain, and after the run insert sets the discussion's goal only when it is
     NULL; the set-once and fixed triggers reuse 08's functions, and the insert guard returns before any lock when
     the goal is NULL, so inbound still takes no unit lock. Every other admission binds NULL for the discussion and
     pays one scalar subquery. Both engine tests show it (`[launch, launch, expansion]`, `[None, team]`), and the
     sampled rows show the goal on the discussions. Only the unnamed tuple → `09R-P04-B2-R1-S1`.
- **Coverage, criterion by criterion:**
  - 04C.1 lineage, a new request resolving afresh, fixed column, rollup and usage attribution: PASS (executed).
    "Model and mention payload cannot select another goal": by structure, there is no input for it.
  - 04C.2 open-work count, refuse changes nothing, cancel-and-archive ends queued and working turns and
    discussions `unit.archived`, a finished discussion does not block, elsewhere is not cancellable: PASS
    (executed; sampled rows agree). The run-already-succeeded shape: PASS for the turn's end state through the
    stand-in; its publication outcome NOT EXERCISED.
  - Serialization: archive against the real inbound commit, held and unheld: PASS (the `Superseded` first attempt
    and zero turns show the ingest waited). Against admission: both orders occurred in my run, unrecorded by the
    test. Against successor publication: NOT EXERCISED (four rounds, the same side each time). Against the sweep
    and a pause, each order held and proven blocked: PASS, on a reopened discussion over a finished turn (declared).
  - 04C.3 archived room refuses a message, pause and resume, a roster change; restore replays nothing and keeps
    the pause; teardown: PASS (executed). Enqueue backstop, goal delete guard, teardown with a goal, membership
    retirement, settings: NOT EXERCISED in B2 (`-F3`; settings declared).
  - B1-R2-S1 dispositions: done and executed; that entry is closed.
- **Not verified:** the inbound-as-deadlock-victim outcome on the application path (shown for the lock shape
  only); whether a pending decision after an archive ends `failed` with the authority-revoked diagnostic (expected
  from the fence; no test); behaviour of the new tests under the load the author had (13–15).
- **Outcome:** **CHANGES REQUIRED (medium)** for digest `f782d928…4312`: `09R-P04-B2-R1-F1` (medium), `-F2`,
  `-F3`, `-F4` (low); `-S1` optional. No production defect found; every finding is about evidence, a test or a
  record, except the pre-existing lock inversion that `-F2` asks to be recorded and routed.
- **Process feedback:** sampling a race test's database while it runs settled in one run what its assertions could
  not: which side each round took. Tests that print their outcomes make that unnecessary. The manifest's four FAIL
  rows were explained, which helped; two of the explanations named a condition (load, a budget) where the logs
  support a mechanism.

## 09R-P04-B2-R2-N1 — recheck of p04 B2 after the R1 corrections

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same agent as `09R-P04-B2-R1-N1`, no agents spawned. No project file edited; I wrote
  the p04 review records and reviewer logs.
- **Artifact:** branch `plan08_ph1`, base and HEAD `a2884c8d`, digest
  `727dabd7a10034706771890ec5e66a334a74f6c53a9a288c5fd32c8e6a9d5c58` at the start and before replying
  (`logs/b2r2-snapshot.txt` lists the same files as `logs/b2-snapshot.txt`). Coordination revision 21, identical to
  the pin (sha256 `1e2432ba…959b`).
- **Delta read (all of it):** `room_lifecycle_e2e_tests.rs` (inbound rounds, the rewritten publication race, the
  two new tests, the roster assertion, comments); `room_goal_e2e_tests.rs` (teardown); `room_turn_e2e_tests.rs`
  (`try_ask_as`, `try_ask_in` delegating to it); `workflow/goals.rs` (`InheritedGoals`: the column aliases, bind
  order and field uses agree); migration `:22002-22003` (index predicate). TASK "B2-R1 corrections (round 2)";
  manifest `logs/09R-P04-B2-R2.evidence.json`; `logs/b2r2/`. Every source file is older than every log in
  `logs/b2r2/` (last edit 23:15:29; first log 23:16).
- **Executed (sequential, load average 5–9):**
  - `room_goal_ room_lifecycle_ room_archive_competing_ goal_of_` → 24 passed, 0 failed
    (`logs/b2-r2-reviewer-focused-run.txt`). Publication rounds: 0 and 1 fence refusal (`failed`/
    `authority_revoked`, turn `cancelled`/`unit.archived`, no successor); 2 and 3 published with the successor
    `cancelled`/`unit.archived`. Inbound rounds: six superseded and refused.
  - `scripts/stack-budget.sh --offline -- room_` → 281 passed, 1 failed (`cloudroom_e2e_cut_points_…`, `Elapsed`);
    then that test alone at 2 MiB → passed in 34.6 s (`logs/b2-r2-reviewer-stack-budget.txt`).
  - Not run by me: fmt, check, clippy, sqlx prepare, the archive/goal regression; logs read and dated.
- **By finding:**
  - `09R-P04-B2-R1-F1` resolved. Both orders of publication against archive now occur and are asserted; the
    decision's `authority_revoked` is the fence refusal the gate text described, seen in the test and in the
    publisher's warning.
  - `09R-P04-B2-R1-F2` resolved for B2. The second person removes the shared-out-of-order lock from the invariant
    loop, so a timeout fails it again. In the loop the ingest lost all six rounds in both runs; ingest-first is
    covered by the sequential half, as the gate plan described it. The same-person case is not kept as a test; it
    is recorded and carried.
  - `09R-P04-B2-R1-F3` resolved. The direct-call test would fail without the archived check (the request case
    would try to open a second discussion for the same root message) and exercises `ELSE closed_why` both ways.
    The goal-delete test has no run recording the goal, so only the new arm can refuse it.
  - `09R-P04-B2-R1-F4` resolved for B2 (record corrected; fix carried).
  - `09R-P04-B2-R1-S1` closed.
- **Coverage after the corrections:** 04C.1 PASS; 04C.2 PASS, including the run-succeeded shape's publication
  outcome (now exercised); serialization against inbound, admission, publication, sweep and pause PASS (admission
  orders observed at R1, not printed by the test); 04C.3 PASS, with settings and membership retirement declared as
  carried by earlier tests. Batch checks: fmt, check, clippy, sqlx prepare PASS by the author's logs; stack budget:
  no overflow in 281 tests, command FAIL in the author's run and mine on the local-agent timeout
  (`09R-P04-B2-R2-S1` item 1).
- **Not verified:** why the local-agent test times out in the family (load is the likely cause; not isolated);
  the inbound-as-deadlock-victim outcome on the application path (carried with F2); the content of 09R-C005, which
  is not issued.
- **Outcome:** **PASS** for digest `727dabd7…5c58`, with `09R-P04-B2-R2-S1` (non-blocking; item 1 is a factual
  correction and a carry to make at acceptance).
- **Process feedback:** the corrections took the findings' "needed" items as written and printed the outcomes, so
  one run settled F1. The manifest's FAIL row was honest; the sentence explaining it was not checked against the
  logs of the previous round.

