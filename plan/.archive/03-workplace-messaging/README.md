# 03 — Multi-Channel Workplace Messaging (Slack, Microsoft Teams, WhatsApp)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06. Nothing in this plan is implemented beyond the
transport-neutral email spine completed in [plan/.archive/slack-integration](../slack-integration/README.md)
(steps 01–11).

Turn OpenBots' existing transport-neutral messaging core (`docs/transport_architecture.md`) into a
true multi-channel workplace messaging platform supporting **Slack**, **Microsoft Teams**, and
**WhatsApp Business**, including **in-chat interactive approvals** (`decision.human` and action
approval cards) and **room/desk `@mention` routing**.

### Architectural strategy: one reusable Chat Transport Kit, three thin provider adapters

Rather than duplicating OAuth installation management, webhook signature verification, message
chunking, rate-limit backoff, ambiguous-delivery reconciliation, and interactive approval callbacks
across three separate provider implementations, this plan extracts a single **Chat Transport Kit**
inside `src/application/transport/` and `src/adapters/protocols/chat_kit/` before implementing the
three adapters:

```text
Provider HTTP ingress (Slack / Teams / WhatsApp)
  -> shared WebhookAdmissionGuard (body cap, timestamp/replay window, provider HMAC/JWT verifier)
  -> durable inbound_events row (existing InboundEventInbox)
  -> fenced InboundEventWorker + provider InboundEventDecoder
  -> ONE transaction:
       QualifiedIdentity -> Principal resolution (never auto-merged on email claim)
       + external_threads / external_messages correlation
       + canonical Message + Thread association
       + Room @mention / Desk workflow_message_intents admission
       + optional interactive DecisionCommand settlement (for approval button clicks)
       + fan-out MessageDelivery + MessageDeliveryParts

Canonical Message / HumanDecisionPrompt
  -> DeliveryWorker (existing round-robin, fenced leasing, dead-lettering)
  -> shared ChatDeliveryEngine (chunking, Retry-After pacing, outcome_unknown reconciliation)
  -> thin provider adapter (Slack Block Kit / Teams Adaptive Cards / WhatsApp Cloud API)
```

### Relationship to existing code and `plan/.archive/slack-integration/`

- **Builds directly on** the completed transport-neutral spine:
  - `src/domain/entities/transport/` (`TransportKind`, `ChannelBinding`, `ChannelSelector`,
    `QualifiedIdentity`, `ExternalThreadKey`, `ExternalMessageKey`)
  - `src/application/transport/{inbox,ingress,delivery,ports,queue,lease}.rs`
  - `src/application/services/{inbound_event_worker,delivery_worker}.rs`
  - `src/domain/entities/room_addressing.rs` (`@mention` resolution for rooms)
  - `src/application/workflow/` (`decision.human` and action-approval settlement)
- **Supersedes and broadens** steps 12–18 of [plan/.archive/slack-integration](../slack-integration/README.md):
  steps 12–18 remain a valuable Slack protocol reference, while this plan factors out the shared
  chat-adapter primitives first so Slack, Microsoft Teams, and WhatsApp share one delivery,
  interactivity, and security contract.
- **Integrates with** [plan/04-enterprise-identity-and-audit](../../04-enterprise-identity-and-audit/README.md)
  (audit events for bindings, grants, and interactive approvals) and
  [plan/01-eval-sandbox-companies](../../01-eval-sandbox-companies/README.md) (all outbound provider
  clients pass through the shared egress choke point so sandbox companies never reach Slack, Teams,
  or Meta APIs).

## Non-negotiable invariants

1. **Zero protocol leakage into domain/application.** `src/domain/` and `src/application/` never
   import Slack, Microsoft Bot Framework, or Meta Graph DTOs.
2. **Namespace-qualified identities only.** Every external user is uniquely keyed by
   `(TransportKind, installation_id, provider_user_id)`. Profile emails/phone numbers are stored
   only as provenance-tagged claims and never auto-linked to internal `person` principals.
3. **Explicit, audited access boundaries.** Binding a private Slack channel, Teams channel, or
   WhatsApp number requires explicit manager consent recorded with actor, scope, and timestamp;
   channel membership never silently elevates a user's OpenBots department access level.
4. **Interactive approvals obey identical authority.** Clicking **Approve / Reject** in Slack,
   Teams, or WhatsApp settles a `decision.human` step **only** if the clicking provider user is
   explicitly linked to an eligible OpenBots reviewer principal for that decision—otherwise the
   callback is refused and audited.
5. **Durable acknowledge-after-store & fenced recovery.** Every webhook returns `2xx` only after
   its bounded payload is persisted in `inbound_events`. Every worker claim, renewal, delivery, and
   callback settlement is fenced by an `ExecutionLease` UUID and tested with competing claimants.
6. **Honest delivery semantics.** Ambiguous provider HTTP outcomes transition to `outcome_unknown`
   and reconcile via bounded provider lookups or echo correlation; blind duplicate sends are
   forbidden.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Chat transport kit and interactive cards](01-chat-transport-kit-and-interactive-cards.md) | Shared `ChatTransportAdapter` trait, webhook verification kit, chunking/rate-limit delivery engine, transport-neutral `InteractiveCard` / `DecisionCallback` contract | Existing transport spine (`src/application/transport/`) |
| [02 — Slack adapter and interactive approvals](02-slack-adapter-and-interactive-approvals.md) | Slack OAuth installations, private-channel & DM bindings, Events API + Block Kit interactivity, room `@mention` routing, fenced Slack egress | 01 |
| [03 — Microsoft Teams adapter](03-microsoft-teams-adapter.md) | Entra/Bot Framework app installations, JWT-verified activity ingress, channel/DM bindings, Adaptive Card approvals, proactive conversation-reference egress | 01 |
| [04 — WhatsApp Business adapter](04-whatsapp-business-adapter.md) | Meta Cloud API installation, HMAC-SHA256 webhook ingress, 24-hour session window & approved template guard, media attachment bridging to `ObjectStore`, quick-reply approvals | 01 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Cross-transport mirroring & echo-loop proofs, multi-tenant isolation, competing-claimant races, operator runbook, final full CI gate | 01–04 |

## Verification contract

Every step names focused unit and PostgreSQL-backed tests (including competing-claimant concurrency
tests where leases or callbacks are modified). Run focused checks per batch during implementation,
and run the full repository verification suite (`./scripts/check.sh`) once in Step 05 before
declaring completion.
