# 09R-P03 agent review notes

Reviewer B notes for phase p03 (plan 09 rooms, "agent turns and durable ordering"), workflow
`implement-opus-reviewed-2_4`. Findings: `agent-review-findings.md`. Round index: `REVIEW.md`.

## 09R-P03-D1-R1-N1 — architecture gate 09R-P03-D1 r1

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:**
  - decision text `logs/09R-P03-D1-r1-decision-text.md`, sha256
    `6a4e699c9a83368bdc84bab0b0370cdc85d2a00ee77b8bb6894c6003ee8213a4` (recomputed at start and at end);
  - HEAD `a2884c8d`, branch `plan08_ph1`; the tree is p02's accepted `a94032b7…f275` (uncommitted);
  - coordination r14, byte-identical to `logs/coordination-r14.md` (`cmp`).
- **Inputs:**
  - plan `03-agent-turns-and-ordering.md` (03A/03B/03C), README design 5–7 and 9, and 04/05 for deferrals;
  - AGENTS.md;
  - notices 09R-C001 r2, 09R-C002 r1 and 09R-C003 r3 items 1–5;
  - p01 D1.6, D1.7 and F3.

  I did not rely on the investigation maps. Every claim below was checked against the code at the cited span.
- **Checks run:** read-only only, plus one probe in a rolled-back transaction (a temporary table on the p09 test
  database: `logs/d1-r1-reviewer-settings-uniqueness-probe.txt`). No cargo builds or tests: nothing for p03 is
  implemented.
- **Coverage, by challenge point:**
  - **Member-binding schema and deferred FK (D1.1):**
    - Sound: the FK shape (generated active/kind columns to `room_members_kind_key`, deferred, matching
      `workflow_bindings_principal_kind_fk` `:20152-20171`), the CHECK, the partial unique and the CANDIDATES
      exclusion.
    - **F2:** the guard's placement cannot see the revision.
    - **F8:** retention consequences.
  - **Extension of `channel_reply_settings` (D1.2):**
    - **F1:** high; reproduced.
    - **F3:** Rust readers and writers keyed by channel; the view lacks a member column.
  - **`room_turn` owner in runs and view (D1.6):** the third arm can source `channel_reply_source(intent)` (`:13110`)
    and the intent's `delivery_policy`. F3 covers the missing member key and the "no forks" claim.
  - **One-transaction claim/admit/link and the slot index (D1.6):**
    - Sound against competing admitters: the lease fence plus the partial unique index, inside `admit`'s existing
      authorize/claim/settle flow (`admission.rs:11-104`). The `matched` → `room.wait_answered` rule satisfies
      C003 item 2.
    - **F4:** a `failed` intent wedges readiness.
  - **Trigger-based slot release, and terminal paths (D1.7):**
    - Every run terminal state and every decision state maps to a turn outcome.
    - "Settling only moves a turn out of active/queued" keeps a late decision failure (after a pause) from
      raising against immutability.
    - The only decision INSERT is completion's `commit_on`, so a succeeded owned run always has a decision on the
      normal path (**S1** covers the deferred check).
    - **F5:** DB-side cancellation (D1.10, D1.11) frees the slot before the runtime stops.
  - **D1.13 lock order:**
    - Consistent among the new tables.
    - Roster deletion and the KEY SHARE readers cannot form a cycle: whichever takes the roster row first blocks the
      other at its first conflicting step.
    - **F6:** the account/company prefix is missing for pause, the room pass and the sweep; the gate's position is
      undefined.
  - **Recipients contract and template (D1.8):**
    - Sound: `recipients → /input/mentions` uses the same reference root as the native contract's `body` →
      `/input/body` (`channel_reply.rs:194`; `ChannelReplyContract::validate`).
    - The structured field only, with staging resolution against the roster and self dropped.
    - Replacing `record_workflow_message_on` (`message_writer.rs:35-40`) with `record_on` for turn publications
      only satisfies C003 item 1; other writers keep the `none` header.
    - The author-equals-member impersonation check is appropriate.
  - **Pause atomicity (D1.12):**
    - Atomic as designed: the run is cancelled in the same commit, and publication refuses on `paused` or the turn
      state.
    - **F6:** missing lock prefix.
    - **F5:** the contrast with D1.10/D1.11.
  - **Coordination dispositions:**
    - C001 r2 is accepted with trigger-driven deactivation and cancellation on every deletion path, plus tenure
      `FOR KEY SHARE` rechecks at admission and publication. Sound, subject to F5 and F8.
    - C002 r1: the tests are named.
    - C003 items 1, 2, 4 and 5: dispositions sound. Item 5(b): no agent notice reaches a room, which matches
      `agent_notice_message.rs` targeting principal inboxes.
    - C003 item 3: test naming is missing (**F9**).
  - **Verification mapping:**
    - Has: per-batch focused checks, competing tests for admission, pause and roster, the stack budget on new
      families, and the full suite deferred to p06.
    - **F9:** no competing-enqueue test. Each of F1–F8 names its missing test.
- **Outcome: CHANGES REQUIRED** for 09R-P03-D1 r1 (sha256 `6a4e699c…13a4`).
  - high: F1;
  - medium: F2, F3, F4, F5, F6;
  - low: F7, F8, F9;
  - non-blocking suggestion: S1.
- **Process feedback:**
  - The decision text's "need no per-owner forks" (F3) and "the other settings readers (:18941, :21572)" lists were
    built from the investigation map's SQL inventory. The Rust readers it missed were found by grepping the table
    name.
  - The next revision should attach the grep it used (`FROM channel_reply_settings`, `INTO channel_reply_settings`)
    so the reviewer can check the inventory is complete.

## 09R-P03-D1-R2-N1 — gate recheck 09R-P03-D1 r2

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:**
  - r2 text `logs/09R-P03-D1-r2-decision-text.md`, sha256
    `b4fcd2e29dccda1e07ad3ef97d5d699b53ebfa0e43e436810201fb7173d08ebf`. Recomputed; identical to TASK
    "Gate 09R-P03-D1 r2" apart from the pin's leading blank line.
  - r1 text unchanged at `6a4e699c9a83368bdc84bab0b0370cdc85d2a00ee77b8bb6894c6003ee8213a4`.
  - HEAD `a2884c8d`; coordination r14 identical to its pin.
- **Checks run:** read-only, plus one probe in a rolled-back transaction on temporary tables
  (`logs/d1-r2-reviewer-set-null-immutability-probe.txt`). No cargo builds or tests.
- **By finding:**
  - **Resolved in decision:**
    - F1: the arbiters and their inference are sound.
    - F2: the guard split matches the write order, and revisions are immutable.
    - F3: r2's list equals my full `channel_reply_settings` grep (11 `src` hits plus the SQL readers).
    - F4: `failed` is terminal.
    - F5 (slot): `cancelling` holds the slot.
    - F6 (order): see the lock-order paragraph below.
    - F7: mechanism named; refusal when the inherited actor fails.
    - F9: tests named.
    - S1: adopted.
  - **Partly resolved:** F8. Deletion paths are defined, but the `SET NULL` design conflicts with the immutability
    guard (new **F10**).
