## Gate 11A-P03-D1 revision 3 (delta on revision 2)

r3 (2026-12-03) answers B's `11A-P03-D1-R2` (F1–F3 low, S1). Revision 2 below stands except where this section
replaces it.

- **R2-F1, the deferred guard at COMMIT (D1.6 addition).** A rule removed between the relay commit's checks and its
  `COMMIT` makes `message_internal_relay_target_guard` fail at commit. That failure is mapped, next to
  `message_internal_relay_guard` (`thread/inbound.rs`), to the superseded outcome, so the relay is routed again and
  then refused by routing under the new rule. Order: checks → removal commits → relay `COMMIT` fails the guard →
  re-route → refused. Added to `request_competing_`.
- **R2-F2, the asking unit's key (replaces D1.5 "Relay row" FK).** `message_internal_relays.asking_unit_id` has **no
  foreign key**. A deleted unit leaves an id that names no unit; `request_allowance` returns NULL for a missing unit
  (D1.3), so later uses refuse — the outcome `SET NULL` aimed at, with no update of a guarded row (the row guard
  refuses every update, and unit deletion must not trip it). Department ids are never reused. Test: delete a unit that
  has relayed (succeeds; a later use of the relay refuses). `docs/inter_channel_agent_communication.md` joins D1.8 (its
  two admission rules change).
- **R2-F3, `message.send` to a channel (D1.5 addition).** The agent tool `message.send` with a channel destination
  (`workflow/message.rs` `send_target_on`, today: the channel exists) applies the same write predicate as a relay from
  that agent, with the run's asking unit: a public desk accepts; a members-only desk needs the agent's `participate`
  grant or, for `kind='desk'`, a non-NULL allowance; a room needs its roster (grant). A refusal is the tool's existing
  unavailable-destination error, naming nothing new. 03B.2 reads as covering it; the invariant "an agent reaches
  another unit's … members-only desk … only through the allowance" now holds for it. `request_relay_` gains the
  `message.send` cases (members-only desk without and with a rule; a room not on the roster).
- **R2-S1.**
  - `still_authorized_on` runs at consume only (its one caller is `consume_on`); "launch" in r2 means call start,
    which `target_on` covers.
  - `hold_principal_settings` runs before `authenticate_on` today. The commit now authenticates first (a plain read:
    `internal_relay_source` takes no row locks), right after the company `FOR KEY SHARE`, and every later check
    (`hold_principal_settings`, `validate_targets_on`) uses its asking unit.
  - A NULL or missing asking unit for an agent sender refuses outright (D1.3: missing unit → NULL), including the
    principal arms.
  - D1.2's bound: the requested level is at most the actor's own, whatever the current level (owner unbounded). A
    level-5 manager may lower a rule from 9 to 5 or below, not to 7.
  - The 03 document's `request_level_` line keeps the moved clause; a note there points to plan 12 (done with the
    Batch 03C note).

