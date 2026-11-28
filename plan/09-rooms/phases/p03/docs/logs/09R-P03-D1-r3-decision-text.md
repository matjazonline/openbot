
## Gate 09R-P03-D1 r3 (2026-11-25) — amendments for review 09R-P03-D1-R2-N1

r1 and r2 stand, except where r3 says "replaces".

### F10 → no foreign key from turns to binding revisions (replaces r2 F8's `ON DELETE SET NULL`)

- `room_turns.binding_id`/`binding_revision` are frozen copies with **no foreign key**, like
  `notification_events.room_member_id`. Terminal turns therefore never change when a binding is deleted, and the
  immutability guard needs no exemption.
- Admission joins the binding at the frozen revision. If it is missing, inactive or moved on, the turn is `refused
  room.stale_binding`. Every run still has its own binding foreign key, and a member binding with runs cannot be
  deleted (r2 F8's retained check).
- Order correction: `retire_agent_principal_on` (`agent.rs:626`) runs **before** the demotion that deletes roster rows
  (`:628-637`). When it deletes member bindings, the agent's queued turns may still be `queued`. The demotion then
  cancels them through D1.10. A queued turn admitted in between finds no binding and is refused as stale. An
  active/cancelling turn has a run, so its binding is retained and the deletion is refused.
- Verification (`room_retirement_agent_deletion_`): delete an agent that has `room.busy`, refused and cancelled turns,
  and one still-queued turn. Deletion succeeds; the terminal rows are unchanged and the queued one ends `cancelled
  room.member_removed`.

### F11 → a live author check on every agent-authored room write (replaces r2 F5's "p02 sender roster check")

- `record_workflow_message_on` and the room-turn publication's `record_on` call share one check. For a room
  destination whose message role is `agent`, the author principal's `room_members` row is locked `FOR KEY SHARE`; if it
  is absent the write is refused (`Unauthorized`: the action or publication fails, and no message or delivery is
  written). This is the author half of 09R-C001 r2.
- It covers tool-call `message.send`, non-turn final replies and turn publication alike. `system`-role messages
  have no member author and are not checked.
- With it, the `cancelling` window does not let a removed agent post into the room. Other external effects remain
  fenced only by the run's own cancellation, as r2 states.
- Verification (`room_retirement_removed_agent_send_refused`): remove an agent whose turn run is cancelling; its
  `message.send` into the room is refused and leaves no message. Also run the `room_membership_competing_` variant
  where removal races the send.

### F12 → company lock mode for pause, the room pass and the sweep (replaces r2 F6's `FOR SHARE` for these three)

- Pause/resume, the room pass's `cancel_room_turn_runs_on` and the deadline sweep take the company row `FOR NO KEY
  UPDATE`, as `controls::control` and archive do before cancelling runs (`company_level_authority.rs:114`). This
  avoids two `FOR SHARE` holders deadlocking when either later needs a stronger lock. These three writers serialize
  per company with each other and with controls; they are rare and short, and do no model or provider work.
- Pause's room authority is read under that lock: a person room participant (live grant) or the owner. It takes no
  further company lock.
- Admission, completion and publication keep their existing prefixes.
- Verification (`room_pause_competing_`): two pauses on different threads of one company, and a pause racing the
  room pass. Both finish in both start orders.

### Reason list (amends D1.5)

Add `room.intent_failed` (r2 F4) and `room.no_decision` (r2 S1) to the bounded reason set.
