# 12 Relay levels: messages between agents carry their level

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: proposed, 2026-12-03, from the user's decision on review `11A-P03-D1-R1-F1` of
[11-access-rules](../11-access-rules/README.md). It follows plan 11 and needs its request rules
(`request_allowance`, the relay's asking unit). This is an implementation plan; nothing here is
implemented by these documents.

File anchors are on branch `plan08_ph1` with plan 11 p01–p02 accepted and uncommitted
(2026-12-03). Lines move; re-trace every anchor with Trail before implementation.

## Why

An agent writes to another agent's address or to a desk through the internal relay. Today such a
message can hold public text only, in any unit:

- The sender's release rule treats a platform address as a recipient with no reader, so content
  above level 0 is refused at send (`knowledge_message.sql` receivers `email` and `thread`;
  `adapters/persistence/workflow/knowledge_release.rs` `destination`, refusal `KnowledgeRelease`).
- The relayed copy is stamped public (`adapters/persistence/thread/inbound.rs`,
  `MessageStampSource::Public`), and the relay carries no level (`InternalRelayMail`,
  SQL `internal_relay_source`).
- A run admitted by the relayed message is a root run on a thread with no person on it. Its
  ceiling is that thread's audience, level 0 (`workflow/knowledge.rs` `admission_levels_on`), and
  so are its history audience (`workflow/agent_history/frozen.rs`) and its memory read ceiling
  (`workflow/memory_steps.rs`, `destination_level_on`). Only a `channel.call` child has an
  exception (`call_ceiling_on`).

Plan 11 decided that a request reads no higher than the asked unit allows (decision 2) and that
level is the label that travels with content (decision 4). For `channel.call` both hold after
plan 11 p03. For plain messages the user chose, on 2026-12-03, that they carry their level too:

> An agent may put content in a message to another agent or desk up to the lowest of its run's
> ceiling and the request allowance. The message arrives labelled at its level, and the asked run
> reads up to the lowest of the sender's ceiling, the allowance and its run-as person's level.

A relayed message stays one-way: a reply to it is an internal entry on the asked desk, and a relay
back along the chain is refused as a cycle. Ask-and-answer stays `channel.call`.

## Intended behavior

> A Sales agent, working a quote at level 3, writes to Finance's agent: "Customer 42 is
> negotiating a 40k deal; prepare the credit file." Finance's rule lets Sales ask up to level 3.
> The message arrives on Finance's side labelled level 3, readable by Finance people cleared to
> level 3. Finance's agent runs at up to level 3 and prepares the file inside Finance.
>
> The same message with level-5 detail is refused when the Sales agent sends it, with
> `request.above_level` naming level 5 and the limit 3.

The same holds inside one unit: two agents of the same unit exchange content up to the sender's
ceiling and the receiving run-as person's level, because the allowance there is the top level.

## Decisions (user, 2026-12-03)

1. **A relayed message carries its level**, up to min(sender run's ceiling, request allowance).
   Recorded on review `11A-P03-D1-R1-F1`, option (c), with "add a plan".
2. **One-way.** No answer path is added; `channel.call` is the answer path.

## What does not change

- The request rules, the allowance, and who may write to whom (plan 11 p03).
- External recipients, person senders, public ingress.
- `channel.call` levels (plan 11 p03).
- The release rule for every recipient that is not an internal relay target.

## Documents

1. [Carried level](01-carried-level.md)
2. [Integration and final verification](02-integration-and-final-verification.md)