- **Areas the amendments affect, rechecked:**
  - **Turn lifecycle with `cancelling`:**
    - In completion, `batch_commit` writes the run state first: the run trigger finalizes `cancelling` →
      `cancelled`. Then `commit_on`'s decision trigger meets a terminal turn and does nothing.
    - S1's deferred settle sees no `active` turn.
    - A succeeded run with a pending decision on a removed member goes straight to `cancelled`, and its publication
      is refused.
  - **Lock order:**
    - Every roster deleter, and admission, publication and completion, take the company row `FOR NO KEY UPDATE`
      first, so they serialize per company.
    - The shared-mode writers (pause, room pass, sweep) lock runs in a consistent order and hold no roster or
      channel locks. I found no cycle.
    - The lock mode itself is wrong in the text (new **F12**).
  - **Room deletion** with no threads has no turns, so the binding and settings deletion is safe.
  - **Dependent FKs:** the bindings' dependents (events, revisions, intent bindings, schedules) cascade. The FKs on
    manifests and channel calls do not apply to rooms, which cannot be call targets.
  - **The F5 window claim** relies on a sender roster check that does not exist on the workflow-writer path (new
    **F11**).
- **Outcome: CHANGES REQUIRED (low only)** for 09R-P03-D1 r2. Remaining or new: F10, F11 and F12, all low and
  text-level.
  - Also add `room.intent_failed` and `room.no_decision` to D1.5's bounded reason list (recorded under F4 and S1;
    not separate findings).
  - F1–F7 and F9 are resolved in the decision; S1 is adopted. Implementation is pending in each case.
- **Process feedback:** r2 cited two existing mechanisms that do not exist: archive's `FOR SHARE` lock and p02's
  sender roster check. When an amendment rests on existing code, it should cite the file:line it relied on, as r2
  did for F2 and F3.

## 09R-P03-D1-R3-N1 — gate recheck 09R-P03-D1 r3

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:**
  - r3 text `logs/09R-P03-D1-r3-decision-text.md`, sha256
    `0051022a3d1cfad17886a5223d2d073272de3171a048f85259c5482cf3b268b2`. Recomputed; identical to TASK
    "Gate 09R-P03-D1 r3" apart from the pin's leading blank line.
  - r1 `6a4e699c9a83368bdc84bab0b0370cdc85d2a00ee77b8bb6894c6003ee8213a4` and r2
    `b4fcd2e29dccda1e07ad3ef97d5d699b53ebfa0e43e436810201fb7173d08ebf`, both unchanged.
  - HEAD `a2884c8d`; coordination r14 identical to its pin.
- **Checks run:** read-only only. No probes or builds were needed.
- **F10: resolved.**
  - Removing the foreign key avoids the referential `UPDATE` that the r2 probe showed tripping the guard.
  - Runs keep their own revision FK (`:11385`), so a binding with runs cannot be deleted even without the retained
    check.
  - The "admitted in between" case cannot arise from another transaction: retire and demotion share agent
    deletion's single transaction under the company lock. The statement is harmless.
- **F11: resolved.**
  - Implementable: `messages.author_principal_id` is NOT NULL (`:4185`), and the role is on the same row.
  - Lock order: the author's `KEY SHARE` lies inside the existing run → … → writer sequence.
    - For turn publication, it is the turn tenure that is already locked.
    - For tool-call sends, it follows the run lock, like p02's addressee `KEY SHARE`.
    - Roster deleters serialize on the company row or delete only one row per room, so I found no cycle.
  - Behaviour change, consistent with rooms: an agent that is not a member can no longer write agent-role messages
    into a room. The p02 `room_origin_` regression family is already in the B1 mapping.
  - Implementation note (not a finding): apply the check outside the conversation-only filter.
- **F12: resolved.** Every company-before-run writer now uses `FOR NO KEY UPDATE`, and pause's authority is read under
  that lock, so there is no upgrade path.
- **Other r3 effects:**
  - Reason list: `room.intent_failed` and `room.no_decision` added. This closes the F4 and S1 notes.
  - r3 changes nothing else in the r1 or r2 text.
- **Outcome: PASS** for decision 09R-P03-D1 **r3**, as r1 amended by r2 and r3:
  - r1 `6a4e699c9a83368bdc84bab0b0370cdc85d2a00ee77b8bb6894c6003ee8213a4`;
  - r2 `b4fcd2e29dccda1e07ad3ef97d5d699b53ebfa0e43e436810201fb7173d08ebf`;
  - r3 `0051022a3d1cfad17886a5223d2d073272de3171a048f85259c5482cf3b268b2`.

  F1–F12 are resolved in the decision and S1 is adopted. Each awaits implementation evidence in the batch reviews.

## 09R-P03-D1-R4-N1 — gate amendment 09R-P03-D1 r4 (mid-batch: the turn input stays the message input)

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:** r4 text `logs/09R-P03-D1-r4-decision-text.md`, sha256
  `dff26efdad43ea849632bca0ce7ce1cdeaed8883d7cc61e74903597a40523fe4`. Recomputed; identical to TASK
  "Gate 09R-P03-D1 r4" apart from the pin's leading blank line.
- **Scope:**
  - Reviewed the r4 text against the cited code only; this is not a batch review.
  - The worktree is mid-B1. `contract.rs` and `autonomous-response.yaml` are already modified; the files cited below
    are unchanged from HEAD `a2884c8d` (`git status`).
  - Read-only; no builds or probes.
- **The contradiction is real:**
  - `public_input_proven` (`agent_history_sessions.rs:111-130`) compares the run input with
    `trigger_input_on(message)` (`message_intents.rs:~508-535`: `message`, `source_message`, `subject`, `sender`).
  - Its result is stored as `workflow_agent_sessions.thread_input_proven` (`:37-38`).
  - `boundary_on` (`agent_history/scope.rs:71-104`) needs that result, together with `proven_on`, to give the
    `Thread` boundary; otherwise it returns `PrivateSession`.
  - So a roster in the input would break the proof without any error. Dropping it is right.
- **Remaining gap (F13, medium):** the proof also requires `AdmissionClaim::Message`, and r1 mandates `RoomTurn`. The
  proof function must be extended, as described in F13.
- **The rest of r4:**
  - **Contract.** The only recipient source is a `mentions` output resolved at staging and frozen as principal ids,
    with publication rechecking membership. Consistent with r1 D1.8 and with 09R-C003 item 1.
  - **Label fallback.** Resolving by an exact, unique display label is defensible:
    - history `author` is `principals.display_label` (`history_reader.rs:46-48,152`), so the agent sees names rather
      than handles;
    - display labels are not unique, but a collision makes the match ambiguous, so it goes to unresolved;
    - resolution is limited to the current roster and frozen at staging, so a later rename cannot retarget it.

    That satisfies README design 3, "a rename cannot retarget a saved mention". Non-blocking suggestion: show
    `@handle` next to the author label in room history items, so handles become the usual path.
  - **Template, text precision (non-blocking).** r4 says the template gains `mentions` "only on the draft and reply
    steps". With `additionalProperties: false` it must also be in the workflow-level `output_schema`. The worktree's
    yaml already does this (`autonomous-response.yaml:16-23`); r5 should say so.
  - **Units (nit).** r4 says "≤ 160 bytes", but the yaml's `maxLength: 160` counts characters. Either bound bytes at
    staging or say "characters".
- **Outcome: CHANGES REQUIRED** for 09R-P03-D1 r4 (sha256 `dff26efd…23fe4`): **F13** (medium).

