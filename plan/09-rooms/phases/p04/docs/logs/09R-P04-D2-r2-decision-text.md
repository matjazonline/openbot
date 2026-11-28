# Gate 09R-P04-D2 r2 — B2 (04C goals, archive and deletion) decisions

r2 answers review `09R-P04-D2-R1` (`-F1` cancel order, `-F2` lock trace and verification, `-S1` optional):
D2.3 rewritten (turns before runs, three turn shapes, pending replies); D2.2 carries the publication lock trace and
the stop-path wording; D2.1 adds the insert guard, the delete guard and the two-goal note; verification adds the
competing stopper pairs, the real inbound race and the batch checks. D2.4–D2.6 unchanged.

> **No backward compatibility.** The init migration is edited in place and the database reset.

Requirements: `plan/09-rooms/04-scopes-budgets-and-lifecycle.md` batch 04C items 1–3 and its focused checks
(`room_goal_`, `room_archive_competing_`, `room_lifecycle_`). Investigation: `logs/investigation-goals-archive.md`.
Base artifact: B1 accepted at `6543a621…c265` (COORDINATION r21; no notice targets p04).

Gated because D2.1 adds a schema column with an immutability rule and D2.2–D2.4 change the archive's open-work
protocol (a concurrency protocol spanning rooms, admission and department administration).

## D2.1 A discussion carries one goal lineage

- **Schema.** `room_discussions.goal_unit_id uuid NULL`, FK `(company_id, goal_unit_id) → departments ON DELETE
  RESTRICT` (as `workflow_runs`/`threads`). Inserted NULL (`room_enqueue_turns` does not resolve goals: the inbound
  path holds a shared channel gate and must not take unit locks, which archive takes before the gates). Two
  triggers reuse the 08 functions: `BEFORE INSERT` and `BEFORE UPDATE OF goal_unit_id WHEN (OLD.goal_unit_id IS
  NULL)` run `guard_goal_unit_insert` (live goal, unit `FOR SHARE`); `… WHEN (OLD.goal_unit_id IS NOT NULL)` runs
  `guard_goal_unit_fixed`. So it is set once, to a live goal, and never changes. The goal-unit delete guard
  (`department/lifecycle.rs` "recorded goal") also names `room_discussions`, so the message, not the FK, refuses.
- **Resolution.** `GoalSources` gains `discussion: Option<GoalCandidate>`; `goal_of` order becomes rerun → parent →
  **discussion** → thread → chain, with 08's fall-through (an archived or no-longer-goal candidate counts as none).
  Persistence `GoalOrigin` gains `discussion: Option<Uuid>`; `admission_write` fills it from the room-turn claim's
  `room_turns.discussion_id` (the only admission with an `AdmissionClaim::RoomTurn`), and `resolve_on` reads that
  row's `goal_unit_id` with the other inherited goals and share-locks it with the other candidate units.
- **Freeze.** In the same admission transaction, after the run insert (whose own insert guard has accepted the
  goal): `UPDATE room_discussions SET goal_unit_id = $goal WHERE … AND goal_unit_id IS NULL AND $goal IS NOT NULL`.
  The first admitted turn that records a goal freezes it; every later turn of the discussion inherits it ahead of the
  room's unit chain. Admissions already serialize on the company row (`FOR NO KEY UPDATE`), so two first turns of one
  discussion cannot both freeze.
- **What cannot choose a goal.** Mentions, model output and successor intents carry no goal field; a successor's
  turn gets the goal only through its `discussion_id`. A new human request opens a new discussion (NULL goal), so it
  follows 08 exactly: thread goal (room threads have none) then the room's chain, archived goals skipped.
- **Kind change.** 08 allows goal → standing with recorded runs; a discussion whose goal stops being a goal falls
  through to thread/chain for later turns (as a child of such a parent does in 08). Its recorded goal stays.
