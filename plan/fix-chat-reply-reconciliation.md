# Settle ambiguous workflow chat replies

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: proposed, 2026-12-15. Split out of `plan/.archive/fix-review-14-12-26` finding 2.2. That plan fixed
the rest of the chat-card review, but this one needs a redesign of the workflow evidence subject,
so it has a plan of its own.

## The defect

A workflow's chat reply part that ends in `outcome_unknown` is never reconciled.

- `src/application/workflow/message_planner.rs:275,285`: chat replies are planned with
  `recipient: None`, `MessageCorrelation::Internal`, and several chunked parts.
- `src/adapters/protocols/chat_kit/http.rs:254-262,325-328`: a Slack or Teams 5xx, or a timeout
  after connect, is `Ambiguous`, so the part goes to `outcome_unknown`.
- `src/adapters/persistence/delivery/reconcile.rs`: the chat sweep excludes
  `workflow_delivery_origin(...) IS NOT NULL`. `settle_unknown_part` and WhatsApp receipts return
  `WorkflowOwnedRequiresEvidence` for a workflow-owned delivery.
- A workflow-owned delivery may leave `outcome_unknown` only with a `workflow_action_evidence`
  row (`workflow_message_delivery_transition_guard`, `guard_owned_delivery_part`).
- `src/adapters/persistence/workflow/action_reconciliation/delivery.rs` (`subject_on`) addresses
  a delivery through `email_message_metadata` and requires a `recipient_address` and exactly one
  part. A chat reply has none of these, so no evidence can be written for it.

Result: the part is never probed or retried. For an explicit `message.reply`, the action stays
`uncertain`, with an open `workflow_action_reconciliations` row that nobody can settle.

## Outcome

Every workflow chat reply part that ends in `outcome_unknown` has exactly one reconciler, and that
reconciler drives it to delivered, failed, or dead-lettered with a reason. The action
reconciliation row closes in the same transaction.

## Steps

1. **Reproduce through `DeliveryWorker`.** A scripted Slack provider returns a 5xx on an agent's
   reply. Assert that the part sits in `outcome_unknown`, that the chat sweep never claims it, and
   that the action reconciliation stays open.
2. **An evidence subject for chat deliveries.** Extend `subject_on` so it addresses a delivery by
   delivery id and part index, with no email metadata. Name the provider's message key as the
   evidence where the transport returns one. Multi-part replies settle per part. The action is
   settled once every part is terminal.
3. **The chat reconciler owns workflow parts too.** It claims every chat part, including
   workflow-owned ones. For a workflow-owned delivery it settles through the workflow evidence
   port, in the same transaction that updates the `workflow_action_reconciliations` row.
4. **Keep the guard correct.** Keep `guard_owned_delivery_part` and its column allowlist in step
   with the new subject. See Mac02's learning of 2026-12-08 on that guard and the
   reconcile-schedule trigger. Remove the `workflow_delivery_origin IS NULL` exclusion from the
   sweep only after the owned path settles.
5. **Terminal states.** Each variant reaches one: delivered, failed, or dead-lettered with a
   reason. WhatsApp receipts for workflow-owned parts take the same path.

## Focused checks

- **DB:** an ambiguous Slack reply is claimed by the sweep and settled delivered or failed, and its
  `workflow_action_reconciliations` row closes.
- **DB:** a three-part reply with one ambiguous part settles that part only. The action settles
  when the last part does.
- **Poison batch** (`src/application/AGENTS.md`): fill one batch with parts whose probe fails, run
  two sweeps without advancing time, and prove the second does not reclaim the same rows.
- **Competing claimants:** two reconcile workers race on one part; exactly one settles it.
- **Gates:** `scripts/transport-boundary-check.sh`, `cargo sqlx prepare --check`, and the full
  suite before completion.
