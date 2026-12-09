# 07 — Event-Driven External Triggers (Signed Webhooks & Change-Watchers)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06. Nothing in this plan is implemented.

Extend OpenBots' workflow admission engine beyond inbound messages and fixed cron schedules to
support **event-driven business triggers**:

1. **Signed Inbound Webhook Triggers:** Give any workflow binding a dedicated, company-scoped
   HTTPS endpoint (`/hooks/{company_slug}/{endpoint_key}`) with versioned AES-256-GCM signing
   secrets, replay protection, pluggable provider signature verifiers (Standard Webhooks, Stripe,
   GitHub, Linear, generic HMAC-SHA256), and deterministic payload filtering/deduplication.
2. **Diff-Gated Change-Watchers:** Let a workflow binding poll an approved HTTP/MCP/catalog
   operation (or rolling calendar window like `{{today+2d}}`) on a bounded interval, normalize and
   hash the result in Rust at **$0 LLM cost**, and **admit a workflow run only when the observed
   state actually changed**—remembering previously reported/skipped items so bots never spam teams
   with repeats.

### Architectural strategy: one unified Trigger Admission Spine

Rather than building parallel admission/retry/refusal pipelines for webhooks and change-watchers,
this plan refactors existing admission paths (`workflow_message_intents`,
`ScheduleMaterializerWorker`, `InboundEventInbox`) around one shared **`TriggerAdmissionService`**:

```text
Trigger Sources
  ├── Inbound Messages (existing MessageAdmissionWorker)
  ├── Cron Schedules   (existing ScheduleMaterializerWorker)
  ├── Signed Webhooks  (new WebhookTriggerIngress -> existing InboundEventInbox -> WebhookTriggerWorker)
  └── Change Watchers  (new ChangeWatchWorker -> LocalIntegrationGateway -> deterministic DiffEngine)
         │
         ▼  (only when authenticated, deduplicated, and diff-changed)
  Unified TriggerAdmissionService (src/application/workflow/trigger_admission.rs)
    ├── Binding active & authorization checks (run-as member active, department/access-level ceiling)
    ├── Per-trigger burst/rate quota + workflow input schema validation
    ├── Atomic workflow_runs admission + structured refusal recording on the trigger
    └── Existing WorkflowWorker leased execution (zero LLM cost until a model step runs)
```

### Integration with existing OpenBots code

- **Reuses `InboundEventInbox` (`src/application/transport/inbox.rs`):** Webhook triggers persist
  bounded raw payloads atomically before returning `202 Accepted`, reusing the same
  `MAX_INBOUND_EVENT_PAYLOAD_BYTES`, `ExecutionLease`, retry backoff, dead-lettering, and
  retention policies already hardened for email/chat webhooks.
- **Reuses `ScheduleMaterializerWorker` leasing patterns (`src/application/workflow/schedule_admission.rs`):**
  `ChangeWatchWorker` uses the same leased-occurrence claim, backoff, and refusal-recording
  contract so operational observability stays uniform.
- **Reuses `LocalIntegrationGateway` (`src/application/integrations/gateway.rs`) & Plan 05
  operations:** Change-watchers invoke approved company HTTP/MCP/catalog operations through the
  existing zero-trust gateway (no raw credentials in watcher configs).
- **Integrates with `src/application/blueprint/`:** Webhook trigger definitions (slug, verifier
  kind, filter rules, input mapping—never signing secrets) and change-watcher definitions
  (connection slug, operation, interval, diff path) export and import cleanly via Blueprints.
- **Integrates with Plan 01 (`01-eval-sandbox-companies`) & Plan 04 (Audit Log):** Sandbox
  companies never poll live external watchers or accept live public webhooks; secret rotations and
  trigger changes emit audit events.

## Non-negotiable invariants

1. **Fail-closed signature & replay verification.** Unsigned or invalidly signed webhook requests
   are rejected before touching `InboundEventInbox` or leaking whether a binding is enabled or
   paused. Timestamp windows (default ±5 min) and provider delivery IDs prevent replay floods.
2. **Zero LLM cost on unchanged polls.** `ChangeWatchWorker` evaluates HTTP/MCP fetches, JSON
   normalization, key extraction, and diffing purely deterministically in Rust; a workflow run is
   admitted **only** when net-new/changed items exist (or when `emit_on_no_change` is explicitly
   requested for heartbeat workflows).
3. **Bounded state & deduplication memory.** Seen-item cursors (`watch_seen_items`) and webhook
   dedup keys have strict per-trigger row caps and TTL pruning so a high-volume source can never
   grow PostgreSQL unboundedly.
4. **Live run-as authority on every firing.** Both webhooks and watchers re-verify the binding's
   `run_as` member and workflow revision eligibility at admission time (honoring SCIM deactivation
   from Plan 04 and binding pause guardrails from `plan/builder-workflow`).
5. **Tenant isolation & anti-flood quotas.** Every webhook endpoint and watcher enforces per-trigger
   and per-company rate limits so one noisy external integration cannot starve `WorkflowWorker`
   slots for other tenants.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Unified trigger contracts and admission spine](01-unified-trigger-contracts-and-admission-spine.md) | `TriggerKind` domain model, `TriggerAdmissionService` refactoring schedule/message admission checks, Blueprint portability hooks | Existing `src/domain/workflow/trigger.rs` & `schedule_admission.rs` |
| [02 — Signed inbound webhook endpoints](02-signed-inbound-webhook-endpoints.md) | Company-scoped webhook trigger endpoints, encrypted dual-secret rotation, pluggable signature verifiers (Standard Webhooks, Stripe, GitHub, Linear, HMAC-SHA256), dedup & JSON filter/mapping | 01 and `InboundEventInbox` |
| [03 — Diff-gated change-watchers](03-diff-gated-change-watchers.md) | Leased `ChangeWatchWorker`, safe dynamic date templates (`{{today+2d}}`), deterministic snapshot normalization & item diffing, reported/skipped item memory | 01 and `LocalIntegrationGateway` |
| [04 — Authoring UI, testing, and observability](04-authoring-ui-testing-and-observability.md) | `/ui/triggers` authoring & secret-rotation screens, live event/diff inspector, signed "Test trigger" dry run, metrics & failure alerts | 01–03 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Replay/invalid-signature/flood adversarial suite, competing-worker poll & dedup races, Blueprint round-trip, docs, final full CI gate | 01–04 |

## Verification contract

Each batch specifies focused unit and PostgreSQL-backed tests (including competing-claimant
concurrency tests for webhook dedup and watcher leases). Run focused checks per batch and run
`./scripts/check.sh` once in Step 05.
