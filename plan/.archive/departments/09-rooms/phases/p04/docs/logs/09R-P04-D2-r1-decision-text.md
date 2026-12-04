# Gate 09R-P04-D2 r1 — B2 (04C goals, archive and deletion) decisions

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
  triggers: `BEFORE UPDATE OF goal_unit_id WHEN (OLD.goal_unit_id IS NULL)` runs the existing
  `guard_goal_unit_insert` (live goal, unit `FOR SHARE`); `… WHEN (OLD.goal_unit_id IS NOT NULL)` runs the existing
  `guard_goal_unit_fixed`. So it is set once, to a live goal, and never changes.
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
- **Rollups and trails** are unchanged: they read `workflow_runs.goal_unit_id`, which every room run now records
  through the discussion. Goal visibility stays the 08 rule (goal access), never the room roster; trail rows expose
  run metadata only, never room message bodies.

## D2.2 Open work covers room turns and open discussions

`open_work_on` (and so the refusal count and the post-cancel recheck) counts:

1. unfinished runs on the subtree's channels, rooms included, or recording a subtree goal (unchanged);
2. **open discussions** on subtree rooms;
3. **open discussions whose `goal_unit_id` is in the subtree**, wherever their room is.

Queued, active and cancelling turns always belong to an open discussion or to an unfinished run (every stop path —
token refusal, deadline, pause, member/initiator removal — cancels the discussion's queued/active turns, and a
discussion closes at commit once none is left), so (1)+(2)+(3) cover them, including an active turn whose run
succeeded but whose reply is not yet published (its discussion is still open). A finished discussion is
`closed`/`expired`/`exhausted`/`cancelled` and never counts; the deadline sweep bounds how long one stays open, so
no discussion blocks an archive forever. `elsewhere` (not cancellable) adds the open discussions of item 3 whose room
is outside the subtree, as 08 does for uncovered goal runs: archive never stops another department's room.

**Serialization (no new lock).** Archive takes the company row `FOR NO KEY UPDATE` (`lock_team`), then the subtree's
units, then every subtree channel's gate exclusive with a `settings_revision` bump. Every room writer that can make
new open work already takes one of those first: turn admission, publication (successor enqueue in
`room_reply::continue_on`), pause, token refusal and the deadline sweep take the company row; the inbound human
enqueue takes the room's gate shared and rechecks its settings revision. So each either commits before the archive
reads open work (and is counted) or runs after it and sees the archived unit.

## D2.3 Cancel-and-archive ends room work too

With `OpenWork::Cancel` and everything cancellable: cancel the runs as today (roots, then recorded channel-call
children; each terminal in the archive transaction), then the subtree rooms' turns still `queued`/`active` with
`cancel_room_turns(…, 'unit.archived')` (after the runs, so an active turn whose run is now terminal goes straight to
`cancelled`), then those rooms' open discussions → `cancelled`/`unit.archived`. The recheck then requires zero of
(1)–(3). Refusals keep 08's shape: >64 runs, a native MCP call, or anything `elsewhere` (now including other rooms'
open discussions on the goal) makes the archive not cancellable.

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
- `room_archive_competing_` (two connections, barrier, both orders): archive vs inbound human enqueue; archive vs
  successor publication; archive vs admission of a queued turn — exactly one of {archive refused/cancelled the work,
  the work was refused `unit.archived`}, never queued work on an archived unit.
- `room_lifecycle_`: refuse with open discussion (count includes it) and with a goal discussion elsewhere
  (`cancellable=false`); cancel-and-archive cancels queued/active turns and discussions (`unit.archived`) and runs;
  archived room refuses enqueue, successor, pause/resume, messages, roster, settings; restore does not replay and keeps
  pause; membership retirement; goal delete refused with a discussion goal; full company teardown.
- Regression families: `unit_archive_`, `department_archive_`, `goal_`, `room_` (nonzero counts), `scripts/stack-budget.sh
  --offline -- room_`.
