# Phase `p01` Task Record — Chat Transport Kit and Interactive Cards

## Metadata
- **Plan:** `03-workplace-messaging` (`/Users/mac02/dev/openbot/plan/03-workplace-messaging/README.md`)
- **Phase ID:** `p01`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/03-workplace-messaging/01-chat-transport-kit-and-interactive-cards.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Skill dir:** `/Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/03-workplace-messaging/phases/p01/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High) (`gemini-4-neon-high`, confirmed in session)
- **Reviewer (B):** `85bd5477-b9d4-4eb0-b8d7-879a2728bbe6` (`TypeName: "reviewer"`, pre-authorized fallback `gemini-4-neon-high` via `invoke_subagent` `Model: "inherit"`, `Workspace: "inherit"`) because `agy usage --json` reported `Claude and GPT models` `3p-weekly` at `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h: disabled`; `Gemini Models` `gemini-weekly: 61%`, `gemini-5h: 93%`.
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `2a43e27ef1fbd320f19ed4741437de2c6b4b356f`
- **Current HEAD / digest:** `2a43e27ef1fbd320f19ed4741437de2c6b4b356f`, frozen R2 digest `6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad` (`WM-P01-B1-R2`)
- **Snapshot exclusions:** `plan/03-workplace-messaging/COORDINATION.md`, `plan/03-workplace-messaging/phases/p01/docs`
- **Preserved pre-existing changes:** `output/website-previews/v2-smb-brand-editorial.png`
- **Prerequisites:** Transport-neutral spine (`plan/slack-integration` steps 01–11) already landed in `2a43e27ef1fbd320f19ed4741437de2c6b4b356f`. All 6 `plan/03-workplace-messaging/*` docs are already registered in `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs:L403-L408`).
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/03-workplace-messaging/COORDINATION.md` (last checked rev `1`, pinned at `logs/coordination-rev1.md`; notices: `WM-PWI-001/r1`, `WM-PWI-002/r1`, `WM-PWI-003/r1`, `WM-PWI-004/r1` — all acknowledged).
- **Applicable instructions:** `/Users/mac02/dev/openbot/AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`.
- **Status:** `accepted in phase` (`WM-P01-B1-R2` explicit **PASS** via `WM-P01-B1-R2-N1`; digest `6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad` verified unchanged; Reviewer B `85bd5477-b9d4-4eb0-b8d7-879a2728bbe6` terminated cleanly at phase boundary).

---

## Architecture Gate `WM-P01-D1` (Revision 2 — supersedes Revision 1 after `WM-P01-D1-R1`)

> **Revision history:**
> - **Rev 1 (`WM-P01-D1-R1` -> CHANGES REQUESTED, `WM-P01-D1-R1-N1`):** Proposed initial schema/domain/Chat-Kit design; failed on `F1` (standalone card-refresh `external_destination` incompatible with `ExternalDestination::parse` and deployment-wide standalone key), `F2` (commit-time `23514`, untyped `submit_on` conflicts, `ConnectAppCard`/`LeaseLost`/`lock_timeout`/wakeups), `F3` (missing worker-level callback validation and active-binding/installation checks), `F4` (`ChatDeliveryReconciler` vs workflow provenance guards, multi-part aggregation/error/cancellation rules, `external_messages`, bounded probe cap), and `F5` (`OAuthClientSecret` serde spelling, append-only audit trigger + composite FKs + transport FK + bounds, async `WebhookVerifier`, direct `guarded_http::client`, bounded token-bucket `ChatRateLimiter`).
> - **Rev 2 (current):** Incorporates all five fixes (`F1`–`F5`) directly into D1.1–D1.5 and Contract Impact below.

### D1.1 — Transport vocabulary, credential kinds, and failure class extensions
- **Decision:**
  1. Expand `TransportKind` (`src/domain/entities/transport/mod.rs`) to `{Email, Slack, MicrosoftTeams, WhatsApp}` with single canonical SQL/serde/Display/FromStr spellings: `"email"`, `"slack"`, `"microsoft_teams"`, `"whatsapp"`. Use explicit serde renames (`#[serde(rename = "email")]`, `#[serde(rename = "slack")]`, `#[serde(rename = "microsoft_teams")]`, `#[serde(rename = "whatsapp")]`) so `WhatsApp` serializes as `"whatsapp"` (never `"whats_app"`).
     - `requires_installation()` returns `false` for `Email` and `true` for `Slack | MicrosoftTeams | WhatsApp`.
     - Update SQL function `public.transport_requires_installation(text)` and all 4 transport `CHECK` constraints (`channel_bindings_transport_check`, `inbound_events_transport_check`, `message_deliveries_transport_check`, `participant_identities_transport_check`) identically.
     - No wildcard matches on `TransportKind`; every match site is compiler-checked.
  2. Expand `IntegrationCredentialKind` (`src/domain/entities/transport/integration.rs`) using `stored_enum!` (`#[serde(rename_all = "snake_case")]`) with:
     - `WebhookSigningSecret => "webhook_signing_secret"`
     - `WebhookVerifyToken => "webhook_verify_token"`
     - `OauthClientSecret => "oauth_client_secret"` (specifically `OauthClientSecret`, NOT `OAuthClientSecret`, so `snake_case` serializes to `"oauth_client_secret"` matching SQL/FromStr — resolves `F5`).
     - Update `integration_credentials_kind_check` and update the unknown-kind unit test (`integration.rs:L361`) to test an unknown value (`"bogus_secret"`). All credentials continue to use `enc:v2` AES-256-GCM envelope encryption via `src/adapters/persistence/credentials/envelope.rs`.
  3. Expand `FailureClass` (`src/domain/entities/transport/delivery.rs`) and SQL `valid_delivery_failure_class(text)` with:
     - `WindowExpiredTemplateRequired => "window_expired_template_required"` (`is_worth_retrying() == false`)
     - `ReconciledPartContinuation => "reconciled_part_continuation"` (`is_worth_retrying() == true`, used when a multi-part delivery reconciles one `outcome_unknown` part as delivered while sibling `prepared`/`retryable` parts remain, satisfying `message_deliveries_error_check` — resolves `F4`).
- **Invariants:**
  - `every_stored_enum_matches_its_database_constraint`, `stored_enums_have_one_spelling_across_sql_serde_and_parsing`, and `rust_and_sql_agree_on_which_transports_require_an_installation` prove bidirectional Rust/SQL equality.

### D1.2 — Explicit binding consent grants, non-secret metadata, `interactive_prompt_deliveries`, `interactive_callback_audits`, and binding-attributed notifications
- **Decision:**
  1. Reuse existing `integration_installations`, `integration_credentials`, `channel_bindings`, `binding_audit_events`, `external_threads`, `external_messages`, `message_deliveries`, and `message_delivery_parts`.
  2. **Explicit manager consent on `channel_bindings`:**
     - Add columns:
       - `granted_by_user_id uuid REFERENCES public.users(id) ON DELETE RESTRICT`
       - `granted_at timestamp with time zone`
       - `external_conversation_kind text`
       - `observed_member_count integer`
     - Add `ExternalConversationKind` (`stored_enum!`): `PrivateChannel => "private_channel"`, `DirectMessage => "direct_message"`, `StandardChannel => "standard_channel"`, `PublicChannel => "public_channel"`, `WhatsappNumber => "whatsapp_number"`. Add to `every_stored_enum_matches_its_database_constraint` and `stored_enums_have_one_spelling_across_sql_serde_and_parsing`.
     - Add `CHECK` constraint `channel_bindings_access_grant_check`:
       - When `transport = 'email'`: all 4 columns MUST be `NULL`.
       - When `transport <> 'email'`: all 4 columns MUST be `NOT NULL`, `external_conversation_kind` in the closed 5-value list, `observed_member_count >= 0`.
     - Add domain struct `BindingAccessGrant { granted_by_user_id: Uuid, granted_at: DateTime<Utc>, external_conversation_kind: ExternalConversationKind, observed_member_count: u32 }` on `ChannelBinding` (`access_grant: Option<BindingAccessGrant>`) and `BindingWrite` (`access_grant: Option<BindingAccessGrant>`).
     - **Same-company grant verification (`F5`):** Inside `ChannelBindingPersistence::create_binding`'s transaction, whenever `write.access_grant` is `Some(grant)`, verify in SQL that `grant.granted_by_user_id` is the company owner or an active `department_members` member of `write.company_id`; reject foreign users with `AppError::Forbidden`.
     - Add `UNIQUE (company_id, id, transport)` (`channel_bindings_company_id_transport_key`) on `channel_bindings` so child tables enforce `(company_id, binding_id, transport)` coherence.
  3. **Non-secret metadata & external thread timestamp:**
     - Add `metadata jsonb DEFAULT '{}'::jsonb NOT NULL` with `CHECK (jsonb_typeof(metadata) = 'object' AND octet_length(metadata::text) <= 8192)` to `integration_installations` and `channel_bindings`; surface `metadata: serde_json::Value` (defaulting to `{}` and validated as a bounded JSON object) on `IntegrationInstallation`, `InstallationWrite`, `ChannelBinding`, and `BindingWrite`.
     - Add nullable `last_inbound_customer_message_at timestamp with time zone` to `external_threads` (for Phase 04's 24-hour customer-care window).
     - Add `reconcile_attempts integer DEFAULT 0 NOT NULL` (`CHECK (reconcile_attempts >= 0)`) to `message_delivery_parts` (for bounded reconciliation exhaustion — resolves `F4`).
  4. **Binding-attributed notification deliveries on `message_deliveries` (resolves `F1`):**
     - Keep `ExternalDestination` strictly email-only (zero changes to `ExternalDestination::parse` or `a_stored_destination_is_read_through_its_own_transport`).
     - Extend `message_deliveries_attribution_check` with an explicit binding-attributed notification arm:
       ```sql
       CONSTRAINT message_deliveries_attribution_check CHECK (
           -- 1. Canonical message delivery (existing)
           ((num_nonnulls(channel_id, principal_id) = 1) AND (message_id IS NOT NULL) AND (source_binding_id IS NOT NULL) AND (destination_binding_id IS NOT NULL) AND (external_destination IS NULL))
           -- 2. Binding-attributed notification (interactive card post/refresh; no canonical message)
           OR ((num_nonnulls(channel_id, principal_id) = 1) AND (message_id IS NULL) AND (source_binding_id IS NULL) AND (destination_binding_id IS NOT NULL) AND (depends_on_delivery_id IS NULL) AND (external_destination IS NULL) AND (purpose = 'notification'::text))
           -- 3. Standalone external notification (existing email bounces/notices)
           OR ((num_nonnulls(channel_id, principal_id) = 0) AND (message_id IS NULL) AND (source_binding_id IS NULL) AND (destination_binding_id IS NULL) AND (depends_on_delivery_id IS NULL) AND (external_destination IS NOT NULL) AND (purpose = 'notification'::text))
       )
       ```
       - Wait: double-check existing canonical message deliveries that also have `external_destination` (explicit email outreach on a message)! In the existing check (line 4121), arm 1 does NOT constrain `external_destination IS NULL` — keep arm 1 **byte-for-byte identical** to existing SQL so explicit-recipient canonical deliveries remain unaffected!
       - In arm 2 (binding-attributed notification): `channel_id` (or `principal_id`) + `destination_binding_id` + `transport` are populated from the target `channel_bindings` row, so the **existing** composite FKs (`message_deliveries_destination_binding_fk` and `message_deliveries_destination_binding_fk_principal_fk`) automatically enforce tenant + target + transport ownership, AND the **existing** partial unique index `(destination_binding_id, idempotency_key) WHERE destination_binding_id IS NOT NULL` enforces binding-scoped (hence tenant-scoped) idempotency with ZERO cross-tenant key collision!
       - In Rust (`src/application/transport/queue.rs` & `src/adapters/persistence/delivery/{mod,enqueue,read}.rs`):
         - Add `BindingNotificationAttribution { target: AddressTarget, destination_binding_id: ChannelBindingId }` and field `pub binding_notification: Option<BindingNotificationAttribution>` on `DeliveryRecord` (mutually exclusive with `attribution` and `external_destination`).
         - Update `DeliveryRecord::sending_company()` to return `Some(self.company_id)` whenever `self.attribution.is_some() || self.binding_notification.is_some()`, preserving per-company round-robin fairness in `DeliveryWorker`.
         - Add `NewBindingNotificationDelivery` + `insert_binding_notification_delivery_on(&mut tx, &delivery)` using `ON CONFLICT (destination_binding_id, idempotency_key) WHERE destination_binding_id IS NOT NULL DO NOTHING`.
         - Update `DeliveryDb::record()` and `src/adapters/persistence/delivery/read.rs` to decode arm 2 cleanly without touching `ExternalDestination::parse`.
  5. **New table `public.interactive_prompt_deliveries` (hardened per `F5`):**
     - Columns: `company_id uuid NOT NULL`, `prompt_id uuid NOT NULL`, `binding_id uuid NOT NULL`, `transport text NOT NULL`, `prompt_kind text NOT NULL`, `decision_id uuid`, `expected_revision bigint`, `expected_artifact text`, `external_thread_key text`, `external_message_key text NOT NULL`, `status text DEFAULT 'active' NOT NULL`, `settled_summary text`, `created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`, `updated_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
     - `PRIMARY KEY (company_id, prompt_id, binding_id)`.
     - Composite FKs:
       - `(company_id) REFERENCES public.companies(id) ON DELETE CASCADE`
       - `(company_id, binding_id, transport) REFERENCES public.channel_bindings(company_id, id, transport) ON DELETE CASCADE` (enforces transport agreement — resolves `F5`)
       - `(company_id, decision_id) REFERENCES public.workflow_decisions(company_id, id) ON DELETE CASCADE`
     - CHECKs:
       - `transport IN ('email', 'slack', 'microsoft_teams', 'whatsapp')`
       - `prompt_kind IN ('human_decision', 'action_approval', 'connect_app_card')`
       - `status IN ('active', 'updated', 'closed')`
       - Decision-binding coherence: `((prompt_kind IN ('human_decision', 'action_approval')) = (decision_id IS NOT NULL)) AND ((decision_id IS NULL) = (expected_revision IS NULL)) AND ((decision_id IS NULL) = (expected_artifact IS NULL)) AND (expected_revision IS NULL OR expected_revision > 0) AND (expected_artifact IS NULL OR expected_artifact ~ '^[0-9a-f]{64}$')`
       - `external_message_key`: non-blank, `<= 998` bytes; `external_thread_key`: `NULL` or non-blank `<= 998` bytes; `settled_summary`: `NULL` or non-blank `<= 512` bytes.
     - Indexes: `(company_id, prompt_id)`, `(company_id, decision_id) WHERE decision_id IS NOT NULL`.
  6. **New append-only table `public.interactive_callback_audits` (hardened per `F5`):**
     - Columns: `id uuid NOT NULL`, `company_id uuid NOT NULL`, `binding_id uuid NOT NULL`, `transport text NOT NULL`, `prompt_id uuid NOT NULL`, `decision_id uuid`, `actor_namespace text NOT NULL`, `actor_subject text NOT NULL`, `resolved_principal_id uuid`, `action_id text NOT NULL`, `callback_correlation_id text NOT NULL`, `outcome text NOT NULL`, `detail text`, `created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
     - `PRIMARY KEY (company_id, id)`.
     - Composite FKs:
       - `(company_id) REFERENCES public.companies(id) ON DELETE CASCADE`
       - `(company_id, binding_id, transport) REFERENCES public.channel_bindings(company_id, id, transport) ON DELETE CASCADE`
       - `(company_id, decision_id) REFERENCES public.workflow_decisions(company_id, id) ON DELETE CASCADE`
       - `(company_id, resolved_principal_id) REFERENCES public.principals(company_id, id) ON DELETE RESTRICT`
     - CHECKs:
       - `transport IN ('email', 'slack', 'microsoft_teams', 'whatsapp')`
       - `actor_namespace`: non-blank `<= 255` bytes; `actor_subject`: non-blank `<= 320` bytes; `action_id`: non-blank `<= 128` bytes; `callback_correlation_id`: non-blank `<= 128` bytes; `detail`: `NULL` or `<= 512` bytes.
       - `outcome IN ('settled', 'already_settled', 'replayed', 'unlinked_actor', 'unauthorized_actor', 'inactive_binding', 'prompt_not_found', 'invalid_action', 'stale_prompt', 'connect_app_acknowledged')`.
     - **Append-only trigger:** `BEFORE UPDATE OR DELETE` trigger invoking `public.reject_interactive_callback_audit_rewrite()` (identical pattern to `reject_binding_audit_rewrite`: rejects every `UPDATE` and every direct `DELETE` with SQLSTATE `23514`, while allowing parent `ON DELETE CASCADE` when `pg_trigger_depth() > 1`).

### D1.3 — Transport-neutral interactive prompt & callback value objects
- **Decision:** Add `src/domain/entities/transport/interactive.rs` with zero provider DTOs:
  - `InteractivePromptId` (UUID wrapper)
  - `InteractivePromptKind` (`HumanDecision`, `ActionApproval`, `ConnectAppCard`), `InteractiveActionStyle` (`Primary`, `Danger`, `Secondary`), `InteractivePromptDeliveryStatus` (`Active`, `Updated`, `Closed`), `InteractiveCallbackAuditOutcome` (10 closed variants matching SQL CHECK)
  - `InteractiveMetadataPair` (`key` 1..=64B, `value` 1..=256B; max 12 pairs)
  - `InteractiveAction` (`action_id` 1..=128 printable non-whitespace ASCII, `label` 1..=75B, `style`, `confirm_required`; 1..=10 actions, unique `action_id`s)
  - `InteractiveDecisionBinding` (`decision_id: Uuid`, `expected_revision: i64` > 0, `expected_artifact: String` 64 lowercase hex)
  - `InteractivePrompt` (validated constructor `parse`/`new`; title 1..=150B, summary_markdown 1..=3000B, `decision_binding.is_some()` iff `kind` is `HumanDecision | ActionApproval`)
  - `InteractiveCallback` (`company_id: Uuid`, `installation_id: Option<InstallationId>`, `actor_identity: QualifiedIdentity`, `binding_id: ChannelBindingId`, `external_message_key: ExternalMessageKey`, `prompt_id: InteractivePromptId`, `action_id: String` 1..=128 printable ASCII, `note: Option<String>` <= 4096B, `callback_correlation_id: String` 1..=128 printable ASCII)
  - `InteractivePromptDelivery`, `InteractiveCardRefreshPayload` (frozen JSON payload for binding-attributed notification deliveries).

### D1.4 — Reusable Chat Transport Kit (`WebhookAdmissionGuard`, `ChatDeliveryEngine`, `ChatDeliveryReconciler`, `ChatHttpClient`)
- **Decision:**
  1. **`WebhookAdmissionGuard` (`src/adapters/http/routes/webhooks/guard.rs` & `src/adapters/protocols/chat_kit/mod.rs` — hardened per `F5`):**
     - `#[async_trait] pub trait WebhookVerifier: Send + Sync`:
       - `fn transport(&self) -> TransportKind`
       - `async fn verify(&self, headers: &HeaderMap, raw_body: &[u8], now: DateTime<Utc>) -> Result<VerifiedWebhookEvent, WebhookRejection>`
     - `admit_webhook(...)`:
       1. Enforces `MAX_INBOUND_EVENT_PAYLOAD_BYTES` (1 MiB) before parsing via `axum::body::to_bytes(body, MAX_INBOUND_EVENT_PAYLOAD_BYTES)` -> `413 Payload Too Large` on oversize.
       2. Rejects empty body (`bytes.is_empty()`) with `400 Bad Request` before invoking `verify`.
       3. Calls `verifier.verify(&headers, &bytes, now).await`. On rejection, returns mapped `StatusCode` (`401`/`400`/`403`/`404`) and emits secret-free monitoring counter (`webhook_admission_rejected_total`, labels `transport` + low-cardinality reason; never logs headers, secrets, or raw payload).
       4. On `VerifiedWebhookEvent::Challenge(response)` -> returns `response` directly without writing to inbox or tenant state.
       5. On `VerifiedWebhookEvent::Admit(event)` -> persists atomically via `MonitoredInboundEventInbox::store_authenticated(event)` BEFORE returning `200 OK`, then triggers `InboundEventWakeups::notify()`. Any storage error returns `500` (never `2xx`).
     - Shared helpers in `src/adapters/protocols/chat_kit/mod.rs`: `verify_hmac_sha256_hex` (constant-time via `hmac` + `sha2` + `subtle::ConstantTimeEq`) and `verify_replay_timestamp` (default ±300s).
  2. **`ChatDeliveryEngine` & `ChatRateLimiter` (`src/application/transport/chat_kit/` — hardened per `F4`, `F5`):**
     - **Deterministic markdown chunking (`chunk_markdown_message`):** splits text to `ChatChunkPolicy { max_chars, max_parts }` (`max_parts <= MAX_DELIVERY_PARTS = 50`) respecting UTF-8 char boundaries, paragraph/newline breaks, and triple-backtick code fences (closing open ```` ``` ```` at end of chunk `k` and reopening ```` ```lang ```` at start of chunk `k+1`). Deterministic `PartKey` (`part:{index}`) and `ContentDigest::sha256_of`.
     - **Bounded token-bucket + `Retry-After` `ChatRateLimiter` (`F5`):**
       - Tracks per-installation and per-conversation pacing state (`PacingScope::{Installation(InstallationId), Conversation { installation_id, conversation_key }}`) in a bounded map (`MAX_PACING_SCOPES = 4_096`), evicting idle/expired entries before insertion so memory is strictly bounded.
       - Enforces BOTH proactive token-bucket pacing (`TokenBucketPolicy { capacity, refill_per_sec }`) AND explicit `Retry-After` cooldown deadlines clamped to `[MIN_RETRY_AFTER = 1s, MAX_RETRY_AFTER = 300s]`.
       - When a scope is throttled, `ChatDeliveryEngine` returns `ProviderSendOutcome::RetryAfter { retry_after, class: FailureClass::RateLimited, detail }` immediately without sleeping inside `DeliveryWorker`, so `DeliveryQueue` reschedules only the throttled delivery (`consumes_attempt = false`) while other companies continue draining in the same `DeliveryWorker` round-robin batch.
     - **`ChatEgressClient` & `ChatDeliveryEngine`:**
       - `ChatEgressClient` trait (`transport`, `chunk_policy`, `pacing_scopes(delivery, part)`, `send_part(delivery, part)`, `reconcile_part(delivery, part)`).
       - `ChatDeliveryEngine<C: ChatEgressClient>` implements `TransportSender`.
       - Network timeouts / 5xx after dispatch return `ProviderSendOutcome::OutcomeUnknown` (never blind retry).
  3. **`ChatDeliveryReconciler` (`src/application/transport/chat_kit/delivery.rs` + `src/adapters/persistence/delivery/reconcile.rs` — hardened per `F4`):**
     - Constant `MAX_RECONCILE_PROBES: i32 = 5`.
     - `reconcile_unknown_part(company_id, delivery_id, part_id, outcome)` runs in ONE transaction with parent-before-part `FOR UPDATE` locking (`message_deliveries` -> `message_delivery_parts`):
       - **Workflow provenance boundary:** Queries `public.workflow_delivery_origin(company_id, delivery_id)`. If `IS NOT NULL`, makes zero mutations and returns `ChatReconcileSettlement::WorkflowOwnedRequiresEvidence` (workflow-owned deliveries settle strictly via `workflow_action_evidence` / `evidence.rs`).
       - For non-workflow deliveries (`origin IS NULL`) currently in `outcome_unknown` with target part in `outcome_unknown`:
         - `ConfirmedDelivered { provider_key }`: marks target part `delivered` (recording `provider_message_key` and `delivered_at`, clearing part errors); when canonical (`message_id IS NOT NULL`, `destination_binding_id IS NOT NULL`) and `provider_key.is_some()`, inserts into `external_messages` (`ON CONFLICT (binding_id, external_message_key) DO NOTHING`) in the same tx; re-aggregates ALL parts of `delivery_id`:
           - If all parts `delivered` -> parent `delivered` (`delivered_at = CURRENT_TIMESTAMP`, errors `NULL`).
           - If `cancellation_requested_at IS NOT NULL` -> marks remaining unfinished parts `dead` (`superseded`), parent via `cancelled_parent_status` (`dead_letter`, `last_error_class = 'superseded'`).
           - Else if unfinished `prepared`/`retryable` parts remain -> parent `retryable` (`available_at = CURRENT_TIMESTAMP`, `last_error_class = 'reconciled_part_continuation'`, satisfying `message_deliveries_error_check`).
         - `ConfirmedNotApplied`:
           - If `cancellation_requested_at IS NOT NULL` -> marks target & unfinished parts `dead` (`superseded`), parent `dead_letter` (`superseded`).
           - Else if `attempt_count >= max_attempts` -> marks target part `dead` (`not_applied_exhausted`), parent `dead_letter` (`not_applied_exhausted`).
           - Else -> marks target part `retryable` (`reconciled_not_applied`), parent `retryable` (`reconciled_not_applied`, `available_at = CURRENT_TIMESTAMP`).
         - `StillUnknown`:
           - Increments `part.reconcile_attempts`. If `reconcile_attempts >= MAX_RECONCILE_PROBES`, marks target part `dead` (`timeout`, `"Reconciliation probes exhausted"`) and re-aggregates parent -> `dead_letter` (`timeout`); otherwise leaves both in `outcome_unknown` (`ChatReconcileSettlement::StillUnknown { probes_used }`).
  4. **`ChatHttpClient` (`src/adapters/protocols/chat_kit/http.rs` — hardened per `F5`):**
     - Uses `crate::adapters::guarded_http::client(&policy, origin)` and `guarded_http::request_url(origin, &request)` directly (NOT `send_authenticated`).
     - Enforces explicit per-request timeout (15s, strictly under `DeliveryWorker`'s 30s `PROVIDER_TIMEOUT`), bounded response body read (256 KiB cap), and secret redaction via `crate::adapters::redaction::redact_text`.
     - Maps HTTP responses deterministically: `2xx` -> `Ok(ChatHttpResponse)`; `429` -> `RateLimited { retry_after (clamped 1..=300s) }`; `401|403` -> `Terminal(Authentication)`; `404|410` -> `Terminal(DestinationUnavailable)`; other `4xx` -> `Terminal(InvalidPayload)`; `5xx` / timeout / post-dispatch transport error -> `OutcomeUnknown`.

### D1.5 — `InteractiveCallbackRouter` & single-transaction decision settlement (hardened per `F1`, `F2`, `F3`)
- **Decision:**
  1. **Worker boundary (`src/application/transport/inbox.rs` + `src/application/services/inbound_event_worker.rs`):**
     - Add `InboundEventDecodeOutcome::InteractiveCallback(Box<InteractiveCallback>)`.
     - Preserve `InboundEventWorker::new(...)`; add `.with_interactive_callbacks(Arc<InteractiveCallbackRouter>)` and optional `.with_delivery_wakeups(Arc<tokio::sync::Notify>)`.
     - Enforce `validate_interactive_callback(event, callback)` BEFORE calling the router (`F3`):
       - `callback.company_id == event.company_id`
       - `callback.actor_identity.transport() == event.transport`
       - `callback.installation_id == event.installation_id` (and `Some(_)` iff `event.transport.requires_installation()`).
       - Any mismatch fails terminally as `InboundEventErrorClass::InvalidPayload`.
  2. **Typed `decisions::submit_on_typed` (`src/adapters/persistence/workflow/decisions.rs` — resolves `F2`):**
     - Expose `pub(crate) async fn submit_on_typed(...) -> Result<DecisionSubmission, DecisionSubmitFailure>` classifying `Closed`, `StalePrompt`, `RetryAccountPrelock`, `Unauthorized`, `InvalidAction(String)`, `TransientDb(AppError)` (including SQLSTATE `55P03`/`57014`/`40001`/`40P01`), and `Internal(AppError)`. Existing `submit_on` delegates to `submit_on_typed` with zero behavior change.
  3. **Single-transaction settlement (`src/adapters/persistence/interactive.rs` implementing `InteractiveCallbackStore`):**
     - Receives `(callback, expected_installation_id, fence: ExecutionLease<InboundEventId>)`.
     - Inside ONE transaction (zero row locks taken before `submit_on_typed`, preserving `decisions.rs`'s exact lock order):
       1. **Active binding & usable installation revalidation (`F3`):** SELECT `channel_bindings` LEFT JOIN `integration_installations` for `(callback.company_id, callback.binding_id)`. Verify binding exists, `binding.transport == callback.actor_identity.transport()`, `binding.installation_id == expected_installation_id`, `binding.status == 'active'`, and `(binding.installation_id IS NULL OR installation.status == 'active')`. If inactive/revoked/mismatched: write `interactive_callback_audits` (`outcome = 'inactive_binding'` if binding belongs to company), complete fenced `inbound_events` (rollback on `LeaseLost`), commit, and return `InactiveBinding`.
       2. **Prompt lookup:** SELECT `interactive_prompt_deliveries` for `(callback.company_id, callback.prompt_id, callback.binding_id)` (checking `transport` match). If absent: audit `prompt_not_found`, complete fenced `inbound_events`, commit, return `PromptNotFound`.
       3. **Explicit identity link check:** SELECT `participant_identities` (`status = 'verified'`, exact `(company_id, transport, namespace, subject)`) JOIN `principals` (`kind = 'person'`, `user_id IS NOT NULL`) JOIN `users`. Never match `observed`, `external_person`, or email/phone claims. If unlinked: audit `unlinked_actor`, complete fenced `inbound_events`, commit, return `UnlinkedActor { hint: "Link your OpenBots account to approve" }`.
       4. **`ConnectAppCard` branch (`F2`):** When `prompt.prompt_kind == ConnectAppCard`, audit `connect_app_acknowledged`, complete fenced `inbound_events`, commit, return `ConnectAppAcknowledged { principal_id, user_id, prompt_id, action_id }` without invoking `submit_on_typed`.
       5. **Decision settlement (`HumanDecision` / `ActionApproval`):** Construct `WorkflowActor::authenticated(user_id)` and `SubmitDecision` (command key `cb:{callback_correlation_id}`), and call `decisions::submit_on_typed(&mut tx, self.app_domain(), &command, self.channel_reply_notices())`:
          - `Ok(submission)` -> query reviewer display label + `submitted_at`, update `interactive_prompt_deliveries` for `(company_id, prompt_id)` to `status = 'updated'`, `settled_summary`, audit `settled` (or `replayed` when `DecisionDisposition::Replayed`), enqueue binding-attributed card-refresh deliveries ONLY for active bindings on active installations where `(company_id, prompt_id)` was posted (`F1`, `F3`), complete fenced `inbound_events` (rollback and return `LeaseLost` if 0 rows affected), commit.
          - `Err(Closed)` -> query winner's `display_label`, `choice`, `submitted_at` from `workflow_decisions` (or `"Decision is closed"` if expired/cancelled), update active `interactive_prompt_deliveries`, audit `already_settled`, enqueue active-binding card refreshes, complete fenced `inbound_events`, commit, return `AlreadySettled { summary, .. }`.
          - `Err(StalePrompt)` -> audit `stale_prompt`, complete fenced `inbound_events`, commit, return `StalePrompt`.
          - `Err(Unauthorized)` -> audit `unauthorized_actor`, complete fenced `inbound_events`, commit, return `UnauthorizedActor`.
          - `Err(InvalidAction(detail))` -> audit `invalid_action`, complete fenced `inbound_events`, commit, return `InvalidAction(detail)`.
          - `Err(RetryAccountPrelock)` / `Err(TransientDb(err))` -> rollback `tx` (do NOT complete `inbound_events`), return `Retryable { class: Superseded | Dependency, .. }` so `InboundEventWorker` retries cleanly (`F2`).
       6. **Commit-time `23514` (`check_workflow_wait_commit`) handling (`F2`):** If `tx.commit().await` fails with SQLSTATE `23514` (`tx` is already rolled back by PostgreSQL), open a **fresh follow-up transaction** to read the settled/expired decision state, record `already_settled` audit, update `interactive_prompt_deliveries` & enqueue active-binding card refreshes, and complete `inbound_events` under the live `ExecutionLease` (returning `LeaseLost` if lease was lost), then commit.
     - **Post-commit wakeups (`F2`):** When `InteractiveCallbackExecution::Completed` reports `wake_workflow = true` (decision continuation or approved action reopened parked job), `InboundEventWorker` notifies `intent_wakeups`; when `refresh_enqueued > 0`, notifies `delivery_wakeups` if configured. When `LeaseLost`, `InboundEventWorker` invokes `record_lease_lost` directly without overwriting another worker's lease.

---

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `TransportKind` (`Email`, `Slack`, `MicrosoftTeams`, `WhatsApp`) | `src/domain/entities/transport/mod.rs`, `migrations/.../init_schema.sql` (`transport_requires_installation`, 4 table `CHECK`s), `src/adapters/persistence/thread/inbound.rs`, `src/adapters/persistence/integration/tests.rs` | Update all exhaustive matches (no wildcards), explicit serde renames (`"whatsapp"`), SQL function and all 4 `CHECK`s | `chat_transport_domain_`, `every_stored_enum_matches_its_database_constraint`, `rust_and_sql_agree_on_which_transports_require_an_installation` |
| `IntegrationCredentialKind` (+ `WebhookSigningSecret`, `WebhookVerifyToken`, `OauthClientSecret`) | `src/domain/entities/transport/integration.rs`, `migrations/.../init_schema.sql` (`integration_credentials_kind_check`), `src/adapters/persistence/credentials/envelope.rs` | Variant `OauthClientSecret` matches `"oauth_client_secret"` under `snake_case`; update SQL `CHECK` and unknown-variant test (`integration.rs:L361`) | `stored_enums_have_one_spelling_across_sql_serde_and_parsing`, `every_stored_enum_matches_its_database_constraint` |
| `FailureClass` (+ `WindowExpiredTemplateRequired`, `ReconciledPartContinuation`) | `src/domain/entities/transport/delivery.rs`, `migrations/.../init_schema.sql` (`valid_delivery_failure_class`) | Update `ALL`, `is_worth_retrying()`, SQL function | `chat_transport_domain_`, `every_vocabulary_round_trips_through_its_stored_string` |
| `channel_bindings` (+ 4 grant columns, `metadata`, `UNIQUE(company_id, id, transport)`) & `integration_installations` (+ `metadata`) & `external_threads` (+ `last_inbound_customer_message_at`) | `src/domain/entities/transport/integration.rs`, `src/application/ports/integration.rs`, `src/application/use_cases/integration.rs`, `src/adapters/persistence/integration/{mod,binding,installation,tests}.rs` | Non-email bindings require `BindingAccessGrant` (with same-company user membership check) in Rust + SQL CHECK; `ExternalConversationKind` in SQL parity test; `metadata` defaults `{}` and validated <= 8192B; update existing Slack test helpers | `chat_transport_domain_`, `adapters::persistence::integration::tests`, `use_cases::integration::tests` |
| `message_deliveries` (3-arm attribution CHECK) & `message_delivery_parts` (+ `reconcile_attempts`) & `DeliveryRecord` | `migrations/.../init_schema.sql`, `src/application/transport/queue.rs`, `src/adapters/persistence/delivery/{mod,enqueue,queue,read,reconcile,tests}.rs` | Keep `ExternalDestination` email-only; add `BindingNotificationAttribution` + `NewBindingNotificationDelivery` + `sending_company()` support; `delivery/read.rs` handles binding notifications cleanly; `reconcile.rs` respects `workflow_delivery_origin` guard | `chat_kit_delivery_`, `adapters::persistence::delivery::tests`, `a_stored_destination_is_read_through_its_own_transport` |
| `InboundEventDecodeOutcome` (+ `InteractiveCallback`) & `InboundEventWorker` | `src/application/transport/inbox.rs`, `src/application/services/inbound_event_worker.rs` | Preserve `InboundEventWorker::new(...)`; add `.with_interactive_callbacks(...)` / `.with_delivery_wakeups(...)`; add `validate_interactive_callback`, `WorkResult::LeaseLost`, transient retry, and post-commit wakeups | `chat_kit_interactivity_`, existing `inbound_event_worker` tests |
| `decisions::submit_on_typed` reused by `InteractiveCallbackStore` | `src/adapters/persistence/workflow/decisions.rs`, `src/adapters/persistence/interactive.rs` | Typed `DecisionSubmitFailure` (no error-string parsing); zero row locks before calling `submit_on_typed`; pass `app_domain()` + `channel_reply_notices()`; fresh follow-up tx on commit-time `23514` | `chat_kit_interactivity_`, existing `workflow_decision_` tests |

---

## Acceptance Mapping (Verification Plan for `WM-P01-B1`)

| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 01A-1: `TransportKind`, `IntegrationCredentialKind`, `ExternalConversationKind`, `FailureClass` round-trips + SQL parity | `src/domain/entities/transport/{mod,integration,delivery}.rs`, `migrations/.../init_schema.sql` | All 4 `TransportKind`s (`"whatsapp"`), `OauthClientSecret` (`"oauth_client_secret"`), `ExternalConversationKind`, and new `FailureClass`es round-trip through SQL/serde/FromStr and pass bidirectional DB constraint parity | `logs/p01-focused-tests.txt` (`chat_transport_domain_transport_kind_and_credential_kinds_round_trip`, `stored_enums_have_one_spelling_across_sql_serde_and_parsing`, `every_stored_enum_matches_its_database_constraint`, `rust_and_sql_agree_on_which_transports_require_an_installation`) | PASS |
| 01A-2: Bounded `InteractivePrompt` & `InteractiveCallback` validation | `src/domain/entities/transport/interactive.rs` | Rejects oversized title/summary, empty/duplicate actions, missing `decision_binding` on decision prompts, non-positive revision, invalid artifact hex, oversized note/correlation ID | `logs/p01-focused-tests.txt` (`chat_transport_domain_interactive_enums_round_trip`, `chat_transport_domain_interactive_prompt_validation_enforces_bounds_and_bindings`, `chat_transport_domain_interactive_callback_validation_enforces_bounds`) | PASS |
| 01A-3: `binding_access_grants` consent + same-company user check, `interactive_prompt_deliveries` transport/tenant composite FKs, and append-only `interactive_callback_audits` | `migrations/.../init_schema.sql`, `src/adapters/persistence/{integration/binding.rs,interactive.rs}` | Non-email binding without consent or with foreign user rejected; cross-company `binding_id`, wrong `transport`, or cross-company `decision_id` rejected by composite FK; direct `UPDATE`/`DELETE` on `interactive_callback_audits` fails with `23514` | `logs/p01-focused-tests.txt` (`chat_transport_domain_db_consent_and_composite_fks`, `adapters::persistence::integration::tests` 18/18) | PASS |
| 01B-1: `WebhookAdmissionGuard` byte cap, empty body, constant-time HMAC, replay window, atomic store-before-200, async verifier | `src/adapters/http/routes/webhooks/guard.rs`, `src/adapters/protocols/chat_kit/mod.rs` | >1 MiB -> `413`; empty body -> `400`; invalid HMAC / stale timestamp (>±5 min) rejected before inbox write; valid event persists to `MonitoredInboundEventInbox` before `200 OK`; storage failure -> `500`; challenge bypasses inbox | `logs/p01-focused-tests.txt` (`chat_kit_hmac_and_replay_window_checks`, `chat_kit_webhook_guard_enforces_cap_hmac_replay_challenge_and_atomic_store`) | PASS |
| 01B-2: `ChatDeliveryEngine` markdown chunking, code-fence preservation & restart stability | `src/application/transport/chat_kit/{mod,delivery}.rs` | Long markdown with fenced code blocks splits deterministically closing/reopening ```` ```lang ````, preserving part keys/digests across re-renders; `MAX_DELIVERY_PARTS` cap enforced | `logs/p01-focused-tests.txt` (`chat_kit_delivery_chunking_preserves_code_fences_and_determinism`, `chat_kit_delivery_chunking_respects_utf8_and_max_parts`) | PASS |
| 01B-3: `ChatDeliveryEngine` bounded token-bucket + `Retry-After` pacing without tenant starvation, `ChatDeliveryReconciler` (multi-part + `external_messages` + workflow-guard respect + bounded probe cap), and `ChatHttpClient` via `guarded_http::client` | `src/application/transport/chat_kit/delivery.rs`, `src/adapters/protocols/chat_kit/http.rs`, `src/adapters/persistence/delivery/reconcile.rs` | Throttled tenant A returns `RetryAfter` (`consumes_attempt=false`, clamped 1..=300s) while tenant B drains in same `DeliveryWorker` batch; multi-part `outcome_unknown` reconciles cleanly (`ConfirmedDelivered` resumes sibling part via `ReconciledPartContinuation`; `StillUnknown` dead-letters at `MAX_RECONCILE_PROBES`); `ChatHttpClient` uses `guarded_http::client` and maps `429`/`401`/`502` accurately | `logs/p01-focused-tests.txt` (`chat_kit_delivery_rate_limiter_isolates_installations_clamps_and_evicts`, `chat_kit_delivery_rate_limiter_bounds_tracked_scopes`, `chat_kit_delivery_pacing_isolates_tenants_and_reconciles_multipart_unknown`, `adapters::persistence::delivery::tests` 38/38) | PASS |
| 01B-4: `InteractiveCallbackRouter` single-tx identity check, active binding/installation gate, worker validation, competing-claimants race, binding-attributed card-refresh fan-out (claimed by `DeliveryWorker`), `ConnectAppCard`, and lease fence | `src/application/transport/chat_kit/interactivity.rs`, `src/adapters/persistence/interactive.rs`, `src/application/services/inbound_event_worker.rs` | Mismatched event tenant refused at worker; paused binding refused + audited without settling; unlinked (`observed`) user refused with `"Link your OpenBots account to approve"`; non-reviewer refused; competing callbacks (`Barrier::new(2)`) settle once while loser gets deterministic `"Already decided"`; active-binding refreshes claimable by `DeliveryQueue` (paused excluded); lost `ExecutionLease` rolls back cleanly | `logs/p01-focused-tests.txt` (`chat_kit_interactivity_unlinked_inactive_stale_and_competing_claimants`, `application::services::inbound_event_worker::tests` 6/6) | PASS |
| 01B-5: Zero protocol leakage / dependency direction | `src/application/transport/dependency_tests.rs`, `scripts/transport-boundary-check.sh` | Application/domain import no adapter/framework/provider types; `workflow`/`transport` import no `use_cases::` | `logs/p01-focused-tests.txt` (`dependency_tests` 2/2 PASS, `source_modules` 8/8 PASS; `transport-boundary-check.sh` `NOT EXERCISED` — `rg` absent on PATH) | PASS (partial: bash `rg` script NOT EXERCISED) |

## Decisions & Check Results
- `WM-P01-D1-R1`: **CHANGES REQUESTED** (`WM-P01-D1-R1-N1`; defects `F1`–`F5`).
- `WM-P01-D1-R2`: **PASS** (`WM-P01-D1-R2-N1`).
- `WM-P01-B1-R1`: **CHANGES REQUESTED** (`WM-P01-B1-R1-N1`; defects `F1`–`F3`, suggestions `S1`–`S3`).
- `WM-P01-B1-R2`: Frozen at `6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad`; evidence manifest `logs/WM-P01-B1-R2.evidence.json`; fresh-DB migrate/check/sqlx-prepare/clippy/fmt PASS (`logs/p01-r2-build-checks.txt`); focused suite 20 passed, 0 failed + `source_modules` 8 passed, 0 failed (`logs/p01-r2-focused-tests.txt`; covers `F1` multiline 502, `F2` winner summary preservation + `ActionApproval` wake, `F3` `StalePrompt`, `interactive_callback_audits`, `LeaseLost` rollback, `ConfirmedNotApplied`, canonical `external_messages`, cancelled-exhausted `Timeout`, `WorkflowOwnedRequiresEvidence`, plus `S1`–`S3`).
