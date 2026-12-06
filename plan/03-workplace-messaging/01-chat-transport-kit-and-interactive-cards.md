# 01 — Chat Transport Kit and Interactive Cards

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Introduce the reusable **Chat Transport Kit** and **Interactive Card / Decision Callback**
contracts so Slack (Step 02), Microsoft Teams (Step 03), and WhatsApp (Step 04) plug into
`InboundEventWorker`, `DeliveryWorker`, Rooms, and `decision.human` without duplicating ingress
guards, chunking, rate limiting, reconciliation, or approval authorization logic.

Depends on the existing transport spine in `src/domain/entities/transport/` and
`src/application/transport/`.

## Batch 01A — Domain vocabulary and schema extensions

Extend `src/domain/entities/transport/` and `migrations/20260817000000_init_schema.sql` (regenerate
`.sqlx` against a fresh database):

- Expand `TransportKind` (no wildcard matches; compiler-checked across every match site) with:
  - `Slack`
  - `MicrosoftTeams`
  - `WhatsApp`
- Add transport-neutral **interactive prompt** value objects in `src/domain/entities/transport/interactive.rs`:
  - `InteractivePromptKind` (`HumanDecision`, `ActionApproval`, `ConnectAppCard`—reused by Plan 05)
  - `InteractivePrompt`: immutable prompt ID, title, bounded markdown summary, metadata pairs,
    and an ordered list of typed `InteractiveAction` buttons (`action_id`, label, style,
    `confirm_required`).
  - `InteractiveCallback`: verified provider actor `QualifiedIdentity`, `ChannelBindingId`,
    external message key, `prompt_id`, `action_id`, optional free-text note, and provider
    callback correlation ID.
- Extend `channel_bindings` and `transport_installations` in the init schema:
  - Installation credential ciphertexts stored via the existing versioned AES-256-GCM credential
    envelope (`src/adapters/crypto/`), never plaintext.
  - Explicit `binding_access_grants` audit columns (`granted_by_user_id`, `granted_at`,
    `external_conversation_kind`, `observed_member_count`) enforcing that every non-email binding
    carries recorded manager consent.
  - `interactive_prompt_deliveries` table keyed by `(company_id, prompt_id, binding_id)` mapping
    an OpenBots decision/approval ID to the provider's external message key so clicking a button on
    one channel updates/disables cards mirrored on other channels.

**Avoid duplication:** Reuse existing `ChannelBinding`, `ExternalThreadKey`, `ExternalMessageKey`,
`MessageDelivery`, and `MessageDeliveryPart` tables rather than inventing per-provider message or
outbox tables.

**Focused checks:** `chat_transport_domain_` unit tests covering `TransportKind` round-trips,
bounded `InteractivePrompt` validation, and composite-FK tenant integrity tests on
`interactive_prompt_deliveries`.

## Batch 01B — Reusable Chat Transport Kit (ingress guard + delivery engine)

Create `src/application/transport/chat_kit/` and `src/adapters/protocols/chat_kit/`:

1. **`WebhookAdmissionGuard` (`src/adapters/http/routes/webhooks/guard.rs`):**
   - Single reusable Axum extractor/helper enforcing:
     - Strict body byte cap (`MAX_INBOUND_EVENT_PAYLOAD_BYTES`, 1 MiB) before parsing
     - Constant-time HMAC / JWT signature verification via a small `WebhookVerifier` trait
     - Replay timestamp window check (default ±5 min)
     - Atomic persistence into `InboundEventInbox::store_authenticated` before returning `200 OK`
     - Immediate `MonitoredInboundEventInbox` metrics emission
2. **`ChatDeliveryEngine` (`src/application/transport/chat_kit/delivery.rs`):**
   - Wraps provider-specific `ChatEgressClient` implementations with shared resilient behavior:
     - **Deterministic message chunking** (respecting provider character/block limits and UTF-8 /
       markdown code-fence boundaries) into ordered `MessageDeliveryPart`s
     - **Per-installation & per-conversation token-bucket pacing** honoring provider `Retry-After`
       headers without starving other companies in `DeliveryWorker`'s round-robin batch
     - **Ambiguous-outcome state machine:** network timeouts/5xx after request dispatch transition
       the part to `outcome_unknown` and schedule bounded reconciliation (`reconcile_part`) via
       non-secret idempotency markers before allowing retry
     - **Zero-egress choke point:** all outbound HTTP clients are constructed through
       `src/adapters/guarded_http.rs` so sandbox companies (Plan 01) and SSRF policies apply
       uniformly
3. **`InteractiveCallbackRouter` (`src/application/transport/chat_kit/interactivity.rs`):**
   - Consumes normalized `InteractiveCallback` events from `InboundEventWorker` inside a single
     database transaction:
     - Resolves `QualifiedIdentity` -> linked OpenBots `person` `Principal` (refuses unlinked
       external principals with an ephemeral "Link your OpenBots account to approve" hint)
     - Authorizes the principal through the exact same `DecisionService` / `ActionApprovalService`
       gate used by `/ui/workflow-decisions/{id}`
     - Settles the decision idempotently (if already settled by another reviewer or via `/ui`,
       returns an informative "Already decided by X" card update without erroring)
     - Enqueues card-refresh deliveries to update the message state (`Approved by Maya at 09:15`)
       across all bound channels where that prompt was posted

**Focused checks:** `chat_kit_delivery_` and `chat_kit_interactivity_` database-backed tests:
- Chunking preserves code fences and part ordering across restarts.
- `Retry-After` pacing backs off only the throttled installation while other tenants keep draining.
- Competing-claimants test: two concurrent `InteractiveCallback` settlements for the same
  `decision.human` step race cleanly—exactly one settles the decision and the second receives a
  deterministic already-settled response.
- Unlinked provider user cannot approve a decision even if they can read the channel.
