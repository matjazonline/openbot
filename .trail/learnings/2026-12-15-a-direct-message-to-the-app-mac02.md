---
title: "A direct message to the app in a conversation with no binding is refused, because no reply could reach it"
author: Mac02
date: 2026-12-15
branch: review-code
cost: { minutes: 44, tokens: 569524 }
id: l-9c3ee441
scope: repo
status: active
src: agent
touches:
  - src/adapters/protocols/slack/ingress.rs
  - src/adapters/protocols/teams/ingress.rs
---

## Decided
User, 2026-12-15 (fix-review 2.5): a Slack DM or Teams personal chat with the app that no channel binding covers admits no run. Before, a verified member's DM was routed to an `@slug` or their own direct address and a run was admitted, but every reply route needs the source message's `external_messages` mapping to sit on a chat binding, and this mapping sat on the target's email binding. So the agent's reply was always refused (`message.final_response_refused` or a tool error) and the member saw nothing in Slack. Slack now posts one hint in the DM for a verified member; Teams ignores it (`unbound_direct_message`).

## Tried and ruled out
- Replying into the DM: needs a chat binding for the person's DM, created at ingress, and a consent model for an auto-created binding. Not chosen; it is a feature, not a fix.
- A Teams hint: the Teams decoder has no connector client or app credential, and a message activity's HTTP answer carries no reply.

## Watch out
If DMs to agents are wanted later, give the DM a real chat binding (so `reply_chat_target_on` finds it) rather than routing through the target's email binding.

In the code: `refuse_unbound_direct_message` and `UNBOUND_DIRECT_MESSAGE_HINT` in src/adapters/protocols/slack/ingress.rs; `refuse_unbound_personal_dm` in src/adapters/protocols/teams/ingress.rs; `reply_chat_target_on` in src/adapters/persistence/workflow/message.rs.
