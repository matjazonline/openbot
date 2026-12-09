---
title: Chat link codes keep settled challenges for a day and are burned before any identity lock
author: Mac02
date: 2026-12-08
branch: main
cost: { minutes: 168, tokens: 1409975 }
id: l-5207fe0e
scope: repo
status: active
src: agent
touches:
  - plan/fix-commits/03-8e73f7f0-external-event-triggers.md
  - plan/fix-commits/01-56f108ab-workplace-messaging.md
  - plan/fix-commits/02-4db92462-saas-integration-catalog.md
  - plan/fix-commits/COORDINATION.md
  - plan/fix-commits/phases/p01/docs/TASK.md
  - src/domain/entities/transport/identity_link.rs
  - src/adapters/persistence/participant/link_code.rs
  - plan/fix-connections/01-chat-approval-cards-and-agent-replies.md
  - src/adapters/persistence/thread/inbound.rs
  - src/adapters/persistence/thread/message.rs
---

## Decided
- A member links a Slack, Teams or WhatsApp account by sending a one-time code, alone, in a 1:1 chat with the bot. Only the code's SHA-256 digest is stored.
- A code seen anywhere others can read it is burned, never redeemed: a shared channel, a sentence, an edit, an email, a composer post, a decision comment or feedback.
- Starting a new code replaces the member's open one. A partial unique index allows one open challenge per member and installation.
- Settled challenges (linked or burned) are kept for a day before deletion. That way a provider redelivery or a retried redemption still finds the challenge it consumed and answers "linked" again, instead of "no open challenge".

## Tried and ruled out
- Deleting every earlier challenge when a new code is issued. The test that issues several codes in a row failed: earlier burned rows vanished, and a retried redemption of a consumed code could no longer be told apart from an unknown code.

## Watch out
- Lock order is the challenge row first, then the chat identity's advisory key.
- The inbound commit burns codes as its very first statement, before it takes any identity lock. The redeem path holds the challenge row and then wants the identity key, so a burn placed after identity locks can deadlock against it.
- The burn in the shared message insert is a second pass. For inbound mail it only meets rows already settled in the same transaction.
- Slack inbound events are stored under `slack-ev:{event_id}`, not the bare event ID. Tests that look up `inbound_events` by key need the prefix.

In the code:
- src/adapters/persistence/participant/link_code.rs (start_on, redeem_on, burn_exposed_link_codes_on)
- src/adapters/persistence/thread/inbound.rs (commit_on: the burn comes first)
- src/adapters/persistence/thread/message.rs (insert_canonical_message: the second-pass burn)
- migrations/20260817000000_init_schema.sql: chat_identity_link_challenges_owner_idx (partial unique index on open rows)
