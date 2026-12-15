# Fix review 02 — Chat approval cards, chat replies and delivery

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `2a208483`, plan `plan/.archive/fix-connections`, phase p01.
Status: implemented, 2026-12-15, with the deferrals listed under Results.

## Outcome

When this phase is done:

- Approval cards are posted only to conversations whose readers can review.
- Every chat reply part that ends in `outcome_unknown` has exactly one reconciler that drives it
  to a terminal state.
- A card refreshes whenever its decision settles, expires or is cancelled, on any surface.
- Everyone who clicks a card is told truthfully what happened.

## Findings

### 2.1 Approval cards go to whoever triggered the run, including external customers (high, CONFIRMED (re-read))

**Where:**
- `src/adapters/persistence/workflow/decisions.rs:476-604` (`prepare_chat_card_on`). Line 483
  admits `transport IN ('slack', 'microsoft_teams', 'whatsapp')`. The only gates are
  `in_app_only`, rooms, and an active binding.
- `src/application/workflow/decisions.rs:583-640` (card text).
- `src/adapters/protocols/whatsapp/egress.rs:171-231`.

**Scenario:**
- A customer messages a desk's WhatsApp number and the workflow reaches `decision.human`.
- The customer receives the card: "Review requested: {workflow title} / {step}", the decision
  id, the internal `/ui/workflow-decisions/{id}` link, and Approve/Reject buttons.
- If the customer taps a button, the hint responder answers "Link your OpenBots account to
  approve" (`src/adapters/protocols/chat_kit/hint_responder.rs:104-176`).
- The same happens in a Slack or Teams `public_channel` binding, which is the explicit opt-in
  for shared and Slack Connect conversations
  (`src/adapters/protocols/slack/oauth.rs:157-200`).

**Why it was missed:** plan decision 1 ("the conversation the source message came from")
assumed that the readers of that conversation can act. No test parks a card from a run admitted
over WhatsApp.

### 2.2 A workflow chat reply left `outcome_unknown` is never reconciled (high, CONFIRMED (traced); sweep filter re-read)

**Where:**
- `src/adapters/persistence/delivery/reconcile.rs:640-655`. The sweep excludes
  `workflow_delivery_origin(...) IS NOT NULL`.
- `reconcile.rs:80-83` and `:527-532`. `settle_unknown_part` and WhatsApp receipts return
  `WorkflowOwnedRequiresEvidence`.
- `src/adapters/persistence/workflow/action_reconciliation/delivery.rs:75,87-95`. `subject_on`
  joins `email_message_metadata` and requires a `recipient_address` and exactly one part.
- `src/application/workflow/message_planner.rs:275,285`. Chat replies are planned with
  `recipient: None`, `MessageCorrelation::Internal`, and several chunked parts.

**Scenario:**
- Slack returns a 5xx, or the request times out after connect, on an agent's reply.
- `src/adapters/protocols/chat_kit/http.rs:254-262,325-328` classifies this as `Ambiguous`.
- The part is never probed or retried.
- For an explicit `message.reply`, the action stays `uncertain` with an open
  `workflow_action_reconciliations` row that nobody can settle.

**Why it was missed:** no test drives an ambiguous chat reply.

### 2.3 Cards refresh only after a chat click (medium, CONFIRMED (re-read))

**Where:**
- `mark_updated_and_enqueue_refreshes` is called only from
  `src/adapters/persistence/interactive.rs:455,499,607`, all of which are chat callback paths.
- The web path `submit_decision` (`src/adapters/persistence/workflow/decisions.rs:32-47`), expiry
  and cancellation never touch `interactive_prompt_deliveries`.
- The refresh key `interactive_refresh:{prompt}:{binding}:updated` is single-use. If that delivery
  dead-letters, later clicks are absorbed and the card is never corrected.

**Scenario:** a reviewer approves on `/ui/workflow-decisions/{id}`. The Slack card keeps live
buttons until someone clicks one and gets `AlreadySettled`.

**Docs:** the README promises "cross-channel card refresh synchronization", which does not hold.

### 2.4 Clickers who do not settle get no truthful feedback (medium, CONFIRMED (re-read) for Teams)

**Where:**
- `src/adapters/http/routes/webhooks/teams.rs:220-241`. The invoke response is chosen before
  settlement and depends only on "linked?". It says "Your response was recorded."
- `src/application/services/inbound_event_worker.rs:348`. Only `UnlinkedActor` gets a hint.
  `UnauthorizedActor`, `InvalidAction` (for example a feedback-required choice with an empty
  note), `StalePrompt` and `PromptNotFound` are audit-only.

**Scenario:** a linked channel member who is not a listed reviewer clicks Approve in Teams. They
see "Your response was recorded." and nothing changes.

### 2.5 Linked-member DMs with no channel binding cannot be answered in chat (medium, PLAUSIBLE)

**Where:**
- `src/application/use_cases/thread/ingest/routing.rs:522-541`.
- `src/adapters/protocols/slack/ingress.rs:561-660` (`decode_direct_message`). This maps the
  `slack-im:` key onto the target's Email binding.
