# 01 Carried level

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

A message from an agent run to another agent's address or to a desk carries content up to the
lowest of the sending run's ceiling and the request allowance, arrives labelled at its level, and
the run it starts reads up to the lowest of the sender's ceiling, the allowance and its run-as
person's level, in every step that reads by level. Implements the [README](README.md) decisions.

## Batch 01A Send

1. **Release destination of a relay target.** In the release rule, a recipient that is an internal
   relay target of the sender's company (an agent's address, or a desk) resolves to
   `min(sending run's ceiling, request_allowance(sender, asking unit, target unit))`, with no
   allowance counting as level 0. Every other recipient, and the thread's people, keep their rule;
   the destination stays the lowest over all of them.
2. **Refusal.** Content above that destination is refused at send, synchronously to the sending
   run, with `request.above_level` naming the content level and the limit. The other release
   refusals keep their codes.
3. **Exactness** follows the existing release rule.

## Batch 01B The relay carries the level

1. `message_internal_relays` gains `content_level`, `content_exact`, `sender_ceiling` and
   `allowance`, written by `prove_internal_relay` from the source message and the sending run.
2. The relay row guard proves them: the level equals the source message's, and it is at most
   `min(sender_ceiling, allowance or 0)`; for a system relay all are NULL.
3. The stored copy on the asked side is stamped at the carried level (a relay stamp source in
   place of `MessageStampSource::Public`), so readers of the asked desk need that clearance.
4. One allowance per relayed leg: when one message relays to several targets, each leg records
   its own allowance, and the message's level must fit each leg it is delivered on.

## Batch 01C The asked run

1. `admission_levels_on`, message arm: when the trigger message has a relay row from an agent
   sender, ceiling = min(sender_ceiling, allowance or 0, run-as person's level, the audience of
   the people on the thread when there are any); content = the carried level. Content above the
   ceiling (the run-as term, unknown at send) is the admission refusal, renamed
   `request.above_level` with both levels.
2. The audience exception a call child has, keyed on the relay row of the run's trigger:
   `destination_level_on` and the history audience (`agent_history/frozen.rs`) use the relay
   ceiling, so the run's agent steps and memory tools work above level 0.
3. Children of that run inherit as children do today.

## Batch 01D Docs

`docs/inter_channel_agent_communication.md` (levels on relays, one-way), `docs/custom_tools.md`
(`request.above_level` on messages), `docs/agent-builder-context.md`.

## Focused checks

- `relay_level_send_`: content up to the limit is accepted, above it refused with
  `request.above_level`; mixed external and relay recipients take the lowest; no rule (a public
  desk, an open agent) limits to 0.
- `relay_level_carry_`: the relay row carries level, exactness, sender ceiling and allowance; the
  guard refuses a forged level; the stored copy is stamped at the level; a person below it cannot
  read it.
- `relay_level_run_`: end to end on an agent-only thread: the asked run reads knowledge above 0,
  runs an agent step, uses a memory tool and replies internally on its desk; the run-as term
  refuses at admission with `request.above_level`.
- `relay_level_competing_`: a rule lowered between send and relay commit refuses the leg or
  carries the old allowance, in both orders.
- Same-unit agents exchange content above 0.
