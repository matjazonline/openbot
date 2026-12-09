# Phase 01 Task Record: Unified Trigger Contracts and Admission Spine (`p01`)

## Identity & Settings
- **Plan:** `plan/07-external-event-triggers`
- **Phase ID:** `p01`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p01/docs/`
- **Coordination authority:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md` (last checked rev `1`; applicable notices: `ET-PWI-001/r1` through `ET-PWI-006/r1`; cross-phase notices: None)
- **Root / Author (A):** conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, model `Gemini 4 Neon (High)` (`gemini-4-neon-high`, confirmed via session settings)
- **Reviewer (B):** fallback `Gemini 4 Neon (High)` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota check (`agy usage --json`, 2026-12-07T21:08+01:00):** `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = disabled. Pre-authorized fallback to `gemini-4-neon-high` via `invoke_subagent` selected.
  - **Reviewer conversation ID:** `2cd4fc7d-538d-4f6a-894b-3589612352a4`
- **Context compaction disclosure:** Antigravity host-default auto-compaction is active (no 75% override setting available); using phase-boundary reviewer resets and durable checkpoints.
- **Worktree / Branch:** `/Users/mac02/dev/openbot` on branch `main`
- **Starting commit / Review base:** `8628d839d0a0e244471cf2f418009f3c1d8fb815`
- **Preserved pre-existing changes:** None (clean tree at start)
- **Snapshot exclusions:** `plan/07-external-event-triggers/phases/p01/docs` `plan/07-external-event-triggers/COORDINATION.md`
- **Owned resources:** Local PostgreSQL (`localhost:5432`) disposable test databases via `own_database()` / `test_pool()` and a dedicated disposable migration database `openbot_p01_mig` when running `sqlx migrate run` + `sqlx prepare`.
- **Current status:** `accepted in phase` (`ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`, note `ET-P01-B1-R2-N1`; Reviewer B killed at phase boundary)
- **Current frozen artifact:** base/HEAD `8628d839d0a0e244471cf2f418009f3c1d8fb815`, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a` (exclusions: `"plan/07-external-event-triggers/phases/p01/docs"` `"plan/07-external-event-triggers/COORDINATION.md"`)

## Original Requirements
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/README.md`
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/01-unified-trigger-contracts-and-admission-spine.md`
  - **Batch 01A:** Extend `src/domain/workflow/trigger.rs` with `WorkflowTriggerKind` (`Message`, `Schedule`, `Webhook`, `ChangeWatch`) and create `src/application/workflow/trigger_admission.rs` (`TriggerAdmissionService`) consolidating pre-admission checks (active/non-paused binding, live runnable workflow version & `run_as` authority, per-trigger burst cap & per-company concurrency ceiling, workflow input schema validation, uniform structured refusal recording without retrying permanently invalid admissions). Refactor `ScheduleMaterializer` and `MessageAdmissions` to delegate their final admission guard to `TriggerAdmissionService` while keeping existing message & schedule behavior identical.
  - **Batch 01B:** Extend `migrations/20260817000000_init_schema.sql` with `workflow_webhook_triggers` and `workflow_change_watchers` tables (composite FKs to `(company_id, workflow_binding_id)`, status `active|paused|error_backoff`, rate-limit settings, last-fired/last-refused telemetry, bounded retention columns) and integrate both into `src/application/blueprint/` (export/diff/apply carrying trigger configs while explicitly omitting webhook signing secrets; newly imported webhook triggers start `paused` until an operator mints a signing secret and activates them).

## Architecture Gate Decisions (Revision 2 — `ET-P01-G1-R2`)

> **Revision history:**
> - **r1 (`ET-P01-G1-R1`, FAIL):** Reviewed in `REVIEW.md` (`ET-P01-G1-R1-N1`, defects `F1`–`F5`, suggestions `S1`–`S2`).
> - **r2 (`ET-P01-G1-R2`):** Resolves `F1` (atomic in-tx quota/concurrency + `workflow_external_trigger_firings` indexed table + replay-before-quota), `F2` (SQL `workflow_refusal_content_level` parity + tests), `F3` (internal typed preflight port + `ExternalTriggerAdmissionRequest` contract preserving non-disclosing HTTP `NotFound`), `F4` (company-wide Blueprint slug conflict checks, `present` null rejection, SQL-matching bounds, canonical default/export normalization, `Phase::Trigger`/`Authority`/`cost`/`preview`, ciphertext/endpoint_key omission in `BlueprintReads`), `F5` (state-machine CHECKs, JSONB `NOT NULL`/`DEFAULT` + `jsonb_typeof` CHECKs, strict `RelatedAssociation` guard, principal-binding exclusion invariant), and adopts `S1` (newtypes `TriggerConnectionSlug`, `TriggerOperationName`) and `S2` (pluggable `CompanyExecutionPolicy` on `TriggerAdmissionService`).