- `src/adapters/persistence/workflow/message.rs:742-780` (`reply_chat_target_on`). This filters to
  chat transports, finds nothing, and refuses.

**Unverified link:** whether a run is admitted on that path, and what audience and direction are
stored. Either way the conversation ends without a chat delivery.

### 2.6 The request-changes modal races Slack's 3-second `trigger_id` (medium, PLAUSIBLE, load-dependent)

**Where:**
- `src/adapters/protocols/slack/ingress.rs:278-330,928-975`.
- `src/adapters/http/routes/webhooks/guard.rs:286-288`.

**What happens:**
- `views.open` runs in `InboundEventWorker` after the 200 ack. It sits behind a binding lookup,
  an identity lookup, a credential read, and the 500 ms poll of whichever instance claims the
  row.
- Slack's `trigger_id` expires after 3 s.
- `RateLimited` and `Unsent` map to `Retry`, but a retry can never succeed with a dead trigger.
- The user sees nothing.

### 2.7 Wakeups cut the error backoff short (low, CONFIRMED (traced))

**Where:** `src/application/services/delivery_worker.rs:130-149` selects on
`wakeups.notified()` for any non-zero pause, including `ERROR_BACKOFF`.

**Scenario:** during a database outage, every park or settle wakeup restarts the failing loop
before its 5 s backoff ends.

## Decisions

- **D2.1 — card audience.** Post a card only where it can be acted on:
  - Slack/Teams `private_channel` and `standard_channel` bindings. A manager consented to these
    when binding.
  - A `direct_message` whose verified linked person is an eligible reviewer, per the
    `submit_on_typed` reviewer rule.
  - Never `whatsapp_number` or `public_channel`.
  - Elsewhere the decision stays in-app and reviewer notifications are unchanged. Post nothing to
    the conversation: no title, no link, no buttons.
