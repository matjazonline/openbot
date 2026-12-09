# 02 — Signed Inbound Webhook Endpoints

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver production-grade, signed inbound webhook endpoints so any external business SaaS (Stripe,
GitHub, Linear, HubSpot, Shopify, Typeform, internal microservices) can trigger OpenBots workflows
reliably and securely.

Depends on [01 — Unified trigger contracts and admission spine](01-unified-trigger-contracts-and-admission-spine.md)
and `src/application/transport/inbox.rs` (`InboundEventInbox`).

## Batch 02A — Endpoint routing, encrypted dual-secret rotation, and signature verifiers

Create `src/adapters/webhooks/` and `src/adapters/http/routes/webhooks/triggers.rs`:

- **Dedicated company-scoped URL:**
  - `POST /hooks/{company_slug}/{endpoint_key}` (high-entropy unguessable `endpoint_key`, separate
    from internal `/api/` and `/ui/` routes; bypasses session cookies and enforces strict
    signature + rate-limit admission before JSON parsing).
  - Hard request-body cap (`256 KiB` default, configurable up to `MAX_INBOUND_EVENT_PAYLOAD_BYTES`).
- **Zero-downtime secret rotation:**
  - `workflow_webhook_triggers` holds `encrypted_primary_secret` + optional
    `encrypted_secondary_secret` (`secondary_expires_at`), both encrypted via versioned AES-256-GCM
    (`src/adapters/crypto/`). Verification accepts either active secret in constant time so admins
    can rotate secrets in Stripe/GitHub without dropping events.
- **Pluggable `WebhookSignatureVerifier` trait (zero duplicated crypto code):**
  - `StandardWebhooksV1`: verifies `webhook-id`, `webhook-timestamp` (±5 min), and
    `webhook-signature` (`v1,<base64-hmac-sha256>`).
  - `StripeV1`: verifies `Stripe-Signature` (`t=...,v1=...`) with ±5 min tolerance.
  - `GitHubSha256`: verifies `X-Hub-Signature-256` (`sha256=<hex>`) + `X-GitHub-Delivery` ID.
  - `GenericHmacSha256`: configurable header name + optional timestamp header.
- **Acknowledge-after-store:**
  - On valid signature, extracts deterministic `idempotency_key` (provider delivery header or
    explicit JSONPath/header key, falling back to `SHA-256(timestamp + body)`), stores the raw
    event atomically in `InboundEventInbox` (deduplicating on `(trigger_id, idempotency_key)`), and
    returns `202 Accepted` immediately.

**Focused checks:** `webhook_trigger_verifier_` and `webhook_trigger_ingress_` database-backed tests:
- Invalid signature, stale timestamp (>5 min), unknown `endpoint_key`, and oversized payload all
  fail closed before `InboundEventInbox` insert.
- Dual-secret rotation accepts both primary and non-expired secondary secrets, then rejects expired
  secondary.
- Duplicate `X-GitHub-Delivery` / `webhook-id` returns `202` idempotently without admitting a
  second workflow run.

## Batch 02B — Deterministic JSON filtering, payload projection, and `WebhookTriggerWorker`

Create `src/application/workflow/webhook_trigger_worker.rs`:

- **Deterministic filter & projection (zero LLM cost):**
  - Before admitting a run, evaluates optional declarative filter predicates on the parsed JSON
    payload (e.g., `event.type == "invoice.payment_failed"` or `pull_request.action in ["opened",
    "reopened"]`). Non-matching events transition cleanly to `Ignored(FilterNotMatched)` without
    starting any workflow run.
  - Projects selected fields (plus safe metadata: `trigger_slug`, `received_at`, `delivery_id`)
    into the workflow's typed input JSON via existing deterministic data-mapping expressions
    (`src/domain/workflow/expression.rs`).
- **Fenced worker execution:**
  - Claims webhook events from `InboundEventInbox` under `ExecutionLease`, runs filter/projection,
    and hands off to `TriggerAdmissionService` (Step 01) inside one atomic transaction.
  - Transient DB errors retry with exponential backoff; permanent schema/authorization refusals
    record cleanly without retry storms.

**Focused checks:** `webhook_trigger_worker_` database-backed tests including a **competing-claimants
test** with two workers racing on a burst of mixed matching/non-matching/duplicate Stripe and
GitHub events, verifying exact-once admission per unique matching event.
