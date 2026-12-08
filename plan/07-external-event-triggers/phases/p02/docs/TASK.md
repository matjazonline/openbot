# Phase 02 Task Record: Signed Inbound Webhook Endpoints (`p02`)

## Identity & Settings
- **Plan:** `plan/07-external-event-triggers`
- **Phase ID:** `p02`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p02/docs/`
- **Coordination authority:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md` (last checked rev `2`; applicable notices: `ET-PWI-001/r1`..`ET-PWI-006/r1`, `07ET-C001/r1` — acknowledged)
- **Root / Author (A):** conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, model `Gemini 4 Neon (High)` (`gemini-4-neon-high`)
- **Reviewer (B):** fresh fallback `Gemini 4 Neon (High)` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota check (`agy usage --json`, 2026-12-07T21:35+01:00):** `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = disabled. Pre-authorized fallback to `gemini-4-neon-high` via `invoke_subagent` selected.
  - **Reviewer conversation ID:** `39c086b7-a18f-433a-86e8-9f8a18439721`
- **Worktree / Branch:** `/Users/mac02/dev/openbot` on branch `main`
- **Starting commit / Review base:** `8628d839d0a0e244471cf2f418009f3c1d8fb815` (with accepted Phase 01 `p01` working tree at digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`)
- **Prerequisite accepted artifact:** Phase 01 (`p01`) `ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`
- **Snapshot exclusions:** `plan/07-external-event-triggers/phases/p01/docs` `plan/07-external-event-triggers/phases/p02/docs` `plan/07-external-event-triggers/COORDINATION.md`
- **Owned resources:** Local PostgreSQL (`localhost:5432`) disposable test databases via `own_database()` / `test_pool()`.
- **Current status:** `accepted in phase` (`ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`)

## Original Requirements
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/README.md`
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/02-signed-inbound-webhook-endpoints.md`
  - **Batch 02A:** Dedicated company-scoped route `POST /hooks/{company_slug}/{endpoint_key}` bypassing session cookies, hard body cap (`256 KiB` default up to `MAX_INBOUND_EVENT_PAYLOAD_BYTES` = 1 MiB), versioned AES-256-GCM dual-secret rotation (`encrypted_primary_secret` + optional `encrypted_secondary_secret` with `secondary_expires_at`), pluggable `WebhookSignatureVerifier` trait (`StandardWebhooksV1`, `StripeV1`, `GitHubSha256`, `LinearSha256`, `GenericHmacSha256`) with zero duplicated crypto code, fail-closed signature & timestamp (±5 min) verification + ingress rate-limiting before JSON parsing and inbox persistence or leaking binding state, deterministic `idempotency_key` deduplicating on `(trigger_id, idempotency_key)`, acknowledge-after-store returning `202 Accepted` idempotently.
  - **Batch 02B:** Deterministic JSON filter predicates (non-matching transitions to `Ignored(FilterNotMatched)` at $0 LLM cost), deterministic payload projection (with safe metadata `trigger_slug`, `received_at`, `delivery_id`), and leased `WebhookTriggerWorker` claiming deliveries under `ExecutionLease`, handing off to `TriggerAdmissionService` (Phase 01) with atomic lease-fenced settlement, transient exponential backoff, permanent refusal settlement without retry storms, and competing-claimants concurrency tests.

## Architecture Gate Decisions (Revision 2 — `ET-P02-G1-R2`)