## 09R-P03-D1-R5-N1 — gate recheck 09R-P03-D1 r5

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:**
  - r5 text `logs/09R-P03-D1-r5-decision-text.md`, sha256
    `ec3924729723b1ca6268486836e7d5e6dc1b36173f3e2ac6ce2ac90766f0f081`, recomputed.
    - It matches the coordinator's corrected value; the first value given, `ab36a8d0…f1ee`, was wrong.
    - It is identical to TASK "Gate 09R-P03-D1 r5" apart from the pin's leading blank line.
  - HEAD `a2884c8d`; worktree mid-B1.
- **Checks run:** read-only; no builds.
- **F13: resolved in decision.**
  - The proof's extension is specified: company, intent and message must match the trigger and are read in the
    admission transaction, then the same `trigger_input_on` comparison runs.
  - The inventory of `Message`-only sites is complete against my grep:
    - Re-authorization (`admission.rs:41`) already runs `authorize_association` for every non-`Message` claim, which
      gives r1 D1.4's association check.
    - `notice_participation` (`admission_source.rs:118-124`) returns false for any other claim, which is correct
      for rooms.
    - Per-site handling of `claim_holds`, `settle_claim`, `settle_on`, `link_run` and `service.rs:54` (`Admit`
      versus `AdmitMessage`) is deferred to TASK and the B1 batch review, where it must agree with D1.4 and D1.6.
- **Wording notes: resolved.**
  - `mentions` is in the top-level `output_schema` (`autonomous-response.yaml:16-23`).
  - The bound is in characters, matching the YAML `maxLength: 160` and the contract (`MAX_RECIPIENT_NAME_CHARS`,
    `contract.rs:15,109`).
  - An entry over the bound makes the result invalid, as any schema violation does.
- **Suggestion:** deferred to p05 with a reason (the history reader is shared by every channel). Accepted.
- **Outcome: PASS** for decision 09R-P03-D1 **r5**, sha256
  `ec3924729723b1ca6268486836e7d5e6dc1b36173f3e2ac6ce2ac90766f0f081`. The base is r4
  `dff26efdad43ea849632bca0ce7ce1cdeaed8883d7cc61e74903597a40523fe4`, and r1–r3 as passed in `09R-P03-D1-R3-N1`.
  F13 awaits implementation evidence at the B1 review.

## 09R-P03-D1-R6-N1 — gate amendment 09R-P03-D1 r6 (mid-B1: assumptions the runtime contradicted)

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:**
  - r6 text `logs/09R-P03-D1-r6-decision-text.md`, sha256
    `452fba7b16584ffdd9bc40482ee1958d5b3a4304550f5cee4f6ff955775971b5`, recomputed. It equals TASK lines 605-638
    ("Gate 09R-P03-D1 r6"). TASK continues with a separate "B1 implementation status" section, which is not part of
    r6.
  - Coordination is r15; the only change since r14 is the r15 line (gate passed, p03 accepts C001/C002/C003 items
    1–5, B1 started).
  - HEAD `a2884c8d`; worktree mid-B1, not frozen.
- **Scope:** r6 text against the cited live code. Read-only. I did not run the e2e test; the coordinator reports it
  passes. This is not a batch review.
- **G1, a room reply stays in the room: sound.**
  - `reply_target_on` (`workflow/message.rs:584-603`) checks `channels.kind='room'` (fixed at creation) before the
    audience test and returns `ReplyInternal { conversation: true }`.
  - `plan_internal_reply` (`message_planner.rs:361-401`) writes a `Conversation` entry with no delivery.
  - The proposal guard ties `conversation` to room-ness (`:13636-13639`).
  - The publication matcher maps it to `entry_kind` (`:13716-13717`, `channel_reply_publish_plan.rs:53-60`).
  - Thread reads do not filter by audience, so members see the `internal_only` entry.
  - The F11 author check and the conversation-only header writer apply.
  - Email out of rooms correctly stays with p05 (09R-C003 item 6).
  - Non-blocking: **S2**, the guard's `reply_email` branch should exclude rooms.
- **G2, author from the member binding: sound for authorship, inert as an impersonation check (F14, low).**
  - The Rust author rule and the SQL twin agree: member author when the terminal exchange is absent or names the
    member's agent.
  - Both read only the terminal execution, which in the shipped template is `data.map`.
  - A minor existing asymmetry: Rust reads any exchange state, SQL only `completed`. Rust is stricter and refuses
    first.
- **G3, successor `internal` origin proved by the published decision: sound.**
  - The deferred `message_internal_relay_proved` (`:19855-19870`) accepts a message that is the published message of
    a `room_turn`-owned decision.
  - It is evaluated at commit, after D1.8 publishes in the same transaction.
  - Internal intents are created only by the successor path, keyed message × target.
- **G4, room-turn owners are root runs: sound.**
  - `channel_reply_publish_authority.rs:27` and `agent_preparation.rs:91` now use `owner_kind<>'call'`.
  - `is_call` (`channel_reply_completion.rs:33`) and `decision_approvals.rs:183` are call-specific and correct.
  - No SQL site equates "root" with `ingress`.
- **G5, `dropped_recipients`: sound.**
  - `channel_reply_decisions.dropped_recipients uuid[]` has a CHECK (NULL, or published with 1–16 ids, `:13437`).
  - It is written with the published transition (`channel_reply_publish.rs:164`).
- **Notices:** C001 r2, C002 r1 and C003 r3 dispositions are unaffected. C003 item 5(c) non-recursion is unchanged:
  agent-origin headers with no recipients add no reply or mention addressee.
- **Outcome: CHANGES REQUIRED (low)** for 09R-P03-D1 r6 (sha256 `452fba7b…71b5`): **F14** (low). S2 is non-blocking.

## 09R-P03-D1-R7-N1 — gate recheck 09R-P03-D1 r7

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned.
- **Artifact:** r7 text `logs/09R-P03-D1-r7-decision-text.md`, sha256
  `d069bde72569c94308a4e9f24cce1d71882051cabf2a581bca9eecdd99243c6e`, recomputed. It equals TASK "Gate
  09R-P03-D1 r7", which is followed by the separate B1 status section. Worktree mid-B1; HEAD `a2884c8d`.
- **Checks run:** read-only against the live tree. I did not run the e2e test (a full crate build of a tree in
  flight); the coordinator reports it passes on freshly reset migrations.