- **Two goals in one discussion (R1-S1, accepted as 08's rule).** "No goal" is not frozen: a discussion whose first
  turns resolved none records the first goal a later turn resolves (after a tree change: a unit made a goal, the room
  moved). Together with the kind-change fall-through, one discussion's runs can record two goals only after the tree
  changed mid-discussion (at most its 15-minute deadline), exactly as an 08 child's run can differ from its
  parent's. Freezing "none" as authoritative was rejected: it would need a second column and would make room runs
  the one place where a live goal above the desk is ignored.
- **Rollups and trails** are unchanged: they read `workflow_runs.goal_unit_id`, which every room run now records
  through the discussion. Goal visibility stays the 08 rule (goal access), never the room roster; trail rows expose
  run metadata only, never room message bodies.

## D2.2 Open work covers room turns and open discussions

`open_work_on` (and so the refusal count and the post-cancel recheck) counts:

1. unfinished runs on the subtree's channels, rooms included, or recording a subtree goal (unchanged);
2. **open discussions** on subtree rooms;
3. **open discussions whose `goal_unit_id` is in the subtree**, wherever their room is.

Queued, active and cancelling turns always belong to an open discussion or to an unfinished run: a discussion stop
(token refusal, deadline, pause, initiator removal) cancels all of its queued/active turns in the same transaction;
an agent member's removal cancels that member's turns and leaves the discussion to the close trigger; and the close
trigger closes a discussion at commit once nothing is queued/active/cancelling. A `cancelling` turn's run is
unfinished. So (1)+(2)+(3) cover every pending turn, including an active turn whose run
succeeded but whose reply is not yet published (its discussion is still open). A finished discussion is
`closed`/`expired`/`exhausted`/`cancelled` and never counts; the deadline sweep bounds how long one stays open, so
no discussion blocks an archive forever. `elsewhere` (not cancellable) adds the open discussions of item 3 whose room
is outside the subtree, as 08 does for uncovered goal runs: archive never stops another department's room.

**Serialization (no new lock).** Archive takes the company row `FOR NO KEY UPDATE` (`lock_team`), then the subtree's
units, then every subtree channel's gate exclusive with a `settings_revision` bump. Every room writer that can make
new open work already takes one of those first:
- company row: turn admission, the rig/Jev reservations, completion and lease operations, pause, token refusal, the
  deadline sweep, and reply publication. The publication trace (which the investigation log missed when it said
  successor enqueue "takes none of the archive's locks"): `publish_final_reply` → `lock_run_on`
  (`channel_reply_publish.rs:78`) → `prelock_reply_on` → `authorize_run_with_locks` (`action_account_hints.rs:496`)
  → `authorize_person_with_locks` (`authority.rs:80-82`, `SELECT user_id FROM companies … FOR NO KEY UPDATE`), all
  before `room_reply::continue_on` queues successors;
- the room's channel gate shared plus the `settings_revision` recheck: the inbound human commit
  (`thread/inbound.rs:153, 239, 252-285`). So each either commits before the archive
reads open work (and is counted) or runs after it and sees the archived unit.

## D2.3 Cancel-and-archive ends room work too (r2: turns before runs)

With `OpenWork::Cancel` and everything cancellable, in the archive transaction, after the open-work read:

1. `cancel_room_turns(…, 'unit.archived')` over the subtree rooms' `queued`/`active` turns, then their open
   discussions → `cancelled`/`unit.archived` (the order pause and the sweep use: `room_turns.rs` `pause_on`,
   `expire_discussion_on`);
2. the runs as today (`CANCEL_SET` roots, then recorded channel-call children; `cancel_for_archive_on` makes each
   terminal in the transaction);
3. the recheck requires zero of (1)–(3) of D2.2.

The three turn shapes end as follows:
- `queued` → `cancelled`/`unit.archived` in step 1;
- `active` with an unfinished run → `cancelling`/`unit.archived` in step 1; step 2 cancels the run and
  `settle_room_turn_from_run` moves `cancelling` → `cancelled`, keeping the reason (it rewrites the reason only of
  turns still `active`);
- `active` whose run already succeeded (a reply decision not yet published) → `cancelled`/`unit.archived` in step 1
  (`cancel_room_turns`' CASE on the finished run). The pending publication later takes the company row, finds the
  room's unit archived and is refused as an archived desk's is (routing/`takes_traffic`); its decision ends
  `failed`, which settles nothing because the turn is no longer `active`; no message and no successor (the
  discussion is `cancelled`, and `room_enqueue_turns` also refuses `unit.archived`).

Lock order: turn rows are locked before run rows here, while pause locks the active run before `room_threads` and
the turns. Both hold the company row first, as does every writer that locks a run and then its turn (completion,
lease, guard failure, operator cancel), so the two orders never meet without the company row between them.
Refusals keep 08's shape: >64 runs, a native MCP call, or anything `elsewhere` (now including other rooms' open
discussions on the goal) makes the archive not cancellable. Such a discussion blocks the archive until it ends (at
most its 15-minute deadline, or at once if a member of that room pauses the thread), as an 08 goal run elsewhere
does.

## D2.4 An archived owning unit refuses all new room agent work

- `room_enqueue_turns` reads the room's unit (plain read: the successor caller holds the company row; the inbound
  caller is protected by the gate/revision recheck and must not lock units). Archived → `closed_why :=
  'unit.archived'`, so both callers record refused turns and queue nothing.
- `pause_on` (pause and resume): after the authorization check, an archived room unit returns
  `AppError::UnitArchived` (exact: it holds the company row).
- Already covered and kept (regression-tested): messages (routing / `takes_traffic`), roster and room settings
  (`prelock_room_owner_on`, `channel_edit`), member reply config, bindings, turn admission
  (`refuse_archived_desk_on`, `guard_run_unit_active`). Reading existing authorized history is unchanged.