### `ET-P01-D1` / r2 — Domain Trigger Model, Causality & Rust/SQL Parity
- **Decision:**
  1. Extend `src/domain/workflow/trigger.rs` with:
     - `WorkflowTriggerKind` (`Message`, `Schedule`, `Webhook`, `ChangeWatch`) with `as_str()`, `Display`, `FromStr`, `Serialize`/`Deserialize` (`snake_case`: `message`, `schedule`, `webhook`, `change_watch`).
     - `ExternalTriggerStatus` (`Active`, `Paused`, `ErrorBackoff`) (`active`, `paused`, `error_backoff`).
     - `WebhookVerifierKind` (`StandardWebhooksV1`, `StripeV1`, `GitHubSha256`, `LinearSha256`, `GenericHmacSha256`) (`standard_webhooks_v1`, `stripe_v1`, `github_sha256`, `linear_sha256`, `generic_hmac_sha256`).
     - `ChangeWatchSourceKind` (`HttpOperation`, `McpTool`, `ConnectedAppEvent`) (`http_operation`, `mcp_tool`, `connected_app_event`).
     - `ChangeWatchDiffModeKind` (`WholeSnapshotHash`, `ItemCollection`) (`whole_snapshot_hash`, `item_collection`).
     - Validated domain newtypes (adopting `S1` per `src/AGENTS.md`):
       - `TriggerSlug`: ASCII lowercase slug matching `^[a-z0-9](?:[a-z0-9_-]{0,62}[a-z0-9])?$` (1..=64 bytes).
       - `TriggerConnectionSlug`: ASCII non-blank connection slug matching `^[a-z0-9](?:[a-z0-9._-]{0,126}[a-z0-9])?$` (1..=128 bytes).
       - `TriggerOperationName`: non-blank printable ASCII/UTF-8 operation name without control characters (1..=256 bytes).
     - `TriggerRefusalReason` enum covering structured admission refusals (`ActorInactive`, `BindingPaused`, `RateLimited`, `SchemaMismatch`, `BudgetExceeded`, `SandboxBlocked`, `Unavailable`, `UnitArchived`, `KeyConflict`, `RoomStepUnsupported`, `KnowledgeAboveCeiling`, `RequestAboveLevel`, `ResourceOutsideUnit`, `RoleRefused`) with stable machine codes (`actor_inactive`, `binding_paused`, `rate_limited`, `schema_mismatch`, `budget_exceeded`, `sandbox_blocked`, etc.).
  2. Extend `src/domain/workflow/ids.rs` with `WebhookTriggerId`, `WebhookDeliveryId`, `ChangeWatcherId`, `ChangeWatchPollId`.
  3. Extend `src/domain/workflow/causality.rs` `TriggerSource` with:
     - `Webhook { trigger_id: WebhookTriggerId, delivery_id: WebhookDeliveryId }`
     - `ChangeWatch { watcher_id: ChangeWatcherId, poll_id: ChangeWatchPollId }`
  4. **Rust/SQL `SourceKey` parity (`F2`):**
     - `SourceKey::from_trigger` (`src/adapters/persistence/workflow/admission_binding.rs`): emits `v1:["webhook","<trigger_uuid>","<delivery_uuid>"]` and `v1:["change_watch","<watcher_uuid>","<poll_uuid>"]`.
     - `SourceKey::payload_source` (`admission_binding.rs`): accepts `["schedule" | "webhook" | "change_watch", _, _]` after parsing both UUIDs and returns `AdmissionPayloadSource::Public`.
     - `public.workflow_refusal_content_level` (`migrations/20260817000000_init_schema.sql:L19302`): updated identically to `ELSIF source->>0 IN ('schedule', 'webhook', 'change_watch') AND jsonb_array_length(source)=3 AND jsonb_typeof(source->2)='string' THEN` validating `workflow_source_uuid(source->>2)` and returning `0`.
     - `requester_source` (`src/adapters/persistence/workflow/provisioning.rs`): maps valid `webhook` and `change_watch` 3-element UUID keys to `RequesterSource::RootActor`, while malformed `"v1:[\"webhook\",\"x\"]"` remains `RequesterSource::None`.
     - Extend `workflow_escalation_person_source_uuid_and_public_stamp_validation_agree_in_rust_and_sql` (`escalation_person_tests.rs`) and `escalation_access.rs` unit tests to cover valid & malformed `webhook` and `change_watch` keys.
  5. **Strict `RelatedAssociation` guard in `admission_source::authorize` (`F5`):**
     - `TriggerSource::Webhook` and `TriggerSource::ChangeWatch` accept ONLY:
       - `RelatedAssociation::Channel(ch)` when the locked trigger/watcher row has `channel_id = Some(ch.as_uuid())`
       - `RelatedAssociation::Company` when the locked trigger/watcher row has `channel_id IS NULL`
     - `RelatedAssociation::Thread { .. }` and `RelatedAssociation::Principal(_)` are unconditionally rejected with `Err(missing())` (`AppError::NotFound`).
     - In `admission_source::authorize`, lock the trigger/watcher row **`FOR UPDATE`** verifying `(company_id, id, workflow_binding_id)` and `channel_id IS NOT DISTINCT FROM $expected_channel` so that the trigger row lock spans through the quota check and firing insert in the same transaction (`F1`).
- **Invariants:**
  - `src/domain/workflow/` remains 100% pure (zero `sqlx`/`axum`/application/adapter imports).
  - Rust `SourceKey::payload_source` and SQL `public.workflow_refusal_content_level` agree on every valid and malformed input.
  - `TriggerSource::Child` remains non-admissible through `WorkflowService::admit`.
- **Failure modes:** Cross-company trigger/watcher UUID, mismatched `workflow_binding_id`/`channel_id`, or `Thread`/`Principal` association fails closed with `AppError::NotFound` before writing any run.