- **F14: resolved.**
  - Rust `message_author_on` (`workflow/message.rs:335-349`): for a member run, refuses when any completed exchange
    of the run has `agent_id IS DISTINCT FROM` the member's agent. It keeps the terminal-exchange comparison (any
    state), so it is still at least as strict as SQL.
  - SQL `workflow_message_sender`: the member arm yields the member only under the same `NOT EXISTS`, which is a
    superset of the old terminal-only check. Otherwise NULL, so `workflow_message_author_matches` fails.
  - A NULL member agent fails closed in both. Child runs are excluded by `run_id`.
  - The test re-points the non-terminal `draft` exchange: the SQL sender goes from the member to NULL and the
    planner route errs. It would not have caught this under r6, so it has real regression power.
  - Non-blocking nit: `route.is_err()` could also pass for an unrelated error. Matching the refusal text ("produced
    by another agent") would pin it.
- **S2: adopted.** The `reply_email` branch now has `NOT EXISTS (… kind='room')`.
- **Outcome: PASS** for decision 09R-P03-D1 **r7**, sha256
  `d069bde72569c94308a4e9f24cce1d71882051cabf2a581bca9eecdd99243c6e`. It sits on r6 `452fba7b…71b5` and the earlier
  passes. No open gate findings remain. Implementation evidence follows at the B1 batch review.

## 09R-P03-B1-R1-N1 — batch review 09R-P03-B1-R1 (p03 B1: 03A + 03B, gate r1–r7)

- **Identity:** 2026-11-25. Reviewer B: Opus 5.5 (`claude-opus-5-5`), effort xhigh; workflow
  `implement-opus-reviewed-2_4`; no agents spawned. I edited only the p03 review records and wrote my own logs.
- **Artifact:**
  - digest `f729a29e5c47410b3031b6de07b82b3571a811a99cfb670ad0fd56025733d9f1`, recomputed with the stated
    `snapshot.sh` command and exclusions at the start and again before replying;
  - HEAD `a2884c8d`, branch `plan08_ph1`; the review base for the p03 delta is p02's `a94032b7…f275`;
  - coordination rev 15.
- **Inputs:**
  - plan `03-agent-turns-and-ordering.md` (03A/03B and their focused checks);
  - gate pins r1–r7;
  - TASK "B1 implementation status" and its two updates, the gaps list and the B1 mapping; HANDOFF;
  - evidence manifest `logs/09R-P03-B1-R1.evidence.json` (6 PASS, 1 declared FAIL);
  - AGENTS.md.
- **My checks:**
  - **Focused tests:** `TEST_DATABASE_URL=…_test DATABASE_URL=… cargo +1.95.0 test --offline --lib -- rooms::turns
    room_turn_e2e room_reply::`. Result: **24 passed, 0 failed** (20 `rooms::turns`, 3 production-engine e2e, 1
    unit), in 28.6 s (`logs/b1-r1-reviewer-focused-run.txt`). HANDOFF says "4 `room_turn_e2e`"; there are 3, plus the
    unit test.
  - **Clippy with CI's exact flags** (`cargo clippy --locked --all-targets -- -D warnings`, no `-A`): exit 101
    (`logs/b1-r1-reviewer-clippy-ci-flags.txt`).
    - A warn-level listing of the two lints the evidence run allows
      (`logs/b1-r1-reviewer-clippy-allowed-lints.txt`) finds 12 instances in 9 files. All are **unchanged base code**
      (`git status` clean), so p03 adds none.
    - The CI clippy step is red on the base. That is pre-existing and outside p03; it is recorded for the plan
      owner, not as a p03 finding.
  - **Code reading:** the p03 migration section (`:21858-22371`) and its edits at `:13055-13275`, `:13437`,
    `:13636-13644`, `:16716-16727`, `:19598-19625`, `:19855-19870`, `:20183`. Also `room_turns.rs` (both),
    `room_reply.rs`, `provisioning_room.rs`, `channel_reply.rs` / `channel_reply_completion.rs` /
    `channel_reply_publish.rs` diffs, `admission.rs` / `agent_history_sessions.rs` / `admission_refusal_claims.rs`
    diffs, `agent.rs` / `channel.rs` F8 paths, `inbound.rs` enqueue, and the test bodies cited in the findings.
  - **Evidence currency:** the only sources newer than the full-lib run2 log (19:15) are the two room test files and
    `reviewed-support.yaml`; `lib.rs`/`main.rs` were touched with no content change vs HEAD. So run2's
    5281-pass regression evidence still covers the production code. The fixture's consumers passed in the focused
    final run (1364). The declared FAIL is acceptable for B1: one known unrelated failure, one fixed and rerun. The
    full suite is p06's gate.
- **Challenge points:**
  - **Claim/fence lock order vs D1.13 / r2 F6 / r3 F12: sound.**
    - Admission: `admit`'s prefix (account → company `NO KEY UPDATE` → channel share) → `room_threads FOR SHARE` →
      roster rows `FOR KEY SHARE` in one sorted statement → turn `FOR UPDATE` (`room_turns.rs:322-388`), then
      `activate_on`.
    - Publication: `prelock_reply_on` → run `FOR SHARE` → decision → `room_threads FOR UPDATE` → roster
      `KEY SHARE` sorted → discussion → turn (`room_reply.rs:159-274`).
    - The room pass and the reaper: company `NO KEY UPDATE` → runs in id order → (trigger) turn
      (`room_turns.rs:260-292`).
    - The claim statement and the fenced settle/defer lock only turn rows.
    - Roster deleters take the company row first, or touch only roster → bindings → turns. I found no cycle.
  - **G1–G5 SQL: sound** (re-read in the frozen tree). Proposal guard `conversation` ⇔ room, plus S2's `reply_email`
    exclusion; publication match entry kind; G2/F14 sender twin with the run-wide `NOT EXISTS`; G3 relay proof
    limited to a published `room_turn` decision; G5 `dropped_recipients` CHECK. F14 in Rust is
    `workflow/message.rs:335-349`.
  - **`public_input_proven` ordering fix: correct.** A claim that is neither message nor room turn returns
    `Ok(false)` before the message source is required. The `Message` branch keeps its old `Err(invalid())` on a
    mismatch. A `RoomTurn` proves through `proves_trigger_on` (intent and message of that turn).
  - **The `room_reply_wait` observation: accurate and harmless.** The `matched` turn never runs and needs no slot.
    **S1** suggests settling such turns off the head.
  - **Declared gaps:** "the second sees the first" (**F1**, medium) and the recovery, competing and wait checks plus
    C002's removal race (**F2**, medium) are named plan or notice obligations. They need tests, not declarations.
  - **C003 item 3 by email → p05:** sound on the merits (r6 G1), but not recorded in COORDINATION (**F3**).
- **Other findings from reading:**
  - **F4:** a lapsed lease becomes a permanent `room.unavailable`, and the explained reasons are incomplete.
  - **F5:** the roster add fails when the agent's own workflow lacks `mentions`.
  - **F6:** the F8/F10 agent-deletion success path is never shown to run.
  - **S2:** the reaper page can be blocked by one failing cancellation at its head.
- **Verified sound** (beyond the challenge points):
  - schema shapes and CHECKs;
  - the turn guard (forward-only, immutable when terminal, frozen copies, start states, 64-cap);
  - enqueue under the gate: human-only discussions, initiator tenure or owner, busy-whole-batch, consecutive
    sequences;
  - D1.7 triggers, including `cancelling` → `cancelled` on any terminal run;
  - the S1 deferred settle and discussion close;
  - D1.10 trigger branches;
  - the view's third arm, plus the run-ownership guard branch (binding, revision, room, thread, intent, actor,
    source key);
  - `policy_current_on` keyed by member;
  - staging resolution and rendering;
  - the F11 author check on the header insert, with `room_message_addressing_required` making it cover every agent
    room conversation entry;
  - claim readiness (terminal intent, head, slot free, unpaused, lease) with `SKIP LOCKED`;
  - F8 room deletion.
- **Outcome: CHANGES REQUIRED** for B1 at digest `f729a29e…d9f1`:
  - medium: F1, F2;
  - low: F3, F4, F5, F6;
  - suggestions (non-blocking): S1, S2.

## 09R-P03-B1-R2-N1 — correction recheck 09R-P03-B1-R2 (ABANDONED draft — the Opus reviewer was stopped before completion when the user changed the reviewer model; superseded by `09R-P03-B1-R2-N2`, which does not rely on it)

- Reviewer B (fresh session replacing `a4facededc51c4a5f`/`a2fc9db2afe82f398`), Opus 5.5 (`claude-opus-5-5`), effort
  xhigh. Digest `6e433925…737f9e` confirmed at start (HEAD `a2884c8d`, branch `plan08_ph1`, stated exclusions).
  Manifest `logs/09R-P03-B1-R2.evidence.json` validated (PASS 5, FAIL 1). COORDINATION r16 diff vs pinned r15 =
  revision line, C003 response line, r16 log line only.