## D2.5 Restore never replays

After any committed archive no subtree room has an open discussion or queued turn (D2.2 refuses them, D2.3 cancels
them), and `restore_department_on` touches neither turns nor `room_threads.paused`. A restored room starts work only
from a new human request; a thread paused before the archive is still paused after the restore.

## D2.6 Unchanged

Principal retirement (room membership deletion revokes access and cancels work, D1.10 of p03) and the delete guards:
a goal unit with recorded work cannot be deleted (runs record it whenever a discussion does, and the new FK refuses
the same); room/channel delete keeps the retained-history check; company teardown cascades (verified by test).

## Failure modes

- A follow-on turn whose discussion goal was archived: impossible while the discussion is open (D2.2); if it became a
  standing unit, the turn falls through (D2.1).
- Archive racing a publication that would queue successors: company row orders them; if publication is first the
  archive counts the new discussion work, otherwise the publication finds its turn cancelled (ownership lost) or the
  room archived (`unit.archived` refusal) and queues nothing.
- Archive racing an inbound human request: gate exclusive + revision bump; the request is refused `unit.archived` or
  counted.
- Archive racing admission of a queued turn: company row; admission after archive sees the turn cancelled (or the
  unit archived) and admits nothing.

## Affected contracts and callers

`open_work_text` (`application/app_error.rs:310-320`) says "unfinished run(s) or agent discussion(s)" (R1-S1).
`goal_of`/`GoalSources` (all callers: `goals::resolve_on`, `goals_tests.rs`); `GoalOrigin` (built in
`admission_write.rs:21`, `children.rs:532` — children keep `discussion: None`); `open_work_on`/`archive_department_on`
and `AppError::UnitArchiveOpenWork` counts (UI copy unchanged); `room_enqueue_turns`; `pause_on`; schema
(`room_discussions`). No HTTP shape changes.

## Verification plan (focused; full gate at p06)

- Unit: `goals_tests` — discussion precedence, fall-through when not live.
- `room_goal_`: first turn freezes the discussion goal; a follow-on turn after the room is moved under another goal
  still records the discussion goal; a new human request in the same thread resolves afresh; a model mention cannot
  change it; the column cannot be rewritten (trigger); rollup counts room runs under the goal; a goal viewer who is not
  a room member gets no room message content from the trail.
- `room_archive_competing_` (two connections, both orders, the held side proven blocked before it is released):
  - archive vs the **real inbound commit** (`ThreadUseCases::ingest_canonical`): archive held open after its gates →
    the ingest waits, then is refused (`Superseded`, re-routed, refused as archived) and stores no turn or
    discussion; ingest first → archive-refuse reports the discussion in its count, archive-cancel cancels it
    `unit.archived`; plus a concurrent loop of both on separate tasks asserting the invariant (archived ⇒ no open
    discussion or queued turn on the room);
  - archive vs successor publication; archive vs admission of a queued turn;
  - cancel-and-archive vs the deadline sweep and vs pause (R1-F2.2): each discussion and turn ends with exactly one
    reason (`unit.archived`, `room.deadline` or `room.paused`), never rewritten, and the archive commits either way.
  Every pair: never queued work on an archived unit.
- `room_lifecycle_`: refuse with open discussion (count includes it) and with a goal discussion elsewhere
  (`cancellable=false`); cancel-and-archive cancels queued/active turns and discussions (`unit.archived`) and runs;
  archived room refuses enqueue, successor, pause/resume, messages, roster, settings; restore does not replay and keeps
  pause; membership retirement; goal delete refused with a discussion goal; full company teardown.
- `room_lifecycle_` also: the three turn shapes of D2.3 end with `unit.archived`; the held reply is not published
  and queues no successor.
- Regression families: `unit_archive_`, `department_archive_`, `goal_`, `room_` (nonzero counts), `scripts/stack-budget.sh
  --offline -- room_`.
- Batch checks (R1-F2.4): `cargo +1.95.0 fmt --check`; `check --offline --all-targets`; clippy `--all-targets`
  (only pre-existing sites); `sqlx prepare --check -- --lib` (serialized with offline builds); migration from an
  empty database (init edited in place, scratch DBs reset); `scripts/stack-budget.sh --offline -- room_`.

## Not verified at r1, answered

- Moving a unit under an archived parent: refused by 08 (`department/lifecycle.rs:223`, `active(lock_parent_on(…))` on a changed parent) —
  regression-tested in `room_lifecycle_` only through the archived-room refusals, not changed.
- Retention deleting a run while its discussion remains: discussions reference no run; the goal FK references the
  unit, and the delete guard names discussions, so retention is unaffected.
