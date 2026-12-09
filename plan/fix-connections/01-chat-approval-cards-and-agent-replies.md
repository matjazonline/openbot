# Fix connections 01 — Chat approval cards and agent replies on Slack, Teams and WhatsApp

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed plan, 2026-12-08. Nothing in it is implemented.

Source: finding 01 #1 in `plan/.archive/fix-commits/01-56f108ab-workplace-messaging.md`. The user decided
(COORDINATION FC-I6, 2026-12-08) to wire this up through a plan, not inside the fix phase.

When this plan is done:

- A `decision.human` step whose run belongs to a chat conversation posts an approval card there.
- A click on the card settles the decision.
- An agent's reply to a chat message is delivered to that conversation.

Each of these goes through the existing delivery engine, interactive-callback router and decision
service, with no new outbox or settlement path.

## What exists, and what is missing

Already in place:

- Card renderers: Slack Block Kit, Teams Adaptive Card, WhatsApp interactive buttons.
- Callback verification, and `InteractiveCallbackRouter` settlement through the decision service.
- Card refresh across bindings, and the `interactive_prompt_deliveries` table and store.
- The chat egress engines, with pacing and the outcome-unknown state machine.

Missing (the defect):

- Nothing in production builds a `ChatDeliveryContext` with an `interactive_prompt`. The only
  production producer is inbound mirroring, which sets `interactive_prompt: None`.
- Nothing calls `InteractivePromptDeliveryStore::record_prompt_delivery`. With no prompt row,
  every callback ends as `PromptNotFound`.
- `reply_target_on` (`src/adapters/persistence/workflow/message.rs`) answers only received email
  and internal messages, so an agent run answering a chat message fails at route resolution.
- `MessagePlanner` (`src/application/workflow/message_planner.rs`) plans only email destinations.
- `UNLINKED_ACTOR_APPROVAL_HINT` is never shown to the user who clicked.
- Slack `opens_modal` buttons settle at once; `render_request_changes_modal` is never called.
- WhatsApp egress is unreachable, because mirroring skips WhatsApp and nothing else produces a
  WhatsApp delivery.

What `plan/.archive/fix-commits` p01 already provides for this plan:

- A delivered chat part's provider key is mapped into `external_messages` in the completing
  transaction.
- Mirrored and untrusted text is attributed and escaped (Slack mrkdwn, Teams plain text).
- A leased reconcile sweep settles `outcome_unknown` chat parts.
- Failures that happen before anything is sent are classified as retryable.
- Teams personal-chat inbound message keys are `teams-personal:{conversation}:{activity id}`.

## Decisions this plan must gate before code

1. **Where a decision card goes.**
   - Recommended: the chat conversation the run's source message came from, as a reply in that
     thread. That is the binding and thread mapped for the source message in `external_messages`.
   - Not recommended: every chat binding of the desk. A card shown to readers who cannot act on
     it only adds noise. Reviewers are still notified by email as today.
   - The plan must also settle what a run started by email, a schedule or a room gets. Proposal:
     no card, only today's email notice.
2. **Recording a posted card.** In the transaction that completes the card's first part, write
   the `interactive_prompt_deliveries` row (prompt, binding, provider message key, thread key)
   next to the `external_messages` mapping. A card whose part ends `dead` records nothing, and
   the email notice still stands.
3. **Chat reply route.** Add `RouteTarget::ReplyChat { binding, thread key, reply-to key }`,
   resolved in `reply_target_on` when the source message is an inbound chat message. The route
   is fixed when the run starts, as `ReplyEmail` is. `MessagePlanner::plan_chat` then composes a
   `ChatDeliveryContext`.
   - Teams: strip the `teams-personal:` prefix before using an inbound key as `replyToId`.
   - WhatsApp: the reply goes through `CustomerCareWindowGuard`, so outside the 24-hour window
     it needs a template or dead-letters, as today.
4. **Outbound thread placement.** A later chat post in a canonical thread (an agent reply, a card,
   or a mirror of a later inbound message) goes under the destination's mapped thread:
   - Slack: `thread_ts` is the thread's first mapped message on that binding.
   - Teams channel: `;messageid=` is that root.
   - Teams personal chats and WhatsApp: flat, nothing to place.
   The planner resolves this when it plans the delivery, from `external_threads` and
   `external_messages`. A root whose mirror is not delivered yet means a top-level post.
5. **The unlinked-actor hint.** It is shown only to the user who clicked:
   - Slack: `response_url` with an ephemeral response.
   - Teams: the invoke response's message text.
   - WhatsApp: a reply inside the window.
   It never settles anything.
6. **The Slack request-changes modal.**
   - `opens_modal` buttons call `views.open` with `render_request_changes_modal`.
   - The `view_submission` callback is verified like other interactivity and settles through the
     router with the note.
   - The note is burned for link codes, as decision feedback already is.

## Batches

- **B1 — cards.** Covers decisions 1, 2 and 5:
  - the card producer in the decision park transaction;
  - prompt recording on delivery;
  - the unlinked hint;
  - the Slack modal.

  Focused checks:
  - A DB test that starts from a real `decision.human` run admitted from a Slack DM, and from a
    Teams channel message. The card is posted, a linked reviewer's click settles the decision,
    and every posted copy is refreshed.
  - An unlinked click shows the hint and settles nothing.
  - A competing-claimants test: two clicks on two transports settle once.
- **B2 — replies and placement.** Covers decisions 3 and 4:
  - the reply route and chat planning;
  - thread placement;
  - WhatsApp replies inside and outside the window.

  Focused checks:
  - A Slack DM answered by an agent run reaches the DM.
  - A Teams channel reply lands in its thread.
  - A WhatsApp reply outside the window dead-letters with no HTTP call.
  - A later mirror threads under the first one.
- **Final gate:** `cargo fmt --check`, offline compilation, migrations on a fresh database, the
  database-backed suite, `scripts/transport-boundary-check.sh`, and an update to README and
  `docs/transport_architecture.md`, which today describe these flows as working.