## 09R-P03-B1-R2-N2 — correction recheck 09R-P03-B1-R2 (p03 B1 corrections for `09R-P03-B1-R1-N1`)

- **Identity:** 2026-11-25. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high (the user's reviewer change);
  workflow `implement-opus-reviewed-2_4`; fresh session, no agents spawned; replaces the Opus reviewers of this phase.
  I edited only the p03 review records and wrote my own logs. The abandoned draft `09R-P03-B1-R2-N1` was not relied
  on; what it states (digest, manifest counts, r15→r16 diff) I rechecked myself.
- **Artifact:**
  - digest `6e433925491cbdc5c529ba5dd7f1404586c242dc02a1c23942e3986785737f9e`, recomputed with the stated
    `snapshot.sh` command and exclusions at the start and again before replying; HEAD `a2884c8d`, branch `plan08_ph1`;
    review base p02 `a94032b7…f275`;
  - delta = B1-R1 corrections over `f729a29e…d9f1`. No copy of that artifact is retained, so I identified the delta
    by files newer than `logs/09R-P03-B1-R1.evidence.json`: `agent.rs` (comment), `workflow/provisioning_room.rs`,
    `workflow/room_turns.rs`, `application/services/test_support.rs`, `room_turn_tests.rs`,
    `workflow/room_turn_e2e_tests.rs` (`lib.rs`/`main.rs` touched, no content change against HEAD). This matches the
    assignment's list. Gate 09R-P03-D1 r7 stands; no correction changes a gated decision materially (see F6 below).
- **Coordination:** `plan/09-rooms/COORDINATION.md` revision 16 (sha256 `434ca48b…89ed` at review time; no
  `logs/coordination-r16.md` pin exists, see S1). Against the pinned `logs/coordination-r15.md` the only changes are
  the revision line, the 09R-C003 response line and the r16 log line. Applicable: 09R-C001 r2, 09R-C002 r1,
  09R-C003 r3 with p03's r16 response; plan-wide instructions r1 unchanged. Rechecked before replying: still r16.
- **Inputs:** plan `03-agent-turns-and-ordering.md` (03A, 03B and their focused checks), README; AGENTS.md and the
  `src/` guides; TASK "B1 implementation status", "B1 verification mapping (actual tests)", "B1-R1 corrections",
  "B1-R2 freeze"; HANDOFF; R1 note and findings; manifest `logs/09R-P03-B1-R2.evidence.json` (validated: PASS 5,
  FAIL 1).
- **My checks:**
  - **Focused tests, executed:** `TEST_DATABASE_URL=…_test DATABASE_URL=… cargo +1.95.0 test --locked --offline --lib
    -- rooms::turns room_turn_e2e room_reply::` → **28 passed, 0 failed** (22 `rooms::turns`, 5 `room_turn_e2e`, 1
    unit), 37.5 s (`logs/b1-r2-reviewer-focused-run.txt`).
  - **Race test repeated, executed:** `room_membership_competing_removal_and_publication_…` six times alone → 6/6
    pass, identical outcomes each time (rounds 0–2 no reply, `cancelled room.member_removed`; round 3 one reply,
    `completed room.replied`), about 22.5 s per run (`logs/b1-r2-reviewer-race-repeat.txt`). The scripted scenario
    it uses has a 60 s lifetime, so the margin is fine here and it passed inside the author's 21-minute parallel run.
  - **Allowed clippy lints, executed:** warn-level listing of the two lints the evidence run allows
    (`logs/b1-r2-reviewer-clippy-allowed-lints.txt`): 10 sites in 9 files, none in a file of the p01–p03 diff. The
    corrections add none. (CI's exact flags still fail on the base, as R1 recorded for the plan owner.)
  - **Author's evidence, inspected:** every `b1-r2-*` check log is newer than the last source change (21:11:28);
    the focused run lists all 28 room-turn tests `ok` among 2017 passed; its one failure,
    `doop_agent_current_preparation_reaches_ready_before_model_io` (`9` vs `7`), is the failure p01 and p02 record on
    the base — confirmed unrelated, not a p03 finding. The full lib suite was not rerun after the corrections (run2
    predates them); that remains p06's gate and is not claimed.
  - **Probes:** the three-valued `held` expression on the scratch database (F1); sqlx 0.8.6 sources for NULL
    decoding (F1); `MessageWrite::new` and the message insert for the reply timestamp (F2).
  - **Code read:** `room_turns.rs` (persistence, whole file), `application/workflow/room_turns.rs`,
    `provisioning_room.rs`, `channel_reply.rs` bootstrap/selection/contracts, `contract.rs` recipients validation,
    `channel_reply_publish.rs` commit path, `room_reply.rs` `fence_on`/`continue_on`, `agent.rs` retirement,
    `management.rs` association role, `admission.rs` claim dispatch, the settings guard, turn guard, roster trigger
    and lifecycle triggers in the migration, and every new or rewritten test body. Unchanged, covered B1 work was
    not re-reviewed.
- **Recheck by finding** (resolution histories are in `agent-review-findings.md`):
  - **R1-F1 fixed.** The order e2e test captures the second agent's real model request and asserts: two chat
    messages only (no carried exchange); the first reply in `untrusted_history` as `role=agent`, `conversation`, body
    as published, author `Assistant`; the person's question present; none of the first agent's raw output. The
    author label comes from the message's author principal (`history_reader.rs:151-165`), which the test pins
    separately. Tool output of the first agent is not exercised (its scripted turn calls no tool); it lives in the
    same per-agent exchange store, so I accept that half by inspection.
  - **R1-F2: items 1–3 fixed, item 4 not established → `09R-P03-B1-R2-F2`.**
    - (1) A replayed `commit_reply_publication` for the published claim returns the stored receipt and adds no
      successor intent or turn. The failure-before-commit half is not injected; I accept it by inspection, because
      `fence_on`, the message write, `continue_on` and the decision update share one transaction
      (`channel_reply_publish.rs:112-176`).
    - (2) `room_turn_competing_a_late_worker_…` runs the production `RoomTurns::process` with a stale claim after a
      reclaim and admission: one run, one owner row, turn unchanged.
    - (3) `room_reply_wait_…` admits and parks a second thread's turn while the first run is parked. It carries the
      `room_reply_wait_` name, not the plan's `room_turn_wait_` (S1).
    - (4) The race is real and both orders were observed, but its commit-order assertion compares a timestamp that
      is assigned when the reply is planned, so a reply published after the removal would not fail the test.
  - **R1-F3 fixed.** COORDINATION r16 records the hand-over of item 3's email half to p05 with the r6 G1 reason and
    p05's response pending; TASK's mapping row agrees.
  - **R1-F4 fixed, with a new low defect in the fix → `09R-P03-B1-R2-F1`.** `explain_on` leaves a lapsed claim for
    reclaim and explains pause, stale binding and lost room use or unit management; tests cover the lapsed lease, a
    moved pause revision and the lost admin role. The turn `FENCE` still has no lease condition; with `explain_on`
    gating the only reason that depended on it, I found no remaining wrong outcome. `held` is NULL, not false, for a
    queued unclaimed turn.
  - **R1-F5 fixed.** The pre-check validates the same schema with the same contract as `selected_on`
    (`channel_reply.rs:430-439`), so it predicts exactly the failure it avoids; `set_room_actor_on` rewrites only
    existing active member bindings with their stored bundles. Tested on the production engine for the add and the
    refused turn; the `set_room_agent_actor` half is by inspection.
  - **R1-F6 fixed; disposition accepted.** The rewritten test asserts the `Ok` deletion on the bare fixture agent
    with refused, cancelled and queued turns, and the retained published agent. Keeping the member settings row
    cleared instead of deleting it departs from r2 F8's wording but follows the settings guard p03 itself wrote
    (`:13082-13093`: a member row is deletable only once its principal or room is gone) and the direct row's
    behaviour. I do not treat it as a material change to the gate.
  - **R1-S1 declined: reasoning accepted** (the claim offers heads only by D1.5/D1.6; the turn needs no slot and is
    bounded by the head's run). B2's sweep must indeed cover it; check there.
  - **R1-S2 adopted: verified by inspection**; residual noted as `09R-P03-B1-R2-S2`.
- **Assumptions challenged:** that a green race test pins the fence (it does not, F2); that "claim no longer holds"
  is a two-valued test (it is not, F1); that the corrections masked lints (they did not); that the lone FAIL is
  unrelated (it is); that the F6 settings disposition leaves a row nobody can remove (room deletion removes it by
  cascade once the channel is gone).
- **Not verified / gaps:** full lib suite after the corrections (not run; p06); F1's decode error is established
  from the SQL probe and sqlx's sources, not reproduced at runtime; publication failure before commit on a room turn
  and the first agent's tool output in F1 are inspection only; C003 item 3 by email is NOT EXERCISED and handed to
  p05 (r16).
- **Outcome: CHANGES REQUIRED (low)** for B1 at digest `6e433925…737f9e`:
  - actionable, low: `09R-P03-B1-R2-F1` (correctness), `09R-P03-B1-R2-F2` (verification);
  - suggestions (non-blocking): `09R-P03-B1-R2-S1`, `-S2`.
  A recheck needs only the two fixes and their tests; everything else in this note can be reused while the code,
  fixtures and coordination revision stay as they are.
- **Process and instruction feedback:**
  - Batch and recheck size were right; six files and a clear corrections table made the delta easy to follow even
    without a retained R1 artifact. A retained diff or copy of the previous artifact would have removed the need to
    infer the delta from mtimes — candidate (workflow skill, freeze step): "keep `git diff` of the frozen artifact in
    `logs/` at each freeze so a recheck can diff rounds".
  - The corrections table is useful, but the older mapping table and gaps list were not updated, so two sections of
    TASK now disagree (S1). Candidate (verification-contracts): "a correction updates the mapping row it changes;
    superseded rows are marked, not left".
  - Both defects found here are in corrections, not in gated decisions. Lessons are recorded on F1 (NULL-able SQL
    booleans) and F2 (order claims asserted through pre-transaction timestamps). One occurrence each; no instruction
    change is supported yet beyond recording them.
  - The manifest form for a mixed run (criteria and an unrelated failure in one FAIL entry) loses the PASS for the
    criteria; R1's split form was clearer (S1).

## 09R-P03-B1-R3-N1 — correction recheck 09R-P03-B1-R3 (p03 B1 corrections for `09R-P03-B1-R2-N2`)

- **Identity:** 2026-11-25. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same session as `09R-P03-B1-R2-N2`, no agents spawned. I edited only the p03 review
  records and wrote my own logs.
- **Artifact:** digest `8f4fa3be12d29b6849656694e0eaa87aef0a6625ed2d52c171f2155d5e8016e3`, recomputed with the stated
  `snapshot.sh` command and exclusions at the start and again before replying; HEAD `a2884c8d`, branch `plan08_ph1`;
  review base p02 `a94032b7…f275`. Delta over `6e433925…737f9e`, confirmed by files newer than the R2 manifest:
  `workflow/room_turns.rs` (persistence), `application/workflow/room_turns.rs` (doc), `room_turn_tests.rs`,
  `workflow/room_turn_e2e_tests.rs`; `lib.rs`/`main.rs` touched with no content change. Gate 09R-P03-D1 r7 stands;
  nothing gated changed.
- **Coordination:** revision 16, live file identical to the pin `logs/coordination-r16.md` (sha256 `434ca48b…89ed`),
  unchanged since R2; applicable 09R-C001 r2, 09R-C002 r1, 09R-C003 r3 with p03's r16 response. Rechecked before
  replying.
- **Inputs:** TASK "B1-R2 corrections" and the "B1-R3 freeze" line, the updated mapping; HANDOFF; manifest
  `logs/09R-P03-B1-R3.evidence.json` (validated: PASS 7, FAIL 2 — one deliberate negative run, one broad run whose
  only failure is the known unrelated `doop_agent_current_preparation_…`); R2 note and findings.
- **My checks:**
  - **Executed:** `cargo +1.95.0 test --locked --offline --lib -- rooms::turns room_turn_e2e room_reply::` on the
    final tree (fresh compile) → **28 passed, 0 failed** (`logs/b1-r3-reviewer-focused-run.txt`).
  - **Executed:** the race, lapsed-lease and late-worker tests four more times → 4/4, 3 tests each, same race
    outcomes every time (`logs/b1-r3-reviewer-race-and-lapsed-repeat.txt`).
  - **Executed:** warn-level listing of the two allowed clippy lints → the same 10 sites in 9 files outside the diff
    (`logs/b1-r3-reviewer-clippy-allowed-lints.txt`).
  - **Inspected:** the author's `b1-r3-*` logs. fmt, clippy, sqlx prepare and stack budget postdate the last source
    write (22:26:38). The room-families and repeat logs predate the deliberate revert and restore; my run covers the
    restored tree (S1). The stack-budget run took 538 s against 118 s in R2, with 26 tests over 60 s across unrelated
    families (cloudroom, notifications) as well as room ones, so it reads as machine load; it passed 235/235.
  - **Read:** the whole delta — `explain_on` and its doc, the trait doc, the extended lapsed-lease test, the race
    test's new assertions.
  - **Reused from R2 (code, fixtures and coordination unchanged):** R1-F1, F3, F5, F6 and F2 items 1–3, the
    lock-order reading, and the confirmation that the one broad-run failure is unrelated. The broad focused run and
    the full lib suite were not rerun after these corrections; the change to production code is one SQL expression,
    and the full suite is p06's gate.
- **Recheck by finding:**
  - **`09R-P03-B1-R2-F1` fixed.** `held` is coalesced; the other projected booleans cannot be NULL for a row the
    query returns (inner joins on gate and discussion; `binding.id IS NULL` short-circuits the left join). The test
    now builds the exact row (reclaimed, then deferred) and requires `Ok(false)` and an unchanged turn. The negative
    run fails with the decode error the finding predicted, so the test discriminates.
  - **`09R-P03-B1-R2-F2` fixed.** Each round asserts reply ⇔ `(completed, room.replied)` and, without a reply,
    `(cancelled, room.member_removed)`. I checked the second assertion is not over-strict: a fence refusal after the
    removal marks the decision failed, but the turn is already `cancelling`, so its reason stays
    `room.member_removed`. With this, R1-F2 is closed in full.
  - **`09R-P03-B1-R2-S1` adopted, verified;** two leftovers in `09R-P03-B1-R3-S1`.
  - **`09R-P03-B1-R2-S2` declined for B1; accepted.**
- **Not verified / gaps carried forward (unchanged, none blocking):** full lib suite after the R1–R2 corrections
  (p06); publication failure before commit on a room turn and the first agent's tool output are inspection only;
  09R-C003 item 3 by email is NOT EXERCISED and handed to p05 (r16); R1-S1's turns must be covered by B2's sweep.
- **Outcome: PASS** for p03 B1 (03A + 03B) at digest
  `8f4fa3be12d29b6849656694e0eaa87aef0a6625ed2d52c171f2155d5e8016e3`. No open actionable finding from R1, R2 or this
  round. Suggestion (non-blocking): `09R-P03-B1-R3-S1`.
- **Process and instruction feedback:** the deliberate fail-without-the-fix run was the most useful evidence in this
  round: it turned an inspection finding into a reproduced one and proved the new test discriminates. Worth doing
  for any fix whose defect was found by reading. Its one cost is ordering (S1). No other instruction change is
  supported by this round.


## 09R-P03-B2-R1-N1 — batch review 09R-P03-B2-R1 (p03 B2: 03C discussion limits, deadline sweep, pause/resume)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same session as `09R-P03-B1-R3-N1`, no agents spawned. I edited only the p03 review
  records and wrote my own logs.
- **Artifact:** digest `0001a2b10a827b8e9f618984ad71d17119b3045ca1d78351821a370860243aad`, recomputed with the stated
  `snapshot.sh` command and exclusions at the start and again before replying; HEAD `a2884c8d`, branch `plan08_ph1`;
  review base = B1 accepted `8f4fa3be…16e3`. Full review of the batch, not a recheck.
- **Coordination:** revision 17, live file identical to the pin `logs/coordination-r17.md` (sha256 `d26f7d72…6b5a`);
  rechecked before replying.
- **Requirements, read from the originals:** `plan/09-rooms/03-agent-turns-and-ordering.md` "Batch 03C" items 1–3
  and focused checks; the plan README's commands; pinned gate texts `logs/09R-P03-D1-r1…r7-decision-text.md` for
  D1.11, D1.12, r2 F5, r2 F6, r3 F12 (and D1.5, D1.7, D1.9, D1.10, D1.13 where B2 builds on them); root and
  `src/` guides (competing-claimant rule, Rust/SQL equivalence, poison batches, tuples, file size).
- **Author records read:** TASK "B2 (03C) implementation", "B2 verification mapping", declared gaps, "B2 checks and
  freeze"; HANDOFF; manifest `logs/09R-P03-B2-R1.evidence.json` (validated: PASS 6, FAIL 2 — the affected-module
  run, whose one failure is the known unrelated `doop_agent_current_preparation_reaches_ready_before_model_io`
  (`9 vs 7`, as in B1), and the declared dev iterations).
- **My checks:**
  - **Executed:** `cargo +1.95.0 test --locked --offline --lib -- rooms::turns room_turn_e2e room_reply::
    --nocapture` → **37 passed, 0 failed**, 134 s (`logs/b2-r1-reviewer-focused-run.txt`). Pause-versus-publication
    outcomes: rounds 0–2 no reply and `cancelled room.paused`, round 3 one reply and `completed room.replied`, so
    both sides of the fence were observed.
  - **Executed:** the pause, deadline-sweep, close and successor tests plus the use-case tests five more times →
    5/5, 28 tests each (`logs/b2-r1-reviewer-pause-repeat.txt`). No deadlock, lock timeout or `Conflict` surfaced.
  - **Executed:** warn-level listing of the two allowed clippy lints → the same 10 sites in 9 files, none in the
    diff (`logs/b2-r1-reviewer-clippy-allowed-lints.txt`).
  - **Inspected:** the author's `b2-*` logs: migrate, fmt, clippy, sqlx prepare PASS; `b2-focused-run1.txt` 2046
    passed, 1 failed (above); `b2-stack-budget.txt` 244 passed at 2 MiB. All postdate the last source write except
    `b2-dev-cycle-run3.txt`, which is declared as a dev iteration.
  - **Read in full:** the B2 delta — `room_enqueue_turns` and the `room_discussions_due` index in the init
    migration; `expire_discussions`, `expire_discussion_on`, `set_room_thread_paused`, `pause_on`,
    `cancel_turn_runs_on` and the changed `explain_on` in `adapters/persistence/workflow/room_turns.rs`; the
    application pass and constants; the port, its Postgres delegation, the use cases and the five doubles; every B2
    test body in both test files.
  - **Not rerun:** the broad affected-module command, stack budget, migrations and the full lib suite (p06's gate).
- **Coverage by focus item:**
  - **Lock order and deadlock freedom.** Pause: account `FOR SHARE` → company `FOR NO KEY UPDATE` (authority read
    under it) → slot run `FOR UPDATE` → `room_threads` → slot re-verified → turns → discussions → run cancel. Sweep:
    company → the discussion's active runs in id order → discussion, rechecked → runs re-read → turns → run cancel.
    Both match r2 F6 as amended by r3 F12. Every other writer that locks a run (admission, publication, controls,
    archive, roster removal and retirement, the reaper) takes the company row first, so these serialize per company.
    Inbound acceptance takes no company lock and touches only the gate, roster `KEY SHARE` and new rows; I found no
    gate → company path. A run finishing as `cancelling` updates its turn and then the discussion; the sweep's turn
    update filters on `queued`/`active`, so it does not wait on that row. Pause has a 1 s lock timeout and one
    retry, then a typed `Conflict`; the sweep and reaper have no lock timeout, as B1's accepted reaper.
  - **Pause authority and not-found.** Owner, or a person `room_members` row with a live `participate` grant, read
    under the company lock; the same query proves room and thread belong together. Anything else returns
    `channel_not_found()`, indistinguishable from a missing room. Tested for an admin outside the roster, a stranger
    and a wrong room; a removed member is by reading only (S2).
  - **Do the tests establish the fences?** Pause vs publication: yes — each round asserts reply ⇔
    `completed room.replied`, else `cancelled room.paused`; only the winner can produce each state. Pause vs
    admission: yes, real `RoomTurns::pass`, both orders. Pause vs a live effect: for a tool call held before it
    reaches the runtime; an effect already executing relies on existing cancel fencing (declared, and D1.12 says
    so). Deadline at publication: a stand-in (rolled-back direct `room_enqueue_turns` on a real successor intent);
    it proves the SQL branch, not the race. See F1 for what the gate promised beyond this.
  - **Consumers of pause revision and discussion state.** Enqueue and candidates, the claim query (`NOT
    gate.paused`), `claim_holds_on` (revision, `discussion.state = 'open'`), `fence_on`, `explain_on`, the deferred
    close trigger (guarded by `open`), the removal trigger. No Rust reader maps reason strings. A successor of a
    reply whose discussion is no longer open cannot occur: the fence needs the turn `active`, and pause and the
    sweep cancel the turns in the commit that ends the discussion.
  - **Reasons as message outcomes.** `room.turn_limit`, `room.deadline`, `room.paused` are per-addressee
    `room_turns` rows on the source message, refused rows without discussion or sequence. Rendering is p05 (plan 05).
  - **B1-R1-S1.** Covered: the sweep cancels every queued and active turn of a due discussion, asserted on the
    non-head turn. A turn admitted for a matched answer sits in its own discussion and expires at its own deadline.
  - **Constants.** `MAX_DISCUSSION_TURNS` and `DISCUSSION_DEADLINE` are duplicated in SQL; tests tie both to the
    Rust values (`room_turn_tests.rs:1676`, `room_turn_e2e_tests.rs:1426`, `:1463`).
- **The "ninth repetition" derivation, challenged:** it holds. In one discussion let an agent have x turns and the
  others o. A turn for it comes from the root human message (once: a message addresses a principal once) or from
  another agent's reply (one reply per turn, self-address dropped, tool-call sends address nobody, a later human
  message opens a new discussion). So x ≤ 1 + o, and x + o ≤ 16 gives x ≤ 8. Eight is reached by a two-agent
  ping-pong; a ninth cannot be. The plan's sentence therefore reduces to "no per-agent cap", which the SQL has (no
  per-agent count) and the cycle test shows (A holds 7 of 16). No plan change needed beyond the recorded derivation.
- **Declared gaps, my view:** deadline at publication (stand-in) — acceptable only with F1 item 3 resolved or
  dispositioned; in-flight effect — accepted, gated; admission can be one pass late on a deadline — accepted, the
  next sweep cancels turn and run; no edit/notification re-enqueue — verified by the two callers of
  `room_enqueue_turns` (`thread/inbound.rs:192` after the redelivery return, `room_reply.rs:304`).
- **Not verified:** the three competing checks in F1 (NOT EXERCISED); behaviour of the sweep under a company lock
  held for long (no timeout; same as the accepted reaper); full lib suite (p06).
- **Outcome: CHANGES REQUIRED (low)** for digest
  `0001a2b10a827b8e9f618984ad71d17119b3045ca1d78351821a370860243aad`. Actionable: `09R-P03-B2-R1-F1` (low,
  verification). Suggestions, non-blocking: `09R-P03-B2-R1-S1`, `-S2`. I found no defect in the B2 code.
- **Process and instruction feedback:** the mapping table with "decisive assertions" and an explicit stand-in line
  made the review fast and is worth keeping. The one recurring miss is F1's class: the gate's "Verification" lines
  are not carried into the batch mapping once later gate rounds amend the decision (also `09R-P03-B1-R1-F2`). A
  line-by-line carry-over, with dispositions, would have avoided both.

## 09R-P03-B2-R2-N1 — correction recheck 09R-P03-B2-R2 (p03 B2 corrections for `09R-P03-B2-R1-N1`)

- **Identity:** 2026-11-26. Reviewer B: Fable 5.2 (`claude-fable-5-2`), effort high; workflow
  `implement-opus-reviewed-2_4`; same session as `09R-P03-B2-R1-N1`, no agents spawned. I edited only the p03 review
  records and wrote my own logs.
- **Artifact:** digest `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`, recomputed with the stated
  `snapshot.sh` command and exclusions at the start and again before replying; HEAD `a2884c8d`, branch `plan08_ph1`.
  Delta over `0001a2b1…3aad`, confirmed by files newer than the R1 manifest: only
  `src/adapters/persistence/room_turn_tests.rs` and `src/adapters/persistence/workflow/room_turn_e2e_tests.rs`.
  Production code, migration and `.sqlx` are unchanged.
- **Coordination:** revision 17, live file identical to the pin `logs/coordination-r17.md`; rechecked before
  replying.
- **Inputs:** TASK "B2-R1 corrections" and the "B2-R2 freeze" line; HANDOFF; manifest
  `logs/09R-P03-B2-R2.evidence.json` (validated: PASS 7, FAIL 1 — the broad pre-correction run with the known
  unrelated `doop_agent_current_preparation_…` failure); R1 note and findings.
- **My checks:**
  - **Executed:** `cargo +1.95.0 test --locked --offline --lib -- rooms::turns room_turn_e2e room_reply::
    --nocapture` → **39 passed, 0 failed**, 132 s (`logs/b2-r2-reviewer-focused-run.txt`). My first attempt omitted
    the database variables and every test panicked at fixture setup in 0.5 s; the log holds only the rerun and says
    so.
  - **Executed:** the two new races and the renamed test six more times → 6/6, 3 tests each
    (`logs/b2-r2-reviewer-new-races-repeat.txt`). Deadline race outcomes over my seven runs: round 0 always the
    sweep; rounds 1–2 split between the sweep and publication after the deadline (successor
    `refused room.deadline`); round 3 always publication before the deadline with the successor swept
    (`cancelled room.deadline`). All three outcomes occurred; the successor's model was never called.
  - **Inspected:** the author's `b2-r2-*` logs — room families 39 passed, stack budget 246 passed at 2 MiB, fmt and
    clippy exit 0, all after the last source write (03:20:49). `b2-r1-new-races-run1.txt` (03:18:53) predates that
    write; the later family run covers both tests. Migration and sqlx-prepare evidence is reused from R1, which is
    sound: no schema or macro query changed, and the new tests use runtime queries.
  - **Read:** both new tests in full, the `LimitRow` struct and `thread_turns`, the rename.
  - **Reused from R1 (production code unchanged):** the code reading, lock-order analysis, authority, consumers,
    the "ninth repetition" derivation, and the clippy allowed-lint listing.
- **Recheck by finding:**
  - **`09R-P03-B2-R1-F1` fixed** (items 1–3). The deadline test discriminates: only the winner can produce each
    state, the match is exhaustive, and the settle condition requires no nonterminal turn, no live run and no open
    discussion. A reply published after the sweep leaves a `cancelled room.deadline` turn with a reply and fails;
    a successor that runs fails on its final state or on the idle listener's call count. The operator-cancel test
    uses the real control path in both start orders and requires both to return. It does not print which side won,
    so I cannot say both orders of commit were observed; the gate asked that each finishes without an error in both
    start orders, which it shows.
  - **`09R-P03-B2-R1-S1` deferred to p05; accepted.**
  - **`09R-P03-B2-R1-S2` adopted in part; accepted.**
- **Observations, no action required:**
  - In the deadline test's last round a successor is queued before the deadline moves. If it were admitted and its
    run reached the model before the next sweep, the idle-listener assertion would fail. That needs the successor's
    intent to settle and a room pass to straddle the update within a few milliseconds, then a run to reach the
    model inside one poll; it did not occur in seven runs. If the test ever flakes there, this is the first place to
    look, and it would be the declared "admission one pass late" case, not a fence failure.
  - Record leftovers: TASK line 3 still says "B2 (03C) in progress"; HANDOFF "State" still says B2-R1 is awaiting a
    result (its "Next" is current); the B2 mapping table has no rows for the two new tests and its first declared
    gap still reads as open (the corrections table and the line under it supersede both).
- **Not verified / gaps carried forward (none blocking):** an effect already executing when a pause commits
  (existing cancel fencing, gated); a removed member's pause (by reading); the sweep under a long-held company lock;
  the broad affected-module command and the full lib suite after B2 (p06); S1's question and the test-file split
  are handed to p05 and p06.
- **Outcome: PASS** for p03 B2 (03C) at digest
  `977fdd1f001205c8b6d94ad79cac9d5d23ed3ebc81d1c5e1916260ab28b7033b`. No open actionable finding from R1 or this
  round; no new findings.
- **Process and instruction feedback:** printing the race outcomes and asserting an exhaustive outcome table made
  this recheck quick to trust; the same shape would suit the operator-cancel test (print which side won). The
  author's coordinator message carried the observed outcomes but no retained log did; a `--nocapture` log in the
  manifest would have kept them.
