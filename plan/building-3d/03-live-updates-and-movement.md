# 03 Live updates and movement

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

The open floor follows real work within about a second, over one stream, and the hallway is never
still. Movement that means something looks different from movement that is decoration. Third of
four batches; see the [README](README.md).

## Where it stands

- Triggers call `pg_notify` when a run, message, attention item or notification changes.
  `run_mailbox_event_listener` (`src/infra/events.rs`) holds the one `LISTEN` connection and
  republishes each as a `MailboxEvent` on an in-process broadcast.
- `WorkflowRunChanged` carries the company, the run and its target desk or inbox. A reconnect of
  the listener publishes `Resync`.
- `wake_ups` (`src/adapters/http/routes/live_updates.rs`) filters after authorization and turns
  broadcast lag and `Resync` into `Wake::Lagged`. `run_counts_stream`
  (`src/adapters/http/routes/ui_run_counts.rs`) is the closest existing stream to copy.
- The Departments workspace polls every 30 seconds. That stays for Map and Directory. The Building
  view does not poll: its stream, rechecked every 30 s, keeps the floor current
  (`05-review-fixes.md` 05A.5, 05B.3).

## Batch 03A One stream for the building page

1. Add one server-sent event route for the Building view. The company and the open floor are in
   its URL. Changing floor reconnects with the new URL, as the mailbox does for a thread.
2. Add a wake filter beside `run_count_wake_ups`: run changes of this company whose target is a
   desk on the open floor.
3. **Events are hints.** On a wake the stream re-reads the changed desks through the batch 1
   projection, under the viewer's authority at that moment, and sends the result. It never forwards
   a notification payload.
4. **Filter on the server, twice**: by what this viewer may know, always, and by what this view
   asked for. The browser filters nothing; it routes named events to the scene:
   - `desk`: one desk's open-work states and which of its seats are active.
   - `floor`: the whole floor projection, sent on `Wake::Lagged` and when a re-read shows that the
     viewer's access or the floor's desks changed.

   *Amended by `05-review-fixes.md` 05A.1, 05A.3:* the stream keeps a mirror of the document the
   browser holds and compares every read with it. A wake reads only the open floor's work and sends
   a `desk` event for each drawn desk that differs from the mirror, whichever desk woke it. A lag or
   `Resync` sends `floor` unconditionally; the first frame, a changed access key and the recheck read
   the whole projection and send `floor` when its structure, or anything `desk` events cannot
   carry, changed.
5. **Coalesce.** Collect wakes for 250 ms and send one `desk` event per changed desk. More than
   `FLOOR_RESYNC_AFTER` (20) changed desks in one window sends one `floor` event instead.

   *Amended by `05-review-fixes.md` 05A.2, 05A.5:* wakes no longer carry a desk set. One scheduler
   (`RefreshScheduler` in `live_updates.rs`, shared with the run counts) starts a read at the later
   of 250 ms after the first wake of a batch and 250 ms after the previous read finished, and runs a
   full read every 30 s without any wake. More than 20 differing drawn desks in one read still send
   one `floor` event.
6. A viewer who does not inspect any department on the floor gets a stream that sends structure
   resyncs only. A viewer who loses access to the company loses the stream as existing streams do.
7. Changes of structure (a new department, desk or member) raise no notification today. They
   appear on reload and on the next `floor` resync. Add no trigger for them in this plan.
8. Do not change any other page's stream (decision 8). The building page then holds two
   connections: the shell's run counts and its own.

## Batch 03B What the lights mean

1. **A desk** shows its open work by `ThreadActivity`: queued and working as a lit screen, awaiting
   review as a paper stack with an amber light, needs attention as a red light. Waiting on
   something else shows nothing special. *Amended by `05-review-fixes.md` 05C.4:* there is no
   failed mark; the building shows open work only, and terminal runs are not shown.
2. **A seat** lights when an open run on its desk uses a workflow version that includes its agent.
   This is per run, not per step: a run that uses two agents lights both seats for as long as it is
   open. The legend says "at work on this desk", not "typing now".
3. **Far zoom**: a storey's windows light in proportion to the agents working on that floor.

## Batch 03C Movement

Everything here runs in the browser from the floor projection and the events. The server sends no
positions.

1. **Errands, which mean something.** When a desk on the floor gains work whose run was started by
   a run on another desk of the same floor, an agent figure carries an envelope along the hallway
   from the first office to the second. If the origin is not on the floor or not known from the
   projection, the envelope arrives from the lifts. An errand never passes through a wall: figures
   walk the hallway and enter by the door.
2. **Idle wandering, which means nothing.** An agent with no lit seat may leave a seat, walk to the
   water cooler, a plant or the lounge, and return. Chosen at random, at a low rate.
3. **Outside workers, which mean nothing.** Cleaners, couriers and maintenance workers enter from
   the lifts, walk the hallway, stop at fixed points and leave. They never enter an office and
   never stand for a member of the company (decision 3).
4. **Company people do not move.** They stand in their office, on their idle clip.
5. **Keep the two kinds apart.** Only errands carry an envelope and only real work lights a desk or
   seat. Decoration never uses those marks, so a glance cannot mistake it for work.
6. At most `MOVING_FIGURE_LIMIT` figures move; errands take priority over decoration. With reduced
   motion, no figure moves and an errand is shown as a brief mark on the receiving desk.

## Focused checks

- Stream tests beside the existing ones in `live_updates.rs` and the run-counts route: a run on a
  desk of the open floor wakes the stream; a run on another floor, on an inbox or in another
  company does not; lag and `Resync` send `floor`; a burst is coalesced; a viewer who does not
  inspect a desk never receives its work; a viewer whose access is removed mid-stream receives a
  `floor` event without that desk's work and no later `desk` event for it.
- Browser test: an injected `desk` event flips the reported state of that desk and seat and nothing
  else; a `floor` event replaces the floor and keeps camera and selection; with reduced motion no
  figure position changes over time.
- Unit tests of the browser path-finding on a fixed floor: every errand path stays on hallway and
  door cells.