> **Revision history:**
> - **r1 (`ET-P02-G1-R1`, REVISE):** Reviewed in `REVIEW.md` (`ET-P02-G1-R1-N1`, defects `F1`–`F5`, suggestions `S1`–`S3`).
> - **r2 (`ET-P02-G1-R2`):** Resolves `F1` (exact SQL `valid_webhook_delivery_ignore_reason` parity with every `TriggerRefusalReason::code()` + Rust/SQL parity test), `F2` (atomic `ExecutionLease` fencing of `workflow_webhook_deliveries` inside `PostgresPersistence::admit`'s `claim_holds`, `settle_claim`, and `admission_refusal_claims` + `ExternalAdmissionOutcome::LeaseLost`), `F3` (`(company_id, trigger_id, slot)` AAD honoring `ET-PWI-003/r1`, explicit `grace_window == 0` immediate-revocation clearing secondary secret, and dual nullable `WHERE ... IS NOT NULL` KEK rotation inventory entries in `credential_rotation.rs`), `F4` (column-targeted `ON DELETE SET NULL (admitted_run_id)` on PostgreSQL 18.7), `F5` (pre-JSON-parse ingress rate-limit guard returning `429`, max 8 signature candidates / 2048-byte header cap in `StandardWebhooksV1`/`StripeV1`, strict HMAC-before-JSON-timestamp order in `LinearSha256`), and adopts `S1`–`S3`.

### `ET-P02-D1` / r2 — Durable Webhook Delivery Queue (`workflow_webhook_deliveries`) & Reused Inbox Contracts (`F1`, `F4`, `S3`)
- **Decision:**
  1. Reuse `src/application/transport/inbox.rs` value types directly (`InboundEventPayload`, `MAX_INBOUND_EVENT_PAYLOAD_BYTES`, `InboundPayloadDigest`, `SafeHeaderFacts`, `InboundContentType`) and `src/application/transport/mod.rs` fencing types (`ExecutionLease`, `ExecutionId`, `WorkerId`) WITHOUT widening chat-messaging `TransportKind` or colliding with chat `InboundEventWorker`.
  2. Add SQL helper `public.valid_webhook_delivery_ignore_reason(reason text)` and table `public.workflow_webhook_deliveries` in `migrations/20260817000000_init_schema.sql`:
     - Exact `valid_webhook_delivery_ignore_reason` allowlist matching EVERY `TriggerRefusalReason::code()` plus `'filter_not_matched'` and `'role_refused'` (`F1`):
       `ARRAY['filter_not_matched', 'binding_paused', 'actor_inactive', 'rate_limited', 'schema_mismatch', 'budget_exceeded', 'sandbox_blocked', 'unavailable', 'unit.archived', 'room.step_unsupported', 'knowledge.trigger_above_ceiling', 'knowledge.request_above_level', 'publication.resource_outside_unit', 'binding.resource_outside_unit', 'admission.resource_outside_unit', 'role_refused', 'key_conflict']`.
       Verified by a Rust/SQL parity test asserting every `TriggerRefusalReason` variant passes `valid_webhook_delivery_ignore_reason`.
     - Columns & constraints:
       - `id uuid NOT NULL`, `company_id uuid NOT NULL`, `trigger_id uuid NOT NULL`, `idempotency_key text NOT NULL` (`1..=256`, non-blank, no control chars), `correlation_id uuid NOT NULL`, `raw_payload bytea NOT NULL` (`1..=1048576`), `content_type text` (nullable `1..=255`, no control chars), `content_hash bytea NOT NULL` (`octet_length = 32`), `safe_header_facts jsonb DEFAULT '{}'::jsonb NOT NULL` (`public.valid_inbound_safe_header_facts(safe_header_facts)`).
       - `status text DEFAULT 'pending'::text NOT NULL` (`pending|processing|retryable|completed|ignored|dead_letter`), `attempt_count integer DEFAULT 0 NOT NULL`, `max_attempts integer DEFAULT 5 NOT NULL` (`0 <= attempt_count <= max_attempts`, `max_attempts > 0`), `available_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
       - `ignore_reason text` (`(status = 'ignored') = (ignore_reason IS NOT NULL)` and `ignore_reason IS NULL OR public.valid_webhook_delivery_ignore_reason(ignore_reason)`).
       - `last_error_class text`, `last_error_detail text` (`status IN ('retryable','dead_letter') = (last_error_class IS NOT NULL)`, `last_error_class IN ('invalid_payload','transient','lease_expired','internal')`, `last_error_detail IS NULL OR (octet_length(last_error_detail) <= 512 AND last_error_class IS NOT NULL)`).
       - `admitted_run_id uuid` (`admitted_run_id IS NULL OR status = 'completed'`), with **column-targeted composite FK** (`F4`):
         `CONSTRAINT workflow_webhook_deliveries_run_fk FOREIGN KEY (company_id, admitted_run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE SET NULL (admitted_run_id)`.
       - `execution_id uuid`, `owner_worker_id uuid`, `locked_at timestamptz`, `lock_expires_at timestamptz` (all non-null & `lock_expires_at > locked_at` iff `status = 'processing'`, else all NULL).
       - `received_at timestamptz NOT NULL`, `processed_at timestamptz` (`status IN ('completed','ignored','dead_letter') = (processed_at IS NOT NULL)`), `created_at`, `updated_at`.
       - `PRIMARY KEY (company_id, id)`; `UNIQUE (company_id, trigger_id, idempotency_key)`; FK `(company_id, trigger_id) -> workflow_webhook_triggers(company_id, id) ON DELETE CASCADE`.
       - Indexes: pending/claimable partial `(available_at, id) WHERE status IN ('pending', 'retryable')`, lease-expiry partial `(lock_expires_at) WHERE status = 'processing'`, per-trigger history/pruning `(company_id, trigger_id, received_at DESC, id DESC)`.
  3. **Duplicate `idempotency_key` & bounded retention (`S3`):**
     - `ON CONFLICT (company_id, trigger_id, idempotency_key) DO NOTHING`: any duplicate key (including a custom `idempotency_key_path` colliding with an earlier delivery even if payload bytes differ) preserves the first stored delivery, admits zero additional runs, and returns `Duplicate(existing_id)` -> `202 Accepted` idempotently (logging a warning when `content_hash` differs).
     - On `store_authenticated` (new row), prune up to 64 oldest terminal (`completed|ignored|dead_letter`) rows exceeding `trigger.max_dedup_rows` or `trigger.retention_days`; additionally expose `prune_expired_deliveries(batch_limit)` called periodically by `WebhookTriggerWorker`.

### `ET-P02-D2` / r2 — Encrypted Dual-Secret Rotation (`(company_id, trigger_id, slot)` AAD) & KEK Rotation (`F3`)
- **Decision:**
  1. Honoring `ET-PWI-003 / r1` literally, add `WebhookSecretSlot` (`Primary` -> `"primary"`, `Secondary` -> `"secondary"`) and `CredentialContext::workflow_webhook_trigger_secret(company_id: Uuid, trigger_id: Uuid, slot: WebhookSecretSlot)` in `src/adapters/persistence/credentials/envelope.rs`.
  2. Dual-secret lifecycle port `WebhookSecretManager` (in `src/application/workflow/webhook_trigger.rs`, implemented by `PostgresPersistence`):
     - `mint_or_rotate_secret(company_id, trigger_id, grace_window: Duration) -> AppResult<SecretString>`:
       - Generates 32-byte CSPRNG secret (`whsec_<base64>` 49 chars), opens a transaction locking `(company_id, trigger_id)` `FOR UPDATE`, seals new secret under `WebhookSecretSlot::Primary`:
       - **If `encrypted_primary_secret IS NOT NULL` AND `grace_window > Duration::ZERO`:** decrypts existing `encrypted_primary_secret` under `Primary` context and re-seals under `Secondary` context (`secondary_expires_at = clock_timestamp() + grace_window`), storing new primary + re-sealed secondary in one atomic `UPDATE`.
       - **If `grace_window == Duration::ZERO` (immediate revocation) OR `encrypted_primary_secret IS NULL`:** writes new `encrypted_primary_secret` and explicitly clears `encrypted_secondary_secret = NULL, secondary_expires_at = NULL`.
       - Returns plaintext `SecretString` once; never retrievable afterwards.
     - `expire_secondary_secret(company_id, trigger_id)`: clears `encrypted_secondary_secret = NULL, secondary_expires_at = NULL`.
  3. Register **two separate nullable KEK rotation inventory entries** in `src/adapters/persistence/credential_rotation.rs`:
     - `workflow_webhook_triggers.encrypted_primary_secret` (`WHERE encrypted_primary_secret IS NOT NULL`, `CredentialContext::workflow_webhook_trigger_secret(company_id, id, Primary)`)
     - `workflow_webhook_triggers.encrypted_secondary_secret` (`WHERE encrypted_secondary_secret IS NOT NULL`, `CredentialContext::workflow_webhook_trigger_secret(company_id, id, Secondary)`)
     so KEK rotation rewraps both primary and active secondary secrets without touching `NULL` columns.

### `ET-P02-D3` / r2 — Pluggable `WebhookSignatureVerifier`, Pre-Parse Ingress Rate Limit & Fail-Closed HTTP Route (`F5`, `S2`)
- **Decision:**
  1. Create `src/adapters/webhooks/` (`mod.rs`, `verifiers.rs`, `ingress.rs`, `rate_limit.rs`):
     - Shared constant-time HMAC-SHA256 verification using `ring::hmac::verify` directly (`S2`, matching `resend_api/signature.rs` — zero duplicated crypto code).
     - Hard signature header bounds (`F5`): max header value length `2048` bytes; max **8** candidate signatures per header in `StandardWebhooksV1` and `StripeV1` (excess candidates rejected before HMAC verification).
     - `WebhookSignatureVerifier` trait implemented for all 5 `WebhookVerifierKind` variants:
       - `StandardWebhooksV1`: `webhook-id`, `webhook-timestamp` (±300s default, configurable `10..=3600`), `webhook-signature` (up to 8 `v1,<base64>` entries; strips `whsec_` prefix and base64-decodes key bytes, fallback raw bytes), signs `"{id}.{timestamp}.{raw_body}"`.
       - `StripeV1`: `Stripe-Signature` (`t=<unix>`, up to 8 `v1=<hex>` entries, ±300s default), signs `"{t}.{raw_body}"`.
       - `GitHubSha256`: `X-Hub-Signature-256` (`sha256=<hex>`), optional `X-GitHub-Delivery`, signs `raw_body`.
       - `LinearSha256` (`F5`): **ALWAYS verifies `Linear-Signature` (`<hex>` HMAC-SHA256 over raw bytes) FIRST** before touching JSON! Optional `Linear-Delivery` header; after valid HMAC, enforces ±300s replay window on `Linear-Timestamp` header (if present) or `webhookTimestamp` numeric ms field in JSON body (if present).
       - `GenericHmacSha256`: configurable `verifier_config` (`signature_header`, `signature_prefix`, `encoding: hex|base64`, optional `timestamp_header`, `tolerance_seconds`, `delivery_id_header`). If `timestamp_header` is configured, requires valid timestamp within tolerance and signs `"{ts}.{raw_body}"`; otherwise signs `raw_body`.
  2. **Pre-JSON-parse ingress rate limiter (`F5`):**
     - Bounded in-process per-trigger sliding-window rate limiter (`WebhookIngressRateLimiter`, bounded LRU/map cap `4096` triggers) enforced on `POST /hooks/{company_slug}/{endpoint_key}` right AFTER signature verification and BEFORE JSON parsing or `workflow_webhook_deliveries` insert. Uses `max(trigger.max_runs_per_minute * 4, 60)` ingress requests/minute (allowing filtered-out noise while blocking verified floods with `429 Too Many Requests` before JSON parse / DB write; overridable in tests!).
  3. Route `POST /hooks/{company_slug}/{endpoint_key}` mounted in `src/adapters/http/routes/webhooks/mod.rs` (public, zero session cookies):
     1. Bounded raw body read (`MAX_INBOUND_EVENT_PAYLOAD_BYTES + 1` = 1 MiB + 1) -> `413 Payload Too Large` if > 1 MiB, `400 Bad Request` if empty (zero DB lookup).
     2. Resolve `(company_slug, endpoint_key)`. If unknown, `status != 'active'`, `encrypted_primary_secret IS NULL`, or `!company_execution_policy.allows_external_triggers(company_id)` -> **uniform `401 Unauthorized`** (`"Webhook verification failed"`, zero disclosure).
     3. Decrypt `encrypted_primary_secret` (`Primary` slot) and non-expired `encrypted_secondary_secret` (`Secondary` slot); run `WebhookSignatureVerifier`. Failure -> **uniform `401 Unauthorized`** + `webhook_signature_failed` metric (zero JSON parse, zero inbox write).
     4. Enforce per-trigger `raw_body.len() <= trigger.max_payload_bytes` -> `413 Payload Too Large` before JSON parse / inbox write.
     5. Enforce pre-JSON-parse `WebhookIngressRateLimiter` -> `429 Too Many Requests` before JSON parse / inbox write.
     6. Validate JSON body (`serde_json::from_slice::<Value>(&raw_body)`) -> `400 Bad Request` on malformed JSON before inbox write (also enforces `LinearSha256` JSON `webhookTimestamp` tolerance if applicable and extracts `$.path` `idempotency_key_path` if configured).
     7. Compute bounded deterministic `idempotency_key` (`idempotency_key_path` -> verifier `delivery_id` -> `sha256(timestamp || ":" || raw_body)`), store atomically in `workflow_webhook_deliveries`, increment `webhook_triggers_received_total`, wake `WebhookTriggerWorker` via `Arc<Notify>`, and return **`202 Accepted`** idempotently!

### `ET-P02-D4` / r2 — Bounded Filter/Projection Engine & Atomically Lease-Fenced `WebhookTriggerWorker` (`F1`, `F2`, `S1`, `S2`, `S3`)
- **Decision:**
  1. Create `src/domain/workflow/webhook_filter.rs` (pure domain, reuses `src/domain/workflow/expression.rs` exact decimal/JSON equality & comparison):
     - Explicit bounds (`S1`): max **32** filter rules, max **64** items per `in`/`not_in` list, max **16** path segments / **256** bytes per JSON path, max recursion depth **8** and max **64 KiB** output size in `project_webhook_input`.
     - Safe `extract_json_path`, declarative `evaluate_filter_rules` (`eq`, `ne`, `in`, `not_in`, `exists`, `gt`, `ge`, `lt`, `le`, `contains`, `starts_with`), and `project_webhook_input` (with safe `$meta.{trigger_slug, received_at, delivery_id, idempotency_key}` and `$payload`).
  2. **Atomic lease fencing inside `PostgresPersistence::admit` (`F2`):**
     - Add `WebhookDeliveryFence { delivery_id: Uuid, execution_id: Uuid, owner_worker_id: Uuid }` as `pub delivery_lease: Option<WebhookDeliveryFence>` on `ExternalTriggerClaim` (`src/application/workflow/trigger_admission.rs`) and `ExternalTriggerAdmissionRequest`.
     - Add `ExternalAdmissionOutcome::LeaseLost` to `TriggerAdmissionService`.
     - In `PostgresPersistence::admit`:
       - `claim_holds`: when `claim.delivery_lease = Some(fence)`, verifies & locks `SELECT id FROM workflow_webhook_deliveries WHERE company_id=$1 AND id=$2 AND trigger_id=$3 AND status='processing' AND execution_id=$4 AND owner_worker_id=$5 AND lock_expires_at > clock_timestamp() FOR UPDATE`. If absent/expired -> rolls back as `AdmissionResult::Stale` (no run created!).
       - `settle_claim`: when `claim.delivery_lease = Some(fence)` (for BOTH `Created(run)` AND `Replayed(run)`!), atomically updates `workflow_webhook_deliveries SET status='completed', admitted_run_id=$run, processed_at=clock_timestamp(), execution_id=NULL, owner_worker_id=NULL, locked_at=NULL, lock_expires_at=NULL, updated_at=clock_timestamp()` in the **same transaction** as `workflow_runs`!
       - `admission_refusal_claims::settle_on`: when `claim.delivery_lease = Some(fence)`, atomically settles `workflow_webhook_deliveries` to `status='ignored', ignore_reason='role_refused', processed_at=clock_timestamp(), execution_id=NULL, owner_worker_id=NULL, locked_at=NULL, lock_expires_at=NULL` in the same transaction as the role refusal!
     - In `TriggerAdmissionService::admit_external`: when `AdmissionResult::Stale` occurs and `request.delivery_lease` is `Some(fence)`, check `store.delivery_lease_active(company, fence)` before retrying binding reconfiguration: if the lease is gone, return `Ok(ExternalAdmissionOutcome::LeaseLost)` immediately (preventing stale-worker retry!).
  3. Create `src/application/workflow/webhook_trigger_worker.rs` + `src/adapters/persistence/workflow/webhook_deliveries.rs`:
     - `reap_expired_leases` mirrors `inbound_event/mod.rs:L337-L340` defensive predicate (`status = 'processing' AND (lock_expires_at IS NULL OR lock_expires_at <= clock_timestamp())`), moving exhausted attempts to `dead_letter(lease_expired)` and remaining attempts to `retryable(lease_expired)` with backoff (`S3`).
     - Fair per-company round-robin `claim_pending` (`FOR UPDATE SKIP LOCKED`, `WEBHOOK_DELIVERY_LEASE = 60s`, `WEBHOOK_DELIVERY_BATCH = 8`, `MAX_WEBHOOK_DELIVERY_ATTEMPTS = 5`).
     - On `FilterNotMatched`, permanent `Refused(reason)` -> fenced `mark_ignored(lease, reason.code())`. On `Admitted(run)` / `RoleRefused(_)` -> already settled atomically inside `PostgresPersistence::admit`! On `LeaseLost` -> stop without touching the delivery! On `Transient` -> fenced `mark_retryable_or_dead_letter(lease, "transient", detail)` with exponential backoff (`5s * 2^(attempt-1)` capped at `300s`).
     - Periodic retention sweep (`prune_expired_deliveries`) on idle ticks (`S3`) and strict poison-batch `MoreWaiting` semantics (`src/application/AGENTS.md`).
     - Wire into `WorkflowEngine::spawn` (`src/infra/workflow.rs:L502`) matching its `Vec<(&'static str, JoinHandle<()>)>` + `Arc<Notify>` wakeup + graceful `CancellationToken` shutdown pattern (`S2`).

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `migrations/20260817000000_init_schema.sql` (`workflow_webhook_deliveries`, `valid_webhook_delivery_ignore_reason`) | `WebhookDeliveryInbox`, `WebhookDeliveryQueue`, Phase 04 receipt inspector, `.sqlx/` | Exact `ExecutionLease` CHECKs, Rust/SQL `ignore_reason` parity, `ON DELETE SET NULL (admitted_run_id)`, `(company_id, trigger_id, idempotency_key)` UNIQUE, regenerate `.sqlx/` | `webhook_trigger_ingress_`, `webhook_trigger_worker_`, `sqlx prepare --check` |
| `CredentialContext` & `credential_rotation.rs` | `workflow_webhook_triggers.{encrypted_primary_secret, encrypted_secondary_secret}` | Bind AAD to `(company_id, trigger_id, slot)` (`ET-PWI-003/r1`), cover both nullable columns in KEK rotation inventory | `webhook_trigger_ingress_`, KEK rotation test |
| `ExternalTriggerClaim` & `PostgresPersistence::admit` | `trigger_admission.rs`, `admission.rs`, `admission_refusal_claims.rs`, `external_triggers.rs` | Atomic `ExecutionLease` fencing + settlement inside `PostgresPersistence::admit`; `LeaseLost` short-circuit | `webhook_trigger_worker_`, `trigger_admission_spine_` |
| `src/domain/workflow/expression.rs` | `webhook_filter.rs` (`pub(crate)` for `equal`/`compare`) | Reuse exact decimal/JSON comparison; bound rules/list/depth/output | `webhook_trigger_verifier_`, `webhook_trigger_worker_` |
| `src/adapters/http/routes/webhooks/mod.rs`, `AppState`, `src/infra/workflow.rs` | `POST /hooks/{company_slug}/{endpoint_key}`, `WebhookTriggerWorker` supervised spawn | Public unauthenticated route, pre-JSON-parse ingress rate limit, graceful shutdown | `webhook_trigger_ingress_`, `webhook_trigger_worker_` |

## Acceptance Mapping

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Pluggable `WebhookSignatureVerifier` (all 5 schemes), header bounds & dual-secret verification | `src/adapters/webhooks/verifiers.rs` | Valid/invalid/truncated/oversized/stale (>5 min) signatures across all 5 schemes (`LinearSha256` HMAC before JSON timestamp); >8 signature candidates rejected; dual-secret accepts primary & non-expired secondary, rejects expired secondary | `logs/ET-P02-B1-R2.evidence.json` (`webhook_trigger_verifier_`: 4/4 PASS) | PASS |
| AC2: Fail-closed `POST /hooks/{company_slug}/{endpoint_key}`, dual-secret rotation, KEK rotation, ingress rate limit & idempotent `202 Accepted` | `src/adapters/http/routes/webhooks/triggers.rs`, `src/adapters/webhooks/ingress.rs`, `webhook_deliveries.rs`, `credential_rotation.rs` | Invalid signature, stale timestamp, unknown `endpoint_key`, cross-company swap, paused trigger, oversized payload, ingress flood (`429`), and malformed JSON all fail closed BEFORE `workflow_webhook_deliveries` insert with zero disclosure; dual-secret rotation (grace > 0 & grace == 0 immediate revoke) + KEK rewrap work cleanly; duplicate `X-GitHub-Delivery`/`webhook-id` returns `202` idempotently without duplicate row/run | `logs/ET-P02-B1-R2.evidence.json` (`webhook_trigger_ingress_`: 1/1 PASS) | PASS |
| AC3: Bounded filter/projection, Rust/SQL `ignore_reason` parity & atomically lease-fenced `WebhookTriggerWorker` | `webhook_filter.rs`, `webhook_trigger_worker.rs`, `webhook_deliveries.rs`, `admission.rs` | Every `TriggerRefusalReason` passes SQL `valid_webhook_delivery_ignore_reason`; non-matching settles `ignored(filter_not_matched)` with 0 runs; matching projects fields + metadata and atomically settles `completed(admitted_run_id)`; expired lease prevents stale-worker admission (`LeaseLost`); `retryable -> claim_pending -> processing -> completed` & dead-letter exhaustion work cleanly (`F1`); >128B/special-char keys & cross-trigger shared event IDs admit cleanly (`F2`); permanent `InvalidPayload` dead-letters on attempt 1 (`F3`); poison-batch test proves no hot-spin; two competing workers racing on mixed matching/non-matching/duplicate Stripe & GitHub burst admit exact-once per unique matching event | `logs/ET-P02-B1-R2.evidence.json` (`webhook_trigger_worker_`: 5/5 PASS, `trigger_admission_spine_`: 4/4 PASS) | PASS |
| AC4: Repo hygiene & boundary checks | `cargo fmt --check`, `git diff --check`, `clippy -D warnings`, `integration-boundary.py`, `check-integration-docs.py`, `sqlx prepare --check`, `source_modules` | Zero warnings, zero boundary violations, `.sqlx/` matches migrated schema (`transport-boundary-check.sh` NOT EXERCISED locally — host lacks `rg`) | `logs/ET-P02-B1-R2.evidence.json` (PASS; `transport-boundary-check.sh` NOT EXERCISED) | PASS (partial: `rg` missing locally) |

## Check Results
- `ET-P02-B1-R1` (`7aea5de8ec0c1a1bc076800d2eb9041fa5742ff53bfcb378020329139aa0afaf`): Reviewer B returned `FAIL` (`ET-P02-B1-R1-N1`, findings `F1`–`F3`, suggestions `S1`–`S2`).
- `ET-P02-B1-R2` (`d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`, fresh PostgreSQL 18.7 DB `openbot_p02r2_c747e4e877`, log `logs/ET-P02-B1-R2-verify.txt`):
  - Addressed `ET-P02-B1-R1-F1` (`claim_pending` clears `last_error_class`, `last_error_detail`, `ignore_reason`, `processed_at`), `F2` (admission `IdempotencyKey` derived from `wh:<delivery_id.simple()>`), `F3` (fenced `mark_dead_letter` settling permanent `InvalidPayload` on attempt 1), and adopted `S1` (`AS` word aliases, clamped backoff exponent, `fetch_optional` duplicate lookup).
  - `sqlx migrate run`: PASS (`Applied 20260817000000/migrate init schema`)
  - `cargo sqlx prepare --check -- --all-targets`: PASS
  - `cargo fmt --all -- --check`: PASS
  - `git diff HEAD --check`: PASS
  - `python3 scripts/integration-boundary.py`: PASS
  - `python3 scripts/check-integration-docs.py`: PASS
  - `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`: PASS (0 warnings)
  - `cargo test --test source_modules -- --nocapture`: PASS (8 passed, 0 failed)
  - `cargo test --lib webhook_trigger_verifier_ -- --nocapture`: PASS (4 passed, 0 failed)
  - `cargo test --lib webhook_trigger_ingress_ -- --nocapture`: PASS (1 passed, 0 failed)
  - `cargo test --lib webhook_trigger_worker_ -- --nocapture`: PASS (5 passed, 0 failed)
  - `cargo test --lib trigger_admission_spine_ -- --nocapture`: PASS (4 passed, 0 failed)
  - `scripts/transport-boundary-check.sh`: NOT EXERCISED (host lacks `rg`; required in CI)
