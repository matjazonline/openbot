# Open Slack's request-changes modal inside its 3-second window

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: proposed, 2026-12-15. Split out of `plan/.archive/fix-review-14-12-26` finding 2.6, which a trace
of the code proved on 2026-12-15. The fix moves a provider call into the webhook request path, so
it gets a plan and a review of its own.

## The defect

Clicking "Request changes" on a Slack approval card should open a modal (`views.open`). Slack's
`trigger_id` expires 3 seconds after the click. OpenBot opens the modal from the queued inbound
worker, after the webhook has answered 200, so a click that waits in the queue misses the window.

- **The wakeup only reaches an idle worker.** `WebhookAdmissionGuard` notifies the worker
  (`webhooks/guard.rs:286-288`). The worker waits for that wakeup only when a claim came back
  empty (`inbound_event_worker.rs:177-178`; `POLL_INTERVAL` 500 ms at `:40`). `process_batch`
  returns only after every event in its batch finishes (`:243-244`).
- **Claims are strictly in order.** `claim_inbound_events` orders by
  `available_at, received_at, id` with no priority for interactive callbacks
  (`persistence/inbound_event/mod.rs:224-226`). Limits: batch 8 (`transport/inbox.rs:34`),
  `WORKER_CONCURRENCY` 4 and `PER_COMPANY_CONCURRENCY` 2 (`:44-45`), and one event per
  installation at a time (`:733`). A click behind earlier events from the same installation waits
  for each of them, and each is a full ingest commit.
- **Four sequential reads come first:** the installation (`slack/ingress.rs:735-737`), the binding
  by endpoint (`:149-152`), `is_verified_linked_person` (`:288`), and the bot token (`:299-307`).
- **A retry can never succeed.** `expired_trigger_id`, `invalid_trigger_id` and
  `trigger_exchanged` are terminal (`slack/client.rs:792-795`, `ingress.rs:930-943`). But storage
  errors, `RateLimited` and `NotApplied`/`Unsent` are retried (`ingress.rs:291`, `:315`,
  `:965-975`), and the first retry runs 3.2–4.8 s later (`inbound_event/mod.rs:513`), after the
  trigger has expired.

The user clicks and nothing happens.

## Outcome

A request-changes click opens the modal within Slack's window whenever Slack is reachable.
When it cannot, the clicker is told in an ephemeral message, with a link to the decision page.
Nothing is retried once the trigger has expired.

## Steps

1. **Reproduce.** Queue a backlog of inbound events for one installation ahead of a modal click,
   using the mock Slack server in `chat_approval_card_tests.rs`. Assert that `views.open` is
   called after the trigger window, or not at all.
2. **Open in the request path.** In the Slack interactions webhook, after the signature check and
   the admission store, call `views.open` for an `opens_modal` click from a verified linked
   person. Bound the call under 2.5 s, including the reads it needs. Record that the modal opened,
   so the worker does not open it again (`modal_opened`).
3. **Make the leftovers terminal.** Once the trigger window has passed, `RateLimited`,
   `NotApplied`/`Unsent` and storage errors are terminal too. Send the clicker an ephemeral
   message through `response_url` with the decision page link.
4. **Docs.** `docs/transport_architecture.md` describes where the modal opens and what the
   clicker sees when it cannot.

## Focused checks

- **Webhook, mock Slack:** a modal click behind a backlog of eight events opens the modal from
  the request path within the bound.
- **Webhook:** `views.open` failing with `RateLimited` sends one ephemeral hint and does not
  retry.
- **Concurrency:** the webhook and a worker that claims the same event never both open the
  modal.
- **Gates:** `scripts/transport-boundary-check.sh` (with a real `rg` on `PATH`), and the full
  suite before completion.