### `ET-P01-D2` / r2 — Unified `TriggerAdmissionService` Spine, Atomic Quotas & Internal Preflight
- **Decision:**
  Create `src/application/workflow/trigger_admission.rs` with the following architecture:
  1. **Synchronous shared classification (zero added `async` frames):**
     - Move/consolidate the single authoritative error-to-outcome classifier `classify_admission_result(result: AppResult<AdmissionResult>) -> Classified` into `src/application/workflow/trigger_admission.rs` (as a pure synchronous `fn`).
     - `MessageAdmissions` (`message_admission.rs`) and `ScheduleMaterializer` (`schedule_admission.rs`) call `TriggerAdmissionService::classify(result)` (or `admit_classified`) without adding any forwarding `async fn` frame on their hot paths. Existing `BindingOutcome`, `Classified`, `Materialized`, refusal strings (`"unavailable"`, `"input_rejected"`, `UNIT_ARCHIVED`, `RoleRefused`), and `MAX_STALE_RETRIES = 3` remain byte-for-byte identical.
  2. **Atomic in-transaction quota & concurrency enforcement (`F1`):**
     - Add `ExternalAdmissionQuota { company_concurrency_limit: u32 }` (with `DEFAULT_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT: u32 = 32`, bounded `1..=1024`) as an optional field `pub external_quota: Option<ExternalAdmissionQuota>` on `AdmitWorkflowRequest` (default `None` for manual/message/schedule; always `Some(...)` for external webhook/watcher admissions, carried onto `PreparedAdmission`).
     - Add two explicit `AppError` variants: `AppError::TriggerRateLimited` and `AppError::TriggerConcurrencyLimit` (never exposed as silent defaults; internal admission errors mapped deterministically by `TriggerAdmissionService`).
     - Inside `PostgresPersistence::admit`'s **single atomic transaction** (`src/adapters/persistence/workflow/admission.rs`), for `TriggerSource::Webhook { trigger_id, .. }` or `TriggerSource::ChangeWatch { watcher_id, .. }`:
       a. `admission_source::authorize` acquires `FOR UPDATE` on the trigger/watcher row in `workflow_webhook_triggers` / `workflow_change_watchers` and reads its `max_runs_per_minute` and `status` (rejecting non-`active` trigger rows with `AppError::NotFound` / `BindingPaused` check).
       b. `admission_replay::resolve` runs **BEFORE** any quota check: exact idempotent replays ALWAYS return `Ok(AdmissionResult::Replayed(run))` even when burst or company concurrency limits are saturated!
       c. Only for a fresh admission (after `verify_current`, `authorize_token_reviewers`, `check_readiness` pass):
          - **Per-trigger 60s burst cap:** (already serialized by the trigger row `FOR UPDATE` lock) count rows in `public.workflow_external_trigger_firings` matching `(company_id, trigger_kind, trigger_id)` with `admitted_at > clock_timestamp() - interval '60 seconds'` using index `workflow_external_trigger_firings_window_idx`. If `count >= trigger.max_runs_per_minute` -> roll back and return `Err(AppError::TriggerRateLimited)`.
          - **Per-company active concurrency ceiling:** acquire transaction-scoped `SELECT pg_advisory_xact_lock(hashtextextended('external_trigger_company_quota:' || $1::text, 0))` (strict lock order: after trigger `FOR UPDATE` and before `admission_write::create`, zero row-lock conflict with `companies`), then count active runs:
            `SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1 AND state IN ('queued', 'running') AND deadline > clock_timestamp()`
            If `count >= company_concurrency_limit` -> roll back and return `Err(AppError::TriggerConcurrencyLimit)`.
          - After `admission_write::create` inserts `workflow_runs`, in the **same transaction**:
            1. Insert `(company_id, trigger_kind, trigger_id, proposed_run_id, clock_timestamp())` into `workflow_external_trigger_firings`.
            2. Prune expired firing rows older than 1 hour for this `(company_id, trigger_kind, trigger_id)` using the same composite index so the firing window table stays bounded.
            3. Update `last_fired_at = clock_timestamp()`, `updated_at = clock_timestamp()` on `workflow_webhook_triggers` / `workflow_change_watchers`.
  3. **Internal typed preflight & refusal recording port (`F3`):**
     - `WorkflowService::admit` and `PostgresPersistence::admit` remain 100% non-disclosing (`AppError::NotFound`) for HTTP/message/schedule callers.
     - Define port `ExternalTriggerAdmissionStore` in `src/application/workflow/trigger_admission.rs` (no default methods; implemented by `PostgresPersistence`):
       - `inspect_external_trigger(&self, company: CompanyId, kind: WorkflowTriggerKind, trigger_id: Uuid) -> AppResult<ExternalTriggerPreflight>`:
         Reads trigger + binding + latest binding revision + `run_as` member live authority + unit archive state in a `REPEATABLE READ READ ONLY` transaction (propagating all DB errors with `?`, never collapsing them!) and returns:
         - `ExternalTriggerPreflight::Ready(ExternalTriggerContext { binding_id, binding_revision, run_as, association, max_runs_per_minute })`
         - `ExternalTriggerPreflight::TriggerNotFound` -> maps to `TriggerRefusalReason::Unavailable`
         - `ExternalTriggerPreflight::TriggerPaused` (trigger status is `paused` or `error_backoff`) -> maps to `TriggerRefusalReason::BindingPaused`
         - `ExternalTriggerPreflight::BindingPaused` (`workflow_bindings.active = false`) -> maps to `TriggerRefusalReason::BindingPaused`
         - `ExternalTriggerPreflight::UnitArchived` -> maps to `TriggerRefusalReason::UnitArchived`
         - `ExternalTriggerPreflight::ActorInactive` (`run_as` member missing, deactivated, or lacks live management/association authority over the binding's desk/company) -> maps to `TriggerRefusalReason::ActorInactive`
         - `ExternalTriggerPreflight::BindingUnavailable` (missing/unselectable workflow version or unready resource) -> maps to `TriggerRefusalReason::Unavailable`
       - `record_external_trigger_refusal(&self, company: CompanyId, kind: WorkflowTriggerKind, trigger_id: Uuid, refusal_code: &'static str) -> AppResult<()>`: updates `last_refused_at = clock_timestamp()`, `last_refusal_code = $4`, `updated_at = clock_timestamp()` on the trigger/watcher row.
  4. **Pluggable sandbox-company execution policy (`S2`, `ET-PWI-006`):**
     - Define `CompanyExecutionPolicy` trait in `src/application/workflow/trigger_admission.rs`:
       `async fn allows_external_triggers(&self, company: CompanyId) -> AppResult<bool>;`
     - Provide `LiveCompanyExecutionPolicy` (returns `Ok(true)`) as the default production impl until Plan 01 lands, and allow injecting a test/sandbox policy that returns `Ok(false)` (refused deterministically as `TriggerRefusalReason::SandboxBlocked` and recorded on the trigger without admitting).
  5. **`ExternalTriggerAdmissionRequest` & `TriggerAdmissionService::admit_external`:**
     - `ExternalTriggerAdmissionRequest`:
       - `company_id: CompanyId`
       - `trigger_kind: WorkflowTriggerKind` (`Webhook` or `ChangeWatch`; `Message`/`Schedule` rejected with `AppError::BadRequest`)
       - `trigger_row_id: Uuid` (`WebhookTriggerId` or `ChangeWatcherId`)
       - `firing_id: Uuid` (`WebhookDeliveryId` or `ChangeWatchPollId`)
       - `idempotency_key: IdempotencyKey`
       - `correlation_id: CorrelationId`
       - `input: serde_json::Value`
       - `delivery_policy: DeliveryPolicy`
       - `company_concurrency_limit: Option<u32>` (defaults to `DEFAULT_EXTERNAL_TRIGGER_COMPANY_CONCURRENCY_LIMIT = 32`)
     - Flow of `admit_external`:
       1. Validate `trigger_kind` is `Webhook` or `ChangeWatch`; check `CompanyExecutionPolicy::allows_external_triggers` -> if `false`, record `sandbox_blocked` and return `Refused(SandboxBlocked)`.
       2. Loop up to `MAX_STALE_RETRIES = 3`:
          a. Call `store.inspect_external_trigger(...)` (DB errors propagate -> `Err`). If non-`Ready`, map to `TriggerRefusalReason`, call `store.record_external_trigger_refusal(...)`, and return `Ok(ExternalAdmissionOutcome::Refused(reason))` (zero retry).
          b. Construct `AdmitWorkflowRequest` with `TriggerSource::Webhook` / `TriggerSource::ChangeWatch`, `expected_binding_revision: Some(ctx.binding_revision)`, `external_quota: Some(ExternalAdmissionQuota { company_concurrency_limit })`.
          c. Call `admitter.admit(request).await` and classify synchronously:
             - `Created(run) | Replayed(run)` -> return `Ok(ExternalAdmissionOutcome::Admitted(run))` (`last_fired_at` already persisted atomically on `Created`).
             - `Stale` -> continue loop to re-inspect updated binding revision.
             - `Conflict` -> record `key_conflict`, return `Refused(KeyConflict)`.
             - `Err(AppError::TriggerRateLimited)` -> record `rate_limited`, return `Refused(RateLimited)`.
             - `Err(AppError::TriggerConcurrencyLimit)` | `Err(AppError::BudgetExhausted(_))` -> record `budget_exceeded`, return `Refused(BudgetExceeded)`.
             - `Err(AppError::BadRequest(_))` -> record `schema_mismatch`, return `Refused(SchemaMismatch)`.
             - `Err(AppError::UnitArchived)` -> record `unit_archived`, return `Refused(UnitArchived)`.
             - `Err(AppError::WorkflowRole(r))` -> record `r.kind.code()`, return `RoleRefused(r)`.
             - `Err(AppError::NotFound(_))` -> re-run `store.inspect_external_trigger(...)` once to classify race-time `BindingPaused` vs `ActorInactive` vs `Unavailable`, record that code, and return `Refused(reason)`.
             - Any other `Err(_)` (DB/timeout/transient) -> return `Ok(ExternalAdmissionOutcome::Transient)` without recording permanent refusal.
       3. Exhausting `MAX_STALE_RETRIES` returns `Ok(ExternalAdmissionOutcome::Transient)`.
- **Invariants:**
  - Single synchronous classification function governs all 4 trigger kinds; zero extra `async` stack frames on message/schedule hot paths.
  - Competing bursts against one trigger or one company are serialized atomically inside `PostgresPersistence::admit`; exact replays bypass quota checks and return `Replayed(run)`.
  - DB errors never collapse into `Unavailable`, `ActorInactive`, or `Allowed`.

### `ET-P01-D3` / r2 — Schema Foundation (`workflow_webhook_triggers`, `workflow_change_watchers`, `workflow_external_trigger_firings`)
- **Decision:**
  Add three tables to `migrations/20260817000000_init_schema.sql`:
  1. `public.workflow_webhook_triggers`:
     - Identity & tenancy: `id uuid NOT NULL`, `company_id uuid NOT NULL`, `channel_id uuid`, `workflow_binding_id uuid NOT NULL`, `binding_company_wide boolean GENERATED ALWAYS AS ((channel_id IS NULL)) STORED NOT NULL`.
     - PK `(company_id, id)`; UNIQUE `(company_id, slug)`; UNIQUE `(company_id, endpoint_key)`.
     - Composite FKs (structurally allowing ONLY desk or company-wide bindings, excluding principal bindings because `workflow_bindings.company_wide = (channel_id IS NULL AND principal_id IS NULL)`):
       - `(company_id) -> companies(id) ON DELETE CASCADE`
       - `(company_id, workflow_binding_id) -> workflow_bindings(company_id, id) ON DELETE CASCADE`
       - `(company_id, workflow_binding_id, binding_company_wide) -> workflow_bindings(company_id, id, company_wide) ON DELETE CASCADE`
       - `(company_id, channel_id, workflow_binding_id) -> workflow_bindings(company_id, channel_id, id) ON DELETE CASCADE`
     - Config: `slug text NOT NULL`, `endpoint_key text NOT NULL`, `verifier_kind text NOT NULL`, `verifier_config jsonb DEFAULT '{}'::jsonb NOT NULL`, `encrypted_primary_secret text`, `encrypted_secondary_secret text`, `secondary_expires_at timestamptz`, `filter_rules jsonb DEFAULT '[]'::jsonb NOT NULL`, `input_mapping jsonb DEFAULT '{}'::jsonb NOT NULL`, `idempotency_key_path text`, `max_payload_bytes integer DEFAULT 262144 NOT NULL`.
     - Lifecycle & quotas: `status text DEFAULT 'paused'::text NOT NULL`, `max_runs_per_minute integer DEFAULT 60 NOT NULL`, `retention_days integer DEFAULT 30 NOT NULL`, `max_dedup_rows integer DEFAULT 10000 NOT NULL`.
     - Telemetry & backoff: `last_fired_at timestamptz`, `last_refused_at timestamptz`, `last_refusal_code text`, `last_error text`, `consecutive_failures integer DEFAULT 0 NOT NULL`, `backoff_until timestamptz`, `created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`, `updated_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
     - CHECK constraints (`F5`):
       - `slug ~ '^[a-z0-9](?:[a-z0-9_-]{0,62}[a-z0-9])?$'`
       - `endpoint_key ~ '^[A-Za-z0-9_-]{32,128}$'`
       - `verifier_kind IN ('standard_webhooks_v1', 'stripe_v1', 'github_sha256', 'linear_sha256', 'generic_hmac_sha256')`
       - `jsonb_typeof(verifier_config) = 'object' AND octet_length(verifier_config::text) <= 4096`
       - `jsonb_typeof(filter_rules) = 'array' AND octet_length(filter_rules::text) <= 16384`
       - `jsonb_typeof(input_mapping) = 'object' AND octet_length(input_mapping::text) <= 16384`
       - `idempotency_key_path IS NULL OR (btrim(idempotency_key_path) <> '' AND octet_length(idempotency_key_path) <= 256 AND idempotency_key_path !~ '[[:cntrl:]]')`
       - `max_payload_bytes BETWEEN 1024 AND 1048576`
       - `status IN ('active', 'paused', 'error_backoff')`
       - `(status = 'error_backoff') = (backoff_until IS NOT NULL)`
       - `status <> 'active' OR encrypted_primary_secret IS NOT NULL`
       - `encrypted_primary_secret IS NULL OR (encrypted_primary_secret ~ '^enc:v2:[1-9][0-9]{0,8}(:[A-Za-z0-9+/]+={0,2}){4}$' AND octet_length(encrypted_primary_secret) <= 8192)`
       - `encrypted_secondary_secret IS NULL OR (encrypted_secondary_secret ~ '^enc:v2:[1-9][0-9]{0,8}(:[A-Za-z0-9+/]+={0,2}){4}$' AND octet_length(encrypted_secondary_secret) <= 8192)`
       - `(encrypted_secondary_secret IS NULL) = (secondary_expires_at IS NULL)`
       - `encrypted_secondary_secret IS NULL OR encrypted_primary_secret IS NOT NULL`
       - `max_runs_per_minute BETWEEN 1 AND 600`
       - `retention_days BETWEEN 1 AND 365`
       - `max_dedup_rows BETWEEN 100 AND 100000`
       - `consecutive_failures >= 0`
       - `last_refusal_code IS NULL OR (btrim(last_refusal_code) <> '' AND octet_length(last_refusal_code) <= 128)`
       - `last_error IS NULL OR octet_length(last_error) <= 512`
     - Index: `(company_id, workflow_binding_id)`.
  2. `public.workflow_change_watchers`:
     - Identity & tenancy: same PK `(company_id, id)`, UNIQUE `(company_id, slug)`, and same 4 composite FKs to `companies` and `workflow_bindings` (excluding principal bindings).
     - Config: `slug text NOT NULL`, `source_kind text NOT NULL`, `connection_slug text NOT NULL`, `operation_name text NOT NULL`, `query_template_json jsonb DEFAULT '{}'::jsonb NOT NULL`, `timezone text DEFAULT 'UTC'::text NOT NULL`, `check_interval_seconds integer DEFAULT 900 NOT NULL`, `diff_mode text NOT NULL`, `diff_config jsonb DEFAULT '{}'::jsonb NOT NULL`, `seed_without_firing boolean DEFAULT true NOT NULL`, `emit_on_no_change boolean DEFAULT false NOT NULL`, `max_runs_per_poll integer DEFAULT 10 NOT NULL`.
     - State, telemetry & lease: `baseline_seeded_at timestamptz`, `last_snapshot_digest bytea`, `cursor_value text`, `status text DEFAULT 'active'::text NOT NULL`, `max_runs_per_minute integer DEFAULT 30 NOT NULL`, `retention_days integer DEFAULT 30 NOT NULL`, `max_seen_items integer DEFAULT 10000 NOT NULL`, `next_check_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`, `last_checked_at timestamptz`, `last_fired_at timestamptz`, `last_refused_at timestamptz`, `last_refusal_code text`, `last_error text`, `consecutive_failures integer DEFAULT 0 NOT NULL`, `consecutive_auth_failures integer DEFAULT 0 NOT NULL`, `backoff_until timestamptz`, `lease_owner_worker_id uuid`, `lease_generation uuid`, `lease_expires_at timestamptz`, `created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`, `updated_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
     - CHECK constraints (`F5`):
       - `slug ~ '^[a-z0-9](?:[a-z0-9_-]{0,62}[a-z0-9])?$'`
       - `source_kind IN ('http_operation', 'mcp_tool', 'connected_app_event')`
       - `connection_slug ~ '^[a-z0-9](?:[a-z0-9._-]{0,126}[a-z0-9])?$'`
       - `btrim(operation_name) <> '' AND octet_length(operation_name) <= 256 AND operation_name !~ '[[:cntrl:]]'`
       - `jsonb_typeof(query_template_json) = 'object' AND octet_length(query_template_json::text) <= 16384`
       - `(now() AT TIME ZONE timezone) IS NOT NULL`
       - `check_interval_seconds BETWEEN 300 AND 86400`
       - `diff_mode IN ('whole_snapshot_hash', 'item_collection')`
       - `jsonb_typeof(diff_config) = 'object' AND octet_length(diff_config::text) <= 16384`
       - `max_runs_per_poll BETWEEN 1 AND 100`
       - `last_snapshot_digest IS NULL OR octet_length(last_snapshot_digest) = 32`
       - `cursor_value IS NULL OR octet_length(cursor_value) <= 512`
       - `status IN ('active', 'paused', 'error_backoff')`
       - `(status = 'error_backoff') = (backoff_until IS NOT NULL)`
       - `status <> 'paused' OR lease_owner_worker_id IS NULL`
       - `(lease_owner_worker_id IS NULL AND lease_generation IS NULL AND lease_expires_at IS NULL) OR (lease_owner_worker_id IS NOT NULL AND lease_generation IS NOT NULL AND lease_expires_at IS NOT NULL)`
       - `max_runs_per_minute BETWEEN 1 AND 600`
       - `retention_days BETWEEN 1 AND 365`
       - `max_seen_items BETWEEN 100 AND 100000`
       - `consecutive_failures >= 0 AND consecutive_auth_failures >= 0`
       - `last_refusal_code IS NULL OR (btrim(last_refusal_code) <> '' AND octet_length(last_refusal_code) <= 128)`
       - `last_error IS NULL OR octet_length(last_error) <= 512`
     - Indexes: `(company_id, workflow_binding_id)` and due-poll partial index `(next_check_at) WHERE status = 'active'`.
  3. `public.workflow_external_trigger_firings` (`F1`):
     - `company_id uuid NOT NULL`, `trigger_kind text NOT NULL`, `trigger_id uuid NOT NULL`, `run_id uuid NOT NULL`, `admitted_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL`.
     - PK `(company_id, run_id)`; CHECK `trigger_kind IN ('webhook', 'change_watch')`; FK `(company_id, run_id) -> workflow_runs(company_id, id) ON DELETE CASCADE`.
     - Index `workflow_external_trigger_firings_window_idx ON (company_id, trigger_kind, trigger_id, admitted_at DESC)`.
- **Invariants:**
  - Cross-company binding, channel mismatch, or principal-binding attachment is impossible at the SQL FK level.
  - Plaintext or `enc:v1` webhook secrets, active secret-less webhooks, `error_backoff` without `backoff_until`, and `paused` watchers holding leases are rejected at the SQL CHECK level.

### `ET-P01-D4` / r2 — Blueprint Portability for External Triggers (`F4`, `S1`)
- **Decision:**
  Extend `BindingSpec` (`src/application/blueprint/document/bindings.rs`) with two optional fields using `#[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]`:
  1. `webhooks: Option<Vec<WebhookTriggerSpec>>` (`#[serde(deny_unknown_fields)]`):
     - `slug: TriggerSlug`
     - `verifier: WebhookVerifierKind`
     - Optional fields (all with `#[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]`): `verifier_config: Option<Value>`, `filter_rules: Option<Vec<Value>>`, `input_mapping: Option<Value>`, `idempotency_key_path: Option<String>`, `max_payload_bytes: Option<u32>`, `max_runs_per_minute: Option<u32>`, `retention_days: Option<u32>`, `max_dedup_rows: Option<u32>`.
     - Deliberately NO `secret`, `encrypted_primary_secret`, `endpoint_key`, or `status`/`enabled` field!
  2. `watchers: Option<Vec<ChangeWatcherSpec>>` (`#[serde(deny_unknown_fields)]`):
     - `slug: TriggerSlug`
     - `source_kind: ChangeWatchSourceKind`
     - `connection_slug: TriggerConnectionSlug` (`S1` newtype)
     - `operation_name: TriggerOperationName` (`S1` newtype)
     - `timezone: ScheduleTimezone`
     - `check_interval_seconds: u32`
     - `diff_mode: ChangeWatchDiffModeKind`
     - Optional fields (all with `#[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]`): `query_template: Option<Value>`, `diff_config: Option<Value>`, `seed_without_firing: Option<bool>`, `emit_on_no_change: Option<bool>`, `max_runs_per_poll: Option<u32>`, `max_runs_per_minute: Option<u32>`, `retention_days: Option<u32>`, `max_seen_items: Option<u32>`, `enabled: Option<bool>`.
  3. **Company-wide slug uniqueness & parse bounds (`F4`):**
     - `parse.rs`:
       - Enforces document-wide uniqueness of webhook `slug`s and document-wide uniqueness of watcher `slug`s across ALL units/desks/bindings in the Blueprint (matching `UNIQUE (company_id, slug)`).
       - Enforces max 32 webhooks and max 32 watchers per binding.
       - Enforces every SQL-matching bound (`max_payload_bytes` `1024..=1_048_576`, `max_runs_per_minute` `1..=600`, `retention_days` `1..=365`, `max_dedup_rows`/`max_seen_items` `100..=100_000`, `check_interval_seconds` `300..=86_400`, `max_runs_per_poll` `1..=100`, JSONB type & byte-size bounds `4096`/`16384`, non-blank/no-control-char `idempotency_key_path <= 256`).
     - `PlanInputs` (`ports/blueprint.rs`) & `plan/`:
       - `PlanInputs` loads live `webhooks: Vec<PlanWebhookTrigger>`, `watchers: Vec<PlanChangeWatcher>` for desks in scope, PLUS company-wide `company_webhook_slugs: BTreeMap<TriggerSlug, Uuid>` and `company_watcher_slugs: BTreeMap<TriggerSlug, Uuid>` (slug -> `workflow_binding_id`).
       - If a Blueprint declares a webhook/watcher slug that already exists on a DIFFERENT binding in the company (or on a binding outside scope), `plan/` refuses deterministically with `RefusalCode::Conflict` before apply!
  4. **Canonical default/export normalization for 0-op round-trips (`F4`):**
     - On `CreateWebhookTrigger`: omitted optional fields materialize their exact DB defaults (`verifier_config = {}`, `filter_rules = []`, `input_mapping = {}`, `idempotency_key_path = None`, `max_payload_bytes = 262144`, `max_runs_per_minute = 60`, `retention_days = 30`, `max_dedup_rows = 10000`); `endpoint_key` is generated with 32 random bytes base64url-nopad (43 chars); `status = 'paused'`, `encrypted_primary_secret = NULL`, `encrypted_secondary_secret = NULL`.
     - On `UpdateWebhookTrigger`: omitted (`None`) optional fields mean "leave unchanged"; stated (`Some(v)`) fields compare against `live` (canonicalized JSON equality for JSONB fields). Preserves `endpoint_key`, encrypted secrets, and `status`.
     - On `CreateChangeWatcher` / `UpdateChangeWatcher` / `SetChangeWatcherEnabled`: same canonical default on create (`query_template = {}`, `diff_config = {}`, `seed_without_firing = true`, `emit_on_no_change = false`, `max_runs_per_poll = 10`, `max_runs_per_minute = 30`, `retention_days = 30`, `max_seen_items = 10000`, `enabled = true -> 'active'`); omitted (`None`) on update means "leave unchanged".
     - On `export.rs`: always emits all live portable scalar fields and non-empty (or explicit) JSONB fields matching `live` values (sorted by `slug`), so:
       - Apply Blueprint (with or without optional fields) -> re-preview same Blueprint = **0 ops, 0 refusals**.
       - Export live unit -> re-preview exported Blueprint = **0 ops, 0 refusals**.
       - Export unit A -> apply into company B -> export unit B = **byte-identical YAML**.
  5. **`Phase`, `Authority`, `cost`, `preview`, and secret-free `BlueprintReads` (`F4`):**
     - Add `Phase::Trigger` immediately after `Phase::Schedule` in `operation.rs`, with `Authority::Unit(unit.clone())` for `CreateWebhookTrigger`, `UpdateWebhookTrigger`, `CreateChangeWatcher`, `UpdateChangeWatcher`, `SetChangeWatcherEnabled`.
     - `plan/cost.rs`: cost `1` per trigger operation (matching schedules).
     - `preview.rs`: group under the binding's unit (same helper as schedules); attach callout on `CreateWebhookTrigger` noting that imported webhook triggers start `paused` without a signing secret.
     - `BlueprintReads` SQL queries in `src/adapters/persistence/blueprint_bindings.rs` explicitly select ONLY portable configuration columns and NEVER select `encrypted_primary_secret`, `encrypted_secondary_secret`, `secondary_expires_at`, or `endpoint_key`.
     - Update `docs/blueprints.md` and `src/application/blueprint/docs_fields_tests.rs` for `BindingSpec.{webhooks, watchers}`, `WebhookTriggerSpec`, and `ChangeWatcherSpec`.

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `TriggerSource` & `SourceKey` (`causality.rs`, `admission_binding.rs`, `admission_source.rs`, `service.rs`, `provisioning.rs`, `workflow_refusal_content_level` SQL) | `SourceKey::from_trigger`, `SourceKey::payload_source`, SQL `workflow_refusal_content_level`, `escalation_access.rs`, `requester_source`, `admission_source::authorize` | Add `Webhook` & `ChangeWatch` variants; keep Rust/SQL parity; reject `Thread`/`Principal` associations; keep malformed `"v1:[\"webhook\",\"x\"]"` rejected | `trigger_admission_spine_`, `requester_source_matches_each_stored_admission_source`, `workflow_escalation_person_source_uuid_and_public_stamp_validation_agree_in_rust_and_sql` |
| `MessageAdmissions` & `ScheduleMaterializer` (`message_admission.rs`, `schedule_admission.rs`) | `TriggerAdmissionService::classify` (sync), `WorkflowService::admit`, `BindingOutcome`, `Materialized` | Delegate sync classification to `TriggerAdmissionService` with zero extra `async` stack frames; preserve all existing refusal strings & retry loops | `schedule_refusal_`, `message_trigger_admission_matrix`, `trigger_admission_spine_` |
| `AdmitWorkflowRequest` & `PostgresPersistence::admit` (`contracts.rs`, `admission.rs`, `workflow_external_trigger_firings`) | `WorkflowAdmission::admit`, `ExternalTriggerAdmissionStore`, `CompanyExecutionPolicy` | Enforce burst cap & company concurrency atomically in-tx AFTER replay resolution; update `last_fired_at` atomically; keep HTTP `NotFound` non-disclosing | `trigger_admission_spine_` (including competing-burst concurrency & replay-at-capacity tests) |
| `BindingSpec` & Blueprint pipeline (`src/application/blueprint/`, `src/adapters/persistence/blueprint*`, `docs/blueprints.md`) | `parse.rs`, `plan/`, `operation.rs`, `plan/cost.rs`, `preview.rs`, `export.rs`, `ports/blueprint.rs`, `blueprint_apply/`, `docs_fields_tests.rs` | Company-wide slug conflict checks, `present` null rejection, SQL-matching bounds, canonical 0-op round-trip, zero ciphertext/endpoint_key in `BlueprintReads` or export, `docs/blueprints.md` parity | `blueprint_external_triggers_`, `blueprint_docs_fields_`, `blueprint_samples_` |
| `migrations/20260817000000_init_schema.sql` & `.sqlx/` | Fresh DB migration, `cargo sqlx prepare --check -- --all-targets`, `source_modules` | Composite FKs (excluding principal bindings), state-machine CHECKs, JSONB type/size CHECKs, `enc:v2` CHECKs, regenerate `.sqlx/` | `trigger_schema_constraints_`, `sqlx migrate run`, `sqlx prepare --check`, `source_modules` |

## Acceptance Mapping

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Unified `WorkflowTriggerKind`, domain newtypes & Rust/SQL `SourceKey` parity | `trigger.rs`, `ids.rs`, `causality.rs`, `admission_binding.rs`, `provisioning.rs`, SQL `workflow_refusal_content_level` | All 4 kinds round-trip; `Webhook`/`ChangeWatch` `SourceKey` agrees in Rust & SQL (`workflow_refusal_content_level`) and maps to `RequesterSource::RootActor`; malformed keys fail closed | `workflow_trigger_kind_and_external_enums_round_trip`, `trigger_slug_and_watcher_newtypes_enforce_sql_bounds`, `requester_source_matches_each_stored_admission_source`, `workflow_escalation_payload_source_validates_identity_before_using_a_public_stamp`, `workflow_escalation_person_source_uuid_and_public_stamp_validation_agree_in_rust_and_sql` (`logs/ET-P01-B1-R1-pass2.txt`) | PASS |
| AC2: `TriggerAdmissionService` spine, atomic quotas, sandbox policy & refactored message/schedule paths | `trigger_admission.rs`, `external_triggers.rs`, `admission.rs`, `admission_source.rs`, `message_admission.rs`, `schedule_admission.rs` | Active binding + live `run_as` + atomic 60s burst cap (`rate_limited`, 5-way competing-claimant burst race admitting 2 & refusing 3 + replay-at-capacity/replay-after-pause) + company concurrency ceiling (`budget_exceeded`) + input schema (`schema_mismatch`) + paused binding/trigger (`binding_paused`) + removed admin `run_as` (`actor_inactive`) + sandbox block (`sandbox_blocked`) + `Thread` association rejected; `schedule_refusal_` & `message_trigger_admission_matrix` pass unchanged | `trigger_admission_spine_unit_*` (3), `trigger_admission_spine_admits_replays_enforces_atomic_burst_concurrency_and_refusals`, `schedule_refusal_fails_the_occurrence_and_names_it_on_the_schedule`, `workflow_role_admission_schedule_refusal_keeps_typed_step_role_and_does_not_retry`, `message_trigger_admission_matrix` (`logs/ET-P01-B1-R1-pass2.txt`) | PASS |
| AC3: Schema constraints, state-machine CHECKs & composite-FK tenancy | `workflow_webhook_triggers`, `workflow_change_watchers`, `workflow_external_trigger_firings` | Cross-company binding FK rejected, mismatched channel FK rejected, scope mismatch FK rejected, principal binding rejected on both tables, active webhook without secret rejected, plaintext/`enc:v1` secret rejected, secondary without expiry/primary rejected, `error_backoff` without `backoff_until` rejected, `paused` watcher with lease rejected, bad JSONB type / interval <300s / negative counters rejected | `trigger_schema_constraints_enforce_composite_fk_tenancy_and_state_machine_checks`, `sqlx migrate run`, `sqlx prepare --check` (`logs/ET-P01-B1-R1-pass2.txt`) | PASS |
| AC4: Secret-free Blueprint portability & docs parity | `src/application/blueprint/` + `src/adapters/persistence/blueprint*` + `docs/blueprints.md` | Export carries webhook & watcher configs, never leaks `enc:v2:`/secrets/`endpoint_key`; import creates webhook `paused` with `NULL` secrets and fresh 43-char `endpoint_key`; update preserves existing secrets/`endpoint_key`/active status; cross-binding slug collision refused with `RefusalCode::Conflict`; apply->re-preview and export->re-preview yield 0 ops; `blueprint_docs_fields_` passes | `blueprint_external_triggers_export_import_round_trip_omits_secrets_and_starts_webhooks_paused`, `blueprint_external_triggers_update_preserves_secrets_and_refuses_cross_binding_slug_collision`, `blueprint_docs_fields_match_the_parser_both_ways`, `blueprint_docs_fields_list_every_omission_kind` (`logs/ET-P01-B1-R1-pass2.txt`) | PASS |
| AC5: Repo hygiene & boundary checks | `cargo fmt --check`, `git diff --check`, `clippy`, `integration-boundary.py`, `check-integration-docs.py`, `sqlx prepare --check`, `source_modules`, `transport-boundary-check.sh` | Zero warnings, zero boundary violations, `.sqlx/` matches migrated schema (`transport-boundary-check.sh` NOT EXERCISED due to missing host `rg`) | `logs/ET-P01-B1-R1-pass2.txt`, `logs/ET-P01-B1-R1.evidence.json` | PASS (1 host-unavailable check explicitly marked `NOT EXERCISED`) |

## Check Results
- **Round `ET-P01-B1-R1`** (artifact `46d5403fdc714e41eec255c40d9f041ba1c93ff71214ddbaa933ebb45621119d`, disposable DB `openbot_p01_5076f1131756`, log `logs/ET-P01-B1-R1-pass2.txt`, manifest `logs/ET-P01-B1-R1.evidence.json` validated via `check-evidence.py`):
  - `cargo fmt --all -- --check`: PASS
  - `git diff HEAD --check`: PASS
  - `python3 scripts/integration-boundary.py`: PASS
  - `python3 scripts/check-integration-docs.py`: PASS
  - `SQLX_OFFLINE=false cargo sqlx migrate run`: PASS
  - `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS
  - `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`: PASS
  - `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`: PASS (8 passed)
  - Focused Phase 01 lib test suite: PASS (17 passed, 0 failed)
- **Round `ET-P01-B1-R2`** (artifact `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`, disposable DB `openbot_p01r2_5dec6c06c8`, log `logs/ET-P01-B1-R2-verify.txt`, manifest `logs/ET-P01-B1-R2.evidence.json` validated via `check-evidence.py`):
  - Addressed `ET-P01-B1-R1-F1` (per-desk authorization & active-desk guard across all 5 `blueprint_apply/triggers.rs` handlers + `blueprint_external_triggers_apply_enforces_per_desk_management_authorization` DB regression test), `ET-P01-B1-R1-F2` (bounded `PlanNames` slug collection + `WHERE company_id = $1 AND slug = ANY($2)` indexed lookups in `blueprint_bindings.rs`), and adopted `S1` (company-wide `RelatedAssociation::Company` external trigger admission assertion).
  - `cargo fmt --all -- --check`, `git diff HEAD --check`, `integration-boundary.py`, `check-integration-docs.py`, `sqlx migrate run`, `sqlx prepare --check`, `clippy --all-targets -D warnings`, `source_modules`, and all affected Phase 01 tests: PASS.
  - `scripts/transport-boundary-check.sh`: NOT EXERCISED (`rg` not installed on host; required in CI).
