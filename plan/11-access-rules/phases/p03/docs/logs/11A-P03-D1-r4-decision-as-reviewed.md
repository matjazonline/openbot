## Gate 11A-P03-D1 revision 4 (delta on revision 3)

r4 (2026-12-03) answers B's `11A-P03-D1-R3` (F1 low, S1). Revisions 3 and 2 stand except where this replaces them.

- **R3-F1, `message.send` for every origin (replaces r3's R2-F3 scope).**
  1. The write predicate is in `send_target_on` for every origin, the agent tool and the workflow step alike.
  2. The sender is the message's author when it is an agent. For a system author (a step-origin send with no agent
     address), the predicate is: a public desk; or, for `kind='desk'`, a non-NULL `request_allowance` with a NULL
     sender and the run's asking unit (so the same-unit and rule arms apply, the principal arms do not); a room is
     refused. D1.3 accepts a NULL sender for exactly this: its principal arms are skipped. A run with no channel and no
     agent has no asking unit, so a system author reaches public desks only.
  3. `RouteCheck::Channel` rechecks the same predicate at publication (`recheck_routes_on`), so a reviewed message
     whose rule was removed while it waited for approval is refused at publication, as a route that stopped existing
     is today.
  `request_relay_` gains: a step-origin send by an agent author; a system-authored send to the run's own unit's
  members-only desk (accepted) and to another unit's (refused without a rule, accepted with one); a publication
  recheck after the rule's removal (refused).
- **R3-S1.** `request_relay_` gains a forged `asking_unit_id` insert refused by `message_internal_relay_guard` (the row
  guard is its only tenant proof, `src/adapters/persistence/AGENTS.md`). D1.8 adds `docs/rooms.md` and
  `docs/agent-authoring.md` (the send rule). The 03 document's `request_level_` line now names only the call parts.

