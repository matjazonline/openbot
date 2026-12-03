# 02 Integration and final verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

Plan 12 works with plan 11's request rules and the rest of the system, and the whole suite passes.

## Checks

1. Every reader of a message's level on both sides of the hop agrees: release, relay row, stamp,
   admission ceiling, history audience, memory ceiling, the asked desk's readers.
2. `channel.call` and relays apply the same allowance to the same pair.
3. The README example runs end to end: Sales writes level-3 content to Finance's agent with a
   level-3 rule; level 5 is refused at send.
4. Final gate: formatting, offline compilation, migrations on a fresh database, the
   database-backed suite, and `scripts/stack-budget.sh`.