- **D2.2 — feedback.** Every non-settling outcome gets a reply only the clicker can see:
  - **Slack:** an ephemeral message via `response_url`.
  - **Teams:** the invoke response is neutral ("Received — checking"), and the outcome follows as
    a reply addressed to that person.
  - Wording per outcome:
    - unauthorized: "You are not a reviewer of this request"
    - already settled: "Already decided by …"
    - stale or expired: "This request is no longer open"
    - invalid: "Add a note to request changes"
  - Write the provider behaviour from Slack's and Microsoft's current documentation, and cite the
    pages next to the code (`src/AGENTS.md`, "Provider behaviour comes from the provider's
    documentation").

## Steps

1. **Reproduce through production entry points**, and record each result:
   - **2.1:** a run admitted from a WhatsApp conversation parks a `decision.human`; assert a card
     delivery to the customer is created today.
   - **2.2:** a scripted Slack provider returns a 5xx on an agent reply, through
     `DeliveryWorker`. Assert the part sits in `outcome_unknown` and the sweep never claims it.
   - **2.3:** settle on the web; assert no refresh delivery exists.
   - **2.5:** an unbound linked-member DM. Prove or drop the finding.
   - **2.6:** a backlog of inbound events before a modal click. Prove or drop the finding.
2. **Card audience (2.1):**
   - Encode D2.1 in `prepare_chat_card_on` using the stored `external_conversation_kind`, and the
     reviewer rule for DMs.
   - One SQL predicate covers both the card producer and any card refresh, so the two cannot
     disagree.
   - Update the README and transport docs to say which conversations get cards.
3. **Reconciler ownership (2.2):**
   - The chat reconciler claims every chat part, including workflow-owned ones.
   - For a workflow-owned delivery it settles through the workflow evidence port, in the same
     transaction that updates the action reconciliation row.
   - Extend `subject_on` to address chat deliveries by delivery and part, without email metadata.
   - Keep `guard_owned_delivery_part` and its column allowlist correct; see Mac02's learning of
     2026-12-08 on that guard and the reconcile-schedule trigger.
   - Remove the `workflow_delivery_origin IS NULL` exclusion only once the owned path settles.
   - Every variant still has a terminal state: delivered, failed, or dead-lettered with a
     reason.
4. **Refresh on every settlement (2.3):**
   - Move `mark_updated_and_enqueue_refreshes` into the decision state transition itself: web
     submit, chat submit, expiry sweep and run cancellation.
   - Key refreshes by `(prompt, binding, terminal_state, generation)`.
   - A chat click on a card whose refresh dead-lettered enqueues the next generation.
5. **Truthful feedback (2.4):**
   - Teams: replace `card_action_acknowledgement` with the neutral response.
   - Extend `hint_responder` from `UnlinkedActor` to every non-settling outcome, using D2.2's
     wording, on both transports.
   - `PromptNotFound` caused by a click that lands before `complete_part` records the prompt is
     retried once after a short delay before it is answered.
6. **Unbound DMs (2.5), only if step 1 proves it:**
   - Route the reply to the chat conversation the message arrived on, or refuse admission with a
     message telling the member to use the app.
   - Do not leave a run whose reply has nowhere to go.
7. **Modal (2.6), only if step 1 proves it:**
   - Call `views.open` in the webhook request path after signature verification, with a bounded
     timeout under 2.5 s and cached binding and credential reads.
   - Treat `expired_trigger_id` as terminal, never `Retry`.
   - On failure, post an ephemeral message linking to the decision page.
8. **Backoff (2.7):** while `ERROR_BACKOFF` is active, ignore wakeups. Wakeups only shorten idle
   polls.

## Focused checks

- **DB (2.1):**
  - Cards are created for a `private_channel` binding, and for a DM whose linked person is a
    reviewer.
  - No card is created for `whatsapp_number`, `public_channel`, or a DM with a non-reviewer.
- **DB (2.2):**
  - An ambiguous Slack reply is claimed by the sweep and settled delivered or failed, and its
    `workflow_action_reconciliations` row closes.
  - A poison batch of these parts does not hot-spin the sweep. Use the poison-batch test from
    `src/application/AGENTS.md`.
- **DB (2.3):**
  - Web approval enqueues one refresh per prompt delivery.
  - Expiry and cancellation do the same.
  - A dead-lettered refresh followed by a click enqueues generation 2.
- **Webhook (2.4):** through `WebhookAdmissionGuard` and the real verifiers:
  - a non-reviewer Teams click gets the neutral response, then an "not a reviewer" reply;
  - Slack gets an ephemeral message for each outcome.
- **Concurrency:** the existing AC7 two-worker race still passes. Add a race of a web submit
  against a chat click: one settles, and the other gets "already decided" plus a refresh.
- **Gates:** `scripts/transport-boundary-check.sh` and `scripts/check-integration-docs.py`.

## Results

Implemented 2026-12-14/15. Environment: `. scratchpad/env.sh` (SQLX_OFFLINE, debug info off, phase-owned database `openbot_fr_author`, dropped and recreated after the migration edit).

**What changed**
- 2.1 (D2.1): the card goes only to Slack and Teams conversations whose readers review: a
  private or standard channel, or a DM whose message author is a synchronous reviewer or passes
  `workflow_follow_reviewer_eligible` for a follow decision. WhatsApp and public channels get no
  card. `card_audience_reviews_on` in `decisions.rs`; test
  `decision_card_audience_is_the_reviewers_conversation_only`.
- 2.3: `ChatReconcileWorker::sweep_once` first calls `refresh_closed_decision_cards` (batch
  50): active prompt deliveries whose decision closed off-chat (web decision, expiry,
  cancellation) are moved to `updated` and get one refresh delivery each, in their own
  transaction, `FOR UPDATE SKIP LOCKED`; a failing prompt moves to the back of the queue. A
  dead-lettered refresh gets a new idempotency generation (`base:n`) on the next refresh.
- 2.4 (D2.2): every non-settling click gets a notice (not a reviewer, already decided, no longer
  open, invalid choice) through `send_clicker_notice`. Teams answers the invoke with neutral text
  (`CARD_ACTION_RECEIVED`).
- 2.7: wakeups no longer cut the delivery worker's error backoff short
  (`delivery_worker_keeps_its_error_backoff_through_wakeups`).
- README and `docs/transport_architecture.md` describe the audience, the notices and the sweep.

**Not done, with reasons**
- **2.2 deferred.** A workflow-owned delivery leaves `outcome_unknown` only with a
  `workflow_action_evidence` row (`workflow_message_delivery_transition_guard`,
  `guard_owned_delivery_part`), and the evidence subject in `action_reconciliation/delivery.rs`
  requires email metadata, a recipient and exactly one part. Settling a chat reply means
  generalising that subject: a redesign, not a fix.
- **2.5 and 2.6** (PLAUSIBLE): not reproduced, not changed.
- **Retry on `PromptNotFound`:** not added. The callback's completion commits with its audit row,
  so a retry would need the router to roll that back first.
- **Teams follow-up message to the clicker:** not sent. Teams gets only the neutral invoke text;
  Slack gets the ephemeral notice.
- **Concurrency check:** the web-submit-versus-click race was not added. The existing AC7
  two-worker race still passes.

**Checks**
- `cargo test --locked --offline --lib -- decision_card_audience delivery_worker_keeps_its_error_backoff chat_approval_card interactivity hint_responder reconcile_worker`:
  pass. `ac4_card_dead_letter_reconcile_and_composite_fk` gained Part D: a web approval, then
  the sweep through `ChatReconcileQueue::refresh_closed_decision_cards`, gives one refresh per
  prompt delivery, the prompt becomes `updated`, a second sweep adds nothing, and the open
  decision's card is untouched. Its trigger message is now written by the reviewer, since under
  D2.1 a DM card goes only to a reviewer.
- `scripts/transport-boundary-check.sh` (with `rg` on `PATH`): passed.
  `python3 scripts/check-integration-docs.py`: passed.
